// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0
//
// 3-way conflict state machine inspired by JetBrains/intellij-community
// `platform/diff-impl` (TextMergeViewer), licensed under Apache-2.0.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictType {
    LeftOnly,
    RightOnly,
    BothIdentical,
    TrueConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Unresolved,
    AcceptLeft,
    AcceptRight,
    AcceptBothLeftFirst,
    AcceptBothRightFirst,
    Ignored,
    ManualEdit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeChunk {
    pub id: usize,
    pub conflict_type: ConflictType,
    pub base: String,
    pub left: String,
    pub right: String,
    pub resolution: Resolution,
    pub manual_text: Option<String>,
    /// True when this hunk's resolution was pre-applied by `git rerere` in the working tree.
    pub rerere_resolved: bool,
}

impl MergeChunk {
    /// Classify a 3-way chunk from base, left (ours), and right (theirs) text.
    pub fn classify(base: &str, left: &str, right: &str) -> ConflictType {
        let left_changed = left != base;
        let right_changed = right != base;
        match (left_changed, right_changed) {
            (true, false) => ConflictType::LeftOnly,
            (false, true) => ConflictType::RightOnly,
            (true, true) if left == right => ConflictType::BothIdentical,
            (true, true) => ConflictType::TrueConflict,
            (false, false) => ConflictType::BothIdentical,
        }
    }

    /// Apply IntelliJ-style "Apply All Non-Conflicting Changes" rule.
    pub fn try_auto_resolve(&mut self) -> bool {
        if self.resolution != Resolution::Unresolved {
            return false;
        }
        match self.conflict_type {
            ConflictType::LeftOnly | ConflictType::BothIdentical => {
                self.resolution = Resolution::AcceptLeft;
                self.manual_text = None;
                true
            }
            ConflictType::RightOnly => {
                self.resolution = Resolution::AcceptRight;
                self.manual_text = None;
                true
            }
            ConflictType::TrueConflict => false,
        }
    }

    pub fn resolved_text(&self) -> Option<String> {
        match self.resolution {
            Resolution::AcceptLeft => Some(self.left.clone()),
            Resolution::AcceptRight => Some(self.right.clone()),
            Resolution::AcceptBothLeftFirst => Some(format!("{}{}", self.left, self.right)),
            Resolution::AcceptBothRightFirst => Some(format!("{}{}", self.right, self.left)),
            Resolution::Ignored => Some(self.base.clone()),
            Resolution::ManualEdit => self.manual_text.clone(),
            Resolution::Unresolved => None,
        }
    }

