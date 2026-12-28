// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

/// Maximum visual rail lanes rendered in the Commit Log graph column.
///
/// Clamping and deduplicating emitted segments to this bound prevents repositories
/// with hundreds of long-lived remote branches from allocating O(N * branches)
/// segment arrays or overdrawing hundreds of stacked paths on the rightmost lane.
pub const MAX_RENDER_LANES: usize = 6;

#[derive(Debug, Clone)]
pub struct CommitNode {
    pub oid: String,
    pub parents: Vec<String>,
    pub summary: String,
    pub author: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DagSegment {
    /// Horizontal lane coordinate at the upper edge of the half-row, doubled (`lane * 2`) so
    /// exact midpoints between adjacent lanes (`from_lane + to_lane`) are represented as integers.
    pub top_lane_x2: u8,
    /// Horizontal lane coordinate at the lower edge of the half-row, doubled (`lane * 2`).
    pub bottom_lane_x2: u8,
    pub color_index: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagRowLayout {
    pub lane: u16,
    pub color_index: u8,
    pub is_merge: bool,
    /// Compact half-row stroke segments from `top_y` to `mid_y` (IntelliJ IDEA straight-diagonal geometry).
    pub top_segments: Vec<DagSegment>,
    /// Compact half-row stroke segments from `mid_y` to `bot_y` (IntelliJ IDEA straight-diagonal geometry).
    pub bottom_segments: Vec<DagSegment>,
}

/// Push a segment only if an identical `(top, bottom, color)` segment is not already present.
#[inline]
fn push_unique_segment(segments: &mut Vec<DagSegment>, seg: DagSegment) {
    if !segments.contains(&seg) {
        segments.push(seg);
    }
}

/// Incremental topological lane allocator for virtualized Commit Log Canvas DAG rendering.
///
/// Retaining only `active_lanes` and the single frontier row's outgoing links (`prev_links`)
/// allows new commit pages to be laid out in O(page_size) with minimal steady-state memory.
#[derive(Debug, Default, Clone)]
pub struct DagLaneState {
    active_lanes: Vec<Option<String>>,
    /// Outgoing `(from_lane, to_lane, color_index)` links of the last appended row, used to
    /// stitch the boundary seam when the next page of commits is appended.
    prev_links: Vec<(usize, usize, usize)>,
}

impl DagLaneState {
    pub fn clear(&mut self) {
        self.active_lanes.clear();
        self.prev_links.clear();
    }

    /// Append layout rows for `new_commits` onto `rows`, stitching seamlessly across page
    /// boundaries without retaining intermediate per-row scratch vectors.
    pub fn append_commits<'a, I>(&mut self, new_commits: I, rows: &mut Vec<DagRowLayout>)
    where
        I: IntoIterator<Item = &'a CommitNode>,
    {
        let iter = new_commits.into_iter();
        let (lower, _) = iter.size_hint();
        if lower > 0 {
            rows.reserve(lower);
        }

        let max_lane = MAX_RENDER_LANES - 1;
        let mut incoming_merges: Vec<(usize, usize)> = Vec::new();
        let mut links: Vec<(usize, usize, usize)> = Vec::new();

        for commit in iter {
            let lane = if let Some(idx) = self
                .active_lanes
                .iter()
                .position(|slot| slot.as_deref() == Some(commit.oid.as_str()))
            {
                idx
            } else if let Some(empty_idx) = self.active_lanes.iter().position(|s| s.is_none()) {
                self.active_lanes[empty_idx] = Some(commit.oid.clone());
                empty_idx
            } else {
                self.active_lanes.push(Some(commit.oid.clone()));
                self.active_lanes.len() - 1
            };

            // Collect pass-through rails and any duplicate rails converging into this commit
            // from the right (keeping the primary trunk on the leftmost lane).
            incoming_merges.clear();
            links.clear();
            for (i, slot) in self.active_lanes.iter().enumerate() {
                if i == lane {
                    continue;
                }
                if slot.as_deref() == Some(commit.oid.as_str()) {
                    incoming_merges.push((i, lane));
                } else if slot.is_some() {
                    links.push((i, i, i % 6));
                }
            }

            // Stitch the seam between the previous row and this row using `prev_links` and
            // `incoming_merges`, clamping and deduplicating segments to `MAX_RENDER_LANES`.
            let mut top_segments = Vec::new();
            if let Some(prev_row) = rows.last_mut() {
                prev_row.bottom_segments.clear();
                for &(from_lane, mut to_lane, color_index) in &self.prev_links {
                    if let Some(&(_, merged_to)) =
                        incoming_merges.iter().find(|&&(from, _)| from == to_lane)
                    {
                        to_lane = merged_to;
                    }
                    let c_from = from_lane.min(max_lane);
                    let c_to = to_lane.min(max_lane);
                    let mid_x2 = (c_from + c_to) as u8;
                    let color = (color_index % 6) as u8;
                    push_unique_segment(
                        &mut prev_row.bottom_segments,
                        DagSegment {
                            top_lane_x2: (c_from * 2) as u8,
                            bottom_lane_x2: mid_x2,
                            color_index: color,
                        },
                    );
                    push_unique_segment(
                        &mut top_segments,
                        DagSegment {
                            top_lane_x2: mid_x2,
                            bottom_lane_x2: (c_to * 2) as u8,
                            color_index: color,
                        },
                    );
                }
                prev_row.bottom_segments.shrink_to_fit();
            }

            // Release this commit's slot and any duplicate slots that just converged into it.
            for slot in &mut self.active_lanes {
                if slot.as_deref() == Some(commit.oid.as_str()) {
                    *slot = None;
                }
            }

            for (idx, parent_oid) in commit.parents.iter().enumerate() {
                let existing = self
                    .active_lanes
                    .iter()
                    .position(|s| s.as_deref() == Some(parent_oid.as_str()));

                if idx == 0 {
                    if let Some(ex) = existing.filter(|&ex| ex < lane) {
                        // Branch tail rejoining an existing rail to the left.
                        links.push((lane, ex, lane % 6));
                    } else {
                        self.active_lanes[lane] = Some(parent_oid.clone());
                        links.push((lane, lane, lane % 6));
                    }
                } else if let Some(ex) = existing {
                    links.push((lane, ex, ex % 6));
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
                    links.push((lane, target_lane, target_lane % 6));
                }
            }

            while matches!(self.active_lanes.last(), Some(None)) {
                self.active_lanes.pop();
            }

            // Populate tentative `bottom_segments` for this row (finalized when the next row
            // arrives, or left as-is for the last row in the list).
            let mut bottom_segments = Vec::new();
            for &(from_lane, to_lane, color_index) in &links {
                let c_from = from_lane.min(max_lane);
                let c_to = to_lane.min(max_lane);
                let mid_x2 = (c_from + c_to) as u8;
                push_unique_segment(
                    &mut bottom_segments,
                    DagSegment {
                        top_lane_x2: (c_from * 2) as u8,
                        bottom_lane_x2: mid_x2,
                        color_index: (color_index % 6) as u8,
                    },
                );
            }
            top_segments.shrink_to_fit();
            bottom_segments.shrink_to_fit();

            rows.push(DagRowLayout {
                lane: lane.min(u16::MAX as usize) as u16,
                color_index: (lane % 6) as u8,
                is_merge: commit.parents.len() > 1,
                top_segments,
                bottom_segments,
            });

            self.prev_links.clear();
            self.prev_links.extend_from_slice(&links);
        }
    }
}

/// Deterministic topological lane allocator for virtualized Commit Log Canvas DAG rendering.
pub fn compute_dag_lanes(commits: &[CommitNode]) -> Vec<DagRowLayout> {
    compute_dag_lanes_refs(commits.iter())
}

/// Zero-clone variant of `compute_dag_lanes` for filtered commit subsets.
pub fn compute_dag_lanes_refs<'a, I>(commits: I) -> Vec<DagRowLayout>
where
    I: IntoIterator<Item = &'a CommitNode>,
{
    let mut state = DagLaneState::default();
    let mut rows = Vec::new();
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
        assert_eq!(layout[0].lane, 0);
        assert_eq!(layout[1].lane, 1);
        assert_eq!(layout[2].lane, 0);
        assert_eq!(layout[3].lane, 0);
        // c1 receives converging top segments from both lane 0 and lane 1 into lane 0.
        assert!(
            layout[3]
                .top_segments
                .iter()
                .any(|s| s.top_lane_x2 == 1 && s.bottom_lane_x2 == 0)
        );

        // Every adjacent row pair must share identical seam coordinates (`bottom_lane_x2 == top_lane_x2`).
        for pair in layout.windows(2) {
            let bot: Vec<u8> = pair[0]
                .bottom_segments
                .iter()
                .map(|s| s.bottom_lane_x2)
                .collect();
            let top: Vec<u8> = pair[1].top_segments.iter().map(|s| s.top_lane_x2).collect();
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
        assert_eq!(layout[2].lane, 1);
        // b1 curves directly back into lane 0 (mid_x2 = 1) instead of dangling on lane 1.
        assert!(
            layout[2]
                .bottom_segments
                .iter()
                .any(|s| s.top_lane_x2 == 2 && s.bottom_lane_x2 == 1)
        );
        assert_eq!(layout[3].lane, 0);
        assert!(layout[3].bottom_segments.is_empty());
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
        let mut state = DagLaneState::default();
        let mut incremental = Vec::new();
        state.append_commits(&commits[..2], &mut incremental);
        state.append_commits(&commits[2..], &mut incremental);
        assert_eq!(incremental, full);
    }

    #[test]
    fn bounds_dag_segment_memory_under_many_parallel_branches() {
        assert!(std::mem::size_of::<DagSegment>() <= 4);
        // Simulate 120 concurrent open branches merging into a single trunk.
        let mut commits = Vec::with_capacity(122);
        let mut merge_parents = vec!["trunk".to_string()];
        for b in 0..120 {
            merge_parents.push(format!("branch_{b}"));
        }
        commits.push(CommitNode {
            oid: "octopus".into(),
            parents: merge_parents,
            summary: "Wide merge".into(),
            author: "dev".into(),
            timestamp: 200,
        });
        for b in 0..120 {
            commits.push(CommitNode {
                oid: format!("branch_{b}"),
                parents: vec!["trunk".into()],
                summary: format!("b {b}"),
                author: "dev".into(),
                timestamp: 100 - b as i64,
            });
        }
        commits.push(CommitNode {
            oid: "trunk".into(),
            parents: vec![],
            summary: "root".into(),
            author: "dev".into(),
            timestamp: 0,
        });

        let layout = compute_dag_lanes(&commits);
        let max_segs = layout
            .iter()
            .map(|r| r.top_segments.len().max(r.bottom_segments.len()))
            .max()
            .unwrap_or(0);
        // Clamped + deduplicated to MAX_RENDER_LANES=6, never 120 segments per row.
        assert!(
            max_segs <= MAX_RENDER_LANES * 2,
            "expected bounded segments, got {max_segs}"
        );
    }
}
