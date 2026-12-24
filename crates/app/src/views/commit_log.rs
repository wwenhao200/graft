// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{GraftWindow, LogColumn, commit_log_pane_id_for};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::dag::{DagRowLayout, EdgeKind};
use graft_i18n::translate;
use graft_ui_shell::components::{
    BranchPillKind, IconSize, IntBranchPill, IntDropdown, IntDropdownOption, IntIconButton,
    IntLink, IntListRow, IntSpeedSearchBar, IntTextField, IntUiPalette, IntWorktreeBadge,
    icon_svg_sized, selection_background, split_highlight_segments,
};
use graft_ui_shell::keymap::speed_search_matches;
use graft_ui_shell::{GitLogPlacement, OVERLAY_RADIUS_PX};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

const LANE_SPACING_PX: f32 = 14.0;
const MAX_RENDER_LANES: usize = 6;
const MAX_INLINE_REF_PILLS: usize = 2;

#[allow(clippy::too_many_arguments)]
pub(crate) fn format_relative_time_with(
    commit_ts: i64,
    now_ts: i64,
    now_label: &str,
    min_suffix: &str,
    hour_suffix: &str,
    day_suffix: &str,
    month_suffix: &str,
    year_suffix: &str,
) -> String {
    if commit_ts <= 0 {
        return String::new();
    }
    let delta = now_ts.saturating_sub(commit_ts).max(0);
    if delta < 60 {
        now_label.to_string()
    } else if delta < 3600 {
        format!("{}{min_suffix}", delta / 60)
    } else if delta < 86_400 {
        format!("{}{hour_suffix}", delta / 3600)
    } else if delta < 86_400 * 30 {
        format!("{}{day_suffix}", delta / 86_400)
    } else if delta < 86_400 * 365 {
        format!("{}{month_suffix}", delta / (86_400 * 30))
    } else {
        format!("{}{year_suffix}", delta / (86_400 * 365))
    }
}

