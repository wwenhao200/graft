// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::config::{COMMIT_COMPOSER_HEIGHT_MAX_PX, COMMIT_COMPOSER_HEIGHT_MIN_PX};
use crate::workbench::{ChangesGroupKind, ChangesSelection, DiffStagedScope, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::ops::{RollbackKind, RollbackTarget};
use graft_git_core::pool::{ChangeKind, FileStatusEntry};
use graft_i18n::translate;
use graft_ui_shell::components::{
    CheckState, IconSize, IntButton, IntButtonVariant, IntCheckbox, IntDropdown, IntIconButton,
    IntListRow, IntPanelHeader, IntPanelTab, IntScrollbar, IntSpeedSearchBar, IntTextArea,
    IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{
    ActivePane, PANEL_PADDING_X_PX, PANEL_PADDING_Y_PX, PANEL_TOOLBAR_HEIGHT_PX,
    TOOLBAR_ICON_GAP_PX, ToolPanel,
};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

/// Clamp the Commit message composer height while preserving at least ~100px for the Changes tree
/// on short viewports (`<= 55%` of available panel height when provided).
pub(crate) fn clamp_commit_composer_height(
    stored_px: u32,
    available_panel_height_px: Option<f32>,
) -> f32 {
    let min_h = COMMIT_COMPOSER_HEIGHT_MIN_PX as f32;
    let max_h = COMMIT_COMPOSER_HEIGHT_MAX_PX as f32;
    let base = (stored_px as f32).clamp(min_h, max_h);
    match available_panel_height_px {
        Some(avail) if avail > 0.0 => {
            let cap = (avail * 0.55).clamp(min_h, max_h);
            base.min(cap)
        }
        _ => base,
    }
}

/// Split `"crates/ui-shell/src/lib.rs"` into `("lib.rs", Some("crates/ui-shell/src"))`.
pub(crate) fn split_file_dir_name(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once(['/', '\\']) {
        Some((dir, name)) if !dir.is_empty() => (name, Some(dir)),
        _ => (path, None),
    }
}

/// Map a file's in-memory commit selection to its checkbox state (IDEA Changelist model:
/// checking a file never mutates Git's staging area until Commit is invoked).
pub(crate) fn file_check_state(
    entry: &FileStatusEntry,
    checked_paths: &HashSet<String>,
) -> CheckState {
    let is_conflicted = entry.staged == Some(ChangeKind::Conflicted)
        || entry.unstaged == Some(ChangeKind::Conflicted);
    let is_ignored = entry.staged.is_none() && entry.unstaged == Some(ChangeKind::Ignored);
    if !is_conflicted && !is_ignored && checked_paths.contains(&entry.path) {
        CheckState::Checked
    } else {
        CheckState::Unchecked
    }
}

/// Side-table metadata for directory rows so `FlattenedChangeRow` stays tiny (`<= 16 bytes`, `Copy`)
/// and 10,000+ file rows don't pay per-directory string/range overhead.
#[derive(Debug, Clone)]
pub(crate) struct FlattenedDirMeta {
    pub(crate) group: ChangesGroupKind,
    pub(crate) depth: u16,
    pub(crate) key: SharedString,
    pub(crate) label: SharedString,
    pub(crate) file_count: usize,
    /// Contiguous slice into `ChangesFlatCache.dir_leaf_entries` holding all non-conflicted
    /// `status_entries` indices beneath this directory.
    pub(crate) leaf_range: Range<usize>,
}

/// Flattened virtual row rendered by `uniform_list` in the Commit tool window.
/// Holds only compact indices (`Copy`, `<= 16 bytes`, zero owned heap allocations).
#[derive(Debug, Clone, Copy)]
pub(crate) enum FlattenedChangeRow {
    Group {
        kind: ChangesGroupKind,
        count: u32,
    },
    Dir {
        dir_idx: u32,
    },
    File {
        depth: u16,
        entry_idx: u32,
        show_parent_dir: bool,
    },
}

/// Cache invalidation key for `ChangesFlatCache` (`O(1)` comparison per render frame).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangesCacheKey {
    pub(crate) status_rev: u64,
    pub(crate) tree_mode: bool,
    pub(crate) show_ignored: bool,
    pub(crate) changes_expanded: bool,
    pub(crate) unversioned_expanded: bool,
    pub(crate) ignored_expanded: bool,
    pub(crate) collapsed_dirs_rev: u64,
    pub(crate) speed_query: Option<String>,
}

/// Cached flat representation of the Commit Changes tree.
/// Rebuilt only when `ChangesCacheKey` changes—never on scroll, hover, focus, checkbox toggle,
/// or Commit Message typing.
#[derive(Debug, Default)]
pub(crate) struct ChangesFlatCache {
    pub(crate) rows: Vec<FlattenedChangeRow>,
    pub(crate) dir_nodes: Vec<FlattenedDirMeta>,
    pub(crate) dir_leaf_entries: Vec<usize>,
    pub(crate) all_dir_keys: Vec<String>,
    pub(crate) tracked_total: usize,
    pub(crate) untracked_total: usize,
    pub(crate) tracked_selectable_indices: Vec<usize>,
    pub(crate) untracked_indices: Vec<usize>,
    pub(crate) matched_file_count: usize,
}

impl ChangesFlatCache {
    /// Estimate heap memory owned directly by this flat cache (bytes) for automated memory-budget
    /// regression tests.
    pub(crate) fn estimated_heap_bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<FlattenedChangeRow>()
            + self.dir_nodes.capacity() * std::mem::size_of::<FlattenedDirMeta>()
            + self
                .dir_nodes
                .iter()
                .map(|d| d.key.len() + d.label.len())
                .sum::<usize>()
            + self.dir_leaf_entries.capacity() * std::mem::size_of::<usize>()
            + self.tracked_selectable_indices.capacity() * std::mem::size_of::<usize>()
            + self.untracked_indices.capacity() * std::mem::size_of::<usize>()
            + self.all_dir_keys.capacity() * std::mem::size_of::<String>()
            + self
                .all_dir_keys
                .iter()
                .map(|s| s.capacity())
                .sum::<usize>()
    }
}

#[derive(Default)]
struct FastRawDirNode {
    subdirs: BTreeMap<String, FastRawDirNode>,
    files: Vec<(usize, String)>,
}

struct FastTreeNode {
    key: String,
    label: String,
    children: Vec<FastTreeChild>,
    file_count: usize,
    leaf_range: Range<usize>,
}

enum FastTreeChild {
    Dir(FastTreeNode),
    File(usize),
}

fn finalize_fast_dir(
    prefix: &str,
    name: String,
    mut raw: FastRawDirNode,
    all_entries: &[FileStatusEntry],
    dir_leaf_entries: &mut Vec<usize>,
) -> FastTreeNode {
    let mut compacted_label = name;
    let mut full_key = if prefix.is_empty() {
        compacted_label.clone()
    } else {
        format!("{prefix}/{compacted_label}")
    };

    while raw.files.is_empty() && raw.subdirs.len() == 1 {
        let (child_name, child_node) = raw.subdirs.into_iter().next().unwrap();
        compacted_label.push('/');
        compacted_label.push_str(&child_name);
        full_key.push('/');
        full_key.push_str(&child_name);
        raw = child_node;
    }

    let leaf_start = dir_leaf_entries.len();
    let mut children = Vec::with_capacity(raw.subdirs.len() + raw.files.len());
    let mut file_count = 0usize;

    for (sub_name, sub_raw) in raw.subdirs {
        let sub = finalize_fast_dir(&full_key, sub_name, sub_raw, all_entries, dir_leaf_entries);
        file_count += sub.file_count;
        children.push(FastTreeChild::Dir(sub));
    }

    raw.files.sort_by(|a, b| a.1.cmp(&b.1));
    for (idx, _) in raw.files {
        file_count += 1;
        if let Some(entry) = all_entries.get(idx) {
            let conflicted = entry.staged == Some(ChangeKind::Conflicted)
                || entry.unstaged == Some(ChangeKind::Conflicted);
            let ignored = entry.staged.is_none() && entry.unstaged == Some(ChangeKind::Ignored);
            if !conflicted && !ignored {
                dir_leaf_entries.push(idx);
            }
        }
        children.push(FastTreeChild::File(idx));
    }

    let leaf_end = dir_leaf_entries.len();
    FastTreeNode {
        key: full_key,
        label: compacted_label,
        children,
        file_count,
        leaf_range: leaf_start..leaf_end,
    }
}

fn flatten_fast_tree(
    children: &[FastTreeChild],
    group: ChangesGroupKind,
    depth: u16,
    collapsed_dirs: &HashSet<String>,
    out: &mut ChangesFlatCache,
) {
    for child in children {
        match child {
            FastTreeChild::Dir(dir) => {
                out.all_dir_keys.push(dir.key.clone());
                let expanded = !collapsed_dirs.contains(&dir.key);
                let dir_idx = out.dir_nodes.len() as u32;
                out.dir_nodes.push(FlattenedDirMeta {
                    group,
                    depth,
                    key: SharedString::from(dir.key.clone()),
                    label: SharedString::from(dir.label.clone()),
                    file_count: dir.file_count,
                    leaf_range: dir.leaf_range.clone(),
                });
                out.rows.push(FlattenedChangeRow::Dir { dir_idx });
                if expanded {
                    flatten_fast_tree(
                        &dir.children,
                        group,
                        depth.saturating_add(1),
                        collapsed_dirs,
                        out,
                    );
                }
            }
            FastTreeChild::File(entry_idx) => {
                out.rows.push(FlattenedChangeRow::File {
                    depth,
                    entry_idx: *entry_idx as u32,
                    show_parent_dir: false,
                });
            }
        }
    }
}

fn append_group_tree(
    group: ChangesGroupKind,
    group_entries: &[usize],
    all_entries: &[FileStatusEntry],
    collapsed_dirs: &HashSet<String>,
    out: &mut ChangesFlatCache,
) {
    let mut root = FastRawDirNode::default();
    for &idx in group_entries {
        let Some(entry) = all_entries.get(idx) else {
            continue;
        };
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
        cursor.files.push((idx, file_name));
    }

    let mut top_children = Vec::with_capacity(root.subdirs.len() + root.files.len());
    for (dir_name, dir_raw) in root.subdirs {
        top_children.push(FastTreeChild::Dir(finalize_fast_dir(
            "",
            dir_name,
            dir_raw,
            all_entries,
            &mut out.dir_leaf_entries,
        )));
    }
    root.files.sort_by(|a, b| a.1.cmp(&b.1));
    for (idx, _) in root.files {
        top_children.push(FastTreeChild::File(idx));
    }
    flatten_fast_tree(&top_children, group, 0, collapsed_dirs, out);
}

