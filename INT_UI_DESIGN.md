# Graft IntelliJ Islands (Int UI) Design Guidelines

This document is the **single source of truth** for **Graft**'s desktop visual grammar, locked to **JetBrains IntelliJ Islands (Dark & Light)** and grounded in **JetBrains Int UI Kit (Figma Community)**, **JetBrains Int UI Icons (Figma Community)**, and **JetBrains Jewel**, targeting **Windows 11 and macOS**.

---

## 1. Visual Baseline: IntelliJ Islands

Graft uses **IntelliJ Islands** exclusively (Classic edge-to-edge `expUI` chrome is retired):

- **Window Frame Canvas:** Unified outer shell (`#2B2D30` Dark / `#EEF0F4` Light) hosting the Main Toolbar, Left & Right Tool Window Stripes, Status Bar, and the `6px` breathing gaps (`3px` pad per island) between docked islands.
- **Docked Islands:** Every docked pane (Left Tool Window, Primary Center, Right Dock, Bottom Dock, Welcome, 3-Way Merge) is wrapped in a floating rounded card:
  - Corner radius: `10px`
  - Border: `1px` solid (`island_border` resting, `island_border_focused` when logical focus is inside the island)
  - Interior fill: `#191A1C` (Dark) / `#FFFFFF` (Light)
  - Shadow: `none` (`shadow: false` on docked islands)
- **Floating Overlays (Popovers, Menus, Modals, Search Everywhere):**
  - Corner radius: `8px`
  - Border: `1px` solid `popup_border` (`#43454A` Dark / `#C9CCD6` Light)
  - Elevation: `0px 6px 20px rgba(0, 0, 0, 0.45)` (Dark) / `0px 6px 20px rgba(0, 0, 0, 0.24)` (Light)

---

## 2. Typography & Font Bundling

- **UI Font:** `Inter` (bundled under SIL OFL-1.1 in `assets/fonts/`):
  - `13px` Regular (`400`) / Medium (`500`): primary lists, trees, buttons, inputs, toolbar widgets
  - `12.5px` Medium (`500`) / SemiBold (`600`): island panel headers & tab pills
  - `12px` Regular (`400`) / Medium (`500`): secondary paths, column metadata, section headers
  - `11px`–`11.5px` Medium (`500`): badges, ref pills, status bar, popup advertiser hints
- **Code / Monospace Font:** `JetBrains Mono` (bundled under SIL OFL-1.1), `13px` (Diff, 3-Way Merge, Commit Message composer), `12px` (Git Console, commit hashes, Agent read-only logs), `11px` (keyboard shortcut hints).
- **CJK Fallback:** OS-native fallback (`PingFang SC` on macOS, `Microsoft YaHei UI` on Windows).
- **Prohibited:** Never bundle proprietary `JetBrains Sans` or use marketing-page display scales.

---

## 3. Canonical Palette Ramps & Surface Tokens

All `themes/int-ui-{dark,light}.json`, `IntUiTokens`, and `GitThemeExt` values MUST derive from these exact ramps (zero hardcoded drift):

### 3.1 Neutral & Accent Ramps

| Scale | Islands Dark | Islands Light | Semantic Usage |
| :--- | :--- | :--- | :--- |
| `Gray1` / Canvas | `#191A1C` | `#FFFFFF` | Island interior, Editor / Diff / List canvas |
| `Gray2` / Elevated | `#1E1F22` | `#F7F8FA` | Secondary inset canvas, segmented track (Dark) |
| `Gray3` / Frame | `#2B2D30` | `#EEF0F4` | Outer Islands frame, Main Toolbar, Stripes, Status Bar, Popover surface (Dark) |
| `Gray4` / Hover | `#393B40` | `#EBECF0` | Hover surface, hairline divider, ref pill background |
| `Gray5` / Inactive | `#43454A` | `#DFE1E5` | Selected-Inactive row, popup border (Dark), pressed surface (Light) |
| `Gray6` / Control | `#4E5157` | `#C9CCD6` | Input / Button / Checkbox resting border, pressed surface (Dark) |
| `Gray7` / Muted | `#6F737A` | `#818594` | Muted text, placeholders, timestamps, deleted Git files |
| `Gray8` / Secondary | `#9DA0A8` | `#5A5D6B` | Secondary text, default monochrome icons |
| `Gray12` / Primary | `#DFE1E5` | `#000000` | Primary UI text |
| `Gray14` / Bright | `#FFFFFF` | `#000000` | Active tab titles, primary button foreground (always `#FFFFFF` on accent) |
| `Blue6` / Accent | `#3574F0` | `#3574F0` | Primary accent, focus ring, checked checkbox, active stripe pill |
| `Blue5` / Hover | `#366ACE` | `#3369D6` | Primary button hover |
| `Blue4` / Pressed | `#375FAD` | `#315FBD` | Primary button pressed |
| `Selection Active` | `#2E436E` | `#D4E2FF` | Focused list/tree/table row selection |

### 3.2 Islands-Specific Chrome Tokens

| Role | Islands Dark | Islands Light |
| :--- | :--- | :--- |
| `island_frame_bg` | `#2B2D30` | `#EEF0F4` |
| `island_bg` | `#191A1C` | `#FFFFFF` |
| `island_border` | `#323438` | `#D5D8E0` |
| `island_border_focused` | `#454A54` | `#AEB9CE` |
| `island_tab_bg` (active, unfocused pane) | `#26282E` | `#F2F4F8` |
| `island_tab_border` | `#3D4047` | `#D0D4DE` |
| `island_tab_active_bg` (active, focused pane) | `#24334C` | `#E5EEFF` |
| `island_tab_active_border` | `#3E5E94` | `#8CB3F6` |
| `popup_advertiser_bg` | `#393B40` | `#F2F2F2` |

