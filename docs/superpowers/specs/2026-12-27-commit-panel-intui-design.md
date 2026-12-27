# Graft Commit Tool Window — IntelliJ IDEA Islands Parity Design

- **Status:** Approved
- **Date:** 2026-12-27
- **Scope:** Left-dock Commit tool window (`crates/app/src/views/changes.rs`), supporting `crates/ui-shell` primitives, `crates/git-core` commit/status extensions, curated `16×16` file-type & toolbar icons, and `en` / `zh-CN` localization.
- **Target Platforms:** Windows 11 and macOS.

---

## 1. Intent & Motivation

Graft's current Commit tool window (`crates/app/src/views/changes.rs`) implements core staging and committing, but diverges visually and ergonomically from JetBrains IntelliJ IDEA's Islands Commit tool window:

1. **Header clutter:** Always renders three pill tabs (`Commit | Shelf | Stash`) instead of a clean single-title `Commit` header with `⋮` (More Options) and `—` (Hide).
2. **Mismatched action toolbar:** Exposes `Stage All` / `Unstage All` instead of `Rollback`, lacks a `View Options (👁▾)` menu and `Select Opened File (⊕)` locator, only reveals `Expand All` / `Collapse All` in tree mode, and draws an unnecessary bottom hairline divider.
3. **Tree visual noise & missing interactions:** Group headers (`Changes (N)`, `Unversioned Files (N)`) are not full-width selectable rows, `Unversioned Files` has no tri-state checkbox, file rows append redundant monospace `M`/`?` badges on the right using a single generic `file.svg` icon, and long relative paths cannot scroll horizontally.
4. **Cramped, cluttered composer:** The commit message textarea is locked to a short `84px` height with no resizable splitter, the header bar shows `"N staged · X/72"` clutter, and four inline checkboxes (`Sign-off`, `GPG sign`, `No verify`, `Template`) crowd the bottom above the action buttons.
5. **Action footer mismatch:** `Commit and Push` is rendered as a split button (`| ⌄`), and the bottom-right gear (`⚙`) jumps straight to the global App Settings dialog instead of opening an in-place **Commit Options** popover.

This redesign brings the Commit tool window to 1:1 visual and workflow parity with IntelliJ IDEA Islands while ensuring **every control maps to real, working Git behavior** with zero dead IDE-only placeholders.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **Visual parity with IntelliJ IDEA Islands Commit tool window** across Dark and Light themes, matching the user's three reference screenshots (main Commit layout, `👁▾` View Options menu, and `⚙` Commit Options popover).
- **Clean, uncluttered primary workflow:** Single-title `Commit` header (Option A), unobstructed changes tree with file-type icons and horizontal scrolling, resizable commit message editor, and `Commit` + `Commit and Push...` footer.
- **Real Git options & checks in the `⚙` Commit Options popover:** Author override (`--author`), Sign-off (`-s`), GPG sign (`-S`), Run Git hooks (inverted `--no-verify`), plus lightweight, real pre-commit checks (`Check TODO in changed lines`, `Check commit message line length (72 chars)`) and an `Open in Settings...` link.
- **Zero-regression Shelf/Stash & hook output support:** Keep Graft's existing Shelf, Stash, Patch Preview, and Git Hook Output features cleanly accessible without cluttering the default Commit view.

### Non-Goals
- **Non-Git IDE static analysis actions:** Do **not** include Java/IDE-only checkboxes from IDEA's popover (`Reformat code`, `Rearrange code`, `Optimize imports`, `Cleanup`, `Check malicious dependencies`, `Update copyright`, `Run Configuration`, `After Commit: Upload files to`, or `Air` AI prompt generation).
- **Multi-module build-system grouping (`Group By → Module`):** Graft is a language-agnostic Git client without Maven/Gradle project models; `Group By` exposes `Directory` (toggling flat list vs. compacted directory tree).
- **Full AI commit message generation:** Out of scope for this redesign (deferred to a dedicated feature spec).

### Anti-Goals
- Rendering non-functional "coming soon" checkboxes or dead menu items.
- Running `git status --ignored` on every refresh when `Show → Ignored Files` is turned off (would hurt latency and resource budgets on large repos with `target/` or `node_modules/`).
- Breaking GPUI 0.3 / `AGENTS.md` safety guardrails (hardcoded `px(...)`, raw `.overflow_*scroll()`, direct `icon_svg_sized(...)`, `.hidden().group_hover(...)`, or unoccluded popovers).

---

## 3. Architectural & UI Constraints

