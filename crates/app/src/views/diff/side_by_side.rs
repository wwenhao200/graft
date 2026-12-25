// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Side-by-Side Diff hunk renderer, JetBrains `DiffDrawUtil` Bezier divider bands,
//! and inline hunk stage/revert divider triggers.

use super::syntax::{format_blame_gutter, resolve_line_syntax, styled_code_line_with_ws};
use super::{
    DIFF_DIVIDER_WIDTH_PX, DIFF_LINE_HEIGHT_PX, MAX_DIFF_LINES, clamp_diff_split_ratio,
    with_split_flex,
};
use crate::workbench::{DiffHighlightMode, DiffSource, DiffStagedScope, GraftWindow};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::{
    DiffHunk, DiffLineKind, SideBySideRow, build_side_by_side_rows, compute_inline_diff_spans,
};
use graft_ui_shell::components::IntUiPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SbsChangeKind {
    Modified,
    Inserted,
    Deleted,
}

#[derive(Debug, Clone)]
pub(super) struct SbsDividerBand {
    pub left_y0: f32,
    pub left_y1: f32,
    pub right_y0: f32,
    pub right_y1: f32,
    pub color: u32,
}

pub(super) fn classify_sbs_row(row: &SideBySideRow) -> Option<SbsChangeKind> {
    match (row.left_kind, row.right_kind) {
        (DiffLineKind::Removed, DiffLineKind::Added) => Some(SbsChangeKind::Modified),
        (DiffLineKind::Padding, DiffLineKind::Added) => Some(SbsChangeKind::Inserted),
        (DiffLineKind::Removed, DiffLineKind::Padding) => Some(SbsChangeKind::Deleted),
        _ => None,
    }
}

/// Group consecutive changed rows in a Side-by-Side hunk into JetBrains `DiffDrawUtil` Bezier bands.
pub(super) fn compute_sbs_divider_bands(
    rows: &[SideBySideRow],
    p: &IntUiPalette,
) -> Vec<SbsDividerBand> {
    let t = p.tokens;
    let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
    let mut bands = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let Some(kind) = classify_sbs_row(&rows[i]) else {
            i += 1;
            continue;
        };
        let start = i;
        while i < rows.len() && classify_sbs_row(&rows[i]) == Some(kind) {
            i += 1;
        }
        let y0 = (start as f32) * line_h;
        let y1 = (i as f32) * line_h;
        let (left_y0, left_y1, right_y0, right_y1, color) = match kind {
            SbsChangeKind::Modified => (y0, y1, y0, y1, t.diff_mod_gutter),
            SbsChangeKind::Inserted => (y0, y0 + 2.0, y0, y1, t.diff_add_gutter),
            SbsChangeKind::Deleted => (y0, y1, y0, y0 + 2.0, t.diff_del_gutter),
        };
        bands.push(SbsDividerBand {
            left_y0,
            left_y1,
            right_y0,
            right_y1,
            color,
        });
    }
    bands
}

