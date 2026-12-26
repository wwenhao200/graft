// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Local rolling JSONL metrics store, crash-log indexer, and zero-dependency ZIP bundle exporter.

use crate::privacy::redact;
use crate::schema::TelemetryEnvelope;
use anyhow::{Context, Result};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub const DEFAULT_MAX_METRICS_BYTES: u64 = 5 * 1024 * 1024;
const MAX_BUNDLE_LOG_TAIL_BYTES: usize = 2 * 1024 * 1024;
const MAX_LOG_RETENTION_SECS: u64 = 7 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashLogEntry {
    pub filename: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub preview: String,
}

pub struct LocalJsonlStore {
    metrics_path: PathBuf,
    prev_path: PathBuf,
    max_bytes: u64,
    lock: Mutex<()>,
}

impl LocalJsonlStore {
    pub fn new(logs_dir: &Path, max_bytes: u64) -> Self {
        let _ = fs::create_dir_all(logs_dir);
        prune_old_metrics(logs_dir);
        Self {
            metrics_path: logs_dir.join("metrics.jsonl"),
            prev_path: logs_dir.join("metrics.prev.jsonl"),
            max_bytes: max_bytes.max(1024),
            lock: Mutex::new(()),
        }
    }

    pub fn append_envelope(&self, env: &TelemetryEnvelope) -> Result<()> {
        let raw = serde_json::to_string(env).context("serialize telemetry envelope")?;
        let line = redact(&raw);
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.rotate_if_needed();
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.metrics_path)
            .with_context(|| format!("open {}", self.metrics_path.display()))?;
        f.write_all(line.as_bytes())?;
        f.write_all(b"\n")?;
        Ok(())
    }

    fn rotate_if_needed(&self) {
        if let Ok(meta) = fs::metadata(&self.metrics_path) {
            if meta.len() >= self.max_bytes {
                let _ = fs::remove_file(&self.prev_path);
                let _ = fs::rename(&self.metrics_path, &self.prev_path);
            }
        }
    }
}

fn prune_old_metrics(logs_dir: &Path) {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };
    let now = SystemTime::now();
    let max_age = Duration::from_secs(MAX_LOG_RETENTION_SECS);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("metrics") || !name_str.ends_with(".jsonl") {
            continue;
        }
        if name_str == "metrics.jsonl" {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if now.duration_since(modified).unwrap_or_default() > max_age {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

/// List recent `crash-*.log` files in `<logs_dir>`, newest first, with redacted previews.
pub fn list_crash_logs(logs_dir: &Path, max_files: usize) -> Vec<CrashLogEntry> {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf, u64)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            if name.starts_with("crash-") && name.ends_with(".log") {
                let size = e.metadata().ok()?.len();
                Some((name, e.path(), size))
            } else {
                None
            }
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files
        .into_iter()
        .take(max_files)
        .map(|(filename, path, size_bytes)| {
            let preview = fs::read_to_string(&path)
                .map(|text| {
                    let head: String = text.lines().take(12).collect::<Vec<_>>().join("\n");
                    redact(&head)
                })
                .unwrap_or_default();
            CrashLogEntry {
                filename,
                path,
                size_bytes,
                preview,
            }
        })
        .collect()
}

/// Export a redacted diagnostic `.zip` bundle containing `system-info.json`, `graft.log`,
/// `metrics.jsonl`, and up to 10 most recent `crash-*.log` files.
pub fn export_diagnostic_bundle(
    logs_dir: &Path,
    output_zip: &Path,
    summary_json: &str,
) -> Result<usize> {
    if let Some(parent) = output_zip.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    entries.push((
        "system-info.json".to_string(),
        redact(summary_json).into_bytes(),
    ));

    for fname in ["graft.log", "metrics.jsonl", "session_stats.json"] {
        let path = logs_dir.join(fname);
        if let Ok(raw) = fs::read_to_string(&path) {
            let tail = tail_utf8(&raw, MAX_BUNDLE_LOG_TAIL_BYTES);
            entries.push((fname.to_string(), redact(tail).into_bytes()));
        }
    }

    for crash in list_crash_logs(logs_dir, 10) {
        if let Ok(raw) = fs::read_to_string(&crash.path) {
            let tail = tail_utf8(&raw, MAX_BUNDLE_LOG_TAIL_BYTES);
            entries.push((crash.filename, redact(tail).into_bytes()));
        }
    }

    let count = entries.len();
    let zip_bytes = build_stored_zip(&entries);
    fs::write(output_zip, zip_bytes)
        .with_context(|| format!("write diagnostic bundle {}", output_zip.display()))?;
    Ok(count)
}

fn tail_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len() - max_bytes;
    while !s.is_char_boundary(start) && start < s.len() {
        start += 1;
    }
    &s[start..]
}

/// Minimal standard ZIP writer (STORED / uncompressed + IEEE CRC-32) with zero external crates.
fn build_stored_zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central_dir = Vec::new();

    for (name, data) in files {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let local_offset = out.len() as u32;

        // Local file header (PK\x03\x04)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header (PK\x01\x02)
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&0x0800u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u32.to_le_bytes());
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central_dir.len() as u32;
    out.extend_from_slice(&central_dir);

    // End of central directory record (PK\x05\x06)
    let count = files.len() as u16;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{AppMetadata, SessionMetadata, TelemetryEvent};
    use tempfile::tempdir;

    #[test]
    fn rotates_metrics_jsonl_over_limit() {
        let dir = tempdir().expect("tempdir");
        let store = LocalJsonlStore::new(dir.path(), 1024);
        for i in 0..20 {
            let env = TelemetryEnvelope::new(
                format!("evt-{i}"),
                1000 + i,
                AppMetadata::current("0.1.2"),
                SessionMetadata {
                    install_id: "inst".to_string(),
                    session_id: "sess".to_string(),
                    uptime_ms: i,
                },
                TelemetryEvent::SessionStart {
                    previous_unclean_exit: false,
                },
            );
            store.append_envelope(&env).expect("append");
        }
        assert!(dir.path().join("metrics.jsonl").exists());
        assert!(dir.path().join("metrics.prev.jsonl").exists());
    }

    #[test]
    fn exports_valid_redacted_zip_bundle() {
        let dir = tempdir().expect("tempdir");
        fs::write(
            dir.path().join("graft.log"),
            "INFO auth Bearer secret123 path C:\\Users\\alice\\repo\n",
        )
        .expect("write log");
        fs::write(
            dir.path().join("crash-1700000000.log"),
            "=== GRAFT CRASH REPORT ===\ntoken=topsecret\n",
        )
        .expect("write crash");
        fs::write(dir.path().join("metrics.jsonl"), "{\"kind\":\"session_start\"}\n")
            .expect("write metrics");

        let out_zip = dir.path().join("bundle.zip");
        let count = export_diagnostic_bundle(dir.path(), &out_zip, "{\"app\":\"graft\"}")
            .expect("export bundle");
        assert_eq!(count, 4);

        let bytes = fs::read(&out_zip).expect("read zip");
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert!(bytes.windows(4).any(|w| w == b"PK\x05\x06"));
        let as_lossy = String::from_utf8_lossy(&bytes);
        assert!(as_lossy.contains("system-info.json"));
        assert!(!as_lossy.contains("secret123"));
        assert!(!as_lossy.contains("topsecret"));
        assert!(!as_lossy.contains("alice"));
    }
}
