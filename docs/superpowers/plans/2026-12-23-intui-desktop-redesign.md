# Graft JetBrains Int UI Desktop Interface & Component System Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild Graft's desktop UI on `gpui-kit 1.1.0` into a faithful, modular JetBrains IntelliJ New UI (Int UI / Rebased) client with complete Dark/Light themes, bundled `Inter` + `JetBrains Mono` fonts, a 7-state reusable desktop component kit, merged `TitleBar` + tri-stripe resizable dock chrome, virtualized Commit Log + Canvas DAG, Tree-sitter + word-diff dual Diff, editable 3-column 3-Way Merge with Canvas Gutter Bezier ribbons, event-driven zero-polling runtime, and L1–L4 verification.

**Architecture:** 80/20 dual-layer architecture on `gpui-kit 1.1.0`: `gpui-component` (`Root`, `TitleBar`, `ThemeRegistry`, `h_resizable`/`v_resizable`, `Input`/`Textarea`/`Editor`, `tree-sitter 0.27` `SyntaxHighlighter`) supplies theming and desktop infrastructure, while a dedicated Int UI component module in `crates/ui-shell` (behind feature `gui`) and modular views under `crates/app/src/views/` implement pixel-exact 13px/4px/7-state desktop controls and IntelliJ/Rebased chrome.

**Tech Stack:** Rust 2024 workspace, `gpui-kit 1.1.0` (`gpui-pre`, `component`, selective `tree-sitter-*`, `test-support`, `driver`), `notify 9.0.1`, `rust-i18n 3`, `tokio 1`, `serde` / `serde_json`, SIL OFL-1.1 `Inter` & `JetBrains Mono` fonts.

**Spec:** `docs/superpowers/specs/2026-12-23-intui-desktop-redesign-design.md` (grounded in `docs/REBASED_GPUI_KIT_INTUI_TECH_SPEC.md` and `INT_UI_DESIGN.md`).

## Global Constraints

- All code, comments, commit messages, and docs MUST be in **English**; runtime UI hot-switches `en` and `zh-CN` (`python scripts/check-i18n.py` passes with zero missing keys).
- Target platforms: **Windows 11 and macOS**; Git subprocesses pinned to `LC_ALL=C` with `-c core.longpaths=true` on Windows.
- Typography & Licensing: Embed **Inter** + **JetBrains Mono** under **SIL OFL-1.1** (keep `Inter-OFL.txt` and `JetBrainsMono-OFL.txt` in `assets/fonts/` and attributions in `NOTICE`). **Never** bundle `JetBrains Sans`.
- Geometry (`INT_UI_DESIGN.md`): `13px` UI font, `12px` secondary/status bar, `38px` main toolbar, `38px` tool window stripe, `25px` status bar, `22–24px` dense list/tree row height, `28px` default (`24px` compact) button height, `4px` control radius, `6px` dialog/popover radius, `16×16` (`2px` radius) checkbox, `16×16` pixel-aligned SVG icons, `shadow: false` on docked panels, `#3574F0` focus/accent.
- Interactive states: Every interactive desktop control styles `Default`, `Hover`, `Pressed`, `Focused` (`#3574F0`), `Disabled`, `Selected-Active` (`#2E436E`/`#D4E2FF`), and `Selected-Inactive` (`#43454A`/`#DFE1E5`).
- Resource budget: Idle CPU `< 0.5%` (zero unconditional polling loops), RSS `< 100 MB`, Git read workers `<= 4`, `< 1 MB` log buffer per agent, immediate drop of unused Diff/Tree-sitter state on switch, zero `.graft/` or `.idea/` files in user repos.
- Commit hygiene: Normal incremental commits (`feat:`, `fix:`, `refactor:`); **never** rewrite history (`--amend`, rebase, force-push).

## Review Focus

1. **Unfocused pane selection (`Selected-Inactive`)**: Selecting a commit and then focusing a left tool window must render the commit row in `#43454A` (Dark) / `#DFE1E5` (Light) instead of `#2E436E` / `#D4E2FF` — pinned in Task 3 & Task 7.
2. **Partially staged (`MM`) file diff & hunk-stage drift**: Staging one hunk leaves a file `MM`; opening it must diff `Index (:0:) ↔ Working Tree` (not `HEAD ↔ Working`) so a second `Stage Hunk` succeeds cleanly, and its checkbox renders `Indeterminate` — pinned in Task 2 & Task 5.
3. **3-Way Merge manual edit + Undo/Redo sync**: Manually editing the center `Result` column for a chunk and invoking `Undo` must restore the prior resolution and center text without desyncing chunk line ranges — pinned in Task 2 & Task 6.
4. **Speed Search vs. active text input & `Esc` layering**: Typing printable characters while an `Input`/`Textarea`/`Editor` has focus must never hijack input into Speed Search; `Esc` must dismiss only the topmost active layer — pinned in Task 2 & Task 7.
5. **Theme schema silent field drop & oversized/binary file freeze**: Both `themes/int-ui-{dark,light}.json` must deserialize into `gpui_kit::component::theme::ThemeSet` with `font_family == Some("Inter")`, `mono_font_family == Some("JetBrains Mono")`, `font_size == Some(13.0)`, and populated `highlight.syntax`; large/minified/binary files must bypass Tree-sitter immediately — pinned in Task 1 & Task 6.

---

## File Structure Map

- **Assets & Themes**:
  - `themes/int-ui-dark.json`, `themes/int-ui-light.json` — Complete `gpui-component 1.1.0` `ThemeSet` JSONs (dot-delimited font/radius keys, 70+ Jewel colors, Zed `highlight.syntax`).
  - `assets/fonts/{Inter-Regular,Inter-Medium,Inter-SemiBold,JetBrainsMono-Regular,JetBrainsMono-Medium,JetBrainsMono-Bold}.ttf` + `Inter-OFL.txt` + `JetBrainsMono-OFL.txt` — Embedded SIL OFL-1.1 fonts.
  - `assets/icons/ui/*.svg` — Existing 23 icons + 16 new `16×16` 1px-stroke Int UI SVG icons.
  - `locales/en.yml`, `locales/zh-CN.yml` — Complete parity-checked UI strings.
