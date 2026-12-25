// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Unified Diff hunk renderer with dual Old/New line numbers, word-level inline highlights,
//! syntax coloring, and per-hunk stage/revert controls.

use super::syntax::{resolve_line_syntax, styled_code_line_with_ws};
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
            self.diff_syntax_cache.as_ref()
        } else {
            None
        };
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

            // Compute word-level inline diffs for paired Removed/Added lines.
            let sbs_rows = build_side_by_side_rows(hunk);
            let mut old_word_map: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            let mut new_word_map: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            for r in &sbs_rows {
                if r.left_kind == DiffLineKind::Removed && r.right_kind == DiffLineKind::Added {
                    let (ow, nw) = compute_inline_diff_spans(&r.left_text, &r.right_text);
                    if let Some(lno) = r.left_line_no {
                        old_word_map.insert(lno, ow);
                    }
                    if let Some(rno) = r.right_line_no {
                        new_word_map.insert(rno, nw);
                    }
                }
            }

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

                let row_selected = match self.diff_selected_lines {
                    Some((_, a, b)) => global_row >= a.min(b) && global_row <= a.max(b),
                    None => false,
                };
                let text_copy = text.clone();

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
                        .bg(rgb(if row_selected {
                            t.selected_active
                        } else {
                            line_bg
                        }))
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
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.diff_selected_header_text = None;
                                        this.diff_selected_lines =
                                            Some((true, global_row, global_row));
                                        this.diff_selecting_lines = true;
                                        if ev.click_count >= 2 {
                                            this.copy_to_clipboard(text_copy.clone(), cx);
                                        } else {
                                            cx.notify();
                                        }
                                    }),
                                )
                                .on_mouse_move(cx.listener(
                                    move |this, ev: &MouseMoveEvent, _, cx| {
                                        if this.diff_selecting_lines
                                            && ev.pressed_button == Some(MouseButton::Left)
                                            && let Some((side, anchor, active)) =
                                                this.diff_selected_lines
                                            && active != global_row
                                        {
                                            this.diff_selected_lines =
                                                Some((side, anchor, global_row));
                                            cx.notify();
                                        }
                                    },
                                ))
                                .child(styled_code_line_with_ws(
                                    text,
                                    &syntax_runs,
                                    effective_words,
                                    word_bg,
                                    show_ws,
                                )),
                        )
                        .into_any_element(),
                );
            }
        }
        div().min_w_full().flex().flex_col().children(rendered)
    }
}
