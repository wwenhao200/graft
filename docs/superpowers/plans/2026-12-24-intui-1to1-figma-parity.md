# Graft 1:1 IntelliJ Islands (Int UI & Int UI Icons) Fidelity Plan

> **Status:** Baseline Locked to **IntelliJ Islands (Dark & Light)** -> Ready for Direct Local Task-by-Task Execution (No GitHub Issues).
> **Design Authority:** `INT_UI_DESIGN.md`, **JetBrains Int UI Kit (Figma Community)**, **JetBrains Int UI Icons (Figma Community)**, and upstream **JetBrains Jewel / IntelliJ Platform** specifications.
> **Target Platforms:** Windows 11 & macOS (Linux deferred).

---

## Global Constraints & Engineering Rules

- **Repo Language & License:** Apache-2.0. All repo docs, code comments, and commits MUST be in **English** (app UI hot-switches `en` + `zh-CN`, verified by `python scripts/check-i18n.py`).
- **Typography:** Keep bundled SIL OFL-1.1 `Inter` + `JetBrains Mono` (`assets/fonts/`). Never bundle proprietary `JetBrains Sans`.
- **Single Source of Truth:** Zero dual-track drift between `INT_UI_DESIGN.md`, `themes/int-ui-{dark,light}.json`, `crates/theme-intui/src/lib.rs`, `crates/ui-shell/src/lib.rs`, and `crates/app/src/views/`.
- **Local Plan-Driven Continuous Workflow (No GitHub Issues):**
  1. Execute strictly task-by-task directly from this local plan document (do **not** create GitHub Issues).
  2. After each task run a full review/cleanup pass (`cargo fmt --check`, `cargo clippy --all-targets`, `cargo test`, `python scripts/check-i18n.py`, dead-code & edge-case audit).
  3. Commit review fixes as normal follow-up commits (`fix:` / `refactor:`); **never** amend or rewrite pushed history.
- **Resource Budget:** Idle CPU `< 0.5%` (zero unconditional polling), RSS `< 100 MB`, zero `.graft/` or `.idea/` files in user repos.

---

## Locked Visual Baseline: IntelliJ Islands (Dark & Light)

| Category | Islands Dark | Islands Light | Rule |
| :--- | :--- | :--- | :--- |
| **Outer Frame / Toolbar / Stripes / Status Bar** | `#2B2D30` | `#EEF0F4` | Continuous frame background; no double borders around stripes |
| **Island Interior (`island_bg`)** | `#191A1C` | `#FFFFFF` | `10px` radius, `3px` outer pad (`6px` inter-island gap), `shadow: false` |
| **Island Border (Resting / Focused)** | `#323438` / `#454A54` | `#D5D8E0` / `#AEB9CE` | `1px` perimeter stroke highlighting the focused island |
| **Island Header & Pill Tabs** | `36px` bar; active focused `#24334C` (border `#3E5E94`), active unfocused `#26282E` (border `#3D4047`) | `36px` bar; active focused `#E5EEFF` (border `#8CB3F6`), active unfocused `#F2F4F8` (border `#D0D4DE`) | `24px`-tall `6px`-radius pill tabs; retired Classic `2px` underline |
| **Chrome Heights / Widths** | Toolbar `40px`, Stripes `40px` (`32×32px` btn, `6px` radius, `20×20` icon), Status Bar `26px` | Same | Exact parity with IntelliJ Islands frame proportions |
| **Controls & Radii** | Buttons/Inputs/Dropdowns `28px` (`24px` compact), `4px` radius; Checkbox `16×16` (`3px` radius); Popovers/Dialogs `8px` radius | Same | Zero `5px` / `6px` input drift; Focus Ring uses outer `2px` halo (no border-width jitter) |

---

## Codebase Gap Audit Matrix (Verified File-by-File)

