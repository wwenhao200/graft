// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Local-first runtime observability and diagnostics for Graft.

pub mod frame;
pub mod memory;
pub mod ops;
pub mod privacy;
pub mod schema;
pub mod session;
pub mod storage;
pub mod transport;
pub mod watchdog;

use crate::frame::{FrameSnapshot, FrameTracker, SlowFrameRecord};
use crate::memory::{MemorySnapshot, MemoryTracker};
use crate::ops::{OpTracker, SlowOpRecord, StartupMilestones};
use crate::privacy::redact;
use crate::schema::{
    AppMetadata, MemoryAttribution, OpCategory, TelemetryEnvelope, TelemetryEvent,
};
use crate::session::{SessionManager, SessionStats, UncleanExitInfo, generate_id, now_unix_ms};
use crate::storage::{
    CrashLogEntry, DEFAULT_MAX_METRICS_BYTES, LocalJsonlStore, export_diagnostic_bundle,
    list_crash_logs,
};
use crate::transport::{
    DEFAULT_OUTBOX_MAX_AGE_SECS, DEFAULT_OUTBOX_MAX_BYTES, LocalOutboxQueue, NoopTransport,
    RemoteTransport,
};
use crate::watchdog::{FreezeEvent, FreezeWatchdog, WatchdogConfig};
use anyhow::Result;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_BREADCRUMBS: usize = 40;
const WORKER_CHANNEL_CAPACITY: usize = 512;

#[derive(Debug, Clone)]
pub struct ObservabilityConfig {
    pub logs_dir: PathBuf,
    pub outbox_dir: PathBuf,
    pub app_version: String,
    pub local_diagnostics_enabled: bool,
    pub remote_upload_enabled: bool,
    pub remote_endpoint: Option<String>,
    pub upload_crashes: bool,
    pub upload_performance: bool,
}

#[derive(Debug, Clone)]
struct RemoteSettingsState {
    enabled: bool,
    endpoint: Option<String>,
    upload_crashes: bool,
    upload_performance: bool,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsSnapshot {
    pub initialized: bool,
    pub app_version: String,
    pub install_id: String,
    pub session_id: String,
    pub uptime_ms: u64,
    pub session_stats: SessionStats,
    pub last_unclean_exit: Option<UncleanExitInfo>,
    pub frame: FrameSnapshot,
    pub recent_slow_frames: Vec<SlowFrameRecord>,
    pub warning_freeze_count: u64,
    pub severe_freeze_count: u64,
    pub recent_freezes: Vec<FreezeEvent>,
    pub recent_slow_ops: Vec<SlowOpRecord>,
    pub startup: StartupMilestones,
    pub memory: MemorySnapshot,
    pub crash_logs: Vec<CrashLogEntry>,
    pub remote_upload_enabled: bool,
    pub remote_endpoint: Option<String>,
    pub outbox_pending_batches: usize,
}

impl Default for DiagnosticsSnapshot {
    fn default() -> Self {
        Self {
            initialized: false,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            install_id: String::new(),
            session_id: String::new(),
            uptime_ms: 0,
            session_stats: SessionStats::default(),
            last_unclean_exit: None,
            frame: FrameSnapshot::default(),
            recent_slow_frames: Vec::new(),
            warning_freeze_count: 0,
            severe_freeze_count: 0,
            recent_freezes: Vec::new(),
            recent_slow_ops: Vec::new(),
            startup: StartupMilestones::default(),
            memory: MemorySnapshot::default(),
            crash_logs: Vec::new(),
            remote_upload_enabled: false,
            remote_endpoint: None,
            outbox_pending_batches: 0,
        }
    }
}

enum WorkerMsg {
    Event(Box<TelemetryEnvelope>),
    Shutdown,
}

struct ObservabilityRuntime {
    logs_dir: PathBuf,
    app_meta: AppMetadata,
    session: Arc<SessionManager>,
    last_unclean_exit: Option<UncleanExitInfo>,
    frames: Arc<FrameTracker>,
    ops: Arc<OpTracker>,
    memory: Arc<MemoryTracker>,
    watchdog: FreezeWatchdog,
    active_view: Arc<Mutex<String>>,
    store: Arc<LocalJsonlStore>,
    outbox: Arc<LocalOutboxQueue>,
    remote: Arc<Mutex<RemoteSettingsState>>,
    breadcrumbs: Arc<Mutex<VecDeque<String>>>,
    tx: SyncSender<WorkerMsg>,
    local_enabled: AtomicBool,
    shutdown_flag: AtomicBool,
    worker_handle: Mutex<Option<JoinHandle<()>>>,
}

static RUNTIME: OnceLock<Arc<ObservabilityRuntime>> = OnceLock::new();

/// Initialize the global observability runtime. Safe to call once at startup.
pub fn init(config: ObservabilityConfig) {
    if !config.local_diagnostics_enabled {
        return;
    }
    let _ = RUNTIME.get_or_init(|| {
        let app_meta = AppMetadata::current(&config.app_version);
        let (session_mgr, unclean_exit) =
            SessionManager::start(&config.logs_dir, &config.app_version);
        let session = Arc::new(session_mgr);
        let frames = Arc::new(FrameTracker::new());
        let ops = Arc::new(OpTracker::new());
        let memory = Arc::new(MemoryTracker::new());
        let store = Arc::new(LocalJsonlStore::new(
            &config.logs_dir,
            DEFAULT_MAX_METRICS_BYTES,
        ));
        let outbox = Arc::new(LocalOutboxQueue::new(
            &config.outbox_dir,
            DEFAULT_OUTBOX_MAX_BYTES,
            DEFAULT_OUTBOX_MAX_AGE_SECS,
        ));
        let remote = Arc::new(Mutex::new(RemoteSettingsState {
            enabled: config.remote_upload_enabled,
            endpoint: config.remote_endpoint.clone(),
            upload_crashes: config.upload_crashes,
            upload_performance: config.upload_performance,
        }));
        let breadcrumbs = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_BREADCRUMBS)));
        let active_view = Arc::new(Mutex::new("startup".to_string()));

