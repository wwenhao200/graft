// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod emulator;
pub mod input;

use crate::views::terminal::emulator::{TerminalEmulator, TerminalSnapshot};
use crate::views::terminal::input::encode_keystroke;
use crate::workbench::{CenterTab, GraftWindow};
use gpui_kit::component::theme::Theme;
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
use tokio::sync::mpsc;

/// Outcome of draining a terminal's PTY/herdr-core stream.
/// `grid_changed` only re-renders the isolated `TerminalPaneView` entity;
/// `metadata_changed` additionally notifies `GraftWindow` so tab dots and Agents badges update.
#[derive(Debug, Clone, Copy)]
pub struct TerminalDrainOutcome {
    pub metadata_changed: bool,
    pub state: AgentState,
    pub alive: bool,
}

/// Independent GPUI `Entity` owning the interactive terminal emulator, PTY attach handle,
/// focus handle, snapshot cache, and input/scroll listeners.
///
/// Isolating terminal rendering into its own entity ensures high-frequency PTY output,
/// typing, and scrollback only repaint this terminal subtree instead of rebuilding the
/// entire `GraftWindow` tree (toolbar, sidebar, commit log, diff, tab bar, status bar).
pub struct TerminalPaneView {
    pub id: String,
    pub state: AgentState,
    pub alive: bool,
    pub emulator: TerminalEmulator,
    pub attach: Box<dyn AttachHandle>,
    pub focus_handle: FocusHandle,
    /// Latest viewport-measured `(cols, rows)` written by the paint-time bounds observer.
    pub measured_dims: std::rc::Rc<std::cell::Cell<(u16, u16)>>,
    /// Cached grid snapshot `(dark_mode, snapshot)` invalidated on PTY output/resize/scroll.
    pub cached_snapshot: std::cell::RefCell<Option<(bool, std::rc::Rc<TerminalSnapshot>)>>,
    /// Wakeup sender used by the paint-time resize observer to trigger an async PTY resize.
    pub wake_tx: mpsc::UnboundedSender<String>,
    detached: bool,
}

impl Drop for TerminalPaneView {
    fn drop(&mut self) {
        self.detach();
    }
}

impl TerminalPaneView {
    pub fn invalidate_snapshot(&self) {
        self.cached_snapshot.borrow_mut().take();
    }

    pub fn snapshot_cached(&self, dark_mode: bool) -> std::rc::Rc<TerminalSnapshot> {
        if let Some((cached_dark, snap)) = self.cached_snapshot.borrow().as_ref()
            && *cached_dark == dark_mode
        {
            return std::rc::Rc::clone(snap);
        }
        let snap = std::rc::Rc::new(self.emulator.snapshot(dark_mode));
        *self.cached_snapshot.borrow_mut() = Some((dark_mode, std::rc::Rc::clone(&snap)));
        snap
    }

    pub fn detach(&mut self) {
        if !self.detached {
            self.detached = true;
            let _ = self.attach.detach();
        }
    }

    /// Drain all pending chunks from the underlying `herdr-core` or local PTY stream into the
    /// `alacritty_terminal` grid, apply any pending viewport resize, and notify ONLY this
    /// terminal entity if anything changed.
    pub fn drain_stream(&mut self, cx: &mut Context<Self>) -> TerminalDrainOutcome {
        let mut grid_changed = false;
        let mut metadata_changed = false;
        let (target_cols, target_rows) = self.measured_dims.get();
        if target_cols >= 20
            && target_rows >= 4
            && (self.emulator.cols() != target_cols as usize
                || self.emulator.rows() != target_rows as usize)
        {
            self.resize_pty(target_cols, target_rows);
            grid_changed = true;
        }
        let chunks = self.attach.poll_chunks();
        if !chunks.is_empty() {
            for chunk in chunks {
                match chunk {
                    TerminalAttachChunk::Output(bytes) => {
                        self.emulator.feed(&bytes);
                        grid_changed = true;
                    }
                    TerminalAttachChunk::Resized { cols, rows } => {
                        self.emulator.resize(cols as usize, rows as usize);
                        grid_changed = true;
                    }
                    TerminalAttachChunk::StateChanged(next) => {
                        if self.state != next {
                            self.state = next;
                            metadata_changed = true;
                        }
                    }
                    TerminalAttachChunk::Closed(_) => {
                        if self.alive {
                            self.alive = false;
                            metadata_changed = true;
                        }
                        if self.state == AgentState::Working {
                            self.state = AgentState::Done;
                            metadata_changed = true;
                        }
                    }
                }
            }
            if grid_changed {
                self.invalidate_snapshot();
            }
        }
        if grid_changed || metadata_changed {
            cx.notify();
        }
        TerminalDrainOutcome {
            metadata_changed,
            state: self.state,
            alive: self.alive,
        }
    }

