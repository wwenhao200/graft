// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{GraftWindow, commit_log_pane_id_for};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::dag::{DagRowLayout, EdgeKind};
use graft_i18n::translate;
use graft_ui_shell::GitLogPlacement;
use graft_ui_shell::components::{
    BranchPillKind, IntBranchPill, IntButton, IntButtonVariant, IntIconButton, IntListRow,
    IntSpeedSearchBar, IntUiPalette, IntWorktreeBadge, icon_svg, selection_background,
    split_highlight_segments,
};
use graft_ui_shell::keymap::speed_search_matches;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

const LANE_SPACING_PX: f32 = 14.0;
const MAX_RENDER_LANES: usize = 6;

pub(crate) fn format_relative_time(commit_ts: i64, now_ts: i64) -> String {
    if commit_ts <= 0 {
        return String::new();
    }
    let delta = now_ts.saturating_sub(commit_ts).max(0);
    if delta < 60 {
        "now".to_string()
    } else if delta < 3600 {
        format!("{}m", delta / 60)
    } else if delta < 86_400 {
        format!("{}h", delta / 3600)
    } else if delta < 86_400 * 30 {
        format!("{}d", delta / 86_400)
    } else if delta < 86_400 * 365 {
        format!("{}mo", delta / (86_400 * 30))
    } else {
        format!("{}y", delta / (86_400 * 365))
    }
}

#[derive(Clone)]
struct RefTag {
    name: String,
    kind: BranchPillKind,
    worktree_folder: Option<String>,
}

