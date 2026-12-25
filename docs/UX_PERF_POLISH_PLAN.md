# Graft UX, Performance & Architecture Polish Plan

- **Status:** Planned (Awaiting Approval)
- **Baseline Commit:** `982d2d4` (`main`)
- **Target Platforms:** Windows 11 & macOS (first-class)
- **Compliance Reference:** `AGENTS.md` (JetBrains IntelliJ IDEA *Islands* UI, Single Component Source of Truth in `graft_ui_shell::components`, `< 0.5%` idle CPU, `< 100 MB` RSS, dual Clippy gate)

---

## Executive Summary

This plan addresses seven verified UX, performance, and architecture issues discovered during live usage and codebase inspection:

1. **Excessive OS System Notifications** — Routine clicks trigger Windows OS toasts because `push_toast` / `show_toast` default to OS notifications and `enable_system_notifications` defaults to `true`.
2. **Left Dock Scrollbars & Commit Panel Status Badge Clipping** — Left sidebar containers lack horizontal scrolling and unconstrained scroll wrappers plus fixed-width hover-action reservations push the Commit panel's `M`/`A`/`D` badges off-screen.
3. **Left Branches Context Menu** — Positioning double-scales window coordinates, uses hardcoded viewport clamps, lacks icons on several actions, and misses core IntelliJ branch workflows (Pull/Update, Push, Compare with Current, Filter Log, Delete Remote Branch, Worktree creation).
4. **Slow Right-Side Details/Diff on Git Log Commit Click** — Clicking a commit executes up to 4 sequential `git` subprocesses before updating the UI, runs diff + Tree-sitter highlighting synchronously on the main UI thread, and has zero LRU caching.
5. **Slow Left Project Files Panel** — Renders all expanded rows eagerly without `uniform_list` virtualization, runs `std::fs::read_dir` / `load_readonly_file_tab` synchronously on the UI thread, and rebuilds Git tint maps and flattened tree rows on every render frame.
6. **File Viewer & Editor UX** — Read-only mode uses non-selectable `StyledText` line rows (only single-line selection), entering Edit mode resets scroll position to the top via `set_value()`, and meta-bar controls mix hand-rolled `div()` buttons with mismatched `IntButton` variants.
7. **Global `ui-shell` & `AGENTS.md` Compliance Audit** — Eliminate remaining `gpui_kit::component::input::Editor` direct imports, raw `.overflow_x_scroll()` calls, hand-rolled buttons, and verify full token/i18n/Clippy/UI parity.

---

## Detailed Root-Cause Diagnosis & Technical Design

### 1. Eliminate Unnecessary OS System Notifications

**Root Cause (Verified):**
- `crates/app/src/config.rs:169` sets `enable_system_notifications: true` by default.
- `crates/app/src/workbench.rs:2817-2891`: `show_toast()` passes `allow_system_notification = true`, and `push_toast()` delegates to `show_toast()`.
- Routine UI actions call `show_toast()` / `push_toast()`, including `run_git_action()` (`workbench.rs:3320,3332`), `diff.rs:791,808,815` (even clicking Revert / File History with no file selected), `project_files.rs:1003,1015,1044,1062` (file save/errors), and `commit_log.rs:1458`. Every such click fires `crate::notifications::send_system_notification(...)`.

**Fix Plan:**
1. **Separate in-app feedback from OS alerts:**
   - Default `show_toast()` and `push_toast()` to **in-app `IntToast` balloon only** (`allow_system_notification = false`).
   - Add an explicit `show_system_notification_toast(...)` helper used **only** for long-running / background events where the user may have switched away (e.g., background `fetch`/`pull`/`push` completion or failure, AI agent task completion/error, or critical Git errors when the window is unfocused).
2. **Suppress noisy toasts on trivial interactions:**
   - Routine local actions (`stage`, `unstage`, `filter by path`, `copy`, `save file`) use subtle status bar updates or quiet in-app `IntToast` balloons (never OS notifications).
   - Disable toolbar buttons like Revert / File History in `diff.rs:781-822` when `selected_commit_file.is_none()` instead of firing info toasts on click.
