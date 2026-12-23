// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

mod config;

use graft_theme_intui::GitThemeExt;
use graft_ui_shell::ShellState;
use graft_views::WorkbenchState;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let started = Instant::now();
    tracing_subscriber::fmt::init();

    let smoke_test = std::env::args().any(|arg| arg == "--smoke-test");

    let data_dir = config::app_data_dir();
    let settings_path = data_dir.join("settings.json");
    let settings = config::load_or_default_settings(&settings_path);
    if !smoke_test && !settings_path.exists() {
        let _ = config::save_json_atomic(&settings_path, &settings);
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
        worktrees = workbench.worktrees.len(),
        pkg_managed,
        startup_ms = started.elapsed().as_millis(),
        smoke_test,
        "Graft initialized"
    );

    Ok(())
}