| Area | Current Codebase State | 1:1 Islands Target | Target Files |
| :--- | :--- | :--- | :--- |
| **Theme & Tokens** | `IntUiPalette::from_theme` ignores JSON colors; `int-ui-dark.json` (`#BCBEC4`, `#467FF2`) drifts from `IntUiTokens` (`#DFE1E5`, `#366ACE`); `GitThemeExt` Light drifts from `IntUiTokens` Light | Canonical `PaletteRamp` (`Gray1..14`, `Blue1..11`, etc.) as sole source; JSON & Rust tokens 100% synced; `from_theme` reads JSON overrides | `themes/int-ui-{dark,light}.json`, `crates/theme-intui/src/lib.rs`, `crates/ui-shell/src/components/palette.rs` |
| **Icons** | 33/40 SVGs official JetBrains `expui`; 7 custom (`check`, `moon`, `sun`, `auto`, `agent`, `worktree`, `graft-mark`); no `20×20` stripe icons; arbitrary `11/12.5/13/15px` sizes | Official `expui` for `check/moon/sun/auto`; pixel-grid redraw for `agent/worktree`; `assets/icons/ui/stripe/*_20x20.svg`; strict `IconSize` enum (`12/14/16/20px`) | `assets/icons/ui/*.svg`, `assets/icons/ui/stripe/*.svg`, `crates/app/src/assets.rs`, `crates/app/src/views/*.rs` |
| **Checkbox & Button** | `CHECKBOX_RADIUS_PX = 2` vs `.max(3)`; `.border_2()` focus causes `1px` layout shift; `disabled` drops checked state; no dual-ring focus; no `IntSplitButton` / `IntLink` | `3px` radius constant; outer `2px` focus shadow (zero shift); muted disabled-checked fill; `8×2px` indeterminate bar; dual-ring primary focus; `IntSplitButton` & `IntLink` | `crates/ui-shell/src/components/{checkbox,button,mod}.rs` |
| **Missing Controls** | Raw `gpui_kit::Input`/`Textarea` with ad-hoc `5px`/`6px` wrappers; no Dropdown, ContextMenu, Banner, Toast, or Int UI Scrollbar | `IntTextField`, `IntTextArea`, `IntDropdown`, `IntContextMenu`, `IntBanner`, `IntToast`, Int UI overlay `Scrollbar` | `crates/ui-shell/src/components/*.rs` |
| **Panel Headers** | `IntPanelHeader` docstring says `32px` + underline, renders `36px` pill; `changes.rs`, `diff.rs`, `workbench.rs` hand-roll separate headers | Single unified multi-tab `IntPanelHeader` (`36px`, Islands pill tabs, active/inactive focus states, collapse button) reused everywhere | `crates/ui-shell/src/components/panel_header.rs`, `changes.rs`, `diff.rs`, `workbench.rs` |
| **Toolbar & Stripes** | Toolbar `38px`, VCS icons miss `.toolbar()`, `btn-locale` is `24px` text button; Stripes `38px` with `30px` buttons & `16px` icons, no group divider | Toolbar `40px` with uniform `.toolbar()` buttons & aligned locale control; Stripes `40px` with `32×32px` buttons, `20×20` icons, `16×1px` divider, cutout badge dots | `crates/app/src/views/{toolbar,stripes}.rs`, `crates/ui-shell/src/lib.rs` |
| **Commit Panel** | Static `chevron-down` on `Changes` / `Unversioned Files`; no Flat/Tree toggle; `6px` rounded textarea; no 72-col guide or message history | Collapsible groups; Flat vs. Directory Tree toggle; `IntTextArea` (`4px` radius + 72-col guide + history dropdown); `IntSplitButton` for `Commit and Push` | `crates/app/src/views/changes.rs`, `crates/app/src/workbench.rs` |
| **Git Log** | Hardcoded columns (`92/40/58px`); `.take(2)` silently drops refs; `5px` filter input without focus ring | Resizable columns; `IntTextField` + `IntDropdown` filter chips; `+N` ref overflow badge with full list tooltip/popover; refined DAG geometry | `crates/app/src/views/commit_log.rs`, `crates/app/src/workbench.rs` |
| **Diff & Merge** | Hand-rolled headers & mixed icon sizes; overview/gutter spacing slight drift | `IntPanelHeader` + `.toolbar()` buttons; `DiffDrawUtil`-calibrated gutter, inline word-diff alpha, and overview marker alignment | `crates/app/src/views/{diff,merge}.rs` |
| **Overlays & Welcome** | Search Everywhere uses titled `IntModalDialog`; Settings is single-column SegmentedControl list; Welcome is single-column and uses `git_deleted` gray for errors | Frameless tabbed Search Everywhere + bottom Advertiser; two-column Settings (`Cancel/Apply/OK`); two-column IntelliJ Welcome + `IntBanner::error` | `crates/app/src/views/{overlays,welcome,toolbar}.rs` |

---

## Detailed Issue-by-Issue Execution Plan (14 Issues)

### Phase 1: Design Tokens & Single Source of Truth

#### Issue #1 — `feat(theme): unify IntelliJ Islands color ramps and single-source theme tokens`
- **Labels:** `ui`, `int-ui`, `phase-1`
- **Files:**
  - `themes/int-ui-dark.json`
  - `themes/int-ui-light.json`
  - `crates/theme-intui/src/lib.rs`
  - `crates/ui-shell/src/components/palette.rs`
  - `crates/app/src/app_theme.rs`
- **Detailed Implementation:**
  1. Add `pub struct PaletteRamp` in `crates/theme-intui/src/lib.rs` encoding `gray1..gray14`, `blue4..blue6`, `green`, `red`, `yellow`, `orange`, `purple`, `teal` for `IntUiMode::Dark` and `IntUiMode::Light` matching `INT_UI_DESIGN.md` §3.
  2. Refactor `IntUiTokens::for_mode` and `GitThemeExt::for_mode` to derive every token from `PaletteRamp` (eliminating Light `git_added`/`git_modified` drift and Dark `text_primary`/`accent_hover` drift).
  3. Add new semantic tokens to `IntUiTokens`:
     - `focus_ring_inner: u32` (inner separator ring for Primary/Danger dual-ring focus: `#191A1C` Dark / `#FFFFFF` Light)
     - `disabled_accent_bg: u32` (`#2B3B59` Dark / `#B5CEF9` Light — for Disabled + Checked/Indeterminate checkboxes)
     - `banner_info_bg/border`, `banner_warn_bg/border`, `banner_error_bg/border`, `banner_success_bg/border`
     - `column_guide: u32` (`#2E3036` Dark / `#EBECF0` Light — for Commit 72-col guide)
  4. Update `themes/int-ui-dark.json` and `themes/int-ui-light.json` to match Islands surfaces (`background: #2B2D30` / `#EEF0F4`, `editor.background: #191A1C` / `#FFFFFF`, `foreground: #DFE1E5` / `#000000`, `radius: 4`, `radius.lg: 8`, `primary.hover.background: #366ACE` / `#3369D6`).
  5. Update `IntUiPalette::from_theme` to respect loaded `Theme` font sizes/families and verify parity against `IntUiTokens` in tests.
- **Acceptance Criteria & Verification:**
  - `cargo test -p graft-theme-intui -p graft-app` passes new assertions verifying zero hex mismatch between `themes/int-ui-*.json`, `IntUiTokens`, and `GitThemeExt`.
  - `cargo fmt --check && cargo clippy --all-targets`.

---

### Phase 2: Int UI Icons 1:1 Pixel-Grid Alignment

#### Issue #2 — `feat(icons): replace 6 custom SVGs with JetBrains expUI assets and add 20x20 stripe icons`
- **Labels:** `ui`, `icons`, `phase-2`
- **Files:**
  - `assets/icons/ui/{check,moon,sun,auto,agent,worktree}.svg`
  - `assets/icons/ui/stripe/{commit,worktree,branch,agent,git_log,console,reflog,diff,terminal}_20x20.svg`
  - `crates/app/src/assets.rs`
  - `NOTICE` (verify JetBrains Apache-2.0 icon attribution)
- **Detailed Implementation:**
  1. Replace `check.svg`, `moon.svg`, `sun.svg`, `auto.svg` with clean `16×16` Apache-2.0 JetBrains `expui` geometry (`stroke="currentColor"`, `stroke-width="1"`, `stroke-linecap="round"`, `stroke-linejoin="round"`).
  2. Redraw `agent.svg` and `worktree.svg` on strict `16×16` Int UI grid (`2px` outer safe margin, `1px` uniform stroke, `0.5` pixel-aligned orthogonal paths). Keep `graft-mark.svg` intact.
  3. Add `20×20` Tool Window Stripe icons under `assets/icons/ui/stripe/` (`viewBox="0 0 20 20"`, `1.2px`/`1px` Int UI 20px-grid stroke weight, `currentColor`) and register all entries in `ICON_ENTRIES` in `crates/app/src/assets.rs`.
