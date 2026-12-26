# Graft Observability & Diagnostics Module Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Graft's local-first observability and diagnostics module (`crates/observability`) covering jank, UI freezes, panic & unclean-exit crashes, slow Git/Diff operations, startup stages, memory health, an in-app Diagnostics modal, and a reserved server-submission outbox/transport layer.

**Architecture:** Introduce a lightweight workspace crate `crates/observability` (`graft-observability`) with zero hot-path allocations (atomics + fixed histogram buckets + bounded ring buffers) feeding a background worker thread that writes redacted JSONL logs locally and optionally queues batches into a bounded disk outbox for a pluggable `RemoteTransport` trait (defaulting to `NoopTransport`). Wire instrumentation into `crates/git-core` and `crates/app`, and surface live diagnostics via `IntModalDialog` and a silent-when-healthy status-bar pill.

**Tech Stack:** Rust (Edition 2024), `serde`, `serde_json`, `tracing`, `anyhow`, `sha2`, `hex`, GPUI / `graft-ui-shell` (`IntModalDialog`, `IntUiPalette`), Win32 `K32GetProcessMemoryInfo` / macOS `mach_task_basic_info`.

**Spec:** `docs/superpowers/specs/2026-12-26-observability-design.md`

## Global Constraints

- Repository code, comments, identifiers, and commit messages MUST be in English (`Apache-2.0` SPDX header on all new `.rs` files).
- Privacy by construction: every persisted or queued telemetry event MUST pass through `graft_observability::privacy::redact`; never record file contents, diff hunks, commit messages, branch names, author emails, or raw repository paths.
- Remote upload MUST be disabled by default (`remote_upload_enabled = false`, `remote_endpoint = None`, `NoopTransport`).
- Zero new third-party crates required for ZIP export (use a small pure-Rust standard STORED + CRC32 ZIP writer so offline builds stay clean).
- UI rules (`AGENTS.md` Section 5): Diagnostics modal MUST use `IntModalDialog` from `crates/ui-shell`; all dimensions/fonts MUST scale via `p.s(...)` and `p.font(...)`; status-bar health pill MUST be hidden when healthy.
- Never commit untracked local artifacts (`dist/`, `docs/NEXT_IMPROVEMENTS_BACKLOG.md`, `int-ui-spec/`, `scripts/cdp_figma_*.py`, `ui-capture/`).

## Review Focus

1. **Corrupted or truncated `session.active.json` / `session_stats.json` on disk** — must degrade gracefully to defaults without panicking on startup (tested in Task 2).
2. **Stale lock file left by a still-running second Graft instance** — must NOT falsely report `UncleanExit` when the PID in `session.active.json` is still alive (tested in Task 2).
3. **Zero-frame or extreme-duration frames (`0ms`, `u64::MAX`)** — histogram percentiles (`P50/P95/P99`) must never divide by zero or panic on overflow (tested in Task 3).
4. **Offline outbox growth under sustained event bursts** — `LocalOutboxQueue` must evict oldest files once the `10 MiB` cap is reached and never fill disk (tested in Task 5).
5. **Backwards compatibility of existing user `settings.json`** — loading an older `settings.json` without a `telemetry` field must deserialize cleanly with `TelemetryConfig::default()` (`remote_upload_enabled == false`) (tested in Task 6).

---

### Task 1: Workspace Crate `crates/observability` — Privacy Redaction & Versioned Schema

**Files:**
- Modify: `Cargo.toml`
- Create: `crates/observability/Cargo.toml`
- Create: `crates/observability/src/lib.rs`
- Create: `crates/observability/src/privacy.rs`
- Create: `crates/observability/src/schema.rs`

**Interfaces:**
- Produces:
  - `graft_observability::privacy::redact(input: &str) -> String`
  - `graft_observability::privacy::hash_identifier(raw: &str) -> String`
  - `graft_observability::schema::{SCHEMA_VERSION, AppMetadata, SessionMetadata, TelemetryEnvelope, TelemetryEvent, FreezeSeverity, OpCategory}`

- [ ] **Step 1: Register `crates/observability` in workspace `Cargo.toml` and create `crates/observability/Cargo.toml`**

