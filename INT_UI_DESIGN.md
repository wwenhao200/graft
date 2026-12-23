# Graft Int UI Design Guidelines

This document codifies the desktop visual grammar for **Graft**, grounded in **JetBrains Int UI Kit (Figma Community)** and **JetBrains Jewel (`int-ui-standalone`, `int-ui-decorated-window`)**, targeting **Windows and macOS**.

## 1. Typography & Font Bundling

- **UI Font**: `Inter` (bundled under SIL OFL-1.1), base size `13px` (trees, lists, buttons, inputs), secondary size `12px` (badges, status bar, metadata).
- **Code / Monospace Font**: `JetBrains Mono` (bundled under SIL OFL-1.1), `13px` (Commit hashes, Diff editor, Git Console, Agent read-only logs).
- **CJK Fallback**: OS-native fallback (`PingFang SC` on macOS, `Microsoft YaHei UI` on Windows).
- **Prohibited**: Never bundle proprietary `JetBrains Sans` or use marketing-page display scales.

## 2. Neutral Surface & Accent Tokens

| Role | Int UI Dark | Int UI Light |
| :--- | :--- | :--- |
| Window Canvas (`background`) | `#1E1F22` | `#F7F8FA` |
| Panel Surface (`secondary`) | `#2B2D30` | `#FFFFFF` |
| Hairline Border (`border`) | `#393B40` | `#EBECF0` |
| Primary Text (`foreground`) | `#BCBEC4` | `#000000` |
| Secondary / Muted Text | `#6F737A` | `#6C707E` |
| Focus / Primary Accent (`primary`) | `#3574F0` | `#3574F0` |
| Active List Selection (`list_active`) | `#2E436E` | `#D4E2FF` |
| Inactive List Selection | `#43454A` | `#DFE1E5` |

## 3. Geometry & Density

- **Main Toolbar Height**: `36px–40px`
- **Tool Window Stripe Width**: `36px–40px`
- **Status Bar Height**: `24px–26px`
- **Tree / List Row Height**: `22px–24px` (must accommodate CJK descenders without clipping)
- **Button Height**: `28px` default, `4px` border radius (`6px` for dialogs/popovers)
- **Checkbox**: `16px × 16px`, `2px` border radius
- **Icons**: `16px × 16px` crisp 1px-stroke SVG icons aligned to pixel grid
- **Shadows**: Disabled on docked panels (`shadow: false`); subtle elevation only on floating popovers/menus

## 4. Interactive States

Every interactive desktop control must explicitly style all seven Int UI states:
`Default`, `Hover`, `Pressed`, `Focused` (`#3574F0` ring), `Disabled`, `Selected-Active`, and `Selected-Inactive` (unfocused panel selection).

## 5. Git & Agent Semantic Colors (`GitThemeExt`)

- **Git Added**: `#549159` (Dark) / `#067D17` (Light)
- **Git Modified**: `#548AF7` (Dark) / `#0033B3` (Light)
- **Git Deleted**: `#6F737A` (Dark) / `#8C8C8C` (Light)
- **Git Conflict**: `#DB5C5C` (Dark) / `#CC3636` (Light)
- **Agent States**: `blocked` (`#E5534B`), `done` (`#57AB5A`), `working` (`#3574F0`), `idle` (`#6F737A`), `unknown` (`#9E86C8`)
