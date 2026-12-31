// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::cli::{run_git, run_git_bytes, run_git_with_stdin, spawn_git_stdout};
use crate::dag::CommitNode;
use crate::worktree::{WorktreeInfo, parse_porcelain_worktrees};
use anyhow::{Result, bail};
use graft_diff_engine::{DiffHunk, DiffLineKind, DiffOptions, parse_unified_diff};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::{Semaphore, mpsc};

/// Hard upper bound on concurrent read-only Git worker tasks to cap CPU/RSS usage.
pub const MAX_GIT_READ_WORKERS: usize = 4;

/// Default chunk size for streaming incremental `git log` reads.
pub const COMMIT_LOG_STREAM_CHUNK_SIZE: usize = 200;

/// Files strictly larger than 2 MiB on either side bypass full-blob loading and use streaming `git diff -U3`.
pub const LARGE_DIFF_THRESHOLD: u64 = 2 * 1024 * 1024;
/// Maximum raw unified diff bytes buffered from streaming `git diff -U3`.
pub const MAX_LARGE_DIFF_BYTES: usize = 4 * 1024 * 1024;
/// Maximum parsed diff lines buffered from streaming `git diff -U3` (aligned with UI `MAX_DIFF_LINES`).
pub const MAX_LARGE_DIFF_LINES: usize = 2_000;

