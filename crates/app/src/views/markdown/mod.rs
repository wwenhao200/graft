// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Low-memory native GPUI Markdown preview & Rich Diff state, sliding-window cache shedding,
//! block-level search, and source-line synchronization.

pub mod images;
pub mod render;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{ListAlignment, ListState, px};
use graft_markdown::{MarkdownDoc, MdBlock, NEAR_BLOCKS, RichDiffRow, SHED_BLOCKS};
use graft_syntax::HighlightedLines;

use self::images::ImageSourceScope;
pub use crate::config::MarkdownViewMode;

/// Display mode for Markdown files inside the Diff Viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffMarkdownMode {
    #[default]
    Code,
    Rich,
}

/// Per-document virtualized Markdown preview state.
pub struct MarkdownPreviewState {
    pub doc: Arc<MarkdownDoc>,
    pub source_text: Arc<str>,
    pub list_state: ListState,
    /// Derived `limn-hl` syntax tokens keyed by block content hash; shed outside `visible ± 32`
    /// whenever `doc.blocks.len() > SHED_BLOCKS`.
    pub code_hl_cache: RefCell<HashMap<u64, Arc<HighlightedLines>>>,
    /// Set of top-level `block_idx` whose `<details>` block is currently expanded (collapsed by default).
    pub expanded_details: HashSet<usize>,
    pub toc_open: bool,
    pub last_visible_range: Cell<(usize, usize)>,
    pub rendered_top_ix: Cell<usize>,
    pub rendered_block_range: Cell<(usize, usize)>,
    pub search_query: String,
    pub search_matches: Vec<usize>,
    pub active_search_match: usize,
}

impl MarkdownPreviewState {
    pub fn new(doc: Arc<MarkdownDoc>, source_text: Arc<str>) -> Self {
        let count = doc.blocks.len();
        Self {
            doc,
            source_text,
            list_state: ListState::new(count, ListAlignment::Top, px(240.0)),
            code_hl_cache: RefCell::new(HashMap::new()),
            expanded_details: HashSet::new(),
            toc_open: false,
            last_visible_range: Cell::new((0, 0)),
            rendered_top_ix: Cell::new(0),
            rendered_block_range: Cell::new((0, 0)),
            search_query: String::new(),
            search_matches: Vec::new(),
            active_search_match: 0,
        }
    }

    /// Replace the backing [`MarkdownDoc`] after a live edit or disk reload while preserving scroll
    /// position when possible and pruning stale `<details>` indices.
    pub fn update_doc(&mut self, doc: Arc<MarkdownDoc>, source_text: Arc<str>) {
        let old_len = self.doc.blocks.len();
        let new_len = doc.blocks.len();
        self.doc = doc;
        self.source_text = source_text;
        self.expanded_details.retain(|&idx| idx < new_len);
        if old_len != new_len {
            let prev_top = self.list_state.logical_scroll_top();
            self.list_state.reset(new_len);
            if new_len > 0 {
                let clamped_idx = prev_top.item_ix.min(new_len - 1);
                self.list_state.scroll_to_reveal_item(clamped_idx);
            }
        } else {
            // Re-measure blocks in place on content edits without losing scroll offset.
            let prev_top = self.list_state.logical_scroll_top();
            self.list_state.reset(new_len);
            if new_len > 0 {
                let clamped_idx = prev_top.item_ix.min(new_len - 1);
                self.list_state.scroll_to_reveal_item(clamped_idx);
            }
        }
        if !self.search_query.is_empty() {
            let q = self.search_query.clone();
            self.update_search(&q);
        }
    }

    /// Apply Winc's `SHED_BLOCKS = 512` / `NEAR_BLOCKS = 32` sliding-window shedding to
    /// derived `code_hl_cache` entries outside the visible window.
    pub fn shed_caches_if_needed(&self, visible_start: usize, visible_end: usize) {
        let total = self.doc.blocks.len();
        if total <= SHED_BLOCKS {
            return;
        }
        let keep_start = visible_start.saturating_sub(NEAR_BLOCKS);
        let keep_end = visible_end.saturating_add(NEAR_BLOCKS).min(total);
        let mut keep_hashes = HashSet::with_capacity(keep_end.saturating_sub(keep_start));
        for idx in keep_start..keep_end {
            if matches!(self.doc.blocks[idx], MdBlock::Code(_)) {
                keep_hashes.insert(self.doc.hashes[idx]);
            }
        }
        let mut cache = self.code_hl_cache.borrow_mut();
        cache.retain(|h, _| keep_hashes.contains(h));
        if cache.capacity() > cache.len().saturating_mul(4).max(32) {
            cache.shrink_to_fit();
        }
    }