        let (tx, rx) = mpsc::sync_channel::<WorkerMsg>(WORKER_CHANNEL_CAPACITY);

        let wd_tx = tx.clone();
        let wd_session = Arc::clone(&session);
        let wd_app = app_meta.clone();
        let wd_crumbs = Arc::clone(&breadcrumbs);
        let watchdog = FreezeWatchdog::start(WatchdogConfig::default(), move |evt| {
            let crumbs: Vec<String> = wd_crumbs
                .lock()
                .map(|q| q.iter().rev().take(15).rev().cloned().collect())
                .unwrap_or_default();
            tracing::warn!(
                target: "graft_observability",
                severity = ?evt.severity,
                duration_ms = evt.duration_ms,
                active_view = %evt.active_view,
                last_breadcrumb = crumbs.last().map(String::as_str).unwrap_or("-"),
                "UI freeze detected"
            );
            let env = TelemetryEnvelope::new(
                generate_id("evt"),
                evt.timestamp_ms,
                wd_app.clone(),
                wd_session.metadata(),
                TelemetryEvent::UiFreeze {
                    duration_ms: evt.duration_ms,
                    severity: evt.severity,
                    active_view: evt.active_view,
                    breadcrumbs: crumbs,
                },
            );
            let _ = wd_tx.try_send(WorkerMsg::Event(Box::new(env)));
        });

        let _ = memory.record_sample();

        let bg_store = Arc::clone(&store);
        let bg_outbox = Arc::clone(&outbox);
        let bg_remote = Arc::clone(&remote);
        let bg_frames = Arc::clone(&frames);
        let bg_memory = Arc::clone(&memory);
        let bg_session = Arc::clone(&session);
        let bg_active_view = Arc::clone(&active_view);
        let bg_app = app_meta.clone();
        let transport: Arc<dyn RemoteTransport> = Arc::new(NoopTransport);

