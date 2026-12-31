// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Streaming, cancellable background search over a `LargeTextSnapshot`.

use crate::index::complete_utf8_prefix_len;
use crate::piece_table::{LargeTextSnapshot, Source};
use crate::{MAX_SEARCH_MATCHES, SCAN_CHUNK};
use regex::RegexBuilder;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Hard cap on a single accumulated line chunk during streaming search so a 100 MiB minified
/// single-line file can never exhaust memory.
const MAX_LINE_ACCUM_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub regex: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub line_idx: usize,
    pub byte_in_line: Range<usize>,
    pub char_range: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchProgress {
    pub matches: Vec<SearchMatch>,
    pub capped: bool,
    pub bytes_scanned: u64,
    pub total_bytes: u64,
    pub done: bool,
    pub error: Option<String>,
}

struct SearchInner {
    cancelled: AtomicBool,
    state: Mutex<SearchProgress>,
    done_cv: Condvar,
}

pub struct LargeSearchHandle {
    inner: Arc<SearchInner>,
}

impl LargeSearchHandle {
    pub fn start(
        snapshot: LargeTextSnapshot,
        query: String,
        opts: SearchOptions,
        on_progress: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let inner = Arc::new(SearchInner {
            cancelled: AtomicBool::new(false),
            state: Mutex::new(SearchProgress {
                total_bytes: snapshot.total_bytes,
                ..SearchProgress::default()
            }),
            done_cv: Condvar::new(),
        });

        let worker_inner = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("graft-large-search".to_string())
            .spawn(move || {
                run_search(snapshot, query, opts, &worker_inner, &on_progress);
            })
            .ok();

        Self { inner }
    }

    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> SearchProgress {
        self.inner
            .state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn wait(&self) {
        let Ok(mut guard) = self.inner.state.lock() else {
            return;
        };
        while !guard.done {
            match self.inner.done_cv.wait(guard) {
                Ok(g) => guard = g,
                Err(_) => break,
            }
        }
    }
}

impl Drop for LargeSearchHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn finish_search(
    inner: &SearchInner,
    on_progress: &(impl Fn() + Send + Sync),
    error: Option<String>,
) {
    if let Ok(mut guard) = inner.state.lock() {
        if let Some(err) = error {
            guard.error = Some(err);
        }
        guard.done = true;
    }
    inner.done_cv.notify_all();
    on_progress();
}

fn run_search(
    snapshot: LargeTextSnapshot,
    query: String,
    opts: SearchOptions,
    inner: &SearchInner,
    on_progress: &(impl Fn() + Send + Sync),
) {
    if query.is_empty() || inner.cancelled.load(Ordering::Relaxed) {
        finish_search(inner, on_progress, None);
        return;
    }

    let pattern = if opts.regex {
        query
    } else {
        regex::escape(&query)
    };
    let re = match RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            finish_search(inner, on_progress, Some(e.to_string()));
            return;
        }
    };

    let mut disk_buf = vec![0u8; SCAN_CHUNK];
    let mut accum: Vec<u8> = Vec::with_capacity(SCAN_CHUNK.min(256 * 1024));
    let mut line_idx: usize = 0;
    let mut line_byte_offset_in_line: usize = 0;
    let mut doc_char: usize = 0;
    let mut bytes_scanned: u64 = 0;
    let mut found: Vec<SearchMatch> = Vec::new();
    let mut total_matches: usize = 0;
    let mut capped = false;

    let process_complete_lines = |bytes: &[u8],
                                  final_flush: bool,
                                  line_idx: &mut usize,
                                  line_byte_offset: &mut usize,
                                  doc_char: &mut usize,
                                  found: &mut Vec<SearchMatch>,
                                  total_matches: &mut usize,
                                  capped: &mut bool|
     -> usize {
        let mut pos = 0usize;
        while pos < bytes.len() && !*capped {
            match memchr::memchr(b'\n', &bytes[pos..]) {
                Some(rel_nl) => {
                    let raw_seg = &bytes[pos..pos + rel_nl];
                    let has_cr = raw_seg.last() == Some(&b'\r');
                    let line_bytes = if has_cr {
                        &raw_seg[..raw_seg.len() - 1]
                    } else {
                        raw_seg
                    };
                    let line_str = String::from_utf8_lossy(line_bytes);
                    let seg_start_char = *doc_char;
                    scan_line_matches(
                        &re,
                        &line_str,
                        *line_idx,
                        *line_byte_offset,
                        seg_start_char,
                        found,
                        total_matches,
                        capped,
                    );
                    let seg_chars = line_str.chars().count();
                    *doc_char += seg_chars + usize::from(has_cr) + 1;
                    *line_idx += 1;
                    *line_byte_offset = 0;
                    pos += rel_nl + 1;
                }
                None => {
                    let rem = &bytes[pos..];
                    if final_flush {
                        let line_str = String::from_utf8_lossy(rem);
                        let seg_start_char = *doc_char;
                        scan_line_matches(
                            &re,
                            &line_str,
                            *line_idx,
                            *line_byte_offset,
                            seg_start_char,
                            found,
                            total_matches,
                            capped,
                        );
                        *doc_char += line_str.chars().count();
                        *line_byte_offset += rem.len();
                        pos = bytes.len();
                    } else if rem.len() >= MAX_LINE_ACCUM_BYTES {
                        let take = complete_utf8_prefix_len(rem);
                        if take > 0 {
                            let chunk = &rem[..take];
                            let line_str = String::from_utf8_lossy(chunk);
                            let seg_start_char = *doc_char;
                            scan_line_matches(
                                &re,
                                &line_str,
                                *line_idx,
                                *line_byte_offset,
                                seg_start_char,
                                found,
                                total_matches,
                                capped,
                            );
                            *doc_char += line_str.chars().count();
                            *line_byte_offset += take;
                            pos += take;
                        }
                    }
                    break;
                }
            }
        }
        pos
    };

    'outer: for piece in snapshot.pieces.iter() {
        let mut offset = 0u64;
        while offset < piece.bytes {
            if inner.cancelled.load(Ordering::Relaxed) || capped {
                break 'outer;
            }
            let remain = (piece.bytes - offset) as usize;
            let want = remain.min(SCAN_CHUNK);
            let slice: &[u8] = match piece.source {
                Source::Original => {
                    match snapshot.reader.read_exact_at(
                        snapshot.bom_len + piece.start + offset,
                        &mut disk_buf[..want],
                    ) {
                        Ok(0) => break,
                        Ok(n) => &disk_buf[..n],
                        Err(e) => {
                            finish_search(inner, on_progress, Some(e.to_string()));
                            return;
                        }
                    }
                }
                Source::Added => {
                    let s = (piece.start + offset) as usize;
                    &snapshot.added.as_bytes()[s..s + want]
                }
            };
            offset += slice.len() as u64;
            bytes_scanned += slice.len() as u64;
            accum.extend_from_slice(slice);

            let consumed = process_complete_lines(
                &accum,
                false,
                &mut line_idx,
                &mut line_byte_offset_in_line,
                &mut doc_char,
                &mut found,
                &mut total_matches,
                &mut capped,
            );
            if consumed > 0 {
                accum.drain(..consumed);
            }

            if let Ok(mut guard) = inner.state.lock() {
                if !found.is_empty() {
                    guard.matches.append(&mut found);
                }
                guard.bytes_scanned = bytes_scanned;
                guard.capped = capped;
            }
            on_progress();
        }
    }

    if !inner.cancelled.load(Ordering::Relaxed) && !capped && !accum.is_empty() {
        process_complete_lines(
            &accum,
            true,
            &mut line_idx,
            &mut line_byte_offset_in_line,
            &mut doc_char,
            &mut found,
            &mut total_matches,
            &mut capped,
        );
    }

    if let Ok(mut guard) = inner.state.lock() {
        if !found.is_empty() {
            guard.matches.append(&mut found);
        }
        guard.bytes_scanned = bytes_scanned;
        guard.capped = capped;
        guard.done = true;
    }
    inner.done_cv.notify_all();
    on_progress();
}

