// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{ContextMenuTarget, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::pool::BranchInfo;
use graft_git_core::worktree::find_branch_occupant;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IconSize, IntButton, IntButtonVariant, IntIconButton, IntPanelHeader, IntTextField,
    IntUiPalette, IntWorktreeBadge, ScrollableElement,
};
use graft_ui_shell::keymap::speed_search_matches;
use graft_ui_shell::{ActivePane, ToolPanel};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

/// Return byte ranges in `candidate` matched by `query` (prefers contiguous
/// case-insensitive substring match; falls back to ordered subsequence match
/// matching IntelliJ IDEA's Branches tree search highlighting).
fn compute_match_ranges(candidate: &str, query: &str) -> Vec<Range<usize>> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let lower_cand = candidate.to_lowercase();
    let lower_q = q.to_lowercase();
    if lower_cand.len() == candidate.len()
        && let Some(pos) = lower_cand.find(&lower_q)
    {
        return std::iter::once(pos..(pos + lower_q.len())).collect();
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut q_chars = lower_q.chars().peekable();
    for (byte_idx, ch) in candidate.char_indices() {
        let Some(&target) = q_chars.peek() else {
            break;
        };
        if ch.to_lowercase().next() == Some(target) {
            let end = byte_idx + ch.len_utf8();
            if let Some(last) = ranges.last_mut()
                && last.end == byte_idx
            {
                last.end = end;
            } else {
                ranges.push(byte_idx..end);
            }
            q_chars.next();
        }
    }
    if q_chars.peek().is_none() {
        ranges
    } else {
        Vec::new()
    }
}

fn render_highlighted_text(
    text: &str,
    query: &str,
    weight: Option<FontWeight>,
    p: &IntUiPalette,
) -> AnyElement {
    let t = p.tokens;
    let ranges = compute_match_ranges(text, query);
    if ranges.is_empty() {
        return div()
            .text_size(p.font(12.0))
            .text_color(rgb(t.text_primary))
            .when_some(weight, |el, w| el.font_weight(w))
            .whitespace_nowrap()
            .child(text.to_string())
            .into_any_element();
    }
    let match_fg = if t.editor_bg < 0x808080 {
        t.editor_bg
    } else {
        t.text_primary
    };
    let mut row = div()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .text_size(p.font(12.0))
        .text_color(rgb(t.text_primary))
        .when_some(weight, |el, w| el.font_weight(w));
    let mut cursor = 0usize;
    for r in ranges {
        let start = r.start.min(text.len());
        let end = r.end.min(text.len());
        if start > cursor && text.is_char_boundary(cursor) && text.is_char_boundary(start) {
            row = row.child(text[cursor..start].to_string());
        }
        if end > start && text.is_char_boundary(start) && text.is_char_boundary(end) {
            row = row.child(
                div()
                    .rounded(p.s(2.0))
                    .bg(rgb(t.warning))
                    .text_color(rgb(match_fg))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text[start..end].to_string()),
            );
        }
        cursor = end;
    }
    if cursor < text.len() && text.is_char_boundary(cursor) {
        row = row.child(text[cursor..].to_string());
    }
    row.into_any_element()
}

#[derive(Default)]
struct BranchTreeNode<'a> {
    dirs: BTreeMap<String, BranchTreeNode<'a>>,
    leaves: Vec<(String, &'a BranchInfo)>,
}

impl<'a> BranchTreeNode<'a> {
    fn insert(&mut self, branch: &'a BranchInfo) {
        let parts: Vec<&str> = branch.name.split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return;
        }
        let mut cursor = self;
        for dir in &parts[..parts.len() - 1] {
            cursor = cursor.dirs.entry((*dir).to_string()).or_default();
        }
        cursor
            .leaves
            .push((parts[parts.len() - 1].to_string(), branch));
    }
}

enum BranchTreeRow<'a> {
    Folder {
        key: String,
        label: String,
        depth: usize,
        expanded: bool,
    },
    Leaf {
        label: String,
        branch: &'a BranchInfo,
        depth: usize,
        is_head: bool,
    },
}

fn build_branch_tree<'a>(branches: &[&'a BranchInfo]) -> BranchTreeNode<'a> {
    let mut root = BranchTreeNode::default();
    for &b in branches {
        root.insert(b);
    }
    root
}

