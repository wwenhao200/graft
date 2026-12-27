// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Lock-free frame duration histogram, jank tier counters, and rate-limited slow-frame records.

use crate::privacy::redact;
use crate::schema::TelemetryEvent;
use crate::session::now_unix_ms;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Upper bounds (in milliseconds) for the 8 frame-time histogram buckets.
/// Bucket 7 collects all frames `>= 500.0ms`.
pub const BUCKET_UPPER_BOUNDS_MS: [f64; 8] = [8.0, 16.7, 33.0, 50.0, 100.0, 200.0, 500.0, 1000.0];

const MAX_RECORDABLE_MS: f64 = 600_000.0;
const SLOW_FRAME_THRESHOLD_MS: f64 = 50.0;
const SLOW_FRAME_MIN_INTERVAL_MS: u64 = 250;
const MAX_RECENT_SLOW_FRAMES: usize = 30;
const MAX_DETAIL_LEN: usize = 96;

#[derive(Debug, Clone, PartialEq)]
pub struct SlowFrameRecord {
    pub surface: String,
    pub duration_ms: f64,
    pub active_view: String,
    pub detail: Option<String>,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrameSnapshot {
    pub total_frames: u64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub dropped_count: u64,
    pub jank_count: u64,
    pub severe_jank_count: u64,
    pub buckets: [u64; 8],
}

struct HistogramCounters {
    buckets: [AtomicU64; 8],
    total: AtomicU64,
    dropped: AtomicU64,
    jank: AtomicU64,
    severe_jank: AtomicU64,
    max_ms_x100: AtomicU64,
}

impl HistogramCounters {
    fn new() -> Self {
        Self {
            buckets: std::array::from_fn(|_| AtomicU64::new(0)),
            total: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            jank: AtomicU64::new(0),
            severe_jank: AtomicU64::new(0),
            max_ms_x100: AtomicU64::new(0),
        }
    }

    fn record(&self, ms: f64) {
        let bucket = bucket_index(ms);
        self.buckets[bucket].fetch_add(1, Ordering::Relaxed);
        self.total.fetch_add(1, Ordering::Relaxed);
        if ms >= 16.7 {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        if ms >= 50.0 {
            self.jank.fetch_add(1, Ordering::Relaxed);
        }
        if ms >= 200.0 {
            self.severe_jank.fetch_add(1, Ordering::Relaxed);
        }
        let scaled = (ms * 100.0).round() as u64;
        self.max_ms_x100.fetch_max(scaled, Ordering::Relaxed);
    }

    fn snapshot(&self) -> FrameSnapshot {
        let buckets = std::array::from_fn(|i| self.buckets[i].load(Ordering::Relaxed));
        let total = self.total.load(Ordering::Relaxed);
        let max_ms = self.max_ms_x100.load(Ordering::Relaxed) as f64 / 100.0;
        build_snapshot(
            buckets,
            total,
            self.dropped.load(Ordering::Relaxed),
            self.jank.load(Ordering::Relaxed),
            self.severe_jank.load(Ordering::Relaxed),
            max_ms,
        )
    }

    fn drain_snapshot(&self) -> FrameSnapshot {
        let buckets = std::array::from_fn(|i| self.buckets[i].swap(0, Ordering::Relaxed));
        let total = self.total.swap(0, Ordering::Relaxed);
        let dropped = self.dropped.swap(0, Ordering::Relaxed);
        let jank = self.jank.swap(0, Ordering::Relaxed);
        let severe_jank = self.severe_jank.swap(0, Ordering::Relaxed);
        let max_ms = self.max_ms_x100.swap(0, Ordering::Relaxed) as f64 / 100.0;
        build_snapshot(buckets, total, dropped, jank, severe_jank, max_ms)
    }
}

fn bucket_index(ms: f64) -> usize {
    if ms < 8.0 {
        0
    } else if ms < 16.7 {
        1
    } else if ms < 33.0 {
        2
    } else if ms < 50.0 {
        3
    } else if ms < 100.0 {
        4
    } else if ms < 200.0 {
        5
    } else if ms < 500.0 {
        6
    } else {
        7
    }
}

fn percentile_from_buckets(buckets: &[u64; 8], total: u64, max_ms: f64, p: f64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    let target = ((total as f64) * p).ceil().max(1.0) as u64;
    let mut acc = 0u64;
    for (idx, &count) in buckets.iter().enumerate() {
        acc = acc.saturating_add(count);
        if acc >= target {
            return if idx == 7 {
                max_ms.max(500.0)
            } else {
                BUCKET_UPPER_BOUNDS_MS[idx].min(max_ms)
            };
        }
    }
    max_ms
}

fn build_snapshot(
    buckets: [u64; 8],
    _total: u64,
    dropped: u64,
    jank: u64,
    severe_jank: u64,
    max_ms: f64,
) -> FrameSnapshot {
    let total: u64 = buckets.iter().sum();
    if total == 0 {
        return FrameSnapshot::default();
    }
    FrameSnapshot {
        total_frames: total,
        p50_ms: percentile_from_buckets(&buckets, total, max_ms, 0.50),
        p95_ms: percentile_from_buckets(&buckets, total, max_ms, 0.95),
        p99_ms: percentile_from_buckets(&buckets, total, max_ms, 0.99),
        max_ms,
        dropped_count: dropped.min(total),
        jank_count: jank.min(total),
        severe_jank_count: severe_jank.min(total),
        buckets,
    }
}

/// Thread-safe frame duration tracker maintaining session-total stats, rolling-window stats,
/// and a rate-limited ring buffer of attributed slow frames (`>= 50ms`).
pub struct FrameTracker {
    session: HistogramCounters,
    window: HistogramCounters,
    last_slow_emit_ms: AtomicU64,
    recent_slow_frames: Mutex<VecDeque<SlowFrameRecord>>,
}

impl Default for FrameTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameTracker {
    pub fn new() -> Self {
        Self {
            session: HistogramCounters::new(),
            window: HistogramCounters::new(),
            last_slow_emit_ms: AtomicU64::new(0),
            recent_slow_frames: Mutex::new(VecDeque::with_capacity(MAX_RECENT_SLOW_FRAMES)),
        }
    }

