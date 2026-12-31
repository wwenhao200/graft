// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Two-phase large-file opening: instant 64 KiB `OpeningPrefix` + cancellable
//! parallel sparse `Checkpoint` indexer.

use crate::reader::{DiskReader, FileSnapshot};
use crate::{
    BINARY_SNIFF_BYTES, CHECKPOINT_BYTES, CHECKPOINT_LINES, CHECKPOINT_MIN_BYTES,
    LINE_READONLY_CAP, LineEnding, PREVIEW_BYTES, PREVIEW_ROWS, SCAN_CHUNK, SEGMENT_MIN,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkpoint {
    pub line: u64,
    pub byte: u64,
    pub char_offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningPrefix {
    pub lines: Vec<String>,
    pub lossy_utf8: bool,
    pub line_ending: LineEnding,
}

#[derive(Debug, Default)]
struct ProgressInner {
    bytes_read: AtomicU64,
    total_bytes: AtomicU64,
    cancelled: AtomicBool,
    prefix: OnceLock<Arc<OpeningPrefix>>,
}

#[derive(Debug, Clone, Default)]
pub struct ReadProgress(Arc<ProgressInner>);

impl ReadProgress {
    pub fn begin(&self, total_bytes: u64) {
        self.0.total_bytes.store(total_bytes, Ordering::Relaxed);
    }

    pub fn add_read(&self, n: u64) {
        self.0.bytes_read.fetch_add(n, Ordering::Relaxed);
    }

    pub fn bytes_read(&self) -> u64 {
        self.0.bytes_read.load(Ordering::Relaxed)
    }

    pub fn total_bytes(&self) -> u64 {
        self.0.total_bytes.load(Ordering::Relaxed)
    }

    pub fn fraction(&self) -> f32 {
        let total = self.total_bytes();
        if total == 0 {
            return 1.0;
        }
        (self.bytes_read() as f64 / total as f64).clamp(0.0, 1.0) as f32
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Relaxed)
    }

    pub fn publish_prefix(&self, prefix: OpeningPrefix) {
        let _ = self.0.prefix.set(Arc::new(prefix));
    }

    pub fn prefix(&self) -> Option<Arc<OpeningPrefix>> {
        self.0.prefix.get().cloned()
    }
}

#[derive(Debug, Clone)]
pub struct IndexedFile {
    pub path: PathBuf,
    pub reader: Arc<DiskReader>,
    pub snapshot: FileSnapshot,
    pub bom_len: u64,
    pub line_ending: LineEnding,
    pub checkpoints: Arc<Vec<Checkpoint>>,
    pub total_lines: u64,
    pub total_chars: u64,
    pub lossy_utf8: bool,
    pub has_oversized_line: bool,
}

#[derive(Debug)]
pub enum LargeOpenOutcome {
    Indexed(IndexedFile),
    Binary { size_bytes: u64 },
}

#[derive(Debug)]
pub enum LargeOpenError {
    Cancelled,
    OriginalChanged,
    Io(io::Error),
}

impl std::fmt::Display for LargeOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Indexing cancelled"),
            Self::OriginalChanged => write!(f, "File changed while indexing"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LargeOpenError {}

impl From<io::Error> for LargeOpenError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Debug)]
pub(crate) struct SegmentScan {
    pub(crate) checkpoints: Vec<Checkpoint>,
    pub(crate) newlines: u64,
    pub(crate) chars: u64,
    pub(crate) lossy_utf8: bool,
    pub(crate) has_oversized_line: bool,
    pub(crate) max_leading_line_bytes: u64,
    pub(crate) trailing_line_bytes: u64,
}

/// Probe the first 64 KiB for binary/encoding/instant preview, then build a sparse
/// checkpoint index across `[bom_len..size]` using up to 4 parallel workers.
pub fn probe_and_index(
    path: &Path,
    progress: Option<&ReadProgress>,
) -> Result<LargeOpenOutcome, LargeOpenError> {
    probe_and_index_with_cap(path, progress, LINE_READONLY_CAP)
}

