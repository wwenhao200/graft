# Large-File On-Demand Engine & Streaming Large Diff Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable Graft to open, scroll, search, edit, and atomically save multi-hundred-MB files with single-digit-MB overhead, while streaming `git diff -U3` hunks for `> 2 MiB` diffs/conflicts/secondary blob views and enforcing hard automated RSS ceilings.

**Architecture:** Introduce a pure-Rust, GUI-free `crates/large-text` engine backed by positioned disk reads (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE` on Windows, `pread` on macOS — never `mmap`), 64 KiB parallel sparse line checkpoints, an in-memory Piece Table, streaming search, incremental tail-append sync, and integrity-checked atomic saving. Integrate it with a dedicated virtualized GPUI large-file viewer/editor (`EntityInputHandler`), add size pre-flight + streaming `git diff -U3` parsing in `crates/git-core` + `crates/diff-engine`, clip ultra-long lines in Diff rendering, and add a macOS `LargeAlloc` (`>= 1 MiB` `mmap`/`munmap`) allocator.

**Tech Stack:** Rust 2024, GPUI 0.3 (`gpui-kit 1.1`), `graft-ui-shell`, `graft-syntax` (`limn-hl`), `graft-observability` (`sample_process_rss_mb`), `memchr`, `regex`, `tokio`, `windows-sys` / `libc`.

**Spec:** `docs/superpowers/specs/2026-12-31-large-file-and-streaming-diff-design.md`

## Global Constraints

- **Target platforms:** Windows and macOS (Linux deferred); write all code, comments, commit messages, and docs in English.
- **No `mmap` for repository files:** `crates/large-text` must NEVER import `memmap2` or `mmap` repository files (Windows file-locking breaks Git; macOS truncation causes `SIGBUS`).
- **Windows file-sharing:** Open disk handles in `crates/large-text` MUST use `share_mode(0x7)` (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`).
- **Git subprocess hygiene:** Pin all `git` subprocesses to `LC_ALL=C` and inject `-c core.longpaths=true` on Windows; keep worker concurrency `<= 4`.
- **UI component & typography discipline (`AGENTS.md` §5):** All controls in `crates/app/src/views/` come from `graft_ui_shell::components`; never use raw `.overflow_*scroll()`, `.text_size(px(`, `icon_svg_sized(`, `rgb(0x`, or `.hidden()` + `.group_hover(`.
- **Resource & memory ceilings:** Idle CPU `< 0.5%` (zero polling loops); enforced automated RSS ceilings in unit tests (`<= 24 MiB` 64 MiB file, `<= 20 MiB` 16 MiB diff, `<= 8 MiB` 16 MiB Revision Browser blob) and `--verify-ui` (`<= 40 MiB` peak delta, `<= 160 MiB` debug / `<= 100 MiB` release post-close).
- **Pinned thresholds:** `LARGE_FILE_THRESHOLD = 2 MiB`, `LARGE_DIFF_THRESHOLD = 2 MiB`, `BINARY_SNIFF_BYTES = 8 KiB`, `PREVIEW_BYTES = 64 KiB` / `PREVIEW_ROWS = 256`, `CHECKPOINT_LINES = 64` / `CHECKPOINT_BYTES = 64 KiB` / `CHECKPOINT_MIN_BYTES = 4 KiB`, `SCAN_CHUNK = 1 MiB` / `SEGMENT_MIN = 32 MiB`, `DEFAULT_LINE_DISPLAY_CHARS = 4,096`, `LINE_READONLY_CAP = 16 MiB`, `COPY_MAX_BYTES = 64 MiB`, `MEMO_CAP = 1,024`, `MAX_UNDO_BYTES = 16 MiB`, `MAX_SEARCH_MATCHES = 10,000`, `MAX_LARGE_DIFF_BYTES = 4 MiB` / `MAX_LARGE_DIFF_LINES = 2,000`, `DIFF_WORD_SPAN_MAX_LINE_BYTES = 1,024`.
- **Dual Clippy & full gate:** Every commit keeps `cargo fmt --all -- --check`, `python scripts/check-i18n.py`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, and `cargo test --workspace --all-features` green.

## Review Focus

- **Multibyte UTF-8 straddling a `1 MiB` scan chunk or `64 KiB` preview boundary:** Must decode cleanly without falsely triggering `LossyUtf8` or panicking on non-char-boundary slices (pinned in Task 1).
- **CRLF (`\r\n`) split across a `1 MiB` scan chunk boundary:** Must count as a single newline and preserve `\r\n` endings on `save_atomic` (pinned in Task 1 & Task 3).
- **Cancellation & stale-generation races during background indexing or streaming search:** Closing a tab or switching repos mid-scan must terminate workers within one chunk and never mutate the newly active tab (pinned in Task 3 & Task 6).
- **Windows external delete/rename (`git checkout` / `git reset`) while a large file is open:** Must succeed without `ERROR_SHARING_VIOLATION`, and subsequent `check_and_grow` / `save_atomic` must classify it as `BackingCorrupted` and reject `force = true` (pinned in Task 1 & Task 3).
- **Streaming `git diff -U3` early-exit reaping & root-commit handling:** Truncating at `2,000` lines / `4 MiB` must kill and wait on the child `git` process (no zombie/pipe leak), and root commits (`parent == None`) must use `git diff-tree -p --root -U3` instead of failing on `<oid>^` (pinned in Task 4).

---

## File Structure

- **Create `crates/large-text/`** (pure-Rust, zero-GUI large-file engine):
  - `crates/large-text/Cargo.toml`
  - `crates/large-text/src/lib.rs` — public constants, error/reason enums, re-exports
  - `crates/large-text/src/reader.rs` — cross-platform positioned `DiskReader` (`FILE_SHARE_DELETE` on Windows, `read_at` on Unix), `FileSnapshot`, `IntegrityState`
  - `crates/large-text/src/index.rs` — `ReadProgress`, `OpeningPrefix` (64 KiB / 256 rows), parallel sparse `Checkpoint` indexer, UTF-8 / CRLF / `> 16 MiB` line detection
  - `crates/large-text/src/piece_table.rs` — `LargeText` Piece Table, `LineWindow` memoized reads, `replace_range`, bounded `undo`/`redo`, `extract_range` (`64 MiB` cap), `check_and_grow`
  - `crates/large-text/src/search.rs` — `LargeSearchHandle` cancellable streaming literal/regex search (`MAX_SEARCH_MATCHES = 10,000`)
  - `crates/large-text/src/save.rs` — integrity-checked `save_atomic` (`TailAppended` vs `BackingCorrupted`)
  - `crates/large-text/tests/memory_ceiling.rs` — 64 MiB automated RSS & heap ceiling test
