// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod merge;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
    Padding,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<(DiffLineKind, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffOptions {
    pub ignore_whitespace: bool,
    pub ignore_crlf: bool,
    pub context_lines: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            ignore_whitespace: false,
            ignore_crlf: true,
            context_lines: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideBySideRow {
    pub left_line_no: Option<usize>,
    pub left_kind: DiffLineKind,
    pub left_text: String,
    pub right_line_no: Option<usize>,
    pub right_kind: DiffLineKind,
    pub right_text: String,
}

/// Detect Git LFS pointer files so Diff renders metadata instead of raw pointer text.
pub fn is_git_lfs_pointer(content: &str) -> bool {
    content.starts_with("version https://git-lfs.github.com/spec/v1")
}

/// Safely detect binary or non-UTF-8 payloads so Diff avoids garbled rendering.
pub fn is_binary_or_non_utf8(bytes: &[u8]) -> bool {
    let sample_len = bytes.len().min(8192);
    if bytes[..sample_len].contains(&0) {
        return true;
    }
    std::str::from_utf8(bytes).is_err()
}

fn normalize_line(line: &str, opts: DiffOptions) -> String {
    let mut s = if opts.ignore_crlf {
        line.strip_suffix('\r').unwrap_or(line).to_string()
    } else {
        line.to_string()
    };
    if opts.ignore_whitespace {
        s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    s
}

/// Maximum `mid_n * mid_m` DP cell count allocated by `build_unified_hunks` (~4 MB transient cap).
const MAX_LCS_CELLS: usize = 500_000;

/// Compute unified diff hunks between `old_text` and `new_text` using prefix/suffix-trimmed LCS
/// alignment with an O(N + M) fallback when the differing band exceeds `MAX_LCS_CELLS`.
/// Pure Rust, Apache-2.0, zero external allocations beyond bounded working buffers.
pub fn build_unified_hunks(old_text: &str, new_text: &str, opts: DiffOptions) -> Vec<DiffHunk> {
    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();
    let old_norm: Vec<String> = old_lines.iter().map(|l| normalize_line(l, opts)).collect();
    let new_norm: Vec<String> = new_lines.iter().map(|l| normalize_line(l, opts)).collect();

    let n = old_norm.len();
    let m = new_norm.len();

    // Trim identical leading and trailing lines in O(N + M) before running LCS DP.
    let mut prefix = 0usize;
    while prefix < n && prefix < m && old_norm[prefix] == new_norm[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix + prefix < n
        && suffix + prefix < m
        && old_norm[n - 1 - suffix] == new_norm[m - 1 - suffix]
    {
        suffix += 1;
    }

    let old_mid_end = n - suffix;
    let new_mid_end = m - suffix;
    let mid_n = old_mid_end - prefix;
    let mid_m = new_mid_end - prefix;

    if mid_n == 0 && mid_m == 0 {
        return Vec::new();
    }

    let clean_line = |raw: &str| -> String {
        if opts.ignore_crlf {
            raw.strip_suffix('\r').unwrap_or(raw).to_string()
        } else {
            raw.to_string()
        }
    };

    let mut ops: Vec<(DiffLineKind, String, Option<usize>, Option<usize>)> =
        Vec::with_capacity(n.max(m) + 16);

    for (idx, raw) in old_lines.iter().enumerate().take(prefix) {
        ops.push((
            DiffLineKind::Context,
            clean_line(raw),
            Some(idx + 1),
            Some(idx + 1),
        ));
    }

    if mid_n.saturating_mul(mid_m) <= MAX_LCS_CELLS {
        let mut dp = vec![vec![0usize; mid_m + 1]; mid_n + 1];
        for i in (0..mid_n).rev() {
            for j in (0..mid_m).rev() {
                dp[i][j] = if old_norm[prefix + i] == new_norm[prefix + j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }

        let (mut i, mut j) = (0usize, 0usize);
        while i < mid_n || j < mid_m {
            if i < mid_n && j < mid_m && old_norm[prefix + i] == new_norm[prefix + j] {
                ops.push((
                    DiffLineKind::Context,
                    clean_line(old_lines[prefix + i]),
                    Some(prefix + i + 1),
                    Some(prefix + j + 1),
                ));
                i += 1;
                j += 1;
            } else if i < mid_n && (j == mid_m || dp[i + 1][j] >= dp[i][j + 1]) {
                ops.push((
                    DiffLineKind::Removed,
                    clean_line(old_lines[prefix + i]),
                    Some(prefix + i + 1),
                    None,
                ));
                i += 1;
            } else {
                ops.push((
                    DiffLineKind::Added,
                    clean_line(new_lines[prefix + j]),
                    None,
                    Some(prefix + j + 1),
                ));
                j += 1;
            }
        }
    } else {
        // Bounded O(N + M) fallback for huge heavily-modified files: never allocate quadratic DP.
        for (offset, raw) in old_lines[prefix..old_mid_end].iter().enumerate() {
            ops.push((
                DiffLineKind::Removed,
                clean_line(raw),
                Some(prefix + offset + 1),
                None,
            ));
        }
        for (offset, raw) in new_lines[prefix..new_mid_end].iter().enumerate() {
            ops.push((
                DiffLineKind::Added,
                clean_line(raw),
                None,
                Some(prefix + offset + 1),
            ));
        }
    }

    for k in 0..suffix {
        let old_idx = old_mid_end + k;
        let new_idx = new_mid_end + k;
        ops.push((
            DiffLineKind::Context,
            clean_line(old_lines[old_idx]),
            Some(old_idx + 1),
            Some(new_idx + 1),
        ));
    }

    // Collect changed indices and group into hunks with context padding.
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(idx, (k, _, _, _))| (*k != DiffLineKind::Context).then_some(idx))
        .collect();
    if changed.is_empty() {
        return Vec::new();
    }

    let mut hunks = Vec::new();
    let mut start = changed[0].saturating_sub(opts.context_lines);
    let mut end = (changed[0] + opts.context_lines + 1).min(ops.len());

    for &idx in changed.iter().skip(1) {
        let next_start = idx.saturating_sub(opts.context_lines);
        if next_start <= end {
            end = (idx + opts.context_lines + 1).min(ops.len());
        } else {
            hunks.push(slice_to_hunk(&ops[start..end]));
            start = next_start;
            end = (idx + opts.context_lines + 1).min(ops.len());
        }
    }
    hunks.push(slice_to_hunk(&ops[start..end]));
    hunks
}

fn slice_to_hunk(slice: &[(DiffLineKind, String, Option<usize>, Option<usize>)]) -> DiffHunk {
    let old_start = slice.iter().find_map(|(_, _, o, _)| *o).unwrap_or(1);
    let new_start = slice.iter().find_map(|(_, _, _, n)| *n).unwrap_or(1);
    let old_count = slice
        .iter()
        .filter(|(k, _, _, _)| matches!(k, DiffLineKind::Context | DiffLineKind::Removed))
        .count();
    let new_count = slice
        .iter()
        .filter(|(k, _, _, _)| matches!(k, DiffLineKind::Context | DiffLineKind::Added))
        .count();
    let lines = slice.iter().map(|(k, t, _, _)| (*k, t.clone())).collect();
    DiffHunk {
        old_start,
        old_count,
        new_start,
        new_count,
        lines,
    }
}

/// Align a hunk into symmetric left/right rows with `Padding` slots for dual-pane Diff.
pub fn build_side_by_side_rows(hunk: &DiffHunk) -> Vec<SideBySideRow> {
    let mut rows = Vec::new();
    let mut old_no = hunk.old_start;
    let mut new_no = hunk.new_start;
    let mut idx = 0;

    while idx < hunk.lines.len() {
        match hunk.lines[idx].0 {
            DiffLineKind::Context => {
                let text = &hunk.lines[idx].1;
                rows.push(SideBySideRow {
                    left_line_no: Some(old_no),
                    left_kind: DiffLineKind::Context,
                    left_text: text.clone(),
                    right_line_no: Some(new_no),
                    right_kind: DiffLineKind::Context,
                    right_text: text.clone(),
                });
                old_no += 1;
                new_no += 1;
                idx += 1;
            }
            DiffLineKind::Removed | DiffLineKind::Added => {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                while idx < hunk.lines.len() {
                    match hunk.lines[idx].0 {
                        DiffLineKind::Removed => {
                            removed.push(hunk.lines[idx].1.clone());
                            idx += 1;
                        }
                        DiffLineKind::Added => {
                            added.push(hunk.lines[idx].1.clone());
                            idx += 1;
                        }
                        _ => break,
                    }
                }
                let span = removed.len().max(added.len());
                for s in 0..span {
                    let (l_no, l_kind, l_text) = if let Some(t) = removed.get(s) {
                        let no = old_no;
                        old_no += 1;
                        (Some(no), DiffLineKind::Removed, t.clone())
                    } else {
                        (None, DiffLineKind::Padding, String::new())
                    };
                    let (r_no, r_kind, r_text) = if let Some(t) = added.get(s) {
                        let no = new_no;
                        new_no += 1;
                        (Some(no), DiffLineKind::Added, t.clone())
                    } else {
                        (None, DiffLineKind::Padding, String::new())
                    };
                    rows.push(SideBySideRow {
                        left_line_no: l_no,
                        left_kind: l_kind,
                        left_text: l_text,
                        right_line_no: r_no,
                        right_kind: r_kind,
                        right_text: r_text,
                    });
                }
            }
            DiffLineKind::Padding => {
                idx += 1;
            }
        }
    }
    rows
}

/// Format a single hunk as a unified patch suitable for `git apply --cached` (hunk staging).
pub fn format_hunk_patch(file_path: &str, hunk: &DiffHunk) -> String {
    let mut out = format!(
        "--- a/{file_path}\n+++ b/{file_path}\n@@ -{},{} +{},{} @@\n",
        hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
    );
    for (kind, text) in &hunk.lines {
        let prefix = match kind {
            DiffLineKind::Context => ' ',
            DiffLineKind::Added => '+',
            DiffLineKind::Removed => '-',
            DiffLineKind::Padding => continue,
        };
        out.push(prefix);
        out.push_str(text);
        out.push('\n');
    }
    out
}

/// Format a line-filtered unified patch for a subset of changed lines inside `hunk`.
///
/// - When `reverse == false` (forward staging via `git apply --cached`):
///   - Selected `Added` lines stay `+`; unselected `Added` lines are omitted.
///   - Selected `Removed` lines stay `-`; unselected `Removed` lines become `' '` context.
/// - When `reverse == true` (unstaging/reverting via `git apply [--cached] --reverse`):
///   - Selected `Added` lines stay `+` (so `--reverse` removes them); unselected `Added` lines
///     become `' '` context (preserved in the target).
///   - Selected `Removed` lines stay `-` (so `--reverse` restores them); unselected `Removed` lines
///     are omitted.
///
/// Returns `None` if `selected_line_indices` contains no `Added` or `Removed` line in `hunk`.
pub fn format_line_patch(
    file_path: &str,
    hunk: &DiffHunk,
    selected_line_indices: &[usize],
    reverse: bool,
) -> Option<String> {
    let selected: std::collections::HashSet<usize> = selected_line_indices
        .iter()
        .copied()
        .filter(|&idx| idx < hunk.lines.len())
        .collect();

    let has_selected_change = selected.iter().any(|&idx| {
        matches!(
            hunk.lines[idx].0,
            DiffLineKind::Added | DiffLineKind::Removed
        )
    });
    if !has_selected_change {
        return None;
    }

    let mut old_count = 0usize;
    let mut new_count = 0usize;
    let mut body = String::new();

    for (idx, (kind, text)) in hunk.lines.iter().enumerate() {
        let is_sel = selected.contains(&idx);
        match kind {
            DiffLineKind::Context => {
                body.push(' ');
                body.push_str(text);
                body.push('\n');
                old_count += 1;
                new_count += 1;
            }
            DiffLineKind::Added => {
                if is_sel {
                    body.push('+');
                    body.push_str(text);
                    body.push('\n');
                    new_count += 1;
                } else if reverse {
                    body.push(' ');
                    body.push_str(text);
                    body.push('\n');
                    old_count += 1;
                    new_count += 1;
                }
            }
            DiffLineKind::Removed => {
                if is_sel {
                    body.push('-');
                    body.push_str(text);
                    body.push('\n');
                    old_count += 1;
                } else if !reverse {
                    body.push(' ');
                    body.push_str(text);
                    body.push('\n');
                    old_count += 1;
                    new_count += 1;
                }
            }
            DiffLineKind::Padding => {}
        }
    }

    Some(format!(
        "--- a/{file_path}\n+++ b/{file_path}\n@@ -{},{} +{},{} @@\n{body}",
        hunk.old_start, old_count, hunk.new_start, new_count
    ))
}

/// Format a reversed hunk patch suitable for reverting a hunk in the working tree.
pub fn format_reverse_hunk_patch(file_path: &str, hunk: &DiffHunk) -> String {
    let mut out = format!(
        "--- a/{file_path}\n+++ b/{file_path}\n@@ -{},{} +{},{} @@\n",
        hunk.new_start, hunk.new_count, hunk.old_start, hunk.old_count
    );
    let mut idx = 0;
    while idx < hunk.lines.len() {
        match hunk.lines[idx].0 {
            DiffLineKind::Context => {
                out.push(' ');
                out.push_str(&hunk.lines[idx].1);
                out.push('\n');
                idx += 1;
            }
            DiffLineKind::Removed | DiffLineKind::Added => {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                while idx < hunk.lines.len() {
                    match hunk.lines[idx].0 {
                        DiffLineKind::Removed => {
                            removed.push(&hunk.lines[idx].1);
                            idx += 1;
                        }
                        DiffLineKind::Added => {
                            added.push(&hunk.lines[idx].1);
                            idx += 1;
                        }
                        _ => break,
                    }
                }
                for line in added {
                    out.push('-');
                    out.push_str(line);
                    out.push('\n');
                }
                for line in removed {
                    out.push('+');
                    out.push_str(line);
                    out.push('\n');
                }
            }
            DiffLineKind::Padding => {
                idx += 1;
            }
        }
    }
    out
}

/// Byte span within a diff line indicating whether that token changed inline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub range: std::ops::Range<usize>,
    pub changed: bool,
}

fn tokenize_words(line: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut tokens = Vec::new();
    let mut iter = line.char_indices().peekable();
    while let Some((start, ch)) = iter.next() {
        let is_word = ch.is_alphanumeric() || ch == '_';
        let is_ws = ch.is_whitespace();
        let mut end = start + ch.len_utf8();
        if is_word {
            while let Some(&(idx, next_ch)) = iter.peek() {
                if next_ch.is_alphanumeric() || next_ch == '_' {
                    end = idx + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
        } else if is_ws {
            while let Some(&(idx, next_ch)) = iter.peek() {
                if next_ch.is_whitespace() {
                    end = idx + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
        }
        tokens.push((start..end, &line[start..end]));
    }
    tokens
}

fn coalesce_spans(raw: Vec<InlineSpan>) -> Vec<InlineSpan> {
    let mut out: Vec<InlineSpan> = Vec::with_capacity(raw.len());
    for span in raw {
        if span.range.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.changed == span.changed
            && last.range.end == span.range.start
        {
            last.range.end = span.range.end;
            continue;
        }
        out.push(span);
    }
    out
}

/// Compute word-level inline diff spans for a removed/added pair of lines.
pub fn compute_inline_diff_spans(
    old_line: &str,
    new_line: &str,
) -> (Vec<InlineSpan>, Vec<InlineSpan>) {
    if old_line.len() > 2048 || new_line.len() > 2048 {
        return (
            vec![InlineSpan {
                range: 0..old_line.len(),
                changed: false,
            }],
            vec![InlineSpan {
                range: 0..new_line.len(),
                changed: false,
            }],
        );
    }
    let old_toks = tokenize_words(old_line);
    let new_toks = tokenize_words(new_line);
    let n = old_toks.len();
    let m = new_toks.len();
    if n == 0 || m == 0 || n * m > 65_536 {
        return (
            vec![InlineSpan {
                range: 0..old_line.len(),
                changed: !old_line.is_empty(),
            }],
            vec![InlineSpan {
                range: 0..new_line.len(),
                changed: !new_line.is_empty(),
            }],
        );
    }

    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if old_toks[i].1 == new_toks[j].1 {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut old_spans = Vec::with_capacity(n);
    let mut new_spans = Vec::with_capacity(m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n || j < m {
        if i < n && j < m && old_toks[i].1 == new_toks[j].1 {
            old_spans.push(InlineSpan {
                range: old_toks[i].0.clone(),
                changed: false,
            });
            new_spans.push(InlineSpan {
                range: new_toks[j].0.clone(),
                changed: false,
            });
            i += 1;
            j += 1;
        } else if i < n && (j == m || dp[i + 1][j] >= dp[i][j + 1]) {
            old_spans.push(InlineSpan {
                range: old_toks[i].0.clone(),
                changed: true,
            });
            i += 1;
        } else {
            new_spans.push(InlineSpan {
                range: new_toks[j].0.clone(),
                changed: true,
            });
            j += 1;
        }
    }
    (coalesce_spans(old_spans), coalesce_spans(new_spans))
}

/// Default horizontal display character limit for long lines in Diff/Viewer before clipping.
pub const DEFAULT_LINE_DISPLAY_CHARS: usize = 4_096;

/// Lines strictly longer than this byte length skip O(N*M) word-level inline diff spans.
pub const DIFF_WORD_SPAN_MAX_LINE_BYTES: usize = 1_024;

/// Clip a display line to `max_chars` Unicode scalar values without mutating the underlying raw hunk.
/// Returns `Some((prefix, omitted_chars))` only when `line` strictly exceeds `max_chars`.
pub fn truncate_display_line(line: &str, max_chars: usize) -> Option<(String, usize)> {
    let mut chars = line.char_indices();
    if let Some((byte_idx, _)) = chars.nth(max_chars) {
        let omitted = 1 + chars.count();
        Some((line[..byte_idx].to_string(), omitted))
    } else {
        None
    }
}

/// Parse a unified diff stream (`git diff -U3` / `git diff-tree -p --root -U3`) into hunks,
/// capping total parsed diff lines at `max_lines` and returning `(hunks, truncated)`.
pub fn parse_unified_diff(input: &str, max_lines: usize) -> (Vec<DiffHunk>, bool) {
    let mut hunks = Vec::new();
    let mut current: Option<DiffHunk> = None;
    let mut old_rem: usize = 0;
    let mut new_rem: usize = 0;
    let mut parsed_lines = 0usize;
    let mut truncated = false;

    for raw_line in input.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let in_active_hunk = current.is_some() && (old_rem > 0 || new_rem > 0);
        if !in_active_hunk && line.starts_with("@@ ") {
            if let Some(hunk) = current.take()
                && !hunk.lines.is_empty()
            {
                hunks.push(hunk);
            }
            if parsed_lines >= max_lines {
                truncated = true;
                break;
            }
            if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
                old_rem = old_count;
                new_rem = new_count;
                current = Some(DiffHunk {
                    old_start,
                    old_count,
                    new_start,
                    new_count,
                    lines: Vec::new(),
                });
            }
            continue;
        }
        if !in_active_hunk
            && (line.starts_with("diff --git ")
                || line.starts_with("index ")
                || line.starts_with("--- ")
                || line.starts_with("+++ ")
                || line.starts_with("new file mode ")
                || line.starts_with("deleted file mode ")
                || line.starts_with("old mode ")
                || line.starts_with("new mode ")
                || line.starts_with("similarity index ")
                || line.starts_with("rename from ")
                || line.starts_with("rename to "))
        {
            if let Some(hunk) = current.take()
                && !hunk.lines.is_empty()
            {
                hunks.push(hunk);
            }
            old_rem = 0;
            new_rem = 0;
            continue;
        }
        if line.starts_with("\\ No newline at end of file") {
            continue;
        }
        if let Some(hunk) = current.as_mut() {
            let entry = if let Some(rest) = line.strip_prefix('+') {
                new_rem = new_rem.saturating_sub(1);
                Some((DiffLineKind::Added, rest.to_string()))
            } else if let Some(rest) = line.strip_prefix('-') {
                old_rem = old_rem.saturating_sub(1);
                Some((DiffLineKind::Removed, rest.to_string()))
            } else {
                line.strip_prefix(' ').map(|rest| {
                    old_rem = old_rem.saturating_sub(1);
                    new_rem = new_rem.saturating_sub(1);
                    (DiffLineKind::Context, rest.to_string())
                })
            };
            if let Some(item) = entry {
                if parsed_lines >= max_lines {
                    truncated = true;
                    break;
                }
                hunk.lines.push(item);
                parsed_lines += 1;
            }
        }
    }
    if let Some(hunk) = current
        && !hunk.lines.is_empty()
    {
        hunks.push(hunk);
    }
    (hunks, truncated)
}

/// Parse a standard unified diff patch (`git show --patch` / `git diff`) into structured hunks.
pub fn parse_unified_patch_hunks(patch: &str) -> Vec<DiffHunk> {
    let mut hunks = Vec::new();
    let mut current: Option<DiffHunk> = None;

    for raw_line in patch.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with("@@ ") {
            if let Some(hunk) = current.take() {
                hunks.push(hunk);
            }
            if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
                current = Some(DiffHunk {
                    old_start,
                    old_count,
                    new_start,
                    new_count,
                    lines: Vec::new(),
                });
            }
            continue;
        }
        if line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
        {
            if let Some(hunk) = current.take() {
                hunks.push(hunk);
            }
            continue;
        }
        if let Some(hunk) = current.as_mut() {
            if let Some(rest) = line.strip_prefix('+') {
                hunk.lines.push((DiffLineKind::Added, rest.to_string()));
            } else if let Some(rest) = line.strip_prefix('-') {
                hunk.lines.push((DiffLineKind::Removed, rest.to_string()));
            } else if let Some(rest) = line.strip_prefix(' ') {
                hunk.lines.push((DiffLineKind::Context, rest.to_string()));
            }
        }
    }
    if let Some(hunk) = current {
        hunks.push(hunk);
    }
    hunks
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize, usize, usize)> {
    let inner = line.strip_prefix("@@ ")?.split(" @@").next()?;
    let mut parts = inner.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let (old_start, old_count) = parse_range_pair(old_part)?;
    let (new_start, new_count) = parse_range_pair(new_part)?;
    Some((old_start, old_count, new_start, new_count))
}

fn parse_range_pair(spec: &str) -> Option<(usize, usize)> {
    if let Some((start, count)) = spec.split_once(',') {
        Some((start.parse().ok()?, count.parse().ok()?))
    } else {
        Some((spec.parse().ok()?, 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_lfs_pointer() {
        let ptr = "version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 123\n";
        assert!(is_git_lfs_pointer(ptr));
        assert!(!is_git_lfs_pointer("fn main() {}"));
    }

    #[test]
    fn detects_binary_and_invalid_utf8() {
        assert!(is_binary_or_non_utf8(&[0, 1, 2]));
        assert!(is_binary_or_non_utf8(&[0xff, 0xfe]));
        assert!(!is_binary_or_non_utf8(b"hello world\n"));
    }

    #[test]
    fn ignores_crlf_and_whitespace_when_configured() {
        let old = "a   b\r\nc\r\n";
        let new = "a b\nc\n";
        let strict = build_unified_hunks(
            old,
            new,
            DiffOptions {
                ignore_whitespace: false,
                ignore_crlf: true,
                context_lines: 1,
            },
        );
        assert_eq!(strict.len(), 1);

        let relaxed = build_unified_hunks(
            old,
            new,
            DiffOptions {
                ignore_whitespace: true,
                ignore_crlf: true,
                context_lines: 1,
            },
        );
        assert!(relaxed.is_empty());
    }

    #[test]
    fn aligns_side_by_side_and_formats_hunk_patch() {
        let old = "line1\nold2\nline3\n";
        let new = "line1\nnew2a\nnew2b\nline3\n";
        let hunks = build_unified_hunks(old, new, DiffOptions::default());
        assert_eq!(hunks.len(), 1);

        let rows = build_side_by_side_rows(&hunks[0]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[2].left_kind, DiffLineKind::Padding);
        assert_eq!(rows[2].right_kind, DiffLineKind::Added);

        let patch = format_hunk_patch("src/lib.rs", &hunks[0]);
        assert!(patch.starts_with("--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,4 @@\n"));
        assert!(patch.contains("-old2\n+new2a\n+new2b\n"));
    }

    #[test]
    fn parses_multi_hunk_unified_diff_single_line_hunks_and_no_newline_marker() {
        let patch = "\
diff --git a/big.log b/big.log
index 1111111..2222222 100644
--- a/big.log
+++ b/big.log
@@ -1 +1 @@
-old-one
+new-one
@@ -100,2 +100,3 @@ fn main()
 ctx
-rm
+add1
+add2
\\ No newline at end of file
";
        let (hunks, truncated) = parse_unified_diff(patch, 2_000);
        assert!(!truncated);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].old_start, 1);
        assert_eq!(hunks[0].old_count, 1);
        assert_eq!(hunks[0].new_start, 1);
        assert_eq!(hunks[0].new_count, 1);
        assert_eq!(hunks[0].lines.len(), 2);
        assert_eq!(hunks[1].old_start, 100);
        assert_eq!(hunks[1].new_count, 3);
        assert_eq!(hunks[1].lines.len(), 4);
    }

    #[test]
    fn caps_unified_diff_parsing_at_max_lines_and_sets_truncated() {
        let mut patch = String::from("--- a/x\n+++ b/x\n@@ -1,500 +1,500 @@\n");
        for i in 0..500 {
            patch.push_str(&format!("+line-{i}\n"));
        }
        let (hunks, truncated) = parse_unified_diff(&patch, 100);
        assert!(truncated);
        let total: usize = hunks.iter().map(|h| h.lines.len()).sum();
        assert_eq!(total, 100);
    }

    #[test]
    fn truncate_display_line_handles_multibyte_utf8_cleanly() {
        assert_eq!(truncate_display_line("short", 10), None);
        assert_eq!(truncate_display_line("你好世界", 4), None);
        let (prefix, omitted) = truncate_display_line("你好世界额外内容", 4).expect("truncated");
        assert_eq!(prefix, "你好世界");
        assert_eq!(omitted, 4);
    }

    #[test]
    fn parses_unified_patch_into_hunks() {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -10,3 +10,4 @@\n ctx\n-old\n+new1\n+new2\n end\n";
        let hunks = parse_unified_patch_hunks(patch);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].old_start, 10);
        assert_eq!(hunks[0].new_count, 4);
        assert_eq!(hunks[0].lines.len(), 5);
        assert_eq!(hunks[0].lines[1], (DiffLineKind::Removed, "old".into()));
        assert_eq!(hunks[0].lines[2], (DiffLineKind::Added, "new1".into()));
    }

    #[test]
    fn computes_word_level_inline_diff_spans() {
        let (old_spans, new_spans) = compute_inline_diff_spans("let foo = 1;", "let bar = 1;");
        let old_changed: Vec<&str> = old_spans
            .iter()
            .filter(|s| s.changed)
            .map(|s| &"let foo = 1;"[s.range.clone()])
            .collect();
        let new_changed: Vec<&str> = new_spans
            .iter()
            .filter(|s| s.changed)
            .map(|s| &"let bar = 1;"[s.range.clone()])
            .collect();
        assert_eq!(old_changed, vec!["foo"]);
        assert_eq!(new_changed, vec!["bar"]);
    }

    #[test]
    fn formats_reverse_hunk_patch() {
        let hunk = DiffHunk {
            old_start: 2,
            old_count: 1,
            new_start: 2,
            new_count: 2,
            lines: vec![
                (DiffLineKind::Removed, "old".into()),
                (DiffLineKind::Added, "new_a".into()),
                (DiffLineKind::Added, "new_b".into()),
            ],
        };
        let rev = format_reverse_hunk_patch("src/lib.rs", &hunk);
        assert!(rev.contains("@@ -2,2 +2,1 @@\n"));
        assert!(rev.contains("-new_a\n-new_b\n+old\n"));
    }

    #[test]
    fn build_unified_hunks_handles_large_files_without_quadratic_oom() {
        let mut old_s = String::new();
        let mut new_s = String::new();
        for i in 0..4500usize {
            old_s.push_str(&format!("line_{i}\n"));
            if i == 2200 {
                new_s.push_str("line_2200_changed\n");
            } else {
                new_s.push_str(&format!("line_{i}\n"));
            }
        }
        let started = std::time::Instant::now();
        let hunks = build_unified_hunks(&old_s, &new_s, DiffOptions::default());
        assert!(
            started.elapsed().as_millis() < 250,
            "large-file diff exceeded O(N+M) fallback budget: {:?}",
            started.elapsed()
        );
        assert!(!hunks.is_empty());
        assert!(
            hunks
                .iter()
                .flat_map(|h| h.lines.iter())
                .any(|(k, l)| *k == DiffLineKind::Added && l == "line_2200_changed")
        );
    }

    #[test]
    fn format_line_patch_forward_stages_single_added_and_removed_line() {
        let hunk = DiffHunk {
            old_start: 10,
            old_count: 3,
            new_start: 10,
            new_count: 4,
            lines: vec![
                (DiffLineKind::Context, "ctx_top".into()),
                (DiffLineKind::Removed, "old_1".into()),
                (DiffLineKind::Removed, "old_2".into()),
                (DiffLineKind::Added, "new_1".into()),
                (DiffLineKind::Added, "new_2".into()),
                (DiffLineKind::Added, "new_3".into()),
            ],
        };

        // Stage only `new_2` (index 4): unselected Removed lines become context, unselected Added omitted.
        let p_add = format_line_patch("src/lib.rs", &hunk, &[4], false).expect("patch");
        assert!(p_add.contains("@@ -10,3 +10,4 @@\n"));
        assert!(p_add.ends_with(" ctx_top\n old_1\n old_2\n+new_2\n"));

        // Stage only `old_1` (index 1): old_2 stays as context, Added lines omitted.
        let p_del = format_line_patch("src/lib.rs", &hunk, &[1], false).expect("patch");
        assert!(p_del.contains("@@ -10,3 +10,2 @@\n"));
        assert!(p_del.ends_with(" ctx_top\n-old_1\n old_2\n"));

        // Selecting only context returns None.
        assert!(format_line_patch("src/lib.rs", &hunk, &[0], false).is_none());
    }

    #[test]
    fn format_line_patch_reverse_unstages_or_reverts_single_lines() {
        let hunk = DiffHunk {
            old_start: 5,
            old_count: 2,
            new_start: 5,
            new_count: 3,
            lines: vec![
                (DiffLineKind::Context, "ctx".into()),
                (DiffLineKind::Removed, "old_a".into()),
                (DiffLineKind::Added, "new_a".into()),
                (DiffLineKind::Added, "new_b".into()),
            ],
        };

        // Reverse-revert only `new_b` (index 3): unselected Added becomes context, unselected Removed omitted.
        let p_rev_add = format_line_patch("src/lib.rs", &hunk, &[3], true).expect("patch");
        assert!(p_rev_add.contains("@@ -5,2 +5,3 @@\n"));
        assert!(p_rev_add.ends_with(" ctx\n new_a\n+new_b\n"));

        // Reverse-revert only `old_a` (index 1): unselected Added lines stay context, `old_a` is `-`.
        let p_rev_del = format_line_patch("src/lib.rs", &hunk, &[1], true).expect("patch");
        assert!(p_rev_del.contains("@@ -5,4 +5,3 @@\n"));
        assert!(p_rev_del.ends_with(" ctx\n-old_a\n new_a\n new_b\n"));
    }

    #[test]
    fn parse_unified_diff_keeps_removed_double_dash_and_added_double_plus_lines() {
        let diff = "\
diff --git a/query.sql b/query.sql
index 1111111..2222222 100644
--- a/query.sql
+++ b/query.sql
@@ -1,3 +1,3 @@
 SELECT 1;
--- old sql comment
+++ added double plus
 SELECT 2;
";
        let (hunks, truncated) = parse_unified_diff(diff, 100);
        assert!(!truncated);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 4);
        assert_eq!(
            hunks[0].lines[1],
            (DiffLineKind::Removed, "-- old sql comment".to_string())
        );
        assert_eq!(
            hunks[0].lines[2],
            (DiffLineKind::Added, "++ added double plus".to_string())
        );
    }
}
