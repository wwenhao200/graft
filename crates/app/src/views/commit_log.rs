// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{GraftWindow, LogColumn, commit_log_pane_id_for};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::dag::{DagRowLayout, MAX_RENDER_LANES};
use graft_i18n::translate;
use graft_ui_shell::components::{
    BranchPillKind, IconSize, IntBranchPill, IntDropdown, IntDropdownOption, IntIconButton,
    IntLink, IntListRow, IntScrollbar, IntSpeedSearchBar, IntTextField, IntUiPalette,
    IntWorktreeBadge, ScrollableElement, selection_background, split_highlight_segments,
};
use graft_ui_shell::keymap::speed_search_matches;
use graft_ui_shell::{CONTROL_GAP_PX, GitLogPlacement, PANEL_HEADER_HEIGHT_PX, PANEL_PADDING_X_PX};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

const LANE_SPACING_PX: f32 = 14.0;
const MAX_INLINE_REF_PILLS: usize = 3;

/// Compute the available logical (`1x`) width of the Git Log toolbar in points.
///
/// `viewport_w`, `left_dock_w`, and `right_dock_w` are already in unscaled window
/// pixels, whereas tool stripes, island gaps, and the optional bottom-dock branch rail
/// are scaled by `ui_scale`.
pub(crate) fn compute_log_filter_avail_logical_w(
    viewport_w: f32,
    ui_scale: f32,
    left_dock_w: f32,
    right_dock_w: f32,
    in_bottom_dock: bool,
) -> f32 {
    let scale = ui_scale.max(0.5);
    let scaled_chrome_px = (80.0 + 24.0 + if in_bottom_dock { 210.0 } else { 0.0 }) * scale;
    ((viewport_w - scaled_chrome_px - left_dock_w - right_dock_w) / scale).max(0.0)
}

/// Abbreviate long slash-separated ref names in Compact References View
/// (matching IntelliJ IDEA's `../leaf` style, e.g. `feature/AI1-5836-foo` -> `../AI1-5836-foo`).
pub(crate) fn abbreviate_compact_ref_name(name: &str) -> String {
    if name.chars().count() <= 16 {
        return name.to_string();
    }
    if let Some((_, tail)) = name.rsplit_once('/')
        && !tail.is_empty()
    {
        return format!("../{tail}");
    }
    name.to_string()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn format_relative_time_with(
    commit_ts: i64,
    now_ts: i64,
    now_label: &str,
    min_suffix: &str,
    hour_suffix: &str,
    day_suffix: &str,
    month_suffix: &str,
    year_suffix: &str,
) -> String {
    if commit_ts <= 0 {
        return String::new();
    }
    let delta = now_ts.saturating_sub(commit_ts).max(0);
    if delta < 60 {
        now_label.to_string()
    } else if delta < 3600 {
        format!("{}{min_suffix}", delta / 60)
    } else if delta < 86_400 {
        format!("{}{hour_suffix}", delta / 3600)
    } else if delta < 86_400 * 30 {
        format!("{}{day_suffix}", delta / 86_400)
    } else if delta < 86_400 * 365 {
        format!("{}{month_suffix}", delta / (86_400 * 30))
    } else {
        format!("{}{year_suffix}", delta / (86_400 * 365))
    }
}

pub(crate) fn format_relative_time(commit_ts: i64, now_ts: i64) -> String {
    format_relative_time_with(
        commit_ts,
        now_ts,
        &translate("time.now"),
        &translate("time.min_suffix"),
        &translate("time.hour_suffix"),
        &translate("time.day_suffix"),
        &translate("time.month_suffix"),
        &translate("time.year_suffix"),
    )
}

/// Convert days since Unix epoch (`1970-01-01`) to `(year, month, day)`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

/// Query the OS local timezone offset from UTC in seconds (positive east of UTC).
#[cfg(target_os = "windows")]
fn local_timezone_offset_secs() -> i64 {
    static CACHED: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *CACHED.get_or_init(|| {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tzi = TIME_ZONE_INFORMATION::default();
        let mode = unsafe { GetTimeZoneInformation(&mut tzi) };
        // Windows Bias satisfies `UTC = local + bias` in minutes, so `local = UTC - bias`.
        let bias_mins = match mode {
            1 => tzi.Bias + tzi.StandardBias,
            2 => tzi.Bias + tzi.DaylightBias,
            _ => tzi.Bias,
        };
        -(bias_mins as i64) * 60
    })
}

#[cfg(all(not(target_os = "windows"), unix))]
fn local_timezone_offset_secs() -> i64 {
    static CACHED: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *CACHED.get_or_init(|| {
        let Ok(out) = std::process::Command::new("date").arg("+%z").output() else {
            return 0;
        };
        let s = String::from_utf8_lossy(&out.stdout);
        let trimmed = s.trim();
        if trimmed.len() == 5 {
            let sign: i64 = if trimmed.starts_with('-') { -1 } else { 1 };
            if let (Ok(h), Ok(m)) = (trimmed[1..3].parse::<i64>(), trimmed[3..5].parse::<i64>()) {
                return sign * (h * 3600 + m * 60);
            }
        }
        0
    })
}

#[cfg(all(not(target_os = "windows"), not(unix)))]
fn local_timezone_offset_secs() -> i64 {
    0
}

/// IntelliJ IDEA Git Log date formatting with an explicit UTC offset in seconds.
pub(crate) fn format_idea_commit_time_with_offset(
    commit_ts: i64,
    now_ts: i64,
    tz_offset_secs: i64,
) -> String {
    if commit_ts <= 0 {
        return String::new();
    }
    let local_ts = commit_ts + tz_offset_secs;
    let local_now = now_ts + tz_offset_secs;
    let day_num = local_ts.div_euclid(86_400);
    let now_day = local_now.div_euclid(86_400);
    let sec_of_day = local_ts.rem_euclid(86_400);
    let hour = sec_of_day / 3600;
    let min = (sec_of_day % 3600) / 60;
    if day_num == now_day {
        format!("{} {hour}:{min:02}", translate("time.today"))
    } else if day_num + 1 == now_day {
        format!("{} {hour}:{min:02}", translate("time.yesterday"))
    } else {
        let (y, m, d) = civil_from_days(day_num);
        format!("{y}/{m}/{d} {hour}:{min:02}")
    }
}

/// IntelliJ IDEA Git Log date formatting: `Today H:MM`, `Yesterday H:MM`, or `YYYY/M/D H:MM`.
pub(crate) fn format_idea_commit_time(commit_ts: i64, now_ts: i64) -> String {
    format_idea_commit_time_with_offset(commit_ts, now_ts, local_timezone_offset_secs())
}

/// Collect all commit OIDs reachable from `start_short_oid` using a prebuilt OID lookup map.
pub(crate) fn reachable_commit_oids_with_index(
    commits: &[graft_git_core::dag::CommitNode],
    by_oid: &HashMap<&str, &graft_git_core::dag::CommitNode>,
    start_short_oid: &str,
) -> HashSet<String> {
    if start_short_oid.is_empty() {
        return HashSet::new();
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut stack: Vec<&str> = commits
        .iter()
        .filter(|c| c.oid.starts_with(start_short_oid))
        .map(|c| c.oid.as_str())
        .collect();
    while let Some(oid) = stack.pop() {
        if !seen.insert(oid) {
            continue;
        }
        if let Some(commit) = by_oid.get(oid) {
            for parent in &commit.parents {
                if !seen.contains(parent.as_str()) {
                    stack.push(parent.as_str());
                }
            }
        }
    }
    seen.into_iter().map(str::to_owned).collect()
}

/// Collect all commit OIDs reachable from `start_short_oid` by walking parent pointers
/// inside the loaded commit list.
#[cfg(test)]
pub(crate) fn reachable_commit_oids(
    commits: &[graft_git_core::dag::CommitNode],
    start_short_oid: &str,
) -> HashSet<String> {
    if start_short_oid.is_empty() {
        return HashSet::new();
    }
    let by_oid: HashMap<&str, &graft_git_core::dag::CommitNode> =
        commits.iter().map(|c| (c.oid.as_str(), c)).collect();
    reachable_commit_oids_with_index(commits, &by_oid, start_short_oid)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefTag {
    pub name: String,
    pub kind: BranchPillKind,
    pub worktree_folder: Option<String>,
}

/// Cache key for `render_commit_log` so scrolling, hovering, or selecting a commit
/// never rebuilds `refs_by_oid`, graph reachability, or filtered commit indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommitLogCacheKey {
    pub repo_generation: u64,
    pub commits_len: usize,
    pub first_oid: String,
    pub last_oid: String,
    pub branches_len: usize,
    pub worktrees_len: usize,
    pub refs_fingerprint: u64,
    pub active_branch: Option<String>,
    pub current_only: bool,
    pub branch_filter: Option<String>,
    pub branch_filter_tip: Option<String>,
    pub multi_branches: Vec<String>,
    pub author_filter: Option<String>,
    pub date_filter: crate::workbench::CommitDateFilter,
    pub path_filter: Option<String>,
    pub path_filter_oids_len: usize,
    pub filter_query: String,
    pub filter_regex: bool,
    pub filter_case: bool,
    pub speed_active: bool,
    pub speed_query: String,
    pub date_bucket: i64,
}

pub(crate) struct CommitLogRenderCache {
    pub key: CommitLogCacheKey,
    pub refs_by_oid: std::rc::Rc<HashMap<String, Vec<RefTag>>>,
    pub filtered_indices: std::rc::Rc<Vec<usize>>,
    pub filtered_dag_layout: Option<std::rc::Rc<Vec<graft_git_core::dag::DagRowLayout>>>,
    pub head_reachable_oids: std::rc::Rc<HashSet<String>>,
    pub show_shared_head_tint: bool,
    pub regex_invalid: bool,
}

/// Whether the Commit Log should tint commits shared with `HEAD` (`current_branch_bg`).
///
/// Only tints shared commits when filtering to another branch (or multi-branch selection
/// containing another branch) AND that branch's commit set differs from `HEAD` in either
/// direction (ahead, behind, or diverged). Viewing the current branch never tints rows.
pub(crate) fn should_show_shared_head_tint(
    active_branch: Option<&str>,
    branch_filter: Option<&str>,
    multi_branches: &[String],
    branch_reachable_oids: Option<&HashSet<String>>,
    head_reachable_oids: &HashSet<String>,
) -> bool {
    let viewing_other_branch = branch_filter.is_some_and(|b| Some(b) != active_branch)
        || (!multi_branches.is_empty()
            && multi_branches
                .iter()
                .any(|b| Some(b.as_str()) != active_branch));
    if !viewing_other_branch {
        return false;
    }
    branch_reachable_oids.is_some_and(|branch_oids| branch_oids != head_reachable_oids)
}

fn ref_priority(kind: BranchPillKind) -> u8 {
    match kind {
        BranchPillKind::Head => 0,
        BranchPillKind::Local => 1,
        BranchPillKind::Remote => 2,
    }
}

/// Prefetch window (in rows) before the end of the loaded commit list.
/// Triggering the next page ~200 rows (4–5 screens) above the bottom keeps
/// fast downward scrolling seamless without stalling on the footer.
pub(crate) const COMMIT_LOG_PREFETCH_ROWS: usize = 200;

/// Total virtual row count for the commit log `uniform_list`, reserving one
/// fixed-height footer row only while background auto-pagination is actively loading.
pub(crate) fn commit_log_virtual_row_count(matched_count: usize, is_loading_more: bool) -> usize {
    if matched_count == 0 {
        0
    } else {
        matched_count + usize::from(is_loading_more)
    }
}

/// Decide whether scrolling near the bottom of the commit log should schedule a
/// deferred `load_more_commits` call.
///
/// Guards:
/// - `range_start > 0`: user must have scrolled down (prevents runaway auto-fetching
///   when a strict filter matches only a handful of rows at the top).
/// - `loaded_commits > last_watermark`: strictly monotonic per loaded page count so
///   a single scroll position can never re-trigger duplicate loads.
pub(crate) fn should_prefetch_more_commits(
    range_start: usize,
    range_end: usize,
    matched_count: usize,
    loaded_commits: usize,
    has_more_commits: bool,
    is_loading_more: bool,
    last_watermark: usize,
) -> bool {
    has_more_commits
        && !is_loading_more
        && matched_count > 0
        && range_start > 0
        && loaded_commits > last_watermark
        && range_end.saturating_add(COMMIT_LOG_PREFETCH_ROWS) >= matched_count
}

/// Sort refs by IntelliJ priority (`HEAD -> Local -> Remote`, then name) and partition into
/// `(inline_pills, overflow_pills)` capped at `max_inline`.
pub(crate) fn partition_ref_pills(
    mut tags: Vec<RefTag>,
    max_inline: usize,
) -> (Vec<RefTag>, Vec<RefTag>) {
    tags.sort_by(|a, b| {
        ref_priority(a.kind)
            .cmp(&ref_priority(b.kind))
            .then_with(|| a.name.cmp(&b.name))
    });
    if tags.len() <= max_inline {
        (tags, Vec::new())
    } else {
        let overflow = tags.split_off(max_inline);
        (tags, overflow)
    }
}

/// Independent GPUI entity isolating Commit Log rendering from the rest of `GraftWindow`.
///
/// Pane-local interactions (filter typing, author/date/branch dropdowns, search clear,
/// column drags) notify only this entity via `GraftWindow::notify_commit_log`, avoiding
/// full-window repaints of the toolbar, sidebars, Diff Viewer, and File Editor.
pub(crate) struct CommitLogView {
    host: WeakEntity<GraftWindow>,
    _host_sub: Subscription,
}

impl CommitLogView {
    pub(crate) fn new(host: Entity<GraftWindow>, cx: &mut Context<Self>) -> Self {
        let host_sub = cx.observe(&host, |_, _, cx| cx.notify());
        Self {
            host: host.downgrade(),
            _host_sub: host_sub,
        }
    }
}

impl Render for CommitLogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = std::time::Instant::now();
        let Some(host) = self.host.upgrade() else {
            return div().size_full().into_any_element();
        };
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let (content, commits_len) = host.update(cx, |host, host_cx| {
            let commits_len = host.workbench.commits.len();
            (host.render_commit_log(&p, window, host_cx), commits_len)
        });
        div()
            .relative()
            .size_full()
            .child(content)
            .child(crate::workbench::frame_paint_probe(
                "commit_log",
                render_started,
                Some(format!("commits={commits_len}")),
                false,
            ))
            .into_any_element()
    }
}

