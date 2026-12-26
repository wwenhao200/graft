// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Slow-operation profiler (Git, Diff, Syntax, Graph, UI interactions) and startup milestones.

use crate::privacy::redact;
use crate::schema::{OpCategory, TelemetryEvent};
use crate::session::now_unix_ms;
use std::collections::VecDeque;
use std::sync::Mutex;

const MAX_RECENT_SLOW_OPS: usize = 50;
const MAX_OP_NAME_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlowOpRecord {
    pub category: OpCategory,
    pub name: String,
    pub duration_ms: u64,
    pub ok: bool,
    pub item_count: Option<u64>,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupMilestones {
    pub init_ms: Option<u64>,
    pub first_frame_ms: Option<u64>,
    pub first_repo_ready_ms: Option<u64>,
}

pub struct OpTracker {
    recent_slow_ops: Mutex<VecDeque<SlowOpRecord>>,
    startup: Mutex<StartupMilestones>,
}

impl Default for OpTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl OpTracker {
    pub fn new() -> Self {
        Self {
            recent_slow_ops: Mutex::new(VecDeque::with_capacity(MAX_RECENT_SLOW_OPS)),
            startup: Mutex::new(StartupMilestones::default()),
        }
    }

    /// Record an operation's duration and outcome. Returns `Some(TelemetryEvent::SlowOp)` if the
    /// operation failed or exceeded its category's slow threshold.
    pub fn record_op(
        &self,
        category: OpCategory,
        name: &str,
        duration_ms: u64,
        ok: bool,
        item_count: Option<u64>,
    ) -> Option<TelemetryEvent> {
        if ok && duration_ms < category.default_slow_threshold_ms() {
            return None;
        }
        let clean_name: String = redact(name.trim()).chars().take(MAX_OP_NAME_LEN).collect();
        let rec = SlowOpRecord {
            category,
            name: clean_name.clone(),
            duration_ms,
            ok,
            item_count,
            timestamp_ms: now_unix_ms(),
        };
        if let Ok(mut q) = self.recent_slow_ops.lock() {
            if q.len() >= MAX_RECENT_SLOW_OPS {
                q.pop_front();
            }
            q.push_back(rec);
        }
        Some(TelemetryEvent::SlowOp {
            category,
            name: clean_name,
            duration_ms,
            ok,
            item_count,
        })
    }

    /// Return recent slow/failed operations ordered newest-first.
    pub fn recent_slow_ops(&self) -> Vec<SlowOpRecord> {
        self.recent_slow_ops
            .lock()
            .map(|q| q.iter().rev().cloned().collect())
            .unwrap_or_default()
    }

    pub fn startup_milestones(&self) -> StartupMilestones {
        self.startup
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn mark_init_ms(&self, ms: u64) -> Option<TelemetryEvent> {
        let mut g = self.startup.lock().ok()?;
        if g.init_ms.is_some() {
            return None;
        }
        g.init_ms = Some(ms);
        Some(startup_event(&g))
    }

    pub fn mark_first_frame_ms(&self, ms: u64) -> Option<TelemetryEvent> {
        let mut g = self.startup.lock().ok()?;
        if g.first_frame_ms.is_some() {
            return None;
        }
        g.first_frame_ms = Some(ms);
        Some(startup_event(&g))
    }

    pub fn mark_first_repo_ready_ms(&self, ms: u64) -> Option<TelemetryEvent> {
        let mut g = self.startup.lock().ok()?;
        if g.first_repo_ready_ms.is_some() {
            return None;
        }
        g.first_repo_ready_ms = Some(ms);
        Some(startup_event(&g))
    }
}

fn startup_event(m: &StartupMilestones) -> TelemetryEvent {
    TelemetryEvent::StartupProfile {
        init_ms: m.init_ms,
        first_frame_ms: m.first_frame_ms,
        first_repo_ready_ms: m.first_repo_ready_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_only_above_threshold_or_failure() {
        let tracker = OpTracker::new();
        assert!(tracker.record_op(OpCategory::Git, "status", 40, true, None).is_none());
        let slow = tracker
            .record_op(OpCategory::Git, "log", 350, true, Some(500))
            .expect("slow git op");
        assert!(matches!(
            slow,
            TelemetryEvent::SlowOp {
                category: OpCategory::Git,
                duration_ms: 350,
                ok: true,
                item_count: Some(500),
                ..
            }
        ));
        let failed = tracker
            .record_op(OpCategory::Git, "fetch", 15, false, None)
            .expect("failed git op");
        assert!(matches!(
            failed,
            TelemetryEvent::SlowOp {
                ok: false,
                ..
            }
        ));
        assert_eq!(tracker.recent_slow_ops().len(), 2);
        assert_eq!(tracker.recent_slow_ops()[0].name, "fetch");
    }

    #[test]
    fn recent_slow_ops_capped_at_50() {
        let tracker = OpTracker::new();
        for i in 0..60 {
            let _ = tracker.record_op(OpCategory::Diff, &format!("diff-{i}"), 200, true, None);
        }
        let recent = tracker.recent_slow_ops();
        assert_eq!(recent.len(), 50);
        assert_eq!(recent[0].name, "diff-59");
        assert_eq!(recent[49].name, "diff-10");
    }

    #[test]
    fn startup_milestones_recorded_once() {
        let tracker = OpTracker::new();
        assert!(tracker.mark_init_ms(120).is_some());
        assert!(tracker.mark_init_ms(999).is_none());
        assert!(tracker.mark_first_frame_ms(260).is_some());
        assert!(tracker.mark_first_frame_ms(888).is_none());
        assert!(tracker.mark_first_repo_ready_ms(540).is_some());
        assert!(tracker.mark_first_repo_ready_ms(777).is_none());

        let m = tracker.startup_milestones();
        assert_eq!(m.init_ms, Some(120));
        assert_eq!(m.first_frame_ms, Some(260));
        assert_eq!(m.first_repo_ready_ms, Some(540));
    }
}