---

## 4. Exact Geometry & Density Tokens

| Token Constant | Value | Notes |
| :--- | :--- | :--- |
| `TOOLBAR_HEIGHT_PX` | `40px` | Merged client-side TitleBar + Main Toolbar |
| `STRIPE_WIDTH_PX` | `40px` | Left & Right Tool Window Stripes (`32×32px` buttons, `6px` radius, `20×20` icons, `16×1px` group divider) |
| `PANEL_HEADER_HEIGHT_PX` | `36px` | Uniform island header bar with `24px`-tall `6px`-radius pill tabs |
| `PANEL_TOOLBAR_HEIGHT_PX` | `34px` | Secondary tool-window action strip (`26×26px` `.toolbar()` icon buttons) |
| `STATUS_BAR_HEIGHT_PX` | `26px` | Bottom frame bar with breadcrumbs, interactive status widgets, and sync progress |
| `ROW_HEIGHT_DEFAULT_PX` / `COMPACT` | `24px` / `22px` | Dense tree/list/table rows (safe for CJK descenders without clipping) |
| `BUTTON_HEIGHT_PX` / `COMPACT` | `28px` / `24px` | `min-width: 72px` for default dialog/form buttons, `4px` radius |
| `INPUT_HEIGHT_PX` | `28px` | `IntTextField` & `IntDropdown` (`4px` radius) |
| `CHECKBOX_SIZE_PX` / `RADIUS` | `16×16px` / `3px` | Indeterminate bar: `8×2px` rounded pill |
| `CONTROL_RADIUS_PX` | `4px` | Buttons, inputs, dropdowns, segmented controls, list rows |
| `OVERLAY_RADIUS_PX` | `8px` | Popovers, context menus, Search Everywhere, modal dialogs |
| `ISLAND_RADIUS_PX` / `GUTTER` | `10px` / `6px` | Docked island cards (`3px` outer pad per side) |

---

## 5. Interactive States (7-State Contract)

Every interactive desktop control MUST explicitly style all 7 states without layout shift:

1. **Default** — resting fill and `1px` border.
2. **Hover** — subtle neutral surface (`hover_surface`) or border lift; never flash the electric blue focus ring on hover.
3. **Pressed** — darker active fill (`pressed_surface` / `accent_pressed`).
4. **Focused** — outer `2px` `#3574F0` Focus Ring (implemented via outer halo/box-shadow so inner content never jitters by `1px`). Primary/Danger buttons render a **dual-ring focus** (`1px` inner separator + `2px` outer `#3574F0`).
5. **Disabled** — `disabled_fg` text/icon; checkboxes and toggles retain a muted checked/indeterminate fill so state remains legible.
6. **Selected-Active** — focused pane selection (`#2E436E` Dark / `#D4E2FF` Light).
7. **Selected-Inactive** — unfocused pane selection (`#43454A` Dark / `#DFE1E5` Light).

---

## 6. Icon Grid Rules (Int UI Icons 1:1)

- **Two Native Grids Only:**
  - `16×16px` (`assets/icons/ui/*.svg`) for toolbars, lists, trees, menus, and buttons.
  - `20×20px` (`assets/icons/ui/stripe/*_20x20.svg`) exclusively for Left/Right Tool Window Stripes.
- **Discrete `IconSize` Enum:** `Xs (12px)` for inline badges/chevrons, `Sm (14px)` for compact/row actions, `Md (16px)` for default controls/toolbars, `Lg (20px)` for stripes. Arbitrary sizes (`11`, `12.5`, `13`, `15px`) are prohibited.
- **Stroke Style:** `1px` uniform stroke, `stroke-linecap="round"`, `stroke-linejoin="round"`, `currentColor` fill/stroke, aligned to half-pixel coordinates (`0.5`) where needed to prevent blurry anti-aliasing at 100% DPI.

---

## 7. Git, Diff & Agent Semantic Colors

| Semantic Role | Islands Dark | Islands Light |
| :--- | :--- | :--- |
| Git Added | `#549159` | `#208A3C` |
| Git Modified | `#548AF7` | `#3574F0` |
| Git Deleted | `#6F737A` | `#818594` |
| Git Conflict | `#DB5C5C` | `#DB3B4B` |
| Git Untracked | `#D16969` | `#B85516` |
| Diff Added (line / word / gutter) | `#22382C` / `#325842` / `#447152` | `#E6F7E9` / `#C5E5CC` / `#89C398` |
| Diff Modified (line / word / gutter) | `#203144` / `#324F6D` / `#43698D` | `#EDF3FF` / `#C2D6FC` / `#88ADF7` |
| Diff Deleted (line / word / gutter) | `#2E3036` / `#454952` / `#656E76` | `#F2F3F6` / `#D3D5DB` / `#A8ADBD` |
| Diff Conflict (bg / border) | `#422B27` / `#DB5C5C` | `#FFF2F3` / `#DB3B4B` |
| Agent States (`blocked` / `done` / `working` / `idle` / `unknown`) | `#E5534B` / `#57AB5A` / `#3574F0` / `#6F737A` / `#9E86C8` | `#CC3636` / `#067D17` / `#3574F0` / `#6C707E` / `#871094` |