    /// Jump smoothly to the heading matching `slug` (e.g. from TOC click or `#anchor` link).
    pub fn jump_to_slug(&self, slug: &str) -> bool {
        let target = slug.strip_prefix('#').unwrap_or(slug);
        if let Some(entry) = self.doc.toc.iter().find(|e| e.slug == target) {
            self.list_state.scroll_to_reveal_item(entry.block_idx);
            return true;
        }
        for (idx, blk) in self.doc.blocks.iter().enumerate() {
            if let MdBlock::Heading(h) = blk
                && h.slug == target
            {
                self.list_state.scroll_to_reveal_item(idx);
                return true;
            }
        }
        false
    }

    /// Sync preview scroll position to a 0-based source line (used by `Split` mode).
    pub fn sync_to_source_line(&self, line_0based: usize) {
        if self.doc.source_lines.is_empty() {
            return;
        }
        let idx = self
            .doc
            .source_lines
            .partition_point(|&ln| ln <= line_0based)
            .saturating_sub(1);
        self.list_state.scroll_to_reveal_item(idx);
    }

    /// Run case-insensitive block-level plain-text search for `Ctrl+F` in `Preview` mode.
    pub fn update_search(&mut self, query: &str) {
        self.search_query = query.to_string();
        self.search_matches.clear();
        self.active_search_match = 0;
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        let needle = q.to_lowercase();
        for (idx, blk) in self.doc.blocks.iter().enumerate() {
            if blk.plain_text().to_lowercase().contains(&needle) {
                self.search_matches.push(idx);
            }
        }
        if let Some(&first_blk) = self.search_matches.first() {
            self.list_state.scroll_to_reveal_item(first_blk);
        }
    }

    pub fn step_search_match(&mut self, delta: isize) -> Option<usize> {
        let len = self.search_matches.len();
        if len == 0 {
            return None;
        }
        let next = if delta >= 0 {
            (self.active_search_match + delta as usize) % len
        } else {
            let back = (-delta) as usize % len;
            (self.active_search_match + len - back) % len
        };
        self.active_search_match = next;
        let blk = self.search_matches[next];
        self.list_state.scroll_to_reveal_item(blk);
        Some(blk)
    }

    /// Extract the raw Markdown source slice for `block_idx` ("Copy Markdown Source").
    pub fn block_markdown_source(&self, block_idx: usize) -> String {
        if let Some(range) = self.doc.source_ranges.get(block_idx)
            && range.start <= range.end
            && range.end <= self.source_text.len()
            && self.source_text.is_char_boundary(range.start)
            && self.source_text.is_char_boundary(range.end)
        {
            return self.source_text[range.start..range.end].to_string();
        }
        self.doc
            .blocks
            .get(block_idx)
            .map(MdBlock::plain_text)
            .unwrap_or_default()
    }
}

/// Active virtualized Rich Diff state for a single `.md` diff view (dropped immediately when
/// switching back to `Code Diff` or selecting another file).
pub struct MarkdownRichDiffState {
    pub doc_rel_path: String,
    pub old_doc: Arc<MarkdownDoc>,
    pub new_doc: Arc<MarkdownDoc>,
    pub old_source: Arc<str>,
    pub new_source: Arc<str>,
    pub rows: Vec<RichDiffRow>,
    pub old_image_scope: ImageSourceScope,
    pub new_image_scope: ImageSourceScope,
    pub list_state: ListState,
    pub code_hl_cache: RefCell<HashMap<u64, Arc<HighlightedLines>>>,
    pub expanded_details: HashSet<(bool, usize)>,
    pub last_visible_range: Cell<(usize, usize)>,
    pub rendered_top_ix: Cell<usize>,
    pub rendered_row_range: Cell<(usize, usize)>,
}

