// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::worktree::find_branch_occupant;
use graft_i18n::translate;
use graft_ui_shell::components::{
    BranchPillKind, IconSize, IntBranchPill, IntListRow, IntPanelHeader, IntSpeedSearchBar,
    IntUiPalette, IntWorktreeBadge, icon_svg_sized,
};
use graft_ui_shell::{ActivePane, ToolPanel};

impl GraftWindow {
    pub(crate) fn render_branches_panel(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Branches);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let active_branch = self.shell.status.active_branch.as_deref();
        let active_wt_path = self.workbench.active_worktree().map(|w| w.path.as_path());
        let grouped = self.workbench.grouped_branches();
        let total = self.workbench.branches.len();

        let local_filtered: Vec<_> = grouped
            .local
            .iter()
            .filter(|b| !speed_active || self.shell.speed_search.matches(&b.name))
            .collect();
        let remote_filtered: Vec<_> = grouped
            .remote
            .iter()
            .filter(|b| !speed_active || self.shell.speed_search.matches(&b.name))
            .collect();
        let matched = local_filtered.len() + remote_filtered.len();

        div()
            .id("branches-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.island_bg))
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .child(
                IntPanelHeader::new(translate("panel.branches"), p)
                    .count(total)
                    .active(pane_active),
            )
            .child(
                div()
                    .id("branches-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .overflow_y_scroll()
                    // Local collapsible section
                    .child(
                        div()
                            .id("branches-sec-local")
                            .h(px(24.0))
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.local_branches_expanded = !this.local_branches_expanded;
                                cx.notify();
                            }))
                            .child(icon_svg_sized(
                                if self.local_branches_expanded {
                                    "icons/ui/chevron-down.svg"
                                } else {
                                    "icons/ui/chevron-right.svg"
                                },
                                IconSize::Xs,
                                t.text_muted,
                            ))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_secondary))
                                    .child(format!(
                                        "{} ({})",
                                        translate("branches.local"),
                                        local_filtered.len()
                                    )),
                            ),
                    )
                    .when(self.local_branches_expanded || speed_active, |el| {
                        el.children(local_filtered.into_iter().enumerate().map(|(idx, b)| {
                            let is_head = active_branch == Some(b.name.as_str());
                            let branch_name = b.name.clone();
                            let occupant_folder =
                                find_branch_occupant(&self.workbench.worktrees, &b.name)
                                    .filter(|wt| Some(wt.path.as_path()) != active_wt_path)
                                    .and_then(|wt| wt.path.file_name())
                                    .and_then(|n| n.to_str())
                                    .map(ToOwned::to_owned);
                            let hl = if speed_active {
                                self.shell.speed_search.match_ranges(&b.name)
                            } else {
                                Vec::new()
                            };

                            let mut row = IntListRow::new(format!("branch-local-{idx}"), p)
                                .height(self.shell.row_height_px)
                                .selected(is_head, pane_active)
                                .leading(icon_svg_sized(
                                    if is_head {
                                        "icons/ui/head.svg"
                                    } else {
                                        "icons/ui/branch.svg"
                                    },
                                    IconSize::Sm,
                                    if is_head {
                                        t.ref_head_icon
                                    } else {
                                        t.ref_local_icon
                                    },
                                ))
                                .label(b.name.clone())
                                .highlight_ranges(hl)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.shell.set_active_pane(pane_id);
                                    this.action_click_branch(branch_name.clone(), cx);
                                }));

                            if let Some(folder) = occupant_folder {
                                row = row.trailing(IntWorktreeBadge::new(folder, p));
                            } else if is_head {
                                row = row.trailing(IntBranchPill::new(
                                    "HEAD",
                                    BranchPillKind::Head,
                                    p,
                                ));
                            } else {
                                row = row.trailing(
                                    div()
                                        .font_family(p.mono_font.clone())
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(b.short_oid.clone()),
                                );
                            }
                            let ctx_branch = b.name.clone();
                            div()
                                .w_full()
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.shell.set_active_pane(pane_id);
                                        this.open_context_menu(
                                            f32::from(ev.position.x),
                                            f32::from(ev.position.y),
                                            crate::workbench::ContextMenuTarget::Branch {
                                                name: ctx_branch.clone(),
                                            },
                                            cx,
                                        );
                                    }),
                                )
                                .child(row)
                        }))
                    })
                    // Remote collapsible section
                    .child(
                        div()
                            .id("branches-sec-remote")
                            .h(px(24.0))
                            .mt(px(4.0))
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.remote_branches_expanded = !this.remote_branches_expanded;
                                cx.notify();
                            }))
                            .child(icon_svg_sized(
                                if self.remote_branches_expanded {
                                    "icons/ui/chevron-down.svg"
                                } else {
                                    "icons/ui/chevron-right.svg"
                                },
                                IconSize::Xs,
                                t.text_muted,
                            ))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_secondary))
                                    .child(format!(
                                        "{} ({})",
                                        translate("branches.remote"),
                                        remote_filtered.len()
                                    )),
                            ),
                    )
                    .when(self.remote_branches_expanded || speed_active, |el| {
                        el.children(remote_filtered.into_iter().enumerate().map(|(idx, b)| {
                            let branch_name = b.name.clone();
                            let hl = if speed_active {
                                self.shell.speed_search.match_ranges(&b.name)
                            } else {
                                Vec::new()
                            };
                            let row = IntListRow::new(format!("branch-remote-{idx}"), p)
                                .height(self.shell.row_height_px)
                                .leading(icon_svg_sized(
                                    "icons/ui/remote-branch.svg",
                                    IconSize::Sm,
                                    t.ref_remote_icon,
                                ))
                                .label(b.name.clone())
                                .highlight_ranges(hl)
                                .trailing(
                                    div()
                                        .font_family(p.mono_font.clone())
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(b.short_oid.clone()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.shell.set_active_pane(pane_id);
                                    this.action_click_branch(branch_name.clone(), cx);
                                }));
                            let ctx_branch = b.name.clone();
                            div()
                                .w_full()
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.shell.set_active_pane(pane_id);
                                        this.open_context_menu(
                                            f32::from(ev.position.x),
                                            f32::from(ev.position.y),
                                            crate::workbench::ContextMenuTarget::Branch {
                                                name: ctx_branch.clone(),
                                            },
                                            cx,
                                        );
                                    }),
                                )
                                .child(row)
                        }))
                    }),
            )
            .when(speed_active, |el| {
                el.child(
                    IntSpeedSearchBar::new(
                        self.shell.speed_search.query.clone(),
                        matched,
                        total,
                        p,
                    )
                    .on_clear(cx.listener(|this, _, _, cx| {
                        this.shell.speed_search.clear();
                        cx.notify();
                    })),
                )
            })
            .into_any_element()
    }
}
