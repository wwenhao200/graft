// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::AgentLaunchSpec;
use serde::{Deserialize, Serialize};
use std::env;
use std::path::{Path, PathBuf};

/// Built-in terminal and coding-agent launch presets shown in Graft's `+` launcher menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentPreset {
    Terminal,
    ClaudeCode,
    Codex,
    Copilot,
    GeminiCli,
    Pi,
    OpenCode,
}

/// Detection result for a single preset against the user's `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedAgentPreset {
    pub preset: AgentPreset,
    pub available: bool,
    pub resolved_path: Option<PathBuf>,
    /// 1-based numeric quick-launch shortcut (`1`, `2`, `3`, ...) assigned to installed agents.
    pub shortcut_digit: Option<u8>,
}

impl AgentPreset {
    /// Coding-agent presets shown under the "Start an agent" section (excludes plain `Terminal`).
    pub const AGENT_CATALOG: [AgentPreset; 6] = [
        AgentPreset::ClaudeCode,
        AgentPreset::Codex,
        AgentPreset::Copilot,
        AgentPreset::GeminiCli,
        AgentPreset::Pi,
        AgentPreset::OpenCode,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Copilot => "Copilot",
            Self::GeminiCli => "Gemini CLI",
            Self::Pi => "Pi",
            Self::OpenCode => "OpenCode",
        }
    }

    pub fn default_program(self) -> &'static str {
        match self {
            Self::Terminal => default_shell_program(),
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Copilot => "copilot",
            Self::GeminiCli => "gemini",
            Self::Pi => "pi",
            Self::OpenCode => "opencode",
        }
    }

    pub fn is_shell(self) -> bool {
        matches!(self, Self::Terminal)
    }

    pub fn launch_spec(self, worktree_path: &Path, extra_args: Vec<String>) -> AgentLaunchSpec {
        AgentLaunchSpec {
            name: self.display_name().to_string(),
            program: self.default_program().to_string(),
            args: extra_args,
            worktree_path: worktree_path.to_path_buf(),
        }
    }
}

/// Return the preferred interactive shell executable for the current OS.
pub fn default_shell_program() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        if find_executable_in_path("pwsh").is_some() {
            "pwsh"
        } else {
            "powershell"
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if find_executable_in_path("zsh").is_some() {
            "zsh"
        } else if find_executable_in_path("bash").is_some() {
            "bash"
        } else {
            "sh"
        }
    }
}

/// Scan `PATH` for all coding-agent presets, placing installed agents first with `1..N` shortcuts
/// and uninstalled agents afterwards with `available = false`.
pub fn detect_installed_presets() -> Vec<DetectedAgentPreset> {
    detect_presets_with_resolver(find_executable_in_path)
}

/// Deterministic helper for testing preset detection and shortcut assignment.
pub fn detect_presets_with_resolver<F>(mut resolver: F) -> Vec<DetectedAgentPreset>
where
    F: FnMut(&str) -> Option<PathBuf>,
{
    let mut installed = Vec::new();
    let mut missing = Vec::new();

    for preset in AgentPreset::AGENT_CATALOG {
        let resolved = resolver(preset.default_program());
        if resolved.is_some() {
            installed.push(DetectedAgentPreset {
                preset,
                available: true,
                resolved_path: resolved,
                shortcut_digit: None,
            });
        } else {
            missing.push(DetectedAgentPreset {
                preset,
                available: false,
                resolved_path: None,
                shortcut_digit: None,
            });
        }
    }

    for (idx, item) in installed.iter_mut().enumerate() {
        if idx < 9 {
            item.shortcut_digit = Some((idx + 1) as u8);
        }
    }

    installed.extend(missing);
    installed
}

/// Resolve an executable name against the current process `PATH` (handling Windows `.exe`/`.cmd`/`.bat`/`.ps1`).
pub fn find_executable_in_path(program: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = env::split_paths(&path_var).collect();
    find_executable_in_dirs(program, &dirs)
}

/// Resolve an executable name against an explicit list of directories.
pub fn find_executable_in_dirs(program: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let direct = Path::new(program);
    if direct.components().count() > 1 && direct.is_file() {
        return Some(direct.to_path_buf());
    }

    #[cfg(target_os = "windows")]
    let extensions: Vec<String> = {
        let mut exts = vec![
            ".exe".to_string(),
            ".cmd".to_string(),
            ".bat".to_string(),
            ".ps1".to_string(),
            ".com".to_string(),
        ];
        if let Ok(pathext) = env::var("PATHEXT") {
            for ext in pathext.split(';').filter(|s| !s.is_empty()) {
                let lower = ext.to_ascii_lowercase();
                if !exts.contains(&lower) {
                    exts.push(lower);
                }
            }
        }
        exts
    };

    for dir in dirs {
        let candidate = dir.join(program);
        if is_runnable_file(&candidate) {
            return Some(candidate);
        }

        #[cfg(target_os = "windows")]
        {
            for ext in &extensions {
                let with_ext = dir.join(format!("{program}{ext}"));
                if with_ext.is_file() {
                    return Some(with_ext);
                }
            }
        }
    }

    None
}

#[cfg(unix)]
fn is_runnable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && path
            .metadata()
            .map(|m| (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_runnable_file(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_preset_launch_spec_bound_to_worktree() {
        let spec = AgentPreset::ClaudeCode.launch_spec(Path::new("E:/repo-wt/feat"), vec![]);
        assert_eq!(spec.program, "claude");
        assert_eq!(spec.worktree_path, Path::new("E:/repo-wt/feat"));
    }

    #[test]
    fn sorts_installed_presets_first_and_assigns_numeric_shortcuts() {
        let detected = detect_presets_with_resolver(|prog| match prog {
            "codex" => Some(PathBuf::from("D:/npm/codex.ps1")),
            "claude" => Some(PathBuf::from("C:/Users/dev/.local/bin/claude.exe")),
            "opencode" => Some(PathBuf::from("D:/npm/opencode.ps1")),
            _ => None,
        });

        assert_eq!(detected.len(), AgentPreset::AGENT_CATALOG.len());
        assert_eq!(detected[0].preset, AgentPreset::ClaudeCode);
        assert_eq!(detected[0].shortcut_digit, Some(1));
        assert!(detected[0].available);

        assert_eq!(detected[1].preset, AgentPreset::Codex);
        assert_eq!(detected[1].shortcut_digit, Some(2));
        assert!(detected[1].available);

        assert_eq!(detected[2].preset, AgentPreset::OpenCode);
        assert_eq!(detected[2].shortcut_digit, Some(3));
        assert!(detected[2].available);

        for item in &detected[3..] {
            assert!(!item.available);
            assert_eq!(item.shortcut_digit, None);
        }
    }
}
