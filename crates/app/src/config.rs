// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::Result;
use graft_i18n::AppLocale;
use graft_theme_intui::IntUiMode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn default_true() -> bool {
    true
}

fn default_bottom_height() -> u32 {
    260
}

pub const LOG_COL_AUTHOR_DEFAULT_PX: u32 = 96;
pub const LOG_COL_AUTHOR_MIN_PX: u32 = 72;
pub const LOG_COL_AUTHOR_MAX_PX: u32 = 240;

pub const LOG_COL_DATE_DEFAULT_PX: u32 = 128;
pub const LOG_COL_DATE_MIN_PX: u32 = 112;
pub const LOG_COL_DATE_MAX_PX: u32 = 200;

pub const LOG_COL_HASH_DEFAULT_PX: u32 = 64;
pub const LOG_COL_HASH_MIN_PX: u32 = 56;
pub const LOG_COL_HASH_MAX_PX: u32 = 110;

fn default_log_col_author() -> u32 {
    LOG_COL_AUTHOR_DEFAULT_PX
}

fn default_log_col_date() -> u32 {
    LOG_COL_DATE_DEFAULT_PX
}

fn default_log_col_hash() -> u32 {
    LOG_COL_HASH_DEFAULT_PX
}

pub const UI_ZOOM_DEFAULT_PERCENT: u32 = 100;
pub const UI_ZOOM_MIN_PERCENT: u32 = 75;
pub const UI_ZOOM_MAX_PERCENT: u32 = 200;
#[cfg(feature = "gui")]
pub const UI_ZOOM_PRESETS: &[u32] = &[85, 90, 100, 110, 125, 150];

pub const UI_FONT_SIZE_DEFAULT_PX: u32 = 13;
pub const UI_FONT_SIZE_MIN_PX: u32 = 10;
pub const UI_FONT_SIZE_MAX_PX: u32 = 24;
#[cfg(feature = "gui")]
pub const UI_FONT_SIZE_PRESETS: &[u32] = &[11, 12, 13, 14, 15, 16, 18, 20, 22, 24];

pub const UI_FONT_FAMILY_DEFAULT: &str = "Inter";
#[cfg(feature = "gui")]
pub const UI_FONT_FAMILY_PRESETS: &[&str] = &[
    "Inter",
    "Segoe UI",
    "Microsoft YaHei UI",
    "PingFang SC",
    "SF Pro Text",
    "Arial",
];

pub const EDITOR_FONT_SIZE_DEFAULT_PX: u32 = 13;
pub const EDITOR_FONT_SIZE_MIN_PX: u32 = 10;
pub const EDITOR_FONT_SIZE_MAX_PX: u32 = 28;
#[cfg(feature = "gui")]
pub const EDITOR_FONT_SIZE_PRESETS: &[u32] = &[11, 12, 13, 14, 15, 16, 18, 20, 22, 24];

pub const EDITOR_FONT_FAMILY_DEFAULT: &str = "JetBrains Mono";
#[cfg(feature = "gui")]
pub const EDITOR_FONT_FAMILY_PRESETS: &[&str] = &[
    "JetBrains Mono",
    "Cascadia Mono",
    "Consolas",
    "Fira Code",
    "SF Mono",
    "Menlo",
    "Courier New",
];

fn default_ui_zoom_percent() -> u32 {
    UI_ZOOM_DEFAULT_PERCENT
}

fn default_ui_font_size_px() -> u32 {
    UI_FONT_SIZE_DEFAULT_PX
}

fn default_ui_font_family() -> String {
    UI_FONT_FAMILY_DEFAULT.to_string()
}

fn default_editor_font_size_px() -> u32 {
    EDITOR_FONT_SIZE_DEFAULT_PX
}

fn default_editor_font_family() -> String {
    EDITOR_FONT_FAMILY_DEFAULT.to_string()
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
    #[serde(default = "default_ui_zoom_percent")]
    pub ui_zoom_percent: u32,
    #[serde(default = "default_ui_font_size_px")]
    pub ui_font_size_px: u32,
    #[serde(default = "default_ui_font_family")]
    pub ui_font_family: String,
    #[serde(default = "default_editor_font_size_px")]
    pub editor_font_size_px: u32,
    #[serde(default = "default_editor_font_family")]
    pub editor_font_family: String,
    #[serde(default = "default_true")]
    pub display_balloon_notifications: bool,
    #[serde(default = "default_true")]
    pub enable_system_notifications: bool,
}

