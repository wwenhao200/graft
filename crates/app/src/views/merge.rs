// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::diff::{cached_diff_code_line, highlight_text_lines, resolve_captures_style};
use crate::workbench::{GraftWindow, MergeSyntaxCache};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::compute_inline_diff_spans;
use graft_diff_engine::merge::{ConflictType, MergeChunk, MergeSession, Resolution};
use graft_i18n::translate;
use graft_syntax::detect_language;
use graft_ui_shell::WorkspaceMode;
use graft_ui_shell::components::{
    IconSize, IntBadge, IntButton, IntButtonVariant, IntCodeEditor, IntUiPalette, ScrollableElement,
};
use std::path::Path;

/// Cap eagerly constructed read-only merge lines per side so huge conflicted files never hang layout.
const MAX_MERGE_RENDER_LINES: usize = 2_000;
/// Cap per-frame inline word-diff computations in 3-Way Merge so typing in the center editor stays 60fps.
const MAX_MERGE_WORD_DIFF_LINES: usize = 256;
const MAX_MERGE_WORD_DIFF_LINE_BYTES: usize = 512;

#[derive(Clone)]
struct RibbonBand {
    src_y0: f32,
    src_y1: f32,
    dst_y0: f32,
    dst_y1: f32,
    color: u32,
    resolved: bool,
}

fn chunk_ribbon_color(chunk: &MergeChunk, p: &IntUiPalette) -> Option<(u32, bool)> {
    let t = p.tokens;
    if chunk.conflict_type == ConflictType::BothIdentical
        && chunk.left == chunk.base
        && chunk.right == chunk.base
    {
        return None;
    }
    if chunk.resolution == Resolution::Unresolved {
        let col = match chunk.conflict_type {
            ConflictType::TrueConflict => t.diff_conflict_border,
            ConflictType::LeftOnly => t.diff_mod_gutter,
            ConflictType::RightOnly => t.diff_add_gutter,
            ConflictType::BothIdentical => t.diff_add_gutter,
        };
        Some((col, false))
    } else {
        Some((t.text_muted, true))
    }
}