/// Compute tri-state checkbox state for a directory's leaf slice with early exit (`O(2)` when mixed).
pub(crate) fn dir_leaf_check_state(
    leaf_indices: &[usize],
    all_entries: &[FileStatusEntry],
    checked_paths: &HashSet<String>,
) -> CheckState {
    if leaf_indices.is_empty() || checked_paths.is_empty() {
        return CheckState::Unchecked;
    }
    let mut saw_checked = false;
    let mut saw_unchecked = false;
    for &idx in leaf_indices {
        let Some(entry) = all_entries.get(idx) else {
            continue;
        };
        if checked_paths.contains(&entry.path) {
            saw_checked = true;
        } else {
            saw_unchecked = true;
        }
        if saw_checked && saw_unchecked {
            return CheckState::Indeterminate;
        }
    }
    if saw_checked {
        CheckState::Checked
    } else {
        CheckState::Unchecked
    }
}

/// Build the cached flat virtual row table for the Commit Changes `uniform_list`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_changes_flat_cache(
    entries: &[FileStatusEntry],
    tree_mode: bool,
    show_ignored: bool,
    changes_expanded: bool,
    unversioned_expanded: bool,
    ignored_expanded: bool,
    collapsed_dirs: &HashSet<String>,
    speed_query: Option<&str>,
) -> ChangesFlatCache {
    let query_lower = speed_query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_ascii_lowercase);

    let mut tracked_visible = Vec::new();
    let mut untracked_visible = Vec::new();
    let mut ignored_visible = Vec::new();
    let mut tracked_total = 0usize;
    let mut untracked_total = 0usize;
    let mut tracked_selectable_indices = Vec::new();
    let mut untracked_indices = Vec::new();

    for (idx, e) in entries.iter().enumerate() {
        let is_ignored = e.staged.is_none() && e.unstaged == Some(ChangeKind::Ignored);
        let is_untracked = e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked);
        let matches_query = match query_lower.as_deref() {
            Some(q) => e.path.to_ascii_lowercase().contains(q),
            None => true,
        };
        if is_ignored {
            if show_ignored && matches_query {
                ignored_visible.push(idx);
            }
        } else if is_untracked {
            untracked_total += 1;
            untracked_indices.push(idx);
            if matches_query {
                untracked_visible.push(idx);
            }
        } else {
            tracked_total += 1;
            let conflicted = e.staged == Some(ChangeKind::Conflicted)
                || e.unstaged == Some(ChangeKind::Conflicted);
            if !conflicted {
                tracked_selectable_indices.push(idx);
            }
            if matches_query {
                tracked_visible.push(idx);
            }
        }
    }

    let matched_file_count =
        tracked_visible.len() + untracked_visible.len() + ignored_visible.len();
    let mut out = ChangesFlatCache {
        rows: Vec::with_capacity(matched_file_count + 3),
        dir_nodes: Vec::new(),
        dir_leaf_entries: Vec::new(),
        all_dir_keys: Vec::new(),
        tracked_total,
        untracked_total,
        tracked_selectable_indices,
        untracked_indices,
        matched_file_count,
    };

    let total_dirty = tracked_total + untracked_total;
    if tracked_total > 0 || (total_dirty > 0 && untracked_visible.is_empty()) {
        out.rows.push(FlattenedChangeRow::Group {
            kind: ChangesGroupKind::Changes,
            count: tracked_total as u32,
        });
        if changes_expanded {
            if tree_mode {
                append_group_tree(
                    ChangesGroupKind::Changes,
                    &tracked_visible,
                    entries,
                    collapsed_dirs,
                    &mut out,
                );
            } else {
                for idx in tracked_visible {
                    out.rows.push(FlattenedChangeRow::File {
                        depth: 0,
                        entry_idx: idx as u32,
                        show_parent_dir: true,
                    });
                }
            }
        }
    }

    if !untracked_visible.is_empty() {
        out.rows.push(FlattenedChangeRow::Group {
            kind: ChangesGroupKind::Unversioned,
            count: untracked_visible.len() as u32,
        });
        if unversioned_expanded {
            if tree_mode {
                append_group_tree(
                    ChangesGroupKind::Unversioned,
                    &untracked_visible,
                    entries,
                    collapsed_dirs,
                    &mut out,
                );
            } else {
                for idx in untracked_visible {
                    out.rows.push(FlattenedChangeRow::File {
                        depth: 0,
                        entry_idx: idx as u32,
                        show_parent_dir: true,
                    });
                }
            }
        }
    }

    if show_ignored && !ignored_visible.is_empty() {
        out.rows.push(FlattenedChangeRow::Group {
            kind: ChangesGroupKind::Ignored,
            count: ignored_visible.len() as u32,
        });
        if ignored_expanded {
            if tree_mode {
                append_group_tree(
                    ChangesGroupKind::Ignored,
                    &ignored_visible,
                    entries,
                    collapsed_dirs,
                    &mut out,
                );
            } else {
                for idx in ignored_visible {
                    out.rows.push(FlattenedChangeRow::File {
                        depth: 0,
                        entry_idx: idx as u32,
                        show_parent_dir: true,
                    });
                }
            }
        }
    }

    out
}

/// Zero-allocation check whether `sel` resolves to at least one rollbackable working-tree entry.
pub(crate) fn has_rollback_target(
    sel: Option<&ChangesSelection>,
    entries: &[FileStatusEntry],
) -> bool {
    let Some(sel) = sel else {
        return false;
    };
    match sel {
        ChangesSelection::Group(ChangesGroupKind::Ignored)
        | ChangesSelection::Dir {
            group: ChangesGroupKind::Ignored,
            ..
        } => false,
        ChangesSelection::Group(ChangesGroupKind::Changes) => entries.iter().any(|e| {
            !(e.staged.is_none()
                && matches!(
                    e.unstaged,
                    Some(ChangeKind::Untracked | ChangeKind::Ignored)
                ))
                && classify_rollback_kind(e).is_some()
        }),
        ChangesSelection::Group(ChangesGroupKind::Unversioned) => entries
            .iter()
            .any(|e| e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked)),
        ChangesSelection::Dir { group, key } => {
            let trimmed = key.trim_end_matches('/');
            entries.iter().any(|e| {
                let norm = e.path.replace('\\', "/");
                let in_dir =
                    norm.starts_with(trimmed) && norm.as_bytes().get(trimmed.len()) == Some(&b'/');
                if !in_dir {
                    return false;
                }
                let in_group = match group {
                    ChangesGroupKind::Changes => {
                        !(e.staged.is_none()
                            && matches!(
                                e.unstaged,
                                Some(ChangeKind::Untracked | ChangeKind::Ignored)
                            ))
                    }
                    ChangesGroupKind::Unversioned => {
                        e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked)
                    }
                    ChangesGroupKind::Ignored => false,
                };
                in_group && classify_rollback_kind(e).is_some()
            })
        }
        ChangesSelection::File(path) => entries
            .iter()
            .find(|e| &e.path == path)
            .is_some_and(|e| classify_rollback_kind(e).is_some()),
    }
}

/// Node in IntelliJ's compacted Directory Tree for the Commit Tool Window.
#[cfg_attr(not(test), allow(dead_code))]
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

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Default)]
struct RawDirNode {
    subdirs: BTreeMap<String, RawDirNode>,
    files: Vec<(usize, String, String, CheckState)>,
}

#[cfg_attr(not(test), allow(dead_code))]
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

#[cfg_attr(not(test), allow(dead_code))]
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

/// Build an IntelliJ-style compacted directory tree from working-tree status entries,
/// computing folder tri-state checkboxes from the in-memory `checked_paths` set.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn build_change_tree(
    entries: &[(usize, &FileStatusEntry)],
    checked_paths: &HashSet<String>,
) -> Vec<ChangeTreeNode> {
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
        cursor.files.push((
            idx,
            file_name,
            entry.path.clone(),
            file_check_state(entry, checked_paths),
        ));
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

/// Collect `(stageable_paths, staged_paths)` beneath a tree node, strictly excluding `Conflicted` files.
#[cfg_attr(not(test), allow(dead_code))]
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

/// Map a filename to a curated 16x16 Int UI file-type icon path (`icons/ui/files/*.svg` or `icons/ui/file.svg`).
pub(crate) fn file_type_icon_path(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "license" | "notice" | ".gitignore" | ".gitattributes" | ".cron-lock"
    ) || lower.ends_with(".lock")
        || lower.ends_with(".txt")
        || lower.ends_with(".log")
    {
        return "icons/ui/files/text.svg";
    }
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "md" | "mdx" | "markdown" => "icons/ui/files/markdown.svg",
        "properties" | "toml" | "yml" | "yaml" | "ini" | "cfg" | "conf" | "env" => {
            "icons/ui/files/config.svg"
        }
        "json" | "jsonc" | "xml" => "icons/ui/files/json.svg",
        "sh" | "bash" | "zsh" | "bat" | "cmd" | "ps1" => "icons/ui/files/shell.svg",
        "java" | "kt" | "kts" | "cs" | "scala" => "icons/ui/files/class.svg",
        "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "cpp" | "cc" | "h" | "hpp"
        | "css" | "scss" | "html" | "sql" | "rb" | "swift" | "php" => "icons/ui/files/code.svg",
        _ => "icons/ui/file.svg",
    }
}

/// Format an IntelliJ-style muted file count without parentheses (e.g. `"1 file"`, `"3 files"`).
pub(crate) fn format_file_count(count: usize) -> String {
    let key = if count == 1 {
        "changes.files_count_one"
    } else {
        "changes.files_count_other"
    };
    translate(key).replace("{count}", &count.to_string())
}

