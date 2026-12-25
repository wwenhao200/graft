# Graft vs. JetBrains Int UI Kit (Figma MCP) & Jewel Specification Audit & Technical Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans` to implement this plan task-by-task once approved by the user. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Align every custom component in `crates/ui-shell`, every token in `crates/theme-intui`, and every view consumer in `crates/app/src/views/` 1:1 with the official **Figma Int UI Kit / Int UI Icons** raw design specifications and JetBrains **`platform/jewel` (`IntUi*Styling.kt`) / `expUI_*.theme.json`** reference metrics.

**Architecture:** Fix foundational tokens (`crates/theme-intui`), typography/iconography/focus-ring primitives (`crates/ui-shell/src/components/palette.rs`, `assets.rs`), and `ui-shell` components first so visual compliance is enforced centrally. Then migrate the remaining ad-hoc controls and unscaled `px(...)` layouts in `crates/app/src/views/` onto the upgraded `ui-shell` primitives.

**Tech Stack:** Rust, GPUI (`gpui_kit` / `gpui-component`), `graft-theme-intui`, `graft-ui-shell`, `graft-app`.

**Spec Baseline:**
- Official Figma raw MCP node/code trees: **Int UI Kit (Community)** (`hzmORyixbSt2MIIvVSWjGc`: `Windows: Main window`, `Windows: Tool window`, `Toolbar`, `Tab`, `Table`, `Tree`, `Dialog`, `Alert`, `Input field`, `Spacing`, `Commit` `7920:73916`, `Git log` `7994:74132`, `Popup / Branches` `6451:81294`) & **Int UI Icons (Community)** (`XYzlzj7zhzIU54q4NW7Mj4`).
- Live Chrome Figma CDP read-only audit (`ui-capture/figma_live_audit.json`, file `hzmORyixbSt2MIIvVSWjGc`): cross-checked live page/section node IDs and Figma variable tokens across `Colors` (`6222-73687`), `Typography` (`733-46971`), `Spacing` (`7990-79465`), `Button` (`733-46953`: `Default Button` `7987-77173`, `Split Button` `7987-77208`, `Slim Button` `7987-78460`), `Checkbox` (`3590-81582`: `States` `7879-56922`, `Content` `7879-72014`), `Dropdown` (`3595-82599`: `Content / Default dropdown` `7905-66935`, `Content / Toolbar dropdown` `9390-67075`), `Tab` (`1114-53696`: `Regular tabs` `7892-55840`, `Editor tabs` `7892-54674`), `Tree` (`1113-52835`: `Themes`/`States` `7884-71982`), and `Popup` (`58-8661`: `Examples / Editor popups` `7884-59877`).
- Official JetBrains IntelliJ Community references: `platform/jewel` (`IntUiButtonStyling.kt`, `IntUiCheckboxStyling.kt`, `IntUiTextFieldStyling.kt`, `IntUiComboBoxStyling.kt`, `IntUiMenuStyling.kt`, `IntUiPopupContainerStyling.kt`, `IntUiSegmentedControlStyling.kt`, `IntUiSpeedSearchStyling.kt`, `IntUiBannerStyling.kt`) and `expUI_dark.theme.json` / `expUI_light.theme.json`.
- Project guardrails: `INT_UI_DESIGN.md` and `AGENTS.md` (commit baseline `9c8642a`).

---

## Global Constraints

- **Language & History:** All code, comments, docs, and commit messages in **English**; never rewrite Git history (`--amend`, `autosquash`, `force-push` forbidden).
- **Single Component Source of Truth (`AGENTS.md` §5):** Every interactive control in `crates/app/src/views/` MUST come from `graft_ui_shell::components`; zero hand-rolled `div()` dropdown pills, context menus, buttons, or alert shells.
- **100% Scaled Geometry (`AGENTS.md` §5):** Zero raw `px(...)` for text sizes, heights, widths, paddings, gaps, radii, or offsets in UI chrome (always `p.s(...)`, `p.font(...)`, `p.icon(...)`, or `p.code_s(...)` / `p.code_font(...)` in code surfaces; reserve raw `px(1.0)` strictly for `1px` hairlines and `-1px`/`-2px` border-overlap offsets).
- **GPUI 0.3 Prepaint Safety:** Never use `.hidden().group_hover(..., |s| s.flex())`; always attach `.on_click(...)` before `.overflow_scrollbar()`.
- **Full Verification Gate per Task:**
  1. `cargo fmt --all -- --check`
  2. `cargo clippy --workspace --all-targets -- -D warnings`
  3. `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  4. `python scripts/check-i18n.py`
  5. `cargo test --workspace --all-features`
  6. `cargo run -p graft-app --features gui -- --verify-ui` (for visual tasks)

## Corrections to Previous Audit Draft

Cross-checking the earlier draft of this document against the raw Figma MCP `get_design_context` output and JetBrains `IntUi*Styling.kt` uncovered four specification errors in the old plan that MUST be corrected before writing code:

1. **`IntButton` Default Horizontal Padding is `12px`, NOT `14px`:**
   - Raw Figma MCP `Commit` (`I7920:73931;146:52069`) specifies `px-[12px] py-[6px]` with a `48px` inner min-spacer (`12 + 48 + 12 = 72px` min-width, `28px` height).
   - `IntUiButtonStyling.kt:215, 224` confirms `PaddingValues(horizontal = 12.dp, vertical = 6.dp), minSize = DpSize(72.dp, 28.dp)` (Slim `24px`: `horizontal = 10..12.dp`, `minSize = DpSize(60.dp, 24.dp)`).
2. **Disabled Primary `IntButton` Must NOT Use Blue `disabled_accent_bg`:**
   - `IntUiButtonStyling.kt:70, 80, 106, 115` specifies `backgroundDisabled = Color.Unspecified` (transparent/no blue fill), `contentDisabled = gray(6)` (`#5A5D63` Dark) / `gray(8)` (`#A8ADBD` Light), and `borderDisabled = gray(4)` (`#43454A` Dark) / `gray(11)` (`#DFE1E5` Light) — identical to disabled `Apply` in IntelliJ Settings. Only `IntCheckbox` Checked-Disabled retains a muted fill.
