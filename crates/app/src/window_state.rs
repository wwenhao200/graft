// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Cohesive sub-state structs and pure UI state types extracted from `GraftWindow`
//! to keep feature state grouped and preserve unidirectional `workbench -> window_state`
//! dependencies.

use crate::config::AppSettings;
use gpui_kit::component::input::{EditorState, InputState, TextareaState};
use gpui_kit::{
    AnyWindowHandle, Entity, Pixels, Point, ScrollHandle, Subscription, UniformListScrollHandle,
};
use graft_agent_manager::presets::DetectedAgentPreset;
use graft_agent_manager::runner::AgentProcessHandle;
use graft_agent_manager::runtime::AgentRuntime;
use graft_diff_engine::merge::MergeSession;
use graft_diff_engine::{DiffHunk, DiffOptions};
use graft_git_core::ops::{self, ReflogEntry};
use graft_git_core::pool::{ChangeKind, CommitDetails};
use graft_git_core::worktree::WorktreeRemovalGuard;
use notify::RecommendedWatcher;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SearchEverywhereScope {
    #[default]
    All,
    Actions,
    Branches,
    Worktrees,
    Agents,
}

impl SearchEverywhereScope {
    pub const ALL_TABS: [Self; 5] = [
        Self::All,
        Self::Actions,
        Self::Branches,
        Self::Worktrees,
        Self::Agents,
    ];

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Actions,
            Self::Actions => Self::Branches,
            Self::Branches => Self::Worktrees,
            Self::Worktrees => Self::Agents,
            Self::Agents => Self::All,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::All => Self::Agents,
            Self::Actions => Self::All,
            Self::Branches => Self::Actions,
            Self::Worktrees => Self::Branches,
            Self::Agents => Self::Worktrees,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DiagnosticsTab {
    #[default]
    Performance,
    SlowOps,
    Crashes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsCategory {
    #[default]
    Appearance,
    Notifications,
    Editor,
    Git,
    Worktrees,
    Diagnostics,
    Keymap,
    Updates,
}

impl SettingsCategory {
    pub const ALL: [Self; 8] = [
        Self::Appearance,
        Self::Notifications,
        Self::Editor,
        Self::Git,
        Self::Worktrees,
        Self::Diagnostics,
        Self::Keymap,
        Self::Updates,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsDropdown {
    Theme,
    Language,
    UiZoom,
    UiFontFamily,
    UiFontSize,
    EditorFontFamily,
    EditorFontSize,
    Density,
    OpenProjectIn,
    GitLogPlacement,
}

/// Cached per-line compact syntax tokens for the 3-Way Merge Left/Right panes
/// (computed once when opening a conflict and dropped immediately when closed).
#[derive(Debug, Clone, Default)]
pub(crate) struct MergeSyntaxCache {
    pub left_lines: graft_syntax::HighlightedLines,
    pub right_lines: graft_syntax::HighlightedLines,
}

/// Active interactive IntelliJ-style Git Blame hover popover (selectable & copyable).
#[derive(Debug, Clone)]
pub(crate) struct ActiveBlamePopover {
    pub left_px: f32,
    pub anchor_y: f32,
    pub row_height_px: f32,
    pub oid: String,
    pub author: String,
    pub author_email: String,
    pub date_str: String,
    pub path: String,
    pub summary: String,
}

/// 3-way merge session and inline editor state (editor allocated lazily on first merge
/// and dropped immediately when the merge session ends or the repository resets).
#[derive(Default)]
pub(crate) struct MergeState {
    pub(crate) active: Option<(String, MergeSession)>,
    pub(crate) active_chunk_id: Option<usize>,
    pub(crate) syntax_cache: Option<MergeSyntaxCache>,
    pub(crate) editor: Option<Entity<EditorState>>,
    pub(crate) editor_sub: Option<Subscription>,
    pub(crate) editor_syncing: bool,
}

impl MergeState {
    pub(crate) fn release_editor(&mut self) {
        self.editor_sub = None;
        self.editor = None;
        self.editor_syncing = false;
    }
}

/// Center file viewer click-to-edit state (editor allocated lazily on first text view/edit
/// and released when no file tabs remain or the repository resets).
#[derive(Default)]
pub(crate) struct FileEditorState {
    pub(crate) editor: Option<Entity<EditorState>>,
    pub(crate) editor_sub: Option<Subscription>,
    pub(crate) syncing: bool,
    pub(crate) path: Option<String>,
    pub(crate) loaded_path: Option<String>,
    pub(crate) dirty: bool,
    pub(crate) crlf: bool,
}

impl FileEditorState {
    pub(crate) fn release_editor(&mut self) {
        self.editor_sub = None;
        self.editor = None;
        self.syncing = false;
        self.path = None;
        self.loaded_path = None;
        self.dirty = false;
        self.crlf = false;
    }
}

/// Side-by-Side Diff right-pane inline editor state (editor allocated lazily on first edit
/// and dropped immediately on exit or repository reset).
#[derive(Default)]
pub(crate) struct DiffRightEditorState {
    pub(crate) editor: Option<Entity<EditorState>>,
    pub(crate) editor_sub: Option<Subscription>,
    pub(crate) syncing: bool,
    pub(crate) path: Option<String>,
    pub(crate) dirty: bool,
    pub(crate) crlf: bool,
}

impl DiffRightEditorState {
    pub(crate) fn release_editor(&mut self) {
        self.editor_sub = None;
        self.editor = None;
        self.syncing = false;
        self.path = None;
        self.dirty = false;
        self.crlf = false;
    }
}

/// File viewer Find / Replace / Go-to-Line overlay state.
pub(crate) struct FileViewerFindState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) match_idx: usize,
    pub(crate) case_sensitive: bool,
    pub(crate) regex: bool,
    pub(crate) replace_open: bool,
    pub(crate) replace_query: String,
    pub(crate) goto_open: bool,
    pub(crate) find_input: Entity<InputState>,
    pub(crate) replace_input: Entity<InputState>,
    pub(crate) goto_input: Entity<InputState>,
}

impl FileViewerFindState {
    pub(crate) fn new(
        find_input: Entity<InputState>,
        replace_input: Entity<InputState>,
        goto_input: Entity<InputState>,
    ) -> Self {
        Self {
            open: false,
            query: String::new(),
            match_idx: 0,
            case_sensitive: false,
            regex: false,
            replace_open: false,
            replace_query: String::new(),
            goto_open: false,
            find_input,
            replace_input,
            goto_input,
        }
    }
}

/// Search Everywhere / Command Palette overlay state.
pub(crate) struct PaletteOverlayState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) scope: SearchEverywhereScope,
    pub(crate) include_remotes: bool,
    pub(crate) input: Entity<InputState>,
}

