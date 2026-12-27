// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Commit file tree grouping (directory / module) and Git commit trailer parsing helpers.

use graft_git_core::pool::{ChangeKind, CommitFileChange};
use graft_ui_shell::components::IntUiPalette;
use std::collections::{BTreeMap, HashSet};

pub(crate) fn commit_change_color(kind: ChangeKind, p: &IntUiPalette) -> u32 {
    let t = p.tokens;
    match kind {
        ChangeKind::Added => t.git_added,
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied => t.git_modified,
        ChangeKind::Deleted => t.git_deleted,
        ChangeKind::Conflicted => t.git_conflict,
        ChangeKind::Untracked => t.git_untracked,
        ChangeKind::Ignored => t.text_muted,
    }
}

pub(super) fn commit_change_code(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::Copied => "C",
        ChangeKind::Conflicted => "U",
        ChangeKind::Untracked => "?",
        ChangeKind::Ignored => "!",
    }
}

#[derive(Default)]
pub(crate) struct CommitFileTreeNode<'a> {
    dirs: BTreeMap<String, CommitFileTreeNode<'a>>,
    files: Vec<(String, &'a CommitFileChange)>,
}

impl<'a> CommitFileTreeNode<'a> {
    fn insert(&mut self, change: &'a CommitFileChange) {
        let parts: Vec<&str> = change.path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return;
        }
        let mut cursor = self;
        for dir in &parts[..parts.len() - 1] {
            cursor = cursor.dirs.entry((*dir).to_string()).or_default();
        }
        cursor
            .files
            .push((parts[parts.len() - 1].to_string(), change));
    }

    fn total_files(&self) -> usize {
        self.files.len() + self.dirs.values().map(Self::total_files).sum::<usize>()
    }
}

pub(crate) enum CommitFileTreeRow<'a> {
    Dir {
        key: String,
        label: String,
        file_count: usize,
        depth: usize,
        expanded: bool,
    },
    File {
        label: String,
        change: &'a CommitFileChange,
        depth: usize,
    },
}

pub(crate) fn build_commit_file_tree<'a>(files: &'a [CommitFileChange]) -> CommitFileTreeNode<'a> {
    let mut root = CommitFileTreeNode::default();
    for change in files {
        root.insert(change);
    }
    root
}

/// Group changed commit files by workspace/Cargo module (`crates/<pkg>` -> `<pkg>`,
/// `packages/<pkg>` -> `<pkg>`, otherwise top-level directory or `<root>`).
pub(super) fn build_commit_file_module_tree<'a>(
    files: &'a [CommitFileChange],
) -> CommitFileTreeNode<'a> {
    let mut root = CommitFileTreeNode::default();
    for change in files {
        let normalized = change.path.replace('\\', "/");
        let parts: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
        let (module_name, rel_name) = match parts.as_slice() {
            ["crates" | "packages" | "apps" | "libs", pkg, rest @ ..] if !rest.is_empty() => {
                ((*pkg).to_string(), rest.join("/"))
            }
            [dir, rest @ ..] if !rest.is_empty() => ((*dir).to_string(), rest.join("/")),
            _ => ("<root>".to_string(), normalized),
        };
        let entry = root.dirs.entry(module_name).or_default();
        entry.files.push((rel_name, change));
    }
    root
}

pub(crate) fn flatten_commit_file_tree<'a>(
    node: &CommitFileTreeNode<'a>,
    prefix: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    out: &mut Vec<CommitFileTreeRow<'a>>,
) {
    for (dir_name, child) in &node.dirs {
        let key = if prefix.is_empty() {
            dir_name.clone()
        } else {
            format!("{prefix}/{dir_name}")
        };
        let expanded = !collapsed.contains(&key);
        out.push(CommitFileTreeRow::Dir {
            key: key.clone(),
            label: dir_name.clone(),
            file_count: child.total_files(),
            depth,
            expanded,
        });
        if expanded {
            flatten_commit_file_tree(child, &key, depth + 1, collapsed, out);
        }
    }

    let mut files: Vec<&(String, &'a CommitFileChange)> = node.files.iter().collect();
    files.sort_by(|(a, _), (b, _)| a.cmp(b));
    for (label, change) in files {
        out.push(CommitFileTreeRow::File {
            label: label.clone(),
            change,
            depth,
        });
    }
}

pub(crate) fn collect_commit_file_dir_keys(files: &[CommitFileChange]) -> Vec<String> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    for f in files {
        let parts: Vec<&str> = f.path.split('/').filter(|s| !s.is_empty()).collect();
        let mut acc = String::new();
        for dir in parts.iter().take(parts.len().saturating_sub(1)) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(dir);
            if seen.insert(acc.clone()) {
                keys.push(acc.clone());
            }
        }
    }
    keys
}

fn is_git_trailer_line(line: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "signed-off-by:",
        "co-authored-by:",
        "reviewed-by:",
        "acked-by:",
        "tested-by:",
        "reported-by:",
        "suggested-by:",
        "fixes:",
        "change-id:",
        "reviewed-on:",
    ];
    let lower = line.trim_start().to_ascii_lowercase();
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

/// Split a commit body into readable main prose and trailing Git trailers
/// (e.g. `Signed-off-by:`, `Co-authored-by:`) so long trailer walls can be folded cleanly.
pub(crate) fn split_commit_body_and_trailers(body: &str) -> (String, Vec<String>) {
    let raw_lines: Vec<&str> = body.lines().collect();
    let mut main_lines: Vec<&str> = Vec::new();
    let mut trailers: Vec<String> = Vec::new();
    let mut in_trailers = false;

    for line in raw_lines {
        let trimmed = line.trim();
        if is_git_trailer_line(trimmed) {
            in_trailers = true;
            trailers.push(trimmed.to_string());
        } else if in_trailers {
            if trimmed.is_empty() {
                continue;
            }
            // Continuation line of a wrapped trailer (e.g. `<email@domain.com>`).
            if let Some(last) = trailers.last_mut()
                && (trimmed.starts_with('<') || line.starts_with(' ') || line.starts_with('\t'))
            {
                last.push(' ');
                last.push_str(trimmed);
            } else {
                in_trailers = false;
                main_lines.push(line);
            }
        } else {
            main_lines.push(line);
        }
    }

    // Trim trailing blank lines and standalone separator lines (`----------`) above folded trailers.
    while let Some(last) = main_lines.last() {
        let t = last.trim();
        if t.is_empty() || (!trailers.is_empty() && t.len() >= 3 && t.chars().all(|c| c == '-')) {
            main_lines.pop();
        } else {
            break;
        }
    }

    let main_body = main_lines.join("\n").trim().to_string();
    (main_body, trailers)
}