- **Acceptance Criteria & Verification:**
  - Unit test in `crates/app/src/assets.rs` validates every SVG in `ICON_ENTRIES` loads non-empty, has `viewBox="0 0 16 16"` (or `0 0 20 20` for `stripe/`), and uses `currentColor`.

#### Issue #3 — `refactor(ui): enforce pixel-grid IconSize enum across ui-shell and views`
- **Labels:** `ui`, `icons`, `phase-2`
- **Files:**
  - `crates/ui-shell/src/components/palette.rs`
  - `crates/ui-shell/src/components/*.rs`
  - `crates/app/src/views/*.rs`
- **Detailed Implementation:**
  1. Define `pub enum IconSize { Xs, Sm, Md, Lg }` (`12.0`, `14.0`, `16.0`, `20.0`) and `pub fn icon_svg_sized(path: &'static str, size: IconSize, color: u32) -> Svg` (deprecating/replacing raw `f32` `icon_svg` calls).
  2. Migrate all views (`toolbar.rs`, `stripes.rs`, `changes.rs`, `commit_log.rs`, `diff.rs`, `merge.rs`, `branches.rs`, `worktrees.rs`, `agents.rs`, `bottom_panels.rs`, `overlays.rs`, `welcome.rs`) so zero `11.0`, `12.5`, `13.0`, or `15.0` px icon calls remain.
- **Acceptance Criteria & Verification:**
  - `rg "icon_svg\(" crates/` confirms zero raw fractional/non-grid icon sizes.
  - `cargo clippy --all-targets && cargo test`.

---

### Phase 3: `crates/ui-shell` 1:1 Component Library

#### Issue #4 — `feat(ui-shell): fix IntCheckbox and IntButton 7-state focus rings and add IntSplitButton / IntLink`
- **Labels:** `ui`, `components`, `phase-3`
- **Files:**
  - `crates/ui-shell/src/lib.rs`
  - `crates/ui-shell/src/components/{checkbox,button,mod}.rs`
- **Detailed Implementation:**
  1. `crates/ui-shell/src/lib.rs`: update `CHECKBOX_RADIUS_PX = 3`.
  2. `IntCheckbox`:
     - Replace `.border_2()` focus styling with an outer `BoxShadow` (`spread_radius: px(2.0)`, `blur_radius: px(0.0)`, `color: rgb(t.focus_ring)`) so checkbox dimensions stay fixed at `16×16px` with zero jitter.
     - Style `Disabled + Checked` / `Disabled + Indeterminate` using `t.disabled_accent_bg` + `t.disabled_fg` checkmark/dash.
     - Render `CheckState::Indeterminate` as a centered `8×2px` `rounded(px(1.0))` bar instead of a `12px` SVG.
     - Add explicit `Pressed` background/border state.
  3. `IntButton`:
     - Replace `.border_2()` focus with outer `2px` `BoxShadow` focus ring; for `Primary` and `Danger` add `1px` `t.focus_ring_inner` inner ring (JetBrains dual-ring focus).
     - Add `IntSplitButton` (primary button segment + `1px` vertical divider + `22px` chevron trigger segment, `4px` outer radius).
     - Add `IntLink` (`13px`, `t.link` / hover underline, external icon option, focus ring).
- **Acceptance Criteria & Verification:**
  - Unit tests for `IntCheckbox` state matrix, `IntSplitButton` builder, and `IntLink`.
  - Visual check in `--ui-capture` confirms zero shift on focus.

#### Issue #5 — `feat(ui-shell): add IntTextField, IntTextArea, IntDropdown, IntContextMenu, IntBanner, IntToast, and Int UI Scrollbar`
- **Labels:** `ui`, `components`, `phase-3`
- **Files:**
  - `crates/ui-shell/src/components/{input,dropdown,context_menu,banner,toast,mod}.rs`
  - `themes/int-ui-{dark,light}.json` (scrollbar tokens)
- **Detailed Implementation:**
  1. `IntTextField`: `28px` height (`24px` compact), `4px` radius, `t.island_bg` fill, `1px` `t.control_border`, outer `2px` Focus Ring when focused, `t.danger` border + validation error tooltip when invalid, optional leading icon and trailing clear button.
  2. `IntTextArea`: `4px` radius wrapper around `Textarea`, Focus Ring support, optional `72`-char vertical column guide overlay (`t.column_guide`).
  3. `IntDropdown`: `28px` height (`24px` compact), `4px` radius, selected label + `IconSize::Xs` `chevron-down`, click opens `8px`-radius `IntPopoverCard` menu with `IntListRow` items and checkmark on selected item.
  4. `IntContextMenu`: `8px` radius, `t.popover_surface`, `1px` `t.popup_border`, `overlay_shadow()`, `24px` rows (`16px` icon gutter, label, right-aligned mono shortcut, disabled state, `1px` horizontal separators).
  5. `IntBanner`: `Info`, `Warning`, `Error`, `Success` inline notification bars (`6px` radius, `1px` semantic border, tinted semantic bg, `16px` status icon, message, optional action link/close).
  6. `IntToast`: bottom-right floating notification balloon (`8px` radius, `overlay_shadow()`, icon + title + body + dismiss).
  7. Refine scrollbar theme colors (`8px` overlay track, rounded thumb, hover opacity increase).
- **Acceptance Criteria & Verification:**
  - Unit tests in `graft-ui-shell` covering validation state, dropdown selection, banner variants, and menu item builders.

#### Issue #6 — `refactor(ui-shell): standardize Islands geometry constants and unify multi-tab IntPanelHeader`
- **Labels:** `ui`, `components`, `phase-3`
- **Files:**
  - `crates/ui-shell/src/lib.rs`
  - `crates/ui-shell/src/components/{panel_header,overlay}.rs`
  - `crates/app/src/views/{changes,branches,worktrees,agents,diff}.rs`
  - `crates/app/src/workbench.rs`
