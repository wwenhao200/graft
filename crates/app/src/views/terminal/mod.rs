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
    /// Latest canvas origin `(x, y)` in window coordinates for mouse-to-cell hit testing.
    pub last_origin: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    /// Latest measured monospace cell size `(cell_w, cell_h)` in logical pixels.
    pub last_cell_size: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    /// Active text selection anchor `(row, col)` in viewport coordinates.
    pub selection_anchor: Option<(usize, usize)>,
    /// Active text selection head `(row, col)` in viewport coordinates.
    pub selection_head: Option<(usize, usize)>,
    /// Whether the user is actively dragging a left-button mouse selection.
    pub selecting: bool,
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
        self.clear_selection();
        self.invalidate_snapshot();
        let _ = self.attach.resize(cols, rows);
    }

    fn hit_test_cell(&self, pos: Point<Pixels>) -> (usize, usize) {
        let (ox, oy) = self.last_origin.get();
        let (cw, ch) = self.last_cell_size.get();
        let cw = cw.max(5.0);
        let ch = ch.max(12.0);
        let max_col = self.emulator.cols().saturating_sub(1);
        let max_row = self.emulator.rows().saturating_sub(1);
        let col = (((f32::from(pos.x) - ox) / cw).floor().max(0.0) as usize).min(max_col);
        let row = (((f32::from(pos.y) - oy) / ch).floor().max(0.0) as usize).min(max_row);
        (row, col)
    }

    fn normalized_selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = (self.selection_anchor?, self.selection_head?);
        if a <= b { Some((a, b)) } else { Some((b, a)) }
    }

    fn clear_selection(&mut self) {
        self.selection_anchor = None;
        self.selection_head = None;
        self.selecting = false;
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((start, end)) = self.normalized_selection() else {
            return false;
        };
        let text = self.emulator.extract_text_range(start, end);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }
}