fn render_sbs_bezier_divider(bands: Vec<SbsDividerBand>) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let x0 = bounds.origin.x;
            let x1 = bounds.origin.x + bounds.size.width;
            let mid_x = bounds.origin.x + bounds.size.width * 0.5;

            for band in &bands {
                let y_l0 = bounds.origin.y + px(band.left_y0);
                let y_l1 = bounds.origin.y + px(band.left_y1);
                let y_r0 = bounds.origin.y + px(band.right_y0);
                let y_r1 = bounds.origin.y + px(band.right_y1);

                let mut fill_path = PathBuilder::fill();
                fill_path.move_to(point(x0, y_l0));
                fill_path.cubic_bezier_to(point(x1, y_r0), point(mid_x, y_l0), point(mid_x, y_r0));
                fill_path.line_to(point(x1, y_r1));
                fill_path.cubic_bezier_to(point(x0, y_l1), point(mid_x, y_r1), point(mid_x, y_l1));
                fill_path.close();
                if let Ok(path) = fill_path.build() {
                    let mut col: Hsla = rgb(band.color).into();
                    col.a = 0.26;
                    window.paint_path(path, col);
                }

                for (sy, ey) in [(y_l0, y_r0), (y_l1, y_r1)] {
                    let mut stroke = PathBuilder::stroke(px(1.1));
                    stroke.move_to(point(x0, sy));
                    stroke.cubic_bezier_to(point(x1, ey), point(mid_x, sy), point(mid_x, ey));
                    if let Ok(path) = stroke.build() {
                        let mut col: Hsla = rgb(band.color).into();
                        col.a = 0.72;
                        window.paint_path(path, col);
                    }
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

impl GraftWindow {
    /// Official JetBrains Side-by-Side Diff:
    /// Left Editor | Canvas Bezier Divider (`»` / `×` inline hunk controls) | Right Editor
    /// using authentic JetBrains colors (Modified = Blue, Inserted = Green, Deleted = Slate Gray).
    pub(super) fn render_side_by_side_hunks(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = p.tokens;
        let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
        let mod_word_bg: Hsla = rgb(t.diff_mod_word_bg).into();
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = if self.diff_show_syntax {
            self.diff_syntax_cache.as_ref()
        } else {
            None
        };
        let working_info = match &self.diff_source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };
        let mut sections: Vec<AnyElement> = Vec::new();
        let mut total_rows_emitted = 0usize;
        let mut prev_old_end = 1usize;

        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if total_rows_emitted >= MAX_DIFF_LINES {
                break;
            }
            let skipped = hunk.old_start.saturating_sub(prev_old_end);
            if hunk_idx > 0 || skipped > 0 {
                sections.push(self.render_folded_separator(hunk_idx, 's', skipped, hunk, p, cx));
            }
            prev_old_end = hunk.old_start + hunk.old_count;

            let mut rows = build_side_by_side_rows(hunk);
            let remaining_budget = MAX_DIFF_LINES.saturating_sub(total_rows_emitted);
            rows.truncate(remaining_budget);
            total_rows_emitted += rows.len();

            let bands = compute_sbs_divider_bands(&rows, p);
            let hunk_height = (rows.len() as f32) * line_h;
            let first_change_y = bands.first().map(|b| b.left_y0).unwrap_or(0.0);

            let mut left_rows = Vec::with_capacity(rows.len());
            let mut right_rows = Vec::with_capacity(rows.len());

            for row in &rows {
                let hl_mode = self.diff_highlight_mode;
                let align_filler_bg = if self.diff_align_changes {
                    t.diff_hunk_bg
                } else {
                    t.editor_bg
                };
                let change_kind = classify_sbs_row(row);
                let (l_words, r_words) = if hl_mode == DiffHighlightMode::Words
                    && change_kind == Some(SbsChangeKind::Modified)
                {
                    compute_inline_diff_spans(&row.left_text, &row.right_text)
                } else {
                    (Vec::new(), Vec::new())
                };
                let (raw_l_bg, l_bar, l_word_bg) = match change_kind {
                    Some(SbsChangeKind::Modified) => {
                        (t.diff_mod_bg, Some(t.diff_mod_gutter), mod_word_bg)
                    }
                    Some(SbsChangeKind::Deleted) => {
                        (t.diff_del_bg, Some(t.diff_del_gutter), del_word_bg)
                    }
                    Some(SbsChangeKind::Inserted) => (align_filler_bg, None, del_word_bg),
                    None => (t.editor_bg, None, del_word_bg),
                };
                let (raw_r_bg, r_bar, r_word_bg) = match change_kind {
                    Some(SbsChangeKind::Modified) => {
                        (t.diff_mod_bg, Some(t.diff_mod_gutter), mod_word_bg)
                    }
                    Some(SbsChangeKind::Inserted) => {
                        (t.diff_add_bg, Some(t.diff_add_gutter), add_word_bg)
                    }
                    Some(SbsChangeKind::Deleted) => (align_filler_bg, None, add_word_bg),
                    None => (t.editor_bg, None, add_word_bg),
                };
                let l_bg = if hl_mode == DiffHighlightMode::None {
                    t.editor_bg
                } else {
                    raw_l_bg
                };
                let r_bg = if hl_mode == DiffHighlightMode::None {
                    t.editor_bg
                } else {
                    raw_r_bg
                };
                let show_ws = self.diff_show_whitespaces;
                let soft_wrap = self.diff_soft_wrap;

                let l_num = if self.diff_show_line_numbers {
                    row.left_line_no
                        .map(|n| format!("{n:>3}"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let r_num = if self.diff_show_line_numbers {
                    row.right_line_no
                        .map(|n| format!("{n:>3}"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let l_syn = resolve_line_syntax(cache, false, row.left_line_no, Theme::global(cx));
                let r_syn = resolve_line_syntax(cache, true, row.right_line_no, Theme::global(cx));

                let l_blame_text = if self.diff_show_blame {
                    format_blame_gutter(&self.diff_blame_lines, row.left_line_no)
                } else {
                    String::new()
                };
                let r_blame_text = if self.diff_show_blame {
                    format_blame_gutter(&self.diff_blame_lines, row.right_line_no)
                } else {
                    String::new()
                };
                let blame_bg = |line_no: Option<usize>, is_changed: bool| -> u32 {
                    if is_changed {
                        t.blame_gutter_changed
                    } else {
                        t.blame_gutter_bands[line_no.unwrap_or(0) % t.blame_gutter_bands.len()]
                    }
                };
                let show_blame = self.diff_show_blame;
                let show_line_nums = self.diff_show_line_numbers;
                let l_changed = l_bar.is_some();
                let r_changed = r_bar.is_some();

                left_rows.push(
                    div()
                        .w_full()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(l_bg))
                        .child(
                            div()
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .when(show_line_nums, |el| {
                                    el.child(
                                        div()
                                            .w(p.code_s(34.0))
                                            .pr(p.code_s(6.0))
                                            .flex()
                                            .justify_end()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(l_num),
                                    )
                                })
                                .when(show_blame, |el| {
                                    let bg_hex = blame_bg(row.left_line_no, l_changed);
                                    el.child(
                                        div()
                                            .w(p.code_s(118.0))
                                            .h_full()
                                            .px(p.code_s(6.0))
                                            .bg(rgb(bg_hex))
                                            .border_l_1()
                                            .border_color(rgb(t.diff_gutter_border))
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(l_blame_text),
                                    )
                                })
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h_full()
                                        .when_some(l_bar, |el, col| el.bg(rgb(col))),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(p.code_s(8.0))
                                .pr(p.code_s(12.0))
                                .when(!soft_wrap, |d| d.whitespace_nowrap())
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line_with_ws(
                                    &row.left_text,
                                    &l_syn,
                                    &l_words,
                                    l_word_bg,
                                    show_ws,
                                )),
                        ),
                );

                right_rows.push(
                    div()
                        .w_full()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(r_bg))
                        .child(
                            div()
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .when(show_blame, |el| {
                                    let bg_hex = blame_bg(row.right_line_no, r_changed);
                                    el.child(
                                        div()
                                            .w(p.code_s(118.0))
                                            .h_full()
                                            .px(p.code_s(6.0))
                                            .bg(rgb(bg_hex))
                                            .border_r_1()
                                            .border_color(rgb(t.diff_gutter_border))
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(r_blame_text),
                                    )
                                })
                                .when(show_line_nums, |el| {
                                    el.child(
                                        div()
                                            .w(p.code_s(34.0))
                                            .pr(p.code_s(6.0))
                                            .flex()
                                            .justify_end()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(r_num),
                                    )
                                })
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h_full()
                                        .when_some(r_bar, |el, col| el.bg(rgb(col))),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(p.code_s(8.0))
                                .pr(p.code_s(12.0))
                                .when(!soft_wrap, |d| d.whitespace_nowrap())
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line_with_ws(
                                    &row.right_text,
                                    &r_syn,
                                    &r_words,
                                    r_word_bg,
                                    show_ws,
                                )),
                        ),
                );
            }

            // Inline JetBrains divider action triggers (`»` Stage/Unstage & `×` Revert) for WorkingFile diffs
            let divider_actions = working_info.as_ref().map(|(file_path, scope)| {
                let is_staged = *scope == DiffStagedScope::Staged;
                let fp_stage = file_path.clone();
                let fp_revert = file_path.clone();
                let hk_stage = hunk.clone();
                let hk_revert = hunk.clone();
                div()
                    .absolute()
                    .top(px(first_change_y + 1.0))
                    .left(px(1.0))
                    .right(px(1.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(1.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("sbs-stage-hunk-{hunk_idx}")))
                            .w(px(14.0))
                            .h(px(16.0))
                            .rounded(px(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(p.code_font(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(t.text_bright))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if is_staged {
                                    this.action_unstage_hunk(
                                        fp_stage.clone(),
                                        hk_stage.clone(),
                                        cx,
                                    );
                                } else {
                                    this.action_stage_hunk(fp_stage.clone(), hk_stage.clone(), cx);
                                }
                            }))
                            .child(if is_staged { "«" } else { "»" }),
                    )
                    .when(!is_staged, |row| {
                        row.child(
                            div()
                                .id(SharedString::from(format!("sbs-revert-hunk-{hunk_idx}")))
                                .w(px(14.0))
                                .h(px(16.0))
                                .rounded(px(3.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(p.code_font(11.0))
                                .text_color(rgb(t.text_muted))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.danger)).text_color(rgb(t.danger_fg)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_revert_hunk(
                                        fp_revert.clone(),
                                        hk_revert.clone(),
                                        cx,
                                    );
                                }))
                                .child("×"),
                        )
                    })
            });

            let left_ratio = clamp_diff_split_ratio(self.diff_split_ratio);
            let right_ratio = 1.0 - left_ratio;
            let dragging_split = self.diff_split_drag.is_some();
            sections.push(
                div()
                    .w_full()
                    .h(px(hunk_height))
                    .flex()
                    .font_family(p.mono_font.clone())
                    .text_size(p.code_font(12.0))
                    .child(
                        with_split_flex(div(), left_ratio)
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id(SharedString::from(format!("sbs-left-scroll-{hunk_idx}")))
                                    .size_full()
                                    .overflow_hidden()
                                    .child(div().w_full().flex().flex_col().children(left_rows)),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("sbs-diff-splitter-{hunk_idx}")))
                            .relative()
                            .w(px(DIFF_DIVIDER_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_x_1()
                            .border_color(rgb(if dragging_split {
                                t.accent
                            } else {
                                t.diff_gutter_border
                            }))
                            .cursor_col_resize()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    if ev.click_count >= 2 {
                                        this.reset_diff_split_ratio(cx);
                                    } else {
                                        this.begin_diff_split_drag(
                                            f32::from(ev.position.x),
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                            )
                            .child(render_sbs_bezier_divider(bands))
                            .when_some(divider_actions, |el, acts| el.child(acts)),
                    )
                    .child(
                        with_split_flex(div(), right_ratio)
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id(SharedString::from(format!("sbs-right-scroll-{hunk_idx}")))
                                    .size_full()
                                    .overflow_hidden()
                                    .child(div().w_full().flex().flex_col().children(right_rows)),
                            ),
                    )
                    .into_any_element(),
            );
        }

        div().w_full().flex().flex_col().children(sections)
    }
}