- **Component single source of truth (`crates/ui-shell`):** All controls (`IntPanelHeader`, `IntIconButton`, `IntButton`, `IntCheckbox`, `IntListRow`, `IntTextField`, `IntTextArea`, `IntDropdown`, `IntLink`, `IntSpeedSearchBar`, `ScrollableElement`) must come from `graft_ui_shell::components`.
- **Scaling & typography:** All UI chrome scales via `p.s(...)`, `p.font(...)`, and `p.icon(...)`; commit message editor uses `p.mono_font`, `p.code_font(13.0)`, and `p.code_s(...)`. Reserve raw `px(1.0)` strictly for hairlines/separators.
- **Git CLI hygiene:** All new `git` commands stay pinned to `LC_ALL=C` and `-c core.longpaths=true` on Windows via `graft_git_core::cli::run_git`.
- **Resource budget:** Idle CPU `< 0.5%` (strictly event-driven, no polling), bounded worker concurrency (`<= 4`), and zero extra Git commands unless an opt-in feature (`Show Ignored Files`, `Check TODO`) is enabled.
- **i18n symmetry:** Every user-visible string lives in both `locales/en.yml` and `locales/zh-CN.yml`, verified by `python scripts/check-i18n.py`.
- **Zero-crash L3 gate:** All new buttons, popovers, checkboxes, splitter drags, and tree rows must be covered by real pointer-driven events in `crates/app/src/ui_verify.rs`.

---

## 4. Approaches Considered & Decisions

### 4.1 Header Layout & Shelf / Stash Access
- **Option A (Chosen by user): Clean single-title `Commit` header + `⋮` More Options menu.**
  - Default header shows only `Commit` on the left and `⋮` + `—` on the right (1:1 with the reference screenshot).
  - `⋮` opens a compact popover allowing switching between `Commit`, `Shelf`, and `Stash` (plus quick `Shelve Changes...` / `Stash Changes...`).
  - When `self.shelves` is non-empty or the user switches into `Shelf` / `Stash`, lightweight tabs appear in the header (`Commit  Shelf` or `Commit  Stash`) so returning to `Commit` is a single click—matching IDEA's behavior where `Shelf` only appears when shelves exist.
  - *Trade-off:* Switching to `Stash` takes one extra click via `⋮`, in exchange for an uncluttered default header that matches IDEA 1:1.
- **Option B (Rejected): Always-visible lightweight `Commit  Shelf  Stash` tabs.**
  - Faster direct switching, but adds permanent header chrome that deviates from the target screenshot.

### 4.2 Commit Options Popover (`⚙`) Scope
- **Chosen: Real Git options + lightweight Rust pre-commit checks, grouped in IDEA's exact section-with-divider visual layout.**
  - Every checkbox and field inside the popover executes real Git flags or real pre-commit inspection.
- **Rejected: Mirroring all IDEA Java-IDE checkboxes as disabled/stubbed placeholders.**
  - Violates desktop polish and creates confusing dead UI in a dedicated Git client.

### 4.3 File-Type Icons in Changes Tree
- **Chosen: Curated `16×16` Int UI file-type SVG set** (`assets/icons/ui/files/*.svg`) mapped by filename/extension with `icons/ui/file.svg` fallback.
  - Matches IDEA's visual scannability (distinguishing code, Markdown, config/properties, shell/batch scripts, lock/text files) with negligible binary size (`~10` tiny SVGs) and full `p.icon(...)` scaling.
- **Rejected: Keeping a single monochrome `file.svg` for every file.**
  - Loses a primary visual cue from the IDEA reference and makes flat file lists harder to scan once trailing `M`/`?` badges are removed.

### 4.4 Ignored Files Loading (`View Options → Show → Ignored Files`)
- **Chosen: On-demand `--ignored=traditional` only when `changes_show_ignored == true`.**
  - Uses `--ignored=traditional` (which collapses ignored directories like `target/` or `node_modules/` into single entries rather than enumerating tens of thousands of files) and skips the flag entirely when disabled.
- **Rejected: Always running `--ignored=matching`.**
  - Risks severe latency and memory blowup on repos with large build directories.

---

## 5. Detailed Design

### 5.1 Panel Architecture Overview

```text
┌──────────────────────────────────────────────────────────┐
│ Commit                                            ⋮   —  │  Header (PANEL_HEADER_HEIGHT_PX, 1px bottom border)
├──────────────────────────────────────────────────────────┤
│ ↻  ↶  ⇄  ⬇  👁▾ │ ⊕  ↕  ⤫                               │  Action Toolbar (PANEL_TOOLBAR_HEIGHT_PX, NO bottom border)
│ ┌──────────────────────────────────────────────────────┐ │
│ │ ⌄ ☐ Changes  3 files                                 │ │  Selected-Active (#2E436E) / Selected-Inactive (#43454A)
│ └──────────────────────────────────────────────────────┘ │
│     ☐ [txt] .cron-lock  .mimocode                        │  Colored filename + muted parent path (NO trailing M/?)
│     ☐ [cfg] canal.properties  deployer/src/main/res...   │
│     ☐ [cls] CanalRocketMQProducer.java  connector/roc... │
│   ⌄ ☐ Unversioned Files  3 files                         │  Tri-state checkbox + muted count (no parens)
│     ☐ [md ] IDEA_RUNNING.md  canal-pri                   │
│     ☐ [md ] README_START.md  canal-pri                   │
│     ☐ [sh ] start-canal.bat  canal-pri                   │
│   [═══════════]                                          │  Horizontal + vertical Int UI scrollbars
├══════════════════════════════════════════════════════════┤  Draggable horizontal splitter (6px hit zone, 1px line)
│ ☐ Amend  last commit ⌄   🕒   ↻A ⌄                       │  Clean composer bar (no "N staged · 12/72" clutter)
│ ┌──────────────────────────────────────────────────────┐ │
│ │ add binlog                                           │ │  Resizable monospace IntTextArea (JetBrains Mono,
│ │                                                      │ │  subtle 72-col guide, flex-1 height)
│ │                                                      │ │
│ └──────────────────────────────────────────────────────┘ │
│ [ Commit ]  [ Commit and Push... ]                   ⚙   │  Primary + Secondary button + Commit Options popover
└──────────────────────────────────────────────────────────┘
```

