# Graft JetBrains Int UI Desktop Interface & Component System Design

**Date**: 2026-12-23  
**Status**: Final Draft — Ready for User Approval  
**Reference Specs**: `docs/REBASED_GPUI_KIT_INTUI_TECH_SPEC.md`, `INT_UI_DESIGN.md`, `AGENTS.md`

---

## 1. Intent & Why

Graft currently has an initial GPUI prototype concentrated in two monolithic files (`crates/app/src/gui.rs` and `crates/app/src/gui_chrome.rs`, ~3,600 lines). While functional, it diverges significantly from the target **JetBrains IntelliJ New UI (Int UI) / Rebased** desktop experience defined in `docs/REBASED_GPUI_KIT_INTUI_TECH_SPEC.md` and `INT_UI_DESIGN.md`:

- UI controls are ad-hoc `div()` trees without a reusable desktop component layer or complete 7-state styling (missing `#3574F0` focus rings, disabled styling, and unfocused `Selected-Inactive` rows).
- `themes/int-ui-{dark,light}.json` use underscored keys (`font_family`, `font_size`, `mono_font_family`, `radius_lg`) and flat `highlight` maps that `gpui-component 1.1.0` silently ignores (`ThemeConfig` expects dot-delimited keys like `"font.family"`, `"font.size"`, `"radius.lg"`, and Zed-structured `"highlight": { "syntax": { ... } }`), while `gui.rs` bypasses `Theme::global(cx)` with a separate hardcoded `Palette` struct.
- Bundled SIL OFL-1.1 fonts (`Inter` + `JetBrains Mono`) are missing from `assets/fonts/`, forcing fallback to `Segoe UI`/`Consolas`.
- Only a left Tool Window Stripe exists (no right or bottom stripes), `GitLogPlacement::BottomDock` is toggled in state but ignored by layout, pane widths are fixed with no resizable splitters, and the toolbar branch/repo pills toggle the left dock instead of opening a floating searchable Worktrees + Branches picker.
- Commit Log renders only `.take(100)` commits instead of using a virtualized list, Changes uses flat `+`/`-` buttons instead of `16×16` Int UI checkboxes and muted parent paths, Diff lacks Tree-sitter syntax highlighting and word-level inline diff highlights, 3-Way Merge is a vertical card stack instead of an aligned 3-column view with Gutter Bezier ribbons, and an unconditional 500ms background polling ticker violates the zero-polling idle CPU budget.

The goal of this redesign is a **complete end-to-end refactor** establishing a clean, modular JetBrains Int UI desktop theme, reusable component library, 4-piece Rebased/IntelliJ chrome, and high-density Git/Worktree/Agent views verified across L1–L4 tests and real rendered screenshots.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
1. **Single-source Int UI Theme & Fonts**: Fix and expand `themes/int-ui-{dark,light}.json` to match `gpui-component 1.1.0`'s `.theme-schema.json` (100+ semantic color tokens + Zed-format IntelliJ `highlight.syntax`), support dev hot-reload (`ThemeRegistry::watch_dir`), unify runtime colors through `Theme::global(cx)` + `GitThemeExt`, bundle open-source `Inter` and `JetBrains Mono` (`SIL OFL-1.1` + `OFL.txt`) via GPUI `add_fonts`, and synchronize `en`/`zh-CN` locale with `gpui_kit::component::set_locale`.
2. **Reusable Int UI Component Kit**: Provide a cohesive desktop component library enforcing `INT_UI_DESIGN.md` geometry (`13px` UI, `12px` metadata, `4px` control radius, `6px` dialog/popover radius, `28px` button height, `16×16` `2px`-radius checkbox, `22–24px` row height, `16×16` pixel-aligned SVG icons, `shadow: false` on docked panels) and all **7 interactive states** (`Default`, `Hover`, `Pressed`, `Focused`, `Disabled`, `Selected-Active`, `Selected-Inactive`).
3. **4-Piece IntelliJ / Rebased Chrome**: Wrap the window in `gpui_component::Root`; implement compact Main Toolbar (`38px`) with searchable Worktrees + Branches popover, Left/Right/Bottom Tool Window Stripes (`38px`), resizable Dock splitters (`h_resizable` / `v_resizable`), working `GitLogPlacement::MainCenter` ↔ `BottomDock` switching, and `25px` Status Bar.
4. **High-Density Modular Views**: Refactor monolithic `gui.rs`/`gui_chrome.rs` into focused view modules covering Virtualized Commit Log + Canvas DAG, Changes/Commit Panel, Worktrees Panel, Branches Panel (with Worktree Occupied badges & smart jump/create), Tree-sitter + word-diff Unified/Side-by-Side Diff, 3-Column 3-Way Merge with Canvas Gutter Bezier ribbons, Agents Panel & Log Drawer, Git Console & Reflog bottom panels, Search Everywhere palette, Settings modal, Destructive/Dirty Guard modal, and Speed Search.
5. **Event-Driven Low-Resource Runtime**: Replace the idle 500ms polling loop with event-driven filesystem watching (`notify` + `RefreshCoalescer`) and active-agent-only event pumping so idle CPU stays `< 0.5%` and RSS stays `< 100 MB`.
6. **Automated L1–L4 Verification**: Passing `scripts/verify.ps1`, GUI builds (`--features gui`), headless `#[gpui::test]` L3 interaction tests, and real Direct3D11 PNG visual capture (`--ui-capture`) audited against `INT_UI_DESIGN.md`.