        let worker_handle = thread::Builder::new()
            .name("graft-observability-worker".to_string())
            .spawn(move || {
                let mut last_heartbeat = Instant::now();
                let mut last_mem_sample = Instant::now();
                let mut last_frame_flush = Instant::now();
                let mut next_retry_at: Option<Instant> = None;

                let persist = |env: &TelemetryEnvelope| {
                    let _ = bg_store.append_envelope(env);
                    let should_queue = bg_remote
                        .lock()
                        .map(|r| {
                            if !r.enabled || r.endpoint.as_deref().unwrap_or("").trim().is_empty() {
                                return false;
                            }
                            match &env.event {
                                TelemetryEvent::CrashReport { .. }
                                | TelemetryEvent::UncleanExit { .. } => r.upload_crashes,
                                TelemetryEvent::FrameWindowSummary { .. }
                                | TelemetryEvent::SlowFrame { .. }
                                | TelemetryEvent::UiFreeze { .. }
                                | TelemetryEvent::SlowOp { .. }
                                | TelemetryEvent::StartupProfile { .. }
                                | TelemetryEvent::MemorySample { .. } => r.upload_performance,
                                TelemetryEvent::SessionStart { .. }
                                | TelemetryEvent::SessionEnd { .. } => true,
                            }
                        })
                        .unwrap_or(false);
                    if should_queue {
                        let _ = bg_outbox.enqueue(env);
                    }
                };

                loop {
                    match rx.recv_timeout(Duration::from_secs(5)) {
                        Ok(WorkerMsg::Event(env)) => persist(&env),
                        Ok(WorkerMsg::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                            while let Ok(WorkerMsg::Event(env)) = rx.try_recv() {
                                persist(&env);
                            }
                            if let Some(summary) = bg_frames.take_window_summary(60) {
                                let env = TelemetryEnvelope::new(
                                    generate_id("evt"),
                                    now_unix_ms(),
                                    bg_app.clone(),
                                    bg_session.metadata(),
                                    summary,
                                );
                                persist(&env);
                            }
                            if next_retry_at.is_none_or(|t| Instant::now() >= t) {
                                let _ = bg_outbox.flush_with(transport.as_ref());
                            }
                            break;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }

                    if last_heartbeat.elapsed() >= Duration::from_secs(10) {
                        last_heartbeat = Instant::now();
                        let rss = bg_memory.snapshot().current_rss_mb;
                        let view = bg_active_view
                            .lock()
                            .map(|g| g.clone())
                            .unwrap_or_else(|_| "unknown".to_string());
                        bg_session.heartbeat(&view, rss);
                    }
                    if last_mem_sample.elapsed() >= Duration::from_secs(30) {
                        last_mem_sample = Instant::now();
                        let (_, evt) = bg_memory.record_sample();
                        let env = TelemetryEnvelope::new(
                            generate_id("evt"),
                            now_unix_ms(),
                            bg_app.clone(),
                            bg_session.metadata(),
                            evt,
                        );
                        persist(&env);
                    }
                    if last_frame_flush.elapsed() >= Duration::from_secs(60) {
                        last_frame_flush = Instant::now();
                        if let Some(evt) = bg_frames.take_window_summary(60) {
                            let env = TelemetryEnvelope::new(
                                generate_id("evt"),
                                now_unix_ms(),
                                bg_app.clone(),
                                bg_session.metadata(),
                                evt,
                            );
                            persist(&env);
                        }
                        if next_retry_at.is_none_or(|t| Instant::now() >= t) {
                            let rep = bg_outbox.flush_with(transport.as_ref());
                            next_retry_at = rep.retry_after.map(|d| Instant::now() + d);
                        }
                    }
                }
            })
            .ok();

        let rt = Arc::new(ObservabilityRuntime {
            logs_dir: config.logs_dir,
            app_meta: app_meta.clone(),
            session: Arc::clone(&session),
            last_unclean_exit: unclean_exit.clone(),
            frames,
            ops,
            memory,
            watchdog,
            active_view,
            store,
            outbox,
            remote,
            breadcrumbs,
            tx: tx.clone(),
            local_enabled: AtomicBool::new(true),
            shutdown_flag: AtomicBool::new(false),
            worker_handle: Mutex::new(worker_handle),
        });

        if let Some(info) = unclean_exit {
            rt.emit(TelemetryEvent::UncleanExit {
                prev_session_id: info.prev_session_id,
                prev_version: info.prev_version,
                started_at_ms: info.started_at_ms,
                last_heartbeat_at_ms: info.last_heartbeat_at_ms,
                last_active_view: info.last_active_view,
                last_rss_mb: info.last_rss_mb,
            });
        }
        rt.emit(TelemetryEvent::SessionStart {
            previous_unclean_exit: rt.last_unclean_exit.is_some(),
        });

        rt
    });
}

impl ObservabilityRuntime {
    fn emit(&self, event: TelemetryEvent) {
        if !self.local_enabled.load(Ordering::Relaxed) {
            return;
        }
        let env = TelemetryEnvelope::new(
            generate_id("evt"),
            now_unix_ms(),
            self.app_meta.clone(),
            self.session.metadata(),
            event,
        );
        let _ = self.tx.try_send(WorkerMsg::Event(Box::new(env)));
    }
}