3. **`Alert` (`IntAlertDialog`) Is Headless — Distinct from `Dialog` (`IntModalDialog`):**
   - Figma Int UI Kit `Alert` (`3342:79586`) has **no** `36px` top header bar and **no** top-right `×` close box. It is a `370px` (`440px` wide) card with `20px` padding, a left `32×32px` semantic dialog icon (`question` / `warning` / `error`), a right column (`16px/20px SemiBold` title + `13px/18px` body + optional checkbox), and OS-ordered footer buttons (`12px` gap; macOS `Cancel | Primary`, Windows `Primary | Cancel`).
4. **Figma `Medium (500)` Maps to Desktop `Regular (400 / FontWeight::NORMAL)`:**
   - The Figma Int UI Kit typography sheet explicitly documents that `UI/Default (13/16)` and `UI/Medium (12/16)` use `Inter Medium` in Figma solely to compensate for browser canvas antialiasing, and **must be implemented as `Regular (400)` in desktop applications**. Only styles explicitly named `Semibold` (`UI/Default semibold`, `UI/Medium semibold`, `H2`, `H1`) use `FontWeight::SEMIBOLD (600)`.

---

## Live Chrome Figma Calibration Summary (`ui-capture/figma_live_audit.json`)

Read-only inspection of the user's open Chrome Figma tab (`Int UI Kit (Community) (Copy)`) confirmed the following live section structure and Figma variable tokens against the audit below:

| Figma Page | Live Node IDs Verified | Key Tokens & Structural Confirmations |
| :--- | :--- | :--- |
| **Colors** | `6222-73687` | Confirmed collections: `UI`, `Editor`, `Light`, `Dark`, `Main Toolbar`, `UI Kit Markup`. |
| **Typography** | `733-46971` | Confirmed `Light/Gray/Gray 1 (Primary)`, `Gray 6/7/9/10/12/13/14`, `Light/Blue/Blue 2 & 4`, and `Editor/Light/{Constant,Keyword,Number}`. |
| **Spacing** | `7990-79465`, `8012-75166` | Confirmed `40px` header stack cadence and spacing sections matching `FORM_*` / `DIALOG_*` metrics. |
| **Button** | `733-46953`, `7987-77173` (Default), `7987-77208` (Split), `7987-78460` (Slim) | Confirmed `Dark/Blue/Blue 6 (Primary)` + **`Dark/Blue/Blue 9`** split divider on `Split Button`, `Light/Blue/Blue 4 (Primary)`, `Dark/Gray/Gray 2/5/7/8/12/13/14`, `Light/Gray/Gray 1/7/8/10/14`. |
| **Checkbox** | `3590-81582`, `7879-56922` (States), `7879-72014` (Content) | Confirmed `Dark/Blue/Blue 6 (Primary)`, `Light/Blue/Blue 4 (Primary)`, `Dark/Gray/Gray 3/7/8/12/14`, `Light/Gray/Gray 1/6/7/8/10/14`. |
| **Input field** | Calibrated via Figma MCP (`hzmORyixbSt2MIIvVSWjGc`) + `IntUiTextFieldStyling.kt` | Left Pages viewport scrolled past `Input field` during CDP pass; all metrics (`28px` height, `4px` radius, `2px` vector focus, no hover border brighten) verified from MCP + Jewel source. |
| **Dropdown** | `3595-82599`, `7905-66935` (Default), `9390-67075` (Toolbar) | Confirmed **two distinct dropdown designs**: `Default dropdown` uses `Light/Gray/Gray 14 (White)` fill + `Gray 6 (Stroke)` (`combo_bg = #FFFFFF`), whereas `Toolbar dropdown` is borderless/transparent at rest (`Light/Gray/Gray 1 & 7` only). |
| **Tab** | `1114-53696`, `7892-55840` (Regular), `7892-54674` (Editor) | Confirmed `Regular tabs` vs `Editor tabs` split, `Dark/Blue/Blue 6`, `Light/Blue/Blue 4 & 12`, `Dark/Gray/Gray 3/6/9/11/12`, `Light/Gray/Gray 1/7/8/9/12/14`. |
| **Tree** | `1113-52835`, `7884-71982` (Themes/States) | Confirmed active/inactive selection tokens: `Dark/Blue/Blue 2` & `Dark/Gray/Gray 4` (Dark); `Light/Blue/Blue 11` & `Light/Gray/Gray 11` (Light). |
| **Popup** | `58-8661`, `7884-59877` (Editor popups) | Confirmed `Light/Gray/Gray 14 (White)` & `Gray 13/12/11/10/9/7/6/1`, `Dark/Gray/Gray 3/12`, `Dark/Blue/Blue 1/8`, `Light/Blue/Blue 4/11/12/14`. |

---

## 1. Colors, Surfaces & Shadows (`crates/theme-intui` & `palette.rs`)