impl GraftWindow {
    pub(crate) fn render_commit_log(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement {
        let t = p.tokens;
        let pane_id = commit_log_pane_id_for(self.shell.git_log_placement);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let speed_query = self.shell.speed_search.query.clone();

        let mut refs_by_oid: HashMap<String, Vec<RefTag>> = HashMap::new();
        let active_branch = self.shell.status.active_branch.as_deref();
        let mut wt_by_branch: HashMap<&str, String> = HashMap::new();
        for wt in &self.workbench.worktrees {
            if let Some(br) = wt.branch.as_deref()
                && !wt.is_main
                && let Some(folder) = wt.path.file_name().and_then(|n| n.to_str())
            {
                wt_by_branch.insert(br, folder.to_string());
            }
        }
        for b in &self.workbench.branches {
            if !b.short_oid.is_empty() {
                let kind = if active_branch == Some(b.name.as_str()) {
                    BranchPillKind::Head
                } else if b.is_remote {
                    BranchPillKind::Remote
                } else {
                    BranchPillKind::Local
                };
                let short: String = b.short_oid.chars().take(7).collect();
                refs_by_oid.entry(short).or_default().push(RefTag {
                    name: b.name.clone(),
                    kind,
                    worktree_folder: wt_by_branch.get(b.name.as_str()).cloned(),
                });
            }
        }
        for wt in &self.workbench.worktrees {
            if let Some(branch) = wt.branch.as_ref()
                && !wt.head_oid.is_empty()
            {
                let short: String = wt.head_oid.chars().take(7).collect();
                let entry = refs_by_oid.entry(short).or_default();
                if !entry.iter().any(|r| r.name == *branch) {
                    let folder = (!wt.is_main)
                        .then(|| {
                            wt.path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(ToOwned::to_owned)
                        })
                        .flatten();
                    entry.push(RefTag {
                        name: branch.clone(),
                        kind: if active_branch == Some(branch.as_str()) {
                            BranchPillKind::Head
                        } else {
                            BranchPillKind::Local
                        },
                        worktree_folder: folder,
                    });
                }
            }
        }

        let total_commits = self.workbench.commits.len();
        let filter_q = self.commit_log_filter_query.trim();
        let current_only = self.commit_log_current_branch_only;
        let filtered_indices: Vec<usize> = (0..total_commits)
            .filter(|&i| {
                let c = &self.workbench.commits[i];
                if current_only
                    && let Some(lay) = self.workbench.dag_layout.get(i)
                    && lay.lane != 0
                {
                    return false;
                }
                if !filter_q.is_empty()
                    && !(speed_search_matches(filter_q, &c.summary)
                        || speed_search_matches(filter_q, &c.author)
                        || speed_search_matches(filter_q, &c.oid))
                {
                    return false;
                }
                if !speed_active {
                    return true;
                }
                self.shell.speed_search.matches(&c.summary)
                    || self.shell.speed_search.matches(&c.author)
                    || self.shell.speed_search.matches(&c.oid)
            })
            .collect();
        let matched_count = filtered_indices.len();
        let row_h = self.shell.row_height_px as f32;
        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let p_cloned = p.clone();
        let refs_map = std::rc::Rc::new(refs_by_oid);
        let filtered_rc = std::rc::Rc::new(filtered_indices);

        let list_el = if matched_count == 0 {
            div()
                .flex_1()
                .p(px(16.0))
                .text_size(px(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("commit_log.empty"))
                .into_any_element()
        } else {
            let refs_for_list = std::rc::Rc::clone(&refs_map);
            let idx_for_list = std::rc::Rc::clone(&filtered_rc);
            uniform_list(
                "commit-log-virtual-list",
                matched_count,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    let mut items = Vec::with_capacity(range.len());
                    for vis_idx in range {
                        let commit_idx = idx_for_list[vis_idx];
                        let commit = &this.workbench.commits[commit_idx];
                        let layout = this.workbench.dag_layout.get(commit_idx).cloned();
                        let short_oid: String = commit.oid.chars().take(7).collect();
                        let oid = commit.oid.clone();
                        let selected =
                            this.selected_commit_oid.as_deref() == Some(commit.oid.as_str());
                        let sel_bg = selection_background(selected, pane_active, &p_cloned);
                        let is_head_commit = commit_idx == 0;
                        let row_bg = sel_bg.or_else(|| {
                            (is_head_commit && !selected)
                                .then_some(p_cloned.tokens.current_branch_bg)
                        });
                        let badges = refs_for_list
                            .get(short_oid.as_str())
                            .cloned()
                            .unwrap_or_default();
                        let ranges = if speed_active {
                            this.shell.speed_search.match_ranges(&commit.summary)
                        } else {
                            Vec::new()
                        };
                        let summary_segs = split_highlight_segments(&commit.summary, &ranges);
                        let rel_date = format_relative_time(commit.timestamp, now_ts);
                        let tt = p_cloned.tokens;
                        let is_merge_commit = layout.as_ref().is_some_and(|l| l.is_merge);
                        let summary_fg = if selected {
                            tt.text_primary
                        } else if is_merge_commit {
                            tt.text_secondary
                        } else {
                            tt.text_primary
                        };

                        let summary_el = if ranges.is_empty() {
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(13.0))
                                .text_color(rgb(summary_fg))
                                .child(commit.summary.clone())
                        } else {
                            let mut s = div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(13.0))
                                .text_color(rgb(summary_fg));
                            for (seg, is_match) in summary_segs {
                                s = s.child(
                                    div()
                                        .when(is_match, |el| {
                                            el.rounded(px(2.0))
                                                .bg(rgb(tt.speed_search_match_bg))
                                                .text_color(rgb(tt.text_bright))
                                                .font_weight(FontWeight::SEMIBOLD)
                                        })
                                        .child(seg),
                                );
                            }
                            s
                        };

                        let row = div()
                            .w_full()
                            .h(px(row_h))
                            .px(px(4.0))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("commit-row-{commit_idx}")))
                                    .h(px((row_h - 1.0).max(20.0)))
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .cursor_pointer()
                                    .when_some(row_bg, |el, bg| el.bg(rgb(bg)))
                                    .when(row_bg.is_none(), |el| {
                                        el.hover(move |s| s.bg(rgb(tt.hover_surface)))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.shell.set_active_pane(pane_id);
                                        this.select_commit(oid.clone(), cx);
                                    }))
                                    .when_some(layout, |el, lay| {
                                        el.child(Self::render_dag_graph_cell(
                                            lay, commit_idx, &p_cloned,
                                        ))
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .overflow_hidden()
                                            .children(badges.into_iter().take(2).map(|tag| {
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.0))
                                                    .flex_shrink_0()
                                                    .child(IntBranchPill::new(
                                                        tag.name, tag.kind, &p_cloned,
                                                    ))
                                                    .when_some(tag.worktree_folder, |el, folder| {
                                                        el.child(IntWorktreeBadge::new(
                                                            folder, &p_cloned,
                                                        ))
                                                    })
                                            }))
                                            .child(summary_el),
                                    )
                                    .child(
                                        div()
                                            .w(px(92.0))
                                            .flex_shrink_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(px(12.0))
                                            .text_color(rgb(tt.text_secondary))
                                            .child(commit.author.clone()),
                                    )
                                    .child(
                                        div()
                                            .w(px(40.0))
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(12.0))
                                            .text_color(rgb(tt.text_muted))
                                            .child(rel_date),
                                    )
                                    .child(
                                        div()
                                            .w(px(58.0))
                                            .flex_shrink_0()
                                            .font_family(p_cloned.mono_font.clone())
                                            .text_size(px(12.0))
                                            .text_color(rgb(tt.text_muted))
                                            .child(short_oid),
                                    ),
                            );
                        items.push(row);
                    }
                    items
                }),
            )
            .size_full()
            .into_any_element()
        };

        let in_bottom_dock = self.shell.git_log_placement == GitLogPlacement::BottomDock;
        let grouped_branches = in_bottom_dock.then(|| self.workbench.grouped_branches());
        let active_branch_owned = self.shell.status.active_branch.clone();

        let bottom_branch_rail = grouped_branches.map(|grouped| {
            div()
                .w(px(210.0))
                .h_full()
                .flex_shrink_0()
                .bg(rgb(t.island_bg))
                .border_r_1()
                .border_color(rgb(t.island_border))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("bottom-log-branches-scroll")
                        .flex_1()
                        .min_h_0()
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .h(px(22.0))
                                .px(px(6.0))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(t.text_secondary))
                                .child(icon_svg("icons/ui/chevron-down.svg", 11.0, t.text_muted))
                                .child(translate("branches.local")),
                        )
                        .children(grouped.local.into_iter().enumerate().map(|(idx, b)| {
                            let is_head = active_branch_owned.as_deref() == Some(b.name.as_str());
                            let bname = b.name.clone();
                            IntListRow::new(format!("bot-br-local-{idx}"), p)
                                .height(22)
                                .selected(is_head, pane_active)
                                .leading(icon_svg(
                                    if is_head {
                                        "icons/ui/tag.svg"
                                    } else {
                                        "icons/ui/branch.svg"
                                    },
                                    14.0,
                                    if is_head {
                                        t.ref_head_icon
                                    } else {
                                        t.ref_local_icon
                                    },
                                ))
                                .label(b.name)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_click_branch(bname.clone(), cx);
                                }))
                        }))
                        .when(!grouped.remote.is_empty(), |el| {
                            el.child(
                                div()
                                    .h(px(22.0))
                                    .mt(px(4.0))
                                    .px(px(6.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_secondary))
                                    .child(icon_svg(
                                        "icons/ui/chevron-down.svg",
                                        11.0,
                                        t.text_muted,
                                    ))
                                    .child(translate("branches.remote")),
                            )
                            .children(
                                grouped
                                    .remote
                                    .into_iter()
                                    .take(12)
                                    .enumerate()
                                    .map(|(idx, b)| {
                                        let bname = b.name.clone();
                                        IntListRow::new(format!("bot-br-rem-{idx}"), p)
                                            .height(22)
                                            .leading(icon_svg(
                                                "icons/ui/branch.svg",
                                                13.0,
                                                t.ref_remote_icon,
                                            ))
                                            .label(b.name)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.action_click_branch(bname.clone(), cx);
                                            }))
                                    }),
                            )
                        }),
                )
        });

        let log_column = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(t.island_bg))
            .overflow_hidden()
            // Official IntelliJ Islands Git Log Filter Toolbar (`36px`, aligned with Commit & Diff headers)
            .child(
                div()
                    .h(px(36.0))
                    .w_full()
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.island_border))
                    .flex_shrink_0()
                    .child(
                        div()
                            .w(px(210.0))
                            .h(px(24.0))
                            .px(px(6.0))
                            .rounded(px(5.0))
                            .bg(rgb(t.island_bg))
                            .border_1()
                            .border_color(rgb(t.island_border))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(icon_svg("icons/ui/search.svg", 13.0, t.text_muted))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.commit_log_filter_input)
                                        .appearance(false)
                                        .cleanable(true),
                                ),
                            ),
                    )
                    .child(
                        IntButton::new(
                            "btn-log-branch-filter",
                            if self.commit_log_current_branch_only {
                                translate("commit_log.filter_branch_current")
                            } else {
                                translate("commit_log.filter_branch_all")
                            },
                            p,
                        )
                        .variant(if self.commit_log_current_branch_only {
                            IntButtonVariant::Toggle(true)
                        } else {
                            IntButtonVariant::Ghost
                        })
                        .compact()
                        .icon("icons/ui/branch.svg")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.commit_log_current_branch_only =
                                !this.commit_log_current_branch_only;
                            cx.notify();
                        })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(t.text_muted))
                            .child(format!(
                                "{matched_count} {}",
                                translate("status.commits_loaded")
                            )),
                    )
                    .child(
                        IntIconButton::new("btn-log-refresh", "icons/ui/refresh.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| this.reload_repo(cx))),
                    ),
            )
            // Compact column header (shown in MainCenter mode; ultra-clean direct rows in BottomDock like IntelliJ Islands)
            .when(!in_bottom_dock, |el| {
                el.child(
                    div()
                        .h(px(23.0))
                        .w_full()
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .bg(rgb(t.island_bg))
                        .border_b_1()
                        .border_color(rgb(t.diff_gutter_border))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_muted))
                        .flex_shrink_0()
                        .child(div().flex_1().child(translate("commit_log.column.message")))
                        .child(
                            div()
                                .w(px(92.0))
                                .pl(px(6.0))
                                .flex_shrink_0()
                                .child(translate("commit_log.column.author")),
                        )
                        .child(
                            div()
                                .w(px(40.0))
                                .pl(px(6.0))
                                .flex_shrink_0()
                                .child(translate("commit_log.column.date")),
                        )
                        .child(
                            div()
                                .w(px(58.0))
                                .pl(px(6.0))
                                .flex_shrink_0()
                                .child(translate("commit_log.column.hash")),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().w_full().py(px(3.0)).child(list_el))
            .when(self.has_more_commits, |el| {
                let loading = self.is_loading_more_commits;
                el.child(
                    div()
                        .id("commit-log-load-more")
                        .h(px(26.0))
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(t.island_bg))
                        .border_t_1()
                        .border_color(rgb(t.island_border))
                        .text_size(px(12.0))
                        .text_color(rgb(if loading { t.text_muted } else { t.accent }))
                        .when(!loading, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.load_more_commits(cx);
                                }))
                        })
                        .child(if loading {
                            translate("commit_log.loading_more")
                        } else {
                            translate("commit_log.load_more")
                        }),
                )
            });

        div()
            .id("commit-log-pane")
            .relative()
            .size_full()
            .flex()
            .bg(rgb(t.island_bg))
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .when_some(bottom_branch_rail, |el, rail| el.child(rail))
            .child(log_column)
            .when(speed_active, |el| {
                el.child(
                    IntSpeedSearchBar::new(speed_query, matched_count, total_commits, p).on_clear(
                        cx.listener(|this, _, _, cx| {
                            this.shell.speed_search.clear();
                            cx.notify();
                        }),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_dag_graph_cell(
        layout: DagRowLayout,
        row_index: usize,
        p: &IntUiPalette,
    ) -> impl IntoElement {
        let t = p.tokens;
        let max_lane = layout
            .edges
            .iter()
            .map(|e| e.from_lane.max(e.to_lane))
            .fold(layout.lane, usize::max)
            .min(MAX_RENDER_LANES - 1);
        let width_px = ((max_lane + 1) as f32 * LANE_SPACING_PX) + 12.0;

        div().w(px(width_px)).h_full().flex_shrink_0().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let lane_x = |lane: usize| -> Pixels {
                        bounds.origin.x
                            + px(8.0 + (lane.min(MAX_RENDER_LANES - 1) as f32) * LANE_SPACING_PX)
                    };
                    let top_y = bounds.origin.y;
                    let mid_y = bounds.origin.y + bounds.size.height * 0.5;
                    let bot_y = bounds.origin.y + bounds.size.height;
                    let node_x = lane_x(layout.lane);
                    let node_color = rgb(t.dag_lanes[layout.color_index % t.dag_lanes.len()]);

                    if row_index > 0 {
                        let mut incoming = PathBuilder::stroke(px(1.75));
                        incoming.move_to(point(node_x, top_y));
                        incoming.line_to(point(node_x, mid_y));
                        if let Ok(path) = incoming.build() {
                            window.paint_path(path, node_color);
                        }
                    }

                    for edge in &layout.edges {
                        let from_x = lane_x(edge.from_lane);
                        let to_x = lane_x(edge.to_lane);
                        let edge_color = rgb(t.dag_lanes[edge.color_index % t.dag_lanes.len()]);
                        let mut builder = PathBuilder::stroke(px(1.75));
                        builder.move_to(point(from_x, mid_y));
                        match edge.kind {
                            EdgeKind::Straight => {
                                builder.line_to(point(to_x, bot_y));
                            }
                            EdgeKind::MergeIn | EdgeKind::BranchOut => {
                                let ctrl_a = point(from_x, mid_y + (bot_y - mid_y) * 0.55);
                                let ctrl_b = point(to_x, mid_y + (bot_y - mid_y) * 0.45);
                                builder.cubic_bezier_to(point(to_x, bot_y), ctrl_a, ctrl_b);
                            }
                        }
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, edge_color);
                        }
                    }

                    // Normal commit: solid circle; Merge commit: hollow ring matching IntelliJ Git Log.
                    if layout.is_merge {
                        let outer_r = px(4.75);
                        let inner_r = px(2.5);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(node_x - outer_r, mid_y - outer_r),
                                    size(outer_r * 2.0, outer_r * 2.0),
                                ),
                                node_color,
                            )
                            .corner_radii(Corners::all(outer_r)),
                        );
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(node_x - inner_r, mid_y - inner_r),
                                    size(inner_r * 2.0, inner_r * 2.0),
                                ),
                                rgb(t.editor_bg),
                            )
                            .corner_radii(Corners::all(inner_r)),
                        );
                    } else {
                        let radius = px(3.5);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(node_x - radius, mid_y - radius),
                                    size(radius * 2.0, radius * 2.0),
                                ),
                                node_color,
                            )
                            .corner_radii(Corners::all(radius)),
                        );
                    }
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::format_relative_time;

    #[core::prelude::v1::test]
    fn formats_relative_commit_timestamps_cleanly() {
        let now = 1_700_000_000;
        assert_eq!(format_relative_time(now, now), "now");
        assert_eq!(format_relative_time(now - 60, now), "1m");
        assert_eq!(format_relative_time(now - 7200, now), "2h");
        assert_eq!(format_relative_time(now - 86_400 * 3, now), "3d");
        assert_eq!(format_relative_time(0, now), "");
    }
}
