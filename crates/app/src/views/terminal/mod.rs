// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod emulator;
pub mod input;

use crate::views::terminal::emulator::TerminalEmulator;
use crate::views::terminal::input::encode_keystroke;
use crate::workbench::{CenterTab, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_agent_manager::presets::{AgentPreset, detect_installed_presets};
use graft_agent_manager::pty::LocalPtyHandle;
use graft_agent_manager::runtime::{AttachHandle, RuntimeKind, TerminalAttachChunk};
use graft_agent_manager::state::AgentState;
use graft_theme_intui::IntUiMode;
use graft_ui_shell::ActivePane;
use graft_ui_shell::components::IntUiPalette;
use std::path::PathBuf;
use std::sync::Arc;

/// Live interactive terminal/agent tab hosted in Graft's center workspace.
pub struct OpenTerminalTab {
    pub id: String,
    pub title: String,
    #[allow(dead_code)]
    pub preset: AgentPreset,
    pub worktree_path: PathBuf,
    pub state: AgentState,
    pub alive: bool,
    pub emulator: TerminalEmulator,
    pub attach: Box<dyn AttachHandle>,
    pub focus_handle: FocusHandle,
    /// Latest viewport-measured `(cols, rows)` written by the paint-time bounds observer.
    pub measured_dims: std::rc::Rc<std::cell::Cell<(u16, u16)>>,
}

impl OpenTerminalTab {
    /// Drain all pending chunks from the underlying `herdr-core` or local PTY stream into the
    /// `alacritty_terminal` grid, and apply any pending viewport resize.
    /// Returns `true` if any visual or state change occurred.
    pub fn drain_stream(&mut self) -> bool {
        let mut changed = false;
        let (target_cols, target_rows) = self.measured_dims.get();
        if target_cols >= 20
            && target_rows >= 4
            && (self.emulator.cols() != target_cols as usize
                || self.emulator.rows() != target_rows as usize)
        {
            self.resize_pty(target_cols, target_rows);
            changed = true;
        }
        let chunks = self.attach.poll_chunks();
        if chunks.is_empty() {
            return changed;
        }
        for chunk in chunks {
            match chunk {
                TerminalAttachChunk::Output(bytes) => {
                    self.emulator.feed(&bytes);
                }
                TerminalAttachChunk::Resized { cols, rows } => {
                    self.emulator.resize(cols as usize, rows as usize);
                }
                TerminalAttachChunk::StateChanged(next) => {
                    self.state = next;
                }
                TerminalAttachChunk::Closed(_) => {
                    self.alive = false;
                    if self.state == AgentState::Working {
                        self.state = AgentState::Done;
                    }
                }
            }
        }
        true
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        if self.alive {
            self.emulator.scroll_to_bottom();
            let _ = self.attach.write_raw(bytes);
        }
    }

    pub fn resize_pty(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(20);
        let rows = rows.max(4);
        if self.emulator.cols() == cols as usize && self.emulator.rows() == rows as usize {
            return;
        }
        self.emulator.resize(cols as usize, rows as usize);
        let _ = self.attach.resize(cols, rows);
    }
}

impl GraftWindow {
    /// Launch a new interactive terminal or coding-agent tab (via `herdr-core` when available,
    /// otherwise via a real local ConPTY/PTY fallback) and focus it immediately.
    pub(crate) fn launch_terminal_tab(
        &mut self,
        preset: AgentPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal_launcher_open = false;
        let wt_path = if self.has_valid_repo {
            self.active_repo_path()
        } else {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        };
        let spec = preset.launch_spec(&wt_path, Vec::new());
        let id = format!("term-{}", self.next_agent_seq);
        self.next_agent_seq += 1;

        let cols: u16 = 110;
        let rows: u16 = 32;
        let wake_tx = self.agent_wake_tx.clone();
        let wake_id = id.clone();
        let wakeup: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = wake_tx.send(wake_id.clone());
        });

        let attach_res: std::io::Result<(String, Box<dyn AttachHandle>)> =
            if self.herdr_runtime.kind() == RuntimeKind::HerdrCore {
                match self.herdr_runtime.launch(&spec).and_then(|info| {
                    self.herdr_runtime
                        .attach(&info.id, cols, rows, Some(wakeup.clone()))
                        .map(|h| (info.id, h))
                }) {
                    Ok(pair) => Ok(pair),
                    Err(_) => LocalPtyHandle::spawn(&spec, cols, rows, Some(wakeup))
                        .map(|h| (id.clone(), Box::new(h) as Box<dyn AttachHandle>)),
                }
            } else {
                LocalPtyHandle::spawn(&spec, cols, rows, Some(wakeup))
                    .map(|h| (id.clone(), Box::new(h) as Box<dyn AttachHandle>))
            };

        match attach_res {
            Ok((tab_id, attach)) => {
                let focus_handle = cx.focus_handle();
                focus_handle.focus(window, cx);
                let title = if preset.is_shell() {
                    spec.program.clone()
                } else {
                    preset.display_name().to_string()
                };
                self.open_terminal_tabs.push(OpenTerminalTab {
                    id: tab_id.clone(),
                    title: title.clone(),
                    preset,
                    worktree_path: wt_path,
                    state: AgentState::Working,
                    alive: true,
                    emulator: TerminalEmulator::new(cols as usize, rows as usize),
                    attach,
                    focus_handle,
                    measured_dims: std::rc::Rc::new(std::cell::Cell::new((cols, rows))),
                });
                self.active_center_tab = CenterTab::Terminal(tab_id);
                self.shell.set_active_pane(ActivePane::DiffOrMerge);
                self.status_message = format!("Started {title}");
            }
            Err(err) => {
                self.status_message = format!("Failed to start {}: {err}", spec.program);
            }
        }
        cx.notify();
    }

    pub(crate) fn close_center_terminal_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self.open_terminal_tabs.iter().position(|t| t.id == id) {
            let mut removed = self.open_terminal_tabs.remove(pos);
            let _ = removed.attach.detach();
        }
        if self.active_center_tab == CenterTab::Terminal(id.to_string()) {
            if let Some(last) = self.open_terminal_tabs.last() {
                self.active_center_tab = CenterTab::Terminal(last.id.clone());
            } else {
                self.active_center_tab = CenterTab::GitLog;
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_terminal_launcher(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        self.terminal_launcher_open = !self.terminal_launcher_open;
        if self.terminal_launcher_open {
            self.terminal_launcher_pos = (x, y);
            self.detected_agent_presets = detect_installed_presets();
        }
        cx.notify();
    }

    /// Compact Herdr-App-style `+` dropdown menu for launching Terminal, installed coding agents,
    /// or worktrees directly into a center interactive terminal tab.
    pub(crate) fn render_terminal_launcher_popover(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let (x, y) = self.terminal_launcher_pos;
        let menu_left = px((x - 16.0).max(8.0));
        let menu_top = px((y + 8.0).max(36.0));
        let presets = self.detected_agent_presets.clone();

        div()
            .id("terminal-launcher-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.terminal_launcher_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("terminal-launcher-menu")
                    .absolute()
                    .left(menu_left)
                    .top(menu_top)
                    .w(p.s(244.0))
                    .p(p.s(6.0))
                    .rounded(p.s(10.0))
                    .bg(rgb(t.panel_surface))
                    .border_1()
                    .border_color(rgb(t.popup_border))
                    .shadow(p.overlay_shadow())
                    .flex()
                    .flex_col()
                    .gap(p.s(2.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    // Plain shell terminal entry
                    .child(
                        div()
                            .id("launcher-item-terminal")
                            .h(p.s(30.0))
                            .px(p.s(10.0))
                            .rounded(p.s(6.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.launch_terminal_tab(AgentPreset::Terminal, window, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(
                                        div()
                                            .font_family(p.mono_font.clone())
                                            .text_color(rgb(t.text_secondary))
                                            .child(">_"),
                                    )
                                    .child("Terminal"),
                            )
                            .child(
                                div()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child("Ctrl+Shift+T"),
                            ),
                    )
                    // Section header: Start an agent
                    .child(
                        div()
                            .px(p.s(10.0))
                            .pt(p.s(6.0))
                            .pb(p.s(3.0))
                            .text_size(p.font(11.0))
                            .text_color(rgb(t.text_muted))
                            .child("Start an agent"),
                    )
                    .children(presets.into_iter().enumerate().map(|(idx, item)| {
                        let preset = item.preset;
                        let available = item.available;
                        let trailing = if let Some(digit) = item.shortcut_digit {
                            digit.to_string()
                        } else {
                            "not installed".to_string()
                        };
                        div()
                            .id(SharedString::from(format!("launcher-agent-{idx}")))
                            .h(p.s(30.0))
                            .px(p.s(10.0))
                            .rounded(p.s(6.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .when(available, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.launch_terminal_tab(preset, window, cx);
                                    }))
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(if available {
                                        t.text_primary
                                    } else {
                                        t.text_muted
                                    }))
                                    .child(preset.display_name()),
                            )
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(trailing),
                            )
                    }))
                    // Divider
                    .child(div().h(px(1.0)).my(p.s(4.0)).bg(rgb(t.hairline_border)))
                    // Worktree action
                    .child(
                        div()
                            .id("launcher-new-worktree")
                            .h(p.s(30.0))
                            .px(p.s(10.0))
                            .rounded(p.s(6.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .text_size(p.font(13.0))
                            .text_color(rgb(t.text_primary))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.terminal_launcher_open = false;
                                this.shell.active_left_panel =
                                    Some(graft_ui_shell::ToolPanel::Worktrees);
                                cx.notify();
                            }))
                            .child("New worktree..."),
                    ),
            )
            .into_any_element()
    }

    /// Render an active interactive GPUI terminal tab (`alacritty_terminal` + direct keystroke forwarding).
    pub(crate) fn render_terminal_tab_pane(
        &self,
        tab_id: &str,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = self.open_terminal_tabs.iter().find(|t| t.id == tab_id) else {
            return div().size_full().into_any_element();
        };

        let dark_mode = p.mode == IntUiMode::Dark;
        let term_bg = if dark_mode { 0x16171A } else { 0xFFFFFF };
        let cursor_bg = if dark_mode { 0xDFE1E5 } else { 0x1E1F22 };
        let snap = tab.emulator.snapshot(dark_mode);
        let focused = tab.focus_handle.is_focused(window);
        let tab_id_key = tab.id.clone();
        let tab_id_scroll = tab.id.clone();
        let tab_id_click = tab.id.clone();
        let line_h = p.s(19.0);
        let char_w = p.s(7.8);
        let line_h_px = f32::from(line_h).max(12.0);
        let char_w_px = f32::from(char_w).max(5.0);
        let pad_x_px = f32::from(p.s(28.0));
        let pad_y_px = f32::from(p.s(20.0));
        let dims_cell = tab.measured_dims.clone();
        let wake_tx_resize = self.agent_wake_tx.clone();
        let wake_id_resize = tab.id.clone();

        let resize_observer = canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, _, _| {
                let inner_w = (f32::from(bounds.size.width) - pad_x_px).max(char_w_px * 20.0);
                let inner_h = (f32::from(bounds.size.height) - pad_y_px).max(line_h_px * 4.0);
                let next_cols = (inner_w / char_w_px).floor().clamp(20.0, 400.0) as u16;
                let next_rows = (inner_h / line_h_px).floor().clamp(4.0, 200.0) as u16;
                let prev = dims_cell.get();
                if prev != (next_cols, next_rows) {
                    dims_cell.set((next_cols, next_rows));
                    let _ = wake_tx_resize.send(wake_id_resize.clone());
                }
            },
        )
        .absolute()
        .inset_0();

        div()
            .id(SharedString::from(format!("term-surface-{}", tab.id)))
            .relative()
            .track_focus(&tab.focus_handle)
            .size_full()
            .bg(rgb(term_bg))
            .px(p.s(14.0))
            .py(p.s(10.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family(p.mono_font.clone())
            .text_size(p.code_font(13.0))
            .child(resize_observer)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if let Some(t) = this
                        .open_terminal_tabs
                        .iter()
                        .find(|t| t.id == tab_id_click)
                    {
                        t.focus_handle.focus(window, cx);
                    }
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let delta_y: f32 = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => f32::from(pt.y) / 24.0,
                };
                let lines = (delta_y * 3.0).round() as i32;
                if let Some(t) = this
                    .open_terminal_tabs
                    .iter_mut()
                    .find(|t| t.id == tab_id_scroll)
                {
                    t.emulator.scroll_lines(lines);
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                let ks = &ev.keystroke;
                // Paste from clipboard on Ctrl+V / Cmd+V
                if (ks.modifiers.control || ks.modifiers.platform)
                    && ks.key.eq_ignore_ascii_case("v")
                {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                        && let Some(t) = this
                            .open_terminal_tabs
                            .iter_mut()
                            .find(|t| t.id == tab_id_key)
                    {
                        t.write_bytes(text.as_bytes());
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }

                if let Some(bytes) = encode_keystroke(ks)
                    && let Some(t) = this
                        .open_terminal_tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id_key)
                {
                    t.write_bytes(&bytes);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .children(snap.rows.into_iter().enumerate().map(|(row_idx, runs)| {
                let show_cursor = snap.cursor_visible && row_idx == snap.cursor_row;
                let cursor_left = char_w * (snap.cursor_col as f32);

                div()
                    .relative()
                    .w_full()
                    .h(line_h)
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .children(runs.into_iter().map(|run| {
                        div()
                            .text_color(rgb(run.fg))
                            .when_some(run.bg, |el, bg| el.bg(rgb(bg)))
                            .when(run.bold, |el| el.font_weight(FontWeight::BOLD))
                            .when(run.italic, |el| el.italic())
                            .when(run.underline, |el| el.underline())
                            .child(run.text)
                    }))
                    .when(show_cursor, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(p.s(1.0))
                                .left(cursor_left)
                                .w(char_w)
                                .h(line_h - p.s(2.0))
                                .when(focused, |c| c.bg(rgb(cursor_bg)).opacity(0.75))
                                .when(!focused, |c| c.border_1().border_color(rgb(cursor_bg))),
                        )
                    })
            }))
            .into_any_element()
    }
}
