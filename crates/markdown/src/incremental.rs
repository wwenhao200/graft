//! Local incremental re-parsing for live `Split` editing.

use std::ops::Range;

use memchr::memchr_iter;

use crate::parse::{hash_block, parse_markdown, rebuild_slugs_and_toc};
use crate::{MarkdownDoc, MdBlock};

const MAX_LOCAL_WINDOW_BYTES: usize = 64 * 1024;

fn contains_global_syntax_hazard(slice: &str) -> bool {
    slice.contains("```")
        || slice.contains("~~~")
        || slice.contains("[^")
        || slice.contains("]:")
        || slice.contains("<details")
        || slice.contains("</details")
        || slice.contains("<summary")
        || slice.contains("</summary")
        || slice.contains("<DETAILS")
        || slice.contains("</DETAILS")
}

fn has_blank_line_between(text: &str, a_end: usize, b_start: usize) -> bool {
    if a_end > b_start || b_start > text.len() {
        return false;
    }
    // `pulldown-cmark` block ranges include the trailing newline of the previous block,
    // so check one byte before `a_end` (the previous block's terminating `\n`) as well.
    let scan_start = if a_end > 0 && text.as_bytes()[a_end - 1] == b'\n' {
        a_end - 1
    } else {
        a_end
    };
    let gap = &text.as_bytes()[scan_start..b_start];
    let mut newline_count = 0usize;
    for &b in gap {
        if b == b'\n' {
            newline_count += 1;
            if newline_count >= 2 {
                return true;
            }
        }
    }
    false
}

fn shift_offset(offset: usize, old_range: &Range<usize>, new_range: &Range<usize>) -> usize {
    if offset <= old_range.start {
        offset
    } else if offset >= old_range.end {
        (offset - old_range.end) + new_range.end
    } else {
        new_range.end
    }
}

fn shift_checkbox_offsets(blocks: &mut [MdBlock], delta: isize, depth: usize) {
    if depth > crate::MAX_NESTING || delta == 0 {
        return;
    }
    for blk in blocks.iter_mut() {
        match blk {
            MdBlock::List { items, .. } => {
                for item in items.iter_mut() {
                    if let Some(off) = item.checkbox_byte_offset.as_mut() {
                        *off = (*off as isize + delta) as usize;
                    }
                    shift_checkbox_offsets(&mut item.blocks, delta, depth + 1);
                }
            }
            MdBlock::Quote { blocks, .. } => shift_checkbox_offsets(blocks, delta, depth + 1),
            MdBlock::Details(d) => shift_checkbox_offsets(&mut d.blocks, delta, depth + 1),
            MdBlock::FootnoteDef(f) => shift_checkbox_offsets(&mut f.blocks, delta, depth + 1),
            _ => {}
        }
    }
}