### Non-Goals
- Full embedded terminal emulator (strictly prohibited by spec; Agents panel remains lightweight process management + read-only cleaned log ring buffer + prompt/approval input).
- Upgrading `crates/agent-manager/src/runner.rs` from piped `std::process::Command` to `portable-pty` / Windows ConPTY + Win32 Job Object (deferred to a dedicated backend follow-up; this milestone adds event-driven channel wakeups and UI approval/stop controls without adding native PTY FFI).
- LSP semantic tokens server or IDE project indexing.
- Linux packaging / Wayland polish (Windows and macOS remain primary targets).
- Rewriting working `git-core` CLI wrappers or `updater` beyond targeted read/write helpers needed by the UI (`:1:/:2:/:3:` merge stages, `:0:` index blob reads, commit `diff-tree` changed files & parent/commit blob reads, `revert_hunk`, `discard_file`, and command transcript capture for Git Console).

### Anti-Goals
- Web/shadcn-looking padded cards, marketing display typography, rounded pills everywhere, or drop shadows on docked panels.
- Bundling proprietary `JetBrains Sans`.
- Writing `.graft/` or `.idea/` inside user repositories.
- Hardcoded UI strings bypassing `locales/{en,zh-CN}.yml`.

---

## 3. Constraints

- **Framework**: `gpui-kit = "1.1.0"` (`gpui-pre`, `component`, `assets` disabled so Graft supplies its own `AssetSource`).
- **Platforms**: Windows 11 (Direct3D 11 / DirectWrite, `Microsoft YaHei UI` CJK fallback, `-c core.longpaths=true`) and macOS (Metal, `PingFang SC` CJK fallback).
- **Licensing**: Apache-2.0 for code/icons; SIL OFL-1.1 for `Inter` and `JetBrains Mono` with `OFL.txt` preserved in `assets/fonts/` and attributions in `NOTICE`.
- **Language**: All code, comments, commit messages, and docs in English; runtime UI supports hot-switched `en` and `zh-CN` (`scripts/check-i18n.py` must pass).
- **Resource Budget**: Cold start `< 300 ms`, idle CPU `< 0.5%` (zero polling loops), RSS `< 100 MB`, bounded Git worker pool (`<= 4`), `< 1 MB` log buffer per agent, immediate drop of unused Tree-sitter/Diff caches on switch.

---

## 4. Approaches Considered

### Approach A (Selected): 80/20 Dual-Layer Architecture (`gpui-component` Theme & Infra + Custom Int UI Controls & 4-Piece Chrome)
- **How**: Fully populate `themes/int-ui-{dark,light}.json` for `gpui-component`, wrap window in `Root`, reuse `gpui-kit` infrastructure (`Input` + IME, `h_resizable`/`v_resizable`, `uniform_list`/`v_virtual_list`, `tree-sitter` `SyntaxHighlighter`, `driver`), and author a dedicated Int UI desktop component module (`IntButton`, `IntIconButton`, `IntCheckbox`, `IntBadge`, `IntListRow`, `IntSegmented`, `IntPopoverCard`, `IntModalDialog`, `IntSpeedSearchBar`, `IntPanelHeader`) plus the 4 IntelliJ chrome regions on `gpui` / `gpui-base`.
- **Trade-offs**: Moderate implementation effort, clean separation between theme tokens, reusable controls, and Git/Agent business views; achieves pixel-level IntelliJ New UI density and 7-state desktop fidelity without rebuilding IME, resizing, virtualization, or Tree-sitter.
- **Why selected**: Directly implements Section 3 of `docs/REBASED_GPUI_KIT_INTUI_TECH_SPEC.md` and chosen by the user.

### Approach B (Rejected): Heavy Reuse of `gpui-component` High-Level Widgets (`DockArea`, `Button`, `Table`, `DiffView`)
- **Trade-offs**: Minimal custom code, but `gpui-component`'s default shadcn/Web geometry, tab bars, dock chrome, and diff layout diverge visibly from IntelliJ New UI Tool Window Stripes, dense commit rows with Worktree badges, and 3-way merge gutter ribbons.

### Approach C (Rejected): Pure `gpui` / `gpui-base` From Scratch
- **Trade-offs**: Maximum visual control, but reimplementing splitters, virtual lists, text input IME, and Tree-sitter highlighting introduces high maintenance cost and violates the spec's 80/20 guidance.

---

## 5. Detailed Design

### 5.1 Theme, Typography & i18n Foundation

#### Theme JSON Schema Fix (`themes/int-ui-dark.json`, `themes/int-ui-light.json`)
Both theme files will conform strictly to `gpui-component 1.1.0` `ThemeSet` / `ThemeConfig`:
- Top-level theme config keys:
  - `"font.family": "Inter"`
  - `"font.size": 13`
  - `"mono_font.family": "JetBrains Mono"`
  - `"mono_font.size": 13`
  - `"radius": 4`
  - `"radius.lg": 6`
  - `"shadow": false`
- Complete `colors` map aligned to JetBrains Jewel `expUI_dark` / `expUI_light`:
  - Dark: canvas `#1E1F22`, panel/sidebar/tab_bar `#2B2D30`, hairline border `#393B40`, control border `#4E5157`, primary text `#BCBEC4` (high-emphasis `#DFE1E5`), secondary `#9DA0A8`, muted `#6F737A`, primary/ring `#3574F0`, active list selection `#2E436E`, hover `#393B40` / `#2B2D30`, scrollbar thumb `#5A5D6380`.
  - Light: canvas `#F7F8FA` / editor `#FFFFFF`, panel/sidebar `#F7F8FA`, hairline border `#EBECF0`, control border `#C9CCD6`, primary text `#000000`, secondary `#5A5D6B`, muted `#6C707E`, primary/ring `#3574F0`, active list selection `#D4E2FF`, hover `#EDF3FF`.
