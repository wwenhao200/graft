// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result};
use graft_observability::schema::OpCategory;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Instant;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

struct ActiveGitOpGuard;

impl ActiveGitOpGuard {
    fn enter() -> Self {
        graft_observability::inc_active_git_ops();
        Self
    }
}

impl Drop for ActiveGitOpGuard {
    fn drop(&mut self) {
        graft_observability::dec_active_git_ops();
    }
}

/// Extract the Git subcommand name (never arguments or file paths) for privacy-safe metrics.
fn extract_git_subcommand<'a>(args: &[&'a str]) -> &'a str {
    let mut skip_next = false;
    for &arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(arg, "-C" | "-c" | "--git-dir" | "--work-tree") {
            skip_next = true;
            continue;
        }
        if !arg.starts_with('-') && !arg.is_empty() {
            return arg;
        }
    }
    "unknown"
}

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn configure_git_command(cmd: &mut Command, cwd: &Path) {
    cmd.current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0");

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.arg("-c").arg("core.longpaths=true");
    }
}

fn configure_std_git_command(cmd: &mut std::process::Command, cwd: &Path) {
    cmd.current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0");

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.arg("-c").arg("core.longpaths=true");
    }
}

#[derive(Debug, Clone)]
pub struct GitOutput {
    pub status_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl GitOutput {
    pub fn success(&self) -> bool {
        self.status_code == 0
    }
}

#[derive(Debug, Clone)]
pub struct GitRawOutput {
    pub status_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl GitRawOutput {
    pub fn success(&self) -> bool {
        self.status_code == 0
    }
}

/// Resolve the Git working-tree top-level directory synchronously without flashing a console window.
/// Returns `None` if `dir` does not exist or is not inside a Git working tree.
pub fn resolve_git_toplevel_sync(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let mut cmd = std::process::Command::new("git");
    configure_std_git_command(&mut cmd, dir);
    cmd.args(["rev-parse", "--show-toplevel"]);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if raw.is_empty() {
        None
    } else {
        Some(PathBuf::from(raw))
    }
}

/// Resolve the Git working-tree top-level directory asynchronously without flashing a console window.
pub async fn resolve_git_toplevel(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let out = run_git(dir, &["rev-parse", "--show-toplevel"]).await.ok()?;
    if !out.success() {
        return None;
    }
    let raw = out.stdout.trim();
    if raw.is_empty() {
        None
    } else {
        Some(PathBuf::from(raw))
    }
}

/// Spawn system `git` CLI with piped stdout/stderr and `LC_ALL=C` for incremental streaming reads.
pub fn spawn_git_stdout(cwd: &Path, args: &[&str]) -> Result<tokio::process::Child> {
    let mut cmd = Command::new("git");
    configure_git_command(&mut cmd, cwd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.spawn()
        .with_context(|| format!("Failed to spawn streaming git with args {:?}", args))
}

/// Execute system `git` CLI returning raw `stdout` bytes without UTF-8 lossy conversion
/// so binary / non-UTF-8 blobs remain intact for accurate detection.
pub async fn run_git_bytes(cwd: &Path, args: &[&str]) -> Result<GitRawOutput> {
    let _guard = ActiveGitOpGuard::enter();
    let started = Instant::now();
    let subcmd = extract_git_subcommand(args);
    let mut cmd = Command::new("git");
    configure_git_command(&mut cmd, cwd);
    cmd.args(args);
    let output = cmd
        .output()
        .await
        .with_context(|| format!("Failed to spawn git with args {:?}", args))?;

    let status_code = output.status.code().unwrap_or(-1);
    graft_observability::record_op(
        OpCategory::Git,
        subcmd,
        started.elapsed().as_millis() as u64,
        status_code == 0,
        Some(output.stdout.len() as u64),
    );

    Ok(GitRawOutput {
        status_code,
        stdout: output.stdout,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Execute system `git` CLI with `LC_ALL=C` enforced so parsing is independent of OS locale.
pub async fn run_git(cwd: &Path, args: &[&str]) -> Result<GitOutput> {
    let _guard = ActiveGitOpGuard::enter();
    let started = Instant::now();
    let subcmd = extract_git_subcommand(args);
    let mut cmd = Command::new("git");
    configure_git_command(&mut cmd, cwd);
    cmd.args(args);
    let output = cmd
        .output()
        .await
        .with_context(|| format!("Failed to spawn git with args {:?}", args))?;

    let status_code = output.status.code().unwrap_or(-1);
    graft_observability::record_op(
        OpCategory::Git,
        subcmd,
        started.elapsed().as_millis() as u64,
        status_code == 0,
        Some(output.stdout.len() as u64),
    );

    Ok(GitOutput {
        status_code,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Execute system `git` CLI while piping `stdin_data` into its standard input (e.g., `git apply --cached -`).
pub async fn run_git_with_stdin(cwd: &Path, args: &[&str], stdin_data: &str) -> Result<GitOutput> {
    run_git_with_stdin_bytes(cwd, args, stdin_data.as_bytes()).await
}

/// Execute system `git` CLI while piping raw `stdin_bytes` into its standard input
/// (e.g., `git blame --porcelain --contents - -- <path>`).
pub async fn run_git_with_stdin_bytes(
    cwd: &Path,
    args: &[&str],
    stdin_bytes: &[u8],
) -> Result<GitOutput> {
    let _guard = ActiveGitOpGuard::enter();
    let started = Instant::now();
    let subcmd = extract_git_subcommand(args);
    let mut cmd = Command::new("git");
    configure_git_command(&mut cmd, cwd);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.args(args);
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn git with stdin args {:?}", args))?;

    let stdin_opt = child.stdin.take();
    let write_fut = async move {
        if let Some(mut stdin) = stdin_opt {
            if let Err(e) = stdin.write_all(stdin_bytes).await
                && e.kind() != std::io::ErrorKind::BrokenPipe
            {
                return Err(e);
            }
            if let Err(e) = stdin.shutdown().await
                && e.kind() != std::io::ErrorKind::BrokenPipe
            {
                return Err(e);
            }
        }
        Ok::<(), std::io::Error>(())
    };
    let (write_res, output_res) = tokio::join!(write_fut, child.wait_with_output());
    let output = output_res?;
    if output.status.success() {
        write_res?;
    }
    let status_code = output.status.code().unwrap_or(-1);
    graft_observability::record_op(
        OpCategory::Git,
        subcmd,
        started.elapsed().as_millis() as u64,
        status_code == 0,
        Some(output.stdout.len() as u64),
    );

    Ok(GitOutput {
        status_code,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn runs_git_init_and_worktree_list_in_temp_repo() {
        let dir = tempdir().expect("tempdir");
        let init = run_git(dir.path(), &["init", "-b", "main"])
            .await
            .expect("git init");
        assert!(init.success());

        let wt_list = run_git(dir.path(), &["worktree", "list", "--porcelain"])
            .await
            .expect("worktree list");
        assert!(wt_list.success());
        assert!(wt_list.stdout.contains("worktree "));
    }

    #[tokio::test]
    async fn resolves_git_toplevel_from_subdirectory_and_rejects_non_repo() {
        let non_repo = tempdir().expect("non-repo tempdir");
        assert!(resolve_git_toplevel_sync(non_repo.path()).is_none());
        assert!(resolve_git_toplevel(non_repo.path()).await.is_none());

        let repo = tempdir().expect("repo tempdir");
        assert!(
            run_git(repo.path(), &["init", "-b", "main"])
                .await
                .expect("git init")
                .success()
        );
        let nested = repo.path().join("src").join("nested");
        std::fs::create_dir_all(&nested).expect("mkdir nested");

        let sync_top = resolve_git_toplevel_sync(&nested).expect("sync toplevel");
        let async_top = resolve_git_toplevel(&nested).await.expect("async toplevel");
        assert_eq!(
            std::fs::canonicalize(&sync_top).expect("canon sync"),
            std::fs::canonicalize(repo.path()).expect("canon repo")
        );
        assert_eq!(
            std::fs::canonicalize(&async_top).expect("canon async"),
            std::fs::canonicalize(repo.path()).expect("canon repo")
        );
    }
}
