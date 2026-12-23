// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

#[cfg(feature = "gui")]
mod app_theme;
#[cfg(feature = "gui")]
mod assets;
mod config;
mod logging;
#[cfg(feature = "gui")]
mod views;
#[cfg(feature = "gui")]
mod workbench;

use graft_theme_intui::GitThemeExt;
use graft_ui_shell::ShellState;
use graft_views::WorkbenchState;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let started = Instant::now();
    tracing_subscriber::fmt::init();

    let smoke_test = std::env::args().any(|arg| arg == "--smoke-test");

    let data_dir = config::app_data_dir();
    if !smoke_test {
        logging::install_panic_hook(data_dir.join("logs"));
    }

    let settings_path = data_dir.join("settings.json");
    let state_path = data_dir.join("state.json");
    let settings = config::load_or_default_settings(&settings_path);
    let state = config::load_or_default_state(&state_path);
    if !smoke_test {
        if !settings_path.exists() {
            let _ = config::save_json_atomic(&settings_path, &settings);
        }
        if !state_path.exists() {
            let _ = config::save_json_atomic(&state_path, &state);
        }
    }

    settings.locale.apply();
    let _theme_ext = GitThemeExt::for_mode(settings.theme_mode);
    let shell = ShellState::default();
    let workbench = WorkbenchState::default();

    let pkg_managed = std::env::current_exe()
        .map(|p| graft_updater::is_managed_by_package_manager(&p))
        .unwrap_or(false);

    tracing::info!(
        app = %graft_i18n::translate("app.title"),
        locale = settings.locale.as_code(),
        theme = ?settings.theme_mode,
        git_log_placement = ?shell.git_log_placement,
        window_size = %format!("{}x{}", state.window_bounds.width, state.window_bounds.height),
        worktrees = workbench.worktrees.len(),
        pkg_managed,
        startup_ms = started.elapsed().as_millis(),
        smoke_test,
        "Graft initialized"
    );

    #[cfg(feature = "gui")]
    if !smoke_test {
        let repo_root = state
            .last_repo_path
            .as_deref()
            .map(std::path::PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
        workbench::run_gui(&repo_root, settings_path, state_path, settings, state);
    }

    Ok(())
}