    pub fn write_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if self.alive {
            self.emulator.scroll_to_bottom();
            self.invalidate_snapshot();
            let _ = self.attach.write_raw(bytes);
            cx.notify();
        }
    }

    pub fn resize_pty(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(20);
        let rows = rows.max(4);
        if self.emulator.cols() == cols as usize && self.emulator.rows() == rows as usize {
            return;
        }
        self.emulator.resize(cols as usize, rows as usize);
        self.invalidate_snapshot();
        let _ = self.attach.resize(cols, rows);
    }
}

impl Render for TerminalPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let dark_mode = p.mode == IntUiMode::Dark;
        let term_bg = if dark_mode { 0x16171A } else { 0xFFFFFF };
        let cursor_bg = if dark_mode { 0xDFE1E5 } else { 0x1E1F22 };
        let snap = self.snapshot_cached(dark_mode);
        let focused = self.focus_handle.is_focused(window);
        let code_font_size = p.code_font(13.0);
        let line_h = p.s(19.0);
        let char_w = px((f32::from(code_font_size) * 0.6).max(5.0));
        let line_h_px = f32::from(line_h).max(12.0);
        let char_w_px = f32::from(char_w).max(5.0);
        let pad_x_px = f32::from(p.s(28.0));
        let pad_y_px = f32::from(p.s(20.0));
        let dims_cell = self.measured_dims.clone();
        let wake_tx_resize = self.wake_tx.clone();
        let wake_id_resize = self.id.clone();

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
            .id(SharedString::from(format!("term-surface-{}", self.id)))
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .rounded_b(p.s(graft_ui_shell::ISLAND_RADIUS_PX as f32))
            .bg(rgb(term_bg))
            .px(p.s(14.0))
            .py(p.s(10.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family(p.mono_font.clone())
            .text_size(code_font_size)
            .child(resize_observer)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let delta_y: f32 = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => f32::from(pt.y) / 24.0,
                };
                let lines = (delta_y * 3.0).round() as i32;
                this.emulator.scroll_lines(lines);
                this.invalidate_snapshot();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let ks = &ev.keystroke;
                // Paste from clipboard on Ctrl+V / Cmd+V
                if (ks.modifiers.control || ks.modifiers.platform)
                    && ks.key.eq_ignore_ascii_case("v")
                {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        this.write_bytes(text.as_bytes(), cx);
                        cx.stop_propagation();
                    }
                    return;
                }

                if let Some(bytes) = encode_keystroke(ks) {
                    this.write_bytes(&bytes, cx);
                    cx.stop_propagation();
                }
            }))
            .children(snap.rows.iter().map(|runs| {
                div()
                    .w_full()
                    .h(line_h)
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .children(runs.iter().map(|run| {
                        if run.is_cursor {
                            div()
                                .min_w(char_w)
                                .h(line_h - p.s(2.0))
                                .flex()
                                .items_center()
                                .when(focused, |c| c.bg(rgb(cursor_bg)).text_color(rgb(term_bg)))
                                .when(!focused, |c| {
                                    c.text_color(rgb(run.fg))
                                        .border_1()
                                        .border_color(rgb(cursor_bg))
                                })
                                .when(run.bold, |el| el.font_weight(FontWeight::BOLD))
                                .when(run.italic, |el| el.italic())
                                .when(run.underline, |el| el.underline())
                                .child(run.text.clone())
                        } else {
                            div()
                                .text_color(rgb(run.fg))
                                .when_some(run.bg, |el, bg| el.bg(rgb(bg)))
                                .when(run.bold, |el| el.font_weight(FontWeight::BOLD))
                                .when(run.italic, |el| el.italic())
                                .when(run.underline, |el| el.underline())
                                .child(run.text.clone())
                        }
                    }))
            }))
    }
}

/// Live interactive terminal/agent tab hosted in Graft's center workspace.
/// Holds lightweight tab metadata alongside its isolated `Entity<TerminalPaneView>`.
pub struct OpenTerminalTab {
    pub id: String,
    pub title: String,
    #[allow(dead_code)]
    pub preset: AgentPreset,
    pub worktree_path: PathBuf,
    pub state: AgentState,
    pub alive: bool,
    pub view: Entity<TerminalPaneView>,
}