impl AppSettings {
    pub fn clamp_typography(&mut self) {
        self.ui_zoom_percent = self
            .ui_zoom_percent
            .clamp(UI_ZOOM_MIN_PERCENT, UI_ZOOM_MAX_PERCENT);
        self.ui_font_size_px = self
            .ui_font_size_px
            .clamp(UI_FONT_SIZE_MIN_PX, UI_FONT_SIZE_MAX_PX);
        self.editor_font_size_px = self
            .editor_font_size_px
            .clamp(EDITOR_FONT_SIZE_MIN_PX, EDITOR_FONT_SIZE_MAX_PX);
        if self.ui_font_family.trim().is_empty() {
            self.ui_font_family = UI_FONT_FAMILY_DEFAULT.to_string();
        }
        if self.editor_font_family.trim().is_empty() {
            self.editor_font_family = EDITOR_FONT_FAMILY_DEFAULT.to_string();
        }
    }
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
            ui_zoom_percent: UI_ZOOM_DEFAULT_PERCENT,
            ui_font_size_px: UI_FONT_SIZE_DEFAULT_PX,
            ui_font_family: UI_FONT_FAMILY_DEFAULT.to_string(),
            editor_font_size_px: EDITOR_FONT_SIZE_DEFAULT_PX,
            editor_font_family: EDITOR_FONT_FAMILY_DEFAULT.to_string(),
            display_balloon_notifications: true,
            enable_system_notifications: true,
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

#[cfg(any(feature = "gui", test))]
pub const MAX_RECENT_REPOS: usize = 12;

#[cfg(any(feature = "gui", test))]
fn normalize_repo_key(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    #[cfg(target_os = "windows")]
    {
        trimmed.replace('\\', "/").to_ascii_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        trimmed.to_string()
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
    #[serde(default = "default_true")]
    pub changes_tree_view: bool,
    #[serde(default = "default_log_col_author")]
    pub log_col_author_px: u32,
    #[serde(default = "default_log_col_date")]
    pub log_col_date_px: u32,
    #[serde(default = "default_log_col_hash")]
    pub log_col_hash_px: u32,
    #[serde(default)]
    pub log_search_history: Vec<String>,
    #[serde(default = "default_diff_split_ratio_permille")]
    pub diff_split_ratio_permille: u32,
}

fn default_diff_split_ratio_permille() -> u32 {
    500
}

#[cfg(any(feature = "gui", test))]
impl AppState {
    /// Record an opened Git repository at the front of `recent_repos` (deduplicated & capped)
    /// and update `last_repo_path`.
    pub fn record_recent_repo(&mut self, path: &Path) {
        let display = path.to_string_lossy().to_string();
        if display.trim().is_empty() {
            return;
        }
        let target_key = normalize_repo_key(&display);
        self.recent_repos
            .retain(|existing| normalize_repo_key(existing) != target_key);
        self.recent_repos.insert(0, display.clone());
        self.recent_repos.truncate(MAX_RECENT_REPOS);
        self.last_repo_path = Some(display);
    }

    /// Remove a repository entry from `recent_repos` and clear `last_repo_path` if it matches.
    pub fn remove_recent_repo(&mut self, path: &str) {
        let target_key = normalize_repo_key(path);
        self.recent_repos
            .retain(|existing| normalize_repo_key(existing) != target_key);
        if self
            .last_repo_path
            .as_deref()
            .is_some_and(|p| normalize_repo_key(p) == target_key)
        {
            self.last_repo_path = None;
        }
    }
}

impl AppState {
    pub fn set_log_col_author_px(&mut self, width_px: u32) {
        self.log_col_author_px = width_px.clamp(LOG_COL_AUTHOR_MIN_PX, LOG_COL_AUTHOR_MAX_PX);
    }

    pub fn set_log_col_date_px(&mut self, width_px: u32) {
        self.log_col_date_px = width_px.clamp(LOG_COL_DATE_MIN_PX, LOG_COL_DATE_MAX_PX);
    }

    pub fn set_log_col_hash_px(&mut self, width_px: u32) {
        self.log_col_hash_px = width_px.clamp(LOG_COL_HASH_MIN_PX, LOG_COL_HASH_MAX_PX);
    }

    pub fn clamp_log_columns(&mut self) {
        self.set_log_col_author_px(self.log_col_author_px);
        self.set_log_col_date_px(self.log_col_date_px);
        self.set_log_col_hash_px(self.log_col_hash_px);
        self.diff_split_ratio_permille = self.diff_split_ratio_permille.clamp(180, 820);
    }

    pub fn diff_split_ratio(&self) -> f32 {
        (self.diff_split_ratio_permille.clamp(180, 820) as f32) / 1000.0
    }

    pub fn set_diff_split_ratio(&mut self, ratio: f32) {
        let clamped = if ratio.is_finite() {
            ratio.clamp(0.18, 0.82)
        } else {
            0.5
        };
        self.diff_split_ratio_permille = (clamped * 1000.0).round() as u32;
    }

    /// Record a Commit Log search query at the front of `log_search_history` (deduplicated, capped at 12).
    pub fn record_log_search_history(&mut self, query: &str) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        self.log_search_history.retain(|h| h != trimmed);
        self.log_search_history.insert(0, trimmed.to_string());
        self.log_search_history.truncate(12);
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            window_bounds: WindowBounds::default(),
            last_repo_path: None,
            active_worktree_path: None,
            recent_repos: Vec::new(),
            left_dock_width_px: 292,
            right_dock_width_px: 480,
            bottom_dock_height_px: default_bottom_height(),
            changes_tree_view: true,
            log_col_author_px: LOG_COL_AUTHOR_DEFAULT_PX,
            log_col_date_px: LOG_COL_DATE_DEFAULT_PX,
            log_col_hash_px: LOG_COL_HASH_DEFAULT_PX,
            log_search_history: Vec::new(),
            diff_split_ratio_permille: 500,
        }
    }
}

