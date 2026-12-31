//! Pure-Rust GFM parser built on `pulldown-cmark` (`default-features = false`).

use std::collections::HashMap;
use std::ops::Range;

use memchr::memchr_iter;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
};

use crate::{
    AlertKind, InlineImage, InlineSegment, InlineSpan, InlineStyle, InlineText, ListItem,
    MAX_NESTING, MarkdownDoc, MdBlock, MdCode, MdDetails, MdFootnoteDef, MdHeading, MdTable,
    StyledTextBlock, TableAlign, TocEntry,
};

/// Compute structural 64-bit FNV-1a hash for a block (independent of byte offsets).
pub(crate) fn hash_block(block: &MdBlock) -> u64 {
    let mut h = Fnv1a::new();
    hash_block_into(block, &mut h, 0);
    h.finish()
}

struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;

    #[inline]
    fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    #[inline]
    fn write_u8(&mut self, b: u8) {
        self.0 ^= b as u64;
        self.0 = self.0.wrapping_mul(Self::PRIME);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u8(b);
        }
    }

    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.write_bytes(&(v as u64).to_le_bytes());
    }

    #[inline]
    fn write_str(&mut self, s: &str) {
        self.write_usize(s.len());
        self.write_bytes(s.as_bytes());
    }

    #[inline]
    fn finish(self) -> u64 {
        self.0
    }
}

fn hash_styled_into(tb: &StyledTextBlock, h: &mut Fnv1a) {
    h.write_u8(1);
    h.write_str(&tb.text);
    h.write_usize(tb.spans.len());
    for sp in &tb.spans {
        h.write_usize(sp.start as usize);
        h.write_usize(sp.end as usize);
        h.write_u8(sp.style.bits());
        match sp.link_idx() {
            Some(idx) => {
                h.write_u8(1);
                h.write_usize(idx as usize);
            }
            None => h.write_u8(0),
        }
    }
    let links = tb.links_slice();
    h.write_usize(links.len());
    for link in links {
        h.write_str(link);
    }
}

fn hash_inline_into(inline: &InlineText, h: &mut Fnv1a) {
    match inline {
        InlineText::Empty => h.write_u8(0),
        InlineText::Plain(s) => {
            h.write_u8(1);
            h.write_str(s);
        }
        InlineText::Styled(tb) => {
            h.write_u8(2);
            hash_styled_into(tb, h);
        }
        InlineText::Mixed(segs) => {
            h.write_u8(3);
            h.write_usize(segs.len());
            for seg in segs.iter() {
                match seg {
                    InlineSegment::Text(tb) => hash_styled_into(tb, h),
                    InlineSegment::Image(img) => {
                        h.write_u8(2);
                        h.write_str(&img.alt);
                        h.write_str(&img.url);
                        match &img.link_url {
                            Some(u) => {
                                h.write_u8(1);
                                h.write_str(u);
                            }
                            None => h.write_u8(0),
                        }
                        h.write_u8(u8::from(img.is_remote));
                    }
                }
            }
        }
    }
}

fn hash_block_into(block: &MdBlock, h: &mut Fnv1a, depth: usize) {
    if depth > MAX_NESTING {
        h.write_u8(0xFF);
        return;
    }
    match block {
        MdBlock::Heading(hd) => {
            h.write_u8(1);
            h.write_u8(hd.level);
            hash_inline_into(&hd.text, h);
            h.write_str(&hd.slug);
        }
        MdBlock::Paragraph(text) => {
            h.write_u8(2);
            hash_inline_into(text, h);
        }
        MdBlock::Code(c) => {
            h.write_u8(3);
            h.write_str(&c.lang);
            h.write_str(&c.code);
        }
        MdBlock::Quote { alert, blocks } => {
            h.write_u8(4);
            h.write_u8(match alert {
                None => 0,
                Some(AlertKind::Note) => 1,
                Some(AlertKind::Tip) => 2,
                Some(AlertKind::Important) => 3,
                Some(AlertKind::Warning) => 4,
                Some(AlertKind::Caution) => 5,
            });
            h.write_usize(blocks.len());
            for b in blocks {
                hash_block_into(b, h, depth + 1);
            }
        }
        MdBlock::List {
            ordered_start,
            items,
        } => {
            h.write_u8(5);
            match ordered_start {
                Some(s) => {
                    h.write_u8(1);
                    h.write_bytes(&s.to_le_bytes());
                }
                None => h.write_u8(0),
            }
            h.write_usize(items.len());
            for item in items {
                h.write_u8(match item.checked {
                    None => 0,
                    Some(false) => 1,
                    Some(true) => 2,
                });
                h.write_usize(item.blocks.len());
                for b in &item.blocks {
                    hash_block_into(b, h, depth + 1);
                }
            }
        }
        MdBlock::Table(tbl) => {
            h.write_u8(6);
            h.write_usize(tbl.alignments.len());
            for a in &tbl.alignments {
                h.write_u8(match a {
                    TableAlign::None => 0,
                    TableAlign::Left => 1,
                    TableAlign::Center => 2,
                    TableAlign::Right => 3,
                });
            }
            h.write_usize(tbl.header.len());
            for cell in &tbl.header {
                hash_inline_into(cell, h);
            }
            h.write_usize(tbl.rows.len());
            for row in &tbl.rows {
                h.write_usize(row.len());
                for cell in row {
                    hash_inline_into(cell, h);
                }
            }
        }
        MdBlock::ThematicBreak => {
            h.write_u8(7);
        }
        MdBlock::Details(d) => {
            h.write_u8(8);
            hash_inline_into(&d.summary, h);
            h.write_usize(d.blocks.len());
            for b in &d.blocks {
                hash_block_into(b, h, depth + 1);
            }
        }
        MdBlock::FootnoteDef(fn_def) => {
            h.write_u8(9);
            h.write_str(&fn_def.label);
            h.write_usize(fn_def.blocks.len());
            for b in &fn_def.blocks {
                hash_block_into(b, h, depth + 1);
            }
        }
    }
}

