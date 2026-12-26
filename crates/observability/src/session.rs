// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Session lifecycle, anonymous install ID, and unclean-exit / native-crash detection.

use crate::schema::SessionMetadata;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const INSTALL_ID_FILE: &str = "install.id";
const ACTIVE_SESSION_FILE: &str = "session.active.json";
const SESSION_STATS_FILE: &str = "session_stats.json";

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Generate a pseudo-random UUIDv4-formatted identifier using time, PID, and atomic counter entropy.
pub fn generate_id(prefix: &str) -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(prefix.as_bytes());
    hasher.update(now_unix_ms().to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(seq.to_le_bytes());
    let stack_addr = (&seq as *const u64) as usize;
    hasher.update(stack_addr.to_le_bytes());
    let b = hasher.finalize();
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-4{:01x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3],
        b[4], b[5],
        b[6] & 0x0f, b[7],
        (b[8] & 0x3f) | 0x80, b[9],
        b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ActiveSessionMarker {
    session_id: String,
    pid: u32,
    app_version: String,
    started_at_ms: u64,
    last_heartbeat_at_ms: u64,
    last_active_view: String,
    last_rss_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UncleanExitInfo {
    pub prev_session_id: String,
    pub prev_version: String,
    pub started_at_ms: u64,
    pub last_heartbeat_at_ms: u64,
    pub last_active_view: String,
    pub last_rss_mb: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionStats {
    pub total_sessions: u64,
    pub clean_exits: u64,
    pub panic_exits: u64,
    pub unclean_exits: u64,
}

impl SessionStats {
    /// Fraction of completed sessions that exited cleanly (`0.0..=1.0`). Returns `1.0` when empty.
    pub fn crash_free_rate(&self) -> f64 {
        let completed = self
            .clean_exits
            .saturating_add(self.panic_exits)
            .saturating_add(self.unclean_exits);
        if completed == 0 {
            1.0
        } else {
            self.clean_exits as f64 / completed as f64
        }
    }
}

pub struct SessionManager {
    logs_dir: PathBuf,
    install_id: String,
    session_id: String,
    app_version: String,
    started_instant: Instant,
    started_at_ms: u64,
    stats: Mutex<SessionStats>,
    closed: AtomicBool,
}

impl SessionManager {
    /// Start a new session, returning `(SessionManager, Option<UncleanExitInfo>)` if a previous
    /// session terminated without running its clean shutdown or panic handler.
    pub fn start(logs_dir: &Path, app_version: &str) -> (Self, Option<UncleanExitInfo>) {
        let _ = fs::create_dir_all(logs_dir);
        let install_id = load_or_create_install_id(&logs_dir.join(INSTALL_ID_FILE));
        let stats_path = logs_dir.join(SESSION_STATS_FILE);
        let active_path = logs_dir.join(ACTIVE_SESSION_FILE);

        let mut stats = load_json_or_default::<SessionStats>(&stats_path);
        let mut unclean_exit: Option<UncleanExitInfo> = None;

        if let Ok(raw) = fs::read_to_string(&active_path) {
            if let Ok(prev) = serde_json::from_str::<ActiveSessionMarker>(&raw) {
                if !is_pid_alive(prev.pid) {
                    stats.unclean_exits = stats.unclean_exits.saturating_add(1);
                    unclean_exit = Some(UncleanExitInfo {
                        prev_session_id: prev.session_id,
                        prev_version: prev.app_version,
                        started_at_ms: prev.started_at_ms,
                        last_heartbeat_at_ms: prev.last_heartbeat_at_ms,
                        last_active_view: prev.last_active_view,
                        last_rss_mb: prev.last_rss_mb,
                    });
                }
            }
        }

        stats.total_sessions = stats.total_sessions.saturating_add(1);
        write_json_best_effort(&stats_path, &stats);

        let session_id = generate_id("session");
        let started_at_ms = now_unix_ms();
        let marker = ActiveSessionMarker {
            session_id: session_id.clone(),
            pid: std::process::id(),
            app_version: app_version.to_string(),
            started_at_ms,
            last_heartbeat_at_ms: started_at_ms,
            last_active_view: "startup".to_string(),
            last_rss_mb: 0,
        };
        write_json_best_effort(&active_path, &marker);

        let manager = Self {
            logs_dir: logs_dir.to_path_buf(),
            install_id,
            session_id,
            app_version: app_version.to_string(),
            started_instant: Instant::now(),
            started_at_ms,
            stats: Mutex::new(stats),
            closed: AtomicBool::new(false),
        };
        (manager, unclean_exit)
    }

    pub fn metadata(&self) -> SessionMetadata {
        SessionMetadata {
            install_id: self.install_id.clone(),
            session_id: self.session_id.clone(),
            uptime_ms: self.started_instant.elapsed().as_millis() as u64,
        }
    }

    pub fn uptime_ms(&self) -> u64 {
        self.started_instant.elapsed().as_millis() as u64
    }

    pub fn stats(&self) -> SessionStats {
        self.stats
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Update the active session heartbeat on disk with the latest view name and memory usage.
    pub fn heartbeat(&self, active_view: &str, rss_mb: u32) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let marker = ActiveSessionMarker {
            session_id: self.session_id.clone(),
            pid: std::process::id(),
            app_version: self.app_version.clone(),
            started_at_ms: self.started_at_ms,
            last_heartbeat_at_ms: now_unix_ms(),
            last_active_view: active_view.to_string(),
            last_rss_mb: rss_mb,
        };
        write_json_best_effort(&self.logs_dir.join(ACTIVE_SESSION_FILE), &marker);
    }

    /// Mark this session as terminated by a handled Rust panic so the next startup does not
    /// double-count it as an unclean native crash.
    pub fn record_panic_exit(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(mut guard) = self.stats.lock() {
            guard.panic_exits = guard.panic_exits.saturating_add(1);
            write_json_best_effort(&self.logs_dir.join(SESSION_STATS_FILE), &*guard);
        }
        self.remove_active_marker_if_owned();
    }

    /// Mark this session as cleanly closed and remove `session.active.json` if still owned by this session.
    pub fn finish_clean(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(mut guard) = self.stats.lock() {
            guard.clean_exits = guard.clean_exits.saturating_add(1);
            write_json_best_effort(&self.logs_dir.join(SESSION_STATS_FILE), &*guard);
        }
        self.remove_active_marker_if_owned();
    }

    fn remove_active_marker_if_owned(&self) {
        let active_path = self.logs_dir.join(ACTIVE_SESSION_FILE);
        let owned = fs::read_to_string(&active_path)
            .ok()
            .and_then(|s| serde_json::from_str::<ActiveSessionMarker>(&s).ok())
            .map(|m| m.session_id == self.session_id)
            .unwrap_or(true);
        if owned {
            let _ = fs::remove_file(active_path);
        }
    }
}

fn load_or_create_install_id(path: &Path) -> String {
    if let Ok(existing) = fs::read_to_string(path) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() && trimmed.len() <= 64 {
            return trimmed.to_string();
        }
    }
    let id = generate_id("install");
    let _ = fs::write(path, &id);
    id
}

fn load_json_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<T>(&s).ok())
        .unwrap_or_default()
}

