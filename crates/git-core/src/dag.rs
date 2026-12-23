// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

#[derive(Debug, Clone)]
pub struct CommitNode {
    pub oid: String,
    pub parents: Vec<String>,
    pub summary: String,
    pub author: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagRowLayout {
    pub oid: String,
    pub lane: usize,
    pub color_index: usize,
    pub parent_lanes: Vec<usize>,
    pub is_merge: bool,
}

/// Deterministic topological lane allocator for virtualized Commit Log Canvas DAG rendering.
pub fn compute_dag_lanes(commits: &[CommitNode]) -> Vec<DagRowLayout> {
    let mut active_lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());

    for commit in commits {
        let lane = if let Some(idx) = active_lanes
            .iter()
            .position(|slot| slot.as_deref() == Some(commit.oid.as_str()))
        {
            idx
        } else if let Some(empty_idx) = active_lanes.iter().position(|s| s.is_none()) {
            active_lanes[empty_idx] = Some(commit.oid.clone());
            empty_idx
        } else {
            active_lanes.push(Some(commit.oid.clone()));
            active_lanes.len() - 1
        };

        for (i, slot) in active_lanes.iter_mut().enumerate() {
            if i != lane && slot.as_deref() == Some(commit.oid.as_str()) {
                *slot = None;
            }
        }

        let mut parent_lanes = Vec::with_capacity(commit.parents.len());
        if let Some(first_parent) = commit.parents.first() {
            active_lanes[lane] = Some(first_parent.clone());
            parent_lanes.push(lane);
        } else {
            active_lanes[lane] = None;
        }

        for extra_parent in commit.parents.iter().skip(1) {
            if let Some(existing) = active_lanes
                .iter()
                .position(|s| s.as_deref() == Some(extra_parent.as_str()))
            {
                parent_lanes.push(existing);
            } else if let Some(empty_idx) = active_lanes.iter().position(|s| s.is_none()) {
                active_lanes[empty_idx] = Some(extra_parent.clone());
                parent_lanes.push(empty_idx);
            } else {
                active_lanes.push(Some(extra_parent.clone()));
                parent_lanes.push(active_lanes.len() - 1);
            }
        }

        rows.push(DagRowLayout {
            oid: commit.oid.clone(),
            lane,
            color_index: lane % 6,
            parent_lanes,
            is_merge: commit.parents.len() > 1,
        });
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocates_lanes_for_merge_topology() {
        let commits = vec![
            CommitNode {
                oid: "c3".into(),
                parents: vec!["c2".into(), "c1b".into()],
                summary: "Merge feat".into(),
                author: "dev".into(),
                timestamp: 3,
            },
            CommitNode {
                oid: "c1b".into(),
                parents: vec!["c1".into()],
                summary: "Feat commit".into(),
                author: "dev".into(),
                timestamp: 2,
            },
            CommitNode {
                oid: "c2".into(),
                parents: vec!["c1".into()],
                summary: "Main commit".into(),
                author: "dev".into(),
                timestamp: 1,
            },
            CommitNode {
                oid: "c1".into(),
                parents: vec![],
                summary: "Initial".into(),
                author: "dev".into(),
                timestamp: 0,
            },
        ];

        let layout = compute_dag_lanes(&commits);
        assert_eq!(layout.len(), 4);
        assert!(layout[0].is_merge);
        assert_eq!(layout[0].lane, 0);
        assert_eq!(layout[0].parent_lanes, vec![0, 1]);
        assert_eq!(layout[1].lane, 1);
        assert_eq!(layout[2].lane, 0);
    }
}
