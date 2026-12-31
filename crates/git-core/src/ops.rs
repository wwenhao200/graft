// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::cli::{run_git, run_git_with_stdin, run_git_with_stdin_bytes, spawn_git_stdout};
use crate::worktree::{WorktreeInfo, find_branch_occupant};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StashEntry {
    pub index: usize,
    pub selector: String,
    pub message: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShelfEntry {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub size_bytes: u64,
}

/// Compact per-line Git Blame metadata sharing `Arc<str>` commit fields across all
/// lines authored by the same commit (avoids thousands of duplicate heap `String`s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    pub oid: std::sync::Arc<str>,
    pub author: std::sync::Arc<str>,
    pub author_email: std::sync::Arc<str>,
    pub timestamp: i64,
    pub summary: std::sync::Arc<str>,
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

/// Extra flags for `git commit`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitOptions {
    pub amend: bool,
    pub signoff: bool,
    pub no_verify: bool,
    pub gpg_sign: bool,
    pub author: Option<String>,
}

/// A `TODO`/`FIXME` token found in a staged diff added line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoMatch {
    pub path: String,
    pub line: usize,
    pub snippet: String,
}

/// Strategy used by `rollback_entries` for each selected/targeted working-tree path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackKind {
    /// Tracked file with staged and/or unstaged edits: restore index and working tree to `HEAD`.
    TrackedToHead,
    /// Staged rename (`R `): unstage/remove destination path and restore `original_path` from `HEAD`.
    RevertRename,
    /// Newly added staged file (`A `, absent from `HEAD`): unstage back to untracked without deleting from disk.
    UnstageAdded,
    /// Explicitly confirmed untracked file/directory: remove from disk within the repo root.
    DeleteUntracked,
}

/// Single path and rollback strategy passed to `rollback_entries`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackTarget {
    pub path: String,
    pub original_path: Option<String>,
    pub kind: RollbackKind,
}

/// Aggregate counts reported after `rollback_entries` finishes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RollbackSummary {
    pub reverted: usize,
    pub unstaged: usize,
    pub deleted: usize,
}

/// Full outcome of a `git commit` invocation, including hook stdout/stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRunOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub combined: String,
}

/// Strip `#`-prefixed Git comment lines from a commit template and trim outer whitespace.
pub fn parse_commit_template_text(raw: &str) -> Option<String> {
    let filtered: Vec<&str> = raw
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    let joined = filtered.join("\n");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Read the repository's configured commit message template (`commit.template` or `.gitmessage`).
pub async fn read_commit_template(repo: &Path) -> Option<String> {
    if let Ok(out) = run_git(repo, &["config", "--path", "--get", "commit.template"]).await
        && out.success()
    {
        let configured = out.stdout.trim();
        if !configured.is_empty() {
            let candidate = std::path::PathBuf::from(configured);
            let resolved = if candidate.is_absolute() {
                candidate
            } else {
                repo.join(candidate)
            };
            if let Ok(raw) = std::fs::read_to_string(&resolved)
                && let Some(parsed) = parse_commit_template_text(&raw)
            {
                return Some(parsed);
            }
        }
    }

    let fallback = repo.join(".gitmessage");
    if let Ok(raw) = std::fs::read_to_string(&fallback) {
        return parse_commit_template_text(&raw);
    }

    None
}

/// Read the full commit message (`%B`) of `HEAD` for Amend autofill.
pub async fn read_head_commit_message(repo: &Path) -> Result<String> {
    let out = run_git(repo, &["log", "-1", "--pretty=%B"]).await?;
    if !out.success() {
        bail!("git log -1 failed: {}", out.stderr.trim());
    }
    Ok(out.stdout.trim_end().to_string())
}

/// Create or amend a commit and return the full stdout/stderr (including hook output).
pub async fn commit_with_options_detailed(
    repo: &Path,
    message: Option<&str>,
    opts: CommitOptions,
) -> Result<CommitRunOutput> {
    let trimmed = message.map(str::trim).filter(|s| !s.is_empty());
    if !opts.amend && trimmed.is_none() {
        bail!("Commit message cannot be empty");
    }
    let mut args = vec!["commit"];
    if opts.amend {
        args.push("--amend");
    }
    if opts.signoff {
        args.push("--signoff");
    }
    if opts.no_verify {
        args.push("--no-verify");
    }
    if opts.gpg_sign {
        args.push("-S");
    }
    let author_trimmed = opts
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(author) = author_trimmed {
        args.push("--author");
        args.push(author);
    }
    if let Some(msg) = trimmed {
        args.push("-m");
        args.push(msg);
    } else {
        args.push("--no-edit");
    }
    let out = run_git(repo, &args).await?;
    let stdout_t = out.stdout.trim();
    let stderr_t = out.stderr.trim();
    let combined = match (stdout_t.is_empty(), stderr_t.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout_t.to_string(),
        (true, false) => stderr_t.to_string(),
        (false, false) => format!("{stdout_t}\n{stderr_t}"),
    };
    Ok(CommitRunOutput {
        success: out.success(),
        stdout: out.stdout,
        stderr: out.stderr,
        combined,
    })
}

/// Commit only `selected_paths` (IntelliJ IDEA Changelist checkbox model) without requiring
/// prior `git add` staging and without pulling in unchecked externally-staged files.
///
/// - Normal repo with `HEAD`: registers `untracked_paths` with `git add --intent-to-add` and runs
///   `git commit --only -- <selected_paths>` (restoring intent-to-add entries on failure).
/// - Message-only `--amend` (`selected_paths.is_empty()`): runs `git commit --amend --only`.
/// - Unborn `HEAD` or active merge (`MERGE_HEAD`): stages `selected_paths` and runs `git commit`.
pub async fn commit_selected_paths_detailed(
    repo: &Path,
    message: Option<&str>,
    selected_paths: &[String],
    untracked_paths: &[String],
    opts: CommitOptions,
) -> Result<CommitRunOutput> {
    let trimmed = message.map(str::trim).filter(|s| !s.is_empty());
    if !opts.amend && trimmed.is_none() {
        bail!("Commit message cannot be empty");
    }
    if !opts.amend && selected_paths.is_empty() {
        bail!("No files selected for commit");
    }

    let has_head = run_git(repo, &["rev-parse", "--verify", "HEAD"])
        .await
        .is_ok_and(|o| o.success());
    let is_merging = run_git(repo, &["rev-parse", "--verify", "MERGE_HEAD"])
        .await
        .is_ok_and(|o| o.success());

    if !has_head || is_merging {
        if !selected_paths.is_empty() {
            let mut add_args = vec!["add", "--"];
            add_args.extend(selected_paths.iter().map(String::as_str));
            let add_out = run_git(repo, &add_args).await?;
            if !add_out.success() {
                bail!("git add selected files failed: {}", add_out.stderr.trim());
            }
        }
        return commit_with_options_detailed(repo, message, opts).await;
    }

    if !untracked_paths.is_empty() {
        let mut ita_args = vec!["add", "--intent-to-add", "--"];
        ita_args.extend(untracked_paths.iter().map(String::as_str));
        let ita_out = run_git(repo, &ita_args).await?;
        if !ita_out.success() {
            bail!("git add --intent-to-add failed: {}", ita_out.stderr.trim());
        }
    }

    let mut args = vec!["commit", "--only"];
    if opts.amend {
        args.push("--amend");
    }
    if opts.signoff {
        args.push("--signoff");
    }
    if opts.no_verify {
        args.push("--no-verify");
    }
    if opts.gpg_sign {
        args.push("-S");
    }
    let author_trimmed = opts
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(author) = author_trimmed {
        args.push("--author");
        args.push(author);
    }
    if let Some(msg) = trimmed {
        args.push("-m");
        args.push(msg);
    } else {
        args.push("--no-edit");
    }
    if !selected_paths.is_empty() {
        args.push("--");
        args.extend(selected_paths.iter().map(String::as_str));
    }

    let out = run_git(repo, &args).await?;
    if !out.success() && !untracked_paths.is_empty() {
        let mut reset_args = vec!["reset", "--"];
        reset_args.extend(untracked_paths.iter().map(String::as_str));
        let _ = run_git(repo, &reset_args).await;
    }

    let stdout_t = out.stdout.trim();
    let stderr_t = out.stderr.trim();
    let combined = match (stdout_t.is_empty(), stderr_t.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout_t.to_string(),
        (true, false) => stderr_t.to_string(),
        (false, false) => format!("{stdout_t}\n{stderr_t}"),
    };
    Ok(CommitRunOutput {
        success: out.success(),
        stdout: out.stdout,
        stderr: out.stderr,
        combined,
    })
}

fn parse_diff_todos(raw: &str, matches: &mut Vec<TodoMatch>, max_matches: usize) {
    let mut current_path = String::new();
    let mut current_line: usize = 0;
    let mut in_hunk = false;

    for line in raw.lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
            continue;
        }
        if !in_hunk {
            if let Some(rest) = line.strip_prefix("+++ b/") {
                current_path = rest.trim().to_string();
                current_line = 0;
                continue;
            }
            if line.starts_with("+++ ") || line.starts_with("--- ") {
                continue;
            }
        }
        if let Some(hunk) = line.strip_prefix("@@ ") {
            in_hunk = true;
            if let Some(plus_part) = hunk.split(" +").nth(1) {
                let start_str = plus_part.split([',', ' ']).next().unwrap_or("1");
                current_line = start_str.parse::<usize>().unwrap_or(1);
            }
            continue;
        }
        if in_hunk && let Some(added) = line.strip_prefix('+') {
            let upper = added.to_ascii_uppercase();
            if upper.contains("TODO") || upper.contains("FIXME") {
                let snippet: String = added.trim().chars().take(100).collect();
                matches.push(TodoMatch {
                    path: current_path.clone(),
                    line: current_line.max(1),
                    snippet,
                });
                if matches.len() >= max_matches {
                    break;
                }
            }
            current_line = current_line.saturating_add(1);
        }
    }
}

/// Scan staged added lines (`git diff --cached -U0`) for `TODO` or `FIXME` markers.
/// Output scanning is bounded to 1 MiB and 20 matches so large commits never stall the UI.
pub async fn scan_staged_todos(repo: &Path) -> Result<Vec<TodoMatch>> {
    const MAX_SCAN_BYTES: usize = 1_048_576;
    const MAX_MATCHES: usize = 20;

    let out = run_git(
        repo,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--cached",
            "-U0",
            "--no-color",
        ],
    )
    .await?;
    if !out.success() {
        return Ok(Vec::new());
    }

    let raw = if out.stdout.len() > MAX_SCAN_BYTES {
        let mut end = MAX_SCAN_BYTES;
        while end > 0 && !out.stdout.is_char_boundary(end) {
            end -= 1;
        }
        &out.stdout[..end]
    } else {
        out.stdout.as_str()
    };

    let mut matches = Vec::new();
    parse_diff_todos(raw, &mut matches, MAX_MATCHES);
    Ok(matches)
}

/// Scan checked working-tree paths (`tracked_paths` against `HEAD`, plus `untracked_paths` on disk)
/// for `TODO` or `FIXME` markers prior to a Changelist-style commit.
pub async fn scan_paths_todos(
    repo: &Path,
    tracked_paths: &[String],
    untracked_paths: &[String],
) -> Result<Vec<TodoMatch>> {
    const MAX_SCAN_BYTES: usize = 1_048_576;
    const MAX_MATCHES: usize = 20;

    let mut matches = Vec::new();

    if !tracked_paths.is_empty() {
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "diff",
            "HEAD",
            "-U0",
            "--no-color",
            "--",
        ];
        args.extend(tracked_paths.iter().map(String::as_str));
        let out = run_git(repo, &args).await?;
        if out.success() {
            let raw = if out.stdout.len() > MAX_SCAN_BYTES {
                let mut end = MAX_SCAN_BYTES;
                while end > 0 && !out.stdout.is_char_boundary(end) {
                    end -= 1;
                }
                &out.stdout[..end]
            } else {
                out.stdout.as_str()
            };
            parse_diff_todos(raw, &mut matches, MAX_MATCHES);
        }
    }

    let mut remaining_bytes = MAX_SCAN_BYTES;
    for rel in untracked_paths {
        if matches.len() >= MAX_MATCHES || remaining_bytes == 0 {
            break;
        }
        let Ok(target) = validate_repo_relative_path(repo, rel) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&target) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let slice = if bytes.len() > remaining_bytes {
            &bytes[..remaining_bytes]
        } else {
            &bytes[..]
        };
        remaining_bytes = remaining_bytes.saturating_sub(slice.len());
        let text = String::from_utf8_lossy(slice);
        for (idx, line) in text.lines().enumerate() {
            let upper = line.to_ascii_uppercase();
            if upper.contains("TODO") || upper.contains("FIXME") {
                matches.push(TodoMatch {
                    path: rel.clone(),
                    line: idx + 1,
                    snippet: line.trim().chars().take(100).collect(),
                });
                if matches.len() >= MAX_MATCHES {
                    break;
                }
            }
        }
    }

    Ok(matches)
}

/// Validate that `rel` is a non-empty relative path consisting solely of normal path segments
/// (blocking `..`, root dirs, and Windows drive prefixes) and that its canonicalized parent stays within `repo`.
fn validate_repo_relative_path(repo: &Path, rel: &str) -> Result<std::path::PathBuf> {
    if rel.trim().is_empty() {
        bail!("Refusing to modify empty path");
    }
    let bytes = rel.as_bytes();
    if bytes.contains(&0)
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        bail!("Refusing to access rooted or drive-prefixed path: {rel}");
    }
    let rel_path = Path::new(rel);
    let mut saw_normal = false;
    for comp in rel_path.components() {
        match comp {
            std::path::Component::Normal(_) => saw_normal = true,
            _ => bail!("Refusing to access path outside repository: {rel}"),
        }
    }
    if !saw_normal {
        bail!("Refusing to access invalid relative path: {rel}");
    }
    let canon_repo = std::fs::canonicalize(repo)?;
    let target = repo.join(rel_path);
    if let Some(parent) = target.parent()
        && parent.exists()
    {
        let canon_parent = std::fs::canonicalize(parent)?;
        if !canon_parent.starts_with(&canon_repo) {
            bail!("Refusing to traverse symlink outside repository: {rel}");
        }
    }
    Ok(target)
}

fn remove_untracked_safely(target: &Path) -> Result<bool> {
    let meta = match std::fs::symlink_metadata(target) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        // Unlink the symlink itself; never recurse into its target via `remove_dir_all`.
        if std::fs::remove_file(target).is_err() {
            std::fs::remove_dir(target)?;
        }
        return Ok(true);
    }
    if meta.file_type().is_dir() {
        std::fs::remove_dir_all(target)?;
        Ok(true)
    } else {
        std::fs::remove_file(target)?;
        Ok(true)
    }
}

/// Safely rollback mixed working-tree targets:
/// - `TrackedToHead`: restores both index and working tree to `HEAD`.
/// - `RevertRename`: unstages/removes the renamed destination and restores `original_path` from `HEAD`.
/// - `UnstageAdded`: removes from index (`git restore --staged`) without deleting from disk.
/// - `DeleteUntracked`: deletes untracked path strictly inside `repo` (rejects traversal/symlinks/prefixes).
pub async fn rollback_entries(repo: &Path, targets: &[RollbackTarget]) -> Result<RollbackSummary> {
    let mut tracked = Vec::new();
    let mut renames: Vec<(&str, &str)> = Vec::new();
    let mut unstage_added = Vec::new();
    let mut delete_untracked = Vec::new();

    for t in targets {
        match t.kind {
            RollbackKind::TrackedToHead => tracked.push(t.path.as_str()),
            RollbackKind::RevertRename => {
                if let Some(orig) = t.original_path.as_deref() {
                    renames.push((t.path.as_str(), orig));
                } else {
                    tracked.push(t.path.as_str());
                }
            }
            RollbackKind::UnstageAdded => unstage_added.push(t.path.as_str()),
            RollbackKind::DeleteUntracked => delete_untracked.push(t.path.as_str()),
        }
    }

    let mut summary = RollbackSummary::default();

    if !tracked.is_empty() {
        let mut args = vec!["restore", "--source=HEAD", "--staged", "--worktree", "--"];
        args.extend(tracked.iter().copied());
        let out = run_git(repo, &args).await?;
        if !out.success() {
            bail!("git restore tracked failed: {}", out.stderr.trim());
        }
        summary.reverted += tracked.len();
    }

    for (dest, orig) in renames {
        let dest_path = validate_repo_relative_path(repo, dest)?;
        let out_unstage = run_git(repo, &["restore", "--staged", "--", dest]).await?;
        if !out_unstage.success() {
            let rm_out = run_git(repo, &["rm", "--cached", "-f", "--", dest]).await?;
            if !rm_out.success() {
                bail!(
                    "unstage renamed destination failed: {}",
                    rm_out.stderr.trim()
                );
            }
        }
        let _ = remove_untracked_safely(&dest_path)?;
        let out_restore = run_git(
            repo,
            &[
                "restore",
                "--source=HEAD",
                "--staged",
                "--worktree",
                "--",
                orig,
            ],
        )
        .await?;
        if !out_restore.success() {
            bail!(
                "restore original renamed path failed: {}",
                out_restore.stderr.trim()
            );
        }
        summary.reverted += 1;
    }

    if !unstage_added.is_empty() {
        // Use `git rm --cached -r --` fallback if `git restore --staged` fails on unborn HEAD.
        let mut args = vec!["restore", "--staged", "--"];
        args.extend(unstage_added.iter().copied());
        let out = run_git(repo, &args).await?;
        if !out.success() {
            let mut rm_args = vec!["rm", "--cached", "-r", "--quiet", "--"];
            rm_args.extend(unstage_added.iter().copied());
            let rm_out = run_git(repo, &rm_args).await?;
            if !rm_out.success() {
                bail!("unstage added files failed: {}", rm_out.stderr.trim());
            }
        }
        summary.unstaged += unstage_added.len();
    }

    for rel in delete_untracked {
        let target = validate_repo_relative_path(repo, rel)?;
        if remove_untracked_safely(&target)? {
            summary.deleted += 1;
        }
    }

    Ok(summary)
}