/// Result of a size-aware diff load: small pairs load full blobs for complete syntax/edit context;
/// large pairs (`> 2 MiB`) stream bounded unified hunks directly from `git diff -U3`.
#[derive(Debug, Clone)]
pub enum DiffLoadOutcome {
    FullPair {
        old_bytes: Vec<u8>,
        new_bytes: Vec<u8>,
    },
    StreamingLarge {
        hunks: Vec<DiffHunk>,
        old_bytes: u64,
        new_bytes: u64,
        truncated: bool,
    },
    Binary {
        old_bytes: u64,
        new_bytes: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BranchInfo {
    pub name: String,
    pub short_oid: String,
    pub is_remote: bool,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Conflicted,
    Ignored,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileStatusEntry {
    pub path: String,
    pub original_path: Option<String>,
    pub staged: Option<ChangeKind>,
    pub unstaged: Option<ChangeKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitFileChange {
    pub status: ChangeKind,
    pub path: String,
    pub original_path: Option<String>,
}

/// Per-parent changed files for a merge commit (`git diff-tree <parent> <merge>`),
/// matching IntelliJ IDEA's `Changes to <parent_short_oid> <parent_summary>` sections.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MergeParentChanges {
    pub parent_oid: String,
    pub parent_summary: String,
    pub files: Vec<CommitFileChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitDetails {
    pub oid: String,
    pub parents: Vec<String>,
    pub author: String,
    pub timestamp: i64,
    pub summary: String,
    pub body: String,
    pub files: Vec<CommitFileChange>,
    #[serde(default)]
    pub merge_conflicts: Vec<CommitFileChange>,
    #[serde(default)]
    pub merge_parents: Vec<MergeParentChanges>,
}

/// Bounded async read-only Git pool (`<= 4` concurrent subprocesses).
#[derive(Debug, Clone)]
pub struct GitReadPool {
    semaphore: Arc<Semaphore>,
    max_workers: usize,
}

impl Default for GitReadPool {
    fn default() -> Self {
        Self::new(MAX_GIT_READ_WORKERS)
    }
}

impl GitReadPool {
    pub fn new(requested_workers: usize) -> Self {
        let max_workers = requested_workers.clamp(1, MAX_GIT_READ_WORKERS);
        Self {
            semaphore: Arc::new(Semaphore::new(max_workers)),
            max_workers,
        }
    }

    pub fn max_workers(&self) -> usize {
        self.max_workers
    }

    /// Load a paginated slice of commit history using ASCII unit/record separators.
    pub async fn load_commit_log(
        &self,
        repo: &Path,
        skip: usize,
        limit: usize,
    ) -> Result<Vec<CommitNode>> {
        let _permit = self.semaphore.acquire().await?;
        let skip_arg = format!("--skip={skip}");
        let limit_arg = format!("-n{limit}");
        let out = run_git(
            repo,
            &[
                "log",
                "--all",
                "--topo-order",
                "--format=%H%x1f%P%x1f%s%x1f%an%x1f%ct%x1e",
                &skip_arg,
                &limit_arg,
            ],
        )
        .await?;
        if !out.success() {
            // Empty repositories return exit 128 ("does not have any commits yet").
            if out.stderr.contains("does not have any commits yet") {
                return Ok(Vec::new());
            }
            bail!("git log failed: {}", out.stderr.trim());
        }
        Ok(parse_commit_log(&out.stdout))
    }

    /// Load commit history reachable from a specific ref/branch (e.g. when filtering
    /// Git Log by a branch whose tip is older than the initial `--all` window).
    pub async fn load_commit_log_for_rev(
        &self,
        repo: &Path,
        rev: &str,
        limit: usize,
    ) -> Result<Vec<CommitNode>> {
        let _permit = self.semaphore.acquire().await?;
        let limit_arg = format!("-n{limit}");
        let out = run_git(
            repo,
            &[
                "log",
                rev,
                "--topo-order",
                "--format=%H%x1f%P%x1f%s%x1f%an%x1f%ct%x1e",
                &limit_arg,
                "--",
            ],
        )
        .await?;
        if !out.success() {
            if out.stderr.contains("does not have any commits yet") {
                return Ok(Vec::new());
            }
            bail!("git log {rev} failed: {}", out.stderr.trim());
        }
        Ok(parse_commit_log(&out.stdout))
    }

    /// Stream a paginated slice of commit history incrementally in `chunk_size` batches
    /// without buffering the entire `git log` stdout in memory.
    ///
    /// Returns the total number of commits emitted through `tx`. Stops early and kills
    /// the child process if the receiver is dropped.
    pub async fn load_commit_log_streaming(
        &self,
        repo: &Path,
        skip: usize,
        limit: usize,
        chunk_size: usize,
        tx: mpsc::UnboundedSender<Vec<CommitNode>>,
    ) -> Result<usize> {
        let _permit = self.semaphore.acquire().await?;
        let effective_chunk = chunk_size.max(1);
        let skip_arg = format!("--skip={skip}");
        let limit_arg = format!("-n{limit}");
        let mut child = spawn_git_stdout(
            repo,
            &[
                "log",
                "--all",
                "--topo-order",
                "--format=%H%x1f%P%x1f%s%x1f%an%x1f%ct%x1e",
                &skip_arg,
                &limit_arg,
            ],
        )?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill().await;
            bail!("git log streaming stdout pipe unavailable");
        };
        let stderr_task = child.stderr.take().map(|mut stderr| {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let _ = stderr.read_to_end(&mut buf).await;
                String::from_utf8_lossy(&buf).into_owned()
            })
        });

        let mut reader = BufReader::with_capacity(64 * 1024, stdout);
        let mut record_buf = Vec::with_capacity(512);
        let mut chunk = Vec::with_capacity(effective_chunk);
        let mut total_emitted = 0usize;
        let mut cancelled = false;

        loop {
            record_buf.clear();
            let bytes_read = reader.read_until(0x1e, &mut record_buf).await?;
            if bytes_read == 0 {
                break;
            }
            if record_buf.last() == Some(&0x1e) {
                record_buf.pop();
            }
            let record_str = String::from_utf8_lossy(&record_buf);
            if let Some(node) = parse_commit_record(&record_str) {
                chunk.push(node);
                if chunk.len() >= effective_chunk {
                    total_emitted += chunk.len();
                    let batch = std::mem::replace(&mut chunk, Vec::with_capacity(effective_chunk));
                    if tx.send(batch).is_err() {
                        cancelled = true;
                        break;
                    }
                }
            }
        }

        if cancelled {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Ok(total_emitted);
        }

        if !chunk.is_empty() {
            total_emitted += chunk.len();
            let _ = tx.send(chunk);
        }

        let status = child.wait().await?;
        let stderr_text = match stderr_task {
            Some(handle) => handle.await.unwrap_or_default(),
            None => String::new(),
        };
        if !status.success() {
            if stderr_text.contains("does not have any commits yet") {
                return Ok(0);
            }
            bail!("git log failed: {}", stderr_text.trim());
        }
        Ok(total_emitted)
    }

    /// List local and remote branches with tracking ahead/behind counts.
    pub async fn list_branches(&self, repo: &Path) -> Result<Vec<BranchInfo>> {
        let _permit = self.semaphore.acquire().await?;
        let out = run_git(
            repo,
            &[
                "for-each-ref",
                "--format=%(refname)\x1f%(refname:short)\x1f%(objectname:short)\x1f%(upstream)\x1f%(upstream:track)",
                "refs/heads",
                "refs/remotes",
            ],
        )
        .await?;
        if !out.success() {
            bail!("git for-each-ref failed: {}", out.stderr.trim());
        }
        Ok(parse_branches(&out.stdout))
    }

    /// Read working tree and index status using NUL-delimited porcelain v1 output.
    pub async fn read_status(&self, repo: &Path) -> Result<Vec<FileStatusEntry>> {
        self.read_status_with_options(repo, false).await
    }

    /// Read working tree and index status, optionally including ignored entries
    /// via `--ignored=traditional` (collapsing ignored directories to keep latency low).
    pub async fn read_status_with_options(
        &self,
        repo: &Path,
        include_ignored: bool,
    ) -> Result<Vec<FileStatusEntry>> {
        let _permit = self.semaphore.acquire().await?;
        let mut args = vec!["status", "--porcelain=v1", "-z", "-uall"];
        if include_ignored {
            args.push("--ignored=traditional");
        }
        let out = run_git(repo, &args).await?;
        if !out.success() {
            bail!("git status failed: {}", out.stderr.trim());
        }
        Ok(parse_status_porcelain_z(&out.stdout))
    }

    /// List all linked worktrees for a repository (shared `.git` store).
    pub async fn list_worktrees(&self, repo: &Path) -> Result<Vec<WorktreeInfo>> {
        let _permit = self.semaphore.acquire().await?;
        let out = run_git(repo, &["worktree", "list", "--porcelain"]).await?;
        if !out.success() {
            bail!("git worktree list failed: {}", out.stderr.trim());
        }
        Ok(parse_porcelain_worktrees(&out.stdout))
    }

    /// Read `(HEAD_bytes, working_tree_bytes)` for a single file path so Diff can
    /// perform binary/LFS checks and live `DiffOptions` alignment.
    pub async fn read_working_file_pair(
        &self,
        repo: &Path,
        file_path: &str,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let _permit = self.semaphore.acquire().await?;
        let spec = format!("HEAD:{file_path}");
        let show_args = ["show", spec.as_str()];
        let full_path = repo.join(file_path);
        let (old_res, new_res) = tokio::join!(
            run_git_bytes(repo, &show_args),
            tokio::task::spawn_blocking(move || std::fs::read(full_path)),
        );
        let old_bytes = match old_res {
            Ok(out) if out.success() => out.stdout,
            _ => Vec::new(),
        };
        let new_bytes = new_res.ok().and_then(|r| r.ok()).unwrap_or_default();
        Ok((old_bytes, new_bytes))
    }

    /// Read `(Index :0:<path>, working_tree_bytes)` for staging/reverting unstaged hunks
    /// cleanly even on partially staged (`MM`) files.
    pub async fn read_index_working_pair(
        &self,
        repo: &Path,
        file_path: &str,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let _permit = self.semaphore.acquire().await?;
        let idx_spec = format!(":0:{file_path}");
        let old_bytes = match run_git_bytes(repo, &["show", &idx_spec]).await {
            Ok(out) if out.success() => out.stdout,
            _ => {
                let head_spec = format!("HEAD:{file_path}");
                match run_git_bytes(repo, &["show", &head_spec]).await {
                    Ok(out) if out.success() => out.stdout,
                    _ => Vec::new(),
                }
            }
        };
        let full_path = repo.join(file_path);
        let new_bytes = tokio::task::spawn_blocking(move || std::fs::read(full_path))
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default();
        Ok((old_bytes, new_bytes))
    }

    /// Read `(HEAD:<path>, Index :0:<path>)` for inspecting and unstaging staged hunks.
    pub async fn read_head_index_pair(
        &self,
        repo: &Path,
        file_path: &str,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let _permit = self.semaphore.acquire().await?;
        let head_spec = format!("HEAD:{file_path}");
        let old_bytes = match run_git_bytes(repo, &["show", &head_spec]).await {
            Ok(out) if out.success() => out.stdout,
            _ => Vec::new(),
        };
        let idx_spec = format!(":0:{file_path}");
        let new_bytes = match run_git_bytes(repo, &["show", &idx_spec]).await {
            Ok(out) if out.success() => out.stdout,
            _ => Vec::new(),
        };
        Ok((old_bytes, new_bytes))
    }

    /// Read full commit metadata and changed files list.
    ///
    /// For merge commits (`parents.len() >= 2`), also populates IntelliJ IDEA-style
    /// `merge_conflicts` (combined diff `--cc` files edited during conflict resolution)
    /// and per-parent `merge_parents` (`Changes to <parent> <summary>`), mirroring
    /// Parent 1's changed files into `details.files` as a fallback.
    pub async fn read_commit_details(&self, repo: &Path, oid: &str) -> Result<CommitDetails> {
        let _permit = self.semaphore.acquire().await?;
        let out = run_git(
            repo,
            &[
                "show",
                "--root",
                "--format=%H%x1f%P%x1f%an%x1f%ct%x1f%s%x1f%b%x1e",
                "--name-status",
                "-z",
                oid,
            ],
        )
        .await?;
        if !out.success() {
            bail!("git show metadata failed: {}", out.stderr.trim());
        }
        let mut details = parse_combined_commit_details(&out.stdout, oid);
        if details.parents.len() >= 2 {
            // 1. Fetch every parent's subject line in one fast `--no-walk` invocation.
            let mut summary_args: Vec<&str> = vec!["log", "--no-walk", "--format=%H%x1f%s"];
            for p in &details.parents {
                summary_args.push(p.as_str());
            }
            let cc_args = [
                "diff-tree",
                "--cc",
                "--no-commit-id",
                "--name-only",
                "-r",
                "-z",
                details.oid.as_str(),
            ];
            let (summaries_res, cc_res) =
                tokio::join!(run_git(repo, &summary_args), run_git(repo, &cc_args),);
            let mut summary_map = std::collections::HashMap::new();
            if let Ok(sum_out) = summaries_res
                && sum_out.success()
            {
                for line in sum_out.stdout.lines() {
                    if let Some((h, s)) = line.split_once('\x1f') {
                        summary_map.insert(h.trim().to_string(), s.trim().to_string());
                    }
                }
            }

            // 2. Fetch changed files relative to each parent (`git diff-tree <parent> <merge>`).
            let mut merge_parents = Vec::with_capacity(details.parents.len());
            for parent_oid in &details.parents {
                let diff_out = run_git(
                    repo,
                    &[
                        "diff-tree",
                        "--no-commit-id",
                        "--name-status",
                        "-M",
                        "-r",
                        "-z",
                        parent_oid.as_str(),
                        details.oid.as_str(),
                    ],
                )
                .await;
                let files = match diff_out {
                    Ok(o) if o.success() => parse_diff_tree_name_status_z(&o.stdout),
                    _ => Vec::new(),
                };
                let parent_summary = summary_map.get(parent_oid).cloned().unwrap_or_default();
                merge_parents.push(MergeParentChanges {
                    parent_oid: parent_oid.clone(),
                    parent_summary,
                    files,
                });
            }

            // 3. Populate combined merge conflict files (empty for clean merges -> "No merged conflicts").
            let p1_files = merge_parents
                .first()
                .map(|p| p.files.as_slice())
                .unwrap_or(&[]);
            let mut merge_conflicts = Vec::new();
            if let Ok(cc_out) = cc_res
                && cc_out.success()
            {
                for path in cc_out
                    .stdout
                    .split('\0')
                    .map(|s| s.trim_matches(['\r', '\n']))
                    .filter(|s| !s.is_empty())
                {
                    let status = p1_files
                        .iter()
                        .find(|f| f.path == path)
                        .map(|f| f.status)
                        .unwrap_or(ChangeKind::Modified);
                    merge_conflicts.push(CommitFileChange {
                        status,
                        path: path.to_string(),
                        original_path: None,
                    });
                }
            }

            if details.files.is_empty()
                && let Some(first) = merge_parents.first()
            {
                details.files = first.files.clone();
            }
            details.merge_conflicts = merge_conflicts;
            details.merge_parents = merge_parents;
        }
        Ok(details)
    }

    /// Read `(<oid>^:<path>, <oid>:<path>)` full file blobs concurrently so commit Diff gets complete syntax context.
    pub async fn read_commit_file_pair(
        &self,
        repo: &Path,
        oid: &str,
        file_path: &str,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        self.read_commit_file_pair_against_parent(repo, None, oid, file_path, None)
            .await
    }

    /// Read `(<parent_oid>:<original_or_path>, <oid>:<path>)` (falling back to `<oid>^:<original_or_path>`
    /// when `parent_oid` is `None`) so merge commits and renamed files diff accurately against any parent.
    pub async fn read_commit_file_pair_against_parent(
        &self,
        repo: &Path,
        parent_oid: Option<&str>,
        oid: &str,
        file_path: &str,
        original_path: Option<&str>,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let _permit = self.semaphore.acquire().await?;
        let old_path = original_path.unwrap_or(file_path);
        let parent_spec = match parent_oid {
            Some(p) if !p.is_empty() => format!("{p}:{old_path}"),
            _ => format!("{oid}^:{old_path}"),
        };
        let cur_spec = format!("{oid}:{file_path}");
        let old_args = ["show", parent_spec.as_str()];
        let new_args = ["show", cur_spec.as_str()];
        let (old_res, new_res) = tokio::join!(
            run_git_bytes(repo, &old_args),
            run_git_bytes(repo, &new_args),
        );
        let old_bytes = match old_res {
            Ok(out) if out.success() => out.stdout,
            _ => Vec::new(),
        };
        let new_bytes = match new_res {
            Ok(out) if out.success() => out.stdout,
            _ => Vec::new(),
        };
        Ok((old_bytes, new_bytes))
    }

    /// Read Git index merge stages `(:1:<path> Base, :2:<path> Local/Ours, :3:<path> Remote/Theirs)`.
    pub async fn read_merge_stages(
        &self,
        repo: &Path,
        file_path: &str,
    ) -> Result<Option<(String, String, String)>> {
        let _permit = self.semaphore.acquire().await?;
        let s1_spec = format!(":1:{file_path}");
        let s2_spec = format!(":2:{file_path}");
        let s3_spec = format!(":3:{file_path}");
        let s1_args = ["show", s1_spec.as_str()];
        let s2_args = ["show", s2_spec.as_str()];
        let s3_args = ["show", s3_spec.as_str()];
        let (s1, s2, s3) = tokio::join!(
            run_git_bytes(repo, &s1_args),
            run_git_bytes(repo, &s2_args),
            run_git_bytes(repo, &s3_args),
        );

        let local = match s2 {
            Ok(out) if out.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
            _ => return Ok(None),
        };
        let remote = match s3 {
            Ok(out) if out.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
            _ => return Ok(None),
        };
        let base = match s1 {
            Ok(out) if out.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
            _ => String::new(),
        };
        Ok(Some((base, local, remote)))
    }

    /// Read unified patch output for a single commit (`git show --format= --patch`).
    pub async fn read_commit_patch(&self, repo: &Path, oid: &str) -> Result<String> {
        let _permit = self.semaphore.acquire().await?;
        let out = run_git(repo, &["show", "--format=", "--patch", "--no-color", oid]).await?;
        if !out.success() {
            bail!("git show failed: {}", out.stderr.trim());
        }
        Ok(out.stdout)
    }

    /// Pre-flight size check for the three Git merge stages (`:1:`, `:2:`, `:3:`) without loading blobs.
    pub async fn stat_merge_stages_bytes(
        &self,
        repo: &Path,
        file_path: &str,
    ) -> Result<(u64, u64, u64)> {
        let _permit = self.semaphore.acquire().await?;
        let s1 = format!(":1:{file_path}");
        let s2 = format!(":2:{file_path}");
        let s3 = format!(":3:{file_path}");
        let sizes = stat_blob_sizes(repo, &[s1.as_str(), s2.as_str(), s3.as_str()]).await?;
        Ok((
            sizes.first().copied().flatten().unwrap_or(0),
            sizes.get(1).copied().flatten().unwrap_or(0),
            sizes.get(2).copied().flatten().unwrap_or(0),
        ))
    }

    /// Size-aware working-tree or staged diff loader. Files `<= 2 MiB` return `FullPair` in a
    /// single Git round-trip (zero extra `cat-file` latency); files `> 2 MiB` stream `git diff -U3`
    /// capped at `4 MiB` / `2,000` lines.
    pub async fn load_working_diff(
        &self,
        repo: &Path,
        file_path: &str,
        staged: bool,
        opts: DiffOptions,
    ) -> Result<DiffLoadOutcome> {
        let _permit = self.semaphore.acquire().await?;

        let (old_size, new_size, in_index) = if staged {
            let head_spec = format!("HEAD:{file_path}");
            let idx_spec = format!(":0:{file_path}");
            let (head_res, idx_res) = tokio::join!(
                read_blob_if_under_limit(repo, &head_spec, LARGE_DIFF_THRESHOLD as usize),
                read_blob_if_under_limit(repo, &idx_spec, LARGE_DIFF_THRESHOLD as usize),
            );
            match (head_res, idx_res) {
                (BlobUnderLimit::Loaded(old_bytes), BlobUnderLimit::Loaded(new_bytes)) => {
                    return Ok(DiffLoadOutcome::FullPair {
                        old_bytes,
                        new_bytes,
                    });
                }
                (BlobUnderLimit::Missing, BlobUnderLimit::Loaded(new_bytes)) => {
                    return Ok(DiffLoadOutcome::FullPair {
                        old_bytes: Vec::new(),
                        new_bytes,
                    });
                }
                (BlobUnderLimit::Loaded(old_bytes), BlobUnderLimit::Missing) => {
                    return Ok(DiffLoadOutcome::FullPair {
                        old_bytes,
                        new_bytes: Vec::new(),
                    });
                }
                (BlobUnderLimit::Missing, BlobUnderLimit::Missing) => {
                    return Ok(DiffLoadOutcome::FullPair {
                        old_bytes: Vec::new(),
                        new_bytes: Vec::new(),
                    });
                }
                _ => {
                    let sizes =
                        stat_blob_sizes(repo, &[head_spec.as_str(), idx_spec.as_str()]).await?;
                    let old_s = sizes.first().copied().flatten().unwrap_or(0);
                    let new_opt = sizes.get(1).copied().flatten();
                    (old_s, new_opt.unwrap_or(0), new_opt.is_some())
                }
            }
        } else {
            let full_path = repo.join(file_path);
            let new_s = tokio::task::spawn_blocking(move || {
                std::fs::metadata(full_path).map(|m| m.len()).unwrap_or(0)
            })
            .await
            .unwrap_or(0);

            if new_s <= LARGE_DIFF_THRESHOLD {
                let idx_spec = format!(":0:{file_path}");
                let full_read = repo.join(file_path);
                let (idx_res, wt_bytes) = tokio::join!(
                    read_blob_if_under_limit(repo, &idx_spec, LARGE_DIFF_THRESHOLD as usize),
                    tokio::task::spawn_blocking(
                        move || std::fs::read(full_read).unwrap_or_default()
                    ),
                );
                let new_bytes = wt_bytes.unwrap_or_default();
                match idx_res {
                    BlobUnderLimit::Loaded(old_bytes) => {
                        return Ok(DiffLoadOutcome::FullPair {
                            old_bytes,
                            new_bytes,
                        });
                    }
                    BlobUnderLimit::Missing => {
                        let head_spec = format!("HEAD:{file_path}");
                        match read_blob_if_under_limit(
                            repo,
                            &head_spec,
                            LARGE_DIFF_THRESHOLD as usize,
                        )
                        .await
                        {
                            BlobUnderLimit::Loaded(old_bytes) => {
                                return Ok(DiffLoadOutcome::FullPair {
                                    old_bytes,
                                    new_bytes,
                                });
                            }
                            BlobUnderLimit::Missing => {
                                return Ok(DiffLoadOutcome::FullPair {
                                    old_bytes: Vec::new(),
                                    new_bytes,
                                });
                            }
                            BlobUnderLimit::Oversized => {}
                        }
                    }
                    BlobUnderLimit::Oversized => {}
                }
            }

            let idx_spec = format!(":0:{file_path}");
            let head_spec = format!("HEAD:{file_path}");
            let sizes = stat_blob_sizes(repo, &[idx_spec.as_str(), head_spec.as_str()]).await?;
            let idx_opt = sizes.first().copied().flatten();
            let head_opt = sizes.get(1).copied().flatten();
            let old_s = idx_opt.or(head_opt).unwrap_or(0);
            (old_s, new_s, idx_opt.is_some() || head_opt.is_some())
        };

        // Fast binary detection before streaming.
        if !staged && new_size > 0 && sniff_working_file_binary(repo.join(file_path)).await {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }

        // Untracked large file: synthesize streaming added hunk from disk without loading full file.
        if !staged && !in_index {
            let (hunks, truncated) = stream_untracked_file_as_hunk(
                repo.join(file_path),
                MAX_LARGE_DIFF_BYTES,
                MAX_LARGE_DIFF_LINES,
            )
            .await?;
            return Ok(DiffLoadOutcome::StreamingLarge {
                hunks,
                old_bytes: 0,
                new_bytes: new_size,
                truncated,
            });
        }

        let numstat_args: Vec<&str> = if staged {
            vec!["diff", "--cached", "--numstat", "--", file_path]
        } else {
            vec!["diff", "--numstat", "--", file_path]
        };
        if is_numstat_binary(repo, &numstat_args).await {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }

        // Always clamp streaming large diffs to at most 3 context lines so "show all
        // unchanged lines" (`context_lines = 100_000`) never streams tens of thousands of
        // unchanged lines into the diff DOM.
        let ctx_arg = format!("-U{}", opts.context_lines.min(3));
        let mut args: Vec<&str> = vec!["diff"];
        if staged {
            args.push("--cached");
        }
        args.push(&ctx_arg);
        args.push("--no-color");
        args.push("--no-ext-diff");
        if opts.ignore_crlf {
            args.push("--ignore-cr-at-eol");
        }
        if opts.ignore_whitespace {
            args.push("-w");
        }
        args.push("--");
        args.push(file_path);

        let (hunks, truncated, saw_binary) =
            stream_unified_diff_cmd(repo, &args, MAX_LARGE_DIFF_BYTES, MAX_LARGE_DIFF_LINES)
                .await?;
        if saw_binary {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }
        Ok(DiffLoadOutcome::StreamingLarge {
            hunks,
            old_bytes: old_size,
            new_bytes: new_size,
            truncated,
        })
    }

    /// Size-aware commit diff loader (handles normal commits, merge parents, renames, and root commits).
    /// Files `<= 2 MiB` load in a single parallel Git round-trip (zero extra `cat-file` latency).
    pub async fn load_commit_diff(
        &self,
        repo: &Path,
        parent_oid: Option<&str>,
        oid: &str,
        file_path: &str,
        original_path: Option<&str>,
        opts: DiffOptions,
    ) -> Result<DiffLoadOutcome> {
        let _permit = self.semaphore.acquire().await?;
        let old_path = original_path.unwrap_or(file_path);
        let explicit_parent = parent_oid.filter(|p| !p.is_empty());
        let parent_ref = match explicit_parent {
            Some(p) => p.to_string(),
            None => format!("{oid}^"),
        };
        let parent_blob = format!("{parent_ref}:{old_path}");
        let cur_blob = format!("{oid}:{file_path}");

        let (old_res, new_res) = tokio::join!(
            read_blob_if_under_limit(repo, &parent_blob, LARGE_DIFF_THRESHOLD as usize),
            read_blob_if_under_limit(repo, &cur_blob, LARGE_DIFF_THRESHOLD as usize),
        );
        match (old_res, new_res) {
            (BlobUnderLimit::Loaded(old_bytes), BlobUnderLimit::Loaded(new_bytes)) => {
                return Ok(DiffLoadOutcome::FullPair {
                    old_bytes,
                    new_bytes,
                });
            }
            (BlobUnderLimit::Missing, BlobUnderLimit::Loaded(new_bytes)) => {
                return Ok(DiffLoadOutcome::FullPair {
                    old_bytes: Vec::new(),
                    new_bytes,
                });
            }
            (BlobUnderLimit::Loaded(old_bytes), BlobUnderLimit::Missing) => {
                return Ok(DiffLoadOutcome::FullPair {
                    old_bytes,
                    new_bytes: Vec::new(),
                });
            }
            (BlobUnderLimit::Missing, BlobUnderLimit::Missing) => {
                return Ok(DiffLoadOutcome::FullPair {
                    old_bytes: Vec::new(),
                    new_bytes: Vec::new(),
                });
            }
            _ => {}
        }

        let sizes = stat_blob_sizes(
            repo,
            &[parent_blob.as_str(), cur_blob.as_str(), parent_ref.as_str()],
        )
        .await?;
        let old_size = sizes.first().copied().flatten().unwrap_or(0);
        let new_size = sizes.get(1).copied().flatten().unwrap_or(0);
        let has_parent_commit = sizes.get(2).copied().flatten().is_some();

        let ctx_arg = format!("-U{}", opts.context_lines.min(3));

        let owned_parent: String = if has_parent_commit {
            match explicit_parent {
                Some(p) => p.to_string(),
                None => format!("{oid}^"),
            }
        } else {
            String::new()
        };

        let mut ns_args: Vec<&str> = Vec::new();
        let mut d_args: Vec<&str> = Vec::new();

        if has_parent_commit {
            ns_args.extend([
                "diff",
                "--numstat",
                owned_parent.as_str(),
                oid,
                "--",
                file_path,
            ]);
            if old_path != file_path {
                ns_args.push(old_path);
            }

            d_args.extend(["diff", "-M", &ctx_arg, "--no-color", "--no-ext-diff"]);
            if opts.ignore_crlf {
                d_args.push("--ignore-cr-at-eol");
            }
            if opts.ignore_whitespace {
                d_args.push("-w");
            }
            d_args.extend([owned_parent.as_str(), oid, "--", file_path]);
            if old_path != file_path {
                d_args.push(old_path);
            }
        } else {
            // Root commit (no parent): use `git diff-tree -p --root`.
            ns_args.extend([
                "diff-tree",
                "--root",
                "--no-commit-id",
                "--numstat",
                "-r",
                oid,
                "--",
                file_path,
            ]);
            d_args.extend([
                "diff-tree",
                "-p",
                "--root",
                "--no-commit-id",
                &ctx_arg,
                "--no-color",
                "--no-ext-diff",
            ]);
            if opts.ignore_crlf {
                d_args.push("--ignore-cr-at-eol");
            }
            if opts.ignore_whitespace {
                d_args.push("-w");
            }
            d_args.extend([oid, "--", file_path]);
        }

        if is_numstat_binary(repo, &ns_args).await {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }

        let (hunks, truncated, saw_binary) =
            stream_unified_diff_cmd(repo, &d_args, MAX_LARGE_DIFF_BYTES, MAX_LARGE_DIFF_LINES)
                .await?;
        if saw_binary {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }
        Ok(DiffLoadOutcome::StreamingLarge {
            hunks,
            old_bytes: old_size,
            new_bytes: new_size,
            truncated,
        })
    }

    /// Size-aware arbitrary revision pair diff (`Compare Commits` when `new_rev` is `Some`,
    /// or `Compare with Local` when `new_rev` is `None`).
    pub async fn load_rev_pair_diff(
        &self,
        repo: &Path,
        old_rev: &str,
        new_rev: Option<&str>,
        file_path: &str,
        opts: DiffOptions,
    ) -> Result<DiffLoadOutcome> {
        let (old_size, new_size) = {
            let _permit = self.semaphore.acquire().await?;
            let old_spec = format!("{old_rev}:{file_path}");
            if let Some(nr) = new_rev {
                let new_spec = format!("{nr}:{file_path}");
                let sizes = stat_blob_sizes(repo, &[old_spec.as_str(), new_spec.as_str()]).await?;
                (
                    sizes.first().copied().flatten().unwrap_or(0),
                    sizes.get(1).copied().flatten().unwrap_or(0),
                )
            } else {
                let sizes = stat_blob_sizes(repo, &[old_spec.as_str()]).await?;
                let old_s = sizes.first().copied().flatten().unwrap_or(0);
                let full_path = repo.join(file_path);
                let new_s = tokio::task::spawn_blocking(move || {
                    std::fs::metadata(full_path).map(|m| m.len()).unwrap_or(0)
                })
                .await
                .unwrap_or(0);
                (old_s, new_s)
            }
        };

        if old_size <= LARGE_DIFF_THRESHOLD && new_size <= LARGE_DIFF_THRESHOLD {
            let _permit = self.semaphore.acquire().await?;
            let old_spec = format!("{old_rev}:{file_path}");
            let old_bytes = match run_git_bytes(repo, &["show", &old_spec]).await {
                Ok(out) if out.success() => out.stdout,
                _ => Vec::new(),
            };
            let new_bytes = if let Some(nr) = new_rev {
                let new_spec = format!("{nr}:{file_path}");
                match run_git_bytes(repo, &["show", &new_spec]).await {
                    Ok(out) if out.success() => out.stdout,
                    _ => Vec::new(),
                }
            } else {
                let full_path = repo.join(file_path);
                tokio::task::spawn_blocking(move || std::fs::read(full_path))
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .unwrap_or_default()
            };
            return Ok(DiffLoadOutcome::FullPair {
                old_bytes,
                new_bytes,
            });
        }

        let _permit = self.semaphore.acquire().await?;
        if new_rev.is_none()
            && new_size > 0
            && sniff_working_file_binary(repo.join(file_path)).await
        {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }

        let mut ns_args: Vec<&str> = vec!["diff", "--numstat", old_rev];
        if let Some(nr) = new_rev {
            ns_args.push(nr);
        }
        ns_args.extend(["--", file_path]);
        if is_numstat_binary(repo, &ns_args).await {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }

        let ctx_arg = format!("-U{}", opts.context_lines.min(3));
        let mut d_args: Vec<&str> = vec!["diff", &ctx_arg, "--no-color", "--no-ext-diff"];
        if opts.ignore_crlf {
            d_args.push("--ignore-cr-at-eol");
        }
        if opts.ignore_whitespace {
            d_args.push("-w");
        }
        d_args.push(old_rev);
        if let Some(nr) = new_rev {
            d_args.push(nr);
        }
        d_args.extend(["--", file_path]);

        let (hunks, truncated, saw_binary) =
            stream_unified_diff_cmd(repo, &d_args, MAX_LARGE_DIFF_BYTES, MAX_LARGE_DIFF_LINES)
                .await?;
        if saw_binary {
            return Ok(DiffLoadOutcome::Binary {
                old_bytes: old_size,
                new_bytes: new_size,
            });
        }
        Ok(DiffLoadOutcome::StreamingLarge {
            hunks,
            old_bytes: old_size,
            new_bytes: new_size,
            truncated,
        })
    }
}

enum BlobUnderLimit {
    Loaded(Vec<u8>),
    Missing,
    Oversized,
}

/// Stream `git show <spec>` up to `max_bytes`; kills the child immediately if the blob exceeds
/// `max_bytes`, avoiding an extra `git cat-file` subprocess on normal `<= 2 MiB` files.
async fn read_blob_if_under_limit(repo: &Path, spec: &str, max_bytes: usize) -> BlobUnderLimit {
    let Ok(mut child) = spawn_git_stdout(repo, &["show", spec]) else {
        return BlobUnderLimit::Missing;
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return BlobUnderLimit::Missing;
    };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 32 * 1024];
    let mut oversized = false;
    loop {
        match stdout.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                if buf.len().saturating_add(n) > max_bytes {
                    oversized = true;
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return BlobUnderLimit::Missing;
            }
        }
    }
    drop(stdout);
    if oversized {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return BlobUnderLimit::Oversized;
    }
    match child.wait().await {
        Ok(status) if status.success() => BlobUnderLimit::Loaded(buf),
        _ => BlobUnderLimit::Missing,
    }
}

