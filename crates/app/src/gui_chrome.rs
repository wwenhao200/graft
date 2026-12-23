// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0
//
// 1:1 IntelliJ New UI (Int UI) chrome & primary views, aligned with
// JetBrains/intellij-community `expUI_dark.theme.json` / `expUI_light.theme.json`
// and `INT_UI_DESIGN.md`.

use super::*;
use std::collections::HashMap;

impl GraftWindow {
    pub(super) fn render_toolbar(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let repo_name = self
            .repo_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("graft")
            .to_string();
        let branch_label = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "detached".to_string());
        let theme_icon = match self.settings.theme_mode {
            IntUiMode::Dark => "icons/ui/sun.svg",
            IntUiMode::Light => "icons/ui/moon.svg",
        };
        let locale_label = match self.settings.locale {
            AppLocale::En => "中文",
            AppLocale::ZhCn => "EN",
        };
        let sep = || div().w(px(1.0)).h(px(16.0)).mx_1().bg(rgb(p.bg_pressed));

        div()
            .h(px(TOOLBAR_HEIGHT_PX as f32))
            .w_full()
            .px_2()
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
                    .gap_1()
                    .child(
                        div()
                            .id("toolbar-repo-pill")
                            .h(px(28.0))
                            .px_2()
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shell.toggle_left_panel(ToolPanel::Worktrees);
                                cx.notify();
                            }))
                            .child(
                                svg()
                                    .path("icons/app-icon.svg")
                                    .size(px(18.0))
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.text_primary))
                                    .child(repo_name),
                            ),
                    )
                    .child(
                        div()
                            .id("toolbar-branch-pill")
                            .h(px(28.0))
                            .px_2()
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shell.toggle_left_panel(ToolPanel::Branches);
                                cx.notify();
                            }))
                            .child(icon_svg("icons/ui/branch.svg", 14.0, p.icon_default))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(rgb(p.text_primary))
                                    .child(branch_label),
                            )
                            .child(icon_svg("icons/ui/chevron-down.svg", 12.0, p.text_muted)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .child(
                        div()
                            .id("btn-fetch")
                            .h(px(28.0))
                            .px_2()
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| this.action_fetch(cx)))
                            .child(icon_svg("icons/ui/fetch.svg", 15.0, p.icon_default))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(p.text_secondary))
                                    .child(translate("toolbar.fetch")),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-pull")
                            .h(px(28.0))
                            .px_2()
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| this.action_pull(cx)))
                            .child(icon_svg("icons/ui/pull.svg", 15.0, p.accent))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(p.text_secondary))
                                    .child(translate("toolbar.pull")),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-push")
                            .h(px(28.0))
                            .px_2()
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| this.action_push(cx)))
                            .child(icon_svg("icons/ui/push.svg", 15.0, p.diff_add_fg))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(p.text_secondary))
                                    .child(translate("toolbar.push")),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-stash")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| this.action_stash(cx)))
                            .child(icon_svg("icons/ui/stash.svg", 15.0, p.icon_default)),
                    )
                    .child(
                        div()
                            .id("btn-refresh")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| this.reload_repo(cx)))
                            .child(icon_svg("icons/ui/refresh.svg", 15.0, p.icon_default)),
                    )
                    .child(sep())
                    .child(
                        div()
                            .id("btn-auto-refresh")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(self.auto_refresh_enabled, |el| {
                                el.bg(rgb(p.badge_branch_bg))
                            })
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_refresh_enabled = !this.auto_refresh_enabled;
                                this.status_message = if this.auto_refresh_enabled {
                                    "Auto-refresh enabled".to_string()
                                } else {
                                    "Auto-refresh paused".to_string()
                                };
                                cx.notify();
                            }))
                            .child(icon_svg(
                                "icons/ui/auto.svg",
                                15.0,
                                if self.auto_refresh_enabled {
                                    p.accent
                                } else {
                                    p.icon_default
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("btn-dock")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shell.toggle_git_log_placement();
                                cx.notify();
                            }))
                            .child(icon_svg("icons/ui/dock.svg", 15.0, p.icon_default)),
                    )
                    .child(
                        div()
                            .id("btn-palette")
                            .h(px(26.0))
                            .px_2()
                            .ml_1()
                            .rounded(px(4.0))
                            .bg(rgb(p.bg_window))
                            .border_1()
                            .border_color(rgb(p.border_control))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .hover(move |s| s.border_color(rgb(p.accent)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.palette_open = !this.palette_open;
                                cx.notify();
                            }))
                            .child(icon_svg("icons/ui/search.svg", 13.0, p.text_muted))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(p.text_muted))
                                    .child(translate("toolbar.palette")),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .rounded(px(3.0))
                                    .bg(rgb(p.bg_panel))
                                    .text_size(px(11.0))
                                    .text_color(rgb(p.text_muted))
                                    .child("Ctrl+K"),
                            ),
                    )
                    .child(sep())
                    .child(
                        div()
                            .id("btn-theme")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx)))
                            .child(icon_svg(theme_icon, 15.0, p.icon_default)),
                    )
                    .child(
                        div()
                            .id("btn-locale")
                            .h(px(28.0))
                            .px_1p5()
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_locale(cx)))
                            .child(icon_svg("icons/ui/globe.svg", 14.0, p.icon_default))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(p.text_secondary))
                                    .child(locale_label),
                            ),
                    ),
            )
    }

    pub(super) fn render_stripe(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let items = [
            (ToolPanel::Worktrees, "wt", "icons/ui/worktree.svg"),
            (ToolPanel::Branches, "br", "icons/ui/branch.svg"),
            (ToolPanel::Commit, "cm", "icons/ui/commit.svg"),
            (ToolPanel::Agents, "ag", "icons/ui/agent.svg"),
        ];
        let has_blocked = self.shell.status.blocked_agents > 0;
        div()
            .w(px(STRIPE_WIDTH_PX as f32))
            .h_full()
            .py_1p5()
            .flex()
            .flex_col()
            .items_center()
            .gap_1p5()
            .bg(rgb(p.bg_panel))
            .border_r_1()
            .border_color(rgb(p.border))
            .children(items.into_iter().map(|(panel, short, icon_path)| {
                let active = self.shell.active_left_panel == Some(panel);
                let show_alert = panel == ToolPanel::Agents && has_blocked;
                div()
                    .id(SharedString::from(format!("stripe-{short}")))
                    .relative()
                    .w(px(32.0))
                    .h(px(32.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(active, |el| el.bg(rgb(p.accent)))
                    .when(!active, |el| {
                        el.hover(move |s| s.bg(rgb(p.bg_hover)))
                            .active(move |s| s.bg(rgb(p.bg_pressed)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shell.toggle_left_panel(panel);
                        cx.notify();
                    }))
                    .child(icon_svg(
                        icon_path,
                        16.0,
                        if active {
                            p.accent_text
                        } else {
                            p.icon_default
                        },
                    ))
                    .when(show_alert, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(4.0))
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(p.agent_blocked)),
                        )
                    })
            }))
    }

    pub(super) fn render_left_dock(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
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
            .flex()
            .flex_col()
            .bg(rgb(p.bg_panel))
            .border_r_1()
            .border_color(rgb(p.border))
            .overflow_hidden()
            .child(
                div()
                    .h(px(34.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(p.border_subtle))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.text_primary))
                            .child(title),
                    ),
            )
            .child(
                div()
                    .id("left-dock-scroll")
                    .flex_1()
                    .p_2()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    pub(super) fn render_commit_log(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut refs_by_oid: HashMap<String, Vec<(String, bool)>> = HashMap::new();
        let active_branch = self.shell.status.active_branch.as_deref();
        for b in &self.workbench.branches {
            if !b.short_oid.is_empty() {
                let is_head = active_branch == Some(b.name.as_str());
                refs_by_oid
                    .entry(b.short_oid.chars().take(7).collect())
                    .or_default()
                    .push((b.name.clone(), is_head));
            }
        }
        for wt in &self.workbench.worktrees {
            if let Some(branch) = wt.branch.as_ref()
                && !wt.head_oid.is_empty()
            {
                let short: String = wt.head_oid.chars().take(7).collect();
                let entry = refs_by_oid.entry(short).or_default();
                if !entry.iter().any(|(name, _)| name == branch) {
                    entry.push((branch.clone(), wt.is_main));
                }
            }
        }

        let rows = self
            .workbench
            .commits
            .iter()
            .zip(self.workbench.dag_layout.iter())
            .take(100)
            .enumerate()
            .map(|(idx, (commit, layout))| {
                let short_oid: String = commit.oid.chars().take(7).collect();
                let oid = commit.oid.clone();
                let summary = commit.summary.clone();
                let selected = self.selected_commit_oid.as_deref() == Some(commit.oid.as_str());
                let badges = refs_by_oid
                    .get(short_oid.as_str())
                    .cloned()
                    .unwrap_or_default();

                div()
                    .id(SharedString::from(format!("commit-row-{idx}")))
                    .h(px(ROW_HEIGHT_DEFAULT_PX as f32))
                    .w_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(rgb(p.bg_selected)))
                    .when(!selected, |el| el.hover(move |s| s.bg(rgb(p.bg_panel))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_commit(oid.clone(), summary.clone(), cx);
                    }))
                    .child(Self::render_dag_graph_cell(layout.clone(), idx, p))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .overflow_hidden()
                            .children(badges.into_iter().take(2).map(|(name, is_head)| {
                                let (bg, fg) = if is_head {
                                    (p.badge_head_bg, p.badge_head_fg)
                                } else {
                                    (p.badge_branch_bg, p.badge_branch_fg)
                                };
                                div()
                                    .h(px(18.0))
                                    .px_1p5()
                                    .rounded(px(3.0))
                                    .bg(rgb(bg))
                                    .border_1()
                                    .border_color(rgb(fg))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(icon_svg("icons/ui/branch.svg", 11.0, fg))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(fg))
                                            .child(name),
                                    )
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .text_size(px(13.0))
                                    .text_color(rgb(p.text_primary))
                                    .child(commit.summary.clone()),
                            ),
                    )
                    .child(
                        div()
                            .w(px(110.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .text_size(px(12.0))
                            .text_color(rgb(p.text_secondary))
                            .child(commit.author.clone()),
                    )
                    .child(
                        div()
                            .w(px(62.0))
                            .flex_shrink_0()
                            .font_family(MONO_FONT)
                            .text_size(px(12.0))
                            .text_color(rgb(p.text_muted))
                            .child(short_oid),
                    )
            });

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(p.bg_window))
            .border_r_1()
            .border_color(rgb(p.border))
            .overflow_hidden()
            .child(
                div()
                    .h(px(26.0))
                    .w_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .bg(rgb(p.bg_panel))
                    .border_b_1()
                    .border_color(rgb(p.border_subtle))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(p.text_muted))
                    .child(div().flex_1().child("Commit Message"))
                    .child(div().w(px(110.0)).flex_shrink_0().child("Author"))
                    .child(div().w(px(62.0)).flex_shrink_0().child("Hash")),
            )
            .child(
                div()
                    .id("commit-log-scroll")
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(rows),
            )
    }

    pub(super) fn render_diff_pane(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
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
                .p_4()
                .text_size(px(13.0))
                .text_color(rgb(p.text_muted))
                .child(translate("diff.empty"))
                .into_any_element(),
            DiffContent::Binary => div()
                .p_4()
                .text_size(px(13.0))
                .text_color(rgb(p.text_muted))
                .child(translate("diff.binary_file"))
                .into_any_element(),
            DiffContent::LfsPointer => div()
                .p_4()
                .text_size(px(13.0))
                .text_color(rgb(p.text_muted))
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
            .w(px(480.0))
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
                    .border_color(rgb(p.border_subtle))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .overflow_hidden()
                            .child(icon_svg("icons/ui/file.svg", 14.0, p.icon_default))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.text_primary))
                                    .overflow_hidden()
                                    .child(if subtitle.is_empty() {
                                        translate("diff.title")
                                    } else {
                                        subtitle
                                    }),
                            )
                            .when_some(lang_badge, |el, lang| {
                                el.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(3.0))
                                        .bg(rgb(p.bg_hover))
                                        .text_size(px(11.0))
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
                                    .flex()
                                    .items_center()
                                    .p_0p5()
                                    .rounded(px(4.0))
                                    .bg(rgb(p.bg_window))
                                    .border_1()
                                    .border_color(rgb(p.border_subtle))
                                    .child(
                                        div()
                                            .id("btn-diff-unified")
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(3.0))
                                            .text_size(px(11.0))
                                            .cursor_pointer()
                                            .when(unified_active, |el| {
                                                el.bg(rgb(p.bg_selected))
                                                    .text_color(rgb(p.text_primary))
                                            })
                                            .when(!unified_active, |el| {
                                                el.text_color(rgb(p.text_secondary))
                                                    .hover(move |s| s.bg(rgb(p.bg_hover)))
                                            })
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
                                            .rounded(px(3.0))
                                            .text_size(px(11.0))
                                            .cursor_pointer()
                                            .when(!unified_active, |el| {
                                                el.bg(rgb(p.bg_selected))
                                                    .text_color(rgb(p.text_primary))
                                            })
                                            .when(unified_active, |el| {
                                                el.text_color(rgb(p.text_secondary))
                                                    .hover(move |s| s.bg(rgb(p.bg_hover)))
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.diff_view_mode = DiffViewMode::SideBySide;
                                                cx.notify();
                                            }))
                                            .child(translate("diff.side_by_side")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-diff-ws")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .text_size(px(11.0))
                                    .cursor_pointer()
                                    .when(ws_active, |el| {
                                        el.bg(rgb(p.accent)).text_color(rgb(p.accent_text))
                                    })
                                    .when(!ws_active, |el| {
                                        el.text_color(rgb(p.text_secondary))
                                            .hover(move |s| s.bg(rgb(p.bg_hover)))
                                    })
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

    pub(super) fn render_unified_hunks(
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
                .h(px(24.0))
                .px_2()
                .bg(rgb(p.bg_panel))
                .border_y_1()
                .border_color(rgb(p.border_subtle))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .font_family(MONO_FONT)
                .text_size(px(12.0))
                .text_color(rgb(p.text_muted))
                .child(format!(
                    "@@ -{},{} +{},{} @@",
                    hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
                ))
                .when_some(working_file_path.clone(), |el, file_path| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("btn-stage-hunk-u-{hunk_idx}")))
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.accent_text))
                            .font_family(UI_FONT)
                            .text_size(px(11.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.accent_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_stage_hunk(file_path.clone(), hunk_clone.clone(), cx);
                            }))
                            .child(translate("diff.stage_hunk")),
                    )
                });
            rendered.push(header);
            let mut old_ln = hunk.old_start;
            let mut new_ln = hunk.new_start;
            for (kind, text) in &hunk.lines {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let (prefix, bg, fg, line_label) = match kind {
                    DiffLineKind::Added => {
                        let lbl = format!("{new_ln:>4}");
                        new_ln += 1;
                        ('+', p.diff_add_bg, p.diff_add_fg, lbl)
                    }
                    DiffLineKind::Removed => {
                        let lbl = format!("{old_ln:>4}");
                        old_ln += 1;
                        ('-', p.diff_del_bg, p.diff_del_fg, lbl)
                    }
                    DiffLineKind::Context | DiffLineKind::Padding => {
                        let lbl = format!("{new_ln:>4}");
                        old_ln += 1;
                        new_ln += 1;
                        (' ', p.bg_window, p.text_primary, lbl)
                    }
                };
                rendered.push(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .font_family(MONO_FONT)
                        .text_size(px(12.5))
                        .bg(rgb(bg))
                        .child(
                            div()
                                .w(px(42.0))
                                .pr_2()
                                .flex_shrink_0()
                                .bg(rgb(p.bg_panel))
                                .border_r_1()
                                .border_color(rgb(p.border_subtle))
                                .text_color(rgb(p.text_muted))
                                .child(line_label),
                        )
                        .child(
                            div()
                                .w(px(16.0))
                                .pl_1()
                                .flex_shrink_0()
                                .text_color(rgb(fg))
                                .child(prefix.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .text_color(rgb(p.text_primary))
                                .child(text.clone()),
                        ),
                );
            }
        }
        div().flex().flex_col().children(rendered)
    }

    pub(super) fn render_side_by_side_hunks(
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
                .h(px(24.0))
                .px_2()
                .bg(rgb(p.bg_panel))
                .border_y_1()
                .border_color(rgb(p.border_subtle))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .font_family(MONO_FONT)
                .text_size(px(12.0))
                .text_color(rgb(p.text_muted))
                .child(format!(
                    "@@ -{},{} +{},{} @@",
                    hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
                ))
                .when_some(working_file_path.clone(), |el, file_path| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("btn-stage-hunk-s-{hunk_idx}")))
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(rgb(p.accent))
                            .text_color(rgb(p.accent_text))
                            .font_family(UI_FONT)
                            .text_size(px(11.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.accent_hover)))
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
                let l_bg = match row.left_kind {
                    DiffLineKind::Removed => p.diff_del_bg,
                    DiffLineKind::Padding => p.bg_panel,
                    _ => p.bg_window,
                };
                let r_bg = match row.right_kind {
                    DiffLineKind::Added => p.diff_add_bg,
                    DiffLineKind::Padding => p.bg_panel,
                    _ => p.bg_window,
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
                        .font_family(MONO_FONT)
                        .text_size(px(12.5))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .bg(rgb(l_bg))
                                .overflow_hidden()
                                .border_r_1()
                                .border_color(rgb(p.border_subtle))
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .flex_shrink_0()
                                        .bg(rgb(p.bg_panel))
                                        .text_color(rgb(p.text_muted))
                                        .child(l_num),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .px_1()
                                        .overflow_hidden()
                                        .text_color(rgb(p.text_primary))
                                        .child(row.left_text),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .bg(rgb(r_bg))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .flex_shrink_0()
                                        .bg(rgb(p.bg_panel))
                                        .text_color(rgb(p.text_muted))
                                        .child(r_num),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .px_1()
                                        .overflow_hidden()
                                        .text_color(rgb(p.text_primary))
                                        .child(row.right_text),
                                ),
                        ),
                );
            }
        }
        div().flex().flex_col().children(rendered)
    }

    pub(super) fn render_status_bar(&self, p: Palette) -> impl IntoElement {
        let branch = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "detached".to_string());
        let wt_name = self
            .active_repo_path()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("repo")
            .to_string();

        div()
            .h(px(STATUS_BAR_HEIGHT_PX as f32))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(12.0))
            .bg(rgb(p.bg_panel))
            .border_t_1()
            .border_color(rgb(p.border_subtle))
            .text_color(rgb(p.text_secondary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .child(icon_svg("icons/ui/worktree.svg", 13.0, p.text_muted))
                    .child(div().text_color(rgb(p.text_primary)).child(wt_name))
                    .child(div().text_color(rgb(p.text_muted)).child("·"))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_color(rgb(p.text_secondary))
                            .child(self.status_message.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(icon_svg("icons/ui/branch.svg", 12.0, p.text_muted))
                            .child(branch),
                    )
                    .child(format!("WT {}", self.shell.status.worktree_count))
                    .child(format!("Dirty {}", self.shell.status.dirty_files))
                    .when(
                        self.shell.status.blocked_agents > 0 || self.shell.status.done_agents > 0,
                        |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded_full()
                                            .bg(rgb(p.agent_blocked)),
                                    )
                                    .child(format!("{}", self.shell.status.blocked_agents))
                                    .child(
                                        div()
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded_full()
                                            .bg(rgb(p.agent_done)),
                                    )
                                    .child(format!("{}", self.shell.status.done_agents)),
                            )
                        },
                    )
                    .child(div().text_color(rgb(p.text_muted)).child("UTF-8 · LF")),
            )
    }
}
