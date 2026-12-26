// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{CenterTab, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_agent_manager::presets::AgentPreset;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IntBadge, IntButton, IntButtonVariant, IntListRow, IntPanelHeader, IntSpeedSearchBar,
    IntTextField, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{ActivePane, RightPanel, ToolPanel};

impl GraftWindow {
    /// Left-dock `Agents` panel: minimal live terminal/agent session list + quick launch presets.
    pub(crate) fn render_agents_panel(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Agents);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let detected = &self.detected_agent_presets;

        let total = self.open_terminal_tabs.len();
        let filtered: Vec<_> = self
            .open_terminal_tabs
            .iter()
            .filter(|tab| !speed_active || self.shell.speed_search.matches(&tab.title))
            .collect();
        let matched = filtered.len();

        div()
            .id("agents-tool-window")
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
                IntPanelHeader::new(translate("panel.agents"), p)
                    .count(total)
                    .active(pane_active),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("agents-list-scroll")
                            .size_full()
                            .p(p.s(4.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .when(filtered.is_empty(), |el| {
                                el.child(
                                    div()
                                        .p(p.s(10.0))
                                        .text_size(p.font(13.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(translate("agents.no_sessions")),
                                )
                            })
                            .children(filtered.into_iter().enumerate().map(|(idx, tab)| {
                                let id = tab.id.clone();
                                let selected = self.active_center_tab == CenterTab::Terminal(tab.id.clone());
                                let state_col = Self::agent_state_color(tab.state, p);
                                let hl = if speed_active {
                                    self.shell.speed_search.match_ranges(&tab.title)
                                } else {
                                    Vec::new()
                                };

                                let wt_name = tab
                                    .worktree_path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                let row_label = if wt_name.is_empty() {
                                    tab.title.clone()
                                } else {
                                    format!("{} · {wt_name}", tab.title)
                                };

                                IntListRow::new(format!("agent-row-{idx}"), p)
                                    .height(self.shell.row_height_px)
                                    .selected(selected, pane_active)
                                    .leading(
                                        div()
                                            .w(p.s(7.0))
                                            .h(p.s(7.0))
                                            .rounded_full()
                                            .bg(rgb(state_col))
                                            .flex_shrink_0(),
                                    )
                                    .label(row_label)
                                    .highlight_ranges(hl)
                                    .trailing(IntBadge::colored(
                                        Self::agent_state_label(tab.state),
                                        t.hover_surface,
                                        state_col,
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.active_center_tab = CenterTab::Terminal(id.clone());
                                        this.shell.set_active_pane(ActivePane::DiffOrMerge);
                                        if let Some(target) = this
                                            .open_terminal_tabs
                                            .iter()
                                            .find(|t| t.id == id)
                                        {
                                            target.focus_handle.focus(window, cx);
                                        }
                                        cx.notify();
                                    }))
                            })),
                    )
                    // Quick-launch presets section
                    .child(
                        div()
                            .p(p.s(8.0))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .flex_col()
                            .gap(p.s(4.0))
                            .flex_shrink_0()
                            .child(
                                IntListRow::new("agent-preset-terminal", p)
                                    .height(24)
                                    .label("Terminal")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.launch_terminal_tab(AgentPreset::Terminal, window, cx);
                                    })),
                            )
                            .children(detected.iter().enumerate().map(|(idx, item)| {
                                let preset = item.preset;
                                let available = item.available;
                                let trailing = if let Some(d) = item.shortcut_digit {
                                    IntBadge::accent(d.to_string(), p)
                                } else {
                                    IntBadge::colored(
                                        "not installed",
                                        t.hover_surface,
                                        t.text_muted,
                                    )
                                };
                                IntListRow::new(format!("agent-preset-{idx}"), p)
                                    .height(24)
                                    .label(preset.display_name())
                                    .trailing(trailing)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if available {
                                            this.launch_terminal_tab(preset, window, cx);
                                        }
                                    }))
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

