//! Pure-Rust, zero-GUI, low-memory GitHub Flavored Markdown (GFM) parser,
//! local incremental re-parser, and block-level Rich Diff aligner for Graft.

pub mod diff;
pub mod incremental;
pub mod parse;
pub mod shrink;

use std::ops::Range;

/// Maximum Markdown file size rendered as rich preview (aligned with `LARGE_FILE_THRESHOLD`).
pub const MAX_MARKDOWN_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
/// Maximum container nesting depth (quotes, lists, `<details>`); deeper nesting flattens safely.
pub const MAX_NESTING: usize = 100;
/// Block count threshold above which GPUI preview activates sliding-window cache shedding.
pub const SHED_BLOCKS: usize = 512;
/// Number of blocks before/after the visible viewport retained in derived caches when shedding.
pub const NEAR_BLOCKS: usize = 32;
/// Number of blocks before/after the visible viewport whose decoded `RenderImage` bitmaps stay resident.
pub const IMAGE_KEEP_MARGIN_BLOCKS: usize = 4;
/// Bounded DP cell cap for Rich Diff LCS alignment (falls back to O(N + M) beyond this).
pub const MAX_RICH_DIFF_LCS_CELLS: usize = 500_000;

/// Returns `true` when `path` has a standard Markdown file extension.
pub fn is_markdown_path(path: &str) -> bool {
    let Some((_, ext)) = path.rsplit_once('.') else {
        return false;
    };
    ext.eq_ignore_ascii_case("md")
        || ext.eq_ignore_ascii_case("markdown")
        || ext.eq_ignore_ascii_case("mdown")
        || ext.eq_ignore_ascii_case("mkd")
        || ext.eq_ignore_ascii_case("mkdn")
}

/// Bitflags for inline text styling within a [`StyledTextBlock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct InlineStyle(u8);

impl InlineStyle {
    pub const NONE: Self = Self(0);
    pub const BOLD: Self = Self(1 << 0);
    pub const ITALIC: Self = Self(1 << 1);
    pub const STRIKE: Self = Self(1 << 2);
    pub const CODE: Self = Self(1 << 3);

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn bits(self) -> u8 {
        self.0
    }
}

/// Sentinel indicating no link on an [`InlineSpan`].
const NO_LINK: u32 = u32::MAX;

/// A compact 12-byte styled byte range within [`StyledTextBlock::text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineSpan {
    pub start: u32,
    pub end: u32,
    pub link_raw: u32,
    pub style: InlineStyle,
}

impl InlineSpan {
    #[inline]
    pub fn new(range: Range<usize>, style: InlineStyle, link_idx: Option<u32>) -> Self {
        Self {
            start: range.start as u32,
            end: range.end as u32,
            link_raw: link_idx.unwrap_or(NO_LINK),
            style,
        }
    }

    #[inline]
    pub fn byte_range(&self) -> Range<usize> {
        (self.start as usize)..(self.end as usize)
    }

    #[inline]
    pub fn link_idx(&self) -> Option<u32> {
        (self.link_raw != NO_LINK).then_some(self.link_raw)
    }
}

/// Compact flat styled text run (zero `\u{FFFC}` placeholders).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StyledTextBlock {
    pub text: String,
    pub spans: Vec<InlineSpan>,
    /// Boxed only when links are present so link-free paragraphs pay 8 bytes instead of 24.
    pub links: Option<Box<Vec<String>>>,
}

impl StyledTextBlock {
    #[inline]
    pub fn links_slice(&self) -> &[String] {
        self.links.as_deref().map_or(&[], Vec::as_slice)
    }
}

/// Inline image (including linked badges like `[![CI](badge.svg)](https://...)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineImage {
    pub alt: String,
    pub url: String,
    pub link_url: Option<String>,
    pub is_remote: bool,
}

/// Segment inside [`InlineText::Mixed`], separating GPUI `StyledText` runs from inline images.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSegment {
    Text(StyledTextBlock),
    Image(Box<InlineImage>),
}