impl GraftWindow {
    fn distinct_commit_authors(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut authors = Vec::new();
        for c in &self.workbench.commits {
            let trimmed = c.author.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                authors.push(trimmed.to_string());
                if authors.len() >= 16 {
                    break;
                }
            }
        }
        authors
    }

    pub(crate) fn render_commit_log(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = commit_log_pane_id_for(self.shell.git_log_placement);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let speed_query = self.shell.speed_search.query.clone();

        let author_col_px = p.s_f32(self.state.log_col_author_px as f32);
        let date_col_px = p.s_f32(self.state.log_col_date_px as f32);
        let hash_col_px = p.s_f32(self.state.log_col_hash_px as f32);

        let active_branch = self.shell.status.active_branch.as_deref();
        let total_commits = self.workbench.commits.len();
        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let filter_q = self.commit_log_filter.query.trim();
        let current_only = self.commit_log_filter.current_branch_only;
        let branch_filter = self.commit_log_filter.branch_filter.as_deref();
        let multi_branches = &self.commit_log_filter.multi_branch_filter;
        let path_filter_oids = self.commit_log_filter.path_filter_oids.as_ref();
        let author_filter = self.commit_log_filter.author_filter.as_deref();
        let date_filter = self.commit_log_filter.date_filter;
        let has_active_filters = !filter_q.is_empty()
            || current_only
            || branch_filter.is_some()
            || !multi_branches.is_empty()
            || author_filter.is_some()
            || date_filter != crate::workbench::CommitDateFilter::All
            || self.commit_log_filter.path_filter.is_some();

        let cache_key = CommitLogCacheKey {
            repo_generation: self.repo_generation,
            commits_len: total_commits,
            first_oid: self
                .workbench
                .commits
                .first()
                .map(|c| c.oid.clone())
                .unwrap_or_default(),
            last_oid: self
                .workbench
                .commits
                .last()
                .map(|c| c.oid.clone())
                .unwrap_or_default(),
            branches_len: self.workbench.branches.len(),
            worktrees_len: self.workbench.worktrees.len(),
            refs_fingerprint: {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                for b in &self.workbench.branches {
                    b.name.hash(&mut hasher);
                    b.short_oid.hash(&mut hasher);
                    b.is_remote.hash(&mut hasher);
                }
                for wt in &self.workbench.worktrees {
                    wt.branch.hash(&mut hasher);
                    wt.head_oid.hash(&mut hasher);
                }
                hasher.finish()
            },
            active_branch: active_branch.map(ToOwned::to_owned),
            current_only,
            branch_filter: branch_filter.map(ToOwned::to_owned),
            branch_filter_tip: self.commit_log_filter.branch_filter_tip.clone(),
            multi_branches: multi_branches.clone(),
            author_filter: author_filter.map(ToOwned::to_owned),
            date_filter,
            path_filter: self.commit_log_filter.path_filter.clone(),
            path_filter_oids_len: path_filter_oids.map(|s| s.len()).unwrap_or(0),
            filter_query: filter_q.to_string(),
            filter_regex: self.commit_log_filter.regex,
            filter_case: self.commit_log_filter.case_sensitive,
            speed_active,
            speed_query: if speed_active {
                speed_query.clone()
            } else {
                String::new()
            },
            // Invalidate date-filtered cache once per minute so relative cutoffs stay fresh.
            date_bucket: if date_filter != crate::workbench::CommitDateFilter::All {
                now_ts / 60
            } else {
                0
            },
        };

        let cached_hit = self
            .commit_log_paging
            .render_cache
            .borrow()
            .as_ref()
            .filter(|c| c.key == cache_key)
            .map(|c| {
                (
                    std::rc::Rc::clone(&c.refs_by_oid),
                    std::rc::Rc::clone(&c.filtered_indices),
                    c.filtered_dag_layout.as_ref().map(std::rc::Rc::clone),
                    std::rc::Rc::clone(&c.head_reachable_oids),
                    c.show_shared_head_tint,
                    c.regex_invalid,
                )
            });

        let (
            refs_map,
            filtered_rc,
            filtered_dag_rc,
            head_reachable_rc,
            show_shared_head_tint,
            regex_invalid,
        ) = if let Some(hit) = cached_hit {
            hit
        } else {
            let mut refs_by_oid: HashMap<String, Vec<RefTag>> = HashMap::new();
            let mut wt_by_branch: HashMap<&str, String> = HashMap::new();
            for wt in &self.workbench.worktrees {
                if let Some(br) = wt.branch.as_deref()
                    && !wt.is_main
                    && let Some(folder) = wt.path.file_name().and_then(|n| n.to_str())
                {
                    wt_by_branch.insert(br, folder.to_string());
                }
            }
            for b in &self.workbench.branches {
                if !b.short_oid.is_empty() {
                    let kind = if active_branch == Some(b.name.as_str()) {
                        BranchPillKind::Head
                    } else if b.is_remote {
                        BranchPillKind::Remote
                    } else {
                        BranchPillKind::Local
                    };
                    let short: String = b.short_oid.chars().take(7).collect();
                    refs_by_oid.entry(short).or_default().push(RefTag {
                        name: b.name.clone(),
                        kind,
                        worktree_folder: wt_by_branch.get(b.name.as_str()).cloned(),
                    });
                }
            }
            for wt in &self.workbench.worktrees {
                if let Some(branch) = wt.branch.as_ref()
                    && !wt.head_oid.is_empty()
                {
                    let short: String = wt.head_oid.chars().take(7).collect();
                    let entry = refs_by_oid.entry(short).or_default();
                    if !entry.iter().any(|r| r.name == *branch) {
                        let folder = (!wt.is_main)
                            .then(|| {
                                wt.path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .map(ToOwned::to_owned)
                            })
                            .flatten();
                        entry.push(RefTag {
                            name: branch.clone(),
                            kind: if active_branch == Some(branch.as_str()) {
                                BranchPillKind::Head
                            } else {
                                BranchPillKind::Local
                            },
                            worktree_folder: folder,
                        });
                    }
                }
            }

            let resolve_ref_short_oid = |ref_name: &str| -> Option<&str> {
                self.workbench
                    .branches
                    .iter()
                    .find(|b| b.name == ref_name)
                    .map(|b| b.short_oid.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        (branch_filter == Some(ref_name))
                            .then_some(self.commit_log_filter.branch_filter_tip.as_deref())
                            .flatten()
                    })
            };
            let viewing_other_branch = branch_filter.is_some_and(|b| Some(b) != active_branch)
                || (!multi_branches.is_empty()
                    && multi_branches
                        .iter()
                        .any(|b| Some(b.as_str()) != active_branch));
            let need_reachability = !multi_branches.is_empty()
                || branch_filter.is_some()
                || current_only
                || viewing_other_branch;
            let commits_by_oid: HashMap<&str, &graft_git_core::dag::CommitNode> =
                if need_reachability {
                    self.workbench
                        .commits
                        .iter()
                        .map(|c| (c.oid.as_str(), c))
                        .collect()
                } else {
                    HashMap::new()
                };
            let branch_reachable_oids: Option<HashSet<String>> = if !multi_branches.is_empty() {
                let mut union = HashSet::new();
                for ref_name in multi_branches {
                    if let Some(short_oid) = resolve_ref_short_oid(ref_name) {
                        union.extend(reachable_commit_oids_with_index(
                            &self.workbench.commits,
                            &commits_by_oid,
                            short_oid,
                        ));
                    }
                }
                Some(union)
            } else {
                branch_filter.map(|ref_name| {
                    resolve_ref_short_oid(ref_name)
                        .map(|short_oid| {
                            reachable_commit_oids_with_index(
                                &self.workbench.commits,
                                &commits_by_oid,
                                short_oid,
                            )
                        })
                        .unwrap_or_default()
                })
            };
            let head_reachable_oids: HashSet<String> = if current_only || viewing_other_branch {
                let head_tip_short: Option<&str> = active_branch
                    .and_then(|ab| {
                        self.workbench
                            .branches
                            .iter()
                            .find(|b| !b.is_remote && b.name == ab)
                    })
                    .map(|b| b.short_oid.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| self.workbench.commits.first().map(|c| c.oid.as_str()));
                head_tip_short
                    .map(|tip| {
                        reachable_commit_oids_with_index(
                            &self.workbench.commits,
                            &commits_by_oid,
                            tip,
                        )
                    })
                    .unwrap_or_default()
            } else {
                HashSet::new()
            };
            let date_cutoff = date_filter.cutoff_timestamp(now_ts);
            let compiled_regex = if self.commit_log_filter.regex && !filter_q.is_empty() {
                Some(
                    regex::RegexBuilder::new(filter_q)
                        .case_insensitive(!self.commit_log_filter.case_sensitive)
                        .build(),
                )
            } else {
                None
            };
            let regex_invalid = matches!(compiled_regex, Some(Err(_)));
            let valid_regex = compiled_regex.as_ref().and_then(|r| r.as_ref().ok());

            let filtered_indices: Vec<usize> = (0..total_commits)
                .filter(|&i| {
                    let c = &self.workbench.commits[i];
                    if let Some(ref reachable) = branch_reachable_oids {
                        if !reachable.contains(&c.oid) {
                            return false;
                        }
                    } else if current_only && !head_reachable_oids.contains(&c.oid) {
                        return false;
                    }
                    if let Some(path_oids) = path_filter_oids
                        && !path_oids.contains(&c.oid)
                    {
                        return false;
                    }
                    if let Some(author) = author_filter
                        && !c.author.eq_ignore_ascii_case(author)
                    {
                        return false;
                    }
                    if let Some(cutoff) = date_cutoff
                        && c.timestamp < cutoff
                    {
                        return false;
                    }
                    if !filter_q.is_empty() {
                        let matched = commit_matches_query(
                            filter_q,
                            self.commit_log_filter.regex,
                            self.commit_log_filter.case_sensitive,
                            valid_regex,
                            &c.summary,
                            &c.author,
                            &c.oid,
                        );
                        if !matched {
                            return false;
                        }
                    }
                    if !speed_active {
                        return true;
                    }
                    self.shell.speed_search.matches(&c.summary)
                        || self.shell.speed_search.matches(&c.author)
                        || self.shell.speed_search.matches(&c.oid)
                })
                .collect();

            // Recompute DAG lanes strictly over the visible filtered commits so
            // branch-filtered logs start cleanly on lane 0 with no stray pass-through lines.
            let filtered_dag_rc = if filtered_indices.len() == total_commits {
                None
            } else {
                Some(std::rc::Rc::new(
                    graft_git_core::dag::compute_dag_lanes_refs(
                        filtered_indices.iter().map(|&i| &self.workbench.commits[i]),
                    ),
                ))
            };
            let show_shared_head_tint = should_show_shared_head_tint(
                active_branch,
                branch_filter,
                multi_branches,
                branch_reachable_oids.as_ref(),
                &head_reachable_oids,
            );
            let refs_rc = std::rc::Rc::new(refs_by_oid);
            let idx_rc = std::rc::Rc::new(filtered_indices);
            let head_rc = std::rc::Rc::new(head_reachable_oids);
            *self.commit_log_paging.render_cache.borrow_mut() = Some(CommitLogRenderCache {
                key: cache_key,
                refs_by_oid: std::rc::Rc::clone(&refs_rc),
                filtered_indices: std::rc::Rc::clone(&idx_rc),
                filtered_dag_layout: filtered_dag_rc.as_ref().map(std::rc::Rc::clone),
                head_reachable_oids: std::rc::Rc::clone(&head_rc),
                show_shared_head_tint,
                regex_invalid,
            });
            (
                refs_rc,
                idx_rc,
                filtered_dag_rc,
                head_rc,
                show_shared_head_tint,
                regex_invalid,
            )
        };
        let matched_count = filtered_rc.len();
        let show_filtered_load_more = has_active_filters
            && self.commit_log_paging.has_more
            && !self.commit_log_paging.is_loading_more
            && matched_count <= COMMIT_LOG_PREFETCH_ROWS;
        let virtual_row_count = commit_log_virtual_row_count(
            matched_count,
            self.commit_log_paging.is_loading_more || show_filtered_load_more,
        );
        let row_h = p.s_f32(self.shell.row_height_px as f32);
        let p_cloned = p.clone();

        let list_el = if matched_count == 0 {
            div()
                .flex_1()
                .p(p.s(16.0))
                .text_size(p.font(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("commit_log.empty"))
                .into_any_element()
        } else {
            let refs_for_list = std::rc::Rc::clone(&refs_map);
            let idx_for_list = std::rc::Rc::clone(&filtered_rc);
            let filtered_dag_for_list = filtered_dag_rc.as_ref().map(std::rc::Rc::clone);
            let head_reachable_for_list = std::rc::Rc::clone(&head_reachable_rc);
            div()
                    .relative()
                    .size_full()
                    .child(
                        uniform_list(
                            "commit-log-virtual-list",
                            virtual_row_count,
                            cx.processor(
                                move |this, range: std::ops::Range<usize>, _window, cx| {
                                    // Schedule seamless prefetch outside the render pass when
                                    // scrolling within `COMMIT_LOG_PREFETCH_ROWS` of the end.
                                    let loaded_commits = this.workbench.commits.len();
                                    if should_prefetch_more_commits(
                                        range.start,
                                        range.end,
                                        matched_count,
                                        loaded_commits,
                                        this.commit_log_paging.has_more,
                                        this.commit_log_paging.is_loading_more,
                                        this.commit_log_paging.auto_load_watermark,
                                    ) {
                                        this.commit_log_paging.auto_load_watermark = loaded_commits;
                                        cx.spawn(async move |this, cx| {
                                            let _ = this.update(cx, |view, cx| {
                                                view.load_more_commits(cx);
                                            });
                                        })
                                        .detach();
                                    }

                                    let mut items = Vec::with_capacity(range.len());
                                    for vis_idx in range {
                                        if vis_idx >= matched_count {
                                            let tt = p_cloned.tokens;
                                            let is_loading_footer = this.commit_log_paging.is_loading_more;
                                            let label = if is_loading_footer {
                                                translate("commit_log.loading_more")
                                            } else {
                                                translate("commit_log.load_more")
                                            };
                                            let footer = div()
                                                .w_full()
                                                .h(px(row_h))
                                                .px(p_cloned.s(4.0))
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .id("commit-log-loading-more-row")
                                                        .h_full()
                                                        .flex_1()
                                                        .rounded(p_cloned.s(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(p_cloned.font(12.0))
                                                        .text_color(rgb(if is_loading_footer {
                                                            tt.text_muted
                                                        } else {
                                                            tt.link
                                                        }))
                                                        .when(!is_loading_footer, |el| {
                                                            el.cursor_pointer()
                                                                .hover(move |s| {
                                                                    s.bg(rgb(tt.hover_surface))
                                                                })
                                                                .on_click(cx.listener(
                                                                    |view, _, _, cx| {
                                                                        view.load_more_commits(cx);
                                                                    },
                                                                ))
                                                        })
                                                        .child(label),
                                                );
                                            items.push(footer);
                                            continue;
                                        }
                                        let commit_idx = idx_for_list[vis_idx];
                                        let commit = &this.workbench.commits[commit_idx];
                                        let layout = if let Some(ref fl) = filtered_dag_for_list {
                                            fl.get(vis_idx).cloned()
                                        } else {
                                            this.workbench.dag_layout.get(commit_idx).cloned()
                                        };
                                        let short_oid_str =
                                            &commit.oid[..commit.oid.len().min(7)];
                                        let short_oid = short_oid_str.to_string();
                                        let oid = commit.oid.clone();
                                        let overflow_oid = commit.oid.clone();
                                        let selected = this.commit_selection.selected_oid.as_deref()
                                            == Some(commit.oid.as_str())
                                            || this
                                                .commit_selection.selected_oids
                                                .iter()
                                                .any(|s| s == &commit.oid);
                                        let sel_bg =
                                            selection_background(selected, pane_active, &p_cloned);
                                        let is_head_commit = commit_idx == 0;
                                        let is_on_head_branch = show_shared_head_tint
                                            && head_reachable_for_list.contains(&commit.oid);
                                        let row_bg = sel_bg.or_else(|| {
                                            (is_on_head_branch && !selected)
                                                .then_some(p_cloned.tokens.current_branch_bg)
                                        });
                                        let (inline_badges, overflow_badges) =
                                            if let Some(raw_badges) =
                                                refs_for_list.get(short_oid_str)
                                            {
                                                let has_wt_badge = raw_badges
                                                    .iter()
                                                    .any(|b| b.worktree_folder.is_some());
                                                let max_inline = if this.commit_log_filter.compact_refs
                                                    || (has_wt_badge && raw_badges.len() > 1)
                                                {
                                                    1
                                                } else {
                                                    MAX_INLINE_REF_PILLS
                                                };
                                                partition_ref_pills(raw_badges.clone(), max_inline)
                                            } else {
                                                (Vec::new(), Vec::new())
                                            };
                                        let overflow_count = overflow_badges.len();
                                        let ranges = if speed_active {
                                            this.shell.speed_search.match_ranges(&commit.summary)
                                        } else {
                                            Vec::new()
                                        };
                                        let rel_date =
                                            format_idea_commit_time(commit.timestamp, now_ts);
                                        let tt = p_cloned.tokens;

                                        let is_merge_commit =
                                            layout.as_ref().is_some_and(|l| l.is_merge);
                                        let summary_fg = if selected {
                                            tt.text_primary
                                        } else if is_merge_commit {
                                            tt.text_secondary
                                        } else {
                                            tt.text_primary
                                        };

                                        let summary_el = if ranges.is_empty() {
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_size(p_cloned.font(13.0))
                                                .text_color(rgb(summary_fg))
                                                .child(commit.summary.clone())
                                        } else {
                                            let summary_segs =
                                                split_highlight_segments(&commit.summary, &ranges);
                                            let mut s = div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_size(p_cloned.font(13.0))
                                                .text_color(rgb(summary_fg));
                                            for (seg, is_match) in summary_segs {
                                                s = s.child(
                                                    div()
                                                        .when(is_match, |el| {
                                                            el.rounded(p_cloned.s(3.0))
                                                                .bg(rgb(tt.speed_search_match_bg))
                                                                .text_color(rgb(tt.text_bright))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                        })
                                                        .child(seg),
                                                );
                                            }
                                            s
                                        };

                                        let row = div()
                            .w_full()
                            .h(px(row_h))
                            .px(p_cloned.s(4.0))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("commit-row-{commit_idx}")))
                                    .h_full()
                                    .flex_1()
                                    .min_w_0()
                                    .px(p_cloned.s(6.0))
                                    .rounded(p_cloned.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p_cloned.s(8.0))
                                    .cursor_pointer()
                                    .when_some(row_bg, |el, bg| el.bg(rgb(bg)))
                                    .when(row_bg.is_none(), |el| {
                                        el.hover(move |s| s.bg(rgb(tt.hover_surface)))
                                    })
                                    .on_click({
                                        let vis_indices_for_click =
                                            std::rc::Rc::clone(&idx_for_list);
                                        cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                            this.shell.set_active_pane(pane_id);
                                            this.commit_log_filter.branch_menu_open = false;
                                            this.commit_log_filter.author_menu_open = false;
                                            this.commit_log_filter.date_menu_open = false;
                                            this.commit_log_filter.ref_overflow_oid = None;
                                            this.context_menu = None;
                                            let mods = ev.modifiers();
                                            let ctrl_or_cmd = mods.control || mods.platform;
                                            let shift = mods.shift;
                                            if ctrl_or_cmd || shift {
                                                this.select_commit_with_modifiers_by_indices(
                                                    oid.clone(),
                                                    &vis_indices_for_click,
                                                    ctrl_or_cmd,
                                                    shift,
                                                    cx,
                                                );
                                            } else {
                                                this.select_commit(oid.clone(), cx);
                                            }
                                        })
                                    })
                                    .on_mouse_down(MouseButton::Right, {
                                        let ctx_oid = commit.oid.clone();
                                        let ctx_short = short_oid.clone();
                                        let ctx_summary = commit.summary.clone();
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.shell.set_active_pane(pane_id);
                                            let keep_multi = this.commit_selection.selected_oids.len() > 1
                                                && this
                                                    .commit_selection.selected_oids
                                                    .iter()
                                                    .any(|s| s == &ctx_oid);
                                            if !keep_multi {
                                                this.select_commit(ctx_oid.clone(), cx);
                                            }
                                            this.open_context_menu(
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                crate::workbench::ContextMenuTarget::Commit {
                                                    oid: ctx_oid.clone(),
                                                    short_oid: ctx_short.clone(),
                                                    summary: ctx_summary.clone(),
                                                },
                                                cx,
                                            );
                                        })
                                    })
                                    .when_some(layout, |el, lay| {
                                        el.child(Self::render_dag_graph_cell(
                                            lay,
                                            is_head_commit,
                                            &p_cloned,
                                        ))
                                    })
                                    .child({
                                        // Official IntelliJ IDEA style: commit summary on left, compact stacked
                                        // colored tag icons + muted ref summary (`origin & master`) on right.
                                        let compact_refs = this.commit_log_filter.compact_refs;
                                        let has_refs = !inline_badges.is_empty();
                                        let wt_folder = inline_badges
                                            .iter()
                                            .find_map(|b| b.worktree_folder.clone());
                                        // In Compact References View, stack overlapping colored tag icons for
                                        // up to 3 refs (inline + overflow) beside one compact abbreviated label.
                                        let compact_icon_kinds: Vec<BranchPillKind> = if compact_refs {
                                            inline_badges
                                                .iter()
                                                .chain(overflow_badges.iter())
                                                .take(3)
                                                .map(|b| b.kind)
                                                .collect()
                                        } else {
                                            Vec::new()
                                        };
                                        let compact_label = if compact_refs {
                                            inline_badges
                                                .first()
                                                .map(|b| abbreviate_compact_ref_name(&b.name))
                                                .unwrap_or_default()
                                        } else {
                                            String::new()
                                        };
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(p_cloned.s(6.0))
                                            .overflow_hidden()
                                            .child(summary_el)
                                            .when(has_refs, |el| {
                                                let cluster = div()
                                                    .id(SharedString::from(format!(
                                                        "ref-cluster-{commit_idx}"
                                                    )))
                                                    .flex()
                                                    .items_center()
                                                    .gap(p_cloned.s(4.0))
                                                    .flex_shrink_0()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, ev: &ClickEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.commit_log_filter.branch_menu_open = false;
                                                            this.commit_log_filter.branch_submenu = None;
                                                            this.commit_log_filter.author_menu_open = false;
                                                            this.commit_log_filter.date_menu_open = false;
                                                            this.commit_log_filter.search_history_open = false;
                                                            if this
                                                                .commit_log_filter.ref_overflow_oid
                                                                .as_deref()
                                                                == Some(overflow_oid.as_str())
                                                            {
                                                                this.commit_log_filter.ref_overflow_oid =
                                                                    None;
                                                                this.commit_log_filter.ref_overflow_pos =
                                                                    None;
                                                            } else {
                                                                this.commit_log_filter.ref_overflow_oid =
                                                                    Some(overflow_oid.clone());
                                                                this.commit_log_filter.ref_overflow_pos =
                                                                    Some(ev.position());
                                                            }
                                                            this.notify_commit_log(cx);
                                                            cx.notify();
                                                        },
                                                    ));
                                                let cluster = if compact_refs {
                                                    // IntelliJ IDEA Compact References View: stacked overlapping tag
                                                    // icons + borderless abbreviated primary ref label + `+N` count.
                                                    cluster
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .children(
                                                                    compact_icon_kinds
                                                                        .into_iter()
                                                                        .enumerate()
                                                                        .map(|(ti, kind)| {
                                                                            let ic_col = match kind {
                                                                                BranchPillKind::Head => tt.ref_head_icon,
                                                                                BranchPillKind::Local => tt.ref_local_icon,
                                                                                BranchPillKind::Remote => tt.ref_remote_icon,
                                                                            };
                                                                            div()
                                                                                .when(ti > 0, |d| {
                                                                                    d.ml(p_cloned
                                                                                        .s(-4.0))
                                                                                })
                                                                                .child(p_cloned.icon(
                                                                                    "icons/ui/tag.svg",
                                                                                    IconSize::Sm,
                                                                                    ic_col,
                                                                                ))
                                                                        }),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .max_w(p_cloned.s(112.0))
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .whitespace_nowrap()
                                                                .text_size(p_cloned.font(12.0))
                                                                .text_color(rgb(tt.text_muted))
                                                                .child(if overflow_count > 0 {
                                                                    format!("{compact_label} +{overflow_count}")
                                                                } else {
                                                                    compact_label
                                                                }),
                                                        )
                                                } else {
                                                    // Expanded References View: distinct bordered IntelliJ ref pills
                                                    // per branch/tag with full names and a trailing `+N` counter chip.
                                                    cluster
                                                        .children(inline_badges.iter().map(|tag| {
                                                            IntBranchPill::new(
                                                                tag.name.clone(),
                                                                tag.kind,
                                                                &p_cloned,
                                                            )
                                                        }))
                                                        .when(overflow_count > 0, |c| {
                                                            c.child(
                                                                div()
                                                                    .h(p_cloned.s(18.0))
                                                                    .px(p_cloned.s(5.0))
                                                                    .rounded(p_cloned.s(4.0))
                                                                    .bg(rgb(tt.ref_pill_bg))
                                                                    .border_1()
                                                                    .border_color(rgb(tt.ref_pill_border))
                                                                    .flex()
                                                                    .items_center()
                                                                    .text_size(p_cloned.font(11.0))
                                                                    .text_color(rgb(tt.text_secondary))
                                                                    .child(format!("+{overflow_count}")),
                                                            )
                                                        })
                                                };
                                                el.child(cluster.when_some(
                                                    wt_folder,
                                                    |c, folder| {
                                                        c.child(IntWorktreeBadge::new(
                                                            folder, &p_cloned,
                                                        ))
                                                    },
                                                ))
                                            })
                                    })
                                    .when(this.commit_log_filter.show_author_col, |el| {
                                        el.child(
                                            div()
                                                .w(px(author_col_px + 6.0))
                                                .pl(p_cloned.s(10.0))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_size(p_cloned.font(12.0))
                                                .text_color(rgb(tt.text_secondary))
                                                .child(commit.author.clone()),
                                        )
                                    })
                                    .when(this.commit_log_filter.show_date_col, |el| {
                                        el.child(
                                            div()
                                                .w(px(date_col_px + 6.0))
                                                .pl(p_cloned.s(10.0))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_size(p_cloned.font(12.0))
                                                .text_color(rgb(tt.text_muted))
                                                .child(rel_date),
                                        )
                                    })
                                    .when(this.commit_log_filter.show_hash_col, |el| {
                                        el.child(
                                            div()
                                                .w(px(hash_col_px + 6.0))
                                                .pl(p_cloned.s(10.0))
                                                .flex_shrink_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .font_family(p_cloned.mono_font.clone())
                                                .text_size(p_cloned.code_font(12.0))
                                                .text_color(rgb(tt.text_muted))
                                                .child(short_oid),
                                        )
                                    }),
                            );
                                        items.push(row);
                                    }
                                    items
                                },
                            ),
                        )
                        .track_scroll(&self.commit_log_paging.scroll_handle)
                        .size_full(),
                    )
                    .child(IntScrollbar::vertical(&self.commit_log_paging.scroll_handle))
                    .into_any_element()
        };

        let in_bottom_dock = self.shell.git_log_placement == GitLogPlacement::BottomDock;
        let grouped_branches = in_bottom_dock.then(|| self.workbench.grouped_branches());
        let active_branch_owned = self.shell.status.active_branch.clone();
        let author_options = if self.commit_log_filter.author_menu_open {
            self.distinct_commit_authors()
        } else {
            Vec::new()
        };

        let branch_filter_label = if let Some(ref b) = self.commit_log_filter.branch_filter {
            b.clone()
        } else if self.commit_log_filter.current_branch_only {
            translate("commit_log.filter_branch_current")
        } else {
            translate("commit_log.filter_branch_all")
        };
        let author_filter_label = match &self.commit_log_filter.author_filter {
            Some(name) => name.clone(),
            None => translate("commit_log.filter_author_all"),
        };

        // Responsive filter bar layout (IntelliJ IDEA parity):
        // Show Branch, Author, Date, and Paths inline whenever width allows;
        // only fold overflowed filters into the `>` button when the pane is genuinely narrow.
        let viewport_w: f32 = window.viewport_size().width.into();
        let left_dock_w = if self.shell.active_left_panel.is_some() {
            self.shell.docks.left_width_px as f32
        } else {
            0.0
        };
        let right_dock_w = if self.shell.active_right_panel.is_some() {
            self.shell.docks.right_width_px as f32
        } else {
            0.0
        };
        let log_avail_w = compute_log_filter_avail_logical_w(
            viewport_w,
            p.ui_scale(),
            left_dock_w,
            right_dock_w,
            in_bottom_dock,
        );
        let search_field_w = if log_avail_w < 660.0 { 196.0 } else { 236.0 };
        let show_author_inline =
            log_avail_w >= 460.0 || self.commit_log_filter.author_filter.is_some();
        let show_date_inline =
            log_avail_w >= 520.0 || date_filter != crate::workbench::CommitDateFilter::All;
        let show_paths_inline =
            log_avail_w >= 580.0 || self.commit_log_filter.path_filter.is_some();
        let has_overflow_filters = !show_author_inline || !show_date_inline || !show_paths_inline;

        // Exact X offset of the Branch filter pill (immediately right of the search field).
        let branch_menu_left = PANEL_PADDING_X_PX as f32 + search_field_w + CONTROL_GAP_PX as f32;
        let _ = &active_branch_owned;

        let bottom_branch_rail = grouped_branches.map(|grouped| {
            div()
                .w(p.s(210.0))
                .h_full()
                .flex_shrink_0()
                .border_r_1()
                .border_color(rgb(t.island_border))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div().flex_1().min_h_0().child(
                        div()
                            .id("bottom-log-branches-scroll")
                            .size_full()
                            .p(p.s(6.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .child(
                                div()
                                    .h(p.s(22.0))
                                    .px(p.s(6.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(4.0))
                                    .text_size(p.font(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_secondary))
                                    .child(p.icon(
                                        "icons/ui/chevron-down.svg",
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(translate("branches.local")),
                            )
                            .children(grouped.local.into_iter().enumerate().map(|(idx, b)| {
                                let is_head =
                                    active_branch_owned.as_deref() == Some(b.name.as_str());
                                let bname = b.name.clone();
                                IntListRow::new(format!("bot-br-local-{idx}"), p)
                                    .height(22)
                                    .selected(is_head, pane_active)
                                    .leading(p.icon(
                                        if is_head {
                                            "icons/ui/head.svg"
                                        } else {
                                            "icons/ui/branch.svg"
                                        },
                                        IconSize::Sm,
                                        if is_head {
                                            t.ref_head_icon
                                        } else {
                                            t.ref_local_icon
                                        },
                                    ))
                                    .label(b.name)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_click_branch(bname.clone(), cx);
                                    }))
                            }))
                            .when(!grouped.remote.is_empty(), |el| {
                                el.child(
                                    div()
                                        .h(p.s(22.0))
                                        .mt(p.s(4.0))
                                        .px(p.s(6.0))
                                        .flex()
                                        .items_center()
                                        .gap(p.s(4.0))
                                        .text_size(p.font(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(t.text_secondary))
                                        .child(p.icon(
                                            "icons/ui/chevron-down.svg",
                                            IconSize::Xs,
                                            t.text_muted,
                                        ))
                                        .child(translate("branches.remote")),
                                )
                                .children(
                                    grouped.remote.into_iter().take(12).enumerate().map(
                                        |(idx, b)| {
                                            let bname = b.name.clone();
                                            IntListRow::new(format!("bot-br-rem-{idx}"), p)
                                                .height(22)
                                                .leading(p.icon(
                                                    "icons/ui/remote-branch.svg",
                                                    IconSize::Sm,
                                                    t.ref_remote_icon,
                                                ))
                                                .label(b.name)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action_click_branch(bname.clone(), cx);
                                                }))
                                        },
                                    ),
                                )
                            })
                            .overflow_scrollbar(),
                    ),
                )
        });

        let dragging_col = self.commit_log_filter.col_drag.map(|(c, _, _)| c);
        let log_filter_focused = self
            .commit_log_filter
            .input
            .focus_handle(cx)
            .is_focused(window);
        let col_resize_grip = |id: &'static str, col: LogColumn, cx: &mut Context<Self>| {
            let is_dragging = dragging_col == Some(col);
            div()
                .id(id)
                .w(p.s(6.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_col_resize()
                .when(is_dragging, |el| el.bg(rgb(t.selected_active)))
                .when(!is_dragging, |el| {
                    el.hover(move |s| s.bg(rgb(t.hover_surface)))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.start_log_column_drag(col, f32::from(ev.position.x), cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.reset_log_column_width(col, cx);
                    }),
                )
                .child(
                    div()
                        .w(px(if is_dragging { 2.0 } else { 1.0 }))
                        .h(p.s(12.0))
                        .bg(rgb(if is_dragging {
                            t.accent
                        } else {
                            t.hairline_border
                        })),
                )
        };

        let log_column = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Official IntelliJ IDEA Git Log Filter Toolbar (`36px`: Search + inline borderless filters + `>` overflow + 4 action icons)
            .child({
                let active_branch_name = self
                    .shell
                    .status
                    .active_branch
                    .clone()
                    .unwrap_or_else(|| "HEAD".to_string());
                let inline_filter_pill = |id: &'static str, label: String, open: bool| {
                    IntDropdown::new(id, label, p)
                        .toolbar()
                        .compact()
                        .open(open)
                };

                div()
                    .h(p.s(PANEL_HEADER_HEIGHT_PX as f32))
                    .w_full()
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .flex()
                    .items_center()
                    .gap(p.s(CONTROL_GAP_PX as f32))
                    .border_b_1()
                    .border_color(rgb(t.island_border))
                    .flex_shrink_0()
                    // IDEA unified `Text or hash` search field with embedded leading `🔍▾` history trigger
                    // and trailing inline `.*` (Regex) / `Cc` (Match Case) toggles
                    .child(
                        div()
                            .relative()
                            .w(p.s(search_field_w))
                            .flex_shrink_0()
                            .child(
                                IntTextField::new("log-filter-field", p)
                                .focused(log_filter_focused || self.commit_log_filter.search_history_open)
                                .compact()
                                .leading_widget(
                                    div()
                                        .id("btn-log-search-history")
                                        .h(p.s(18.0))
                                        .px(p.s(2.0))
                                        .rounded(p.s(3.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(1.0))
                                        .flex_shrink_0()
                                        .cursor_pointer()
                                        .when(self.commit_log_filter.search_history_open, |s| {
                                            s.bg(rgb(t.hover_surface))
                                        })
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            let q = this.commit_log_filter.query.trim().to_string();
                                            if !q.is_empty() {
                                                this.record_log_search_query(&q);
                                            }
                                            this.commit_log_filter.search_history_open =
                                                !this.commit_log_filter.search_history_open;
                                            this.commit_log_filter.branch_menu_open = false;
                                            this.commit_log_filter.branch_submenu = None;
                                            this.commit_log_filter.author_menu_open = false;
                                            this.commit_log_filter.date_menu_open = false;
                                            this.commit_log_filter.overflow_open = false;
                                            cx.notify();
                                        }))
                                        .child(p.icon(
                                            "icons/ui/search.svg",
                                            IconSize::Sm,
                                            if self.commit_log_filter.search_history_open || log_filter_focused {
                                                t.text_primary
                                            } else {
                                                t.text_secondary
                                            },
                                        ))
                                        .child(p.icon(
                                            "icons/ui/chevron-down.svg",
                                            IconSize::Xs,
                                            t.text_muted,
                                        )),
                                )
                                .clearable(
                                    !self.commit_log_filter.query.is_empty(),
                                    cx.listener(|this, _, window, cx| {
                                        this.commit_log_filter.query.clear();
                                        this.commit_log_filter.input.update(cx, |inp, cx| {
                                            inp.set_value("", window, cx);
                                        });
                                        cx.notify();
                                    }),
                                )
                                .trailing_extension(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(p.s(2.0))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .id("btn-log-regex")
                                                .w(p.s(20.0))
                                                .h(p.s(18.0))
                                                .rounded(p.s(3.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(if regex_invalid {
                                                    t.danger
                                                } else if self.commit_log_filter.regex {
                                                    t.text_bright
                                                } else {
                                                    t.text_secondary
                                                }))
                                                .when(self.commit_log_filter.regex, |d| {
                                                    d.bg(rgb(if regex_invalid {
                                                        t.hover_surface
                                                    } else {
                                                        t.selected_active
                                                    }))
                                                })
                                                .when(!self.commit_log_filter.regex, |d| {
                                                    d.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.commit_log_filter.regex =
                                                        !this.commit_log_filter.regex;
                                                    cx.notify();
                                                }))
                                                .child(".*"),
                                        )
                                        .child(
                                            div()
                                                .id("btn-log-case")
                                                .w(p.s(20.0))
                                                .h(p.s(18.0))
                                                .rounded(p.s(3.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(if self.commit_log_filter.case_sensitive {
                                                    t.text_bright
                                                } else {
                                                    t.text_secondary
                                                }))
                                                .when(self.commit_log_filter.case_sensitive, |d| {
                                                    d.bg(rgb(t.selected_active))
                                                })
                                                .when(!self.commit_log_filter.case_sensitive, |d| {
                                                    d.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.commit_log_filter.case_sensitive =
                                                        !this.commit_log_filter.case_sensitive;
                                                    cx.notify();
                                                }))
                                                .child("Cc"),
                                        ),
                                )
                                .input(&self.commit_log_filter.input),
                        )
                        .when(self.commit_log_filter.search_history_open, |wrap| {
                            let history = self.commit_log_filter.search_history.clone();
                            let query_empty = self.commit_log_filter.query.is_empty();
                            let scroll_h =
                                (history.len().max(1) as f32 * 28.0 + 4.0).min(228.0);
                            let panel =
                                IntDropdown::menu_panel("log-search-history-popover", 260.0, p)
                                    .w(p.s(260.0))
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(
                                        div()
                                            .id("log-search-history-scroll")
                                            .w_full()
                                            .h(p.s(scroll_h))
                                            .flex()
                                            .flex_col()
                                            .when(history.is_empty(), |menu| {
                                                menu.child(
                                                    div()
                                                        .px(p.s(10.0))
                                                        .py(p.s(6.0))
                                                        .text_size(p.font(12.0))
                                                        .text_color(rgb(t.text_muted))
                                                        .child(translate("commit_log.no_recent_searches")),
                                                )
                                            })
                                            .children(history.into_iter().enumerate().map(
                                                |(idx, item)| {
                                                    let q = item.clone();
                                                    let active = self.commit_log_filter.query
                                                        == item
                                                        || (query_empty && idx == 0);
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "log-search-hist-{idx}"
                                                        )))
                                                        .w_full()
                                                        .h(p.s(26.0))
                                                        .px(p.s(10.0))
                                                        .rounded(p.s(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .when(active, |s| {
                                                            s.bg(rgb(t.selected_active))
                                                        })
                                                        .hover(move |s| {
                                                            s.bg(rgb(t.selected_active))
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.commit_log_filter.query =
                                                                    q.clone();
                                                                this.commit_log_filter.input
                                                                    .update(cx, |inp, cx| {
                                                                        inp.set_value(
                                                                            q.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    });
                                                                this.commit_log_filter.search_history_open =
                                                                    false;
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(p.font(13.0))
                                                                .text_color(rgb(if active {
                                                                    t.text_bright
                                                                } else {
                                                                    t.text_primary
                                                                }))
                                                                .truncate()
                                                                .child(item),
                                                        )
                                                },
                                            ))
                                            .overflow_scrollbar(),
                                    );
                            wrap.child(
                                deferred(
                                    div()
                                        .absolute()
                                        .top(p.s(30.0))
                                        .left_0()
                                        .occlude()
                                        .child(panel),
                                )
                                .with_priority(2),
                            )
                        }),
                    )
                    // Borderless IntelliJ IDEA inline filter pills (`Branch: master ×` / `User ⌄` / `Date ⌄`)
                    .child(
                        if self.commit_log_filter.current_branch_only
                            || self.commit_log_filter.branch_filter.is_some()
                            || !self.commit_log_filter.multi_branch_filter.is_empty()
                        {
                            let active_label = if !self.commit_log_filter.multi_branch_filter.is_empty() {
                                if self.commit_log_filter.multi_branch_filter.len() == 1 {
                                    self.commit_log_filter.multi_branch_filter[0].clone()
                                } else {
                                    translate("commit_log.branches_count").replace(
                                        "{count}",
                                        &self.commit_log_filter.multi_branch_filter.len().to_string(),
                                    )
                                }
                            } else {
                                self.commit_log_filter.branch_filter
                                    .clone()
                                    .unwrap_or(active_branch_name)
                            };
                            div()
                                .id("dd-log-branch")
                                .h(p.s(24.0))
                                .px(p.s(6.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .gap(p.s(4.0))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter.branch_menu_open = !this.commit_log_filter.branch_menu_open;
                                    if !this.commit_log_filter.branch_menu_open {
                                        this.commit_log_filter.branch_submenu = None;
                                    }
                                    this.commit_log_filter.author_menu_open = false;
                                    this.commit_log_filter.date_menu_open = false;
                                    this.commit_log_filter.overflow_open = false;
                                    this.commit_log_filter.ref_overflow_oid = None;
                                    this.commit_log_filter.ref_overflow_pos = None;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_muted))
                                        .whitespace_nowrap()
                                        .child(format!("{}:", translate("commit_log.filter_branch_label"))),
                                )
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .whitespace_nowrap()
                                        .child(active_label),
                                )
                                .child(
                                    div()
                                        .id("btn-log-branch-clear")
                                        .w(p.s(14.0))
                                        .h(p.s(14.0))
                                        .rounded(p.s(3.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.commit_log_filter.current_branch_only = false;
                                            this.commit_log_filter.branch_filter = None;
                                            this.commit_log_filter.multi_branch_filter.clear();
                                            this.commit_log_filter.branch_menu_open = false;
                                            this.commit_log_filter.branch_submenu = None;
                                            cx.notify();
                                        }))
                                        .child(p.icon(
                                            "icons/ui/close.svg",
                                            IconSize::Xs,
                                            t.text_muted,
                                        )),
                                )
                                .into_any_element()
                        } else {
                            inline_filter_pill(
                                "dd-log-branch",
                                branch_filter_label.clone(),
                                self.commit_log_filter.branch_menu_open,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.commit_log_filter.branch_menu_open = !this.commit_log_filter.branch_menu_open;
                                this.commit_log_filter.author_menu_open = false;
                                this.commit_log_filter.date_menu_open = false;
                                this.commit_log_filter.overflow_open = false;
                                this.commit_log_filter.ref_overflow_oid = None;
                                cx.notify();
                            }))
                            .into_any_element()
                        },
                    )
                    .when(self.commit_selection.selected_oids.len() > 1, |el| {
                        let badge = translate("commit_log.selected_count")
                            .replace("{count}", &self.commit_selection.selected_oids.len().to_string());
                        el.child(
                            div()
                                .h(p.s(20.0))
                                .px(p.s(6.0))
                                .rounded(p.s(4.0))
                                .bg(rgb(t.selected_active))
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .text_size(p.font(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(t.text_bright))
                                .whitespace_nowrap()
                                .child(badge),
                        )
                    })
                    .when(show_author_inline, |el| {
                        let inline_author_options = if self.commit_log_filter.author_menu_open {
                            author_options.clone()
                        } else {
                            Vec::new()
                        };
                        el.child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .child(
                                    inline_filter_pill(
                                        "dd-log-author",
                                        author_filter_label.clone(),
                                        self.commit_log_filter.author_menu_open,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_log_filter.author_menu_open = !this.commit_log_filter.author_menu_open;
                                        this.commit_log_filter.branch_menu_open = false;
                                        this.commit_log_filter.date_menu_open = false;
                                        this.commit_log_filter.overflow_open = false;
                                        this.commit_log_filter.presentation_menu_open = false;
                                        this.commit_log_filter.search_history_open = false;
                                        this.commit_log_filter.ref_overflow_oid = None;
                                        this.notify_commit_log(cx);
                                    })),
                                )
                                .when(self.commit_log_filter.author_menu_open, |wrap| {
                                    let opt_all = IntDropdownOption::new(
                                        "opt-log-auth-all",
                                        translate("commit_log.filter_author_all"),
                                        self.commit_log_filter.author_filter.is_none(),
                                    );
                                    let author_scroll_h =
                                        ((inline_author_options.len() + 1) as f32 * 28.0 + 4.0)
                                            .min(228.0);
                                    let panel = IntDropdown::menu_panel(
                                        "log-author-dropdown-menu",
                                        210.0,
                                        p,
                                    )
                                    .w(p.s(210.0))
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(
                                        div()
                                            .id("log-author-dropdown-scroll")
                                            .w_full()
                                            .h(p.s(author_scroll_h))
                                            .flex()
                                            .flex_col()
                                            .child(IntDropdown::option_row(
                                                &opt_all,
                                                p,
                                                cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.commit_log_filter.author_filter = None;
                                                    this.commit_log_filter.author_menu_open = false;
                                                    this.notify_commit_log(cx);
                                                }),
                                            ))
                                            .children(
                                                inline_author_options.into_iter().enumerate().map(
                                                    |(i, author)| {
                                                        let selected = self
                                                            .commit_log_filter.author_filter
                                                            .as_deref()
                                                            .is_some_and(|a| {
                                                                a.eq_ignore_ascii_case(&author)
                                                            });
                                                        let opt = IntDropdownOption::new(
                                                            format!("opt-log-auth-{i}"),
                                                            author.clone(),
                                                            selected,
                                                        );
                                                        let chosen = author;
                                                        IntDropdown::option_row(
                                                            &opt,
                                                            p,
                                                            cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.commit_log_filter.author_filter =
                                                                    Some(chosen.clone());
                                                                this.commit_log_filter.author_menu_open = false;
                                                                this.notify_commit_log(cx);
                                                            }),
                                                        )
                                                    },
                                                ),
                                            )
                                            .overflow_scrollbar(),
                                    );
                                    wrap.child(
                                        deferred(
                                            div()
                                                .absolute()
                                                .top(p.s(28.0))
                                                .left_0()
                                                .occlude()
                                                .child(panel),
                                        )
                                        .with_priority(2),
                                    )
                                }),
                        )
                    })
                    .when(show_date_inline, |el| {
                        let date_label = if date_filter == crate::workbench::CommitDateFilter::All {
                            translate("commit_log.filter_date")
                        } else {
                            format!(
                                "{}: {}",
                                translate("commit_log.filter_date"),
                                translate(date_filter.label_key())
                            )
                        };
                        el.child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .child(
                                    inline_filter_pill(
                                        "dd-log-date",
                                        date_label,
                                        self.commit_log_filter.date_menu_open
                                            || date_filter
                                                != crate::workbench::CommitDateFilter::All,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_log_filter.date_menu_open = !this.commit_log_filter.date_menu_open;
                                        this.commit_log_filter.branch_menu_open = false;
                                        this.commit_log_filter.author_menu_open = false;
                                        this.commit_log_filter.overflow_open = false;
                                        this.commit_log_filter.presentation_menu_open = false;
                                        this.commit_log_filter.search_history_open = false;
                                        this.commit_log_filter.ref_overflow_oid = None;
                                        this.notify_commit_log(cx);
                                    })),
                                )
                                .when(self.commit_log_filter.date_menu_open, |wrap| {
                                    let panel = IntDropdown::menu_panel(
                                        "log-date-dropdown-menu",
                                        176.0,
                                        p,
                                    )
                                    .w(p.s(176.0))
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .children(
                                        crate::workbench::CommitDateFilter::ALL
                                            .into_iter()
                                            .enumerate()
                                            .map(|(i, preset)| {
                                                let opt = IntDropdownOption::new(
                                                    format!("opt-log-date-{i}"),
                                                    translate(preset.label_key()),
                                                    self.commit_log_filter.date_filter == preset,
                                                );
                                                IntDropdown::option_row(
                                                    &opt,
                                                    p,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.commit_log_filter.date_filter = preset;
                                                        this.commit_log_filter.date_menu_open = false;
                                                        this.notify_commit_log(cx);
                                                    }),
                                                )
                                            }),
                                    );
                                    wrap.child(
                                        deferred(
                                            div()
                                                .absolute()
                                                .top(p.s(28.0))
                                                .left_0()
                                                .occlude()
                                                .child(panel),
                                        )
                                        .with_priority(2),
                                    )
                                }),
                        )
                    })
                    .when(show_paths_inline, |el| {
                        if let Some(path_label) = self.commit_log_filter.path_filter.clone() {
                            el.child(
                                div()
                                    .id("dd-log-path-active")
                                    .h(p.s(24.0))
                                    .px(p.s(6.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(4.0))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .bg(rgb(t.hover_surface))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_transient_popovers();
                                        this.open_text_prompt(
                                            crate::workbench::PendingTextPrompt::FilterByPath,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_muted))
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "{}:",
                                                translate("commit_log.filter_paths")
                                            )),
                                    )
                                    .child(
                                        div()
                                            .max_w(p.s(140.0))
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_primary))
                                            .truncate()
                                            .child(path_label),
                                    )
                                    .child(
                                        div()
                                            .id("btn-log-path-clear")
                                            .w(p.s(14.0))
                                            .h(p.s(14.0))
                                            .rounded(p.s(3.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(rgb(t.selected_active)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.set_commit_log_path_filter(None, cx);
                                            }))
                                            .child(p.icon(
                                                "icons/ui/close.svg",
                                                IconSize::Xs,
                                                t.text_muted,
                                            )),
                                    ),
                            )
                        } else {
                            el.child(
                                inline_filter_pill(
                                    "dd-log-paths",
                                    translate("commit_log.filter_paths"),
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_transient_popovers();
                                        this.open_text_prompt(
                                            crate::workbench::PendingTextPrompt::FilterByPath,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            )
                        }
                    })
                    .when(has_active_filters, |el| {
                        el.child(
                            IntLink::new(
                                "btn-log-clear-filters",
                                translate("commit_log.clear_filters"),
                                p,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter.query.clear();
                                    this.commit_log_filter.current_branch_only = false;
                                    this.commit_log_filter.branch_filter = None;
                                    this.commit_log_filter.multi_branch_filter.clear();
                                    this.commit_log_filter.author_filter = None;
                                    this.commit_log_filter.date_filter =
                                        crate::workbench::CommitDateFilter::All;
                                    this.commit_log_filter.path_filter = None;
                                    this.commit_log_filter.path_filter_oids = None;
                                    this.commit_log_filter.branch_menu_open = false;
                                    this.commit_log_filter.author_menu_open = false;
                                    this.commit_log_filter.date_menu_open = false;
                                    this.commit_log_filter.overflow_open = false;
                                    this.commit_log_filter.input.update(cx, |inp, cx| {
                                        inp.set_value("", window, cx);
                                    });
                                    this.notify_commit_log(cx);
                                },
                            )),
                        )
                    })
                    .child(div().flex_1())
                    // Responsive `>` overflow trigger: only shown when the filter bar is too narrow for all filters.
                    // Popover is anchored directly below the trigger button (right-aligned) via `deferred(...)`.
                    .when(has_overflow_filters, |el| {
                        let overflow_author_label = author_filter_label.clone();
                        let overflow_author_options = if !show_author_inline && self.commit_log_filter.author_menu_open {
                            author_options.clone()
                        } else {
                            Vec::new()
                        };
                        el.child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .child(
                                    IntIconButton::new(
                                        "btn-log-filter-overflow",
                                        "icons/ui/chevron-right.svg",
                                        p,
                                    )
                                    .toolbar()
                                    .active(
                                        self.commit_log_filter.overflow_open
                                            || (!show_author_inline && self.commit_log_filter.author_menu_open)
                                            || (!show_date_inline && self.commit_log_filter.date_menu_open),
                                    )
                                    .tooltip(translate("commit_log.more_filters"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_log_filter.overflow_open =
                                            !this.commit_log_filter.overflow_open;
                                        this.commit_log_filter.branch_menu_open = false;
                                        this.commit_log_filter.author_menu_open = false;
                                        this.commit_log_filter.date_menu_open = false;
                                        this.commit_log_filter.presentation_menu_open = false;
                                        this.commit_log_filter.search_history_open = false;
                                        this.commit_log_filter.ref_overflow_oid = None;
                                        this.notify_commit_log(cx);
                                    })),
                                )
                                .when(self.commit_log_filter.overflow_open, |wrap| {
                                    let mut panel = IntDropdown::menu_panel(
                                        "log-filter-overflow-bar",
                                        180.0,
                                        p,
                                    )
                                    .w(p.s(180.0))
                                    .on_click(|_, _, cx| cx.stop_propagation());
                                    if !show_author_inline {
                                        let opt = IntDropdownOption::new(
                                            "ov-log-author",
                                            overflow_author_label,
                                            self.commit_log_filter.author_filter.is_some(),
                                        );
                                        panel = panel.child(IntDropdown::option_row(
                                            &opt,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.commit_log_filter.overflow_open = false;
                                                this.commit_log_filter.author_menu_open = true;
                                                this.notify_commit_log(cx);
                                            }),
                                        ));
                                    }
                                    if !show_date_inline {
                                        let opt = IntDropdownOption::new(
                                            "ov-log-date",
                                            translate("commit_log.filter_date"),
                                            date_filter != crate::workbench::CommitDateFilter::All,
                                        );
                                        panel = panel.child(IntDropdown::option_row(
                                            &opt,
                                            p,
                                            cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.commit_log_filter.overflow_open = false;
                                                this.commit_log_filter.date_menu_open = true;
                                                this.notify_commit_log(cx);
                                            }),
                                        ));
                                    }
                                    if !show_paths_inline {
                                        let opt = IntDropdownOption::new(
                                            "ov-log-paths",
                                            translate("commit_log.filter_paths"),
                                            self.commit_log_filter.path_filter.is_some(),
                                        );
                                        panel = panel.child(IntDropdown::option_row(
                                            &opt,
                                            p,
                                            cx.listener(|this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.commit_log_filter.overflow_open = false;
                                                this.open_text_prompt(
                                                    crate::workbench::PendingTextPrompt::FilterByPath,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        ));
                                    }
                                    wrap.child(
                                        deferred(
                                            div()
                                                .absolute()
                                                .top(p.s(28.0))
                                                .right_0()
                                                .occlude()
                                                .child(panel),
                                        )
                                        .with_priority(2),
                                    )
                                })
                                .when(!show_author_inline && self.commit_log_filter.author_menu_open, |wrap| {
                                    let opt_all = IntDropdownOption::new(
                                        "opt-log-auth-all",
                                        translate("commit_log.filter_author_all"),
                                        self.commit_log_filter.author_filter.is_none(),
                                    );
                                    let author_scroll_h =
                                        ((overflow_author_options.len() + 1) as f32 * 28.0 + 4.0)
                                            .min(228.0);
                                    let panel = IntDropdown::menu_panel(
                                        "log-author-dropdown-menu",
                                        210.0,
                                        p,
                                    )
                                    .w(p.s(210.0))
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(
                                        div()
                                            .id("log-author-dropdown-scroll")
                                            .w_full()
                                            .h(p.s(author_scroll_h))
                                            .flex()
                                            .flex_col()
                                            .child(IntDropdown::option_row(
                                                &opt_all,
                                                p,
                                                cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.commit_log_filter.author_filter = None;
                                                    this.commit_log_filter.author_menu_open = false;
                                                    this.notify_commit_log(cx);
                                                }),
                                            ))
                                            .children(
                                                overflow_author_options.into_iter().enumerate().map(
                                                    |(i, author)| {
                                                        let selected = self
                                                            .commit_log_filter.author_filter
                                                            .as_deref()
                                                            .is_some_and(|a| {
                                                                a.eq_ignore_ascii_case(&author)
                                                            });
                                                        let opt = IntDropdownOption::new(
                                                            format!("opt-log-auth-{i}"),
                                                            author.clone(),
                                                            selected,
                                                        );
                                                        let chosen = author;
                                                        IntDropdown::option_row(
                                                            &opt,
                                                            p,
                                                            cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.commit_log_filter.author_filter =
                                                                    Some(chosen.clone());
                                                                this.commit_log_filter.author_menu_open = false;
                                                                this.notify_commit_log(cx);
                                                            }),
                                                        )
                                                    },
                                                ),
                                            )
                                            .overflow_scrollbar(),
                                    );
                                    wrap.child(
                                        deferred(
                                            div()
                                                .absolute()
                                                .top(p.s(28.0))
                                                .right_0()
                                                .occlude()
                                                .child(panel),
                                        )
                                        .with_priority(2),
                                    )
                                })
                                .when(!show_date_inline && self.commit_log_filter.date_menu_open, |wrap| {
                                    let panel = IntDropdown::menu_panel(
                                        "log-date-dropdown-menu",
                                        176.0,
                                        p,
                                    )
                                    .w(p.s(176.0))
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .children(
                                        crate::workbench::CommitDateFilter::ALL
                                            .into_iter()
                                            .enumerate()
                                            .map(|(i, preset)| {
                                                let opt = IntDropdownOption::new(
                                                    format!("opt-log-date-{i}"),
                                                    translate(preset.label_key()),
                                                    self.commit_log_filter.date_filter == preset,
                                                );
                                                IntDropdown::option_row(
                                                    &opt,
                                                    p,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.commit_log_filter.date_filter = preset;
                                                        this.commit_log_filter.date_menu_open = false;
                                                        this.notify_commit_log(cx);
                                                    }),
                                                )
                                            }),
                                    );
                                    wrap.child(
                                        deferred(
                                            div()
                                                .absolute()
                                                .top(p.s(28.0))
                                                .right_0()
                                                .occlude()
                                                .child(panel),
                                        )
                                        .with_priority(2),
                                    )
                                }),
                        )
                    })
                    // IDEA 4 right-side Git Log toolbar icons: Refresh, Cherry-Pick, Presentation Settings, Go to Hash/Branch/Tag
                    .child(
                        IntIconButton::new("btn-log-refresh", "icons/ui/refresh.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| this.reload_repo(cx))),
                    )
                    .child(
                        IntIconButton::new("btn-log-cherry-pick", "icons/ui/merge.svg", p)
                            .toolbar()
                            .tooltip(translate("commit_log.cherry_pick"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(oid) = this.commit_selection.selected_oid.clone() {
                                    this.action_cherry_pick_commit(oid, cx);
                                } else {
                                    this.push_toast(
                                        translate("commit_log.cherry_pick"),
                                        translate("commit_log.select_commit_first"),
                                        false,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .child(
                                IntIconButton::new(
                                    "btn-log-presentation",
                                    "icons/ui/settings.svg",
                                    p,
                                )
                                .toolbar()
                                .has_dropdown()
                                .active(self.commit_log_filter.presentation_menu_open)
                                .tooltip(translate("commit_log.presentation_settings"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter.presentation_menu_open =
                                        !this.commit_log_filter.presentation_menu_open;
                                    this.commit_log_filter.branch_menu_open = false;
                                    this.commit_log_filter.author_menu_open = false;
                                    this.commit_log_filter.date_menu_open = false;
                                    this.commit_log_filter.overflow_open = false;
                                    cx.notify();
                                })),
                            )
                            .when(self.commit_log_filter.presentation_menu_open, |wrap| {
                                let panel = IntDropdown::menu_panel(
                                    "log-presentation-dropdown-menu",
                                    220.0,
                                    p,
                                )
                                .w(p.s(220.0))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(IntDropdown::check_row(
                                    "opt-log-pres-compact",
                                    translate("commit_log.presentation.compact_refs"),
                                    self.commit_log_filter.compact_refs,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.commit_log_filter.compact_refs = !this.commit_log_filter.compact_refs;
                                        this.notify_commit_log(cx);
                                        cx.notify();
                                    }),
                                ))
                                .child(IntDropdown::check_row(
                                    "opt-log-pres-author",
                                    translate("commit_log.presentation.show_author"),
                                    self.commit_log_filter.show_author_col,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.commit_log_filter.show_author_col = !this.commit_log_filter.show_author_col;
                                        this.notify_commit_log(cx);
                                        cx.notify();
                                    }),
                                ))
                                .child(IntDropdown::check_row(
                                    "opt-log-pres-date",
                                    translate("commit_log.presentation.show_date"),
                                    self.commit_log_filter.show_date_col,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.commit_log_filter.show_date_col = !this.commit_log_filter.show_date_col;
                                        this.notify_commit_log(cx);
                                        cx.notify();
                                    }),
                                ))
                                .child(IntDropdown::check_row(
                                    "opt-log-pres-hash",
                                    translate("commit_log.presentation.show_hash"),
                                    self.commit_log_filter.show_hash_col,
                                    p,
                                    cx.listener(|this, _, _, cx| {
                                        this.commit_log_filter.show_hash_col = !this.commit_log_filter.show_hash_col;
                                        this.notify_commit_log(cx);
                                        cx.notify();
                                    }),
                                ));
                                wrap.child(
                                    deferred(
                                        div()
                                            .absolute()
                                            .top(p.s(28.0))
                                            .right_0()
                                            .occlude()
                                            .child(panel),
                                    )
                                    .with_priority(2),
                                )
                            }),
                    )
            })
            // Compact resizable column header (MainCenter mode; synced with persisted `AppState` column widths)
            .when(!in_bottom_dock, |el| {
                el.child(
                    div()
                        .h(p.s(24.0))
                        .w_full()
                        .px(p.s(PANEL_PADDING_X_PX as f32))
                        .flex()
                        .items_center()
                        .gap(p.s(2.0))
                        .bg(rgb(t.island_bg))
                        .border_b_1()
                        .border_color(rgb(t.diff_gutter_border))
                        .text_size(p.font(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_muted))
                        .flex_shrink_0()
                        .child(div().flex_1().child(translate("commit_log.column.message")))
                        .when(self.commit_log_filter.show_author_col, |el| {
                            el.child(col_resize_grip("grip-col-author", LogColumn::Author, cx))
                                .child(
                                    div()
                                        .w(px(author_col_px))
                                        .pl(p.s(4.0))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(translate("commit_log.column.author")),
                                )
                        })
                        .when(self.commit_log_filter.show_date_col, |el| {
                            el.child(col_resize_grip("grip-col-date", LogColumn::Date, cx))
                                .child(
                                    div()
                                        .w(px(date_col_px))
                                        .pl(p.s(4.0))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(translate("commit_log.column.date")),
                                )
                        })
                        .when(self.commit_log_filter.show_hash_col, |el| {
                            el.child(col_resize_grip("grip-col-hash", LogColumn::Hash, cx))
                                .child(
                                    div()
                                        .w(px(hash_col_px))
                                        .pl(p.s(4.0))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(translate("commit_log.column.hash")),
                                )
                        }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(p.s(3.0))
                    .child(list_el),
            )
            // Floating IntelliJ IDEA Branch filter dropdown menu (Select..., Favorites, Local >, <remote>/... >)
            .when(self.commit_log_filter.branch_menu_open, |el| {
                let cur_branch = self
                    .shell
                    .status
                    .active_branch
                    .clone()
                    .unwrap_or_else(|| "master".to_string());
                let tracking_remote = self
                    .workbench
                    .branches
                    .iter()
                    .find(|b| b.is_remote && b.name.ends_with(&format!("/{cur_branch}")))
                    .map(|b| b.name.clone());
                let mut remote_groups: Vec<String> = self
                    .workbench
                    .branches
                    .iter()
                    .filter(|b| b.is_remote)
                    .filter_map(|b| b.name.split('/').next().map(ToOwned::to_owned))
                    .collect();
                remote_groups.sort();
                remote_groups.dedup();

                let cur_branch_for_row = cur_branch.clone();
                el.child(
                    deferred(
                        IntDropdown::menu_panel("log-branch-dropdown-menu", 216.0, p)
                            .absolute()
                            .top(p.s(36.0))
                            .left(p.s(branch_menu_left))
                            .w(p.s(216.0))
                            .occlude()
                            .on_click(|_, _, cx| cx.stop_propagation())
                        // Select...
                        .child(
                            div()
                                .id("opt-log-br-select")
                                .w_full()
                                .h(p.s(26.0))
                                .pl(p.s(26.0))
                                .pr(p.s(10.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter.branch_menu_open = false;
                                    this.commit_log_filter.branch_submenu = None;
                                    this.open_branch_filter_modal(cx);
                                }))
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(translate("commit_log.branch_select")),
                                ),
                        )
                        // Favorites section label
                        .child(
                            div()
                                .w_full()
                                .h(p.s(24.0))
                                .pl(p.s(26.0))
                                .pr(p.s(10.0))
                                .flex()
                                .items_center()
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_muted))
                                .child(translate("commit_log.branch_favorites")),
                        )
                        // ★ HEAD
                        .child(
                            div()
                                .id("opt-log-br-head")
                                .w_full()
                                .h(p.s(26.0))
                                .px(p.s(8.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .cursor_pointer()
                                .when(
                                    self.commit_log_filter.current_branch_only
                                        && self.commit_log_filter.branch_filter.is_none(),
                                    |s| s.bg(rgb(t.selected_active)),
                                )
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter.current_branch_only = true;
                                    this.commit_log_filter.branch_filter = None;
                                    this.commit_log_filter.multi_branch_filter.clear();
                                    this.commit_log_filter.branch_menu_open = false;
                                    this.commit_log_filter.branch_submenu = None;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(p.s(12.0))
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.ref_head_icon))
                                        .child("★"),
                                )
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .child("HEAD"),
                                ),
                        )
                        // ★ <active_branch>
                        .child(
                            div()
                                .id("opt-log-br-cur")
                                .w_full()
                                .h(p.s(26.0))
                                .px(p.s(8.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .cursor_pointer()
                                .when(
                                    self.commit_log_filter.branch_filter.as_deref()
                                        == Some(cur_branch_for_row.as_str()),
                                    |s| s.bg(rgb(t.selected_active)),
                                )
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter.current_branch_only = true;
                                    this.commit_log_filter.branch_filter = None;
                                    this.commit_log_filter.multi_branch_filter.clear();
                                    this.commit_log_filter.branch_menu_open = false;
                                    this.commit_log_filter.branch_submenu = None;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(p.s(12.0))
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.ref_head_icon))
                                        .child("★"),
                                )
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .truncate()
                                        .child(cur_branch_for_row),
                                ),
                        )
                        // ★ <origin>/<active_branch>
                        .when_some(tracking_remote, |menu, remote_ref| {
                            let r_select = remote_ref.clone();
                            let is_active = self.commit_log_filter.branch_filter.as_deref()
                                == Some(remote_ref.as_str());
                            menu.child(
                                div()
                                    .id("opt-log-br-tracking")
                                    .w_full()
                                    .h(p.s(26.0))
                                    .px(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .cursor_pointer()
                                    .when(is_active, |s| s.bg(rgb(t.selected_active)))
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_log_filter.branch_menu_open = false;
                                        this.commit_log_filter.branch_submenu = None;
                                        this.set_commit_log_branch_filter(
                                            Some(r_select.clone()),
                                            cx,
                                        );
                                    }))
                                    .child(
                                        div()
                                            .w(p.s(12.0))
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.ref_head_icon))
                                            .child("★"),
                                    )
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_primary))
                                            .truncate()
                                            .child(remote_ref),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .my(p.s(4.0))
                                .mx(p.s(6.0))
                                .h(px(1.0))
                                .bg(rgb(t.hairline_border)),
                        )
                        // Local >
                        .child(
                            div()
                                .id("opt-log-br-local-sub")
                                .w_full()
                                .h(p.s(26.0))
                                .pl(p.s(26.0))
                                .pr(p.s(8.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .when(self.commit_log_filter.branch_submenu.as_deref() == Some("local"), |s| {
                                    s.bg(rgb(t.selected_active))
                                })
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.commit_log_filter.branch_submenu.as_deref() == Some("local") {
                                        this.commit_log_filter.branch_submenu = None;
                                    } else {
                                        this.commit_log_filter.branch_submenu = Some("local".to_string());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(translate("branches.local")),
                                )
                                .child(p.icon(
                                    "icons/ui/chevron-right.svg",
                                    IconSize::Xs,
                                    t.text_muted,
                                )),
                        )
                        // Remote groups (`github/... >`, `origin/... >`)
                        .children(remote_groups.into_iter().enumerate().map(|(ri, rem)| {
                            let r_name = rem.clone();
                            let sub_open = self.commit_log_filter.branch_submenu.as_deref() == Some(rem.as_str());
                            div()
                                .id(SharedString::from(format!("opt-log-br-rem-{ri}")))
                                .w_full()
                                .h(p.s(26.0))
                                .pl(p.s(26.0))
                                .pr(p.s(8.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .when(sub_open, |s| s.bg(rgb(t.selected_active)))
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.commit_log_filter.branch_submenu.as_deref() == Some(r_name.as_str()) {
                                        this.commit_log_filter.branch_submenu = None;
                                    } else {
                                        this.commit_log_filter.branch_submenu = Some(r_name.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(format!("{rem}/...")),
                                )
                                .child(p.icon(
                                    "icons/ui/chevron-right.svg",
                                    IconSize::Xs,
                                    t.text_muted,
                                ))
                        }))
                        .child(
                            div()
                                .my(p.s(4.0))
                                .mx(p.s(6.0))
                                .h(px(1.0))
                                .bg(rgb(t.hairline_border)),
                        )
                        // All Branches reset
                        .child(
                            div()
                                .id("opt-log-br-all")
                                .w_full()
                                .h(p.s(26.0))
                                .pl(p.s(26.0))
                                .pr(p.s(10.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .when(
                                    !self.commit_log_filter.current_branch_only
                                        && self.commit_log_filter.branch_filter.is_none(),
                                    |s| s.bg(rgb(t.selected_active)),
                                )
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.commit_log_filter.current_branch_only = false;
                                    this.commit_log_filter.branch_filter = None;
                                    this.commit_log_filter.multi_branch_filter.clear();
                                    this.commit_log_filter.branch_menu_open = false;
                                    this.commit_log_filter.branch_submenu = None;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(translate("commit_log.filter_branch_all")),
                                ),
                        ),
                    )
                    .with_priority(2),
                )
                .when_some(self.commit_log_filter.branch_submenu.clone(), |el2, sub_group| {
                    let items: Vec<String> = if sub_group == "local" {
                        self.workbench
                            .branches
                            .iter()
                            .filter(|b| !b.is_remote)
                            .map(|b| b.name.clone())
                            .collect()
                    } else {
                        let prefix = format!("{sub_group}/");
                        self.workbench
                            .branches
                            .iter()
                            .filter(|b| b.is_remote && b.name.starts_with(&prefix))
                            .map(|b| b.name.clone())
                            .collect()
                    };
                    let sub_scroll_h = (items.len().max(1) as f32 * 28.0 + 4.0).min(248.0);
                    let submenu_w = 232.0_f32;
                    let submenu_left = if branch_menu_left + 218.0 + submenu_w <= log_avail_w - 8.0
                    {
                        branch_menu_left + 218.0
                    } else {
                        (branch_menu_left - submenu_w - 2.0).max(4.0)
                    };
                    el2.child(
                        deferred(
                            IntDropdown::menu_panel("log-branch-submenu", submenu_w, p)
                                .absolute()
                                .top(p.s(140.0))
                                .left(p.s(submenu_left))
                                .w(p.s(submenu_w))
                                .occlude()
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .id("log-branch-submenu-scroll")
                                        .w_full()
                                        .min_w_0()
                                        .h(p.s(sub_scroll_h))
                                        .flex()
                                        .flex_col()
                                        .children(items.into_iter().enumerate().map(|(bi, bname)| {
                                            let active = self.commit_log_filter.branch_filter.as_deref()
                                                == Some(bname.as_str());
                                            let select_name = bname.clone();
                                            div()
                                                .id(SharedString::from(format!(
                                                    "opt-log-br-sub-item-{bi}"
                                                )))
                                                .w_full()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .h(p.s(26.0))
                                                .px(p.s(10.0))
                                                .rounded(p.s(4.0))
                                                .flex()
                                                .items_center()
                                                .gap(p.s(6.0))
                                                .cursor_pointer()
                                                .when(active, |s| s.bg(rgb(t.selected_active)))
                                                .hover(move |s| {
                                                    if active {
                                                        s
                                                    } else {
                                                        s.bg(rgb(t.hover_surface))
                                                    }
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.commit_log_filter.branch_menu_open = false;
                                                    this.commit_log_filter.branch_submenu = None;
                                                    this.set_commit_log_branch_filter(
                                                        Some(select_name.clone()),
                                                        cx,
                                                    );
                                                }))
                                                .child(p.icon(
                                                    "icons/ui/branch.svg",
                                                    IconSize::Xs,
                                                    t.text_muted,
                                                ))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .whitespace_nowrap()
                                                        .text_size(p.font(12.0))
                                                        .text_color(rgb(t.text_primary))
                                                        .child(bname),
                                                )
                                        }))
                                        .overflow_y_scrollbar(),
                                ),
                        )
                        .with_priority(2),
                    )
                })
            });

        div()
            .id("commit-log-pane")
            .relative()
            .size_full()
            .flex()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                this.commit_log_filter.branch_menu_open = false;
                this.commit_log_filter.branch_submenu = None;
                this.commit_log_filter.author_menu_open = false;
                this.commit_log_filter.date_menu_open = false;
                this.commit_log_filter.presentation_menu_open = false;
                this.commit_log_filter.overflow_open = false;
                this.commit_log_filter.search_history_open = false;
                this.commit_log_filter.ref_overflow_oid = None;
                this.commit_log_filter.ref_overflow_pos = None;
                cx.notify();
            }))
            .when_some(bottom_branch_rail, |el, rail| el.child(rail))
            .child(log_column)
            .when(speed_active, |el| {
                el.child(
                    IntSpeedSearchBar::new(speed_query, matched_count, total_commits, p).on_clear(
                        cx.listener(|this, _, _, cx| {
                            this.shell.speed_search.clear();
                            cx.notify();
                        }),
                    ),
                )
            })
            .into_any_element()
    }

    /// Top-level viewport-clamped popover for `+N` Commit References so it is never clipped
    /// by the Commit Log island bounds.
    pub(crate) fn render_log_ref_overflow_overlay(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ref oid) = self.commit_log_filter.ref_overflow_oid else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let short_oid: String = oid.chars().take(7).collect();
        let active_branch = self.shell.status.active_branch.as_deref();
        let mut tags: Vec<RefTag> = self
            .workbench
            .branches
            .iter()
            .filter(|b| b.short_oid.starts_with(short_oid.as_str()))
            .map(|b| RefTag {
                name: b.name.clone(),
                kind: if active_branch == Some(b.name.as_str()) {
                    BranchPillKind::Head
                } else if b.is_remote {
                    BranchPillKind::Remote
                } else {
                    BranchPillKind::Local
                },
                worktree_folder: None,
            })
            .collect();
        for wt in &self.workbench.worktrees {
            if let Some(branch) = wt.branch.as_ref()
                && wt.head_oid.starts_with(short_oid.as_str())
                && !tags.iter().any(|r| r.name == *branch)
            {
                tags.push(RefTag {
                    name: branch.clone(),
                    kind: if active_branch == Some(branch.as_str()) {
                        BranchPillKind::Head
                    } else {
                        BranchPillKind::Local
                    },
                    worktree_folder: None,
                });
            }
        }
        let (mut ordered, overflow) = partition_ref_pills(tags, MAX_INLINE_REF_PILLS);
        ordered.extend(overflow);
        if ordered.is_empty() {
            return div().into_any_element();
        }

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).max(360.0);
        let vp_h = f32::from(vp.height).max(280.0);
        let pop_w = 296.0_f32;
        let est_h = (46.0 + ordered.len() as f32 * 28.0).min(260.0);
        let (left_px, top_px) = if let Some(pt) = self.commit_log_filter.ref_overflow_pos {
            let raw_x = f32::from(pt.x) - 24.0;
            let raw_y = f32::from(pt.y) + 14.0;
            let x = raw_x.clamp(12.0, (vp_w - pop_w - 12.0).max(12.0));
            let y = if raw_y + est_h > vp_h - 12.0 {
                (f32::from(pt.y) - est_h - 10.0).max(12.0)
            } else {
                raw_y.max(12.0)
            };
            (x, y)
        } else {
            let x = (vp_w * 0.35).clamp(12.0, (vp_w - pop_w - 12.0).max(12.0));
            (x, 120.0)
        };

        graft_ui_shell::components::IntPopoverBackdrop::new("log-ref-overflow-backdrop")
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.commit_log_filter.ref_overflow_oid = None;
                this.commit_log_filter.ref_overflow_pos = None;
                cx.notify();
            }))
            .child(
                IntDropdown::menu_panel("log-ref-overflow-popover", pop_w, p)
                    .absolute()
                    .top(px(top_px))
                    .left(px(left_px))
                    .w(px(pop_w))
                    .max_h(p.s(260.0))
                    .p(p.s(8.0))
                    .gap(p.s(4.0))
                    .child(
                        div()
                            .w_full()
                            .px(p.s(4.0))
                            .py(p.s(2.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.s(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(p.font(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_secondary))
                                    .child(format!(
                                        "{} ({short_oid})",
                                        translate("commit_log.refs_title")
                                    )),
                            )
                            .child(
                                IntIconButton::new(
                                    "btn-close-ref-popover",
                                    "icons/ui/close.svg",
                                    p,
                                )
                                .compact()
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_log_filter.ref_overflow_oid = None;
                                        this.commit_log_filter.ref_overflow_pos = None;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .id("log-ref-overflow-list")
                            .w_full()
                            .max_h(p.s(210.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .children(ordered.into_iter().enumerate().map(|(i, tag)| {
                                let bname = tag.name.clone();
                                IntListRow::new(format!("overflow-ref-row-{i}"), p)
                                    .height(24)
                                    .leading(IntBranchPill::new(tag.name, tag.kind, p))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_log_filter.ref_overflow_oid = None;
                                        this.commit_log_filter.ref_overflow_pos = None;
                                        this.action_click_branch(bname.clone(), cx);
                                    }))
                            }))
                            .overflow_scrollbar(),
                    ),
            )
            .into_any_element()
    }

    fn render_dag_graph_cell(
        layout: DagRowLayout,
        is_head: bool,
        p: &IntUiPalette,
    ) -> impl IntoElement {
        let t = p.tokens;
        let max_lane_x2 = layout
            .top_segments
            .iter()
            .chain(layout.bottom_segments.iter())
            .map(|s| usize::from(s.top_lane_x2.max(s.bottom_lane_x2)))
            .fold(usize::from(layout.lane) * 2, usize::max)
            .min((MAX_RENDER_LANES - 1) * 2);
        let max_lane = max_lane_x2.div_ceil(2);
        let lane_spacing = p.s_f32(LANE_SPACING_PX);
        let width_px = ((max_lane + 1) as f32 * lane_spacing) + p.s_f32(12.0);
        let pad_x = p.s_f32(8.0);

        div().w(px(width_px)).h_full().flex_shrink_0().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let max_x2 = (MAX_RENDER_LANES - 1) * 2;
                    let lane_x_half = |x2: usize| -> f32 {
                        f32::from(bounds.origin.x)
                            + pad_x
                            + (x2.min(max_x2) as f32 * 0.5) * lane_spacing
                    };
                    let top_y = f32::from(bounds.origin.y);
                    let mid_y = top_y + f32::from(bounds.size.height) * 0.5;
                    let bot_y = top_y + f32::from(bounds.size.height);
                    let stroke_w = px(2.0);

                    // Paint a collinear segment with 0.5px overshoot at the row seam so straight
                    // rails and diagonals join cleanly at any DPI scale.
                    let paint_segment = |window: &mut Window,
                                         x0: f32,
                                         y0: f32,
                                         x1: f32,
                                         y1: f32,
                                         extend_start: bool,
                                         extend_end: bool,
                                         color_idx: usize| {
                        let dx = x1 - x0;
                        let dy = y1 - y0;
                        let len = (dx * dx + dy * dy).sqrt().max(0.001);
                        let ux = dx / len;
                        let uy = dy / len;
                        let sx = if extend_start { x0 - ux * 0.5 } else { x0 };
                        let sy = if extend_start { y0 - uy * 0.5 } else { y0 };
                        let ex = if extend_end { x1 + ux * 0.5 } else { x1 };
                        let ey = if extend_end { y1 + uy * 0.5 } else { y1 };
                        let color = rgb(t.dag_lanes[color_idx % t.dag_lanes.len()]);
                        let mut path = PathBuilder::stroke(stroke_w);
                        path.move_to(point(px(sx), px(sy)));
                        path.line_to(point(px(ex), px(ey)));
                        if let Ok(built) = path.build() {
                            window.paint_path(built, color);
                        }
                    };

                    // 1. Top-half collinear rails & diagonals (`top_y -> mid_y`).
                    for seg in &layout.top_segments {
                        paint_segment(
                            window,
                            lane_x_half(usize::from(seg.top_lane_x2)),
                            top_y,
                            lane_x_half(usize::from(seg.bottom_lane_x2)),
                            mid_y,
                            true,
                            false,
                            usize::from(seg.color_index),
                        );
                    }

                    // 2. Bottom-half collinear rails & diagonals (`mid_y -> bot_y`).
                    for seg in &layout.bottom_segments {
                        let x0 = lane_x_half(usize::from(seg.top_lane_x2));
                        let x1 = lane_x_half(usize::from(seg.bottom_lane_x2));
                        paint_segment(
                            window,
                            x0,
                            mid_y,
                            x1,
                            bot_y,
                            false,
                            true,
                            usize::from(seg.color_index),
                        );
                    }

                    // 3. Commit node: IDEA concentric bull's-eye ring for HEAD, solid dot otherwise.
                    let node_x = px(lane_x_half(usize::from(layout.lane) * 2));
                    let node_color =
                        rgb(t.dag_lanes[usize::from(layout.color_index) % t.dag_lanes.len()]);
                    if is_head {
                        let outer_r = px(5.0);
                        let inner_bg_r = px(3.1);
                        let core_r = px(1.6);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(node_x - outer_r, px(mid_y) - outer_r),
                                    size(outer_r * 2.0, outer_r * 2.0),
                                ),
                                node_color,
                            )
                            .corner_radii(Corners::all(outer_r)),
                        );
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(node_x - inner_bg_r, px(mid_y) - inner_bg_r),
                                    size(inner_bg_r * 2.0, inner_bg_r * 2.0),
                                ),
                                rgb(t.island_bg),
                            )
                            .corner_radii(Corners::all(inner_bg_r)),
                        );
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(node_x - core_r, px(mid_y) - core_r),
                                    size(core_r * 2.0, core_r * 2.0),
                                ),
                                node_color,
                            )
                            .corner_radii(Corners::all(core_r)),
                        );
                    } else {
                        let radius = px(3.75);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(node_x - radius, px(mid_y) - radius),
                                    size(radius * 2.0, radius * 2.0),
                                ),
                                node_color,
                            )
                            .corner_radii(Corners::all(radius)),
                        );
                    }
                },
            )
            .size_full(),
        )
    }
}