/// Generate a GitHub-compatible heading anchor slug.
pub(crate) fn slugify_base(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    let mut prev_dash = false;
    for ch in text.trim().chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                slug.push(lc);
            }
            prev_dash = false;
        } else if (ch == ' ' || ch == '-' || ch == '_') && !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("section");
    }
    slug
}

/// Rebuild heading slugs and `toc` entries deterministically across a slice of top-level blocks.
pub(crate) fn rebuild_slugs_and_toc(blocks: &mut [MdBlock]) -> Vec<TocEntry> {
    let mut slug_counts: HashMap<String, usize> = HashMap::new();
    let mut toc = Vec::new();
    for (block_idx, block) in blocks.iter_mut().enumerate() {
        if let MdBlock::Heading(hd) = block {
            let title = hd.text.plain_text();
            let base = slugify_base(&title);
            let count = slug_counts.entry(base.clone()).or_insert(0);
            let unique = if *count == 0 {
                base
            } else {
                format!("{base}-{}", *count)
            };
            *count += 1;
            hd.slug = unique.clone();
            if hd.level <= 4 {
                toc.push(TocEntry {
                    level: hd.level,
                    title,
                    slug: unique,
                    block_idx,
                });
            }
        }
    }
    toc.shrink_to_fit();
    toc
}

