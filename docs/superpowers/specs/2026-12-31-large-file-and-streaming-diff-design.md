# Large-File On-Demand Engine & Streaming Large Diff Design

**Date:** 2026-12-31
**Status:** Draft (pending user approval)
**Scope:** Project 1 of 2 (Large-file loading/editing + large-file Diff protection; Markdown preview will be designed separately as Project 2)

---

## 1. Intent & Motivation

Graft is a high-performance, low-memory Git client built on Rust and GPUI (`< 100 MB` RSS budget on typical repos, `< 0.5%` idle CPU). Today, two concrete failure modes block users working with large logs, generated JSON/SQL, lockfiles, or large commits:

1. **Project File Viewer (`crates/app/src/views/project_files.rs`)**:
   - Hard-rejects any file `> 2 MiB` (`MAX_VIEWER_BYTES`) as `FileViewerContent::Binary`, making it impossible to view, search, or edit large logs or data files.
   - Read-only mode truncates at `2,000` lines, and editable mode loads the entire file into `gpui-component`'s in-memory `Rope`.
2. **Working Tree & Commit Diff (`crates/git-core/src/pool.rs`, `crates/app/src/workbench.rs`)**:
   - `read_index_working_pair`, `read_head_index_pair`, and `read_commit_file_pair_against_parent` have **no size guard**: clicking a 50 MB changed file reads both old and new versions completely into RAM (`100 MB+`) and computes full-file-context (`context_lines = 100_000`) diffs in memory.
   - Minified or single-line multi-megabyte files can stall word-diffing and text shaping.

