# Int UI Official Spec vs. Graft Global Audit

Captured from Figma **Int UI Kit** (`channel: j6tu7euj`):
- `01-getting-started.json` (2,626 KB)
- `02-colors.json` (564 KB — UI Colors Light/Dark + Editor Colors)
- `03-typography.json` (297 KB — UI & Editor font scales)
- `04-spacing.json` (2,053 KB — Inside a form, Outer insets, Inside a control)

## 1. Colors Diff (`crates/theme-intui/src/lib.rs` & `themes/int-ui-*.json`)

### Dark Mode
| Token / Role | Official Int UI Kit | Graft Current | Status |
|---|---|---|---|
| `Blue 5` (Button Hovered) | `#366ACF` | `#366ACE` | Off by 1 (`PaletteRamp::Dark.blue5` & `int-ui-dark.json`) |
| `Green 6` (Primary) | `#5FAD65` | `#57965C` (`Green 5`) | Uses Green 5 instead of Green 6 Primary |
| `Purple 6` (Primary) | `#955AE0` | `#9D7CD8` | Custom value (not on official ramp) |
| `Teal 6` (Primary) | `#24A394` | `#49A69A` | Custom value (not on official ramp) |
| `icon_default` | `Gray 11` (`#CED0D6`) | `#9DA0A8` (`Gray 9`) | Icons in Dark mode are 2 steps too dim |
| `disabled_fg` | `Gray 7` (`#6F737A`) | `#5A5D63` (`Gray 6`) | 1 step darker than official |
| `tab.active.background` (`int-ui-dark.json`) | `Blue 1` (`#25324D`) | `#24334C` | Minor drift vs `IntUiTokens::Dark` (`#25324D`) |

### Light Mode
| Token / Role | Official Int UI Kit | Graft Current | Status |
|---|---|---|---|
| `Yellow 4` (Primary / Warning) | `#FFAF0F` | `#C27D04` (`Yellow 2`) | Darker yellow (higher text contrast, differs from official primary swatch) |
| `diff_del_bg` | `Gray 13` (`#F7F8FA`) | `#F2F3F6` | Custom gray, slightly darker than Gray 13 |
| `tab.active.background` (`int-ui-light.json`) | `Blue 12` (`#EDF3FF`) | `#E5EEFF` | Minor drift vs `IntUiTokens::Light` (`#EDF3FF`) |
| Disabled Button | Fill `#EBECF0`, no border, fg `#A8ADBD` | Transparent bg, `#DFE1E5` border | Style mismatch (`button.rs`) |
| Unchecked Checkbox Border | `Gray 8` (`#A8ADBD`) | `Gray 9` (`#C9CCD6`) | 1 step lighter than official (`checkbox.rs`) |

## 2. Typography Diff (`crates/ui-shell/src/components/palette.rs`)

| Official Style | Official Spec | Graft Current | Status |
|---|---|---|---|
| UI `H1` | `Inter` Semibold (600), `20px / 24px` | `font_title()` = `18px` | Off by `-2px` |
| UI `H2` | `Inter` Semibold (600), `16px / 20px` | `font_heading()` = `15px` | Off by `-1px` |
| UI `Default` | `Inter` Medium (500), `13px / 16px` | `font_body()` = `13px` | Match |
| UI `Paragraph` | `Inter` Medium (500), `13px / 18px` | (no dedicated token) | Missing line-height token |
| UI `Medium` | `Inter` Medium (500), `12px / 16px` | `font_sm()` = `12px` | Match |
| Editor `Default` | `JetBrains Mono` Medium (500), `13px / 22px` | `mono_font_size` = `13px` | Match (verify 22px line-height) |
| Editor `Small` | `JetBrains Mono` Medium (500), `12px / 22px` | `12px` | Match |

## 3. Spacing Diff (`crates/ui-shell/src/lib.rs`)

| Rule | Official Int UI Kit | Graft Current | Status |
|---|---|---|---|
| Between groups (vertical) | `20px` | `FORM_GROUP_GAP_PX = 20` | Match |
| Between unrelated settings | `8px` | `FORM_ITEM_GAP_PX = 8` (`FORM_ROW_GAP_PX = 12`) | `FORM_ROW_GAP_PX` is `+4px` |
| Between related settings | `0px` (relies on control vertical padding) | `8px` | Slightly looser |
| Between inline settings / hint | `16px` | `FORM_INLINE_GAP_PX = 16` | Match |
| Dependent control left indent | `20px` | `FORM_INDENT_PX = 20` | Match |
| Between columns | `60px` | (not defined) | Missing token |
| Dialog outer insets | `20px` all around | `DIALOG_PADDING_X_PX = 20`, `DIALOG_PADDING_Y_PX = 16` | Vertical is `-4px` |
| Control vertical padding (Input / Header) | `6px` top & bottom | varies | Check form rows |
| Control vertical padding (Checkbox / Radio) | `8px` top & bottom | varies | Check form rows |
| Control-to-hint vertical gap | `2px` | varies | Missing token |
