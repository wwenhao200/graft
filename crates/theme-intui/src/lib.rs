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

/// Complete Int UI desktop visual token table aligned to JetBrains Jewel
/// (`expUI_dark` / `expUI_light`) and `INT_UI_DESIGN.md`, covering all 7 interactive states.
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
    pub project_badge_bg: u32,
    pub project_badge_fg: u32,
    pub popover_surface: u32,
    pub popup_border: u32,
    pub popup_advertiser_bg: u32,
    pub hairline_border: u32,
    pub stripe_separator: u32,
    pub control_border: u32,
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
    pub disabled_bg: u32,
    pub disabled_fg: u32,
    pub text_primary: u32,
    pub text_bright: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub icon_default: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_pressed: u32,
    pub accent_fg: u32,
    pub danger: u32,
    pub danger_hover: u32,
    pub danger_pressed: u32,
    pub danger_fg: u32,
    pub warning: u32,
    pub success: u32,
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
        match mode {
            IntUiMode::Dark => Self {
                window_canvas: 0x1E1F22,
                editor_bg: 0x191A1C,
                panel_surface: 0x2B2D30,
                toolbar_bg: 0x2B2D30,
                island_frame_bg: 0x2B2D30,
                island_bg: 0x191A1C,
                island_border: 0x323438,
                island_border_focused: 0x454A54,
                island_tab_bg: 0x26282E,
                island_tab_border: 0x3D4047,
                island_tab_active_bg: 0x24334C,
                island_tab_active_border: 0x3E5E94,
                project_badge_bg: 0xC78A18,
                project_badge_fg: 0xFFFFFF,
                popover_surface: 0x2B2D30,
                popup_border: 0x43454A,
                popup_advertiser_bg: 0x393B40,
                hairline_border: 0x393B40,
                stripe_separator: 0x43454A,
                control_border: 0x4E5157,
                hover_surface: 0x393B40,
                pressed_surface: 0x4E5157,
                selected_active: 0x2E436E,
                selected_inactive: 0x43454A,
                stripe_selected_inactive: 0x4E5157,
                segmented_track_bg: 0x1E1F22,
                segmented_selected_bg: 0x393B40,
                segmented_selected_border: 0x6F737A,
                current_branch_bg: 0x283044,
                focus_ring: 0x3574F0,
                disabled_bg: 0x2B2D30,
                disabled_fg: 0x5A5D63,
                text_primary: 0xDFE1E5,
                text_bright: 0xFFFFFF,
                text_secondary: 0x9DA0A8,
                text_muted: 0x6F737A,
                icon_default: 0x9DA0A8,
                accent: 0x3574F0,
                accent_hover: 0x366ACE,
                accent_pressed: 0x375FAD,
                accent_fg: 0xFFFFFF,
                danger: 0xDB5C5C,
                danger_hover: 0xE37774,
                danger_pressed: 0xBD5757,
                danger_fg: 0xFFFFFF,
                warning: 0xF2C55C,
                success: 0x57965C,
                git_added: 0x549159,
                git_modified: 0x548AF7,
                git_deleted: 0x6F737A,
                git_conflict: 0xDB5C5C,
                git_untracked: 0xD16969,
                diff_hunk_bg: 0x202226,
                diff_gutter_bg: 0x191A1C,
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
                diff_conflict_border: 0xDB5C5C,
                ref_pill_bg: 0x393B40,
                ref_pill_border: 0x4E5157,
                ref_head_icon: 0xF5D273,
                ref_local_icon: 0x5FAD65,
                ref_remote_icon: 0xB589EC,
                ref_tag_icon: 0x868A91,
                badge_head_bg: 0x3D3223,
                badge_head_fg: 0xF5D273,
                badge_local_bg: 0x25324D,
                badge_local_fg: 0x83ACFC,
                badge_remote_bg: 0x393B40,
                badge_remote_fg: 0x9DA0A8,
                badge_worktree_bg: 0x1D3D3B,
                badge_worktree_fg: 0x60C0B5,
                speed_search_match_bg: 0x3A4F7A,
                agent_blocked: 0xE5534B,
                agent_done: 0x57AB5A,
                agent_working: 0x3574F0,
                agent_idle: 0x6F737A,
                agent_unknown: 0x9E86C8,
                dag_lanes: [0xD99B43, 0x49A69A, 0x548AF7, 0x6AAB73, 0x9D7CD8, 0xE08855],
            },
            IntUiMode::Light => Self {
                window_canvas: 0xF7F8FA,
                editor_bg: 0xFFFFFF,
                panel_surface: 0xF7F8FA,
                toolbar_bg: 0xF7F8FA,
                island_frame_bg: 0xEEF0F4,
                island_bg: 0xFFFFFF,
                island_border: 0xD5D8E0,
                island_border_focused: 0xAEB9CE,
                island_tab_bg: 0xF2F4F8,
                island_tab_border: 0xD0D4DE,
                island_tab_active_bg: 0xE5EEFF,
                island_tab_active_border: 0x8CB3F6,
                project_badge_bg: 0xD4921A,
                project_badge_fg: 0xFFFFFF,
                popover_surface: 0xFFFFFF,
                popup_border: 0xC9CCD6,
                popup_advertiser_bg: 0xF2F2F2,
                hairline_border: 0xEBECF0,
                stripe_separator: 0xC9CCD6,
                control_border: 0xC9CCD6,
                hover_surface: 0xEBECF0,
                pressed_surface: 0xDFE1E5,
                selected_active: 0xD4E2FF,
                selected_inactive: 0xDFE1E5,
                stripe_selected_inactive: 0xDFE1E5,
                segmented_track_bg: 0xEBECF0,
                segmented_selected_bg: 0xFFFFFF,
                segmented_selected_border: 0xA8ADBD,
                current_branch_bg: 0xEDF3FF,
                focus_ring: 0x3574F0,
                disabled_bg: 0xFFFFFF,
                disabled_fg: 0xA8ADBD,
                text_primary: 0x000000,
                text_bright: 0x000000,
                text_secondary: 0x5A5D6B,
                text_muted: 0x818594,
                icon_default: 0x6C707E,
                accent: 0x3574F0,
                accent_hover: 0x3369D6,
                accent_pressed: 0x315FBD,
                accent_fg: 0xFFFFFF,
                danger: 0xDB3B4B,
                danger_hover: 0xCC3645,
                danger_pressed: 0xBC303E,
                danger_fg: 0xFFFFFF,
                warning: 0xC27D04,
                success: 0x208A3C,
                git_added: 0x208A3C,
                git_modified: 0x3574F0,
                git_deleted: 0x818594,
                git_conflict: 0xDB3B4B,
                git_untracked: 0xB85516,
                diff_hunk_bg: 0xF7F8FA,
                diff_gutter_bg: 0xFFFFFF,
                diff_gutter_border: 0xEBECF0,
                diff_add_bg: 0xE6F7E9,
                diff_add_word_bg: 0xC5E5CC,
                diff_add_gutter: 0x89C398,
                diff_mod_bg: 0xEDF3FF,
                diff_mod_word_bg: 0xC2D6FC,
                diff_mod_gutter: 0x88ADF7,
                diff_del_bg: 0xF2F3F6,
                diff_del_word_bg: 0xD3D5DB,
                diff_del_gutter: 0xA8ADBD,
                diff_conflict_bg: 0xFFF2F3,
                diff_conflict_border: 0xDB3B4B,
                ref_pill_bg: 0xEBECF0,
                ref_pill_border: 0xD3D5DB,
                ref_head_icon: 0xDF9303,
                ref_local_icon: 0x369650,
                ref_remote_icon: 0x834DF0,
                ref_tag_icon: 0x6C707E,
                badge_head_bg: 0xFFF5DB,
                badge_head_fg: 0xA46704,
                badge_local_bg: 0xEDF3FF,
                badge_local_fg: 0x2E55A3,
                badge_remote_bg: 0xEBECF0,
                badge_remote_fg: 0x5A5D6B,
                badge_worktree_bg: 0xDAF4F5,
                badge_worktree_fg: 0x077A7F,
                speed_search_match_bg: 0xC2D6FC,
                agent_blocked: 0xCC3636,
                agent_done: 0x067D17,
                agent_working: 0x3574F0,
                agent_idle: 0x6C707E,
                agent_unknown: 0x871094,
                dag_lanes: [0x3574F0, 0x208A3C, 0xE56D17, 0x834DF0, 0x039BA1, 0xDF9303],
            },
        }
    }
}