impl OpenTerminalTab {
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let fh = self.view.read(cx).focus_handle.clone();
        fh.focus(window, cx);
    }

    pub fn write_bytes(&self, bytes: &[u8], cx: &mut App) {
        self.view.update(cx, |pane, cx| pane.write_bytes(bytes, cx));
    }

    pub fn detach(&self, cx: &mut App) {
        self.view.update(cx, |pane, _| pane.detach());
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

        let title = if preset.is_shell() {
            spec.program.clone()
        } else {
            preset.display_name().to_string()
        };
        self.status_message = format!("Starting {title}...");
        cx.notify();

        let cols: u16 = 110;
        let rows: u16 = 32;
        let wake_tx = self.agent_wake_tx.clone();
        let runtime = Arc::clone(&self.herdr_runtime);
        let bg_rt = Arc::clone(&self.bg_rt);
        let window_handle = window.window_handle();

        cx.spawn(async move |this, cx| {
            let attach_res: std::io::Result<(String, Box<dyn AttachHandle>)> =
                crate::workbench::run_bg(&bg_rt, async move {
                    tokio::task::spawn_blocking(move || {
                        let make_wakeup = |target_id: String| -> Arc<dyn Fn() + Send + Sync> {
                            let wake_tx = wake_tx.clone();
                            Arc::new(move || {
                                let _ = wake_tx.send(target_id.clone());
                            })
                        };
                        if runtime.kind() == RuntimeKind::HerdrCore {
                            match runtime.launch(&spec).and_then(|info| {
                                let wake = make_wakeup(info.id.clone());
                                runtime
                                    .attach(&info.id, cols, rows, Some(wake))
                                    .map(|h| (info.id, h))
                            }) {
                                Ok(pair) => Ok(pair),
                                Err(_) => {
                                    let wake = make_wakeup(id.clone());
                                    LocalPtyHandle::spawn(&spec, cols, rows, Some(wake))
                                        .map(|h| (id.clone(), Box::new(h) as Box<dyn AttachHandle>))
                                }
                            }
                        } else {
                            let wake = make_wakeup(id.clone());
                            LocalPtyHandle::spawn(&spec, cols, rows, Some(wake))
                                .map(|h| (id.clone(), Box::new(h) as Box<dyn AttachHandle>))
                        }
                    })
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
                })
                .await
                .unwrap_or_else(|e| Err(std::io::Error::other(e)));

            let _ = this.update(cx, |this, cx| {
                match attach_res {
                    Ok((tab_id, attach)) => {
                        let wake_tx_pane = this.agent_wake_tx.clone();
                        let tab_id_pane = tab_id.clone();
                        let view = cx.new(|cx| TerminalPaneView {
                            id: tab_id_pane,
                            state: AgentState::Working,
                            alive: true,
                            emulator: TerminalEmulator::new(cols as usize, rows as usize),
                            attach,
                            focus_handle: cx.focus_handle(),
                            measured_dims: std::rc::Rc::new(std::cell::Cell::new((cols, rows))),
                            cached_snapshot: std::cell::RefCell::new(None),
                            wake_tx: wake_tx_pane,
                            detached: false,
                        });
                        let fh_focus = view.read(cx).focus_handle.clone();
                        let _ = window_handle.update(cx, |_, window, cx| {
                            fh_focus.focus(window, cx);
                        });
                        this.open_terminal_tabs.push(OpenTerminalTab {
                            id: tab_id.clone(),
                            title: title.clone(),
                            preset,
                            worktree_path: wt_path,
                            state: AgentState::Working,
                            alive: true,
                            view,
                        });
                        this.active_center_tab = CenterTab::Terminal(tab_id);
                        this.shell.set_active_pane(ActivePane::DiffOrMerge);
                        this.status_message = format!("Started {title}");
                    }
                    Err(err) => {
                        this.status_message = format!("Failed to start {title}: {err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn close_center_terminal_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self.open_terminal_tabs.iter().position(|t| t.id == id) {
            let removed = self.open_terminal_tabs.remove(pos);
            removed.detach(cx);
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

    /// Embed the isolated GPUI `Entity<TerminalPaneView>` for the active terminal tab.
    pub(crate) fn render_terminal_tab_pane(&self, tab_id: &str) -> AnyElement {
        let Some(tab) = self.open_terminal_tabs.iter().find(|t| t.id == tab_id) else {
            return div().size_full().into_any_element();
        };
        tab.view.clone().into_any_element()
    }
}
