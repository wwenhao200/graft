// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::commit_log::format_relative_time;
use crate::workbench::{GraftWindow, PendingConfirm};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IntBadge, IntButton, IntButtonVariant, IntIconButton, IntListRow, IntSpeedSearchBar,
    IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{ActivePane, BottomPanel};
use std::time::{SystemTime, UNIX_EPOCH};

impl GraftWindow {
    /// Bottom-dock `Git Console` displaying `LC_ALL=C` command transcript & exit status.
    pub(crate) fn render_git_console(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let count = self.console_logs.len();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        div()
            .id("git-console-pane")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(|this, _, _, cx| {
                this.shell
                    .set_active_pane(ActivePane::BottomDock(BottomPanel::Console));
                cx.notify();
            }))
            .child(
                div()
                    .h(p.s(graft_ui_shell::STATUS_BAR_HEIGHT_PX as f32))
                    .w_full()
                    .px(p.s(graft_ui_shell::PANEL_PADDING_X_PX as f32))
                    .border_b_1()
                    .border_color(rgb(t.diff_gutter_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .child(IntBadge::neutral(count.to_string(), p))
                    .child(
                        IntButton::new("btn-console-clear", translate("console.clear"), p)
                            .variant(IntButtonVariant::Ghost)
                            .compact()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.console_logs.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .id("git-console-scroll")
                        .size_full()
                        .py(p.s(4.0))
                        .flex()
                        .flex_col()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(12.0))
                        .when(self.console_logs.is_empty(), |el| {
                            el.child(
                                div()
                                    .p(p.s(10.0))
                                    .font_family(p.ui_font.clone())
                                    .text_color(rgb(t.text_muted))
                                    .child(translate("console.empty")),
                            )
                        })
                        .children(self.console_logs.iter().rev().map(|entry| {
                            let age = format_relative_time(entry.timestamp_secs as i64, now);
                            div()
                                .w_full()
                                .border_b_1()
                                .border_color(rgb(t.diff_gutter_border))
                                .flex()
                                .child(div().w(p.s(2.0)).flex_shrink_0().bg(rgb(if entry.ok {
                                    t.diff_add_gutter
                                } else {
                                    t.danger
                                })))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .px(p.s(graft_ui_shell::PANEL_PADDING_X_PX as f32))
                                        .py(p.s(5.0))
                                        .flex()
                                        .flex_col()
                                        .gap(p.s(2.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(p.s(8.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(p.s(8.0))
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .text_size(p.code_font(11.0))
                                                                .text_color(rgb(t.text_muted))
                                                                .flex_shrink_0()
                                                                .child(age),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .whitespace_nowrap()
                                                                .text_color(rgb(t.git_modified))
                                                                .child(format!(
                                                                    "$ {}",
                                                                    entry.command
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(p.code_font(11.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(if entry.ok {
                                                            t.git_added
                                                        } else {
                                                            t.danger
                                                        }))
                                                        .flex_shrink_0()
                                                        .child(if entry.ok { "OK" } else { "ERR" }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .pl(p.s(30.0))
                                                .text_color(rgb(if entry.ok {
                                                    t.text_secondary
                                                } else {
                                                    t.danger
                                                }))
                                                .child(entry.output.clone()),
                                        ),
                                )
                        }))
                        .overflow_scrollbar(),
                ),
            )
            .into_any_element()
    }

    /// Bottom-dock read-only `Reflog` safety net panel with Checkout and confirmed Hard Reset.
    pub(crate) fn render_reflog_panel(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::BottomDock(BottomPanel::Reflog);
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let total = self.reflog_entries.len();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let filtered: Vec<_> = self
            .reflog_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !speed_active
                    || self.shell.speed_search.matches(&e.action)
                    || self.shell.speed_search.matches(&e.selector)
            })
            .collect();
        let matched = filtered.len();

        div()
            .id("reflog-pane")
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
                div()
                    .h(p.s(26.0))
                    .w_full()
                    .px(p.s(10.0))
                    .border_b_1()
                    .border_color(rgb(t.diff_gutter_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .child(IntBadge::neutral(total.to_string(), p))
                    .child(
                        IntIconButton::new("btn-reflog-refresh", "icons/ui/refresh.svg", p)
                            .compact()
                            .tooltip(translate("toolbar.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_reflog(cx);
                            })),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .id("reflog-scroll")
                        .size_full()
                        .p(p.s(4.0))
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .when(filtered.is_empty(), |el| {
                            el.child(
                                div()
                                    .p(p.s(10.0))
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(translate("reflog.empty")),
                            )
                        })
                        .children(filtered.into_iter().map(|(idx, entry)| {
                            let short: String = entry.oid.chars().take(7).collect();
                            let checkout_oid = entry.oid.clone();
                            let reset_ref = entry.selector.clone();
                            let rel = format_relative_time(entry.timestamp, now);
                            let hl = if speed_active {
                                self.shell.speed_search.match_ranges(&entry.action)
                            } else {
                                Vec::new()
                            };

                            IntListRow::new(format!("reflog-row-{idx}"), p)
                                .height(self.shell.row_height_px)
                                .leading(IntBadge::neutral(entry.selector.clone(), p))
                                .label(entry.action.clone())
                                .highlight_ranges(hl)
                                .hover_action(
                                    IntButton::new(
                                        format!("reflog-co-{idx}"),
                                        translate("reflog.checkout"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.action_click_branch(checkout_oid.clone(), cx);
                                        },
                                    )),
                                )
                                .hover_action(
                                    IntButton::new(
                                        format!("reflog-reset-{idx}"),
                                        translate("reflog.reset_hard"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.pending_confirm =
                                                Some(PendingConfirm::ResetHard {
                                                    target_ref: reset_ref.clone(),
                                                });
                                            cx.notify();
                                        },
                                    )),
                                )
                                .trailing(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(p.s(8.0))
                                        .child(
                                            div()
                                                .text_size(p.font(12.0))
                                                .text_color(rgb(t.text_muted))
                                                .child(rel),
                                        )
                                        .child(
                                            div()
                                                .font_family(p.mono_font.clone())
                                                .text_size(p.code_font(12.0))
                                                .text_color(rgb(t.text_muted))
                                                .child(short),
                                        ),
                                )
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