/// Borrowed view of an inline segment yielded by [`InlineText::visit_segments`].
pub enum InlineSegmentRef<'a> {
    Plain(&'a str),
    Styled(&'a StyledTextBlock),
    Image(&'a InlineImage),
}

/// Compact 24-byte rich inline content used by paragraphs, headings, table cells, and `<summary>`.
///
/// Avoids allocating `Vec<InlineSegment>` or `StyledTextBlock` on plain text and image-free blocks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum InlineText {
    #[default]
    Empty,
    Plain(String),
    Styled(Box<StyledTextBlock>),
    Mixed(Box<Vec<InlineSegment>>),
}

impl InlineText {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Plain(s) => s.is_empty(),
            Self::Styled(tb) => tb.text.is_empty(),
            Self::Mixed(segs) => segs.iter().all(|seg| match seg {
                InlineSegment::Text(tb) => tb.text.is_empty(),
                InlineSegment::Image(_) => false,
            }),
        }
    }

    pub fn visit_segments<'a>(&'a self, mut f: impl FnMut(InlineSegmentRef<'a>)) {
        match self {
            Self::Empty => {}
            Self::Plain(s) => {
                if !s.is_empty() {
                    f(InlineSegmentRef::Plain(s));
                }
            }
            Self::Styled(tb) => {
                if !tb.text.is_empty() {
                    f(InlineSegmentRef::Styled(tb));
                }
            }
            Self::Mixed(segs) => {
                for seg in segs.iter() {
                    match seg {
                        InlineSegment::Text(tb) if !tb.text.is_empty() => {
                            f(InlineSegmentRef::Styled(tb));
                        }
                        InlineSegment::Image(img) => f(InlineSegmentRef::Image(img)),
                        InlineSegment::Text(_) => {}
                    }
                }
            }
        }
    }

    /// Plain text extraction (for TOC titles, search, and "Copy Block Text").
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        self.push_plain_text(&mut out);
        out
    }

    pub fn push_plain_text(&self, out: &mut String) {
        self.visit_segments(|seg| match seg {
            InlineSegmentRef::Plain(s) => out.push_str(s),
            InlineSegmentRef::Styled(tb) => out.push_str(&tb.text),
            InlineSegmentRef::Image(img) => {
                if !img.alt.is_empty() {
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    out.push_str(&img.alt);
                }
            }
        });
    }

    pub fn collect_image_urls(&self, out: &mut Vec<String>) {
        if let Self::Mixed(segs) = self {
            for seg in segs.iter() {
                if let InlineSegment::Image(img) = seg
                    && !img.is_remote
                    && !img.url.is_empty()
                {
                    out.push(img.url.clone());
                }
            }
        }
    }
}

/// GitHub Alert admonition kinds (`> [!NOTE]`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }
}

/// Column alignment in a GFM table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableAlign {
    None,
    Left,
    Center,
    Right,
}

/// Boxed GFM table payload keeping [`MdBlock`] compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdTable {
    pub alignments: Vec<TableAlign>,
    pub header: Vec<InlineText>,
    pub rows: Vec<Vec<InlineText>>,
}

/// Boxed heading payload keeping [`MdBlock`] compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdHeading {
    pub level: u8,
    pub text: InlineText,
    pub slug: String,
}

/// Boxed code block payload keeping [`MdBlock`] compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdCode {
    pub lang: String,
    pub code: String,
}

/// Boxed `<details>` payload keeping [`MdBlock`] compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdDetails {
    pub summary: InlineText,
    pub blocks: Vec<MdBlock>,
}

/// Boxed footnote definition payload keeping [`MdBlock`] compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdFootnoteDef {
    pub label: String,
    pub blocks: Vec<MdBlock>,
}

/// One item inside an ordered, unordered, or task list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub checked: Option<bool>,
    /// Exact byte offset of `' '` / `'x'` / `'X'` inside `[ ]` / `[x]` in the source buffer.
    pub checkbox_byte_offset: Option<usize>,
    pub blocks: Vec<MdBlock>,
}

/// Compact top-level or nested Markdown block node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading(Box<MdHeading>),
    Paragraph(InlineText),
    Code(Box<MdCode>),
    Quote {
        alert: Option<AlertKind>,
        blocks: Vec<MdBlock>,
    },
    List {
        ordered_start: Option<u64>,
        items: Vec<ListItem>,
    },
    Table(Box<MdTable>),
    ThematicBreak,
    Details(Box<MdDetails>),
    FootnoteDef(Box<MdFootnoteDef>),
}

