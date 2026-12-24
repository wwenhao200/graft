// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::component::input::Editor;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::merge::{ConflictType, MergeChunk, Resolution};
use graft_i18n::translate;
use graft_ui_shell::WorkspaceMode;
use graft_ui_shell::components::{IntBadge, IntButton, IntButtonVariant, IntUiPalette, icon_svg};

#[derive(Clone)]
struct RibbonBand {
    src_y0: f32,
    src_y1: f32,
    dst_y0: f32,
    dst_y1: f32,
    color: u32,
}

fn chunk_ribbon_color(chunk: &MergeChunk, p: &IntUiPalette) -> Option<u32> {
    let t = p.tokens;
    if chunk.conflict_type == ConflictType::BothIdentical
        && chunk.left == chunk.base
        && chunk.right == chunk.base
    {
        return None;
    }
    if chunk.resolution == Resolution::Unresolved {
        match chunk.conflict_type {
            ConflictType::TrueConflict => Some(t.diff_conflict_border),
            ConflictType::LeftOnly => Some(t.git_modified),
            ConflictType::RightOnly => Some(t.git_added),
            ConflictType::BothIdentical => Some(t.git_added),
        }
    } else {
        Some(t.hairline_border)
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
                    col.a = 0.24;
                    window.paint_path(path, col);
                }

                // Crisp top/bottom edge curves
                for (sy, ey) in [(y_l0, y_r0), (y_l1, y_r1)] {
                    let mut stroke = PathBuilder::stroke(px(1.2));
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
    /// Full-width 5-track IntelliJ Editable 3-Way Merge Workspace:
    /// `Local | Left Gutter Canvas (>> / ×) | Editable Result Editor | Right Gutter Canvas (<< / +) | Remote`.
    pub(crate) fn render_merge_workspace(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let Some((file_path, session)) = self.active_merge.as_ref() else {
            return div()
                .size_full()
                .p(px(16.0))
                .bg(rgb(t.editor_bg))
                .text_size(px(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.empty"))
                .into_any_element();
        };

        let remaining = session.remaining_conflicts();
        let can_undo = session.can_undo();
        let can_redo = session.can_redo();
        let file_label = file_path.clone();
        let line_h = 20.0f32;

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

        for (idx, chunk) in session.chunks.iter().enumerate() {
            let cid = chunk.id;
            let l_split: Vec<&str> = if chunk.left.is_empty() {
                vec![""]
            } else {
                chunk.left.trim_end_matches('\n').split('\n').collect()
            };
            let r_split: Vec<&str> = if chunk.right.is_empty() {
                vec![""]
            } else {
                chunk.right.trim_end_matches('\n').split('\n').collect()
            };
            let l_h = (l_split.len() as f32) * line_h;
            let r_h = (r_split.len() as f32) * line_h;

            let c_range = center_ranges
                .get(idx)
                .map(|(_, r)| r.clone())
                .unwrap_or(0..1);
            let dst_y0 = 6.0 + (c_range.start as f32) * line_h;
            let dst_y1 = (6.0 + (c_range.end as f32) * line_h).max(dst_y0 + 20.0);

            let is_actionable = chunk.conflict_type != ConflictType::BothIdentical
                || chunk.left != chunk.base
                || chunk.right != chunk.base;
            let is_unresolved = chunk.resolution == Resolution::Unresolved && is_actionable;

            if let Some(col) = chunk_ribbon_color(chunk, p) {
                left_bands.push(RibbonBand {
                    src_y0: left_y,
                    src_y1: left_y + l_h,
                    dst_y0,
                    dst_y1,
                    color: col,
                });
                right_bands.push(RibbonBand {
                    src_y0: right_y,
                    src_y1: right_y + r_h,
                    dst_y0,
                    dst_y1,
                    color: col,
                });
            }

            let l_bg = if is_unresolved {
                if chunk.conflict_type == ConflictType::TrueConflict {
                    t.diff_conflict_bg
                } else {
                    t.diff_del_bg
                }
            } else {
                t.editor_bg
            };
            let r_bg = if is_unresolved {
                if chunk.conflict_type == ConflictType::TrueConflict {
                    t.diff_conflict_bg
                } else {
                    t.diff_add_bg
                }
            } else {
                t.editor_bg
            };

            let render_side_lines = |lines: Vec<&str>, start_ln: &mut usize, is_empty: bool| {
                let mut rows = Vec::with_capacity(lines.len());
                for line in lines {
                    let ln_label = if is_empty {
                        String::new()
                    } else {
                        let cur = *start_ln;
                        *start_ln += 1;
                        format!("{cur:>3}")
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
                                    .w(px(30.0))
                                    .pr(px(6.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .justify_end()
                                    .text_size(px(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(ln_label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(12.5))
                                    .text_color(rgb(t.text_primary))
                                    .child(if line.is_empty() {
                                        " ".to_string()
                                    } else {
                                        line.to_string()
                                    }),
                            ),
                    );
                }
                rows
            };

            left_chunk_cards.push(
                div()
                    .w_full()
                    .h(px(l_h))
                    .pr(px(8.0))
                    .flex()
                    .flex_col()
                    .bg(rgb(l_bg))
                    .when(is_unresolved, |el| {
                        el.border_l_2().border_color(rgb(t.git_modified))
                    })
                    .font_family(p.mono_font.clone())
                    .children(render_side_lines(
                        l_split,
                        &mut left_line_no,
                        chunk.left.is_empty(),
                    )),
            );

            right_chunk_cards.push(
                div()
                    .w_full()
                    .h(px(r_h))
                    .pr(px(8.0))
                    .flex()
                    .flex_col()
                    .bg(rgb(r_bg))
                    .when(is_unresolved, |el| {
                        el.border_l_2().border_color(rgb(t.git_added))
                    })
                    .font_family(p.mono_font.clone())
                    .children(render_side_lines(
                        r_split,
                        &mut right_line_no,
                        chunk.right.is_empty(),
                    )),
            );

            if is_actionable {
                let top_l = left_y + 2.0;
                let top_r = right_y + 2.0;
                left_controls.push(
                    div()
                        .absolute()
                        .top(px(top_l))
                        .left(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("m-accept-left-{cid}")))
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(3.0))
                                .bg(rgb(if chunk.resolution == Resolution::AcceptLeft {
                                    t.accent
                                } else {
                                    t.panel_surface
                                }))
                                .border_1()
                                .border_color(rgb(t.control_border))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.0))
                                .text_color(rgb(if chunk.resolution == Resolution::AcceptLeft {
                                    t.accent_fg
                                } else {
                                    t.text_bright
                                }))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some((_, sess)) = this.active_merge.as_mut() {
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
                                .w(px(16.0))
                                .h(px(18.0))
                                .rounded(px(3.0))
                                .bg(rgb(t.panel_surface))
                                .border_1()
                                .border_color(rgb(t.control_border))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.0))
                                .text_color(rgb(t.text_muted))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some((_, sess)) = this.active_merge.as_mut() {
                                        sess.resolve_chunk(cid, Resolution::Ignored);
                                    }
                                    this.sync_merge_editor_from_session(window, cx);
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                );

                right_controls.push(
                    div()
                        .absolute()
                        .top(px(top_r))
                        .left(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("m-accept-right-{cid}")))
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(3.0))
                                .bg(rgb(if chunk.resolution == Resolution::AcceptRight {
                                    t.accent
                                } else {
                                    t.panel_surface
                                }))
                                .border_1()
                                .border_color(rgb(t.control_border))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.0))
                                .text_color(rgb(if chunk.resolution == Resolution::AcceptRight {
                                    t.accent_fg
                                } else {
                                    t.text_bright
                                }))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some((_, sess)) = this.active_merge.as_mut() {
                                        sess.resolve_chunk(cid, Resolution::AcceptRight);
                                    }
                                    this.sync_merge_editor_from_session(window, cx);
                                    cx.notify();
                                }))
                                .child("«"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("m-accept-both-{cid}")))
                                .w(px(16.0))
                                .h(px(18.0))
                                .rounded(px(3.0))
                                .bg(rgb(
                                    if chunk.resolution == Resolution::AcceptBothLeftFirst {
                                        t.accent
                                    } else {
                                        t.panel_surface
                                    },
                                ))
                                .border_1()
                                .border_color(rgb(t.control_border))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.0))
                                .text_color(rgb(t.text_secondary))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some((_, sess)) = this.active_merge.as_mut() {
                                        sess.resolve_chunk(cid, Resolution::AcceptBothLeftFirst);
                                    }
                                    this.sync_merge_editor_from_session(window, cx);
                                    cx.notify();
                                }))
                                .child("+"),
                        ),
                );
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
            .bg(rgb(t.editor_bg))
            .overflow_hidden()
            // Top Merge Action Bar
            .child(
                div()
                    .h(px(36.0))
                    .w_full()
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .bg(rgb(t.panel_surface))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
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
                            .child(icon_svg("icons/ui/merge.svg", 15.0, t.accent))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(translate("merge.title")),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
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
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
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
                                        if let Some((_, sess)) = this.active_merge.as_mut() {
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
                                        if let Some((_, sess)) = this.active_merge.as_mut() {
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
                                        if let Some((_, sess)) = this.active_merge.as_mut() {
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
            // 5-track Column Headers
            .child(
                div()
                    .h(px(24.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .bg(rgb(t.panel_surface))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.text_secondary))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .px(px(8.0))
                            .child(translate("merge.local_header")),
                    )
                    .child(div().w(px(44.0)).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .px(px(8.0))
                            .border_x_1()
                            .border_color(rgb(t.hairline_border))
                            .text_color(rgb(t.text_bright))
                            .child(translate("merge.result_header")),
                    )
                    .child(div().w(px(44.0)).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .px(px(8.0))
                            .child(translate("merge.remote_header")),
                    ),
            )
            // 5-track Synchronized Scroll Body (Local | Left Gutter | Editable Center Editor | Right Gutter | Remote)
            .child(
                div()
                    .id("merge-unified-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .h(px(content_h))
                            .flex()
                            // Track 1: Local (Read-only, aligned 1:1 with Left Gutter)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .py(px(6.0))
                                    .flex()
                                    .flex_col()
                                    .children(left_chunk_cards),
                            )
                            // Track 2: Left Gutter Canvas + >> / × action overlays
                            .child(
                                div()
                                    .relative()
                                    .w(px(44.0))
                                    .h_full()
                                    .flex_shrink_0()
                                    .bg(rgb(t.panel_surface))
                                    .border_x_1()
                                    .border_color(rgb(t.hairline_border))
                                    .child(render_bezier_gutter(left_bands, true))
                                    .children(left_controls),
                            )
                            // Track 3: Center Result (Live Editable gpui-component Editor)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .bg(rgb(t.editor_bg))
                                    .child(
                                        Editor::new(&self.merge_editor).bordered(false).h_full(),
                                    ),
                            )
                            // Track 4: Right Gutter Canvas + << / + action overlays
                            .child(
                                div()
                                    .relative()
                                    .w(px(44.0))
                                    .h_full()
                                    .flex_shrink_0()
                                    .bg(rgb(t.panel_surface))
                                    .border_x_1()
                                    .border_color(rgb(t.hairline_border))
                                    .child(render_bezier_gutter(right_bands, false))
                                    .children(right_controls),
                            )
                            // Track 5: Remote (Read-only, aligned 1:1 with Right Gutter)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .py(px(6.0))
                                    .flex()
                                    .flex_col()
                                    .children(right_chunk_cards),
                            ),
                    ),
            )
            .into_any_element()
    }
}