pub(crate) fn probe_and_index_with_cap(
    path: &Path,
    progress: Option<&ReadProgress>,
    line_readonly_cap: u64,
) -> Result<LargeOpenOutcome, LargeOpenError> {
    if progress.is_some_and(ReadProgress::is_cancelled) {
        return Err(LargeOpenError::Cancelled);
    }

    let reader = Arc::new(DiskReader::open(path)?);
    let snapshot = reader.snapshot()?;
    let size = snapshot.size;
    if let Some(p) = progress {
        p.begin(size);
    }

    let preview_len = (size as usize).min(PREVIEW_BYTES);
    let mut preview_buf = vec![0u8; preview_len];
    let n_prev = reader.read_exact_at(0, &mut preview_buf)?;
    preview_buf.truncate(n_prev);

    let sniff_len = preview_buf.len().min(BINARY_SNIFF_BYTES);
    if memchr::memchr(0, &preview_buf[..sniff_len]).is_some() {
        return Ok(LargeOpenOutcome::Binary { size_bytes: size });
    }

    let bom_len: u64 = if preview_buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let preview_body = &preview_buf[bom_len as usize..];
    let line_ending = detect_line_ending(preview_body);
    let opening_prefix =
        build_opening_prefix(preview_body, size > preview_buf.len() as u64, line_ending);
    if let Some(p) = progress {
        p.publish_prefix(opening_prefix);
    }

    let content_len = size.saturating_sub(bom_len);
    if content_len == 0 {
        return Ok(LargeOpenOutcome::Indexed(IndexedFile {
            path: path.to_path_buf(),
            reader,
            snapshot,
            bom_len,
            line_ending,
            checkpoints: Arc::new(vec![Checkpoint {
                line: 0,
                byte: 0,
                char_offset: 0,
            }]),
            total_lines: 1,
            total_chars: 0,
            lossy_utf8: false,
            has_oversized_line: false,
        }));
    }

    let segments = plan_segments(&reader, bom_len, content_len)?;
    let scans: Vec<SegmentScan> = if segments.len() <= 1 {
        let (seg_start, seg_end) = segments[0];
        vec![scan_segment(
            &reader,
            bom_len,
            seg_start,
            seg_end,
            line_readonly_cap,
            progress,
        )?]
    } else {
        std::thread::scope(|s| {
            let handles: Vec<_> = segments
                .into_iter()
                .map(|(seg_start, seg_end)| {
                    let reader = Arc::clone(&reader);
                    s.spawn(move || {
                        scan_segment(
                            &reader,
                            bom_len,
                            seg_start,
                            seg_end,
                            line_readonly_cap,
                            progress,
                        )
                    })
                })
                .collect();
            let mut out = Vec::with_capacity(handles.len());
            for h in handles {
                let res = h
                    .join()
                    .map_err(|_| LargeOpenError::Io(io::Error::other("indexer thread panicked")))?;
                out.push(res?);
            }
            Ok::<Vec<SegmentScan>, LargeOpenError>(out)
        })?
    };

    // Merge segment checkpoints with cumulative line & char offsets.
    let mut checkpoints = Vec::new();
    checkpoints.push(Checkpoint {
        line: 0,
        byte: 0,
        char_offset: 0,
    });
    let mut cum_lines = 0u64;
    let mut cum_chars = 0u64;
    let mut lossy_utf8 = false;
    let mut has_oversized_line = false;
    let mut prev_trailing = 0u64;

    for (seg_idx, seg) in scans.into_iter().enumerate() {
        if seg_idx > 0
            && prev_trailing.saturating_add(seg.max_leading_line_bytes) > line_readonly_cap
        {
            has_oversized_line = true;
        }
        lossy_utf8 |= seg.lossy_utf8;
        has_oversized_line |= seg.has_oversized_line;
        for mut cp in seg.checkpoints {
            cp.line += cum_lines;
            cp.char_offset += cum_chars;
            if checkpoints.last().is_none_or(|last| last.byte < cp.byte) {
                checkpoints.push(cp);
            }
        }
        cum_lines += seg.newlines;
        cum_chars += seg.chars;
        prev_trailing = seg.trailing_line_bytes;
    }
    checkpoints.shrink_to_fit();

    // Ensure the file was not truncated or overwritten at head while indexing.
    let cur_len = reader.file_len()?;
    if cur_len < size {
        return Err(LargeOpenError::OriginalChanged);
    }
    if !snapshot.head_sample.is_empty() {
        let mut head_verify = vec![0u8; snapshot.head_sample.len()];
        let n = reader.read_exact_at(0, &mut head_verify)?;
        if n != snapshot.head_sample.len() || head_verify != snapshot.head_sample {
            return Err(LargeOpenError::OriginalChanged);
        }
    }

    Ok(LargeOpenOutcome::Indexed(IndexedFile {
        path: path.to_path_buf(),
        reader,
        snapshot,
        bom_len,
        line_ending,
        checkpoints: Arc::new(checkpoints),
        total_lines: cum_lines + 1,
        total_chars: cum_chars,
        lossy_utf8,
        has_oversized_line,
    }))
}