3. **Update Settings default & copy:**
   - Keep `Settings -> System Notifications` opt-in (`default: false`, or clearly scoped to "Background operations & errors when unfocused") and update i18n strings cleanly.

---

### 2. Left Dock Scrollbars (Vertical & Horizontal) & Commit Panel Flush-Right `M` Badges

**Root Cause (Verified):**
- **Missing scrollbars & horizontal clipping:** Left panels (`changes.rs:840,1073,1207`, `branches.rs:458`, `project_files.rs:971`, `worktrees.rs:249`, `agents.rs:154,261`) use `.overflow_scrollbar()` (vertical-only) inside `div().flex_1().min_h_0()` wrappers that omit `.w_full().min_w_0().overflow_hidden()`.
- **Commit panel `M` badge pushed off-screen:**
  - In `crates/app/src/views/changes.rs:1081-1089`, the scroll container wrapper lacks `.w_full().min_w_0().overflow_hidden()`, allowing children to expand the flex container past the left dock's width.
  - In `crates/ui-shell/src/components/list_row.rs:201`, when `has_secondary` is true (flat view in `changes.rs:434-436`), the filename label is forced `.flex_shrink_0()`.
  - In `list_row.rs:282-292`, `hover_actions` (Diff + Rollback icon buttons) always occupy layout width even when invisible (`opacity(0.0)`), squeezing narrow Commit sidebars and pushing `.trailing()` (`M`/`A`/`D` status code) off the right edge.

**Fix Plan:**
1. **Constrain all left dock scroll containers:**
   - Wrap every left-dock scrollable area in `.w_full().min_w_0().flex_1().min_h_0().overflow_hidden()` so the vertical scrollbar is always pinned inside the visible right edge of the left dock.
   - Add dual-axis (`vertical + horizontal`) scrollbar support via `graft_ui_shell::components::scroll` (`ScrollableElement` / `IntScrollbar` for `ScrollbarAxis::Both` or paired X/Y scrollbars) for deep hierarchical trees (`Project` and `Branches`) where long paths/branch names legitimately exceed dock width.
2. **Pin Commit panel status badges (`M`/`A`/`D`/`U`/`C`) flush-right:**
   - In `IntListRow` (`crates/ui-shell/src/components/list_row.rs`):
     - Ensure the outer row has `.w_full().min_w_0().overflow_hidden()`.
     - Allow the filename label to shrink/truncate gracefully when space is tight (`.min_w_0().overflow_hidden().text_ellipsis()`) instead of hard-locking `.flex_shrink_0()` past container bounds, and let `.secondary(...)` shrink first before the filename truncates.
     - Render `hover_actions` as a hover-only overlay (or zero-width until hovered) aligned just left of `.trailing()`, so non-hovered rows give maximum space to filename + path and `.trailing()` (`M` badge) is **always pinned flush-right** at any sidebar width.

---

### 3. Left Branches Right-Click Context Menu (Display & Feature Completeness)

**Root Cause (Verified):**
- **Display & positioning bugs:**
  - `crates/ui-shell/src/components/context_menu.rs:294-295` applies `.top(p.s(self.top_px)).left(p.s(self.left_px))`, **double-scaling** mouse coordinates that `MouseDownEvent.position` already reports in logical window pixels.
  - `crates/app/src/workbench.rs:2908-2909` clamps menu coordinates to hardcoded constants (`left: 8..1180`, `top: 44..660`) and `overlays.rs:3131-3135` uses a hardcoded `min(180.0)` heuristic instead of actual `window.viewport_size()`, causing bottom/right clipping on shorter windows or near the bottom of the Branches list.
  - `IntContextMenu` lacks a `max_h` + vertical scrollbar fallback for tall menus on small viewports.
  - `ctx-branch-rename` (`overlays.rs:2782`) and `ctx-branch-delete` (`overlays.rs:2811`) omit icons, leaving inconsistent icon gutters.
