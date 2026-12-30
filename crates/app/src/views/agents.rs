// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::terminal::OpenTerminalTab;
use crate::workbench::{CenterTab, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_agent_manager::presets::AgentPreset;
use graft_agent_manager::state::AgentState;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IconSize, IntButton, IntButtonVariant, IntPanelHeader, IntScrollbar, IntSpeedSearchBar,
    IntTextField, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{ActivePane, RightPanel, ToolPanel};

fn format_elapsed_compact(started_at: std::time::Instant) -> String {
    let secs = started_at.elapsed().as_secs();
    if secs < 60 {
        "<1m".to_string()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

impl GraftWindow {
    /// Brand SVG asset path and accent color for each agent/terminal preset.
    pub(crate) fn agent_preset_icon(preset: AgentPreset, p: &IntUiPalette) -> (&'static str, u32) {
        let t = p.tokens;
        match preset {
            AgentPreset::ClaudeCode => ("icons/ui/agents/claude.svg", 0xD97757),
            AgentPreset::Codex => ("icons/ui/agents/codex.svg", 0x10A37F),
            AgentPreset::GeminiCli => ("icons/ui/agents/gemini.svg", 0x4E8CFF),
            AgentPreset::Copilot => ("icons/ui/agents/copilot.svg", t.text_primary),
            AgentPreset::OpenCode => ("icons/ui/agents/opencode.svg", 0xF59E0B),
            AgentPreset::Pi => ("icons/ui/agents/pi.svg", 0xA78BFA),
            AgentPreset::Terminal => ("icons/ui/terminal.svg", t.text_secondary),
        }
    }

    /// Infer an `AgentPreset` from a reattached session's title or command line.
    pub(crate) fn infer_agent_preset(title: &str, command: Option<&str>) -> AgentPreset {
        let haystack = format!(
            "{} {}",
            title.to_ascii_lowercase(),
            command.unwrap_or_default().to_ascii_lowercase()
        );
        if haystack.contains("claude") {
            AgentPreset::ClaudeCode
        } else if haystack.contains("codex") {
            AgentPreset::Codex
        } else if haystack.contains("gemini") {
            AgentPreset::GeminiCli
        } else if haystack.contains("copilot") {
            AgentPreset::Copilot
        } else if haystack.contains("opencode") {
            AgentPreset::OpenCode
        } else if haystack.split_whitespace().any(|tok| tok == "pi")
            || haystack.ends_with("/pi")
            || haystack.ends_with("\\pi")
        {
            AgentPreset::Pi
        } else {
            AgentPreset::Terminal
        }
    }

    /// Left-dock `Agents` panel modeled on Herdr: worktree-grouped live sessions with per-agent
    /// brand icons, elapsed time, compact status ring/dot, quick restart/close, and 1-click launch.
    pub(crate) fn render_agents_panel(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Agents);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);

        let total = self.center_tabs.terminals.len();
        let filtered: Vec<&OpenTerminalTab> = self
            .center_tabs
            .terminals
            .iter()
            .filter(|tab| !speed_active || self.shell.speed_search.matches(&tab.title))
            .collect();
        let matched = filtered.len();

        // Group sessions by worktree/repo folder name while preserving creation order.
        let mut groups: Vec<(String, Vec<&OpenTerminalTab>)> = Vec::new();
        for tab in filtered {
            let group_name = tab
                .worktree_path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("workspace")
                .to_string();
            if let Some((_, items)) = groups.iter_mut().find(|(name, _)| *name == group_name) {
                items.push(tab);
            } else {
                groups.push((group_name, vec![tab]));
            }
        }

        // Quick-launch presets: available installed agents + Terminal.
        let mut quick_presets: Vec<AgentPreset> = self
            .agents
            .detected_presets
            .iter()
            .filter(|item| item.available)
            .map(|item| item.preset)
            .collect();
        quick_presets.push(AgentPreset::Terminal);

        let mut row_counter = 0usize;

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
                    .active(pane_active)
                    .action(
                        div()
                            .id("agents-panel-plus-btn")
                            .w(p.s(22.0))
                            .h(p.s(22.0))
                            .rounded(p.s(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(self.terminal_launcher.open, |el| {
                                el.bg(rgb(t.hover_surface))
                            })
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.toggle_terminal_launcher(
                                        f32::from(ev.position.x),
                                        f32::from(ev.position.y),
                                        cx,
                                    );
                                    if this.terminal_launcher.open {
                                        this.focus_handle.focus(window, cx);
                                    }
                                }),
                            )
                            .child(p.icon(
                                "icons/ui/plus.svg",
                                IconSize::Sm,
                                if self.terminal_launcher.open {
                                    t.text_bright
                                } else {
                                    t.text_secondary
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("agents-list-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .px(p.s(6.0))
                            .py(p.s(4.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .overflow_scrollbar()
                            .when(groups.is_empty(), |el| {
                                el.child(
                                    div()
                                        .px(p.s(8.0))
                                        .py(p.s(14.0))
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(translate("agents.no_sessions")),
                                )
                            })
                            .children(groups.into_iter().enumerate().map(
                                |(g_idx, (group_name, tabs))| {
                                    let rows: Vec<AnyElement> = tabs
                                        .into_iter()
                                        .map(|tab| {
                                            let idx = row_counter;
                                            row_counter += 1;
                                            let id_activate = tab.id.clone();
                                            let id_restart = tab.id.clone();
                                            let id_close = tab.id.clone();
                                            let selected = self.center_tabs.active
                                                == CenterTab::Terminal(tab.id.clone());
                                            let (icon_path, icon_color) =
                                                Self::agent_preset_icon(tab.preset, p);
                                            let state_col = if tab.alive {
                                                Self::agent_state_color(tab.state, p)
                                            } else {
                                                t.text_muted
                                            };
                                            let is_solid_dot = tab.alive
                                                && matches!(
                                                    tab.state,
                                                    AgentState::Blocked | AgentState::Done
                                                );
                                            let elapsed = format_elapsed_compact(tab.started_at);
                                            let alive = tab.alive;

                                            let row_bg = if selected {
                                                if pane_active {
                                                    t.selected_active
                                                } else {
                                                    t.selected_inactive
                                                }
                                            } else {
                                                0
                                            };

                                            div()
                                                .id(SharedString::from(format!("agent-row-{idx}")))
                                                .w_full()
                                                .min_w_0()
                                                .h(p.s(28.0))
                                                .px(p.s(8.0))
                                                .rounded(p.s(6.0))
                                                .flex()
                                                .items_center()
                                                .gap(p.s(7.0))
                                                .cursor_pointer()
                                                .when(selected, |el| el.bg(rgb(row_bg)))
                                                .when(!selected, |el| {
                                                    el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                })
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.center_tabs.active =
                                                            CenterTab::Terminal(
                                                                id_activate.clone(),
                                                            );
                                                        this.shell.set_active_pane(
                                                            ActivePane::DiffOrMerge,
                                                        );
                                                        if let Some(target) = this
                                                            .center_tabs
                                                            .terminals
                                                            .iter()
                                                            .find(|t| t.id == id_activate)
                                                        {
                                                            target.focus(window, cx);
                                                        }
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(p.icon(
                                                    icon_path,
                                                    IconSize::Sm,
                                                    if alive { icon_color } else { t.text_muted },
                                                ))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .whitespace_nowrap()
                                                        .text_size(p.font(13.0))
                                                        .font_weight(if selected {
                                                            FontWeight::MEDIUM
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(rgb(if selected {
                                                            t.text_bright
                                                        } else if alive {
                                                            t.text_primary
                                                        } else {
                                                            t.text_muted
                                                        }))
                                                        .child(tab.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(p.font(11.0))
                                                        .text_color(rgb(t.text_muted))
                                                        .child(elapsed),
                                                )
                                                .child(if is_solid_dot {
                                                    div()
                                                        .w(p.s(8.0))
                                                        .h(p.s(8.0))
                                                        .rounded_full()
                                                        .flex_shrink_0()
                                                        .bg(rgb(state_col))
                                                } else {
                                                    div()
                                                        .w(p.s(9.0))
                                                        .h(p.s(9.0))
                                                        .rounded_full()
                                                        .border_1()
                                                        .border_color(rgb(state_col))
                                                        .flex_shrink_0()
                                                })
                                                .when(!alive, |el| {
                                                    el.child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "agent-row-restart-{idx}"
                                                            )))
                                                            .w(p.s(18.0))
                                                            .h(p.s(18.0))
                                                            .rounded(p.s(4.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .flex_shrink_0()
                                                            .cursor_pointer()
                                                            .hover(move |s| {
                                                                s.bg(rgb(t.hover_surface))
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.restart_terminal_tab(
                                                                        &id_restart,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(p.icon(
                                                                "icons/ui/refresh.svg",
                                                                IconSize::Xs,
                                                                t.text_secondary,
                                                            )),
                                                    )
                                                })
                                                .when(selected || !alive, |el| {
                                                    el.child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "agent-row-close-{idx}"
                                                            )))
                                                            .w(p.s(18.0))
                                                            .h(p.s(18.0))
                                                            .rounded(p.s(4.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .flex_shrink_0()
                                                            .cursor_pointer()
                                                            .hover(move |s| {
                                                                s.bg(rgb(t.hover_surface))
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.close_center_terminal_tab(
                                                                        &id_close, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(p.icon(
                                                                "icons/ui/close.svg",
                                                                IconSize::Xs,
                                                                t.text_muted,
                                                            )),
                                                    )
                                                })
                                                .into_any_element()
                                        })
                                        .collect();

                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(p.s(1.0))
                                        .when(g_idx > 0, |el| el.pt(p.s(6.0)))
                                        .child(
                                            div()
                                                .px(p.s(8.0))
                                                .py(p.s(3.0))
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(t.text_muted))
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(group_name),
                                        )
                                        .children(rows)
                                },
                            )),
                    )
                    // Compact bottom quick-launch strip with per-agent brand icons.
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .px(p.s(8.0))
                            .py(p.s(6.0))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(p.s(4.0))
                            .children(quick_presets.into_iter().enumerate().map(
                                |(q_idx, preset)| {
                                    let (icon_path, icon_color) =
                                        Self::agent_preset_icon(preset, p);
                                    let label = if preset == AgentPreset::Terminal {
                                        translate("terminal.launcher.terminal")
                                    } else {
                                        preset.display_name().to_string()
                                    };
                                    div()
                                        .id(SharedString::from(format!(
                                            "agents-quick-launch-{q_idx}"
                                        )))
                                        .h(p.s(24.0))
                                        .px(p.s(7.0))
                                        .rounded(p.s(5.0))
                                        .border_1()
                                        .border_color(rgb(t.hairline_border))
                                        .flex()
                                        .items_center()
                                        .gap(p.s(5.0))
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(rgb(t.hover_surface))
                                                .border_color(rgb(t.island_border))
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.launch_terminal_tab(preset, window, cx);
                                        }))
                                        .child(p.icon(icon_path, IconSize::Sm, icon_color))
                                        .child(
                                            div()
                                                .text_size(p.font(12.0))
                                                .text_color(rgb(t.text_secondary))
                                                .whitespace_nowrap()
                                                .child(label),
                                        )
                                },
                            )),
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
            .agents
            .selected_id
            .as_deref()
            .and_then(|id| self.workbench.agents.iter().find(|a| a.id == id));

        let selected_id = selected_agent.map(|a| a.id.clone());
        let is_running = selected_id
            .as_deref()
            .is_some_and(|id| self.agents.handles.contains_key(id));
        let header_title = selected_agent
            .map(|a| format!("{} ({})", a.spec.name, a.spec.program))
            .unwrap_or_else(|| translate("panel.agent_logs"));
        let log_count = selected_agent.map(|a| a.logs.len()).unwrap_or(0);
        let log_line_h = p.code_s(18.0);
        let log_font = p.mono_font.clone();
        let log_font_size = p.code_font(12.0);
        let log_text_color = t.text_primary;
        let log_pad_x = p.s(10.0);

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
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(p.s(6.0))
                    .child(
                        uniform_list(
                            "agent-log-vlist",
                            log_count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                                let agent = this.agents.selected_id.as_deref().and_then(|id| {
                                    this.workbench.agents.iter().find(|a| a.id == id)
                                });
                                range
                                    .map(|idx| {
                                        let line = agent
                                            .and_then(|a| a.logs.get(idx))
                                            .unwrap_or("")
                                            .to_string();
                                        div()
                                            .w_full()
                                            .h(log_line_h)
                                            .px(log_pad_x)
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .font_family(log_font.clone())
                                            .text_size(log_font_size)
                                            .text_color(rgb(log_text_color))
                                            .child(line)
                                            .into_any_element()
                                    })
                                    .collect()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.agents.log_scroll_handle),
                    )
                    .child(IntScrollbar::vertical(&self.agents.log_scroll_handle)),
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
                                                self.agents
                                                    .input
                                                    .focus_handle(cx)
                                                    .is_focused(window),
                                            )
                                            .input(&self.agents.input),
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