/// Stat multiple Git object specs in a single `git cat-file --batch-check=%(objectsize)` call.
async fn stat_blob_sizes(repo: &Path, specs: &[&str]) -> Result<Vec<Option<u64>>> {
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut stdin = String::new();
    for s in specs {
        stdin.push_str(s);
        stdin.push('\n');
    }
    let out =
        run_git_with_stdin(repo, &["cat-file", "--batch-check=%(objectsize)"], &stdin).await?;
    let mut results = Vec::with_capacity(specs.len());
    for line in out.stdout.lines() {
        let trimmed = line.trim();
        results.push(trimmed.parse::<u64>().ok());
    }
    while results.len() < specs.len() {
        results.push(None);
    }
    Ok(results)
}

async fn sniff_working_file_binary(full_path: std::path::PathBuf) -> bool {
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let Ok(mut f) = std::fs::File::open(full_path) else {
            return false;
        };
        let mut buf = [0u8; 8 * 1024];
        let Ok(n) = f.read(&mut buf) else {
            return false;
        };
        buf[..n].contains(&0)
    })
    .await
    .unwrap_or(false)
}

async fn is_numstat_binary(repo: &Path, args: &[&str]) -> bool {
    match run_git(repo, args).await {
        Ok(out) if out.success() => out.stdout.lines().any(|l| l.starts_with("-\t-\t")),
        _ => false,
    }
}