- Complete Zed-compatible `highlight` block (`editor.background`, `editor.foreground`, `editor.gutter.background`, `editor.line_number`, `editor.active_line.background`, and `syntax` map with `ThemeStyle` objects `{ "color": "#..." }` matching IntelliJ Dark/Light syntax colors in Spec Section 4.6).
- `ThemeRegistry::load_themes_from_str` loads the embedded Dark/Light JSONs at startup; in debug builds when a local `themes/` directory exists, `ThemeRegistry::watch_dir` enables live reload.

#### Unified Runtime Token Access (`crates/theme-intui`)
- Update `ThemeEntry` in `crates/theme-intui` to deserialize the dot-delimited schema keys (`font.family`, `font.size`, `mono_font.family`, `mono_font.size`, `radius.lg`) and verify both theme JSONs against `gpui_kit::component::theme::ThemeSet` in tests.
- Expand `GitThemeExt` + add `IntUiTokens` (pure hex/u32 token struct, no GPUI dependency required in `theme-intui` core) covering:
  - Surface & border hierarchy (`window_canvas`, `editor_bg`, `panel_surface`, `toolbar_bg`, `hairline_border`, `control_border`, `hover_surface`, `pressed_surface`)
  - Selection & focus states (`selected_active`, `selected_inactive`, `focus_ring`, `disabled_bg`, `disabled_fg`)
  - Accent, Danger, Warning, Success states (`default`, `hover`, `pressed`, `fg`)
  - Git & Diff tokens (`git_added`, `git_modified`, `git_deleted`, `git_conflict`, `git_untracked`, `diff_add_bg`, `diff_add_word_bg`, `diff_del_bg`, `diff_del_word_bg`, `diff_conflict_bg`, `diff_conflict_border`)
  - Badge tokens (`branch_local_bg/fg`, `branch_head_bg/fg`, `branch_remote_bg/fg`, `worktree_badge_bg/fg`)
  - Agent 5-state colors (`blocked`, `done`, `working`, `idle`, `unknown`) and 6 DAG lane colors.
- In the GPUI layer (`crates/app`), derive a lightweight `IntUiTheme` view helper combining `Theme::global(cx)` (active `ThemeMode`, `font_family`, `mono_font_family`, `highlight_theme`, `colors`) with `IntUiTokens::for_mode(mode)`, eliminating the drift between `ThemeRegistry` and ad-hoc hardcoded hex values.

#### Bundled Fonts (`assets/fonts/`)
- Bundle open-source **Inter** (`Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf`, `Inter-OFL.txt`) and **JetBrains Mono** (`JetBrainsMono-Regular.ttf`, `JetBrainsMono-Medium.ttf`, `JetBrainsMono-Bold.ttf`, `JetBrainsMono-OFL.txt`) in `assets/fonts/`.
- Embed font bytes in `crates/app/src/assets.rs` and register them during `gpui_kit::application()` initialization via `cx.text_system().add_fonts(...)`.
- Use `"Inter"` as UI font family and `"JetBrains Mono"` as monospace font family across the entire app (GPUI/DirectWrite/CoreText automatically fall back to `Microsoft YaHei UI` on Windows and `PingFang SC` on macOS for CJK glyphs).

#### Synchronized i18n (`crates/i18n` + `crates/app`)
- Whenever locale is initialized or toggled (`AppLocale::apply()`), also invoke `gpui_kit::component::set_locale(locale.as_code())` in the GUI layer so built-in `gpui-component` labels (Input context menus, dialogs, empty states) hot-switch alongside `graft-i18n` `t!()` keys.
- Extend `locales/en.yml` and `locales/zh-CN.yml` with parity-checked keys for all new Int UI elements (Toolbar tooltips, Bottom Console/Reflog, Worktree/Branch picker, Settings dialog, Speed Search, Revert Hunk, Commit & Push, Merge toolbar, Agent approval actions).

---

### 5.2 Reusable Int UI Desktop Component Library (`crates/ui-shell`)

Keep `crates/ui-shell`'s existing pure-Rust state/geometry/keymap modules dependency-free for fast headless unit tests, and add an optional `gui` Cargo feature in `crates/ui-shell` exposing the reusable GPUI Int UI component kit (`crates/ui-shell/src/components/`).

#### Geometry Constants (`crates/ui-shell/src/lib.rs`)
Align strictly with `INT_UI_DESIGN.md`:
- `TOOLBAR_HEIGHT_PX = 38` (spec: `36–40px`)
- `STRIPE_WIDTH_PX = 38` (spec: `36–40px`)
- `STATUS_BAR_HEIGHT_PX = 25` (spec: `24–26px`)
- `ROW_HEIGHT_COMPACT_PX = 22`
- `ROW_HEIGHT_DEFAULT_PX = 24`
- `BUTTON_HEIGHT_PX = 28` (`BUTTON_HEIGHT_COMPACT_PX = 24`)
- `CHECKBOX_SIZE_PX = 16` (`CHECKBOX_RADIUS_PX = 2`)
- `CONTROL_RADIUS_PX = 4`
- `OVERLAY_RADIUS_PX = 6`
- `ICON_SIZE_PX = 16`

