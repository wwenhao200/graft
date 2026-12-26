# Graft Observability & Diagnostics Module Design

- **Status:** Draft (awaiting review)
- **Date:** 2026-12-26
- **Scope:** Local-first runtime observability (jank, UI freezes, crashes, slow Git/Diff ops, startup & memory health), in-app Diagnostics UI, and a reserved server-submission transport layer.

---

## 1. Motivation & Existing Baseline

Graft currently has a foundational logging setup in `crates/app/src/logging.rs` and `crates/app/src/main.rs`:

- Rolling redacted log file at `<data_dir>/logs/graft.log` (5 MiB rotation to `graft.prev.log`, 7-day retention via `prune_old_logs`).
- Secret & home-path redaction (`redact_secrets`) covering GitHub tokens, `Bearer` headers, and user home directories.
- In-memory breadcrumb ring buffer (`MAX_BREADCRUMBS = 40`).
- Rust `panic` hook writing `<data_dir>/logs/crash-<ts>.log` with uptime, thread info, location, breadcrumbs, and backtrace.
- Basic initialization timing (`startup_ms`).

**What is missing today:**
1. **Jank & UI freeze visibility** — no measurement of GPUI frame durations, dropped frames, or main-thread stalls.
2. **Non-panic crash detection** — hard crashes (OOM, access violation, GPU driver reset, OS force-kill) bypass Rust's panic hook and leave zero trace.
3. **Operation latency attribution** — no structured timing for Git CLI commands, diff computation, syntax highlighting, or commit-graph layout.
4. **Resource health** — no memory (RSS / Working Set) or background concurrency tracking.
5. **Diagnostics UX & future server ingestion** — no in-app view, no one-click redacted diagnostic bundle export, and no transport/outbox abstraction for future server reporting.

---

## 2. Design Goals & Non-Goals