- **Detailed Implementation:**
  1. Update geometry constants in `crates/ui-shell/src/lib.rs`:
     - `TOOLBAR_HEIGHT_PX = 40`
     - `STRIPE_WIDTH_PX = 40`
     - `PANEL_HEADER_HEIGHT_PX = 36`
     - `STATUS_BAR_HEIGHT_PX = 26`
     - `CHECKBOX_RADIUS_PX = 3`
     - `CONTROL_RADIUS_PX = 4`
     - `OVERLAY_RADIUS_PX = 8` (remove `+ 2` hack in `overlay.rs`)
     - `ISLAND_RADIUS_PX = 10`
  2. Extend `IntPanelHeader` to support:
     - Optional leading tool-window title (e.g., `"Git"` in Bottom Dock)
     - 1..N clickable Islands pill tabs (`24px` high, `6px` radius, `island_tab_active_bg/border` when focused vs. `island_tab_bg/border` when unfocused, hover fill on inactive tabs)
     - Optional count badge, trailing toolbar actions, and standard collapse (`minus.svg`) button.
  3. Replace custom header blocks in `changes.rs`, `diff.rs`, and `workbench.rs::render_bottom_dock_panel` with `IntPanelHeader`.
- **Acceptance Criteria & Verification:**
  - All docked islands render identical `36px` headers and pill tab transitions; `cargo test` passes.

---

### Phase 4: Window Chrome 1:1 Calibration

#### Issue #7 — `feat(chrome): calibrate 40px Main Toolbar and 40px Tool Window Stripes to IntelliJ Islands`
- **Labels:** `ui`, `chrome`, `phase-4`
- **Files:**
  - `crates/app/src/views/toolbar.rs`
  - `crates/app/src/views/stripes.rs`
  - `crates/ui-shell/src/components/button.rs`
- **Detailed Implementation:**
  1. `toolbar.rs`:
     - Render at `TOOLBAR_HEIGHT_PX` (`40px`).
     - Apply `.toolbar()` (`28×28px` target, `16×16` icon, `6px` radius in Main Toolbar) uniformly to Pull/Commit/Push/Fetch/Stash/Refresh/Dock/Search/Theme/Settings.
     - Replace the `24px` text `btn-locale` button with an aligned toolbar icon button (tooltip + compact locale popover or `EN`/`中` badge) matching neighbor heights.
     - Verify left padding aligns brand squircle over the `40px` Left Stripe on Windows and respects traffic-light insets on macOS.
  2. `stripes.rs` & `IntIconButton::stripe_style()`:
     - Set stripe width to `40px`; button size `32×32px`, `6px` radius, `IconSize::Lg` (`20×20px`) using `icons/ui/stripe/*_20x20.svg`.
     - Add centered `16×1px` horizontal divider (`t.stripe_separator`) separating upper tool windows from lower bottom-dock triggers.
     - Style notification dots (`6px` circle) with a `1.5px` ring in `t.island_frame_bg` (or active button bg) for crisp Islands cutout legibility.
- **Acceptance Criteria & Verification:**
  - `--ui-capture` verifies toolbar alignment, stripe proportions, and active/selected-inactive stripe states in Dark & Light.

#### Issue #8 — `feat(chrome): refine 26px Status Bar widgets and inline sync progress indicator`
- **Labels:** `ui`, `chrome`, `phase-4`
- **Files:**
  - `crates/app/src/views/stripes.rs`
  - `crates/app/src/workbench.rs`
- **Detailed Implementation:**
  1. Set Status Bar height to `STATUS_BAR_HEIGHT_PX` (`26px`) with interactive hover pills (`rounded(px(4.0))`, `hover_surface`) on breadcrumb, branch, worktree count, agent counters, and density indicator.
  2. Render an inline Int UI progress track (`96×3px`, `t.accent` bar over `t.hover_surface`) alongside the status message when `self.is_loading || self.shell.status.is_syncing`.
- **Acceptance Criteria & Verification:**
  - Clicking status bar widgets opens the corresponding panel/popover; progress bar renders cleanly without shifting right-aligned widgets.

---

### Phase 5: Core Views 1:1 Fidelity

#### Issue #9 — `feat(commit): collapsible groups, Flat/Tree toggle, 72-col composer, and Split Commit button`
- **Labels:** `ui`, `views`, `phase-5`
- **Files:**
  - `crates/app/src/views/changes.rs`
  - `crates/app/src/workbench.rs`
  - `crates/app/src/config.rs`
  - `locales/{en,zh-CN}.yml`
