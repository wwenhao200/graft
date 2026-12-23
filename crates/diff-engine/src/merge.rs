// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0
//
// 3-way conflict state machine inspired by JetBrains/intellij-community
// `platform/diff-impl` (TextMergeViewer), licensed under Apache-2.0.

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
                true
            }
            ConflictType::RightOnly => {
                self.resolution = Resolution::AcceptRight;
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
            Resolution::Unresolved | Resolution::ManualEdit => None,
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
struct UndoEntry {
    chunk_id: usize,
    prev: Resolution,
    next: Resolution,
}

/// Interactive 3-way merge session with undo/redo and anchor positions for gutter ribbons.
#[derive(Debug, Clone, Default)]
pub struct MergeSession {
    pub chunks: Vec<MergeChunk>,
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
}

impl MergeSession {
    pub fn new(chunks: Vec<MergeChunk>) -> Self {
        Self {
            chunks,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn apply_all_non_conflicting(&mut self) -> usize {
        let mut applied = 0;
        for idx in 0..self.chunks.len() {
            let prev = self.chunks[idx].resolution;
            if self.chunks[idx].try_auto_resolve() {
                let next = self.chunks[idx].resolution;
                self.undo_stack.push(UndoEntry {
                    chunk_id: self.chunks[idx].id,
                    prev,
                    next,
                });
                applied += 1;
            }
        }
        if applied > 0 {
            self.redo_stack.clear();
        }
        applied
    }

    pub fn resolve_chunk(&mut self, chunk_id: usize, resolution: Resolution) -> bool {
        let Some(chunk) = self.chunks.iter_mut().find(|c| c.id == chunk_id) else {
            return false;
        };
        let prev = chunk.resolution;
        if prev == resolution {
            return false;
        }
        chunk.resolution = resolution;
        self.undo_stack.push(UndoEntry {
            chunk_id,
            prev,
            next: resolution,
        });
        self.redo_stack.clear();
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop() else {
            return false;
        };
        if let Some(chunk) = self.chunks.iter_mut().find(|c| c.id == entry.chunk_id) {
            chunk.resolution = entry.prev;
            self.redo_stack.push(entry);
            return true;
        }
        false
    }

    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        if let Some(chunk) = self.chunks.iter_mut().find(|c| c.id == entry.chunk_id) {
            chunk.resolution = entry.next;
            self.undo_stack.push(entry);
            return true;
        }
        false
    }

    pub fn remaining_conflicts(&self) -> usize {
        self.chunks
            .iter()
            .filter(|c| c.resolution == Resolution::Unresolved)
            .count()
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
            c += chunk
                .resolved_text()
                .as_deref()
                .unwrap_or(&chunk.base)
                .lines()
                .count()
                .max(1);
            r += chunk.right.lines().count().max(1);
        }
        anchors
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
            });
        }

        Self::new(chunks)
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
            },
            MergeChunk {
                id: 1,
                conflict_type: MergeChunk::classify("b\n", "bl\n", "br\n"),
                base: "b\n".into(),
                left: "bl\n".into(),
                right: "br\n".into(),
                resolution: Resolution::Unresolved,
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
}
