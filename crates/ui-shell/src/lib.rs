// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod keymap;

#[cfg(feature = "gui")]
pub mod components;

use std::ops::Range;

/// IntelliJ Islands geometry tokens (in logical pixels), aligned with `INT_UI_DESIGN.md` §4.
pub const TOOLBAR_HEIGHT_PX: u32 = 40;
pub const STRIPE_WIDTH_PX: u32 = 40;
pub const PANEL_HEADER_HEIGHT_PX: u32 = 40;
pub const PANEL_TOOLBAR_HEIGHT_PX: u32 = 34;
pub const BOTTOM_STRIPE_HEIGHT_PX: u32 = 28;
pub const STATUS_BAR_HEIGHT_PX: u32 = 28;
pub const ROW_HEIGHT_COMPACT_PX: u32 = 22;
pub const ROW_HEIGHT_DEFAULT_PX: u32 = 24;
pub const BUTTON_HEIGHT_PX: u32 = 28;
pub const BUTTON_HEIGHT_COMPACT_PX: u32 = 24;
pub const INPUT_HEIGHT_PX: u32 = 28;
pub const PANEL_PADDING_X_PX: u32 = 8;
pub const PANEL_PADDING_Y_PX: u32 = 4;
pub const TOOLBAR_ICON_GAP_PX: u32 = 4;
pub const CONTROL_GAP_PX: u32 = 6;
pub const CONTROL_PADDING_X_COMPACT_PX: u32 = 8;
pub const CONTROL_PADDING_X_PX: u32 = 10;
pub const BUTTON_PADDING_X_PX: u32 = 12;
pub const BUTTON_MIN_WIDTH_PX: u32 = 72;
pub const BUTTON_MIN_WIDTH_COMPACT_PX: u32 = 60;
pub const DIALOG_PADDING_X_PX: u32 = 20;
pub const DIALOG_PADDING_Y_PX: u32 = 20;
pub const DIALOG_TITLEBAR_HEIGHT_PX: u32 = 40;
pub const DIALOG_FOOTER_HEIGHT_PX: u32 = 56;
pub const ALERT_WIDTH_DEFAULT_PX: u32 = 370;
pub const ALERT_WIDTH_WIDE_PX: u32 = 440;
pub const FORM_ROW_GAP_PX: u32 = 12;
pub const FORM_GROUP_GAP_PX: u32 = 20;
pub const FORM_ITEM_GAP_PX: u32 = 8;
pub const FORM_INLINE_GAP_PX: u32 = 16;
pub const FORM_INDENT_PX: u32 = 20;
pub const FORM_COLUMN_GAP_PX: u32 = 60;
pub const CONTROL_PADDING_Y_PX: u32 = 6;
pub const CHECKBOX_PADDING_Y_PX: u32 = 8;
pub const CONTROL_HINT_GAP_PX: u32 = 2;
pub const BUTTON_GROUP_GAP_PX: u32 = 12;
pub const CHECKBOX_SIZE_PX: u32 = 16;
pub const CHECKBOX_RADIUS_PX: u32 = 3;
pub const CONTROL_RADIUS_PX: u32 = 4;
pub const OVERLAY_RADIUS_PX: u32 = 8;
pub const ISLAND_RADIUS_PX: u32 = 10;
pub const ISLAND_GAP_SIDE_PX: f32 = 2.0;
pub const ISLAND_INACTIVE_ALPHA: f32 = 0.44;
pub const ICON_SIZE_PX: u32 = 16;