- **Commit Tree View Exact Layout & Dimensions:**
  - **Panel Header (`36px`):** Uses unified `IntPanelHeader` with Islands pill tabs (`Commit | Worktrees | Branches`) and trailing collapse button.
  - **Secondary Action Toolbar (`34px`, `px: 8px`, `gap: 2px`, `border_b_1` `t.hairline_border` when scrolled):**
    - Left cluster (`.toolbar()` `26×26px` buttons, `IconSize::Md`): `Refresh`, `Rollback`, `Shelf/Stash`, `Show Diff`, `1px` vertical divider (`16px` tall), `Group by Directory` toggle button (`active(self.changes_tree_view)`), `Expand All` / `Collapse All` (visible only in Tree mode).
  - **Collapsible Root Groups (`24px` row height, `px: 6px`, `rounded(px(4.0))`, `hover: t.hover_surface`):**
    - `Changes (N)`: `12px` `chevron-down`/`chevron-right` + tri-state `IntCheckbox` (Unchecked / Indeterminate / Checked across tracked files) + `13px` Medium label (`t.text_primary`) + muted count `N files` (`12px` `t.text_muted`).
    - `Unversioned Files (M)`: `12px` `chevron-down`/`chevron-right` + tri-state `IntCheckbox` (stage/unstage all untracked) + `13px` Medium label (`t.text_secondary`) + muted count.
  - **Directory Tree Mode (`changes_tree_view == true`):**
    - **Path Compaction (IntelliJ Middle-Package Compression):** Collapse single-child intermediate directory chains (e.g., `crates/app/src/views` renders as one node `"crates/app/src/views"` instead of 4 redundant nested rows).
    - **Indentation Geometry:** Strict `16px` per depth level (`pl = 8 + depth * 16` px); each row is `24px` (default) / `22px` (compact).
    - **Folder Node Row:** `12px` collapse chevron + tri-state `IntCheckbox` (computed from all descendant files; clicking stages/unstages the entire subtree excluding `Conflicted` files) + `IconSize::Sm` (`14px`) folder icon (`t.icon_default`) + `13px` folder segment (`t.text_primary`) + muted descendant count (`11.5px` `t.text_muted`).
    - **File Leaf Row:** `16px` spacer (aligned with chevron column) + tri-state `IntCheckbox` + `IconSize::Sm` (`14px`) `file.svg` tinted by Git status + `13px` filename (`git_status_color`) + hover actions (`Diff`, `Rollback`) + trailing `11px` mono status code (`M`/`A`/`D`/`?`/`U`). In **Flat Mode**, show muted parent dir right after filename (`12px` `t.text_muted`); in **Tree Mode**, omit redundant parent dir.
  - **Bottom Commit Composer (`border_t_1` `t.island_border`, `px: 10px`, `pt: 8px`, `pb: 10px`, `gap: 8px`):**
    - Top meta strip (`22px`): left `Amend` `IntCheckbox`; right staged count (`N staged`) + `72`-char subject counter (`subject_len/72`, warning amber > 72) + `22×22px` `Commit Message History` icon button (`history.svg`, opens `320px`-wide `IntPopoverCard` of last 15 commit messages; click inserts into composer).
    - Message editor: `IntTextArea` (`h: 88px`, `4px` radius, Focus Ring, `JetBrains Mono` `13px`, subtle `1px` vertical `t.column_guide` line at column `72`).
    - Action row (`28px` buttons, `gap: 8px`): `IntButton::Primary` (`Commit`, `min-w: 72px`) + `IntSplitButton` (`Commit and Push ▾`, dropdown menu: `Commit and Push`, `Amend and Push`) + trailing `26×26px` commit options gear icon.
- **Commit Tree Keyboard Interaction:**
  - `ArrowUp` / `ArrowDown` moves file/folder selection (respecting collapsed subtrees); `ArrowRight` expands collapsed folder or enters first child; `ArrowLeft` collapses expanded folder or jumps to parent folder.
  - `Space` toggles staging checkbox for the selected file or entire folder subtree.
  - `Enter` / `Cmd+D` / `Ctrl+D` opens Diff for the selected file.
  - `Cmd+K` / `Ctrl+K` focuses the Commit Message composer; `Cmd+Enter` / `Ctrl+Enter` inside composer triggers `Commit`; `Cmd+Shift+Enter` / `Ctrl+Shift+Enter` triggers `Commit and Push`.
- **Acceptance Criteria & Verification:**
  - Unit tests for directory tree builder, single-child path compaction, subtree tri-state checkbox aggregation, and collapse state persistence.
  - `--ui-capture` Commit Flat & Tree scenarios in Dark/Light; `python scripts/check-i18n.py` passes.

#### Issue #10 — `feat(git-log): resizable table columns, IntDropdown filters, and +N ref pill overflow`
- **Labels:** `ui`, `views`, `phase-5`
- **Files:**
  - `crates/app/src/views/commit_log.rs`
  - `crates/app/src/workbench.rs`
  - `crates/app/src/config.rs`
  - `locales/{en,zh-CN}.yml`
- **Git Log Exact Layout & Resizable Columns Specification:**
  - **Filter Toolbar (`36px` height, `px: 8px`, `gap: 6px`, `border_b_1` `t.island_border`):**
    - `IntTextField` (`w: 220px`, `h: 24px` compact, `4px` radius, `search.svg`, Focus Ring, clearable) for message/author/hash filtering.
    - `IntDropdown` filter chips (`h: 24px`, `4px` radius): `Branch` (`All | Current Branch | HEAD`) and `Author` (`All Authors` + distinct authors from loaded commits), plus a `Clear Filters` `IntLink` when any filter is active.
  - **Table Column Header (`26px` height, `px: 10px`, `bg: t.island_bg`, `border_b_1` `t.hairline_border`, `11.5px` Medium `t.text_secondary`):**
    - Columns: `Graph & Commit` (`flex_1`, `min-w: 240px`) | `Author` (default `120px`, clamp `72..240px`) | `Date` (default `72px`, clamp `52..140px`) | `Hash` (default `68px`, clamp `56..110px`).
    - **Column Resize Handles:** Placed between each trailing column pair — `6px`-wide invisible drag hit target centered on the column boundary (`cursor_col_resize`), rendering a `1px` `t.hairline_border` resting hairline that elevates to a `2px` `t.accent` vertical guide line during hover/drag. Double-clicking a resize handle resets that column to its default width. Column widths persist in `AppState` (`log_col_author_px`, `log_col_date_px`, `log_col_hash_px`) with atomic save on drag-end.
  - **Ref Pill `+N` Overflow Specification:**
    - Ordering priority per commit: `HEAD` -> Local branches -> Tags -> Remote branches (`origin/...`).
    - Display up to **2** `IntBranchPill`s (`18px` height, `3px` radius, `max-w: 140px` with `text_ellipsis`) inline before the commit summary.
    - When `total_refs > 2`: render a `+N` overflow chip (`IntBadge::neutral`, `h: 18px`, `px: 5px`, `rounded(px(3.0))`, `11px` Medium, `cursor_pointer`) immediately after the 2nd pill.
    - Hovering `+N` displays a structured tooltip listing all hidden refs; clicking `+N` opens a compact `IntPopoverCard` (`240px` width) showing every ref on that commit with its semantic icon (`HEAD` / Local / Remote / Tag) and quick Checkout / Copy Name actions.
  - **DAG Graph Cell Refinement:**
    - Lane spacing `14px`, max `6` lanes; commit node radius `3.5px` (`4.2px` for merge commits with `1.5px` hollow inner dot), stroke width `1.5px` cubic Bezier joins, `1.5px` row-background cutout halo around commit nodes so lines never bleed through selected rows.