/// Fast check for whether the Markdown source contains reference link definitions (`[id]: url`).
pub(crate) fn detect_link_defs(source: &str) -> bool {
    let mut in_fence = false;
    let mut fence_char = b'`';
    let mut fence_len = 0usize;
    for line in source.lines() {
        let trimmed = line.trim_start();
        let bytes = trimmed.as_bytes();
        if !in_fence {
            if bytes.len() >= 3 && (bytes[0] == b'`' || bytes[0] == b'~') {
                let c = bytes[0];
                let count = bytes.iter().take_while(|&&b| b == c).count();
                if count >= 3 {
                    in_fence = true;
                    fence_char = c;
                    fence_len = count;
                    continue;
                }
            }
        } else {
            let count = bytes.iter().take_while(|&&b| b == fence_char).count();
            if count >= fence_len && trimmed[count..].trim().is_empty() {
                in_fence = false;
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('[')
            && !rest.starts_with('^')
            && let Some(pos) = rest.find("]:")
            && pos > 0
            && !rest[..pos].contains('[')
        {
            return true;
        }
    }
    false
}

/// Pre-cap pathological lines with `> ` nesting beyond `MAX_NESTING` so `pulldown-cmark`
/// cannot stack-overflow or turn quadratic on inputs like `"> ".repeat(20_000)`.
/// Returns `None` on normal documents (zero allocation fast path).
fn clamp_excessive_blockquote_nesting(source: &str) -> Option<String> {
    let mut needs_clamp = false;
    for line in source.split('\n') {
        let mut count = 0usize;
        for b in line.bytes() {
            match b {
                b'>' => {
                    count += 1;
                    if count > MAX_NESTING {
                        needs_clamp = true;
                        break;
                    }
                }
                b' ' | b'\t' => {}
                _ => break,
            }
        }
        if needs_clamp {
            break;
        }
    }
    if !needs_clamp {
        return None;
    }

    let mut out = String::with_capacity(source.len().min(4 * 1024 * 1024));
    for (idx, line) in source.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let mut count = 0usize;
        let mut cut = 0usize;
        for (i, b) in line.bytes().enumerate() {
            match b {
                b'>' => {
                    count += 1;
                    cut = i + 1;
                }
                b' ' | b'\t' => {
                    cut = i + 1;
                }
                _ => break,
            }
        }
        if count > MAX_NESTING {
            for _ in 0..MAX_NESTING {
                out.push_str("> ");
            }
            out.push_str(&line[cut..]);
        } else {
            out.push_str(line);
        }
    }
    Some(out)
}

#[inline]
fn is_remote_url(url: &str) -> bool {
    let lower = url.trim_start();
    lower.len() >= 7
        && (lower[..7].eq_ignore_ascii_case("http://")
            || (lower.len() >= 8 && lower[..8].eq_ignore_ascii_case("https://"))
            || lower.starts_with("//")
            || (lower.len() >= 5 && lower[..5].eq_ignore_ascii_case("data:")))
}

#[derive(Default)]
struct InlineBuilder {
    segments: Vec<InlineSegment>,
    current_text: String,
    current_spans: Vec<InlineSpan>,
    current_links: Vec<String>,
    style_stack: Vec<InlineStyle>,
    link_stack: Vec<String>,
    in_image: Option<ActiveImage>,
}

struct ActiveImage {
    url: String,
    alt: String,
    link_url: Option<String>,
}

impl InlineBuilder {
    fn active_style(&self) -> InlineStyle {
        let mut s = InlineStyle::NONE;
        for &st in &self.style_stack {
            s = s.union(st);
        }
        s
    }

    fn push_style(&mut self, st: InlineStyle) {
        self.style_stack.push(st);
    }

    fn pop_style(&mut self) {
        self.style_stack.pop();
    }

    fn push_link(&mut self, url: String) {
        self.link_stack.push(url);
    }

    fn pop_link(&mut self) {
        self.link_stack.pop();
    }

    fn start_image(&mut self, url: String) {
        self.flush_text_segment();
        self.in_image = Some(ActiveImage {
            url,
            alt: String::new(),
            link_url: self.link_stack.last().cloned(),
        });
    }

    fn finish_image(&mut self) {
        if let Some(img) = self.in_image.take() {
            let is_remote = is_remote_url(&img.url);
            self.segments
                .push(InlineSegment::Image(Box::new(InlineImage {
                    alt: img.alt,
                    url: img.url,
                    link_url: img.link_url,
                    is_remote,
                })));
        }
    }

    fn push_text(&mut self, text: &str, extra_style: InlineStyle) {
        if let Some(img) = self.in_image.as_mut() {
            img.alt.push_str(text);
            return;
        }
        if text.is_empty() {
            return;
        }
        let style = self.active_style().union(extra_style);
        let link_idx = if let Some(url) = self.link_stack.last() {
            if let Some(pos) = self.current_links.iter().position(|u| u == url) {
                Some(pos as u32)
            } else {
                let idx = self.current_links.len() as u32;
                self.current_links.push(url.clone());
                Some(idx)
            }
        } else {
            None
        };
        let start = self.current_text.len();
        self.current_text.push_str(text);
        let end = self.current_text.len();

        if !style.is_empty() || link_idx.is_some() {
            if let Some(last) = self.current_spans.last_mut()
                && last.end as usize == start
                && last.style == style
                && last.link_idx() == link_idx
            {
                last.end = end as u32;
            } else {
                self.current_spans
                    .push(InlineSpan::new(start..end, style, link_idx));
            }
        }
    }

    fn flush_text_segment(&mut self) {
        if self.current_text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.current_text);
        let spans = std::mem::take(&mut self.current_spans);
        let links_vec = std::mem::take(&mut self.current_links);
        let links = if links_vec.is_empty() {
            None
        } else {
            Some(Box::new(links_vec))
        };
        self.segments
            .push(InlineSegment::Text(StyledTextBlock { text, spans, links }));
    }

    fn finish(mut self) -> InlineText {
        if self.in_image.is_some() {
            self.finish_image();
        }
        self.flush_text_segment();
        if self
            .segments
            .iter()
            .any(|s| matches!(s, InlineSegment::Image(_)))
        {
            let segs = std::mem::take(&mut self.segments);
            let len = segs.len();
            for (i, seg) in segs.into_iter().enumerate() {
                if let InlineSegment::Text(ref tb) = seg
                    && tb.text.trim().is_empty()
                    && ((i > 0 && matches!(self.segments.last(), Some(InlineSegment::Image(_))))
                        || i + 1 < len)
                {
                    continue;
                }
                self.segments.push(seg);
            }
        }
        let mut out = if self.segments.is_empty() {
            InlineText::Empty
        } else if self.segments.len() == 1 {
            match self.segments.pop().unwrap() {
                InlineSegment::Text(tb) if tb.spans.is_empty() && tb.links.is_none() => {
                    InlineText::Plain(tb.text)
                }
                InlineSegment::Text(tb) => InlineText::Styled(Box::new(tb)),
                img @ InlineSegment::Image(_) => InlineText::Mixed(Box::new(vec![img])),
            }
        } else {
            InlineText::Mixed(Box::new(self.segments))
        };
        out.shrink_to_fit();
        out
    }
}

