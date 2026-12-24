// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::cli::{run_git, run_git_with_stdin};
use crate::worktree::{WorktreeInfo, find_branch_occupant};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Explicit confirmation guard for destructive Git operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestructiveAction {
    ResetHard { target_ref: String },
    ForceWithLeasePush { remote: String, branch: String },
    DeleteBranchForce { branch: String },
    DiscardChanges { path_count: usize },
    RemoveWorktreeForce { path: PathBuf },
}

impl DestructiveAction {
    pub fn requires_confirmation(&self) -> bool {
        true
    }

    pub fn summary(&self) -> String {
        match self {
            Self::ResetHard { target_ref } => {
                format!("Hard reset to '{target_ref}' (uncommitted changes will be lost)")
            }
            Self::ForceWithLeasePush { remote, branch } => {
                format!("Force-with-lease push '{branch}' to '{remote}'")
            }
            Self::DeleteBranchForce { branch } => {
                format!("Force delete unmerged branch '{branch}'")
            }
            Self::DiscardChanges { path_count } => {
                format!("Discard uncommitted changes in {path_count} file(s)")
            }
            Self::RemoveWorktreeForce { path } => {
                format!("Force remove worktree '{}'", path.display())
            }
        }
    }
}

/// Token proving the user explicitly confirmed a destructive action in UI.
#[derive(Debug, Clone, Copy)]
pub struct ConfirmationToken(());