| Token / Area | Official Figma Int UI Kit & `expUI` Spec | Current Graft Code (`9c8642a`) | Required Modification |
| :--- | :--- | :--- | :--- |
| **Window / Islands Surfaces** | Dark: `#1E1F22` canvas, `#2B2D30` frame, `#191A1C` island; Light: `#F7F8FA` canvas, `#EEF0F4` frame, `#FFFFFF` island; borderless floating islands | `crates/theme-intui/src/lib.rs` & `workbench.rs::wrap_island` | **Aligned** |
| **Internal Dividers (`island_border` vs `hairline_border`)** | Uniform `Gray4` `#393B40` (Dark) / `Gray12` `#EBECF0`–`#D3D5DB` (Light) | Dark `island_border = #323438` vs `hairline_border = #393B40` | **Fix:** Unify Dark `island_border` to `#393B40` so internal headers/toolbars match panel dividers |
| **ComboBox Fill (`combo_bg`)** | `expUI_light.theme.json:225`: `#FFFFFF` (`White`); `expUI_dark.theme.json:254`: `#2B2D30` / `#393B40` | `dropdown.rs:190` uses `t.panel_surface` (`#F7F8FA` in Light — renders light-gray boxes instead of crisp white!) | **Fix:** Add `combo_bg` token (`#2B2D30` Dark, `#FFFFFF` Light) |
| **Button Disabled & Pressed Borders** | `IntUiButtonStyling.kt`: disabled border `#43454A` Dark / `#DFE1E5` Light; outlined pressed border `#6F737A` Dark / `#818594` Light; Primary Split divider `Blue10` `#83ACFC` Dark / `Blue8` `#88ADF7` Light | Missing `disabled_border`, `control_border_pressed`, and `accent_split_divider` (currently uses dark `#375FAD` on split divider and blue `focus_ring` on Secondary press) | **Fix:** Add `disabled_border`, `control_border_pressed`, and `accent_split_divider` to `IntUiTokens` |
| **Light Banner Fills & Borders** | Figma `Colors`: Info `#F5F8FE`/`#C2D6FC`, Success `#F2FCF3`/`#C5E5CC`, Warning `#FFFAEB`/`#FEE6B1`, Error `#FFF7F7`/`#FAD4D8` | `crates/theme-intui/src/lib.rs:483-490` uses ad-hoc `#EDF3FF`/`#E6F7EA`/`#FFF8E6`/`#FFECEC` | **Fix:** Update Light `banner_*_bg` and `banner_*_border` to exact Figma Int UI tokens |
| **Popup / Notification Drop Shadow** | Figma `Popup` & `IntUiPopupContainerStyling.kt:31`: `(0, 6)` blur `20px`, Dark `rgba(0,0,0,0.45)`, Light `#91919178` | `palette.rs:132`: unscaled `px(6.0)`/`px(20.0)` and harsh black `rgba(0,0,0,0.24)` in Light mode | **Fix:** Scale shadow offset/blur via `self.s(...)` and use `0x91919178` in Light mode |

---

## 2. Typography, Line Heights & Iconography (`palette.rs` & `assets.rs`)

| Area | Official Figma Int UI Kit & Icons Spec | Current Graft Code (`9c8642a`) | Required Modification |
| :--- | :--- | :--- | :--- |
| **Font Weights** | `Regular (400)` for buttons, split buttons, unselected tabs, segmented controls, branch pills, inputs, menus; `Semibold (600)` only for active tabs, panel titles, dialog/alert titles, section headers | `FontWeight::MEDIUM` overused in `IntButton`, `IntSplitButton`, unselected `IntPanelHeader` tabs, `IntSegmentedControl`, `IntBadge`, `IntBranchPill` | **Fix:** Replace non-spec `FontWeight::MEDIUM` with `FontWeight::NORMAL` across `ui-shell` |
| **Explicit Scaled Line Heights** | `13/16` UI single-line, `12/16` secondary, `13/18` Paragraph (banners, dialogs, alerts, toast body), `11/14` micro/badge, `16/20` H2 heading, `13/22` Commit editor mono (`1461/output.txt:216`) | Most components omit `.line_height(...)` | **Fix:** Add `IntUiPalette::line_height(base_px)` and `code_line_height(base_px)` and apply across multi-line & editor components |
| **Semantic Status & Chrome Icons** | Crisp `16×16` (`1px` stroke) `info`, `warning`, `error`, `success`, `moreVertical`; `32×32` (`IconSize::Xl`) Alert status icons (`question`, `warning`, `error`, `info`); `20×20` (`1.5px` stroke) stripe icons | `banner.rs` & `toast.rs` use wrong placeholders (`search.svg` for Info, `lock.svg` for Warning, `close.svg` for Error!); `stripes.rs:26` uses `16×16` `icons/ui/folder.svg` in Left Stripe instead of a `20×20` stripe SVG | **Fix:** Add authentic `info.svg`, `warning.svg`, `error.svg`, `success.svg`, `question.svg`, `more-vertical.svg`, and `stripe/project_20x20.svg`; register in `assets.rs`; add `IconSize::Xl = 32.0` |

---

## 3. Component-by-Component Discrepancies (`crates/ui-shell/src/components/`)

### 3.1 Focus Ring Architecture (All Focusable Controls)
- **Problem:** `IntCheckbox` (`checkbox.rs:135`), `IntTextField` (`input.rs:16, 181`), `IntTextArea` (`input.rs:323`), and `IntDropdown` (`dropdown.rs:174`) still use `BoxShadow { spread_radius: px(2.0) }`, which does not scale with `ui_scale`, gets clipped or rendered muddy, and lacks the `1px` inner cutout on filled controls. Meanwhile, `IntButton` Secondary (`button.rs:219`), `IntSplitButton` Secondary (`button.rs:451`), and `IntIconButton` (`button.rs:761`) only draw a `1px` focus border instead of Int UI's `2px` (`GlobalMetrics.outlineWidth = 2.dp`), while `IntLink` (`button.rs:556`) and `IntListRow` (`list_row.rs:236`) add `.border_1()` conditionally on focus, shifting layout by `1px`.
- **Modification:** Introduce a shared zero-shift vector focus ring module `crates/ui-shell/src/components/focus_ring.rs` with two helpers:
  1. `focus_ring_outlined(radius_px: f32, color: u32, p: &IntUiPalette) -> Div` — absolute `inset(px(-1.0))` overlay with `border_2()` and scaled radius `p.s(radius_px + 1.0)` (`0px` layout shift over `1px`-bordered or borderless controls).
  2. `focus_ring_filled(radius_px: f32, ring_color: u32, gap_color: u32, p: &IntUiPalette) -> Div` — absolute `inset(px(-2.0))` `2px` outer ring + `1px` `focus_ring_inner` cutout gap for filled Primary/Danger buttons, Primary split buttons, and Checked/Indeterminate checkboxes (`20×20` outer ring with `4.5px` radius around the `16×16` `3px`-radius checkbox).