fn change_kind_label(kind: ChangeKind) -> String {
    match kind {
        ChangeKind::Added => translate("changes.status_added"),
        ChangeKind::Modified => translate("changes.status_modified"),
        ChangeKind::Deleted => translate("changes.status_deleted"),
        ChangeKind::Renamed => translate("changes.status_renamed"),
        ChangeKind::Copied => translate("changes.status_copied"),
        ChangeKind::Untracked => translate("changes.status_untracked"),
        ChangeKind::Conflicted => translate("changes.status_conflicted"),
        ChangeKind::Ignored => translate("changes.status_ignored"),
    }
}

fn format_entry_tooltip(entry: &FileStatusEntry) -> String {
    let status = match (entry.staged, entry.unstaged) {
        (Some(s), Some(u)) if s == u => {
            format!(
                "{} ({})",
                change_kind_label(s),
                translate("changes.status_staged")
            )
        }
        (Some(s), Some(u)) => format!(
            "{} ({}) / {}",
            change_kind_label(s),
            translate("changes.status_staged"),
            change_kind_label(u)
        ),
        (Some(s), None) => format!(
            "{} ({})",
            change_kind_label(s),
            translate("changes.status_staged")
        ),
        (None, Some(u)) => change_kind_label(u),
        (None, None) => String::new(),
    };
    if status.is_empty() {
        entry.path.clone()
    } else {
        format!("{} — {status}", entry.path)
    }
}

fn classify_rollback_kind(entry: &FileStatusEntry) -> Option<RollbackKind> {
    if entry.staged == Some(ChangeKind::Conflicted)
        || entry.unstaged == Some(ChangeKind::Conflicted)
    {
        return None;
    }
    if entry.staged.is_none() && entry.unstaged == Some(ChangeKind::Ignored) {
        return None;
    }
    if entry.staged.is_none() && entry.unstaged == Some(ChangeKind::Untracked) {
        return Some(RollbackKind::DeleteUntracked);
    }
    if entry.staged == Some(ChangeKind::Renamed) && entry.original_path.is_some() {
        return Some(RollbackKind::RevertRename);
    }
    if entry.staged == Some(ChangeKind::Added) {
        return Some(RollbackKind::UnstageAdded);
    }
    Some(RollbackKind::TrackedToHead)
}

fn entry_to_rollback_target(entry: &FileStatusEntry) -> Option<RollbackTarget> {
    classify_rollback_kind(entry).map(|kind| RollbackTarget {
        path: entry.path.clone(),
        original_path: if kind == RollbackKind::RevertRename {
            entry.original_path.clone()
        } else {
            None
        },
        kind,
    })
}

/// Resolve rollback targets from the active Commit tree selection, strictly excluding ignored and conflicted entries.
pub(crate) fn resolve_rollback_targets(
    sel: Option<&ChangesSelection>,
    entries: &[FileStatusEntry],
) -> Vec<RollbackTarget> {
    let Some(sel) = sel else {
        return Vec::new();
    };
    match sel {
        ChangesSelection::Group(ChangesGroupKind::Ignored)
        | ChangesSelection::Dir {
            group: ChangesGroupKind::Ignored,
            ..
        } => Vec::new(),
        ChangesSelection::Group(ChangesGroupKind::Changes) => entries
            .iter()
            .filter(|e| {
                !(e.staged.is_none()
                    && matches!(
                        e.unstaged,
                        Some(ChangeKind::Untracked | ChangeKind::Ignored)
                    ))
            })
            .filter_map(entry_to_rollback_target)
            .collect(),
        ChangesSelection::Group(ChangesGroupKind::Unversioned) => entries
            .iter()
            .filter(|e| e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked))
            .map(|e| RollbackTarget {
                path: e.path.clone(),
                original_path: None,
                kind: RollbackKind::DeleteUntracked,
            })
            .collect(),
        ChangesSelection::Dir { group, key } => {
            let prefix = format!("{}/", key.trim_end_matches('/'));
            entries
                .iter()
                .filter(|e| {
                    let norm = e.path.replace('\\', "/");
                    let in_dir = norm.starts_with(&prefix);
                    let in_group = match group {
                        ChangesGroupKind::Changes => {
                            !(e.staged.is_none()
                                && matches!(
                                    e.unstaged,
                                    Some(ChangeKind::Untracked | ChangeKind::Ignored)
                                ))
                        }
                        ChangesGroupKind::Unversioned => {
                            e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked)
                        }
                        ChangesGroupKind::Ignored => false,
                    };
                    in_dir && in_group
                })
                .filter_map(entry_to_rollback_target)
                .collect()
        }
        ChangesSelection::File(path) => entries
            .iter()
            .find(|e| &e.path == path)
            .and_then(entry_to_rollback_target)
            .into_iter()
            .collect(),
    }
}

