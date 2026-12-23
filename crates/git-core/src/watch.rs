// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::path::Path;
use std::time::{Duration, Instant};

/// Directories ignored by the multi-worktree watcher to avoid CPU spikes and feedback loops.
const IGNORED_COMPONENTS: &[&str] = &[
    "target",
    "node_modules",
    "dist",
    "build",
    ".next",
    "__pycache__",
];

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
        assert!(!should_ignore_watch_path(Path::new(
            "E:/repo/crates/app/src/main.rs"
        )));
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