enum Container {
    Heading {
        level: u8,
        inline: InlineBuilder,
        range: Range<usize>,
    },
    Paragraph {
        inline: InlineBuilder,
        range: Range<usize>,
    },
    Code {
        lang: String,
        code: String,
        range: Range<usize>,
    },
    Quote {
        alert: Option<AlertKind>,
        blocks: Vec<MdBlock>,
        range: Range<usize>,
    },
    List {
        ordered_start: Option<u64>,
        items: Vec<ListItem>,
        range: Range<usize>,
    },
    ListItem {
        checked: Option<bool>,
        checkbox_byte_offset: Option<usize>,
        blocks: Vec<MdBlock>,
        inline: Option<InlineBuilder>,
    },
    Table {
        alignments: Vec<TableAlign>,
        header: Vec<InlineText>,
        rows: Vec<Vec<InlineText>>,
        in_head: bool,
        current_row: Vec<InlineText>,
        current_cell: Option<InlineBuilder>,
        range: Range<usize>,
    },
    Details {
        summary: InlineText,
        summary_buf: Option<InlineBuilder>,
        blocks: Vec<MdBlock>,
        range: Range<usize>,
    },
    FootnoteDef {
        label: String,
        blocks: Vec<MdBlock>,
        range: Range<usize>,
    },
}

fn map_alert_kind(kind: BlockQuoteKind) -> AlertKind {
    match kind {
        BlockQuoteKind::Note => AlertKind::Note,
        BlockQuoteKind::Tip => AlertKind::Tip,
        BlockQuoteKind::Important => AlertKind::Important,
        BlockQuoteKind::Warning => AlertKind::Warning,
        BlockQuoteKind::Caution => AlertKind::Caution,
    }
}

fn map_align(a: Alignment) -> TableAlign {
    match a {
        Alignment::None => TableAlign::None,
        Alignment::Left => TableAlign::Left,
        Alignment::Center => TableAlign::Center,
        Alignment::Right => TableAlign::Right,
    }
}

fn strip_alert_marker_from_text(
    text: &mut String,
    spans: Option<&mut Vec<InlineSpan>>,
) -> Option<AlertKind> {
    let trimmed = text.trim_start();
    let pairs = [
        ("[!NOTE]", AlertKind::Note),
        ("[!TIP]", AlertKind::Tip),
        ("[!IMPORTANT]", AlertKind::Important),
        ("[!WARNING]", AlertKind::Warning),
        ("[!CAUTION]", AlertKind::Caution),
    ];
    for (marker, kind) in pairs {
        if let Some(rest) = trimmed.strip_prefix(marker)
            && (rest.is_empty() || rest.starts_with('\n') || rest.starts_with(' '))
        {
            let prefix_bytes = text.len() - rest.len();
            let strip_bytes = if rest.starts_with('\n') || rest.starts_with(' ') {
                prefix_bytes + 1
            } else {
                prefix_bytes
            };
            text.drain(..strip_bytes.min(text.len()));
            if let Some(spans) = spans {
                let strip_u32 = strip_bytes as u32;
                for sp in spans.iter_mut() {
                    sp.start = sp.start.saturating_sub(strip_u32);
                    sp.end = sp.end.saturating_sub(strip_u32);
                }
                spans.retain(|sp| sp.start < sp.end);
            }
            return Some(kind);
        }
    }
    None
}

