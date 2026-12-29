// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Cohesive sub-state structs and pure UI state types extracted from `GraftWindow`
//! to keep feature state grouped and preserve unidirectional `workbench -> window_state`
//! dependencies.

use crate::config::AppSettings;
use gpui_kit::Entity;
use gpui_kit::UniformListScrollHandle;
use gpui_kit::component::input::{EditorState, InputState};
use graft_diff_engine::merge::MergeSession;
use graft_git_core::ops;
use graft_git_core::pool::ChangeKind;
use std::collections::{HashMap, HashSet};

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
    GitLogPlacement,
}

/// Cached per-line syntax captures for the 3-Way Merge Left/Right panes
/// (computed once when opening a conflict and dropped immediately when closed).
#[derive(Debug, Clone, Default)]
pub(crate) struct MergeSyntaxCache {
    pub left_lines: Vec<crate::views::diff::LineCaptures>,
    pub right_lines: Vec<crate::views::diff::LineCaptures>,
}

/// Active interactive IntelliJ-style Git Blame hover popover (selectable & copyable).
#[derive(Debug, Clone)]
pub(crate) struct ActiveBlamePopover {
    pub left_px: f32,
    pub top_px: f32,
    pub oid: String,
    pub author: String,
    pub author_email: String,
    pub date_str: String,
    pub path: String,
    pub summary: String,
}

/// 3-way merge session and inline editor state.
pub(crate) struct MergeState {
    pub(crate) active: Option<(String, MergeSession)>,
    pub(crate) active_chunk_id: Option<usize>,
    pub(crate) syntax_cache: Option<MergeSyntaxCache>,
    pub(crate) editor: Entity<EditorState>,
    pub(crate) editor_syncing: bool,
}

impl MergeState {
    pub(crate) fn new(editor: Entity<EditorState>) -> Self {
        Self {
            active: None,
            active_chunk_id: None,
            syntax_cache: None,
            editor,
            editor_syncing: false,
        }
    }
}

/// Center file viewer click-to-edit state.
pub(crate) struct FileEditorState {
    pub(crate) editor: Entity<EditorState>,
    pub(crate) syncing: bool,
    pub(crate) path: Option<String>,
    pub(crate) loaded_path: Option<String>,
    pub(crate) dirty: bool,
    pub(crate) crlf: bool,
}

impl FileEditorState {
    pub(crate) fn new(editor: Entity<EditorState>) -> Self {
        Self {
            editor,
            syncing: false,
            path: None,
            loaded_path: None,
            dirty: false,
            crlf: false,
        }
    }
}

/// Side-by-Side Diff right-pane inline editor state.
pub(crate) struct DiffRightEditorState {
    pub(crate) editor: Entity<EditorState>,
    pub(crate) syncing: bool,
    pub(crate) path: Option<String>,
    pub(crate) dirty: bool,
    pub(crate) crlf: bool,
}

impl DiffRightEditorState {
    pub(crate) fn new(editor: Entity<EditorState>) -> Self {
        Self {
            editor,
            syncing: false,
            path: None,
            dirty: false,
            crlf: false,
        }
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
    pub(crate) hover_pending: Option<ActiveBlamePopover>,
}
