// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolPanel {
    Commit,
    Worktrees,
    Agents,
    Branches,
    GitLog,
    Console,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitLogPlacement {
    /// Rebased signature layout: Git Log occupies the primary center area.
    MainCenter,
    /// Traditional IntelliJ layout: Git Log docked in the bottom tool window.
    BottomDock,
}

#[derive(Debug, Clone)]
pub struct ShellState {
    pub active_left_panel: Option<ToolPanel>,
    pub git_log_placement: GitLogPlacement,
    pub blocked_agents: usize,
    pub done_agents: usize,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            active_left_panel: Some(ToolPanel::Worktrees),
            git_log_placement: GitLogPlacement::MainCenter,
            blocked_agents: 0,
            done_agents: 0,
        }
    }
}

impl ShellState {
    pub fn toggle_git_log_placement(&mut self) {
        self.git_log_placement = match self.git_log_placement {
            GitLogPlacement::MainCenter => GitLogPlacement::BottomDock,
            GitLogPlacement::BottomDock => GitLogPlacement::MainCenter,
        };
    }
}