/// Gracefully shut down the observability runtime, flush pending events, and remove `session.active.json`.
pub fn shutdown() {
    let Some(rt) = RUNTIME.get() else {
        return;
    };
    if rt.shutdown_flag.swap(true, Ordering::AcqRel) {
        return;
    }
    rt.watchdog.stop();
    let frame_snap = rt.frames.snapshot();
    let mem_snap = rt.memory.snapshot();
    rt.emit(TelemetryEvent::SessionEnd {
        clean: true,
        total_frames: frame_snap.total_frames,
        jank_count: frame_snap.jank_count,
        severe_freeze_count: rt.watchdog.severe_count(),
        peak_rss_mb: mem_snap.peak_rss_mb,
    });
    let _ = rt.tx.send(WorkerMsg::Shutdown);
    if let Ok(mut guard) = rt.worker_handle.lock()
        && let Some(h) = guard.take()
    {
        let _ = h.join();
    }
    rt.session.finish_clean();
}

pub fn record_frame_ms(duration_ms: f64) {
    if let Some(rt) = RUNTIME.get()
        && rt.local_enabled.load(Ordering::Relaxed)
    {
        rt.frames.record_frame_ms(duration_ms);
    }
}

/// Record a frame duration attributed to a specific UI surface (e.g. `"workbench_frame"`,
/// `"commit_log"`, `"diff_viewer"`, `"file_editor"`, `"terminal"`). Slow frames (`>= 50ms`)
/// emit rate-limited `TelemetryEvent::SlowFrame` records and a `tracing::warn!` line.
pub fn record_surface_frame_ms(surface: &str, duration_ms: f64, detail: Option<&str>) {
    if let Some(rt) = RUNTIME.get()
        && rt.local_enabled.load(Ordering::Relaxed)
    {
        let active_view = rt.watchdog.active_view();
        if let Some(evt) =
            rt.frames
                .record_surface_frame_ms(surface, duration_ms, &active_view, detail)
        {
            tracing::warn!(
                target: "graft_observability",
                surface,
                duration_ms = (duration_ms * 10.0).round() / 10.0,
                active_view = %active_view,
                detail = detail.unwrap_or("-"),
                "Slow UI frame"
            );
            rt.emit(evt);
        }
    }
}

pub fn ack_ui_thread() {
    if let Some(rt) = RUNTIME.get() {
        rt.watchdog.ack_main_thread();
    }
}

pub fn set_active_view(view: &str) {
    if let Some(rt) = RUNTIME.get() {
        rt.watchdog.set_active_view(view);
        if let Ok(mut g) = rt.active_view.lock() {
            *g = view.to_string();
        }
    }
}

pub fn record_op(
    category: OpCategory,
    name: &str,
    duration_ms: u64,
    ok: bool,
    item_count: Option<u64>,
) {
    if let Some(rt) = RUNTIME.get() {
        if !rt.local_enabled.load(Ordering::Relaxed) {
            return;
        }
        if let Some(evt) = rt
            .ops
            .record_op(category, name, duration_ms, ok, item_count)
        {
            tracing::warn!(
                target: "graft_observability",
                category = ?category,
                op = name,
                duration_ms,
                ok,
                item_count = ?item_count,
                "Slow or failed operation"
            );
            rt.emit(evt);
        }
    }
}

pub fn record_breadcrumb(event: impl AsRef<str>) {
    if let Some(rt) = RUNTIME.get() {
        if !rt.local_enabled.load(Ordering::Relaxed) {
            return;
        }
        let entry = format!("[+{}ms] {}", rt.session.uptime_ms(), redact(event.as_ref()));
        if let Ok(mut q) = rt.breadcrumbs.lock() {
            if q.len() >= MAX_BREADCRUMBS {
                q.pop_front();
            }
            q.push_back(entry);
        }
    }
}

pub fn recent_breadcrumbs() -> Vec<String> {
    RUNTIME
        .get()
        .and_then(|rt| {
            rt.breadcrumbs
                .lock()
                .ok()
                .map(|q| q.iter().cloned().collect())
        })
        .unwrap_or_default()
}