### 5.2 Panel Header & `⋮` More Options Menu (Option A)

- **Default (`commit_panel_tab == 0 && self.shelves.is_empty()`):**
  - `IntPanelHeader::new(translate("changes.tab_commit"), p).active(pane_active).window_active(window_active)` in **single-title mode** (`Commit`, bold `text_bright` when focused / `text_primary` when unfocused).
- **Dynamic Shelf/Stash tabs:**
  - When `!self.shelves.is_empty()` or `self.commit_panel_tab != 0`, render lightweight header tabs for `Commit` + (`Shelf` if `!shelves.is_empty() || tab == 1`) + (`Stash` if `tab == 2`) so the user can return to `Commit` with one click while keeping the default empty-shelf view 1:1 with IDEA.
- **Trailing header actions:**
  1. `IntIconButton::new("btn-commit-more", "icons/ui/more-vertical.svg", p).toolbar().active(self.commit_more_menu_open)` — toggles the `⋮` popover (`commit-more-popover`, width `188px`, anchored top-right below the button):
     - `Commit` (checked when `tab == 0`)
     - `Shelf` (checked when `tab == 1`, shows count if `> 0`)
     - `Stash` (checked when `tab == 2`, shows count if `> 0`)
     - Hairline separator
     - `Shelve Changes...` (opens existing `PendingTextPrompt::ShelveChanges`)
     - `Stash Changes` (calls `action_stash`)
  2. Standard `on_collapse` (`minus.svg`, Hide).

### 5.3 Action Toolbar

Height: `p.s(PANEL_TOOLBAR_HEIGHT_PX as f32)`, horizontal padding: `p.s(PANEL_PADDING_X_PX as f32)`, gap: `p.s(TOOLBAR_ICON_GAP_PX as f32)`. **Remove `.border_b_1()`** so the toolbar merges seamlessly into the `island_bg` tree canvas, matching the screenshot.

| # | Control ID | Icon | Tooltip / Action | Enabled / State Rules |
|---|---|---|---|---|
| 1 | `btn-changes-refresh` | `icons/ui/refresh.svg` | Refresh (`reload_active_worktree_status`) | Always enabled when repo is open |
| 2 | `btn-changes-rollback` | `icons/ui/rollback.svg` | Rollback... (opens confirmation dialog for rollback targets) | Enabled when at least one rollbackable file is selected or checked (see target rules below); disabled otherwise |
| 3 | `btn-changes-diff-preview` | `icons/ui/diff.svg` | Show Diff (opens/focuses working diff for selected file, or first modified file if a group is selected) | Disabled when working tree has 0 files |
| 4 | `btn-changes-shelve` | `icons/ui/stash.svg` | Shelve Silently / Stash (opens `PendingTextPrompt::ShelveChanges` for checked files, or all tracked changes if none checked) | Disabled when tracked changes count is 0 |
| 5 | `btn-changes-view-options` | `icons/ui/eye.svg` (`.has_dropdown()`) | View Options — toggles View Options popover (`self.changes_view_options_open`) | Always enabled; `.active(self.changes_view_options_open)` |
| — | Vertical divider | — | `w(px(1.0)).h(p.s(14.0)).mx(p.s(4.0)).bg(rgb(t.hairline_border))` | — |
| 6 | `btn-changes-locate` | `icons/ui/locate.svg` | Select Opened File — selects & reveals the file from the active center `CenterTab::File(path)` or `CenterTab::Diff(WorkingFile(path))` in the tree | Enabled when active center tab corresponds to a file present in the changes list; disabled otherwise |
| 7 | `btn-changes-expand-all` | `icons/ui/expand-all.svg` | Expand All — expands `Changes`, `Unversioned Files`, `Ignored Files`, and clears `collapsed_change_dirs` | Always visible (even in flat mode) |
| 8 | `btn-changes-collapse-all` | `icons/ui/collapse-all.svg` | Collapse All — in tree mode collapses all directory keys first (if already all collapsed, collapses root groups); in flat mode collapses root groups | Always visible (even in flat mode) |

**Rollback target resolution & staged-aware semantics (`btn-changes-rollback`):**
- Resolve rollback targets from `changes_selected_node`:
  - `File(path)` -> single target (classifying its current `(staged, unstaged)` status)
  - `Dir { group, key }` -> all non-conflicted files in that subtree
  - `Group(Changes)` -> all tracked/staged non-conflicted files
  - `Group(Unversioned)` -> all untracked files
  - `None` or `Group(Ignored)` -> button disabled.
