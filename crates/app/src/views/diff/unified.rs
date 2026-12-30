// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Unified Diff hunk renderer with dual Old/New line numbers, word-level inline highlights,
//! syntax coloring, and per-hunk stage/revert controls.

use super::syntax::{
    byte_index_from_x, cached_diff_code_line, resolve_line_syntax, word_byte_range_at,
};
use super::{DIFF_LINE_HEIGHT_PX, MAX_DIFF_LINES};
use crate::workbench::{DiffHighlightMode, DiffSource, DiffStagedScope, GraftWindow};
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
        let cache = if self.diff_opts.show_syntax {
            self.diff_data.syntax_cache.as_deref()
        } else {
            None
        };
        let render_cache = self.diff_data.render_cache.as_deref();
        let working_info: Option<(String, DiffStagedScope)> = match &self.diff_data.source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };
        let is_working = working_info.is_some();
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

            // Reuse precomputed word-level inline diffs without cloning when available.
            let pre = render_cache.and_then(|c| c.hunks.get(hunk_idx));
            let mut fallback_old: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            let mut fallback_new: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            if pre.is_none() {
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
            }

            let mut old_ln = hunk.old_start;
            let mut new_ln = hunk.new_start;
            for (line_idx, (kind, text)) in hunk.lines.iter().enumerate() {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let global_row = rendered.len();
                let (old_label, new_label, bg, gutter_bar, syntax_runs, word_spans, word_bg) =
                    match kind {
                        DiffLineKind::Added => {
                            let ln = new_ln;
                            new_ln += 1;
                            let syn = resolve_line_syntax(cache, true, Some(ln), Theme::global(cx));
                            let ws: &[InlineSpan] = if let Some(p) = pre {
                                p.new_word_spans(ln)
                            } else {
                                fallback_new.get(&ln).map(Vec::as_slice).unwrap_or(&[])
                            };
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
                            let ws: &[InlineSpan] = if let Some(p) = pre {
                                p.old_word_spans(ln)
                            } else {
                                fallback_old.get(&ln).map(Vec::as_slice).unwrap_or(&[])
                            };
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
                                &[][..],
                                add_word_bg,
                            )
                        }
                    };

                let hl_mode = self.diff_opts.highlight_mode;
                let line_bg = if hl_mode == DiffHighlightMode::None {
                    t.editor_bg
                } else {
                    bg
                };
                let effective_words: &[InlineSpan] = if hl_mode == DiffHighlightMode::Words {
                    word_spans
                } else {
                    &[]
                };
                let show_ws = self.diff_opts.show_whitespaces;
                let soft_wrap = self.diff_opts.soft_wrap;
                let char_w = p.code_s_f32(12.0) * 0.60;
                let pad_left_px = p.code_s_f32(10.0);
                let sel_bg: Hsla = rgb(t.selected_active).into();
                let row_sel_range = self
                    .diff_viewport
                    .selection
                    .and_then(|sel| sel.row_byte_range(true, global_row, text.len()));
                let text_down = text.clone();
                let text_move = text.clone();
                let origin_down = self.diff_viewport.unified_code_origin_x.clone();
                let origin_move = self.diff_viewport.unified_code_origin_x.clone();
                let is_first_row = global_row == 0;
                let origin_track = self.diff_viewport.unified_code_origin_x.clone();

                let is_changed_line = matches!(kind, DiffLineKind::Added | DiffLineKind::Removed);
                let line_actions: Option<AnyElement> =
                    working_info.as_ref().map(|(file_path, scope)| {
                        let is_staged = *scope == DiffStagedScope::Staged;
                        if !is_changed_line {
                            return div()
                                .w(p.code_s(28.0))
                                .h_full()
                                .flex_shrink_0()
                                .into_any_element();
                        }
                        let fp_stage = file_path.clone();
                        let fp_revert = file_path.clone();
                        let hk_stage = hunk.clone();
                        let hk_revert = hunk.clone();
                        div()
                            .w(p.code_s(28.0))
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "uni-stage-line-{hunk_idx}-{line_idx}"
                                    )))
                                    .w(p.code_s(13.0))
                                    .h(p.code_s(15.0))
                                    .rounded(p.code_s(2.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(p.code_font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg))
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if is_staged {
                                            this.action_unstage_lines(
                                                fp_stage.clone(),
                                                hk_stage.clone(),
                                                vec![line_idx],
                                                cx,
                                            );
                                        } else {
                                            this.action_stage_lines(
                                                fp_stage.clone(),
                                                hk_stage.clone(),
                                                vec![line_idx],
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(if is_staged { "−" } else { "+" }),
                            )
                            .when(!is_staged, |row| {
                                row.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "uni-revert-line-{hunk_idx}-{line_idx}"
                                        )))
                                        .w(p.code_s(13.0))
                                        .h(p.code_s(15.0))
                                        .rounded(p.code_s(2.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(p.code_font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(rgb(t.danger)).text_color(rgb(t.danger_fg))
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_revert_lines(
                                                fp_revert.clone(),
                                                hk_revert.clone(),
                                                vec![line_idx],
                                                cx,
                                            );
                                        }))
                                        .child("×"),
                                )
                            })
                            .into_any_element()
                    });

                // Official JetBrains Unified Diff: Dual Old|New line numbers + optional line actions + 3px vertical VCS bar + clean code margin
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
                                .w(p.code_s(if is_working { 89.0 } else { 61.0 }))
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
                                .when_some(line_actions, |el, acts| el.child(acts))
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
                                        this.diff_viewport.selected_header_text = None;
                                        let rel_x = f32::from(ev.position.x)
                                            - origin_down.get()
                                            - pad_left_px;
                                        let col = byte_index_from_x(&text_down, rel_x, char_w);
                                        if ev.click_count >= 3 {
                                            this.diff_viewport.selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row: global_row,
                                                    anchor_col: 0,
                                                    head_row: global_row,
                                                    head_col: text_down.len(),
                                                });
                                            this.diff_viewport.selecting_lines = false;
                                        } else if ev.click_count == 2 {
                                            let wr = word_byte_range_at(&text_down, col);
                                            this.diff_viewport.selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row: global_row,
                                                    anchor_col: wr.start,
                                                    head_row: global_row,
                                                    head_col: wr.end,
                                                });
                                            this.diff_viewport.selecting_lines = false;
                                        } else if ev.modifiers.shift {
                                            let (anchor_row, anchor_col) =
                                                match this.diff_viewport.selection {
                                                    Some(s) => (s.anchor_row, s.anchor_col),
                                                    None => (global_row, col),
                                                };
                                            this.diff_viewport.selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row,
                                                    anchor_col,
                                                    head_row: global_row,
                                                    head_col: col,
                                                });
                                            this.diff_viewport.selecting_lines = false;
                                        } else {
                                            this.diff_viewport.selection =
                                                Some(crate::workbench::DiffTextSelection {
                                                    is_right: true,
                                                    anchor_row: global_row,
                                                    anchor_col: col,
                                                    head_row: global_row,
                                                    head_col: col,
                                                });
                                            this.diff_viewport.selecting_lines = true;
                                        }
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_move(cx.listener(
                                    move |this, ev: &MouseMoveEvent, _, cx| {
                                        if this.diff_viewport.selecting_lines
                                            && ev.pressed_button == Some(MouseButton::Left)
                                            && let Some(mut sel) = this.diff_viewport.selection
                                        {
                                            let rel_x = f32::from(ev.position.x)
                                                - origin_move.get()
                                                - pad_left_px;
                                            let col = byte_index_from_x(&text_move, rel_x, char_w);
                                            if sel.head_row != global_row || sel.head_col != col {
                                                sel.head_row = global_row;
                                                sel.head_col = col;
                                                this.diff_viewport.selection = Some(sel);
                                                this.notify_diff_viewer(cx);
                                            }
                                        }
                                    },
                                ))
                                .child(cached_diff_code_line(
                                    text,
                                    &syntax_runs,
                                    effective_words,
                                    word_bg,
                                    show_ws,
                                    row_sel_range.map(|r| (r, sel_bg)),
                                    soft_wrap,
                                    p,
                                    t.text_primary,
                                    px(line_h),
                                )),
                        )
                        .into_any_element(),
                );
            }
        }
        div().min_w_full().flex().flex_col().children(rendered)
    }
}
