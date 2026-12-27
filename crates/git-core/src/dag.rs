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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    Straight,
    MergeIn,
    BranchOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DagEdge {
    pub from_lane: usize,
    pub to_lane: usize,
    pub color_index: usize,
    pub kind: EdgeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DagSegment {
    /// Horizontal lane coordinate at the upper edge of the half-row, doubled (`lane * 2`) so
    /// exact midpoints between adjacent lanes (`from_lane + to_lane`) are represented as integers.
    pub top_lane_x2: usize,
    /// Horizontal lane coordinate at the lower edge of the half-row, doubled (`lane * 2`).
    pub bottom_lane_x2: usize,
    pub color_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagRowLayout {
    pub oid: String,
    pub lane: usize,
    pub color_index: usize,
    /// True when this commit was already expected by an active rail from the row above.
    pub has_incoming_top: bool,
    /// Secondary rails from above that converge into this commit's lane on the top half of the row.
    pub incoming_edges: Vec<DagEdge>,
    /// Active lanes (`!= lane`) passing uninterrupted from top to bottom of this row.
    pub pass_through_lanes: Vec<usize>,
    pub parent_lanes: Vec<usize>,
    pub edges: Vec<DagEdge>,
    /// Half-row stroke segments from `top_y` to `mid_y` (IntelliJ IDEA straight-diagonal geometry).
    pub top_segments: Vec<DagSegment>,
    /// Half-row stroke segments from `mid_y` to `bot_y` (IntelliJ IDEA straight-diagonal geometry).
    pub bottom_segments: Vec<DagSegment>,
    pub is_merge: bool,
}

/// Incremental topological lane allocator for virtualized Commit Log Canvas DAG rendering.
///
/// Retaining this state across paginated appends allows new commit pages to be laid out in
/// O(page_size) instead of recomputing the entire commit history from row 0.
#[derive(Debug, Default, Clone)]
pub struct DagLaneState {
    active_lanes: Vec<Option<String>>,
}

impl DagLaneState {
    pub fn clear(&mut self) {
        self.active_lanes.clear();
    }

    /// Append layout rows for `new_commits` onto `rows`, updating only the boundary seam
    /// `(prev_last, first_new)` and the newly appended rows.
    pub fn append_commits(&mut self, new_commits: &[CommitNode], rows: &mut Vec<DagRowLayout>) {
        if new_commits.is_empty() {
            return;
        }
        let start_idx = rows.len();
        rows.reserve(new_commits.len());

        for commit in new_commits {
            let (lane, has_incoming_top) = if let Some(idx) = self
                .active_lanes
                .iter()
                .position(|slot| slot.as_deref() == Some(commit.oid.as_str()))
            {
                (idx, true)
            } else if let Some(empty_idx) = self.active_lanes.iter().position(|s| s.is_none()) {
                self.active_lanes[empty_idx] = Some(commit.oid.clone());
                (empty_idx, false)
            } else {
                self.active_lanes.push(Some(commit.oid.clone()));
                (self.active_lanes.len() - 1, false)
            };

            // Collect pass-through rails (other active lanes) and any duplicate rails converging into
            // this commit from the right (so the primary trunk stays on the leftmost lane).
            let mut pass_through_lanes = Vec::new();
            let mut incoming_edges = Vec::new();
            for (i, slot) in self.active_lanes.iter().enumerate() {
                if i == lane {
                    continue;
                }
                if slot.as_deref() == Some(commit.oid.as_str()) {
                    incoming_edges.push(DagEdge {
                        from_lane: i,
                        to_lane: lane,
                        color_index: i % 6,
                        kind: EdgeKind::BranchOut,
                    });
                } else if slot.is_some() {
                    pass_through_lanes.push(i);
                }
            }

            // Release this commit's slot and any duplicate slots that just converged into it.
            for slot in &mut self.active_lanes {
                if slot.as_deref() == Some(commit.oid.as_str()) {
                    *slot = None;
                }
            }

            let mut parent_lanes = Vec::with_capacity(commit.parents.len());
            let mut edges = Vec::with_capacity(commit.parents.len());

            for (idx, parent_oid) in commit.parents.iter().enumerate() {
                let existing = self
                    .active_lanes
                    .iter()
                    .position(|s| s.as_deref() == Some(parent_oid.as_str()));

                if idx == 0 {
                    if let Some(ex) = existing.filter(|&ex| ex < lane) {
                        // Branch tail rejoining an existing rail to the left: curve directly into it
                        // and free this branch lane immediately.
                        parent_lanes.push(ex);
                        edges.push(DagEdge {
                            from_lane: lane,
                            to_lane: ex,
                            color_index: lane % 6,
                            kind: EdgeKind::BranchOut,
                        });
                    } else {
                        // Keep primary lineage straight on the current lane (if another right-hand
                        // rail also targets `parent_oid`, it will converge smoothly on the parent row).
                        self.active_lanes[lane] = Some(parent_oid.clone());
                        parent_lanes.push(lane);
                        edges.push(DagEdge {
                            from_lane: lane,
                            to_lane: lane,
                            color_index: lane % 6,
                            kind: EdgeKind::Straight,
                        });
                    }
                } else if let Some(ex) = existing {
                    parent_lanes.push(ex);
                    edges.push(DagEdge {
                        from_lane: lane,
                        to_lane: ex,
                        color_index: ex % 6,
                        kind: if ex == lane {
                            EdgeKind::Straight
                        } else {
                            EdgeKind::MergeIn
                        },
                    });
                } else {
                    let target_lane = if let Some(empty_idx) =
                        self.active_lanes.iter().position(|s| s.is_none())
                    {
                        self.active_lanes[empty_idx] = Some(parent_oid.clone());
                        empty_idx
                    } else {
                        self.active_lanes.push(Some(parent_oid.clone()));
                        self.active_lanes.len() - 1
                    };
                    parent_lanes.push(target_lane);
                    edges.push(DagEdge {
                        from_lane: lane,
                        to_lane: target_lane,
                        color_index: target_lane % 6,
                        kind: if target_lane == lane {
                            EdgeKind::Straight
                        } else {
                            EdgeKind::MergeIn
                        },
                    });
                }
            }

            while matches!(self.active_lanes.last(), Some(None)) {
                self.active_lanes.pop();
            }

            rows.push(DagRowLayout {
                oid: commit.oid.clone(),
                lane,
                color_index: lane % 6,
                has_incoming_top,
                incoming_edges,
                pass_through_lanes,
                parent_lanes,
                edges,
                top_segments: Vec::new(),
                bottom_segments: Vec::new(),
                is_merge: commit.parents.len() > 1,
            });
        }

        // Recompute half-row segments starting from the seam row immediately preceding the
        // appended chunk so `rows[start_idx - 1].bottom_segments` and `rows[start_idx].top_segments`
        // stay collinear across page boundaries.
        let seam_start = start_idx.saturating_sub(1);
        for r in seam_start..rows.len() {
            rows[r].bottom_segments.clear();
            if r + 1 < rows.len() {
                rows[r + 1].top_segments.clear();
            }

            let mut links: Vec<(usize, usize, usize)> =
                Vec::with_capacity(rows[r].pass_through_lanes.len() + rows[r].edges.len());
            for &pt in &rows[r].pass_through_lanes {
                links.push((pt, pt, pt % 6));
            }
            for edge in &rows[r].edges {
                links.push((edge.from_lane, edge.to_lane, edge.color_index));
            }

            if r + 1 < rows.len() && !rows[r + 1].incoming_edges.is_empty() {
                for link in &mut links {
                    if let Some(inc) = rows[r + 1]
                        .incoming_edges
                        .iter()
                        .find(|inc| inc.from_lane == link.1)
                    {
                        link.1 = inc.to_lane;
                    }
                }
            }

            rows[r].bottom_segments.reserve(links.len());
            if r + 1 < rows.len() {
                rows[r + 1].top_segments.reserve(links.len());
            }
            for (from_lane, to_lane, color_index) in links {
                let mid_x2 = from_lane + to_lane;
                rows[r].bottom_segments.push(DagSegment {
                    top_lane_x2: from_lane * 2,
                    bottom_lane_x2: mid_x2,
                    color_index,
                });
                if r + 1 < rows.len() {
                    rows[r + 1].top_segments.push(DagSegment {
                        top_lane_x2: mid_x2,
                        bottom_lane_x2: to_lane * 2,
                        color_index,
                    });
                }
            }
        }
    }
}

/// Deterministic topological lane allocator for virtualized Commit Log Canvas DAG rendering.
pub fn compute_dag_lanes(commits: &[CommitNode]) -> Vec<DagRowLayout> {
    let mut state = DagLaneState::default();
    let mut rows = Vec::with_capacity(commits.len());
    state.append_commits(commits, &mut rows);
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
        assert!(!layout[0].has_incoming_top);
        assert_eq!(layout[0].lane, 0);
        assert_eq!(layout[0].parent_lanes, vec![0, 1]);
        assert_eq!(layout[0].edges[0].kind, EdgeKind::Straight);
        assert_eq!(layout[0].edges[1].kind, EdgeKind::MergeIn);

        // c1b on lane 1 must keep lane 0 passing straight through.
        assert_eq!(layout[1].lane, 1);
        assert!(layout[1].has_incoming_top);
        assert_eq!(layout[1].pass_through_lanes, vec![0]);

        // c2 stays on lane 0 while lane 1 passes through toward c1.
        assert_eq!(layout[2].lane, 0);
        assert!(layout[2].has_incoming_top);
        assert_eq!(layout[2].pass_through_lanes, vec![1]);

        // c1 stays on lane 0 and receives the converging incoming curve from lane 1.
        assert_eq!(layout[3].lane, 0);
        assert!(layout[3].has_incoming_top);
        assert_eq!(layout[3].incoming_edges.len(), 1);
        assert_eq!(layout[3].incoming_edges[0].from_lane, 1);
        assert_eq!(layout[3].incoming_edges[0].to_lane, 0);
        assert_eq!(layout[3].incoming_edges[0].kind, EdgeKind::BranchOut);

        // Every adjacent row pair must share identical seam coordinates (`bottom_lane_x2 == top_lane_x2`).
        for pair in layout.windows(2) {
            let bot: Vec<usize> = pair[0]
                .bottom_segments
                .iter()
                .map(|s| s.bottom_lane_x2)
                .collect();
            let top: Vec<usize> = pair[1].top_segments.iter().map(|s| s.top_lane_x2).collect();
            assert_eq!(bot, top);
        }
    }

    #[test]
    fn converges_branch_back_into_existing_parent_lane() {
        // Topology where branch commits appear before the shared trunk parent:
        // m (merge) -> [base, b2], b2 -> [b1], b1 -> [base], base -> []
        let commits = vec![
            CommitNode {
                oid: "m".into(),
                parents: vec!["base".into(), "b2".into()],
                summary: "Merge".into(),
                author: "dev".into(),
                timestamp: 4,
            },
            CommitNode {
                oid: "b2".into(),
                parents: vec!["b1".into()],
                summary: "Branch 2".into(),
                author: "dev".into(),
                timestamp: 3,
            },
            CommitNode {
                oid: "b1".into(),
                parents: vec!["base".into()],
                summary: "Branch 1".into(),
                author: "dev".into(),
                timestamp: 2,
            },
            CommitNode {
                oid: "base".into(),
                parents: vec![],
                summary: "Base".into(),
                author: "dev".into(),
                timestamp: 1,
            },
        ];

        let layout = compute_dag_lanes(&commits);
        assert_eq!(layout[1].lane, 1);
        assert_eq!(layout[1].pass_through_lanes, vec![0]);
        assert_eq!(layout[2].lane, 1);
        assert_eq!(layout[2].pass_through_lanes, vec![0]);
        // b1 curves directly back into lane 0 instead of dangling on lane 1.
        assert_eq!(layout[2].edges.len(), 1);
        assert_eq!(layout[2].edges[0].from_lane, 1);
        assert_eq!(layout[2].edges[0].to_lane, 0);
        assert_eq!(layout[2].edges[0].kind, EdgeKind::BranchOut);
        assert_eq!(layout[3].lane, 0);
        assert!(layout[3].pass_through_lanes.is_empty());
        assert!(layout[3].incoming_edges.is_empty());
    }

    #[test]
    fn lays_out_10k_linear_commits_deterministically() {
        let mut commits = Vec::with_capacity(10_000);
        for i in (0..10_000).rev() {
            commits.push(CommitNode {
                oid: format!("c{i}"),
                parents: if i == 0 {
                    vec![]
                } else {
                    vec![format!("c{}", i - 1)]
                },
                summary: format!("commit {i}"),
                author: "dev".into(),
                timestamp: i as i64,
            });
        }
        let layout = compute_dag_lanes(&commits);
        assert_eq!(layout.len(), 10_000);
        assert!(layout.iter().all(|r| r.lane == 0));
    }

    #[test]
    fn incremental_dag_append_matches_full_computation() {
        let commits = vec![
            CommitNode {
                oid: "c4".into(),
                parents: vec!["c3".into(), "c2b".into()],
                summary: "Merge".into(),
                author: "dev".into(),
                timestamp: 4,
            },
            CommitNode {
                oid: "c2b".into(),
                parents: vec!["c1".into()],
                summary: "Side".into(),
                author: "dev".into(),
                timestamp: 3,
            },
            CommitNode {
                oid: "c3".into(),
                parents: vec!["c1".into()],
                summary: "Main".into(),
                author: "dev".into(),
                timestamp: 2,
            },
            CommitNode {
                oid: "c1".into(),
                parents: vec![],
                summary: "Root".into(),
                author: "dev".into(),
                timestamp: 1,
            },
        ];

        let full = compute_dag_lanes(&commits);
        for split in 1..commits.len() {
            let mut state = DagLaneState::default();
            let mut inc = Vec::new();
            state.append_commits(&commits[..split], &mut inc);
            state.append_commits(&commits[split..], &mut inc);
            assert_eq!(inc, full, "mismatch when splitting at {split}");
        }
    }
}
