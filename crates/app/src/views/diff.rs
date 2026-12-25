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
use graft_git_core::pool::{ChangeKind, CommitFileChange};
use graft_i18n::translate;
use graft_syntax::{LanguageId, detect_language, should_highlight};
use graft_ui_shell::components::{
    IconSize, IntBadge, IntBannerKind, IntButton, IntButtonVariant, IntDropdown, IntDropdownOption,
    IntIconButton, IntListRow, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{
    CONTROL_GAP_PX, OVERLAY_RADIUS_PX, PANEL_HEADER_HEIGHT_PX, PANEL_PADDING_X_PX,
    PANEL_TOOLBAR_HEIGHT_PX, TOOLBAR_ICON_GAP_PX,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

const MAX_DIFF_LINES: usize = 350;
const DIFF_LINE_HEIGHT_PX: f32 = 20.0;
const DIFF_DIVIDER_WIDTH_PX: f32 = 20.0;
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

/// Clamp the Side-by-Side Diff left pane ratio to a safe `[0.18, 0.82]` range.
pub(crate) fn clamp_diff_split_ratio(ratio: f32) -> f32 {
    ratio.clamp(0.18, 0.82)
}

/// Apply proportional flex sizing (`flex_grow: ratio, flex_shrink: 1, flex_basis: 0`) to a div.
fn with_split_flex(mut el: Div, ratio: f32) -> Div {
    let style = el.style();
    style.flex_grow = Some(ratio);
    style.flex_shrink = Some(1.0);
    style.flex_basis = Some(px(0.0).into());
    el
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
    let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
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
        let y0 = (start as f32) * line_h;
        let y1 = (i as f32) * line_h;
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
    styled_code_line_with_ws(text, syntax, word_spans, word_bg, false)
}

/// Remap byte ranges when replacing `' '` with `'·'` and `'\t'` with `"→   "` for visible whitespace mode.
#[allow(clippy::type_complexity)]
pub(crate) fn visualize_whitespace_with_ranges(
    text: &str,
    syntax: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
) -> (String, Vec<(Range<usize>, HighlightStyle)>, Vec<InlineSpan>) {
    let mut byte_map = vec![0usize; text.len() + 1];
    let mut out = String::with_capacity(text.len() + 16);
    for (idx, ch) in text.char_indices() {
        byte_map[idx] = out.len();
        match ch {
            ' ' => out.push('·'),
            '\t' => out.push_str("→   "),
            other => out.push(other),
        }
        let next = idx + ch.len_utf8();
        for slot in &mut byte_map[idx + 1..next] {
            *slot = out.len();
        }
    }
    byte_map[text.len()] = out.len();

    let map_pos = |pos: usize| byte_map[pos.min(text.len())];
    let mapped_syn = syntax
        .iter()
        .filter_map(|(r, st)| {
            let s = map_pos(r.start);
            let e = map_pos(r.end);
            (s < e).then_some((s..e, *st))
        })
        .collect();
    let mapped_words = word_spans
        .iter()
        .filter_map(|sp| {
            let s = map_pos(sp.range.start);
            let e = map_pos(sp.range.end);
            (s < e).then_some(InlineSpan {
                range: s..e,
                changed: sp.changed,
            })
        })
        .collect();
    (out, mapped_syn, mapped_words)
}

pub(crate) fn styled_code_line_with_ws(
    text: &str,
    syntax: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
    show_whitespaces: bool,
) -> AnyElement {
    if show_whitespaces && !text.is_empty() {
        let (vis, mapped_syn, mapped_words) =
            visualize_whitespace_with_ranges(text, syntax, word_spans);
        let runs = compose_line_highlights(vis.len(), &mapped_syn, &mapped_words, word_bg);
        return if runs.is_empty() {
            div().child(vis).into_any_element()
        } else {
            StyledText::new(vis)
                .with_highlights(runs)
                .into_any_element()
        };
    }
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

/// Format a real `git blame --porcelain` gutter label (`YYYY/MM/DD  Author`).
fn format_blame_gutter(
    blame: &std::collections::HashMap<usize, graft_git_core::ops::BlameLine>,
    line_no: Option<usize>,
) -> String {
    let Some(ln) = line_no else {
        return String::new();
    };
    let Some(entry) = blame.get(&ln) else {
        return String::new();
    };
    let days = entry.timestamp.div_euclid(86_400);
    // Howard Hinnant civil_from_days (UTC YYYY/MM/DD)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}/{m:02}/{d:02}  {}", entry.author)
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
        self.render_diff_pane_inner(p, true, cx)
    }

    /// Pure Diff viewer (without the Commit Details header) for center editor tabs and detached windows.
    pub(crate) fn render_diff_only_pane(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_diff_pane_inner(p, false, cx)
    }

    /// IntelliJ IDEA right-dock Commit Inspector: toolbar + Changed Files tree (top)
    /// + draggable horizontal splitter + scrollable Commit Description without avatar (bottom).
    pub(crate) fn render_commit_details_only_pane(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = diff_pane_id_for(self.shell.git_log_placement);
        let pane_active = self.shell.active_pane == pane_id;

        let Some(details) = self.selected_commit_details.as_ref() else {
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
        let all_dir_keys = collect_commit_file_dir_keys(&details.files);
        let default_file_for_diff = self
            .selected_commit_file
            .clone()
            .or_else(|| details.files.first().map(|f| f.path.clone()));

        // Top IDEA toolbar: Show Diff | Rollback | History | View Options ... Expand All | Collapse All
        let oid_for_show_diff = commit_oid.clone();
        // View Options floating dropdown matching IntelliJ IDEA (Group By / Layout)
        let view_options_popup = self.commit_details_view_menu_open.then(|| {
            let group_dir = self.commit_files_group_by_dir;
            let group_mod = self.commit_files_group_by_module;
            let show_desc = self.commit_details_show_description;
            let show_preview = self.commit_details_show_diff_preview;

            div()
                .id("commit-view-options-popover")
                .on_click(|_, _, cx| cx.stop_propagation())
                .w(p.s(212.0))
                .py(p.s(5.0))
                .px(p.s(4.0))
                .rounded(p.s(OVERLAY_RADIUS_PX as f32))
                .bg(rgb(t.popover_surface))
                .border_1()
                .border_color(rgb(t.island_border))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(p.s(1.0))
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
                        this.commit_files_group_by_dir = !this.commit_files_group_by_dir;
                        this.commit_details_view_menu_open = false;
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
                        this.commit_files_group_by_module = !this.commit_files_group_by_module;
                        this.commit_details_view_menu_open = false;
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
                        this.commit_details_show_description =
                            !this.commit_details_show_description;
                        this.commit_details_view_menu_open = false;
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
                        this.commit_details_show_diff_preview =
                            !this.commit_details_show_diff_preview;
                        this.commit_details_view_menu_open = false;
                        cx.notify();
                    }),
                ))
        });

        let toolbar = div()
            .h(p.s(PANEL_TOOLBAR_HEIGHT_PX as f32))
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
                                    this.select_commit_file(
                                        oid_for_show_diff.clone(),
                                        path.clone(),
                                        cx,
                                    );
                                    this.open_commit_diff_tab(oid_for_show_diff.clone(), path, cx);
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-commit-revert-file", "icons/ui/rollback.svg", p)
                            .compact()
                            .disabled(self.selected_commit_file.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let (Some(oid), Some(path)) = (
                                    this.selected_commit_oid.clone(),
                                    this.selected_commit_file.clone(),
                                ) {
                                    this.action_revert_commit_file(oid, path, cx);
                                }
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-commit-file-history", "icons/ui/history.svg", p)
                            .compact()
                            .disabled(self.selected_commit_file.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(path) = this.selected_commit_file.clone() {
                                    this.set_commit_log_path_filter(Some(path.clone()), cx);
                                    this.active_center_tab = crate::workbench::CenterTab::GitLog;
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
                                .active(self.commit_details_view_menu_open)
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.commit_details_view_menu_open =
                                            !this.commit_details_view_menu_open;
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
                                this.collapsed_commit_file_dirs.clear();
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
                            this.collapsed_commit_file_dirs =
                                all_dir_keys.iter().cloned().collect();
                            cx.notify();
                        })),
                    ),
            );

        // Upper pane: Changed Files tree (grouped by Module or Directory) or flat list
        let files_pane = if self.commit_files_group_by_dir || self.commit_files_group_by_module {
            let tree = if self.commit_files_group_by_module {
                build_commit_file_module_tree(&details.files)
            } else {
                build_commit_file_tree(&details.files)
            };
            let mut rows = Vec::new();
            flatten_commit_file_tree(&tree, "", 0, &self.collapsed_commit_file_dirs, &mut rows);

            div()
                .id("commit-files-tree-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .p(p.s(4.0))
                .flex()
                .flex_col()
                .gap(p.s(1.0))
                .children(rows.into_iter().enumerate().map(|(idx, row)| match row {
                    CommitFileTreeRow::Dir {
                        key,
                        label,
                        file_count,
                        depth,
                        expanded,
                    } => {
                        let indent = p.s(6.0 + depth as f32 * 14.0);
                        div()
                            .id(SharedString::from(format!("commit-dir-{idx}")))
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
                                if !this.collapsed_commit_file_dirs.remove(&key) {
                                    this.collapsed_commit_file_dirs.insert(key.clone());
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
                            .into_any_element()
                    }
                    CommitFileTreeRow::File {
                        label,
                        change,
                        depth,
                    } => {
                        let indent = p.s(6.0 + depth as f32 * 14.0 + 16.0);
                        let selected =
                            self.selected_commit_file.as_deref() == Some(change.path.as_str());
                        let fpath = change.path.clone();
                        let oid_click = commit_oid.clone();
                        let col = commit_change_color(change.status, p);
                        let code = commit_change_code(change.status);
                        let sel_bg = if pane_active {
                            rgb(t.selected_active)
                        } else {
                            rgb(t.selected_inactive)
                        };
                        div()
                            .id(SharedString::from(format!("commit-file-tree-{idx}")))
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
                                this.select_commit_file(oid_click.clone(), fpath.clone(), cx);
                                this.open_commit_diff_tab(oid_click.clone(), fpath.clone(), cx);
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
                            .into_any_element()
                    }
                }))
                .overflow_scrollbar()
                .into_any_element()
        } else {
            div()
                .id("commit-files-flat-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .p(p.s(4.0))
                .flex()
                .flex_col()
                .gap(p.s(1.0))
                .children(details.files.iter().enumerate().map(|(idx, f)| {
                    let (fname, dir) = split_file_dir_name(&f.path);
                    let selected = self.selected_commit_file.as_deref() == Some(f.path.as_str());
                    let fpath = f.path.clone();
                    let oid_click = commit_oid.clone();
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
                            this.shell.set_active_pane(pane_id);
                            this.select_commit_file(oid_click.clone(), fpath.clone(), cx);
                            this.open_commit_diff_tab(oid_click.clone(), fpath.clone(), cx);
                        }));
                    if let Some(d) = dir {
                        row = row.secondary(d.to_string());
                    }
                    row
                }))
                .overflow_scrollbar()
                .into_any_element()
        };

        // Draggable horizontal splitter between Changed Files (top) and Commit Description (bottom)
        let dragging = self.commit_details_drag.is_some();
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
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_commit_details_drag(f32::from(ev.position.y), cx);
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
        let trailers_expanded = self.commit_trailers_expanded;
        let trailer_count = trailers.len();
        let copy_oid = details.oid.clone();
        let description_pane = div()
            .w_full()
            .h(p.s(self.commit_details_height_px))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("commit-details-desc-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(p.s(12.0))
                    .py(p.s(10.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(8.0))
                    // Subject (full wrap, bold)
                    .child(
                        div()
                            .w_full()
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
                                            this.commit_trailers_expanded =
                                                !this.commit_trailers_expanded;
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
                                                .text_size(p.font(11.5))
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
                                                    .text_size(p.font(11.5))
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
                                        .text_size(p.font(11.5))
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
                                    .text_size(p.font(11.5))
                                    .text_color(rgb(t.text_secondary))
                                    .child(details.author.clone()),
                            )
                            .child(div().text_color(rgb(t.text_muted)).child("·"))
                            .child(
                                div()
                                    .text_size(p.font(11.5))
                                    .text_color(rgb(t.text_muted))
                                    .child(format!(
                                        "{} {}",
                                        details.files.len(),
                                        translate("commit_log.details_files")
                                    )),
                            ),
                    )
                    .overflow_scrollbar(),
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
                this.commit_details_view_menu_open = false;
                cx.notify();
            }))
            .child(toolbar)
            .child(files_pane)
            .when(self.commit_details_show_description, |el| {
                el.child(splitter).child(description_pane)
            })
            .into_any_element()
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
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

        let commit_inspector = show_commit_inspector
            .then_some(self.selected_commit_details.as_ref())
            .flatten()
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
            DiffContent::LfsPointer => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(p.s(24.0))
                .text_size(p.font(13.0))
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
                                .when_some(file_dir, |el, dir| {
                                    el.child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .whitespace_nowrap()
                                            .child(dir),
                                    )
                                })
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
                                            this.diff_content = DiffContent::Empty;
                                            this.diff_source = DiffSource::None;
                                            this.diff_settings_menu_open = false;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                    })
                    .when_some(lang_badge, |el, lang| {
                        el.child(div().flex_shrink_0().child(IntBadge::neutral(lang, p)))
                    }),
            )
            .when_some(mm_scope_toggle, |el, (path, scope)| {
                let p_un = path.clone();
                let p_st = path;
                let scope_open = self.diff_scope_menu_open;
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
                                    this.diff_scope_menu_open = !this.diff_scope_menu_open;
                                    this.diff_highlight_menu_open = false;
                                    this.diff_settings_menu_open = false;
                                    cx.notify();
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
                                            this.diff_scope_menu_open = false;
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
                                            this.diff_scope_menu_open = false;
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
            });

        // IntelliJ Diff Action Toolbar (`30px`): ↑/↓ nav, Collapse Unchanged, Viewer mode, Whitespace, Highlight words, Settings gear.
        let diff_settings_popup = self.diff_settings_menu_open.then(|| {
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

            div()
                .id("diff-settings-popover-card")
                .w(p.s(264.0))
                .p(p.s(4.0))
                .rounded(p.s(OVERLAY_RADIUS_PX as f32))
                .bg(rgb(t.popover_surface))
                .border_1()
                .border_color(rgb(t.popup_border))
                .shadow(p.overlay_shadow())
                .flex()
                .flex_col()
                .gap(px(1.0))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    menu_row(
                        "diff-opt-blame",
                        translate("diff.settings.blame").into(),
                        Some(self.diff_show_blame),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_show_blame = !this.diff_show_blame;
                        this.diff_settings_menu_open = false;
                        this.load_diff_blame_if_needed(cx);
                        cx.notify();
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
                        this.diff_settings_menu_open = false;
                        this.open_diff_in_separate_window(cx);
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-all-files",
                        translate("diff.settings.all_files").into(),
                        Some(self.diff_all_files_mode),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_all_files_mode = !this.diff_all_files_mode;
                        this.diff_settings_menu_open = false;
                        cx.notify();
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
                        Some(self.diff_show_whitespaces),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_show_whitespaces = !this.diff_show_whitespaces;
                        this.diff_settings_menu_open = false;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-line-numbers",
                        translate("diff.settings.show_line_numbers").into(),
                        Some(self.diff_show_line_numbers),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_show_line_numbers = !this.diff_show_line_numbers;
                        this.diff_settings_menu_open = false;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-indent-guides",
                        translate("diff.settings.indent_guides").into(),
                        Some(self.diff_show_indent_guides),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_show_indent_guides = !this.diff_show_indent_guides;
                        this.diff_settings_menu_open = false;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-soft-wrap",
                        translate("diff.settings.soft_wrap").into(),
                        Some(self.diff_soft_wrap),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_soft_wrap = !this.diff_soft_wrap;
                        this.diff_settings_menu_open = false;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-highlighting",
                        translate("diff.settings.highlighting_level").into(),
                        Some(self.diff_show_syntax),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_show_syntax = !this.diff_show_syntax;
                        this.diff_settings_menu_open = false;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-breadcrumbs",
                        translate("diff.settings.breadcrumbs").into(),
                        Some(self.diff_show_breadcrumbs),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_show_breadcrumbs = !this.diff_show_breadcrumbs;
                        this.diff_settings_menu_open = false;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "diff-opt-align-changes",
                        translate("diff.settings.align_changes").into(),
                        Some(self.diff_align_changes),
                        None,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff_align_changes = !this.diff_align_changes;
                        this.diff_settings_menu_open = false;
                        cx.notify();
                    })),
                )
        });

        let diff_highlight_popup = self.diff_highlight_menu_open.then(|| {
            let current_mode = self.diff_highlight_mode;
            IntDropdown::menu_panel("diff-highlight-dropdown-menu", 176.0, p)
                .w(p.s(176.0))
                .on_click(|_, _, cx| cx.stop_propagation())
                .children(
                    crate::workbench::DiffHighlightMode::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(i, mode)| {
                            let opt = IntDropdownOption::new(
                                format!("opt-diff-hl-{i}"),
                                translate(mode.label_key()),
                                current_mode == mode,
                            );
                            IntDropdown::option_row(
                                &opt,
                                p,
                                cx.listener(move |this, _, _, cx| {
                                    this.diff_highlight_mode = mode;
                                    this.diff_highlight_menu_open = false;
                                    cx.notify();
                                }),
                            )
                        }),
                )
        });

        let diff_toolbar = has_file.then(|| {
            let viewer_label = if unified_active {
                translate("diff.unified")
            } else {
                translate("diff.side_by_side")
            };
            let ws_label = if ws_active {
                translate("diff.ignore_whitespaces")
            } else {
                translate("diff.do_not_ignore")
            };
            let sep = || {
                div()
                    .w(px(1.0))
                    .h(p.s(14.0))
                    .mx(p.s(2.0))
                    .bg(rgb(t.hairline_border))
                    .flex_shrink_0()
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
                            IntIconButton::new("btn-diff-prev-change", "icons/ui/chevron-up.svg", p)
                                .toolbar()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let count = match &this.diff_content {
                                        DiffContent::Hunks(h) => h.len(),
                                        _ => 0,
                                    };
                                    if count > 0 {
                                        this.diff_active_hunk_idx =
                                            if this.diff_active_hunk_idx == 0 {
                                                count - 1
                                            } else {
                                                this.diff_active_hunk_idx - 1
                                            };
                                        this.scroll_to_diff_hunk(this.diff_active_hunk_idx, &p_nav);
                                        this.status_message = format!(
                                            "Difference {} of {}",
                                            this.diff_active_hunk_idx + 1,
                                            count
                                        );
                                        cx.notify();
                                    }
                                }))
                        })
                        .child({
                            let p_nav = p.clone();
                            IntIconButton::new(
                                "btn-diff-next-change",
                                "icons/ui/chevron-down.svg",
                                p,
                            )
                            .toolbar()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let count = match &this.diff_content {
                                        DiffContent::Hunks(h) => h.len(),
                                        _ => 0,
                                    };
                                    if count > 0 {
                                        this.diff_active_hunk_idx =
                                            (this.diff_active_hunk_idx + 1) % count;
                                        this.scroll_to_diff_hunk(this.diff_active_hunk_idx, &p_nav);
                                        this.status_message = format!(
                                            "Difference {} of {}",
                                            this.diff_active_hunk_idx + 1,
                                            count
                                        );
                                        cx.notify();
                                    }
                                },
                            ))
                        })
                        .when_some(
                            match &self.diff_content {
                                DiffContent::Hunks(h) if !h.is_empty() => {
                                    Some((self.diff_active_hunk_idx.min(h.len() - 1) + 1, h.len()))
                                }
                                _ => None,
                            },
                            |el, (cur, total)| {
                                el.child(
                                    div()
                                        .px(p.s(4.0))
                                        .font_family(p.mono_font.clone())
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .whitespace_nowrap()
                                        .child(format!("{cur}/{total}")),
                                )
                            },
                        )
                        .child(sep())
                        .child(
                            IntIconButton::new(
                                "btn-diff-collapse-unchanged",
                                "icons/ui/collapse-all.svg",
                                p,
                            )
                            .toolbar()
                            .active(self.diff_collapse_unchanged)
                            .tooltip(translate("diff.collapse_unchanged"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_diff_collapse_unchanged(cx);
                            })),
                        )
                        .child(
                            IntDropdown::new("btn-diff-view-mode", viewer_label, p)
                                .toolbar()
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.diff_view_mode = match this.diff_view_mode {
                                        DiffViewMode::Unified => DiffViewMode::SideBySide,
                                        DiffViewMode::SideBySide => DiffViewMode::Unified,
                                    };
                                    cx.notify();
                                })),
                        )
                        .child(sep())
                        .child(
                            IntDropdown::new("btn-diff-ws-mode", ws_label, p)
                                .toolbar()
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.diff_options.ignore_whitespace =
                                        !this.diff_options.ignore_whitespace;
                                    this.recompute_diff();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .relative()
                                .child(
                                    IntDropdown::new(
                                        "btn-diff-highlight-mode",
                                        translate(self.diff_highlight_mode.label_key()),
                                        p,
                                    )
                                    .toolbar()
                                    .compact()
                                    .open(self.diff_highlight_menu_open)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.diff_highlight_menu_open =
                                                !this.diff_highlight_menu_open;
                                            this.diff_settings_menu_open = false;
                                            this.diff_scope_menu_open = false;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .when_some(diff_highlight_popup, |el, popup| {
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
                        )
                        .child(sep())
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
                                    .active(self.diff_settings_menu_open)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.diff_settings_menu_open =
                                                !this.diff_settings_menu_open;
                                            this.diff_highlight_menu_open = false;
                                            this.diff_scope_menu_open = false;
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
            .child(header_tab_bar)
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
                let left_ratio = clamp_diff_split_ratio(self.diff_split_ratio);
                let right_ratio = 1.0 - left_ratio;
                let dragging_split = self.diff_split_drag.is_some();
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
                    .child(
                        with_split_flex(div(), left_ratio)
                            .min_w_0()
                            .overflow_hidden()
                            .px(p.s(10.0))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .text_color(rgb(t.text_primary))
                            .child(p.icon("icons/ui/lock.svg", IconSize::Xs, t.text_muted))
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .whitespace_nowrap()
                                    .child(left_rev),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_color(rgb(t.text_muted))
                                    .child(file_title),
                            ),
                    )
                    .child(
                        div()
                            .id("sbs-diff-header-splitter")
                            .w(px(DIFF_DIVIDER_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_x_1()
                            .border_color(rgb(if dragging_split {
                                t.accent
                            } else {
                                t.diff_gutter_border
                            }))
                            .cursor_col_resize()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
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
                            )
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(p.font(10.0))
                            .text_color(rgb(if dragging_split {
                                t.accent
                            } else {
                                t.text_muted
                            }))
                            .child("⇄"),
                    )
                    .child(
                        with_split_flex(div(), right_ratio)
                            .min_w_0()
                            .overflow_hidden()
                            .px(p.s(10.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.s(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_primary))
                                    .child(p.icon("icons/ui/lock.svg", IconSize::Xs, t.text_muted))
                                    .child(
                                        div()
                                            .font_family(p.mono_font.clone())
                                            .whitespace_nowrap()
                                            .child(right_rev),
                                    ),
                            )
                            .when_some(stat_pills, |el, pills| el.child(pills)),
                    )
                    .when(!overview_markers.is_empty(), |el| {
                        el.child(
                            div()
                                .w(px(DIFF_OVERVIEW_WIDTH_PX))
                                .h_full()
                                .flex_shrink_0()
                                .bg(rgb(t.island_bg))
                                .border_l_1()
                                .border_color(rgb(t.diff_gutter_border)),
                        )
                    })
                    .into_any_element()
            }
        });

        let breadcrumb_bar = if self.diff_show_breadcrumbs {
            let path_opt = match &self.diff_source {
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
                                .text_size(p.font(11.5))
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

        let all_files_strip = if self.diff_all_files_mode {
            let active_path = match &self.diff_source {
                DiffSource::WorkingFile { path, .. } | DiffSource::CommitFile { path, .. } => {
                    Some(path.as_str())
                }
                DiffSource::None => None,
            };
            if let (Some(oid), Some(details)) = (
                self.selected_commit_oid.clone(),
                self.selected_commit_details.as_ref(),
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
                                let is_cur = active_path == Some(fpath.as_str());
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
                                    .text_size(p.font(11.5))
                                    .text_color(rgb(if is_cur {
                                        t.text_bright
                                    } else {
                                        t.text_secondary
                                    }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_commit_file(oid_c.clone(), fpath_c.clone(), cx);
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
                                    let is_cur = active_path == Some(fpath.as_str());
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
                                        .text_size(p.font(11.5))
                                        .text_color(rgb(if is_cur {
                                            t.text_bright
                                        } else {
                                            t.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, window, cx| {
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

        div()
            .id("diff-pane-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                this.diff_settings_menu_open = false;
                this.diff_highlight_menu_open = false;
                this.diff_scope_menu_open = false;
                cx.notify();
            }))
            .when_some(commit_inspector, |el, inspector| el.child(inspector))
            .child(header)
            .when_some(revision_bar, |el, bar| el.child(bar))
            .when_some(breadcrumb_bar, |el, bar| el.child(bar))
            .when_some(all_files_strip, |el, strip| el.child(strip))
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
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(
                                div()
                                    .id("diff-body-scroll")
                                    .size_full()
                                    .track_scroll(&self.diff_body_scroll_handle)
                                    .child(body)
                                    .overflow_y_scrollbar(),
                            )
                            .into_any_element()
                    })
                    .when(!overview_markers.is_empty(), |el| {
                        el.child(render_overview_stripe(overview_markers, p))
                    }),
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
                                        this.commit_details_show_diff_preview = false;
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
                                        "{} {}",
                                        details.files.len(),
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
                                this.select_commit_file(oid_click.clone(), fpath.clone(), cx);
                                this.open_commit_diff_tab(oid_click.clone(), fpath.clone(), cx);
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

    /// Sleek JetBrains Folded-Context Separator between hunks (replaces raw Git `@@ ... @@` banners).
    /// Scroll `diff-body-scroll` to the vertical offset of `hunk_idx` in the active diff view.
    pub(crate) fn scroll_to_diff_hunk(&self, hunk_idx: usize, p: &IntUiPalette) {
        let DiffContent::Hunks(hunks) = &self.diff_content else {
            return;
        };
        if hunks.is_empty() {
            return;
        }
        let target = hunk_idx.min(hunks.len() - 1);
        let line_h = f32::from(p.code_s(DIFF_LINE_HEIGHT_PX));
        let sep_h = f32::from(p.code_s(24.0));
        let is_working = matches!(self.diff_source, DiffSource::WorkingFile { .. });
        let is_sbs = self.diff_view_mode == DiffViewMode::SideBySide;
        let mut y = 0.0f32;
        let mut total_rows = 0usize;
        let mut prev_old_end = 1usize;

        for (i, hunk) in hunks.iter().enumerate() {
            if i == target || total_rows >= MAX_DIFF_LINES {
                break;
            }
            let skipped = hunk.old_start.saturating_sub(prev_old_end);
            if i > 0 || skipped > 0 || (!is_sbs && is_working) {
                y += sep_h;
            }
            prev_old_end = hunk.old_start + hunk.old_count;
            let row_count = if is_sbs {
                build_side_by_side_rows(hunk).len()
            } else {
                hunk.lines.len()
            };
            let take = row_count.min(MAX_DIFF_LINES.saturating_sub(total_rows));
            total_rows += take;
            y += (take as f32) * line_h;
        }
        self.diff_body_scroll_handle
            .set_offset(point(px(0.0), px(-y.max(0.0))));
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

        let is_active_hunk = self.diff_active_hunk_idx == hunk_idx;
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
                                        if this.diff_collapse_unchanged {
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
        let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = if self.diff_show_syntax {
            self.diff_syntax_cache.as_ref()
        } else {
            None
        };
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

                let hl_mode = self.diff_highlight_mode;
                let line_bg = if hl_mode == crate::workbench::DiffHighlightMode::None {
                    t.editor_bg
                } else {
                    bg
                };
                let effective_words: &[InlineSpan] =
                    if hl_mode == crate::workbench::DiffHighlightMode::Words {
                        &word_spans
                    } else {
                        &[]
                    };
                let show_ws = self.diff_show_whitespaces;
                let soft_wrap = self.diff_soft_wrap;

                // Official JetBrains Unified Diff: Dual Old|New line numbers + 3px vertical VCS bar + clean code margin
                rendered.push(
                    div()
                        .w_full()
                        .when(!soft_wrap, |d| d.h(px(line_h)))
                        .when(soft_wrap, |d| d.min_h(px(line_h)))
                        .flex()
                        .items_center()
                        .font_family(p.mono_font.clone())
                        .text_size(p.code_font(12.0))
                        .bg(rgb(line_bg))
                        .child(
                            div()
                                .w(p.code_s(61.0))
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .child(
                                    div()
                                        .w(p.code_s(29.0))
                                        .pr(p.code_s(4.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(p.code_font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(old_label),
                                )
                                .child(
                                    div()
                                        .w(p.code_s(29.0))
                                        .pr(p.code_s(5.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(p.code_font(11.0))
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
                                .min_w_0()
                                .pl(p.code_s(10.0))
                                .pr(p.code_s(16.0))
                                .when(!soft_wrap, |d| d.whitespace_nowrap())
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line_with_ws(
                                    text,
                                    &syntax_runs,
                                    effective_words,
                                    word_bg,
                                    show_ws,
                                )),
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
        let line_h = p.code_s_f32(DIFF_LINE_HEIGHT_PX);
        let mod_word_bg: Hsla = rgb(t.diff_mod_word_bg).into();
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = if self.diff_show_syntax {
            self.diff_syntax_cache.as_ref()
        } else {
            None
        };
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
            let hunk_height = (rows.len() as f32) * line_h;
            let first_change_y = bands.first().map(|b| b.left_y0).unwrap_or(0.0);

            let mut left_rows = Vec::with_capacity(rows.len());
            let mut right_rows = Vec::with_capacity(rows.len());

            for row in &rows {
                let hl_mode = self.diff_highlight_mode;
                let align_filler_bg = if self.diff_align_changes {
                    t.diff_hunk_bg
                } else {
                    t.editor_bg
                };
                let change_kind = classify_sbs_row(row);
                let (l_words, r_words) = if hl_mode == crate::workbench::DiffHighlightMode::Words
                    && change_kind == Some(SbsChangeKind::Modified)
                {
                    compute_inline_diff_spans(&row.left_text, &row.right_text)
                } else {
                    (Vec::new(), Vec::new())
                };
                let (raw_l_bg, l_bar, l_word_bg) = match change_kind {
                    Some(SbsChangeKind::Modified) => {
                        (t.diff_mod_bg, Some(t.diff_mod_gutter), mod_word_bg)
                    }
                    Some(SbsChangeKind::Deleted) => {
                        (t.diff_del_bg, Some(t.diff_del_gutter), del_word_bg)
                    }
                    Some(SbsChangeKind::Inserted) => (align_filler_bg, None, del_word_bg),
                    None => (t.editor_bg, None, del_word_bg),
                };
                let (raw_r_bg, r_bar, r_word_bg) = match change_kind {
                    Some(SbsChangeKind::Modified) => {
                        (t.diff_mod_bg, Some(t.diff_mod_gutter), mod_word_bg)
                    }
                    Some(SbsChangeKind::Inserted) => {
                        (t.diff_add_bg, Some(t.diff_add_gutter), add_word_bg)
                    }
                    Some(SbsChangeKind::Deleted) => (align_filler_bg, None, add_word_bg),
                    None => (t.editor_bg, None, add_word_bg),
                };
                let l_bg = if hl_mode == crate::workbench::DiffHighlightMode::None {
                    t.editor_bg
                } else {
                    raw_l_bg
                };
                let r_bg = if hl_mode == crate::workbench::DiffHighlightMode::None {
                    t.editor_bg
                } else {
                    raw_r_bg
                };
                let show_ws = self.diff_show_whitespaces;
                let soft_wrap = self.diff_soft_wrap;

                let l_num = if self.diff_show_line_numbers {
                    row.left_line_no
                        .map(|n| format!("{n:>3}"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let r_num = if self.diff_show_line_numbers {
                    row.right_line_no
                        .map(|n| format!("{n:>3}"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let l_syn = resolve_line_syntax(cache, false, row.left_line_no, Theme::global(cx));
                let r_syn = resolve_line_syntax(cache, true, row.right_line_no, Theme::global(cx));

                let l_blame_text = if self.diff_show_blame {
                    format_blame_gutter(&self.diff_blame_lines, row.left_line_no)
                } else {
                    String::new()
                };
                let r_blame_text = if self.diff_show_blame {
                    format_blame_gutter(&self.diff_blame_lines, row.right_line_no)
                } else {
                    String::new()
                };
                let blame_bg = |line_no: Option<usize>, is_changed: bool| -> u32 {
                    if is_changed {
                        t.blame_gutter_changed
                    } else {
                        t.blame_gutter_bands[line_no.unwrap_or(0) % t.blame_gutter_bands.len()]
                    }
                };
                let show_blame = self.diff_show_blame;
                let show_line_nums = self.diff_show_line_numbers;
                let l_changed = l_bar.is_some();
                let r_changed = r_bar.is_some();

                left_rows.push(
                    div()
                        .w_full()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(l_bg))
                        .child(
                            div()
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .when(show_line_nums, |el| {
                                    el.child(
                                        div()
                                            .w(p.code_s(34.0))
                                            .pr(p.code_s(6.0))
                                            .flex()
                                            .justify_end()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(l_num),
                                    )
                                })
                                .when(show_blame, |el| {
                                    let bg_hex = blame_bg(row.left_line_no, l_changed);
                                    el.child(
                                        div()
                                            .w(p.code_s(118.0))
                                            .h_full()
                                            .px(p.code_s(6.0))
                                            .bg(rgb(bg_hex))
                                            .border_l_1()
                                            .border_color(rgb(t.diff_gutter_border))
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(l_blame_text),
                                    )
                                })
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
                                .pl(p.code_s(8.0))
                                .pr(p.code_s(12.0))
                                .when(!soft_wrap, |d| d.whitespace_nowrap())
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line_with_ws(
                                    &row.left_text,
                                    &l_syn,
                                    &l_words,
                                    l_word_bg,
                                    show_ws,
                                )),
                        ),
                );

                right_rows.push(
                    div()
                        .w_full()
                        .h(px(line_h))
                        .flex()
                        .items_center()
                        .bg(rgb(r_bg))
                        .child(
                            div()
                                .h_full()
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .bg(rgb(t.diff_gutter_bg))
                                .when(show_blame, |el| {
                                    let bg_hex = blame_bg(row.right_line_no, r_changed);
                                    el.child(
                                        div()
                                            .w(p.code_s(118.0))
                                            .h_full()
                                            .px(p.code_s(6.0))
                                            .bg(rgb(bg_hex))
                                            .border_r_1()
                                            .border_color(rgb(t.diff_gutter_border))
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(r_blame_text),
                                    )
                                })
                                .when(show_line_nums, |el| {
                                    el.child(
                                        div()
                                            .w(p.code_s(34.0))
                                            .pr(p.code_s(6.0))
                                            .flex()
                                            .justify_end()
                                            .text_size(p.code_font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(r_num),
                                    )
                                })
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
                                .pl(p.code_s(8.0))
                                .pr(p.code_s(12.0))
                                .when(!soft_wrap, |d| d.whitespace_nowrap())
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line_with_ws(
                                    &row.right_text,
                                    &r_syn,
                                    &r_words,
                                    r_word_bg,
                                    show_ws,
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
                            .text_size(p.code_font(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(t.text_bright))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.accent)).text_color(rgb(t.accent_fg)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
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
                                .text_size(p.code_font(11.0))
                                .text_color(rgb(t.text_muted))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.danger)).text_color(rgb(t.danger_fg)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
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

            let left_ratio = clamp_diff_split_ratio(self.diff_split_ratio);
            let right_ratio = 1.0 - left_ratio;
            let dragging_split = self.diff_split_drag.is_some();
            sections.push(
                div()
                    .w_full()
                    .h(px(hunk_height))
                    .flex()
                    .font_family(p.mono_font.clone())
                    .text_size(p.code_font(12.0))
                    .child(
                        with_split_flex(div(), left_ratio)
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id(SharedString::from(format!("sbs-left-scroll-{hunk_idx}")))
                                    .size_full()
                                    .overflow_hidden()
                                    .child(div().w_full().flex().flex_col().children(left_rows)),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("sbs-diff-splitter-{hunk_idx}")))
                            .relative()
                            .w(px(DIFF_DIVIDER_WIDTH_PX))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_x_1()
                            .border_color(rgb(if dragging_split {
                                t.accent
                            } else {
                                t.diff_gutter_border
                            }))
                            .cursor_col_resize()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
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
                            )
                            .child(render_sbs_bezier_divider(bands))
                            .when_some(divider_actions, |el, acts| el.child(acts)),
                    )
                    .child(
                        with_split_flex(div(), right_ratio)
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id(SharedString::from(format!("sbs-right-scroll-{hunk_idx}")))
                                    .size_full()
                                    .overflow_hidden()
                                    .child(div().w_full().flex().flex_col().children(right_rows)),
                            ),
                    )
                    .into_any_element(),
            );
        }

        div().w_full().flex().flex_col().children(sections)
    }
}

#[derive(Default)]
struct CommitFileTreeNode<'a> {
    dirs: BTreeMap<String, CommitFileTreeNode<'a>>,
    files: Vec<(String, &'a CommitFileChange)>,
}

impl<'a> CommitFileTreeNode<'a> {
    fn insert(&mut self, change: &'a CommitFileChange) {
        let parts: Vec<&str> = change.path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return;
        }
        let mut cursor = self;
        for dir in &parts[..parts.len() - 1] {
            cursor = cursor.dirs.entry((*dir).to_string()).or_default();
        }
        cursor
            .files
            .push((parts[parts.len() - 1].to_string(), change));
    }

    fn total_files(&self) -> usize {
        self.files.len() + self.dirs.values().map(Self::total_files).sum::<usize>()
    }
}

enum CommitFileTreeRow<'a> {
    Dir {
        key: String,
        label: String,
        file_count: usize,
        depth: usize,
        expanded: bool,
    },
    File {
        label: String,
        change: &'a CommitFileChange,
        depth: usize,
    },
}

fn build_commit_file_tree<'a>(files: &'a [CommitFileChange]) -> CommitFileTreeNode<'a> {
    let mut root = CommitFileTreeNode::default();
    for change in files {
        root.insert(change);
    }
    root
}

/// Group changed commit files by workspace/Cargo module (`crates/<pkg>` -> `<pkg>`,
/// `packages/<pkg>` -> `<pkg>`, otherwise top-level directory or `<root>`).
fn build_commit_file_module_tree<'a>(files: &'a [CommitFileChange]) -> CommitFileTreeNode<'a> {
    let mut root = CommitFileTreeNode::default();
    for change in files {
        let normalized = change.path.replace('\\', "/");
        let parts: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
        let (module_name, rel_name) = match parts.as_slice() {
            ["crates" | "packages" | "apps" | "libs", pkg, rest @ ..] if !rest.is_empty() => {
                ((*pkg).to_string(), rest.join("/"))
            }
            [dir, rest @ ..] if !rest.is_empty() => ((*dir).to_string(), rest.join("/")),
            _ => ("<root>".to_string(), normalized),
        };
        let entry = root.dirs.entry(module_name).or_default();
        entry.files.push((rel_name, change));
    }
    root
}

fn flatten_commit_file_tree<'a>(
    node: &CommitFileTreeNode<'a>,
    prefix: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    out: &mut Vec<CommitFileTreeRow<'a>>,
) {
    for (dir_name, child) in &node.dirs {
        let key = if prefix.is_empty() {
            dir_name.clone()
        } else {
            format!("{prefix}/{dir_name}")
        };
        let expanded = !collapsed.contains(&key);
        out.push(CommitFileTreeRow::Dir {
            key: key.clone(),
            label: dir_name.clone(),
            file_count: child.total_files(),
            depth,
            expanded,
        });
        if expanded {
            flatten_commit_file_tree(child, &key, depth + 1, collapsed, out);
        }
    }

    let mut files: Vec<&(String, &'a CommitFileChange)> = node.files.iter().collect();
    files.sort_by(|(a, _), (b, _)| a.cmp(b));
    for (label, change) in files {
        out.push(CommitFileTreeRow::File {
            label: label.clone(),
            change,
            depth,
        });
    }
}

fn collect_commit_file_dir_keys(files: &[CommitFileChange]) -> Vec<String> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    for f in files {
        let parts: Vec<&str> = f.path.split('/').filter(|s| !s.is_empty()).collect();
        let mut acc = String::new();
        for dir in parts.iter().take(parts.len().saturating_sub(1)) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(dir);
            if seen.insert(acc.clone()) {
                keys.push(acc.clone());
            }
        }
    }
    keys
}

fn is_git_trailer_line(line: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "signed-off-by:",
        "co-authored-by:",
        "reviewed-by:",
        "acked-by:",
        "tested-by:",
        "reported-by:",
        "suggested-by:",
        "fixes:",
        "change-id:",
        "reviewed-on:",
    ];
    let lower = line.trim_start().to_ascii_lowercase();
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

/// Split a commit body into readable main prose and trailing Git trailers
/// (e.g. `Signed-off-by:`, `Co-authored-by:`) so long trailer walls can be folded cleanly.
pub(crate) fn split_commit_body_and_trailers(body: &str) -> (String, Vec<String>) {
    let raw_lines: Vec<&str> = body.lines().collect();
    let mut main_lines: Vec<&str> = Vec::new();
    let mut trailers: Vec<String> = Vec::new();
    let mut in_trailers = false;

    for line in raw_lines {
        let trimmed = line.trim();
        if is_git_trailer_line(trimmed) {
            in_trailers = true;
            trailers.push(trimmed.to_string());
        } else if in_trailers {
            if trimmed.is_empty() {
                continue;
            }
            // Continuation line of a wrapped trailer (e.g. `<email@domain.com>`).
            if let Some(last) = trailers.last_mut()
                && (trimmed.starts_with('<') || line.starts_with(' ') || line.starts_with('\t'))
            {
                last.push(' ');
                last.push_str(trimmed);
            } else {
                in_trailers = false;
                main_lines.push(line);
            }
        } else {
            main_lines.push(line);
        }
    }

    // Trim trailing blank lines and standalone separator lines (`----------`) above folded trailers.
    while let Some(last) = main_lines.last() {
        let t = last.trim();
        if t.is_empty() || (!trailers.is_empty() && t.len() >= 3 && t.chars().all(|c| c == '-')) {
            main_lines.pop();
        } else {
            break;
        }
    }

    let main_body = main_lines.join("\n").trim().to_string();
    (main_body, trailers)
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
        assert_eq!(dir_keys, vec!["src", "src/main", "docs"]);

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
                timestamp: 1_705_278_600,
            },
        );
        assert_eq!(
            super::format_blame_gutter(&blame, Some(1)),
            "2024/01/15  Ada"
        );
        assert_eq!(super::format_blame_gutter(&blame, None), "");
    }
}