    /// Right-dock read-only `Agent Logs` drawer with Start/Stop, Approve/Reject, and Prompt input.
    pub(crate) fn render_agent_log_pane(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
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
            .unwrap_or_else(|| translate("panel.agent_logs"));
        let log_lines: Vec<String> = selected_agent
            .map(|a| a.logs.snapshot())
            .unwrap_or_default();

        let mut header = IntPanelHeader::new(header_title, p);
        if let Some(aid) = selected_id.clone() {
            if is_running {
                header = header.action(
                    IntButton::new("btn-agent-stop", translate("agent.action.stop"), p)
                        .variant(IntButtonVariant::Danger)
                        .compact()
                        .icon("icons/ui/stop.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_stop_agent(aid.clone(), cx);
                        })),
                );
            } else {
                header = header.action(
                    IntButton::new("btn-agent-start", translate("agent.action.start"), p)
                        .variant(IntButtonVariant::Primary)
                        .compact()
                        .icon("icons/ui/play.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_start_agent(aid.clone(), cx);
                        })),
                );
            }
        }
        header = header.action(
            IntButton::new("btn-agent-diff", translate("agent.action.open_diff"), p)
                .variant(IntButtonVariant::Secondary)
                .compact()
                .icon("icons/ui/diff.svg")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shell.active_right_panel = Some(RightPanel::Diff);
                    cx.notify();
                })),
        );

        div()
            .id("agent-log-pane-root")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(|this, _, _, cx| {
                this.shell
                    .set_active_pane(ActivePane::RightDock(RightPanel::AgentLogs));
                cx.notify();
            }))
            .child(header)
            .child(
                div().flex_1().min_h_0().child(
                    div()
                        .id("agent-log-scroll")
                        .size_full()
                        .p(p.s(10.0))
                        .flex()
                        .flex_col()
                        .gap(p.s(2.0))
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(12.0))
                        .children(
                            log_lines
                                .into_iter()
                                .map(|line| div().text_color(rgb(t.text_primary)).child(line)),
                        )
                        .overflow_scrollbar(),
                ),
            )
            .when_some(selected_id, |el, aid| {
                let aid_approve = aid.clone();
                let aid_reject = aid.clone();
                let aid_send = aid;
                el.child(
                    div()
                        .p(p.s(8.0))
                        .border_t_1()
                        .border_color(rgb(t.island_border))
                        .flex()
                        .flex_col()
                        .gap(p.s(6.0))
                        .flex_shrink_0()
                        .when(is_running, |bar| {
                            bar.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .child(
                                        IntButton::new(
                                            "btn-agent-approve",
                                            translate("agent.action.approve"),
                                            p,
                                        )
                                        .variant(IntButtonVariant::Secondary)
                                        .compact()
                                        .icon_colored("icons/ui/check.svg", t.agent_done)
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.action_send_agent_text(
                                                    aid_approve.clone(),
                                                    "y".to_string(),
                                                    cx,
                                                );
                                            }),
                                        ),
                                    )
                                    .child(
                                        IntButton::new(
                                            "btn-agent-reject",
                                            translate("agent.action.reject"),
                                            p,
                                        )
                                        .variant(IntButtonVariant::Secondary)
                                        .compact()
                                        .icon_colored("icons/ui/close.svg", t.danger)
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.action_send_agent_text(
                                                    aid_reject.clone(),
                                                    "n".to_string(),
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        IntTextField::new("agent-stdin-field", p)
                                            .compact()
                                            .focused(
                                                self.agent_input
                                                    .focus_handle(cx)
                                                    .is_focused(window),
                                            )
                                            .input(&self.agent_input),
                                    ),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-agent-send",
                                        translate("agent.action.send"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Primary)
                                    .compact()
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.action_send_agent_input(
                                                aid_send.clone(),
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                ),
                        ),
                )
            })
            .into_any_element()
    }
}