- **Modify `crates/diff-engine/src/lib.rs`** — `parse_unified_diff`, `DIFF_WORD_SPAN_MAX_LINE_BYTES` / `DEFAULT_LINE_DISPLAY_CHARS` constants
- **Modify `crates/git-core/src/{pool.rs,ops.rs}`** & create `crates/git-core/tests/large_diff_memory.rs` — `stat_diff_pair_bytes`, `stat_merge_stages_bytes`, `stream_unified_diff`, `stream_blob_prefix`, `diff_file_or_stream`, 16 MiB RSS ceiling test
- **Create `crates/app/src/views/large_file.rs`** — `LargeFileTabHandle`, `LargeFileEditorView` (`EntityInputHandler`), virtualized `uniform_list("large-file-vlist", ...)` + visible-line `limn-hl` highlighting + Find/Go-to-Line/Edit/Save/Conflict banners
- **Create `crates/app/src/large_alloc.rs`** — `#[cfg(target_os = "macos")]` `LargeAlloc` (`>= 1 MiB` `mmap`/`munmap`)
- **Modify `crates/app/src/{main.rs,window_state.rs,workbench.rs,ui_verify.rs}`**, **`crates/app/src/views/{mod.rs,project_files.rs}`**, **`crates/app/src/views/diff/{mod.rs,side_by_side.rs,unified.rs,continuous.rs}`**, **`locales/{en,zh-CN}.yml`**

---

### Task 1: Scaffold `crates/large-text` — Positioned `DiskReader`, `OpeningPrefix`, and Parallel Sparse Checkpoint Index

**Files:**
- Modify: `Cargo.toml` (add `"crates/large-text"` to workspace members and `graft-large-text = { path = "crates/large-text" }` to `[workspace.dependencies]`)
- Create: `crates/large-text/Cargo.toml`
- Create: `crates/large-text/src/lib.rs`
- Create: `crates/large-text/src/reader.rs`
- Create: `crates/large-text/src/index.rs`

**Interfaces:**
- Consumes: `memchr`, `anyhow`, `std::os::windows::fs::{FileExt, OpenOptionsExt}` (Windows), `std::os::unix::fs::FileExt` (Unix)
- Produces:
  - Constants in `graft_large_text`: `LARGE_FILE_THRESHOLD`, `BINARY_SNIFF_BYTES`, `PREVIEW_BYTES`, `PREVIEW_ROWS`, `CHECKPOINT_LINES`, `CHECKPOINT_BYTES`, `CHECKPOINT_MIN_BYTES`, `SCAN_CHUNK`, `SEGMENT_MIN`, `DEFAULT_LINE_DISPLAY_CHARS`, `LINE_READONLY_CAP`, `COPY_MAX_BYTES`, `MEMO_CAP`, `MAX_UNDO_BYTES`, `MAX_SEARCH_MATCHES`
  - `LineEnding { Lf, CrLf }`, `ReadOnlyReason { LossyUtf8, OversizedLine, UserLocked }`, `IntegrityState { Unchanged, TailAppended { new_len: u64 }, BackingCorrupted }`
  - `DiskReader::open(path: &Path) -> io::Result<Self>`, `DiskReader::read_exact_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>`, `DiskReader::snapshot(&self) -> io::Result<FileSnapshot>`, `DiskReader::check_integrity(&self, snap: &FileSnapshot) -> IntegrityState`
  - `Checkpoint { pub line: u64, pub byte: u64, pub char_offset: u64 }`
  - `ReadProgress` (`bytes_read()`, `total_bytes()`, `fraction()`, `cancel()`, `is_cancelled()`, `prefix() -> Option<Arc<OpeningPrefix>>`)
  - `OpeningPrefix { pub lines: Vec<String>, pub lossy_utf8: bool, pub line_ending: LineEnding }`
  - `IndexedFile { pub path: PathBuf, pub reader: Arc<DiskReader>, pub snapshot: FileSnapshot, pub bom_len: u64, pub line_ending: LineEnding, pub checkpoints: Arc<Vec<Checkpoint>>, pub total_lines: u64, pub total_chars: u64, pub lossy_utf8: bool, pub has_oversized_line: bool }`
  - `probe_and_index(path: &Path, progress: Option<&ReadProgress>) -> Result<LargeOpenOutcome, LargeOpenError>` where `LargeOpenOutcome::{Indexed(IndexedFile), Binary { size_bytes: u64 }}`

- [ ] **Step 1: Add `crates/large-text` to workspace `Cargo.toml` and create `crates/large-text/Cargo.toml`**

  Dependencies: `memchr = "2"`, `regex.workspace = true`, `anyhow.workspace = true`; dev-dependencies: `tempfile.workspace = true`, `graft-observability.workspace = true`.

- [ ] **Step 2: Write failing unit tests in `crates/large-text/src/reader.rs` and `crates/large-text/src/index.rs`**

  Cover:
  - `reader::tests::opens_with_delete_share_allowing_external_rename_and_detects_corruption`: open file via `DiskReader`, rename/delete it on disk while handle stays open, assert rename succeeds and `check_integrity` returns `BackingCorrupted`.
  - `reader::tests::distinguishes_unchanged_tail_appended_and_mid_file_mutation`: assert `Unchanged`, then append bytes and assert `TailAppended { new_len }`, then overwrite byte 0 and assert `BackingCorrupted`.
  - `index::tests::indexes_lf_crlf_bom_multibyte_utf8_and_chunk_boundaries`: construct files where a 3-byte CJK char straddles the `64 KiB` preview boundary and `1 MiB` scan chunk boundary, plus a `\r\n` split across the `1 MiB` boundary; assert `lossy_utf8 == false`, exact `total_lines`, exact `total_chars`, and every checkpoint's `(line, byte, char_offset)` matches a ground-truth linear scan.
  - `index::tests::detects_binary_lossy_utf8_oversized_line_and_cancellation`: NUL in first 8 KiB returns `Binary`; invalid UTF-8 sets `lossy_utf8 == true` without error; line `> LINE_READONLY_CAP` (parameterized helper for fast test) sets `has_oversized_line == true`; `progress.cancel()` returns `Err(LargeOpenError::Cancelled)`.

- [ ] **Step 3: Run tests to verify they fail**

  Run: `cargo test -p graft-large-text`
  Expected: FAIL (compile error — modules/types unimplemented).