pub fn record_panic(location: &str, message: &str, thread: &str) {
    if let Some(rt) = RUNTIME.get() {
        rt.session.record_panic_exit();
        let active_view = rt.watchdog.active_view();
        let crumbs = recent_breadcrumbs();
        let env = TelemetryEnvelope::new(
            generate_id("evt"),
            now_unix_ms(),
            rt.app_meta.clone(),
            rt.session.metadata(),
            TelemetryEvent::CrashReport {
                location: redact(location),
                message: redact(message),
                thread: redact(thread),
                active_view,
                breadcrumbs: crumbs,
            },
        );
        // Persist synchronously so CrashReport is never lost if the process exits immediately.
        let _ = rt.store.append_envelope(&env);
        let queue_crash = rt
            .remote
            .lock()
            .map(|r| {
                r.enabled
                    && r.upload_crashes
                    && !r.endpoint.as_deref().unwrap_or("").trim().is_empty()
            })
            .unwrap_or(false);
        if queue_crash {
            let _ = rt.outbox.enqueue(&env);
        }
    }
}

pub fn mark_init_ms(ms: u64) {
    if let Some(rt) = RUNTIME.get()
        && let Some(evt) = rt.ops.mark_init_ms(ms)
    {
        rt.emit(evt);
    }
}

pub fn mark_first_frame_now() {
    if let Some(rt) = RUNTIME.get() {
        let ms = rt.session.uptime_ms();
        if let Some(evt) = rt.ops.mark_first_frame_ms(ms) {
            rt.emit(evt);
        }
    }
}

pub fn mark_first_repo_ready_now() {
    if let Some(rt) = RUNTIME.get() {
        let ms = rt.session.uptime_ms();
        if let Some(evt) = rt.ops.mark_first_repo_ready_ms(ms) {
            rt.emit(evt);
        }
    }
}

pub fn mark_first_frame_ms(ms: u64) {
    if let Some(rt) = RUNTIME.get()
        && let Some(evt) = rt.ops.mark_first_frame_ms(ms)
    {
        rt.emit(evt);
    }
}

pub fn mark_first_repo_ready_ms(ms: u64) {
    if let Some(rt) = RUNTIME.get()
        && let Some(evt) = rt.ops.mark_first_repo_ready_ms(ms)
    {
        rt.emit(evt);
    }
}

pub fn set_open_windows(count: u32) {
    if let Some(rt) = RUNTIME.get() {
        rt.memory.set_open_windows(count);
    }
}

pub fn set_active_ptys(count: u32) {
    if let Some(rt) = RUNTIME.get() {
        rt.memory.set_active_ptys(count);
    }
}

pub fn set_memory_attribution(attr: MemoryAttribution) {
    if let Some(rt) = RUNTIME.get() {
        rt.memory.set_attribution(attr);
    }
}

pub fn inc_active_git_ops() {
    if let Some(rt) = RUNTIME.get() {
        rt.memory.inc_active_git_ops();
    }
}

pub fn dec_active_git_ops() {
    if let Some(rt) = RUNTIME.get() {
        rt.memory.dec_active_git_ops();
    }
}

pub fn set_local_diagnostics_enabled(enabled: bool) {
    if let Some(rt) = RUNTIME.get() {
        rt.local_enabled.store(enabled, Ordering::Relaxed);
    }
}

/// Zero-I/O, lock-free status-bar health badge state: `(has_unclean_exit, severe_freeze_count)`.
pub fn health_badge_state() -> (bool, u64) {
    let Some(rt) = RUNTIME.get() else {
        return (false, 0);
    };
    if !rt.local_enabled.load(Ordering::Relaxed) {
        return (false, 0);
    }
    (rt.last_unclean_exit.is_some(), rt.watchdog.severe_count())
}

pub fn update_remote_config(
    enabled: bool,
    endpoint: Option<String>,
    upload_crashes: bool,
    upload_performance: bool,
) {
    if let Some(rt) = RUNTIME.get()
        && let Ok(mut g) = rt.remote.lock()
    {
        g.enabled = enabled;
        g.endpoint = endpoint;
        g.upload_crashes = upload_crashes;
        g.upload_performance = upload_performance;
    }
}

pub fn logs_dir() -> Option<PathBuf> {
    RUNTIME.get().map(|rt| rt.logs_dir.clone())
}