fn write_json_best_effort<T: Serialize>(path: &Path, value: &T) {
    if let Ok(text) = serde_json::to_string_pretty(value) {
        let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(
            "{}.{}.{}.tmp",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("graft"),
            std::process::id(),
            seq
        );
        let tmp = path.with_file_name(tmp_name);
        if fs::write(&tmp, text.as_bytes()).is_ok() {
            if fs::rename(&tmp, path).is_err() {
                let _ = fs::write(path, text.as_bytes());
                let _ = fs::remove_file(&tmp);
            }
        }
    }
}

/// Check whether a process with `pid` is currently running on the host OS.
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, STILL_ACTIVE};
        use windows::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(handle) => {
                    let mut exit_code: u32 = 0;
                    let ok = GetExitCodeProcess(handle, &mut exit_code).is_ok();
                    let _ = CloseHandle(handle);
                    ok && exit_code == STILL_ACTIVE.0 as u32
                }
                Err(err) => err.code() == ERROR_ACCESS_DENIED.to_hresult(),
            }
        }
    }

    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let res = unsafe { kill(pid as i32, 0) };
        if res == 0 {
            true
        } else {
            // EPERM (1) means the process exists even if we cannot signal it.
            std::io::Error::last_os_error().raw_os_error() == Some(1)
        }
    }

    #[cfg(not(any(target_os = "windows", unix)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn clean_start_and_finish_increments_clean_exits() {
        let dir = tempdir().expect("tempdir");
        let (mgr, unclean) = SessionManager::start(dir.path(), "0.1.2");
        assert!(unclean.is_none());
        assert!(dir.path().join(ACTIVE_SESSION_FILE).exists());

        mgr.heartbeat("git_log", 128);
        mgr.finish_clean();
        assert!(!dir.path().join(ACTIVE_SESSION_FILE).exists());

        // Calling finish_clean twice is idempotent
        mgr.finish_clean();

        let (mgr2, unclean2) = SessionManager::start(dir.path(), "0.1.2");
        assert!(unclean2.is_none());
        let stats = mgr2.stats();
        assert_eq!(stats.clean_exits, 1);
        assert_eq!(stats.unclean_exits, 0);
        assert!((stats.crash_free_rate() - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn stale_dead_pid_triggers_unclean_exit() {
        let dir = tempdir().expect("tempdir");
        let stale = ActiveSessionMarker {
            session_id: "sess-dead".to_string(),
            pid: u32::MAX - 1,
            app_version: "0.1.1".to_string(),
            started_at_ms: 1000,
            last_heartbeat_at_ms: 2500,
            last_active_view: "diff_detached".to_string(),
            last_rss_mb: 312,
        };
        write_json_best_effort(&dir.path().join(ACTIVE_SESSION_FILE), &stale);

        let (mgr, unclean) = SessionManager::start(dir.path(), "0.1.2");
        let info = unclean.expect("should detect unclean exit for dead PID");
        assert_eq!(info.prev_session_id, "sess-dead");
        assert_eq!(info.last_active_view, "diff_detached");
        assert_eq!(info.last_rss_mb, 312);
        assert_eq!(mgr.stats().unclean_exits, 1);
    }

    #[test]
    fn live_pid_does_not_trigger_false_unclean_exit() {
        let dir = tempdir().expect("tempdir");
        let live = ActiveSessionMarker {
            session_id: "sess-live".to_string(),
            pid: std::process::id(),
            app_version: "0.1.2".to_string(),
            started_at_ms: 1000,
            last_heartbeat_at_ms: 2500,
            last_active_view: "workbench".to_string(),
            last_rss_mb: 90,
        };
        write_json_best_effort(&dir.path().join(ACTIVE_SESSION_FILE), &live);

        let (mgr, unclean) = SessionManager::start(dir.path(), "0.1.2");
        assert!(unclean.is_none());
        assert_eq!(mgr.stats().unclean_exits, 0);
    }

    #[test]
    fn corrupted_json_files_degrade_gracefully() {
        let dir = tempdir().expect("tempdir");
        fs::write(dir.path().join(ACTIVE_SESSION_FILE), "{not valid json").expect("write active");
        fs::write(dir.path().join(SESSION_STATS_FILE), "broken").expect("write stats");

        let (mgr, unclean) = SessionManager::start(dir.path(), "0.1.2");
        assert!(unclean.is_none());
        assert_eq!(mgr.stats().total_sessions, 1);
        assert_eq!(mgr.stats().unclean_exits, 0);
    }

    #[test]
    fn panic_exit_is_mutually_exclusive_with_finish_clean_and_install_id_persists() {
        let dir = tempdir().expect("tempdir");
        let (mgr1, _) = SessionManager::start(dir.path(), "0.1.2");
        let id1 = mgr1.metadata().install_id;
        assert_eq!(id1.len(), 36);

        mgr1.record_panic_exit();
        mgr1.finish_clean(); // must not double-count
        assert_eq!(mgr1.stats().panic_exits, 1);
        assert_eq!(mgr1.stats().clean_exits, 0);
        assert!((mgr1.stats().crash_free_rate() - 0.0).abs() < f64::EPSILON);

        let (mgr2, unclean) = SessionManager::start(dir.path(), "0.1.2");
        assert!(unclean.is_none());
        assert_eq!(mgr2.metadata().install_id, id1);
        assert!(!is_pid_alive(u32::MAX));
        assert!(!is_pid_alive(0));
    }
}
