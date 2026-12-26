// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Reserved server-submission transport layer: bounded local outbox queue + pluggable `RemoteTransport`.

use crate::privacy::redact;
use crate::schema::{TelemetryEnvelope, SCHEMA_VERSION};
use crate::session::now_unix_ms;
use anyhow::Result;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub const DEFAULT_OUTBOX_MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const DEFAULT_OUTBOX_MAX_AGE_SECS: u64 = 7 * 24 * 3600;
const MAX_BATCH_FILE_BYTES: u64 = 128 * 1024;

static BATCH_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    /// Server accepted the batch; safe to delete from local outbox.
    Accepted,
    /// Temporary error or rate limit (`429 Retry-After`); keep batch and back off.
    RetryAfter(Duration),
    /// Permanent client error (`4xx`); drop batch so it does not block the queue.
    DroppedClientError(u16),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlushReport {
    pub sent_batches: usize,
    pub dropped_batches: usize,
    pub deferred_batches: usize,
    pub retry_after: Option<Duration>,
}

/// Reserved configuration for Phase 3 HTTP/JSON server ingestion (`POST <endpoint>/v1/ingest`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpJsonTransportConfig {
    pub endpoint: String,
    pub schema_version: u32,
    pub gzip: bool,
    pub bearer_token: Option<String>,
}

impl HttpJsonTransportConfig {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            schema_version: SCHEMA_VERSION,
            gzip: true,
            bearer_token: None,
        }
    }

    pub fn ingest_url(&self) -> String {
        format!("{}/v1/ingest", self.endpoint.trim_end_matches('/'))
    }
}

/// Pluggable remote telemetry transport implemented by Phase 3 server adapters (HTTP/JSON, OTLP, Sentry).
pub trait RemoteTransport: Send + Sync {
    fn send_batch(&self, batch: &[TelemetryEnvelope]) -> Result<SendOutcome>;
}

/// Default no-op transport used while remote submission is disabled or unconfigured.
#[derive(Debug, Default)]
pub struct NoopTransport;

impl RemoteTransport for NoopTransport {
    fn send_batch(&self, _batch: &[TelemetryEnvelope]) -> Result<SendOutcome> {
        Ok(SendOutcome::RetryAfter(Duration::from_secs(3600)))
    }
}

/// Bounded on-disk outbox queue (`<data_dir>/telemetry/outbox/*.jsonl`) for offline-resilient
/// server submission. Oldest batch files are evicted once `max_bytes` or `max_age` is exceeded.
pub struct LocalOutboxQueue {
    dir: PathBuf,
    max_bytes: u64,
    max_age: Duration,
    lock: Mutex<()>,
}

impl LocalOutboxQueue {
    pub fn new(dir: &Path, max_bytes: u64, max_age_secs: u64) -> Self {
        let _ = fs::create_dir_all(dir);
        let q = Self {
            dir: dir.to_path_buf(),
            max_bytes: max_bytes.max(256),
            max_age: Duration::from_secs(max_age_secs.max(60)),
            lock: Mutex::new(()),
        };
        q.prune_expired();
        q
    }

    pub fn enqueue(&self, env: &TelemetryEnvelope) -> Result<()> {
        let raw = serde_json::to_string(env)?;
        let line = format!("{}\n", redact(&raw));
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());

        let target = self.pick_or_create_active_batch(line.len() as u64);
        let mut f = OpenOptions::new().create(true).append(true).open(&target)?;
        f.write_all(line.as_bytes())?;
        drop(f);

