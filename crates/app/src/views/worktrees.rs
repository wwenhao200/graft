// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IconSize, IntBadge, IntButton, IntButtonVariant, IntIconButton, IntListRow, IntPanelHeader,
    IntSpeedSearchBar, IntTextField, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{ActivePane, ToolPanel};

impl GraftWindow {
    pub(crate) fn render_worktrees_panel(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Worktrees);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        // Only count and display genuine linked worktrees (exclude the primary repository root).
        let total = self
            .workbench
            .worktrees
            .iter()
            .filter(|wt| !wt.is_main)
            .count();

        let filtered: Vec<_> = self
            .workbench
            .worktrees
            .iter()
            .enumerate()
            .filter(|(_, wt)| !wt.is_main)
            .filter(|(_, wt)| {
                if !speed_active {
                    return true;
                }
                let label = wt.branch.as_deref().unwrap_or(wt.head_oid.as_str());
                let folder = wt
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                self.shell.speed_search.matches(label) || self.shell.speed_search.matches(folder)
            })
            .collect();
        let matched = filtered.len();

        div()
            .id("worktrees-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .child(
                IntPanelHeader::new(translate("panel.worktrees"), p)
                    .count(total)
                    .active(pane_active)
                    .action(
                        IntIconButton::new("btn-wt-prune", "icons/ui/trash.svg", p)
                            .compact()
                            .tooltip(translate("worktree.action.prune"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_prune_worktrees(cx);
                            })),
                    ),
            )
            // Inline Create Worktree form
            .child(
                div()
                    .p(p.s(8.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .flex_shrink_0()
                    .child(
                        div().flex_1().min_w_0().child(
                            IntTextField::new("worktree-branch-field", p)
                                .compact()
                                .focused(
                                    self.worktree_inputs
                                        .branch_input
                                        .focus_handle(cx)
                                        .is_focused(window),
                                )
                                .input(&self.worktree_inputs.branch_input),
                        ),
                    )
                    .child(
                        IntButton::new("btn-wt-create", translate("worktree.create_btn"), p)
                            .variant(IntButtonVariant::Primary)
                            .compact()
                            .icon("icons/ui/plus.svg")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_create_worktree(window, cx);
                            })),
                    ),
            )
            // Worktree list
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("worktrees-list-scroll")
                            .size_full()
                            .p(p.s(4.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .when(filtered.is_empty(), |el| {
                                el.child(
                                    div()
                                        .w_full()
                                        .px(p.s(12.0))
                                        .py(p.s(20.0))
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap(p.s(4.0))
                                        .child(
                                            div()
                                                .text_size(p.font(12.0))
                                                .text_color(rgb(t.text_muted))
                                                .child(if speed_active {
                                                    "No matching linked worktrees"
                                                } else {
                                                    "No linked worktrees"
                                                }),
                                        )
                                        .when(!speed_active, |empty| {
                                            empty.child(
                                                div()
                                                    .text_size(p.font(11.0))
                                                    .text_color(rgb(t.text_muted))
                                                    .child(
                                                        "Enter a branch name above to create one",
                                                    ),
                                            )
                                        }),
                                )
                            })
                            .children(filtered.into_iter().map(|(idx, wt)| {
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
                                let wt_path = wt.path.clone();
                                let wt_clone = wt.clone();
                                let locked = wt.is_locked;
                                let is_main = wt.is_main;
                                let hl = if speed_active {
                                    self.shell.speed_search.match_ranges(&label)
                                } else {
                                    Vec::new()
                                };

                                let mut row = IntListRow::new(format!("wt-row-{idx}"), p)
                                    .height(self.shell.row_height_px.max(26))
                                    .selected(active, pane_active)
                                    .leading(p.icon(
                                        "icons/ui/worktree.svg",
                                        IconSize::Sm,
                                        if active {
                                            t.accent
                                        } else {
                                            t.badge_worktree_fg
                                        },
                                    ))
                                    .label(label)
                                    .highlight_ranges(hl)
                                    .hover_action({
                                        let term_path = wt_path.clone();
                                        IntIconButton::new(
                                            format!("wt-term-{idx}"),
                                            "icons/ui/terminal.svg",
                                            p,
                                        )
                                        .compact()
                                        .tooltip(translate("worktree.open_terminal"))
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.action_open_worktree_terminal(
                                                    term_path.clone(),
                                                    cx,
                                                );
                                            }),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.shell.set_active_pane(pane_id);
                                        let _ = this.switch_worktree_index(idx, cx);
                                        cx.notify();
                                    }));
                                let _ = &folder;

                                if !is_main {
                                    let lock_path = wt_path.clone();
                                    let rm_wt = wt_clone.clone();
                                    row = row
                                        .hover_action(
                                            IntIconButton::new(
                                                format!("wt-lock-{idx}"),
                                                if locked {
                                                    "icons/ui/unlock.svg"
                                                } else {
                                                    "icons/ui/lock.svg"
                                                },
                                                p,
                                            )
                                            .compact()
                                            .tooltip(if locked {
                                                translate("worktree.action.unlock")
                                            } else {
                                                translate("worktree.action.lock")
                                            })
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.action_toggle_lock_worktree(
                                                        lock_path.clone(),
                                                        locked,
                                                        cx,
                                                    );
                                                }),
                                            ),
                                        )
                                        .hover_action(
                                            IntIconButton::new(
                                                format!("wt-rm-{idx}"),
                                                "icons/ui/trash.svg",
                                                p,
                                            )
                                            .compact()
                                            .icon_color(t.danger)
                                            .tooltip(translate("worktree.action.remove"))
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.action_request_remove_worktree(
                                                        rm_wt.clone(),
                                                        cx,
                                                    );
                                                }),
                                            ),
                                        );
                                }

                                if is_main {
                                    row = row.trailing(IntBadge::neutral(
                                        translate("worktree.main_badge"),
                                        p,
                                    ));
                                }
                                if locked {
                                    row = row.trailing(p.icon(
                                        "icons/ui/lock.svg",
                                        IconSize::Xs,
                                        t.warning,
                                    ));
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
                            .overflow_scrollbar(),
                    ),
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
