// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Disk-backed Piece Table (`LargeText`) with bounded memoized line-offset lookup,
//! horizontal window slicing, bounded undo/redo history, and bounded clipboard extraction.

use crate::index::{
    Checkpoint, IndexedFile, complete_utf8_prefix_len, count_utf8_chars, scan_appended_tail,
};
use crate::reader::{DiskReader, FileSnapshot, IntegrityState};
use crate::save::{SaveError, save_large_text_atomic};
use crate::{LINE_READONLY_CAP, LineEnding, MAX_UNDO_BYTES, MEMO_CAP, ReadOnlyReason};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const STREAM_BUF_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineWindow {
    pub text: String,
    pub total_chars: usize,
    pub truncated_left: bool,
    pub truncated_right: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyLimitExceeded {
    pub requested_bytes: u64,
    pub max_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    ReadOnly(ReadOnlyReason),
    OutOfBounds,
    Io(String),
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReadOnly(reason) => write!(f, "File is read-only ({reason:?})"),
            Self::OutOfBounds => write!(f, "Edit range out of bounds"),
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for EditError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrowOutcome {
    Unchanged,
    Appended { added_lines: u64, new_size: u64 },
    NeedsReload,
    DirtyConflict(IntegrityState),
}

#[derive(Clone)]
pub struct LargeTextSnapshot {
    pub(crate) reader: Arc<DiskReader>,
    pub(crate) bom_len: u64,
    pub(crate) pieces: Arc<Vec<Piece>>,
    pub(crate) added: Arc<String>,
    pub(crate) total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Original,
    Added,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Piece {
    pub source: Source,
    /// Byte offset relative to `bom_len` (for `Original`) or into `added` (for `Added`).
    pub start: u64,
    pub bytes: u64,
    pub chars: u64,
    pub newlines: u64,
    /// For `Original` pieces: cumulative newlines and chars in the original file at `start`.
    pub orig_line: u64,
    pub orig_char: u64,
}

#[derive(Debug, Clone, Copy)]
struct LineLoc {
    piece_idx: usize,
    byte_in_piece: u64,
    doc_char: u64,
}

#[derive(Debug, Default)]
struct LineMemo {
    entries: HashMap<usize, LineLoc>,
    order: VecDeque<usize>,
}

impl LineMemo {
    fn get(&self, line: usize) -> Option<LineLoc> {
        self.entries.get(&line).copied()
    }

    fn insert(&mut self, line: usize, loc: LineLoc) {
        if let std::collections::hash_map::Entry::Occupied(mut e) = self.entries.entry(line) {
            e.insert(loc);
            return;
        }
        while self.entries.len() >= MEMO_CAP {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            } else {
                break;
            }
        }
        self.entries.insert(line, loc);
        self.order.push_back(line);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

#[derive(Debug, Clone)]
struct UndoEntry {
    prev_pieces: Vec<Piece>,
    prev_total_chars: u64,
    prev_total_newlines: u64,
    prev_caret: usize,
    next_pieces: Vec<Piece>,
    next_total_chars: u64,
    next_total_newlines: u64,
    next_caret: usize,
    prev_edit_gen: u64,
    next_edit_gen: u64,
    mem_bytes: usize,
}

pub struct LargeText {
    pub(crate) path: PathBuf,
    pub(crate) reader: Arc<DiskReader>,
    pub(crate) snapshot: FileSnapshot,
    pub(crate) bom_len: u64,
    pub(crate) line_ending: LineEnding,
    pub(crate) checkpoints: Arc<Vec<Checkpoint>>,
    pub(crate) pieces: Vec<Piece>,
    pub(crate) added: String,
    pub(crate) total_chars: u64,
    pub(crate) total_newlines: u64,
    pub(crate) readonly_reason: Option<ReadOnlyReason>,
    memo: Mutex<LineMemo>,
    undo_stack: VecDeque<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    undo_bytes: usize,
    clean_edit_gen: u64,
    current_edit_gen: u64,
    next_gen_seq: u64,
}

impl LargeText {
    pub fn from_indexed(indexed: IndexedFile) -> Self {
        let content_bytes = indexed.snapshot.size.saturating_sub(indexed.bom_len);
        let total_newlines = indexed.total_lines.saturating_sub(1);
        let pieces = if content_bytes > 0 {
            vec![Piece {
                source: Source::Original,
                start: 0,
                bytes: content_bytes,
                chars: indexed.total_chars,
                newlines: total_newlines,
                orig_line: 0,
                orig_char: 0,
            }]
        } else {
            Vec::new()
        };
        let readonly_reason = if indexed.lossy_utf8 {
            Some(ReadOnlyReason::LossyUtf8)
        } else if indexed.has_oversized_line {
            Some(ReadOnlyReason::OversizedLine)
        } else {
            None
        };
        Self {
            path: indexed.path,
            reader: indexed.reader,
            snapshot: indexed.snapshot,
            bom_len: indexed.bom_len,
            line_ending: indexed.line_ending,
            checkpoints: indexed.checkpoints,
            pieces,
            added: String::new(),
            total_chars: indexed.total_chars,
            total_newlines,
            readonly_reason,
            memo: Mutex::new(LineMemo::default()),
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            undo_bytes: 0,
            clean_edit_gen: 0,
            current_edit_gen: 0,
            next_gen_seq: 1,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_size(&self) -> u64 {
        self.snapshot.size
    }

    pub fn line_count(&self) -> usize {
        (self.total_newlines + 1) as usize
    }

    pub fn total_chars(&self) -> usize {
        self.total_chars as usize
    }

    pub fn is_dirty(&self) -> bool {
        self.current_edit_gen != self.clean_edit_gen
    }

    pub fn is_readonly(&self) -> bool {
        self.readonly_reason.is_some()
    }

    pub fn readonly_reason(&self) -> Option<ReadOnlyReason> {
        self.readonly_reason
    }

    pub fn set_user_readonly(&mut self, locked: bool) {
        if locked {
            if self.readonly_reason.is_none() {
                self.readonly_reason = Some(ReadOnlyReason::UserLocked);
            }
        } else if self.readonly_reason == Some(ReadOnlyReason::UserLocked) {
            self.readonly_reason = None;
        }
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn checkpoint_heap_bytes(&self) -> usize {
        self.checkpoints.capacity() * std::mem::size_of::<Checkpoint>()
    }

    pub fn undo_bytes(&self) -> usize {
        self.undo_bytes
    }

    pub fn line_to_char(&self, line_idx: usize) -> usize {
        if line_idx == 0 {
            return 0;
        }
        if line_idx >= self.line_count() {
            return self.total_chars();
        }
        match self.locate_line_start(line_idx) {
            Ok(loc) => loc.doc_char as usize,
            Err(_) => self.total_chars(),
        }
    }

    pub fn char_to_line_col(&self, char_idx: usize) -> (usize, usize) {
        let target = (char_idx as u64).min(self.total_chars);
        if target == 0 {
            return (0, 0);
        }
        let mut cum_chars = 0u64;
        let mut cum_lines = 0u64;
        for piece in &self.pieces {
            if cum_chars + piece.chars >= target {
                let rel_char = target - cum_chars;
                let nl_before = if rel_char == 0 {
                    0
                } else if rel_char == piece.chars {
                    piece.newlines
                } else {
                    self.split_piece_offset_by_char(piece, rel_char)
                        .map(|(_, nl)| nl)
                        .unwrap_or(0)
                };
                let line = (cum_lines + nl_before) as usize;
                let line_start = self.line_to_char(line);
                let col = (target as usize).saturating_sub(line_start);
                return (line, col);
            }
            cum_chars += piece.chars;
            cum_lines += piece.newlines;
        }
        let last_line = self.line_count().saturating_sub(1);
        let line_start = self.line_to_char(last_line);
        (last_line, (target as usize).saturating_sub(line_start))
    }

    pub fn read_line_window(
        &self,
        line_idx: usize,
        char_offset: usize,
        max_chars: usize,
    ) -> io::Result<LineWindow> {
        if line_idx >= self.line_count() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "line index {line_idx} out of bounds (line_count = {})",
                    self.line_count()
                ),
            ));
        }

        let start_loc = self.locate_line_start(line_idx)?;
        let mut out = String::new();
        let mut display_chars: usize = 0;
        let mut raw_chars: u64 = 0;
        let mut pending_cr = false;

        let mut p_idx = start_loc.piece_idx;
        let mut byte_in_piece = start_loc.byte_in_piece;
        let mut carry: Vec<u8> = Vec::with_capacity(4);
        let mut disk_buf = vec![0u8; STREAM_BUF_BYTES];
        let mut found_nl = false;
        let mut next_loc: Option<LineLoc> = None;

        while p_idx < self.pieces.len() && !found_nl {
            let piece = self.pieces[p_idx];
            while byte_in_piece < piece.bytes && !found_nl {
                let remain = (piece.bytes - byte_in_piece) as usize;
                let chunk_len = remain.min(STREAM_BUF_BYTES);
                let raw_slice: &[u8] = match piece.source {
                    Source::Original => {
                        let n = self.reader.read_exact_at(
                            self.bom_len + piece.start + byte_in_piece,
                            &mut disk_buf[..chunk_len],
                        )?;
                        if n == 0 {
                            byte_in_piece = piece.bytes;
                            break;
                        }
                        &disk_buf[..n]
                    }
                    Source::Added => {
                        let s = (piece.start + byte_in_piece) as usize;
                        &self.added.as_bytes()[s..s + chunk_len]
                    }
                };
                let read_len = raw_slice.len();
                let is_piece_end = byte_in_piece + read_len as u64 >= piece.bytes;
                let is_doc_end = is_piece_end && p_idx + 1 >= self.pieces.len();

                // Check if `\n` appears in this raw slice; we only process up to `\n`.
                let nl_pos = memchr::memchr(b'\n', raw_slice);
                let slice_to_nl = match nl_pos {
                    Some(pos) => &raw_slice[..pos],
                    None => raw_slice,
                };

                let combined: Vec<u8>;
                let data: &[u8] = if carry.is_empty() {
                    slice_to_nl
                } else {
                    let mut tmp = Vec::with_capacity(carry.len() + slice_to_nl.len());
                    tmp.extend_from_slice(&carry);
                    tmp.extend_from_slice(slice_to_nl);
                    carry.clear();
                    combined = tmp;
                    &combined
                };

                let process_len = if nl_pos.is_some() || is_doc_end {
                    data.len()
                } else {
                    complete_utf8_prefix_len(data)
                };
                if process_len < data.len() {
                    carry.extend_from_slice(&data[process_len..]);
                }
                let work = &data[..process_len];

                // If we had a trailing `\r` from the previous chunk, flush it now because
                // either there are non-`\n` bytes here or we hit `\n` immediately.
                if pending_cr && !work.is_empty() {
                    push_window_char(&mut out, '\r', display_chars, char_offset, max_chars);
                    display_chars += 1;
                    raw_chars += 1;
                    pending_cr = false;
                }

                // Hold back a single trailing `\r` if it could precede `\n`.
                let (body, ends_with_cr) = if work.last() == Some(&b'\r') {
                    (&work[..work.len() - 1], true)
                } else {
                    (work, false)
                };

                if !body.is_empty() {
                    let consumed_chars = feed_line_window(
                        body,
                        &mut out,
                        &mut display_chars,
                        char_offset,
                        max_chars,
                    );
                    raw_chars += consumed_chars as u64;
                }

                if let Some(pos) = nl_pos {
                    // Any trailing `\r` right before `\n` is part of CRLF: count in raw_chars
                    // (for doc_char offset) but omit from display_chars and out!
                    if pending_cr {
                        raw_chars += 1;
                        pending_cr = false;
                    }
                    if ends_with_cr {
                        raw_chars += 1;
                    }
                    // Count the `\n` itself in raw_chars.
                    raw_chars += 1;
                    found_nl = true;

                    let after_nl = byte_in_piece + pos as u64 + 1;
                    let (next_p, next_b) =
                        if after_nl >= piece.bytes && p_idx + 1 < self.pieces.len() {
                            (p_idx + 1, 0)
                        } else {
                            (p_idx, after_nl)
                        };
                    next_loc = Some(LineLoc {
                        piece_idx: next_p,
                        byte_in_piece: next_b,
                        doc_char: start_loc.doc_char + raw_chars,
                    });
                } else {
                    if ends_with_cr {
                        pending_cr = true;
                    }
                    byte_in_piece += read_len as u64;
                }
            }
            if !found_nl {
                p_idx += 1;
                byte_in_piece = 0;
            }
        }

        // Flush any remaining pending `\r` or incomplete carry at EOF (not followed by `\n`).
        if !found_nl {
            if pending_cr {
                push_window_char(&mut out, '\r', display_chars, char_offset, max_chars);
                display_chars += 1;
            }
            if !carry.is_empty() {
                feed_line_window(&carry, &mut out, &mut display_chars, char_offset, max_chars);
            }
        }

        if let Some(loc) = next_loc
            && let Ok(mut memo) = self.memo.lock()
        {
            memo.insert(line_idx + 1, loc);
        }

        let shown = out.chars().count();
        let truncated_left = char_offset > 0 && display_chars > 0;
        let truncated_right = char_offset.saturating_add(shown) < display_chars;
        Ok(LineWindow {
            text: out,
            total_chars: display_chars,
            truncated_left,
            truncated_right,
        })
    }

    pub fn replace_range(
        &mut self,
        char_range: Range<usize>,
        text: &str,
    ) -> Result<usize, EditError> {
        if let Some(reason) = self.readonly_reason {
            return Err(EditError::ReadOnly(reason));
        }
        let total = self.total_chars();
        if char_range.start > char_range.end || char_range.end > total {
            return Err(EditError::OutOfBounds);
        }
        if char_range.start == char_range.end && text.is_empty() {
            return Ok(char_range.start);
        }

        let prev_pieces = self.pieces.clone();
        let prev_total_chars = self.total_chars;
        let prev_total_newlines = self.total_newlines;
        let prev_edit_gen = self.current_edit_gen;

        let mut next_pieces = self.pieces.clone();
        let start_idx = self
            .split_pieces_at_char(&mut next_pieces, char_range.start as u64)
            .map_err(|e| EditError::Io(e.to_string()))?;
        let end_idx = self
            .split_pieces_at_char(&mut next_pieces, char_range.end as u64)
            .map_err(|e| EditError::Io(e.to_string()))?;

        let new_chars = text.chars().count();
        let added_bytes = text.len();
        if !text.is_empty() {
            let add_start = self.added.len() as u64;
            self.added.push_str(text);
            let add_newlines = memchr::memchr_iter(b'\n', text.as_bytes()).count() as u64;
            let new_piece = Piece {
                source: Source::Added,
                start: add_start,
                bytes: added_bytes as u64,
                chars: new_chars as u64,
                newlines: add_newlines,
                orig_line: 0,
                orig_char: 0,
            };
            next_pieces.splice(start_idx..end_idx, std::iter::once(new_piece));
            // Coalesce adjacent contiguous Added pieces to keep piece count small during typing.
            if start_idx > 0
                && start_idx < next_pieces.len()
                && next_pieces[start_idx - 1].source == Source::Added
                && next_pieces[start_idx].source == Source::Added
                && next_pieces[start_idx - 1].start + next_pieces[start_idx - 1].bytes
                    == next_pieces[start_idx].start
            {
                let cur = next_pieces.remove(start_idx);
                let prev = &mut next_pieces[start_idx - 1];
                prev.bytes += cur.bytes;
                prev.chars += cur.chars;
                prev.newlines += cur.newlines;
            }
        } else {
            next_pieces.drain(start_idx..end_idx);
        }

        let next_total_chars: u64 = next_pieces.iter().map(|p| p.chars).sum();
        let next_total_newlines: u64 = next_pieces.iter().map(|p| p.newlines).sum();
        let next_caret = char_range.start + new_chars;
        let next_edit_gen = self.next_gen_seq;
        self.next_gen_seq += 1;

        let mem_bytes = added_bytes
            .saturating_add((prev_pieces.len() + next_pieces.len()) * std::mem::size_of::<Piece>());

        self.pieces = next_pieces.clone();
        self.total_chars = next_total_chars;
        self.total_newlines = next_total_newlines;
        self.current_edit_gen = next_edit_gen;
        self.redo_stack.clear();
        self.clear_memo();

        if mem_bytes <= MAX_UNDO_BYTES {
            self.undo_stack.push_back(UndoEntry {
                prev_pieces,
                prev_total_chars,
                prev_total_newlines,
                prev_caret: char_range.end,
                next_pieces,
                next_total_chars,
                next_total_newlines,
                next_caret,
                prev_edit_gen,
                next_edit_gen,
                mem_bytes,
            });
            self.undo_bytes += mem_bytes;
            while self.undo_bytes > MAX_UNDO_BYTES {
                if let Some(evicted) = self.undo_stack.pop_front() {
                    self.undo_bytes = self.undo_bytes.saturating_sub(evicted.mem_bytes);
                } else {
                    self.undo_bytes = 0;
                    break;
                }
            }
        } else {
            self.undo_stack.clear();
            self.undo_bytes = 0;
        }

        Ok(next_caret)
    }

    pub fn undo(&mut self) -> Option<usize> {
        let entry = self.undo_stack.pop_back()?;
        self.undo_bytes = self.undo_bytes.saturating_sub(entry.mem_bytes);
        self.pieces = entry.prev_pieces.clone();
        self.total_chars = entry.prev_total_chars;
        self.total_newlines = entry.prev_total_newlines;
        self.current_edit_gen = entry.prev_edit_gen;
        let caret = entry.prev_caret;
        self.redo_stack.push(entry);
        self.clear_memo();
        Some(caret)
    }

    pub fn redo(&mut self) -> Option<usize> {
        let entry = self.redo_stack.pop()?;
        self.pieces = entry.next_pieces.clone();
        self.total_chars = entry.next_total_chars;
        self.total_newlines = entry.next_total_newlines;
        self.current_edit_gen = entry.next_edit_gen;
        let caret = entry.next_caret;
        if entry.mem_bytes <= MAX_UNDO_BYTES {
            self.undo_bytes += entry.mem_bytes;
            self.undo_stack.push_back(entry);
            while self.undo_bytes > MAX_UNDO_BYTES {
                if let Some(evicted) = self.undo_stack.pop_front() {
                    self.undo_bytes = self.undo_bytes.saturating_sub(evicted.mem_bytes);
                } else {
                    self.undo_bytes = 0;
                    break;
                }
            }
        }
        self.clear_memo();
        Some(caret)
    }

    pub fn extract_range(
        &self,
        char_range: Range<usize>,
        max_bytes: usize,
    ) -> Result<String, CopyLimitExceeded> {
        let total = self.total_chars();
        let start = char_range.start.min(total) as u64;
        let end = char_range.end.min(total).max(start as usize) as u64;
        if start == end {
            return Ok(String::new());
        }

        // First compute exact byte spans across pieces before allocating the output string.
        let mut spans: Vec<(Source, u64, u64)> = Vec::new();
        let mut requested_bytes: u64 = 0;
        let mut cum_chars: u64 = 0;

        for piece in &self.pieces {
            let p_start = cum_chars;
            let p_end = cum_chars + piece.chars;
            cum_chars = p_end;
            if p_end <= start {
                continue;
            }
            if p_start >= end {
                break;
            }
            let local_c0 = start.saturating_sub(p_start);
            let local_c1 = end.min(p_end) - p_start;

            let b0 = if local_c0 == 0 {
                0
            } else {
                match self.split_piece_offset_by_char(piece, local_c0) {
                    Ok((b, _)) => b,
                    Err(_) => return Ok(String::new()),
                }
            };
            let b1 = if local_c1 == piece.chars {
                piece.bytes
            } else {
                match self.split_piece_offset_by_char(piece, local_c1) {
                    Ok((b, _)) => b,
                    Err(_) => return Ok(String::new()),
                }
            };
            let len = b1.saturating_sub(b0);
            requested_bytes = requested_bytes.saturating_add(len);
            if requested_bytes > max_bytes as u64 {
                return Err(CopyLimitExceeded {
                    requested_bytes,
                    max_bytes,
                });
            }
            spans.push((piece.source, piece.start + b0, len));
        }

        let mut raw = Vec::with_capacity(requested_bytes as usize);
        for (source, byte_start, byte_len) in spans {
            let len = byte_len as usize;
            match source {
                Source::Original => {
                    let old_len = raw.len();
                    raw.resize(old_len + len, 0);
                    let Ok(n) = self
                        .reader
                        .read_exact_at(self.bom_len + byte_start, &mut raw[old_len..])
                    else {
                        raw.truncate(old_len);
                        continue;
                    };
                    raw.truncate(old_len + n);
                }
                Source::Added => {
                    let s = byte_start as usize;
                    raw.extend_from_slice(&self.added.as_bytes()[s..s + len]);
                }
            }
        }

        match String::from_utf8(raw) {
            Ok(s) => Ok(s),
            Err(e) => Ok(String::from_utf8_lossy(e.as_bytes()).into_owned()),
        }
    }

    pub fn search_snapshot(&self) -> LargeTextSnapshot {
        let total_bytes = self.pieces.iter().map(|p| p.bytes).sum();
        LargeTextSnapshot {
            reader: Arc::clone(&self.reader),
            bom_len: self.bom_len,
            pieces: Arc::new(self.pieces.clone()),
            added: Arc::new(self.added.clone()),
            total_bytes,
        }
    }

    pub fn check_and_grow(&mut self) -> io::Result<GrowOutcome> {
        match self.reader.check_integrity(&self.snapshot) {
            IntegrityState::Unchanged => Ok(GrowOutcome::Unchanged),
            IntegrityState::BackingCorrupted => {
                if self.is_dirty() {
                    Ok(GrowOutcome::DirtyConflict(IntegrityState::BackingCorrupted))
                } else {
                    Ok(GrowOutcome::NeedsReload)
                }
            }
            IntegrityState::TailAppended { new_len } => {
                if self.is_dirty() {
                    return Ok(GrowOutcome::DirtyConflict(IntegrityState::TailAppended {
                        new_len,
                    }));
                }
                let old_content_len = self.snapshot.size.saturating_sub(self.bom_len);
                let new_content_len = new_len.saturating_sub(self.bom_len);
                if new_content_len <= old_content_len {
                    return Ok(GrowOutcome::Unchanged);
                }

                let tail = scan_appended_tail(
                    &self.reader,
                    self.bom_len,
                    old_content_len,
                    new_content_len,
                    LINE_READONLY_CAP,
                )
                .map_err(|e| io::Error::other(e.to_string()))?;

                let base_lines = self.total_newlines;
                let base_chars = self.total_chars;
                let cps = Arc::make_mut(&mut self.checkpoints);
                for mut cp in tail.checkpoints {
                    cp.line += base_lines;
                    cp.char_offset += base_chars;
                    if cps.last().is_none_or(|last| last.byte < cp.byte) {
                        cps.push(cp);
                    }
                }

                self.total_newlines += tail.newlines;
                self.total_chars += tail.chars;
                if tail.lossy_utf8 && self.readonly_reason.is_none() {
                    self.readonly_reason = Some(ReadOnlyReason::LossyUtf8);
                } else if tail.has_oversized_line && self.readonly_reason.is_none() {
                    self.readonly_reason = Some(ReadOnlyReason::OversizedLine);
                }

                // Capture a snapshot pinned to exact `new_len` (matching the scanned range) and
                // drop any clean-state undo/redo entries referencing pre-grow byte bounds.
                self.snapshot = self.reader.snapshot_at_len(new_len)?;
                self.undo_stack.clear();
                self.redo_stack.clear();
                self.undo_bytes = 0;
                self.pieces = vec![Piece {
                    source: Source::Original,
                    start: 0,
                    bytes: new_content_len,
                    chars: self.total_chars,
                    newlines: self.total_newlines,
                    orig_line: 0,
                    orig_char: 0,
                }];
                self.clear_memo();

                Ok(GrowOutcome::Appended {
                    added_lines: tail.newlines,
                    new_size: new_len,
                })
            }
        }
    }

    pub fn save_atomic(&mut self, force_on_tail_append: bool) -> Result<u64, SaveError> {
        save_large_text_atomic(self, force_on_tail_append)
    }

    pub(crate) fn reset_from_saved(&mut self, indexed: IndexedFile) {
        let content_bytes = indexed.snapshot.size.saturating_sub(indexed.bom_len);
        let total_newlines = indexed.total_lines.saturating_sub(1);
        self.reader = indexed.reader;
        self.snapshot = indexed.snapshot;
        self.bom_len = indexed.bom_len;
        self.line_ending = indexed.line_ending;
        self.checkpoints = indexed.checkpoints;
        self.pieces = if content_bytes > 0 {
            vec![Piece {
                source: Source::Original,
                start: 0,
                bytes: content_bytes,
                chars: indexed.total_chars,
                newlines: total_newlines,
                orig_line: 0,
                orig_char: 0,
            }]
        } else {
            Vec::new()
        };
        self.added.clear();
        self.added.shrink_to_fit();
        self.total_chars = indexed.total_chars;
        self.total_newlines = total_newlines;
        self.readonly_reason = if indexed.lossy_utf8 {
            Some(ReadOnlyReason::LossyUtf8)
        } else if indexed.has_oversized_line {
            Some(ReadOnlyReason::OversizedLine)
        } else {
            None
        };
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.undo_bytes = 0;
        self.clean_edit_gen = self.current_edit_gen;
        self.clear_memo();
    }

    pub(crate) fn clear_memo(&self) {
        if let Ok(mut memo) = self.memo.lock() {
            memo.clear();
        }
    }

    fn locate_line_start(&self, line_idx: usize) -> io::Result<LineLoc> {
        if line_idx == 0 {
            return Ok(LineLoc {
                piece_idx: 0,
                byte_in_piece: 0,
                doc_char: 0,
            });
        }
        if let Ok(memo) = self.memo.lock()
            && let Some(hit) = memo.get(line_idx)
        {
            return Ok(hit);
        }

        let target_nl = line_idx as u64;
        let mut cum_nl = 0u64;
        let mut cum_chars = 0u64;

        for (p_idx, piece) in self.pieces.iter().enumerate() {
            if cum_nl + piece.newlines >= target_nl {
                let need_nl = target_nl - cum_nl;
                let (byte_in_piece, chars_in_piece) =
                    self.find_nth_newline_end_in_piece(piece, need_nl)?;
                let (final_p, final_b) =
                    if byte_in_piece >= piece.bytes && p_idx + 1 < self.pieces.len() {
                        (p_idx + 1, 0)
                    } else {
                        (p_idx, byte_in_piece)
                    };
                let loc = LineLoc {
                    piece_idx: final_p,
                    byte_in_piece: final_b,
                    doc_char: cum_chars + chars_in_piece,
                };
                if let Ok(mut memo) = self.memo.lock() {
                    memo.insert(line_idx, loc);
                }
                return Ok(loc);
            }
            cum_nl += piece.newlines;
            cum_chars += piece.chars;
        }

        Ok(LineLoc {
            piece_idx: self.pieces.len(),
            byte_in_piece: 0,
            doc_char: self.total_chars,
        })
    }

    /// Find `(byte_after_nth_nl, chars_up_to_and_including_nth_nl)` relative to `piece.start`.
    fn find_nth_newline_end_in_piece(&self, piece: &Piece, need_nl: u64) -> io::Result<(u64, u64)> {
        debug_assert!(need_nl >= 1 && need_nl <= piece.newlines);
        match piece.source {
            Source::Added => {
                let slice = &self.added.as_bytes()
                    [piece.start as usize..(piece.start + piece.bytes) as usize];
                let mut seen = 0u64;
                for pos in memchr::memchr_iter(b'\n', slice) {
                    seen += 1;
                    if seen == need_nl {
                        let byte_end = pos + 1;
                        let (chars, _) = count_utf8_chars(&slice[..byte_end]);
                        return Ok((byte_end as u64, chars));
                    }
                }
                Ok((piece.bytes, piece.chars))
            }
            Source::Original => {
                let target_orig_line = piece.orig_line + need_nl;
                // Jump to the closest checkpoint within `[piece.start .. piece.start + piece.bytes]`.
                let mut cur_byte = piece.start;
                let mut cur_line = piece.orig_line;
                let mut cur_char = piece.orig_char;

                let cp_idx = self
                    .checkpoints
                    .partition_point(|cp| cp.line <= target_orig_line);
                if cp_idx > 0 {
                    let cp = self.checkpoints[cp_idx - 1];
                    if cp.byte >= piece.start && cp.byte <= piece.start + piece.bytes {
                        cur_byte = cp.byte;
                        cur_line = cp.line;
                        cur_char = cp.char_offset;
                    }
                }

                if cur_line == target_orig_line {
                    return Ok((cur_byte - piece.start, cur_char - piece.orig_char));
                }

                let piece_end = piece.start + piece.bytes;
                let mut buf = vec![0u8; STREAM_BUF_BYTES];
                let mut carry: Vec<u8> = Vec::with_capacity(4);
                let mut scan_byte = cur_byte;

                while scan_byte < piece_end {
                    let remain = (piece_end - scan_byte) as usize;
                    let want = remain.min(STREAM_BUF_BYTES);
                    let n = self
                        .reader
                        .read_exact_at(self.bom_len + scan_byte, &mut buf[..want])?;
                    if n == 0 {
                        break;
                    }
                    let is_last = scan_byte + n as u64 >= piece_end;
                    let combined: Vec<u8>;
                    let base_byte: u64;
                    let data: &[u8] = if carry.is_empty() {
                        base_byte = scan_byte;
                        &buf[..n]
                    } else {
                        base_byte = scan_byte - carry.len() as u64;
                        let mut tmp = Vec::with_capacity(carry.len() + n);
                        tmp.extend_from_slice(&carry);
                        tmp.extend_from_slice(&buf[..n]);
                        carry.clear();
                        combined = tmp;
                        &combined
                    };
                    scan_byte += n as u64;

                    let process_len = if is_last {
                        data.len()
                    } else {
                        complete_utf8_prefix_len(data)
                    };
                    if process_len < data.len() {
                        carry.extend_from_slice(&data[process_len..]);
                    }
                    let work = &data[..process_len];

                    let mut pos = 0usize;
                    while pos < work.len() {
                        match memchr::memchr(b'\n', &work[pos..]) {
                            Some(rel) => {
                                let seg = &work[pos..pos + rel + 1];
                                let (c, _) = count_utf8_chars(seg);
                                cur_char += c;
                                cur_line += 1;
                                pos += rel + 1;
                                if cur_line == target_orig_line {
                                    let found_byte = base_byte + pos as u64;
                                    return Ok((
                                        found_byte - piece.start,
                                        cur_char - piece.orig_char,
                                    ));
                                }
                            }
                            None => {
                                let (c, _) = count_utf8_chars(&work[pos..]);
                                cur_char += c;
                                break;
                            }
                        }
                    }
                }
                Ok((piece.bytes, piece.chars))
            }
        }
    }

    /// Given `rel_char` in `0..=piece.chars`, return `(byte_offset_in_piece, newlines_before)`.
    fn split_piece_offset_by_char(&self, piece: &Piece, rel_char: u64) -> io::Result<(u64, u64)> {
        if rel_char == 0 {
            return Ok((0, 0));
        }
        if rel_char >= piece.chars {
            return Ok((piece.bytes, piece.newlines));
        }
        match piece.source {
            Source::Added => {
                let s = &self.added[piece.start as usize..(piece.start + piece.bytes) as usize];
                let byte_off = s
                    .char_indices()
                    .nth(rel_char as usize)
                    .map(|(b, _)| b)
                    .unwrap_or(s.len());
                let nl = memchr::memchr_iter(b'\n', &s.as_bytes()[..byte_off]).count() as u64;
                Ok((byte_off as u64, nl))
            }
            Source::Original => {
                let target_orig_char = piece.orig_char + rel_char;
                let mut cur_byte = piece.start;
                let mut cur_line = piece.orig_line;
                let mut cur_char = piece.orig_char;

                let cp_idx = self
                    .checkpoints
                    .partition_point(|cp| cp.char_offset <= target_orig_char);
                if cp_idx > 0 {
                    let cp = self.checkpoints[cp_idx - 1];
                    if cp.byte >= piece.start && cp.byte <= piece.start + piece.bytes {
                        cur_byte = cp.byte;
                        cur_line = cp.line;
                        cur_char = cp.char_offset;
                    }
                }

                if cur_char == target_orig_char {
                    return Ok((cur_byte - piece.start, cur_line - piece.orig_line));
                }

                let piece_end = piece.start + piece.bytes;
                let mut buf = vec![0u8; STREAM_BUF_BYTES];
                let mut carry: Vec<u8> = Vec::with_capacity(4);
                let mut scan_byte = cur_byte;

                while scan_byte < piece_end {
                    let remain = (piece_end - scan_byte) as usize;
                    let want = remain.min(STREAM_BUF_BYTES);
                    let n = self
                        .reader
                        .read_exact_at(self.bom_len + scan_byte, &mut buf[..want])?;
                    if n == 0 {
                        break;
                    }
                    let is_last = scan_byte + n as u64 >= piece_end;
                    let combined: Vec<u8>;
                    let base_byte: u64;
                    let data: &[u8] = if carry.is_empty() {
                        base_byte = scan_byte;
                        &buf[..n]
                    } else {
                        base_byte = scan_byte - carry.len() as u64;
                        let mut tmp = Vec::with_capacity(carry.len() + n);
                        tmp.extend_from_slice(&carry);
                        tmp.extend_from_slice(&buf[..n]);
                        carry.clear();
                        combined = tmp;
                        &combined
                    };
                    scan_byte += n as u64;

                    let process_len = if is_last {
                        data.len()
                    } else {
                        complete_utf8_prefix_len(data)
                    };
                    if process_len < data.len() {
                        carry.extend_from_slice(&data[process_len..]);
                    }
                    let work = &data[..process_len];
                    let (chunk_chars, _) = count_utf8_chars(work);
                    if cur_char + chunk_chars < target_orig_char {
                        cur_char += chunk_chars;
                        cur_line += memchr::memchr_iter(b'\n', work).count() as u64;
                        continue;
                    }

                    let need = (target_orig_char - cur_char) as usize;
                    let byte_in_work = advance_n_chars_lossy(work, need);
                    cur_line += memchr::memchr_iter(b'\n', &work[..byte_in_work]).count() as u64;
                    let found_byte = base_byte + byte_in_work as u64;
                    return Ok((found_byte - piece.start, cur_line - piece.orig_line));
                }

                Ok((piece.bytes, piece.newlines))
            }
        }
    }

    /// Ensure there is a piece boundary at document char offset `target_char`, returning the
    /// index of the piece starting at `target_char`.
    fn split_pieces_at_char(&self, pieces: &mut Vec<Piece>, target_char: u64) -> io::Result<usize> {
        let mut cum = 0u64;
        for idx in 0..pieces.len() {
            let p = pieces[idx];
            if target_char == cum {
                return Ok(idx);
            }
            if target_char < cum + p.chars {
                let rel_char = target_char - cum;
                let (split_byte, left_nl) = self.split_piece_offset_by_char(&p, rel_char)?;
                let left = Piece {
                    source: p.source,
                    start: p.start,
                    bytes: split_byte,
                    chars: rel_char,
                    newlines: left_nl,
                    orig_line: p.orig_line,
                    orig_char: p.orig_char,
                };
                let right = Piece {
                    source: p.source,
                    start: p.start + split_byte,
                    bytes: p.bytes - split_byte,
                    chars: p.chars - rel_char,
                    newlines: p.newlines - left_nl,
                    orig_line: p.orig_line + left_nl,
                    orig_char: p.orig_char + rel_char,
                };
                pieces[idx] = left;
                pieces.insert(idx + 1, right);
                return Ok(idx + 1);
            }
            cum += p.chars;
        }
        Ok(pieces.len())
    }
}

#[inline]
fn push_window_char(
    out: &mut String,
    ch: char,
    display_idx: usize,
    char_offset: usize,
    max_chars: usize,
) {
    if display_idx >= char_offset && display_idx < char_offset.saturating_add(max_chars) {
        out.push(ch);
    }
}

/// Feed UTF-8 bytes (possibly lossy) of a single line into the horizontal window `[char_offset .. char_offset + max_chars]`,
/// advancing `display_chars` and returning the number of characters consumed.
fn feed_line_window(
    bytes: &[u8],
    out: &mut String,
    display_chars: &mut usize,
    char_offset: usize,
    max_chars: usize,
) -> usize {
    let win_end = char_offset.saturating_add(max_chars);
    if bytes.is_ascii() {
        let len = bytes.len();
        let start = *display_chars;
        let end = start + len;
        if end > char_offset && start < win_end {
            let take_s = char_offset.saturating_sub(start);
            let take_e = win_end.min(end) - start;
            if let Ok(s) = std::str::from_utf8(&bytes[take_s..take_e]) {
                out.push_str(s);
            }
        }
        *display_chars = end;
        return len;
    }

    let text = String::from_utf8_lossy(bytes);
    let mut consumed = 0usize;
    for ch in text.chars() {
        push_window_char(out, ch, *display_chars, char_offset, max_chars);
        *display_chars += 1;
        consumed += 1;
    }
    consumed
}

/// Advance `need` UTF-8 characters (matching `from_utf8_lossy` replacement semantics) and return
/// the byte offset within `bytes`.
fn advance_n_chars_lossy(bytes: &[u8], need: usize) -> usize {
    if need == 0 {
        return 0;
    }
    if bytes.is_ascii() {
        return need.min(bytes.len());
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s
            .char_indices()
            .nth(need)
            .map(|(b, _)| b)
            .unwrap_or(bytes.len());
    }
    let mut pos = 0usize;
    let mut count = 0usize;
    while pos < bytes.len() && count < need {
        match std::str::from_utf8(&bytes[pos..]) {
            Ok(valid) => {
                for (b, _) in valid.char_indices() {
                    if count == need {
                        return pos + b;
                    }
                    count += 1;
                }
                return bytes.len();
            }
            Err(e) => {
                let valid = &bytes[pos..pos + e.valid_up_to()];
                if let Ok(vstr) = std::str::from_utf8(valid) {
                    for (b, _) in vstr.char_indices() {
                        if count == need {
                            return pos + b;
                        }
                        count += 1;
                    }
                }
                pos += e.valid_up_to();
                if count == need {
                    return pos;
                }
                let err_len = e.error_len().unwrap_or(bytes.len() - pos);
                pos += err_len;
                count += 1;
            }
        }
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{LargeOpenOutcome, probe_and_index, probe_and_index_with_cap};
    use crate::{DEFAULT_LINE_DISPLAY_CHARS, MAX_UNDO_BYTES};
    use tempfile::TempDir;

    fn open_large(dir: &TempDir, name: &str, content: &str) -> LargeText {
        let p = dir.path().join(name);
        std::fs::write(&p, content).expect("write");
        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&p, None).expect("index") else {
            panic!("expected indexed");
        };
        LargeText::from_indexed(idx)
    }

    #[test]
    fn reads_line_windows_with_memo_and_horizontal_truncation() {
        let dir = TempDir::new().expect("tempdir");
        let mut s = String::new();
        for i in 0..200 {
            if i == 100 {
                s.push_str(&"A".repeat(10_000));
                s.push('\n');
            } else {
                s.push_str(&format!("line-{i:04}-你好\n"));
            }
        }
        let lt = open_large(&dir, "long_line.txt", &s);
        assert_eq!(lt.line_count(), 201);

        let w0 = lt
            .read_line_window(100, 0, DEFAULT_LINE_DISPLAY_CHARS)
            .expect("read");
        assert_eq!(w0.text.chars().count(), DEFAULT_LINE_DISPLAY_CHARS);
        assert_eq!(w0.total_chars, 10_000);
        assert!(!w0.truncated_left);
        assert!(w0.truncated_right);

        let w1 = lt.read_line_window(100, 4_096, 100).expect("read");
        assert_eq!(w1.text.chars().count(), 100);
        assert!(w1.truncated_left);
        assert!(w1.truncated_right);

        let w_end = lt.read_line_window(100, 9_950, 100).expect("read");
        assert_eq!(w_end.text.chars().count(), 50);
        assert!(w_end.truncated_left);
        assert!(!w_end.truncated_right);

        let w_cjk = lt.read_line_window(150, 0, 100).expect("read");
        assert_eq!(w_cjk.text, "line-0150-你好");
        assert!(!w_cjk.truncated_left && !w_cjk.truncated_right);

        // Coordinate conversion roundtrip
        let c150 = lt.line_to_char(150);
        assert_eq!(lt.char_to_line_col(c150), (150, 0));
        assert_eq!(lt.char_to_line_col(c150 + 5), (150, 5));
    }

    #[test]
    fn piece_table_edits_undo_redo_match_in_memory_oracle() {
        let dir = TempDir::new().expect("tempdir");
        let initial: String = (0..120)
            .map(|i| format!("row-{i:03}: 你好world\n"))
            .collect();
        let mut lt = open_large(&dir, "edits.txt", &initial);
        let mut oracle = initial.clone();

        let ops: Vec<(usize, usize, &str)> = vec![
            (0, 0, "HEADER\n"),
            (10, 15, "替换文本"),
            (50, 50, "\nINSERTED\nMULTI\nLINE\n"),
            (20, 80, ""),
            (
                oracle.chars().count() / 2,
                oracle.chars().count() / 2 + 12,
                "MID-EDIT",
            ),
            (0, 6, "TOP"),
        ];

        let mut oracle_history = vec![oracle.clone()];
        for (start, end, rep) in &ops {
            let len = oracle.chars().count();
            let s = (*start).min(len);
            let e = (*end).min(len).max(s);
            let caret = lt.replace_range(s..e, rep).expect("replace");
            assert_eq!(caret, s + rep.chars().count());

            let byte_s = oracle
                .char_indices()
                .nth(s)
                .map(|(b, _)| b)
                .unwrap_or(oracle.len());
            let byte_e = oracle
                .char_indices()
                .nth(e)
                .map(|(b, _)| b)
                .unwrap_or(oracle.len());
            oracle.replace_range(byte_s..byte_e, rep);
            oracle_history.push(oracle.clone());

            assert!(lt.is_dirty());
            assert_eq!(lt.total_chars(), oracle.chars().count());
            let expected_lines: Vec<&str> = oracle.split('\n').collect();
            assert_eq!(lt.line_count(), expected_lines.len());
            for (li, exp) in expected_lines.iter().enumerate() {
                let got = lt.read_line_window(li, 0, 1024).expect("line");
                assert_eq!(got.text, exp.strip_suffix('\r').unwrap_or(exp), "line {li}");
            }
        }

        // Undo all steps back to initial.
        for prev in oracle_history.iter().rev().skip(1) {
            assert!(lt.undo().is_some());
            assert_eq!(lt.total_chars(), prev.chars().count());
            let extracted = lt
                .extract_range(0..lt.total_chars(), 1024 * 1024)
                .expect("extract");
            assert_eq!(&extracted, prev);
        }
        assert!(!lt.is_dirty());

        // Redo all steps forward.
        for next in oracle_history.iter().skip(1) {
            assert!(lt.redo().is_some());
            assert_eq!(lt.total_chars(), next.chars().count());
            let extracted = lt
                .extract_range(0..lt.total_chars(), 1024 * 1024)
                .expect("extract");
            assert_eq!(&extracted, next);
        }
    }

    #[test]
    fn enforces_readonly_undo_byte_cap_and_copy_byte_cap() {
        let dir = TempDir::new().expect("tempdir");

        // Lossy UTF-8 -> read-only
        let lossy_path = dir.path().join("lossy.log");
        std::fs::write(&lossy_path, b"abc \xFF\xFE\n").expect("write");
        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&lossy_path, None).expect("idx")
        else {
            panic!("expected indexed");
        };
        let mut lossy_lt = LargeText::from_indexed(idx);
        assert!(lossy_lt.is_readonly());
        assert_eq!(lossy_lt.readonly_reason(), Some(ReadOnlyReason::LossyUtf8));
        assert_eq!(
            lossy_lt.replace_range(0..0, "x"),
            Err(EditError::ReadOnly(ReadOnlyReason::LossyUtf8))
        );

        // Oversized line -> read-only
        let over_path = dir.path().join("over.log");
        std::fs::write(&over_path, "x".repeat(2_048)).expect("write");
        let LargeOpenOutcome::Indexed(idx) =
            probe_and_index_with_cap(&over_path, None, 1_024).expect("idx")
        else {
            panic!("expected indexed");
        };
        let over_lt = LargeText::from_indexed(idx);
        assert!(over_lt.is_readonly());
        assert_eq!(
            over_lt.readonly_reason(),
            Some(ReadOnlyReason::OversizedLine)
        );

        // Copy cap & Undo byte cap
        let mut lt = open_large(&dir, "caps.txt", &"hello world\n".repeat(100));
        let err = lt.extract_range(0..lt.total_chars(), 64).unwrap_err();
        assert!(err.requested_bytes > 64);
        assert_eq!(err.max_bytes, 64);

        let chunk = "Z".repeat(256 * 1024);
        for _ in 0..80 {
            lt.replace_range(0..0, &chunk).expect("insert");
        }
        assert!(
            lt.undo_bytes() <= MAX_UNDO_BYTES,
            "undo_bytes {} exceeded MAX_UNDO_BYTES {}",
            lt.undo_bytes(),
            MAX_UNDO_BYTES
        );
    }

    #[test]
    fn check_and_grow_indexes_only_appended_tail() {
        use std::io::Write;

        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("tail.log");
        let initial: String = (0..100).map(|i| format!("init-{i:04}\n")).collect();
        std::fs::write(&path, &initial).expect("write");
        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&path, None).expect("idx") else {
            panic!("expected indexed");
        };
        let mut lt = LargeText::from_indexed(idx);
        assert_eq!(lt.line_count(), 101);

        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open append");
        for i in 0..500 {
            writeln!(f, "appended-{i:04}").expect("append");
        }
        f.flush().expect("flush");
        drop(f);

        let outcome = lt.check_and_grow().expect("check_and_grow");
        assert!(
            matches!(
                outcome,
                GrowOutcome::Appended {
                    added_lines: 500,
                    ..
                }
            ),
            "unexpected grow outcome: {outcome:?}"
        );
        assert_eq!(lt.line_count(), 601);
        let last_non_empty = lt.read_line_window(599, 0, 128).expect("read last");
        assert_eq!(last_non_empty.text, "appended-0499");
    }
}
