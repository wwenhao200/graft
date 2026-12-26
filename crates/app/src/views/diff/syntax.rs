// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Syntax highlighting, word-diff highlight composition, whitespace visualization, and blame gutter helpers.

use gpui_kit::component::theme::Theme;
use gpui_kit::*;
use graft_diff_engine::InlineSpan;
use graft_syntax::{LanguageId, should_highlight};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

pub(crate) type LineCaptures = Vec<(Range<usize>, &'static str)>;

/// Cached per-line capture spans for the active diff view (immediately dropped on file switch).
#[derive(Debug, Clone, Default)]
pub(crate) struct DiffSyntaxCache {
    pub old_lines: Vec<LineCaptures>,
    pub new_lines: Vec<LineCaptures>,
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

pub(super) fn resolve_line_syntax(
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

/// Estimate whether a Unicode scalar renders double-width in a monospace code font (CJK / fullwidth).
fn is_wide_monospace_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFF
    )
}

/// Convert a horizontal pixel offset relative to the start of a monospace code line
/// into the nearest valid UTF-8 byte boundary in `text`.
pub(crate) fn byte_index_from_x(text: &str, rel_x: f32, char_w: f32) -> usize {
    if rel_x <= 0.0 || text.is_empty() || char_w <= 0.0 {
        return 0;
    }
    let mut acc = 0.0_f32;
    for (idx, ch) in text.char_indices() {
        let w = if ch == '\t' {
            char_w * 4.0
        } else if is_wide_monospace_char(ch) {
            char_w * 2.0
        } else {
            char_w
        };
        if rel_x < acc + w * 0.5 {
            return idx;
        }
        acc += w;
    }
    text.len()
}

/// Find the UTF-8 byte range of the word/token around `byte_idx` for double-click selection.
pub(crate) fn word_byte_range_at(text: &str, byte_idx: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let clamped = byte_idx.min(text.len());
    let mut chars: Vec<(usize, char)> = text.char_indices().collect();
    if chars.is_empty() {
        return 0..0;
    }
    let pos = match chars.binary_search_by_key(&clamped, |(i, _)| *i) {
        Ok(idx) => idx.min(chars.len() - 1),
        Err(idx) => idx.saturating_sub(1).min(chars.len() - 1),
    };
    let classify = |c: char| -> u8 {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            3
        }
    };
    let kind = classify(chars[pos].1);
    let mut start_i = pos;
    while start_i > 0 && classify(chars[start_i - 1].1) == kind {
        start_i -= 1;
    }
    let mut end_i = pos;
    while end_i + 1 < chars.len() && classify(chars[end_i + 1].1) == kind {
        end_i += 1;
    }
    let start_byte = chars[start_i].0;
    let end_byte = if end_i + 1 < chars.len() {
        chars[end_i + 1].0
    } else {
        text.len()
    };
    let _ = &mut chars;
    start_byte..end_byte
}

pub(crate) fn styled_code_line_with_ws(
    text: &str,
    syntax: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
    show_whitespaces: bool,
) -> AnyElement {
    styled_code_line_with_selection(text, syntax, word_spans, word_bg, show_whitespaces, None)
}

/// Maximum number of shaped diff lines retained in `DiffShapedLineCache`.
const MAX_DIFF_SHAPED_LINES: usize = 2_048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiffFontContext {
    pub font_family: SharedString,
    pub font_size_bits: u32,
    pub scale_factor_bits: u32,
}

struct CachedDiffLine {
    shaped: std::rc::Rc<ShapedLine>,
    last_gen: u64,
}

/// Bounded per-row `ShapedLine` cache for non-wrapped Diff Renderer code lines.
#[derive(Default)]
pub(crate) struct DiffShapedLineCache {
    context: Option<DiffFontContext>,
    generation: u64,
    entries: std::collections::HashMap<u64, CachedDiffLine>,
}

impl DiffShapedLineCache {
    pub(crate) fn sync_context(&mut self, ctx: DiffFontContext) {
        if self.context.as_ref() != Some(&ctx) {
            self.entries.clear();
            self.context = Some(ctx);
        }
    }

