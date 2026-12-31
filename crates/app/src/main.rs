// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

#![cfg_attr(
    all(not(debug_assertions), feature = "gui", target_os = "windows"),
    windows_subsystem = "windows"
)]

#[cfg(target_os = "macos")]
mod large_alloc;

#[cfg(target_os = "macos")]
#[global_allocator]
static ALLOC: large_alloc::LargeAlloc = large_alloc::LargeAlloc;

#[cfg(feature = "gui")]
mod app_menu;
#[cfg(feature = "gui")]
mod app_theme;
#[cfg(feature = "gui")]
mod assets;
mod config;
mod logging;
mod notifications;
#[cfg(feature = "gui")]
mod ui_verify;
#[cfg(feature = "gui")]
mod views;
#[cfg(feature = "gui")]
mod window_state;
#[cfg(feature = "gui")]
mod workbench;

use graft_theme_intui::GitThemeExt;
use graft_ui_shell::ShellState;
use graft_views::WorkbenchState;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliMode {
    Normal(Option<PathBuf>),
    SmokeTest,
    VerifyUi,
    UiCapture(PathBuf),
}

fn parse_cli_mode<I, S>(args: I) -> CliMode
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter().skip(1);
    let mut repo_arg: Option<PathBuf> = None;
    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        match s {
            "--smoke-test" => return CliMode::SmokeTest,
            "--verify-ui" => return CliMode::VerifyUi,
            "--ui-capture" => {
                let dir = iter
                    .next()
                    .map(|v| PathBuf::from(v.as_ref()))
                    .unwrap_or_else(|| PathBuf::from("ui-capture"));
                return CliMode::UiCapture(dir);
            }
            other if !other.starts_with('-') && repo_arg.is_none() => {
                repo_arg = Some(PathBuf::from(other));
            }
            _ => {}
        }
    }
    CliMode::Normal(repo_arg)
}

fn main() -> anyhow::Result<()> {
    let started = Instant::now();
    let mode = parse_cli_mode(std::env::args());
    let smoke_test = mode == CliMode::SmokeTest;
    let data_dir = config::app_data_dir();
    if smoke_test {
        logging::init_logging(None);
    } else {
        let logs_dir = data_dir.join("logs");
        logging::init_logging(Some(&logs_dir));
        logging::install_panic_hook(logs_dir);
    }
    logging::record_breadcrumb(format!("startup mode={mode:?}"));

    #[cfg(feature = "gui")]
    match &mode {
        CliMode::VerifyUi => {
            ui_verify::run_ui_verification(None)?;
            tracing::info!(
                elapsed_ms = started.elapsed().as_millis(),
                "L3 live GPUI verification passed"
            );
            return Ok(());
        }
        CliMode::UiCapture(dir) => {
            ui_verify::run_ui_verification(Some(dir.clone()))?;
            tracing::info!(
                output_dir = %dir.display(),
                elapsed_ms = started.elapsed().as_millis(),
                "L3 verification + L4 UI capture passed"
            );
            return Ok(());
        }
        CliMode::Normal(_) | CliMode::SmokeTest => {}
    }

    #[cfg(not(feature = "gui"))]
    if matches!(mode, CliMode::VerifyUi | CliMode::UiCapture(_)) {
        anyhow::bail!("--verify-ui and --ui-capture require `--features gui`");
    }

    let settings_path = data_dir.join("settings.json");
    let state_path = data_dir.join("state.json");
    let settings = config::load_or_default_settings(&settings_path);
    let state = config::load_or_default_state(&state_path);
    if !smoke_test {
        graft_observability::init(graft_observability::ObservabilityConfig {
            logs_dir: data_dir.join("logs"),
            outbox_dir: data_dir.join("telemetry").join("outbox"),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            local_diagnostics_enabled: settings.telemetry.local_diagnostics_enabled,
            remote_upload_enabled: settings.telemetry.remote_upload_enabled,
            remote_endpoint: settings.telemetry.remote_endpoint.clone(),
            upload_crashes: settings.telemetry.upload_crashes,
            upload_performance: settings.telemetry.upload_performance,
        });
        graft_observability::mark_init_ms(started.elapsed().as_millis() as u64);
    }
    struct ObservabilityShutdownGuard(bool);
    impl Drop for ObservabilityShutdownGuard {
        fn drop(&mut self) {
            if self.0 {
                graft_observability::shutdown();
            }
        }
    }
    let _obs_guard = ObservabilityShutdownGuard(!smoke_test);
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
    if let CliMode::Normal(cli_repo_arg) = mode {
        let initial_repo = if let Some(arg_path) = cli_repo_arg.as_deref() {
            graft_git_core::cli::resolve_git_toplevel_sync(arg_path)
        } else if let Some(last_path) = state.last_repo_path.as_deref() {
            // If the last opened project disappeared on disk, stay on the Welcome Dashboard
            // so the user sees it grayed out with a missing-directory banner.
            graft_git_core::cli::resolve_git_toplevel_sync(&PathBuf::from(last_path))
        } else {
            std::env::current_dir()
                .ok()
                .as_deref()
                .and_then(graft_git_core::cli::resolve_git_toplevel_sync)
        };
        workbench::run_gui(initial_repo, settings_path, state_path, settings, state);
    }

    Ok(())
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn parses_smoke_verify_and_ui_capture_cli_modes() {
        assert_eq!(parse_cli_mode(["graft"]), CliMode::Normal(None));
        assert_eq!(
            parse_cli_mode(["graft", "E:/code/demo"]),
            CliMode::Normal(Some(PathBuf::from("E:/code/demo")))
        );
        assert_eq!(
            parse_cli_mode(["graft", "--smoke-test"]),
            CliMode::SmokeTest
        );
        assert_eq!(parse_cli_mode(["graft", "--verify-ui"]), CliMode::VerifyUi);
        assert_eq!(
            parse_cli_mode(["graft", "--ui-capture", "C:/tmp/shots"]),
            CliMode::UiCapture(PathBuf::from("C:/tmp/shots"))
        );
    }
}
