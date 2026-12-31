//! Block-level Rich Diff aligner with prefix/suffix hash trim, bounded LCS,
//! and same-kind `Modified` block pairing.

use std::collections::HashMap;
use std::mem::discriminant;

use crate::{MAX_RICH_DIFF_LCS_CELLS, MarkdownDoc, MdBlock, RichDiffRow};

#[inline]
fn blocks_equal(old: &MarkdownDoc, i: usize, new: &MarkdownDoc, j: usize) -> bool {
    old.hashes[i] == new.hashes[j] && old.blocks[i] == new.blocks[j]
}

/// Align two [`MarkdownDoc`]s into [`RichDiffRow`]s for Side-by-Side and Unified Rich Diff.
pub fn diff_markdown_docs(old: &MarkdownDoc, new: &MarkdownDoc) -> Vec<RichDiffRow> {
    let old_len = old.blocks.len();
    let new_len = new.blocks.len();

    if old_len == 0 && new_len == 0 {
        return Vec::new();
    }
    if old_len == 0 {
        return (0..new_len)
            .map(|new_idx| RichDiffRow::Added { new_idx })
            .collect();
    }
    if new_len == 0 {
        return (0..old_len)
            .map(|old_idx| RichDiffRow::Removed { old_idx })
            .collect();
    }

    // 1. O(N + M) common prefix & suffix trim.
    let mut prefix = 0usize;
    let min_len = old_len.min(new_len);
    while prefix < min_len && blocks_equal(old, prefix, new, prefix) {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix < (old_len - prefix).min(new_len - prefix)
        && blocks_equal(old, old_len - 1 - suffix, new, new_len - 1 - suffix)
    {
        suffix += 1;
    }

    let mut raw: Vec<RichDiffRow> = Vec::with_capacity(old_len.max(new_len));
    for i in 0..prefix {
        raw.push(RichDiffRow::Unchanged {
            old_idx: i,
            new_idx: i,
        });
    }

    let mid_old_start = prefix;
    let mid_old_end = old_len - suffix;
    let mid_new_start = prefix;
    let mid_new_end = new_len - suffix;
    let m = mid_old_end - mid_old_start;
    let n = mid_new_end - mid_new_start;

    if m > 0 || n > 0 {
        let cells = m.saturating_mul(n);
        if m == 0 {
            for j in mid_new_start..mid_new_end {
                raw.push(RichDiffRow::Added { new_idx: j });
            }
        } else if n == 0 {
            for i in mid_old_start..mid_old_end {
                raw.push(RichDiffRow::Removed { old_idx: i });
            }
        } else if cells <= MAX_RICH_DIFF_LCS_CELLS {
            lcs_align(
                old,
                new,
                mid_old_start,
                mid_old_end,
                mid_new_start,
                mid_new_end,
                &mut raw,
            );
        } else {
            hash_anchor_fallback(
                old,
                new,
                mid_old_start,
                mid_old_end,
                mid_new_start,
                mid_new_end,
                &mut raw,
            );
        }
    }

    for k in 0..suffix {
        raw.push(RichDiffRow::Unchanged {
            old_idx: mid_old_end + k,
            new_idx: mid_new_end + k,
        });
    }

    // 2. Pair adjacent Removed + Added runs of the same MdBlock kind into Modified rows.
    coalesce_modified_pairs(&old.blocks, &new.blocks, raw)
}

fn lcs_align(
    old: &MarkdownDoc,
    new: &MarkdownDoc,
    old_start: usize,
    old_end: usize,
    new_start: usize,
    new_end: usize,
    out: &mut Vec<RichDiffRow>,
) {
    let m = old_end - old_start;
    let n = new_end - new_start;
    let cols = n + 1;
    let mut dp = vec![0u32; (m + 1) * cols];

    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * cols + j] = if blocks_equal(old, old_start + i, new, new_start + j) {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut i = 0usize;
    let mut j = 0usize;
    while i < m && j < n {
        if blocks_equal(old, old_start + i, new, new_start + j) {
            out.push(RichDiffRow::Unchanged {
                old_idx: old_start + i,
                new_idx: new_start + j,
            });
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            out.push(RichDiffRow::Removed {
                old_idx: old_start + i,
            });
            i += 1;
        } else {
            out.push(RichDiffRow::Added {
                new_idx: new_start + j,
            });
            j += 1;
        }
    }
    while i < m {
        out.push(RichDiffRow::Removed {
            old_idx: old_start + i,
        });
        i += 1;
    }
    while j < n {
        out.push(RichDiffRow::Added {
            new_idx: new_start + j,
        });
        j += 1;
    }
}

/// O(N + M) greedy monotonic hash-bucket alignment used when `m * n > MAX_RICH_DIFF_LCS_CELLS`.
fn hash_anchor_fallback(
    old: &MarkdownDoc,
    new: &MarkdownDoc,
    old_start: usize,
    old_end: usize,
    new_start: usize,
    new_end: usize,
    out: &mut Vec<RichDiffRow>,
) {
    let mut new_buckets: HashMap<u64, Vec<usize>> = HashMap::new();
    for (j, &h) in new.hashes.iter().enumerate().take(new_end).skip(new_start) {
        new_buckets.entry(h).or_default().push(j);
    }

    let mut cur_new = new_start;
    for i in old_start..old_end {
        let h = old.hashes[i];
        let matched = new_buckets.get(&h).and_then(|indices| {
            let pos = indices.partition_point(|&j| j < cur_new);
            indices[pos..]
                .iter()
                .copied()
                .find(|&j| old.blocks[i] == new.blocks[j])
        });
        if let Some(j) = matched {
            while cur_new < j {
                out.push(RichDiffRow::Added { new_idx: cur_new });
                cur_new += 1;
            }
            out.push(RichDiffRow::Unchanged {
                old_idx: i,
                new_idx: j,
            });
            cur_new = j + 1;
        } else {
            out.push(RichDiffRow::Removed { old_idx: i });
        }
    }
    while cur_new < new_end {
        out.push(RichDiffRow::Added { new_idx: cur_new });
        cur_new += 1;
    }
}

fn coalesce_modified_pairs(
    old_blocks: &[MdBlock],
    new_blocks: &[MdBlock],
    raw: Vec<RichDiffRow>,
) -> Vec<RichDiffRow> {
    let mut out = Vec::with_capacity(raw.len());
    let mut removed: Vec<usize> = Vec::new();
    let mut added: Vec<usize> = Vec::new();

    let flush_run =
        |removed: &mut Vec<usize>, added: &mut Vec<usize>, out: &mut Vec<RichDiffRow>| {
            if removed.is_empty() && added.is_empty() {
                return;
            }
            let mut r_idx = 0usize;
            let mut a_idx = 0usize;
            while r_idx < removed.len() && a_idx < added.len() {
                let oi = removed[r_idx];
                let ni = added[a_idx];
                if discriminant(&old_blocks[oi]) == discriminant(&new_blocks[ni]) {
                    out.push(RichDiffRow::Modified {
                        old_idx: oi,
                        new_idx: ni,
                    });
                    r_idx += 1;
                    a_idx += 1;
                } else {
                    // Look ahead briefly in `added` for a matching block kind.
                    if let Some(rel) = added[a_idx + 1..].iter().take(3).position(|&cand| {
                        discriminant(&old_blocks[oi]) == discriminant(&new_blocks[cand])
                    }) {
                        for &add_before in &added[a_idx..a_idx + 1 + rel] {
                            out.push(RichDiffRow::Added {
                                new_idx: add_before,
                            });
                        }
                        a_idx += 1 + rel;
                    } else {
                        out.push(RichDiffRow::Removed { old_idx: oi });
                        r_idx += 1;
                    }
                }
            }
            while r_idx < removed.len() {
                out.push(RichDiffRow::Removed {
                    old_idx: removed[r_idx],
                });
                r_idx += 1;
            }
            while a_idx < added.len() {
                out.push(RichDiffRow::Added {
                    new_idx: added[a_idx],
                });
                a_idx += 1;
            }
            removed.clear();
            added.clear();
        };

    for row in raw {
        match row {
            RichDiffRow::Removed { old_idx } => removed.push(old_idx),
            RichDiffRow::Added { new_idx } => added.push(new_idx),
            other => {
                flush_run(&mut removed, &mut added, &mut out);
                out.push(other);
            }
        }
    }
    flush_run(&mut removed, &mut added, &mut out);
    out.shrink_to_fit();
    out
}