fn detect_manual_alert(blocks: &mut [MdBlock]) -> Option<AlertKind> {
    let Some(MdBlock::Paragraph(inline)) = blocks.first_mut() else {
        return None;
    };
    match inline {
        InlineText::Plain(s) => strip_alert_marker_from_text(s, None),
        InlineText::Styled(tb) => strip_alert_marker_from_text(&mut tb.text, Some(&mut tb.spans)),
        InlineText::Mixed(segs) => {
            if let Some(InlineSegment::Text(tb)) = segs.first_mut() {
                strip_alert_marker_from_text(&mut tb.text, Some(&mut tb.spans))
            } else {
                None
            }
        }
        InlineText::Empty => None,
    }
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn parse_details_html_tag(html: &str) -> Option<DetailsHtmlAction> {
    let lower = html.to_ascii_lowercase();
    let trimmed = lower.trim();
    if trimmed.contains("</details>") {
        return Some(DetailsHtmlAction::CloseDetails);
    }
    if trimmed.starts_with("<details") {
        if let Some(s_start) = lower.find("<summary")
            && let Some(gt) = lower[s_start..].find('>')
        {
            let content_start = s_start + gt + 1;
            if let Some(s_end) = lower[content_start..].find("</summary>") {
                let raw_summary = &html[content_start..content_start + s_end];
                let clean = strip_html_tags(raw_summary).trim().to_string();
                return Some(DetailsHtmlAction::OpenDetailsWithSummary(clean));
            }
            let partial = strip_html_tags(&html[content_start..]).trim().to_string();
            return Some(DetailsHtmlAction::OpenDetailsStartSummary(partial));
        }
        return Some(DetailsHtmlAction::OpenDetails);
    }
    if trimmed.starts_with("<summary")
        && let Some(gt) = lower.find('>')
    {
        let content_start = gt + 1;
        if let Some(s_end) = lower[content_start..].find("</summary>") {
            let raw_summary = &html[content_start..content_start + s_end];
            return Some(DetailsHtmlAction::CompleteSummary(
                strip_html_tags(raw_summary).trim().to_string(),
            ));
        }
        return Some(DetailsHtmlAction::StartSummary(
            strip_html_tags(&html[content_start..]).trim().to_string(),
        ));
    }
    if trimmed.contains("</summary>") {
        return Some(DetailsHtmlAction::CloseSummary);
    }
    None
}

enum DetailsHtmlAction {
    OpenDetails,
    OpenDetailsWithSummary(String),
    OpenDetailsStartSummary(String),
    StartSummary(String),
    CompleteSummary(String),
    CloseSummary,
    CloseDetails,
}

fn plain_inline(mut text: String) -> InlineText {
    if text.is_empty() {
        return InlineText::Empty;
    }
    text.shrink_to_fit();
    InlineText::Plain(text)
}

fn line_number_for_offset(newline_offsets: &[usize], offset: usize) -> usize {
    newline_offsets.partition_point(|&nl| nl < offset)
}

fn active_inline_mut(stack: &mut [Container]) -> Option<&mut InlineBuilder> {
    for frame in stack.iter_mut().rev() {
        match frame {
            Container::Heading { inline, .. } | Container::Paragraph { inline, .. } => {
                return Some(inline);
            }
            Container::Table {
                current_cell: Some(inline),
                ..
            } => return Some(inline),
            Container::Details {
                summary_buf: Some(inline),
                ..
            } => return Some(inline),
            Container::ListItem { inline, .. } => {
                return Some(inline.get_or_insert_with(InlineBuilder::default));
            }
            Container::Code { .. } => return None,
            _ => {}
        }
    }
    None
}

/// Parse `source` into a compact [`MarkdownDoc`].
pub(crate) fn parse_markdown(source: &str) -> MarkdownDoc {
    let clamped = clamp_excessive_blockquote_nesting(source);
    let effective = clamped.as_deref().unwrap_or(source);
    let is_clamped = clamped.is_some();

    let newline_offsets: Vec<usize> = memchr_iter(b'\n', effective.as_bytes()).collect();
    let has_link_defs = detect_link_defs(effective);

    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;

    let mut top_blocks: Vec<MdBlock> = Vec::new();
    let mut top_ranges: Vec<Range<usize>> = Vec::new();
    let mut stack: Vec<Container> = Vec::new();
    let mut flattened_container_depth = 0usize;

    let push_finished_block = |mut block: MdBlock,
                               range: Range<usize>,
                               stack: &mut Vec<Container>,
                               top_blocks: &mut Vec<MdBlock>,
                               top_ranges: &mut Vec<Range<usize>>| {
        if let Some(parent) = stack.last_mut() {
            match parent {
                Container::Quote {
                    blocks, range: pr, ..
                }
                | Container::Details {
                    blocks, range: pr, ..
                }
                | Container::FootnoteDef {
                    blocks, range: pr, ..
                } => {
                    pr.end = pr.end.max(range.end);
                    blocks.push(block);
                }
                Container::ListItem { blocks, .. } => {
                    blocks.push(block);
                }
                _ => {
                    block.shrink_to_fit();
                    top_blocks.push(block);
                    top_ranges.push(range);
                }
            }
        } else {
            block.shrink_to_fit();
            top_blocks.push(block);
            top_ranges.push(range);
        }
    };

    for (event, range) in Parser::new_ext(effective, options).into_offset_iter() {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    stack.push(Container::Heading {
                        level: level as u8,
                        inline: InlineBuilder::default(),
                        range,
                    });
                }
                Tag::Paragraph => {
                    if let Some(Container::ListItem { inline, blocks, .. }) = stack.last_mut()
                        && let Some(ib) = inline.take()
                    {
                        let it = ib.finish();
                        if !it.is_empty() {
                            blocks.push(MdBlock::Paragraph(it));
                        }
                    }
                    stack.push(Container::Paragraph {
                        inline: InlineBuilder::default(),
                        range,
                    });
                }
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => {
                            info.split_whitespace().next().unwrap_or("").to_string()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                    stack.push(Container::Code {
                        lang,
                        code: String::new(),
                        range,
                    });
                }
                Tag::BlockQuote(kind) => {
                    if stack.len() >= MAX_NESTING {
                        flattened_container_depth += 1;
                    } else {
                        stack.push(Container::Quote {
                            alert: kind.map(map_alert_kind),
                            blocks: Vec::new(),
                            range,
                        });
                    }
                }
                Tag::List(start) => {
                    if let Some(Container::ListItem { inline, blocks, .. }) = stack.last_mut()
                        && let Some(ib) = inline.take()
                    {
                        let it = ib.finish();
                        if !it.is_empty() {
                            blocks.push(MdBlock::Paragraph(it));
                        }
                    }
                    if stack.len() >= MAX_NESTING {
                        flattened_container_depth += 1;
                    } else {
                        stack.push(Container::List {
                            ordered_start: start,
                            items: Vec::new(),
                            range,
                        });
                    }
                }
                Tag::Item => {
                    if flattened_container_depth > 0
                        && !matches!(stack.last(), Some(Container::List { .. }))
                    {
                        flattened_container_depth += 1;
                    } else {
                        stack.push(Container::ListItem {
                            checked: None,
                            checkbox_byte_offset: None,
                            blocks: Vec::new(),
                            inline: None,
                        });
                    }
                }
                Tag::Table(aligns) => {
                    stack.push(Container::Table {
                        alignments: aligns.into_iter().map(map_align).collect(),
                        header: Vec::new(),
                        rows: Vec::new(),
                        in_head: false,
                        current_row: Vec::new(),
                        current_cell: None,
                        range,
                    });
                }
                Tag::TableHead => {
                    if let Some(Container::Table {
                        in_head,
                        current_row,
                        ..
                    }) = stack.last_mut()
                    {
                        *in_head = true;
                        current_row.clear();
                    }
                }
                Tag::TableRow => {
                    if let Some(Container::Table {
                        in_head,
                        current_row,
                        ..
                    }) = stack.last_mut()
                    {
                        *in_head = false;
                        current_row.clear();
                    }
                }
                Tag::TableCell => {
                    if let Some(Container::Table { current_cell, .. }) = stack.last_mut() {
                        *current_cell = Some(InlineBuilder::default());
                    }
                }
                Tag::FootnoteDefinition(label) => {
                    stack.push(Container::FootnoteDef {
                        label: label.into_string(),
                        blocks: Vec::new(),
                        range,
                    });
                }
                Tag::Strong => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.push_style(InlineStyle::BOLD);
                    }
                }
                Tag::Emphasis => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.push_style(InlineStyle::ITALIC);
                    }
                }
                Tag::Strikethrough => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.push_style(InlineStyle::STRIKE);
                    }
                }
                Tag::Link { dest_url, .. } => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.push_link(dest_url.into_string());
                    }
                }
                Tag::Image { dest_url, .. } => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.start_image(dest_url.into_string());
                    }
                }
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Heading(_) => {
                    if let Some(Container::Heading {
                        level,
                        inline,
                        range: mut r,
                    }) = stack.pop()
                    {
                        r.end = r.end.max(range.end);
                        let block = MdBlock::Heading(Box::new(MdHeading {
                            level,
                            text: inline.finish(),
                            slug: String::new(),
                        }));
                        push_finished_block(block, r, &mut stack, &mut top_blocks, &mut top_ranges);
                    }
                }
                TagEnd::Paragraph => {
                    if let Some(Container::Paragraph {
                        inline,
                        range: mut r,
                    }) = stack.pop()
                    {
                        r.end = r.end.max(range.end);
                        let text = inline.finish();
                        if !text.is_empty() {
                            push_finished_block(
                                MdBlock::Paragraph(text),
                                r,
                                &mut stack,
                                &mut top_blocks,
                                &mut top_ranges,
                            );
                        }
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some(Container::Code {
                        lang,
                        mut code,
                        range: mut r,
                    }) = stack.pop()
                    {
                        r.end = r.end.max(range.end);
                        if code.ends_with('\n') {
                            code.pop();
                        }
                        if code.ends_with('\r') {
                            code.pop();
                        }
                        push_finished_block(
                            MdBlock::Code(Box::new(MdCode { lang, code })),
                            r,
                            &mut stack,
                            &mut top_blocks,
                            &mut top_ranges,
                        );
                    }
                }
                TagEnd::BlockQuote(_) => {
                    if flattened_container_depth > 0 {
                        flattened_container_depth -= 1;
                    } else if let Some(Container::Quote {
                        mut alert,
                        mut blocks,
                        range: mut r,
                    }) = stack.pop()
                    {
                        r.end = r.end.max(range.end);
                        if alert.is_none() {
                            alert = detect_manual_alert(&mut blocks);
                        }
                        if alert.is_some()
                            && matches!(blocks.first(), Some(MdBlock::Paragraph(it)) if it.is_empty())
                        {
                            blocks.remove(0);
                        }
                        push_finished_block(
                            MdBlock::Quote { alert, blocks },
                            r,
                            &mut stack,
                            &mut top_blocks,
                            &mut top_ranges,
                        );
                    }
                }
                TagEnd::List(_) => {
                    if flattened_container_depth > 0 {
                        flattened_container_depth -= 1;
                    } else if let Some(Container::List {
                        ordered_start,
                        items,
                        range: mut r,
                    }) = stack.pop()
                    {
                        r.end = r.end.max(range.end);
                        push_finished_block(
                            MdBlock::List {
                                ordered_start,
                                items,
                            },
                            r,
                            &mut stack,
                            &mut top_blocks,
                            &mut top_ranges,
                        );
                    }
                }
                TagEnd::Item => {
                    if flattened_container_depth > 0
                        && !matches!(stack.last(), Some(Container::ListItem { .. }))
                    {
                        flattened_container_depth -= 1;
                    } else if let Some(Container::ListItem {
                        checked,
                        checkbox_byte_offset,
                        mut blocks,
                        inline,
                    }) = stack.pop()
                    {
                        if let Some(ib) = inline {
                            let it = ib.finish();
                            if !it.is_empty() {
                                blocks.push(MdBlock::Paragraph(it));
                            }
                        }
                        let item = ListItem {
                            checked,
                            checkbox_byte_offset,
                            blocks,
                        };
                        if let Some(Container::List {
                            items, range: lr, ..
                        }) = stack.last_mut()
                        {
                            lr.end = lr.end.max(range.end);
                            items.push(item);
                        }
                    }
                }
                TagEnd::TableCell => {
                    if let Some(Container::Table {
                        current_row,
                        current_cell,
                        ..
                    }) = stack.last_mut()
                        && let Some(ib) = current_cell.take()
                    {
                        current_row.push(ib.finish());
                    }
                }
                TagEnd::TableHead => {
                    if let Some(Container::Table {
                        header,
                        current_row,
                        in_head,
                        ..
                    }) = stack.last_mut()
                    {
                        *header = std::mem::take(current_row);
                        *in_head = false;
                    }
                }
                TagEnd::TableRow => {
                    if let Some(Container::Table {
                        rows,
                        current_row,
                        in_head,
                        ..
                    }) = stack.last_mut()
                        && !*in_head
                    {
                        rows.push(std::mem::take(current_row));
                    }
                }
                TagEnd::Table => {
                    if let Some(Container::Table {
                        alignments,
                        header,
                        rows,
                        range: mut r,
                        ..
                    }) = stack.pop()
                    {
                        r.end = r.end.max(range.end);
                        push_finished_block(
                            MdBlock::Table(Box::new(MdTable {
                                alignments,
                                header,
                                rows,
                            })),
                            r,
                            &mut stack,
                            &mut top_blocks,
                            &mut top_ranges,
                        );
                    }
                }
                TagEnd::FootnoteDefinition => {
                    if let Some(Container::FootnoteDef {
                        label,
                        blocks,
                        range: mut r,
                    }) = stack.pop()
                    {
                        r.end = r.end.max(range.end);
                        push_finished_block(
                            MdBlock::FootnoteDef(Box::new(MdFootnoteDef { label, blocks })),
                            r,
                            &mut stack,
                            &mut top_blocks,
                            &mut top_ranges,
                        );
                    }
                }
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.pop_style();
                    }
                }
                TagEnd::Link => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.pop_link();
                    }
                }
                TagEnd::Image => {
                    if let Some(ib) = active_inline_mut(&mut stack) {
                        ib.finish_image();
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some(Container::Code { code, .. }) = stack.last_mut() {
                    code.push_str(&text);
                } else if let Some(ib) = active_inline_mut(&mut stack) {
                    ib.push_text(&text, InlineStyle::NONE);
                }
            }
            Event::Code(code) => {
                if let Some(ib) = active_inline_mut(&mut stack) {
                    ib.push_text(&code, InlineStyle::CODE);
                }
            }
            Event::SoftBreak => {
                if let Some(ib) = active_inline_mut(&mut stack) {
                    ib.push_text(" ", InlineStyle::NONE);
                }
            }
            Event::HardBreak => {
                if let Some(ib) = active_inline_mut(&mut stack) {
                    ib.push_text("\n", InlineStyle::NONE);
                }
            }
            Event::Rule => {
                push_finished_block(
                    MdBlock::ThematicBreak,
                    range,
                    &mut stack,
                    &mut top_blocks,
                    &mut top_ranges,
                );
            }
            Event::TaskListMarker(checked) => {
                let mut offset_opt = None;
                if !is_clamped && range.start < effective.len() && range.end <= effective.len() {
                    let slice = &effective.as_bytes()[range.start..range.end];
                    if let Some(lb) = slice.iter().position(|&b| b == b'[')
                        && lb + 2 < slice.len()
                        && slice[lb + 2] == b']'
                    {
                        offset_opt = Some(range.start + lb + 1);
                    }
                }
                for frame in stack.iter_mut().rev() {
                    if let Container::ListItem {
                        checked: item_checked,
                        checkbox_byte_offset,
                        ..
                    } = frame
                    {
                        *item_checked = Some(checked);
                        *checkbox_byte_offset = offset_opt;
                        break;
                    }
                }
            }
            Event::FootnoteReference(label) => {
                if let Some(ib) = active_inline_mut(&mut stack) {
                    let marker = format!("[^{label}]");
                    ib.push_text(&marker, InlineStyle::CODE);
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                if let Some(action) = parse_details_html_tag(&html) {
                    match action {
                        DetailsHtmlAction::OpenDetails => {
                            if stack.len() < MAX_NESTING {
                                stack.push(Container::Details {
                                    summary: plain_inline("Details".to_string()),
                                    summary_buf: None,
                                    blocks: Vec::new(),
                                    range,
                                });
                            }
                        }
                        DetailsHtmlAction::OpenDetailsWithSummary(sum) => {
                            if stack.len() < MAX_NESTING {
                                stack.push(Container::Details {
                                    summary: plain_inline(if sum.is_empty() {
                                        "Details".to_string()
                                    } else {
                                        sum
                                    }),
                                    summary_buf: None,
                                    blocks: Vec::new(),
                                    range,
                                });
                            }
                        }
                        DetailsHtmlAction::OpenDetailsStartSummary(partial) => {
                            if stack.len() < MAX_NESTING {
                                let mut ib = InlineBuilder::default();
                                if !partial.is_empty() {
                                    ib.push_text(&partial, InlineStyle::NONE);
                                }
                                stack.push(Container::Details {
                                    summary: InlineText::default(),
                                    summary_buf: Some(ib),
                                    blocks: Vec::new(),
                                    range,
                                });
                            }
                        }
                        DetailsHtmlAction::CompleteSummary(sum) => {
                            if let Some(Container::Details {
                                summary,
                                summary_buf,
                                ..
                            }) = stack
                                .iter_mut()
                                .rev()
                                .find(|c| matches!(c, Container::Details { .. }))
                            {
                                *summary = plain_inline(sum);
                                *summary_buf = None;
                            }
                        }
                        DetailsHtmlAction::StartSummary(partial) => {
                            if let Some(Container::Details { summary_buf, .. }) = stack
                                .iter_mut()
                                .rev()
                                .find(|c| matches!(c, Container::Details { .. }))
                            {
                                let mut ib = InlineBuilder::default();
                                if !partial.is_empty() {
                                    ib.push_text(&partial, InlineStyle::NONE);
                                }
                                *summary_buf = Some(ib);
                            }
                        }
                        DetailsHtmlAction::CloseSummary => {
                            if let Some(Container::Details {
                                summary,
                                summary_buf,
                                ..
                            }) = stack
                                .iter_mut()
                                .rev()
                                .find(|c| matches!(c, Container::Details { .. }))
                                && let Some(ib) = summary_buf.take()
                            {
                                let finished = ib.finish();
                                if !finished.is_empty() {
                                    *summary = finished;
                                }
                            }
                        }
                        DetailsHtmlAction::CloseDetails => {
                            if let Some(pos) = stack
                                .iter()
                                .rposition(|c| matches!(c, Container::Details { .. }))
                            {
                                while stack.len() > pos + 1 {
                                    let _ = stack.pop();
                                }
                                if let Some(Container::Details {
                                    mut summary,
                                    summary_buf,
                                    blocks,
                                    range: mut r,
                                }) = stack.pop()
                                {
                                    if let Some(ib) = summary_buf {
                                        let finished = ib.finish();
                                        if !finished.is_empty() {
                                            summary = finished;
                                        }
                                    }
                                    r.end = r.end.max(range.end);
                                    push_finished_block(
                                        MdBlock::Details(Box::new(MdDetails { summary, blocks })),
                                        r,
                                        &mut stack,
                                        &mut top_blocks,
                                        &mut top_ranges,
                                    );
                                }
                            }
                        }
                    }
                } else if (html.trim().eq_ignore_ascii_case("<br>")
                    || html.trim().eq_ignore_ascii_case("<br/>")
                    || html.trim().eq_ignore_ascii_case("<br />"))
                    && let Some(ib) = active_inline_mut(&mut stack)
                {
                    ib.push_text("\n", InlineStyle::NONE);
                }
            }
            _ => {}
        }
    }

    while let Some(frame) = stack.pop() {
        if let Container::Details {
            mut summary,
            summary_buf,
            blocks,
            range,
        } = frame
        {
            if let Some(ib) = summary_buf {
                let finished = ib.finish();
                if !finished.is_empty() {
                    summary = finished;
                }
            }
            push_finished_block(
                MdBlock::Details(Box::new(MdDetails { summary, blocks })),
                range,
                &mut stack,
                &mut top_blocks,
                &mut top_ranges,
            );
        }
    }

    let toc = rebuild_slugs_and_toc(&mut top_blocks);
    let hashes: Vec<u64> = top_blocks.iter().map(hash_block).collect();
    let source_lines: Vec<usize> = top_ranges
        .iter()
        .map(|r| line_number_for_offset(&newline_offsets, r.start))
        .collect();

    let mut doc = MarkdownDoc {
        blocks: top_blocks,
        hashes,
        source_lines,
        source_ranges: top_ranges,
        toc,
        source_len: source.len(),
        has_link_defs,
    };
    doc.shrink_to_fit();
    doc
}
