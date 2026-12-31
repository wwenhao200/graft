// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Virtualized multi-file continuous diff viewer (`diff-opt-all-files`).
//!
//! Renders dozens or hundreds of modified files in a single `uniform_list` with:
//! - Viewport-driven lazy background loading (only fetches files near the viewport)
//! - Sticky file header pinned at the top of the scroll area with Prev/Next file jump
//! - Collapsible per-file sections and instant jump-to-file from the top file strip
//! - Support for both Side-by-Side and Unified layouts with syntax & word-diff highlights

use super::commit_tree::commit_change_code;
use super::syntax::{cached_diff_code_line, resolve_line_syntax};
use super::{
    DIFF_LINE_HEIGHT_PX, DiffRenderCache, DiffStats, DiffSyntaxCache, compute_diff_stats,
    with_split_flex,
};
use crate::views::changes::split_file_dir_name;
use crate::workbench::{
    DiffContent, DiffHighlightMode, DiffStagedScope, DiffViewMode, GraftWindow, run_bg,
};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::{DiffLineKind, InlineSpan};
use graft_git_core::pool::{ChangeKind, DiffLoadOutcome};
use graft_i18n::translate;
use graft_ui_shell::components::{IconSize, IntIconButton, IntUiPalette};
use std::collections::HashSet;
use std::sync::Arc;

/// Cap rows per file in continuous multi-file mode so one huge generated file
/// never starves memory or scroll ergonomics across a 50+ file commit.
const MAX_CONTINUOUS_ROWS_PER_FILE: usize = 400;
/// Number of files to prefetch ahead/behind the visible viewport range.
const CONTINUOUS_PREFETCH_FILES: usize = 3;
/// Maximum number of files fetched per background batch.
const CONTINUOUS_BATCH_LIMIT: usize = 8;
/// Sliding-window radius (in files) kept `Loaded` around the current viewport
/// anchor; sections further away are evicted back to `Pending` to cap memory
/// when scrolling through large multi-file commits.
const CONTINUOUS_KEEP_WINDOW_FILES: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MultiFileDiffScope {
    Commit {
        oid: String,
        parent_oid: Option<String>,
    },
    WorkingTree,
}