#### Pane Focus Tracking (`ActivePane`)
Desktop IDEs distinguish focused selection (`Selected-Active`: `#2E436E` Dark / `#D4E2FF` Light) from unfocused panel selection (`Selected-Inactive`: `#43454A` Dark / `#DFE1E5` Light).
- Add `ActivePane` enum to `ShellState`: `Toolbar`, `LeftDock(ToolPanel)`, `CommitLog`, `DiffOrMerge`, `RightDock(ToolPanel)`, `BottomDock(ToolPanel)`, `Overlay`.
- Clicking or focusing any pane updates `shell.active_pane`.
- Every `IntListRow` receives `selected: bool` and `pane_active: bool`, automatically styling `Selected-Active` vs `Selected-Inactive` + optional `#3574F0` focus border when keyboard-focused.

#### Component Inventory (`crates/ui-shell/src/components/`)
Every component accepts an `&IntUiPalette` (derived from `Theme` + `IntUiTokens`) and explicitly handles `Default`, `Hover`, `Pressed`, `Focused`, `Disabled`, `Selected-Active`, `Selected-Inactive`:

1. **`IntButton`** (`button.rs`):
   - Variants: `Primary` (`#3574F0`, white text), `Secondary` (panel surface + 1px `control_border`), `Ghost` (transparent idle, `hover_surface` on hover), `Danger` (`#DB5C5C` / `#CC3636`), `Toggle { active: bool }`.
   - Sizes: `Default` (`28px` height, `px(10)` horizontal padding, `min_w` adaptive for CJK/EN text) and `Compact` (`24px` height, `px(8)` padding).
   - Features: optional leading `16×16` SVG icon, `disabled(bool)` (muted opacity, non-interactive cursor), `focused(bool)` (`#3574F0` 1.5px ring), `rounded(4px)`.
2. **`IntIconButton`** (`button.rs`):
   - Square `28×28` (or `24×24` compact) toolbar/header/stripe icon control, `4px` radius (`6px` for stripe toggle pills), `16×16` crisp SVG icon, active/selected highlight, optional corner status dot (e.g. blocked agents), optional hover tooltip label + shortcut hint.
3. **`IntCheckbox`** (`checkbox.rs`):
   - Exact `16×16` square box, `2px` border radius, 1px `control_border` when unchecked, `#3574F0` fill with crisp white checkmark SVG (or horizontal dash for `Indeterminate`) when checked, `#3574F0` focus ring, disabled state, optional `13px` right-side label with `6px` gap.
4. **`IntSegmentedControl`** (`segmented.rs`):
   - Compact pill container (`4px` radius, `window_canvas` bg, 1px `hairline_border`) hosting mutually exclusive compact items (e.g., `Unified` / `Side-by-Side`, `Main Center` / `Bottom Dock`).
5. **`IntBadge` / `IntBranchPill` / `IntWorktreeBadge`** (`badge.rs`):
   - `IntBadge`: compact `18px` metadata chip (`11px` text, `3px` radius) for counts, language tags, ahead/behind, and agent status.
   - `IntBranchPill`: IntelliJ branch/tag capsule (`18px` height, `3px` radius, branch icon + name, distinct Head yellow vs Local blue vs Remote neutral styling).
   - `IntWorktreeBadge`: distinct worktree-occupied indicator chip (worktree icon + folder name) attached to Branch rows and Commit Log branch capsules.
6. **`IntListRow`** (`list_row.rs`):
   - `22px` or `24px` height (`ROW_HEIGHT_COMPACT_PX` / `ROW_HEIGHT_DEFAULT_PX`) to accommodate CJK descenders without clipping.
   - Supports leading slot (icon / checkbox / DAG cell / status dot), primary label (with optional Speed Search matched-substring highlight), muted secondary path/subtitle, trailing badges, and hover-revealed action slot.
   - Explicit `Selected-Active` vs `Selected-Inactive` vs `Hover` vs `Default` backgrounds + optional keyboard focus ring.
7. **`IntPanelHeader`** (`panel_header.rs`):
   - `30px` compact IntelliJ tool-window header bar (`panel_surface`, bottom 1px `hairline_border`), bold `12.5px–13px` title, optional count badge, and right-aligned `IntIconButton` action slot (collapse, filter, add, refresh).
8. **`IntSpeedSearchBar`** (`speed_search.rs`):
   - IntelliJ-style compact floating filter box pinned to the top-right corner of any list/tree pane when the user types printable characters (`bg: popover_surface`, `1px` `#3574F0` focus border, `4px` radius, search icon, query text, match count `3/42`, clear `×` button, `Esc` to dismiss).
9. **`IntPopoverCard` & `IntModalDialog`** (`overlay.rs`):
   - `IntPopoverCard`: `6px` radius, `popover_surface`, 1px `control_border`, subtle desktop shadow (only on floating overlays, never on docked panels), backdrop click-away dismissal.
   - `IntModalDialog`: centered modal with dimmed scrim, `6px` radius, subtle shadow, header with title & close icon, content body, footer with right-aligned Secondary Cancel + Primary/Danger Confirm `IntButton`s, `Esc` dismiss.

#### SVG Icon Set Expansion (`assets/icons/ui/`)
Expand the existing 23 `16×16` 1px-stroke SVG icons with missing IntelliJ desktop icons (all pixel-aligned `viewBox="0 0 16 16"`, `stroke-width="1.25"` or `"1.4"`):
- `check.svg`, `minus.svg` (checkbox checked & indeterminate)
- `chevron-right.svg` (collapsible tree groups)
- `settings.svg` (toolbar settings gear)
- `rollback.svg` (revert file / hunk)
- `wand.svg` (3-way merge apply all non-conflicting)
- `undo.svg`, `redo.svg`
- `history.svg` (Reflog / history panel)
- `console.svg` (Git Console panel)
- `external.svg` (open in external editor/terminal)
- `trash.svg` (remove worktree)
- `play.svg`, `stop.svg` (agent start/stop)
- `merge.svg` (3-way merge)
- `tag.svg` (Git tags)

