# Graft IntelliJ IDEA Islands UI Design & Polish Specification

**Date:** 2026-12-24  
**Status:** Active Reference Spec (Living Document)  
**Scope:** Windows & macOS desktop UI parity with JetBrains IntelliJ IDEA *Islands* theme across workbench chrome, tabs, tool windows, popovers, commit inspector, and read-only file viewer.

---

## 1. Core Visual Principles

1. **Crisp Vector Borders Over Blurry Shadows**
   - Buttons, inputs, active tabs, and focus rings must use crisp `1px` or `2px` vector borders rather than diffuse `BoxShadow` glows.
   - Primary and danger focused buttons use a `2px` outer `focus_ring` stroke separated from the button fill by a `1px` `focus_ring_inner` gap (`-3px` inset). Secondary and icon controls use a `1px` crisp focus/active border.
2. **Zero Layout Shift Across Interaction States**
   - Every pill tab, toggle chip, and bordered control reserves `border_1().border_color(transparent_black())` in its resting state so transitioning to hover, active, or focused never shifts sibling elements by `1px`.
3. **Minimal Icon Density & Visual Restraint**
   - Omit redundant icons on self-explanatory rows (e.g., `HEAD (Current Branch)` renders as plain text; remote branches omit cloud icons and trailing commit SHAs; commit details omit circular author avatars).
   - Use muted neutral icons (`text_muted`) for structural nodes (`folder.svg`, `branch.svg`, `file.svg`) and reserve saturated accents (`accent`, `git_modified`, `ref_head_icon`) for active selection, current HEAD, and dirty state.
4. **Islands Spatial Hierarchy**
   - Each major dock (Left Tool Window, Center Editor/Log, Right Inspector, Bottom Dock) sits inside a rounded island (`ISLAND_RADIUS_PX = 10`) separated by the darker `island_frame_bg` gutter, with `island_border` (`#323438` dark) at rest and `island_border_focused` (`#454A54` dark) when focused.

---

## 2. Token & Geometry System

### 2.1 Semantic Surface & State Tokens (`crates/theme-intui/src/lib.rs`)

| Token | Dark Hex | Usage |
|---|---|---|
| `island_frame_bg` | `gray3` | Outer gutter canvas between rounded islands |
| `island_bg` | `gray1` | Primary interior surface of each island |
| `island_border` | `#323438` | Resting `1px` island border |
| `island_border_focused` | `#454A54` | Active-pane `1px` island border |
| `island_tab_bg` | `#26282E` | Inactive pill tab surface (when filled) |
| `island_tab_border` | `#3D4047` | Inactive pill tab border (when stroked) |
| `island_tab_active_bg` | `#24334C` | Active editor pill tab fill |
| `island_tab_active_border` | `#3E5E94` | Active editor pill tab `1px` border |
| `selected_active` | `selection_active` | Focused list/tree row selection |
| `selected_inactive` | `gray5` | Unfocused list/tree selection & active editor line |
| `popover_surface` | `gray3` | Floating dropdown & context menu background |
| `popup_border` | `gray5` | Crisp `1px` floating menu border |
| `focus_ring` | `blue6` | Outer keyboard/click focus ring stroke |
| `focus_ring_inner` | `gray1` | Inner separator gap between fill and focus ring |

### 2.2 Layout Geometry Constants (`crates/ui-shell/src/lib.rs`)

| Constant | Value (px) | Usage |
|---|---|---|
| `TOOLBAR_HEIGHT_PX` | `40` | Top main toolbar |
| `STRIPE_WIDTH_PX` | `40` | Left & right vertical tool stripes |
| `PANEL_HEADER_HEIGHT_PX` | `36` | Island headers & center editor tab bar |
| `PANEL_TOOLBAR_HEIGHT_PX` | `34` | Commit Log filter bar & inspector toolbars |
| `STATUS_BAR_HEIGHT_PX` | `26` | Bottom status bar |
| `ROW_HEIGHT_COMPACT_PX` / `DEFAULT_PX` | `22` / `24` | Tree & commit list rows |
| `BUTTON_HEIGHT_PX` / `COMPACT_PX` | `28` / `24` | Standard & compact toolbar buttons |
| `CONTROL_RADIUS_PX` | `4` | Inputs, icon buttons, inline badges |
| `OVERLAY_RADIUS_PX` | `8` | Floating popovers & context menus |
| `ISLAND_RADIUS_PX` | `10` | Dock & center island containers |

---

## 3. Center Editor Tab Bar (`crates/app/src/workbench.rs`)

The center island hosts one pinned `Git Log` tab followed by deduplicated, closable Diff tabs and Read-Only File tabs.

### 3.1 Floating Pill-Tab Geometry
- **Outer Tab Bar (`center-editor-tab-bar`)**:
  - Height: `36px` (`PANEL_HEADER_HEIGHT_PX`), `px: 6px`, `py: 4px`, `gap: 4px`.
  - Background: `island_bg`; bottom divider: `border_b_1().border_color(island_border)`.
