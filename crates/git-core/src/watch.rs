// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Directories ignored by the multi-worktree watcher to avoid CPU spikes and feedback loops.
const IGNORED_COMPONENTS: &[&str] = &[
    "target",
    "node_modules",
    "dist",
    "build",
    ".next",
    "__pycache__",
    ".idea",
    ".vscode",
];

/// Return true if a filesystem event path belongs to Git metadata that can change
/// branches, worktrees, or commit history (as opposed to working-tree source edits).
pub fn is_git_meta_watch_path(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('\\', "/");
    let Some(idx) = text.find("/.git/") else {
        return false;
    };
    let rel = &text[idx + "/.git/".len()..];
    matches!(
        rel,
        "HEAD"
            | "ORIG_HEAD"
            | "FETCH_HEAD"
            | "MERGE_HEAD"
            | "REBASE_HEAD"
            | "CHERRY_PICK_HEAD"
            | "REVERT_HEAD"
            | "packed-refs"
    ) || rel.starts_with("refs/")
        || rel.starts_with("logs/")
        || rel.starts_with("worktrees/")
}

/// Return true if a filesystem event path should be ignored by Graft's watcher.
pub fn should_ignore_watch_path(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.contains("/.git/objects/") || text.ends_with("/.git/objects") {
        return true;
    }
    if text.ends_with(".lock") {
        return true;
    }
    for component in path.components() {
        let name = component.as_os_str().to_string_lossy();
        if IGNORED_COMPONENTS.iter().any(|c| *c == name.as_ref()) {
            return true;
        }
    }
    false
}

/// Event-driven single-flight debounce coalescer for multi-worktree refreshes.
#[derive(Debug)]
pub struct RefreshCoalescer {
    debounce_window: Duration,
    pending_since: Option<Instant>,
    in_flight: bool,
    dirty_while_in_flight: bool,
}

impl Default for RefreshCoalescer {
    fn default() -> Self {
        Self::new(Duration::from_millis(200))
    }
}

impl RefreshCoalescer {
    pub fn new(debounce_window: Duration) -> Self {
        Self {
            debounce_window,
            pending_since: None,
            in_flight: false,
            dirty_while_in_flight: false,
        }
    }

    pub fn notify_event(&mut self, now: Instant) {
        if self.in_flight {
            self.dirty_while_in_flight = true;
        } else {
            self.pending_since.get_or_insert(now);
        }
    }

    /// Returns true when the debounce window has elapsed and no refresh is already running.
    pub fn should_start_refresh(&mut self, now: Instant) -> bool {
        if self.in_flight {
            return false;
        }
        if let Some(since) = self.pending_since
            && now.duration_since(since) >= self.debounce_window
        {
            self.pending_since = None;
            self.in_flight = true;
            return true;
        }
        false
    }

    pub fn finish_refresh(&mut self, now: Instant) {
        self.in_flight = false;
        if self.dirty_while_in_flight {
            self.dirty_while_in_flight = false;
            self.pending_since = Some(now);
        }
    }
}

/// Compute a lightweight metadata fingerprint (mtime + len) of `.git/HEAD`, `.git/index`,
/// and top-level/first-level non-ignored files to detect external edits without spamming git.
pub fn compute_repo_fingerprint(repo_root: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    let probe_paths = [
        repo_root.join(".git").join("HEAD"),
        repo_root.join(".git").join("index"),
        repo_root.join(".git").join("FETCH_HEAD"),
        repo_root.join(".git").join("MERGE_HEAD"),
    ];
    for p in &probe_paths {
        hash_path_meta(p, &mut hasher);
    }
    hash_dir_shallow(repo_root, 2, &mut hasher);
    hasher.finish()
}

fn hash_path_meta(path: &Path, hasher: &mut DefaultHasher) {
    if let Ok(meta) = std::fs::metadata(path) {
        path.to_string_lossy().hash(hasher);
        meta.len().hash(hasher);
        if let Ok(mtime) = meta.modified()
            && let Ok(dur) = mtime.duration_since(UNIX_EPOCH)
        {
            dur.as_secs().hash(hasher);
            dur.subsec_nanos().hash(hasher);
        }
    }
}

fn hash_dir_shallow(dir: &Path, depth: usize, hasher: &mut DefaultHasher) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && name == ".git"
        {
            continue;
        }
        if should_ignore_watch_path(&path) {
            continue;
        }
        hash_path_meta(&path, hasher);
        if path.is_dir() && depth > 1 {
            hash_dir_shallow(&path, depth - 1, hasher);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_build_and_git_object_paths() {
        assert!(should_ignore_watch_path(Path::new(
            "E:/repo/.git/objects/ab/1234"
        )));
        assert!(should_ignore_watch_path(Path::new(
            "E:/repo/target/debug/graft.exe"
        )));
        assert!(should_ignore_watch_path(Path::new(
            "E:/repo/node_modules/pkg/index.js"
        )));
        assert!(should_ignore_watch_path(Path::new(
            "E:/repo/.idea/workspace.xml"
        )));
        assert!(should_ignore_watch_path(Path::new(
            "E:/repo/.vscode/settings.json"
        )));
        assert!(!should_ignore_watch_path(Path::new(
            "E:/repo/crates/app/src/main.rs"
        )));
    }

    #[test]
    fn classifies_git_meta_vs_working_tree_paths() {
        assert!(is_git_meta_watch_path(Path::new("E:/repo/.git/HEAD")));
        assert!(is_git_meta_watch_path(Path::new(
            "E:/repo/.git/refs/heads/main"
        )));
        assert!(is_git_meta_watch_path(Path::new(
            "E:/repo/.git/packed-refs"
        )));
        assert!(!is_git_meta_watch_path(Path::new(
            "E:/repo/crates/app/src/main.rs"
        )));
        assert!(!is_git_meta_watch_path(Path::new("E:/repo/.git/index")));
    }

    #[test]
    fn coalesces_bursts_and_requeues_single_flight() {
        let mut c = RefreshCoalescer::new(Duration::from_millis(200));
        let t0 = Instant::now();
        c.notify_event(t0);
        c.notify_event(t0 + Duration::from_millis(50));
        assert!(!c.should_start_refresh(t0 + Duration::from_millis(100)));
        assert!(c.should_start_refresh(t0 + Duration::from_millis(210)));

        // Events arriving during an active refresh are queued for one follow-up pass.
        c.notify_event(t0 + Duration::from_millis(220));
        assert!(!c.should_start_refresh(t0 + Duration::from_millis(500)));

        c.finish_refresh(t0 + Duration::from_millis(510));
        assert!(c.should_start_refresh(t0 + Duration::from_millis(720)));
    }
}
