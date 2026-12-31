// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use graft_large_text::{
    LargeOpenOutcome, LargeSearchHandle, LargeText, SearchOptions, probe_and_index,
};
use std::io::Write;
use tempfile::TempDir;

#[test]
fn large_64mb_log_open_scroll_search_edit_save_within_rss_ceiling() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("big_64mb.log");

    // Generate a 64 MiB (~1,000,000 line) log file via streaming buffered writes.
    {
        let file = std::fs::File::create(&path).expect("create");
        let mut writer = std::io::BufWriter::with_capacity(256 * 1024, file);
        let target_bytes = 64 * 1024 * 1024usize;
        let mut written = 0usize;
        let mut line_no = 0usize;
        while written < target_bytes {
            let line = if line_no == 500_000 {
                format!("2026-12-31T12:00:00Z ERROR needle-target-500k line={line_no:07}\n")
            } else {
                format!("2026-12-31T12:00:00Z INFO  worker-pool-ok-msg line={line_no:07}\n")
            };
            writer.write_all(line.as_bytes()).expect("write");
            written += line.len();
            line_no += 1;
        }
        writer.flush().expect("flush");
    }

    let baseline_rss = graft_observability::memory::sample_process_rss_mb();
    let mut peak_rss = baseline_rss;
    let mut record_rss = || {
        let cur = graft_observability::memory::sample_process_rss_mb();
        if cur > peak_rss {
            peak_rss = cur;
        }
    };

    let LargeOpenOutcome::Indexed(indexed) = probe_and_index(&path, None).expect("index") else {
        panic!("expected indexed");
    };
    let mut lt = LargeText::from_indexed(indexed);
    record_rss();

    assert!(
        lt.checkpoint_heap_bytes() <= 2 * 1024 * 1024,
        "checkpoint heap {} exceeded 2 MiB",
        lt.checkpoint_heap_bytes()
    );
    let total_lines = lt.line_count();
    assert!(
        total_lines > 800_000,
        "expected ~1M lines, got {total_lines}"
    );

    // Read 20 viewports (50 lines each) across the 64 MiB file.
    for step in 0..20 {
        let start_line = (step * (total_lines / 20)).min(total_lines.saturating_sub(51));
        for l in start_line..start_line + 50 {
            let win = lt.read_line_window(l, 0, 256).expect("read viewport");
            assert!(!win.text.is_empty() || l + 1 == total_lines);
        }
    }
    record_rss();

    // Streaming background search across the entire 64 MiB file.
    let search = LargeSearchHandle::start(
        lt.search_snapshot(),
        "needle-target-500k".to_string(),
        SearchOptions {
            case_sensitive: true,
            regex: false,
        },
        || {},
    );
    search.wait();
    let sp = search.snapshot();
    assert!(sp.done);
    assert_eq!(sp.matches.len(), 1);
    assert_eq!(sp.matches[0].line_idx, 500_000);
    record_rss();

    // Perform 50 edits across start, middle, and end.
    for i in 0..50usize {
        let target_line = match i % 3 {
            0 => i,
            1 => 500_000 + i,
            _ => total_lines.saturating_sub(100 + i),
        };
        let char_pos = lt.line_to_char(target_line);
        lt.replace_range(char_pos..char_pos, &format!("[EDIT-{i:02}] "))
            .expect("edit");
    }
    record_rss();

    // Atomic save and verify first edited line on disk.
    lt.save_atomic(false).expect("save_atomic");
    record_rss();

    let first_line = lt.read_line_window(0, 0, 128).expect("read line 0");
    assert!(
        first_line.text.starts_with("[EDIT-00] "),
        "unexpected line 0: {}",
        first_line.text
    );

    let rss_delta = peak_rss.saturating_sub(baseline_rss);
    eprintln!(
        "64 MiB log test: lines={total_lines}, checkpoints={} B, baseline_rss={baseline_rss} MiB, peak_rss={peak_rss} MiB, delta={rss_delta} MiB",
        lt.checkpoint_heap_bytes()
    );
    assert!(
        rss_delta <= 24,
        "64 MiB large-file RSS delta {rss_delta} MiB exceeded 24 MiB ceiling (baseline={baseline_rss}, peak={peak_rss})"
    );
}
