// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::backtrace::Backtrace;
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

const MAX_LOG_RETENTION_SECS: u64 = 7 * 24 * 3600;
const MAX_ACTIVE_LOG_BYTES: u64 = 5 * 1024 * 1024;
const MAX_BREADCRUMBS: usize = 40;

static PROCESS_START: OnceLock<Instant> = OnceLock::new();
static BREADCRUMBS: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();

fn process_uptime_ms() -> u128 {
    PROCESS_START
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
}

/// Record a lightweight redacted diagnostic breadcrumb for crash reports.
pub fn record_breadcrumb(event: impl AsRef<str>) {
    let ring = BREADCRUMBS.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_BREADCRUMBS)));
    if let Ok(mut guard) = ring.lock() {
        if guard.len() >= MAX_BREADCRUMBS {
            guard.pop_front();
        }
        let line = redact_secrets(&format!("[+{}ms] {}", process_uptime_ms(), event.as_ref()));
        guard.push_back(line);
    }
}

/// Return a snapshot of recent diagnostic breadcrumbs in chronological order.
pub fn recent_breadcrumbs() -> Vec<String> {
    BREADCRUMBS
        .get()
        .and_then(|ring| ring.lock().ok())
        .map(|guard| guard.iter().cloned().collect())
        .unwrap_or_default()
}

/// Redact common secret patterns (GitHub tokens, Bearer tokens) and local user home paths
/// (`C:\Users\<user>\`, `/Users/<user>/`, `/home/<user>/`) before writing logs or crash reports.
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_string();
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "github_pat_", "Bearer "] {
        let mut search_from = 0;
        while let Some(rel_idx) = out[search_from..].find(prefix) {
            let idx = search_from + rel_idx;
            let start = idx + prefix.len();
            let end = out[start..]
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '&')
                .map(|rel| start + rel)
                .unwrap_or(out.len());
            if &out[start..end] != "[REDACTED]" {
                out.replace_range(start..end, "[REDACTED]");
            }
            search_from = start + "[REDACTED]".len();
            if search_from >= out.len() {
                break;
            }
        }
    }
    for (prefix, sep) in [
        ("C:\\Users\\", '\\'),
        ("c:\\users\\", '\\'),
        ("/Users/", '/'),
        ("/home/", '/'),
    ] {
        let mut search_from = 0;
        while let Some(rel_idx) = out[search_from..].find(prefix) {
            let start = search_from + rel_idx + prefix.len();
            let end = out[start..]
                .find(|c: char| c == sep || c == '/' || c == '\\' || c.is_whitespace() || c == ':')
                .map(|rel| start + rel)
                .unwrap_or(out.len());
            if end > start && &out[start..end] != "<user>" {
                out.replace_range(start..end, "<user>");
            }
            search_from = start + "<user>".len();
            if search_from >= out.len() {
                break;
            }
        }
    }
    out
}

/// Remove log files older than 7 days to bound local disk usage.
pub fn prune_old_logs(logs_dir: &Path) {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(MAX_LOG_RETENTION_SECS))
        .unwrap_or(UNIX_EPOCH);

    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
            && let Ok(modified) = meta.modified()
            && modified < cutoff
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[derive(Clone)]
struct RollingFileMakeWriter {
    file: Arc<Mutex<File>>,
    mirror_stderr: bool,
}

struct RollingFileWriter {
    file: Arc<Mutex<File>>,
    mirror_stderr: bool,
    buf: Vec<u8>,
}

impl<'a> MakeWriter<'a> for RollingFileMakeWriter {
    type Writer = RollingFileWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RollingFileWriter {
            file: Arc::clone(&self.file),
            mirror_stderr: self.mirror_stderr,
            buf: Vec::with_capacity(256),
        }
    }
}

impl Write for RollingFileWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&self.buf);
        let cleaned = redact_secrets(&text);
        if let Ok(mut guard) = self.file.lock() {
            let _ = guard.write_all(cleaned.as_bytes());
            let _ = guard.flush();
        }
        if self.mirror_stderr {
            let _ = io::stderr().write_all(cleaned.as_bytes());
        }
        self.buf.clear();
        Ok(())
    }
}

impl Drop for RollingFileWriter {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

/// Initialize persistent file logging (`<data_dir>/logs/graft.log`, rotated at 5 MiB) plus stderr
/// mirroring in debug builds, with `RUST_LOG` override support.
pub fn init_logging(logs_dir: Option<&Path>) {
    let _ = PROCESS_START.get_or_init(Instant::now);
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(
            "info,gpui::window::a11y=warn,graft=debug,graft_app=debug,graft_git_core=debug,graft_views=debug,graft_diff_engine=debug",
        )
    });

    if let Some(dir) = logs_dir {
        let _ = fs::create_dir_all(dir);
        prune_old_logs(dir);
        let active_log = dir.join("graft.log");
        if let Ok(meta) = fs::metadata(&active_log)
            && meta.len() >= MAX_ACTIVE_LOG_BYTES
        {
            let prev = dir.join("graft.prev.log");
            let _ = fs::remove_file(&prev);
            let _ = fs::rename(&active_log, &prev);
        }
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&active_log)
        {
            let writer = RollingFileMakeWriter {
                file: Arc::new(Mutex::new(file)),
                mirror_stderr: cfg!(debug_assertions),
            };
            let _ = tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .with_ansi(false)
                .with_target(true)
                .with_file(false)
                .with_line_number(false)
                .with_thread_names(true)
                .with_writer(writer)
                .try_init();
            return;
        }
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_file(false)
        .with_line_number(false)
        .try_init();
}

