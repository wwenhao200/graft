// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result};
use std::path::Path;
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