fn detect_line_ending(body: &[u8]) -> LineEnding {
    match memchr::memchr(b'\n', body) {
        Some(idx) if idx > 0 && body[idx - 1] == b'\r' => LineEnding::CrLf,
        _ => LineEnding::Lf,
    }
}

fn build_opening_prefix(
    body: &[u8],
    has_more_bytes: bool,
    line_ending: LineEnding,
) -> OpeningPrefix {
    // Trim incomplete trailing UTF-8 sequence if the 64 KiB slice cut mid-codepoint.
    let (text, lossy_utf8) = match std::str::from_utf8(body) {
        Ok(s) => (s.to_string(), false),
        Err(e) if has_more_bytes && e.error_len().is_none() => {
            let valid = std::str::from_utf8(&body[..e.valid_up_to()]).unwrap_or("");
            (valid.to_string(), false)
        }
        Err(_) => (String::from_utf8_lossy(body).into_owned(), true),
    };
    let mut lines = Vec::new();
    for line in text.split('\n').take(PREVIEW_ROWS) {
        lines.push(line.strip_suffix('\r').unwrap_or(line).to_string());
    }
    OpeningPrefix {
        lines,
        lossy_utf8,
        line_ending,
    }
}

/// Partition `[0..content_len]` into up to 4 segments aligned strictly on `\n` boundaries so
/// no UTF-8 codepoint or CRLF pair is split across segments.
fn plan_segments(
    reader: &DiskReader,
    bom_len: u64,
    content_len: u64,
) -> io::Result<Vec<(u64, u64)>> {
    let max_threads = std::thread::available_parallelism()
        .map(|n| n.get().min(4))
        .unwrap_or(2)
        .max(1);
    let target_workers = ((content_len / SEGMENT_MIN) as usize).clamp(1, max_threads);
    if target_workers <= 1 {
        return Ok(vec![(0, content_len)]);
    }

    let step = content_len / target_workers as u64;
    let mut boundaries = vec![0u64];
    let mut probe = vec![0u8; 64 * 1024];
    for w in 1..target_workers {
        let mut cursor = (w as u64) * step;
        if cursor <= *boundaries.last().unwrap_or(&0) {
            continue;
        }
        // Advance to the byte right after the next `\n` so the segment starts on a clean line.
        let mut found = None;
        while cursor < content_len {
            let want = ((content_len - cursor) as usize).min(probe.len());
            let n = reader.read_exact_at(bom_len + cursor, &mut probe[..want])?;
            if n == 0 {
                break;
            }
            if let Some(pos) = memchr::memchr(b'\n', &probe[..n]) {
                let next = cursor + pos as u64 + 1;
                if next < content_len {
                    found = Some(next);
                }
                break;
            }
            cursor += n as u64;
        }
        if let Some(b) = found
            && b > *boundaries.last().unwrap_or(&0)
        {
            boundaries.push(b);
        }
    }
    boundaries.push(content_len);
    Ok(boundaries.windows(2).map(|w| (w[0], w[1])).collect())
}

