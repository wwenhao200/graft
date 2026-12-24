// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result};
use std::path::Path;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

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

/// Execute system `git` CLI returning raw `stdout` bytes without UTF-8 lossy conversion
/// so binary / non-UTF-8 blobs remain intact for accurate detection.
pub async fn run_git_bytes(cwd: &Path, args: &[&str]) -> Result<GitRawOutput> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0");

    #[cfg(target_os = "windows")]
    {
        cmd.arg("-c").arg("core.longpaths=true");
    }

    cmd.args(args);
    let output = cmd
        .output()
        .await
        .with_context(|| format!("Failed to spawn git with args {:?}", args))?;

    Ok(GitRawOutput {
        status_code: output.status.code().unwrap_or(-1),
        stdout: output.stdout,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Execute system `git` CLI with `LC_ALL=C` enforced so parsing is independent of OS locale.
pub async fn run_git(cwd: &Path, args: &[&str]) -> Result<GitOutput> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0");

    #[cfg(target_os = "windows")]
    {
        cmd.arg("-c").arg("core.longpaths=true");
    }

    cmd.args(args);
    let output = cmd
        .output()
        .await
        .with_context(|| format!("Failed to spawn git with args {:?}", args))?;

    Ok(GitOutput {
        status_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Execute system `git` CLI while piping `stdin_data` into its standard input (e.g., `git apply --cached -`).
pub async fn run_git_with_stdin(cwd: &Path, args: &[&str], stdin_data: &str) -> Result<GitOutput> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        cmd.arg("-c").arg("core.longpaths=true");
    }

    cmd.args(args);
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn git with stdin args {:?}", args))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stdin_data.as_bytes()).await?;
        stdin.shutdown().await?;
    }

    let output = child.wait_with_output().await?;
    Ok(GitOutput {
        status_code: output.status.code().unwrap_or(-1),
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
}