- **Core Crates**:
  - `Cargo.toml` — Add `notify = "9.0.1"` workspace dependency; enable selective `tree-sitter-*` features on `gpui-kit` when GUI is built.
  - `crates/theme-intui/src/lib.rs` — Dot-key `ThemeEntry`, complete `IntUiTokens` + `GitThemeExt` (Dark/Light, 7-state tokens).
  - `crates/diff-engine/src/lib.rs` — `InlineSpan`, `compute_inline_diff_spans`, `format_reverse_hunk_patch`.
  - `crates/diff-engine/src/merge.rs` — `MergeSession::from_three_way`, `MergeChunk::manual_text`, `apply_manual_edit`, `sync_manual_document`, `chunk_result_line_ranges`, unified Undo/Redo.
  - `crates/syntax/src/lib.rs` — `LanguageId::gpui_language_name`.
  - `crates/git-core/src/pool.rs` & `ops.rs` — `CommitDetails`, `CommitFileChange`, `read_commit_details`, `read_commit_file_pair`, `read_index_working_pair`, `read_head_index_pair`, `read_merge_stages`, `unstage_hunk_patch`, `revert_hunk_patch`, `discard_file`, `GitCommandTranscript`.
  - `crates/agent-manager/src/runner.rs` — Event wakeup hook + `send_interrupt_or_stop`.
  - `crates/ui-shell/src/lib.rs` & `keymap.rs` — Updated Int UI geometry, `ActivePane`, `RightPanel`, `BottomPanel`, `WorkspaceMode`, `SpeedSearchState`, `DoubleShiftTracker`, Spec §4.4 keymap.
  - `crates/ui-shell/src/components/{mod,palette,button,checkbox,segmented,badge,list_row,panel_header,speed_search,overlay}.rs` — Reusable 7-state Int UI GPUI desktop components (feature `gui`).
- **Application (`crates/app/src/`)**:
  - `assets.rs` — Embedded icons + embedded `Inter` / `JetBrains Mono` font slices + theme JSONs.
  - `app_theme.rs` — Font registration (`add_fonts`), `ThemeRegistry` load + dev `watch_dir`, `IntUiTheme` bridge over `Theme::global(cx)`, synchronized `set_locale`.
  - `config.rs` — Persist `compact_density`, `git_log_placement`, `auto_refresh`, `bottom_dock_height_px`.
  - `workbench.rs` — `GraftWindow` under `Root` + `TitleBar::window_options()`, event-driven `notify` watcher + active-agent-only channel reader, resizable tri-stripe layout (`h_resizable`/`v_resizable`), actions & keymap dispatch.
  - `views/{mod,toolbar,stripes,commit_log,changes,worktrees,branches,diff,merge,agents,bottom_panels,overlays}.rs` — Modular high-density Int UI views.
  - `main.rs` — Add `--ui-capture <dir>` deterministic scenario capture mode alongside `--smoke-test`.
  - Delete obsolete `crates/app/src/gui.rs` and `crates/app/src/gui_chrome.rs` once replaced.

---

### Task 1: Theme Schema Fix, `IntUiTokens`, Bundled SIL OFL-1.1 Fonts, Icons & i18n Parity

**Files:**
- Modify: `themes/int-ui-dark.json`, `themes/int-ui-light.json`
- Modify: `crates/theme-intui/src/lib.rs`
- Modify: `locales/en.yml`, `locales/zh-CN.yml`
- Create: `assets/fonts/{Inter-Regular,Inter-Medium,Inter-SemiBold,JetBrainsMono-Regular,JetBrainsMono-Medium,JetBrainsMono-Bold}.ttf`, `assets/fonts/Inter-OFL.txt`, `assets/fonts/JetBrainsMono-OFL.txt`
- Create: `assets/icons/ui/{check,minus,chevron-right,settings,rollback,wand,undo,redo,history,console,external,trash,play,stop,merge,tag}.svg`
- Modify: `crates/app/src/assets.rs`

**Interfaces:**
- Produces in `graft-theme-intui`:
  - `pub struct IntUiTokens` with `pub fn for_mode(mode: IntUiMode) -> Self` exposing all surface, border, 7-state (`selected_active`, `selected_inactive`, `focus_ring`, `disabled_bg`, `disabled_fg`), accent/danger/warning/success, diff/word-diff, badge, agent, and 6-lane DAG hex (`u32`) values.
  - `pub struct ThemeEntry` deserializing `"font.family"`, `"font.size"`, `"mono_font.family"`, `"mono_font.size"`, `"radius"`, `"radius.lg"`, `"shadow"`, `"colors"`, `"highlight"`.
- Produces in `crates/app/src/assets.rs`:
  - `pub fn bundled_fonts() -> Vec<Cow<'static, [u8]>>` returning the 6 embedded `.ttf` fonts.
  - `GraftAssets` serving all 39 `icons/ui/*.svg` + `icons/app-icon.svg`.

- [ ] **Step 1: Write failing tests in `crates/theme-intui/src/lib.rs`**