- **Feature gaps (`overlays.rs:2721-2827`):**
  - Local branch menu only has Checkout, New Branch From, Merge, Rebase, Rename, Copy, Delete. Missing: **Update / Pull**, **Push**, **Compare with Current**, **Filter Log by Branch**, **New Tag Here**, **Add Worktree for Branch**.
  - Remote branch menu hides Delete completely and lacks **Checkout as Local Branch**, **Compare with Current**, **Filter Log by Branch**, and **Delete Remote Branch** (with confirmation).
  - Branch folder rows (`branches.rs:492-538`) have no right-click menu (Expand All / Collapse All / Filter Log by Folder Prefix).

**Fix Plan:**
1. **Fix `IntContextMenu` positioning & viewport clamping (`context_menu.rs`, `workbench.rs`, `overlays.rs`):**
   - Pass exact logical `Pixels` (`.top(px(clamped_top)).left(px(clamped_left))`, no `p.s(...)` double-scaling).
   - Compute estimated menu height/width from item/separator count and clamp against live `window.viewport_size()`, flipping upward when `top + menu_h > viewport_h - margin` and adding `max_h(viewport_h - margin)` with `.overflow_scrollbar()` if still taller than viewport.
2. **Complete `ContextMenuTarget::Branch` (Local & Remote) & Folder actions:**
   - **Local Branch:** Checkout (disabled if current), New Branch from `<branch>...`, Separator, Update / Pull (if upstream/current), Push..., Merge into Current, Rebase Current onto `<branch>`, Separator, Compare with Current, Filter Log by Branch, New Tag..., Add Worktree..., Separator, Rename... (`edit.svg`), Copy Branch Name (`copy.svg` / `file.svg`), Delete (`trash.svg`, danger, disabled if current).
   - **Remote Branch:** Checkout as Local Branch, New Branch from `<branch>...`, Separator, Merge into Current, Rebase Current onto `<branch>`, Separator, Compare with Current, Filter Log by Branch, Separator, Copy Branch Name, Delete Remote Branch... (`trash.svg`, danger, with `PendingConfirm::DeleteRemoteBranch`).
   - **Branch Folder:** Expand All, Collapse All.
   - Add missing i18n keys to all locales and verify via `scripts/check-i18n.py`.

---

### 4. Performance Optimization: Git Log Commit Click -> Right-Side Details & Diff

**Root Cause (Verified):**
- **4 sequential Git subprocesses before first UI paint (`workbench.rs:1588-1600`, `pool.rs:231-311`):**
  - `read_commit_details` runs `git show --no-patch` followed sequentially by `git diff-tree --root --no-commit-id --name-status -z`.
  - `select_commit` then awaits `read_commit_file_pair`, which runs `git show <oid>^:<path>` followed sequentially by `git show <oid>:<path>`.
  - On Windows, each `git.exe` spawn costs ~30–80ms; 4 sequential spawns delay the entire right pane by 150–400ms+ before anything updates.
- **Synchronous UI-thread Diff + Tree-sitter parsing (`workbench.rs:1617`, `2045-2086`):**
  - `recompute_diff()` executes `build_unified_hunks` + `build_diff_syntax_cache` (full Tree-sitter parse of old & new blobs) directly on the main GPUI thread.
- **Zero LRU caching:** Re-clicking any previously viewed commit or file repeats all Git spawns and Tree-sitter parses from scratch.

**Fix Plan:**
1. **Instant Phase-0 + Two-Phase Progressive Loading:**
   - On click (`select_commit`), immediately populate preliminary header metadata (OID, summary, author, timestamp, parents) from the in-memory `CommitNode` and display a lightweight loading state for the file list (`0ms` perceived latency).
   - **Phase 1 (1 Git process):** Merge `git show --no-patch` and `git diff-tree` into a **single** `git show --root --format=%H%x1f%P%x1f%an%x1f%ct%x1f%s%x1f%b%x1e --name-status -z <oid>` call; immediately render the changed-files list on UI thread as soon as Phase 1 returns.
   - **Phase 2 (concurrent blob fetch + background diff/highlight):** Fetch old & new blobs concurrently via `tokio::join!` (or a single `git cat-file --batch` invocation) AND compute `build_unified_hunks` + `build_diff_syntax_cache` **inside `run_bg(&bg_rt, ...)`** so the UI thread only swaps in precomputed `DiffContent` and `DiffSyntaxCache`.
