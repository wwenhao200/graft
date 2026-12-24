// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::component::TitleBar;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::{AppLocale, translate};
use graft_theme_intui::IntUiMode;
use graft_ui_shell::components::{
    BranchPillKind, IntBadge, IntBranchPill, IntButton, IntButtonVariant, IntIconButton,
    IntListRow, IntPopoverCard, IntUiPalette, IntWorktreeBadge, icon_svg,
};
use graft_ui_shell::keymap::speed_search_matches;
use graft_ui_shell::{ActivePane, GitLogPlacement, TOOLBAR_HEIGHT_PX, ToolPanel};

impl GraftWindow {
    /// Merged IntelliJ New UI client-side TitleBar + 38px Main Toolbar.
    pub(crate) fn render_toolbar(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement {
        let t = p.tokens;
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
        let wt_count = self.shell.status.worktree_count;
        let theme_icon = match self.settings.theme_mode {
            IntUiMode::Dark => "icons/ui/sun.svg",
            IntUiMode::Light => "icons/ui/moon.svg",
        };
        let locale_label = match self.settings.locale {
            AppLocale::En => "中文",
            AppLocale::ZhCn => "EN",
        };
        let sep = || {
            div()
                .w(px(1.0))
                .h(px(16.0))
                .mx(px(4.0))
                .bg(rgb(t.stripe_separator))
        };
        let picker_active = self.branch_picker_open;
        let bottom_dock_active = self.shell.git_log_placement == GitLogPlacement::BottomDock;
        let search_tip = format!(
            "{} ({})",
            translate("toolbar.palette"),
            if cfg!(target_os = "macos") {
                "⇧⇧ / ⌘⇧A"
            } else {
                "Shift+Shift / Ctrl+Shift+A"
            }
        );

        TitleBar::new()
            .h(px(TOOLBAR_HEIGHT_PX as f32))
            .bg(rgb(t.toolbar_bg))
            .border_b_1()
            .border_color(rgb(t.hairline_border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        // Left: Official IntelliJ New UI Project Widget + Branch/Worktree Widget + Compact VCS Icon Group
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            // Project Widget
                            .child(
                                div()
                                    .id("toolbar-project-widget")
                                    .h(px(28.0))
                                    .px(px(7.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(7.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .active(move |s| s.bg(rgb(t.pressed_surface)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_branch_picker(window, cx);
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
                                            .text_color(rgb(t.text_bright))
                                            .child(repo_name),
                                    ),
                            )
                            // VCS Branch & Worktree Widget
                            .child(
                                div()
                                    .id("toolbar-repo-picker")
                                    .h(px(28.0))
                                    .px(px(7.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .cursor_pointer()
                                    .when(picker_active, |el| {
                                        el.bg(rgb(t.selected_active))
                                            .border_1()
                                            .border_color(rgb(t.focus_ring))
                                    })
                                    .when(!picker_active, |el| {
                                        el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .active(move |s| s.bg(rgb(t.pressed_surface)))
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_branch_picker(window, cx);
                                    }))
                                    .child(icon_svg("icons/ui/branch.svg", 14.0, t.ref_local_icon))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(t.text_primary))
                                            .child(branch_label),
                                    )
                                    .when(wt_count > 1, |el| {
                                        el.child(IntBadge::colored(
                                            format!("{wt_count} WT"),
                                            t.badge_worktree_bg,
                                            t.badge_worktree_fg,
                                        ))
                                    })
                                    .child(icon_svg(
                                        "icons/ui/chevron-down.svg",
                                        12.0,
                                        t.text_muted,
                                    )),
                            )
                            .child(sep())
                            // Official IntelliJ New UI compact VCS icon actions (Update / Commit / Push / Fetch / Stash / Refresh)
                            .child(
                                IntIconButton::new("btn-pull", "icons/ui/pull.svg", p)
                                    .icon_color(t.accent)
                                    .tooltip(translate("toolbar.update_project"))
                                    .on_click(cx.listener(|this, _, _, cx| this.action_pull(cx))),
                            )
                            .child(
                                IntIconButton::new("btn-commit-focus", "icons/ui/commit.svg", p)
                                    .icon_color(t.git_added)
                                    .tooltip(translate("toolbar.commit"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.shell.active_left_panel = Some(ToolPanel::Commit);
                                        this.shell.set_active_pane(ActivePane::LeftDock(
                                            ToolPanel::Commit,
                                        ));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IntIconButton::new("btn-push", "icons/ui/push.svg", p)
                                    .icon_color(t.git_added)
                                    .tooltip(translate("toolbar.push"))
                                    .on_click(cx.listener(|this, _, _, cx| this.action_push(cx))),
                            )
                            .child(
                                IntIconButton::new("btn-fetch", "icons/ui/fetch.svg", p)
                                    .tooltip(translate("toolbar.fetch"))
                                    .on_click(cx.listener(|this, _, _, cx| this.action_fetch(cx))),
                            )
                            .child(
                                IntIconButton::new("btn-stash", "icons/ui/stash.svg", p)
                                    .tooltip(translate("toolbar.stash"))
                                    .on_click(cx.listener(|this, _, _, cx| this.action_stash(cx))),
                            )
                            .child(
                                IntIconButton::new("btn-refresh", "icons/ui/refresh.svg", p)
                                    .tooltip(translate("toolbar.refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| this.reload_repo(cx))),
                            ),
                    )
                    .child(
                        // Right: Calm IntelliJ New UI utility cluster (Layout, Search Everywhere, Theme, Locale, Settings)
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(
                                IntIconButton::new("btn-dock", "icons/ui/dock.svg", p)
                                    .active(bottom_dock_active)
                                    .tooltip(translate("toolbar.toggle_dock"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_git_log_placement(cx);
                                    })),
                            )
                            .child(
                                IntIconButton::new("btn-palette", "icons/ui/search.svg", p)
                                    .active(self.palette_open)
                                    .tooltip(search_tip)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_palette(window, cx);
                                    })),
                            )
                            .child(sep())
                            .child(
                                IntIconButton::new("btn-theme", theme_icon, p)
                                    .tooltip(translate("toolbar.theme_toggle"))
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
                            )
                            .child(
                                IntButton::new("btn-locale", locale_label, p)
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .icon("icons/ui/globe.svg")
                                    .tooltip(translate("toolbar.locale_toggle"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_locale(window, cx);
                                    })),
                            )
                            .child(
                                IntIconButton::new("btn-settings", "icons/ui/settings.svg", p)
                                    .active(self.settings_open)
                                    .tooltip(translate("toolbar.settings"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_settings(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Floating searchable Worktrees & Branches Popover anchored below the toolbar selector.
    pub(crate) fn render_branch_picker_popover(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let q = self.branch_picker_query.trim();
        let active_branch = self.shell.status.active_branch.as_deref();
        let grouped = self.workbench.grouped_branches();

        let filtered_wts: Vec<_> = self
            .workbench
            .worktrees
            .iter()
            .enumerate()
            .filter(|(_, wt)| {
                let label = wt.branch.as_deref().unwrap_or(wt.head_oid.as_str());
                let dir = wt
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                q.is_empty() || speed_search_matches(q, label) || speed_search_matches(q, dir)
            })
            .collect();

        let filtered_local: Vec<_> = grouped
            .local
            .iter()
            .filter(|b| q.is_empty() || speed_search_matches(q, &b.name))
            .collect();

        let filtered_remote: Vec<_> = grouped
            .remote
            .iter()
            .filter(|b| q.is_empty() || speed_search_matches(q, &b.name))
            .take(30)
            .collect();

        let section_header = |label: String| {
            div()
                .px(px(10.0))
                .pt(px(8.0))
                .pb(px(3.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.text_muted))
                .child(label)
        };

        IntPopoverCard::new("branch-picker-popover", p)
            .position(112.0, (TOOLBAR_HEIGHT_PX + 4) as f32)
            .width(380.0)
            .advertiser(translate("popup.hint_nav"))
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.branch_picker_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .child(Input::new(&self.branch_picker_input).cleanable(true)),
            )
            .child(
                div()
                    .id("branch-picker-scroll")
                    .max_h(px(420.0))
                    .overflow_y_scroll()
                    .pb(px(6.0))
                    .child(section_header(translate("panel.worktrees")))
                    .children(filtered_wts.into_iter().map(|(idx, wt)| {
                        let active = idx == self.workbench.active_worktree_idx;
                        let label = wt
                            .branch
                            .clone()
                            .unwrap_or_else(|| wt.head_oid.chars().take(7).collect());
                        let folder = wt
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_string();
                        let mut row = IntListRow::new(format!("picker-wt-{idx}"), p)
                            .height(self.shell.row_height_px)
                            .square()
                            .selected(active, true)
                            .leading(icon_svg("icons/ui/worktree.svg", 14.0, t.badge_worktree_fg))
                            .label(label)
                            .secondary(folder)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.branch_picker_open = false;
                                let _ = this.switch_worktree_index(idx, cx);
                                cx.notify();
                            }));
                        if wt.is_main {
                            row = row
                                .trailing(IntBadge::neutral(translate("worktree.main_badge"), p));
                        }
                        if wt.dirty_count > 0 {
                            row = row.trailing(IntBadge::colored(
                                format!("{}*", wt.dirty_count),
                                t.badge_head_bg,
                                t.badge_head_fg,
                            ));
                        }
                        row
                    }))
                    .child(section_header(translate("branches.local")))
                    .children(filtered_local.into_iter().enumerate().map(|(idx, b)| {
                        let is_head = active_branch == Some(b.name.as_str());
                        let branch_name = b.name.clone();
                        let occupant = graft_git_core::worktree::find_branch_occupant(
                            &self.workbench.worktrees,
                            &b.name,
                        )
                        .filter(|wt| {
                            self.workbench
                                .active_worktree()
                                .is_none_or(|cur| cur.path != wt.path)
                        })
                        .and_then(|wt| wt.path.file_name())
                        .and_then(|n| n.to_str())
                        .map(ToOwned::to_owned);

                        let mut row = IntListRow::new(format!("picker-local-{idx}"), p)
                            .height(self.shell.row_height_px)
                            .square()
                            .selected(is_head, true)
                            .leading(icon_svg(
                                "icons/ui/branch.svg",
                                14.0,
                                if is_head {
                                    t.badge_head_fg
                                } else {
                                    t.badge_local_fg
                                },
                            ))
                            .label(b.name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.branch_picker_open = false;
                                this.action_click_branch(branch_name.clone(), cx);
                            }));
                        if let Some(folder) = occupant {
                            row = row.trailing(IntWorktreeBadge::new(folder, p));
                        } else if is_head {
                            row = row.trailing(IntBranchPill::new("HEAD", BranchPillKind::Head, p));
                        }
                        row
                    }))
                    .when(!filtered_remote.is_empty(), |el| {
                        el.child(section_header(translate("branches.remote")))
                            .children(filtered_remote.into_iter().enumerate().map(|(idx, b)| {
                                let branch_name = b.name.clone();
                                IntListRow::new(format!("picker-remote-{idx}"), p)
                                    .height(self.shell.row_height_px)
                                    .square()
                                    .leading(icon_svg("icons/ui/branch.svg", 14.0, t.text_muted))
                                    .label(b.name.clone())
                                    .secondary(b.short_oid.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.branch_picker_open = false;
                                        this.action_click_branch(branch_name.clone(), cx);
                                    }))
                            }))
                    }),
            )
            .into_any_element()
    }
}