- **Git Log Keyboard Interaction:**
  - `ArrowUp` / `ArrowDown` navigates commits and loads commit details/diff asynchronously; `Cmd+F` / `Ctrl+F` focuses the filter `IntTextField`; `Esc` clears filter or Speed Search.
- **Acceptance Criteria & Verification:**
  - Unit tests for `partition_ref_pills` (priority ordering + `visible`/`hidden` split), column width clamping, double-click reset, and `AppState` persistence.
  - `--ui-capture` Git Log scenario with multi-ref commit showing `+N` badge and resized columns.

#### Issue #11 — `feat(diff): align Diff and 3-Way Merge headers, gutters, and overview markers to Int UI`
- **Labels:** `ui`, `views`, `phase-5`
- **Files:**
  - `crates/app/src/views/diff.rs`
  - `crates/app/src/views/merge.rs`
- **Detailed Implementation:**
  1. Adopt `IntPanelHeader` + `.toolbar()` icon buttons across both Diff and 3-Way Merge headers.
  2. Calibrate line-number gutter padding, `34px` Side-by-Side Bezier divider opacity (`0.22` fill / `0.75` edge), and `10px` Overview Marker bar with clickable jump-to-hunk affordance.
  3. Ensure binary/LFS/empty states use centered `IntUi` empty-state typography (`13px` secondary text + `20px` muted icon).
- **Acceptance Criteria & Verification:**
  - `cargo test -p graft-diff-engine -p graft-app`; visual verification in Unified, Side-by-Side, and 3-Way Merge modes.

#### Issue #12 — `feat(overlays): redesign Search Everywhere as frameless tabbed IntelliJ popup and upgrade pickers`
- **Labels:** `ui`, `views`, `phase-5`
- **Files:**
  - `crates/app/src/views/overlays.rs`
  - `crates/app/src/views/toolbar.rs`
  - `crates/app/src/workbench.rs`
  - `locales/{en,zh-CN}.yml`
- **Search Everywhere Exact Layout & Dimensions:**
  - **Container Shell:** Frameless elevated popup (does **not** reuse `IntModalDialog` title bar).
    - Width: `600px` (`max-width: min(640px, 90vw)`), positioned horizontally centered at `top: 64px` below the Main Toolbar.
    - Surface: `t.popover_surface`, `rounded(px(8.0))`, `border_1()` `t.popup_border`, `palette.overlay_shadow()`.
    - Backdrop scrim: lighter than destructive modals (`rgba(0, 0, 0, 0.30)` Dark / `rgba(0, 0, 0, 0.12)` Light) so workbench context remains visible; clicking outside dismisses immediately.
  - **Band 1 — Top Scope Tab Bar (`36px` height, `px: 10px`, `border_b_1` `t.hairline_border`):**
    - Left (`gap: 4px`): 5 Islands pill tabs (`24px` height, `px: 8px`, `rounded(px(6.0))`, `12.5px` Medium):
      1. `All` (default on `Shift+Shift`)
      2. `Actions` (default on `Cmd+Shift+A` / `Ctrl+Shift+A`)
      3. `Branches`
      4. `Worktrees`
      5. `Agents`
    - Active tab: `t.island_tab_active_bg` + `1px` `t.island_tab_active_border` + `t.text_bright`. Inactive tab: transparent + `t.text_secondary` (`hover: t.hover_surface`).
    - Right: compact `IntCheckbox` (`"Include remotes"`, `12px` label) visible when scope is `All` or `Branches`.
  - **Band 2 — Borderless Search Field (`40px` height, `px: 12px`, `border_b_1` `t.hairline_border`, `bg: t.island_bg`):**
    - Leading `IconSize::Md` (`16px`) `search.svg` (`t.icon_default`), `8px` gap.
    - Borderless `Input` (`appearance(false)`), `14px` Inter Regular (`t.text_bright`), placeholder `"Search actions, branches, worktrees, agents..."` (`t.text_muted`).
    - Trailing `22×22px` clear (`close.svg`, `IconSize::Sm`) icon button shown only when `palette_query` is non-empty.
  - **Band 3 — Grouped Results List (`min-h: 120px`, `max-h: 380px`, `py: 4px`, `overflow_y_scroll`):**
    - In `All` scope: group results under `22px`-tall section headers (`px: 12px`, `11px` SemiBold `t.text_muted`, `1px` top `t.hairline_border` between non-first sections) capped at `8` items per section until filtered; in single-tab scopes, omit section headers and show all matches.
    - Result rows (`28px` height, `mx: 4px`, `px: 8px`, `rounded(px(4.0))` floating IntelliJ selection highlight):
      - Leading `IconSize::Md` (`16px`) semantic icon (`search` / `branch` / `worktree` / `agent`).
      - Primary label (`13px` `t.text_primary`) with `speed_search_match_bg` matched-character highlighting (`rounded(px(2.0))`, `t.text_bright`, SemiBold).
      - Optional muted secondary text (`12px` `t.text_muted`, e.g., worktree folder path or remote name, `text_ellipsis`).
      - Trailing metadata: right-aligned `11px` JetBrains Mono shortcut (`Cmd+K` / `Ctrl+K`) for Actions, or compact `IntBadge` (`HEAD`, worktree folder, agent state).
    - Empty state (`120px` centered column): `"Nothing found"` (`13px` `t.text_muted`) + `"Reset scope to All"` `IntLink` when a non-`All` scope has 0 matches.
  - **Band 4 — Bottom Advertiser Bar (`24px` height, `px: 12px`, `bg: t.popup_advertiser_bg`, `border_t_1` `t.hairline_border`):**
    - `11px` `t.text_muted` contextual hint: `↑↓ Navigate · Tab Switch Scope · ↵ Open · Esc Close`.