---

### 5.3 4-Piece IntelliJ / Rebased Chrome & Resizable Layout

The root window uses `gpui_component::TitleBar::window_options()` (merged client-side titlebar matching JetBrains `int-ui-decorated-window`) and mounts `gpui_component::Root::new(graft_window_view, window, cx)` so all `gpui-component` overlays, inputs, and tooltips operate properly.

```text
┌───────────────────────────────────────────────────────────────────────────────────┐
│ Merged Titlebar + Main Toolbar (38px, TitleBar):                                  │
│  [macOS traffic lights / Logo][Repo · Branch ▾] ··· [Pull][Fetch][Commit][Push]   │
│  [Stash][Refresh] | [Auto][Dock][Search ⇧⇧] | [Theme][EN/中][⚙]  [— □ × Win ctrls]│
├─┬────────────────────┬────────────────────────────────────┬─────────────────────┬─┤
│L│ Left Tool Window   │ Main Center Area                   │ Right Tool Window   │R│
│e│ (Resizable)        │ (Commit Log + DAG in MainCenter    │ (Resizable:         │i│
│f│                    │  mode; Commit Details + Diff in    │  Commit Details +   │g│
│t│ - Commit (Changes) │  BottomDock mode; full-width       │  Diff, or Agent Log │h│
│ │ - Worktrees        │  3-Way Merge when resolving)       │  Drawer)            │t│
│S│ - Agents           │                                    │                     │ │
│t│ - Branches         │                                    │                     │S│
│r│                    │                                    │                     │t│
│i│                    ├────────────────────────────────────┤                     │r│
│p│                    │ Bottom Tool Window (Resizable)     │                     │i│
│e│                    │ - Git Log (when BottomDock)        │                     │p│
│ │                    │ - Git Console  - Reflog            │                     │e│
├─┴────────────────────┴────────────────────────────────────┴─────────────────────┴─┤
│ Bottom Stripe (28px): [Git Log][Git Console][Reflog]                              │
├───────────────────────────────────────────────────────────────────────────────────┤
│ Status Bar (25px): [WT path] · [Status/Progress]   [Branch][WT N][Dirty N][●0 ●1] │
└───────────────────────────────────────────────────────────────────────────────────┘
```

#### Chrome Details
1. **Merged Titlebar & Main Toolbar (`38px`)**:
   - Built with `gpui_component::TitleBar` (`TitleBar::window_options()`), giving automatic macOS traffic-light padding, window drag regions, double-click zoom, and Windows native-style minimize/maximize/close controls — replicating JetBrains `int-ui-decorated-window`.
   - Left group: App logo + unified **Repo / Worktree & Branch Picker** button showing `<repo> · <branch>` with chevron. Clicking (or `Ctrl/Cmd+Shift+B`) opens the floating **Worktrees & Branches Popover** anchored under the button — containing a live search input, **Worktrees** list (active marker, dirty count, lock badge, quick switch), **Local Branches** and **Remote Branches** (each showing Worktree Occupied badge if checked out elsewhere, with click-to-switch or click-to-checkout).
   - Right group: `Update Project / Pull`, `Fetch`, `Commit` (focuses Commit panel), `Push`, `Stash`, `Refresh`; hairline separator; `Auto-Refresh` toggle, `Git Log Placement` toggle (`MainCenter` ↔ `BottomDock`), `Search Everywhere` pill (`Ctrl+Shift+A` / `Shift+Shift`), hairline separator; `Theme` toggle (Sun/Moon), `Locale` toggle (`EN`/`中文`), `Settings` gear button.
2. **Tri-Edge Tool Window Stripes (aligned with Tech Spec §3.2 & §4.9)**:
   - **Left Stripe (`38px`)**: `Commit` (with accent dot when `dirty_files > 0`), `Worktrees`, `Agents` (with red `#E5534B` alert dot when `blocked_agents > 0`), and `Branches`. Clicking an active icon collapses the Left Dock; clicking an inactive icon opens/switches it and sets `active_pane = ActivePane::LeftDock(panel)`.
   - **Right Stripe (`38px`)**: `Diff / Inspector` (only shown/enabled in `MainCenter` mode; auto-hidden/collapsed in `BottomDock` mode so it never duplicates Main Center Diff) and `Agent Logs` (opens the read-only Agent log & prompt drawer for the selected agent).
   - **Bottom Tool Window & Bottom Stripe (`28px`)**: Toggle buttons for `Git Log` (active automatically when `GitLogPlacement::BottomDock`), `Git Console` (timestamped `LC_ALL=C` Git command transcript + stderr/stdout), and `Reflog` (recent `HEAD` moves with one-click `Checkout` / `Reset Hard` behind confirmation modal). Clicking toggles the collapsible Bottom Dock.
3. **Resizable Splitters (`h_resizable` / `v_resizable`)**:
   - Horizontal resizable group spans `[Left Dock (when open) | Center Column | Right Dock (when open)]` with crisp 1px Int UI hairlines that highlight `#3574F0` subtly on hover/drag.
   - Vertical resizable group inside Center Column spans `[Primary Center Area | Bottom Dock (when open)]`.
   - Clamped via `DockBounds` and persisted to `state.json` on resize completion.