/// Incrementally scan only a newly appended byte range `[start_content_byte..end_content_byte]`
/// (relative to `bom_len`) for `LargeText::check_and_grow`.
pub(crate) fn scan_appended_tail(
    reader: &DiskReader,
    bom_len: u64,
    start_content_byte: u64,
    end_content_byte: u64,
    line_readonly_cap: u64,
) -> Result<SegmentScan, LargeOpenError> {
    scan_segment(
        reader,
        bom_len,
        start_content_byte,
        end_content_byte,
        line_readonly_cap,
        None,
    )
}

fn scan_segment(
    reader: &DiskReader,
    bom_len: u64,
    seg_start: u64,
    seg_end: u64,
    line_readonly_cap: u64,
    progress: Option<&ReadProgress>,
) -> Result<SegmentScan, LargeOpenError> {
    let mut checkpoints = Vec::new();
    let mut buf = vec![0u8; SCAN_CHUNK];
    let mut carry: Vec<u8> = Vec::with_capacity(4);
    let mut cursor = seg_start;

    let mut newlines = 0u64;
    let mut chars = 0u64;
    let mut lossy_utf8 = false;
    let mut has_oversized_line = false;
    let mut cur_line_bytes = 0u64;
    let mut first_line_done = false;
    let mut max_leading_line_bytes = 0u64;

    let mut last_cp_line = 0u64;
    let mut last_cp_byte = seg_start;

    while cursor < seg_end {
        if progress.is_some_and(ReadProgress::is_cancelled) {
            return Err(LargeOpenError::Cancelled);
        }
        let remain = (seg_end - cursor) as usize;
        let to_read = remain.min(SCAN_CHUNK);
        let n = reader.read_exact_at(bom_len + cursor, &mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        if let Some(p) = progress {
            p.add_read(n as u64);
        }
        let is_last_chunk = cursor + n as u64 >= seg_end;

        // Combine any incomplete trailing UTF-8 bytes from the prior chunk.
        let combined_owned: Vec<u8>;
        let chunk_base_byte: u64;
        let slice: &[u8] = if carry.is_empty() {
            chunk_base_byte = cursor;
            &buf[..n]
        } else {
            chunk_base_byte = cursor - carry.len() as u64;
            let mut tmp = Vec::with_capacity(carry.len() + n);
            tmp.extend_from_slice(&carry);
            tmp.extend_from_slice(&buf[..n]);
            carry.clear();
            combined_owned = tmp;
            &combined_owned
        };
        cursor += n as u64;

        // Determine how many bytes we can safely validate right now (defer trailing incomplete UTF-8
        // sequence up to 3 bytes if more chunks remain in this segment).
        let process_len = if is_last_chunk {
            slice.len()
        } else {
            complete_utf8_prefix_len(slice)
        };
        if process_len < slice.len() {
            carry.extend_from_slice(&slice[process_len..]);
        }
        let work = &slice[..process_len];

        // Process line-by-line within `work` using memchr for speed.
        let mut pos = 0usize;
        while pos < work.len() {
            match memchr::memchr(b'\n', &work[pos..]) {
                Some(rel_nl) => {
                    let seg_slice = &work[pos..pos + rel_nl + 1];
                    let (seg_chars, seg_lossy) = count_utf8_chars(seg_slice);
                    lossy_utf8 |= seg_lossy;
                    chars += seg_chars;
                    cur_line_bytes += seg_slice.len() as u64;
                    if !first_line_done {
                        max_leading_line_bytes = cur_line_bytes;
                        first_line_done = true;
                    }
                    if cur_line_bytes > line_readonly_cap {
                        has_oversized_line = true;
                    }
                    cur_line_bytes = 0;
                    newlines += 1;
                    pos += rel_nl + 1;

                    let line_start_byte = chunk_base_byte + pos as u64;
                    let lines_gap = newlines - last_cp_line;
                    let bytes_gap = line_start_byte - last_cp_byte;
                    if (lines_gap >= CHECKPOINT_LINES && bytes_gap >= CHECKPOINT_MIN_BYTES)
                        || bytes_gap >= CHECKPOINT_BYTES
                    {
                        checkpoints.push(Checkpoint {
                            line: newlines,
                            byte: line_start_byte,
                            char_offset: chars,
                        });
                        last_cp_line = newlines;
                        last_cp_byte = line_start_byte;
                    }
                }
                None => {
                    let tail_slice = &work[pos..];
                    let (seg_chars, seg_lossy) = count_utf8_chars(tail_slice);
                    lossy_utf8 |= seg_lossy;
                    chars += seg_chars;
                    cur_line_bytes += tail_slice.len() as u64;
                    if !first_line_done {
                        max_leading_line_bytes = cur_line_bytes;
                    }
                    if cur_line_bytes > line_readonly_cap {
                        has_oversized_line = true;
                    }
                    break;
                }
            }
        }
    }

    Ok(SegmentScan {
        checkpoints,
        newlines,
        chars,
        lossy_utf8,
        has_oversized_line,
        max_leading_line_bytes,
        trailing_line_bytes: cur_line_bytes,
    })
}

/// Return the longest prefix length of `bytes` that does not end in an incomplete UTF-8 sequence.
pub(crate) fn complete_utf8_prefix_len(bytes: &[u8]) -> usize {
    let len = bytes.len();
    if len == 0 {
        return 0;
    }
    let check = len.min(4);
    let tail = &bytes[len - check..];
    for back in 1..=check {
        let b = tail[check - back];
        if (b & 0b1100_0000) != 0b1000_0000 {
            let expected = if b < 0x80 {
                1
            } else if (b & 0b1110_0000) == 0b1100_0000 {
                2
            } else if (b & 0b1111_0000) == 0b1110_0000 {
                3
            } else if (b & 0b1111_1000) == 0b1111_0000 {
                4
            } else {
                1
            };
            if back < expected {
                return len - back;
            }
            return len;
        }
    }
    len
}

/// Count UTF-8 characters (with lossy replacement count when invalid) and report whether
/// any invalid UTF-8 byte sequences were encountered.
pub(crate) fn count_utf8_chars(bytes: &[u8]) -> (u64, bool) {
    if bytes.is_ascii() {
        return (bytes.len() as u64, false);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.chars().count() as u64, false),
        Err(_) => (String::from_utf8_lossy(bytes).chars().count() as u64, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PREVIEW_BYTES, SCAN_CHUNK};
    use tempfile::TempDir;

    #[test]
    fn indexes_lf_crlf_bom_multibyte_utf8_and_chunk_boundaries() {
        let dir = TempDir::new().expect("tempdir");

        // 1. Multibyte CJK char straddling 64 KiB preview boundary AND 1 MiB scan chunk boundary,
        //    plus a CRLF split right across the 1 MiB scan chunk boundary.
        let path = dir.path().join("boundaries.txt");
        let mut content = Vec::new();
        // UTF-8 BOM
        content.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        // Pad to PREVIEW_BYTES - 1 so a 3-byte '你' straddles PREVIEW_BYTES (65536).
        let target_preview = PREVIEW_BYTES - 1;
        while content.len() + 20 < target_preview {
            content.extend_from_slice(b"0123456789abcdef\r\n");
        }
        while content.len() < target_preview {
            content.push(b'a');
        }
        content.extend_from_slice("你\r\n".as_bytes());
        // Pad so '\r' is at SCAN_CHUNK - 1 and '\n' is at SCAN_CHUNK (relative to BOM start).
        let target_crlf = 3 + SCAN_CHUNK - 1;
        while content.len() + 20 < target_crlf {
            content.extend_from_slice(b"line-payload-data!\r\n");
        }
        while content.len() < target_crlf {
            content.push(b'x');
        }
        content.extend_from_slice(b"\r\n");
        // Pad to next chunk boundary for a straddling 3-byte CJK char.
        let target_cjk = 3 + 2 * SCAN_CHUNK - 1;
        while content.len() + 20 < target_cjk {
            content.extend_from_slice(b"second-segment-ln!\r\n");
        }
        while content.len() < target_cjk {
            content.push(b'z');
        }
        content.extend_from_slice("界后尾无换行".as_bytes());

        std::fs::write(&path, &content).expect("write");

        let progress = ReadProgress::default();
        let LargeOpenOutcome::Indexed(indexed) =
            probe_and_index(&path, Some(&progress)).expect("index")
        else {
            panic!("expected Indexed");
        };

        assert_eq!(indexed.bom_len, 3);
        assert_eq!(indexed.line_ending, LineEnding::CrLf);
        assert!(
            !indexed.lossy_utf8,
            "valid UTF-8 straddling chunk boundaries must not be flagged lossy"
        );
        assert!(!indexed.has_oversized_line);
        assert!(progress.prefix().is_some());

        let text = std::str::from_utf8(&content[3..]).expect("utf8");
        let expected_lines = memchr::memchr_iter(b'\n', text.as_bytes()).count() as u64 + 1;
        let expected_chars = text.chars().count() as u64;
        assert_eq!(indexed.total_lines, expected_lines);
        assert_eq!(indexed.total_chars, expected_chars);
        assert!(!indexed.checkpoints.is_empty());
        assert_eq!(
            indexed.checkpoints[0],
            Checkpoint {
                line: 0,
                byte: 0,
                char_offset: 0
            }
        );

        // Every checkpoint must match ground truth exactly.
        for cp in indexed.checkpoints.iter() {
            let prefix = &text[..cp.byte as usize];
            let actual_lines = memchr::memchr_iter(b'\n', prefix.as_bytes()).count() as u64;
            let actual_chars = prefix.chars().count() as u64;
            assert_eq!(cp.line, actual_lines, "line mismatch at byte {}", cp.byte);
            assert_eq!(
                cp.char_offset, actual_chars,
                "char mismatch at byte {}",
                cp.byte
            );
        }
    }

    #[test]
    fn detects_binary_lossy_utf8_oversized_line_and_cancellation() {
        let dir = TempDir::new().expect("tempdir");

        // Binary (NUL in first 8 KiB)
        let bin_path = dir.path().join("bin.dat");
        std::fs::write(&bin_path, b"abc\x00def").expect("write");
        let out = probe_and_index(&bin_path, None).expect("probe");
        assert!(matches!(out, LargeOpenOutcome::Binary { size_bytes: 7 }));

        // Invalid UTF-8 -> lossy_utf8 = true (not binary)
        let latin_path = dir.path().join("latin.log");
        std::fs::write(&latin_path, b"hello \xFF\xFE world\nsecond line\n").expect("write");
        let LargeOpenOutcome::Indexed(lossy) = probe_and_index(&latin_path, None).expect("index")
        else {
            panic!("expected Indexed for lossy utf-8");
        };
        assert!(lossy.lossy_utf8);
        assert_eq!(lossy.total_lines, 3);

        // Oversized single line -> has_oversized_line = true
        let long_path = dir.path().join("long.log");
        std::fs::write(&long_path, "a".repeat(2_000)).expect("write");
        let LargeOpenOutcome::Indexed(long_idx) =
            probe_and_index_with_cap(&long_path, None, 1_024).expect("index")
        else {
            panic!("expected Indexed");
        };
        assert!(long_idx.has_oversized_line);

        // Pre-cancelled progress -> Cancelled
        let progress = ReadProgress::default();
        progress.cancel();
        let err = probe_and_index(&long_path, Some(&progress)).unwrap_err();
        assert!(matches!(err, LargeOpenError::Cancelled));
    }
}