async fn stream_untracked_file_as_hunk(
    full_path: std::path::PathBuf,
    max_bytes: usize,
    max_lines: usize,
) -> Result<(Vec<DiffHunk>, bool)> {
    tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, BufReader as StdBufReader, Read};
        let Ok(file) = std::fs::File::open(&full_path) else {
            return Ok((Vec::new(), false));
        };
        let mut reader = StdBufReader::with_capacity(64 * 1024, file);
        let mut lines = Vec::new();
        let mut raw = Vec::new();
        let mut bytes_read = 0usize;
        let mut truncated = false;

        loop {
            raw.clear();
            let remaining = max_bytes.saturating_sub(bytes_read);
            if lines.len() >= max_lines || remaining == 0 {
                truncated = true;
                break;
            }
            // Bound every read to remaining byte budget so a single multi-MB minified line
            // can never allocate beyond `max_bytes` (C7).
            let mut limited = (&mut reader).take((remaining + 1) as u64);
            let n = limited.read_until(b'\n', &mut raw)?;
            if n == 0 {
                break;
            }
            if n > remaining {
                truncated = true;
                break;
            }
            bytes_read += n;
            while matches!(raw.last(), Some(b'\n' | b'\r')) {
                raw.pop();
            }
            let text = String::from_utf8_lossy(&raw).into_owned();
            lines.push((DiffLineKind::Added, text));
        }

        if lines.is_empty() {
            return Ok((Vec::new(), truncated));
        }
        let count = lines.len();
        Ok((
            vec![DiffHunk {
                old_start: 0,
                old_count: 0,
                new_start: 1,
                new_count: count,
                lines,
            }],
            truncated,
        ))
    })
    .await?
}