Add `"crates/observability"` to `[workspace].members` and `graft-observability = { path = "crates/observability" }` to `[workspace.dependencies]` in `Cargo.toml`.
Create `crates/observability/Cargo.toml` with dependencies: `anyhow`, `serde`, `serde_json`, `tracing`, `sha2`, `hex`, and `[dev-dependencies] tempfile`. Add optional `[target.'cfg(windows)'.dependencies] windows = { version = "0.62", features = ["Win32_Foundation", "Win32_System_ProcessStatus", "Win32_System_Threading"] }`.

- [ ] **Step 2: Write unit tests in `crates/observability/src/privacy.rs` and `crates/observability/src/schema.rs`**

Tests to include:
- `privacy::tests::redacts_tokens_and_home_paths` — asserts `ghp_`, `gho_`, `ghu_`, `ghs_`, `github_pat_`, `Bearer `, `C:\Users\alice\...`, `/Users/bob/...`, `/home/carol/...`, and URL query tokens (`?token=abc&x=1`) are redacted.
- `privacy::tests::hash_identifier_is_stable_and_short` — asserts `hash_identifier("E:\\code\\secret-repo")` returns a deterministic 12-char hex string that does not contain the input.
- `schema::tests::envelope_roundtrips_with_schema_version_1` — serializes and deserializes `TelemetryEnvelope` containing `TelemetryEvent::UiFreeze` and asserts `schema_version == 1` and `"kind":"ui_freeze"`.

- [ ] **Step 3: Implement `privacy.rs`, `schema.rs`, and initial `lib.rs`**

- `privacy::redact(input: &str) -> String`: redact GitHub tokens, `Bearer ` tokens, OS home-directory usernames (Windows/macOS/Linux), and sensitive URL query params (`token=`, `access_token=`, `key=`, `secret=`).
- `privacy::hash_identifier(raw: &str) -> String`: SHA-256 hex prefix (12 chars).
- `schema.rs`: `SCHEMA_VERSION: u32 = 1`, `TelemetryEnvelope`, `AppMetadata`, `SessionMetadata`, and tagged `#[serde(tag = "kind", content = "payload", rename_all = "snake_case")] pub enum TelemetryEvent` covering `SessionStart`, `SessionEnd`, `UncleanExit`, `CrashReport`, `FrameWindowSummary`, `UiFreeze`, `SlowOp`, `StartupProfile`, `MemorySample`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p graft-observability`
Expected: PASS (3+ tests passing).

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml crates/observability
git commit -m "feat(observability): add graft-observability crate with privacy redaction and v1 schema"
```

---

### Task 2: Session Lifecycle & Unclean-Exit / Native-Crash Detector

**Files:**
- Create: `crates/observability/src/session.rs`
- Modify: `crates/observability/src/lib.rs`

**Interfaces:**
- Consumes: `schema::{SessionMetadata, TelemetryEvent}`
- Produces:
  - `graft_observability::session::{SessionManager, SessionStats, UncleanExitInfo}`
  - `SessionManager::start(logs_dir: &Path, app_version: &str) -> (Self, Option<UncleanExitInfo>)`
  - `SessionManager::heartbeat(&self, active_view: &str, rss_mb: u32)`
  - `SessionManager::record_panic_exit(&self)`
  - `SessionManager::finish_clean(&self)`
  - `SessionManager::stats(&self) -> SessionStats`

- [ ] **Step 1: Write failing unit tests in `crates/observability/src/session.rs`**

