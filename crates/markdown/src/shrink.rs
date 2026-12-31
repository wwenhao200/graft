//! Recursive `shrink_to_fit()` and exact heap-capacity accounting for [`MarkdownDoc`].

use std::mem::size_of;

use crate::{
    InlineImage, InlineSegment, InlineSpan, InlineText, ListItem, MAX_NESTING, MarkdownDoc,
    MdBlock, MdCode, MdDetails, MdFootnoteDef, MdHeading, MdTable, StyledTextBlock, TocEntry,
};

impl StyledTextBlock {
    pub fn shrink_to_fit(&mut self) {
        self.text.shrink_to_fit();
        self.spans.shrink_to_fit();
        if let Some(links) = &mut self.links {
            for link in links.iter_mut() {
                link.shrink_to_fit();
            }
            links.shrink_to_fit();
        }
    }

    pub fn estimated_heap_bytes(&self) -> usize {
        let links_bytes = self.links.as_ref().map_or(0, |links| {
            size_of::<Vec<String>>()
                + links.capacity() * size_of::<String>()
                + links.iter().map(String::capacity).sum::<usize>()
        });
        self.text.capacity() + self.spans.capacity() * size_of::<InlineSpan>() + links_bytes
    }
}

impl InlineImage {
    pub fn shrink_to_fit(&mut self) {
        self.alt.shrink_to_fit();
        self.url.shrink_to_fit();
        if let Some(u) = &mut self.link_url {
            u.shrink_to_fit();
        }
    }

    pub fn estimated_heap_bytes(&self) -> usize {
        size_of::<InlineImage>()
            + self.alt.capacity()
            + self.url.capacity()
            + self.link_url.as_ref().map_or(0, String::capacity)
    }
}

impl InlineText {
    pub fn shrink_to_fit(&mut self) {
        match self {
            Self::Empty => {}
            Self::Plain(s) => s.shrink_to_fit(),
            Self::Styled(tb) => tb.shrink_to_fit(),
            Self::Mixed(segs) => {
                for seg in segs.iter_mut() {
                    match seg {
                        InlineSegment::Text(tb) => tb.shrink_to_fit(),
                        InlineSegment::Image(img) => img.shrink_to_fit(),
                    }
                }
                segs.shrink_to_fit();
            }
        }
    }

    pub fn estimated_heap_bytes(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::Plain(s) => s.capacity(),
            Self::Styled(tb) => size_of::<StyledTextBlock>() + tb.estimated_heap_bytes(),
            Self::Mixed(segs) => {
                let mut bytes =
                    size_of::<Vec<InlineSegment>>() + segs.capacity() * size_of::<InlineSegment>();
                for seg in segs.iter() {
                    match seg {
                        InlineSegment::Text(tb) => bytes += tb.estimated_heap_bytes(),
                        InlineSegment::Image(img) => bytes += img.estimated_heap_bytes(),
                    }
                }
                bytes
            }
        }
    }
}

impl MdBlock {
    pub fn shrink_to_fit(&mut self) {
        self.shrink_recursive(0);
    }

    fn shrink_recursive(&mut self, depth: usize) {
        if depth > MAX_NESTING {
            return;
        }
        match self {
            Self::Heading(hd) => {
                hd.text.shrink_to_fit();
                hd.slug.shrink_to_fit();
            }
            Self::Paragraph(text) => text.shrink_to_fit(),
            Self::Code(c) => {
                c.lang.shrink_to_fit();
                c.code.shrink_to_fit();
            }
            Self::Quote { blocks, .. } => {
                for b in blocks.iter_mut() {
                    b.shrink_recursive(depth + 1);
                }
                blocks.shrink_to_fit();
            }
            Self::List { items, .. } => {
                for item in items.iter_mut() {
                    for b in &mut item.blocks {
                        b.shrink_recursive(depth + 1);
                    }
                    item.blocks.shrink_to_fit();
                }
                items.shrink_to_fit();
            }
            Self::Table(tbl) => {
                tbl.alignments.shrink_to_fit();
                for cell in tbl.header.iter_mut() {
                    cell.shrink_to_fit();
                }
                tbl.header.shrink_to_fit();
                for row in tbl.rows.iter_mut() {
                    for cell in row.iter_mut() {
                        cell.shrink_to_fit();
                    }
                    row.shrink_to_fit();
                }
                tbl.rows.shrink_to_fit();
            }
            Self::ThematicBreak => {}
            Self::Details(d) => {
                d.summary.shrink_to_fit();
                for b in d.blocks.iter_mut() {
                    b.shrink_recursive(depth + 1);
                }
                d.blocks.shrink_to_fit();
            }
            Self::FootnoteDef(fn_def) => {
                fn_def.label.shrink_to_fit();
                for b in fn_def.blocks.iter_mut() {
                    b.shrink_recursive(depth + 1);
                }
                fn_def.blocks.shrink_to_fit();
            }
        }
    }