- **Search Everywhere State & Keyboard Interaction Contract:**
  - State fields in `GraftWindow`: `palette_scope: SearchEverywhereScope`, `palette_include_remotes: bool`, `palette_selected_idx: usize`.
  - Keybindings & focus rules:
    - `Shift+Shift` opens Search Everywhere in `All` scope (retaining last query selected for instant overwrite, matching IntelliJ).
    - `Cmd+Shift+A` (macOS) / `Ctrl+Shift+A` (Windows) opens directly in `Actions` scope.
    - `Tab` cycles scope forward (`All -> Actions -> Branches -> Worktrees -> Agents -> All`) and resets `palette_selected_idx = 0`; `Shift+Tab` cycles backward.
    - `ArrowDown` / `ArrowUp` move selection with wrap-around (skipping non-interactive section headers) and auto-scroll the selected row into view.
    - `PageDown` / `PageUp` jump by 8 rows; `Home` / `End` jump to first/last result when query is empty or with `Cmd`/`Ctrl`.
    - `Enter` executes the selected entry and closes the popup; `Esc` closes Search Everywhere (never leaking to lower layers or triggering Speed Search).
    - Printable characters always route to `palette_input` (never hijacked by list Speed Search).
- **Pickers (`toolbar.rs`):**
  - Upgrade Branch Picker (`380px` width) and Project Picker (`400px` width) popovers with `IntTextField` search header (`24px` compact), `22px` group headers, right-chevron submenu indicators, `26px` floating-inset rows, and `24px` `popup_advertiser_bg` footer.
- **Acceptance Criteria & Verification:**
  - Unit tests for `SearchEverywhereScope::next/prev`, header-skipping index wrap, and empty-scope fallback.
  - `--ui-capture` Search Everywhere (`All` & `Actions` scopes) and Branch Picker in Dark/Light; `python scripts/check-i18n.py` passes.

#### Issue #13 — `feat(views): two-column IntelliJ Settings dialog and Welcome Screen redesign`
- **Labels:** `ui`, `views`, `phase-5`
- **Files:**
  - `crates/app/src/views/overlays.rs`
  - `crates/app/src/views/welcome.rs`
  - `crates/app/src/workbench.rs`
  - `locales/{en,zh-CN}.yml`
- **Two-Column Settings Dialog Exact Layout & Dimensions:**
  - **Container Shell:** Centered modal (`width: 720px`, `height: 520px`, clamped to `min(720px, 92vw)` × `min(520px, 86vh)`), `rounded(px(8.0))`, `bg: t.popover_surface`, `border_1()` `t.popup_border`, `palette.overlay_shadow()`, scrim `rgba(0, 0, 0, 0.45)` Dark / `rgba(0, 0, 0, 0.20)` Light.
  - **Top Header Bar (`38px` height, `px: 16px`, `border_b_1` `t.hairline_border`):**
    - Left: `"Settings"` (`13px` SemiBold `t.text_bright`).
    - Right: `24×24px` close button (`close.svg`, `IconSize::Sm`, `hover: t.hover_surface`).
  - **Body — 2-Column Split (`flex_1`, `min_h_0`, `flex_row`):**
    - **Left Navigation Sidebar (`210px` fixed width, `bg: t.panel_surface` Dark / `#F7F8FA` Light, `border_r_1` `t.hairline_border`):**
      - Top search bar (`38px` container, `px: 8px`, `py: 7px`, `border_b_1` `t.hairline_border`): `IntTextField` (`24px` compact, `search.svg`, placeholder `"Search settings..."`) filtering categories and highlighting matching setting rows on the right.
      - Category list (`p: 6px`, `gap: 2px`, `IntListRow` `26px` height, `rounded(px(4.0))`):
        1. `Appearance & Behavior` (`Theme`, `Language`, `UI Density`)
        2. `Git` (`Git Log Placement`, `Auto-Refresh`, `Commit Subject Guide`)
        3. `Worktrees` (`Worktree Path Template` + live rendered preview e.g. `../graft-worktrees/feat-auth`)
        4. `Agents` (CLI presets list: Claude Code, Codex, Gemini CLI, OpenCode — detection status & command preview)
        5. `Keymap` (read-only searchable table of `KEYMAP` bindings formatted for current `Platform`)
    - **Right Settings Content Pane (`flex_1`, `min_w_0`, `bg: t.island_bg`, `flex_col`):**
      - Breadcrumb header (`38px` height, `px: 20px`, `border_b_1` `t.hairline_border`): active category title (`14px` SemiBold `t.text_bright`).
      - Scrollable form area (`flex_1`, `px: 20px`, `py: 14px`, `gap: 10px`, `overflow_y_scroll`):
        - Section divider (`26px` height, `12px` Medium `t.text_secondary` + `flex_1` `1px` `t.hairline_border`, `mt: 12px` for non-first sections).
        - Two-column form rows (`min-h: 30px`, `items_center`, `gap: 12px`):
          - Label column: `176px` fixed width, `13px` `t.text_primary`, sentence-case noun ending with colon (`Theme:`, `Language:`, `UI density:`, `Git Log placement:`, `Worktree path template:`).
          - Control column: `IntDropdown` (`220px` width, `28px` height), `IntCheckbox` (inline label), or `IntTextField` (`flex_1`, `28px` height) with optional `11.5px` `t.text_muted` description `4px` beneath.
  - **Bottom Dialog Footer (`48px` height, `px: 16px`, `border_t_1` `t.hairline_border`, `bg: t.popover_surface`, `justify_between`):**
    - Left: `"Reset to Defaults"` `IntLink` (disabled when `draft_settings == AppSettings::default()`).
    - Right (`gap: 8px`, every button `min-w: 72px`, `28px` height):
      - **Windows (`cfg!(target_os = "windows")`):** `[ OK (Primary) ]  [ Cancel (Secondary) ]  [ Apply (Secondary, disabled when !is_dirty) ]`
      - **macOS (`cfg!(target_os = "macos")`):** `[ Cancel (Secondary) ]  [ Apply (Secondary, disabled when !is_dirty) ]  [ OK (Primary) ]`