/// Standard Int UI 4px-grid spacing and radius tokens (logical pixels).
pub const SPACE_2XS_PX: f32 = 2.0;
pub const SPACE_XS_PX: f32 = 4.0;
pub const SPACE_SM_PX: f32 = 6.0;
pub const SPACE_MD_PX: f32 = 8.0;
pub const SPACE_LG_PX: f32 = 12.0;
pub const SPACE_XL_PX: f32 = 16.0;
pub const SPACE_2XL_PX: f32 = 20.0;
pub const RADIUS_XS_PX: f32 = 2.0;
pub const RADIUS_SM_PX: f32 = 4.0;
pub const RADIUS_MD_PX: f32 = 6.0;
pub const RADIUS_LG_PX: f32 = 8.0;
pub const RADIUS_ISLAND_PX: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolPanel {
    Project,
    Commit,
    Worktrees,
    Agents,
    Branches,
    GitLog,
    Console,
    Reflog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanel {
    Diff,
    AgentLogs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomPanel {
    GitLog,
    Console,
    Reflog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceMode {
    Workbench,
    ThreeWayMerge,
}

/// Tracks which pane currently owns logical focus so lists render `Selected-Active`
/// (`#2E436E`/`#D4E2FF`) vs `Selected-Inactive` (`#43454A`/`#DFE1E5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePane {
    Toolbar,
    LeftDock(ToolPanel),
    CommitLog,
    DiffOrMerge,
    RightDock(RightPanel),
    BottomDock(BottomPanel),
    Overlay,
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
            left_width_px: 292,
            right_width_px: 480,
            bottom_height_px: 260,
        }
    }
}

impl DockBounds {
    pub fn clamp(&mut self) {
        self.left_width_px = self.left_width_px.clamp(180, 560);
        self.right_width_px = self.right_width_px.clamp(220, 820);
        self.bottom_height_px = self.bottom_height_px.clamp(150, 640);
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

/// IntelliJ-style Speed Search filter state for focused list/tree panes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpeedSearchState {
    pub active: bool,
    pub pane: Option<ActivePane>,
    pub query: String,
}

impl SpeedSearchState {
    /// Handle a printable character typed while `pane` is active.
    /// Returns `false` if a text input currently has focus so typing is never hijacked.
    pub fn handle_printable_char(
        &mut self,
        ch: char,
        pane: ActivePane,
        text_input_focused: bool,
    ) -> bool {
        if text_input_focused || ch.is_control() {
            return false;
        }
        if !matches!(
            pane,
            ActivePane::CommitLog
                | ActivePane::LeftDock(
                    ToolPanel::Worktrees
                        | ToolPanel::Branches
                        | ToolPanel::Commit
                        | ToolPanel::Agents
                )
                | ActivePane::BottomDock(BottomPanel::GitLog | BottomPanel::Reflog)
        ) {
            return false;
        }
        if !self.active || self.pane != Some(pane) {
            self.active = true;
            self.pane = Some(pane);
            self.query.clear();
        }
        self.query.push(ch);
        true
    }

    pub fn pop_char(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.query.pop();
        if self.query.is_empty() {
            self.clear();
        }
        true
    }

    pub fn clear(&mut self) {
        self.active = false;
        self.pane = None;
        self.query.clear();
    }

    pub fn is_active_for(&self, pane: ActivePane) -> bool {
        self.active && self.pane == Some(pane) && !self.query.is_empty()
    }

    pub fn matches(&self, candidate: &str) -> bool {
        if !self.active || self.query.is_empty() {
            return true;
        }
        keymap::speed_search_matches(&self.query, candidate)
    }

    /// Return byte ranges in `candidate` matched by `self.query` (preferring contiguous case-insensitive
    /// substring match, falling back to ordered subsequence char ranges).
    pub fn match_ranges(&self, candidate: &str) -> Vec<Range<usize>> {
        let q = self.query.trim();
        if !self.active || q.is_empty() {
            return Vec::new();
        }
        let lower_cand = candidate.to_lowercase();
        let lower_q = q.to_lowercase();
        if lower_cand.len() == candidate.len()
            && let Some(pos) = lower_cand.find(&lower_q)
        {
            return std::iter::once(pos..(pos + lower_q.len())).collect();
        }
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut q_chars = lower_q.chars().peekable();
        for (byte_idx, ch) in candidate.char_indices() {
            let Some(&target) = q_chars.peek() else {
                break;
            };
            if ch.to_lowercase().next() == Some(target) {
                let end = byte_idx + ch.len_utf8();
                if let Some(last) = ranges.last_mut()
                    && last.end == byte_idx
                {
                    last.end = end;
                } else {
                    ranges.push(byte_idx..end);
                }
                q_chars.next();
            }
        }
        if q_chars.peek().is_none() {
            ranges
        } else {
            Vec::new()
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShellState {
    pub active_left_panel: Option<ToolPanel>,
    pub active_right_panel: Option<RightPanel>,
    pub active_bottom_panel: Option<BottomPanel>,
    pub git_log_placement: GitLogPlacement,
    pub workspace_mode: WorkspaceMode,
    pub active_pane: ActivePane,
    pub docks: DockBounds,
    pub row_height_px: u32,
    pub status: StatusBarSnapshot,
    pub speed_search: SpeedSearchState,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            active_left_panel: Some(ToolPanel::Worktrees),
            active_right_panel: Some(RightPanel::Diff),
            active_bottom_panel: None,
            git_log_placement: GitLogPlacement::MainCenter,
            workspace_mode: WorkspaceMode::Workbench,
            active_pane: ActivePane::CommitLog,
            docks: DockBounds::default(),
            row_height_px: ROW_HEIGHT_DEFAULT_PX,
            status: StatusBarSnapshot::default(),
            speed_search: SpeedSearchState::default(),
        }
    }
}

impl ShellState {
    pub fn set_active_pane(&mut self, pane: ActivePane) {
        if self.active_pane != pane && self.speed_search.pane != Some(pane) {
            self.speed_search.clear();
        }
        self.active_pane = pane;
    }

