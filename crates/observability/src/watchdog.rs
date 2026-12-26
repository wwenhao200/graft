// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Dedicated OS-thread UI freeze (ANR) watchdog with per-stall deduplication.

use crate::schema::FreezeSeverity;
use crate::session::now_unix_ms;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_RECENT_FREEZES: usize = 20;

#[derive(Debug, Clone, Copy)]
pub struct WatchdogConfig {
    pub poll_ms: u64,
    pub warn_ms: u64,
    pub severe_ms: u64,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self {
            poll_ms: 250,
            warn_ms: 500,
            severe_ms: 2000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeEvent {
    pub duration_ms: u64,
    pub severity: FreezeSeverity,
    pub active_view: String,
    pub timestamp_ms: u64,
}

struct WatchdogShared {
    started: Instant,
    armed: AtomicBool,
    stop_lock: Mutex<bool>,
    stop_cvar: Condvar,
    last_ack_rel_ms: AtomicU64,
    warning_count: AtomicU64,
    severe_count: AtomicU64,
    active_view: Mutex<String>,
    recent_freezes: Mutex<VecDeque<FreezeEvent>>,
}

pub struct FreezeWatchdog {
    shared: Arc<WatchdogShared>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl FreezeWatchdog {
    /// Start the background watchdog thread. It stays disarmed until the first
    /// `ack_main_thread()` call so startup initialization does not trigger false freezes.
    pub fn start(
        config: WatchdogConfig,
        on_freeze: impl Fn(FreezeEvent) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(WatchdogShared {
            started: Instant::now(),
            armed: AtomicBool::new(false),
            stop_lock: Mutex::new(false),
            stop_cvar: Condvar::new(),
            last_ack_rel_ms: AtomicU64::new(0),
            warning_count: AtomicU64::new(0),
            severe_count: AtomicU64::new(0),
            active_view: Mutex::new("startup".to_string()),
            recent_freezes: Mutex::new(VecDeque::with_capacity(MAX_RECENT_FREEZES)),
        });

        let bg = Arc::clone(&shared);
        let poll = Duration::from_millis(config.poll_ms.max(5));
        let warn_ms = config.warn_ms.max(10);
        let severe_ms = config.severe_ms.max(warn_ms + 10);

        let handle = thread::Builder::new()
            .name("graft-freeze-watchdog".to_string())
            .spawn(move || {
                let mut last_reported_ack = u64::MAX;
                let mut reported_level: u8 = 0; // 0 = none, 1 = warn, 2 = severe

                loop {
                    let stopped = match bg.stop_lock.lock() {
                        Ok(guard) => {
                            if *guard {
                                true
                            } else {
                                bg.stop_cvar
                                    .wait_timeout(guard, poll)
                                    .map(|(g, _)| *g)
                                    .unwrap_or(true)
                            }
                        }
                        Err(_) => true,
                    };
                    if stopped {
                        break;
                    }
                    if !bg.armed.load(Ordering::Acquire) {
                        continue;
                    }
                    let ack = bg.last_ack_rel_ms.load(Ordering::Acquire);
                    if ack != last_reported_ack {
                        last_reported_ack = ack;
                        reported_level = 0;
                    }
                    let now_rel = bg.started.elapsed().as_millis() as u64;
                    let stall_ms = now_rel.saturating_sub(ack);

                    let next_event = if stall_ms >= severe_ms && reported_level < 2 {
                        reported_level = 2;
                        bg.severe_count.fetch_add(1, Ordering::Relaxed);
                        Some(FreezeSeverity::Severe)
                    } else if stall_ms >= warn_ms && reported_level < 1 {
                        reported_level = 1;
                        bg.warning_count.fetch_add(1, Ordering::Relaxed);
                        Some(FreezeSeverity::Warning)
                    } else {
                        None
                    };

                    if let Some(severity) = next_event {
                        let active_view = bg
                            .active_view
                            .lock()
                            .map(|g| g.clone())
                            .unwrap_or_else(|_| "unknown".to_string());
                        let evt = FreezeEvent {
                            duration_ms: stall_ms,
                            severity,
                            active_view,
                            timestamp_ms: now_unix_ms(),
                        };
                        if let Ok(mut q) = bg.recent_freezes.lock() {
                            if q.len() >= MAX_RECENT_FREEZES {
                                q.pop_front();
                            }
                            q.push_back(evt.clone());
                        }
                        on_freeze(evt);
                    }
                }
            })
            .ok();

        Self {
            shared,
            handle: Mutex::new(handle),
        }
    }

    /// Called periodically from the UI main thread (e.g., on render or foreground heartbeat)
    /// to prove the UI thread is responsive.
    pub fn ack_main_thread(&self) {
        let now_rel = self.shared.started.elapsed().as_millis() as u64;
        self.shared
            .last_ack_rel_ms
            .store(now_rel, Ordering::Release);
        self.shared.armed.store(true, Ordering::Release);
    }

    pub fn set_active_view(&self, view: impl Into<String>) {
        if let Ok(mut guard) = self.shared.active_view.lock() {
            *guard = view.into();
        }
    }

    pub fn active_view(&self) -> String {
        self.shared
            .active_view
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "unknown".to_string())
    }

    pub fn warning_count(&self) -> u64 {
        self.shared.warning_count.load(Ordering::Relaxed)
    }

    pub fn severe_count(&self) -> u64 {
        self.shared.severe_count.load(Ordering::Relaxed)
    }

    pub fn recent_freezes(&self) -> Vec<FreezeEvent> {
        self.shared
            .recent_freezes
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.shared.stop_lock.lock() {
            *guard = true;
            self.shared.stop_cvar.notify_all();
        }
        if let Ok(mut guard) = self.handle.lock()
            && let Some(h) = guard.take()
        {
            let _ = h.join();
        }
    }
}

impl Drop for FreezeWatchdog {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_once_per_stall_and_resets_after_ack() {
        let events = Arc::new(Mutex::new(Vec::<FreezeEvent>::new()));
        let sink = Arc::clone(&events);
        let wd = FreezeWatchdog::start(
            WatchdogConfig {
                poll_ms: 10,
                warn_ms: 35,
                severe_ms: 90,
            },
            move |evt| {
                if let Ok(mut g) = sink.lock() {
                    g.push(evt);
                }
            },
        );
        wd.set_active_view("diff_viewer");
        wd.ack_main_thread();

        // Wait long enough for both Warning (>=35ms) and Severe (>=90ms), plus extra time to verify dedup
        thread::sleep(Duration::from_millis(160));
        wd.ack_main_thread();
        wd.stop();

        let captured = events.lock().expect("events lock");
        assert_eq!(
            captured.len(),
            2,
            "expected 1 warning + 1 severe, got {:?}",
            *captured
        );
        assert_eq!(captured[0].severity, FreezeSeverity::Warning);
        assert_eq!(captured[1].severity, FreezeSeverity::Severe);
        assert_eq!(captured[0].active_view, "diff_viewer");
        assert_eq!(wd.warning_count(), 1);
        assert_eq!(wd.severe_count(), 1);
    }
}
