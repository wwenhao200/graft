// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::app_theme::{
    apply_intui_locale, apply_intui_mode, apply_intui_typography, init_intui_theme_and_fonts,
};
use crate::assets::GraftAssets;
use crate::config::{
    AppSettings, AppState, ProjectOpenBehavior, UI_ZOOM_DEFAULT_PERCENT, UI_ZOOM_PRESETS,
    save_json_atomic,
};
pub(crate) use crate::window_state::{
    ActiveBlamePopover, CenterDiffTab, CenterTab, ChangesGroupKind, ChangesSelection,
    CommitCompareModalState, CommitDateFilter, DiagnosticsTab, DialogWindowKind, DiffContent,
    DiffHighlightMode, DiffSource, DiffStagedScope, DiffTabKey, DiffTextSelection, DiffViewMode,
    FsWatchKind, GitCommandLogEntry, LargeDiffMeta, LogColumn, MergeSyntaxCache, PatchPreviewState,
    PendingBranchFilterModal, PendingConfirm, PendingInteractiveRebaseModal,
    PendingOpenProjectModal, PendingPushModal, PendingRemotesModal, PendingResetModal,
    PendingTextPrompt, RevisionBrowserState, SearchEverywhereScope, SettingsCategory,
    SettingsDropdown, WelcomeNav,
};
use gpui_kit::base::{ResizeHandleContext, ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::Root;
use gpui_kit::component::TitleBar;
use gpui_kit::component::input::{EditorState, InputEvent, InputState, TextareaState};
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_agent_manager::presets::AgentPreset;
use graft_agent_manager::runner::{AgentProcessEvent, AgentProcessHandle};
use graft_agent_manager::state::AgentState;
use graft_agent_manager::{ManagedAgent, summarize_agents};
use graft_diff_engine::merge::MergeSession;
use graft_diff_engine::{
    DiffHunk, DiffOptions, build_unified_hunks, format_hunk_patch, format_line_patch,
    is_binary_or_non_utf8, is_git_lfs_pointer,
};
use graft_git_core::ops::{self, BranchClickAction, ConfirmationToken};
use graft_git_core::pool::{
    ChangeKind, CommitDetails, DiffLoadOutcome, FileStatusEntry, GitReadPool, LARGE_DIFF_THRESHOLD,
};
use graft_git_core::watch::should_ignore_watch_path;
use graft_git_core::worktree::{self, ExternalLauncher, WorktreeInfo, WorktreeRemovalGuard};
use graft_i18n::{AppLocale, translate};
use graft_syntax::detect_language;
use graft_theme_intui::IntUiMode;
use graft_ui_shell::components::{IntPanelHeader, IntPanelTab, IntUiPalette};
use graft_ui_shell::keymap::{CommandId, DoubleShiftTracker, Platform};
use graft_ui_shell::{
    ActivePane, BottomPanel, GitLogPlacement, RightPanel, ShellState, ToolPanel, WorkspaceMode,
};
use graft_views::WorkbenchState;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio::sync::oneshot;

pub(crate) const MAX_CONSOLE_ENTRIES: usize = 200;
const COMMIT_LOG_PAGE_SIZE: usize = graft_git_core::pool::COMMIT_LOG_STREAM_CHUNK_SIZE;

/// Maximum commits fetched on a background/manual `reload_repo` so auto-refresh
/// never double-buffers tens of thousands of commits in memory.
const MAX_COMMIT_LOG_RELOAD_LIMIT: usize = 4_000;

/// Compute how many commits `reload_repo` should request so background or manual
/// refreshes preserve normal scroll depth without doubling peak RAM on huge histories.
pub(crate) fn commit_log_reload_limit(loaded_len: usize, page_size: usize) -> usize {
    loaded_len
        .max(page_size)
        .min(page_size.max(MAX_COMMIT_LOG_RELOAD_LIMIT))
}

/// Construct a code `EditorState` pre-wired with Graft's zero-AST `limn-hl` incremental
/// highlighter factory so editors never allocate tree-sitter parsers or ASTs.
pub(crate) fn create_code_editor(
    window: &mut Window,
    cx: &mut Context<EditorState>,
) -> EditorState {
    let mut ed = EditorState::new(window, cx).soft_wrap(false);
    ed.set_highlighter_factory(crate::views::diff::limn_highlighter_factory(), cx);
    ed
}

/// Clear retained diff shaped-line entries and coalesce free Win32 heap pages so closing
/// tabs, resetting repos, or backgrounding a window promptly returns memory to the OS.
pub(crate) fn reclaim_diff_and_os_heap() {
    crate::views::diff::clear_diff_shaped_line_cache();
    #[cfg(target_os = "windows")]
    unsafe {
        if let Ok(heap) = windows::Win32::System::Memory::GetProcessHeap() {
            let _ = windows::Win32::System::Memory::HeapCompact(heap, Default::default());
        }
    }
}

/// Coalesce heap pages AND ask Windows Memory Manager to trim unused resident pages from the
/// process working set (`SetProcessWorkingSetSize(-1, -1)`). Reserved for coarse lifecycle
/// boundaries (window blur/background, repo switch/close, closing all diff/file tabs) so
/// active scrolling/typing never pays page-fault overhead while idle/background RAM drops sharply.
pub(crate) fn trim_os_working_set() {
    reclaim_diff_and_os_heap();
    #[cfg(target_os = "windows")]
    unsafe {
        let process = windows::Win32::System::Threading::GetCurrentProcess();
        let _ = windows::Win32::System::Memory::SetProcessWorkingSetSizeEx(
            process,
            usize::MAX,
            usize::MAX,
            windows::Win32::System::Memory::SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

/// Return the shared process-wide bounded Tokio runtime so opening multiple project
/// windows never spawns duplicate worker thread pools or extra OS thread stacks.
pub(crate) fn shared_bg_runtime() -> Arc<tokio::runtime::Runtime> {
    static SHARED_BG_RT: std::sync::OnceLock<Arc<tokio::runtime::Runtime>> =
        std::sync::OnceLock::new();
    Arc::clone(SHARED_BG_RT.get_or_init(build_bg_runtime))
}

/// Build a bounded multi-thread Tokio runtime so Git I/O never blocks GPUI's foreground UI thread.
pub(crate) fn build_bg_runtime() -> Arc<tokio::runtime::Runtime> {
    Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("graft-git-io")
            .enable_all()
            .build()
            .expect("failed to build background tokio runtime"),
    )
}

/// Run an async Git/IO future on the background Tokio runtime and suspend GPUI's foreground task
/// without ever calling `block_on` on the UI thread.
pub(crate) async fn run_bg<T, F>(rt: &Arc<tokio::runtime::Runtime>, fut: F) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    rt.spawn(async move {
        let val = fut.await;
        let _ = tx.send(val);
    });
    rx.await
        .map_err(|_| anyhow::anyhow!("background worker task canceled"))
}

/// Synchronize in-memory IDEA-style commit checkbox selection with fresh `status_entries`:
/// - Prunes paths no longer present, conflicted, or ignored.
/// - Auto-checks newly appearing externally-staged files (`git add` from terminal) once,
///   while preserving the user's explicit check/uncheck choices across subsequent refreshes.
pub(crate) fn sync_commit_checked_set(
    checked: &mut HashSet<String>,
    known: &mut HashSet<String>,
    entries: &[FileStatusEntry],
) {
    let mut valid_paths = HashSet::with_capacity(entries.len());
    for entry in entries {
        let is_conflicted = entry.staged == Some(ChangeKind::Conflicted)
            || entry.unstaged == Some(ChangeKind::Conflicted);
        let is_ignored = entry.staged.is_none() && entry.unstaged == Some(ChangeKind::Ignored);
        if is_conflicted || is_ignored {
            continue;
        }
        valid_paths.insert(entry.path.clone());
        let is_new = known.insert(entry.path.clone());
        if is_new && entry.staged.is_some() {
            checked.insert(entry.path.clone());
        }
    }
    checked.retain(|p| valid_paths.contains(p));
    known.retain(|p| valid_paths.contains(p));
}

/// Filter tracked working-tree status entries down to paths safe to select/stage under `Changes`
/// (never silently include `UU` conflicts, `!!` ignored entries, or `??` unversioned files).
#[cfg(test)]
pub(crate) fn stageable_paths(entries: &[FileStatusEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| {
            e.staged != Some(ChangeKind::Conflicted)
                && e.unstaged != Some(ChangeKind::Conflicted)
                && !(e.staged.is_none()
                    && matches!(
                        e.unstaged,
                        Some(ChangeKind::Untracked | ChangeKind::Ignored)
                    ))
        })
        .map(|e| e.path.clone())
        .collect()
}

pub(crate) fn commit_log_pane_id_for(placement: GitLogPlacement) -> ActivePane {
    match placement {
        GitLogPlacement::MainCenter => ActivePane::CommitLog,
        GitLogPlacement::BottomDock => ActivePane::BottomDock(BottomPanel::GitLog),
    }
}

pub(crate) fn diff_pane_id_for(placement: GitLogPlacement) -> ActivePane {
    match placement {
        GitLogPlacement::MainCenter => ActivePane::RightDock(RightPanel::Diff),
        GitLogPlacement::BottomDock => ActivePane::DiffOrMerge,
    }
}

/// Resolve the set of directories to watch: common `.git` metadata plus active worktree root.
pub(crate) fn watched_directories(repo_root: &Path, active_wt: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let git_dir = repo_root.join(".git");
    if git_dir.is_dir() {
        dirs.push(git_dir);
    }
    if active_wt.exists() && !dirs.iter().any(|d| d == active_wt) {
        dirs.push(active_wt.to_path_buf());
    } else if repo_root.exists() && !dirs.iter().any(|d| d == repo_root) {
        dirs.push(repo_root.to_path_buf());
    }
    dirs
}

pub(crate) fn clamp_palette_index(idx: usize, count: usize) -> usize {
    if count == 0 { 0 } else { idx.min(count - 1) }
}

/// Count dirty working-tree files for status bar display, strictly excluding `ChangeKind::Ignored`.
pub(crate) fn count_dirty_status_entries(
    entries: &[graft_git_core::pool::FileStatusEntry],
) -> usize {
    entries
        .iter()
        .filter(|e| {
            !(e.staged.is_none() && e.unstaged == Some(graft_git_core::pool::ChangeKind::Ignored))
        })
        .count()
}

/// Return the subject-line character length if the first line of `message` exceeds 72 characters.
pub(crate) fn check_subject_line_length(message: &str) -> Option<usize> {
    let first_len = message
        .lines()
        .next()
        .map(|l| l.chars().count())
        .unwrap_or(0);
    (first_len > 72).then_some(first_len)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CenterTabKind {
    Diff,
    File,
    Terminal,
}

#[derive(Clone)]
struct DragCenterTab {
    kind: CenterTabKind,
    from_idx: usize,
    label: String,
    palette: IntUiPalette,
}

impl Render for DragCenterTab {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        div()
            .px(p.s(10.0))
            .py(p.s(4.0))
            .rounded(p.s(6.0))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.accent))
            .shadow(p.overlay_shadow())
            .text_size(p.font(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_bright))
            .child(self.label.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DroppedPathAction {
    ApplyPatch(PathBuf),
    OpenRepository(PathBuf),
    Unsupported,
}

pub(crate) fn classify_dropped_paths(paths: &[PathBuf]) -> DroppedPathAction {
    for p in paths {
        if let Some(ext) = p.extension().and_then(|e| e.to_str())
            && (ext.eq_ignore_ascii_case("patch") || ext.eq_ignore_ascii_case("diff"))
            && p.is_file()
        {
            return DroppedPathAction::ApplyPatch(p.clone());
        }
    }
    for p in paths {
        if p.is_dir() {
            return DroppedPathAction::OpenRepository(p.clone());
        }
    }
    DroppedPathAction::Unsupported
}

pub(crate) fn reorder_vec_item<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from == to || from >= items.len() || to >= items.len() {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum AppUpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    ManagedByPackageManager,
    Available {
        version: String,
        asset: graft_updater::PlatformAsset,
    },
    Downloading {
        version: String,
    },
    Downloaded {
        version: String,
        path: PathBuf,
    },
    Failed(String),
}

/// Active bottom-right Int UI notification balloon.
#[derive(Debug, Clone)]
pub(crate) struct ToastNotification {
    pub id: u64,
    pub kind: graft_ui_shell::components::IntBannerKind,
    pub title: String,
    pub body: Option<String>,
}

/// Target entity for the floating Int UI right-click context menu.
#[derive(Debug, Clone)]
pub(crate) enum ContextMenuTarget {
    Commit {
        #[allow(dead_code)]
        oid: String,
        short_oid: String,
        #[allow(dead_code)]
        summary: String,
    },
    Branch {
        name: String,
        is_remote: bool,
    },
    BranchFolder {
        key: String,
    },
    Tag {
        name: String,
    },
    ChangeFile {
        path: String,
        is_staged: bool,
        is_untracked: bool,
    },
    ProjectFs {
        rel_path: String,
        is_dir: bool,
    },
    WelcomeProject {
        repo_path: String,
    },
    WelcomeGroup {
        group_name: String,
    },
    EditorTab {
        tab: CenterTab,
    },
    DiffGutter,
    MarkdownBlock {
        plain_text: String,
        markdown_source: String,
    },
}

/// Active floating Int UI context menu state.
#[derive(Debug, Clone)]
pub(crate) struct ActiveContextMenu {
    pub left_px: f32,
    pub top_px: f32,
    pub target: ContextMenuTarget,
}

/// Maximum number of inactive center Diff tabs that retain full raw bytes,
/// parsed hunks, syntax cache, and render cache in memory.
const MAX_CACHED_DIFF_TABS: usize = 2;
/// Raw byte limit above which an inactive Diff tab drops its cached buffers immediately.
const MAX_INACTIVE_DIFF_TAB_BYTES: usize = 256 * 1024;

static OPEN_PROJECT_WINDOW_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(1);

/// App-wide registry of all open `GraftWindow` project windows (IntelliJ IDEA multi-window model).
#[derive(Default)]
pub(crate) struct ProjectWindowsRegistry {
    pub(crate) windows: Vec<(WindowId, AnyWindowHandle, WeakEntity<GraftWindow>)>,
    pub(crate) quitting: bool,
}

impl Global for ProjectWindowsRegistry {}

pub(crate) fn register_project_window(
    handle: AnyWindowHandle,
    weak: WeakEntity<GraftWindow>,
    cx: &mut App,
) {
    let win_id = handle.window_id();
    if !cx.has_global::<ProjectWindowsRegistry>() {
        cx.set_global(ProjectWindowsRegistry::default());
    }
    let reg = cx.global_mut::<ProjectWindowsRegistry>();
    reg.windows
        .retain(|(id, _, w)| *id != win_id && w.upgrade().is_some());
    reg.windows.push((win_id, handle, weak));
    OPEN_PROJECT_WINDOW_COUNT.store(reg.windows.len().max(1), Ordering::Relaxed);
}

pub(crate) fn open_project_window_for_repo(
    repo_root: Option<PathBuf>,
    settings_path: PathBuf,
    state_path: PathBuf,
    settings: AppSettings,
    state: AppState,
    cascade_index: usize,
    cx: &mut App,
) {
    let width = px(state.window_bounds.width as f32);
    let height = px(state.window_bounds.height as f32);
    let mut bounds = Bounds::centered(None, size(width, height), cx);
    if cascade_index > 0 {
        let offset = px(((cascade_index % 6) as f32) * 28.0);
        bounds.origin.x += offset;
        bounds.origin.y += offset;
    }
    let mut options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..TitleBar::window_options()
    };
    if let Some(tb) = options.titlebar.as_mut() {
        tb.title = Some("Graft".into());
    }
    gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| {
            GraftWindow::new(
                repo_root.clone(),
                settings_path.clone(),
                state_path.clone(),
                settings.clone(),
                state.clone(),
                window,
                cx,
            )
        });
        cx.new(|cx| Root::new(view, window, cx))
    })
    .detach_and_log_err(cx);
}

/// Global `QuitApp` menu/Cmd+Q handler: if any open project window has `confirm_before_exit`
/// enabled, focus that window and show the IntelliJ IDEA-style Confirm Exit modal instead of
/// terminating immediately.
pub(crate) fn request_quit_with_confirm(cx: &mut App) {
    let target = cx.try_global::<ProjectWindowsRegistry>().and_then(|reg| {
        if reg.quitting {
            return None;
        }
        reg.windows.iter().find_map(|(_, handle, weak)| {
            let entity = weak.upgrade()?;
            let view = entity.read(cx);
            if view.has_valid_repo
                && view.settings.confirm_before_exit
                && !view.allow_close_without_confirm
            {
                Some((*handle, entity))
            } else {
                None
            }
        })
    });
    if let Some((handle, entity)) = target {
        entity.update(cx, |this, cx| {
            let _ = this.handle_window_should_close(1, cx);
        });
        let _ = handle.update(cx, |_, window, _| {
            window.activate_window();
        });
        return;
    }
    if cx.has_global::<ProjectWindowsRegistry>() {
        cx.global_mut::<ProjectWindowsRegistry>().quitting = true;
    }
    cx.quit();
}

/// Determine whether closing the window must prompt for unsaved file edits — ALWAYS triggers
/// whenever any open file (small or large) has unsaved edits, even if `confirm_before_exit == false`.
pub(crate) fn should_prompt_unsaved_on_window_close(
    has_dirty_file: bool,
    allow_close_without_confirm: bool,
) -> bool {
    has_dirty_file && !allow_close_without_confirm
}

/// Pure single-dirty-tab lookup shared across small `FileEditorState` and large `LargeFileTabHandle`.
pub(crate) fn find_active_dirty_file_path(
    small_dirty: bool,
    small_path: Option<&str>,
    file_tabs: &[crate::views::project_files::CenterFileTab],
) -> Option<String> {
    if small_dirty && let Some(p) = small_path {
        return Some(p.to_string());
    }
    file_tabs.iter().find_map(|tab| match &tab.content {
        crate::views::project_files::FileViewerContent::Large(h) if h.is_dirty() => {
            Some(tab.rel_path.clone())
        }
        _ => None,
    })
}

/// Decide whether closing a project window should show IntelliJ IDEA's Confirm Exit dialog.
///
/// Only prompts when the window currently has an open project, it is the last live project
/// window, `confirm_before_exit` is enabled, and the user has not already confirmed exit.
pub(crate) fn should_prompt_confirm_exit(
    has_valid_repo: bool,
    confirm_before_exit: bool,
    allow_close_without_confirm: bool,
    live_project_windows: usize,
) -> bool {
    has_valid_repo
        && confirm_before_exit
        && !allow_close_without_confirm
        && live_project_windows <= 1
}

pub struct GraftWindow {
    pub(crate) own_window_id: WindowId,
    pub(crate) allow_close_without_confirm: bool,
    pub(crate) repo_root: PathBuf,
    pub(crate) has_valid_repo: bool,
    pub(crate) repo_generation: u64,
    pub(crate) open_repo_error: Option<String>,
    pub(crate) settings_path: PathBuf,
    pub(crate) state_path: PathBuf,
    pub(crate) settings: AppSettings,
    pub(crate) state: AppState,
    pub(crate) shell: ShellState,
    pub(crate) workbench: WorkbenchState,
    pub(crate) pool: GitReadPool,
    pub(crate) bg_rt: Arc<tokio::runtime::Runtime>,
    pub(crate) is_loading: bool,
    pub(crate) reload_pending: bool,
    pub(crate) commit_log_paging: crate::window_state::CommitLogPagingState,
    pub(crate) commit_log_filter: crate::window_state::CommitLogFilterState,
    pub(crate) active_toast: Option<ToastNotification>,
    pub(crate) toast_seq: u64,
    pub(crate) context_menu: Option<ActiveContextMenu>,
    pub(crate) status_message: String,

    // Selection & Diff / Commit Inspection state
    pub(crate) commit_selection: crate::window_state::CommitSelectionState,
    pub(crate) selected_file_path: Option<String>,
    pub(crate) diff_opts: crate::window_state::DiffViewOptionsState,
    pub(crate) diff_viewport: crate::window_state::DiffViewportState,
    pub(crate) diff_data: crate::window_state::DiffContentState,
    pub(crate) file_viewer_scroll_handle: UniformListScrollHandle,
    pub(crate) welcome: crate::window_state::WelcomeState,
    pub(crate) repo_data: crate::window_state::RepoDataState,
    pub(crate) modals: crate::window_state::ModalsState,
    pub(crate) commit_details_ui: crate::window_state::CommitDetailsUiState,
    pub(crate) push_split_drag: Option<(f32, f32)>,
    /// Saved `(left_panel, right_panel)` state for double-clicking an editor tab to hide/restore side docks.
    pub(crate) saved_side_panels: Option<(Option<ToolPanel>, Option<RightPanel>)>,
    /// Debounced Git Blame hover popover state.
    pub(crate) blame_hover: crate::window_state::BlameHoverState,

    pub(crate) windows: crate::window_state::WindowHandlesState,
    pub(crate) center_tabs: crate::window_state::CenterTabsState,
    pub(crate) terminal_launcher: crate::window_state::TerminalLauncherState,
    pub(crate) project_tree: crate::window_state::ProjectTreeState,
    pub(crate) file_find: crate::window_state::FileViewerFindState,
    pub(crate) last_window_title: String,
    pub(crate) last_active_view_label: String,

    // Tree collapse toggles (Branches & Commit Tree)
    pub(crate) branches_tree: crate::window_state::BranchesTreeState,
    pub(crate) changes_tree: crate::window_state::ChangesTreeState,
    pub(crate) commit_composer: crate::window_state::CommitComposerState,

    // Agents / Console / Reflog state
    pub(crate) agents: crate::window_state::AgentRuntimeState,

    // 3-Way Merge state
    pub(crate) merge: crate::window_state::MergeState,

    // Center File Editor state (click-to-edit + save)
    pub(crate) file_editor: crate::window_state::FileEditorState,

    // Side-by-Side Diff right-pane inline editor state
    pub(crate) diff_right_editor: crate::window_state::DiffRightEditorState,

    // Native Markdown preview, split view, and GPU-evicting image cache
    pub(crate) markdown_previews: HashMap<String, crate::views::markdown::MarkdownPreviewState>,
    pub(crate) markdown_image_cache:
        std::cell::RefCell<crate::views::markdown::images::MarkdownImageCache>,
    pub(crate) markdown_reparse_seq: u64,

    // Overlays, modals & welcome navigation
    pub(crate) project_picker: crate::window_state::ProjectPickerState,
    pub(crate) branch_picker: crate::window_state::BranchPickerState,
    pub(crate) palette: crate::window_state::PaletteOverlayState,
    pub(crate) settings_overlay: crate::window_state::SettingsOverlayState,
    pub(crate) diagnostics: crate::window_state::DiagnosticsState,
    pub(crate) update_state: AppUpdateState,

    // Focus, keyboard & text input entities
    pub(crate) focus_handle: FocusHandle,
    pub(crate) double_shift: DoubleShiftTracker,
    pub(crate) last_shift_down: bool,
    pub(crate) worktree_inputs: crate::window_state::WorktreeInputsState,

    // Isolated GPUI child view entities (pane-local repaints never invalidate GraftWindow)
    pub(crate) commit_log_view: Entity<crate::views::commit_log::CommitLogView>,
    pub(crate) diff_viewer_pane: Entity<crate::views::diff::DiffViewerPane>,
    pub(crate) diff_only_viewer_pane: Entity<crate::views::diff::DiffViewerPane>,
    pub(crate) file_editor_pane: Entity<crate::views::project_files::FileEditorPane>,

    // Event-driven filesystem watcher (zero idle polling)
    pub(crate) fs_watcher: crate::window_state::FsWatcherState,
    pub(crate) _subscriptions: Vec<Subscription>,
}

impl GraftWindow {
    pub fn new(
        repo_root: Option<PathBuf>,
        settings_path: PathBuf,
        state_path: PathBuf,
        settings: AppSettings,
        mut state: AppState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let has_valid_repo = repo_root.is_some();
        let repo_root = repo_root.unwrap_or_default();
        if has_valid_repo {
            state.record_recent_repo(&repo_root);
            let _ = save_json_atomic(&state_path, &state);
        }
        let focus_handle = cx.focus_handle();
        let commit_placeholder = translate("changes.commit_placeholder");
        let palette_placeholder = translate("palette.search_placeholder");
        let picker_placeholder = translate("toolbar.picker_search");
        let wt_placeholder = translate("worktree.branch_placeholder");
        let agent_placeholder = translate("agent.input_placeholder");
        let log_filter_placeholder = translate("commit_log.filter_placeholder");
        let settings_search_placeholder = translate("settings.search_placeholder");
        let welcome_search_placeholder = translate("welcome.search_recent");
        let template_val = settings.worktree_path_template.clone();

        let commit_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(commit_placeholder)
                .rows(3)
        });
        let palette_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(palette_placeholder));
        let branch_picker_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(picker_placeholder));
        let branches_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(translate("branches.search_placeholder"))
        });
        let worktree_branch_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(wt_placeholder));
        let worktree_template_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(template_val, window, cx);
            input
        });
        let agent_input = cx.new(|cx| InputState::new(window, cx).placeholder(agent_placeholder));
        let commit_log_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(log_filter_placeholder));
        let settings_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(settings_search_placeholder));
        let welcome_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(welcome_search_placeholder));
        let file_viewer_find_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(translate("file_viewer.find_placeholder"))
        });
        let file_viewer_replace_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(translate("file_viewer.replace_placeholder"))
        });
        let file_viewer_goto_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(translate("file_viewer.goto_placeholder"))
        });
        let prompt_input = cx.new(|cx| InputState::new(window, cx));
        let commit_author_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(translate("changes.opt_author_placeholder"))
        });

        let prompt_sub = cx.subscribe(
            &prompt_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_pending_prompt(cx);
                }
            },
        );
        let commit_author_sub = cx.subscribe(
            &commit_author_input,
            |_this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );

        let palette_sub = cx.subscribe(
            &palette_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.palette.query = input.read(cx).value().to_string();
                    this.palette.selected_idx = 0;
                    cx.notify();
                }
            },
        );
        let picker_sub = cx.subscribe(
            &branch_picker_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.branch_picker.query = input.read(cx).value().to_string();
                    this.branch_picker.selected_idx = 0;
                    cx.notify();
                }
            },
        );
        let branches_search_sub = cx.subscribe(
            &branches_search_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.branches_tree.search_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let template_sub = cx.subscribe(
            &worktree_template_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let val = input.read(cx).value().to_string();
                    if this.settings_overlay.open {
                        if let Some(draft) = this.settings_overlay.draft.as_mut() {
                            draft.worktree_path_template = val;
                        }
                    } else {
                        this.settings.worktree_path_template = val;
                        let _ = save_json_atomic(&this.settings_path, &this.settings);
                    }
                    cx.notify();
                }
            },
        );
        let log_filter_sub = cx.subscribe(
            &commit_log_filter_input,
            |this: &mut Self, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.commit_log_filter.query = input.read(cx).value().to_string();
                    this.notify_commit_log(cx);
                }
                InputEvent::PressEnter { .. } => {
                    let q = input.read(cx).value().to_string();
                    this.commit_log_filter.query = q.clone();
                    this.record_log_search_query(&q);
                    this.commit_log_filter.search_history_open = false;
                    this.notify_commit_log(cx);
                }
                _ => {}
            },
        );
        let settings_search_sub = cx.subscribe(
            &settings_search_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.settings_overlay.search_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let file_viewer_find_sub = cx.subscribe(
            &file_viewer_find_input,
            |this: &mut Self, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.file_find.query = input.read(cx).value().to_string();
                    this.file_find.match_idx = 0;
                    if let CenterTab::File(ref active_path) = this.center_tabs.active
                        && graft_markdown::is_markdown_path(active_path)
                        && this.state.markdown_view_mode
                            == crate::views::markdown::MarkdownViewMode::Preview
                    {
                        let q = this.file_find.query.clone();
                        if let Some(st) = this.markdown_previews.get_mut(active_path) {
                            st.update_search(&q);
                        }
                    } else {
                        this.sync_file_viewer_find_selection(cx);
                    }
                    this.notify_file_editor(cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.step_file_viewer_find(1, cx);
                    this.notify_file_editor(cx);
                }
                _ => {}
            },
        );
        let file_viewer_replace_sub = cx.subscribe_in(
            &file_viewer_replace_input,
            window,
            |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.file_find.replace_query = input.read(cx).value().to_string();
                    this.notify_file_editor(cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.replace_in_active_file(false, window, cx);
                }
                _ => {}
            },
        );
        let file_viewer_goto_sub = cx.subscribe_in(
            &file_viewer_goto_input,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_file_viewer_goto(window, cx);
                }
            },
        );
        let welcome_search_sub = cx.subscribe(
            &welcome_search_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.welcome.search_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );

        let mut shell = ShellState::default();
        shell.set_compact_density(settings.compact_density);
        shell.set_left_dock_width(state.left_dock_width_px);
        shell.set_right_dock_width(state.right_dock_width_px);
        shell.set_bottom_dock_height(state.bottom_dock_height_px);
        if settings.git_log_placement_bottom {
            shell.set_git_log_placement(GitLogPlacement::BottomDock);
        }

        let bg_rt = shared_bg_runtime();
        let auto_refresh_flag = Arc::new(AtomicBool::new(settings.auto_refresh));
        let (fs_tx, mut fs_rx) = mpsc::unbounded_channel::<FsWatchKind>();
        let fs_watcher = if has_valid_repo {
            Self::start_fs_watcher(
                &repo_root,
                &repo_root,
                fs_tx.clone(),
                Arc::clone(&auto_refresh_flag),
            )
        } else {
            None
        };

        // Event-driven filesystem watcher consumer (parks at 0% CPU when idle).
        cx.spawn(async move |this, cx| {
            while let Some(first_kind) = fs_rx.recv().await {
                let mut needs_full_reload = first_kind == FsWatchKind::GitMeta;
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                while let Ok(more_kind) = fs_rx.try_recv() {
                    if more_kind == FsWatchKind::GitMeta {
                        needs_full_reload = true;
                    }
                }
                let alive = this.update(cx, |this, cx| {
                    if !this.has_valid_repo || !this.settings.auto_refresh || this.is_loading {
                        return;
                    }
                    if needs_full_reload {
                        this.reload_repo_with_source("fs_watcher", cx);
                    } else {
                        this.reload_active_worktree_status(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Event-driven agent/terminal stream consumer: drains immediately for zero typing latency,
        // then coalesces sustained bursts at ~60fps (16ms) to prevent CPU/GPU redraw storms.
        let (agent_wake_tx, mut agent_wake_rx) = mpsc::unbounded_channel::<String>();
        cx.spawn(async move |this, cx| {
            while let Some(first_id) = agent_wake_rx.recv().await {
                let mut ids = vec![first_id];
                while let Ok(more) = agent_wake_rx.try_recv() {
                    if !ids.contains(&more) {
                        ids.push(more);
                    }
                }
                let alive = this.update(cx, |this, cx| {
                    this.drain_agent_events(&ids, cx);
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();

        let host_entity = cx.entity();
        let commit_log_view =
            cx.new(|cx| crate::views::commit_log::CommitLogView::new(host_entity.clone(), cx));
        let diff_viewer_pane =
            cx.new(|cx| crate::views::diff::DiffViewerPane::new(host_entity.clone(), true, cx));
        let diff_only_viewer_pane =
            cx.new(|cx| crate::views::diff::DiffViewerPane::new(host_entity.clone(), false, cx));
        let file_editor_pane =
            cx.new(|cx| crate::views::project_files::FileEditorPane::new(host_entity, cx));

        let own_window_id = window.window_handle().window_id();
        register_project_window(window.window_handle(), cx.entity().downgrade(), cx);

        let initial_log_search_history = state.log_search_history.clone();
        let initial_diff_split_ratio = state.diff_split_ratio();
        let mut view = Self {
            own_window_id,
            allow_close_without_confirm: false,
            repo_root,
            has_valid_repo,
            repo_generation: 0,
            open_repo_error: None,
            settings_path,
            state_path,
            settings,
            state,
            shell,
            workbench: WorkbenchState::default(),
            pool: GitReadPool::default(),
            bg_rt,
            is_loading: false,
            reload_pending: false,
            commit_log_paging: crate::window_state::CommitLogPagingState::default(),
            commit_log_filter: crate::window_state::CommitLogFilterState::new(
                commit_log_filter_input,
                initial_log_search_history,
            ),
            active_toast: None,
            toast_seq: 0,
            context_menu: None,
            status_message: if has_valid_repo {
                "Ready".to_string()
            } else {
                translate("project.no_repo")
            },
            commit_selection: crate::window_state::CommitSelectionState::default(),
            selected_file_path: None,
            diff_opts: crate::window_state::DiffViewOptionsState::default(),
            diff_viewport: crate::window_state::DiffViewportState::new(initial_diff_split_ratio),
            diff_data: crate::window_state::DiffContentState::default(),
            file_viewer_scroll_handle: UniformListScrollHandle::new(),
            welcome: crate::window_state::WelcomeState::new(welcome_search_input),
            repo_data: crate::window_state::RepoDataState::default(),
            modals: crate::window_state::ModalsState::new(prompt_input),
            commit_details_ui: crate::window_state::CommitDetailsUiState::default(),
            push_split_drag: None,
            saved_side_panels: None,
            blame_hover: crate::window_state::BlameHoverState::default(),

            windows: crate::window_state::WindowHandlesState::new(Some(window.window_handle())),
            center_tabs: crate::window_state::CenterTabsState::default(),
            terminal_launcher: crate::window_state::TerminalLauncherState::default(),
            project_tree: crate::window_state::ProjectTreeState::default(),
            file_find: crate::window_state::FileViewerFindState::new(
                file_viewer_find_input,
                file_viewer_replace_input,
                file_viewer_goto_input,
            ),
            last_window_title: String::new(),
            last_active_view_label: String::new(),
            branches_tree: crate::window_state::BranchesTreeState::new(branches_search_input),
            changes_tree: crate::window_state::ChangesTreeState::default(),
            commit_composer: crate::window_state::CommitComposerState::new(
                commit_input,
                commit_author_input,
            ),
            agents: crate::window_state::AgentRuntimeState::new(
                agent_wake_tx,
                graft_agent_manager::presets::detect_installed_presets(),
                Arc::new(graft_agent_manager::runtime::LocalProcessRuntime::new()),
                agent_input,
            ),
            merge: crate::window_state::MergeState::default(),
            file_editor: crate::window_state::FileEditorState::default(),
            diff_right_editor: crate::window_state::DiffRightEditorState::default(),
            markdown_previews: HashMap::new(),
            markdown_image_cache: std::cell::RefCell::new(
                crate::views::markdown::images::MarkdownImageCache::default(),
            ),
            markdown_reparse_seq: 0,
            project_picker: crate::window_state::ProjectPickerState::default(),
            branch_picker: crate::window_state::BranchPickerState::new(branch_picker_input),
            palette: crate::window_state::PaletteOverlayState::new(palette_input),
            settings_overlay: crate::window_state::SettingsOverlayState::new(settings_search_input),
            diagnostics: crate::window_state::DiagnosticsState::default(),
            update_state: AppUpdateState::Idle,
            focus_handle,
            double_shift: DoubleShiftTracker::default(),
            last_shift_down: false,
            worktree_inputs: crate::window_state::WorktreeInputsState::new(
                worktree_branch_input,
                worktree_template_input,
            ),
            commit_log_view,
            diff_viewer_pane,
            diff_only_viewer_pane,
            file_editor_pane,
            fs_watcher: crate::window_state::FsWatcherState::new(
                auto_refresh_flag,
                fs_tx,
                fs_watcher,
            ),
            _subscriptions: vec![
                palette_sub,
                picker_sub,
                branches_search_sub,
                template_sub,
                log_filter_sub,
                settings_search_sub,
                welcome_search_sub,
                file_viewer_find_sub,
                file_viewer_replace_sub,
                file_viewer_goto_sub,
                prompt_sub,
                commit_author_sub,
            ],
        };
        let activation_sub = cx.observe_window_activation(window, |this, window, _cx| {
            if !window.is_window_active() {
                this.trim_background_window_caches();
            }
        });
        view._subscriptions.push(activation_sub);
        let weak_for_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            let Some(entity) = weak_for_close.upgrade() else {
                return true;
            };
            let (already_quitting, live_project_windows) = cx
                .try_global::<ProjectWindowsRegistry>()
                .map(|reg| {
                    let count = reg
                        .windows
                        .iter()
                        .filter(|(_, _, w)| w.upgrade().is_some_and(|e| e.read(cx).has_valid_repo))
                        .count();
                    (reg.quitting, count)
                })
                .unwrap_or((false, 1));
            if already_quitting {
                return true;
            }
            entity.update(cx, |this, cx| {
                this.handle_window_should_close(live_project_windows, cx)
            })
        });
        apply_intui_typography(
            view.settings.ui_zoom_percent,
            view.settings.ui_font_size_px,
            &view.settings.ui_font_family,
            view.settings.editor_font_size_px,
            &view.settings.editor_font_family,
            Some(window),
            cx,
        );
        view.refresh_recent_repo_meta(cx);
        if !has_valid_repo
            && let Some(last) = view.state.last_repo_path.clone()
            && !ops::probe_repo_fast(Path::new(&last)).is_git_repo
        {
            view.open_repo_error =
                Some(format!("{}: {last}", translate("project.missing_redirect")));
        }
        if has_valid_repo {
            view.reload_repo(cx);
        }
        if view.settings.auto_check_updates {
            view.check_for_updates(true, cx);
        }
        #[cfg(target_os = "windows")]
        if let Some(update_err) = graft_updater::take_windows_update_failure() {
            tracing::warn!(error = %update_err, "previous Windows restart-to-update failed");
            view.push_toast(translate("updater.failed_toast"), update_err, true, cx);
        }
        // Probe bundled/installed `herdr-core` asynchronously so startup stays instant even when
        // `hc.exe` is present but its daemon is not running yet.
        let probe_rt = view.bg_rt.clone();
        cx.spawn(async move |this, cx| {
            let probed = run_bg(&probe_rt, async move {
                tokio::task::spawn_blocking(|| {
                    use graft_agent_manager::runtime::AgentRuntime as _;
                    let herdr = graft_agent_manager::herdr::HerdrCoreRuntime::discover();
                    if matches!(
                        herdr.health(),
                        graft_agent_manager::runtime::RuntimeHealth::Available {
                            daemon_running: true,
                            ..
                        }
                    ) {
                        Some(Arc::new(herdr) as Arc<dyn graft_agent_manager::runtime::AgentRuntime>)
                    } else {
                        None
                    }
                })
                .await
                .ok()
                .flatten()
            })
            .await;
            if let Ok(Some(runtime)) = probed {
                let _ = this.update(cx, |this, cx| {
                    this.agents.herdr_runtime = runtime;
                    this.reattach_herdr_sessions(cx);
                    cx.notify();
                });
            }
        })
        .detach();
        view
    }

    fn start_fs_watcher(
        repo_root: &Path,
        active_wt: &Path,
        tx: UnboundedSender<FsWatchKind>,
        enabled: Arc<AtomicBool>,
    ) -> Option<RecommendedWatcher> {
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if !enabled.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(event) = res {
                let mut saw_interesting = false;
                let mut saw_git_meta = false;
                for p in &event.paths {
                    if should_ignore_watch_path(p) {
                        continue;
                    }
                    saw_interesting = true;
                    if graft_git_core::watch::is_git_meta_watch_path(p) {
                        saw_git_meta = true;
                    }
                }
                if saw_interesting {
                    let kind = if saw_git_meta {
                        FsWatchKind::GitMeta
                    } else {
                        FsWatchKind::WorkingTree
                    };
                    let _ = tx.send(kind);
                }
            }
        })
        .ok()?;
        for dir in watched_directories(repo_root, active_wt) {
            let _ = watcher.watch(&dir, RecursiveMode::Recursive);
        }
        Some(watcher)
    }

    pub(crate) fn retarget_fs_watcher(&mut self) {
        if !self.has_valid_repo {
            self.fs_watcher.watcher = None;
            return;
        }
        let active_wt = self.active_repo_path();
        self.fs_watcher.watcher = Self::start_fs_watcher(
            &self.repo_root,
            &active_wt,
            self.fs_watcher.tx.clone(),
            Arc::clone(&self.fs_watcher.auto_refresh_flag),
        );
    }

    pub(crate) fn switch_worktree_index(&mut self, idx: usize, cx: &mut Context<Self>) -> bool {
        if !self.workbench.switch_worktree(idx) {
            return false;
        }
        crate::logging::record_breadcrumb(format!("switch_worktree idx={idx}"));
        self.retarget_fs_watcher();
        self.sync_status_after_worktree_change();
        self.persist_state();
        self.reload_active_worktree_status(cx);
        true
    }

    pub(crate) fn active_repo_path(&self) -> PathBuf {
        self.workbench
            .active_worktree()
            .map(|w| w.path.clone())
            .unwrap_or_else(|| self.repo_root.clone())
    }

    pub(crate) fn current_platform() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOS
        } else {
            Platform::Windows
        }
    }

    pub(crate) fn any_text_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.commit_composer
            .input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            || self
                .commit_composer
                .author_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .palette
                .input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .branch_picker
                .input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .branches_tree
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .worktree_inputs
                .branch_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .worktree_inputs
                .template_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .agents
                .input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .commit_log_filter
                .input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .settings_overlay
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .file_find
                .find_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .file_find
                .replace_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .file_find
                .goto_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .welcome
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .merge
                .editor
                .as_ref()
                .is_some_and(|ed| ed.read(cx).focus_handle(cx).is_focused(window))
            || self
                .file_editor
                .editor
                .as_ref()
                .is_some_and(|ed| ed.read(cx).focus_handle(cx).is_focused(window))
            || self
                .diff_right_editor
                .editor
                .as_ref()
                .is_some_and(|ed| ed.read(cx).focus_handle(cx).is_focused(window))
            || self
                .center_tabs
                .terminals
                .iter()
                .any(|tab| tab.view.read(cx).focus_handle.is_focused(window))
    }

    pub(crate) fn record_console_log(&mut self, command: String, output: String, ok: bool) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if self.repo_data.console_logs.len() >= MAX_CONSOLE_ENTRIES {
            self.repo_data.console_logs.pop_front();
        }
        self.repo_data.console_logs.push_back(GitCommandLogEntry {
            timestamp_secs: ts,
            command,
            output,
            ok,
        });
    }

    pub(crate) fn persist_state(&mut self) {
        if self.has_valid_repo {
            self.state.last_repo_path = Some(self.repo_root.display().to_string());
            self.state.active_worktree_path = self
                .workbench
                .active_worktree()
                .map(|w| w.path.display().to_string());
        } else {
            self.state.active_worktree_path = None;
        }
        self.state.left_dock_width_px = self.shell.docks.left_width_px;
        self.state.right_dock_width_px = self.shell.docks.right_width_px;
        self.state.bottom_dock_height_px = self.shell.docks.bottom_height_px;
        self.state.log_search_history = self.commit_log_filter.search_history.clone();
        self.state
            .set_diff_split_ratio(self.diff_viewport.split_ratio);
        let _ = save_json_atomic(&self.state_path, &self.state);
    }

    pub(crate) fn record_log_search_query(&mut self, query: &str) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        self.state.record_log_search_history(trimmed);
        self.commit_log_filter.search_history = self.state.log_search_history.clone();
        self.persist_state();
    }

    /// Refresh status bar counters without invalidating Commit panel / Project tree Git caches.
    pub(crate) fn sync_status_bar(&mut self) {
        let counts = summarize_agents(&self.workbench.agents);
        self.shell.status.active_branch = self
            .workbench
            .active_worktree()
            .and_then(|w| w.branch.clone());
        self.shell.status.worktree_count = self
            .workbench
            .worktrees
            .iter()
            .filter(|wt| !wt.is_main)
            .count();
        self.shell.status.dirty_files = self
            .workbench
            .active_context()
            .map(|c| count_dirty_status_entries(&c.status_entries))
            .unwrap_or(0);
        self.shell.status.blocked_agents = counts.blocked;
        self.shell.status.done_agents = counts.done;
        self.sync_observability_counters();
    }

    /// Push lightweight lock-free runtime counts & memory attribution into `graft-observability`.
    pub(crate) fn sync_observability_counters(&self) {
        let open_windows = OPEN_PROJECT_WINDOW_COUNT.load(Ordering::Relaxed).max(1) as u32
            + u32::from(self.windows.diff.is_some())
            + self.windows.dialogs.len() as u32;
        graft_observability::set_open_windows(open_windows);
        graft_observability::set_active_ptys(
            (self.center_tabs.terminals.len() + self.agents.handles.len()) as u32,
        );
        let status_entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.len())
            .unwrap_or(0) as u32;
        let project_dir_entries: usize = self.project_tree.dir_cache.values().map(Vec::len).sum();
        graft_observability::set_memory_attribution(
            graft_observability::schema::MemoryAttribution {
                commits: self.workbench.commits.len() as u32,
                status_entries,
                changes_cache_kb: (self.changes_tree.flat_cache.estimated_heap_bytes() / 1024)
                    as u32,
                diff_tabs: self.center_tabs.diffs.len() as u32,
                file_tabs: self.center_tabs.files.len() as u32,
                project_dir_entries: project_dir_entries as u32,
            },
        );
    }

    /// Refresh Commit panel caches, project Git tint cache, and status bar after worktree Git status changes.
    pub(crate) fn sync_status_after_worktree_change(&mut self) {
        self.changes_tree.status_rev = self.changes_tree.status_rev.wrapping_add(1);
        self.sync_commit_checked_paths();
        self.rebuild_project_git_tint_cache();
        self.sync_status_bar();
    }

    pub(crate) fn sync_commit_checked_paths(&mut self) {
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);
        sync_commit_checked_set(
            &mut self.changes_tree.checked_paths,
            &mut self.changes_tree.known_status_paths,
            entries,
        );
    }

    /// Ensure `self.changes_tree.flat_cache` is synchronized with current status, tree/group state,
    /// and Speed Search query. `O(1)` no-op on scroll, hover, focus, checkbox toggle, or typing.
    pub(crate) fn ensure_changes_flat_cache(&mut self) {
        let pane_id = ActivePane::LeftDock(ToolPanel::Commit);
        let speed_query = if self.shell.speed_search.is_active_for(pane_id) {
            Some(self.shell.speed_search.query.clone())
        } else {
            None
        };
        let key = crate::views::changes::ChangesCacheKey {
            status_rev: self.changes_tree.status_rev,
            tree_mode: self.state.changes_tree_view,
            show_ignored: self.state.changes_show_ignored,
            changes_expanded: self.changes_tree.changes_group_expanded,
            unversioned_expanded: self.changes_tree.unversioned_group_expanded,
            ignored_expanded: self.changes_tree.ignored_group_expanded,
            collapsed_dirs_rev: self.changes_tree.collapsed_dirs_rev,
            speed_query,
        };
        if self.changes_tree.cache_key.as_ref() == Some(&key) {
            return;
        }
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);
        let t_cache = std::time::Instant::now();
        let cache = crate::views::changes::build_changes_flat_cache(
            entries,
            key.tree_mode,
            key.show_ignored,
            key.changes_expanded,
            key.unversioned_expanded,
            key.ignored_expanded,
            &self.changes_tree.collapsed_dirs,
            key.speed_query.as_deref(),
        );
        graft_observability::record_op(
            graft_observability::schema::OpCategory::Interaction,
            "build_changes_flat_cache",
            t_cache.elapsed().as_millis() as u64,
            true,
            Some(entries.len() as u64),
        );
        self.changes_tree.flat_cache = Arc::new(cache);
        self.changes_tree.cache_key = Some(key);
        self.sync_observability_counters();
    }

    /// Collect checked paths lazily on user click (zero per-frame allocations).
    pub(crate) fn checked_paths_for_shelve(&self) -> Vec<String> {
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);
        entries
            .iter()
            .filter(|e| {
                self.changes_tree.checked_paths.contains(&e.path)
                    && e.staged != Some(ChangeKind::Conflicted)
                    && e.unstaged != Some(ChangeKind::Ignored)
            })
            .map(|e| e.path.clone())
            .collect()
    }

    /// Toggle a single file in the in-memory IDEA Commit selection without invoking `git add`.
    pub(crate) fn toggle_commit_file_checked(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.changes_tree.checked_paths.remove(&path) {
            self.changes_tree.checked_paths.insert(path);
        }
        cx.notify();
    }

    /// Set a batch of files checked or unchecked in the in-memory IDEA Commit selection without invoking `git add`.
    pub(crate) fn set_commit_paths_checked(
        &mut self,
        paths: Vec<String>,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        if checked {
            for p in paths {
                self.changes_tree.checked_paths.insert(p);
            }
        } else {
            for p in paths {
                self.changes_tree.checked_paths.remove(&p);
            }
        }
        cx.notify();
    }

    pub(crate) fn rebuild_project_git_tint_cache(&mut self) {
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);
        let t_tint = std::time::Instant::now();
        let (files, dirs) = crate::views::project_files::build_git_status_kind_maps(entries);
        graft_observability::record_op(
            graft_observability::schema::OpCategory::Interaction,
            "rebuild_project_git_tint_cache",
            t_tint.elapsed().as_millis() as u64,
            true,
            Some(entries.len() as u64),
        );
        self.project_tree.git_tint_files = files;
        self.project_tree.git_tint_dirs = dirs;
    }

    pub(crate) fn rebuild_project_flat_rows(&mut self) {
        self.project_tree.flat_rows.clear();
        if self.project_tree.root_expanded {
            crate::views::project_files::flatten_project_tree(
                &self.project_tree.dir_cache,
                &self.project_tree.expanded_dirs,
                &self.project_tree.loading_dirs,
                "",
                1,
                None,
                &mut self.project_tree.flat_rows,
            );
        }
    }

    pub(crate) fn persist_settings(&self) {
        let _ = save_json_atomic(&self.settings_path, &self.settings);
    }

    pub(crate) fn updates_dir(&self) -> PathBuf {
        self.settings_path
            .parent()
            .map(|p| p.join("updates"))
            .unwrap_or_else(|| std::env::temp_dir().join("graft-updates"))
    }

    /// Check GitHub Releases (`latest.json`) asynchronously for a newer Graft version.
    /// When `silent` is true (startup check), network errors fail quietly without nagging.
    pub(crate) fn check_for_updates(&mut self, silent: bool, cx: &mut Context<Self>) {
        if matches!(
            self.update_state,
            AppUpdateState::Checking | AppUpdateState::Downloading { .. }
        ) {
            return;
        }
        if let Ok(exe_path) = std::env::current_exe()
            && graft_updater::is_managed_by_package_manager(&exe_path)
        {
            self.update_state = AppUpdateState::ManagedByPackageManager;
            cx.notify();
            return;
        }
        self.update_state = AppUpdateState::Checking;
        cx.notify();

        let dest_dir = self.updates_dir();
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let outcome = run_bg(&bg_rt, async move {
                let manifest =
                    graft_updater::fetch_release_manifest(graft_updater::DEFAULT_MANIFEST_URL)
                        .await?;
                let exe_path = std::env::current_exe().unwrap_or_default();
                let keys = graft_updater::preferred_platform_keys(&exe_path);
                let decision = graft_updater::select_update_asset_for_keys(
                    &manifest,
                    env!("CARGO_PKG_VERSION"),
                    &exe_path,
                    &keys,
                )?;
                let cached_path = match &decision {
                    graft_updater::UpdateDecision::UpdateAvailable(asset) => {
                        graft_updater::find_cached_verified_asset(asset, &dest_dir)
                    }
                    _ => None,
                };
                Ok::<_, anyhow::Error>((manifest.version, decision, cached_path))
            })
            .await;

            let _ = this.update(cx, |view, cx| {
                match outcome {
                    Ok(Ok((
                        version,
                        graft_updater::UpdateDecision::UpdateAvailable(asset),
                        cached_path,
                    ))) => {
                        if let Some(path) = cached_path {
                            view.update_state = AppUpdateState::Downloaded { version, path };
                        } else {
                            view.update_state = AppUpdateState::Available { version, asset };
                        }
                    }
                    Ok(Ok((_, graft_updater::UpdateDecision::DisabledByPackageManager, _))) => {
                        view.update_state = AppUpdateState::ManagedByPackageManager;
                    }
                    Ok(Ok((_, graft_updater::UpdateDecision::UpToDate, _))) => {
                        view.update_state = AppUpdateState::UpToDate;
                    }
                    Ok(Err(err)) => {
                        if silent {
                            view.update_state = AppUpdateState::Idle;
                        } else {
                            let msg = err.to_string();
                            view.update_state = AppUpdateState::Failed(msg.clone());
                            view.push_toast(translate("updater.failed_toast"), msg, true, cx);
                        }
                    }
                    Err(err) => {
                        if silent {
                            view.update_state = AppUpdateState::Idle;
                        } else {
                            let msg = err.to_string();
                            view.update_state = AppUpdateState::Failed(msg.clone());
                            view.push_toast(translate("updater.failed_toast"), msg, true, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Download and SHA-256 verify the available release archive into the OS update directory.
    pub(crate) fn download_available_update(&mut self, cx: &mut Context<Self>) {
        let AppUpdateState::Available { version, asset } = self.update_state.clone() else {
            return;
        };
        self.update_state = AppUpdateState::Downloading {
            version: version.clone(),
        };
        cx.notify();

        let dest_dir = self.updates_dir();
        let bg_rt = Arc::clone(&self.bg_rt);
        let ver_bg = version.clone();
        cx.spawn(async move |this, cx| {
            let result = run_bg(&bg_rt, async move {
                graft_updater::download_and_verify_asset(&asset, &dest_dir).await
            })
            .await;

            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(Ok(path)) => {
                        view.update_state = AppUpdateState::Downloaded {
                            version: ver_bg.clone(),
                            path,
                        };
                        let toast_msg =
                            translate("updater.verified_toast").replace("{version}", &ver_bg);
                        view.push_toast(translate("settings.updates"), toast_msg, false, cx);
                    }
                    Ok(Err(err)) => {
                        let msg = err.to_string();
                        view.update_state = AppUpdateState::Failed(msg.clone());
                        view.push_toast(translate("updater.failed_toast"), msg, true, cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        view.update_state = AppUpdateState::Failed(msg.clone());
                        view.push_toast(translate("updater.failed_toast"), msg, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Apply the verified downloaded update on Windows (restart to complete automatically)
    /// or reveal the archive in the native OS file manager on other platforms.
    pub(crate) fn open_downloaded_update(&mut self, cx: &mut Context<Self>) {
        let AppUpdateState::Downloaded { path, .. } = &self.update_state else {
            return;
        };
        let path = path.clone();
        #[cfg(target_os = "windows")]
        {
            if let Ok(current_exe) = std::env::current_exe() {
                match graft_updater::launch_windows_update_and_restart(
                    &path,
                    &current_exe,
                    std::process::id(),
                ) {
                    Ok(()) => {
                        for handle in cx.windows() {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                        cx.quit();
                        return;
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "Windows restart-to-update failed");
                        self.push_toast(
                            translate("updater.failed_toast"),
                            err.to_string(),
                            true,
                            cx,
                        );
                    }
                }
            }
            use std::os::windows::process::CommandExt;
            let display = path.display().to_string();
            let mut cmd = std::process::Command::new("explorer");
            if !display.contains('"') {
                cmd.raw_arg(format!("/select,\"{display}\""));
            } else if let Some(parent) = path.parent() {
                cmd.arg(parent);
            } else {
                cmd.arg(&path);
            }
            if let Err(err) = cmd.spawn() {
                self.push_toast(translate("updater.failed_toast"), err.to_string(), true, cx);
            }
            cx.notify();
        }
        #[cfg(target_os = "macos")]
        let spawn_result = std::process::Command::new("open")
            .arg("-R")
            .arg(&path)
            .spawn();
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let spawn_result: std::io::Result<std::process::Child> = Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "reveal in file manager is unsupported on this platform",
        ));
        #[cfg(not(target_os = "windows"))]
        {
            if let Err(err) = spawn_result {
                self.push_toast(translate("updater.failed_toast"), err.to_string(), true, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn reload_repo(&mut self, cx: &mut Context<Self>) {
        self.reload_repo_with_source("manual", cx);
    }

    pub(crate) fn reload_repo_with_source(&mut self, source: &'static str, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        if self.is_loading {
            self.reload_pending = true;
            return;
        }
        crate::logging::record_breadcrumb(format!("reload_repo source={source}"));
        let reload_started = std::time::Instant::now();
        self.is_loading = true;
        self.reload_pending = false;
        let req_gen = self.repo_generation;
        let repo = self.repo_root.clone();
        let active_wt = self.active_repo_path();
        let include_ignored = self.state.changes_show_ignored;
        let pool = self.pool.clone();
        let reload_diff_opts = self.diff_data.options;
        let bg_rt = Arc::clone(&self.bg_rt);
        let reload_commit_limit =
            commit_log_reload_limit(self.workbench.commits.len(), COMMIT_LOG_PAGE_SIZE);
        let stream_progressively = self.workbench.commits.is_empty();
        let active_diff_req = match &self.diff_data.source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };

        cx.spawn(async move |this, cx| {
            let repo_check = repo.clone();
            let is_git_repo = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || ops::probe_repo_fast(&repo_check).is_git_repo)
                    .await
                    .unwrap_or(false)
            })
            .await
            .unwrap_or(false);
            if !is_git_repo {
                let _ = this.update(cx, |view, cx| {
                    if view.repo_generation != req_gen {
                        return;
                    }
                    view.is_loading = false;
                    let missing = view.repo_root.display().to_string();
                    view.close_repository(cx);
                    view.open_repo_error = Some(format!(
                        "{}: {missing}",
                        translate("project.missing_redirect")
                    ));
                    view.refresh_recent_repo_meta(cx);
                    cx.notify();
                });
                return;
            }
            let (chunk_tx, mut chunk_rx) =
                mpsc::unbounded_channel::<Vec<graft_git_core::dag::CommitNode>>();
            let pool_commits = pool.clone();
            let repo_commits = repo.clone();
            let stream_task = bg_rt.spawn(async move {
                pool_commits
                    .load_commit_log_streaming(
                        &repo_commits,
                        0,
                        reload_commit_limit,
                        COMMIT_LOG_PAGE_SIZE,
                        chunk_tx,
                    )
                    .await
                    .unwrap_or(0)
            });

            let meta_result = run_bg(&bg_rt, async move {
                let wts = pool.list_worktrees(&repo).await.unwrap_or_default();
                let branches = pool.list_branches(&repo).await.unwrap_or_default();
                let status = pool
                    .read_status_with_options(&active_wt, include_ignored)
                    .await
                    .unwrap_or_default();
                let refreshed_diff = if let Some((diff_path, scope)) = active_diff_req {
                    if let Some(entry) = status.iter().find(|e| e.path == diff_path) {
                        let has_both = entry.staged.is_some() && entry.unstaged.is_some();
                        let eff_scope = if entry.staged.is_some() && entry.unstaged.is_none() {
                            DiffStagedScope::Staged
                        } else if entry.staged.is_none() && entry.unstaged.is_some() {
                            DiffStagedScope::Unstaged
                        } else {
                            scope
                        };
                        let outcome = pool
                            .load_working_diff(
                                &active_wt,
                                &diff_path,
                                eff_scope == DiffStagedScope::Staged,
                                reload_diff_opts,
                            )
                            .await
                            .ok();
                        Some(Some((diff_path, eff_scope, has_both, outcome)))
                    } else {
                        Some(None)
                    }
                } else {
                    None
                };
                (wts, branches, status, refreshed_diff)
            })
            .await
            .unwrap_or_else(|_| (Vec::new(), Vec::new(), Vec::new(), None));

            let (initial_commits, mut streamed_count) = if stream_progressively {
                match chunk_rx.recv().await {
                    Some(first_chunk) => {
                        let n = first_chunk.len();
                        (first_chunk, n)
                    }
                    None => (Vec::new(), 0),
                }
            } else {
                let mut all = Vec::with_capacity(reload_commit_limit.min(4_096));
                while let Some(chunk) = chunk_rx.recv().await {
                    all.extend(chunk);
                }
                let n = all.len();
                (all, n)
            };

            let mut aborted = false;
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    aborted = true;
                    return;
                }
                let (wts, branches, status, refreshed_diff) = meta_result;
                view.workbench.worktrees = wts;
                view.workbench.branches = branches;
                let t_dag = std::time::Instant::now();
                view.workbench.load_shared_commits(initial_commits);
                graft_observability::record_op(
                    graft_observability::schema::OpCategory::Graph,
                    "compute_dag_lanes",
                    t_dag.elapsed().as_millis() as u64,
                    true,
                    Some(view.workbench.commits.len() as u64),
                );
                if let Some(active) = view.workbench.active_worktree().map(|w| w.path.clone()) {
                    view.workbench.update_worktree_status(active, status);
                }
                if let Some(diff_update) = refreshed_diff {
                    let still_same_working_file = match (&view.diff_data.source, &diff_update) {
                        (
                            DiffSource::WorkingFile { path: cur_path, .. },
                            Some((upd_path, _, _, _)),
                        ) => cur_path == upd_path && view.commit_selection.details.is_none(),
                        (DiffSource::WorkingFile { .. }, None) => {
                            view.commit_selection.details.is_none()
                        }
                        _ => false,
                    };
                    if still_same_working_file {
                        match diff_update {
                            Some((path, scope, has_both, outcome)) => {
                                view.apply_working_diff_outcome(
                                    path, scope, has_both, outcome, None, cx,
                                );
                            }
                            None => {
                                view.diff_data.source = DiffSource::None;
                                view.diff_data.content = DiffContent::Empty;
                                view.diff_data.large_diff_meta = None;
                                view.diff_data.large_conflict_notice = None;
                                view.diff_data.syntax_cache = None;
                                view.diff_data.render_cache = None;
                                view.diff_data.blame_lines.clear();
                                view.diff_data.blame_loaded_for = None;
                            }
                        }
                    }
                }
                if view.commit_composer.panel_tab == 1 {
                    view.load_shelves(cx);
                }
                if view.commit_composer.panel_tab == 2 {
                    view.load_stashes(cx);
                }
                view.load_tags(cx);
                if view.branch_picker.open
                    || view.shell.active_left_panel == Some(ToolPanel::Branches)
                    || !view.branches_tree.submodules.is_empty()
                {
                    view.load_submodules(cx);
                }
                view.load_repo_op_and_remotes(cx);
                view.refresh_continuous_diff_after_reload(cx);
                if let CenterTab::File(active_file) = view.center_tabs.active.clone() {
                    view.load_file_tab_git_gutter(active_file, cx);
                }
                view.sync_status_after_worktree_change();
                cx.notify();
            });

            if aborted {
                drop(chunk_rx);
                stream_task.abort();
                return;
            }

            if stream_progressively {
                while let Some(chunk) = chunk_rx.recv().await {
                    streamed_count += chunk.len();
                    let mut still_valid = false;
                    let _ = this.update(cx, |view, cx| {
                        if view.repo_generation != req_gen || !view.has_valid_repo {
                            return;
                        }
                        still_valid = true;
                        let t_dag = std::time::Instant::now();
                        view.workbench.append_shared_commits(chunk);
                        graft_observability::record_op(
                            graft_observability::schema::OpCategory::Graph,
                            "compute_dag_lanes_append",
                            t_dag.elapsed().as_millis() as u64,
                            true,
                            Some(view.workbench.commits.len() as u64),
                        );
                        view.notify_commit_log(cx);
                    });
                    if !still_valid {
                        drop(chunk_rx);
                        stream_task.abort();
                        return;
                    }
                }
            }

            let total_emitted = stream_task.await.unwrap_or(streamed_count);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                view.commit_log_paging.has_more = total_emitted >= reload_commit_limit;
                view.commit_log_paging.auto_load_watermark = 0;
                view.is_loading = false;
                graft_observability::mark_first_repo_ready_now();
                let status_count = view
                    .workbench
                    .active_context()
                    .map(|c| c.status_entries.len())
                    .unwrap_or(0);
                graft_observability::record_op(
                    graft_observability::schema::OpCategory::Interaction,
                    &format!("reload_repo({source})"),
                    reload_started.elapsed().as_millis() as u64,
                    true,
                    Some((view.workbench.commits.len() + status_count) as u64),
                );
                view.sync_observability_counters();
                let linked_wt_count = view
                    .workbench
                    .worktrees
                    .iter()
                    .filter(|wt| !wt.is_main)
                    .count();
                view.status_message = format!(
                    "{} {} · {} {}",
                    view.workbench.commits.len(),
                    translate("status.commits_loaded"),
                    linked_wt_count,
                    translate("status.worktrees_loaded"),
                );
                let run_again = view.reload_pending;
                view.reload_pending = false;
                cx.notify();
                if run_again {
                    view.reload_repo(cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn load_more_commits(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo
            || self.commit_log_paging.is_loading_more
            || !self.commit_log_paging.has_more
        {
            return;
        }
        self.commit_log_paging.is_loading_more = true;
        let req_gen = self.repo_generation;
        let repo = self.repo_root.clone();
        let pool = self.pool.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let offset = self.workbench.commits.len();
        self.commit_log_paging.auto_load_watermark = offset;
        // When a branch filter is active, rendering rebuilds the filtered BFS + DAG
        // layout on every `dag_generation` bump. Batch the full page into a single
        // update instead of emitting 5 intermediate chunks of 200 commits.
        let batch_full_page = self.commit_log_filter.current_branch_only
            || self.commit_log_filter.branch_filter.is_some()
            || !self.commit_log_filter.multi_branch_filter.is_empty();
        let stream_chunk_size = if batch_full_page {
            COMMIT_LOG_PAGE_SIZE
        } else {
            COMMIT_LOG_PAGE_SIZE.min(200)
        };
        self.notify_commit_log(cx);

        cx.spawn(async move |this, cx| {
            let (chunk_tx, mut chunk_rx) =
                mpsc::unbounded_channel::<Vec<graft_git_core::dag::CommitNode>>();
            let stream_task = bg_rt.spawn(async move {
                pool.load_commit_log_streaming(
                    &repo,
                    offset,
                    COMMIT_LOG_PAGE_SIZE,
                    stream_chunk_size,
                    chunk_tx,
                )
                .await
                .unwrap_or(0)
            });

            let mut received = 0usize;
            while let Some(chunk) = chunk_rx.recv().await {
                received += chunk.len();
                let mut still_valid = false;
                let _ = this.update(cx, |view, cx| {
                    if view.repo_generation != req_gen || !view.has_valid_repo {
                        return;
                    }
                    still_valid = true;
                    view.workbench.append_shared_commits(chunk);
                    view.notify_commit_log(cx);
                });
                if !still_valid {
                    drop(chunk_rx);
                    stream_task.abort();
                    return;
                }
            }

            let total_emitted = stream_task.await.unwrap_or(received);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                view.commit_log_paging.is_loading_more = false;
                view.commit_log_paging.has_more = total_emitted >= COMMIT_LOG_PAGE_SIZE;
                view.notify_commit_log(cx);
            });
        })
        .detach();
    }

    pub(crate) fn reload_active_worktree_status(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let req_gen = self.repo_generation;
        let active_wt = self.active_repo_path();
        let include_ignored = self.state.changes_show_ignored;
        let pool = self.pool.clone();
        let reload_diff_opts = self.diff_data.options;
        let bg_rt = Arc::clone(&self.bg_rt);
        let active_diff_req = match &self.diff_data.source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };
        cx.spawn(async move |this, cx| {
            let (status, refreshed_diff) = run_bg(&bg_rt, async move {
                let status = pool
                    .read_status_with_options(&active_wt, include_ignored)
                    .await
                    .unwrap_or_default();
                let refreshed_diff = if let Some((diff_path, scope)) = active_diff_req {
                    if let Some(entry) = status.iter().find(|e| e.path == diff_path) {
                        let has_both = entry.staged.is_some() && entry.unstaged.is_some();
                        let eff_scope = if entry.staged.is_some() && entry.unstaged.is_none() {
                            DiffStagedScope::Staged
                        } else if entry.staged.is_none() && entry.unstaged.is_some() {
                            DiffStagedScope::Unstaged
                        } else {
                            scope
                        };
                        let outcome = pool
                            .load_working_diff(
                                &active_wt,
                                &diff_path,
                                eff_scope == DiffStagedScope::Staged,
                                reload_diff_opts,
                            )
                            .await
                            .ok();
                        Some(Some((diff_path, eff_scope, has_both, outcome)))
                    } else {
                        Some(None)
                    }
                } else {
                    None
                };
                (status, refreshed_diff)
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                let wt = view.active_repo_path();
                view.workbench.update_worktree_status(wt, status);
                view.sync_status_after_worktree_change();
                if let Some(diff_update) = refreshed_diff {
                    let still_same_working_file = match (&view.diff_data.source, &diff_update) {
                        (
                            DiffSource::WorkingFile { path: cur_path, .. },
                            Some((upd_path, _, _, _)),
                        ) => cur_path == upd_path && view.commit_selection.details.is_none(),
                        (DiffSource::WorkingFile { .. }, None) => {
                            view.commit_selection.details.is_none()
                        }
                        _ => false,
                    };
                    if still_same_working_file {
                        match diff_update {
                            Some((path, scope, has_both, outcome)) => {
                                view.apply_working_diff_outcome(
                                    path, scope, has_both, outcome, None, cx,
                                );
                            }
                            None => {
                                view.diff_data.source = DiffSource::None;
                                view.diff_data.content = DiffContent::Empty;
                                view.diff_data.large_diff_meta = None;
                                view.diff_data.large_conflict_notice = None;
                                view.diff_data.syntax_cache = None;
                                view.diff_data.render_cache = None;
                                view.diff_data.blame_lines.clear();
                                view.diff_data.blame_loaded_for = None;
                            }
                        }
                    }
                }
                if let CenterTab::File(active_file) = view.center_tabs.active.clone() {
                    view.load_file_tab_git_gutter(active_file, cx);
                    view.check_active_large_file_disk_sync(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn reload_reflog(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let req_gen = self.repo_generation;
        let repo = self.active_repo_path();
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let entries = run_bg(&bg_rt, async move {
                ops::read_reflog(&repo, 50).await.unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                view.repo_data.reflog_entries = entries;
                cx.notify();
            });
        })
        .detach();
    }

    #[allow(clippy::type_complexity)]
    pub(crate) fn compute_diff_payload(
        path: &str,
        old_bytes: &[u8],
        new_bytes: &[u8],
        options: DiffOptions,
    ) -> (
        DiffContent,
        Option<Arc<crate::views::diff::DiffSyntaxCache>>,
        Option<Arc<crate::views::diff::DiffRenderCache>>,
    ) {
        if is_binary_or_non_utf8(old_bytes) || is_binary_or_non_utf8(new_bytes) {
            return (DiffContent::Binary, None, None);
        }
        let old_text = String::from_utf8_lossy(old_bytes);
        let new_text = String::from_utf8_lossy(new_bytes);
        if is_git_lfs_pointer(&old_text) || is_git_lfs_pointer(&new_text) {
            return (DiffContent::LfsPointer, None, None);
        }
        let t_diff = std::time::Instant::now();
        let hunks = build_unified_hunks(&old_text, &new_text, options);
        if hunks.is_empty() {
            graft_observability::record_op(
                graft_observability::schema::OpCategory::Diff,
                "compute_diff",
                t_diff.elapsed().as_millis() as u64,
                true,
                Some((old_bytes.len() + new_bytes.len()) as u64),
            );
            (DiffContent::Empty, None, None)
        } else {
            let lang = detect_language(Path::new(path), new_text.lines().next());
            let t_syntax = std::time::Instant::now();
            let syntax = Some(Arc::new(crate::views::diff::build_diff_syntax_cache(
                &old_text, &new_text, lang,
            )));
            graft_observability::record_op(
                graft_observability::schema::OpCategory::Syntax,
                "diff_syntax_highlight",
                t_syntax.elapsed().as_millis() as u64,
                true,
                Some((old_text.lines().count() + new_text.lines().count()) as u64),
            );
            let render_cache = Some(Arc::new(crate::views::diff::DiffRenderCache::from_hunks(
                &hunks,
            )));
            graft_observability::record_op(
                graft_observability::schema::OpCategory::Diff,
                "compute_diff",
                t_diff.elapsed().as_millis() as u64,
                true,
                Some((old_bytes.len() + new_bytes.len()) as u64),
            );
            (DiffContent::Hunks(Arc::new(hunks)), syntax, render_cache)
        }
    }

    fn cache_commit_details(&mut self, oid: String, details: CommitDetails) {
        if let Some(pos) = self
            .commit_selection
            .details_cache
            .iter()
            .position(|(k, _)| k == &oid)
        {
            self.commit_selection.details_cache.remove(pos);
        }
        if self.commit_selection.details_cache.len() >= 8 {
            self.commit_selection.details_cache.pop_front();
        }
        self.commit_selection
            .details_cache
            .push_back((oid, details));
    }

    fn cache_commit_file_pair(
        &mut self,
        key: (String, Option<String>, String),
        pair: (Arc<[u8]>, Arc<[u8]>),
    ) {
        const MAX_ENTRY_BYTES: usize = 384 * 1024;
        const MAX_COMMIT_FILE_PAIR_CACHE_BYTES: usize = 1024 * 1024;
        let incoming_bytes = pair.0.len() + pair.1.len();
        // Respect the <100 MB RSS budget by skipping oversized blobs from the LRU cache.
        if incoming_bytes > MAX_ENTRY_BYTES {
            return;
        }
        if let Some(pos) = self
            .commit_selection
            .file_pair_cache
            .iter()
            .position(|(k, _)| k == &key)
        {
            self.commit_selection.file_pair_cache.remove(pos);
        }
        let mut total_bytes: usize = self
            .commit_selection
            .file_pair_cache
            .iter()
            .map(|(_, (a, b))| a.len() + b.len())
            .sum();
        while self.commit_selection.file_pair_cache.len() >= 4
            || (total_bytes + incoming_bytes > MAX_COMMIT_FILE_PAIR_CACHE_BYTES
                && !self.commit_selection.file_pair_cache.is_empty())
        {
            if let Some((_, (a, b))) = self.commit_selection.file_pair_cache.pop_front() {
                total_bytes = total_bytes.saturating_sub(a.len() + b.len());
            }
        }
        self.commit_selection.file_pair_cache.push_back((key, pair));
    }

    /// Reset merge-parent collapse state for a newly selected commit: expand Parent 1
    /// (`__merge_parent_0`) by default and collapse Parent 2+ (`__merge_parent_1..`), matching IDEA.
    fn reset_merge_parent_collapse_defaults(&mut self, details: &CommitDetails) {
        self.commit_details_ui.collapsed_file_dirs.clear();
        if details.merge_parents.len() >= 2 {
            let p1_empty = details
                .merge_parents
                .first()
                .is_none_or(|p| p.files.is_empty());
            for p_idx in 1..details.merge_parents.len() {
                if p1_empty && p_idx == 1 {
                    continue;
                }
                self.commit_details_ui
                    .collapsed_file_dirs
                    .insert(format!("__merge_parent_{p_idx}"));
            }
        }
    }

    fn load_commit_file_diff_async(
        &mut self,
        oid: String,
        parent_oid: Option<String>,
        path: String,
        req_seq: u64,
        sync_tab: bool,
        cx: &mut Context<Self>,
    ) {
        let original_path: Option<String> = self
            .commit_selection
            .details
            .as_ref()
            .filter(|d| d.oid == oid)
            .and_then(|d| {
                parent_oid
                    .as_deref()
                    .and_then(|p_oid| {
                        d.merge_parents
                            .iter()
                            .find(|mp| mp.parent_oid == p_oid)
                            .and_then(|mp| mp.files.iter().find(|f| f.path == path))
                    })
                    .or_else(|| d.files.iter().find(|f| f.path == path))
                    .and_then(|f| f.original_path.clone())
            });
        let cached_pair = self
            .commit_selection
            .file_pair_cache
            .iter()
            .find(|((k_oid, k_parent, k_path), _)| {
                k_oid == &oid && k_parent == &parent_oid && k_path == &path
            })
            .map(|(_, pair)| pair.clone());
        let repo = self.active_repo_path();
        let pool = self.pool.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let diff_options = self.diff_data.options;
        let oid_bg = oid.clone();
        let parent_bg = parent_oid.clone();
        let path_bg = path.clone();

        cx.spawn(async move |this, cx| {
            let result = run_bg(&bg_rt, async move {
                let (pair, was_cached, outcome) = match cached_pair {
                    Some(p) => (Some(p), true, None),
                    None => {
                        let out = pool
                            .load_commit_diff(
                                &repo,
                                parent_bg.as_deref(),
                                &oid_bg,
                                &path_bg,
                                original_path.as_deref(),
                                diff_options,
                            )
                            .await
                            .ok();
                        match out {
                            Some(DiffLoadOutcome::FullPair {
                                old_bytes,
                                new_bytes,
                            }) => (
                                Some((Arc::from(old_bytes), Arc::from(new_bytes))),
                                false,
                                None,
                            ),
                            other => (None, false, other),
                        }
                    }
                };
                if let Some(pair) = pair {
                    let (content, syntax, render_cache) =
                        Self::compute_diff_payload(&path_bg, &pair.0, &pair.1, diff_options);
                    (
                        Some(pair),
                        was_cached,
                        content,
                        syntax,
                        render_cache,
                        None::<LargeDiffMeta>,
                    )
                } else {
                    match outcome {
                        Some(DiffLoadOutcome::StreamingLarge {
                            hunks,
                            old_bytes,
                            new_bytes,
                            truncated,
                        }) => {
                            let (content, rc) = if hunks.is_empty() {
                                (DiffContent::Empty, None)
                            } else {
                                let rc = Some(Arc::new(
                                    crate::views::diff::DiffRenderCache::from_hunks(&hunks),
                                ));
                                (DiffContent::Hunks(Arc::new(hunks)), rc)
                            };
                            (
                                None,
                                false,
                                content,
                                None,
                                rc,
                                Some(LargeDiffMeta {
                                    old_bytes,
                                    new_bytes,
                                    truncated,
                                }),
                            )
                        }
                        Some(DiffLoadOutcome::Binary { .. }) => {
                            (None, false, DiffContent::Binary, None, None, None)
                        }
                        _ => (None, false, DiffContent::Empty, None, None, None),
                    }
                }
            })
            .await
            .ok();

            let _ = this.update(cx, |view, cx| {
                if view.diff_data.request_seq != req_seq {
                    return;
                }
                if let Some((pair, was_cached, content, syntax, render_cache, large_meta)) = result
                {
                    view.diff_data.large_conflict_notice = None;
                    view.diff_data.large_diff_meta = large_meta;
                    if let Some(pair) = pair {
                        if !was_cached {
                            view.cache_commit_file_pair(
                                (oid.clone(), parent_oid.clone(), path.clone()),
                                pair.clone(),
                            );
                        }
                        view.diff_data.source = DiffSource::CommitFile {
                            path: path.clone(),
                            old_bytes: pair.0,
                            new_bytes: pair.1,
                        };
                    } else {
                        view.diff_data.source = DiffSource::CommitFile {
                            path: path.clone(),
                            old_bytes: Arc::from([] as [u8; 0]),
                            new_bytes: Arc::from([] as [u8; 0]),
                        };
                    }
                    view.diff_data.content = content;
                    view.diff_data.syntax_cache = syntax;
                    view.diff_data.render_cache = render_cache;
                    if view.diff_opts.show_blame {
                        view.load_diff_blame_if_needed(cx);
                    }
                    let is_md_eligible = graft_markdown::is_markdown_path(&path)
                        && view.diff_data.large_diff_meta.is_none()
                        && !matches!(
                            view.diff_data.content,
                            DiffContent::Binary | DiffContent::LfsPointer
                        );
                    if !is_md_eligible {
                        view.diff_data.markdown_mode =
                            crate::views::markdown::DiffMarkdownMode::Code;
                        view.clear_diff_markdown_rich(cx);
                    } else if view.diff_data.markdown_mode
                        == crate::views::markdown::DiffMarkdownMode::Rich
                    {
                        view.load_diff_markdown_rich_async(cx);
                    }
                    if sync_tab {
                        let tab_key = DiffTabKey::CommitFile {
                            oid,
                            parent_oid,
                            path,
                        };
                        view.sync_diff_tab_cache(&tab_key);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn select_commit(&mut self, oid: String, cx: &mut Context<Self>) {
        self.commit_selection.selected_oids = vec![oid.clone()];
        self.commit_selection.anchor_oid = Some(oid.clone());
        self.select_commit_primary_only(oid, cx);
    }

    /// Return true when `oid` from `git blame --porcelain` denotes a real commit
    /// (neither empty nor the all-zero uncommitted boundary hash).
    pub(crate) fn is_valid_blame_commit_oid(oid: &str) -> bool {
        !oid.is_empty() && !oid.bytes().all(|b| b == b'0')
    }

    /// Scroll the Commit Log `uniform_list` to bring `oid` into the center of the viewport
    /// when it is present in the current visible list.
    pub(crate) fn scroll_commit_log_to_oid(&self, oid: &str) -> bool {
        let row_idx = self
            .commit_log_paging
            .render_cache
            .borrow()
            .as_ref()
            .and_then(|cache| {
                cache.filtered_indices.iter().position(|&ci| {
                    self.workbench
                        .commits
                        .get(ci)
                        .is_some_and(|c| c.oid == oid || c.oid.starts_with(oid))
                })
            })
            .or_else(|| {
                self.workbench
                    .commits
                    .iter()
                    .position(|c| c.oid == oid || c.oid.starts_with(oid))
            });
        if let Some(idx) = row_idx {
            self.commit_log_paging
                .scroll_handle
                .scroll_to_item(idx, ScrollStrategy::Center);
            true
        } else {
            false
        }
    }

    /// IntelliJ IDEA-style jump from a Git Blame gutter cell (or blame popover commit link):
    /// immediately dismisses the blame hover popover, selects & scrolls to the commit in Git Log,
    /// and opens the right-side Commit Details panel for that commit without clobbering an open
    /// center Diff tab's blame/diff view.
    pub(crate) fn jump_to_commit_from_blame(
        &mut self,
        oid: String,
        preferred_path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_blame_popover(cx);
        if !Self::is_valid_blame_commit_oid(&oid) || !self.has_valid_repo {
            return;
        }
        let target_oid = self
            .workbench
            .commits
            .iter()
            .find(|c| c.oid == oid || c.oid.starts_with(&oid))
            .map(|c| c.oid.clone())
            .unwrap_or(oid);

        let keep_center_diff = self.windows.diff.is_some()
            || (self.shell.git_log_placement == GitLogPlacement::MainCenter
                && matches!(self.center_tabs.active, CenterTab::Diff(_)))
            || self.shell.git_log_placement == GitLogPlacement::BottomDock;

        if !keep_center_diff {
            self.select_commit(target_oid.clone(), cx);
            self.scroll_commit_log_to_oid(&target_oid);
            return;
        }

        let short = &target_oid[..target_oid.len().min(8)];
        crate::logging::record_breadcrumb(format!("jump_to_commit_from_blame oid={short}"));
        self.commit_selection.selected_oid = Some(target_oid.clone());
        self.commit_selection.selected_oids = vec![target_oid.clone()];
        self.commit_selection.anchor_oid = Some(target_oid.clone());
        self.commit_details_ui.trailers_expanded = false;
        self.commit_details_ui.collapsed_file_dirs.clear();
        self.shell.active_right_panel = Some(RightPanel::Diff);
        if self.shell.git_log_placement == GitLogPlacement::BottomDock {
            self.shell.active_bottom_panel = Some(BottomPanel::GitLog);
        }
        self.shell
            .set_active_pane(ActivePane::RightDock(RightPanel::Diff));
        self.scroll_commit_log_to_oid(&target_oid);

        let pick_selected_file = |details: &CommitDetails| -> Option<String> {
            preferred_path
                .as_deref()
                .filter(|p| !p.is_empty() && details.files.iter().any(|f| f.path == *p))
                .map(ToOwned::to_owned)
                .or_else(|| details.files.first().map(|f| f.path.clone()))
        };

        if let Some(cached) = self
            .commit_selection
            .details_cache
            .iter()
            .find(|(k, _)| k == &target_oid)
            .map(|(_, d)| d.clone())
        {
            self.reset_merge_parent_collapse_defaults(&cached);
            self.commit_selection.selected_parent_oid = cached.parents.first().cloned();
            self.commit_selection.selected_file = pick_selected_file(&cached);
            self.commit_selection.details = Some(cached);
            cx.notify();
            return;
        }

        if let Some(node) = self.workbench.commits.iter().find(|n| n.oid == target_oid) {
            self.commit_selection.details = Some(CommitDetails {
                oid: node.oid.clone(),
                parents: node.parents.clone(),
                author: node.author.clone(),
                timestamp: node.timestamp,
                summary: node.summary.clone(),
                body: String::new(),
                files: Vec::new(),
                merge_conflicts: Vec::new(),
                merge_parents: Vec::new(),
            });
            self.commit_selection.selected_file = None;
            self.commit_selection.selected_parent_oid = node.parents.first().cloned();
            cx.notify();
        }

        let repo = self.active_repo_path();
        let pool = self.pool.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_gen = self.repo_generation;
        let oid_bg = target_oid.clone();
        cx.spawn(async move |this, cx| {
            let details = run_bg(&bg_rt, async move {
                pool.read_commit_details(&repo, &oid_bg).await.ok()
            })
            .await
            .ok()
            .flatten();

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen
                    || view.commit_selection.selected_oid.as_deref() != Some(target_oid.as_str())
                {
                    return;
                }
                if let Some(details) = details {
                    view.reset_merge_parent_collapse_defaults(&details);
                    view.cache_commit_details(target_oid.clone(), details.clone());
                    let chosen = preferred_path
                        .as_deref()
                        .filter(|p| !p.is_empty() && details.files.iter().any(|f| f.path == *p))
                        .map(ToOwned::to_owned)
                        .or_else(|| details.files.first().map(|f| f.path.clone()));
                    view.commit_selection.selected_parent_oid = details.parents.first().cloned();
                    view.commit_selection.selected_file = chosen;
                    view.commit_selection.details = Some(details);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn select_commit_with_modifiers_by_indices(
        &mut self,
        oid: String,
        visible_indices: &[usize],
        ctrl_or_cmd: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        if shift {
            let anchor = self
                .commit_selection
                .anchor_oid
                .clone()
                .or_else(|| self.commit_selection.selected_oid.clone());
            if let Some(anchor_oid) = anchor {
                let commits = &self.workbench.commits;
                if let (Some(a_idx), Some(b_idx)) = (
                    visible_indices
                        .iter()
                        .position(|&idx| commits.get(idx).is_some_and(|c| c.oid == anchor_oid)),
                    visible_indices
                        .iter()
                        .position(|&idx| commits.get(idx).is_some_and(|c| c.oid == oid)),
                ) {
                    let (lo, hi) = if a_idx <= b_idx {
                        (a_idx, b_idx)
                    } else {
                        (b_idx, a_idx)
                    };
                    self.commit_selection.selected_oids = visible_indices[lo..=hi]
                        .iter()
                        .filter_map(|&idx| commits.get(idx).map(|c| c.oid.clone()))
                        .collect();
                    self.select_commit_primary_only(oid, cx);
                    return;
                }
            }
            self.select_commit(oid, cx);
            return;
        }
        self.select_commit_with_modifiers(oid, &[], ctrl_or_cmd, false, cx);
    }

    pub(crate) fn select_commit_with_modifiers(
        &mut self,
        oid: String,
        visible_oids: &[String],
        ctrl_or_cmd: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        if shift {
            let anchor = self
                .commit_selection
                .anchor_oid
                .clone()
                .or_else(|| self.commit_selection.selected_oid.clone());
            if let Some(anchor_oid) = anchor
                && let (Some(a_idx), Some(b_idx)) = (
                    visible_oids.iter().position(|x| x == &anchor_oid),
                    visible_oids.iter().position(|x| x == &oid),
                )
            {
                let (lo, hi) = if a_idx <= b_idx {
                    (a_idx, b_idx)
                } else {
                    (b_idx, a_idx)
                };
                self.commit_selection.selected_oids = visible_oids[lo..=hi].to_vec();
                self.select_commit_primary_only(oid, cx);
                return;
            }
            self.select_commit(oid, cx);
            return;
        }
        if ctrl_or_cmd {
            if let Some(pos) = self
                .commit_selection
                .selected_oids
                .iter()
                .position(|x| x == &oid)
            {
                if self.commit_selection.selected_oids.len() > 1 {
                    self.commit_selection.selected_oids.remove(pos);
                    if self.commit_selection.selected_oid.as_deref() == Some(oid.as_str())
                        && let Some(next_oid) = self.commit_selection.selected_oids.last().cloned()
                    {
                        self.select_commit_primary_only(next_oid, cx);
                    } else {
                        cx.notify();
                    }
                } else {
                    cx.notify();
                }
            } else {
                self.commit_selection.selected_oids.push(oid.clone());
                self.commit_selection.anchor_oid = Some(oid.clone());
                self.select_commit_primary_only(oid, cx);
            }
            return;
        }
        self.select_commit(oid, cx);
    }

    fn select_commit_primary_only(&mut self, oid: String, cx: &mut Context<Self>) {
        let short = &oid[..oid.len().min(8)];
        crate::logging::record_breadcrumb(format!("select_commit oid={short}"));
        self.diff_data.request_seq = self.diff_data.request_seq.wrapping_add(1);
        let req_seq = self.diff_data.request_seq;
        self.commit_selection.selected_oid = Some(oid.clone());
        self.selected_file_path = None;
        self.commit_details_ui.trailers_expanded = false;
        self.commit_details_ui.collapsed_file_dirs.clear();
        self.shell
            .set_active_pane(commit_log_pane_id_for(self.shell.git_log_placement));
        if self.shell.git_log_placement == GitLogPlacement::MainCenter {
            self.shell.active_right_panel = Some(RightPanel::Diff);
        }

        // Phase 0 (0ms): check bounded LRU cache first, else populate instant preliminary metadata
        // from the already-loaded CommitNode so the right-side header renders immediately.
        if let Some(cached) = self
            .commit_selection
            .details_cache
            .iter()
            .find(|(k, _)| k == &oid)
            .map(|(_, d)| d.clone())
        {
            self.reset_merge_parent_collapse_defaults(&cached);
            let default_parent = cached.parents.first().cloned();
            let first_file = cached.files.first().map(|f| f.path.clone());
            self.commit_selection.details = Some(cached);
            self.commit_selection.selected_parent_oid = default_parent.clone();
            self.commit_selection.selected_file = first_file.clone();
            if let Some(path) = first_file {
                self.load_commit_file_diff_async(oid, default_parent, path, req_seq, false, cx);
            } else {
                self.diff_data.source = DiffSource::None;
                self.diff_data.content = DiffContent::Empty;
                self.diff_data.syntax_cache = None;
                self.diff_data.render_cache = None;
                self.diff_data.blame_lines.clear();
                self.diff_data.blame_loaded_for = None;
            }
            self.sync_continuous_diff_state(cx);
            cx.notify();
            return;
        }

        if let Some(node) = self.workbench.commits.iter().find(|n| n.oid == oid) {
            self.commit_selection.details = Some(CommitDetails {
                oid: node.oid.clone(),
                parents: node.parents.clone(),
                author: node.author.clone(),
                timestamp: node.timestamp,
                summary: node.summary.clone(),
                body: String::new(),
                files: Vec::new(),
                merge_conflicts: Vec::new(),
                merge_parents: Vec::new(),
            });
            self.commit_selection.selected_file = None;
            self.commit_selection.selected_parent_oid = node.parents.first().cloned();
            cx.notify();
        }

        let repo = self.active_repo_path();
        let pool = self.pool.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let oid_bg = oid.clone();

        // Phase 1: single-process `git show` (plus per-parent merge diffs when `parents >= 2`); paints immediately.
        cx.spawn(async move |this, cx| {
            let details = run_bg(&bg_rt, async move {
                pool.read_commit_details(&repo, &oid_bg).await.ok()
            })
            .await
            .ok()
            .flatten();

            let _ = this.update(cx, |view, cx| {
                if view.diff_data.request_seq != req_seq {
                    return;
                }
                if let Some(details) = details {
                    view.reset_merge_parent_collapse_defaults(&details);
                    let default_parent = details.parents.first().cloned();
                    let first_file = details.files.first().map(|f| f.path.clone());
                    view.cache_commit_details(oid.clone(), details.clone());
                    view.commit_selection.details = Some(details);
                    view.commit_selection.selected_parent_oid = default_parent.clone();
                    view.commit_selection.selected_file = first_file.clone();
                    if let Some(path) = first_file {
                        // Phase 2: concurrent blob fetch + off-UI-thread diff & syntax scan.
                        view.load_commit_file_diff_async(
                            oid,
                            default_parent,
                            path,
                            req_seq,
                            false,
                            cx,
                        );
                    } else {
                        view.diff_data.source = DiffSource::None;
                        view.diff_data.content = DiffContent::Empty;
                        view.diff_data.syntax_cache = None;
                        view.diff_data.render_cache = None;
                        view.diff_data.blame_lines.clear();
                        view.diff_data.blame_loaded_for = None;
                    }
                    view.sync_continuous_diff_state(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn select_commit_file(&mut self, oid: String, path: String, cx: &mut Context<Self>) {
        self.select_commit_file_against_parent(oid, None, path, cx);
    }

    pub(crate) fn select_commit_file_against_parent(
        &mut self,
        oid: String,
        parent_oid: Option<String>,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.diff_data.request_seq = self.diff_data.request_seq.wrapping_add(1);
        let req_seq = self.diff_data.request_seq;
        self.commit_selection.selected_file = Some(path.clone());
        self.commit_selection.selected_parent_oid = parent_oid.clone();
        self.load_commit_file_diff_async(oid, parent_oid, path, req_seq, true, cx);
    }

    pub(crate) fn select_working_file(
        &mut self,
        path: String,
        scope: DiffStagedScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.diff_data.request_seq = self.diff_data.request_seq.wrapping_add(1);
        let req_seq = self.diff_data.request_seq;
        crate::logging::record_breadcrumb(format!("select_working_file scope={scope:?}"));
        self.selected_file_path = Some(path.clone());
        self.commit_selection.selected_oid = None;
        self.commit_selection.details = None;
        self.commit_selection.selected_file = None;
        self.sync_continuous_diff_state(cx);
        if self.shell.git_log_placement == GitLogPlacement::MainCenter {
            self.shell.active_right_panel = Some(RightPanel::Diff);
        }

        let entry = self
            .workbench
            .active_context()
            .and_then(|c| c.status_entries.iter().find(|e| e.path == path))
            .cloned();
        let has_both = entry
            .as_ref()
            .is_some_and(|e| e.staged.is_some() && e.unstaged.is_some());
        let is_conflicted = entry.as_ref().is_some_and(|e| {
            e.staged == Some(ChangeKind::Conflicted) || e.unstaged == Some(ChangeKind::Conflicted)
        });
        let effective_scope = if entry
            .as_ref()
            .is_some_and(|e| e.staged.is_some() && e.unstaged.is_none())
        {
            DiffStagedScope::Staged
        } else {
            scope
        };

        let repo = self.active_repo_path();
        let pool = self.pool.clone();
        let diff_options = self.diff_data.options;
        let bg_rt = Arc::clone(&self.bg_rt);
        let window_handle = window.window_handle();
        let path_bg = path.clone();

        cx.spawn(async move |this, cx| {
            let result = run_bg(&bg_rt, async move {
                let mut large_conflict_bytes: Option<u64> = None;
                let stages = if is_conflicted {
                    let (s1, s2, s3) = pool
                        .stat_merge_stages_bytes(&repo, &path_bg)
                        .await
                        .unwrap_or((0, 0, 0));
                    let wt_bytes = std::fs::metadata(repo.join(&path_bg))
                        .map(|m| m.len())
                        .unwrap_or(0);
                    let max_stage = s1.max(s2).max(s3).max(wt_bytes);
                    if max_stage > LARGE_DIFF_THRESHOLD {
                        large_conflict_bytes = Some(max_stage);
                        None
                    } else {
                        pool.read_merge_stages(&repo, &path_bg).await.ok().flatten()
                    }
                } else {
                    None
                };
                let outcome = pool
                    .load_working_diff(
                        &repo,
                        &path_bg,
                        effective_scope == DiffStagedScope::Staged,
                        diff_options,
                    )
                    .await
                    .ok();
                (stages, large_conflict_bytes, outcome)
            })
            .await
            .unwrap_or((None, None, None));

            let _ = this.update(cx, |view, cx| {
                if view.diff_data.request_seq != req_seq {
                    return;
                }
                let (stages, large_conflict_bytes, outcome) = result;
                let full_new_bytes: Option<&[u8]> = match &outcome {
                    Some(DiffLoadOutcome::FullPair { new_bytes, .. }) => Some(new_bytes.as_slice()),
                    _ => None,
                };
                if let Some((base, local, remote)) = stages {
                    let mut session = MergeSession::from_three_way(&base, &local, &remote);
                    let working_text = full_new_bytes
                        .map(|b| String::from_utf8_lossy(b))
                        .unwrap_or_default();
                    let rerere_hits = session.detect_and_apply_rerere(&working_text);
                    if rerere_hits > 0 {
                        view.status_message = format!(
                            "git rerere auto-resolved {rerere_hits} conflict hunk(s) in {path}"
                        );
                    }
                    let preview = session.render_preview_text();
                    let lang = detect_language(Path::new(&path), local.lines().next())
                        .gpui_language_name()
                        .unwrap_or("text");
                    view.merge.syntax_cache = Some(crate::views::merge::build_merge_syntax_cache(
                        &path, &session,
                    ));
                    view.merge.active_chunk_id = session.unresolved_chunk_ids().first().copied();
                    view.merge.active = Some((path.clone(), session));
                    view.shell.workspace_mode = WorkspaceMode::ThreeWayMerge;
                    view.shell.set_active_pane(ActivePane::DiffOrMerge);
                    let display = preview.strip_suffix('\n').unwrap_or(&preview).to_string();
                    let existing = view.merge.editor.clone();
                    let mut created_editor = None;
                    view.merge.editor_syncing = true;
                    let _ = window_handle.update(cx, |_, window, app_cx| {
                        let editor = match existing {
                            Some(ed) => ed,
                            None => {
                                let ed = app_cx.new(|cx| create_code_editor(window, cx));
                                created_editor = Some(ed.clone());
                                ed
                            }
                        };
                        editor.update(app_cx, |ed, cx| {
                            ed.set_value(display, window, cx);
                            ed.set_highlighter(lang, cx);
                        });
                    });
                    if let Some(editor) = created_editor {
                        view.attach_merge_editor(editor, cx);
                    }
                    view.merge.editor_syncing = false;
                } else if large_conflict_bytes.is_none()
                    && let Some(new_bytes) = full_new_bytes
                {
                    let new_text = String::from_utf8_lossy(new_bytes);
                    if new_text.contains("<<<<<<<") && new_text.contains(">>>>>>>") {
                        let session = MergeSession::from_conflict_markers(&new_text);
                        if session.remaining_conflicts() > 0 {
                            let preview = session.render_preview_text();
                            let lang = detect_language(Path::new(&path), new_text.lines().next())
                                .gpui_language_name()
                                .unwrap_or("text");
                            view.merge.syntax_cache = Some(
                                crate::views::merge::build_merge_syntax_cache(&path, &session),
                            );
                            view.merge.active_chunk_id =
                                session.unresolved_chunk_ids().first().copied();
                            view.merge.active = Some((path.clone(), session));
                            view.shell.workspace_mode = WorkspaceMode::ThreeWayMerge;
                            view.shell.set_active_pane(ActivePane::DiffOrMerge);
                            let display =
                                preview.strip_suffix('\n').unwrap_or(&preview).to_string();
                            let existing = view.merge.editor.clone();
                            let mut created_editor = None;
                            view.merge.editor_syncing = true;
                            let _ = window_handle.update(cx, |_, window, app_cx| {
                                let editor = match existing {
                                    Some(ed) => ed,
                                    None => {
                                        let ed = app_cx.new(|cx| create_code_editor(window, cx));
                                        created_editor = Some(ed.clone());
                                        ed
                                    }
                                };
                                editor.update(app_cx, |ed, cx| {
                                    ed.set_value(display, window, cx);
                                    ed.set_highlighter(lang, cx);
                                });
                            });
                            if let Some(editor) = created_editor {
                                view.attach_merge_editor(editor, cx);
                            }
                            view.merge.editor_syncing = false;
                        }
                    }
                }

                let tab_key = DiffTabKey::WorkingFile { path: path.clone() };
                let conflict_notice = large_conflict_bytes.map(|bytes| (path.clone(), bytes));
                view.apply_working_diff_outcome(
                    path,
                    effective_scope,
                    has_both,
                    outcome,
                    conflict_notice,
                    cx,
                );
                view.sync_diff_tab_cache(&tab_key);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn apply_working_diff_outcome(
        &mut self,
        path: String,
        scope: DiffStagedScope,
        has_both: bool,
        outcome: Option<DiffLoadOutcome>,
        conflict_notice: Option<(String, u64)>,
        cx: &mut Context<Self>,
    ) {
        self.diff_data.large_conflict_notice = conflict_notice;
        match outcome {
            Some(DiffLoadOutcome::FullPair {
                old_bytes,
                new_bytes,
            }) => {
                self.diff_data.large_diff_meta = None;
                self.diff_data.source = DiffSource::WorkingFile {
                    path,
                    scope,
                    has_both_staged_and_unstaged: has_both,
                    old_bytes: Arc::from(old_bytes),
                    new_bytes: Arc::from(new_bytes),
                };
                self.recompute_diff();
            }
            Some(DiffLoadOutcome::StreamingLarge {
                hunks,
                old_bytes,
                new_bytes,
                truncated,
            }) => {
                self.diff_data.syntax_cache = None;
                self.diff_data.large_diff_meta = Some(LargeDiffMeta {
                    old_bytes,
                    new_bytes,
                    truncated,
                });
                self.diff_data.source = DiffSource::WorkingFile {
                    path,
                    scope,
                    has_both_staged_and_unstaged: has_both,
                    old_bytes: Arc::from([] as [u8; 0]),
                    new_bytes: Arc::from([] as [u8; 0]),
                };
                if hunks.is_empty() {
                    self.diff_data.content = DiffContent::Empty;
                    self.diff_data.render_cache = None;
                } else {
                    self.diff_data.render_cache = Some(Arc::new(
                        crate::views::diff::DiffRenderCache::from_hunks(&hunks),
                    ));
                    self.diff_data.content = DiffContent::Hunks(Arc::new(hunks));
                }
            }
            Some(DiffLoadOutcome::Binary { .. }) => {
                self.diff_data.syntax_cache = None;
                self.diff_data.render_cache = None;
                self.diff_data.large_diff_meta = None;
                self.diff_data.source = DiffSource::WorkingFile {
                    path,
                    scope,
                    has_both_staged_and_unstaged: has_both,
                    old_bytes: Arc::from([] as [u8; 0]),
                    new_bytes: Arc::from([] as [u8; 0]),
                };
                self.diff_data.content = DiffContent::Binary;
            }
            None => {
                self.diff_data.syntax_cache = None;
                self.diff_data.render_cache = None;
                self.diff_data.large_diff_meta = None;
                self.diff_data.source = DiffSource::WorkingFile {
                    path,
                    scope,
                    has_both_staged_and_unstaged: has_both,
                    old_bytes: Arc::from([] as [u8; 0]),
                    new_bytes: Arc::from([] as [u8; 0]),
                };
                self.diff_data.content = DiffContent::Empty;
            }
        }
        self.load_diff_blame_if_needed(cx);
        let is_md_eligible = match &self.diff_data.source {
            DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                graft_markdown::is_markdown_path(path)
                    && self.diff_data.large_diff_meta.is_none()
                    && !matches!(
                        self.diff_data.content,
                        DiffContent::Binary | DiffContent::LfsPointer
                    )
            }
            DiffSource::None => false,
        };
        if !is_md_eligible {
            self.diff_data.markdown_mode = crate::views::markdown::DiffMarkdownMode::Code;
            self.clear_diff_markdown_rich(cx);
        } else if self.diff_data.markdown_mode == crate::views::markdown::DiffMarkdownMode::Rich {
            self.load_diff_markdown_rich_async(cx);
        }
    }

    pub(crate) fn open_file_from_diff_banner(
        &mut self,
        rel_path: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_project_file_tab(rel_path, cx);
    }

    /// Open (or focus existing, without duplicates) a working-tree file Diff tab in the center area.
    pub(crate) fn open_working_diff_tab(&mut self, path: String, cx: &mut Context<Self>) {
        self.open_center_diff_tab(DiffTabKey::WorkingFile { path }, cx);
    }

    /// Open (or focus existing, without duplicates) a commit file Diff tab in the center area.
    pub(crate) fn open_commit_diff_tab(
        &mut self,
        oid: String,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.open_commit_diff_tab_against_parent(oid, None, path, cx);
    }

    /// Open (or focus existing) a commit file Diff tab comparing `parent_oid` against `oid`.
    pub(crate) fn open_commit_diff_tab_against_parent(
        &mut self,
        oid: String,
        parent_oid: Option<String>,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.open_center_diff_tab(
            DiffTabKey::CommitFile {
                oid,
                parent_oid,
                path,
            },
            cx,
        );
    }

    /// Deduplicated center Diff tab opener: activates an already-open tab for `key` instead of duplicating it.
    pub(crate) fn open_center_diff_tab(&mut self, key: DiffTabKey, cx: &mut Context<Self>) {
        if self.center_tabs.diffs.iter().any(|t| t.key == key) {
            self.evict_excess_diff_tab_caches(&key);
            self.activate_center_diff_tab(key, cx);
            return;
        }
        let (fname, _) = crate::views::changes::split_file_dir_name(key.path());
        let last_used_seq = self.next_diff_tab_seq();
        self.center_tabs.diffs.push(CenterDiffTab {
            key: key.clone(),
            title: fname.to_string(),
            source: DiffSource::None,
            content: DiffContent::Empty,
            large_diff_meta: None,
            syntax_cache: None,
            render_cache: None,
            last_used_seq,
        });
        self.evict_excess_diff_tab_caches(&key);
        self.diff_data.compare_labels = None;
        self.clear_diff_hunk_status();
        self.center_tabs.active = CenterTab::Diff(key);
        self.evict_inactive_file_tab_lines();
        self.scroll_center_tabs_to_end();
        self.shell.set_active_pane(ActivePane::DiffOrMerge);
        cx.notify();
    }

    /// Schedule scrolling the horizontal center tab strip to reveal newly appended tabs
    /// on the right after GPUI completes layout for the current frame.
    pub(crate) fn scroll_center_tabs_to_end(&mut self) {
        self.scroll_center_tabs_to_fraction(1.0);
    }

    /// Schedule scrolling the horizontal center tab strip to a fractional offset (`0.0..=1.0`)
    /// after GPUI finishes layout (so `max_offset().x` reflects newly added tabs).
    pub(crate) fn scroll_center_tabs_to_fraction(&mut self, frac: f32) {
        self.center_tabs.pending_tab_scroll_frac = Some(frac.clamp(0.0, 1.0));
    }

    /// Activate an open center file tab, reloading its cached text lines if it was evicted
    /// while another file holds unsaved edits in `file_editor`.
    pub(crate) fn activate_center_file_tab(&mut self, rel_path: String, cx: &mut Context<Self>) {
        self.center_tabs.active = CenterTab::File(rel_path.clone());
        self.shell.set_active_pane(ActivePane::DiffOrMerge);
        self.evict_inactive_file_tab_lines();
        let needs_reload = self.file_editor.loaded_path.as_deref() != Some(rel_path.as_str())
            && self.center_tabs.files.iter().any(|tab| {
                tab.rel_path == rel_path
                    && matches!(
                        &tab.content,
                        crate::views::project_files::FileViewerContent::Text {
                            lines,
                            total_lines,
                            ..
                        } if lines.is_empty() && *total_lines > 0
                    )
            });
        if needs_reload {
            self.open_project_file_tab(rel_path.clone(), cx);
            return;
        }
        self.load_file_tab_git_gutter(rel_path, cx);
        cx.notify();
    }

    /// Drop cached per-line `Vec<String>` buffers from inactive `CenterFileTab`s while
    /// preserving tab headers and line counts (`IntCodeEditor` reloads active files on demand).
    /// Skipped while `file_editor.dirty` is true so switching to other tabs before saving
    /// still renders their cached text instead of an empty fallback pane.
    pub(crate) fn evict_inactive_file_tab_lines(&mut self) {
        if self.file_editor.dirty {
            return;
        }
        let active_file = match &self.center_tabs.active {
            CenterTab::File(p) => Some(p.as_str()),
            _ => None,
        };
        for tab in &mut self.center_tabs.files {
            if Some(tab.rel_path.as_str()) == active_file {
                continue;
            }
            if let crate::views::project_files::FileViewerContent::Text {
                lines,
                syntax_lines,
                ..
            } = &mut tab.content
                && (!lines.is_empty() || !syntax_lines.is_empty())
            {
                lines.clear();
                lines.shrink_to_fit();
                *syntax_lines = graft_syntax::HighlightedLines::default();
            }
        }
    }

    /// Drop heavy active diff payloads (`old_bytes`, `new_bytes`, hunks, syntax/render caches,
    /// blame lines, continuous diff state) whenever no diff surface is currently visible.
    pub(crate) fn clear_diff_data_if_hidden(&mut self) {
        let diff_visible = self.windows.diff.is_some()
            || matches!(self.center_tabs.active, CenterTab::Diff(_))
            || self.shell.git_log_placement == GitLogPlacement::BottomDock
            || (self.shell.active_right_panel == Some(RightPanel::Diff)
                && self.commit_details_ui.show_diff_preview);
        if !diff_visible {
            self.diff_data.source = DiffSource::None;
            self.diff_data.content = DiffContent::Empty;
            self.diff_data.syntax_cache = None;
            self.diff_data.render_cache = None;
            self.diff_data.blame_lines.clear();
            self.diff_data.blame_lines.shrink_to_fit();
            self.diff_data.blame_loaded_for = None;
            self.diff_data.continuous_state = None;
        } else if !self.diff_opts.all_files_mode {
            self.diff_data.continuous_state = None;
        }
    }

    /// Reclaim non-essential cached buffers when a project window loses OS focus so multiple
    /// open project windows keep steady-state RAM low without affecting visible UI state.
    pub(crate) fn trim_background_window_caches(&mut self) {
        let active_diff_key = match &self.center_tabs.active {
            CenterTab::Diff(k) => Some(k.clone()),
            _ => None,
        };
        for tab in &mut self.center_tabs.diffs {
            if active_diff_key.as_ref() == Some(&tab.key) {
                continue;
            }
            tab.source = DiffSource::None;
            tab.content = DiffContent::Empty;
            tab.syntax_cache = None;
            tab.render_cache = None;
        }
        self.evict_inactive_file_tab_lines();
        self.commit_selection.file_pair_cache.clear();
        self.commit_selection.file_pair_cache.shrink_to_fit();
        while self.commit_selection.details_cache.len() > 4 {
            self.commit_selection.details_cache.pop_front();
        }
        self.evict_collapsed_project_dir_cache();
        if !self.diff_opts.show_blame {
            self.diff_data.blame_lines.clear();
            self.diff_data.blame_lines.shrink_to_fit();
            self.diff_data.blame_loaded_for = None;
        }
        self.clear_diff_data_if_hidden();
        if !matches!(self.center_tabs.active, CenterTab::GitLog)
            && self.shell.git_log_placement != GitLogPlacement::BottomDock
        {
            *self.commit_log_paging.render_cache.borrow_mut() = None;
        }
        if !self.file_editor.dirty && !matches!(self.center_tabs.active, CenterTab::File(_)) {
            self.file_editor.release_editor();
        }
        if !self.diff_right_editor.dirty && self.diff_right_editor.path.is_none() {
            self.diff_right_editor.release_editor();
        }
        trim_os_working_set();
    }

    /// Reset transient `Difference X of Y` status text when leaving or switching Diff tabs.
    pub(crate) fn clear_diff_hunk_status(&mut self) {
        if self.status_message.starts_with("Difference ") {
            let linked_wt_count = self
                .workbench
                .worktrees
                .iter()
                .filter(|wt| !wt.is_main)
                .count();
            self.status_message = if self.has_valid_repo {
                format!(
                    "{} {} · {} {}",
                    self.workbench.commits.len(),
                    translate("status.commits_loaded"),
                    linked_wt_count,
                    translate("status.worktrees_loaded"),
                )
            } else {
                translate("project.no_repo")
            };
        }
    }

    /// Switch the main center tab bar to an already-open Diff tab and restore its cached diff.
    pub(crate) fn activate_center_diff_tab(&mut self, key: DiffTabKey, cx: &mut Context<Self>) {
        let next_seq = self.next_diff_tab_seq();
        if let Some(tab) = self.center_tabs.diffs.iter_mut().find(|t| t.key == key) {
            tab.last_used_seq = next_seq;
        }
        if let Some(tab) = self
            .center_tabs
            .diffs
            .iter()
            .find(|t| t.key == key)
            .cloned()
        {
            self.diff_data.compare_labels = None;
            self.clear_diff_hunk_status();
            self.diff_viewport.selection = None;
            self.diff_viewport.selecting_lines = false;
            self.diff_viewport.hscroll_drag = None;
            self.diff_viewport.left_scroll_x = 0.0;
            self.diff_viewport.right_scroll_x = 0.0;
            self.diff_viewport
                .last_hscroll_bar_bounds
                .set(Bounds::default());
            if !self.diff_opts.all_files_mode {
                self.diff_data.continuous_state = None;
            }
            self.center_tabs.active = CenterTab::Diff(key.clone());
            self.shell.set_active_pane(ActivePane::DiffOrMerge);
            match &key {
                DiffTabKey::WorkingFile { path } => {
                    self.selected_file_path = Some(path.clone());
                }
                DiffTabKey::CommitFile {
                    parent_oid, path, ..
                } => {
                    self.commit_selection.selected_file = Some(path.clone());
                    self.commit_selection.selected_parent_oid = parent_oid.clone();
                }
            }
            if !matches!(tab.source, DiffSource::None) {
                self.diff_data.source = tab.source;
                self.diff_data.content = tab.content;
                self.diff_data.large_diff_meta = tab.large_diff_meta;
                self.diff_data.large_conflict_notice = None;
                self.diff_data.syntax_cache = tab.syntax_cache;
                self.diff_data.render_cache = tab.render_cache;
                self.sync_diff_markdown_rich_for_active_source(cx);
                self.load_diff_blame_if_needed(cx);
            } else {
                match &key {
                    DiffTabKey::WorkingFile { path } => {
                        self.diff_data.request_seq = self.diff_data.request_seq.wrapping_add(1);
                        let req_seq = self.diff_data.request_seq;
                        let entry = self
                            .workbench
                            .active_context()
                            .and_then(|c| c.status_entries.iter().find(|e| &e.path == path))
                            .cloned();
                        let has_both = entry
                            .as_ref()
                            .is_some_and(|e| e.staged.is_some() && e.unstaged.is_some());
                        let effective_scope = if entry
                            .as_ref()
                            .is_some_and(|e| e.staged.is_some() && e.unstaged.is_none())
                        {
                            DiffStagedScope::Staged
                        } else {
                            DiffStagedScope::Unstaged
                        };
                        let repo = self.active_repo_path();
                        let pool = self.pool.clone();
                        let diff_options = self.diff_data.options;
                        let bg_rt = Arc::clone(&self.bg_rt);
                        let path_owned = path.clone();
                        let path_bg = path_owned.clone();
                        cx.spawn(async move |this, cx| {
                            let outcome = run_bg(&bg_rt, async move {
                                pool.load_working_diff(
                                    &repo,
                                    &path_bg,
                                    effective_scope == DiffStagedScope::Staged,
                                    diff_options,
                                )
                                .await
                                .ok()
                            })
                            .await
                            .ok()
                            .flatten();
                            let _ = this.update(cx, |view, cx| {
                                if view.diff_data.request_seq != req_seq {
                                    return;
                                }
                                let tab_key = DiffTabKey::WorkingFile {
                                    path: path_owned.clone(),
                                };
                                view.apply_working_diff_outcome(
                                    path_owned,
                                    effective_scope,
                                    has_both,
                                    outcome,
                                    None,
                                    cx,
                                );
                                view.sync_diff_tab_cache(&tab_key);
                                view.notify_diff_viewer(cx);
                                cx.notify();
                            });
                        })
                        .detach();
                        return;
                    }
                    DiffTabKey::CommitFile {
                        oid,
                        parent_oid,
                        path,
                    } => {
                        self.select_commit_file_against_parent(
                            oid.clone(),
                            parent_oid.clone(),
                            path.clone(),
                            cx,
                        );
                        return;
                    }
                }
            }
            self.evict_excess_diff_tab_caches(&key);
            self.notify_diff_viewer(cx);
            cx.notify();
        }
    }

    /// Close a closable Diff tab; if it was active, switch to the adjacent tab or back to pinned `Git Log`.
    pub(crate) fn close_center_diff_tab(&mut self, key: &DiffTabKey, cx: &mut Context<Self>) {
        let Some(idx) = self.center_tabs.diffs.iter().position(|t| &t.key == key) else {
            return;
        };
        self.center_tabs.diffs.remove(idx);
        if self.center_tabs.active == CenterTab::Diff(key.clone()) {
            self.diff_data.compare_labels = None;
            self.clear_diff_hunk_status();
            if let Some(next_tab) = self
                .center_tabs
                .diffs
                .get(idx)
                .or_else(|| {
                    idx.checked_sub(1)
                        .and_then(|i| self.center_tabs.diffs.get(i))
                })
                .cloned()
            {
                self.activate_center_diff_tab(next_tab.key, cx);
                return;
            } else {
                self.diff_right_editor.release_editor();
                self.center_tabs.active = CenterTab::GitLog;
                self.shell
                    .set_active_pane(commit_log_pane_id_for(self.shell.git_log_placement));
                self.clear_diff_data_if_hidden();
                if self.windows.diff.is_none() {
                    trim_os_working_set();
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn ensure_project_dir_loaded_async(
        &mut self,
        rel_dir: String,
        cx: &mut Context<Self>,
    ) {
        if !self.has_valid_repo {
            return;
        }
        if self.project_tree.dir_cache.contains_key(&rel_dir) {
            self.rebuild_project_flat_rows();
            cx.notify();
            return;
        }
        if !self.project_tree.loading_dirs.insert(rel_dir.clone()) {
            return;
        }
        self.rebuild_project_flat_rows();
        cx.notify();

        let root = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let dir_bg = rel_dir.clone();
        cx.spawn(async move |this, cx| {
            let entries = run_bg(&bg_rt, async move {
                crate::views::project_files::scan_project_dir(&root, &dir_bg)
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                view.project_tree.loading_dirs.remove(&rel_dir);
                view.project_tree.dir_cache.insert(rel_dir, entries);
                view.evict_collapsed_project_dir_cache();
                view.rebuild_project_flat_rows();
                cx.notify();
            });
        })
        .detach();
    }

    /// Bound `project_dir_cache` memory in large monorepos by evicting collapsed
    /// directories once cached directory count exceeds 64 (always keeping root and expanded dirs).
    fn evict_collapsed_project_dir_cache(&mut self) {
        const MAX_PROJECT_DIR_CACHE_ENTRIES: usize = 64;
        if self.project_tree.dir_cache.len() <= MAX_PROJECT_DIR_CACHE_ENTRIES {
            return;
        }
        let expanded = &self.project_tree.expanded_dirs;
        self.project_tree
            .dir_cache
            .retain(|dir, _| dir.is_empty() || expanded.contains(dir));
        self.project_tree.dir_cache.shrink_to_fit();
    }

    pub(crate) fn refresh_project_tree(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let root = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let dirs_to_reload: Vec<String> = std::iter::once(String::new())
            .chain(self.project_tree.expanded_dirs.iter().cloned())
            .collect();
        cx.spawn(async move |this, cx| {
            let scanned = run_bg(&bg_rt, async move {
                let mut map = HashMap::with_capacity(dirs_to_reload.len());
                for dir in dirs_to_reload {
                    let entries = crate::views::project_files::scan_project_dir(&root, &dir);
                    map.insert(dir, entries);
                }
                map
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                view.project_tree.loading_dirs.clear();
                view.project_tree.dir_cache = scanned;
                view.rebuild_project_flat_rows();
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn toggle_project_dir(&mut self, rel_dir: String, cx: &mut Context<Self>) {
        if !self.project_tree.expanded_dirs.remove(&rel_dir) {
            self.project_tree.expanded_dirs.insert(rel_dir.clone());
            self.ensure_project_dir_loaded_async(rel_dir, cx);
        } else {
            self.rebuild_project_flat_rows();
            cx.notify();
        }
    }

    /// Return the normalized repository-relative path of the active center File or Diff tab.
    pub(crate) fn opened_file_in_project_path(&self) -> Option<String> {
        let raw = match &self.center_tabs.active {
            CenterTab::File(path) => path.as_str(),
            CenterTab::Diff(key) => key.path(),
            CenterTab::GitLog | CenterTab::Terminal(_) => return None,
        };
        let norm = crate::views::project_files::normalize_project_rel_path(raw);
        (!norm.is_empty()).then_some(norm)
    }

    /// Reveal, select, and scroll to the currently opened center file in the Project tree.
    pub(crate) fn select_opened_file_in_project(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_valid_repo {
            return false;
        }
        let Some(target_path) = self.opened_file_in_project_path() else {
            return false;
        };
        let pane_id = ActivePane::LeftDock(ToolPanel::Project);
        if self.shell.speed_search.is_active_for(pane_id) {
            self.shell.speed_search.clear();
        }
        self.project_tree.root_expanded = true;
        self.project_tree.selected_path = Some(target_path.clone());
        self.shell.set_active_pane(pane_id);

        let ancestors = crate::views::project_files::ancestor_dirs_for_path(&target_path);
        for dir in &ancestors {
            if !dir.is_empty() {
                self.project_tree.expanded_dirs.insert(dir.clone());
            }
        }

        let missing_dirs: Vec<String> = ancestors
            .into_iter()
            .filter(|dir| !self.project_tree.dir_cache.contains_key(dir))
            .collect();

        if missing_dirs.is_empty() {
            self.rebuild_project_flat_rows();
            if let Some(virtual_idx) = crate::views::project_files::project_row_virtual_index(
                &self.project_tree.flat_rows,
                &target_path,
            ) {
                self.project_tree
                    .scroll_handle
                    .scroll_to_item(virtual_idx, ScrollStrategy::Center);
            }
            cx.notify();
            return true;
        }

        for dir in &missing_dirs {
            self.project_tree.loading_dirs.insert(dir.clone());
        }
        self.rebuild_project_flat_rows();
        cx.notify();

        let root = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let scanned = run_bg(&bg_rt, async move {
                missing_dirs
                    .into_iter()
                    .map(|dir| {
                        let entries = crate::views::project_files::scan_project_dir(&root, &dir);
                        (dir, entries)
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                for (dir, entries) in scanned {
                    view.project_tree.loading_dirs.remove(&dir);
                    view.project_tree.dir_cache.insert(dir, entries);
                }
                view.evict_collapsed_project_dir_cache();
                view.rebuild_project_flat_rows();
                if let Some(virtual_idx) = crate::views::project_files::project_row_virtual_index(
                    &view.project_tree.flat_rows,
                    &target_path,
                ) {
                    view.project_tree
                        .scroll_handle
                        .scroll_to_item(virtual_idx, ScrollStrategy::Center);
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// Open a deduplicated read-only syntax-highlighted file tab in the center editor tab bar.
    pub(crate) fn open_project_file_tab(&mut self, rel_path: String, cx: &mut Context<Self>) {
        if self
            .center_tabs
            .files
            .iter()
            .any(|t| t.rel_path == rel_path)
        {
            self.center_tabs.active = CenterTab::File(rel_path.clone());
            self.shell.set_active_pane(ActivePane::DiffOrMerge);
            if graft_markdown::is_markdown_path(&rel_path)
                && self.state.markdown_view_mode != crate::views::markdown::MarkdownViewMode::Source
            {
                self.ensure_project_markdown_preview(&rel_path, None, cx);
            }
            self.load_file_tab_git_gutter(rel_path, cx);
            cx.notify();
            return;
        }
        let root = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let rel_bg = rel_path.clone();
        let load_md_preview_single_pass = graft_markdown::is_markdown_path(&rel_path)
            && self.state.markdown_view_mode == crate::views::markdown::MarkdownViewMode::Preview;
        cx.spawn(async move |this, cx| {
            let loaded = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    if load_md_preview_single_pass
                        && let Ok(full) =
                            crate::views::project_files::resolve_repo_file_path(&root, &rel_bg)
                        && let Ok(meta) = std::fs::metadata(&full)
                        && meta.len() as usize <= graft_markdown::MAX_MARKDOWN_PREVIEW_BYTES
                        && let Ok(bytes) = std::fs::read(&full)
                        && !bytes.iter().take(8192).any(|&b| b == 0)
                        && let Ok(text) = String::from_utf8(bytes)
                    {
                        let total_lines = text.lines().count();
                        let doc = Arc::new(graft_markdown::parse(&text));
                        let title = rel_bg.rsplit('/').next().unwrap_or(&rel_bg).to_string();
                        let tab = crate::views::project_files::CenterFileTab {
                            rel_path: rel_bg,
                            title,
                            language: graft_syntax::LanguageId::Markdown,
                            content: crate::views::project_files::FileViewerContent::Text {
                                lines: Vec::new(),
                                syntax_lines: graft_syntax::HighlightedLines::default(),
                                total_lines,
                                truncated: false,
                            },
                            selected_line: None,
                            soft_wrap: false,
                            git_gutter: HashMap::new(),
                        };
                        return (tab, Some((doc, Arc::<str>::from(text))));
                    }
                    let tab = crate::views::project_files::load_readonly_file_tab(&root, &rel_bg);
                    (tab, None)
                })
                .await
                .ok()
            })
            .await
            .ok()
            .flatten();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                if let Some((tab, pre_parsed_md)) = loaded {
                    if !view
                        .center_tabs
                        .files
                        .iter()
                        .any(|t| t.rel_path == rel_path)
                    {
                        const MAX_OPEN_FILE_TABS: usize = 12;
                        while view.center_tabs.files.len() >= MAX_OPEN_FILE_TABS {
                            let dirty_path = view.active_dirty_file_path();
                            let evict_idx =
                                view.center_tabs.files.iter().position(|t| {
                                    dirty_path.as_deref() != Some(t.rel_path.as_str())
                                });
                            if let Some(idx) = evict_idx {
                                let removed = view.center_tabs.files.remove(idx);
                                if let crate::views::project_files::FileViewerContent::Large(h) =
                                    &removed.content
                                {
                                    h.cancel_background_work();
                                }
                                view.center_tabs
                                    .large_scroll_handles
                                    .remove(&removed.rel_path);
                                if view.markdown_previews.remove(&removed.rel_path).is_some() {
                                    view.evict_all_markdown_images(cx);
                                }
                                if view
                                    .center_tabs
                                    .large_editor
                                    .as_ref()
                                    .is_some_and(|(p, _)| p == &removed.rel_path)
                                {
                                    view.center_tabs.large_editor = None;
                                }
                            } else {
                                break;
                            }
                        }
                        let large_to_index = match &tab.content {
                            crate::views::project_files::FileViewerContent::Large(h) => {
                                Some(Arc::clone(h))
                            }
                            _ => None,
                        };
                        view.center_tabs.files.push(tab);
                        if let Some(h) = large_to_index {
                            view.center_tabs
                                .large_scroll_handles
                                .entry(rel_path.clone())
                                .or_default();
                            view.ensure_large_file_indexing(rel_path.clone(), h, cx);
                        }
                    }
                    crate::logging::record_breadcrumb("open_project_file_tab");
                    view.center_tabs.active = CenterTab::File(rel_path.clone());
                    view.evict_inactive_file_tab_lines();
                    view.scroll_center_tabs_to_end();
                    view.shell.set_active_pane(ActivePane::DiffOrMerge);
                    if let Some((doc, src)) = pre_parsed_md {
                        view.markdown_previews.retain(|k, _| k == &rel_path);
                        view.markdown_previews.insert(
                            rel_path.clone(),
                            crate::views::markdown::MarkdownPreviewState::new(doc, src),
                        );
                    } else if graft_markdown::is_markdown_path(&rel_path)
                        && view.state.markdown_view_mode
                            != crate::views::markdown::MarkdownViewMode::Source
                    {
                        view.ensure_project_markdown_preview(&rel_path, None, cx);
                    }
                    view.load_file_tab_git_gutter(rel_path, cx);
                    view.sync_observability_counters();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Single source of truth for the currently dirty file tab (small `IntCodeEditor` OR large `LargeText`).
    pub(crate) fn active_dirty_file_path(&self) -> Option<String> {
        find_active_dirty_file_path(
            self.file_editor.dirty,
            self.file_editor.path.as_deref(),
            &self.center_tabs.files,
        )
    }

    /// Close a closable file tab; prompts if the tab has unsaved edits in the inline or large-file editor.
    pub(crate) fn close_center_file_tab(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        if self.active_dirty_file_path().as_deref() == Some(rel_path) {
            self.modals.pending_confirm = Some(PendingConfirm::CloseDirtyFileTab {
                rel_path: rel_path.to_string(),
            });
            cx.notify();
            return;
        }
        self.force_close_center_file_tab(rel_path, cx);
    }

    pub(crate) fn force_close_center_file_tab(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        let Some(idx) = self
            .center_tabs
            .files
            .iter()
            .position(|t| t.rel_path == rel_path)
        else {
            return;
        };
        let removed = self.center_tabs.files.remove(idx);
        self.center_tabs.large_scroll_handles.remove(rel_path);
        if self.markdown_previews.remove(rel_path).is_some() {
            self.evict_all_markdown_images(cx);
        }
        if self
            .center_tabs
            .large_editor
            .as_ref()
            .is_some_and(|(p, _)| p == rel_path)
        {
            self.center_tabs.large_editor = None;
        }
        let was_large = matches!(
            &removed.content,
            crate::views::project_files::FileViewerContent::Large(_)
        );
        if let crate::views::project_files::FileViewerContent::Large(h) = &removed.content {
            h.cancel_background_work();
        }
        drop(removed);
        if was_large {
            trim_os_working_set();
        }
        if self.file_editor.path.as_deref() == Some(rel_path) {
            self.file_editor.path = None;
            self.file_editor.dirty = false;
            self.file_editor.crlf = false;
        }
        if self.file_editor.loaded_path.as_deref() == Some(rel_path) {
            self.file_editor.loaded_path = None;
        }
        if self.center_tabs.files.is_empty() {
            self.file_editor.release_editor();
        }
        if self.center_tabs.active == CenterTab::File(rel_path.to_string()) {
            if let Some(next_path) = self
                .center_tabs
                .files
                .get(idx)
                .or_else(|| {
                    idx.checked_sub(1)
                        .and_then(|i| self.center_tabs.files.get(i))
                })
                .map(|f| f.rel_path.clone())
            {
                self.activate_center_file_tab(next_path, cx);
                return;
            } else if let Some(last_diff) = self.center_tabs.diffs.last().cloned() {
                self.activate_center_diff_tab(last_diff.key, cx);
                return;
            } else {
                self.diff_right_editor.release_editor();
                self.center_tabs.active = CenterTab::GitLog;
                self.shell
                    .set_active_pane(commit_log_pane_id_for(self.shell.git_log_placement));
                self.clear_diff_data_if_hidden();
                if self.windows.diff.is_none() {
                    trim_os_working_set();
                }
            }
        }
        cx.notify();
    }

    /// Prune auxiliary per-tab caches (`markdown_previews`, `large_scroll_handles`,
    /// `large_editor`) for any file tabs that were removed by batch close operations.
    fn prune_closed_file_tab_resources(&mut self, cx: &mut Context<Self>) {
        let open_paths: HashSet<String> = self
            .center_tabs
            .files
            .iter()
            .map(|t| t.rel_path.clone())
            .collect();
        let md_before = self.markdown_previews.len();
        self.markdown_previews.retain(|k, _| open_paths.contains(k));
        if self.markdown_previews.len() != md_before {
            self.evict_all_markdown_images(cx);
        }
        self.center_tabs
            .large_scroll_handles
            .retain(|k, _| open_paths.contains(k));
        if self
            .center_tabs
            .large_editor
            .as_ref()
            .is_some_and(|(p, _)| !open_paths.contains(p))
        {
            self.center_tabs.large_editor = None;
        }
    }

    /// Synchronize Markdown Rich Diff state whenever the active diff source changes (e.g.
    /// cached diff tab switch or multi-commit compare file selection).
    fn sync_diff_markdown_rich_for_active_source(&mut self, cx: &mut Context<Self>) {
        let is_eligible_md = self.diff_data.large_diff_meta.is_none()
            && !matches!(
                self.diff_data.content,
                DiffContent::Binary | DiffContent::LfsPointer
            )
            && match &self.diff_data.source {
                DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                    graft_markdown::is_markdown_path(path)
                }
                DiffSource::None => false,
            };
        if self.diff_data.markdown_mode == crate::views::markdown::DiffMarkdownMode::Rich {
            if is_eligible_md {
                self.load_diff_markdown_rich_async(cx);
            } else {
                self.diff_data.markdown_mode = crate::views::markdown::DiffMarkdownMode::Code;
                self.clear_diff_markdown_rich(cx);
            }
        } else if self.diff_data.markdown_rich_diff.is_some() {
            self.clear_diff_markdown_rich(cx);
        }
    }

    /// Close all closable center tabs except `keep` (prompts if a dirty file tab would be closed).
    pub(crate) fn close_other_center_tabs(&mut self, keep: &CenterTab, cx: &mut Context<Self>) {
        match keep {
            CenterTab::Diff(keep_key) => {
                self.center_tabs.diffs.retain(|t| &t.key == keep_key);
                let dirty_path = self.active_dirty_file_path();
                self.center_tabs.files.retain(|t| {
                    let keep_tab = dirty_path.as_deref() == Some(t.rel_path.as_str());
                    if !keep_tab
                        && let crate::views::project_files::FileViewerContent::Large(h) = &t.content
                    {
                        h.cancel_background_work();
                    }
                    keep_tab
                });
                self.prune_closed_file_tab_resources(cx);
                if dirty_path.is_none() {
                    self.file_editor.release_editor();
                    self.center_tabs.large_editor = None;
                }
                self.activate_center_diff_tab(keep_key.clone(), cx);
                if let Some(dirty) = dirty_path {
                    self.close_center_file_tab(&dirty, cx);
                }
            }
            CenterTab::File(keep_path) => {
                self.center_tabs.diffs.clear();
                self.diff_right_editor.release_editor();
                let dirty_other = self.active_dirty_file_path().filter(|p| p != keep_path);
                self.center_tabs.files.retain(|t| {
                    let keep_tab = t.rel_path == *keep_path
                        || dirty_other.as_deref() == Some(t.rel_path.as_str());
                    if !keep_tab
                        && let crate::views::project_files::FileViewerContent::Large(h) = &t.content
                    {
                        h.cancel_background_work();
                    }
                    keep_tab
                });
                self.prune_closed_file_tab_resources(cx);
                self.activate_center_file_tab(keep_path.clone(), cx);
                self.clear_diff_data_if_hidden();
                if self.windows.diff.is_none() {
                    trim_os_working_set();
                }
                if let Some(dirty) = dirty_other {
                    self.close_center_file_tab(&dirty, cx);
                }
            }
            CenterTab::Terminal(keep_id) => {
                self.center_tabs.diffs.clear();
                self.diff_right_editor.release_editor();
                let dirty_path = self.active_dirty_file_path();
                self.center_tabs.files.retain(|t| {
                    let keep_tab = dirty_path.as_deref() == Some(t.rel_path.as_str());
                    if !keep_tab
                        && let crate::views::project_files::FileViewerContent::Large(h) = &t.content
                    {
                        h.cancel_background_work();
                    }
                    keep_tab
                });
                self.prune_closed_file_tab_resources(cx);
                if dirty_path.is_none() {
                    self.file_editor.release_editor();
                    self.center_tabs.large_editor = None;
                }
                for tab in &self.center_tabs.terminals {
                    if &tab.id != keep_id {
                        tab.detach(cx);
                    }
                }
                self.center_tabs.terminals.retain(|t| &t.id == keep_id);
                self.center_tabs.active = CenterTab::Terminal(keep_id.clone());
                self.shell.set_active_pane(ActivePane::DiffOrMerge);
                self.clear_diff_data_if_hidden();
                if self.windows.diff.is_none() {
                    trim_os_working_set();
                }
                cx.notify();
                if let Some(dirty) = dirty_path {
                    self.close_center_file_tab(&dirty, cx);
                }
            }
            CenterTab::GitLog => {
                self.close_all_center_tabs(cx);
            }
        }
    }

    /// Ordered list of all closable center tabs in exact visual left-to-right order.
    pub(crate) fn ordered_closable_center_tabs(&self) -> Vec<CenterTab> {
        let mut tabs = Vec::with_capacity(
            self.center_tabs.diffs.len()
                + self.center_tabs.files.len()
                + self.center_tabs.terminals.len(),
        );
        tabs.extend(
            self.center_tabs
                .diffs
                .iter()
                .map(|t| CenterTab::Diff(t.key.clone())),
        );
        tabs.extend(
            self.center_tabs
                .files
                .iter()
                .map(|t| CenterTab::File(t.rel_path.clone())),
        );
        tabs.extend(
            self.center_tabs
                .terminals
                .iter()
                .map(|t| CenterTab::Terminal(t.id.clone())),
        );
        tabs
    }

    /// Count how many closable center tabs appear strictly to the left and right of `anchor`.
    pub(crate) fn center_tab_side_counts(&self, anchor: &CenterTab) -> (usize, usize) {
        let closable = self.ordered_closable_center_tabs();
        if matches!(anchor, CenterTab::GitLog) {
            return (0, closable.len());
        }
        let Some(pos) = closable.iter().position(|t| t == anchor) else {
            return (0, 0);
        };
        (pos, closable.len().saturating_sub(pos + 1))
    }

    fn close_center_tabs_batch(
        &mut self,
        to_close: &[CenterTab],
        fallback_tab: &CenterTab,
        cx: &mut Context<Self>,
    ) {
        if to_close.is_empty() {
            return;
        }
        let mut close_diffs = std::collections::HashSet::new();
        let mut close_files = std::collections::HashSet::new();
        let mut close_terms = std::collections::HashSet::new();
        for tab in to_close {
            match tab {
                CenterTab::Diff(k) => {
                    close_diffs.insert(k.clone());
                }
                CenterTab::File(p) => {
                    close_files.insert(p.clone());
                }
                CenterTab::Terminal(id) => {
                    close_terms.insert(id.clone());
                }
                CenterTab::GitLog => {}
            }
        }

        self.center_tabs
            .diffs
            .retain(|t| !close_diffs.contains(&t.key));
        for tab in &self.center_tabs.terminals {
            if close_terms.contains(&tab.id) {
                tab.detach(cx);
            }
        }
        self.center_tabs
            .terminals
            .retain(|t| !close_terms.contains(&t.id));

        let dirty_to_prompt = self
            .active_dirty_file_path()
            .filter(|dirty_path| close_files.contains(dirty_path));
        self.center_tabs.files.retain(|t| {
            let keep_tab = !close_files.contains(&t.rel_path)
                || dirty_to_prompt.as_deref() == Some(t.rel_path.as_str());
            if !keep_tab
                && let crate::views::project_files::FileViewerContent::Large(h) = &t.content
            {
                h.cancel_background_work();
            }
            keep_tab
        });
        self.prune_closed_file_tab_resources(cx);
        if dirty_to_prompt.is_none()
            && self
                .file_editor
                .path
                .as_ref()
                .is_some_and(|p| close_files.contains(p))
        {
            self.file_editor.path = None;
            self.file_editor.loaded_path = None;
        }
        if self.center_tabs.files.is_empty() {
            self.file_editor.release_editor();
        }

        let active_was_closed = to_close.iter().any(|t| t == &self.center_tabs.active);
        if active_was_closed {
            match fallback_tab {
                CenterTab::Diff(key) => {
                    self.activate_center_diff_tab(key.clone(), cx);
                }
                CenterTab::File(path) => {
                    self.center_tabs.active = CenterTab::File(path.clone());
                    self.shell.set_active_pane(ActivePane::DiffOrMerge);
                }
                CenterTab::Terminal(id) => {
                    self.center_tabs.active = CenterTab::Terminal(id.clone());
                    self.shell.set_active_pane(ActivePane::DiffOrMerge);
                }
                CenterTab::GitLog => {
                    self.center_tabs.active = CenterTab::GitLog;
                    self.shell
                        .set_active_pane(commit_log_pane_id_for(self.shell.git_log_placement));
                }
            }
        }

        cx.notify();
        if let Some(dirty) = dirty_to_prompt {
            self.close_center_file_tab(&dirty, cx);
        }
    }

    /// Close all closable center tabs positioned strictly to the left of `anchor`.
    pub(crate) fn close_center_tabs_to_left(&mut self, anchor: &CenterTab, cx: &mut Context<Self>) {
        if matches!(anchor, CenterTab::GitLog) {
            return;
        }
        let closable = self.ordered_closable_center_tabs();
        let Some(pos) = closable.iter().position(|t| t == anchor) else {
            return;
        };
        self.close_center_tabs_batch(&closable[..pos], anchor, cx);
    }

    /// Close all closable center tabs positioned strictly to the right of `anchor`.
    pub(crate) fn close_center_tabs_to_right(
        &mut self,
        anchor: &CenterTab,
        cx: &mut Context<Self>,
    ) {
        if matches!(anchor, CenterTab::GitLog) {
            self.close_all_center_tabs(cx);
            return;
        }
        let closable = self.ordered_closable_center_tabs();
        let Some(pos) = closable.iter().position(|t| t == anchor) else {
            return;
        };
        self.close_center_tabs_batch(&closable[pos + 1..], anchor, cx);
    }

    /// Close all closable center Diff and File tabs, returning focus to pinned `Git Log`.
    pub(crate) fn close_all_center_tabs(&mut self, cx: &mut Context<Self>) {
        self.center_tabs.diffs.clear();
        for tab in &self.center_tabs.terminals {
            tab.detach(cx);
        }
        self.center_tabs.terminals.clear();
        let dirty_path = self.active_dirty_file_path();
        self.center_tabs
            .files
            .retain(|t| dirty_path.as_deref() == Some(t.rel_path.as_str()));
        self.markdown_previews
            .retain(|k, _| dirty_path.as_deref() == Some(k.as_str()));
        self.diff_data.markdown_mode = crate::views::markdown::DiffMarkdownMode::Code;
        self.clear_diff_markdown_rich(cx);
        self.diff_right_editor.release_editor();
        if dirty_path.is_none() {
            self.file_editor.release_editor();
            self.center_tabs.large_editor = None;
            self.center_tabs.active = CenterTab::GitLog;
            self.shell
                .set_active_pane(commit_log_pane_id_for(self.shell.git_log_placement));
        }
        self.clear_diff_data_if_hidden();
        if self.windows.diff.is_none() {
            trim_os_working_set();
        }
        cx.notify();
        if let Some(dirty) = dirty_path {
            self.close_center_file_tab(&dirty, cx);
        }
    }

    /// Open Settings directly on a specific category (e.g. `SettingsCategory::Editor`).
    pub(crate) fn open_settings_at(&mut self, category: SettingsCategory, cx: &mut Context<Self>) {
        self.settings_overlay.category = category;
        if !self.settings_overlay.open {
            self.toggle_settings(cx);
        } else {
            self.open_or_focus_dialog_window(DialogWindowKind::Settings, cx);
            cx.notify();
        }
    }

    /// Open the current project repository root directory in the OS file manager (Explorer / Finder).
    pub(crate) fn open_repo_root_in_file_manager(&mut self, cx: &mut Context<Self>) {
        let root = self.active_repo_path();
        let target = std::fs::canonicalize(&root).unwrap_or(root);
        #[cfg(target_os = "windows")]
        let target_arg = {
            let s = target.to_string_lossy();
            s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
        };
        #[cfg(target_os = "windows")]
        let res = std::process::Command::new("explorer")
            .arg(target_arg)
            .spawn();
        #[cfg(target_os = "macos")]
        let res = std::process::Command::new("open").arg(&target).spawn();
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let res = std::process::Command::new("xdg-open").arg(&target).spawn();
        if let Err(err) = res {
            self.status_message = format!("Failed to open file manager: {err}");
            cx.notify();
        }
    }

    /// Toggle collapsing/restoring both left and right side docks when double-clicking a center tab.
    pub(crate) fn toggle_side_panels_for_editor_focus(&mut self, cx: &mut Context<Self>) {
        if self.shell.active_left_panel.is_some() || self.shell.active_right_panel.is_some() {
            self.saved_side_panels =
                Some((self.shell.active_left_panel, self.shell.active_right_panel));
            self.shell.active_left_panel = None;
            self.shell.active_right_panel = None;
        } else if let Some((left, right)) = self.saved_side_panels.take() {
            self.shell.active_left_panel = left;
            self.shell.active_right_panel = right;
        }
        self.persist_state();
        cx.notify();
    }

    fn next_diff_tab_seq(&mut self) -> u64 {
        self.center_tabs.diff_access_seq = self.center_tabs.diff_access_seq.wrapping_add(1);
        self.center_tabs.diff_access_seq
    }

    /// Evict heavy diff payloads (raw bytes, parsed hunks, syntax/render caches) from
    /// oversized inactive tabs immediately and from least-recently-used inactive tabs
    /// once more than `MAX_CACHED_DIFF_TABS` remain cached.
    fn evict_excess_diff_tab_caches(&mut self, active_key: &DiffTabKey) {
        let mut cached: Vec<(usize, u64)> = Vec::new();
        for (idx, tab) in self.center_tabs.diffs.iter_mut().enumerate() {
            if &tab.key == active_key || matches!(tab.source, DiffSource::None) {
                continue;
            }
            let raw_bytes = match &tab.source {
                DiffSource::WorkingFile {
                    old_bytes,
                    new_bytes,
                    ..
                }
                | DiffSource::CommitFile {
                    old_bytes,
                    new_bytes,
                    ..
                } => old_bytes.len() + new_bytes.len(),
                DiffSource::None => 0,
            };
            if raw_bytes > MAX_INACTIVE_DIFF_TAB_BYTES {
                tab.source = DiffSource::None;
                tab.content = DiffContent::Empty;
                tab.syntax_cache = None;
                tab.render_cache = None;
            } else {
                cached.push((idx, tab.last_used_seq));
            }
        }
        let keep_inactive = MAX_CACHED_DIFF_TABS.saturating_sub(1);
        if cached.len() <= keep_inactive {
            return;
        }
        cached.sort_by_key(|&(_, seq)| seq);
        let to_evict = cached.len() - keep_inactive;
        for (idx, _) in cached.into_iter().take(to_evict) {
            if let Some(tab) = self.center_tabs.diffs.get_mut(idx) {
                tab.source = DiffSource::None;
                tab.content = DiffContent::Empty;
                tab.syntax_cache = None;
                tab.render_cache = None;
            }
        }
    }

    /// Persist the current diff state into the matching open center Diff tab cache.
    pub(crate) fn sync_diff_tab_cache(&mut self, key: &DiffTabKey) {
        let next_seq = self.next_diff_tab_seq();
        if let Some(tab) = self.center_tabs.diffs.iter_mut().find(|t| &t.key == key) {
            tab.source = self.diff_data.source.clone();
            tab.content = self.diff_data.content.clone();
            tab.large_diff_meta = self.diff_data.large_diff_meta;
            tab.syntax_cache = self.diff_data.syntax_cache.clone();
            tab.render_cache = self.diff_data.render_cache.clone();
            tab.last_used_seq = next_seq;
        }
        self.evict_excess_diff_tab_caches(key);
    }

    /// Open (or focus & refresh) the dedicated IntelliJ-style separate Diff window,
    /// closing the in-window Diff tab so the detached window is the single active Diff view.
    pub(crate) fn open_diff_in_separate_window(&mut self, cx: &mut Context<Self>) {
        if let CenterTab::Diff(key) = self.center_tabs.active.clone() {
            if let Some(idx) = self.center_tabs.diffs.iter().position(|t| t.key == key) {
                self.center_tabs.diffs.remove(idx);
            }
            self.center_tabs.active = CenterTab::GitLog;
            self.shell
                .set_active_pane(commit_log_pane_id_for(self.shell.git_log_placement));
            cx.notify();
        }
        if let Some(handle) = self.windows.diff {
            let reused = handle
                .update(cx, |_, window, _| {
                    window.activate_window();
                    window.refresh();
                })
                .is_ok();
            if reused {
                return;
            }
            self.windows.diff = None;
        }

        let main_entity = cx.entity().clone();
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1200.0), px(780.0)),
                cx,
            ))),
            ..TitleBar::window_options()
        };
        if let Some(tb) = options.titlebar.as_mut() {
            tb.title = Some("Diff – Graft".into());
        }
        let task = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| DetachedDiffWindow::new(main_entity.clone(), cx));
            cx.new(|cx| Root::new(view, window, cx))
        });
        cx.spawn(async move |this, cx| match task.await {
            Ok(handle) => {
                let _ = this.update(cx, |view, _| {
                    view.windows.diff = Some(handle.into());
                    crate::logging::record_breadcrumb("open_detached_diff_window");
                    view.sync_observability_counters();
                });
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to open separate diff window");
            }
        })
        .detach();
    }

    pub(crate) fn recompute_diff(&mut self) {
        if self.diff_data.large_diff_meta.is_some() {
            // Streaming large diffs do not buffer full `old_bytes`/`new_bytes` in RAM;
            // keep their already-streamed hunks intact.
            self.invalidate_continuous_diff_state();
            return;
        }
        // Immediately drop previous syntax & render caches to obey memory budget.
        self.diff_data.syntax_cache = None;
        self.diff_data.render_cache = None;
        self.invalidate_continuous_diff_state();
        let (path, old_bytes, new_bytes) = match &self.diff_data.source {
            DiffSource::None => {
                self.diff_data.content = DiffContent::Empty;
                return;
            }
            DiffSource::WorkingFile {
                path,
                old_bytes,
                new_bytes,
                ..
            }
            | DiffSource::CommitFile {
                path,
                old_bytes,
                new_bytes,
                ..
            } => (path.as_str(), old_bytes.as_ref(), new_bytes.as_ref()),
        };

        if is_binary_or_non_utf8(old_bytes) || is_binary_or_non_utf8(new_bytes) {
            self.diff_data.content = DiffContent::Binary;
            return;
        }
        let old_text = String::from_utf8_lossy(old_bytes);
        let new_text = String::from_utf8_lossy(new_bytes);
        if is_git_lfs_pointer(&old_text) || is_git_lfs_pointer(&new_text) {
            self.diff_data.content = DiffContent::LfsPointer;
            return;
        }
        let t_diff = std::time::Instant::now();
        let hunks = build_unified_hunks(&old_text, &new_text, self.diff_data.options);
        if hunks.is_empty() {
            self.diff_data.content = DiffContent::Empty;
        } else {
            let lang = detect_language(Path::new(path), new_text.lines().next());
            let t_syntax = std::time::Instant::now();
            self.diff_data.syntax_cache = Some(Arc::new(
                crate::views::diff::build_diff_syntax_cache(&old_text, &new_text, lang),
            ));
            graft_observability::record_op(
                graft_observability::schema::OpCategory::Syntax,
                "diff_syntax_highlight",
                t_syntax.elapsed().as_millis() as u64,
                true,
                Some((old_text.lines().count() + new_text.lines().count()) as u64),
            );
            self.diff_data.render_cache = Some(Arc::new(
                crate::views::diff::DiffRenderCache::from_hunks(&hunks),
            ));
            self.diff_data.content = DiffContent::Hunks(Arc::new(hunks));
        }
        graft_observability::record_op(
            graft_observability::schema::OpCategory::Diff,
            "recompute_diff",
            t_diff.elapsed().as_millis() as u64,
            true,
            Some((old_bytes.len() + new_bytes.len()) as u64),
        );
        if let CenterTab::Diff(active_key) = self.center_tabs.active.clone() {
            self.sync_diff_tab_cache(&active_key);
        }
    }

    pub(crate) fn sync_merge_editor_from_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, session)) = self.merge.active.as_ref() else {
            return;
        };
        let preview = session.render_preview_text();
        let display = preview.strip_suffix('\n').unwrap_or(&preview).to_string();
        let editor = self.ensure_merge_editor(window, cx);
        self.merge.editor_syncing = true;
        editor.update(cx, |ed, cx| {
            ed.set_value(display, window, cx);
        });
        self.merge.editor_syncing = false;
    }

    pub(crate) fn attach_merge_editor(
        &mut self,
        editor: Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        let sub = cx.subscribe(
            &editor,
            |this: &mut Self, editor, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && !this.merge.editor_syncing {
                    let current = editor.read(cx).value().to_string();
                    if let Some((_, session)) = this.merge.active.as_mut()
                        && session.sync_manual_document(&current)
                    {
                        cx.notify();
                    }
                }
            },
        );
        self.merge.editor_sub = Some(sub);
        self.merge.editor = Some(editor);
    }

    pub(crate) fn ensure_merge_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        if let Some(editor) = self.merge.editor.as_ref() {
            return editor.clone();
        }
        let editor = cx.new(|cx| create_code_editor(window, cx));
        self.attach_merge_editor(editor.clone(), cx);
        editor
    }

    pub(crate) fn ensure_file_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        if let Some(editor) = self.file_editor.editor.as_ref() {
            return editor.clone();
        }
        let editor = cx.new(|cx| create_code_editor(window, cx));
        let sub = cx.subscribe(&editor, |this: &mut Self, ed, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && !this.file_editor.syncing
                && let Some(path) = this.file_editor.path.clone()
            {
                if !this.file_editor.dirty {
                    this.file_editor.dirty = true;
                    cx.notify();
                }
                if graft_markdown::is_markdown_path(&path)
                    && this.state.markdown_view_mode
                        == crate::views::markdown::MarkdownViewMode::Split
                {
                    let state = ed.read(cx);
                    let value = state.value().to_string();
                    let cursor_line = state.cursor_position().line as usize;
                    this.schedule_split_markdown_reparse(path, value, Some(cursor_line), cx);
                }
            }
        });
        self.file_editor.editor_sub = Some(sub);
        self.file_editor.editor = Some(editor.clone());
        editor
    }

    pub(crate) fn ensure_diff_right_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        if let Some(editor) = self.diff_right_editor.editor.as_ref() {
            return editor.clone();
        }
        let editor = cx.new(|cx| create_code_editor(window, cx));
        let sub = cx.subscribe(&editor, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && !this.diff_right_editor.syncing
                && this.diff_right_editor.path.is_some()
                && !this.diff_right_editor.dirty
            {
                this.diff_right_editor.dirty = true;
                this.notify_diff_viewer(cx);
            }
        });
        self.diff_right_editor.editor_sub = Some(sub);
        self.diff_right_editor.editor = Some(editor.clone());
        editor
    }

    pub(crate) fn drain_agent_events(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let mut changed = false;
        let mut exited_ids = Vec::new();
        let mut terminal_actions = Vec::new();
        for id in ids {
            if let Some(tab) = self.center_tabs.terminals.iter_mut().find(|t| t.id == *id) {
                let outcome = tab
                    .view
                    .update(cx, |pane, pane_cx| pane.drain_stream(pane_cx));
                // Only notify GraftWindow when tab-level metadata (state/alive) changes;
                // normal PTY grid output repaints only the isolated TerminalPaneView entity.
                if outcome.metadata_changed {
                    tab.state = outcome.state;
                    tab.alive = outcome.alive;
                    changed = true;
                }
                if !outcome.pending_actions.is_empty() {
                    terminal_actions.extend(outcome.pending_actions);
                }
            }
            if let Some(handle) = self.agents.handles.get_mut(id) {
                let events = handle.poll_events();
                if !events.is_empty()
                    && let Some(agent) = self.workbench.agents.iter_mut().find(|a| a.id == *id)
                {
                    for ev in events {
                        match ev {
                            AgentProcessEvent::Output(line) => {
                                agent.ingest_pty_output(&format!("{line}\n"));
                            }
                            AgentProcessEvent::Exited(code) => {
                                agent.ingest_pty_output(&format!(
                                    "\x1b]7501;done\x07[Process exited: {code:?}]\n"
                                ));
                                exited_ids.push(id.clone());
                            }
                        }
                    }
                    changed = true;
                }
            }
        }
        for id in exited_ids {
            self.agents.handles.remove(&id);
        }
        for action in terminal_actions {
            match action {
                crate::views::terminal::TerminalPaneAction::OpenFile { path, line } => {
                    let repo_root = self.active_repo_path();
                    let rel = if Path::new(&path).is_absolute() {
                        Path::new(&path)
                            .strip_prefix(&repo_root)
                            .ok()
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .unwrap_or(path)
                    } else {
                        path
                    };
                    if repo_root.join(&rel).is_file() {
                        self.open_project_file_tab(rel.clone(), cx);
                        if let Some(ln) = line
                            && let Some(tab) = self
                                .center_tabs
                                .files
                                .iter_mut()
                                .find(|t| t.rel_path == rel)
                        {
                            tab.selected_line = Some(ln);
                        }
                        changed = true;
                    }
                }
                crate::views::terminal::TerminalPaneAction::Restart(tab_id) => {
                    self.restart_terminal_tab(&tab_id, cx);
                    changed = true;
                }
                crate::views::terminal::TerminalPaneAction::Close(tab_id) => {
                    self.close_center_terminal_tab(&tab_id, cx);
                    changed = true;
                }
            }
        }
        if changed {
            self.workbench.agents.sort_by_key(|a| a.state);
            self.sync_status_bar();
            cx.notify();
        }
    }

    #[allow(dead_code)]
    pub(crate) fn register_agent_preset(&mut self, preset: AgentPreset, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            self.status_message = translate("project.no_repo");
            cx.notify();
            return;
        }
        let wt_path = self.active_repo_path();
        let id = format!("agent-{}", self.agents.next_seq);
        self.agents.next_seq += 1;
        let spec = preset.launch_spec(&wt_path, Vec::new());
        let mut agent = ManagedAgent::new(id.clone(), spec);
        agent.ingest_pty_output(&format!(
            "\x1b]7501;idle\x07[{}] Bound to worktree: {}\n",
            preset.display_name(),
            wt_path.display()
        ));
        self.workbench.agents.push(agent);
        self.workbench.agents.sort_by_key(|a| a.state);
        self.agents.selected_id = Some(id);
        self.shell.active_right_panel = Some(RightPanel::AgentLogs);
        self.sync_status_bar();
        cx.notify();
    }

    pub(crate) fn action_start_agent(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if self.agents.handles.contains_key(&agent_id) {
            self.status_message = format!("Agent {agent_id} is already running");
            cx.notify();
            return;
        }
        let Some(agent) = self.workbench.agents.iter_mut().find(|a| a.id == agent_id) else {
            return;
        };
        let wake_tx = self.agents.wake_tx.clone();
        let wake_id = agent_id.clone();
        match AgentProcessHandle::spawn_with_wakeup(
            &agent.spec,
            Arc::new(move || {
                let _ = wake_tx.send(wake_id.clone());
            }),
        ) {
            Ok(handle) => {
                agent.ingest_pty_output(&format!(
                    "\x1b]7501;working\x07[Started: {} {}]\n",
                    agent.spec.program,
                    agent.spec.args.join(" ")
                ));
                self.agents.handles.insert(agent_id.clone(), handle);
                self.status_message = format!("Started agent {}", agent.spec.name);
            }
            Err(e) => {
                agent.ingest_pty_output(&format!(
                    "\x1b]7501;idle\x07[Spawn failed for '{}': {e}]\n",
                    agent.spec.program
                ));
                self.status_message = format!("Failed to start {}: {e}", agent.spec.program);
            }
        }
        self.workbench.agents.sort_by_key(|a| a.state);
        self.sync_status_bar();
        cx.notify();
    }

    pub(crate) fn action_stop_agent(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if let Some(mut handle) = self.agents.handles.remove(&agent_id) {
            let _ = handle.send_interrupt_or_stop();
        }
        if let Some(agent) = self.workbench.agents.iter_mut().find(|a| a.id == agent_id) {
            agent.ingest_pty_output("\x1b]7501;idle\x07[Stopped by user]\n");
            self.status_message = format!("Stopped agent {}", agent.spec.name);
        }
        self.workbench.agents.sort_by_key(|a| a.state);
        self.sync_status_bar();
        cx.notify();
    }

    pub(crate) fn action_send_agent_text(
        &mut self,
        agent_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }
        if let Some(handle) = self.agents.handles.get_mut(&agent_id) {
            match handle.send_input(&text) {
                Ok(()) => {
                    if let Some(agent) = self.workbench.agents.iter_mut().find(|a| a.id == agent_id)
                    {
                        agent.ingest_pty_output(&format!("> {text}\n"));
                    }
                    self.status_message = "Sent input to agent".to_string();
                }
                Err(e) => {
                    self.status_message = format!("Failed to send input: {e}");
                }
            }
        } else {
            self.status_message = "Agent is not running; click Start first".to_string();
        }
        cx.notify();
    }

    pub(crate) fn action_send_agent_input(
        &mut self,
        agent_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.agents.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.agents.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.action_send_agent_text(agent_id, text, cx);
    }

    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = match self.settings.theme_mode {
            IntUiMode::Dark => IntUiMode::Light,
            IntUiMode::Light => IntUiMode::Dark,
        };
        self.set_theme_mode(next, cx);
    }

    pub(crate) fn set_theme_mode(&mut self, mode: IntUiMode, cx: &mut Context<Self>) {
        self.settings.theme_mode = mode;
        apply_intui_mode(mode, cx);
        self.persist_settings();
        cx.notify();
    }

    pub(crate) fn toggle_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.settings.locale {
            AppLocale::En => AppLocale::ZhCn,
            AppLocale::ZhCn => AppLocale::En,
        };
        self.set_locale(next, window, cx);
    }

    pub(crate) fn set_locale(
        &mut self,
        locale: AppLocale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.locale = locale;
        apply_intui_locale(locale);
        crate::app_menu::refresh_app_menus(locale, cx);
        self.commit_composer.input.update(cx, |input, cx| {
            input.set_placeholder(translate("changes.commit_placeholder"), window, cx);
        });
        self.commit_composer.author_input.update(cx, |input, cx| {
            input.set_placeholder(translate("changes.opt_author_placeholder"), window, cx);
        });
        self.palette.input.update(cx, |input, cx| {
            input.set_placeholder(translate("palette.search_placeholder"), window, cx);
        });
        self.branch_picker.input.update(cx, |input, cx| {
            input.set_placeholder(translate("toolbar.picker_search"), window, cx);
        });
        self.branches_tree.search_input.update(cx, |input, cx| {
            input.set_placeholder(translate("branches.search_placeholder"), window, cx);
        });
        self.worktree_inputs.branch_input.update(cx, |input, cx| {
            input.set_placeholder(translate("worktree.branch_placeholder"), window, cx);
        });
        self.agents.input.update(cx, |input, cx| {
            input.set_placeholder(translate("agent.input_placeholder"), window, cx);
        });
        self.commit_log_filter.input.update(cx, |input, cx| {
            input.set_placeholder(translate("commit_log.filter_placeholder"), window, cx);
        });
        self.settings_overlay.search_input.update(cx, |input, cx| {
            input.set_placeholder(translate("settings.search_placeholder"), window, cx);
        });
        self.welcome.search_input.update(cx, |input, cx| {
            input.set_placeholder(translate("welcome.search_recent"), window, cx);
        });
        let linked_wt_count = self
            .workbench
            .worktrees
            .iter()
            .filter(|wt| !wt.is_main)
            .count();
        self.status_message = if self.has_valid_repo {
            format!(
                "{} {} · {} {}",
                self.workbench.commits.len(),
                translate("status.commits_loaded"),
                linked_wt_count,
                translate("status.worktrees_loaded"),
            )
        } else {
            translate("project.no_repo")
        };
        self.persist_settings();
        cx.notify();
    }

    pub(crate) fn set_compact_density(&mut self, compact: bool, cx: &mut Context<Self>) {
        self.settings.compact_density = compact;
        self.shell.set_compact_density(compact);
        self.persist_settings();
        cx.notify();
    }

    pub(crate) fn toggle_git_log_placement(&mut self, cx: &mut Context<Self>) {
        self.shell.toggle_git_log_placement();
        self.settings.git_log_placement_bottom =
            self.shell.git_log_placement == GitLogPlacement::BottomDock;
        self.persist_settings();
        self.persist_state();
        cx.notify();
    }

    pub(crate) fn set_git_log_placement(
        &mut self,
        placement: GitLogPlacement,
        cx: &mut Context<Self>,
    ) {
        self.shell.set_git_log_placement(placement);
        self.settings.git_log_placement_bottom = placement == GitLogPlacement::BottomDock;
        self.persist_settings();
        cx.notify();
    }

    pub(crate) fn refresh_recent_repo_meta(&mut self, cx: &mut Context<Self>) {
        let mut targets: Vec<(String, PathBuf)> = self
            .state
            .recent_repos
            .iter()
            .map(|repo_str| {
                (
                    crate::config::normalize_repo_key(repo_str),
                    PathBuf::from(repo_str),
                )
            })
            .collect();
        if self.has_valid_repo {
            let cur = self.repo_root.to_string_lossy().to_string();
            let key = crate::config::normalize_repo_key(&cur);
            targets.push((key, self.repo_root.clone()));
        }
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let probed = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    targets
                        .into_iter()
                        .map(|(key, path)| (key, ops::probe_repo_fast(&path)))
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |view, cx| {
                view.project_picker.recent_repo_meta.clear();
                for (key, info) in probed {
                    view.project_picker.recent_repo_meta.insert(key, info);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn probe_meta_for(&self, repo_path: &str) -> ops::ProjectProbeInfo {
        let key = crate::config::normalize_repo_key(repo_path);
        self.project_picker
            .recent_repo_meta
            .get(&key)
            .cloned()
            .unwrap_or(ops::ProjectProbeInfo {
                exists: true,
                is_git_repo: true,
                branch: None,
            })
    }

    pub(crate) fn create_project_group(&mut self, name: String, cx: &mut Context<Self>) {
        if self.state.create_project_group(name) {
            self.persist_state();
            cx.notify();
        }
    }

    pub(crate) fn rename_project_group(
        &mut self,
        old_name: &str,
        new_name: String,
        cx: &mut Context<Self>,
    ) {
        if self.state.rename_project_group(old_name, new_name) {
            self.persist_state();
            cx.notify();
        }
    }

    pub(crate) fn delete_project_group(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.state.delete_project_group(name) {
            self.persist_state();
            cx.notify();
        }
    }

    pub(crate) fn toggle_project_group_collapsed(&mut self, name: &str, cx: &mut Context<Self>) {
        self.state.toggle_project_group_collapsed(name);
        self.persist_state();
        cx.notify();
    }

    pub(crate) fn assign_repo_to_group(
        &mut self,
        repo_path: &str,
        group_name: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.state.assign_repo_to_group(repo_path, group_name);
        self.persist_state();
        cx.notify();
    }

    pub(crate) fn prompt_init_repository(&mut self, cx: &mut Context<Self>) {
        self.project_picker.open = false;
        self.branch_picker.open = false;
        self.palette.open = false;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(translate("project.init_dialog_title"))),
        });
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let chosen = match rx.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let Some(chosen) = chosen else {
                return;
            };
            let chosen_bg = chosen.clone();
            let res = run_bg(
                &bg_rt,
                async move { ops::init_repository(&chosen_bg).await },
            )
            .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(Ok(root)) => view.request_open_repository(root, cx),
                Ok(Err(err)) => {
                    let msg = err.to_string();
                    view.open_repo_error = Some(msg.clone());
                    view.status_message = msg;
                    cx.notify();
                }
                Err(err) => {
                    let msg = err.to_string();
                    view.open_repo_error = Some(msg.clone());
                    view.status_message = msg;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_clone_repository(
        &mut self,
        url: String,
        target_dir: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let bg_rt = Arc::clone(&self.bg_rt);
        self.status_message = format!("Cloning {url}...");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let url_bg = url.clone();
            let target_bg = target_dir.clone();
            let res = run_bg(&bg_rt, async move {
                ops::clone_repository(&url_bg, &target_bg).await
            })
            .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(Ok(root)) => view.request_open_repository(root, cx),
                Ok(Err(err)) => {
                    let msg = err.to_string();
                    view.open_repo_error = Some(msg.clone());
                    view.status_message = msg;
                    cx.notify();
                }
                Err(err) => {
                    let msg = err.to_string();
                    view.open_repo_error = Some(msg.clone());
                    view.status_message = msg;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn toggle_project_picker(&mut self, cx: &mut Context<Self>) {
        self.project_picker.open = !self.project_picker.open;
        if self.project_picker.open {
            self.close_transient_popovers();
            self.refresh_recent_repo_meta(cx);
            self.branch_picker.open = false;
            self.terminal_launcher.open = false;
            self.palette.open = false;
            self.project_picker.selected_idx = 0;
            if self.settings_overlay.open {
                self.cancel_settings_draft(None, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn prompt_open_repository(&mut self, cx: &mut Context<Self>) {
        self.project_picker.open = false;
        self.branch_picker.open = false;
        self.palette.open = false;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(translate("project.open_dialog_title"))),
        });
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let chosen = match rx.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let Some(chosen) = chosen else {
                return;
            };
            let chosen_bg = chosen.clone();
            let resolved = run_bg(&bg_rt, async move {
                graft_git_core::cli::resolve_git_toplevel(&chosen_bg).await
            })
            .await
            .ok()
            .flatten();

            let _ = this.update(cx, |view, cx| {
                if let Some(root) = resolved {
                    view.request_open_repository(root, cx);
                } else {
                    let msg = format!(
                        "{}: {}",
                        translate("project.not_git_repo"),
                        chosen.display()
                    );
                    view.open_repo_error = Some(msg.clone());
                    view.status_message = msg;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_recent_repository(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.project_picker.open = false;
        self.branch_picker.open = false;
        self.palette.open = false;
        let bg_rt = Arc::clone(&self.bg_rt);
        let path_bg = path.clone();
        cx.spawn(async move |this, cx| {
            let resolved = run_bg(&bg_rt, async move {
                graft_git_core::cli::resolve_git_toplevel(&path_bg).await
            })
            .await
            .ok()
            .flatten();
            let _ = this.update(cx, |view, cx| {
                if let Some(root) = resolved {
                    view.request_open_repository(root, cx);
                } else {
                    let msg = format!("{}: {}", translate("project.not_git_repo"), path.display());
                    view.open_repo_error = Some(msg.clone());
                    view.status_message = msg;
                    view.refresh_recent_repo_meta(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn remove_recent_repository(&mut self, path: &str, cx: &mut Context<Self>) {
        self.state.remove_recent_repo(path);
        let _ = save_json_atomic(&self.state_path, &self.state);
        cx.notify();
    }

    /// Reset all per-repository session state, caches, active drags, filters, and transient overlays.
    fn reset_repo_session_state(&mut self, cx: &mut Context<Self>) {
        for (_, mut handle) in self.agents.handles.drain() {
            let _ = handle.send_interrupt_or_stop();
        }
        self.repo_generation = self.repo_generation.wrapping_add(1);
        self.open_repo_error = None;
        self.workbench = WorkbenchState::default();
        self.is_loading = false;
        self.reload_pending = false;
        self.diff_data.request_seq = self.diff_data.request_seq.wrapping_add(1);
        self.commit_log_paging.has_more = false;
        self.commit_log_paging.is_loading_more = false;
        self.commit_log_paging.auto_load_watermark = 0;
        self.commit_selection.selected_oid = None;
        self.commit_selection.selected_oids.clear();
        self.commit_selection.anchor_oid = None;
        self.modals.commit_compare = None;
        self.modals.branch_filter_modal = None;
        self.commit_selection.details = None;
        self.commit_selection.selected_file = None;
        self.commit_selection.details_cache.clear();
        self.markdown_previews.clear();
        self.diff_data.markdown_mode = crate::views::markdown::DiffMarkdownMode::Code;
        self.diff_data.markdown_rich_diff = None;
        self.diff_data.large_diff_meta = None;
        self.diff_data.large_conflict_notice = None;
        self.evict_all_markdown_images(cx);
        self.commit_selection.details_cache.shrink_to_fit();
        self.commit_selection.file_pair_cache.clear();
        self.commit_selection.file_pair_cache.shrink_to_fit();
        self.selected_file_path = None;
        self.agents.selected_id = None;
        self.diff_data.source = DiffSource::None;
        self.diff_data.content = DiffContent::Empty;
        self.diff_data.syntax_cache = None;
        self.diff_data.render_cache = None;
        self.invalidate_continuous_diff_state();
        *self.commit_log_paging.render_cache.borrow_mut() = None;
        self.diff_data.active_hunk_idx = 0;
        self.diff_data.blame_lines.clear();
        self.diff_data.blame_lines.shrink_to_fit();
        self.diff_data.blame_loaded_for = None;
        self.repo_data.stashes.clear();
        self.repo_data.shelves.clear();
        self.repo_data.tags.clear();
        self.branches_tree.only_favorites = false;
        self.branches_tree.selected_branch = None;
        self.branches_tree.head_selected = false;
        self.branches_tree.search_query.clear();
        self.modals.pending_prompt = None;
        self.modals.pending_reset = None;
        self.modals.pending_push = None;
        self.modals.pending_rebase = None;
        self.modals.pending_remotes = None;
        self.modals.patch_preview = None;
        self.repo_data.op_state = None;
        self.repo_data.remotes.clear();
        self.modals.revision_browser = None;
        for tab in &self.center_tabs.files {
            if let crate::views::project_files::FileViewerContent::Large(h) = &tab.content {
                h.cancel_background_work();
            }
        }
        self.center_tabs.diffs.clear();
        self.center_tabs.files.clear();
        self.center_tabs.large_editor = None;
        self.center_tabs.large_scroll_handles.clear();
        self.center_tabs.tab_overflow_open = false;
        self.file_editor.release_editor();
        self.diff_right_editor.release_editor();
        self.file_find.open = false;
        self.file_find.query.clear();
        self.file_find.match_idx = 0;
        self.file_find.case_sensitive = false;
        self.file_find.regex = false;
        self.file_find.replace_open = false;
        self.file_find.replace_query.clear();
        self.file_find.goto_open = false;
        self.project_tree.expanded_dirs.clear();
        self.project_tree.dir_cache.clear();
        self.project_tree.dir_cache.shrink_to_fit();
        self.project_tree.loading_dirs.clear();
        self.project_tree.flat_rows.clear();
        self.project_tree.flat_rows.shrink_to_fit();
        self.project_tree.git_tint_files.clear();
        self.project_tree.git_tint_dirs.clear();
        self.project_tree.selected_path = None;
        self.center_tabs.active = CenterTab::GitLog;
        self.merge.active = None;
        self.merge.active_chunk_id = None;
        self.merge.syntax_cache = None;
        self.merge.release_editor();
        self.repo_data.console_logs.clear();
        self.repo_data.console_logs.shrink_to_fit();
        self.repo_data.reflog_entries.clear();
        self.repo_data.reflog_entries.shrink_to_fit();
        self.modals.pending_confirm = None;
        self.modals.pending_open_project = None;
        self.modals.pending_confirm_exit = None;
        self.changes_tree.selected_node = None;
        self.changes_tree.checked_paths.clear();
        trim_os_working_set();
        self.changes_tree.known_status_paths.clear();
        self.changes_tree.cache_key = None;
        self.changes_tree.flat_cache = Arc::new(crate::views::changes::ChangesFlatCache::default());
        self.changes_tree.status_rev = self.changes_tree.status_rev.wrapping_add(1);
        self.changes_tree.collapsed_dirs_rev = self.changes_tree.collapsed_dirs_rev.wrapping_add(1);
        self.changes_tree.ignored_group_expanded = false;
        self.commit_composer.more_menu_open = false;
        self.changes_tree.view_options_open = false;
        self.commit_composer.amend_target_open = false;
        self.commit_composer.msg_actions_open = false;
        self.commit_composer.options_open = false;
        self.commit_composer.pending_input_clear = false;
        self.commit_composer.pending_input_replace = None;
        self.commit_composer.pending_author_clear = true;
        self.commit_composer.drag_start = None;
        self.commit_composer.amend_commit = false;
        self.commit_composer.signoff = false;
        self.commit_composer.no_verify = false;
        self.commit_composer.template_text = None;
        self.commit_composer.template_applied_once = false;
        self.commit_composer.pending_input_restore = None;
        self.commit_composer.hook_output = None;
        self.commit_composer.hook_failed = false;
        self.commit_composer.hook_output_expanded = false;
        self.commit_log_filter.current_branch_only = false;
        self.commit_log_filter.branch_filter = None;
        self.commit_log_filter.branch_filter_tip = None;
        self.diff_data.compare_labels = None;
        self.commit_log_filter.query.clear();
        self.commit_log_filter.author_filter = None;
        self.commit_log_filter.date_filter = CommitDateFilter::All;
        self.commit_log_filter.path_filter = None;
        self.commit_log_filter.path_filter_oids = None;
        self.commit_log_filter.multi_branch_filter.clear();
        self.changes_tree.collapsed_dirs.clear();
        self.branches_tree.collapsed_dirs.clear();
        self.branches_tree.favorites.clear();
        self.commit_details_ui.collapsed_file_dirs.clear();
        self.commit_details_ui.trailers_expanded = false;
        self.commit_log_filter.col_drag = None;
        self.commit_details_ui.drag = None;
        self.diff_viewport.split_drag = None;
        self.close_transient_popovers();
        self.project_picker.open = false;
        self.branch_picker.open = false;
        self.palette.open = false;
        self.shell.workspace_mode = WorkspaceMode::Workbench;
    }

    /// Return repositories currently open in *other* `GraftWindow` OS windows.
    pub(crate) fn other_open_project_repos(&self, cx: &App) -> Vec<String> {
        let Some(reg) = cx.try_global::<ProjectWindowsRegistry>() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (win_id, _, weak) in &reg.windows {
            if *win_id == self.own_window_id {
                continue;
            }
            if let Some(entity) = weak.upgrade() {
                let other = entity.read(cx);
                if other.has_valid_repo {
                    let path_str = other.repo_root.to_string_lossy().to_string();
                    if !out.iter().any(|p: &String| {
                        crate::views::toolbar::same_repo_path(Path::new(p), &other.repo_root)
                    }) {
                        out.push(path_str);
                    }
                }
            }
        }
        out
    }

    /// Propagate committed settings to all other open project windows without double-borrowing `self`.
    pub(crate) fn sync_settings_to_other_windows(&self, cx: &mut Context<Self>) {
        let Some(reg) = cx.try_global::<ProjectWindowsRegistry>() else {
            return;
        };
        let others: Vec<WeakEntity<GraftWindow>> = reg
            .windows
            .iter()
            .filter(|(id, _, _)| *id != self.own_window_id)
            .map(|(_, _, w)| w.clone())
            .collect();
        if others.is_empty() {
            return;
        }
        let next_settings = self.settings.clone();
        cx.spawn(async move |_, cx| {
            cx.update(|app_cx| {
                for weak in others {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(app_cx, |view, cx| {
                            view.settings = next_settings.clone();
                            view.apply_settings_runtime(&next_settings, None, cx);
                            cx.notify();
                        });
                    }
                }
            });
        })
        .detach();
    }

    /// Propagate updated recent repositories list to all other open project windows.
    fn sync_recent_repos_to_other_windows(&self, cx: &mut Context<Self>) {
        let Some(reg) = cx.try_global::<ProjectWindowsRegistry>() else {
            return;
        };
        let others: Vec<WeakEntity<GraftWindow>> = reg
            .windows
            .iter()
            .filter(|(id, _, _)| *id != self.own_window_id)
            .map(|(_, _, w)| w.clone())
            .collect();
        if others.is_empty() {
            return;
        }
        let recent = self.state.recent_repos.clone();
        cx.spawn(async move |_, cx| {
            cx.update(|app_cx| {
                for weak in others {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(app_cx, |view, cx| {
                            view.state.recent_repos = recent.clone();
                            view.refresh_recent_repo_meta(cx);
                            cx.notify();
                        });
                    }
                }
            });
        })
        .detach();
    }

    /// User-facing entry point for opening a repository following IntelliJ IDEA's multi-window UX:
    /// - On the Welcome Dashboard (`!has_valid_repo`), opens immediately in this window.
    /// - If already open in this window, closes popovers without prompting.
    /// - If already open in another window, activates/focuses that existing window.
    /// - Otherwise follows `settings.open_project_in` (`Ask` -> modal, `NewWindow`, or `ThisWindow`).
    pub(crate) fn request_open_repository(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.close_transient_popovers();
        self.project_picker.open = false;
        self.branch_picker.open = false;
        self.palette.open = false;

        if !self.has_valid_repo {
            self.open_repository(root, cx);
            return;
        }
        if crate::views::toolbar::same_repo_path(&self.repo_root, &root) {
            cx.notify();
            return;
        }

        // If another window already has this project open, activate that window directly (IDEA parity).
        let existing_handle = cx.try_global::<ProjectWindowsRegistry>().and_then(|reg| {
            reg.windows.iter().find_map(|(win_id, handle, weak)| {
                if *win_id == self.own_window_id {
                    return None;
                }
                let entity = weak.upgrade()?;
                let other = entity.read(cx);
                (other.has_valid_repo
                    && crate::views::toolbar::same_repo_path(&other.repo_root, &root))
                .then_some(*handle)
            })
        });
        if let Some(handle) = existing_handle {
            cx.spawn(async move |_, cx| {
                cx.update(|app_cx| {
                    let _ = handle.update(app_cx, |_, window, _| {
                        window.activate_window();
                    });
                });
            })
            .detach();
            cx.notify();
            return;
        }

        match self.settings.open_project_in {
            ProjectOpenBehavior::ThisWindow => self.open_repository(root, cx),
            ProjectOpenBehavior::NewWindow => self.open_repository_in_new_window(root, cx),
            ProjectOpenBehavior::Ask => {
                self.modals.pending_open_project = Some(PendingOpenProjectModal {
                    repo_root: root,
                    dont_ask_again: false,
                });
                cx.notify();
            }
        }
    }

    /// Confirm the IntelliJ IDEA "Open Project" dialog choice (`This Window` vs `New Window`),
    /// persisting `settings.open_project_in` when "Don't ask again" is checked.
    pub(crate) fn action_confirm_open_project(
        &mut self,
        in_new_window: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.modals.pending_open_project.take() else {
            return;
        };
        if modal.dont_ask_again {
            self.settings.open_project_in = if in_new_window {
                ProjectOpenBehavior::NewWindow
            } else {
                ProjectOpenBehavior::ThisWindow
            };
            if let Some(draft) = self.settings_overlay.draft.as_mut() {
                draft.open_project_in = self.settings.open_project_in;
            }
            self.persist_settings();
            self.sync_settings_to_other_windows(cx);
        }
        if in_new_window {
            self.open_repository_in_new_window(modal.repo_root, cx);
        } else {
            self.open_repository(modal.repo_root, cx);
        }
    }

    /// Open `root` in a brand-new independent OS `GraftWindow` without disturbing this window.
    pub(crate) fn open_repository_in_new_window(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        crate::logging::record_breadcrumb(format!(
            "open_repository_in_new_window root={}",
            root.display()
        ));
        self.state.record_recent_repo(&root);
        self.refresh_recent_repo_meta(cx);
        self.persist_state();
        self.sync_recent_repos_to_other_windows(cx);

        let settings_path = self.settings_path.clone();
        let state_path = self.state_path.clone();
        let settings = self.settings.clone();
        let mut next_state = self.state.clone();
        next_state.last_repo_path = Some(root.display().to_string());
        let cascade_index = cx
            .try_global::<ProjectWindowsRegistry>()
            .map(|r| r.windows.len())
            .unwrap_or(1);

        cx.spawn(async move |_, cx| {
            cx.update(|app_cx| {
                open_project_window_for_repo(
                    Some(root),
                    settings_path,
                    state_path,
                    settings,
                    next_state,
                    cascade_index,
                    app_cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_repository(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        crate::logging::record_breadcrumb(format!("open_repository root={}", root.display()));
        self.repo_root = root.clone();
        self.has_valid_repo = true;
        self.reset_repo_session_state(cx);
        self.ensure_project_dir_loaded_async(String::new(), cx);
        self.state.record_recent_repo(&root);
        self.refresh_recent_repo_meta(cx);
        self.sync_status_after_worktree_change();
        self.persist_state();
        self.sync_recent_repos_to_other_windows(cx);
        self.retarget_fs_watcher();
        self.reload_repo(cx);
        cx.notify();
    }

    pub(crate) fn close_repository(&mut self, cx: &mut Context<Self>) {
        self.repo_root = PathBuf::new();
        self.has_valid_repo = false;
        self.fs_watcher.watcher = None;
        self.reset_repo_session_state(cx);
        self.state.last_repo_path = None;
        self.status_message = translate("project.no_repo");
        self.sync_status_after_worktree_change();
        self.persist_state();
        cx.notify();
    }

    /// Intercept OS close (`×` / `Alt+F4` / `Cmd+W`) on the last open project window so the
    /// user sees an IntelliJ IDEA-style Confirm Exit dialog before the entire app terminates.
    pub(crate) fn handle_window_should_close(
        &mut self,
        live_project_windows: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(dirty_path) = self.active_dirty_file_path()
            && should_prompt_unsaved_on_window_close(true, self.allow_close_without_confirm)
        {
            self.close_transient_popovers();
            self.project_picker.open = false;
            self.branch_picker.open = false;
            self.modals.pending_confirm = Some(PendingConfirm::CloseDirtyFileTab {
                rel_path: dirty_path,
            });
            cx.notify();
            return false;
        }
        if should_prompt_confirm_exit(
            self.has_valid_repo,
            self.settings.confirm_before_exit,
            self.allow_close_without_confirm,
            live_project_windows,
        ) {
            self.close_transient_popovers();
            self.project_picker.open = false;
            self.branch_picker.open = false;
            self.modals.pending_confirm_exit =
                Some(crate::window_state::PendingConfirmExitModal::default());
            cx.notify();
            return false;
        }
        true
    }

    /// Execute the Confirm Exit dialog's primary action, persisting "Do not ask me again"
    /// when checked and cleanly closing all windows + exiting Graft.
    pub(crate) fn action_confirm_exit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.modals.pending_confirm_exit.take() else {
            return;
        };
        if modal.dont_ask_again {
            self.settings.confirm_before_exit = false;
            if let Some(draft) = self.settings_overlay.draft.as_mut() {
                draft.confirm_before_exit = false;
            }
            self.persist_settings();
            self.sync_settings_to_other_windows(cx);
        }
        self.allow_close_without_confirm = true;
        if cx.has_global::<ProjectWindowsRegistry>() {
            cx.global_mut::<ProjectWindowsRegistry>().quitting = true;
        }
        let mut child_handles: Vec<AnyWindowHandle> = Vec::new();
        if let Some(diff_h) = self.windows.diff.take() {
            child_handles.push(diff_h);
        }
        for (_, h) in self.windows.dialogs.drain() {
            child_handles.push(h);
        }
        self.windows.dialogs_opening.clear();
        for handle in child_handles {
            let _ = handle.update(cx, |_, w, _| w.remove_window());
        }
        window.remove_window();
        cx.quit();
    }

    pub(crate) fn toggle_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            self.toggle_project_picker(cx);
            return;
        }
        self.branch_picker.open = !self.branch_picker.open;
        if self.branch_picker.open {
            self.close_transient_popovers();
            self.project_picker.open = false;
            self.terminal_launcher.open = false;
            self.palette.open = false;
            if self.settings_overlay.open {
                self.cancel_settings_draft(Some(window), cx);
            }
            self.branch_picker.query.clear();
            self.branch_picker.selected_idx = 0;
            self.branch_picker.input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus_handle(cx).focus(window, cx);
            });
            self.load_tags(cx);
            self.load_submodules(cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.open = !self.palette.open;
        if self.palette.open {
            self.close_transient_popovers();
            self.project_picker.open = false;
            self.branch_picker.open = false;
            if self.settings_overlay.open {
                self.cancel_settings_draft(Some(window), cx);
            }
            self.palette.query.clear();
            self.palette.selected_idx = 0;
            self.palette.input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus_handle(cx).focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(crate) fn close_transient_popovers(&mut self) -> bool {
        let had_any = self.commit_composer.history_open
            || self.commit_composer.split_menu_open
            || self.commit_composer.more_menu_open
            || self.changes_tree.view_options_open
            || self.commit_composer.amend_target_open
            || self.commit_composer.msg_actions_open
            || self.commit_composer.options_open
            || self.commit_log_filter.branch_menu_open
            || self.commit_log_filter.branch_submenu.is_some()
            || self.commit_log_filter.author_menu_open
            || self.commit_log_filter.date_menu_open
            || self.commit_log_filter.presentation_menu_open
            || self.commit_log_filter.overflow_open
            || self.commit_log_filter.search_history_open
            || self.commit_details_ui.view_menu_open
            || self.diff_opts.highlight_menu_open
            || self.diff_opts.scope_menu_open
            || self.diff_opts.settings_menu_open
            || self.welcome.open_dropdown.is_some()
            || self.commit_log_filter.ref_overflow_oid.is_some()
            || self.context_menu.is_some();
        self.commit_composer.history_open = false;
        self.commit_composer.split_menu_open = false;
        self.commit_composer.more_menu_open = false;
        self.changes_tree.view_options_open = false;
        self.commit_composer.amend_target_open = false;
        self.commit_composer.msg_actions_open = false;
        self.commit_composer.options_open = false;
        self.commit_log_filter.branch_menu_open = false;
        self.commit_log_filter.branch_submenu = None;
        self.commit_log_filter.author_menu_open = false;
        self.commit_log_filter.date_menu_open = false;
        self.commit_log_filter.presentation_menu_open = false;
        self.commit_log_filter.overflow_open = false;
        self.commit_log_filter.search_history_open = false;
        self.commit_details_ui.view_menu_open = false;
        self.diff_opts.highlight_menu_open = false;
        self.diff_opts.scope_menu_open = false;
        self.diff_opts.settings_menu_open = false;
        self.welcome.open_dropdown = None;
        self.commit_log_filter.ref_overflow_oid = None;
        self.commit_log_filter.ref_overflow_pos = None;
        self.context_menu = None;
        had_any
    }

    pub(crate) fn show_toast(
        &mut self,
        kind: graft_ui_shell::components::IntBannerKind,
        title: impl Into<String>,
        body: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.show_toast_inner(kind, title.into(), body, false, cx);
    }

    #[allow(dead_code)]
    pub(crate) fn show_system_toast(
        &mut self,
        kind: graft_ui_shell::components::IntBannerKind,
        title: impl Into<String>,
        body: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.show_toast_inner(kind, title.into(), body, true, cx);
    }

    pub(crate) fn show_balloon_toast(
        &mut self,
        kind: graft_ui_shell::components::IntBannerKind,
        title: impl Into<String>,
        body: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.show_toast_inner(kind, title.into(), body, false, cx);
    }

    fn show_toast_inner(
        &mut self,
        kind: graft_ui_shell::components::IntBannerKind,
        title: String,
        body: Option<String>,
        allow_system_notification: bool,
        cx: &mut Context<Self>,
    ) {
        if allow_system_notification && self.settings.enable_system_notifications {
            crate::notifications::send_system_notification(title.clone(), body.clone());
        }
        if !self.settings.display_balloon_notifications {
            return;
        }
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        self.active_toast = Some(ToastNotification {
            id: seq,
            kind,
            title,
            body,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |view, cx| {
                if view.active_toast.as_ref().is_some_and(|t| t.id == seq) {
                    view.active_toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn push_toast(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        is_error: bool,
        cx: &mut Context<Self>,
    ) {
        let kind = if is_error {
            graft_ui_shell::components::IntBannerKind::Error
        } else {
            graft_ui_shell::components::IntBannerKind::Info
        };
        let body_str = body.into();
        let body_opt = if body_str.is_empty() {
            None
        } else {
            Some(body_str)
        };
        self.show_toast(kind, title, body_opt, cx);
    }

    pub(crate) fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        if self.active_toast.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn open_context_menu(
        &mut self,
        left_px: f32,
        top_px: f32,
        target: ContextMenuTarget,
        cx: &mut Context<Self>,
    ) {
        self.close_transient_popovers();
        self.context_menu = Some(ActiveContextMenu {
            left_px,
            top_px,
            target,
        });
        cx.notify();
    }

    pub(crate) fn copy_to_clipboard(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.show_balloon_toast(
            graft_ui_shell::components::IntBannerKind::Info,
            translate("toast.copied"),
            Some(text),
            cx,
        );
    }

    pub(crate) fn copy_to_clipboard_silent(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Copy the active pane's selected entity to clipboard (IntelliJ IDEA parity):
    /// - `Ctrl/Cmd+C` (`extended == false`): primary value (branch name, commit hash, relative path, worktree path).
    /// - `Ctrl/Cmd+Shift+C` (`extended == true`): secondary value (`<short_oid> <summary>`, absolute path, worktree branch).
    pub(crate) fn copy_contextual_selection(
        &mut self,
        extended: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.has_valid_repo {
            return false;
        }
        let repo_root = self.active_repo_path();
        let copied: Option<String> = match self.shell.active_pane {
            ActivePane::LeftDock(ToolPanel::Branches) => {
                self.branches_tree.selected_branch.clone().or_else(|| {
                    self.branches_tree.head_selected.then(|| {
                        self.workbench
                            .active_worktree()
                            .and_then(|wt| wt.branch.clone())
                            .unwrap_or_else(|| "HEAD".to_string())
                    })
                })
            }
            ActivePane::LeftDock(ToolPanel::Commit) => match &self.changes_tree.selected_node {
                Some(ChangesSelection::File(path)) => {
                    Some(format_path_copy_text(&repo_root, path, extended))
                }
                Some(ChangesSelection::Dir { key, .. }) if !key.is_empty() => {
                    Some(format_path_copy_text(&repo_root, key, extended))
                }
                _ => self
                    .selected_file_path
                    .as_deref()
                    .map(|p| format_path_copy_text(&repo_root, p, extended)),
            },
            ActivePane::LeftDock(ToolPanel::Project) => self
                .project_tree
                .selected_path
                .as_deref()
                .map(|p| format_path_copy_text(&repo_root, p, extended)),
            ActivePane::LeftDock(ToolPanel::Worktrees) => {
                self.workbench.active_worktree().map(|wt| {
                    if extended {
                        wt.branch
                            .clone()
                            .unwrap_or_else(|| wt.path.display().to_string())
                    } else {
                        wt.path.display().to_string()
                    }
                })
            }
            ActivePane::CommitLog | ActivePane::BottomDock(BottomPanel::GitLog) => {
                format_commit_copy_text(
                    &self.workbench.commits,
                    &self.commit_selection.selected_oids,
                    self.commit_selection.selected_oid.as_deref(),
                    extended,
                )
            }
            ActivePane::DiffOrMerge | ActivePane::RightDock(RightPanel::Diff) => {
                let path = match &self.center_tabs.active {
                    CenterTab::File(p) => Some(p.as_str()),
                    _ => match &self.diff_data.source {
                        DiffSource::WorkingFile { path, .. }
                        | DiffSource::CommitFile { path, .. } => Some(path.as_str()),
                        DiffSource::None => self.selected_file_path.as_deref(),
                    },
                };
                path.map(|p| format_path_copy_text(&repo_root, p, extended))
            }
            _ => None,
        };

        if let Some(text) = copied.filter(|s| !s.is_empty()) {
            self.copy_to_clipboard(text, cx);
            true
        } else {
            false
        }
    }

    pub(crate) fn toggle_changes_tree_view(&mut self, cx: &mut Context<Self>) {
        self.state.changes_tree_view = !self.state.changes_tree_view;
        crate::logging::record_breadcrumb(format!(
            "toggle_changes_tree_view tree={}",
            self.state.changes_tree_view
        ));
        self.persist_state();
        cx.notify();
    }

    pub(crate) fn toggle_changes_show_ignored(&mut self, cx: &mut Context<Self>) {
        self.state.changes_show_ignored = !self.state.changes_show_ignored;
        crate::logging::record_breadcrumb(format!(
            "toggle_changes_show_ignored show={}",
            self.state.changes_show_ignored
        ));
        self.persist_state();
        self.reload_active_worktree_status(cx);
        cx.notify();
    }

    /// Return the working-tree path of the active center editor/diff tab if it appears in `status_entries`.
    pub(crate) fn opened_file_in_changes_path(&self) -> Option<String> {
        let candidate = match &self.center_tabs.active {
            CenterTab::File(path) => path.as_str(),
            CenterTab::Diff(key) => {
                if let Some(tab) = self.center_tabs.diffs.iter().find(|t| t.key == *key)
                    && let DiffSource::WorkingFile { path, .. } = &tab.source
                {
                    path.as_str()
                } else {
                    return None;
                }
            }
            CenterTab::GitLog | CenterTab::Terminal(_) => return None,
        };
        let norm = candidate.replace('\\', "/");
        self.workbench
            .active_context()
            .and_then(|ctx| {
                ctx.status_entries
                    .iter()
                    .find(|e| e.path.replace('\\', "/") == norm)
            })
            .map(|e| e.path.clone())
    }

    /// Reveal and select the currently opened center file inside the Commit Changes tree.
    pub(crate) fn select_opened_file_in_changes(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(found_path) = self.opened_file_in_changes_path() else {
            return false;
        };
        let is_untracked = self
            .workbench
            .active_context()
            .and_then(|ctx| ctx.status_entries.iter().find(|e| e.path == found_path))
            .is_some_and(|e| {
                e.staged.is_none()
                    && e.unstaged == Some(graft_git_core::pool::ChangeKind::Untracked)
            });
        let is_ignored = self
            .workbench
            .active_context()
            .and_then(|ctx| ctx.status_entries.iter().find(|e| e.path == found_path))
            .is_some_and(|e| {
                e.staged.is_none() && e.unstaged == Some(graft_git_core::pool::ChangeKind::Ignored)
            });
        if is_ignored {
            self.changes_tree.ignored_group_expanded = true;
        } else if is_untracked {
            self.changes_tree.unversioned_group_expanded = true;
        } else {
            self.changes_tree.changes_group_expanded = true;
        }
        self.changes_tree.collapsed_dirs.clear();
        self.changes_tree.collapsed_dirs_rev = self.changes_tree.collapsed_dirs_rev.wrapping_add(1);
        self.selected_file_path = Some(found_path.clone());
        self.changes_tree.selected_node = Some(ChangesSelection::File(found_path.clone()));
        self.shell
            .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
        self.ensure_changes_flat_cache();
        let target_row_idx = self.workbench.active_context().and_then(|ctx| {
            self.changes_tree.flat_cache.rows.iter().position(|row| {
                matches!(
                    row,
                    crate::views::changes::FlattenedChangeRow::File { entry_idx, .. }
                        if ctx
                            .status_entries
                            .get(*entry_idx as usize)
                            .is_some_and(|e| e.path == found_path)
                )
            })
        });
        if let Some(row_idx) = target_row_idx {
            self.changes_tree
                .scroll_handle
                .scroll_to_item(row_idx, ScrollStrategy::Center);
        }
        cx.notify();
        true
    }

    pub(crate) fn action_rollback_targets(
        &mut self,
        targets: Vec<ops::RollbackTarget>,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() || !self.has_valid_repo {
            return;
        }
        let repo = self.active_repo_path();
        let total = targets.len();
        self.run_git_write_action(
            format!("rollback {total} file(s)"),
            format!("Rolling back {total} file(s)..."),
            async move {
                let summary = ops::rollback_entries(&repo, &targets).await?;
                let mut parts = Vec::new();
                if summary.reverted > 0 {
                    parts.push(format!("reverted {}", summary.reverted));
                }
                if summary.unstaged > 0 {
                    parts.push(format!("unstaged {}", summary.unstaged));
                }
                if summary.deleted > 0 {
                    parts.push(format!("deleted {}", summary.deleted));
                }
                Ok(if parts.is_empty() {
                    "Nothing to roll back".to_string()
                } else {
                    format!("Rolled back: {}", parts.join(", "))
                })
            },
            cx,
        );
    }

    pub(crate) fn start_log_column_drag(
        &mut self,
        col: LogColumn,
        start_x: f32,
        cx: &mut Context<Self>,
    ) {
        let start_w = match col {
            LogColumn::Author => self.state.log_col_author_px,
            LogColumn::Date => self.state.log_col_date_px,
            LogColumn::Hash => self.state.log_col_hash_px,
        };
        self.commit_log_filter.col_drag = Some((col, start_x, start_w));
        cx.notify();
    }

    pub(crate) fn update_log_column_drag(&mut self, current_x: f32, cx: &mut Context<Self>) {
        let Some((col, start_x, start_w)) = self.commit_log_filter.col_drag else {
            return;
        };
        // Dragging the left separator of a right-aligned column leftward increases its width.
        let delta = (start_x - current_x).round() as i32;
        let next = (start_w as i32 + delta).max(0) as u32;
        let changed = match col {
            LogColumn::Author => {
                let prev = self.state.log_col_author_px;
                self.state.set_log_col_author_px(next);
                self.state.log_col_author_px != prev
            }
            LogColumn::Date => {
                let prev = self.state.log_col_date_px;
                self.state.set_log_col_date_px(next);
                self.state.log_col_date_px != prev
            }
            LogColumn::Hash => {
                let prev = self.state.log_col_hash_px;
                self.state.set_log_col_hash_px(next);
                self.state.log_col_hash_px != prev
            }
        };
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn close_commit_anchored_popovers(&mut self) -> bool {
        let had = self.commit_composer.more_menu_open
            || self.changes_tree.view_options_open
            || self.commit_composer.amend_target_open
            || self.commit_composer.history_open
            || self.commit_composer.msg_actions_open;
        self.commit_composer.more_menu_open = false;
        self.changes_tree.view_options_open = false;
        self.commit_composer.amend_target_open = false;
        self.commit_composer.history_open = false;
        self.commit_composer.msg_actions_open = false;
        had
    }

    pub(crate) fn load_head_commit_message_into_composer(
        &mut self,
        enable_amend: bool,
        cx: &mut Context<Self>,
    ) {
        if enable_amend {
            self.commit_composer.amend_commit = true;
        }
        if !self.has_valid_repo {
            cx.notify();
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let msg = run_bg(&bg_rt, async move {
                ops::read_head_commit_message(&repo).await.ok()
            })
            .await
            .ok()
            .flatten();
            if let Some(full_msg) = msg {
                let _ = this.update(cx, |view, cx| {
                    if view.repo_generation != req_gen || !view.has_valid_repo {
                        return;
                    }
                    view.commit_composer.pending_input_replace = Some(full_msg);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn start_commit_composer_drag(
        &mut self,
        start_y: f32,
        effective_start_h: u32,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        self.commit_composer.drag_start = Some((start_y, effective_start_h, scale.max(0.5)));
        cx.notify();
    }

    pub(crate) fn update_commit_composer_drag(&mut self, current_y: f32, cx: &mut Context<Self>) {
        let Some((start_y, start_h, scale)) = self.commit_composer.drag_start else {
            return;
        };
        // Dragging upward (smaller Y) expands the Commit Message composer height (1:1 in logical pixels).
        let delta = ((start_y - current_y) / scale).round() as i32;
        let next = (start_h as i32 + delta).clamp(
            crate::config::COMMIT_COMPOSER_HEIGHT_MIN_PX as i32,
            crate::config::COMMIT_COMPOSER_HEIGHT_MAX_PX as i32,
        ) as u32;
        if next != self.state.commit_composer_height_px {
            self.state.commit_composer_height_px = next;
            cx.notify();
        }
    }

    pub(crate) fn finish_commit_composer_drag(&mut self, cx: &mut Context<Self>) {
        if self.commit_composer.drag_start.take().is_some() {
            self.persist_state();
            cx.notify();
        }
    }

    pub(crate) fn finish_log_column_drag(&mut self, cx: &mut Context<Self>) {
        if self.commit_log_filter.col_drag.take().is_some() {
            self.persist_state();
            cx.notify();
        }
    }

    pub(crate) fn is_any_drag_active(&self) -> bool {
        self.commit_log_filter.col_drag.is_some()
            || self.commit_details_ui.drag.is_some()
            || self.commit_composer.drag_start.is_some()
            || self.diff_viewport.split_drag.is_some()
            || self.push_split_drag.is_some()
            || self.diff_viewport.hscroll_drag.is_some()
            || self.diff_viewport.selecting_lines
    }

    pub(crate) fn cancel_blame_hover(&mut self) {
        self.blame_hover.hover_gen = self.blame_hover.hover_gen.wrapping_add(1);
        self.blame_hover.hover_pending = None;
    }

    pub(crate) fn dismiss_blame_popover(&mut self, cx: &mut Context<Self>) {
        self.cancel_blame_hover();
        self.blame_hover.dismiss_gen = self.blame_hover.dismiss_gen.wrapping_add(1);
        self.blame_hover.popover_hovered = false;
        if self.blame_hover.popover.take().is_some() {
            cx.notify();
        }
    }

    /// Schedule an auto-dismiss after leaving a blame gutter cell or the blame popover card,
    /// giving a short 220ms grace window so the user can smoothly move the cursor from the
    /// gutter cell into the popover without losing it.
    pub(crate) fn schedule_blame_popover_dismiss(&mut self, cx: &mut Context<Self>) {
        if self.blame_hover.popover.is_none() || self.blame_hover.popover_hovered {
            return;
        }
        self.blame_hover.dismiss_gen = self.blame_hover.dismiss_gen.wrapping_add(1);
        let dismiss_gen = self.blame_hover.dismiss_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(220))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.blame_hover.dismiss_gen == dismiss_gen
                    && !this.blame_hover.popover_hovered
                    && this.blame_hover.popover.take().is_some()
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn set_blame_popover_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.blame_hover.popover_hovered = hovered;
        if hovered {
            self.blame_hover.dismiss_gen = self.blame_hover.dismiss_gen.wrapping_add(1);
        } else {
            self.schedule_blame_popover_dismiss(cx);
        }
    }

    pub(crate) fn schedule_blame_hover(
        &mut self,
        popover: ActiveBlamePopover,
        cx: &mut Context<Self>,
    ) {
        if self.is_any_drag_active() {
            self.dismiss_blame_popover(cx);
            return;
        }
        // Entering/moving across a blame cell cancels any pending leave-dismiss timer.
        self.blame_hover.dismiss_gen = self.blame_hover.dismiss_gen.wrapping_add(1);
        if self
            .blame_hover
            .popover
            .as_ref()
            .is_some_and(|p| p.oid == popover.oid)
        {
            return;
        }
        if self
            .blame_hover
            .hover_pending
            .as_ref()
            .is_some_and(|p| p.oid == popover.oid)
        {
            // Update the pending cursor anchor without resetting the dwell timer.
            self.blame_hover.hover_pending = Some(popover);
            return;
        }
        self.blame_hover.hover_gen = self.blame_hover.hover_gen.wrapping_add(1);
        let hover_gen = self.blame_hover.hover_gen;
        self.blame_hover.hover_pending = Some(popover);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(550))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.blame_hover.hover_gen == hover_gen
                    && !this.is_any_drag_active()
                    && let Some(pending) = this.blame_hover.hover_pending.take()
                {
                    this.blame_hover.popover = Some(pending);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn begin_commit_details_drag(
        &mut self,
        start_y: f32,
        effective_start_h: f32,
        scale: f32,
        max_h: f32,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_blame_popover(cx);
        let eff_max = max_h.max(crate::views::diff::COMMIT_DETAILS_MIN_HEIGHT_PX);
        self.commit_details_ui.drag = Some((start_y, effective_start_h, scale.max(0.5), eff_max));
        cx.notify();
    }

    pub(crate) fn update_commit_details_drag(&mut self, current_y: f32, cx: &mut Context<Self>) {
        let Some((start_y, start_h, scale, max_h)) = self.commit_details_ui.drag else {
            return;
        };
        // Dragging the horizontal splitter upward increases the bottom Commit Details pane height
        // 1:1 with the mouse cursor in window pixels (dividing by `ui_scale` to match `p.s(...)`).
        let delta_logical = (start_y - current_y) / scale;
        let next = (start_h + delta_logical)
            .clamp(crate::views::diff::COMMIT_DETAILS_MIN_HEIGHT_PX, max_h);
        if (next - self.commit_details_ui.height_px).abs() >= 0.5 {
            self.commit_details_ui.height_px = next;
            cx.notify();
        }
    }

    pub(crate) fn finish_commit_details_drag(&mut self, cx: &mut Context<Self>) {
        if self.commit_details_ui.drag.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn begin_diff_split_drag(
        &mut self,
        start_x: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vp_w = f32::from(window.viewport_size().width);
        let is_detached = self.windows.diff == Some(window.window_handle());
        let pane_w = if is_detached {
            (vp_w - 24.0).max(240.0)
        } else {
            let left_w = if self.shell.active_left_panel.is_some() {
                self.shell.docks.left_width_px as f32
            } else {
                0.0
            };
            let right_w = if self.shell.active_right_panel.is_some() {
                self.shell.docks.right_width_px as f32
            } else {
                0.0
            };
            if matches!(self.center_tabs.active, CenterTab::Diff(_))
                || self.shell.git_log_placement == GitLogPlacement::BottomDock
            {
                (vp_w - left_w - right_w - 116.0).max(240.0)
            } else {
                (right_w - 32.0).max(240.0)
            }
        };
        self.dismiss_blame_popover(cx);
        self.diff_viewport.split_drag = Some((start_x, self.diff_viewport.split_ratio, pane_w));
        cx.notify();
    }

    pub(crate) fn update_diff_split_drag(&mut self, current_x: f32, cx: &mut Context<Self>) {
        let Some((start_x, start_ratio, pane_w)) = self.diff_viewport.split_drag else {
            return;
        };
        let next = crate::views::diff::clamp_diff_split_ratio(
            start_ratio + (current_x - start_x) / pane_w.max(1.0),
        );
        if (next - self.diff_viewport.split_ratio).abs() >= 0.002 {
            self.diff_viewport.split_ratio = next;
            cx.notify();
        }
    }

    pub(crate) fn finish_diff_split_drag(&mut self, cx: &mut Context<Self>) {
        if self.diff_viewport.split_drag.take().is_some() {
            self.persist_state();
            cx.notify();
        }
    }

    pub(crate) fn begin_push_split_drag(&mut self, start_x: f32, cx: &mut Context<Self>) {
        if let Some(m) = self.modals.pending_push.as_ref() {
            self.push_split_drag = Some((start_x, m.split_right_width_px));
            cx.notify();
        }
    }

    pub(crate) fn update_push_split_drag(&mut self, current_x: f32, cx: &mut Context<Self>) {
        let Some((start_x, start_right_w)) = self.push_split_drag else {
            return;
        };
        if let Some(m) = self.modals.pending_push.as_mut() {
            let scale = (self.settings.ui_zoom_percent as f32 / 100.0).max(0.5);
            let delta_logical = (current_x - start_x) / scale;
            let next = (start_right_w - delta_logical).clamp(220.0, 620.0);
            if (next - m.split_right_width_px).abs() >= 0.5 {
                m.split_right_width_px = next;
                cx.notify();
            }
        }
    }

    pub(crate) fn finish_push_split_drag(&mut self, cx: &mut Context<Self>) {
        if self.push_split_drag.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn reset_push_split_width(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.modals.pending_push.as_mut() {
            m.split_right_width_px = 370.0;
            cx.notify();
        }
    }

    pub(crate) fn reset_diff_split_ratio(&mut self, cx: &mut Context<Self>) {
        self.diff_viewport.split_ratio = 0.5;
        self.diff_viewport.split_drag = None;
        self.persist_state();
        cx.notify();
    }

    pub(crate) fn reset_log_column_width(&mut self, col: LogColumn, cx: &mut Context<Self>) {
        let defaults = AppState::default();
        match col {
            LogColumn::Author => self.state.log_col_author_px = defaults.log_col_author_px,
            LogColumn::Date => self.state.log_col_date_px = defaults.log_col_date_px,
            LogColumn::Hash => self.state.log_col_hash_px = defaults.log_col_hash_px,
        }
        self.persist_state();
        cx.notify();
    }

    /// Apply visual preview of a candidate `AppSettings` without persisting to disk.
    pub(crate) fn apply_settings_runtime(
        &mut self,
        target: &AppSettings,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        apply_intui_mode(target.theme_mode, cx);
        apply_intui_typography(
            target.ui_zoom_percent,
            target.ui_font_size_px,
            &target.ui_font_family,
            target.editor_font_size_px,
            &target.editor_font_family,
            window.as_deref_mut(),
            cx,
        );
        apply_intui_locale(target.locale);
        self.shell.set_compact_density(target.compact_density);
        self.shell
            .set_git_log_placement(if target.git_log_placement_bottom {
                GitLogPlacement::BottomDock
            } else {
                GitLogPlacement::MainCenter
            });
        self.fs_watcher
            .auto_refresh_flag
            .store(target.auto_refresh, Ordering::Relaxed);
        if let Some(window) = window {
            self.commit_composer.input.update(cx, |input, cx| {
                input.set_placeholder(translate("changes.commit_placeholder"), window, cx);
            });
            self.palette.input.update(cx, |input, cx| {
                input.set_placeholder(translate("palette.search_placeholder"), window, cx);
            });
            self.branch_picker.input.update(cx, |input, cx| {
                input.set_placeholder(translate("toolbar.picker_search"), window, cx);
            });
            self.worktree_inputs.branch_input.update(cx, |input, cx| {
                input.set_placeholder(translate("worktree.branch_placeholder"), window, cx);
            });
            self.agents.input.update(cx, |input, cx| {
                input.set_placeholder(translate("agent.input_placeholder"), window, cx);
            });
            self.commit_log_filter.input.update(cx, |input, cx| {
                input.set_placeholder(translate("commit_log.filter_placeholder"), window, cx);
            });
            self.settings_overlay.search_input.update(cx, |input, cx| {
                input.set_placeholder(translate("settings.search_placeholder"), window, cx);
            });
            self.welcome.search_input.update(cx, |input, cx| {
                input.set_placeholder(translate("welcome.search_recent"), window, cx);
            });
            self.commit_composer.author_input.update(cx, |input, cx| {
                input.set_placeholder(translate("changes.opt_author_placeholder"), window, cx);
            });
        }
    }

    pub(crate) fn settings_has_pending_changes(&self) -> bool {
        self.settings_overlay
            .draft
            .as_ref()
            .is_some_and(|draft| *draft != self.settings)
    }

    pub(crate) fn update_settings_draft<F>(
        &mut self,
        mutate: F,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(&mut AppSettings),
    {
        let mut draft = self
            .settings_overlay
            .draft
            .clone()
            .unwrap_or_else(|| self.settings.clone());
        mutate(&mut draft);
        self.apply_settings_runtime(&draft, window, cx);
        self.settings_overlay.draft = Some(draft);
        cx.notify();
    }

    pub(crate) fn apply_settings_draft(
        &mut self,
        close_after: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        crate::logging::record_breadcrumb(format!("apply_settings_draft close={close_after}"));
        self.settings_overlay.open_dropdown = None;
        if let Some(draft) = self.settings_overlay.draft.clone() {
            self.settings = draft;
            graft_observability::set_local_diagnostics_enabled(
                self.settings.telemetry.local_diagnostics_enabled,
            );
            graft_observability::update_remote_config(
                self.settings.telemetry.remote_upload_enabled,
                self.settings.telemetry.remote_endpoint.clone(),
                self.settings.telemetry.upload_crashes,
                self.settings.telemetry.upload_performance,
            );
            self.apply_settings_runtime(&self.settings.clone(), window, cx);
            self.persist_settings();
            self.sync_settings_to_other_windows(cx);
        }
        if close_after {
            self.settings_overlay.open = false;
            self.settings_overlay.draft = None;
            self.settings_overlay.search_query.clear();
        } else {
            self.settings_overlay.draft = Some(self.settings.clone());
        }
        cx.notify();
    }

    pub(crate) fn cancel_settings_draft(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        crate::logging::record_breadcrumb("cancel_settings_draft");
        let committed = self.settings.clone();
        self.settings_overlay.open = false;
        self.settings_overlay.open_dropdown = None;
        self.settings_overlay.draft = None;
        self.settings_overlay.search_query.clear();
        if let Some(win) = window {
            let tpl = committed.worktree_path_template.clone();
            self.worktree_inputs.template_input.update(cx, |input, cx| {
                input.set_value(tpl, win, cx);
            });
            self.settings_overlay.search_input.update(cx, |input, cx| {
                input.set_value("", win, cx);
            });
            self.apply_settings_runtime(&committed, Some(win), cx);
        } else {
            self.apply_settings_runtime(&committed, None, cx);
        }
        cx.notify();
    }

    pub(crate) fn reset_settings_draft_to_defaults(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let defaults = AppSettings::default();
        let tpl = defaults.worktree_path_template.clone();
        self.worktree_inputs.template_input.update(cx, |input, cx| {
            input.set_value(tpl, window, cx);
        });
        self.apply_settings_runtime(&defaults, Some(window), cx);
        self.settings_overlay.draft = Some(defaults);
        cx.notify();
    }

    pub(crate) fn adjust_ui_zoom(
        &mut self,
        direction: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.settings.ui_zoom_percent;
        let next = if direction > 0 {
            UI_ZOOM_PRESETS
                .iter()
                .copied()
                .find(|&p| p > cur)
                .unwrap_or(*UI_ZOOM_PRESETS.last().unwrap_or(&UI_ZOOM_DEFAULT_PERCENT))
        } else {
            UI_ZOOM_PRESETS
                .iter()
                .rev()
                .copied()
                .find(|&p| p < cur)
                .unwrap_or(*UI_ZOOM_PRESETS.first().unwrap_or(&UI_ZOOM_DEFAULT_PERCENT))
        };
        if next != cur {
            self.settings.ui_zoom_percent = next;
            if let Some(draft) = self.settings_overlay.draft.as_mut() {
                draft.ui_zoom_percent = next;
            }
            apply_intui_typography(
                self.settings.ui_zoom_percent,
                self.settings.ui_font_size_px,
                &self.settings.ui_font_family,
                self.settings.editor_font_size_px,
                &self.settings.editor_font_family,
                Some(window),
                cx,
            );
            self.persist_settings();
            self.status_message = format!("UI Zoom: {next}%");
            cx.notify();
        }
    }

    pub(crate) fn reset_ui_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.ui_zoom_percent = UI_ZOOM_DEFAULT_PERCENT;
        if let Some(draft) = self.settings_overlay.draft.as_mut() {
            draft.ui_zoom_percent = UI_ZOOM_DEFAULT_PERCENT;
        }
        apply_intui_typography(
            self.settings.ui_zoom_percent,
            self.settings.ui_font_size_px,
            &self.settings.ui_font_family,
            self.settings.editor_font_size_px,
            &self.settings.editor_font_family,
            Some(window),
            cx,
        );
        self.persist_settings();
        self.status_message = format!("UI Zoom: {UI_ZOOM_DEFAULT_PERCENT}%");
        cx.notify();
    }

    pub(crate) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_overlay.open {
            self.cancel_settings_draft(None, cx);
        } else {
            self.settings_overlay.open = true;
            self.settings_overlay.draft = Some(self.settings.clone());
            self.settings_overlay.search_query.clear();
            self.close_transient_popovers();
            self.project_picker.open = false;
            self.branch_picker.open = false;
            self.palette.open = false;
            cx.notify();
        }
    }

    pub(crate) fn run_git_write_action<F>(
        &mut self,
        cmd_label: String,
        in_progress: String,
        op: F,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = anyhow::Result<String>> + Send + 'static,
    {
        if !self.has_valid_repo {
            self.status_message = translate("project.no_repo");
            cx.notify();
            return;
        }
        crate::logging::record_breadcrumb(format!("git_write {cmd_label}"));
        self.status_message = in_progress;
        cx.notify();

        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let outcome = run_bg(&bg_rt, op)
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!(e)));
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match outcome {
                    Ok(msg) => {
                        view.record_console_log(cmd_label, msg.clone(), true);
                        view.status_message = msg.clone();
                        view.show_toast(
                            graft_ui_shell::components::IntBannerKind::Success,
                            translate("toast.git_success"),
                            Some(msg),
                            cx,
                        );
                        view.reload_repo(cx);
                    }
                    Err(err) => {
                        let err_text = format!("{err}");
                        view.record_console_log(cmd_label, err_text.clone(), false);
                        view.status_message = format!("Error: {err_text}");
                        view.show_toast(
                            graft_ui_shell::components::IntBannerKind::Error,
                            translate("toast.git_error"),
                            Some(err_text),
                            cx,
                        );
                        view.reload_repo(cx);
                    }
                }
            });
        })
        .detach();
    }

    fn default_remote_name(&self) -> String {
        self.repo_data
            .remotes
            .iter()
            .find(|(n, _)| n == "origin")
            .or_else(|| self.repo_data.remotes.first())
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| "origin".to_string())
    }

    pub(crate) fn action_fetch(&mut self, cx: &mut Context<Self>) {
        let remote = self.default_remote_name();
        self.action_fetch_remote(remote, true, cx);
    }

    pub(crate) fn action_fetch_remote(
        &mut self,
        remote: String,
        prune: bool,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let cmd_label = if prune {
            format!("git fetch {remote} --prune --tags")
        } else {
            format!("git fetch {remote} --tags")
        };
        let progress = format!("Fetching {remote}...");
        let done_msg = if prune {
            format!("Fetched {remote} (--prune --tags)")
        } else {
            format!("Fetched {remote} (--tags)")
        };
        self.run_git_write_action(
            cmd_label,
            progress,
            async move {
                ops::fetch_remote(&repo, &remote, prune).await?;
                Ok(done_msg)
            },
            cx,
        );
    }

    pub(crate) fn open_remotes_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        self.close_transient_popovers();
        self.close_push_window(None, cx);
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("origin"));
        let url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://github.com/org/repo.git"));
        self.modals.pending_remotes = Some(PendingRemotesModal {
            remotes: Vec::new(),
            is_loading: true,
            selected_remote: None,
            form_open: false,
            fetch_after_save: true,
            editing_original_name: None,
            name_input,
            url_input,
        });
        self.refresh_remotes_modal(cx);
        cx.notify();
    }

    pub(crate) fn refresh_remotes_modal(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move { ops::list_remotes(&repo).await })
                .await
                .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                if let Some(m) = view.modals.pending_remotes.as_mut() {
                    m.is_loading = false;
                    if let Ok(remotes) = res {
                        m.remotes = remotes;
                        let keep = m
                            .selected_remote
                            .as_deref()
                            .is_some_and(|sel| m.remotes.iter().any(|(n, _)| n == sel));
                        if !keep {
                            m.selected_remote = m.remotes.first().map(|(n, _)| n.clone());
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_save_remote_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.modals.pending_remotes.as_ref() else {
            return;
        };
        let name = modal.name_input.read(cx).value().trim().to_string();
        let url = modal.url_input.read(cx).value().trim().to_string();
        if name.is_empty() || url.is_empty() {
            self.push_toast(
                translate("remotes.title"),
                translate("remotes.required_error"),
                true,
                cx,
            );
            return;
        }
        let editing_orig = modal.editing_original_name.clone();
        let should_fetch = modal.fetch_after_save;
        let name_input = modal.name_input.clone();
        let url_input = modal.url_input.clone();
        let repo = self.active_repo_path();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_gen = self.repo_generation;

        name_input.update(cx, |ed, cx| ed.set_value("", window, cx));
        url_input.update(cx, |ed, cx| ed.set_value("", window, cx));
        if let Some(m) = self.modals.pending_remotes.as_mut() {
            m.editing_original_name = None;
            m.form_open = false;
            m.selected_remote = Some(name.clone());
            m.is_loading = true;
        }
        cx.notify();

        let name_for_toast = name.clone();
        let is_edit = editing_orig.is_some();
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                if let Some(orig) = editing_orig {
                    if orig != name {
                        ops::rename_remote(&repo, &orig, &name).await?;
                    }
                    ops::set_remote_url(&repo, &name, &url).await?;
                } else {
                    ops::add_remote(&repo, &name, &url).await?;
                }
                Ok::<(), anyhow::Error>(())
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                match res {
                    Ok(()) => {
                        let msg = if is_edit {
                            format!("Updated remote '{name_for_toast}'")
                        } else {
                            format!("Added remote '{name_for_toast}'")
                        };
                        view.push_toast(translate("remotes.title"), msg, false, cx);
                        view.refresh_remotes_modal(cx);
                        if should_fetch {
                            view.action_fetch_remote(name_for_toast.clone(), false, cx);
                        } else {
                            view.reload_repo(cx);
                        }
                    }
                    Err(err) => {
                        view.push_toast(translate("remotes.title"), err.to_string(), true, cx);
                        view.refresh_remotes_modal(cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_remove_remote(&mut self, name: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_gen = self.repo_generation;
        if let Some(m) = self.modals.pending_remotes.as_mut() {
            if m.editing_original_name.as_deref() == Some(name.as_str()) {
                m.editing_original_name = None;
                m.form_open = false;
            }
            if m.selected_remote.as_deref() == Some(name.as_str()) {
                m.selected_remote = None;
            }
            m.is_loading = true;
        }
        cx.notify();
        let name_toast = name.clone();
        cx.spawn(async move |this, cx| {
            let res = run_bg(
                &bg_rt,
                async move { ops::remove_remote(&repo, &name).await },
            )
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                match res {
                    Ok(()) => {
                        view.push_toast(
                            translate("remotes.title"),
                            format!("Removed remote '{name_toast}'"),
                            false,
                            cx,
                        );
                        view.refresh_remotes_modal(cx);
                        view.reload_repo(cx);
                    }
                    Err(err) => {
                        view.push_toast(translate("remotes.title"), err.to_string(), true, cx);
                        view.refresh_remotes_modal(cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_pull(&mut self, cx: &mut Context<Self>) {
        let branch = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "main".to_string());
        self.action_update_branch(branch, cx);
    }

    /// Update/pull any local branch without requiring checkout:
    /// - If `branch` is checked out in the active worktree (or another linked worktree),
    ///   runs `pull_smart` directly in that worktree using its resolved upstream.
    /// - If `branch` is not checked out anywhere, fast-forwards `refs/heads/<branch>`
    ///   from its upstream via `ops::update_local_branch` without touching HEAD/working tree.
    pub(crate) fn action_update_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        let active_repo = self.active_repo_path();
        let fallback_remote = self.default_remote_name();
        let upstream_hint = self
            .workbench
            .branches
            .iter()
            .find(|b| !b.is_remote && b.name == branch)
            .and_then(|b| b.upstream.clone());

        let is_active_branch = self.shell.status.active_branch.as_deref() == Some(branch.as_str());
        let occupant_wt_path = if is_active_branch {
            Some(active_repo.clone())
        } else {
            graft_git_core::worktree::find_branch_occupant(&self.workbench.worktrees, &branch)
                .map(|wt| wt.path.clone())
        };

        if let Some(target_wt_path) = occupant_wt_path {
            let branch_for_task = branch.clone();
            let fallback_for_task = fallback_remote.clone();
            let upstream_for_task = upstream_hint.clone();
            let cmd_label = format!("git pull ({branch})");
            self.run_git_write_action(
                cmd_label,
                format!("Pulling {branch}..."),
                async move {
                    let (remote, remote_branch) = ops::resolve_branch_upstream(
                        &target_wt_path,
                        &branch_for_task,
                        upstream_for_task.as_deref(),
                        Some(&fallback_for_task),
                    )
                    .await?
                    .unwrap_or((fallback_for_task, branch_for_task));
                    ops::pull_smart(&target_wt_path, &remote, &remote_branch).await
                },
                cx,
            );
        } else {
            let branch_for_task = branch.clone();
            let fallback_for_task = fallback_remote.clone();
            let upstream_for_task = upstream_hint.clone();
            let cmd_label = format!("git fetch {fallback_remote} {branch}:{branch}");
            self.run_git_write_action(
                cmd_label,
                format!("Updating {branch}..."),
                async move {
                    ops::update_local_branch(
                        &active_repo,
                        &branch_for_task,
                        upstream_for_task.as_deref(),
                        Some(&fallback_for_task),
                    )
                    .await
                },
                cx,
            );
        }
    }

    pub(crate) fn open_push_modal(&mut self, cx: &mut Context<Self>) {
        let branch = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "main".to_string());
        self.open_push_modal_for_branch(branch, cx);
    }

    pub(crate) fn load_push_preview_async(
        &mut self,
        remote: String,
        local_branch: String,
        target_branch: String,
        cx: &mut Context<Self>,
    ) {
        if !self.has_valid_repo {
            if let Some(m) = self.modals.pending_push.as_mut() {
                m.is_loading = false;
            }
            return;
        }
        let repo = self.active_repo_path();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_remote = remote.clone();
        let req_local = local_branch.clone();
        let req_target = target_branch.clone();
        cx.spawn(async move |this, cx| {
            let preview = run_bg(&bg_rt, async move {
                ops::preview_push_commits_to_target(&repo, &remote, &local_branch, &target_branch)
                    .await
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if let Some(m) = view.modals.pending_push.as_mut()
                    && m.remote == req_remote
                    && m.branch == req_local
                    && m.target_branch == req_target
                {
                    m.is_loading = false;
                    if let Ok(data) = preview {
                        m.is_new_branch = data.is_new_branch;
                        m.commits = data.commits;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn toggle_push_target_branch_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.modals.pending_push.as_mut() else {
            return;
        };
        let opening = !m.target_branch_menu_open;
        m.target_branch_menu_open = opening;
        m.remote_menu_open = false;
        m.push_menu_open = false;
        m.push_tags_menu_open = false;
        if opening {
            let cur_target = m.target_branch.clone();
            let input = m.target_branch_input.clone().unwrap_or_else(|| {
                cx.new(|cx| InputState::new(window, cx).placeholder("target branch"))
            });
            input.update(cx, |ed, cx| {
                ed.set_value(cur_target, window, cx);
            });
            input.read(cx).focus_handle(cx).focus(window, cx);
            m.target_branch_input = Some(input);
        }
        cx.notify();
    }

    pub(crate) fn set_push_target_branch(&mut self, new_target: String, cx: &mut Context<Self>) {
        let trimmed = new_target.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let reload = if let Some(m) = self.modals.pending_push.as_mut() {
            m.target_branch_menu_open = false;
            m.remote_menu_open = false;
            if m.target_branch == trimmed {
                None
            } else {
                m.target_branch = trimmed.clone();
                m.is_loading = true;
                m.commits.clear();
                m.selected_commit_oid = None;
                m.selected_file = None;
                Some((m.remote.clone(), m.branch.clone(), trimmed))
            }
        } else {
            None
        };
        if let Some((remote, local_branch, target_branch)) = reload {
            self.load_push_preview_async(remote, local_branch, target_branch, cx);
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn action_push_with_options(
        &mut self,
        remote: String,
        local_branch: String,
        target_branch: String,
        force_with_lease: bool,
        push_tags: bool,
        all_tags: bool,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let mut flags = String::new();
        if force_with_lease {
            flags.push_str(" --force-with-lease");
        }
        if push_tags {
            flags.push_str(if all_tags {
                " --tags"
            } else {
                " --follow-tags"
            });
        }
        let refspec_label = if local_branch == target_branch {
            local_branch.clone()
        } else {
            format!("{local_branch}:{target_branch}")
        };
        let cmd_label = format!("git push{flags} {remote} {refspec_label}");
        let r = remote.clone();
        let lb = local_branch.clone();
        let tb = target_branch.clone();
        self.run_git_write_action(
            cmd_label,
            format!("Pushing {remote}/{target_branch}..."),
            async move {
                ops::push_refspec_with_tag_mode(
                    &repo,
                    &r,
                    &lb,
                    &tb,
                    force_with_lease,
                    push_tags,
                    all_tags,
                )
                .await?;
                Ok(format!("Pushed {r}/{tb}"))
            },
            cx,
        );
    }

    pub(crate) fn load_repo_op_and_remotes(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                let op = ops::detect_repo_operation_state(&repo).await;
                let remotes = ops::list_remotes(&repo).await.unwrap_or_default();
                let template = ops::read_commit_template(&repo).await;
                (op, remotes, template)
            })
            .await;
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                if let Ok((op, remotes, template)) = res {
                    view.repo_data.op_state = op;
                    view.repo_data.remotes = remotes;
                    view.commit_composer.template_text = template;
                    if !view.commit_composer.template_applied_once
                        && let Some(tpl) = view.commit_composer.template_text.clone()
                        && view
                            .commit_composer
                            .input
                            .read(cx)
                            .value()
                            .trim()
                            .is_empty()
                        && view.commit_composer.pending_input_restore.is_none()
                    {
                        view.commit_composer.template_applied_once = true;
                        view.commit_composer.pending_input_restore = Some(tpl);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_continue_repo_op(
        &mut self,
        op: ops::RepoOperationState,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git {op:?} --continue"),
            "Continuing Git operation...".to_string(),
            async move {
                ops::continue_repo_operation(&repo, op).await?;
                Ok("Continued Git operation".to_string())
            },
            cx,
        );
    }

    pub(crate) fn action_skip_repo_op(
        &mut self,
        op: ops::RepoOperationState,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git {op:?} --skip"),
            "Skipping current commit...".to_string(),
            async move {
                ops::skip_repo_operation(&repo, op).await?;
                Ok("Skipped current commit".to_string())
            },
            cx,
        );
    }

    pub(crate) fn action_abort_repo_op(
        &mut self,
        op: ops::RepoOperationState,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git {op:?} --abort"),
            "Aborting Git operation...".to_string(),
            async move {
                ops::abort_repo_operation(&repo, op).await?;
                Ok("Aborted Git operation".to_string())
            },
            cx,
        );
    }

    pub(crate) fn action_reset_with_mode(
        &mut self,
        target_ref: String,
        mode: ops::ResetMode,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let short = target_ref.chars().take(7).collect::<String>();
        let flag = mode.as_flag();
        self.run_git_write_action(
            format!("git reset {flag} {short}"),
            format!("Resetting ({flag}) to {short}..."),
            async move {
                ops::reset_to(&repo, &target_ref, mode).await?;
                Ok(format!("Reset HEAD ({flag}) to {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_stash(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            "git stash push -m \"WIP from Graft\"".to_string(),
            "Stashing changes...".to_string(),
            async move {
                ops::stash_push(&repo, "WIP from Graft").await?;
                Ok("Saved working changes to stash".to_string())
            },
            cx,
        );
    }

    pub(crate) fn action_prune_worktrees(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo_root.clone();
        self.run_git_write_action(
            "git worktree prune --verbose".to_string(),
            "Pruning stale worktrees...".to_string(),
            async move {
                let out = worktree::prune_worktrees(&repo, false).await?;
                let summary = if out.trim().is_empty() {
                    "Pruned stale worktrees".to_string()
                } else {
                    format!("Pruned: {}", out.trim())
                };
                Ok(summary)
            },
            cx,
        );
    }

    pub(crate) fn action_toggle_lock_worktree(
        &mut self,
        path: PathBuf,
        locked: bool,
        cx: &mut Context<Self>,
    ) {
        let repo = self.repo_root.clone();
        let cmd_label = if locked {
            format!("git worktree unlock {}", path.display())
        } else {
            format!("git worktree lock {}", path.display())
        };
        self.run_git_write_action(
            cmd_label,
            if locked {
                "Unlocking worktree...".to_string()
            } else {
                "Locking worktree...".to_string()
            },
            async move {
                if locked {
                    worktree::unlock_worktree(&repo, &path).await?;
                    Ok(format!("Unlocked worktree {}", path.display()))
                } else {
                    worktree::lock_worktree(&repo, &path, Some("Locked in Graft")).await?;
                    Ok(format!("Locked worktree {}", path.display()))
                }
            },
            cx,
        );
    }

    pub(crate) fn action_create_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let branch = self
            .worktree_inputs
            .branch_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if branch.is_empty() {
            self.status_message = translate("worktree.branch_required");
            cx.notify();
            return;
        }
        let repo = self.repo_root.clone();
        let template = self.settings.worktree_path_template.clone();
        let target_path = worktree::resolve_worktree_path(&repo, &template, &branch);
        self.worktree_inputs.branch_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        let branch_exists = self.workbench.branches.iter().any(|b| b.name == branch);
        let cmd_label = format!("git worktree add {} {branch}", target_path.display());
        self.run_git_write_action(
            cmd_label,
            format!("Creating worktree '{branch}'..."),
            async move {
                if let Some(parent) = target_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if branch_exists {
                    worktree::add_worktree(&repo, &target_path, &branch, None).await?;
                } else {
                    worktree::add_worktree(&repo, &target_path, "HEAD", Some(&branch)).await?;
                }
                Ok(format!("Created worktree at {}", target_path.display()))
            },
            cx,
        );
    }

    pub(crate) fn action_request_remove_worktree(
        &mut self,
        wt: WorktreeInfo,
        cx: &mut Context<Self>,
    ) {
        if wt.is_main {
            self.status_message = translate("worktree.cannot_remove_main");
            cx.notify();
            return;
        }
        let repo = self.repo_root.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        self.status_message = format!("Checking worktree {}...", wt.path.display());
        cx.notify();
        let wt_check = wt.clone();
        cx.spawn(async move |this, cx| {
            let outcome: anyhow::Result<Option<WorktreeRemovalGuard>> =
                run_bg(&bg_rt, async move {
                    let guard = worktree::check_worktree_dirty_guard(&wt_check).await?;
                    if guard.requires_confirmation {
                        Ok(Some(guard))
                    } else {
                        worktree::remove_worktree(&repo, &wt_check.path, None).await?;
                        Ok(None)
                    }
                })
                .await
                .unwrap_or_else(Err);
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Some(guard)) => {
                        this.modals.pending_confirm = Some(PendingConfirm::ForceRemoveWorktree {
                            path: wt.path.clone(),
                            guard,
                        });
                    }
                    Ok(None) => {
                        this.record_console_log(
                            format!("git worktree remove {}", wt.path.display()),
                            "Removed cleanly".to_string(),
                            true,
                        );
                        this.status_message = format!("Removed worktree {}", wt.path.display());
                        this.reload_repo(cx);
                    }
                    Err(e) => {
                        this.status_message = format!("Remove worktree failed: {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn action_confirm_pending(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.modals.pending_confirm.take() else {
            return;
        };
        match confirm {
            PendingConfirm::ForceRemoveWorktree { path, .. } => {
                let repo = self.repo_root.clone();
                let cmd_label = format!("git worktree remove --force {}", path.display());
                self.run_git_write_action(
                    cmd_label,
                    format!("Force-removing worktree {}...", path.display()),
                    async move {
                        worktree::remove_worktree(
                            &repo,
                            &path,
                            Some(ConfirmationToken::confirmed_by_user()),
                        )
                        .await?;
                        Ok(format!("Force-removed worktree {}", path.display()))
                    },
                    cx,
                );
            }
            PendingConfirm::DiscardFile { path, is_untracked } => {
                let repo = self.active_repo_path();
                let cmd_label = if is_untracked {
                    format!("rm {path}")
                } else {
                    format!("git checkout -- {path}")
                };
                self.run_git_write_action(
                    cmd_label,
                    format!("Rolling back {path}..."),
                    async move {
                        ops::discard_file(
                            &repo,
                            &path,
                            is_untracked,
                            ConfirmationToken::confirmed_by_user(),
                        )
                        .await?;
                        Ok(format!("Rolled back {path}"))
                    },
                    cx,
                );
            }
            PendingConfirm::DiscardFiles { targets } => {
                self.action_rollback_targets(targets, cx);
            }
            PendingConfirm::CommitCheckWarnings {
                open_push_after, ..
            } => {
                self.action_commit_core(open_push_after, None, cx);
            }
            PendingConfirm::ResetHard { target_ref } => {
                let repo = self.active_repo_path();
                let cmd_label = format!("git reset --hard {target_ref}");
                self.run_git_write_action(
                    cmd_label,
                    format!("Hard resetting to {target_ref}..."),
                    async move {
                        ops::reset_hard(&repo, &target_ref, ConfirmationToken::confirmed_by_user())
                            .await?;
                        Ok(format!("Reset HEAD to {target_ref}"))
                    },
                    cx,
                );
            }
            PendingConfirm::DropCommit { oid } => {
                self.action_drop_commit(oid, cx);
            }
            PendingConfirm::DropCommits { oids } => {
                self.action_batch_drop_commits(oids, cx);
            }
            PendingConfirm::DeleteBranch { name } => {
                self.action_delete_branch(name, false, cx);
            }
            PendingConfirm::DeleteRemoteBranch {
                remote,
                branch,
                full_name: _,
            } => {
                self.action_delete_remote_branch(remote, branch, cx);
            }
            PendingConfirm::DeleteTag { name } => {
                self.action_delete_tag(name, cx);
            }
            PendingConfirm::CloseDirtyFileTab { rel_path } => {
                self.force_close_center_file_tab(&rel_path, cx);
            }
            PendingConfirm::DeleteProjectEntry { rel_path, is_dir } => {
                let root = self.active_repo_path();
                match crate::views::project_files::delete_project_entry(&root, &rel_path, is_dir) {
                    Ok(()) => {
                        if !is_dir {
                            self.force_close_center_file_tab(&rel_path, cx);
                        }
                        self.push_toast(translate("context.delete"), rel_path, false, cx);
                        self.refresh_project_tree(cx);
                        self.reload_repo(cx);
                    }
                    Err(err) => {
                        self.push_toast(translate("context.delete"), err, true, cx);
                    }
                }
            }
            PendingConfirm::ApplyPatchFile { path, .. } => {
                let repo = self.active_repo_path();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let cmd_label = format!("git apply --3way {}", path.display());
                self.run_git_write_action(
                    cmd_label,
                    format!("Applying patch {name}..."),
                    async move {
                        ops::apply_patch_file(&repo, &path).await?;
                        Ok(format!("Applied patch {name}"))
                    },
                    cx,
                );
            }
        }
    }

    /// Handle OS-level file/folder drag-and-drop onto the window or Welcome Dashboard.
    pub(crate) fn handle_external_paths_drop(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        match classify_dropped_paths(paths) {
            DroppedPathAction::OpenRepository(dir) => {
                self.open_recent_repository(dir, cx);
            }
            DroppedPathAction::ApplyPatch(patch_path) => {
                if !self.has_valid_repo {
                    self.push_toast(
                        translate("dnd.apply_patch_title"),
                        translate("dnd.apply_patch_no_repo"),
                        true,
                        cx,
                    );
                    return;
                }
                match std::fs::read_to_string(&patch_path) {
                    Ok(content) => {
                        let files = ops::parse_patch_file_paths(&content);
                        self.modals.pending_confirm = Some(PendingConfirm::ApplyPatchFile {
                            path: patch_path,
                            files,
                        });
                        cx.notify();
                    }
                    Err(err) => {
                        self.push_toast(
                            translate("dnd.apply_patch_read_failed"),
                            err.to_string(),
                            true,
                            cx,
                        );
                    }
                }
            }
            DroppedPathAction::Unsupported => {
                self.push_toast(
                    translate("dnd.apply_patch_title"),
                    translate("dnd.unsupported_drop"),
                    true,
                    cx,
                );
            }
        }
    }

    pub(crate) fn reorder_center_tab(
        &mut self,
        kind: CenterTabKind,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        let moved = match kind {
            CenterTabKind::Diff => reorder_vec_item(&mut self.center_tabs.diffs, from, to),
            CenterTabKind::File => reorder_vec_item(&mut self.center_tabs.files, from, to),
            CenterTabKind::Terminal => reorder_vec_item(&mut self.center_tabs.terminals, from, to),
        };
        if moved {
            cx.notify();
        }
    }

    pub(crate) fn action_merge_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let b = branch.clone();
        self.run_git_write_action(
            format!("git merge {branch}"),
            format!("Merging '{branch}' into current branch..."),
            async move {
                let msg = ops::merge_branch(&repo, &b).await?;
                if msg.is_empty() {
                    Ok(format!("Merged '{b}'"))
                } else {
                    Ok(msg)
                }
            },
            cx,
        );
    }

    pub(crate) fn action_rename_branch(
        &mut self,
        old_name: String,
        new_name: String,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let old = old_name.clone();
        let new = new_name.clone();
        self.run_git_write_action(
            format!("git branch -m {old_name} {new_name}"),
            format!("Renaming branch '{old_name}' to '{new_name}'..."),
            async move {
                ops::rename_branch(&repo, &old, &new).await?;
                Ok(format!("Renamed '{old}' to '{new}'"))
            },
            cx,
        );
    }

    pub(crate) fn action_unset_branch_upstream(&mut self, branch: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let b = branch.clone();
        self.run_git_write_action(
            format!("git branch --unset-upstream {branch}"),
            format!("Stopping upstream tracking for '{branch}'..."),
            async move {
                ops::unset_branch_upstream(&repo, &b).await?;
                Ok(format!("Stopped tracking remote branch for '{b}'"))
            },
            cx,
        );
    }

    pub(crate) fn action_set_branch_upstream(
        &mut self,
        branch: String,
        upstream: String,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let b = branch.clone();
        let u = upstream.clone();
        self.run_git_write_action(
            format!("git branch --set-upstream-to={upstream} {branch}"),
            format!("Tracking '{upstream}' on '{branch}'..."),
            async move {
                ops::set_branch_upstream(&repo, &b, &u).await?;
                Ok(format!("Branch '{b}' now tracks '{u}'"))
            },
            cx,
        );
    }

    pub(crate) fn action_delete_branch(
        &mut self,
        branch: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let b = branch.clone();
        let flag = if force { "-D" } else { "-d" };
        self.run_git_write_action(
            format!("git branch {flag} {branch}"),
            format!("Deleting branch '{branch}'..."),
            async move {
                ops::delete_branch(&repo, &b, force).await?;
                Ok(format!("Deleted branch '{b}'"))
            },
            cx,
        );
    }

    pub(crate) fn action_delete_remote_branch(
        &mut self,
        remote: String,
        branch: String,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let r = remote.clone();
        let b = branch.clone();
        self.run_git_write_action(
            format!("git push {remote} --delete {branch}"),
            format!("Deleting remote branch '{remote}/{branch}'..."),
            async move {
                ops::delete_remote_branch(&repo, &r, &b).await?;
                Ok(format!("Deleted remote branch '{r}/{b}'"))
            },
            cx,
        );
    }

    pub(crate) fn action_checkout_remote_branch(
        &mut self,
        remote_branch: String,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let rb = remote_branch.clone();
        self.run_git_write_action(
            format!("git checkout --track {remote_branch}"),
            format!("Checking out '{remote_branch}'..."),
            async move {
                let local = ops::checkout_remote_branch(&repo, &rb).await?;
                Ok(format!(
                    "Checked out local branch '{local}' tracking '{rb}'"
                ))
            },
            cx,
        );
    }

    pub(crate) fn push_window_title(&self) -> String {
        let repo_path = self.active_repo_path();
        let repo_name = repo_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("repository");
        translate("push_modal.title_to").replace("{repo}", repo_name)
    }

    pub(crate) fn activate_main_window(&self, cx: &mut Context<Self>) {
        if let Some(handle) = self.windows.main {
            cx.spawn(async move |_, cx| {
                cx.update(|app_cx| {
                    let _ = handle.update(app_cx, |_, window, _| {
                        window.activate_window();
                    });
                });
            })
            .detach();
        }
    }

    pub(crate) fn is_dialog_open(&self, kind: DialogWindowKind) -> bool {
        match kind {
            DialogWindowKind::Push => self.modals.pending_push.is_some(),
            DialogWindowKind::Settings => self.settings_overlay.open,
            DialogWindowKind::Diagnostics => self.diagnostics.open,
            DialogWindowKind::Remotes => self.modals.pending_remotes.is_some(),
            DialogWindowKind::InteractiveRebase => self.modals.pending_rebase.is_some(),
            DialogWindowKind::CommitCompare => self.modals.commit_compare.is_some(),
            DialogWindowKind::RevisionBrowser => self.modals.revision_browser.is_some(),
            DialogWindowKind::BranchFilter => self.modals.branch_filter_modal.is_some(),
            DialogWindowKind::ResetMode => self.modals.pending_reset.is_some(),
            DialogWindowKind::TextPrompt => self.modals.pending_prompt.is_some(),
        }
    }

    pub(crate) fn dialog_window_title(&self, kind: DialogWindowKind) -> SharedString {
        match kind {
            DialogWindowKind::Push => self.push_window_title().into(),
            DialogWindowKind::Settings => translate("settings.title").into(),
            DialogWindowKind::Diagnostics => translate("diagnostics.title").into(),
            DialogWindowKind::Remotes => translate("remotes_modal.title").into(),
            DialogWindowKind::InteractiveRebase => translate("rebase_modal.title").into(),
            DialogWindowKind::CommitCompare => {
                if let Some(cmp) = self.modals.commit_compare.as_ref() {
                    format!(
                        "{} ({}..{} · {})",
                        translate("compare_commits.title"),
                        cmp.old_short,
                        cmp.new_short,
                        translate("compare_commits.files_count")
                            .replace("{count}", &cmp.files.len().to_string())
                    )
                    .into()
                } else {
                    translate("compare_commits.title").into()
                }
            }
            DialogWindowKind::RevisionBrowser => {
                if let Some(rb) = self.modals.revision_browser.as_ref() {
                    format!(
                        "{} ({})",
                        translate("context.show_repo_at_revision"),
                        rb.short_oid
                    )
                    .into()
                } else {
                    translate("context.show_repo_at_revision").into()
                }
            }
            DialogWindowKind::BranchFilter => {
                if let Some(modal) = self.modals.branch_filter_modal.as_ref() {
                    format!(
                        "{} ({})",
                        translate("branch_filter.title"),
                        modal.selected.len()
                    )
                    .into()
                } else {
                    translate("branch_filter.title").into()
                }
            }
            DialogWindowKind::ResetMode => translate("reset_modal.title").into(),
            DialogWindowKind::TextPrompt => {
                let title = match self.modals.pending_prompt.as_ref() {
                    Some(PendingTextPrompt::NewBranch { start_point }) => match start_point {
                        Some(sp) => {
                            let ref_label =
                                if sp.len() >= 40 && sp.bytes().all(|b| b.is_ascii_hexdigit()) {
                                    sp.chars().take(7).collect::<String>()
                                } else {
                                    sp.clone()
                                };
                            translate("prompt.create_branch_from").replace("{ref}", &ref_label)
                        }
                        None => match self.shell.status.active_branch.as_deref() {
                            Some(cur) if !cur.is_empty() => {
                                translate("prompt.create_branch_from").replace("{ref}", cur)
                            }
                            _ => translate("popup.new_branch"),
                        },
                    },
                    Some(PendingTextPrompt::RenameBranch { old_name }) => {
                        format!("{} ({old_name})", translate("context.rename_branch"))
                    }
                    Some(PendingTextPrompt::SetBranchUpstream { branch, .. }) => {
                        translate("prompt.set_upstream_title").replace("{branch}", branch)
                    }
                    Some(PendingTextPrompt::NewTag { target_oid }) => format!(
                        "{} ({})",
                        translate("context.new_tag"),
                        target_oid.chars().take(7).collect::<String>()
                    ),
                    Some(PendingTextPrompt::CheckoutRevision) => {
                        translate("popup.checkout_tag_rev")
                    }
                    Some(PendingTextPrompt::FilterByPath) => translate("commit_log.filter_paths"),
                    Some(PendingTextPrompt::FilterByBranches) => {
                        translate("prompt.select_branches")
                    }
                    Some(PendingTextPrompt::ShelveChanges { .. }) => translate("shelf.shelve_now"),
                    Some(PendingTextPrompt::EditCommitMessage { .. }) => {
                        translate("context.edit_commit_message")
                    }
                    Some(PendingTextPrompt::CloneRepository) => translate("project.clone_title"),
                    Some(PendingTextPrompt::NewProjectGroup) => translate("project.new_group"),
                    Some(PendingTextPrompt::RenameProjectGroup { old_name }) => {
                        format!("{} ({old_name})", translate("project.rename_group"))
                    }
                    Some(PendingTextPrompt::NewProjectFile { .. }) => translate("context.new_file"),
                    Some(PendingTextPrompt::NewProjectFolder { .. }) => {
                        translate("context.new_folder")
                    }
                    Some(PendingTextPrompt::RenameProjectEntry { .. }) => {
                        translate("context.rename")
                    }
                    None => "Graft".to_string(),
                };
                title.into()
            }
        }
    }

    pub(crate) fn dialog_window_size(&self, kind: DialogWindowKind) -> (f32, f32) {
        match kind {
            DialogWindowKind::Push => (920.0, 560.0),
            DialogWindowKind::Settings => (800.0, 560.0),
            DialogWindowKind::Diagnostics => (740.0, 520.0),
            DialogWindowKind::Remotes => (560.0, 340.0),
            DialogWindowKind::InteractiveRebase => (580.0, 440.0),
            DialogWindowKind::CommitCompare => (600.0, 440.0),
            DialogWindowKind::RevisionBrowser => (840.0, 560.0),
            DialogWindowKind::BranchFilter => (440.0, 380.0),
            DialogWindowKind::ResetMode => (460.0, 336.0),
            DialogWindowKind::TextPrompt => {
                let has_second_row = match self.modals.pending_prompt.as_ref() {
                    Some(PendingTextPrompt::NewBranch { .. })
                    | Some(PendingTextPrompt::RenameProjectEntry { .. })
                    | Some(PendingTextPrompt::CloneRepository) => true,
                    Some(PendingTextPrompt::ShelveChanges { paths }) => !paths.is_empty(),
                    Some(PendingTextPrompt::SetBranchUpstream {
                        current_upstream, ..
                    }) => current_upstream.is_some(),
                    Some(PendingTextPrompt::NewProjectFile { parent_dir })
                    | Some(PendingTextPrompt::NewProjectFolder { parent_dir }) => {
                        !parent_dir.is_empty()
                    }
                    _ => false,
                };
                if has_second_row {
                    (460.0, 152.0)
                } else {
                    (460.0, 116.0)
                }
            }
        }
    }

    pub(crate) fn render_dialog_window_content(
        &self,
        kind: DialogWindowKind,
        p: &IntUiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match kind {
            DialogWindowKind::Push => self.render_push_window_content(p, cx),
            DialogWindowKind::Settings => self.render_settings_modal(p, window, cx),
            DialogWindowKind::Diagnostics => self.render_diagnostics_modal(p, cx),
            DialogWindowKind::Remotes => self.render_remotes_modal(p, cx),
            DialogWindowKind::InteractiveRebase => self.render_interactive_rebase_modal(p, cx),
            DialogWindowKind::CommitCompare => self.render_commit_compare_modal(p, cx),
            DialogWindowKind::RevisionBrowser => self.render_revision_browser_modal(p, cx),
            DialogWindowKind::BranchFilter => self.render_branch_filter_modal(p, cx),
            DialogWindowKind::ResetMode => self.render_reset_mode_modal(p, cx),
            DialogWindowKind::TextPrompt => self.render_text_prompt_modal(p, cx),
        }
    }

    pub(crate) fn handle_dialog_escape(
        &mut self,
        kind: DialogWindowKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match kind {
            DialogWindowKind::Push => {
                if let Some(push) = self.modals.pending_push.as_mut()
                    && (push.push_menu_open
                        || push.push_tags_menu_open
                        || push.remote_menu_open
                        || push.target_branch_menu_open)
                {
                    push.push_menu_open = false;
                    push.push_tags_menu_open = false;
                    push.remote_menu_open = false;
                    push.target_branch_menu_open = false;
                    cx.notify();
                    return true;
                }
                false
            }
            DialogWindowKind::Settings => {
                if self.settings_overlay.open_dropdown.is_some() {
                    self.settings_overlay.open_dropdown = None;
                    cx.notify();
                    return true;
                }
                self.cancel_settings_draft(Some(window), cx);
                true
            }
            DialogWindowKind::Remotes => {
                if let Some(m) = self.modals.pending_remotes.as_mut()
                    && m.form_open
                {
                    m.form_open = false;
                    m.editing_original_name = None;
                    cx.notify();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    pub(crate) fn clear_dialog_state(&mut self, kind: DialogWindowKind, cx: &mut Context<Self>) {
        match kind {
            DialogWindowKind::Push => {
                self.modals.pending_push = None;
                self.push_split_drag = None;
            }
            DialogWindowKind::Settings => {
                self.cancel_settings_draft(None, cx);
            }
            DialogWindowKind::Diagnostics => {
                self.diagnostics.open = false;
            }
            DialogWindowKind::Remotes => {
                self.modals.pending_remotes = None;
            }
            DialogWindowKind::InteractiveRebase => {
                self.modals.pending_rebase = None;
            }
            DialogWindowKind::CommitCompare => {
                self.modals.commit_compare = None;
            }
            DialogWindowKind::RevisionBrowser => {
                if let Some(rb) = self.modals.revision_browser.take() {
                    let scope = crate::views::markdown::images::ImageSourceScope::Commit(rb.oid);
                    self.prune_markdown_images_outside(&[scope], &HashSet::new(), cx);
                }
            }
            DialogWindowKind::BranchFilter => {
                self.modals.branch_filter_modal = None;
            }
            DialogWindowKind::ResetMode => {
                self.modals.pending_reset = None;
            }
            DialogWindowKind::TextPrompt => {
                self.modals.pending_prompt = None;
            }
        }
        self.windows.dialogs.remove(&kind);
        self.windows.dialogs_opening.remove(&kind);
        self.sync_observability_counters();
        cx.notify();
    }

    pub(crate) fn open_or_focus_dialog_window(
        &mut self,
        kind: DialogWindowKind,
        cx: &mut Context<Self>,
    ) {
        if let Some(&handle) = self.windows.dialogs.get(&kind) {
            let (width_px, height_px) = self.dialog_window_size(kind);
            let ui_scale = IntUiPalette::from_theme(Theme::global(cx)).ui_scale();
            let max_size = cx.primary_display().map(|display| {
                let bounds = display.bounds();
                let w: f32 = bounds.size.width.into();
                let h: f32 = bounds.size.height.into();
                ((w * 0.92).round(), (h * 0.88).round())
            });
            let (win_w, win_h) = graft_ui_shell::components::scaled_native_dialog_size(
                width_px, height_px, ui_scale, max_size,
            );
            let reused = handle
                .update(cx, |_, window, _| {
                    if kind == DialogWindowKind::TextPrompt {
                        window.resize(size(px(win_w), px(win_h)));
                    }
                    window.activate_window();
                    window.refresh();
                })
                .is_ok();
            if reused {
                return;
            }
            self.windows.dialogs.remove(&kind);
        }
        if !self.windows.dialogs_opening.insert(kind) {
            return;
        }
        let (width_px, height_px) = self.dialog_window_size(kind);
        let title = self.dialog_window_title(kind);
        let main_entity = cx.entity().clone();
        let task = graft_ui_shell::components::open_native_dialog_window(
            main_entity,
            graft_ui_shell::components::IntNativeDialogOptions {
                title,
                width_px,
                height_px,
            },
            move |owner, _| owner.dialog_window_title(kind),
            move |owner, _| owner.is_dialog_open(kind),
            move |owner, p, window, owner_cx| {
                owner.render_dialog_window_content(kind, p, window, owner_cx)
            },
            move |owner, window, owner_cx| owner.handle_dialog_escape(kind, window, owner_cx),
            move |owner, owner_cx| owner.clear_dialog_state(kind, owner_cx),
            cx,
        );
        let owner_window_handle = self.windows.main;
        cx.spawn(async move |this, cx| match task.await {
            Ok(handle) => {
                let any_handle: AnyWindowHandle = handle.into();
                let still_open = this
                    .update(cx, |view, _| {
                        view.windows.dialogs_opening.remove(&kind);
                        let open = view.is_dialog_open(kind);
                        if open {
                            view.windows.dialogs.insert(kind, any_handle);
                            view.sync_observability_counters();
                        }
                        open
                    })
                    .unwrap_or(false);
                cx.update(|cx| {
                    if still_open {
                        configure_windows_dialog_window(any_handle, owner_window_handle, cx);
                        let _ = any_handle.update(cx, |_, window, _| {
                            window.activate_window();
                            window.refresh();
                        });
                    } else {
                        let _ = any_handle.update(cx, |_, window, _| {
                            window.remove_window();
                        });
                    }
                });
            }
            Err(err) => {
                let _ = this.update(cx, |view, _| {
                    view.windows.dialogs_opening.remove(&kind);
                });
                tracing::warn!(error = %err, ?kind, "failed to open native dialog window");
            }
        })
        .detach();
    }

    pub(crate) fn sync_native_dialog_windows(&mut self, cx: &mut Context<Self>) {
        let live_windows = cx.windows();
        let mut pruned = false;
        for kind in DialogWindowKind::ALL {
            let is_open = self.is_dialog_open(kind);
            if let Some(&handle) = self.windows.dialogs.get(&kind)
                && (!is_open || !live_windows.contains(&handle))
            {
                self.windows.dialogs.remove(&kind);
                pruned = true;
            }
            if !is_open {
                self.windows.dialogs_opening.remove(&kind);
            }
        }
        if pruned {
            self.sync_observability_counters();
        }
        for kind in DialogWindowKind::ALL {
            if self.is_dialog_open(kind)
                && !self.windows.dialogs.contains_key(&kind)
                && !self.windows.dialogs_opening.contains(&kind)
            {
                self.open_or_focus_dialog_window(kind, cx);
            }
        }
    }

    pub(crate) fn close_push_window(
        &mut self,
        current_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.modals.pending_push = None;
        self.push_split_drag = None;
        let handle = self.windows.dialogs.remove(&DialogWindowKind::Push);
        self.windows.dialogs_opening.remove(&DialogWindowKind::Push);
        if let Some(w) = current_window {
            w.remove_window();
        } else if let Some(h) = handle {
            cx.spawn(async move |_, cx| {
                cx.update(|app_cx| {
                    let _ = h.update(app_cx, |_, window, _| {
                        window.remove_window();
                    });
                });
            })
            .detach();
        }
        self.sync_observability_counters();
        cx.notify();
    }

    pub(crate) fn open_remotes_modal_on_main_window(
        &mut self,
        current_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main_handle = self.windows.main;
        if main_handle == Some(current_window.window_handle()) {
            self.open_remotes_modal(current_window, cx);
            return;
        }
        self.close_push_window(Some(current_window), cx);
        if let Some(handle) = main_handle {
            let main_entity = cx.entity().clone();
            cx.spawn(async move |_, cx| {
                cx.update(|app_cx| {
                    let _ = handle.update(app_cx, |_, main_window, app_cx| {
                        main_entity.update(app_cx, |view, view_cx| {
                            view.open_remotes_modal(main_window, view_cx);
                        });
                    });
                });
            })
            .detach();
        }
    }

    pub(crate) fn open_push_modal_for_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        self.close_transient_popovers();
        let remote = self
            .repo_data
            .remotes
            .first()
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| "origin".to_string());
        self.modals.pending_push = Some(PendingPushModal {
            remote: remote.clone(),
            branch: branch.clone(),
            target_branch: branch.clone(),
            force_with_lease: false,
            push_tags: false,
            push_tags_all: true,
            is_loading: true,
            is_new_branch: false,
            commits: Vec::new(),
            selected_commit_oid: None,
            selected_file: None,
            collapsed_dirs: HashSet::new(),
            push_menu_open: false,
            push_tags_menu_open: false,
            remote_menu_open: false,
            target_branch_menu_open: false,
            target_branch_input: None,
            split_right_width_px: 370.0,
        });
        self.load_push_preview_async(remote, branch.clone(), branch, cx);
        self.open_or_focus_dialog_window(DialogWindowKind::Push, cx);
        cx.notify();
    }

    pub(crate) fn is_branch_favorite(&self, branch: &str) -> bool {
        self.branches_tree.favorites.contains(branch)
            || self.shell.status.active_branch.as_deref() == Some(branch)
    }

    pub(crate) fn toggle_branch_favorite(&mut self, branch: String, cx: &mut Context<Self>) {
        if !self.branches_tree.favorites.remove(&branch) {
            self.branches_tree.favorites.insert(branch);
        }
        cx.notify();
    }

    pub(crate) fn expand_all_branch_dirs(&mut self, cx: &mut Context<Self>) {
        self.branches_tree.local_expanded = true;
        self.branches_tree.remote_expanded = true;
        self.branches_tree.tags_expanded = true;
        self.branches_tree.collapsed_dirs.clear();
        cx.notify();
    }

    pub(crate) fn collapse_all_branch_dirs(&mut self, cx: &mut Context<Self>) {
        let mut dirs = HashSet::new();
        for b in &self.workbench.branches {
            let scope = if b.is_remote { "remote" } else { "local" };
            let parts: Vec<&str> = b.name.split('/').filter(|s| !s.is_empty()).collect();
            for d in 1..parts.len() {
                dirs.insert(format!("{scope}/{}", parts[..d].join("/")));
            }
        }
        self.branches_tree.collapsed_dirs = dirs;
        cx.notify();
    }

    /// Apply (or clear) a single-branch Git Log filter, loading branch-specific commits
    /// asynchronously when the branch tip is older than the initial `--all` commit window.
    pub(crate) fn set_commit_log_branch_filter(
        &mut self,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.commit_log_filter.current_branch_only = false;
        self.commit_log_filter.multi_branch_filter.clear();
        self.commit_log_filter.branch_filter = branch.clone();
        self.commit_log_filter.branch_filter_tip = None;

        if let Some(ref ref_name) = branch
            && self.has_valid_repo
        {
            let tip_in_loaded = self
                .workbench
                .branches
                .iter()
                .find(|b| b.name == *ref_name)
                .filter(|b| !b.short_oid.is_empty())
                .is_some_and(|b| {
                    self.workbench
                        .commits
                        .iter()
                        .any(|c| c.oid.starts_with(&b.short_oid))
                });
            if !tip_in_loaded {
                let repo = self.active_repo_path();
                let req_gen = self.repo_generation;
                let bg_rt = Arc::clone(&self.bg_rt);
                let pool = self.pool.clone();
                let rev = ref_name.clone();
                let rev_check = ref_name.clone();
                cx.spawn(async move |this, cx| {
                    let res = run_bg(&bg_rt, async move {
                        pool.load_commit_log_for_rev(&repo, &rev, 500).await
                    })
                    .await
                    .and_then(|r| r);
                    let _ = this.update(cx, |view, cx| {
                        if view.repo_generation != req_gen
                            || view.commit_log_filter.branch_filter.as_deref()
                                != Some(rev_check.as_str())
                        {
                            return;
                        }
                        if let Ok(commits) = res {
                            view.commit_log_filter.branch_filter_tip =
                                commits.first().map(|c| c.oid.clone());
                            if !commits.is_empty() {
                                view.workbench.append_shared_commits(commits);
                            }
                            view.notify_commit_log(cx);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        self.notify_commit_log(cx);
        cx.notify();
    }

    pub(crate) fn action_filter_log_by_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        self.center_tabs.active = CenterTab::GitLog;
        self.clear_diff_hunk_status();
        self.set_commit_log_branch_filter(Some(branch), cx);
    }

    pub(crate) fn action_add_worktree_for_branch(
        &mut self,
        branch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shell.active_left_panel = Some(ToolPanel::Worktrees);
        self.shell
            .set_active_pane(ActivePane::LeftDock(ToolPanel::Worktrees));
        self.worktree_inputs.branch_input.update(cx, |inp, cx| {
            inp.set_value(branch, window, cx);
        });
        self.action_create_worktree(window, cx);
    }

    pub(crate) fn action_delete_tag(&mut self, tag: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let t = tag.clone();
        self.run_git_write_action(
            format!("git tag -d {tag}"),
            format!("Deleting tag '{tag}'..."),
            async move {
                ops::delete_tag(&repo, &t).await?;
                Ok(format!("Deleted tag '{t}'"))
            },
            cx,
        );
    }

    pub(crate) fn action_cherry_pick_commit(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git cherry-pick {short}"),
            format!("Cherry-picking {short}..."),
            async move {
                ops::cherry_pick(&repo, &oid).await?;
                Ok(format!("Cherry-picked {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_revert_commit(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git revert --no-edit {short}"),
            format!("Reverting {short}..."),
            async move {
                ops::revert_commit(&repo, &oid).await?;
                Ok(format!("Reverted {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_checkout_revision(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git checkout {short}"),
            format!("Checking out {short}..."),
            async move {
                ops::checkout_revision(&repo, &oid).await?;
                Ok(format!("Checked out {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_undo_head_commit(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            "git reset --soft HEAD~1".to_string(),
            "Undoing HEAD commit...".to_string(),
            async move {
                ops::undo_head_commit(&repo).await?;
                Ok("Undid HEAD commit (changes kept staged)".to_string())
            },
            cx,
        );
    }

    pub(crate) fn action_rebase_onto(&mut self, target_ref: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = target_ref.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git rebase {short}"),
            format!("Rebasing onto {short}..."),
            async move {
                ops::rebase_onto(&repo, &target_ref).await?;
                Ok(format!("Rebased onto {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_push_up_to(&mut self, oid: String, cx: &mut Context<Self>) {
        let Some(branch) = self.shell.status.active_branch.clone() else {
            self.push_toast(
                translate("context.push_all_up_to_here"),
                "Detached HEAD: checkout a branch first".to_string(),
                true,
                cx,
            );
            return;
        };
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        let branch_for_msg = branch.clone();
        self.run_git_write_action(
            format!("git push origin {short}:refs/heads/{branch}"),
            format!("Pushing up to {short}..."),
            async move {
                ops::push_up_to_commit(&repo, "origin", &oid, &branch).await?;
                Ok(format!("Pushed up to {short} on origin/{branch_for_msg}"))
            },
            cx,
        );
    }

    pub(crate) fn action_create_patch(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                ops::format_commit_patch(&repo, &oid).await
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| match res {
                Ok(patch) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(patch));
                    view.show_balloon_toast(
                        graft_ui_shell::components::IntBannerKind::Success,
                        translate("context.create_patch"),
                        Some(format!("Copied patch for {short} to clipboard")),
                        cx,
                    );
                }
                Err(e) => {
                    view.push_toast(translate("context.create_patch"), e.to_string(), true, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_view_commit_in_browser(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(
                &bg_rt,
                async move { ops::remote_commit_url(&repo, &oid).await },
            )
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| match res {
                Ok(url) => {
                    cx.open_url(&url);
                    view.show_balloon_toast(
                        graft_ui_shell::components::IntBannerKind::Info,
                        translate("context.view_in_browser"),
                        Some(url),
                        cx,
                    );
                }
                Err(e) => {
                    view.push_toast(
                        translate("context.view_in_browser"),
                        e.to_string(),
                        true,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_go_to_parent_commit(&mut self, oid: &str, cx: &mut Context<Self>) {
        if let Some(parent_oid) = self
            .workbench
            .commits
            .iter()
            .find(|c| c.oid == oid)
            .and_then(|c| c.parents.first())
            .cloned()
        {
            self.select_commit(parent_oid, cx);
        }
    }

    pub(crate) fn action_go_to_child_commit(&mut self, oid: &str, cx: &mut Context<Self>) {
        if let Some(child_oid) = self
            .workbench
            .commits
            .iter()
            .find(|c| c.parents.iter().any(|p| p == oid))
            .map(|c| c.oid.clone())
        {
            self.select_commit(child_oid, cx);
        }
    }

    pub(crate) fn load_diff_blame_if_needed(&mut self, cx: &mut Context<Self>) {
        if !self.diff_opts.show_blame || !self.has_valid_repo {
            return;
        }
        // Skip full-file `git blame --porcelain` on streaming large diffs (> 2 MiB) to protect RSS.
        if self.diff_data.large_diff_meta.is_some() {
            self.diff_data.blame_lines.clear();
            self.diff_data.blame_loaded_for = None;
            return;
        }
        let active_commit_tab_oid = match &self.center_tabs.active {
            CenterTab::Diff(DiffTabKey::CommitFile { oid, path, .. }) => {
                Some((path.as_str(), oid.as_str()))
            }
            _ => None,
        };
        let compare_target = if self.diff_data.compare_labels.is_some() {
            self.modals
                .commit_compare
                .as_ref()
                .map(|c| (c.compare_with_local, c.new_oid.as_str()))
        } else {
            None
        };
        let Some(target) = resolve_diff_blame_target(
            &self.diff_data.source,
            active_commit_tab_oid,
            compare_target,
            self.commit_selection.selected_oid.as_deref(),
        ) else {
            self.diff_data.blame_lines.clear();
            self.diff_data.blame_loaded_for = None;
            return;
        };
        let key = target.cache_key();
        if self.diff_data.blame_loaded_for.as_deref() == Some(key.as_str()) {
            return;
        }
        self.diff_data.blame_lines.clear();
        self.diff_data.blame_loaded_for = Some(key.clone());
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                match target {
                    DiffBlameTarget::WorkingContents { path, contents, .. } => {
                        ops::blame_file_with_contents(&repo, &path, &contents).await
                    }
                    DiffBlameTarget::Commit { path, rev, .. } => {
                        ops::blame_file(&repo, Some(&rev), &path).await
                    }
                }
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen
                    || view.diff_data.blame_loaded_for.as_deref() != Some(key.as_str())
                {
                    return;
                }
                match res {
                    Ok(lines) => view.diff_data.blame_lines = lines,
                    Err(_) => view.diff_data.blame_lines.clear(),
                }
                view.notify_diff_viewer(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_stashes(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            self.repo_data.stashes.clear();
            cx.notify();
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move { ops::list_stashes(&repo).await })
                .await
                .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                if let Ok(entries) = res {
                    view.repo_data.stashes = entries;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_stash_apply(&mut self, selector: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let sel_label = selector.clone();
        self.run_git_write_action(
            format!("git stash apply {selector}"),
            format!("Applying {selector}..."),
            async move {
                ops::stash_apply(&repo, &selector).await?;
                Ok(format!("Applied {sel_label}"))
            },
            cx,
        );
    }

    pub(crate) fn action_stash_pop_ref(&mut self, selector: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let sel_label = selector.clone();
        self.run_git_write_action(
            format!("git stash pop {selector}"),
            format!("Popping {selector}..."),
            async move {
                ops::stash_pop_ref(&repo, &selector).await?;
                Ok(format!("Popped {sel_label}"))
            },
            cx,
        );
    }

    pub(crate) fn action_stash_drop(&mut self, selector: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let sel_label = selector.clone();
        self.run_git_write_action(
            format!("git stash drop {selector}"),
            format!("Dropping {selector}..."),
            async move {
                ops::stash_drop(&repo, &selector).await?;
                Ok(format!("Dropped {sel_label}"))
            },
            cx,
        );
    }

    pub(crate) fn load_shelves(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            self.repo_data.shelves.clear();
            cx.notify();
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move { ops::list_shelves(&repo).await })
                .await
                .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                if let Ok(entries) = res {
                    view.repo_data.shelves = entries;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_shelve_changes(
        &mut self,
        name: String,
        paths: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let label = name.clone();
        let scope_label = if paths.is_empty() {
            format!("shelf save '{name}'")
        } else {
            format!("shelf save '{name}' ({} file(s))", paths.len())
        };
        self.run_git_write_action(
            scope_label,
            format!("Shelving changes as '{name}'..."),
            async move {
                let entry = ops::shelve_selected_paths(&repo, &name, &paths).await?;
                Ok(format!("Shelved '{}' ({} bytes)", label, entry.size_bytes))
            },
            cx,
        );
    }

    pub(crate) fn load_shelf_preview(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(
                &bg_rt,
                async move { ops::read_shelf_patch(&repo, &id).await },
            )
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                match res {
                    Ok(patch) => {
                        let files = ops::parse_patch_file_paths(&patch);
                        view.modals.patch_preview = Some(PatchPreviewState {
                            title,
                            files,
                            patch,
                        });
                        cx.notify();
                    }
                    Err(err) => {
                        view.push_toast(translate("shelf.preview"), err.to_string(), true, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn load_stash_preview(&mut self, selector: String, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let title = selector.clone();
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                ops::stash_show_patch(&repo, &selector).await
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                match res {
                    Ok(patch) => {
                        let files = ops::parse_patch_file_paths(&patch);
                        view.modals.patch_preview = Some(PatchPreviewState {
                            title,
                            files,
                            patch,
                        });
                        cx.notify();
                    }
                    Err(err) => {
                        view.push_toast(translate("stash.preview"), err.to_string(), true, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_unshelve(
        &mut self,
        id: String,
        remove_after: bool,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let id_label = id.clone();
        self.run_git_write_action(
            format!("shelf unshelve {id}"),
            format!("Unshelving {id}..."),
            async move {
                ops::unshelve_entry(&repo, &id, remove_after).await?;
                Ok(format!("Unshelved {id_label}"))
            },
            cx,
        );
    }

    pub(crate) fn action_delete_shelf(&mut self, id: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let id_label = id.clone();
        self.run_git_write_action(
            format!("shelf delete {id}"),
            format!("Deleting shelf {id}..."),
            async move {
                ops::delete_shelf_entry(&repo, &id).await?;
                Ok(format!("Deleted shelf {id_label}"))
            },
            cx,
        );
    }

    pub(crate) fn load_tags(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            self.repo_data.tags.clear();
            cx.notify();
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move { ops::list_tags(&repo).await })
                .await
                .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                if let Ok(tags) = res {
                    view.repo_data.tags = tags;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn load_submodules(&mut self, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            self.branches_tree.submodules.clear();
            cx.notify();
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move { ops::list_submodules(&repo).await })
                .await
                .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                if let Ok(subs) = res {
                    view.branches_tree.submodules = subs;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_submodule_init(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let label = path.as_deref().unwrap_or("all").to_string();
        self.run_git_write_action(
            format!("git submodule init ({label})"),
            format!("Initializing submodule(s) ({label})..."),
            async move {
                ops::submodule_init(&repo, path.as_deref()).await?;
                Ok(format!("Initialized submodule(s): {label}"))
            },
            cx,
        );
    }

    pub(crate) fn action_submodule_update(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let label = path.as_deref().unwrap_or("all").to_string();
        self.run_git_write_action(
            format!("git submodule update --init --recursive ({label})"),
            format!("Updating submodule(s) ({label})..."),
            async move {
                ops::submodule_update_recursive(&repo, path.as_deref()).await?;
                Ok(format!("Updated submodule(s): {label}"))
            },
            cx,
        );
    }

    pub(crate) fn action_lfs_pull_file(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let display = rel_path.clone();
        self.run_git_write_action(
            format!("git lfs pull --include={display}"),
            format!("Pulling Git LFS object for {display}..."),
            async move {
                ops::lfs_pull_file(&repo, &rel_path).await?;
                Ok(format!("Pulled LFS object: {display}"))
            },
            cx,
        );
    }

    pub(crate) fn open_text_prompt(
        &mut self,
        prompt: PendingTextPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_transient_popovers();
        self.branch_picker.open = false;
        let placeholder = match &prompt {
            PendingTextPrompt::NewBranch { .. } => {
                translate("dialog.prompt.new_branch_placeholder")
            }
            PendingTextPrompt::NewTag { .. } => translate("dialog.prompt.new_tag_placeholder"),
            PendingTextPrompt::CheckoutRevision => {
                translate("dialog.prompt.checkout_rev_placeholder")
            }
            PendingTextPrompt::FilterByPath => translate("dialog.prompt.filter_path_placeholder"),
            PendingTextPrompt::FilterByBranches => {
                translate("dialog.prompt.filter_branches_placeholder")
            }
            PendingTextPrompt::ShelveChanges { .. } => {
                translate("dialog.prompt.shelve_placeholder")
            }
            PendingTextPrompt::EditCommitMessage { .. } => {
                translate("dialog.prompt.edit_commit_msg_placeholder")
            }
            PendingTextPrompt::RenameBranch { .. } => {
                translate("dialog.prompt.rename_branch_placeholder")
            }
            PendingTextPrompt::SetBranchUpstream { .. } => {
                translate("dialog.prompt.set_upstream_placeholder")
            }
            PendingTextPrompt::NewProjectFile { .. } => {
                translate("dialog.prompt.new_file_placeholder")
            }
            PendingTextPrompt::NewProjectFolder { .. } => {
                translate("dialog.prompt.new_folder_placeholder")
            }
            PendingTextPrompt::RenameProjectEntry { .. } => {
                translate("dialog.prompt.rename_entry_placeholder")
            }
            PendingTextPrompt::NewProjectGroup | PendingTextPrompt::RenameProjectGroup { .. } => {
                translate("project.group_name_placeholder")
            }
            PendingTextPrompt::CloneRepository => translate("project.clone_url_placeholder"),
        };
        let initial_value = match &prompt {
            PendingTextPrompt::FilterByPath => self
                .commit_log_filter
                .path_filter
                .clone()
                .unwrap_or_default(),
            PendingTextPrompt::FilterByBranches => {
                self.commit_log_filter.multi_branch_filter.join(", ")
            }
            PendingTextPrompt::EditCommitMessage { current_summary } => current_summary.clone(),
            PendingTextPrompt::RenameBranch { old_name } => old_name.clone(),
            PendingTextPrompt::SetBranchUpstream {
                branch,
                current_upstream,
            } => current_upstream.clone().unwrap_or_else(|| {
                let preferred_origin = format!("origin/{branch}");
                self.workbench
                    .branches
                    .iter()
                    .find(|b| b.is_remote && b.name == preferred_origin)
                    .or_else(|| {
                        self.workbench.branches.iter().find(|b| {
                            b.is_remote
                                && b.name
                                    .split_once('/')
                                    .is_some_and(|(_, leaf)| leaf == branch.as_str())
                        })
                    })
                    .map(|b| b.name.clone())
                    .unwrap_or(preferred_origin)
            }),
            PendingTextPrompt::RenameProjectEntry { old_rel, .. } => old_rel.clone(),
            PendingTextPrompt::RenameProjectGroup { old_name } => old_name.clone(),
            _ => String::new(),
        };
        self.modals.prompt_branch_checkout = true;
        self.modals.prompt_branch_overwrite = false;
        self.modals.pending_prompt = Some(prompt);
        self.modals.prompt_input.update(cx, |inp, cx| {
            inp.set_placeholder(placeholder, window, cx);
            inp.set_value(initial_value, window, cx);
            inp.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn set_commit_log_path_filter(
        &mut self,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = path.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
            self.commit_log_filter.path_filter = None;
            self.commit_log_filter.path_filter_oids = None;
            cx.notify();
            return;
        };
        self.commit_log_filter.path_filter = Some(path.clone());
        self.commit_log_filter.path_filter_oids = Some(HashSet::new());
        cx.notify();
        if !self.has_valid_repo {
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let expected_path = path.clone();
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                ops::list_commits_for_path(&repo, &path, 1000).await
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen
                    || view.commit_log_filter.path_filter.as_deref() != Some(expected_path.as_str())
                {
                    return;
                }
                match res {
                    Ok(oids) => {
                        view.commit_log_filter.path_filter_oids = Some(oids.into_iter().collect());
                    }
                    Err(err) => {
                        view.commit_log_filter.path_filter = None;
                        view.commit_log_filter.path_filter_oids = None;
                        view.push_toast(
                            translate("commit_log.filter_paths"),
                            err.to_string(),
                            true,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn submit_pending_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.modals.pending_prompt.take() else {
            return;
        };
        let value = self.modals.prompt_input.read(cx).value().trim().to_string();
        if value.is_empty() {
            self.modals.pending_prompt = Some(prompt);
            cx.notify();
            return;
        }
        let repo = self.active_repo_path();
        match prompt {
            PendingTextPrompt::NewBranch { start_point } => {
                let branch_name = value.clone();
                let sp_clone = start_point.clone();
                let checkout = self.modals.prompt_branch_checkout;
                let overwrite = self.modals.prompt_branch_overwrite;
                let verb = match (checkout, overwrite) {
                    (true, false) => "checkout -b",
                    (true, true) => "checkout -B",
                    (false, false) => "branch",
                    (false, true) => "branch -f",
                };
                let cmd_label = match &start_point {
                    Some(sp) => format!(
                        "git {verb} {branch_name} {}",
                        sp.chars().take(7).collect::<String>()
                    ),
                    None => format!("git {verb} {branch_name}"),
                };
                self.run_git_write_action(
                    cmd_label,
                    format!("Creating branch {branch_name}..."),
                    async move {
                        ops::create_branch_with_options(
                            &repo,
                            &branch_name,
                            sp_clone.as_deref(),
                            checkout,
                            overwrite,
                        )
                        .await?;
                        if checkout {
                            Ok(format!("Created and switched to '{branch_name}'"))
                        } else {
                            Ok(format!("Created branch '{branch_name}'"))
                        }
                    },
                    cx,
                );
            }
            PendingTextPrompt::NewTag { target_oid } => {
                let tag_name = value.clone();
                let short = target_oid.chars().take(7).collect::<String>();
                self.run_git_write_action(
                    format!("git tag {tag_name} {short}"),
                    format!("Creating tag {tag_name}..."),
                    async move {
                        ops::create_tag_at(&repo, &tag_name, &target_oid).await?;
                        Ok(format!("Created tag '{tag_name}' at {short}"))
                    },
                    cx,
                );
            }
            PendingTextPrompt::CheckoutRevision => {
                self.action_checkout_revision(value, cx);
            }
            PendingTextPrompt::FilterByPath => {
                self.set_commit_log_path_filter(Some(value), cx);
            }
            PendingTextPrompt::FilterByBranches => {
                let branches: Vec<String> = value
                    .split([',', ';'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect();
                self.commit_log_filter.current_branch_only = false;
                self.commit_log_filter.branch_filter = None;
                self.commit_log_filter.multi_branch_filter = branches;
                cx.notify();
            }
            PendingTextPrompt::ShelveChanges { paths } => {
                self.action_shelve_changes(value, paths, cx);
            }
            PendingTextPrompt::EditCommitMessage { .. } => {
                self.action_amend_commit_message(value, cx);
            }
            PendingTextPrompt::RenameBranch { old_name } => {
                if value != old_name {
                    self.action_rename_branch(old_name, value, cx);
                }
            }
            PendingTextPrompt::SetBranchUpstream { branch, .. } => {
                self.action_set_branch_upstream(branch, value, cx);
            }
            PendingTextPrompt::NewProjectFile { parent_dir } => {
                let rel = if parent_dir.is_empty() {
                    value.clone()
                } else {
                    format!("{parent_dir}/{value}")
                };
                match crate::views::project_files::create_project_file(&repo, &rel) {
                    Ok(()) => {
                        if !parent_dir.is_empty() {
                            self.project_tree.expanded_dirs.insert(parent_dir);
                        }
                        self.refresh_project_tree(cx);
                        self.open_project_file_tab(rel.clone(), cx);
                        self.push_toast(translate("context.new_file"), rel, false, cx);
                        self.reload_repo(cx);
                    }
                    Err(err) => {
                        self.push_toast(translate("context.new_file"), err, true, cx);
                    }
                }
            }
            PendingTextPrompt::NewProjectFolder { parent_dir } => {
                let rel = if parent_dir.is_empty() {
                    value.clone()
                } else {
                    format!("{parent_dir}/{value}")
                };
                match crate::views::project_files::create_project_dir(&repo, &rel) {
                    Ok(()) => {
                        if !parent_dir.is_empty() {
                            self.project_tree.expanded_dirs.insert(parent_dir);
                        }
                        self.project_tree.expanded_dirs.insert(rel.clone());
                        self.refresh_project_tree(cx);
                        self.push_toast(translate("context.new_folder"), rel, false, cx);
                    }
                    Err(err) => {
                        self.push_toast(translate("context.new_folder"), err, true, cx);
                    }
                }
            }
            PendingTextPrompt::RenameProjectEntry { old_rel, is_dir } => {
                if value != old_rel {
                    match crate::views::project_files::rename_project_entry(&repo, &old_rel, &value)
                    {
                        Ok(()) => {
                            if !is_dir {
                                if let Some(tab) = self
                                    .center_tabs
                                    .files
                                    .iter_mut()
                                    .find(|t| t.rel_path == old_rel)
                                {
                                    *tab = crate::views::project_files::load_readonly_file_tab(
                                        &repo, &value,
                                    );
                                }
                                if self.center_tabs.active == CenterTab::File(old_rel.clone()) {
                                    self.center_tabs.active = CenterTab::File(value.clone());
                                }
                                if self.file_editor.path.as_deref() == Some(old_rel.as_str()) {
                                    self.file_editor.path = Some(value.clone());
                                }
                                if self.file_editor.loaded_path.as_deref() == Some(old_rel.as_str())
                                {
                                    self.file_editor.loaded_path = Some(value.clone());
                                }
                            }
                            self.refresh_project_tree(cx);
                            self.push_toast(
                                translate("context.rename"),
                                format!("{old_rel} -> {value}"),
                                false,
                                cx,
                            );
                            self.reload_repo(cx);
                        }
                        Err(err) => {
                            self.push_toast(translate("context.rename"), err, true, cx);
                        }
                    }
                }
            }
            PendingTextPrompt::NewProjectGroup => {
                self.create_project_group(value, cx);
            }
            PendingTextPrompt::RenameProjectGroup { old_name } => {
                self.rename_project_group(&old_name, value, cx);
            }
            PendingTextPrompt::CloneRepository => {
                let url = value.trim().to_string();
                if url.is_empty() {
                    return;
                }
                let derived_name = url
                    .trim_end_matches('/')
                    .rsplit(['/', ':'])
                    .next()
                    .unwrap_or("repository")
                    .trim_end_matches(".git");
                let folder_name = if derived_name.is_empty() {
                    "repository".to_string()
                } else {
                    derived_name.to_string()
                };
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some(SharedString::from(translate("project.clone_dir_label"))),
                });
                cx.spawn(async move |this, cx| {
                    let chosen = match rx.await {
                        Ok(Ok(Some(paths))) => paths.into_iter().next(),
                        _ => None,
                    };
                    let Some(parent) = chosen else {
                        return;
                    };
                    let target = parent.join(folder_name);
                    let _ = this.update(cx, |view, cx| {
                        view.action_clone_repository(url, target, cx);
                    });
                })
                .detach();
            }
        }
    }

    pub(crate) fn action_amend_commit_message(&mut self, message: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            "git commit --amend --only -m ...".to_string(),
            "Updating HEAD commit message...".to_string(),
            async move {
                ops::amend_commit_message(&repo, &message).await?;
                Ok("Updated HEAD commit message".to_string())
            },
            cx,
        );
    }

    pub(crate) fn action_commit_fixup(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git commit --fixup {short}"),
            format!("Creating fixup! commit for {short}..."),
            async move {
                ops::commit_fixup(&repo, &oid).await?;
                Ok(format!("Created fixup! commit for {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_commit_squash(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git commit --squash {short}"),
            format!("Creating squash! commit for {short}..."),
            async move {
                ops::commit_squash(&repo, &oid).await?;
                Ok(format!("Created squash! commit for {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_drop_commit(&mut self, oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = oid.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git rebase --onto {short}^ {short}"),
            format!("Dropping commit {short}..."),
            async move {
                ops::drop_commit(&repo, &oid).await?;
                Ok(format!("Dropped commit {short}"))
            },
            cx,
        );
    }

    /// Sort a set of commit OIDs oldest-first according to the loaded Commit Log order.
    pub(crate) fn order_commits_oldest_first(&self, oids: &[String]) -> Vec<String> {
        let mut indexed: Vec<(usize, String)> = oids
            .iter()
            .map(|oid| {
                let idx = self
                    .workbench
                    .commits
                    .iter()
                    .position(|c| &c.oid == oid)
                    .unwrap_or(usize::MAX);
                (idx, oid.clone())
            })
            .collect();
        // Higher index in Commit Log = older commit.
        indexed.sort_by_key(|item| std::cmp::Reverse(item.0));
        indexed.into_iter().map(|(_, oid)| oid).collect()
    }

    pub(crate) fn action_batch_cherry_pick(&mut self, oids: Vec<String>, cx: &mut Context<Self>) {
        let ordered = self.order_commits_oldest_first(&oids);
        if ordered.is_empty() {
            return;
        }
        let count = ordered.len();
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git cherry-pick ({count} commits)"),
            format!("Cherry-picking {count} commits..."),
            async move {
                ops::cherry_pick_commits(&repo, &ordered).await?;
                Ok(format!("Cherry-picked {count} commits"))
            },
            cx,
        );
    }

    pub(crate) fn action_batch_drop_commits(&mut self, oids: Vec<String>, cx: &mut Context<Self>) {
        let ordered = self.order_commits_oldest_first(&oids);
        let Some(oldest) = ordered.first().cloned() else {
            return;
        };
        let count = ordered.len();
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git rebase -i (drop {count} commits)"),
            format!("Dropping {count} commits..."),
            async move {
                ops::batch_drop_commits(&repo, &oldest, &ordered).await?;
                Ok(format!("Dropped {count} commits"))
            },
            cx,
        );
    }

    pub(crate) fn action_batch_squash_commits(
        &mut self,
        oids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let ordered = self.order_commits_oldest_first(&oids);
        if ordered.len() < 2 {
            return;
        }
        let oldest = ordered[0].clone();
        let count = ordered.len();
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git rebase -i (squash {count} commits)"),
            format!("Squashing {count} commits..."),
            async move {
                ops::batch_squash_commits(&repo, &oldest, &ordered).await?;
                Ok(format!("Squashed {count} commits"))
            },
            cx,
        );
    }

    pub(crate) fn action_compare_two_commits(
        &mut self,
        oid_a: String,
        oid_b: String,
        cx: &mut Context<Self>,
    ) {
        if !self.has_valid_repo {
            return;
        }
        let ordered = self.order_commits_oldest_first(&[oid_a, oid_b]);
        if ordered.len() < 2 {
            return;
        }
        let old_oid = ordered[0].clone();
        let new_oid = ordered[1].clone();
        let old_short = old_oid.chars().take(7).collect::<String>();
        let new_short = new_oid.chars().take(7).collect::<String>();
        let old_summary = self
            .workbench
            .commits
            .iter()
            .find(|c| c.oid == old_oid)
            .map(|c| c.summary.clone())
            .unwrap_or_default();
        let new_summary = self
            .workbench
            .commits
            .iter()
            .find(|c| c.oid == new_oid)
            .map(|c| c.summary.clone())
            .unwrap_or_default();
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let old_bg = old_oid.clone();
        let new_bg = new_oid.clone();
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                ops::diff_names_between_revs(&repo, &old_bg, &new_bg).await
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match res {
                    Ok(files) => {
                        let first_file = files.first().map(|(_, p)| p.clone());
                        view.modals.commit_compare = Some(CommitCompareModalState {
                            old_oid,
                            old_short,
                            old_summary,
                            new_oid,
                            new_short,
                            new_summary,
                            compare_with_local: false,
                            files,
                            selected_file: first_file.clone(),
                            scroll_handle: UniformListScrollHandle::new(),
                        });
                        if let Some(path) = first_file {
                            view.select_compare_commit_file(path, cx);
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        view.push_toast(
                            translate("compare_commits.title"),
                            e.to_string(),
                            true,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn select_compare_commit_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some((old_oid, new_oid, old_label, new_label, compare_with_local)) =
            self.modals.commit_compare.as_ref().map(|c| {
                (
                    c.old_oid.clone(),
                    c.new_oid.clone(),
                    c.old_short.clone(),
                    c.new_short.clone(),
                    c.compare_with_local,
                )
            })
        else {
            return;
        };
        if let Some(ref mut cmp) = self.modals.commit_compare {
            cmp.selected_file = Some(path.clone());
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let pool = self.pool.clone();
        let diff_options = self.diff_data.options;
        let bg_rt = Arc::clone(&self.bg_rt);
        let path_bg = path.clone();
        let new_oid_tab = if compare_with_local {
            old_oid.clone()
        } else {
            new_oid.clone()
        };
        cx.spawn(async move |this, cx| {
            let outcome = run_bg(&bg_rt, async move {
                let new_rev = (!compare_with_local).then_some(new_oid.as_str());
                pool.load_rev_pair_diff(&repo, &old_oid, new_rev, &path_bg, diff_options)
                    .await
                    .ok()
            })
            .await
            .ok()
            .flatten();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                let tab_key = DiffTabKey::CommitFile {
                    oid: new_oid_tab.clone(),
                    parent_oid: None,
                    path: path.clone(),
                };
                view.open_commit_diff_tab(new_oid_tab, path.clone(), cx);
                view.diff_data.compare_labels = Some((old_label, new_label));
                view.diff_data.large_conflict_notice = None;
                match outcome {
                    Some(DiffLoadOutcome::FullPair {
                        old_bytes,
                        new_bytes,
                    }) => {
                        view.diff_data.large_diff_meta = None;
                        view.diff_data.source = DiffSource::CommitFile {
                            path,
                            old_bytes: Arc::from(old_bytes),
                            new_bytes: Arc::from(new_bytes),
                        };
                        view.recompute_diff();
                    }
                    Some(DiffLoadOutcome::StreamingLarge {
                        hunks,
                        old_bytes,
                        new_bytes,
                        truncated,
                    }) => {
                        view.diff_data.syntax_cache = None;
                        view.diff_data.large_diff_meta = Some(LargeDiffMeta {
                            old_bytes,
                            new_bytes,
                            truncated,
                        });
                        view.diff_data.source = DiffSource::CommitFile {
                            path,
                            old_bytes: Arc::from([] as [u8; 0]),
                            new_bytes: Arc::from([] as [u8; 0]),
                        };
                        if hunks.is_empty() {
                            view.diff_data.content = DiffContent::Empty;
                            view.diff_data.render_cache = None;
                        } else {
                            view.diff_data.render_cache = Some(Arc::new(
                                crate::views::diff::DiffRenderCache::from_hunks(&hunks),
                            ));
                            view.diff_data.content = DiffContent::Hunks(Arc::new(hunks));
                        }
                    }
                    Some(DiffLoadOutcome::Binary { .. }) => {
                        view.diff_data.syntax_cache = None;
                        view.diff_data.render_cache = None;
                        view.diff_data.large_diff_meta = None;
                        view.diff_data.source = DiffSource::CommitFile {
                            path,
                            old_bytes: Arc::from([] as [u8; 0]),
                            new_bytes: Arc::from([] as [u8; 0]),
                        };
                        view.diff_data.content = DiffContent::Binary;
                    }
                    None => {
                        view.diff_data.syntax_cache = None;
                        view.diff_data.render_cache = None;
                        view.diff_data.large_diff_meta = None;
                        view.diff_data.source = DiffSource::CommitFile {
                            path,
                            old_bytes: Arc::from([] as [u8; 0]),
                            new_bytes: Arc::from([] as [u8; 0]),
                        };
                        view.diff_data.content = DiffContent::Empty;
                    }
                }
                view.sync_diff_tab_cache(&tab_key);
                view.sync_diff_markdown_rich_for_active_source(cx);
                view.load_diff_blame_if_needed(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn open_branch_filter_modal(&mut self, cx: &mut Context<Self>) {
        let mut selected: HashSet<String> = self
            .commit_log_filter
            .multi_branch_filter
            .iter()
            .cloned()
            .collect();
        if selected.is_empty()
            && let Some(single) = self.commit_log_filter.branch_filter.clone()
        {
            selected.insert(single);
        }
        self.modals.branch_filter_modal = Some(PendingBranchFilterModal { selected });
        cx.notify();
    }

    pub(crate) fn action_rebase_autosquash(&mut self, base_oid: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let short = base_oid.chars().take(7).collect::<String>();
        self.run_git_write_action(
            format!("git rebase -i --autosquash {short}^"),
            format!("Running autosquash rebase from {short}..."),
            async move {
                ops::rebase_autosquash(&repo, &base_oid).await?;
                Ok(format!("Completed autosquash rebase from {short}"))
            },
            cx,
        );
    }

    pub(crate) fn action_show_repo_at_revision(&mut self, oid: String, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let short_oid = oid.chars().take(7).collect::<String>();
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let oid_bg = oid.clone();
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                let files = ops::list_tree_at_revision(&repo, &oid_bg).await?;
                let first_preview = if let Some(first) = files.first() {
                    let (bytes, total, truncated) =
                        ops::stream_blob_prefix(&repo, &oid_bg, first, 256 * 1024)
                            .await
                            .unwrap_or_else(|_| (Vec::new(), 0, false));
                    format_revision_blob_preview_streamed(&bytes, total, truncated)
                } else {
                    String::new()
                };
                Ok::<_, anyhow::Error>((files, first_preview))
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match res {
                    Ok((files, preview_text)) => {
                        let selected_file = files.first().cloned();
                        view.modals.revision_browser = Some(RevisionBrowserState {
                            oid,
                            short_oid,
                            files,
                            selected_file,
                            preview_text: SharedString::from(preview_text),
                            scroll_handle: UniformListScrollHandle::new(),
                            markdown_preview_mode: true,
                            markdown_preview: None,
                        });
                        view.sync_revision_browser_markdown_preview();
                        cx.notify();
                    }
                    Err(e) => {
                        view.push_toast(
                            translate("context.show_repo_at_revision"),
                            e.to_string(),
                            true,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn select_revision_browser_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(oid) = self.modals.revision_browser.as_ref().map(|r| r.oid.clone()) else {
            return;
        };
        if let Some(ref mut rb) = self.modals.revision_browser {
            rb.selected_file = Some(path.clone());
            rb.preview_text = SharedString::from("Loading...");
        }
        cx.notify();
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let path_check = path.clone();
        cx.spawn(async move |this, cx| {
            let (bytes, total, truncated) = run_bg(&bg_rt, async move {
                ops::stream_blob_prefix(&repo, &oid, &path, 256 * 1024)
                    .await
                    .unwrap_or_else(|_| (Vec::new(), 0, false))
            })
            .await
            .unwrap_or_else(|_| (Vec::new(), 0, false));
            let text = format_revision_blob_preview_streamed(&bytes, total, truncated);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                if let Some(ref mut rb) = view.modals.revision_browser
                    && rb.selected_file.as_deref() == Some(path_check.as_str())
                {
                    rb.preview_text = SharedString::from(text);
                    view.sync_revision_browser_markdown_preview();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_compare_commit_with_local(&mut self, oid: String, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let display_label = if oid.len() == 40 && oid.chars().all(|c| c.is_ascii_hexdigit()) {
            oid.chars().take(7).collect::<String>()
        } else {
            oid.clone()
        };
        let local_label = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| translate("diff.rev_local"));
        let bg_rt = Arc::clone(&self.bg_rt);
        let oid_bg = oid.clone();
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                ops::diff_names_against_local(&repo, &oid_bg).await
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match res {
                    Ok(entries) => {
                        if let Some((_, first_path)) = entries.first().cloned() {
                            let count = entries.len();
                            view.modals.commit_compare = Some(CommitCompareModalState {
                                old_oid: oid.clone(),
                                old_short: display_label.clone(),
                                old_summary: String::new(),
                                new_oid: "LOCAL".to_string(),
                                new_short: translate("diff.rev_local"),
                                new_summary: local_label,
                                compare_with_local: true,
                                files: entries,
                                selected_file: Some(first_path.clone()),
                                scroll_handle: UniformListScrollHandle::new(),
                            });
                            view.select_compare_commit_file(first_path, cx);
                            view.show_balloon_toast(
                                graft_ui_shell::components::IntBannerKind::Info,
                                translate("context.compare_with_local"),
                                Some(format!(
                                    "{count} file(s) differ between {display_label} and local working tree"
                                )),
                                cx,
                            );
                        } else {
                            view.show_balloon_toast(
                                graft_ui_shell::components::IntBannerKind::Info,
                                translate("context.compare_with_local"),
                                Some(format!(
                                    "Working tree matches {display_label} (no differences)"
                                )),
                                cx,
                            );
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        view.push_toast(
                            translate("context.compare_with_local"),
                            e.to_string(),
                            true,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_revert_commit_file(
        &mut self,
        oid: String,
        path: String,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let parent_rev = format!("{oid}^");
        let short = oid.chars().take(7).collect::<String>();
        let path_label = path.clone();
        self.run_git_write_action(
            format!("git checkout {short}^ -- {path}"),
            format!("Reverting {path} to parent of {short}..."),
            async move {
                ops::revert_file_to_revision(&repo, &parent_rev, &path).await?;
                Ok(format!("Restored {path_label} from {short}^"))
            },
            cx,
        );
    }

    pub(crate) fn action_open_worktree_terminal(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let cmd = worktree::build_launcher_command(ExternalLauncher::SystemTerminal, &path);
        match std::process::Command::new(cmd.program)
            .args(&cmd.args)
            .spawn()
        {
            Ok(_) => {
                self.status_message = format!("Opened terminal in {}", path.display());
            }
            Err(e) => {
                self.status_message = format!("Failed to launch terminal ({}): {e}", cmd.program);
            }
        }
        cx.notify();
    }

    fn active_working_diff_path_and_hunk(&self, hunk_idx: usize) -> Option<(String, &DiffHunk)> {
        let DiffSource::WorkingFile { path, .. } = &self.diff_data.source else {
            return None;
        };
        let DiffContent::Hunks(hunks) = &self.diff_data.content else {
            return None;
        };
        let hunk = hunks.get(hunk_idx)?;
        Some((path.clone(), hunk))
    }

    pub(crate) fn action_stage_hunk(
        &mut self,
        file_path: String,
        hunk: DiffHunk,
        cx: &mut Context<Self>,
    ) {
        let repo = self.active_repo_path();
        let patch = format_hunk_patch(&file_path, &hunk);
        self.run_git_write_action(
            format!("git apply --cached ({file_path})"),
            format!("Staging hunk in {file_path}..."),
            async move {
                ops::stage_hunk_patch(&repo, &patch).await?;
                Ok(format!("Staged hunk in {file_path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_stage_hunk_by_idx(&mut self, hunk_idx: usize, cx: &mut Context<Self>) {
        let Some((file_path, patch)) = self
            .active_working_diff_path_and_hunk(hunk_idx)
            .map(|(path, hunk)| (path.clone(), format_hunk_patch(&path, hunk)))
        else {
            return;
        };
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git apply --cached ({file_path})"),
            format!("Staging hunk in {file_path}..."),
            async move {
                ops::stage_hunk_patch(&repo, &patch).await?;
                Ok(format!("Staged hunk in {file_path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_unstage_hunk_by_idx(&mut self, hunk_idx: usize, cx: &mut Context<Self>) {
        let Some((file_path, patch)) = self
            .active_working_diff_path_and_hunk(hunk_idx)
            .map(|(path, hunk)| (path.clone(), format_hunk_patch(&path, hunk)))
        else {
            return;
        };
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git apply --cached --reverse ({file_path})"),
            format!("Unstaging hunk in {file_path}..."),
            async move {
                ops::unstage_hunk_patch(&repo, &patch).await?;
                Ok(format!("Unstaged hunk in {file_path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_revert_hunk_by_idx(&mut self, hunk_idx: usize, cx: &mut Context<Self>) {
        let Some((file_path, patch)) = self
            .active_working_diff_path_and_hunk(hunk_idx)
            .map(|(path, hunk)| (path.clone(), format_hunk_patch(&path, hunk)))
        else {
            return;
        };
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git apply --reverse ({file_path})"),
            format!("Reverting hunk in {file_path}..."),
            async move {
                ops::revert_hunk_patch(&repo, &patch).await?;
                Ok(format!("Reverted hunk in {file_path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_stage_lines_by_idx(
        &mut self,
        hunk_idx: usize,
        line_indices: &[usize],
        cx: &mut Context<Self>,
    ) {
        let Some((file_path, patch)) =
            self.active_working_diff_path_and_hunk(hunk_idx)
                .and_then(|(path, hunk)| {
                    format_line_patch(&path, hunk, line_indices, false).map(|patch| (path, patch))
                })
        else {
            return;
        };
        let repo = self.active_repo_path();
        let n = line_indices.len();
        self.run_git_write_action(
            format!("git apply --cached ({file_path}, {n} line(s))"),
            format!("Staging line(s) in {file_path}..."),
            async move {
                ops::stage_hunk_patch(&repo, &patch).await?;
                Ok(format!("Staged {n} line(s) in {file_path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_unstage_lines_by_idx(
        &mut self,
        hunk_idx: usize,
        line_indices: &[usize],
        cx: &mut Context<Self>,
    ) {
        let Some((file_path, patch)) =
            self.active_working_diff_path_and_hunk(hunk_idx)
                .and_then(|(path, hunk)| {
                    format_line_patch(&path, hunk, line_indices, true).map(|patch| (path, patch))
                })
        else {
            return;
        };
        let repo = self.active_repo_path();
        let n = line_indices.len();
        self.run_git_write_action(
            format!("git apply --cached --reverse ({file_path}, {n} line(s))"),
            format!("Unstaging line(s) in {file_path}..."),
            async move {
                ops::unstage_hunk_patch(&repo, &patch).await?;
                Ok(format!("Unstaged {n} line(s) in {file_path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_revert_lines_by_idx(
        &mut self,
        hunk_idx: usize,
        line_indices: &[usize],
        cx: &mut Context<Self>,
    ) {
        let Some((file_path, patch)) =
            self.active_working_diff_path_and_hunk(hunk_idx)
                .and_then(|(path, hunk)| {
                    format_line_patch(&path, hunk, line_indices, true).map(|patch| (path, patch))
                })
        else {
            return;
        };
        let repo = self.active_repo_path();
        let n = line_indices.len();
        self.run_git_write_action(
            format!("git apply --reverse ({file_path}, {n} line(s))"),
            format!("Reverting line(s) in {file_path}..."),
            async move {
                ops::revert_hunk_patch(&repo, &patch).await?;
                Ok(format!("Reverted {n} line(s) in {file_path}"))
            },
            cx,
        );
    }

    pub(crate) fn enter_diff_right_edit(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.active_repo_path();
        if self.diff_data.large_diff_meta.is_some()
            || std::fs::metadata(root.join(rel_path))
                .map(|m| m.len())
                .unwrap_or(0)
                > LARGE_DIFF_THRESHOLD
        {
            self.push_toast(
                translate("file_viewer.edit"),
                translate("diff.edit_disabled_large"),
                false,
                cx,
            );
            return;
        }
        let (text, uses_crlf) =
            match crate::views::project_files::read_editable_file(&root, rel_path) {
                Ok(res) => res,
                Err(err) => {
                    self.push_toast(translate("file_viewer.edit_failed"), err, true, cx);
                    return;
                }
            };
        let lang = graft_syntax::detect_language(Path::new(rel_path), text.lines().next())
            .gpui_language_name()
            .unwrap_or("text");
        let diff_right_editor = self.ensure_diff_right_editor(window, cx);
        self.diff_right_editor.syncing = true;
        diff_right_editor.update(cx, |ed, cx| {
            ed.set_value(text, window, cx);
            ed.set_highlighter(lang, cx);
        });
        self.diff_right_editor.syncing = false;
        self.diff_right_editor.path = Some(rel_path.to_string());
        self.diff_right_editor.dirty = false;
        self.diff_right_editor.crlf = uses_crlf;
        self.diff_opts.view_mode = DiffViewMode::SideBySide;
        self.shell.set_active_pane(ActivePane::DiffOrMerge);
        diff_right_editor
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    pub(crate) fn save_diff_right_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rel_path) = self.diff_right_editor.path.clone() else {
            return false;
        };
        let Some(editor) = self.diff_right_editor.editor.as_ref() else {
            return false;
        };
        let content = editor.read(cx).value().to_string();
        let root = self.active_repo_path();
        if let Err(err) = crate::views::project_files::write_editable_file(
            &root,
            &rel_path,
            &content,
            self.diff_right_editor.crlf,
        ) {
            self.push_toast(translate("file_viewer.save_failed"), err, true, cx);
            return false;
        }
        self.diff_right_editor.dirty = false;
        self.push_toast(translate("file_viewer.saved"), rel_path, false, cx);
        self.reload_repo(cx);
        cx.notify();
        true
    }

    pub(crate) fn exit_diff_right_edit(&mut self, cx: &mut Context<Self>) {
        self.diff_right_editor.release_editor();
        cx.notify();
    }

    pub(crate) fn action_save_merge_result(&mut self, cx: &mut Context<Self>) {
        let Some((rel_path, session)) = self.merge.active.as_ref() else {
            return;
        };
        let Some(merged) = session.render_merged_output() else {
            self.status_message = format!(
                "Cannot save: {} conflict(s) remaining",
                session.remaining_conflicts()
            );
            cx.notify();
            return;
        };
        let repo = self.active_repo_path();
        let rel_path = rel_path.clone();
        let full_path = repo.join(&rel_path);
        self.merge.active = None;
        self.merge.active_chunk_id = None;
        self.merge.syntax_cache = None;
        self.merge.release_editor();
        self.shell.workspace_mode = WorkspaceMode::Workbench;
        self.run_git_write_action(
            format!("git add -- {rel_path}"),
            format!("Saving resolved merge for {rel_path}..."),
            async move {
                std::fs::write(&full_path, merged.as_bytes())?;
                ops::stage_files(&repo, &[rel_path.as_str()]).await?;
                Ok(format!("Saved & staged resolved file {rel_path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_click_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        match ops::resolve_branch_action(&self.workbench.worktrees, &branch) {
            BranchClickAction::SwitchToWorktree(path) => {
                if let Some(idx) = self.workbench.worktrees.iter().position(|w| w.path == path)
                    && self.switch_worktree_index(idx, cx)
                {
                    self.status_message = format!("Switched to worktree holding '{branch}'");
                    cx.notify();
                }
            }
            BranchClickAction::Checkout => {
                let repo = self.active_repo_path();
                let cmd_label = format!("git checkout {branch}");
                self.run_git_write_action(
                    cmd_label,
                    format!("Checking out {branch}..."),
                    async move {
                        ops::checkout_branch(&repo, &branch).await?;
                        Ok(format!("Checked out branch '{branch}'"))
                    },
                    cx,
                );
            }
        }
    }

    pub(crate) fn action_stage_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.changes_tree.checked_paths.insert(path.clone());
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git add -- {path}"),
            format!("Staging {path}..."),
            async move {
                ops::stage_files(&repo, &[path.as_str()]).await?;
                Ok(format!("Staged {path}"))
            },
            cx,
        );
    }

    pub(crate) fn action_unstage_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.changes_tree.checked_paths.remove(&path);
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("git restore --staged -- {path}"),
            format!("Unstaging {path}..."),
            async move {
                ops::unstage_files(&repo, &[path.as_str()]).await?;
                Ok(format!("Unstaged {path}"))
            },
            cx,
        );
    }

    pub(crate) fn toggle_diff_collapse_unchanged(&mut self, cx: &mut Context<Self>) {
        self.diff_opts.collapse_unchanged = !self.diff_opts.collapse_unchanged;
        self.diff_data.options.context_lines = if self.diff_opts.collapse_unchanged {
            3
        } else {
            100_000
        };
        self.recompute_diff();
        cx.notify();
    }

    pub(crate) fn toggle_amend_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_composer.amend_commit = !self.commit_composer.amend_commit;
        if self.commit_composer.amend_commit
            && self.has_valid_repo
            && self
                .commit_composer
                .input
                .read(cx)
                .value()
                .trim()
                .is_empty()
        {
            let repo = self.active_repo_path();
            let req_gen = self.repo_generation;
            let bg_rt = Arc::clone(&self.bg_rt);
            let commit_input = self.commit_composer.input.clone();
            let win_handle = window.window_handle();
            cx.spawn(async move |this, cx| {
                let res = run_bg(
                    &bg_rt,
                    async move { ops::read_head_commit_message(&repo).await },
                )
                .await
                .and_then(|r| r);
                if let Ok(msg) = res
                    && !msg.trim().is_empty()
                {
                    let _ = this.update(cx, |view, cx| {
                        if view.repo_generation != req_gen || !view.commit_composer.amend_commit {
                            return;
                        }
                        if view
                            .commit_composer
                            .input
                            .read(cx)
                            .value()
                            .trim()
                            .is_empty()
                        {
                            let _ = cx.update_window(win_handle, |_, win, cx| {
                                commit_input.update(cx, |inp, cx| {
                                    inp.set_value(msg.clone(), win, cx);
                                });
                            });
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn open_interactive_rebase_modal(
        &mut self,
        base_oid: String,
        cx: &mut Context<Self>,
    ) {
        if !self.has_valid_repo {
            return;
        }
        self.close_transient_popovers();
        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let base_clone = base_oid.clone();
        cx.spawn(async move |this, cx| {
            let res = run_bg(&bg_rt, async move {
                ops::list_rebase_plan(&repo, &base_clone).await
            })
            .await
            .and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                match res {
                    Ok(entries) if !entries.is_empty() => {
                        view.modals.pending_rebase = Some(PendingInteractiveRebaseModal {
                            base_oid,
                            entries,
                            reword_inputs: HashMap::new(),
                        });
                        cx.notify();
                    }
                    Ok(_) => {
                        view.push_toast(
                            translate("rebase_modal.title"),
                            translate("rebase_modal.empty"),
                            true,
                            cx,
                        );
                    }
                    Err(err) => {
                        view.push_toast(translate("rebase_modal.title"), err.to_string(), true, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn ensure_rebase_reword_input(
        &mut self,
        oid: String,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(m) = self.modals.pending_rebase.as_mut() {
            let input = m
                .reword_inputs
                .entry(oid)
                .or_insert_with(|| {
                    cx.new(|cx| {
                        let mut st =
                            InputState::new(window, cx).placeholder("New commit message...");
                        st.set_value(initial, window, cx);
                        st
                    })
                })
                .clone();
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    pub(crate) fn action_run_interactive_rebase(&mut self, cx: &mut Context<Self>) {
        let Some(mut modal) = self.modals.pending_rebase.take() else {
            return;
        };
        for entry in &mut modal.entries {
            if entry.action == ops::RebaseAction::Reword
                && let Some(input) = modal.reword_inputs.get(&entry.oid)
            {
                let text = input.read(cx).value().to_string();
                if !text.trim().is_empty() {
                    entry.reword_message = Some(text);
                }
            }
        }
        let repo = self.active_repo_path();
        let short: String = modal.base_oid.chars().take(7).collect();
        let count = modal.entries.len();
        self.run_git_write_action(
            format!("git rebase -i {short}^ ({count} commit(s))"),
            format!("Running interactive rebase from {short}..."),
            async move {
                ops::run_interactive_rebase(&repo, &modal.base_oid, &modal.entries).await?;
                if ops::detect_repo_operation_state(&repo).await
                    == Some(ops::RepoOperationState::Rebase)
                {
                    Ok("Interactive rebase paused for editing — amend changes, then click Continue"
                        .to_string())
                } else {
                    Ok(format!("Interactive rebase completed ({count} commit(s))"))
                }
            },
            cx,
        );
    }

    fn collect_checked_commit_paths(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);
        let mut all_selected = Vec::new();
        let mut tracked_selected = Vec::new();
        let mut untracked_selected = Vec::new();
        for entry in entries {
            if !self.changes_tree.checked_paths.contains(&entry.path) {
                continue;
            }
            let is_conflicted = entry.staged == Some(ChangeKind::Conflicted)
                || entry.unstaged == Some(ChangeKind::Conflicted);
            let is_ignored = entry.staged.is_none() && entry.unstaged == Some(ChangeKind::Ignored);
            if is_conflicted || is_ignored {
                continue;
            }
            all_selected.push(entry.path.clone());
            if entry.staged.is_none() && entry.unstaged == Some(ChangeKind::Untracked) {
                untracked_selected.push(entry.path.clone());
            } else {
                tracked_selected.push(entry.path.clone());
            }
        }
        (all_selected, tracked_selected, untracked_selected)
    }

    /// Run configured pre-commit checks (72-char subject length and checked-paths TODO/FIXME scan),
    /// surfacing a confirmation dialog on warnings before executing `action_commit`.
    pub(crate) fn action_commit_with_checks(
        &mut self,
        open_push_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_valid_repo {
            self.status_message = translate("project.no_repo");
            cx.notify();
            return;
        }
        let (selected_paths, tracked_selected, untracked_selected) =
            self.collect_checked_commit_paths();
        if !self.commit_composer.amend_commit && selected_paths.is_empty() {
            self.status_message = translate("changes.select_files_to_commit");
            self.show_toast(
                graft_ui_shell::components::IntBannerKind::Warning,
                translate("changes.tab_commit"),
                Some(translate("changes.select_files_to_commit")),
                cx,
            );
            cx.notify();
            return;
        }
        let msg = self.commit_composer.input.read(cx).value().to_string();
        if !self.commit_composer.amend_commit && msg.trim().is_empty() {
            self.status_message = "Enter a commit message before committing".to_string();
            cx.notify();
            return;
        }

        let mut sync_warnings = Vec::new();
        if self.settings.commit_check_line_length
            && let Some(len) = check_subject_line_length(&msg)
        {
            sync_warnings.push(
                translate("changes.check_line_length_warning").replace("{len}", &len.to_string()),
            );
        }

        if !self.settings.commit_check_todo || selected_paths.is_empty() {
            if !sync_warnings.is_empty() {
                self.modals.pending_confirm = Some(PendingConfirm::CommitCheckWarnings {
                    open_push_after,
                    warnings: sync_warnings,
                });
                cx.notify();
                return;
            }
            self.action_commit(open_push_after, window, cx);
            return;
        }

        let repo = self.active_repo_path();
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let todo_matches = run_bg(&bg_rt, async move {
                ops::scan_paths_todos(&repo, &tracked_selected, &untracked_selected)
                    .await
                    .unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                let mut warnings = sync_warnings;
                if !todo_matches.is_empty() {
                    let preview: Vec<String> = todo_matches
                        .iter()
                        .take(3)
                        .map(|m| format!("• {}:{}: {}", m.path, m.line, m.snippet))
                        .collect();
                    let header = translate("changes.check_todo_warning")
                        .replace("{count}", &todo_matches.len().to_string());
                    warnings.push(format!("{header}\n{}", preview.join("\n")));
                }
                if !warnings.is_empty() {
                    view.modals.pending_confirm = Some(PendingConfirm::CommitCheckWarnings {
                        open_push_after,
                        warnings,
                    });
                    cx.notify();
                } else {
                    view.action_commit_core(open_push_after, None, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn action_commit(
        &mut self,
        open_push_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.action_commit_core(open_push_after, Some(window), cx);
    }

    fn action_commit_core(
        &mut self,
        open_push_after: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if !self.has_valid_repo {
            self.status_message = translate("project.no_repo");
            cx.notify();
            return;
        }
        let repo = self.active_repo_path();
        let amend = self.commit_composer.amend_commit;
        let signoff = self.commit_composer.signoff;
        let no_verify = self.commit_composer.no_verify;
        let gpg_sign = self.settings.commit_gpg_sign;
        let (selected_paths, _, untracked_selected) = self.collect_checked_commit_paths();
        if !amend && selected_paths.is_empty() {
            self.status_message = translate("changes.select_files_to_commit");
            cx.notify();
            return;
        }
        crate::logging::record_breadcrumb(format!(
            "action_commit amend={amend} files={} push={open_push_after}",
            selected_paths.len()
        ));
        let author = {
            let raw = self
                .commit_composer
                .author_input
                .read(cx)
                .value()
                .to_string();
            let trimmed = raw.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        };
        let msg = self.commit_composer.input.read(cx).value().to_string();
        if !amend && msg.trim().is_empty() {
            self.status_message = "Enter a commit message before committing".to_string();
            cx.notify();
            return;
        }
        let commit_input = self.commit_composer.input.clone();
        if let Some(win) = window {
            commit_input.update(cx, |input, cx| {
                input.set_value("", win, cx);
            });
        } else {
            self.commit_composer.pending_input_clear = true;
        }

        let mut flags = Vec::new();
        if amend {
            flags.push("--amend");
        }
        if signoff {
            flags.push("-s");
        }
        if gpg_sign {
            flags.push("-S");
        }
        if no_verify {
            flags.push("--no-verify");
        }
        if author.is_some() {
            flags.push("--author");
        }
        let flag_str = if flags.is_empty() {
            String::new()
        } else {
            format!(" {}", flags.join(" "))
        };
        let cmd_label = if selected_paths.is_empty() {
            format!("git commit{flag_str}")
        } else {
            format!("git commit{flag_str} -- ({} files)", selected_paths.len())
        };
        let progress = if amend {
            "Amending last commit...".to_string()
        } else {
            "Creating commit...".to_string()
        };

        self.commit_composer.hook_output = None;
        self.commit_composer.hook_failed = false;
        self.status_message = progress;
        cx.notify();

        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let saved_msg = msg.clone();
        let committed_paths = selected_paths.clone();
        cx.spawn(async move |this, cx| {
            let outcome = run_bg(&bg_rt, async move {
                let msg_opt = (!msg.trim().is_empty()).then_some(msg.as_str());
                let res = ops::commit_selected_paths_detailed(
                    &repo,
                    msg_opt,
                    &selected_paths,
                    &untracked_selected,
                    ops::CommitOptions {
                        amend,
                        signoff,
                        no_verify,
                        gpg_sign,
                        author,
                    },
                )
                .await?;
                Ok::<_, anyhow::Error>(res)
            })
            .await
            .unwrap_or_else(|e| Err(anyhow::anyhow!(e)));

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match outcome {
                    Ok(commit_res) => {
                        if !commit_res.success {
                            let detail = if commit_res.combined.is_empty() {
                                "git commit failed".to_string()
                            } else {
                                commit_res.combined.clone()
                            };
                            view.commit_composer.hook_output = Some(detail.clone());
                            view.commit_composer.hook_failed = true;
                            view.commit_composer.hook_output_expanded = true;
                            if !saved_msg.trim().is_empty()
                                && view
                                    .commit_composer
                                    .input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .is_empty()
                            {
                                view.commit_composer.pending_input_restore = Some(saved_msg);
                            }
                            view.record_console_log(cmd_label, detail.clone(), false);
                            view.status_message = format!("Error: {detail}");
                            view.show_toast(
                                graft_ui_shell::components::IntBannerKind::Error,
                                translate("toast.git_error"),
                                Some(detail),
                                cx,
                            );
                            cx.notify();
                            return;
                        }

                        // Clear committed paths and one-shot custom author after a successful commit.
                        for p in &committed_paths {
                            view.changes_tree.checked_paths.remove(p);
                        }
                        view.commit_composer.amend_commit = false;
                        view.commit_composer.pending_author_clear = true;

                        // Surface hook output drawer if hooks printed stderr or multi-line logs.
                        let has_stderr = !commit_res.stderr.trim().is_empty();
                        if has_stderr || commit_res.combined.lines().count() > 2 {
                            view.commit_composer.hook_output = Some(commit_res.combined.clone());
                            view.commit_composer.hook_failed = false;
                            view.commit_composer.hook_output_expanded = has_stderr;
                        }

                        let summary = commit_res
                            .stdout
                            .lines()
                            .next()
                            .unwrap_or("Commit created")
                            .trim();
                        let ok_msg = format!("Committed: {summary}");
                        view.record_console_log(cmd_label, ok_msg.clone(), true);
                        view.status_message = ok_msg.clone();
                        view.show_toast(
                            graft_ui_shell::components::IntBannerKind::Success,
                            translate("toast.git_success"),
                            Some(ok_msg),
                            cx,
                        );
                        view.reload_repo(cx);
                        if open_push_after {
                            view.open_push_modal(cx);
                        }
                    }
                    Err(err) => {
                        let err_text = format!("{err}");
                        if !saved_msg.trim().is_empty()
                            && view
                                .commit_composer
                                .input
                                .read(cx)
                                .value()
                                .trim()
                                .is_empty()
                        {
                            view.commit_composer.pending_input_restore = Some(saved_msg);
                        }
                        view.record_console_log(cmd_label, err_text.clone(), false);
                        view.status_message = format!("Error: {err_text}");
                        view.show_toast(
                            graft_ui_shell::components::IntBannerKind::Error,
                            translate("toast.git_error"),
                            Some(err_text),
                            cx,
                        );
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn execute_palette_command(
        &mut self,
        cmd: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette.open = false;
        match cmd {
            CommandId::OpenRepository => self.prompt_open_repository(cx),
            CommandId::Fetch => self.action_fetch(cx),
            CommandId::ManageRemotes => self.open_remotes_modal(window, cx),
            CommandId::Pull => self.action_pull(cx),
            CommandId::Push => self.open_push_modal(cx),
            CommandId::Commit => {
                self.shell.active_left_panel = Some(ToolPanel::Commit);
                self.shell
                    .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
                self.commit_composer
                    .input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
                cx.notify();
            }
            CommandId::AmendCommit => {
                self.commit_composer.amend_commit = !self.commit_composer.amend_commit;
                self.shell.active_left_panel = Some(ToolPanel::Commit);
                self.shell
                    .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
                cx.notify();
            }
            CommandId::BranchesPopup => self.toggle_branch_picker(window, cx),
            CommandId::WorktreeSwitcher => {
                self.shell.active_left_panel = Some(ToolPanel::Worktrees);
                self.shell
                    .set_active_pane(ActivePane::LeftDock(ToolPanel::Worktrees));
                cx.notify();
            }
            CommandId::ToggleAgentsPanel => {
                self.shell.toggle_left_panel(ToolPanel::Agents);
                cx.notify();
            }
            CommandId::ToggleGitLogPlacement => self.toggle_git_log_placement(cx),
            CommandId::ToggleDiff => {
                self.shell.toggle_right_panel(RightPanel::Diff);
                cx.notify();
            }
            CommandId::ToggleConsole => {
                self.shell.toggle_bottom_panel(BottomPanel::Console);
                cx.notify();
            }
            CommandId::ToggleReflog => {
                self.shell.toggle_bottom_panel(BottomPanel::Reflog);
                if self.repo_data.reflog_entries.is_empty() {
                    self.reload_reflog(cx);
                }
                cx.notify();
            }
            CommandId::ZoomIn => self.adjust_ui_zoom(1, window, cx),
            CommandId::ZoomOut => self.adjust_ui_zoom(-1, window, cx),
            CommandId::ResetZoom => self.reset_ui_zoom(window, cx),
            CommandId::OpenSettings => self.toggle_settings(cx),
            CommandId::OpenDiagnostics => self.open_diagnostics(cx),
            CommandId::SearchEverywhere => self.toggle_palette(window, cx),
            CommandId::NextDiffChange => self.navigate_diff_hunk(1, cx),
            CommandId::PrevDiffChange => self.navigate_diff_hunk(-1, cx),
        }
    }

    pub(crate) fn navigate_diff_hunk(&mut self, delta: isize, cx: &mut Context<Self>) {
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let total = self.compute_diff_change_offsets(&p).len();
        if total == 0 {
            return;
        }
        let next_idx = if delta >= 0 {
            (self.diff_data.active_hunk_idx + delta as usize) % total
        } else {
            let step = delta.unsigned_abs() % total;
            (self.diff_data.active_hunk_idx + total - step) % total
        };
        self.diff_data.active_hunk_idx = next_idx;
        self.scroll_to_diff_hunk(next_idx, &p);
        cx.notify();
    }

    pub(crate) fn handle_modifiers_changed(
        &mut self,
        ev: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bare_shift = ev.modifiers.shift
            && !ev.modifiers.control
            && !ev.modifiers.platform
            && !ev.modifiers.alt;
        if bare_shift && !self.last_shift_down && self.double_shift.record_shift(Instant::now()) {
            self.toggle_palette(window, cx);
        }
        self.last_shift_down = bare_shift;
    }

    pub(crate) fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        // When `+` terminal/agent launcher popup is open, handle Escape, Up/Down/Enter, and `1..9` digits.
        if self.terminal_launcher.open {
            if key == "escape" {
                self.terminal_launcher.open = false;
                cx.notify();
                return;
            }
            let count = self.terminal_launcher_items().len();
            match key {
                "down" => {
                    self.terminal_launcher.selected_idx =
                        graft_ui_shell::components::popover_step_index(
                            self.terminal_launcher.selected_idx,
                            1,
                            count,
                        );
                    cx.notify();
                    return;
                }
                "up" => {
                    self.terminal_launcher.selected_idx =
                        graft_ui_shell::components::popover_step_index(
                            self.terminal_launcher.selected_idx,
                            -1,
                            count,
                        );
                    cx.notify();
                    return;
                }
                "enter" => {
                    self.activate_selected_terminal_launcher_item(window, cx);
                    return;
                }
                _ => {}
            }
            if !primary && !mods.alt && key.len() == 1 {
                let b = key.as_bytes()[0];
                if (b'1'..=b'9').contains(&b) {
                    let digit = b - b'0';
                    if let Some(found) = self
                        .agents
                        .detected_presets
                        .iter()
                        .find(|item| item.available && item.shortcut_digit == Some(digit))
                        .map(|item| item.preset)
                    {
                        self.launch_terminal_tab(found, window, cx);
                        return;
                    }
                }
            }
        }

        // Global Ctrl+Shift+T (Windows) / Cmd+Shift+T (macOS) opens a new interactive Terminal tab.
        if primary && mods.shift && !mods.alt && key.eq_ignore_ascii_case("t") {
            self.launch_terminal_tab(AgentPreset::Terminal, window, cx);
            return;
        }

        // Contextual Ctrl/Cmd+C (primary value) & Ctrl/Cmd+Shift+C (extended value) across panes.
        // Never intercept when a text input, code editor, or terminal pane has focus.
        if primary
            && !mods.alt
            && key.eq_ignore_ascii_case("c")
            && !self.any_text_input_focused(window, cx)
        {
            if !mods.shift
                && let Some(selected_text) = self.extract_selected_diff_text()
            {
                self.copy_to_clipboard_silent(selected_text, cx);
                return;
            }
            if self.copy_contextual_selection(mods.shift, cx) {
                return;
            }
        }

        // Topmost-only Escape dismissal hierarchy
        if key == "escape" {
            self.double_shift.reset();
            if self.diagnostics.open {
                self.close_diagnostics(cx);
                return;
            }
            if self.blame_hover.popover.take().is_some() {
                cx.notify();
                return;
            }
            if self.center_tabs.tab_overflow_open {
                self.center_tabs.tab_overflow_open = false;
                cx.notify();
                return;
            }
            if self.modals.pending_confirm_exit.is_some() {
                self.modals.pending_confirm_exit = None;
                cx.notify();
                return;
            }
            if self.modals.pending_confirm.is_some() {
                self.modals.pending_confirm = None;
                cx.notify();
                return;
            }
            if self.modals.pending_open_project.is_some() {
                self.modals.pending_open_project = None;
                cx.notify();
                return;
            }
            if self.modals.pending_prompt.is_some() {
                self.modals.pending_prompt = None;
                cx.notify();
                return;
            }
            if self.modals.pending_reset.is_some() {
                self.modals.pending_reset = None;
                cx.notify();
                return;
            }
            if self.modals.pending_push.is_some() {
                self.close_push_window(None, cx);
                return;
            }

            if self.modals.branch_filter_modal.take().is_some() {
                cx.notify();
                return;
            }
            if self.modals.commit_compare.take().is_some() {
                cx.notify();
                return;
            }
            if self.modals.pending_rebase.is_some() {
                self.modals.pending_rebase = None;
                cx.notify();
                return;
            }
            if self.modals.pending_remotes.is_some() {
                self.modals.pending_remotes = None;
                cx.notify();
                return;
            }
            if let Some(rb) = self.modals.revision_browser.take() {
                let scope = crate::views::markdown::images::ImageSourceScope::Commit(rb.oid);
                self.prune_markdown_images_outside(&[scope], &HashSet::new(), cx);
                cx.notify();
                return;
            }
            if self.modals.patch_preview.is_some() {
                self.modals.patch_preview = None;
                cx.notify();
                return;
            }
            if self.close_transient_popovers() {
                cx.notify();
                return;
            }
            if self.settings_overlay.open {
                self.cancel_settings_draft(Some(window), cx);
                return;
            }
            if self.project_picker.open {
                self.project_picker.open = false;
                cx.notify();
                return;
            }
            if self.branch_picker.open {
                self.branch_picker.open = false;
                cx.notify();
                return;
            }
            if self.palette.open {
                self.palette.open = false;
                cx.notify();
                return;
            }
            if self.file_find.goto_open {
                self.file_find.goto_open = false;
                cx.notify();
                return;
            }
            if self.file_find.open {
                self.file_find.open = false;
                self.file_find.replace_open = false;
                cx.notify();
                return;
            }
            if self.shell.speed_search.active {
                self.shell.speed_search.clear();
                cx.notify();
                return;
            }
            if self.active_toast.is_some() {
                self.active_toast = None;
                cx.notify();
                return;
            }
            return;
        }

        // Enter confirms the Confirm Exit dialog with its primary action ("Exit").
        if key == "enter" && self.modals.pending_confirm_exit.is_some() {
            self.action_confirm_exit(window, cx);
            return;
        }

        // Enter confirms the Open Project dialog with its primary action ("This Window").
        if key == "enter" && self.modals.pending_open_project.is_some() {
            self.action_confirm_open_project(false, cx);
            return;
        }

        // Bare Shift presses are tracked solely by `handle_modifiers_changed` to avoid double-counting.
        if key == "shift" && !mods.control && !mods.platform && !mods.alt {
            return;
        }
        self.double_shift.reset();

        // Unified 3-Way Merge Undo/Redo (`Ctrl+Z` / `Ctrl+Shift+Z` or `Cmd+Z` / `Cmd+Shift+Z`)
        if self.shell.workspace_mode == WorkspaceMode::ThreeWayMerge && primary && key == "z" {
            let changed = if let Some((_, sess)) = self.merge.active.as_mut() {
                if mods.shift { sess.redo() } else { sess.undo() }
            } else {
                false
            };
            if changed {
                self.sync_merge_editor_from_session(window, cx);
                cx.notify();
            }
            return;
        }

        // 3-Way Merge conflict navigation & quick resolution shortcuts:
        // `Alt+Down`/`F7` (Next), `Alt+Up`/`Shift+F7` (Prev),
        // `Alt+Left` (Accept Left), `Alt+Right` (Accept Right), `Alt+B` (Accept Both).
        if self.shell.workspace_mode == WorkspaceMode::ThreeWayMerge {
            if (mods.alt && key == "down") || (!mods.shift && !mods.alt && !primary && key == "f7")
            {
                self.merge_step_conflict(true, cx);
                return;
            }
            if (mods.alt && key == "up") || (mods.shift && !mods.alt && !primary && key == "f7") {
                self.merge_step_conflict(false, cx);
                return;
            }
            if mods.alt && !primary && key == "left" {
                self.merge_resolve_active_conflict(
                    graft_diff_engine::merge::Resolution::AcceptLeft,
                    window,
                    cx,
                );
                return;
            }
            if mods.alt && !primary && key == "right" {
                self.merge_resolve_active_conflict(
                    graft_diff_engine::merge::Resolution::AcceptRight,
                    window,
                    cx,
                );
                return;
            }
            if mods.alt && !primary && key == "b" {
                self.merge_resolve_active_conflict(
                    graft_diff_engine::merge::Resolution::AcceptBothLeftFirst,
                    window,
                    cx,
                );
                return;
            }
        }

        // Project switcher keyboard navigation (`Up`/`Down`/`Enter`)
        if self.project_picker.open {
            let count = self.project_picker_items().len();
            match key {
                "down" => {
                    self.project_picker.selected_idx =
                        graft_ui_shell::components::popover_step_index(
                            self.project_picker.selected_idx,
                            1,
                            count,
                        );
                    cx.notify();
                    return;
                }
                "up" => {
                    self.project_picker.selected_idx =
                        graft_ui_shell::components::popover_step_index(
                            self.project_picker.selected_idx,
                            -1,
                            count,
                        );
                    cx.notify();
                    return;
                }
                "enter" => {
                    self.activate_selected_project_picker_item(window, cx);
                    return;
                }
                _ => {}
            }
        }

        // Branch & worktree switcher keyboard navigation (`Up`/`Down`/`Enter`)
        if self.branch_picker.open {
            let count = self.branch_picker_items().len();
            match key {
                "down" => {
                    self.branch_picker.selected_idx =
                        graft_ui_shell::components::popover_step_index(
                            self.branch_picker.selected_idx,
                            1,
                            count,
                        );
                    cx.notify();
                    return;
                }
                "up" => {
                    self.branch_picker.selected_idx =
                        graft_ui_shell::components::popover_step_index(
                            self.branch_picker.selected_idx,
                            -1,
                            count,
                        );
                    cx.notify();
                    return;
                }
                "enter" => {
                    self.activate_selected_branch_picker_item(window, cx);
                    return;
                }
                _ => {}
            }
        }

        // Search Everywhere keyboard navigation (`Tab`/`Shift+Tab` scope cycle, `Up`/`Down`, `Enter`)
        if self.palette.open {
            if key == "tab" {
                self.palette.scope = if mods.shift {
                    self.palette.scope.prev()
                } else {
                    self.palette.scope.next()
                };
                self.palette.selected_idx = 0;
                cx.notify();
                return;
            }
            let count = self.build_palette_entries().len();
            match key {
                "down" => {
                    self.palette.selected_idx =
                        clamp_palette_index(self.palette.selected_idx.saturating_add(1), count);
                    cx.notify();
                    return;
                }
                "up" => {
                    self.palette.selected_idx =
                        clamp_palette_index(self.palette.selected_idx.saturating_sub(1), count);
                    cx.notify();
                    return;
                }
                "enter" => {
                    self.activate_selected_palette_item(window, cx);
                    return;
                }
                _ => {}
            }
        }

        // Global IDE Zoom (`Ctrl+=`/`Ctrl+-`/`Ctrl+0` or `Cmd+=`/`Cmd+-`/`Cmd+0`, plus IDEA `Alt+Shift+=`/`-`/`0`)
        if (primary && !mods.alt) || (mods.alt && mods.shift && !primary) {
            match key {
                "=" | "+" => {
                    self.adjust_ui_zoom(1, window, cx);
                    return;
                }
                "-" | "_" => {
                    self.adjust_ui_zoom(-1, window, cx);
                    return;
                }
                "0" => {
                    self.reset_ui_zoom(window, cx);
                    return;
                }
                _ => {}
            }
        }

        // Spec Section 4.4 IntelliJ keymap
        if primary && !mods.shift && !mods.alt && key == "o" {
            self.prompt_open_repository(cx);
            return;
        }
        if key == "f5" || (primary && key == "r") {
            self.reload_repo(cx);
            return;
        }
        if primary && mods.shift && key == "a" {
            self.toggle_palette(window, cx);
            return;
        }
        if primary && mods.shift && key == "b" {
            self.toggle_branch_picker(window, cx);
            return;
        }
        if primary && !mods.shift && !mods.alt && key == "k" {
            self.execute_palette_command(CommandId::Commit, window, cx);
            return;
        }
        if primary && mods.shift && key == "k" {
            self.open_push_modal(cx);
            return;
        }
        if primary && !mods.shift && !mods.alt && key == "t" {
            self.action_pull(cx);
            return;
        }
        if primary && mods.shift && key == "t" {
            self.action_fetch(cx);
            return;
        }
        if primary && !mods.shift && !mods.alt && key == "d" {
            self.shell.toggle_right_panel(RightPanel::Diff);
            cx.notify();
            return;
        }
        if primary && !mods.shift && !mods.alt && key == "s" {
            if let CenterTab::File(ref active_path) = self.center_tabs.active {
                let active_path = active_path.clone();
                if self.file_editor.path.as_deref() == Some(active_path.as_str()) {
                    self.save_active_file_editor(cx);
                    return;
                }
                if self.center_tabs.files.iter().any(|t| {
                    t.rel_path == active_path
                        && matches!(
                            &t.content,
                            crate::views::project_files::FileViewerContent::Large(h)
                                if h.is_dirty()
                        )
                }) {
                    self.save_large_file(&active_path, false, cx);
                    return;
                }
            }
            if let DiffSource::WorkingFile { ref path, .. } = self.diff_data.source
                && self.diff_right_editor.path.as_deref() == Some(path.as_str())
            {
                self.save_diff_right_edit(cx);
                return;
            }
        }
        if primary
            && !mods.shift
            && !mods.alt
            && matches!(key, "f" | "h" | "g")
            && matches!(self.center_tabs.active, CenterTab::File(_))
        {
            match key {
                "f" => self.open_file_viewer_find(false, window, cx),
                "h" => self.open_file_viewer_find(true, window, cx),
                "g" => self.open_file_viewer_goto(window, cx),
                _ => {}
            }
            return;
        }
        if (cfg!(target_os = "macos") && mods.platform && key == ",")
            || (!cfg!(target_os = "macos") && mods.control && mods.alt && key == "s")
        {
            self.toggle_settings(cx);
            return;
        }
        if (cfg!(target_os = "macos") && mods.platform && key == "9")
            || (!cfg!(target_os = "macos") && mods.alt && key == "9")
        {
            self.toggle_git_log_placement(cx);
            return;
        }

        // Speed Search on focused lists/trees (strictly bypassed whenever any text input is focused)
        let input_focused = self.any_text_input_focused(window, cx)
            || !self.has_valid_repo
            || self.palette.open
            || self.project_picker.open
            || self.branch_picker.open
            || self.settings_overlay.open
            || self.modals.pending_confirm.is_some()
            || self.modals.pending_prompt.is_some()
            || self.modals.pending_reset.is_some()
            || self.modals.pending_rebase.is_some()
            || self.modals.pending_remotes.is_some()
            || self.modals.revision_browser.is_some()
            || self.modals.patch_preview.is_some()
            || self.commit_composer.options_open;

        if !input_focused
            && primary
            && mods.alt
            && !mods.shift
            && key == "p"
            && self.shell.active_pane == ActivePane::LeftDock(ToolPanel::Commit)
        {
            self.toggle_changes_tree_view(cx);
            return;
        }

        if !input_focused
            && !primary
            && !mods.alt
            && self.shell.active_pane == ActivePane::LeftDock(ToolPanel::Project)
            && matches!(key, "up" | "down" | "left" | "right" | "enter")
            && self.handle_project_tree_key(key, cx)
        {
            return;
        }

        if !input_focused && !primary && !mods.alt {
            if key == "backspace" && self.shell.speed_search.pop_char() {
                cx.notify();
                return;
            }
            if let Some(kc) = ev.keystroke.key_char.as_deref() {
                let mut chars = kc.chars();
                if let (Some(ch), None) = (chars.next(), chars.next())
                    && self.shell.speed_search.handle_printable_char(
                        ch,
                        self.shell.active_pane,
                        false,
                    )
                {
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn agent_state_label(state: AgentState) -> String {
        match state {
            AgentState::Blocked => translate("agent.state.blocked"),
            AgentState::Done => translate("agent.state.done"),
            AgentState::Working => translate("agent.state.working"),
            AgentState::Idle => translate("agent.state.idle"),
            AgentState::Unknown => translate("agent.state.unknown"),
        }
    }

    pub(crate) fn agent_state_color(state: AgentState, p: &IntUiPalette) -> u32 {
        let t = p.tokens;
        match state {
            AgentState::Blocked => t.agent_blocked,
            AgentState::Done => t.agent_done,
            AgentState::Working => t.agent_working,
            AgentState::Idle => t.agent_idle,
            AgentState::Unknown => t.agent_unknown,
        }
    }

    /// Clean JetBrains Islands splitter renderer: completely invisible when idle (pure frame gap
    /// between floating rounded Islands) and highlights in `#3574F0` on hover or drag.
    fn island_handle_renderer(accent: u32) -> ResizeHandleRenderer {
        std::rc::Rc::new(move |ctx: &ResizeHandleContext, _window, _cx| {
            let state = ctx.state();
            if state == ResizeHandleState::Idle {
                return Some(div().into_any_element());
            }
            let bar = match ctx.axis() {
                Axis::Horizontal => div().w(px(2.0)).h_full().rounded_full().bg(rgb(accent)),
                Axis::Vertical => div().h(px(2.0)).w_full().rounded_full().bg(rgb(accent)),
            };
            Some(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(bar)
                    .into_any_element(),
            )
        })
    }

    /// Wrap any docked panel inside an authentic JetBrains Islands floating rounded card
    /// (`10px` radius, borderless contrast against `island_frame_bg` per official Islands spec,
    /// `3px` outer gutter pad -> `6px` frame breathing gap, subtle inactive window dim).
    fn wrap_island(
        child: AnyElement,
        _focused: bool,
        window_active: bool,
        p: &IntUiPalette,
    ) -> AnyElement {
        let t = p.tokens;
        div()
            .size_full()
            .p(p.s(graft_ui_shell::ISLAND_GAP_SIDE_PX))
            .bg(rgb(t.island_frame_bg))
            .child(
                div()
                    .size_full()
                    .rounded(p.s(graft_ui_shell::ISLAND_RADIUS_PX as f32))
                    .bg(rgb(t.island_bg))
                    .when(!window_active, |el| el.opacity(0.92))
                    .overflow_hidden()
                    .child(child),
            )
            .into_any_element()
    }

    fn render_left_dock_panel(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(panel) = self.shell.active_left_panel else {
            return div().into_any_element();
        };
        let focused = self.shell.active_pane == ActivePane::LeftDock(panel);
        let inner = match panel {
            ToolPanel::Project => self.render_project_panel(p, cx),
            ToolPanel::Commit => self.render_changes_panel(p, window, cx),
            ToolPanel::Worktrees => self.render_worktrees_panel(p, window, cx),
            ToolPanel::Agents => self.render_agents_panel(p, cx),
            ToolPanel::Branches => self.render_branches_panel(p, window, cx),
            _ => div().into_any_element(),
        };
        Self::wrap_island(inner, focused, window.is_window_active(), p)
    }

    fn render_right_dock_panel(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(panel) = self.shell.active_right_panel else {
            return div().into_any_element();
        };
        let focused = self.shell.active_pane == ActivePane::RightDock(panel);
        let center_showing_diff = self.shell.git_log_placement == GitLogPlacement::MainCenter
            && matches!(self.center_tabs.active, CenterTab::Diff(_));
        let inner = match panel {
            RightPanel::Diff
                if center_showing_diff || !self.commit_details_ui.show_diff_preview =>
            {
                self.render_commit_details_only_pane(p, window, cx)
            }
            RightPanel::Diff => self.diff_viewer_pane.clone().into_any_element(),
            RightPanel::AgentLogs => self.render_agent_log_pane(p, window, cx),
        };
        Self::wrap_island(inner, focused, window.is_window_active(), p)
    }

    /// Official JetBrains Islands Bottom Git Tool Window:
    /// Header with `Git` title + Islands pill tabs (`Log: <branch>`, `Git Console`, `Reflog`) + body.
    fn render_bottom_dock_panel(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(panel) = self.shell.active_bottom_panel else {
            return div().into_any_element();
        };
        let focused = self.shell.active_pane == ActivePane::BottomDock(panel);
        let branch = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "HEAD".to_string());
        let log_tab_label = format!("{}: {branch}", translate("panel.git_log"));

        let mut tabs = Vec::with_capacity(3);
        if self.shell.git_log_placement == GitLogPlacement::BottomDock {
            tabs.push((BottomPanel::GitLog, "bot-tab-log", log_tab_label));
        }
        tabs.push((
            BottomPanel::Console,
            "bot-tab-console",
            translate("panel.console"),
        ));
        tabs.push((
            BottomPanel::Reflog,
            "bot-tab-reflog",
            translate("panel.reflog"),
        ));

        let tab_header = IntPanelHeader::new("Git", p)
            .leading_label("Git")
            .active(focused)
            .window_active(window.is_window_active())
            .tabs(tabs.into_iter().map(|(bp, id, label)| {
                IntPanelTab::new(id, label, bp == panel).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.shell.active_bottom_panel = Some(bp);
                        this.shell.set_active_pane(ActivePane::BottomDock(bp));
                        if bp == BottomPanel::Reflog && this.repo_data.reflog_entries.is_empty() {
                            this.reload_reflog(cx);
                        }
                        cx.notify();
                    },
                ))
            }))
            .on_collapse(
                "Hide",
                cx.listener(|this, _, _, cx| {
                    this.shell.active_bottom_panel = None;
                    cx.notify();
                }),
            );

        let body = match panel {
            BottomPanel::GitLog => self.commit_log_view.clone().into_any_element(),
            BottomPanel::Console => self.render_git_console(p, cx),
            BottomPanel::Reflog => self.render_reflog_panel(p, cx),
        };

        let container = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(tab_header)
            .child(div().flex_1().min_h_0().w_full().child(body))
            .into_any_element();

        Self::wrap_island(container, focused, window.is_window_active(), p)
    }

    fn render_center_tab_bar(
        &self,
        p: &IntUiPalette,
        window_active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let active_tab_bg = if window_active {
            t.island_tab_active_bg
        } else {
            t.island_tab_inactive_bg
        };
        let active_tab_border = if window_active {
            t.island_tab_active_border
        } else {
            t.island_tab_inactive_border
        };
        let git_log_active = self.center_tabs.active == CenterTab::GitLog;
        let git_log_ctx_target = matches!(
            self.context_menu.as_ref().map(|m| &m.target),
            Some(ContextMenuTarget::EditorTab {
                tab: CenterTab::GitLog,
            })
        );

        // Count duplicate file titles so we only append a short qualifier when needed.
        let mut title_counts: HashMap<&str, usize> = HashMap::new();
        for tab in &self.center_tabs.diffs {
            *title_counts.entry(tab.title.as_str()).or_insert(0) += 1;
        }

        let pinned_git_log_tab = div()
            .id("center-tab-git-log")
            .relative()
            .h(p.s(26.0))
            .px(p.s(10.0))
            .rounded(p.s(6.0))
            .border_1()
            .flex()
            .items_center()
            .gap(p.s(7.0))
            .flex_shrink_0()
            .cursor_pointer()
            .when(git_log_active, |el| {
                el.bg(rgb(active_tab_bg))
                    .border_color(rgb(active_tab_border))
            })
            .when(!git_log_active && git_log_ctx_target, |el| {
                el.bg(rgb(t.selected_active))
                    .border_color(transparent_black())
            })
            .when(!git_log_active && !git_log_ctx_target, |el| {
                el.border_color(transparent_black())
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        this.toggle_side_panels_for_editor_focus(cx);
                    }
                }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.center_tabs.active = CenterTab::GitLog;
                this.diff_data.compare_labels = None;
                this.clear_diff_hunk_status();
                this.shell
                    .set_active_pane(commit_log_pane_id_for(this.shell.git_log_placement));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_context_menu(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        ContextMenuTarget::EditorTab {
                            tab: CenterTab::GitLog,
                        },
                        cx,
                    );
                }),
            )
            .child(p.icon(
                "icons/ui/stripe/git_log_20x20.svg",
                graft_ui_shell::components::IconSize::Sm,
                if git_log_active {
                    t.accent
                } else {
                    t.text_muted
                },
            ))
            .child(
                div()
                    .text_size(p.font(13.0))
                    .font_weight(if git_log_active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(if git_log_active {
                        t.text_bright
                    } else {
                        t.text_secondary
                    }))
                    .whitespace_nowrap()
                    .child(translate("panel.git_log")),
            );

        let diff_tabs = self.center_tabs.diffs.iter().enumerate().map(|(idx, tab)| {
            let is_active = self.center_tabs.active == CenterTab::Diff(tab.key.clone());
            let is_ctx_target = matches!(
                self.context_menu.as_ref().map(|m| &m.target),
                Some(ContextMenuTarget::EditorTab {
                    tab: CenterTab::Diff(k),
                }) if *k == tab.key
            );
            let key_activate = tab.key.clone();
            let key_close_btn = tab.key.clone();
            let key_middle = tab.key.clone();
            let key_ctx = tab.key.clone();
            let needs_qualifier = title_counts.get(tab.title.as_str()).copied().unwrap_or(0) > 1;
            let qualifier = if needs_qualifier {
                match &tab.key {
                    DiffTabKey::CommitFile {
                        oid, parent_oid, ..
                    } => {
                        let oid_short: String = oid.chars().take(7).collect();
                        if let Some(p_oid) = parent_oid {
                            let p_short: String = p_oid.chars().take(7).collect();
                            Some(format!("@{p_short}..{oid_short} "))
                        } else {
                            Some(format!("@{oid_short} "))
                        }
                    }
                    DiffTabKey::WorkingFile { path } => {
                        crate::views::changes::split_file_dir_name(path)
                            .1
                            .map(|d| format!("({d})"))
                    }
                }
            } else {
                None
            };

            let drag_payload = DragCenterTab {
                kind: CenterTabKind::Diff,
                from_idx: idx,
                label: tab.title.clone(),
                palette: p.clone(),
            };
            div()
                .id(SharedString::from(format!("center-tab-diff-{idx}")))
                .relative()
                .h(p.s(26.0))
                .max_w(p.s(240.0))
                .pl(p.s(10.0))
                .pr(p.s(8.0))
                .rounded(p.s(6.0))
                .border_1()
                .flex()
                .items_center()
                .gap(p.s(8.0))
                .flex_shrink_0()
                .cursor_pointer()
                .on_drag(drag_payload, |drag, _offset, _window, cx| {
                    cx.new(|_| drag.clone())
                })
                .drag_over::<DragCenterTab>(move |style, drag, _, _| {
                    if drag.kind == CenterTabKind::Diff && drag.from_idx != idx {
                        style.border_l_2().border_color(rgb(t.accent))
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(move |this, drag: &DragCenterTab, _, cx| {
                    if drag.kind == CenterTabKind::Diff {
                        this.reorder_center_tab(CenterTabKind::Diff, drag.from_idx, idx, cx);
                    }
                }))
                .when(is_active, |el| {
                    el.bg(rgb(active_tab_bg))
                        .border_color(rgb(active_tab_border))
                })
                .when(!is_active && is_ctx_target, |el| {
                    el.bg(rgb(t.selected_active))
                        .border_color(transparent_black())
                })
                .when(!is_active && !is_ctx_target, |el| {
                    el.border_color(transparent_black())
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.toggle_side_panels_for_editor_focus(cx);
                        }
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activate_center_diff_tab(key_activate.clone(), cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_center_diff_tab(&key_middle, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_context_menu(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            ContextMenuTarget::EditorTab {
                                tab: CenterTab::Diff(key_ctx.clone()),
                            },
                            cx,
                        );
                    }),
                )
                .child(p.icon(
                    "icons/ui/diff.svg",
                    graft_ui_shell::components::IconSize::Sm,
                    if is_active {
                        t.git_modified
                    } else {
                        t.text_muted
                    },
                ))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(p.font(13.0))
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if is_active {
                            t.text_bright
                        } else {
                            t.text_secondary
                        }))
                        .child({
                            let active_name = if is_active {
                                match &self.diff_data.source {
                                    DiffSource::WorkingFile { path, .. }
                                    | DiffSource::CommitFile { path, .. } => {
                                        crate::views::changes::split_file_dir_name(path)
                                            .0
                                            .to_string()
                                    }
                                    DiffSource::None => tab.title.clone(),
                                }
                            } else {
                                tab.title.clone()
                            };
                            format!("{}: {active_name}", translate("diff.tab_prefix"))
                        }),
                )
                .when_some(qualifier, |el, q| {
                    el.child(
                        div()
                            .text_size(p.font(11.0))
                            .text_color(rgb(t.text_muted))
                            .whitespace_nowrap()
                            .child(q),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("center-tab-close-{idx}")))
                        .w(p.s(18.0))
                        .h(p.s(18.0))
                        .rounded(p.s(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_center_diff_tab(&key_close_btn, cx);
                        }))
                        .child(p.icon(
                            "icons/ui/close.svg",
                            graft_ui_shell::components::IconSize::Xs,
                            t.text_muted,
                        )),
                )
        });

        let mut file_title_counts: HashMap<&str, usize> = HashMap::new();
        for tab in &self.center_tabs.files {
            *file_title_counts.entry(tab.title.as_str()).or_insert(0) += 1;
        }
        let file_tabs = self.center_tabs.files.iter().enumerate().map(|(idx, tab)| {
            let is_active = self.center_tabs.active == CenterTab::File(tab.rel_path.clone());
            let is_ctx_target = matches!(
                self.context_menu.as_ref().map(|m| &m.target),
                Some(ContextMenuTarget::EditorTab {
                    tab: CenterTab::File(rel),
                }) if *rel == tab.rel_path
            );
            let is_dirty = (self.file_editor.path.as_deref() == Some(tab.rel_path.as_str())
                && self.file_editor.dirty)
                || matches!(
                    &tab.content,
                    crate::views::project_files::FileViewerContent::Large(h) if h.is_dirty()
                );
            let path_activate = tab.rel_path.clone();
            let path_close_btn = tab.rel_path.clone();
            let path_middle = tab.rel_path.clone();
            let path_ctx = tab.rel_path.clone();
            let qualifier = if file_title_counts
                .get(tab.title.as_str())
                .copied()
                .unwrap_or(0)
                > 1
            {
                crate::views::changes::split_file_dir_name(&tab.rel_path)
                    .1
                    .map(|d| format!("({d})"))
            } else {
                None
            };

            let drag_payload = DragCenterTab {
                kind: CenterTabKind::File,
                from_idx: idx,
                label: tab.title.clone(),
                palette: p.clone(),
            };
            div()
                .id(SharedString::from(format!("center-tab-file-{idx}")))
                .relative()
                .h(p.s(26.0))
                .max_w(p.s(240.0))
                .pl(p.s(10.0))
                .pr(p.s(8.0))
                .rounded(p.s(6.0))
                .border_1()
                .flex()
                .items_center()
                .gap(p.s(8.0))
                .flex_shrink_0()
                .cursor_pointer()
                .on_drag(drag_payload, |drag, _offset, _window, cx| {
                    cx.new(|_| drag.clone())
                })
                .drag_over::<DragCenterTab>(move |style, drag, _, _| {
                    if drag.kind == CenterTabKind::File && drag.from_idx != idx {
                        style.border_l_2().border_color(rgb(t.accent))
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(move |this, drag: &DragCenterTab, _, cx| {
                    if drag.kind == CenterTabKind::File {
                        this.reorder_center_tab(CenterTabKind::File, drag.from_idx, idx, cx);
                    }
                }))
                .when(is_active, |el| {
                    el.bg(rgb(active_tab_bg))
                        .border_color(rgb(active_tab_border))
                })
                .when(!is_active && is_ctx_target, |el| {
                    el.bg(rgb(t.selected_active))
                        .border_color(transparent_black())
                })
                .when(!is_active && !is_ctx_target, |el| {
                    el.border_color(transparent_black())
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.toggle_side_panels_for_editor_focus(cx);
                        }
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activate_center_file_tab(path_activate.clone(), cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_center_file_tab(&path_middle, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_context_menu(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            ContextMenuTarget::EditorTab {
                                tab: CenterTab::File(path_ctx.clone()),
                            },
                            cx,
                        );
                    }),
                )
                .child(p.icon(
                    "icons/ui/file.svg",
                    graft_ui_shell::components::IconSize::Sm,
                    if is_active { t.accent } else { t.text_muted },
                ))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(p.font(13.0))
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if is_active {
                            t.text_bright
                        } else {
                            t.text_secondary
                        }))
                        .child(tab.title.clone()),
                )
                .when(is_dirty, |el| {
                    el.child(
                        div()
                            .w(p.s(6.0))
                            .h(p.s(6.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(t.accent)),
                    )
                })
                .when_some(qualifier, |el, q| {
                    el.child(
                        div()
                            .text_size(p.font(11.0))
                            .text_color(rgb(t.text_muted))
                            .whitespace_nowrap()
                            .child(q),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("center-tab-file-close-{idx}")))
                        .w(p.s(18.0))
                        .h(p.s(18.0))
                        .rounded(p.s(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_center_file_tab(&path_close_btn, cx);
                        }))
                        .child(p.icon(
                            "icons/ui/close.svg",
                            graft_ui_shell::components::IconSize::Xs,
                            t.text_muted,
                        )),
                )
        });

        let terminal_tabs = self
            .center_tabs
            .terminals
            .iter()
            .enumerate()
            .map(|(idx, tab)| {
                let is_active = self.center_tabs.active == CenterTab::Terminal(tab.id.clone());
                let is_ctx_target = matches!(
                    self.context_menu.as_ref().map(|m| &m.target),
                    Some(ContextMenuTarget::EditorTab {
                        tab: CenterTab::Terminal(id),
                    }) if *id == tab.id
                );
                let tab_id_activate = tab.id.clone();
                let tab_id_close = tab.id.clone();
                let tab_id_ctx = tab.id.clone();
                let (icon_path, icon_color) = Self::agent_preset_icon(tab.preset, p);
                let state_dot = Self::agent_state_color(tab.state, p);
                let show_state_dot =
                    !tab.alive || tab.state != graft_agent_manager::state::AgentState::Idle;

                let drag_payload = DragCenterTab {
                    kind: CenterTabKind::Terminal,
                    from_idx: idx,
                    label: tab.title.clone(),
                    palette: p.clone(),
                };
                div()
                    .id(SharedString::from(format!("center-tab-term-{idx}")))
                    .relative()
                    .h(p.s(26.0))
                    .px(p.s(9.0))
                    .rounded(p.s(6.0))
                    .border_1()
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_drag(drag_payload, |drag, _offset, _window, cx| {
                        cx.new(|_| drag.clone())
                    })
                    .drag_over::<DragCenterTab>(move |style, drag, _, _| {
                        if drag.kind == CenterTabKind::Terminal && drag.from_idx != idx {
                            style.border_l_2().border_color(rgb(t.accent))
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |this, drag: &DragCenterTab, _, cx| {
                        if drag.kind == CenterTabKind::Terminal {
                            this.reorder_center_tab(
                                CenterTabKind::Terminal,
                                drag.from_idx,
                                idx,
                                cx,
                            );
                        }
                    }))
                    .when(is_active, |el| {
                        el.bg(rgb(active_tab_bg))
                            .border_color(rgb(active_tab_border))
                    })
                    .when(!is_active && is_ctx_target, |el| {
                        el.bg(rgb(t.selected_active))
                            .border_color(transparent_black())
                    })
                    .when(!is_active && !is_ctx_target, |el| {
                        el.border_color(transparent_black())
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.center_tabs.active = CenterTab::Terminal(tab_id_activate.clone());
                        this.shell.set_active_pane(ActivePane::DiffOrMerge);
                        if let Some(t) = this
                            .center_tabs
                            .terminals
                            .iter()
                            .find(|t| t.id == tab_id_activate)
                        {
                            t.focus(window, cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_context_menu(
                                f32::from(ev.position.x),
                                f32::from(ev.position.y),
                                ContextMenuTarget::EditorTab {
                                    tab: CenterTab::Terminal(tab_id_ctx.clone()),
                                },
                                cx,
                            );
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .w(p.s(15.0))
                            .h(p.s(15.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(p.icon(
                                icon_path,
                                graft_ui_shell::components::IconSize::Sm,
                                icon_color,
                            ))
                            .when(show_state_dot, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .right(px(-2.0))
                                        .bottom(px(-2.0))
                                        .w(p.s(5.0))
                                        .h(p.s(5.0))
                                        .rounded_full()
                                        .bg(rgb(state_dot)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(p.font(13.0))
                            .font_weight(if is_active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(rgb(if is_active {
                                t.text_bright
                            } else {
                                t.text_secondary
                            }))
                            .whitespace_nowrap()
                            .child(tab.title.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("center-tab-term-close-{idx}")))
                            .w(p.s(18.0))
                            .h(p.s(18.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_center_terminal_tab(&tab_id_close, cx);
                            }))
                            .child(p.icon(
                                "icons/ui/close.svg",
                                graft_ui_shell::components::IconSize::Xs,
                                t.text_muted,
                            )),
                    )
            });

        let has_closable_tabs = !self.center_tabs.diffs.is_empty()
            || !self.center_tabs.files.is_empty()
            || !self.center_tabs.terminals.is_empty();
        let tab_scroll_handle = self.center_tabs.tab_scroll_handle.clone();
        let scrollable_tabs = graft_ui_shell::components::scrollable_x_with_handle(
            div()
                .id("center-editor-tab-strip")
                .h_full()
                .flex()
                .items_center()
                .gap(p.s(4.0))
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    let handle = &this.center_tabs.tab_scroll_handle;
                    let max_x = f32::from(handle.max_offset().x).max(0.0);
                    if max_x <= 0.5 {
                        return;
                    }
                    let delta = ev.delta.pixel_delta(px(36.0));
                    let dx = f32::from(delta.x);
                    let dy = f32::from(delta.y);
                    let step = if dx.abs() > 0.1 { dx } else { dy };
                    if step.abs() > 0.01 {
                        let cur_x = f32::from(handle.offset().x);
                        let next_x = (cur_x + step).clamp(-max_x, 0.0);
                        handle.set_offset(point(px(next_x), px(0.0)));
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .children(diff_tabs)
                .children(file_tabs)
                .children(terminal_tabs),
            &tab_scroll_handle,
        );

        div()
            .id("center-editor-tab-bar")
            .h(p.s(graft_ui_shell::PANEL_HEADER_HEIGHT_PX as f32))
            .w_full()
            .px(p.s(8.0))
            .py(p.s(4.0))
            .rounded_t(p.s(graft_ui_shell::ISLAND_RADIUS_PX as f32))
            .flex()
            .items_center()
            .gap(p.s(4.0))
            .border_b_1()
            .border_color(rgb(t.island_border))
            .overflow_hidden()
            .flex_shrink_0()
            .child(pinned_git_log_tab)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(scrollable_tabs),
            )
            .when(has_closable_tabs, |bar| {
                bar.child(
                    graft_ui_shell::components::IntIconButton::new(
                        "center-tabs-overflow-btn",
                        "icons/ui/chevron-down.svg",
                        p,
                    )
                    .toolbar()
                    .active(self.center_tabs.tab_overflow_open)
                    .tooltip(translate("center_tabs.overflow_tooltip"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.center_tabs.tab_overflow_open = !this.center_tabs.tab_overflow_open;
                        this.context_menu = None;
                        cx.notify();
                    })),
                )
            })
            .into_any_element()
    }

    fn render_primary_center_island(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (focused, inner) = match self.shell.git_log_placement {
            GitLogPlacement::MainCenter => {
                let focused = match self.center_tabs.active {
                    CenterTab::GitLog => {
                        self.shell.active_pane
                            == commit_log_pane_id_for(self.shell.git_log_placement)
                    }
                    CenterTab::Diff(_) | CenterTab::File(_) | CenterTab::Terminal(_) => {
                        self.shell.active_pane == ActivePane::DiffOrMerge
                    }
                };
                let body = match &self.center_tabs.active {
                    CenterTab::GitLog => self.commit_log_view.clone().into_any_element(),
                    CenterTab::Diff(_) => self.diff_only_viewer_pane.clone().into_any_element(),
                    CenterTab::File(_) => self.file_editor_pane.clone().into_any_element(),
                    CenterTab::Terminal(id) => self.render_terminal_tab_pane(id),
                };
                let tabbed = div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(self.render_center_tab_bar(p, window.is_window_active(), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(body),
                    )
                    .into_any_element();
                (focused, tabbed)
            }
            GitLogPlacement::BottomDock => {
                if let CenterTab::Terminal(id) = &self.center_tabs.active {
                    let tabbed = div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(self.render_center_tab_bar(p, window.is_window_active(), cx))
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .child(self.render_terminal_tab_pane(id)),
                        )
                        .into_any_element();
                    (self.shell.active_pane == ActivePane::DiffOrMerge, tabbed)
                } else {
                    (
                        self.shell.active_pane == diff_pane_id_for(self.shell.git_log_placement),
                        self.diff_viewer_pane.clone().into_any_element(),
                    )
                }
            }
        };
        Self::wrap_island(inner, focused, window.is_window_active(), p)
    }

    /// Repaint only the isolated `CommitLogView` entity without invalidating `GraftWindow`.
    pub(crate) fn notify_commit_log(&self, cx: &mut Context<Self>) {
        self.commit_log_view.update(cx, |_, cx| cx.notify());
    }

    /// Repaint only the isolated `DiffViewerPane` entities without invalidating `GraftWindow`.
    pub(crate) fn notify_diff_viewer(&self, cx: &mut Context<Self>) {
        self.diff_viewer_pane.update(cx, |_, cx| cx.notify());
        self.diff_only_viewer_pane.update(cx, |_, cx| cx.notify());
    }

    /// Repaint only the isolated `FileEditorPane` entity without invalidating `GraftWindow`.
    pub(crate) fn notify_file_editor(&self, cx: &mut Context<Self>) {
        self.file_editor_pane.update(cx, |_, cx| cx.notify());
    }
}

/// Zero-size trailing canvas that fires at the end of GPUI's paint pass for the current frame,
/// capturing true end-to-end `render + layout + prepaint + paint` duration without scheduling
/// any extra redraws (0% idle CPU).
pub(crate) fn frame_paint_probe(
    surface: &'static str,
    started: std::time::Instant,
    detail: Option<String>,
    mark_first_frame: bool,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |_, _, _, _| {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            graft_observability::record_surface_frame_ms(surface, elapsed_ms, detail.as_deref());
            if mark_first_frame {
                graft_observability::mark_first_frame_now();
            }
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

impl Render for GraftWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = std::time::Instant::now();
        graft_observability::ack_ui_thread();
        let active_view_label = if self.diagnostics.open {
            "modal=diagnostics".to_string()
        } else if !self.has_valid_repo {
            "welcome".to_string()
        } else if self.settings_overlay.open {
            format!("modal=settings({:?})", self.settings_overlay.category)
        } else if self.windows.diff.is_some() {
            "diff_detached".to_string()
        } else {
            let center = match self.center_tabs.active {
                CenterTab::GitLog => "git_log",
                CenterTab::Diff(_) => "diff",
                CenterTab::File(_) => "file_editor",
                CenterTab::Terminal(_) => "terminal",
            };
            let left = match self.shell.active_left_panel {
                Some(ToolPanel::Commit) => "commit",
                Some(ToolPanel::Branches) => "branches",
                Some(ToolPanel::Project) => "project",
                Some(ToolPanel::Worktrees) => "worktrees",
                Some(ToolPanel::Agents) => "agents",
                Some(ToolPanel::GitLog) => "git_log",
                Some(ToolPanel::Console) => "console",
                Some(ToolPanel::Reflog) => "reflog",
                None => "none",
            };
            let right = match self.shell.active_right_panel {
                Some(RightPanel::Diff) => "diff",
                Some(RightPanel::AgentLogs) => "agent_logs",
                None => "none",
            };
            let bottom = match self.shell.active_bottom_panel {
                Some(BottomPanel::GitLog) => "git_log",
                Some(BottomPanel::Console) => "console",
                Some(BottomPanel::Reflog) => "reflog",
                None => "none",
            };
            format!("center={center}|left={left}|right={right}|bottom={bottom}")
        };
        if self.last_active_view_label != active_view_label {
            graft_observability::set_active_view(&active_view_label);
            crate::logging::record_breadcrumb(format!("view {active_view_label}"));
            self.last_active_view_label = active_view_label;
        }
        let status_entries_len = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.len())
            .unwrap_or(0);
        let commits_len = self.workbench.commits.len();
        struct RenderBuildTimer {
            started: std::time::Instant,
            status_entries_len: usize,
        }
        impl Drop for RenderBuildTimer {
            fn drop(&mut self) {
                let elapsed_ms = self.started.elapsed().as_millis() as u64;
                if elapsed_ms >= 100 {
                    graft_observability::record_op(
                        graft_observability::schema::OpCategory::Interaction,
                        "workbench_render_build",
                        elapsed_ms,
                        true,
                        Some(self.status_entries_len as u64),
                    );
                }
            }
        }
        let _render_build_timer = RenderBuildTimer {
            started: render_started,
            status_entries_len,
        };
        let frame_detail = Some(format!("files={status_entries_len} commits={commits_len}"));

        let p = IntUiPalette::from_theme(Theme::global(cx));
        let t = p.tokens;
        let has_repo = self.has_valid_repo;
        let desired_title = if has_repo {
            let repo_path = self.active_repo_path();
            let repo_name = repo_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Graft");
            format!("{repo_name} – Graft")
        } else {
            "Graft".to_string()
        };
        if self.last_window_title != desired_title {
            window.set_window_title(&desired_title);
            self.last_window_title = desired_title;
        }

        if self.commit_composer.pending_input_clear {
            self.commit_composer.pending_input_clear = false;
            self.commit_composer.input.update(cx, |input, cx| {
                input.set_value("", window, cx);
            });
        }
        if let Some(replace_text) = self.commit_composer.pending_input_replace.take() {
            self.commit_composer.input.update(cx, |input, cx| {
                input.set_value(replace_text, window, cx);
            });
        }
        if self.commit_composer.pending_author_clear {
            self.commit_composer.pending_author_clear = false;
            self.commit_composer.author_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
            });
        }
        if has_repo
            && let Some(restore_text) = self.commit_composer.pending_input_restore.take()
            && self
                .commit_composer
                .input
                .read(cx)
                .value()
                .trim()
                .is_empty()
        {
            self.commit_composer.input.update(cx, |input, cx| {
                input.set_value(restore_text, window, cx);
            });
        }

        if has_repo
            && self.shell.workspace_mode == WorkspaceMode::Workbench
            && let CenterTab::File(active_file_path) = self.center_tabs.active.clone()
            && self.file_editor.loaded_path.as_deref() != Some(active_file_path.as_str())
            && !self.file_editor.dirty
        {
            self.sync_file_editor_for_view(&active_file_path, window, cx);
        }

        if let Some(frac) = self.center_tabs.pending_tab_scroll_frac.take() {
            let handle = self.center_tabs.tab_scroll_handle.clone();
            window.on_next_frame(move |_, _| {
                let max_x = f32::from(handle.max_offset().x).max(0.0);
                if max_x > 0.5 {
                    let target_x = (max_x * frac).clamp(0.0, max_x);
                    handle.set_offset(point(px(-target_x), px(0.0)));
                }
            });
        }

        if has_repo && self.shell.active_left_panel == Some(ToolPanel::Commit) {
            self.ensure_changes_flat_cache();
        }
        let window_active = window.is_window_active();
        let main_area: AnyElement = if !has_repo {
            Self::wrap_island(
                self.render_welcome_screen(&p, window, cx),
                true,
                window_active,
                &p,
            )
        } else {
            match self.shell.workspace_mode {
                WorkspaceMode::ThreeWayMerge => {
                    Self::wrap_island(self.render_merge_workspace(&p, cx), true, window_active, &p)
                }
                WorkspaceMode::Workbench => {
                    let has_left = self.shell.active_left_panel.is_some();
                    let has_right = self.shell.active_right_panel.is_some();
                    let h_split_id = SharedString::from(format!(
                        "workbench-h-split-{}-{}",
                        has_left as u8, has_right as u8
                    ));
                    let mut row = h_resizable(h_split_id)
                        .with_handle_appearance(Self::island_handle_renderer(t.accent))
                        .on_resize(cx.listener(
                            move |this, state: &Entity<ResizableState>, _, cx| {
                                let sizes = state.read(cx).sizes();
                                let mut changed = false;
                                if has_left && let Some(&left_px) = sizes.first() {
                                    let w = f32::from(left_px).round() as u32;
                                    if w > 0 && w != this.shell.docks.left_width_px {
                                        this.shell.set_left_dock_width(w);
                                        changed = true;
                                    }
                                }
                                if has_right && let Some(&right_px) = sizes.last() {
                                    let w = f32::from(right_px).round() as u32;
                                    if w > 0 && w != this.shell.docks.right_width_px {
                                        this.shell.set_right_dock_width(w);
                                        changed = true;
                                    }
                                }
                                if changed {
                                    this.persist_state();
                                }
                            },
                        ));
                    if has_left {
                        row = row.child(
                            resizable_panel()
                                .size(px(self.shell.docks.left_width_px as f32))
                                .size_range(px(180.0)..px(560.0))
                                .child(self.render_left_dock_panel(&p, window, cx)),
                        );
                    }
                    row = row.child(
                        resizable_panel().child(self.render_primary_center_island(&p, window, cx)),
                    );
                    if has_right {
                        row = row.child(
                            resizable_panel()
                                .size(px(self.shell.docks.right_width_px as f32))
                                .size_range(px(240.0)..px(820.0))
                                .child(self.render_right_dock_panel(&p, window, cx)),
                        );
                    }
                    let top_row = row.into_any_element();

                    // Full-width Bottom Git Island (exact IntelliJ Islands layout!)
                    if self.shell.active_bottom_panel.is_some() {
                        let bottom_island = self.render_bottom_dock_panel(&p, window, cx);
                        let v_split_id = SharedString::from(format!(
                            "workbench-v-split-{}-{}",
                            has_left as u8, has_right as u8
                        ));
                        v_resizable(v_split_id)
                            .with_handle_appearance(Self::island_handle_renderer(t.accent))
                            .on_resize(cx.listener(
                                |this, state: &Entity<ResizableState>, _, cx| {
                                    let sizes = state.read(cx).sizes();
                                    if let Some(&bottom_px) = sizes.get(1) {
                                        let h = f32::from(bottom_px).round() as u32;
                                        if h > 0 && h != this.shell.docks.bottom_height_px {
                                            this.shell.set_bottom_dock_height(h);
                                            this.persist_state();
                                        }
                                    }
                                },
                            ))
                            .child(resizable_panel().child(top_row))
                            .child(
                                resizable_panel()
                                    .size(px(self.shell.docks.bottom_height_px as f32))
                                    .size_range(px(160.0)..px(640.0))
                                    .child(bottom_island),
                            )
                            .into_any_element()
                    } else {
                        top_row
                    }
                }
            }
        };

        self.sync_native_dialog_windows(cx);

        let has_modal = self.palette.open
            || self.modals.pending_confirm.is_some()
            || self.modals.pending_open_project.is_some()
            || self.modals.pending_confirm_exit.is_some();

        let workbench_shell = graft_ui_shell::components::TabStopScope::new(
            has_modal,
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.render_toolbar(&p, window, cx))
                .when(has_repo && self.repo_data.op_state.is_some(), |el| {
                    el.child(self.render_repo_operation_banner(&p, cx))
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .overflow_hidden()
                        .when(has_repo, |el| el.child(self.render_left_stripe(&p, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .px(px(if has_repo { 1.0 } else { 0.0 }))
                                .child(main_area),
                        )
                        .when(has_repo, |el| el.child(self.render_right_stripe(&p, cx))),
                )
                .when(has_repo, |el| el.child(self.render_status_bar(&p, cx))),
        );

        div()
            .id("graft-root")
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|this, _: &crate::app_menu::OpenSettings, _, cx| {
                    if !this.settings_overlay.open {
                        this.toggle_settings(cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::CheckForUpdates, _, cx| {
                    this.settings_overlay.category = SettingsCategory::Updates;
                    if !this.settings_overlay.open {
                        this.toggle_settings(cx);
                    } else {
                        cx.notify();
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::NewRepository, _, cx| {
                    this.prompt_init_repository(cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::OpenRepository, _, cx| {
                    this.prompt_open_repository(cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::CloneRepository, window, cx| {
                    this.open_text_prompt(PendingTextPrompt::CloneRepository, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::RefreshRepository, _, cx| {
                    if this.has_valid_repo {
                        this.reload_repo(cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::CloseWindow, window, cx| {
                    let other_open_projects = cx
                        .try_global::<ProjectWindowsRegistry>()
                        .map(|reg| {
                            reg.windows
                                .iter()
                                .filter(|(id, _, w)| {
                                    *id != this.own_window_id
                                        && w.upgrade().is_some_and(|e| e.read(cx).has_valid_repo)
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    let live_project_windows =
                        other_open_projects + usize::from(this.has_valid_repo);
                    if this.handle_window_should_close(live_project_windows, cx) {
                        window.remove_window();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &crate::app_menu::GitFetch, _, cx| {
                if this.has_valid_repo {
                    this.action_fetch(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::app_menu::GitPull, _, cx| {
                if this.has_valid_repo {
                    this.action_pull(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::app_menu::GitPush, _, cx| {
                if this.has_valid_repo {
                    this.open_push_modal(cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &crate::app_menu::GitNewBranch, window, cx| {
                    if this.has_valid_repo {
                        this.open_text_prompt(
                            PendingTextPrompt::NewBranch { start_point: None },
                            window,
                            cx,
                        );
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &crate::app_menu::GitStash, _, cx| {
                if this.has_valid_repo {
                    this.action_stash(cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &crate::app_menu::TogglePalette, window, cx| {
                    if this.has_valid_repo {
                        this.toggle_palette(window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::ToggleTheme, _, cx| {
                    this.toggle_theme(cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::app_menu::ToggleDockPlacement, _, cx| {
                    if this.has_valid_repo {
                        this.toggle_git_log_placement(cx);
                    }
                }),
            )
            .on_action(|_: &crate::app_menu::ToggleFullscreen, window, _| {
                window.toggle_fullscreen();
            })
            .on_action(|_: &crate::app_menu::MinimizeWindow, window, _| {
                window.minimize_window();
            })
            .on_action(|_: &crate::app_menu::ZoomWindow, window, _| {
                window.zoom_window();
            })
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_2().border_color(rgb(t.accent))
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                this.handle_external_paths_drop(paths.paths(), cx);
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key_down(ev, window, cx);
            }))
            .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, window, cx| {
                this.handle_modifiers_changed(ev, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dismiss_blame_popover(cx);
                    if this.close_commit_anchored_popovers() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.dismiss_blame_popover(cx);
                    if this.close_commit_anchored_popovers() {
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.dismiss_blame_popover(cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    if this.commit_log_filter.col_drag.is_some() {
                        this.finish_log_column_drag(cx);
                    }
                    if this.commit_details_ui.drag.is_some() {
                        this.finish_commit_details_drag(cx);
                    }
                    if this.commit_composer.drag_start.is_some() {
                        this.finish_commit_composer_drag(cx);
                    }
                    if this.diff_viewport.split_drag.is_some() {
                        this.finish_diff_split_drag(cx);
                    }
                    if this.push_split_drag.is_some() {
                        this.finish_push_split_drag(cx);
                    }
                    if this.diff_viewport.hscroll_drag.is_some() {
                        this.finish_diff_hscroll_drag(cx);
                    }
                    if this.diff_viewport.selecting_lines {
                        this.diff_viewport.selecting_lines = false;
                    }
                    return;
                }
                if this.commit_log_filter.col_drag.is_some() {
                    this.update_log_column_drag(f32::from(ev.position.x), cx);
                }
                if this.commit_details_ui.drag.is_some() {
                    this.update_commit_details_drag(f32::from(ev.position.y), cx);
                }
                if this.commit_composer.drag_start.is_some() {
                    this.update_commit_composer_drag(f32::from(ev.position.y), cx);
                }
                if this.diff_viewport.split_drag.is_some() {
                    this.update_diff_split_drag(f32::from(ev.position.x), cx);
                }
                if this.push_split_drag.is_some() {
                    this.update_push_split_drag(f32::from(ev.position.x), cx);
                }
                if this.diff_viewport.hscroll_drag.is_some() {
                    this.update_diff_hscroll_drag(f32::from(ev.position.x), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_log_column_drag(cx);
                    this.finish_commit_details_drag(cx);
                    this.finish_commit_composer_drag(cx);
                    this.finish_diff_split_drag(cx);
                    this.finish_push_split_drag(cx);
                    this.finish_diff_hscroll_drag(cx);
                    this.diff_viewport.selecting_lines = false;
                }),
            )
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(p.ui_font.clone())
            .bg(rgb(t.island_frame_bg))
            .text_color(rgb(t.text_primary))
            .child(workbench_shell)
            .when(self.active_toast.is_some(), |el| {
                el.child(self.render_toast_overlay(&p, cx))
            })
            .when(self.commit_composer.options_open, |el| {
                el.child(self.render_commit_options_popover(&p, window, cx))
            })
            .when(self.project_picker.open, |el| {
                el.child(self.render_project_picker_popover(&p, window, cx))
            })
            .when(self.branch_picker.open, |el| {
                el.child(self.render_branch_picker_popover(&p, window, cx))
            })
            .when(self.palette.open, |el| {
                el.child(self.render_command_palette(&p, cx))
            })
            .when(self.modals.pending_confirm.is_some(), |el| {
                el.child(self.render_confirm_modal(&p, cx))
            })
            .when(self.modals.pending_open_project.is_some(), |el| {
                el.child(self.render_open_project_modal(&p, cx))
            })
            .when(self.modals.pending_confirm_exit.is_some(), |el| {
                el.child(self.render_confirm_exit_modal(&p, cx))
            })
            .when(self.commit_log_filter.ref_overflow_oid.is_some(), |el| {
                el.child(self.render_log_ref_overflow_overlay(&p, window, cx))
            })
            .when(self.blame_hover.popover.is_some(), |el| {
                el.child(self.render_blame_popover(&p, window, cx))
            })
            .when(self.center_tabs.tab_overflow_open, |el| {
                el.child(self.render_center_tabs_overflow_popover(&p, window, cx))
            })
            .when(self.terminal_launcher.open, |el| {
                el.child(self.render_terminal_launcher_popover(&p, cx))
            })
            .when(self.context_menu.is_some(), |el| {
                el.child(self.render_context_menu(&p, cx))
            })
            .child(frame_paint_probe(
                "workbench_frame",
                render_started,
                frame_detail,
                true,
            ))
    }
}

impl GraftWindow {
    pub(crate) fn refresh_diagnostics_snapshot(&mut self) {
        self.diagnostics.snapshot = Some(graft_observability::snapshot());
    }

    pub(crate) fn open_diagnostics(&mut self, cx: &mut Context<Self>) {
        crate::logging::record_breadcrumb("open_diagnostics");
        self.diagnostics.open = true;
        self.diagnostics.snapshot = Some(graft_observability::snapshot());
        self.settings_overlay.open = false;
        self.context_menu = None;
        cx.notify();
    }

    pub(crate) fn close_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.diagnostics.open = false;
        self.diagnostics.snapshot = None;
        cx.notify();
    }

    pub(crate) fn export_diagnostics_bundle(&mut self, cx: &mut Context<Self>) {
        let Some(logs_dir) = graft_observability::logs_dir() else {
            self.push_toast(
                translate("diagnostics.title"),
                translate("diagnostics.export_failed").replace("{err}", "runtime not initialized"),
                true,
                cx,
            );
            return;
        };
        let ts = graft_observability::session::now_unix_ms() / 1000;
        let out_path = logs_dir.join(format!("graft-diagnostics-{ts}.zip"));
        match graft_observability::export_bundle(&out_path) {
            Ok(count) => {
                let msg = translate("diagnostics.exported_toast")
                    .replace("{count}", &count.to_string())
                    .replace("{path}", &out_path.display().to_string());
                self.push_toast(translate("diagnostics.title"), msg, false, cx);
            }
            Err(err) => {
                let msg = translate("diagnostics.export_failed").replace("{err}", &err.to_string());
                self.push_toast(translate("diagnostics.title"), msg, true, cx);
            }
        }
    }

    pub(crate) fn open_logs_folder(&mut self, cx: &mut Context<Self>) {
        let dir = graft_observability::logs_dir()
            .unwrap_or_else(|| crate::config::app_data_dir().join("logs"));
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(target_os = "windows")]
        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(&dir).spawn();
        cx.notify();
    }

    pub(crate) fn copy_diagnostics_summary(&mut self, cx: &mut Context<Self>) {
        let snap = graft_observability::snapshot();
        let attr = snap.memory.attribution;
        let text = format!(
            "Graft {} ({}/{}) | Crash-Free: {:.1}% | Frame P95: {:.1}ms (jank={} severe={} slow_frames={}) | Freezes: {}/{} | Memory: {}MB (peak {}MB; commits={} files={} cache={}KB diff_tabs={} file_tabs={} ptys={}) | Slow ops: {} | Crashes: {}",
            snap.app_version,
            std::env::consts::OS,
            std::env::consts::ARCH,
            snap.session_stats.crash_free_rate() * 100.0,
            snap.frame.p95_ms,
            snap.frame.jank_count,
            snap.frame.severe_jank_count,
            snap.recent_slow_frames.len(),
            snap.warning_freeze_count,
            snap.severe_freeze_count,
            snap.memory.current_rss_mb,
            snap.memory.peak_rss_mb,
            attr.commits,
            attr.status_entries,
            attr.changes_cache_kb,
            attr.diff_tabs,
            attr.file_tabs,
            snap.memory.active_ptys,
            snap.recent_slow_ops.len(),
            snap.crash_logs.len(),
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.push_toast(
            translate("diagnostics.title"),
            translate("diagnostics.copied_toast"),
            false,
            cx,
        );
    }
}

pub fn run_gui(
    repo_root: Option<PathBuf>,
    settings_path: PathBuf,
    state_path: PathBuf,
    settings: AppSettings,
    state: AppState,
) {
    let initial_theme_mode = settings.theme_mode;
    let initial_locale = settings.locale;
    gpui_kit::application()
        .with_assets(GraftAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            init_intui_theme_and_fonts(initial_theme_mode, initial_locale, cx);
            crate::app_menu::install_app_menus(initial_locale, cx);
            // Periodic foreground heartbeat keeps FreezeWatchdog accurate even when GPUI is idle.
            cx.spawn(async move |cx| {
                loop {
                    graft_observability::ack_ui_thread();
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                }
            })
            .detach();
            cx.set_global(ProjectWindowsRegistry::default());
            cx.on_window_closed(move |cx, closed_id| {
                let (was_project, closed_weak, remaining_projects, already_quitting) = {
                    let reg = cx.global_mut::<ProjectWindowsRegistry>();
                    if reg.quitting {
                        return;
                    }
                    let mut closed_weak = None;
                    let mut was_project = false;
                    reg.windows.retain(|(id, _, w)| {
                        if *id == closed_id {
                            was_project = true;
                            closed_weak = Some(w.clone());
                            false
                        } else {
                            w.upgrade().is_some()
                        }
                    });
                    OPEN_PROJECT_WINDOW_COUNT.store(reg.windows.len(), Ordering::Relaxed);
                    (was_project, closed_weak, reg.windows.len(), reg.quitting)
                };
                if already_quitting {
                    return;
                }
                if was_project {
                    // Close any child dialog / detached diff windows owned by the closed project window.
                    if let Some(entity) = closed_weak.and_then(|w| w.upgrade()) {
                        let mut child_handles: Vec<AnyWindowHandle> = Vec::new();
                        entity.update(cx, |view, _| {
                            if let Some(diff_h) = view.windows.diff.take() {
                                child_handles.push(diff_h);
                            }
                            for (_, h) in view.windows.dialogs.drain() {
                                child_handles.push(h);
                            }
                            view.windows.dialogs_opening.clear();
                        });
                        for handle in child_handles {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                    }
                    if remaining_projects == 0 {
                        reclaim_diff_and_os_heap();
                        cx.global_mut::<ProjectWindowsRegistry>().quitting = true;
                        for handle in cx.windows() {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                        cx.quit();
                    }
                } else if cx.windows().is_empty() {
                    cx.global_mut::<ProjectWindowsRegistry>().quitting = true;
                    cx.quit();
                }
            })
            .detach();
            open_project_window_for_repo(
                repo_root,
                settings_path,
                state_path,
                settings,
                state,
                0,
                cx,
            );
        });
}

/// Dedicated IntelliJ-style separate OS window hosting the live Diff Viewer.
pub(crate) struct DetachedDiffWindow {
    main: Entity<GraftWindow>,
    diff_pane: Entity<crate::views::diff::DiffViewerPane>,
    _subscription: Subscription,
}

impl DetachedDiffWindow {
    pub(crate) fn new(main: Entity<GraftWindow>, cx: &mut Context<Self>) -> Self {
        let diff_pane =
            cx.new(|cx| crate::views::diff::DiffViewerPane::new_detached(main.clone(), cx));
        let subscription = cx.observe(&main, |_, _, cx| cx.notify());
        graft_observability::set_open_windows(2);
        Self {
            main,
            diff_pane,
            _subscription: subscription,
        }
    }
}

impl Drop for DetachedDiffWindow {
    fn drop(&mut self) {
        graft_observability::set_open_windows(1);
    }
}

impl Render for DetachedDiffWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let t = p.tokens;
        let title_text = {
            let main = self.main.read(cx);
            let file_path = match &main.diff_data.source {
                DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                    Some(path.as_str())
                }
                DiffSource::None => main
                    .selected_file_path
                    .as_deref()
                    .or(main.commit_selection.selected_file.as_deref()),
            };
            match file_path {
                Some(path) if !path.is_empty() => format!("{}: {path}", translate("diff.title")),
                _ => translate("diff.title"),
            }
        };
        let diff_body = self.diff_pane.clone();

        div()
            .id("detached-diff-window-root")
            .size_full()
            .bg(rgb(t.window_canvas))
            .text_color(rgb(t.text_primary))
            .font_family(p.ui_font.clone())
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.main.update(cx, |main, main_cx| {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        if main.diff_viewport.split_drag.is_some() {
                            main.finish_diff_split_drag(main_cx);
                        }
                        if main.diff_viewport.hscroll_drag.is_some() {
                            main.finish_diff_hscroll_drag(main_cx);
                        }
                        if main.diff_viewport.selecting_lines {
                            main.diff_viewport.selecting_lines = false;
                        }
                        return;
                    }
                    if main.diff_viewport.split_drag.is_some() {
                        main.update_diff_split_drag(f32::from(ev.position.x), main_cx);
                    }
                    if main.diff_viewport.hscroll_drag.is_some() {
                        main.update_diff_hscroll_drag(f32::from(ev.position.x), main_cx);
                    }
                });
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.main.update(cx, |main, main_cx| {
                        main.finish_diff_split_drag(main_cx);
                        main.finish_diff_hscroll_drag(main_cx);
                        main.diff_viewport.selecting_lines = false;
                    });
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.main.update(cx, |main, main_cx| {
                        main.dismiss_blame_popover(main_cx);
                    });
                }),
            )
            .on_action(|_: &crate::app_menu::CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(|_: &crate::app_menu::ToggleFullscreen, window, _| {
                window.toggle_fullscreen();
            })
            .on_action(|_: &crate::app_menu::MinimizeWindow, window, _| {
                window.minimize_window();
            })
            .on_action(|_: &crate::app_menu::ZoomWindow, window, _| {
                window.zoom_window();
            })
            .on_key_down(|ev: &KeyDownEvent, window, _cx| {
                if ev.keystroke.key == "escape" {
                    window.remove_window();
                }
            })
            .child(
                TitleBar::new()
                    .h(p.s(graft_ui_shell::DIALOG_TITLEBAR_HEIGHT_PX as f32))
                    .when(cfg!(target_os = "macos") && window.is_fullscreen(), |el| {
                        el.pl(px(0.0))
                    })
                    .child(
                        div()
                            .h_full()
                            .w_full()
                            .px(p.s(12.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .overflow_hidden()
                            .child(p.icon(
                                "icons/ui/diff.svg",
                                graft_ui_shell::components::IconSize::Sm,
                                t.accent,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(p.font(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_bright))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(title_text),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(diff_body),
            )
    }
}

fn format_revision_blob_preview_streamed(
    bytes: &[u8],
    total_bytes: u64,
    truncated: bool,
) -> String {
    if bytes.iter().take(4096).any(|&b| b == 0) {
        return format!("<Binary file ({total_bytes} bytes)>");
    }
    let mut s = String::from_utf8_lossy(bytes).into_owned();
    if truncated {
        s.push_str(&format!(
            "\n\n... truncated ({total_bytes} total bytes) ..."
        ));
    }
    s
}

/// Format a repository-relative path for `Ctrl/Cmd+C` (relative) or `Ctrl/Cmd+Shift+C` (absolute).
pub(crate) fn format_path_copy_text(repo_root: &Path, rel_path: &str, extended: bool) -> String {
    if extended {
        repo_root.join(rel_path).display().to_string()
    } else {
        rel_path.to_string()
    }
}

/// Format selected commit(s) for `Ctrl/Cmd+C` (full OID(s)) or `Ctrl/Cmd+Shift+C` (`<short_oid> <summary>`).
pub(crate) fn format_commit_copy_text(
    commits: &[graft_git_core::dag::CommitNode],
    selected_oids: &[String],
    primary_oid: Option<&str>,
    extended: bool,
) -> Option<String> {
    let oids: Vec<&str> = if selected_oids.len() > 1 {
        selected_oids.iter().map(String::as_str).collect()
    } else if let Some(oid) = primary_oid {
        vec![oid]
    } else {
        let first = selected_oids.first()?;
        vec![first.as_str()]
    };

    if !extended {
        return Some(oids.join("\n"));
    }

    let lines: Vec<String> = oids
        .into_iter()
        .map(|oid| {
            let short = &oid[..oid.len().min(7)];
            match commits.iter().find(|c| c.oid == oid) {
                Some(c) if !c.summary.is_empty() => format!("{short} {}", c.summary),
                _ => short.to_string(),
            }
        })
        .collect();
    Some(lines.join("\n"))
}

#[cfg(target_os = "windows")]
fn extract_win32_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let raw = HasWindowHandle::window_handle(window).ok()?.as_raw();
    match raw {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Configure a native dialog window on Windows so it behaves like a true owned tool dialog:
/// - Owned by the main Graft window (`GWLP_HWNDPARENT`), keeping it strictly above the main window.
/// - Hidden from Windows Taskbar, Alt+Tab, and Task Manager switchers (`WS_EX_TOOLWINDOW`, no `WS_EX_APPWINDOW`).
/// - Disables native minimize/maximize styles (`WS_MINIMIZEBOX`, `WS_MAXIMIZEBOX`).
#[cfg(target_os = "windows")]
fn configure_windows_dialog_window(
    dialog_handle: AnyWindowHandle,
    owner_handle: Option<AnyWindowHandle>,
    cx: &mut App,
) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GWLP_HWNDPARENT, GetWindowLongPtrW, SW_HIDE, SW_SHOW,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW,
        SetWindowPos, ShowWindow, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX,
        WS_MINIMIZEBOX,
    };

    let dialog_hwnd = dialog_handle
        .update(cx, |_, window, _| extract_win32_hwnd(window))
        .ok()
        .flatten();
    let Some(dialog_raw) = dialog_hwnd else {
        return;
    };
    let owner_raw = owner_handle.and_then(|h| {
        h.update(cx, |_, window, _| extract_win32_hwnd(window))
            .ok()
            .flatten()
    });
    let hwnd = HWND(dialog_raw as *mut std::ffi::c_void);
    // SAFETY: `hwnd` and optional `owner_raw` are live Win32 HWNDs obtained from active GPUI windows.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        if let Some(owner) = owner_raw
            && owner != 0
            && owner != dialog_raw
        {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner);
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let new_style = style & !(WS_MINIMIZEBOX.0 as isize) & !(WS_MAXIMIZEBOX.0 as isize);
        if new_style != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);
        }
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_ex_style =
            (ex_style & !(WS_EX_APPWINDOW.0 as isize)) | (WS_EX_TOOLWINDOW.0 as isize);
        if new_ex_style != ex_style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex_style);
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
}

#[cfg(not(target_os = "windows"))]
fn configure_windows_dialog_window(
    _dialog_handle: AnyWindowHandle,
    _owner_handle: Option<AnyWindowHandle>,
    _cx: &mut App,
) {
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DiffBlameTarget {
    WorkingContents {
        path: String,
        key: String,
        contents: Arc<[u8]>,
    },
    Commit {
        path: String,
        rev: String,
        key: String,
    },
}

impl DiffBlameTarget {
    fn cache_key(&self) -> String {
        match self {
            Self::WorkingContents { key, .. } | Self::Commit { key, .. } => key.clone(),
        }
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Resolve the exact right-side blame target for the active diff so working-tree / staged edits
/// blame the displayed `new_bytes` (covering lines shifted beyond `HEAD`'s length) and commit diff
/// tabs blame their own revision rather than an unrelated log selection.
fn resolve_diff_blame_target(
    source: &DiffSource,
    active_commit_tab: Option<(&str, &str)>,
    compare_target: Option<(bool, &str)>,
    selected_commit_oid: Option<&str>,
) -> Option<DiffBlameTarget> {
    match source {
        DiffSource::WorkingFile {
            path,
            scope,
            new_bytes,
            ..
        } => {
            if new_bytes.is_empty() {
                return None;
            }
            let hash = fnv1a_64(new_bytes);
            let key = format!("{path}@WT:{scope:?}:{}:{hash:016x}", new_bytes.len());
            Some(DiffBlameTarget::WorkingContents {
                path: path.clone(),
                key,
                contents: Arc::clone(new_bytes),
            })
        }
        DiffSource::CommitFile {
            path, new_bytes, ..
        } => {
            if let Some((compare_with_local, new_oid)) = compare_target {
                if compare_with_local {
                    if new_bytes.is_empty() {
                        return None;
                    }
                    let hash = fnv1a_64(new_bytes);
                    let key = format!("{path}@CMP_WT:{}:{hash:016x}", new_bytes.len());
                    return Some(DiffBlameTarget::WorkingContents {
                        path: path.clone(),
                        key,
                        contents: Arc::clone(new_bytes),
                    });
                }
                return Some(DiffBlameTarget::Commit {
                    path: path.clone(),
                    rev: new_oid.to_string(),
                    key: format!("{path}@{new_oid}"),
                });
            }
            let rev = active_commit_tab
                .and_then(|(tab_path, tab_oid)| (tab_path == path).then_some(tab_oid))
                .or(selected_commit_oid)?;
            Some(DiffBlameTarget::Commit {
                path: path.clone(),
                rev: rev.to_string(),
                key: format!("{path}@{rev}"),
            })
        }
        DiffSource::None => None,
    }
}

#[cfg(test)]
mod review_fix_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn run_bg_executes_future_off_caller_thread() {
        let rt = build_bg_runtime();
        let caller_tid = std::thread::current().id();
        let worker_tid = rt.block_on(async {
            run_bg(&rt, async { std::thread::current().id() })
                .await
                .expect("bg task")
        });
        assert_ne!(worker_tid, caller_tid);
    }

    #[core::prelude::v1::test]
    fn stageable_paths_excludes_conflicted_files() {
        let entries = vec![
            FileStatusEntry {
                path: "src/ok.rs".into(),
                original_path: None,
                staged: None,
                unstaged: Some(ChangeKind::Modified),
            },
            FileStatusEntry {
                path: "src/conflict.rs".into(),
                original_path: None,
                staged: Some(ChangeKind::Conflicted),
                unstaged: Some(ChangeKind::Conflicted),
            },
        ];
        assert_eq!(stageable_paths(&entries), vec!["src/ok.rs".to_string()]);
    }

    #[core::prelude::v1::test]
    fn placement_aware_pane_ids_match_main_center_and_bottom_dock() {
        assert_eq!(
            commit_log_pane_id_for(GitLogPlacement::MainCenter),
            ActivePane::CommitLog
        );
        assert_eq!(
            commit_log_pane_id_for(GitLogPlacement::BottomDock),
            ActivePane::BottomDock(BottomPanel::GitLog)
        );
        assert_eq!(
            diff_pane_id_for(GitLogPlacement::MainCenter),
            ActivePane::RightDock(RightPanel::Diff)
        );
        assert_eq!(
            diff_pane_id_for(GitLogPlacement::BottomDock),
            ActivePane::DiffOrMerge
        );
    }

    #[core::prelude::v1::test]
    fn watched_directories_tracks_common_git_dir_and_linked_worktree() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = tmp.path().join("main-repo");
        let git_dir = repo.join(".git");
        let wt = tmp.path().join("linked-wt");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::create_dir_all(&wt).unwrap();

        let dirs = watched_directories(&repo, &wt);
        assert!(dirs.contains(&git_dir));
        assert!(dirs.contains(&wt));
    }

    #[core::prelude::v1::test]
    fn validates_blame_commit_oids() {
        assert!(!GraftWindow::is_valid_blame_commit_oid(""));
        assert!(!GraftWindow::is_valid_blame_commit_oid(
            "0000000000000000000000000000000000000000"
        ));
        assert!(GraftWindow::is_valid_blame_commit_oid(
            "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2"
        ));
    }

    #[core::prelude::v1::test]
    fn resolve_diff_blame_target_uses_working_contents_and_active_commit_tab_oid() {
        let wt_source = DiffSource::WorkingFile {
            path: "SkuMatchingBizServiceImpl.java".to_string(),
            scope: DiffStagedScope::Unstaged,
            has_both_staged_and_unstaged: false,
            old_bytes: Arc::from(b"a\nb\n".as_slice()),
            new_bytes: Arc::from(b"x\ny\na\nb\n".as_slice()),
        };
        let target = resolve_diff_blame_target(&wt_source, None, None, Some("deadbeef"))
            .expect("working blame target");
        assert!(matches!(
            target,
            DiffBlameTarget::WorkingContents { ref path, ref contents, .. }
                if path == "SkuMatchingBizServiceImpl.java" && contents.as_ref() == b"x\ny\na\nb\n"
        ));

        // Commit diff tab must blame its own tab OID even if Git Log selected a different commit.
        let commit_source = DiffSource::CommitFile {
            path: "src/lib.rs".to_string(),
            old_bytes: Arc::from(b"old".as_slice()),
            new_bytes: Arc::from(b"new".as_slice()),
        };
        let tab_target = resolve_diff_blame_target(
            &commit_source,
            Some(("src/lib.rs", "1111111")),
            None,
            Some("9999999"),
        )
        .expect("commit tab target");
        assert!(matches!(
            tab_target,
            DiffBlameTarget::Commit { ref rev, .. } if rev == "1111111"
        ));

        // Compare-with-local must blame the right-side working contents, not the old commit.
        let cmp_local = resolve_diff_blame_target(
            &commit_source,
            Some(("src/lib.rs", "1111111")),
            Some((true, "1111111")),
            Some("9999999"),
        )
        .expect("compare with local target");
        assert!(matches!(cmp_local, DiffBlameTarget::WorkingContents { .. }));
    }

    #[core::prelude::v1::test]
    fn clamp_palette_index_keeps_selection_within_bounds() {
        assert_eq!(clamp_palette_index(10, 4), 3);
        assert_eq!(clamp_palette_index(0, 0), 0);
        assert_eq!(clamp_palette_index(2, 5), 2);
    }

    #[core::prelude::v1::test]
    fn classify_dropped_paths_distinguishes_patch_dir_and_other() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo_dir = tmp.path().join("demo-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let patch_file = tmp.path().join("fix.patch");
        std::fs::write(&patch_file, "diff --git a/a.txt b/a.txt\n").unwrap();
        let txt_file = tmp.path().join("notes.txt");
        std::fs::write(&txt_file, "hello").unwrap();

        assert_eq!(
            classify_dropped_paths(std::slice::from_ref(&patch_file)),
            DroppedPathAction::ApplyPatch(patch_file)
        );
        assert_eq!(
            classify_dropped_paths(std::slice::from_ref(&repo_dir)),
            DroppedPathAction::OpenRepository(repo_dir)
        );
        assert_eq!(
            classify_dropped_paths(std::slice::from_ref(&txt_file)),
            DroppedPathAction::Unsupported
        );
    }

    #[core::prelude::v1::test]
    fn reorder_vec_item_moves_tabs_cleanly() {
        let mut tabs = vec!["a", "b", "c", "d"];
        assert!(reorder_vec_item(&mut tabs, 0, 2));
        assert_eq!(tabs, vec!["b", "c", "a", "d"]);
        assert!(reorder_vec_item(&mut tabs, 3, 1));
        assert_eq!(tabs, vec!["b", "d", "c", "a"]);
        assert!(!reorder_vec_item(&mut tabs, 1, 1));
        assert!(!reorder_vec_item(&mut tabs, 0, 9));
    }

    #[core::prelude::v1::test]
    fn dirty_file_count_excludes_ignored_entries() {
        let entries = vec![
            graft_git_core::pool::FileStatusEntry {
                path: "src/a.rs".into(),
                original_path: None,
                staged: None,
                unstaged: Some(graft_git_core::pool::ChangeKind::Modified),
            },
            graft_git_core::pool::FileStatusEntry {
                path: "notes.txt".into(),
                original_path: None,
                staged: None,
                unstaged: Some(graft_git_core::pool::ChangeKind::Untracked),
            },
            graft_git_core::pool::FileStatusEntry {
                path: "target/".into(),
                original_path: None,
                staged: None,
                unstaged: Some(graft_git_core::pool::ChangeKind::Ignored),
            },
        ];
        assert_eq!(count_dirty_status_entries(&entries), 2);
    }

    #[core::prelude::v1::test]
    fn check_subject_line_length_flags_over_72_chars() {
        let ok_72 = "a".repeat(72);
        let ok_multiline = format!("{ok_72}\n\n{}", "b".repeat(120));
        let too_long = "a".repeat(73);
        assert!(check_subject_line_length(&ok_72).is_none());
        assert!(check_subject_line_length(&ok_multiline).is_none());
        assert_eq!(check_subject_line_length(&too_long), Some(73));
    }

    #[core::prelude::v1::test]
    fn stageable_paths_excludes_conflicted_and_ignored_files() {
        let entries = vec![
            graft_git_core::pool::FileStatusEntry {
                path: "src/ok.rs".into(),
                original_path: None,
                staged: None,
                unstaged: Some(graft_git_core::pool::ChangeKind::Modified),
            },
            graft_git_core::pool::FileStatusEntry {
                path: "src/conflict.rs".into(),
                original_path: None,
                staged: Some(graft_git_core::pool::ChangeKind::Conflicted),
                unstaged: Some(graft_git_core::pool::ChangeKind::Conflicted),
            },
            graft_git_core::pool::FileStatusEntry {
                path: "target/".into(),
                original_path: None,
                staged: None,
                unstaged: Some(graft_git_core::pool::ChangeKind::Ignored),
            },
            graft_git_core::pool::FileStatusEntry {
                path: "untracked.md".into(),
                original_path: None,
                staged: None,
                unstaged: Some(graft_git_core::pool::ChangeKind::Untracked),
            },
        ];
        assert_eq!(stageable_paths(&entries), vec!["src/ok.rs".to_string()]);
    }

    #[core::prelude::v1::test]
    fn sync_commit_checked_set_prechecks_new_staged_preserves_uncheck_and_prunes_removed() {
        let mut checked = HashSet::new();
        let mut known = HashSet::new();
        let entries = vec![
            FileStatusEntry {
                path: "src/staged.rs".into(),
                original_path: None,
                staged: Some(ChangeKind::Modified),
                unstaged: None,
            },
            FileStatusEntry {
                path: "src/unstaged.rs".into(),
                original_path: None,
                staged: None,
                unstaged: Some(ChangeKind::Modified),
            },
            FileStatusEntry {
                path: "notes.md".into(),
                original_path: None,
                staged: None,
                unstaged: Some(ChangeKind::Untracked),
            },
            FileStatusEntry {
                path: "target/".into(),
                original_path: None,
                staged: None,
                unstaged: Some(ChangeKind::Ignored),
            },
        ];

        // Initial load: externally staged file is pre-checked; unstaged/untracked start unchecked; ignored excluded.
        sync_commit_checked_set(&mut checked, &mut known, &entries);
        assert!(checked.contains("src/staged.rs"));
        assert!(!checked.contains("src/unstaged.rs"));
        assert!(!checked.contains("notes.md"));
        assert!(!checked.contains("target/"));

        // User unchecks src/staged.rs and checks notes.md -> subsequent status refresh must preserve both!
        checked.remove("src/staged.rs");
        checked.insert("notes.md".to_string());
        sync_commit_checked_set(&mut checked, &mut known, &entries);
        assert!(!checked.contains("src/staged.rs"));
        assert!(checked.contains("notes.md"));

        // Removing notes.md from status prunes it from checked.
        sync_commit_checked_set(&mut checked, &mut known, &entries[..2]);
        assert!(!checked.contains("notes.md"));
    }

    #[core::prelude::v1::test]
    fn contextual_copy_formats_paths_and_commits() {
        let root = Path::new("/repo");
        assert_eq!(
            format_path_copy_text(root, "src/main.rs", false),
            "src/main.rs"
        );
        assert_eq!(
            format_path_copy_text(root, "src/main.rs", true),
            Path::new("/repo").join("src/main.rs").display().to_string()
        );

        let commits = vec![
            graft_git_core::dag::CommitNode {
                oid: "abcdef1234567890".into(),
                parents: vec![],
                summary: "feat: add copy".into(),
                author: "dev".into(),
                timestamp: 1,
            },
            graft_git_core::dag::CommitNode {
                oid: "1234567890abcdef".into(),
                parents: vec![],
                summary: "fix: scroll".into(),
                author: "dev".into(),
                timestamp: 2,
            },
        ];
        assert_eq!(
            format_commit_copy_text(&commits, &[], Some("abcdef1234567890"), false),
            Some("abcdef1234567890".to_string())
        );
        assert_eq!(
            format_commit_copy_text(&commits, &[], Some("abcdef1234567890"), true),
            Some("abcdef1 feat: add copy".to_string())
        );
        let multi = vec![
            "abcdef1234567890".to_string(),
            "1234567890abcdef".to_string(),
        ];
        assert_eq!(
            format_commit_copy_text(&commits, &multi, Some("abcdef1234567890"), false),
            Some("abcdef1234567890\n1234567890abcdef".to_string())
        );
        assert_eq!(
            format_commit_copy_text(&commits, &multi, Some("abcdef1234567890"), true),
            Some("abcdef1 feat: add copy\n1234567 fix: scroll".to_string())
        );
    }

    #[core::prelude::v1::test]
    fn confirm_exit_prompts_only_for_last_open_project_window() {
        // Last open project window with setting enabled -> prompt!
        assert!(should_prompt_confirm_exit(true, true, false, 1));
        // Multiple open project windows -> close without prompting.
        assert!(!should_prompt_confirm_exit(true, true, false, 2));
        // Setting disabled ("Do not ask me again") -> close without prompting.
        assert!(!should_prompt_confirm_exit(true, false, false, 1));
        // Already confirmed exit -> close without prompting again.
        assert!(!should_prompt_confirm_exit(true, true, true, 1));
        // Welcome screen (no project open) -> close without prompting.
        assert!(!should_prompt_confirm_exit(false, true, false, 1));
    }

    #[core::prelude::v1::test]
    fn window_close_dirty_guard_triggers_even_when_confirm_before_exit_is_false() {
        // Unsaved edits MUST prompt on window close even when `confirm_before_exit` is false!
        assert!(should_prompt_unsaved_on_window_close(true, false));
        assert!(!should_prompt_confirm_exit(true, false, false, 1));
        assert!(!should_prompt_unsaved_on_window_close(false, false));
        assert!(!should_prompt_unsaved_on_window_close(true, true));
    }
}