- **Git rollback execution rules (approved safe IDEA semantics):**
  - Tracked modified / staged / deleted / renamed files (`M `, ` M`, `MM`, `D `, ` D`, `R `, `C `): revert **both index and working tree** to `HEAD` via `git restore --source=HEAD --staged --worktree -- <paths>`.
  - Newly added staged files (`A `, not yet present in `HEAD`): **unstage only** via `git restore --staged -- <paths>`, returning them safely to `Unversioned Files` without deleting new work from disk.
  - Explicitly selected `Unversioned` files (via `File(untracked)` or `Group(Unversioned)`): delete from disk only after explicit destructive confirmation.
- **Confirmation dialog:** Always prompt via `IntModalDialog` (`PendingConfirm::DiscardFiles`) summarizing exact counts by effect (e.g., revert N tracked files to HEAD, unstage M newly added files, and/or permanently delete K untracked files) before mutating disk or index.

### 5.4 View Options Popover (`👁▾`)

Anchored directly beneath `btn-changes-view-options` via `IntDropdown::anchored_popover` (width `204px`, `OVERLAY_RADIUS_PX = 8`, `popover_surface`, `1px` `popup_border`, priority `3`):

- **Section label:** `Group By` (`11.5px`–`12px`, `text_muted`, non-interactive padding `px(8) py(4)`)
  - Row `Directory` (`btn-view-opt-group-dir`): leading `14px` checkmark slot (`check.svg` when `self.state.changes_tree_view == true`, blank spacer otherwise), label `Directory`, trailing muted shortcut hint (`Ctrl+Alt+P` on Windows / `⌥⌘P` on macOS). Clicking toggles `self.toggle_changes_tree_view(cx)` and closes popover.
- **Separator:** `1px` horizontal `hairline_border` with `my(p.s(4.0))`.
- **Section label:** `Show` (`12px`, `text_muted`)
  - Row `Ignored Files` (`btn-view-opt-show-ignored`): leading `14px` checkmark slot (`check.svg` when `self.state.changes_show_ignored == true`), label `Ignored Files`. Clicking toggles `self.state.changes_show_ignored`, persists `AppState`, triggers `reload_active_worktree_status(cx)`, and closes popover.

*(Note: Keyboard shortcut `Ctrl+Alt+P` / `Cmd+Alt+P` when Commit pane is focused also toggles `Directory` grouping.)*

### 5.5 Changes Tree Viewport