4. **Rebased Dual `GitLogPlacement` & Dedicated 3-Way Merge Mode**:
   - **`MainCenter` (default, Rebased signature)**: Commit Log + Canvas DAG sits in the Primary Center Area; Commit Details + Diff (or Agent Log Drawer) sits in the Right Dock.
   - **`BottomDock` (classic IntelliJ)**: Primary Center Area expands to host Commit Details + Diff (giving wide side-by-side space), while Commit Log + Canvas DAG moves into the Bottom Dock (alongside `Git Console` and `Reflog`). If the Right Dock was showing Diff, it collapses automatically so Diff is never duplicated.
   - **3-Way Merge Workspace Mode**: Opening a conflicted file switches the Center+Right workspace into a dedicated full-width 3-Way Merge view (preserving Top Toolbar, Left Stripe, and Status Bar, with a crisp `Back to Workbench` header action), ensuring all 5 tracks (`Local | Left Gutter | Result | Right Gutter | Remote`) always have ample horizontal space regardless of `MainCenter` vs `BottomDock`.
5. **Status Bar (`25px`)**:
   - Left: Worktree icon + active worktree folder/path + muted separator + live status message / in-progress indicator.
   - Right: Clickable branch indicator (opens Branch/Worktree popover), Worktree count, Dirty file count, Agent summary pills (colored dots for `blocked` and `done`, clicking opens Left `Agents` panel + Right `Agent Logs`), optional update-ready pill, `UTF-8 · LF`.

---

### 5.4 Modularized High-Density Business Views (`crates/app/src/views/`)

Split the monolithic `gui.rs` + `gui_chrome.rs` into clean, maintainable modules under `crates/app/src/`:
- `app_theme.rs`: `IntUiTheme` bridge over `Theme::global(cx)` + `IntUiTokens` + `GitThemeExt`, font loading, `ThemeRegistry::watch_dir` setup.
- `workbench.rs`: `GraftWindow` state struct, async actions, event-driven watcher/agent subscriptions, keymap dispatch, `Render` layout assembly.
- `views/toolbar.rs`: Main Toolbar + floating Worktrees & Branches Picker Popover.
- `views/stripes.rs`: Left, Right, and Bottom Tool Window Stripes + Status Bar.
- `views/commit_log.rs`: Virtualized Commit Log (`gpui::uniform_list`), Canvas Bezier DAG (solid normal dots + hollow double-ring merge dots, incoming/outgoing lane rails), Branch/Tag pills + Worktree Occupied badges, formatted relative date, Speed Search highlight.
- `views/changes.rs`: Commit & Changes panel following IntelliJ's unified changelist model:
  - Single `Changes (N)` list with a tri-state `16×16` `IntCheckbox` in the header (`Checked` = all staged, `Unchecked` = none staged, `Indeterminate` = partial; clicking toggles Stage All / Unstage All).
  - Each file row has a `16×16` `IntCheckbox` bound directly to Git index status (`Checked` = staged, `Unchecked` = unstaged, `Indeterminate` = partially staged `MM`; clicking stages an unstaged/partial file or unstages a fully staged file), Git semantic status coloring on the filename + muted parent directory path (e.g., `lib.rs` `crates/ui-shell/src`), and hover quick actions (`Open Diff`, `Rollback` behind confirmation modal).
  - Commit message input, `Amend` `16×16` checkbox, and `Commit` (Primary `#3574F0`) + `Commit and Push` (Secondary) buttons.
- `views/worktrees.rs`: Worktrees panel — dense rows with Main/Linked indicator, branch/HEAD, dirty count badge, lock icon, quick actions (Terminal, Lock/Unlock, Remove via Dirty Guard Modal), Create Worktree form + Prune.
- `views/branches.rs`: Branches panel — collapsible `Local` and `Remote` sections, active branch indicator, Worktree Occupied badge (`IntWorktreeBadge`), smart occupied-branch prompt/switch, Speed Search.
- `views/diff.rs`: Commit Inspector + Diff view:
  - **Commit Inspection**: When a commit is selected in Commit Log, displays a compact collapsible **Commit Details + Changed Files** header/sub-pane (commit summary/body, author, date, full hash, parents, and clickable file list from `git diff-tree --no-commit-id --name-status -r <oid>`). Selecting a changed file loads full `<oid>^:<path>` vs `<oid>:<path>` blobs so Tree-sitter highlights full valid files identically to working-tree diffs.
  - **Partially Staged (`MM`) Working Files**: `git-core::pool` reads both `Index (:0:<path>) ↔ Working Tree` (default for `Stage Hunk` / `Revert Hunk`) and `HEAD:<path> ↔ Index (:0:<path>)` (for `Unstage Hunk`), with a compact `Unstaged / Staged` toggle in the Diff header when a file has both staged and unstaged changes.
  - **Tree-sitter 0.27 & Word-Level Diff**: Enable selected `tree-sitter-*` features on `gpui-kit` (Rust, TypeScript, TSX, JavaScript, Python, Java, Go, C, C++, HTML, CSS, JSON, YAML, TOML, Markdown, Bash, Diff, Kotlin, SQL; guarded by `crates/syntax::should_highlight` so large/minified files fall back to plain text and cache drops immediately on file switch). Word-level inline diff spans (`crates/diff-engine::compute_inline_diff_spans`) composite cleanly with Tree-sitter foreground colors in `StyledText`.
  - Unified and Side-by-Side modes (`IntSegmentedControl`), `Ignore Whitespace` toggle, language badge, per-hunk `Stage Hunk` / `Unstage Hunk` / `Revert Hunk` actions.