fn render_bezier_gutter(bands: Vec<RibbonBand>, is_left_gutter: bool) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let x0 = bounds.origin.x;
            let x1 = bounds.origin.x + bounds.size.width;
            let mid_x = bounds.origin.x + bounds.size.width * 0.5;
            for band in &bands {
                let (ly0, ly1, ry0, ry1) = if is_left_gutter {
                    (band.src_y0, band.src_y1, band.dst_y0, band.dst_y1)
                } else {
                    (band.dst_y0, band.dst_y1, band.src_y0, band.src_y1)
                };
                let y_l0 = bounds.origin.y + px(ly0);
                let y_l1 = bounds.origin.y + px(ly1);
                let y_r0 = bounds.origin.y + px(ry0);
                let y_r1 = bounds.origin.y + px(ry1);

                let mut fill_path = PathBuilder::fill();
                fill_path.move_to(point(x0, y_l0));
                fill_path.cubic_bezier_to(point(x1, y_r0), point(mid_x, y_l0), point(mid_x, y_r0));
                fill_path.line_to(point(x1, y_r1));
                fill_path.cubic_bezier_to(point(x0, y_l1), point(mid_x, y_r1), point(mid_x, y_l1));
                fill_path.close();
                if let Ok(path) = fill_path.build() {
                    let mut col: Hsla = rgb(band.color).into();
                    col.a = if band.resolved { 0.10 } else { 0.28 };
                    window.paint_path(path, col);
                }

                // Crisp top/bottom JetBrains curve edges
                for (sy, ey) in [(y_l0, y_r0), (y_l1, y_r1)] {
                    let mut stroke = PathBuilder::stroke(px(1.2));
                    stroke.move_to(point(x0, sy));
                    stroke.cubic_bezier_to(point(x1, ey), point(mid_x, sy), point(mid_x, ey));
                    if let Ok(path) = stroke.build() {
                        let mut col: Hsla = rgb(band.color).into();
                        col.a = if band.resolved { 0.35 } else { 0.80 };
                        window.paint_path(path, col);
                    }
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// Pre-compute compact syntax tokens for the Left and Right 3-Way Merge panes once per conflict open
/// (prevents re-running syntax scanning on every hover/keystroke frame).
pub(crate) fn build_merge_syntax_cache(
    file_path: &str,
    session: &MergeSession,
) -> MergeSyntaxCache {
    let mut full_left = String::new();
    let mut full_right = String::new();
    for ch in &session.chunks {
        if !ch.left.is_empty() {
            full_left.push_str(&ch.left);
            if !full_left.ends_with('\n') {
                full_left.push('\n');
            }
        }
        if !ch.right.is_empty() {
            full_right.push_str(&ch.right);
            if !full_right.ends_with('\n') {
                full_right.push('\n');
            }
        }
    }
    let first_line = full_left
        .lines()
        .next()
        .or_else(|| full_right.lines().next());
    let lang = detect_language(Path::new(file_path), first_line);
    MergeSyntaxCache {
        left_lines: highlight_text_lines(&full_left, lang),
        right_lines: highlight_text_lines(&full_right, lang),
    }
}

impl GraftWindow {
    /// Step the active unresolved conflict focus forward or backward in 3-Way Merge.
    pub(crate) fn merge_step_conflict(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some((_, sess)) = self.merge.active.as_ref() else {
            return;
        };
        let unresolved = sess.unresolved_chunk_ids();
        if unresolved.is_empty() {
            self.merge.active_chunk_id = None;
            cx.notify();
            return;
        }
        let next_id = match self
            .merge
            .active_chunk_id
            .and_then(|cur| unresolved.iter().position(|&id| id == cur))
        {
            Some(pos) => {
                if forward {
                    unresolved[(pos + 1) % unresolved.len()]
                } else {
                    unresolved[(pos + unresolved.len() - 1) % unresolved.len()]
                }
            }
            None => {
                if forward {
                    unresolved[0]
                } else {
                    *unresolved.last().unwrap_or(&unresolved[0])
                }
            }
        };
        self.merge.active_chunk_id = Some(next_id);
        cx.notify();
    }

    /// Resolve the currently focused conflict chunk (or first unresolved) and advance focus.
    pub(crate) fn merge_resolve_active_conflict(
        &mut self,
        res: Resolution,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_id = {
            let Some((_, sess)) = self.merge.active.as_ref() else {
                return;
            };
            let unresolved = sess.unresolved_chunk_ids();
            if unresolved.is_empty() {
                return;
            }
            match self.merge.active_chunk_id {
                Some(id) if unresolved.contains(&id) => id,
                _ => unresolved[0],
            }
        };
        if let Some((_, sess)) = self.merge.active.as_mut() {
            sess.resolve_chunk(target_id, res);
            self.merge.active_chunk_id = sess.unresolved_chunk_ids().first().copied();
        }
        self.sync_merge_editor_from_session(window, cx);
        cx.notify();
    }

    /// Full-width 5-track IntelliJ Editable 3-Way Merge Workspace:
    /// `Local | Left Gutter Canvas (>> / ×) | Editable Result Editor | Right Gutter Canvas (<< / +) | Remote`.
    pub(crate) fn render_merge_workspace(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let Some((file_path, session)) = self.merge.active.as_ref() else {
            return div()
                .size_full()
                .p(p.s(16.0))
                .bg(rgb(t.editor_bg))
                .text_size(p.font(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.empty"))
                .into_any_element();
        };

        let remaining = session.remaining_conflicts();
        let rerere_count = session.rerere_resolved_count();
        let unresolved_ids = session.unresolved_chunk_ids();
        let active_conflict_id = self
            .merge
            .active_chunk_id
            .filter(|id| unresolved_ids.contains(id))
            .or_else(|| unresolved_ids.first().copied());
        let can_undo = session.can_undo();
        let can_redo = session.can_redo();
        let file_label = file_path.clone();
        let line_h = p.code_s_f32(21.0);

        let empty_syn = graft_syntax::HighlightedLines::default();
        let left_syntax = self
            .merge
            .syntax_cache
            .as_ref()
            .map(|c| &c.left_lines)
            .unwrap_or(&empty_syn);
        let right_syntax = self
            .merge
            .syntax_cache
            .as_ref()
            .map(|c| &c.right_lines)
            .unwrap_or(&empty_syn);
        let theme = Theme::global(cx);
        let transparent_bg: Hsla = Hsla::transparent_black();

        // Compute aligned vertical bands for Left/Right Gutter Bezier ribbons.
        let center_ranges = session.chunk_result_line_ranges();
        let mut left_bands = Vec::new();
        let mut right_bands = Vec::new();
        let mut left_y = 6.0f32;
        let mut right_y = 6.0f32;

        let mut left_chunk_cards = Vec::new();
        let mut right_chunk_cards = Vec::new();
        let mut left_controls = Vec::new();
        let mut right_controls = Vec::new();

        let mut left_line_no: usize = 1;
        let mut right_line_no: usize = 1;
        let mut left_rendered_lines: usize = 0;
        let mut right_rendered_lines: usize = 0;
        let mut word_diff_budget: usize = MAX_MERGE_WORD_DIFF_LINES;

        for (idx, chunk) in session.chunks.iter().enumerate() {
            if left_rendered_lines >= MAX_MERGE_RENDER_LINES
                && right_rendered_lines >= MAX_MERGE_RENDER_LINES
            {
                break;
            }
            let cid = chunk.id;
            let l_split_full: Vec<&str> = if chunk.left.is_empty() {
                vec![""]
            } else {
                chunk.left.trim_end_matches('\n').split('\n').collect()
            };
            let r_split_full: Vec<&str> = if chunk.right.is_empty() {
                vec![""]
            } else {
                chunk.right.trim_end_matches('\n').split('\n').collect()
            };
            let l_take = l_split_full
                .len()
                .min(MAX_MERGE_RENDER_LINES.saturating_sub(left_rendered_lines));
            let r_take = r_split_full
                .len()
                .min(MAX_MERGE_RENDER_LINES.saturating_sub(right_rendered_lines));
            let l_split = &l_split_full[..l_take];
            let r_split = &r_split_full[..r_take];
            left_rendered_lines += l_split.len();
            right_rendered_lines += r_split.len();
            let l_h = (l_split.len() as f32) * line_h;
            let r_h = (r_split.len() as f32) * line_h;

            let c_range = center_ranges
                .get(idx)
                .map(|(_, r)| r.clone())
                .unwrap_or(0..1);
            let dst_y0 = 6.0 + (c_range.start as f32) * line_h;
            let dst_y1 = (6.0 + (c_range.end as f32) * line_h).max(dst_y0 + line_h);

            let is_actionable = chunk.conflict_type != ConflictType::BothIdentical
                || chunk.left != chunk.base
                || chunk.right != chunk.base;
            let is_unresolved = chunk.resolution == Resolution::Unresolved && is_actionable;

            let has_left_change = chunk.conflict_type != ConflictType::RightOnly;
            let has_right_change = chunk.conflict_type != ConflictType::LeftOnly;
            if let Some((col, resolved)) = chunk_ribbon_color(chunk, p) {
                if has_left_change {
                    left_bands.push(RibbonBand {
                        src_y0: left_y,
                        src_y1: left_y + l_h,
                        dst_y0,
                        dst_y1,
                        color: col,
                        resolved,
                    });
                }
                if has_right_change {
                    right_bands.push(RibbonBand {
                        src_y0: right_y,
                        src_y1: right_y + r_h,
                        dst_y0,
                        dst_y1,
                        color: col,
                        resolved,
                    });
                }
            }

            // Official JetBrains 3-Way Merge color grammar:
            // TrueConflict -> Conflict Coral-Red, LeftOnly -> Modified Blue, RightOnly -> Inserted Green
            let (l_bg, l_gutter_bar) = if is_unresolved {
                match chunk.conflict_type {
                    ConflictType::TrueConflict => {
                        (t.diff_conflict_bg, Some(t.diff_conflict_border))
                    }
                    ConflictType::LeftOnly => (t.diff_mod_bg, Some(t.diff_mod_gutter)),
                    _ => (t.editor_bg, None),
                }
            } else {
                (t.editor_bg, None)
            };
            let (r_bg, r_gutter_bar) = if is_unresolved {
                match chunk.conflict_type {
                    ConflictType::TrueConflict => {
                        (t.diff_conflict_bg, Some(t.diff_conflict_border))
                    }
                    ConflictType::RightOnly | ConflictType::BothIdentical => {
                        (t.diff_add_bg, Some(t.diff_add_gutter))
                    }
                    ConflictType::LeftOnly => (t.editor_bg, None),
                }
            } else {
                (t.editor_bg, None)
            };

            let base_split: Vec<&str> = if chunk.base.is_empty() {
                Vec::new()
            } else {
                chunk.base.trim_end_matches('\n').split('\n').collect()
            };
            let is_active_conflict = active_conflict_id == Some(cid);
            let left_word_bg: Hsla = rgb(if chunk.conflict_type == ConflictType::TrueConflict {
                t.diff_del_word_bg
            } else {
                t.diff_mod_word_bg
            })
            .into();
            let right_word_bg: Hsla = rgb(t.diff_add_word_bg).into();

            let mut render_side_lines =
                |lines: &[&str],
                 compare_lines: &[&str],
                 start_ln: &mut usize,
                 is_empty: bool,
                 syn_lines: &graft_syntax::HighlightedLines,
                 bar_col: Option<u32>,
                 word_bg: Hsla,
                 compute_words: bool| {
                    let mut rows = Vec::with_capacity(lines.len());
                    for (line_idx, &line) in lines.iter().enumerate() {
                        let (ln_label, syn_runs, word_spans) = if is_empty {
                            (String::new(), Vec::new(), Vec::new())
                        } else {
                            let cur = *start_ln;
                            *start_ln += 1;
                            let runs = resolve_captures_style(
                                syn_lines.line(cur.saturating_sub(1)),
                                theme,
                            );
                            let spans = if compute_words
                                && word_diff_budget > 0
                                && line.len() <= MAX_MERGE_WORD_DIFF_LINE_BYTES
                            {
                                if let Some(&peer_line) = compare_lines.get(line_idx) {
                                    if peer_line != line
                                        && peer_line.len() <= MAX_MERGE_WORD_DIFF_LINE_BYTES
                                    {
                                        word_diff_budget -= 1;
                                        let (_, new_spans) =
                                            compute_inline_diff_spans(peer_line, line);
                                        new_spans
                                    } else {
                                        Vec::new()
                                    }
                                } else {
                                    Vec::new()
                                }
                            } else {
                                Vec::new()
                            };
                            (format!("{cur:>3}"), runs, spans)
                        };
                        rows.push(
                            div()
                                .w_full()
                                .h(px(line_h))
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(p.code_s(38.0))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .flex_shrink_0()
                                        .bg(rgb(t.diff_gutter_bg))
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
                                                .w(p.s(3.0))
                                                .h_full()
                                                .when_some(bar_col, |el, col| el.bg(rgb(col))),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .pl(p.code_s(8.0))
                                        .pr(p.code_s(12.0))
                                        .whitespace_nowrap()
                                        .text_size(p.code_font(13.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(cached_diff_code_line(
                                            line,
                                            &syn_runs,
                                            &word_spans,
                                            if word_spans.is_empty() {
                                                transparent_bg
                                            } else {
                                                word_bg
                                            },
                                            false,
                                            None,
                                            false,
                                            p,
                                            t.text_primary,
                                            px(line_h),
                                        )),
                                ),
                        );
                    }
                    rows
                };

            let left_peer: &[&str] = if !base_split.is_empty() {
                &base_split
            } else {
                r_split
            };
            let right_peer: &[&str] = if !base_split.is_empty() {
                &base_split
            } else {
                l_split
            };

            if !l_split.is_empty() {
                left_chunk_cards.push(
                    div()
                        .w_full()
                        .h(px(l_h))
                        .flex()
                        .flex_col()
                        .bg(rgb(l_bg))
                        .when(is_active_conflict, |el| {
                            el.border_y_1().border_color(rgb(t.accent))
                        })
                        .font_family(p.mono_font.clone())
                        .children(render_side_lines(
                            l_split,
                            left_peer,
                            &mut left_line_no,
                            chunk.left.is_empty(),
                            left_syntax,
                            l_gutter_bar,
                            left_word_bg,
                            is_actionable && has_left_change,
                        )),
                );
            }

            if !r_split.is_empty() {
                right_chunk_cards.push(
                    div()
                        .w_full()
                        .h(px(r_h))
                        .flex()
                        .flex_col()
                        .bg(rgb(r_bg))
                        .when(is_active_conflict, |el| {
                            el.border_y_1().border_color(rgb(t.accent))
                        })
                        .font_family(p.mono_font.clone())
                        .children(render_side_lines(
                            r_split,
                            right_peer,
                            &mut right_line_no,
                            chunk.right.is_empty(),
                            right_syntax,
                            r_gutter_bar,
                            right_word_bg,
                            is_actionable && has_right_change,
                        )),
                );
            }

            if is_actionable {
                let top_l = left_y + 1.0;
                let top_r = right_y + 1.0;
                if has_left_change {
                    left_controls.push(
                        div()
                            .absolute()
                            .top(px(top_l))
                            .left(p.s(3.0))
                            .right(p.s(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(p.s(2.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("m-accept-left-{cid}")))
                                    .w(p.s(17.0))
                                    .h(p.s(18.0))
                                    .rounded(p.s(3.0))
                                    .when(chunk.resolution == Resolution::AcceptLeft, |el| {
                                        el.bg(rgb(t.accent))
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(p.code_font(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(
                                        if chunk.resolution == Resolution::AcceptLeft {
                                            t.accent_fg
                                        } else {
                                            t.text_bright
                                        },
                                    ))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            sess.resolve_chunk(cid, Resolution::AcceptLeft);
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    }))
                                    .child("»"),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("m-ignore-left-{cid}")))
                                    .w(p.s(15.0))
                                    .h(p.s(18.0))
                                    .rounded(p.s(3.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(p.code_font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_bright))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            sess.resolve_chunk(cid, Resolution::Ignored);
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    }))
                                    .child("×"),
                            ),
                    );
                    if chunk.rerere_resolved {
                        left_controls.push(
                            div()
                                .absolute()
                                .top(px(top_l + 20.0))
                                .left(p.s(2.0))
                                .right(p.s(2.0))
                                .rounded(p.s(3.0))
                                .bg(rgb(t.diff_add_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(p.font(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.git_added))
                                .child("rr"),
                        );
                    }
                }

                if has_right_change {
                    let is_true_conflict = chunk.conflict_type == ConflictType::TrueConflict;
                    right_controls.push(
                        div()
                            .absolute()
                            .top(px(top_r))
                            .left(p.s(3.0))
                            .right(p.s(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(p.s(2.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("m-accept-right-{cid}")))
                                    .w(p.s(17.0))
                                    .h(p.s(18.0))
                                    .rounded(p.s(3.0))
                                    .when(chunk.resolution == Resolution::AcceptRight, |el| {
                                        el.bg(rgb(t.accent))
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(p.code_font(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(
                                        if chunk.resolution == Resolution::AcceptRight {
                                            t.accent_fg
                                        } else {
                                            t.text_bright
                                        },
                                    ))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            sess.resolve_chunk(cid, Resolution::AcceptRight);
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    }))
                                    .child("«"),
                            )
                            .child(if is_true_conflict {
                                div()
                                    .id(SharedString::from(format!("m-accept-both-{cid}")))
                                    .w(p.s(15.0))
                                    .h(p.s(18.0))
                                    .rounded(p.s(3.0))
                                    .when(
                                        chunk.resolution == Resolution::AcceptBothLeftFirst,
                                        |el| el.bg(rgb(t.accent)),
                                    )
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(p.code_font(11.0))
                                    .text_color(rgb(
                                        if chunk.resolution == Resolution::AcceptBothLeftFirst {
                                            t.accent_fg
                                        } else {
                                            t.text_secondary
                                        },
                                    ))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_bright))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            sess.resolve_chunk(
                                                cid,
                                                Resolution::AcceptBothLeftFirst,
                                            );
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    }))
                                    .child("+")
                                    .into_any_element()
                            } else {
                                div()
                                    .id(SharedString::from(format!("m-ignore-right-{cid}")))
                                    .w(p.s(15.0))
                                    .h(p.s(18.0))
                                    .rounded(p.s(3.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(p.code_font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_bright))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            sess.resolve_chunk(cid, Resolution::Ignored);
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    }))
                                    .child("×")
                                    .into_any_element()
                            }),
                    );
                }
            }

            left_y += l_h;
            right_y += r_h;
        }

        let center_total_lines = center_ranges.last().map(|(_, r)| r.end).unwrap_or(1) as f32;
        let content_h =
            (left_y.max(right_y).max(6.0 + center_total_lines * line_h) + 40.0).max(820.0);

        div()
            .id("merge-workspace-root")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Top Merge Action Bar
            .child(
                div()
                    .h(p.s(graft_ui_shell::PANEL_HEADER_HEIGHT_PX as f32))
                    .w_full()
                    .px(p.s(graft_ui_shell::PANEL_PADDING_X_PX as f32))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(graft_ui_shell::CONTROL_GAP_PX as f32))
                    .border_b_1()
                    .border_color(rgb(t.island_border))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                IntButton::new(
                                    "btn-merge-back",
                                    translate("merge.back_to_workbench"),
                                    p,
                                )
                                .variant(IntButtonVariant::Ghost)
                                .compact()
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.shell.workspace_mode = WorkspaceMode::Workbench;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(p.icon("icons/ui/merge.svg", IconSize::Md, t.accent))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(translate("merge.title")),
                            )
                            .child(
                                div()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_secondary))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(file_label),
                            )
                            .child(IntBadge::colored(
                                format!("{}: {remaining}", translate("merge.remaining")),
                                if remaining > 0 {
                                    t.diff_conflict_bg
                                } else {
                                    t.diff_add_bg
                                },
                                if remaining > 0 {
                                    t.git_conflict
                                } else {
                                    t.git_added
                                },
                            ))
                            .when(rerere_count > 0, |el| {
                                el.child(IntBadge::colored(
                                    format!("{}: {rerere_count}", translate("merge.rerere_badge")),
                                    t.diff_add_bg,
                                    t.git_added,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .flex_shrink_0()
                            .when(remaining > 0, |el| {
                                el.child(
                                    IntButton::new(
                                        "btn-merge-prev-conflict",
                                        translate("merge.prev_conflict"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.merge_step_conflict(false, cx);
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-merge-next-conflict",
                                        translate("merge.next_conflict"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.merge_step_conflict(true, cx);
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-merge-accept-left-active",
                                        translate("merge.accept_left_short"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.merge_resolve_active_conflict(
                                                Resolution::AcceptLeft,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-merge-accept-right-active",
                                        translate("merge.accept_right_short"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.merge_resolve_active_conflict(
                                                Resolution::AcceptRight,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-merge-accept-both-active",
                                        translate("merge.accept_both_short"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.merge_resolve_active_conflict(
                                                Resolution::AcceptBothLeftFirst,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            })
                            .child(
                                IntButton::new(
                                    "btn-merge-auto",
                                    translate("merge.apply_non_conflicting"),
                                    p,
                                )
                                .variant(IntButtonVariant::Secondary)
                                .compact()
                                .icon("icons/ui/wand.svg")
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            let n = sess.apply_all_non_conflicting();
                                            this.status_message = format!(
                                                "Auto-resolved {n} non-conflicting chunk(s)"
                                            );
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                IntButton::new("btn-merge-undo", translate("merge.undo"), p)
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .icon("icons/ui/undo.svg")
                                    .disabled(!can_undo)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            sess.undo();
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IntButton::new("btn-merge-redo", translate("merge.redo"), p)
                                    .variant(IntButtonVariant::Ghost)
                                    .compact()
                                    .icon("icons/ui/redo.svg")
                                    .disabled(!can_redo)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some((_, sess)) = this.merge.active.as_mut() {
                                            sess.redo();
                                        }
                                        this.sync_merge_editor_from_session(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IntButton::new(
                                    "btn-merge-save",
                                    translate("merge.save_resolved"),
                                    p,
                                )
                                .variant(IntButtonVariant::Primary)
                                .compact()
                                .disabled(remaining > 0)
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.action_save_merge_result(cx);
                                    },
                                )),
                            ),
                    ),
            )
            // 5-track Column Headers (aligned to IntelliJ MergeDialog revision bars)
            .child(
                div()
                    .h(p.s(25.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.diff_gutter_border))
                    .text_size(p.font(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.text_secondary))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .px(p.s(graft_ui_shell::PANEL_PADDING_X_PX as f32))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .w(p.s(6.0))
                                    .h(p.s(6.0))
                                    .rounded_full()
                                    .bg(rgb(t.diff_mod_gutter)),
                            )
                            .child(translate("merge.local_header")),
                    )
                    .child(
                        div()
                            .w(p.s(40.0))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_x_1()
                            .border_color(rgb(t.diff_gutter_border)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px(p.s(graft_ui_shell::PANEL_PADDING_X_PX as f32))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .text_color(rgb(t.text_bright))
                            .child(
                                div()
                                    .w(p.s(6.0))
                                    .h(p.s(6.0))
                                    .rounded_full()
                                    .bg(rgb(t.accent)),
                            )
                            .child(translate("merge.result_header")),
                    )
                    .child(
                        div()
                            .w(p.s(40.0))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_x_1()
                            .border_color(rgb(t.diff_gutter_border)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px(p.s(graft_ui_shell::PANEL_PADDING_X_PX as f32))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .w(p.s(6.0))
                                    .h(p.s(6.0))
                                    .rounded_full()
                                    .bg(rgb(t.diff_add_gutter)),
                            )
                            .child(translate("merge.remote_header")),
                    ),
            )
            // 5-track Synchronized Scroll Body (Local | Left Gutter | Editable Center Editor | Right Gutter | Remote)
            .child(
                div().flex_1().min_h_0().w_full().child(
                    div()
                        .id("merge-unified-scroll")
                        .size_full()
                        .child(
                            div()
                                .w_full()
                                .h(px(content_h))
                                .flex()
                                // Track 1: Local (Read-only, JetBrains syntax-highlighted, aligned 1:1 with Left Gutter)
                                .child(
                                    div().flex_1().min_w_0().h_full().child(
                                        div()
                                            .id("merge-left-scroll")
                                            .size_full()
                                            .child(
                                                div()
                                                    .min_w_full()
                                                    .h_full()
                                                    .py(p.s(6.0))
                                                    .flex()
                                                    .flex_col()
                                                    .children(left_chunk_cards),
                                            )
                                            .overflow_x_scrollbar(),
                                    ),
                                )
                                // Track 2: Left Gutter Canvas + >> / × action overlays
                                .child(
                                    div()
                                        .relative()
                                        .w(p.s(40.0))
                                        .h_full()
                                        .flex_shrink_0()
                                        .bg(rgb(t.island_bg))
                                        .border_x_1()
                                        .border_color(rgb(t.diff_gutter_border))
                                        .child(render_bezier_gutter(left_bands, true))
                                        .children(left_controls),
                                )
                                // Track 3: Center Result (Live Editable gpui-component Editor)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .text_size(p.code_font(13.0))
                                        .line_height(px(line_h))
                                        .bg(rgb(t.island_bg))
                                        .when_some(self.merge.editor.as_ref(), |this, editor| {
                                            this.child(
                                                IntCodeEditor::new(editor).bordered(false).h_full(),
                                            )
                                        }),
                                )
                                // Track 4: Right Gutter Canvas + << / + action overlays
                                .child(
                                    div()
                                        .relative()
                                        .w(p.s(40.0))
                                        .h_full()
                                        .flex_shrink_0()
                                        .bg(rgb(t.island_bg))
                                        .border_x_1()
                                        .border_color(rgb(t.diff_gutter_border))
                                        .child(render_bezier_gutter(right_bands, false))
                                        .children(right_controls),
                                )
                                // Track 5: Remote (Read-only, JetBrains syntax-highlighted, aligned 1:1 with Right Gutter)
                                .child(
                                    div().flex_1().min_w_0().h_full().child(
                                        div()
                                            .id("merge-right-scroll")
                                            .size_full()
                                            .child(
                                                div()
                                                    .min_w_full()
                                                    .h_full()
                                                    .py(p.s(6.0))
                                                    .flex()
                                                    .flex_col()
                                                    .children(right_chunk_cards),
                                            )
                                            .overflow_x_scrollbar(),
                                    ),
                                ),
                        )
                        .overflow_scrollbar(),
                ),
            )
            .into_any_element()
    }
}