pub fn snapshot() -> DiagnosticsSnapshot {
    let Some(rt) = RUNTIME.get() else {
        return DiagnosticsSnapshot::default();
    };
    let meta = rt.session.metadata();
    let (remote_upload_enabled, remote_endpoint) = rt
        .remote
        .lock()
        .map(|r| (r.enabled, r.endpoint.clone()))
        .unwrap_or((false, None));

    DiagnosticsSnapshot {
        initialized: true,
        app_version: rt.app_meta.version.clone(),
        install_id: meta.install_id,
        session_id: meta.session_id,
        uptime_ms: meta.uptime_ms,
        session_stats: rt.session.stats(),
        last_unclean_exit: rt.last_unclean_exit.clone(),
        frame: rt.frames.snapshot(),
        recent_slow_frames: rt.frames.recent_slow_frames(),
        warning_freeze_count: rt.watchdog.warning_count(),
        severe_freeze_count: rt.watchdog.severe_count(),
        recent_freezes: rt.watchdog.recent_freezes(),
        recent_slow_ops: rt.ops.recent_slow_ops(),
        startup: rt.ops.startup_milestones(),
        memory: rt.memory.snapshot(),
        crash_logs: list_crash_logs(&rt.logs_dir, 10),
        remote_upload_enabled,
        remote_endpoint,
        outbox_pending_batches: rt.outbox.pending_count(),
    }
}

/// Export a redacted `.zip` diagnostic bundle to `output_zip`.
pub fn export_bundle(output_zip: &Path) -> Result<usize> {
    let Some(rt) = RUNTIME.get() else {
        anyhow::bail!("Observability runtime is not initialized");
    };
    let snap = snapshot();
    let recent_slow_frames: Vec<_> = snap
        .recent_slow_frames
        .iter()
        .take(15)
        .map(|f| {
            serde_json::json!({
                "surface": f.surface,
                "duration_ms": f.duration_ms,
                "active_view": f.active_view,
                "detail": f.detail,
                "timestamp_ms": f.timestamp_ms,
            })
        })
        .collect();
    let recent_slow_ops: Vec<_> = snap
        .recent_slow_ops
        .iter()
        .take(20)
        .map(|o| {
            serde_json::json!({
                "category": o.category,
                "name": o.name,
                "duration_ms": o.duration_ms,
                "ok": o.ok,
                "item_count": o.item_count,
                "timestamp_ms": o.timestamp_ms,
            })
        })
        .collect();
    let recent_freezes: Vec<_> = snap
        .recent_freezes
        .iter()
        .rev()
        .take(10)
        .map(|f| {
            serde_json::json!({
                "severity": f.severity,
                "duration_ms": f.duration_ms,
                "active_view": f.active_view,
                "timestamp_ms": f.timestamp_ms,
            })
        })
        .collect();
    let summary = serde_json::json!({
        "app_version": snap.app_version,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "uptime_ms": snap.uptime_ms,
        "session_stats": snap.session_stats,
        "last_unclean_exit": snap.last_unclean_exit,
        "frame_p50_ms": snap.frame.p50_ms,
        "frame_p95_ms": snap.frame.p95_ms,
        "frame_p99_ms": snap.frame.p99_ms,
        "frame_max_ms": snap.frame.max_ms,
        "jank_count": snap.frame.jank_count,
        "severe_jank_count": snap.frame.severe_jank_count,
        "warning_freeze_count": snap.warning_freeze_count,
        "severe_freeze_count": snap.severe_freeze_count,
        "memory_current_mb": snap.memory.current_rss_mb,
        "memory_peak_mb": snap.memory.peak_rss_mb,
        "open_windows": snap.memory.open_windows,
        "active_git_ops": snap.memory.active_git_ops,
        "active_ptys": snap.memory.active_ptys,
        "memory_attribution": snap.memory.attribution,
        "startup_init_ms": snap.startup.init_ms,
        "startup_first_frame_ms": snap.startup.first_frame_ms,
        "startup_first_repo_ready_ms": snap.startup.first_repo_ready_ms,
        "recent_freezes": recent_freezes,
        "recent_slow_frames": recent_slow_frames,
        "recent_slow_ops": recent_slow_ops,
        "recent_breadcrumbs": recent_breadcrumbs(),
    });
    let summary_text = serde_json::to_string_pretty(&summary)?;
    export_diagnostic_bundle(&rt.logs_dir, output_zip, &summary_text)
}