pub fn load_or_default_settings(path: &Path) -> AppSettings {
    match fs::read(path) {
        Ok(bytes) => {
            let mut settings: AppSettings = serde_json::from_slice(&bytes).unwrap_or_default();
            settings.clamp_typography();
            settings
        }
        Err(_) => AppSettings::default(),
    }
}

pub fn load_or_default_state(path: &Path) -> AppState {
    match fs::read(path) {
        Ok(bytes) => {
            let mut state: AppState = serde_json::from_slice(&bytes).unwrap_or_default();
            state.clamp_log_columns();
            state
        }
        Err(_) => AppState::default(),
    }
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Atomically persist JSON config (`write unique tmp -> rename`) so crashes or concurrent
/// saves never corrupt settings.
pub fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let tmp = path.with_file_name(format!("{file_name}.{pid}.{seq}.tmp"));
    let data = serde_json::to_vec_pretty(value)?;
    fs::write(&tmp, data)?;
    if fs::rename(&tmp, path).is_err() {
        // Windows `MoveFile` cannot overwrite an existing destination directly.
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path)?;
    }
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
    fn roundtrips_state_atomically_and_clamps_log_columns() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("state.json");
        let mut state = AppState {
            last_repo_path: Some("E:/code/rustpro/graft".to_string()),
            recent_repos: vec!["E:/code/rustpro/graft".to_string()],
            changes_tree_view: false,
            ..AppState::default()
        };
        state.set_log_col_author_px(999);
        state.set_log_col_date_px(10);
        state.set_log_col_hash_px(84);
        assert_eq!(state.log_col_author_px, LOG_COL_AUTHOR_MAX_PX);
        assert_eq!(state.log_col_date_px, LOG_COL_DATE_MIN_PX);
        assert_eq!(state.log_col_hash_px, 84);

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
        assert_eq!(parsed.ui_zoom_percent, UI_ZOOM_DEFAULT_PERCENT);
        assert_eq!(parsed.ui_font_size_px, UI_FONT_SIZE_DEFAULT_PX);
        assert_eq!(parsed.editor_font_size_px, EDITOR_FONT_SIZE_DEFAULT_PX);

        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let mut custom = AppSettings {
            compact_density: true,
            git_log_placement_bottom: true,
            auto_refresh: false,
            ui_zoom_percent: 125,
            ui_font_size_px: 15,
            editor_font_size_px: 16,
            ..AppSettings::default()
        };
        custom.clamp_typography();
        save_json_atomic(&path, &custom).expect("save custom");
        assert_eq!(load_or_default_settings(&path), custom);

        let mut out_of_range = AppSettings {
            ui_zoom_percent: 999,
            ui_font_size_px: 2,
            editor_font_size_px: 99,
            ..AppSettings::default()
        };
        out_of_range.clamp_typography();
        assert_eq!(out_of_range.ui_zoom_percent, UI_ZOOM_MAX_PERCENT);
        assert_eq!(out_of_range.ui_font_size_px, UI_FONT_SIZE_MIN_PX);
        assert_eq!(out_of_range.editor_font_size_px, EDITOR_FONT_SIZE_MAX_PX);

        // AppState diff_split_ratio persistence & clamping
        let state_path = dir.path().join("state.json");
        let mut st = AppState::default();
        assert!((st.diff_split_ratio() - 0.5).abs() < 1e-6);
        st.set_diff_split_ratio(0.64);
        save_json_atomic(&state_path, &st).expect("save state");
        let loaded_st = load_or_default_state(&state_path);
        assert!((loaded_st.diff_split_ratio() - 0.64).abs() < 1e-3);
        st.set_diff_split_ratio(0.05);
        assert!((st.diff_split_ratio() - 0.18).abs() < 1e-6);
        st.set_diff_split_ratio(0.99);
        assert!((st.diff_split_ratio() - 0.82).abs() < 1e-6);
    }

    #[test]
    fn records_deduplicates_caps_and_removes_recent_repos() {
        let mut state = AppState::default();
        for i in 0..15 {
            state.record_recent_repo(Path::new(&format!("E:/repos/project-{i}")));
        }
        assert_eq!(state.recent_repos.len(), MAX_RECENT_REPOS);
        assert_eq!(state.recent_repos[0], "E:/repos/project-14");
        assert_eq!(state.last_repo_path.as_deref(), Some("E:/repos/project-14"));

        // Re-recording an existing entry promotes it to front without duplicates.
        state.record_recent_repo(Path::new("E:/repos/project-10"));
        assert_eq!(state.recent_repos.len(), MAX_RECENT_REPOS);
        assert_eq!(state.recent_repos[0], "E:/repos/project-10");
        assert_eq!(
            state
                .recent_repos
                .iter()
                .filter(|p| p.ends_with("project-10"))
                .count(),
            1
        );

        state.remove_recent_repo("E:/repos/project-10");
        assert!(!state.recent_repos.iter().any(|p| p.ends_with("project-10")));
        assert!(state.last_repo_path.is_none());
    }
}
