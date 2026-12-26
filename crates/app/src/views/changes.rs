// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{DiffStagedScope, GraftWindow, PendingConfirm};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::pool::{ChangeKind, FileStatusEntry};
use graft_i18n::translate;
use graft_ui_shell::components::{
    CheckState, IconSize, IntButton, IntButtonVariant, IntCheckbox, IntDropdown, IntIconButton,
    IntListRow, IntPanelHeader, IntPanelTab, IntSpeedSearchBar, IntSplitButton, IntTextArea,
    IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{
    ActivePane, PANEL_PADDING_X_PX, PANEL_PADDING_Y_PX, PANEL_TOOLBAR_HEIGHT_PX, RightPanel,
    TOOLBAR_ICON_GAP_PX, ToolPanel,
};
use std::collections::{BTreeMap, HashSet};

/// Split `"crates/ui-shell/src/lib.rs"` into `("lib.rs", Some("crates/ui-shell/src"))`.
pub(crate) fn split_file_dir_name(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once(['/', '\\']) {
        Some((dir, name)) if !dir.is_empty() => (name, Some(dir)),
        _ => (path, None),
    }
}

/// Map a file's Git index/working-tree status directly to IntelliJ's tri-state checkbox.
pub(crate) fn file_check_state(entry: &FileStatusEntry) -> CheckState {
    match (entry.staged.is_some(), entry.unstaged.is_some()) {
        (true, false) => CheckState::Checked,
        (true, true) => CheckState::Indeterminate,
        (false, _) => CheckState::Unchecked,
    }
}

/// Node in IntelliJ's compacted Directory Tree for the Commit Tool Window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangeTreeNode {
    Dir {
        /// Unique full directory path key (e.g. `"crates/app/src/views"`).
        key: String,
        /// Display label (may be compacted across single-child folders, e.g. `"crates/app/src"`).
        label: String,
        children: Vec<ChangeTreeNode>,
        check_state: CheckState,
        file_count: usize,
    },
    File {
        idx: usize,
        name: String,
        path: String,
    },
}

#[derive(Default)]
struct RawDirNode {
    subdirs: BTreeMap<String, RawDirNode>,
    files: Vec<(usize, String, String, CheckState)>,
}

fn aggregate_check_states(states: impl Iterator<Item = CheckState>) -> CheckState {
    let mut saw_checked = false;
    let mut saw_unchecked = false;
    let mut saw_indeterminate = false;
    for s in states {
        match s {
            CheckState::Checked => saw_checked = true,
            CheckState::Unchecked => saw_unchecked = true,
            CheckState::Indeterminate => saw_indeterminate = true,
        }
        if saw_indeterminate || (saw_checked && saw_unchecked) {
            return CheckState::Indeterminate;
        }
    }
    if saw_checked {
        CheckState::Checked
    } else {
        CheckState::Unchecked
    }
}

fn finalize_dir_node(prefix: &str, name: String, mut raw: RawDirNode) -> ChangeTreeNode {
    let mut compacted_label = name;
    let mut full_key = if prefix.is_empty() {
        compacted_label.clone()
    } else {
        format!("{prefix}/{compacted_label}")
    };

    // IntelliJ "Compact Middle Packages": collapse single-child intermediate folders.
    while raw.files.is_empty() && raw.subdirs.len() == 1 {
        let (child_name, child_node) = raw.subdirs.into_iter().next().unwrap();
        compacted_label.push('/');
        compacted_label.push_str(&child_name);
        full_key.push('/');
        full_key.push_str(&child_name);
        raw = child_node;
    }

    let mut children = Vec::with_capacity(raw.subdirs.len() + raw.files.len());
    let mut child_states = Vec::new();
    let mut file_count = 0usize;

    for (sub_name, sub_raw) in raw.subdirs {
        let sub = finalize_dir_node(&full_key, sub_name, sub_raw);
        if let ChangeTreeNode::Dir {
            check_state,
            file_count: cnt,
            ..
        } = &sub
        {
            child_states.push(*check_state);
            file_count += *cnt;
        }
        children.push(sub);
    }

    raw.files.sort_by(|a, b| a.1.cmp(&b.1));
    for (idx, file_name, path, state) in raw.files {
        child_states.push(state);
        file_count += 1;
        children.push(ChangeTreeNode::File {
            idx,
            name: file_name,
            path,
        });
    }

    ChangeTreeNode::Dir {
        key: full_key,
        label: compacted_label,
        children,
        check_state: aggregate_check_states(child_states.into_iter()),
        file_count,
    }
}

/// Build an IntelliJ-style compacted directory tree from working-tree status entries.
pub(crate) fn build_change_tree(entries: &[(usize, &FileStatusEntry)]) -> Vec<ChangeTreeNode> {
    let mut root = RawDirNode::default();
    for &(idx, entry) in entries {
        let normalized = entry.path.replace('\\', "/");
        let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
        if segments.is_empty() {
            continue;
        }
        let mut cursor = &mut root;
        for &dir in &segments[..segments.len() - 1] {
            cursor = cursor.subdirs.entry(dir.to_string()).or_default();
        }
        let file_name = segments[segments.len() - 1].to_string();
        cursor
            .files
            .push((idx, file_name, entry.path.clone(), file_check_state(entry)));
    }

    let mut nodes = Vec::with_capacity(root.subdirs.len() + root.files.len());
    for (dir_name, dir_raw) in root.subdirs {
        nodes.push(finalize_dir_node("", dir_name, dir_raw));
    }
    root.files.sort_by(|a, b| a.1.cmp(&b.1));
    for (idx, name, path, _) in root.files {
        nodes.push(ChangeTreeNode::File { idx, name, path });
    }
    nodes
}

fn collect_dir_keys(nodes: &[ChangeTreeNode], out: &mut Vec<String>) {
    for node in nodes {
        if let ChangeTreeNode::Dir { key, children, .. } = node {
            out.push(key.clone());
            collect_dir_keys(children, out);
        }
    }
}

