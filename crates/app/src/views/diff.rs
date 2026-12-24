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
    DiffHunk, DiffLineKind, InlineSpan, SideBySideRow, build_side_by_side_rows,
    compute_inline_diff_spans,
};
use graft_git_core::pool::ChangeKind;
use graft_i18n::translate;
use graft_syntax::{LanguageId, detect_language, should_highlight};
use graft_ui_shell::components::{
    IconSize, IntBadge, IntButton, IntButtonVariant, IntListRow, IntSegmentItem,
    IntSegmentedControl, IntUiPalette, icon_svg_sized,
};
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

const MAX_DIFF_LINES: usize = 350;
const DIFF_LINE_HEIGHT_PX: f32 = 20.0;
const DIFF_DIVIDER_WIDTH_PX: f32 = 34.0;
const DIFF_OVERVIEW_WIDTH_PX: f32 = 10.0;

static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

pub(crate) type LineCaptures = Vec<(Range<usize>, &'static str)>;

/// Cached per-line capture spans for the active diff view (immediately dropped on file switch).
#[derive(Debug, Clone, Default)]
pub(crate) struct DiffSyntaxCache {
    pub old_lines: Vec<LineCaptures>,
    pub new_lines: Vec<LineCaptures>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiffStats {
    pub added: usize,
    pub deleted: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SbsChangeKind {
    Modified,
    Inserted,
    Deleted,
}

#[derive(Debug, Clone)]
struct SbsDividerBand {
    left_y0: f32,
    left_y1: f32,
    right_y0: f32,
    right_y1: f32,
    color: u32,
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

fn classify_sbs_row(row: &SideBySideRow) -> Option<SbsChangeKind> {
    match (row.left_kind, row.right_kind) {
        (DiffLineKind::Removed, DiffLineKind::Added) => Some(SbsChangeKind::Modified),
        (DiffLineKind::Padding, DiffLineKind::Added) => Some(SbsChangeKind::Inserted),
        (DiffLineKind::Removed, DiffLineKind::Padding) => Some(SbsChangeKind::Deleted),
        _ => None,
    }
}

/// Group consecutive changed rows in a Side-by-Side hunk into JetBrains `DiffDrawUtil` Bezier bands.
fn compute_sbs_divider_bands(rows: &[SideBySideRow], p: &IntUiPalette) -> Vec<SbsDividerBand> {
    let t = p.tokens;
    let mut bands = Vec::new();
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
        let y0 = (start as f32) * DIFF_LINE_HEIGHT_PX;
        let y1 = (i as f32) * DIFF_LINE_HEIGHT_PX;
        let (left_y0, left_y1, right_y0, right_y1, color) = match kind {
            SbsChangeKind::Modified => (y0, y1, y0, y1, t.diff_mod_gutter),
            SbsChangeKind::Inserted => (y0, y0 + 2.0, y0, y1, t.diff_add_gutter),
            SbsChangeKind::Deleted => (y0, y1, y0, y0 + 2.0, t.diff_del_gutter),
        };
        bands.push(SbsDividerBand {
            left_y0,
            left_y1,
            right_y0,
            right_y1,
            color,
        });
    }
    bands
}

fn compute_overview_markers(hunks: &[DiffHunk], p: &IntUiPalette) -> Vec<OverviewMarker> {
    let t = p.tokens;
    let mut total_rows = 0usize;
    let mut spans: Vec<(usize, usize, u32)> = Vec::new();

    for hunk in hunks {
        let rows = build_side_by_side_rows(hunk);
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
        total_rows += rows.len().max(1);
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

fn render_sbs_bezier_divider(bands: Vec<SbsDividerBand>) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let x0 = bounds.origin.x;
            let x1 = bounds.origin.x + bounds.size.width;
            let mid_x = bounds.origin.x + bounds.size.width * 0.5;

            for band in &bands {
                let y_l0 = bounds.origin.y + px(band.left_y0);
                let y_l1 = bounds.origin.y + px(band.left_y1);
                let y_r0 = bounds.origin.y + px(band.right_y0);
                let y_r1 = bounds.origin.y + px(band.right_y1);

                let mut fill_path = PathBuilder::fill();
                fill_path.move_to(point(x0, y_l0));
                fill_path.cubic_bezier_to(point(x1, y_r0), point(mid_x, y_l0), point(mid_x, y_r0));
                fill_path.line_to(point(x1, y_r1));
                fill_path.cubic_bezier_to(point(x0, y_l1), point(mid_x, y_r1), point(mid_x, y_l1));
                fill_path.close();
                if let Ok(path) = fill_path.build() {
                    let mut col: Hsla = rgb(band.color).into();
                    col.a = 0.26;
                    window.paint_path(path, col);
                }

                for (sy, ey) in [(y_l0, y_r0), (y_l1, y_r1)] {
                    let mut stroke = PathBuilder::stroke(px(1.1));
                    stroke.move_to(point(x0, sy));
                    stroke.cubic_bezier_to(point(x1, ey), point(mid_x, sy), point(mid_x, ey));
                    if let Ok(path) = stroke.build() {
                        let mut col: Hsla = rgb(band.color).into();
                        col.a = 0.72;
                        window.paint_path(path, col);
                    }
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

fn render_overview_stripe(markers: Vec<OverviewMarker>, p: &IntUiPalette) -> AnyElement {
    let t = p.tokens;
    div()
        .w(px(DIFF_OVERVIEW_WIDTH_PX))
        .h_full()
        .flex_shrink_0()
        .bg(rgb(t.island_bg))
        .border_l_1()
        .border_color(rgb(t.diff_gutter_border))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let h = f32::from(bounds.size.height);
                    if h <= 4.0 {
                        return;
                    }
                    let pad = 4.0f32;
                    let usable = (h - pad * 2.0).max(1.0);
                    for m in &markers {
                        let y0 = pad + m.start_frac * usable;
                        let mh = ((m.end_frac - m.start_frac) * usable).clamp(4.0, 22.0);
                        let rect = Bounds {
                            origin: point(bounds.origin.x + px(2.0), bounds.origin.y + px(y0)),
                            size: size(px(DIFF_OVERVIEW_WIDTH_PX - 4.0), px(mh)),
                        };
                        window.paint_quad(fill(rect, rgb(m.color)));
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn find_syntax(lang: LanguageId) -> Option<&'static SyntaxReference> {
    let name = lang.gpui_language_name()?;
    let syntaxes = &*SYNTAX_SET;
    let candidates: &[&str] = match name {
        "rust" => &["rs", "Rust"],
        "typescript" => &["ts", "tsx", "TypeScript"],
        "javascript" => &["js", "jsx", "JavaScript"],
        "python" => &["py", "Python"],
        "java" => &["java", "Java"],
        "go" => &["go", "Go"],
        "c" => &["c", "C"],
        "cpp" => &["cpp", "C++"],
        "html" => &["html", "HTML"],
        "css" => &["css", "CSS"],
        "json" => &["json", "JSON"],
        "yaml" => &["yaml", "yml", "YAML"],
        "toml" => &["toml", "TOML"],
        "markdown" => &["md", "Markdown"],
        "bash" => &["sh", "bash", "Bourne Again Shell (bash)"],
        "kotlin" => &["kt", "Kotlin"],
        other => &[other],
    };
    candidates.iter().find_map(|c| {
        syntaxes
            .find_syntax_by_extension(c)
            .or_else(|| syntaxes.find_syntax_by_token(c))
            .or_else(|| syntaxes.find_syntax_by_name(c))
    })
}

fn map_textmate_scope(scope: Scope) -> Option<&'static str> {
    let s = scope.build_string();
    let is =
        |prefix: &str| s == prefix || s.strip_prefix(prefix).is_some_and(|r| r.starts_with('.'));
    if is("punctuation.definition.string")
        || is("punctuation.definition.comment")
        || is("meta")
        || is("source")
        || is("text")
    {
        return None;
    }
    if is("comment.block.documentation") || is("comment.line.documentation") {
        Some("comment.doc")
    } else if is("comment") {
        Some("comment")
    } else if is("constant.character.escape") {
        Some("string.escape")
    } else if is("string.regexp") {
        Some("string.regex")
    } else if is("string") {
        Some("string")
    } else if is("constant.numeric") {
        Some("number")
    } else if is("constant.language.boolean") {
        Some("boolean")
    } else if is("constant") || is("support.constant") {
        Some("constant")
    } else if is("keyword.operator") {
        Some("operator")
    } else if is("keyword.control.import") || is("meta.preprocessor") {
        Some("preproc")
    } else if is("keyword") || is("storage.modifier") {
        Some("keyword")
    } else if is("storage.type") {
        if [
            "class",
            "enum",
            "function",
            "impl",
            "interface",
            "module",
            "namespace",
            "struct",
            "trait",
            "type",
            "let",
            "var",
            "const",
        ]
        .iter()
        .any(|w| s.contains(w))
        {
            Some("keyword")
        } else {
            Some("type")
        }
    } else if is("entity.name.function") || is("support.function") {
        Some("function")
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("support.type")
    {
        Some("type")
    } else if is("entity.name.tag") {
        Some("tag")
    } else if is("entity.other.attribute-name") {
        Some("attribute")
    } else if is("variable.other.member") || is("variable.other.property") {
        Some("property")
    } else if is("variable.language") {
        Some("variable.special")
    } else if is("punctuation") {
        Some("punctuation")
    } else {
        None
    }
}

pub(crate) fn highlight_text_lines(text: &str, lang: LanguageId) -> Vec<LineCaptures> {
    if text.is_empty() || !should_highlight(text) {
        return Vec::new();
    }
    let Some(syntax) = find_syntax(lang) else {
        return Vec::new();
    };
    let syntaxes = &*SYNTAX_SET;
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut scope_cache: HashMap<Scope, Option<&'static str>> = HashMap::new();
    let mut result = Vec::new();

    for raw_line in LinesWithEndings::from(text) {
        let trimmed_len = raw_line.trim_end_matches(['\r', '\n']).len();
        let mut line_caps: LineCaptures = Vec::new();
        if let Ok(ops) = parser.parse_line(raw_line, syntaxes) {
            let mut cursor = 0usize;
            for (idx, op) in ops {
                let end = idx.min(trimmed_len);
                if end > cursor
                    && let Some(cap) = scopes.as_slice().iter().rev().find_map(|sc| {
                        *scope_cache
                            .entry(*sc)
                            .or_insert_with(|| map_textmate_scope(*sc))
                    })
                {
                    if let Some(last) = line_caps.last_mut()
                        && last.1 == cap
                        && last.0.end == cursor
                    {
                        last.0.end = end;
                    } else {
                        line_caps.push((cursor..end, cap));
                    }
                }
                let _ = scopes.apply(&op);
                cursor = idx.min(trimmed_len);
            }
            if trimmed_len > cursor
                && let Some(cap) = scopes.as_slice().iter().rev().find_map(|sc| {
                    *scope_cache
                        .entry(*sc)
                        .or_insert_with(|| map_textmate_scope(*sc))
                })
            {
                if let Some(last) = line_caps.last_mut()
                    && last.1 == cap
                    && last.0.end == cursor
                {
                    last.0.end = trimmed_len;
                } else {
                    line_caps.push((cursor..trimmed_len, cap));
                }
            }
        }
        result.push(line_caps);
    }
    result
}

pub(crate) fn build_diff_syntax_cache(
    old_text: &str,
    new_text: &str,
    lang: LanguageId,
) -> DiffSyntaxCache {
    DiffSyntaxCache {
        old_lines: highlight_text_lines(old_text, lang),
        new_lines: highlight_text_lines(new_text, lang),
    }
}

/// Merge syntax foreground runs with translucent word-diff background spans into sorted,
/// non-overlapping GPUI `StyledText` highlight runs.
pub(crate) fn compose_line_highlights(
    line_len: usize,
    syntax_runs: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let clamped_syntax = syntax_runs.iter().filter_map(|(r, st)| {
        let s = r.start.min(line_len);
        let e = r.end.min(line_len);
        (e > s).then_some((s..e, *st))
    });
    let changed_words = word_spans.iter().filter_map(|sp| {
        if !sp.changed {
            return None;
        }
        let s = sp.range.start.min(line_len);
        let e = sp.range.end.min(line_len);
        (e > s).then_some((
            s..e,
            HighlightStyle {
                background_color: Some(word_bg),
                ..Default::default()
            },
        ))
    });
    combine_highlights(clamped_syntax, changed_words).collect()
}

pub(crate) fn resolve_captures_style(
    caps: &[(Range<usize>, &'static str)],
    theme: &Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    caps.iter()
        .filter_map(|(range, name)| {
            theme
                .highlight_theme
                .style(name)
                .map(|st| (range.clone(), st))
        })
        .collect()
}

fn resolve_line_syntax(
    cache: Option<&DiffSyntaxCache>,
    is_new: bool,
    line_no_1based: Option<usize>,
    theme: &Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let (Some(cache), Some(ln)) = (cache, line_no_1based) else {
        return Vec::new();
    };
    let lines = if is_new {
        &cache.new_lines
    } else {
        &cache.old_lines
    };
    let Some(caps) = lines.get(ln.saturating_sub(1)) else {
        return Vec::new();
    };
    resolve_captures_style(caps, theme)
}

pub(crate) fn styled_code_line(
    text: &str,
    syntax: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
) -> AnyElement {
    let display = if text.is_empty() { " " } else { text };
    let runs = compose_line_highlights(display.len(), syntax, word_spans, word_bg);
    if runs.is_empty() {
        div().child(display.to_string()).into_any_element()
    } else {
        StyledText::new(display.to_string())
            .with_highlights(runs)
            .into_any_element()
    }
}

fn commit_change_color(kind: ChangeKind, p: &IntUiPalette) -> u32 {
    let t = p.tokens;
    match kind {
        ChangeKind::Added => t.git_added,
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied => t.git_modified,
        ChangeKind::Deleted => t.git_deleted,
        ChangeKind::Conflicted => t.git_conflict,
        ChangeKind::Untracked => t.git_untracked,
    }
}

fn commit_change_code(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::Copied => "C",
        ChangeKind::Conflicted => "U",
        ChangeKind::Untracked => "?",
    }
}

fn revision_labels(source: &DiffSource, commit_oid: Option<&str>) -> (String, String) {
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
            let short: String = commit_oid.unwrap_or_default().chars().take(7).collect();
            let right = if short.is_empty() {
                translate("diff.rev_commit")
            } else {
                format!("{} {short}", translate("diff.rev_commit"))
            };
            (translate("diff.rev_parent"), right)
        }
        DiffSource::None => (String::new(), String::new()),
    }
}

impl GraftWindow {
    pub(crate) fn render_diff_pane(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement {
        let t = p.tokens;
        let pane_id = diff_pane_id_for(self.shell.git_log_placement);

        let (subtitle, lang_badge, mm_scope_toggle) = match &self.diff_source {
            DiffSource::None => (String::new(), None, None),
            DiffSource::WorkingFile {
                path,
                scope,
                has_both_staged_and_unstaged,
                new_bytes,
                ..
            } => {
                let first_line = std::str::from_utf8(new_bytes)
                    .ok()
                    .and_then(|s| s.lines().next());
                let lang = detect_language(Path::new(path), first_line).display_name();
                let mm = (*has_both_staged_and_unstaged).then_some((path.clone(), *scope));
                (path.clone(), Some(lang), mm)
            }
            DiffSource::CommitFile {
                path, new_bytes, ..
            } => {
                let first_line = std::str::from_utf8(new_bytes)
                    .ok()
                    .and_then(|s| s.lines().next());
                let lang = detect_language(Path::new(path), first_line).display_name();
                (path.clone(), Some(lang), None)
            }
        };

        let (file_title, file_dir) = if subtitle.is_empty() {
            (translate("diff.title"), None)
        } else {
            let (name, dir) = split_file_dir_name(&subtitle);
            (name.to_string(), dir.map(ToOwned::to_owned))
        };

        let stats = match &self.diff_content {
            DiffContent::Hunks(hunks) => Some(compute_diff_stats(hunks)),
            _ => None,
        };
        let overview_markers = match &self.diff_content {
            DiffContent::Hunks(hunks) => compute_overview_markers(hunks, p),
            _ => Vec::new(),
        };
        let (left_rev, right_rev) =
            revision_labels(&self.diff_source, self.selected_commit_oid.as_deref());
        let unified_active = self.diff_view_mode == DiffViewMode::Unified;
        let ws_active = self.diff_options.ignore_whitespace;

        let commit_inspector = self
            .selected_commit_details
            .as_ref()
            .map(|details| self.render_commit_details_header(details, p, cx));

        let has_file = !subtitle.is_empty();
        let is_empty_diff = matches!(&self.diff_content, DiffContent::Empty);
        let inline_commit_rev =
            self.selected_commit_details.is_some() && unified_active && has_file;
        let show_revision_bar = !inline_commit_rev
            && matches!(&self.diff_content, DiffContent::Hunks(h) if !h.is_empty())
            && !left_rev.is_empty();

        let body = match &self.diff_content {
            DiffContent::Empty => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .px(px(24.0))
                .child(icon_svg_sized(
                    "icons/ui/diff.svg",
                    IconSize::Lg,
                    t.text_muted,
                ))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(t.text_muted))
                        .child(translate("diff.empty")),
                )
                .into_any_element(),
            DiffContent::Binary => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .text_size(px(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.binary_file"))
                .into_any_element(),
            DiffContent::LfsPointer => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .text_size(px(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.lfs_pointer"))
                .into_any_element(),
            DiffContent::Hunks(hunks) => match self.diff_view_mode {
                DiffViewMode::Unified => self.render_unified_hunks(hunks, p, cx).into_any_element(),
                DiffViewMode::SideBySide => self
                    .render_side_by_side_hunks(hunks, p, cx)
                    .into_any_element(),
            },
        };

        // Top JetBrains Islands Header (`36px`):
        // Plain tool-window title when empty; rounded editor tab pill + view switchers when inspecting a file.
        let header = div()
            .h(px(36.0))
            .w_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .bg(rgb(t.island_bg))
            .border_b_1()
            .border_color(rgb(t.island_border))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .overflow_hidden()
                    .when(!has_file, |el| {
                        el.child(
                            div()
                                .px(px(4.0))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text_primary))
                                .whitespace_nowrap()
                                .child(file_title.clone()),
                        )
                    })
                    .when(has_file && !inline_commit_rev, |el| {
                        el.child(
                            div()
                                .h(px(24.0))
                                .px(px(8.0))
                                .rounded(px(6.0))
                                .bg(rgb(t.island_tab_bg))
                                .border_1()
                                .border_color(rgb(t.island_tab_border))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .overflow_hidden()
                                .child(icon_svg_sized(
                                    "icons/ui/file.svg",
                                    IconSize::Sm,
                                    t.git_modified,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(t.text_bright))
                                        .child(file_title),
                                )
                                .when_some(file_dir, |el, dir| {
                                    el.child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .text_size(px(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .whitespace_nowrap()
                                            .child(dir),
                                    )
                                }),
                        )
                    })
                    .when(inline_commit_rev, |el| {
                        let short_hash: String = self
                            .selected_commit_oid
                            .as_deref()
                            .unwrap_or_default()
                            .chars()
                            .take(7)
                            .collect();
                        let compact_right = if short_hash.is_empty() {
                            right_rev.clone()
                        } else {
                            short_hash
                        };
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .min_w_0()
                                .overflow_hidden()
                                .text_size(px(12.0))
                                .child(
                                    div()
                                        .text_color(rgb(t.text_secondary))
                                        .whitespace_nowrap()
                                        .child(left_rev.clone()),
                                )
                                .child(div().text_color(rgb(t.text_muted)).child("→"))
                                .child(
                                    div()
                                        .font_family(p.mono_font.clone())
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(t.text_primary))
                                        .whitespace_nowrap()
                                        .child(compact_right),
                                ),
                        )
                    })
                    .when_some(lang_badge, |el, lang| {
                        el.child(div().flex_shrink_0().child(IntBadge::neutral(lang, p)))
                    })
                    .when(inline_commit_rev, |el| {
                        el.when_some(stats, |row, s| {
                            row.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .flex_shrink_0()
                                    .font_family(p.mono_font.clone())
                                    .text_size(px(11.0))
                                    .when(s.added > 0, |e| {
                                        e.child(
                                            div()
                                                .text_color(rgb(t.git_added))
                                                .child(format!("+{}", s.added)),
                                        )
                                    })
                                    .when(s.deleted > 0, |e| {
                                        e.child(
                                            div()
                                                .text_color(rgb(t.text_secondary))
                                                .child(format!("−{}", s.deleted)),
                                        )
                                    }),
                            )
                        })
                    }),
            )
            .when(has_file, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .when_some(mm_scope_toggle, |el, (path, scope)| {
                            let p_un = path.clone();
                            let p_st = path;
                            el.child(IntSegmentedControl::new(
                                vec![
                                    IntSegmentItem::new(
                                        "diff-scope-unstaged",
                                        translate("diff.unstaged_tab"),
                                        scope == DiffStagedScope::Unstaged,
                                        cx.listener(move |this, _, window, cx| {
                                            this.select_working_file(
                                                p_un.clone(),
                                                DiffStagedScope::Unstaged,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ),
                                    IntSegmentItem::new(
                                        "diff-scope-staged",
                                        translate("diff.staged_tab"),
                                        scope == DiffStagedScope::Staged,
                                        cx.listener(move |this, _, window, cx| {
                                            this.select_working_file(
                                                p_st.clone(),
                                                DiffStagedScope::Staged,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ),
                                ],
                                p,
                            ))
                        })
                        .child(IntSegmentedControl::new(
                            vec![
                                IntSegmentItem::new(
                                    "btn-diff-unified",
                                    translate("diff.unified"),
                                    unified_active,
                                    cx.listener(|this, _, _, cx| {
                                        this.diff_view_mode = DiffViewMode::Unified;
                                        cx.notify();
                                    }),
                                ),
                                IntSegmentItem::new(
                                    "btn-diff-sbs",
                                    translate("diff.side_by_side"),
                                    !unified_active,
                                    cx.listener(|this, _, _, cx| {
                                        this.diff_view_mode = DiffViewMode::SideBySide;
                                        cx.notify();
                                    }),
                                ),
                            ],
                            p,
                        ))
                        .child(
                            IntButton::new("btn-diff-ws", translate("diff.ignore_ws_short"), p)
                                .variant(IntButtonVariant::Toggle(ws_active))
                                .compact()
                                .tooltip(translate("diff.ignore_ws"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.diff_options.ignore_whitespace =
                                        !this.diff_options.ignore_whitespace;
                                    this.recompute_diff();
                                    cx.notify();
                                })),
                        ),
                )
            });

        // JetBrains Revision Sub-Header Bar (`24px`, aligned to Side-by-Side or Unified columns)
        let stat_pills = stats.map(|s| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .font_family(p.mono_font.clone())
                .text_size(px(11.0))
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
                    .h(px(24.0))
                    .w_full()
                    .px(px(10.0))
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.diff_gutter_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(11.0))
                    .text_color(rgb(t.text_secondary))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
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
                div()
                    .h(px(24.0))
                    .w_full()
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.diff_gutter_border))
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_color(rgb(t.text_secondary))
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(rgb(t.diff_mod_gutter)),
                            )
                            .child(left_rev),
                    )
                    .child(
                        div()
                            .w(px(DIFF_DIVIDER_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_x_1()
                            .border_color(rgb(t.diff_gutter_border))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.0))
                            .text_color(rgb(t.text_muted))
                            .child("⇄"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_primary))
                                    .child(
                                        div()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(t.diff_add_gutter)),
                                    )
                                    .child(right_rev),
                            )
                            .when_some(stat_pills, |el, pills| el.child(pills)),
                    )
                    .child(
                        div()
                            .w(px(DIFF_OVERVIEW_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_l_1()
                            .border_color(rgb(t.diff_gutter_border)),
                    )
                    .into_any_element()
            }
        });

        div()
            .id("diff-pane-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.island_bg))
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .when_some(commit_inspector, |el, inspector| el.child(inspector))
            .child(header)
            .when_some(revision_bar, |el, bar| el.child(bar))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .child(if is_empty_diff {
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(body)
                            .into_any_element()
                    } else {
                        div()
                            .id("diff-body-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_scroll()
                            .child(body)
                            .into_any_element()
                    })
                    .when(!overview_markers.is_empty(), |el| {
                        el.child(render_overview_stripe(overview_markers, p))
                    }),
            )
            .into_any_element()
    }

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
        let initials = author_monogram(&details.author);

        div()
            .w_full()
            .flex()
            .flex_col()
            .bg(rgb(t.island_bg))
            .border_b_1()
            .border_color(rgb(t.island_border))
            .flex_shrink_0()
            .child(
                div()
                    .px(px(10.0))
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
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(details.summary.clone()),
                            )
                            .child(
                                div()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(t.hover_surface))
                                    .border_1()
                                    .border_color(rgb(t.hairline_border))
                                    .font_family(p.mono_font.clone())
                                    .text_size(px(11.0))
                                    .text_color(rgb(t.text_secondary))
                                    .flex_shrink_0()
                                    .child(short_oid),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .rounded_full()
                                    .bg(rgb(t.badge_local_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(t.badge_local_fg))
                                    .flex_shrink_0()
                                    .child(initials),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(t.text_secondary))
                                    .child(details.author.clone()),
                            )
                            .child(div().text_color(rgb(t.text_muted)).child("·"))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(format!(
                                        "{} {}",
                                        details.files.len(),
                                        translate("commit_log.details_files")
                                    )),
                            ),
                    )
                    .when(!details.body.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(t.text_primary))
                                .child(details.body.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .id("commit-files-scroll")
                    .max_h(px(112.0))
                    .px(px(6.0))
                    .py(px(4.0))
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(rgb(t.hairline_border))
                    .children(details.files.iter().enumerate().map(|(idx, f)| {
                        let (fname, dir) = split_file_dir_name(&f.path);
                        let selected =
                            self.selected_commit_file.as_deref() == Some(f.path.as_str());
                        let fpath = f.path.clone();
                        let oid_click = commit_oid.clone();
                        let col = commit_change_color(f.status, p);
                        let code = commit_change_code(f.status);
                        let mut row = IntListRow::new(format!("commit-file-{idx}"), p)
                            .height(22)
                            .selected(selected, pane_active)
                            .leading(icon_svg_sized("icons/ui/file.svg", IconSize::Sm, col))
                            .label(fname.to_string())
                            .label_color(col)
                            .trailing(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(px(11.0))
                                    .text_color(rgb(col))
                                    .child(code),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_commit_file(oid_click.clone(), fpath.clone(), cx);
                            }));
                        if let Some(d) = dir {
                            row = row.secondary(d.to_string());
                        }
                        row
                    })),
            )
            .into_any_element()
    }

    /// Sleek JetBrains Folded-Context Separator between hunks (replaces raw Git `@@ ... @@` banners).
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
        let working_info = match &self.diff_source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };
        let hunk_for_stage = hunk.clone();
        let hunk_for_revert = hunk.clone();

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

        div()
            .h(px(24.0))
            .w_full()
            .px(px(10.0))
            .bg(rgb(t.diff_hunk_bg))
            .border_y_1()
            .border_color(rgb(t.diff_gutter_border))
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
                            .text_size(px(11.0))
                            .text_color(rgb(t.text_muted))
                            .whitespace_nowrap()
                            .child(fold_label),
                    )
                    .child(div().flex_1().h(px(1.0)).bg(rgb(t.diff_gutter_border))),
            )
            .when_some(working_info, |el, (file_path, scope)| {
                let fp_revert = file_path.clone();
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
                                        this.action_revert_hunk(
                                            fp_revert.clone(),
                                            hunk_for_revert.clone(),
                                            cx,
                                        );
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
                                        this.action_unstage_hunk(
                                            file_path.clone(),
                                            hunk_for_stage.clone(),
                                            cx,
                                        );
                                    } else {
                                        this.action_stage_hunk(
                                            file_path.clone(),
                                            hunk_for_stage.clone(),
                                            cx,
                                        );
                                    }
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_unified_hunks(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = p.tokens;
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = self.diff_syntax_cache.as_ref();
        let is_working = matches!(self.diff_source, DiffSource::WorkingFile { .. });
        let mut rendered: Vec<AnyElement> = Vec::new();
        let mut prev_old_end = 1usize;

        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if rendered.len() >= MAX_DIFF_LINES {
                break;
            }
            let skipped = hunk.old_start.saturating_sub(prev_old_end);
            if hunk_idx > 0 || skipped > 0 || is_working {
                rendered.push(self.render_folded_separator(hunk_idx, 'u', skipped, hunk, p, cx));
            }
            prev_old_end = hunk.old_start + hunk.old_count;

            // Compute word-level inline diffs for paired Removed/Added lines.
            let sbs_rows = build_side_by_side_rows(hunk);
            let mut old_word_map: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            let mut new_word_map: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            for r in &sbs_rows {
                if r.left_kind == DiffLineKind::Removed && r.right_kind == DiffLineKind::Added {
                    let (ow, nw) = compute_inline_diff_spans(&r.left_text, &r.right_text);
                    if let Some(lno) = r.left_line_no {
                        old_word_map.insert(lno, ow);
                    }
                    if let Some(rno) = r.right_line_no {
                        new_word_map.insert(rno, nw);
                    }
                }
            }

            let mut old_ln = hunk.old_start;
            let mut new_ln = hunk.new_start;
            for (kind, text) in &hunk.lines {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let (old_label, new_label, bg, gutter_bar, syntax_runs, word_spans, word_bg) =
                    match kind {
                        DiffLineKind::Added => {
                            let ln = new_ln;
                            new_ln += 1;
                            let syn = resolve_line_syntax(cache, true, Some(ln), Theme::global(cx));
                            let ws = new_word_map.get(&ln).cloned().unwrap_or_default();
                            (
                                String::new(),
                                format!("{ln:>3}"),
                                t.diff_add_bg,
                                Some(t.diff_add_gutter),
                                syn,
                                ws,
                                add_word_bg,
                            )
                        }
                        DiffLineKind::Removed => {
                            let ln = old_ln;
                            old_ln += 1;
                            let syn =
                                resolve_line_syntax(cache, false, Some(ln), Theme::global(cx));
                            let ws = old_word_map.get(&ln).cloned().unwrap_or_default();
                            (
                                format!("{ln:>3}"),
                                String::new(),
                                t.diff_del_bg,
                                Some(t.diff_del_gutter),
                                syn,
                                ws,
                                del_word_bg,
                            )
                        }
                        DiffLineKind::Context | DiffLineKind::Padding => {
                            let oln = old_ln;
                            let nln = new_ln;
                            old_ln += 1;
                            new_ln += 1;
                            let syn =
                                resolve_line_syntax(cache, true, Some(nln), Theme::global(cx));
                            (
                                format!("{oln:>3}"),
                                format!("{nln:>3}"),
                                t.editor_bg,
                                None,
                                syn,
                                Vec::new(),
                                add_word_bg,
                            )
                        }
                    };

                // Official JetBrains Unified Diff: Dual Old|New line numbers + 3px vertical VCS bar + clean code margin
                rendered.push(
                    div()
                        .w_full()
                        .h(px(DIFF_LINE_HEIGHT_PX))
                        .flex()
                        .items_center()
                        .font_family(p.mono_font.clone())
                        .text_size(px(12.0))
                        .bg(rgb(bg))
                        .child(
                            div()
                                .w(px(61.0))
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .child(
                                    div()
                                        .w(px(29.0))
                                        .pr(px(4.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(old_label),
                                )
                                .child(
                                    div()
                                        .w(px(29.0))
                                        .pr(px(5.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(new_label),
                                )
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h_full()
                                        .when_some(gutter_bar, |el, col| el.bg(rgb(col))),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .pl(px(10.0))
                                .pr(px(16.0))
                                .whitespace_nowrap()
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line(text, &syntax_runs, &word_spans, word_bg)),
                        )
                        .into_any_element(),
                );
            }
        }
        div().min_w_full().flex().flex_col().children(rendered)
    }

    /// Official JetBrains Side-by-Side Diff:
    /// Left Editor | 34px Canvas Bezier Divider (`»` / `×` inline hunk controls) | Right Editor
    /// using authentic JetBrains colors (Modified = Blue, Inserted = Green, Deleted = Slate Gray).
    fn render_side_by_side_hunks(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = p.tokens;
        let mod_word_bg: Hsla = rgb(t.diff_mod_word_bg).into();
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = self.diff_syntax_cache.as_ref();
        let working_info = match &self.diff_source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };
        let mut sections: Vec<AnyElement> = Vec::new();
        let mut total_rows_emitted = 0usize;
        let mut prev_old_end = 1usize;

        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if total_rows_emitted >= MAX_DIFF_LINES {
                break;
            }
            let skipped = hunk.old_start.saturating_sub(prev_old_end);
            if hunk_idx > 0 || skipped > 0 {
                sections.push(self.render_folded_separator(hunk_idx, 's', skipped, hunk, p, cx));
            }
            prev_old_end = hunk.old_start + hunk.old_count;

            let mut rows = build_side_by_side_rows(hunk);
            let remaining_budget = MAX_DIFF_LINES.saturating_sub(total_rows_emitted);
            rows.truncate(remaining_budget);
            total_rows_emitted += rows.len();

            let bands = compute_sbs_divider_bands(&rows, p);
            let hunk_height = (rows.len() as f32) * DIFF_LINE_HEIGHT_PX;
            let first_change_y = bands.first().map(|b| b.left_y0).unwrap_or(0.0);

            let mut left_rows = Vec::with_capacity(rows.len());
            let mut right_rows = Vec::with_capacity(rows.len());

            for row in &rows {
                let change_kind = classify_sbs_row(row);
                let (l_words, r_words) = if change_kind == Some(SbsChangeKind::Modified) {
                    compute_inline_diff_spans(&row.left_text, &row.right_text)
                } else {
                    (Vec::new(), Vec::new())
                };
                let (l_bg, l_bar, l_word_bg) = match change_kind {
                    Some(SbsChangeKind::Modified) => {
                        (t.diff_mod_bg, Some(t.diff_mod_gutter), mod_word_bg)
                    }
                    Some(SbsChangeKind::Deleted) => {
                        (t.diff_del_bg, Some(t.diff_del_gutter), del_word_bg)
                    }
                    Some(SbsChangeKind::Inserted) => (t.diff_hunk_bg, None, del_word_bg),
                    None => (t.editor_bg, None, del_word_bg),
                };
                let (r_bg, r_bar, r_word_bg) = match change_kind {
                    Some(SbsChangeKind::Modified) => {
                        (t.diff_mod_bg, Some(t.diff_mod_gutter), mod_word_bg)
                    }
                    Some(SbsChangeKind::Inserted) => {
                        (t.diff_add_bg, Some(t.diff_add_gutter), add_word_bg)
                    }
                    Some(SbsChangeKind::Deleted) => (t.diff_hunk_bg, None, add_word_bg),
                    None => (t.editor_bg, None, add_word_bg),
                };

                let l_num = row
                    .left_line_no
                    .map(|n| format!("{n:>3}"))
                    .unwrap_or_default();
                let r_num = row
                    .right_line_no
                    .map(|n| format!("{n:>3}"))
                    .unwrap_or_default();
                let l_syn = resolve_line_syntax(cache, false, row.left_line_no, Theme::global(cx));
                let r_syn = resolve_line_syntax(cache, true, row.right_line_no, Theme::global(cx));

                left_rows.push(
                    div()
                        .w_full()
                        .h(px(DIFF_LINE_HEIGHT_PX))
                        .flex()
                        .items_center()
                        .bg(rgb(l_bg))
                        .overflow_hidden()
                        .child(
                            div()
                                .w(px(37.0))
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .pr(px(6.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(l_num),
                                )
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h_full()
                                        .when_some(l_bar, |el, col| el.bg(rgb(col))),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(px(8.0))
                                .pr(px(6.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line(
                                    &row.left_text,
                                    &l_syn,
                                    &l_words,
                                    l_word_bg,
                                )),
                        ),
                );

                right_rows.push(
                    div()
                        .w_full()
                        .h(px(DIFF_LINE_HEIGHT_PX))
                        .flex()
                        .items_center()
                        .bg(rgb(r_bg))
                        .overflow_hidden()
                        .child(
                            div()
                                .w(px(37.0))
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .pr(px(6.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(r_num),
                                )
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h_full()
                                        .when_some(r_bar, |el, col| el.bg(rgb(col))),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pl(px(8.0))
                                .pr(px(6.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line(
                                    &row.right_text,
                                    &r_syn,
                                    &r_words,
                                    r_word_bg,
                                )),
                        ),
                );
            }

            // Inline JetBrains divider action triggers (`»` Stage/Unstage & `×` Revert) for WorkingFile diffs
            let divider_actions = working_info.as_ref().map(|(file_path, scope)| {
                let is_staged = *scope == DiffStagedScope::Staged;
                let fp_stage = file_path.clone();
                let fp_revert = file_path.clone();
                let hk_stage = hunk.clone();
                let hk_revert = hunk.clone();
                div()
                    .absolute()
                    .top(px(first_change_y + 1.0))
                    .left(px(1.0))
                    .right(px(1.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(1.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("sbs-stage-hunk-{hunk_idx}")))
                            .w(px(14.0))
                            .h(px(16.0))
                            .rounded(px(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(t.text_bright))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if is_staged {
                                    this.action_unstage_hunk(
                                        fp_stage.clone(),
                                        hk_stage.clone(),
                                        cx,
                                    );
                                } else {
                                    this.action_stage_hunk(fp_stage.clone(), hk_stage.clone(), cx);
                                }
                            }))
                            .child(if is_staged { "«" } else { "»" }),
                    )
                    .when(!is_staged, |row| {
                        row.child(
                            div()
                                .id(SharedString::from(format!("sbs-revert-hunk-{hunk_idx}")))
                                .w(px(14.0))
                                .h(px(16.0))
                                .rounded(px(3.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.0))
                                .text_color(rgb(t.text_muted))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.danger)).text_color(rgb(t.danger_fg)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_revert_hunk(
                                        fp_revert.clone(),
                                        hk_revert.clone(),
                                        cx,
                                    );
                                }))
                                .child("×"),
                        )
                    })
            });

            sections.push(
                div()
                    .w_full()
                    .h(px(hunk_height))
                    .flex()
                    .font_family(p.mono_font.clone())
                    .text_size(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(left_rows),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(DIFF_DIVIDER_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_x_1()
                            .border_color(rgb(t.diff_gutter_border))
                            .child(render_sbs_bezier_divider(bands))
                            .when_some(divider_actions, |el, acts| el.child(acts)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(right_rows),
                    )
                    .into_any_element(),
            );
        }

        div().w_full().flex().flex_col().children(sections)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        author_monogram, build_diff_syntax_cache, compose_line_highlights, compute_diff_stats,
        compute_sbs_divider_bands,
    };
    use gpui_kit::{HighlightStyle, Hsla, rgb};
    use graft_diff_engine::{DiffHunk, DiffLineKind, InlineSpan, build_side_by_side_rows};
    use graft_syntax::LanguageId;
    use graft_theme_intui::IntUiMode;
    use graft_ui_shell::components::IntUiPalette;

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
        let captures: Vec<&str> = cache.new_lines[0].iter().map(|(_, cap)| *cap).collect();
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
    }
}