impl PaletteOverlayState {
    pub(crate) fn new(input: Entity<InputState>) -> Self {
        Self {
            open: false,
            query: String::new(),
            selected_idx: 0,
            scope: SearchEverywhereScope::All,
            include_remotes: false,
            input,
        }
    }
}

/// Branch quick-picker popover state.
pub(crate) struct BranchPickerState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) input: Entity<InputState>,
}

impl BranchPickerState {
    pub(crate) fn new(input: Entity<InputState>) -> Self {
        Self {
            open: false,
            query: String::new(),
            selected_idx: 0,
            input,
        }
    }
}

/// Project switcher popover state and cached filesystem probe metadata.
#[derive(Default)]
pub(crate) struct ProjectPickerState {
    pub(crate) open: bool,
    pub(crate) selected_idx: usize,
    pub(crate) recent_repo_meta: HashMap<String, ops::ProjectProbeInfo>,
}

/// Settings dialog state and draft copy.
pub(crate) struct SettingsOverlayState {
    pub(crate) open: bool,
    pub(crate) category: SettingsCategory,
    pub(crate) draft: Option<AppSettings>,
    pub(crate) search_query: String,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) open_dropdown: Option<SettingsDropdown>,
}

impl SettingsOverlayState {
    pub(crate) fn new(search_input: Entity<InputState>) -> Self {
        Self {
            open: false,
            category: SettingsCategory::Appearance,
            draft: None,
            search_query: String::new(),
            search_input,
            open_dropdown: None,
        }
    }
}

/// Project file tree cache, expansion state, and git tint maps.
pub(crate) struct ProjectTreeState {
    pub(crate) root_expanded: bool,
    pub(crate) expanded_dirs: HashSet<String>,
    pub(crate) dir_cache: HashMap<String, Vec<crate::views::project_files::ProjectFsEntry>>,
    pub(crate) loading_dirs: HashSet<String>,
    pub(crate) flat_rows: Vec<crate::views::project_files::FlattenedProjectRow>,
    pub(crate) git_tint_files: HashMap<String, ChangeKind>,
    pub(crate) git_tint_dirs: HashMap<String, ChangeKind>,
    pub(crate) scroll_handle: UniformListScrollHandle,
    pub(crate) selected_path: Option<String>,
}

impl Default for ProjectTreeState {
    fn default() -> Self {
        Self {
            root_expanded: true,
            expanded_dirs: HashSet::new(),
            dir_cache: HashMap::new(),
            loading_dirs: HashSet::new(),
            flat_rows: Vec::new(),
            git_tint_files: HashMap::new(),
            git_tint_dirs: HashMap::new(),
            scroll_handle: UniformListScrollHandle::new(),
            selected_path: None,
        }
    }
}

/// Branches sidebar tree, filtering, favorites, and submodule state.
pub(crate) struct BranchesTreeState {
    pub(crate) popup_collapsed: HashSet<&'static str>,
    pub(crate) local_expanded: bool,
    pub(crate) remote_expanded: bool,
    pub(crate) tags_expanded: bool,
    pub(crate) group_by_directory: bool,
    pub(crate) only_favorites: bool,
    pub(crate) selected_branch: Option<String>,
    pub(crate) head_selected: bool,
    pub(crate) search_query: String,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) favorites: HashSet<String>,
    pub(crate) submodules: Vec<ops::SubmoduleInfo>,
    pub(crate) submodules_expanded: bool,
    pub(crate) collapsed_dirs: HashSet<String>,
}

impl BranchesTreeState {
    pub(crate) fn new(search_input: Entity<InputState>) -> Self {
        Self {
            popup_collapsed: HashSet::from(["remote", "tags"]),
            local_expanded: true,
            remote_expanded: true,
            tags_expanded: true,
            group_by_directory: true,
            only_favorites: false,
            selected_branch: None,
            head_selected: false,
            search_query: String::new(),
            search_input,
            favorites: HashSet::new(),
            submodules: Vec::new(),
            submodules_expanded: true,
            collapsed_dirs: HashSet::new(),
        }
    }
}

/// Terminal launcher menu state.
#[derive(Default)]
pub(crate) struct TerminalLauncherState {
    pub(crate) open: bool,
    pub(crate) pos: (f32, f32),
    pub(crate) selected_idx: usize,
}

/// Diagnostics modal state.
pub(crate) struct DiagnosticsState {
    pub(crate) open: bool,
    pub(crate) tab: DiagnosticsTab,
    pub(crate) snapshot: Option<graft_observability::DiagnosticsSnapshot>,
}

impl Default for DiagnosticsState {
    fn default() -> Self {
        Self {
            open: false,
            tab: DiagnosticsTab::Performance,
            snapshot: None,
        }
    }
}