- **Each Pill Tab (`Git Log`, Diff, File)**:
  - Height: `26px` (creates balanced `~4.5px` top/bottom breathing room inside the `36px` bar).
  - Radius: `6px`; Border: `1px`.
  - Inner Padding: `pl: 10px`, `pr: 8px` for closable tabs (`px: 10px` for pinned `Git Log`).
  - Inner Gap: `8px` between leading icon, title, optional qualifier, and `18×18px` close button (`7px` for pinned `Git Log`).
  - **Active State**: `bg(island_tab_active_bg)` + `border_color(island_tab_active_border)` + `text_bright` (`FontWeight::MEDIUM`). **No bottom `2px` underline bar.**
  - **Inactive State**: `border_color(transparent_black())` + `text_secondary` (`FontWeight::NORMAL`) + hover `bg(hover_surface)`.
- **Disambiguation & Closing**:
  - Duplicate filenames automatically append a muted qualifier (`(parent/dir)` for working/project files, `@short_oid` for commit diffs).
  - Middle-click or `×` closes the tab and activates the nearest sibling tab, falling back to pinned `Git Log`.

---

## 4. Left Tool Windows

### 4.1 Project File Explorer (`crates/app/src/views/project_files.rs`)
- **Stripe Entry**: `ToolPanel::Project` (`icons/ui/folder.svg`) at the top of the left stripe.
- **Directory Scanning**:
  - Lazy per-directory scanning (`scan_project_dir`) sorted directories-first, case-insensitive ASCII with exact-name tiebreaker.
  - Excludes `.git`; preserves dotfiles (`.env.production`, `.gitignore`, `.github`, etc.).
  - Mutes generated/dependency directories (`node_modules`, `target`, `dist`, `out`, `build`, `tmp`, `.worktrees`, `.vite`, `.next`, `.turbo`) with `git_modified` tinting to visually separate them from source folders.
- **Header & Filtering**:
  - `Refresh` (`icons/ui/refresh.svg`) invalidates directory cache and reloads open directories; `Collapse All` (`icons/ui/collapse-all.svg`) collapses all expanded nodes.
  - Inline SpeedSearch filters loaded visible rows without mutating expansion state.

### 4.2 Branches Hierarchical Tree (`crates/app/src/views/branches.rs`)
- Top row: plain-text `HEAD (Current Branch)` (no leading icon).
- `Local` section: active HEAD branch pinned first with gold `tag.svg`; slash-separated prefixes (`feature/foo`, `fix/bar`) grouped into collapsible `folder.svg` nodes; branch leaves use muted `branch.svg`.
- `Remote` section: expanded by default, nested by remote name (`origin`, `github`) and then by slash-separated prefixes; muted `branch.svg` only (no cloud icons, no trailing SHAs).
- `Tags` section: collapsible section header ready for backend tag list integration.

---

## 5. Commit Log Filter Bar & Popovers (`crates/app/src/views/commit_log.rs`)

### 5.1 Compact Toolbar Layout
- **Search Input**: Leading `Q⌄` Search History trigger button (`btn-log-search-history`), `Text or hash` input, trailing `.*` (regex) and `Cc` (match case) toggle buttons.
- **Filter Chips**:
  - `Branch: <active>` with inline `×` reset when a non-all filter is active.
  - `User ⌄` and `Date ⌄` filter triggers.
- **Right Overflow & Actions**: `>` overflow toggle revealing `Refresh`, `Cherry-Pick`, `Presentation Settings`, and `Go to Ref`.

### 5.2 Floating Popover Contracts
- **Branch Filter Popover (`log-branch-dropdown-menu`)**:
  - Items in order: `Select...`, `Favorites` section header, `★ HEAD`, `★ <current_branch>`, `★ <remote>/<current_branch>`, hairline divider, `Local >`, `<remote>/... >` (per configured remote), and `All Branches`.
- **Search History Popover (`log-search-history-popover`)**:
  - Anchored directly beneath the search input (`w: 280px`, `rounded: 8px`, `popover_surface`, `popup_border`).
  - Pressing `Enter` records non-empty queries (deduplicated, MRU-ordered); clicking a history row immediately applies the query and closes the popover.
- **Overlay Discipline (Required for Pending Fixes)**:
  - All popovers must close on outside click, `Esc`, or opening another popover (`close_transient_popovers`).
  - High-density row popovers (such as `+N` Commit References) must render in a top-level deferred overlay clamped to window bounds so right edges and close buttons are never clipped.

---

## 6. Right-Dock Commit Inspector (`crates/app/src/views/diff.rs`)

