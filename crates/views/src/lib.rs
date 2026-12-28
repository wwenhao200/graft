// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use graft_agent_manager::ManagedAgent;
use graft_git_core::dag::{CommitNode, DagLaneState, DagRowLayout};
use graft_git_core::pool::{BranchInfo, FileStatusEntry};
use graft_git_core::worktree::WorktreeInfo;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

/// Virtualized viewport calculator for 100K+ commit log rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommitLogViewport {
    pub total_rows: usize,
    pub row_height_px: u32,
    pub scroll_offset_px: f32,
    pub viewport_height_px: f32,
    pub overscan_rows: usize,
}

impl CommitLogViewport {
    pub fn visible_range(&self) -> Range<usize> {
        if self.total_rows == 0 || self.row_height_px == 0 {
            return 0..0;
        }
        let rh = self.row_height_px as f32;
        let first = (self.scroll_offset_px.max(0.0) / rh).floor() as usize;
        let count = (self.viewport_height_px.max(0.0) / rh).ceil() as usize;
        let start = first.saturating_sub(self.overscan_rows);
        let end = (first + count + self.overscan_rows).min(self.total_rows);
        start.min(self.total_rows)..end
    }
}

/// Per-worktree UI state cached in-memory so switching worktrees never reloads the shared DAG.
#[derive(Debug, Clone, Default)]
pub struct WorktreeContext {
    pub status_entries: Vec<FileStatusEntry>,
    pub selected_file: Option<String>,
    pub diff_scroll_px: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedBranches {
    pub local: Vec<BranchInfo>,
    pub remote: Vec<BranchInfo>,
}

/// Partition branches into Local / Remote sections matching IntelliJ's Branches tree.
pub fn group_branches(branches: &[BranchInfo]) -> GroupedBranches {
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for b in branches {
        if b.is_remote {
            remote.push(b.clone());
        } else {
            local.push(b.clone());
        }
    }
    local.sort_by(|a, b| a.name.cmp(&b.name));
    remote.sort_by(|a, b| a.name.cmp(&b.name));
    GroupedBranches { local, remote }
}

/// Pack a 40-char hex SHA-1 OID into 20 raw bytes (zero heap allocation); falls back to raw ASCII
/// bytes for short synthetic OIDs used in unit tests.
fn compact_oid_key(oid: &str) -> [u8; 20] {
    let bytes = oid.as_bytes();
    let mut out = [0u8; 20];
    if bytes.len() == 40 {
        let mut ok = true;
        for i in 0..20 {
            let hi = match bytes[i * 2] {
                b'0'..=b'9' => bytes[i * 2] - b'0',
                b'a'..=b'f' => bytes[i * 2] - b'a' + 10,
                b'A'..=b'F' => bytes[i * 2] - b'A' + 10,
                _ => {
                    ok = false;
                    break;
                }
            };
            let lo = match bytes[i * 2 + 1] {
                b'0'..=b'9' => bytes[i * 2 + 1] - b'0',
                b'a'..=b'f' => bytes[i * 2 + 1] - b'a' + 10,
                b'A'..=b'F' => bytes[i * 2 + 1] - b'A' + 10,
                _ => {
                    ok = false;
                    break;
                }
            };
            out[i] = (hi << 4) | lo;
        }
        if ok {
            return out;
        }
    }
    let n = bytes.len().min(20);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

/// ViewModel backing the single-window multi-worktree & agent workbench.
#[derive(Debug, Default)]
pub struct WorkbenchState {
    pub worktrees: Vec<WorktreeInfo>,
    pub active_worktree_idx: usize,
    pub contexts: HashMap<PathBuf, WorktreeContext>,
    /// Shared Commit DAG for the repository (never duplicated or reloaded on worktree switch).
    pub commits: Vec<CommitNode>,
    pub dag_layout: Vec<DagRowLayout>,
    pub dag_generation: u64,
    commit_oids: HashSet<[u8; 20]>,
    dag_state: DagLaneState,
    pub branches: Vec<BranchInfo>,
    pub agents: Vec<ManagedAgent>,
}

impl WorkbenchState {
    pub fn load_shared_commits(&mut self, commits: Vec<CommitNode>) {
        self.commit_oids.clear();
        self.commit_oids.reserve(commits.len());
        for c in &commits {
            self.commit_oids.insert(compact_oid_key(&c.oid));
        }
        self.dag_state.clear();
        self.dag_layout.clear();
        self.dag_layout.reserve(commits.len());
        self.dag_state
            .append_commits(&commits, &mut self.dag_layout);
        self.commits = commits;
        self.dag_generation = self.dag_generation.wrapping_add(1);
    }

    /// Append a page/chunk of commits in place without cloning `self.commits`,
    /// deduplicating overlapping OIDs in O(1) and updating DAG lanes incrementally in O(page_size).
    pub fn append_shared_commits(&mut self, more: Vec<CommitNode>) -> usize {
        if more.is_empty() {
            return 0;
        }
        let before = self.commits.len();
        self.commits.reserve(more.len());
        for commit in more {
            if self.commit_oids.insert(compact_oid_key(&commit.oid)) {
                self.commits.push(commit);
            }
        }
        let added = self.commits.len() - before;
        if added > 0 {
            self.dag_state
                .append_commits(&self.commits[before..], &mut self.dag_layout);
            self.dag_generation = self.dag_generation.wrapping_add(1);
        }
        added
    }

    pub fn active_worktree(&self) -> Option<&WorktreeInfo> {
        self.worktrees.get(self.active_worktree_idx)
    }

    pub fn active_context(&self) -> Option<&WorktreeContext> {
        let wt = self.active_worktree()?;
        self.contexts.get(&wt.path)
    }

    pub fn update_worktree_status(&mut self, path: PathBuf, entries: Vec<FileStatusEntry>) {
        let dirty_count = entries.len();
        self.contexts
            .entry(path.clone())
            .or_default()
            .status_entries = entries;
        if let Some(wt) = self.worktrees.iter_mut().find(|w| w.path == path) {
            wt.dirty_count = dirty_count;
        }
    }

    /// Switch active worktree in O(1) while preserving the shared Commit DAG.
    pub fn switch_worktree(&mut self, idx: usize) -> bool {
        if idx < self.worktrees.len() {
            self.active_worktree_idx = idx;
            let path = self.worktrees[idx].path.clone();
            self.contexts.entry(path).or_default();
            true
        } else {
            false
        }
    }

    pub fn grouped_branches(&self) -> GroupedBranches {
        group_branches(&self.branches)
    }

    pub fn sort_agents_by_urgency(&mut self) {
        self.agents.sort_by_key(|a| a.state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_git_core::pool::ChangeKind;
    use std::time::Instant;

    #[test]
    fn computes_virtualized_viewport_for_100k_rows() {
        let vp = CommitLogViewport {
            total_rows: 100_000,
            row_height_px: 24,
            scroll_offset_px: 24_000.0,
            viewport_height_px: 720.0,
            overscan_rows: 5,
        };
        let range = vp.visible_range();
        assert_eq!(range, 995..1035);
    }

    #[test]
    fn switches_worktree_instantly_without_reloading_shared_dag() {
        let mut wb = WorkbenchState {
            worktrees: vec![
                WorktreeInfo {
                    path: PathBuf::from("E:/repo"),
                    head_oid: "111".into(),
                    branch: Some("main".into()),
                    is_main: true,
                    is_locked: false,
                    lock_reason: None,
                    is_prunable: false,
                    dirty_count: 0,
                    ahead: 0,
                    behind: 0,
                },
                WorktreeInfo {
                    path: PathBuf::from("E:/repo-wt/feat"),
                    head_oid: "222".into(),
                    branch: Some("feat".into()),
                    is_main: false,
                    is_locked: false,
                    lock_reason: None,
                    is_prunable: false,
                    dirty_count: 0,
                    ahead: 1,
                    behind: 0,
                },
            ],
            ..WorkbenchState::default()
        };

        wb.load_shared_commits(vec![CommitNode {
            oid: "111".into(),
            parents: vec![],
            summary: "init".into(),
            author: "dev".into(),
            timestamp: 1,
        }]);
        let gen_before = wb.dag_generation;

        wb.update_worktree_status(
            PathBuf::from("E:/repo-wt/feat"),
            vec![FileStatusEntry {
                path: "src/main.rs".into(),
                original_path: None,
                staged: None,
                unstaged: Some(ChangeKind::Modified),
            }],
        );

        let started = Instant::now();
        assert!(wb.switch_worktree(1));
        assert!(started.elapsed().as_millis() < 50);
        assert_eq!(wb.dag_generation, gen_before);
        assert_eq!(wb.active_context().unwrap().status_entries.len(), 1);
    }

    #[test]
    fn appends_shared_commits_in_place_and_deduplicates() {
        let mut wb = WorkbenchState::default();
        wb.load_shared_commits(vec![CommitNode {
            oid: "aaa".into(),
            parents: vec!["bbb".into()],
            summary: "tip".into(),
            author: "dev".into(),
            timestamp: 20,
        }]);
        let gen1 = wb.dag_generation;

        let added = wb.append_shared_commits(vec![
            CommitNode {
                oid: "aaa".into(),
                parents: vec!["bbb".into()],
                summary: "tip-dup".into(),
                author: "dev".into(),
                timestamp: 20,
            },
            CommitNode {
                oid: "bbb".into(),
                parents: vec![],
                summary: "root".into(),
                author: "dev".into(),
                timestamp: 10,
            },
        ]);
        assert_eq!(added, 1);
        assert_eq!(wb.commits.len(), 2);
        assert_eq!(wb.dag_layout.len(), 2);
        assert_eq!(wb.dag_generation, gen1.wrapping_add(1));
        assert_eq!(wb.append_shared_commits(Vec::new()), 0);
    }
}
