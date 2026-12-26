// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::presets::{find_executable_in_dirs, find_executable_in_path};
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Discovery result for the local `herdr-core` (`hc`) CLI/daemon binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HcDiscovery {
    pub binary_path: Option<PathBuf>,
    pub version: Option<String>,
    pub install_command: &'static str,
}

impl HcDiscovery {
    pub fn is_installed(&self) -> bool {
        self.binary_path.is_some()
    }
}

/// Official one-line install command for `herdr-core` on the current platform.
pub fn hc_install_command() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "powershell -c \"irm https://releases.herdr.dev/core/install.ps1 | iex\""
    }
    #[cfg(not(target_os = "windows"))]
    {
        "curl -fsSL https://releases.herdr.dev/core/install.sh | sh"
    }
}

/// Default local IPC endpoint path used by `herdr-core`.
pub fn default_ipc_endpoint() -> String {
    #[cfg(target_os = "windows")]
    {
        r"\\.\pipe\herdr-core-default".to_string()
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(home) = env::var("HOME") {
            format!("{home}/.local/state/herdr-core/default/default.sock")
        } else {
            "/tmp/herdr-core-default.sock".to_string()
        }
    }
}

/// Discover `hc` on `PATH` and well-known user installation directories.
pub fn discover_hc() -> HcDiscovery {
    let binary_path = find_hc_binary();
    let version = binary_path.as_deref().and_then(probe_hc_version);
    HcDiscovery {
        binary_path,
        version,
        install_command: hc_install_command(),
    }
}

/// Environment variable allowing developers or custom packagers to point Graft at a specific
/// `hc` binary path.
pub const HC_PATH_ENV: &str = "GRAFT_HC_PATH";

/// Return candidate sidecar directories relative to the running Graft executable.
///
/// Covers:
/// - Windows release zip / installer: `<exe_dir>/hc.exe` and `<exe_dir>/bin/hc.exe`
/// - macOS `.app` bundle: `Graft.app/Contents/MacOS/hc`, `Contents/Resources/bin/hc`,
///   and `Contents/Resources/hc`
pub fn sidecar_candidate_dirs(exe_path: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let Some(exe_dir) = exe_path.parent() else {
        return dirs;
    };
    dirs.push(exe_dir.to_path_buf());
    dirs.push(exe_dir.join("bin"));
    if let Some(contents_dir) = exe_dir.parent() {
        let resources = contents_dir.join("Resources");
        dirs.push(resources.join("bin"));
        dirs.push(resources);
    }
    dirs
}

/// Locate the `hc` binary without spawning it.
///
/// Search order:
/// 1. `GRAFT_HC_PATH` environment variable override (if set and points to an existing file).
/// 2. Bundled sidecar next to the Graft executable (`graft.exe` / `Graft.app/Contents/MacOS`).
/// 3. System `PATH`.
/// 4. Well-known per-user installation directories (`~/.local/bin`, `%LOCALAPPDATA%\herdr-core`, etc.).
pub fn find_hc_binary() -> Option<PathBuf> {
    if let Ok(explicit) = env::var(HC_PATH_ENV) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Ok(exe_path) = env::current_exe() {
        let sidecar_dirs = sidecar_candidate_dirs(&exe_path);
        if let Some(found) = find_executable_in_dirs("hc", &sidecar_dirs) {
            return Some(found);
        }
    }

    if let Some(found) = find_executable_in_path("hc") {
        return Some(found);
    }

    let mut extra_dirs = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
            extra_dirs.push(PathBuf::from(&local_app_data).join("herdr-core"));
            extra_dirs.push(
                PathBuf::from(local_app_data)
                    .join("Programs")
                    .join("herdr-core"),
            );
        }
        if let Ok(profile) = env::var("USERPROFILE") {
            extra_dirs.push(PathBuf::from(&profile).join(".local").join("bin"));
            extra_dirs.push(PathBuf::from(profile).join(".cargo").join("bin"));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(home) = env::var("HOME") {
            extra_dirs.push(PathBuf::from(&home).join(".local").join("bin"));
            extra_dirs.push(PathBuf::from(&home).join(".cargo").join("bin"));
            extra_dirs.push(PathBuf::from("/opt/homebrew/bin"));
            extra_dirs.push(PathBuf::from("/usr/local/bin"));
        }
    }

    find_executable_in_dirs("hc", &extra_dirs)
}

/// Run `hc --version` quietly to extract the installed version string.
pub fn probe_hc_version(binary: &Path) -> Option<String> {
    let mut cmd = Command::new(binary);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_non_empty_install_command_and_ipc_endpoint() {
        assert!(!hc_install_command().is_empty());
        assert!(!default_ipc_endpoint().is_empty());
    }

    #[test]
    fn resolves_windows_and_macos_sidecar_candidate_dirs() {
        let fake_exe = PathBuf::from("/Applications/Graft.app/Contents/MacOS/graft");
        let dirs = sidecar_candidate_dirs(&fake_exe);
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/Applications/Graft.app/Contents/MacOS"),
                PathBuf::from("/Applications/Graft.app/Contents/MacOS/bin"),
                PathBuf::from("/Applications/Graft.app/Contents/Resources/bin"),
                PathBuf::from("/Applications/Graft.app/Contents/Resources"),
            ]
        );
    }
}
