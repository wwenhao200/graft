// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::changes::split_file_dir_name;
use crate::workbench::{
    DiffContent, DiffSource, DiffStagedScope, DiffViewMode, GraftWindow, diff_pane_id_for,
};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::{
    DEFAULT_LINE_DISPLAY_CHARS, DIFF_WORD_SPAN_MAX_LINE_BYTES, DiffHunk, DiffLineKind,
    build_side_by_side_rows,
};
use graft_i18n::translate;
use graft_ui_shell::components::{
    IconSize, IntBanner, IntBannerKind, IntButton, IntButtonVariant, IntDropdown,
    IntDropdownOption, IntIconButton, IntListRow, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{
    CONTROL_GAP_PX, PANEL_HEADER_HEIGHT_PX, PANEL_PADDING_X_PX, PANEL_TOOLBAR_HEIGHT_PX,
    TOOLBAR_ICON_GAP_PX,
};
mod commit_tree;
mod continuous;
mod side_by_side;
mod syntax;
mod unified;

pub(crate) use commit_tree::{
    CommitFileTreeRow, build_commit_file_tree, collect_commit_file_dir_keys, commit_change_color,
    flatten_commit_file_tree, split_commit_body_and_trailers,
};
use commit_tree::{
    build_commit_file_module_tree, collect_commit_file_dir_keys_prefixed, commit_change_code,
};
pub(crate) use continuous::MultiFileDiffState;
#[cfg(test)]
use side_by_side::compute_sbs_divider_bands;
use side_by_side::{SbsChangeKind, classify_sbs_row};
pub(crate) use syntax::{
    DiffSyntaxCache, build_diff_syntax_cache, cached_diff_code_line, clear_diff_shaped_line_cache,
    highlight_text_lines, limn_highlighter_factory, resolve_captures_style,
};
#[cfg(test)]
use syntax::{compose_line_highlights, format_blame_gutter, visualize_whitespace_with_ranges};

const MAX_DIFF_LINES: usize = 2_000;
const DIFF_LINE_HEIGHT_PX: f32 = 20.0;
const DIFF_DIVIDER_WIDTH_PX: f32 = 4.0;
const DIFF_OVERVIEW_WIDTH_PX: f32 = 10.0;

pub(crate) fn format_byte_size_short(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiffStats {
    pub added: usize,
    pub deleted: usize,
}

/// Precomputed per-hunk Side-by-Side rows and sparse word-level inline diff spans so `render()`
/// never re-runs alignment or word diffing on hover/scroll/selection frames.
///
/// Only modified rows (`Removed` paired with `Added`) are stored in `sbs_word_spans`, avoiding
/// empty `(Vec, Vec)` allocations for unchanged lines in large files.
#[derive(Debug, Clone)]
pub(crate) struct DiffPrecomputedHunk {
    pub sbs_rows: Vec<graft_diff_engine::SideBySideRow>,
    pub sbs_word_spans: std::collections::HashMap<
        usize,
        (
            Vec<graft_diff_engine::InlineSpan>,
            Vec<graft_diff_engine::InlineSpan>,
        ),
    >,
    pub old_word_map: std::collections::HashMap<usize, usize>,
    pub new_word_map: std::collections::HashMap<usize, usize>,
    /// Sparse mapping from `sbs_rows` index -> `(removed_hunk_line_idx, added_hunk_line_idx)`
    /// for per-line stage/unstage/revert without re-scanning `hunk.lines` during render.
    pub row_hunk_line_indices: std::collections::HashMap<usize, (Option<usize>, Option<usize>)>,
}

impl DiffPrecomputedHunk {
    #[inline]
    pub(crate) fn row_word_spans(
        &self,
        row_idx: usize,
    ) -> Option<&(
        Vec<graft_diff_engine::InlineSpan>,
        Vec<graft_diff_engine::InlineSpan>,
    )> {
        self.sbs_word_spans.get(&row_idx)
    }

    #[inline]
    pub(crate) fn row_line_indices(
        &self,
        row_idx: usize,
    ) -> Option<(Option<usize>, Option<usize>)> {
        self.row_hunk_line_indices.get(&row_idx).copied()
    }

    #[inline]
    pub(crate) fn old_word_spans(&self, line_no: usize) -> &[graft_diff_engine::InlineSpan] {
        self.old_word_map
            .get(&line_no)
            .and_then(|idx| self.sbs_word_spans.get(idx))
            .map(|(old, _)| old.as_slice())
            .unwrap_or(&[])
    }

    #[inline]
    pub(crate) fn new_word_spans(&self, line_no: usize) -> &[graft_diff_engine::InlineSpan] {
        self.new_word_map
            .get(&line_no)
            .and_then(|idx| self.sbs_word_spans.get(idx))
            .map(|(_, new)| new.as_slice())
            .unwrap_or(&[])
    }
}

/// Shared immutable render cache built once per diff update (off the UI thread when async).
#[derive(Debug, Clone)]
pub(crate) struct DiffRenderCache {
    pub hunks: Vec<DiffPrecomputedHunk>,
    pub max_left_chars: usize,
    pub max_right_chars: usize,
}

impl DiffRenderCache {
    pub(crate) fn from_hunks(hunks: &[DiffHunk]) -> Self {
        let mut out_hunks = Vec::with_capacity(hunks.len());
        let mut max_left_chars = 0usize;
        let mut max_right_chars = 0usize;
        let mut total_rows = 0usize;

        for hunk in hunks.iter() {
            if total_rows >= MAX_DIFF_LINES {
                break;
            }
            let mut sbs_rows = build_side_by_side_rows(hunk);
            let remaining = MAX_DIFF_LINES.saturating_sub(total_rows);
            sbs_rows.truncate(remaining);
            sbs_rows.shrink_to_fit();
            total_rows += sbs_rows.len();

            let mut sbs_word_spans = std::collections::HashMap::new();
            let mut old_word_map = std::collections::HashMap::new();
            let mut new_word_map = std::collections::HashMap::new();
            let mut old_ln_to_idx = std::collections::HashMap::new();
            let mut new_ln_to_idx = std::collections::HashMap::new();
            {
                let mut o_ln = hunk.old_start;
                let mut n_ln = hunk.new_start;
                for (l_idx, (kind, _)) in hunk.lines.iter().enumerate() {
                    match kind {
                        DiffLineKind::Removed => {
                            old_ln_to_idx.insert(o_ln, l_idx);
                            o_ln += 1;
                        }
                        DiffLineKind::Added => {
                            new_ln_to_idx.insert(n_ln, l_idx);
                            n_ln += 1;
                        }
                        DiffLineKind::Context => {
                            o_ln += 1;
                            n_ln += 1;
                        }
                        DiffLineKind::Padding => {}
                    }
                }
            }
            let mut row_hunk_line_indices = std::collections::HashMap::new();

            for (row_idx, r) in sbs_rows.iter().enumerate() {
                let max_cap = DEFAULT_LINE_DISPLAY_CHARS + 24;
                max_left_chars = max_left_chars.max(r.left_text.chars().count().min(max_cap));
                max_right_chars = max_right_chars.max(r.right_text.chars().count().min(max_cap));
                let removed_idx = (r.left_kind == DiffLineKind::Removed)
                    .then_some(r.left_line_no)
                    .flatten()
                    .and_then(|ln| old_ln_to_idx.get(&ln).copied());
                let added_idx = (r.right_kind == DiffLineKind::Added)
                    .then_some(r.right_line_no)
                    .flatten()
                    .and_then(|ln| new_ln_to_idx.get(&ln).copied());
                if removed_idx.is_some() || added_idx.is_some() {
                    row_hunk_line_indices.insert(row_idx, (removed_idx, added_idx));
                }
                if r.left_kind == DiffLineKind::Removed
                    && r.right_kind == DiffLineKind::Added
                    && r.left_text.len() <= DIFF_WORD_SPAN_MAX_LINE_BYTES
                    && r.right_text.len() <= DIFF_WORD_SPAN_MAX_LINE_BYTES
                {
                    let (ow, nw) =
                        graft_diff_engine::compute_inline_diff_spans(&r.left_text, &r.right_text);
                    if !ow.is_empty() || !nw.is_empty() {
                        if let Some(lno) = r.left_line_no {
                            old_word_map.insert(lno, row_idx);
                        }
                        if let Some(rno) = r.right_line_no {
                            new_word_map.insert(rno, row_idx);
                        }
                        sbs_word_spans.insert(row_idx, (ow, nw));
                    }
                }
            }
            sbs_word_spans.shrink_to_fit();
            old_word_map.shrink_to_fit();
            new_word_map.shrink_to_fit();
            row_hunk_line_indices.shrink_to_fit();

            out_hunks.push(DiffPrecomputedHunk {
                sbs_rows,
                sbs_word_spans,
                old_word_map,
                new_word_map,
                row_hunk_line_indices,
            });
        }

        Self {
            hunks: out_hunks,
            max_left_chars,
            max_right_chars,
        }
    }
}

/// Clamp the Side-by-Side Diff left pane ratio to a safe `[0.18, 0.82]` range.
pub(crate) fn clamp_diff_split_ratio(ratio: f32) -> f32 {
    ratio.clamp(0.18, 0.82)
}

pub(crate) const COMMIT_DETAILS_MIN_HEIGHT_PX: f32 = 84.0;
pub(crate) const COMMIT_DETAILS_MAX_HEIGHT_PX: f32 = 560.0;
/// Minimum logical space reserved above the Commit Description pane (toolbar + splitter + files list).
pub(crate) const COMMIT_DETAILS_TOP_RESERVE_PX: f32 = 108.0;

/// Clamp the right-dock Commit Description pane logical height so it never overflows
/// the panel or collapses the Changed Files pane above it.
pub(crate) fn clamp_commit_details_height(
    height_px: f32,
    avail_panel_h_logical: Option<f32>,
) -> f32 {
    let max_h = match avail_panel_h_logical {
        Some(avail) => (avail - COMMIT_DETAILS_TOP_RESERVE_PX)
            .clamp(COMMIT_DETAILS_MIN_HEIGHT_PX, COMMIT_DETAILS_MAX_HEIGHT_PX),
        None => COMMIT_DETAILS_MAX_HEIGHT_PX,
    };
    height_px.clamp(COMMIT_DETAILS_MIN_HEIGHT_PX, max_h)
}

/// Apply proportional flex sizing (`flex_grow: ratio, flex_shrink: 1, flex_basis: 0`) to a div.
fn with_split_flex(mut el: Div, ratio: f32) -> Div {
    let style = el.style();
    style.flex_grow = Some(ratio);
    style.flex_shrink = Some(1.0);
    style.flex_basis = Some(px(0.0).into());
    el
}

#[derive(Debug, Clone)]
struct OverviewMarker {
    start_frac: f32,
    end_frac: f32,
    color: u32,
}

pub(crate) fn compute_diff_stats(hunks: &[DiffHunk]) -> DiffStats {
    let mut added = 0;
    let mut deleted = 0;
    for h in hunks {
        for (k, _) in &h.lines {
            match k {
                DiffLineKind::Added => added += 1,
                DiffLineKind::Removed => deleted += 1,
                _ => {}
            }
        }
    }
    DiffStats { added, deleted }
}

#[cfg(test)]
pub(crate) fn author_monogram(author: &str) -> String {
    let parts: Vec<&str> = author
        .split_whitespace()
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        let a = parts[0].chars().next().unwrap_or('?');
        let b = parts[parts.len() - 1].chars().next().unwrap_or('?');
        format!("{a}{b}").to_uppercase()
    } else {
        let mut chars = author.chars().filter(|c| c.is_alphanumeric());
        let a = chars.next().unwrap_or('?');
        let b = chars.next().unwrap_or(' ');
        format!("{a}{b}").trim().to_uppercase()
    }
}

fn compute_overview_markers(
    hunks: &[DiffHunk],
    render_cache: Option<&DiffRenderCache>,
    p: &IntUiPalette,
) -> Vec<OverviewMarker> {
    let t = p.tokens;
    let mut total_rows = 0usize;
    let mut emitted_code_rows = 0usize;
    let mut prev_old_end = 1usize;
    let mut spans: Vec<(usize, usize, u32)> = Vec::new();

    for (hunk_idx, hunk) in hunks.iter().enumerate() {
        if emitted_code_rows >= MAX_DIFF_LINES {
            break;
        }
        let skipped = hunk.old_start.saturating_sub(prev_old_end);
        if hunk_idx > 0 || skipped > 0 {
            total_rows += 1;
        }
        prev_old_end = hunk.old_start + hunk.old_count;

        let fallback_rows;
        let rows: &[graft_diff_engine::SideBySideRow] =
            if let Some(pre) = render_cache.and_then(|c| c.hunks.get(hunk_idx)) {
                &pre.sbs_rows
            } else {
                let mut r = build_side_by_side_rows(hunk);
                r.truncate(MAX_DIFF_LINES.saturating_sub(emitted_code_rows));
                fallback_rows = r;
                &fallback_rows
            };
        emitted_code_rows += rows.len();

        let base = total_rows;
        let mut i = 0;
        while i < rows.len() {
            let Some(kind) = classify_sbs_row(&rows[i]) else {
                i += 1;
                continue;
            };
            let start = i;
            while i < rows.len() && classify_sbs_row(&rows[i]) == Some(kind) {
                i += 1;
            }
            let col = match kind {
                SbsChangeKind::Modified => t.diff_mod_gutter,
                SbsChangeKind::Inserted => t.diff_add_gutter,
                SbsChangeKind::Deleted => t.diff_del_gutter,
            };
            spans.push((base + start, base + i, col));
        }
        total_rows += rows.len();
    }

    let denom = total_rows.max(1) as f32;
    spans
        .into_iter()
        .map(|(s, e, color)| OverviewMarker {
            start_frac: (s as f32) / denom,
            end_frac: (e as f32) / denom,
            color,
        })
        .collect()
}

/// Click-through IntelliJ IDEA overview markers painted directly inside the right
/// vertical scrollbar track (unified single track, zero double-border seam).
fn render_overview_stripe(markers: Vec<OverviewMarker>) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(2.0))
        .w(px(DIFF_OVERVIEW_WIDTH_PX))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let h = f32::from(bounds.size.height);
                    if h <= 8.0 {
                        return;
                    }
                    let pad = 4.0f32;
                    let usable = (h - pad * 2.0).max(1.0);
                    for m in &markers {
                        let y0 = (pad + m.start_frac * usable).min(h - pad - 3.0);
                        let raw_h = ((m.end_frac - m.start_frac) * usable).max(3.0);
                        let mh = raw_h.min((h - pad - y0).max(3.0));
                        let rect = Bounds {
                            origin: point(bounds.origin.x + px(1.0), bounds.origin.y + px(y0)),
                            size: size(px(DIFF_OVERVIEW_WIDTH_PX - 2.0), px(mh)),
                        };
                        let mut col: Hsla = rgb(m.color).into();
                        col.a = 0.85;
                        window.paint_quad(fill(rect, col));
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn revision_labels(
    source: &DiffSource,
    commit_oid: Option<&str>,
    parent_oid: Option<&str>,
    override_labels: Option<&(String, String)>,
) -> (String, String) {
    if let Some((left, right)) = override_labels {
        return (left.clone(), right.clone());
    }
    match source {
        DiffSource::WorkingFile {
            scope: DiffStagedScope::Unstaged,
            ..
        } => (translate("diff.rev_index"), translate("diff.rev_local")),
        DiffSource::WorkingFile {
            scope: DiffStagedScope::Staged,
            ..
        } => (translate("diff.rev_head"), translate("diff.rev_staged")),
        DiffSource::CommitFile { .. } => {
            let left_short: String = parent_oid.unwrap_or_default().chars().take(8).collect();
            let right_short: String = commit_oid.unwrap_or_default().chars().take(8).collect();
            let left = if left_short.is_empty() {
                translate("diff.rev_parent")
            } else {
                left_short
            };
            let right = if right_short.is_empty() {
                translate("diff.rev_commit")
            } else {
                right_short
            };
            (left, right)
        }
        DiffSource::None => (String::new(), String::new()),
    }
}

/// Independent GPUI entity isolating Diff Viewer rendering from the rest of `GraftWindow`.
///
/// Pane-local interactions (view options, whitespace/wrap/syntax/blame toggles, scope dropdown,
/// inline right-pane editing) notify only this entity via `GraftWindow::notify_diff_viewer`,
/// leaving unrelated panels and chrome untouched.
pub(crate) struct DiffViewerPane {
    host: WeakEntity<GraftWindow>,
    show_commit_details: bool,
    detached_scroll_handle: Option<ScrollHandle>,
    /// Per-pane measured logical widths (px) of the left and right Side-by-Side code viewports
    /// so Main Window and `DetachedDiffWindow` never ping-pong `window.refresh()`.
    code_viewport_widths: (
        std::rc::Rc<std::cell::Cell<f32>>,
        std::rc::Rc<std::cell::Cell<f32>>,
    ),
    _host_sub: Subscription,
}

impl DiffViewerPane {
    pub(crate) fn new(
        host: Entity<GraftWindow>,
        show_commit_details: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let host_sub = cx.observe(&host, |_, _, cx| cx.notify());
        Self {
            host: host.downgrade(),
            show_commit_details,
            detached_scroll_handle: None,
            code_viewport_widths: (
                std::rc::Rc::new(std::cell::Cell::new(0.0)),
                std::rc::Rc::new(std::cell::Cell::new(0.0)),
            ),
            _host_sub: host_sub,
        }
    }

    /// Dedicated instance for `DetachedDiffWindow` with its own `ScrollHandle` so
    /// vertical scrolling never collides with the main window's diff scroll container.
    pub(crate) fn new_detached(host: Entity<GraftWindow>, cx: &mut Context<Self>) -> Self {
        let host_sub = cx.observe(&host, |_, _, cx| cx.notify());
        Self {
            host: host.downgrade(),
            show_commit_details: false,
            detached_scroll_handle: Some(ScrollHandle::new()),
            code_viewport_widths: (
                std::rc::Rc::new(std::cell::Cell::new(0.0)),
                std::rc::Rc::new(std::cell::Cell::new(0.0)),
            ),
            _host_sub: host_sub,
        }
    }
}

impl Render for DiffViewerPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = std::time::Instant::now();
        let Some(host) = self.host.upgrade() else {
            return div().size_full().into_any_element();
        };
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let show_commit_details = self.show_commit_details;
        let detached_scroll = self.detached_scroll_handle.clone();
        let pane_widths = (
            self.code_viewport_widths.0.clone(),
            self.code_viewport_widths.1.clone(),
        );
        let (content, detail) = host.update(cx, |host, host_cx| {
            let hunks = match &host.diff_data.content {
                crate::workbench::DiffContent::Hunks(h) => h.len(),
                _ => 0,
            };
            let detail = format!("hunks={hunks} detached={}", detached_scroll.is_some());
            (
                host.render_diff_pane_inner(
                    &p,
                    show_commit_details,
                    detached_scroll.as_ref(),
                    &pane_widths,
                    host_cx,
                ),
                detail,
            )
        });
        div()
            .relative()
            .size_full()
            .child(content)
            .child(crate::workbench::frame_paint_probe(
                "diff_viewer",
                render_started,
                Some(detail),
                false,
            ))
            .into_any_element()
    }
}