impl Render for TerminalPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let dark_mode = p.mode == IntUiMode::Dark;
        let term_bg = if dark_mode { 0x16171A } else { 0xFFFFFF };
        let default_fg = if dark_mode { 0xDFE1E5 } else { 0x1E1F22 };
        let cursor_bg = if dark_mode { 0xDFE1E5 } else { 0x1E1F22 };
        let selection_bg = if dark_mode {
            rgba(0x3574F066)
        } else {
            rgba(0x3574F044)
        };
        let snap = self.snapshot_cached(dark_mode);
        let focused = self.focus_handle.is_focused(window);
        let code_font_size = p.code_font(13.0);
        let mono_family = p.mono_font.clone();
        let base_font = Font {
            family: mono_family.clone(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        // Measure true monospace glyph advance from DirectWrite / CoreText so box-drawing
        // borders and right-edge alignment match the real PTY column count exactly.
        let sample_run = TextRun {
            len: 10,
            font: base_font.clone(),
            color: rgb(default_fg).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let sample = window.text_system().shape_line(
            SharedString::from("MMMMMMMMMM"),
            code_font_size,
            &[sample_run],
            None,
        );
        let cell_w = (sample.width / 10.0).max(px(5.0));
        let cell_h = px((f32::from(code_font_size) * 1.38).round().max(14.0));
        let cell_w_px = f32::from(cell_w);
        let cell_h_px = f32::from(cell_h);
        self.last_cell_size.set((cell_w_px, cell_h_px));

        let dims_cell = self.measured_dims.clone();
        let origin_cell = self.last_origin.clone();
        let wake_tx_resize = self.wake_tx.clone();
        let wake_id_resize = self.id.clone();
        let selection = self.normalized_selection();

        let grid_canvas = canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, window, cx| {
                origin_cell.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));

                let inner_w = f32::from(bounds.size.width).max(cell_w_px * 20.0);
                let inner_h = f32::from(bounds.size.height).max(cell_h_px * 4.0);
                let next_cols = (inner_w / cell_w_px).floor().clamp(20.0, 400.0) as u16;
                let next_rows = (inner_h / cell_h_px).floor().clamp(4.0, 200.0) as u16;
                let prev = dims_cell.get();
                if prev != (next_cols, next_rows) {
                    dims_cell.set((next_cols, next_rows));
                    let _ = wake_tx_resize.send(wake_id_resize.clone());
                }

                let origin_x = bounds.origin.x;
                let origin_y = bounds.origin.y;

                // 1. Paint cell backgrounds and cursor quads first.
                for (row_idx, runs) in snap.rows.iter().enumerate() {
                    let y = origin_y + cell_h * row_idx as f32;
                    for run in runs {
                        let x = origin_x + cell_w * run.start_col as f32;
                        let w = cell_w * run.cell_count.max(1) as f32;
                        if run.is_cursor {
                            let rect = Bounds::new(point(x, y), size(w, cell_h));
                            if focused {
                                window.paint_quad(fill(rect, rgb(cursor_bg)));
                            } else {
                                window.paint_quad(quad(
                                    rect,
                                    Corners::default(),
                                    Hsla::transparent_black(),
                                    Edges::all(px(1.0)),
                                    rgb(cursor_bg),
                                    BorderStyle::Solid,
                                ));
                            }
                        } else if let Some(bg) = run.bg {
                            let rect = Bounds::new(point(x, y), size(w, cell_h));
                            window.paint_quad(fill(rect, rgb(bg)));
                        }
                    }
                }

                // 2. Paint active mouse text selection highlight.
                if let Some(((r0, c0), (r1, c1))) = selection {
                    let max_row = snap.rows_count.saturating_sub(1);
                    let max_col = snap.cols.saturating_sub(1);
                    let r0 = r0.min(max_row);
                    let r1 = r1.min(max_row);
                    for row_idx in r0..=r1 {
                        let col_start = if row_idx == r0 { c0.min(max_col) } else { 0 };
                        let col_end = if row_idx == r1 {
                            c1.min(max_col)
                        } else {
                            max_col
                        };
                        if col_end >= col_start {
                            let x = origin_x + cell_w * col_start as f32;
                            let y = origin_y + cell_h * row_idx as f32;
                            let w = cell_w * (col_end - col_start + 1) as f32;
                            window.paint_quad(fill(
                                Bounds::new(point(x, y), size(w, cell_h)),
                                selection_bg,
                            ));
                        }
                    }
                }

                // 3. Paint monospace text runs locked to exact cell columns.
                let text_system = window.text_system().clone();
                for (row_idx, runs) in snap.rows.iter().enumerate() {
                    let y = origin_y + cell_h * row_idx as f32;
                    for run in runs {
                        if run.text.is_empty() || run.text.bytes().all(|b| b == b' ') {
                            continue;
                        }
                        let fg_color = if run.is_cursor && focused {
                            rgb(term_bg)
                        } else {
                            rgb(run.fg)
                        };
                        let font = Font {
                            family: mono_family.clone(),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: if run.bold {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            },
                            style: if run.italic {
                                FontStyle::Italic
                            } else {
                                FontStyle::Normal
                            },
                        };
                        let underline = run.underline.then(|| UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(fg_color.into()),
                            wavy: false,
                        });
                        let text_run = TextRun {
                            len: run.text.len(),
                            font,
                            color: fg_color.into(),
                            background_color: None,
                            underline,
                            strikethrough: None,
                        };
                        let is_wide = run.cell_count > run.text.chars().count();
                        let force_width = if is_wide { None } else { Some(cell_w) };
                        let shaped = text_system.shape_line(
                            SharedString::from(run.text.clone()),
                            code_font_size,
                            &[text_run],
                            force_width,
                        );
                        let pos = point(origin_x + cell_w * run.start_col as f32, y);
                        let _ = shaped.paint(pos, cell_h, TextAlign::Left, None, window, cx);
                    }
                }
            },
        )
        .size_full();

        div()
            .id(SharedString::from(format!("term-surface-{}", self.id)))
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .rounded_b(p.s(graft_ui_shell::ISLAND_RADIUS_PX as f32))
            .bg(rgb(term_bg))
            .px(p.s(12.0))
            .py(p.s(8.0))
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.focus_handle.focus(window, cx);
                    let cell = this.hit_test_cell(ev.position);
                    if ev.click_count >= 3 {
                        let max_col = this.emulator.cols().saturating_sub(1);
                        this.selection_anchor = Some((cell.0, 0));
                        this.selection_head = Some((cell.0, max_col));
                        this.selecting = false;
                    } else if ev.click_count == 2 {
                        let (left, right) = this.emulator.word_bounds_at(cell.0, cell.1);
                        this.selection_anchor = Some((cell.0, left));
                        this.selection_head = Some((cell.0, right));
                        this.selecting = false;
                    } else {
                        this.selection_anchor = Some(cell);
                        this.selection_head = Some(cell);
                        this.selecting = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.selecting && ev.dragging() {
                    let cell = this.hit_test_cell(ev.position);
                    if this.selection_head != Some(cell) {
                        this.selection_head = Some(cell);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    if this.selecting {
                        this.selecting = false;
                        let cell = this.hit_test_cell(ev.position);
                        this.selection_head = Some(cell);
                        if this.selection_anchor == this.selection_head {
                            this.clear_selection();
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    if this.copy_selection(cx) {
                        this.clear_selection();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let delta_y: f32 = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => f32::from(pt.y) / 24.0,
                };
                let lines = (delta_y * 3.0).round() as i32;
                this.emulator.scroll_lines(lines);
                this.clear_selection();
                this.invalidate_snapshot();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let ks = &ev.keystroke;
                // Copy selection on Ctrl+Shift+C / Cmd+C, or Ctrl+C when a selection is active.
                if ((ks.modifiers.control && ks.modifiers.shift) || ks.modifiers.platform)
                    && ks.key.eq_ignore_ascii_case("c")
                    && this.copy_selection(cx)
                {
                    cx.stop_propagation();
                    return;
                }
                if ks.modifiers.control
                    && !ks.modifiers.shift
                    && !ks.modifiers.alt
                    && !ks.modifiers.platform
                    && ks.key.eq_ignore_ascii_case("c")
                    && this.selection_anchor.is_some()
                    && this.copy_selection(cx)
                {
                    this.clear_selection();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // Paste from clipboard on Ctrl+V / Cmd+V / Ctrl+Shift+V
                if (ks.modifiers.control || ks.modifiers.platform)
                    && ks.key.eq_ignore_ascii_case("v")
                {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        this.clear_selection();
                        this.write_bytes(text.as_bytes(), cx);
                        cx.stop_propagation();
                    }
                    return;
                }

                if let Some(bytes) = encode_keystroke(ks) {
                    this.clear_selection();
                    this.write_bytes(&bytes, cx);
                    cx.stop_propagation();
                }
            }))
            .child(grid_canvas)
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
                            last_origin: std::rc::Rc::new(std::cell::Cell::new((0.0, 0.0))),
                            last_cell_size: std::rc::Rc::new(std::cell::Cell::new((8.0, 18.0))),
                            selection_anchor: None,
                            selection_head: None,
                            selecting: false,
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
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.terminal_launcher_open = false;
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.terminal_launcher_open = false;
                cx.notify();
            }))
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
                    .on_mouse_down(MouseButton::Right, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_scroll(|_, _, cx| {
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