- [ ] **Step 4: Implement `lib.rs`, `reader.rs`, and `index.rs`**

  Key details:
  - `DiskReader::open` uses `OpenOptionsExt::share_mode(0x7)` on Windows and standard `OpenOptions::new().read(true)` on Unix; `read_exact_at` loops over `seek_read` / `read_at` until buffer filled or EOF.
  - `FileSnapshot` records `size`, `mtime`, `head_sample` (first `4 KiB`), `tail_sample` (last `4 KiB`, offset `size.saturating_sub(4096)`).
  - `probe_and_index` reads first `PREVIEW_BYTES (64 KiB)`, checks `BINARY_SNIFF_BYTES (8 KiB)` for `0x00`, builds `OpeningPrefix` (up to `PREVIEW_ROWS = 256` lines, trimming trailing incomplete UTF-8 bytes safely), publishes to `ReadProgress`, then scans `[bom_len..size]` in `segment_count = (size / SEGMENT_MIN).clamp(1, 4)` parallel `std::thread::scope` workers with `SCAN_CHUNK = 1 MiB` (adjusting non-zero segment starts forward to the next `\n` so no multibyte UTF-8 sequence or `\r\n` is split across segments!).
  - Emit a `Checkpoint` every `CHECKPOINT_LINES (64)` lines when `byte - last_cp_byte >= CHECKPOINT_MIN_BYTES (4 KiB)` OR whenever `byte - last_cp_byte >= CHECKPOINT_BYTES (64 KiB)`.

- [ ] **Step 5: Run tests to verify they pass**

  Run: `cargo test -p graft-large-text`
  Expected: PASS (all `reader` and `index` tests green).

- [ ] **Step 6: Commit**

  ```powershell
  git add Cargo.toml Cargo.lock crates/large-text
  git commit -m "feat(large-text): add positioned DiskReader and parallel sparse checkpoint indexer"
  ```

---

### Task 2: `crates/large-text` — Piece Table (`LargeText`), Viewport Line Windowing, Undo/Redo, and Copy Limit

**Files:**
- Create: `crates/large-text/src/piece_table.rs`
- Modify: `crates/large-text/src/lib.rs` (export `LargeText`, `LineWindow`, `CopyLimitExceeded`, `EditError`)

**Interfaces:**
- Consumes: `IndexedFile`, `DiskReader`, `Checkpoint`, `LineEnding`, `ReadOnlyReason` from Task 1
- Produces:
  - `LineWindow { pub text: String, pub total_chars: usize, pub truncated_left: bool, pub truncated_right: bool }`
  - `LargeText::from_indexed(indexed: IndexedFile) -> Self`
  - `LargeText::line_count(&self) -> usize`, `LargeText::total_chars(&self) -> usize`, `LargeText::is_dirty(&self) -> bool`, `LargeText::is_readonly(&self) -> bool`, `LargeText::readonly_reason(&self) -> Option<ReadOnlyReason>`, `LargeText::line_ending(&self) -> LineEnding`, `LargeText::checkpoint_heap_bytes(&self) -> usize`, `LargeText::undo_bytes(&self) -> usize`
  - `LargeText::line_to_char(&self, line_idx: usize) -> usize`, `LargeText::char_to_line_col(&self, char_idx: usize) -> (usize, usize)`
  - `LargeText::read_line_window(&self, line_idx: usize, char_offset: usize, max_chars: usize) -> io::Result<LineWindow>`
  - `LargeText::replace_range(&mut self, char_range: Range<usize>, text: &str) -> Result<usize, EditError>` (returns new caret char offset)
  - `LargeText::undo(&mut self) -> Option<usize>`, `LargeText::redo(&mut self) -> Option<usize>`
  - `LargeText::extract_range(&self, char_range: Range<usize>, max_bytes: usize) -> Result<String, CopyLimitExceeded>`

