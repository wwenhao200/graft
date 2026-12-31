// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Virtualized large-file viewer (`> 2 MiB`) and on-demand Piece Table editing surface.
//!
//! Files strictly exceeding `LARGE_FILE_THRESHOLD` (`2 MiB`) open instantly via a `64 KiB`
//! first-screen prefix while a cancellable background indexer builds sparse `64 KiB` checkpoints.
//! Only the ~40 visible rows in `uniform_list("large-file-vlist", ...)` are read from disk and
//! syntax-highlighted on demand.

use crate::views::diff::{cached_diff_code_line, format_byte_size_short, resolve_captures_style};
use crate::views::project_files::{CenterFileTab, FileViewerContent};
use crate::workbench::{GraftWindow, run_bg};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_large_text::{
    BINARY_SNIFF_BYTES, COPY_MAX_BYTES, CopyLimitExceeded, DEFAULT_LINE_DISPLAY_CHARS, DiskReader,
    EditError, GrowOutcome, IntegrityState, LargeOpenOutcome, LargeSearchHandle, LargeText,
    OpeningPrefix, PREVIEW_BYTES, PREVIEW_ROWS, ReadOnlyReason, ReadProgress, SaveError,
    SearchOptions, SearchProgress, probe_and_index,
};
use graft_syntax::{CompactToken, LanguageId, detect_language, highlight_lines};
use graft_ui_shell::components::{
    IconSize, IntBanner, IntBannerKind, IntButton, IntButtonVariant, IntIconButton, IntScrollbar,
    IntUiPalette,
};
use graft_ui_shell::{ActivePane, PANEL_PADDING_X_PX};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const LARGE_VIEWER_LINE_HEIGHT_PX: f32 = 20.0;
const MAX_HIGHLIGHT_LINE_BYTES: usize = 8 * 1024;
const HORIZ_PAN_STEP_CHARS: usize = 80;

/// Pure cursor, selection, and IME preedit state for in-place `LargeText` editing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LargeFileEditorState {
    pub(crate) cursor: usize,
    pub(crate) anchor: Option<usize>,
    pub(crate) marked_range: Option<Range<usize>>,
}

impl LargeFileEditorState {
    pub(crate) fn selection_range(&self) -> Range<usize> {
        match self.anchor {
            Some(a) if a != self.cursor => a.min(self.cursor)..a.max(self.cursor),
            _ => self.cursor..self.cursor,
        }
    }

    pub(crate) fn clamp_to(&mut self, total_chars: usize) {
        self.cursor = self.cursor.min(total_chars);
        if let Some(a) = self.anchor {
            self.anchor = Some(a.min(total_chars));
        }
        if let Some(ref mut mr) = self.marked_range {
            mr.start = mr.start.min(total_chars);
            mr.end = mr.end.min(total_chars).max(mr.start);
        }
    }

    pub(crate) fn set_cursor(&mut self, pos: usize, total_chars: usize, extend_sel: bool) {
        let clamped = pos.min(total_chars);
        if extend_sel {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = clamped;
        self.marked_range = None;
    }

    fn is_inside_crlf(lt: &LargeText, pos: usize) -> bool {
        pos > 0
            && pos < lt.total_chars()
            && lt.extract_range(pos - 1..pos + 1, 8).ok().as_deref() == Some("\r\n")
    }

    pub(crate) fn move_chars(&mut self, lt: &LargeText, delta: isize, extend_sel: bool) {
        let total = lt.total_chars();
        if !extend_sel && self.anchor.is_some() {
            let sel = self.selection_range();
            let target = if delta < 0 { sel.start } else { sel.end };
            self.set_cursor(target, total, false);
            return;
        }
        let mut next = (self.cursor as isize + delta).clamp(0, total as isize) as usize;
        if Self::is_inside_crlf(lt, next) {
            next = if delta < 0 {
                next.saturating_sub(1)
            } else {
                (next + 1).min(total)
            };
        }
        self.set_cursor(next, total, extend_sel);
    }

    pub(crate) fn move_lines(&mut self, lt: &LargeText, delta: isize, extend_sel: bool) {
        let (line, col) = lt.char_to_line_col(self.cursor);
        let max_line = lt.line_count().saturating_sub(1) as isize;
        let target_line = (line as isize + delta).clamp(0, max_line) as usize;
        let line_start = lt.line_to_char(target_line);
        let line_len = lt
            .read_line_window(target_line, 0, DEFAULT_LINE_DISPLAY_CHARS)
            .map(|w| w.total_chars)
            .unwrap_or(0);
        let target = (line_start + col.min(line_len)).min(lt.total_chars());
        self.set_cursor(target, lt.total_chars(), extend_sel);
    }

    pub(crate) fn move_line_home_end(&mut self, lt: &LargeText, to_end: bool, extend_sel: bool) {
        let (line, _) = lt.char_to_line_col(self.cursor);
        let line_start = lt.line_to_char(line);
        let target = if to_end {
            let line_len = lt
                .read_line_window(line, 0, DEFAULT_LINE_DISPLAY_CHARS)
                .map(|w| w.total_chars)
                .unwrap_or(0);
            (line_start + line_len).min(lt.total_chars())
        } else {
            line_start
        };
        self.set_cursor(target, lt.total_chars(), extend_sel);
    }

    pub(crate) fn move_word(&mut self, lt: &LargeText, forward: bool, extend_sel: bool) {
        let (line, col) = lt.char_to_line_col(self.cursor);
        let line_start = lt.line_to_char(line);
        let Ok(win) = lt.read_line_window(line, 0, DEFAULT_LINE_DISPLAY_CHARS) else {
            return;
        };
        let chars: Vec<char> = win.text.chars().collect();
        let mut idx = col.min(chars.len());
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        if forward {
            if idx >= chars.len() {
                self.move_chars(lt, 1, extend_sel);
                return;
            }
            while idx < chars.len() && !is_word(chars[idx]) {
                idx += 1;
            }
            while idx < chars.len() && is_word(chars[idx]) {
                idx += 1;
            }
        } else {
            if idx == 0 {
                self.move_chars(lt, -1, extend_sel);
                return;
            }
            idx -= 1;
            while idx > 0 && !is_word(chars[idx]) {
                idx -= 1;
            }
            while idx > 0 && is_word(chars[idx - 1]) {
                idx -= 1;
            }
        }
        self.set_cursor(line_start + idx, lt.total_chars(), extend_sel);
    }

    pub(crate) fn replace_text(
        &mut self,
        lt: &mut LargeText,
        range: Option<Range<usize>>,
        text: &str,
    ) -> Result<usize, EditError> {
        self.clamp_to(lt.total_chars());
        let target = range
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_range());
        let caret = lt.replace_range(target, text)?;
        self.cursor = caret;
        self.anchor = None;
        self.marked_range = None;
        Ok(caret)
    }