#[allow(clippy::too_many_arguments)]
fn flatten_branch_rows<'a>(
    branches: &[&'a BranchInfo],
    prefix: &str,
    collapsed: &HashSet<String>,
    favorites: &HashSet<String>,
    group_by_dir: bool,
    force_expand: bool,
    active_branch: Option<&str>,
    out: &mut Vec<BranchTreeRow<'a>>,
) {
    if !group_by_dir {
        // Flat mode (IntelliJ IDEA "Group by Directory" toggled off):
        // Pin HEAD first, then Favorites alphabetically, then remaining branches alphabetically.
        let mut pinned_head_name: Option<&str> = None;
        if let Some(head) = active_branch
            && let Some(&branch) = branches.iter().find(|b| b.name == head)
        {
            pinned_head_name = Some(branch.name.as_str());
            out.push(BranchTreeRow::Leaf {
                label: branch.name.clone(),
                branch,
                depth: 1,
                is_head: true,
            });
        }

        let mut fav_list: Vec<&'a BranchInfo> = branches
            .iter()
            .copied()
            .filter(|b| Some(b.name.as_str()) != pinned_head_name && favorites.contains(&b.name))
            .collect();
        fav_list.sort_by(|a, b| a.name.cmp(&b.name));
        for branch in fav_list {
            out.push(BranchTreeRow::Leaf {
                label: branch.name.clone(),
                branch,
                depth: 1,
                is_head: false,
            });
        }

        let mut rest: Vec<&'a BranchInfo> = branches
            .iter()
            .copied()
            .filter(|b| Some(b.name.as_str()) != pinned_head_name && !favorites.contains(&b.name))
            .collect();
        rest.sort_by(|a, b| a.name.cmp(&b.name));
        for branch in rest {
            out.push(BranchTreeRow::Leaf {
                label: branch.name.clone(),
                branch,
                depth: 1,
                is_head: false,
            });
        }
        return;
    }

    let tree = build_branch_tree(branches);
    flatten_branch_tree(
        &tree,
        prefix,
        1,
        collapsed,
        favorites,
        force_expand,
        active_branch,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn flatten_branch_tree<'a>(
    node: &BranchTreeNode<'a>,
    prefix: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    favorites: &HashSet<String>,
    force_expand: bool,
    active_branch: Option<&str>,
    out: &mut Vec<BranchTreeRow<'a>>,
) {
    // Pin the active HEAD branch at the top of Local root (matching IntelliJ IDEA)
    let mut pinned_names: HashSet<&str> = HashSet::new();
    if depth == 1
        && let Some(head) = active_branch
        && let Some((label, branch)) = node.leaves.iter().find(|(_, b)| b.name == head)
    {
        pinned_names.insert(branch.name.as_str());
        out.push(BranchTreeRow::Leaf {
            label: label.clone(),
            branch,
            depth,
            is_head: true,
        });
    }

    // Pin root-level favorite branches right after HEAD (IntelliJ IDEA style)
    let mut fav_leaves: Vec<&(String, &'a BranchInfo)> = node
        .leaves
        .iter()
        .filter(|(_, b)| !pinned_names.contains(b.name.as_str()) && favorites.contains(&b.name))
        .collect();
    fav_leaves.sort_by(|(la, _), (lb, _)| la.cmp(lb));
    for (label, branch) in fav_leaves {
        pinned_names.insert(branch.name.as_str());
        out.push(BranchTreeRow::Leaf {
            label: label.clone(),
            branch,
            depth,
            is_head: false,
        });
    }

    // Folders alphabetically
    for (dir_name, child) in &node.dirs {
        let key = format!("{prefix}/{dir_name}");
        let expanded = force_expand || !collapsed.contains(&key);
        out.push(BranchTreeRow::Folder {
            key: key.clone(),
            label: dir_name.clone(),
            depth,
            expanded,
        });
        if expanded {
            flatten_branch_tree(
                child,
                &key,
                depth + 1,
                collapsed,
                favorites,
                force_expand,
                active_branch,
                out,
            );
        }
    }

    // Remaining leaf branches alphabetically
    let mut leaves: Vec<&(String, &'a BranchInfo)> = node
        .leaves
        .iter()
        .filter(|(_, b)| !pinned_names.contains(b.name.as_str()))
        .collect();
    leaves.sort_by(|(la, _), (lb, _)| la.cmp(lb));
    for (label, branch) in leaves {
        let is_head = active_branch == Some(branch.name.as_str());
        out.push(BranchTreeRow::Leaf {
            label: label.clone(),
            branch,
            depth,
            is_head,
        });
    }
}

impl GraftWindow {
    pub(crate) fn render_branches_panel(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Branches);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let inline_query = self.branches_search_query.trim();
        let has_inline_query = !inline_query.is_empty();
        let active_query: String = if has_inline_query {
            inline_query.to_string()
        } else if speed_active {
            self.shell.speed_search.query.trim().to_string()
        } else {
            String::new()
        };
        let filter_active = !active_query.is_empty();
        let active_branch = self.shell.status.active_branch.as_deref();
        let active_wt_path = self.workbench.active_worktree().map(|w| w.path.as_path());
        let grouped = self.workbench.grouped_branches();
        let row_h = p.s(self.shell.row_height_px as f32);

        let matches_query = |candidate: &str| -> bool {
            let inline_ok = !has_inline_query || speed_search_matches(inline_query, candidate);
            let speed_ok = !speed_active || self.shell.speed_search.matches(candidate);
            inline_ok && speed_ok
        };

        let only_favorites = self.branches_only_favorites;
        let local_filtered: Vec<&BranchInfo> = grouped
            .local
            .iter()
            .filter(|b| {
                (!only_favorites
                    || active_branch == Some(b.name.as_str())
                    || self.is_branch_favorite(&b.name))
                    && matches_query(&b.name)
            })
            .collect();
        let remote_filtered: Vec<&BranchInfo> = grouped
            .remote
            .iter()
            .filter(|b| {
                (!only_favorites || self.is_branch_favorite(&b.name)) && matches_query(&b.name)
            })
            .collect();
        let tags_filtered: Vec<&String> =
            self.tags.iter().filter(|tag| matches_query(tag)).collect();
        let deletable_branch: Option<(String, bool)> = self
            .branches_selected_branch
            .as_deref()
            .and_then(|sel| self.workbench.branches.iter().find(|b| b.name == sel))
            .filter(|b| b.is_remote || active_branch != Some(b.name.as_str()))
            .map(|b| (b.name.clone(), b.is_remote));

        let mut local_rows = Vec::new();
        if self.local_branches_expanded || filter_active {
            flatten_branch_rows(
                &local_filtered,
                "local",
                &self.collapsed_branch_dirs,
                &self.favorite_branches,
                self.branches_group_by_directory,
                filter_active,
                active_branch,
                &mut local_rows,
            );
        }

        let mut remote_rows = Vec::new();
        if self.remote_branches_expanded || filter_active {
            flatten_branch_rows(
                &remote_filtered,
                "remote",
                &self.collapsed_branch_dirs,
                &self.favorite_branches,
                self.branches_group_by_directory,
                filter_active,
                None,
                &mut remote_rows,
            );
        }

        let head_filter_selected = self.branches_head_selected;
        let sel_bg = if pane_active {
            rgb(t.selected_active)
        } else {
            rgb(t.selected_inactive)
        };

        div()
            .id("branches-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .child(IntPanelHeader::new(translate("panel.branches"), p).active(pane_active))
            // Compact horizontal action toolbar directly below the panel header (no extra side rail)
            .child(
                div()
                    .w_full()
                    .h(p.s(28.0))
                    .px(p.s(6.0))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .gap(p.s(2.0))
                    .child(
                        IntIconButton::new("btn-branches-new", "icons/ui/plus.svg", p)
                            .compact()
                            .tooltip(translate("branches.action.new_branch"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::NewBranch {
                                        start_point: None,
                                    },
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-branches-fetch", "icons/ui/fetch.svg", p)
                            .compact()
                            .tooltip(translate("branches.action.fetch"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.action_fetch(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-branches-delete", "icons/ui/trash.svg", p)
                            .compact()
                            .disabled(deletable_branch.is_none())
                            .tooltip(translate("branches.action.delete_selected"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some((name, is_remote)) = deletable_branch.clone() {
                                    if !is_remote {
                                        this.pending_confirm =
                                            Some(crate::workbench::PendingConfirm::DeleteBranch {
                                                name,
                                            });
                                        cx.notify();
                                    } else if let Some((remote, branch)) = name.split_once('/') {
                                        this.pending_confirm = Some(
                                            crate::workbench::PendingConfirm::DeleteRemoteBranch {
                                                remote: remote.to_string(),
                                                branch: branch.to_string(),
                                                full_name: name,
                                            },
                                        );
                                        cx.notify();
                                    }
                                }
                            })),
                    )
                    .child(
                        div()
                            .w(px(1.0))
                            .h(p.s(14.0))
                            .mx(p.s(2.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        IntIconButton::new("btn-branches-group-dir", "icons/ui/folder.svg", p)
                            .compact()
                            .active(self.branches_group_by_directory)
                            .tooltip(translate("branches.action.group_by_dir"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.branches_group_by_directory =
                                    !this.branches_group_by_directory;
                                cx.notify();
                            })),
                    )
                    .child(
                        IntIconButton::new(
                            "btn-branches-expand-all",
                            "icons/ui/expand-all.svg",
                            p,
                        )
                        .compact()
                        .tooltip(translate("branches.action.expand_all"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.expand_all_branch_dirs(cx);
                        })),
                    )
                    .child(
                        IntIconButton::new(
                            "btn-branches-collapse-all",
                            "icons/ui/collapse-all.svg",
                            p,
                        )
                        .compact()
                        .tooltip(translate("branches.action.collapse_all"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.collapse_all_branch_dirs(cx);
                        })),
                    )
                    .child(
                        div()
                            .id("btn-branches-only-favorites")
                            .w(p.s(22.0))
                            .h(p.s(22.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(p.font(13.0))
                            .text_color(rgb(if only_favorites {
                                t.ref_head_icon
                            } else {
                                t.text_muted
                            }))
                            .when(only_favorites, |el| el.bg(rgb(t.selected_inactive)))
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.branches_only_favorites = !this.branches_only_favorites;
                                cx.notify();
                            }))
                            .child(if only_favorites { "★" } else { "☆" }),
                    )
                    .child(div().flex_1())
                    .child(
                        IntIconButton::new("btn-branches-manage-remotes", "icons/ui/globe.svg", p)
                            .compact()
                            .tooltip(translate("branches.action.manage_remotes"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_remotes_modal(window, cx);
                            })),
                    ),
            )
            // Full-width main column: inline search field + branch tree
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                            // Always-visible IntelliJ IDEA "Branch or tag" inline search bar with built-in × clear
                            .child({
                                let search_focused =
                                    self.branches_search_input.focus_handle(cx).is_focused(window);
                                div()
                                    .px(p.s(6.0))
                                    .py(p.s(5.0))
                                    .flex_shrink_0()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.shell.set_active_pane(pane_id);
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        IntTextField::new("branches-inline-search", p)
                                            .compact()
                                            .focused(search_focused)
                                            .leading_icon("icons/ui/search.svg")
                                            .clearable(
                                                filter_active,
                                                cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.branches_search_query.clear();
                                                    this.branches_search_input.update(
                                                        cx,
                                                        |input, cx| {
                                                            input.set_value("", window, cx);
                                                        },
                                                    );
                                                    this.shell.speed_search.clear();
                                                    cx.notify();
                                                }),
                                            )
                                            .input(&self.branches_search_input),
                                    )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("branches-list-scroll")
                                            .size_full()
                                            .px(p.s(4.0))
                                            .pb(p.s(4.0))
                                            .flex()
                                            .flex_col()
                                            .gap(p.s(1.0))
                            // Top entry: HEAD (Current Branch) — plain text, no icon (IDEA style)
                            .child(
                                div()
                                    .id("branches-head-current")
                                    .w_full()
                                    .h(row_h)
                                    .pl(p.s(24.0))
                                    .pr(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .when(head_filter_selected, |s| s.bg(sel_bg))
                                    .hover(move |s| {
                                        if head_filter_selected {
                                            s
                                        } else {
                                            s.bg(rgb(t.hover_surface))
                                        }
                                    })
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                        this.shell.set_active_pane(pane_id);
                                        this.branches_head_selected = true;
                                        this.branches_selected_branch = None;
                                        if ev.click_count() >= 2 {
                                            this.commit_log_branch_filter = None;
                                            this.commit_log_multi_branch_filter.clear();
                                            this.commit_log_current_branch_only = true;
                                            this.active_center_tab =
                                                crate::workbench::CenterTab::GitLog;
                                            this.clear_diff_hunk_status();
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_primary))
                                            .truncate()
                                            .child(translate("branches.head_current")),
                                    ),
                            )
                            // Local collapsible section
                            .child(
                                div()
                                    .id("branches-sec-local")
                                    .w_full()
                                    .h(row_h)
                                    .pl(p.s(6.0))
                                    .pr(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.local_branches_expanded =
                                            !this.local_branches_expanded;
                                        cx.notify();
                                    }))
                                    .child(p.icon(
                                        if self.local_branches_expanded || filter_active {
                                            "icons/ui/chevron-down.svg"
                                        } else {
                                            "icons/ui/chevron-right.svg"
                                        },
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(translate("branches.local")),
                                    ),
                            )
                            .children(local_rows.into_iter().enumerate().map(|(idx, row)| {
                                self.render_branch_tree_row(
                                    "local",
                                    idx,
                                    row,
                                    row_h,
                                    pane_id,
                                    active_wt_path,
                                    &active_query,
                                    p,
                                    cx,
                                )
                            }))
                            // Remote collapsible section
                            .child(
                                div()
                                    .id("branches-sec-remote")
                                    .w_full()
                                    .h(row_h)
                                    .pl(p.s(6.0))
                                    .pr(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.remote_branches_expanded =
                                            !this.remote_branches_expanded;
                                        cx.notify();
                                    }))
                                    .child(p.icon(
                                        if self.remote_branches_expanded || filter_active {
                                            "icons/ui/chevron-down.svg"
                                        } else {
                                            "icons/ui/chevron-right.svg"
                                        },
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(translate("branches.remote")),
                                    ),
                            )
                            .children(remote_rows.into_iter().enumerate().map(|(idx, row)| {
                                self.render_branch_tree_row(
                                    "remote",
                                    idx,
                                    row,
                                    row_h,
                                    pane_id,
                                    active_wt_path,
                                    &active_query,
                                    p,
                                    cx,
                                )
                            }))
                            // Tags collapsible section (live Git tags)
                            .child(
                                div()
                                    .id("branches-sec-tags")
                                    .w_full()
                                    .h(row_h)
                                    .pl(p.s(6.0))
                                    .pr(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tags_branches_expanded = !this.tags_branches_expanded;
                                        cx.notify();
                                    }))
                                    .child(p.icon(
                                        if self.tags_branches_expanded || filter_active {
                                            "icons/ui/chevron-down.svg"
                                        } else {
                                            "icons/ui/chevron-right.svg"
                                        },
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(translate("branches.tags")),
                                    ),
                            )
                            .when(self.tags_branches_expanded || filter_active, |el| {
                                if tags_filtered.is_empty() {
                                    el.child(
                                        div()
                                            .w_full()
                                            .h(row_h)
                                            .pl(p.s(36.0))
                                            .pr(p.s(8.0))
                                            .flex()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(p.font(12.0))
                                                    .text_color(rgb(t.text_muted))
                                                    .child(translate("branches.tags_empty")),
                                            ),
                                    )
                                } else {
                                    el.children(tags_filtered.into_iter().enumerate().map(
                                        |(idx, tag)| {
                                            let tag_click = tag.clone();
                                            let tag_ctx = tag.clone();
                                            let tag_label = tag.clone();
                                            let is_ctx_target = matches!(
                                                self.context_menu.as_ref().map(|m| &m.target),
                                                Some(ContextMenuTarget::Tag { name }) if name == tag
                                            );
                                            div()
                                                .w_full()
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.shell.set_active_pane(pane_id);
                                                            this.open_context_menu(
                                                                f32::from(ev.position.x),
                                                                f32::from(ev.position.y),
                                                                ContextMenuTarget::Tag {
                                                                    name: tag_ctx.clone(),
                                                                },
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "branch-tag-{idx}"
                                                        )))
                                                        .w_full()
                                                        .h(row_h)
                                                        .pl(p.s(28.0))
                                                        .pr(p.s(8.0))
                                                        .rounded(p.s(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .gap(p.s(6.0))
                                                        .cursor_pointer()
                                                        .when(is_ctx_target, |el| {
                                                            el.bg(rgb(t.selected_active))
                                                        })
                                                        .when(!is_ctx_target, |el| {
                                                            el.hover(move |s| {
                                                                s.bg(rgb(t.hover_surface))
                                                            })
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, ev: &ClickEvent, _, cx| {
                                                                this.shell.set_active_pane(pane_id);
                                                                if ev.click_count() >= 2 {
                                                                    this.action_checkout_revision(
                                                                        tag_click.clone(),
                                                                        cx,
                                                                    );
                                                                } else {
                                                                    let next = if this
                                                                        .commit_log_branch_filter
                                                                        .as_deref()
                                                                        == Some(tag_click.as_str())
                                                                    {
                                                                        None
                                                                    } else {
                                                                        Some(tag_click.clone())
                                                                    };
                                                                    this.active_center_tab =
                                                                        crate::workbench::CenterTab::GitLog;
                                                                    this.clear_diff_hunk_status();
                                                                    this.set_commit_log_branch_filter(
                                                                        next, cx,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child(p.icon(
                                                            "icons/ui/tag.svg",
                                                            IconSize::Sm,
                                                            t.text_muted,
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .child(render_highlighted_text(
                                                                    &tag_label,
                                                                    &active_query,
                                                                    None,
                                                                    p,
                                                                )),
                                                        ),
                                                )
                                        },
                                    ))
                                }
                            })
                            // Submodules collapsible section (visible when repo has submodules)
                            .when(!self.submodules.is_empty(), |el| {
                                let subs = self.submodules.clone();
                                el.child(
                                    div()
                                        .id("branches-sec-submodules")
                                        .w_full()
                                        .h(row_h)
                                        .pl(p.s(6.0))
                                        .pr(p.s(6.0))
                                        .rounded(p.s(4.0))
                                        .flex()
                                        .items_center()
                                        .gap(p.s(6.0))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.submodules_expanded = !this.submodules_expanded;
                                            cx.notify();
                                        }))
                                        .child(p.icon(
                                            if self.submodules_expanded || filter_active {
                                                "icons/ui/chevron-down.svg"
                                            } else {
                                                "icons/ui/chevron-right.svg"
                                            },
                                            IconSize::Xs,
                                            t.text_muted,
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(p.font(12.0))
                                                .text_color(rgb(t.text_primary))
                                                .truncate()
                                                .child("Submodules"),
                                        )
                                        .child(
                                            IntButton::new("btn-submodules-init", "Init", p)
                                                .variant(IntButtonVariant::Ghost)
                                                .compact()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.action_submodule_init(None, cx);
                                                })),
                                        )
                                        .child(
                                            IntButton::new("btn-submodules-update", "Update", p)
                                                .variant(IntButtonVariant::Ghost)
                                                .compact()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.action_submodule_update(None, cx);
                                                })),
                                        ),
                                )
                                .when(self.submodules_expanded || filter_active, |list| {
                                    list.children(subs.into_iter().enumerate().map(|(idx, sub)| {
                                        let (state_label, state_color) = match sub.state {
                                            graft_git_core::ops::SubmoduleState::Clean => {
                                                ("clean", t.git_added)
                                            }
                                            graft_git_core::ops::SubmoduleState::Uninitialized => {
                                                ("uninit", t.text_muted)
                                            }
                                            graft_git_core::ops::SubmoduleState::Modified => {
                                                ("dirty", t.warning)
                                            }
                                            graft_git_core::ops::SubmoduleState::Conflict => {
                                                ("conflict", t.danger)
                                            }
                                        };
                                        let sub_path_update = sub.path.clone();
                                        let meta = sub
                                            .describe
                                            .as_deref()
                                            .unwrap_or(&sub.short_oid)
                                            .to_string();
                                        div()
                                            .id(SharedString::from(format!(
                                                "branch-submodule-{idx}"
                                            )))
                                            .w_full()
                                            .h(row_h)
                                            .pl(p.s(24.0))
                                            .pr(p.s(6.0))
                                            .rounded(p.s(4.0))
                                            .flex()
                                            .items_center()
                                            .gap(p.s(6.0))
                                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .child(p.icon(
                                                "icons/ui/folder.svg",
                                                IconSize::Sm,
                                                state_color,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(p.font(12.0))
                                                    .text_color(rgb(t.text_primary))
                                                    .truncate()
                                                    .child(sub.path),
                                            )
                                            .child(
                                                div()
                                                    .font_family(p.mono_font.clone())
                                                    .text_size(p.font(11.0))
                                                    .text_color(rgb(t.text_muted))
                                                    .flex_shrink_0()
                                                    .child(meta),
                                            )
                                            .child(
                                                div()
                                                    .px(p.s(4.0))
                                                    .rounded(p.s(3.0))
                                                    .bg(rgb(t.hover_surface))
                                                    .text_size(p.font(11.0))
                                                    .text_color(rgb(state_color))
                                                    .flex_shrink_0()
                                                    .child(state_label),
                                            )
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-sub-upd-{idx}"
                                                    )),
                                                    "Update",
                                                    p,
                                                )
                                                .variant(IntButtonVariant::Ghost)
                                                .compact()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.action_submodule_update(
                                                        Some(sub_path_update.clone()),
                                                        cx,
                                                    );
                                                })),
                                            )
                                    }))
                                })
                            })
                                            .overflow_scrollbar(),
                                    ),
                            ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_branch_tree_row(
        &self,
        scope: &'static str,
        idx: usize,
        row: BranchTreeRow<'_>,
        row_h: Pixels,
        pane_id: ActivePane,
        active_wt_path: Option<&std::path::Path>,
        search_query: &str,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        match row {
            BranchTreeRow::Folder {
                key,
                label,
                depth,
                expanded,
            } => {
                let indent = p.s(6.0 + depth as f32 * 14.0);
                let is_ctx_target = matches!(
                    self.context_menu.as_ref().map(|m| &m.target),
                    Some(ContextMenuTarget::BranchFolder { key: ctx_key }) if ctx_key == &key
                );
                let key_ctx = key.clone();
                div()
                    .id(SharedString::from(format!("branch-dir-{scope}-{idx}")))
                    .min_w_full()
                    .h(row_h)
                    .pl(indent)
                    .pr(p.s(8.0))
                    .rounded(p.s(4.0))
                    .flex()
                    .items_center()
                    .gap(p.s(5.0))
                    .cursor_pointer()
                    .when(is_ctx_target, |el| el.bg(rgb(t.selected_active)))
                    .when(!is_ctx_target, |el| {
                        el.hover(move |s| s.bg(rgb(t.hover_surface)))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.shell.set_active_pane(pane_id);
                            this.open_context_menu(
                                f32::from(ev.position.x),
                                f32::from(ev.position.y),
                                ContextMenuTarget::BranchFolder {
                                    key: key_ctx.clone(),
                                },
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shell.set_active_pane(pane_id);
                        if !this.collapsed_branch_dirs.remove(&key) {
                            this.collapsed_branch_dirs.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .child(p.icon(
                        if expanded {
                            "icons/ui/chevron-down.svg"
                        } else {
                            "icons/ui/chevron-right.svg"
                        },
                        IconSize::Xs,
                        t.text_muted,
                    ))
                    .child(p.icon("icons/ui/folder.svg", IconSize::Sm, t.text_muted))
                    .child(render_highlighted_text(&label, search_query, None, p))
                    .into_any_element()
            }
            BranchTreeRow::Leaf {
                label,
                branch,
                depth,
                is_head,
            } => {
                let indent = p.s(6.0 + depth as f32 * 14.0 + 4.0);
                let branch_name = branch.name.clone();
                let fav_branch = branch.name.clone();
                let ctx_branch = branch.name.clone();
                let ctx_is_remote = branch.is_remote;
                let is_favorite = self.is_branch_favorite(&branch.name);
                let ahead = branch.ahead;
                let behind = branch.behind;
                let occupant_folder = (!branch.is_remote)
                    .then(|| {
                        find_branch_occupant(&self.workbench.worktrees, &branch.name)
                            .filter(|wt| Some(wt.path.as_path()) != active_wt_path)
                            .and_then(|wt| wt.path.file_name())
                            .and_then(|n| n.to_str())
                            .map(ToOwned::to_owned)
                    })
                    .flatten();

                let (icon_path, icon_color) = if is_head {
                    ("icons/ui/tag.svg", t.ref_head_icon)
                } else if branch.is_remote {
                    ("icons/ui/remote-branch.svg", t.ref_remote_icon)
                } else {
                    ("icons/ui/branch.svg", t.text_muted)
                };

                let is_selected = self
                    .branches_selected_branch
                    .as_deref()
                    .is_some_and(|b| b == branch_name);
                let is_ctx_target = matches!(
                    self.context_menu.as_ref().map(|m| &m.target),
                    Some(ContextMenuTarget::Branch { name, is_remote })
                        if name == &branch_name && *is_remote == branch.is_remote
                );
                let highlighted = is_selected || is_ctx_target;
                let pane_active = self.shell.active_pane == pane_id || is_ctx_target;
                let row_group = SharedString::from(format!("branch-row-{scope}-{idx}"));

                div()
                    .min_w_full()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.shell.set_active_pane(pane_id);
                            this.branches_head_selected = false;
                            this.branches_selected_branch = Some(ctx_branch.clone());
                            this.open_context_menu(
                                f32::from(ev.position.x),
                                f32::from(ev.position.y),
                                ContextMenuTarget::Branch {
                                    name: ctx_branch.clone(),
                                    is_remote: ctx_is_remote,
                                },
                                cx,
                            );
                        }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("branch-leaf-{scope}-{idx}")))
                            .group(row_group.clone())
                            .min_w_full()
                            .h(row_h)
                            .pl(indent)
                            .pr(p.s(8.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .gap(p.s(5.0))
                            .cursor_pointer()
                            .when(highlighted, |el| {
                                el.bg(rgb(if pane_active {
                                    t.selected_active
                                } else {
                                    t.selected_inactive
                                }))
                            })
                            .hover(move |s| {
                                if highlighted {
                                    s
                                } else {
                                    s.bg(rgb(t.hover_surface))
                                }
                            })
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                this.shell.set_active_pane(pane_id);
                                this.branches_head_selected = false;
                                this.branches_selected_branch = Some(branch_name.clone());
                                if ev.click_count() >= 2 {
                                    // IntelliJ IDEA parity: double-click filters Git Log to the branch
                                    // without checking it out (checkout is via context menu).
                                    this.active_center_tab = crate::workbench::CenterTab::GitLog;
                                    this.clear_diff_hunk_status();
                                    this.set_commit_log_branch_filter(
                                        Some(branch_name.clone()),
                                        cx,
                                    );
                                } else {
                                    cx.notify();
                                }
                            }))
                            // Favorite star toggle (always visible when starred; revealed on hover otherwise)
                            .child(
                                div()
                                    .id(SharedString::from(format!("branch-star-{scope}-{idx}")))
                                    .w(p.s(13.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(if is_favorite {
                                        t.ref_head_icon
                                    } else {
                                        t.text_muted
                                    }))
                                    .when(!is_favorite || is_head, |el| {
                                        el.opacity(0.0).when(!is_head, |h| {
                                            h.group_hover(row_group, |s| s.opacity(0.85))
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !is_head {
                                            this.toggle_branch_favorite(fav_branch.clone(), cx);
                                        }
                                    }))
                                    .child(if is_head {
                                        ""
                                    } else if is_favorite {
                                        "★"
                                    } else {
                                        "☆"
                                    }),
                            )
                            .child(p.icon(icon_path, IconSize::Sm, icon_color))
                            .child(render_highlighted_text(
                                &label,
                                search_query,
                                is_head.then_some(FontWeight::MEDIUM),
                                p,
                            ))
                            .when(ahead > 0 || behind > 0, |el| {
                                el.child(
                                    div()
                                        .ml(p.s(4.0))
                                        .flex()
                                        .items_center()
                                        .gap(p.s(3.0))
                                        .flex_shrink_0()
                                        .when(behind > 0, |b| {
                                            b.child(
                                                div()
                                                    .font_family(p.mono_font.clone())
                                                    .text_size(p.font(10.0))
                                                    .text_color(rgb(t.accent))
                                                    .child(format!("↓{behind}")),
                                            )
                                        })
                                        .when(ahead > 0, |a| {
                                            a.child(
                                                div()
                                                    .font_family(p.mono_font.clone())
                                                    .text_size(p.font(10.0))
                                                    .text_color(rgb(t.git_added))
                                                    .child(format!("↑{ahead}")),
                                            )
                                        }),
                                )
                            })
                            .when_some(occupant_folder, |el, folder| {
                                el.child(IntWorktreeBadge::new(folder, p))
                            }),
                    )
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn compute_match_ranges_highlights_substring_and_subsequence() {
        assert_eq!(
            compute_match_ranges("main", "ma"),
            std::iter::once(0..2).collect::<Vec<_>>()
        );
        assert_eq!(
            compute_match_ranges("sku-match-null-variant-va", "man"),
            vec![4..6, 10..11]
        );
        assert!(compute_match_ranges("main", "zzz").is_empty());
    }

    fn mk_branch(name: &str, is_remote: bool) -> BranchInfo {
        BranchInfo {
            name: name.to_string(),
            short_oid: "abc1234".to_string(),
            is_remote,
            upstream: None,
            ahead: 0,
            behind: 0,
        }
    }

    #[core::prelude::v1::test]
    fn groups_slash_prefixes_into_folders_and_pins_head() {
        let b1 = mk_branch("feature/AI1-6301-aibuildapp-design", false);
        let b2 = mk_branch("master", false);
        let refs = vec![&b1, &b2];
        let tree = build_branch_tree(&refs);
        let mut rows = Vec::new();
        flatten_branch_tree(
            &tree,
            "local",
            1,
            &HashSet::new(),
            &HashSet::new(),
            false,
            Some("master"),
            &mut rows,
        );

        assert_eq!(rows.len(), 3);
        assert!(matches!(
            &rows[0],
            BranchTreeRow::Leaf {
                label,
                depth: 1,
                is_head: true,
                ..
            } if label == "master"
        ));
        assert!(matches!(
            &rows[1],
            BranchTreeRow::Folder {
                label,
                depth: 1,
                expanded: true,
                ..
            } if label == "feature"
        ));
        assert!(matches!(
            &rows[2],
            BranchTreeRow::Leaf {
                label,
                depth: 2,
                is_head: false,
                ..
            } if label == "AI1-6301-aibuildapp-design"
        ));
    }

    #[core::prelude::v1::test]
    fn nests_remote_branches_by_remote_and_prefix() {
        let r1 = mk_branch("github/copilot/understand-codebase-structure", true);
        let r2 = mk_branch("github/master", true);
        let r3 = mk_branch("origin/master", true);
        let refs = vec![&r1, &r2, &r3];
        let tree = build_branch_tree(&refs);
        let mut rows = Vec::new();
        flatten_branch_tree(
            &tree,
            "remote",
            1,
            &HashSet::new(),
            &HashSet::new(),
            false,
            None,
            &mut rows,
        );

        let labels: Vec<(&str, usize)> = rows
            .iter()
            .map(|r| match r {
                BranchTreeRow::Folder { label, depth, .. }
                | BranchTreeRow::Leaf { label, depth, .. } => (label.as_str(), *depth),
            })
            .collect();
        assert_eq!(
            labels,
            vec![
                ("github", 1),
                ("copilot", 2),
                ("understand-codebase-structure", 3),
                ("master", 2),
                ("origin", 1),
                ("master", 2),
            ]
        );
    }

    #[core::prelude::v1::test]
    fn pins_favorites_and_supports_flat_mode() {
        let b1 = mk_branch("feature/alpha", false);
        let b2 = mk_branch("master", false);
        let b3 = mk_branch("release", false);
        let refs = vec![&b1, &b2, &b3];
        let mut favs = HashSet::new();
        favs.insert("release".to_string());

        let mut rows = Vec::new();
        flatten_branch_rows(
            &refs,
            "local",
            &HashSet::new(),
            &favs,
            false,
            false,
            Some("master"),
            &mut rows,
        );

        let labels: Vec<&str> = rows
            .iter()
            .map(|r| match r {
                BranchTreeRow::Folder { label, .. } | BranchTreeRow::Leaf { label, .. } => {
                    label.as_str()
                }
            })
            .collect();
        assert_eq!(labels, vec!["master", "release", "feature/alpha"]);
    }

    #[core::prelude::v1::test]
    fn collapsed_folder_keys_match_local_and_remote_prefixes() {
        let r1 = mk_branch("origin/feature/foo", true);
        let refs = vec![&r1];
        let mut collapsed = HashSet::new();
        collapsed.insert("remote/origin".to_string());

        let mut rows = Vec::new();
        flatten_branch_rows(
            &refs,
            "remote",
            &collapsed,
            &HashSet::new(),
            true,
            false,
            None,
            &mut rows,
        );
        assert_eq!(rows.len(), 1);
        assert!(matches!(
            &rows[0],
            BranchTreeRow::Folder {
                key,
                expanded: false,
                ..
            } if key == "remote/origin"
        ));
    }
}