    pub(crate) fn get_or_shape(
        &mut self,
        ctx: DiffFontContext,
        row_hash: u64,
        build: impl FnOnce() -> ShapedLine,
    ) -> std::rc::Rc<ShapedLine> {
        self.sync_context(ctx);
        self.generation = self.generation.wrapping_add(1);
        let cur_gen = self.generation;
        if let Some(entry) = self.entries.get_mut(&row_hash) {
            entry.last_gen = cur_gen;
            return std::rc::Rc::clone(&entry.shaped);
        }
        if self.entries.len() >= MAX_DIFF_SHAPED_LINES {
            let cutoff = cur_gen.saturating_sub((MAX_DIFF_SHAPED_LINES / 2) as u64);
            self.entries.retain(|_, v| v.last_gen >= cutoff);
            if self.entries.len() >= MAX_DIFF_SHAPED_LINES {
                self.entries.clear();
            }
        }
        let shaped = std::rc::Rc::new(build());
        self.entries.insert(
            row_hash,
            CachedDiffLine {
                shaped: std::rc::Rc::clone(&shaped),
                last_gen: cur_gen,
            },
        );
        shaped
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

thread_local! {
    static DIFF_SHAPED_LINE_CACHE: std::cell::RefCell<DiffShapedLineCache> =
        std::cell::RefCell::new(DiffShapedLineCache::default());
}

fn mix_hsla(h: &mut u64, c: Hsla) {
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    mix(h, &c.h.to_bits().to_le_bytes());
    mix(h, &c.s.to_bits().to_le_bytes());
    mix(h, &c.l.to_bits().to_le_bytes());
    mix(h, &c.a.to_bits().to_le_bytes());
}

/// Deterministic 64-bit FNV-1a hash of a diff code row's text, default color, and composed runs.
pub(crate) fn diff_row_hash(
    text: &str,
    runs: &[(Range<usize>, HighlightStyle)],
    default_fg: Hsla,
) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    mix(&mut h, &(text.len() as u64).to_le_bytes());
    mix(&mut h, text.as_bytes());
    mix_hsla(&mut h, default_fg);
    mix(&mut h, &(runs.len() as u64).to_le_bytes());
    for (range, style) in runs {
        mix(&mut h, &(range.start as u64).to_le_bytes());
        mix(&mut h, &(range.end as u64).to_le_bytes());
        if let Some(fg) = style.color {
            mix(&mut h, &[1]);
            mix_hsla(&mut h, fg);
        } else {
            mix(&mut h, &[0]);
        }
        if let Some(bg) = style.background_color {
            mix(&mut h, &[1]);
            mix_hsla(&mut h, bg);
        } else {
            mix(&mut h, &[0]);
        }
        let weight_bits = style.font_weight.map(|w| w.0.to_bits()).unwrap_or(0);
        mix(&mut h, &weight_bits.to_le_bytes());
        let italic_flag = u8::from(matches!(style.font_style, Some(FontStyle::Italic)));
        mix(&mut h, &[italic_flag]);
    }
    h
}

/// Convert sorted, non-overlapping `HighlightStyle` segments into contiguous GPUI `TextRun`s
/// spanning `0..text_len` for `window.text_system().shape_line`.
pub(crate) fn build_diff_text_runs(
    text_len: usize,
    highlights: &[(Range<usize>, HighlightStyle)],
    base_font: &Font,
    default_fg: Hsla,
) -> Vec<TextRun> {
    if text_len == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(highlights.len() * 2 + 1);
    let mut cursor = 0usize;
    for (range, style) in highlights {
        let start = range.start.min(text_len);
        let end = range.end.min(text_len);
        if end <= start || start < cursor {
            continue;
        }
        if start > cursor {
            out.push(TextRun {
                len: start - cursor,
                font: base_font.clone(),
                color: default_fg,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        let mut font = base_font.clone();
        if let Some(w) = style.font_weight {
            font.weight = w;
        }
        if let Some(fs) = style.font_style {
            font.style = fs;
        }
        out.push(TextRun {
            len: end - start,
            font,
            color: style.color.unwrap_or(default_fg),
            background_color: style.background_color,
            underline: style.underline,
            strikethrough: style.strikethrough,
        });
        cursor = end;
    }
    if cursor < text_len {
        out.push(TextRun {
            len: text_len - cursor,
            font: base_font.clone(),
            color: default_fg,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    out
}

/// Render a diff code line using the per-row `ShapedLine` cache when `!soft_wrap`,
/// falling back to `StyledText` when `soft_wrap` is enabled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cached_diff_code_line(
    text: &str,
    syntax: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
    show_whitespaces: bool,
    selection: Option<(Range<usize>, Hsla)>,
    soft_wrap: bool,
    p: &graft_ui_shell::components::IntUiPalette,
    default_fg_u32: u32,
    line_h: Pixels,
) -> AnyElement {
    if soft_wrap {
        return styled_code_line_with_selection(
            text,
            syntax,
            word_spans,
            word_bg,
            show_whitespaces,
            selection,
        );
    }

    let (display, runs) = if show_whitespaces && !text.is_empty() {
        let (vis, mapped_syn, mapped_words) =
            visualize_whitespace_with_ranges(text, syntax, word_spans);
        let mut runs = compose_line_highlights(vis.len(), &mapped_syn, &mapped_words, word_bg);
        if let Some((sel_range, sel_bg)) = selection {
            let mut byte_map = vec![0usize; text.len() + 1];
            let mut out_len = 0usize;
            for (idx, ch) in text.char_indices() {
                byte_map[idx] = out_len;
                out_len += match ch {
                    ' ' => '·'.len_utf8(),
                    '\t' => "→   ".len(),
                    other => other.len_utf8(),
                };
                let next = idx + ch.len_utf8();
                for slot in &mut byte_map[idx + 1..next] {
                    *slot = out_len;
                }
            }
            byte_map[text.len()] = out_len;
            let s = byte_map[sel_range.start.min(text.len())];
            let e = byte_map[sel_range.end.min(text.len())];
            if e > s {
                runs = combine_highlights(
                    runs,
                    std::iter::once((
                        s..e,
                        HighlightStyle {
                            background_color: Some(sel_bg),
                            ..Default::default()
                        },
                    )),
                )
                .collect();
            }
        }
        (vis, runs)
    } else {
        let display = if text.is_empty() {
            " ".to_string()
        } else {
            text.to_string()
        };
        let mut runs = compose_line_highlights(display.len(), syntax, word_spans, word_bg);
        if let Some((sel_range, sel_bg)) = selection {
            let s = sel_range.start.min(display.len());
            let e = sel_range.end.min(display.len());
            if e > s {
                runs = combine_highlights(
                    runs,
                    std::iter::once((
                        s..e,
                        HighlightStyle {
                            background_color: Some(sel_bg),
                            ..Default::default()
                        },
                    )),
                )
                .collect();
            }
        }
        (display, runs)
    };

    let default_fg: Hsla = rgb(default_fg_u32).into();
    let row_hash = diff_row_hash(&display, &runs, default_fg);
    let font_family = p.mono_font.clone();
    let font_size = p.code_font(12.0);
    let base_font = Font {
        family: font_family.clone(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };

    canvas(
        move |_bounds, window, _cx| {
            let ctx = DiffFontContext {
                font_family: font_family.clone(),
                font_size_bits: f32::from(font_size).to_bits(),
                scale_factor_bits: window.scale_factor().to_bits(),
            };
            DIFF_SHAPED_LINE_CACHE.with(|cell| {
                cell.borrow_mut().get_or_shape(ctx, row_hash, || {
                    let text_runs =
                        build_diff_text_runs(display.len(), &runs, &base_font, default_fg);
                    window.text_system().shape_line(
                        SharedString::from(display.clone()),
                        font_size,
                        &text_runs,
                        None,
                    )
                })
            })
        },
        move |bounds, shaped, window, cx| {
            let _ = shaped.paint(bounds.origin, line_h, TextAlign::Left, None, window, cx);
        },
    )
    .flex_1()
    .min_w_0()
    .h(line_h)
    .into_any_element()
}

pub(crate) fn styled_code_line_with_selection(
    text: &str,
    syntax: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
    show_whitespaces: bool,
    selection: Option<(Range<usize>, Hsla)>,
) -> AnyElement {
    if show_whitespaces && !text.is_empty() {
        let (vis, mapped_syn, mapped_words) =
            visualize_whitespace_with_ranges(text, syntax, word_spans);
        let mut runs = compose_line_highlights(vis.len(), &mapped_syn, &mapped_words, word_bg);
        if let Some((sel_range, sel_bg)) = selection {
            let mut byte_map = vec![0usize; text.len() + 1];
            let mut out_len = 0usize;
            for (idx, ch) in text.char_indices() {
                byte_map[idx] = out_len;
                out_len += match ch {
                    ' ' => '·'.len_utf8(),
                    '\t' => "→   ".len(),
                    other => other.len_utf8(),
                };
                let next = idx + ch.len_utf8();
                for slot in &mut byte_map[idx + 1..next] {
                    *slot = out_len;
                }
            }
            byte_map[text.len()] = out_len;
            let s = byte_map[sel_range.start.min(text.len())];
            let e = byte_map[sel_range.end.min(text.len())];
            if e > s {
                runs = combine_highlights(
                    runs,
                    std::iter::once((
                        s..e,
                        HighlightStyle {
                            background_color: Some(sel_bg),
                            ..Default::default()
                        },
                    )),
                )
                .collect();
            }
        }
        return if runs.is_empty() {
            div().child(vis).into_any_element()
        } else {
            StyledText::new(vis)
                .with_highlights(runs)
                .into_any_element()
        };
    }
    let display = if text.is_empty() { " " } else { text };
    let mut runs = compose_line_highlights(display.len(), syntax, word_spans, word_bg);
    if let Some((sel_range, sel_bg)) = selection {
        let s = sel_range.start.min(display.len());
        let e = sel_range.end.min(display.len());
        if e > s {
            runs = combine_highlights(
                runs,
                std::iter::once((
                    s..e,
                    HighlightStyle {
                        background_color: Some(sel_bg),
                        ..Default::default()
                    },
                )),
            )
            .collect();
        }
    }
    if runs.is_empty() {
        div().child(display.to_string()).into_any_element()
    } else {
        StyledText::new(display.to_string())
            .with_highlights(runs)
            .into_any_element()
    }
}

fn days_to_ymd(days: i64) -> (i64, u64, u64) {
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
    (year, m, d)
}

/// Format a real `git blame --porcelain` gutter label (`YYYY/MM/DD  Author`).
pub(super) fn format_blame_gutter(
    blame: &std::collections::HashMap<usize, graft_git_core::ops::BlameLine>,
    line_no: Option<usize>,
) -> String {
    let Some(ln) = line_no else {
        return String::new();
    };
    let Some(entry) = blame.get(&ln) else {
        return String::new();
    };
    let (year, m, d) = days_to_ymd(entry.timestamp.div_euclid(86_400));
    format!("{year:04}/{m:02}/{d:02}  {}", entry.author)
}

/// Format a blame timestamp as `YYYY/MM/DD HH:MM` for the IDEA-style blame hover tooltip.
pub(super) fn format_blame_datetime(timestamp: i64) -> String {
    let days = timestamp.div_euclid(86_400);
    let secs = timestamp.rem_euclid(86_400);
    let hour = secs / 3600;
    let min = (secs % 3600) / 60;
    let (year, m, d) = days_to_ymd(days);
    format!("{year:04}/{m:02}/{d:02} {hour:02}:{min:02}")
}

#[cfg(test)]
mod shaped_diff_cache_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn build_diff_text_runs_covers_full_line_without_gaps() {
        let base_font = Font {
            family: SharedString::from("JetBrains Mono"),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let default_fg: Hsla = rgb(0xDFE1E5).into();
        let kw_fg: Hsla = rgb(0xCF8E6D).into();
        let word_bg: Hsla = rgb(0x2D4B3E).into();
        let highlights = vec![
            (
                0..3,
                HighlightStyle {
                    color: Some(kw_fg),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            ),
            (
                8..12,
                HighlightStyle {
                    background_color: Some(word_bg),
                    ..Default::default()
                },
            ),
        ];
        let text = "let val = 42;";
        let runs = build_diff_text_runs(text.len(), &highlights, &base_font, default_fg);
        let total_len: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total_len, text.len());
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].color, kw_fg);
        assert_eq!(runs[0].font.weight, FontWeight::BOLD);
        assert_eq!(runs[1].len, 5);
        assert_eq!(runs[1].color, default_fg);
        assert_eq!(runs[2].background_color, Some(word_bg));
        assert_eq!(runs[3].len, 1);
    }

    #[core::prelude::v1::test]
    fn diff_row_hash_detects_text_and_highlight_changes() {
        let fg: Hsla = rgb(0xDFE1E5).into();
        let bg: Hsla = rgb(0x3574F0).into();
        let plain = diff_row_hash("fn main() {}", &[], fg);
        let same = diff_row_hash("fn main() {}", &[], fg);
        let edited = diff_row_hash("fn main() { 1 }", &[], fg);
        let selected = diff_row_hash(
            "fn main() {}",
            &[(
                0..2,
                HighlightStyle {
                    background_color: Some(bg),
                    ..Default::default()
                },
            )],
            fg,
        );
        assert_eq!(plain, same);
        assert_ne!(plain, edited);
        assert_ne!(plain, selected);
    }

    #[core::prelude::v1::test]
    fn diff_shaped_cache_invalidates_on_font_or_dpi_change() {
        let mut cache = DiffShapedLineCache::default();
        let ctx = DiffFontContext {
            font_family: SharedString::from("JetBrains Mono"),
            font_size_bits: 12.0_f32.to_bits(),
            scale_factor_bits: 1.0_f32.to_bits(),
        };
        cache.sync_context(ctx.clone());
        assert_eq!(cache.len(), 0);
        let mut ctx2 = ctx;
        ctx2.font_size_bits = 14.0_f32.to_bits();
        cache.sync_context(ctx2);
        assert_eq!(cache.len(), 0);
    }
}