### 3.2 `button.rs` (`IntButton`, `IntSplitButton`, `IntIconButton`, `IntLink`)
- **Problems:**
  1. `IntButton` uses `CONTROL_PADDING_X_PX = 10` (`5px` icon gap) instead of `BUTTON_PADDING_X_PX = 12` (`6px` icon gap; compact `10px` pad, `60px` min-width).
  2. `IntButton` line 246 applies `.active(|s| ... .border_1().border_color(rgb(t.focus_ring)))` to **all** variants — causing a `1px` layout jump when pressing `Ghost` buttons and an out-of-spec blue outline flash when pressing `Secondary` buttons.
  3. `IntButton` disabled Primary/Danger lacks the `1px` `disabled_border` (`#43454A` Dark / `#DFE1E5` Light) specified by `IntUiButtonStyling.kt:106, 115`.
  4. `IntSplitButton` uses `8px` primary padding and `22px` trigger width (spec: `12px` and `24px`), lacks an inner `rounded(4px) + overflow_hidden()` clip container so segment hover backgrounds bleed square over the `4px` outer corners, and uses dark `accent_pressed` (`#375FAD`) instead of light-blue `accent_split_divider` (`#83ACFC` / `#88ADF7`) for the vertical separator.
  5. `IntLink` and `IntIconButton` shift by `1px` or draw only `1px` focus outlines.
- **Modifications:** Apply `BUTTON_PADDING_X_PX = 12`, variant-specific `.active()` (borderless `pressed_surface` on `Ghost`; `pressed_surface` + `control_border_pressed` on `Secondary`; `accent_pressed`/`danger` on filled), `1px` `disabled_border` with `bg = None` on disabled `Primary`/`Secondary`/`Danger`, inner clip wrapper + `accent_split_divider` on `IntSplitButton`, and zero-shift `2px` focus overlays across all four button types.

### 3.3 `checkbox.rs` & `segmented.rs` (`IntCheckbox`, `IntSegmentedControl`)
- **Problems:**
  1. `IntCheckbox` uses `BoxShadow` focus halo and `5px` label gap (spec: `8px` default / `6px` compact).
  2. `IntSegmentedControl` hardcodes `24px` height, `12px` `FontWeight::MEDIUM` text (spec: `13px` `FontWeight::NORMAL`, `28px` default / `24px` compact), and lacks `.focused(bool)` / `.disabled(bool)`.
- **Modifications:** Wire `focus_ring_filled` (Checked/Indeterminate) and `focus_ring_outlined` (Unchecked) into `IntCheckbox` with `8px`/`6px` gap; upgrade `IntSegmentedControl` to `13px` `FontWeight::NORMAL`, add `.default_size()` (`28px`) + `.compact()` (`24px`), `.focused(bool)`, and `.disabled(bool)`.

### 3.4 `input.rs` & `dropdown.rs` (`IntTextField`, `IntTextArea`, `IntDropdown`)
- **Problems:**
  1. `IntTextField`, `IntTextArea`, and `IntDropdown` all use `BoxShadow` focus halos.
  2. `IntTextField` (`input.rs:178`) and `IntDropdown` (`dropdown.rs:197`) brighten borders on hover (`segmented_selected_border`), whereas `IntUiTextFieldStyling.kt` and `IntUiComboBoxStyling.kt` keep `borderHovered == border`.
  3. `IntTextArea` (`input.rs:325`) puts `.overflow_hidden()` on the outer border box, clipping any outer `2px` focus overlay.
  4. `IntTextField` has no slot for embedded leading trigger (`Search History` `Q⌄`) or inline trailing toggle extensions (`Cc`, `.*`) required by Figma `Input / Search` (`1462/output.txt`), forcing `commit_log.rs` to hand-roll external `div` buttons.
  5. `IntDropdown` uses gray `panel_surface` in Light mode instead of `#FFFFFF` (`combo_bg`), uses symmetric `10px` padding with a tiny `12px` chevron instead of `(left 9px, right 6px)` + `16×16` chevron (`IntUiComboBoxStyling.kt:213`), and lacks a borderless **`Toolbar / Dropdown`** variant (forcing `diff.rs` to render heavy boxed ComboBoxes in its toolbar and `commit_log.rs` to hand-roll `inline_filter_pill` `div`s).
- **Modifications:**
  - Replace all `BoxShadow` halos with `focus_ring_outlined`; remove hover border brightening on `IntTextField` and `IntDropdown` ComboBox; move `IntTextArea` `.overflow_hidden()` to an inner child wrapper.
  - Add `.leading_widget(el)` and `.trailing_extension(el)` on `IntTextField`.
  - Switch `IntDropdown` ComboBox fill to `t.combo_bg`, update padding/chevron to `(9px, 6px)` + `IconSize::Md` (`Sm` when compact), and add `IntDropdown::toolbar(mut self)` (`24px` height, transparent at rest, `hover_surface` `4px` pill on hover/open, `6px` horizontal pad, `12px`/`13px` label + chevron).

### 3.5 `panel_header.rs` & `list_row.rs` (`IntPanelHeader`, `IntListRow`)
- **Problems:**
  1. **Single-View Pill Bug (`panel_header.rs:117-149`):** When `tabs.is_empty()` (single-view tool windows like `Project`, `Worktrees`, `Branches`, `Agents`), `IntPanelHeader` wraps the title inside a filled/bordered tab pill (`bg(pill_bg).border_1()`). In official Figma `Commit` / `Project` (`1461/output.txt:98`) and IntelliJ Islands (`Notifications`), **single-view tool windows render a plain `13px SemiBold` header label without a pill box**; tab pills only appear when multiple views share a header (`Commit | Shelf | Stash`, `Log | Console | Reflog`).
  2. `IntPanelHeader` lacks `.window_active(bool)` (so active tab pills stay blue when the OS window is unfocused), uses `FontWeight::MEDIUM` on unselected tabs instead of `NORMAL`, and uses `.compact()` (`22×22`, `14px`) on the collapse `-` button instead of `.toolbar()` (`24×24`, `16px`).
  3. `IntListRow` (`list_row.rs:236`) adds `.border_1()` conditionally when `focused`, shifting row children by `1px`.
- **Modifications:** Render plain `13px SemiBold` title + optional `IntBadge` when `tabs.is_empty()`; add `.window_active(bool)` to dim active tab pills to `island_tab_inactive_bg/border` on window blur; use `FontWeight::NORMAL` on unselected tabs and `.toolbar()` on collapse button; switch `IntListRow` focus border to zero-shift inset overlay.