/// Evaluate whether a commit matches the Git Log search query (literal, case-sensitive, or regex).
pub(crate) fn commit_matches_query(
    query: &str,
    use_regex: bool,
    case_sensitive: bool,
    compiled_regex: Option<&regex::Regex>,
    summary: &str,
    author: &str,
    oid: &str,
) -> bool {
    if query.is_empty() {
        return true;
    }
    if use_regex {
        return compiled_regex
            .is_some_and(|re| re.is_match(summary) || re.is_match(author) || re.is_match(oid));
    }
    if case_sensitive {
        summary.contains(query) || author.contains(query) || oid.contains(query)
    } else {
        speed_search_matches(query, summary)
            || speed_search_matches(query, author)
            || speed_search_matches(query, oid)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RefTag, format_idea_commit_time_with_offset, format_relative_time_with,
        partition_ref_pills, reachable_commit_oids,
    };
    use graft_git_core::dag::CommitNode;
    use graft_ui_shell::components::BranchPillKind;

    #[core::prelude::v1::test]
    fn formats_relative_commit_timestamps_cleanly() {
        let now = 1_700_000_000;
        let en = |ts| format_relative_time_with(ts, now, "now", "m", "h", "d", "mo", "y");
        assert_eq!(en(now), "now");
        assert_eq!(en(now - 60), "1m");
        assert_eq!(en(now - 7200), "2h");
        assert_eq!(en(now - 86_400 * 3), "3d");
        assert_eq!(en(0), "");
        let zh =
            |ts| format_relative_time_with(ts, now, "刚刚", "分钟", "小时", "天", "个月", "年");
        assert_eq!(zh(now), "刚刚");
        assert_eq!(zh(now - 7200), "2小时");
    }

    #[core::prelude::v1::test]
    fn formats_idea_commit_time_respecting_timezone_offset() {
        // 2024-01-15 00:30:00 UTC -> 2024-01-15 09:30 in UTC+9, 2024-01-14 19:30 in UTC-5
        let ts = 1_705_278_600_i64;
        let now = ts + 86_400 * 10;
        assert_eq!(
            format_idea_commit_time_with_offset(ts, now, 9 * 3600),
            "2024/1/15 9:30"
        );
        assert_eq!(
            format_idea_commit_time_with_offset(ts, now, -5 * 3600),
            "2024/1/14 19:30"
        );
    }

    #[core::prelude::v1::test]
    fn walks_reachable_commit_oids_for_branch_filter() {
        let c1 = CommitNode {
            oid: "aaaa1110000".into(),
            parents: vec![],
            author: "A".into(),
            timestamp: 1,
            summary: "init".into(),
        };
        let c2 = CommitNode {
            oid: "bbbb2220000".into(),
            parents: vec!["aaaa1110000".into()],
            author: "A".into(),
            timestamp: 2,
            summary: "main".into(),
        };
        let c3 = CommitNode {
            oid: "cccc3330000".into(),
            parents: vec!["aaaa1110000".into()],
            author: "B".into(),
            timestamp: 3,
            summary: "side".into(),
        };
        let commits = vec![c3, c2, c1];
        let reach = reachable_commit_oids(&commits, "bbbb222");
        assert!(reach.contains("bbbb2220000"));
        assert!(reach.contains("aaaa1110000"));
        assert!(!reach.contains("cccc3330000"));
    }

    #[core::prelude::v1::test]
    fn partitions_ref_pills_by_head_local_remote_priority_and_overflow() {
        let tags = vec![
            RefTag {
                name: "origin/main".into(),
                kind: BranchPillKind::Remote,
                worktree_folder: None,
            },
            RefTag {
                name: "feat/ui".into(),
                kind: BranchPillKind::Local,
                worktree_folder: None,
            },
            RefTag {
                name: "main".into(),
                kind: BranchPillKind::Head,
                worktree_folder: None,
            },
            RefTag {
                name: "release/1.0".into(),
                kind: BranchPillKind::Local,
                worktree_folder: None,
            },
        ];
        let (inline, overflow) = partition_ref_pills(tags, 2);
        assert_eq!(inline.len(), 2);
        assert_eq!(inline[0].name, "main");
        assert_eq!(inline[1].name, "feat/ui");
        assert_eq!(overflow.len(), 2);
        assert_eq!(overflow[0].name, "release/1.0");
        assert_eq!(overflow[1].name, "origin/main");
    }

    #[core::prelude::v1::test]
    fn matches_commit_queries_with_regex_and_case_flags() {
        let re = regex::RegexBuilder::new(r"^feat\((diff|ui)\):")
            .case_insensitive(true)
            .build()
            .unwrap();
        assert!(super::commit_matches_query(
            r"^feat\((diff|ui)\):",
            true,
            false,
            Some(&re),
            "Feat(UI): polish",
            "Ada",
            "41a4e9b"
        ));
        assert!(!super::commit_matches_query(
            r"^feat\((diff|ui)\):",
            true,
            false,
            Some(&re),
            "fix(git): bug",
            "Ada",
            "41a4e9b"
        ));
        // Invalid regex (None) safely returns false without panicking
        assert!(!super::commit_matches_query(
            "[unclosed",
            true,
            false,
            None,
            "feat: ok",
            "Ada",
            "41a4e9b"
        ));
        // Date filter cutoffs
        assert_eq!(
            crate::workbench::CommitDateFilter::All.cutoff_timestamp(10_000_000),
            None
        );
        assert_eq!(
            crate::workbench::CommitDateFilter::Last24Hours.cutoff_timestamp(10_000_000),
            Some(10_000_000 - 86_400)
        );
    }

    #[core::prelude::v1::test]
    fn commit_log_pagination_helpers_avoid_scroll_bounce_and_truncation() {
        assert_eq!(super::commit_log_virtual_row_count(0, true), 0);
        assert_eq!(super::commit_log_virtual_row_count(0, false), 0);
        assert_eq!(super::commit_log_virtual_row_count(500, false), 500);
        assert_eq!(super::commit_log_virtual_row_count(500, true), 501);

        assert_eq!(crate::workbench::commit_log_reload_limit(0, 1_000), 1_000);
        assert_eq!(crate::workbench::commit_log_reload_limit(420, 1_000), 1_000);
        assert_eq!(
            crate::workbench::commit_log_reload_limit(2_500, 1_000),
            2_500
        );

        // Seamless auto-prefetch triggers well ahead of the bottom (within COMMIT_LOG_PREFETCH_ROWS).
        assert!(super::should_prefetch_more_commits(
            260, 310, 500, 500, true, false, 0
        ));
        // Does NOT trigger while still far above the prefetch threshold.
        assert!(!super::should_prefetch_more_commits(
            200, 250, 500, 500, true, false, 0
        ));
        assert!(super::should_prefetch_more_commits(
            420, 470, 500, 500, true, false, 0
        ));
        // Does NOT trigger when user hasn't scrolled (prevents runaway fetching on strict filters).
        assert!(!super::should_prefetch_more_commits(
            0, 3, 3, 500, true, false, 0
        ));
        // Does NOT re-trigger at the same watermark (prevents duplicate loads / scroll bounce).
        assert!(!super::should_prefetch_more_commits(
            420, 470, 500, 500, true, false, 500
        ));
        // Triggers again once the next page arrives and `loaded_commits` advances past watermark.
        assert!(super::should_prefetch_more_commits(
            920, 970, 1000, 1000, true, false, 500
        ));
        // Does NOT trigger while already loading or when no more commits exist.
        assert!(!super::should_prefetch_more_commits(
            420, 470, 500, 500, true, true, 0
        ));
        assert!(!super::should_prefetch_more_commits(
            420, 470, 500, 500, false, false, 0
        ));
    }

    #[core::prelude::v1::test]
    fn filter_toolbar_avail_width_handles_ui_scale_and_compact_ref_abbreviation() {
        // 1600px window with 260px left dock, 400px right dock, 16px UI font (~1.23x scale):
        // true center width = 1600 - 104*1.23 - 260 - 400 = 812px => ~660 logical units,
        // which easily fits Paths inline (>= 580.0) instead of hiding it behind `>`.
        let avail =
            super::compute_log_filter_avail_logical_w(1600.0, 16.0 / 13.0, 260.0, 400.0, false);
        assert!((640.0..=680.0).contains(&avail), "unexpected avail={avail}");

        // Short refs remain intact; deep slash-separated refs abbreviate like IDEA (`../leaf`).
        assert_eq!(
            super::abbreviate_compact_ref_name("origin/master"),
            "origin/master"
        );
        assert_eq!(
            super::abbreviate_compact_ref_name("feature/AI1-5836-search-cleanup"),
            "../AI1-5836-search-cleanup"
        );
        assert_eq!(
            super::abbreviate_compact_ref_name("origin/fix/DEV-147177-noimage"),
            "../DEV-147177-noimage"
        );
    }
}