    /// Record a single frame/render duration in milliseconds (zero heap allocation).
    /// Non-finite (`NaN`) or negative durations are ignored so they do not bias percentiles.
    pub fn record_frame_ms(&self, duration_ms: f64) {
        if duration_ms.is_nan() || duration_ms < 0.0 {
            return;
        }
        let clamped = if duration_ms.is_finite() {
            duration_ms.min(MAX_RECORDABLE_MS)
        } else {
            MAX_RECORDABLE_MS
        };
        self.session.record(clamped);
        self.window.record(clamped);
    }

    /// Record a frame duration attributed to a UI surface (e.g. `"workbench_frame"`, `"diff_viewer"`).
    /// Always updates the lock-free histogram; emits a rate-limited `TelemetryEvent::SlowFrame`
    /// when `duration_ms >= 50.0` so jank root causes remain diagnosable without spamming disk.
    pub fn record_surface_frame_ms(
        &self,
        surface: &str,
        duration_ms: f64,
        active_view: &str,
        detail: Option<&str>,
    ) -> Option<TelemetryEvent> {
        if duration_ms.is_nan() || duration_ms < 0.0 {
            return None;
        }
        let clamped = if duration_ms.is_finite() {
            duration_ms.min(MAX_RECORDABLE_MS)
        } else {
            MAX_RECORDABLE_MS
        };
        self.session.record(clamped);
        self.window.record(clamped);

        if clamped < SLOW_FRAME_THRESHOLD_MS {
            return None;
        }
        let now_ms = now_unix_ms();
        let prev = self.last_slow_emit_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(prev) < SLOW_FRAME_MIN_INTERVAL_MS && clamped < 200.0 {
            return None;
        }
        self.last_slow_emit_ms.store(now_ms, Ordering::Relaxed);

        let clean_surface: String = redact(surface.trim()).chars().take(32).collect();
        let clean_view: String = redact(active_view.trim()).chars().take(96).collect();
        let clean_detail = detail
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| redact(s).chars().take(MAX_DETAIL_LEN).collect::<String>());
        let rounded_ms = (clamped * 10.0).round() / 10.0;

        let rec = SlowFrameRecord {
            surface: clean_surface.clone(),
            duration_ms: rounded_ms,
            active_view: clean_view.clone(),
            detail: clean_detail.clone(),
            timestamp_ms: now_ms,
        };
        if let Ok(mut q) = self.recent_slow_frames.lock() {
            if q.len() >= MAX_RECENT_SLOW_FRAMES {
                q.pop_front();
            }
            q.push_back(rec);
        }
        Some(TelemetryEvent::SlowFrame {
            surface: clean_surface,
            duration_ms: rounded_ms,
            active_view: clean_view,
            detail: clean_detail,
        })
    }