Add tests asserting:
1. `parses_bundled_int_ui_theme_json_files` checks `dark.themes[0].font_family == "Inter"`, `mono_font_family == "JetBrains Mono"`, `font_size == 13`, `radius == 4`, `radius_lg == 6`, `!shadow`, and `highlight.syntax.keyword.color` is `Some("#CF8E6D")` (Dark) / `Some("#0033B3")` (Light).
2. `int_ui_tokens_define_distinct_active_and_inactive_selection` asserts `dark.selected_active == 0x2E436E`, `dark.selected_inactive == 0x43454A`, `light.selected_active == 0xD4E2FF`, `light.selected_inactive == 0xDFE1E5`, `dark.focus_ring == 0x3574F0`, `light.focus_ring == 0x3574F0`.
3. `bundled_fonts_and_ofl_licenses_exist` asserts all 6 `.ttf` files and both `Inter-OFL.txt` / `JetBrainsMono-OFL.txt` exist in `assets/fonts/` and are non-empty, and no file matching `*JetBrainsSans*` exists.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p graft-theme-intui`
Expected: FAIL (missing `IntUiTokens`, dot-key mismatch, missing fonts).

- [ ] **Step 3: Populate `assets/fonts/` (SIL OFL-1.1) and `assets/icons/ui/`**

- Copy `JetBrainsMono-{Regular,Medium,Bold}.ttf` from local `%LOCALAPPDATA%\Microsoft\Windows\Fonts\` (verified present on this machine) and fetch official `JetBrainsMono-OFL.txt` from JetBrains/JetBrainsMono; fetch official `Inter` static TTFs (`Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf`) + `Inter-OFL.txt` from `rsms/inter` release (or Google Fonts SIL OFL-1.1 repo). Verify every `.ttf` starts with TrueType/OpenType magic bytes (`00 01 00 00` or `OTTO`).
- Author the 16 new pixel-aligned `16×16` 1px-stroke SVG icons in `assets/icons/ui/` using `stroke="currentColor"` (`check.svg`, `minus.svg`, `chevron-right.svg`, `settings.svg`, `rollback.svg`, `wand.svg`, `undo.svg`, `redo.svg`, `history.svg`, `console.svg`, `external.svg`, `trash.svg`, `play.svg`, `stop.svg`, `merge.svg`, `tag.svg`).

- [ ] **Step 4: Update `themes/int-ui-dark.json`, `themes/int-ui-light.json`, `crates/theme-intui/src/lib.rs`, `crates/app/src/assets.rs`, and `locales/{en,zh-CN}.yml`**

- Update both JSON files to use exact `gpui-component 1.1.0` keys (`"font.family"`, `"font.size"`, `"mono_font.family"`, `"mono_font.size"`, `"radius"`, `"radius.lg"`, `"shadow": false`, complete Jewel Dark/Light `colors` covering `title_bar`, `input`, `list`, `table`, `tab`, `sidebar`, `popover`, `scrollbar`, `danger`/`warning`/`success`/`info`, and Zed-structured `"highlight": { "editor.background", "editor.foreground", "editor.gutter.background", "editor.line_number", "editor.active_line.background", "syntax": { ... } }`).
- Implement `IntUiTokens` and updated `ThemeEntry` in `crates/theme-intui/src/lib.rs`.
- Add `bundled_fonts()` and all 16 new SVG `include_bytes!` entries to `crates/app/src/assets.rs`.
- Add all new UI translation keys symmetrically to `locales/en.yml` and `locales/zh-CN.yml`.

- [ ] **Step 5: Verify Task 1**

Run: `cargo test -p graft-theme-intui; python scripts/check-i18n.py`
Expected: PASS (all theme-intui unit tests + i18n parity check green).

- [ ] **Step 6: Commit Task 1**

```powershell
git add themes/ assets/fonts/ assets/icons/ui/ locales/ crates/theme-intui/ crates/app/src/assets.rs
git commit -m "feat(theme): fix gpui-component Int UI schema, add IntUiTokens, bundle OFL fonts and icons"
```

---

### Task 2: Backend Helpers (`diff-engine`, `syntax`, `git-core`, `agent-manager`, `ui-shell` state & keymap)

**Files:**
- Modify: `Cargo.toml`
- Modify: `crates/diff-engine/src/lib.rs`, `crates/diff-engine/src/merge.rs`
- Modify: `crates/syntax/src/lib.rs`
- Modify: `crates/git-core/src/pool.rs`, `crates/git-core/src/ops.rs`
- Modify: `crates/agent-manager/src/runner.rs`
- Modify: `crates/ui-shell/src/lib.rs`, `crates/ui-shell/src/keymap.rs`

**Interfaces:**
- `graft-diff-engine`:
  - `pub struct InlineSpan { pub range: std::ops::Range<usize>, pub changed: bool }`
  - `pub fn compute_inline_diff_spans(old_line: &str, new_line: &str) -> (Vec<InlineSpan>, Vec<InlineSpan>)`
  - `pub fn format_reverse_hunk_patch(file_path: &str, hunk: &DiffHunk) -> String`
  - `MergeChunk::manual_text: Option<String>`
  - `MergeSession::from_three_way(base: &str, local: &str, remote: &str) -> Self`
  - `MergeSession::apply_manual_edit(&mut self, chunk_id: usize, text: String) -> bool`
  - `MergeSession::sync_manual_document(&mut self, full_text: &str) -> bool`
  - `MergeSession::chunk_result_line_ranges(&self) -> Vec<(usize, std::ops::Range<usize>)>`
  - `MergeSession::render_preview_text(&self) -> String` (renders resolved text or conflict marker placeholder for unresolved chunks, keeping editor + gutter synchronized)
- `graft-syntax`:
  - `LanguageId::gpui_language_name(self) -> Option<&'static str>`
- `graft-git-core`:
  - `pub struct CommitFileChange { pub status: ChangeKind, pub path: String, pub original_path: Option<String> }`
  - `pub struct CommitDetails { pub oid: String, pub parents: Vec<String>, pub author: String, pub timestamp: i64, pub summary: String, pub body: String, pub files: Vec<CommitFileChange> }`
  - `GitReadPool::read_commit_details(&self, repo: &Path, oid: &str) -> Result<CommitDetails>`
  - `GitReadPool::read_commit_file_pair(&self, repo: &Path, oid: &str, file_path: &str) -> Result<(Vec<u8>, Vec<u8>)>`
  - `GitReadPool::read_index_working_pair(&self, repo: &Path, file_path: &str) -> Result<(Vec<u8>, Vec<u8>)>`
  - `GitReadPool::read_head_index_pair(&self, repo: &Path, file_path: &str) -> Result<(Vec<u8>, Vec<u8>)>`
  - `GitReadPool::read_merge_stages(&self, repo: &Path, file_path: &str) -> Result<Option<(String, String, String)>>`
  - `ops::unstage_hunk_patch(repo: &Path, patch: &str) -> Result<()>`
  - `ops::revert_hunk_patch(repo: &Path, patch: &str) -> Result<()>`
  - `ops::discard_file(repo: &Path, file_path: &str, is_untracked: bool, confirmation: ConfirmationToken) -> Result<()>`
