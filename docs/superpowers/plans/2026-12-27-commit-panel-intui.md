# IntelliJ IDEA Commit Panel Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Redesign Graft's left-dock Commit tool window to 1:1 visual and workflow parity with IntelliJ IDEA Islands (Option A clean header + `⋮`, divider-free action toolbar with `👁▾` View Options, tri-state selectable groups with file-type icons and horizontal scrolling, draggable composer splitter, and `⚙` Commit Options popover).

**Architecture:** Extend `crates/git-core` with opt-in ignored-file status, `--author`, staged TODO scanning, and staged-aware rollback; add `flex_fill` / non-truncating row primitives to `crates/ui-shell` plus curated `16×16` Int UI icons; wire workspace state, Settings mirroring, and post-commit Push modal flow in `crates/app/src/{config,workbench,views/overlays}.rs`; rebuild `crates/app/src/views/changes.rs` and verify every interactive surface via real pointer-driven L3 tests in `ui_verify.rs`.

**Tech Stack:** Rust, GPUI (`gpui_kit`), `graft-git-core`, `graft-ui-shell`, `graft-theme-intui`, `graft-i18n` (`locales/en.yml`, `locales/zh-CN.yml`).

**Spec:** `docs/superpowers/specs/2026-12-27-commit-panel-intui-design.md`

## Global Constraints

- Target platforms: **Windows 11 and macOS**; all code, comments, commit messages, and docs in **English**.
- All UI controls in `crates/app/src/views/` MUST come from `graft_ui_shell::components`; never import `gpui_kit::component::{input, scroll}` directly, never call `icon_svg_sized(...)` directly, never use `.text_size(px(...))`, never use raw `.overflow_*scroll()`, never use `.hidden().group_hover(...)`.
- Scale all UI chrome with `p.s(...)` / `p.font(...)` / `p.icon(...)` and code/commit editor surfaces with `p.code_s(...)` / `p.code_font(...)` / `p.mono_font`; reserve raw `px(1.0)` strictly for `1px` hairlines.
- All `git` subprocesses MUST go through `graft_git_core::cli::run_git` (`LC_ALL=C` + Windows `-c core.longpaths=true`).
- Idle CPU `< 0.5%` (event-driven only; zero polling loops), RSS `< 100 MB`, bounded Git worker concurrency (`<= 4`), and **never** pass `--ignored` to `git status` when `changes_show_ignored == false`.
- Every user-visible string MUST exist symmetrically in both `locales/en.yml` and `locales/zh-CN.yml` (`python scripts/check-i18n.py` clean).
- Every popover MUST call `.occlude()`, stop mouse/scroll propagation, and dismiss on outside click, `Esc`, or opening another transient popover (`close_transient_popovers`).
- Full verification gate before completion: `cargo fmt --all -- --check`, both non-GUI and `--all-features` `cargo clippy --workspace --all-targets -- -D warnings`, `python scripts/check-i18n.py`, `cargo test --workspace --all-features`, `cargo run -p graft-app --features gui -- --verify-ui`, and `--smoke-test`.

## Review Focus

1. **Ignored files polluting dirty counts or staging:** When `Show → Ignored Files` is enabled, `ChangeKind::Ignored` entries must NEVER count toward `status.dirty_files`, `Changes` total, `Stage All`, or `Rollback` on `Changes`. (Pinned in Task 1 & Task 3 tests.)
2. **Rollback on unborn `HEAD` or newly staged (`A `) files:** Running `Rollback` on a repo before its first commit (or on newly `git add`ed files not in `HEAD`) must unstage `A ` files via `git restore --staged` without failing on missing `HEAD` and without deleting new files from disk. (Pinned in Task 1 tests.)
3. **Path traversal / symlink safety when deleting untracked files:** Deleting confirmed untracked files in `rollback_entries` must reject any path escaping the repository root (e.g., `..` components). (Pinned in Task 1 tests.)
4. **Composer splitter clamping on short windows:** Dragging `commit_composer_height_px` to `380px` and then shrinking the window must dynamically clamp the rendered composer height (`<= 55%` of panel height) so the Changes tree never collapses below `100px` or panics on negative layout. (Pinned in Task 5 tests.)
5. **Pre-commit TODO scanner on binary or huge staged diffs:** `scan_staged_todos` must ignore removed (`-`) lines, diff headers (`+++`), and binary diff hunks, and cap scanned output at `1 MiB` / `20` matches so large commits never stall the UI. (Pinned in Task 1 tests.)