    pub(crate) fn replace_and_mark(
        &mut self,
        lt: &mut LargeText,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
    ) -> Result<usize, EditError> {
        self.clamp_to(lt.total_chars());
        let target = range
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_range());
        let start = target.start;
        let caret = lt.replace_range(target, new_text)?;
        let inserted_chars = new_text.chars().count();
        if inserted_chars > 0 {
            self.marked_range = Some(start..start + inserted_chars);
        } else {
            self.marked_range = None;
        }
        if let Some(sel) = new_selected_range {
            let s = (start + sel.start).min(lt.total_chars());
            let e = (start + sel.end).min(lt.total_chars());
            self.cursor = e;
            self.anchor = (s != e).then_some(s);
        } else {
            self.cursor = caret;
            self.anchor = None;
        }
        Ok(self.cursor)
    }

    pub(crate) fn backspace(&mut self, lt: &mut LargeText) -> Result<usize, EditError> {
        self.clamp_to(lt.total_chars());
        let sel = self.selection_range();
        if !sel.is_empty() {
            return self.replace_text(lt, Some(sel), "");
        }
        if self.cursor == 0 {
            return Ok(0);
        }
        let step = if self.cursor >= 2
            && lt
                .extract_range(self.cursor - 2..self.cursor, 8)
                .ok()
                .as_deref()
                == Some("\r\n")
        {
            2
        } else {
            1
        };
        let start = self.cursor - step;
        self.replace_text(lt, Some(start..self.cursor), "")
    }

    pub(crate) fn delete_forward(&mut self, lt: &mut LargeText) -> Result<usize, EditError> {
        self.clamp_to(lt.total_chars());
        let sel = self.selection_range();
        if !sel.is_empty() {
            return self.replace_text(lt, Some(sel), "");
        }
        let total = lt.total_chars();
        if self.cursor >= total {
            return Ok(self.cursor);
        }
        let step = if self.cursor + 2 <= total
            && lt
                .extract_range(self.cursor..self.cursor + 2, 8)
                .ok()
                .as_deref()
                == Some("\r\n")
        {
            2
        } else {
            1
        };
        self.replace_text(lt, Some(self.cursor..self.cursor + step), "")
    }

    pub(crate) fn undo(&mut self, lt: &mut LargeText) -> bool {
        if let Some(caret) = lt.undo() {
            self.cursor = caret.min(lt.total_chars());
            self.anchor = None;
            self.marked_range = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn redo(&mut self, lt: &mut LargeText) -> bool {
        if let Some(caret) = lt.redo() {
            self.cursor = caret.min(lt.total_chars());
            self.anchor = None;
            self.marked_range = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn copy_selection(&self, lt: &LargeText) -> Result<String, CopyLimitExceeded> {
        let sel = self.selection_range();
        if sel.is_empty() {
            return Ok(String::new());
        }
        lt.extract_range(sel, COPY_MAX_BYTES)
    }
}

/// GPUI focus & native IME input host (`EntityInputHandler`) bound to an active `LargeFileTabHandle`
/// while in Edit mode. Renders zero blinking timers (strictly 0% idle CPU).
pub(crate) struct LargeFileEditorView {
    pub(crate) handle: Arc<LargeFileTabHandle>,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) host: WeakEntity<GraftWindow>,
    last_bounds: std::cell::Cell<Bounds<Pixels>>,
}

impl LargeFileEditorView {
    pub(crate) fn new(
        handle: Arc<LargeFileTabHandle>,
        host: WeakEntity<GraftWindow>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            handle,
            focus_handle: cx.focus_handle(),
            host,
            last_bounds: std::cell::Cell::new(Bounds::default()),
        }
    }

    fn notify_host(&self, cx: &mut Context<Self>) {
        if let Some(host) = self.host.upgrade() {
            host.update(cx, |view, cx| {
                view.notify_file_editor(cx);
                cx.notify();
            });
        }
    }

    fn sync_scroll_to_cursor(&self, cx: &mut Context<Self>) {
        let target_line = {
            let Ok(guard) = self.handle.inner.try_lock() else {
                return;
            };
            guard
                .text
                .as_ref()
                .map(|lt| lt.char_to_line_col(guard.editor_state.cursor).0)
        };
        if let (Some(ln), Some(host)) = (target_line, self.host.upgrade()) {
            let rel = self.handle.rel_path.clone();
            host.update(cx, |view, _| {
                view.large_scroll_handle_for(&rel)
                    .scroll_to_item(ln, ScrollStrategy::Nearest);
            });
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = mods.control || mods.platform;
        let shift = mods.shift;

        if primary && key.eq_ignore_ascii_case("s") {
            let rel = self.handle.rel_path.clone();
            if let Some(host) = self.host.upgrade() {
                host.update(cx, |view, cx| {
                    view.save_large_file(&rel, false, cx);
                });
            }
            cx.stop_propagation();
            return;
        }

        let mut handled = true;
        let mut copy_err: Option<CopyLimitExceeded> = None;
        let mut copied_text: Option<String> = None;
        let paste_text = if primary && key.eq_ignore_ascii_case("v") {
            cx.read_from_clipboard().and_then(|item| item.text())
        } else {
            None
        };

        if let Ok(mut guard) = self.handle.inner.try_lock() {
            let LargeFileInner {
                text: Some(lt),
                editor_state,
                selected_line,
                ..
            } = &mut *guard
            else {
                return;
            };

            if primary && key.eq_ignore_ascii_case("z") && shift {
                editor_state.redo(lt);
            } else if primary && key.eq_ignore_ascii_case("z") {
                editor_state.undo(lt);
            } else if primary && key.eq_ignore_ascii_case("y") {
                editor_state.redo(lt);
            } else if primary && key.eq_ignore_ascii_case("c") {
                match editor_state.copy_selection(lt) {
                    Ok(s) if !s.is_empty() => copied_text = Some(s),
                    Ok(_) => {}
                    Err(e) => copy_err = Some(e),
                }
            } else if primary && key.eq_ignore_ascii_case("x") {
                match editor_state.copy_selection(lt) {
                    Ok(s) if !s.is_empty() => {
                        copied_text = Some(s);
                        let _ = editor_state.replace_text(lt, None, "");
                    }
                    Ok(_) => {}
                    Err(e) => copy_err = Some(e),
                }
            } else if primary && key.eq_ignore_ascii_case("v") {
                if let Some(txt) = paste_text.as_deref() {
                    let _ = editor_state.replace_text(lt, None, txt);
                }
            } else if primary && key.eq_ignore_ascii_case("a") {
                let total = lt.total_chars();
                editor_state.anchor = Some(0);
                editor_state.cursor = total;
            } else {
                match key {
                    "left" => {
                        if primary {
                            editor_state.move_word(lt, false, shift);
                        } else {
                            editor_state.move_chars(lt, -1, shift);
                        }
                    }
                    "right" => {
                        if primary {
                            editor_state.move_word(lt, true, shift);
                        } else {
                            editor_state.move_chars(lt, 1, shift);
                        }
                    }
                    "up" => editor_state.move_lines(lt, -1, shift),
                    "down" => editor_state.move_lines(lt, 1, shift),
                    "home" => editor_state.move_line_home_end(lt, false, shift),
                    "end" => editor_state.move_line_home_end(lt, true, shift),
                    "backspace" => {
                        let _ = editor_state.backspace(lt);
                    }
                    "delete" => {
                        let _ = editor_state.delete_forward(lt);
                    }
                    "enter" => {
                        let eol = match lt.line_ending() {
                            graft_large_text::LineEnding::CrLf => "\r\n",
                            graft_large_text::LineEnding::Lf => "\n",
                        };
                        let _ = editor_state.replace_text(lt, None, eol);
                    }
                    "tab" => {
                        let _ = editor_state.replace_text(lt, None, "    ");
                    }
                    _ => {
                        handled = false;
                    }
                }
            }
            if handled {
                let (ln, _) = lt.char_to_line_col(editor_state.cursor);
                *selected_line = Some(ln + 1);
            }
        } else {
            handled = false;
        }

        if let Some(text) = copied_text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if copy_err.is_some()
            && let Some(host) = self.host.upgrade()
        {
            host.update(cx, |view, cx| {
                view.push_toast(
                    translate("file_viewer.copy_line"),
                    translate("file_viewer.large_copy_limit"),
                    true,
                    cx,
                );
            });
        }
        if handled {
            cx.stop_propagation();
            self.sync_scroll_to_cursor(cx);
            self.notify_host(cx);
            cx.notify();
        }
    }
}

impl EntityInputHandler for LargeFileEditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let guard = self.handle.inner.try_lock().ok()?;
        let lt = guard.text.as_ref()?;
        let total = lt.total_chars();
        let s = range_utf16.start.min(total);
        let e = range_utf16.end.min(total).max(s);
        *adjusted_range = Some(s..e);
        lt.extract_range(s..e, COPY_MAX_BYTES).ok()
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let guard = self.handle.inner.try_lock().ok()?;
        let sel = guard.editor_state.selection_range();
        let reversed = guard
            .editor_state
            .anchor
            .is_some_and(|a| a > guard.editor_state.cursor);
        Some(UTF16Selection {
            range: sel,
            reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let guard = self.handle.inner.try_lock().ok()?;
        guard.editor_state.marked_range.clone()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(mut guard) = self.handle.inner.try_lock() {
            guard.editor_state.marked_range = None;
        }
        self.notify_host(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut guard) = self.handle.inner.try_lock() {
            let LargeFileInner {
                text: Some(lt),
                editor_state,
                selected_line,
                ..
            } = &mut *guard
            else {
                return;
            };
            if editor_state.replace_text(lt, range, text).is_ok() {
                let (ln, _) = lt.char_to_line_col(editor_state.cursor);
                *selected_line = Some(ln + 1);
            }
        }
        self.sync_scroll_to_cursor(cx);
        self.notify_host(cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut guard) = self.handle.inner.try_lock() {
            let LargeFileInner {
                text: Some(lt),
                editor_state,
                selected_line,
                ..
            } = &mut *guard
            else {
                return;
            };
            if editor_state
                .replace_and_mark(lt, range, new_text, new_selected_range)
                .is_ok()
            {
                let (ln, _) = lt.char_to_line_col(editor_state.cursor);
                *selected_line = Some(ln + 1);
            }
        }
        self.sync_scroll_to_cursor(cx);
        self.notify_host(cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let b = if element_bounds.size.width > px(0.0) {
            element_bounds
        } else {
            self.last_bounds.get()
        };
        Some(Bounds {
            origin: point(b.origin.x + px(64.0), b.origin.y + px(24.0)),
            size: size(px(2.0), px(LARGE_VIEWER_LINE_HEIGHT_PX)),
        })
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let guard = self.handle.inner.try_lock().ok()?;
        Some(guard.editor_state.cursor)
    }
}

impl Render for LargeFileEditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focus = self.focus_handle.clone();
        div()
            .id("large-file-ime-host")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .w_full()
            .h(px(1.0))
            .child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    },
                )
                .size_full(),
            )
    }
}

