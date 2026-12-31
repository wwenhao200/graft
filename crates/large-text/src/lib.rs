// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Disk-backed large-file engine with parallel sparse line checkpoints,
//! Piece Table editing, streaming search, incremental tail-append sync,
//! and integrity-checked atomic saving.

pub mod index;
pub mod piece_table;
pub mod reader;
pub mod save;
pub mod search;

pub use index::{
    Checkpoint, IndexedFile, LargeOpenError, LargeOpenOutcome, OpeningPrefix, ReadProgress,
    probe_and_index,
};
pub use piece_table::{
    CopyLimitExceeded, EditError, GrowOutcome, LargeText, LargeTextSnapshot, LineWindow,
};
pub use reader::{DiskReader, FileSnapshot, IntegrityState};
pub use save::{SaveError, write_bytes_atomic};
pub use search::{LargeSearchHandle, SearchMatch, SearchOptions, SearchProgress};

/// Files strictly above this threshold open via `LargeText` instead of full-file `IntCodeEditor`.
pub const LARGE_FILE_THRESHOLD: u64 = 2 * 1024 * 1024;
/// Leading bytes sniffed for NUL bytes to classify binary files.
pub const BINARY_SNIFF_BYTES: usize = 8 * 1024;
/// Leading bytes read immediately for zero-wait first-screen display.
pub const PREVIEW_BYTES: usize = 64 * 1024;
/// Maximum lines extracted into the instant first-screen `OpeningPrefix`.
pub const PREVIEW_ROWS: usize = 256;
/// Number of lines between sparse checkpoints when byte distance >= `CHECKPOINT_MIN_BYTES`.
pub const CHECKPOINT_LINES: u64 = 64;
/// Maximum bytes between sparse checkpoints regardless of line count.
pub const CHECKPOINT_BYTES: u64 = 64 * 1024;
/// Minimum byte gap between line-triggered checkpoints.
pub const CHECKPOINT_MIN_BYTES: u64 = 4 * 1024;
/// Chunk size used by background indexing workers (1 MiB).
pub const SCAN_CHUNK: usize = 1024 * 1024;
/// Minimum file size per parallel indexing worker (32 MiB).
pub const SEGMENT_MIN: u64 = 32 * 1024 * 1024;
/// Default visible character cap per line before horizontal truncation.
pub const DEFAULT_LINE_DISPLAY_CHARS: usize = 4_096;
/// Single lines longer than 16 MiB lock the file into read-only mode.
pub const LINE_READONLY_CAP: u64 = 16 * 1024 * 1024;
/// Maximum bytes allowed for a single clipboard copy extraction.
pub const COPY_MAX_BYTES: usize = 64 * 1024 * 1024;
/// Maximum memoized line-offset lookup entries for viewport reads.
pub const MEMO_CAP: usize = 1_024;
/// Maximum retained byte budget for Piece Table undo history.
pub const MAX_UNDO_BYTES: usize = 16 * 1024 * 1024;
/// Hard match cap for streaming background search.
pub const MAX_SEARCH_MATCHES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnlyReason {
    LossyUtf8,
    OversizedLine,
    UserLocked,
}
