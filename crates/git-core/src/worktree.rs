// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::cli::run_git;
use crate::ops::ConfirmationToken;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head_oid: String,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_locked: bool,
    pub lock_reason: Option<String>,
    pub is_prunable: bool,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRemovalGuard {
    pub dirty_files: usize,
    pub is_locked: bool,
    pub lock_reason: Option<String>,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalLauncher {
    VsCode,
    Cursor,
    Zed,
    IntelliJ,
    SystemTerminal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    pub program: &'static str,
    pub args: Vec<String>,
}

/// Build an OS-appropriate external editor or terminal launch command for a worktree.
pub fn build_launcher_command(launcher: ExternalLauncher, worktree_path: &Path) -> LaunchCommand {
    let p = worktree_path.to_string_lossy().into_owned();
    match launcher {
        ExternalLauncher::VsCode => LaunchCommand {
            program: "code",
            args: vec![p],
        },
        ExternalLauncher::Cursor => LaunchCommand {
            program: "cursor",
            args: vec![p],
        },
        ExternalLauncher::Zed => LaunchCommand {
            program: "zed",
            args: vec![p],
        },
        ExternalLauncher::IntelliJ => LaunchCommand {
            program: "idea",
            args: vec![p],
        },
        ExternalLauncher::SystemTerminal => {
            #[cfg(target_os = "windows")]
            {
                LaunchCommand {
                    program: "wt",
                    args: vec!["-d".to_string(), p],
                }
            }
            #[cfg(target_os = "macos")]
            {
                LaunchCommand {
                    program: "open",
                    args: vec!["-a".to_string(), "Terminal".to_string(), p],
                }
            }
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            {
                LaunchCommand {
                    program: "sh",
                    args: vec!["-c".to_string(), format!("cd \"{p}\" && exec $SHELL")],
                }
            }
        }
    }
}

/// Parse `git worktree list --porcelain` output into structured `WorktreeInfo` records.
pub fn parse_porcelain_worktrees(output: &str) -> Vec<WorktreeInfo> {
    let mut items = Vec::new();
    let mut current: Option<WorktreeInfo> = None;

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("worktree ") {
            if let Some(prev) = current.take() {
                items.push(prev);
            }
            current = Some(WorktreeInfo {
                path: PathBuf::from(rest.trim()),
                head_oid: String::new(),
                branch: None,
                is_main: items.is_empty(),
                is_locked: false,
                lock_reason: None,
                is_prunable: false,
                dirty_count: 0,
                ahead: 0,
                behind: 0,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(oid) = line.strip_prefix("HEAD ") {
                wt.head_oid = oid.trim().to_string();
            } else if let Some(branch_ref) = line.strip_prefix("branch ") {
                wt.branch = Some(
                    branch_ref
                        .trim()
                        .strip_prefix("refs/heads/")
                        .unwrap_or(branch_ref.trim())
                        .to_string(),
                );
            } else if line == "locked" {
                wt.is_locked = true;
            } else if let Some(reason) = line.strip_prefix("locked ") {
                wt.is_locked = true;
                wt.lock_reason = Some(reason.trim().to_string());
            } else if line.starts_with("prunable") {
                wt.is_prunable = true;
            }
        }
    }

    if let Some(last) = current {
        items.push(last);
    }
    items
}

/// Expand a configurable worktree path template like `../<repo>-worktrees/<branch>`.
pub fn resolve_worktree_path(repo_root: &Path, template: &str, branch: &str) -> PathBuf {
    let repo_name = repo_root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("repo");
    let safe_branch = branch.replace('/', "-");
    let rendered = template
        .replace("<repo>", repo_name)
        .replace("<branch>", &safe_branch);
    repo_root.join(rendered)
}

/// Find if a branch is already checked out in another worktree for smart jump.
pub fn find_branch_occupant<'a>(
    worktrees: &'a [WorktreeInfo],
    branch: &str,
) -> Option<&'a WorktreeInfo> {
    worktrees
        .iter()
        .find(|wt| wt.branch.as_deref() == Some(branch))
}