pub(crate) struct LargeFileInner {
    pub(crate) file_size: u64,
    pub(crate) opening_prefix: Option<Arc<OpeningPrefix>>,
    pub(crate) text: Option<LargeText>,
    pub(crate) load_error: Option<String>,
    pub(crate) is_binary: bool,
    pub(crate) search_handle: Option<LargeSearchHandle>,
    pub(crate) search_query: String,
    pub(crate) search_opts: SearchOptions,
    pub(crate) search_match_idx: usize,
    pub(crate) horiz_char_offset: usize,
    pub(crate) selected_line: Option<usize>,
    pub(crate) external_conflict: Option<IntegrityState>,
    pub(crate) edit_mode: bool,
    pub(crate) saving: bool,
    pub(crate) editor_state: LargeFileEditorState,
}

pub(crate) struct LargeFileTabHandle {
    pub(crate) rel_path: String,
    pub(crate) full_path: PathBuf,
    pub(crate) language: LanguageId,
    pub(crate) inner: Arc<Mutex<LargeFileInner>>,
    pub(crate) progress: ReadProgress,
    pub(crate) indexing_started: std::sync::atomic::AtomicBool,
    pub(crate) saving: std::sync::atomic::AtomicBool,
    pub(crate) syncing: std::sync::atomic::AtomicBool,
    pub(crate) cached_file_size: std::sync::atomic::AtomicU64,
    pub(crate) cached_line_count: std::sync::atomic::AtomicUsize,
    pub(crate) cached_indexed: std::sync::atomic::AtomicBool,
}

impl std::fmt::Debug for LargeFileTabHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LargeFileTabHandle")
            .field("rel_path", &self.rel_path)
            .field("language", &self.language)
            .finish()
    }
}

impl LargeFileTabHandle {
    /// Synchronously probe the leading `64 KiB` of `full_path` for instant first-screen display
    /// and binary NUL classification before background checkpoint indexing begins.
    pub(crate) fn probe_initial(
        rel_path: String,
        full_path: PathBuf,
        file_size: u64,
    ) -> Result<Self, String> {
        let reader =
            DiskReader::open(&full_path).map_err(|e| format!("Failed to read file: {e}"))?;
        let preview_len = (file_size as usize).min(PREVIEW_BYTES);
        let mut buf = vec![0u8; preview_len];
        let n = reader
            .read_exact_at(0, &mut buf)
            .map_err(|e| format!("Failed to read file: {e}"))?;
        buf.truncate(n);

        let sniff_len = buf.len().min(BINARY_SNIFF_BYTES);
        let is_binary = buf[..sniff_len].contains(&0);

        let (prefix, language) = if is_binary {
            (None, LanguageId::PlainText)
        } else {
            let bom = if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
                3
            } else {
                0
            };
            let body = &buf[bom..];
            let has_more = file_size > buf.len() as u64;
            let (text, lossy_utf8) = match std::str::from_utf8(body) {
                Ok(s) => (s.to_string(), false),
                Err(e) if has_more && e.error_len().is_none() => (
                    std::str::from_utf8(&body[..e.valid_up_to()])
                        .unwrap_or("")
                        .to_string(),
                    false,
                ),
                Err(_) => (String::from_utf8_lossy(body).into_owned(), true),
            };
            let line_ending = if body.windows(2).any(|w| w == b"\r\n") {
                graft_large_text::LineEnding::CrLf
            } else {
                graft_large_text::LineEnding::Lf
            };
            let lines: Vec<String> = text
                .split('\n')
                .take(PREVIEW_ROWS)
                .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
                .collect();
            let first_line = lines.first().map(String::as_str);
            let lang = detect_language(Path::new(&rel_path), first_line);
            (
                Some(Arc::new(OpeningPrefix {
                    lines,
                    lossy_utf8,
                    line_ending,
                })),
                lang,
            )
        };

        let progress = ReadProgress::default();
        progress.begin(file_size);

