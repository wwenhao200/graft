// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::config::{AppSettings, AppState, save_json_atomic};
use gpui_kit::component::label::Label;
use gpui_kit::*;
use graft_agent_manager::summarize_agents;
use graft_git_core::pool::GitReadPool;
use graft_i18n::AppLocale;
use graft_theme_intui::{GitThemeExt, IntUiMode};
use graft_ui_shell::{
    GitLogPlacement, ROW_HEIGHT_DEFAULT_PX, STATUS_BAR_HEIGHT_PX, STRIPE_WIDTH_PX, ShellState,
    TOOLBAR_HEIGHT_PX, ToolPanel,
};
use graft_views::WorkbenchState;
use std::path::{Path, PathBuf};

fn hex_to_rgb(hex: &str) -> u32 {
    let cleaned = hex.trim().trim_start_matches('#');
    u32::from_str_radix(cleaned, 16).unwrap_or(0x1E1F22)
}

#[derive(Debug, Clone, Copy)]
struct Palette {
    bg_window: u32,
    bg_panel: u32,
    bg_hover: u32,
    border: u32,
    text_primary: u32,
    text_secondary: u32,
    accent: u32,
    accent_text: u32,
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
                border: 0x3C3F41,
                text_primary: 0xBCBEC4,
                text_secondary: 0x868A91,
                accent: 0x3574F0,
                accent_text: 0xFFFFFF,
                graph_lanes: lanes,
            },
            IntUiMode::Light => Self {
                bg_window: 0xF7F8FA,
                bg_panel: 0xFFFFFF,
                bg_hover: 0xEBECF0,
                border: 0xD3D5DB,
                text_primary: 0x080808,
                text_secondary: 0x6C707E,
                accent: 0x3574F0,
                accent_text: 0xFFFFFF,
                graph_lanes: lanes,
            },
        }
    }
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
}

impl GraftWindow {
    pub fn new(
        repo_root: PathBuf,
        settings_path: PathBuf,
        settings: AppSettings,
        state: AppState,
        cx: &mut Context<Self>,
    ) -> Self {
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
        };
        window.reload_repo(cx);
        window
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
                            .child(Label::new("Graft")),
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
                            .id("btn-refresh")
                            .px_2()
                            .py_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.accent_text))
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.reload_repo(cx)))
                            .child("Refresh"),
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
        ];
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
                div()
                    .id(SharedString::from(format!("stripe-{short}")))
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
            }))
    }

    fn render_left_dock(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(panel) = self.shell.active_left_panel else {
            return div().into_any_element();
        };
        let title = match panel {
            ToolPanel::Worktrees => "Worktrees",
            ToolPanel::Branches => "Branches",
            ToolPanel::Commit => "Changes",
            _ => "Panel",
        };
        let body = match panel {
            ToolPanel::Worktrees => div()
                .flex()
                .flex_col()
                .gap_1()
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
                            div()
                                .id(SharedString::from(format!("wt-{idx}")))
                                .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                                .px_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .rounded(px(4.0))
                                .text_xs()
                                .cursor_pointer()
                                .bg(rgb(if active { p.bg_hover } else { p.bg_panel }))
                                .text_color(rgb(p.text_primary))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.workbench.switch_worktree(idx) {
                                        this.sync_status_bar();
                                        cx.notify();
                                    }
                                }))
                                .child(label)
                                .child(div().text_color(rgb(p.text_secondary)).child(
                                    if wt.dirty_count > 0 {
                                        format!("{}*", wt.dirty_count)
                                    } else {
                                        String::new()
                                    },
                                ))
                        }),
                )
                .into_any_element(),
            ToolPanel::Branches => div()
                .flex()
                .flex_col()
                .gap_1()
                .children(self.workbench.branches.iter().take(40).map(|b| {
                    div()
                        .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                        .px_2()
                        .flex()
                        .items_center()
                        .text_xs()
                        .text_color(rgb(p.text_primary))
                        .child(b.name.clone())
                }))
                .into_any_element(),
            _ => {
                let entries = self
                    .workbench
                    .active_context()
                    .map(|c| c.status_entries.as_slice())
                    .unwrap_or(&[]);
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(entries.iter().take(40).map(|e| {
                        div()
                            .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                            .px_2()
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(rgb(p.text_primary))
                            .child(e.path.clone())
                    }))
                    .into_any_element()
            }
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
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text_secondary))
                    .child(title),
            )
            .child(body)
            .into_any_element()
    }

    fn render_commit_log(&self, p: Palette) -> impl IntoElement {
        let rows = self
            .workbench
            .commits
            .iter()
            .zip(self.workbench.dag_layout.iter())
            .take(80)
            .map(|(commit, layout)| {
                let lane_color = p.graph_lanes[layout.color_index % p.graph_lanes.len()];
                let indent = (layout.lane.min(6) * 12) as f32;
                let short_oid: String = commit.oid.chars().take(7).collect();
                div()
                    .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                    .w_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div().w(px(indent + 10.0)).flex().items_center().child(
                            div()
                                .ml(px(indent))
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded_full()
                                .bg(rgb(lane_color)),
                        ),
                    )
                    .child(
                        div()
                            .w(px(64.0))
                            .text_color(rgb(p.text_secondary))
                            .child(short_oid),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(p.text_primary))
                            .child(commit.summary.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.text_secondary))
                            .child(commit.author.clone()),
                    )
            });

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg_window))
            .overflow_hidden()
            .children(rows)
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
                    .child(self.render_commit_log(p)),
            )
            .child(self.render_status_bar(p))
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
        gpui_kit::open_window(options, cx, move |_window, cx| {
            let repo = repo.clone();
            let settings_path = settings_path.clone();
            let settings = settings.clone();
            let state = state.clone();
            cx.new(|cx| GraftWindow::new(repo, settings_path, settings, state, cx))
        })
        .detach_and_log_err(cx);
    });
}
