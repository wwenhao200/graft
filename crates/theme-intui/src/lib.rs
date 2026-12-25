// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntUiMode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThemeBundle {
    pub name: String,
    pub themes: Vec<ThemeEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThemeEntry {
    pub name: String,
    pub mode: String,
    #[serde(rename = "font.family")]
    pub font_family: String,
    #[serde(rename = "font.size")]
    pub font_size: u32,
    #[serde(rename = "mono_font.family")]
    pub mono_font_family: String,
    #[serde(rename = "mono_font.size")]
    pub mono_font_size: u32,
    pub radius: u32,
    #[serde(rename = "radius.lg")]
    pub radius_lg: u32,
    pub shadow: bool,
    pub colors: ThemePalette,
    pub highlight: ThemeHighlight,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThemeHighlight {
    #[serde(rename = "editor.background")]
    pub editor_background: Option<String>,
    #[serde(rename = "editor.foreground")]
    pub editor_foreground: Option<String>,
    pub syntax: ThemeSyntaxPalette,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThemeSyntaxPalette {
    pub keyword: Option<ThemeSyntaxToken>,
    pub function: Option<ThemeSyntaxToken>,
    #[serde(rename = "type")]
    pub type_: Option<ThemeSyntaxToken>,
    pub string: Option<ThemeSyntaxToken>,
    pub number: Option<ThemeSyntaxToken>,
    pub comment: Option<ThemeSyntaxToken>,
    pub property: Option<ThemeSyntaxToken>,
    pub attribute: Option<ThemeSyntaxToken>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThemeSyntaxToken {
    pub color: Option<String>,
    pub font_style: Option<String>,
    pub font_weight: Option<u16>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThemePalette {
    pub background: String,
    #[serde(rename = "secondary.background")]
    pub secondary: String,
    pub foreground: String,
    #[serde(rename = "muted.foreground")]
    pub muted_foreground: String,
    pub border: String,
    #[serde(rename = "primary.background")]
    pub primary: String,
    #[serde(rename = "primary.hover.background")]
    pub primary_hover: String,
    #[serde(rename = "primary.active.background")]
    pub primary_active: String,
    #[serde(rename = "primary.foreground")]
    pub primary_foreground: String,
    #[serde(rename = "list.active.background")]
    pub list_active: String,
    #[serde(rename = "list.hover.background")]
    pub list_hover: String,
    #[serde(rename = "danger.background")]
    pub danger: String,
    #[serde(rename = "warning.background")]
    pub warning: String,
    #[serde(rename = "success.background")]
    pub success: String,
}

pub fn load_theme_bundle(path: &Path) -> Result<ThemeBundle> {
    let raw = fs::read_to_string(path)?;
    Ok(serde_json::from_str(&raw)?)
}

/// Canonical IntelliJ Islands palette ramp (`Gray1..Gray14`, `Blue4..Blue6`,
/// and semantic hues) aligned to `INT_UI_DESIGN.md` §3.
///
/// Every token in `IntUiTokens` and `GitThemeExt` derives from this ramp so
/// Dark and Light surfaces never drift out of sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteRamp {
    pub gray1: u32,
    pub gray2: u32,
    pub gray3: u32,
    pub gray4: u32,
    pub gray5: u32,
    pub gray6: u32,
    pub gray7: u32,
    pub gray8: u32,
    pub gray12: u32,
    pub gray14: u32,
    pub blue4: u32,
    pub blue5: u32,
    pub blue6: u32,
    pub selection_active: u32,
    pub green: u32,
    pub red: u32,
    pub yellow: u32,
    pub orange: u32,
    pub purple: u32,
    pub teal: u32,
}

impl PaletteRamp {
    pub const fn for_mode(mode: IntUiMode) -> Self {
        match mode {
            IntUiMode::Dark => Self {
                gray1: 0x191A1C,
                gray2: 0x1E1F22,
                gray3: 0x2B2D30,
                gray4: 0x393B40,
                gray5: 0x43454A,
                gray6: 0x4E5157,
                gray7: 0x6F737A,
                gray8: 0x9DA0A8,
                gray12: 0xDFE1E5,
                gray14: 0xFFFFFF,
                blue4: 0x375FAD,
                blue5: 0x366ACF,
                blue6: 0x3574F0,
                selection_active: 0x2E436E,
                green: 0x5FAD65,
                red: 0xDB5C5C,
                yellow: 0xF2C55C,
                orange: 0xE08855,
                purple: 0x955AE0,
                teal: 0x24A394,
            },
            IntUiMode::Light => Self {
                gray1: 0xFFFFFF,
                gray2: 0xF7F8FA,
                gray3: 0xEEF0F4,
                gray4: 0xEBECF0,
                gray5: 0xDFE1E5,
                gray6: 0xC9CCD6,
                gray7: 0x818594,
                gray8: 0x5A5D6B,
                gray12: 0x000000,
                gray14: 0x000000,
                blue4: 0x315FBD,
                blue5: 0x3369D6,
                blue6: 0x3574F0,
                selection_active: 0xD4E2FF,
                green: 0x208A3C,
                red: 0xDB3B4B,
                yellow: 0xFFAF0F,
                orange: 0xE56D17,
                purple: 0x834DF0,
                teal: 0x039BA1,
            },
        }
    }
}

/// Complete IntelliJ Islands desktop visual token table aligned to JetBrains
/// Int UI Kit / Jewel and `INT_UI_DESIGN.md`, covering all 7 interactive states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntUiTokens {
    pub window_canvas: u32,
    pub editor_bg: u32,
    pub panel_surface: u32,
    pub toolbar_bg: u32,
    pub island_frame_bg: u32,
    pub island_bg: u32,
    pub island_border: u32,
    pub island_border_focused: u32,
    pub island_tab_bg: u32,
    pub island_tab_border: u32,
    pub island_tab_active_bg: u32,
    pub island_tab_active_border: u32,
    pub island_tab_inactive_bg: u32,
    pub island_tab_inactive_border: u32,
    pub project_badge_bg: u32,
    pub project_badge_fg: u32,
    pub popover_surface: u32,
    pub popup_border: u32,
    pub popup_advertiser_bg: u32,
    pub hairline_border: u32,
    pub stripe_separator: u32,
    pub control_border: u32,
    pub control_border_pressed: u32,
    pub checkbox_border: u32,
    pub combo_bg: u32,
    pub disabled_border: u32,
    pub accent_split_divider: u32,
    pub hover_surface: u32,
    pub pressed_surface: u32,
    pub selected_active: u32,
    pub selected_inactive: u32,
    pub stripe_selected_inactive: u32,
    pub segmented_track_bg: u32,
    pub segmented_selected_bg: u32,
    pub segmented_selected_border: u32,
    pub current_branch_bg: u32,
    pub focus_ring: u32,
    pub focus_ring_inner: u32,
    pub disabled_bg: u32,
    pub disabled_input_bg: u32,
    pub disabled_fg: u32,
    pub disabled_accent_bg: u32,
    pub text_primary: u32,
    pub text_bright: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub icon_default: u32,
    pub link: u32,
    pub link_hover: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_pressed: u32,
    pub accent_fg: u32,
    pub danger: u32,
    pub danger_hover: u32,
    pub danger_pressed: u32,
    pub danger_fg: u32,
    pub dialog_close_hover_bg: u32,
    pub dialog_close_pressed_bg: u32,
    pub dialog_close_hover_fg: u32,
    pub overlay_shadow_rgba: u32,
    pub modal_scrim_rgba: u32,
    pub warning: u32,
    pub success: u32,
    pub banner_info_bg: u32,
    pub banner_info_border: u32,
    pub banner_warn_bg: u32,
    pub banner_warn_border: u32,
    pub banner_error_bg: u32,
    pub banner_error_border: u32,
    pub banner_success_bg: u32,
    pub banner_success_border: u32,
    pub column_guide: u32,
    pub git_added: u32,
    pub git_modified: u32,
    pub git_deleted: u32,
    pub git_conflict: u32,
    pub git_untracked: u32,
    pub diff_hunk_bg: u32,
    pub diff_gutter_bg: u32,
    pub diff_gutter_border: u32,
    pub diff_add_bg: u32,
    pub diff_add_word_bg: u32,
    pub diff_add_gutter: u32,
    pub diff_mod_bg: u32,
    pub diff_mod_word_bg: u32,
    pub diff_mod_gutter: u32,
    pub diff_del_bg: u32,
    pub diff_del_word_bg: u32,
    pub diff_del_gutter: u32,
    pub diff_conflict_bg: u32,
    pub diff_conflict_border: u32,
    pub blame_gutter_changed: u32,
    pub blame_gutter_bands: [u32; 3],
    pub ref_pill_bg: u32,
    pub ref_pill_border: u32,
    pub ref_head_icon: u32,
    pub ref_local_icon: u32,
    pub ref_remote_icon: u32,
    pub ref_tag_icon: u32,
    pub badge_head_bg: u32,
    pub badge_head_fg: u32,
    pub badge_local_bg: u32,
    pub badge_local_fg: u32,
    pub badge_remote_bg: u32,
    pub badge_remote_fg: u32,
    pub badge_worktree_bg: u32,
    pub badge_worktree_fg: u32,
    pub speed_search_match_bg: u32,
    pub agent_blocked: u32,
    pub agent_done: u32,
    pub agent_working: u32,
    pub agent_idle: u32,
    pub agent_unknown: u32,
    pub dag_lanes: [u32; 6],
}

impl IntUiTokens {
    pub fn for_mode(mode: IntUiMode) -> Self {
        let r = PaletteRamp::for_mode(mode);
        match mode {
            IntUiMode::Dark => Self {
                window_canvas: r.gray2,
                editor_bg: r.gray1,
                panel_surface: r.gray3,
                toolbar_bg: r.gray3,
                island_frame_bg: r.gray3,
                island_bg: r.gray1,
                island_border: r.gray4,
                island_border_focused: 0x454A54,
                island_tab_bg: 0x27282E,
                island_tab_border: r.gray4,
                island_tab_active_bg: 0x25324D,
                island_tab_active_border: r.blue4,
                island_tab_inactive_bg: r.gray4,
                island_tab_inactive_border: r.gray5,
                project_badge_bg: 0xC78A18,
                project_badge_fg: 0xFFFFFF,
                popover_surface: r.gray3,
                popup_border: r.gray5,
                popup_advertiser_bg: r.gray4,
                hairline_border: r.gray4,
                stripe_separator: r.gray5,
                control_border: r.gray6,
                control_border_pressed: r.gray7,
                checkbox_border: r.gray6,
                combo_bg: r.gray3,
                disabled_border: r.gray5,
                accent_split_divider: 0x83ACFC,
                hover_surface: r.gray4,
                pressed_surface: r.gray6,
                selected_active: r.selection_active,
                selected_inactive: r.gray5,
                stripe_selected_inactive: r.gray6,
                segmented_track_bg: r.gray2,
                segmented_selected_bg: r.gray4,
                segmented_selected_border: r.gray7,
                current_branch_bg: 0x283044,
                focus_ring: r.blue6,
                focus_ring_inner: r.gray1,
                disabled_bg: r.gray3,
                disabled_input_bg: r.gray3,
                disabled_fg: r.gray7,
                disabled_accent_bg: 0x2B3B59,
                text_primary: r.gray12,
                text_bright: r.gray14,
                text_secondary: r.gray8,
                text_muted: r.gray7,
                icon_default: 0xCED0D6,
                link: 0x548AF7,
                link_hover: 0x6B9BFA,
                accent: r.blue6,
                accent_hover: r.blue5,
                accent_pressed: r.blue4,
                accent_fg: 0xFFFFFF,
                danger: r.red,
                danger_hover: 0xE37774,
                danger_pressed: 0xBD5757,
                danger_fg: 0xFFFFFF,
                dialog_close_hover_bg: 0xC42B1C,
                dialog_close_pressed_bg: 0xA82417,
                dialog_close_hover_fg: 0xFFFFFF,
                overlay_shadow_rgba: 0x00000073,
                modal_scrim_rgba: 0x0000007A,
                warning: r.yellow,
                success: r.green,
                banner_info_bg: 0x222D40,
                banner_info_border: 0x355387,
                banner_warn_bg: 0x362E1E,
                banner_warn_border: 0x7A6028,
                banner_error_bg: 0x3A2426,
                banner_error_border: 0x8A3B3D,
                banner_success_bg: 0x1F3124,
                banner_success_border: 0x3A6B40,
                column_guide: 0x2E3036,
                git_added: 0x549159,
                git_modified: 0x548AF7,
                git_deleted: r.gray7,
                git_conflict: r.red,
                git_untracked: 0xD16969,
                diff_hunk_bg: 0x202226,
                diff_gutter_bg: r.gray1,
                diff_gutter_border: 0x282A2F,
                diff_add_bg: 0x22382C,
                diff_add_word_bg: 0x325842,
                diff_add_gutter: 0x447152,
                diff_mod_bg: 0x203144,
                diff_mod_word_bg: 0x324F6D,
                diff_mod_gutter: 0x43698D,
                diff_del_bg: 0x2E3036,
                diff_del_word_bg: 0x454952,
                diff_del_gutter: 0x656E76,
                diff_conflict_bg: 0x422B27,
                diff_conflict_border: r.red,
                blame_gutter_changed: 0x263B59,
                blame_gutter_bands: [0x222938, 0x252D3F, 0x202633],
                ref_pill_bg: r.gray4,
                ref_pill_border: r.gray6,
                ref_head_icon: 0xF5D273,
                ref_local_icon: 0x5FAD65,
                ref_remote_icon: 0xB589EC,
                ref_tag_icon: 0x868A91,
                badge_head_bg: 0x3D3223,
                badge_head_fg: 0xF5D273,
                badge_local_bg: 0x25324D,
                badge_local_fg: 0x83ACFC,
                badge_remote_bg: r.gray4,
                badge_remote_fg: r.gray8,
                badge_worktree_bg: 0x1D3D3B,
                badge_worktree_fg: 0x60C0B5,
                speed_search_match_bg: 0x3A4F7A,
                agent_blocked: 0xE5534B,
                agent_done: 0x57AB5A,
                agent_working: r.blue6,
                agent_idle: r.gray7,
                agent_unknown: 0x9E86C8,
                dag_lanes: [0xD99B43, r.teal, 0x548AF7, 0x6AAB73, r.purple, r.orange],
            },
            IntUiMode::Light => Self {
                window_canvas: r.gray2,
                editor_bg: r.gray1,
                panel_surface: r.gray2,
                toolbar_bg: r.gray3,
                island_frame_bg: r.gray3,
                island_bg: r.gray1,
                island_border: 0xD3D5DB,
                island_border_focused: 0xAEB9CE,
                island_tab_bg: r.gray2,
                island_tab_border: 0xD3D5DB,
                island_tab_active_bg: 0xEDF3FF,
                island_tab_active_border: 0x8CB3F6,
                island_tab_inactive_bg: r.gray4,
                island_tab_inactive_border: 0xD3D5DB,
                project_badge_bg: 0xD4921A,
                project_badge_fg: 0xFFFFFF,
                popover_surface: r.gray1,
                popup_border: r.gray6,
                popup_advertiser_bg: 0xF2F2F2,
                hairline_border: 0xD3D5DB,
                stripe_separator: r.gray6,
                control_border: r.gray6,
                control_border_pressed: r.gray7,
                checkbox_border: 0xA8ADBD,
                combo_bg: r.gray1,
                disabled_border: r.gray5,
                accent_split_divider: 0x88ADF7,
                hover_surface: r.gray4,
                pressed_surface: r.gray5,
                selected_active: r.selection_active,
                selected_inactive: r.gray5,
                stripe_selected_inactive: r.gray5,
                segmented_track_bg: r.gray4,
                segmented_selected_bg: r.gray1,
                segmented_selected_border: 0xA8ADBD,
                current_branch_bg: 0xEDF3FF,
                focus_ring: r.blue6,
                focus_ring_inner: r.gray1,
                disabled_bg: r.gray4,
                disabled_input_bg: r.gray2,
                disabled_fg: 0xA8ADBD,
                disabled_accent_bg: 0xB5CEF9,
                text_primary: r.gray12,
                text_bright: r.gray14,
                text_secondary: r.gray8,
                text_muted: r.gray7,
                icon_default: 0x6C707E,
                link: r.blue4,
                link_hover: r.blue6,
                accent: r.blue6,
                accent_hover: r.blue5,
                accent_pressed: r.blue4,
                accent_fg: 0xFFFFFF,
                danger: r.red,
                danger_hover: 0xCC3645,
                danger_pressed: 0xBC303E,
                danger_fg: 0xFFFFFF,
                dialog_close_hover_bg: 0xC42B1C,
                dialog_close_pressed_bg: 0xA82417,
                dialog_close_hover_fg: 0xFFFFFF,
                overlay_shadow_rgba: 0x91919178,
                modal_scrim_rgba: 0x00000038,
                warning: r.yellow,
                success: r.green,
                banner_info_bg: 0xF5F8FE,
                banner_info_border: 0xC2D6FC,
                banner_warn_bg: 0xFFFAEB,
                banner_warn_border: 0xFEE6B1,
                banner_error_bg: 0xFFF7F7,
                banner_error_border: 0xFAD4D8,
                banner_success_bg: 0xF2FCF3,
                banner_success_border: 0xC5E5CC,
                column_guide: r.gray4,
                git_added: r.green,
                git_modified: r.blue6,
                git_deleted: r.gray7,
                git_conflict: r.red,
                git_untracked: 0xB85516,
                diff_hunk_bg: r.gray2,
                diff_gutter_bg: r.gray1,
                diff_gutter_border: r.gray4,
                diff_add_bg: 0xE6F7E9,
                diff_add_word_bg: 0xC5E5CC,
                diff_add_gutter: 0x89C398,
                diff_mod_bg: 0xEDF3FF,
                diff_mod_word_bg: 0xC2D6FC,
                diff_mod_gutter: 0x88ADF7,
                diff_del_bg: r.gray2,
                diff_del_word_bg: 0xD3D5DB,
                diff_del_gutter: 0xA8ADBD,
                diff_conflict_bg: 0xFFF2F3,
                diff_conflict_border: r.red,
                blame_gutter_changed: 0xD7E6F9,
                blame_gutter_bands: [0xEEF1F6, 0xEEF1F6, 0xEEF1F6],
                ref_pill_bg: r.gray4,
                ref_pill_border: 0xD3D5DB,
                ref_head_icon: 0xDF9303,
                ref_local_icon: 0x369650,
                ref_remote_icon: r.purple,
                ref_tag_icon: 0x6C707E,
                badge_head_bg: 0xFFF5DB,
                badge_head_fg: 0xA46704,
                badge_local_bg: 0xEDF3FF,
                badge_local_fg: 0x2E55A3,
                badge_remote_bg: r.gray4,
                badge_remote_fg: r.gray8,
                badge_worktree_bg: 0xDAF4F5,
                badge_worktree_fg: 0x077A7F,
                speed_search_match_bg: 0xC2D6FC,
                agent_blocked: 0xCC3636,
                agent_done: 0x067D17,
                agent_working: r.blue6,
                agent_idle: 0x6C707E,
                agent_unknown: 0x871094,
                dag_lanes: [r.blue6, r.green, r.orange, r.purple, r.teal, 0xDF9303],
            },
        }
    }
}

/// Git- and Agent-specific semantic colors derived from `IntUiTokens` / `PaletteRamp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitThemeExt {
    pub git_added: &'static str,
    pub git_modified: &'static str,
    pub git_deleted: &'static str,
    pub git_conflict: &'static str,
    pub agent_blocked: &'static str,
    pub agent_done: &'static str,
    pub agent_working: &'static str,
    pub agent_idle: &'static str,
    pub agent_unknown: &'static str,
    pub dag_lanes: [&'static str; 6],
}

impl GitThemeExt {
    pub fn for_mode(mode: IntUiMode) -> Self {
        match mode {
            IntUiMode::Dark => Self {
                git_added: "#549159",
                git_modified: "#548AF7",
                git_deleted: "#6F737A",
                git_conflict: "#DB5C5C",
                agent_blocked: "#E5534B",
                agent_done: "#57AB5A",
                agent_working: "#3574F0",
                agent_idle: "#6F737A",
                agent_unknown: "#9E86C8",
                dag_lanes: [
                    "#D99B43", "#24A394", "#548AF7", "#6AAB73", "#955AE0", "#E08855",
                ],
            },
            IntUiMode::Light => Self {
                git_added: "#208A3C",
                git_modified: "#3574F0",
                git_deleted: "#818594",
                git_conflict: "#DB3B4B",
                agent_blocked: "#CC3636",
                agent_done: "#067D17",
                agent_working: "#3574F0",
                agent_idle: "#6C707E",
                agent_unknown: "#871094",
                dag_lanes: [
                    "#3574F0", "#208A3C", "#E56D17", "#834DF0", "#039BA1", "#DF9303",
                ],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn parse_hex_rgb(hex: &str) -> u32 {
        u32::from_str_radix(hex.trim_start_matches('#'), 16)
            .unwrap_or_else(|e| panic!("invalid hex color {hex}: {e}"))
    }

    #[test]
    fn dark_and_light_tokens_differ() {
        let dark = GitThemeExt::for_mode(IntUiMode::Dark);
        let light = GitThemeExt::for_mode(IntUiMode::Light);
        assert_ne!(dark.git_added, light.git_added);
        assert_eq!(dark.agent_working, "#3574F0");
    }

    #[test]
    fn git_theme_ext_matches_int_ui_tokens_zero_drift() {
        for mode in [IntUiMode::Dark, IntUiMode::Light] {
            let tokens = IntUiTokens::for_mode(mode);
            let ext = GitThemeExt::for_mode(mode);
            assert_eq!(parse_hex_rgb(ext.git_added), tokens.git_added);
            assert_eq!(parse_hex_rgb(ext.git_modified), tokens.git_modified);
            assert_eq!(parse_hex_rgb(ext.git_deleted), tokens.git_deleted);
            assert_eq!(parse_hex_rgb(ext.git_conflict), tokens.git_conflict);
            assert_eq!(parse_hex_rgb(ext.agent_blocked), tokens.agent_blocked);
            assert_eq!(parse_hex_rgb(ext.agent_done), tokens.agent_done);
            assert_eq!(parse_hex_rgb(ext.agent_working), tokens.agent_working);
            assert_eq!(parse_hex_rgb(ext.agent_idle), tokens.agent_idle);
            assert_eq!(parse_hex_rgb(ext.agent_unknown), tokens.agent_unknown);
            for (idx, hex) in ext.dag_lanes.iter().enumerate() {
                assert_eq!(
                    parse_hex_rgb(hex),
                    tokens.dag_lanes[idx],
                    "dag_lanes[{idx}] drift in {mode:?}"
                );
            }
        }
    }

    #[test]
    fn parses_bundled_int_ui_theme_json_files_and_matches_tokens() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dark_bundle =
            load_theme_bundle(&root.join("themes/int-ui-dark.json")).expect("dark theme");
        let light_bundle =
            load_theme_bundle(&root.join("themes/int-ui-light.json")).expect("light theme");

        for (mode, bundle) in [
            (IntUiMode::Dark, &dark_bundle),
            (IntUiMode::Light, &light_bundle),
        ] {
            let entry = &bundle.themes[0];
            let tokens = IntUiTokens::for_mode(mode);

            assert_eq!(entry.font_family, "Inter");
            assert_eq!(entry.mono_font_family, "JetBrains Mono");
            assert_eq!(entry.font_size, 13);
            assert_eq!(entry.mono_font_size, 13);
            assert_eq!(entry.radius, 4);
            assert_eq!(entry.radius_lg, 8);
            assert!(!entry.shadow);

            assert_eq!(
                parse_hex_rgb(&entry.colors.background),
                tokens.island_frame_bg
            );
            assert_eq!(parse_hex_rgb(&entry.colors.foreground), tokens.text_primary);
            assert_eq!(
                parse_hex_rgb(&entry.colors.muted_foreground),
                tokens.text_muted
            );
            assert_eq!(parse_hex_rgb(&entry.colors.border), tokens.hairline_border);
            assert_eq!(parse_hex_rgb(&entry.colors.primary), tokens.accent);
            assert_eq!(
                parse_hex_rgb(&entry.colors.primary_hover),
                tokens.accent_hover
            );
            assert_eq!(
                parse_hex_rgb(&entry.colors.primary_active),
                tokens.accent_pressed
            );
            assert_eq!(
                parse_hex_rgb(&entry.colors.list_active),
                tokens.selected_active
            );
            assert_eq!(
                parse_hex_rgb(&entry.colors.list_hover),
                tokens.hover_surface
            );
            assert_eq!(parse_hex_rgb(&entry.colors.danger), tokens.danger);
            assert_eq!(parse_hex_rgb(&entry.colors.warning), tokens.warning);
            assert_eq!(parse_hex_rgb(&entry.colors.success), tokens.success);
            assert_eq!(
                entry
                    .highlight
                    .editor_background
                    .as_deref()
                    .map(parse_hex_rgb),
                Some(tokens.island_bg)
            );
        }

        assert_eq!(
            dark_bundle.themes[0]
                .highlight
                .syntax
                .keyword
                .as_ref()
                .and_then(|s| s.color.as_deref()),
            Some("#CF8E6D")
        );
        assert_eq!(
            light_bundle.themes[0]
                .highlight
                .syntax
                .keyword
                .as_ref()
                .and_then(|s| s.color.as_deref()),
            Some("#0033B3")
        );
    }

    #[test]
    fn int_ui_tokens_define_distinct_active_and_inactive_selection() {
        let dark = IntUiTokens::for_mode(IntUiMode::Dark);
        let light = IntUiTokens::for_mode(IntUiMode::Light);

        assert_eq!(dark.window_canvas, 0x1E1F22);
        assert_eq!(dark.panel_surface, 0x2B2D30);
        assert_eq!(dark.island_border, 0x393B40);
        assert_eq!(dark.combo_bg, 0x2B2D30);
        assert_eq!(dark.disabled_border, 0x43454A);
        assert_eq!(dark.control_border_pressed, 0x6F737A);
        assert_eq!(dark.accent_split_divider, 0x83ACFC);
        assert_eq!(dark.toolbar_bg, dark.island_frame_bg);
        assert_eq!(dark.island_tab_bg, 0x27282E);
        assert_eq!(dark.island_tab_active_bg, 0x25324D);
        assert_eq!(dark.island_tab_inactive_bg, 0x393B40);
        assert_eq!(dark.selected_active, 0x2E436E);
        assert_eq!(dark.selected_inactive, 0x43454A);
        assert_eq!(dark.focus_ring, 0x3574F0);
        assert_eq!(dark.focus_ring_inner, 0x191A1C);
        assert_eq!(dark.disabled_accent_bg, 0x2B3B59);
        assert_eq!(dark.column_guide, 0x2E3036);

        assert_eq!(light.window_canvas, 0xF7F8FA);
        assert_eq!(light.editor_bg, 0xFFFFFF);
        assert_eq!(light.combo_bg, 0xFFFFFF);
        assert_eq!(light.disabled_border, 0xDFE1E5);
        assert_eq!(light.control_border_pressed, 0x818594);
        assert_eq!(light.accent_split_divider, 0x88ADF7);
        assert_eq!(light.banner_info_bg, 0xF5F8FE);
        assert_eq!(light.banner_info_border, 0xC2D6FC);
        assert_eq!(light.banner_warn_bg, 0xFFFAEB);
        assert_eq!(light.banner_warn_border, 0xFEE6B1);
        assert_eq!(light.banner_error_bg, 0xFFF7F7);
        assert_eq!(light.banner_error_border, 0xFAD4D8);
        assert_eq!(light.banner_success_bg, 0xF2FCF3);
        assert_eq!(light.banner_success_border, 0xC5E5CC);
        assert_eq!(light.toolbar_bg, light.island_frame_bg);
        assert_eq!(light.hairline_border, 0xD3D5DB);
        assert_eq!(light.island_tab_active_bg, 0xEDF3FF);
        assert_eq!(light.island_tab_inactive_bg, 0xEBECF0);
        assert_eq!(light.selected_active, 0xD4E2FF);
        assert_eq!(light.selected_inactive, 0xDFE1E5);
        assert_eq!(light.focus_ring, 0x3574F0);
        assert_eq!(light.focus_ring_inner, 0xFFFFFF);
        assert_eq!(light.disabled_accent_bg, 0xB5CEF9);
        assert_eq!(light.column_guide, 0xEBECF0);

        // JetBrains Diff grammar: Modified = Blue, Inserted = Green, Deleted = Slate Gray, Conflict = Coral Red
        assert_ne!(dark.diff_mod_bg, dark.diff_add_bg);
        assert_ne!(dark.diff_mod_bg, dark.diff_del_bg);
        assert_ne!(dark.diff_del_bg, dark.diff_conflict_bg);
        assert_ne!(light.diff_mod_bg, light.diff_add_bg);
        assert_ne!(light.diff_mod_bg, light.diff_del_bg);
    }

    #[test]
    fn bundled_fonts_and_ofl_licenses_exist() {
        let fonts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let required = [
            "Inter-Regular.ttf",
            "Inter-Medium.ttf",
            "Inter-SemiBold.ttf",
            "Inter-OFL.txt",
            "JetBrainsMono-Regular.ttf",
            "JetBrainsMono-Medium.ttf",
            "JetBrainsMono-Bold.ttf",
            "JetBrainsMono-OFL.txt",
        ];
        for file in required {
            let path = fonts_dir.join(file);
            let meta = fs::metadata(&path)
                .unwrap_or_else(|e| panic!("missing bundled font asset {}: {e}", path.display()));
            assert!(meta.len() > 0, "empty font asset {}", path.display());
        }
        for entry in fs::read_dir(&fonts_dir).expect("read fonts dir").flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            assert!(
                !name.contains("jetbrainssans"),
                "prohibited proprietary JetBrains Sans found: {name}"
            );
        }
    }
}