/// Debounced Git Blame hover popover state in the Diff viewer.
#[derive(Default)]
pub(crate) struct BlameHoverState {
    pub(crate) popover: Option<ActiveBlamePopover>,
    pub(crate) hover_gen: u64,
    pub(crate) dismiss_gen: u64,
    pub(crate) popover_hovered: bool,
    pub(crate) hover_pending: Option<ActiveBlamePopover>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogColumn {
    Author,
    Date,
    Hash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum CommitDateFilter {
    #[default]
    All,
    Last24Hours,
    Last7Days,
    Last30Days,
    LastYear,
}

impl CommitDateFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Last24Hours,
        Self::Last7Days,
        Self::Last30Days,
        Self::LastYear,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::All => "commit_log.filter_date_all",
            Self::Last24Hours => "commit_log.filter_date_24h",
            Self::Last7Days => "commit_log.filter_date_7d",
            Self::Last30Days => "commit_log.filter_date_30d",
            Self::LastYear => "commit_log.filter_date_year",
        }
    }

    pub fn cutoff_timestamp(self, now_ts: i64) -> Option<i64> {
        let secs = match self {
            Self::All => return None,
            Self::Last24Hours => 86_400,
            Self::Last7Days => 86_400 * 7,
            Self::Last30Days => 86_400 * 30,
            Self::LastYear => 86_400 * 365,
        };
        Some(now_ts.saturating_sub(secs))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangesGroupKind {
    Changes,
    Unversioned,
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangesSelection {
    Group(ChangesGroupKind),
    Dir {
        group: ChangesGroupKind,
        key: String,
    },
    File(String),
}

/// Commit log filters, column toggles, popovers, search history, and column drag state.
pub(crate) struct CommitLogFilterState {
    pub(crate) current_branch_only: bool,
    pub(crate) branch_filter: Option<String>,
    pub(crate) branch_filter_tip: Option<String>,
    pub(crate) query: String,
    pub(crate) regex: bool,
    pub(crate) case_sensitive: bool,
    pub(crate) author_filter: Option<String>,
    pub(crate) date_filter: CommitDateFilter,
    pub(crate) path_filter: Option<String>,
    pub(crate) path_filter_oids: Option<HashSet<String>>,
    pub(crate) multi_branch_filter: Vec<String>,
    pub(crate) input: Entity<InputState>,
    pub(crate) branch_menu_open: bool,
    pub(crate) branch_submenu: Option<String>,
    pub(crate) author_menu_open: bool,
    pub(crate) date_menu_open: bool,
    pub(crate) presentation_menu_open: bool,
    pub(crate) compact_refs: bool,
    pub(crate) show_author_col: bool,
    pub(crate) show_date_col: bool,
    pub(crate) show_hash_col: bool,
    pub(crate) overflow_open: bool,
    pub(crate) search_history_open: bool,
    pub(crate) search_history: Vec<String>,
    pub(crate) ref_overflow_oid: Option<String>,
    pub(crate) ref_overflow_pos: Option<Point<Pixels>>,
    pub(crate) col_drag: Option<(LogColumn, f32, u32)>,
}

impl CommitLogFilterState {
    pub(crate) fn new(input: Entity<InputState>, search_history: Vec<String>) -> Self {
        Self {
            current_branch_only: false,
            branch_filter: None,
            branch_filter_tip: None,
            query: String::new(),
            regex: false,
            case_sensitive: false,
            author_filter: None,
            date_filter: CommitDateFilter::All,
            path_filter: None,
            path_filter_oids: None,
            multi_branch_filter: Vec::new(),
            input,
            branch_menu_open: false,
            branch_submenu: None,
            author_menu_open: false,
            date_menu_open: false,
            presentation_menu_open: false,
            compact_refs: false,
            show_author_col: true,
            show_date_col: true,
            show_hash_col: true,
            overflow_open: false,
            search_history_open: false,
            search_history,
            ref_overflow_oid: None,
            ref_overflow_pos: None,
            col_drag: None,
        }
    }
}

/// Commit details pane layout, view options, and changed-file tree grouping state.
pub(crate) struct CommitDetailsUiState {
    pub(crate) height_px: f32,
    /// `(start_y, effective_start_height_px, ui_scale, max_height_px)`
    pub(crate) drag: Option<(f32, f32, f32, f32)>,
    /// Measured height of the right Commit Details pane in window pixels from the latest layout pass.
    pub(crate) measured_pane_height_px: std::rc::Rc<std::cell::Cell<f32>>,
    pub(crate) show_description: bool,
    pub(crate) show_diff_preview: bool,
    pub(crate) view_menu_open: bool,
    pub(crate) files_group_by_dir: bool,
    pub(crate) files_group_by_module: bool,
    pub(crate) collapsed_file_dirs: HashSet<String>,
    pub(crate) trailers_expanded: bool,
}

impl Default for CommitDetailsUiState {
    fn default() -> Self {
        Self {
            height_px: 200.0,
            drag: None,
            measured_pane_height_px: std::rc::Rc::new(std::cell::Cell::new(0.0)),
            show_description: true,
            show_diff_preview: false,
            view_menu_open: false,
            files_group_by_dir: true,
            files_group_by_module: false,
            collapsed_file_dirs: HashSet::new(),
            trailers_expanded: false,
        }
    }
}

/// Changes sidebar tree expansion, selection, checked paths, and flat-row cache state.
pub(crate) struct ChangesTreeState {
    pub(crate) changes_group_expanded: bool,
    pub(crate) unversioned_group_expanded: bool,
    pub(crate) ignored_group_expanded: bool,
    pub(crate) selected_node: Option<ChangesSelection>,
    pub(crate) checked_paths: HashSet<String>,
    pub(crate) known_status_paths: HashSet<String>,
    pub(crate) collapsed_dirs: HashSet<String>,
    pub(crate) status_rev: u64,
    pub(crate) collapsed_dirs_rev: u64,
    pub(crate) cache_key: Option<crate::views::changes::ChangesCacheKey>,
    pub(crate) flat_cache: Arc<crate::views::changes::ChangesFlatCache>,
    pub(crate) scroll_handle: UniformListScrollHandle,
    pub(crate) view_options_open: bool,
}

impl Default for ChangesTreeState {
    fn default() -> Self {
        Self {
            changes_group_expanded: true,
            unversioned_group_expanded: true,
            ignored_group_expanded: false,
            selected_node: None,
            checked_paths: HashSet::new(),
            known_status_paths: HashSet::new(),
            collapsed_dirs: HashSet::new(),
            status_rev: 0,
            collapsed_dirs_rev: 0,
            cache_key: None,
            flat_cache: Arc::new(crate::views::changes::ChangesFlatCache::default()),
            scroll_handle: UniformListScrollHandle::new(),
            view_options_open: false,
        }
    }
}

/// Commit composer panel tabs, menus, inputs, options, template, and hook output state.
pub(crate) struct CommitComposerState {
    pub(crate) panel_tab: u8,
    pub(crate) more_menu_open: bool,
    pub(crate) amend_target_open: bool,
    pub(crate) msg_actions_open: bool,
    pub(crate) options_open: bool,
    pub(crate) history_open: bool,
    pub(crate) split_menu_open: bool,
    pub(crate) input: Entity<TextareaState>,
    pub(crate) author_input: Entity<InputState>,
    pub(crate) pending_input_clear: bool,
    pub(crate) pending_input_replace: Option<String>,
    pub(crate) pending_author_clear: bool,
    pub(crate) drag_start: Option<(f32, u32, f32)>,
    pub(crate) amend_commit: bool,
    pub(crate) signoff: bool,
    pub(crate) no_verify: bool,
    pub(crate) template_text: Option<String>,
    pub(crate) template_applied_once: bool,
    pub(crate) pending_input_restore: Option<String>,
    pub(crate) hook_output: Option<String>,
    pub(crate) hook_failed: bool,
    pub(crate) hook_output_expanded: bool,
}

impl CommitComposerState {
    pub(crate) fn new(input: Entity<TextareaState>, author_input: Entity<InputState>) -> Self {
        Self {
            panel_tab: 0,
            more_menu_open: false,
            amend_target_open: false,
            msg_actions_open: false,
            options_open: false,
            history_open: false,
            split_menu_open: false,
            input,
            author_input,
            pending_input_clear: false,
            pending_input_replace: None,
            pending_author_clear: false,
            drag_start: None,
            amend_commit: false,
            signoff: false,
            no_verify: false,
            template_text: None,
            template_applied_once: false,
            pending_input_restore: None,
            hook_output: None,
            hook_failed: false,
            hook_output_expanded: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffViewMode {
    Unified,
    SideBySide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DiffHighlightMode {
    #[default]
    Words,
    Lines,
    None,
}

#[allow(dead_code)]
impl DiffHighlightMode {
    pub const ALL: [Self; 3] = [Self::Words, Self::Lines, Self::None];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Words => "diff.highlight_words",
            Self::Lines => "diff.highlight_lines",
            Self::None => "diff.highlight_none",
        }
    }
}

/// Character-level text selection in the Diff viewer (supports sub-line & multi-line drag selection).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiffTextSelection {
    pub is_right: bool,
    pub anchor_row: usize,
    pub anchor_col: usize,
    pub head_row: usize,
    pub head_col: usize,
}

impl DiffTextSelection {
    pub fn ordered(self) -> ((usize, usize), (usize, usize)) {
        if (self.anchor_row, self.anchor_col) <= (self.head_row, self.head_col) {
            (
                (self.anchor_row, self.anchor_col),
                (self.head_row, self.head_col),
            )
        } else {
            (
                (self.head_row, self.head_col),
                (self.anchor_row, self.anchor_col),
            )
        }
    }

    pub fn is_empty(self) -> bool {
        self.anchor_row == self.head_row && self.anchor_col == self.head_col
    }

    /// Return the selected UTF-8 byte range within `row_idx` (for a line of length `line_len`), if any.
    pub fn row_byte_range(
        self,
        is_right: bool,
        row_idx: usize,
        line_len: usize,
    ) -> Option<std::ops::Range<usize>> {
        if self.is_right != is_right || self.is_empty() {
            return None;
        }
        let ((start_row, start_col), (end_row, end_col)) = self.ordered();
        if row_idx < start_row || row_idx > end_row {
            return None;
        }
        let s = if row_idx == start_row {
            start_col.min(line_len)
        } else {
            0
        };
        let e = if row_idx == end_row {
            end_col.min(line_len)
        } else {
            line_len
        };
        (e > s).then_some(s..e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DialogWindowKind {
    Push,
    Settings,
    Diagnostics,
    Remotes,
    InteractiveRebase,
    CommitCompare,
    RevisionBrowser,
    BranchFilter,
    ResetMode,
    TextPrompt,
}

impl DialogWindowKind {
    pub const ALL: [Self; 10] = [
        Self::Push,
        Self::Settings,
        Self::Diagnostics,
        Self::Remotes,
        Self::InteractiveRebase,
        Self::CommitCompare,
        Self::RevisionBrowser,
        Self::BranchFilter,
        Self::ResetMode,
        Self::TextPrompt,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum WelcomeNav {
    #[default]
    Projects,
    Customize,
}

#[derive(Debug, Clone)]
pub(crate) struct PatchPreviewState {
    pub(crate) title: String,
    pub(crate) files: Vec<String>,
    pub(crate) patch: String,
}

#[derive(Debug, Clone)]
pub(crate) struct CommitCompareModalState {
    pub(crate) old_oid: String,
    pub(crate) old_short: String,
    pub(crate) old_summary: String,
    pub(crate) new_oid: String,
    pub(crate) new_short: String,
    pub(crate) new_summary: String,
    pub(crate) compare_with_local: bool,
    pub(crate) files: Vec<(String, String)>,
    pub(crate) selected_file: Option<String>,
    pub(crate) scroll_handle: UniformListScrollHandle,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingBranchFilterModal {
    pub(crate) selected: HashSet<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingResetModal {
    pub(crate) target_ref: String,
    pub(crate) summary: String,
    pub(crate) mode: ops::ResetMode,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingPushModal {
    pub(crate) remote: String,
    pub(crate) branch: String,
    pub(crate) target_branch: String,
    pub(crate) force_with_lease: bool,
    pub(crate) push_tags: bool,
    pub(crate) push_tags_all: bool,
    pub(crate) is_loading: bool,
    pub(crate) is_new_branch: bool,
    pub(crate) commits: Vec<ops::OutgoingCommit>,
    pub(crate) selected_commit_oid: Option<String>,
    pub(crate) selected_file: Option<String>,
    pub(crate) collapsed_dirs: HashSet<String>,
    pub(crate) push_menu_open: bool,
    pub(crate) push_tags_menu_open: bool,
    pub(crate) remote_menu_open: bool,
    pub(crate) target_branch_menu_open: bool,
    pub(crate) target_branch_input: Option<Entity<InputState>>,
    pub(crate) split_right_width_px: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingInteractiveRebaseModal {
    pub(crate) base_oid: String,
    pub(crate) entries: Vec<ops::RebasePlanEntry>,
    pub(crate) reword_inputs: HashMap<String, Entity<InputState>>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingRemotesModal {
    pub(crate) remotes: Vec<(String, String)>,
    pub(crate) is_loading: bool,
    pub(crate) selected_remote: Option<String>,
    pub(crate) form_open: bool,
    pub(crate) fetch_after_save: bool,
    pub(crate) editing_original_name: Option<String>,
    pub(crate) name_input: Entity<InputState>,
    pub(crate) url_input: Entity<InputState>,
}

pub(crate) struct RevisionBrowserState {
    pub(crate) oid: String,
    pub(crate) short_oid: String,
    pub(crate) files: Vec<String>,
    pub(crate) selected_file: Option<String>,
    pub(crate) preview_text: gpui_kit::SharedString,
    pub(crate) scroll_handle: UniformListScrollHandle,
    pub(crate) markdown_preview_mode: bool,
    pub(crate) markdown_preview: Option<crate::views::markdown::MarkdownPreviewState>,
}

#[derive(Debug, Clone)]
pub(crate) enum PendingTextPrompt {
    NewBranch {
        start_point: Option<String>,
    },
    NewTag {
        target_oid: String,
    },
    CheckoutRevision,
    FilterByPath,
    #[allow(dead_code)]
    FilterByBranches,
    ShelveChanges {
        paths: Vec<String>,
    },
    EditCommitMessage {
        current_summary: String,
    },
    RenameBranch {
        old_name: String,
    },
    SetBranchUpstream {
        branch: String,
        current_upstream: Option<String>,
    },
    NewProjectFile {
        parent_dir: String,
    },
    NewProjectFolder {
        parent_dir: String,
    },
    RenameProjectEntry {
        old_rel: String,
        is_dir: bool,
    },
    NewProjectGroup,
    RenameProjectGroup {
        old_name: String,
    },
    CloneRepository,
}

#[derive(Debug, Clone)]
pub(crate) enum PendingConfirm {
    DiscardFile {
        path: String,
        is_untracked: bool,
    },
    DiscardFiles {
        targets: Vec<ops::RollbackTarget>,
    },
    CommitCheckWarnings {
        open_push_after: bool,
        warnings: Vec<String>,
    },
    ForceRemoveWorktree {
        path: PathBuf,
        guard: WorktreeRemovalGuard,
    },
    ResetHard {
        target_ref: String,
    },
    DropCommit {
        oid: String,
    },
    DropCommits {
        oids: Vec<String>,
    },
    DeleteBranch {
        name: String,
    },
    DeleteRemoteBranch {
        remote: String,
        branch: String,
        full_name: String,
    },
    DeleteTag {
        name: String,
    },
    CloseDirtyFileTab {
        rel_path: String,
    },
    DeleteProjectEntry {
        rel_path: String,
        is_dir: bool,
    },
    ApplyPatchFile {
        path: PathBuf,
        files: Vec<String>,
    },
}

/// Welcome screen navigation, search input, and dropdown state.
pub(crate) struct WelcomeState {
    pub(crate) nav: WelcomeNav,
    pub(crate) search_query: String,
    pub(crate) search_input: Entity<InputState>,
    pub(crate) open_dropdown: Option<SettingsDropdown>,
}

impl WelcomeState {
    pub(crate) fn new(search_input: Entity<InputState>) -> Self {
        Self {
            nav: WelcomeNav::Projects,
            search_query: String::new(),
            search_input,
            open_dropdown: None,
        }
    }
}

/// Multi-window handle registry (main window, detached diff window, dialog windows).
#[derive(Default)]
pub(crate) struct WindowHandlesState {
    pub(crate) main: Option<AnyWindowHandle>,
    pub(crate) diff: Option<AnyWindowHandle>,
    pub(crate) dialogs: HashMap<DialogWindowKind, AnyWindowHandle>,
    pub(crate) dialogs_opening: HashSet<DialogWindowKind>,
}

impl WindowHandlesState {
    pub(crate) fn new(main: Option<AnyWindowHandle>) -> Self {
        Self {
            main,
            diff: None,
            dialogs: HashMap::new(),
            dialogs_opening: HashSet::new(),
        }
    }
}

/// Active modal dialogs and text prompt state.
/// IntelliJ IDEA-style "Open Project" prompt asking whether to open in This Window or New Window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingOpenProjectModal {
    pub(crate) repo_root: PathBuf,
    pub(crate) dont_ask_again: bool,
}

/// IntelliJ IDEA-style "Confirm Exit" prompt shown when closing the last open project window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PendingConfirmExitModal {
    pub(crate) dont_ask_again: bool,
}

pub(crate) struct ModalsState {
    pub(crate) pending_prompt: Option<PendingTextPrompt>,
    pub(crate) prompt_branch_checkout: bool,
    pub(crate) prompt_branch_overwrite: bool,
    pub(crate) prompt_input: Entity<InputState>,
    pub(crate) pending_reset: Option<PendingResetModal>,
    pub(crate) pending_push: Option<PendingPushModal>,
    pub(crate) pending_rebase: Option<PendingInteractiveRebaseModal>,
    pub(crate) pending_remotes: Option<PendingRemotesModal>,
    pub(crate) pending_confirm: Option<PendingConfirm>,
    pub(crate) pending_open_project: Option<PendingOpenProjectModal>,
    pub(crate) pending_confirm_exit: Option<PendingConfirmExitModal>,
    pub(crate) commit_compare: Option<CommitCompareModalState>,
    pub(crate) branch_filter_modal: Option<PendingBranchFilterModal>,
    pub(crate) patch_preview: Option<PatchPreviewState>,
    pub(crate) revision_browser: Option<RevisionBrowserState>,
}

impl ModalsState {
    pub(crate) fn new(prompt_input: Entity<InputState>) -> Self {
        Self {
            pending_prompt: None,
            prompt_branch_checkout: true,
            prompt_branch_overwrite: false,
            prompt_input,
            pending_reset: None,
            pending_push: None,
            pending_rebase: None,
            pending_remotes: None,
            pending_confirm: None,
            pending_open_project: None,
            pending_confirm_exit: None,
            commit_compare: None,
            branch_filter_modal: None,
            patch_preview: None,
            revision_browser: None,
        }
    }
}

/// Diff viewer display options and popover menu toggles.
pub(crate) struct DiffViewOptionsState {
    pub(crate) view_mode: DiffViewMode,
    pub(crate) highlight_mode: DiffHighlightMode,
    pub(crate) highlight_menu_open: bool,
    pub(crate) scope_menu_open: bool,
    pub(crate) settings_menu_open: bool,
    pub(crate) collapse_unchanged: bool,
    pub(crate) show_blame: bool,
    pub(crate) show_line_numbers: bool,
    pub(crate) show_whitespaces: bool,
    pub(crate) show_indent_guides: bool,
    pub(crate) show_syntax: bool,
    pub(crate) show_breadcrumbs: bool,
    pub(crate) all_files_mode: bool,
    pub(crate) soft_wrap: bool,
    pub(crate) align_changes: bool,
}

impl Default for DiffViewOptionsState {
    fn default() -> Self {
        Self {
            view_mode: DiffViewMode::SideBySide,
            highlight_mode: DiffHighlightMode::Words,
            highlight_menu_open: false,
            scope_menu_open: false,
            settings_menu_open: false,
            collapse_unchanged: false,
            show_blame: false,
            show_line_numbers: true,
            show_whitespaces: false,
            show_indent_guides: false,
            show_syntax: true,
            show_breadcrumbs: false,
            all_files_mode: false,
            soft_wrap: false,
            align_changes: true,
        }
    }
}

/// Side-by-side & unified Diff viewport layout, horizontal scroll, drag, and text selection state.
pub(crate) struct DiffViewportState {
    /// Left pane share in Side-by-Side Diff (`0.18..=0.82`, default `0.5`).
    pub(crate) split_ratio: f32,
    /// Active drag state for the Side-by-Side Diff center divider: `(start_x, start_ratio, pane_width_px)`.
    pub(crate) split_drag: Option<(f32, f32, f32)>,
    /// Horizontal scroll offsets (px) for left/right Side-by-Side Diff code panes.
    pub(crate) left_scroll_x: f32,
    pub(crate) right_scroll_x: f32,
    /// Active drag state for Side-by-Side Diff horizontal scrollbar thumb:
    /// `(is_right, start_mouse_x, start_scroll_x, max_scroll_x, track_travel_px)`.
    pub(crate) hscroll_drag: Option<(bool, f32, f32, f32, f32)>,
    /// Character-level text selection in the Diff viewer.
    pub(crate) selection: Option<DiffTextSelection>,
    /// Whether the user is currently dragging to select text in the Diff viewer.
    pub(crate) selecting_lines: bool,
    /// Measured window-space X/Y origin of left/right/unified Diff code columns for character hit-testing.
    pub(crate) left_code_origin_x: Rc<Cell<f32>>,
    pub(crate) left_code_origin_y: Rc<Cell<f32>>,
    pub(crate) right_code_origin_x: Rc<Cell<f32>>,
    pub(crate) unified_code_origin_x: Rc<Cell<f32>>,
    /// Measured logical widths (px) of the left and right Side-by-Side Diff code viewports.
    pub(crate) left_code_viewport_w: Rc<Cell<f32>>,
    pub(crate) right_code_viewport_w: Rc<Cell<f32>>,
    /// Last painted window-space bounds of `#sbs-hscroll-bar` for layout verification.
    pub(crate) last_hscroll_bar_bounds: Rc<Cell<gpui_kit::Bounds<gpui_kit::Pixels>>>,
    /// Selected text in the Diff header (commit hash / relative path) for quick `Ctrl+C` copy.
    pub(crate) selected_header_text: Option<String>,
}

impl DiffViewportState {
    pub(crate) fn new(split_ratio: f32) -> Self {
        Self {
            split_ratio,
            split_drag: None,
            left_scroll_x: 0.0,
            right_scroll_x: 0.0,
            hscroll_drag: None,
            selection: None,
            selecting_lines: false,
            left_code_origin_x: Rc::new(Cell::new(0.0)),
            left_code_origin_y: Rc::new(Cell::new(0.0)),
            right_code_origin_x: Rc::new(Cell::new(0.0)),
            unified_code_origin_x: Rc::new(Cell::new(0.0)),
            left_code_viewport_w: Rc::new(Cell::new(0.0)),
            right_code_viewport_w: Rc::new(Cell::new(0.0)),
            last_hscroll_bar_bounds: Rc::new(Cell::new(gpui_kit::Bounds::default())),
            selected_header_text: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffStagedScope {
    Unstaged,
    Staged,
}

#[derive(Debug, Clone)]
pub(crate) enum DiffSource {
    None,
    WorkingFile {
        path: String,
        scope: DiffStagedScope,
        has_both_staged_and_unstaged: bool,
        old_bytes: Arc<[u8]>,
        new_bytes: Arc<[u8]>,
    },
    CommitFile {
        path: String,
        old_bytes: Arc<[u8]>,
        new_bytes: Arc<[u8]>,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum DiffContent {
    Empty,
    Binary,
    LfsPointer,
    Hunks(Arc<Vec<DiffHunk>>),
}

#[derive(Debug, Clone)]
pub(crate) struct GitCommandLogEntry {
    pub timestamp_secs: u64,
    pub command: String,
    pub output: String,
    pub ok: bool,
}

/// Selected commit(s), cached commit details, and bounded commit file-pair LRU cache.
pub(crate) struct CommitSelectionState {
    pub(crate) selected_oid: Option<String>,
    pub(crate) selected_oids: Vec<String>,
    pub(crate) anchor_oid: Option<String>,
    pub(crate) details: Option<CommitDetails>,
    pub(crate) selected_file: Option<String>,
    /// For merge commits, tracks which parent commit the selected file diff is compared against.
    pub(crate) selected_parent_oid: Option<String>,
    pub(crate) details_cache: VecDeque<(String, CommitDetails)>,
    #[allow(clippy::type_complexity)]
    pub(crate) file_pair_cache:
        VecDeque<((String, Option<String>, String), (Arc<[u8]>, Arc<[u8]>))>,
}

impl Default for CommitSelectionState {
    fn default() -> Self {
        Self {
            selected_oid: None,
            selected_oids: Vec::new(),
            anchor_oid: None,
            details: None,
            selected_file: None,
            selected_parent_oid: None,
            details_cache: VecDeque::with_capacity(16),
            file_pair_cache: VecDeque::with_capacity(8),
        }
    }
}

/// Metadata for a streaming large diff (`> 2 MiB` on either side, loaded via `git diff -U3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LargeDiffMeta {
    pub old_bytes: u64,
    pub new_bytes: u64,
    pub truncated: bool,
}

/// Active diff source, parsed hunks, syntax/render caches, blame lines, and continuous-diff state.
pub(crate) struct DiffContentState {
    pub(crate) request_seq: u64,
    pub(crate) compare_labels: Option<(String, String)>,
    pub(crate) options: DiffOptions,
    pub(crate) source: DiffSource,
    pub(crate) content: DiffContent,
    pub(crate) large_diff_meta: Option<LargeDiffMeta>,
    pub(crate) large_conflict_notice: Option<(String, u64)>,
    pub(crate) syntax_cache: Option<Arc<crate::views::diff::DiffSyntaxCache>>,
    pub(crate) render_cache: Option<Arc<crate::views::diff::DiffRenderCache>>,
    pub(crate) blame_lines: HashMap<usize, ops::BlameLine>,
    pub(crate) blame_loaded_for: Option<String>,
    pub(crate) continuous_state: Option<crate::views::diff::MultiFileDiffState>,
    pub(crate) continuous_scroll_handle: UniformListScrollHandle,
    pub(crate) continuous_top_row: Rc<Cell<usize>>,
    pub(crate) continuous_generation: u64,
    pub(crate) active_hunk_idx: usize,
    pub(crate) body_scroll_handle: ScrollHandle,
    pub(crate) markdown_mode: crate::views::markdown::DiffMarkdownMode,
    pub(crate) markdown_rich_diff: Option<crate::views::markdown::MarkdownRichDiffState>,
    pub(crate) markdown_rich_seq: u64,
}

impl Default for DiffContentState {
    fn default() -> Self {
        Self {
            request_seq: 0,
            compare_labels: None,
            options: DiffOptions {
                context_lines: 100_000,
                ..DiffOptions::default()
            },
            source: DiffSource::None,
            content: DiffContent::Empty,
            large_diff_meta: None,
            large_conflict_notice: None,
            syntax_cache: None,
            render_cache: None,
            blame_lines: HashMap::new(),
            blame_loaded_for: None,
            continuous_state: None,
            continuous_scroll_handle: UniformListScrollHandle::new(),
            continuous_top_row: Rc::new(Cell::new(0)),
            continuous_generation: 0,
            active_hunk_idx: 0,
            body_scroll_handle: ScrollHandle::new(),
            markdown_mode: crate::views::markdown::DiffMarkdownMode::Code,
            markdown_rich_diff: None,
            markdown_rich_seq: 0,
        }
    }
}

/// Managed agent runtime handles, detected presets, wake channel, and input state.
pub(crate) struct AgentRuntimeState {
    pub(crate) selected_id: Option<String>,
    pub(crate) next_seq: usize,
    pub(crate) handles: HashMap<String, AgentProcessHandle>,
    pub(crate) wake_tx: UnboundedSender<String>,
    pub(crate) detected_presets: Vec<DetectedAgentPreset>,
    pub(crate) herdr_runtime: Arc<dyn AgentRuntime>,
    pub(crate) input: Entity<InputState>,
    pub(crate) log_scroll_handle: UniformListScrollHandle,
}

impl AgentRuntimeState {
    pub(crate) fn new(
        wake_tx: UnboundedSender<String>,
        detected_presets: Vec<DetectedAgentPreset>,
        herdr_runtime: Arc<dyn AgentRuntime>,
        input: Entity<InputState>,
    ) -> Self {
        Self {
            selected_id: None,
            next_seq: 1,
            handles: HashMap::new(),
            wake_tx,
            detected_presets,
            herdr_runtime,
            input,
            log_scroll_handle: UniformListScrollHandle::new(),
        }
    }
}

/// Repository auxiliary metadata (stashes, shelves, tags, remotes, op state, reflog, console logs).
#[derive(Default)]
pub(crate) struct RepoDataState {
    pub(crate) stashes: Vec<ops::StashEntry>,
    pub(crate) shelves: Vec<ops::ShelfEntry>,
    pub(crate) tags: Vec<String>,
    pub(crate) op_state: Option<ops::RepoOperationState>,
    pub(crate) remotes: Vec<(String, String)>,
    pub(crate) reflog_entries: Vec<ReflogEntry>,
    pub(crate) console_logs: VecDeque<GitCommandLogEntry>,
}

/// Unique identity key for an open Diff tab in the main center editor tab bar.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum DiffTabKey {
    WorkingFile {
        path: String,
    },
    CommitFile {
        oid: String,
        parent_oid: Option<String>,
        path: String,
    },
}

impl DiffTabKey {
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::WorkingFile { path } | Self::CommitFile { path, .. } => path,
        }
    }
}

/// Kind of filesystem change emitted by the multi-worktree watcher so pure
/// working-tree edits only refresh `status` instead of reloading `git log`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FsWatchKind {
    WorkingTree,
    GitMeta,
}

/// An open, closable Diff tab in the main center tab bar (deduplicated by `DiffTabKey`).
#[derive(Debug, Clone)]
pub(crate) struct CenterDiffTab {
    pub key: DiffTabKey,
    pub title: String,
    pub source: DiffSource,
    pub content: DiffContent,
    pub large_diff_meta: Option<LargeDiffMeta>,
    pub syntax_cache: Option<Arc<crate::views::diff::DiffSyntaxCache>>,
    pub render_cache: Option<Arc<crate::views::diff::DiffRenderCache>>,
    pub last_used_seq: u64,
}

/// Active tab in the main center island: pinned `GitLog` (non-closable) or an open Diff/File/Terminal tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CenterTab {
    GitLog,
    Diff(DiffTabKey),
    File(String),
    Terminal(String),
}

/// Open center tabs (Diff, File, Terminal) and active tab selection.
pub(crate) struct CenterTabsState {
    pub(crate) active: CenterTab,
    pub(crate) diffs: Vec<CenterDiffTab>,
    pub(crate) diff_access_seq: u64,
    pub(crate) files: Vec<crate::views::project_files::CenterFileTab>,
    pub(crate) large_scroll_handles: HashMap<String, UniformListScrollHandle>,
    pub(crate) large_editor: Option<(
        String,
        Entity<crate::views::large_file::LargeFileEditorView>,
    )>,
    pub(crate) terminals: Vec<crate::views::terminal::OpenTerminalTab>,
    pub(crate) tab_scroll_handle: ScrollHandle,
    pub(crate) tab_overflow_open: bool,
    /// Deferred fractional horizontal scroll target (`0.0..=1.0`) applied after GPUI finishes
    /// laying out newly opened or selected center tabs.
    pub(crate) pending_tab_scroll_frac: Option<f32>,
}

impl Default for CenterTabsState {
    fn default() -> Self {
        Self {
            active: CenterTab::GitLog,
            diffs: Vec::new(),
            diff_access_seq: 0,
            files: Vec::new(),
            large_scroll_handles: HashMap::new(),
            large_editor: None,
            terminals: Vec::new(),
            tab_scroll_handle: ScrollHandle::new(),
            tab_overflow_open: false,
            pending_tab_scroll_frac: None,
        }
    }
}

/// Commit log pagination, render cache, and virtualized scroll handle.
pub(crate) struct CommitLogPagingState {
    pub(crate) has_more: bool,
    pub(crate) is_loading_more: bool,
    pub(crate) auto_load_watermark: usize,
    pub(crate) render_cache: RefCell<Option<crate::views::commit_log::CommitLogRenderCache>>,
    pub(crate) scroll_handle: UniformListScrollHandle,
}

impl Default for CommitLogPagingState {
    fn default() -> Self {
        Self {
            has_more: false,
            is_loading_more: false,
            auto_load_watermark: 0,
            render_cache: RefCell::new(None),
            scroll_handle: UniformListScrollHandle::new(),
        }
    }
}

/// Event-driven filesystem watcher state (zero idle polling).
pub(crate) struct FsWatcherState {
    pub(crate) auto_refresh_flag: Arc<AtomicBool>,
    pub(crate) tx: UnboundedSender<FsWatchKind>,
    pub(crate) watcher: Option<RecommendedWatcher>,
}

impl FsWatcherState {
    pub(crate) fn new(
        auto_refresh_flag: Arc<AtomicBool>,
        tx: UnboundedSender<FsWatchKind>,
        watcher: Option<RecommendedWatcher>,
    ) -> Self {
        Self {
            auto_refresh_flag,
            tx,
            watcher,
        }
    }
}

/// Worktree creation and path-template text inputs.
pub(crate) struct WorktreeInputsState {
    pub(crate) branch_input: Entity<InputState>,
    pub(crate) template_input: Entity<InputState>,
}

impl WorktreeInputsState {
    pub(crate) fn new(
        branch_input: Entity<InputState>,
        template_input: Entity<InputState>,
    ) -> Self {
        Self {
            branch_input,
            template_input,
        }
    }
}