---

### Task 1: `crates/git-core` — Ignored Status, Author Override, TODO Scanner, and Staged-Aware Rollback

**Files:**
- Modify: `crates/git-core/src/pool.rs`
- Modify: `crates/git-core/src/ops.rs`

**Interfaces:**
- Consumes: `crate::cli::run_git`, `crate::pool::{ChangeKind, FileStatusEntry, GitReadPool}`
- Produces:
  - `ChangeKind::Ignored` in `crates/git-core/src/pool.rs`
  - `GitReadPool::read_status_with_options(&self, repo: &Path, include_ignored: bool) -> Result<Vec<FileStatusEntry>>`
  - `CommitOptions` (`#[derive(Debug, Clone, Default, PartialEq, Eq)]`, adding `pub author: Option<String>`) in `crates/git-core/src/ops.rs`
  - `TodoMatch { pub path: String, pub line: usize, pub snippet: String }` and `scan_staged_todos(repo: &Path) -> Result<Vec<TodoMatch>>`
  - `RollbackKind { TrackedToHead, UnstageAdded, DeleteUntracked }`, `RollbackTarget { pub path: String, pub kind: RollbackKind }`, `RollbackSummary { pub reverted: usize, pub unstaged: usize, pub deleted: usize }`, and `rollback_entries(repo: &Path, targets: &[RollbackTarget]) -> Result<RollbackSummary>`

- [ ] **Step 1: Write failing unit tests in `crates/git-core/src/pool.rs` and `crates/git-core/src/ops.rs`**

Add tests pinning:
1. `parses_ignored_entries_in_status_porcelain_z`: input `"!! target/\0 M src/a.rs\0?? new.txt\0"` produces `ChangeKind::Ignored` for `"target/"` with `staged: None`, without altering tracked/untracked entries.
2. `read_status_with_options_only_returns_ignored_when_requested`: in a temp Git repo with `.gitignore` ignoring `ignored.log`, `read_status_with_options(dir, false)` excludes `ignored.log` and `read_status_with_options(dir, true)` includes it as `ChangeKind::Ignored`.
3. `commit_with_options_applies_custom_author`: committing with `CommitOptions { author: Some("Jane Doe <jane@example.com>".into()), ..Default::default() }` records `Jane Doe` as `git log -1 --pretty=%an <%ae>`.
4. `scan_staged_todos_detects_added_lines_only_and_ignores_removed`: staging a file that removes `// TODO old` and adds `// TODO new` + `// fixme later` returns exactly 2 `TodoMatch` entries with accurate 1-based line numbers and ignores the removed line and `+++ b/...` header.
5. `rollback_entries_handles_tracked_staged_added_and_untracked_safely`:
   - Reverts staged+unstaged `MM` and staged-only `M ` tracked files back to `HEAD` (both index and worktree clean).
   - Unstages newly added `A ` file back to untracked while preserving its content on disk.
   - Deletes explicitly confirmed `DeleteUntracked` file from disk, and returns an error if a `DeleteUntracked` target contains `..` escaping `repo`.
   - Works cleanly on a repo with unborn `HEAD` (initial commit) for `UnstageAdded`.

- [ ] **Step 2: Run targeted `git-core` tests to verify failure**

Run: `cargo test -p graft-git-core`
Expected: FAIL (missing `ChangeKind::Ignored`, `read_status_with_options`, `author`, `scan_staged_todos`, `rollback_entries`).

- [ ] **Step 3: Implement `ChangeKind::Ignored` and `read_status_with_options` in `crates/git-core/src/pool.rs`**

- Add `Ignored` variant to `ChangeKind`.
- Update `parse_status_porcelain_z` to map `x == '!' && y == '!'` to `(None, Some(ChangeKind::Ignored), None)`.
- Add `read_status_with_options(&self, repo: &Path, include_ignored: bool) -> Result<Vec<FileStatusEntry>>`: passes `["status", "--porcelain=v1", "-z", "-uall"]`, appending `"--ignored=traditional"` only when `include_ignored == true`. Delegate `read_status` to `read_status_with_options(repo, false)`.

