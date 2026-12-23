// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::Result;
use graft_i18n::AppLocale;
use graft_theme_intui::IntUiMode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

fn default_true() -> bool {
    true
}

fn default_bottom_height() -> u32 {
    260
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettings {
    pub schema_version: u32,
    pub theme_mode: IntUiMode,
    pub locale: AppLocale,
    pub worktree_path_template: String,
    #[serde(default)]
    pub compact_density: bool,
    #[serde(default)]
    pub git_log_placement_bottom: bool,
    #[serde(default = "default_true")]
    pub auto_refresh: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            theme_mode: IntUiMode::Dark,
            locale: AppLocale::detect_system(),
            worktree_path_template: "../<repo>-worktrees/<branch>".to_string(),
            compact_density: false,
            git_log_placement_bottom: false,
            auto_refresh: true,
        }
    }
}

/// Resolve the OS-native app data directory without ever polluting user Git repo roots.
pub fn app_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("graft");
    }

    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("dev.graft.app");
    }

    std::env::temp_dir().join("graft")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Default for WindowBounds {
    fn default() -> Self {
        Self {
            x: 120,
            y: 80,
            width: 1440,
            height: 900,
        }
    }
}

/// Ephemeral workspace UI state persisted separately from user preferences (`settings.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppState {
    pub schema_version: u32,
    pub window_bounds: WindowBounds,
    pub last_repo_path: Option<String>,
    pub active_worktree_path: Option<String>,
    pub recent_repos: Vec<String>,
    pub left_dock_width_px: u32,
    pub right_dock_width_px: u32,
    #[serde(default = "default_bottom_height")]
    pub bottom_dock_height_px: u32,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            window_bounds: WindowBounds::default(),
            last_repo_path: None,
            active_worktree_path: None,
            recent_repos: Vec::new(),
            left_dock_width_px: 268,
            right_dock_width_px: 480,
            bottom_dock_height_px: default_bottom_height(),
        }
    }
}

pub fn load_or_default_settings(path: &Path) -> AppSettings {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
}

pub fn load_or_default_state(path: &Path) -> AppState {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => AppState::default(),
    }
}

/// Atomically persist JSON config (`write tmp -> rename`) so crashes never corrupt settings.
pub fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(value)?;
    fs::write(&tmp, data)?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrips_settings_atomically() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let settings = AppSettings {
            locale: AppLocale::En,
            ..AppSettings::default()
        };
        save_json_atomic(&path, &settings).expect("save");
        let loaded = load_or_default_settings(&path);
        assert_eq!(loaded, settings);
    }

    #[test]
    fn roundtrips_state_atomically() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let state = AppState {
            last_repo_path: Some("E:/code/rustpro/graft".to_string()),
            recent_repos: vec!["E:/code/rustpro/graft".to_string()],
            ..AppState::default()
        };
        save_json_atomic(&path, &state).expect("save");
        let loaded = load_or_default_state(&path);
        assert_eq!(loaded, state);
    }

    #[test]
    fn config_persists_density_placement_and_auto_refresh_with_backwards_compat() {
        let legacy = r#"{
            "schema_version": 1,
            "theme_mode": "Dark",
            "locale": "En",
            "worktree_path_template": "../<repo>-wt/<branch>"
        }"#;
        let parsed: AppSettings = serde_json::from_str(legacy).expect("legacy settings parse");
        assert!(!parsed.compact_density);
        assert!(!parsed.git_log_placement_bottom);
        assert!(parsed.auto_refresh);

        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let custom = AppSettings {
            compact_density: true,
            git_log_placement_bottom: true,
            auto_refresh: false,
            ..AppSettings::default()
        };
        save_json_atomic(&path, &custom).expect("save custom");
        assert_eq!(load_or_default_settings(&path), custom);
    }
}
