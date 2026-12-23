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

#[derive(Debug, Clone)]
pub struct MergeChunk {
    pub id: usize,
    pub conflict_type: ConflictType,
    pub base: String,
    pub left: String,
    pub right: String,
    pub resolution: Resolution,
}

impl MergeChunk {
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
}
