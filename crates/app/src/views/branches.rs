// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{ContextMenuTarget, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::pool::BranchInfo;
use graft_git_core::worktree::find_branch_occupant;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IconSize, IntButton, IntButtonVariant, IntIconButton, IntPanelHeader, IntSpeedSearchBar,
    IntUiPalette, IntWorktreeBadge, ScrollableElement,
};
use graft_ui_shell::{ActivePane, ToolPanel};
use std::collections::{BTreeMap, HashSet};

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

fn flatten_branch_tree<'a>(
    node: &BranchTreeNode<'a>,
    prefix: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    force_expand: bool,
    active_branch: Option<&str>,
    out: &mut Vec<BranchTreeRow<'a>>,
) {
    // Pin the active HEAD branch at the top of Local root (matching IntelliJ IDEA)
    let mut pinned_head_name: Option<&str> = None;
    if depth == 1
        && let Some(head) = active_branch
        && let Some((label, branch)) = node.leaves.iter().find(|(_, b)| b.name == head)
    {
        pinned_head_name = Some(branch.name.as_str());
        out.push(BranchTreeRow::Leaf {
            label: label.clone(),
            branch,
            depth,
            is_head: true,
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
        .filter(|(_, b)| Some(b.name.as_str()) != pinned_head_name)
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Branches);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let active_branch = self.shell.status.active_branch.as_deref();
        let active_wt_path = self.workbench.active_worktree().map(|w| w.path.as_path());
        let grouped = self.workbench.grouped_branches();
        let total = self.workbench.branches.len() + self.tags.len();
        let row_h = p.s(self.shell.row_height_px as f32);

        let local_filtered: Vec<&BranchInfo> = grouped
            .local
            .iter()
            .filter(|b| !speed_active || self.shell.speed_search.matches(&b.name))
            .collect();
        let remote_filtered: Vec<&BranchInfo> = grouped
            .remote
            .iter()
            .filter(|b| !speed_active || self.shell.speed_search.matches(&b.name))
            .collect();
        let tags_filtered: Vec<&String> = self
            .tags
            .iter()
            .filter(|tag| !speed_active || self.shell.speed_search.matches(tag))
            .collect();
        let matched = local_filtered.len() + remote_filtered.len() + tags_filtered.len();

        let local_tree = build_branch_tree(&local_filtered);
        let mut local_rows = Vec::new();
        if self.local_branches_expanded || speed_active {
            flatten_branch_tree(
                &local_tree,
                "local",
                1,
                &self.collapsed_branch_dirs,
                speed_active,
                active_branch,
                &mut local_rows,
            );
        }

        let remote_tree = build_branch_tree(&remote_filtered);
        let mut remote_rows = Vec::new();
        if self.remote_branches_expanded || speed_active {
            flatten_branch_tree(
                &remote_tree,
                "remote",
                1,
                &self.collapsed_branch_dirs,
                speed_active,
                None,
                &mut remote_rows,
            );
        }

        let head_filter_selected = self.commit_log_current_branch_only;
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
            .child(
                IntPanelHeader::new(translate("panel.branches"), p)
                    .active(pane_active)
                    .action(
                        IntIconButton::new("btn-branches-manage-remotes", "icons/ui/settings.svg", p)
                            .compact()
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_remotes_modal(window, cx);
                            })),
                    ),
            )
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
                            .p(p.s(4.0))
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
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.shell.set_active_pane(pane_id);
                                        this.commit_log_current_branch_only =
                                            !this.commit_log_current_branch_only;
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
                                        if self.local_branches_expanded || speed_active {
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
                                        if self.remote_branches_expanded || speed_active {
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
                                        if self.tags_branches_expanded || speed_active {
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
                            .when(self.tags_branches_expanded || speed_active, |el| {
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
                                                                    this.commit_log_current_branch_only =
                                                                        false;
                                                                    this.commit_log_multi_branch_filter
                                                                        .clear();
                                                                    if this
                                                                        .commit_log_branch_filter
                                                                        .as_deref()
                                                                        == Some(tag_click.as_str())
                                                                    {
                                                                        this.commit_log_branch_filter =
                                                                            None;
                                                                    } else {
                                                                        this.commit_log_branch_filter =
                                                                            Some(tag_click.clone());
                                                                    }
                                                                    this.active_center_tab =
                                                                        crate::workbench::CenterTab::GitLog;
                                                                    cx.notify();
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
                                                                .text_size(p.font(12.0))
                                                                .text_color(rgb(t.text_primary))
                                                                .truncate()
                                                                .child(tag_label),
                                                        ),
                                                )
                                        },
                                    ))
                                }
                            })
                            // Submodules collapsible section (visible when repo has submodules)
                            .when(!self.submodules.is_empty(), |el| {
                                let sub_count = self.submodules.len();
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
                                            if self.submodules_expanded || speed_active {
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
                                                .child(format!("Submodules ({sub_count})")),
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
                                .when(self.submodules_expanded || speed_active, |list| {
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
            )
            .when(speed_active, |el| {
                el.child(
                    IntSpeedSearchBar::new(
                        self.shell.speed_search.query.clone(),
                        matched,
                        total,
                        p,
                    )
                    .on_clear(cx.listener(|this, _, _, cx| {
                        this.shell.speed_search.clear();
                        cx.notify();
                    })),
                )
            })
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
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_primary))
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .into_any_element()
            }
            BranchTreeRow::Leaf {
                label,
                branch,
                depth,
                is_head,
            } => {
                let indent = p.s(6.0 + depth as f32 * 14.0 + 17.0);
                let branch_name = branch.name.clone();
                let ctx_branch = branch.name.clone();
                let ctx_is_remote = branch.is_remote;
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
                } else {
                    ("icons/ui/branch.svg", t.text_muted)
                };

                let is_selected = self
                    .commit_log_branch_filter
                    .as_deref()
                    .is_some_and(|b| b == branch_name);
                let is_ctx_target = matches!(
                    self.context_menu.as_ref().map(|m| &m.target),
                    Some(ContextMenuTarget::Branch { name, is_remote })
                        if name == &branch_name && *is_remote == branch.is_remote
                );
                let highlighted = is_selected || is_ctx_target;
                let pane_active = self.shell.active_pane == pane_id || is_ctx_target;

                div()
                    .min_w_full()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.shell.set_active_pane(pane_id);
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
                            .min_w_full()
                            .h(row_h)
                            .pl(indent)
                            .pr(p.s(8.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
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
                                if ev.click_count() >= 2 {
                                    this.action_click_branch(branch_name.clone(), cx);
                                } else {
                                    this.commit_log_current_branch_only = false;
                                    this.commit_log_multi_branch_filter.clear();
                                    if this.commit_log_branch_filter.as_deref()
                                        == Some(branch_name.as_str())
                                    {
                                        this.commit_log_branch_filter = None;
                                    } else {
                                        this.commit_log_branch_filter = Some(branch_name.clone());
                                    }
                                    this.active_center_tab = crate::workbench::CenterTab::GitLog;
                                    cx.notify();
                                }
                            }))
                            .child(p.icon(icon_path, IconSize::Sm, icon_color))
                            .child(
                                div()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(label),
                            )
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
        flatten_branch_tree(&tree, "remote", 1, &HashSet::new(), false, None, &mut rows);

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
}