        self.enforce_byte_cap();
        Ok(())
    }

    pub fn pending_count(&self) -> usize {
        self.sorted_batch_files().len()
    }

    pub fn total_bytes(&self) -> u64 {
        self.sorted_batch_files()
            .into_iter()
            .map(|(_, size)| size)
            .sum()
    }

    pub fn flush_with(&self, transport: &dyn RemoteTransport) -> FlushReport {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut report = FlushReport::default();
        for (path, _) in self.sorted_batch_files() {
            let Ok(content) = fs::read_to_string(&path) else {
                let _ = fs::remove_file(&path);
                continue;
            };
            let events: Vec<TelemetryEnvelope> = content
                .lines()
                .filter_map(|l| serde_json::from_str::<TelemetryEnvelope>(l).ok())
                .collect();
            if events.is_empty() {
                let _ = fs::remove_file(&path);
                report.dropped_batches += 1;
                continue;
            }
            match transport.send_batch(&events) {
                Ok(SendOutcome::Accepted) => {
                    let _ = fs::remove_file(&path);
                    report.sent_batches += 1;
                }
                Ok(SendOutcome::DroppedClientError(_)) => {
                    let _ = fs::remove_file(&path);
                    report.dropped_batches += 1;
                }
                Ok(SendOutcome::RetryAfter(wait)) => {
                    report.deferred_batches += 1;
                    report.retry_after = Some(wait);
                    break;
                }
                Err(_) => {
                    report.deferred_batches += 1;
                    report.retry_after = Some(Duration::from_secs(60));
                    break;
                }
            }
        }
        report
    }

    fn pick_or_create_active_batch(&self, incoming_len: u64) -> PathBuf {
        let files = self.sorted_batch_files();
        if let Some((last_path, last_size)) = files.last() {
            let cap = MAX_BATCH_FILE_BYTES.min(self.max_bytes / 2).max(128);
            if *last_size + incoming_len <= cap {
                return last_path.clone();
            }
        }
        let seq = BATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        self.dir
            .join(format!("batch-{:013}-{:06}.jsonl", now_unix_ms(), seq))
    }

    fn sorted_batch_files(&self) -> Vec<(PathBuf, u64)> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut files: Vec<(PathBuf, u64)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let s = name.to_str()?;
                if s.starts_with("batch-") && s.ends_with(".jsonl") {
                    let len = e.metadata().ok()?.len();
                    Some((e.path(), len))
                } else {
                    None
                }
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }

    fn prune_expired(&self) {
        let now = SystemTime::now();
        for (path, _) in self.sorted_batch_files() {
            if let Ok(meta) = fs::metadata(&path) {
                if let Ok(modified) = meta.modified() {
                    if now.duration_since(modified).unwrap_or_default() > self.max_age {
                        let _ = fs::remove_file(&path);
                    }
                }
            }
        }
    }

    fn enforce_byte_cap(&self) {
        let files = self.sorted_batch_files();
        let mut total: u64 = files.iter().map(|(_, s)| *s).sum();
        for (idx, (path, size)) in files.iter().enumerate() {
            if total <= self.max_bytes {
                break;
            }
            if idx + 1 == files.len() {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total = total.saturating_sub(*size);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{AppMetadata, SessionMetadata, TelemetryEvent};
    use std::sync::atomic::AtomicUsize;
    use tempfile::tempdir;

    fn sample_envelope(id: usize) -> TelemetryEnvelope {
        TelemetryEnvelope::new(
            format!("evt-{id}"),
            1_700_000_000_000 + id as u64,
            AppMetadata::current("0.1.2"),
            SessionMetadata {
                install_id: "inst".to_string(),
                session_id: "sess".to_string(),
                uptime_ms: id as u64,
            },
            TelemetryEvent::SessionStart {
                previous_unclean_exit: false,
            },
        )
    }

    #[test]
    fn outbox_evicts_oldest_when_exceeding_byte_cap() {
        let dir = tempdir().expect("tempdir");
        let queue = LocalOutboxQueue::new(dir.path(), 600, 3600);
        for i in 0..15 {
            queue.enqueue(&sample_envelope(i)).expect("enqueue");
        }
        assert!(queue.total_bytes() <= 600, "bytes={}", queue.total_bytes());
        assert!(queue.pending_count() >= 1);
    }

    struct SequenceTransport {
        outcomes: Vec<SendOutcome>,
        idx: AtomicUsize,
    }

    impl RemoteTransport for SequenceTransport {
        fn send_batch(&self, _batch: &[TelemetryEnvelope]) -> Result<SendOutcome> {
            let i = self.idx.fetch_add(1, Ordering::Relaxed);
            Ok(self
                .outcomes
                .get(i)
                .copied()
                .unwrap_or(SendOutcome::Accepted))
        }
    }

    #[test]
    fn flush_respects_accepted_retry_and_drop_outcomes() {
        let dir = tempdir().expect("tempdir");
        let queue = LocalOutboxQueue::new(dir.path(), 100_000, 3600);
        for i in 0..3 {
            let p = dir.path().join(format!("batch-000000000000{i}-000001.jsonl"));
            let line = serde_json::to_string(&sample_envelope(i)).expect("ser");
            fs::write(p, format!("{line}\n")).expect("write batch");
        }
        assert_eq!(queue.pending_count(), 3);

        let transport = SequenceTransport {
            outcomes: vec![
                SendOutcome::Accepted,
                SendOutcome::DroppedClientError(400),
                SendOutcome::RetryAfter(Duration::from_secs(30)),
            ],
            idx: AtomicUsize::new(0),
        };
        let report = queue.flush_with(&transport);
        assert_eq!(report.sent_batches, 1);
        assert_eq!(report.dropped_batches, 1);
        assert_eq!(report.deferred_batches, 1);
        assert_eq!(queue.pending_count(), 1);
    }
}