### 3.6 `overlay.rs`, `context_menu.rs`, `banner.rs`, `toast.rs`, `speed_search.rs`
- **Problems:**
  1. **Missing `IntAlertDialog`:** `overlays.rs::render_confirm_modal` uses `IntModalDialog` with a `36px` header bar and Windows `40×36px` red-hover `×` close button instead of Figma's headless `Alert` (`3342:79586`) with left `32×32` status icon and OS-ordered buttons.
  2. `IntModalDialog` (`overlay.rs:334-365`) hardcodes `20px / 6px / 12px / 14px` instead of `DIALOG_PADDING_X_PX (20)`, `DIALOG_PADDING_Y_PX (16)`, `DIALOG_FOOTER_HEIGHT_PX (56)`, `BUTTON_GROUP_GAP_PX (12)`.
  3. `IntPopoverCard` Advertiser footer (`overlay.rs:101-116`) draws a hard `border_t_1()` with `11px` text instead of Figma `Popup / Cell / Footer` (`1463/output.txt:69`) borderless subtle footer band (`py: 6px`, `12px` `text_muted`).
  4. `IntContextMenu` (`context_menu.rs:241-242`) uses unscaled `.top(px(self.top_px)).left(px(self.left_px))`, lacks `.occlude()` + right-click/scroll stop-propagation on its backdrop, uses `p(4)` + `14px` icon + `11px` mono shortcut instead of `MenuMetrics` (`px: 6, py: 7`, row `px: 10, min_h: 24`, `16px` icon/checkmark gutter, `mx: 12, my: 4` separator, `12px` UI shortcut with hover contrast promotion), and lacks `checked: Option<bool>` / `has_submenu: bool` (which forced `diff.rs:1900-2090` to hand-roll a custom menu!).
  5. `IntBanner` & `IntToast` use wrong placeholder SVGs (`search.svg`, `lock.svg`, `close.svg`); `IntToast` wraps its icon in an extra `18×18` gray circle; `IntBanner` lacks a full-width `.docked()` (`0px` radius, `border_b_1`) mode alongside `.inline_card()` (`8px` radius).
  6. `IntSpeedSearchBar` (`speed_search.rs:51`) uses a `1px` blue `focus_ring` border when matched instead of `expUI` `SpeedSearch.borderColor` (`hairline_border` `#393B40` Dark / `#D3D5DB` Light, `error_border` `#DB5C5C` on no-match) over `island_bg`.