fn parse_hunk_counts(header: &str) -> Option<(usize, usize)> {
    let rest = header.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let body = &rest[..end];
    let mut parts = body.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let parse_count = |s: &str| -> Option<usize> {
        match s.split_once(',') {
            Some((_, c)) => c.parse().ok(),
            None => Some(1),
        }
    };
    Some((parse_count(old_part)?, parse_count(new_part)?))
}

async fn stream_unified_diff_cmd(
    repo: &Path,
    args: &[&str],
    max_bytes: usize,
    max_lines: usize,
) -> Result<(Vec<DiffHunk>, bool, bool)> {
    let mut child = spawn_git_stdout(repo, args)?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Ok((Vec::new(), false, false));
    };

    let mut reader = BufReader::with_capacity(64 * 1024, stdout);
    let mut line_buf = Vec::with_capacity(512);
    let mut collected = String::new();
    let mut old_rem: usize = 0;
    let mut new_rem: usize = 0;
    let mut diff_lines = 0usize;
    let mut truncated = false;
    let mut saw_binary = false;

    loop {
        line_buf.clear();
        let remaining = max_bytes.saturating_sub(collected.len());
        if remaining == 0 {
            truncated = true;
            break;
        }
        // Cap each line read at `remaining + 1` bytes so a single-line multi-MB diff line
        // can never blow past `MAX_LARGE_DIFF_BYTES` (C7).
        let n = {
            let mut limited = (&mut reader).take((remaining + 1) as u64);
            limited.read_until(b'\n', &mut line_buf).await?
        };
        if n == 0 {
            break;
        }
        if n > remaining {
            truncated = true;
            break;
        }
        let line_str = String::from_utf8_lossy(&line_buf);
        let in_hunk = old_rem > 0 || new_rem > 0;
        if !in_hunk
            && (line_str.starts_with("Binary files ") || line_str.starts_with("GIT binary patch"))
        {
            saw_binary = true;
            break;
        }
        if !in_hunk && line_str.starts_with("@@ ") {
            if let Some((oc, nc)) = parse_hunk_counts(&line_str) {
                old_rem = oc;
                new_rem = nc;
            }
        } else if !in_hunk
            && (line_str.starts_with("diff --git ")
                || line_str.starts_with("--- ")
                || line_str.starts_with("+++ "))
        {
            old_rem = 0;
            new_rem = 0;
        } else if in_hunk {
            match line_buf.first() {
                Some(b'+') => {
                    if diff_lines >= max_lines {
                        truncated = true;
                        break;
                    }
                    diff_lines += 1;
                    new_rem = new_rem.saturating_sub(1);
                }
                Some(b'-') => {
                    if diff_lines >= max_lines {
                        truncated = true;
                        break;
                    }
                    diff_lines += 1;
                    old_rem = old_rem.saturating_sub(1);
                }
                Some(b' ') => {
                    if diff_lines >= max_lines {
                        truncated = true;
                        break;
                    }
                    diff_lines += 1;
                    old_rem = old_rem.saturating_sub(1);
                    new_rem = new_rem.saturating_sub(1);
                }
                _ => {}
            }
        }

        if collected.len().saturating_add(line_str.len()) > max_bytes {
            truncated = true;
            break;
        }
        collected.push_str(&line_str);
    }

    drop(reader);
    if truncated || saw_binary {
        let _ = child.kill().await;
    }
    let _ = child.wait().await;

    if saw_binary {
        return Ok((Vec::new(), false, true));
    }

    let (hunks, parse_truncated) = parse_unified_diff(&collected, max_lines);
    Ok((hunks, truncated || parse_truncated, false))
}