- `graft-agent-manager`:
  - `AgentProcessHandle::spawn_with_wakeup(spec: &AgentLaunchSpec, on_event: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Self>`
  - `AgentProcessHandle::send_interrupt_or_stop(&mut self) -> std::io::Result<()>`
- `graft-ui-shell`:
  - Geometry constants: `TOOLBAR_HEIGHT_PX = 38`, `STRIPE_WIDTH_PX = 38`, `BOTTOM_STRIPE_HEIGHT_PX = 28`, `STATUS_BAR_HEIGHT_PX = 25`, `BUTTON_HEIGHT_PX = 28`, `BUTTON_HEIGHT_COMPACT_PX = 24`, `CHECKBOX_SIZE_PX = 16`, `CHECKBOX_RADIUS_PX = 2`, `CONTROL_RADIUS_PX = 4`, `OVERLAY_RADIUS_PX = 6`.
  - `pub enum ActivePane { Toolbar, LeftDock(ToolPanel), CommitLog, DiffOrMerge, RightDock(RightPanel), BottomDock(BottomPanel), Overlay }`
  - `pub enum RightPanel { Diff, AgentLogs }`
  - `pub enum BottomPanel { GitLog, Console, Reflog }`
  - `pub enum WorkspaceMode { Workbench, ThreeWayMerge }`
  - `pub struct SpeedSearchState { pub active: bool, pub pane: Option<ActivePane>, pub query: String }` (with `push_char`, `pop_char`, `clear`, `matches(&str) -> bool`, `match_ranges(&str) -> Vec<Range<usize>>`)
  - `pub struct DoubleShiftTracker` (detects two Shift presses within `350ms` without other keys)
  - Updated `ShellState` managing tri-stripe panels, `active_pane`, `workspace_mode`, auto-hiding `RightPanel::Diff` on `BottomDock` switch, and Section 4.4 `KEYMAP`.

- [ ] **Step 1: Write failing unit & integration tests across the 5 pure crates**