- `views/merge.rs`: Full **Editable 3-Column Aligned 3-Way Merge** (User-selected Option 1):
  - **Real 3-Way Stage Loading**: `git-core::pool::read_merge_stages` loads Git index stages `:1:<path>` (Base), `:2:<path>` (Local/Ours), and `:3:<path>` (Remote/Theirs) with fallback to `MergeSession::from_conflict_markers` when stages aren't present. `crates/diff-engine::merge` adds 3-way diff chunking (`MergeSession::from_three_way(base, local, remote)`) so `Apply All Non-Conflicting` resolves genuine single-sided and identical changes automatically.
  - **Editable Center `Result` Column**: 5-track layout (`Local (read-only) | Left Gutter Canvas | Result (editable gpui-component InputState multi-line code editor) | Right Gutter Canvas | Remote (read-only)`) with `MergeChunk::manual_text` storing manual edits (`Resolution::ManualEdit`), live synchronization between chunk resolutions and center editor text, line-range chunk ownership tracking when the user edits inline, and unified Undo/Redo across chunk actions and manual edits.
  - **Canvas Gutter Bezier Ribbons**: Left and right narrow Canvas gutters paint smooth cubic Bezier polygons/ribbons linking aligned Local/Remote chunks to their Result line spans, overlaid with clickable `>>` / `<<` / `×` / `Both` actions.
  - **Merge Toolbar**: `Back to Workbench`, magic-wand `Apply All Non-Conflicting`, remaining conflict counter, `Undo` / `Redo`, and `Save & Stage Resolved`.
- `views/agents.rs`: Left-dock `Agents` sidebar panel (urgency-sorted 5-state list with worktree tags + CLI Presets) paired with the Right-dock `Agent Logs` drawer (`JetBrains Mono` read-only cleaned ring buffer, Start/Stop/Review Diff, quick controls `Approve (y)` / `Reject (n)` / `Stop`, and prompt input).
- `views/bottom_panels.rs`: `Git Console` (live `LC_ALL=C` Git command history with command line + output + exit status + clear button) and `Reflog` (read-only `HEAD` history with Checkout / Reset Hard buttons).
- `views/overlays.rs`:
  - `Search Everywhere` / Command Palette (`Ctrl+Shift+A` / `Shift+Shift` / `Ctrl+K` configurable — note: keep `Ctrl+K` for Commit per Spec Section 4.4 and `Ctrl+Shift+A` / `Shift+Shift` / Toolbar click for Search Everywhere, with ↑/↓/Enter/Esc keyboard navigation across Commands, Worktrees, Branches, and Agents!).
  - `Settings` Modal (`Ctrl+Alt+S` / `Cmd+,`): Theme Dark/Light, Locale `en`/`zh-CN`, Density Compact (`22px`) / Default (`24px`), Default Git Log Placement (`MainCenter` / `BottomDock`), Worktree path template, Auto-refresh toggle.
  - `Confirm Destructive Action` / `Dirty Guard` Modal: Clear impact summary, Danger Confirm button, Cancel button, Esc dismiss.

---

### 5.5 Keymap Alignment (Spec Section 4.4)

Update `crates/ui-shell/src/keymap.rs` and `GraftWindow::handle_key_down` so shortcuts strictly match Section 4.4 of `REBASED_GPUI_KIT_INTUI_TECH_SPEC.md`:
- `Cmd/Ctrl + K`: Open & focus Commit panel + commit input
- `Cmd/Ctrl + Shift + K`: Push
- `Cmd/Ctrl + T`: Update Project (Pull)
- `Cmd/Ctrl + Shift + T`: Fetch
- `Cmd/Ctrl + D`: Toggle/focus Diff view for selected file/commit
- `Cmd/Ctrl + Shift + A` or double-`Shift` (within 350ms): Open Search Everywhere / Command Palette
- `Cmd/Ctrl + Shift + B`: Open Worktrees & Branches Popover
- `Cmd/Ctrl + ,` (macOS) / `Ctrl + Alt + S` (Windows): Open Settings Modal
- `Cmd + 9` (macOS) / `Alt + 9` (Windows): Toggle Git Log Placement (`MainCenter` ↔ `BottomDock`)
- Printable key while a list/tree pane (`CommitLog`, `Branches`, `Worktrees`, `Commit`) is focused and no text input is active: Activate pane **Speed Search** (`Backspace` edits query, `Esc` clears & closes).
- `Esc`: Dismiss topmost overlay (Confirm Modal → Settings → Branch Popover → Command Palette → Speed Search).

---

### 5.6 Zero-Polling Event-Driven Runtime

Replace the unconditional 500ms `start_background_ticker` in `gui.rs`:
1. **Filesystem Auto-Refresh**: Spawn a background `notify::RecommendedWatcher` thread (using existing `notify = "9.0.1"` in workspace `Cargo.lock`) watching the active worktree root + `.git/HEAD` + `.git/index`, filtering events through `graft_git_core::watch::should_ignore_watch_path`, coalescing via `RefreshCoalescer` (200ms debounce), and signaling the GPUI async task through an async channel (`tokio::sync::mpsc` / `async_channel`). When idle with no filesystem changes, zero CPU wakeups occur.
2. **Agent Process Events**: Only run an agent event reader task while `!self.agent_handles.is_empty()` (waking on output lines pushed by the reader threads via channel rather than polling a global timer when zero agents are running). Once all agents exit or stop, the task terminates cleanly.

