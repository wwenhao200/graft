// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use graft_agent_manager::ManagedAgent;
use graft_git_core::worktree::WorktreeInfo;

/// ViewModel backing the single-window multi-worktree & agent workbench.
#[derive(Debug, Default)]
pub struct WorkbenchState {
    pub worktrees: Vec<WorktreeInfo>,
    pub active_worktree_idx: usize,
    pub agents: Vec<ManagedAgent>,
}

impl WorkbenchState {
    pub fn active_worktree(&self) -> Option<&WorktreeInfo> {
        self.worktrees.get(self.active_worktree_idx)
    }

    pub fn switch_worktree(&mut self, idx: usize) -> bool {
        if idx < self.worktrees.len() {
            self.active_worktree_idx = idx;
            true
        } else {
            false
        }
    }

    pub fn sort_agents_by_urgency(&mut self) {
        self.agents.sort_by_key(|a| a.state);
    }
}