impl MarkdownDoc {
    /// Attempt a fast local re-parse for an edit replacing `old_range` with `new_range` inside `new_source`.
    ///
    /// Returns `true` when the incremental splice succeeded and is guaranteed equivalent to a full `parse`,
    /// or `false` when the caller should perform a full re-parse.
    pub fn update_incremental(
        &mut self,
        old_range: Range<usize>,
        new_range: Range<usize>,
        new_source: &str,
    ) -> bool {
        if self.has_link_defs
            || self.blocks.is_empty()
            || old_range.start > old_range.end
            || old_range.end > self.source_len
            || new_range.start > new_range.end
            || new_range.end > new_source.len()
            || new_range.start != old_range.start
            || !new_source.is_char_boundary(new_range.start)
            || !new_source.is_char_boundary(new_range.end)
        {
            return false;
        }
        let inserted = &new_source[new_range.start..new_range.end];
        if contains_global_syntax_hazard(inserted) {
            return false;
        }

        let n = self.blocks.len();
        // Find all blocks overlapping or immediately adjacent to `old_range`.
        let mut first = self
            .source_ranges
            .partition_point(|r| r.end < old_range.start);
        let mut last = self
            .source_ranges
            .partition_point(|r| r.start <= old_range.end);
        first = first.saturating_sub(1);
        if last < n {
            last += 1;
        }
        if first >= last {
            first = first.min(n - 1);
            last = (first + 1).min(n);
        }

        // Expand outward to clean blank-line boundaries in `new_source` so tight lists,
        // tables, quotes, or setext headings cannot change parse boundary across the cut.
        while first > 0 {
            let prev_end = shift_offset(self.source_ranges[first - 1].end, &old_range, &new_range);
            let cur_start = shift_offset(self.source_ranges[first].start, &old_range, &new_range);
            if has_blank_line_between(new_source, prev_end, cur_start) {
                break;
            }
            first -= 1;
        }
        while last < n {
            let prev_end = shift_offset(self.source_ranges[last - 1].end, &old_range, &new_range);
            let next_start = shift_offset(self.source_ranges[last].start, &old_range, &new_range);
            if has_blank_line_between(new_source, prev_end, next_start) {
                break;
            }
            last += 1;
        }

        // Bail out if any touched block is a structural container/fence/footnote/details.
        for blk in &self.blocks[first..last] {
            if matches!(
                blk,
                MdBlock::Code(_) | MdBlock::Details(_) | MdBlock::FootnoteDef(_)
            ) {
                return false;
            }
        }

        let window_start = if first == 0 {
            0
        } else {
            self.source_ranges[first].start
        };
        let window_end_old = if last == n {
            self.source_len
        } else {
            self.source_ranges[last].start
        };
        let window_end_new = shift_offset(window_end_old, &old_range, &new_range);
        if window_start > window_end_new
            || window_end_new > new_source.len()
            || !new_source.is_char_boundary(window_start)
            || !new_source.is_char_boundary(window_end_new)
        {
            return false;
        }
        if window_end_new - window_start > MAX_LOCAL_WINDOW_BYTES {
            return false;
        }

        let window_slice = &new_source[window_start..window_end_new];
        if contains_global_syntax_hazard(window_slice) {
            return false;
        }

        let local = parse_markdown(window_slice);
        if local.has_link_defs {
            return false;
        }

        let base_line = memchr_iter(b'\n', &new_source.as_bytes()[..window_start]).count();
        let new_ranges: Vec<Range<usize>> = local
            .source_ranges
            .into_iter()
            .map(|r| (r.start + window_start)..(r.end + window_start))
            .collect();
        let new_lines: Vec<usize> = local
            .source_lines
            .into_iter()
            .map(|ln| ln + base_line)
            .collect();

        let old_had_heading = self.blocks[first..last]
            .iter()
            .any(|b| matches!(b, MdBlock::Heading(_)));
        let new_has_heading = local
            .blocks
            .iter()
            .any(|b| matches!(b, MdBlock::Heading(_)));
        let block_count_changed = (last - first) != local.blocks.len();

        let byte_delta: isize = new_range.len() as isize - old_range.len() as isize;
        let line_delta: isize = if last < n {
            let new_next_start =
                shift_offset(self.source_ranges[last].start, &old_range, &new_range);
            let actual_next_line =
                memchr_iter(b'\n', &new_source.as_bytes()[..new_next_start]).count();
            actual_next_line as isize - self.source_lines[last] as isize
        } else {
            0
        };

        // Shift trailing ranges, source lines, and task checkbox byte offsets before splicing.
        for r in &mut self.source_ranges[last..] {
            r.start = (r.start as isize + byte_delta) as usize;
            r.end = (r.end as isize + byte_delta) as usize;
        }
        for ln in &mut self.source_lines[last..] {
            *ln = (*ln as isize + line_delta) as usize;
        }
        shift_checkbox_offsets(&mut self.blocks[last..], byte_delta, 0);

        // Splice new blocks/hashes/lines/ranges in place.
        let new_hashes = local.hashes;
        let mut new_blocks = local.blocks;
        shift_checkbox_offsets(&mut new_blocks, window_start as isize, 0);
        for b in &mut new_blocks {
            b.shrink_to_fit();
        }
        self.blocks.splice(first..last, new_blocks);
        self.hashes.splice(first..last, new_hashes);
        self.source_lines.splice(first..last, new_lines);
        self.source_ranges.splice(first..last, new_ranges);
        self.source_len = new_source.len();

        if old_had_heading || new_has_heading || block_count_changed {
            self.toc = rebuild_slugs_and_toc(&mut self.blocks);
            // Refresh heading hashes in case deduplicated slugs changed.
            for (i, blk) in self.blocks.iter().enumerate() {
                if matches!(blk, MdBlock::Heading(_)) {
                    self.hashes[i] = hash_block(blk);
                }
            }
        }
        self.shrink_to_fit();
        true
    }
}