- [ ] **Step 4: Implement `CommitOptions.author`, `scan_staged_todos`, and `rollback_entries` in `crates/git-core/src/ops.rs`**

- Update `CommitOptions` (`Clone` instead of `Copy`) with `pub author: Option<String>`, updating existing callers/tests in `git-core` if any relied on `Copy`. In `commit_with_options_detailed`, push `"--author"` + trimmed author when non-empty.
- Implement `scan_staged_todos(repo: &Path) -> Result<Vec<TodoMatch>>` using `git diff --cached -U0 --no-color`, tracking current file (`+++ b/<path>`) and target line number (`@@ ... +<start>`), scanning `+` lines (excluding `+++`), matching case-insensitive `TODO` or `FIXME`, capping parsed bytes at `1_048_576` and returned matches at `20`.
- Implement `rollback_entries(repo: &Path, targets: &[RollbackTarget]) -> Result<RollbackSummary>`:
  - Group `TrackedToHead` paths -> `git restore --source=HEAD --staged --worktree -- <paths>`.
  - Group `UnstageAdded` paths -> `git restore --staged -- <paths>`.
  - For each `DeleteUntracked` path -> reject `Component::ParentDir` / absolute paths, remove file or directory under `repo`.

- [ ] **Step 5: Run `cargo test -p graft-git-core` and commit**

Run: `cargo test -p graft-git-core`
Expected: PASS (all existing + 5 new tests).

```bash
git add crates/git-core/src/pool.rs crates/git-core/src/ops.rs
git commit -m "feat(git-core): add ignored status, commit author, TODO scan, and staged rollback"
```

---

### Task 2: `crates/ui-shell` & `assets/icons/ui` — `IntTextArea::flex_fill`, Non-Truncating `IntListRow`, and Curated Icons

**Files:**
- Modify: `crates/ui-shell/src/components/input.rs`
- Modify: `crates/ui-shell/src/components/list_row.rs`
- Create: `assets/icons/ui/eye.svg`
- Create: `assets/icons/ui/locate.svg`
- Create: `assets/icons/ui/files/code.svg`
- Create: `assets/icons/ui/files/class.svg`
- Create: `assets/icons/ui/files/markdown.svg`
- Create: `assets/icons/ui/files/config.svg`
- Create: `assets/icons/ui/files/shell.svg`
- Create: `assets/icons/ui/files/json.svg`
- Create: `assets/icons/ui/files/text.svg`
- Modify: `crates/app/src/assets.rs`

**Interfaces:**
- Consumes: `IntUiPalette`, `INT_UI_DESIGN.md` §6 (`16×16` `1px` stroke grid)
- Produces:
  - `IntTextArea::flex_fill(mut self) -> Self` (switches outer container from fixed `.h(p.s(height_px))` to `.flex_1().min_h(p.s(64.0))`)
  - `IntListRow::no_truncate_secondary(mut self) -> Self` (allows label + secondary path to expand horizontally inside an `.overflow_scrollbar()` viewport without clipping)
  - `IntListRow::label_weight(mut self, weight: FontWeight) -> Self` (supports bold `Changes` vs normal `Unversioned Files` group rows)
  - `IntListRow::tooltip(mut self, text: impl Into<SharedString>) -> Self` (row-level hover tooltip showing full path & Git status)
  - Bundled SVG asset paths: `"icons/ui/eye.svg"`, `"icons/ui/locate.svg"`, `"icons/ui/files/{code,class,markdown,config,shell,json,text}.svg"`

- [ ] **Step 1: Write failing unit tests in `crates/ui-shell/src/components/{input.rs,list_row.rs}` and `crates/app/src/assets.rs`**

