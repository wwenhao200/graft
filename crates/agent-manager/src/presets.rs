// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::AgentLaunchSpec;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentPreset {
    ClaudeCode,
    Codex,
    GeminiCli,
    OpenCode,
}

impl AgentPreset {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::GeminiCli => "Gemini CLI",
            Self::OpenCode => "OpenCode",
        }
    }

    pub fn default_program(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::GeminiCli => "gemini",
            Self::OpenCode => "opencode",
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_preset_launch_spec_bound_to_worktree() {
        let spec = AgentPreset::ClaudeCode.launch_spec(Path::new("E:/repo-wt/feat"), vec![]);
        assert_eq!(spec.program, "claude");
        assert_eq!(spec.worktree_path, Path::new("E:/repo-wt/feat"));
    }
}