2. **Bounded LRU Caches (strict `< 100 MB` RSS budget):**
   - `commit_details_cache`: bounded LRU (capacity 32 commits, cleared on repo switch / refresh).
   - `commit_diff_cache`: bounded LRU (capacity 16 `(oid, path, diff_options)` entries, byte-capped at e.g. 8 MB total) so navigating between recently inspected commits/files is instantaneous (`< 1ms`).
3. **Defer Blame:** Ensure `load_diff_blame_if_needed` only runs when the user explicitly toggles Blame on, and never blocks commit selection.

---

### 5. Performance Optimization: Left Project Files Tree

**Root Cause (Verified):**
- **No list virtualization (`project_files.rs:826-970`):** `render_project_panel` builds a `Vec` of every expanded folder/file row as GPUI `div()` elements on every render frame.
- **Synchronous FS & Tree-sitter work on UI thread (`workbench.rs:1897-1944`):**
  - `ensure_project_dir_loaded` and `refresh_project_tree` call `std::fs::read_dir` synchronously on the UI thread.
  - `open_project_file_tab` calls `load_readonly_file_tab` (file read + UTF-8 check + full Tree-sitter `highlight_text_lines`) synchronously on the UI thread.
- **Per-frame recomputation (`project_files.rs:663-675`):**
  - `build_git_status_tint_maps(status_entries, p)` allocates two `HashMap`s and splits every status path on every render frame.
  - `flatten_project_tree(...)` recursively clones every visible `String` on every render frame.

**Fix Plan:**
1. **Virtualize the Project tree with `uniform_list` + `IntScrollbar`:**
   - Replace eager `.children(rows.into_iter()...)` with `uniform_list("project-tree-list", total_rows, ...)` paired with `IntScrollbar` (matching `commit_log.rs` virtualization pattern), keeping render cost O(visible rows).
   - Maintain a persistent `UniformListScrollHandle` so expanding/collapsing folders and keyboard navigation (`up`/`down`) preserve and track scroll position smoothly.
2. **Memoize flattened rows & Git status tint maps:**
   - Cache `project_flat_rows: Arc<Vec<FlattenedProjectRow>>` and `project_git_tint_cache` on `GraftWindow`, rebuilding only when `project_dir_cache`, `project_expanded_dirs`, `speed_search`, `status_entries`, or `theme_mode` changes (generation/dirty flag).
3. **Move directory scanning & file loading off the UI thread:**
   - Run `scan_project_dir` (for folder expand & refresh) and `load_readonly_file_tab` (for opening files) on `bg_rt` with `repo_generation` guards; update cache & notify once ready.

---

### 6. File Viewer & Editor UX (Free Text Selection, Scroll Preservation, Consistent Toolbar)

**Root Cause (Verified):**
- **Single-line selection only (`project_files.rs:1429-1524`):** Read-only view renders per-line `div()`s with `StyledText::new(display_line)` and an `on_click` handler that only sets `selected_line = Some(line_no)`. Users cannot drag-select text, place a caret, or copy arbitrary substrings.
- **Scroll jumps to top on Edit (`project_files.rs:1022-1026`):** Read-only mode uses a separate `div().id("readonly-file-viewer-scroll")`, while Edit mode swaps in `gpui_kit::component::input::Editor` and calls `ed.set_value(text, window, cx)`, resetting the editor's scroll offset and cursor to `(0, 0)`.
- **Inconsistent button styling (`project_files.rs:1180-1367`):**
  - `Copy Line` (`L1180`) and `Wrap` (`L1231`) are hand-rolled `20px` `div()` buttons.
  - `Edit` (`IntButtonVariant::Secondary`), `Save` (`Primary`), `Done` (`Ghost`), `IntIconButton::compact()`, and a clickable `IntBadge::neutral("Read-only")` (duplicating `Edit`) mix heights, borders, and interaction styles in the same `28px` meta bar.