### Goals
- **Local-first, zero-overhead on the hot path:** Atomic counters and bounded ring buffers on the UI thread; all JSONL serialization, disk I/O, and future network retries happen off the main thread.
- **Privacy by construction:** Every event passes through a single redaction pipeline before hitting disk or the outbox. No file contents, diff hunks, commit messages, branch names, author emails, or raw repository paths are ever recorded in telemetry events.
- **Server-submission ready:** Define a versioned event schema, a bounded local outbox queue, and a pluggable `RemoteTransport` trait now—shipped **disabled by default (`remote_upload_enabled = false`)** until a backend collector is ready.
- **Cross-platform parity:** Windows 11 and macOS first (matching Graft's target platforms).

### Non-Goals (Phase 1–2)
- Shipping an active remote backend or third-party proprietary telemetry SDK (e.g., Sentry native SDK) in the initial release.
- Collecting product analytics / user-behavior tracking (clicks, feature funnels). This module is strictly for **stability and performance diagnostics**.

---

## 3. Architecture & Crate Layout

Introduce a lightweight workspace crate `crates/observability` (`graft-observability`) so `crates/app`, `crates/git-core`, and `crates/diff-engine` can emit metrics without circular dependencies.

```text
crates/observability/
├── Cargo.toml            # serde, serde_json, tracing, anyhow; optional windows/libc for RSS
└── src/
    ├── lib.rs            # Public facade: init(), shutdown(), global handle, convenience macros
    ├── schema.rs         # Versioned TelemetryEnvelope (v1) & TelemetryEvent enum
    ├── privacy.rs        # Centralized redaction (tokens, home paths, repo path hashing)
    ├── session.rs        # Session ID, anonymous install ID, session.lock unclean-exit detector
    ├── frame.rs          # Frame duration histogram (P50/P95/P99) & jank tier counters
    ├── watchdog.rs       # Dedicated OS thread detecting UI main-thread freezes (>=500ms / >=2s)
    ├── ops.rs            # Slow-op & startup-stage profiler (Git, Diff, Syntax, Graph, Tree)
    ├── memory.rs         # 30s background sampler for process RSS / Working Set & peak MB
    ├── storage.rs        # Rolling metrics.jsonl writer + redacted diagnostic .zip exporter
    └── transport.rs      # Reserved server submission: TelemetrySink, LocalOutboxQueue, RemoteTransport
```

`crates/app/src/logging.rs` delegates secret/path redaction to `graft_observability::privacy::redact` (single source of truth) and notifies `graft_observability` on panic so panic reports are also indexed in the observability summary and outbox.

---

## 4. Monitored Metrics & Detection Mechanisms

### 4.1 Stability & Crashes
| Signal | Mechanism | Captured Fields |
|---|---|---|
| **Rust Panic** | Existing `install_panic_hook` enhanced with observability context | `location`, redacted `payload`, `thread`, `uptime_ms`, `active_view`, `open_windows`, `breadcrumbs[..40]`, `backtrace` |
| **Unclean Exit / Native Crash** | Write `<data_dir>/logs/session.active.json` on startup (PID, version, start_ts, updated heartbeat every 10s); remove cleanly on graceful shutdown. On next boot, if the file still exists and its PID is no longer alive, emit `UncleanExit`. | `prev_session_id`, `prev_version`, `started_at`, `last_heartbeat_at`, `last_active_view`, `last_rss_mb` |
| **Crash-Free Session Rate** | Rolling local counters in `session_stats.json` (last 30 days / per app version) | `total_sessions`, `clean_exits`, `panic_exits`, `unclean_exits` |

### 4.2 Jank & UI Responsiveness
| Signal | Mechanism | Thresholds / Buckets |
|---|---|---|
| **Frame / Render Duration** | Measure GPUI `Workbench::render` + frame interval delta via lightweight `Instant` hook on the main thread; record into fixed logarithmic buckets (no per-frame heap allocation). Flushed as `FrameWindowSummary` every 60s. | Buckets: `<8ms`, `8–16.7ms`, `16.7–33ms`, `33–50ms`, `50–100ms`, `100–200ms`, `200–500ms`, `>500ms`. Counters: `dropped (>16.7ms)`, `jank (>50ms)`, `severe_jank (>200ms)`. |
| **UI Freeze / ANR Watchdog** | Background OS thread posts a lightweight ping onto the GPUI foreground executor every `250ms` and checks the `AtomicU64` ack timestamp. | Warning freeze: `>= 500ms`; Severe freeze: `>= 2000ms`. Deduplicated per continuous stall; records stall duration + `active_view` + last 15 breadcrumbs. |
| **Interaction Latency** | Explicit `OpTimer` around high-frequency user interactions (`select_commit`, `open_detached_diff`, `switch_repo`). | Logged when exceeding `100ms`; P95 tracked in memory for Diagnostics view. |

### 4.3 Core Business Operations (Git & Diff)
| Category | Instrumentation Point | Slow Threshold & Fields |
|---|---|---|
| **Git CLI** | Central wrapper in `crates/git-core/src/cli.rs` (`run_git` / `run_git_raw`) | Record subcommand name only (e.g., `status`, `log`, `diff`, `blame`, `fetch`—never full args/paths), `duration_ms`, `exit_code`, `stdout_bytes`. Emit `SlowOp` when `> 300ms` or non-zero unexpected failure. |
| **Diff & Syntax** | `crates/diff-engine` & `crates/syntax` entry points | `duration_ms`, `line_count`, `byte_size`. Emit `SlowOp` when `> 150ms`. |
| **Commit Graph / Tree** | DAG layout & Changes tree builder | `duration_ms`, `item_count`. Emit `SlowOp` when `> 100ms`. |

### 4.4 Startup & Resource Health
- **Startup Profile (`StartupProfile`):**
  - `init_ms`: process start → app initialized.
  - `first_frame_ms`: process start → first `Workbench::render` completed.
  - `first_repo_ready_ms`: process start → initial repository status & log loaded.
- **Memory & Concurrency (`MemorySample`, every 30s):**
  - Process RSS / Working Set MB (`GetProcessMemoryInfo` on Windows; `mach_task_basic_info` on macOS) + session peak MB.
  - Active window count, active Git subprocess count, active PTY terminal count.

---

## 5. Reserved Server Submission Architecture

To ensure server reporting can be turned on later with zero refactoring of instrumentation call sites, we separate **collection** from **delivery**.

### 5.1 Versioned Event Envelope (`schema.rs`)
Every event written to `metrics.jsonl` or queued for remote submission uses the same self-describing JSON envelope:

```json
{
  "schema_version": 1,
  "event_id": "0195f8a2-...",
  "timestamp_ms": 1798282333000,
  "app": {
    "name": "graft",
    "version": "0.1.2",
    "os": "windows",
    "os_version": "11",
    "arch": "x86_64",
    "build_profile": "release"
  },
  "session": {
    "install_id": "anon-uuid-v4",
    "session_id": "sess-uuid-v4",
    "uptime_ms": 142380
  },
  "kind": "ui_freeze",
  "payload": {
    "duration_ms": 740,
    "severity": "warning",
    "active_view": "diff_detached",
    "breadcrumbs": ["[+141200ms] select_commit oid=062b08b"]
  }
}
```

### 5.2 Pipeline & Traits (`transport.rs`)

```text
Instrumentation (Frame / Watchdog / Panic / Git / Memory)
        │
        ▼ (non-blocking channel / atomics)
ObservabilityWorker (background thread)
        │
        ├──► LocalJsonlStore   ──► <data_dir>/logs/metrics.jsonl (always on if local diagnostics enabled)
        │
        └──► LocalOutboxQueue  ──► <data_dir>/telemetry/outbox/*.jsonl (active only when remote_upload_enabled)
                    │
                    ▼ (batched every 60s or on clean shutdown; max 50 events / 256 KiB per batch)
             RemoteTransport trait
              ├── NoopTransport      (default when feature `remote-telemetry` is off or endpoint is None)
              └── HttpJsonTransport  (reserved: POST <endpoint>/v1/ingest, gzip JSON, exponential backoff, 429 Retry-After)
```

- **Trait contract:**
  ```rust
  pub enum SendOutcome {
      Accepted,
      RetryAfter(std::time::Duration),
      DroppedClientError(u16), // 4xx non-retryable
  }

  pub trait RemoteTransport: Send + Sync {
      fn send_batch(&self, batch: &[TelemetryEnvelope]) -> anyhow::Result<SendOutcome>;
  }
  ```
- **Outbox safety bounds:** Hard cap of `10 MiB` and `7 days` retention on `<data_dir>/telemetry/outbox/`. Oldest batches are dropped first if offline for long periods—never grows unbounded.
- **Server HTTP contract (reserved for Phase 3):**
  - `POST <remote_endpoint>/v1/ingest`
  - Headers: `Content-Type: application/json`, `Content-Encoding: gzip`, `X-Graft-Schema: 1`, optional `Authorization: Bearer <token>` (configured via env/build-time config, never logged).
  - Body: `{ "batch_id": "...", "events": [ TelemetryEnvelope, ... ] }`.
  - Compatible with a lightweight self-hosted collector (Rust/Go/Cloudflare Worker) or an adapter forwarding into ClickHouse / Sentry / OpenTelemetry.

---

## 6. Configuration & Privacy Controls (`crates/app/src/config.rs`)

Add an optional `telemetry: TelemetryConfig` section to `AppConfig` (with `#[serde(default)]` for backwards compatibility):

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryConfig {
    #[serde(default = "default_true")]
    pub local_diagnostics_enabled: bool,
    #[serde(default)]
    pub remote_upload_enabled: bool,          // Default: false (explicit opt-in)
    #[serde(default)]
    pub remote_endpoint: Option<String>,      // Reserved server URL
    #[serde(default = "default_true")]
    pub upload_crashes: bool,                 // Granular toggle when remote enabled
    #[serde(default = "default_true")]
    pub upload_performance: bool,             // Granular toggle when remote enabled
    #[serde(default = "default_true")]
    pub show_health_indicator: bool,          // Status-bar badge only on anomaly
}
```

**Privacy Guarantees:**
- All text fields pass through `privacy::redact` before storage or upload.
- Repository identities are represented only by a salted/truncated hash or omitted—never raw filesystem paths or remote URLs.
- Users can reset their anonymous `install_id`, clear local logs/metrics, or disable remote upload at any time.

---

## 7. In-App UI Surface (`crates/ui-shell` & `crates/app`)

1. **Status Bar Health Indicator (Silent by Default):**
   - Invisible during normal operation to keep the IntelliJ *Islands* chrome clean.
   - Displays a subtle warning pill only when:
     - The previous session ended with an `UncleanExit` or `Panic`, or
     - A severe UI freeze (`>= 2s`) occurred in the current session.
   - Clicking the pill opens the Diagnostics modal.

2. **Diagnostics Modal (`IntModalDialog`):**
   - Accessible via Command Palette (`Diagnostics: Open Performance & Crash Monitor`), Help/Settings menu, or the status bar pill.
   - **Summary strip:** Crash-Free rate, Frame P95 / Jank count, Current & Peak Memory (MB), Reporting mode (`Local Only` vs `Remote Enabled`).
   - **Three tabs:**
     - **Performance & Jank:** Frame-time bucket breakdown + recent UI freeze events with breadcrumbs.
     - **Slow Operations:** Recent slow Git / Diff / Highlight / Graph operations sorted by duration.
     - **Crashes & Sessions:** List of `crash-*.log` files and unclean-exit records with redacted preview.
   - **Footer actions:** `Export Diagnostic Bundle (.zip)` (packages redacted `graft.log`, recent `crash-*.log`, `metrics.jsonl`, and sanitized `system-info.json`), `Open Logs Folder`, `Copy Summary`.

---

## 8. Phased Implementation & Verification Plan

### Phase 1 — Core Observability Engine + Reserved Server Layer
- Create `crates/observability` with `schema`, `privacy`, `session` (unclean-exit lock), `frame`, `watchdog`, `ops`, `memory`, `storage`, and `transport` (`LocalOutboxQueue` + `RemoteTransport` trait + `NoopTransport`).
- Wire `logging.rs` redaction and panic hook into `graft-observability`.
- Instrument `main.rs` (startup stages, clean shutdown), `workbench.rs` (frame timing, active view, watchdog heartbeat), and `crates/git-core/src/cli.rs` (Git command timing).

### Phase 2 — Diagnostics UI & Bundle Export
- Add `TelemetryConfig` to `config.rs` and Settings UI (with disabled/reserved remote endpoint settings clearly labeled).
- Build Diagnostics modal via `crates/ui-shell` (`IntModalDialog`) and conditional status-bar health pill.
- Implement one-click redacted `.zip` diagnostic bundle export.

### Phase 3 — Remote Server Submission (Deferred until Server Ready)
- Enable `remote-telemetry` Cargo feature implementing `HttpJsonTransport` (gzip POST + retry/backoff).
- Connect to your chosen ingestion endpoint (self-hosted collector / Cloudflare Worker / OTLP bridge) and add explicit opt-in consent prompt.

### Verification Plan
- **Unit tests (`crates/observability`):** redaction coverage, histogram P50/P95/P99 accuracy, unclean-exit state transitions, synthetic freeze watchdog trigger, outbox size/retention eviction, JSON envelope schema roundtrip.
- **Integration & UI verification:** `scripts/verify-and-build.ps1` (clippy, unit tests, release build) and `dist\graft.exe --verify-ui` confirming clean startup, zero frame regression, and clean shutdown removing `session.active.json`.
