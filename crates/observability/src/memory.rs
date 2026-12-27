// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Low-frequency process RSS / Working Set memory and concurrency sampler.

use crate::schema::{MemoryAttribution, TelemetryEvent};
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemorySnapshot {
    pub current_rss_mb: u32,
    pub peak_rss_mb: u32,
    pub open_windows: u32,
    pub active_git_ops: u32,
    pub active_ptys: u32,
    pub attribution: MemoryAttribution,
}

pub struct MemoryTracker {
    current_rss_mb: AtomicU32,
    peak_rss_mb: AtomicU32,
    open_windows: AtomicU32,
    active_git_ops: AtomicU32,
    active_ptys: AtomicU32,
    commits: AtomicU32,
    status_entries: AtomicU32,
    changes_cache_kb: AtomicU32,
    diff_tabs: AtomicU32,
    file_tabs: AtomicU32,
    project_dir_entries: AtomicU32,
}

impl Default for MemoryTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryTracker {
    pub fn new() -> Self {
        Self {
            current_rss_mb: AtomicU32::new(0),
            peak_rss_mb: AtomicU32::new(0),
            open_windows: AtomicU32::new(1),
            active_git_ops: AtomicU32::new(0),
            active_ptys: AtomicU32::new(0),
            commits: AtomicU32::new(0),
            status_entries: AtomicU32::new(0),
            changes_cache_kb: AtomicU32::new(0),
            diff_tabs: AtomicU32::new(0),
            file_tabs: AtomicU32::new(0),
            project_dir_entries: AtomicU32::new(0),
        }
    }

    pub fn set_attribution(&self, attr: MemoryAttribution) {
        self.commits.store(attr.commits, Ordering::Relaxed);
        self.status_entries
            .store(attr.status_entries, Ordering::Relaxed);
        self.changes_cache_kb
            .store(attr.changes_cache_kb, Ordering::Relaxed);
        self.diff_tabs.store(attr.diff_tabs, Ordering::Relaxed);
        self.file_tabs.store(attr.file_tabs, Ordering::Relaxed);
        self.project_dir_entries
            .store(attr.project_dir_entries, Ordering::Relaxed);
    }

    fn load_attribution(&self) -> MemoryAttribution {
        MemoryAttribution {
            commits: self.commits.load(Ordering::Relaxed),
            status_entries: self.status_entries.load(Ordering::Relaxed),
            changes_cache_kb: self.changes_cache_kb.load(Ordering::Relaxed),
            diff_tabs: self.diff_tabs.load(Ordering::Relaxed),
            file_tabs: self.file_tabs.load(Ordering::Relaxed),
            project_dir_entries: self.project_dir_entries.load(Ordering::Relaxed),
        }
    }

    pub fn set_open_windows(&self, count: u32) {
        self.open_windows.store(count, Ordering::Relaxed);
    }

    pub fn inc_active_git_ops(&self) {
        self.active_git_ops.fetch_add(1, Ordering::Relaxed);
    }

    pub fn dec_active_git_ops(&self) {
        let mut cur = self.active_git_ops.load(Ordering::Relaxed);
        while cur > 0 {
            match self.active_git_ops.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
    }

    pub fn set_active_ptys(&self, count: u32) {
        self.active_ptys.store(count, Ordering::Relaxed);
    }

    /// Sample OS process memory and update current + peak counters.
    pub fn record_sample(&self) -> (MemorySnapshot, TelemetryEvent) {
        let rss_mb = sample_process_rss_mb();
        self.current_rss_mb.store(rss_mb, Ordering::Relaxed);
        let prev_peak = self.peak_rss_mb.fetch_max(rss_mb, Ordering::Relaxed);
        let peak_rss_mb = prev_peak.max(rss_mb);
        let attribution = self.load_attribution();
        let snap = MemorySnapshot {
            current_rss_mb: rss_mb,
            peak_rss_mb,
            open_windows: self.open_windows.load(Ordering::Relaxed),
            active_git_ops: self.active_git_ops.load(Ordering::Relaxed),
            active_ptys: self.active_ptys.load(Ordering::Relaxed),
            attribution,
        };
        let event = TelemetryEvent::MemorySample {
            rss_mb: snap.current_rss_mb,
            peak_rss_mb: snap.peak_rss_mb,
            open_windows: snap.open_windows,
            active_git_ops: snap.active_git_ops,
            active_ptys: snap.active_ptys,
            attribution: Some(attribution),
        };
        (snap, event)
    }

    pub fn snapshot(&self) -> MemorySnapshot {
        MemorySnapshot {
            current_rss_mb: self.current_rss_mb.load(Ordering::Relaxed),
            peak_rss_mb: self.peak_rss_mb.load(Ordering::Relaxed),
            open_windows: self.open_windows.load(Ordering::Relaxed),
            active_git_ops: self.active_git_ops.load(Ordering::Relaxed),
            active_ptys: self.active_ptys.load(Ordering::Relaxed),
            attribution: self.load_attribution(),
        }
    }
}

/// Read the current process's resident memory / working set in MiB.
pub fn sample_process_rss_mb() -> u32 {
    #[cfg(target_os = "windows")]
    {
        use std::mem::size_of;
        use windows::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows::Win32::System::Threading::GetCurrentProcess;
        unsafe {
            let mut counters = PROCESS_MEMORY_COUNTERS::default();
            let ok = K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            );
            if ok.as_bool() {
                (counters.WorkingSetSize / (1024 * 1024)) as u32
            } else {
                0
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        #[repr(C)]
        struct MachTaskBasicInfo {
            virtual_size: u64,
            resident_size: u64,
            resident_size_max: u64,
            user_time: [u32; 2],
            system_time: [u32; 2],
            policy: i32,
            suspend_count: i32,
        }
        const MACH_TASK_BASIC_INFO: u32 = 20;
        const KERN_SUCCESS: i32 = 0;

        unsafe extern "C" {
            fn mach_task_self() -> u32;
            fn task_info(
                target_task: u32,
                flavor: u32,
                task_info_out: *mut MachTaskBasicInfo,
                task_info_out_cnt: *mut u32,
            ) -> i32;
        }
        unsafe {
            let mut info = std::mem::zeroed::<MachTaskBasicInfo>();
            let mut count =
                (std::mem::size_of::<MachTaskBasicInfo>() / std::mem::size_of::<u32>()) as u32;
            let kr = task_info(
                mach_task_self(),
                MACH_TASK_BASIC_INFO,
                &mut info,
                &mut count,
            );
            if kr == KERN_SUCCESS {
                (info.resident_size / (1024 * 1024)) as u32
            } else {
                0
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_process_rss_is_non_zero_on_supported_os() {
        let tracker = MemoryTracker::new();
        let attr = MemoryAttribution {
            commits: 1200,
            status_entries: 45,
            changes_cache_kb: 18,
            diff_tabs: 2,
            file_tabs: 3,
            project_dir_entries: 320,
        };
        tracker.set_attribution(attr);
        let (snap, evt) = tracker.record_sample();
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        assert!(
            snap.current_rss_mb > 0,
            "expected RSS > 0 MiB on Windows/macOS"
        );
        assert!(snap.peak_rss_mb >= snap.current_rss_mb);
        assert_eq!(snap.attribution, attr);
        assert!(matches!(
            evt,
            TelemetryEvent::MemorySample {
                attribution: Some(a),
                ..
            } if a == attr
        ));
    }
}