- **`AGENTS.md` §4 violation (`project_files.rs:6`):** Directly imports `gpui_kit::component::input::Editor` instead of using a `graft_ui_shell::components` wrapper.

**Fix Plan:**
1. **Introduce `IntCodeEditor` in `graft_ui_shell::components`:**
   - Wrap `gpui_kit::component::input::Editor` inside `crates/ui-shell/src/components/input.rs` (or `code_editor.rs`) and export `IntCodeEditor` from `graft_ui_shell::components`. Migrate both `project_files.rs` and `merge.rs` to use `IntCodeEditor`.
2. **Unified `IntCodeEditor` for Read-Only & Edit Modes (Free Selection + Zero Scroll Jump):**
   - Inspect `gpui_kit`'s `Editor` API for read-only / non-editable mode (e.g., `disabled` / `read_only` / intercepting text mutations while allowing caret movement, drag selection, `Ctrl+A`, `Ctrl+C`, and scrolling).
   - Use the **same** `IntCodeEditor` entity for both viewing and editing a text file:
     - **Viewing (Read-Only):** Full free cursor placement, multi-line drag selection, double-click word selection, `Ctrl+C` copy, syntax highlighting, line numbers, soft-wrap, and in-file find highlight — without modifying the buffer.
     - **Entering/Exiting Edit Mode:** Toggle the editor's read-only flag in-place **without calling `set_value()`** (unless discarding dirty edits, in which case capture and restore the current scroll offset & cursor position). Scroll position stays locked to the exact line the user was reading!
     - **Tab switching:** Store per-tab scroll/cursor state in `CenterFileTab` so switching between open files restores each file's exact position.
3. **Unify Meta-Bar Toolbar Styling (`project_files.rs:1131-1368`):**
   - Replace hand-rolled `Wrap` and `Copy Line` `div()` buttons with `graft_ui_shell::components` (`IntIconButton::compact()` or `IntButton::compact()`).
   - Remove the redundant clickable `Read-only` badge wrapper; show a crisp non-interactive `IntBadge` status pill (`Read-only` / `Editing` / `Modified`) separated from action buttons.
   - Standardize `Edit`, `Save`, and `Done` / `Discard` using `IntButton::compact()` with uniform `22px` height (matching `IntIconButton::compact()`), IntelliJ Islands subtle borders/tokens, and clear visual hierarchy (`Edit` = `Ghost` or `Secondary` with `edit.svg` icon; in edit mode `Save` = `Primary` when dirty, `Done`/`Discard` = `Ghost`).

---

### 7. Global `ui-shell` Component & `AGENTS.md` Compliance Audit

**Known Violations Already Identified:**
| File & Line | Violation | Remediation |
|---|---|---|
| `crates/app/src/views/project_files.rs:6` | Direct `use gpui_kit::component::input::Editor;` | Migrate to `graft_ui_shell::components::IntCodeEditor` |
| `crates/app/src/views/merge.rs:6` | Direct `use gpui_kit::component::input::Editor;` | Migrate to `graft_ui_shell::components::IntCodeEditor` |
| `crates/app/src/views/diff.rs:2434, 2493` | Raw `.overflow_x_scroll()` | Replace with `ScrollableElement` (`.overflow_x_scrollbar()`) |
| `crates/app/src/views/project_files.rs:1180, 1231` | Hand-rolled `div()` buttons (`Copy Line`, `Wrap`) | Replace with `IntButton` / `IntIconButton` |
| `crates/ui-shell/src/components/context_menu.rs:294-295` | Double-scaled `.top(p.s(self.top_px))` | Use logical `px(self.top_px)` + viewport clamping |

**Full Audit Checklist (Phase D):**
- Zero `gpui_kit::component::{input, scroll}` imports in `crates/app/src/views/`.
- Zero raw `.overflow_scroll()`, `.overflow_x_scroll()`, `.overflow_y_scroll()` calls in `crates/app/src/`.
- Zero `.text_size(px(...))` or `icon_svg_sized(...)` in `crates/app/src/views/`.
- Zero hardcoded production hex colors (`0x...`) outside `crates/theme-intui/`.
- Every interactive button, dropdown, popover, context menu, modal, checkbox, and badge uses `graft_ui_shell::components`.
- All new user-facing strings exist across all locale files and pass `python scripts/check-i18n.py`.

