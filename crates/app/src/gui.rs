// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::config::{AppSettings, AppState, save_json_atomic};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_agent_manager::presets::AgentPreset;
use graft_agent_manager::runner::{AgentProcessEvent, AgentProcessHandle};
use graft_agent_manager::state::AgentState;
use graft_agent_manager::{ManagedAgent, summarize_agents};
use graft_diff_engine::merge::{ConflictType, MergeSession, Resolution};
use graft_diff_engine::{
    DiffHunk, DiffLineKind, DiffOptions, build_side_by_side_rows, build_unified_hunks,
    format_hunk_patch, is_binary_or_non_utf8, is_git_lfs_pointer, parse_unified_patch_hunks,
};
use graft_git_core::dag::{DagRowLayout, EdgeKind};
use graft_git_core::ops::{self, BranchClickAction, ConfirmationToken};
use graft_git_core::pool::{ChangeKind, GitReadPool};
use graft_git_core::watch::compute_repo_fingerprint;
use graft_git_core::worktree::{self, ExternalLauncher, WorktreeInfo, WorktreeRemovalGuard};
use graft_i18n::{AppLocale, translate};
use graft_syntax::detect_language;
use graft_theme_intui::{GitThemeExt, IntUiMode};
use graft_ui_shell::keymap::{CommandId, Platform, filter_commands, shortcut_for};
use graft_ui_shell::{
    GitLogPlacement, ROW_HEIGHT_DEFAULT_PX, STATUS_BAR_HEIGHT_PX, STRIPE_WIDTH_PX, ShellState,
    TOOLBAR_HEIGHT_PX, ToolPanel,
};
use graft_views::WorkbenchState;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LANE_SPACING_PX: f32 = 14.0;
const MAX_RENDER_LANES: usize = 6;
const MAX_DIFF_LINES: usize = 250;

fn hex_to_rgb(hex: &str) -> u32 {
    let cleaned = hex.trim().trim_start_matches('#');
    u32::from_str_radix(cleaned, 16).unwrap_or(0x1E1F22)
}

#[derive(Debug, Clone, Copy)]
struct Palette {
    bg_window: u32,
    bg_panel: u32,
    bg_hover: u32,
    bg_selected: u32,
    border: u32,
    text_primary: u32,
    text_secondary: u32,
    accent: u32,
    accent_text: u32,
    diff_add_bg: u32,
    diff_add_fg: u32,
    diff_del_bg: u32,
    diff_del_fg: u32,
    agent_blocked: u32,
    agent_done: u32,
    agent_working: u32,
    agent_idle: u32,
    agent_unknown: u32,
    graph_lanes: [u32; 6],
}

impl Palette {
    fn for_mode(mode: IntUiMode) -> Self {
        let ext = GitThemeExt::for_mode(mode);
        let lanes = [
            hex_to_rgb(ext.dag_lanes[0]),
            hex_to_rgb(ext.dag_lanes[1]),
            hex_to_rgb(ext.dag_lanes[2]),
            hex_to_rgb(ext.dag_lanes[3]),
            hex_to_rgb(ext.dag_lanes[4]),
            hex_to_rgb(ext.dag_lanes[5]),
        ];
        match mode {
            IntUiMode::Dark => Self {
                bg_window: 0x1E1F22,
                bg_panel: 0x2B2D30,
                bg_hover: 0x393B40,
                bg_selected: 0x2E436E,
                border: 0x3C3F41,
                text_primary: 0xBCBEC4,
                text_secondary: 0x868A91,
                accent: 0x3574F0,
                accent_text: 0xFFFFFF,
                diff_add_bg: 0x253629,
                diff_add_fg: hex_to_rgb(ext.git_added),
                diff_del_bg: 0x3F2629,
                diff_del_fg: hex_to_rgb(ext.git_deleted),
                agent_blocked: hex_to_rgb(ext.agent_blocked),
                agent_done: hex_to_rgb(ext.agent_done),
                agent_working: hex_to_rgb(ext.agent_working),
                agent_idle: hex_to_rgb(ext.agent_idle),
                agent_unknown: hex_to_rgb(ext.agent_unknown),
                graph_lanes: lanes,
            },
            IntUiMode::Light => Self {
                bg_window: 0xF7F8FA,
                bg_panel: 0xFFFFFF,
                bg_hover: 0xEBECF0,
                bg_selected: 0xD4E2FF,
                border: 0xD3D5DB,
                text_primary: 0x080808,
                text_secondary: 0x6C707E,
                accent: 0x3574F0,
                accent_text: 0xFFFFFF,
                diff_add_bg: 0xE6F4EA,
                diff_add_fg: hex_to_rgb(ext.git_added),
                diff_del_bg: 0xFCE8E6,
                diff_del_fg: hex_to_rgb(ext.git_deleted),
                agent_blocked: hex_to_rgb(ext.agent_blocked),
                agent_done: hex_to_rgb(ext.agent_done),
                agent_working: hex_to_rgb(ext.agent_working),
                agent_idle: hex_to_rgb(ext.agent_idle),
                agent_unknown: hex_to_rgb(ext.agent_unknown),
                graph_lanes: lanes,
            },
        }
    }