    pub fn set_git_log_placement(&mut self, placement: GitLogPlacement) {
        self.git_log_placement = placement;
        match placement {
            GitLogPlacement::BottomDock => {
                self.active_bottom_panel = Some(BottomPanel::GitLog);
                if self.active_right_panel == Some(RightPanel::Diff) {
                    self.active_right_panel = None;
                }
            }
            GitLogPlacement::MainCenter => {
                if self.active_bottom_panel == Some(BottomPanel::GitLog) {
                    self.active_bottom_panel = None;
                }
                if self.active_right_panel.is_none() {
                    self.active_right_panel = Some(RightPanel::Diff);
                }
            }
        }
    }

    pub fn toggle_git_log_placement(&mut self) {
        let next = match self.git_log_placement {
            GitLogPlacement::MainCenter => GitLogPlacement::BottomDock,
            GitLogPlacement::BottomDock => GitLogPlacement::MainCenter,
        };
        self.set_git_log_placement(next);
    }

    pub fn toggle_left_panel(&mut self, panel: ToolPanel) {
        if self.active_left_panel == Some(panel) {
            self.active_left_panel = None;
        } else {
            self.active_left_panel = Some(panel);
            self.set_active_pane(ActivePane::LeftDock(panel));
        }
    }

    pub fn toggle_right_panel(&mut self, panel: RightPanel) {
        if panel == RightPanel::Diff && self.git_log_placement == GitLogPlacement::BottomDock {
            self.set_active_pane(ActivePane::DiffOrMerge);
            return;
        }
        if self.active_right_panel == Some(panel) {
            self.active_right_panel = None;
        } else {
            self.active_right_panel = Some(panel);
            self.set_active_pane(ActivePane::RightDock(panel));
        }
    }

    pub fn toggle_bottom_panel(&mut self, panel: BottomPanel) {
        if self.active_bottom_panel == Some(panel) {
            self.active_bottom_panel = None;
            if panel == BottomPanel::GitLog && self.git_log_placement == GitLogPlacement::BottomDock
            {
                self.set_git_log_placement(GitLogPlacement::MainCenter);
            }
        } else {
            self.active_bottom_panel = Some(panel);
            if panel == BottomPanel::GitLog {
                self.set_git_log_placement(GitLogPlacement::BottomDock);
            }
            self.set_active_pane(ActivePane::BottomDock(panel));
        }
    }

    pub fn set_left_dock_width(&mut self, width_px: u32) {
        self.docks.left_width_px = width_px;
        self.docks.clamp();
    }

    pub fn set_right_dock_width(&mut self, width_px: u32) {
        self.docks.right_width_px = width_px;
        self.docks.clamp();
    }

    pub fn set_bottom_dock_height(&mut self, height_px: u32) {
        self.docks.bottom_height_px = height_px;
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
        &[
            ToolPanel::Commit,
            ToolPanel::Worktrees,
            ToolPanel::Agents,
            ToolPanel::Branches,
        ]
    }