#[derive(Debug, Clone)]
pub(crate) enum MultiFileSectionState {
    Pending,
    Loaded {
        content: DiffContent,
        syntax: Option<Arc<DiffSyntaxCache>>,
        render_cache: Option<Arc<DiffRenderCache>>,
        stats: DiffStats,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct MultiFileSection {
    pub path: String,
    pub original_path: Option<String>,
    pub change_code: &'static str,
    pub staged_only: bool,
    pub collapsed: bool,
    pub state: MultiFileSectionState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ContinuousDiffRow {
    FileHeader {
        file_idx: usize,
    },
    Loading {
        file_idx: usize,
    },
    Notice {
        file_idx: usize,
        message_key: &'static str,
    },
    HunkHeader {
        file_idx: usize,
        hunk_idx: usize,
    },
    SbsRow {
        file_idx: usize,
        hunk_idx: usize,
        row_idx: usize,
    },
    UnifiedRow {
        file_idx: usize,
        hunk_idx: usize,
        line_idx: usize,
        old_line_no: Option<usize>,
        new_line_no: Option<usize>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct MultiFileDiffState {
    pub scope: MultiFileDiffScope,
    pub sections: Vec<MultiFileSection>,
    pub loading_paths: HashSet<String>,
    pub generation: u64,
    pub rows_mode: DiffViewMode,
    pub rows: Vec<ContinuousDiffRow>,
    pub section_start_rows: Vec<usize>,
}

impl MultiFileDiffState {
    pub(crate) fn new(
        scope: MultiFileDiffScope,
        sections: Vec<MultiFileSection>,
        generation: u64,
        mode: DiffViewMode,
    ) -> Self {
        let mut state = Self {
            scope,
            sections,
            loading_paths: HashSet::new(),
            generation,
            rows_mode: mode,
            rows: Vec::new(),
            section_start_rows: Vec::new(),
        };
        state.rebuild_rows(mode);
        state
    }

    /// Flatten all sections into uniform-height virtualized rows and record each
    /// section's starting row index for O(log N) sticky-header & jump-to-file lookups.
    pub(crate) fn rebuild_rows(&mut self, mode: DiffViewMode) {
        self.rows_mode = mode;
        self.rows.clear();
        self.section_start_rows.clear();
        self.section_start_rows.reserve(self.sections.len());

        for (file_idx, section) in self.sections.iter().enumerate() {
            self.section_start_rows.push(self.rows.len());
            self.rows.push(ContinuousDiffRow::FileHeader { file_idx });

            if section.collapsed {
                continue;
            }

            match &section.state {
                MultiFileSectionState::Pending => {
                    self.rows.push(ContinuousDiffRow::Loading { file_idx });
                }
                MultiFileSectionState::Loaded {
                    content,
                    render_cache,
                    ..
                } => match content {
                    DiffContent::Binary => {
                        self.rows.push(ContinuousDiffRow::Notice {
                            file_idx,
                            message_key: "diff.continuous.binary",
                        });
                    }
                    DiffContent::LfsPointer => {
                        self.rows.push(ContinuousDiffRow::Notice {
                            file_idx,
                            message_key: "diff.continuous.lfs_pointer",
                        });
                    }
                    DiffContent::Empty => {
                        self.rows.push(ContinuousDiffRow::Notice {
                            file_idx,
                            message_key: "diff.continuous.no_diff",
                        });
                    }
                    DiffContent::Hunks(hunks) => {
                        let mut emitted = 0usize;
                        let mut truncated = false;
                        for (hunk_idx, hunk) in hunks.iter().enumerate() {
                            if emitted >= MAX_CONTINUOUS_ROWS_PER_FILE {
                                truncated = true;
                                break;
                            }
                            self.rows
                                .push(ContinuousDiffRow::HunkHeader { file_idx, hunk_idx });
                            emitted += 1;

                            match mode {
                                DiffViewMode::SideBySide => {
                                    let row_count = render_cache
                                        .as_deref()
                                        .and_then(|c| c.hunks.get(hunk_idx))
                                        .map(|h| h.sbs_rows.len())
                                        .unwrap_or(0);
                                    for row_idx in 0..row_count {
                                        if emitted >= MAX_CONTINUOUS_ROWS_PER_FILE {
                                            truncated = true;
                                            break;
                                        }
                                        self.rows.push(ContinuousDiffRow::SbsRow {
                                            file_idx,
                                            hunk_idx,
                                            row_idx,
                                        });
                                        emitted += 1;
                                    }
                                }
                                DiffViewMode::Unified => {
                                    let mut old_ln = hunk.old_start;
                                    let mut new_ln = hunk.new_start;
                                    for (line_idx, (kind, _)) in hunk.lines.iter().enumerate() {
                                        if emitted >= MAX_CONTINUOUS_ROWS_PER_FILE {
                                            truncated = true;
                                            break;
                                        }
                                        let (old_line_no, new_line_no) = match kind {
                                            DiffLineKind::Added => {
                                                let n = new_ln;
                                                new_ln += 1;
                                                (None, Some(n))
                                            }
                                            DiffLineKind::Removed => {
                                                let o = old_ln;
                                                old_ln += 1;
                                                (Some(o), None)
                                            }
                                            DiffLineKind::Context | DiffLineKind::Padding => {
                                                let o = old_ln;
                                                let n = new_ln;
                                                old_ln += 1;
                                                new_ln += 1;
                                                (Some(o), Some(n))
                                            }
                                        };
                                        self.rows.push(ContinuousDiffRow::UnifiedRow {
                                            file_idx,
                                            hunk_idx,
                                            line_idx,
                                            old_line_no,
                                            new_line_no,
                                        });
                                        emitted += 1;
                                    }
                                }
                            }
                            if truncated {
                                break;
                            }
                        }
                        if truncated {
                            self.rows.push(ContinuousDiffRow::Notice {
                                file_idx,
                                message_key: "diff.continuous.truncated",
                            });
                        }
                    }
                },
            }
        }
    }

    /// Return the section index owning `row_idx` in O(log N) time.
    pub(crate) fn section_index_for_row(&self, row_idx: usize) -> usize {
        if self.section_start_rows.is_empty() {
            return 0;
        }
        let pos = self
            .section_start_rows
            .partition_point(|&start| start <= row_idx);
        pos.saturating_sub(1)
            .min(self.sections.len().saturating_sub(1))
    }

    /// Collect up to `max_batch` pending, non-loading file indices overlapping `row_range`
    /// plus `prefetch_files` sections before and after.
    pub(crate) fn visible_pending_files(
        &self,
        row_range: std::ops::Range<usize>,
        prefetch_files: usize,
        max_batch: usize,
    ) -> Vec<usize> {
        if self.sections.is_empty() || row_range.is_empty() || max_batch == 0 {
            return Vec::new();
        }
        let first_sec = self.section_index_for_row(row_range.start);
        let last_sec = self.section_index_for_row(row_range.end.saturating_sub(1));
        let lo = first_sec.saturating_sub(prefetch_files);
        let hi = (last_sec + prefetch_files).min(self.sections.len().saturating_sub(1));

        let mut out = Vec::new();
        for idx in lo..=hi {
            let sec = &self.sections[idx];
            if matches!(sec.state, MultiFileSectionState::Pending)
                && !self.loading_paths.contains(&sec.path)
            {
                out.push(idx);
                if out.len() >= max_batch {
                    break;
                }
            }
        }
        out
    }

    pub(crate) fn loaded_count(&self) -> usize {
        self.sections
            .iter()
            .filter(|s| matches!(s.state, MultiFileSectionState::Loaded { .. }))
            .count()
    }

    /// Evict `Loaded` sections more than `keep_radius` files away from
    /// `anchor_file` back to `Pending` so memory stays bounded while scrolling
    /// through large multi-file commits or working trees.
    pub(crate) fn evict_distant_sections(
        &mut self,
        anchor_file: usize,
        keep_radius: usize,
    ) -> usize {
        let mut evicted = 0usize;
        for (idx, sec) in self.sections.iter_mut().enumerate() {
            if idx.abs_diff(anchor_file) > keep_radius
                && matches!(sec.state, MultiFileSectionState::Loaded { .. })
                && !self.loading_paths.contains(&sec.path)
            {
                sec.state = MultiFileSectionState::Pending;
                evicted += 1;
            }
        }
        evicted
    }
}

fn working_change_code(staged: Option<ChangeKind>, unstaged: Option<ChangeKind>) -> &'static str {
    match unstaged.or(staged) {
        Some(ChangeKind::Added) => "A",
        Some(ChangeKind::Deleted) => "D",
        Some(ChangeKind::Renamed) => "R",
        Some(ChangeKind::Copied) => "C",
        Some(ChangeKind::Conflicted) => "U",
        Some(ChangeKind::Untracked) => "?",
        _ => "M",
    }
}

fn change_code_color(code: &str, t: &graft_theme_intui::IntUiTokens) -> u32 {
    match code {
        "A" | "?" => t.git_added,
        "D" => t.git_deleted,
        "R" | "C" => t.accent,
        "U" => t.git_conflict,
        _ => t.git_modified,
    }
}

impl GraftWindow {
    /// Toggle continuous multi-file diff mode and initialize/clear its virtualized state.
    pub(crate) fn toggle_diff_all_files_mode(&mut self, cx: &mut Context<Self>) {
        self.diff_opts.all_files_mode = !self.diff_opts.all_files_mode;
        if self.diff_opts.all_files_mode {
            self.sync_continuous_diff_state(cx);
        } else {
            self.diff_data.continuous_state = None;
            self.diff_data.continuous_top_row.set(0);
        }
        cx.notify();
    }

    /// Refresh working-tree continuous diff after a repository reload when active.
    pub(crate) fn refresh_continuous_diff_after_reload(&mut self, cx: &mut Context<Self>) {
        if !self.diff_opts.all_files_mode {
            return;
        }
        let is_working_or_none = matches!(
            self.diff_data.continuous_state.as_ref().map(|s| &s.scope),
            Some(MultiFileDiffScope::WorkingTree) | None
        );
        if is_working_or_none {
            self.invalidate_continuous_diff_state();
            self.sync_continuous_diff_state(cx);
        }
    }

    /// Drop cached continuous diff sections (e.g. on repo switch or diff option change).
    pub(crate) fn invalidate_continuous_diff_state(&mut self) {
        self.diff_data.continuous_generation = self.diff_data.continuous_generation.wrapping_add(1);
        self.diff_data.continuous_state = None;
        self.diff_data.continuous_top_row.set(0);
    }

    /// Rebuild flat rows when switching between Side-by-Side and Unified while in All Files mode.
    pub(crate) fn rebuild_continuous_diff_rows_for_mode(&mut self) {
        let mode = self.diff_opts.view_mode;
        if let Some(state) = self.diff_data.continuous_state.as_mut()
            && state.rows_mode != mode
        {
            let prev_file = state.section_index_for_row(self.diff_data.continuous_top_row.get());
            state.rebuild_rows(mode);
            let new_row = state
                .section_start_rows
                .get(prev_file)
                .copied()
                .unwrap_or(0);
            self.diff_data.continuous_top_row.set(new_row);
            self.diff_data
                .continuous_scroll_handle
                .scroll_to_item(new_row, ScrollStrategy::Top);
        }
    }

    /// Ensure `diff_continuous_state` matches the currently selected commit or working tree.
    pub(crate) fn sync_continuous_diff_state(&mut self, cx: &mut Context<Self>) {
        if !self.diff_opts.all_files_mode {
            return;
        }

        let target: Option<(MultiFileDiffScope, Vec<MultiFileSection>)> =
            if let (Some(oid), Some(details)) = (
                self.commit_selection.selected_oid.clone(),
                self.commit_selection.details.as_ref(),
            ) {
                let active_parent = self.commit_selection.selected_parent_oid.clone();
                let active_files: &[graft_git_core::pool::CommitFileChange] =
                    if details.parents.len() >= 2 && !details.merge_parents.is_empty() {
                        active_parent
                            .as_deref()
                            .and_then(|p| {
                                details
                                    .merge_parents
                                    .iter()
                                    .find(|mp| mp.parent_oid == p)
                                    .map(|mp| mp.files.as_slice())
                            })
                            .or_else(|| details.merge_parents.first().map(|mp| mp.files.as_slice()))
                            .unwrap_or(&details.files)
                    } else {
                        &details.files
                    };
                if active_files.len() > 1 {
                    let sections = active_files
                        .iter()
                        .map(|f| MultiFileSection {
                            path: f.path.clone(),
                            original_path: f.original_path.clone(),
                            change_code: commit_change_code(f.status),
                            staged_only: false,
                            collapsed: false,
                            state: MultiFileSectionState::Pending,
                        })
                        .collect();
                    Some((
                        MultiFileDiffScope::Commit {
                            oid,
                            parent_oid: active_parent,
                        },
                        sections,
                    ))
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
                    let sections = wt_entries
                        .iter()
                        .map(|e| MultiFileSection {
                            path: e.path.clone(),
                            original_path: e.original_path.clone(),
                            change_code: working_change_code(e.staged, e.unstaged),
                            staged_only: e.staged.is_some() && e.unstaged.is_none(),
                            collapsed: false,
                            state: MultiFileSectionState::Pending,
                        })
                        .collect();
                    Some((MultiFileDiffScope::WorkingTree, sections))
                } else {
                    None
                }
            };

        let Some((scope, sections)) = target else {
            self.diff_data.continuous_state = None;
            self.diff_data.continuous_top_row.set(0);
            return;
        };

        let already_matches = self.diff_data.continuous_state.as_ref().is_some_and(|st| {
            st.scope == scope
                && st.sections.len() == sections.len()
                && st
                    .sections
                    .iter()
                    .zip(sections.iter())
                    .all(|(a, b)| a.path == b.path && a.staged_only == b.staged_only)
        });
        if already_matches {
            self.rebuild_continuous_diff_rows_for_mode();
            return;
        }

        self.diff_data.continuous_generation = self.diff_data.continuous_generation.wrapping_add(1);
        let generation = self.diff_data.continuous_generation;
        let state = MultiFileDiffState::new(scope, sections, generation, self.diff_opts.view_mode);

        // Locate currently active file so we start scrolled at it and eagerly load around it.
        let active_path = self
            .commit_selection
            .selected_file
            .as_deref()
            .or(self.selected_file_path.as_deref());
        let initial_file_idx = active_path
            .and_then(|ap| state.sections.iter().position(|s| s.path == ap))
            .unwrap_or(0);
        let initial_row = state
            .section_start_rows
            .get(initial_file_idx)
            .copied()
            .unwrap_or(0);

        let lo = initial_file_idx.saturating_sub(1);
        let hi = (initial_file_idx + CONTINUOUS_BATCH_LIMIT).min(state.sections.len());
        let initial_batch: Vec<usize> = (lo..hi).collect();

        self.diff_data.continuous_state = Some(state);
        self.diff_data.continuous_top_row.set(initial_row);
        self.diff_data
            .continuous_scroll_handle
            .scroll_to_item(initial_row, ScrollStrategy::Top);

        self.request_continuous_diff_batch(initial_batch, cx);
    }

    /// Background-load a batch of pending file sections for continuous diff mode.
    pub(crate) fn request_continuous_diff_batch(
        &mut self,
        file_indices: Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.diff_data.continuous_state.as_mut() else {
            return;
        };
        let generation = state.generation;
        let scope = state.scope.clone();

        let mut targets: Vec<(usize, String, Option<String>, bool)> = Vec::new();
        for idx in file_indices {
            if let Some(sec) = state.sections.get(idx)
                && matches!(sec.state, MultiFileSectionState::Pending)
                && !state.loading_paths.contains(&sec.path)
            {
                state.loading_paths.insert(sec.path.clone());
                targets.push((
                    idx,
                    sec.path.clone(),
                    sec.original_path.clone(),
                    sec.staged_only,
                ));
                if targets.len() >= CONTINUOUS_BATCH_LIMIT {
                    break;
                }
            }
        }
        if targets.is_empty() {
            return;
        }

        let repo = self.active_repo_path();
        let pool = self.pool.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let diff_options = self.diff_data.options;

        cx.spawn(async move |this, cx| {
            let loaded = run_bg(&bg_rt, async move {
                let mut results = Vec::with_capacity(targets.len());
                for (idx, path, original_path, staged_only) in targets {
                    let outcome = match &scope {
                        MultiFileDiffScope::Commit { oid, parent_oid } => pool
                            .load_commit_diff(
                                &repo,
                                parent_oid.as_deref(),
                                oid,
                                &path,
                                original_path.as_deref(),
                                diff_options,
                            )
                            .await
                            .ok(),
                        MultiFileDiffScope::WorkingTree => pool
                            .load_working_diff(&repo, &path, staged_only, diff_options)
                            .await
                            .ok(),
                    };
                    let (content, syntax, render_cache) = match outcome {
                        Some(DiffLoadOutcome::FullPair {
                            old_bytes,
                            new_bytes,
                        }) => GraftWindow::compute_diff_payload(
                            &path,
                            &old_bytes,
                            &new_bytes,
                            diff_options,
                        ),
                        Some(DiffLoadOutcome::StreamingLarge { hunks, .. }) => {
                            if hunks.is_empty() {
                                (DiffContent::Empty, None, None)
                            } else {
                                let rc = Some(Arc::new(DiffRenderCache::from_hunks(&hunks)));
                                (DiffContent::Hunks(Arc::new(hunks)), None, rc)
                            }
                        }
                        Some(DiffLoadOutcome::Binary { .. }) => (DiffContent::Binary, None, None),
                        None => (DiffContent::Empty, None, None),
                    };
                    let stats = match &content {
                        DiffContent::Hunks(hunks) => compute_diff_stats(hunks),
                        _ => DiffStats {
                            added: 0,
                            deleted: 0,
                        },
                    };
                    results.push((idx, path, content, syntax, render_cache, stats));
                }
                results
            })
            .await
            .ok();

            let _ = this.update(cx, |view, cx| {
                let Some(results) = loaded else {
                    return;
                };
                let mode = view.diff_opts.view_mode;
                let Some(st) = view.diff_data.continuous_state.as_mut() else {
                    return;
                };
                if st.generation != generation {
                    return;
                }

                // Preserve which file the user is currently looking at when rows above expand.
                let anchor_file = st.section_index_for_row(view.diff_data.continuous_top_row.get());
                let anchor_old_start = st.section_start_rows.get(anchor_file).copied().unwrap_or(0);
                let anchor_offset = view
                    .diff_data
                    .continuous_top_row
                    .get()
                    .saturating_sub(anchor_old_start);

                for (idx, path, content, syntax, render_cache, stats) in results {
                    st.loading_paths.remove(&path);
                    if let Some(sec) = st.sections.get_mut(idx)
                        && sec.path == path
                    {
                        sec.state = MultiFileSectionState::Loaded {
                            content,
                            syntax,
                            render_cache,
                            stats,
                        };
                    }
                }
                st.evict_distant_sections(anchor_file, CONTINUOUS_KEEP_WINDOW_FILES);
                st.rebuild_rows(mode);

                let anchor_new_start = st.section_start_rows.get(anchor_file).copied().unwrap_or(0);
                if anchor_new_start != anchor_old_start {
                    let adjusted =
                        (anchor_new_start + anchor_offset).min(st.rows.len().saturating_sub(1));
                    view.diff_data.continuous_top_row.set(adjusted);
                    view.diff_data
                        .continuous_scroll_handle
                        .scroll_to_item(adjusted, ScrollStrategy::Top);
                }

                cx.notify();
            });
        })
        .detach();
    }

    /// Scroll the virtualized continuous diff directly to `file_idx`'s section header.
    pub(crate) fn jump_continuous_diff_to_file(&mut self, file_idx: usize, cx: &mut Context<Self>) {
        let Some(state) = self.diff_data.continuous_state.as_ref() else {
            return;
        };
        if file_idx >= state.sections.len() {
            return;
        }
        let start_row = state.section_start_rows.get(file_idx).copied().unwrap_or(0);
        self.diff_data.continuous_top_row.set(start_row);
        self.diff_data
            .continuous_scroll_handle
            .scroll_to_item(start_row, ScrollStrategy::Top);

        let lo = file_idx.saturating_sub(1);
        let hi = (file_idx + CONTINUOUS_PREFETCH_FILES + 2).min(state.sections.len());
        let batch: Vec<usize> = (lo..hi).collect();
        self.request_continuous_diff_batch(batch, cx);
        cx.notify();
    }

    /// Collapse or expand a single file section in continuous diff mode.
    pub(crate) fn toggle_continuous_diff_section(
        &mut self,
        file_idx: usize,
        cx: &mut Context<Self>,
    ) {
        let mode = self.diff_opts.view_mode;
        if let Some(state) = self.diff_data.continuous_state.as_mut()
            && let Some(sec) = state.sections.get_mut(file_idx)
        {
            sec.collapsed = !sec.collapsed;
            state.rebuild_rows(mode);
            cx.notify();
        }
    }

    /// Expand or collapse all sections in continuous diff mode.
    pub(crate) fn set_all_continuous_diff_collapsed(
        &mut self,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) {
        let mode = self.diff_opts.view_mode;
        if let Some(state) = self.diff_data.continuous_state.as_mut() {
            for sec in &mut state.sections {
                sec.collapsed = collapsed;
            }
            state.rebuild_rows(mode);
            self.diff_data.continuous_top_row.set(0);
            self.diff_data
                .continuous_scroll_handle
                .scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    /// Exit All Files mode and open the given file directly in single-file diff mode.
    pub(crate) fn open_continuous_file_single(
        &mut self,
        file_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.diff_data.continuous_state.as_ref() else {
            return;
        };
        let Some(sec) = state.sections.get(file_idx) else {
            return;
        };
        let path = sec.path.clone();
        let staged_only = sec.staged_only;
        let scope = state.scope.clone();

        self.diff_opts.all_files_mode = false;
        self.diff_data.continuous_state = None;
        self.diff_data.continuous_top_row.set(0);

        match scope {
            MultiFileDiffScope::Commit { oid, parent_oid } => {
                self.select_commit_file_against_parent(oid, parent_oid, path, cx);
            }
            MultiFileDiffScope::WorkingTree => {
                let s = if staged_only {
                    DiffStagedScope::Staged
                } else {
                    DiffStagedScope::Unstaged
                };
                self.select_working_file(path, s, window, cx);
            }
        }
    }

    /// Render the virtualized multi-file continuous diff body with a pinned sticky file header.
    pub(super) fn render_continuous_diff_view(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.diff_opts.all_files_mode {
            return None;
        }
        let state = self.diff_data.continuous_state.as_ref()?;
        if state.sections.len() <= 1 {
            return None;
        }

        let t = p.tokens;
        let total_files = state.sections.len();
        let loaded_files = state.loaded_count();
        let total_rows = state.rows.len();
        let top_row = self.diff_data.continuous_top_row.get();
        let sticky_idx = state.section_index_for_row(top_row);
        let sticky_sec = &state.sections[sticky_idx];
        let (sticky_name, sticky_dir) = split_file_dir_name(&sticky_sec.path);
        let sticky_name = sticky_name.to_string();
        let sticky_dir = sticky_dir.map(str::to_string);
        let sticky_color = change_code_color(sticky_sec.change_code, &t);
        let sticky_stats = match &sticky_sec.state {
            MultiFileSectionState::Loaded { stats, .. } => Some(*stats),
            MultiFileSectionState::Pending => None,
        };
        let all_collapsed = state.sections.iter().all(|s| s.collapsed);

        // Sticky file header pinned directly above the virtualized uniform_list.
        let sticky_header = div()
            .id("diff-continuous-sticky-header")
            .h(p.s(28.0))
            .w_full()
            .px(p.s(8.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(8.0))
            .bg(rgb(t.panel_surface))
            .border_b_1()
            .border_color(rgb(t.hairline_border))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .child(
                        IntIconButton::new(
                            "diff-sticky-collapse",
                            if sticky_sec.collapsed {
                                "icons/ui/chevron-right.svg"
                            } else {
                                "icons/ui/chevron-down.svg"
                            },
                            p,
                        )
                        .tooltip(if sticky_sec.collapsed {
                            translate("diff.continuous.expand_file")
                        } else {
                            translate("diff.continuous.collapse_file")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_continuous_diff_section(sticky_idx, cx);
                        })),
                    )
                    .child(
                        div()
                            .px(p.s(4.0))
                            .py(p.s(1.0))
                            .rounded(p.s(3.0))
                            .bg(rgb(t.hover_surface))
                            .font_family(p.mono_font.clone())
                            .text_size(p.font(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(sticky_color))
                            .child(sticky_sec.change_code),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(p.s(4.0))
                            .overflow_hidden()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_bright))
                                    .whitespace_nowrap()
                                    .child(sticky_name),
                            )
                            .when_some(sticky_dir, |el, dir| {
                                el.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(dir),
                                )
                            }),
                    )
                    .when_some(sticky_stats, |el, st| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(4.0))
                                .flex_shrink_0()
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
                                .when(st.added > 0, |d| {
                                    d.child(
                                        div()
                                            .text_color(rgb(t.git_added))
                                            .child(format!("+{}", st.added)),
                                    )
                                })
                                .when(st.deleted > 0, |d| {
                                    d.child(
                                        div()
                                            .text_color(rgb(t.git_deleted))
                                            .child(format!("-{}", st.deleted)),
                                    )
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(4.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .px(p.s(5.0))
                            .py(p.s(1.0))
                            .rounded(p.s(3.0))
                            .bg(rgb(t.hover_surface))
                            .font_family(p.mono_font.clone())
                            .text_size(p.font(10.0))
                            .text_color(rgb(t.text_secondary))
                            .child(format!(
                                "{} / {} ({loaded_files} {})",
                                sticky_idx + 1,
                                total_files,
                                translate("diff.continuous.loaded_suffix")
                            )),
                    )
                    .child(
                        IntIconButton::new("diff-sticky-prev-file", "icons/ui/arrow-up.svg", p)
                            .disabled(sticky_idx == 0)
                            .tooltip(translate("diff.continuous.prev_file"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if sticky_idx > 0 {
                                    this.jump_continuous_diff_to_file(sticky_idx - 1, cx);
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new("diff-sticky-next-file", "icons/ui/arrow-down.svg", p)
                            .disabled(sticky_idx + 1 >= total_files)
                            .tooltip(translate("diff.continuous.next_file"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if sticky_idx + 1 < total_files {
                                    this.jump_continuous_diff_to_file(sticky_idx + 1, cx);
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new(
                            "diff-sticky-collapse-all",
                            if all_collapsed {
                                "icons/ui/expand-all.svg"
                            } else {
                                "icons/ui/collapse-all.svg"
                            },
                            p,
                        )
                        .tooltip(if all_collapsed {
                            translate("diff.continuous.expand_all")
                        } else {
                            translate("diff.continuous.collapse_all")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_all_continuous_diff_collapsed(!all_collapsed, cx);
                        })),
                    )
                    .child(
                        IntIconButton::new("diff-sticky-open-single", "icons/ui/diff.svg", p)
                            .tooltip(translate("diff.continuous.open_single"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_continuous_file_single(sticky_idx, window, cx);
                            })),
                    ),
            );

        let p_list = p.clone();
        let top_row_cell = std::rc::Rc::clone(&self.diff_data.continuous_top_row);
        let line_h = px(p.code_s_f32(DIFF_LINE_HEIGHT_PX));

        let vlist = uniform_list(
            "diff-continuous-virtual-list",
            total_rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let Some(st) = this.diff_data.continuous_state.as_ref() else {
                    return Vec::new();
                };

                // Track top visible row for sticky file header & active file pill highlight.
                let prev_top = top_row_cell.get();
                if range.start != prev_top {
                    let prev_sec = st.section_index_for_row(prev_top);
                    let cur_sec = st.section_index_for_row(range.start);
                    top_row_cell.set(range.start);
                    if cur_sec != prev_sec {
                        cx.spawn(async move |this, cx| {
                            let _ = this.update(cx, |_, cx| {
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                }

                // Trigger viewport-driven lazy loading for visible + nearby pending files.
                let pending = st.visible_pending_files(
                    range.clone(),
                    CONTINUOUS_PREFETCH_FILES,
                    CONTINUOUS_BATCH_LIMIT,
                );
                if !pending.is_empty() {
                    cx.spawn(async move |this, cx| {
                        let _ = this.update(cx, |v, cx| {
                            v.request_continuous_diff_batch(pending, cx);
                        });
                    })
                    .detach();
                }

                let mut items = Vec::with_capacity(range.len());
                for row_idx in range {
                    let Some(row) = st.rows.get(row_idx) else {
                        continue;
                    };
                    items.push(this.render_continuous_row(st, row_idx, row, line_h, &p_list, cx));
                }
                items
            }),
        )
        .track_scroll(&self.diff_data.continuous_scroll_handle)
        .size_full();

        Some(
            div()
                .id("diff-continuous-root")
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(rgb(t.editor_bg))
                .child(sticky_header)
                .child(div().flex_1().min_h_0().w_full().child(vlist))
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_continuous_row(
        &self,
        state: &MultiFileDiffState,
        global_row_idx: usize,
        row: &ContinuousDiffRow,
        line_h: Pixels,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        match row {
            ContinuousDiffRow::FileHeader { file_idx } => {
                let fidx = *file_idx;
                let Some(sec) = state.sections.get(fidx) else {
                    return div().h(line_h).w_full().into_any_element();
                };
                let (name, dir) = split_file_dir_name(&sec.path);
                let name = name.to_string();
                let dir = dir.map(str::to_string);
                let badge_col = change_code_color(sec.change_code, &t);
                let stats = match &sec.state {
                    MultiFileSectionState::Loaded { stats, .. } => Some(*stats),
                    MultiFileSectionState::Pending => None,
                };
                div()
                    .id(SharedString::from(format!("diff-cont-hdr-{fidx}")))
                    .h(line_h)
                    .w_full()
                    .px(p.s(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(6.0))
                    .bg(rgb(t.panel_surface))
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_continuous_diff_section(fidx, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .child(p.icon(
                                if sec.collapsed {
                                    "icons/ui/chevron-right.svg"
                                } else {
                                    "icons/ui/chevron-down.svg"
                                },
                                IconSize::Xs,
                                t.text_muted,
                            ))
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(badge_col))
                                    .child(sec.change_code),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_bright))
                                    .whitespace_nowrap()
                                    .child(name),
                            )
                            .when_some(dir, |el, dir| {
                                el.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(dir),
                                )
                            }),
                    )
                    .when_some(stats, |el, st| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(4.0))
                                .flex_shrink_0()
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(10.0))
                                .when(st.added > 0, |d| {
                                    d.child(
                                        div()
                                            .text_color(rgb(t.git_added))
                                            .child(format!("+{}", st.added)),
                                    )
                                })
                                .when(st.deleted > 0, |d| {
                                    d.child(
                                        div()
                                            .text_color(rgb(t.git_deleted))
                                            .child(format!("-{}", st.deleted)),
                                    )
                                }),
                        )
                    })
                    .into_any_element()
            }
            ContinuousDiffRow::Loading { file_idx } => div()
                .id(SharedString::from(format!("diff-cont-load-{file_idx}")))
                .h(line_h)
                .w_full()
                .px(p.s(28.0))
                .flex()
                .items_center()
                .text_size(p.font(11.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.continuous.loading"))
                .into_any_element(),
            ContinuousDiffRow::Notice {
                file_idx,
                message_key,
            } => div()
                .id(SharedString::from(format!(
                    "diff-cont-notice-{file_idx}-{global_row_idx}"
                )))
                .h(line_h)
                .w_full()
                .px(p.s(28.0))
                .flex()
                .items_center()
                .text_size(p.font(11.0))
                .text_color(rgb(t.text_muted))
                .child(translate(message_key))
                .into_any_element(),
            ContinuousDiffRow::HunkHeader { file_idx, hunk_idx } => {
                let header = match state.sections.get(*file_idx).map(|s| &s.state) {
                    Some(MultiFileSectionState::Loaded {
                        content: DiffContent::Hunks(hunks),
                        ..
                    }) => hunks
                        .get(*hunk_idx)
                        .map(|h| {
                            format!(
                                "@@ -{},{} +{},{} @@",
                                h.old_start, h.old_count, h.new_start, h.new_count
                            )
                        })
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                div()
                    .id(SharedString::from(format!(
                        "diff-cont-hunk-{file_idx}-{hunk_idx}"
                    )))
                    .h(line_h)
                    .w_full()
                    .px(p.s(12.0))
                    .flex()
                    .items_center()
                    .bg(rgb(t.diff_hunk_bg))
                    .font_family(p.mono_font.clone())
                    .text_size(p.font(11.0))
                    .text_color(rgb(t.text_muted))
                    .child(header)
                    .into_any_element()
            }
            ContinuousDiffRow::SbsRow {
                file_idx,
                hunk_idx,
                row_idx,
            } => self.render_continuous_sbs_row(
                state,
                *file_idx,
                *hunk_idx,
                *row_idx,
                line_h,
                p,
                Theme::global(cx),
            ),
            ContinuousDiffRow::UnifiedRow {
                file_idx,
                hunk_idx,
                line_idx,
                old_line_no,
                new_line_no,
            } => self.render_continuous_unified_row(
                state,
                *file_idx,
                *hunk_idx,
                *line_idx,
                *old_line_no,
                *new_line_no,
                line_h,
                p,
                Theme::global(cx),
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_continuous_sbs_row(
        &self,
        state: &MultiFileDiffState,
        file_idx: usize,
        hunk_idx: usize,
        row_idx: usize,
        line_h: Pixels,
        p: &IntUiPalette,
        theme: &Theme,
    ) -> AnyElement {
        let t = p.tokens;
        let MultiFileSectionState::Loaded {
            syntax,
            render_cache,
            ..
        } = &state.sections[file_idx].state
        else {
            return div().h(line_h).w_full().into_any_element();
        };
        let Some(pre) = render_cache.as_deref().and_then(|c| c.hunks.get(hunk_idx)) else {
            return div().h(line_h).w_full().into_any_element();
        };
        let Some(r) = pre.sbs_rows.get(row_idx) else {
            return div().h(line_h).w_full().into_any_element();
        };

        let syn_cache = if self.diff_opts.show_syntax {
            syntax.as_deref()
        } else {
            None
        };
        let show_words = self.diff_opts.highlight_mode == DiffHighlightMode::Words;
        let show_bg = self.diff_opts.highlight_mode != DiffHighlightMode::None;

        let is_mod = r.left_kind == DiffLineKind::Removed && r.right_kind == DiffLineKind::Added;
        let left_bg = if !show_bg {
            t.editor_bg
        } else if is_mod {
            t.diff_mod_bg
        } else {
            match r.left_kind {
                DiffLineKind::Removed => t.diff_del_bg,
                DiffLineKind::Padding => t.panel_surface,
                _ => t.editor_bg,
            }
        };
        let right_bg = if !show_bg {
            t.editor_bg
        } else if is_mod {
            t.diff_mod_bg
        } else {
            match r.right_kind {
                DiffLineKind::Added => t.diff_add_bg,
                DiffLineKind::Padding => t.panel_surface,
                _ => t.editor_bg,
            }
        };

        let empty_spans: Vec<InlineSpan> = Vec::new();
        let (lw, rw) = if show_words {
            pre.row_word_spans(row_idx)
                .map(|(a, b)| (a.as_slice(), b.as_slice()))
                .unwrap_or((&empty_spans, &empty_spans))
        } else {
            (&empty_spans[..], &empty_spans[..])
        };

        let left_syn = resolve_line_syntax(syn_cache, false, r.left_line_no, theme);
        let right_syn = resolve_line_syntax(syn_cache, true, r.right_line_no, theme);
        let left_word_bg: Hsla = rgb(if is_mod {
            t.diff_mod_word_bg
        } else {
            t.diff_del_word_bg
        })
        .into();
        let right_word_bg: Hsla = rgb(if is_mod {
            t.diff_mod_word_bg
        } else {
            t.diff_add_word_bg
        })
        .into();

        let left_text_el = cached_diff_code_line(
            &r.left_text,
            &left_syn,
            lw,
            left_word_bg,
            false,
            None,
            false,
            p,
            t.text_primary,
            line_h,
        );
        let right_text_el = cached_diff_code_line(
            &r.right_text,
            &right_syn,
            rw,
            right_word_bg,
            false,
            None,
            false,
            p,
            t.text_primary,
            line_h,
        );

        let left_ln = r
            .left_line_no
            .map(|n| format!("{n:>4}"))
            .unwrap_or_default();
        let right_ln = r
            .right_line_no
            .map(|n| format!("{n:>4}"))
            .unwrap_or_default();

        let left_pane = with_split_flex(
            div()
                .min_w_0()
                .h(line_h)
                .flex()
                .items_center()
                .bg(rgb(left_bg))
                .overflow_hidden()
                .when(self.diff_opts.show_line_numbers, |el| {
                    el.child(
                        div()
                            .w(p.code_s(40.0))
                            .pr(p.s(6.0))
                            .flex_shrink_0()
                            .text_right()
                            .font_family(p.mono_font.clone())
                            .text_size(p.code_font(11.0))
                            .text_color(rgb(t.text_muted))
                            .child(left_ln),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(p.s(6.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(12.0))
                        .child(left_text_el),
                ),
            self.diff_viewport.split_ratio,
        );

        let right_pane = with_split_flex(
            div()
                .min_w_0()
                .h(line_h)
                .flex()
                .items_center()
                .bg(rgb(right_bg))
                .overflow_hidden()
                .when(self.diff_opts.show_line_numbers, |el| {
                    el.child(
                        div()
                            .w(p.code_s(40.0))
                            .pr(p.s(6.0))
                            .flex_shrink_0()
                            .text_right()
                            .font_family(p.mono_font.clone())
                            .text_size(p.code_font(11.0))
                            .text_color(rgb(t.text_muted))
                            .child(right_ln),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(p.s(6.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(12.0))
                        .child(right_text_el),
                ),
            1.0 - self.diff_viewport.split_ratio,
        );

        div()
            .id(SharedString::from(format!(
                "diff-cont-sbs-{file_idx}-{hunk_idx}-{row_idx}"
            )))
            .h(line_h)
            .w_full()
            .flex()
            .items_center()
            .child(left_pane)
            .child(div().w(px(1.0)).h_full().bg(rgb(t.hairline_border)))
            .child(right_pane)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_continuous_unified_row(
        &self,
        state: &MultiFileDiffState,
        file_idx: usize,
        hunk_idx: usize,
        line_idx: usize,
        old_line_no: Option<usize>,
        new_line_no: Option<usize>,
        line_h: Pixels,
        p: &IntUiPalette,
        theme: &Theme,
    ) -> AnyElement {
        let t = p.tokens;
        let MultiFileSectionState::Loaded {
            content: DiffContent::Hunks(hunks),
            syntax,
            render_cache,
            ..
        } = &state.sections[file_idx].state
        else {
            return div().h(line_h).w_full().into_any_element();
        };
        let Some((kind, text)) = hunks.get(hunk_idx).and_then(|h| h.lines.get(line_idx)) else {
            return div().h(line_h).w_full().into_any_element();
        };

        let syn_cache = if self.diff_opts.show_syntax {
            syntax.as_deref()
        } else {
            None
        };
        let show_words = self.diff_opts.highlight_mode == DiffHighlightMode::Words;
        let show_bg = self.diff_opts.highlight_mode != DiffHighlightMode::None;
        let pre = render_cache.as_deref().and_then(|c| c.hunks.get(hunk_idx));

        let (bg, gutter_col, syn, word_spans, word_bg) = match kind {
            DiffLineKind::Added => {
                let syn = resolve_line_syntax(syn_cache, true, new_line_no, theme);
                let ws = if show_words {
                    new_line_no
                        .and_then(|ln| pre.map(|p| p.new_word_spans(ln)))
                        .unwrap_or(&[])
                } else {
                    &[]
                };
                (
                    if show_bg { t.diff_add_bg } else { t.editor_bg },
                    Some(t.diff_add_gutter),
                    syn,
                    ws,
                    rgb(t.diff_add_word_bg).into(),
                )
            }
            DiffLineKind::Removed => {
                let syn = resolve_line_syntax(syn_cache, false, old_line_no, theme);
                let ws = if show_words {
                    old_line_no
                        .and_then(|ln| pre.map(|p| p.old_word_spans(ln)))
                        .unwrap_or(&[])
                } else {
                    &[]
                };
                (
                    if show_bg { t.diff_del_bg } else { t.editor_bg },
                    Some(t.diff_del_gutter),
                    syn,
                    ws,
                    rgb(t.diff_del_word_bg).into(),
                )
            }
            DiffLineKind::Context | DiffLineKind::Padding => {
                let syn = resolve_line_syntax(syn_cache, true, new_line_no, theme);
                (t.editor_bg, None, syn, &[][..], rgb(t.editor_bg).into())
            }
        };

        let styled = cached_diff_code_line(
            text,
            &syn,
            word_spans,
            word_bg,
            false,
            None,
            false,
            p,
            t.text_primary,
            line_h,
        );

        let old_lbl = old_line_no.map(|n| format!("{n:>4}")).unwrap_or_default();
        let new_lbl = new_line_no.map(|n| format!("{n:>4}")).unwrap_or_default();

        div()
            .id(SharedString::from(format!(
                "diff-cont-uni-{file_idx}-{hunk_idx}-{line_idx}"
            )))
            .h(line_h)
            .w_full()
            .flex()
            .items_center()
            .bg(rgb(bg))
            .overflow_hidden()
            .child(
                div()
                    .w(px(3.0))
                    .h_full()
                    .flex_shrink_0()
                    .when_some(gutter_col, |el, c| el.bg(rgb(c))),
            )
            .when(self.diff_opts.show_line_numbers, |el| {
                el.child(
                    div()
                        .w(p.code_s(38.0))
                        .pr(p.s(4.0))
                        .flex_shrink_0()
                        .text_right()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(11.0))
                        .text_color(rgb(t.text_muted))
                        .child(old_lbl),
                )
                .child(
                    div()
                        .w(p.code_s(38.0))
                        .pr(p.s(6.0))
                        .flex_shrink_0()
                        .text_right()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(11.0))
                        .text_color(rgb(t.text_muted))
                        .child(new_lbl),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(p.s(6.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(p.mono_font.clone())
                    .text_size(p.code_font(12.0))
                    .child(styled),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ContinuousDiffRow, DiffContent, DiffRenderCache, DiffStats, DiffViewMode,
        MultiFileDiffScope, MultiFileDiffState, MultiFileSection, MultiFileSectionState,
    };
    use graft_diff_engine::{DiffHunk, DiffLineKind};
    use std::sync::Arc;

    fn sample_hunk(lines: usize) -> DiffHunk {
        DiffHunk {
            old_start: 1,
            old_count: lines,
            new_start: 1,
            new_count: lines,
            lines: (0..lines)
                .map(|i| (DiffLineKind::Context, format!("line {i}")))
                .collect(),
        }
    }

    fn make_sections(count: usize) -> Vec<MultiFileSection> {
        (0..count)
            .map(|i| MultiFileSection {
                path: format!("src/file_{i}.rs"),
                original_path: None,
                change_code: "M",
                staged_only: false,
                collapsed: false,
                state: MultiFileSectionState::Pending,
            })
            .collect()
    }

    #[test]
    fn continuous_rows_build_and_sticky_lookup_across_many_files() {
        let mut sections = make_sections(60);
        let hunks = Arc::new(vec![sample_hunk(5)]);
        let render_cache = Some(Arc::new(DiffRenderCache::from_hunks(&hunks)));
        sections[0].state = MultiFileSectionState::Loaded {
            content: DiffContent::Hunks(Arc::clone(&hunks)),
            syntax: None,
            render_cache: render_cache.clone(),
            stats: DiffStats {
                added: 2,
                deleted: 1,
            },
        };
        sections[1].collapsed = true;
        sections[1].state = MultiFileSectionState::Loaded {
            content: DiffContent::Hunks(hunks),
            syntax: None,
            render_cache,
            stats: DiffStats {
                added: 0,
                deleted: 0,
            },
        };

        let mut st = MultiFileDiffState::new(
            MultiFileDiffScope::WorkingTree,
            sections,
            1,
            DiffViewMode::SideBySide,
        );
        assert_eq!(st.section_start_rows.len(), 60);
        // Section 0: 1 FileHeader + 1 HunkHeader + 5 SbsRows = 7 rows (0..7)
        assert_eq!(st.section_start_rows[0], 0);
        assert_eq!(st.section_start_rows[1], 7);
        // Section 1 is collapsed: 1 FileHeader only (row 7)
        assert_eq!(st.section_start_rows[2], 8);
        // Section 2 is pending: 1 FileHeader + 1 Loading (rows 8, 9)
        assert_eq!(st.section_start_rows[3], 10);

        assert_eq!(st.section_index_for_row(0), 0);
        assert_eq!(st.section_index_for_row(6), 0);
        assert_eq!(st.section_index_for_row(7), 1);
        assert_eq!(st.section_index_for_row(8), 2);
        assert_eq!(st.section_index_for_row(9), 2);
        assert_eq!(st.section_index_for_row(10), 3);

        // Switching to Unified preserves section offsets for same-length context hunk.
        st.rebuild_rows(DiffViewMode::Unified);
        assert_eq!(st.section_start_rows[1], 7);
        assert!(matches!(
            st.rows[2],
            ContinuousDiffRow::UnifiedRow {
                file_idx: 0,
                hunk_idx: 0,
                line_idx: 0,
                old_line_no: Some(1),
                new_line_no: Some(1),
            }
        ));
    }

    #[test]
    fn visible_pending_files_respects_prefetch_and_batch_limit() {
        let mut st = MultiFileDiffState::new(
            MultiFileDiffScope::Commit {
                oid: "abc1234".into(),
                parent_oid: None,
            },
            make_sections(60),
            1,
            DiffViewMode::SideBySide,
        );
        // Mark file 20 as already loading.
        st.loading_paths.insert("src/file_20.rs".into());
        // Row 40..44 corresponds to sections 20..22 (each pending section is 2 rows).
        let batch = st.visible_pending_files(40..44, 3, 5);
        assert_eq!(batch.len(), 5);
        assert!(!batch.contains(&20));
        assert_eq!(batch, vec![17, 18, 19, 21, 22]);
    }

    #[test]
    fn evict_distant_sections_bounds_loaded_memory_window() {
        let mut sections = make_sections(60);
        for sec in &mut sections {
            sec.state = MultiFileSectionState::Loaded {
                content: DiffContent::Hunks(Arc::new(Vec::new())),
                syntax: None,
                render_cache: None,
                stats: DiffStats {
                    added: 0,
                    deleted: 0,
                },
            };
        }
        let mut st = MultiFileDiffState::new(
            MultiFileDiffScope::Commit {
                oid: "abc1234".into(),
                parent_oid: None,
            },
            sections,
            1,
            DiffViewMode::SideBySide,
        );
        assert_eq!(st.loaded_count(), 60);

        let evicted = st.evict_distant_sections(30, 12);
        // Keeps indices 18..=42 (25 sections); evicts 0..18 (18) + 43..60 (17) = 35.
        assert_eq!(evicted, 35);
        assert_eq!(st.loaded_count(), 25);
        assert!(matches!(
            st.sections[17].state,
            MultiFileSectionState::Pending
        ));
        assert!(matches!(
            st.sections[18].state,
            MultiFileSectionState::Loaded { .. }
        ));
        assert!(matches!(
            st.sections[42].state,
            MultiFileSectionState::Loaded { .. }
        ));
        assert!(matches!(
            st.sections[43].state,
            MultiFileSectionState::Pending
        ));
    }
}