impl GraftWindow {
    /// IntelliJ IDEA right-dock Commit Inspector: toolbar + Changed Files tree (top)
    /// + draggable horizontal splitter + scrollable Commit Description without avatar (bottom).
    pub(crate) fn render_commit_details_only_pane(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = diff_pane_id_for(self.shell.git_log_placement);
        let pane_active = self.shell.active_pane == pane_id;

        let Some(details) = self.commit_selection.details.as_ref() else {
            return div()
                .id("right-commit-details-pane")
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(p.s(8.0))
                .px(p.s(16.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shell.set_active_pane(pane_id);
                    cx.notify();
                }))
                .child(p.icon("icons/ui/diff.svg", IconSize::Lg, t.text_muted))
                .child(
                    div()
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_muted))
                        .child(translate("diff.empty_hint")),
                )
                .into_any_element();
        };

        let commit_oid = details.oid.clone();
        let short_oid: String = details.oid.chars().take(7).collect();
        let is_merge_details = details.parents.len() >= 2 && !details.merge_parents.is_empty();
        let group_by_module = self.commit_details_ui.files_group_by_module;
        let all_dir_keys: Vec<String> = if is_merge_details {
            let mut keys = Vec::new();
            if !details.merge_conflicts.is_empty() {
                keys.push("__merge_conflicts".to_string());
                keys.extend(collect_commit_file_dir_keys_prefixed(
                    &details.merge_conflicts,
                    "__merge_conflicts",
                    group_by_module,
                ));
            }
            for (p_idx, parent) in details.merge_parents.iter().enumerate() {
                let section_key = format!("__merge_parent_{p_idx}");
                keys.push(section_key.clone());
                keys.extend(collect_commit_file_dir_keys_prefixed(
                    &parent.files,
                    &section_key,
                    group_by_module,
                ));
            }
            keys
        } else {
            collect_commit_file_dir_keys_prefixed(&details.files, "", group_by_module)
        };
        let (default_file_for_diff, default_parent_for_diff) =
            if let Some(selected) = self.commit_selection.selected_file.clone() {
                let parent = self
                    .commit_selection
                    .selected_parent_oid
                    .clone()
                    .or_else(|| details.parents.first().cloned());
                (Some(selected), parent)
            } else if is_merge_details {
                if let Some((path, parent_oid)) = details.merge_parents.iter().find_map(|mp| {
                    mp.files
                        .first()
                        .map(|f| (f.path.clone(), mp.parent_oid.clone()))
                }) {
                    (Some(path), Some(parent_oid))
                } else {
                    (None, details.parents.first().cloned())
                }
            } else {
                (
                    details.files.first().map(|f| f.path.clone()),
                    details.parents.first().cloned(),
                )
            };

        // Top IDEA toolbar: Show Diff | Rollback | History | View Options ... Expand All | Collapse All
        let oid_for_show_diff = commit_oid.clone();
        // View Options floating dropdown matching IntelliJ IDEA (Group By / Layout)
        let view_options_popup = self.commit_details_ui.view_menu_open.then(|| {
            let group_dir = self.commit_details_ui.files_group_by_dir;
            let group_mod = self.commit_details_ui.files_group_by_module;
            let show_desc = self.commit_details_ui.show_description;
            let show_preview = self.commit_details_ui.show_diff_preview;

            IntDropdown::menu_panel("commit-view-options-popover", 212.0, p)
                .w(p.s(212.0))
                .child(
                    div()
                        .px(p.s(10.0))
                        .py(p.s(3.0))
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.text_muted))
                        .child("Group By"),
                )
                .child(Self::render_view_option_row(
                    "opt-commit-group-dir",
                    "Directory",
                    Some("Ctrl+Alt+P"),
                    group_dir,
                    p,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.commit_details_ui.files_group_by_dir =
                            !this.commit_details_ui.files_group_by_dir;
                        this.commit_details_ui.view_menu_open = false;
                        cx.notify();
                    }),
                ))
                .child(Self::render_view_option_row(
                    "opt-commit-group-module",
                    "Module",
                    Some("Ctrl+Alt+M"),
                    group_mod,
                    p,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.commit_details_ui.files_group_by_module =
                            !this.commit_details_ui.files_group_by_module;
                        this.commit_details_ui.view_menu_open = false;
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .my(p.s(4.0))
                        .mx(p.s(6.0))
                        .h(px(1.0))
                        .bg(rgb(t.hairline_border)),
                )
                .child(
                    div()
                        .px(p.s(10.0))
                        .py(p.s(3.0))
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.text_muted))
                        .child("Layout"),
                )
                .child(Self::render_view_option_row(
                    "opt-commit-show-details",
                    "Show Details",
                    None,
                    show_desc,
                    p,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.commit_details_ui.show_description =
                            !this.commit_details_ui.show_description;
                        this.commit_details_ui.view_menu_open = false;
                        cx.notify();
                    }),
                ))
                .child(Self::render_view_option_row(
                    "opt-commit-show-diff-preview",
                    "Show Diff Preview",
                    None,
                    show_preview,
                    p,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.commit_details_ui.show_diff_preview =
                            !this.commit_details_ui.show_diff_preview;
                        this.commit_details_ui.view_menu_open = false;
                        cx.notify();
                    }),
                ))
        });

        let toolbar = div()
            .h(p.s(graft_ui_shell::PANEL_HEADER_HEIGHT_PX as f32))
            .w_full()
            .px(p.s(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(4.0))
            .border_b_1()
            .border_color(rgb(t.island_border))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(TOOLBAR_ICON_GAP_PX as f32))
                    .child(
                        IntIconButton::new("btn-commit-show-diff", "icons/ui/diff.svg", p)
                            .compact()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(path) = default_file_for_diff.clone() {
                                    this.select_commit_file_against_parent(
                                        oid_for_show_diff.clone(),
                                        default_parent_for_diff.clone(),
                                        path.clone(),
                                        cx,
                                    );
                                    this.open_commit_diff_tab_against_parent(
                                        oid_for_show_diff.clone(),
                                        default_parent_for_diff.clone(),
                                        path,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-commit-revert-file", "icons/ui/rollback.svg", p)
                            .compact()
                            .disabled(self.commit_selection.selected_file.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let (Some(oid), Some(path)) = (
                                    this.commit_selection.selected_oid.clone(),
                                    this.commit_selection.selected_file.clone(),
                                ) {
                                    this.action_revert_commit_file(oid, path, cx);
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-commit-file-history", "icons/ui/history.svg", p)
                            .compact()
                            .disabled(self.commit_selection.selected_file.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(path) = this.commit_selection.selected_file.clone() {
                                    this.set_commit_log_path_filter(Some(path.clone()), cx);
                                    this.center_tabs.active = crate::workbench::CenterTab::GitLog;
                                    this.show_balloon_toast(
                                        IntBannerKind::Info,
                                        "File History",
                                        Some(format!("Filtered Git Log by {path}")),
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                IntIconButton::new(
                                    "btn-commit-view-options",
                                    "icons/ui/settings.svg",
                                    p,
                                )
                                .compact()
                                .has_dropdown()
                                .active(self.commit_details_ui.view_menu_open)
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_details_ui.view_menu_open =
                                            !this.commit_details_ui.view_menu_open;
                                        cx.notify();
                                    },
                                )),
                            )
                            .when_some(view_options_popup, |el, popup| {
                                el.child(
                                    deferred(
                                        div()
                                            .absolute()
                                            .top(p.s(26.0))
                                            .left_0()
                                            .occlude()
                                            .child(popup),
                                    )
                                    .with_priority(3),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(TOOLBAR_ICON_GAP_PX as f32))
                    .child(
                        IntIconButton::new("btn-commit-expand-all", "icons/ui/expand-all.svg", p)
                            .compact()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.commit_details_ui.collapsed_file_dirs.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        IntIconButton::new(
                            "btn-commit-collapse-all",
                            "icons/ui/collapse-all.svg",
                            p,
                        )
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.commit_details_ui.collapsed_file_dirs =
                                all_dir_keys.iter().cloned().collect();
                            cx.notify();
                        })),
                    ),
            );

        // Upper pane: Merge commit parent sections (IntelliJ IDEA parity) OR regular Changed Files tree/flat list
        let group_as_tree = self.commit_details_ui.files_group_by_dir
            || self.commit_details_ui.files_group_by_module;
        let files_scroll = if is_merge_details {
            let mut section_items: Vec<AnyElement> = Vec::new();
            let active_parent_oid = self
                .commit_selection
                .selected_parent_oid
                .as_deref()
                .or_else(|| details.parents.first().map(String::as_str));

            // 1. Top conflict status row (`No merged conflicts` or collapsible `Merged conflicts (N)`)
            if details.merge_conflicts.is_empty() {
                section_items.push(
                    div()
                        .id("merge-no-conflicts-row")
                        .w_full()
                        .h(p.s(22.0))
                        .pl(p.s(22.0))
                        .pr(p.s(8.0))
                        .flex()
                        .items_center()
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_muted))
                        .child(translate("commit_details.no_merged_conflicts"))
                        .into_any_element(),
                );
            } else {
                let conflicts_key = "__merge_conflicts".to_string();
                let conflicts_expanded = !self
                    .commit_details_ui
                    .collapsed_file_dirs
                    .contains(&conflicts_key);
                let toggle_key = conflicts_key.clone();
                let conflict_count = details.merge_conflicts.len();
                section_items.push(
                    div()
                        .id("merge-conflicts-header")
                        .w_full()
                        .h(p.s(22.0))
                        .pl(p.s(6.0))
                        .pr(p.s(8.0))
                        .rounded(p.s(4.0))
                        .flex()
                        .items_center()
                        .gap(p.s(5.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shell.set_active_pane(pane_id);
                            if !this
                                .commit_details_ui
                                .collapsed_file_dirs
                                .remove(&toggle_key)
                            {
                                this.commit_details_ui
                                    .collapsed_file_dirs
                                    .insert(toggle_key.clone());
                            }
                            cx.notify();
                        }))
                        .child(p.icon(
                            if conflicts_expanded {
                                "icons/ui/chevron-down.svg"
                            } else {
                                "icons/ui/chevron-right.svg"
                            },
                            IconSize::Xs,
                            t.text_muted,
                        ))
                        .child(
                            div()
                                .text_size(p.font(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(t.git_conflict))
                                .child(format!(
                                    "{} ({conflict_count})",
                                    translate("commit_details.merged_conflicts")
                                )),
                        )
                        .into_any_element(),
                );
                if conflicts_expanded {
                    let conflict_parent = details.parents.first().map(String::as_str);
                    section_items.extend(self.render_commit_file_section_rows(
                        &details.merge_conflicts,
                        &commit_oid,
                        conflict_parent,
                        active_parent_oid,
                        "merge-conf",
                        &conflicts_key,
                        1,
                        Some(t.git_conflict),
                        group_as_tree,
                        group_by_module,
                        pane_id,
                        pane_active,
                        p,
                        cx,
                    ));
                }
            }

            // 2. Per-parent collapsible sections: `Changes to <parent_short_oid> <parent_summary>`
            for (p_idx, parent) in details.merge_parents.iter().enumerate() {
                let section_key = format!("__merge_parent_{p_idx}");
                let expanded = !self
                    .commit_details_ui
                    .collapsed_file_dirs
                    .contains(&section_key);
                let toggle_key = section_key.clone();
                let parent_short: String = parent.parent_oid.chars().take(8).collect();
                let header_prefix = format!(
                    "{} {parent_short}",
                    translate("commit_details.changes_to_parent")
                );
                section_items.push(
                    div()
                        .id(SharedString::from(format!("merge-parent-hdr-{p_idx}")))
                        .w_full()
                        .h(p.s(22.0))
                        .pl(p.s(6.0))
                        .pr(p.s(8.0))
                        .rounded(p.s(4.0))
                        .flex()
                        .items_center()
                        .gap(p.s(5.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shell.set_active_pane(pane_id);
                            if !this
                                .commit_details_ui
                                .collapsed_file_dirs
                                .remove(&toggle_key)
                            {
                                this.commit_details_ui
                                    .collapsed_file_dirs
                                    .insert(toggle_key.clone());
                            }
                            cx.notify();
                        }))
                        .child(p.icon(
                            if expanded {
                                "icons/ui/chevron-down.svg"
                            } else {
                                "icons/ui/chevron-right.svg"
                            },
                            IconSize::Xs,
                            t.text_muted,
                        ))
                        .child(
                            div()
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_primary))
                                .whitespace_nowrap()
                                .child(header_prefix),
                        )
                        .when(!parent.parent_summary.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_muted))
                                    .truncate()
                                    .child(parent.parent_summary.clone()),
                            )
                        })
                        .into_any_element(),
                );

                if !expanded {
                    continue;
                }
                if parent.files.is_empty() {
                    section_items.push(
                        div()
                            .id(SharedString::from(format!("merge-parent-empty-{p_idx}")))
                            .w_full()
                            .h(p.s(22.0))
                            .pl(p.s(28.0))
                            .pr(p.s(8.0))
                            .flex()
                            .items_center()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("commit_details.no_changes"))
                            .into_any_element(),
                    );
                    continue;
                }

                let id_prefix = format!("merge-p{p_idx}");
                section_items.extend(self.render_commit_file_section_rows(
                    &parent.files,
                    &commit_oid,
                    Some(parent.parent_oid.as_str()),
                    active_parent_oid,
                    &id_prefix,
                    &section_key,
                    1,
                    None,
                    group_as_tree,
                    group_by_module,
                    pane_id,
                    pane_active,
                    p,
                    cx,
                ));
            }

            div()
                .id("commit-merge-files-scroll")
                .size_full()
                .p(p.s(4.0))
                .flex()
                .flex_col()
                .gap(p.s(1.0))
                .children(section_items)
                .overflow_scrollbar()
                .into_any_element()
        } else {
            let rows = self.render_commit_file_section_rows(
                &details.files,
                &commit_oid,
                None,
                None,
                "commit",
                "",
                0,
                None,
                group_as_tree,
                group_by_module,
                pane_id,
                pane_active,
                p,
                cx,
            );
            div()
                .id(if group_as_tree {
                    "commit-files-tree-scroll"
                } else {
                    "commit-files-flat-scroll"
                })
                .size_full()
                .p(p.s(4.0))
                .flex()
                .flex_col()
                .gap(p.s(1.0))
                .children(rows)
                .overflow_scrollbar()
                .into_any_element()
        };
        let files_pane = div()
            .w_full()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(files_scroll);

        // Compute exact logical height limits for the bottom Commit Description pane using the
        // measured pane height and true `p.ui_scale()` so dragging tracks the mouse cursor 1:1.
        let drag_scale = p.ui_scale().max(0.5);
        let bottom_dock_h = if self.shell.active_bottom_panel.is_some() {
            self.shell.docks.bottom_height_px as f32
        } else {
            0.0
        };
        let fallback_pane_h =
            (f32::from(window.viewport_size().height) - bottom_dock_h - p.s_f32(84.0))
                .max(p.s_f32(200.0));
        let measured_h = self.commit_details_ui.measured_pane_height_px.get();
        let pane_h_window = if measured_h > 40.0 {
            measured_h
        } else {
            fallback_pane_h
        };
        let avail_panel_h_logical = pane_h_window / drag_scale;
        let max_desc_h = (avail_panel_h_logical - COMMIT_DETAILS_TOP_RESERVE_PX)
            .clamp(COMMIT_DETAILS_MIN_HEIGHT_PX, COMMIT_DETAILS_MAX_HEIGHT_PX);
        let effective_desc_h = clamp_commit_details_height(
            self.commit_details_ui.height_px,
            Some(avail_panel_h_logical),
        );

        // Draggable horizontal splitter between Changed Files (top) and Commit Description (bottom)
        let dragging = self.commit_details_ui.drag.is_some();
        let splitter = div()
            .id("commit-details-splitter")
            .w_full()
            .h(p.s(6.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .cursor_row_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_commit_details_drag(
                        f32::from(ev.position.y),
                        effective_desc_h,
                        drag_scale,
                        max_desc_h,
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(if dragging { 2.0 } else { 1.0 }))
                    .bg(rgb(if dragging {
                        t.focus_ring
                    } else {
                        t.island_border
                    })),
            );

        // Bottom pane: Commit Description (NO avatar, independent scroll, smart Git trailer folding)
        let (main_body, trailers) = split_commit_body_and_trailers(&details.body);
        let fold_trailers = trailers.len() >= 2;
        let trailers_expanded = self.commit_details_ui.trailers_expanded;
        let trailer_count = trailers.len();
        let copy_oid = details.oid.clone();
        let description_pane = div()
            .w_full()
            .h(p.s(effective_desc_h))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("commit-details-desc-scroll")
                    .size_full()
                    .px(p.s(12.0))
                    .py(p.s(10.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(8.0))
                    // Subject (full wrap, bold)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(p.font(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_bright))
                            .child(details.summary.clone()),
                    )
                    // Main body paragraphs (cleanly separated from trailers)
                    .when(!main_body.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_primary))
                                .child(main_body),
                        )
                    })
                    // Smart collapsible Git trailers (Signed-off-by / Co-authored-by / etc.)
                    .when(fold_trailers, |el| {
                        el.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(p.s(4.0))
                                .child(
                                    div()
                                        .id("btn-toggle-commit-trailers")
                                        .px(p.s(6.0))
                                        .py(p.s(3.0))
                                        .rounded(p.s(4.0))
                                        .bg(rgb(t.hover_surface))
                                        .flex()
                                        .items_center()
                                        .gap(p.s(5.0))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.commit_details_ui.trailers_expanded =
                                                !this.commit_details_ui.trailers_expanded;
                                            cx.notify();
                                        }))
                                        .child(p.icon(
                                            if trailers_expanded {
                                                "icons/ui/chevron-down.svg"
                                            } else {
                                                "icons/ui/chevron-right.svg"
                                            },
                                            IconSize::Xs,
                                            t.text_muted,
                                        ))
                                        .child(
                                            div()
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(t.text_secondary))
                                                .child(if trailers_expanded {
                                                    format!("Hide {trailer_count} trailers")
                                                } else {
                                                    format!(
                                                        "{trailer_count} trailers (Signed-off-by, Co-authored-by…)"
                                                    )
                                                }),
                                        ),
                                )
                                .when(trailers_expanded, |inner| {
                                    inner.child(
                                        div()
                                            .w_full()
                                            .pl(p.s(8.0))
                                            .border_l_2()
                                            .border_color(rgb(t.hairline_border))
                                            .flex()
                                            .flex_col()
                                            .gap(p.s(3.0))
                                            .children(trailers.iter().cloned().map(|line| {
                                                div()
                                                    .w_full()
                                                    .text_size(p.font(11.0))
                                                    .text_color(rgb(t.text_muted))
                                                    .child(line)
                                            })),
                                    )
                                }),
                        )
                    })
                    .when(!fold_trailers && !trailers.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(p.s(2.0))
                                .children(trailers.into_iter().map(|line| {
                                    div()
                                        .w_full()
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(line)
                                })),
                        )
                    })
                    // Compact metadata footer (no avatar!)
                    .child(
                        div()
                            .w_full()
                            .pt(p.s(6.0))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .id("btn-copy-details-oid")
                                    .px(p.s(5.0))
                                    .py(p.s(1.0))
                                    .rounded(p.s(3.0))
                                    .bg(rgb(t.hover_surface))
                                    .border_1()
                                    .border_color(rgb(t.hairline_border))
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_secondary))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_oid.clone(),
                                        ));
                                        this.status_message =
                                            format!("Copied commit hash {copy_oid}");
                                        cx.notify();
                                    }))
                                    .child(short_oid),
                            )
                            .child(
                                div()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_secondary))
                                    .child(details.author.clone()),
                            )
                            .child(div().text_color(rgb(t.text_muted)).child("·"))
                            .child(
                                div()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(format!(
                                        "{} {}",
                                        details.files.len(),
                                        translate("commit_log.details_files")
                                    )),
                            ),
                    )
                    .overflow_y_scrollbar(),
            );

        let measured_pane_h = std::rc::Rc::clone(&self.commit_details_ui.measured_pane_height_px);
        let pane_height_probe = div().absolute().inset_0().child(
            canvas(
                move |bounds, _, _| {
                    let h = f32::from(bounds.size.height);
                    if h > 1.0 {
                        measured_pane_h.set(h);
                    }
                },
                |_, _, _, _| {},
            )
            .size_full(),
        );

        div()
            .id("right-commit-details-pane")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                this.commit_details_ui.view_menu_open = false;
                cx.notify();
            }))
            .child(pane_height_probe)
            .child(toolbar)
            .child(files_pane)
            .when(self.commit_details_ui.show_description, |el| {
                el.child(splitter).child(description_pane)
            })
            .into_any_element()
    }

    /// Shared renderer for a commit changed-files section (grouped directory/module tree
    /// or flat `IntListRow` list), reused by regular commits, merge conflict rows, and
    /// per-parent merge sections.
    #[allow(clippy::too_many_arguments)]
    fn render_commit_file_section_rows(
        &self,
        files: &[graft_git_core::pool::CommitFileChange],
        commit_oid: &str,
        parent_oid: Option<&str>,
        active_parent_oid: Option<&str>,
        id_prefix: &str,
        tree_prefix: &str,
        base_depth: usize,
        color_override: Option<u32>,
        group_as_tree: bool,
        group_by_module: bool,
        pane_id: graft_ui_shell::ActivePane,
        pane_active: bool,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = p.tokens;
        let sel_bg = if pane_active {
            rgb(t.selected_active)
        } else {
            rgb(t.selected_inactive)
        };
        let mut items = Vec::new();
        if group_as_tree {
            let tree = if group_by_module {
                build_commit_file_module_tree(files)
            } else {
                build_commit_file_tree(files)
            };
            let mut rows = Vec::new();
            flatten_commit_file_tree(
                &tree,
                tree_prefix,
                base_depth,
                &self.commit_details_ui.collapsed_file_dirs,
                &mut rows,
            );
            for (idx, row) in rows.into_iter().enumerate() {
                match row {
                    CommitFileTreeRow::Dir {
                        key,
                        label,
                        file_count,
                        depth,
                        expanded,
                    } => {
                        let indent = p.s(6.0 + depth as f32 * 14.0);
                        items.push(
                            div()
                                .id(SharedString::from(format!("{id_prefix}-dir-{idx}")))
                                .w_full()
                                .h(p.s(22.0))
                                .pl(indent)
                                .pr(p.s(8.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .gap(p.s(5.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.shell.set_active_pane(pane_id);
                                    if !this.commit_details_ui.collapsed_file_dirs.remove(&key) {
                                        this.commit_details_ui
                                            .collapsed_file_dirs
                                            .insert(key.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(p.icon(
                                    if expanded {
                                        "icons/ui/chevron-down.svg"
                                    } else {
                                        "icons/ui/chevron-right.svg"
                                    },
                                    IconSize::Xs,
                                    t.text_muted,
                                ))
                                .child(p.icon("icons/ui/folder.svg", IconSize::Sm, t.text_muted))
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .truncate()
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .whitespace_nowrap()
                                        .child(if file_count == 1 {
                                            "1 file".to_string()
                                        } else {
                                            format!("{file_count} files")
                                        }),
                                )
                                .into_any_element(),
                        );
                    }
                    CommitFileTreeRow::File {
                        label,
                        change,
                        depth,
                    } => {
                        let indent = p.s(6.0 + depth as f32 * 14.0 + 16.0);
                        let parent_matches =
                            parent_oid.is_none() || active_parent_oid == parent_oid;
                        let selected = self.commit_selection.selected_file.as_deref()
                            == Some(change.path.as_str())
                            && parent_matches;
                        let fpath = change.path.clone();
                        let oid_click = commit_oid.to_string();
                        let parent_click = parent_oid.map(ToOwned::to_owned);
                        let col =
                            color_override.unwrap_or_else(|| commit_change_color(change.status, p));
                        let code = commit_change_code(change.status);
                        items.push(
                            div()
                                .id(SharedString::from(format!("{id_prefix}-file-tree-{idx}")))
                                .w_full()
                                .h(p.s(22.0))
                                .pl(indent)
                                .pr(p.s(8.0))
                                .rounded(p.s(4.0))
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .cursor_pointer()
                                .when(selected, |s| s.bg(sel_bg))
                                .hover(move |s| {
                                    if selected {
                                        s
                                    } else {
                                        s.bg(rgb(t.hover_surface))
                                    }
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.shell.set_active_pane(pane_id);
                                    this.select_commit_file_against_parent(
                                        oid_click.clone(),
                                        parent_click.clone(),
                                        fpath.clone(),
                                        cx,
                                    );
                                    this.open_commit_diff_tab_against_parent(
                                        oid_click.clone(),
                                        parent_click.clone(),
                                        fpath.clone(),
                                        cx,
                                    );
                                }))
                                .child(p.icon("icons/ui/file.svg", IconSize::Sm, col))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(col))
                                        .truncate()
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .font_family(p.mono_font.clone())
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(col))
                                        .flex_shrink_0()
                                        .child(code),
                                )
                                .into_any_element(),
                        );
                    }
                }
            }
        } else {
            for (idx, f) in files.iter().enumerate() {
                let (fname, dir) = split_file_dir_name(&f.path);
                let parent_matches = parent_oid.is_none() || active_parent_oid == parent_oid;
                let selected = self.commit_selection.selected_file.as_deref()
                    == Some(f.path.as_str())
                    && parent_matches;
                let fpath = f.path.clone();
                let oid_click = commit_oid.to_string();
                let parent_click = parent_oid.map(ToOwned::to_owned);
                let col = color_override.unwrap_or_else(|| commit_change_color(f.status, p));
                let code = commit_change_code(f.status);
                let mut row = IntListRow::new(format!("{id_prefix}-file-{idx}"), p)
                    .height(22)
                    .selected(selected, pane_active)
                    .leading(p.icon("icons/ui/file.svg", IconSize::Sm, col))
                    .label(fname.to_string())
                    .label_color(col)
                    .trailing(
                        div()
                            .font_family(p.mono_font.clone())
                            .text_size(p.font(11.0))
                            .text_color(rgb(col))
                            .child(code),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shell.set_active_pane(pane_id);
                        this.select_commit_file_against_parent(
                            oid_click.clone(),
                            parent_click.clone(),
                            fpath.clone(),
                            cx,
                        );
                        this.open_commit_diff_tab_against_parent(
                            oid_click.clone(),
                            parent_click.clone(),
                            fpath.clone(),
                            cx,
                        );
                    }));
                if let Some(d) = dir {
                    row = row.secondary(d.to_string());
                }
                if base_depth > 0 {
                    items.push(
                        div()
                            .w_full()
                            .pl(p.s(14.0 * base_depth as f32))
                            .child(row)
                            .into_any_element(),
                    );
                } else {
                    items.push(row.into_any_element());
                }
            }
        }
        items
    }

    fn render_view_option_row(
        id: &'static str,
        label: &'static str,
        shortcut: Option<&'static str>,
        checked: bool,
        p: &IntUiPalette,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let t = p.tokens;
        div()
            .id(id)
            .w_full()
            .h(p.s(26.0))
            .px(p.s(8.0))
            .rounded(p.s(4.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(12.0))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.hover_surface)))
            .on_click(on_click)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(8.0))
                    .child(
                        div()
                            .w(p.s(14.0))
                            .h(p.s(14.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(checked, |el| {
                                el.child(p.icon("icons/ui/check.svg", IconSize::Xs, t.text_primary))
                            }),
                    )
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_primary))
                            .whitespace_nowrap()
                            .child(label),
                    ),
            )
            .when_some(shortcut, |el, sc| {
                el.child(
                    div()
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.text_muted))
                        .whitespace_nowrap()
                        .child(sc),
                )
            })
            .into_any_element()
    }

    fn render_diff_pane_inner(
        &self,
        p: &IntUiPalette,
        show_commit_inspector: bool,
        detached_scroll_handle: Option<&ScrollHandle>,
        pane_widths: &(
            std::rc::Rc<std::cell::Cell<f32>>,
            std::rc::Rc<std::cell::Cell<f32>>,
        ),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = diff_pane_id_for(self.shell.git_log_placement);

        let (subtitle, mm_scope_toggle) = match &self.diff_data.source {
            DiffSource::None => (String::new(), None),
            DiffSource::WorkingFile {
                path,
                scope,
                has_both_staged_and_unstaged,
                ..
            } => {
                let mm = (*has_both_staged_and_unstaged).then_some((path.clone(), *scope));
                (path.clone(), mm)
            }
            DiffSource::CommitFile { path, .. } => (path.clone(), None),
        };

        let file_title = if subtitle.is_empty() {
            translate("diff.title")
        } else {
            let (name, _) = split_file_dir_name(&subtitle);
            name.to_string()
        };

        let stats = match &self.diff_data.content {
            DiffContent::Hunks(hunks) => Some(compute_diff_stats(hunks)),
            _ => None,
        };
        let overview_markers = match &self.diff_data.content {
            DiffContent::Hunks(hunks) => {
                compute_overview_markers(hunks, self.diff_data.render_cache.as_deref(), p)
            }
            _ => Vec::new(),
        };
        let parent_oid = self
            .commit_selection
            .selected_parent_oid
            .as_deref()
            .or_else(|| {
                self.commit_selection
                    .details
                    .as_ref()
                    .and_then(|d| d.parents.first().map(String::as_str))
            });
        let (left_rev, right_rev) = revision_labels(
            &self.diff_data.source,
            self.commit_selection.selected_oid.as_deref(),
            parent_oid,
            self.diff_data.compare_labels.as_ref(),
        );
        let unified_active = self.diff_opts.view_mode == DiffViewMode::Unified;
        let ws_active = self.diff_data.options.ignore_whitespace;

        let commit_inspector = show_commit_inspector
            .then_some(self.commit_selection.details.as_ref())
            .flatten()
            .map(|details| self.render_commit_details_header(details, p, cx));

        let has_file = !subtitle.is_empty();
        let is_empty_diff = matches!(&self.diff_data.content, DiffContent::Empty);
        let inline_commit_rev =
            self.commit_selection.details.is_some() && unified_active && has_file;
        let show_revision_bar = !inline_commit_rev
            && matches!(&self.diff_data.content, DiffContent::Hunks(h) if !h.is_empty())
            && !left_rev.is_empty();

        let active_working_path: Option<String> = match &self.diff_data.source {
            DiffSource::WorkingFile { path, .. } => Some(path.clone()),
            _ => None,
        };
        let is_right_editing = active_working_path.is_some()
            && self.diff_right_editor.path == active_working_path
            && self.diff_opts.view_mode == DiffViewMode::SideBySide;
        let is_right_edit_dirty = is_right_editing && self.diff_right_editor.dirty;

        let body = match &self.diff_data.content {
            DiffContent::Empty => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .px(p.s(24.0))
                .child(p.icon("icons/ui/diff.svg", IconSize::Lg, t.text_muted))
                .child(
                    div()
                        .text_size(p.font(13.0))
                        .text_color(rgb(t.text_muted))
                        .child(translate("diff.empty")),
                )
                .into_any_element(),
            DiffContent::Binary => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(p.s(24.0))
                .text_size(p.font(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.binary_file"))
                .into_any_element(),
            DiffContent::LfsPointer => {
                let lfs_path =
                    active_working_path
                        .clone()
                        .or_else(|| match &self.diff_data.source {
                            DiffSource::CommitFile { path, .. } => Some(path.clone()),
                            _ => None,
                        });
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(p.s(10.0))
                    .p(p.s(24.0))
                    .child(
                        div()
                            .px(p.s(8.0))
                            .py(p.s(2.0))
                            .rounded(p.s(4.0))
                            .border_1()
                            .border_color(rgb(t.accent))
                            .font_family(p.mono_font.clone())
                            .text_size(p.font(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.accent))
                            .child("Git LFS Pointer"),
                    )
                    .child(
                        div()
                            .text_size(p.font(13.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("diff.lfs_pointer")),
                    )
                    .when_some(lfs_path, |el, rel_path| {
                        let display_path = rel_path.clone();
                        el.child(
                            div()
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_secondary))
                                .child(display_path),
                        )
                        .child(
                            IntButton::new(
                                "btn-diff-lfs-pull",
                                "Pull LFS Object (git lfs pull)",
                                p,
                            )
                            .variant(IntButtonVariant::Primary)
                            .compact()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.action_lfs_pull_file(rel_path.clone(), cx);
                                },
                            )),
                        )
                    })
                    .into_any_element()
            }
            DiffContent::Hunks(hunks) => match self.diff_opts.view_mode {
                DiffViewMode::Unified => self.render_unified_hunks(hunks, p, cx).into_any_element(),
                DiffViewMode::SideBySide => {
                    if is_right_editing {
                        self.render_side_by_side_editable_right(hunks, p, cx)
                            .into_any_element()
                    } else {
                        self.render_side_by_side_hunks(hunks, pane_widths, p, cx)
                            .into_any_element()
                    }
                }
            },
        };

        // Top JetBrains Islands Editor Tab Bar (`36px`):
        // Plain tool-window title when empty; rounded `Repository Diff: <file> ×` pill when inspecting a file.
        let tab_label = format!("{}: {file_title}", translate("diff.tab_prefix"));
        let header_tab_bar = div()
            .h(p.s(PANEL_HEADER_HEIGHT_PX as f32))
            .w_full()
            .px(p.s(PANEL_PADDING_X_PX as f32))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(CONTROL_GAP_PX as f32))
            .border_b_1()
            .border_color(rgb(t.island_border))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .overflow_hidden()
                    .when(!has_file, |el| {
                        el.child(
                            div()
                                .px(p.s(4.0))
                                .text_size(p.font(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text_primary))
                                .whitespace_nowrap()
                                .child(file_title.clone()),
                        )
                    })
                    .when(has_file, |el| {
                        el.child(
                            div()
                                .h(p.s(26.0))
                                .pl(p.s(8.0))
                                .pr(p.s(4.0))
                                .rounded(p.s(6.0))
                                .bg(rgb(t.island_tab_bg))
                                .border_1()
                                .border_color(rgb(t.island_tab_border))
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .min_w_0()
                                .overflow_hidden()
                                .child(p.icon("icons/ui/diff.svg", IconSize::Sm, t.text_secondary))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(p.font(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(t.text_bright))
                                        .child(tab_label),
                                )
                                .child(
                                    IntIconButton::new(
                                        "btn-diff-close-tab",
                                        "icons/ui/close.svg",
                                        p,
                                    )
                                    .compact()
                                    .icon_color(t.text_muted)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.diff_data.content = DiffContent::Empty;
                                            this.diff_data.source = DiffSource::None;
                                            this.diff_opts.settings_menu_open = false;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                    }),
            )
            .when_some(mm_scope_toggle, |el, (path, scope)| {
                let p_un = path.clone();
                let p_st = path;
                let scope_open = self.diff_opts.scope_menu_open;
                let scope_label = match scope {
                    DiffStagedScope::Unstaged => translate("diff.unstaged_tab"),
                    DiffStagedScope::Staged => translate("diff.staged_tab"),
                };
                el.child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .child(
                            IntDropdown::new("btn-diff-scope", scope_label, p)
                                .toolbar()
                                .compact()
                                .open(scope_open)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.diff_opts.scope_menu_open =
                                        !this.diff_opts.scope_menu_open;
                                    this.diff_opts.highlight_menu_open = false;
                                    this.diff_opts.settings_menu_open = false;
                                    this.notify_diff_viewer(cx);
                                })),
                        )
                        .when(scope_open, |el| {
                            let opt_un = IntDropdownOption::new(
                                "diff-scope-unstaged",
                                translate("diff.unstaged_tab"),
                                scope == DiffStagedScope::Unstaged,
                            );
                            let opt_st = IntDropdownOption::new(
                                "diff-scope-staged",
                                translate("diff.staged_tab"),
                                scope == DiffStagedScope::Staged,
                            );
                            let panel =
                                IntDropdown::menu_panel("diff-scope-dropdown-menu", 148.0, p)
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(IntDropdown::option_row(
                                        &opt_un,
                                        p,
                                        cx.listener(move |this, _, window, cx| {
                                            this.diff_opts.scope_menu_open = false;
                                            this.select_working_file(
                                                p_un.clone(),
                                                DiffStagedScope::Unstaged,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(IntDropdown::option_row(
                                        &opt_st,
                                        p,
                                        cx.listener(move |this, _, window, cx| {
                                            this.diff_opts.scope_menu_open = false;
                                            this.select_working_file(
                                                p_st.clone(),
                                                DiffStagedScope::Staged,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ));
                            el.child(
                                deferred(
                                    div()
                                        .absolute()
                                        .top(p.s(26.0))
                                        .right_0()
                                        .occlude()
                                        .child(panel),
                                )
                                .with_priority(3),
                            )
                        }),
                )
            })
            .when(has_file, |el| {
                el.child(
                    IntIconButton::new("btn-diff-tab-more", "icons/ui/more-vertical.svg", p)
                        .toolbar()
                        .icon_color(t.text_muted)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.diff_opts.settings_menu_open = !this.diff_opts.settings_menu_open;
                            this.diff_opts.highlight_menu_open = false;
                            this.diff_opts.scope_menu_open = false;
                            cx.notify();
                        })),
                )
            });

        // IntelliJ Diff Action Toolbar (`30px`): ↑/↓ nav, Collapse Unchanged, Viewer mode, Whitespace, Highlight words, Settings gear.
        let diff_settings_popup = self.diff_opts.settings_menu_open.then(|| {
            let menu_row = |id: &'static str,
                            label: SharedString,
                            checked: Option<bool>,
                            leading_icon: Option<&'static str>,
                            has_submenu: bool| {
                div()
                    .id(id)
                    .h(p.s(26.0))
                    .w_full()
                    .px(p.s(10.0))
                    .rounded(p.s(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .w(p.s(14.0))
                                    .h(p.s(14.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .when(checked == Some(true), |el| {
                                        el.child(p.icon(
                                            "icons/ui/check.svg",
                                            IconSize::Xs,
                                            t.text_primary,
                                        ))
                                    })
                                    .when_some(leading_icon, |el, icon| {
                                        el.child(p.icon(icon, IconSize::Xs, t.text_secondary))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(label),
                            ),
                    )
                    .when(has_submenu, |el| {
                        el.child(p.icon("icons/ui/chevron-right.svg", IconSize::Xs, t.text_muted))
                    })
            };

            IntDropdown::menu_panel("diff-settings-popover-card", 264.0, p)
                .w(p.s(264.0))
                .child(
                    menu_row(
                        "diff-opt-blame",
                        translate("diff.settings.blame").into(),
                        Some(self.diff_opts.show_blame),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.show_blame = !this.diff_opts.show_blame;
                        this.diff_opts.settings_menu_open = false;
                        this.load_diff_blame_if_needed(cx);
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-separate-window",
                        translate("diff.settings.separate_window").into(),
                        None,
                        Some("icons/ui/external.svg"),
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.settings_menu_open = false;
                        this.open_diff_in_separate_window(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-all-files",
                        translate("diff.settings.all_files").into(),
                        Some(self.diff_opts.all_files_mode),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.settings_menu_open = false;
                        this.toggle_diff_all_files_mode(cx);
                    })),
                )
                .child(
                    div()
                        .my(p.s(4.0))
                        .h(px(1.0))
                        .w_full()
                        .bg(rgb(t.hairline_border)),
                )
                .child(
                    menu_row(
                        "diff-opt-ignore-ws",
                        translate("diff.ignore_whitespaces").into(),
                        Some(ws_active),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_data.options.ignore_whitespace =
                            !this.diff_data.options.ignore_whitespace;
                        this.recompute_diff();
                        this.sync_continuous_diff_state(cx);
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-word-hl",
                        translate("diff.highlight_words").into(),
                        Some(
                            self.diff_opts.highlight_mode
                                == crate::workbench::DiffHighlightMode::Words,
                        ),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.highlight_mode = match this.diff_opts.highlight_mode {
                            crate::workbench::DiffHighlightMode::Words => {
                                crate::workbench::DiffHighlightMode::Lines
                            }
                            _ => crate::workbench::DiffHighlightMode::Words,
                        };
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    div()
                        .my(p.s(4.0))
                        .h(px(1.0))
                        .w_full()
                        .bg(rgb(t.hairline_border)),
                )
                .child(
                    menu_row(
                        "diff-opt-whitespaces",
                        translate("diff.settings.show_whitespaces").into(),
                        Some(self.diff_opts.show_whitespaces),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.show_whitespaces = !this.diff_opts.show_whitespaces;
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-line-numbers",
                        translate("diff.settings.show_line_numbers").into(),
                        Some(self.diff_opts.show_line_numbers),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.show_line_numbers = !this.diff_opts.show_line_numbers;
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-indent-guides",
                        translate("diff.settings.indent_guides").into(),
                        Some(self.diff_opts.show_indent_guides),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.show_indent_guides = !this.diff_opts.show_indent_guides;
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-soft-wrap",
                        translate("diff.settings.soft_wrap").into(),
                        Some(self.diff_opts.soft_wrap),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.soft_wrap = !this.diff_opts.soft_wrap;
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-highlighting",
                        translate("diff.settings.highlighting_level").into(),
                        Some(self.diff_opts.show_syntax),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.show_syntax = !this.diff_opts.show_syntax;
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-breadcrumbs",
                        translate("diff.settings.breadcrumbs").into(),
                        Some(self.diff_opts.show_breadcrumbs),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.show_breadcrumbs = !this.diff_opts.show_breadcrumbs;
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-align-changes",
                        translate("diff.settings.align_changes").into(),
                        Some(self.diff_opts.align_changes),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_opts.align_changes = !this.diff_opts.align_changes;
                        this.diff_opts.settings_menu_open = false;
                        this.notify_diff_viewer(cx);
                    })),
                )
        });

        enum FileNavTarget {
            Commit(String, String),
            Working(String, DiffStagedScope),
        }
        let file_nav: Option<(usize, usize, Option<FileNavTarget>, Option<FileNavTarget>)> =
            match &self.diff_data.source {
                DiffSource::CommitFile { path, .. } => {
                    self.commit_selection.details.as_ref().and_then(|details| {
                        let total = details.files.len();
                        let idx = details.files.iter().position(|f| f.path == *path)?;
                        let prev = idx.checked_sub(1).map(|i| {
                            FileNavTarget::Commit(
                                details.oid.clone(),
                                details.files[i].path.clone(),
                            )
                        });
                        let next = (idx + 1 < total).then(|| {
                            FileNavTarget::Commit(
                                details.oid.clone(),
                                details.files[idx + 1].path.clone(),
                            )
                        });
                        Some((idx + 1, total, prev, next))
                    })
                }
                DiffSource::WorkingFile { path, scope, .. } => {
                    self.workbench.active_context().and_then(|ctx| {
                        let total = ctx.status_entries.len();
                        let idx = ctx.status_entries.iter().position(|e| e.path == *path)?;
                        let prev = idx.checked_sub(1).map(|i| {
                            FileNavTarget::Working(ctx.status_entries[i].path.clone(), *scope)
                        });
                        let next = (idx + 1 < total).then(|| {
                            FileNavTarget::Working(ctx.status_entries[idx + 1].path.clone(), *scope)
                        });
                        Some((idx + 1, total, prev, next))
                    })
                }
                DiffSource::None => None,
            };

        let diff_hunk_count = self.compute_diff_change_offsets(p).len();

        let diff_toolbar = has_file.then(|| {
            let sep = || {
                div()
                    .w(px(1.0))
                    .h(p.s(14.0))
                    .mx(p.s(4.0))
                    .bg(rgb(t.hairline_border))
                    .flex_shrink_0()
            };
            let diff_count_label = if diff_hunk_count == 1 {
                "1 difference".to_string()
            } else {
                format!("{diff_hunk_count} differences")
            };

            div()
                .h(p.s(PANEL_TOOLBAR_HEIGHT_PX as f32))
                .w_full()
                .px(p.s(PANEL_PADDING_X_PX as f32))
                .flex()
                .items_center()
                .justify_between()
                .gap(p.s(CONTROL_GAP_PX as f32))
                .border_b_1()
                .border_color(rgb(t.island_border))
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.s(TOOLBAR_ICON_GAP_PX as f32))
                        .min_w_0()
                        .overflow_hidden()
                        .child({
                            let p_nav = p.clone();
                            IntIconButton::new("btn-diff-prev-change", "icons/ui/arrow-up.svg", p)
                                .toolbar()
                                .disabled(diff_hunk_count == 0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let count = this.compute_diff_change_offsets(&p_nav).len();
                                    if count > 0 {
                                        this.diff_data.active_hunk_idx =
                                            if this.diff_data.active_hunk_idx == 0 {
                                                count - 1
                                            } else {
                                                this.diff_data.active_hunk_idx - 1
                                            };
                                        this.scroll_to_diff_hunk(
                                            this.diff_data.active_hunk_idx,
                                            &p_nav,
                                        );
                                        this.status_message = format!(
                                            "Difference {} of {}",
                                            this.diff_data.active_hunk_idx + 1,
                                            count
                                        );
                                        cx.notify();
                                    }
                                }))
                        })
                        .child({
                            let p_nav = p.clone();
                            IntIconButton::new("btn-diff-next-change", "icons/ui/arrow-down.svg", p)
                                .toolbar()
                                .disabled(diff_hunk_count == 0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let count = this.compute_diff_change_offsets(&p_nav).len();
                                    if count > 0 {
                                        this.diff_data.active_hunk_idx =
                                            (this.diff_data.active_hunk_idx + 1) % count;
                                        this.scroll_to_diff_hunk(
                                            this.diff_data.active_hunk_idx,
                                            &p_nav,
                                        );
                                        this.status_message = format!(
                                            "Difference {} of {}",
                                            this.diff_data.active_hunk_idx + 1,
                                            count
                                        );
                                        cx.notify();
                                    }
                                }))
                        })
                        .when_some(file_nav, |el, (cur, total, prev_t, next_t)| {
                            let mut prev_btn = IntIconButton::new(
                                "btn-diff-prev-file",
                                "icons/ui/arrow-left.svg",
                                p,
                            )
                            .toolbar()
                            .disabled(prev_t.is_none());
                            if let Some(target) = prev_t {
                                prev_btn =
                                    prev_btn.on_click(cx.listener(move |this, _, window, cx| {
                                        match &target {
                                            FileNavTarget::Commit(oid, path) => {
                                                this.select_commit_file(
                                                    oid.clone(),
                                                    path.clone(),
                                                    cx,
                                                );
                                            }
                                            FileNavTarget::Working(path, scope) => {
                                                this.select_working_file(
                                                    path.clone(),
                                                    *scope,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }
                                    }));
                            }
                            let mut next_btn = IntIconButton::new(
                                "btn-diff-next-file",
                                "icons/ui/arrow-right.svg",
                                p,
                            )
                            .toolbar()
                            .disabled(next_t.is_none());
                            if let Some(target) = next_t {
                                next_btn =
                                    next_btn.on_click(cx.listener(move |this, _, window, cx| {
                                        match &target {
                                            FileNavTarget::Commit(oid, path) => {
                                                this.select_commit_file(
                                                    oid.clone(),
                                                    path.clone(),
                                                    cx,
                                                );
                                            }
                                            FileNavTarget::Working(path, scope) => {
                                                this.select_working_file(
                                                    path.clone(),
                                                    *scope,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }
                                    }));
                            }
                            el.child(sep())
                                .child(prev_btn)
                                .child(
                                    div()
                                        .px(p.s(2.0))
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_secondary))
                                        .whitespace_nowrap()
                                        .child(format!("{cur}/{total} files")),
                                )
                                .child(next_btn)
                        })
                        .child(sep())
                        .child(
                            IntIconButton::new(
                                "btn-diff-collapse-unchanged",
                                "icons/ui/collapse-all.svg",
                                p,
                            )
                            .toolbar()
                            .active(self.diff_opts.collapse_unchanged)
                            .tooltip(translate("diff.collapse_unchanged"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_diff_collapse_unchanged(cx);
                            })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.s(8.0))
                        .flex_shrink_0()
                        .when(
                            {
                                let active_path = match &self.diff_data.source {
                                    DiffSource::WorkingFile { path, .. }
                                    | DiffSource::CommitFile { path, .. } => Some(path.as_str()),
                                    DiffSource::None => None,
                                };
                                active_path.is_some_and(graft_markdown::is_markdown_path)
                                    && self.diff_data.large_diff_meta.is_none()
                                    && !matches!(
                                        self.diff_data.content,
                                        DiffContent::Binary | DiffContent::LfsPointer
                                    )
                            },
                            |el| {
                                use crate::views::markdown::DiffMarkdownMode;
                                let is_rich = self.diff_data.markdown_mode
                                    == DiffMarkdownMode::Rich
                                    && !self.diff_opts.all_files_mode;
                                el.child(
                                    div()
                                        .p(p.s(1.0))
                                        .rounded(p.s(4.0))
                                        .border_1()
                                        .border_color(rgb(t.hairline_border))
                                        .bg(rgb(t.editor_bg))
                                        .flex()
                                        .items_center()
                                        .gap(p.s(1.0))
                                        .child(
                                            div()
                                                .id("btn-diff-md-code")
                                                .h(p.s(20.0))
                                                .px(p.s(7.0))
                                                .rounded(p.s(3.0))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(if !is_rich {
                                                    t.text_bright
                                                } else {
                                                    t.text_secondary
                                                }))
                                                .when(!is_rich, |d| d.bg(rgb(t.selected_active)))
                                                .when(is_rich, |d| {
                                                    d.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.set_diff_markdown_mode(
                                                        DiffMarkdownMode::Code,
                                                        cx,
                                                    );
                                                }))
                                                .child(translate("markdown.diff_mode_code")),
                                        )
                                        .child(
                                            div()
                                                .id("btn-diff-md-rich")
                                                .h(p.s(20.0))
                                                .px(p.s(7.0))
                                                .rounded(p.s(3.0))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .text_size(p.font(11.0))
                                                .text_color(rgb(if is_rich {
                                                    t.text_bright
                                                } else {
                                                    t.text_secondary
                                                }))
                                                .when(is_rich, |d| d.bg(rgb(t.selected_active)))
                                                .when(!is_rich, |d| {
                                                    d.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.set_diff_markdown_mode(
                                                        DiffMarkdownMode::Rich,
                                                        cx,
                                                    );
                                                }))
                                                .child(translate("markdown.diff_mode_rich")),
                                        ),
                                )
                            },
                        )
                        .when(diff_hunk_count > 0, |el| {
                            el.child(
                                div()
                                    .h(p.s(26.0))
                                    .flex()
                                    .items_center()
                                    .text_size(p.font(12.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(t.text_secondary))
                                    .whitespace_nowrap()
                                    .child(diff_count_label),
                            )
                        })
                        .when_some(
                            if !unified_active {
                                active_working_path.clone()
                            } else {
                                None
                            },
                            |el, edit_path| {
                                if is_right_editing {
                                    el.child(
                                        IntButton::new(
                                            "btn-diff-save-right",
                                            if is_right_edit_dirty {
                                                translate("file_viewer.save")
                                            } else {
                                                translate("file_viewer.done")
                                            },
                                            p,
                                        )
                                        .variant(if is_right_edit_dirty {
                                            IntButtonVariant::Secondary
                                        } else {
                                            IntButtonVariant::Ghost
                                        })
                                        .icon_colored(
                                            "icons/ui/check.svg",
                                            if is_right_edit_dirty {
                                                t.accent
                                            } else {
                                                t.text_secondary
                                            },
                                        )
                                        .compact()
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                if is_right_edit_dirty {
                                                    if this.save_diff_right_edit(cx) {
                                                        this.exit_diff_right_edit(cx);
                                                    }
                                                } else {
                                                    this.exit_diff_right_edit(cx);
                                                }
                                            }),
                                        ),
                                    )
                                } else {
                                    let disabled_for_large =
                                        self.diff_data.large_diff_meta.is_some();
                                    el.child(
                                        IntButton::new(
                                            "btn-diff-edit-right",
                                            translate("file_viewer.edit"),
                                            p,
                                        )
                                        .variant(IntButtonVariant::Ghost)
                                        .icon("icons/ui/edit.svg")
                                        .compact()
                                        .disabled(disabled_for_large)
                                        .when(
                                            !disabled_for_large,
                                            |btn| {
                                                btn.on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.enter_diff_right_edit(
                                                            &edit_path, window, cx,
                                                        );
                                                    },
                                                ))
                                            },
                                        ),
                                    )
                                }
                            },
                        )
                        .child(
                            div()
                                .h(p.s(26.0))
                                .rounded(p.s(4.0))
                                .border_1()
                                .border_color(rgb(t.control_border))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .id("btn-diff-mode-sbs")
                                        .w(p.s(30.0))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .when(!unified_active, |el| el.bg(rgb(t.hover_surface)))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.diff_opts.view_mode = DiffViewMode::SideBySide;
                                            this.rebuild_continuous_diff_rows_for_mode();
                                            cx.notify();
                                        }))
                                        .child(p.icon(
                                            "icons/ui/diff-side-by-side.svg",
                                            IconSize::Sm,
                                            if !unified_active {
                                                t.text_bright
                                            } else {
                                                t.text_secondary
                                            },
                                        )),
                                )
                                .child(div().w(px(1.0)).h_full().bg(rgb(t.control_border)))
                                .child(
                                    div()
                                        .id("btn-diff-mode-unified")
                                        .w(p.s(30.0))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .when(unified_active, |el| el.bg(rgb(t.hover_surface)))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.diff_opts.view_mode = DiffViewMode::Unified;
                                            if !this.diff_right_editor.dirty {
                                                this.diff_right_editor.path = None;
                                            }
                                            this.rebuild_continuous_diff_rows_for_mode();
                                            cx.notify();
                                        }))
                                        .child(p.icon(
                                            "icons/ui/diff-unified.svg",
                                            IconSize::Sm,
                                            if unified_active {
                                                t.text_bright
                                            } else {
                                                t.text_secondary
                                            },
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .relative()
                                .child(
                                    IntIconButton::new(
                                        "btn-diff-settings-gear",
                                        "icons/ui/settings.svg",
                                        p,
                                    )
                                    .toolbar()
                                    .has_dropdown()
                                    .active(self.diff_opts.settings_menu_open)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.diff_opts.settings_menu_open =
                                                !this.diff_opts.settings_menu_open;
                                            this.diff_opts.highlight_menu_open = false;
                                            this.diff_opts.scope_menu_open = false;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .when_some(diff_settings_popup, |el, popup| {
                                    el.child(
                                        deferred(
                                            div()
                                                .absolute()
                                                .top(p.s(26.0))
                                                .right_0()
                                                .occlude()
                                                .child(popup),
                                        )
                                        .with_priority(3),
                                    )
                                }),
                        ),
                )
        });

        let header = div()
            .w_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .when(show_commit_inspector, |el| el.child(header_tab_bar))
            .when_some(diff_toolbar, |el, bar| el.child(bar));

        // JetBrains Revision Sub-Header Bar (`24px`, aligned to Side-by-Side or Unified columns)
        let stat_pills = stats.map(|s| {
            div()
                .flex()
                .items_center()
                .gap(p.s(6.0))
                .font_family(p.mono_font.clone())
                .text_size(p.font(11.0))
                .when(s.added > 0, |el| {
                    el.child(
                        div()
                            .text_color(rgb(t.git_added))
                            .child(format!("+{}", s.added)),
                    )
                })
                .when(s.deleted > 0, |el| {
                    el.child(
                        div()
                            .text_color(rgb(t.text_secondary))
                            .child(format!("−{}", s.deleted)),
                    )
                })
        });

        let revision_bar = show_revision_bar.then(|| {
            if unified_active {
                div()
                    .h(p.s(24.0))
                    .w_full()
                    .px(p.s(10.0))
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.diff_gutter_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(p.font(11.0))
                    .text_color(rgb(t.text_secondary))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .child(left_rev.clone())
                            .child(div().text_color(rgb(t.text_muted)).child("→"))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_primary))
                                    .child(right_rev.clone()),
                            ),
                    )
                    .when_some(stat_pills, |el, pills| el.child(pills))
                    .into_any_element()
            } else {
                let left_ratio = clamp_diff_split_ratio(self.diff_viewport.split_ratio);
                let right_ratio = 1.0 - left_ratio;
                let dragging_split = self.diff_viewport.split_drag.is_some();
                div()
                    .h(p.s(24.0))
                    .w_full()
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.diff_gutter_border))
                    .flex()
                    .items_center()
                    .text_size(p.font(11.0))
                    .flex_shrink_0()
                    .child({
                        let left_rev_sel = self.diff_viewport.selected_header_text.as_deref()
                            == Some(left_rev.as_str());
                        let left_rev_click = left_rev.clone();
                        let subtitle_sel = self.diff_viewport.selected_header_text.as_deref()
                            == Some(subtitle.as_str());
                        let subtitle_click = subtitle.clone();
                        with_split_flex(div(), left_ratio)
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .size_full()
                                    .px(p.s(10.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(p.icon("icons/ui/lock.svg", IconSize::Xs, t.text_muted))
                                    .child(
                                        div()
                                            .id("diff-rev-left-hash")
                                            .px(p.s(3.0))
                                            .rounded(p.s(3.0))
                                            .cursor_text()
                                            .font_family(p.mono_font.clone())
                                            .whitespace_nowrap()
                                            .when(left_rev_sel, |el| el.bg(rgb(t.selected_active)))
                                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.diff_viewport.selection = None;
                                                        this.diff_viewport.selected_header_text =
                                                            Some(left_rev_click.clone());
                                                        if ev.click_count >= 2 {
                                                            this.copy_to_clipboard_silent(
                                                                left_rev_click.clone(),
                                                                cx,
                                                            );
                                                        } else {
                                                            cx.notify();
                                                        }
                                                    },
                                                ),
                                            )
                                            .child(left_rev),
                                    )
                                    .child(
                                        div()
                                            .id("diff-rev-rel-path")
                                            .min_w_0()
                                            .px(p.s(3.0))
                                            .rounded(p.s(3.0))
                                            .cursor_text()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(rgb(if subtitle_sel {
                                                t.text_bright
                                            } else {
                                                t.text_muted
                                            }))
                                            .when(subtitle_sel, |el| el.bg(rgb(t.selected_active)))
                                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.diff_viewport.selection = None;
                                                        this.diff_viewport.selected_header_text =
                                                            Some(subtitle_click.clone());
                                                        if ev.click_count >= 2 {
                                                            this.copy_to_clipboard_silent(
                                                                subtitle_click.clone(),
                                                                cx,
                                                            );
                                                        } else {
                                                            cx.notify();
                                                        }
                                                    },
                                                ),
                                            )
                                            .child(subtitle),
                                    ),
                            )
                    })
                    .child(
                        div()
                            .id("sbs-diff-header-splitter")
                            .w(px(DIFF_DIVIDER_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(if dragging_split {
                                t.accent
                            } else {
                                t.island_bg
                            }))
                            .cursor_col_resize()
                            .hover(move |s| s.bg(rgb(t.accent)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    if ev.click_count >= 2 {
                                        this.reset_diff_split_ratio(cx);
                                    } else {
                                        this.begin_diff_split_drag(
                                            f32::from(ev.position.x),
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                            ),
                    )
                    .child({
                        let right_rev_sel = self.diff_viewport.selected_header_text.as_deref()
                            == Some(right_rev.as_str());
                        let right_rev_click = right_rev.clone();
                        let right_gutter_offset = (if self.diff_opts.show_blame {
                            p.code_s_f32(156.0)
                        } else {
                            0.0
                        }) + (if self.diff_opts.show_line_numbers {
                            p.code_s_f32(34.0)
                        } else {
                            0.0
                        }) + 4.0;
                        with_split_flex(div(), right_ratio)
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .size_full()
                                    .pl(px(right_gutter_offset + p.code_s_f32(8.0)))
                                    .pr(p.s(10.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_primary))
                                    .child(p.icon("icons/ui/lock.svg", IconSize::Xs, t.text_muted))
                                    .child(
                                        div()
                                            .id("diff-rev-right-hash")
                                            .px(p.s(3.0))
                                            .rounded(p.s(3.0))
                                            .cursor_text()
                                            .font_family(p.mono_font.clone())
                                            .whitespace_nowrap()
                                            .when(right_rev_sel, |el| el.bg(rgb(t.selected_active)))
                                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.diff_viewport.selection = None;
                                                        this.diff_viewport.selected_header_text =
                                                            Some(right_rev_click.clone());
                                                        if ev.click_count >= 2 {
                                                            this.copy_to_clipboard_silent(
                                                                right_rev_click.clone(),
                                                                cx,
                                                            );
                                                        } else {
                                                            cx.notify();
                                                        }
                                                    },
                                                ),
                                            )
                                            .child(right_rev),
                                    ),
                            )
                    })
                    .into_any_element()
            }
        });

        let breadcrumb_bar = if self.diff_opts.show_breadcrumbs {
            let path_opt = match &self.diff_data.source {
                DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                    Some(path.clone())
                }
                DiffSource::None => None,
            };
            path_opt.map(|path| {
                let segments: Vec<String> = path
                    .replace('\\', "/")
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect();
                let seg_count = segments.len();
                div()
                    .h(p.s(22.0))
                    .px(p.s(10.0))
                    .flex()
                    .items_center()
                    .gap(p.s(4.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .bg(rgb(t.island_bg))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .children(segments.into_iter().enumerate().flat_map(|(i, seg)| {
                        let is_last = i + 1 == seg_count;
                        let mut els: Vec<AnyElement> = Vec::new();
                        if i > 0 {
                            els.push(
                                div()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child("›")
                                    .into_any_element(),
                            );
                        }
                        els.push(
                            div()
                                .text_size(p.font(11.0))
                                .text_color(rgb(if is_last {
                                    t.text_primary
                                } else {
                                    t.text_muted
                                }))
                                .whitespace_nowrap()
                                .child(seg)
                                .into_any_element(),
                        );
                        els
                    }))
            })
        } else {
            None
        };

        let continuous_active_idx = self
            .diff_data
            .continuous_state
            .as_ref()
            .map(|st| st.section_index_for_row(self.diff_data.continuous_top_row.get()));
        let continuous_body = if is_right_editing {
            None
        } else {
            self.render_continuous_diff_view(p, cx)
        };
        let is_continuous_active = continuous_body.is_some();

        let all_files_strip = if self.diff_opts.all_files_mode {
            let active_path = match &self.diff_data.source {
                DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                    Some(path.as_str())
                }
                DiffSource::None => None,
            };
            if let (Some(oid), Some(details)) = (
                self.commit_selection.selected_oid.clone(),
                self.commit_selection.details.as_ref(),
            ) {
                if details.files.len() > 1 {
                    let files: Vec<String> = details.files.iter().map(|f| f.path.clone()).collect();
                    Some(
                        div()
                            .id("diff-all-files-strip")
                            .h(p.s(26.0))
                            .px(p.s(8.0))
                            .flex()
                            .items_center()
                            .gap(p.s(4.0))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .bg(rgb(t.panel_surface))
                            .flex_shrink_0()
                            .overflow_x_scrollbar()
                            .children(files.into_iter().enumerate().map(|(i, fpath)| {
                                let is_cur = if let Some(ci) = continuous_active_idx {
                                    ci == i
                                } else {
                                    active_path == Some(fpath.as_str())
                                };
                                let oid_c = oid.clone();
                                let fpath_c = fpath.clone();
                                let fname = fpath
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or(fpath.as_str())
                                    .to_string();
                                div()
                                    .id(SharedString::from(format!("diff-all-f-{i}")))
                                    .px(p.s(8.0))
                                    .h(p.s(20.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .when(is_cur, |d| d.bg(rgb(t.selected_active)))
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(if is_cur {
                                        t.text_bright
                                    } else {
                                        t.text_secondary
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.diff_data.continuous_state.is_some() {
                                            this.jump_continuous_diff_to_file(i, cx);
                                        } else {
                                            this.select_commit_file(
                                                oid_c.clone(),
                                                fpath_c.clone(),
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(fname)
                            })),
                    )
                } else {
                    None
                }
            } else {
                let wt_entries = self
                    .workbench
                    .active_context()
                    .map(|c| c.status_entries.as_slice())
                    .unwrap_or(&[]);
                if wt_entries.len() > 1 {
                    let files: Vec<(String, bool)> = wt_entries
                        .iter()
                        .map(|c| (c.path.clone(), c.staged.is_some() && c.unstaged.is_none()))
                        .collect();
                    Some(
                        div()
                            .id("diff-all-files-strip")
                            .h(p.s(26.0))
                            .px(p.s(8.0))
                            .flex()
                            .items_center()
                            .gap(p.s(4.0))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .bg(rgb(t.panel_surface))
                            .flex_shrink_0()
                            .overflow_x_scrollbar()
                            .children(files.into_iter().enumerate().map(
                                |(i, (fpath, staged_only))| {
                                    let is_cur = if let Some(ci) = continuous_active_idx {
                                        ci == i
                                    } else {
                                        active_path == Some(fpath.as_str())
                                    };
                                    let fpath_c = fpath.clone();
                                    let fname = fpath
                                        .rsplit('/')
                                        .next()
                                        .unwrap_or(fpath.as_str())
                                        .to_string();
                                    div()
                                        .id(SharedString::from(format!("diff-all-wt-{i}")))
                                        .px(p.s(8.0))
                                        .h(p.s(20.0))
                                        .rounded(p.s(4.0))
                                        .flex()
                                        .items_center()
                                        .flex_shrink_0()
                                        .cursor_pointer()
                                        .when(is_cur, |d| d.bg(rgb(t.selected_active)))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(if is_cur {
                                            t.text_bright
                                        } else {
                                            t.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if this.diff_data.continuous_state.is_some() {
                                                this.jump_continuous_diff_to_file(i, cx);
                                            } else {
                                                let scope = if staged_only {
                                                    DiffStagedScope::Staged
                                                } else {
                                                    DiffStagedScope::Unstaged
                                                };
                                                this.select_working_file(
                                                    fpath_c.clone(),
                                                    scope,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(fname)
                                },
                            )),
                    )
                } else {
                    None
                }
            }
        } else {
            None
        };

        let large_conflict_banner =
            self.diff_data
                .large_conflict_notice
                .as_ref()
                .map(|(cpath, bytes)| {
                    let size_label = format_byte_size_short(*bytes);
                    let msg =
                        translate("diff.large_conflict_banner").replace("{size}", &size_label);
                    let open_path = cpath.clone();
                    div()
                        .w_full()
                        .px(p.s(PANEL_PADDING_X_PX as f32))
                        .py(p.s(4.0))
                        .flex_shrink_0()
                        .child(IntBanner::new(IntBannerKind::Warning, msg, p).action(
                            translate("diff.open_full_file"),
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_file_from_diff_banner(open_path.clone(), window, cx);
                            }),
                        ))
                });

        let large_diff_banner = if large_conflict_banner.is_some() {
            None
        } else {
            self.diff_data.large_diff_meta.map(|meta| {
                let max_bytes = meta.old_bytes.max(meta.new_bytes);
                let size_label = format_byte_size_short(max_bytes);
                let key = if meta.truncated {
                    "diff.large_file_truncated_banner"
                } else {
                    "diff.large_file_banner"
                };
                let kind = if meta.truncated {
                    IntBannerKind::Warning
                } else {
                    IntBannerKind::Info
                };
                let msg = translate(key).replace("{size}", &size_label);
                let mut banner = IntBanner::new(kind, msg, p);
                if let Some(wpath) = active_working_path.clone() {
                    banner = banner.action(
                        translate("diff.open_full_file"),
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_file_from_diff_banner(wpath.clone(), window, cx);
                        }),
                    );
                }
                div()
                    .w_full()
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .py(p.s(4.0))
                    .flex_shrink_0()
                    .child(banner)
            })
        };

        let is_rich_md_diff = self.diff_data.markdown_mode
            == crate::views::markdown::DiffMarkdownMode::Rich
            && self.diff_data.large_diff_meta.is_none()
            && !matches!(
                self.diff_data.content,
                DiffContent::Binary | DiffContent::LfsPointer
            )
            && match &self.diff_data.source {
                DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                    graft_markdown::is_markdown_path(path)
                }
                DiffSource::None => false,
            };

        div()
            .id("diff-pane-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                this.diff_opts.settings_menu_open = false;
                this.diff_opts.highlight_menu_open = false;
                this.diff_opts.scope_menu_open = false;
                cx.notify();
            }))
            .when_some(commit_inspector, |el, inspector| el.child(inspector))
            .child(header)
            .when_some(revision_bar, |el, bar| el.child(bar))
            .when_some(breadcrumb_bar, |el, bar| el.child(bar))
            .when_some(large_conflict_banner, |el, b| el.child(b))
            .when_some(large_diff_banner, |el, b| el.child(b))
            .when_some(all_files_strip, |el, strip| el.child(strip))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .overflow_hidden()
                            .child(if let Some(cont) = continuous_body {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .child(cont)
                                    .into_any_element()
                            } else if is_rich_md_diff {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .child(self.render_markdown_rich_diff_pane(p, cx))
                                    .into_any_element()
                            } else if is_empty_diff || is_right_editing {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .child(body)
                                    .into_any_element()
                            } else {
                                let scroll_id = if detached_scroll_handle.is_some() {
                                    "detached-diff-body-scroll"
                                } else {
                                    "diff-body-scroll"
                                };
                                let scroll_handle = detached_scroll_handle
                                    .unwrap_or(&self.diff_data.body_scroll_handle);
                                let scroll_body = if self.diff_opts.view_mode
                                    == DiffViewMode::Unified
                                    && !self.diff_opts.soft_wrap
                                {
                                    graft_ui_shell::components::scrollable_xy_with_handle(
                                        div().id(scroll_id).child(body),
                                        scroll_handle,
                                    )
                                } else {
                                    graft_ui_shell::components::scrollable_y_with_handle(
                                        div().id(scroll_id).child(body),
                                        scroll_handle,
                                    )
                                };
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .on_scroll(cx.listener(|this, _, _, cx| {
                                        this.dismiss_blame_popover(cx);
                                    }))
                                    .child(scroll_body)
                                    .into_any_element()
                            })
                            .when(
                                !overview_markers.is_empty()
                                    && !is_right_editing
                                    && !is_continuous_active
                                    && !is_rich_md_diff,
                                |el| el.child(render_overview_stripe(overview_markers)),
                            ),
                    )
                    .when_some(
                        if self.diff_opts.view_mode == DiffViewMode::SideBySide
                            && !is_right_editing
                            && !is_continuous_active
                            && !is_rich_md_diff
                        {
                            match &self.diff_data.content {
                                DiffContent::Hunks(hunks) => {
                                    self.render_sbs_hscroll_bar(hunks, pane_widths, p, cx)
                                }
                                _ => {
                                    self.diff_viewport
                                        .last_hscroll_bar_bounds
                                        .set(Bounds::default());
                                    None
                                }
                            }
                        } else {
                            self.diff_viewport
                                .last_hscroll_bar_bounds
                                .set(Bounds::default());
                            None
                        },
                        |el, bar| el.child(bar),
                    ),
            )
            .into_any_element()
    }

    /// Compact header shown above inline Diff Preview when `Show Diff Preview` is enabled.
    fn render_commit_details_header(
        &self,
        details: &graft_git_core::pool::CommitDetails,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let short_oid: String = details.oid.chars().take(7).collect();
        let commit_oid = details.oid.clone();
        let pane_active = self.shell.active_pane == diff_pane_id_for(self.shell.git_log_placement);

        let active_parent_oid = self.commit_selection.selected_parent_oid.clone();
        let display_files: &[graft_git_core::pool::CommitFileChange] =
            if details.parents.len() >= 2 && !details.merge_parents.is_empty() {
                active_parent_oid
                    .as_deref()
                    .and_then(|p_oid| {
                        details
                            .merge_parents
                            .iter()
                            .find(|mp| mp.parent_oid == p_oid)
                            .map(|mp| mp.files.as_slice())
                    })
                    .or_else(|| details.merge_parents.first().map(|mp| mp.files.as_slice()))
                    .unwrap_or(&details.files)
            } else {
                &details.files
            };
        let header_file_count = display_files.len();

        div()
            .w_full()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(rgb(t.island_border))
            .flex_shrink_0()
            .child(
                div()
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .py(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(details.summary.clone()),
                            )
                            .child(
                                div()
                                    .px(p.s(5.0))
                                    .py(p.s(1.0))
                                    .rounded(p.s(3.0))
                                    .bg(rgb(t.hover_surface))
                                    .border_1()
                                    .border_color(rgb(t.hairline_border))
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_secondary))
                                    .flex_shrink_0()
                                    .child(short_oid),
                            )
                            .child(
                                IntIconButton::new(
                                    "btn-commit-hide-diff-preview",
                                    "icons/ui/close.svg",
                                    p,
                                )
                                .compact()
                                .icon_color(t.text_muted)
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_details_ui.show_diff_preview = false;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_secondary))
                                    .child(details.author.clone()),
                            )
                            .child(div().text_color(rgb(t.text_muted)).child("·"))
                            .child(
                                div()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(format!(
                                        "{header_file_count} {}",
                                        translate("commit_log.details_files")
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .id("commit-files-scroll")
                    .max_h(p.s(112.0))
                    .px(p.s(PANEL_PADDING_X_PX as f32))
                    .py(p.s(4.0))
                    .border_t_1()
                    .border_color(rgb(t.hairline_border))
                    .children(display_files.iter().enumerate().map(|(idx, f)| {
                        let (fname, dir) = split_file_dir_name(&f.path);
                        let selected =
                            self.commit_selection.selected_file.as_deref() == Some(f.path.as_str());
                        let fpath = f.path.clone();
                        let oid_click = commit_oid.clone();
                        let parent_click = active_parent_oid.clone();
                        let col = commit_change_color(f.status, p);
                        let code = commit_change_code(f.status);
                        let mut row = IntListRow::new(format!("commit-file-{idx}"), p)
                            .height(22)
                            .selected(selected, pane_active)
                            .leading(p.icon("icons/ui/file.svg", IconSize::Sm, col))
                            .label(fname.to_string())
                            .label_color(col)
                            .trailing(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(col))
                                    .child(code),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_commit_file_against_parent(
                                    oid_click.clone(),
                                    parent_click.clone(),
                                    fpath.clone(),
                                    cx,
                                );
                                this.open_commit_diff_tab_against_parent(
                                    oid_click.clone(),
                                    parent_click.clone(),
                                    fpath.clone(),
                                    cx,
                                );
                            }));
                        if let Some(d) = dir {
                            row = row.secondary(d.to_string());
                        }
                        row
                    }))
                    .overflow_scrollbar(),
            )
            .into_any_element()
    }

    /// Compute vertical scroll offsets (in pixels) for every contiguous changed block
    /// across all rendered hunks so `↑` / `↓` jumps between individual differences even
    /// when unchanged lines are expanded into a single full-file hunk.
    pub(crate) fn compute_diff_change_offsets(&self, p: &IntUiPalette) -> Vec<f32> {
        let DiffContent::Hunks(hunks) = &self.diff_data.content else {
            return Vec::new();
        };
        let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
        let sep_h = f32::from(p.code_s(24.0));
        let is_working = matches!(self.diff_data.source, DiffSource::WorkingFile { .. });
        let is_sbs = self.diff_opts.view_mode == DiffViewMode::SideBySide;
        let mut offsets = Vec::new();
        let mut y = 0.0f32;
        let mut total_rows = 0usize;
        let mut prev_old_end = 1usize;

        for (i, hunk) in hunks.iter().enumerate() {
            if total_rows >= MAX_DIFF_LINES {
                break;
            }
            let skipped = hunk.old_start.saturating_sub(prev_old_end);
            if i > 0 || skipped > 0 || (!is_sbs && is_working) {
                y += sep_h;
            }
            prev_old_end = hunk.old_start + hunk.old_count;
            let budget = MAX_DIFF_LINES.saturating_sub(total_rows);
            if is_sbs {
                let fallback_rows;
                let rows: &[graft_diff_engine::SideBySideRow] = if let Some(pre) = self
                    .diff_data
                    .render_cache
                    .as_deref()
                    .and_then(|c| c.hunks.get(i))
                {
                    &pre.sbs_rows
                } else {
                    let mut r = build_side_by_side_rows(hunk);
                    r.truncate(budget);
                    fallback_rows = r;
                    &fallback_rows
                };
                let mut in_change = false;
                for (row_idx, row) in rows.iter().enumerate() {
                    let is_chg = classify_sbs_row(row).is_some();
                    if is_chg && !in_change {
                        offsets.push((y + (row_idx as f32) * line_h - 2.0 * line_h).max(0.0));
                    }
                    in_change = is_chg;
                }
                total_rows += rows.len();
                y += (rows.len() as f32) * line_h;
            } else {
                let take = hunk.lines.len().min(budget);
                let mut in_change = false;
                for (row_idx, (kind, _)) in hunk.lines.iter().take(take).enumerate() {
                    let is_chg = matches!(kind, DiffLineKind::Added | DiffLineKind::Removed);
                    if is_chg && !in_change {
                        offsets.push((y + (row_idx as f32) * line_h - 2.0 * line_h).max(0.0));
                    }
                    in_change = is_chg;
                }
                total_rows += take;
                y += (take as f32) * line_h;
            }
        }
        offsets
    }

    /// Scroll `diff-body-scroll` to the vertical offset of `change_idx` in the active diff view.
    pub(crate) fn scroll_to_diff_hunk(&self, change_idx: usize, p: &IntUiPalette) {
        let offsets = self.compute_diff_change_offsets(p);
        if offsets.is_empty() {
            return;
        }
        let target = change_idx.min(offsets.len() - 1);
        self.diff_data
            .body_scroll_handle
            .set_offset(point(px(0.0), px(-offsets[target])));
    }

    /// Extract the currently selected Diff header text (commit hash / relative path)
    /// or selected character/line range from the active Diff viewer for `Ctrl+C` copy.
    pub(crate) fn extract_selected_diff_text(&self) -> Option<String> {
        if let Some(header_text) = self.diff_viewport.selected_header_text.as_ref() {
            return Some(header_text.clone());
        }
        let sel = self.diff_viewport.selection?;
        if sel.is_empty() {
            return None;
        }
        let ((lo, start_col), (hi, end_col)) = sel.ordered();
        let DiffContent::Hunks(hunks) = &self.diff_data.content else {
            return None;
        };
        let clamp_boundary = |s: &str, mut idx: usize| -> usize {
            idx = idx.min(s.len());
            while idx > 0 && !s.is_char_boundary(idx) {
                idx -= 1;
            }
            idx
        };
        let slice_row = |line: &str, row_idx: usize| -> String {
            let s = if row_idx == lo {
                clamp_boundary(line, start_col)
            } else {
                0
            };
            let e = if row_idx == hi {
                clamp_boundary(line, end_col)
            } else {
                line.len()
            };
            if e >= s {
                line[s..e].to_string()
            } else {
                String::new()
            }
        };
        let mut lines_out = Vec::new();
        let mut global_idx = 0usize;
        let is_sbs = self.diff_opts.view_mode == DiffViewMode::SideBySide;
        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if global_idx >= MAX_DIFF_LINES {
                break;
            }
            let budget = MAX_DIFF_LINES.saturating_sub(global_idx);
            if is_sbs {
                let fallback_rows;
                let rows: &[graft_diff_engine::SideBySideRow] = if let Some(pre) = self
                    .diff_data
                    .render_cache
                    .as_deref()
                    .and_then(|c| c.hunks.get(hunk_idx))
                {
                    &pre.sbs_rows
                } else {
                    let mut r = build_side_by_side_rows(hunk);
                    r.truncate(budget);
                    fallback_rows = r;
                    &fallback_rows
                };
                for row in rows {
                    if global_idx >= lo && global_idx <= hi {
                        let line = if sel.is_right {
                            &row.right_text
                        } else {
                            &row.left_text
                        };
                        lines_out.push(slice_row(line, global_idx));
                    }
                    global_idx += 1;
                }
            } else {
                let take = hunk.lines.len().min(budget);
                for (_, text) in &hunk.lines[..take] {
                    if global_idx >= lo && global_idx <= hi {
                        lines_out.push(slice_row(text, global_idx));
                    }
                    global_idx += 1;
                }
            }
        }
        (!lines_out.is_empty()).then(|| lines_out.join("\n"))
    }

    fn render_folded_separator(
        &self,
        hunk_idx: usize,
        mode_tag: char,
        skipped_lines: usize,
        hunk: &DiffHunk,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let working_scope = match &self.diff_data.source {
            DiffSource::WorkingFile { scope, .. } => Some(*scope),
            _ => None,
        };

        let fold_label = if skipped_lines > 0 {
            format!(
                "···  {skipped_lines} {}  ···",
                translate("diff.unchanged_lines")
            )
        } else {
            format!(
                "···  L{}–{}  ···",
                hunk.new_start,
                hunk.new_start + hunk.new_count.saturating_sub(1)
            )
        };

        let is_active_hunk = self.diff_data.active_hunk_idx == hunk_idx;
        div()
            .h(p.code_s(24.0))
            .w_full()
            .px(p.s(PANEL_PADDING_X_PX as f32))
            .bg(rgb(if is_active_hunk {
                t.selected_active
            } else {
                t.diff_hunk_bg
            }))
            .border_y_1()
            .border_color(rgb(if is_active_hunk {
                t.accent
            } else {
                t.diff_gutter_border
            }))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().h(px(1.0)).bg(rgb(t.diff_gutter_border)))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "diff-fold-expand-{mode_tag}-{hunk_idx}"
                            )))
                            .px(p.s(6.0))
                            .py(p.s(1.0))
                            .rounded(p.s(4.0))
                            .when(skipped_lines > 0, |s| {
                                s.cursor_pointer()
                                    .hover(move |h| h.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.diff_opts.collapse_unchanged {
                                            this.toggle_diff_collapse_unchanged(cx);
                                        }
                                    }))
                            })
                            .text_size(p.code_font(11.0))
                            .text_color(rgb(if skipped_lines > 0 {
                                t.text_secondary
                            } else {
                                t.text_muted
                            }))
                            .whitespace_nowrap()
                            .child(fold_label),
                    )
                    .child(div().flex_1().h(px(1.0)).bg(rgb(t.diff_gutter_border))),
            )
            .when_some(working_scope, |el, scope| {
                let is_staged_view = scope == DiffStagedScope::Staged;
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .flex_shrink_0()
                        .when(!is_staged_view, |row| {
                            row.child(
                                IntButton::new(
                                    format!("btn-revert-hunk-{mode_tag}-{hunk_idx}"),
                                    translate("diff.revert_hunk"),
                                    p,
                                )
                                .variant(IntButtonVariant::Ghost)
                                .compact()
                                .icon_colored("icons/ui/rollback.svg", t.danger)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.action_revert_hunk_by_idx(hunk_idx, cx);
                                    },
                                )),
                            )
                        })
                        .child(
                            IntButton::new(
                                format!("btn-stage-hunk-{mode_tag}-{hunk_idx}"),
                                if is_staged_view {
                                    translate("diff.unstage_hunk")
                                } else {
                                    translate("diff.stage_hunk")
                                },
                                p,
                            )
                            .variant(IntButtonVariant::Secondary)
                            .compact()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if is_staged_view {
                                        this.action_unstage_hunk_by_idx(hunk_idx, cx);
                                    } else {
                                        this.action_stage_hunk_by_idx(hunk_idx, cx);
                                    }
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CommitFileTreeRow, author_monogram, build_commit_file_tree, build_diff_syntax_cache,
        collect_commit_file_dir_keys, compose_line_highlights, compute_diff_stats,
        compute_sbs_divider_bands, flatten_commit_file_tree, split_commit_body_and_trailers,
    };
    use gpui_kit::{HighlightStyle, Hsla, rgb};
    use graft_diff_engine::{DiffHunk, DiffLineKind, InlineSpan, build_side_by_side_rows};
    use graft_git_core::pool::{ChangeKind, CommitFileChange};
    use graft_syntax::LanguageId;
    use graft_theme_intui::IntUiMode;
    use graft_ui_shell::components::IntUiPalette;
    use std::collections::HashSet;

    #[core::prelude::v1::test]
    fn folds_git_trailers_and_trims_separator_lines() {
        let body = "@coderabbitai: ignore\n\n----------\n\nSigned-off-by: Alice <a@example.com>\nCo-authored-by: Bob\n<bob@example.com>\nCo-authored-by: Carol <c@example.com>";
        let (main, trailers) = split_commit_body_and_trailers(body);
        assert_eq!(main, "@coderabbitai: ignore");
        assert_eq!(trailers.len(), 3);
        assert_eq!(trailers[1], "Co-authored-by: Bob <bob@example.com>");
    }

    #[core::prelude::v1::test]
    fn builds_commit_file_tree_with_counts_and_dir_keys() {
        let files = vec![
            CommitFileChange {
                path: "src/main/a.rs".into(),
                original_path: None,
                status: ChangeKind::Modified,
            },
            CommitFileChange {
                path: "src/main/b.rs".into(),
                original_path: None,
                status: ChangeKind::Added,
            },
            CommitFileChange {
                path: "docs/readme.md".into(),
                original_path: None,
                status: ChangeKind::Modified,
            },
        ];
        let dir_keys = collect_commit_file_dir_keys(&files);
        assert_eq!(dir_keys, vec!["docs", "src/main"]);

        let tree = build_commit_file_tree(&files);
        let mut rows = Vec::new();
        flatten_commit_file_tree(&tree, "", 0, &HashSet::new(), &mut rows);
        assert!(matches!(
            &rows[0],
            CommitFileTreeRow::Dir {
                label,
                file_count: 1,
                depth: 0,
                ..
            } if label == "docs"
        ));
        assert!(matches!(
            &rows[2],
            CommitFileTreeRow::Dir {
                key,
                label,
                file_count: 2,
                depth: 0,
                ..
            } if key == "src/main" && label == "src/main"
        ));
        assert!(matches!(
            &rows[3],
            CommitFileTreeRow::File {
                label,
                depth: 1,
                ..
            } if label == "a.rs"
        ));
    }

    #[core::prelude::v1::test]
    fn skips_syntax_highlighting_for_oversized_or_minified_files() {
        let minified = "a".repeat(10 * 1024);
        let cache = build_diff_syntax_cache(&minified, &minified, LanguageId::JavaScript);
        assert!(cache.old_lines.is_empty());
        assert!(cache.new_lines.is_empty());
    }

    #[core::prelude::v1::test]
    fn highlights_rust_keywords_and_strings() {
        let src = "pub fn greet() -> &'static str { \"hello\" }\n";
        let cache = build_diff_syntax_cache(src, src, LanguageId::Rust);
        assert_eq!(cache.new_lines.len(), 1);
        let captures: Vec<&str> = cache
            .new_lines
            .line(0)
            .iter()
            .map(|tok| graft_syntax::token_kind_capture_name(tok.kind))
            .collect();
        assert!(
            captures.contains(&"keyword"),
            "expected keyword in {captures:?}"
        );
        assert!(
            captures.contains(&"string"),
            "expected string in {captures:?}"
        );
    }

    #[core::prelude::v1::test]
    fn composes_syntax_foreground_with_word_diff_background_without_overlapping_ranges() {
        let line = "let foo = 1;";
        let fg_a = HighlightStyle {
            color: Some(rgb(0xCF8E6D).into()),
            ..Default::default()
        };
        let fg_b = HighlightStyle {
            color: Some(rgb(0x2AACB8).into()),
            ..Default::default()
        };
        let syntax = vec![(0..3, fg_a), (10..11, fg_b)];
        let words = vec![
            InlineSpan {
                range: 0..4,
                changed: false,
            },
            InlineSpan {
                range: 4..7,
                changed: true,
            },
            InlineSpan {
                range: 7..12,
                changed: false,
            },
        ];
        let word_bg: Hsla = rgb(0x385570).into();
        let runs = compose_line_highlights(line.len(), &syntax, &words, word_bg);
        assert!(!runs.is_empty());
        let mut prev_end = 0;
        for (r, _) in &runs {
            assert!(r.start >= prev_end, "overlapping ranges: {runs:?}");
            assert!(r.end <= line.len());
            prev_end = r.end;
        }
        assert!(
            runs.iter()
                .any(|(r, st)| *r == (4..7) && st.background_color == Some(word_bg))
        );
    }

    #[core::prelude::v1::test]
    fn computes_diff_stats_author_monogram_and_jetbrains_divider_bands() {
        assert_eq!(author_monogram("Ada Lovelace"), "AL");
        assert_eq!(author_monogram("Linus"), "LI");

        let hunk = DiffHunk {
            old_start: 1,
            old_count: 2,
            new_start: 1,
            new_count: 3,
            lines: vec![
                (DiffLineKind::Context, "fn main() {".to_string()),
                (DiffLineKind::Removed, "    let a = 1;".to_string()),
                (DiffLineKind::Added, "    let a = 2;".to_string()),
                (DiffLineKind::Added, "    let b = 3;".to_string()),
            ],
        };
        let stats = compute_diff_stats(std::slice::from_ref(&hunk));
        assert_eq!(stats.added, 2);
        assert_eq!(stats.deleted, 1);

        let rows = build_side_by_side_rows(&hunk);
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let bands = compute_sbs_divider_bands(&rows, &p);
        // Row 1 = Modified (Blue), Row 2 = Inserted (Green, pinched left anchor)
        assert_eq!(bands.len(), 2);
        assert_eq!(bands[0].color, p.tokens.diff_mod_gutter);
        assert_eq!(bands[1].color, p.tokens.diff_add_gutter);
        assert!((bands[1].left_y1 - bands[1].left_y0 - 2.0).abs() < 0.01);
        assert!((bands[1].right_y1 - bands[1].right_y0 - 20.0).abs() < 0.01);
        assert!((super::clamp_diff_split_ratio(0.05) - 0.18).abs() < 1e-6);
        assert!((super::clamp_diff_split_ratio(0.95) - 0.82).abs() < 1e-6);
        assert!((super::clamp_diff_split_ratio(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn remaps_whitespace_glyphs_and_formats_blame_dates() {
        let words = vec![InlineSpan {
            range: 3..6,
            changed: true,
        }];
        let (vis, _syn, mapped) = super::visualize_whitespace_with_ranges("  \tfoo", &[], &words);
        assert_eq!(vis, "··→   foo");
        assert_eq!(&vis[mapped[0].range.clone()], "foo");

        let mut blame = std::collections::HashMap::new();
        blame.insert(
            1,
            graft_git_core::ops::BlameLine {
                oid: "abc1234".into(),
                author: "Ada".into(),
                author_email: "<ada@example.com>".into(),
                timestamp: 1_705_278_600,
                summary: "initial commit".into(),
            },
        );
        assert_eq!(
            super::format_blame_gutter(&blame, Some(1)),
            "2024/01/15  Ada"
        );
        assert_eq!(super::format_blame_gutter(&blame, None), "");
    }

    #[test]
    fn commit_details_height_clamps_to_available_pane_and_tracks_cursor_1_to_1() {
        assert_eq!(
            super::clamp_commit_details_height(40.0, Some(500.0)),
            super::COMMIT_DETAILS_MIN_HEIGHT_PX
        );
        assert_eq!(
            super::clamp_commit_details_height(500.0, Some(400.0)),
            400.0 - super::COMMIT_DETAILS_TOP_RESERVE_PX
        );

        // Verify 1:1 cursor tracking at default 16px UI font scale (16/13 ≈ 1.2308) and 150% zoom.
        for scale in [1.0_f32, 16.0 / 13.0, 1.5, 2.0] {
            let start_h = 200.0_f32;
            let drag_dy_px = 120.0_f32; // cursor moved upward 120 window px
            let next_h = start_h + drag_dy_px / scale;
            let rendered_before = (start_h * scale).round();
            let rendered_after = (next_h * scale).round();
            assert!(
                ((rendered_after - rendered_before) - drag_dy_px).abs() <= 1.0,
                "expected 1:1 drag at scale {scale}: delta={}",
                rendered_after - rendered_before
            );
        }
    }

    #[test]
    fn diff_render_cache_stores_word_spans_sparsely_only_for_modified_rows() {
        let mut old_lines = Vec::new();
        let mut new_lines = Vec::new();
        for i in 0..200 {
            old_lines.push(format!("const LINE_{i}: usize = {i};"));
            if i == 100 {
                new_lines.push(format!("const LINE_{i}: usize = 999;"));
            } else {
                new_lines.push(format!("const LINE_{i}: usize = {i};"));
            }
        }
        let hunks = graft_diff_engine::build_unified_hunks(
            &old_lines.join("\n"),
            &new_lines.join("\n"),
            graft_diff_engine::DiffOptions {
                context_lines: 1000,
                ..Default::default()
            },
        );
        let cache = super::DiffRenderCache::from_hunks(&hunks);
        assert_eq!(cache.hunks.len(), 1);
        let pre = &cache.hunks[0];
        assert_eq!(pre.sbs_rows.len(), 200);
        assert_eq!(pre.sbs_word_spans.len(), 1);
        assert!(pre.row_word_spans(100).is_some());
        assert!(pre.row_word_spans(0).is_none());
        assert!(!pre.old_word_spans(101).is_empty());
        assert!(!pre.new_word_spans(101).is_empty());
        // Sparse line-index lookup maps only changed rows back to `hunk.lines`.
        assert_eq!(pre.row_hunk_line_indices.len(), 1);
        assert!(pre.row_line_indices(0).is_none());
        let (rem_idx, add_idx) = pre
            .row_line_indices(100)
            .expect("modified row 100 should have hunk line indices");
        let rem_idx = rem_idx.expect("removed index");
        let add_idx = add_idx.expect("added index");
        assert_eq!(hunks[0].lines[rem_idx].0, DiffLineKind::Removed);
        assert_eq!(hunks[0].lines[add_idx].0, DiffLineKind::Added);
        // Cached overview markers match uncached computation exactly.
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let uncached = super::compute_overview_markers(&hunks, None, &p);
        let cached = super::compute_overview_markers(&hunks, Some(&cache), &p);
        assert_eq!(uncached.len(), cached.len());
        assert_eq!(uncached.len(), 1);
        assert_eq!(uncached[0].color, cached[0].color);
    }

    #[test]
    fn diff_render_cache_skips_word_spans_for_lines_exceeding_1024_bytes() {
        let old_long = format!("const A: &str = \"{}\";", "x".repeat(2_048));
        let new_long = format!("const A: &str = \"{}\";", "y".repeat(2_048));
        let hunk = DiffHunk {
            old_start: 1,
            old_count: 1,
            new_start: 1,
            new_count: 1,
            lines: vec![
                (DiffLineKind::Removed, old_long.clone()),
                (DiffLineKind::Added, new_long.clone()),
            ],
        };
        let cache = super::DiffRenderCache::from_hunks(std::slice::from_ref(&hunk));
        assert_eq!(cache.hunks.len(), 1);
        assert!(
            cache.hunks[0].row_word_spans(0).is_none(),
            "lines > 1024 bytes must skip word-diff spans"
        );
        // Raw hunk patch stays 100% byte-exact for staging/reverting.
        let patch = graft_diff_engine::format_hunk_patch("big.rs", &hunk);
        assert!(patch.contains(&old_long));
        assert!(patch.contains(&new_long));
    }

    #[test]
    fn display_line_clipping_caps_at_4096_chars_without_mutating_hunk() {
        let raw_line = "A".repeat(8_000);
        let hunk = DiffHunk {
            old_start: 1,
            old_count: 0,
            new_start: 1,
            new_count: 1,
            lines: vec![(DiffLineKind::Added, raw_line.clone())],
        };
        let clipped = super::syntax::clip_diff_display_line(&hunk.lines[0].1);
        assert!(clipped.starts_with(&"A".repeat(graft_diff_engine::DEFAULT_LINE_DISPLAY_CHARS)));
        assert!(clipped.contains("+3904"));
        // Underlying raw hunk remains completely unmutated.
        assert_eq!(hunk.lines[0].1.len(), 8_000);
    }
}