impl MarkdownRichDiffState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        doc_rel_path: String,
        old_doc: Arc<MarkdownDoc>,
        new_doc: Arc<MarkdownDoc>,
        old_source: Arc<str>,
        new_source: Arc<str>,
        rows: Vec<RichDiffRow>,
        old_image_scope: ImageSourceScope,
        new_image_scope: ImageSourceScope,
    ) -> Self {
        let count = rows.len();
        Self {
            doc_rel_path,
            old_doc,
            new_doc,
            old_source,
            new_source,
            rows,
            old_image_scope,
            new_image_scope,
            list_state: ListState::new(count, ListAlignment::Top, px(240.0)),
            code_hl_cache: RefCell::new(HashMap::new()),
            expanded_details: HashSet::new(),
            last_visible_range: Cell::new((0, 0)),
            rendered_top_ix: Cell::new(0),
            rendered_row_range: Cell::new((0, 0)),
        }
    }

    pub fn shed_caches_if_needed(&self, visible_start: usize, visible_end: usize) {
        let total = self.rows.len();
        if total <= SHED_BLOCKS {
            return;
        }
        let keep_start = visible_start.saturating_sub(NEAR_BLOCKS);
        let keep_end = visible_end.saturating_add(NEAR_BLOCKS).min(total);
        let mut keep_hashes = HashSet::new();
        for row in &self.rows[keep_start..keep_end] {
            match *row {
                RichDiffRow::Unchanged { old_idx, new_idx }
                | RichDiffRow::Modified { old_idx, new_idx } => {
                    if let Some(&h) = self.old_doc.hashes.get(old_idx) {
                        keep_hashes.insert(h);
                    }
                    if let Some(&h) = self.new_doc.hashes.get(new_idx) {
                        keep_hashes.insert(h);
                    }
                }
                RichDiffRow::Added { new_idx } => {
                    if let Some(&h) = self.new_doc.hashes.get(new_idx) {
                        keep_hashes.insert(h);
                    }
                }
                RichDiffRow::Removed { old_idx } => {
                    if let Some(&h) = self.old_doc.hashes.get(old_idx) {
                        keep_hashes.insert(h);
                    }
                }
            }
        }
        let mut cache = self.code_hl_cache.borrow_mut();
        cache.retain(|h, _| keep_hashes.contains(h));
        if cache.capacity() > cache.len().saturating_mul(4).max(32) {
            cache.shrink_to_fit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    #[test]
    fn shed_blocks_bounds_code_hl_cache_across_1000_blocks() {
        let mut src = String::new();
        for i in 0..1_000 {
            writeln!(src, "```rust\nlet x_{i} = {i};\n```\n").unwrap();
        }
        let doc = Arc::new(graft_markdown::parse(&src));
        assert_eq!(doc.blocks.len(), 1_000);
        let state = MarkdownPreviewState::new(Arc::clone(&doc), Arc::from(src));

        // Populate derived syntax cache for all 1,000 fenced code blocks.
        {
            let mut cache = state.code_hl_cache.borrow_mut();
            for &h in &doc.hashes {
                cache.insert(h, Arc::new(HighlightedLines::default()));
            }
        }
        assert_eq!(state.code_hl_cache.borrow().len(), 1_000);

        // Simulate viewport at blocks 500..512 (visible_len = 12).
        state.shed_caches_if_needed(500, 512);
        let retained = state.code_hl_cache.borrow().len();
        assert!(
            retained <= (512 - 500) + 2 * NEAR_BLOCKS,
            "retained code_hl_cache {retained} exceeded visible_len + 2*NEAR_BLOCKS"
        );
        assert!(retained >= 12);
    }

    #[test]
    fn block_search_and_markdown_source_slice_work() {
        let src = "# Heading One\n\nAlpha beta gamma.\n\n## Heading Two\n\nBeta delta.\n";
        let doc = Arc::new(graft_markdown::parse(src));
        let mut state = MarkdownPreviewState::new(doc, Arc::from(src));
        state.update_search("beta");
        assert_eq!(state.search_matches, vec![1, 3]);
        assert!(state.block_markdown_source(0).contains("Heading One"));
    }
}