- **Settings Transactional Draft & Keyboard Interaction Contract:**
  - **Transactional Draft:** Opening Settings snapshots `settings_draft: Option<AppSettings>` = `Some(self.settings.clone())`. Editing controls updates `settings_draft` (live-previewing theme/density immediately so the user sees changes; `Cancel` or `Esc` restores `self.settings` and rolls back the preview; `Apply` commits & persists `settings_draft` without closing; `OK` commits, persists, and closes).
  - **Keyboard Navigation:**
    - `Cmd+,` (macOS) / `Ctrl+Alt+S` (Windows) opens Settings (or focuses it if already open).
    - `Cmd+F` / `Ctrl+F` focuses the left sidebar `"Search settings..."` input.
    - `ArrowUp` / `ArrowDown` navigates categories when the left sidebar has focus.
    - `Tab` / `Shift+Tab` moves logical focus sequentially across Sidebar Search -> Category List -> Right Form Controls -> Footer Buttons with visible `2px` `#3574F0` Focus Ring.
    - `Cmd+Enter` / `Ctrl+Enter` always executes `OK`; `Enter` executes `OK` when no dropdown is open and no multiline input is focused.
    - `Esc` follows strict layered dismissal: (1) close open `IntDropdown` popover first; (2) clear non-empty Settings search filter if search input is focused; (3) discard uncommitted `settings_draft`, roll back preview, and close Settings.
- **Two-Column Welcome Screen Exact Layout & Dimensions (`welcome.rs`):**
  - **Container Shell:** Full-window single Islands card (`rounded(px(10.0))`, `bg: t.island_bg`), split horizontally into Left Nav Rail (`220px`) + Right Main Pane (`flex_1`).
  - **Left Navigation Rail (`220px` fixed width, `bg: t.panel_surface` Dark / `#F7F8FA` Light, `border_r_1` `t.hairline_border`, `p: 16px`, `flex_col`, `justify_between`):**
    - Top brand block (`gap: 10px`, `mb: 20px`): `36×36px` rounded (`8px`) `t.accent` squircle with `20px` `graft-mark.svg` + two-line title (`Graft` `15px` SemiBold `t.text_bright` + `v0.1.1` `11.5px` `t.text_muted`).
    - Nav items (`gap: 2px`, `IntListRow` `30px` height, `rounded(px(6.0))`, `px: 10px`): `Projects` (default active) and `Customize` (inline quick toggles for Theme Dark/Light, Language EN/`zh-CN`, UI Density Default/Compact, plus `"All Settings..."` `IntLink` opening the full Settings dialog).
    - Bottom footer: subtle `11.5px` `t.text_muted` shortcut hint (`Cmd+O` / `Ctrl+O` Open Repository) + `Settings` gear icon button.
  - **Right Main Pane (`flex_1`, `min_w_0`, `bg: t.island_bg`, `flex_col`):**
    - **Top Action Header (`56px` height, `px: 24px`, `border_b_1` `t.hairline_border`, `items_center`, `justify_between`, `gap: 12px`):**
      - Left: `IntTextField` (`flex_1`, `max-w: 360px`, `h: 28px`, `4px` radius, `search.svg`, placeholder `"Search recent repositories..."`, clearable).
      - Right (`gap: 8px`): `IntButton::Primary` (`Open...`, `icon: plus.svg`, `h: 28px`) + `IntButton::Secondary` (`Clone...` or `Settings`, `h: 28px`).
    - **Inline Error Banner Slot:** When `self.open_repo_error` is `Some(msg)`, render `IntBanner::error` (`mx: 24px`, `mt: 12px`) with dismiss button (replacing the previous gray `git_deleted` box).
    - **Recent Repositories List (`flex_1`, `px: 16px`, `py: 10px`, `overflow_y_scroll`, `gap: 2px`):**
      - Row geometry: `48px` height, `px: 10px`, `rounded(px(6.0))`, `cursor_pointer`, `hover: t.hover_surface`, `selected: t.selected_active`.
      - Row content: leading `28×28px` rounded (`6px`) 2-letter project monogram squircle (deterministic color hash from repo name, `11px` Bold `#FFFFFF`) + 2-line center stack (`13px` SemiBold repo folder name `t.text_bright` + `11.5px` truncated full path `t.text_muted`, with Speed Search match highlighting) + hover-revealed trailing actions (`Remove from Recent` `close.svg` `24×24px` icon button).
      - Empty state (no recent repos): centered `360px` column with `20px` muted icon, `"No recent repositories"` (`14px` Medium), subtitle (`12.5px` `t.text_muted`), and centered `Open Repository...` `IntButton::Primary`.
- **Welcome Screen Keyboard Interaction:**
  - `Cmd+O` / `Ctrl+O` opens native folder picker; `Cmd+F` / `Ctrl+F` or typing directly focuses the recent-repositories search filter.
  - `ArrowUp` / `ArrowDown` moves selected recent repository; `Enter` opens selected repository; `Delete` / `Backspace` (when list focused) removes selected entry from recent list.
- **Acceptance Criteria & Verification:**
  - Unit tests for transactional `Settings` (`dirty` detection, `Cancel` rollback, `Apply` keep-open, `OK` persist, `Reset to Defaults`, platform footer button ordering), `Settings` search filtering, and Welcome recent-list filtering.
  - `--ui-capture` Settings (all 5 categories) and Welcome (`Projects` + `Customize` + Error Banner) scenarios in Dark/Light & EN/`zh-CN`; `python scripts/check-i18n.py` passes.

---

### Phase 6: Visual Regression & Release Quality Gate

#### Issue #14 — `test(ui): expand --ui-capture Islands matrix and run full release quality gate`
- **Labels:** `ui`, `testing`, `phase-6`
- **Files:**
  - `crates/app/src/ui_verify.rs`
  - `locales/{en,zh-CN}.yml`
- **Detailed Implementation:**
  1. Expand `--ui-capture` deterministic scenarios to render `Islands Dark` × `Islands Light` × `en` × `zh-CN` across Welcome, Workbench, Commit (Flat & Tree), Git Log (`+N` refs), Diff (Unified & Side-by-Side), 3-Way Merge, Search Everywhere, Branch Picker, and Settings.
  2. Audit captured screenshots pixel-by-pixel for alignment, CJK descender safety, active/inactive selection contrast, focus rings, and icon sharpness.
  3. Execute full release quality gate:
     - `cargo fmt --check`
     - `cargo clippy --all-targets`
     - `cargo test`
     - `python scripts/check-i18n.py`
     - Idle CPU `< 0.5%` and RSS `< 100 MB` spot-check.
- **Acceptance Criteria & Verification:**
  - Zero warnings, 100% test pass, 100% i18n parity, and verified screenshot matrix.