pub(crate) fn format_relative_time(commit_ts: i64, now_ts: i64) -> String {
    format_relative_time_with(
        commit_ts,
        now_ts,
        &translate("time.now"),
        &translate("time.min_suffix"),
        &translate("time.hour_suffix"),
        &translate("time.day_suffix"),
        &translate("time.month_suffix"),
        &translate("time.year_suffix"),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefTag {
    pub name: String,
    pub kind: BranchPillKind,
    pub worktree_folder: Option<String>,
}

fn ref_priority(kind: BranchPillKind) -> u8 {
    match kind {
        BranchPillKind::Head => 0,
        BranchPillKind::Local => 1,
        BranchPillKind::Remote => 2,
    }
}

/// Sort refs by IntelliJ priority (`HEAD -> Local -> Remote`, then name) and partition into
/// `(inline_pills, overflow_pills)` capped at `max_inline`.
pub(crate) fn partition_ref_pills(
    mut tags: Vec<RefTag>,
    max_inline: usize,
) -> (Vec<RefTag>, Vec<RefTag>) {
    tags.sort_by(|a, b| {
        ref_priority(a.kind)
            .cmp(&ref_priority(b.kind))
            .then_with(|| a.name.cmp(&b.name))
    });
    if tags.len() <= max_inline {
        (tags, Vec::new())
    } else {
        let overflow = tags.split_off(max_inline);
        (tags, overflow)
    }
}

impl GraftWindow {
    fn distinct_commit_authors(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut authors = Vec::new();
        for c in &self.workbench.commits {
            let trimmed = c.author.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                authors.push(trimmed.to_string());
                if authors.len() >= 16 {
                    break;
                }
            }
        }
        authors
    }

    pub(crate) fn render_commit_log(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = commit_log_pane_id_for(self.shell.git_log_placement);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let speed_query = self.shell.speed_search.query.clone();

        let author_col_px = self.state.log_col_author_px as f32;
        let date_col_px = self.state.log_col_date_px as f32;
        let hash_col_px = self.state.log_col_hash_px as f32;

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
        let author_filter = self.commit_log_author_filter.as_deref();
        let has_active_filters = !filter_q.is_empty() || current_only || author_filter.is_some();

        let filtered_indices: Vec<usize> = (0..total_commits)
            .filter(|&i| {
                let c = &self.workbench.commits[i];
                if current_only
                    && let Some(lay) = self.workbench.dag_layout.get(i)
                    && lay.lane != 0
                {
                    return false;
                }
                if let Some(author) = author_filter
                    && !c.author.eq_ignore_ascii_case(author)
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

        let overflow_popover_refs: Option<(String, Vec<RefTag>)> =
            self.log_ref_overflow_oid.as_ref().and_then(|oid| {
                let short: String = oid.chars().take(7).collect();
                refs_map.get(short.as_str()).map(|tags| {
                    let (mut inline, overflow) =
                        partition_ref_pills(tags.clone(), MAX_INLINE_REF_PILLS);
                    inline.extend(overflow);
                    (short, inline)
                })
            });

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
                        let overflow_oid = commit.oid.clone();
                        let selected =
                            this.selected_commit_oid.as_deref() == Some(commit.oid.as_str());
                        let sel_bg = selection_background(selected, pane_active, &p_cloned);
                        let is_head_commit = commit_idx == 0;
                        let row_bg = sel_bg.or_else(|| {
                            (is_head_commit && !selected)
                                .then_some(p_cloned.tokens.current_branch_bg)
                        });
                        let raw_badges = refs_for_list
                            .get(short_oid.as_str())
                            .cloned()
                            .unwrap_or_default();
                        let has_wt_badge = raw_badges.iter().any(|b| b.worktree_folder.is_some());
                        let max_inline = if has_wt_badge && raw_badges.len() > 1 {
                            1
                        } else {
                            MAX_INLINE_REF_PILLS
                        };
                        let (inline_badges, overflow_badges) =
                            partition_ref_pills(raw_badges, max_inline);
                        let overflow_count = overflow_badges.len();
                        let ranges = if speed_active {
                            this.shell.speed_search.match_ranges(&commit.summary)
                        } else {
                            Vec::new()
                        };
                        let summary_segs = split_highlight_segments(&commit.summary, &ranges);
                        let rel_date = format_relative_time(commit.timestamp, now_ts);
                        let tt = p_cloned.tokens;
                        let halo_bg = row_bg.unwrap_or(tt.island_bg);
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
                                            el.rounded(px(3.0))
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
                                        this.log_branch_menu_open = false;
                                        this.log_author_menu_open = false;
                                        this.log_ref_overflow_oid = None;
                                        this.context_menu = None;
                                        this.select_commit(oid.clone(), cx);
                                    }))
                                    .on_mouse_down(MouseButton::Right, {
                                        let ctx_oid = commit.oid.clone();
                                        let ctx_short = short_oid.clone();
                                        let ctx_summary = commit.summary.clone();
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.shell.set_active_pane(pane_id);
                                            this.select_commit(ctx_oid.clone(), cx);
                                            this.open_context_menu(
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                crate::workbench::ContextMenuTarget::Commit {
                                                    oid: ctx_oid.clone(),
                                                    short_oid: ctx_short.clone(),
                                                    summary: ctx_summary.clone(),
                                                },
                                                cx,
                                            );
                                        })
                                    })
                                    .when_some(layout, |el, lay| {
                                        el.child(Self::render_dag_graph_cell(
                                            lay, commit_idx, halo_bg, &p_cloned,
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
                                            .children(inline_badges.into_iter().map(|tag| {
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
                                            .when(overflow_count > 0, |el| {
                                                el.child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "ref-overflow-{commit_idx}"
                                                        )))
                                                        .h(px(18.0))
                                                        .px(px(5.0))
                                                        .rounded(px(4.0))
                                                        .bg(rgb(tt.ref_pill_bg))
                                                        .border_1()
                                                        .border_color(rgb(tt.ref_pill_border))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_shrink_0()
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(tt.text_secondary))
                                                        .cursor_pointer()
                                                        .hover(move |s| {
                                                            s.bg(rgb(tt.hover_surface))
                                                                .text_color(rgb(tt.text_primary))
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.log_branch_menu_open = false;
                                                                this.log_author_menu_open = false;
                                                                if this
                                                                    .log_ref_overflow_oid
                                                                    .as_deref()
                                                                    == Some(overflow_oid.as_str())
                                                                {
                                                                    this.log_ref_overflow_oid =
                                                                        None;
                                                                } else {
                                                                    this.log_ref_overflow_oid =
                                                                        Some(overflow_oid.clone());
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(format!("+{overflow_count}")),
                                                )
                                            })
                                            .child(summary_el),
                                    )
                                    .child(
                                        div()
                                            .w(px(author_col_px + 6.0))
                                            .pl(px(10.0))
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
                                            .w(px(date_col_px + 6.0))
                                            .pl(px(10.0))
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(12.0))
                                            .text_color(rgb(tt.text_muted))
                                            .child(rel_date),
                                    )
                                    .child(
                                        div()
                                            .w(px(hash_col_px + 6.0))
                                            .pl(px(10.0))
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
        let author_options = if self.log_author_menu_open {
            self.distinct_commit_authors()
        } else {
            Vec::new()
        };

        let branch_filter_label = if self.commit_log_current_branch_only {
            translate("commit_log.filter_branch_current")
        } else {
            translate("commit_log.filter_branch_all")
        };
        let author_filter_label = match &self.commit_log_author_filter {
            Some(name) => name.clone(),
            None => translate("commit_log.filter_author_all"),
        };

        let bottom_branch_rail =
            grouped_branches.map(|grouped| {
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
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_secondary))
                                    .child(icon_svg_sized(
                                        "icons/ui/chevron-down.svg",
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(translate("branches.local")),
                            )
                            .children(grouped.local.into_iter().enumerate().map(|(idx, b)| {
                                let is_head =
                                    active_branch_owned.as_deref() == Some(b.name.as_str());
                                let bname = b.name.clone();
                                IntListRow::new(format!("bot-br-local-{idx}"), p)
                                    .height(22)
                                    .selected(is_head, pane_active)
                                    .leading(icon_svg_sized(
                                        if is_head {
                                            "icons/ui/head.svg"
                                        } else {
                                            "icons/ui/branch.svg"
                                        },
                                        IconSize::Sm,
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
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(t.text_secondary))
                                        .child(icon_svg_sized(
                                            "icons/ui/chevron-down.svg",
                                            IconSize::Xs,
                                            t.text_muted,
                                        ))
                                        .child(translate("branches.remote")),
                                )
                                .children(
                                    grouped.remote.into_iter().take(12).enumerate().map(
                                        |(idx, b)| {
                                            let bname = b.name.clone();
                                            IntListRow::new(format!("bot-br-rem-{idx}"), p)
                                                .height(22)
                                                .leading(icon_svg_sized(
                                                    "icons/ui/remote-branch.svg",
                                                    IconSize::Sm,
                                                    t.ref_remote_icon,
                                                ))
                                                .label(b.name)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_click_branch(bname.clone(), cx);
                                                }))
                                        },
                                    ),
                                )
                            }),
                    )
            });

        let dragging_col = self.log_col_drag.map(|(c, _, _)| c);
        let log_filter_focused = self
            .commit_log_filter_input
            .focus_handle(cx)
            .is_focused(window);
        let col_resize_grip = |id: &'static str, col: LogColumn, cx: &mut Context<Self>| {
            let is_dragging = dragging_col == Some(col);
            div()
                .id(id)
                .w(px(6.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_col_resize()
                .when(is_dragging, |el| el.bg(rgb(t.selected_active)))
                .when(!is_dragging, |el| {
                    el.hover(move |s| s.bg(rgb(t.hover_surface)))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.start_log_column_drag(col, f32::from(ev.position.x), cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.reset_log_column_width(col, cx);
                    }),
                )
                .child(
                    div()
                        .w(px(if is_dragging { 2.0 } else { 1.0 }))
                        .h(px(12.0))
                        .bg(rgb(if is_dragging {
                            t.accent
                        } else {
                            t.hairline_border
                        })),
                )
        };

        let log_column = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(t.island_bg))
            .overflow_hidden()
            // Official IntelliJ Islands Git Log Filter Toolbar (`36px`, IntTextField + Branch/Author Dropdowns)
            .child(
                div()
                    .h(px(36.0))
                    .w_full()
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.island_border))
                    .flex_shrink_0()
                    .child(
                        div().w(px(220.0)).flex_shrink_0().child(
                            IntTextField::new("log-filter-field", p)
                                .focused(log_filter_focused)
                                .compact()
                                .leading_icon("icons/ui/search.svg")
                                .clearable(
                                    !self.commit_log_filter_query.is_empty(),
                                    cx.listener(|this, _, window, cx| {
                                        this.commit_log_filter_query.clear();
                                        this.commit_log_filter_input.update(cx, |inp, cx| {
                                            inp.set_value("", window, cx);
                                        });
                                        cx.notify();
                                    }),
                                )
                                .child(Input::new(&self.commit_log_filter_input).appearance(false)),
                        ),
                    )
                    .child(
                        IntDropdown::new("dd-log-branch", branch_filter_label, p)
                            .compact()
                            .open(self.log_branch_menu_open)
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.log_branch_menu_open = !this.log_branch_menu_open;
                                this.log_author_menu_open = false;
                                this.log_ref_overflow_oid = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        IntDropdown::new("dd-log-author", author_filter_label, p)
                            .compact()
                            .open(self.log_author_menu_open)
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.log_author_menu_open = !this.log_author_menu_open;
                                this.log_branch_menu_open = false;
                                this.log_ref_overflow_oid = None;
                                cx.notify();
                            })),
                    )
                    .when(has_active_filters, |el| {
                        el.child(
                            IntLink::new(
                                "btn-log-clear-filters",
                                translate("commit_log.clear_filters"),
                                p,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter_query.clear();
                                    this.commit_log_current_branch_only = false;
                                    this.commit_log_author_filter = None;
                                    this.log_branch_menu_open = false;
                                    this.log_author_menu_open = false;
                                    this.commit_log_filter_input.update(cx, |inp, cx| {
                                        inp.set_value("", window, cx);
                                    });
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(t.text_muted))
                            .whitespace_nowrap()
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
            // Compact resizable column header (MainCenter mode; synced with persisted `AppState` column widths)
            .when(!in_bottom_dock, |el| {
                el.child(
                    div()
                        .h(px(24.0))
                        .w_full()
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .bg(rgb(t.island_bg))
                        .border_b_1()
                        .border_color(rgb(t.diff_gutter_border))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_muted))
                        .flex_shrink_0()
                        .child(div().flex_1().child(translate("commit_log.column.message")))
                        .child(col_resize_grip("grip-col-author", LogColumn::Author, cx))
                        .child(
                            div()
                                .w(px(author_col_px))
                                .pl(px(4.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(translate("commit_log.column.author")),
                        )
                        .child(col_resize_grip("grip-col-date", LogColumn::Date, cx))
                        .child(
                            div()
                                .w(px(date_col_px))
                                .pl(px(4.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(translate("commit_log.column.date")),
                        )
                        .child(col_resize_grip("grip-col-hash", LogColumn::Hash, cx))
                        .child(
                            div()
                                .w(px(hash_col_px))
                                .pl(px(4.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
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
            })
            // Floating Branch filter dropdown menu
            .when(self.log_branch_menu_open, |el| {
                let opt_all = IntDropdownOption::new(
                    "opt-log-br-all",
                    translate("commit_log.filter_branch_all"),
                    !self.commit_log_current_branch_only,
                );
                let opt_cur = IntDropdownOption::new(
                    "opt-log-br-cur",
                    translate("commit_log.filter_branch_current"),
                    self.commit_log_current_branch_only,
                );
                el.child(
                    div()
                        .id("log-branch-dropdown-menu")
                        .absolute()
                        .top(px(36.0))
                        .left(px(234.0))
                        .w(px(180.0))
                        .p(px(4.0))
                        .rounded(px(OVERLAY_RADIUS_PX as f32))
                        .bg(rgb(t.popover_surface))
                        .border_1()
                        .border_color(rgb(t.popup_border))
                        .shadow(p.overlay_shadow())
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(IntDropdown::option_row(
                            &opt_all,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.commit_log_current_branch_only = false;
                                this.log_branch_menu_open = false;
                                cx.notify();
                            }),
                        ))
                        .child(IntDropdown::option_row(
                            &opt_cur,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.commit_log_current_branch_only = true;
                                this.log_branch_menu_open = false;
                                cx.notify();
                            }),
                        )),
                )
            })
            // Floating Author filter dropdown menu
            .when(self.log_author_menu_open, |el| {
                let opt_all = IntDropdownOption::new(
                    "opt-log-auth-all",
                    translate("commit_log.filter_author_all"),
                    self.commit_log_author_filter.is_none(),
                );
                el.child(
                    div()
                        .id("log-author-dropdown-menu")
                        .absolute()
                        .top(px(36.0))
                        .left(px(340.0))
                        .w(px(210.0))
                        .max_h(px(240.0))
                        .p(px(4.0))
                        .rounded(px(OVERLAY_RADIUS_PX as f32))
                        .bg(rgb(t.popover_surface))
                        .border_1()
                        .border_color(rgb(t.popup_border))
                        .shadow(p.overlay_shadow())
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .overflow_y_scroll()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(IntDropdown::option_row(
                            &opt_all,
                            p,
                            cx.listener(|this, _, _, cx| {
                                this.commit_log_author_filter = None;
                                this.log_author_menu_open = false;
                                cx.notify();
                            }),
                        ))
                        .children(author_options.into_iter().enumerate().map(|(i, author)| {
                            let selected = self
                                .commit_log_author_filter
                                .as_deref()
                                .is_some_and(|a| a.eq_ignore_ascii_case(&author));
                            let opt = IntDropdownOption::new(
                                format!("opt-log-auth-{i}"),
                                author.clone(),
                                selected,
                            );
                            let chosen = author;
                            IntDropdown::option_row(
                                &opt,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.commit_log_author_filter = Some(chosen.clone());
                                    this.log_author_menu_open = false;
                                    cx.notify();
                                }),
                            )
                        })),
                )
            })
            // Floating `+N` Ref Overflow Popover
            .when_some(overflow_popover_refs, |el, (short_oid, tags)| {
                el.child(
                    div()
                        .id("log-ref-overflow-popover")
                        .absolute()
                        .top(px(44.0))
                        .left(px(28.0))
                        .w(px(260.0))
                        .max_h(px(240.0))
                        .p(px(6.0))
                        .rounded(px(OVERLAY_RADIUS_PX as f32))
                        .bg(rgb(t.popover_surface))
                        .border_1()
                        .border_color(rgb(t.popup_border))
                        .shadow(p.overlay_shadow())
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .overflow_y_scroll()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.text_secondary))
                                        .child(format!(
                                            "{} ({short_oid})",
                                            translate("commit_log.refs_title")
                                        )),
                                )
                                .child(
                                    IntIconButton::new(
                                        "btn-close-ref-popover",
                                        "icons/ui/close.svg",
                                        p,
                                    )
                                    .compact()
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.log_ref_overflow_oid = None;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .children(tags.into_iter().enumerate().map(|(i, tag)| {
                            let bname = tag.name.clone();
                            IntListRow::new(format!("overflow-ref-row-{i}"), p)
                                .height(24)
                                .leading(IntBranchPill::new(tag.name, tag.kind, p))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.log_ref_overflow_oid = None;
                                    this.action_click_branch(bname.clone(), cx);
                                }))
                        })),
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
                this.log_branch_menu_open = false;
                this.log_author_menu_open = false;
                this.log_ref_overflow_oid = None;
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
        halo_bg: u32,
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

                    // Normal commit: 1.5px cutout halo + solid circle; Merge commit: cutout halo + hollow ring.
                    let halo_r = if layout.is_merge { px(6.25) } else { px(5.0) };
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(node_x - halo_r, mid_y - halo_r),
                                size(halo_r * 2.0, halo_r * 2.0),
                            ),
                            rgb(halo_bg),
                        )
                        .corner_radii(Corners::all(halo_r)),
                    );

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
                                rgb(halo_bg),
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
    use super::{RefTag, format_relative_time_with, partition_ref_pills};
    use graft_ui_shell::components::BranchPillKind;

    #[core::prelude::v1::test]
    fn formats_relative_commit_timestamps_cleanly() {
        let now = 1_700_000_000;
        let en = |ts| format_relative_time_with(ts, now, "now", "m", "h", "d", "mo", "y");
        assert_eq!(en(now), "now");
        assert_eq!(en(now - 60), "1m");
        assert_eq!(en(now - 7200), "2h");
        assert_eq!(en(now - 86_400 * 3), "3d");
        assert_eq!(en(0), "");
        let zh =
            |ts| format_relative_time_with(ts, now, "刚刚", "分钟", "小时", "天", "个月", "年");
        assert_eq!(zh(now), "刚刚");
        assert_eq!(zh(now - 7200), "2小时");
    }

    #[core::prelude::v1::test]
    fn partitions_ref_pills_by_head_local_remote_priority_and_overflow() {
        let tags = vec![
            RefTag {
                name: "origin/main".into(),
                kind: BranchPillKind::Remote,
                worktree_folder: None,
            },
            RefTag {
                name: "feat/ui".into(),
                kind: BranchPillKind::Local,
                worktree_folder: None,
            },
            RefTag {
                name: "main".into(),
                kind: BranchPillKind::Head,
                worktree_folder: None,
            },
            RefTag {
                name: "release/1.0".into(),
                kind: BranchPillKind::Local,
                worktree_folder: None,
            },
        ];
        let (inline, overflow) = partition_ref_pills(tags, 2);
        assert_eq!(inline.len(), 2);
        assert_eq!(inline[0].name, "main");
        assert_eq!(inline[1].name, "feat/ui");
        assert_eq!(overflow.len(), 2);
        assert_eq!(overflow[0].name, "release/1.0");
        assert_eq!(overflow[1].name, "origin/main");
    }
}