#### Selection Model
Introduce `ChangesSelection` on `GraftWindow`:
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangesGroupKind {
    Changes,
    Unversioned,
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangesSelection {
    Group(ChangesGroupKind),
    Dir { group: ChangesGroupKind, key: String },
    File(String),
}
```
- Clicking a group row selects `ChangesSelection::Group(...)` and toggles expansion only when clicking the chevron or double-clicking the row (matching IDEA, where clicking `Changes` highlights the blue row without unexpectedly collapsing it; clicking the `⌄` chevron immediately toggles expand/collapse!).
- Clicking a file row sets `changes_selected_node = Some(ChangesSelection::File(path))` AND updates `selected_file_path`, opening the working diff as today.
- Every selectable row (`Group`, `Dir`, `File`) renders `Selected-Active` (`t.selected_active`) when `pane_active` and `Selected-Inactive` (`t.selected_inactive`) when another pane or popover owns focus (matching Screenshots 1 & 2).

#### Group Rows
1. **`Changes`** (shown whenever `tracked_total > 0` or `untracked_count == 0 && total > 0`):
   - Leading: clickable `12px` chevron (`chevron-down.svg` / `chevron-right.svg`) + tri-state `IntCheckbox("chk-changes-all", header_check, p)`.
   - Label: `translate("changes.header")` (`Changes` / `更改`) in `FontWeight::SEMIBOLD`, `text_bright` when selected-active else `text_primary`.
   - Secondary count (inline, `gap(p.s(6.0))`, **no parentheses**): muted `text_muted` `format_file_count(tracked_total)` (`"1 file"` / `"3 files"` in EN; `"1 个文件"` / `"3 个文件"` in ZH-CN).
2. **`Unversioned Files`** (shown whenever `untracked_count > 0`):
   - Leading: clickable `12px` chevron + tri-state `IntCheckbox("chk-unversioned-all", CheckState::Unchecked, p)`.
     - Clicking the checkbox stages all visible untracked paths via `action_stage_paths(untracked_paths, cx)` (moving them cleanly into staged `Changes` on the ensuing Git status refresh).
   - Label: `translate("changes.unversioned")` (`Unversioned Files` / `未版本控制的文件`) in `FontWeight::NORMAL`, `text_primary`.
   - Secondary count: muted `format_file_count(untracked_count)` (no parentheses).
3. **`Ignored Files`** (shown only when `self.state.changes_show_ignored && ignored_count > 0`):
   - Collapsed by default (`ignored_group_expanded: false`).
   - Leading: clickable `12px` chevron (no checkbox — ignored files are read-only in Git staging).
   - Label: `translate("changes.ignored")` (`Ignored Files` / `已忽略的文件`) in `text_muted`.
   - Secondary count: muted `format_file_count(ignored_count)`.

#### File Rows
- Indented cleanly beneath their parent group (`pl(p.s(14.0))` at depth 0 inside a group, plus `14px` per nested `Dir` level in tree mode).
- Leading:
  - `IntCheckbox` (omitted for `Ignored` files) with tri-state `file_check_state(entry)` (clicking stages/unstages; `Conflicted` opens diff/merge).
  - **File-type SVG icon** (`IconSize::Sm`, resolved via `file_type_icon(file_name, p)` — see §5.9).
- Label: `file_name` colored by `git_status_color(entry, p)` (`git_modified`, `git_added`, `git_deleted`, `git_conflict`, `git_untracked`, or `text_muted` for `Ignored`).
- Secondary (shown in flat mode, i.e., `!tree_mode`): muted `parent_dir` (`12px`, `text_muted`), separated by `6px`.
- **Trailing status letter badge (`M`/`A`/`?`) REMOVED.** Attach a clean hover tooltip on each file row showing the full relative path + human-readable Git status (e.g., `"connector/rocketmq-connector/src/... — Modified"`).

#### Horizontal + Vertical Scrolling
- Replace `.overflow_y_scrollbar()` on `#changes-list-scroll` with `.overflow_scrollbar()`.
- Ensure inner rows use a container that allows natural horizontal width expansion (`min_w_full()`) without truncating secondary paths to `0px`, so long paths trigger the horizontal Int UI pill scrollbar at the bottom of the tree viewport (exactly as seen in Screenshots 1–3), while keeping `Selected-Active` row backgrounds spanning the full scrolled width.
- *Implementation note for builder:* Verify `IntListRow` allows an optional `.no_truncate_secondary()` mode (or horizontal-scroll-friendly layout where `label` and `secondary` do not clip inside an overflowing parent) so horizontal scrolling works cleanly without affecting other `IntListRow` consumers (Branches, Worktrees, etc.).

### 5.6 Resizable Horizontal Splitter

- Placed directly between the Changes Tree container (`flex_1().min_h_0()`) and the Commit Message Composer container (`h(p.s(composer_height_px))`).
- Uses a `6px`-tall hit area (`cursor_row_resize()`) containing a centered `1px` `island_border` hairline at rest; highlights to `2px` `accent` on hover or active drag.
- Dragging updates `self.state.commit_composer_height_px` live (clamped to `116..=380`, default `180`), and persists `AppState` on mouse-up.
- When the panel is short (e.g. small window height), clamp effective height dynamically to `min(stored, panel_height * 0.55)` so the Changes tree never collapses below `100px`.

### 5.7 Commit Message Composer

#### Composer Header Bar (`h(p.s(26.0))`, `px(p.s(PANEL_PADDING_X_PX))`)
Single clean horizontal row with left-aligned controls and empty right side:
1. **`Amend` checkbox (`chk-commit-amend`):** `IntCheckbox` with label `translate("changes.commit_amend")`, toggling `self.toggle_amend_commit(window, cx)`.
2. **`last commit ⌄` interactive link (`btn-commit-amend-target`):**
   - Styled as a compact `IntLink`-colored (`t.link`) clickable trigger with trailing `12px` `chevron-down.svg` (`t.text_secondary`).
   - Clicking opens an anchored popover (`commit-amend-target-popover`, width `272px`, placed above the button via `deferred` + `.occlude()`):
     - Header: `Recent Commits` (`11px`, `text_muted`).
     - Row 0 (HEAD): displays `HEAD · <short_oid>` + summary. Clicking enables `Amend` (if not already enabled) and loads HEAD's full commit message into the composer.
     - Rows 1..9 (recent commits): displays `<short_oid>` + summary. Clicking populates the composer with `fixup! <summary>` or copies the commit message? **Settled call:** Clicking an older commit copies its commit message into the composer (useful for consistent style/rewording) and shows a subtle secondary action / hover icon for `Amend HEAD` vs `Use Message`; only row 0 toggles `Amend` (since Git's `git commit --amend` always amends `HEAD`).
3. **`🕒` Commit Message History (`btn-commit-history`):**
   - `IntIconButton::new("btn-commit-history", "icons/ui/history.svg", p).compact().active(self.commit_history_open)` — **remove `.has_dropdown()`** to match IDEA's clean clock icon.
   - Opens the existing MRU commit history popover above the button.
4. **Commit Message Actions (`btn-commit-msg-actions`):**
   - Compact icon button (`icons/ui/wand.svg` or `icons/ui/edit.svg` + trailing small chevron, `.active(self.commit_msg_actions_open)`) matching the position of IDEA's fourth toolbar control (`↻A ⌄`).
   - Opens a compact popover (`commit-msg-actions-popover`, width `200px`) containing real actions:
     - `Insert Commit Template` (shown/enabled when `self.commit_template_text.is_some()`, disabled with muted hint when no repo template configured)
     - `Load Last Commit Message` (fetches HEAD `%B` into editor without forcing `Amend`)
     - `Clear Commit Message` (enabled when textarea is non-empty)

#### Commit Message Editor (`IntTextArea`)
- Extend `IntTextArea` in `crates/ui-shell/src/components/input.rs` with `.flex_fill()` (sets `.flex_1().min_h(p.s(64.0))` instead of a fixed `.h(p.s(height_px))`) so the editor expands smoothly with the draggable splitter.
- Always configure `.monospace(true).column_guide(72).focused(self.commit_input.focus_handle(cx).is_focused(window))`.
- Placeholder: `translate("changes.commit_placeholder")` (`Commit Message` / `提交信息`).
- **Removed:** the inline row of `Sign-off`, `GPG sign`, `No verify`, `Template` checkboxes beneath the textarea.

#### Hook Output Drawer
- Retain the existing collapsible `commit_hook_output` drawer below the footer (hidden unless a commit hook produced output or failed).

### 5.8 Bottom Action Bar & Commit Options Popover (`⚙`)

#### Footer Bar (`flex items_center justify_between gap(p.s(6.0))`)
- Left cluster (`gap(p.s(6.0))`):
  1. **`Commit` (`btn-commit-now`):**
     - `IntButton` with `IntButtonVariant::Primary` when `pane_active` (focused Commit panel, solid `#3574F0` as in Screenshot 1) and `IntButtonVariant::Secondary` when `!pane_active` (unfocused Commit panel, subtle outlined button as in Screenshot 2!).
     - Clicking invokes `action_commit_with_checks(false, window, cx)`.
  2. **`Commit and Push...` (`btn-commit-push`):**
     - Plain `IntButton` (`IntButtonVariant::Secondary`, **not** `IntSplitButton`), label `translate("changes.commit_and_push_ellipsis")` (`Commit and Push...` / `提交并推送...`).
     - Clicking invokes `action_commit_with_checks(true, window, cx)`.
     - **Post-commit behavior (approved IDEA parity):** On commit success when `open_push_after == true`, do **not** push directly to hardcoded `"origin"` inside the commit worker; instead, refresh status/log and open Graft's existing Push modal (`this.open_push_modal(cx)`) on the UI thread so the user can verify remote, branch, commits, force-with-lease, and tags before pushing.
- Right side:
  3. **`⚙` Commit Options (`btn-commit-options`):**
     - `IntIconButton::new("btn-commit-options", "icons/ui/settings.svg", p).toolbar().active(self.commit_options_open).tooltip(translate("changes.commit_options"))`.
     - Clicking toggles `self.commit_options_open` (closing other transient popovers) instead of opening global Settings.

#### Commit Options Popover (`commit-options-popover`)
Matches Screenshot 2's floating panel aesthetics and section-with-rule typography:
- **Overlay geometry:** Rendered as a top-level deferred overlay anchored just to the right of the Commit island (aligned near the bottom-right gear button and clamped inside window bounds, width `320px`, `max_h(p.s(460.0))`, `OVERLAY_RADIUS_PX = 8`, `bg(rgb(t.popover_surface))`, `border_1().border_color(rgb(t.popup_border))`, `.occlude()`, stopping mouse/scroll propagation, closing on outside click or `Esc`).
- **Section header pattern:** Reusable helper rendering `flex items_center gap(p.s(8.0))` with `12px` `text_secondary` title + `flex_1().h(px(1.0)).bg(rgb(t.hairline_border))`.
- **Content sections (padded `px(16) py(14)`, vertical section gap `14px`):**
  1. **`Git`**
     - `Author:` row (`flex items_center gap(p.s(8.0))`): label `Author:` (`13px`, `text_primary`) + `IntTextField::new("input-commit-author", p).compact().input(&self.commit_author_input)` (clearable when non-empty, placeholder `"Name <email>"`).
     - `IntCheckbox("chk-opt-signoff", ...)` — `Sign-off commit` (`self.commit_signoff`).
     - `IntCheckbox("chk-opt-gpg-sign", ...)` — `GPG sign commit` (`self.settings.commit_gpg_sign`, persisted).
     - `IntCheckbox("chk-opt-run-hooks", ...)` — `Run Git hooks` (checked when `!self.commit_no_verify`, unchecked sets `--no-verify`).
  2. **`Commit Checks`**
     - `IntCheckbox("chk-opt-check-todo", ...)` — `Check TODO in changed lines` (`self.settings.commit_check_todo`, persisted).
     - `IntCheckbox("chk-opt-check-line-len", ...)` — `Check commit message line length (72 chars)` (`self.settings.commit_check_line_length`, persisted).
  3. **Footer:**
     - `1px` top `hairline_border`, `pt(p.s(10.0))`, containing `IntLink::new("link-commit-open-settings", translate("changes.open_in_settings"), p)` (`Open in Settings...` / `在设置中打开...`) which closes the popover and calls `this.open_settings_at(SettingsCategory::Git, cx)`.
     - **Settings mirror (builder call):** Surface the three persisted commit options (`commit_gpg_sign`, `commit_check_todo`, `commit_check_line_length`) inside `SettingsCategory::Git` in `crates/app/src/views/overlays.rs`, wired through `SettingsDraft` (Apply / Cancel / Reset) so edits in either the `⚙` popover or Settings remain synchronized.

#### Pre-Commit Check Flow (`action_commit_with_checks`)
1. Validate non-empty message (unless `amend_commit`) and valid repo.
2. If `settings.commit_check_line_length` is enabled and subject line `> 72` chars, collect a warning item.
3. If `settings.commit_check_todo` is enabled, inspect staged diff added lines (fast async `git diff --cached -U0` capped at 1 MiB) for case-insensitive `TODO` or `FIXME` tokens; if found, collect a warning item with match count and first 3 file:line locations.
4. If any warnings exist, open `PendingConfirm::CommitCheckWarnings { also_push, warnings }` modal with `Review` (Cancel) and `Commit Anyway` (Primary) buttons. Otherwise proceed straight to `action_commit(also_push, window, cx)`.

### 5.9 Icons, Git Core, State & Localization

#### New `16×16` Int UI Icons (`assets/icons/ui/`)
All icons follow `INT_UI_DESIGN.md` §6 (`16×16` viewBox, `1px` uniform stroke, `stroke-linecap="round"`, `stroke-linejoin="round"`, `currentColor` or official semantic accent for file-type badges where appropriate):
- Toolbar icons:
  - `assets/icons/ui/eye.svg` (View Options)
  - `assets/icons/ui/locate.svg` (Select Opened File — crosshair circle)
- Curated file-type icons (`assets/icons/ui/files/`):
  - `code.svg` (`.rs`, `.go`, `.c`, `.cpp`, `.h`, `.py`, `.rb`, `.kt`, `.swift`, `.cs`, `.java` — or dedicated `java.svg`/`rust.svg` if desired; builder may start with 7 crisp distinct Int UI icons: `code.svg`, `class.svg`, `markdown.svg`, `config.svg`, `shell.svg`, `json.svg`, `text.svg` + `icons/ui/file.svg` default)
  - Extension/name mapping in `crates/app/src/views/changes.rs` (pure helper `file_type_icon_path(file_name: &str) -> &'static str`, unit-tested):
    - `.md`, `.mdx`, `.markdown` -> `icons/ui/files/markdown.svg`
    - `.properties`, `.toml`, `.yml`, `.yaml`, `.ini`, `.cfg`, `.conf`, `.env` -> `icons/ui/files/config.svg`
    - `.json`, `.jsonc`, `.xml` -> `icons/ui/files/json.svg`
    - `.sh`, `.bash`, `.zsh`, `.bat`, `.cmd`, `.ps1` -> `icons/ui/files/shell.svg`
    - `.java`, `.kt`, `.cs`, `.scala` -> `icons/ui/files/class.svg`
    - `.rs`, `.ts`, `.tsx`, `.js`, `.jsx`, `.py`, `.go`, `.c`, `.cpp`, `.h`, `.hpp`, `.css`, `.html`, `.sql` -> `icons/ui/files/code.svg`
    - `.txt`, `.lock`, `.gitignore`, `.gitattributes`, `LICENSE`, `NOTICE`, `.cron-lock` -> `icons/ui/files/text.svg`
    - fallback -> `icons/ui/file.svg`
- Register all new SVGs in `crates/app/src/assets.rs` if explicitly enumerated, or verify automatic `rust-embed` inclusion.

#### `crates/git-core` Changes
- `crates/git-core/src/ops.rs`:
  - Extend `CommitOptions` (change `Copy` -> `Clone` since it holds `Option<String>`):
    ```rust
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct CommitOptions {
        pub amend: bool,
        pub signoff: bool,
        pub no_verify: bool,
        pub gpg_sign: bool,
        pub author: Option<String>,
    }
    ```
  - In `commit_with_options_detailed`: if `let Some(author) = opts.author.as_deref().map(str::trim).filter(|s| !s.is_empty())`, push `"--author"`, `author`.
  - Add `scan_staged_todos(repo: &Path) -> Result<Vec<TodoMatch>>` scanning `git diff --cached -U0 --no-color` added lines (`+`, excluding `+++`) for `TODO`/`FIXME`, capped to `1 MiB` output and first `20` matches.
  - Add staged-aware `rollback_entries(repo: &Path, entries: &[RollbackTarget]) -> Result<RollbackSummary>`:
    - Splits targets into three buckets: tracked (`git restore --source=HEAD --staged --worktree -- <paths>`), newly added staged (`git restore --staged -- <paths>`), and explicitly confirmed untracked (remove file/dir safely within repo root).
    - Handles repositories with an unborn `HEAD` (initial commit) cleanly by treating staged `A ` files as unstage-only.
- `crates/git-core/src/pool.rs`:
  - Add `ChangeKind::Ignored`.
  - Add `status_entries_with_options(repo: &Path, include_ignored: bool) -> Result<Vec<FileStatusEntry>>` (existing `status_entries` delegates with `false`). When `include_ignored` is `true`, pass `--ignored=traditional`.
  - Update `parse_status_porcelain_z` to recognize `x == '!' && y == '!'` as `(None, Some(ChangeKind::Ignored), None)`.

#### State & Settings (`crates/app/src/config.rs` & `workbench.rs`)
- `AppState` (persisted workspace UI state, `#[serde(default = ...)]` backward-compatible):
  - `commit_composer_height_px: u32` (default `180`, clamped `116..=380`)
  - `changes_show_ignored: bool` (default `false`)
- `AppSettings` (persisted user preferences, `#[serde(default)]`):
  - `commit_check_todo: bool` (default `false`)
  - `commit_check_line_length: bool` (default `false`)
- `GraftWindow` transient state:
  - `changes_selected_node: Option<ChangesSelection>`
  - `ignored_group_expanded: bool` (default `false`)
  - `commit_more_menu_open: bool`
  - `changes_view_options_open: bool`
  - `commit_amend_target_open: bool`
  - `commit_msg_actions_open: bool`
  - `commit_options_open: bool`
  - `commit_author_input: Entity<InputState>`
  - `commit_composer_drag_start: Option<(f32, u32)>` (for smooth splitter drag)
  - Update `close_transient_popovers()` to dismiss all five new popovers on outside click / `Esc`.

#### Localization Keys (`locales/en.yml` & `locales/zh-CN.yml`)
Add matching EN / ZH-CN keys for:
- `changes.files_count_one`, `changes.files_count_other` (`"{n} file"` / `"{n} files"` vs `"{n} 个文件"`)
- `changes.ignored` (`Ignored Files` / `已忽略的文件`)
- `changes.view_options`, `changes.group_by`, `changes.group_by_directory`, `changes.show_section`, `changes.show_ignored`
- `changes.locate_opened_file`, `changes.shelve_or_stash`, `changes.more_options`
- `changes.last_commit`, `changes.recent_commits`, `changes.use_commit_message`, `changes.load_last_commit_message`, `changes.clear_commit_message`, `changes.message_actions`
- `changes.commit_and_push_ellipsis` (`Commit and Push...` / `提交并推送...`)
- `changes.commit_options`, `changes.opt_section_git`, `changes.opt_author`, `changes.opt_author_placeholder`, `changes.opt_run_hooks`, `changes.opt_section_checks`, `changes.opt_check_todo`, `changes.opt_check_line_length`, `changes.open_in_settings`
- `changes.commit_checks_title`, `changes.commit_anyway`, `changes.review_changes`, `changes.check_todo_warning`, `changes.check_line_length_warning`

---

## 6. Verification & Testing Strategy

1. **Unit Tests (L1):**
   - `crates/git-core/src/ops.rs`: `CommitOptions.author` builds `--author` flag; `scan_staged_todos` detects `TODO`/`FIXME` in added lines only (ignores removed/context lines); `rollback_entries` reverts `M `/` M`/`MM` to `HEAD`, unstages `A ` back to untracked without deleting from disk, and removes explicitly confirmed untracked files.
   - `crates/git-core/src/pool.rs`: `parse_status_porcelain_z` parses `!!` entries into `ChangeKind::Ignored` without affecting tracked/untracked counts.
   - `crates/app/src/views/changes.rs`: `file_type_icon_path` mapping, `ChangesSelection` rollback target resolution, `format_file_count` EN/ZH-CN formatting, and `AppState` backward-compatible deserialization with new defaults.
2. **Static Safety & Lint Gates:**
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
   - `python scripts/check-i18n.py`
   - `cargo test --workspace --all-features` (including `ui_and_gpui_safety_guardrails`)
3. **Real Pointer-Driven L3 Verification (`--verify-ui`):**
   - Extend `crates/app/src/ui_verify.rs` with pointer sweeps (`MouseMove`, `MouseDown`, `MouseUp`, `ScrollWheel`) over:
     - `⋮` More Options popover -> switch to `Shelf` -> switch to `Stash` -> return to `Commit`.
     - `👁▾` View Options popover -> toggle `Directory` grouping -> toggle `Ignored Files` -> verify `Ignored Files` group appears & collapses cleanly.
     - `Changes` and `Unversioned Files` group selection (`Selected-Active` vs `Selected-Inactive`) and `Unversioned Files` tri-state checkbox staging.
     - `Rollback` toolbar button -> confirm modal opens & cancels cleanly.
     - Horizontal splitter drag -> verify `commit_composer_height_px` updates and clamps safely.
     - `last commit ⌄` popover, `🕒` history popover, and `⚙` Commit Options popover (typing in `Author:`, toggling checkboxes, clicking `Open in Settings...`).
     - Verify `--smoke-test` and UI capture screenshots in both Dark and Light themes.

---

## 7. Left to the Builder

- Exact SVG path geometry for the `16×16` `eye.svg`, `locate.svg`, and `assets/icons/ui/files/*.svg` icons (must adhere to `INT_UI_DESIGN.md` §6 `1px` stroke grid).
- Exact popover pixel anchoring math and viewport-clamping offsets (reusing existing `clamp_overlay_pos` helpers in `crates/app/src/views/overlays.rs`).
- Choosing whether `CommitOptions` popover's `Author:` field keeps its value across failed commits and clears on successful commit (recommended: clear on successful commit and repo switch).
- Updating any existing `ui_verify.rs` element-ID assertions that previously targeted removed inline checkboxes (`chk-commit-signoff`, etc.) or `IntSplitButton` segments.