#[allow(clippy::too_many_arguments)]
fn scan_line_matches(
    re: &regex::Regex,
    line_str: &str,
    line_idx: usize,
    base_byte_in_line: usize,
    seg_start_char: usize,
    found: &mut Vec<SearchMatch>,
    total_matches: &mut usize,
    capped: &mut bool,
) {
    let mut last_byte = 0usize;
    let mut last_char = seg_start_char;
    for m in re.find_iter(line_str) {
        if *total_matches >= MAX_SEARCH_MATCHES {
            *capped = true;
            break;
        }
        let prefix_chars = line_str[last_byte..m.start()].chars().count();
        let start_char = last_char + prefix_chars;
        let match_chars = line_str[m.start()..m.end()].chars().count();
        let end_char = start_char + match_chars;
        last_byte = m.end();
        last_char = end_char;

        found.push(SearchMatch {
            line_idx,
            byte_in_line: (base_byte_in_line + m.start())..(base_byte_in_line + m.end()),
            char_range: start_char..end_char,
        });
        *total_matches += 1;
        if *total_matches >= MAX_SEARCH_MATCHES {
            *capped = true;
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_SEARCH_MATCHES;
    use crate::index::{LargeOpenOutcome, probe_and_index};
    use crate::piece_table::LargeText;
    use tempfile::TempDir;

    #[test]
    fn finds_literal_case_insensitive_regex_respects_cap_and_cancels() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("search.log");
        let mut content = String::new();
        for i in 0..100 {
            content.push_str(&format!("INFO row-{i:03} alpha\n"));
        }
        std::fs::write(&path, &content).expect("write");
        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&path, None).expect("idx") else {
            panic!("expected indexed");
        };
        let mut lt = LargeText::from_indexed(idx);
        // Splice an edited piece across line 50 so search spans Original + Added + Original.
        let pos50 = lt.line_to_char(50);
        lt.replace_range(pos50..pos50, "ERROR needle-你好-50\n")
            .expect("edit");

        let h = LargeSearchHandle::start(
            lt.search_snapshot(),
            "needle-你好".to_string(),
            SearchOptions {
                case_sensitive: false,
                regex: false,
            },
            || {},
        );
        h.wait();
        let prog = h.snapshot();
        assert!(prog.done);
        assert_eq!(prog.matches.len(), 1);
        assert_eq!(prog.matches[0].line_idx, 50);
        let extracted = lt
            .extract_range(prog.matches[0].char_range.clone(), 1024)
            .expect("extract");
        assert_eq!(extracted, "needle-你好");

        // Regex search case-insensitive
        let h_re = LargeSearchHandle::start(
            lt.search_snapshot(),
            r"row-0(10|20)\s+ALPHA".to_string(),
            SearchOptions {
                case_sensitive: false,
                regex: true,
            },
            || {},
        );
        h_re.wait();
        let p_re = h_re.snapshot();
        assert!(p_re.done);
        assert_eq!(p_re.matches.len(), 2);
        assert_eq!(p_re.matches[0].line_idx, 10);
        assert_eq!(p_re.matches[1].line_idx, 20);

        // Hard cap at MAX_SEARCH_MATCHES = 10,000
        let many_path = dir.path().join("many.log");
        let many = "hit\n".repeat(MAX_SEARCH_MATCHES + 500);
        std::fs::write(&many_path, &many).expect("write many");
        let LargeOpenOutcome::Indexed(many_idx) = probe_and_index(&many_path, None).expect("idx")
        else {
            panic!("expected indexed");
        };
        let many_lt = LargeText::from_indexed(many_idx);
        let h_cap = LargeSearchHandle::start(
            many_lt.search_snapshot(),
            "hit".to_string(),
            SearchOptions::default(),
            || {},
        );
        h_cap.wait();
        let p_cap = h_cap.snapshot();
        assert!(p_cap.done);
        assert!(p_cap.capped);
        assert_eq!(p_cap.matches.len(), MAX_SEARCH_MATCHES);

        // Multi-chunk (> 2 MiB) cap regression (C2): cap must hold across SCAN_CHUNK boundaries.
        let big_many_path = dir.path().join("many_multi_chunk.log");
        let line = format!("hit {}\n", "x".repeat(160));
        let big_many = line.repeat(MAX_SEARCH_MATCHES + 5_000);
        assert!(big_many.len() > 2 * 1024 * 1024);
        std::fs::write(&big_many_path, &big_many).expect("write multi-chunk many");
        let LargeOpenOutcome::Indexed(big_idx) =
            probe_and_index(&big_many_path, None).expect("idx big")
        else {
            panic!("expected indexed");
        };
        let big_lt = LargeText::from_indexed(big_idx);
        let h_big = LargeSearchHandle::start(
            big_lt.search_snapshot(),
            "hit".to_string(),
            SearchOptions::default(),
            || {},
        );
        h_big.wait();
        let p_big = h_big.snapshot();
        assert!(p_big.done);
        assert!(p_big.capped);
        assert_eq!(p_big.matches.len(), MAX_SEARCH_MATCHES);

        // Cancel check
        let h_cancel = LargeSearchHandle::start(
            many_lt.search_snapshot(),
            "hit".to_string(),
            SearchOptions::default(),
            || {},
        );
        h_cancel.cancel();
        assert!(h_cancel.is_cancelled());
        h_cancel.wait();
    }
}
