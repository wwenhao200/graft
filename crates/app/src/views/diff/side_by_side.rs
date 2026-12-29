// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Side-by-Side Diff hunk renderer, JetBrains `DiffDrawUtil` Bezier divider bands,
//! and inline hunk stage/revert divider triggers.

use super::syntax::{
    byte_index_from_x, cached_diff_code_line, format_blame_datetime, format_blame_gutter,
    resolve_line_syntax, word_byte_range_at,
};
use super::{
    DIFF_DIVIDER_WIDTH_PX, DIFF_LINE_HEIGHT_PX, MAX_DIFF_LINES, clamp_diff_split_ratio,
    with_split_flex,
};
use crate::workbench::{
    ActiveBlamePopover, ContextMenuTarget, DiffHighlightMode, DiffSource, DiffStagedScope,
    DiffTextSelection, GraftWindow,
};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::{
    DiffHunk, DiffLineKind, SideBySideRow, build_side_by_side_rows, compute_inline_diff_spans,
};
use graft_ui_shell::components::{IntCodeEditor, IntUiPalette, ScrollableElement};
use std::collections::HashMap;

/// Estimate horizontal content width (in px) for the left and right Side-by-Side panes.
pub(super) fn compute_sbs_content_widths(hunks: &[DiffHunk], p: &IntUiPalette) -> (f32, f32) {
    let mut max_left_chars = 0usize;
    let mut max_right_chars = 0usize;
    let mut total_rows = 0usize;
    for hunk in hunks {
        if total_rows >= MAX_DIFF_LINES {
            break;
        }
        let rows = build_side_by_side_rows(hunk);
        let take = rows.len().min(MAX_DIFF_LINES.saturating_sub(total_rows));
        for row in &rows[..take] {
            max_left_chars = max_left_chars.max(row.left_text.chars().count());
            max_right_chars = max_right_chars.max(row.right_text.chars().count());
        }
        total_rows += take;
    }
    let char_w = p.code_s_f32(7.5);
    let pad = p.code_s_f32(28.0);
    (
        (max_left_chars as f32) * char_w + pad,
        (max_right_chars as f32) * char_w + pad,
    )
}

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
        let cache = if self.diff_opts.show_syntax {
            self.diff_data.syntax_cache.as_deref()
        } else {
            None
        };
        let render_cache = self.diff_data.render_cache.as_deref();
        let working_info = match &self.diff_data.source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };
        let active_rel_path: String = match &self.diff_data.source {
            DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                path.clone()
            }
            DiffSource::None => String::new(),
        };
        let (left_content_w, right_content_w) = if let Some(rc) = render_cache {
            let char_w = p.code_s_f32(7.5);
            let pad = p.code_s_f32(28.0);
            (
                (rc.max_left_chars as f32) * char_w + pad,
                (rc.max_right_chars as f32) * char_w + pad,
            )
        } else {
            compute_sbs_content_widths(hunks, p)
        };
        let approx_pane_w = p.code_s_f32(360.0);
        let max_left_scroll = if self.diff_opts.soft_wrap {
            0.0
        } else {
            (left_content_w - approx_pane_w).max(0.0)
        };
        let max_right_scroll = if self.diff_opts.soft_wrap {
            0.0
        } else {
            (right_content_w - approx_pane_w).max(0.0)
        };
        let left_scroll_x = self.diff_viewport.left_scroll_x.clamp(0.0, max_left_scroll);
        let right_scroll_x = self
            .diff_viewport
            .right_scroll_x
            .clamp(0.0, max_right_scroll);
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

            let precomputed = render_cache.and_then(|c| c.hunks.get(hunk_idx));
            let fallback_rows;
            let rows: &[SideBySideRow] = if let Some(pre) = precomputed {
                &pre.sbs_rows
            } else {
                let mut r = build_side_by_side_rows(hunk);
                let remaining_budget = MAX_DIFF_LINES.saturating_sub(total_rows_emitted);
                r.truncate(remaining_budget);
                fallback_rows = r;
                &fallback_rows
            };
            let hunk_row_base = total_rows_emitted;
            total_rows_emitted += rows.len();

            let bands = compute_sbs_divider_bands(rows, p);
            let hunk_height = (rows.len() as f32) * line_h;
            let first_change_y = bands.first().map(|b| b.left_y0).unwrap_or(0.0);

            let mut left_code_rows = Vec::with_capacity(rows.len());
            let mut left_gutter_rows = Vec::with_capacity(rows.len());
            let mut right_gutter_rows = Vec::with_capacity(rows.len());
            let mut right_code_rows = Vec::with_capacity(rows.len());

            // Map hunk old/new line numbers back to `hunk.lines` indices for per-line staging.
            let mut old_ln_to_idx: HashMap<usize, usize> = HashMap::new();
            let mut new_ln_to_idx: HashMap<usize, usize> = HashMap::new();
            if working_info.is_some() {
                let mut o_ln = hunk.old_start;
                let mut n_ln = hunk.new_start;
                for (l_idx, (kind, _)) in hunk.lines.iter().enumerate() {
                    match kind {
                        DiffLineKind::Removed => {
                            old_ln_to_idx.insert(o_ln, l_idx);
                            o_ln += 1;
                        }
                        DiffLineKind::Added => {
                            new_ln_to_idx.insert(n_ln, l_idx);
                            n_ln += 1;
                        }
                        DiffLineKind::Context => {
                            o_ln += 1;
                            n_ln += 1;
                        }
                        DiffLineKind::Padding => {}
                    }
                }
            }

            for (row_idx, row) in rows.iter().enumerate() {
                let hl_mode = self.diff_opts.highlight_mode;
                let align_filler_bg = if self.diff_opts.align_changes {
                    t.diff_hunk_bg
                } else {
                    t.editor_bg
                };
                let change_kind = classify_sbs_row(row);
                let (l_words, r_words) = if hl_mode == DiffHighlightMode::Words
                    && change_kind == Some(SbsChangeKind::Modified)
                {
                    if let Some(cached_pair) =
                        precomputed.and_then(|pre| pre.sbs_word_spans.get(row_idx))
                    {
                        cached_pair.clone()
                    } else {
                        compute_inline_diff_spans(&row.left_text, &row.right_text)
                    }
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
                let show_ws = self.diff_opts.show_whitespaces;
                let soft_wrap = self.diff_opts.soft_wrap;

                let l_num = if self.diff_opts.show_line_numbers {
                    row.left_line_no
                        .map(|n| format!("{n:>3}"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let r_num = if self.diff_opts.show_line_numbers {
                    row.right_line_no
                        .map(|n| format!("{n:>3}"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let l_syn = resolve_line_syntax(cache, false, row.left_line_no, Theme::global(cx));
                let r_syn = resolve_line_syntax(cache, true, row.right_line_no, Theme::global(cx));

                let r_blame_text = if self.diff_opts.show_blame {
                    format_blame_gutter(&self.diff_data.blame_lines, row.right_line_no)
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
                let show_blame = self.diff_opts.show_blame;
                let show_line_nums = self.diff_opts.show_line_numbers;
                let r_changed = r_bar.is_some();
                let global_row = hunk_row_base + row_idx;
                let char_w = p.code_s_f32(12.0) * 0.60;
                let left_pad_px = p.code_s_f32(10.0);
                let right_pad_px = p.code_s_f32(8.0);
                let sel_bg: Hsla = rgb(t.selected_active).into();
                let left_sel_range = self
                    .diff_viewport
                    .selection
                    .and_then(|sel| sel.row_byte_range(false, global_row, row.left_text.len()));
                let right_sel_range = self
                    .diff_viewport
                    .selection
                    .and_then(|sel| sel.row_byte_range(true, global_row, row.right_text.len()));
                let left_text_down = row.left_text.clone();
                let left_text_move = row.left_text.clone();
                let right_text_down = row.right_text.clone();
                let right_text_move = row.right_text.clone();
                let left_origin_down = self.diff_viewport.left_code_origin_x.clone();
                let left_origin_move = self.diff_viewport.left_code_origin_x.clone();
                let right_origin_down = self.diff_viewport.right_code_origin_x.clone();
                let right_origin_move = self.diff_viewport.right_code_origin_x.clone();

                left_code_rows.push(
                    div()
                        .id(SharedString::from(format!(
                            "sbs-lcode-{hunk_idx}-{row_idx}"
                        )))
                        .min_w_full()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(l_bg))
                        .pl(p.code_s(10.0))
                        .pr(p.code_s(12.0))
                        .cursor_text()
                        .when(!soft_wrap, |d| d.whitespace_nowrap())
                        .text_color(rgb(t.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.diff_viewport.selected_header_text = None;
                                let rel_x =
                                    f32::from(ev.position.x) - left_origin_down.get() - left_pad_px;
                                let col = byte_index_from_x(&left_text_down, rel_x, char_w);
                                if ev.click_count >= 3 {
                                    this.diff_viewport.selection = Some(DiffTextSelection {
                                        is_right: false,
                                        anchor_row: global_row,
                                        anchor_col: 0,
                                        head_row: global_row,
                                        head_col: left_text_down.len(),
                                    });
                                    this.diff_viewport.selecting_lines = false;
                                } else if ev.click_count == 2 {
                                    let wr = word_byte_range_at(&left_text_down, col);
                                    this.diff_viewport.selection = Some(DiffTextSelection {
                                        is_right: false,
                                        anchor_row: global_row,
                                        anchor_col: wr.start,
                                        head_row: global_row,
                                        head_col: wr.end,
                                    });
                                    this.diff_viewport.selecting_lines = false;
                                } else if ev.modifiers.shift {
                                    let (anchor_row, anchor_col) =
                                        match this.diff_viewport.selection {
                                            Some(s) if !s.is_right => (s.anchor_row, s.anchor_col),
                                            _ => (global_row, col),
                                        };
                                    this.diff_viewport.selection = Some(DiffTextSelection {
                                        is_right: false,
                                        anchor_row,
                                        anchor_col,
                                        head_row: global_row,
                                        head_col: col,
                                    });
                                    this.diff_viewport.selecting_lines = false;
                                } else {
                                    this.diff_viewport.selection = Some(DiffTextSelection {
                                        is_right: false,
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
                        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                            if this.diff_viewport.selecting_lines
                                && ev.pressed_button == Some(MouseButton::Left)
                                && let Some(mut sel) = this.diff_viewport.selection
                                && !sel.is_right
                            {
                                let rel_x =
                                    f32::from(ev.position.x) - left_origin_move.get() - left_pad_px;
                                let col = byte_index_from_x(&left_text_move, rel_x, char_w);
                                if sel.head_row != global_row || sel.head_col != col {
                                    sel.head_row = global_row;
                                    sel.head_col = col;
                                    this.diff_viewport.selection = Some(sel);
                                    this.notify_diff_viewer(cx);
                                }
                            }
                        }))
                        .child(cached_diff_code_line(
                            &row.left_text,
                            &l_syn,
                            &l_words,
                            l_word_bg,
                            show_ws,
                            left_sel_range.map(|r| (r, sel_bg)),
                            soft_wrap,
                            p,
                            t.text_primary,
                            px(line_h),
                        )),
                );

                left_gutter_rows.push(
                    div()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(t.diff_gutter_bg))
                        .border_l_1()
                        .border_color(rgb(t.diff_gutter_border))
                        .child(
                            div()
                                .w(px(3.0))
                                .h_full()
                                .when_some(l_bar, |el, col| el.bg(rgb(col))),
                        )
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
                        }),
                );

                right_gutter_rows.push(
                    div()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(t.diff_gutter_bg))
                        .border_r_1()
                        .border_color(rgb(t.diff_gutter_border))
                        .when(show_blame, |el| {
                            let bg_hex = blame_bg(row.right_line_no, r_changed);
                            let blame_entry = row
                                .right_line_no
                                .and_then(|ln| self.diff_data.blame_lines.get(&ln))
                                .cloned();
                            let tip_path = active_rel_path.clone();
                            el.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "sbs-blame-{hunk_idx}-{row_idx}"
                                    )))
                                    .w(p.code_s(156.0))
                                    .h_full()
                                    .px(p.code_s(8.0))
                                    .bg(rgb(bg_hex))
                                    .border_r_1()
                                    .border_color(rgb(t.diff_gutter_border))
                                    .flex()
                                    .items_center()
                                    .when_some(blame_entry, |cell, entry| {
                                        let entry_hover = entry.clone();
                                        let path_hover = tip_path.clone();
                                        let entry_click = entry;
                                        let path_click = tip_path;
                                        cell.cursor_pointer()
                                            .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                                                if !hovered {
                                                    this.cancel_blame_hover();
                                                }
                                            }))
                                            .on_mouse_move(cx.listener(
                                                move |this, ev: &MouseMoveEvent, _, cx| {
                                                    if ev.pressed_button.is_some()
                                                        || this.is_any_drag_active()
                                                    {
                                                        this.dismiss_blame_popover(cx);
                                                        return;
                                                    }
                                                    this.schedule_blame_hover(
                                                        ActiveBlamePopover {
                                                            left_px: f32::from(ev.position.x) + 8.0,
                                                            top_px: f32::from(ev.position.y) + 8.0,
                                                            oid: entry_hover.oid.clone(),
                                                            author: entry_hover.author.clone(),
                                                            author_email: entry_hover
                                                                .author_email
                                                                .clone(),
                                                            date_str: format_blame_datetime(
                                                                entry_hover.timestamp,
                                                            ),
                                                            path: path_hover.clone(),
                                                            summary: entry_hover.summary.clone(),
                                                        },
                                                        cx,
                                                    );
                                                },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.cancel_blame_hover();
                                                        this.blame_hover.popover =
                                                            Some(ActiveBlamePopover {
                                                                left_px: f32::from(ev.position.x)
                                                                    + 8.0,
                                                                top_px: f32::from(ev.position.y)
                                                                    + 8.0,
                                                                oid: entry_click.oid.clone(),
                                                                author: entry_click.author.clone(),
                                                                author_email: entry_click
                                                                    .author_email
                                                                    .clone(),
                                                                date_str: format_blame_datetime(
                                                                    entry_click.timestamp,
                                                                ),
                                                                path: path_click.clone(),
                                                                summary: entry_click
                                                                    .summary
                                                                    .clone(),
                                                            });
                                                        cx.notify();
                                                    },
                                                ),
                                            )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(r_blame_text),
                                    ),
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
                        .when_some(working_info.as_ref(), |el, (file_path, scope)| {
                            let is_staged = *scope == DiffStagedScope::Staged;
                            let mut row_line_indices = Vec::new();
                            if row.left_kind == DiffLineKind::Removed
                                && let Some(ln) = row.left_line_no
                                && let Some(&idx) = old_ln_to_idx.get(&ln)
                            {
                                row_line_indices.push(idx);
                            }
                            if row.right_kind == DiffLineKind::Added
                                && let Some(ln) = row.right_line_no
                                && let Some(&idx) = new_ln_to_idx.get(&ln)
                            {
                                row_line_indices.push(idx);
                            }
                            if row_line_indices.is_empty() {
                                return el.child(div().w(p.code_s(28.0)).h_full().flex_shrink_0());
                            }
                            let fp_stage = file_path.clone();
                            let fp_revert = file_path.clone();
                            let hk_stage = hunk.clone();
                            let hk_revert = hunk.clone();
                            let idx_stage = row_line_indices.clone();
                            let idx_revert = row_line_indices;
                            el.child(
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
                                                "sbs-stage-line-{hunk_idx}-{row_idx}"
                                            )))
                                            .w(px(13.0))
                                            .h(px(15.0))
                                            .rounded(px(2.0))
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
                                                        idx_stage.clone(),
                                                        cx,
                                                    );
                                                } else {
                                                    this.action_stage_lines(
                                                        fp_stage.clone(),
                                                        hk_stage.clone(),
                                                        idx_stage.clone(),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(if is_staged { "−" } else { "+" }),
                                    )
                                    .when(!is_staged, |row_el| {
                                        row_el.child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "sbs-revert-line-{hunk_idx}-{row_idx}"
                                                )))
                                                .w(px(13.0))
                                                .h(px(15.0))
                                                .rounded(px(2.0))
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
                                                        idx_revert.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("×"),
                                        )
                                    }),
                            )
                        })
                        .child(
                            div()
                                .w(px(3.0))
                                .h_full()
                                .when_some(r_bar, |el, col| el.bg(rgb(col))),
                        ),
                );

                right_code_rows.push(
                    div()
                        .id(SharedString::from(format!(
                            "sbs-rcode-{hunk_idx}-{row_idx}"
                        )))
                        .min_w_full()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(r_bg))
                        .pl(p.code_s(8.0))
                        .pr(p.code_s(16.0))
                        .cursor_text()
                        .when(!soft_wrap, |d| d.whitespace_nowrap())
                        .text_color(rgb(t.text_primary))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.diff_viewport.selected_header_text = None;
                                let rel_x = f32::from(ev.position.x)
                                    - right_origin_down.get()
                                    - right_pad_px;
                                let col = byte_index_from_x(&right_text_down, rel_x, char_w);
                                if ev.click_count >= 3 {
                                    this.diff_viewport.selection = Some(DiffTextSelection {
                                        is_right: true,
                                        anchor_row: global_row,
                                        anchor_col: 0,
                                        head_row: global_row,
                                        head_col: right_text_down.len(),
                                    });
                                    this.diff_viewport.selecting_lines = false;
                                } else if ev.click_count == 2 {
                                    let wr = word_byte_range_at(&right_text_down, col);
                                    this.diff_viewport.selection = Some(DiffTextSelection {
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
                                            Some(s) if s.is_right => (s.anchor_row, s.anchor_col),
                                            _ => (global_row, col),
                                        };
                                    this.diff_viewport.selection = Some(DiffTextSelection {
                                        is_right: true,
                                        anchor_row,
                                        anchor_col,
                                        head_row: global_row,
                                        head_col: col,
                                    });
                                    this.diff_viewport.selecting_lines = false;
                                } else {
                                    this.diff_viewport.selection = Some(DiffTextSelection {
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
                        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                            if this.diff_viewport.selecting_lines
                                && ev.pressed_button == Some(MouseButton::Left)
                                && let Some(mut sel) = this.diff_viewport.selection
                                && sel.is_right
                            {
                                let rel_x = f32::from(ev.position.x)
                                    - right_origin_move.get()
                                    - right_pad_px;
                                let col = byte_index_from_x(&right_text_move, rel_x, char_w);
                                if sel.head_row != global_row || sel.head_col != col {
                                    sel.head_row = global_row;
                                    sel.head_col = col;
                                    this.diff_viewport.selection = Some(sel);
                                    this.notify_diff_viewer(cx);
                                }
                            }
                        }))
                        .child(cached_diff_code_line(
                            &row.right_text,
                            &r_syn,
                            &r_words,
                            r_word_bg,
                            show_ws,
                            right_sel_range.map(|r| (r, sel_bg)),
                            soft_wrap,
                            p,
                            t.text_primary,
                            px(line_h),
                        )),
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

            let left_ratio = clamp_diff_split_ratio(self.diff_viewport.split_ratio);
            let right_ratio = 1.0 - left_ratio;
            let dragging_split = self.diff_viewport.split_drag.is_some();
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
                            .flex()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id(SharedString::from(format!("sbs-left-scroll-{hunk_idx}")))
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_hidden()
                                    .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                                        this.dismiss_blame_popover(cx);
                                        let (dx, dy) = match ev.delta {
                                            ScrollDelta::Pixels(pt) => {
                                                (f32::from(pt.x), f32::from(pt.y))
                                            }
                                            ScrollDelta::Lines(pt) => (pt.x * 24.0, pt.y * 24.0),
                                        };
                                        if let Some(horiz) = resolve_sbs_horizontal_scroll_delta(
                                            dx,
                                            dy,
                                            ev.modifiers.shift,
                                        ) && (max_left_scroll > 0.0 || max_right_scroll > 0.0)
                                        {
                                            cx.stop_propagation();
                                            this.scroll_diff_horizontal(
                                                horiz,
                                                max_left_scroll,
                                                max_right_scroll,
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .min_w_full()
                                            .ml(px(-left_scroll_x))
                                            .flex()
                                            .flex_col()
                                            .when(hunk_idx == 0, |el| {
                                                let origin_cell =
                                                    self.diff_viewport.left_code_origin_x.clone();
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top_0()
                                                        .left_0()
                                                        .w(px(1.0))
                                                        .h(px(1.0))
                                                        .child(canvas(
                                                            move |bounds, _, _| {
                                                                origin_cell.set(f32::from(
                                                                    bounds.origin.x,
                                                                ));
                                                            },
                                                            |_, _, _, _| {},
                                                        )),
                                                )
                                            })
                                            .children(left_code_rows),
                                    ),
                            )
                            .child(
                                div()
                                    .h_full()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_context_menu(
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                ContextMenuTarget::DiffGutter,
                                                cx,
                                            );
                                        }),
                                    )
                                    .children(left_gutter_rows),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("sbs-diff-splitter-{hunk_idx}")))
                            .relative()
                            .w(px(DIFF_DIVIDER_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(if dragging_split {
                                t.accent
                            } else {
                                t.diff_gutter_border
                            }))
                            .cursor_col_resize()
                            .hover(move |s| s.bg(rgb(t.accent)))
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
                            .flex()
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_context_menu(
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                ContextMenuTarget::DiffGutter,
                                                cx,
                                            );
                                        }),
                                    )
                                    .children(right_gutter_rows),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("sbs-right-scroll-{hunk_idx}")))
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_hidden()
                                    .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                                        this.dismiss_blame_popover(cx);
                                        let (dx, dy) = match ev.delta {
                                            ScrollDelta::Pixels(pt) => {
                                                (f32::from(pt.x), f32::from(pt.y))
                                            }
                                            ScrollDelta::Lines(pt) => (pt.x * 24.0, pt.y * 24.0),
                                        };
                                        if let Some(horiz) = resolve_sbs_horizontal_scroll_delta(
                                            dx,
                                            dy,
                                            ev.modifiers.shift,
                                        ) && (max_left_scroll > 0.0 || max_right_scroll > 0.0)
                                        {
                                            cx.stop_propagation();
                                            this.scroll_diff_horizontal(
                                                horiz,
                                                max_left_scroll,
                                                max_right_scroll,
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .min_w_full()
                                            .ml(px(-right_scroll_x))
                                            .flex()
                                            .flex_col()
                                            .when(hunk_idx == 0, |el| {
                                                let origin_cell =
                                                    self.diff_viewport.right_code_origin_x.clone();
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top_0()
                                                        .left_0()
                                                        .w(px(1.0))
                                                        .h(px(1.0))
                                                        .child(canvas(
                                                            move |bounds, _, _| {
                                                                origin_cell.set(f32::from(
                                                                    bounds.origin.x,
                                                                ));
                                                            },
                                                            |_, _, _, _| {},
                                                        )),
                                                )
                                            })
                                            .children(right_code_rows),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        div().w_full().flex().flex_col().children(sections)
    }

    /// Editable Side-by-Side Diff mode: read-only left/old revision pane paired with a live
    /// syntax-highlighted `IntCodeEditor` on the right working-tree pane (`Ctrl+S` saves & refreshes).
    pub(super) fn render_side_by_side_editable_right(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = p.tokens;
        let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
        let cache = if self.diff_opts.show_syntax {
            self.diff_data.syntax_cache.as_deref()
        } else {
            None
        };
        let show_ws = self.diff_opts.show_whitespaces;
        let left_ratio = clamp_diff_split_ratio(self.diff_viewport.split_ratio);
        let right_ratio = 1.0 - left_ratio;

        let mut left_rows: Vec<AnyElement> = Vec::new();
        let mut emitted = 0usize;
        for hunk in hunks {
            if emitted >= MAX_DIFF_LINES {
                break;
            }
            let mut old_ln = hunk.old_start;
            for (kind, text) in &hunk.lines {
                if emitted >= MAX_DIFF_LINES {
                    break;
                }
                if matches!(kind, DiffLineKind::Added | DiffLineKind::Padding) {
                    continue;
                }
                let is_removed = *kind == DiffLineKind::Removed;
                let bg = if is_removed {
                    t.diff_del_bg
                } else {
                    t.editor_bg
                };
                let bar = if is_removed {
                    Some(t.diff_del_gutter)
                } else {
                    None
                };
                let syn = resolve_line_syntax(cache, false, Some(old_ln), Theme::global(cx));
                let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
                let ln_label = format!("{old_ln:>3}");
                old_ln += 1;
                emitted += 1;
                left_rows.push(
                    div()
                        .w_full()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(12.0))
                        .bg(rgb(bg))
                        .child(
                            div()
                                .w(p.code_s(38.0))
                                .h_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .bg(rgb(t.diff_gutter_bg))
                                .border_r_1()
                                .border_color(rgb(t.diff_gutter_border))
                                .child(
                                    div()
                                        .w(p.code_s(34.0))
                                        .pr(p.code_s(6.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(p.code_font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(ln_label),
                                )
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h_full()
                                        .when_some(bar, |el, col| el.bg(rgb(col))),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .pl(p.code_s(8.0))
                                .pr(p.code_s(12.0))
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .text_color(rgb(t.text_primary))
                                .child(cached_diff_code_line(
                                    text,
                                    &syn,
                                    &[],
                                    del_word_bg,
                                    show_ws,
                                    None,
                                    false,
                                    p,
                                    t.text_primary,
                                    px(line_h),
                                )),
                        )
                        .into_any_element(),
                );
            }
        }

        div()
            .size_full()
            .flex()
            .overflow_hidden()
            .child(
                with_split_flex(div(), left_ratio)
                    .min_w_0()
                    .h_full()
                    .bg(rgb(t.editor_bg))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("sbs-edit-left-scroll")
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_scrollbar()
                            .children(left_rows),
                    ),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(t.island_border)),
            )
            .child(
                with_split_flex(div(), right_ratio)
                    .min_w_0()
                    .h_full()
                    .bg(rgb(t.editor_bg))
                    .text_size(p.code_font(12.0))
                    .line_height(px(line_h))
                    .when_some(self.diff_right_editor.editor.as_ref(), |this, editor| {
                        this.child(
                            IntCodeEditor::new(editor)
                                .bordered(false)
                                .readonly(false)
                                .h_full(),
                        )
                    }),
            )
    }

    /// Always-visible IntelliJ Islands horizontal scrollbar strip pinned to the bottom
    /// of the Side-by-Side Diff viewport (independent left and right code thumbs).
    pub(super) fn render_sbs_hscroll_bar(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.diff_opts.soft_wrap {
            return None;
        }
        let (left_content_w, right_content_w) = compute_sbs_content_widths(hunks, p);
        let approx_pane_w = p.code_s_f32(360.0);
        let max_left = (left_content_w - approx_pane_w).max(0.0);
        let max_right = (right_content_w - approx_pane_w).max(0.0);
        if max_left <= 1.0 && max_right <= 1.0 {
            return None;
        }

        let t = p.tokens;
        let left_ratio = clamp_diff_split_ratio(self.diff_viewport.split_ratio);
        let right_ratio = 1.0 - left_ratio;
        let left_gutter_w = 3.0
            + if self.diff_opts.show_line_numbers {
                p.code_s_f32(34.0)
            } else {
                0.0
            };
        let right_gutter_w =
            3.0 + if self.diff_opts.show_blame {
                p.code_s_f32(156.0)
            } else {
                0.0
            } + if self.diff_opts.show_line_numbers {
                p.code_s_f32(34.0)
            } else {
                0.0
            };

        let render_track = |is_right: bool,
                            content_w: f32,
                            max_scroll: f32,
                            scroll_x: f32,
                            cx: &mut Context<Self>| {
            let id = if is_right {
                "sbs-hscroll-right"
            } else {
                "sbs-hscroll-left"
            };
            let dragging_this = self
                .diff_viewport
                .hscroll_drag
                .is_some_and(|(r, _, _, _, _)| r == is_right);
            let has_overflow = max_scroll > 1.0;
            let thumb_frac = if has_overflow {
                (approx_pane_w / content_w.max(1.0)).clamp(0.14, 0.85)
            } else {
                0.0
            };
            let scroll_frac = if has_overflow {
                (scroll_x / max_scroll).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut thumb_col: Hsla = rgb(t.text_muted).into();
            thumb_col.a = if dragging_this { 0.82 } else { 0.48 };
            let mut thumb_hover: Hsla = rgb(t.text_secondary).into();
            thumb_hover.a = 0.78;

            div()
                .id(id)
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(rgb(t.editor_bg))
                .when(has_overflow, |track| {
                    let travel_frac = (1.0 - thumb_frac).max(0.01);
                    let left_pct = scroll_frac * travel_frac * 100.0;
                    let width_pct = thumb_frac * 100.0;
                    let track_est_px = approx_pane_w.max(120.0);
                    let thumb_travel_px = (track_est_px * travel_frac).max(24.0);
                    track
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let cur = if is_right {
                                    this.diff_viewport.right_scroll_x
                                } else {
                                    this.diff_viewport.left_scroll_x
                                };
                                this.begin_diff_hscroll_drag(
                                    is_right,
                                    f32::from(ev.position.x),
                                    cur,
                                    max_scroll,
                                    thumb_travel_px,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(2.0))
                                .bottom(px(2.0))
                                .left(relative(left_pct / 100.0))
                                .w(relative(width_pct / 100.0))
                                .rounded_full()
                                .bg(thumb_col)
                                .hover(move |s| s.bg(thumb_hover)),
                        )
                })
        };

        Some(
            div()
                .id("sbs-hscroll-bar")
                .w_full()
                .h(px(12.0))
                .flex_shrink_0()
                .flex()
                .rounded_b(p.s(graft_ui_shell::ISLAND_RADIUS_PX as f32))
                .overflow_hidden()
                .bg(rgb(t.editor_bg))
                .border_t_1()
                .border_color(rgb(t.diff_gutter_border))
                .child(
                    with_split_flex(div(), left_ratio)
                        .min_w_0()
                        .h_full()
                        .flex()
                        .child(render_track(
                            false,
                            left_content_w,
                            max_left,
                            self.diff_viewport.left_scroll_x.clamp(0.0, max_left),
                            cx,
                        ))
                        .child(
                            div()
                                .w(px(left_gutter_w))
                                .h_full()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .border_l_1()
                                .border_color(rgb(t.diff_gutter_border)),
                        ),
                )
                .child(
                    div()
                        .w(px(DIFF_DIVIDER_WIDTH_PX))
                        .h_full()
                        .flex_shrink_0()
                        .bg(rgb(t.diff_gutter_bg)),
                )
                .child(
                    with_split_flex(div(), right_ratio)
                        .min_w_0()
                        .h_full()
                        .flex()
                        .child(
                            div()
                                .w(px(right_gutter_w))
                                .h_full()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg)),
                        )
                        .child(render_track(
                            true,
                            right_content_w,
                            max_right,
                            self.diff_viewport.right_scroll_x.clamp(0.0, max_right),
                            cx,
                        )),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn scroll_diff_horizontal(
        &mut self,
        delta_x: f32,
        max_left: f32,
        max_right: f32,
        cx: &mut Context<Self>,
    ) {
        let max_l = max_left.max(0.0);
        let max_r = max_right.max(0.0);
        let max_any = max_l.max(max_r);
        let cur = self
            .diff_viewport
            .left_scroll_x
            .max(self.diff_viewport.right_scroll_x);
        let next = (cur + delta_x).clamp(0.0, max_any);
        let next_l = next.min(max_l);
        let next_r = next.min(max_r);
        if (next_l - self.diff_viewport.left_scroll_x).abs() > 0.01
            || (next_r - self.diff_viewport.right_scroll_x).abs() > 0.01
        {
            self.diff_viewport.left_scroll_x = next_l;
            self.diff_viewport.right_scroll_x = next_r;
            cx.notify();
        }
    }

    pub(crate) fn begin_diff_hscroll_drag(
        &mut self,
        is_right: bool,
        start_mouse_x: f32,
        start_scroll_x: f32,
        max_scroll_x: f32,
        track_travel_px: f32,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_blame_popover(cx);
        self.diff_viewport.hscroll_drag = Some((
            is_right,
            start_mouse_x,
            start_scroll_x,
            max_scroll_x,
            track_travel_px.max(1.0),
        ));
        cx.notify();
    }

    pub(crate) fn update_diff_hscroll_drag(&mut self, mouse_x: f32, cx: &mut Context<Self>) {
        let Some((_is_right, start_x, start_scroll, max_scroll, travel_px)) =
            self.diff_viewport.hscroll_drag
        else {
            return;
        };
        let delta_px = mouse_x - start_x;
        let scroll_delta = (delta_px / travel_px) * max_scroll;
        let next = (start_scroll + scroll_delta).clamp(0.0, max_scroll.max(0.0));
        if (next - self.diff_viewport.left_scroll_x).abs() > 0.25
            || (next - self.diff_viewport.right_scroll_x).abs() > 0.25
        {
            self.diff_viewport.left_scroll_x = next;
            self.diff_viewport.right_scroll_x = next;
            cx.notify();
        }
    }

    pub(crate) fn finish_diff_hscroll_drag(&mut self, cx: &mut Context<Self>) {
        if self.diff_viewport.hscroll_drag.take().is_some() {
            cx.notify();
        }
    }
}