Add targeted tests covering:
- `diff-engine`: `computes_word_level_inline_diff_spans` (verifies exact changed byte ranges on `"let foo = 1;"` vs `"let bar = 1;"`), `three_way_auto_resolves_non_conflicting_and_tracks_manual_edit_undo` (Review Focus #3: creates 3-way session from base/local/remote, auto-resolves left-only + right-only chunks, applies manual edit on remaining conflict, asserts `render_merged_output()`, calls `undo()`, asserts conflict returns to unresolved and line ranges stay consistent).
- `syntax`: `maps_languages_to_gpui_tree_sitter_names`.
- `git-core`: real-repo tokio tests for `reads_index_vs_working_and_head_vs_index_for_partially_staged_mm_file` (Review Focus #2: stages hunk 1, edits hunk 2, asserts `read_index_working_pair` only sees hunk 2 and `stage_hunk_patch` succeeds without conflict, `revert_hunk_patch` restores working tree), `reads_commit_details_and_file_blobs`, and `reads_merge_stages_on_real_conflict`.
- `agent-manager`: `invokes_wakeup_callback_on_output_without_polling`.
- `ui-shell`: `tracks_active_pane_tri_stripe_and_bottom_dock_deduplication`, `speed_search_ignores_when_input_focused_and_highlights_ranges` (Review Focus #4), `double_shift_triggers_within_350ms_only`, and Section 4.4 keymap assertions (`Ctrl+K` = Commit, `Ctrl+Shift+A` = Search Everywhere, `Ctrl+Shift+B` = BranchesPopup, `Ctrl+D` = ToggleDiff).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p graft-diff-engine -p graft-syntax -p graft-git-core -p graft-agent-manager -p graft-ui-shell`
Expected: FAIL (missing new functions/types).

- [ ] **Step 3: Implement backend helpers and update workspace `Cargo.toml`**

- In root `Cargo.toml`, add `notify = "9.0.1"` to `[workspace.dependencies]` and add selective `tree-sitter-*` features to `gpui-kit` (`tree-sitter`, `tree-sitter-rust`, `tree-sitter-typescript`, `tree-sitter-tsx`, `tree-sitter-javascript`, `tree-sitter-python`, `tree-sitter-java`, `tree-sitter-go`, `tree-sitter-c`, `tree-sitter-cpp`, `tree-sitter-html`, `tree-sitter-css`, `tree-sitter-json`, `tree-sitter-yaml`, `tree-sitter-toml`, `tree-sitter-markdown`, `tree-sitter-bash`, `tree-sitter-diff`, `tree-sitter-kotlin`, `tree-sitter-sql`).
- Implement word-level token diff (`compute_inline_diff_spans`) and 3-way merge (`from_three_way`, `manual_text`, `apply_manual_edit`, `sync_manual_document`, `chunk_result_line_ranges`, unified Undo/Redo storing previous `(Resolution, Option<String>)`) in `crates/diff-engine`.
- Implement `gpui_language_name` in `crates/syntax/src/lib.rs`.
- Implement the new `GitReadPool` read helpers and `ops` write helpers in `crates/git-core`.
- Implement `spawn_with_wakeup` and `send_interrupt_or_stop` in `crates/agent-manager/src/runner.rs`.
- Implement updated geometry, `ActivePane`, `RightPanel`, `BottomPanel`, `WorkspaceMode`, `SpeedSearchState`, `DoubleShiftTracker`, and Section 4.4 keymap in `crates/ui-shell`.

- [ ] **Step 4: Run all pure crate tests to verify PASS**

Run: `cargo test -p graft-diff-engine -p graft-syntax -p graft-git-core -p graft-agent-manager -p graft-ui-shell -p graft-views`
Expected: PASS (zero warnings, all unit & real-git tests green).

- [ ] **Step 5: Commit Task 2**

```powershell
git add Cargo.toml crates/diff-engine/ crates/syntax/ crates/git-core/ crates/agent-manager/ crates/ui-shell/
git commit -m "feat(core): add word-diff, 3-way merge manual edit, git stage/commit readers, event wakeups, and tri-stripe shell state"
```

---

### Task 3: Reusable 7-State Int UI Desktop Component Kit (`crates/ui-shell/src/components/`)

**Files:**
- Modify: `crates/ui-shell/Cargo.toml`
- Modify: `crates/ui-shell/src/lib.rs`
- Create: `crates/ui-shell/src/components/mod.rs`
- Create: `crates/ui-shell/src/components/palette.rs`
- Create: `crates/ui-shell/src/components/button.rs`
- Create: `crates/ui-shell/src/components/checkbox.rs`
- Create: `crates/ui-shell/src/components/segmented.rs`
- Create: `crates/ui-shell/src/components/badge.rs`
- Create: `crates/ui-shell/src/components/list_row.rs`
- Create: `crates/ui-shell/src/components/panel_header.rs`
- Create: `crates/ui-shell/src/components/speed_search.rs`
- Create: `crates/ui-shell/src/components/overlay.rs`

**Interfaces:**
- Feature-gated `#[cfg(feature = "gui")] pub mod components;` in `graft-ui-shell`.
- `IntUiPalette::from_theme(theme: &gpui_kit::component::theme::Theme) -> Self` — derives every surface, border, 7-state (`selected_active`, `selected_inactive`, `focus_ring`, `disabled_bg`, `disabled_fg`), badge, diff, agent, and DAG color directly from `Theme::global(cx)` + `IntUiTokens::for_mode(...)`, plus `ui_font()` / `mono_font()` / `icon_svg(path, size_px, color)`.
- `IntButton::new(id, label, palette)` with `.variant(IntButtonVariant::{Primary, Secondary, Ghost, Danger, Toggle(bool)})`, `.compact()`, `.icon(path)`, `.disabled(bool)`, `.focused(bool)`, `.on_click(...)`.
- `IntIconButton::new(id, icon_path, palette)` with `.compact()`, `.active(bool)`, `.stripe_style()`, `.badge_dot(color)`, `.disabled(bool)`, `.focused(bool)`, `.tooltip(text)`, `.on_click(...)`.
- `IntCheckbox::new(id, state: CheckState, palette)` (`CheckState::{Unchecked, Checked, Indeterminate}`) with `.label(text)`, `.disabled(bool)`, `.focused(bool)`, `.on_click(...)` — exact `16×16`, `2px` radius, `check.svg`/`minus.svg`, `#3574F0` focus ring.
- `IntSegmentedControl` + `IntSegmentItem` — compact 4px-radius pill selector.
- `IntBadge`, `IntBranchPill` (`Head` / `Local` / `Remote`), `IntWorktreeBadge`.
- `IntListRow::new(id, palette)` with `.height(px)`, `.selected(selected, pane_active)` (applying `Selected-Active` vs `Selected-Inactive`), `.focused(bool)`, `.leading(...)`, `.label(...)`, `.highlighted_label(text, ranges)` (Speed Search highlight), `.secondary(muted_path)`, `.trailing(...)`, `.hover_actions(...)`, `.on_click(...)`.
- `IntPanelHeader::new(title, palette)` with `.count(n)`, `.actions(...)`.
- `IntSpeedSearchBar::new(query, matched, total, palette)` with `.on_clear(...)`.
- `IntPopoverCard` & `IntModalDialog` (`6px` radius, subtle shadow, header/body/footer, backdrop dismiss).

- [ ] **Step 1: Write failing tests in `crates/ui-shell/src/components/palette.rs` & `list_row.rs`**

Add unit tests verifying:
1. `CheckState::from_staged_counts(staged, total)` maps `(0, 3) -> Unchecked`, `(3, 3) -> Checked`, `(1, 3) -> Indeterminate`, `(0, 0) -> Unchecked`.
2. `selection_background(selected, pane_active, palette)` returns `palette.selected_active` (`#2E436E`/`#D4E2FF`) when `(true, true)`, `palette.selected_inactive` (`#43454A`/`#DFE1E5`) when `(true, false)`, and `None` when `selected == false` (Review Focus #1).
3. `split_highlight_segments("crates/ui-shell", &[7..9])` partitions into exact `(text, is_match)` slices without panicking on UTF-8/CJK strings (`"提交并推送"`, query `"推送"`).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p graft-ui-shell --features gui`
Expected: FAIL (feature `gui` and modules do not exist yet).

- [ ] **Step 3: Implement `crates/ui-shell/Cargo.toml` (`gui` feature) and all 10 component files**

Follow `INT_UI_DESIGN.md` dimensions and 7-state styling strictly; keep every component concise, `RenderOnce`, `IntoElement`, zero shadows on docked controls, subtle shadow only on `IntPopoverCard` and `IntModalDialog`, CJK-safe adaptive widths (`min_w` + horizontal padding, no hardcoded narrow pixel widths on text buttons).

- [ ] **Step 4: Verify Task 3 compiles cleanly and tests pass**

Run: `cargo test -p graft-ui-shell --features gui; cargo clippy -p graft-ui-shell --all-targets --features gui -- -D warnings`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit Task 3**

```powershell
git add crates/ui-shell/
git commit -m "feat(ui-shell): add reusable 7-state JetBrains Int UI desktop component kit"
```

---

### Task 4: App Theme Bridge, `TitleBar` + `Root` Chrome, Event-Driven Watcher & Modular `GraftWindow` Shell

**Files:**
- Modify: `crates/app/Cargo.toml`
- Modify: `crates/app/src/config.rs`
- Create: `crates/app/src/app_theme.rs`
- Create: `crates/app/src/workbench.rs`
- Create: `crates/app/src/views/mod.rs`
- Create: `crates/app/src/views/toolbar.rs`
- Create: `crates/app/src/views/stripes.rs`

**Interfaces:**
- `crates/app/src/app_theme.rs`:
  - `pub fn init_intui_theme_and_fonts(mode: IntUiMode, locale: AppLocale, cx: &mut App)` — registers `assets::bundled_fonts()` via `cx.text_system().add_fonts(...)`, loads Dark & Light theme JSONs into `ThemeRegistry`, optionally starts `ThemeRegistry::watch_dir` in debug builds when `themes/` exists on disk, applies initial mode, and calls both `locale.apply()` and `gpui_kit::component::set_locale(locale.as_code())`.
  - `pub fn apply_intui_mode(mode: IntUiMode, cx: &mut App)`
  - `pub fn apply_intui_locale(locale: AppLocale, cx: &mut App)`
- `crates/app/src/workbench.rs`:
  - `pub struct GraftWindow` owning all repo/worktree/commit/diff/merge/agent/console/reflog/overlay/resizable states.
  - `pub fn run_gui(repo_root: &Path, settings_path: PathBuf, state_path: PathBuf, settings: AppSettings, state: AppState)` opening window with `TitleBar::window_options()` and wrapping root view inside `gpui_kit::component::Root::new(view, window, cx)`.
  - Zero-polling event-driven `notify::RecommendedWatcher` (filtered by `should_ignore_watch_path`, coalesced via 200ms `RefreshCoalescer`) and active-agent-only async channel receiver (spawned only when an agent starts, exits when all agents finish).
- `views/toolbar.rs`: Merged `TitleBar` + 38px Main Toolbar + floating searchable Worktrees & Branches Popover (`IntPopoverCard`).
- `views/stripes.rs`: Left Stripe (`Commit`, `Worktrees`, `Agents`, `Branches`), Right Stripe (`Diff` hidden in `BottomDock` mode, `Agent Logs`), Bottom Stripe (`Git Log`, `Git Console`, `Reflog`), and `25px` Status Bar.

- [ ] **Step 1: Write failing tests in `crates/app/src/app_theme.rs` & `config.rs`**

Add tests verifying:
1. `theme_jsons_deserialize_into_gpui_component_theme_set` (Review Focus #5): parses `INT_UI_DARK_THEME_JSON` and `INT_UI_LIGHT_THEME_JSON` directly as `gpui_kit::component::theme::ThemeSet` and asserts `font_family == Some("Inter".into())`, `mono_font_family == Some("JetBrains Mono".into())`, `font_size == Some(13.0)`, `radius == Some(4)`, `radius_lg == Some(6)`, `shadow == Some(false)`, and `highlight.as_ref().unwrap().syntax.keyword.is_some()`.
2. `config_persists_density_placement_and_auto_refresh_with_backwards_compat`: deserializing legacy `settings.json` without new fields succeeds with defaults (`compact_density: false`, `git_log_placement_bottom: false`, `auto_refresh: true`).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p graft-app --features gui theme_jsons_deserialize`
Expected: FAIL (`app_theme` module does not exist yet).

- [ ] **Step 3: Implement `crates/app/Cargo.toml`, `config.rs`, `app_theme.rs`, `workbench.rs`, `views/toolbar.rs`, `views/stripes.rs`**

- Enable `graft-ui-shell/gui` and `notify` under `gui` feature in `crates/app/Cargo.toml`.
- Wire `h_resizable` / `v_resizable` (`ResizableState`) in `workbench.rs` for `[Left Dock | Center Column (Primary Center / Bottom Dock) | Right Dock]` with 1px Int UI hairlines and clean collapse/expand transitions.
- Wire full `TitleBar::new()` integrated with Main Toolbar actions, Worktrees+Branches popover, tri-edge stripes, and 25px Status Bar.
- Wire event-driven `notify` watcher + active-agent-only event wakeup channel (zero 500ms polling ticker!).
- Provide temporary placeholder render delegates for views implemented in Tasks 5–6 so Task 4 compiles and tests cleanly on its own (keeping `main.rs` wired to `workbench::run_gui` after Task 6 or wiring incrementally).

- [ ] **Step 4: Verify Task 4 tests pass**

Run: `cargo test -p graft-app --features gui`
Expected: PASS (including `theme_jsons_deserialize_into_gpui_component_theme_set` and config roundtrip tests).

- [ ] **Step 5: Commit Task 4**

```powershell
git add crates/app/Cargo.toml crates/app/src/config.rs crates/app/src/app_theme.rs crates/app/src/workbench.rs crates/app/src/views/
git commit -m "feat(app): add Int UI theme/font bridge, TitleBar+Root shell, tri-stripe resizable layout, and event-driven watcher"
```

---

### Task 5: Virtualized Commit Log + Canvas DAG, Unified Changes/Commit Panel, Worktrees & Branches Views

**Files:**
- Create: `crates/app/src/views/commit_log.rs`
- Create: `crates/app/src/views/changes.rs`
- Create: `crates/app/src/views/worktrees.rs`
- Create: `crates/app/src/views/branches.rs`
- Modify: `crates/app/src/views/mod.rs`, `crates/app/src/workbench.rs`

**Interfaces:**
- `GraftWindow::render_commit_log(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement`
  - Uses `gpui::uniform_list` over the filtered commit indices (supports 100K+ commits at O(viewport) cost; zero `.take(100)` truncation).
  - Canvas Bezier DAG renders solid dots for regular commits and hollow double-ring dots (`bg_window` fill + colored 2px stroke ring) for merge commits (`layout.is_merge`).
  - Renders `IntBranchPill` (`Head` / `Local` / `Remote`) + `IntWorktreeBadge` when a branch is checked out in a linked worktree, Speed Search highlighted commit summary, Author column, formatted relative Date column, and 7-char `JetBrains Mono` hash.
  - Shows floating `IntSpeedSearchBar` when Speed Search is active on `ActivePane::CommitLog`.
- `GraftWindow::render_changes_panel(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement`
  - Unified IntelliJ `Changes (N)` header with tri-state `16×16` `IntCheckbox` (`Checked`/`Unchecked`/`Indeterminate` toggling Stage All / Unstage All).
  - Each file row uses `IntListRow` (`Selected-Active` vs `Selected-Inactive`) with `IntCheckbox` (`Checked` = staged only, `Unchecked` = unstaged/untracked, `Indeterminate` = `MM`), filename colored by `GitThemeExt`, muted parent directory path, and hover `IntIconButton`s for `Diff` and `Rollback` (opens Destructive Confirmation Modal).
  - Multi-line `Textarea` for commit message, `Amend` `IntCheckbox`, and `Commit` (`Primary`) + `Commit & Push` (`Secondary`) `IntButton`s.
- `GraftWindow::render_worktrees_panel(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement`
  - Create Worktree bar (`Input` + `IntButton`), Prune button, dense `IntListRow` worktrees with Main/Linked badge, branch/HEAD, dirty count, lock icon, and quick actions (Open Terminal, Lock/Unlock, Remove triggering Dirty Guard Modal).
- `GraftWindow::render_branches_panel(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement`
  - Collapsible `Local` and `Remote` tree sections (using `chevron-down.svg` / `chevron-right.svg`), `IntListRow` with Speed Search highlight, active checkmark/accent, `IntWorktreeBadge` showing occupying worktree folder, and smart click handling (switches to occupying worktree or checks out branch).

- [ ] **Step 1: Write unit tests for pure view helpers (`format_relative_time`, `split_file_dir_name`, `file_check_state`)**

Add unit tests verifying:
- `split_file_dir_name("crates/ui-shell/src/lib.rs") == ("lib.rs", Some("crates/ui-shell/src"))` and `split_file_dir_name("README.md") == ("README.md", None)`.
- `file_check_state` maps `(Some(_), None) -> Checked`, `(None, Some(_)) -> Unchecked`, `(Some(_), Some(_)) -> Indeterminate` (Review Focus #2).
- `format_relative_time` handles seconds, minutes, hours, days, and future/zero timestamps cleanly without panicking.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p graft-app --features gui views::`
Expected: FAIL (new view modules/helpers not created yet).

- [ ] **Step 3: Implement `commit_log.rs`, `changes.rs`, `worktrees.rs`, `branches.rs` and wire into `workbench.rs`**

- Implement all 4 views strictly using `graft_ui_shell::components::*` (zero ad-hoc unstyled buttons/checkboxes/rows).
- Ensure clicking any pane updates `self.shell.active_pane` so `Selected-Active` vs `Selected-Inactive` switches live across panels.

- [ ] **Step 4: Verify compilation, clippy, and tests**

Run: `cargo test -p graft-app --features gui; cargo clippy -p graft-app --all-targets --features gui -- -D warnings`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit Task 5**

```powershell
git add crates/app/src/views/ crates/app/src/workbench.rs
git commit -m "feat(views): implement virtualized Commit Log + Canvas DAG, unified Changes checkboxes, Worktrees, and Branches panels"
```

---

### Task 6: Tree-sitter Dual Diff, Commit Inspector, Editable 3-Way Merge, Agents, Console, Reflog & Overlays

**Files:**
- Create: `crates/app/src/views/diff.rs`
- Create: `crates/app/src/views/merge.rs`
- Create: `crates/app/src/views/agents.rs`
- Create: `crates/app/src/views/bottom_panels.rs`
- Create: `crates/app/src/views/overlays.rs`
- Modify: `crates/app/src/views/mod.rs`, `crates/app/src/workbench.rs`, `crates/app/src/main.rs`
- Delete: `crates/app/src/gui.rs`, `crates/app/src/gui_chrome.rs`

**Interfaces:**
- `views/diff.rs`:
  - `highlight_code_lines(text: &str, lang: LanguageId, highlight_theme: &HighlightTheme) -> Vec<Vec<(Range<usize>, HighlightStyle)>>` using `gpui_kit::component::highlighter::SyntaxHighlighter` (immediately skips if `!graft_syntax::should_highlight(text)` or `lang.gpui_language_name().is_none()`; cached per active diff source and dropped immediately on switch).
  - `compose_line_highlights(line_len: usize, syntax_runs: &[(Range<usize>, HighlightStyle)], word_spans: &[InlineSpan], word_bg: Hsla) -> Vec<(Range<usize>, HighlightStyle)>` merging Tree-sitter foregrounds with translucent word-diff backgrounds for `StyledText::new(line).with_highlights(...)`.
  - Renders Commit Details + Changed Files sub-pane when inspecting a commit; renders `Unstaged / Staged` segmented pill for `MM` working files; supports Unified & Side-by-Side (`IntSegmentedControl`), `Ignore Whitespace`, Language badge, and per-hunk `Stage Hunk` / `Unstage Hunk` / `Revert Hunk`.
- `views/merge.rs`:
  - Full-width 5-track editable 3-Way Merge workspace (`Local | Left Gutter Canvas | Result Editor | Right Gutter Canvas | Remote`).
  - Loads `:1:/:2:/:3:` stages via `GitReadPool::read_merge_stages` (falling back to `from_conflict_markers`).
  - Center `Result` column hosts an editable `gpui_kit::component::input::Editor` (`EditorState`), synchronized bidirectionally with `MergeSession`: clicking `>>` / `<<` / `Both` / `×` / `Apply All Non-Conflicting` / `Undo` / `Redo` updates `EditorState` via a guard flag (preventing feedback loops), while manual user edits in `EditorState` call `MergeSession::sync_manual_document` and record `Resolution::ManualEdit` in the unified Undo/Redo stack.
  - Left & Right Canvas gutters paint smooth cubic Bezier ribbons connecting each chunk's Local/Remote vertical band to its Result line range, overlaid with clickable `>>` / `<<` / `×` / `Both` controls.
- `views/agents.rs`:
  - Left-dock `Agents` panel (urgency-sorted 5-state rows + worktree path tag + CLI Presets) and Right-dock `Agent Logs` drawer (`JetBrains Mono` cleaned ring buffer, Start/Stop/Review Diff, quick controls `Approve (y)` / `Reject (n)` / `Stop`, and prompt input).
- `views/bottom_panels.rs`:
  - `Git Console` (timestamped `LC_ALL=C` Git command log + stdout/stderr + Clear button) and `Reflog` (`HEAD` entries with `Checkout` and `Reset Hard` confirmation modal).
- `views/overlays.rs`:
  - `Search Everywhere` (`IntModalDialog` / palette searching Commands, Worktrees, Branches, Agents with `↑`/`↓`/`Enter`/`Esc`), `Settings` Modal (Theme, Locale, Density, Git Log Placement, Auto-Refresh, Worktree Template persisted atomically), and `Confirm Destructive Action` / `Dirty Guard` Modal.

- [ ] **Step 1: Write unit tests for `compose_line_highlights` and `highlight_code_lines` fallback**

Add tests in `crates/app/src/views/diff.rs` verifying:
1. `skips_tree_sitter_for_oversized_or_minified_files` (Review Focus #5: 10 KB single-line JS returns empty highlight runs immediately).
2. `composes_syntax_foreground_with_word_diff_background_without_overlapping_ranges` (verifies output ranges are strictly sorted, non-overlapping, within `0..line.len()`, preserving both `color` and `background_color` on intersection).

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p graft-app --features gui views::diff`
Expected: FAIL (`views::diff` does not exist yet).

- [ ] **Step 3: Implement `diff.rs`, `merge.rs`, `agents.rs`, `bottom_panels.rs`, `overlays.rs`, switch `main.rs` to `workbench::run_gui`, and remove legacy `gui.rs`/`gui_chrome.rs`**

- Wire all Git write actions in `workbench.rs` to record command transcripts into `Git Console` (`VecDeque<GitCommandLogEntry>`, bounded to 200 entries).
- Ensure `DiffCache` (highlighted line runs) is cleared/dropped immediately whenever `diff_source` changes or Diff closes (resource budget guardrail).
- Remove obsolete `crates/app/src/gui.rs` and `crates/app/src/gui_chrome.rs`.

- [ ] **Step 4: Verify compilation, clippy, and unit tests**

Run: `cargo test --workspace; cargo test --workspace --features graft-app/gui; cargo clippy --workspace --all-targets --features graft-app/gui -- -D warnings`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit Task 6**

```powershell
git add crates/app/
git commit -m "feat(views): add Tree-sitter word-diff, Commit Inspector, editable 3-Way Merge, Agents, Console, Reflog, and Int UI overlays"
```

---

### Task 7: L3 Headless `#[gpui::test]` Interaction Suite, L4 `--ui-capture` Visual Verification & Final Polish

**Files:**
- Modify: `crates/app/Cargo.toml` (add `test-support` / `driver` dev/optional features)
- Modify: `crates/app/src/main.rs` (add `--ui-capture <dir>` mode using deterministic fixture repo + `gpui-kit` window capture / driver)
- Create: `crates/app/src/workbench_tests.rs` (L3 `#[gpui::test]` headless test suite)

**Interfaces:**
- CLI flag: `graft --ui-capture <output_dir>` renders deterministic fixture scenarios (Dark `en` MainCenter, Light `en` MainCenter, Dark `zh-CN` MainCenter, Dark `en` BottomDock Diff, Dark `en` Worktree/Branch Popover, Dark `en` Settings Modal, Dark `en` Editable 3-Way Merge) and writes PNGs into `<output_dir>` plus layout invariant checks.

- [ ] **Step 1: Write L3 headless `#[gpui::test]` tests in `crates/app/src/workbench_tests.rs`**

Cover every critical desktop interaction & Review Focus item:
1. `hot_switches_theme_and_locale_syncing_gpui_component`: toggles Dark ↔ Light and `en` ↔ `zh-CN`, asserting `Theme::global(cx).mode` and `gpui_kit::component::locale()` both update immediately.
2. `toggles_tri_stripe_docks_and_git_log_placement`: toggles Left/Right/Bottom stripes and switches `MainCenter` ↔ `BottomDock`, verifying `RightPanel::Diff` collapses automatically in `BottomDock` mode.
3. `switches_active_pane_for_selected_active_vs_inactive` (Review Focus #1): selects a commit, switches focus to `LeftDock(ToolPanel::Commit)`, asserts `active_pane != ActivePane::CommitLog` while `selected_commit_oid` remains preserved.
4. `speed_search_filters_lists_but_never_hijacks_focused_inputs` (Review Focus #4): types while `CommitLog` focused -> activates Speed Search & filters rows -> `Esc` clears; focuses Commit `Textarea` -> typing does NOT activate Speed Search.
5. `command_palette_branch_popover_and_settings_overlay_keyboard_flow`: opens/navigates/closes Search Everywhere (`Ctrl+Shift+A` / `Shift+Shift`), Branch/Worktree Popover (`Ctrl+Shift+B`), Settings Modal, and verifies topmost-only `Esc` dismissal.
6. `three_way_merge_editable_session_resolves_and_saves`: opens a conflicted fixture file in 3-Way Merge mode, runs `Apply All Non-Conflicting`, manually edits a conflict, tests `Undo`/`Redo`, and verifies `Save & Stage` writes resolved file cleanly.

- [ ] **Step 2: Run L3 tests and fix any issues until all pass**

Run: `cargo test -p graft-app --features gui,test-support`
Expected: PASS (all L3 `#[gpui::test]` green).

- [ ] **Step 3: Implement `--ui-capture <dir>` and capture real Direct3D 11 PNG screenshots**

- Add `--ui-capture <dir>` in `crates/app/src/main.rs` (built on a temp fixture Git repo with commits, branches, worktrees, modified Rust/TS files with hunks, a merge conflict file, and mock agents so screenshots are rich, realistic, and deterministic).
- Capture PNGs to `<artifactDir>/scratch/ui-capture/` (keeping the git repo clean!).
- Open and visually audit every PNG with `read_file` against `INT_UI_DESIGN.md` (13px density, 4px/6px radii, `#3574F0` focus/accent, `Inter` + `JetBrains Mono` typography, CJK alignment, crisp 16×16 icons, zero text clipping/overlap, high-contrast Diff syntax + word highlights, clean 3-Way Merge Bezier ribbons).
- Fix any visual defect found, re-capture, and re-inspect until every screen looks sharp and faithful to JetBrains IntelliJ New UI.

- [ ] **Step 4: Run full verification gate and self code review**

Run:
```powershell
python scripts/check-i18n.py
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features graft-app/gui -- -D warnings
cargo test --workspace
cargo test --workspace --features graft-app/gui
cargo run -p graft-app -- --smoke-test
```
Expected: ALL PASS with zero warnings, zero production `unwrap()`s in changed code, Apache-2.0 SPDX headers intact, and clean `git status`.

- [ ] **Step 5: Commit Task 7 & cleanup fixes**

```powershell
git add crates/app/
git commit -m "test(app): add L3 gpui::test suite, L4 --ui-capture verification, and visual polish"
```