/// Format a detailed redacted crash report including metadata, breadcrumbs, and full backtrace.
pub fn format_crash_report(
    ts_secs: u64,
    uptime_ms: u128,
    thread_desc: &str,
    location: &str,
    payload: &str,
    breadcrumbs: &[String],
    backtrace: &str,
) -> String {
    let mut report = String::with_capacity(2048);
    report.push_str("=== GRAFT CRASH REPORT ===\n");
    report.push_str(&format!(
        "version: {} ({} / {})\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    report.push_str(&format!(
        "timestamp_unix: {ts_secs}\nuptime_ms: {uptime_ms}\npid: {}\n",
        std::process::id()
    ));
    report.push_str(&format!("thread: {thread_desc}\n"));
    report.push_str(&format!("location: {location}\n"));
    report.push_str(&format!("message: {payload}\n"));
    if !breadcrumbs.is_empty() {
        report.push_str("\n--- recent_breadcrumbs ---\n");
        for crumb in breadcrumbs {
            report.push_str(crumb);
            report.push('\n');
        }
    }
    report.push_str("\n--- backtrace ---\n");
    report.push_str(backtrace);
    if !report.ends_with('\n') {
        report.push('\n');
    }
    report.push_str("=== END CRASH REPORT ===\n");
    redact_secrets(&report)
}

/// Install a panic hook that writes a detailed redacted crash report (with full backtrace and
/// recent UI/Git breadcrumbs) into `<data_dir>/logs/crash-<ts>.log` and appends it to `graft.log`.
pub fn install_panic_hook(logs_dir: PathBuf) {
    let _ = PROCESS_START.get_or_init(Instant::now);
    let _ = fs::create_dir_all(&logs_dir);
    prune_old_logs(&logs_dir);

    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let uptime_ms = process_uptime_ms();
        let thread = std::thread::current();
        let thread_desc = format!("{} ({:?})", thread.name().unwrap_or("unnamed"), thread.id());
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            format!("{info}")
        };
        let bt = Backtrace::force_capture().to_string();
        let crumbs = recent_breadcrumbs();
        let report = format_crash_report(
            ts,
            uptime_ms,
            &thread_desc,
            &location,
            &payload,
            &crumbs,
            &bt,
        );

        let crash_path = logs_dir.join(format!("crash-{ts}.log"));
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            let _ = f.write_all(report.as_bytes());
            let _ = f.flush();
        }
        let main_log = logs_dir.join("graft.log");
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&main_log) {
            let _ = f.write_all(report.as_bytes());
            let _ = f.flush();
        }
        tracing::error!(
            crash_log = %crash_path.display(),
            location = %location,
            thread = %thread_desc,
            "Unhandled panic captured"
        );
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_github_and_bearer_tokens() {
        let raw = "auth failed: Bearer secret123 and ghp_abcdef0123456789 end";
        let cleaned = redact_secrets(raw);
        assert!(!cleaned.contains("secret123"));
        assert!(!cleaned.contains("abcdef0123456789"));
        assert!(cleaned.contains("Bearer [REDACTED]"));
        assert!(cleaned.contains("ghp_[REDACTED]"));
    }

    #[test]
    fn redacts_user_home_paths_in_logs() {
        let win = r"C:\Users\alice\.cargo\registry\src\gpui\a11y.rs:198";
        let cleaned_win = redact_secrets(win);
        assert!(!cleaned_win.contains("alice"));
        assert!(cleaned_win.contains(r"C:\Users\<user>\.cargo"));

        let mac = "/Users/bob/.cargo/registry/src/gpui.rs:10";
        let cleaned_mac = redact_secrets(mac);
        assert!(!cleaned_mac.contains("bob"));
        assert!(cleaned_mac.contains("/Users/<user>/.cargo"));
    }

    #[test]
    fn formats_detailed_redacted_crash_report() {
        let report = format_crash_report(
            1_700_000_000,
            420,
            "main (ThreadId(1))",
            "gpui/src/element.rs:572:18",
            "must call prepaint before paint (Bearer tok_secret)",
            &["[+100ms] toggle_left_panel".to_string()],
            "   0: graft::workbench::render",
        );
        assert!(report.contains("=== GRAFT CRASH REPORT ==="));
        assert!(report.contains("gpui/src/element.rs:572:18"));
        assert!(report.contains("Bearer [REDACTED]"));
        assert!(!report.contains("tok_secret"));
        assert!(report.contains("toggle_left_panel"));
        assert!(report.contains("graft::workbench::render"));
    }
}