/// Create a linked worktree from an existing ref, optionally creating a new branch (`-b`).
pub async fn add_worktree(
    repo: &Path,
    target_path: &Path,
    start_point: &str,
    new_branch: Option<&str>,
) -> Result<()> {
    let target = target_path.to_string_lossy();
    let out = match new_branch {
        Some(branch) => {
            if crate::ops::is_matching_remote_branch(repo, start_point, branch).await {
                run_git(
                    repo,
                    &[
                        "worktree",
                        "add",
                        "-b",
                        branch,
                        target.as_ref(),
                        start_point,
                    ],
                )
                .await?
            } else {
                run_git(
                    repo,
                    &[
                        "worktree",
                        "add",
                        "--no-track",
                        "-b",
                        branch,
                        target.as_ref(),
                        start_point,
                    ],
                )
                .await?
            }
        }
        None => run_git(repo, &["worktree", "add", target.as_ref(), start_point]).await?,
    };
    if !out.success() {
        bail!("git worktree add failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Lock a worktree with an optional reason so `prune` and accidental deletion skip it.
pub async fn lock_worktree(repo: &Path, path: &Path, reason: Option<&str>) -> Result<()> {
    let p = path.to_string_lossy();
    let out = match reason {
        Some(r) if !r.trim().is_empty() => {
            run_git(
                repo,
                &["worktree", "lock", "--reason", r.trim(), p.as_ref()],
            )
            .await?
        }
        _ => run_git(repo, &["worktree", "lock", p.as_ref()]).await?,
    };
    if !out.success() {
        bail!("git worktree lock failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn unlock_worktree(repo: &Path, path: &Path) -> Result<()> {
    let p = path.to_string_lossy();
    let out = run_git(repo, &["worktree", "unlock", p.as_ref()]).await?;
    if !out.success() {
        bail!("git worktree unlock failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn move_worktree(repo: &Path, old_path: &Path, new_path: &Path) -> Result<()> {
    let old_s = old_path.to_string_lossy();
    let new_s = new_path.to_string_lossy();
    let out = run_git(repo, &["worktree", "move", old_s.as_ref(), new_s.as_ref()]).await?;
    if !out.success() {
        bail!("git worktree move failed: {}", out.stderr.trim());
    }
    Ok(())
}

pub async fn prune_worktrees(repo: &Path, dry_run: bool) -> Result<String> {
    let out = if dry_run {
        run_git(repo, &["worktree", "prune", "--dry-run", "--verbose"]).await?
    } else {
        run_git(repo, &["worktree", "prune", "--verbose"]).await?
    };
    if !out.success() {
        bail!("git worktree prune failed: {}", out.stderr.trim());
    }
    Ok(out.stdout)
}

/// Evaluate Dirty Guard before removing a worktree (checks uncommitted files and lock state).
pub async fn check_worktree_dirty_guard(wt: &WorktreeInfo) -> Result<WorktreeRemovalGuard> {
    let dirty_files = if wt.path.exists() {
        let out = run_git(&wt.path, &["status", "--porcelain=v1", "-uall"]).await?;
        if out.success() {
            out.stdout.lines().filter(|l| !l.trim().is_empty()).count()
        } else {
            0
        }
    } else {
        0
    };
    Ok(WorktreeRemovalGuard {
        dirty_files,
        is_locked: wt.is_locked,
        lock_reason: wt.lock_reason.clone(),
        requires_confirmation: dirty_files > 0 || wt.is_locked,
    })
}

/// Remove a linked worktree; requires `ConfirmationToken` when forcing removal.
pub async fn remove_worktree(
    repo: &Path,
    path: &Path,
    force_confirmation: Option<ConfirmationToken>,
) -> Result<()> {
    let p = path.to_string_lossy();
    let out = if force_confirmation.is_some() {
        run_git(repo, &["worktree", "remove", "--force", p.as_ref()]).await?
    } else {
        run_git(repo, &["worktree", "remove", p.as_ref()]).await?
    };
    if !out.success() {
        bail!("git worktree remove failed: {}", out.stderr.trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn parses_porcelain_and_finds_branch_occupant() {
        let raw = "\
worktree E:/code/graft
HEAD 1111111
branch refs/heads/main

worktree E:/code/graft-worktrees/feat-ui
HEAD 2222222
branch refs/heads/feat/ui
locked agent running
";
        let wts = parse_porcelain_worktrees(raw);
        assert_eq!(wts.len(), 2);
        assert!(wts[0].is_main);
        assert!(!wts[1].is_main);
        assert!(wts[1].is_locked);
        assert_eq!(wts[1].lock_reason.as_deref(), Some("agent running"));

        let occ = find_branch_occupant(&wts, "feat/ui").expect("occupant");
        assert_eq!(occ.path, PathBuf::from("E:/code/graft-worktrees/feat-ui"));
    }

    #[test]
    fn expands_worktree_path_template() {
        let p = resolve_worktree_path(
            Path::new("E:/code/graft"),
            "../<repo>-worktrees/<branch>",
            "feat/worktree",
        );
        assert!(p.ends_with("graft-worktrees/feat-worktree"));
    }

    #[test]
    fn builds_external_launcher_commands() {
        let cmd = build_launcher_command(ExternalLauncher::VsCode, Path::new("E:/repo"));
        assert_eq!(cmd.program, "code");
        assert_eq!(cmd.args, vec!["E:/repo"]);
    }

    #[tokio::test]
    async fn full_worktree_lifecycle_on_real_repo() {
        let dir = tempdir().expect("tempdir");
        let repo = dir.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "-b", "main"]).await.unwrap();
        run_git(&repo, &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(&repo, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(repo.join("README.md"), "# Graft\n").unwrap();
        run_git(&repo, &["add", "README.md"]).await.unwrap();
        run_git(&repo, &["commit", "-m", "init"]).await.unwrap();

        let wt_path = dir.path().join("wt-feat");
        add_worktree(&repo, &wt_path, "HEAD", Some("feat/lifecycle"))
            .await
            .unwrap();
        assert!(wt_path.exists());

        lock_worktree(&repo, &wt_path, Some("agent active"))
            .await
            .unwrap();
        let list = run_git(&repo, &["worktree", "list", "--porcelain"])
            .await
            .unwrap();
        let wts = parse_porcelain_worktrees(&list.stdout);
        let feat_wt = wts
            .iter()
            .find(|w| w.branch.as_deref() == Some("feat/lifecycle"))
            .unwrap();
        assert!(feat_wt.is_locked);
        assert_eq!(feat_wt.lock_reason.as_deref(), Some("agent active"));

        // Dirty Guard detects uncommitted change.
        fs::write(wt_path.join("wip.txt"), "dirty").unwrap();
        let guard = check_worktree_dirty_guard(feat_wt).await.unwrap();
        assert_eq!(guard.dirty_files, 1);
        assert!(guard.requires_confirmation);

        unlock_worktree(&repo, &wt_path).await.unwrap();
        remove_worktree(
            &repo,
            &wt_path,
            Some(ConfirmationToken::confirmed_by_user()),
        )
        .await
        .unwrap();
        let _ = prune_worktrees(&repo, false).await.unwrap();
        assert!(!wt_path.exists());
    }
}