Tests to include:
- `clean_start_and_finish_increments_clean_exits` — start + `finish_clean` removes `session.active.json`, next start sees `None` unclean exit and `stats.clean_exits == 1`, `stats.crash_free_rate() == 1.0`.
- `stale_dead_pid_triggers_unclean_exit` — write `session.active.json` with a known-dead PID (`u32::MAX - 1`), start `SessionManager`, assert `Some(UncleanExitInfo)` returned and `stats.unclean_exits == 1`.
- `live_pid_does_not_trigger_false_unclean_exit` — write `session.active.json` with `std::process::id()`, start `SessionManager`, assert `None` (Review Focus #2).
- `corrupted_json_files_degrade_gracefully` — write `"not json{"` into `session.active.json` and `session_stats.json`, assert `SessionManager::start` succeeds with defaults (Review Focus #1).

- [ ] **Step 2: Implement `crates/observability/src/session.rs`**

Persist anonymous `install_id` (UUIDv4-format random hex generated from OS/time entropy without extra crates) in `<logs_dir>/install.id`, active session marker in `<logs_dir>/session.active.json`, and rolling counters in `<logs_dir>/session_stats.json`. Implement `is_pid_alive(pid: u32) -> bool` using Win32 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `GetExitCodeProcess` on Windows and `kill(pid, 0)` on Unix.

- [ ] **Step 3: Run tests to verify they pass**

Run: `cargo test -p graft-observability session`
Expected: PASS (4 tests passing).

- [ ] **Step 4: Commit**

```bash
git add crates/observability/src/session.rs crates/observability/src/lib.rs
git commit -m "feat(observability): add session lifecycle and unclean-exit crash detector"
```

---

### Task 3: Frame/Jank Histogram Tracker & UI Freeze Watchdog

**Files:**
- Create: `crates/observability/src/frame.rs`
- Create: `crates/observability/src/watchdog.rs`
- Modify: `crates/observability/src/lib.rs`

**Interfaces:**
- Consumes: `schema::{FreezeSeverity, TelemetryEvent}`
- Produces:
  - `graft_observability::frame::{FrameTracker, FrameSnapshot, BUCKET_UPPER_BOUNDS_MS}`
  - `FrameTracker::record_frame_ms(&self, duration_ms: f64)`
  - `FrameTracker::snapshot(&self) -> FrameSnapshot`
  - `FrameTracker::take_window_summary(&self) -> Option<TelemetryEvent>`
  - `graft_observability::watchdog::{FreezeWatchdog, WatchdogConfig, FreezeEvent}`
  - `FreezeWatchdog::start(config: WatchdogConfig, on_freeze: impl Fn(FreezeEvent) + Send + Sync + 'static) -> Self`
  - `FreezeWatchdog::ack_main_thread(&self)`
  - `FreezeWatchdog::set_active_view(&self, view: impl Into<String>)`
  - `FreezeWatchdog::stop(&self)`

- [ ] **Step 1: Write failing unit tests in `frame.rs` and `watchdog.rs`**

Tests to include:
- `frame::tests::empty_tracker_returns_zero_percentiles` — asserts `p50_ms == 0.0`, `p95_ms == 0.0`, `p99_ms == 0.0`, `total_frames == 0`, and `take_window_summary()` returns `None` (Review Focus #3).
- `frame::tests::buckets_percentiles_and_jank_tiers` — records 90 frames at `6.0ms`, 7 frames at `25.0ms`, 2 frames at `80.0ms`, 1 frame at `350.0ms`; asserts `dropped_count == 10`, `jank_count == 3`, `severe_jank_count == 1`, `p50_ms <= 8.0`, `p95_ms <= 33.0`, `p99_ms >= 200.0`, and extreme values (`0.0`, `f64::MAX`, `f64::NAN`) do not panic (Review Focus #3).
- `watchdog::tests::triggers_once_per_stall_and_resets_after_ack` — starts `FreezeWatchdog` with fast test intervals (`poll_ms: 15`, `warn_ms: 40`, `severe_ms: 100`), does not call `ack_main_thread`, verifies warning then severe freeze fires without duplicate spam, then calls `ack_main_thread()` and `stop()`.

- [ ] **Step 2: Implement `frame.rs` and `watchdog.rs`**

- `frame.rs`: 8 atomic bucket counters (`[AtomicU64; 8]` for `<8`, `<16.7`, `<33`, `<50`, `<100`, `<200`, `<500`, `>=500` ms) + atomic `dropped (>16.7ms)`, `jank (>50ms)`, `severe_jank (>200ms)`, `max_ms_x100`.
- `watchdog.rs`: dedicated thread sleeping `poll_ms` (default `250ms`), comparing elapsed time since `last_ack_ms` against `warn_ms` (`500ms`) and `severe_ms` (`2000ms`), emitting at most one warning and one severe event per continuous stall until `ack_main_thread()` advances.

- [ ] **Step 3: Run tests to verify they pass**

Run: `cargo test -p graft-observability frame watchdog`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add crates/observability/src/frame.rs crates/observability/src/watchdog.rs crates/observability/src/lib.rs
git commit -m "feat(observability): add frame jank histogram and UI freeze watchdog"
```

---

### Task 4: Slow-Op / Startup Profiler & Process Memory Sampler

**Files:**
- Create: `crates/observability/src/ops.rs`
- Create: `crates/observability/src/memory.rs`
- Modify: `crates/observability/src/lib.rs`

**Interfaces:**
- Consumes: `schema::{OpCategory, TelemetryEvent}`
- Produces:
  - `graft_observability::ops::{OpTracker, SlowOpRecord, StartupMilestones}`
  - `OpTracker::record_op(&self, category: OpCategory, name: &str, duration_ms: u64, ok: bool, item_count: Option<u64>) -> Option<TelemetryEvent>`
  - `OpTracker::recent_slow_ops(&self) -> Vec<SlowOpRecord>`
  - `OpTracker::mark_init_ms(&self, ms: u64)`, `mark_first_frame_ms(&self, ms: u64)`, `mark_first_repo_ready_ms(&self, ms: u64)`
  - `graft_observability::memory::{sample_process_rss_mb, MemoryTracker, MemorySnapshot}`

- [ ] **Step 1: Write failing unit tests in `ops.rs` and `memory.rs`**

Tests to include:
- `ops::tests::emits_only_above_threshold_or_failure` — fast `Git` op (`40ms`, `ok=true`) returns `None`; slow `Git` op (`350ms`, `ok=true`) returns `Some(TelemetryEvent::SlowOp)`; failed `Git` op (`15ms`, `ok=false`) returns `Some(TelemetryEvent::SlowOp)`.
- `ops::tests::recent_slow_ops_capped_at_50` — records 60 slow ops, verifies ring buffer holds 50 newest.
- `ops::tests::startup_milestones_recorded_once` — verifies `init_ms`, `first_frame_ms`, `first_repo_ready_ms` capture first value and ignore subsequent calls.
- `memory::tests::sample_process_rss_is_non_zero_on_supported_os` — asserts `sample_process_rss_mb() > 0` on Windows/macOS and `MemoryTracker::record_sample` updates `current_mb` and `peak_mb`.

- [ ] **Step 2: Implement `ops.rs` and `memory.rs`**

- Default thresholds: `Git => 300ms`, `Diff => 150ms`, `Syntax => 150ms`, `Graph => 100ms`, `Interaction => 100ms`.
- `memory.rs`: Windows `K32GetProcessMemoryInfo` (`WorkingSetSize / (1024 * 1024)`) and macOS `mach_task_basic_info` (`resident_size / (1024 * 1024)`), fallback `0` on other targets.

- [ ] **Step 3: Run tests to verify they pass**

Run: `cargo test -p graft-observability ops memory`
Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add crates/observability/src/ops.rs crates/observability/src/memory.rs crates/observability/src/lib.rs
git commit -m "feat(observability): add slow-op profiler, startup milestones, and RSS memory sampler"
```

---

### Task 5: Local JSONL Store, Pure-Rust ZIP Bundle Exporter, Reserved Server Outbox & Global Facade

**Files:**
- Create: `crates/observability/src/storage.rs`
- Create: `crates/observability/src/transport.rs`
- Modify: `crates/observability/src/lib.rs`

**Interfaces:**
- Consumes: `privacy`, `schema`, `session`, `frame`, `watchdog`, `ops`, `memory`
- Produces:
  - `graft_observability::storage::{LocalJsonlStore, export_diagnostic_bundle}`
  - `graft_observability::transport::{SendOutcome, RemoteTransport, NoopTransport, LocalOutboxQueue}`
  - `graft_observability::{ObservabilityConfig, DiagnosticsSnapshot, init, shutdown, snapshot, record_frame_ms, ack_ui_thread, set_active_view, record_op, record_breadcrumb, recent_breadcrumbs, record_panic, mark_init_ms, mark_first_frame_ms, mark_first_repo_ready_ms, export_bundle}`

- [ ] **Step 1: Write failing unit tests in `storage.rs` and `transport.rs`**

Tests to include:
- `storage::tests::rotates_metrics_jsonl_over_limit` — verifies rotation to `metrics.prev.jsonl` when file exceeds configured max bytes.
- `storage::tests::exports_valid_redacted_zip_bundle` — creates fake `graft.log` (with `Bearer secret123`), `crash-1.log`, `metrics.jsonl`, runs `export_diagnostic_bundle`, verifies output starts with ZIP magic `PK\x03\x04`, ends with EOCD `PK\x05\x06`, contains `system-info.json`, and does NOT contain `secret123`.
- `transport::tests::outbox_evicts_oldest_when_exceeding_byte_cap` — sets `max_bytes: 512`, enqueues 20 envelopes, asserts total outbox size stays `<= 512` bytes and newest batch survives (Review Focus #4).
- `transport::tests::flush_respects_accepted_retry_and_drop_outcomes` — uses a `MockTransport` returning `Accepted` (deletes batch), `RetryAfter` (keeps batch), and `DroppedClientError(400)` (deletes batch).

- [ ] **Step 2: Implement `storage.rs`, `transport.rs`, and full `lib.rs` global facade**

- `storage.rs`: 5 MiB rotation (`metrics.jsonl` → `metrics.prev.jsonl`), 7-day pruning, pure-Rust standard ZIP (STORED + CRC32) writer packaging redacted logs + `metrics.jsonl` + `system-info.json`.
- `transport.rs`: `RemoteTransport` trait, `NoopTransport`, `LocalOutboxQueue` (`<data_dir>/telemetry/outbox/`, default `10 MiB` / 7-day cap), and reserved `HttpJsonTransportConfig` struct documenting `POST <endpoint>/v1/ingest` + `X-Graft-Schema: 1`.
- `lib.rs`: background worker thread draining an `mpsc` channel, flushing 60s `FrameWindowSummary`, 30s `MemorySample`, 10s session heartbeat, and outbox drain; exposes ergonomic global functions (`init`, `shutdown`, `snapshot`, etc.) that are safe no-ops when uninitialized (e.g., in unit tests or `--smoke-test`).

- [ ] **Step 3: Run tests to verify they pass**

Run: `cargo test -p graft-observability`
Expected: PASS (all crate unit tests passing).

- [ ] **Step 4: Commit**

```bash
git add crates/observability
git commit -m "feat(observability): add JSONL store, redacted ZIP exporter, reserved outbox transport, and runtime facade"
```

---

### Task 6: Instrument `crates/git-core` & `crates/app` Runtime (`config`, `logging`, `main`, `workbench`)

**Files:**
- Modify: `crates/git-core/Cargo.toml`
- Modify: `crates/git-core/src/cli.rs`
- Modify: `crates/app/Cargo.toml`
- Modify: `crates/app/src/config.rs`
- Modify: `crates/app/src/logging.rs`
- Modify: `crates/app/src/main.rs`
- Modify: `crates/app/src/workbench.rs`

**Interfaces:**
- Consumes: `graft_observability::{init, shutdown, record_op, record_frame_ms, ack_ui_thread, set_active_view, record_panic, mark_init_ms, mark_first_frame_ms, mark_first_repo_ready_ms, privacy::redact}`
- Produces:
  - `graft_app::config::TelemetryConfig` on `AppSettings`

- [ ] **Step 1: Add `TelemetryConfig` to `AppSettings` in `crates/app/src/config.rs` with backwards-compat test**

Add `#[serde(default)] pub telemetry: TelemetryConfig` to `AppSettings`.
Write unit test `config::tests::legacy_settings_json_defaults_telemetry_with_upload_disabled` asserting an old JSON payload without `"telemetry"` deserializes cleanly with `local_diagnostics_enabled == true` and `remote_upload_enabled == false` (Review Focus #5).

- [ ] **Step 2: Instrument `crates/git-core/src/cli.rs`**

Add `graft-observability.workspace = true` to `crates/git-core/Cargo.toml`.
In `run_git`, `run_git_bytes`, and `run_git_with_stdin`, time execution with `Instant::now()`, extract the Git subcommand name safely (first arg not starting with `-`, e.g., `"status"`, `"log"`, `"diff"`, `"blame"`, `"fetch"`, never full paths/args), and call `graft_observability::record_op(OpCategory::Git, subcmd, elapsed_ms, ok, None)`.

- [ ] **Step 3: Wire `logging.rs`, `main.rs`, and `workbench.rs`**

- `crates/app/Cargo.toml`: add `graft-observability.workspace = true`.
- `logging.rs`: delegate `redact_secrets` to `graft_observability::privacy::redact`, forward `record_breadcrumb` to `graft_observability::record_breadcrumb`, and invoke `graft_observability::record_panic(...)` inside `install_panic_hook`.
- `main.rs`: initialize `graft_observability::init(...)` (when `!smoke_test` and `settings.telemetry.local_diagnostics_enabled`), record `mark_init_ms`, and call `graft_observability::shutdown()` before `main` returns.
- `workbench.rs`:
  - At the start/end of `Workbench::render`, measure render duration via `Instant::now()` and call `graft_observability::record_frame_ms(...)`, `ack_ui_thread()`, and `mark_first_frame_ms(...)`.
  - Update `set_active_view(...)` on center tab / modal changes, and call `mark_first_repo_ready_ms(...)` when the first repo refresh completes.

- [ ] **Step 4: Run workspace tests to verify compilation and tests**

Run: `cargo test -p graft-git-core -p graft-app`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/git-core crates/app/Cargo.toml crates/app/src/config.rs crates/app/src/logging.rs crates/app/src/main.rs crates/app/src/workbench.rs
git commit -m "feat(app): wire observability runtime into git-core, logging, startup, and workbench render loop"
```

---

### Task 7: In-App Diagnostics Modal, Status-Bar Health Pill, Settings Controls & i18n

**Files:**
- Modify: `crates/i18n/locales/en.yml`
- Modify: `crates/i18n/locales/zh-CN.yml`
- Modify: `crates/app/src/workbench.rs`
- Modify: `crates/app/src/views/overlays.rs`
- Modify: `crates/app/src/views/stripes.rs`

**Interfaces:**
- Consumes: `graft_observability::{snapshot, export_bundle, DiagnosticsSnapshot}`, `graft_ui_shell::IntModalDialog`
- Produces:
  - Diagnostics modal (`diagnostics-modal`) with 3 tabs (`Performance`, `SlowOps`, `Crashes`) and `Export Diagnostic Bundle (.zip)` / `Open Logs Folder` / `Copy Summary` actions.
  - Conditional status-bar health pill (visible only when `last_unclean_exit.is_some()` or `severe_freeze_count > 0`).
  - Settings section for Local Diagnostics + reserved Remote Upload opt-in & endpoint configuration.

- [ ] **Step 1: Add i18n keys to `crates/i18n/locales/en.yml` and `zh-CN.yml`**

Add `diagnostics.*` keys (title, tabs, summary cards, actions, status-bar pill tooltip, export toast) and `settings.diagnostics.*` keys (local diagnostics toggle, reserved remote upload opt-in toggle, endpoint placeholder, privacy notice).

- [ ] **Step 2: Add Diagnostics modal state & actions in `crates/app/src/workbench.rs`**

Add `diagnostics_open: bool`, `diagnostics_tab: DiagnosticsTab`, `open_diagnostics()`, `close_diagnostics()`, `export_diagnostic_bundle()`, and `open_logs_folder()`. Register `"Diagnostics: Open Performance & Crash Monitor"` in Search Everywhere / Command Palette actions.

- [ ] **Step 3: Render Diagnostics Modal in `crates/app/src/views/overlays.rs` and Health Pill in `crates/app/src/views/stripes.rs`**

- In `overlays.rs`: build `render_diagnostics_modal` using `IntModalDialog::new("diagnostics-modal", ...)` with:
  - Top 4-metric summary strip (Crash-Free %, Frame P95 / Jank count, Memory Current/Peak MB, Reporting Mode `Local Only` / `Remote Reserved`).
  - Tab bar switching between **Performance & Jank** (bucket bars + recent UI freezes), **Slow Operations** (recent slow Git/Diff ops), and **Crashes & Sessions** (crash files + unclean-exit notice).
  - Footer buttons: `Export Bundle (.zip)`, `Open Logs Folder`, `Copy Summary`, `Close`.
- In `overlays.rs` (Settings modal): add Diagnostics & Telemetry controls bound to `settings_draft.telemetry` (with Remote Endpoint clearly marked as reserved/opt-in).
- In `stripes.rs` (`render_status_bar`): render health pill ONLY when `settings.telemetry.show_health_indicator` is true AND (`snap.last_unclean_exit.is_some()` || `snap.severe_freeze_count > 0`); clicking opens the Diagnostics modal.

- [ ] **Step 4: Run full verification pipeline (`verify-and-build.ps1` + `--verify-ui`)**

Run: `powershell -ExecutionPolicy Bypass -File scripts/verify-and-build.ps1`
Run: `dist\graft.exe --verify-ui`
Expected: All checks pass (exit 0), `dist\graft-windows-x86_64.zip` produced, `--verify-ui` exits 0.

- [ ] **Step 5: Commit**

```bash
git add crates/i18n crates/app/src/workbench.rs crates/app/src/views/overlays.rs crates/app/src/views/stripes.rs
git commit -m "feat(ui): add Diagnostics modal, conditional status-bar health pill, and telemetry settings"
```