    /// Render the current chunk text for the editable center `Result` column.
    pub fn preview_text(&self) -> String {
        if let Some(resolved) = self.resolved_text() {
            resolved
        } else if !self.base.is_empty() {
            self.base.clone()
        } else {
            self.left.clone()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeAnchor {
    pub chunk_id: usize,
    pub left_line: usize,
    pub center_line: usize,
    pub right_line: usize,
}

#[derive(Debug, Clone)]
struct ChunkDelta {
    chunk_id: usize,
    prev_res: Resolution,
    prev_manual: Option<String>,
    next_res: Resolution,
    next_manual: Option<String>,
}

#[derive(Debug, Clone)]
struct UndoEntry {
    deltas: Vec<ChunkDelta>,
}

/// Interactive 3-way merge session with undo/redo, manual edits, and anchor positions.
#[derive(Debug, Clone, Default)]
pub struct MergeSession {
    pub chunks: Vec<MergeChunk>,
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
}

fn lcs_base_matches(base: &[&str], side: &[&str]) -> Vec<Option<usize>> {
    let n = base.len();
    let m = side.len();
    let mut mapping = vec![None; n];
    if n == 0 || m == 0 {
        return mapping;
    }
    if n * m > 250_000 {
        // Fallback for very large files: match identical prefix and suffix.
        let mut prefix = 0;
        while prefix < n && prefix < m && base[prefix] == side[prefix] {
            mapping[prefix] = Some(prefix);
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix + prefix < n
            && suffix + prefix < m
            && base[n - 1 - suffix] == side[m - 1 - suffix]
        {
            mapping[n - 1 - suffix] = Some(m - 1 - suffix);
            suffix += 1;
        }
        return mapping;
    }

    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if base[i] == side[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if base[i] == side[j] {
            mapping[i] = Some(j);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    mapping
}

fn join_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(line);
    }
    out
}

impl MergeSession {
    pub fn new(chunks: Vec<MergeChunk>) -> Self {
        Self {
            chunks,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Build a real 3-way merge session from `(base, local, remote)` texts (e.g. Git index `:1:/:2:/:3:`),
    /// splitting unchanged regions as resolved clean chunks and changed regions as unresolved chunks.
    pub fn from_three_way(base: &str, local: &str, remote: &str) -> Self {
        let base_lines: Vec<&str> = base.split_inclusive('\n').collect();
        let local_lines: Vec<&str> = local.split_inclusive('\n').collect();
        let remote_lines: Vec<&str> = remote.split_inclusive('\n').collect();

        let base_to_local = lcs_base_matches(&base_lines, &local_lines);
        let base_to_remote = lcs_base_matches(&base_lines, &remote_lines);

        // Collect 3-way synchronization anchors where base line matches in both local and remote.
        let mut anchors: Vec<(usize, usize, usize)> = Vec::new();
        for bi in 0..base_lines.len() {
            if let (Some(li), Some(ri)) = (base_to_local[bi], base_to_remote[bi]) {
                let monotonic = anchors
                    .last()
                    .is_none_or(|&(pb, pl, pr)| bi > pb && li > pl && ri > pr);
                if monotonic {
                    anchors.push((bi, li, ri));
                }
            }
        }
        anchors.push((base_lines.len(), local_lines.len(), remote_lines.len()));

        let mut chunks = Vec::new();
        let mut next_id = 0usize;
        let (mut b_cur, mut l_cur, mut r_cur) = (0usize, 0usize, 0usize);
        let mut clean_buf = String::new();

        let flush_clean = |buf: &mut String, chunks: &mut Vec<MergeChunk>, next_id: &mut usize| {
            if !buf.is_empty() {
                let text = std::mem::take(buf);
                chunks.push(MergeChunk {
                    id: *next_id,
                    conflict_type: ConflictType::BothIdentical,
                    base: text.clone(),
                    left: text.clone(),
                    right: text,
                    resolution: Resolution::AcceptLeft,
                    manual_text: None,
                    rerere_resolved: false,
                });
                *next_id += 1;
            }
        };

        for (b_end, l_end, r_end) in anchors {
            if b_cur < b_end || l_cur < l_end || r_cur < r_end {
                let b_str = join_lines(&base_lines[b_cur..b_end]);
                let l_str = join_lines(&local_lines[l_cur..l_end]);
                let r_str = join_lines(&remote_lines[r_cur..r_end]);
                if b_str == l_str && l_str == r_str {
                    clean_buf.push_str(&b_str);
                } else {
                    flush_clean(&mut clean_buf, &mut chunks, &mut next_id);
                    let conflict_type = MergeChunk::classify(&b_str, &l_str, &r_str);
                    chunks.push(MergeChunk {
                        id: next_id,
                        conflict_type,
                        base: b_str,
                        left: l_str,
                        right: r_str,
                        resolution: Resolution::Unresolved,
                        manual_text: None,
                        rerere_resolved: false,
                    });
                    next_id += 1;
                }
            }
            if b_end < base_lines.len() {
                clean_buf.push_str(base_lines[b_end]);
                b_cur = b_end + 1;
                l_cur = l_end + 1;
                r_cur = r_end + 1;
            }
        }
        flush_clean(&mut clean_buf, &mut chunks, &mut next_id);

        Self::new(chunks)
    }

    pub fn apply_all_non_conflicting(&mut self) -> usize {
        let mut applied = 0;
        let mut deltas = Vec::new();
        for idx in 0..self.chunks.len() {
            let prev_res = self.chunks[idx].resolution;
            let prev_manual = self.chunks[idx].manual_text.clone();
            if self.chunks[idx].try_auto_resolve() {
                let next_res = self.chunks[idx].resolution;
                let next_manual = self.chunks[idx].manual_text.clone();
                deltas.push(ChunkDelta {
                    chunk_id: self.chunks[idx].id,
                    prev_res,
                    prev_manual,
                    next_res,
                    next_manual,
                });
                applied += 1;
            }
        }
        if !deltas.is_empty() {
            self.undo_stack.push(UndoEntry { deltas });
            self.redo_stack.clear();
        }
        applied
    }

    pub fn resolve_chunk(&mut self, chunk_id: usize, resolution: Resolution) -> bool {
        let Some(chunk) = self.chunks.iter_mut().find(|c| c.id == chunk_id) else {
            return false;
        };
        let prev_res = chunk.resolution;
        let prev_manual = chunk.manual_text.clone();
        if prev_res == resolution && prev_manual.is_none() {
            return false;
        }
        chunk.resolution = resolution;
        if resolution != Resolution::ManualEdit {
            chunk.manual_text = None;
        }
        self.undo_stack.push(UndoEntry {
            deltas: vec![ChunkDelta {
                chunk_id,
                prev_res,
                prev_manual,
                next_res: chunk.resolution,
                next_manual: chunk.manual_text.clone(),
            }],
        });
        self.redo_stack.clear();
        true
    }

    /// Record a direct manual edit for a specific chunk and push it onto the unified undo stack.
    pub fn apply_manual_edit(&mut self, chunk_id: usize, text: String) -> bool {
        let Some(chunk) = self.chunks.iter_mut().find(|c| c.id == chunk_id) else {
            return false;
        };
        let prev_res = chunk.resolution;
        let prev_manual = chunk.manual_text.clone();
        if prev_res == Resolution::ManualEdit && prev_manual.as_deref() == Some(text.as_str()) {
            return false;
        }
        chunk.resolution = Resolution::ManualEdit;
        chunk.manual_text = Some(text.clone());
        self.undo_stack.push(UndoEntry {
            deltas: vec![ChunkDelta {
                chunk_id,
                prev_res,
                prev_manual,
                next_res: Resolution::ManualEdit,
                next_manual: Some(text),
            }],
        });
        self.redo_stack.clear();
        true
    }

    /// Synchronize free-form center editor text back into the affected chunk(s), marking edited
    /// chunks as `Resolution::ManualEdit` while preserving surrounding untouched chunks.
    pub fn sync_manual_document(&mut self, full_text: &str) -> bool {
        if self.chunks.is_empty() {
            return false;
        }
        let previews: Vec<String> = self.chunks.iter().map(MergeChunk::preview_text).collect();
        let current_doc: String = previews.concat();
        if current_doc == full_text {
            return false;
        }

        // Strip matching leading chunks from the start.
        let mut prefix_chunks = 0usize;
        let mut byte_start = 0usize;
        while prefix_chunks < previews.len() {
            let p = &previews[prefix_chunks];
            if full_text[byte_start..].starts_with(p.as_str()) {
                byte_start += p.len();
                prefix_chunks += 1;
            } else {
                break;
            }
        }

        // Strip matching trailing chunks from the end.
        let mut suffix_chunks = 0usize;
        let mut byte_end = full_text.len();
        while suffix_chunks + prefix_chunks < previews.len() {
            let p = &previews[previews.len() - 1 - suffix_chunks];
            if byte_end >= byte_start + p.len()
                && full_text[byte_start..byte_end].ends_with(p.as_str())
            {
                byte_end -= p.len();
                suffix_chunks += 1;
            } else {
                break;
            }
        }

        let target_idx = if prefix_chunks < self.chunks.len() {
            prefix_chunks
        } else {
            self.chunks.len() - 1
        };
        let end_idx = self.chunks.len().saturating_sub(suffix_chunks);
        let edited_slice = full_text[byte_start..byte_end].to_string();

        // Apply edited slice to the primary changed chunk; if edit spanned multiple chunks,
        // fold the extra overlapped chunks to empty manual text in ONE atomic UndoEntry batch.
        let mut deltas = Vec::new();
        {
            let chunk = &mut self.chunks[target_idx];
            let prev_res = chunk.resolution;
            let prev_manual = chunk.manual_text.clone();
            if prev_res != Resolution::ManualEdit
                || prev_manual.as_deref() != Some(edited_slice.as_str())
            {
                chunk.resolution = Resolution::ManualEdit;
                chunk.manual_text = Some(edited_slice.clone());
                deltas.push(ChunkDelta {
                    chunk_id: chunk.id,
                    prev_res,
                    prev_manual,
                    next_res: Resolution::ManualEdit,
                    next_manual: Some(edited_slice),
                });
            }
        }
        for chunk in self.chunks.iter_mut().take(end_idx).skip(target_idx + 1) {
            let prev_res = chunk.resolution;
            let prev_manual = chunk.manual_text.clone();
            if prev_res != Resolution::ManualEdit || prev_manual.as_deref() != Some("") {
                chunk.resolution = Resolution::ManualEdit;
                chunk.manual_text = Some(String::new());
                deltas.push(ChunkDelta {
                    chunk_id: chunk.id,
                    prev_res,
                    prev_manual,
                    next_res: Resolution::ManualEdit,
                    next_manual: Some(String::new()),
                });
            }
        }
        if deltas.is_empty() {
            return false;
        }
        self.undo_stack.push(UndoEntry { deltas });
        self.redo_stack.clear();
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop() else {
            return false;
        };
        let mut restored = false;
        for delta in entry.deltas.iter().rev() {
            if let Some(chunk) = self.chunks.iter_mut().find(|c| c.id == delta.chunk_id) {
                chunk.resolution = delta.prev_res;
                chunk.manual_text = delta.prev_manual.clone();
                restored = true;
            }
        }
        if restored {
            self.redo_stack.push(entry);
        }
        restored
    }

    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        let mut reapplied = false;
        for delta in &entry.deltas {
            if let Some(chunk) = self.chunks.iter_mut().find(|c| c.id == delta.chunk_id) {
                chunk.resolution = delta.next_res;
                chunk.manual_text = delta.next_manual.clone();
                reapplied = true;
            }
        }
        if reapplied {
            self.undo_stack.push(entry);
        }
        reapplied
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn remaining_conflicts(&self) -> usize {
        self.chunks
            .iter()
            .filter(|c| c.resolution == Resolution::Unresolved)
            .count()
    }

    /// Return the 0-based line range each chunk currently occupies in the center `Result` column.
    /// Empty chunks occupy an empty `line..line` range so subsequent ribbons never drift downward.
    pub fn chunk_result_line_ranges(&self) -> Vec<(usize, Range<usize>)> {
        let mut line = 0usize;
        let mut ranges = Vec::with_capacity(self.chunks.len());
        for chunk in &self.chunks {
            let text = chunk.preview_text();
            let count = if text.is_empty() {
                0
            } else {
                text.lines().count()
            };
            ranges.push((chunk.id, line..(line + count)));
            line += count;
        }
        ranges
    }

    pub fn build_anchors(&self) -> Vec<MergeAnchor> {
        let (mut l, mut c, mut r) = (0usize, 0usize, 0usize);
        let mut anchors = Vec::with_capacity(self.chunks.len());
        for chunk in &self.chunks {
            anchors.push(MergeAnchor {
                chunk_id: chunk.id,
                left_line: l,
                center_line: c,
                right_line: r,
            });
            l += chunk.left.lines().count().max(1);
            c += chunk.preview_text().lines().count().max(1);
            r += chunk.right.lines().count().max(1);
        }
        anchors
    }

    /// Render the current editable document preview (including unresolved placeholders).
    pub fn render_preview_text(&self) -> String {
        let mut out = String::new();
        for chunk in &self.chunks {
            out.push_str(&chunk.preview_text());
        }
        out
    }

    pub fn render_merged_output(&self) -> Option<String> {
        let mut out = String::new();
        for chunk in &self.chunks {
            out.push_str(&chunk.resolved_text()?);
        }
        Some(out)
    }

    /// Parse standard Git conflict markers (`<<<<<<<`, optional `|||||||`, `=======`, `>>>>>>>`)
    /// into a 3-way `MergeSession` where clean regions are pre-resolved and conflicts are unresolved.
    pub fn from_conflict_markers(content: &str) -> Self {
        enum State {
            Clean,
            Left,
            Base,
            Right,
        }

        let mut chunks = Vec::new();
        let mut next_id = 0usize;
        let mut state = State::Clean;
        let mut clean_buf = String::new();
        let mut left_buf = String::new();
        let mut base_buf = String::new();
        let mut right_buf = String::new();

        for line in content.split_inclusive('\n') {
            let trimmed = line.trim_end_matches(['\r', '\n']);
            match state {
                State::Clean => {
                    if trimmed.starts_with("<<<<<<<") {
                        if !clean_buf.is_empty() {
                            let text = std::mem::take(&mut clean_buf);
                            chunks.push(MergeChunk {
                                id: next_id,
                                conflict_type: ConflictType::BothIdentical,
                                base: text.clone(),
                                left: text.clone(),
                                right: text,
                                resolution: Resolution::AcceptLeft,
                                manual_text: None,
                                rerere_resolved: false,
                            });
                            next_id += 1;
                        }
                        state = State::Left;
                    } else {
                        clean_buf.push_str(line);
                    }
                }
                State::Left => {
                    if trimmed.starts_with("|||||||") {
                        state = State::Base;
                    } else if trimmed.starts_with("=======") {
                        state = State::Right;
                    } else {
                        left_buf.push_str(line);
                    }
                }
                State::Base => {
                    if trimmed.starts_with("=======") {
                        state = State::Right;
                    } else {
                        base_buf.push_str(line);
                    }
                }
                State::Right => {
                    if trimmed.starts_with(">>>>>>>") {
                        let left = std::mem::take(&mut left_buf);
                        let base = std::mem::take(&mut base_buf);
                        let right = std::mem::take(&mut right_buf);
                        let conflict_type = MergeChunk::classify(&base, &left, &right);
                        chunks.push(MergeChunk {
                            id: next_id,
                            conflict_type,
                            base,
                            left,
                            right,
                            resolution: Resolution::Unresolved,
                            manual_text: None,
                            rerere_resolved: false,
                        });
                        next_id += 1;
                        state = State::Clean;
                    } else {
                        right_buf.push_str(line);
                    }
                }
            }
        }

        if !clean_buf.is_empty() {
            chunks.push(MergeChunk {
                id: next_id,
                conflict_type: ConflictType::BothIdentical,
                base: clean_buf.clone(),
                left: clean_buf.clone(),
                right: clean_buf,
                resolution: Resolution::AcceptLeft,
                manual_text: None,
                rerere_resolved: false,
            });
        }

        Self::new(chunks)
    }

    /// Return IDs of all chunks that are still unresolved.
    pub fn unresolved_chunk_ids(&self) -> Vec<usize> {
        self.chunks
            .iter()
            .filter(|c| c.resolution == Resolution::Unresolved)
            .map(|c| c.id)
            .collect()
    }

    /// Count how many chunks were auto-resolved by `git rerere`.
    pub fn rerere_resolved_count(&self) -> usize {
        self.chunks.iter().filter(|c| c.rerere_resolved).count()
    }

    /// Detect when `git rerere` already resolved conflicts in the working tree (no conflict markers
    /// remain even though index stages 1/2/3 are unmerged) and map each resolved hunk back onto
    /// the 3-way chunks with `rerere_resolved = true`.
    pub fn detect_and_apply_rerere(&mut self, working_text: &str) -> usize {
        if working_text.contains("<<<<<<<") || working_text.contains(">>>>>>>") {
            return 0;
        }
        if self.remaining_conflicts() == 0 {
            return 0;
        }
        let mut cursor = 0usize;
        let mut applied = 0usize;
        let len = self.chunks.len();

        for i in 0..len {
            let is_clean_anchor = self.chunks[i].conflict_type == ConflictType::BothIdentical
                && self.chunks[i].left == self.chunks[i].base
                && self.chunks[i].right == self.chunks[i].base;
            if is_clean_anchor {
                let anchor = &self.chunks[i].base;
                if let Some(pos) = working_text[cursor..].find(anchor.as_str()) {
                    cursor += pos + anchor.len();
                }
                continue;
            }
            if self.chunks[i].resolution != Resolution::Unresolved {
                continue;
            }
            let next_anchor_pos = ((i + 1)..len).find_map(|j| {
                let ch = &self.chunks[j];
                let clean = ch.conflict_type == ConflictType::BothIdentical
                    && ch.left == ch.base
                    && ch.right == ch.base
                    && !ch.base.is_empty();
                if clean {
                    working_text[cursor..]
                        .find(ch.base.as_str())
                        .map(|rel| cursor + rel)
                } else {
                    None
                }
            });
            let end_pos = next_anchor_pos.unwrap_or(working_text.len());
            if end_pos < cursor {
                continue;
            }
            let slice = &working_text[cursor..end_pos];
            let chunk = &mut self.chunks[i];
            if slice == chunk.left {
                chunk.resolution = Resolution::AcceptLeft;
                chunk.manual_text = None;
            } else if slice == chunk.right {
                chunk.resolution = Resolution::AcceptRight;
                chunk.manual_text = None;
            } else if slice == format!("{}{}", chunk.left, chunk.right) {
                chunk.resolution = Resolution::AcceptBothLeftFirst;
                chunk.manual_text = None;
            } else if slice == format!("{}{}", chunk.right, chunk.left) {
                chunk.resolution = Resolution::AcceptBothRightFirst;
                chunk.manual_text = None;
            } else {
                chunk.resolution = Resolution::ManualEdit;
                chunk.manual_text = Some(slice.to_string());
            }
            chunk.rerere_resolved = true;
            cursor = end_pos;
            applied += 1;
        }
        applied
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_resolves_non_conflicting_chunks_only() {
        let mut left_only = MergeChunk {
            id: 0,
            conflict_type: ConflictType::LeftOnly,
            base: "a\n".into(),
            left: "b\n".into(),
            right: "a\n".into(),
            resolution: Resolution::Unresolved,
            manual_text: None,
            rerere_resolved: false,
        };
        assert!(left_only.try_auto_resolve());
        assert_eq!(left_only.resolved_text().as_deref(), Some("b\n"));

        let mut conflict = MergeChunk {
            id: 1,
            conflict_type: ConflictType::TrueConflict,
            base: "a\n".into(),
            left: "b\n".into(),
            right: "c\n".into(),
            resolution: Resolution::Unresolved,
            manual_text: None,
            rerere_resolved: false,
        };
        assert!(!conflict.try_auto_resolve());
        assert_eq!(conflict.resolution, Resolution::Unresolved);
    }

    #[test]
    fn supports_undo_redo_and_anchor_mapping() {
        let mut session = MergeSession::new(vec![
            MergeChunk {
                id: 0,
                conflict_type: MergeChunk::classify("a\n", "a1\n", "a\n"),
                base: "a\n".into(),
                left: "a1\n".into(),
                right: "a\n".into(),
                resolution: Resolution::Unresolved,
                manual_text: None,
                rerere_resolved: false,
            },
            MergeChunk {
                id: 1,
                conflict_type: MergeChunk::classify("b\n", "bl\n", "br\n"),
                base: "b\n".into(),
                left: "bl\n".into(),
                right: "br\n".into(),
                resolution: Resolution::Unresolved,
                manual_text: None,
                rerere_resolved: false,
            },
        ]);

        assert_eq!(session.apply_all_non_conflicting(), 1);
        assert_eq!(session.remaining_conflicts(), 1);
        assert!(session.render_merged_output().is_none());

        assert!(session.resolve_chunk(1, Resolution::AcceptBothLeftFirst));
        assert_eq!(session.remaining_conflicts(), 0);
        assert_eq!(
            session.render_merged_output().as_deref(),
            Some("a1\nbl\nbr\n")
        );

        assert!(session.undo());
        assert_eq!(session.remaining_conflicts(), 1);
        assert!(session.redo());
        assert_eq!(session.remaining_conflicts(), 0);
        assert_eq!(session.build_anchors().len(), 2);
    }

    #[test]
    fn parses_git_conflict_markers_into_merge_session() {
        let raw = "head\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feat\ntail\n";
        let mut session = MergeSession::from_conflict_markers(raw);
        assert_eq!(session.chunks.len(), 3);
        assert_eq!(session.remaining_conflicts(), 1);
        assert!(session.resolve_chunk(1, Resolution::AcceptRight));
        assert_eq!(
            session.render_merged_output().as_deref(),
            Some("head\ntheirs\ntail\n")
        );
    }

    #[test]
    fn three_way_auto_resolves_non_conflicting_and_tracks_manual_edit_undo() {
        let base = "line1\nline2\nline3\nline4\nline5\n";
        let local = "line1_left\nline2\nline3_ours\nline4\nline5\n";
        let remote = "line1\nline2\nline3_theirs\nline4\nline5_right\n";

        let mut session = MergeSession::from_three_way(base, local, remote);
        let auto_count = session.apply_all_non_conflicting();
        assert_eq!(
            auto_count, 2,
            "left-only and right-only chunks auto-resolve"
        );
        assert_eq!(session.remaining_conflicts(), 1);

        let conflict_id = session
            .chunks
            .iter()
            .find(|c| c.resolution == Resolution::Unresolved)
            .expect("one remaining true conflict")
            .id;

        assert!(session.apply_manual_edit(conflict_id, "line3_custom\n".into()));
        assert_eq!(session.remaining_conflicts(), 0);
        assert_eq!(
            session.render_merged_output().as_deref(),
            Some("line1_left\nline2\nline3_custom\nline4\nline5_right\n")
        );

        let ranges = session.chunk_result_line_ranges();
        assert_eq!(ranges.len(), session.chunks.len());

        assert!(session.undo());
        assert_eq!(session.remaining_conflicts(), 1);
        assert!(session.redo());
        assert_eq!(
            session.render_merged_output().as_deref(),
            Some("line1_left\nline2\nline3_custom\nline4\nline5_right\n")
        );
    }

    #[test]
    fn sync_manual_document_multi_chunk_edit_undoes_atomically_without_corrupting_text() {
        let base = "a\nb\nc\nd\n";
        let local = "a_l\nb\nc_l\nd\n";
        let remote = "a_r\nb\nc_r\nd\n";
        let mut session = MergeSession::from_three_way(base, local, remote);
        let original = session.render_preview_text();

        let edited = "merged_all_three\nd\n";
        assert!(session.sync_manual_document(edited));
        assert_eq!(session.render_preview_text(), edited);

        // A single Undo must atomically restore the ENTIRE prior document without duplicating text.
        assert!(session.undo());
        assert_eq!(session.render_preview_text(), original);

        // And a single Redo must cleanly re-apply the entire multi-chunk manual edit.
        assert!(session.redo());
        assert_eq!(session.render_preview_text(), edited);
    }

    #[test]
    fn chunk_result_line_ranges_gives_zero_lines_for_empty_ignored_chunk() {
        let base = "head\nmid\ntail\n";
        let local = "head\nmid_l\ntail\n";
        let remote = "head\nmid_r\ntail\n";
        let mut session = MergeSession::from_three_way(base, local, remote);
        let mid_id = session.chunks[1].id;
        assert!(session.apply_manual_edit(mid_id, String::new()));

        let ranges = session.chunk_result_line_ranges();
        assert_eq!(ranges[0].1, 0..1);
        assert_eq!(
            ranges[1].1,
            1..1,
            "empty deleted/folded chunk must occupy 0 lines so following ribbons stay aligned"
        );
        assert_eq!(ranges[2].1, 1..2);
    }

    #[test]
    fn detect_and_apply_rerere_resolves_true_conflict_hunks() {
        let base = "head\nval = 1\ntail\n";
        let local = "head\nval = 2\ntail\n";
        let remote = "head\nval = 3\ntail\n";
        let mut session = MergeSession::from_three_way(base, local, remote);
        assert_eq!(session.remaining_conflicts(), 1);
        assert_eq!(session.rerere_resolved_count(), 0);

        let with_markers = "head\n<<<<<<< HEAD\nval = 2\n=======\nval = 3\n>>>>>>> branch\ntail\n";
        assert_eq!(session.detect_and_apply_rerere(with_markers), 0);
        assert_eq!(session.remaining_conflicts(), 1);

        let rerere_text = "head\nval = 2 + 3\ntail\n";
        assert_eq!(session.detect_and_apply_rerere(rerere_text), 1);
        assert_eq!(session.remaining_conflicts(), 0);
        assert_eq!(session.rerere_resolved_count(), 1);
        assert_eq!(session.render_merged_output().as_deref(), Some(rerere_text));
    }
}
