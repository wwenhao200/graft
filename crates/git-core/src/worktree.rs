// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head_oid: String,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_locked: bool,
    pub lock_reason: Option<String>,
    pub is_prunable: bool,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
}

/// Parse `git worktree list --porcelain` output into structured `WorktreeInfo` records.
pub fn parse_porcelain_worktrees(output: &str) -> Vec<WorktreeInfo> {
    let mut items = Vec::new();
    let mut current: Option<WorktreeInfo> = None;

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("worktree ") {
            if let Some(prev) = current.take() {
                items.push(prev);
            }
            current = Some(WorktreeInfo {
                path: PathBuf::from(rest.trim()),
                head_oid: String::new(),
                branch: None,
                is_main: items.is_empty(),
                is_locked: false,
                lock_reason: None,
                is_prunable: false,
                dirty_count: 0,
                ahead: 0,
                behind: 0,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(oid) = line.strip_prefix("HEAD ") {
                wt.head_oid = oid.trim().to_string();
            } else if let Some(branch_ref) = line.strip_prefix("branch ") {
                wt.branch = Some(
                    branch_ref
                        .trim()
                        .strip_prefix("refs/heads/")
                        .unwrap_or(branch_ref.trim())
                        .to_string(),
                );
            } else if line == "locked" {
                wt.is_locked = true;
            } else if let Some(reason) = line.strip_prefix("locked ") {
                wt.is_locked = true;
                wt.lock_reason = Some(reason.trim().to_string());
            } else if line.starts_with("prunable") {
                wt.is_prunable = true;
            }
        }
    }

    if let Some(last) = current {
        items.push(last);
    }
    items
}

/// Expand a configurable worktree path template like `../<repo>-worktrees/<branch>`.
pub fn resolve_worktree_path(repo_root: &Path, template: &str, branch: &str) -> PathBuf {
    let repo_name = repo_root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("repo");
    let safe_branch = branch.replace('/', "-");
    let rendered = template
        .replace("<repo>", repo_name)
        .replace("<branch>", &safe_branch);
    repo_root.join(rendered)
}

/// Find if a branch is already checked out in another worktree for smart jump.
pub fn find_branch_occupant<'a>(
    worktrees: &'a [WorktreeInfo],
    branch: &str,
) -> Option<&'a WorktreeInfo> {
    worktrees
        .iter()
        .find(|wt| wt.branch.as_deref() == Some(branch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_and_finds_branch_occupant() {
        let raw = "\
worktree E:/code/graft
HEAD 1111111
branch refs/heads/main

worktree E:/code/graft-worktrees/feat-ui
HEAD 2222222
branch refs/heads/feat/ui
locked agent running
";
        let wts = parse_porcelain_worktrees(raw);
        assert_eq!(wts.len(), 2);
        assert!(wts[0].is_main);
        assert!(!wts[1].is_main);
        assert!(wts[1].is_locked);
        assert_eq!(wts[1].lock_reason.as_deref(), Some("agent running"));

        let occ = find_branch_occupant(&wts, "feat/ui").expect("occupant");
        assert_eq!(occ.path, PathBuf::from("E:/code/graft-worktrees/feat-ui"));
    }

    #[test]
    fn expands_worktree_path_template() {
        let p = resolve_worktree_path(
            Path::new("E:/code/graft"),
            "../<repo>-worktrees/<branch>",
            "feat/worktree",
        );
        assert!(p.ends_with("graft-worktrees/feat-worktree"));
    }
}