    fn agent_color(self, state: AgentState) -> u32 {
        match state {
            AgentState::Blocked => self.agent_blocked,
            AgentState::Done => self.agent_done,
            AgentState::Working => self.agent_working,
            AgentState::Idle => self.agent_idle,
            AgentState::Unknown => self.agent_unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffViewMode {
    Unified,
    SideBySide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RightPaneMode {
    Diff,
    AgentLogs,
    Merge,
}

#[derive(Debug, Clone)]
enum DiffSource {
    None,
    WorkingFile {
        path: String,
        old_bytes: Vec<u8>,
        new_bytes: Vec<u8>,
    },
    Commit {
        oid: String,
        summary: String,
    },
}

#[derive(Debug, Clone)]
enum DiffContent {
    Empty,
    Binary,
    LfsPointer,
    Hunks(Vec<DiffHunk>),
}

pub struct GraftWindow {
    repo_root: PathBuf,
    settings_path: PathBuf,
    settings: AppSettings,
    state: AppState,
    shell: ShellState,
    workbench: WorkbenchState,
    pool: GitReadPool,
    is_loading: bool,
    status_message: String,
    selected_commit_oid: Option<String>,
    selected_file_path: Option<String>,
    selected_agent_id: Option<String>,
    diff_view_mode: DiffViewMode,
    diff_options: DiffOptions,
    diff_source: DiffSource,
    diff_content: DiffContent,
    right_pane_mode: RightPaneMode,
    next_agent_seq: usize,
    palette_open: bool,
    palette_query: String,
    amend_commit: bool,
    focus_handle: FocusHandle,
    commit_input: Entity<InputState>,
    palette_input: Entity<InputState>,
    worktree_branch_input: Entity<InputState>,
    agent_input: Entity<InputState>,
    agent_handles: HashMap<String, AgentProcessHandle>,
    auto_refresh_enabled: bool,
    last_repo_fingerprint: u64,
    pending_remove_wt: Option<(PathBuf, WorktreeRemovalGuard)>,
    active_merge: Option<(String, MergeSession)>,
    _subscriptions: Vec<Subscription>,
}

impl GraftWindow {
    pub fn new(
        repo_root: PathBuf,
        settings_path: PathBuf,
        settings: AppSettings,
        state: AppState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let commit_placeholder = translate("changes.commit_placeholder");
        let palette_placeholder = translate("palette.search_placeholder");
        let wt_placeholder = translate("worktree.branch_placeholder");
        let agent_placeholder = translate("agent.input_placeholder");
        let commit_input = cx.new(|cx| InputState::new(window, cx).placeholder(commit_placeholder));
        let palette_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(palette_placeholder));
        let worktree_branch_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(wt_placeholder));
        let agent_input = cx.new(|cx| InputState::new(window, cx).placeholder(agent_placeholder));
        let initial_fp = compute_repo_fingerprint(&repo_root);
        let palette_sub = cx.subscribe(
            &palette_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.palette_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let mut window = Self {
            repo_root,
            settings_path,
            settings,
            state,
            shell: ShellState::default(),
            workbench: WorkbenchState::default(),
            pool: GitReadPool::default(),
            is_loading: false,
            status_message: "Ready".to_string(),
            selected_commit_oid: None,
            selected_file_path: None,
            selected_agent_id: None,
            diff_view_mode: DiffViewMode::Unified,
            diff_options: DiffOptions::default(),
            diff_source: DiffSource::None,
            diff_content: DiffContent::Empty,
            right_pane_mode: RightPaneMode::Diff,
            next_agent_seq: 1,
            palette_open: false,
            palette_query: String::new(),
            amend_commit: false,
            focus_handle,
            commit_input,
            palette_input,
            worktree_branch_input,
            agent_input,
            agent_handles: HashMap::new(),
            auto_refresh_enabled: true,
            last_repo_fingerprint: initial_fp,
            pending_remove_wt: None,
            active_merge: None,
            _subscriptions: vec![palette_sub],
        };
        window.reload_repo(cx);
        window.start_background_ticker(cx);
        window
    }

    fn start_background_ticker(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut tick_count: u64 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                tick_count = tick_count.wrapping_add(1);
                let check_watch = tick_count.is_multiple_of(4);
                let alive = this.update(cx, |this, cx| {
                    let mut changed = false;
                    let mut exited_ids = Vec::new();
                    for (id, handle) in &mut this.agent_handles {
                        let events = handle.poll_events();
                        if !events.is_empty()
                            && let Some(agent) =
                                this.workbench.agents.iter_mut().find(|a| a.id == *id)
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
                    for id in exited_ids {
                        this.agent_handles.remove(&id);
                    }
                    if changed {
                        this.workbench.agents.sort_by_key(|a| a.state);
                        this.sync_status_bar();
                        cx.notify();
                    }
                    if check_watch && this.auto_refresh_enabled && !this.is_loading {
                        let active_path = this.active_repo_path();
                        let fp = compute_repo_fingerprint(&active_path);
                        if fp != this.last_repo_fingerprint {
                            this.last_repo_fingerprint = fp;
                            this.reload_repo(cx);
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn active_repo_path(&self) -> PathBuf {
        self.workbench
            .active_worktree()
            .map(|w| w.path.clone())
            .unwrap_or_else(|| self.repo_root.clone())
    }

    fn reload_repo(&mut self, cx: &mut Context<Self>) {
        if self.is_loading {
            return;
        }
        self.is_loading = true;
        let repo = self.repo_root.clone();
        let pool = self.pool.clone();

        cx.spawn(async move |this, cx| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let result = match rt {
                Ok(rt) => rt.block_on(async {
                    let wts = pool.list_worktrees(&repo).await.unwrap_or_default();
                    let branches = pool.list_branches(&repo).await.unwrap_or_default();
                    let commits = pool
                        .load_commit_log(&repo, 0, 200)
                        .await
                        .unwrap_or_default();
                    let status = pool.read_status(&repo).await.unwrap_or_default();
                    (wts, branches, commits, status)
                }),
                Err(_) => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
            };

            let _ = this.update(cx, |view, cx| {
                let (wts, branches, commits, status) = result;
                view.workbench.worktrees = wts;
                view.workbench.branches = branches;
                view.workbench.load_shared_commits(commits);
                if let Some(active) = view.workbench.active_worktree().map(|w| w.path.clone()) {
                    view.workbench.update_worktree_status(active, status);
                }
                view.sync_status_bar();
                view.is_loading = false;
                view.status_message = format!(
                    "Loaded {} commits across {} worktree(s)",
                    view.workbench.commits.len(),
                    view.workbench.worktrees.len()
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn select_commit(&mut self, oid: String, summary: String, cx: &mut Context<Self>) {
        self.selected_commit_oid = Some(oid.clone());
        self.selected_file_path = None;
        self.right_pane_mode = RightPaneMode::Diff;
        let repo = self.active_repo_path();
        let pool = self.pool.clone();

        cx.spawn(async move |this, cx| {
            let patch = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()
                .and_then(|rt| rt.block_on(pool.read_commit_patch(&repo, &oid)).ok())
                .unwrap_or_default();
            let hunks = parse_unified_patch_hunks(&patch);

            let _ = this.update(cx, |view, cx| {
                view.diff_source = DiffSource::Commit { oid, summary };
                view.diff_content = if hunks.is_empty() {
                    DiffContent::Empty
                } else {
                    DiffContent::Hunks(hunks)
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn select_working_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.selected_file_path = Some(path.clone());
        self.selected_commit_oid = None;
        self.right_pane_mode = RightPaneMode::Diff;
        let repo = self.active_repo_path();
        let pool = self.pool.clone();

        cx.spawn(async move |this, cx| {
            let pair = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()
                .and_then(|rt| rt.block_on(pool.read_working_file_pair(&repo, &path)).ok())
                .unwrap_or_default();

            let _ = this.update(cx, |view, cx| {
                let (old_bytes, new_bytes) = pair;
                view.diff_source = DiffSource::WorkingFile {
                    path,
                    old_bytes,
                    new_bytes,
                };
                view.recompute_working_diff();
                cx.notify();
            });
        })
        .detach();
    }

    fn recompute_working_diff(&mut self) {
        let DiffSource::WorkingFile {
            path,
            old_bytes,
            new_bytes,
        } = &self.diff_source
        else {
            return;
        };
        if is_binary_or_non_utf8(old_bytes) || is_binary_or_non_utf8(new_bytes) {
            self.active_merge = None;
            self.diff_content = DiffContent::Binary;
            return;
        }
        let old_text = String::from_utf8_lossy(old_bytes);
        let new_text = String::from_utf8_lossy(new_bytes);
        if is_git_lfs_pointer(&old_text) || is_git_lfs_pointer(&new_text) {
            self.active_merge = None;
            self.diff_content = DiffContent::LfsPointer;
            return;
        }
        if new_text.contains("<<<<<<<") && new_text.contains(">>>>>>>") {
            let session = MergeSession::from_conflict_markers(&new_text);
            if session.remaining_conflicts() > 0 {
                self.active_merge = Some((path.clone(), session));
                self.right_pane_mode = RightPaneMode::Merge;
            } else {
                self.active_merge = None;
            }
        } else {
            self.active_merge = None;
        }
        let hunks = build_unified_hunks(&old_text, &new_text, self.diff_options);
        self.diff_content = if hunks.is_empty() {
            DiffContent::Empty
        } else {
            DiffContent::Hunks(hunks)
        };
    }

    fn register_agent_preset(&mut self, preset: AgentPreset, cx: &mut Context<Self>) {
        let wt_path = self.active_repo_path();
        let id = format!("agent-{}", self.next_agent_seq);
        self.next_agent_seq += 1;
        let spec = preset.launch_spec(&wt_path, Vec::new());
        let mut agent = ManagedAgent::new(id.clone(), spec);
        agent.ingest_pty_output(&format!(
            "\x1b]7501;idle\x07[{}] Bound to worktree: {}\n",
            preset.display_name(),
            wt_path.display()
        ));
        self.workbench.agents.push(agent);
        self.workbench.agents.sort_by_key(|a| a.state);
        self.selected_agent_id = Some(id);
        self.right_pane_mode = RightPaneMode::AgentLogs;
        self.sync_status_bar();
        cx.notify();
    }

    fn action_start_agent(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if self.agent_handles.contains_key(&agent_id) {
            self.status_message = format!("Agent {agent_id} is already running");
            cx.notify();
            return;
        }
        let Some(agent) = self.workbench.agents.iter_mut().find(|a| a.id == agent_id) else {
            return;
        };
        match AgentProcessHandle::spawn(&agent.spec) {
            Ok(handle) => {
                agent.ingest_pty_output(&format!(
                    "\x1b]7501;working\x07[Started: {} {}]\n",
                    agent.spec.program,
                    agent.spec.args.join(" ")
                ));
                self.agent_handles.insert(agent_id.clone(), handle);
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

    fn action_stop_agent(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if let Some(mut handle) = self.agent_handles.remove(&agent_id) {
            let _ = handle.stop();
        }
        if let Some(agent) = self.workbench.agents.iter_mut().find(|a| a.id == agent_id) {
            agent.ingest_pty_output("\x1b]7501;idle\x07[Stopped by user]\n");
            self.status_message = format!("Stopped agent {}", agent.spec.name);
        }
        self.workbench.agents.sort_by_key(|a| a.state);
        self.sync_status_bar();
        cx.notify();
    }

    fn action_send_agent_input(
        &mut self,
        agent_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.agent_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.agent_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        if let Some(handle) = self.agent_handles.get_mut(&agent_id) {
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

    fn sync_status_bar(&mut self) {
        let counts = summarize_agents(&self.workbench.agents);
        self.shell.status.active_branch = self
            .workbench
            .active_worktree()
            .and_then(|w| w.branch.clone());
        self.shell.status.worktree_count = self.workbench.worktrees.len();
        self.shell.status.dirty_files = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.len())
            .unwrap_or(0);
        self.shell.status.blocked_agents = counts.blocked;
        self.shell.status.done_agents = counts.done;
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.settings.theme_mode = match self.settings.theme_mode {
            IntUiMode::Dark => IntUiMode::Light,
            IntUiMode::Light => IntUiMode::Dark,
        };
        let _ = save_json_atomic(&self.settings_path, &self.settings);
        cx.notify();
    }

    fn toggle_locale(&mut self, cx: &mut Context<Self>) {
        self.settings.locale = match self.settings.locale {
            AppLocale::En => AppLocale::ZhCn,
            AppLocale::ZhCn => AppLocale::En,
        };
        self.settings.locale.apply();
        let _ = save_json_atomic(&self.settings_path, &self.settings);
        cx.notify();
    }

    fn current_platform() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOS
        } else {
            Platform::Windows
        }
    }

    fn run_git_write_action<F>(&mut self, in_progress: String, op: F, cx: &mut Context<Self>)
    where
        F: Future<Output = anyhow::Result<String>> + Send + 'static,
    {
        self.status_message = in_progress;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt.block_on(op),
                Err(e) => Err(anyhow::anyhow!(e)),
            };
            let _ = this.update(cx, |view, cx| match outcome {
                Ok(msg) => {
                    view.status_message = msg;
                    view.reload_repo(cx);
                }
                Err(err) => {
                    view.status_message = format!("Error: {err}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn action_fetch(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            "Fetching origin...".to_string(),
            async move {
                ops::fetch(&repo, "origin").await?;
                Ok("Fetched origin (--prune)".to_string())
            },
            cx,
        );
    }

    fn action_pull(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let branch = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "main".to_string());
        self.run_git_write_action(
            format!("Pulling origin/{branch}..."),
            async move {
                ops::pull(&repo, "origin", &branch).await?;
                Ok(format!("Pulled origin/{branch} (ff-only)"))
            },
            cx,
        );
    }

    fn action_push(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let branch = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "main".to_string());
        self.run_git_write_action(
            format!("Pushing origin/{branch}..."),
            async move {
                ops::push(&repo, "origin", &branch, false).await?;
                Ok(format!("Pushed origin/{branch}"))
            },
            cx,
        );
    }

    fn action_stash(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            "Stashing changes...".to_string(),
            async move {
                ops::stash_push(&repo, "WIP from Graft").await?;
                Ok("Saved working changes to stash".to_string())
            },
            cx,
        );
    }

    fn action_prune_worktrees(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo_root.clone();
        self.run_git_write_action(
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

    fn action_toggle_lock_worktree(&mut self, path: PathBuf, locked: bool, cx: &mut Context<Self>) {
        let repo = self.repo_root.clone();
        self.run_git_write_action(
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

    fn action_create_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let branch = self
            .worktree_branch_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if branch.is_empty() {
            self.status_message = "Enter a branch name to create a worktree".to_string();
            cx.notify();
            return;
        }
        let repo = self.repo_root.clone();
        let template = self.settings.worktree_path_template.clone();
        let target_path = worktree::resolve_worktree_path(&repo, &template, &branch);
        self.worktree_branch_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        let branch_exists = self.workbench.branches.iter().any(|b| b.name == branch);
        self.run_git_write_action(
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

    fn action_request_remove_worktree(&mut self, wt: WorktreeInfo, cx: &mut Context<Self>) {
        if wt.is_main {
            self.status_message = "Main worktree cannot be removed".to_string();
            cx.notify();
            return;
        }
        let repo = self.repo_root.clone();
        self.status_message = format!("Checking worktree {}...", wt.path.display());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let outcome: anyhow::Result<Option<WorktreeRemovalGuard>> = match rt {
                Ok(rt) => rt.block_on(async {
                    let guard = worktree::check_worktree_dirty_guard(&wt).await?;
                    if guard.requires_confirmation {
                        Ok(Some(guard))
                    } else {
                        worktree::remove_worktree(&repo, &wt.path, None).await?;
                        Ok(None)
                    }
                }),
                Err(e) => Err(e.into()),
            };
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Ok(Some(guard)) => {
                        this.status_message = format!(
                            "Dirty guard: {} uncommitted files (locked: {})",
                            guard.dirty_files, guard.is_locked
                        );
                        this.pending_remove_wt = Some((wt.path.clone(), guard));
                    }
                    Ok(None) => {
                        this.pending_remove_wt = None;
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

    fn action_confirm_force_remove_worktree(&mut self, cx: &mut Context<Self>) {
        let Some((path, _guard)) = self.pending_remove_wt.take() else {
            return;
        };
        let repo = self.repo_root.clone();
        self.run_git_write_action(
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

    fn action_open_worktree_terminal(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    fn action_stage_hunk(&mut self, file_path: String, hunk: DiffHunk, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let patch = format_hunk_patch(&file_path, &hunk);
        self.run_git_write_action(
            format!("Staging hunk in {file_path}..."),
            async move {
                ops::stage_hunk_patch(&repo, &patch).await?;
                Ok(format!("Staged hunk in {file_path}"))
            },
            cx,
        );
    }

    fn action_save_merge_result(&mut self, cx: &mut Context<Self>) {
        let Some((rel_path, session)) = self.active_merge.as_ref() else {
            return;
        };
        let Some(merged) = session.render_merged_output() else {
            self.status_message = format!(
                "Cannot save: {} conflicts remaining",
                session.remaining_conflicts()
            );
            cx.notify();
            return;
        };
        let repo = self.active_repo_path();
        let rel_path = rel_path.clone();
        let full_path = repo.join(&rel_path);
        self.active_merge = None;
        self.right_pane_mode = RightPaneMode::Diff;
        self.run_git_write_action(
            format!("Saving resolved merge for {rel_path}..."),
            async move {
                std::fs::write(&full_path, merged.as_bytes())?;
                ops::stage_files(&repo, &[rel_path.as_str()]).await?;
                Ok(format!("Saved & staged resolved file {rel_path}"))
            },
            cx,
        );
    }

    fn action_click_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        match ops::resolve_branch_action(&self.workbench.worktrees, &branch) {
            BranchClickAction::SwitchToWorktree(path) => {
                if let Some(idx) = self.workbench.worktrees.iter().position(|w| w.path == path)
                    && self.workbench.switch_worktree(idx)
                {
                    self.sync_status_bar();
                    self.status_message = format!("Switched to worktree holding '{branch}'");
                    cx.notify();
                }
            }
            BranchClickAction::Checkout => {
                let repo = self.active_repo_path();
                self.run_git_write_action(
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

    fn action_stage_file(&mut self, path: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("Staging {path}..."),
            async move {
                ops::stage_files(&repo, &[path.as_str()]).await?;
                Ok(format!("Staged {path}"))
            },
            cx,
        );
    }

    fn action_unstage_file(&mut self, path: String, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        self.run_git_write_action(
            format!("Unstaging {path}..."),
            async move {
                ops::unstage_files(&repo, &[path.as_str()]).await?;
                Ok(format!("Unstaged {path}"))
            },
            cx,
        );
    }

    fn action_stage_all(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let paths: Vec<String> = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.iter().map(|e| e.path.clone()).collect())
            .unwrap_or_default();
        if paths.is_empty() {
            return;
        }
        self.run_git_write_action(
            "Staging all changes...".to_string(),
            async move {
                let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
                ops::stage_files(&repo, &refs).await?;
                Ok(format!("Staged {} file(s)", refs.len()))
            },
            cx,
        );
    }

    fn action_unstage_all(&mut self, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let paths: Vec<String> = self
            .workbench
            .active_context()
            .map(|c| {
                c.status_entries
                    .iter()
                    .filter(|e| e.staged.is_some())
                    .map(|e| e.path.clone())
                    .collect()
            })
            .unwrap_or_default();
        if paths.is_empty() {
            return;
        }
        self.run_git_write_action(
            "Unstaging all changes...".to_string(),
            async move {
                let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
                ops::unstage_files(&repo, &refs).await?;
                Ok(format!("Unstaged {} file(s)", refs.len()))
            },
            cx,
        );
    }

    fn action_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repo = self.active_repo_path();
        let amend = self.amend_commit;
        let msg = self.commit_input.read(cx).value().to_string();
        if !amend && msg.trim().is_empty() {
            self.status_message = "Enter a commit message before committing".to_string();
            cx.notify();
            return;
        }
        let commit_input = self.commit_input.clone();
        self.status_message = if amend {
            "Amending last commit...".to_string()
        } else {
            "Creating commit...".to_string()
        };
        cx.notify();

        commit_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });

        self.run_git_write_action(
            self.status_message.clone(),
            async move {
                if amend {
                    let msg_opt = (!msg.trim().is_empty()).then_some(msg.as_str());
                    let out = ops::commit_amend(&repo, msg_opt).await?;
                    Ok(format!("Amended commit: {}", out.trim()))
                } else {
                    let out = ops::commit(&repo, &msg).await?;
                    Ok(format!("Committed: {}", out.trim()))
                }
            },
            cx,
        );
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        if key == "escape" && self.palette_open {
            self.palette_open = false;
            cx.notify();
            return;
        }
        if key == "f5" || (primary && key == "r") {
            self.reload_repo(cx);
            return;
        }
        if primary && !mods.shift && key == "k" {
            self.palette_open = !self.palette_open;
            cx.notify();
            return;
        }
        if primary && mods.shift && key == "k" {
            self.action_push(cx);
            return;
        }
        if primary && !mods.shift && key == "t" {
            self.action_pull(cx);
            return;
        }
        if primary && mods.shift && key == "t" {
            self.action_fetch(cx);
        }
    }

    fn execute_palette_command(&mut self, cmd: CommandId, cx: &mut Context<Self>) {
        self.palette_open = false;
        match cmd {
            CommandId::Fetch => self.action_fetch(cx),
            CommandId::Pull => self.action_pull(cx),
            CommandId::Push => self.action_push(cx),
            CommandId::Commit => {
                self.shell.active_left_panel = Some(ToolPanel::Commit);
                cx.notify();
            }
            CommandId::AmendCommit => {
                self.amend_commit = !self.amend_commit;
                self.shell.active_left_panel = Some(ToolPanel::Commit);
                cx.notify();
            }
            CommandId::BranchesPopup => {
                self.shell.active_left_panel = Some(ToolPanel::Branches);
                cx.notify();
            }
            CommandId::WorktreeSwitcher => {
                self.shell.active_left_panel = Some(ToolPanel::Worktrees);
                cx.notify();
            }
            CommandId::ToggleAgentsPanel => {
                self.shell.toggle_left_panel(ToolPanel::Agents);
                cx.notify();
            }
            CommandId::ToggleGitLogPlacement => {
                self.shell.toggle_git_log_placement();
                cx.notify();
            }
            CommandId::SearchEverywhere
            | CommandId::NextDiffChange
            | CommandId::PrevDiffChange
            | CommandId::OpenSettings => {
                self.status_message = format!("Executed command: {cmd:?}");
                cx.notify();
            }
        }
    }

    fn change_code(kind: Option<ChangeKind>) -> char {
        match kind {
            Some(ChangeKind::Added) => 'A',
            Some(ChangeKind::Modified) => 'M',
            Some(ChangeKind::Deleted) => 'D',
            Some(ChangeKind::Renamed) => 'R',
            Some(ChangeKind::Copied) => 'C',
            Some(ChangeKind::Untracked) => '?',
            Some(ChangeKind::Conflicted) => 'U',
            None => ' ',
        }
    }

    fn agent_state_label(state: AgentState) -> String {
        match state {
            AgentState::Blocked => translate("agent.state.blocked"),
            AgentState::Done => translate("agent.state.done"),
            AgentState::Working => translate("agent.state.working"),
            AgentState::Idle => translate("agent.state.idle"),
            AgentState::Unknown => translate("agent.state.unknown"),
        }
    }

    fn render_toolbar(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let branch_label = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "detached".to_string());
        let theme_label = match self.settings.theme_mode {
            IntUiMode::Dark => "Light",
            IntUiMode::Light => "Dark",
        };
        let locale_label = match self.settings.locale {
            AppLocale::En => "中文",
            AppLocale::ZhCn => "EN",
        };
        let dock_label = match self.shell.git_log_placement {
            GitLogPlacement::MainCenter => "Dock: Bottom",
            GitLogPlacement::BottomDock => "Dock: Center",
        };

        div()
            .h(px(TOOLBAR_HEIGHT_PX as f32))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(p.bg_panel))
            .border_b_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_color(rgb(p.text_primary))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(Label::new(translate("app.title"))),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .child(branch_label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("btn-fetch")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.action_fetch(cx)))
                            .child(translate("toolbar.fetch")),
                    )
                    .child(
                        div()
                            .id("btn-pull")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.action_pull(cx)))
                            .child(translate("toolbar.pull")),
                    )
                    .child(
                        div()
                            .id("btn-push")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.action_push(cx)))
                            .child(translate("toolbar.push")),
                    )
                    .child(
                        div()
                            .id("btn-stash")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.action_stash(cx)))
                            .child(translate("toolbar.stash")),
                    )
                    .child(
                        div()
                            .id("btn-refresh")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.accent_text))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.reload_repo(cx)))
                            .child(translate("toolbar.update_project")),
                    )
                    .child(
                        div()
                            .id("btn-auto-refresh")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(if self.auto_refresh_enabled {
                                p.bg_selected
                            } else {
                                p.bg_hover
                            }))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_refresh_enabled = !this.auto_refresh_enabled;
                                this.status_message = if this.auto_refresh_enabled {
                                    "Auto-refresh enabled".to_string()
                                } else {
                                    "Auto-refresh paused".to_string()
                                };
                                cx.notify();
                            }))
                            .child(translate("toolbar.auto_refresh")),
                    )
                    .child(
                        div()
                            .id("btn-palette")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.palette_open = !this.palette_open;
                                cx.notify();
                            }))
                            .child(translate("toolbar.palette")),
                    )
                    .child(
                        div()
                            .id("btn-dock")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shell.toggle_git_log_placement();
                                cx.notify();
                            }))
                            .child(dock_label),
                    )
                    .child(
                        div()
                            .id("btn-theme")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx)))
                            .child(theme_label),
                    )
                    .child(
                        div()
                            .id("btn-locale")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_locale(cx)))
                            .child(locale_label),
                    ),
            )
    }

    fn render_stripe(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let items = [
            (ToolPanel::Worktrees, "WT"),
            (ToolPanel::Branches, "BR"),
            (ToolPanel::Commit, "CM"),
            (ToolPanel::Agents, "AG"),
        ];
        let has_blocked = self.shell.status.blocked_agents > 0;
        div()
            .w(px(STRIPE_WIDTH_PX as f32))
            .h_full()
            .py_2()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .bg(rgb(p.bg_panel))
            .border_r_1()
            .border_color(rgb(p.border))
            .children(items.into_iter().map(|(panel, short)| {
                let active = self.shell.active_left_panel == Some(panel);
                let show_alert = panel == ToolPanel::Agents && has_blocked;
                div()
                    .id(SharedString::from(format!("stripe-{short}")))
                    .relative()
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .text_xs()
                    .cursor_pointer()
                    .bg(rgb(if active { p.accent } else { p.bg_hover }))
                    .text_color(rgb(if active {
                        p.accent_text
                    } else {
                        p.text_primary
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shell.toggle_left_panel(panel);
                        cx.notify();
                    }))
                    .child(short)
                    .when(show_alert, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(2.0))
                                .right(px(2.0))
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(p.agent_blocked)),
                        )
                    })
            }))
    }

    fn render_left_dock(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(panel) = self.shell.active_left_panel else {
            return div().into_any_element();
        };
        let title = match panel {
            ToolPanel::Worktrees => translate("panel.worktrees"),
            ToolPanel::Branches => translate("panel.branches"),
            ToolPanel::Commit => translate("panel.commit"),
            ToolPanel::Agents => translate("panel.agents"),
            _ => "Panel".to_string(),
        };
        let body = match panel {
            ToolPanel::Worktrees => self.render_worktrees_list(p, cx).into_any_element(),
            ToolPanel::Branches => self.render_branches_list(p, cx).into_any_element(),
            ToolPanel::Agents => self.render_agents_panel(p, cx).into_any_element(),
            _ => self.render_changes_list(p, cx).into_any_element(),
        };

        div()
            .w(px(self.shell.docks.left_width_px as f32))
            .h_full()
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .bg(rgb(p.bg_panel))
            .border_r_1()
            .border_color(rgb(p.border))
            .overflow_hidden()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text_secondary))
                    .child(title),
            )
            .child(
                div()
                    .id("left-dock-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_worktrees_list(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .pb_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.worktree_branch_input).cleanable(true)),
                            )
                            .child(
                                div()
                                    .id("btn-wt-create")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.accent))
                                    .text_color(rgb(p.accent_text))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.action_create_worktree(window, cx);
                                    }))
                                    .child(translate("worktree.create_btn")),
                            ),
                    )
                    .child(
                        div().flex().items_center().gap_1().child(
                            div()
                                .id("btn-wt-prune")
                                .px_2()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(rgb(p.bg_hover))
                                .text_color(rgb(p.text_primary))
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_prune_worktrees(cx);
                                }))
                                .child(translate("worktree.action.prune")),
                        ),
                    ),
            )
            .when_some(self.pending_remove_wt.as_ref(), |el, (path, guard)| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                el.child(
                    div()
                        .p_2()
                        .mb_1()
                        .rounded(px(4.0))
                        .bg(rgb(p.diff_del_bg))
                        .border_1()
                        .border_color(rgb(p.diff_del_fg))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(p.text_primary))
                                .child(format!(
                                    "{name}: {} dirty, locked: {}",
                                    guard.dirty_files, guard.is_locked
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id("btn-wt-force-confirm")
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(rgb(p.diff_del_fg))
                                        .text_color(rgb(p.accent_text))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.action_confirm_force_remove_worktree(cx);
                                        }))
                                        .child(translate("worktree.confirm_force")),
                                )
                                .child(
                                    div()
                                        .id("btn-wt-force-cancel")
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(rgb(p.bg_hover))
                                        .text_color(rgb(p.text_primary))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pending_remove_wt = None;
                                            cx.notify();
                                        }))
                                        .child(translate("worktree.cancel")),
                                ),
                        ),
                )
            })
            .children(
                self.workbench
                    .worktrees
                    .iter()
                    .enumerate()
                    .map(|(idx, wt)| {
                        let active = idx == self.workbench.active_worktree_idx;
                        let label = wt
                            .branch
                            .clone()
                            .unwrap_or_else(|| wt.head_oid.chars().take(7).collect());
                        let wt_path = wt.path.clone();
                        let wt_clone = wt.clone();
                        let locked = wt.is_locked;
                        let is_main = wt.is_main;
                        div()
                            .id(SharedString::from(format!("wt-{idx}")))
                            .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .rounded(px(4.0))
                            .text_xs()
                            .cursor_pointer()
                            .bg(rgb(if active { p.bg_selected } else { p.bg_panel }))
                            .text_color(rgb(p.text_primary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.workbench.switch_worktree(idx) {
                                    this.sync_status_bar();
                                    cx.notify();
                                }
                            }))
                            .child(div().flex_1().overflow_hidden().child(label))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child({
                                        let term_path = wt_path.clone();
                                        div()
                                            .id(SharedString::from(format!("wt-term-{idx}")))
                                            .px_1()
                                            .rounded(px(3.0))
                                            .bg(rgb(p.bg_hover))
                                            .text_color(rgb(p.text_secondary))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_open_worktree_terminal(
                                                    term_path.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(translate("worktree.open_terminal"))
                                    })
                                    .when(!is_main, |el| {
                                        let lock_path = wt_path.clone();
                                        let rm_wt = wt_clone.clone();
                                        el.child(
                                            div()
                                                .id(SharedString::from(format!("wt-lock-{idx}")))
                                                .px_1()
                                                .rounded(px(3.0))
                                                .bg(rgb(p.bg_hover))
                                                .text_color(rgb(p.text_secondary))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_toggle_lock_worktree(
                                                        lock_path.clone(),
                                                        locked,
                                                        cx,
                                                    );
                                                }))
                                                .child(if locked { "U" } else { "L" }),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("wt-rm-{idx}")))
                                                .px_1()
                                                .rounded(px(3.0))
                                                .bg(rgb(p.bg_hover))
                                                .text_color(rgb(p.diff_del_fg))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_request_remove_worktree(
                                                        rm_wt.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("×"),
                                        )
                                    })
                                    .child(div().text_color(rgb(p.text_secondary)).child(
                                        if wt.dirty_count > 0 {
                                            format!("{}*", wt.dirty_count)
                                        } else {
                                            String::new()
                                        },
                                    )),
                            )
                    }),
            )
    }

    fn render_branches_list(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().flex_col().gap_1().children(
            self.workbench
                .branches
                .iter()
                .take(40)
                .enumerate()
                .map(|(idx, b)| {
                    let branch_name = b.name.clone();
                    let active =
                        self.shell.status.active_branch.as_deref() == Some(b.name.as_str());
                    div()
                        .id(SharedString::from(format!("branch-{idx}")))
                        .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                        .px_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(4.0))
                        .text_xs()
                        .cursor_pointer()
                        .bg(rgb(if active { p.bg_selected } else { p.bg_panel }))
                        .text_color(rgb(p.text_primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_click_branch(branch_name.clone(), cx);
                        }))
                        .child(div().flex_1().overflow_hidden().child(b.name.clone()))
                        .child(
                            div()
                                .text_color(rgb(p.text_secondary))
                                .child(b.short_oid.clone()),
                        )
                }),
        )
    }

    fn render_changes_list(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);
        let amend_active = self.amend_commit;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .pb_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("btn-stage-all")
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.action_stage_all(cx)))
                            .child(translate("changes.stage_all")),
                    )
                    .child(
                        div()
                            .id("btn-unstage-all")
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.text_primary))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.action_unstage_all(cx)))
                            .child(translate("changes.unstage_all")),
                    )
                    .child(
                        div()
                            .id("btn-amend-toggle")
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(rgb(if amend_active { p.accent } else { p.bg_hover }))
                            .text_color(rgb(if amend_active {
                                p.accent_text
                            } else {
                                p.text_primary
                            }))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.amend_commit = !this.amend_commit;
                                cx.notify();
                            }))
                            .child(translate("changes.commit_amend")),
                    )
                    .child(
                        div()
                            .id("btn-commit-now")
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.accent_text))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_commit(window, cx);
                            }))
                            .child(translate("changes.commit_now")),
                    ),
            )
            .child(
                div()
                    .pb_1()
                    .child(Input::new(&self.commit_input).cleanable(true)),
            )
            .children(entries.iter().take(40).enumerate().map(|(idx, e)| {
                let path = e.path.clone();
                let stage_path = e.path.clone();
                let is_staged = e.staged.is_some();
                let selected = self.selected_file_path.as_deref() == Some(e.path.as_str());
                let badge = format!(
                    "{}{}",
                    Self::change_code(e.staged),
                    Self::change_code(e.unstaged)
                );
                div()
                    .id(SharedString::from(format!("change-{idx}")))
                    .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .rounded(px(4.0))
                    .text_xs()
                    .cursor_pointer()
                    .bg(rgb(if selected { p.bg_selected } else { p.bg_panel }))
                    .text_color(rgb(p.text_primary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_working_file(path.clone(), cx);
                    }))
                    .child(div().flex_1().overflow_hidden().child(e.path.clone()))
                    .child(div().text_color(rgb(p.text_secondary)).child(badge))
                    .child(
                        div()
                            .id(SharedString::from(format!("change-stage-{idx}")))
                            .px_1()
                            .rounded(px(3.0))
                            .bg(rgb(p.bg_hover))
                            .text_color(rgb(p.accent))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if is_staged {
                                    this.action_unstage_file(stage_path.clone(), cx);
                                } else {
                                    this.action_stage_file(stage_path.clone(), cx);
                                }
                            }))
                            .child(if is_staged { "-" } else { "+" }),
                    )
            }))
    }

    fn render_agents_panel(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let presets = [
            AgentPreset::ClaudeCode,
            AgentPreset::Codex,
            AgentPreset::GeminiCli,
            AgentPreset::OpenCode,
        ];
        let mut sorted_agents: Vec<&ManagedAgent> = self.workbench.agents.iter().collect();
        sorted_agents.sort_by_key(|a| a.state);

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(sorted_agents.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(rgb(p.text_secondary))
                                .child(translate("agents.no_sessions")),
                        )
                    })
                    .children(sorted_agents.into_iter().enumerate().map(|(idx, agent)| {
                        let id = agent.id.clone();
                        let selected = self.selected_agent_id.as_deref() == Some(agent.id.as_str());
                        let state_color = p.agent_color(agent.state);
                        div()
                            .id(SharedString::from(format!("agent-row-{idx}")))
                            .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .rounded(px(4.0))
                            .text_xs()
                            .cursor_pointer()
                            .bg(rgb(if selected { p.bg_selected } else { p.bg_hover }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_agent_id = Some(id.clone());
                                this.right_pane_mode = RightPaneMode::AgentLogs;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded_full()
                                            .bg(rgb(state_color)),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(p.text_primary))
                                            .child(agent.spec.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(rgb(state_color))
                                    .child(Self::agent_state_label(agent.state)),
                            )
                    })),
            )
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.text_secondary))
                            .child(translate("agents.presets")),
                    )
                    .children(presets.into_iter().enumerate().map(|(idx, preset)| {
                        div()
                            .id(SharedString::from(format!("preset-{idx}")))
                            .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_hover))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.register_agent_preset(preset, cx);
                            }))
                            .child(
                                div()
                                    .text_color(rgb(p.text_primary))
                                    .child(preset.display_name()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(p.accent))
                                    .child(translate("agents.register_preset")),
                            )
                    })),
            )
    }

    fn render_dag_graph_cell(
        layout: DagRowLayout,
        row_index: usize,
        p: Palette,
    ) -> impl IntoElement {
        let max_lane = layout
            .edges
            .iter()
            .map(|e| e.from_lane.max(e.to_lane))
            .fold(layout.lane, usize::max)
            .min(MAX_RENDER_LANES - 1);
        let width_px = ((max_lane + 1) as f32 * LANE_SPACING_PX) + 12.0;

        div().w(px(width_px)).h_full().flex_shrink_0().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let lane_x = |lane: usize| -> Pixels {
                        bounds.origin.x
                            + px(8.0 + (lane.min(MAX_RENDER_LANES - 1) as f32) * LANE_SPACING_PX)
                    };
                    let top_y = bounds.origin.y;
                    let mid_y = bounds.origin.y + bounds.size.height * 0.5;
                    let bot_y = bounds.origin.y + bounds.size.height;
                    let node_x = lane_x(layout.lane);
                    let node_color = rgb(p.graph_lanes[layout.color_index % p.graph_lanes.len()]);

                    // Incoming rail from the row above for non-root commits
                    if row_index > 0 {
                        let mut incoming = PathBuilder::stroke(px(1.75));
                        incoming.move_to(point(node_x, top_y));
                        incoming.line_to(point(node_x, mid_y));
                        if let Ok(path) = incoming.build() {
                            window.paint_path(path, node_color);
                        }
                    }

                    // Outgoing edges (straight or cubic Bezier merge/branch connectors)
                    for edge in &layout.edges {
                        let from_x = lane_x(edge.from_lane);
                        let to_x = lane_x(edge.to_lane);
                        let edge_color = rgb(p.graph_lanes[edge.color_index % p.graph_lanes.len()]);
                        let mut builder = PathBuilder::stroke(px(1.75));
                        builder.move_to(point(from_x, mid_y));
                        match edge.kind {
                            EdgeKind::Straight => {
                                builder.line_to(point(to_x, bot_y));
                            }
                            EdgeKind::MergeIn | EdgeKind::BranchOut => {
                                let ctrl_a = point(from_x, mid_y + (bot_y - mid_y) * 0.55);
                                let ctrl_b = point(to_x, mid_y + (bot_y - mid_y) * 0.45);
                                builder.cubic_bezier_to(point(to_x, bot_y), ctrl_a, ctrl_b);
                            }
                        }
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, edge_color);
                        }
                    }

                    // Commit node dot (slightly larger for merge commits)
                    let radius = if layout.is_merge { px(4.5) } else { px(3.5) };
                    let diameter = radius * 2.0;
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(node_x - radius, mid_y - radius),
                                size(diameter, diameter),
                            ),
                            node_color,
                        )
                        .corner_radii(Corners::all(radius)),
                    );
                },
            )
            .size_full(),
        )
    }

    fn render_commit_log(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self
            .workbench
            .commits
            .iter()
            .zip(self.workbench.dag_layout.iter())
            .take(80)
            .enumerate()
            .map(|(idx, (commit, layout))| {
                let short_oid: String = commit.oid.chars().take(7).collect();
                let oid = commit.oid.clone();
                let summary = commit.summary.clone();
                let selected = self.selected_commit_oid.as_deref() == Some(commit.oid.as_str());
                div()
                    .id(SharedString::from(format!("commit-row-{idx}")))
                    .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                    .w_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .cursor_pointer()
                    .bg(rgb(if selected { p.bg_selected } else { p.bg_window }))
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_commit(oid.clone(), summary.clone(), cx);
                    }))
                    .child(Self::render_dag_graph_cell(layout.clone(), idx, p))
                    .child(
                        div()
                            .w(px(62.0))
                            .flex_shrink_0()
                            .text_color(rgb(p.text_secondary))
                            .child(short_oid),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_color(rgb(p.text_primary))
                            .child(commit.summary.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(p.text_secondary))
                            .child(commit.author.clone()),
                    )
            });

        div()
            .id("commit-log-scroll")
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg_window))
            .border_r_1()
            .border_color(rgb(p.border))
            .overflow_y_scroll()
            .children(rows)
    }

    fn render_right_pane(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        match self.right_pane_mode {
            RightPaneMode::Diff => self.render_diff_pane(p, cx).into_any_element(),
            RightPaneMode::AgentLogs => self.render_agent_log_pane(p, cx).into_any_element(),
            RightPaneMode::Merge => self.render_merge_pane(p, cx).into_any_element(),
        }
    }

    fn render_diff_pane(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let subtitle = match &self.diff_source {
            DiffSource::None => String::new(),
            DiffSource::WorkingFile { path, .. } => path.clone(),
            DiffSource::Commit { oid, summary } => {
                let short: String = oid.chars().take(7).collect();
                format!("{short} · {summary}")
            }
        };
        let lang_badge = match &self.diff_source {
            DiffSource::WorkingFile {
                path, new_bytes, ..
            } => {
                let first_line = std::str::from_utf8(new_bytes)
                    .ok()
                    .and_then(|s| s.lines().next());
                Some(detect_language(Path::new(path), first_line).display_name())
            }
            _ => None,
        };
        let unified_active = self.diff_view_mode == DiffViewMode::Unified;
        let ws_active = self.diff_options.ignore_whitespace;

        let body = match &self.diff_content {
            DiffContent::Empty => div()
                .p_3()
                .text_xs()
                .text_color(rgb(p.text_secondary))
                .child(translate("diff.empty"))
                .into_any_element(),
            DiffContent::Binary => div()
                .p_3()
                .text_xs()
                .text_color(rgb(p.text_secondary))
                .child(translate("diff.binary_file"))
                .into_any_element(),
            DiffContent::LfsPointer => div()
                .p_3()
                .text_xs()
                .text_color(rgb(p.text_secondary))
                .child(translate("diff.lfs_pointer"))
                .into_any_element(),
            DiffContent::Hunks(hunks) => match self.diff_view_mode {
                DiffViewMode::Unified => self.render_unified_hunks(hunks, p, cx).into_any_element(),
                DiffViewMode::SideBySide => self
                    .render_side_by_side_hunks(hunks, p, cx)
                    .into_any_element(),
            },
        };

        div()
            .w(px(460.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg_window))
            .overflow_hidden()
            .child(
                div()
                    .h(px(34.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .bg(rgb(p.bg_panel))
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.text_primary))
                                    .child(translate("diff.title")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.text_secondary))
                                    .overflow_hidden()
                                    .child(subtitle),
                            )
                            .when_some(lang_badge, |el, lang| {
                                el.child(
                                    div()
                                        .px_1()
                                        .rounded(px(3.0))
                                        .bg(rgb(p.bg_hover))
                                        .text_xs()
                                        .text_color(rgb(p.text_secondary))
                                        .child(lang),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn-diff-unified")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(rgb(if unified_active { p.accent } else { p.bg_hover }))
                                    .text_color(rgb(if unified_active {
                                        p.accent_text
                                    } else {
                                        p.text_primary
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.diff_view_mode = DiffViewMode::Unified;
                                        cx.notify();
                                    }))
                                    .child(translate("diff.unified")),
                            )
                            .child(
                                div()
                                    .id("btn-diff-sbs")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(rgb(if !unified_active {
                                        p.accent
                                    } else {
                                        p.bg_hover
                                    }))
                                    .text_color(rgb(if !unified_active {
                                        p.accent_text
                                    } else {
                                        p.text_primary
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.diff_view_mode = DiffViewMode::SideBySide;
                                        cx.notify();
                                    }))
                                    .child(translate("diff.side_by_side")),
                            )
                            .child(
                                div()
                                    .id("btn-diff-ws")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(rgb(if ws_active { p.accent } else { p.bg_hover }))
                                    .text_color(rgb(if ws_active {
                                        p.accent_text
                                    } else {
                                        p.text_primary
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.diff_options.ignore_whitespace =
                                            !this.diff_options.ignore_whitespace;
                                        this.recompute_working_diff();
                                        cx.notify();
                                    }))
                                    .child(translate("diff.ignore_ws")),
                            ),
                    ),
            )
            .child(
                div()
                    .id("diff-body-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            )
    }

    fn render_unified_hunks(
        &self,
        hunks: &[DiffHunk],
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let working_file_path = match &self.diff_source {
            DiffSource::WorkingFile { path, .. } => Some(path.clone()),
            _ => None,
        };
        let mut rendered = Vec::new();
        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if rendered.len() >= MAX_DIFF_LINES {
                break;
            }
            let hunk_clone = hunk.clone();
            let header = div()
                .px_2()
                .py_0p5()
                .bg(rgb(p.bg_panel))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .text_color(rgb(p.text_secondary))
                .child(format!(
                    "@@ -{},{} +{},{} @@",
                    hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
                ))
                .when_some(working_file_path.clone(), |el, file_path| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("btn-stage-hunk-u-{hunk_idx}")))
                            .px_1()
                            .rounded(px(3.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.accent_text))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_stage_hunk(file_path.clone(), hunk_clone.clone(), cx);
                            }))
                            .child(translate("diff.stage_hunk")),
                    )
                });
            rendered.push(header);
            for (kind, text) in &hunk.lines {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let (prefix, bg, fg) = match kind {
                    DiffLineKind::Added => ('+', p.diff_add_bg, p.diff_add_fg),
                    DiffLineKind::Removed => ('-', p.diff_del_bg, p.diff_del_fg),
                    DiffLineKind::Context | DiffLineKind::Padding => {
                        (' ', p.bg_window, p.text_primary)
                    }
                };
                rendered.push(
                    div()
                        .px_2()
                        .bg(rgb(bg))
                        .text_xs()
                        .text_color(rgb(fg))
                        .child(format!("{prefix}{text}")),
                );
            }
        }
        div().flex().flex_col().children(rendered)
    }

    fn render_side_by_side_hunks(
        &self,
        hunks: &[DiffHunk],
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let working_file_path = match &self.diff_source {
            DiffSource::WorkingFile { path, .. } => Some(path.clone()),
            _ => None,
        };
        let mut rendered = Vec::new();
        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if rendered.len() >= MAX_DIFF_LINES {
                break;
            }
            let hunk_clone = hunk.clone();
            let header = div()
                .px_2()
                .py_0p5()
                .bg(rgb(p.bg_panel))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .text_color(rgb(p.text_secondary))
                .child(format!(
                    "@@ -{},{} +{},{} @@",
                    hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
                ))
                .when_some(working_file_path.clone(), |el, file_path| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("btn-stage-hunk-s-{hunk_idx}")))
                            .px_1()
                            .rounded(px(3.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.accent_text))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_stage_hunk(file_path.clone(), hunk_clone.clone(), cx);
                            }))
                            .child(translate("diff.stage_hunk")),
                    )
                });
            rendered.push(header);
            for row in build_side_by_side_rows(hunk) {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let (l_bg, l_fg) = match row.left_kind {
                    DiffLineKind::Removed => (p.diff_del_bg, p.diff_del_fg),
                    DiffLineKind::Padding => (p.bg_panel, p.text_secondary),
                    _ => (p.bg_window, p.text_primary),
                };
                let (r_bg, r_fg) = match row.right_kind {
                    DiffLineKind::Added => (p.diff_add_bg, p.diff_add_fg),
                    DiffLineKind::Padding => (p.bg_panel, p.text_secondary),
                    _ => (p.bg_window, p.text_primary),
                };
                let l_num = row
                    .left_line_no
                    .map(|n| format!("{n:>3} "))
                    .unwrap_or_else(|| "    ".to_string());
                let r_num = row
                    .right_line_no
                    .map(|n| format!("{n:>3} "))
                    .unwrap_or_else(|| "    ".to_string());
                rendered.push(
                    div()
                        .w_full()
                        .flex()
                        .text_xs()
                        .child(
                            div()
                                .flex_1()
                                .px_1()
                                .bg(rgb(l_bg))
                                .text_color(rgb(l_fg))
                                .overflow_hidden()
                                .border_r_1()
                                .border_color(rgb(p.border))
                                .child(format!("{l_num}{}", row.left_text)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .px_1()
                                .bg(rgb(r_bg))
                                .text_color(rgb(r_fg))
                                .overflow_hidden()
                                .child(format!("{r_num}{}", row.right_text)),
                        ),
                );
            }
        }
        div().flex().flex_col().children(rendered)
    }

    fn render_merge_pane(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((file_path, session)) = self.active_merge.as_ref() else {
            return div()
                .w(px(460.0))
                .h_full()
                .p_3()
                .bg(rgb(p.bg_window))
                .text_xs()
                .text_color(rgb(p.text_secondary))
                .child(translate("diff.empty"))
                .into_any_element();
        };
        let remaining = session.remaining_conflicts();
        let file_label = file_path.clone();

        div()
            .w(px(460.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg_window))
            .overflow_hidden()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .bg(rgb(p.bg_panel))
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(p.text_primary))
                                            .child(translate("merge.title")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(p.text_secondary))
                                            .overflow_hidden()
                                            .child(file_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(if remaining > 0 {
                                        p.diff_del_fg
                                    } else {
                                        p.diff_add_fg
                                    }))
                                    .child(format!("{}: {remaining}", translate("merge.remaining"))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn-merge-auto")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_hover))
                                    .text_color(rgb(p.text_primary))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some((_, sess)) = this.active_merge.as_mut() {
                                            let n = sess.apply_all_non_conflicting();
                                            this.status_message =
                                                format!("Auto-resolved {n} non-conflicting chunks");
                                            cx.notify();
                                        }
                                    }))
                                    .child(translate("merge.apply_non_conflicting")),
                            )
                            .child(
                                div()
                                    .id("btn-merge-undo")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_hover))
                                    .text_color(rgb(p.text_primary))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some((_, sess)) = this.active_merge.as_mut() {
                                            sess.undo();
                                            cx.notify();
                                        }
                                    }))
                                    .child(translate("merge.undo")),
                            )
                            .child(
                                div()
                                    .id("btn-merge-redo")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_hover))
                                    .text_color(rgb(p.text_primary))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some((_, sess)) = this.active_merge.as_mut() {
                                            sess.redo();
                                            cx.notify();
                                        }
                                    }))
                                    .child(translate("merge.redo")),
                            )
                            .child(
                                div()
                                    .id("btn-merge-save")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(if remaining == 0 {
                                        p.accent
                                    } else {
                                        p.bg_hover
                                    }))
                                    .text_color(rgb(if remaining == 0 {
                                        p.accent_text
                                    } else {
                                        p.text_secondary
                                    }))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_save_merge_result(cx);
                                    }))
                                    .child(translate("merge.save_resolved")),
                            )
                            .child(
                                div()
                                    .id("btn-merge-to-diff")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_hover))
                                    .text_color(rgb(p.text_secondary))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.right_pane_mode = RightPaneMode::Diff;
                                        cx.notify();
                                    }))
                                    .child(translate("diff.title")),
                            ),
                    ),
            )
            .child(
                div()
                    .id("merge-chunks-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(session.chunks.iter().map(|chunk| {
                        let cid = chunk.id;
                        let is_conflict = chunk.conflict_type == ConflictType::TrueConflict
                            || chunk.left != chunk.right;
                        let res_label = match chunk.resolution {
                            Resolution::Unresolved => "Unresolved",
                            Resolution::AcceptLeft => "Left",
                            Resolution::AcceptRight => "Right",
                            Resolution::AcceptBothLeftFirst => "Both",
                            Resolution::AcceptBothRightFirst => "Both (R+L)",
                            Resolution::Ignored => "Ignored",
                            Resolution::ManualEdit => "Manual",
                        };
                        let border_col = if chunk.resolution == Resolution::Unresolved && is_conflict
                        {
                            p.diff_del_fg
                        } else {
                            p.border
                        };
                        div()
                            .p_2()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_panel))
                            .border_1()
                            .border_color(rgb(border_col))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_xs()
                                    .child(
                                        div()
                                            .text_color(rgb(p.text_secondary))
                                            .child(format!("#{cid} · {res_label}")),
                                    )
                                    .when(is_conflict, |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "btn-m-left-{cid}"
                                                        )))
                                                        .px_1()
                                                        .rounded(px(3.0))
                                                        .bg(rgb(p.bg_hover))
                                                        .text_color(rgb(p.text_primary))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some((_, sess)) =
                                                                    this.active_merge.as_mut()
                                                                {
                                                                    sess.resolve_chunk(
                                                                        cid,
                                                                        Resolution::AcceptLeft,
                                                                    );
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(translate("merge.accept_left")),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "btn-m-right-{cid}"
                                                        )))
                                                        .px_1()
                                                        .rounded(px(3.0))
                                                        .bg(rgb(p.bg_hover))
                                                        .text_color(rgb(p.text_primary))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some((_, sess)) =
                                                                    this.active_merge.as_mut()
                                                                {
                                                                    sess.resolve_chunk(
                                                                        cid,
                                                                        Resolution::AcceptRight,
                                                                    );
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(translate("merge.accept_right")),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "btn-m-both-{cid}"
                                                        )))
                                                        .px_1()
                                                        .rounded(px(3.0))
                                                        .bg(rgb(p.bg_hover))
                                                        .text_color(rgb(p.text_primary))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some((_, sess)) =
                                                                    this.active_merge.as_mut()
                                                                {
                                                                    sess.resolve_chunk(
                                                                        cid,
                                                                        Resolution::AcceptBothLeftFirst,
                                                                    );
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(translate("merge.accept_both")),
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap_1()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex_1()
                                            .p_1()
                                            .rounded(px(3.0))
                                            .bg(rgb(p.diff_del_bg))
                                            .text_color(rgb(p.text_primary))
                                            .overflow_hidden()
                                            .child(chunk.left.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .p_1()
                                            .rounded(px(3.0))
                                            .bg(rgb(p.diff_add_bg))
                                            .text_color(rgb(p.text_primary))
                                            .overflow_hidden()
                                            .child(chunk.right.clone()),
                                    ),
                            )
                    })),
            )
            .into_any_element()
    }

    fn render_agent_log_pane(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_agent = self
            .selected_agent_id
            .as_deref()
            .and_then(|id| self.workbench.agents.iter().find(|a| a.id == id));

        let selected_id = selected_agent.map(|a| a.id.clone());
        let is_running = selected_id
            .as_deref()
            .is_some_and(|id| self.agent_handles.contains_key(id));

        let header_title = selected_agent
            .map(|a| format!("{} ({})", a.spec.name, a.spec.program))
            .unwrap_or_else(|| translate("panel.agents"));

        let log_lines: Vec<String> = selected_agent
            .map(|a| a.logs.snapshot())
            .unwrap_or_default();

        div()
            .w(px(460.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg_window))
            .overflow_hidden()
            .child(
                div()
                    .h(px(34.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .bg(rgb(p.bg_panel))
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.text_primary))
                            .overflow_hidden()
                            .child(header_title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when_some(selected_id.clone(), |el, aid| {
                                if is_running {
                                    el.child(
                                        div()
                                            .id("btn-agent-stop")
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .bg(rgb(p.diff_del_fg))
                                            .text_color(rgb(p.accent_text))
                                            .text_xs()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_stop_agent(aid.clone(), cx);
                                            }))
                                            .child(translate("agent.action.stop")),
                                    )
                                } else {
                                    el.child(
                                        div()
                                            .id("btn-agent-start")
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .bg(rgb(p.accent))
                                            .text_color(rgb(p.accent_text))
                                            .text_xs()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_start_agent(aid.clone(), cx);
                                            }))
                                            .child(translate("agent.action.start")),
                                    )
                                }
                            })
                            .child(
                                div()
                                    .id("btn-back-diff")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_hover))
                                    .text_color(rgb(p.text_primary))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.right_pane_mode = RightPaneMode::Diff;
                                        cx.notify();
                                    }))
                                    .child(translate("agent.action.open_diff")),
                            ),
                    ),
            )
            .child(
                div()
                    .id("agent-log-scroll")
                    .flex_1()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .overflow_y_scroll()
                    .children(
                        log_lines.into_iter().map(|line| {
                            div().text_xs().text_color(rgb(p.text_primary)).child(line)
                        }),
                    ),
            )
            .when_some(selected_id, |el, aid| {
                el.child(
                    div()
                        .p_2()
                        .flex()
                        .items_center()
                        .gap_1()
                        .bg(rgb(p.bg_panel))
                        .border_t_1()
                        .border_color(rgb(p.border))
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.agent_input).cleanable(true)),
                        )
                        .child(
                            div()
                                .id("btn-agent-send")
                                .px_2()
                                .py_1()
                                .rounded(px(4.0))
                                .bg(rgb(p.accent))
                                .text_color(rgb(p.accent_text))
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.action_send_agent_input(aid.clone(), window, cx);
                                }))
                                .child(translate("agent.action.send")),
                        ),
                )
            })
    }

    fn render_command_palette(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let platform = Self::current_platform();
        let commands = filter_commands(&self.palette_query);
        div()
            .absolute()
            .top(px(56.0))
            .left(px(0.0))
            .right(px(0.0))
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(440.0))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(6.0))
                    .bg(rgb(p.bg_panel))
                    .border_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.text_primary))
                                    .child(translate("palette.title")),
                            )
                            .child(
                                div()
                                    .id("btn-palette-close")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_hover))
                                    .text_color(rgb(p.text_secondary))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.palette_open = false;
                                        cx.notify();
                                    }))
                                    .child(translate("palette.close")),
                            ),
                    )
                    .child(Input::new(&self.palette_input).cleanable(true))
                    .child(
                        div()
                            .id("palette-list-scroll")
                            .max_h(px(320.0))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .overflow_y_scroll()
                            .children(commands.into_iter().enumerate().map(|(idx, kb)| {
                                let cmd = kb.command;
                                let shortcut = shortcut_for(cmd, platform).unwrap_or("");
                                div()
                                    .id(SharedString::from(format!("palette-cmd-{idx}")))
                                    .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_window))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.execute_palette_command(cmd, cx);
                                    }))
                                    .child(div().text_color(rgb(p.text_primary)).child(kb.label))
                                    .child(div().text_color(rgb(p.text_secondary)).child(shortcut))
                            })),
                    ),
            )
    }

    fn render_status_bar(&self, p: Palette) -> impl IntoElement {
        div()
            .h(px(STATUS_BAR_HEIGHT_PX as f32))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .bg(rgb(p.bg_panel))
            .border_t_1()
            .border_color(rgb(p.border))
            .text_color(rgb(p.text_secondary))
            .child(self.status_message.clone())
            .child(format!(
                "WT: {} | Dirty: {} | Agents B:{} D:{} | {}",
                self.shell.status.worktree_count,
                self.shell.status.dirty_files,
                self.shell.status.blocked_agents,
                self.shell.status.done_agents,
                format_args!(
                    "{}x{}",
                    self.state.window_bounds.width, self.state.window_bounds.height
                )
            ))
    }
}

impl Render for GraftWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_mode(self.settings.theme_mode);
        div()
            .id("graft-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key_down(ev, window, cx);
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg_window))
            .text_color(rgb(p.text_primary))
            .child(self.render_toolbar(p, cx))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .child(self.render_stripe(p, cx))
                    .child(self.render_left_dock(p, cx))
                    .child(self.render_commit_log(p, cx))
                    .child(self.render_right_pane(p, cx)),
            )
            .child(self.render_status_bar(p))
            .when(self.palette_open, |el| {
                el.child(self.render_command_palette(p, cx))
            })
    }
}

pub fn run_gui(repo_root: &Path, settings_path: PathBuf, settings: AppSettings, state: AppState) {
    let repo = repo_root.to_path_buf();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(
                    px(state.window_bounds.width as f32),
                    px(state.window_bounds.height as f32),
                ),
                cx,
            ))),
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            let repo = repo.clone();
            let settings_path = settings_path.clone();
            let settings = settings.clone();
            let state = state.clone();
            cx.new(|cx| GraftWindow::new(repo, settings_path, settings, state, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
