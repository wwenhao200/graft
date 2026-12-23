// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_LOG_RETENTION_SECS: u64 = 7 * 24 * 3600;

/// Redact common secret patterns (GitHub tokens, Bearer tokens) before writing logs.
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

/// Install a panic hook that writes a minimal redacted crash log into `<data_dir>/logs/`.
pub fn install_panic_hook(logs_dir: PathBuf) {
    let _ = fs::create_dir_all(&logs_dir);
    prune_old_logs(&logs_dir);

    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let crash_path = logs_dir.join(format!("crash-{ts}.log"));
        let msg = redact_secrets(&format!(
            "Graft v{} panic: {info}\n",
            env!("CARGO_PKG_VERSION")
        ));
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            let _ = f.write_all(msg.as_bytes());
        }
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
}