pub(crate) fn parse_commit_record(record: &str) -> Option<CommitNode> {
    let trimmed = record.trim_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return None;
    }
    let mut fields = trimmed.split('\x1f');
    let oid = fields.next()?.trim().to_string();
    if oid.is_empty() {
        return None;
    }
    let parents_raw = fields.next().unwrap_or("");
    let parents = parents_raw
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
    let summary = fields.next().unwrap_or("").to_string();
    let author = fields.next().unwrap_or("").to_string();
    let timestamp = fields
        .next()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    Some(CommitNode {
        oid,
        parents,
        summary,
        author,
        timestamp,
    })
}

pub fn parse_commit_log(raw: &str) -> Vec<CommitNode> {
    raw.split('\x1e').filter_map(parse_commit_record).collect()
}

pub fn parse_branches(raw: &str) -> Vec<BranchInfo> {
    raw.lines()
        .filter_map(|line| {
            if line.trim().is_empty() {
                return None;
            }
            let mut fields = line.split('\x1f');
            let full_ref = fields.next()?;
            // Skip remote symbolic HEAD pointers (e.g. `refs/remotes/origin/HEAD` whose
            // short name is just `origin`), matching IntelliJ IDEA's Remote Branches tree.
            if full_ref.starts_with("refs/remotes/") && full_ref.ends_with("/HEAD") {
                return None;
            }
            let short_name = fields.next()?;
            // Always derive canonical branch names from `full_ref` instead of `%(refname:short)`:
            // when a tag or other ref shares the same name as a branch (e.g. `refs/heads/release`
            // and `refs/tags/release`), Git disambiguates `%(refname:short)` to `heads/release`,
            // which would otherwise create a bogus `heads/` folder and break HEAD matching.
            let is_remote = full_ref.starts_with("refs/remotes/");
            let name = if let Some(local) = full_ref.strip_prefix("refs/heads/") {
                local.to_string()
            } else if let Some(remote) = full_ref.strip_prefix("refs/remotes/") {
                remote.to_string()
            } else {
                short_name.to_string()
            };
            let short_oid = fields.next().unwrap_or("").to_string();
            let upstream_raw = fields.next().unwrap_or("").trim();
            let upstream_clean = upstream_raw
                .strip_prefix("refs/remotes/")
                .or_else(|| upstream_raw.strip_prefix("refs/heads/"))
                .unwrap_or(upstream_raw);
            let upstream = if upstream_clean.is_empty() {
                None
            } else {
                Some(upstream_clean.to_string())
            };
            let track = fields.next().unwrap_or("");
            let (ahead, behind) = parse_upstream_track(track);
            Some(BranchInfo {
                name,
                short_oid,
                is_remote,
                upstream,
                ahead,
                behind,
            })
        })
        .collect()
}