    pub fn estimated_heap_bytes(&self) -> usize {
        self.estimated_heap_recursive(0)
    }

    fn estimated_heap_recursive(&self, depth: usize) -> usize {
        if depth > MAX_NESTING {
            return 0;
        }
        match self {
            Self::Heading(hd) => {
                size_of::<MdHeading>() + hd.text.estimated_heap_bytes() + hd.slug.capacity()
            }
            Self::Paragraph(text) => text.estimated_heap_bytes(),
            Self::Code(c) => size_of::<MdCode>() + c.lang.capacity() + c.code.capacity(),
            Self::Quote { blocks, .. } => {
                blocks.capacity() * size_of::<MdBlock>()
                    + blocks
                        .iter()
                        .map(|b| b.estimated_heap_recursive(depth + 1))
                        .sum::<usize>()
            }
            Self::List { items, .. } => {
                let mut bytes = items.capacity() * size_of::<ListItem>();
                for item in items {
                    bytes += item.blocks.capacity() * size_of::<MdBlock>();
                    for b in &item.blocks {
                        bytes += b.estimated_heap_recursive(depth + 1);
                    }
                }
                bytes
            }
            Self::Table(tbl) => {
                let mut bytes = size_of::<MdTable>()
                    + tbl.alignments.capacity() * size_of::<crate::TableAlign>()
                    + tbl.header.capacity() * size_of::<InlineText>()
                    + tbl
                        .header
                        .iter()
                        .map(InlineText::estimated_heap_bytes)
                        .sum::<usize>()
                    + tbl.rows.capacity() * size_of::<Vec<InlineText>>();
                for row in &tbl.rows {
                    bytes += row.capacity() * size_of::<InlineText>();
                    for cell in row {
                        bytes += cell.estimated_heap_bytes();
                    }
                }
                bytes
            }
            Self::ThematicBreak => 0,
            Self::Details(d) => {
                size_of::<MdDetails>()
                    + d.summary.estimated_heap_bytes()
                    + d.blocks.capacity() * size_of::<MdBlock>()
                    + d.blocks
                        .iter()
                        .map(|b| b.estimated_heap_recursive(depth + 1))
                        .sum::<usize>()
            }
            Self::FootnoteDef(fn_def) => {
                size_of::<MdFootnoteDef>()
                    + fn_def.label.capacity()
                    + fn_def.blocks.capacity() * size_of::<MdBlock>()
                    + fn_def
                        .blocks
                        .iter()
                        .map(|b| b.estimated_heap_recursive(depth + 1))
                        .sum::<usize>()
            }
        }
    }
}

impl MarkdownDoc {
    /// Recursively reclaim all spare `Vec` / `String` doubling capacity across the document.
    pub fn shrink_to_fit(&mut self) {
        for block in &mut self.blocks {
            block.shrink_to_fit();
        }
        self.blocks.shrink_to_fit();
        self.hashes.shrink_to_fit();
        self.source_lines.shrink_to_fit();
        self.source_ranges.shrink_to_fit();
        for entry in &mut self.toc {
            entry.title.shrink_to_fit();
            entry.slug.shrink_to_fit();
        }
        self.toc.shrink_to_fit();
    }

    /// Estimate total heap bytes owned by this [`MarkdownDoc`] (including spare capacities).
    pub fn estimated_heap_bytes(&self) -> usize {
        let mut bytes = self.blocks.capacity() * size_of::<MdBlock>()
            + self.hashes.capacity() * size_of::<u64>()
            + self.source_lines.capacity() * size_of::<usize>()
            + self.source_ranges.capacity() * size_of::<std::ops::Range<usize>>()
            + self.toc.capacity() * size_of::<TocEntry>();
        for b in &self.blocks {
            bytes += b.estimated_heap_bytes();
        }
        for e in &self.toc {
            bytes += e.title.capacity() + e.slug.capacity();
        }
        bytes
    }
}