- **Modifications:** Implement `IntAlertDialog`; wire `DIALOG_*` & `FORM_*` constants into `IntModalDialog`; polish `IntPopoverCard` footer; upgrade `IntContextMenu` backdrop, scaling, `MenuMetrics`, checkmarks, and submenu chevrons; wire authentic `16×16` status icons into `IntBanner` and `IntToast` (removing `IntToast`'s gray circle); fix `IntSpeedSearchBar` surface & border tokens.

### 3.7 `crates/app/src/views/` Consumer & Scaling Violations
- **Problems:**
  1. `stripes.rs:26`: Left Stripe `Project` button uses `16×16` `icons/ui/folder.svg` instead of `20×20` `icons/ui/stripe/project_20x20.svg`.
  2. `workbench.rs:3729, 3734`: `wrap_island` uses unscaled `.p(px(3.0))` (`6px` gap vs. official `4px` `p.s(2.0)`) and unscaled `.rounded(px(ISLAND_RADIUS_PX as f32))`; docked `IntPanelHeader` calls do not pass `.window_active(window_active)`.
  3. `diff.rs:1592-1740, 1900-2090`: `diff_toolbar` uses `.bg(rgb(t.panel_surface))` (creating a gray stripe inside the `#191A1C` island instead of sitting on `t.island_bg` like `changes.rs` and `commit_log.rs`), uses `56px`-wide `"↑"`/`"↓"` text `IntButton`s instead of `24×24` `IntIconButton::toolbar()`, uses boxed ComboBox `IntDropdown::compact()` toggles instead of `IntDropdown::toolbar()` menus, and hand-rolls `diff-settings-popover-layer` instead of `IntContextMenu`.
  4. `commit_log.rs:882`: Hand-rolls `inline_filter_pill` `div`s instead of `IntDropdown::toolbar()`.
  5. `overlays.rs`: Confirmation modal uses `IntModalDialog` with header bar instead of headless `IntAlertDialog`.
  6. ~60 remaining unscaled `px(...)` calls across `agents.rs`, `bottom_panels.rs`, `changes.rs`, `commit_log.rs`, `diff.rs`, `overlays.rs`, and `toolbar.rs`.

---

## Review Focus

1. **Zoom Scaling (`UI Font 16px–20px` / `UI Zoom 125%–175%`):** Focus overlays (`-1px` / `-2px`), context menu coordinates, island corner radii (`p.s(10.0)`), and alert/dialog footers must never clip `24px`/`28px` buttons or overflow viewport bounds.
2. **Clipped Focus Rings on Scrollable/Clipped Containers:** `IntTextArea` and `IntSplitButton` must keep `.overflow_hidden()` on an **inner** child wrapper so the outer `2px` focus ring at `inset(-1px)` / `inset(-2px)` renders completely unclipped.
3. **Light Theme Contrast Parity:** `IntDropdown` ComboBox (`#FFFFFF` on `#EEF0F4`/`#F7F8FA` or `#C9CCD6` border on `#FFFFFF`), Light `IntBanner` tints, and `#91919178` popup shadows must remain crisp and legible in `IntUiMode::Light`.
4. **Window Blur (`!window.is_window_active()`):** Both center editor tabs and all left/right/bottom `IntPanelHeader` multi-tab pills must dim uniformly to `island_tab_inactive_bg/border` without dimming text readability below AA contrast.
5. **Modal & Context Menu Event Isolation:** `IntAlertDialog` and `IntContextMenu` backdrops must call `.occlude()` and stop `MouseButton::Left`, `MouseButton::Right`, and `on_scroll_wheel` propagation so clicks/scrolls never leak into underlying lists or diff editors.

---

## Sequential Implementation Tasks

### Task 1: Foundational Tokens, Typography Helpers & Authentic Int UI Icons

**Files:**
- Modify: `crates/theme-intui/src/lib.rs`
- Modify: `themes/int-ui-dark.json`
- Modify: `themes/int-ui-light.json`
- Modify: `crates/ui-shell/src/lib.rs`
- Modify: `crates/ui-shell/src/components/palette.rs`
- Create: `crates/app/assets/icons/ui/info.svg`, `warning.svg`, `error.svg`, `success.svg`, `question.svg`, `more-vertical.svg`, `stripe/project_20x20.svg`
- Modify: `crates/app/src/assets.rs`

**Interfaces:**
- Produces in `IntUiTokens`: `combo_bg: u32`, `disabled_border: u32`, `control_border_pressed: u32`, `accent_split_divider: u32`, updated Dark `island_border = 0x393B40`, and Figma-exact Light `banner_{info,success,warning,error}_{bg,border}`.
- Produces in `crates/ui-shell/src/lib.rs`: `BUTTON_PADDING_X_PX = 12`, `BUTTON_MIN_WIDTH_PX = 72`, `BUTTON_MIN_WIDTH_COMPACT_PX = 60`, `DIALOG_FOOTER_HEIGHT_PX = 56`, `FORM_GROUP_GAP_PX = 20`, `FORM_ITEM_GAP_PX = 8`, `FORM_INLINE_GAP_PX = 16`, `FORM_INDENT_PX = 20`, `BUTTON_GROUP_GAP_PX = 12`, `ISLAND_GAP_SIDE_PX: f32 = 2.0`.
- Produces in `IntUiPalette`: `line_height(&self, base_px: f32) -> Pixels`, `code_line_height(&self, base_px: f32) -> Pixels`, scaled `overlay_shadow(&self)` with Light `#91919178`, and `IconSize::Xl` (`32.0`).

- [ ] **Step 1: Write failing unit tests in `crates/theme-intui/src/lib.rs`, `crates/ui-shell/src/lib.rs`, and `crates/app/src/assets.rs`**
  Assert:
  - Dark `island_border == 0x393B40`, `disabled_border == 0x43454A`, `control_border_pressed == 0x6F737A`, `accent_split_divider == 0x83ACFC`, `combo_bg == 0x2B2D30`.
  - Light `combo_bg == 0xFFFFFF`, `disabled_border == 0xDFE1E5`, `control_border_pressed == 0x818594`, `accent_split_divider == 0x88ADF7`, `banner_info_bg == 0xF5F8FE`, `banner_info_border == 0xC2D6FC`, `banner_warning_bg == 0xFFFAEB`, `banner_error_bg == 0xFFF7F7`, `banner_success_bg == 0xF2FCF3`.
  - `BUTTON_PADDING_X_PX == 12`, `DIALOG_FOOTER_HEIGHT_PX == 56`, `FORM_GROUP_GAP_PX == 20`, `BUTTON_GROUP_GAP_PX == 12`, `IconSize::Xl.px_f32() == 32.0`.
  - `Assets::get` resolves all 7 new SVGs (`icons/ui/info.svg`, `warning.svg`, `error.svg`, `success.svg`, `question.svg`, `more-vertical.svg`, `icons/ui/stripe/project_20x20.svg`) as non-empty valid `<svg` bytes.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p graft-theme-intui -p graft-ui-shell -p graft-app --all-features`
- [ ] **Step 3: Implement tokens, geometry constants, `IntUiPalette` helpers, and 7 SVG assets**
- [ ] **Step 4: Run full Dual-Clippy + test gate**
  Run: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-theme-intui -p graft-ui-shell -p graft-app --all-features`
- [ ] **Step 5: Commit**
  `git commit -m "feat(ui-shell): align Int UI tokens, spacing metrics, and semantic SVG icons"`

---

### Task 2: Unified Zero-Shift `2px` Vector Focus Rings, Buttons & Selection Controls

**Files:**
- Create: `crates/ui-shell/src/components/focus_ring.rs`
- Modify: `crates/ui-shell/src/components/mod.rs`
- Modify: `crates/ui-shell/src/components/button.rs`
- Modify: `crates/ui-shell/src/components/checkbox.rs`
- Modify: `crates/ui-shell/src/components/segmented.rs`
- Modify: `crates/ui-shell/src/components/badge.rs`

**Interfaces:**
- Consumes: Task 1 tokens (`BUTTON_PADDING_X_PX`, `disabled_border`, `control_border_pressed`, `accent_split_divider`).
- Produces:
  - `focus_ring_outlined(radius_px: f32, color: u32, p: &IntUiPalette) -> Div`
  - `focus_ring_filled(radius_px: f32, ring_color: u32, gap_color: u32, p: &IntUiPalette) -> Div`
  - `IntSegmentedControl::default_size(self)`, `compact(self)`, `focused(self, bool)`, `disabled(self, bool)`.

- [ ] **Step 1: Write unit tests in `focus_ring.rs`, `button.rs`, `checkbox.rs`, and `segmented.rs`**
  Test helper geometry/color resolution across Dark & Light modes and `ui_scale` (`1.0` and `1.5`):
  - Disabled `IntButton` (`Primary`, `Secondary`, `Danger`, `Ghost`): `Primary`/`Secondary`/`Danger` resolve to `(bg: None, border: Some(t.disabled_border), fg: t.disabled_fg)`; `Ghost` resolves to `(bg: None, border: None, fg: t.disabled_fg)`.
  - Pressed `IntButton`: `Ghost` has `border: None`; `Secondary` has `border: Some(t.control_border_pressed)` (never `t.focus_ring`).
  - `IntSplitButton` primary divider resolves to `t.accent_split_divider`.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p graft-ui-shell --all-features`
- [ ] **Step 3: Implement `focus_ring.rs` and update `button.rs`, `checkbox.rs`, `segmented.rs`, and `badge.rs`**
  - Remove `BoxShadow` focus ring from `checkbox.rs`; use `focus_ring_filled` (`4.5px` outer radius) when Checked/Indeterminate and `focus_ring_outlined` (`3.0px` radius) when Unchecked; bump default checkbox label gap to `8px` (`6px` compact).
  - Update `IntButton`, `IntSplitButton` (with inner `overflow_hidden()` clip wrapper + `12px`/`24px` segments), `IntIconButton`, `IntLink`, `IntSegmentedControl` (`13px`), and `IntBadge`/`IntBranchPill` (`FontWeight::NORMAL`).
- [ ] **Step 4: Run Dual-Clippy + test gate**
  Run: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-ui-shell --all-features`
- [ ] **Step 5: Commit**
  `git commit -m "fix(ui-shell): unify zero-shift 2px vector focus rings across buttons and selection controls"`

---

### Task 3: Text Inputs, Search Extensions & ComboBox / Toolbar Dropdowns

**Files:**
- Modify: `crates/ui-shell/src/components/input.rs`
- Modify: `crates/ui-shell/src/components/dropdown.rs`
- Modify: `crates/ui-shell/src/components/mod.rs`

**Interfaces:**
- Consumes: `combo_bg` (Task 1), `focus_ring_outlined` (Task 2).
- Produces:
  - `IntTextField::leading_widget(self, impl IntoElement)` and `IntTextField::trailing_extension(self, impl IntoElement)`
  - `IntDropdown::toolbar(self) -> Self` (borderless `24px` `Toolbar / Dropdown` trigger with hover/open pill and popup menu).

- [ ] **Step 1: Write unit tests in `input.rs` and `dropdown.rs`**
  Assert:
  - Zero `BoxShadow` usage in `input.rs` and `dropdown.rs` focus paths; normal focus resolves `t.focus_ring`, error focus resolves `t.error_border`.
  - `IntDropdown` ComboBox trigger background resolves to `#FFFFFF` in Light mode and `#2B2D30` in Dark mode; `IntDropdown::toolbar()` resolves to transparent rest fill and `border: None`.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p graft-ui-shell --all-features`
- [ ] **Step 3: Update `input.rs` and `dropdown.rs`**
  - Replace `input_focus_ring` / `focus_halo` `BoxShadow` with `focus_ring_outlined`.
  - Remove hover border brightening on `IntTextField` and `IntDropdown` ComboBox.
  - Move `IntTextArea` `.overflow_hidden()` onto an inner content wrapper so outer focus rings never clip; apply `p.code_line_height(22.0)` when monospace.
  - Add `.leading_widget(...)` and `.trailing_extension(...)` to `IntTextField`.
  - Update `IntDropdown` ComboBox to `t.combo_bg`, asymmetric `(9px, 6px)` padding (`(8px, 5px)` compact), `IconSize::Md` (`Sm` compact) chevron, and implement `.toolbar()` mode.
- [ ] **Step 4: Run Dual-Clippy + test gate**
  Run: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-ui-shell --all-features`
- [ ] **Step 5: Commit**
  `git commit -m "fix(ui-shell): align text inputs and dropdowns with Int UI ComboBox and Toolbar specs"`

---

### Task 4: Overlays, Headless `IntAlertDialog`, `IntContextMenu` & Feedback Components

**Files:**
- Modify: `crates/ui-shell/src/components/overlay.rs`
- Modify: `crates/ui-shell/src/components/context_menu.rs`
- Modify: `crates/ui-shell/src/components/banner.rs`
- Modify: `crates/ui-shell/src/components/toast.rs`
- Modify: `crates/ui-shell/src/components/speed_search.rs`
- Modify: `crates/ui-shell/src/components/mod.rs`

**Interfaces:**
- Consumes: Task 1 dialog/spacing tokens & status SVGs (`info.svg`, `warning.svg`, `error.svg`, `success.svg`, `question.svg`).
- Produces:
  - `IntAlertKind` (`Question`, `Warning`, `Error`, `Info`) and `IntAlertDialog` in `overlay.rs` (re-exported from `graft_ui_shell::components`):
    - `IntAlertDialog::new(id: impl Into<ElementId>, title: impl Into<SharedString>, body: impl Into<SharedString>, palette: &IntUiPalette) -> Self`
    - `.kind(IntAlertKind)`, `.wide(bool)`, `.checkbox(impl IntoElement)`, `.primary_action(impl IntoElement)`, `.secondary_action(impl IntoElement)`, `.tertiary_action(impl IntoElement)`, `.on_cancel(...)` (renders OS-native button order: macOS `Secondary | Primary`, Windows `Primary | Secondary`).
  - `IntBanner::docked(self)` vs default inline card (`8px` radius).
  - `IntMenuItem::Action` extended with `.checked(Option<bool>)` and `.submenu(bool)` builder helpers.

- [ ] **Step 1: Write unit tests in `overlay.rs`, `context_menu.rs`, `banner.rs`, `toast.rs`, and `speed_search.rs`**
  Assert:
  - `IntBannerKind` & `IntToast` icon mapping resolves to `icons/ui/{info,warning,error,success}.svg` (never `search.svg`, `lock.svg`, or `close.svg`).
  - `IntAlertDialog` button ordering helper returns `[Primary, Secondary]` on Windows and `[Secondary, Primary]` on macOS, and defaults to `ALERT_WIDTH_DEFAULT_PX` (`370`) / `ALERT_WIDTH_WIDE_PX` (`440`).
  - `IntSpeedSearchBar` border resolves to `t.hairline_border` on match and `t.error_border` on no-match.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p graft-ui-shell --all-features`
- [ ] **Step 3: Implement `IntAlertDialog` and upgrade `IntModalDialog`, `IntPopoverCard`, `IntContextMenu`, `IntBanner`, `IntToast`, and `IntSpeedSearchBar`**
  - Wire `DIALOG_PADDING_X_PX`, `DIALOG_PADDING_Y_PX`, `DIALOG_FOOTER_HEIGHT_PX`, `BUTTON_GROUP_GAP_PX` into `IntModalDialog`; make `IntPopoverCard` advertiser footer borderless (`py: 6px`, `12px` text).
  - Scale `IntContextMenu` coordinates, add `.occlude()` + right-click/scroll stop-propagation on backdrop, apply `MenuMetrics` (`px: 6, py: 7`, row `px: 10`, `IconSize::Md` gutter, `mx: 12, my: 4` separator, hover shortcut contrast), and add checkmark/submenu indicators.
  - Wire real `16×16` semantic SVGs into `IntBanner` (`13/18` line height + `.docked()`) and `IntToast` (remove `18×18` gray circle wrapper); update `IntSpeedSearchBar` border/background.
- [ ] **Step 4: Run Dual-Clippy + test gate**
  Run: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-ui-shell --all-features`
- [ ] **Step 5: Commit**
  `git commit -m "feat(ui-shell): add headless IntAlertDialog and polish menus, banners, and toasts"`

---

### Task 5: `IntPanelHeader` Single-View vs. Multi-Tab Mode & `IntListRow` Zero-Shift Focus

**Files:**
- Modify: `crates/ui-shell/src/components/panel_header.rs`
- Modify: `crates/ui-shell/src/components/list_row.rs`

**Interfaces:**
- Produces:
  - `IntPanelHeader::window_active(self, active: bool) -> Self` (default `true`)
  - Plain `13px SemiBold` header label (no pill box) when `tabs.is_empty()`; Islands tab pills only when `!tabs.is_empty()`, dimming active tab pill to `island_tab_inactive_bg/border` when `!window_active`.

- [ ] **Step 1: Write unit tests in `panel_header.rs` and `list_row.rs`**
  Assert:
  - `IntPanelHeader` pill style resolver returns `None` (no pill fill/border) in single-title mode (`tabs.is_empty()`), active blue pill when `pane_focused && window_active`, and neutral inactive pill when `!pane_focused || !window_active`.
- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p graft-ui-shell --all-features`
- [ ] **Step 3: Update `panel_header.rs` and `list_row.rs`**
  - Remove pill box wrapper in `IntPanelHeader` when `tabs.is_empty()`; add `.window_active(bool)`; change unselected tab weight to `FontWeight::NORMAL`; switch collapse `-` button from `.compact()` to `.toolbar()`.
  - Replace conditional `.border_1()` on `IntListRow` focused state with zero-shift `focus_ring_outlined` / inset overlay.
- [ ] **Step 4: Run Dual-Clippy + test gate**
  Run: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo clippy --workspace --all-targets --all-features -- -D warnings; cargo test -p graft-ui-shell --all-features`
- [ ] **Step 5: Commit**
  `git commit -m "fix(ui-shell): refine IntPanelHeader single-title mode, window blur state, and list focus"`

---

### Task 6: App Views Migration (`IntAlertDialog`, `IntDropdown::toolbar`, `IntContextMenu`, Stripe SVG & Zero Raw `px(...)` Sweep)

**Files:**
- Modify: `crates/app/src/workbench.rs`
- Modify: `crates/app/src/views/stripes.rs`
- Modify: `crates/app/src/views/overlays.rs`
- Modify: `crates/app/src/views/diff.rs`
- Modify: `crates/app/src/views/commit_log.rs`
- Modify: `crates/app/src/views/changes.rs`
- Modify: `crates/app/src/views/agents.rs`
- Modify: `crates/app/src/views/bottom_panels.rs`
- Modify: `crates/app/src/views/toolbar.rs`

**Interfaces:**
- Consumes: `IntAlertDialog`, `IntDropdown::toolbar()`, upgraded `IntContextMenu`, `IntPanelHeader::window_active()`, `icons/ui/stripe/project_20x20.svg`, `ISLAND_GAP_SIDE_PX`.

- [ ] **Step 1: Add/update L2/L3 view tests & scaling audit checks**
  Verify confirm dialog uses `IntAlertDialog`, Diff toolbar actions & options remain clickable, and zero unscaled UI `px(...)` remain in `crates/app/src/views/` (except `px(1.0)` hairlines and code-scaled `p.code_s(...)`).
- [ ] **Step 2: Migrate app views to upgraded `ui-shell` components**
  - `stripes.rs`: use `icons/ui/stripe/project_20x20.svg` for the Left Stripe `Project` button.
  - `workbench.rs`: pass `.window_active(window_active)` to all docked `IntPanelHeader` instances; scale `wrap_island` padding to `p.s(ISLAND_GAP_SIDE_PX)` (`4px` inter-island gap) and `.rounded(p.s(ISLAND_RADIUS_PX as f32))`.
  - `overlays.rs`: replace `render_confirm_modal`'s `IntModalDialog` shell with headless `IntAlertDialog` (`IntAlertKind::Warning` / `Error` for destructive Git actions).
  - `diff.rs`: remove `.bg(rgb(t.panel_surface))` from `diff_toolbar` (sit flush on `t.island_bg`); replace `56px` `"↑"`/`"↓"` text `IntButton`s with `24×24` `IntIconButton::toolbar()` (`chevron-up.svg` / `chevron-down.svg`); migrate viewer/whitespace/highlight dropdowns to `IntDropdown::toolbar()` with real option menus; replace hand-rolled `diff-settings-popover-layer` with `IntContextMenu`.
  - `commit_log.rs`: replace hand-rolled `inline_filter_pill` `div`s with `IntDropdown::toolbar()` and embed search history/extensions cleanly via `IntTextField`.
  - Sweep remaining raw `px(...)` calls across `agents.rs`, `bottom_panels.rs`, `changes.rs`, `commit_log.rs`, `diff.rs`, `overlays.rs`, and `toolbar.rs` into `p.s(...)` / `p.code_s(...)`.
- [ ] **Step 3: Run full project verification & UI visual capture gate**
  Run:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  - `python scripts/check-i18n.py`
  - `cargo test --workspace --all-features`
  - `cargo run -p graft-app --features gui -- --verify-ui`
  Inspect generated `ui-capture/` screenshots in both Dark and Light themes to verify 1:1 visual alignment.
- [ ] **Step 4: Commit**
  `git commit -m "feat(app): adopt upgraded Int UI Kit components and complete UI scaling sweep"`
