// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Unified Diff hunk renderer with dual Old/New line numbers, word-level inline highlights,
//! syntax coloring, and per-hunk stage/revert controls.

use super::syntax::{
    byte_index_from_x, resolve_line_syntax, styled_code_line_with_selection, word_byte_range_at,
};
use super::{DIFF_LINE_HEIGHT_PX, MAX_DIFF_LINES};
use crate::workbench::{DiffHighlightMode, DiffSource, GraftWindow};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::{
    DiffHunk, DiffLineKind, InlineSpan, build_side_by_side_rows, compute_inline_diff_spans,
};
use graft_ui_shell::components::IntUiPalette;
use std::collections::HashMap;

impl GraftWindow {
    pub(super) fn render_unified_hunks(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = p.tokens;
        let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = if self.diff_show_syntax {
            self.diff_syntax_cache.as_deref()
        } else {
            None
        };
        let render_cache = self.diff_render_cache.as_deref();
        let is_working = matches!(self.diff_source, DiffSource::WorkingFile { .. });
        let mut rendered: Vec<AnyElement> = Vec::new();
        let mut prev_old_end = 1usize;

        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if rendered.len() >= MAX_DIFF_LINES {
                break;
            }
            let skipped = hunk.old_start.saturating_sub(prev_old_end);
            if hunk_idx > 0 || skipped > 0 || is_working {
                rendered.push(self.render_folded_separator(hunk_idx, 'u', skipped, hunk, p, cx));
            }
            prev_old_end = hunk.old_start + hunk.old_count;

            // Reuse precomputed word-level inline diffs when available.
            let mut fallback_old: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            let mut fallback_new: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            let (old_word_map, new_word_map) = if let Some(pre) =
                render_cache.and_then(|c| c.hunks.get(hunk_idx))
            {
                (&pre.old_word_map, &pre.new_word_map)
            } else {
                let sbs_rows = build_side_by_side_rows(hunk);
                for r in &sbs_rows {
                    if r.left_kind == DiffLineKind::Removed && r.right_kind == DiffLineKind::Added {
                        let (ow, nw) = compute_inline_diff_spans(&r.left_text, &r.right_text);
                        if let Some(lno) = r.left_line_no {
                            fallback_old.insert(lno, ow);
                        }
                        if let Some(rno) = r.right_line_no {
                            fallback_new.insert(rno, nw);
                        }
                    }
                }
                (&fallback_old, &fallback_new)
            };

            let mut old_ln = hunk.old_start;
            let mut new_ln = hunk.new_start;
            for (global_row, (kind, text)) in (rendered.len()..).zip(hunk.lines.iter()) {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let (old_label, new_label, bg, gutter_bar, syntax_runs, word_spans, word_bg) =
                    match kind {
                        DiffLineKind::Added => {
                            let ln = new_ln;
                            new_ln += 1;
                            let syn = resolve_line_syntax(cache, true, Some(ln), Theme::global(cx));
                            let ws = new_word_map.get(&ln).cloned().unwrap_or_default();
                            (
                                String::new(),
                                format!("{ln:>3}"),
                                t.diff_add_bg,
                                Some(t.diff_add_gutter),
                                syn,
                                ws,
                                add_word_bg,
                            )
                        }
                        DiffLineKind::Removed => {
                            let ln = old_ln;
                            old_ln += 1;
                            let syn =
                                resolve_line_syntax(cache, false, Some(ln), Theme::global(cx));
                            let ws = old_word_map.get(&ln).cloned().unwrap_or_default();
                            (
                                format!("{ln:>3}"),
                                String::new(),
                                t.diff_del_bg,
                                Some(t.diff_del_gutter),
                                syn,
                                ws,
                                del_word_bg,
                            )
                        }
                        DiffLineKind::Context | DiffLineKind::Padding => {
                            let oln = old_ln;
                            let nln = new_ln;
                            old_ln += 1;
                            new_ln += 1;
                            let syn =
                                resolve_line_syntax(cache, true, Some(nln), Theme::global(cx));
                            (
                                format!("{oln:>3}"),
                                format!("{nln:>3}"),
                                t.editor_bg,
                                None,
                                syn,
                                Vec::new(),
                                add_word_bg,
                            )
                        }
                    };

                let hl_mode = self.diff_highlight_mode;
                let line_bg = if hl_mode == DiffHighlightMode::None {
                    t.editor_bg
                } else {
                    bg
                };
                let effective_words: &[InlineSpan] = if hl_mode == DiffHighlightMode::Words {
                    &word_spans
                } else {
                    &[]
                };
                let show_ws = self.diff_show_whitespaces;
                let soft_wrap = self.diff_soft_wrap;
                let char_w = p.code_s_f32(12.0) * 0.60;
                let pad_left_px = p.code_s_f32(10.0);
                let sel_bg: Hsla = rgb(t.selected_active).into();
                let row_sel_range = self
                    .diff_selection
                    .and_then(|sel| sel.row_byte_range(true, global_row, text.len()));
                let text_down = text.clone();
                let text_move = text.clone();
                let origin_down = self.diff_unified_code_origin_x.clone();
                let origin_move = self.diff_unified_code_origin_x.clone();
                let is_first_row = global_row == 0;
                let origin_track = self.diff_unified_code_origin_x.clone();

                // Official JetBrains Unified Diff: Dual Old|New line numbers + 3px vertical VCS bar + clean code margin
                rendered.push(
                    div()
                        .w_full()
                        .when(!soft_wrap, |d| d.h(px(line_h)))
                        .when(soft_wrap, |d| d.min_h(px(line_h)))
                        .flex()
                        .items_center()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(12.0))
                        .bg(rgb(line_bg))
                        .child(
                            div()
                                .w(p.code_s(61.0))
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.open_context_menu(
                                            f32::from(ev.position.x),
                                            f32::from(ev.position.y),
                                            crate::workbench::ContextMenuTarget::DiffGutter,
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    div()
                                        .w(p.code_s(29.0))
                                        .pr(p.code_s(4.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(p.code_font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(old_label),
                                )
                                .child(
                                    div()
                                        .w(p.code_s(29.0))
                                        .pr(p.code_s(5.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(p.code_font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(new_label),
                                )
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h_full()
                                        .when_some(gutter_bar, |el, col| el.bg(rgb(col))),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("uni-code-{global_row}")))
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .cursor_text()
                                .pl(p.code_s(10.0))
                                .pr(p.code_s(16.0))
                                .when(!soft_wrap, |d| d.whitespace_nowrap())
                                .text_color(rgb(t.text_primary))
                                .when(is_first_row, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .w(px(1.0))
                                            .h(px(1.0))
                                            .child(canvas(
                                                move |bounds, _, _| {
                                                    origin_track.set(f32::from(bounds.origin.x));
                                                },
                                                |_, _, _, _| {},
                                            )),
                                    )
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.diff_selected_header_text = None;
                                        let rel_x = f32::from(ev.position.x)
                                            - origin_down.get()
                                            - pad_left_px;
                                        let col = byte_index_from_x(&text_down, rel_x, char_w);
                                        if ev.click_count >= 3 {
                                            this.diff_selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row: global_row,
                                                    anchor_col: 0,
                                                    head_row: global_row,
                                                    head_col: text_down.len(),
                                                });
                                            this.diff_selecting_lines = false;
                                        } else if ev.click_count == 2 {
                                            let wr = word_byte_range_at(&text_down, col);
                                            this.diff_selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row: global_row,
                                                    anchor_col: wr.start,
                                                    head_row: global_row,
                                                    head_col: wr.end,
                                                });
                                            this.diff_selecting_lines = false;
                                        } else if ev.modifiers.shift {
                                            let (anchor_row, anchor_col) = match this.diff_selection
                                            {
                                                Some(s) => (s.anchor_row, s.anchor_col),
                                                None => (global_row, col),
                                            };
                                            this.diff_selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row,
                                                    anchor_col,
                                                    head_row: global_row,
                                                    head_col: col,
                                                });
                                            this.diff_selecting_lines = false;
                                        } else {
                                            this.diff_selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row: global_row,
                                                    anchor_col: col,
                                                    head_row: global_row,
                                                    head_col: col,
                                                });
                                            this.diff_selecting_lines = true;
                                        }
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_move(cx.listener(
                                    move |this, ev: &MouseMoveEvent, _, cx| {
                                        if this.diff_selecting_lines
                                            && ev.pressed_button == Some(MouseButton::Left)
                                            && let Some(mut sel) = this.diff_selection
                                        {
                                            let rel_x = f32::from(ev.position.x)
                                                - origin_move.get()
                                                - pad_left_px;
                                            let col = byte_index_from_x(&text_move, rel_x, char_w);
                                            if sel.head_row != global_row || sel.head_col != col {
                                                sel.head_row = global_row;
                                                sel.head_col = col;
                                                this.diff_selection = Some(sel);
                                                cx.notify();
                                            }
                                        }
                                    },
                                ))
                                .child(styled_code_line_with_selection(
                                    text,
                                    &syntax_runs,
                                    effective_words,
                                    word_bg,
                                    show_ws,
                                    row_sel_range.map(|r| (r, sel_bg)),
                                )),
                        )
                        .into_any_element(),
                );
            }
        }
        div().min_w_full().flex().flex_col().children(rendered)
    }
}
