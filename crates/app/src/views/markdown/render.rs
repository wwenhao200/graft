// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! GPUI variable-height virtualized Markdown preview (`gpui::list`) and Rich Diff renderer.
//!
//! Strictly obeys `AGENTS.md` §5:
//! - Uses `gpui::list(ListState, ...)` + `IntScrollbar::vertical(&list_state)` (never eagerly
//!   renders `doc.blocks` into a non-virtualized container).
//! - Scales all typography, spacing, and icons with `p.font` / `p.code_font` / `p.s` / `p.icon`.
//! - Sheds `code_hl_cache` beyond `visible ± NEAR_BLOCKS` when `blocks > SHED_BLOCKS`.
//! - Evicts off-screen `RenderImage` slots beyond `visible ± IMAGE_KEEP_MARGIN_BLOCKS` via
//!   `window.drop_image(...)`.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_markdown::{
    AlertKind, IMAGE_KEEP_MARGIN_BLOCKS, InlineImage, InlineSegmentRef, InlineStyle, InlineText,
    MarkdownDoc, MdBlock, RichDiffRow, StyledTextBlock, TableAlign,
};
use graft_syntax::{HighlightedLines, LanguageId};
use graft_ui_shell::components::{
    IconSize, IntBanner, IntBannerKind, IntIconButton, IntScrollbar, IntUiPalette,
    ScrollableElement,
};
use graft_ui_shell::{CONTROL_RADIUS_PX, PANEL_PADDING_X_PX};

use crate::views::diff::{highlight_text_lines, resolve_captures_style};
use crate::views::markdown::images::{
    ImageKey, ImageSlot, ImageSourceScope, MAX_IMAGE_FILE_BYTES, MAX_SVG_BYTES, decode_image_bytes,
    resolve_markdown_asset_rel_path, resolve_markdown_working_asset,
};
use crate::views::markdown::{MarkdownPreviewState, MarkdownRichDiffState};
use crate::workbench::{ActiveContextMenu, ContextMenuTarget, DiffViewMode, GraftWindow, run_bg};

/// Identifies which preview surface owns a rendered Markdown document so callbacks
/// (`<details>` toggle, checkbox toggle, TOC jump, link click) route back cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownPreviewOwner {
    ProjectFile(String),
    RevisionBrowser,
    RichDiff { is_new_side: bool },
}

fn lang_id_from_fence(lang: &str) -> LanguageId {
    match lang.trim().to_ascii_lowercase().as_str() {
        "rs" | "rust" => LanguageId::Rust,
        "ts" | "typescript" => LanguageId::TypeScript,
        "tsx" => LanguageId::Tsx,
        "js" | "javascript" | "mjs" | "cjs" => LanguageId::JavaScript,
        "jsx" => LanguageId::Jsx,
        "py" | "python" => LanguageId::Python,
        "go" | "golang" => LanguageId::Go,
        "json" | "jsonc" => LanguageId::Json,
        "toml" => LanguageId::Toml,
        "yml" | "yaml" => LanguageId::Yaml,
        "sh" | "bash" | "zsh" | "shell" => LanguageId::Bash,
        "c" | "h" => LanguageId::C,
        "cpp" | "cc" | "cxx" | "hpp" | "c++" => LanguageId::Cpp,
        "java" => LanguageId::Java,
        "cs" | "csharp" => LanguageId::CSharp,
        "html" | "htm" | "xml" | "svg" => LanguageId::Html,
        "css" | "scss" => LanguageId::Css,
        "sql" => LanguageId::Sql,
        "md" | "markdown" => LanguageId::Markdown,
        _ => LanguageId::PlainText,
    }
}

fn highlight_code_cached(
    cache_cell: &std::cell::RefCell<HashMap<u64, Arc<HighlightedLines>>>,
    block_hash: u64,
    lang: &str,
    code: &str,
) -> Option<Arc<HighlightedLines>> {
    let lang_id = lang_id_from_fence(lang);
    if lang_id == LanguageId::PlainText {
        return None;
    }
    if let Some(existing) = cache_cell.borrow().get(&block_hash) {
        return Some(Arc::clone(existing));
    }
    let hl = Arc::new(highlight_text_lines(code, lang_id));
    cache_cell.borrow_mut().insert(block_hash, Arc::clone(&hl));
    Some(hl)
}

fn alert_style(kind: AlertKind, p: &IntUiPalette) -> (&'static str, u32) {
    let t = p.tokens;
    match kind {
        AlertKind::Note => ("icons/ui/info.svg", t.accent),
        AlertKind::Tip => ("icons/ui/success.svg", t.git_added),
        AlertKind::Important => ("icons/ui/info.svg", t.accent),
        AlertKind::Warning => ("icons/ui/warning-triangle.svg", t.warning),
        AlertKind::Caution => ("icons/ui/error.svg", t.danger),
    }
}

impl GraftWindow {
    /// Evict every cached Markdown image from CPU heap & GPUI GPU texture atlas.
    pub(crate) fn evict_all_markdown_images(&self, cx: &mut Context<Self>) {
        let evicted = self.markdown_image_cache.borrow_mut().evict_all();
        for img in evicted {
            cx.drop_image(img, None);
        }
    }

    /// Evict off-screen Markdown images belonging to `scopes` outside `kept` and release their
    /// GPU textures without disturbing other concurrently open preview surfaces.
    pub(crate) fn prune_markdown_images_outside(
        &self,
        scopes: &[ImageSourceScope],
        kept: &HashSet<ImageKey>,
        cx: &mut Context<Self>,
    ) {
        let evicted = self
            .markdown_image_cache
            .borrow_mut()
            .evict_outside_keep_set_for_scopes(scopes, kept);
        for img in evicted {
            cx.drop_image(img, None);
        }
    }