Add unit tests pinning:
- `text_area_flex_fill_toggles_height_mode` (`IntTextArea::new("ta", &p).flex_fill()` sets flex-fill mode cleanly).
- `list_row_builder_accepts_no_truncate_weight_and_tooltip`.
- `bundled_commit_panel_icons_load_as_valid_svg` in `crates/app/src/assets.rs`: loads all 9 new SVG paths via `GraftAssets` and asserts non-empty UTF-8 containing `<svg` and `viewBox="0 0 16 16"`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p graft-ui-shell --all-features; cargo test -p graft-app --all-features bundled_commit_panel_icons_load_as_valid_svg`
Expected: FAIL.

- [ ] **Step 3: Implement `IntTextArea::flex_fill` and `IntListRow` extensions**

- In `crates/ui-shell/src/components/input.rs`: add `flex_fill: bool` (default `false`) + `.flex_fill()` builder; when `self.flex_fill` is true, apply `.flex_1().min_h(p.s(64.0))` instead of `.h(p.s(self.height_px))`.
- In `crates/ui-shell/src/components/list_row.rs`: add `no_truncate_secondary: bool`, `label_weight: Option<FontWeight>`, `tooltip: Option<SharedString>` with builder methods. When `no_truncate_secondary` is true, omit `.overflow_hidden()` on outer row/content and omit `.text_ellipsis()` on label/secondary while keeping `.whitespace_nowrap()` and `.min_w_full()` so horizontal scrollbars trigger accurately.

- [ ] **Step 4: Create the 9 `16×16` Int UI SVGs and register them in `crates/app/src/assets.rs`**

Create clean `16×16` `1px`-stroke SVGs (`stroke="currentColor"`, `stroke-linecap="round"`, `stroke-linejoin="round"`) for `eye.svg`, `locate.svg`, and `files/{code,class,markdown,config,shell,json,text}.svg`, and append all 9 entries to `ICON_ENTRIES` in `crates/app/src/assets.rs`.

- [ ] **Step 5: Run tests and commit**

Run: `cargo test -p graft-ui-shell --all-features; cargo test -p graft-app --all-features bundled_commit_panel_icons_load_as_valid_svg`
Expected: PASS.

```bash
git add crates/ui-shell/src/components/input.rs crates/ui-shell/src/components/list_row.rs assets/icons/ui/eye.svg assets/icons/ui/locate.svg assets/icons/ui/files crates/app/src/assets.rs
git commit -m "feat(ui-shell): add IntTextArea flex_fill, horizontal IntListRow, and Commit panel icons"
```

---

### Task 3: Config, Localization, Workbench State & Commit Flow (`config.rs`, `workbench.rs`, `overlays.rs`, `locales/*.yml`)

**Files:**
- Modify: `crates/app/src/config.rs`
- Modify: `crates/app/src/workbench.rs`
- Modify: `crates/app/src/views/overlays.rs`
- Modify: `locales/en.yml`
- Modify: `locales/zh-CN.yml`

**Interfaces:**
- Consumes: Task 1 (`ChangeKind::Ignored`, `read_status_with_options`, `CommitOptions.author`, `scan_staged_todos`, `RollbackTarget`, `rollback_entries`)
- Produces:
  - `AppState`: `commit_composer_height_px: u32` (default `180`, clamped `116..=380`), `changes_show_ignored: bool` (default `false`)
  - `AppSettings`: `commit_check_todo: bool` (default `false`), `commit_check_line_length: bool` (default `false`)
  - `ChangesGroupKind { Changes, Unversioned, Ignored }` and `ChangesSelection { Group(ChangesGroupKind), Dir { group: ChangesGroupKind, key: String }, File(String) }` in `crates/app/src/workbench.rs`
  - `PendingConfirm::DiscardFiles { targets: Vec<ops::RollbackTarget> }` and `PendingConfirm::CommitCheckWarnings { open_push_after: bool, warnings: Vec<String> }`
  - `GraftWindow` transient fields: `changes_selected_node`, `ignored_group_expanded`, `commit_more_menu_open`, `changes_view_options_open`, `commit_amend_target_open`, `commit_msg_actions_open`, `commit_options_open`, `commit_author_input: Entity<InputState>`, `commit_composer_drag_start: Option<(f32, u32)>`
  - `GraftWindow::toggle_changes_show_ignored(&mut self, cx)`
  - `GraftWindow::action_rollback_targets(&mut self, targets: Vec<ops::RollbackTarget>, cx)`
  - `GraftWindow::action_commit_with_checks(&mut self, open_push_after: bool, window: &mut Window, cx: &mut Context<Self>)`
  - `GraftWindow::select_opened_file_in_changes(&mut self, cx) -> bool`
  - Mirrored Commit controls inside `SettingsCategory::Git` in `crates/app/src/views/overlays.rs`

- [ ] **Step 1: Write failing unit tests in `crates/app/src/config.rs` and `crates/app/src/workbench.rs`**

Add tests pinning:
- `legacy_app_state_and_settings_deserialize_new_commit_defaults`: deserializing older JSON missing `commit_composer_height_px`, `changes_show_ignored`, `commit_check_todo`, and `commit_check_line_length` yields `180`, `false`, `false`, `false`.
- `dirty_file_count_excludes_ignored_entries`: a pure helper `count_dirty_status_entries(&[FileStatusEntry]) -> usize` counts tracked + untracked entries and strictly excludes `ChangeKind::Ignored`.
- `check_subject_line_length_flags_over_72_chars`: helper returns warning for 73-char first line and `None` for 72-char first line (including multi-line body).

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p graft-app --all-features legacy_app_state_and_settings_deserialize_new_commit_defaults`
Expected: FAIL.

- [ ] **Step 3: Add `AppState` / `AppSettings` fields in `crates/app/src/config.rs` and i18n keys in `locales/en.yml` + `locales/zh-CN.yml`**

- Add `COMMIT_COMPOSER_HEIGHT_DEFAULT_PX = 180`, `MIN = 116`, `MAX = 380`, `commit_composer_height_px`, `changes_show_ignored` on `AppState` and `commit_check_todo`, `commit_check_line_length` on `AppSettings`.
- Add all localization keys listed in Spec §5.9 symmetrically to `locales/en.yml` and `locales/zh-CN.yml`.

- [ ] **Step 4: Wire backend state, status loading, Rollback, pre-commit checks, Push modal handoff, and Settings mirror in `workbench.rs` & `overlays.rs`**

- Update both `read_status` calls in `workbench.rs` (lines ~2107 & ~2344) to `pool.read_status_with_options(&active_wt, include_ignored)` where `include_ignored = self.state.changes_show_ignored`.
- Update `sync_status_bar` to use `count_dirty_status_entries` so `ChangeKind::Ignored` never inflates `dirty_files`.
- Add `ChangesGroupKind`, `ChangesSelection`, all transient popover flags, `commit_author_input`, and `commit_composer_drag_start` to `GraftWindow`; reset them on repo switch and include all 5 popovers in `close_transient_popovers()`.
- Add `PendingConfirm::DiscardFiles` and `PendingConfirm::CommitCheckWarnings` handling in `workbench.rs` and `overlays.rs` (confirm modal copy summarizes reverted / unstaged / deleted counts clearly).
- Update `action_commit`: pass `author: Some(...)` from `self.commit_author_input` into `CommitOptions`; on commit success, clear `commit_author_input`, and when `open_push_after == true`, call `this.open_push_modal(cx)` on the UI thread instead of pushing directly to `"origin"` in the background worker!
- Implement `action_commit_with_checks`: runs subject-length check (`commit_check_line_length`) and async `scan_staged_todos` (`commit_check_todo`); if warnings exist, opens `PendingConfirm::CommitCheckWarnings`, else calls `action_commit`.
- Implement `select_opened_file_in_changes`: inspects `self.active_center_tab` (`CenterTab::File(path)` or `CenterTab::Diff(WorkingFile(path))`), checks whether `path` exists in `status_entries`, expands its parent group/dirs, sets `changes_selected_node = Some(ChangesSelection::File(path))` and `selected_file_path`.
- In `crates/app/src/views/overlays.rs` (`SettingsCategory::Git`): add `form_row` checkboxes for `GPG sign commit`, `Check TODO in changed lines`, and `Check commit message line length (72 chars)` bound through `SettingsDraft` (`Apply` / `Cancel` / `Reset`).

- [ ] **Step 5: Run unit tests + i18n check and commit**

Run: `python scripts/check-i18n.py; cargo test -p graft-app --all-features --lib`
Expected: i18n check passes with zero missing keys; all unit tests pass.

```bash
git add crates/app/src/config.rs crates/app/src/workbench.rs crates/app/src/views/overlays.rs locales/en.yml locales/zh-CN.yml
git commit -m "feat(app): wire Commit panel state, staged rollback, pre-commit checks, and Settings mirror"
```

---

### Task 4: Commit Panel Header (Option A), Action Toolbar, View Options (`👁▾`), and Changes Tree (`changes.rs`)

**Files:**
- Modify: `crates/app/src/views/changes.rs`
- Modify: `crates/app/src/workbench.rs` (add `Ctrl+Alt+P` / `Cmd+Alt+P` shortcut when Commit pane is active)

**Interfaces:**
- Consumes: Task 2 (`IntListRow::no_truncate_secondary`, `label_weight`, `tooltip`, new SVG icons), Task 3 (`ChangesGroupKind`, `ChangesSelection`, `changes_show_ignored`, `toggle_changes_show_ignored`, `select_opened_file_in_changes`, `PendingConfirm::DiscardFiles`)
- Produces:
  - `file_type_icon_path(file_name: &str) -> &'static str`
  - `format_file_count(count: usize) -> String`
  - `resolve_rollback_targets(sel: Option<&ChangesSelection>, entries: &[FileStatusEntry]) -> Vec<ops::RollbackTarget>`
  - Redesigned top half of `GraftWindow::render_changes_panel` (Header + `⋮` menu, 8-button divider-free Action Toolbar + `👁▾` View Options popover, selectable tri-state Changes / Unversioned / Ignored tree with file-type icons and horizontal scrolling)

- [ ] **Step 1: Write failing unit tests in `crates/app/src/views/changes.rs`**

Add tests pinning:
- `maps_common_extensions_to_intui_file_type_icons`: verifies `.md` -> `markdown.svg`, `.properties` / `.toml` -> `config.svg`, `.java` -> `class.svg`, `.rs` -> `code.svg`, `.bat` / `.sh` -> `shell.svg`, `.json` -> `json.svg`, `.cron-lock` -> `text.svg`, unknown -> `file.svg`.
- `resolve_rollback_targets_classifies_tracked_added_untracked_and_excludes_ignored`: verifies `Group(Changes)` maps `M `/`MM` to `TrackedToHead`, `A ` to `UnstageAdded`, excludes `Untracked` & `Ignored` & `Conflicted`; `Group(Unversioned)` maps `Untracked` to `DeleteUntracked`; `Group(Ignored)` returns empty.
- `format_file_count_uses_singular_and_plural_without_parentheses`: verifies `"1 file"`, `"3 files"` (EN) and `"3 个文件"` (ZH-CN).

- [ ] **Step 2: Run `changes` tests to verify failure**

Run: `cargo test -p graft-app --all-features views::changes::tests`
Expected: FAIL.

- [ ] **Step 3: Implement helpers and Option A Header + `⋮` More Options menu in `crates/app/src/views/changes.rs`**

- Implement `file_type_icon_path`, `format_file_count`, and `resolve_rollback_targets`.
- Render `IntPanelHeader`:
  - When `commit_panel_tab == 0 && shelves.is_empty()`: single-title `Commit` (no pill tabs).
  - When `!shelves.is_empty() || commit_panel_tab != 0`: lightweight tabs (`Commit`, plus `Shelf` if non-empty or active, plus `Stash` if active).
  - Trailing action: `IntIconButton("btn-commit-more", "icons/ui/more-vertical.svg")` with anchored popover switching `Commit` / `Shelf` / `Stash` + `Shelve Changes...` / `Stash Changes`, followed by standard Hide (`minus.svg`).

- [ ] **Step 4: Implement divider-free 8-button Action Toolbar, `👁▾` View Options popover, and redesigned Changes Tree**

- Remove `.border_b_1()` from the action toolbar and render the 8 exact buttons from Spec §5.3:
  `Refresh`, `Rollback...`, `Show Diff`, `Shelve`, `View Options (eye.svg + has_dropdown)` | `Select Opened File (locate.svg)`, `Expand All`, `Collapse All`.
- Render `👁▾` View Options popover (`Group By → Directory (Ctrl+Alt+P / ⌥⌘P)`, divider, `Show → Ignored Files`).
- Wire `Ctrl+Alt+P` (`Cmd+Alt+P` on macOS) keybinding in `workbench.rs` when `ActivePane::LeftDock(ToolPanel::Commit)` is active.
- Rebuild group headers (`Changes`, `Unversioned Files`, optional `Ignored Files`) using `IntListRow` so they support `Selected-Active` / `Selected-Inactive`, chevron-click expand/collapse vs row-click select, tri-state checkbox on both `Changes` and `Unversioned Files`, and muted `N files` without parentheses.
- Rebuild file rows with `file_type_icon_path`, Git-colored filename, muted parent dir (no trailing `M`/`?` badge), hover tooltip with full path + status, `.no_truncate_secondary()`, and `.overflow_scrollbar()` on `#changes-list-scroll`.

- [ ] **Step 5: Run tests and commit**

Run: `cargo test -p graft-app --all-features views::changes::tests`
Expected: PASS.

```bash
git add crates/app/src/views/changes.rs crates/app/src/workbench.rs
git commit -m "feat(commit-panel): redesign header, action toolbar, View Options, and changes tree to IDEA parity"
```

---

### Task 5: Resizable Commit Composer, `last commit ⌄`, Message Actions, and `⚙` Commit Options Popover

**Files:**
- Modify: `crates/app/src/views/changes.rs`
- Modify: `crates/app/src/views/overlays.rs`
- Modify: `crates/app/src/workbench.rs` (mouse-move / mouse-up handlers for composer splitter drag + top-level render hook for `⚙` Commit Options popover)

**Interfaces:**
- Consumes: Task 2 (`IntTextArea::flex_fill`), Task 3 (`commit_composer_height_px`, `commit_options_open`, `commit_author_input`, `action_commit_with_checks`, `open_settings_at(SettingsCategory::Git)`)
- Produces:
  - `clamp_commit_composer_height(stored_px: u32, available_panel_height_px: Option<f32>) -> f32`
  - Draggable horizontal splitter between Changes Tree and Commit Composer
  - Clean composer header (`Amend`, `last commit ⌄`, `🕒`, message actions `⌄`), flex-fill monospace `IntTextArea`, focus-aware `Commit` button, plain `Commit and Push...` button, and clamped top-level `⚙` Commit Options popover (`Git` + `Commit Checks` + `Open in Settings...`)

- [ ] **Step 1: Write failing unit tests in `crates/app/src/views/changes.rs`**

Add test pinning:
- `clamp_commit_composer_height_preserves_tree_budget_on_short_windows`: verifies `clamp_commit_composer_height(380, Some(300.0))` clamps to `<= 165.0` (preserving `>= 100px` for tree), `clamp_commit_composer_height(50, None)` clamps up to `116.0`, and `clamp_commit_composer_height(180, Some(700.0))` returns `180.0`.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p graft-app --all-features clamp_commit_composer_height`
Expected: FAIL.

- [ ] **Step 3: Implement resizable splitter & redesigned Commit Message Composer in `changes.rs` and `workbench.rs`**

- Add `clamp_commit_composer_height` and wire a `6px` hit-target horizontal splitter (`id("commit-composer-splitter")`, `cursor_row_resize()`, `1px` `island_border` resting, `2px` `accent` hover/drag) updating `self.state.commit_composer_height_px` on drag and persisting `AppState` on mouse-up.
- Replace composer header bar with clean left cluster:
  - `IntCheckbox("chk-commit-amend", ...)`
  - `last commit ⌄` interactive link + anchored popover listing last 10 commits (row 0 = `HEAD` toggles Amend & loads full message; older rows populate message)
  - `IntIconButton("btn-commit-history", "icons/ui/history.svg").compact()` (without `.has_dropdown()`)
  - `IntIconButton("btn-commit-msg-actions", "icons/ui/edit.svg").compact().has_dropdown()` + anchored popover (`Insert Commit Template`, `Load Last Commit Message`, `Clear Commit Message`)
- Replace fixed `84px` `IntTextArea` with `.flex_fill().monospace(true).column_guide(72)`.
- Remove the inline 4-checkbox row (`Sign-off`, `GPG sign`, `No verify`, `Template`) and `"N staged · X/72"` counter.
- Replace footer bar with focus-aware `Commit` (`Primary` when `pane_active`, `Secondary` when unfocused), plain `IntButton` `Commit and Push...` (`Secondary`, calling `action_commit_with_checks(true, ...)`), and `IntIconButton("btn-commit-options", "icons/ui/settings.svg").toolbar()` toggling `self.commit_options_open`.

- [ ] **Step 4: Render top-level clamped `⚙` Commit Options popover in `crates/app/src/views/overlays.rs`**

- Render `#commit-options-popover` in the top-level overlay layer when `self.commit_options_open` is true, anchored just right of the left Commit dock and clamped to window bounds (`w: 320px`, `max_h: 460px`, `OVERLAY_RADIUS_PX = 8`, `popover_surface`, `popup_border`, `.occlude()`, stopping mouse/scroll propagation).
- Use a reusable titled section header helper (`12px` `text_secondary` + `flex_1` `1px` `hairline_border`) matching the user's IDEA reference screenshot:
  - **Git**: `Author:` (`IntTextField` bound to `self.commit_author_input`, clearable), `Sign-off commit`, `GPG sign commit`, `Run Git hooks` (inverted `commit_no_verify`).
  - **Commit Checks**: `Check TODO in changed lines`, `Check commit message line length (72 chars)`.
  - **Footer**: `1px` top hairline + `IntLink` `Open in Settings...` calling `this.commit_options_open = false; this.open_settings_at(SettingsCategory::Git, cx)`.

- [ ] **Step 5: Run tests and commit**

Run: `cargo test -p graft-app --all-features --lib`
Expected: PASS.

```bash
git add crates/app/src/views/changes.rs crates/app/src/views/overlays.rs crates/app/src/workbench.rs
git commit -m "feat(commit-panel): add resizable composer, last-commit menu, and Commit Options popover"
```

---

### Task 6: Pointer-Driven L3 Verification (`ui_verify.rs`) & Full Quality Gate

**Files:**
- Modify: `crates/app/src/ui_verify.rs`

**Interfaces:**
- Consumes: All UI controls & popovers added in Tasks 3–5
- Produces: Real pointer-driven L3 verification coverage across every new Commit panel surface and a clean pass on every `AGENTS.md` check.

- [ ] **Step 1: Update & extend `crates/app/src/ui_verify.rs` for the redesigned Commit panel**

- Update any stale assertions referencing removed inline commit controls or split-button menu.
- Add real pointer sweeps (`MouseMove`, `MouseDown`, `MouseUp`, `ScrollWheel` + frame settles) covering:
  1. `⋮` More Options menu -> switch to `Shelf` -> switch to `Stash` -> return to `Commit`.
  2. `👁▾` View Options popover -> toggle `Directory` grouping -> toggle `Ignored Files` -> verify ignored group renders cleanly -> toggle off.
  3. Selecting `Changes` and `Unversioned Files` group rows (`Selected-Active` vs `Selected-Inactive`), clicking `Unversioned Files` checkbox, and clicking `Rollback` to open & dismiss the confirmation modal.
  4. Dragging `#commit-composer-splitter` and verifying `commit_composer_height_px` updates cleanly.
  5. Opening `last commit ⌄`, `🕒` History, message actions `⌄`, and `⚙` Commit Options popover (typing in `Author:`, toggling options, clicking `Open in Settings...` and confirming `SettingsCategory::Git` opens with mirrored commit options).
  6. Horizontal + vertical scroll wheel sweeps over `#changes-list-scroll` and full hover sweep verifying zero GPUI `prepaint` panics.

- [ ] **Step 2: Run the full `AGENTS.md` verification gate**

Run in sequence:
1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo clippy --workspace --all-targets --all-features -- -D warnings`
4. `python scripts/check-i18n.py`
5. `cargo test --workspace --all-features`
6. `cargo run -p graft-app --features gui -- --verify-ui`
7. `cargo run -p graft-app --features gui -- --smoke-test`

Expected: Every command exits `0` with zero warnings or failures.

- [ ] **Step 3: Self code-review cleanup pass, re-verify, and commit**

Review `git diff` against `INT_UI_DESIGN.md` and `AGENTS.md` (zero hardcoded `px(...)`, zero raw scrollbars, zero dead code, clean resource profile), re-run checks if any cleanup was made, and commit.

```bash
git add crates/app/src/ui_verify.rs
git commit -m "test(ui-verify): add pointer-driven L3 coverage for IDEA Commit panel redesign"
```