/// Collect `(stageable_paths, staged_paths)` beneath a tree node, strictly excluding `Conflicted` files.
pub(crate) fn collect_subtree_paths(
    node: &ChangeTreeNode,
    all_entries: &[FileStatusEntry],
) -> (Vec<String>, Vec<String>) {
    let mut stageable = Vec::new();
    let mut staged = Vec::new();
    fn visit(
        node: &ChangeTreeNode,
        all_entries: &[FileStatusEntry],
        stageable: &mut Vec<String>,
        staged: &mut Vec<String>,
    ) {
        match node {
            ChangeTreeNode::Dir { children, .. } => {
                for ch in children {
                    visit(ch, all_entries, stageable, staged);
                }
            }
            ChangeTreeNode::File { idx, path, .. } => {
                if let Some(entry) = all_entries.get(*idx) {
                    let conflicted = entry.staged == Some(ChangeKind::Conflicted)
                        || entry.unstaged == Some(ChangeKind::Conflicted);
                    if !conflicted {
                        stageable.push(path.clone());
                        if entry.staged.is_some() {
                            staged.push(path.clone());
                        }
                    }
                }
            }
        }
    }
    visit(node, all_entries, &mut stageable, &mut staged);
    (stageable, staged)
}

fn change_code(kind: Option<ChangeKind>) -> char {
    match kind {
        Some(ChangeKind::Added) => 'A',
        Some(ChangeKind::Modified) => 'M',
        Some(ChangeKind::Deleted) => 'D',
        Some(ChangeKind::Renamed) => 'R',
        Some(ChangeKind::Copied) => 'C',
        Some(ChangeKind::Untracked) => '?',
        Some(ChangeKind::Conflicted) => 'U',
        None => ' ',
    }
}

fn git_status_color(entry: &FileStatusEntry, p: &IntUiPalette) -> u32 {
    let t = p.tokens;
    let kind = entry.staged.or(entry.unstaged);
    match kind {
        Some(ChangeKind::Conflicted) => t.git_conflict,
        Some(ChangeKind::Added) => t.git_added,
        Some(ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied) => t.git_modified,
        Some(ChangeKind::Deleted) => t.git_deleted,
        Some(ChangeKind::Untracked) => t.git_untracked,
        None => t.text_primary,
    }
}

