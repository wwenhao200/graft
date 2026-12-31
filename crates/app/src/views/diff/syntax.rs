// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Syntax highlighting, word-diff highlight composition, whitespace visualization, and blame gutter helpers.

use gpui_kit::base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory,
};
use gpui_kit::component::Rope;
use gpui_kit::component::theme::Theme;
use gpui_kit::*;
use graft_diff_engine::InlineSpan;
use graft_syntax::{
    CompactToken, HighlightedLines, IncrementalHighlighter, KIND_COUNT, LanguageId,
    MAX_HIGHLIGHT_FILE_BYTES, highlight_lines, token_kind_capture_name,
};
use std::ops::Range;
use std::rc::Rc;

/// Cached flat-buffer per-line syntax tokens for the active diff view
/// (immediately dropped on file switch).
#[derive(Debug, Clone, Default)]
pub(crate) struct DiffSyntaxCache {
    pub old_lines: HighlightedLines,
    pub new_lines: HighlightedLines,
}

#[inline]
fn push_merged_style(
    out: &mut Vec<(Range<usize>, HighlightStyle)>,
    range: Range<usize>,
    style: HighlightStyle,
) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.0.end == range.start
        && last.1 == style
    {
        last.0.end = range.end;
        return;
    }
    out.push((range, style));
}

/// Ultra-low-memory `gpui-base` `InputHighlighter` backed by `graft_syntax::IncrementalHighlighter`
/// (`limn-hl`, zero AST, sparse checkpoints every 64 lines).
pub(crate) struct LimnInputHighlighter {
    lang_name: SharedString,
    inner: IncrementalHighlighter,
}

impl LimnInputHighlighter {
    pub(crate) fn new(lang: LanguageId) -> Self {
        Self {
            lang_name: SharedString::from(lang.gpui_language_name().unwrap_or("text")),
            inner: IncrementalHighlighter::new(lang),
        }
    }

    fn update_from_rope(&mut self, edit_start: Option<usize>, text: &Rope) {
        let len = text.len();
        if len == 0 || len > MAX_HIGHLIGHT_FILE_BYTES {
            self.inner.clear();
            return;
        }
        let src = text.to_string();
        self.inner.update(&src, edit_start);
    }

    pub(crate) fn styles_for_range(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        if range.is_empty() {
            return Vec::new();
        }
        let mut kind_styles: [Option<Option<HighlightStyle>>; KIND_COUNT] = [None; KIND_COUNT];
        let mut out = Vec::new();
        let mut cursor = range.start;

        self.inner.emit_range(range, |tok_range, kind| {
            let start = tok_range.start.max(cursor).min(range.end);
            let end = tok_range.end.min(range.end);
            if end <= start {
                return;
            }
            let style = kind_styles[kind as usize]
                .get_or_insert_with(|| {
                    let name = token_kind_capture_name(kind);
                    (!name.is_empty()).then(|| resolver.style(name)).flatten()
                })
                .unwrap_or_default();
            if start > cursor {
                push_merged_style(&mut out, cursor..start, HighlightStyle::default());
            }
            push_merged_style(&mut out, start..end, style);
            cursor = end;
        });

        if cursor < range.end {
            push_merged_style(&mut out, cursor..range.end, HighlightStyle::default());
        }
        out
    }
}