/// Git- and Agent-specific semantic colors extending `gpui-component`'s ThemeColor.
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
                    "#3574F0", "#549159", "#C77DBB", "#E0A82E", "#2AACB8", "#DB5C5C",
                ],
            },
            IntUiMode::Light => Self {
                git_added: "#067D17",
                git_modified: "#0033B3",
                git_deleted: "#8C8C8C",
                git_conflict: "#CC3636",
                agent_blocked: "#CC3636",
                agent_done: "#067D17",
                agent_working: "#3574F0",
                agent_idle: "#6C707E",
                agent_unknown: "#871094",
                dag_lanes: [
                    "#3574F0", "#067D17", "#871094", "#C27D0E", "#00627A", "#CC3636",
                ],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn dark_and_light_tokens_differ() {
        let dark = GitThemeExt::for_mode(IntUiMode::Dark);
        let light = GitThemeExt::for_mode(IntUiMode::Light);
        assert_ne!(dark.git_added, light.git_added);
        assert_eq!(dark.agent_working, "#3574F0");
    }

    #[test]
    fn parses_bundled_int_ui_theme_json_files() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dark = load_theme_bundle(&root.join("themes/int-ui-dark.json")).expect("dark theme");
        let light = load_theme_bundle(&root.join("themes/int-ui-light.json")).expect("light theme");

        assert_eq!(dark.themes[0].font_family, "Inter");
        assert_eq!(dark.themes[0].mono_font_family, "JetBrains Mono");
        assert_eq!(dark.themes[0].font_size, 13);
        assert_eq!(dark.themes[0].mono_font_size, 13);
        assert_eq!(dark.themes[0].radius, 4);
        assert_eq!(dark.themes[0].radius_lg, 6);
        assert!(!dark.themes[0].shadow);
        assert_eq!(dark.themes[0].colors.primary, "#3574F0");
        assert_eq!(light.themes[0].colors.primary, "#3574F0");
        assert_eq!(
            dark.themes[0]
                .highlight
                .syntax
                .keyword
                .as_ref()
                .and_then(|s| s.color.as_deref()),
            Some("#CF8E6D")
        );
        assert_eq!(
            light.themes[0]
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
        assert_eq!(dark.selected_active, 0x2E436E);
        assert_eq!(dark.selected_inactive, 0x43454A);
        assert_eq!(dark.focus_ring, 0x3574F0);

        assert_eq!(light.window_canvas, 0xF7F8FA);
        assert_eq!(light.editor_bg, 0xFFFFFF);
        assert_eq!(light.selected_active, 0xD4E2FF);
        assert_eq!(light.selected_inactive, 0xDFE1E5);
        assert_eq!(light.focus_ring, 0x3574F0);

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