Inspired by [DEEIX-AI/Winc](https://github.com/DEEIX-AI/Winc), this design introduces a disk-backed large-file engine (`crates/large-text`), a dedicated virtualized GPUI large-file viewer/editor, a streaming hunk-only Git diff pipeline for large files, long-line rendering guards, and macOS large-allocation OS memory reclamation.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **Instant open & tiny memory footprint for large files (`> 2 MiB`, up to multi-GB on 64-bit)**:
  - Open any large UTF-8 text/log file with instant first-screen rendering (`64 KiB` / `256` lines) while sparse line checkpoints (`64` lines / `64 KiB`) are built in parallel in the background.
  - Keep memory proportional to viewport + edits (e.g., a 1 GB log file's checkpoint index is `~384 KB`), never loading the entire file into RAM.
  - Support virtualized infinite scrolling, `Ctrl+G` jump-to-line, streaming background `Ctrl+F` literal/regex search, copy selection (bounded), live tail-append reload when a log grows, and ultra-long single-line protection.
- **Seamless in-place editing & atomic save for large files**:
  - Allow switching a large UTF-8 file from Read-Only to Edit mode and editing anywhere in the file using an in-memory Piece Table (`Original` disk slices + `Added` buffer), with single-cursor navigation, mouse/keyboard selection, CJK IME composition (`EntityInputHandler`), undo/redo, and safe atomic saving with external-modification verification.
- **Zero-blowup Diff & Commit History on large files**:
  - Automatically detect when either side of a diff exceeds `2 MiB` before reading full blobs; bypass full-file reads and stream `git diff -U3` hunks directly with a hard byte/line cap so memory stays within a few megabytes while preserving hunk/line stage/unstage/revert.
  - Protect Diff rendering against ultra-long single lines (minified JS/JSON/lockfiles).
- **Cross-platform OS memory return**:
  - Pair existing Windows `SetProcessWorkingSetSizeEx` working-set trimming with a macOS `LargeAlloc` (`>= 1 MiB` via anonymous `mmap`/`munmap`) so closing large files/diffs returns RSS promptly on both Windows and macOS.

### Non-Goals
- Multi-cursor editing, code folding, LSP diagnostics, or auto-formatting in the `> 2 MiB` large-file editor (files `<= 2 MiB` continue using `IntCodeEditor` unchanged).
- Legacy non-UTF-8 encoding editing (GBK, Shift-JIS, UTF-16). Non-UTF-8 large files open in lossy UTF-8 **read-only** preview mode rather than being rejected as binary (unless NUL bytes indicate a true binary file).
- Remote/SSH filesystem mirroring (Graft operates on local Git repositories and worktrees).
- Markdown rich rendering (explicitly deferred to Project 2).

### Anti-Goals (Failure Conditions)
- **Never use `mmap` for backing repository files**: on Windows, memory-mapped handles lock files and break `git checkout` / `git clean` / log rotation; on macOS, external file truncation causes uncatchable `SIGBUS` crashes.
- **Never block the GPUI UI thread** on full-file scanning, streaming search, or atomic large-file save.
- **Never degrade `<= 2 MiB` files or normal diffs**: small files stay on `IntCodeEditor` and normal diffs keep full-file context (`context_lines = 100_000`) and inline right-pane editing.
- **Never violate `AGENTS.md` guardrails**: zero polling loops (idle CPU `< 0.5%`), all UI controls from `graft_ui_shell::components`, `LC_ALL=C` + `-c core.longpaths=true` on Windows for Git subprocesses, zero raw `.overflow_*scroll()` / `.text_size(px(...))`.

---

## 3. Constraints & Codebase Context

- **Target platforms**: Windows and macOS (Linux deferred).
- **Existing small-file editor**: `crates/app/src/views/project_files.rs` binds active `<= 2 MiB` text tabs to `gpui-component`'s `IntCodeEditor` (backed by an in-memory `Rope` + `LimnInputHighlighter`). `IntCodeEditor` cannot mount a disk-backed Piece Table without loading the full file into memory.
- **Existing Diff pipeline**:
  - `crates/git-core/src/pool.rs` provides `read_index_working_pair`, `read_head_index_pair`, and `read_commit_file_pair_against_parent`.
  - `crates/diff-engine/src/lib.rs` defines `DiffHunk { old_start, old_count, new_start, new_count, lines }` and `build_unified_hunks`.
  - `crates/app/src/views/diff/{mod,side_by_side,unified,continuous,syntax}.rs` render `DiffContent::Hunks(Arc<Vec<DiffHunk>>)` with `DiffRenderCache` and `cached_diff_code_line`.
  - Hunk/line staging uses `action_{stage,unstage,revert}_{hunk,lines}_by_idx` which only requires standard `DiffHunk` values (works identically on `-U3` hunks).
- **Existing syntax highlighter**: `crates/syntax/src/lib.rs` (`limn-hl`) supports fast stateless/checkpoint lexical scanning with `MAX_HIGHLIGHT_LINE_BYTES = 8 KiB`.
- **Windows file-sharing requirement**: Open disk handles in `crates/large-text` MUST use `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE` (`OpenOptionsExt::share_mode(0x7)`) so external processes (`git checkout`, `git reset`, log writers, log rotators) are never blocked with `ERROR_SHARING_VIOLATION`.

---

## 4. Approaches Considered & Selected Approach

### Ruled Out: `mmap` (`memmap2`) Backing
Mapping large repository files directly into virtual memory causes Windows file-locking failures during Git operations and uncatchable `SIGBUS` crashes on macOS when logs are truncated externally. Ruled out unconditionally.

### Approach 1 (Selected): Independent `crates/large-text` + Dedicated GPUI Large-File View + Streaming `git diff -U3`
- Build a pure-Rust, GUI-free `crates/large-text` crate encapsulating disk-backed positioned I/O, parallel sparse line checkpoints, Piece Table editing, streaming search, tail-append detection, and atomic saving.
- Build a dedicated virtualized GPUI large-file viewer/editor (`crates/app/src/views/large_file.rs`) implementing GPUI's `EntityInputHandler` for single-cursor editing, selection, CJK IME, undo/redo, and on-demand visible-line `limn-hl` highlighting.
- Add size pre-flight checks and streaming `git diff -U3` hunk parsing in `crates/git-core` + `crates/diff-engine`.
- Add `#[cfg(target_os = "macos")]` `LargeAlloc` (`>= 1 MiB` `mmap`/`munmap`).
- **Why selected**: Delivers true seamless full-file browsing and editing with minimal memory, isolates all complex file-index / Piece Table / save-safety logic in a pure-Rust unit-testable crate, and keeps `<= 2 MiB` paths untouched.

### Approach 2 (Not Selected): `crates/large-text` Read-Only + Windowed `IntCodeEditor` Editing
- Use `LargeText` for read-only browsing, and when editing, slice a local `±1,000`-line window into `IntCodeEditor` and splice it back on save.
- **Why rejected**: Introduces a jarring modal "edit window" boundary, prevents seamless edits across arbitrary regions of a file in one session, and complicates undo/redo across windows.

---

## 5. Detailed Design

### 5.1 Thresholds & Resource Constants (Author's Calls)

| Constant | Value | Rationale |
|---|---|---|
| `LARGE_FILE_THRESHOLD` | `2 MiB` | Matches existing `MAX_VIEWER_BYTES`; every file previously rejected as Binary now opens seamlessly. |
| `LARGE_DIFF_THRESHOLD` | `2 MiB` | Avoids full-blob reads and `context_lines = 100_000` diffs above 2 MiB. |
| `BINARY_SNIFF_BYTES` | `8 KiB` | Standard Git/Winc NUL-byte sniff window. |
| `PREVIEW_BYTES` / `PREVIEW_ROWS` | `64 KiB` / `256` lines | Instant first-screen display before background indexing finishes. |
| `CHECKPOINT_LINES` / `CHECKPOINT_BYTES` / `CHECKPOINT_MIN_BYTES` | `64` / `64 KiB` / `4 KiB` | ~384 KB index for a 1 GB file; O(log N) lookup + tiny `<= 64 KiB` probe read. |
| `SCAN_CHUNK` / `SEGMENT_MIN` | `1 MiB` / `32 MiB` | 1 thread for `< 64 MiB`, up to `min(num_cpus, 4)` parallel workers on huge files (honors Graft's `<= 4` worker budget). |
| `DEFAULT_LINE_DISPLAY_CHARS` | `4,096` chars | Prevents single minified lines from stalling text shaping; user can horizontally scroll / expand slices. |
| `LINE_READONLY_CAP` | `16 MiB` | Files containing any single line `> 16 MiB` open read-only to prevent pathological single-line edit buffers. |
| `COPY_MAX_BYTES` | `64 MiB` | Prevents `Ctrl+A` + `Ctrl+C` on a multi-GB file from exhausting RAM. |
| `MEMO_CAP` | `1,024` entries | Viewport line-offset cache; ~100% hit rate while scrolling without disk reads. |
| `MAX_UNDO_BYTES` | `16 MiB` | Bounds total retained edit history memory in large-file editing. |
| `MAX_SEARCH_MATCHES` | `10,000` matches | Caps search match table memory; UI shows `10,000+` when capped. |
| `MAX_LARGE_DIFF_BYTES` / `MAX_LARGE_DIFF_LINES` | `4 MiB` / `2,000` lines | Hard streaming cap on `git diff -U3` output; aligned 1:1 with existing `MAX_DIFF_LINES = 2,000` in `diff/mod.rs` so no streamed lines are silently dropped and eager rendering stays `< 200 ms` / `< 20 MB` (author's call). |
| `DIFF_WORD_SPAN_MAX_LINE_BYTES` | `1,024` bytes | Skips expensive inline word-diff on ultra-long lines. |

---

### 5.2 Part A: `crates/large-text` Pure-Rust Engine

Add workspace member `crates/large-text` (dependencies: `memchr`, `regex`, `anyhow`; zero GUI dependencies).

#### Positioned Cross-Platform File Access
- Wrap `std::fs::File` in a small `DiskReader` abstraction:
  - **Windows**: open with `OpenOptions::new().read(true).share_mode(0x7)` (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`) and read via `std::os::windows::fs::FileExt::seek_read(buf, offset)` (wrapped in a loop to handle short reads).
  - **macOS/Unix**: read via `std::os::unix::fs::FileExt::read_at(buf, offset)` (looped for short reads).
- Record file identity snapshot at open time: `size: u64`, `mtime: Option<SystemTime>`, `head_sample: Vec<u8>` (first `4 KiB`), `tail_sample: Vec<u8>` (last `4 KiB`), and `has_utf8_bom: bool`, `line_ending: LineEnding` (`Lf` or `CrLf` detected from first line).

#### Two-Phase Opening (`LargeOpenSession` / `ReadProgress`)
1. **Immediate synchronous/fast probe** (on background pool, completes in `< 1 ms`):
   - `fs::metadata` -> confirm `size > LARGE_FILE_THRESHOLD` (or allow opening smaller files in tests).
   - Read first `64 KiB` (`PREVIEW_BYTES`).
   - If first `8 KiB` contains `0x00` -> return `LargeOpenOutcome::Binary { size_bytes }`.
   - Validate UTF-8 on the preview slice (trimming trailing incomplete codepoint). If invalid UTF-8 -> set `lossy_readonly = true` and decode preview with `String::from_utf8_lossy`.
   - Extract up to `256` complete lines into `OpeningPrefix` and publish immediately via `ReadProgress` so the UI displays the file header and first screen instantaneously with an inline progress bar (`bytes_read / total_bytes`).
2. **Cancellable background parallel indexing**:
   - Split `[bom_offset .. size]` into segments (`segment_count = (size / SEGMENT_MIN).clamp(1, 4)`), each scanned in `1 MiB` chunks using `memchr::memchr_iter(b'\n', ...)` to count lines, verify UTF-8 (unless already `lossy_readonly`), detect any single line `> LINE_READONLY_CAP` (setting `long_line_readonly = true`), and emit `Checkpoint { line, byte, char }` every `64` lines (with `>= 4 KiB` gap) or every `64 KiB`.
   - Merge segment checkpoints by offsetting cumulative `(line, char)` counts from prior segments.
   - Verify file was not truncated or overwritten mid-index (`current_len >= initial_len` and `head_sample` intact). If the file grew during indexing, keep the indexed prefix `[0..initial_len]` and let incremental tail sync pick up the appended tail.
   - On tab close or repo switch, `ReadProgress::cancel()` flips an `AtomicBool` so worker threads exit on the next `1 MiB` chunk.

#### Piece Table & Coordinate Model (`LargeText`)
- `pieces: Vec<Piece>` where `Piece { source: Original | Added, start: u64, bytes: u64, chars: u64, newlines: u64, orig_line: u64, orig_char: u64 }`.
- `added: String` (append-only memory buffer for newly inserted/pasted text).
- **Line reading API**:
  - `line_count(&self) -> usize` (O(1) from tracked `total_newlines + 1`).
  - `read_line_window(&self, line_idx: usize, char_offset: usize, max_chars: usize) -> LineWindow { text: String, total_chars: usize, truncated_left: bool, truncated_right: bool }` — binary-searches pieces & checkpoints, checks `MEMO_CAP = 1,024` line-position memo, reads at most a bounded chunk from disk, strips trailing `\r\n`/`\n`, and returns only the requested character window.
  - `is_readonly(&self) -> bool` and `readonly_reason(&self) -> Option<ReadOnlyReason>` (`LossyUtf8`, `OversizedLine`, or `UserLocked`).
- **Editing API** (rejected when `is_readonly()`):
  - `replace_range(&mut self, char_range: Range<usize>, text: &str) -> Result<EditRecord>` — splits affected pieces, appends `text` to `added`, updates line/char totals, invalidates affected memo entries, pushes inverse op to bounded undo stack (`MAX_UNDO_BYTES`), clears redo stack.
  - `undo(&mut self) -> Option<CursorPos>` / `redo(&mut self) -> Option<CursorPos>`.
  - `extract_range(&self, char_range: Range<usize>, max_bytes: usize) -> Result<String, CopyLimitExceeded>` — enforces `COPY_MAX_BYTES = 64 MiB`.
  - `is_dirty(&self) -> bool`.

#### Incremental Tail Append (`check_and_grow`)
- Triggered by Graft's existing `fs_watcher` on the active large file (debounced, off UI thread):
  - Compare disk metadata against snapshot:
    - **Unchanged**: no-op.
    - **Grown only** (`new_len > old_len`, `head_sample` and `tail_sample` still match disk, and `!is_dirty()`): scan only `[old_len .. new_len]`, append new checkpoints, extend the trailing `Original` piece (or push a new `Original` piece), update `size`/`mtime`/`tail_sample`. Zero full-file rescan!
    - **Modified/truncated mid-file**:
      - If `!is_dirty()`: trigger clean background reload.
      - If `is_dirty()`: set `external_change_conflict = true` so the UI shows a non-destructive warning banner ("File changed on disk" with `Reload` / `Keep Mine`).

#### Streaming Background Search (`LargeSearchHandle`)
- Takes a cheap immutable snapshot of `LargeText` (`Arc<DiskReader>` + `Arc<Vec<Checkpoint>>` + cloned `pieces` + `Arc<str>` snapshot of `added`, or `Arc<String>`).
- Streams text in `1 MiB` line-aligned chunks on the background runtime, running `memchr::memmem` (literal) or `regex::Regex` (regex / case-insensitive).
- Records `SearchMatch { line_idx: usize, byte_in_line: Range<usize>, char_range: Range<usize> }` up to `MAX_SEARCH_MATCHES = 10,000` (setting `capped = true` if exceeded).
- Publishes incremental progress (`matches_found`, `bytes_scanned`, `done`) via atomic/mutex state so the UI updates match count smoothly and supports instant cancellation on the next keystroke.

#### Atomic Safe Save (`save_atomic`) — Data-Safety Invariant (Author's Call)
Because `Original` pieces reference byte offsets in the live disk file without keeping a full RAM/disk snapshot copy, **splicing edits into a file that was modified or truncated in-place on disk would silently corrupt the output**. Therefore:
1. Classify external file state before writing:
   - **Intact (`Unchanged`)**: `size`, `mtime`, `head_sample`, and `tail_sample` match the open snapshot -> save proceeds normally.
   - **Pure Tail Append (`TailAppended`)** (`new_len > old_len`, `head_sample` and original-offset `tail_sample` still match): the `[0..old_len]` bytes referenced by `Original` pieces are 100% intact. Return `SaveError::TailAppended` by default so the user knows new lines were appended on disk; allow explicit `save_atomic(force = true)` only in this state (or on macOS/Unix where the open FD still points to an intact unlinked inode after atomic replace).
   - **In-Place Mutated or Truncated (`BackingCorrupted`)**: `Original` byte offsets are no longer valid. **Force-overwrite is unconditionally disabled** (`SaveError::OriginalMutated` even when `force = true`) to guarantee zero silent corruption. In this state, `"Dismiss"` lets the user inspect/copy their edited text (`Ctrl+C`), and `"Reload from Disk"` discards edits and reloads cleanly.
2. When safe to write, create a unique temp file in the **same directory** (`.graft-save-<pid>-<nonce>.tmp`) to guarantee same-filesystem atomic replace.
3. Stream all `pieces` sequentially in `1 MiB` chunks into the temp file (re-applying `CrLf` if the original file used CRLF), flush, and `sync_all()`.
4. Replace target file atomically:
   - **macOS/Unix**: `std::fs::rename(tmp, target)`.
   - **Windows**: `MoveFileExW(tmp, target, MOVEFILE_REPLACE_EXISTING)` (permitted while open because `DiskReader` uses `FILE_SHARE_DELETE`), then reopen `DiskReader` on the new file and rebuild checkpoints in the background (while immediately resetting `is_dirty = false` and serving from the new file).
5. On any failure, clean up the temp file and leave the original file untouched.

---

### 5.3 Part B: GPUI Large-File Viewer & In-Place Editor

- **Integration point**: Extend `FileViewerContent` in `crates/app/src/views/project_files.rs`:
  ```rust
  pub(crate) enum FileViewerContent {
      Text { ... },
      Large(Arc<LargeFileTabHandle>),
      Binary { size_bytes: u64 },
      Error(String),
  }
  ```
  - `CenterFileTab` stays cheap to clone (`Arc` handle).
  - Opening a file `> LARGE_FILE_THRESHOLD` creates a `LargeFileTabHandle` (initially showing the `64 KiB` `OpeningPrefix` + indexing progress bar in the header, then swapping seamlessly to the indexed `LargeText` when indexing completes).
  - Closing a large-file tab cancels any in-flight indexing/search, drops the `LargeText` & disk handle, and calls `trim_os_working_set()`.

- **UI Layout (`crates/app/src/views/large_file.rs`)**:
  - Reuses the existing File Viewer header bar (path breadcrumb, file size + line count badge, encoding/mode pill, `Read-Only` / `Edit` toggle button, `Save` button when dirty, `Ctrl+F` Find button, `Ctrl+G` Go to Line button, Soft Wrap disabled with tooltip for large files).
  - **Info/Warning Banner** (using `IntBanner` from `graft_ui_shell`):
    - While indexing: compact progress indicator (`Indexing large file… 42% (420 MB / 1.0 GB)`).
    - When `LossyUtf8` or `OversizedLine`: explains why Edit mode is disabled.
    - When `external_change_conflict`:
      - If `TailAppended`: offers `Reload` / `Overwrite Anyway` / `Dismiss`.
      - If `BackingCorrupted` (in-place mutation/truncation): disables `Save` / `Overwrite`, explains why force-save is blocked to prevent corruption, and offers `Reload from Disk` / `Dismiss` (so user can copy edits first).
  - **Virtualized Viewport**:
    - `uniform_list("large-file-vlist", total_lines, ...)` + `IntScrollbar::vertical(&state.scroll_handle)` + synced horizontal offset for lines wider than the viewport.
    - Each visible row (`~40–60` rows) fetches `read_line_window(line_idx, horiz_char_offset, visible_cols)` — never allocates full multi-megabyte lines.
    - Visible rows are syntax-highlighted on demand using `graft_syntax` (`limn-hl`) over only the visible range (skipped on lines `> 8 KiB` or `PlainText`) and rendered through the existing `cached_diff_code_line` / shaped-line path.
    - Lines exceeding `DEFAULT_LINE_DISPLAY_CHARS` (4,096) show an inline `… (+N chars)` pill and support horizontal scrolling via `h_scroll_chars` (with a lightweight horizontal scrollbar when the visible viewport contains long lines).

- **Editing & Input Handling (GPUI `EntityInputHandler`)**:
  - Wrap the large-file editor surface in a focused GPUI entity `LargeFileEditorView` implementing `gpui::EntityInputHandler` so native Windows/macOS IME (including Chinese Pinyin preedit underlines via `marked_range`) works cleanly.
  - **Default mode**: Read-Only (clicking selects/copies, `Ctrl+F` searches, `Ctrl+G` jumps). Clicking `Edit` (or pressing `Enter` on the Edit button) enters Edit mode if `!large_text.is_readonly()`.
  - **Supported edit interactions**:
    - Caret rendering (blinking or solid vertical accent bar in active pane, zero idle timer when unfocused or read-only).
    - Mouse: single-click places caret, Shift+click extends selection, double-click selects word, triple-click selects line, drag selects across visible lines (with edge auto-scroll).
    - Keyboard: Left/Right/Up/Down, Home/End, PageUp/PageDown, Ctrl+Home/Ctrl+End, Ctrl+Left/Right (word jump), Shift variants for selection, Backspace/Delete, Enter (inserts detected `Lf`/`CrLf`), Tab (4 spaces or `\t`), `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` Undo/Redo, `Ctrl+C` / `Ctrl+X` / `Ctrl+V` (with toast if copy exceeds `64 MiB`), `Ctrl+S` triggers background atomic save with toast feedback.
  - **Single-Dirty-Tab Invariant & Window-Close Guard (Author's Call)**:
    - Enforce Graft's existing global **single dirty file tab per window** invariant across both `IntCodeEditor` (`<= 2 MiB`) and `LargeFileEditorView` (`> 2 MiB`) tabs (attempting to enter Edit mode on a second file while another tab has unsaved changes shows the existing `file_viewer.unsaved_other` toast). This reuses `PendingConfirm::CloseDirtyFileTab { rel_path }`, `close_other_center_tabs`, `close_all_center_tabs`, and `MAX_OPEN_FILE_TABS` eviction seamlessly.
    - Additionally, update `handle_window_should_close` (`workbench.rs`) so closing a window or exiting Graft when **any** file tab (small or large) is dirty **always** prompts the unsaved-changes confirmation dialog—even if `settings.confirm_before_exit` is `false`.
  - **Live Find, Single-Match Replace & Go to Line (Author's Call)**:
    - `Ctrl+F` opens the existing `file_find` bar wired to `LargeSearchHandle` (debounced `120 ms`, cancels prior search on new input, Enter / Shift+Enter jumps `Next` / `Prev` match and scrolls `uniform_list` to that line, highlighting matches on visible rows).
    - `Ctrl+H` Replace on `> 2 MiB` files: when in Edit mode, support **single-match Replace** on the active match via `replace_range` (triggering a quick re-search or offset adjustment), while **disabling `Replace All`** with a clear tooltip (preventing incomplete/corrupt bulk rewrites under the `10,000`-match search cap and `16 MiB` undo cap).
    - `Ctrl+G` opens the existing Go to Line bar and jumps immediately to `1..=line_count` via `scroll_handle.scroll_to_item(..., ScrollStrategy::Center)`.

---

### 5.4 Part C: Streaming Large Diff & Long-Line Protection

#### Pre-Flight Size Check (`crates/git-core/src/pool.rs`)
- Add `GitReadPool::diff_file_or_stream(...)` (or explicit size pre-flight helper `stat_diff_pair_bytes`):
  - **Working Tree (Unstaged)**: check `fs::metadata(repo.join(path)).len()` and `git cat-file -s :0:<path>` (fallback `HEAD:<path>`).
  - **Working Tree (Staged)**: check `git cat-file --batch-check` for `HEAD:<path>` and `:0:<path>`.
  - **Commit Diff**: single `git cat-file --batch-check` querying `<parent>:<old_path>` and `<oid>:<path>`.
- **Routing**:
  - Both sides `<= LARGE_DIFF_THRESHOLD` (`2 MiB`): keep existing exact behavior (`read_*_pair` + `build_unified_hunks` with full context + syntax cache + right-pane inline edit).
  - Either side `> LARGE_DIFF_THRESHOLD`:
    - Check binary first (`git diff --numstat` reports `-\t-` for binary, or NUL sniff on working file). If binary -> `DiffContent::Binary`.
    - Stream `git diff -U3 --no-color --no-ext-diff` (adding `-w` when `ignore_whitespace`, `--ignore-cr-at-eol` when `ignore_crlf`; pinned to `LC_ALL=C` and `-c core.longpaths=true` on Windows):
      - Unstaged: `git diff -U3 ... -- <path>`
      - Staged: `git diff --cached -U3 ... -- <path>`
      - Commit: `git diff -U3 ... <parent> <oid> -- <old_path> <path>` (or `git diff-tree -p -U3` for root commits)
    - Read stdout asynchronously line-by-line via `tokio::io::BufReader` into `graft_diff_engine::parse_unified_diff_stream(...)`.
    - Stop reading and kill the child process as soon as `bytes_read >= MAX_LARGE_DIFF_BYTES (4 MiB)` OR `parsed_lines >= MAX_LARGE_DIFF_LINES (2,000)`, marking `truncated = true`.

#### Unified Diff Stream Parser (`crates/diff-engine/src/lib.rs`)
- Add `pub fn parse_unified_diff(input: &str, max_lines: usize) -> (Vec<DiffHunk>, bool)`:
  - Parses standard `@@ -old_start[,old_count] +new_start[,new_count] @@` hunk headers and `+`/`-`/` ` body lines into `Vec<DiffHunk>` (ignoring `\ No newline at end of file` markers without corrupting line counts).
  - Returns `(hunks, truncated)`.

#### Diff UI & Continuous Diff Integration (`crates/app/src/views/diff/`)
- Extend `DiffDataState` with `large_diff_meta: Option<LargeDiffMeta { old_bytes: u64, new_bytes: u64, truncated: bool }>`.
- When `large_diff_meta.is_some()`:
  - Display a compact `IntBanner` (`Info` or `Warning` when truncated) below the diff toolbar: e.g. `"Large file (48.2 MB): showing changed hunks only"` (or `"… truncated at 2,000 lines"`), with an `"Open Full File"` action button for working-tree files that opens the file in the Large-File tab.
  - Hunk/line stage, unstage, and revert (`action_*_by_idx`) work out of the box on the parsed `-U3` `DiffHunk`s.
  - Disable inline right-pane editing (`enter_diff_right_edit`) when `large_diff_meta.is_some()` (tooltip directs user to `"Open Full File"`).
  - Continuous multi-file diff (`crates/app/src/views/diff/continuous.rs`) uses the exact same size pre-flight + streaming `-U3` path so opening "All Files" on a commit containing a 50 MB file never loads full blobs into RAM.
- **Conflicted Large Files (`3-Way Merge`) & Secondary Blob Views (Author's Call)**:
  - **Conflicted `> 2 MiB` files (`select_working_file` -> `ThreeWayMerge`)**: check `fs::metadata` and `:1:`/`:2:`/`:3:` sizes before calling `pool.read_merge_stages`. If any stage exceeds `LARGE_DIFF_THRESHOLD` (`2 MiB`), do **not** allocate 3× full-file RAM or launch `IntCodeEditor`; instead stay in Diff/Banner view with a clear `IntBanner` (`"Large conflicted file (XX MB): 3-Way Merge disabled to protect memory"`) plus an `"Open Full File"` action button that opens the working file (with Git conflict markers) in the Large-File Editor for direct resolution and saving.
  - **`Compare Commits` / `Compare with Local` (`select_compare_commit_file`)**: reuse the exact same size pre-flight + streaming `git diff -U3` path so comparing large files between arbitrary commits or against local never reads full blobs into RAM.
  - **`Revision Browser` (`Show Repository at Revision`)**: check `git cat-file -s <oid>:<path>` before calling `read_blob_at_revision`; for blobs `> 256 KiB` (`MAX_PREVIEW_BYTES`), stream-read only the first `256 KiB` via `git show` + early pipe close (avoiding buffering a 50 MB blob just to truncate it to 256 KiB!).
- **Long-Line Diff Rendering Guard** (applies to ALL diffs, small or large):
  - In `DiffRenderCache::from_hunks`, skip `compute_inline_diff_spans` whenever either side exceeds `DIFF_WORD_SPAN_MAX_LINE_BYTES` (`1,024` bytes).
  - In `side_by_side.rs` and `unified.rs`, clip rendered display text at `DEFAULT_LINE_DISPLAY_CHARS` (`4,096` chars) with a muted `… (+N chars)` suffix (while leaving `DiffHunk.lines` untouched so `format_hunk_patch` / `format_line_patch` always produce exact Git patches).

---

### 5.5 Part D: macOS `LargeAlloc` & Platform Memory Reclamation

- Add `crates/app/src/large_alloc.rs` compiled under `#[cfg(target_os = "macos")]` and registered via `#[global_allocator]`:
  - Allocations with `size >= 1 MiB` and `align <= 4096` go directly to anonymous `libc::mmap(..., PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, VM_TAG, 0)` and are returned immediately on `dealloc` via `libc::munmap`.
  - All smaller or over-aligned allocations forward to `std::alloc::System`.
  - `#[inline(never)]` on the 4 `GlobalAlloc` methods to avoid binary bloat.
  - Strictly isolate `unsafe` to this single well-commented module with unit tests verifying round-trip alloc/realloc/dealloc across the 1 MiB boundary.
- On Windows, continue calling `trim_os_working_set()` on coarse lifecycle boundaries, adding calls when closing a large-file tab or leaving a large diff.

---

## 6. What Is Left to the Builder

- Exact internal struct layouts and module decomposition inside `crates/large-text` (e.g., `reader.rs`, `index.rs`, `piece_table.rs`, `search.rs`, `save.rs`).
- Exact i18n keys in `locales/en.yml` and `locales/zh-CN.yml` (passing `python scripts/check-i18n.py`).
- Exact GPUI focus/action wiring for `LargeFileEditorView` within `FileEditorPane` and `GraftWindow::handle_key_down`.
- Exact unit test and `--verify-ui` scenario structure.

---

## 7. Automated Tests, Memory Ceilings & Acceptance Criteria

All memory ceilings below are enforced as **automated test assertions** using `graft_observability::memory::sample_process_rss_mb()` (Windows `K32GetProcessMemoryInfo` / macOS `MACH_TASK_BASIC_INFO`) and structural byte-accounting assertions so any regression fails CI automatically.

### 7.1 Automated Unit & Integration Tests (`cargo test --workspace --all-features`)

1. **`crates/large-text` Engine Correctness & Memory Ceiling Suite**:
   - **Indexing & coordinates**: multi-segment parallel indexing accuracy across CRLF & LF, UTF-8 multibyte chars, UTF-8 BOM, empty files, files without trailing newline, lossy non-UTF-8 read-only fallback, and `> 16 MiB` single-line read-only lock.
   - **Piece Table editing**: insert, delete, replace across piece boundaries, undo/redo round-trip, `MAX_UNDO_BYTES (16 MiB)` eviction cap, and `COPY_MAX_BYTES (64 MiB)` rejection without allocating the range.
   - **Streaming search**: literal, case-insensitive, regex, mid-scan cancellation, and `MAX_SEARCH_MATCHES (10,000)` cap.
   - **Tail-append & save safety**: incremental `check_and_grow()` without full rescan, `TailAppended` vs `BackingCorrupted` (`OriginalMutated` rejects `force = true`), atomic save round-trip, and Windows `FILE_SHARE_DELETE` external rename/delete while open.
   - **Automated 64 MiB Large-File Memory Ceiling Test**:
     - Generates a temporary `64 MiB` (~1,000,000-line) log file, opens and indexes it, scrolls 20 random viewports, runs streaming search, performs 50 edits, and atomically saves.
     - **Hard assertions**:
       - Checkpoint index heap size `<= 2 MiB` (`< 64 KiB` expected for 64 MiB).
       - Process RSS delta during open + scroll + search + edit + save **`<= 24 MiB`**.
       - Retained undo history bytes `<= 16 MiB` even after 500 large edits.

2. **`crates/git-core` & `crates/diff-engine` Streaming Large Diff Suite**:
   - **`parse_unified_diff`**: multi-hunk, single-line hunks, `\ No newline at end of file`, and `MAX_LARGE_DIFF_LINES (2,000)` / `MAX_LARGE_DIFF_BYTES (4 MiB)` early termination.
   - **Automated 16 MiB Streaming Diff & Blob Guard Memory Ceiling Test**:
     - Creates a temp Git repo containing a `16 MiB` tracked text file with a 5-line modification, a `16 MiB` massively rewritten file, and a `10 MiB` minified single-line JSON file.
     - **Hard assertions**:
       - 5-line edit on `16 MiB` file streams via `git diff -U3` with `truncated == false`, completes in `< 500 ms`, and keeps RSS delta **`<= 20 MiB`**.
       - Massively rewritten `16 MiB` file stops at `<= 2,000` lines / `<= 4 MiB` (`truncated == true`), kills child process cleanly, and keeps RSS delta **`<= 20 MiB`**.
       - `Revision Browser` streaming preview on a `16 MiB` blob reads `<= 256 KiB` and keeps RSS delta **`<= 8 MiB`**.
       - Long-line word-diff skip (`> 1,024` bytes) and `4,096`-char display truncation preserve exact raw `DiffHunk` lines for `format_hunk_patch` / `format_line_patch`.

3. **Static Architecture Guardrails (`ui_and_gpui_safety_guardrails`)**:
   - Assert `crates/large-text` never imports `memmap2` or calls `mmap` on repository files.
   - Assert `crates/app/src/views/large_file.rs` virtualizes rows with `uniform_list("large-file-vlist", ...)` and attaches `IntScrollbar::vertical(...)`.

### 7.2 Automated Live GPUI L3 Verification & Hard RSS Gate (`--verify-ui`)

Extend `crates/app/src/ui_verify.rs` with a dedicated **Large File & Streaming Diff Scenario** in the fixture repo:
- **Large File Lifecycle**: generate a `16 MiB` log file in the fixture repo, open it in Project Files, assert instant prefix display then indexed state, scroll to middle & end via real `MouseMove` / `ScrollWheel` events, run `Ctrl+F` streaming search and jump to match, `Ctrl+G` jump to line, toggle Edit mode, type/insert text, Undo/Redo, `Ctrl+S` atomic save and verify updated disk content, test dirty-tab close confirmation, and close the tab.
- **Large Diff & Large Conflict Lifecycle**: open a `4 MiB` modified file in Working Tree Diff -> assert streaming `-U3` banner renders, hunk stage works, inline right-pane edit is disabled, and pointer sweeps across the entire diff surface produce zero panics; open a `4 MiB` conflicted file -> assert 3-Way Merge is bypassed with banner and `"Open Full File"` opens it in the Large-File Editor.
- **Hard Automated RSS Gate inside `--verify-ui`** (sampled via `sample_process_rss_mb()`):
  - Baseline RSS recorded before opening the `16 MiB` file and `4 MiB` diffs.
  - Peak RSS delta during large-file + large-diff scenarios **`<= 40 MiB`**.
  - Total process RSS ceiling at end of scenario (after closing large-file tab + `trim_os_working_set()`): **`<= 160 MiB`** in debug profile / **`<= 100 MiB`** in release profile (fails `--verify-ui` with non-zero exit code if exceeded).

### 7.3 Companion Policy for Project 2 (Markdown Preview)
When Project 2 (low-memory Markdown Preview) is designed next, it will follow this exact same automated test + hard RSS ceiling discipline (e.g., `1 MiB` / `4 MiB` Markdown document with `SHED_BLOCKS` shedding and multi-image off-screen bitmap eviction asserted in both unit tests and `--verify-ui` with a `<= 30 MiB` peak RSS delta ceiling).

### 7.4 Full Graft Quality Gate
- `cargo fmt --all -- --check`
- `python scripts/check-i18n.py`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --all-features`
- `cargo run -p graft-app --features gui -- --verify-ui`
- `.\target\debug\graft.exe --smoke-test`