fn parse_upstream_track(track: &str) -> (usize, usize) {
    let inner = track.trim().trim_start_matches('[').trim_end_matches(']');
    let mut ahead = 0;
    let mut behind = 0;
    for part in inner.split(',') {
        let p = part.trim();
        if let Some(n) = p.strip_prefix("ahead ") {
            ahead = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = p.strip_prefix("behind ") {
            behind = n.trim().parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

fn map_status_code(ch: char) -> Option<ChangeKind> {
    match ch {
        'A' => Some(ChangeKind::Added),
        'M' => Some(ChangeKind::Modified),
        'D' => Some(ChangeKind::Deleted),
        'R' => Some(ChangeKind::Renamed),
        'C' => Some(ChangeKind::Copied),
        'U' => Some(ChangeKind::Conflicted),
        '?' => Some(ChangeKind::Untracked),
        _ => None,
    }
}

/// Parse combined `git show --root --format=%H%x1f%P%x1f%an%x1f%ct%x1f%s%x1f%b%x1e --name-status -z` output.
pub fn parse_combined_commit_details(raw: &str, fallback_oid: &str) -> CommitDetails {
    let (meta_part, files_part) = match raw.split_once('\x1e') {
        Some((m, f)) => (m, f.trim_start_matches(['\n', '\r', '\0'])),
        None => (raw, ""),
    };
    let mut fields = meta_part.split('\x1f');
    let full_oid = fields.next().unwrap_or(fallback_oid).trim().to_string();
    let parents = fields
        .next()
        .unwrap_or("")
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
    let author = fields.next().unwrap_or("").trim().to_string();
    let timestamp = fields
        .next()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let summary = fields.next().unwrap_or("").trim().to_string();
    let body = fields.next().unwrap_or("").trim().to_string();
    let files = if files_part.is_empty() {
        Vec::new()
    } else {
        parse_diff_tree_name_status_z(files_part)
    };
    CommitDetails {
        oid: full_oid,
        parents,
        author,
        timestamp,
        summary,
        body,
        files,
        merge_conflicts: Vec::new(),
        merge_parents: Vec::new(),
    }
}

pub fn parse_diff_tree_name_status_z(raw: &str) -> Vec<CommitFileChange> {
    let mut files = Vec::new();
    let mut parts = raw.split('\0').filter(|s| !s.is_empty());
    while let Some(status_raw) = parts.next() {
        let code = status_raw.chars().next().unwrap_or('M');
        let status = map_status_code(code).unwrap_or(ChangeKind::Modified);
        if code == 'R' || code == 'C' {
            let Some(orig) = parts.next() else { break };
            let Some(new_path) = parts.next() else { break };
            files.push(CommitFileChange {
                status,
                path: new_path.to_string(),
                original_path: Some(orig.to_string()),
            });
        } else {
            let Some(path) = parts.next() else { break };
            files.push(CommitFileChange {
                status,
                path: path.to_string(),
                original_path: None,
            });
        }
    }
    files
}

pub fn parse_status_porcelain_z(raw: &str) -> Vec<FileStatusEntry> {
    let mut entries = Vec::new();
    let mut parts = raw.split('\0').filter(|s| !s.is_empty());

    while let Some(rec) = parts.next() {
        if rec.len() < 4 {
            continue;
        }
        let mut chars = rec.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        let path = rec[3..].to_string();

        let (staged, unstaged, original_path) = if x == '?' && y == '?' {
            (None, Some(ChangeKind::Untracked), None)
        } else if x == '!' && y == '!' {
            (None, Some(ChangeKind::Ignored), None)
        } else if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
            (
                Some(ChangeKind::Conflicted),
                Some(ChangeKind::Conflicted),
                None,
            )
        } else {
            let orig = if x == 'R' || x == 'C' {
                parts.next().map(ToOwned::to_owned)
            } else {
                None
            };
            (map_status_code(x), map_status_code(y), orig)
        };

        entries.push(FileStatusEntry {
            path,
            original_path,
            staged,
            unstaged,
        });
    }

    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn clamps_pool_workers_to_budget() {
        assert_eq!(GitReadPool::new(0).max_workers(), 1);
        assert_eq!(GitReadPool::new(3).max_workers(), 3);
        assert_eq!(GitReadPool::new(32).max_workers(), MAX_GIT_READ_WORKERS);
    }

    #[test]
    fn parses_commit_log_with_special_chars() {
        let raw = "abc123\x1fp1 p2\x1fMerge feat | \"quoted\"\x1fAlice\x1f1700000000\x1e\n";
        let commits = parse_commit_log(raw);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].oid, "abc123");
        assert_eq!(commits[0].parents, vec!["p1", "p2"]);
        assert_eq!(commits[0].summary, "Merge feat | \"quoted\"");
        assert_eq!(commits[0].author, "Alice");
        assert_eq!(commits[0].timestamp, 1700000000);
    }

    #[test]
    fn parses_branches_and_tracking() {
        let raw = "refs/heads/main\x1fmain\x1f1a2b3c4\x1forigin/main\x1f[ahead 2, behind 1]\n\
                   refs/remotes/origin/HEAD\x1forigin\x1f1a2b3c4\x1f\x1f\n\
                   refs/remotes/origin/main\x1forigin/main\x1f1a2b3c4\x1f\x1f\n";
        let branches = parse_branches(raw);
        assert_eq!(branches.len(), 2);
        assert!(!branches[0].is_remote);
        assert_eq!(branches[0].ahead, 2);
        assert_eq!(branches[0].behind, 1);
        assert!(branches[1].is_remote);
        assert_eq!(branches[1].name, "origin/main");
    }

    #[test]
    fn parses_status_porcelain_z_with_rename_and_untracked() {
        let raw = "R  new_name.rs\0old_name.rs\0 M src/lib.rs\0?? notes.txt\0";
        let entries = parse_status_porcelain_z(raw);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].staged, Some(ChangeKind::Renamed));
        assert_eq!(entries[0].original_path.as_deref(), Some("old_name.rs"));
        assert_eq!(entries[1].unstaged, Some(ChangeKind::Modified));
        assert_eq!(entries[2].unstaged, Some(ChangeKind::Untracked));
    }

    #[test]
    fn parses_ignored_entries_in_status_porcelain_z() {
        let raw = "!! target/\0 M src/a.rs\0?? new.txt\0";
        let entries = parse_status_porcelain_z(raw);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, "target/");
        assert_eq!(entries[0].staged, None);
        assert_eq!(entries[0].unstaged, Some(ChangeKind::Ignored));
        assert_eq!(entries[1].unstaged, Some(ChangeKind::Modified));
        assert_eq!(entries[2].unstaged, Some(ChangeKind::Untracked));
    }

    #[tokio::test]
    async fn read_status_with_options_only_returns_ignored_when_requested() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(dir.path().join(".gitignore"), "*.log\n").unwrap();
        run_git(dir.path(), &["add", ".gitignore"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "add gitignore"])
            .await
            .unwrap();
        fs::write(dir.path().join("ignored.log"), "noise\n").unwrap();
        fs::write(dir.path().join("visible.txt"), "hi\n").unwrap();

        let pool = GitReadPool::default();
        let default_status = pool
            .read_status_with_options(dir.path(), false)
            .await
            .unwrap();
        assert_eq!(default_status.len(), 1);
        assert_eq!(default_status[0].path, "visible.txt");

        let with_ignored = pool
            .read_status_with_options(dir.path(), true)
            .await
            .unwrap();
        let ignored: Vec<_> = with_ignored
            .iter()
            .filter(|e| e.unstaged == Some(ChangeKind::Ignored))
            .collect();
        assert_eq!(ignored.len(), 1);
        assert_eq!(ignored[0].path, "ignored.log");
    }

    #[tokio::test]
    async fn reads_commits_branches_and_status_from_real_repo() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(dir.path().join("README.md"), "# Graft\n").unwrap();
        run_git(dir.path(), &["add", "README.md"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "initial commit"])
            .await
            .unwrap();
        fs::write(dir.path().join("dirty.txt"), "wip\n").unwrap();

        let pool = GitReadPool::default();
        let commits = pool.load_commit_log(dir.path(), 0, 50).await.unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].summary, "initial commit");

        let branches = pool.list_branches(dir.path()).await.unwrap();
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].name, "main");

        let status = pool.read_status(dir.path()).await.unwrap();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].path, "dirty.txt");
        assert_eq!(status[0].unstaged, Some(ChangeKind::Untracked));

        let wts = pool.list_worktrees(dir.path()).await.unwrap();
        assert_eq!(wts.len(), 1);
        assert!(wts[0].is_main);
    }

    #[tokio::test]
    async fn reads_index_vs_working_and_head_vs_index_for_partially_staged_mm_file() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("app.rs"), "fn a() {}\n\n\n\nfn b() {}\n").unwrap();
        run_git(dir.path(), &["add", "app.rs"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "init"])
            .await
            .unwrap();

        // Stage change to fn a(), then make an unstaged change to fn b() -> status MM.
        fs::write(
            dir.path().join("app.rs"),
            "fn a_staged() {}\n\n\n\nfn b() {}\n",
        )
        .unwrap();
        run_git(dir.path(), &["add", "app.rs"]).await.unwrap();
        fs::write(
            dir.path().join("app.rs"),
            "fn a_staged() {}\n\n\n\nfn b_unstaged() {}\n",
        )
        .unwrap();

        let pool = GitReadPool::default();
        let (idx_bytes, wt_bytes) = pool
            .read_index_working_pair(dir.path(), "app.rs")
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&idx_bytes).contains("fn a_staged()"));
        assert!(String::from_utf8_lossy(&idx_bytes).contains("fn b()"));
        assert!(String::from_utf8_lossy(&wt_bytes).contains("fn b_unstaged()"));

        let (head_bytes, staged_bytes) = pool
            .read_head_index_pair(dir.path(), "app.rs")
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&head_bytes).contains("fn a()"));
        assert!(String::from_utf8_lossy(&staged_bytes).contains("fn a_staged()"));
    }

    #[tokio::test]
    async fn reads_commit_details_and_file_blobs() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Alice"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "alice@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("lib.rs"), "pub fn v() -> u32 { 1 }\n").unwrap();
        run_git(dir.path(), &["add", "lib.rs"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "first"])
            .await
            .unwrap();

        fs::write(dir.path().join("lib.rs"), "pub fn v() -> u32 { 2 }\n").unwrap();
        run_git(dir.path(), &["add", "lib.rs"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "bump version"])
            .await
            .unwrap();

        let pool = GitReadPool::default();
        let log = pool.load_commit_log(dir.path(), 0, 5).await.unwrap();
        let details = pool
            .read_commit_details(dir.path(), &log[0].oid)
            .await
            .unwrap();
        assert_eq!(details.summary, "bump version");
        assert_eq!(details.files.len(), 1);
        assert_eq!(details.files[0].path, "lib.rs");

        let (old_b, new_b) = pool
            .read_commit_file_pair(dir.path(), &log[0].oid, "lib.rs")
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&old_b).contains("{ 1 }"));
        assert!(String::from_utf8_lossy(&new_b).contains("{ 2 }"));
    }

    #[tokio::test]
    async fn reads_merge_stages_on_real_conflict() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        fs::write(dir.path().join("c.txt"), "base\n").unwrap();
        run_git(dir.path(), &["add", "c.txt"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "base"])
            .await
            .unwrap();

        run_git(dir.path(), &["checkout", "-b", "feat"])
            .await
            .unwrap();
        fs::write(dir.path().join("c.txt"), "theirs\n").unwrap();
        run_git(dir.path(), &["add", "c.txt"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "theirs"])
            .await
            .unwrap();

        run_git(dir.path(), &["checkout", "main"]).await.unwrap();
        fs::write(dir.path().join("c.txt"), "ours\n").unwrap();
        run_git(dir.path(), &["add", "c.txt"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "ours"])
            .await
            .unwrap();

        let _ = run_git(dir.path(), &["merge", "feat"]).await.unwrap();
        let pool = GitReadPool::default();
        let stages = pool
            .read_merge_stages(dir.path(), "c.txt")
            .await
            .unwrap()
            .expect("merge stages");
        assert_eq!(stages.0, "base\n");
        assert_eq!(stages.1, "ours\n");
        assert_eq!(stages.2, "theirs\n");
    }

    #[tokio::test]
    async fn read_head_index_and_commit_preserve_non_utf8_raw_bytes() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        let raw_latin1: Vec<u8> = vec![0xFF, 0xFE, 0x80, 0x81, b'A', b'\n'];
        fs::write(dir.path().join("legacy.dat"), &raw_latin1).unwrap();
        run_git(dir.path(), &["add", "legacy.dat"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "add raw non-utf8"])
            .await
            .unwrap();
        let oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        let pool = GitReadPool::default();
        let (head_b, idx_b) = pool
            .read_head_index_pair(dir.path(), "legacy.dat")
            .await
            .unwrap();
        assert_eq!(head_b, raw_latin1);
        assert_eq!(idx_b, raw_latin1);

        let (_, commit_b) = pool
            .read_commit_file_pair(dir.path(), &oid, "legacy.dat")
            .await
            .unwrap();
        assert_eq!(commit_b, raw_latin1);
    }

    #[tokio::test]
    async fn streams_commit_log_in_chunks_matching_full_log() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        for i in 0..7 {
            fs::write(dir.path().join("f.txt"), format!("rev {i}\n")).unwrap();
            run_git(dir.path(), &["add", "f.txt"]).await.unwrap();
            run_git(dir.path(), &["commit", "-m", &format!("commit {i}")])
                .await
                .unwrap();
        }

        let pool = GitReadPool::default();
        let expected = pool.load_commit_log(dir.path(), 0, 10).await.unwrap();
        assert_eq!(expected.len(), 7);

        let (tx, mut rx) = mpsc::unbounded_channel();
        let total = pool
            .load_commit_log_streaming(dir.path(), 0, 10, 3, tx)
            .await
            .unwrap();
        assert_eq!(total, 7);

        let mut chunk_sizes = Vec::new();
        let mut streamed = Vec::new();
        while let Some(batch) = rx.recv().await {
            chunk_sizes.push(batch.len());
            streamed.extend(batch);
        }
        assert_eq!(chunk_sizes, vec![3, 3, 1]);
        assert_eq!(streamed.len(), expected.len());
        for (a, b) in streamed.iter().zip(expected.iter()) {
            assert_eq!(a.oid, b.oid);
            assert_eq!(a.summary, b.summary);
        }
    }

    #[test]
    fn parse_branches_ignores_disambiguated_heads_prefix_when_ref_is_ambiguous() {
        let raw = "refs/heads/release\x1fheads/release\x1f1a2b3c4\x1frefs/remotes/origin/release\x1f[behind 44]\n\
                   refs/remotes/origin/release\x1fremotes/origin/release\x1f9e8d7c6\x1f\x1f\n";
        let branches = parse_branches(raw);
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].name, "release");
        assert!(!branches[0].is_remote);
        assert_eq!(branches[0].upstream.as_deref(), Some("origin/release"));
        assert_eq!(branches[0].behind, 44);
        assert_eq!(branches[1].name, "origin/release");
        assert!(branches[1].is_remote);
    }

    #[tokio::test]
    async fn list_branches_keeps_canonical_name_when_tag_shares_branch_name() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "release"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        fs::write(dir.path().join("README.md"), "# Release\n").unwrap();
        run_git(dir.path(), &["add", "README.md"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "initial"])
            .await
            .unwrap();
        // Create a tag with the exact same name as the branch (`refs/tags/release`),
        // which causes `git for-each-ref %(refname:short)` to emit `heads/release`.
        run_git(dir.path(), &["tag", "release"]).await.unwrap();

        let pool = GitReadPool::default();
        let branches = pool.list_branches(dir.path()).await.unwrap();
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].name, "release");
        assert!(!branches[0].is_remote);
    }

    #[tokio::test]
    async fn read_commit_details_populates_merge_parents_and_conflicts() {
        let dir = tempdir().expect("tempdir");
        run_git(dir.path(), &["init", "-b", "main"]).await.unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"])
            .await
            .unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"])
            .await
            .unwrap();

        // Base commit
        fs::write(dir.path().join("shared.txt"), "base\n").unwrap();
        run_git(dir.path(), &["add", "."]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "base commit"])
            .await
            .unwrap();

        // Feature branch adding `feat.txt` (clean merge)
        run_git(dir.path(), &["checkout", "-b", "feat"])
            .await
            .unwrap();
        fs::write(dir.path().join("feat.txt"), "feature line\n").unwrap();
        run_git(dir.path(), &["add", "."]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "add feat file"])
            .await
            .unwrap();

        // Main branch adding `main.txt`
        run_git(dir.path(), &["checkout", "main"]).await.unwrap();
        fs::write(dir.path().join("main.txt"), "main line\n").unwrap();
        run_git(dir.path(), &["add", "."]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "add main file"])
            .await
            .unwrap();

        // Clean merge commit
        run_git(
            dir.path(),
            &["merge", "--no-ff", "feat", "-m", "Merge feat into main"],
        )
        .await
        .unwrap();
        let clean_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        let pool = GitReadPool::default();
        let clean_details = pool
            .read_commit_details(dir.path(), &clean_oid)
            .await
            .unwrap();
        assert_eq!(clean_details.parents.len(), 2);
        assert!(clean_details.merge_conflicts.is_empty());
        assert_eq!(clean_details.merge_parents.len(), 2);
        assert_eq!(
            clean_details.merge_parents[0].parent_summary,
            "add main file"
        );
        assert_eq!(clean_details.merge_parents[0].files.len(), 1);
        assert_eq!(clean_details.merge_parents[0].files[0].path, "feat.txt");
        assert_eq!(
            clean_details.merge_parents[1].parent_summary,
            "add feat file"
        );
        assert_eq!(clean_details.merge_parents[1].files.len(), 1);
        assert_eq!(clean_details.merge_parents[1].files[0].path, "main.txt");
        assert_eq!(clean_details.files, clean_details.merge_parents[0].files);

        // Diff against Parent 2 for `main.txt` returns (empty, "main line\n")
        let (old_p2, new_p2) = pool
            .read_commit_file_pair_against_parent(
                dir.path(),
                Some(&clean_details.merge_parents[1].parent_oid),
                &clean_oid,
                "main.txt",
                None,
            )
            .await
            .unwrap();
        assert!(old_p2.is_empty());
        assert_eq!(String::from_utf8_lossy(&new_p2), "main line\n");

        // Verify renamed file diffs fetch `<parent_oid>:<original_path>` vs `<oid>:<path>`.
        fs::rename(
            dir.path().join("feat.txt"),
            dir.path().join("feat_renamed.txt"),
        )
        .unwrap();
        fs::write(
            dir.path().join("feat_renamed.txt"),
            "feature line\nsecond line\n",
        )
        .unwrap();
        run_git(dir.path(), &["add", "-A"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "rename feat"])
            .await
            .unwrap();
        let rename_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();
        let (old_ren, new_ren) = pool
            .read_commit_file_pair_against_parent(
                dir.path(),
                None,
                &rename_oid,
                "feat_renamed.txt",
                Some("feat.txt"),
            )
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&old_ren), "feature line\n");
        assert_eq!(
            String::from_utf8_lossy(&new_ren),
            "feature line\nsecond line\n"
        );

        // Now create a conflicted merge commit on `shared.txt`
        run_git(dir.path(), &["checkout", "-b", "conflict-side"])
            .await
            .unwrap();
        fs::write(dir.path().join("shared.txt"), "from side\n").unwrap();
        run_git(dir.path(), &["add", "."]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "side edit"])
            .await
            .unwrap();
        run_git(dir.path(), &["checkout", "main"]).await.unwrap();
        fs::write(dir.path().join("shared.txt"), "from main\n").unwrap();
        run_git(dir.path(), &["add", "."]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "main edit"])
            .await
            .unwrap();
        let _ = run_git(dir.path(), &["merge", "conflict-side"]).await;
        fs::write(dir.path().join("shared.txt"), "resolved both\n").unwrap();
        run_git(dir.path(), &["add", "shared.txt"]).await.unwrap();
        run_git(dir.path(), &["commit", "-m", "Merge conflict-side"])
            .await
            .unwrap();
        let conflict_oid = run_git(dir.path(), &["rev-parse", "HEAD"])
            .await
            .unwrap()
            .stdout
            .trim()
            .to_string();

        let conflict_details = pool
            .read_commit_details(dir.path(), &conflict_oid)
            .await
            .unwrap();
        assert_eq!(conflict_details.merge_conflicts.len(), 1);
        assert_eq!(conflict_details.merge_conflicts[0].path, "shared.txt");
    }
}