fn file_icon_color(file_name: &str, is_ignored: bool, p: &IntUiPalette) -> u32 {
    let t = p.tokens;
    if is_ignored {
        return t.text_muted;
    }
    match file_type_icon_path(file_name) {
        "icons/ui/files/markdown.svg" | "icons/ui/files/class.svg" => t.git_modified,
        _ => t.icon_default,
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
        Some(ChangeKind::Ignored) => t.text_muted,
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
        let window_active = window.is_window_active();
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let tree_mode = self.state.changes_tree_view;
        let show_ignored = self.state.changes_show_ignored;
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);

        // Read pre-computed flat row cache (`O(1)` Arc clone; zero tree rebuilds on scroll/hover/typing).
        let cache = Arc::clone(&self.changes_tree.flat_cache);
        let tracked_total = cache.tracked_total;
        let total = cache.tracked_total + cache.untracked_total;
        let matched = cache.matched_file_count;
        let effective_sel = self
            .changes_tree
            .selected_node
            .clone()
            .or_else(|| self.selected_file_path.clone().map(ChangesSelection::File));
        let rollback_enabled = has_rollback_target(effective_sel.as_ref(), entries);
        let has_diff_target = total > 0 || self.selected_file_path.is_some();
        let locate_enabled = self.opened_file_in_changes_path().is_some();

        let amend_state = if self.commit_composer.amend_commit {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let vp_h = f32::from(window.viewport_size().height);
        let bottom_dock_h = if self.shell.active_bottom_panel.is_some() {
            self.shell.docks.bottom_height_px as f32
        } else {
            0.0
        };
        let avail_panel_h_window = (vp_h - bottom_dock_h - p.s_f32(140.0)).max(p.s_f32(220.0));
        let avail_panel_h_logical = avail_panel_h_window / p.ui_scale().max(0.5);
        let effective_composer_h = clamp_commit_composer_height(
            self.state.commit_composer_height_px,
            Some(avail_panel_h_logical),
        );
        let recent_commits_for_amend: Vec<(String, String)> =
            if self.commit_composer.amend_target_open {
                self.workbench
                    .commits
                    .iter()
                    .take(10)
                    .map(|c| {
                        let short: String = c.oid.chars().take(7).collect();
                        (short, c.summary.trim().to_string())
                    })
                    .collect()
            } else {
                Vec::new()
            };
        let composer_has_text = !self
            .commit_composer
            .input
            .read(cx)
            .value()
            .trim()
            .is_empty();
        let is_dragging_composer = self.commit_composer.drag_start.is_some();

        let commit_history_items = if self.commit_composer.history_open {
            self.recent_commit_messages()
        } else {
            Vec::new()
        };

        let show_dynamic_tabs =
            !self.repo_data.shelves.is_empty() || self.commit_composer.panel_tab != 0;
        let shelf_count = self.repo_data.shelves.len();
        let stash_count = self.repo_data.stashes.len();
        let more_menu_btn = IntDropdown::anchored_popover(
            div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    IntIconButton::new("btn-commit-more", "icons/ui/more-vertical.svg", p)
                        .toolbar()
                        .active(self.commit_composer.more_menu_open)
                        .tooltip(translate("changes.more_options"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            let next = !this.commit_composer.more_menu_open;
                            this.close_transient_popovers();
                            this.commit_composer.more_menu_open = next;
                            cx.notify();
                        })),
                ),
            self.commit_composer.more_menu_open,
            true,
            30.0,
            4,
            p,
            || {
                let active_tab = self.commit_composer.panel_tab;
                let check_slot = |checked: bool| {
                    div()
                        .w(p.s(14.0))
                        .h(p.s(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(checked, |el| {
                            el.child(p.icon("icons/ui/check.svg", IconSize::Xs, t.accent))
                        })
                };
                let shelf_label = if shelf_count > 0 {
                    format!("{} ({shelf_count})", translate("changes.tab_shelf"))
                } else {
                    translate("changes.tab_shelf")
                };
                let stash_label = if stash_count > 0 {
                    format!("{} ({stash_count})", translate("changes.tab_stash"))
                } else {
                    translate("changes.tab_stash")
                };
                IntDropdown::menu_panel("commit-more-popover", 188.0, p)
                    .child(
                        IntListRow::new("commit-more-tab-commit", p)
                            .height(24)
                            .leading(check_slot(active_tab == 0))
                            .label(translate("changes.tab_commit"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.commit_composer.panel_tab = 0;
                                this.commit_composer.more_menu_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        IntListRow::new("commit-more-tab-shelf", p)
                            .height(24)
                            .leading(check_slot(active_tab == 1))
                            .label(shelf_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.commit_composer.panel_tab = 1;
                                this.commit_composer.more_menu_open = false;
                                this.load_shelves(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        IntListRow::new("commit-more-tab-stash", p)
                            .height(24)
                            .leading(check_slot(active_tab == 2))
                            .label(stash_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.commit_composer.panel_tab = 2;
                                this.commit_composer.more_menu_open = false;
                                this.load_stashes(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .my(p.s(4.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        IntListRow::new("commit-more-shelve-action", p)
                            .height(24)
                            .leading(p.icon("icons/ui/stash.svg", IconSize::Sm, t.icon_default))
                            .label(translate("changes.shelve_or_stash"))
                            .disabled(tracked_total == 0)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.commit_composer.more_menu_open = false;
                                let paths = this.checked_paths_for_shelve();
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::ShelveChanges { paths },
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        IntListRow::new("commit-more-stash-action", p)
                            .height(24)
                            .leading(p.icon("icons/ui/stash.svg", IconSize::Sm, t.icon_default))
                            .label(translate("toolbar.stash"))
                            .disabled(total == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.commit_composer.more_menu_open = false;
                                this.action_stash(cx);
                            })),
                    )
                    .into_any_element()
            },
        );

        let mut panel_header = IntPanelHeader::new(translate("changes.tab_commit"), p)
            .active(pane_active)
            .window_active(window_active)
            .action(more_menu_btn)
            .on_collapse(
                "Hide",
                cx.listener(|this, _, _, cx| {
                    this.shell.active_left_panel = None;
                    cx.notify();
                }),
            );
        if show_dynamic_tabs {
            panel_header = panel_header.tab(
                IntPanelTab::new(
                    "commit-tab-commit",
                    translate("changes.tab_commit"),
                    self.commit_composer.panel_tab == 0,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.commit_composer.panel_tab = 0;
                    cx.notify();
                })),
            );
            if !self.repo_data.shelves.is_empty() || self.commit_composer.panel_tab == 1 {
                panel_header = panel_header.tab(
                    IntPanelTab::new(
                        "commit-tab-shelf",
                        translate("changes.tab_shelf"),
                        self.commit_composer.panel_tab == 1,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.commit_composer.panel_tab = 1;
                        this.load_shelves(cx);
                        cx.notify();
                    })),
                );
            }
            if self.commit_composer.panel_tab == 2 {
                panel_header = panel_header.tab(
                    IntPanelTab::new(
                        "commit-tab-stash",
                        translate("changes.tab_stash"),
                        self.commit_composer.panel_tab == 2,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.commit_composer.panel_tab = 2;
                        this.load_stashes(cx);
                        cx.notify();
                    })),
                );
            }
        }

        let dir_shortcut = if cfg!(target_os = "macos") {
            "⌥⌘P"
        } else {
            "Ctrl+Alt+P"
        };
        let view_options_btn = IntDropdown::anchored_popover(
            div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    IntIconButton::new("btn-changes-view-options", "icons/ui/eye.svg", p)
                        .toolbar()
                        .has_dropdown()
                        .active(self.changes_tree.view_options_open)
                        .tooltip(translate("changes.view_options"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            let next = !this.changes_tree.view_options_open;
                            this.close_transient_popovers();
                            this.changes_tree.view_options_open = next;
                            cx.notify();
                        })),
                ),
            self.changes_tree.view_options_open,
            false,
            30.0,
            4,
            p,
            || {
                let check_slot = |checked: bool| {
                    div()
                        .w(p.s(14.0))
                        .h(p.s(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(checked, |el| {
                            el.child(p.icon("icons/ui/check.svg", IconSize::Xs, t.accent))
                        })
                };
                IntDropdown::menu_panel("changes-view-options-popover", 212.0, p)
                    .child(
                        div()
                            .px(p.s(8.0))
                            .py(p.s(3.0))
                            .text_size(p.font(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text_muted))
                            .child(translate("changes.group_by")),
                    )
                    .child(
                        IntListRow::new("btn-view-opt-group-dir", p)
                            .height(24)
                            .leading(check_slot(tree_mode))
                            .label(translate("changes.group_by_directory"))
                            .trailing(
                                div()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(dir_shortcut),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.changes_tree.view_options_open = false;
                                this.toggle_changes_tree_view(cx);
                            })),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .my(p.s(4.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        div()
                            .px(p.s(8.0))
                            .py(p.s(3.0))
                            .text_size(p.font(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text_muted))
                            .child(translate("changes.show_section")),
                    )
                    .child(
                        IntListRow::new("btn-view-opt-show-ignored", p)
                            .height(24)
                            .leading(check_slot(show_ignored))
                            .label(translate("changes.show_ignored"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.changes_tree.view_options_open = false;
                                this.toggle_changes_show_ignored(cx);
                            })),
                    )
                    .into_any_element()
            },
        );

        div()
            .id("changes-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                let _ = this.close_transient_popovers();
                cx.notify();
            }))
            // IntelliJ Islands Commit Header (Option A: clean `Commit  ⋮ —`, dynamic Shelf/Stash tabs when needed)
            .child(panel_header)
            // IntelliJ IDEA Commit Action Toolbar (divider-free, matching reference screenshot)
            .child(
                div()
                    .h(p.s(PANEL_TOOLBAR_HEIGHT_PX as f32))
                    .w_full()
                    .px(p.s(PANEL_PADDING_X_PX as f32))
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
                        IntIconButton::new("btn-changes-rollback", "icons/ui/rollback.svg", p)
                            .toolbar()
                            .disabled(!rollback_enabled)
                            .tooltip(translate("changes.rollback"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let entries = this
                                    .workbench
                                    .active_context()
                                    .map(|c| c.status_entries.as_slice())
                                    .unwrap_or(&[]);
                                let sel = this.changes_tree.selected_node.clone().or_else(|| {
                                    this.selected_file_path
                                        .clone()
                                        .map(ChangesSelection::File)
                                });
                                let targets = resolve_rollback_targets(sel.as_ref(), entries);
                                if !targets.is_empty() {
                                    this.modals.pending_confirm =
                                        Some(crate::workbench::PendingConfirm::DiscardFiles {
                                            targets,
                                        });
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-diff-preview", "icons/ui/diff.svg", p)
                            .toolbar()
                            .disabled(!has_diff_target)
                            .tooltip(translate("diff.title"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let target = match &this.changes_tree.selected_node {
                                    Some(ChangesSelection::File(p)) => Some(p.clone()),
                                    _ => this.selected_file_path.clone().or_else(|| {
                                        this.workbench.active_context().and_then(|c| {
                                            c.status_entries
                                                .iter()
                                                .find(|e| {
                                                    !(e.staged.is_none()
                                                        && e.unstaged == Some(ChangeKind::Ignored))
                                                })
                                                .map(|e| e.path.clone())
                                        })
                                    }),
                                };
                                if let Some(path) = target {
                                    this.select_working_file(
                                        path.clone(),
                                        DiffStagedScope::Unstaged,
                                        window,
                                        cx,
                                    );
                                    this.open_working_diff_tab(path, cx);
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-shelve", "icons/ui/stash.svg", p)
                            .toolbar()
                            .disabled(tracked_total == 0)
                            .tooltip(translate("changes.shelve_or_stash"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let paths = this.checked_paths_for_shelve();
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::ShelveChanges { paths },
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(view_options_btn)
                    .child(
                        div()
                            .w(px(1.0))
                            .h(p.s(14.0))
                            .mx(p.s(4.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        IntIconButton::new("btn-changes-locate", "icons/ui/locate.svg", p)
                            .toolbar()
                            .disabled(!locate_enabled)
                            .tooltip(translate("changes.locate_opened_file"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_opened_file_in_changes(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-expand-all", "icons/ui/expand-all.svg", p)
                            .toolbar()
                            .tooltip(translate("changes.expand_all"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.changes_tree.changes_group_expanded = true;
                                this.changes_tree.unversioned_group_expanded = true;
                                if this.state.changes_show_ignored {
                                    this.changes_tree.ignored_group_expanded = true;
                                }
                                if !this.changes_tree.collapsed_dirs.is_empty() {
                                    this.changes_tree.collapsed_dirs.clear();
                                    this.changes_tree.collapsed_dirs_rev =
                                        this.changes_tree.collapsed_dirs_rev.wrapping_add(1);
                                }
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let all_keys = &this.changes_tree.flat_cache.all_dir_keys;
                            let had_open_dirs = tree_mode
                                && all_keys
                                    .iter()
                                    .any(|k| !this.changes_tree.collapsed_dirs.contains(k));
                            if had_open_dirs {
                                for k in all_keys.clone() {
                                    this.changes_tree.collapsed_dirs.insert(k);
                                }
                                this.changes_tree.collapsed_dirs_rev =
                                    this.changes_tree.collapsed_dirs_rev.wrapping_add(1);
                            } else {
                                this.changes_tree.changes_group_expanded = false;
                                this.changes_tree.unversioned_group_expanded = false;
                                this.changes_tree.ignored_group_expanded = false;
                            }
                            cx.notify();
                        })),
                    ),
            )
            // Official IntelliJ Commit Tree (`Changes` + separate `Unversioned Files` node), Shelf, or Stash Browser tab
            .when(self.commit_composer.panel_tab == 1, |el| {
                let shelves = self.repo_data.shelves.as_slice();
                let checked_count = self.changes_tree.checked_paths.len();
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
                                    .when(checked_count > 0, |row| {
                                        row.child(
                                            IntButton::new(
                                                "btn-shelf-save-staged",
                                                format!(
                                                    "{} ({checked_count})",
                                                    translate("shelf.shelve_checked")
                                                ),
                                                p,
                                            )
                                            .compact()
                                            .variant(IntButtonVariant::Ghost)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let paths = this.checked_paths_for_shelve();
                                                this.open_text_prompt(
                                                    crate::workbench::PendingTextPrompt::ShelveChanges {
                                                        paths,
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
                            .children(shelves.iter().enumerate().map(|(idx, entry)| {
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
                                                    .child(entry.name.clone()),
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
            .when(self.commit_composer.panel_tab == 2, |el| {
                let stashes = self.repo_data.stashes.as_slice();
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
                            .children(stashes.iter().map(|entry| {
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
                                            .child(entry.message.clone()),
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
                (self.commit_composer.panel_tab == 1 || self.commit_composer.panel_tab == 2)
                    && self.modals.patch_preview.is_some(),
                |el| {
                    let Some(preview) = self.modals.patch_preview.as_ref() else {
                        return el;
                    };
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
                                            this.modals.patch_preview = None;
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
                                        .children(preview.files.iter().take(6).map(|f| {
                                            div()
                                                .px(p.s(5.0))
                                                .py(p.s(1.0))
                                                .rounded(p.s(3.0))
                                                .bg(rgb(t.hover_surface))
                                                .font_family(p.mono_font.clone())
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(t.text_secondary))
                                                .child(f.clone())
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
            .when(self.commit_composer.panel_tab == 0, |el| {
                let total_virtual_rows = cache.rows.len();
                let cache_for_list = Arc::clone(&cache);
                let p_list = p.clone();
                let row_height_px = self.shell.row_height_px;
                el.child(
                    div()
                        .id("changes-list-scroll")
                        .relative()
                        .w_full()
                        .min_w_0()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .when(total_virtual_rows == 0, |empty_el| {
                            empty_el.child(
                                div()
                                    .px(p.s(PANEL_PADDING_X_PX as f32 + 2.0))
                                    .py(p.s(12.0))
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(translate("changes.empty")),
                            )
                        })
                        .when(total_virtual_rows > 0, |list_el| {
                            list_el
                                .child(
                                    uniform_list(
                                        "changes-tree-vlist",
                                        total_virtual_rows,
                                        cx.processor(
                                            move |this, range: Range<usize>, _window, cx| {
                                                let t = p_list.tokens;
                                                let entries = this
                                                    .workbench
                                                    .active_context()
                                                    .map(|c| c.status_entries.as_slice())
                                                    .unwrap_or(&[]);
                                                let mut out = Vec::with_capacity(range.len());
                                                for row_idx in range {
                                                    let Some(vrow) =
                                                        cache_for_list.rows.get(row_idx)
                                                    else {
                                                        continue;
                                                    };
                                                    out.push(this.render_virtual_change_row(
                                                        row_idx,
                                                        vrow,
                                                        &cache_for_list,
                                                        entries,
                                                        row_height_px,
                                                        pane_id,
                                                        pane_active,
                                                        speed_active,
                                                        &p_list,
                                                        t,
                                                        cx,
                                                    ));
                                                }
                                                out
                                            },
                                        ),
                                    )
                                    .size_full()
                                    .px(p.s(PANEL_PADDING_X_PX as f32))
                                    .py(p.s(PANEL_PADDING_Y_PX as f32))
                                    .track_scroll(&self.changes_tree.scroll_handle),
                                )
                                .child(IntScrollbar::vertical(&self.changes_tree.scroll_handle))
                        }),
                )
            })
            // Resizable horizontal splitter + IntelliJ IDEA Commit Message Composer
            .when(self.commit_composer.panel_tab == 0, |el| {
                let head_summary_for_actions = self
                    .workbench
                    .commits
                    .first()
                    .map(|c| c.summary.trim().to_string())
                    .filter(|s| !s.is_empty());
                let commit_tpl_for_actions = self.commit_composer.template_text.clone();
                let can_commit = self.commit_composer.amend_commit || self.shell.status.dirty_files > 0;
                let commit_btn_variant = if pane_active && can_commit {
                    IntButtonVariant::Primary
                } else {
                    IntButtonVariant::Secondary
                };
                let drag_scale = p.ui_scale();
                let drag_start_h = effective_composer_h.round() as u32;
                el.child(
                    div()
                        .id("commit-composer-splitter")
                        .w_full()
                        .h(p.s(6.0))
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .cursor_row_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.start_commit_composer_drag(
                                    f32::from(ev.position.y),
                                    drag_start_h,
                                    drag_scale,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(if is_dragging_composer { 2.0 } else { 1.0 }))
                                .bg(rgb(if is_dragging_composer {
                                    t.accent
                                } else {
                                    t.island_border
                                })),
                        ),
                )
                .child(
                div()
                    .relative()
                    .h(p.s(effective_composer_h))
                    .pt(p.s(4.0))
                    .pb(p.s(10.0))
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .flex()
                    .flex_col()
                    .gap(p.s(8.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .h(p.s(graft_ui_shell::ROW_HEIGHT_DEFAULT_PX as f32))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .flex_shrink_0()
                            .child(
                                IntCheckbox::new("chk-commit-amend", amend_state, p)
                                    .label(translate("changes.commit_amend"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_amend_commit(window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .id("btn-commit-amend-target")
                                            .h(p.s(22.0))
                                            .px(p.s(3.0))
                                            .rounded(p.s(4.0))
                                            .flex()
                                            .items_center()
                                            .gap(p.s(2.0))
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                let next = !this.commit_composer.amend_target_open;
                                                this.close_transient_popovers();
                                                this.commit_composer.amend_target_open = next;
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .text_size(p.font(13.0))
                                                    .text_color(rgb(t.link))
                                                    .whitespace_nowrap()
                                                    .child(translate("changes.last_commit")),
                                            )
                                            .child(p.icon(
                                                "icons/ui/chevron-down.svg",
                                                IconSize::Xs,
                                                t.text_secondary,
                                            )),
                                    )
                                    .when(self.commit_composer.amend_target_open, |el| {
                                        let list = div()
                                            .id("commit-amend-target-scroll")
                                            .w(p.s(272.0))
                                            .max_h(p.s(220.0))
                                            .flex()
                                            .flex_col()
                                            .gap(p.s(2.0))
                                            .child(
                                                div()
                                                    .px(p.s(8.0))
                                                    .py(p.s(3.0))
                                                    .text_size(p.font(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(t.text_muted))
                                                    .child(translate("changes.recent_commits")),
                                            )
                                            .when(recent_commits_for_amend.is_empty(), |d| {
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
                                                recent_commits_for_amend
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(i, (short_oid, summary))| {
                                                        let fill_msg = summary.clone();
                                                        let prefix = if i == 0 {
                                                            format!("HEAD · {short_oid}")
                                                        } else {
                                                            short_oid
                                                        };
                                                        IntListRow::new(
                                                            format!("commit-amend-item-{i}"),
                                                            p,
                                                        )
                                                        .height(24)
                                                        .leading(
                                                            div()
                                                                .font_family(p.mono_font.clone())
                                                                .text_size(p.font(11.0))
                                                                .text_color(rgb(if i == 0 {
                                                                    t.accent
                                                                } else {
                                                                    t.text_muted
                                                                }))
                                                                .child(prefix),
                                                        )
                                                        .label(summary)
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.commit_composer.amend_target_open =
                                                                    false;
                                                                if i == 0 {
                                                                    this.load_head_commit_message_into_composer(
                                                                        true, cx,
                                                                    );
                                                                } else {
                                                                    let val = fill_msg.clone();
                                                                    this.commit_composer.input.update(
                                                                        cx,
                                                                        |input, cx| {
                                                                            input.set_value(
                                                                                val, window, cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                    }),
                                            )
                                            .overflow_scrollbar();
                                        let menu = IntDropdown::menu_panel(
                                            "commit-amend-target-popover",
                                            272.0,
                                            p,
                                        )
                                        .child(list);
                                        el.child(
                                            deferred(
                                                div()
                                                    .absolute()
                                                    .bottom(p.s(26.0))
                                                    .left_0()
                                                    .occlude()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .child(menu),
                                            )
                                            .with_priority(3),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .child(
                                                IntIconButton::new(
                                                    "btn-commit-history",
                                                    "icons/ui/history.svg",
                                                    p,
                                                )
                                                .compact()
                                                .active(self.commit_composer.history_open)
                                                .tooltip(translate("changes.commit_history"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    let next = !this.commit_composer.history_open;
                                                    this.close_transient_popovers();
                                                    this.commit_composer.history_open = next;
                                                    cx.notify();
                                                })),
                                            ),
                                    )
                                    .when(self.commit_composer.history_open, |el| {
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
                                                                this.commit_composer.input.update(
                                                                    cx,
                                                                    |input, cx| {
                                                                        input.set_value(
                                                                            val, window, cx,
                                                                        );
                                                                    },
                                                                );
                                                                this.commit_composer.history_open = false;
                                                                cx.notify();
                                                            },
                                                        ))
                                                    }),
                                            )
                                            .overflow_scrollbar();
                                        let menu = IntDropdown::menu_panel(
                                            "commit-history-popover",
                                            260.0,
                                            p,
                                        )
                                        .child(list);
                                        el.child(
                                            deferred(
                                                div()
                                                    .absolute()
                                                    .bottom(p.s(26.0))
                                                    .left_0()
                                                    .occlude()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .child(menu),
                                            )
                                            .with_priority(3),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .child(
                                                IntIconButton::new(
                                                    "btn-commit-msg-actions",
                                                    "icons/ui/edit.svg",
                                                    p,
                                                )
                                                .compact()
                                                .has_dropdown()
                                                .active(self.commit_composer.msg_actions_open)
                                                .tooltip(translate("changes.message_actions"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    let next = !this.commit_composer.msg_actions_open;
                                                    this.close_transient_popovers();
                                                    this.commit_composer.msg_actions_open = next;
                                                    cx.notify();
                                                })),
                                            ),
                                    )
                                    .when(self.commit_composer.msg_actions_open, |el| {
                                        let tpl_opt = commit_tpl_for_actions.clone();
                                        let has_tpl = tpl_opt.is_some();
                                        let last_opt = head_summary_for_actions.clone();
                                        let has_last = last_opt.is_some();
                                        let menu = IntDropdown::menu_panel(
                                            "commit-msg-actions-popover",
                                            212.0,
                                            p,
                                        )
                                        .child(
                                            IntListRow::new("commit-msg-act-template", p)
                                                .height(24)
                                                .label(translate("changes.commit_template"))
                                                .disabled(!has_tpl)
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.commit_composer.msg_actions_open = false;
                                                        if let Some(tpl) = tpl_opt.clone() {
                                                            this.commit_composer.input.update(
                                                                cx,
                                                                |input, cx| {
                                                                    input.set_value(
                                                                        tpl, window, cx,
                                                                    );
                                                                },
                                                            );
                                                        }
                                                        cx.notify();
                                                    },
                                                )),
                                        )
                                        .child(
                                            IntListRow::new("commit-msg-act-last", p)
                                                .height(24)
                                                .label(translate(
                                                    "changes.load_last_commit_message",
                                                ))
                                                .disabled(!has_last)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.commit_composer.msg_actions_open = false;
                                                    this.load_head_commit_message_into_composer(
                                                        false, cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            IntListRow::new("commit-msg-act-clear", p)
                                                .height(24)
                                                .label(translate("changes.clear_commit_message"))
                                                .disabled(!composer_has_text)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.commit_composer.msg_actions_open = false;
                                                    this.commit_composer.input.update(cx, |input, cx| {
                                                        input.set_value("", window, cx);
                                                    });
                                                    cx.notify();
                                                })),
                                        );
                                        el.child(
                                            deferred(
                                                div()
                                                    .absolute()
                                                    .bottom(p.s(26.0))
                                                    .left_0()
                                                    .occlude()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .child(menu),
                                            )
                                            .with_priority(3),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        IntTextArea::new("commit-message-area", p)
                            .flex_fill()
                            .monospace(true)
                            .focused(self.commit_composer.input.focus_handle(cx).is_focused(window))
                            .column_guide(72)
                            .textarea(&self.commit_composer.input),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.s(6.0))
                            .flex_shrink_0()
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
                                        .variant(commit_btn_variant)
                                        .disabled(!can_commit)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.close_transient_popovers();
                                                this.action_commit_with_checks(false, window, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        IntButton::new(
                                            "btn-commit-push",
                                            translate("changes.commit_and_push_ellipsis"),
                                            p,
                                        )
                                        .variant(IntButtonVariant::Secondary)
                                        .disabled(!can_commit)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.close_transient_popovers();
                                                this.action_commit_with_checks(true, window, cx);
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                IntIconButton::new(
                                    "btn-commit-options",
                                    "icons/ui/settings.svg",
                                    p,
                                )
                                .toolbar()
                                .active(self.commit_composer.options_open)
                                .tooltip(translate("changes.commit_options"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    let next = !this.commit_composer.options_open;
                                    this.close_transient_popovers();
                                    this.commit_composer.options_open = next;
                                    cx.notify();
                                })),
                            ),
                    )
                    .when_some(self.commit_composer.hook_output.clone(), |el, hook_out| {
                        let failed = self.commit_composer.hook_failed;
                        let expanded = self.commit_composer.hook_output_expanded;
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
                                                    this.commit_composer.hook_output_expanded =
                                                        !this.commit_composer.hook_output_expanded;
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
                                                    this.commit_composer.hook_output = None;
                                                    this.commit_composer.hook_failed = false;
                                                    this.commit_composer.hook_output_expanded = false;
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

    /// Render a single visible virtual row inside `uniform_list` (`O(1)` per visible row).
    #[allow(clippy::too_many_arguments)]
    fn render_virtual_change_row(
        &self,
        row_idx: usize,
        vrow: &FlattenedChangeRow,
        cache: &ChangesFlatCache,
        entries: &[FileStatusEntry],
        row_height_px: u32,
        pane_id: ActivePane,
        pane_active: bool,
        speed_active: bool,
        p: &IntUiPalette,
        t: graft_theme_intui::IntUiTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match vrow {
            FlattenedChangeRow::Group { kind, count } => {
                let kind = *kind;
                let expanded = match kind {
                    ChangesGroupKind::Changes => self.changes_tree.changes_group_expanded,
                    ChangesGroupKind::Unversioned => self.changes_tree.unversioned_group_expanded,
                    ChangesGroupKind::Ignored => self.changes_tree.ignored_group_expanded,
                };
                let selected = matches!(
                    self.changes_tree.selected_node,
                    Some(ChangesSelection::Group(g)) if g == kind
                );
                let (row_id, toggle_id, chk_id, label_text, label_weight, label_col) = match kind {
                    ChangesGroupKind::Changes => (
                        "hdr-changes-group",
                        "btn-toggle-changes-group",
                        Some("chk-changes-all"),
                        translate("changes.header"),
                        Some(FontWeight::SEMIBOLD),
                        if selected && pane_active {
                            t.text_bright
                        } else {
                            t.text_primary
                        },
                    ),
                    ChangesGroupKind::Unversioned => (
                        "hdr-unversioned-group",
                        "btn-toggle-unversioned-group",
                        Some("chk-unversioned-all"),
                        translate("changes.unversioned"),
                        None,
                        if selected && pane_active {
                            t.text_bright
                        } else {
                            t.text_primary
                        },
                    ),
                    ChangesGroupKind::Ignored => (
                        "hdr-ignored-group",
                        "btn-toggle-ignored-group",
                        None,
                        translate("changes.ignored"),
                        None,
                        t.text_muted,
                    ),
                };

                let group_check = match kind {
                    ChangesGroupKind::Changes => dir_leaf_check_state(
                        &cache.tracked_selectable_indices,
                        entries,
                        &self.changes_tree.checked_paths,
                    ),
                    ChangesGroupKind::Unversioned => dir_leaf_check_state(
                        &cache.untracked_indices,
                        entries,
                        &self.changes_tree.checked_paths,
                    ),
                    ChangesGroupKind::Ignored => CheckState::Unchecked,
                };
                let group_disabled = match kind {
                    ChangesGroupKind::Changes => cache.tracked_selectable_indices.is_empty(),
                    ChangesGroupKind::Unversioned => cache.untracked_indices.is_empty(),
                    ChangesGroupKind::Ignored => true,
                };

                let mut row = IntListRow::new(row_id, p)
                    .height(row_height_px)
                    .selected(selected, pane_active)
                    .leading(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(5.0))
                            .child(
                                div()
                                    .id(toggle_id)
                                    .w(p.s(14.0))
                                    .h(p.s(14.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        match kind {
                                            ChangesGroupKind::Changes => {
                                                this.changes_tree.changes_group_expanded =
                                                    !this.changes_tree.changes_group_expanded;
                                            }
                                            ChangesGroupKind::Unversioned => {
                                                this.changes_tree.unversioned_group_expanded =
                                                    !this.changes_tree.unversioned_group_expanded;
                                            }
                                            ChangesGroupKind::Ignored => {
                                                this.changes_tree.ignored_group_expanded =
                                                    !this.changes_tree.ignored_group_expanded;
                                            }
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
                                    )),
                            )
                            .when_some(chk_id, |el, cid| {
                                el.child(
                                    IntCheckbox::new(cid, group_check, p)
                                        .disabled(group_disabled)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let indices = match kind {
                                                ChangesGroupKind::Changes => {
                                                    &this
                                                        .changes_tree
                                                        .flat_cache
                                                        .tracked_selectable_indices
                                                }
                                                ChangesGroupKind::Unversioned => {
                                                    &this.changes_tree.flat_cache.untracked_indices
                                                }
                                                ChangesGroupKind::Ignored => return,
                                            };
                                            let paths: Vec<String> = this
                                                .workbench
                                                .active_context()
                                                .map(|c| {
                                                    indices
                                                        .iter()
                                                        .filter_map(|&idx| {
                                                            c.status_entries
                                                                .get(idx)
                                                                .map(|e| e.path.clone())
                                                        })
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            this.set_commit_paths_checked(
                                                paths,
                                                group_check != CheckState::Checked,
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                    .label(label_text)
                    .label_color(label_col)
                    .secondary(format_file_count(*count as usize))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.shell.set_active_pane(pane_id);
                        this.changes_tree.selected_node = Some(ChangesSelection::Group(kind));
                        if ev.click_count() >= 2 {
                            match kind {
                                ChangesGroupKind::Changes => {
                                    this.changes_tree.changes_group_expanded =
                                        !this.changes_tree.changes_group_expanded;
                                }
                                ChangesGroupKind::Unversioned => {
                                    this.changes_tree.unversioned_group_expanded =
                                        !this.changes_tree.unversioned_group_expanded;
                                }
                                ChangesGroupKind::Ignored => {
                                    this.changes_tree.ignored_group_expanded =
                                        !this.changes_tree.ignored_group_expanded;
                                }
                            }
                        }
                        cx.notify();
                    }));
                if let Some(w) = label_weight {
                    row = row.label_weight(w);
                }
                row.into_any_element()
            }
            FlattenedChangeRow::Dir { dir_idx } => {
                let Some(dir_meta) = cache.dir_nodes.get(*dir_idx as usize) else {
                    return div().h(p.s(row_height_px as f32)).into_any_element();
                };
                let group = dir_meta.group;
                let depth = dir_meta.depth as usize;
                let key = &dir_meta.key;
                let label = &dir_meta.label;
                let file_count = dir_meta.file_count;
                let leaf_range = &dir_meta.leaf_range;
                let is_ignored_group = group == ChangesGroupKind::Ignored;
                let expanded = !self.changes_tree.collapsed_dirs.contains(key.as_ref());
                let dir_check = dir_leaf_check_state(
                    &cache.dir_leaf_entries[leaf_range.clone()],
                    entries,
                    &self.changes_tree.checked_paths,
                );
                let dir_disabled = leaf_range.is_empty();
                let dir_selected = matches!(
                    self.changes_tree.selected_node.as_ref(),
                    Some(ChangesSelection::Dir { group: g, key: k })
                        if *g == group && k.as_str() == key.as_ref()
                );
                let toggle_key = key.clone();
                let select_key = key.clone();
                let click_leaf_range = leaf_range.clone();

                IntListRow::new(("change-dir", row_idx), p)
                    .height(row_height_px)
                    .indent(depth + 1)
                    .selected(dir_selected, pane_active)
                    .leading(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(4.0))
                            .child(
                                div()
                                    .id(("change-dir-toggle", row_idx))
                                    .w(p.s(12.0))
                                    .h(p.s(12.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let key_str = toggle_key.to_string();
                                        if this.changes_tree.collapsed_dirs.contains(&key_str) {
                                            this.changes_tree.collapsed_dirs.remove(&key_str);
                                        } else {
                                            this.changes_tree.collapsed_dirs.insert(key_str);
                                        }
                                        this.changes_tree.collapsed_dirs_rev =
                                            this.changes_tree.collapsed_dirs_rev.wrapping_add(1);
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
                                    )),
                            )
                            .when(!is_ignored_group, |el| {
                                el.child(
                                    IntCheckbox::new(("chk-change-dir", row_idx), dir_check, p)
                                        .disabled(dir_disabled)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let paths: Vec<String> = this
                                                .workbench
                                                .active_context()
                                                .map(|c| {
                                                    this.changes_tree.flat_cache.dir_leaf_entries
                                                        [click_leaf_range.clone()]
                                                    .iter()
                                                    .filter_map(|&idx| {
                                                        c.status_entries
                                                            .get(idx)
                                                            .map(|e| e.path.clone())
                                                    })
                                                    .collect()
                                                })
                                                .unwrap_or_default();
                                            this.set_commit_paths_checked(
                                                paths,
                                                dir_check != CheckState::Checked,
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .child(p.icon("icons/ui/folder.svg", IconSize::Sm, t.icon_default)),
                    )
                    .label(label.clone())
                    .secondary(format_file_count(file_count))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.shell.set_active_pane(pane_id);
                        let key_str = select_key.to_string();
                        this.changes_tree.selected_node = Some(ChangesSelection::Dir {
                            group,
                            key: key_str.clone(),
                        });
                        if ev.click_count() >= 2 {
                            if this.changes_tree.collapsed_dirs.contains(&key_str) {
                                this.changes_tree.collapsed_dirs.remove(&key_str);
                            } else {
                                this.changes_tree.collapsed_dirs.insert(key_str);
                            }
                            this.changes_tree.collapsed_dirs_rev =
                                this.changes_tree.collapsed_dirs_rev.wrapping_add(1);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }
            FlattenedChangeRow::File {
                depth,
                entry_idx,
                show_parent_dir,
                ..
            } => {
                let depth = *depth as usize;
                let entry_idx = *entry_idx as usize;
                let Some(e) = entries.get(entry_idx) else {
                    return div().h(p.s(row_height_px as f32)).into_any_element();
                };
                let is_ignored = e.staged.is_none() && e.unstaged == Some(ChangeKind::Ignored);
                let is_conflicted = e.staged == Some(ChangeKind::Conflicted)
                    || e.unstaged == Some(ChangeKind::Conflicted);
                let check = file_check_state(e, &self.changes_tree.checked_paths);
                let selected = matches!(
                    self.changes_tree.selected_node.as_ref(),
                    Some(ChangesSelection::File(sel_p)) if sel_p == &e.path
                ) || (self.changes_tree.selected_node.is_none()
                    && self.selected_file_path.as_deref() == Some(e.path.as_str()));
                let is_ctx_target = matches!(
                    self.context_menu.as_ref().map(|m| &m.target),
                    Some(crate::workbench::ContextMenuTarget::ChangeFile { path: ctx_p, .. })
                        if ctx_p == &e.path
                );
                let (file_name, parent_dir) = split_file_dir_name(&e.path);
                let status_col = git_status_color(e, p);
                let icon_path = file_type_icon_path(file_name);
                let icon_col = file_icon_color(file_name, is_ignored, p);
                let tooltip_text = format_entry_tooltip(e);
                let hl = if speed_active {
                    self.shell.speed_search.match_ranges(file_name)
                } else {
                    Vec::new()
                };

                let mut row = IntListRow::new(("change-row", entry_idx), p)
                    .height(row_height_px)
                    .indent(depth + 1)
                    .selected(selected || is_ctx_target, pane_active || is_ctx_target)
                    .tooltip(tooltip_text)
                    .leading(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(5.0))
                            .when(!show_parent_dir, |el| {
                                el.child(div().w(p.s(12.0)).h(p.s(12.0)).flex_shrink_0())
                            })
                            .when(!is_ignored, |el| {
                                el.child(
                                    IntCheckbox::new(("chk-file", entry_idx), check, p).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            let Some(path) = this
                                                .workbench
                                                .active_context()
                                                .and_then(|c| c.status_entries.get(entry_idx))
                                                .map(|e| e.path.clone())
                                            else {
                                                return;
                                            };
                                            if is_conflicted {
                                                this.select_working_file(
                                                    path,
                                                    DiffStagedScope::Unstaged,
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                this.toggle_commit_file_checked(path, cx);
                                            }
                                        }),
                                    ),
                                )
                            })
                            .child(p.icon(icon_path, IconSize::Sm, icon_col)),
                    )
                    .label(file_name.to_string())
                    .label_color(status_col)
                    .highlight_ranges(hl)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.shell.set_active_pane(pane_id);
                        let Some(path) = this
                            .workbench
                            .active_context()
                            .and_then(|c| c.status_entries.get(entry_idx))
                            .map(|e| e.path.clone())
                        else {
                            return;
                        };
                        this.changes_tree.selected_node =
                            Some(ChangesSelection::File(path.clone()));
                        if !is_ignored {
                            this.select_working_file(
                                path.clone(),
                                DiffStagedScope::Unstaged,
                                window,
                                cx,
                            );
                            this.open_working_diff_tab(path, cx);
                        } else {
                            cx.notify();
                        }
                    }));

                if *show_parent_dir && let Some(dir) = parent_dir {
                    row = row.secondary(dir.to_string());
                }

                div()
                    .w_full()
                    .when(!is_ignored, |el| {
                        el.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.shell.set_active_pane(pane_id);
                                let Some((ctx_path, ctx_staged, is_untracked)) = this
                                    .workbench
                                    .active_context()
                                    .and_then(|c| c.status_entries.get(entry_idx))
                                    .map(|e| {
                                        (
                                            e.path.clone(),
                                            e.staged.is_some() && e.unstaged.is_none(),
                                            e.staged.is_none()
                                                && e.unstaged == Some(ChangeKind::Untracked),
                                        )
                                    })
                                else {
                                    return;
                                };
                                this.changes_tree.selected_node =
                                    Some(ChangesSelection::File(ctx_path.clone()));
                                this.open_context_menu(
                                    f32::from(ev.position.x),
                                    f32::from(ev.position.y),
                                    crate::workbench::ContextMenuTarget::ChangeFile {
                                        path: ctx_path,
                                        is_staged: ctx_staged,
                                        is_untracked,
                                    },
                                    cx,
                                );
                            }),
                        )
                    })
                    .child(row)
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ChangeTreeNode, ChangesCacheKey, ChangesFlatCache, FlattenedChangeRow, build_change_tree,
        build_changes_flat_cache, clamp_commit_composer_height, collect_subtree_paths,
        dir_leaf_check_state, file_check_state, file_type_icon_path, format_file_count,
        has_rollback_target, resolve_rollback_targets, split_file_dir_name,
    };
    use crate::workbench::{ChangesGroupKind, ChangesSelection};
    use graft_git_core::ops::{RollbackKind, RollbackTarget};
    use graft_git_core::pool::{ChangeKind, FileStatusEntry};
    use graft_ui_shell::components::CheckState;
    use std::collections::HashSet;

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
    fn computes_checkbox_from_in_memory_commit_selection_without_mutating_stage() {
        let checked = HashSet::from(["a.rs".to_string(), "u.md".to_string()]);
        let checked_mod = make_entry("a.rs", None, Some(ChangeKind::Modified));
        let unchecked_staged = make_entry("b.rs", Some(ChangeKind::Modified), None);
        let checked_untracked = make_entry("u.md", None, Some(ChangeKind::Untracked));
        let conflicted = make_entry(
            "c.rs",
            Some(ChangeKind::Conflicted),
            Some(ChangeKind::Conflicted),
        );
        assert_eq!(
            file_check_state(&checked_mod, &checked),
            CheckState::Checked
        );
        assert_eq!(
            file_check_state(&unchecked_staged, &checked),
            CheckState::Unchecked
        );
        assert_eq!(
            file_check_state(&checked_untracked, &checked),
            CheckState::Checked
        );
        assert_eq!(
            file_check_state(&conflicted, &checked),
            CheckState::Unchecked
        );
    }

    #[core::prelude::v1::test]
    fn compacts_single_child_directories_and_aggregates_tristate() {
        let entries = [
            make_entry("crates/app/src/a.rs", None, Some(ChangeKind::Modified)),
            make_entry("crates/app/src/b.rs", None, Some(ChangeKind::Modified)),
            make_entry("README.md", None, Some(ChangeKind::Untracked)),
        ];
        let checked = HashSet::from(["crates/app/src/a.rs".to_string(), "README.md".to_string()]);
        let indexed: Vec<(usize, &FileStatusEntry)> = entries.iter().enumerate().collect();
        let tree = build_change_tree(&indexed, &checked);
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
        let checked = HashSet::new();
        let indexed: Vec<(usize, &FileStatusEntry)> = entries.iter().enumerate().collect();
        let tree = build_change_tree(&indexed, &checked);
        let (stageable, staged) = collect_subtree_paths(&tree[0], &entries);
        assert_eq!(stageable, vec!["src/ok.rs".to_string()]);
        assert!(staged.is_empty());
    }

    #[core::prelude::v1::test]
    fn maps_common_extensions_to_intui_file_type_icons() {
        assert_eq!(
            file_type_icon_path("README_START.md"),
            "icons/ui/files/markdown.svg"
        );
        assert_eq!(
            file_type_icon_path("canal.properties"),
            "icons/ui/files/config.svg"
        );
        assert_eq!(
            file_type_icon_path("Cargo.toml"),
            "icons/ui/files/config.svg"
        );
        assert_eq!(
            file_type_icon_path("CanalRocketMQProducer.java"),
            "icons/ui/files/class.svg"
        );
        assert_eq!(file_type_icon_path("changes.rs"), "icons/ui/files/code.svg");
        assert_eq!(
            file_type_icon_path("start-canal.bat"),
            "icons/ui/files/shell.svg"
        );
        assert_eq!(
            file_type_icon_path("package.json"),
            "icons/ui/files/json.svg"
        );
        assert_eq!(file_type_icon_path(".cron-lock"), "icons/ui/files/text.svg");
        assert_eq!(file_type_icon_path("mystery.bin"), "icons/ui/file.svg");
    }

    #[core::prelude::v1::test]
    fn resolve_rollback_targets_classifies_tracked_added_untracked_and_excludes_ignored() {
        let entries = vec![
            make_entry(
                "src/mod.rs",
                Some(ChangeKind::Modified),
                Some(ChangeKind::Modified),
            ),
            make_entry("src/new_staged.rs", Some(ChangeKind::Added), None),
            make_entry(
                "src/conflict.rs",
                Some(ChangeKind::Conflicted),
                Some(ChangeKind::Conflicted),
            ),
            make_entry("untracked.md", None, Some(ChangeKind::Untracked)),
            make_entry("target/", None, Some(ChangeKind::Ignored)),
        ];

        let changes_targets = resolve_rollback_targets(
            Some(&ChangesSelection::Group(ChangesGroupKind::Changes)),
            &entries,
        );
        assert_eq!(
            changes_targets,
            vec![
                RollbackTarget {
                    path: "src/mod.rs".into(),
                    original_path: None,
                    kind: RollbackKind::TrackedToHead,
                },
                RollbackTarget {
                    path: "src/new_staged.rs".into(),
                    original_path: None,
                    kind: RollbackKind::UnstageAdded,
                },
            ]
        );

        let unversioned_targets = resolve_rollback_targets(
            Some(&ChangesSelection::Group(ChangesGroupKind::Unversioned)),
            &entries,
        );
        assert_eq!(
            unversioned_targets,
            vec![RollbackTarget {
                path: "untracked.md".into(),
                original_path: None,
                kind: RollbackKind::DeleteUntracked,
            }]
        );

        let ignored_targets = resolve_rollback_targets(
            Some(&ChangesSelection::Group(ChangesGroupKind::Ignored)),
            &entries,
        );
        assert!(ignored_targets.is_empty());
    }

    #[core::prelude::v1::test]
    fn format_file_count_uses_singular_and_plural_without_parentheses() {
        let _guard = crate::app_theme::LOCALE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        graft_i18n::AppLocale::En.apply();
        assert_eq!(format_file_count(1), "1 file");
        assert_eq!(format_file_count(3), "3 files");
        graft_i18n::AppLocale::ZhCn.apply();
        assert_eq!(format_file_count(3), "3 个文件");
        graft_i18n::AppLocale::En.apply();
    }

    #[core::prelude::v1::test]
    fn clamp_commit_composer_height_preserves_tree_budget_on_short_windows() {
        assert_eq!(clamp_commit_composer_height(180, Some(700.0)), 180.0);
        assert_eq!(clamp_commit_composer_height(50, None), 116.0);
        assert_eq!(clamp_commit_composer_height(600, None), 380.0);
        // On a short 300px viewport, clamp <= 55% (165px) so the tree keeps >= 100px.
        let clamped_short = clamp_commit_composer_height(380, Some(300.0));
        assert!((116.0..=165.0).contains(&clamped_short));
    }

    #[core::prelude::v1::test]
    fn resolve_rollback_targets_classifies_staged_rename_with_original_path() {
        let entries = vec![FileStatusEntry {
            path: "src/new_name.rs".into(),
            original_path: Some("src/old_name.rs".into()),
            staged: Some(ChangeKind::Renamed),
            unstaged: None,
        }];
        let targets = resolve_rollback_targets(
            Some(&ChangesSelection::File("src/new_name.rs".into())),
            &entries,
        );
        assert_eq!(
            targets,
            vec![RollbackTarget {
                path: "src/new_name.rs".into(),
                original_path: Some("src/old_name.rs".into()),
                kind: RollbackKind::RevertRename,
            }]
        );
    }

    #[core::prelude::v1::test]
    fn changes_flat_cache_virtualizes_10k_files_in_flat_and_tree_modes() {
        let mut entries = Vec::with_capacity(10_000);
        for i in 0..5_000 {
            entries.push(make_entry(
                &format!("crates/mod_{}/src/file_{i}.rs", i % 50),
                None,
                Some(ChangeKind::Modified),
            ));
        }
        for i in 0..5_000 {
            entries.push(make_entry(
                &format!("docs/notes_{}/note_{i}.md", i % 25),
                None,
                Some(ChangeKind::Untracked),
            ));
        }

        // Flat mode: 2 group headers + 10,000 file rows = 10,002 virtual rows
        let flat: ChangesFlatCache = build_changes_flat_cache(
            &entries,
            false,
            false,
            true,
            true,
            false,
            &HashSet::new(),
            None,
        );
        assert_eq!(flat.tracked_total, 5_000);
        assert_eq!(flat.untracked_total, 5_000);
        assert_eq!(flat.rows.len(), 10_002);
        assert_eq!(flat.tracked_selectable_indices.len(), 5_000);
        assert_eq!(flat.untracked_indices.len(), 5_000);

        // Tree mode with all dirs expanded: includes compacted Dir rows + leaf ranges
        let tree = build_changes_flat_cache(
            &entries,
            true,
            false,
            true,
            true,
            false,
            &HashSet::new(),
            None,
        );
        assert!(tree.rows.len() > 10_002);
        assert!(!tree.all_dir_keys.is_empty());

        // Check O(subtree) tri-state calculation via leaf_range without rebuilding the tree
        let first_dir = tree.rows.iter().find_map(|r| match r {
            FlattenedChangeRow::Dir { dir_idx } => tree
                .dir_nodes
                .get(*dir_idx as usize)
                .map(|d| d.leaf_range.clone()),
            _ => None,
        });
        let leaf_range = first_dir.expect("expected at least one Dir row");
        assert!(!leaf_range.is_empty());
        let empty_checked = HashSet::new();
        assert_eq!(
            dir_leaf_check_state(
                &tree.dir_leaf_entries[leaf_range.clone()],
                &entries,
                &empty_checked
            ),
            CheckState::Unchecked
        );
        let first_entry_idx = tree.dir_leaf_entries[leaf_range.start];
        let partial_checked = HashSet::from([entries[first_entry_idx].path.clone()]);
        assert_eq!(
            dir_leaf_check_state(
                &tree.dir_leaf_entries[leaf_range.clone()],
                &entries,
                &partial_checked
            ),
            if leaf_range.len() == 1 {
                CheckState::Checked
            } else {
                CheckState::Indeterminate
            }
        );

        // Collapsing both root groups drops virtual row count to just 2 headers
        let collapsed = build_changes_flat_cache(
            &entries,
            true,
            false,
            false,
            false,
            false,
            &HashSet::new(),
            None,
        );
        assert_eq!(collapsed.rows.len(), 2);
    }

    #[core::prelude::v1::test]
    fn has_rollback_target_matches_resolve_rollback_targets() {
        let entries = vec![
            make_entry("src/mod.rs", None, Some(ChangeKind::Modified)),
            make_entry("new.md", None, Some(ChangeKind::Untracked)),
            make_entry("target/", None, Some(ChangeKind::Ignored)),
        ];
        for sel in [
            None,
            Some(ChangesSelection::Group(ChangesGroupKind::Changes)),
            Some(ChangesSelection::Group(ChangesGroupKind::Unversioned)),
            Some(ChangesSelection::Group(ChangesGroupKind::Ignored)),
            Some(ChangesSelection::File("src/mod.rs".into())),
            Some(ChangesSelection::File("target/".into())),
            Some(ChangesSelection::Dir {
                group: ChangesGroupKind::Changes,
                key: "src".into(),
            }),
        ] {
            assert_eq!(
                has_rollback_target(sel.as_ref(), &entries),
                !resolve_rollback_targets(sel.as_ref(), &entries).is_empty(),
                "mismatch for selection {sel:?}"
            );
        }
    }

    #[core::prelude::v1::test]
    fn commit_panel_10k_perf_and_memory_budget_regression_guard() {
        use std::time::Instant;

        // 1. Struct footprint bound: FlattenedChangeRow must remain tiny & Copy (<= 16 bytes)
        //    so 10,000+ virtual rows stay cache-line dense without owned Strings/Vecs.
        let row_size = std::mem::size_of::<FlattenedChangeRow>();
        assert!(
            row_size <= 16,
            "FlattenedChangeRow grew to {row_size} bytes (budget <= 16 bytes); keep dir metadata in ChangesFlatCache.dir_nodes"
        );

        let mut entries = Vec::with_capacity(10_000);
        for i in 0..5_000 {
            entries.push(make_entry(
                &format!("crates/mod_{}/src/sub_{}/file_{i}.rs", i % 50, i % 5),
                None,
                Some(ChangeKind::Modified),
            ));
        }
        for i in 0..5_000 {
            entries.push(make_entry(
                &format!("docs/notes_{}/note_{i}.md", i % 25),
                None,
                Some(ChangeKind::Untracked),
            ));
        }
        let empty_collapsed = HashSet::new();

        // 2. 10k-file Flat mode build latency + memory budget.
        let t_flat = Instant::now();
        let flat = build_changes_flat_cache(
            &entries,
            false,
            false,
            true,
            true,
            false,
            &empty_collapsed,
            None,
        );
        let flat_ms = t_flat.elapsed().as_millis();
        let flat_bytes = flat.estimated_heap_bytes();
        assert_eq!(flat.rows.len(), 10_002);
        assert!(
            flat_ms < 250,
            "10k-file flat ChangesFlatCache build took {flat_ms}ms (budget < 250ms)"
        );
        assert!(
            flat_bytes < 1_500_000,
            "10k-file flat ChangesFlatCache used {flat_bytes} bytes (budget < 1.5 MB)"
        );

        // 3. 10k-file Tree mode build latency + memory budget.
        let t_tree = Instant::now();
        let tree = build_changes_flat_cache(
            &entries,
            true,
            false,
            true,
            true,
            false,
            &empty_collapsed,
            None,
        );
        let tree_ms = t_tree.elapsed().as_millis();
        let tree_bytes = tree.estimated_heap_bytes();
        assert!(tree.rows.len() > 10_002);
        assert!(
            tree_ms < 450,
            "10k-file tree ChangesFlatCache build took {tree_ms}ms (budget < 450ms)"
        );
        assert!(
            tree_bytes < 3 * 1024 * 1024,
            "10k-file tree ChangesFlatCache used {tree_bytes} bytes (budget < 3 MiB)"
        );

        // 4. Hot-path per-frame render helpers: 100 frames of tri-state dir check + rollback probe.
        let mut mixed_checked = HashSet::with_capacity(2_500);
        for (i, entry) in entries.iter().enumerate() {
            if i % 2 == 0 {
                mixed_checked.insert(entry.path.clone());
            }
        }
        let sel_changes = ChangesSelection::Group(ChangesGroupKind::Changes);
        let t_hot = Instant::now();
        for _ in 0..100 {
            let state =
                dir_leaf_check_state(&tree.tracked_selectable_indices, &entries, &mixed_checked);
            assert_eq!(state, CheckState::Indeterminate);
            assert!(has_rollback_target(Some(&sel_changes), &entries));
        }
        let hot_ms = t_hot.elapsed().as_millis();
        assert!(
            hot_ms < 50,
            "100x hot-path Commit render checks took {hot_ms}ms (budget < 50ms)"
        );

        // 5. Speed Search filter latency on 10k files.
        let t_search = Instant::now();
        let filtered = build_changes_flat_cache(
            &entries,
            true,
            false,
            true,
            true,
            false,
            &empty_collapsed,
            Some("file_4999"),
        );
        let search_ms = t_search.elapsed().as_millis();
        assert_eq!(filtered.matched_file_count, 1);
        assert!(filtered.rows.len() <= 6);
        assert!(
            search_ms < 250,
            "10k-file Speed Search filter took {search_ms}ms (budget < 250ms)"
        );

        // 6. Cache key stability check: identical key values must compare equal in O(1).
        let key_a = ChangesCacheKey {
            status_rev: 42,
            tree_mode: true,
            show_ignored: false,
            changes_expanded: true,
            unversioned_expanded: true,
            ignored_expanded: false,
            collapsed_dirs_rev: 7,
            speed_query: None,
        };
        let key_b = key_a.clone();
        assert_eq!(key_a, key_b);
    }
}