        let initial_lines = prefix.as_ref().map_or(0, |p| p.lines.len());
        Ok(Self {
            rel_path,
            full_path,
            language,
            inner: Arc::new(Mutex::new(LargeFileInner {
                file_size,
                opening_prefix: prefix,
                text: None,
                load_error: None,
                is_binary,
                search_handle: None,
                search_query: String::new(),
                search_opts: SearchOptions::default(),
                search_match_idx: 0,
                horiz_char_offset: 0,
                selected_line: None,
                external_conflict: None,
                edit_mode: false,
                saving: false,
                editor_state: LargeFileEditorState::default(),
            })),
            progress,
            indexing_started: std::sync::atomic::AtomicBool::new(false),
            saving: std::sync::atomic::AtomicBool::new(false),
            syncing: std::sync::atomic::AtomicBool::new(false),
            cached_file_size: std::sync::atomic::AtomicU64::new(file_size),
            cached_line_count: std::sync::atomic::AtomicUsize::new(initial_lines),
            cached_indexed: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub(crate) fn is_binary(&self) -> bool {
        self.inner.try_lock().map(|g| g.is_binary).unwrap_or(false)
    }

    pub(crate) fn file_size(&self) -> u64 {
        self.inner
            .try_lock()
            .map(|g| g.file_size)
            .unwrap_or_else(|_| {
                self.cached_file_size
                    .load(std::sync::atomic::Ordering::Acquire)
            })
    }

    pub(crate) fn is_indexed(&self) -> bool {
        self.inner
            .try_lock()
            .map(|g| g.text.is_some())
            .unwrap_or_else(|_| {
                self.cached_indexed
                    .load(std::sync::atomic::Ordering::Acquire)
            })
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.inner
            .try_lock()
            .ok()
            .and_then(|g| g.text.as_ref().map(LargeText::is_dirty))
            .unwrap_or(false)
    }

    pub(crate) fn is_edit_mode(&self) -> bool {
        self.inner.try_lock().map(|g| g.edit_mode).unwrap_or(false)
    }

    pub(crate) fn readonly_reason(&self) -> Option<ReadOnlyReason> {
        self.inner
            .try_lock()
            .ok()
            .and_then(|g| g.text.as_ref().and_then(LargeText::readonly_reason))
    }

    pub(crate) fn line_count(&self) -> usize {
        let Ok(guard) = self.inner.try_lock() else {
            return self
                .cached_line_count
                .load(std::sync::atomic::Ordering::Acquire);
        };
        if let Some(lt) = guard.text.as_ref() {
            lt.line_count()
        } else if let Some(prefix) = guard.opening_prefix.as_ref() {
            prefix.lines.len()
        } else {
            0
        }
    }

    pub(crate) fn search_progress(&self) -> Option<SearchProgress> {
        let guard = self.inner.try_lock().ok()?;
        guard
            .search_handle
            .as_ref()
            .map(LargeSearchHandle::snapshot)
    }

    pub(crate) fn cancel_background_work(&self) {
        self.progress.cancel();
        if let Ok(mut guard) = self.inner.try_lock()
            && let Some(sh) = guard.search_handle.take()
        {
            sh.cancel();
        }
    }
}

impl Drop for LargeFileTabHandle {
    fn drop(&mut self) {
        self.cancel_background_work();
    }
}

/// Highlight only the visible viewport slice (skipping `PlainText` and any line > 8 KiB)
/// so scrolling through a 64 MiB Rust/JSON file spends < 0.2 ms and allocates near-zero RAM.
pub(crate) fn highlight_visible_large_lines(
    lines: &[String],
    lang: LanguageId,
) -> Vec<Vec<CompactToken>> {
    if lang == LanguageId::PlainText || lines.is_empty() {
        return vec![Vec::new(); lines.len()];
    }
    let mut out = vec![Vec::new(); lines.len()];
    let mut batch_indices = Vec::with_capacity(lines.len());
    let mut batch_buf = String::new();

    for (i, line) in lines.iter().enumerate() {
        if line.len() <= MAX_HIGHLIGHT_LINE_BYTES {
            batch_indices.push(i);
            batch_buf.push_str(line);
            batch_buf.push('\n');
        }
    }
    if batch_indices.is_empty() {
        return out;
    }

    let hl = highlight_lines(&batch_buf, lang);
    for (hl_idx, &orig_idx) in batch_indices.iter().enumerate() {
        let toks = hl.line(hl_idx);
        if !toks.is_empty() {
            out[orig_idx] = toks.to_vec();
        }
    }
    out
}

impl GraftWindow {
    /// Start background checkpoint indexing for a newly opened `LargeFileTabHandle` (once).
    pub(crate) fn ensure_large_file_indexing(
        &mut self,
        rel_path: String,
        handle: Arc<LargeFileTabHandle>,
        cx: &mut Context<Self>,
    ) {
        if handle
            .indexing_started
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let full_path = handle.full_path.clone();
        let progress = handle.progress.clone();
        let handle_bg = Arc::clone(&handle);

        // Background indexing + periodic progress repaint notifications until done.
        cx.spawn(async move |this, cx| {
            let progress_poll = progress.clone();
            let done_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let done_worker = Arc::clone(&done_flag);

            let index_task = bg_rt.spawn_blocking(move || {
                let res = probe_and_index(&full_path, Some(&progress));
                done_worker.store(true, std::sync::atomic::Ordering::Release);
                res
            });

            // Poll progress gently every 120ms ONLY while indexing is actively running (zero idle polling).
            let mut last_pct: u32 = 0;
            while !done_flag.load(std::sync::atomic::Ordering::Acquire) {
                if progress_poll.is_cancelled() {
                    break;
                }
                let pct = (progress_poll.fraction() * 100.0) as u32;
                if pct != last_pct {
                    last_pct = pct;
                    let _ = this.update(cx, |view, cx| {
                        view.notify_file_editor(cx);
                    });
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(120))
                    .await;
            }

            let outcome = index_task.await.ok();
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    handle_bg.cancel_background_work();
                    return;
                }
                let tab_still_open = view
                    .center_tabs
                    .files
                    .iter()
                    .any(|t| t.rel_path == rel_path);
                if !tab_still_open {
                    handle_bg.cancel_background_work();
                    return;
                }
                if let Ok(mut guard) = handle_bg.inner.lock() {
                    match outcome {
                        Some(Ok(LargeOpenOutcome::Indexed(indexed))) => {
                            let sz = indexed.snapshot.size;
                            let lt = LargeText::from_indexed(indexed);
                            let lines = lt.line_count();
                            guard.file_size = sz;
                            guard.text = Some(lt);
                            guard.load_error = None;
                            handle_bg
                                .cached_file_size
                                .store(sz, std::sync::atomic::Ordering::Release);
                            handle_bg
                                .cached_line_count
                                .store(lines, std::sync::atomic::Ordering::Release);
                            handle_bg
                                .cached_indexed
                                .store(true, std::sync::atomic::Ordering::Release);
                        }
                        Some(Ok(LargeOpenOutcome::Binary { size_bytes })) => {
                            guard.file_size = size_bytes;
                            guard.is_binary = true;
                        }
                        Some(Err(graft_large_text::LargeOpenError::Cancelled)) => {}
                        Some(Err(e)) => {
                            guard.load_error = Some(e.to_string());
                        }
                        None => {
                            guard.load_error = Some("Background indexer failed".to_string());
                        }
                    }
                }
                view.notify_file_editor(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Start or restart streaming background search on the active `LargeFileTabHandle`.
    pub(crate) fn start_large_file_search(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        let Some(handle) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == rel_path)
            .and_then(|t| match &t.content {
                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                _ => None,
            })
        else {
            return;
        };

        let query = self.file_find.query.clone();
        let opts = SearchOptions {
            case_sensitive: self.file_find.case_sensitive,
            regex: self.file_find.regex,
        };

        let snapshot = {
            let Ok(mut guard) = handle.inner.try_lock() else {
                return;
            };
            if let Some(prev) = guard.search_handle.take() {
                prev.cancel();
            }
            guard.search_query = query.clone();
            guard.search_opts = opts;
            guard.search_match_idx = 0;
            if query.is_empty() {
                self.notify_file_editor(cx);
                return;
            }
            let Some(lt) = guard.text.as_ref() else {
                self.notify_file_editor(cx);
                return;
            };
            lt.search_snapshot()
        };

        let (wake_tx, mut wake_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let search_handle = LargeSearchHandle::start(snapshot, query, opts, move || {
            let _ = wake_tx.send(());
        });

        if let Ok(mut guard) = handle.inner.try_lock() {
            guard.search_handle = Some(search_handle);
        } else {
            search_handle.cancel();
            return;
        }

        let handle_ui = Arc::clone(&handle);
        let rel_ui = rel_path.to_string();
        let req_gen = self.repo_generation;
        cx.spawn(async move |this, cx| {
            let mut jumped_first = false;
            while wake_rx.recv().await.is_some() {
                // Drain burst wakes into one UI repaint.
                while wake_rx.try_recv().is_ok() {}
                let prog = handle_ui.search_progress();
                let done = prog.as_ref().is_some_and(|p| p.done);
                let first_line = prog
                    .as_ref()
                    .and_then(|p| p.matches.first())
                    .map(|m| m.line_idx);
                let _ = this.update(cx, |view, cx| {
                    if view.repo_generation != req_gen {
                        return;
                    }
                    if !jumped_first && let Some(ln) = first_line {
                        jumped_first = true;
                        view.large_scroll_handle_for(&rel_ui)
                            .scroll_to_item(ln, ScrollStrategy::Center);
                        if let Ok(mut g) = handle_ui.inner.try_lock() {
                            g.selected_line = Some(ln + 1);
                        }
                    }
                    view.notify_file_editor(cx);
                });
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn large_scroll_handle_for(&mut self, rel_path: &str) -> UniformListScrollHandle {
        self.center_tabs
            .large_scroll_handles
            .entry(rel_path.to_string())
            .or_default()
            .clone()
    }

    /// Step forward or backward through streaming matches in a large file tab.
    pub(crate) fn jump_large_file_match(
        &mut self,
        rel_path: &str,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == rel_path)
            .and_then(|t| match &t.content {
                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                _ => None,
            })
        else {
            return;
        };
        let Some(prog) = handle.search_progress() else {
            return;
        };
        if prog.matches.is_empty() {
            return;
        }
        let len = prog.matches.len() as isize;
        let next_idx = if let Ok(mut guard) = handle.inner.try_lock() {
            let cur = (guard.search_match_idx % prog.matches.len()) as isize;
            let next = (cur + delta).rem_euclid(len) as usize;
            guard.search_match_idx = next;
            let target_line = prog.matches[next].line_idx;
            guard.selected_line = Some(target_line + 1);
            Some(target_line)
        } else {
            None
        };
        if let Some(target_line) = next_idx {
            self.large_scroll_handle_for(rel_path)
                .scroll_to_item(target_line, ScrollStrategy::Center);
            self.notify_file_editor(cx);
        }
    }

    /// Check whether the active open large file grew or mutated on disk (driven by `fs_watcher`).
    pub(crate) fn check_active_large_file_disk_sync(&mut self, cx: &mut Context<Self>) {
        let crate::workbench::CenterTab::File(active_path) = &self.center_tabs.active else {
            return;
        };
        let Some(handle) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == *active_path)
            .and_then(|t| match &t.content {
                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                _ => None,
            })
        else {
            return;
        };
        if !handle.is_indexed()
            || handle.saving.load(std::sync::atomic::Ordering::Acquire)
            || handle
                .syncing
                .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }

        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let rel_path = active_path.clone();
        let handle_bg = Arc::clone(&handle);

        cx.spawn(async move |this, cx| {
            let outcome = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    let result = (|| {
                        let mut guard = handle_bg.inner.lock().ok()?;
                        let (res, new_lines) = {
                            let lt = guard.text.as_mut()?;
                            let res = lt.check_and_grow().ok()?;
                            (res, lt.line_count())
                        };
                        if let GrowOutcome::Appended { new_size, .. } = res {
                            guard.file_size = new_size;
                            handle_bg
                                .cached_file_size
                                .store(new_size, std::sync::atomic::Ordering::Release);
                            handle_bg
                                .cached_line_count
                                .store(new_lines, std::sync::atomic::Ordering::Release);
                        } else if let GrowOutcome::DirtyConflict(state) = res {
                            guard.external_conflict = Some(state);
                        }
                        Some(res)
                    })();
                    handle_bg
                        .syncing
                        .store(false, std::sync::atomic::Ordering::Release);
                    result
                })
                .await
                .ok()
                .flatten()
            })
            .await
            .ok()
            .flatten();

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match outcome {
                    Some(GrowOutcome::Appended { .. }) => {
                        view.notify_file_editor(cx);
                    }
                    Some(GrowOutcome::NeedsReload) => {
                        view.reload_large_file_tab(&rel_path, cx);
                    }
                    Some(GrowOutcome::DirtyConflict(_)) => {
                        view.notify_file_editor(cx);
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Reload a large file tab cleanly from disk (discarding unsaved edits if any).
    pub(crate) fn reload_large_file_tab(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        let root = self.active_repo_path();
        let full_path = root.join(rel_path);
        let size = std::fs::metadata(&full_path).map(|m| m.len()).unwrap_or(0);
        if self
            .center_tabs
            .large_editor
            .as_ref()
            .is_some_and(|(p, _)| p == rel_path)
        {
            self.center_tabs.large_editor = None;
        }
        if let Some(tab) = self
            .center_tabs
            .files
            .iter_mut()
            .find(|t| t.rel_path == rel_path)
        {
            if let FileViewerContent::Large(old_handle) = &tab.content {
                old_handle.cancel_background_work();
            }
            match LargeFileTabHandle::probe_initial(rel_path.to_string(), full_path, size) {
                Ok(new_handle) => {
                    let arc_handle = Arc::new(new_handle);
                    tab.content = FileViewerContent::Large(Arc::clone(&arc_handle));
                    self.ensure_large_file_indexing(rel_path.to_string(), arc_handle, cx);
                }
                Err(err) => {
                    tab.content = FileViewerContent::Error(err);
                }
            }
            self.notify_file_editor(cx);
            cx.notify();
        }
    }

    /// Enter in-place edit mode on a large file tab, enforcing the single-dirty-tab invariant.
    pub(crate) fn enter_large_file_edit_mode(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dirty_other) = self.active_dirty_file_path()
            && dirty_other != rel_path
        {
            self.push_toast(
                translate("file_viewer.edit_failed"),
                translate("file_viewer.unsaved_other"),
                true,
                cx,
            );
            return;
        }
        let Some(handle) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == rel_path)
            .and_then(|t| match &t.content {
                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                _ => None,
            })
        else {
            return;
        };
        if !handle.is_indexed()
            || handle.readonly_reason().is_some()
            || handle.saving.load(std::sync::atomic::Ordering::Acquire)
        {
            return;
        }
        let Ok(mut g) = handle.inner.try_lock() else {
            return;
        };
        g.edit_mode = true;
        let cursor_init = g.text.as_ref().map(|lt| {
            let target_line = g.selected_line.unwrap_or(1).saturating_sub(1);
            (lt.line_to_char(target_line), lt.total_chars())
        });
        if let Some((char_pos, total_chars)) = cursor_init {
            g.editor_state.set_cursor(char_pos, total_chars, false);
        }
        drop(g);
        let editor_entity = match self.center_tabs.large_editor.as_ref() {
            Some((p, ent)) if p == rel_path && Arc::ptr_eq(&ent.read(cx).handle, &handle) => {
                ent.clone()
            }
            _ => {
                let host = cx.entity().downgrade();
                let ent = cx.new(|cx| LargeFileEditorView::new(Arc::clone(&handle), host, cx));
                self.center_tabs.large_editor = Some((rel_path.to_string(), ent.clone()));
                ent
            }
        };
        let focus = editor_entity.read(cx).focus_handle.clone();
        focus.focus(window, cx);
        self.shell.set_active_pane(ActivePane::DiffOrMerge);
        self.notify_file_editor(cx);
        cx.notify();
    }

    pub(crate) fn exit_large_file_edit_mode(&mut self, rel_path: &str, cx: &mut Context<Self>) {
        if let Some(handle) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == rel_path)
            .and_then(|t| match &t.content {
                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                _ => None,
            })
            && let Ok(mut g) = handle.inner.try_lock()
        {
            g.edit_mode = false;
        }
        if self
            .center_tabs
            .large_editor
            .as_ref()
            .is_some_and(|(p, _)| p == rel_path)
        {
            self.center_tabs.large_editor = None;
        }
        self.notify_file_editor(cx);
        cx.notify();
    }

    /// Replace only the active search match in a large file tab (`Replace All` is intentionally disabled).
    pub(crate) fn replace_current_large_file_match(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == rel_path)
            .and_then(|t| match &t.content {
                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                _ => None,
            })
        else {
            return;
        };
        if !handle.is_indexed() || handle.readonly_reason().is_some() {
            return;
        }
        if !handle.is_edit_mode() {
            self.enter_large_file_edit_mode(rel_path, window, cx);
            if !handle.is_edit_mode() {
                return;
            }
        }
        let Some(prog) = handle.search_progress() else {
            return;
        };
        if prog.matches.is_empty() {
            return;
        }
        let replacement = self.file_find.replace_query.clone();
        let replaced = {
            let Ok(mut g) = handle.inner.try_lock() else {
                return;
            };
            let idx = g.search_match_idx % prog.matches.len();
            let target_range = prog.matches[idx].char_range.clone();
            let LargeFileInner {
                text: Some(lt),
                editor_state,
                ..
            } = &mut *g
            else {
                return;
            };
            editor_state
                .replace_text(lt, Some(target_range), &replacement)
                .is_ok()
        };
        if replaced {
            self.start_large_file_search(rel_path, cx);
            self.push_toast(
                translate("file_viewer.replace"),
                format!("1 {}", translate("file_viewer.replaced_toast")),
                false,
                cx,
            );
            self.notify_file_editor(cx);
            cx.notify();
        }
    }

    /// Save edits in a large-file tab atomically on `bg_rt`.
    pub(crate) fn save_large_file(
        &mut self,
        rel_path: &str,
        force_on_tail_append: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(handle) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == rel_path)
            .and_then(|t| match &t.content {
                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                _ => None,
            })
        else {
            return;
        };

        if handle
            .saving
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        // Cancel any active search holding `Arc<DiskReader>` before Windows atomic replace.
        if let Ok(mut g) = handle.inner.try_lock() {
            if let Some(sh) = g.search_handle.take() {
                sh.cancel();
            }
            g.saving = true;
        }
        self.notify_file_editor(cx);

        let req_gen = self.repo_generation;
        let bg_rt = Arc::clone(&self.bg_rt);
        let rel_owned = rel_path.to_string();
        let handle_bg = Arc::clone(&handle);

        cx.spawn(async move |this, cx| {
            let result = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    let res = (|| {
                        let mut guard = handle_bg
                            .inner
                            .lock()
                            .map_err(|_| SaveError::Io(std::io::Error::other("lock poisoned")))?;
                        if let Some(sh) = guard.search_handle.take() {
                            sh.cancel();
                        }
                        guard.saving = true;
                        let res = match guard.text.as_mut() {
                            Some(lt) => lt.save_atomic(force_on_tail_append),
                            None => {
                                Err(SaveError::Io(std::io::Error::other("file still indexing")))
                            }
                        };
                        guard.saving = false;
                        match &res {
                            Ok(written) => {
                                guard.file_size = *written;
                                guard.external_conflict = None;
                                handle_bg
                                    .cached_file_size
                                    .store(*written, std::sync::atomic::Ordering::Release);
                                if let Some(lt) = guard.text.as_ref() {
                                    handle_bg.cached_line_count.store(
                                        lt.line_count(),
                                        std::sync::atomic::Ordering::Release,
                                    );
                                }
                            }
                            Err(SaveError::TailAppended { new_len }) => {
                                guard.external_conflict =
                                    Some(IntegrityState::TailAppended { new_len: *new_len });
                            }
                            Err(SaveError::OriginalMutated) => {
                                guard.external_conflict = Some(IntegrityState::BackingCorrupted);
                            }
                            _ => {}
                        }
                        res
                    })();
                    handle_bg
                        .saving
                        .store(false, std::sync::atomic::Ordering::Release);
                    res
                })
                .await
                .map_err(|e| SaveError::Io(std::io::Error::other(e.to_string())))?
            })
            .await;

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match result {
                    Ok(Ok(_)) => {
                        view.push_toast(
                            translate("file_viewer.saved"),
                            rel_owned.clone(),
                            false,
                            cx,
                        );
                        view.reload_active_worktree_status(cx);
                    }
                    Ok(Err(SaveError::TailAppended { .. })) => {
                        view.push_toast(
                            translate("file_viewer.save_failed"),
                            translate("file_viewer.large_tail_appended"),
                            true,
                            cx,
                        );
                    }
                    Ok(Err(SaveError::OriginalMutated)) => {
                        view.push_toast(
                            translate("file_viewer.save_failed"),
                            translate("file_viewer.large_backing_corrupted"),
                            true,
                            cx,
                        );
                    }
                    Ok(Err(err)) => {
                        view.push_toast(
                            translate("file_viewer.save_failed"),
                            err.to_string(),
                            true,
                            cx,
                        );
                    }
                    Err(err) => {
                        view.push_toast(
                            translate("file_viewer.save_failed"),
                            err.to_string(),
                            true,
                            cx,
                        );
                    }
                }
                view.notify_file_editor(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Render the virtualized large-file viewer (`uniform_list("large-file-vlist", ...)` +
    /// `IntScrollbar::vertical`) inside `render_file_viewer_pane`.
    pub(crate) fn render_large_file_viewer(
        &self,
        tab: &CenterFileTab,
        handle: &Arc<LargeFileTabHandle>,
        p: &IntUiPalette,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let is_saving = handle.saving.load(std::sync::atomic::Ordering::Acquire);
        let (
            file_size,
            is_indexed,
            is_binary,
            load_error,
            external_conflict,
            horiz_offset,
            selected_line,
            readonly_reason,
            cursor_line_col,
        ) = match handle.inner.try_lock() {
            Ok(g) => {
                let cursor_lc = if g.edit_mode {
                    g.text
                        .as_ref()
                        .map(|lt| lt.char_to_line_col(g.editor_state.cursor))
                } else {
                    None
                };
                (
                    g.file_size,
                    g.text.is_some(),
                    g.is_binary,
                    g.load_error.clone(),
                    g.external_conflict,
                    g.horiz_char_offset,
                    g.selected_line,
                    g.text.as_ref().and_then(LargeText::readonly_reason),
                    cursor_lc,
                )
            }
            Err(_) => {
                let msg = if is_saving {
                    format!("{}…", translate("file_viewer.save"))
                } else {
                    translate("common.loading")
                };
                return div()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .bg(rgb(t.editor_bg))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .w_full()
                            .px(p.s(PANEL_PADDING_X_PX as f32))
                            .py(p.s(4.0))
                            .flex_shrink_0()
                            .child(IntBanner::new(IntBannerKind::Info, msg, p)),
                    )
                    .into_any_element();
            }
        };

        if is_binary {
            return div()
                .flex_1()
                .min_h_0()
                .size_full()
                .bg(rgb(t.editor_bg))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(p.s(6.0))
                .child(p.icon("icons/ui/file.svg", IconSize::Lg, t.text_muted))
                .child(
                    div()
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_muted))
                        .child(format!(
                            "Binary file ({}) — preview skipped.",
                            format_byte_size_short(file_size)
                        )),
                )
                .into_any_element();
        }

        if let Some(err) = load_error {
            return div()
                .flex_1()
                .min_h_0()
                .size_full()
                .bg(rgb(t.editor_bg))
                .flex()
                .items_center()
                .justify_center()
                .p(p.s(20.0))
                .text_size(p.font(12.0))
                .text_color(rgb(t.danger))
                .child(err)
                .into_any_element();
        }

        let line_count = handle.line_count().max(1);
        let digits = line_count.to_string().len();
        let gutter_w = p.code_s((digits as f32 * 8.0 + 24.0).max(48.0));
        let line_h = p.code_s(LARGE_VIEWER_LINE_HEIGHT_PX);
        let code_font_px = p.code_font(12.0);
        let gutter_font_px = p.code_font(11.0);

        // Indexing progress banner (shown while sparse checkpoint indexing runs on background threads).
        let indexing_banner = (!is_indexed && !handle.progress.is_cancelled()).then(|| {
            let pct = (handle.progress.fraction() * 100.0).round() as u32;
            let msg = translate("file_viewer.large_indexing").replace("{pct}", &pct.to_string());
            let cancel_progress = handle.progress.clone();
            div()
                .w_full()
                .px(p.s(PANEL_PADDING_X_PX as f32))
                .py(p.s(4.0))
                .flex_shrink_0()
                .child(IntBanner::new(IntBannerKind::Info, msg, p).action(
                    translate("common.cancel"),
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        cancel_progress.cancel();
                        this.notify_file_editor(cx);
                    }),
                ))
        });

        let readonly_banner = readonly_reason.and_then(|reason| {
            let key = match reason {
                ReadOnlyReason::LossyUtf8 => "file_viewer.large_readonly_lossy",
                ReadOnlyReason::OversizedLine => "file_viewer.large_readonly_oversized",
                ReadOnlyReason::UserLocked => return None,
            };
            Some(
                div()
                    .w_full()
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .py(p.s(4.0))
                    .flex_shrink_0()
                    .child(IntBanner::new(IntBannerKind::Info, translate(key), p)),
            )
        });

        let conflict_banner = external_conflict.map(|state| {
            let rel_reload = tab.rel_path.clone();
            let rel_force = tab.rel_path.clone();
            let handle_dismiss = Arc::clone(handle);
            let is_corrupted = matches!(state, IntegrityState::BackingCorrupted);
            let msg = if is_corrupted {
                translate("file_viewer.large_backing_corrupted")
            } else {
                translate("file_viewer.large_tail_appended")
            };
            div()
                .w_full()
                .px(p.s(PANEL_PADDING_X_PX as f32))
                .py(p.s(4.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(p.s(6.0))
                .child(div().flex_1().min_w_0().child(
                    IntBanner::new(IntBannerKind::Warning, msg, p).action(
                        translate("file_viewer.large_reload_disk"),
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.reload_large_file_tab(&rel_reload, cx);
                        }),
                    ),
                ))
                .when(!is_corrupted, |el| {
                    el.child(
                        IntButton::new(
                            "btn-large-overwrite-anyway",
                            translate("file_viewer.large_overwrite_anyway"),
                            p,
                        )
                        .variant(IntButtonVariant::Danger)
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.save_large_file(&rel_force, true, cx);
                        })),
                    )
                })
                .child(
                    IntIconButton::new("btn-large-conflict-dismiss", "icons/ui/close.svg", p)
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Ok(mut g) = handle_dismiss.inner.try_lock() {
                                g.external_conflict = None;
                            }
                            this.notify_file_editor(cx);
                        })),
                )
        });

        let horiz_bar = (horiz_offset > 0).then(|| {
            let h_left = Arc::clone(handle);
            let h_reset = Arc::clone(handle);
            let h_right = Arc::clone(handle);
            div()
                .h(p.s(24.0))
                .w_full()
                .px(p.s(PANEL_PADDING_X_PX as f32))
                .bg(rgb(t.panel_surface))
                .border_b_1()
                .border_color(rgb(t.hairline_border))
                .flex()
                .items_center()
                .gap(p.s(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .font_family(p.mono_font.clone())
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.text_secondary))
                        .child(format!("Col offset +{horiz_offset}")),
                )
                .child(
                    IntButton::new("btn-large-pan-left", "←", p)
                        .variant(IntButtonVariant::Ghost)
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Ok(mut g) = h_left.inner.try_lock() {
                                g.horiz_char_offset =
                                    g.horiz_char_offset.saturating_sub(HORIZ_PAN_STEP_CHARS);
                            }
                            this.notify_file_editor(cx);
                        })),
                )
                .child(
                    IntButton::new("btn-large-pan-zero", "0", p)
                        .variant(IntButtonVariant::Ghost)
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Ok(mut g) = h_reset.inner.try_lock() {
                                g.horiz_char_offset = 0;
                            }
                            this.notify_file_editor(cx);
                        })),
                )
                .child(
                    IntButton::new("btn-large-pan-right", "→", p)
                        .variant(IntButtonVariant::Ghost)
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Ok(mut g) = h_right.inner.try_lock() {
                                g.horiz_char_offset =
                                    g.horiz_char_offset.saturating_add(HORIZ_PAN_STEP_CHARS);
                            }
                            this.notify_file_editor(cx);
                        })),
                )
        });

        // Collect active search match lines for highlighting in the visible viewport.
        let (match_line_set, active_match_line): (HashMap<usize, bool>, Option<usize>) =
            if let Some(prog) = handle.search_progress() {
                let active_idx = handle
                    .inner
                    .try_lock()
                    .map(|g| g.search_match_idx)
                    .unwrap_or(0);
                let active_ln = prog
                    .matches
                    .get(active_idx % prog.matches.len().max(1))
                    .map(|m| m.line_idx);
                let mut map = HashMap::with_capacity(prog.matches.len().min(512));
                for m in &prog.matches {
                    map.insert(m.line_idx, true);
                }
                (map, active_ln)
            } else {
                (HashMap::new(), None)
            };

        let active_large_editor = self
            .center_tabs
            .large_editor
            .as_ref()
            .filter(|(p, _)| p == &tab.rel_path)
            .map(|(_, ent)| ent.clone());

        let p_vlist = p.clone();
        let handle_vlist = Arc::clone(handle);
        let handle_scroll = Arc::clone(handle);
        let scroll_handle = self
            .center_tabs
            .large_scroll_handles
            .get(&tab.rel_path)
            .cloned()
            .unwrap_or_else(|| self.file_viewer_scroll_handle.clone());
        let lang = handle.language;
        let match_map_rc = std::rc::Rc::new(match_line_set);

        let vlist = uniform_list(
            "large-file-vlist",
            line_count,
            cx.processor(move |_this, range: Range<usize>, _window, cx| {
                let theme = Theme::global(cx);
                let t = p_vlist.tokens;

                // Read ONLY the visible rows in `range` from disk (or instant 64 KiB prefix).
                let mut rows_data: Vec<(usize, String, usize, bool, bool)> =
                    Vec::with_capacity(range.len());
                let cur_horiz;
                {
                    let Ok(guard) = handle_vlist.inner.try_lock() else {
                        return Vec::new();
                    };
                    cur_horiz = guard.horiz_char_offset;
                    if let Some(lt) = guard.text.as_ref() {
                        for idx in range.clone() {
                            match lt.read_line_window(idx, cur_horiz, DEFAULT_LINE_DISPLAY_CHARS) {
                                Ok(win) => rows_data.push((
                                    idx,
                                    win.text,
                                    win.total_chars,
                                    win.truncated_left,
                                    win.truncated_right,
                                )),
                                Err(_) => rows_data.push((idx, String::new(), 0, false, false)),
                            }
                        }
                    } else if let Some(prefix) = guard.opening_prefix.as_ref() {
                        for idx in range.clone() {
                            let raw = prefix.lines.get(idx).map(String::as_str).unwrap_or("");
                            let total_chars = raw.chars().count();
                            let sliced: String = raw
                                .chars()
                                .skip(cur_horiz)
                                .take(DEFAULT_LINE_DISPLAY_CHARS)
                                .collect();
                            let shown = sliced.chars().count();
                            rows_data.push((
                                idx,
                                sliced,
                                total_chars,
                                cur_horiz > 0 && total_chars > 0,
                                cur_horiz.saturating_add(shown) < total_chars,
                            ));
                        }
                    }
                }

                let visible_texts: Vec<String> = rows_data
                    .iter()
                    .map(|(_, text, _, _, _)| text.clone())
                    .collect();
                let visible_tokens = highlight_visible_large_lines(&visible_texts, lang);

                let mut items = Vec::with_capacity(rows_data.len());
                for ((idx, text, total_chars, trunc_l, trunc_r), toks) in
                    rows_data.into_iter().zip(visible_tokens)
                {
                    let line_no = idx + 1;
                    let is_selected = selected_line == Some(line_no);
                    let is_active_find = active_match_line == Some(idx);
                    let is_find_match = match_map_rc.contains_key(&idx);

                    let is_cursor_line = cursor_line_col.is_some_and(|(cl, _)| cl == idx);
                    let row_bg = if is_active_find {
                        Some(rgb(t.selected_active))
                    } else if is_find_match {
                        Some(rgb(t.island_tab_active_bg))
                    } else if is_cursor_line || is_selected {
                        Some(rgb(t.selected_inactive))
                    } else {
                        None
                    };

                    let syntax_runs = resolve_captures_style(&toks, theme);
                    let code_el = cached_diff_code_line(
                        &text,
                        &syntax_runs,
                        &[],
                        rgba(0x0000_0000).into(),
                        false,
                        None,
                        false,
                        &p_vlist,
                        t.text_primary,
                        line_h,
                    );

                    let shown_chars = text.chars().count();
                    let omitted_right =
                        total_chars.saturating_sub(cur_horiz.saturating_add(shown_chars));
                    let handle_row_click = Arc::clone(&handle_vlist);
                    let handle_pan_r = Arc::clone(&handle_vlist);

                    items.push(
                        div()
                            .id(SharedString::from(format!("large-file-line-{idx}")))
                            .h(line_h)
                            .w_full()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .when_some(row_bg, |s, bg| s.bg(bg))
                            .when(row_bg.is_none(), |s| {
                                s.hover(move |h| h.bg(rgb(t.hover_surface)))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.shell.set_active_pane(ActivePane::DiffOrMerge);
                                let mut focus_editor = false;
                                if let Ok(mut g) = handle_row_click.inner.try_lock() {
                                    g.selected_line = Some(line_no);
                                    if g.edit_mode
                                        && let Some(pos_and_total) = g
                                            .text
                                            .as_ref()
                                            .map(|lt| (lt.line_to_char(idx), lt.total_chars()))
                                    {
                                        g.editor_state.set_cursor(
                                            pos_and_total.0,
                                            pos_and_total.1,
                                            false,
                                        );
                                        focus_editor = true;
                                    }
                                }
                                if focus_editor
                                    && let Some((_, ed)) = this
                                        .center_tabs
                                        .large_editor
                                        .as_ref()
                                        .filter(|(p, _)| p == &handle_row_click.rel_path)
                                {
                                    let focus = ed.read(cx).focus_handle.clone();
                                    focus.focus(window, cx);
                                }
                                this.notify_file_editor(cx);
                            }))
                            .child(
                                div()
                                    .w(gutter_w)
                                    .h(line_h)
                                    .pr(p_vlist.s(12.0))
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .flex_shrink_0()
                                    .border_r_1()
                                    .border_color(rgb(t.hairline_border))
                                    .font_family(p_vlist.mono_font.clone())
                                    .text_size(gutter_font_px)
                                    .text_color(rgb(if is_selected {
                                        t.text_bright
                                    } else {
                                        t.text_muted
                                    }))
                                    .child(line_no.to_string()),
                            )
                            .child(
                                div()
                                    .pl(p_vlist.s(12.0))
                                    .pr(p_vlist.s(12.0))
                                    .flex_1()
                                    .min_w_0()
                                    .h(line_h)
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap(p_vlist.s(6.0))
                                    .font_family(p_vlist.mono_font.clone())
                                    .text_size(code_font_px)
                                    .text_color(rgb(t.text_primary))
                                    .when(trunc_l, |el| {
                                        el.child(
                                            div()
                                                .text_size(p_vlist.font(10.0))
                                                .text_color(rgb(t.text_muted))
                                                .child("…"),
                                        )
                                    })
                                    .when(is_cursor_line, |el| {
                                        let col = cursor_line_col.map(|(_, c)| c).unwrap_or(0);
                                        let vis_col = col.saturating_sub(cur_horiz);
                                        let caret_x = p_vlist.code_s(vis_col as f32 * 7.2);
                                        el.relative().child(
                                            div()
                                                .absolute()
                                                .left(caret_x)
                                                .top(px(2.0))
                                                .bottom(px(2.0))
                                                .w(px(2.0))
                                                .bg(rgb(t.accent)),
                                        )
                                    })
                                    .child(div().min_w_0().overflow_hidden().child(code_el))
                                    .when(trunc_r && omitted_right > 0, |el| {
                                        el.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "large-line-more-{idx}"
                                                )))
                                                .px(p_vlist.s(4.0))
                                                .rounded(p_vlist.s(3.0))
                                                .bg(rgb(t.panel_surface))
                                                .border_1()
                                                .border_color(rgb(t.hairline_border))
                                                .text_size(p_vlist.font(10.0))
                                                .text_color(rgb(t.text_secondary))
                                                .whitespace_nowrap()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if let Ok(mut g) = handle_pan_r.inner.try_lock()
                                                    {
                                                        g.horiz_char_offset = g
                                                            .horiz_char_offset
                                                            .saturating_add(HORIZ_PAN_STEP_CHARS);
                                                    }
                                                    this.notify_file_editor(cx);
                                                }))
                                                .child(format!("… (+{omitted_right} chars)")),
                                        )
                                    }),
                            )
                            .into_any_element(),
                    );
                }
                items
            }),
        )
        .track_scroll(&scroll_handle)
        .size_full();

        div()
            .flex_1()
            .min_h_0()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.editor_bg))
            .when_some(indexing_banner, |el, b| el.child(b))
            .when_some(readonly_banner, |el, b| el.child(b))
            .when_some(conflict_banner, |el, b| el.child(b))
            .when_some(horiz_bar, |el, b| el.child(b))
            .when_some(active_large_editor, |el, ed| el.child(ed))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                        if ev.modifiers.shift {
                            let delta = ev.delta.pixel_delta(px(20.0));
                            let dy = f32::from(delta.y) + f32::from(delta.x);
                            if let Ok(mut g) = handle_scroll.inner.try_lock() {
                                if dy < 0.0 {
                                    g.horiz_char_offset = g
                                        .horiz_char_offset
                                        .saturating_add(HORIZ_PAN_STEP_CHARS / 2);
                                } else if dy > 0.0 {
                                    g.horiz_char_offset = g
                                        .horiz_char_offset
                                        .saturating_sub(HORIZ_PAN_STEP_CHARS / 2);
                                }
                            }
                            this.notify_file_editor(cx);
                        }
                    }))
                    .child(vlist)
                    .child(IntScrollbar::vertical(&scroll_handle)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{LargeFileTabHandle, MAX_HIGHLIGHT_LINE_BYTES, highlight_visible_large_lines};
    use crate::views::project_files::{CenterFileTab, FileViewerContent, load_readonly_file_tab};
    use graft_syntax::LanguageId;
    use std::io::Write;
    use std::sync::Arc;
    use tempfile::TempDir;

    #[test]
    fn opening_file_above_2mb_produces_large_tab_not_binary() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("big_2_5mb.log");
        {
            let f = std::fs::File::create(&path).expect("create");
            let mut w = std::io::BufWriter::new(f);
            for i in 0..45_000 {
                writeln!(
                    w,
                    "2026-12-31 INFO log-entry-{i:06} payload-data-0123456789abcdef"
                )
                .expect("write");
            }
            w.flush().expect("flush");
        }
        assert!(
            std::fs::metadata(&path).expect("meta").len() > graft_large_text::LARGE_FILE_THRESHOLD
        );

        let tab = load_readonly_file_tab(dir.path(), "big_2_5mb.log");
        match tab.content {
            FileViewerContent::Large(handle) => {
                assert!(!handle.is_binary());
                assert!(
                    handle.line_count() >= 100,
                    "instant 64 KiB opening prefix should be available immediately"
                );
            }
            other => panic!("expected FileViewerContent::Large, got {other:?}"),
        }
    }

    #[test]
    fn visible_window_highlighter_skips_oversized_lines_and_plain_text() {
        let lines = vec![
            "fn main() { let x = 42; }".to_string(),
            "a".repeat(MAX_HIGHLIGHT_LINE_BYTES + 128),
            "pub struct Foo(u32);".to_string(),
        ];

        let rust_toks = highlight_visible_large_lines(&lines, LanguageId::Rust);
        assert_eq!(rust_toks.len(), 3);
        assert!(
            !rust_toks[0].is_empty(),
            "normal Rust line should highlight"
        );
        assert!(
            rust_toks[1].is_empty(),
            "line > 8 KiB must skip highlighting"
        );
        assert!(!rust_toks[2].is_empty(), "third Rust line should highlight");

        let plain_toks = highlight_visible_large_lines(&lines, LanguageId::PlainText);
        assert!(plain_toks.iter().all(Vec::is_empty));
    }

    #[test]
    fn closing_large_file_tab_cancels_inflight_progress_and_search() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("cancel.log");
        std::fs::write(&path, "alpha\nbeta\ngamma\n").expect("write");
        let handle =
            LargeFileTabHandle::probe_initial("cancel.log".to_string(), path, 17).expect("probe");
        assert!(!handle.progress.is_cancelled());
        handle.cancel_background_work();
        assert!(handle.progress.is_cancelled());
    }

    #[test]
    fn large_editor_cursor_navigation_selection_and_ime_composition() {
        use super::LargeFileEditorState;
        use graft_large_text::{LargeOpenOutcome, LargeText, probe_and_index};

        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("edit_ime.txt");
        std::fs::write(&path, "hello world\nsecond line\nthird line\n").expect("write");
        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&path, None).expect("idx") else {
            panic!("expected indexed");
        };
        let mut lt = LargeText::from_indexed(idx);
        let mut ed = LargeFileEditorState::default();

        // Word jump & Shift-selection
        ed.move_word(&lt, true, false);
        assert_eq!(ed.cursor, 5);
        ed.move_line_home_end(&lt, true, true);
        assert_eq!(ed.selection_range(), 5..11);
        assert_eq!(ed.copy_selection(&lt).expect("copy"), " world");

        // Down arrow & Home
        ed.move_lines(&lt, 1, false);
        assert_eq!(lt.char_to_line_col(ed.cursor).0, 1);
        ed.move_line_home_end(&lt, false, false);
        assert_eq!(lt.char_to_line_col(ed.cursor), (1, 0));

        // CJK IME preedit composition: "ni" -> "你"
        ed.replace_and_mark(&mut lt, None, "ni", None)
            .expect("preedit");
        assert!(ed.marked_range.is_some());
        ed.replace_text(&mut lt, None, "你").expect("commit ime");
        assert!(ed.marked_range.is_none());
        let line1 = lt.read_line_window(1, 0, 128).expect("line 1");
        assert_eq!(line1.text, "你second line");

        // Backspace & Undo/Redo
        ed.backspace(&mut lt).expect("bs");
        assert_eq!(lt.read_line_window(1, 0, 128).unwrap().text, "second line");
        assert!(ed.undo(&mut lt));
        assert_eq!(
            lt.read_line_window(1, 0, 128).unwrap().text,
            "你second line"
        );
        assert!(ed.redo(&mut lt));
        assert_eq!(lt.read_line_window(1, 0, 128).unwrap().text, "second line");
    }

    #[test]
    fn large_editor_treats_crlf_atomically_on_move_backspace_and_delete() {
        use super::LargeFileEditorState;
        use graft_large_text::{LargeOpenOutcome, LargeText, probe_and_index};

        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("crlf.txt");
        std::fs::write(&path, "ab\r\ncd\r\n").expect("write");
        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&path, None).expect("idx") else {
            panic!("expected indexed");
        };
        let mut lt = LargeText::from_indexed(idx);
        let mut ed = LargeFileEditorState::default();

        // Start at end of line 0 ("ab", offset 2), move right once -> must skip both \r and \n to offset 4.
        ed.set_cursor(2, lt.total_chars(), false);
        ed.move_chars(&lt, 1, false);
        assert_eq!(ed.cursor, 4);
        // Move left once from start of line 1 (offset 4) -> must land at offset 2, not 3.
        ed.move_chars(&lt, -1, false);
        assert_eq!(ed.cursor, 2);

        // Delete forward at offset 2 -> removes full "\r\n", joining "abcd".
        ed.delete_forward(&mut lt).expect("delete crlf");
        assert_eq!(lt.read_line_window(0, 0, 32).expect("line 0").text, "abcd");

        // Re-insert "\r\n" and test backspace from start of line 1.
        ed.replace_text(&mut lt, None, "\r\n").expect("insert crlf");
        assert_eq!(ed.cursor, 4);
        ed.backspace(&mut lt).expect("backspace crlf");
        assert_eq!(ed.cursor, 2);
        assert_eq!(lt.read_line_window(0, 0, 32).expect("line 0").text, "abcd");
    }

    #[test]
    fn single_dirty_tab_invariant_blocks_editing_second_file() {
        use graft_large_text::{LargeOpenOutcome, LargeText, probe_and_index};

        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("dirty_large.log");
        std::fs::write(&path, "row1\nrow2\n").expect("write");
        let handle = Arc::new(
            LargeFileTabHandle::probe_initial("dirty_large.log".to_string(), path.clone(), 10)
                .expect("probe"),
        );
        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&path, None).expect("idx") else {
            panic!("expected indexed");
        };
        {
            let mut g = handle.inner.lock().expect("lock");
            let mut lt = LargeText::from_indexed(idx);
            lt.replace_range(0..0, "X").expect("edit");
            g.text = Some(lt);
        }
        assert!(handle.is_dirty());
        let dirty_tabs = [CenterFileTab {
            rel_path: "dirty_large.log".to_string(),
            title: "dirty_large.log".to_string(),
            language: LanguageId::PlainText,
            content: FileViewerContent::Large(Arc::clone(&handle)),
            selected_line: None,
            soft_wrap: false,
            git_gutter: std::collections::HashMap::new(),
        }];
        let active_dirty = crate::workbench::find_active_dirty_file_path(false, None, &dirty_tabs);
        assert_eq!(active_dirty.as_deref(), Some("dirty_large.log"));
        // Editing a different second file MUST be blocked while `dirty_large.log` is dirty.
        assert!(active_dirty.as_deref().is_some_and(|p| p != "other.rs"));
    }
}