/// Create or amend a commit with optional `--signoff` (`-s`), `--no-verify`, and `-S`.
pub async fn commit_with_options(
    repo: &Path,
    message: Option<&str>,
    opts: CommitOptions,
) -> Result<String> {
    let res = commit_with_options_detailed(repo, message, opts).await?;
    if !res.success {
        let detail = if !res.stderr.trim().is_empty() {
            res.stderr.trim()
        } else {
            res.stdout.trim()
        };
        bail!("git commit failed: {detail}");
    }
    Ok(res.stdout)
}

pub async fn commit(repo: &Path, message: &str) -> Result<String> {
    commit_with_options(repo, Some(message), CommitOptions::default()).await
}

pub async fn commit_amend(repo: &Path, message: Option<&str>) -> Result<String> {
    commit_with_options(
        repo,
        message,
        CommitOptions {
            amend: true,
            ..CommitOptions::default()
        },
    )
    .await
}

pub async fn fetch(repo: &Path, remote: &str) -> Result<()> {
    fetch_remote(repo, remote, true).await
}

/// Fetch updates from a specific remote (including remote tags), optionally pruning stale remote-tracking refs.
pub async fn fetch_remote(repo: &Path, remote: &str, prune: bool) -> Result<()> {
    let remote = validate_git_ref_arg("remote name", remote)?;
    let args: Vec<&str> = if prune {
        vec!["fetch", remote, "--prune", "--tags"]
    } else {
        vec!["fetch", remote, "--tags"]
    };
    let mut out = run_git(repo, &args).await?;
    // If a local tag diverges from a remote tag, `--tags` rejects clobbering it;
    // fall back to standard fetch so branch tracking refs still update safely.
    if !out.success() && out.stderr.contains("would clobber existing tag") {
        let fallback: Vec<&str> = if prune {
            vec!["fetch", remote, "--prune"]
        } else {
            vec!["fetch", remote]
        };
        out = run_git(repo, &fallback).await?;
    }
    if !out.success() {
        bail!("git fetch failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Resolve `(remote, remote_branch)` for a local branch by checking:
/// 1. `git config branch.<branch>.remote` and `branch.<branch>.merge`
/// 2. Optional `upstream_hint` (e.g. `"origin/main"`)
/// 3. Optional `fallback_remote` when `refs/remotes/<fallback_remote>/<branch>` exists
pub async fn resolve_branch_upstream(
    repo: &Path,
    branch: &str,
    upstream_hint: Option<&str>,
    fallback_remote: Option<&str>,
) -> Result<Option<(String, String)>> {
    let branch = validate_git_ref_arg("branch name", branch)?;
    let remote_key = format!("branch.{branch}.remote");
    let merge_key = format!("branch.{branch}.merge");
    let cfg_remote = run_git(repo, &["config", "--get", &remote_key])
        .await
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty() && s != ".");
    let cfg_merge = run_git(repo, &["config", "--get", &merge_key])
        .await
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty());

    if let (Some(remote), Some(merge_ref)) = (cfg_remote, cfg_merge) {
        let remote_branch = merge_ref
            .strip_prefix("refs/heads/")
            .unwrap_or(&merge_ref)
            .to_string();
        if !remote_branch.is_empty() {
            return Ok(Some((remote, remote_branch)));
        }
    }

    if let Some(hint) = upstream_hint.map(str::trim).filter(|s| !s.is_empty()) {
        let clean = hint
            .strip_prefix("refs/remotes/")
            .or_else(|| hint.strip_prefix("refs/heads/"))
            .unwrap_or(hint);
        if let Some((remote, remote_branch)) = clean.split_once('/')
            && !remote.is_empty()
            && !remote_branch.is_empty()
        {
            return Ok(Some((remote.to_string(), remote_branch.to_string())));
        }
    }

    if let Some(remote) = fallback_remote.map(str::trim).filter(|s| !s.is_empty()) {
        let tracking_ref = format!("refs/remotes/{remote}/{branch}");
        let exists = run_git(repo, &["show-ref", "--verify", "--quiet", &tracking_ref])
            .await
            .is_ok_and(|o| o.success());
        if exists {
            return Ok(Some((remote.to_string(), branch.to_string())));
        }
    }

    Ok(None)
}

/// Fast-forward update a non-current local branch from its upstream remote without checking it out.
///
/// 1. Fetches the remote branch into `refs/remotes/<remote>/<remote_branch>`.
/// 2. If the remote tip is already an ancestor of `refs/heads/<branch>` (equal or local is ahead),
///    reports already up to date without error.
/// 3. If `refs/heads/<branch>` is an ancestor of the remote tip, fast-forwards `refs/heads/<branch>`
///    via local refspec fetch (`git fetch . refs/remotes/...:refs/heads/...`), preserving Git's
///    worktree-checked-out safety guard.
/// 4. If the branches have diverged, returns an actionable error without losing local commits.
pub async fn update_local_branch(
    repo: &Path,
    branch: &str,
    upstream_hint: Option<&str>,
    fallback_remote: Option<&str>,
) -> Result<String> {
    let branch = validate_git_ref_arg("branch name", branch)?;
    let Some((remote, remote_branch)) =
        resolve_branch_upstream(repo, branch, upstream_hint, fallback_remote).await?
    else {
        bail!(
            "Branch '{branch}' has no upstream tracking branch. Push it with upstream tracking or checkout to pull."
        );
    };
    let remote = validate_git_ref_arg("remote name", &remote)?;
    let remote_branch = validate_git_ref_arg("remote branch", &remote_branch)?;

    let tracking_ref = format!("refs/remotes/{remote}/{remote_branch}");
    let local_ref = format!("refs/heads/{branch}");
    let local_exists = run_git(repo, &["show-ref", "--verify", "--quiet", &local_ref])
        .await
        .is_ok_and(|o| o.success());
    if !local_exists {
        bail!("Local branch '{branch}' does not exist");
    }
    let fetch_refspec = format!("+refs/heads/{remote_branch}:{tracking_ref}");
    let fetch_out = run_git(repo, &["fetch", remote, &fetch_refspec]).await?;
    if !fetch_out.success() {
        bail!(
            "git fetch {remote} {remote_branch} failed: {}",
            fetch_out.stderr.trim()
        );
    }

    // Already up to date (or local has unpushed commits ahead of remote).
    let remote_in_local = run_git(
        repo,
        &["merge-base", "--is-ancestor", &tracking_ref, &local_ref],
    )
    .await
    .is_ok_and(|o| o.success());
    if remote_in_local {
        return Ok(format!(
            "Branch '{branch}' is already up to date with {remote}/{remote_branch}"
        ));
    }

    // Fast-forward possible only when local tip is an ancestor of remote tip.
    let local_in_remote = run_git(
        repo,
        &["merge-base", "--is-ancestor", &local_ref, &tracking_ref],
    )
    .await
    .is_ok_and(|o| o.success());
    if !local_in_remote {
        bail!(
            "Cannot fast-forward '{branch}' from '{remote}/{remote_branch}' because the branches have diverged. Switch to '{branch}' and pull/rebase to reconcile."
        );
    }

    let ff_refspec = format!("{tracking_ref}:{local_ref}");
    let ff_out = run_git(repo, &["fetch", ".", &ff_refspec]).await?;
    if !ff_out.success() {
        bail!(
            "Failed to fast-forward '{branch}' to '{remote}/{remote_branch}': {}",
            ff_out.stderr.trim()
        );
    }

    Ok(format!("Updated '{branch}' from {remote}/{remote_branch}"))
}

pub async fn pull(repo: &Path, remote: &str, branch: &str) -> Result<()> {
    pull_smart(repo, remote, branch).await.map(|_| ())
}

/// Pull from `remote`/`branch` like IntelliJ IDEA:
/// - Fast-forwards cleanly when possible.
/// - Reconciles diverged branches (local unpushed commits + incoming remote commits)
///   using `--rebase --autostash` when `pull.rebase` is configured, or
///   `--no-rebase --no-edit --autostash` (merge) by default.
pub async fn pull_smart(repo: &Path, remote: &str, branch: &str) -> Result<String> {
    let rebase_cfg = run_git(repo, &["config", "--get", "pull.rebase"])
        .await
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let use_rebase = matches!(rebase_cfg.as_str(), "true" | "merges" | "interactive");

    let args: Vec<&str> = if use_rebase {
        vec!["pull", "--rebase", "--autostash", remote, branch]
    } else {
        vec![
            "pull",
            "--no-rebase",
            "--no-edit",
            "--autostash",
            remote,
            branch,
        ]
    };

    let mut out = run_git(repo, &args).await?;
    if !out.success() && out.stderr.contains("unknown option") {
        let fallback_args: Vec<&str> = if use_rebase {
            vec!["pull", "--rebase", remote, branch]
        } else {
            vec!["pull", "--no-rebase", "--no-edit", remote, branch]
        };
        out = run_git(repo, &fallback_args).await?;
    }

    if !out.success() {
        let stderr = out.stderr.trim();
        let stdout = out.stdout.trim();
        let detail = match (stderr.is_empty(), stdout.is_empty()) {
            (false, false) => format!("{stderr}\n{stdout}"),
            (false, true) => stderr.to_string(),
            (true, false) => stdout.to_string(),
            (true, true) => "unknown error".to_string(),
        };
        bail!("git pull failed: {detail}");
    }

    let stdout_lower = out.stdout.to_ascii_lowercase();
    if stdout_lower.contains("already up to date") || stdout_lower.contains("already up-to-date") {
        Ok(format!("{remote}/{branch} is already up to date"))
    } else if use_rebase {
        Ok(format!("Pulled {remote}/{branch} (rebased)"))
    } else {
        Ok(format!("Pulled {remote}/{branch}"))
    }
}

/// Push using `--force-with-lease` when forcing (never raw `--force`).
pub async fn push(repo: &Path, remote: &str, branch: &str, force_with_lease: bool) -> Result<()> {
    push_with_options(repo, remote, branch, force_with_lease, false).await
}

/// Push with optional `--force-with-lease` and `--tags` flags.
pub async fn push_with_options(
    repo: &Path,
    remote: &str,
    branch: &str,
    force_with_lease: bool,
    push_tags: bool,
) -> Result<()> {
    push_with_tag_mode(repo, remote, branch, force_with_lease, push_tags, true).await
}

/// Push with optional `--force-with-lease` and tag mode (`--tags` for all, `--follow-tags` for current branch).
pub async fn push_with_tag_mode(
    repo: &Path,
    remote: &str,
    branch: &str,
    force_with_lease: bool,
    push_tags: bool,
    all_tags: bool,
) -> Result<()> {
    push_refspec_with_tag_mode(
        repo,
        remote,
        branch,
        branch,
        force_with_lease,
        push_tags,
        all_tags,
    )
    .await
}

pub async fn push_refspec_with_tag_mode(
    repo: &Path,
    remote: &str,
    local_branch: &str,
    target_branch: &str,
    force_with_lease: bool,
    push_tags: bool,
    all_tags: bool,
) -> Result<()> {
    let remote = validate_git_ref_arg("remote", remote)?;
    let local_branch = validate_git_ref_arg("branch", local_branch)?;
    let target_branch = validate_git_ref_arg("target_branch", target_branch)?;
    let refspec = if local_branch == target_branch {
        local_branch.to_string()
    } else {
        format!("{local_branch}:{target_branch}")
    };
    let mut args = vec!["push"];
    if force_with_lease {
        args.push("--force-with-lease");
    }
    if push_tags {
        if all_tags {
            args.push("--tags");
        } else {
            args.push("--follow-tags");
        }
    }
    args.push(remote);
    args.push(&refspec);
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git push failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// A single outgoing commit shown in the IntelliJ-style Push Commits preview modal.
#[derive(Debug, Clone)]
pub struct OutgoingCommit {
    pub oid: String,
    pub short_oid: String,
    pub summary: String,
    pub author: String,
    pub timestamp: i64,
    pub files: Vec<crate::pool::CommitFileChange>,
}

/// Preview payload for the Push Commits modal: whether the remote branch is new plus outgoing commits.
#[derive(Debug, Clone)]
pub struct PushPreviewData {
    pub is_new_branch: bool,
    pub commits: Vec<OutgoingCommit>,
}

/// Inspect outgoing commits and their changed files for `branch` against `remote`.
pub async fn preview_push_commits(
    repo: &Path,
    remote: &str,
    branch: &str,
) -> Result<PushPreviewData> {
    preview_push_commits_to_target(repo, remote, branch, branch).await
}

/// Inspect outgoing commits and their changed files for `local_branch` pushed to `remote/target_branch`.
pub async fn preview_push_commits_to_target(
    repo: &Path,
    remote: &str,
    local_branch: &str,
    target_branch: &str,
) -> Result<PushPreviewData> {
    let remote = validate_git_ref_arg("remote", remote)?;
    let local_branch = validate_git_ref_arg("branch", local_branch)?;
    let target_branch = validate_git_ref_arg("target_branch", target_branch)?;
    let remote_ref = format!("refs/remotes/{remote}/{target_branch}");
    let verify = run_git(repo, &["rev-parse", "--verify", "--quiet", &remote_ref]).await?;
    let is_new_branch = !verify.success();

    let range_arg = format!("{remote_ref}..{local_branch}");
    let not_remotes_arg = format!("--remotes={remote}");
    let mut args: Vec<&str> = vec![
        "log",
        "-n",
        "100",
        "--name-status",
        "--format=%x1e%H%x1f%h%x1f%s%x1f%an%x1f%ct",
    ];
    if is_new_branch {
        args.push(local_branch);
        args.push("--not");
        args.push(&not_remotes_arg);
    } else {
        args.push(&range_arg);
    }
    let out = run_git(repo, &args).await?;
    if !out.success() {
        return Ok(PushPreviewData {
            is_new_branch,
            commits: Vec::new(),
        });
    }

    let mut commits = Vec::new();
    for block in out.stdout.split('\x1e') {
        let block = block.trim_start_matches(['\r', '\n']);
        if block.is_empty() {
            continue;
        }
        let mut lines = block.lines();
        let Some(header) = lines.next() else {
            continue;
        };
        let fields: Vec<&str> = header.split('\x1f').collect();
        if fields.len() < 5 {
            continue;
        }
        let mut files = Vec::new();
        for line in lines {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split('\t');
            let Some(status) = parts.next() else {
                continue;
            };
            let first_char = status.chars().next().unwrap_or('M');
            let status = match first_char {
                'A' => crate::pool::ChangeKind::Added,
                'D' => crate::pool::ChangeKind::Deleted,
                'R' => crate::pool::ChangeKind::Renamed,
                'C' => crate::pool::ChangeKind::Copied,
                _ => crate::pool::ChangeKind::Modified,
            };
            let (original_path, path) = match first_char {
                'R' | 'C' => {
                    let old = parts.next().unwrap_or("");
                    let new = parts.next().unwrap_or(old);
                    ((!old.is_empty()).then(|| old.to_string()), new)
                }
                _ => (None, parts.next().unwrap_or("")),
            };
            if !path.is_empty() {
                files.push(crate::pool::CommitFileChange {
                    status,
                    path: path.to_string(),
                    original_path,
                });
            }
        }
        commits.push(OutgoingCommit {
            oid: fields[0].to_string(),
            short_oid: fields[1].to_string(),
            summary: fields[2].to_string(),
            author: fields[3].to_string(),
            timestamp: fields[4].trim().parse::<i64>().unwrap_or(0),
            files,
        });
    }

    Ok(PushPreviewData {
        is_new_branch,
        commits,
    })
}

/// List configured Git remotes as `(name, url)` pairs (deduplicated by name).
pub async fn list_remotes(repo: &Path) -> Result<Vec<(String, String)>> {
    let out = run_git(repo, &["remote", "-v"]).await?;
    if !out.success() {
        bail!("git remote -v failed: {}", out.stderr.trim());
    }
    let mut seen = std::collections::HashSet::new();
    let mut remotes = Vec::new();
    for line in out.stdout.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        let url = parts.next().unwrap_or("").to_string();
        if seen.insert(name.to_string()) {
            remotes.push((name.to_string(), url));
        }
    }
    Ok(remotes)
}

fn validate_remote_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Remote URL cannot be empty");
    }
    if trimmed.starts_with('-') {
        bail!("Remote URL cannot start with '-'");
    }
    Ok(trimmed.to_string())
}