---

## Phased Execution Plan

### Phase A: Notifications, Left Dock Scrollbars & Commit Layout, Branches Context Menu
- **Files:** `crates/app/src/config.rs`, `crates/app/src/workbench.rs`, `crates/app/src/views/diff.rs`, `crates/app/src/views/changes.rs`, `crates/app/src/views/branches.rs`, `crates/app/src/views/overlays.rs`, `crates/ui-shell/src/components/list_row.rs`, `crates/ui-shell/src/components/context_menu.rs`, `crates/ui-shell/src/components/scroll.rs`, `crates/i18n/locales/*.json`.
- **Deliverables:**
  1. Remove unnecessary OS notifications; gate OS alerts strictly to unfocused/background completions & critical errors.
  2. Constrain left-dock scroll wrappers, add dual-axis scrollbars for tree panels, and fix `IntListRow` so `M`/`A`/`D` status badges stay flush-right in Commit panel.
  3. Fix `IntContextMenu` double-scaling + dynamic viewport clamping + complete Local/Remote/Folder Branches context menu actions.
- **Verification:** Unit tests for context menu clamping & `IntListRow` layout, `check-i18n.py`, dual Clippy, `--verify-ui`.

### Phase B: Git Log Commit Click & Project Files Tree Performance
- **Files:** `crates/git-core/src/pool.rs`, `crates/app/src/workbench.rs`, `crates/app/src/views/project_files.rs`, `crates/app/src/views/diff.rs`.
- **Deliverables:**
  1. Single-subprocess `read_commit_details`, concurrent `read_commit_file_pair`, two-phase progressive UI update, background diff + Tree-sitter computation, and bounded LRU caches (`CommitDetails` + `DiffContent`).
  2. Virtualized `uniform_list` + `IntScrollbar` for Project Files tree, memoized flat rows & Git status tint maps, and async background directory scanning / file loading.
- **Verification:** Unit tests for combined `git show` parser, LRU cache eviction bounds, and Project tree memoization; verify RSS `< 100 MB` and instant commit switching.

### Phase C: File Viewer & Editor UX Overhaul
- **Files:** `crates/ui-shell/src/components/input.rs` (or `code_editor.rs`), `crates/ui-shell/src/components/mod.rs`, `crates/app/src/views/project_files.rs`, `crates/app/src/views/merge.rs`, `crates/app/src/workbench.rs`.
- **Deliverables:**
  1. `IntCodeEditor` component in `graft_ui_shell::components` supporting read-only free selection + in-place edit toggle.
  2. Preserve exact scroll & cursor position when toggling `Edit` / `Done` and when switching file tabs.
  3. Unify file viewer meta-bar buttons (`Edit`, `Save`, `Done`, `Wrap`, `Find`, `Reload`) using `graft_ui_shell::components` with consistent height and styling.
- **Verification:** Unit tests for read-only selection/edit state transitions & scroll preservation; visual inspection via `--verify-ui`.

### Phase D: Global `ui-shell` & `AGENTS.md` Audit + Full Verification + Release Build
- **Files:** `crates/app/src/views/diff.rs` (fix `.overflow_x_scroll()`) and any remaining audit findings across `crates/app/src/views/`.
- **Verification Gate (Mandatory per `AGENTS.md` §5):**
  1. `cargo fmt --all -- --check`
  2. `python scripts/check-i18n.py`
  3. `cargo clippy --workspace --all-targets -- -D warnings` (non-GUI gate)
  4. `cargo clippy --workspace --all-targets --all-features -- -D warnings` (GUI gate)
  5. `cargo test --workspace --all-features`
  6. `cargo run -p graft-app --features gui -- --verify-ui`
  7. Rebuild release binary `dist\graft.exe` and run `dist\graft.exe --smoke-test`.
