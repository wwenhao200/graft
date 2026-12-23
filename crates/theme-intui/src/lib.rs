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
    pub font_family: String,
    pub font_size: u32,
    pub mono_font_family: String,
    pub mono_font_size: u32,
    pub radius: u32,
    pub radius_lg: u32,
    pub shadow: bool,
    pub colors: ThemePalette,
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
        assert_eq!(dark.themes[0].radius, 4);
        assert!(!dark.themes[0].shadow);
        assert_eq!(dark.themes[0].colors.primary, "#3574F0");
        assert_eq!(light.themes[0].colors.primary, "#3574F0");
    }
}
