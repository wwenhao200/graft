// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::changes::split_file_dir_name;
use crate::workbench::{DiffSource, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_ui_shell::components::{IconSize, IntIconButton, IntUiPalette};
use graft_ui_shell::{
    ActivePane, BottomPanel, RightPanel, STATUS_BAR_HEIGHT_PX, STRIPE_WIDTH_PX, ToolPanel,
};

/// Ordered top-cluster tool panels on the left 40px IntelliJ Islands stripe.
pub(crate) const LEFT_STRIPE_TOP_PANELS: [ToolPanel; 5] = [
    ToolPanel::Branches,
    ToolPanel::Project,
    ToolPanel::Commit,
    ToolPanel::Worktrees,
    ToolPanel::Agents,
];

impl GraftWindow {
    /// Left 40px IntelliJ Islands Tool Window Stripe:
    /// Top cluster (`Branches`, `Project`, `Commit`, `Worktrees`, `Agents`) + centered `16×1px`
    /// divider + bottom-anchored Git dock triggers (`Console`, `Reflog`, `Git Log`).
    pub(crate) fn render_left_stripe(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let top_items = LEFT_STRIPE_TOP_PANELS.map(|panel| match panel {
            ToolPanel::Branches => (
                panel,
                "br",
                "icons/ui/stripe/branch_20x20.svg",
                translate("panel.branches"),
                false,
                t.accent,
            ),
            ToolPanel::Project => (
                panel,
                "proj",
                "icons/ui/stripe/project_20x20.svg",
                translate("panel.project"),
                false,
                t.accent,
            ),
            ToolPanel::Commit => (
                panel,
                "cm",
                "icons/ui/stripe/commit_20x20.svg",
                translate("panel.commit"),
                self.shell.status.dirty_files > 0,
                t.accent,
            ),
            ToolPanel::Worktrees => (
                panel,
                "wt",
                "icons/ui/stripe/worktree_20x20.svg",
                translate("panel.worktrees"),
                false,
                t.accent,
            ),
            ToolPanel::Agents => (
                panel,
                "ag",
                "icons/ui/stripe/agent_20x20.svg",
                translate("panel.agents"),
                self.shell.status.blocked_agents > 0,
                t.agent_blocked,
            ),
            ToolPanel::GitLog | ToolPanel::Console | ToolPanel::Reflog => {
                unreachable!("LEFT_STRIPE_TOP_PANELS only contains left-stripe panels")
            }
        });

        let bottom_open = self.shell.active_bottom_panel.is_some();
        let bottom_focused = matches!(self.shell.active_pane, ActivePane::BottomDock(_));
        let bottom_btn = IntIconButton::new(
            "stripe-bottom-console",
            "icons/ui/stripe/console_20x20.svg",
            p,
        )
        .stripe_style()
        .active(bottom_open && bottom_focused)
        .selected_inactive(bottom_open && !bottom_focused)
        .tooltip(translate("panel.console"))
        .on_click(cx.listener(|this, _, _, cx| {
            if this.shell.active_bottom_panel.is_some() {
                this.shell.active_bottom_panel = None;
            } else {
                this.shell.toggle_bottom_panel(BottomPanel::Console);
            }
            cx.notify();
        }));

        let build_left_btn = |(panel, short, icon_path, tip, has_dot, dot_col): (
            ToolPanel,
            &'static str,
            &'static str,
            String,
            bool,
            u32,
        )| {
            let is_open = self.shell.active_left_panel == Some(panel);
            let is_focused = self.shell.active_pane == ActivePane::LeftDock(panel);
            let mut btn = IntIconButton::new(format!("stripe-left-{short}"), icon_path, p)
                .stripe_style()
                .active(is_open && is_focused)
                .selected_inactive(is_open && !is_focused)
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shell.toggle_left_panel(panel);
                    if this.shell.active_left_panel == Some(ToolPanel::Project) {
                        this.ensure_project_dir_loaded_async(String::new(), cx);
                    } else if this.shell.active_left_panel == Some(ToolPanel::Branches) {
                        this.load_tags(cx);
                        this.load_submodules(cx);
                    }
                    cx.notify();
                }));
            if has_dot {
                btn = btn.badge_dot(dot_col);
            }
            btn
        };

        div()
            .w(p.s(STRIPE_WIDTH_PX as f32))
            .h_full()
            .py(p.s(6.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(p.s(5.0))
            .bg(rgb(t.island_frame_bg))
            .flex_shrink_0()
            .children(top_items.into_iter().map(build_left_btn))
            .child(div().flex_1())
            .child(
                div()
                    .w(p.s(16.0))
                    .h(px(1.0))
                    .my(p.s(2.0))
                    .bg(rgb(t.stripe_separator)),
            )
            .child(bottom_btn)
            .into_any_element()
    }

    /// Right 40px IntelliJ Islands Tool Window Stripe (`Diff`, `Agent Logs`).
    pub(crate) fn render_right_stripe(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let panels = self.shell.right_stripe_panels();

        div()
            .w(p.s(STRIPE_WIDTH_PX as f32))
            .h_full()
            .py(p.s(6.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(p.s(5.0))
            .bg(rgb(t.island_frame_bg))
            .flex_shrink_0()
            .children(panels.into_iter().map(|panel| {
                let (short, icon_path, tip, has_dot, dot_col) = match panel {
                    RightPanel::Diff => (
                        "diff",
                        "icons/ui/stripe/diff_20x20.svg",
                        translate("panel.diff"),
                        false,
                        t.accent,
                    ),
                    RightPanel::AgentLogs => (
                        "logs",
                        "icons/ui/stripe/terminal_20x20.svg",
                        translate("panel.agent_logs"),
                        self.shell.status.blocked_agents > 0,
                        t.agent_blocked,
                    ),
                };
                let is_open = self.shell.active_right_panel == Some(panel);
                let is_focused = self.shell.active_pane == ActivePane::RightDock(panel);
                let mut btn = IntIconButton::new(format!("stripe-right-{short}"), icon_path, p)
                    .stripe_style()
                    .active(is_open && is_focused)
                    .selected_inactive(is_open && !is_focused)
                    .tooltip(tip)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shell.toggle_right_panel(panel);
                        cx.notify();
                    }));
                if has_dot {
                    btn = btn.badge_dot(dot_col);
                }
                btn
            }))
            .into_any_element()
    }

    /// Seamless 26px IntelliJ Islands Status Bar with interactive breadcrumb,
    /// inline sync progress track, and calm hover-pill widgets.
    pub(crate) fn render_status_bar(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement {
        let t = p.tokens;
        let has_repo = self.has_valid_repo;
        let is_busy = self.is_loading || self.shell.status.is_syncing;
        let branch = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "detached".to_string());
        let wt_name = if has_repo {
            self.active_repo_path()
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("repo")
                .to_string()
        } else {
            translate("project.no_repo")
        };
        let active_file_crumb = if has_repo {
            match &self.diff_data.source {
                DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                    let (fname, _) = split_file_dir_name(path);
                    Some(fname.to_string())
                }
                DiffSource::None => None,
            }
        } else {
            None
        };

        div()
            .h(p.s(STATUS_BAR_HEIGHT_PX as f32))
            .w_full()
            .px(p.s(10.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(12.0))
            .text_size(p.font(12.0))
            .bg(rgb(t.island_frame_bg))
            .text_color(rgb(t.text_secondary))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .min_w_0()
                    .overflow_hidden()
                    .child(if has_repo {
                        div()
                            .id("status-repo-crumb")
                            .px(p.s(5.0))
                            .py(px(1.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .gap(p.s(5.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_project_picker(cx);
                            }))
                            .child(p.icon("icons/ui/worktree.svg", IconSize::Xs, t.text_muted))
                            .child(
                                div()
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(wt_name),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .id("status-open-repo")
                            .px(p.s(5.0))
                            .py(px(1.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .gap(p.s(5.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prompt_open_repository(cx);
                            }))
                            .child(p.icon("icons/ui/plus.svg", IconSize::Xs, t.accent))
                            .child(
                                div()
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(wt_name),
                            )
                            .into_any_element()
                    })
                    .when_some(active_file_crumb, |el, fname| {
                        el.child(div().text_color(rgb(t.text_muted)).child("›"))
                            .child(p.icon("icons/ui/file.svg", IconSize::Xs, t.git_modified))
                            .child(
                                div()
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(fname),
                            )
                    })
                    .when(
                        has_repo || self.status_message != translate("project.no_repo"),
                        |el| {
                            el.child(div().px(p.s(2.0)).text_color(rgb(t.text_muted)).child("·"))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(rgb(t.text_muted))
                                        .child(self.status_message.clone()),
                                )
                        },
                    )
                    .when(is_busy, |el| {
                        el.child(
                            div()
                                .w(p.s(96.0))
                                .h(p.s(3.0))
                                .ml(p.s(4.0))
                                .rounded_full()
                                .bg(rgb(t.hover_surface))
                                .overflow_hidden()
                                .flex_shrink_0()
                                .child(
                                    div().w(p.s(44.0)).h_full().rounded_full().bg(rgb(t.accent)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(4.0))
                    .flex_shrink_0()
                    .when_some(
                        match &self.update_state {
                            crate::workbench::AppUpdateState::Available { version, .. } => Some((
                                "status-update-pill",
                                translate("updater.pill_available").replace("{version}", version),
                                t.accent,
                                true,
                                false,
                            )),
                            crate::workbench::AppUpdateState::Downloading { version } => Some((
                                "status-update-downloading-pill",
                                translate("updater.pill_downloading").replace("{version}", version),
                                t.text_muted,
                                false,
                                false,
                            )),
                            crate::workbench::AppUpdateState::Downloaded { version, .. } => Some((
                                "status-update-install-pill",
                                translate("updater.pill_install").replace("{version}", version),
                                t.git_added,
                                false,
                                true,
                            )),
                            _ => None,
                        },
                        |el, (id, label, color, can_download, can_open)| {
                            el.child(
                                div()
                                    .id(id)
                                    .px(p.s(6.0))
                                    .py(px(1.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(4.0))
                                    .text_color(rgb(color))
                                    .when(can_download || can_open, |s| {
                                        s.cursor_pointer()
                                            .hover(move |h| h.bg(rgb(t.hover_surface)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if can_download {
                                                    this.download_available_update(cx);
                                                } else if can_open {
                                                    this.open_downloaded_update(cx);
                                                }
                                            }))
                                    })
                                    .child(p.icon("icons/ui/refresh.svg", IconSize::Xs, color))
                                    .child(label),
                            )
                            .child(div().w(px(1.0)).h(p.s(11.0)).bg(rgb(t.hairline_border)))
                        },
                    )
                    .when(has_repo, |el| {
                        el.child(
                            div()
                                .id("status-branch-trigger")
                                .px(p.s(6.0))
                                .py(px(1.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .gap(p.s(4.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_branch_picker(window, cx);
                                }))
                                .child(p.icon(
                                    "icons/ui/branch.svg",
                                    IconSize::Xs,
                                    t.ref_local_icon,
                                ))
                                .child(div().text_color(rgb(t.text_primary)).child(branch)),
                        )
                        .child(div().w(px(1.0)).h(p.s(11.0)).bg(rgb(t.hairline_border)))
                        .child(
                            div()
                                .id("status-worktrees-pill")
                                .px(p.s(5.0))
                                .py(px(1.0))
                                .rounded(p.s(4.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shell.active_left_panel = Some(ToolPanel::Worktrees);
                                    this.shell.set_active_pane(ActivePane::LeftDock(
                                        ToolPanel::Worktrees,
                                    ));
                                    cx.notify();
                                }))
                                .child(format!(
                                    "{} {}",
                                    translate("status.worktrees_short"),
                                    self.shell.status.worktree_count
                                )),
                        )
                        .child(
                            div()
                                .id("status-dirty-pill")
                                .px(p.s(5.0))
                                .py(px(1.0))
                                .rounded(p.s(4.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shell.active_left_panel = Some(ToolPanel::Commit);
                                    this.shell
                                        .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
                                    cx.notify();
                                }))
                                .text_color(rgb(if self.shell.status.dirty_files > 0 {
                                    t.git_modified
                                } else {
                                    t.text_muted
                                }))
                                .child(format!(
                                    "{} {}",
                                    translate("status.dirty_short"),
                                    self.shell.status.dirty_files
                                )),
                        )
                        .child(div().w(px(1.0)).h(p.s(11.0)).bg(rgb(t.hairline_border)))
                        .when(
                            self.settings.telemetry.local_diagnostics_enabled
                                && self.settings.telemetry.show_health_indicator,
                            |el| {
                                let (has_unclean_exit, severe_freezes) =
                                    graft_observability::health_badge_state();
                                let alert_label = if has_unclean_exit {
                                    Some(translate("diagnostics.pill_unclean"))
                                } else if severe_freezes > 0 {
                                    Some(translate("diagnostics.pill_freeze"))
                                } else {
                                    None
                                };
                                el.when_some(alert_label, |el, label| {
                                    el.child(
                                        div()
                                            .id("status-diagnostics-pill")
                                            .px(p.s(6.0))
                                            .py(px(1.0))
                                            .rounded(p.s(4.0))
                                            .cursor_pointer()
                                            .text_color(rgb(t.git_modified))
                                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_diagnostics(cx);
                                            }))
                                            .child(label),
                                    )
                                })
                            },
                        )
                        .child(div().px(p.s(4.0)).text_color(rgb(t.text_muted)).child("LF"))
                        .child(
                            div()
                                .px(p.s(4.0))
                                .text_color(rgb(t.text_muted))
                                .child("UTF-8"),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::LEFT_STRIPE_TOP_PANELS;
    use graft_ui_shell::ToolPanel;

    #[core::prelude::v1::test]
    fn left_stripe_places_branches_first() {
        assert_eq!(
            LEFT_STRIPE_TOP_PANELS,
            [
                ToolPanel::Branches,
                ToolPanel::Project,
                ToolPanel::Commit,
                ToolPanel::Worktrees,
                ToolPanel::Agents,
            ]
        );
    }
}
