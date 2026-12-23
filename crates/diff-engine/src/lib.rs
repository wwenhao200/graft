// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod merge;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
    Padding,
}

#[derive(Debug, Clone)]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<(DiffLineKind, String)>,
}

/// Detect Git LFS pointer files so Diff renders metadata instead of raw pointer text.
pub fn is_git_lfs_pointer(content: &str) -> bool {
    content.starts_with("version https://git-lfs.github.com/spec/v1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_lfs_pointer() {
        let ptr = "version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 123\n";
        assert!(is_git_lfs_pointer(ptr));
        assert!(!is_git_lfs_pointer("fn main() {}"));
    }
}