impl GraftWindow {
    fn recent_commit_messages(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for c in &self.workbench.commits {
            let trimmed = c.summary.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                out.push(trimmed.to_string());
                if out.len() >= 10 {
                    break;
                }
            }
        }
        out
    }

    pub(crate) fn render_changes_panel(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Commit);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let tree_mode = self.state.changes_tree_view;
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);

        let total = entries.len();
        let staged_any_count = entries
            .iter()
            .filter(|e| e.staged.is_some() && e.staged != Some(ChangeKind::Conflicted))
            .count();
        let tracked_entries: Vec<(usize, &FileStatusEntry)> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked))
                    && (!speed_active || self.shell.speed_search.matches(&e.path))
            })
            .collect();
        let untracked_entries: Vec<(usize, &FileStatusEntry)> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.staged.is_none()
                    && e.unstaged == Some(ChangeKind::Untracked)
                    && (!speed_active || self.shell.speed_search.matches(&e.path))
            })
            .collect();

        let tracked_total = entries
            .iter()
            .filter(|e| !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked)))
            .count();
        let tracked_staged_full = entries
            .iter()
            .filter(|e| {
                !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked))
                    && e.staged.is_some()
                    && e.unstaged.is_none()
            })
            .count();
        let tracked_any_staged = entries.iter().any(|e| {
            !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked)) && e.staged.is_some()
        });
        let header_check = if tracked_total == 0 || !tracked_any_staged {
            CheckState::Unchecked
        } else if tracked_staged_full == tracked_total {
            CheckState::Checked
        } else {
            CheckState::Indeterminate
        };

        let matched = tracked_entries.len() + untracked_entries.len();
        let amend_state = if self.amend_commit {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let subject_len = self
            .commit_input
            .read(cx)
            .value()
            .lines()
            .next()
            .map(|l| l.chars().count())
            .unwrap_or(0);

        let build_file_row = |(idx, e): (usize, &FileStatusEntry),
                              show_parent_dir: bool,
                              depth: usize,
                              cx: &mut Context<Self>| {
            let path = e.path.clone();
            let diff_path = e.path.clone();
            let stage_path = e.path.clone();
            let rollback_path = e.path.clone();
            let is_untracked = e.unstaged == Some(ChangeKind::Untracked);
            let is_conflicted = e.staged == Some(ChangeKind::Conflicted)
                || e.unstaged == Some(ChangeKind::Conflicted);
            let check = file_check_state(e);
            let selected = self.selected_file_path.as_deref() == Some(e.path.as_str());
            let (file_name, parent_dir) = split_file_dir_name(&e.path);
            let status_col = git_status_color(e, p);
            let badge = format!("{}{}", change_code(e.staged), change_code(e.unstaged))
                .trim()
                .to_string();
            let hl = if speed_active {
                self.shell.speed_search.match_ranges(file_name)
            } else {
                Vec::new()
            };

            let mut row = IntListRow::new(format!("change-row-{idx}"), p)
                .height(self.shell.row_height_px)
                .indent(depth)
                .selected(selected, pane_active)
                .leading(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.s(4.0))
                        .child(
                            IntCheckbox::new(format!("chk-file-{idx}"), check, p).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if is_conflicted {
                                        this.select_working_file(
                                            stage_path.clone(),
                                            DiffStagedScope::Unstaged,
                                            window,
                                            cx,
                                        );
                                    } else if check == CheckState::Checked {
                                        this.action_unstage_file(stage_path.clone(), cx);
                                    } else {
                                        this.action_stage_file(stage_path.clone(), cx);
                                    }
                                }),
                            ),
                        )
                        .child(p.icon("icons/ui/file.svg", IconSize::Sm, status_col)),
                )
                .label(file_name.to_string())
                .label_color(status_col)
                .highlight_ranges(hl)
                .hover_action(
                    IntIconButton::new(format!("act-diff-{idx}"), "icons/ui/diff.svg", p)
                        .compact()
                        .tooltip(translate("diff.title"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.select_working_file(
                                diff_path.clone(),
                                DiffStagedScope::Unstaged,
                                window,
                                cx,
                            );
                            this.open_working_diff_tab(diff_path.clone(), cx);
                        })),
                )
                .hover_action(
                    IntIconButton::new(format!("act-rollback-{idx}"), "icons/ui/rollback.svg", p)
                        .compact()
                        .icon_color(t.danger)
                        .tooltip(translate("changes.rollback"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.pending_confirm = Some(PendingConfirm::DiscardFile {
                                path: rollback_path.clone(),
                                is_untracked,
                            });
                            cx.notify();
                        })),
                )
                .trailing(
                    div()
                        .font_family(p.mono_font.clone())
                        .text_size(p.font(11.0))
                        .text_color(rgb(status_col))
                        .child(badge),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.shell.set_active_pane(pane_id);
                    this.select_working_file(path.clone(), DiffStagedScope::Unstaged, window, cx);
                    this.open_working_diff_tab(path.clone(), cx);
                }));

            if show_parent_dir && let Some(dir) = parent_dir {
                row = row.secondary(dir.to_string());
            }
            let ctx_path = e.path.clone();
            let ctx_staged = check == CheckState::Checked;
            div()
                .w_full()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.shell.set_active_pane(pane_id);
                        this.open_context_menu(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            crate::workbench::ContextMenuTarget::ChangeFile {
                                path: ctx_path.clone(),
                                is_staged: ctx_staged,
                                is_untracked,
                            },
                            cx,
                        );
                    }),
                )
                .child(row)
                .into_any_element()
        };

        let mut all_tree_dir_keys: Vec<String> = Vec::new();
        let tracked_rows: Vec<AnyElement> = if tree_mode {
            let tree = build_change_tree(&tracked_entries);
            collect_dir_keys(&tree, &mut all_tree_dir_keys);
            let mut out = Vec::new();
            self.flatten_change_tree(&tree, entries, 0, "tr", p, &build_file_row, &mut out, cx);
            out
        } else {
            tracked_entries
                .into_iter()
                .map(|item| build_file_row(item, true, 0, cx))
                .collect()
        };

        let untracked_count = untracked_entries.len();
        let untracked_rows: Vec<AnyElement> = if tree_mode {
            let tree = build_change_tree(&untracked_entries);
            collect_dir_keys(&tree, &mut all_tree_dir_keys);
            let mut out = Vec::new();
            self.flatten_change_tree(&tree, entries, 0, "un", p, &build_file_row, &mut out, cx);
            out
        } else {
            untracked_entries
                .into_iter()
                .map(|item| build_file_row(item, true, 0, cx))
                .collect()
        };

        let collapse_all_keys = all_tree_dir_keys;
        let commit_history_items = if self.commit_history_open {
            self.recent_commit_messages()
        } else {
            Vec::new()
        };

        div()
            .id("changes-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                if this.commit_history_open || this.commit_split_menu_open {
                    this.commit_history_open = false;
                    this.commit_split_menu_open = false;
                }
                cx.notify();
            }))
            // Unified IntelliJ Islands Commit Header (`[Commit]  Shelf  Stash`)
            .child(
                IntPanelHeader::new(translate("changes.tab_commit"), p)
                    .active(pane_active)
                    .tab(
                        IntPanelTab::new(
                            "commit-tab-commit",
                            translate("changes.tab_commit"),
                            self.commit_panel_tab == 0,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.commit_panel_tab = 0;
                            cx.notify();
                        })),
                    )
                    .tab(
                        IntPanelTab::new(
                            "commit-tab-shelf",
                            translate("changes.tab_shelf"),
                            self.commit_panel_tab == 1,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.commit_panel_tab = 1;
                            this.load_shelves(cx);
                            cx.notify();
                        })),
                    )
                    .tab(
                        IntPanelTab::new(
                            "commit-tab-stash",
                            translate("changes.tab_stash"),
                            self.commit_panel_tab == 2,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.commit_panel_tab = 2;
                            this.load_stashes(cx);
                            cx.notify();
                        })),
                    )
                    .on_collapse(
                        "Hide",
                        cx.listener(|this, _, _, cx| {
                            this.shell.active_left_panel = None;
                            cx.notify();
                        }),
                    ),
            )
            // Official JetBrains Int UI Commit Action Toolbar (`PANEL_TOOLBAR_HEIGHT_PX` scaled, `PANEL_PADDING_X_PX` horizontal padding)
            .child(
                div()
                    .h(p.s(PANEL_TOOLBAR_HEIGHT_PX as f32))
                    .w_full()
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .gap(p.s(TOOLBAR_ICON_GAP_PX as f32))
                    .flex_shrink_0()
                    .child(
                        IntIconButton::new("btn-changes-refresh", "icons/ui/refresh.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_active_worktree_status(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-stage-all", "icons/ui/check.svg", p)
                            .toolbar()
                            .tooltip(translate("changes.stage_all"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_stage_all(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-unstage-all", "icons/ui/rollback.svg", p)
                            .toolbar()
                            .tooltip(translate("changes.unstage_all"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_unstage_all(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-stash", "icons/ui/stash.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.stash"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_stash(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-diff-preview", "icons/ui/diff.svg", p)
                            .toolbar()
                            .tooltip(translate("diff.title"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shell.active_right_panel = Some(RightPanel::Diff);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(1.0))
                            .h(p.s(14.0))
                            .mx(p.s(4.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        IntIconButton::new("btn-changes-tree-toggle", "icons/ui/folder.svg", p)
                            .toolbar()
                            .active(tree_mode)
                            .tooltip(translate("changes.group_by_dir"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_changes_tree_view(cx);
                            })),
                    )
                    .when(tree_mode, |el| {
                        el.child(
                            IntIconButton::new(
                                "btn-changes-expand-all",
                                "icons/ui/expand-all.svg",
                                p,
                            )
                            .toolbar()
                            .tooltip(translate("changes.expand_all"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.changes_group_expanded = true;
                                this.unversioned_group_expanded = true;
                                this.collapsed_change_dirs.clear();
                                cx.notify();
                            })),
                        )
                        .child(
                            IntIconButton::new(
                                "btn-changes-collapse-all",
                                "icons/ui/collapse-all.svg",
                                p,
                            )
                            .toolbar()
                            .tooltip(translate("changes.collapse_all"))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    for k in &collapse_all_keys {
                                        this.collapsed_change_dirs.insert(k.clone());
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            )
            // Official IntelliJ Commit Tree (`Changes` + separate `Unversioned Files` node), Shelf, or Stash Browser tab
            .when(self.commit_panel_tab == 1, |el| {
                let shelves = self.shelves.clone();
                let staged_paths: Vec<String> = entries
                    .iter()
                    .filter(|e| e.staged.is_some())
                    .map(|e| e.path.clone())
                    .collect();
                let staged_count = staged_paths.len();
                el.child(
                    div().flex_1().min_h_0().child(
                        div()
                            .id("shelf-list-scroll")
                            .size_full()
                            .px(p.s(PANEL_PADDING_X_PX as f32))
                            .py(p.s(PANEL_PADDING_Y_PX as f32))
                            .flex()
                            .flex_col()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .child(
                                        IntButton::new(
                                            "btn-shelf-save-now",
                                            translate("shelf.shelve_now"),
                                            p,
                                        )
                                        .compact()
                                        .variant(IntButtonVariant::Secondary)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_text_prompt(
                                                crate::workbench::PendingTextPrompt::ShelveChanges {
                                                    paths: Vec::new(),
                                                },
                                                window,
                                                cx,
                                            );
                                        })),
                                    )
                                    .when(staged_count > 0, |row| {
                                        let partial_paths = staged_paths.clone();
                                        row.child(
                                            IntButton::new(
                                                "btn-shelf-save-staged",
                                                format!(
                                                    "{} ({staged_count})",
                                                    translate("shelf.shelve_checked")
                                                ),
                                                p,
                                            )
                                            .compact()
                                            .variant(IntButtonVariant::Ghost)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_text_prompt(
                                                    crate::workbench::PendingTextPrompt::ShelveChanges {
                                                        paths: partial_paths.clone(),
                                                    },
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                    }),
                            )
                            .when(shelves.is_empty(), |d| {
                                d.child(
                                    div()
                                        .py(p.s(8.0))
                                        .px(p.s(2.0))
                                        .text_size(p.font(13.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(translate("shelf.empty")),
                                )
                            })
                            .children(shelves.into_iter().enumerate().map(|(idx, entry)| {
                                let id_unshelve = entry.id.clone();
                                let id_preview = entry.id.clone();
                                let name_preview = entry.name.clone();
                                let id_delete = entry.id.clone();
                                let size_kb = (entry.size_bytes + 512) / 1024;
                                div()
                                    .id(SharedString::from(format!("shelf-row-{idx}")))
                                    .w_full()
                                    .p(p.s(6.0))
                                    .rounded(p.s(4.0))
                                    .border_1()
                                    .border_color(rgb(t.hairline_border))
                                    .flex()
                                    .flex_col()
                                    .gap(p.s(4.0))
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(p.s(6.0))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(p.font(12.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(t.text_primary))
                                                    .truncate()
                                                    .child(entry.name),
                                            )
                                            .child(
                                                div()
                                                    .text_size(p.font(11.0))
                                                    .text_color(rgb(t.text_muted))
                                                    .child(format!("{} KB", size_kb.max(1))),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(p.s(4.0))
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-shelf-unshelve-{idx}"
                                                    )),
                                                    translate("shelf.unshelve"),
                                                    p,
                                                )
                                                .compact()
                                                .variant(IntButtonVariant::Secondary)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_unshelve(
                                                        id_unshelve.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-shelf-preview-{idx}"
                                                    )),
                                                    translate("shelf.preview"),
                                                    p,
                                                )
                                                .compact()
                                                .variant(IntButtonVariant::Ghost)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.load_shelf_preview(
                                                        id_preview.clone(),
                                                        name_preview.clone(),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-shelf-delete-{idx}"
                                                    )),
                                                    translate("shelf.delete"),
                                                    p,
                                                )
                                                .compact()
                                                .variant(IntButtonVariant::Ghost)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_delete_shelf(
                                                        id_delete.clone(),
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .overflow_scrollbar(),
                    ),
                )
            })
            .when(self.commit_panel_tab == 2, |el| {
                let stashes = self.stashes.clone();
                el.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("stash-list-scroll")
                            .size_full()
                            .px(p.s(PANEL_PADDING_X_PX as f32))
                            .py(p.s(PANEL_PADDING_Y_PX as f32))
                            .flex()
                            .flex_col()
                            .gap(p.s(4.0))
                            .when(stashes.is_empty(), |d| {
                                d.child(
                                    div()
                                        .py(p.s(8.0))
                                        .px(p.s(2.0))
                                        .text_size(p.font(13.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(translate("stash.empty")),
                                )
                            })
                            .children(stashes.into_iter().map(|entry| {
                                let sel_preview = entry.selector.clone();
                                let sel_apply = entry.selector.clone();
                                let sel_pop = entry.selector.clone();
                                let sel_drop = entry.selector.clone();
                                div()
                                    .id(SharedString::from(format!("stash-row-{}", entry.index)))
                                    .w_full()
                                    .p(p.s(6.0))
                                    .rounded(p.s(4.0))
                                    .border_1()
                                    .border_color(rgb(t.hairline_border))
                                    .flex()
                                    .flex_col()
                                    .gap(p.s(4.0))
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(p.s(6.0))
                                            .child(
                                                div()
                                                    .text_size(p.font(12.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(t.accent))
                                                    .child(entry.selector.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_primary))
                                            .truncate()
                                            .child(entry.message),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(p.s(4.0))
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-stash-apply-{}",
                                                        entry.index
                                                    )),
                                                    translate("stash.apply"),
                                                    p,
                                                )
                                                .compact()
                                                .variant(IntButtonVariant::Secondary)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_stash_apply(sel_apply.clone(), cx);
                                                })),
                                            )
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-stash-pop-{}",
                                                        entry.index
                                                    )),
                                                    translate("stash.pop"),
                                                    p,
                                                )
                                                .compact()
                                                .variant(IntButtonVariant::Secondary)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_stash_pop_ref(sel_pop.clone(), cx);
                                                })),
                                            )
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-stash-preview-{}",
                                                        entry.index
                                                    )),
                                                    translate("stash.preview"),
                                                    p,
                                                )
                                                .compact()
                                                .variant(IntButtonVariant::Ghost)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.load_stash_preview(
                                                        sel_preview.clone(),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                IntButton::new(
                                                    SharedString::from(format!(
                                                        "btn-stash-drop-{}",
                                                        entry.index
                                                    )),
                                                    translate("stash.drop"),
                                                    p,
                                                )
                                                .compact()
                                                .variant(IntButtonVariant::Ghost)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_stash_drop(sel_drop.clone(), cx);
                                                })),
                                            ),
                                    )
                            }))
                            .overflow_scrollbar(),
                    ),
                )
            })
            .when(
                (self.commit_panel_tab == 1 || self.commit_panel_tab == 2)
                    && self.patch_preview.is_some(),
                |el| {
                    let preview = self.patch_preview.clone().unwrap();
                    let snippet: String = preview
                        .patch
                        .lines()
                        .take(40)
                        .collect::<Vec<_>>()
                        .join("\n");
                    let body = if snippet.trim().is_empty() {
                        translate("shelf.preview_empty")
                    } else {
                        snippet
                    };
                    el.child(
                        div()
                            .id("patch-preview-drawer")
                            .w_full()
                            .h(p.s(190.0))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .bg(rgb(t.editor_bg))
                            .flex()
                            .flex_col()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .h(p.s(26.0))
                                    .px(p.s(8.0))
                                    .border_b_1()
                                    .border_color(rgb(t.hairline_border))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(p.s(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(p.font(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text_bright))
                                            .truncate()
                                            .child(format!(
                                                "{} ({})",
                                                preview.title,
                                                preview.files.len()
                                            )),
                                    )
                                    .child(
                                        IntIconButton::new(
                                            "btn-close-patch-preview",
                                            "icons/ui/close.svg",
                                            p,
                                        )
                                        .compact()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.patch_preview = None;
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .when(!preview.files.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px(p.s(8.0))
                                        .py(p.s(4.0))
                                        .border_b_1()
                                        .border_color(rgb(t.hairline_border))
                                        .flex()
                                        .flex_wrap()
                                        .gap(p.s(4.0))
                                        .children(preview.files.into_iter().take(6).map(|f| {
                                            div()
                                                .px(p.s(5.0))
                                                .py(p.s(1.0))
                                                .rounded(p.s(3.0))
                                                .bg(rgb(t.hover_surface))
                                                .font_family(p.mono_font.clone())
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(t.text_secondary))
                                                .child(f)
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .id("patch-preview-body")
                                    .flex_1()
                                    .min_h_0()
                                    .p(p.s(6.0))
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_primary))
                                    .overflow_scrollbar()
                                    .child(body),
                            ),
                    )
                },
            )
            .when(self.commit_panel_tab == 0, |el| {
                el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                    div()
                        .id("changes-list-scroll")
                        .size_full()
                        .px(p.s(PANEL_PADDING_X_PX as f32))
                        .py(p.s(PANEL_PADDING_Y_PX as f32))
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .when(total == 0, |el| {
                            el.child(
                                div()
                                    .py(p.s(8.0))
                                    .px(p.s(2.0))
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(translate("changes.empty")),
                            )
                        })
                        .when(total > 0, |el| {
                            el.child(
                                div()
                                    .id("hdr-changes-group")
                                    .h(p.s(graft_ui_shell::ROW_HEIGHT_DEFAULT_PX as f32))
                                    .px(p.s(4.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(4.0))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.changes_group_expanded = !this.changes_group_expanded;
                                        cx.notify();
                                    }))
                                    .child(p.icon(
                                        if self.changes_group_expanded {
                                            "icons/ui/chevron-down.svg"
                                        } else {
                                            "icons/ui/chevron-right.svg"
                                        },
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(
                                        IntCheckbox::new("chk-changes-all", header_check, p)
                                            .label(format!(
                                                "{} ({tracked_total})",
                                                translate("changes.header")
                                            ))
                                            .disabled(tracked_total == 0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                if header_check == CheckState::Checked {
                                                    this.action_unstage_all(cx);
                                                } else {
                                                    this.action_stage_all(cx);
                                                }
                                            })),
                                    ),
                            )
                            .when(self.changes_group_expanded, |d| {
                                d.child(
                                    div()
                                        .pl(p.s(10.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.0))
                                        .children(tracked_rows),
                                )
                            })
                        })
                        .when(untracked_count > 0, |el| {
                            el.child(
                                div()
                                    .id("hdr-unversioned-group")
                                    .h(p.s(graft_ui_shell::ROW_HEIGHT_DEFAULT_PX as f32))
                                    .mt(p.s(4.0))
                                    .px(p.s(4.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(5.0))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.unversioned_group_expanded =
                                            !this.unversioned_group_expanded;
                                        cx.notify();
                                    }))
                                    .child(p.icon(
                                        if self.unversioned_group_expanded {
                                            "icons/ui/chevron-down.svg"
                                        } else {
                                            "icons/ui/chevron-right.svg"
                                        },
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(
                                        div()
                                            .text_size(p.font(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(t.text_secondary))
                                            .child(format!(
                                                "{} ({untracked_count})",
                                                translate("changes.unversioned")
                                            )),
                                    ),
                            )
                            .when(
                                self.unversioned_group_expanded,
                                |d| {
                                    d.child(
                                        div()
                                            .pl(p.s(10.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .children(untracked_rows),
                                    )
                                },
                            )
                        })
                        .overflow_y_scrollbar(),
                ),
            )
            })
            // Bottom IntelliJ Islands Commit Message Composer (`IntTextArea` 72-col guide + History + `IntSplitButton`)
            .when(self.commit_panel_tab == 0, |el| {
                el.child(
                div()
                    .relative()
                    .border_t_1()
                    .border_color(rgb(t.island_border))
                    .pt(p.s(6.0))
                    .pb(p.s(10.0))
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .flex()
                    .flex_col()
                    .gap(p.s(8.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .h(p.s(graft_ui_shell::ROW_HEIGHT_COMPACT_PX as f32))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .child(
                                        IntCheckbox::new("chk-commit-amend", amend_state, p)
                                            .label(translate("changes.commit_amend"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_amend_commit(window, cx);
                                            })),
                                    )
                                    .child(IntDropdown::anchored_popover(
                                        IntIconButton::new(
                                            "btn-commit-history",
                                            "icons/ui/history.svg",
                                            p,
                                        )
                                        .compact()
                                        .has_dropdown()
                                        .active(self.commit_history_open)
                                        .tooltip(translate("changes.commit_history"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.commit_history_open = !this.commit_history_open;
                                            this.commit_split_menu_open = false;
                                            cx.notify();
                                        })),
                                        self.commit_history_open,
                                        false,
                                        28.0,
                                        3,
                                        p,
                                        || {
                                            let list = div()
                                                .id("commit-history-popover-scroll")
                                                .w(p.s(260.0))
                                                .max_h(p.s(200.0))
                                                .flex()
                                                .flex_col()
                                                .gap(p.s(2.0))
                                                .when(commit_history_items.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .px(p.s(8.0))
                                                            .py(p.s(6.0))
                                                            .text_size(p.font(12.0))
                                                            .text_color(rgb(t.text_muted))
                                                            .child(translate(
                                                                "changes.commit_history_empty",
                                                            )),
                                                    )
                                                })
                                                .children(
                                                    commit_history_items
                                                        .into_iter()
                                                        .enumerate()
                                                        .map(|(i, msg)| {
                                                            let fill_msg = msg.clone();
                                                            IntListRow::new(
                                                                format!("commit-hist-{i}"),
                                                                p,
                                                            )
                                                            .height(24)
                                                            .label(msg)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let val = fill_msg.clone();
                                                                    this.commit_input.update(
                                                                        cx,
                                                                        |input, cx| {
                                                                            input.set_value(
                                                                                val, window, cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    this.commit_history_open =
                                                                        false;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                        }),
                                                )
                                                .overflow_scrollbar();
                                            IntDropdown::menu_panel(
                                                "commit-history-popover",
                                                260.0,
                                                p,
                                            )
                                            .child(list)
                                            .into_any_element()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .flex_shrink_0()
                                    .when(staged_any_count > 0, |el| {
                                        el.child(
                                            div()
                                                .text_size(p.font(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(t.git_modified))
                                                .whitespace_nowrap()
                                                .child(format!(
                                                    "{staged_any_count} {}",
                                                    translate("changes.staged_count")
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(t.hairline_border))
                                                .child("·"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .font_family(p.mono_font.clone())
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(if subject_len > 72 {
                                                t.warning
                                            } else {
                                                t.text_muted
                                            }))
                                            .child(format!("{subject_len}/72")),
                                    ),
                            ),
                    )
                    .child(
                        IntTextArea::new("commit-message-area", p)
                            .height(84.0)
                            .focused(self.commit_input.focus_handle(cx).is_focused(window))
                            .column_guide(72)
                            .textarea(&self.commit_input),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(p.s(10.0))
                            .gap_y(p.s(4.0))
                            .child(
                                IntCheckbox::new(
                                    "chk-commit-signoff",
                                    if self.commit_signoff {
                                        CheckState::Checked
                                    } else {
                                        CheckState::Unchecked
                                    },
                                    p,
                                )
                                .label(translate("changes.commit_signoff"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.commit_signoff = !this.commit_signoff;
                                    cx.notify();
                                })),
                            )
                            .child(
                                IntCheckbox::new(
                                    "chk-commit-gpg-sign",
                                    if self.settings.commit_gpg_sign {
                                        CheckState::Checked
                                    } else {
                                        CheckState::Unchecked
                                    },
                                    p,
                                )
                                .label(translate("changes.commit_gpg_sign"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.commit_gpg_sign = !this.settings.commit_gpg_sign;
                                    this.persist_settings();
                                    cx.notify();
                                })),
                            )
                            .child(
                                IntCheckbox::new(
                                    "chk-commit-no-verify",
                                    if self.commit_no_verify {
                                        CheckState::Checked
                                    } else {
                                        CheckState::Unchecked
                                    },
                                    p,
                                )
                                .label(translate("changes.commit_no_verify"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.commit_no_verify = !this.commit_no_verify;
                                    cx.notify();
                                })),
                            )
                            .when_some(self.commit_template_text.clone(), |el, tpl| {
                                el.child(
                                    div()
                                        .id("btn-commit-template")
                                        .cursor_pointer()
                                        .px(p.s(6.0))
                                        .py(p.s(1.0))
                                        .rounded(p.s(4.0))
                                        .border_1()
                                        .border_color(rgb(t.hairline_border))
                                        .bg(rgb(t.editor_bg))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_secondary))
                                        .tooltip(move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(translate(
                                                "changes.commit_template_tooltip",
                                            ))
                                            .build(window, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let val = tpl.clone();
                                            this.commit_input.update(cx, |input, cx| {
                                                input.set_value(val, window, cx);
                                            });
                                            cx.notify();
                                        }))
                                        .child(translate("changes.commit_template")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .child(
                                        IntButton::new(
                                            "btn-commit-now",
                                            translate("changes.commit_now"),
                                            p,
                                        )
                                        .variant(IntButtonVariant::Primary)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.commit_split_menu_open = false;
                                                this.action_commit(false, window, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .flex_shrink_0()
                                            .child(
                                                IntSplitButton::new(
                                                    "btn-commit-push",
                                                    translate("changes.commit_and_push"),
                                                    p,
                                                )
                                                .variant(IntButtonVariant::Secondary)
                                                .on_primary_click(cx.listener(
                                                    |this, _, window, cx| {
                                                        this.commit_split_menu_open = false;
                                                        this.action_commit(true, window, cx);
                                                    },
                                                ))
                                                .on_menu_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.commit_split_menu_open =
                                                        !this.commit_split_menu_open;
                                                    this.commit_history_open = false;
                                                    cx.notify();
                                                })),
                                            )
                                            .when(self.commit_split_menu_open, |el| {
                                                let menu = IntDropdown::menu_panel(
                                                    "commit-split-menu",
                                                    188.0,
                                                    p,
                                                )
                                                .child(
                                                    IntListRow::new("commit-menu-push", p)
                                                        .height(24)
                                                        .leading(p.icon(
                                                            "icons/ui/push.svg",
                                                            IconSize::Sm,
                                                            t.icon_default,
                                                        ))
                                                        .label(translate("changes.commit_and_push"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.commit_split_menu_open = false;
                                                                this.action_commit(
                                                                    true, window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    IntListRow::new("commit-menu-amend-push", p)
                                                        .height(24)
                                                        .leading(p.icon(
                                                            "icons/ui/commit.svg",
                                                            IconSize::Sm,
                                                            t.icon_default,
                                                        ))
                                                        .label(translate("changes.amend_and_push"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.commit_split_menu_open = false;
                                                                this.amend_commit = true;
                                                                this.action_commit(
                                                                    true, window, cx,
                                                                );
                                                            },
                                                        )),
                                                );
                                                el.child(
                                                    deferred(
                                                        div()
                                                            .absolute()
                                                            .bottom(p.s(32.0))
                                                            .left_0()
                                                            .occlude()
                                                            .child(menu),
                                                    )
                                                    .with_priority(3),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                IntIconButton::new(
                                    "btn-commit-options",
                                    "icons/ui/settings.svg",
                                    p,
                                )
                                .compact()
                                .tooltip(translate("settings.title"))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.toggle_settings(cx);
                                    },
                                )),
                            ),
                    )
                    .when_some(self.commit_hook_output.clone(), |el, hook_out| {
                        let failed = self.commit_hook_failed;
                        let expanded = self.commit_hook_output_expanded;
                        let border_col = if failed {
                            t.danger
                        } else {
                            t.hairline_border
                        };
                        let label_col = if failed {
                            t.danger
                        } else {
                            t.text_secondary
                        };
                        let chevron = if expanded {
                            "icons/ui/chevron-down.svg"
                        } else {
                            "icons/ui/chevron-right.svg"
                        };
                        let title = if failed {
                            translate("changes.hook_output_failed")
                        } else {
                            translate("changes.hook_output")
                        };
                        el.child(
                            div()
                                .id("commit-hook-drawer")
                                .mt(p.s(4.0))
                                .rounded(p.s(4.0))
                                .border_1()
                                .border_color(rgb(border_col))
                                .bg(rgb(t.editor_bg))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px(p.s(6.0))
                                        .py(p.s(3.0))
                                        .child(
                                            div()
                                                .id("btn-toggle-hook-output")
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(p.s(4.0))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.commit_hook_output_expanded =
                                                        !this.commit_hook_output_expanded;
                                                    cx.notify();
                                                }))
                                                .child(p.icon(chevron, IconSize::Xs, label_col))
                                                .child(
                                                    div()
                                                        .text_size(p.font(11.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(label_col))
                                                        .truncate()
                                                        .child(title),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("btn-clear-hook-output")
                                                .cursor_pointer()
                                                .px(p.s(4.0))
                                                .rounded(p.s(3.0))
                                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(t.text_muted))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.commit_hook_output = None;
                                                    this.commit_hook_failed = false;
                                                    this.commit_hook_output_expanded = false;
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        ),
                                )
                                .when(expanded, |d| {
                                    d.child(
                                        div()
                                            .id("commit-hook-output-scroll")
                                            .max_h(p.s(132.0))
                                            .px(p.s(8.0))
                                            .py(p.s(6.0))
                                            .border_t_1()
                                            .border_color(rgb(t.hairline_border))
                                            .font_family(p.mono_font.clone())
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.text_primary))
                                            .overflow_scrollbar()
                                            .child(hook_out),
                                    )
                                }),
                        )
                    }),
            )
            })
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
    fn flatten_change_tree<F>(
        &self,
        nodes: &[ChangeTreeNode],
        all_entries: &[FileStatusEntry],
        depth: usize,
        id_prefix: &str,
        p: &IntUiPalette,
        build_file_row: &F,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) where
        F: Fn((usize, &FileStatusEntry), bool, usize, &mut Context<Self>) -> AnyElement,
    {
        let t = p.tokens;
        for (i, node) in nodes.iter().enumerate() {
            match node {
                ChangeTreeNode::Dir {
                    key,
                    label,
                    children,
                    check_state,
                    file_count,
                } => {
                    let expanded = !self.collapsed_change_dirs.contains(key);
                    let toggle_key = key.clone();
                    let (stageable, staged) = collect_subtree_paths(node, all_entries);
                    let dir_check = *check_state;
                    let dir_disabled = stageable.is_empty();
                    let dir_id = format!("dir-{id_prefix}-{depth}-{i}");
                    let chk_id = format!("chk-dir-{id_prefix}-{depth}-{i}");
                    let row = IntListRow::new(dir_id, p)
                        .height(self.shell.row_height_px)
                        .indent(depth)
                        .leading(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(4.0))
                                .child(p.icon(
                                    if expanded {
                                        "icons/ui/chevron-down.svg"
                                    } else {
                                        "icons/ui/chevron-right.svg"
                                    },
                                    IconSize::Xs,
                                    t.text_muted,
                                ))
                                .child(
                                    IntCheckbox::new(chk_id, dir_check, p)
                                        .disabled(dir_disabled)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if dir_check == CheckState::Checked {
                                                this.action_unstage_paths(staged.clone(), cx);
                                            } else {
                                                this.action_stage_paths(stageable.clone(), cx);
                                            }
                                        })),
                                )
                                .child(p.icon("icons/ui/folder.svg", IconSize::Sm, t.icon_default)),
                        )
                        .label(label.clone())
                        .secondary(format!("{file_count}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.collapsed_change_dirs.contains(&toggle_key) {
                                this.collapsed_change_dirs.remove(&toggle_key);
                            } else {
                                this.collapsed_change_dirs.insert(toggle_key.clone());
                            }
                            cx.notify();
                        }))
                        .into_any_element();
                    out.push(row);

                    if expanded {
                        self.flatten_change_tree(
                            children,
                            all_entries,
                            depth + 1,
                            id_prefix,
                            p,
                            build_file_row,
                            out,
                            cx,
                        );
                    }
                }
                ChangeTreeNode::File { idx, .. } => {
                    if let Some(entry) = all_entries.get(*idx) {
                        out.push(build_file_row((*idx, entry), false, depth, cx));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ChangeTreeNode, build_change_tree, collect_subtree_paths, file_check_state,
        split_file_dir_name,
    };
    use graft_git_core::pool::{ChangeKind, FileStatusEntry};
    use graft_ui_shell::components::CheckState;

    fn make_entry(
        path: &str,
        staged: Option<ChangeKind>,
        unstaged: Option<ChangeKind>,
    ) -> FileStatusEntry {
        FileStatusEntry {
            path: path.into(),
            original_path: None,
            staged,
            unstaged,
        }
    }

    #[core::prelude::v1::test]
    fn splits_file_name_and_muted_parent_directory() {
        assert_eq!(
            split_file_dir_name("crates/ui-shell/src/lib.rs"),
            ("lib.rs", Some("crates/ui-shell/src"))
        );
        assert_eq!(split_file_dir_name("README.md"), ("README.md", None));
    }

    #[core::prelude::v1::test]
    fn computes_tri_state_checkbox_for_staged_unstaged_and_mm_files() {
        let staged_only = make_entry("a.rs", Some(ChangeKind::Modified), None);
        let unstaged_only = make_entry("b.rs", None, Some(ChangeKind::Modified));
        let partial_mm = make_entry(
            "c.rs",
            Some(ChangeKind::Modified),
            Some(ChangeKind::Modified),
        );
        assert_eq!(file_check_state(&staged_only), CheckState::Checked);
        assert_eq!(file_check_state(&unstaged_only), CheckState::Unchecked);
        assert_eq!(file_check_state(&partial_mm), CheckState::Indeterminate);
    }

    #[core::prelude::v1::test]
    fn compacts_single_child_directories_and_aggregates_tristate() {
        let entries = [
            make_entry("crates/app/src/a.rs", Some(ChangeKind::Modified), None),
            make_entry("crates/app/src/b.rs", None, Some(ChangeKind::Modified)),
            make_entry("README.md", Some(ChangeKind::Modified), None),
        ];
        let indexed: Vec<(usize, &FileStatusEntry)> = entries.iter().enumerate().collect();
        let tree = build_change_tree(&indexed);
        assert_eq!(tree.len(), 2);
        match &tree[0] {
            ChangeTreeNode::Dir {
                key,
                label,
                check_state,
                file_count,
                children,
            } => {
                assert_eq!(key, "crates/app/src");
                assert_eq!(label, "crates/app/src");
                assert_eq!(*check_state, CheckState::Indeterminate);
                assert_eq!(*file_count, 2);
                assert_eq!(children.len(), 2);
            }
            _ => panic!("expected compacted Dir node first"),
        }
        match &tree[1] {
            ChangeTreeNode::File { name, .. } => assert_eq!(name, "README.md"),
            _ => panic!("expected root File node second"),
        }
    }

    #[core::prelude::v1::test]
    fn subtree_stage_collection_excludes_conflicted_files() {
        let entries = vec![
            make_entry("src/ok.rs", None, Some(ChangeKind::Modified)),
            make_entry(
                "src/conflict.rs",
                Some(ChangeKind::Conflicted),
                Some(ChangeKind::Conflicted),
            ),
        ];
        let indexed: Vec<(usize, &FileStatusEntry)> = entries.iter().enumerate().collect();
        let tree = build_change_tree(&indexed);
        let (stageable, staged) = collect_subtree_paths(&tree[0], &entries);
        assert_eq!(stageable, vec!["src/ok.rs".to_string()]);
        assert!(staged.is_empty());
    }
}
