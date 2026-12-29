// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Cohesive sub-state structs extracted from `GraftWindow` to keep
//! feature state grouped and easier to maintain.

use crate::workbench::{
    ActiveBlamePopover, DiagnosticsTab, MergeSyntaxCache, SearchEverywhereScope,
};
use gpui_kit::Entity;
use gpui_kit::component::input::EditorState;
use graft_diff_engine::merge::MergeSession;
use graft_git_core::ops;
use std::collections::HashMap;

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
#[derive(Default)]
pub(crate) struct FileViewerFindState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) match_idx: usize,
    pub(crate) case_sensitive: bool,
    pub(crate) regex: bool,
    pub(crate) replace_open: bool,
    pub(crate) replace_query: String,
    pub(crate) goto_open: bool,
}

/// Search Everywhere / Command Palette overlay state.
pub(crate) struct PaletteOverlayState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
    pub(crate) scope: SearchEverywhereScope,
    pub(crate) include_remotes: bool,
}

impl Default for PaletteOverlayState {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            selected_idx: 0,
            scope: SearchEverywhereScope::All,
            include_remotes: false,
        }
    }
}

/// Branch quick-picker popover state.
#[derive(Default)]
pub(crate) struct BranchPickerState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected_idx: usize,
}

/// Project switcher popover state and cached filesystem probe metadata.
#[derive(Default)]
pub(crate) struct ProjectPickerState {
    pub(crate) open: bool,
    pub(crate) selected_idx: usize,
    pub(crate) recent_repo_meta: HashMap<String, ops::ProjectProbeInfo>,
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