    pub fn right_stripe_panels(&self) -> Vec<RightPanel> {
        match self.git_log_placement {
            GitLogPlacement::MainCenter => vec![RightPanel::Diff],
            GitLogPlacement::BottomDock => Vec::new(),
        }
    }

    pub fn bottom_stripe_panels() -> &'static [BottomPanel] {
        &[
            BottomPanel::GitLog,
            BottomPanel::Console,
            BottomPanel::Reflog,
        ]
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

    #[test]
    fn tracks_active_pane_tri_stripe_and_bottom_dock_deduplication() {
        assert_eq!(TOOLBAR_HEIGHT_PX, 40);
        assert_eq!(STRIPE_WIDTH_PX, 40);
        assert_eq!(PANEL_HEADER_HEIGHT_PX, 40);
        assert_eq!(STATUS_BAR_HEIGHT_PX, 28);
        assert_eq!(BUTTON_HEIGHT_PX, 28);
        assert_eq!(CHECKBOX_SIZE_PX, 16);

        let mut shell = ShellState::default();
        assert_eq!(shell.active_right_panel, Some(RightPanel::Diff));
        assert_eq!(shell.active_bottom_panel, None);
        assert_eq!(shell.workspace_mode, WorkspaceMode::Workbench);

        // Switching to BottomDock promotes Diff to MainCenter and auto-hides RightPanel::Diff.
        shell.toggle_git_log_placement();
        assert_eq!(shell.git_log_placement, GitLogPlacement::BottomDock);
        assert_eq!(shell.active_bottom_panel, Some(BottomPanel::GitLog));
        assert_eq!(shell.active_right_panel, None);

        shell.set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
        assert_eq!(shell.active_pane, ActivePane::LeftDock(ToolPanel::Commit));
    }

    #[test]
    fn speed_search_highlights_ranges_and_respects_focus() {
        let mut ss = SpeedSearchState::default();
        assert!(!ss.handle_printable_char('f', ActivePane::CommitLog, true));
        assert!(!ss.active);

        assert!(ss.handle_printable_char('f', ActivePane::CommitLog, false));
        assert!(ss.handle_printable_char('t', ActivePane::CommitLog, false));
        assert!(ss.active);
        assert!(ss.matches("feat/ui"));
        let ranges = ss.match_ranges("feat/ui");
        assert!(!ranges.is_empty());
        ss.clear();
        assert!(!ss.active);
    }

    #[cfg(feature = "gui")]
    #[test]
    fn int_ui_component_helpers_cover_check_state_selection_and_cjk_highlights() {
        use crate::components::checkbox::CheckState;
        use crate::components::list_row::{selection_background, split_highlight_segments};
        use crate::components::palette::IntUiPalette;
        use graft_theme_intui::IntUiMode;

        assert_eq!(CheckState::from_staged_counts(0, 3), CheckState::Unchecked);
        assert_eq!(CheckState::from_staged_counts(3, 3), CheckState::Checked);
        assert_eq!(
            CheckState::from_staged_counts(1, 3),
            CheckState::Indeterminate
        );
        assert_eq!(CheckState::from_staged_counts(0, 0), CheckState::Unchecked);

        let dark = IntUiPalette::from_mode(IntUiMode::Dark);
        assert_eq!(selection_background(true, true, &dark), Some(0x2E436E));
        assert_eq!(selection_background(true, false, &dark), Some(0x43454A));
        assert_eq!(selection_background(false, true, &dark), None);

        let light = IntUiPalette::from_mode(IntUiMode::Light);
        assert_eq!(selection_background(true, true, &light), Some(0xD4E2FF));
        assert_eq!(selection_background(true, false, &light), Some(0xDFE1E5));

        let segs = split_highlight_segments("crates/ui-shell", std::slice::from_ref(&(7..9)));
        assert_eq!(
            segs,
            vec![
                ("crates/".to_string(), false),
                ("ui".to_string(), true),
                ("-shell".to_string(), false),
            ]
        );
        let cjk = split_highlight_segments("提交并推送", std::slice::from_ref(&(9..15)));
        assert_eq!(
            cjk,
            vec![("提交并".to_string(), false), ("推送".to_string(), true)]
        );
    }
}