impl InputHighlighter for LimnInputHighlighter {
    fn language(&self) -> SharedString {
        self.lang_name.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        self.update_from_rope(edit.map(|e| e.start_byte), text);
    }

    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        let Some((_, final_text)) = edits.last() else {
            return;
        };
        let min_start = edits.iter().map(|(e, _)| e.start_byte).min();
        self.update_from_rope(min_start, final_text);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.styles_for_range(range, resolver)
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// Factory installing [`LimnInputHighlighter`] on `EditorState` instances so editors never
/// allocate tree-sitter grammars or ASTs.
pub(crate) fn limn_highlighter_factory() -> InputHighlighterFactory {
    Rc::new(|lang_name: &str| {
        let lang = LanguageId::from_name(lang_name);
        if lang == LanguageId::PlainText {
            return None;
        }
        Some(Box::new(LimnInputHighlighter::new(lang)))
    })
}

pub(crate) fn highlight_text_lines(text: &str, lang: LanguageId) -> HighlightedLines {
    highlight_lines(text, lang)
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
    tokens: &[CompactToken],
    theme: &Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut kind_styles: [Option<Option<HighlightStyle>>; KIND_COUNT] = [None; KIND_COUNT];
    let mut out = Vec::with_capacity(tokens.len());
    for tok in tokens {
        let style = *kind_styles[tok.kind as usize].get_or_insert_with(|| {
            let name = token_kind_capture_name(tok.kind);
            (!name.is_empty())
                .then(|| theme.highlight_theme.style(name))
                .flatten()
        });
        if let Some(st) = style {
            out.push((tok.byte_range(), st));
        }
    }
    out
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
    resolve_captures_style(lines.line(ln.saturating_sub(1)), theme)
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

/// Maximum number of shaped diff lines retained in `DiffShapedLineCache`
/// (covers ~8 full viewports while keeping DirectWrite/GPUI glyph retention lean).
const MAX_DIFF_SHAPED_LINES: usize = 384;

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

/// Release all retained `ShapedLine` entries from the thread-local diff shaping cache
/// (called when closing all diff tabs, switching repositories, or closing a project window).
pub(crate) fn clear_diff_shaped_line_cache() {
    DIFF_SHAPED_LINE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.entries.clear();
        cache.entries.shrink_to_fit();
    });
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
/// Clip any diff display line longer than `DEFAULT_LINE_DISPLAY_CHARS` (4,096 chars) without
/// mutating the underlying raw hunk text used for patch staging/reverting.
pub(crate) fn clip_diff_display_line(text: &str) -> std::borrow::Cow<'_, str> {
    match graft_diff_engine::truncate_display_line(
        text,
        graft_diff_engine::DEFAULT_LINE_DISPLAY_CHARS,
    ) {
        Some((prefix, omitted)) => {
            std::borrow::Cow::Owned(format!("{prefix} … (+{omitted} chars)"))
        }
        None => std::borrow::Cow::Borrowed(text),
    }
}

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
    let clipped = clip_diff_display_line(text);
    let text = clipped.as_ref();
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
        |_, _, _| (),
        move |bounds, (), window, cx| {
            // Skip shaping and cache churn for rows strictly outside the active clip rect.
            let mask = window.content_mask().bounds;
            if mask.size.height > px(0.0)
                && (bounds.bottom() < mask.top() || bounds.top() > mask.bottom())
            {
                return;
            }
            let ctx = DiffFontContext {
                font_family: font_family.clone(),
                font_size_bits: f32::from(font_size).to_bits(),
                scale_factor_bits: window.scale_factor().to_bits(),
            };
            let shaped = DIFF_SHAPED_LINE_CACHE.with(|cell| {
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
            });
            let _ =
                shaped.paint_background(bounds.origin, line_h, TextAlign::Left, None, window, cx);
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

    #[core::prelude::v1::test]
    fn highlights_rust_java_markdown_and_sql() {
        let rust_caps = highlight_text_lines("fn main() {\n    let x = 42;\n}\n", LanguageId::Rust);
        assert_eq!(rust_caps.len(), 3);
        assert!(
            rust_caps
                .line(0)
                .iter()
                .any(|tok| token_kind_capture_name(tok.kind).contains("keyword")),
            "expected Rust keyword capture, got {:?}",
            rust_caps.line(0)
        );

        let java_caps = highlight_text_lines(
            "public class Demo {\n    private int count = 1;\n}\n",
            LanguageId::Java,
        );
        assert_eq!(java_caps.len(), 3);
        assert!(
            java_caps
                .line(0)
                .iter()
                .any(|tok| token_kind_capture_name(tok.kind).contains("keyword")),
            "expected Java keyword capture, got {:?}",
            java_caps.line(0)
        );

        let md_caps =
            highlight_text_lines("# Heading\n\nSome `inline` code\n", LanguageId::Markdown);
        assert_eq!(md_caps.len(), 3);
        assert!(
            !md_caps.line(0).is_empty(),
            "expected Markdown heading captures, got {:?}",
            md_caps.line(0)
        );

        let sql_caps = highlight_text_lines(
            "SELECT id, name FROM users WHERE active = 1;\n",
            LanguageId::Sql,
        );
        assert_eq!(sql_caps.len(), 1);
        assert!(
            !sql_caps.line(0).is_empty(),
            "expected SQL captures, got {:?}",
            sql_caps.line(0)
        );
    }

    #[core::prelude::v1::test]
    fn handles_multibyte_utf8_and_crlf_line_splitting() {
        let src = "let msg = \"你好世界\";\r\nlet n = 42;\r\n";
        let lines = ["let msg = \"你好世界\";", "let n = 42;"];
        let caps = highlight_text_lines(src, LanguageId::Rust);
        assert_eq!(caps.len(), 2);
        for (line_idx, line) in lines.iter().enumerate() {
            let line_caps = caps.line(line_idx);
            assert!(
                !line_caps.is_empty(),
                "expected captures on line {line_idx}"
            );
            for tok in line_caps {
                let range = tok.byte_range();
                assert!(
                    range.start < range.end && range.end <= line.len(),
                    "span {range:?} out of bounds for line {line_idx} (len {})",
                    line.len()
                );
                assert!(
                    line.is_char_boundary(range.start) && line.is_char_boundary(range.end),
                    "span {range:?} not on UTF-8 char boundary for line {line_idx}"
                );
            }
        }
    }

    #[core::prelude::v1::test]
    fn splits_multiline_tokens_across_lines() {
        let src = "/* line one\nline two\nline three */\nlet x = 1;\n";
        let caps = highlight_text_lines(src, LanguageId::Rust);
        assert_eq!(caps.len(), 4);
        for (idx, expected_len) in [
            (0, "/* line one".len()),
            (1, "line two".len()),
            (2, "line three */".len()),
        ] {
            assert!(
                caps.line(idx).iter().any(|tok| {
                    token_kind_capture_name(tok.kind).contains("comment")
                        && tok.byte_range().end <= expected_len
                }),
                "expected comment capture on line {idx}, got {:?}",
                caps.line(idx)
            );
        }
    }

    #[core::prelude::v1::test]
    fn skips_plain_text_empty_and_oversized_lines() {
        assert!(highlight_text_lines("", LanguageId::Rust).is_empty());
        assert!(highlight_text_lines("plain text line\n", LanguageId::PlainText).is_empty());
        let huge_line = "a".repeat(20_000);
        assert!(highlight_text_lines(&huge_line, LanguageId::Rust).is_empty());
    }

    struct StaticTestResolver;

    impl HighlightStyleResolver for StaticTestResolver {
        fn style(&self, name: &str) -> Option<HighlightStyle> {
            let color = match name {
                "keyword" => rgb(0xCF8E6D).into(),
                "string" => rgb(0x6AAB73).into(),
                "comment" => rgb(0x7A7E85).into(),
                "number" => rgb(0x2AACB8).into(),
                _ => return None,
            };
            Some(HighlightStyle {
                color: Some(color),
                ..Default::default()
            })
        }
    }

    #[core::prelude::v1::test]
    fn limn_input_highlighter_covers_requested_range_contiguously() {
        let src = "fn main() {\n    let msg = \"hi\"; // note\n}\n";
        let rope = Rope::from(src);
        let mut hl = LimnInputHighlighter::new(LanguageId::Rust);
        hl.update_from_rope(None, &rope);

        let range = 0..src.len();
        let runs = hl.styles_for_range(&range, &StaticTestResolver);
        assert!(!runs.is_empty());
        let mut cursor = range.start;
        let mut saw_colored = false;
        for (r, st) in &runs {
            assert_eq!(r.start, cursor, "expected contiguous runs, got {runs:?}");
            assert!(r.end > r.start);
            if st.color.is_some() {
                saw_colored = true;
            }
            cursor = r.end;
        }
        assert_eq!(cursor, range.end);
        assert!(saw_colored, "expected colored syntax runs in {runs:?}");

        let factory = limn_highlighter_factory();
        assert!(factory("rust").is_some());
        assert!(factory("text").is_none());
    }
}