    /// Return recent attributed slow frames ordered newest-first.
    pub fn recent_slow_frames(&self) -> Vec<SlowFrameRecord> {
        self.recent_slow_frames
            .lock()
            .map(|q| q.iter().rev().cloned().collect())
            .unwrap_or_default()
    }

    /// Read session-cumulative frame statistics for UI diagnostics.
    pub fn snapshot(&self) -> FrameSnapshot {
        self.session.snapshot()
    }

    /// Drain the current periodic window into a `FrameWindowSummary` event, or `None` if no frames
    /// occurred in the window.
    pub fn take_window_summary(&self, window_secs: u64) -> Option<TelemetryEvent> {
        let snap = self.window.drain_snapshot();
        if snap.total_frames == 0 {
            return None;
        }
        Some(TelemetryEvent::FrameWindowSummary {
            window_secs,
            total_frames: snap.total_frames,
            p50_ms: snap.p50_ms,
            p95_ms: snap.p95_ms,
            p99_ms: snap.p99_ms,
            max_ms: snap.max_ms,
            dropped_count: snap.dropped_count,
            jank_count: snap.jank_count,
            severe_jank_count: snap.severe_jank_count,
            buckets: snap.buckets,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_tracker_returns_zero_percentiles() {
        let tracker = FrameTracker::new();
        let snap = tracker.snapshot();
        assert_eq!(snap.total_frames, 0);
        assert_eq!(snap.p50_ms, 0.0);
        assert_eq!(snap.p95_ms, 0.0);
        assert_eq!(snap.p99_ms, 0.0);
        assert!(tracker.take_window_summary(60).is_none());
    }

    #[test]
    fn buckets_percentiles_and_jank_tiers() {
        let tracker = FrameTracker::new();
        for _ in 0..90 {
            tracker.record_frame_ms(6.0);
        }
        for _ in 0..7 {
            tracker.record_frame_ms(25.0);
        }
        for _ in 0..2 {
            tracker.record_frame_ms(80.0);
        }
        tracker.record_frame_ms(350.0);

        let snap = tracker.snapshot();
        assert_eq!(snap.total_frames, 100);
        assert_eq!(snap.dropped_count, 10);
        assert_eq!(snap.jank_count, 3);
        assert_eq!(snap.severe_jank_count, 1);
        assert!(snap.p50_ms <= 8.0, "p50 was {}", snap.p50_ms);
        assert!(snap.p95_ms <= 33.0, "p95 was {}", snap.p95_ms);
        assert!(snap.p99_ms >= 100.0, "p99 was {}", snap.p99_ms);

        // Extreme / non-finite values must never panic
        tracker.record_frame_ms(0.0);
        tracker.record_frame_ms(-5.0);
        tracker.record_frame_ms(f64::NAN);
        tracker.record_frame_ms(f64::INFINITY);
        tracker.record_frame_ms(f64::MAX);
        assert!(tracker.snapshot().max_ms <= MAX_RECORDABLE_MS);

        let evt = tracker.take_window_summary(60).expect("window summary");
        assert!(matches!(evt, TelemetryEvent::FrameWindowSummary { .. }));
        assert!(tracker.take_window_summary(60).is_none());
    }

    #[test]
    fn records_attributed_slow_frames_and_rate_limits_bursts() {
        let tracker = FrameTracker::new();
        assert!(
            tracker
                .record_surface_frame_ms("diff_viewer", 12.0, "center=diff|left=commit", None)
                .is_none()
        );
        let slow = tracker
            .record_surface_frame_ms(
                "diff_viewer",
                78.4,
                "center=diff|left=commit",
                Some("hunks=42"),
            )
            .expect("first slow frame must emit");
        assert!(matches!(
            slow,
            TelemetryEvent::SlowFrame {
                ref surface,
                ref active_view,
                ..
            } if surface == "diff_viewer" && active_view == "center=diff|left=commit"
        ));
        // Immediate moderate slow frame within 250ms is rate-limited
        assert!(
            tracker
                .record_surface_frame_ms("diff_viewer", 65.0, "center=diff|left=commit", None)
                .is_none()
        );
        // Severe jank (>= 200ms) bypasses rate-limit so major freezes are never hidden
        assert!(
            tracker
                .record_surface_frame_ms(
                    "workbench_frame",
                    240.0,
                    "center=git_log|left=commit",
                    Some("files=5000")
                )
                .is_some()
        );
        let recent = tracker.recent_slow_frames();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].surface, "workbench_frame");
        assert_eq!(recent[1].detail.as_deref(), Some("hunks=42"));
    }
}