- [ ] **Step 1: Write failing unit tests in `crates/large-text/src/piece_table.rs`**

  Cover:
  - `reads_line_windows_with_memo_and_horizontal_truncation`: open a file containing a 10,000-char line and normal lines; assert `read_line_window(line, 0, DEFAULT_LINE_DISPLAY_CHARS)` returns 4,096 chars with `truncated_right == true`, `read_line_window(line, 4096, 100)` returns exact slice with `truncated_left == true`, and repeated viewport reads hit the bounded `MEMO_CAP = 1,024` cache.
  - `piece_table_edits_undo_redo_match_in_memory_oracle`: perform 100 mixed insert/delete/replace ops (including newlines, multibyte UTF-8, edits spanning multiple pieces, start/end of file) on both `LargeText` and a plain `String` oracle; assert `line_count`, `total_chars`, every line's text, and full undo -> redo back-and-forth match the oracle identically.
  - `enforces_readonly_undo_byte_cap_and_copy_byte_cap`: assert `replace_range` fails with `EditError::ReadOnly` on lossy/oversized files; assert `undo_bytes() <= MAX_UNDO_BYTES (16 MiB)` after 500 large edits; assert `extract_range` above `COPY_MAX_BYTES` (and with a smaller test cap) returns `Err(CopyLimitExceeded)` without allocating.

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p graft-large-text piece_table`
  Expected: FAIL (compile error — `piece_table` not implemented).

- [ ] **Step 3: Implement `crates/large-text/src/piece_table.rs` and export in `lib.rs`**

  Key details:
  - `Piece { source: Source::{Original, Added}, start: u64, bytes: u64, chars: u64, newlines: u64, orig_line: u64, orig_char: u64 }`.
  - Keep `added: String` append-only; normalize `\r\n` to `\n` in edit strings or track logical `\n` newlines consistently so `line_count` and `char_to_line_col` match `read_line_window` 1:1.
  - Store `memo: RefCell<LineMemo>` (or `Mutex<LineMemo>` so `LargeText` stays `Send + Sync`!) capped at `MEMO_CAP = 1,024` entries, cleared on `replace_range`/`undo`/`redo`.
  - Undo stack stores inverse piece snapshots / edit deltas with tracked `undo_bytes`, evicting oldest entries from the front of a `VecDeque` whenever `undo_bytes > MAX_UNDO_BYTES`.

- [ ] **Step 4: Run tests to verify they pass**

  Run: `cargo test -p graft-large-text`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```powershell
  git add crates/large-text
  git commit -m "feat(large-text): implement Piece Table, memoized line windowing, undo/redo, and copy caps"
  ```

---

### Task 3: `crates/large-text` — Streaming Search, Tail-Append Sync, Atomic Safe Save & 64 MiB Memory Ceiling Test

**Files:**
- Create: `crates/large-text/src/search.rs`
- Create: `crates/large-text/src/save.rs`
- Modify: `crates/large-text/src/piece_table.rs` (add `check_and_grow`, `search_snapshot`, `save_atomic`)
- Modify: `crates/large-text/src/lib.rs` (exports)
- Create: `crates/large-text/tests/memory_ceiling.rs`

**Interfaces:**
- Consumes: `LargeText`, `DiskReader`, `FileSnapshot`, `IntegrityState` from Tasks 1–2
- Produces:
  - `SearchOptions { pub case_sensitive: bool, pub regex: bool }`, `SearchMatch { pub line_idx: usize, pub byte_in_line: Range<usize>, pub char_range: Range<usize> }`, `SearchProgress { pub matches: Vec<SearchMatch>, pub capped: bool, pub bytes_scanned: u64, pub total_bytes: u64, pub done: bool, pub error: Option<String> }`
  - `LargeSearchHandle::start(snapshot: LargeTextSnapshot, query: String, opts: SearchOptions, on_progress: impl Fn() + Send + Sync + 'static) -> Self`, `LargeSearchHandle::cancel(&self)`, `LargeSearchHandle::snapshot(&self) -> SearchProgress`
  - `GrowOutcome { Unchanged, Appended { added_lines: u64, new_size: u64 }, NeedsReload, DirtyConflict(IntegrityState) }`
  - `LargeText::check_and_grow(&mut self) -> io::Result<GrowOutcome>`
  - `SaveError { TailAppended { new_len: u64 }, OriginalMutated, ReadOnly(ReadOnlyReason), Io(io::Error) }`
  - `LargeText::save_atomic(&mut self, force_on_tail_append: bool) -> Result<u64, SaveError>` (returns bytes written and reopens clean `DiskReader` + re-indexes or resets pieces)

- [ ] **Step 1: Write failing unit tests in `search.rs`, `save.rs`, and `tests/memory_ceiling.rs`**

  Cover:
  - `search::tests::finds_literal_case_insensitive_regex_respects_cap_and_cancels`: search across edited `Original` + `Added` pieces, verify exact `(line_idx, byte_in_line, char_range)`, verify `MAX_SEARCH_MATCHES = 10,000` sets `capped == true`, verify `cancel()` exits promptly.
  - `save::tests::atomic_save_preserves_crlf_and_enforces_integrity_rules`:
    - Clean edit + `save_atomic(false)` -> disk content matches expected bytes including CRLF, `is_dirty() == false`, temp file cleaned up.
    - Pure tail append on disk -> `save_atomic(false)` returns `Err(SaveError::TailAppended)`, while `save_atomic(true)` succeeds.
    - In-place mid-file mutation or truncation on disk -> **both** `save_atomic(false)` and `save_atomic(true)` return `Err(SaveError::OriginalMutated)` (zero silent corruption!).
  - `piece_table::tests::check_and_grow_indexes_only_appended_tail`: append 500 lines to an open file, call `check_and_grow()`, assert `GrowOutcome::Appended { added_lines: 500, .. }` and last line reads accurately.
  - `tests/memory_ceiling.rs::large_64mb_log_open_scroll_search_edit_save_within_rss_ceiling`:
    - Generate temporary `64 MiB` (~1,000,000-line) log file; sample `baseline_rss = graft_observability::memory::sample_process_rss_mb()`.
    - Open & index via `probe_and_index`, construct `LargeText`, assert `checkpoint_heap_bytes() <= 2 * 1024 * 1024`.
    - Read 20 random 50-line viewports, run `LargeSearchHandle` to completion, perform 50 edits across start/middle/end, run `save_atomic(false)`, verify modified lines on disk.
    - Sample `peak_rss` throughout -> assert `peak_rss.saturating_sub(baseline_rss) <= 24` (`<= 24 MiB` RSS delta!).

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p graft-large-text`
  Expected: FAIL (compile error — `search`/`save` unimplemented).

- [ ] **Step 3: Implement `search.rs`, `save.rs`, and `check_and_grow` in `piece_table.rs`**

  Key details:
  - `LargeSearchHandle` streams `LargeTextSnapshot` pieces in `1 MiB` line-aligned buffers (splitting chunks at the last `\n` so no match or UTF-8 char straddles a chunk), checking `cancelled: AtomicBool` on every chunk.
  - `save_atomic`: check `reader.check_integrity(&snapshot)`; reject `BackingCorrupted` unconditionally even when `force_on_tail_append == true`; create unique sibling temp file `.graft-save-<pid>-<nonce>.tmp`, stream pieces in `1 MiB` chunks (converting `\n` -> `\r\n` if `line_ending == CrLf`), `flush()` + `sync_all()`; on Windows call `MoveFileExW(tmp, target, MOVEFILE_REPLACE_EXISTING)` (via `windows-sys` or `windows`), on Unix call `std::fs::rename(tmp, target)`; reopen `DiskReader` + re-index the saved file cleanly.

- [ ] **Step 4: Run tests including the 64 MiB RSS ceiling test**

  Run: `cargo test -p graft-large-text -- --nocapture`
  Expected: PASS (all unit tests + `large_64mb_log_open_scroll_search_edit_save_within_rss_ceiling` within `<= 24 MiB` RSS delta).

- [ ] **Step 5: Commit**

  ```powershell
  git add crates/large-text
  git commit -m "feat(large-text): add streaming search, tail-append sync, atomic save, and 64 MiB RSS ceiling test"
  ```

---

### Task 4: `crates/diff-engine` & `crates/git-core` — Unified Diff Stream Parser, Size Pre-Flight Checks, Streaming `git diff -U3`, and 16 MiB RSS Ceiling Test

**Files:**
- Modify: `crates/diff-engine/src/lib.rs` (add `parse_unified_diff`, `DEFAULT_LINE_DISPLAY_CHARS`, `DIFF_WORD_SPAN_MAX_LINE_BYTES`, `truncate_display_line`)
- Modify: `crates/git-core/src/pool.rs` (add `LARGE_DIFF_THRESHOLD`, `MAX_LARGE_DIFF_BYTES`, `MAX_LARGE_DIFF_LINES`, `stat_diff_pair_bytes`, `stat_merge_stages_bytes`, `stream_unified_diff`, `diff_working_or_stream`, `diff_commit_or_stream`)
- Modify: `crates/git-core/src/ops.rs` (add `stream_blob_prefix` capped at `max_bytes` using early pipe close + child kill)
- Create: `crates/git-core/tests/large_diff_memory.rs`

**Interfaces:**
- Consumes: `DiffHunk`, `DiffLineKind`, `DiffOptions` in `graft-diff-engine`; `run_git` / `Command` helpers (`LC_ALL=C`, `-c core.longpaths=true` on Windows) in `graft-git-core`
- Produces:
  - `graft_diff_engine::DEFAULT_LINE_DISPLAY_CHARS: usize = 4_096`
  - `graft_diff_engine::DIFF_WORD_SPAN_MAX_LINE_BYTES: usize = 1_024`
  - `graft_diff_engine::truncate_display_line(line: &str, max_chars: usize) -> Option<(String, usize)>` (returns `Some((prefix, omitted_chars))` only when `line` exceeds `max_chars`)
  - `graft_diff_engine::parse_unified_diff(input: &str, max_lines: usize) -> (Vec<DiffHunk>, bool)`
  - `graft_git_core::pool::LARGE_DIFF_THRESHOLD: u64 = 2 * 1024 * 1024`
  - `graft_git_core::pool::MAX_LARGE_DIFF_BYTES: usize = 4 * 1024 * 1024`
  - `graft_git_core::pool::MAX_LARGE_DIFF_LINES: usize = 2_000`
  - `graft_git_core::pool::DiffLoadOutcome::{FullPair { old_bytes: Vec<u8>, new_bytes: Vec<u8> }, StreamingLarge { hunks: Vec<DiffHunk>, old_bytes: u64, new_bytes: u64, truncated: bool }, Binary { old_bytes: u64, new_bytes: u64 }}`
  - `GitReadPool::stat_merge_stages_bytes(&self, repo: &Path, path: &str) -> Result<(u64, u64, u64)>`
  - `GitReadPool::load_working_diff(&self, repo: &Path, path: &str, staged: bool, opts: DiffOptions) -> Result<DiffLoadOutcome>`
  - `GitReadPool::load_commit_diff(&self, repo: &Path, parent_oid: Option<&str>, oid: &str, path: &str, original_path: Option<&str>, opts: DiffOptions) -> Result<DiffLoadOutcome>`
  - `GitReadPool::load_rev_pair_diff(&self, repo: &Path, old_rev: &str, new_rev: Option<&str>, path: &str, opts: DiffOptions) -> Result<DiffLoadOutcome>` (for `Compare Commits` & `Compare with Local`)
  - `graft_git_core::ops::stream_blob_prefix(repo: &Path, rev: &str, path: &str, max_bytes: usize) -> Result<(Vec<u8>, u64, bool)>` (returns `(prefix_bytes, total_blob_bytes, truncated)`)

- [ ] **Step 1: Write failing unit & memory ceiling tests**

  - In `crates/diff-engine/src/lib.rs`:
    - `parses_multi_hunk_unified_diff_single_line_hunks_and_no_newline_marker`
    - `caps_unified_diff_parsing_at_max_lines_and_sets_truncated`
    - `truncate_display_line_handles_multibyte_utf8_cleanly`
  - In `crates/git-core/tests/large_diff_memory.rs`:
    - `streams_16mb_small_edit_and_caps_massive_rewrite_within_rss_ceiling`:
      - Create temp Git repo with a `16 MiB` tracked file; make a 5-line working-tree edit -> assert `load_working_diff` returns `StreamingLarge { truncated: false, .. }` in `< 500 ms` with RSS delta `<= 20 MiB`.
      - Commit a massive rewrite of that `16 MiB` file -> assert `load_commit_diff` returns `StreamingLarge { truncated: true, hunks, .. }` with total parsed lines `<= 2,000`, child reaped cleanly, and RSS delta `<= 20 MiB`.
      - Test root commit (`parent_oid == None`) on a `> 2 MiB` file -> assert `git diff-tree -p --root -U3` succeeds.
      - Test `stream_blob_prefix` on the `16 MiB` blob with `max_bytes = 256 * 1024` -> assert `prefix.len() <= 256 * 1024`, `truncated == true`, and RSS delta `<= 8 MiB`.

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p graft-diff-engine -p graft-git-core`
  Expected: FAIL (unimplemented functions).

- [ ] **Step 3: Implement `parse_unified_diff` / `truncate_display_line` in `graft-diff-engine` and streaming Git helpers in `graft-git-core`**

  Key details:
  - Size pre-flight uses a single `git cat-file --batch-check=%(objectsize)` with specs piped on stdin (plus `fs::metadata` for working tree).
  - For `> LARGE_DIFF_THRESHOLD`: first check binary via `git diff --numstat` (`-\t-`) or `8 KiB` NUL sniff on working tree; then spawn `git` (`LC_ALL=C`, `-c core.longpaths=true` on Windows, `CREATE_NO_WINDOW` via existing command builder) with `stdout(Stdio::piped())`, read line-by-line via `tokio::io::BufReader` accumulating up to `MAX_LARGE_DIFF_BYTES (4 MiB)` / `MAX_LARGE_DIFF_LINES (2,000)` lines; on cap hit, call `let _ = child.kill().await; let _ = child.wait().await;` so zero child processes leak.
  - Root commits (`parent_oid == None` when `<oid>^` does not exist): use `git diff-tree -p --root -U3 --no-color --no-ext-diff <oid> -- <path>`.
  - `stream_blob_prefix`: check `git cat-file -s <rev>:<path>` first, then stream `git show <rev>:<path>` reading at most `max_bytes`, killing & awaiting child early when `total > max_bytes`.

- [ ] **Step 4: Run tests to verify they pass**

  Run: `$env:GIT_EDITOR = $null; cargo test -p graft-diff-engine -p graft-git-core`
  Expected: PASS (including `streams_16mb_small_edit_and_caps_massive_rewrite_within_rss_ceiling`).

- [ ] **Step 5: Commit**

  ```powershell
  git add crates/diff-engine crates/git-core
  git commit -m "feat(git-core,diff-engine): add streaming git diff -U3, blob prefix streaming, and 16 MiB RSS tests"
  ```

---

### Task 5: Diff Viewer Integration — Streaming Large Diff Banner, Conflicted Large File Fallback, Continuous Diff & Compare Commits Guards, and Long-Line Display Truncation

**Files:**
- Modify: `crates/app/src/window_state.rs` (add `LargeDiffMeta { pub old_bytes: u64, pub new_bytes: u64, pub truncated: bool }`, add `large_diff_meta: Option<LargeDiffMeta>` and `large_conflict_path: Option<(String, u64)>` to `DiffDataState` / `OpenDiffTab`)
- Modify: `crates/app/src/workbench.rs` (`select_working_file`, `select_commit_file_against_parent`, `select_compare_commit_file`, `open_revision_browser`, `select_revision_browser_file`, `enter_diff_right_edit`)
- Modify: `crates/app/src/views/diff/{mod.rs,side_by_side.rs,unified.rs,continuous.rs}`
- Modify: `locales/en.yml`, `locales/zh-CN.yml`

**Interfaces:**
- Consumes: `DiffLoadOutcome`, `load_working_diff`, `load_commit_diff`, `load_rev_pair_diff`, `stat_merge_stages_bytes`, `stream_blob_prefix`, `truncate_display_line`, `DIFF_WORD_SPAN_MAX_LINE_BYTES`, `DEFAULT_LINE_DISPLAY_CHARS` from Task 4
- Produces:
  - `DiffDataState.large_diff_meta: Option<LargeDiffMeta>`
  - `DiffDataState.large_conflict_notice: Option<(String, u64)>`
  - `GraftWindow::open_file_from_diff_banner(&mut self, rel_path: String, window: &mut Window, cx: &mut Context<Self>)` (wired to open `rel_path` in Project Files tab — ready for Task 6's `FileViewerContent::Large`)

- [ ] **Step 1: Write failing unit tests in `crates/app/src/views/diff/mod.rs`**

  Cover:
  - `diff_render_cache_skips_word_spans_for_lines_exceeding_1024_bytes`: construct a modified hunk with 2,048-byte left/right lines; assert `DiffRenderCache::from_hunks` succeeds with `pre.row_word_spans(0).is_none()` while `format_hunk_patch` still emits the exact untruncated raw 2,048-byte lines.
  - `display_line_clipping_caps_at_4096_chars_without_mutating_hunk`: verify rendered text helper truncates 8,000-char line to `4,096` chars + omission badge while `hunk.lines` stays byte-exact.

- [ ] **Step 2: Run test to verify it fails**

  Run: `cargo test -p graft-app --features gui diff_render_cache_skips_word_spans`
  Expected: FAIL.

- [ ] **Step 3: Wire streaming diff, conflict guard, Compare Commits, Revision Browser, continuous diff, and long-line clipping**

  Key details:
  - `select_working_file`:
    - If file is `Conflicted`: call `pool.stat_merge_stages_bytes` + `fs::metadata` first. If any stage `> LARGE_DIFF_THRESHOLD`, do NOT call `read_merge_stages` or switch to `WorkspaceMode::ThreeWayMerge`; instead show an `IntBanner::warning` in Diff pane (`"Large conflicted file ({size}): 3-Way Merge disabled to protect memory"`) with an `"Open Full File"` button (`open_file_from_diff_banner`).
    - Otherwise call `pool.load_working_diff`; for `StreamingLarge`, set `DiffContent::Hunks(Arc::new(hunks))`, `large_diff_meta = Some(...)`, `syntax_cache = None`, and `DiffRenderCache::from_hunks(&hunks)` without storing `old_bytes`/`new_bytes`!
  - `select_commit_file_against_parent` & `select_compare_commit_file` & `continuous.rs`: route through `load_commit_diff` / `load_rev_pair_diff` / `load_working_diff` so every diff path honors `LARGE_DIFF_THRESHOLD`.
  - `open_revision_browser` & `select_revision_browser_file`: replace `read_blob_at_revision` with `ops::stream_blob_prefix(..., MAX_PREVIEW_BYTES)`.
  - `render_diff_pane_inner`: when `large_diff_meta.is_some()`, render compact `IntBanner` (`Info` or `Warning` if `truncated`) with `"Open Full File"` button for working-tree files; disable `enter_diff_right_edit` with tooltip.
  - `DiffRenderCache::from_hunks`: skip `compute_inline_diff_spans` if `r.left_text.len() > DIFF_WORD_SPAN_MAX_LINE_BYTES || r.right_text.len() > DIFF_WORD_SPAN_MAX_LINE_BYTES`.
  - `side_by_side.rs` & `unified.rs`: clip displayed code via `truncate_display_line(text, DEFAULT_LINE_DISPLAY_CHARS)` before passing to `cached_diff_code_line`.
  - Add matching i18n keys to both `locales/en.yml` and `locales/zh-CN.yml`.

- [ ] **Step 4: Run verification checks**

  Run: `$env:GIT_EDITOR = $null; python scripts/check-i18n.py; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-app --features gui`
  Expected: PASS (0 warnings, all tests green).

- [ ] **Step 5: Commit**

  ```powershell
  git add crates/app locales
  git commit -m "feat(diff): integrate streaming large diff, conflict/blob guards, and long-line clipping"
  ```

---

### Task 6: GPUI Large-File Viewer (Read-Only) — `FileViewerContent::Large`, Instant `64 KiB` Prefix, Virtualized `uniform_list`, Visible-Line `limn-hl` Highlighting, `Ctrl+F` Streaming Find, `Ctrl+G` Go to Line, and Tail Sync

**Files:**
- Modify: `crates/app/Cargo.toml` (add `graft-large-text.workspace = true`)
- Create: `crates/app/src/views/large_file.rs`
- Modify: `crates/app/src/views/mod.rs` (add `pub(crate) mod large_file;`)
- Modify: `crates/app/src/views/project_files.rs` (add `FileViewerContent::Large(Arc<LargeFileTabHandle>)`, route `> LARGE_FILE_THRESHOLD` in `load_readonly_file_tab` / `open_file_in_center`, wire `Ctrl+F`, `Ctrl+G`, tab close cleanup + `trim_os_working_set()`)
- Modify: `crates/app/src/workbench.rs` (wire `fs_watcher` active-file tail check to `check_and_grow`, cancel indexing/search on repo switch & tab close)
- Modify: `locales/en.yml`, `locales/zh-CN.yml`

**Interfaces:**
- Consumes: `graft_large_text::{probe_and_index, LargeOpenOutcome, LargeText, ReadProgress, LargeSearchHandle, SearchOptions, SearchProgress, GrowOutcome, DEFAULT_LINE_DISPLAY_CHARS, LARGE_FILE_THRESHOLD}` from Tasks 1–3; `graft_syntax::{highlight_lines, LanguageId}`
- Produces:
  - `LargeFileTabHandle` (holds `Arc<Mutex<LargeFileInner>>`, `ReadProgress`, `UniformListScrollHandle`, active `Option<LargeSearchHandle>`, `horiz_char_offset: usize`, `selected_line: Option<usize>`, `external_conflict: Option<IntegrityState>`)
  - `FileViewerContent::Large(Arc<LargeFileTabHandle>)`
  - `GraftWindow::open_large_file_tab(&mut self, rel_path: String, cx: &mut Context<Self>)`
  - `GraftWindow::render_large_file_viewer(&self, tab: &CenterFileTab, handle: &Arc<LargeFileTabHandle>, p: &IntUiPalette, window: &Window, cx: &mut Context<Self>) -> AnyElement`
  - `GraftWindow::start_large_file_search(&mut self, rel_path: &str, cx: &mut Context<Self>)`
  - `GraftWindow::jump_large_file_match(&mut self, forward: bool, cx: &mut Context<Self>)`
  - `GraftWindow::check_active_large_file_disk_sync(&mut self, cx: &mut Context<Self>)`

- [ ] **Step 1: Write failing unit tests in `crates/app/src/views/large_file.rs`**

  Cover:
  - `opening_file_above_2mb_produces_large_tab_not_binary`: create a `2.5 MiB` UTF-8 log file, invoke `load_readonly_file_tab`, assert `matches!(tab.content, FileViewerContent::Large(_))` (not `Binary`) and that initial prefix lines are immediately available.
  - `visible_window_highlighter_skips_oversized_lines_and_plain_text`: assert highlighting a 40-line visible slice produces tokens for Rust code lines and empty tokens for lines `> 8 KiB` or `LanguageId::PlainText`.
  - `closing_large_file_tab_cancels_inflight_progress_and_search`: assert `handle.cancel_background_work()` sets `progress.is_cancelled() == true`.

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p graft-app --features gui large_file`
  Expected: FAIL (module missing).

- [ ] **Step 3: Implement `crates/app/src/views/large_file.rs` and wire into `project_files.rs` and `workbench.rs`**

  Key details:
  - Opening a file `> LARGE_FILE_THRESHOLD`: synchronously probe `64 KiB` (or immediately spawn `probe_and_index` on `bg_rt` with `ReadProgress`, updating UI via `notify_file_editor` as progress ticks and when indexing finishes; discard result if `repo_generation` changed or tab was closed!).
  - Render via `uniform_list("large-file-vlist", line_count, ...)` + `IntScrollbar::vertical(&handle.scroll_handle)`.
  - Inside `uniform_list` processor, fetch only visible rows (`range`) via `read_line_window(idx, horiz_char_offset, visible_cols)`, highlight the visible slice on demand with `graft_syntax::highlight_lines` (capped at `<= 8 KiB` per line), render via `cached_diff_code_line`, show inline `… (+N chars)` badge + left/right horizontal pan buttons or `Shift+Wheel` horizontal scroll for lines exceeding `DEFAULT_LINE_DISPLAY_CHARS`.
  - Header bar shows file size, total line count (or indexing progress `%`), `Read-Only` badge (with reason banner if `LossyUtf8` or `OversizedLine`), `Edit` button (stubbed for Task 7), `Find (Ctrl+F)`, `Go to Line (Ctrl+G)`.
  - Wire existing `file_find` bar (debounced `120 ms`) to `LargeSearchHandle` and `file_find.goto_input` (`Ctrl+G`) to `handle.scroll_handle.scroll_to_item(target_line - 1, ScrollStrategy::Center)`.
  - On `fs_watcher` events, call `check_active_large_file_disk_sync` on `bg_rt` (`check_and_grow()`); auto-update line count on `GrowOutcome::Appended` and show conflict banner on `DirtyConflict`.
  - On tab close / `reset_for_repo`: cancel `ReadProgress` + `LargeSearchHandle`, drop `Arc<LargeFileTabHandle>`, call `trim_os_working_set()`.

- [ ] **Step 4: Run verification checks**

  Run: `$env:GIT_EDITOR = $null; python scripts/check-i18n.py; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-app --features gui`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```powershell
  git add Cargo.lock crates/app locales
  git commit -m "feat(app): add virtualized large-file viewer with streaming search, goto line, and tail sync"
  ```

---

### Task 7: GPUI Large-File In-Place Editor — `LargeFileEditorView` (`EntityInputHandler` IME), Caret/Selection, Edit/Undo/Redo, Atomic Save, Single-Dirty-Tab Invariant & Window-Close Dirty Guard

**Files:**
- Modify: `crates/app/src/views/large_file.rs` (add `LargeFileEditorView` GPUI entity implementing `EntityInputHandler`, caret/selection state, keyboard & mouse handlers, single-match Replace, atomic save action, conflict banner actions)
- Modify: `crates/app/src/views/project_files.rs` (unify single-dirty-tab check `active_dirty_file_path()` across `FileEditorState` and `LargeFileTabHandle`, wire `Ctrl+S`, `Ctrl+H` single-match replace, `Edit`/`Done`/`Save` header buttons)
- Modify: `crates/app/src/workbench.rs` (update `close_center_file_tab`, `close_other_center_tabs`, `close_all_center_tabs`, `MAX_OPEN_FILE_TABS` eviction, and `handle_window_should_close` to check `active_dirty_file_path()` even when `confirm_before_exit == false`)
- Modify: `locales/en.yml`, `locales/zh-CN.yml`

**Interfaces:**
- Consumes: `LargeText::{replace_range, undo, redo, extract_range, save_atomic, is_dirty, is_readonly, line_to_char, char_to_line_col}` from Tasks 2–3; `LargeFileTabHandle` from Task 6
- Produces:
  - `LargeFileEditorView` implementing `gpui::Render` and `gpui::EntityInputHandler` (`text_for_range`, `selected_text_range`, `marked_text_range`, `unmark_text`, `replace_text_in_range`, `replace_and_mark_text_in_range`, `bounds_for_range`, `character_index_for_point`)
  - `GraftWindow::active_dirty_file_path(&self) -> Option<String>` (single source of truth across small `FileEditorState` and large `LargeFileTabHandle`)
  - `GraftWindow::enter_large_file_edit_mode(&mut self, rel_path: &str, window: &mut Window, cx: &mut Context<Self>)`
  - `GraftWindow::save_large_file(&mut self, rel_path: &str, force_on_tail_append: bool, cx: &mut Context<Self>)`
  - `GraftWindow::replace_current_large_file_match(&mut self, cx: &mut Context<Self>)`

- [ ] **Step 1: Write failing unit tests in `crates/app/src/views/large_file.rs` and `crates/app/src/workbench.rs`**

  Cover:
  - `large_editor_cursor_navigation_selection_and_ime_composition`: test arrow/Home/End/word-jump/Shift-selection, `replace_and_mark_text_in_range` CJK preedit (`"ni"` -> `"你"`), Backspace/Delete/Enter, Undo/Redo, and `COPY_MAX_BYTES` rejection.
  - `single_dirty_tab_invariant_blocks_editing_second_file`: verify `active_dirty_file_path()` reports the dirty large file and blocks entering edit mode on a second small or large file.
  - `window_close_dirty_guard_triggers_even_when_confirm_before_exit_is_false`: assert `should_prompt_unsaved_on_window_close(dirty_path.is_some(), false) == true`.

- [ ] **Step 2: Run tests to verify they fail**

  Run: `cargo test -p graft-app --features gui large_editor_cursor`
  Expected: FAIL.

- [ ] **Step 3: Implement `LargeFileEditorView` (`EntityInputHandler`), atomic save UI, single-match replace, and unified dirty-tab / window-close guards**

  Key details:
  - Register `window.handle_input(&self.focus_handle, ElementInputHandler::new(bounds, cx.entity()), cx)` in `LargeFileEditorView` paint/prepaint so Windows/macOS native IME works seamlessly (with preedit underline on `marked_range`).
  - Render caret as a solid accent vertical bar when focused in Edit mode (zero blinking timer -> strictly 0% idle CPU!).
  - Single-match Replace (`Ctrl+H` when in Edit mode): replace active `SearchMatch::char_range` via `replace_range`, refresh active search; disable `Replace All` button with tooltip explaining why it's disabled on `> 2 MiB` files.
  - `save_large_file`: runs `save_atomic(force_on_tail_append)` on `bg_rt` (showing saving toast, clearing `is_dirty`, re-indexing cleanly); on `SaveError::TailAppended`, displays conflict banner with `Reload` / `Overwrite Anyway` / `Dismiss`; on `SaveError::OriginalMutated`, disables Save/Overwrite and displays conflict banner with `Reload from Disk` / `Dismiss` (so user can copy edits first without silent corruption).
  - `handle_window_should_close`: check `self.active_dirty_file_path()` BEFORE `settings.confirm_before_exit`; if Some(rel_path), open `PendingConfirm::CloseDirtyFileTab` (or unsaved-exit prompt) and return `false`.

- [ ] **Step 4: Run verification checks**

  Run: `$env:GIT_EDITOR = $null; python scripts/check-i18n.py; cargo clippy --workspace --all-targets -- -D warnings; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-app --features gui`
  Expected: PASS.

- [ ] **Step 5: Commit**

  ```powershell
  git add crates/app locales
  git commit -m "feat(app): add GPUI LargeFileEditorView with IME, atomic save, and dirty-window guards"
  ```

---

### Task 8: macOS `LargeAlloc` (`>= 1 MiB` `mmap`/`munmap`) & Static Architecture Guardrails

**Files:**
- Create: `crates/app/src/large_alloc.rs`
- Modify: `crates/app/Cargo.toml` (add `[target.'cfg(target_os = "macos")'.dependencies] libc = "0.2"`)
- Modify: `crates/app/src/main.rs` (declare `#[cfg(target_os = "macos")] mod large_alloc;` and `#[cfg(target_os = "macos")] #[global_allocator] static ALLOC: large_alloc::LargeAlloc = large_alloc::LargeAlloc;`)
- Modify: `crates/app/src/ui_verify.rs` (extend `ui_and_gpui_safety_guardrails` with checks forbidding `memmap2`/`mmap` in `crates/large-text` and asserting `uniform_list("large-file-vlist", ...)` + `IntScrollbar::vertical` in `large_file.rs`)

**Interfaces:**
- Produces: `crates/app/src/large_alloc.rs::LargeAlloc` (`GlobalAlloc`, `LARGE = 1 << 20`, `PAGE_ALIGN = 4096`, `VM_TAG = 240 << 24`, `#[inline(never)]` on all 4 methods)

- [ ] **Step 1: Write `crates/app/src/large_alloc.rs` (with macOS unit test for alloc/alloc_zeroed/realloc/dealloc across the `1 MiB` threshold) and update `ui_and_gpui_safety_guardrails` in `ui_verify.rs`**

  Key details:
  - Isolate `unsafe` strictly inside `crates/app/src/large_alloc.rs` with explicit `// SAFETY:` comments matching Winc's exact invariants (`size >= 1 MiB && align <= 4096` -> `libc::mmap(null_mut(), size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, VM_TAG, 0)` and `libc::munmap` on `dealloc`; `realloc` crossing the `1 MiB` threshold copies `old.min(new)` bytes and frees the old allocation properly).
  - In `ui_verify.rs::tests::ui_and_gpui_safety_guardrails`, assert:
    - `crates/large-text/Cargo.toml` and all `.rs` files in `crates/large-text/src/` contain neither `memmap2` nor `libc::mmap`.
    - `crates/app/src/views/large_file.rs` contains `"large-file-vlist"` and `IntScrollbar::vertical`.

- [ ] **Step 2: Run dual Clippy and workspace tests**

  Run: `$env:GIT_EDITOR = $null; cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test --workspace --all-features`
  Expected: PASS (0 warnings, `ui_and_gpui_safety_guardrails` green).

- [ ] **Step 3: Commit**

  ```powershell
  git add Cargo.lock crates/app
  git commit -m "perf(macos,guardrails): add 1 MiB mmap LargeAlloc on macOS and large-file static guardrails"
  ```

---

### Task 9: Automated Live GPUI L3 Verification & Hard RSS Gate (`--verify-ui`) + Full Release Gate

**Files:**
- Modify: `crates/app/src/ui_verify.rs`

**Interfaces:**
- Consumes: `graft_observability::memory::sample_process_rss_mb()`, `trim_os_working_set()`, large-file viewer/editor & streaming large diff from Tasks 5–7

- [ ] **Step 1: Extend `--verify-ui` fixture repo and add Scenario 13: Large File & Streaming Large Diff with Hard RSS Gate**

  In `crates/app/src/ui_verify.rs`:
  - Generate inside the fixture repo:
    1. `logs/app_16mb.log` (`16 MiB` UTF-8 log file with a unique needle at ~75% offset).
    2. A tracked `4 MiB` file `data/large_tracked.txt` modified with 5 changed lines in the working tree.
    3. A `4 MiB` conflicted file `data/large_conflict.txt` (real `:1:/:2:/:3:` stages).
  - Record `baseline_rss_mb = graft_observability::memory::sample_process_rss_mb()`.
  - **Large File flow**: open `logs/app_16mb.log` -> settle -> assert `FileViewerContent::Large` indexed -> dispatch real `MouseMove` & `ScrollWheel` events -> run `Ctrl+F` search for the needle at ~75% offset -> jump to match -> `Ctrl+G` jump to line 10 -> enter Edit mode -> type/insert text -> Undo & Redo -> `Ctrl+S` atomic save -> verify disk content contains the inserted text -> close tab.
  - **Large Diff & Conflict flow**: select `data/large_tracked.txt` in Working Tree Diff -> assert `large_diff_meta.is_some()` & streaming banner -> dispatch pointer sweeps across diff pane -> stage hunk via `action_stage_hunk_by_idx` -> select `data/large_conflict.txt` -> assert `WorkspaceMode != ThreeWayMerge` and `large_conflict_notice.is_some()` -> trigger `"Open Full File"` and verify it opens in `FileViewerContent::Large` -> close tab.
  - **Hard RSS assertions**:
    - Track `peak_rss_mb` at every sub-step; assert `peak_rss_mb.saturating_sub(baseline_rss_mb) <= 40` (fails `--verify-ui` with explicit error message if exceeded).
    - After closing large tabs and calling `trim_os_working_set()`, settle and sample `final_rss_mb`; assert `final_rss_mb <= if cfg!(debug_assertions) { 160 } else { 100 }`.

- [ ] **Step 2: Run the full Graft verification gate**

  Run:
  ```powershell
  $env:GIT_EDITOR = $null
  cargo fmt --all -- --check
  python scripts/check-i18n.py
  cargo clippy --workspace --all-targets -- -D warnings
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  cargo test --workspace --all-features
  cargo run -p graft-app --features gui -- --verify-ui
  .\target\debug\graft.exe --smoke-test
  ```
  Expected: ALL 7 commands exit with code `0`, zero warnings, and `--verify-ui` logs `L3 live GPUI verification passed` with RSS gate passing.

- [ ] **Step 3: Commit**

  ```powershell
  git add crates/app/src/ui_verify.rs
  git commit -m "test(verify-ui): add large-file and streaming diff L3 scenario with hard RSS gate"
  ```
