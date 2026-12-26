// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Versioned telemetry envelope and event payloads shared by local storage and server transport.

use serde::{Deserialize, Serialize};

/// Current wire/storage schema version.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppMetadata {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub build_profile: String,
}

impl AppMetadata {
    pub fn current(version: impl Into<String>) -> Self {
        Self {
            name: "graft".to_string(),
            version: version.into(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            build_profile: if cfg!(debug_assertions) {
                "debug".to_string()
            } else {
                "release".to_string()
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionMetadata {
    pub install_id: String,
    pub session_id: String,
    pub uptime_ms: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FreezeSeverity {
    Warning,
    Severe,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum OpCategory {
    Git,
    Diff,
    Syntax,
    Graph,
    Interaction,
}

impl OpCategory {
    pub fn default_slow_threshold_ms(self) -> u64 {
        match self {
            Self::Git => 300,
            Self::Diff => 150,
            Self::Syntax => 150,
            Self::Graph => 100,
            Self::Interaction => 100,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub enum TelemetryEvent {
    SessionStart {
        previous_unclean_exit: bool,
    },
    SessionEnd {
        clean: bool,
        total_frames: u64,
        jank_count: u64,
        severe_freeze_count: u64,
        peak_rss_mb: u32,
    },
    UncleanExit {
        prev_session_id: String,
        prev_version: String,
        started_at_ms: u64,
        last_heartbeat_at_ms: u64,
        last_active_view: String,
        last_rss_mb: u32,
    },
    CrashReport {
        location: String,
        message: String,
        thread: String,
        active_view: String,
        breadcrumbs: Vec<String>,
    },
    FrameWindowSummary {
        window_secs: u64,
        total_frames: u64,
        p50_ms: f64,
        p95_ms: f64,
        p99_ms: f64,
        max_ms: f64,
        dropped_count: u64,
        jank_count: u64,
        severe_jank_count: u64,
        buckets: [u64; 8],
    },
    UiFreeze {
        duration_ms: u64,
        severity: FreezeSeverity,
        active_view: String,
        breadcrumbs: Vec<String>,
    },
    SlowOp {
        category: OpCategory,
        name: String,
        duration_ms: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item_count: Option<u64>,
    },
    StartupProfile {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        init_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first_frame_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first_repo_ready_ms: Option<u64>,
    },
    MemorySample {
        rss_mb: u32,
        peak_rss_mb: u32,
        open_windows: u32,
        active_git_ops: u32,
        active_ptys: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TelemetryEnvelope {
    pub schema_version: u32,
    pub event_id: String,
    pub timestamp_ms: u64,
    pub app: AppMetadata,
    pub session: SessionMetadata,
    #[serde(flatten)]
    pub event: TelemetryEvent,
}

impl TelemetryEnvelope {
    pub fn new(
        event_id: impl Into<String>,
        timestamp_ms: u64,
        app: AppMetadata,
        session: SessionMetadata,
        event: TelemetryEvent,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            event_id: event_id.into(),
            timestamp_ms,
            app,
            session,
            event,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrips_with_schema_version_1() {
        let env = TelemetryEnvelope::new(
            "evt-001",
            1_798_282_333_000,
            AppMetadata::current("0.1.2"),
            SessionMetadata {
                install_id: "inst-1".to_string(),
                session_id: "sess-1".to_string(),
                uptime_ms: 4200,
            },
            TelemetryEvent::UiFreeze {
                duration_ms: 740,
                severity: FreezeSeverity::Warning,
                active_view: "diff_detached".to_string(),
                breadcrumbs: vec!["[+4000ms] select_commit".to_string()],
            },
        );
        let json = serde_json::to_string(&env).expect("serialize envelope");
        assert!(json.contains("\"schema_version\":1"));
        assert!(json.contains("\"kind\":\"ui_freeze\""));
        let decoded: TelemetryEnvelope = serde_json::from_str(&json).expect("deserialize envelope");
        assert_eq!(decoded, env);
    }
}