- **Top Toolbar**: `Show Diff`, `Revert`, `History`, `View Options` popover (`Group By: Directory / Module`, `Layout: Show Details / Show Diff Preview`), `Expand All`, `Collapse All`.
- **Upper Pane (Changed Files Tree)**: Hierarchical directory tree with per-directory file counts and git status colors; clicking a file opens/activates its center Diff tab.
- **Draggable Horizontal Splitter**: Free vertical resizing between Changed Files and Commit Description (`commit_details_height_px`, dragged via `commit_details_drag`).
- **Lower Pane (Commit Description)**:
  - No circular avatar badge; compact header with commit subject, author, timestamp, and short SHA pill.
  - Independently scrollable body with **smart Git trailer folding** (`split_commit_body_and_trailers`): when `>= 2` trailers (`Signed-off-by:`, `Co-authored-by:`, `Reviewed-by:`, etc.) are present, they collapse behind a clean expandable toggle so long merge commits stay scannable.

---

## 7. Read-Only Syntax-Highlighted File Viewer (`crates/app/src/views/project_files.rs`)

- **Strict Read-Only Contract**: Displays raw source and configuration files with syntax highlighting only. No in-place editing and no rich document/Markdown rendering.
- **Meta Bar (`28px`, `panel_surface`, bottom `hairline_border`)**:
  - Left: Clickable breadcrumb (`src › views › project_files.rs`) that copies the relative path to clipboard on click.
  - Right: `Ln <N>` active line indicator (when a line is selected), language badge (`IntBadge::neutral`), total line count (or byte size), `Wrap` toggle pill (using active pill tokens when enabled), `Reload` icon button (`icons/ui/refresh.svg`, preserving wrap state and valid line selection), and `Read-only` badge.
- **Code Viewport (`editor_bg`)**:
  - Dynamic line-number gutter (`min 42px`, `digits * 8 + 24px`) with right `hairline_border`.
  - Clicking any row highlights the active line (`selected_inactive`) and promotes its line number to `text_bright` + `FontWeight::MEDIUM`.
  - `soft_wrap = false` preserves horizontal scrolling (`whitespace_nowrap()`); `soft_wrap = true` wraps long lines cleanly with expandable `min_h` rows.
  - **Syntax & Safety**: Dotfiles and config formats (`.env`, `.env.*`, `.gitignore`, `.dockerignore`, `.npmrc`, `.editorconfig`, `.ini`, `.conf`, `.properties`) map to highlighted syntax; files `> 2 MB` or containing NUL/non-UTF-8 bytes show a safe binary/oversized notice; text files `> 2,000` lines truncate cleanly with a footer notice.

---

## 8. Prioritized Polish Roadmap

### P0 — Visual & Interaction Parity Fixes
1. **`+N` Ref Overflow Popover Anchoring**: Move `Commit References` popover to a top-level clamped overlay anchored directly below the clicked ref cluster (fixes bottom detachment and right-edge clipping).
2. **Branch Filter Submenus & Persistence**: Wire `Local >` / `<remote>/... >` submenus and `Select...` multi-branch picker; persist Commit Log search history in `AppState`.
3. **Local Timezone Detection**: Replace hardcoded UTC+8 offset in `format_idea_commit_time` with the OS local timezone offset.

### P1 — Explorer, Viewer & Diff Ergonomics
1. **Project Tree Git Status & Keyboard Navigation**: Tint modified/untracked files in the Project tree using `WorkbenchState` git status; support `↑`/`↓`/`←`/`→`/`Enter` keyboard navigation.
2. **File Viewer In-File Find (`Ctrl+F`) & Line Copy**: Add lightweight read-only search highlight bar inside `render_file_viewer_pane` and right-click `Copy Path` / `Copy Line`.
3. **Diff Viewer Navigation**: Wire Previous/Next Hunk buttons + shortcuts and `Collapse Unchanged Fragments` foldable separators.

### P2 — Git Workflow Completion
1. **Tags Backend Integration**: Load real repository tags (`git tag --list --sort=-creatordate`) into the `Tags` section of both the Branches tool window and toolbar popup.
2. **Commit Context Menu Actions**: Implement `Cherry-Pick`, `Revert Commit`, `Reset Current Branch to Here...`, `New Branch...`, `Create Patch...`, and `View in Browser`.
3. **Shelf & Stash Tabs**: Wire full Stash browser (`git stash list`, diff preview, Apply/Pop/Drop) and local patch-based Shelf storage.

---

## 9. Verification & Release Quality Gates

Every UI polish batch must pass all four gates before packaging:

1. **Zero-Warning Lint**: `cargo clippy --workspace --all-targets --all-features -- -D warnings`
2. **Full Test Suite**: `cargo test --workspace --all-features` (all unit tests in `crates/app` using `#[core::prelude::v1::test]` to avoid `gpui::test` macro shadowing)
3. **Release GUI Binary**: `cargo build --release -p graft-app --features gui` copied to `dist/graft.exe`
4. **Visual Parity Spot-Check**: Verify dark & light modes, pill-tab padding/borders, crisp non-shadow button focus rings, popover edge clamping, and read-only file viewer wrap/reload/line-highlight behavior.