    /// Request background decoding of a local repository image (working tree or commit blob).
    pub(crate) fn ensure_markdown_image_loaded(&self, key: ImageKey, cx: &mut Context<Self>) {
        if !self
            .markdown_image_cache
            .borrow_mut()
            .begin_load(key.clone())
        {
            return;
        }
        let repo_root = self.active_repo_path();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_gen = self.repo_generation;
        let key_bg = key.clone();

        cx.spawn(async move |this, cx| {
            let res: Result<(u32, u32, Arc<RenderImage>), String> = run_bg(&bg_rt, async move {
                let is_svg = key_bg
                    .rel_path
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("svg"));
                let size_limit = if is_svg {
                    MAX_SVG_BYTES
                } else {
                    MAX_IMAGE_FILE_BYTES
                };
                let bytes = match &key_bg.source {
                    ImageSourceScope::WorkingTree => {
                        let (_, full_path) =
                            resolve_markdown_working_asset(&repo_root, "", &key_bg.rel_path)?;
                        tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
                            let meta = std::fs::metadata(&full_path)
                                .map_err(|e| format!("Stat failed: {e}"))?;
                            if meta.len() > size_limit {
                                return Err("Image exceeds size cap".to_string());
                            }
                            std::fs::read(&full_path).map_err(|e| format!("Read failed: {e}"))
                        })
                        .await
                        .map_err(|e| format!("Read task failed: {e}"))??
                    }
                    ImageSourceScope::Commit(oid) => {
                        let oid_s = oid.clone();
                        let rel_s = key_bg.rel_path.clone();
                        let (prefix, total, truncated) = graft_git_core::ops::stream_blob_prefix(
                            &repo_root,
                            &oid_s,
                            &rel_s,
                            size_limit as usize,
                        )
                        .await
                        .map_err(|e| format!("Git blob read failed: {e}"))?;
                        if truncated || total > size_limit {
                            return Err("Commit image exceeds size cap".to_string());
                        }
                        prefix
                    }
                };
                let rel_for_decode = key_bg.rel_path.clone();
                tokio::task::spawn_blocking(move || decode_image_bytes(&bytes, &rel_for_decode))
                    .await
                    .map_err(|e| format!("Decode task failed: {e}"))?
            })
            .await
            .unwrap_or_else(|e| Err(format!("Background image task failed: {e}")));

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                let mut cache = view.markdown_image_cache.borrow_mut();
                match res {
                    Ok((w, h, rimg)) => cache.insert_ready(key, w, h, rimg),
                    Err(err) => cache.insert_failed(key, err),
                }
                drop(cache);
                cx.notify();
            });
        })
        .detach();
    }

    /// Handle clicking a Markdown hyperlink (`#anchor`, `http(s)://...`, or repo-relative file path).
    pub(crate) fn handle_markdown_link_click(
        &mut self,
        owner: &MarkdownPreviewOwner,
        doc_rel_path: &str,
        url: &str,
        cx: &mut Context<Self>,
    ) {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return;
        }
        if trimmed.starts_with('#') {
            match owner {
                MarkdownPreviewOwner::ProjectFile(rel) => {
                    if let Some(st) = self.markdown_previews.get(rel) {
                        st.jump_to_slug(trimmed);
                    }
                }
                MarkdownPreviewOwner::RevisionBrowser => {
                    if let Some(st) = self
                        .modals
                        .revision_browser
                        .as_ref()
                        .and_then(|rb| rb.markdown_preview.as_ref())
                    {
                        st.jump_to_slug(trimmed);
                    }
                }
                MarkdownPreviewOwner::RichDiff { .. } => {}
            }
            cx.notify();
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            cx.open_url(trimmed);
            return;
        }
        if let Ok((target_rel, full)) =
            resolve_markdown_working_asset(&self.active_repo_path(), doc_rel_path, trimmed)
            && full.is_file()
        {
            self.open_project_file_tab(target_rel, cx);
        }
    }

    /// Render a virtualized Markdown Preview pane (optional collapsible TOC sidebar +
    /// GPUI variable-height `list(ListState, ...)` + `IntScrollbar::vertical`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_markdown_preview_pane(
        &self,
        owner: MarkdownPreviewOwner,
        doc_rel_path: String,
        image_scope: ImageSourceScope,
        allow_checkbox_toggle: bool,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let state_ref: Option<&MarkdownPreviewState> = match &owner {
            MarkdownPreviewOwner::ProjectFile(rel) => self.markdown_previews.get(rel),
            MarkdownPreviewOwner::RevisionBrowser => self
                .modals
                .revision_browser
                .as_ref()
                .and_then(|rb| rb.markdown_preview.as_ref()),
            MarkdownPreviewOwner::RichDiff { .. } => None,
        };
        let Some(state) = state_ref else {
            return div().size_full().into_any_element();
        };

        let list_state = state.list_state.clone();
        let doc = Arc::clone(&state.doc);
        let toc_open = state.toc_open;
        let total_blocks = doc.blocks.len();
        let top_ix = list_state.logical_scroll_top().item_ix;
        if state.rendered_top_ix.get() != top_ix {
            state.rendered_top_ix.set(top_ix);
            state.rendered_block_range.set((top_ix, top_ix));
        }
        let (rendered_lo, rendered_hi) = state.rendered_block_range.get();
        let approx_visible_end = (top_ix + 24)
            .max(rendered_hi.saturating_add(1))
            .min(total_blocks);
        let visible_start = top_ix.min(rendered_lo);
        state
            .last_visible_range
            .set((visible_start, approx_visible_end));
        state.shed_caches_if_needed(visible_start, approx_visible_end);

        // Collect all local image keys within `visible ± IMAGE_KEEP_MARGIN_BLOCKS` to trigger
        // background loads and evict off-screen GPU textures immediately.
        let keep_start = visible_start.saturating_sub(IMAGE_KEEP_MARGIN_BLOCKS);
        let keep_end = (approx_visible_end + IMAGE_KEEP_MARGIN_BLOCKS).min(total_blocks);
        let mut kept_keys = HashSet::new();
        let mut urls_buf = Vec::new();
        for blk in &doc.blocks[keep_start..keep_end] {
            urls_buf.clear();
            blk.collect_image_urls(&mut urls_buf);
            for raw_url in &urls_buf {
                if let Ok(rel) = resolve_markdown_asset_rel_path(&doc_rel_path, raw_url) {
                    kept_keys.insert(ImageKey {
                        source: image_scope.clone(),
                        rel_path: rel,
                    });
                }
            }
        }
        self.prune_markdown_images_outside(std::slice::from_ref(&image_scope), &kept_keys, cx);
        for key in &kept_keys {
            self.ensure_markdown_image_loaded(key.clone(), cx);
        }

        let owner_for_list = owner.clone();
        let doc_path_for_list = doc_rel_path.clone();
        let scope_for_list = image_scope.clone();
        let palette_copy = p.clone();
        let view_entity = cx.entity().clone();
        let list_for_scrollbar = list_state.clone();

        let body_list = list(list_state, move |block_idx, window, cx| {
            view_entity.update(cx, |this, cx| {
                this.render_markdown_preview_row(
                    &owner_for_list,
                    &doc_path_for_list,
                    &scope_for_list,
                    block_idx,
                    allow_checkbox_toggle,
                    &palette_copy,
                    window,
                    cx,
                )
            })
        })
        .size_full()
        .px(p.s(24.0))
        .py(p.s(16.0));

        let main_area = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(t.editor_bg))
            .child(body_list)
            .child(IntScrollbar::vertical(&list_for_scrollbar));

        let toc_sidebar = if toc_open {
            let toc_entries = doc.toc.clone();
            let owner_toc = owner.clone();
            Some(
                div()
                    .w(p.s(220.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(t.panel_surface))
                    .border_r_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(p.s(28.0))
                            .px(p.s(PANEL_PADDING_X_PX as f32))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .text_size(p.font(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_secondary))
                            .child(translate("markdown.toc_title")),
                    )
                    .child(
                        div()
                            .id("md-toc-scroll")
                            .flex_1()
                            .min_h_0()
                            .p(p.s(4.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(1.0))
                            .when(toc_entries.is_empty(), |el| {
                                el.child(
                                    div()
                                        .px(p.s(8.0))
                                        .py(p.s(6.0))
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(translate("markdown.toc_empty")),
                                )
                            })
                            .children(toc_entries.into_iter().enumerate().map(|(i, entry)| {
                                let indent =
                                    p.s((entry.level.saturating_sub(1) as f32) * 10.0 + 8.0);
                                let slug = entry.slug.clone();
                                let owner_click = owner_toc.clone();
                                div()
                                    .id(SharedString::from(format!("md-toc-{i}")))
                                    .w_full()
                                    .pl(indent)
                                    .pr(p.s(8.0))
                                    .py(p.s(4.0))
                                    .rounded(p.s(CONTROL_RADIUS_PX as f32))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(if entry.level == 1 {
                                        t.text_bright
                                    } else {
                                        t.text_secondary
                                    }))
                                    .truncate()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        match &owner_click {
                                            MarkdownPreviewOwner::ProjectFile(rel) => {
                                                if let Some(st) = this.markdown_previews.get(rel) {
                                                    st.jump_to_slug(&slug);
                                                }
                                            }
                                            MarkdownPreviewOwner::RevisionBrowser => {
                                                if let Some(st) = this
                                                    .modals
                                                    .revision_browser
                                                    .as_ref()
                                                    .and_then(|rb| rb.markdown_preview.as_ref())
                                                {
                                                    st.jump_to_slug(&slug);
                                                }
                                            }
                                            MarkdownPreviewOwner::RichDiff { .. } => {}
                                        }
                                        cx.notify();
                                    }))
                                    .child(entry.title)
                            }))
                            .overflow_scrollbar(),
                    ),
            )
        } else {
            None
        };

        div()
            .size_full()
            .flex()
            .overflow_hidden()
            .when_some(toc_sidebar, |el, toc| el.child(toc))
            .child(main_area)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_markdown_preview_row(
        &mut self,
        owner: &MarkdownPreviewOwner,
        doc_rel_path: &str,
        image_scope: &ImageSourceScope,
        block_idx: usize,
        allow_checkbox_toggle: bool,
        p: &IntUiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let state = match owner {
            MarkdownPreviewOwner::ProjectFile(rel) => self.markdown_previews.get(rel),
            MarkdownPreviewOwner::RevisionBrowser => self
                .modals
                .revision_browser
                .as_ref()
                .and_then(|rb| rb.markdown_preview.as_ref()),
            MarkdownPreviewOwner::RichDiff { .. } => None,
        };
        let Some(state) = state else {
            return div().into_any_element();
        };
        let (cur_lo, cur_hi) = state.rendered_block_range.get();
        state
            .rendered_block_range
            .set((cur_lo.min(block_idx), cur_hi.max(block_idx)));
        let Some(block) = state.doc.blocks.get(block_idx) else {
            return div().into_any_element();
        };
        let block_hash = state.doc.hashes.get(block_idx).copied().unwrap_or(0);
        let is_search_match = state.search_matches.binary_search(&block_idx).is_ok();
        let is_active_match =
            state.search_matches.get(state.active_search_match).copied() == Some(block_idx);
        let is_details_expanded = state.expanded_details.contains(&block_idx);

        // Pre-compute syntax highlight for code blocks using the per-document cache.
        let code_hl = if let MdBlock::Code(c) = block {
            highlight_code_cached(&state.code_hl_cache, block_hash, &c.lang, &c.code)
        } else {
            None
        };

        let block_clone = block.clone();
        let content = self.render_md_block(
            &block_clone,
            block_idx,
            owner,
            doc_rel_path,
            image_scope,
            allow_checkbox_toggle,
            is_details_expanded,
            code_hl.as_deref(),
            p,
            cx,
            0,
        );
        let owner_ctx = owner.clone();

        div()
            .id(SharedString::from(format!("md-blk-{block_idx}")))
            .w_full()
            .flex()
            .justify_center()
            .pb(p.s(10.0))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let state_opt = match &owner_ctx {
                        MarkdownPreviewOwner::ProjectFile(rel) => this.markdown_previews.get(rel),
                        MarkdownPreviewOwner::RevisionBrowser => this
                            .modals
                            .revision_browser
                            .as_ref()
                            .and_then(|rb| rb.markdown_preview.as_ref()),
                        MarkdownPreviewOwner::RichDiff { .. } => None,
                    };
                    if let Some(st) = state_opt
                        && let Some(blk) = st.doc.blocks.get(block_idx)
                    {
                        this.context_menu = Some(ActiveContextMenu {
                            left_px: f32::from(ev.position.x),
                            top_px: f32::from(ev.position.y),
                            target: ContextMenuTarget::MarkdownBlock {
                                plain_text: blk.plain_text(),
                                markdown_source: st.block_markdown_source(block_idx),
                            },
                        });
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .w_full()
                    .max_w(p.s(860.0))
                    .min_w_0()
                    .when(is_search_match, |d| {
                        d.px(p.s(6.0))
                            .py(p.s(3.0))
                            .rounded(p.s(CONTROL_RADIUS_PX as f32))
                            .border_l_2()
                            .border_color(rgb(if is_active_match { t.accent } else { t.warning }))
                            .bg(rgb(t.hover_surface))
                    })
                    .child(content),
            )
            .into_any_element()
    }

    /// Render a single-file Markdown Rich Diff (Side-by-Side or Unified) inside a single
    /// virtualized GPUI `list(ListState, ...)` with `IntScrollbar::vertical`.
    pub(crate) fn render_markdown_rich_diff_pane(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let is_sbs = self.diff_opts.view_mode == DiffViewMode::SideBySide;
        let Some(rich) = self.diff_data.markdown_rich_diff.as_ref() else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(p.font(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("markdown.rich_diff_loading"))
                .into_any_element();
        };

        let list_state = rich.list_state.clone();
        let total_rows = rich.rows.len();
        let top_ix = list_state.logical_scroll_top().item_ix;
        if rich.rendered_top_ix.get() != top_ix {
            rich.rendered_top_ix.set(top_ix);
            rich.rendered_row_range.set((top_ix, top_ix));
        }
        let (rendered_lo, rendered_hi) = rich.rendered_row_range.get();
        let approx_visible_end = (top_ix + 20)
            .max(rendered_hi.saturating_add(1))
            .min(total_rows);
        let visible_start = top_ix.min(rendered_lo);
        rich.last_visible_range
            .set((visible_start, approx_visible_end));
        rich.shed_caches_if_needed(visible_start, approx_visible_end);

        // Collect & evict off-screen images across both old/new sides of the visible Rich Diff rows.
        let keep_start = visible_start.saturating_sub(IMAGE_KEEP_MARGIN_BLOCKS);
        let keep_end = (approx_visible_end + IMAGE_KEEP_MARGIN_BLOCKS).min(total_rows);
        let mut kept_keys = HashSet::new();
        let mut urls_buf = Vec::new();
        let doc_path = rich.doc_rel_path.clone();
        let old_scope = rich.old_image_scope.clone();
        let new_scope = rich.new_image_scope.clone();
        for row in &rich.rows[keep_start..keep_end] {
            let mut collect_side = |doc: &MarkdownDoc, idx: usize, scope: &ImageSourceScope| {
                if let Some(blk) = doc.blocks.get(idx) {
                    urls_buf.clear();
                    blk.collect_image_urls(&mut urls_buf);
                    for u in &urls_buf {
                        if let Ok(rel) = resolve_markdown_asset_rel_path(&doc_path, u) {
                            kept_keys.insert(ImageKey {
                                source: scope.clone(),
                                rel_path: rel,
                            });
                        }
                    }
                }
            };
            match *row {
                RichDiffRow::Unchanged { old_idx, new_idx }
                | RichDiffRow::Modified { old_idx, new_idx } => {
                    collect_side(&rich.old_doc, old_idx, &old_scope);
                    collect_side(&rich.new_doc, new_idx, &new_scope);
                }
                RichDiffRow::Added { new_idx } => {
                    collect_side(&rich.new_doc, new_idx, &new_scope);
                }
                RichDiffRow::Removed { old_idx } => {
                    collect_side(&rich.old_doc, old_idx, &old_scope);
                }
            }
        }
        self.prune_markdown_images_outside(&[old_scope.clone(), new_scope.clone()], &kept_keys, cx);
        for key in &kept_keys {
            self.ensure_markdown_image_loaded(key.clone(), cx);
        }

        let banner = div()
            .w_full()
            .px(p.s(PANEL_PADDING_X_PX as f32))
            .py(p.s(4.0))
            .flex_shrink_0()
            .child(
                IntBanner::new(
                    IntBannerKind::Info,
                    translate("markdown.rich_diff_readonly_hint"),
                    p,
                )
                .action(
                    translate("markdown.rich_diff_switch_to_code"),
                    cx.listener(|this, _, _, cx| {
                        this.set_diff_markdown_mode(
                            crate::views::markdown::DiffMarkdownMode::Code,
                            cx,
                        );
                    }),
                ),
            );

        if total_rows == 0 {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(banner)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(p.font(13.0))
                        .text_color(rgb(t.text_muted))
                        .child(translate("markdown.rich_diff_empty")),
                )
                .into_any_element();
        }

        let palette_copy = p.clone();
        let view_entity = cx.entity().clone();
        let list_for_sb = list_state.clone();
        let body = list(list_state, move |row_idx, window, cx| {
            view_entity.update(cx, |this, cx| {
                this.render_markdown_rich_diff_row(row_idx, is_sbs, &palette_copy, window, cx)
            })
        })
        .size_full()
        .px(p.s(12.0))
        .py(p.s(10.0));

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(t.editor_bg))
            .child(banner)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(body)
                    .child(IntScrollbar::vertical(&list_for_sb)),
            )
            .into_any_element()
    }

    fn render_markdown_rich_diff_row(
        &mut self,
        row_idx: usize,
        is_sbs: bool,
        p: &IntUiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let Some(rich) = self.diff_data.markdown_rich_diff.as_ref() else {
            return div().into_any_element();
        };
        let (cur_lo, cur_hi) = rich.rendered_row_range.get();
        rich.rendered_row_range
            .set((cur_lo.min(row_idx), cur_hi.max(row_idx)));
        let Some(row) = rich.rows.get(row_idx).cloned() else {
            return div().into_any_element();
        };
        let doc_path = rich.doc_rel_path.clone();
        let old_scope = rich.old_image_scope.clone();
        let new_scope = rich.new_image_scope.clone();

        struct PreparedRichDiffCell {
            blk_idx: usize,
            block: MdBlock,
            code_hl: Option<Arc<HighlightedLines>>,
            expanded: bool,
            plain: String,
            raw: String,
        }

        let prepare_side = |rich: &MarkdownRichDiffState,
                            is_new: bool,
                            blk_idx: usize|
         -> Option<PreparedRichDiffCell> {
            let doc = if is_new { &rich.new_doc } else { &rich.old_doc };
            let src = if is_new {
                &rich.new_source
            } else {
                &rich.old_source
            };
            let block = doc.blocks.get(blk_idx)?.clone();
            let h = doc.hashes.get(blk_idx).copied().unwrap_or(0);
            let code_hl = if let MdBlock::Code(c) = &block {
                highlight_code_cached(&rich.code_hl_cache, h, &c.lang, &c.code)
            } else {
                None
            };
            let expanded = rich.expanded_details.contains(&(is_new, blk_idx));
            let plain = block.plain_text();
            let raw = doc
                .source_ranges
                .get(blk_idx)
                .and_then(|r| src.get(r.start..r.end))
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| plain.clone());
            Some(PreparedRichDiffCell {
                blk_idx,
                block,
                code_hl,
                expanded,
                plain,
                raw,
            })
        };

        let old_prepared = match row {
            RichDiffRow::Unchanged { old_idx, .. }
            | RichDiffRow::Modified { old_idx, .. }
            | RichDiffRow::Removed { old_idx } => prepare_side(rich, false, old_idx),
            RichDiffRow::Added { .. } => None,
        };
        let new_prepared = match row {
            RichDiffRow::Unchanged { new_idx, .. }
            | RichDiffRow::Modified { new_idx, .. }
            | RichDiffRow::Added { new_idx } => prepare_side(rich, true, new_idx),
            RichDiffRow::Removed { .. } => None,
        };

        let render_cell = |this: &Self,
                           prepared: Option<PreparedRichDiffCell>,
                           is_new: bool,
                           tint_bg: Option<u32>,
                           gutter_col: Option<u32>,
                           badge: Option<&str>,
                           cx: &mut Context<Self>|
         -> AnyElement {
            let scope = if is_new { &new_scope } else { &old_scope };
            let owner = MarkdownPreviewOwner::RichDiff {
                is_new_side: is_new,
            };
            let Some(cell) = prepared else {
                return div()
                    .flex_1()
                    .min_w_0()
                    .min_h(p.s(28.0))
                    .rounded(p.s(CONTROL_RADIUS_PX as f32))
                    .bg(rgb(t.panel_surface))
                    .opacity(0.45)
                    .into_any_element();
            };
            let rendered = this.render_md_block(
                &cell.block,
                cell.blk_idx,
                &owner,
                &doc_path,
                scope,
                false,
                cell.expanded,
                cell.code_hl.as_deref(),
                p,
                cx,
                0,
            );
            let plain = cell.plain;
            let raw = cell.raw;
            div()
                .flex_1()
                .min_w_0()
                .px(p.s(10.0))
                .py(p.s(6.0))
                .rounded(p.s(CONTROL_RADIUS_PX as f32))
                .when_some(tint_bg, |d, bg| d.bg(rgb(bg)))
                .when_some(gutter_col, |d, col| d.border_l_2().border_color(rgb(col)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.context_menu = Some(ActiveContextMenu {
                            left_px: f32::from(ev.position.x),
                            top_px: f32::from(ev.position.y),
                            target: ContextMenuTarget::MarkdownBlock {
                                plain_text: plain.clone(),
                                markdown_source: raw.clone(),
                            },
                        });
                        cx.notify();
                    }),
                )
                .when_some(badge, |d, label| {
                    d.child(
                        div()
                            .pb(p.s(3.0))
                            .text_size(p.font(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(gutter_col.unwrap_or(t.text_muted)))
                            .child(label.to_string()),
                    )
                })
                .child(rendered)
                .into_any_element()
        };

        if is_sbs {
            let (left_bg, left_col, right_bg, right_col) = match row {
                RichDiffRow::Unchanged { .. } => (None, None, None, None),
                RichDiffRow::Modified { .. } => (
                    Some(t.diff_mod_bg),
                    Some(t.diff_mod_gutter),
                    Some(t.diff_mod_bg),
                    Some(t.diff_mod_gutter),
                ),
                RichDiffRow::Added { .. } => {
                    (None, None, Some(t.diff_add_bg), Some(t.diff_add_gutter))
                }
                RichDiffRow::Removed { .. } => {
                    (Some(t.diff_del_bg), Some(t.diff_del_gutter), None, None)
                }
            };
            let left_el = render_cell(self, old_prepared, false, left_bg, left_col, None, cx);
            let right_el = render_cell(self, new_prepared, true, right_bg, right_col, None, cx);
            div()
                .id(SharedString::from(format!("md-rich-sbs-{row_idx}")))
                .w_full()
                .pb(p.s(8.0))
                .flex()
                .gap(p.s(10.0))
                .items_stretch()
                .child(left_el)
                .child(right_el)
                .into_any_element()
        } else {
            // Unified Rich Diff: stack removed before modified/added vertically.
            let mut stack = div()
                .id(SharedString::from(format!("md-rich-uni-{row_idx}")))
                .w_full()
                .max_w(p.s(880.0))
                .mx_auto()
                .pb(p.s(8.0))
                .flex()
                .flex_col()
                .gap(p.s(4.0));
            match row {
                RichDiffRow::Unchanged { .. } => {
                    stack =
                        stack.child(render_cell(self, new_prepared, true, None, None, None, cx));
                }
                RichDiffRow::Removed { .. } => {
                    let lbl = translate("markdown.badge_removed");
                    stack = stack.child(render_cell(
                        self,
                        old_prepared,
                        false,
                        Some(t.diff_del_bg),
                        Some(t.diff_del_gutter),
                        Some(&lbl),
                        cx,
                    ));
                }
                RichDiffRow::Added { .. } => {
                    let lbl = translate("markdown.badge_added");
                    stack = stack.child(render_cell(
                        self,
                        new_prepared,
                        true,
                        Some(t.diff_add_bg),
                        Some(t.diff_add_gutter),
                        Some(&lbl),
                        cx,
                    ));
                }
                RichDiffRow::Modified { .. } => {
                    let lbl_rm = translate("markdown.badge_removed");
                    let lbl_mod = translate("markdown.badge_modified");
                    stack = stack
                        .child(render_cell(
                            self,
                            old_prepared,
                            false,
                            Some(t.diff_del_bg),
                            Some(t.diff_del_gutter),
                            Some(&lbl_rm),
                            cx,
                        ))
                        .child(render_cell(
                            self,
                            new_prepared,
                            true,
                            Some(t.diff_add_bg),
                            Some(t.diff_add_gutter),
                            Some(&lbl_mod),
                            cx,
                        ));
                }
            }
            stack.into_any_element()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_md_block(
        &self,
        block: &MdBlock,
        block_idx: usize,
        owner: &MarkdownPreviewOwner,
        doc_rel_path: &str,
        image_scope: &ImageSourceScope,
        allow_checkbox_toggle: bool,
        is_details_expanded: bool,
        code_hl: Option<&HighlightedLines>,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
        depth: usize,
    ) -> AnyElement {
        let t = p.tokens;
        if depth > graft_markdown::MAX_NESTING {
            return div()
                .text_size(p.font(14.0))
                .text_color(rgb(t.text_primary))
                .child(block.plain_text())
                .into_any_element();
        }
        match block {
            MdBlock::Heading(hd) => {
                let (font_pt, weight, color, bottom_rule) = match hd.level {
                    1 => (22.0, FontWeight::BOLD, t.text_bright, true),
                    2 => (18.0, FontWeight::SEMIBOLD, t.text_bright, true),
                    3 => (15.0, FontWeight::SEMIBOLD, t.text_bright, false),
                    4 => (14.0, FontWeight::SEMIBOLD, t.text_primary, false),
                    _ => (13.0, FontWeight::MEDIUM, t.text_secondary, false),
                };
                div()
                    .w_full()
                    .pt(p.s(if hd.level <= 2 { 8.0 } else { 4.0 }))
                    .pb(p.s(if bottom_rule { 6.0 } else { 2.0 }))
                    .when(bottom_rule, |d| {
                        d.border_b_1().border_color(rgb(t.hairline_border))
                    })
                    .text_size(p.font(font_pt))
                    .font_weight(weight)
                    .text_color(rgb(color))
                    .child(self.render_inline_text(
                        &hd.text,
                        format!("md-h-{block_idx}-{depth}"),
                        owner,
                        doc_rel_path,
                        image_scope,
                        p,
                        cx,
                    ))
                    .into_any_element()
            }
            MdBlock::Paragraph(inline) => div()
                .w_full()
                .text_size(p.font(14.0))
                .line_height(relative(1.55))
                .text_color(rgb(t.text_primary))
                .child(self.render_inline_text(
                    inline,
                    format!("md-p-{block_idx}-{depth}"),
                    owner,
                    doc_rel_path,
                    image_scope,
                    p,
                    cx,
                ))
                .into_any_element(),
            MdBlock::Code(c) => {
                let theme = cx.global::<Theme>();
                let code_copy = c.code.clone();
                let lang_label = if c.lang.is_empty() {
                    "text".to_string()
                } else {
                    c.lang.clone()
                };
                let mut code_lines = Vec::new();
                for (ln_idx, line) in c.code.split('\n').enumerate() {
                    let clean = line.strip_suffix('\r').unwrap_or(line);
                    let line_el = if let Some(hl) = code_hl {
                        let runs = resolve_captures_style(hl.line(ln_idx), theme);
                        let display = if clean.is_empty() {
                            " ".to_string()
                        } else {
                            clean.to_string()
                        };
                        let styled = if runs.is_empty() {
                            StyledText::new(display)
                        } else {
                            StyledText::new(display).with_highlights(runs)
                        };
                        div()
                            .font_family(p.mono_font.clone())
                            .text_size(p.code_font(13.0))
                            .text_color(rgb(t.text_primary))
                            .child(styled)
                            .into_any_element()
                    } else {
                        div()
                            .font_family(p.mono_font.clone())
                            .text_size(p.code_font(13.0))
                            .text_color(rgb(t.text_primary))
                            .child(if clean.is_empty() {
                                " ".to_string()
                            } else {
                                clean.to_string()
                            })
                            .into_any_element()
                    };
                    code_lines.push(
                        div()
                            .w_full()
                            .min_h(p.code_s(19.0))
                            .whitespace_nowrap()
                            .child(line_el),
                    );
                }

                div()
                    .w_full()
                    .rounded(p.s(6.0))
                    .border_1()
                    .border_color(rgb(t.hairline_border))
                    .bg(rgb(t.panel_surface))
                    .overflow_hidden()
                    .child(
                        div()
                            .h(p.s(26.0))
                            .px(p.s(10.0))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(lang_label),
                            )
                            .child(
                                IntIconButton::new(
                                    format!("md-copy-code-{block_idx}-{depth}"),
                                    "icons/ui/file.svg",
                                    p,
                                )
                                .toolbar()
                                .tooltip(translate("markdown.copy_code"))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.copy_to_clipboard(code_copy.clone(), cx);
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "md-code-scroll-{block_idx}-{depth}"
                            )))
                            .w_full()
                            .px(p.s(12.0))
                            .py(p.s(8.0))
                            .bg(rgb(t.editor_bg))
                            .flex()
                            .flex_col()
                            .children(code_lines)
                            .overflow_x_scrollbar(),
                    )
                    .into_any_element()
            }
            MdBlock::Quote { alert, blocks } => {
                if let Some(kind) = *alert {
                    let (icon_path, accent_col) = alert_style(kind, p);
                    div()
                        .w_full()
                        .px(p.s(12.0))
                        .py(p.s(8.0))
                        .rounded(p.s(CONTROL_RADIUS_PX as f32))
                        .bg(rgb(t.panel_surface))
                        .border_l_2()
                        .border_color(rgb(accent_col))
                        .flex()
                        .flex_col()
                        .gap(p.s(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .child(p.icon(icon_path, IconSize::Sm, accent_col))
                                .child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(accent_col))
                                        .child(kind.label()),
                                ),
                        )
                        .children(blocks.iter().enumerate().map(|(i, b)| {
                            self.render_md_block(
                                b,
                                block_idx * 31 + i,
                                owner,
                                doc_rel_path,
                                image_scope,
                                allow_checkbox_toggle,
                                false,
                                None,
                                p,
                                cx,
                                depth + 1,
                            )
                        }))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .pl(p.s(12.0))
                        .py(p.s(2.0))
                        .border_l_2()
                        .border_color(rgb(t.hairline_border))
                        .flex()
                        .flex_col()
                        .gap(p.s(4.0))
                        .text_color(rgb(t.text_secondary))
                        .children(blocks.iter().enumerate().map(|(i, b)| {
                            self.render_md_block(
                                b,
                                block_idx * 31 + i,
                                owner,
                                doc_rel_path,
                                image_scope,
                                allow_checkbox_toggle,
                                false,
                                None,
                                p,
                                cx,
                                depth + 1,
                            )
                        }))
                        .into_any_element()
                }
            }
            MdBlock::List {
                ordered_start,
                items,
            } => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(p.s(4.0))
                .children(items.iter().enumerate().map(|(item_i, item)| {
                    let marker = if let Some(checked) = item.checked {
                        let cb_offset = item.checkbox_byte_offset;
                        let rel_for_cb = doc_rel_path.to_string();
                        let interactive = allow_checkbox_toggle && cb_offset.is_some();
                        div()
                            .id(SharedString::from(format!(
                                "md-cb-{block_idx}-{depth}-{item_i}"
                            )))
                            .mt(p.s(3.0))
                            .w(p.s(15.0))
                            .h(p.s(15.0))
                            .rounded(p.s(3.0))
                            .border_1()
                            .border_color(rgb(if checked { t.accent } else { t.hairline_border }))
                            .bg(rgb(if checked { t.accent } else { t.editor_bg }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .when(interactive, |d| {
                                let off = cb_offset.unwrap_or(0);
                                d.cursor_pointer().on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.toggle_markdown_task_checkbox(
                                            &rel_for_cb,
                                            off,
                                            window,
                                            cx,
                                        );
                                    },
                                ))
                            })
                            .when(checked, |d| {
                                d.child(p.icon("icons/ui/check.svg", IconSize::Xs, t.text_bright))
                            })
                            .into_any_element()
                    } else if let Some(start) = ordered_start {
                        div()
                            .min_w(p.s(20.0))
                            .text_size(p.font(13.0))
                            .text_color(rgb(t.text_muted))
                            .flex_shrink_0()
                            .child(format!("{}.", start + item_i as u64))
                            .into_any_element()
                    } else {
                        div()
                            .min_w(p.s(14.0))
                            .text_size(p.font(14.0))
                            .text_color(rgb(t.text_muted))
                            .flex_shrink_0()
                            .child("•")
                            .into_any_element()
                    };

                    div()
                        .w_full()
                        .pl(p.s(6.0))
                        .flex()
                        .items_start()
                        .gap(p.s(8.0))
                        .child(marker)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(p.s(4.0))
                                .children(item.blocks.iter().enumerate().map(|(bi, b)| {
                                    self.render_md_block(
                                        b,
                                        block_idx * 97 + item_i * 7 + bi,
                                        owner,
                                        doc_rel_path,
                                        image_scope,
                                        allow_checkbox_toggle,
                                        false,
                                        None,
                                        p,
                                        cx,
                                        depth + 1,
                                    )
                                })),
                        )
                }))
                .into_any_element(),
            MdBlock::Table(tbl) => {
                let col_count = tbl
                    .header
                    .len()
                    .max(tbl.rows.iter().map(Vec::len).max().unwrap_or(0));
                let align_cell = |col_idx: usize, el: Div| -> Div {
                    match tbl
                        .alignments
                        .get(col_idx)
                        .copied()
                        .unwrap_or(TableAlign::None)
                    {
                        TableAlign::Center => el.justify_center(),
                        TableAlign::Right => el.justify_end(),
                        TableAlign::Left | TableAlign::None => el.justify_start(),
                    }
                };
                let mut grid = div()
                    .flex()
                    .flex_col()
                    .min_w_full()
                    .border_1()
                    .border_color(rgb(t.hairline_border))
                    .rounded(p.s(CONTROL_RADIUS_PX as f32))
                    .overflow_hidden();

                if !tbl.header.is_empty() {
                    grid = grid.child(
                        div()
                            .w_full()
                            .bg(rgb(t.panel_surface))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .children((0..col_count).map(|ci| {
                                let cell = tbl.header.get(ci);
                                align_cell(
                                    ci,
                                    div()
                                        .flex_1()
                                        .min_w(p.s(100.0))
                                        .px(p.s(10.0))
                                        .py(p.s(6.0))
                                        .when(ci > 0, |d| {
                                            d.border_l_1().border_color(rgb(t.hairline_border))
                                        })
                                        .flex()
                                        .items_center()
                                        .text_size(p.font(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.text_bright)),
                                )
                                .when_some(cell, |d, inline| {
                                    d.child(self.render_inline_text(
                                        inline,
                                        format!("md-th-{block_idx}-{ci}"),
                                        owner,
                                        doc_rel_path,
                                        image_scope,
                                        p,
                                        cx,
                                    ))
                                })
                            })),
                    );
                }
                for (ri, row) in tbl.rows.iter().enumerate() {
                    grid = grid.child(
                        div()
                            .w_full()
                            .when(ri > 0, |d| {
                                d.border_t_1().border_color(rgb(t.hairline_border))
                            })
                            .when(ri % 2 == 1, |d| d.bg(rgb(t.panel_surface)))
                            .flex()
                            .children((0..col_count).map(|ci| {
                                let cell = row.get(ci);
                                align_cell(
                                    ci,
                                    div()
                                        .flex_1()
                                        .min_w(p.s(100.0))
                                        .px(p.s(10.0))
                                        .py(p.s(5.0))
                                        .when(ci > 0, |d| {
                                            d.border_l_1().border_color(rgb(t.hairline_border))
                                        })
                                        .flex()
                                        .items_center()
                                        .text_size(p.font(13.0))
                                        .text_color(rgb(t.text_primary)),
                                )
                                .when_some(cell, |d, inline| {
                                    d.child(self.render_inline_text(
                                        inline,
                                        format!("md-td-{block_idx}-{ri}-{ci}"),
                                        owner,
                                        doc_rel_path,
                                        image_scope,
                                        p,
                                        cx,
                                    ))
                                })
                            })),
                    );
                }

                div()
                    .id(SharedString::from(format!(
                        "md-tbl-scroll-{block_idx}-{depth}"
                    )))
                    .w_full()
                    .child(grid)
                    .overflow_x_scrollbar()
                    .into_any_element()
            }
            MdBlock::ThematicBreak => div()
                .w_full()
                .py(p.s(6.0))
                .child(div().w_full().h(px(1.0)).bg(rgb(t.hairline_border)))
                .into_any_element(),
            MdBlock::Details(d) => {
                let owner_toggle = owner.clone();
                let icon_path = if is_details_expanded {
                    "icons/ui/chevron-down.svg"
                } else {
                    "icons/ui/chevron-right.svg"
                };
                div()
                    .w_full()
                    .rounded(p.s(CONTROL_RADIUS_PX as f32))
                    .border_1()
                    .border_color(rgb(t.hairline_border))
                    .bg(rgb(t.panel_surface))
                    .overflow_hidden()
                    .child(
                        div()
                            .id(SharedString::from(format!("md-det-{block_idx}-{depth}")))
                            .w_full()
                            .px(p.s(10.0))
                            .py(p.s(6.0))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                match &owner_toggle {
                                    MarkdownPreviewOwner::ProjectFile(rel) => {
                                        if let Some(st) = this.markdown_previews.get_mut(rel) {
                                            if !st.expanded_details.remove(&block_idx) {
                                                st.expanded_details.insert(block_idx);
                                            }
                                            let prev_top = st.list_state.logical_scroll_top();
                                            st.list_state.reset(st.doc.blocks.len());
                                            st.list_state.scroll_to(prev_top);
                                        }
                                    }
                                    MarkdownPreviewOwner::RevisionBrowser => {
                                        if let Some(st) = this
                                            .modals
                                            .revision_browser
                                            .as_mut()
                                            .and_then(|rb| rb.markdown_preview.as_mut())
                                        {
                                            if !st.expanded_details.remove(&block_idx) {
                                                st.expanded_details.insert(block_idx);
                                            }
                                            let prev_top = st.list_state.logical_scroll_top();
                                            st.list_state.reset(st.doc.blocks.len());
                                            st.list_state.scroll_to(prev_top);
                                        }
                                    }
                                    MarkdownPreviewOwner::RichDiff { is_new_side } => {
                                        if let Some(rich) =
                                            this.diff_data.markdown_rich_diff.as_mut()
                                        {
                                            let key = (*is_new_side, block_idx);
                                            if !rich.expanded_details.remove(&key) {
                                                rich.expanded_details.insert(key);
                                            }
                                            let prev_top = rich.list_state.logical_scroll_top();
                                            rich.list_state.reset(rich.rows.len());
                                            rich.list_state.scroll_to(prev_top);
                                        }
                                    }
                                }
                                cx.notify();
                            }))
                            .child(p.icon(icon_path, IconSize::Xs, t.text_secondary))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(d.summary.plain_text()),
                            ),
                    )
                    .when(is_details_expanded, |el| {
                        el.child(
                            div()
                                .w_full()
                                .px(p.s(12.0))
                                .py(p.s(8.0))
                                .border_t_1()
                                .border_color(rgb(t.hairline_border))
                                .bg(rgb(t.editor_bg))
                                .flex()
                                .flex_col()
                                .gap(p.s(6.0))
                                .children(d.blocks.iter().enumerate().map(|(i, b)| {
                                    self.render_md_block(
                                        b,
                                        block_idx * 41 + i,
                                        owner,
                                        doc_rel_path,
                                        image_scope,
                                        allow_checkbox_toggle,
                                        false,
                                        None,
                                        p,
                                        cx,
                                        depth + 1,
                                    )
                                })),
                        )
                    })
                    .into_any_element()
            }
            MdBlock::FootnoteDef(fn_def) => div()
                .w_full()
                .px(p.s(10.0))
                .py(p.s(6.0))
                .border_t_1()
                .border_color(rgb(t.hairline_border))
                .flex()
                .items_start()
                .gap(p.s(8.0))
                .child(
                    div()
                        .font_family(p.mono_font.clone())
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.accent))
                        .flex_shrink_0()
                        .child(format!("[^{}]", fn_def.label)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(p.s(4.0))
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_secondary))
                        .children(fn_def.blocks.iter().enumerate().map(|(i, b)| {
                            self.render_md_block(
                                b,
                                block_idx * 53 + i,
                                owner,
                                doc_rel_path,
                                image_scope,
                                false,
                                false,
                                None,
                                p,
                                cx,
                                depth + 1,
                            )
                        })),
                )
                .into_any_element(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inline_text(
        &self,
        inline: &InlineText,
        id_prefix: String,
        owner: &MarkdownPreviewOwner,
        doc_rel_path: &str,
        image_scope: &ImageSourceScope,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match inline {
            InlineText::Empty => div().into_any_element(),
            InlineText::Plain(text) => div()
                .w_full()
                .min_w_0()
                .child(text.clone())
                .into_any_element(),
            InlineText::Styled(tb) => {
                self.render_styled_text_block(tb, id_prefix, owner, doc_rel_path, p, cx)
            }
            InlineText::Mixed(_) => {
                // Group consecutive inline images into a wrapped horizontal badge strip while
                // keeping text runs cleanly separated (zero `\u{FFFC}` placeholders).
                let mut rows: Vec<AnyElement> = Vec::new();
                let mut img_strip: Vec<AnyElement> = Vec::new();
                let mut seg_i = 0usize;

                inline.visit_segments(|seg| {
                    match seg {
                        InlineSegmentRef::Plain(s) => {
                            if !img_strip.is_empty() {
                                let strip = std::mem::take(&mut img_strip);
                                rows.push(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(p.s(6.0))
                                        .children(strip)
                                        .into_any_element(),
                                );
                            }
                            rows.push(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .child(s.to_string())
                                    .into_any_element(),
                            );
                        }
                        InlineSegmentRef::Styled(tb) => {
                            if !img_strip.is_empty() {
                                let strip = std::mem::take(&mut img_strip);
                                rows.push(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(p.s(6.0))
                                        .children(strip)
                                        .into_any_element(),
                                );
                            }
                            rows.push(self.render_styled_text_block(
                                tb,
                                format!("{id_prefix}-s{seg_i}"),
                                owner,
                                doc_rel_path,
                                p,
                                cx,
                            ));
                        }
                        InlineSegmentRef::Image(img) => {
                            img_strip.push(self.render_inline_image(
                                img,
                                format!("{id_prefix}-img{seg_i}"),
                                owner,
                                doc_rel_path,
                                image_scope,
                                p,
                                cx,
                            ));
                        }
                    }
                    seg_i += 1;
                });

                if !img_strip.is_empty() {
                    rows.push(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(p.s(6.0))
                            .children(img_strip)
                            .into_any_element(),
                    );
                }

                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(p.s(6.0))
                    .children(rows)
                    .into_any_element()
            }
        }
    }

    fn render_styled_text_block(
        &self,
        tb: &StyledTextBlock,
        id_prefix: String,
        owner: &MarkdownPreviewOwner,
        doc_rel_path: &str,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> =
            Vec::with_capacity(tb.spans.len());
        let mut link_ranges: Vec<Range<usize>> = Vec::new();
        let mut link_targets: Vec<String> = Vec::new();
        let links = tb.links_slice();

        for sp in &tb.spans {
            let range = sp.byte_range();
            if range.start >= range.end || range.end > tb.text.len() {
                continue;
            }
            let mut hs = HighlightStyle::default();
            if sp.style.contains(InlineStyle::BOLD) {
                hs.font_weight = Some(FontWeight::BOLD);
            }
            if sp.style.contains(InlineStyle::ITALIC) {
                hs.font_style = Some(FontStyle::Italic);
            }
            if sp.style.contains(InlineStyle::STRIKE) {
                hs.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(rgb(t.text_muted).into()),
                });
            }
            if sp.style.contains(InlineStyle::CODE) {
                hs.background_color = Some(rgb(t.hover_surface).into());
                hs.color = Some(rgb(t.text_bright).into());
            }
            if let Some(link_idx) = sp.link_idx()
                && let Some(url) = links.get(link_idx as usize)
            {
                hs.color = Some(rgb(t.accent).into());
                hs.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(rgb(t.accent).into()),
                    wavy: false,
                });
                link_ranges.push(range.clone());
                link_targets.push(url.clone());
            }
            highlights.push((range, hs));
        }

        let styled = if highlights.is_empty() {
            StyledText::new(tb.text.clone())
        } else {
            StyledText::new(tb.text.clone()).with_highlights(highlights)
        };

        if link_ranges.is_empty() {
            div().w_full().min_w_0().child(styled).into_any_element()
        } else {
            let owner_click = owner.clone();
            let doc_path_click = doc_rel_path.to_string();
            let entity = cx.entity().clone();
            div()
                .w_full()
                .min_w_0()
                .child(
                    InteractiveText::new(SharedString::from(id_prefix), styled).on_click(
                        link_ranges,
                        move |idx, _window, cx| {
                            if let Some(url) = link_targets.get(idx) {
                                let url_owned = url.clone();
                                let owner_c = owner_click.clone();
                                let doc_c = doc_path_click.clone();
                                entity.update(cx, |this, cx| {
                                    this.handle_markdown_link_click(
                                        &owner_c, &doc_c, &url_owned, cx,
                                    );
                                });
                            }
                        },
                    ),
                )
                .into_any_element()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inline_image(
        &self,
        inline_img: &InlineImage,
        id_str: String,
        owner: &MarkdownPreviewOwner,
        doc_rel_path: &str,
        image_scope: &ImageSourceScope,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        if inline_img.is_remote {
            let open_url = inline_img
                .link_url
                .clone()
                .unwrap_or_else(|| inline_img.url.clone());
            let label = if inline_img.alt.is_empty() {
                translate("markdown.remote_image_label")
            } else {
                inline_img.alt.clone()
            };
            return div()
                .id(SharedString::from(id_str))
                .px(p.s(8.0))
                .py(p.s(4.0))
                .rounded(p.s(CONTROL_RADIUS_PX as f32))
                .border_1()
                .border_color(rgb(t.hairline_border))
                .bg(rgb(t.panel_surface))
                .flex()
                .items_center()
                .gap(p.s(6.0))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(t.hover_surface)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    let lower = open_url.to_ascii_lowercase();
                    if lower.starts_with("https://") || lower.starts_with("http://") {
                        cx.open_url(&open_url);
                    }
                }))
                .child(p.icon("icons/ui/external.svg", IconSize::Xs, t.accent))
                .child(
                    div()
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.accent))
                        .child(label),
                )
                .into_any_element();
        }

        let resolved = resolve_markdown_asset_rel_path(doc_rel_path, &inline_img.url);
        let (slot_snapshot, needs_load) = match resolved.as_ref() {
            Ok(rel) => {
                let key = ImageKey {
                    source: image_scope.clone(),
                    rel_path: rel.clone(),
                };
                let guard = self.markdown_image_cache.borrow();
                let snap = guard.get(&key).cloned();
                let need = matches!(snap, None | Some(ImageSlot::MetadataOnly { .. }));
                drop(guard);
                (snap, need.then_some(key))
            }
            Err(_) => (None, None),
        };
        if let Some(key) = needs_load {
            self.ensure_markdown_image_loaded(key, cx);
        }

        let max_display_w = p.s_f32(780.0);
        let inner = match slot_snapshot.as_ref() {
            Some(ImageSlot::Ready {
                width_px,
                height_px,
                image,
            }) => {
                let w = (*width_px as f32).min(max_display_w).max(16.0);
                let h = (*height_px as f32) * (w / (*width_px as f32).max(1.0));
                img(Arc::clone(image))
                    .w(px(w))
                    .h(px(h))
                    .rounded(p.s(CONTROL_RADIUS_PX as f32))
                    .into_any_element()
            }
            Some(ImageSlot::MetadataOnly {
                width_px,
                height_px,
            }) => {
                let w = (*width_px as f32).min(max_display_w).max(16.0);
                let h = (*height_px as f32) * (w / (*width_px as f32).max(1.0));
                div()
                    .w(px(w))
                    .h(px(h))
                    .rounded(p.s(CONTROL_RADIUS_PX as f32))
                    .bg(rgb(t.panel_surface))
                    .border_1()
                    .border_color(rgb(t.hairline_border))
                    .into_any_element()
            }
            Some(ImageSlot::Loading) | None if resolved.is_ok() => div()
                .px(p.s(10.0))
                .py(p.s(6.0))
                .rounded(p.s(CONTROL_RADIUS_PX as f32))
                .bg(rgb(t.panel_surface))
                .border_1()
                .border_color(rgb(t.hairline_border))
                .text_size(p.font(12.0))
                .text_color(rgb(t.text_muted))
                .child(translate("markdown.image_loading"))
                .into_any_element(),
            _ => {
                let alt_text = if inline_img.alt.is_empty() {
                    translate("markdown.image_failed")
                } else {
                    format!(
                        "{} ({})",
                        inline_img.alt,
                        translate("markdown.image_failed")
                    )
                };
                div()
                    .px(p.s(8.0))
                    .py(p.s(4.0))
                    .rounded(p.s(CONTROL_RADIUS_PX as f32))
                    .bg(rgb(t.panel_surface))
                    .border_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .child(p.icon("icons/ui/warning.svg", IconSize::Xs, t.text_muted))
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(alt_text),
                    )
                    .into_any_element()
            }
        };

        if let Some(link_url) = inline_img.link_url.clone() {
            let owner_click = owner.clone();
            let doc_c = doc_rel_path.to_string();
            div()
                .id(SharedString::from(id_str))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.handle_markdown_link_click(&owner_click, &doc_c, &link_url, cx);
                }))
                .child(inner)
                .into_any_element()
        } else {
            inner
        }
    }

    /// Ensure a `MarkdownPreviewState` exists for a Project Files Markdown tab (`<= 2 MiB`)
    /// by parsing the file off the UI thread (or directly from the active editor buffer).
    pub(crate) fn ensure_project_markdown_preview(
        &mut self,
        rel_path: &str,
        source_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !graft_markdown::is_markdown_path(rel_path) {
            return;
        }
        if let Some(src) = source_override {
            let parsed = Arc::new(graft_markdown::parse(&src));
            let arc_src: Arc<str> = Arc::from(src);
            if let Some(existing) = self.markdown_previews.get_mut(rel_path) {
                existing.update_doc(parsed, arc_src);
            } else {
                self.markdown_previews.insert(
                    rel_path.to_string(),
                    MarkdownPreviewState::new(parsed, arc_src),
                );
            }
            return;
        }
        if self.markdown_previews.contains_key(rel_path) {
            return;
        }
        let repo_root = self.active_repo_path();
        let rel = rel_path.to_string();
        let rel_key = rel.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_gen = self.repo_generation;
        cx.spawn(async move |this, cx| {
            let parsed: Option<(Arc<MarkdownDoc>, Arc<str>)> = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    let full =
                        crate::views::project_files::resolve_repo_file_path(&repo_root, &rel)
                            .ok()?;
                    let meta = std::fs::metadata(&full).ok()?;
                    if meta.len() as usize > graft_markdown::MAX_MARKDOWN_PREVIEW_BYTES {
                        return None;
                    }
                    let bytes = std::fs::read(&full).ok()?;
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let doc = Arc::new(graft_markdown::parse(&text));
                    Some((doc, Arc::from(text)))
                })
                .await
                .ok()
                .flatten()
            })
            .await
            .ok()
            .flatten();

            if let Some((doc, src)) = parsed {
                let _ = this.update(cx, |view, cx| {
                    if view.repo_generation != req_gen {
                        return;
                    }
                    if let Some(existing) = view.markdown_previews.get_mut(&rel_key) {
                        existing.update_doc(doc, src);
                    } else {
                        // Keep only the active Markdown preview resident so switching between
                        // large Markdown files never accumulates multiple multi-MB ASTs in RAM.
                        view.markdown_previews.retain(|k, _| k == &rel_key);
                        view.markdown_previews
                            .insert(rel_key.clone(), MarkdownPreviewState::new(doc, src));
                    }
                    // Release redundant read-only source lines while in Preview mode.
                    if view.state.markdown_view_mode
                        == crate::views::markdown::MarkdownViewMode::Preview
                        && let Some(tab) = view
                            .center_tabs
                            .files
                            .iter_mut()
                            .find(|t| t.rel_path == rel_key)
                        && let crate::views::project_files::FileViewerContent::Text {
                            lines,
                            syntax_lines,
                            ..
                        } = &mut tab.content
                    {
                        lines.clear();
                        lines.shrink_to_fit();
                        *syntax_lines = HighlightedLines::default();
                    }
                    view.notify_file_editor(cx);
                });
            }
        })
        .detach();
    }

    /// Switch the persisted Project Files Markdown mode (`Source | Split | Preview`).
    pub(crate) fn set_project_markdown_mode(
        &mut self,
        rel_path: &str,
        mode: crate::views::markdown::MarkdownViewMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.markdown_view_mode = mode;
        self.persist_state();
        match mode {
            crate::views::markdown::MarkdownViewMode::Preview => {
                let live_src = if self.file_editor.path.as_deref() == Some(rel_path) {
                    self.file_editor
                        .editor
                        .as_ref()
                        .map(|ed| ed.read(cx).value().to_string())
                } else {
                    None
                };
                if !self.file_editor.dirty && self.file_editor.editor.is_some() {
                    self.file_editor.release_editor();
                    crate::workbench::trim_os_working_set();
                }
                self.ensure_project_markdown_preview(rel_path, live_src, cx);
            }
            crate::views::markdown::MarkdownViewMode::Split => {
                // Auto-enter edit mode when no other file tab has unsaved edits; otherwise open
                // Split read-only with a non-blocking toast (spec §5.3).
                if self.file_editor.path.as_deref() != Some(rel_path) {
                    if let Some(dirty_other) = self.active_dirty_file_path()
                        && dirty_other != rel_path
                    {
                        self.show_balloon_toast(
                            IntBannerKind::Warning,
                            translate("file_viewer.unsaved_other").replace("{file}", &dirty_other),
                            None,
                            cx,
                        );
                    } else {
                        self.enter_file_edit_mode(rel_path, window, cx);
                    }
                }
                let live_src = if self.file_editor.path.as_deref() == Some(rel_path) {
                    self.file_editor
                        .editor
                        .as_ref()
                        .map(|ed| ed.read(cx).value().to_string())
                } else {
                    None
                };
                self.ensure_project_markdown_preview(rel_path, live_src, cx);
            }
            crate::views::markdown::MarkdownViewMode::Source => {
                self.evict_all_markdown_images(cx);
                self.sync_file_editor_for_view(rel_path, window, cx);
            }
        }
        self.notify_file_editor(cx);
        cx.notify();
    }

    /// Toggle the collapsible Table of Contents sidebar for a Markdown preview surface.
    pub(crate) fn toggle_markdown_toc(
        &mut self,
        owner: &MarkdownPreviewOwner,
        cx: &mut Context<Self>,
    ) {
        match owner {
            MarkdownPreviewOwner::ProjectFile(rel) => {
                if let Some(st) = self.markdown_previews.get_mut(rel) {
                    st.toc_open = !st.toc_open;
                }
                self.notify_file_editor(cx);
            }
            MarkdownPreviewOwner::RevisionBrowser => {
                if let Some(st) = self
                    .modals
                    .revision_browser
                    .as_mut()
                    .and_then(|rb| rb.markdown_preview.as_mut())
                {
                    st.toc_open = !st.toc_open;
                }
            }
            MarkdownPreviewOwner::RichDiff { .. } => {}
        }
        cx.notify();
    }

    /// Debounced (`120 ms`) live incremental re-parse + cursor-line scroll sync in `Split` mode.
    pub(crate) fn schedule_split_markdown_reparse(
        &mut self,
        rel_path: String,
        new_source: String,
        cursor_line_0based: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if !graft_markdown::is_markdown_path(&rel_path)
            || self.state.markdown_view_mode != crate::views::markdown::MarkdownViewMode::Split
        {
            return;
        }
        self.markdown_reparse_seq = self.markdown_reparse_seq.wrapping_add(1);
        let seq = self.markdown_reparse_seq;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            let should_run = this
                .update(cx, |v, _| v.markdown_reparse_seq == seq)
                .unwrap_or(false);
            if !should_run {
                return;
            }
            let src_bg = new_source.clone();
            let parsed = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || Arc::new(graft_markdown::parse(&src_bg)))
                    .await
                    .ok()
            })
            .await
            .ok()
            .flatten();

            if let Some(doc) = parsed {
                let _ = this.update(cx, |view, cx| {
                    if view.markdown_reparse_seq != seq {
                        return;
                    }
                    let arc_src: Arc<str> = Arc::from(new_source);
                    if let Some(st) = view.markdown_previews.get_mut(&rel_path) {
                        st.update_doc(doc, arc_src);
                        if let Some(ln) = cursor_line_0based {
                            st.sync_to_source_line(ln);
                        }
                    } else {
                        let st = MarkdownPreviewState::new(doc, arc_src);
                        if let Some(ln) = cursor_line_0based {
                            st.sync_to_source_line(ln);
                        }
                        view.markdown_previews.insert(rel_path, st);
                    }
                    view.notify_file_editor(cx);
                });
            }
        })
        .detach();
    }

    /// Toggle a GFM task checkbox (`[ ]` <-> `[x]`):
    /// - When the file is currently open in `IntCodeEditor`, mutates the live editor buffer.
    /// - When the file is clean (read-only Preview), performs a CRLF-preserving single-byte
    ///   atomic write-through on disk and refreshes `MarkdownDoc` immediately.
    pub(crate) fn toggle_markdown_task_checkbox(
        &mut self,
        rel_path: &str,
        byte_offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_editor.path.as_deref() == Some(rel_path)
            && let Some(ed) = self.file_editor.editor.clone()
        {
            let cur = ed.read(cx).value().to_string();
            if let Some(updated) = graft_markdown::toggle_checkbox_at(&cur, byte_offset) {
                let updated_for_preview = updated.clone();
                ed.update(cx, |state, cx| {
                    state.set_value(updated, window, cx);
                });
                self.file_editor.dirty = true;
                self.ensure_project_markdown_preview(rel_path, Some(updated_for_preview), cx);
                self.notify_file_editor(cx);
                cx.notify();
            }
            return;
        }

        let repo_root = self.active_repo_path();
        let rel = rel_path.to_string();
        let rel_bg = rel.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_gen = self.repo_generation;
        cx.spawn(async move |this, cx| {
            let res: Result<(Arc<MarkdownDoc>, Arc<str>), String> = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    let full =
                        crate::views::project_files::resolve_repo_file_path(&repo_root, &rel_bg)?;
                    let raw = std::fs::read_to_string(&full)
                        .map_err(|e| format!("Failed to read file: {e}"))?;
                    let updated = graft_markdown::toggle_checkbox_at(&raw, byte_offset)
                        .ok_or_else(|| "Checkbox offset out of sync".to_string())?;
                    graft_large_text::write_bytes_atomic(&full, updated.as_bytes())
                        .map_err(|e| format!("Failed to save checkbox: {e}"))?;
                    let doc = Arc::new(graft_markdown::parse(&updated));
                    Ok((doc, Arc::from(updated)))
                })
                .await
                .map_err(|e| format!("Task failed: {e}"))?
            })
            .await
            .unwrap_or_else(|e| Err(format!("Background task failed: {e}")));

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                match res {
                    Ok((doc, src)) => {
                        if let Some(st) = view.markdown_previews.get_mut(&rel) {
                            st.update_doc(doc, src);
                        } else {
                            view.markdown_previews
                                .insert(rel.clone(), MarkdownPreviewState::new(doc, src));
                        }
                        view.reload_active_worktree_status(cx);
                        view.notify_file_editor(cx);
                        cx.notify();
                    }
                    Err(err) => {
                        view.show_balloon_toast(IntBannerKind::Warning, err, None, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Switch the single-file Diff Viewer between `Code Diff` and `Rich Diff` for `.md` files.
    pub(crate) fn set_diff_markdown_mode(
        &mut self,
        mode: crate::views::markdown::DiffMarkdownMode,
        cx: &mut Context<Self>,
    ) {
        if self.diff_data.markdown_mode == mode
            && (mode == crate::views::markdown::DiffMarkdownMode::Code
                || self.diff_data.markdown_rich_diff.is_some())
        {
            return;
        }
        self.diff_data.markdown_mode = mode;
        match mode {
            crate::views::markdown::DiffMarkdownMode::Code => {
                self.clear_diff_markdown_rich(cx);
            }
            crate::views::markdown::DiffMarkdownMode::Rich => {
                // Single-file Rich Diff scope: auto-exit continuous all-files mode if active.
                if self.diff_opts.all_files_mode {
                    self.diff_opts.all_files_mode = false;
                    self.diff_data.continuous_state = None;
                }
                self.load_diff_markdown_rich_async(cx);
            }
        }
        self.notify_diff_viewer(cx);
        cx.notify();
    }

    /// Immediately release Rich Diff parsed docs, caches, and GPU images.
    pub(crate) fn clear_diff_markdown_rich(&mut self, cx: &mut Context<Self>) {
        self.diff_data.markdown_rich_seq = self.diff_data.markdown_rich_seq.wrapping_add(1);
        let had_rich = self.diff_data.markdown_rich_diff.take().is_some();
        self.evict_all_markdown_images(cx);
        if had_rich {
            crate::workbench::trim_os_working_set();
        }
    }

    /// Parse old/new Markdown buffers for the active Diff source on `bg_rt` and compute Rich Diff.
    pub(crate) fn load_diff_markdown_rich_async(&mut self, cx: &mut Context<Self>) {
        if self.diff_data.large_diff_meta.is_some()
            || matches!(
                self.diff_data.content,
                crate::window_state::DiffContent::Binary
                    | crate::window_state::DiffContent::LfsPointer
            )
        {
            self.diff_data.markdown_mode = crate::views::markdown::DiffMarkdownMode::Code;
            self.diff_data.markdown_rich_diff = None;
            return;
        }

        let (doc_path, old_bytes, new_bytes, old_scope, new_scope) = match &self.diff_data.source {
            crate::window_state::DiffSource::WorkingFile {
                path,
                scope,
                old_bytes,
                new_bytes,
                ..
            } => {
                if !graft_markdown::is_markdown_path(path) {
                    self.diff_data.markdown_mode = crate::views::markdown::DiffMarkdownMode::Code;
                    self.diff_data.markdown_rich_diff = None;
                    return;
                }
                let (old_sc, new_sc) = match scope {
                    crate::window_state::DiffStagedScope::Staged => (
                        ImageSourceScope::Commit("HEAD".to_string()),
                        ImageSourceScope::Commit(":0".to_string()),
                    ),
                    crate::window_state::DiffStagedScope::Unstaged => (
                        ImageSourceScope::Commit(":0".to_string()),
                        ImageSourceScope::WorkingTree,
                    ),
                };
                (
                    path.clone(),
                    Arc::clone(old_bytes),
                    Arc::clone(new_bytes),
                    old_sc,
                    new_sc,
                )
            }
            crate::window_state::DiffSource::CommitFile {
                path,
                old_bytes,
                new_bytes,
            } => {
                if !graft_markdown::is_markdown_path(path) {
                    self.diff_data.markdown_mode = crate::views::markdown::DiffMarkdownMode::Code;
                    self.diff_data.markdown_rich_diff = None;
                    return;
                }
                let new_oid = self
                    .commit_selection
                    .selected_oid
                    .clone()
                    .unwrap_or_else(|| "HEAD".to_string());
                let old_oid = self
                    .commit_selection
                    .selected_parent_oid
                    .clone()
                    .unwrap_or_else(|| format!("{new_oid}^"));
                (
                    path.clone(),
                    Arc::clone(old_bytes),
                    Arc::clone(new_bytes),
                    ImageSourceScope::Commit(old_oid),
                    ImageSourceScope::Commit(new_oid),
                )
            }
            crate::window_state::DiffSource::None => {
                self.diff_data.markdown_rich_diff = None;
                return;
            }
        };

        self.diff_data.markdown_rich_seq = self.diff_data.markdown_rich_seq.wrapping_add(1);
        let seq = self.diff_data.markdown_rich_seq;
        let bg_rt = Arc::clone(&self.bg_rt);
        cx.spawn(async move |this, cx| {
            let built = run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || {
                    let old_str = String::from_utf8_lossy(&old_bytes).into_owned();
                    let new_str = String::from_utf8_lossy(&new_bytes).into_owned();
                    let old_doc = Arc::new(graft_markdown::parse(&old_str));
                    let new_doc = Arc::new(graft_markdown::parse(&new_str));
                    let rows = graft_markdown::diff_markdown_docs(&old_doc, &new_doc);
                    (
                        old_doc,
                        new_doc,
                        Arc::<str>::from(old_str),
                        Arc::<str>::from(new_str),
                        rows,
                    )
                })
                .await
                .ok()
            })
            .await
            .ok()
            .flatten();

            if let Some((old_doc, new_doc, old_src, new_src, rows)) = built {
                let _ = this.update(cx, |view, cx| {
                    if view.diff_data.markdown_rich_seq != seq
                        || view.diff_data.markdown_mode
                            != crate::views::markdown::DiffMarkdownMode::Rich
                    {
                        return;
                    }
                    view.diff_data.markdown_rich_diff = Some(MarkdownRichDiffState::new(
                        doc_path, old_doc, new_doc, old_src, new_src, rows, old_scope, new_scope,
                    ));
                    view.notify_diff_viewer(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Synchronize the Revision Browser's optional Markdown preview whenever a `.md` file is selected.
    pub(crate) fn sync_revision_browser_markdown_preview(&mut self) {
        let Some(rb) = self.modals.revision_browser.as_mut() else {
            return;
        };
        let is_md = rb
            .selected_file
            .as_deref()
            .is_some_and(graft_markdown::is_markdown_path);
        if is_md && rb.markdown_preview_mode {
            let text = rb.preview_text.to_string();
            let doc = Arc::new(graft_markdown::parse(&text));
            rb.markdown_preview = Some(MarkdownPreviewState::new(doc, Arc::from(text)));
        } else {
            rb.markdown_preview = None;
        }
    }
}
