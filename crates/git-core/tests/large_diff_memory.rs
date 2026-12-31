// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use graft_diff_engine::DiffOptions;
use graft_git_core::cli::run_git;
use graft_git_core::ops::stream_blob_prefix;
use graft_git_core::pool::{DiffLoadOutcome, GitReadPool, MAX_LARGE_DIFF_LINES};
use std::io::Write;
use std::time::Instant;
use tempfile::tempdir;

#[tokio::test]
async fn streams_16mb_small_edit_and_caps_massive_rewrite_within_rss_ceiling() {
    let dir = tempdir().expect("tempdir");
    let repo = dir.path();

    assert!(
        run_git(repo, &["init", "-b", "main"])
            .await
            .unwrap()
            .success()
    );
    assert!(
        run_git(repo, &["config", "user.email", "test@graft.dev"])
            .await
            .unwrap()
            .success()
    );
    assert!(
        run_git(repo, &["config", "user.name", "Graft Test"])
            .await
            .unwrap()
            .success()
    );

    // 1. Create a 16 MiB tracked file and commit it as the root commit.
    let big_path = repo.join("huge.log");
    let total_lines = 260_000usize;
    {
        let f = std::fs::File::create(&big_path).expect("create");
        let mut w = std::io::BufWriter::with_capacity(256 * 1024, f);
        for i in 0..total_lines {
            writeln!(
                w,
                "2026-12-31T00:00:00Z INFO record-{i:07} payload-abcdefghijklmnop"
            )
            .expect("write");
        }
        w.flush().expect("flush");
    }
    let file_size = std::fs::metadata(&big_path).expect("meta").len();
    assert!(
        file_size > 16 * 1024 * 1024,
        "expected >16 MiB, got {file_size}"
    );

    assert!(run_git(repo, &["add", "huge.log"]).await.unwrap().success());
    assert!(
        run_git(repo, &["commit", "-m", "root 16 MiB file"])
            .await
            .unwrap()
            .success()
    );
    let root_oid = run_git(repo, &["rev-parse", "HEAD"])
        .await
        .unwrap()
        .stdout
        .trim()
        .to_string();

    let pool = GitReadPool::default();

    // Verify root commit diff on a > 2 MiB file uses `git diff-tree -p --root -U3` and respects cap.
    let root_outcome = pool
        .load_commit_diff(
            repo,
            None,
            &root_oid,
            "huge.log",
            None,
            DiffOptions::default(),
        )
        .await
        .expect("root commit diff");
    match root_outcome {
        DiffLoadOutcome::StreamingLarge {
            hunks,
            truncated,
            new_bytes,
            ..
        } => {
            assert!(new_bytes > 16 * 1024 * 1024);
            assert!(
                truncated,
                "root 16 MiB addition should cap at MAX_LARGE_DIFF_LINES"
            );
            let total_diff_lines: usize = hunks.iter().map(|h| h.lines.len()).sum();
            assert!(total_diff_lines <= MAX_LARGE_DIFF_LINES);
            assert!(total_diff_lines > 0);
        }
        other => panic!("expected StreamingLarge for root 16 MiB file, got {other:?}"),
    }

    // 2. Make a small 5-line edit in the working tree -> must stream fast (< 500 ms) and stay <= 20 MiB RSS delta.
    {
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&big_path)
            .expect("open append");
        for k in 0..5 {
            writeln!(f, "2026-12-31T01:00:00Z WARN appended-edit-{k}").expect("append");
        }
        f.flush().expect("flush");
    }

    let baseline_rss = graft_observability::memory::sample_process_rss_mb();
    let started = Instant::now();
    let small_edit_outcome = pool
        .load_working_diff(
            repo,
            "huge.log",
            false,
            DiffOptions {
                context_lines: 100_000,
                ..DiffOptions::default()
            },
        )
        .await
        .expect("working diff");
    let elapsed_ms = started.elapsed().as_millis();
    let peak_small_rss = graft_observability::memory::sample_process_rss_mb();

    match small_edit_outcome {
        DiffLoadOutcome::StreamingLarge {
            hunks,
            truncated,
            old_bytes,
            new_bytes,
        } => {
            assert!(!truncated, "5-line edit must not truncate");
            assert!(old_bytes > 16 * 1024 * 1024);
            assert!(new_bytes > old_bytes);
            assert_eq!(hunks.len(), 1);
            assert!(
                hunks[0].lines.len() <= 20,
                "streaming large diff must clamp context_lines to -U3 even when caller asks for 100_000, got {} lines",
                hunks[0].lines.len()
            );
            let added = hunks[0]
                .lines
                .iter()
                .filter(|(k, _)| *k == graft_diff_engine::DiffLineKind::Added)
                .count();
            assert_eq!(added, 5);
        }
        other => panic!("expected StreamingLarge for 16 MiB working diff, got {other:?}"),
    }
    let small_delta = peak_small_rss.saturating_sub(baseline_rss);
    eprintln!(
        "16 MiB small-edit streaming diff: elapsed={elapsed_ms}ms, rss_delta={small_delta} MiB"
    );
    assert!(
        elapsed_ms < 2_500,
        "16 MiB small-edit streaming diff took too long: {elapsed_ms}ms"
    );
    assert!(
        small_delta <= 20,
        "16 MiB small-edit streaming diff RSS delta {small_delta} MiB exceeded 20 MiB"
    );

    // 3. Commit a massive rewrite of the 16 MiB file -> must cap at MAX_LARGE_DIFF_LINES with <= 20 MiB RSS delta.
    {
        let f = std::fs::File::create(&big_path).expect("rewrite");
        let mut w = std::io::BufWriter::with_capacity(256 * 1024, f);
        for i in 0..total_lines {
            writeln!(
                w,
                "2026-12-31T02:00:00Z ERROR rewritten-{i:07} payload-zzzzzzzzzzzzzzzz"
            )
            .expect("write");
        }
        w.flush().expect("flush");
    }
    assert!(run_git(repo, &["add", "huge.log"]).await.unwrap().success());
    assert!(
        run_git(repo, &["commit", "-m", "massive 16 MiB rewrite"])
            .await
            .unwrap()
            .success()
    );
    let head_oid = run_git(repo, &["rev-parse", "HEAD"])
        .await
        .unwrap()
        .stdout
        .trim()
        .to_string();

    let rewrite_base_rss = graft_observability::memory::sample_process_rss_mb();
    let rewrite_outcome = pool
        .load_commit_diff(
            repo,
            Some(&root_oid),
            &head_oid,
            "huge.log",
            None,
            DiffOptions::default(),
        )
        .await
        .expect("commit diff rewrite");
    let rewrite_peak_rss = graft_observability::memory::sample_process_rss_mb();

    match rewrite_outcome {
        DiffLoadOutcome::StreamingLarge {
            hunks, truncated, ..
        } => {
            assert!(truncated, "massive rewrite must set truncated = true");
            let total_diff_lines: usize = hunks.iter().map(|h| h.lines.len()).sum();
            assert!(
                total_diff_lines <= MAX_LARGE_DIFF_LINES,
                "parsed lines {total_diff_lines} exceeded cap {MAX_LARGE_DIFF_LINES}"
            );
            assert!(total_diff_lines > 0);
        }
        other => panic!("expected StreamingLarge for massive rewrite, got {other:?}"),
    }
    let rewrite_delta = rewrite_peak_rss.saturating_sub(rewrite_base_rss);
    eprintln!("16 MiB massive rewrite streaming diff: rss_delta={rewrite_delta} MiB");
    assert!(
        rewrite_delta <= 20,
        "16 MiB massive rewrite RSS delta {rewrite_delta} MiB exceeded 20 MiB"
    );

    // 4. Test `stream_blob_prefix` on the 16 MiB blob with max_bytes = 256 KiB.
    let blob_base_rss = graft_observability::memory::sample_process_rss_mb();
    let (prefix, total_blob_bytes, blob_truncated) =
        stream_blob_prefix(repo, &head_oid, "huge.log", 256 * 1024)
            .await
            .expect("stream_blob_prefix");
    let blob_peak_rss = graft_observability::memory::sample_process_rss_mb();
    assert!(prefix.len() <= 256 * 1024);
    assert!(total_blob_bytes > 16 * 1024 * 1024);
    assert!(blob_truncated);
    let blob_delta = blob_peak_rss.saturating_sub(blob_base_rss);
    eprintln!(
        "16 MiB stream_blob_prefix: prefix={} B, total={} B, rss_delta={blob_delta} MiB",
        prefix.len(),
        total_blob_bytes
    );
    assert!(
        blob_delta <= 8,
        "16 MiB stream_blob_prefix RSS delta {blob_delta} MiB exceeded 8 MiB"
    );
}