/// Resolve whether a scroll event in Side-by-Side Diff should be consumed as horizontal scrolling.
///
/// On macOS trackpads, vertical two-finger gestures emit continuous 2D pixel deltas where a small
/// non-zero `dx` accompanies a much larger `dy`. Only consuming horizontal-dominant gestures
/// (`dx.abs() > dy.abs()`) lets vertical-dominant trackpad swipes bubble cleanly to the parent
/// vertical scroll container instead of fighting between axes.
pub(super) fn resolve_sbs_horizontal_scroll_delta(dx: f32, dy: f32, shift: bool) -> Option<f32> {
    const EPS: f32 = 0.01;
    if shift {
        let dominant = if dx.abs() >= dy.abs() { -dx } else { -dy };
        (dominant.abs() > EPS).then_some(dominant)
    } else if dx.abs() > EPS && dx.abs() > dy.abs() {
        Some(-dx)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_sbs_horizontal_scroll_delta;

    #[test]
    fn vertical_dominant_trackpad_gesture_bubbles_to_vertical_scroll() {
        assert_eq!(resolve_sbs_horizontal_scroll_delta(0.8, 18.0, false), None);
        assert_eq!(
            resolve_sbs_horizontal_scroll_delta(-2.5, -12.0, false),
            None
        );
    }

    #[test]
    fn horizontal_dominant_trackpad_gesture_scrolls_horizontally() {
        assert_eq!(
            resolve_sbs_horizontal_scroll_delta(-14.0, 2.0, false),
            Some(14.0)
        );
        assert_eq!(
            resolve_sbs_horizontal_scroll_delta(10.0, -3.5, false),
            Some(-10.0)
        );
    }

    #[test]
    fn equal_diagonal_prefers_vertical_scroll() {
        assert_eq!(resolve_sbs_horizontal_scroll_delta(5.0, 5.0, false), None);
    }

    #[test]
    fn shift_wheel_maps_either_axis_to_horizontal() {
        // Windows/Linux: Shift + vertical wheel arrives on dy
        assert_eq!(
            resolve_sbs_horizontal_scroll_delta(0.0, -24.0, true),
            Some(24.0)
        );
        // macOS AppKit: Shift + vertical wheel is swapped onto dx
        assert_eq!(
            resolve_sbs_horizontal_scroll_delta(24.0, 0.0, true),
            Some(-24.0)
        );
    }

    #[test]
    fn sub_threshold_noise_is_ignored() {
        assert_eq!(resolve_sbs_horizontal_scroll_delta(0.005, 0.0, false), None);
        assert_eq!(resolve_sbs_horizontal_scroll_delta(0.0, 0.005, true), None);
    }
}
