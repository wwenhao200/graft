// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod keymap;

/// Int UI compact geometry tokens (in logical pixels).
pub const TOOLBAR_HEIGHT_PX: u32 = 40;
pub const STRIPE_WIDTH_PX: u32 = 40;
pub const STATUS_BAR_HEIGHT_PX: u32 = 28;
pub const ROW_HEIGHT_COMPACT_PX: u32 = 22;
pub const ROW_HEIGHT_DEFAULT_PX: u32 = 24;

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
pub enum MainToolbarAction {
    Fetch,
    Pull,
    Push,
    BranchPicker,
    WorktreeSwitcher,
    SearchEverywhere,
    ToggleGitLogPlacement,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitLogPlacement {
    /// Rebased signature layout: Git Log occupies the primary center area.
    MainCenter,
    /// Traditional IntelliJ layout: Git Log docked in the bottom tool window.
    BottomDock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockBounds {
    pub left_width_px: u32,
    pub right_width_px: u32,
    pub bottom_height_px: u32,
}

impl Default for DockBounds {
    fn default() -> Self {
        Self {
            left_width_px: 260,
            right_width_px: 340,
            bottom_height_px: 280,
        }
    }
}

impl DockBounds {
    pub fn clamp(&mut self) {
        self.left_width_px = self.left_width_px.clamp(180, 560);
        self.right_width_px = self.right_width_px.clamp(220, 720);
        self.bottom_height_px = self.bottom_height_px.clamp(160, 640);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusBarSnapshot {
    pub active_branch: Option<String>,
    pub worktree_count: usize,
    pub ahead: usize,
    pub behind: usize,
    pub dirty_files: usize,
    pub blocked_agents: usize,
    pub done_agents: usize,
    pub is_syncing: bool,
}

#[derive(Debug, Clone)]
pub struct ShellState {
    pub active_left_panel: Option<ToolPanel>,
    pub active_right_panel: Option<ToolPanel>,
    pub git_log_placement: GitLogPlacement,
    pub docks: DockBounds,
    pub row_height_px: u32,
    pub status: StatusBarSnapshot,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            active_left_panel: Some(ToolPanel::Worktrees),
            active_right_panel: Some(ToolPanel::Agents),
            git_log_placement: GitLogPlacement::MainCenter,
            docks: DockBounds::default(),
            row_height_px: ROW_HEIGHT_DEFAULT_PX,
            status: StatusBarSnapshot::default(),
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

    pub fn toggle_left_panel(&mut self, panel: ToolPanel) {
        if self.active_left_panel == Some(panel) {
            self.active_left_panel = None;
        } else {
            self.active_left_panel = Some(panel);
        }
    }

    pub fn set_left_dock_width(&mut self, width_px: u32) {
        self.docks.left_width_px = width_px;
        self.docks.clamp();
    }

    pub fn set_compact_density(&mut self, compact: bool) {
        self.row_height_px = if compact {
            ROW_HEIGHT_COMPACT_PX
        } else {
            ROW_HEIGHT_DEFAULT_PX
        };
    }

    pub fn left_stripe_panels() -> &'static [ToolPanel] {
        &[ToolPanel::Commit, ToolPanel::Worktrees, ToolPanel::Branches]
    }

    pub fn right_stripe_panels() -> &'static [ToolPanel] {
        &[ToolPanel::Agents]
    }

    pub fn bottom_stripe_panels() -> &'static [ToolPanel] {
        &[ToolPanel::GitLog, ToolPanel::Console]
    }

    pub fn main_toolbar_actions() -> &'static [MainToolbarAction] {
        &[
            MainToolbarAction::WorktreeSwitcher,
            MainToolbarAction::BranchPicker,
            MainToolbarAction::Fetch,
            MainToolbarAction::Pull,
            MainToolbarAction::Push,
            MainToolbarAction::SearchEverywhere,
            MainToolbarAction::ToggleGitLogPlacement,
            MainToolbarAction::Settings,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_panels_and_git_log_placement() {
        let mut shell = ShellState::default();
        assert_eq!(shell.git_log_placement, GitLogPlacement::MainCenter);
        shell.toggle_git_log_placement();
        assert_eq!(shell.git_log_placement, GitLogPlacement::BottomDock);

        shell.toggle_left_panel(ToolPanel::Worktrees);
        assert_eq!(shell.active_left_panel, None);
        shell.toggle_left_panel(ToolPanel::Commit);
        assert_eq!(shell.active_left_panel, Some(ToolPanel::Commit));
    }

    #[test]
    fn clamps_dock_widths_and_density() {
        let mut shell = ShellState::default();
        shell.set_left_dock_width(9999);
        assert_eq!(shell.docks.left_width_px, 560);
        shell.set_left_dock_width(20);
        assert_eq!(shell.docks.left_width_px, 180);

        shell.set_compact_density(true);
        assert_eq!(shell.row_height_px, ROW_HEIGHT_COMPACT_PX);
        shell.set_compact_density(false);
        assert_eq!(shell.row_height_px, ROW_HEIGHT_DEFAULT_PX);
    }
}