impl MdBlock {
    /// Extract readable plain text from this block (used for block-level `Ctrl+F` & Copy Block Text).
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        self.push_plain_text(&mut out);
        out
    }

    fn push_plain_text(&self, out: &mut String) {
        match self {
            Self::Heading(h) => h.text.push_plain_text(out),
            Self::Paragraph(text) => text.push_plain_text(out),
            Self::Code(c) => out.push_str(&c.code),
            Self::Quote { alert, blocks } => {
                if let Some(kind) = alert {
                    out.push_str(kind.label());
                    out.push('\n');
                }
                for (i, b) in blocks.iter().enumerate() {
                    if i > 0 {
                        out.push('\n');
                    }
                    b.push_plain_text(out);
                }
            }
            Self::List { items, .. } => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push('\n');
                    }
                    if let Some(checked) = item.checked {
                        out.push_str(if checked { "[x] " } else { "[ ] " });
                    }
                    for (j, b) in item.blocks.iter().enumerate() {
                        if j > 0 {
                            out.push('\n');
                        }
                        b.push_plain_text(out);
                    }
                }
            }
            Self::Table(tbl) => {
                for (i, cell) in tbl.header.iter().enumerate() {
                    if i > 0 {
                        out.push('\t');
                    }
                    cell.push_plain_text(out);
                }
                for row in &tbl.rows {
                    out.push('\n');
                    for (i, cell) in row.iter().enumerate() {
                        if i > 0 {
                            out.push('\t');
                        }
                        cell.push_plain_text(out);
                    }
                }
            }
            Self::ThematicBreak => out.push_str("---"),
            Self::Details(d) => {
                d.summary.push_plain_text(out);
                for b in &d.blocks {
                    out.push('\n');
                    b.push_plain_text(out);
                }
            }
            Self::FootnoteDef(fn_def) => {
                out.push('[');
                out.push('^');
                out.push_str(&fn_def.label);
                out.push_str("]: ");
                for (i, b) in fn_def.blocks.iter().enumerate() {
                    if i > 0 {
                        out.push('\n');
                    }
                    b.push_plain_text(out);
                }
            }
        }
    }

    /// Collect all relative (non-remote) image URLs referenced anywhere inside this block.
    pub fn collect_image_urls(&self, out: &mut Vec<String>) {
        match self {
            Self::Heading(h) => h.text.collect_image_urls(out),
            Self::Paragraph(text) => text.collect_image_urls(out),
            Self::Code(_) | Self::ThematicBreak => {}
            Self::Quote { blocks, .. } => {
                for b in blocks {
                    b.collect_image_urls(out);
                }
            }
            Self::FootnoteDef(fn_def) => {
                for b in &fn_def.blocks {
                    b.collect_image_urls(out);
                }
            }
            Self::List { items, .. } => {
                for item in items {
                    for b in &item.blocks {
                        b.collect_image_urls(out);
                    }
                }
            }
            Self::Table(tbl) => {
                for cell in &tbl.header {
                    cell.collect_image_urls(out);
                }
                for row in &tbl.rows {
                    for cell in row {
                        cell.collect_image_urls(out);
                    }
                }
            }
            Self::Details(d) => {
                d.summary.collect_image_urls(out);
                for b in &d.blocks {
                    b.collect_image_urls(out);
                }
            }
        }
    }
}

/// Entry in the extracted Table of Contents (`H1`..`H4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    pub level: u8,
    pub title: String,
    pub slug: String,
    pub block_idx: usize,
}

/// Parsed, compact Markdown document with per-block hashes, source offsets, and TOC.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkdownDoc {
    pub blocks: Vec<MdBlock>,
    /// 64-bit structural FNV-1a hash per top-level block (1:1 with `blocks`).
    pub hashes: Vec<u64>,
    /// 0-based starting source line per top-level block (monotonic).
    pub source_lines: Vec<usize>,
    /// Byte range in original Markdown source per top-level block.
    pub source_ranges: Vec<Range<usize>>,
    /// Extracted headings (`H1`..`H4`) for the collapsible TOC outline & `#anchor` jumps.
    pub toc: Vec<TocEntry>,
    pub source_len: usize,
    pub has_link_defs: bool,
}

/// Aligned block-level Rich Diff row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichDiffRow {
    Unchanged { old_idx: usize, new_idx: usize },
    Modified { old_idx: usize, new_idx: usize },
    Added { new_idx: usize },
    Removed { old_idx: usize },
}

/// Parse a Markdown document into a compact, recursively `shrink_to_fit()`'d [`MarkdownDoc`].
pub fn parse(source: &str) -> MarkdownDoc {
    parse::parse_markdown(source)
}

/// Align old and new [`MarkdownDoc`]s into block-level [`RichDiffRow`]s.
pub fn diff_markdown_docs(old: &MarkdownDoc, new: &MarkdownDoc) -> Vec<RichDiffRow> {
    diff::diff_markdown_docs(old, new)
}

/// Toggle a GFM task list checkbox byte (`' '` <-> `'x'`) at `byte_offset` in `source`,
/// preserving surrounding CRLF/LF line endings byte-for-byte.
pub fn toggle_checkbox_at(source: &str, byte_offset: usize) -> Option<String> {
    let bytes = source.as_bytes();
    if byte_offset == 0 || byte_offset + 1 >= bytes.len() {
        return None;
    }
    if bytes[byte_offset - 1] != b'[' || bytes[byte_offset + 1] != b']' {
        return None;
    }
    let replacement = match bytes[byte_offset] {
        b' ' => b'x',
        b'x' | b'X' => b' ',
        _ => return None,
    };
    let mut out = bytes.to_vec();
    out[byte_offset] = replacement;
    String::from_utf8(out).ok()
}
