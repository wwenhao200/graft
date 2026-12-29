// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod emulator;
pub mod input;
pub mod sprites;

use crate::views::terminal::emulator::{
    TerminalCursorShape, TerminalEmulator, TerminalLink, TerminalLinkTarget, TerminalSnapshot,
};
use crate::views::terminal::input::{encode_keystroke, is_plain_text_keystroke};
use crate::workbench::{CenterTab, GraftWindow};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_agent_manager::presets::{AgentPreset, detect_installed_presets};
use graft_agent_manager::pty::LocalPtyHandle;
use graft_agent_manager::runtime::{AttachHandle, RuntimeKind, TerminalAttachChunk};
use graft_agent_manager::state::AgentState;
use graft_i18n::translate;
use graft_theme_intui::IntUiMode;
use graft_ui_shell::ActivePane;
use graft_ui_shell::components::{
    IntButton, IntButtonVariant, IntContextMenu, IntMenuItem, IntUiPalette,
};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Host-level action emitted by `TerminalPaneView` and dispatched by `GraftWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalPaneAction {
    OpenFile { path: String, line: Option<usize> },
    Restart(String),
    Close(String),
}

/// Outcome of draining a terminal's PTY/herdr-core stream.
/// `grid_changed` only re-renders the isolated `TerminalPaneView` entity;
/// `metadata_changed` additionally notifies `GraftWindow` so tab dots and Agents badges update.
#[derive(Debug, Clone)]
pub struct TerminalDrainOutcome {
    pub metadata_changed: bool,
    pub state: AgentState,
    pub alive: bool,
    pub pending_actions: Vec<TerminalPaneAction>,
}

/// Maximum number of shaped terminal rows retained in `TerminalShapedLineCache`.
const MAX_TERMINAL_SHAPED_ROWS: usize = 256;

/// Font and DPI context key for `TerminalShapedLineCache` invalidation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShapedFontContext {
    pub font_family: SharedString,
    pub font_size_bits: u32,
    pub cell_w_bits: u32,
    pub scale_factor_bits: u32,
}

/// Pre-shaped or geometric-sprite segment belonging to a cached terminal row.
pub(crate) enum CachedRowSegment {
    Shaped {
        start_col: usize,
        x_offset: Pixels,
        shaped: std::rc::Rc<ShapedLine>,
    },
    Sprite {
        col: usize,
        ch: char,
        color: Hsla,
    },
}

struct CachedTerminalRow {
    segments: Vec<CachedRowSegment>,
    last_frame: u64,
}

/// Per-row `ShapedLine` cache for `TerminalPaneView`'s canvas renderer.
///
/// Unchanged rows (and vertically scrolled rows with identical content/attributes)
/// reuse previously shaped `ShapedLine` instances with zero `text_system.shape_line`
/// calls; font family, size, cell width, or DPI changes invalidate the cache automatically.
#[derive(Default)]
pub struct TerminalShapedLineCache {
    context: Option<ShapedFontContext>,
    cached_cell_metrics: Option<(SharedString, u32, u32, Pixels, Pixels)>,
    frame_gen: u64,
    rows: std::collections::HashMap<u64, CachedTerminalRow>,
}

impl TerminalShapedLineCache {
    pub fn measure_cell_metrics(
        &mut self,
        font_family: &SharedString,
        code_font_size: Pixels,
        scale_factor: f32,
        base_font: &Font,
        default_fg: u32,
        text_system: &WindowTextSystem,
    ) -> (Pixels, Pixels) {
        let size_bits = f32::from(code_font_size).to_bits();
        let scale_bits = scale_factor.to_bits();
        if let Some((fam, s_bits, sc_bits, cw, ch)) = &self.cached_cell_metrics
            && fam == font_family
            && *s_bits == size_bits
            && *sc_bits == scale_bits
        {
            return (*cw, *ch);
        }
        let sample_run = TextRun {
            len: 10,
            font: base_font.clone(),
            color: rgb(default_fg).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let sample = text_system.shape_line(
            SharedString::from("MMMMMMMMMM"),
            code_font_size,
            &[sample_run],
            None,
        );
        let raw_cell_w = (f32::from(sample.width) / 10.0).max(5.0);
        let cell_w = if scale_factor > 0.0 {
            px((raw_cell_w * scale_factor).ceil() / scale_factor)
        } else {
            px(raw_cell_w.ceil())
        };
        let cell_h = px((f32::from(code_font_size) * 1.38).round().max(14.0));
        self.cached_cell_metrics =
            Some((font_family.clone(), size_bits, scale_bits, cell_w, cell_h));
        (cell_w, cell_h)
    }

    pub(crate) fn begin_frame(&mut self, ctx: ShapedFontContext) {
        if self.context.as_ref() != Some(&ctx) {
            self.rows.clear();
            self.context = Some(ctx);
        }
        self.frame_gen = self.frame_gen.wrapping_add(1);
    }

    pub(crate) fn get_or_shape_row(
        &mut self,
        row_hash: u64,
        build: impl FnOnce() -> Vec<CachedRowSegment>,
    ) -> &[CachedRowSegment] {
        let frame_gen = self.frame_gen;
        if !self.rows.contains_key(&row_hash) {
            if self.rows.len() >= MAX_TERMINAL_SHAPED_ROWS {
                self.rows.retain(|_, v| v.last_frame == frame_gen);
                if self.rows.len() >= MAX_TERMINAL_SHAPED_ROWS {
                    self.rows.clear();
                }
            }
            let segments = build();
            self.rows.insert(
                row_hash,
                CachedTerminalRow {
                    segments,
                    last_frame: frame_gen,
                },
            );
        }
        let entry = self
            .rows
            .get_mut(&row_hash)
            .expect("terminal row hash just inserted");
        entry.last_frame = frame_gen;
        &entry.segments
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }
}

/// Deterministic 64-bit FNV-1a hash of a terminal row's visible runs and cursor-invert state.
pub(crate) fn terminal_row_hash(
    runs: &[emulator::StyledRun],
    focused: bool,
    cursor_shape: TerminalCursorShape,
    term_bg: u32,
) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    let invert_block = focused && cursor_shape == TerminalCursorShape::Block;
    for run in runs {
        if run.text.is_empty() || run.text.bytes().all(|b| b == b' ') {
            continue;
        }
        let eff_fg = if run.is_cursor && invert_block {
            term_bg
        } else {
            run.fg
        };
        let flags =
            u8::from(run.bold) | (u8::from(run.italic) << 1) | (u8::from(run.underline) << 2);
        mix(&mut h, &(run.start_col as u64).to_le_bytes());
        mix(&mut h, &(run.cell_count as u64).to_le_bytes());
        mix(&mut h, &eff_fg.to_le_bytes());
        mix(&mut h, &[flags]);
        mix(&mut h, &(run.text.len() as u64).to_le_bytes());
        mix(&mut h, run.text.as_bytes());
    }
    h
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
    /// Active IME composition pre-edit text (for CJK input methods).
    pub ime_preedit: String,
    /// Active right-click context menu anchor position `(x, y)` relative to the terminal surface.
    pub context_menu_pos: Option<(f32, f32)>,
    /// Whether the in-terminal scrollback search bar (`Ctrl+Shift+F`) is open.
    pub search_open: bool,
    /// Current scrollback search query string.
    pub search_query: String,
    /// Cached scrollback search matches `(grid_line, start_col, cell_len)`.
    pub search_matches: Vec<(i32, usize, usize)>,
    /// Active match index in `search_matches`.
    pub search_active_idx: usize,
    /// Optional exit code reported when the underlying process terminates.
    pub exit_code: Option<i32>,
    /// Currently hovered `Ctrl+Click` / `Cmd+Click` link `(viewport_row, link)`.
    pub hovered_link: Option<(usize, TerminalLink)>,
    /// Outbound host actions (e.g. open file:line, restart, close) drained by `GraftWindow`.
    pub pending_actions: Vec<TerminalPaneAction>,
    /// Cached grid snapshot `(dark_mode, snapshot)` invalidated on PTY output/resize/scroll.
    pub cached_snapshot: std::cell::RefCell<Option<(bool, std::rc::Rc<TerminalSnapshot>)>>,
    /// Per-row `ShapedLine` cache avoiding redundant text shaping for unchanged rows.
    pub shaped_cache: std::rc::Rc<std::cell::RefCell<TerminalShapedLineCache>>,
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
                    TerminalAttachChunk::Closed(code) => {
                        self.exit_code = code;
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
        let pending_actions = std::mem::take(&mut self.pending_actions);
        TerminalDrainOutcome {
            metadata_changed,
            state: self.state,
            alive: self.alive,
            pending_actions,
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

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() || !self.alive {
            return;
        }
        self.clear_selection();
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.emulator.bracketed_paste_enabled() {
            // Strip any embedded bracketed-paste terminator to prevent escape injection.
            let safe = normalized.replace("\x1b[201~", "");
            let mut payload = Vec::with_capacity(safe.len() + 12);
            payload.extend_from_slice(b"\x1b[200~");
            payload.extend_from_slice(safe.as_bytes());
            payload.extend_from_slice(b"\x1b[201~");
            self.write_bytes(&payload, cx);
        } else {
            self.write_bytes(normalized.as_bytes(), cx);
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let max_row = self.emulator.rows().saturating_sub(1);
        let max_col = self.emulator.cols().saturating_sub(1);
        self.selection_anchor = Some((0, 0));
        self.selection_head = Some((max_row, max_col));
        self.selecting = false;
        cx.notify();
    }

    fn send_mouse_event(
        &mut self,
        button_code: u8,
        col: usize,
        row: usize,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.alive {
            return;
        }
        let c = col + 1;
        let r = row + 1;
        if self.emulator.sgr_mouse_enabled() {
            let suffix = if pressed { 'M' } else { 'm' };
            let seq = format!("\x1b[<{button_code};{c};{r}{suffix}");
            let _ = self.attach.write_raw(seq.as_bytes());
        } else if pressed && c <= 223 && r <= 223 {
            let seq = [
                0x1b,
                b'[',
                b'M',
                button_code + 32,
                (c as u8) + 32,
                (r as u8) + 32,
            ];
            let _ = self.attach.write_raw(&seq);
        }
        cx.notify();
    }

    fn refresh_search_matches(&mut self, jump_to_active: bool) {
        self.search_matches = self.emulator.search_scrollback(&self.search_query);
        if self.search_matches.is_empty() {
            self.search_active_idx = 0;
            return;
        }
        if self.search_active_idx >= self.search_matches.len() {
            self.search_active_idx = self.search_matches.len() - 1;
        }
        if jump_to_active {
            let line = self.search_matches[self.search_active_idx].0;
            self.emulator.scroll_to_line(line);
            self.invalidate_snapshot();
        }
    }

    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.search_matches.is_empty() {
            self.refresh_search_matches(true);
            cx.notify();
            return;
        }
        let len = self.search_matches.len() as isize;
        let next = (self.search_active_idx as isize + delta).rem_euclid(len) as usize;
        self.search_active_idx = next;
        let line = self.search_matches[next].0;
        self.emulator.scroll_to_line(line);
        self.invalidate_snapshot();
        cx.notify();
    }
}

/// Open an HTTP(S) URL in the OS default browser without blocking the UI thread.
fn open_url_in_system_browser(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/C", "start", "", url]);
        let _ = cmd.spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Adapted from `herdrdev/herdr-app`: force-width shaping moves glyph origins, but does not
/// shrink oversized fallback glyphs (e.g., geometric symbols `◐`, `❯` from DirectWrite CJK
/// fallback fonts). When a single-cell non-ASCII character is missing from the primary font
/// and shapes wider than `cell_w`, scale its font size down so it fits cleanly inside 1 cell.
fn fallback_size(
    ch: char,
    font: &Font,
    font_size: Pixels,
    cell_w: Pixels,
    ts: &WindowTextSystem,
) -> Option<Pixels> {
    if ch.is_ascii() {
        return None;
    }
    let primary = ts.resolve_font(font);
    if let Ok(adv) = ts.advance(primary, font_size, ch)
        && f32::from(adv.width) <= f32::from(cell_w) * 1.05
    {
        return None;
    }
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    let run = TextRun {
        len: s.len(),
        font: font.clone(),
        ..Default::default()
    };
    let line = ts.shape_line(SharedString::from(s.to_owned()), font_size, &[run], None);
    let line_w = f32::from(line.width);
    let target_w = f32::from(cell_w);
    (line_w > target_w && line_w > 0.0).then(|| font_size * (target_w / line_w))
}

fn is_sprite_char(ch: char) -> bool {
    let mut buf = [0u8; 4];
    sprites::is_sprite(ch.encode_utf8(&mut buf))
}

impl EntityInputHandler for TerminalPaneView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.ime_preedit.is_empty() {
            return None;
        }
        let utf16: Vec<u16> = self.ime_preedit.encode_utf16().collect();
        let start = range.start.min(utf16.len());
        let end = range.end.min(utf16.len());
        String::from_utf16(&utf16[start..end]).ok()
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self.ime_preedit.encode_utf16().count();
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        if self.ime_preedit.is_empty() {
            None
        } else {
            Some(0..self.ime_preedit.encode_utf16().count())
        }
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.ime_preedit.is_empty() {
            self.ime_preedit.clear();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_preedit.clear();
        // Ignore control-only characters (e.g. \r, \x08, \t, \x1b) already handled by on_key_down.
        let is_printable = !text.is_empty() && !text.bytes().all(|b| b < 0x20 || b == 0x7f);
        if self.search_open {
            if is_printable {
                self.search_query.push_str(text);
                self.refresh_search_matches(true);
            }
            cx.notify();
            return;
        }
        if is_printable {
            self.clear_selection();
            self.write_bytes(text.as_bytes(), cx);
        } else {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_preedit = new_text.to_string();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (cw, ch) = self.last_cell_size.get();
        let (row, col) = self.emulator.ime_anchor_position();
        let x = element_bounds.origin.x + px(cw * col as f32);
        let y = element_bounds.origin.y + px(ch * row as f32);
        Some(Bounds::new(
            point(x, y),
            size(px(cw.max(8.0)), px(ch.max(14.0))),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for TerminalPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = std::time::Instant::now();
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
        // Measure true monospace glyph advance from DirectWrite / CoreText (cached per font/DPI)
        // so box-drawing borders and right-edge alignment match the real PTY column count exactly.
        let (cell_w, cell_h) = self.shaped_cache.borrow_mut().measure_cell_metrics(
            &mono_family,
            code_font_size,
            window.scale_factor(),
            &base_font,
            default_fg,
            window.text_system(),
        );
        let cell_w_px = f32::from(cell_w);
        let cell_h_px = f32::from(cell_h);
        self.last_cell_size.set((cell_w_px, cell_h_px));
        let shaped_cache_paint = self.shaped_cache.clone();

        let dims_cell = self.measured_dims.clone();
        let origin_cell = self.last_origin.clone();
        let wake_tx_resize = self.wake_tx.clone();
        let wake_id_resize = self.id.clone();
        let selection = self.normalized_selection();
        let focus_handle_ime = self.focus_handle.clone();
        let entity_handle = cx.entity().clone();
        let ime_preedit = self.ime_preedit.clone();
        let ime_anchor_pos = self.emulator.ime_anchor_position();
        let preedit_bg = if dark_mode {
            rgb(p.tokens.popover_surface)
        } else {
            rgb(p.tokens.hover_surface)
        };
        let preedit_fg = rgb(default_fg);
        let preedit_accent = rgb(p.tokens.accent);
        let (display_offset, history_size) = self.emulator.scrollback_metrics();
        let visible_search_highlights: Vec<(usize, usize, usize, bool)> = if self.search_open {
            let off = display_offset as i32;
            let rows_i32 = snap.rows_count as i32;
            self.search_matches
                .iter()
                .enumerate()
                .filter_map(|(idx, &(grid_line, col, len))| {
                    let vp_row = grid_line + off;
                    if vp_row >= 0 && vp_row < rows_i32 {
                        Some((vp_row as usize, col, len, idx == self.search_active_idx))
                    } else {
                        None
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let match_bg = rgba(0xE3B34144);
        let active_match_bg = rgba(0xE3B34199);
        let hovered_link = self.hovered_link.clone();
        let link_underline_color = rgb(p.tokens.accent);
        let is_alive = self.alive;
        let exit_code = self.exit_code;

        let grid_canvas = canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, window, cx| {
                origin_cell.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
                window.handle_input(
                    &focus_handle_ime,
                    ElementInputHandler::new(bounds, entity_handle.clone()),
                    cx,
                );

                let inner_w = f32::from(bounds.size.width).max(cell_w_px * 20.0);
                let inner_h = f32::from(bounds.size.height).max(cell_h_px * 4.0);
                let next_cols = ((inner_w - 2.0).max(0.0) / cell_w_px)
                    .floor()
                    .clamp(20.0, 400.0) as u16;
                let next_rows = (inner_h / cell_h_px).floor().clamp(4.0, 200.0) as u16;
                let prev = dims_cell.get();
                if prev != (next_cols, next_rows) {
                    dims_cell.set((next_cols, next_rows));
                    let _ = wake_tx_resize.send(wake_id_resize.clone());
                }

                let scale = window.scale_factor();
                let snap_px = |v: Pixels| px((f32::from(v) * scale).round() / scale);
                let snap_box = |b: Bounds<Pixels>| {
                    let x0 = snap_px(b.origin.x);
                    let x1 = snap_px(b.origin.x + b.size.width);
                    let y0 = snap_px(b.origin.y);
                    let y1 = snap_px(b.origin.y + b.size.height);
                    Bounds::new(point(x0, y0), size(x1 - x0, y1 - y0))
                };
                let origin_x = snap_px(bounds.origin.x);
                let origin_y = snap_px(bounds.origin.y);

                // 1. Paint cell backgrounds and cursor quads first (device-pixel snapped).
                let show_cursor = focused && ime_preedit.is_empty();
                for (row_idx, runs) in snap.rows.iter().enumerate() {
                    let y = origin_y + cell_h * row_idx as f32;
                    for run in runs {
                        let x = origin_x + cell_w * run.start_col as f32;
                        let w = cell_w * run.cell_count.max(1) as f32;
                        let rect = snap_box(Bounds::new(point(x, y), size(w, cell_h)));
                        let solid_block_cursor = run.is_cursor
                            && show_cursor
                            && snap.cursor_shape == TerminalCursorShape::Block;
                        if !solid_block_cursor && let Some(bg) = run.bg {
                            window.paint_quad(fill(rect, rgb(bg)));
                        }
                        if run.is_cursor && ime_preedit.is_empty() {
                            match (focused, snap.cursor_shape) {
                                (true, TerminalCursorShape::Block) => {
                                    window.paint_quad(fill(rect, rgb(cursor_bg)));
                                }
                                (true, TerminalCursorShape::Beam) => {
                                    window.paint_quad(fill(
                                        Bounds::new(point(x, y), size(px(2.0), cell_h)),
                                        rgb(cursor_bg),
                                    ));
                                }
                                (true, TerminalCursorShape::Underline) => {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(x, y + cell_h - px(2.0)),
                                            size(w, px(2.0)),
                                        ),
                                        rgb(cursor_bg),
                                    ));
                                }
                                (_, TerminalCursorShape::HollowBlock)
                                | (false, TerminalCursorShape::Block)
                                | (false, TerminalCursorShape::Beam)
                                | (false, TerminalCursorShape::Underline) => {
                                    window.paint_quad(quad(
                                        rect,
                                        Corners::default(),
                                        Hsla::transparent_black(),
                                        Edges::all(px(1.0)),
                                        rgb(cursor_bg),
                                        BorderStyle::Solid,
                                    ));
                                }
                            }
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

                // 2b. Paint scrollback search match highlights.
                for &(vp_row, col_start, cell_len, is_active) in &visible_search_highlights {
                    let x = origin_x + cell_w * col_start as f32;
                    let y = origin_y + cell_h * vp_row as f32;
                    let w = cell_w * cell_len.max(1) as f32;
                    window.paint_quad(fill(
                        Bounds::new(point(x, y), size(w, cell_h)),
                        if is_active { active_match_bg } else { match_bg },
                    ));
                }

                // 2c. Paint underline for Ctrl/Cmd-hovered URL or file:line link.
                if let Some((link_row, ref link)) = hovered_link {
                    let x = origin_x + cell_w * link.start_col as f32;
                    let y = origin_y + cell_h * (link_row + 1) as f32 - px(2.0);
                    let w = cell_w * (link.end_col.saturating_sub(link.start_col) + 1) as f32;
                    window.paint_quad(fill(
                        Bounds::new(point(x, y), size(w, px(1.5))),
                        link_underline_color,
                    ));
                }

                // 3. Paint monospace text runs locked to exact cell columns via per-row ShapedLine cache.
                let text_system = window.text_system().clone();
                let mut cache = shaped_cache_paint.borrow_mut();
                cache.begin_frame(ShapedFontContext {
                    font_family: mono_family.clone(),
                    font_size_bits: f32::from(code_font_size).to_bits(),
                    cell_w_bits: f32::from(cell_w).to_bits(),
                    scale_factor_bits: window.scale_factor().to_bits(),
                });
                for (row_idx, runs) in snap.rows.iter().enumerate() {
                    let y = origin_y + cell_h * row_idx as f32;
                    let row_hash = terminal_row_hash(runs, show_cursor, snap.cursor_shape, term_bg);
                    let segments = cache.get_or_shape_row(row_hash, || {
                        let mut out = Vec::new();
                        for run in runs {
                            if run.text.is_empty()
                                || (!run.underline
                                    && run.text.chars().all(|c| c == ' ' || c == '\u{00A0}'))
                            {
                                continue;
                            }
                            let fg_color = if run.is_cursor
                                && show_cursor
                                && snap.cursor_shape == TerminalCursorShape::Block
                            {
                                rgb(term_bg)
                            } else {
                                rgb(run.fg)
                            };
                            let fg_hsla: Hsla = fg_color.into();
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
                                color: Some(fg_hsla),
                                wavy: false,
                            });
                            let is_wide = run.cell_count > run.text.chars().count();
                            let needs_per_char_split = !is_wide
                                && run.text.chars().any(|c| is_sprite_char(c) || !c.is_ascii());
                            if needs_per_char_split {
                                let mut seg_start_col = run.start_col;
                                let mut seg_buf = String::new();
                                for (offset, ch) in run.text.chars().enumerate() {
                                    let col = run.start_col + offset;
                                    // Treat NBSP (and plain space when not underlined) as an
                                    // explicit column break so DirectWrite `force_width` never
                                    // collides adjacent glyphs after leading/NBSP spacing.
                                    if ch == '\u{00A0}' || (!run.underline && ch == ' ') {
                                        if !seg_buf.is_empty() {
                                            let seg_run = TextRun {
                                                len: seg_buf.len(),
                                                font: font.clone(),
                                                color: fg_hsla,
                                                background_color: None,
                                                underline,
                                                strikethrough: None,
                                            };
                                            let shaped = text_system.shape_line(
                                                SharedString::from(std::mem::take(&mut seg_buf)),
                                                code_font_size,
                                                &[seg_run],
                                                Some(cell_w),
                                            );
                                            out.push(CachedRowSegment::Shaped {
                                                start_col: seg_start_col,
                                                x_offset: px(0.0),
                                                shaped: std::rc::Rc::new(shaped),
                                            });
                                        }
                                        seg_start_col = col + 1;
                                        continue;
                                    }
                                    let sprite = is_sprite_char(ch);
                                    let fitted = if sprite {
                                        None
                                    } else {
                                        fallback_size(
                                            ch,
                                            &font,
                                            code_font_size,
                                            cell_w,
                                            &text_system,
                                        )
                                    };
                                    if sprite || fitted.is_some() {
                                        if !seg_buf.is_empty() {
                                            let seg_run = TextRun {
                                                len: seg_buf.len(),
                                                font: font.clone(),
                                                color: fg_hsla,
                                                background_color: None,
                                                underline,
                                                strikethrough: None,
                                            };
                                            let shaped = text_system.shape_line(
                                                SharedString::from(std::mem::take(&mut seg_buf)),
                                                code_font_size,
                                                &[seg_run],
                                                Some(cell_w),
                                            );
                                            out.push(CachedRowSegment::Shaped {
                                                start_col: seg_start_col,
                                                x_offset: px(0.0),
                                                shaped: std::rc::Rc::new(shaped),
                                            });
                                        }
                                        if sprite {
                                            out.push(CachedRowSegment::Sprite {
                                                col,
                                                ch,
                                                color: fg_hsla,
                                            });
                                        } else if let Some(fitted_size) = fitted {
                                            let mut ch_buf = [0u8; 4];
                                            let ch_str = ch.encode_utf8(&mut ch_buf).to_owned();
                                            let ch_run = TextRun {
                                                len: ch_str.len(),
                                                font: font.clone(),
                                                color: fg_hsla,
                                                background_color: None,
                                                underline,
                                                strikethrough: None,
                                            };
                                            let shaped = text_system.shape_line(
                                                SharedString::from(ch_str),
                                                fitted_size,
                                                &[ch_run],
                                                None,
                                            );
                                            let x_off =
                                                ((cell_w - shaped.width) * 0.5).max(px(0.0));
                                            out.push(CachedRowSegment::Shaped {
                                                start_col: col,
                                                x_offset: x_off,
                                                shaped: std::rc::Rc::new(shaped),
                                            });
                                        }
                                        seg_start_col = col + 1;
                                    } else {
                                        if seg_buf.is_empty() {
                                            seg_start_col = col;
                                        }
                                        seg_buf.push(ch);
                                    }
                                }
                                if !seg_buf.is_empty() {
                                    let seg_run = TextRun {
                                        len: seg_buf.len(),
                                        font,
                                        color: fg_hsla,
                                        background_color: None,
                                        underline,
                                        strikethrough: None,
                                    };
                                    let shaped = text_system.shape_line(
                                        SharedString::from(seg_buf),
                                        code_font_size,
                                        &[seg_run],
                                        Some(cell_w),
                                    );
                                    out.push(CachedRowSegment::Shaped {
                                        start_col: seg_start_col,
                                        x_offset: px(0.0),
                                        shaped: std::rc::Rc::new(shaped),
                                    });
                                }
                                continue;
                            }
                            let (effective_start_col, effective_text) =
                                if !run.underline && !is_wide {
                                    let leading_spaces =
                                        run.text.bytes().take_while(|&b| b == b' ').count();
                                    (run.start_col + leading_spaces, &run.text[leading_spaces..])
                                } else {
                                    (run.start_col, run.text.as_str())
                                };
                            if effective_text.is_empty() {
                                continue;
                            }
                            let text_run = TextRun {
                                len: effective_text.len(),
                                font,
                                color: fg_hsla,
                                background_color: None,
                                underline,
                                strikethrough: None,
                            };
                            let force_width = if is_wide { None } else { Some(cell_w) };
                            let shaped = text_system.shape_line(
                                SharedString::from(effective_text.to_owned()),
                                code_font_size,
                                &[text_run],
                                force_width,
                            );
                            out.push(CachedRowSegment::Shaped {
                                start_col: effective_start_col,
                                x_offset: px(0.0),
                                shaped: std::rc::Rc::new(shaped),
                            });
                        }
                        out
                    });
                    for seg in segments {
                        match seg {
                            CachedRowSegment::Sprite { col, ch, color } => {
                                let cx_px = origin_x + cell_w * (*col) as f32;
                                let cell_rect =
                                    snap_box(Bounds::new(point(cx_px, y), size(cell_w, cell_h)));
                                let mut ch_buf = [0u8; 4];
                                let s = ch.encode_utf8(&mut ch_buf);
                                sprites::paint(s, cell_rect, *color, window);
                            }
                            CachedRowSegment::Shaped {
                                start_col,
                                x_offset,
                                shaped,
                            } => {
                                let pos =
                                    point(origin_x + cell_w * (*start_col) as f32 + *x_offset, y);
                                let _ =
                                    shaped.paint(pos, cell_h, TextAlign::Left, None, window, cx);
                            }
                        }
                    }
                }
                drop(cache);

                // 4. Paint inline IME composition pre-edit overlay anchored over the active
                // cursor (including TUI fake inverse-space cursors when DECTCEM is off).
                if !ime_preedit.is_empty() && ime_anchor_pos.0 < snap.rows_count {
                    let preedit_run = TextRun {
                        len: ime_preedit.len(),
                        font: base_font.clone(),
                        color: preedit_fg.into(),
                        background_color: None,
                        underline: Some(UnderlineStyle {
                            thickness: px(1.5),
                            color: Some(preedit_accent.into()),
                            wavy: false,
                        }),
                        strikethrough: None,
                    };
                    let shaped_preedit = text_system.shape_line(
                        SharedString::from(ime_preedit.clone()),
                        code_font_size,
                        &[preedit_run],
                        None,
                    );
                    let box_w = shaped_preedit.width.max(cell_w) + px(4.0);
                    let max_x = (origin_x + bounds.size.width - box_w).max(origin_x);
                    let px_x = (origin_x + cell_w * ime_anchor_pos.1 as f32).min(max_x);
                    let px_y = origin_y + cell_h * ime_anchor_pos.0 as f32;
                    let preedit_rect =
                        snap_box(Bounds::new(point(px_x, px_y), size(box_w, cell_h)));
                    window.paint_quad(fill(preedit_rect, preedit_bg));
                    let _ = shaped_preedit.paint(
                        point(preedit_rect.origin.x + px(2.0), preedit_rect.origin.y),
                        cell_h,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                graft_observability::record_surface_frame_ms(
                    "terminal",
                    render_started.elapsed().as_secs_f64() * 1000.0,
                    None,
                );
            },
        )
        .size_full();

        let has_selection = selection.is_some();
        let context_menu_pos = self.context_menu_pos;
        let search_open = self.search_open;
        let search_query = self.search_query.clone();
        let search_count = self.search_matches.len();
        let search_active = self.search_active_idx;
        let t = p.tokens;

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
            .when(self.hovered_link.is_some(), |el| el.cursor_pointer())
            .when(self.hovered_link.is_none(), |el| el.cursor_text())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.context_menu_pos = None;
                    let cell = this.hit_test_cell(ev.position);
                    if (ev.modifiers.control || ev.modifiers.platform)
                        && let Some(link) = this.emulator.link_at_cell(cell.0, cell.1)
                    {
                        match link.target {
                            TerminalLinkTarget::Url(url) => open_url_in_system_browser(&url),
                            TerminalLinkTarget::File { path, line } => {
                                this.pending_actions
                                    .push(TerminalPaneAction::OpenFile { path, line });
                                let _ = this.wake_tx.send(this.id.clone());
                            }
                        }
                        cx.stop_propagation();
                        return;
                    }
                    if this.emulator.mouse_reporting_enabled() && !ev.modifiers.shift {
                        this.clear_selection();
                        this.send_mouse_event(0, cell.1, cell.0, true, cx);
                        return;
                    }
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
                    return;
                }
                let next_hover = if ev.modifiers.control || ev.modifiers.platform {
                    let cell = this.hit_test_cell(ev.position);
                    this.emulator
                        .link_at_cell(cell.0, cell.1)
                        .map(|link| (cell.0, link))
                } else {
                    None
                };
                if this.hovered_link != next_hover {
                    this.hovered_link = next_hover;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    let cell = this.hit_test_cell(ev.position);
                    if this.emulator.mouse_reporting_enabled()
                        && !ev.modifiers.shift
                        && !this.selecting
                    {
                        this.send_mouse_event(0, cell.1, cell.0, false, cx);
                        return;
                    }
                    if this.selecting {
                        this.selecting = false;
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
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.focus_handle.focus(window, cx);
                    if this.emulator.mouse_reporting_enabled() && !ev.modifiers.shift {
                        let cell = this.hit_test_cell(ev.position);
                        this.send_mouse_event(2, cell.1, cell.0, true, cx);
                        cx.stop_propagation();
                        return;
                    }
                    let (ox, oy) = this.last_origin.get();
                    let rel_x = (f32::from(ev.position.x) - ox + 12.0).max(8.0);
                    let rel_y = (f32::from(ev.position.y) - oy + 8.0).max(8.0);
                    this.context_menu_pos = Some((rel_x, rel_y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.context_menu_pos = None;
                let delta_y: f32 = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => f32::from(pt.y) / 24.0,
                };
                let lines = (delta_y * 3.0).round() as i32;
                if lines == 0 {
                    return;
                }
                if this.emulator.mouse_reporting_enabled() && !ev.modifiers.shift {
                    let cell = this.hit_test_cell(ev.position);
                    let btn = if lines > 0 { 64 } else { 65 };
                    this.send_mouse_event(btn, cell.1, cell.0, true, cx);
                    return;
                }
                if this.emulator.alt_screen_active() && !ev.modifiers.shift {
                    let seq: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
                    let count = lines.unsigned_abs().min(5);
                    let mut buf = Vec::with_capacity(seq.len() * count as usize);
                    for _ in 0..count {
                        buf.extend_from_slice(seq);
                    }
                    this.write_bytes(&buf, cx);
                    return;
                }
                this.emulator.scroll_lines(lines);
                this.clear_selection();
                this.invalidate_snapshot();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let ks = &ev.keystroke;
                // Let the OS IME consume keystrokes while composing pre-edit text.
                if !this.ime_preedit.is_empty() {
                    return;
                }
                // Toggle scrollback search on Ctrl+Shift+F / Cmd+F
                if ((ks.modifiers.control && ks.modifiers.shift) || ks.modifiers.platform)
                    && ks.key.eq_ignore_ascii_case("f")
                {
                    this.search_open = !this.search_open;
                    if this.search_open {
                        this.refresh_search_matches(true);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.search_open {
                    match ks.key.as_str() {
                        "escape" => {
                            this.search_open = false;
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        "enter" => {
                            let step = if ks.modifiers.shift { -1 } else { 1 };
                            this.step_search(step, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "backspace" => {
                            this.search_query.pop();
                            this.refresh_search_matches(true);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        _ => {
                            // Defer printable text (including IME/WM_CHAR) to replace_text_in_range.
                            if is_plain_text_keystroke(ks) {
                                return;
                            }
                        }
                    }
                }
                if this.context_menu_pos.is_some() && ks.key == "escape" {
                    this.context_menu_pos = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                this.context_menu_pos = None;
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
                // Clear terminal viewport & scrollback on macOS Cmd+K
                if ks.modifiers.platform
                    && !ks.modifiers.control
                    && !ks.modifiers.alt
                    && !ks.modifiers.shift
                    && ks.key.eq_ignore_ascii_case("k")
                {
                    this.clear_selection();
                    this.emulator.feed(b"\x1b[2J\x1b[3J\x1b[H");
                    this.invalidate_snapshot();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // Paste from clipboard on Ctrl+V / Cmd+V / Ctrl+Shift+V (with bracketed paste).
                if (ks.modifiers.control || ks.modifiers.platform)
                    && ks.key.eq_ignore_ascii_case("v")
                {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        this.paste_text(&text, cx);
                        cx.stop_propagation();
                    }
                    return;
                }

                // Let EntityInputHandler::replace_text_in_range deliver plain printable text
                // (including space and IME/dead keys) once on both Windows and macOS.
                if is_plain_text_keystroke(ks) {
                    return;
                }

                if let Some(bytes) = encode_keystroke(ks) {
                    this.clear_selection();
                    this.write_bytes(&bytes, cx);
                    cx.stop_propagation();
                }
            }))
            .child(grid_canvas)
            // Inline exit status banner with one-click Restart / Close when session terminates.
            .when(!is_alive, |el| {
                let exit_label = match exit_code {
                    Some(code) => {
                        translate("terminal.exited_with_code").replace("{code}", &code.to_string())
                    }
                    None => translate("terminal.exited"),
                };
                el.child(
                    div()
                        .id("term-exit-banner")
                        .absolute()
                        .left(p.s(12.0))
                        .right(p.s(12.0))
                        .bottom(p.s(10.0))
                        .h(p.s(34.0))
                        .px(p.s(12.0))
                        .rounded(p.s(8.0))
                        .bg(rgb(t.popover_surface))
                        .border_1()
                        .border_color(rgb(t.popup_border))
                        .shadow(p.overlay_shadow())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(p.s(8.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_secondary))
                                .child(exit_label),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .child(
                                    IntButton::new(
                                        "btn-term-restart",
                                        translate("terminal.restart"),
                                        &p,
                                    )
                                    .variant(IntButtonVariant::Secondary)
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, _, _| {
                                            this.pending_actions
                                                .push(TerminalPaneAction::Restart(this.id.clone()));
                                            let _ = this.wake_tx.send(this.id.clone());
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-term-close-exited",
                                        translate("terminal.close"),
                                        &p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, _, _| {
                                            this.pending_actions
                                                .push(TerminalPaneAction::Close(this.id.clone()));
                                            let _ = this.wake_tx.send(this.id.clone());
                                        },
                                    )),
                                ),
                        ),
                )
            })
            // Subtle right-edge scrollback thumb & floating Jump-to-Bottom pill when scrolled up.
            .when(history_size > 0 && display_offset > 0, |el| {
                let ratio = (display_offset as f32 / history_size.max(1) as f32).clamp(0.0, 1.0);
                let thumb_top_pct = (1.0 - ratio) * 78.0;
                el.child(
                    div()
                        .absolute()
                        .right(px(3.0))
                        .top(px(8.0))
                        .bottom(px(8.0))
                        .w(px(4.0))
                        .rounded_full()
                        .bg(rgba(0x88888822))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(relative(thumb_top_pct / 100.0))
                                .h(relative(0.22))
                                .rounded_full()
                                .bg(rgb(t.text_muted)),
                        ),
                )
                .child(
                    div()
                        .id("btn-term-jump-bottom")
                        .absolute()
                        .right(p.s(16.0))
                        .bottom(p.s(12.0))
                        .h(p.s(26.0))
                        .px(p.s(10.0))
                        .rounded_full()
                        .bg(rgb(t.popover_surface))
                        .border_1()
                        .border_color(rgb(t.popup_border))
                        .shadow(p.overlay_shadow())
                        .flex()
                        .items_center()
                        .gap(p.s(4.0))
                        .cursor_pointer()
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.text_primary))
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.emulator.scroll_to_bottom();
                            this.invalidate_snapshot();
                            cx.notify();
                        }))
                        .child(translate("terminal.scroll_bottom_chip")),
                )
            })
            // Floating scrollback search bar (Ctrl+Shift+F / Cmd+F)
            .when(search_open, |el| {
                let count_text = if search_query.is_empty() {
                    String::new()
                } else if search_count == 0 {
                    "0/0".to_string()
                } else {
                    format!("{}/{}", search_active + 1, search_count)
                };
                el.child(
                    div()
                        .id("term-search-bar")
                        .absolute()
                        .top(p.s(8.0))
                        .right(p.s(16.0))
                        .h(p.s(30.0))
                        .px(p.s(8.0))
                        .rounded(p.s(6.0))
                        .bg(rgb(t.popover_surface))
                        .border_1()
                        .border_color(rgb(t.popup_border))
                        .shadow(p.overlay_shadow())
                        .flex()
                        .items_center()
                        .gap(p.s(6.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .min_w(p.s(140.0))
                                .max_w(p.s(220.0))
                                .text_size(p.font(12.0))
                                .text_color(rgb(if search_query.is_empty() {
                                    t.text_muted
                                } else {
                                    t.text_primary
                                }))
                                .truncate()
                                .child(if search_query.is_empty() {
                                    translate("terminal.find_placeholder")
                                } else {
                                    search_query
                                }),
                        )
                        .when(!count_text.is_empty(), |row| {
                            row.child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(count_text),
                            )
                        })
                        .child(
                            div()
                                .id("term-search-prev")
                                .px(p.s(4.0))
                                .rounded(p.s(4.0))
                                .cursor_pointer()
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_secondary))
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.step_search(-1, cx);
                                }))
                                .child("↑"),
                        )
                        .child(
                            div()
                                .id("term-search-next")
                                .px(p.s(4.0))
                                .rounded(p.s(4.0))
                                .cursor_pointer()
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_secondary))
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.step_search(1, cx);
                                }))
                                .child("↓"),
                        )
                        .child(
                            div()
                                .id("term-search-close")
                                .px(p.s(4.0))
                                .rounded(p.s(4.0))
                                .cursor_pointer()
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_secondary))
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.search_open = false;
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                )
            })
            .when_some(context_menu_pos, |el, (mx, my)| {
                let menu = IntContextMenu::new("terminal-context-menu", &p)
                    .position(mx, my)
                    .min_width(188.0)
                    .on_dismiss(cx.listener(|this, _, _, cx| {
                        this.context_menu_pos = None;
                        cx.notify();
                    }))
                    .item(
                        IntMenuItem::action("term-ctx-copy", translate("terminal.ctx.copy"))
                            .with_shortcut("Ctrl+Shift+C")
                            .disabled(!has_selection)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.context_menu_pos = None;
                                this.copy_selection(cx);
                                this.clear_selection();
                                cx.notify();
                            })),
                    )
                    .item(
                        IntMenuItem::action("term-ctx-paste", translate("terminal.ctx.paste"))
                            .with_shortcut("Ctrl+V")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.context_menu_pos = None;
                                if let Some(item) = cx.read_from_clipboard()
                                    && let Some(text) = item.text()
                                {
                                    this.paste_text(&text, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .item(IntMenuItem::Separator)
                    .item(
                        IntMenuItem::action(
                            "term-ctx-select-all",
                            translate("terminal.ctx.select_all"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.context_menu_pos = None;
                            this.select_all(cx);
                        })),
                    )
                    .item(
                        IntMenuItem::action(
                            "term-ctx-clear",
                            translate("terminal.ctx.clear_scrollback"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.context_menu_pos = None;
                            this.clear_selection();
                            this.emulator.clear_scrollback();
                            this.invalidate_snapshot();
                            cx.notify();
                        })),
                    )
                    .item(
                        IntMenuItem::action(
                            "term-ctx-bottom",
                            translate("terminal.ctx.scroll_bottom"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.context_menu_pos = None;
                            this.emulator.scroll_to_bottom();
                            this.invalidate_snapshot();
                            cx.notify();
                        })),
                    );
                el.child(menu)
            })
    }
}

/// Live interactive terminal/agent tab hosted in Graft's center workspace.
/// Holds lightweight tab metadata alongside its isolated `Entity<TerminalPaneView>`.
pub struct OpenTerminalTab {
    pub id: String,
    pub title: String,
    pub preset: AgentPreset,
    pub worktree_path: PathBuf,
    pub state: AgentState,
    pub alive: bool,
    pub started_at: std::time::Instant,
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
        self.terminal_launcher.open = false;
        let wt_path = if self.has_valid_repo {
            self.active_repo_path()
        } else {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        };
        let spec = preset.launch_spec(&wt_path, Vec::new());
        let id = format!("term-{}", self.agents.next_seq);
        self.agents.next_seq += 1;

        let title = if preset.is_shell() {
            spec.program.clone()
        } else {
            preset.display_name().to_string()
        };
        self.status_message = translate("terminal.status.starting").replace("{title}", &title);
        cx.notify();

        let cols: u16 = 110;
        let rows: u16 = 32;
        let wake_tx = self.agents.wake_tx.clone();
        let runtime = Arc::clone(&self.agents.herdr_runtime);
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
                        let wake_tx_pane = this.agents.wake_tx.clone();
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
                            ime_preedit: String::new(),
                            context_menu_pos: None,
                            search_open: false,
                            search_query: String::new(),
                            search_matches: Vec::new(),
                            search_active_idx: 0,
                            exit_code: None,
                            hovered_link: None,
                            pending_actions: Vec::new(),
                            cached_snapshot: std::cell::RefCell::new(None),
                            shaped_cache: std::rc::Rc::new(std::cell::RefCell::new(
                                TerminalShapedLineCache::default(),
                            )),
                            wake_tx: wake_tx_pane,
                            detached: false,
                        });
                        let fh_focus = view.read(cx).focus_handle.clone();
                        let _ = window_handle.update(cx, |_, window, cx| {
                            fh_focus.focus(window, cx);
                        });
                        this.center_tabs.terminals.push(OpenTerminalTab {
                            id: tab_id.clone(),
                            title: title.clone(),
                            preset,
                            worktree_path: wt_path,
                            state: AgentState::Working,
                            alive: true,
                            started_at: std::time::Instant::now(),
                            view,
                        });
                        this.center_tabs.active = CenterTab::Terminal(tab_id);
                        this.shell.set_active_pane(ActivePane::DiffOrMerge);
                        this.status_message =
                            translate("terminal.status.started").replace("{title}", &title);
                    }
                    Err(err) => {
                        this.status_message = translate("terminal.status.start_failed")
                            .replace("{title}", &title)
                            .replace("{err}", &err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn close_center_terminal_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self.center_tabs.terminals.iter().position(|t| t.id == id) {
            let removed = self.center_tabs.terminals.remove(pos);
            removed.detach(cx);
        }
        if self.center_tabs.active == CenterTab::Terminal(id.to_string()) {
            if let Some(last) = self.center_tabs.terminals.last() {
                self.center_tabs.active = CenterTab::Terminal(last.id.clone());
            } else {
                self.center_tabs.active = CenterTab::GitLog;
            }
        }
        cx.notify();
    }

    /// Re-attach live `herdr-core` sessions whose working directory belongs to the active repository
    /// so restarting Graft restores running coding-agent/terminal sessions seamlessly.
    pub(crate) fn reattach_herdr_sessions(&mut self, cx: &mut Context<Self>) {
        if self.agents.herdr_runtime.kind() != RuntimeKind::HerdrCore || !self.has_valid_repo {
            return;
        }
        let repo_root = self.active_repo_path();
        let existing_ids: std::collections::HashSet<String> = self
            .center_tabs
            .terminals
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let runtime = Arc::clone(&self.agents.herdr_runtime);
        let bg_rt = Arc::clone(&self.bg_rt);
        let wake_tx = self.agents.wake_tx.clone();
        let cols: u16 = 110;
        let rows: u16 = 32;

        cx.spawn(async move |this, cx| {
            let attached: Vec<(
                graft_agent_manager::runtime::TerminalInfo,
                Box<dyn AttachHandle>,
            )> = crate::workbench::run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    let Ok(list) = runtime.list_terminals() else {
                        return Vec::new();
                    };
                    let mut out = Vec::new();
                    for info in list {
                        if !info.alive || existing_ids.contains(&info.id) {
                            continue;
                        }
                        let same_repo = info.cwd == repo_root || info.cwd.starts_with(&repo_root);
                        if !same_repo {
                            continue;
                        }
                        let target_id = info.id.clone();
                        let wake_tx_c = wake_tx.clone();
                        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                            let _ = wake_tx_c.send(target_id.clone());
                        });
                        if let Ok(handle) = runtime.attach(&info.id, cols, rows, Some(wake)) {
                            out.push((info, handle));
                        }
                    }
                    out
                })
                .await
                .unwrap_or_default()
            })
            .await
            .unwrap_or_default();

            if attached.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                for (info, attach) in attached {
                    if this.center_tabs.terminals.iter().any(|t| t.id == info.id) {
                        continue;
                    }
                    let wake_tx_pane = this.agents.wake_tx.clone();
                    let tab_id_pane = info.id.clone();
                    let state = info.state;
                    let view = cx.new(|cx| TerminalPaneView {
                        id: tab_id_pane,
                        state,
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
                        ime_preedit: String::new(),
                        context_menu_pos: None,
                        search_open: false,
                        search_query: String::new(),
                        search_matches: Vec::new(),
                        search_active_idx: 0,
                        exit_code: None,
                        hovered_link: None,
                        pending_actions: Vec::new(),
                        cached_snapshot: std::cell::RefCell::new(None),
                        shaped_cache: std::rc::Rc::new(std::cell::RefCell::new(
                            TerminalShapedLineCache::default(),
                        )),
                        wake_tx: wake_tx_pane,
                        detached: false,
                    });
                    let title = if info.name.is_empty() {
                        info.command
                            .clone()
                            .unwrap_or_else(|| "Terminal".to_string())
                    } else {
                        info.name.clone()
                    };
                    let preset = Self::infer_agent_preset(&title, info.command.as_deref());
                    this.center_tabs.terminals.push(OpenTerminalTab {
                        id: info.id,
                        title,
                        preset,
                        worktree_path: info.cwd,
                        state,
                        alive: true,
                        started_at: std::time::Instant::now(),
                        view,
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Restart an exited terminal tab with its original preset & worktree path.
    pub(crate) fn restart_terminal_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(pos) = self.center_tabs.terminals.iter().position(|t| t.id == id) else {
            return;
        };
        let preset = self.center_tabs.terminals[pos].preset;
        let wt_path = self.center_tabs.terminals[pos].worktree_path.clone();
        let removed = self.center_tabs.terminals.remove(pos);
        removed.detach(cx);

        let spec = preset.launch_spec(&wt_path, Vec::new());
        let new_id = format!("term-{}", self.agents.next_seq);
        self.agents.next_seq += 1;
        let title = if preset.is_shell() {
            spec.program.clone()
        } else {
            preset.display_name().to_string()
        };
        let cols: u16 = 110;
        let rows: u16 = 32;
        let wake_tx = self.agents.wake_tx.clone();
        let runtime = Arc::clone(&self.agents.herdr_runtime);
        let bg_rt = Arc::clone(&self.bg_rt);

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
                                    let wake = make_wakeup(new_id.clone());
                                    LocalPtyHandle::spawn(&spec, cols, rows, Some(wake)).map(|h| {
                                        (new_id.clone(), Box::new(h) as Box<dyn AttachHandle>)
                                    })
                                }
                            }
                        } else {
                            let wake = make_wakeup(new_id.clone());
                            LocalPtyHandle::spawn(&spec, cols, rows, Some(wake))
                                .map(|h| (new_id.clone(), Box::new(h) as Box<dyn AttachHandle>))
                        }
                    })
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
                })
                .await
                .unwrap_or_else(|e| Err(std::io::Error::other(e)));

            let _ = this.update(cx, |this, cx| {
                if let Ok((tab_id, attach)) = attach_res {
                    let wake_tx_pane = this.agents.wake_tx.clone();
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
                        ime_preedit: String::new(),
                        context_menu_pos: None,
                        search_open: false,
                        search_query: String::new(),
                        search_matches: Vec::new(),
                        search_active_idx: 0,
                        exit_code: None,
                        hovered_link: None,
                        pending_actions: Vec::new(),
                        cached_snapshot: std::cell::RefCell::new(None),
                        shaped_cache: std::rc::Rc::new(std::cell::RefCell::new(
                            TerminalShapedLineCache::default(),
                        )),
                        wake_tx: wake_tx_pane,
                        detached: false,
                    });
                    this.center_tabs.terminals.push(OpenTerminalTab {
                        id: tab_id.clone(),
                        title: title.clone(),
                        preset,
                        worktree_path: wt_path,
                        state: AgentState::Working,
                        alive: true,
                        started_at: std::time::Instant::now(),
                        view,
                    });
                    this.center_tabs.active = CenterTab::Terminal(tab_id);
                    this.status_message =
                        translate("terminal.status.restarted").replace("{title}", &title);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn toggle_terminal_launcher(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        self.terminal_launcher.open = !self.terminal_launcher.open;
        if self.terminal_launcher.open {
            self.close_transient_popovers();
            self.project_picker.open = false;
            self.branch_picker.open = false;
            self.terminal_launcher.pos = (x, y);
            self.terminal_launcher.selected_idx = 0;
            self.agents.detected_presets = detect_installed_presets();
        }
        cx.notify();
    }

    /// Ordered keyboard-navigable entries for the `+` terminal/agent launcher popover.
    pub(crate) fn terminal_launcher_items(&self) -> Vec<Option<AgentPreset>> {
        let mut items = vec![Some(AgentPreset::Terminal)];
        for item in &self.agents.detected_presets {
            if item.available {
                items.push(Some(item.preset));
            }
        }
        items.push(None); // New worktree...
        items
    }

    pub(crate) fn activate_selected_terminal_launcher_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.terminal_launcher_items();
        if items.is_empty() {
            return;
        }
        let idx = self.terminal_launcher.selected_idx.min(items.len() - 1);
        let entry = items[idx];
        match entry {
            Some(preset) => self.launch_terminal_tab(preset, window, cx),
            None => {
                self.terminal_launcher.open = false;
                self.shell.active_left_panel = Some(graft_ui_shell::ToolPanel::Worktrees);
                cx.notify();
            }
        }
    }

    /// Compact Herdr-App-style `+` dropdown menu for launching Terminal, installed coding agents,
    /// or worktrees directly into a center interactive terminal tab.
    pub(crate) fn render_terminal_launcher_popover(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let (x, y) = self.terminal_launcher.pos;
        let menu_left = px((x - 16.0).max(8.0));
        let menu_top = px((y + 8.0).max(36.0));
        let presets = self.agents.detected_presets.clone();
        let total_items = self.terminal_launcher_items().len();
        let selected_idx = if total_items == 0 {
            0
        } else {
            self.terminal_launcher.selected_idx.min(total_items - 1)
        };
        let mut avail_cursor = 1usize;
        let preset_kbd_indices: Vec<Option<usize>> = presets
            .iter()
            .map(|item| {
                if item.available {
                    let i = avail_cursor;
                    avail_cursor += 1;
                    Some(i)
                } else {
                    None
                }
            })
            .collect();
        let worktree_kbd_idx = avail_cursor;

        graft_ui_shell::components::IntPopoverBackdrop::new("terminal-launcher-backdrop")
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.terminal_launcher.open = false;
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
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| {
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
                            .when(selected_idx == 0, |el| el.bg(rgb(t.selected_active)))
                            .when(selected_idx != 0, |el| {
                                el.hover(move |s| s.bg(rgb(t.hover_surface)))
                            })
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
                                    .child(p.icon(
                                        "icons/ui/terminal.svg",
                                        graft_ui_shell::components::IconSize::Sm,
                                        t.text_secondary,
                                    ))
                                    .child(translate("terminal.launcher.terminal")),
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
                            .child(translate("terminal.launcher.start_agent")),
                    )
                    .children(presets.into_iter().enumerate().map(|(idx, item)| {
                        let preset = item.preset;
                        let available = item.available;
                        let kbd_selected = preset_kbd_indices[idx] == Some(selected_idx);
                        let (icon_path, icon_color) = Self::agent_preset_icon(preset, p);
                        let trailing = if let Some(digit) = item.shortcut_digit {
                            digit.to_string()
                        } else {
                            translate("terminal.launcher.not_installed")
                        };
                        div()
                            .id(SharedString::from(format!("launcher-agent-{idx}")))
                            .h(p.s(30.0))
                            .px(p.s(10.0))
                            .rounded(p.s(6.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .when(kbd_selected, |el| el.bg(rgb(t.selected_active)))
                            .when(available, |el| {
                                el.cursor_pointer()
                                    .when(!kbd_selected, |e| {
                                        e.hover(move |s| s.bg(rgb(t.hover_surface)))
                                    })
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
                                    .child(p.icon(
                                        icon_path,
                                        graft_ui_shell::components::IconSize::Sm,
                                        if available { icon_color } else { t.text_muted },
                                    ))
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
                            .when(selected_idx == worktree_kbd_idx, |el| {
                                el.bg(rgb(t.selected_active))
                            })
                            .when(selected_idx != worktree_kbd_idx, |el| {
                                el.hover(move |s| s.bg(rgb(t.hover_surface)))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.terminal_launcher.open = false;
                                this.shell.active_left_panel =
                                    Some(graft_ui_shell::ToolPanel::Worktrees);
                                cx.notify();
                            }))
                            .child(translate("terminal.launcher.new_worktree")),
                    ),
            )
            .into_any_element()
    }

    /// Embed the isolated GPUI `Entity<TerminalPaneView>` for the active terminal tab.
    pub(crate) fn render_terminal_tab_pane(&self, tab_id: &str) -> AnyElement {
        let Some(tab) = self.center_tabs.terminals.iter().find(|t| t.id == tab_id) else {
            return div().size_full().into_any_element();
        };
        tab.view.clone().into_any_element()
    }
}

#[cfg(test)]
mod shaped_cache_tests {
    use super::*;

    fn sample_run(text: &str, fg: u32, bold: bool, is_cursor: bool) -> emulator::StyledRun {
        emulator::StyledRun {
            start_col: 0,
            cell_count: text.chars().count(),
            text: text.to_string(),
            fg,
            bg: None,
            bold,
            italic: false,
            underline: false,
            is_cursor,
        }
    }

    #[core::prelude::v1::test]
    fn terminal_row_hash_distinguishes_content_style_and_cursor_focus() {
        let base = vec![sample_run("cargo test", 0xDFE1E5, false, false)];
        let same = vec![sample_run("cargo test", 0xDFE1E5, false, false)];
        let bold = vec![sample_run("cargo test", 0xDFE1E5, true, false)];
        let colored = vec![sample_run("cargo test", 0x57965C, false, false)];
        let cursor = vec![sample_run("cargo test", 0xDFE1E5, false, true)];

        assert_eq!(
            terminal_row_hash(&base, true, TerminalCursorShape::Block, 0x16171A),
            terminal_row_hash(&same, true, TerminalCursorShape::Block, 0x16171A)
        );
        assert_ne!(
            terminal_row_hash(&base, true, TerminalCursorShape::Block, 0x16171A),
            terminal_row_hash(&bold, true, TerminalCursorShape::Block, 0x16171A)
        );
        assert_ne!(
            terminal_row_hash(&base, true, TerminalCursorShape::Block, 0x16171A),
            terminal_row_hash(&colored, true, TerminalCursorShape::Block, 0x16171A)
        );
        // Unfocused vs focused block cursor changes hash ONLY on the cursor row.
        assert_eq!(
            terminal_row_hash(&base, true, TerminalCursorShape::Block, 0x16171A),
            terminal_row_hash(&base, false, TerminalCursorShape::Block, 0x16171A)
        );
        assert_ne!(
            terminal_row_hash(&cursor, true, TerminalCursorShape::Block, 0x16171A),
            terminal_row_hash(&cursor, false, TerminalCursorShape::Block, 0x16171A)
        );
    }

    #[core::prelude::v1::test]
    fn terminal_shaped_cache_hits_on_unchanged_rows_and_invalidates_on_font_or_dpi_change() {
        let mut cache = TerminalShapedLineCache::default();
        let ctx_a = ShapedFontContext {
            font_family: SharedString::from("JetBrains Mono"),
            font_size_bits: 13.0_f32.to_bits(),
            cell_w_bits: 8.0_f32.to_bits(),
            scale_factor_bits: 1.0_f32.to_bits(),
        };
        cache.begin_frame(ctx_a.clone());
        let mut build_calls = 0usize;
        let _ = cache.get_or_shape_row(42, || {
            build_calls += 1;
            Vec::new()
        });
        assert_eq!(build_calls, 1);
        assert_eq!(cache.len(), 1);

        // Next frame with same font/DPI hits cache without re-shaping.
        cache.begin_frame(ctx_a.clone());
        let _ = cache.get_or_shape_row(42, || {
            build_calls += 1;
            Vec::new()
        });
        assert_eq!(build_calls, 1);

        // Changing DPI invalidates cached rows.
        let mut ctx_hidpi = ctx_a;
        ctx_hidpi.scale_factor_bits = 2.0_f32.to_bits();
        cache.begin_frame(ctx_hidpi);
        assert_eq!(cache.len(), 0);
        let _ = cache.get_or_shape_row(42, || {
            build_calls += 1;
            Vec::new()
        });
        assert_eq!(build_calls, 2);
    }
}