/// Add a new Git remote (`git remote add <name> <url>`).
pub async fn add_remote(repo: &Path, name: &str, url: &str) -> Result<()> {
    let name = validate_git_ref_arg("remote name", name)?;
    let url = validate_remote_url(url)?;
    let out = run_git(repo, &["remote", "add", name, &url]).await?;
    if !out.success() {
        bail!("git remote add failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Update the URL of an existing Git remote (`git remote set-url <name> <url>`).
pub async fn set_remote_url(repo: &Path, name: &str, url: &str) -> Result<()> {
    let name = validate_git_ref_arg("remote name", name)?;
    let url = validate_remote_url(url)?;
    let out = run_git(repo, &["remote", "set-url", name, &url]).await?;
    if !out.success() {
        bail!("git remote set-url failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Rename an existing Git remote (`git remote rename <old> <new>`).
pub async fn rename_remote(repo: &Path, old_name: &str, new_name: &str) -> Result<()> {
    let old_name = validate_git_ref_arg("remote name", old_name)?;
    let new_name = validate_git_ref_arg("new remote name", new_name)?;
    let out = run_git(repo, &["remote", "rename", old_name, new_name]).await?;
    if !out.success() {
        bail!("git remote rename failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Remove a configured Git remote (`git remote remove <name>`).
pub async fn remove_remote(repo: &Path, name: &str) -> Result<()> {
    let name = validate_git_ref_arg("remote name", name)?;
    let out = run_git(repo, &["remote", "remove", name]).await?;
    if !out.success() {
        bail!("git remote remove failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Sync state of a Git submodule reported by `git submodule status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmoduleState {
    Clean,
    Uninitialized,
    Modified,
    Conflict,
}

/// Metadata for a single Git submodule entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleInfo {
    pub path: String,
    pub oid: String,
    pub short_oid: String,
    pub describe: Option<String>,
    pub state: SubmoduleState,
}

/// Parse `git submodule status` output lines into structured `SubmoduleInfo` entries.
pub fn parse_submodule_status(stdout: &str) -> Vec<SubmoduleInfo> {
    let mut items = Vec::new();
    for line in stdout.lines() {
        if line.len() < 2 {
            continue;
        }
        let mut chars = line.chars();
        let Some(prefix) = chars.next() else {
            continue;
        };
        let state = match prefix {
            '-' => SubmoduleState::Uninitialized,
            '+' => SubmoduleState::Modified,
            'U' => SubmoduleState::Conflict,
            ' ' => SubmoduleState::Clean,
            _ => continue,
        };
        let rest = chars.as_str().trim();
        let mut parts = rest.splitn(2, ' ');
        let Some(oid) = parts.next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(path_and_desc) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let (path, describe) = if let Some(idx) = path_and_desc.rfind(" (")
            && path_and_desc.ends_with(')')
        {
            let p = path_and_desc[..idx].trim();
            let d = &path_and_desc[idx + 2..path_and_desc.len() - 1];
            (p.to_string(), Some(d.to_string()))
        } else {
            (path_and_desc.to_string(), None)
        };
        if path.is_empty() {
            continue;
        }
        let short_oid: String = oid.chars().take(7).collect();
        items.push(SubmoduleInfo {
            path,
            oid: oid.to_string(),
            short_oid,
            describe,
            state,
        });
    }
    items
}

/// List Git submodules and their status (fast-paths to empty when `.gitmodules` is absent).
pub async fn list_submodules(repo: &Path) -> Result<Vec<SubmoduleInfo>> {
    if !repo.join(".gitmodules").exists() {
        return Ok(Vec::new());
    }
    let out = run_git(repo, &["submodule", "status"]).await?;
    if !out.success() {
        bail!("git submodule status failed: {}", out.stderr.trim());
    }
    Ok(parse_submodule_status(&out.stdout))
}

fn validate_relative_path(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Path cannot be empty");
    }
    if trimmed.starts_with('-') {
        bail!("Path cannot start with '-'");
    }
    if Path::new(trimmed).is_absolute()
        || Path::new(trimmed)
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("Unsafe relative path: {trimmed}");
    }
    Ok(trimmed)
}

/// Initialize submodules (`git submodule init [-- <path>]`).
pub async fn submodule_init(repo: &Path, path: Option<&str>) -> Result<()> {
    let args: Vec<&str> = match path {
        Some(p) => {
            let clean = validate_relative_path(p)?;
            vec!["submodule", "init", "--", clean]
        }
        None => vec!["submodule", "init"],
    };
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git submodule init failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Update submodules recursively (`git submodule update --init --recursive [-- <path>]`).
pub async fn submodule_update_recursive(repo: &Path, path: Option<&str>) -> Result<()> {
    let args: Vec<&str> = match path {
        Some(p) => {
            let clean = validate_relative_path(p)?;
            vec!["submodule", "update", "--init", "--recursive", "--", clean]
        }
        None => vec!["submodule", "update", "--init", "--recursive"],
    };
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git submodule update failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Pull a single Git LFS object into the working tree (`git lfs pull --include=<path>`).
pub async fn lfs_pull_file(repo: &Path, rel_path: &str) -> Result<()> {
    let clean = validate_relative_path(rel_path)?;
    let include_arg = format!("--include={clean}");
    let out = run_git(repo, &["lfs", "pull", &include_arg]).await?;
    if !out.success() {
        bail!("git lfs pull failed: {}", out.stderr.trim());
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

/// Checkout a remote tracking branch (e.g. `origin/feat`) as a local tracking branch (`feat`),
/// falling back to switching to the existing local branch if it already exists.
pub async fn checkout_remote_branch(repo: &Path, remote_branch: &str) -> Result<String> {
    let remote_branch = validate_git_ref_arg("remote branch", remote_branch)?;
    let local_name = remote_branch
        .split_once('/')
        .map(|(_, rest)| rest)
        .unwrap_or(remote_branch);
    let track = run_git(repo, &["checkout", "--track", remote_branch]).await?;
    if track.success() {
        return Ok(local_name.to_string());
    }
    let existing = run_git(repo, &["checkout", local_name]).await?;
    if existing.success() {
        return Ok(local_name.to_string());
    }
    bail!(
        "git checkout --track {remote_branch} failed: {}",
        track.stderr.trim()
    );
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

pub async fn list_stashes(repo: &Path) -> Result<Vec<StashEntry>> {
    let out = run_git(repo, &["stash", "list", "--format=%gd%x1f%gs%x1f%ct"]).await?;
    if !out.success() {
        bail!("git stash list failed: {}", out.stderr.trim());
    }
    Ok(parse_stash_list(&out.stdout))
}

pub fn parse_stash_list(raw: &str) -> Vec<StashEntry> {
    raw.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            if line.trim().is_empty() {
                return None;
            }
            let mut fields = line.split('\x1f');
            let selector = fields.next()?.trim().to_string();
            let message = fields.next().unwrap_or("").trim().to_string();
            let timestamp = fields
                .next()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(0);
            Some(StashEntry {
                index,
                selector,
                message,
                timestamp,
            })
        })
        .collect()
}

/// Reject empty or leading-dash Git ref/revision arguments to prevent CLI flag injection.
fn validate_git_ref_arg<'a>(label: &str, value: &'a str) -> Result<&'a str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        bail!("{label} cannot be empty");
    }
    if trimmed.starts_with('-') {
        bail!("Invalid {label} '{trimmed}': must not start with '-'");
    }
    Ok(trimmed)
}

pub async fn stash_apply(repo: &Path, selector: &str) -> Result<()> {
    let selector = validate_git_ref_arg("stash selector", selector)?;
    let out = run_git(repo, &["stash", "apply", selector]).await?;
    if !out.success() {
        bail!("git stash apply {selector} failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn stash_pop_ref(repo: &Path, selector: &str) -> Result<()> {
    let selector = validate_git_ref_arg("stash selector", selector)?;
    let out = run_git(repo, &["stash", "pop", selector]).await?;
    if !out.success() {
        bail!("git stash pop {selector} failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn stash_drop(repo: &Path, selector: &str) -> Result<()> {
    let selector = validate_git_ref_arg("stash selector", selector)?;
    let out = run_git(repo, &["stash", "drop", selector]).await?;
    if !out.success() {
        bail!("git stash drop {selector} failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Inspect the unified patch of a stash entry without applying it.
pub async fn stash_show_patch(repo: &Path, selector: &str) -> Result<String> {
    let selector = validate_git_ref_arg("stash selector", selector)?;
    let out = run_git(
        repo,
        &["stash", "show", "-p", "--include-untracked", selector],
    )
    .await?;
    if out.success() {
        return Ok(out.stdout);
    }
    let fallback = run_git(repo, &["stash", "show", "-p", selector]).await?;
    if !fallback.success() {
        bail!("git stash show failed: {}", fallback.stderr.trim());
    }
    Ok(fallback.stdout)
}

/// Extract unique modified file paths from a unified `git diff` / patch string.
pub fn parse_patch_file_paths(patch: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ")
            && let Some((_, b_part)) = rest.split_once(" b/")
        {
            let p = b_part.trim().trim_matches('"').to_string();
            if !p.is_empty() && seen.insert(p.clone()) {
                paths.push(p);
            }
        }
    }
    paths
}

/// Resolve the local IntelliJ-style Shelf directory inside the repository's Git common dir.
async fn shelf_dir(repo: &Path) -> Result<PathBuf> {
    let out = run_git(repo, &["rev-parse", "--git-common-dir"]).await?;
    if !out.success() {
        bail!(
            "git rev-parse --git-common-dir failed: {}",
            out.stderr.trim()
        );
    }
    let raw = out.stdout.trim();
    let p = PathBuf::from(raw);
    let abs = if p.is_absolute() { p } else { repo.join(p) };
    Ok(abs.join("graft-shelf"))
}

fn sanitize_shelf_slug(name: &str) -> String {
    let slug: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if slug.is_empty() {
        "shelved_changes".to_string()
    } else {
        slug
    }
}

/// List local shelved patch entries stored under `<git-common-dir>/graft-shelf/`.
pub async fn list_shelves(repo: &Path) -> Result<Vec<ShelfEntry>> {
    let dir = shelf_dir(repo).await?;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for item in std::fs::read_dir(&dir)? {
        let item = item?;
        let path = item.path();
        if path.extension().and_then(|e| e.to_str()) != Some("patch") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let meta = item.metadata()?;
        let (created_at, name) = match stem.split_once('-') {
            Some((ts_str, rest)) => (ts_str.parse::<i64>().unwrap_or(0), rest.replace('_', " ")),
            None => (0, stem.replace('_', " ")),
        };
        entries.push(ShelfEntry {
            id: stem.to_string(),
            name,
            created_at,
            size_bytes: meta.len(),
        });
    }
    entries.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(entries)
}

/// Shelve current tracked working-tree & staged changes into `<git-common-dir>/graft-shelf/`
/// and restore tracked files to HEAD.
pub async fn shelve_changes(repo: &Path, name: &str) -> Result<ShelfEntry> {
    let diff_out = run_git(repo, &["diff", "HEAD"]).await?;
    let patch = if diff_out.success() {
        diff_out.stdout
    } else {
        let fallback = run_git(repo, &["diff"]).await?;
        if !fallback.success() {
            bail!("git diff failed: {}", fallback.stderr.trim());
        }
        fallback.stdout
    };
    if patch.trim().is_empty() {
        bail!("No tracked changes to shelve");
    }
    let dir = shelf_dir(repo).await?;
    std::fs::create_dir_all(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let slug = sanitize_shelf_slug(name);
    let mut id = format!("{ts}-{slug}");
    let mut patch_path = dir.join(format!("{id}.patch"));
    let mut suffix = 1u32;
    while patch_path.exists() {
        id = format!("{ts}-{slug}-{suffix}");
        patch_path = dir.join(format!("{id}.patch"));
        suffix += 1;
    }
    std::fs::write(&patch_path, patch.as_bytes())?;

    // Reset staged & unstaged tracked changes to HEAD so the working tree is clean.
    let reset = run_git(repo, &["reset", "--hard", "HEAD"]).await?;
    if !reset.success() {
        let _ = std::fs::remove_file(&patch_path);
        bail!(
            "git reset --hard HEAD after shelve failed: {}",
            reset.stderr.trim()
        );
    }
    Ok(ShelfEntry {
        id,
        name: slug.replace('_', " "),
        created_at: ts,
        size_bytes: patch.len() as u64,
    })
}

/// Apply a shelved patch back onto the working tree; removes the shelf entry when `remove_after` is true.
pub async fn unshelve_entry(repo: &Path, id: &str, remove_after: bool) -> Result<()> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") {
        bail!("Invalid shelf entry id");
    }
    let patch_path = shelf_dir(repo).await?.join(format!("{id}.patch"));
    if !patch_path.exists() {
        bail!("Shelf entry '{id}' not found");
    }
    let path_str = patch_path.to_string_lossy().to_string();
    let out = run_git(repo, &["apply", "--3way", &path_str]).await?;
    if !out.success() {
        let fallback = run_git(repo, &["apply", &path_str]).await?;
        if !fallback.success() {
            bail!("git apply shelf failed: {}", fallback.stderr.trim());
        }
    }
    if remove_after {
        let _ = std::fs::remove_file(&patch_path);
    }
    Ok(())
}

/// Apply an external `.patch` / `.diff` file onto the working tree (`git apply --3way` with fallback).
pub async fn apply_patch_file(repo: &Path, patch_path: &Path) -> Result<()> {
    if !patch_path.exists() {
        bail!("Patch file '{}' not found", patch_path.display());
    }
    let path_str = patch_path.to_string_lossy().to_string();
    let out = run_git(repo, &["apply", "--3way", &path_str]).await?;
    if !out.success() {
        let fallback = run_git(repo, &["apply", &path_str]).await?;
        if !fallback.success() {
            bail!("git apply failed: {}", fallback.stderr.trim());
        }
    }
    Ok(())
}

/// Shelve only the specified tracked paths into `<git-common-dir>/graft-shelf/`
/// and restore only those paths to HEAD, leaving other working-tree changes intact.
/// When `paths` is empty, delegates to `shelve_changes` for all tracked changes.
pub async fn shelve_selected_paths(
    repo: &Path,
    name: &str,
    paths: &[String],
) -> Result<ShelfEntry> {
    if paths.is_empty() {
        return shelve_changes(repo, name).await;
    }
    let mut diff_args: Vec<&str> = vec!["diff", "HEAD", "--"];
    for p in paths {
        diff_args.push(p.as_str());
    }
    let diff_out = run_git(repo, &diff_args).await?;
    let patch = if diff_out.success() {
        diff_out.stdout
    } else {
        let mut fallback_args: Vec<&str> = vec!["diff", "--"];
        for p in paths {
            fallback_args.push(p.as_str());
        }
        let fallback = run_git(repo, &fallback_args).await?;
        if !fallback.success() {
            bail!("git diff failed: {}", fallback.stderr.trim());
        }
        fallback.stdout
    };
    if patch.trim().is_empty() {
        bail!("No tracked changes in selected files to shelve");
    }
    let dir = shelf_dir(repo).await?;
    std::fs::create_dir_all(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let slug = sanitize_shelf_slug(name);
    let mut id = format!("{ts}-{slug}");
    let mut patch_path = dir.join(format!("{id}.patch"));
    let mut suffix = 1u32;
    while patch_path.exists() {
        id = format!("{ts}-{slug}-{suffix}");
        patch_path = dir.join(format!("{id}.patch"));
        suffix += 1;
    }
    std::fs::write(&patch_path, patch.as_bytes())?;

    // Unstage and revert only the shelved paths back to HEAD.
    let mut checkout_args: Vec<&str> = vec!["checkout", "HEAD", "--"];
    for p in paths {
        checkout_args.push(p.as_str());
    }
    let checkout = run_git(repo, &checkout_args).await?;
    if !checkout.success() {
        let _ = std::fs::remove_file(&patch_path);
        bail!(
            "git checkout HEAD after partial shelve failed: {}",
            checkout.stderr.trim()
        );
    }
    Ok(ShelfEntry {
        id,
        name: slug.replace('_', " "),
        created_at: ts,
        size_bytes: patch.len() as u64,
    })
}

/// Read the raw unified patch text of a shelved entry for previewing before unshelving.
pub async fn read_shelf_patch(repo: &Path, id: &str) -> Result<String> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") {
        bail!("Invalid shelf entry id");
    }
    let patch_path = shelf_dir(repo).await?.join(format!("{id}.patch"));
    if !patch_path.exists() {
        bail!("Shelf entry '{id}' not found");
    }
    Ok(std::fs::read_to_string(&patch_path)?)
}

/// Delete a shelved patch entry permanently.
pub async fn delete_shelf_entry(repo: &Path, id: &str) -> Result<()> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") {
        bail!("Invalid shelf entry id");
    }
    let patch_path = shelf_dir(repo).await?.join(format!("{id}.patch"));
    if patch_path.exists() {
        std::fs::remove_file(&patch_path)?;
    }
    Ok(())
}

/// Run `git blame --porcelain` for `path` at `rev` (or working tree when `rev` is `None`),
/// returning a 1-indexed line-number map of commit author and timestamp metadata.
pub async fn blame_file(
    repo: &Path,
    rev: Option<&str>,
    path: &str,
) -> Result<HashMap<usize, BlameLine>> {
    let mut args = vec!["blame", "--porcelain"];
    if let Some(r) = rev {
        args.push(r);
    }
    args.push("--");
    args.push(path);
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git blame failed: {}", out.stderr.trim());
    }
    Ok(parse_blame_porcelain(&out.stdout))
}

/// Run `git blame --porcelain --contents - -- <path>` against exact in-memory buffer `contents`
/// (matching either the staged Index or working-tree right side of a diff 1:1, including shifted
/// lines beyond `HEAD`'s line count and staged renames). Falls back to working-tree `blame_file`
/// if `--contents -` is unsupported or fails.
pub async fn blame_file_with_contents(
    repo: &Path,
    path: &str,
    contents: &[u8],
) -> Result<HashMap<usize, BlameLine>> {
    if contents.is_empty() {
        return Ok(HashMap::new());
    }
    let args = ["blame", "--porcelain", "--contents", "-", "--", path];
    if let Ok(out) = run_git_with_stdin_bytes(repo, &args, contents).await
        && out.success()
    {
        return Ok(parse_blame_porcelain(&out.stdout));
    }
    blame_file(repo, None, path).await
}

/// Parse `git blame --porcelain` output into 1-based line metadata, sharing `Arc<str>`
/// buffers across all lines originating from the same commit.
pub fn parse_blame_porcelain(raw: &str) -> HashMap<usize, BlameLine> {
    use std::sync::Arc;

    type BlameCommitMeta = (Arc<str>, Arc<str>, i64, Arc<str>);

    let mut result = HashMap::new();
    let mut commit_meta: HashMap<Arc<str>, BlameCommitMeta> = HashMap::new();
    let unknown_author: Arc<str> = Arc::from("Unknown");
    let empty_str: Arc<str> = Arc::from("");
    let mut cur_oid: Option<String> = None;
    let mut cur_line: usize = 0;
    let mut cur_author: Option<String> = None;
    let mut cur_email: Option<String> = None;
    let mut cur_ts: Option<i64> = None;
    let mut cur_summary: Option<String> = None;

    for line in raw.lines() {
        if line.starts_with('\t') {
            if let Some(oid_str) = cur_oid.take() {
                let is_uncommitted_oid = !oid_str.is_empty() && oid_str.bytes().all(|b| b == b'0');
                let (oid, author, author_email, ts, summary) = if let Some(a) = cur_author.take() {
                    let oid_arc: Arc<str> = Arc::from(oid_str);
                    let normalized_author =
                        if is_uncommitted_oid && a == "External file (--contents)" {
                            "Not Committed Yet".to_string()
                        } else {
                            a
                        };
                    let a_arc: Arc<str> = Arc::from(normalized_author);
                    let email_arc: Arc<str> = match cur_email.take() {
                        Some(e) if is_uncommitted_oid && e == "<external.file>" => {
                            Arc::clone(&empty_str)
                        }
                        Some(e) => Arc::from(e),
                        None => Arc::clone(&empty_str),
                    };
                    let t = cur_ts.take().unwrap_or(0);
                    let sum_arc: Arc<str> = match cur_summary.take() {
                        Some(s) if is_uncommitted_oid && s.starts_with("Version of ") => {
                            Arc::from("Not Committed Yet")
                        }
                        Some(s) => Arc::from(s),
                        None => Arc::clone(&empty_str),
                    };
                    commit_meta.insert(
                        Arc::clone(&oid_arc),
                        (
                            Arc::clone(&a_arc),
                            Arc::clone(&email_arc),
                            t,
                            Arc::clone(&sum_arc),
                        ),
                    );
                    (oid_arc, a_arc, email_arc, t, sum_arc)
                } else {
                    cur_email = None;
                    cur_ts = None;
                    cur_summary = None;
                    if let Some((k, (a, e, t, s))) = commit_meta.get_key_value(oid_str.as_str()) {
                        (
                            Arc::clone(k),
                            Arc::clone(a),
                            Arc::clone(e),
                            *t,
                            Arc::clone(s),
                        )
                    } else {
                        (
                            Arc::from(oid_str),
                            Arc::clone(&unknown_author),
                            Arc::clone(&empty_str),
                            0,
                            Arc::clone(&empty_str),
                        )
                    }
                };
                if cur_line > 0 {
                    result.insert(
                        cur_line,
                        BlameLine {
                            oid,
                            author,
                            author_email,
                            timestamp: ts,
                            summary,
                        },
                    );
                }
            }
            cur_line = 0;
            continue;
        }
        if cur_oid.is_none() {
            let mut parts = line.split_whitespace();
            if let (Some(oid), Some(_orig), Some(final_no)) =
                (parts.next(), parts.next(), parts.next())
                && oid.len() >= 7
                && oid.bytes().all(|b| b.is_ascii_hexdigit())
                && let Ok(ln) = final_no.parse::<usize>()
            {
                cur_oid = Some(oid.to_string());
                cur_line = ln;
            }
        } else if let Some(a) = line.strip_prefix("author ") {
            cur_author = Some(a.trim().to_string());
        } else if let Some(e) = line.strip_prefix("author-mail ") {
            cur_email = Some(e.trim().to_string());
        } else if let Some(t) = line.strip_prefix("author-time ") {
            cur_ts = t.trim().parse::<i64>().ok();
        } else if let Some(s) = line.strip_prefix("summary ") {
            cur_summary = Some(s.trim().to_string());
        }
    }
    result
}

/// Reset mode for `git reset --<mode> <target>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
    Keep,
}

impl ResetMode {
    pub fn as_flag(self) -> &'static str {
        match self {
            Self::Soft => "--soft",
            Self::Mixed => "--mixed",
            Self::Hard => "--hard",
            Self::Keep => "--keep",
        }
    }
}

/// In-progress multi-step Git operation state detected in the worktree's git-dir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoOperationState {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

/// Detect whether the active worktree has an in-progress merge, rebase, cherry-pick, or revert.
pub async fn detect_repo_operation_state(repo: &Path) -> Option<RepoOperationState> {
    let out = run_git(repo, &["rev-parse", "--git-dir"]).await.ok()?;
    if !out.success() {
        return None;
    }
    let raw = out.stdout.trim();
    if raw.is_empty() {
        return None;
    }
    let git_dir = {
        let p = Path::new(raw);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            repo.join(p)
        }
    };
    if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        Some(RepoOperationState::Rebase)
    } else if git_dir.join("MERGE_HEAD").exists() {
        Some(RepoOperationState::Merge)
    } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
        Some(RepoOperationState::CherryPick)
    } else if git_dir.join("REVERT_HEAD").exists() {
        Some(RepoOperationState::Revert)
    } else {
        None
    }
}

/// Continue an in-progress merge, rebase, cherry-pick, or revert non-interactively.
pub async fn continue_repo_operation(repo: &Path, op: RepoOperationState) -> Result<()> {
    let args: &[&str] = match op {
        RepoOperationState::Merge => &["-c", "core.editor=true", "merge", "--continue"],
        RepoOperationState::Rebase => &["-c", "core.editor=true", "rebase", "--continue"],
        RepoOperationState::CherryPick => &["-c", "core.editor=true", "cherry-pick", "--continue"],
        RepoOperationState::Revert => &["-c", "core.editor=true", "revert", "--continue"],
    };
    let out = run_git(repo, args).await?;
    if !out.success() {
        bail!("git continue failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Abort an in-progress merge, rebase, cherry-pick, or revert.
pub async fn abort_repo_operation(repo: &Path, op: RepoOperationState) -> Result<()> {
    let args: &[&str] = match op {
        RepoOperationState::Merge => &["merge", "--abort"],
        RepoOperationState::Rebase => &["rebase", "--abort"],
        RepoOperationState::CherryPick => &["cherry-pick", "--abort"],
        RepoOperationState::Revert => &["revert", "--abort"],
    };
    let out = run_git(repo, args).await?;
    if !out.success() {
        bail!("git abort failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Skip the current conflicting commit during an in-progress rebase, cherry-pick, or revert.
pub async fn skip_repo_operation(repo: &Path, op: RepoOperationState) -> Result<()> {
    let args: &[&str] = match op {
        RepoOperationState::Rebase => &["rebase", "--skip"],
        RepoOperationState::CherryPick => &["cherry-pick", "--skip"],
        RepoOperationState::Revert => &["revert", "--skip"],
        RepoOperationState::Merge => bail!("git merge does not support --skip"),
    };
    let out = run_git(repo, args).await?;
    if !out.success() {
        bail!("git skip failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Reset current branch to `target_ref` using the chosen `ResetMode`.
pub async fn reset_to(repo: &Path, target_ref: &str, mode: ResetMode) -> Result<()> {
    let target_ref = validate_git_ref_arg("target revision", target_ref)?;
    let flag = mode.as_flag();
    let out = run_git(repo, &["reset", flag, target_ref]).await?;
    if !out.success() {
        bail!("git reset {flag} failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn reset_hard(
    repo: &Path,
    target_ref: &str,
    _confirmation: ConfirmationToken,
) -> Result<()> {
    reset_to(repo, target_ref, ResetMode::Hard).await
}

pub async fn cherry_pick(repo: &Path, oid: &str) -> Result<()> {
    let oid = validate_git_ref_arg("commit", oid)?;
    let out = run_git(repo, &["cherry-pick", oid]).await?;
    if !out.success() {
        bail!("git cherry-pick failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Cherry-pick multiple commits (expected in oldest-first order) in a single `git cherry-pick`.
pub async fn cherry_pick_commits(repo: &Path, oids: &[String]) -> Result<()> {
    if oids.is_empty() {
        bail!("No commits selected for cherry-pick");
    }
    let mut args: Vec<&str> = Vec::with_capacity(oids.len() + 1);
    args.push("cherry-pick");
    for oid in oids {
        args.push(validate_git_ref_arg("commit", oid)?);
    }
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git cherry-pick failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn revert_commit(repo: &Path, oid: &str) -> Result<()> {
    let oid = validate_git_ref_arg("commit", oid)?;
    let out = run_git(repo, &["revert", "--no-edit", oid]).await?;
    if !out.success() {
        bail!("git revert failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn checkout_revision(repo: &Path, revision: &str) -> Result<()> {
    let revision = validate_git_ref_arg("revision", revision)?;
    let out = run_git(repo, &["checkout", revision]).await?;
    if !out.success() {
        bail!("git checkout failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Create and switch to a new branch, optionally starting at `start_point` (commit OID / ref).
pub async fn create_branch_at(repo: &Path, name: &str, start_point: Option<&str>) -> Result<()> {
    create_branch_with_options(repo, name, start_point, true, false).await
}

/// Return `true` only when `start_point` actually resolves to a remote-tracking ref
/// (`refs/remotes/<remote>/<new_branch>`) matching `new_branch`, so branching from a
/// differently named remote branch or a local slash-branch (e.g. `feature/auth` -> `auth`)
/// always passes `--no-track`.
pub(crate) async fn is_matching_remote_branch(
    repo: &Path,
    start_point: &str,
    new_branch: &str,
) -> bool {
    let trimmed_sp = start_point.trim();
    let suffix = format!("/{new_branch}");
    if !trimmed_sp.ends_with(&suffix) {
        return false;
    }
    let full_ref = if trimmed_sp.starts_with("refs/remotes/") {
        trimmed_sp.to_string()
    } else {
        format!("refs/remotes/{trimmed_sp}")
    };
    run_git(repo, &["show-ref", "--verify", "--quiet", &full_ref])
        .await
        .is_ok_and(|out| out.success())
}

/// Create a branch with IntelliJ-style `checkout` and `overwrite` options.
///
/// When branching from a start point that is not the same-named remote-tracking ref
/// (e.g. creating `feature/foo` from `origin/release`), passes `--no-track` so
/// Git's `branch.autoSetupMerge` does not silently bind `feature/foo` to `origin/release`.
pub async fn create_branch_with_options(
    repo: &Path,
    name: &str,
    start_point: Option<&str>,
    checkout: bool,
    overwrite: bool,
) -> Result<()> {
    let trimmed = validate_git_ref_arg("branch name", name)?;
    let mut args: Vec<&str> = match (checkout, overwrite) {
        (true, false) => vec!["checkout", "-b", trimmed],
        (true, true) => vec!["checkout", "-B", trimmed],
        (false, false) => vec!["branch", trimmed],
        (false, true) => vec!["branch", "-f", trimmed],
    };
    let sp_validated = match start_point {
        Some(sp) => Some(validate_git_ref_arg("start point", sp)?),
        None => None,
    };
    if let Some(sp) = sp_validated {
        if !is_matching_remote_branch(repo, sp, trimmed).await {
            args.push("--no-track");
        }
        args.push(sp);
    }
    let out = run_git(repo, &args).await?;
    if !out.success() {
        bail!("git {} failed: {}", args.join(" "), out.stderr.trim());
    }
    Ok(())
}

/// Remove the configured upstream tracking branch from a local branch (`git branch --unset-upstream`).
pub async fn unset_branch_upstream(repo: &Path, branch: &str) -> Result<()> {
    let branch = validate_git_ref_arg("branch name", branch)?;
    let out = run_git(repo, &["branch", "--unset-upstream", "--", branch]).await?;
    if !out.success() {
        bail!(
            "git branch --unset-upstream {branch} failed: {}",
            out.stderr.trim()
        );
    }
    Ok(())
}

/// Bind a local branch to track `upstream` (`git branch --set-upstream-to=<upstream> <branch>`).
pub async fn set_branch_upstream(repo: &Path, branch: &str, upstream: &str) -> Result<()> {
    let branch = validate_git_ref_arg("branch name", branch)?;
    let upstream = validate_git_ref_arg("upstream branch", upstream)?;
    let flag = format!("--set-upstream-to={upstream}");
    let out = run_git(repo, &["branch", flag.as_str(), "--", branch]).await?;
    if !out.success() {
        bail!("git branch {flag} {branch} failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Create a lightweight Git tag pointing to `target` (commit OID or ref).
pub async fn create_tag_at(repo: &Path, name: &str, target: &str) -> Result<()> {
    let trimmed = validate_git_ref_arg("tag name", name)?;
    let target = validate_git_ref_arg("target revision", target)?;
    let out = run_git(repo, &["tag", "--", trimmed, target]).await?;
    if !out.success() {
        bail!("git tag {trimmed} failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// List tags sorted by newest creator date first.
pub async fn list_tags(repo: &Path) -> Result<Vec<String>> {
    let out = run_git(repo, &["tag", "--sort=-creatordate"]).await?;
    if !out.success() {
        bail!("git tag failed: {}", out.stderr.trim());
    }
    Ok(out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect())
}

/// Merge `branch` into the current checked-out branch (`git merge <branch>`).
pub async fn merge_branch(repo: &Path, branch: &str) -> Result<String> {
    let branch = validate_git_ref_arg("branch name", branch)?;
    let out = run_git(repo, &["merge", branch]).await?;
    if !out.success() {
        let msg = if out.stderr.trim().is_empty() {
            out.stdout.trim()
        } else {
            out.stderr.trim()
        };
        bail!("git merge {branch} failed: {msg}");
    }
    Ok(out.stdout.trim().to_string())
}

/// Rename a local branch (`git branch -m -- <old_name> <new_name>`).
pub async fn rename_branch(repo: &Path, old_name: &str, new_name: &str) -> Result<()> {
    let old_name = validate_git_ref_arg("branch name", old_name)?;
    let new_name = validate_git_ref_arg("new branch name", new_name)?;
    let out = run_git(repo, &["branch", "-m", "--", old_name, new_name]).await?;
    if !out.success() {
        bail!(
            "git branch -m {old_name} {new_name} failed: {}",
            out.stderr.trim()
        );
    }
    Ok(())
}

/// Delete a local branch (`git branch -d` or `-D`).
pub async fn delete_branch(repo: &Path, branch: &str, force: bool) -> Result<()> {
    let branch = validate_git_ref_arg("branch name", branch)?;
    let flag = if force { "-D" } else { "-d" };
    let out = run_git(repo, &["branch", flag, "--", branch]).await?;
    if !out.success() {
        bail!("git branch {flag} {branch} failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Delete a remote branch (`git push <remote> --delete <branch>`).
pub async fn delete_remote_branch(repo: &Path, remote: &str, branch: &str) -> Result<()> {
    let remote = validate_git_ref_arg("remote name", remote)?;
    let branch = validate_git_ref_arg("remote branch name", branch)?;
    let out = run_git(repo, &["push", remote, "--delete", branch]).await?;
    if !out.success() {
        bail!(
            "git push {remote} --delete {branch} failed: {}",
            out.stderr.trim()
        );
    }
    Ok(())
}

/// Delete a local Git tag (`git tag -d -- <tag>`).
pub async fn delete_tag(repo: &Path, tag: &str) -> Result<()> {
    let tag = validate_git_ref_arg("tag name", tag)?;
    let out = run_git(repo, &["tag", "-d", "--", tag]).await?;
    if !out.success() {
        bail!("git tag -d {tag} failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Restore `path` in the working tree to its contents at `rev` (`git checkout <rev> -- <path>`).
pub async fn revert_file_to_revision(repo: &Path, rev: &str, path: &str) -> Result<()> {
    let out = run_git(repo, &["checkout", rev, "--", path]).await?;
    if !out.success() {
        bail!("git checkout {rev} -- {path} failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Undo the HEAD commit while keeping all changes staged (`git reset --soft HEAD~1`).
pub async fn undo_head_commit(repo: &Path) -> Result<()> {
    let out = run_git(repo, &["reset", "--soft", "HEAD~1"]).await?;
    if !out.success() {
        bail!("git reset --soft HEAD~1 failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Generate a standard `git format-patch` string for a single commit.
pub async fn format_commit_patch(repo: &Path, oid: &str) -> Result<String> {
    let out = run_git(repo, &["format-patch", "-1", oid, "--stdout"]).await?;
    if !out.success() {
        bail!("git format-patch failed: {}", out.stderr.trim());
    }
    Ok(out.stdout)
}

/// Rebase the current branch onto `target_ref`.
pub async fn rebase_onto(repo: &Path, target_ref: &str) -> Result<()> {
    let target_ref = validate_git_ref_arg("target ref", target_ref)?;
    let out = run_git(repo, &["rebase", target_ref]).await?;
    if !out.success() {
        bail!("git rebase failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Push commits up to `oid` onto `<remote> refs/heads/<branch>`.
pub async fn push_up_to_commit(repo: &Path, remote: &str, oid: &str, branch: &str) -> Result<()> {
    let refspec = format!("{oid}:refs/heads/{branch}");
    let out = run_git(repo, &["push", remote, &refspec]).await?;
    if !out.success() {
        bail!("git push {remote} {refspec} failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Resolve the web browser URL for viewing `oid` on the repository's `origin` remote.
pub async fn remote_commit_url(repo: &Path, oid: &str) -> Result<String> {
    let out = run_git(repo, &["remote", "get-url", "origin"]).await?;
    if !out.success() {
        bail!("git remote get-url origin failed: {}", out.stderr.trim());
    }
    build_remote_commit_url(out.stdout.trim(), oid)
        .ok_or_else(|| anyhow::anyhow!("Unsupported remote URL format: {}", out.stdout.trim()))
}

/// Convert a Git remote URL (HTTPS or SCP/SSH) into a web commit URL.
pub fn build_remote_commit_url(remote_url: &str, oid: &str) -> Option<String> {
    let trimmed = remote_url.trim().trim_end_matches('/');
    if trimmed.is_empty() || oid.trim().is_empty() {
        return None;
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        format!("https://{host}/{path}")
    } else if let Some(rest) = trimmed.strip_prefix("ssh://") {
        let without_user = rest.split_once('@').map(|(_, r)| r).unwrap_or(rest);
        format!("https://{without_user}")
    } else if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else {
        return None;
    };
    let base = normalized.trim_end_matches(".git").trim_end_matches('/');
    let lower = base.to_ascii_lowercase();
    if lower.contains("gitlab.") {
        Some(format!("{base}/-/commit/{oid}"))
    } else if lower.contains("bitbucket.org") {
        Some(format!("{base}/commits/{oid}"))
    } else {
        Some(format!("{base}/commit/{oid}"))
    }
}

/// Return commit OIDs (newest first, up to `limit`) that touch `path` across all refs.
pub async fn list_commits_for_path(repo: &Path, path: &str, limit: usize) -> Result<Vec<String>> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        bail!("Path filter cannot be empty");
    }
    let n = format!("-n{limit}");
    let out = run_git(repo, &["log", "--all", &n, "--format=%H", "--", trimmed]).await?;
    if !out.success() {
        bail!("git log -- {trimmed} failed: {}", out.stderr.trim());
    }
    Ok(out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect())
}

/// List all tracked file paths in the repository tree at `rev`.
pub async fn list_tree_at_revision(repo: &Path, rev: &str) -> Result<Vec<String>> {
    let rev = validate_git_ref_arg("revision", rev)?;
    let out = run_git(repo, &["ls-tree", "-r", "--name-only", rev]).await?;
    if !out.success() {
        bail!("git ls-tree {rev} failed: {}", out.stderr.trim());
    }
    Ok(out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect())
}

/// Read raw file bytes at `<rev>:<path>` (returns empty Vec if path does not exist at `rev`).
pub async fn read_blob_at_revision(repo: &Path, rev: &str, path: &str) -> Result<Vec<u8>> {
    let rev = validate_git_ref_arg("revision", rev)?;
    let spec = format!("{rev}:{path}");
    let out = run_git(repo, &["show", &spec]).await?;
    if !out.success() {
        return Ok(Vec::new());
    }
    Ok(out.stdout.into_bytes())
}

/// Stream at most `max_bytes` of `<rev>:<path>` without ever buffering the full blob in memory.
/// Returns `(prefix_bytes, total_blob_bytes, truncated)`.
pub async fn stream_blob_prefix(
    repo: &Path,
    rev: &str,
    path: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, u64, bool)> {
    use tokio::io::AsyncReadExt;

    let rev = validate_git_ref_arg("revision", rev)?;
    let spec = format!("{rev}:{path}");

    // Pre-flight size check via `git cat-file -s`.
    let size_out = run_git(repo, &["cat-file", "-s", &spec]).await?;
    if !size_out.success() {
        return Ok((Vec::new(), 0, false));
    }
    let total_bytes: u64 = size_out.stdout.trim().parse().unwrap_or(0);
    if total_bytes == 0 || max_bytes == 0 {
        return Ok((Vec::new(), total_bytes, total_bytes > 0));
    }

    let mut child = spawn_git_stdout(repo, &["show", &spec])?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Ok((Vec::new(), total_bytes, false));
    };

    let target = (total_bytes as usize).min(max_bytes);
    let mut buf = Vec::with_capacity(target.min(256 * 1024));
    let mut chunk = [0u8; 16 * 1024];
    let mut truncated = false;

    loop {
        let n = stdout.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        let remain = max_bytes.saturating_sub(buf.len());
        if n > remain {
            buf.extend_from_slice(&chunk[..remain]);
            truncated = true;
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() >= max_bytes && total_bytes > max_bytes as u64 {
            truncated = true;
            break;
        }
    }

    drop(stdout);
    if truncated {
        let _ = child.kill().await;
    }
    let _ = child.wait().await;
    let total = total_bytes.max(buf.len() as u64);
    Ok((buf, total, truncated))
}

/// List files that differ between `rev` and the current working tree (`git diff --name-status <rev>`).
pub async fn diff_names_against_local(repo: &Path, rev: &str) -> Result<Vec<(String, String)>> {
    let rev = validate_git_ref_arg("revision", rev)?;
    let out = run_git(repo, &["diff", "--name-status", rev]).await?;
    if !out.success() {
        bail!("git diff --name-status {rev} failed: {}", out.stderr.trim());
    }
    Ok(out
        .stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let status = parts.next()?.trim().to_string();
            let path = parts.next()?.trim().to_string();
            if status.is_empty() || path.is_empty() {
                None
            } else {
                Some((status, path))
            }
        })
        .collect())
}

/// List files that differ between two arbitrary revisions (`git diff --name-status <old> <new>`).
pub async fn diff_names_between_revs(
    repo: &Path,
    old_rev: &str,
    new_rev: &str,
) -> Result<Vec<(String, String)>> {
    let old_rev = validate_git_ref_arg("old revision", old_rev)?;
    let new_rev = validate_git_ref_arg("new revision", new_rev)?;
    let out = run_git(repo, &["diff", "--name-status", old_rev, new_rev]).await?;
    if !out.success() {
        bail!(
            "git diff --name-status {old_rev} {new_rev} failed: {}",
            out.stderr.trim()
        );
    }
    Ok(out
        .stdout
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            let status = parts.first()?.trim().to_string();
            // For renames/copies (`R100\told\tnew`), prefer the destination path.
            let path = parts.last()?.trim().to_string();
            if status.is_empty() || path.is_empty() || parts.len() < 2 {
                None
            } else {
                Some((status, path))
            }
        })
        .collect())
}

/// Amend only the HEAD commit message without modifying the index or working tree.
pub async fn amend_commit_message(repo: &Path, message: &str) -> Result<()> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        bail!("Commit message cannot be empty");
    }
    let out = run_git(repo, &["commit", "--amend", "--only", "-m", trimmed]).await?;
    if !out.success() {
        bail!("git commit --amend --only failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Create a `fixup!` commit for `oid` from currently staged changes.
pub async fn commit_fixup(repo: &Path, oid: &str) -> Result<()> {
    let oid = validate_git_ref_arg("commit", oid)?;
    let out = run_git(repo, &["commit", "--fixup", oid]).await?;
    if !out.success() {
        bail!("git commit --fixup failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Create a `squash!` commit targeting `oid` from currently staged changes.
pub async fn commit_squash(repo: &Path, oid: &str) -> Result<()> {
    let oid = validate_git_ref_arg("commit", oid)?;
    let out = run_git(repo, &["commit", "--squash", oid, "--no-edit"]).await?;
    if !out.success() {
        bail!("git commit --squash failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Drop a single commit from the current branch history via `git rebase --onto <oid>^ <oid>`.
pub async fn drop_commit(repo: &Path, oid: &str) -> Result<()> {
    let oid = validate_git_ref_arg("commit", oid)?;
    let parent = format!("{oid}^");
    let out = run_git(repo, &["rebase", "--onto", &parent, oid]).await?;
    if !out.success() {
        bail!(
            "git rebase --onto {parent} {oid} failed: {}",
            out.stderr.trim()
        );
    }
    Ok(())
}

/// Run a non-interactive autosquash rebase starting from `<oid>^` to fold `fixup!`/`squash!` commits.
pub async fn rebase_autosquash(repo: &Path, base_oid: &str) -> Result<()> {
    let base_oid = validate_git_ref_arg("base commit", base_oid)?;
    let parent = format!("{base_oid}^");
    let out = run_git(
        repo,
        &[
            "-c",
            "sequence.editor=true",
            "rebase",
            "-i",
            "--autosquash",
            &parent,
        ],
    )
    .await?;
    if !out.success() {
        bail!("git rebase --autosquash failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Action for a commit row in the Visual Interactive Rebase editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebaseAction {
    Pick,
    Reword,
    Edit,
    Squash,
    Fixup,
    Drop,
}

impl RebaseAction {
    pub fn as_keyword(self) -> &'static str {
        match self {
            Self::Pick => "pick",
            Self::Reword => "reword",
            Self::Edit => "edit",
            Self::Squash => "squash",
            Self::Fixup => "fixup",
            Self::Drop => "drop",
        }
    }

    pub fn next_cycle(self) -> Self {
        match self {
            Self::Pick => Self::Reword,
            Self::Reword => Self::Edit,
            Self::Edit => Self::Squash,
            Self::Squash => Self::Fixup,
            Self::Fixup => Self::Drop,
            Self::Drop => Self::Pick,
        }
    }
}

/// Single commit row inside an interactive rebase plan (ordered oldest -> newest).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebasePlanEntry {
    pub oid: String,
    pub short_oid: String,
    pub summary: String,
    pub action: RebaseAction,
    /// Replacement commit message used when `action == RebaseAction::Reword`.
    pub reword_message: Option<String>,
}

/// Serialize a visual rebase plan into Git's `git-rebase-todo` format.
///
/// `RebaseAction::Reword` with a non-empty `reword_message` is emitted as `pick` followed by
/// `exec git commit --amend --no-verify -m '<escaped>'` so it runs non-interactively and
/// survives `edit` pauses without external temp files.
pub fn format_rebase_todo(entries: &[RebasePlanEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        match entry.action {
            RebaseAction::Reword => {
                out.push_str("pick ");
                out.push_str(&entry.oid);
                out.push(' ');
                out.push_str(entry.summary.trim());
                out.push('\n');
                if let Some(msg) = entry
                    .reword_message
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let escaped = msg.replace('\'', "'\\''");
                    out.push_str(&format!(
                        "exec git commit --amend --no-verify -m '{escaped}'\n"
                    ));
                }
            }
            _ => {
                out.push_str(entry.action.as_keyword());
                out.push(' ');
                out.push_str(&entry.oid);
                out.push(' ');
                out.push_str(entry.summary.trim());
                out.push('\n');
            }
        }
    }
    out
}

/// List commits from `base_oid` (inclusive) to `HEAD` in oldest-first order for interactive rebase.
pub async fn list_rebase_plan(repo: &Path, base_oid: &str) -> Result<Vec<RebasePlanEntry>> {
    let base_oid = validate_git_ref_arg("base commit", base_oid)?;
    let parent = format!("{base_oid}^");
    let has_parent = run_git(repo, &["rev-parse", "--verify", &parent])
        .await
        .is_ok_and(|o| o.success());
    let range = if has_parent {
        format!("{parent}..HEAD")
    } else {
        "HEAD".to_string()
    };
    let out = run_git(
        repo,
        &["log", "--reverse", "--pretty=format:%H%x1f%h%x1f%s", &range],
    )
    .await?;
    if !out.success() {
        bail!("git log for rebase plan failed: {}", out.stderr.trim());
    }
    let mut entries = Vec::new();
    for line in out.stdout.lines() {
        let mut parts = line.splitn(3, '\x1f');
        let (Some(oid), Some(short_oid), Some(summary)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        entries.push(RebasePlanEntry {
            oid: oid.to_string(),
            short_oid: short_oid.to_string(),
            summary: summary.to_string(),
            action: RebaseAction::Pick,
            reword_message: None,
        });
    }
    Ok(entries)
}

/// Execute an interactive rebase non-interactively using a pre-built visual `entries` plan.
pub async fn run_interactive_rebase(
    repo: &Path,
    base_oid: &str,
    entries: &[RebasePlanEntry],
) -> Result<()> {
    let base_oid = validate_git_ref_arg("base commit", base_oid)?;
    if entries.is_empty() {
        bail!("Rebase plan is empty");
    }
    let parent = format!("{base_oid}^");
    let has_parent = run_git(repo, &["rev-parse", "--verify", &parent])
        .await
        .is_ok_and(|o| o.success());

    let todo_text = format_rebase_todo(entries);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let plan_path =
        std::env::temp_dir().join(format!("graft-rebase-todo-{}-{ts}.txt", std::process::id()));
    std::fs::write(&plan_path, todo_text.as_bytes())?;

    // Git executes `sequence.editor` via POSIX `sh` on both Windows (Git Bash) and macOS/Linux.
    let plan_posix = plan_path.to_string_lossy().replace('\\', "/");
    let escaped = plan_posix.replace('\'', "'\\''");
    let seq_editor = format!("sequence.editor=cp '{escaped}'");
    let out = if has_parent {
        run_git(
            repo,
            &[
                "-c",
                &seq_editor,
                "-c",
                "core.editor=true",
                "rebase",
                "-i",
                &parent,
            ],
        )
        .await
    } else {
        run_git(
            repo,
            &[
                "-c",
                &seq_editor,
                "-c",
                "core.editor=true",
                "rebase",
                "-i",
                "--root",
            ],
        )
        .await
    };
    let _ = std::fs::remove_file(&plan_path);
    let out = out?;
    if !out.success() {
        bail!("git rebase -i failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Drop multiple commits from the current branch history in a single non-interactive rebase.
pub async fn batch_drop_commits(repo: &Path, oldest_oid: &str, drop_oids: &[String]) -> Result<()> {
    if drop_oids.is_empty() {
        bail!("No commits selected to drop");
    }
    let drop_set: std::collections::HashSet<&str> = drop_oids.iter().map(String::as_str).collect();
    let mut plan = list_rebase_plan(repo, oldest_oid).await?;
    let mut matched = 0usize;
    for entry in &mut plan {
        if drop_set.contains(entry.oid.as_str()) {
            entry.action = RebaseAction::Drop;
            matched += 1;
        }
    }
    if matched == 0 {
        bail!("Selected commits are not reachable from HEAD");
    }
    run_interactive_rebase(repo, oldest_oid, &plan).await
}

/// Squash multiple selected commits into the oldest selected commit in a single non-interactive rebase.
pub async fn batch_squash_commits(
    repo: &Path,
    oldest_oid: &str,
    squash_oids: &[String],
) -> Result<()> {
    if squash_oids.len() < 2 {
        bail!("Select at least 2 commits to squash");
    }
    let sel_set: std::collections::HashSet<&str> = squash_oids.iter().map(String::as_str).collect();
    let plan = list_rebase_plan(repo, oldest_oid).await?;
    let mut target_idx: Option<usize> = None;
    let mut selected_followers = Vec::new();
    let mut remaining = Vec::new();
    for entry in plan {
        if sel_set.contains(entry.oid.as_str()) {
            if target_idx.is_none() {
                target_idx = Some(remaining.len());
                remaining.push(entry);
            } else {
                let mut squashed = entry;
                squashed.action = RebaseAction::Squash;
                selected_followers.push(squashed);
            }
        } else {
            remaining.push(entry);
        }
    }
    let Some(idx) = target_idx else {
        bail!("Selected commits are not reachable from HEAD");
    };
    if selected_followers.is_empty() {
        bail!("Need at least 2 reachable commits to squash");
    }
    let mut reordered = Vec::with_capacity(remaining.len() + selected_followers.len());
    reordered.extend_from_slice(&remaining[..=idx]);
    reordered.extend(selected_followers);
    reordered.extend_from_slice(&remaining[idx + 1..]);
    run_interactive_rebase(repo, oldest_oid, &reordered).await
}

/// Fast filesystem-only repository probe used by the Welcome Dashboard and Project Switcher
/// to display branch names and gray out missing directories without spawning `git` subprocesses.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectProbeInfo {
    pub exists: bool,
    pub is_git_repo: bool,
    pub branch: Option<String>,
}

/// Probe whether `path` exists on disk, is a Git repository (normal or linked worktree),
/// and resolve its current branch or detached short OID directly from `.git/HEAD`.
pub fn probe_repo_fast(path: &Path) -> ProjectProbeInfo {
    if !path.is_dir() {
        return ProjectProbeInfo::default();
    }
    let dot_git = path.join(".git");
    let git_dir = if dot_git.is_dir() {
        Some(dot_git)
    } else if dot_git.is_file() {
        std::fs::read_to_string(&dot_git)
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.trim().strip_prefix("gitdir:"))
                    .map(|raw| {
                        let p = Path::new(raw.trim());
                        if p.is_absolute() {
                            p.to_path_buf()
                        } else {
                            path.join(p)
                        }
                    })
            })
            .filter(|p| p.is_dir())
    } else {
        None
    };

    let Some(git_dir) = git_dir else {
        return ProjectProbeInfo {
            exists: true,
            is_git_repo: false,
            branch: None,
        };
    };

    let branch = std::fs::read_to_string(git_dir.join("HEAD"))
        .ok()
        .and_then(|head| {
            let trimmed = head.trim();
            if let Some(sym) = trimmed.strip_prefix("ref: refs/heads/") {
                Some(sym.to_string())
            } else if let Some(sym) = trimmed.strip_prefix("ref: ") {
                Some(sym.rsplit('/').next().unwrap_or(sym).to_string())
            } else if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
                Some(trimmed.chars().take(7).collect())
            } else {
                None
            }
        });

    ProjectProbeInfo {
        exists: true,
        is_git_repo: true,
        branch,
    }
}

/// Initialize a new Git repository at `target_dir` (creating the directory if needed).
pub async fn init_repository(target_dir: &Path) -> Result<std::path::PathBuf> {
    std::fs::create_dir_all(target_dir)?;
    let out = run_git(target_dir, &["init", "-b", "main"]).await?;
    if !out.success() {
        // Fallback for older Git versions without `-b`.
        let fallback = run_git(target_dir, &["init"]).await?;
        if !fallback.success() {
            bail!("git init failed: {}", fallback.stderr.trim());
        }
    }
    Ok(target_dir.to_path_buf())
}

/// Clone a Git repository from `url` into `target_dir`.
pub async fn clone_repository(url: &str, target_dir: &Path) -> Result<std::path::PathBuf> {
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        bail!("Repository URL cannot be empty");
    }
    if trimmed_url.starts_with('-') {
        bail!("Invalid repository URL: {trimmed_url}");
    }
    if target_dir.exists() && std::fs::read_dir(target_dir)?.next().is_some() {
        bail!(
            "Target directory already exists and is not empty: {}",
            target_dir.display()
        );
    }
    let parent = target_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let target_str = target_dir.to_string_lossy().to_string();
    let out = run_git(parent, &["clone", "--", trimmed_url, &target_str]).await?;
    if !out.success() {
        bail!("git clone failed: {}", out.stderr.trim());
    }
    Ok(target_dir.to_path_buf())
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

    #[test]
    fn builds_remote_commit_urls_for_common_forges() {
        assert_eq!(
            build_remote_commit_url("git@github.com:org/graft.git", "abc1234"),
            Some("https://github.com/org/graft/commit/abc1234".into())
        );
        assert_eq!(
            build_remote_commit_url("https://github.com/org/graft.git", "abc1234"),
            Some("https://github.com/org/graft/commit/abc1234".into())
        );
        assert_eq!(
            build_remote_commit_url("git@gitlab.com:team/sub/repo.git", "def5678"),
            Some("https://gitlab.com/team/sub/repo/-/commit/def5678".into())
        );
        assert_eq!(
            build_remote_commit_url("https://bitbucket.org/team/repo.git", "999aaaa"),
            Some("https://bitbucket.org/team/repo/commits/999aaaa".into())
        );
        assert_eq!(build_remote_commit_url("", "abc1234"), None);
    }

    #[tokio::test]
    async fn format_patch_cherry_pick_revert_and_undo_work_on_real_repo() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("base.txt"), "base\n").unwrap();
        stage_files(dir.path(), &["base.txt"]).await.unwrap();
        commit(dir.path(), "base commit").await.unwrap();

        run_git(dir.path(), &["checkout", "-b", "feat"])
            .await
            .unwrap();
        fs::write(dir.path().join("feat.txt"), "feature\n").unwrap();
        stage_files(dir.path(), &["feat.txt"]).await.unwrap();
        commit(dir.path(), "add feature").await.unwrap();

        let feat_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        let patch = format_commit_patch(dir.path(), &feat_oid).await.unwrap();
        assert!(patch.contains("Subject: [PATCH] add feature"));
        assert!(patch.contains("+feature"));

        checkout_branch(dir.path(), "main").await.unwrap();
        cherry_pick(dir.path(), &feat_oid).await.unwrap();
        assert!(dir.path().join("feat.txt").exists());

        let picked_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        revert_commit(dir.path(), &picked_oid).await.unwrap();
        assert!(!dir.path().join("feat.txt").exists());

        undo_head_commit(dir.path()).await.unwrap();
        let head_msg = run_git(dir.path(), &["log", "-1", "--pretty=%s"])
            .await
            .unwrap()
            .stdout;
        assert_eq!(head_msg.trim(), "add feature");
    }

    #[test]
    fn parses_git_blame_porcelain_with_repeated_commits() {
        let sample = "\
0123456789abcdef0123456789abcdef01234567 1 1 2
author Ada Lovelace
author-mail <ada@example.com>
author-time 1705278600
author-tz +0000
summary init
filename main.rs
\tfn main() {}
0123456789abcdef0123456789abcdef01234567 2 2
\tprintln!(\"hi\");
";
        let blame = parse_blame_porcelain(sample);
        assert_eq!(blame.len(), 2);
        assert_eq!(blame[&1].author.as_ref(), "Ada Lovelace");
        assert_eq!(blame[&1].timestamp, 1_705_278_600);
        assert_eq!(blame[&2].author.as_ref(), "Ada Lovelace");
        assert_eq!(blame[&2].timestamp, 1_705_278_600);
        assert!(std::sync::Arc::ptr_eq(&blame[&1].author, &blame[&2].author));
        assert!(std::sync::Arc::ptr_eq(&blame[&1].oid, &blame[&2].oid));
    }

    #[tokio::test]
    async fn blame_file_with_contents_tracks_shifted_lines_beyond_head_length_and_renames() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Grace Hopper"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "grace@example.com"])
            .await
            .unwrap();

        let base = "public class SkuService {\n    int alpha = 1;\n    int beta = 2;\n}\n";
        fs::write(dir.path().join("svc.java"), base).unwrap();
        stage_files(dir.path(), &["svc.java"]).await.unwrap();
        commit(dir.path(), "initial").await.unwrap();

        // Prepend 2 uncommitted lines so original lines 1..=4 shift to 3..=6 (past HEAD's 4-line length).
        let updated = format!("// header 1\n// header 2\n{base}");
        fs::write(dir.path().join("svc.java"), updated.as_bytes()).unwrap();

        let blame = blame_file_with_contents(dir.path(), "svc.java", updated.as_bytes())
            .await
            .unwrap();
        assert_eq!(blame.len(), 6);
        assert_eq!(blame[&1].author.as_ref(), "Not Committed Yet");
        assert_eq!(blame[&2].author.as_ref(), "Not Committed Yet");
        for ln in 3..=6 {
            assert_eq!(
                blame[&ln].author.as_ref(),
                "Grace Hopper",
                "shifted line {ln} beyond HEAD length must retain original commit blame"
            );
            assert!(!blame[&ln].oid.bytes().all(|b| b == b'0'));
        }

        // Staged rename with shifted lines must also preserve original commit blame.
        run_git(dir.path(), &["mv", "svc.java", "svc_renamed.java"])
            .await
            .unwrap();
        fs::write(dir.path().join("svc_renamed.java"), updated.as_bytes()).unwrap();
        let renamed_blame =
            blame_file_with_contents(dir.path(), "svc_renamed.java", updated.as_bytes())
                .await
                .unwrap();
        assert_eq!(renamed_blame.len(), 6);
        assert_eq!(renamed_blame[&6].author.as_ref(), "Grace Hopper");
    }

    #[tokio::test]
    async fn stash_list_apply_drop_and_blame_work_on_real_repo() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Grace Hopper"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "grace@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("code.rs"), "fn a() {}\nfn b() {}\n").unwrap();
        stage_files(dir.path(), &["code.rs"]).await.unwrap();
        commit(dir.path(), "initial").await.unwrap();

        let blame = blame_file(dir.path(), Some("HEAD"), "code.rs")
            .await
            .unwrap();
        assert_eq!(
            blame.get(&1).map(|b| b.author.as_ref()),
            Some("Grace Hopper")
        );
        assert_eq!(
            blame.get(&2).map(|b| b.author.as_ref()),
            Some("Grace Hopper")
        );

        fs::write(
            dir.path().join("code.rs"),
            "fn a() {}\nfn b() { /* wip */ }\n",
        )
        .unwrap();
        stash_push(dir.path(), "my wip").await.unwrap();
        let stashes = list_stashes(dir.path()).await.unwrap();
        assert_eq!(stashes.len(), 1);
        assert_eq!(stashes[0].selector, "stash@{0}");
        assert!(stashes[0].message.contains("my wip"));

        stash_apply(dir.path(), "stash@{0}").await.unwrap();
        assert!(
            fs::read_to_string(dir.path().join("code.rs"))
                .unwrap()
                .contains("wip")
        );
        stash_drop(dir.path(), "stash@{0}").await.unwrap();
        assert!(list_stashes(dir.path()).await.unwrap().is_empty());

        let head = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        create_tag_at(dir.path(), "v0.1.0", &head).await.unwrap();
        let tags = list_tags(dir.path()).await.unwrap();
        assert_eq!(tags, vec!["v0.1.0".to_string()]);

        create_branch_at(dir.path(), "feat/from-tag", Some(&head))
            .await
            .unwrap();
        let cur_branch = run_git(dir.path(), &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap()
            .stdout;
        assert_eq!(cur_branch.trim(), "feat/from-tag");

        fs::write(dir.path().join("code.rs"), "changed\n").unwrap();
        revert_file_to_revision(dir.path(), &head, "code.rs")
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("code.rs"))
                .unwrap()
                .replace("\r\n", "\n"),
            "fn a() {}\nfn b() {}\n"
        );

        let path_commits = list_commits_for_path(dir.path(), "code.rs", 20)
            .await
            .unwrap();
        assert_eq!(path_commits, vec![head.clone()]);

        // Shelf roundtrip
        fs::write(
            dir.path().join("code.rs"),
            "fn a() {}\nfn b() { /* shelved */ }\n",
        )
        .unwrap();
        let shelf = shelve_changes(dir.path(), "experiment").await.unwrap();
        assert_eq!(list_shelves(dir.path()).await.unwrap().len(), 1);
        assert!(
            !fs::read_to_string(dir.path().join("code.rs"))
                .unwrap()
                .contains("shelved")
        );
        unshelve_entry(dir.path(), &shelf.id, false).await.unwrap();
        assert!(
            fs::read_to_string(dir.path().join("code.rs"))
                .unwrap()
                .contains("shelved")
        );
        delete_shelf_entry(dir.path(), &shelf.id).await.unwrap();
        assert!(list_shelves(dir.path()).await.unwrap().is_empty());

        // Tree browser & amend message
        let files_at_head = list_tree_at_revision(dir.path(), &head).await.unwrap();
        assert_eq!(files_at_head, vec!["code.rs".to_string()]);
        let blob = read_blob_at_revision(dir.path(), &head, "code.rs")
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&blob).contains("fn a()"));
        amend_commit_message(dir.path(), "amended initial")
            .await
            .unwrap();
        let amended_msg = run_git(dir.path(), &["log", "-1", "--pretty=%s"])
            .await
            .unwrap()
            .stdout;
        assert_eq!(amended_msg.trim(), "amended initial");

        // Branch rename, merge, delete & tag delete
        checkout_branch(dir.path(), "main").await.unwrap();
        create_branch_at(dir.path(), "feat/to-merge", None)
            .await
            .unwrap();
        rename_branch(dir.path(), "feat/to-merge", "feat/renamed")
            .await
            .unwrap();
        let renamed = run_git(dir.path(), &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap()
            .stdout;
        assert_eq!(renamed.trim(), "feat/renamed");
        fs::write(dir.path().join("branch.txt"), "hello\n").unwrap();
        stage_files(dir.path(), &["branch.txt"]).await.unwrap();
        commit(dir.path(), "branch commit").await.unwrap();
        checkout_branch(dir.path(), "main").await.unwrap();
        merge_branch(dir.path(), "feat/renamed").await.unwrap();
        delete_branch(dir.path(), "feat/renamed", false)
            .await
            .unwrap();
        delete_tag(dir.path(), "v0.1.0").await.unwrap();
        assert!(list_tags(dir.path()).await.unwrap().is_empty());
        assert!(delete_branch(dir.path(), "--force", false).await.is_err());

        // Reset modes & repo operation state detection
        assert_eq!(detect_repo_operation_state(dir.path()).await, None);
        reset_to(dir.path(), "HEAD", ResetMode::Soft).await.unwrap();
        reset_to(dir.path(), "HEAD", ResetMode::Mixed)
            .await
            .unwrap();
        reset_to(dir.path(), "HEAD", ResetMode::Keep).await.unwrap();
        assert!(
            reset_to(dir.path(), "--hard", ResetMode::Soft)
                .await
                .is_err()
        );
        assert!(list_remotes(dir.path()).await.unwrap().is_empty());

        // Real merge conflict -> detect_repo_operation_state(Merge) -> skip fails -> abort recovers
        create_branch_at(dir.path(), "feat/conflict", None)
            .await
            .unwrap();
        fs::write(dir.path().join("conflict.txt"), "branch-side\n").unwrap();
        stage_files(dir.path(), &["conflict.txt"]).await.unwrap();
        commit(dir.path(), "branch conflict commit").await.unwrap();
        checkout_branch(dir.path(), "main").await.unwrap();
        fs::write(dir.path().join("conflict.txt"), "main-side\n").unwrap();
        stage_files(dir.path(), &["conflict.txt"]).await.unwrap();
        commit(dir.path(), "main conflict commit").await.unwrap();
        assert!(merge_branch(dir.path(), "feat/conflict").await.is_err());
        assert_eq!(
            detect_repo_operation_state(dir.path()).await,
            Some(RepoOperationState::Merge)
        );
        assert!(
            skip_repo_operation(dir.path(), RepoOperationState::Merge)
                .await
                .is_err()
        );
        abort_repo_operation(dir.path(), RepoOperationState::Merge)
            .await
            .unwrap();
        assert_eq!(detect_repo_operation_state(dir.path()).await, None);

        // Partial shelve & patch preview + stash show patch
        fs::write(
            dir.path().join("code.rs"),
            "fn a() {}\nfn b() { /* keep */ }\n",
        )
        .unwrap();
        fs::write(dir.path().join("conflict.txt"), "partial-shelve-me\n").unwrap();
        let partial =
            shelve_selected_paths(dir.path(), "only conflict", &["conflict.txt".to_string()])
                .await
                .unwrap();
        let shelf_patch = read_shelf_patch(dir.path(), &partial.id).await.unwrap();
        assert_eq!(
            parse_patch_file_paths(&shelf_patch),
            vec!["conflict.txt".to_string()]
        );
        // Untouched file remains modified, shelved file reverted to HEAD
        assert!(
            fs::read_to_string(dir.path().join("code.rs"))
                .unwrap()
                .contains("/* keep */")
        );
        assert!(
            !fs::read_to_string(dir.path().join("conflict.txt"))
                .unwrap()
                .contains("partial-shelve-me")
        );
        delete_shelf_entry(dir.path(), &partial.id).await.unwrap();

        stash_push(dir.path(), "preview-stash").await.unwrap();
        let st_patch = stash_show_patch(dir.path(), "stash@{0}").await.unwrap();
        assert_eq!(
            parse_patch_file_paths(&st_patch),
            vec!["code.rs".to_string()]
        );
        stash_drop(dir.path(), "stash@{0}").await.unwrap();

        // Commit options (signoff + no-verify) & HEAD message read + visual interactive rebase
        fs::write(dir.path().join("r1.txt"), "one\n").unwrap();
        stage_files(dir.path(), &["r1.txt"]).await.unwrap();
        commit_with_options(
            dir.path(),
            Some("feat: rebase base"),
            CommitOptions {
                amend: false,
                signoff: true,
                no_verify: true,
                gpg_sign: false,
                author: None,
            },
        )
        .await
        .unwrap();
        let head_msg = read_head_commit_message(dir.path()).await.unwrap();
        assert!(head_msg.contains("feat: rebase base"));
        assert!(head_msg.contains("Signed-off-by:"));
        let base_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        fs::write(dir.path().join("r2.txt"), "two\n").unwrap();
        stage_files(dir.path(), &["r2.txt"]).await.unwrap();
        commit(dir.path(), "chore: drop me").await.unwrap();

        let mut plan = list_rebase_plan(dir.path(), &base_oid).await.unwrap();
        assert_eq!(plan.len(), 2);
        plan[1].action = RebaseAction::Drop;
        let todo = format_rebase_todo(&plan);
        assert!(todo.contains("pick ") && todo.contains("drop "));
        run_interactive_rebase(dir.path(), &base_oid, &plan)
            .await
            .unwrap();
        assert!(!dir.path().join("r2.txt").exists());
    }

    #[tokio::test]
    async fn interactive_rebase_reword_and_edit_pause_continue() {
        let dir = tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(dir.path().join("init.txt"), "init\n").unwrap();
        stage_files(dir.path(), &["init.txt"]).await.unwrap();
        commit(dir.path(), "chore: init").await.unwrap();

        fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        stage_files(dir.path(), &["a.txt"]).await.unwrap();
        commit(dir.path(), "feat: first commit").await.unwrap();
        let base_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        fs::write(dir.path().join("b.txt"), "two\n").unwrap();
        stage_files(dir.path(), &["b.txt"]).await.unwrap();
        commit(dir.path(), "feat: second commit").await.unwrap();

        let mut plan = list_rebase_plan(dir.path(), &base_oid).await.unwrap();
        assert_eq!(plan.len(), 2);
        plan[0].action = RebaseAction::Reword;
        plan[0].reword_message = Some("feat: reworded 'first' commit".to_string());
        plan[1].action = RebaseAction::Edit;

        let todo = format_rebase_todo(&plan);
        assert!(todo.contains("exec git commit --amend --no-verify -m"));
        assert!(todo.contains("edit "));

        // Running interactive rebase should reword commit 0 and pause at commit 1 (`edit`).
        run_interactive_rebase(dir.path(), &base_oid, &plan)
            .await
            .unwrap();
        assert_eq!(
            detect_repo_operation_state(dir.path()).await,
            Some(RepoOperationState::Rebase),
            "interactive rebase should pause in Rebase state at `edit` commit"
        );

        // Amend while paused and continue the rebase to completion.
        fs::write(dir.path().join("b.txt"), "two-edited\n").unwrap();
        stage_files(dir.path(), &["b.txt"]).await.unwrap();
        commit_with_options(
            dir.path(),
            Some("feat: second commit edited"),
            CommitOptions {
                amend: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        continue_repo_operation(dir.path(), RepoOperationState::Rebase)
            .await
            .unwrap();
        assert_eq!(detect_repo_operation_state(dir.path()).await, None);

        let log_out = run_git(dir.path(), &["log", "-2", "--pretty=format:%s"])
            .await
            .unwrap()
            .stdout;
        assert!(log_out.contains("feat: second commit edited"));
        assert!(log_out.contains("feat: reworded 'first' commit"));
        assert_eq!(
            fs::read_to_string(dir.path().join("b.txt")).unwrap(),
            "two-edited\n"
        );
    }

    #[tokio::test]
    async fn probe_repo_fast_init_and_clone_work_on_real_repos() {
        let root = tempdir().unwrap();
        let missing = root.path().join("does-not-exist");
        let missing_info = probe_repo_fast(&missing);
        assert!(!missing_info.exists);
        assert!(!missing_info.is_git_repo);
        assert!(missing_info.branch.is_none());

        let src = root.path().join("origin-repo");
        init_repository(&src).await.unwrap();
        run_git(&src, &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(&src, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(src.join("README.md"), "hello\n").unwrap();
        stage_files(&src, &["README.md"]).await.unwrap();
        commit(&src, "chore: init").await.unwrap();

        let src_info = probe_repo_fast(&src);
        assert!(src_info.exists && src_info.is_git_repo);
        assert!(src_info.branch.is_some());

        let cloned = root.path().join("cloned-repo");
        let src_url = src.to_string_lossy().to_string();
        clone_repository(&src_url, &cloned).await.unwrap();
        let cloned_info = probe_repo_fast(&cloned);
        assert!(cloned_info.exists && cloned_info.is_git_repo);
        assert_eq!(cloned_info.branch, src_info.branch);
    }

    #[tokio::test]
    async fn remotes_crud_and_per_remote_fetch_prune() {
        let root = tempdir().unwrap();
        let upstream = root.path().join("upstream");
        init_repository(&upstream).await.unwrap();
        run_git(&upstream, &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(&upstream, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(upstream.join("README.md"), "up\n").unwrap();
        stage_files(&upstream, &["README.md"]).await.unwrap();
        commit(&upstream, "chore: upstream init").await.unwrap();

        let local = root.path().join("local");
        init_repository(&local).await.unwrap();
        let url_a = upstream.to_string_lossy().to_string();

        add_remote(&local, "origin", &url_a).await.unwrap();
        let list = list_remotes(&local).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].0, "origin");

        fetch_remote(&local, "origin", false).await.unwrap();
        fetch_remote(&local, "origin", true).await.unwrap();

        rename_remote(&local, "origin", "upstream").await.unwrap();
        set_remote_url(&local, "upstream", &url_a).await.unwrap();
        let list2 = list_remotes(&local).await.unwrap();
        assert_eq!(list2.len(), 1);
        assert_eq!(list2[0].0, "upstream");

        remove_remote(&local, "upstream").await.unwrap();
        assert!(list_remotes(&local).await.unwrap().is_empty());
    }

    #[test]
    fn parses_submodule_status_lines() {
        let sample = concat!(
            " 1111111111111111111111111111111111111111 libs/clean (v1.2.0)\n",
            "-2222222222222222222222222222222222222222 vendor/uninit\n",
            "+3333333333333333333333333333333333333333 third_party/dirty (heads/main)\n",
            "U4444444444444444444444444444444444444444 sub/conflict\n",
        );
        let parsed = parse_submodule_status(sample);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].path, "libs/clean");
        assert_eq!(parsed[0].state, SubmoduleState::Clean);
        assert_eq!(parsed[0].describe.as_deref(), Some("v1.2.0"));
        assert_eq!(parsed[1].path, "vendor/uninit");
        assert_eq!(parsed[1].state, SubmoduleState::Uninitialized);
        assert_eq!(parsed[1].describe, None);
        assert_eq!(parsed[2].path, "third_party/dirty");
        assert_eq!(parsed[2].state, SubmoduleState::Modified);
        assert_eq!(parsed[2].short_oid, "3333333");
        assert_eq!(parsed[3].path, "sub/conflict");
        assert_eq!(parsed[3].state, SubmoduleState::Conflict);
    }

    #[tokio::test]
    async fn reads_commit_template_and_captures_detailed_commit_output() {
        assert_eq!(
            parse_commit_template_text("# Header comment\n\nfeat(scope): \n  # indented\nBody"),
            Some("feat(scope): \nBody".to_string())
        );
        assert_eq!(
            parse_commit_template_text("# only comments\n  # more"),
            None
        );

        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        // Fallback to `.gitmessage` when `commit.template` is unset.
        fs::write(
            dir.path().join(".gitmessage"),
            "# Default template\nchore: summary\n",
        )
        .unwrap();
        assert_eq!(
            read_commit_template(dir.path()).await,
            Some("chore: summary".to_string())
        );

        // Explicit `commit.template` takes precedence over `.gitmessage`.
        fs::write(
            dir.path().join("custom.tpl"),
            "# Custom\nfeat(ui): template title\n",
        )
        .unwrap();
        run_git(dir.path(), &["config", "commit.template", "custom.tpl"])
            .await
            .unwrap();
        assert_eq!(
            read_commit_template(dir.path()).await,
            Some("feat(ui): template title".to_string())
        );

        // Detailed commit output succeeds on staged file and captures output on failure.
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        stage_files(dir.path(), &["a.txt"]).await.unwrap();
        let ok = commit_with_options_detailed(
            dir.path(),
            Some("feat: initial"),
            CommitOptions::default(),
        )
        .await
        .unwrap();
        assert!(ok.success);
        assert!(!ok.combined.is_empty());

        // Nothing staged -> git commit exits non-zero, returning detailed output instead of losing stdout/stderr.
        let fail =
            commit_with_options_detailed(dir.path(), Some("feat: empty"), CommitOptions::default())
                .await
                .unwrap();
        assert!(!fail.success);
        assert!(!fail.combined.is_empty());
    }

    #[tokio::test]
    async fn multi_commit_compare_cherry_pick_squash_and_drop() {
        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("base.txt"), "base\n").unwrap();
        stage_files(dir.path(), &["base.txt"]).await.unwrap();
        commit(dir.path(), "chore: base").await.unwrap();
        let base_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        fs::write(dir.path().join("f1.txt"), "one\n").unwrap();
        stage_files(dir.path(), &["f1.txt"]).await.unwrap();
        commit(dir.path(), "feat: one").await.unwrap();
        let c1 = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        fs::write(dir.path().join("f2.txt"), "two\n").unwrap();
        stage_files(dir.path(), &["f2.txt"]).await.unwrap();
        commit(dir.path(), "feat: two").await.unwrap();
        let c2 = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        fs::write(dir.path().join("f3.txt"), "three\n").unwrap();
        stage_files(dir.path(), &["f3.txt"]).await.unwrap();
        commit(dir.path(), "feat: three").await.unwrap();
        let c3 = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        // Arbitrary two-commit compare: base..c3 lists f1, f2, f3.
        let diff_files = diff_names_between_revs(dir.path(), &base_oid, &c3)
            .await
            .unwrap();
        let paths: Vec<&str> = diff_files.iter().map(|(_, p)| p.as_str()).collect();
        assert!(paths.contains(&"f1.txt"));
        assert!(paths.contains(&"f2.txt"));
        assert!(paths.contains(&"f3.txt"));

        // Batch squash c1 + c2 into one commit.
        batch_squash_commits(dir.path(), &c1, &[c1.clone(), c2.clone()])
            .await
            .unwrap();
        let count_after_squash: usize = run_git(dir.path(), &["rev-list", "--count", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .parse()
            .unwrap();
        assert_eq!(count_after_squash, 3); // base + squashed(c1+c2) + c3

        // Batch drop the top two commits.
        let top_two: Vec<String> = run_git(dir.path(), &["log", "-2", "--pretty=format:%H"])
            .await
            .unwrap()
            .stdout
            .lines()
            .map(|s| s.trim().to_string())
            .collect();
        assert_eq!(top_two.len(), 2);
        batch_drop_commits(dir.path(), &top_two[1], &top_two)
            .await
            .unwrap();
        let head_after_drop = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        assert_eq!(head_after_drop, base_oid);

        // Batch cherry-pick c1 + c2 onto base_oid.
        cherry_pick_commits(dir.path(), &[c1, c2]).await.unwrap();
        assert!(dir.path().join("f1.txt").exists());
        assert!(dir.path().join("f2.txt").exists());
    }

    #[tokio::test]
    async fn commit_with_options_applies_custom_author() {
        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Default"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "default@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("note.txt"), "hello\n").unwrap();
        stage_files(dir.path(), &["note.txt"]).await.unwrap();
        let res = commit_with_options_detailed(
            dir.path(),
            Some("feat: custom author"),
            CommitOptions {
                author: Some("Jane Doe <jane@example.com>".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(res.success, "commit failed: {}", res.combined);
        let author = run_git(dir.path(), &["log", "-1", "--pretty=%an <%ae>"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        assert_eq!(author, "Jane Doe <jane@example.com>");
    }

    #[tokio::test]
    async fn scan_staged_todos_detects_added_lines_only_and_ignores_removed() {
        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(
            dir.path().join("main.rs"),
            "fn main() {\n    // TODO old\n    println!(\"ok\");\n}\n",
        )
        .unwrap();
        stage_files(dir.path(), &["main.rs"]).await.unwrap();
        commit(dir.path(), "init").await.unwrap();

        fs::write(
            dir.path().join("main.rs"),
            "fn main() {\n    // TODO new item\n    println!(\"ok\");\n    // fixme later\n}\n",
        )
        .unwrap();
        stage_files(dir.path(), &["main.rs"]).await.unwrap();

        let matches = scan_staged_todos(dir.path()).await.unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].path, "main.rs");
        assert_eq!(matches[0].line, 2);
        assert!(matches[0].snippet.contains("TODO new item"));
        assert_eq!(matches[1].path, "main.rs");
        assert_eq!(matches[1].line, 4);
        assert!(matches[1].snippet.contains("fixme later"));
    }

    #[tokio::test]
    async fn rollback_entries_handles_tracked_staged_added_and_untracked_safely() {
        // 1. Unborn HEAD: rollback UnstageAdded must unstage without deleting or failing on missing HEAD.
        let unborn = tempfile::tempdir().unwrap();
        init_repository(unborn.path()).await.unwrap();
        fs::write(unborn.path().join("fresh.txt"), "brand new\n").unwrap();
        stage_files(unborn.path(), &["fresh.txt"]).await.unwrap();
        let unborn_sum = rollback_entries(
            unborn.path(),
            &[RollbackTarget {
                path: "fresh.txt".to_string(),
                original_path: None,
                kind: RollbackKind::UnstageAdded,
            }],
        )
        .await
        .unwrap();
        assert_eq!(unborn_sum.unstaged, 1);
        assert_eq!(
            fs::read_to_string(unborn.path().join("fresh.txt")).unwrap(),
            "brand new\n"
        );

        // 2. Normal repo with HEAD: MM + M_ tracked, A_ newly staged, and untracked delete + path traversal guard.
        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("tracked.txt"), "orig\n").unwrap();
        stage_files(dir.path(), &["tracked.txt"]).await.unwrap();
        commit(dir.path(), "init").await.unwrap();

        // Create MM staged+unstaged modification on tracked.txt
        fs::write(dir.path().join("tracked.txt"), "staged\n").unwrap();
        stage_files(dir.path(), &["tracked.txt"]).await.unwrap();
        fs::write(dir.path().join("tracked.txt"), "unstaged\n").unwrap();

        // Create newly staged file added.txt (A )
        fs::write(dir.path().join("added.txt"), "keep me\n").unwrap();
        stage_files(dir.path(), &["added.txt"]).await.unwrap();

        // Create untracked file trash.txt
        fs::write(dir.path().join("trash.txt"), "bye\n").unwrap();

        let summary = rollback_entries(
            dir.path(),
            &[
                RollbackTarget {
                    path: "tracked.txt".to_string(),
                    original_path: None,
                    kind: RollbackKind::TrackedToHead,
                },
                RollbackTarget {
                    path: "added.txt".to_string(),
                    original_path: None,
                    kind: RollbackKind::UnstageAdded,
                },
                RollbackTarget {
                    path: "trash.txt".to_string(),
                    original_path: None,
                    kind: RollbackKind::DeleteUntracked,
                },
            ],
        )
        .await
        .unwrap();
        assert_eq!(summary.reverted, 1);
        assert_eq!(summary.unstaged, 1);
        assert_eq!(summary.deleted, 1);
        assert_eq!(
            fs::read_to_string(dir.path().join("tracked.txt"))
                .unwrap()
                .trim(),
            "orig"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("added.txt"))
                .unwrap()
                .trim(),
            "keep me"
        );
        assert!(!dir.path().join("trash.txt").exists());

        // Path traversal guard for DeleteUntracked
        let err = rollback_entries(
            dir.path(),
            &[RollbackTarget {
                path: "../escape.txt".to_string(),
                original_path: None,
                kind: RollbackKind::DeleteUntracked,
            }],
        )
        .await;
        assert!(err.is_err());
    }

    #[tokio::test]
    async fn rollback_entries_rejects_rooted_prefix_and_reverts_staged_rename() {
        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("old.rs"), "fn old() {}\n").unwrap();
        stage_files(dir.path(), &["old.rs"]).await.unwrap();
        commit(dir.path(), "init").await.unwrap();

        // Staged rename: old.rs -> new.rs
        run_git(dir.path(), &["mv", "old.rs", "new.rs"])
            .await
            .unwrap();
        let rename_sum = rollback_entries(
            dir.path(),
            &[RollbackTarget {
                path: "new.rs".to_string(),
                original_path: Some("old.rs".to_string()),
                kind: RollbackKind::RevertRename,
            }],
        )
        .await
        .unwrap();
        assert_eq!(rename_sum.reverted, 1);
        assert!(dir.path().join("old.rs").exists());
        assert!(!dir.path().join("new.rs").exists());

        // Reject rooted and Windows drive-prefix paths in DeleteUntracked
        for bad in ["/escape.txt", "\\escape.txt", "C:escape.txt", ""] {
            let err = rollback_entries(
                dir.path(),
                &[RollbackTarget {
                    path: bad.to_string(),
                    original_path: None,
                    kind: RollbackKind::DeleteUntracked,
                }],
            )
            .await;
            assert!(err.is_err(), "expected error for unsafe path: {bad:?}");
        }
    }

    #[tokio::test]
    async fn commit_selected_paths_commits_only_checked_files_and_supports_unborn_and_amend() {
        // 1. Unborn HEAD (initial commit): commit only the checked untracked file.
        let unborn = tempfile::tempdir().unwrap();
        init_repository(unborn.path()).await.unwrap();
        run_git(unborn.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(unborn.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(unborn.path().join("init_keep.txt"), "hello\n").unwrap();
        fs::write(unborn.path().join("init_skip.txt"), "skip\n").unwrap();
        let res = commit_selected_paths_detailed(
            unborn.path(),
            Some("chore: initial selected"),
            &["init_keep.txt".to_string()],
            &["init_keep.txt".to_string()],
            CommitOptions::default(),
        )
        .await
        .unwrap();
        assert!(res.success, "unborn commit failed: {}", res.combined);
        let init_files = run_git(unborn.path(), &["show", "--name-only", "--pretty="])
            .await
            .unwrap()
            .stdout;
        assert!(init_files.contains("init_keep.txt"));
        assert!(!init_files.contains("init_skip.txt"));

        // 2. Normal repo: modified checked + modified unchecked + untracked checked + untracked unchecked
        //    + externally staged unchecked + deleted checked.
        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        for (name, body) in [
            ("mod_chk.rs", "v1\n"),
            ("mod_skip.rs", "v1\n"),
            ("ext_staged_skip.rs", "v1\n"),
            ("del_chk.rs", "gone\n"),
        ] {
            fs::write(dir.path().join(name), body).unwrap();
        }
        stage_files(
            dir.path(),
            &[
                "mod_chk.rs",
                "mod_skip.rs",
                "ext_staged_skip.rs",
                "del_chk.rs",
            ],
        )
        .await
        .unwrap();
        commit(dir.path(), "base").await.unwrap();

        fs::write(dir.path().join("mod_chk.rs"), "v2\n").unwrap();
        fs::write(dir.path().join("mod_skip.rs"), "v2\n").unwrap();
        fs::write(dir.path().join("ext_staged_skip.rs"), "v2\n").unwrap();
        stage_files(dir.path(), &["ext_staged_skip.rs"])
            .await
            .unwrap();
        fs::remove_file(dir.path().join("del_chk.rs")).unwrap();
        fs::write(dir.path().join("untracked_chk.md"), "# Checked\n").unwrap();
        fs::write(dir.path().join("untracked_skip.md"), "# Skip\n").unwrap();

        let sel = vec![
            "mod_chk.rs".to_string(),
            "del_chk.rs".to_string(),
            "untracked_chk.md".to_string(),
        ];
        let untracked_sel = vec!["untracked_chk.md".to_string()];
        let out = commit_selected_paths_detailed(
            dir.path(),
            Some("feat: partial commit"),
            &sel,
            &untracked_sel,
            CommitOptions::default(),
        )
        .await
        .unwrap();
        assert!(out.success, "partial commit failed: {}", out.combined);

        let committed_files = run_git(dir.path(), &["show", "--name-only", "--pretty="])
            .await
            .unwrap()
            .stdout;
        assert!(committed_files.contains("mod_chk.rs"));
        assert!(committed_files.contains("del_chk.rs"));
        assert!(committed_files.contains("untracked_chk.md"));
        assert!(!committed_files.contains("mod_skip.rs"));
        assert!(!committed_files.contains("ext_staged_skip.rs"));
        assert!(!committed_files.contains("untracked_skip.md"));

        // 3. Message-only Amend with 0 checked files must amend message without committing ext_staged_skip.rs.
        let amend_out = commit_selected_paths_detailed(
            dir.path(),
            Some("feat: amended message only"),
            &[],
            &[],
            CommitOptions {
                amend: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(amend_out.success, "amend failed: {}", amend_out.combined);
        let head_msg = read_head_commit_message(dir.path()).await.unwrap();
        assert_eq!(head_msg, "feat: amended message only");
        let amended_files = run_git(dir.path(), &["show", "--name-only", "--pretty="])
            .await
            .unwrap()
            .stdout;
        assert!(!amended_files.contains("ext_staged_skip.rs"));
    }

    #[tokio::test]
    async fn scan_paths_todos_detects_todos_in_unstaged_modified_and_untracked_files() {
        let dir = tempfile::tempdir().unwrap();
        init_repository(dir.path()).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(dir.path().join("a.rs"), "fn a() {}\n").unwrap();
        stage_files(dir.path(), &["a.rs"]).await.unwrap();
        commit(dir.path(), "init").await.unwrap();

        fs::write(
            dir.path().join("a.rs"),
            "fn a() {\n    // TODO unstaged\n}\n",
        )
        .unwrap();
        fs::write(dir.path().join("new.rs"), "// FIXME brand new\n").unwrap();

        let matches = scan_paths_todos(dir.path(), &["a.rs".to_string()], &["new.rs".to_string()])
            .await
            .unwrap();
        assert_eq!(matches.len(), 2);
        assert!(
            matches
                .iter()
                .any(|m| m.path == "a.rs" && m.snippet.contains("TODO unstaged"))
        );
        assert!(
            matches
                .iter()
                .any(|m| m.path == "new.rs" && m.snippet.contains("FIXME brand new"))
        );
    }

    #[tokio::test]
    async fn fetch_remote_fetches_remote_tags_and_lists_them() {
        let dir = tempdir().unwrap();
        let remote_bare = dir.path().join("remote.git");
        let producer = dir.path().join("producer");
        let consumer = dir.path().join("consumer");
        run_git(
            dir.path(),
            &[
                "init",
                "--bare",
                "-b",
                "main",
                remote_bare.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();

        run_git(
            dir.path(),
            &[
                "clone",
                remote_bare.to_str().unwrap(),
                producer.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();
        run_git(&producer, &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(&producer, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        run_git(&producer, &["checkout", "-b", "main"])
            .await
            .unwrap();
        fs::write(producer.join("a.txt"), "v1\n").unwrap();
        run_git(&producer, &["add", "a.txt"]).await.unwrap();
        run_git(&producer, &["commit", "-m", "initial"])
            .await
            .unwrap();
        run_git(&producer, &["push", "-u", "origin", "main"])
            .await
            .unwrap();

        run_git(
            dir.path(),
            &[
                "clone",
                remote_bare.to_str().unwrap(),
                consumer.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();
        assert!(list_tags(&consumer).await.unwrap().is_empty());

        // Create and push a tag on remote after consumer already cloned (no new commits).
        run_git(&producer, &["tag", "v1.0.0"]).await.unwrap();
        run_git(&producer, &["push", "origin", "v1.0.0"])
            .await
            .unwrap();

        fetch_remote(&consumer, "origin", true).await.unwrap();
        let tags = list_tags(&consumer).await.unwrap();
        assert_eq!(tags, vec!["v1.0.0".to_string()]);
    }

    #[tokio::test]
    async fn update_local_branch_fast_forwards_without_switching_head_and_rejects_diverged() {
        let dir = tempdir().unwrap();
        let remote_bare = dir.path().join("remote.git");
        let producer = dir.path().join("producer");
        let consumer = dir.path().join("consumer");
        run_git(
            dir.path(),
            &[
                "init",
                "--bare",
                "-b",
                "main",
                remote_bare.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();

        run_git(
            dir.path(),
            &[
                "clone",
                remote_bare.to_str().unwrap(),
                producer.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();
        run_git(&producer, &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(&producer, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        run_git(&producer, &["checkout", "-b", "main"])
            .await
            .unwrap();
        fs::write(producer.join("a.txt"), "v1\n").unwrap();
        run_git(&producer, &["add", "a.txt"]).await.unwrap();
        run_git(&producer, &["commit", "-m", "init"]).await.unwrap();
        run_git(&producer, &["push", "-u", "origin", "main"])
            .await
            .unwrap();
        run_git(&producer, &["checkout", "-b", "release"])
            .await
            .unwrap();
        run_git(&producer, &["push", "-u", "origin", "release"])
            .await
            .unwrap();

        run_git(
            dir.path(),
            &[
                "clone",
                remote_bare.to_str().unwrap(),
                consumer.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();
        run_git(&consumer, &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(&consumer, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        // Consumer checks out `release` while `main` stays non-current.
        run_git(&consumer, &["checkout", "-b", "release", "origin/release"])
            .await
            .unwrap();
        // Also add a tag named `main` to verify ambiguous refnames don't break non-current update!
        run_git(&consumer, &["tag", "main"]).await.unwrap();

        // Advance `main` on remote via producer.
        run_git(&producer, &["checkout", "main"]).await.unwrap();
        fs::write(producer.join("a.txt"), "v2\n").unwrap();
        run_git(&producer, &["add", "a.txt"]).await.unwrap();
        run_git(&producer, &["commit", "-m", "upstream update"])
            .await
            .unwrap();
        run_git(&producer, &["push", "origin", "main"])
            .await
            .unwrap();
        let remote_tip = run_git(&producer, &["rev-parse", "refs/heads/main"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        // 1. Update non-current `main` without switching away from `release`.
        let msg = update_local_branch(&consumer, "main", Some("origin/main"), Some("origin"))
            .await
            .unwrap();
        assert!(msg.contains("Updated 'main'"));

        let head_branch = run_git(&consumer, &["symbolic-ref", "--short", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        assert_eq!(head_branch, "release", "HEAD must remain on release");

        let local_main = run_git(&consumer, &["rev-parse", "refs/heads/main"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        let remote_main = run_git(&consumer, &["rev-parse", "refs/remotes/origin/main"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        assert_eq!(local_main, remote_tip);
        assert_eq!(remote_main, remote_tip);

        // 2. Updating again when already up to date succeeds cleanly.
        let up_to_date =
            update_local_branch(&consumer, "main", Some("origin/main"), Some("origin"))
                .await
                .unwrap();
        assert!(up_to_date.contains("already up to date"));

        // 3. Local ahead of remote also reports already up to date (no spurious non-ff error).
        run_git(&consumer, &["checkout", "main"]).await.unwrap();
        fs::write(consumer.join("local.txt"), "local\n").unwrap();
        run_git(&consumer, &["add", "local.txt"]).await.unwrap();
        run_git(&consumer, &["commit", "-m", "local ahead"])
            .await
            .unwrap();
        run_git(&consumer, &["checkout", "release"]).await.unwrap();
        let ahead_msg = update_local_branch(&consumer, "main", Some("origin/main"), Some("origin"))
            .await
            .unwrap();
        assert!(ahead_msg.contains("already up to date"));

        // 4. Truly diverged branch fails cleanly with actionable error and preserves local commit.
        fs::write(producer.join("remote.txt"), "remote\n").unwrap();
        run_git(&producer, &["add", "remote.txt"]).await.unwrap();
        run_git(&producer, &["commit", "-m", "remote diverge"])
            .await
            .unwrap();
        run_git(&producer, &["push", "origin", "main"])
            .await
            .unwrap();

        let err = update_local_branch(&consumer, "main", Some("origin/main"), Some("origin"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("diverged"));
    }

    #[tokio::test]
    async fn create_branch_from_different_remote_avoids_tracking_and_supports_set_unset_upstream() {
        let dir = tempdir().expect("tempdir");
        let bare = dir.path().join("remote.git");
        let work = dir.path().join("work");
        fs::create_dir_all(&bare).unwrap();
        run_git(&bare, &["init", "--bare", "-b", "release"])
            .await
            .unwrap();
        run_git(
            dir.path(),
            &["clone", bare.to_str().unwrap(), work.to_str().unwrap()],
        )
        .await
        .unwrap();
        run_git(&work, &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(&work, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(work.join("a.txt"), "v1\n").unwrap();
        run_git(&work, &["add", "a.txt"]).await.unwrap();
        run_git(&work, &["commit", "-m", "initial"]).await.unwrap();
        run_git(&work, &["push", "-u", "origin", "release"])
            .await
            .unwrap();

        // Creating a differently named feature branch from `origin/release` must NOT auto-track `origin/release`.
        create_branch_with_options(
            &work,
            "feature/privacy-release",
            Some("origin/release"),
            true,
            false,
        )
        .await
        .unwrap();
        let pool = crate::pool::GitReadPool::default();
        let branches = pool.list_branches(&work).await.unwrap();
        let feat = branches
            .iter()
            .find(|b| !b.is_remote && b.name == "feature/privacy-release")
            .expect("feature branch present");
        assert_eq!(feat.upstream, None);

        // Explicitly setting upstream tracks `origin/release`, and unsetting clears it.
        set_branch_upstream(&work, "feature/privacy-release", "origin/release")
            .await
            .unwrap();
        let branches = pool.list_branches(&work).await.unwrap();
        let feat = branches
            .iter()
            .find(|b| !b.is_remote && b.name == "feature/privacy-release")
            .unwrap();
        assert_eq!(feat.upstream.as_deref(), Some("origin/release"));

        unset_branch_upstream(&work, "feature/privacy-release")
            .await
            .unwrap();
        let branches = pool.list_branches(&work).await.unwrap();
        let feat = branches
            .iter()
            .find(|b| !b.is_remote && b.name == "feature/privacy-release")
            .unwrap();
        assert_eq!(feat.upstream, None);
    }
}