---

### 5.7 Verification Strategy (L1–L4)

1. **L1 Unit Tests**:
   - `crates/theme-intui`: validate `themes/int-ui-dark.json` and `themes/int-ui-light.json` parse cleanly into both `ThemeBundle` and `gpui_kit::component::theme::ThemeSet` (verifying `font_family == "Inter"`, `mono_font_family == "JetBrains Mono"`, `font_size == 13.0`, `radius == 4`, `shadow == false`, and `highlight.syntax` populated).
   - `crates/diff-engine`: unit tests for `compute_inline_diff_spans` (word-level inline highlight spans) and `revert_hunk` patch formatting.
   - `crates/ui-shell`: tests for updated geometry constants (`38/38/25/24/22/28/16`), `ActivePane` focus state, tri-stripe panel toggles, Bottom Dock panels (`GitLog`/`Console`/`Reflog`), and updated Section 4.4 keymap + double-Shift detector.
   - `crates/syntax`: language mapping tests to `gpui-component` Tree-sitter language names.
   - `crates/git-core`: tests for `discard_file` / `revert_hunk_patch`.
2. **L2 Integration Tests**: Existing real-Git and mock-agent integration tests remain green plus tests for hunk revert and file discard in a temp Git repo.
3. **L3 Headless GPUI Interaction Tests (`#[gpui::test]`)**:
   - Mount `GraftWindow` inside `Root` on a fixture Git repo.
   - Verify theme toggle (Dark ↔ Light updates `Theme::global(cx)`), locale toggle (`en` ↔ `zh-CN` updates both `graft_i18n` and `gpui_kit::component::locale()`), tri-stripe toggling, `GitLogPlacement::MainCenter` ↔ `BottomDock` switching, `ActivePane` focus transitions (`Selected-Active` vs `Selected-Inactive`), Worktree/Branch popover open/filter/close, Search Everywhere keyboard navigation & `Esc`, Settings modal persistence, and Speed Search filtering on Commit Log / Branches.
4. **L4 Visual Capture & Multimodal Review**:
   - Add `--ui-capture <output-dir>` CLI support (or leverage `gpui-kit` `driver` feature) to render deterministic PNG screenshots of Dark + Light modes and `en` + `zh-CN` locales (covering Main Center layout, Bottom Dock Diff layout, Worktree/Branch Popover, and Settings/Merge view).
   - Inspect every captured PNG via `read_file` against `INT_UI_DESIGN.md` (13px density, 4px radius, `#3574F0` focus, crisp 16px icons, CJK descender clearance, contrast on Diff syntax + word highlights), fix any visual defect, and re-capture until clean.
   - Run full verification gate: `python scripts/check-i18n.py`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` (both default and `--features gui`), `cargo test --workspace` (both default and `--features gui`), and `cargo run -p graft-app -- --smoke-test`.

---

## 6. Decisions Made by Builder & Open Implementation Latitude

### Engineering Calls Settled After Builder Review (check while reviewing)
- **Merged Client-Side Titlebar**: Uses `gpui_component::TitleBar` (`TitleBar::window_options()`) integrated into the 38px Main Toolbar for authentic JetBrains `int-ui-decorated-window` chrome on both Windows and macOS.
- **Tri-Stripe Ownership**: Left Stripe holds `Commit`, `Worktrees`, `Agents`, `Branches` (matching Tech Spec §3.2 & §4.9); Right Stripe holds `Diff / Inspector` (hidden in `BottomDock` mode) and `Agent Logs`; Bottom Stripe holds `Git Log`, `Git Console`, and `Reflog`; 3-Way Merge opens in a full-width Center+Right workspace mode.
- **Unified IntelliJ Changes Checkbox Model**: Single `Changes (N)` list with tri-state `16×16` checkboxes reflecting Git index status (`Checked` = staged, `Unchecked` = unstaged, `Indeterminate` = `MM`), hover actions `Open Diff` + `Rollback`, and dual `Index ↔ Working` / `HEAD ↔ Index` diff support for `MM` files.
- **Commit Details + Changed Files Sub-Pane**: Clicking a commit shows metadata + changed files (`git diff-tree`) and fetches full parent/commit blobs so Tree-sitter highlighting works cleanly on commits as well as working-tree files.
- **Piped Agent Runner Scope**: Keeps `crates/agent-manager/src/runner.rs` on piped `Command` with event-driven channel wakeups and `Approve`/`Reject`/`Stop` UI actions for this milestone (leaving `portable-pty`/ConPTY + Win32 Job Object for a separate backend pass).

### Open Implementation Latitude Left to Builder
- Exact internal structuring of `crates/ui-shell/src/components/` helper traits and `RenderOnce` builders, provided all listed components and 7 states are covered.
- Choice between `gpui::uniform_list` and `gpui_component::v_virtual_list` for the Commit Log (pick whichever yields cleanest scroll-handle + variable-width DAG integration with zero flicker).
- Exact visual styling of scrollbar thumbs, subtle hover transitions, and relative timestamp formatting (`2m ago`, `Yesterday`, `YYYY-MM-DD`).
- Sourcing `Inter` and `JetBrains Mono` `.ttf` + `OFL.txt` files directly from their official open-source releases (GitHub `rsms/inter` and `JetBrains/JetBrainsMono`) into `assets/fonts/`.
- Choosing `async_channel` vs `tokio::sync::mpsc` for bridging the `notify` watcher and agent output threads to GPUI's foreground executor.