impl ConfirmationToken {
    pub fn confirmed_by_user() -> Self {
        Self(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReflogEntry {
    pub oid: String,
    pub selector: String,
    pub action: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchClickAction {
    /// Branch is already checked out in another worktree; jump to it in-window.
    SwitchToWorktree(PathBuf),
    /// Safe to check out in the current worktree.
    Checkout,
}

/// Determine whether activating a branch should jump to an occupying worktree or checkout.
pub fn resolve_branch_action(worktrees: &[WorktreeInfo], branch: &str) -> BranchClickAction {
    if let Some(wt) = find_branch_occupant(worktrees, branch) {
        BranchClickAction::SwitchToWorktree(wt.path.clone())
    } else {
        BranchClickAction::Checkout
    }
}

pub async fn stage_files(repo: &Path, paths: &[&str]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = Vec::with_capacity(paths.len() + 2);
    args.push("add");
    args.push("--");
    args.extend_from_slice(paths);
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git add failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn unstage_files(repo: &Path, paths: &[&str]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = Vec::with_capacity(paths.len() + 3);
    args.push("restore");
    args.push("--staged");
    args.push("--");
    args.extend_from_slice(paths);
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git restore --staged failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Stage a single unified hunk patch directly into the Git index (`git apply --cached --unidiff-zero -`).
pub async fn stage_hunk_patch(repo: &Path, patch: &str) -> Result<()> {
    let out =
        run_git_with_stdin(repo, &["apply", "--cached", "--unidiff-zero", "-"], patch).await?;
    if !out.success() {
        bail!("git apply --cached failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Unstage a single unified hunk patch from the Git index (`git apply --cached --reverse --unidiff-zero -`).
pub async fn unstage_hunk_patch(repo: &Path, patch: &str) -> Result<()> {
    let out = run_git_with_stdin(
        repo,
        &["apply", "--cached", "--reverse", "--unidiff-zero", "-"],
        patch,
    )
    .await?;
    if !out.success() {
        bail!("git apply --cached --reverse failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Revert a single unified hunk patch in the working tree (`git apply --reverse --unidiff-zero -`).
pub async fn revert_hunk_patch(repo: &Path, patch: &str) -> Result<()> {
    let out =
        run_git_with_stdin(repo, &["apply", "--reverse", "--unidiff-zero", "-"], patch).await?;
    if !out.success() {
        bail!("git apply --reverse failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Discard working-tree modifications or delete an untracked file after explicit user confirmation.
pub async fn discard_file(
    repo: &Path,
    file_path: &str,
    is_untracked: bool,
    _confirmation: ConfirmationToken,
) -> Result<()> {
    let rel = Path::new(file_path);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        bail!("Refusing to discard path outside repository root: {file_path}");
    }
    if is_untracked {
        let canonical_repo = std::fs::canonicalize(repo)?;
        let full = repo.join(rel);
        if full.exists() {
            let canonical_target = std::fs::canonicalize(&full)?;
            if !canonical_target.starts_with(&canonical_repo) {
                bail!("Refusing to delete target outside repository root: {file_path}");
            }
            if canonical_target.is_dir() {
                std::fs::remove_dir_all(&canonical_target)?;
            } else {
                std::fs::remove_file(&canonical_target)?;
            }
        }
        return Ok(());
    }
    let out = run_git(repo, &["checkout", "--", file_path]).await?;
    if !out.success() {
        bail!("git checkout -- {file_path} failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn commit(repo: &Path, message: &str) -> Result<String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        bail!("Commit message cannot be empty");
    }
    let out = run_git(repo, &["commit", "-m", trimmed]).await?;
    if !out.success() {
        bail!("git commit failed: {}", out.stderr.trim());
    }
    Ok(out.stdout)
}

pub async fn commit_amend(repo: &Path, message: Option<&str>) -> Result<String> {
    let out = match message {
        Some(msg) if !msg.trim().is_empty() => {
            run_git(repo, &["commit", "--amend", "-m", msg.trim()]).await?
        }
        _ => run_git(repo, &["commit", "--amend", "--no-edit"]).await?,
    };
    if !out.success() {
        bail!("git commit --amend failed: {}", out.stderr.trim());
    }
    Ok(out.stdout)
}

pub async fn fetch(repo: &Path, remote: &str) -> Result<()> {
    let out = run_git(repo, &["fetch", remote, "--prune"]).await?;
    if !out.success() {
        bail!("git fetch failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn pull(repo: &Path, remote: &str, branch: &str) -> Result<()> {
    let out = run_git(repo, &["pull", "--ff-only", remote, branch]).await?;
    if !out.success() {
        bail!("git pull failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Push using `--force-with-lease` when forcing (never raw `--force`).
pub async fn push(repo: &Path, remote: &str, branch: &str, force_with_lease: bool) -> Result<()> {
    let out = if force_with_lease {
        run_git(repo, &["push", "--force-with-lease", remote, branch]).await?
    } else {
        run_git(repo, &["push", remote, branch]).await?
    };
    if !out.success() {
        bail!("git push failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn checkout_branch(repo: &Path, branch: &str) -> Result<()> {
    let out = run_git(repo, &["checkout", branch]).await?;
    if !out.success() {
        bail!("git checkout failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn stash_push(repo: &Path, message: &str) -> Result<()> {
    let out = run_git(repo, &["stash", "push", "-m", message]).await?;
    if !out.success() {
        bail!("git stash push failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn stash_pop(repo: &Path) -> Result<()> {
    let out = run_git(repo, &["stash", "pop"]).await?;
    if !out.success() {
        bail!("git stash pop failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn reset_hard(
    repo: &Path,
    target_ref: &str,
    _confirmation: ConfirmationToken,
) -> Result<()> {
    let out = run_git(repo, &["reset", "--hard", target_ref]).await?;
    if !out.success() {
        bail!("git reset --hard failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn read_reflog(repo: &Path, limit: usize) -> Result<Vec<ReflogEntry>> {
    let n = format!("-n{limit}");
    let out = run_git(repo, &["reflog", &n, "--format=%H%x1f%gd%x1f%gs%x1f%ct"]).await?;
    if !out.success() {
        if out.stderr.contains("does not have any commits yet") {
            return Ok(Vec::new());
        }
        bail!("git reflog failed: {}", out.stderr.trim());
    }
    Ok(parse_reflog(&out.stdout))
}

pub fn parse_reflog(raw: &str) -> Vec<ReflogEntry> {
    raw.lines()
        .filter_map(|line| {
            if line.trim().is_empty() {
                return None;
            }
            let mut fields = line.split('\x1f');
            let oid = fields.next()?.trim().to_string();
            let selector = fields.next().unwrap_or("").trim().to_string();
            let action = fields.next().unwrap_or("").trim().to_string();
            let timestamp = fields
                .next()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(0);
            Some(ReflogEntry {
                oid,
                selector,
                action,
                timestamp,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn resolves_branch_jump_when_occupied() {
        let wts = vec![WorktreeInfo {
            path: PathBuf::from("E:/repo-wt/feat"),
            head_oid: "aaa".into(),
            branch: Some("feat".into()),
            is_main: false,
            is_locked: false,
            lock_reason: None,
            is_prunable: false,
            dirty_count: 0,
            ahead: 0,
            behind: 0,
        }];
        assert_eq!(
            resolve_branch_action(&wts, "feat"),
            BranchClickAction::SwitchToWorktree(PathBuf::from("E:/repo-wt/feat"))
        );
        assert_eq!(
            resolve_branch_action(&wts, "other"),
            BranchClickAction::Checkout
        );
    }

    #[tokio::test]
    async fn commit_amend_stash_and_reflog_work_on_real_repo() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        stage_files(dir.path(), &["a.txt"]).await.unwrap();
        commit(dir.path(), "first").await.unwrap();

        fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        stage_files(dir.path(), &["a.txt"]).await.unwrap();
        commit_amend(dir.path(), Some("first amended"))
            .await
            .unwrap();

        let reflog = read_reflog(dir.path(), 10).await.unwrap();
        assert!(reflog.len() >= 2);
        assert!(reflog.iter().any(|e| e.action.contains("first amended")));

        fs::write(dir.path().join("a.txt"), "three\n").unwrap();
        stash_push(dir.path(), "wip").await.unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap().trim(),
            "two"
        );
        stash_pop(dir.path()).await.unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap().trim(),
            "three"
        );
    }

    #[tokio::test]
    async fn stages_single_hunk_patch_into_index() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("f.txt"), "line1\nline2\nline3\n").unwrap();
        stage_files(dir.path(), &["f.txt"]).await.unwrap();
        commit(dir.path(), "init").await.unwrap();

        fs::write(dir.path().join("f.txt"), "line1\nline2_mod\nline3\n").unwrap();
        let patch = "--- a/f.txt\n+++ b/f.txt\n@@ -2,1 +2,1 @@\n-line2\n+line2_mod\n";
        stage_hunk_patch(dir.path(), patch).await.unwrap();

        let cached = run_git(dir.path(), &["diff", "--cached", "--name-only"])
            .await
            .unwrap();
        assert!(cached.stdout.contains("f.txt"));

        unstage_hunk_patch(dir.path(), patch).await.unwrap();
        let cached_after = run_git(dir.path(), &["diff", "--cached", "--name-only"])
            .await
            .unwrap();
        assert!(!cached_after.stdout.contains("f.txt"));

        revert_hunk_patch(dir.path(), patch).await.unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("f.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "line1\nline2\nline3\n"
        );

        fs::write(dir.path().join("untracked.txt"), "temp").unwrap();
        discard_file(
            dir.path(),
            "untracked.txt",
            true,
            ConfirmationToken::confirmed_by_user(),
        )
        .await
        .unwrap();
        assert!(!dir.path().join("untracked.txt").exists());
    }

    #[tokio::test]
    async fn discard_file_rejects_path_traversal_outside_repo() {
        let parent = tempdir().expect("parent tempdir");
        let repo = parent.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        let outside = parent.path().join("outside.txt");
        fs::write(&outside, "do not delete").unwrap();

        let err = discard_file(
            &repo,
            "../outside.txt",
            true,
            ConfirmationToken::confirmed_by_user(),
        )
        .await;
        assert!(err.is_err(), "expected path traversal error");
        assert!(
            outside.exists(),
            "outside sentinel file must NEVER be deleted"
        );
    }
}
