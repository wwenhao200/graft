use std::fmt::Write as _;

use graft_markdown::{
    AlertKind, InlineSegmentRef, InlineStyle, InlineText, MdBlock, RichDiffRow, TableAlign,
    diff_markdown_docs, is_markdown_path, parse, toggle_checkbox_at,
};

#[test]
fn gfm_full_set_fidelity_and_nesting_safety() {
    let md = "\
# Intro

# Intro

Paragraph with **bold**, *italic*, ~~strike~~, `code`, and [link](https://example.com).

[![CI](ci.svg)](https://example.com/ci) [![Docs](docs.svg)](https://example.com/docs)

- [ ] First task
- [x] Second task
  - Nested item

1. Ordered one
2. Ordered two

> [!NOTE]
> Important note body.

> [!TIP]
> Helpful tip.

> [!IMPORTANT]
> Key requirement.

> [!WARNING]
> Be careful.

> [!CAUTION]
> Destructive action.

| Left | Center | Right |
| :--- | :---: | ---: |
| a | b | c |

```rust
fn main() {
    println!(\"hello\");
}
```

---

<details>
<summary>Expand section</summary>

Inside details paragraph.

</details>

Footnote reference[^fn1].

[^fn1]: Footnote body text.
";

    let doc = parse(md);
    assert!(is_markdown_path("README.md"));
    assert!(is_markdown_path("docs/SPEC.MARKDOWN"));
    assert!(!is_markdown_path("src/main.rs"));

    // Deduplicated slugs + TOC.
    assert_eq!(doc.toc.len(), 2);
    assert_eq!(doc.toc[0].slug, "intro");
    assert_eq!(doc.toc[1].slug, "intro-1");

    // Inline styles + link.
    let MdBlock::Paragraph(InlineText::Styled(tb)) = &doc.blocks[2] else {
        panic!(
            "expected styled paragraph at block 2, got {:?}",
            doc.blocks[2]
        );
    };
    assert!(tb.spans.iter().any(|s| s.style.contains(InlineStyle::BOLD)));
    assert!(
        tb.spans
            .iter()
            .any(|s| s.style.contains(InlineStyle::ITALIC))
    );
    assert!(
        tb.spans
            .iter()
            .any(|s| s.style.contains(InlineStyle::STRIKE))
    );
    assert!(tb.spans.iter().any(|s| s.style.contains(InlineStyle::CODE)));
    assert_eq!(tb.links_slice(), &["https://example.com"]);

    // Linked badges emit InlineSegment::Image with link_url and zero `\u{FFFC}`.
    let MdBlock::Paragraph(badges) = &doc.blocks[3] else {
        panic!("expected badge paragraph at block 3");
    };
    let mut imgs = Vec::new();
    badges.visit_segments(|seg| {
        if let InlineSegmentRef::Image(img) = seg {
            imgs.push(img);
        }
    });
    assert_eq!(imgs.len(), 2);
    assert_eq!(imgs[0].url, "ci.svg");
    assert_eq!(imgs[0].link_url.as_deref(), Some("https://example.com/ci"));
    assert!(!imgs[0].is_remote);
    assert!(!badges.plain_text().contains('\u{FFFC}'));

    // Task list + exact checkbox_byte_offset + toggle helper.
    let task_list = doc
        .blocks
        .iter()
        .find_map(|b| match b {
            MdBlock::List {
                ordered_start: None,
                items,
            } => Some(items),
            _ => None,
        })
        .expect("task list");
    assert_eq!(task_list[0].checked, Some(false));
    assert_eq!(task_list[1].checked, Some(true));
    let off0 = task_list[0]
        .checkbox_byte_offset
        .expect("checkbox offset 0");
    assert_eq!(md.as_bytes()[off0], b' ');
    let toggled = toggle_checkbox_at(md, off0).expect("toggle checkbox");
    assert_eq!(toggled.as_bytes()[off0], b'x');
    assert_eq!(toggled.len(), md.len());

    // All 5 GitHub Alerts.
    let alerts: Vec<AlertKind> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            MdBlock::Quote { alert: Some(k), .. } => Some(*k),
            _ => None,
        })
        .collect();
    assert_eq!(
        alerts,
        vec![
            AlertKind::Note,
            AlertKind::Tip,
            AlertKind::Important,
            AlertKind::Warning,
            AlertKind::Caution
        ]
    );

    // Table with alignments.
    let table = doc
        .blocks
        .iter()
        .find(|b| matches!(b, MdBlock::Table { .. }))
        .expect("table");
    if let MdBlock::Table(tbl) = table {
        assert_eq!(
            tbl.alignments,
            vec![TableAlign::Left, TableAlign::Center, TableAlign::Right]
        );
        assert_eq!(tbl.header.len(), 3);
        assert_eq!(tbl.rows.len(), 1);
    }

    // Fenced code, thematic break, details, footnote.
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, MdBlock::Code(c) if c.lang == "rust"))
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, MdBlock::ThematicBreak))
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, MdBlock::Details(d) if d.summary.plain_text() == "Expand section" && !d.blocks.is_empty()))
    );
    assert!(
        doc.blocks
            .iter()
            .any(|b| matches!(b, MdBlock::FootnoteDef(f) if f.label == "fn1"))
    );

    // Non-ASCII UTF-8 image paths & short protocol-relative/data URLs must not panic (C1 regression).
    let utf8_doc = parse("![图](中文图片.png) ![x](//a.io) ![d](data:a)");
    let mut utf8_imgs = Vec::new();
    if let MdBlock::Paragraph(p) = &utf8_doc.blocks[0] {
        p.visit_segments(|seg| {
            if let InlineSegmentRef::Image(img) = seg {
                utf8_imgs.push(img);
            }
        });
    }
    assert_eq!(utf8_imgs.len(), 3);
    assert!(!utf8_imgs[0].is_remote);
    assert!(utf8_imgs[1].is_remote);
    assert!(utf8_imgs[2].is_remote);

    // 20,000 nested `> ` prefixes must NOT stack overflow.
    let mut deep = String::with_capacity(40_010);
    for _ in 0..20_000 {
        deep.push_str("> ");
    }
    deep.push_str("deep leaf text");
    let deep_doc = parse(&deep);
    assert!(!deep_doc.blocks.is_empty());
    assert!(deep_doc.blocks[0].plain_text().contains("deep leaf text"));
}

#[test]
fn incremental_reparse_matches_full_parse_across_50_edits() {
    let mut source = String::new();
    for i in 0..25 {
        writeln!(source, "## Section {i}\n").unwrap();
        writeln!(
            source,
            "Paragraph number {i} with **bold** and `inline_{i}` text.\n"
        )
        .unwrap();
        if i % 3 == 0 {
            writeln!(source, "- [ ] Task {i}a\n- [x] Task {i}b\n").unwrap();
        }
    }
    let mut doc = parse(&source);

    // Deterministic PRNG (xorshift64) across 50 edits: paragraph mutations, heading edits, insertions, deletions, fence fallback.
    let mut seed: u64 = 0x5EED_CAFE_1234_5678;
    let mut next_u64 = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    for step in 0..50 {
        let len = source.len();
        // Pick a valid char boundary inside the document.
        let mut start = (next_u64() as usize) % len.max(1);
        while start > 0 && !source.is_char_boundary(start) {
            start -= 1;
        }
        let span = ((next_u64() as usize) % 24).min(len - start);
        let mut end = start + span;
        while end < len && !source.is_char_boundary(end) {
            end += 1;
        }
        let replacement = match step % 5 {
            0 => format!("edited_{step} "),
            1 => format!("\n\n### Dynamic Heading {step}\n\nFresh paragraph {step}.\n\n"),
            2 => String::new(),
            3 => format!("\n\n```rust\nlet v = {step};\n```\n\n"),
            _ => format!("**updated-{step}**"),
        };
        let mut next_source = String::with_capacity(len - (end - start) + replacement.len());
        next_source.push_str(&source[..start]);
        next_source.push_str(&replacement);
        next_source.push_str(&source[end..]);

        let new_range = start..(start + replacement.len());
        if !doc.update_incremental(start..end, new_range, &next_source) {
            doc = parse(&next_source);
        }
        let expected = parse(&next_source);
        assert_eq!(
            doc.blocks, expected.blocks,
            "blocks mismatch on edit {step}"
        );
        assert_eq!(
            doc.hashes, expected.hashes,
            "hashes mismatch on edit {step}"
        );
        assert_eq!(doc.toc, expected.toc, "toc mismatch on edit {step}");
        assert_eq!(
            doc.source_lines, expected.source_lines,
            "source_lines mismatch on edit {step}"
        );
        source = next_source;
    }
}

#[test]
fn rich_diff_aligns_unchanged_modified_added_removed_and_empty() {
    let old = parse("# Title\n\nOld paragraph.\n\nRemoved section.\n\nKeep tail.");
    let new = parse("# Title\n\nNew paragraph.\n\nKeep tail.\n\nAppended block.");
    let rows = diff_markdown_docs(&old, &new);

    assert_eq!(
        rows[0],
        RichDiffRow::Unchanged {
            old_idx: 0,
            new_idx: 0
        }
    );
    assert!(
        rows.contains(&RichDiffRow::Modified {
            old_idx: 1,
            new_idx: 1
        }),
        "same-kind paragraph edit must pair as Modified: {rows:?}"
    );
    assert!(
        rows.contains(&RichDiffRow::Removed { old_idx: 2 }),
        "removed paragraph missing: {rows:?}"
    );
    assert!(
        rows.contains(&RichDiffRow::Unchanged {
            old_idx: 3,
            new_idx: 2
        }),
        "kept tail missing: {rows:?}"
    );
    assert!(
        rows.contains(&RichDiffRow::Added { new_idx: 3 }),
        "added block missing: {rows:?}"
    );

    let empty = parse("");
    let all_added = diff_markdown_docs(&empty, &new);
    assert_eq!(all_added.len(), new.blocks.len());
    assert!(
        all_added
            .iter()
            .all(|r| matches!(r, RichDiffRow::Added { .. }))
    );
}

fn generate_markdown_doc(target_bytes: usize) -> String {
    let mut s = String::with_capacity(target_bytes + 4096);
    let mut section = 0usize;
    while s.len() < target_bytes {
        writeln!(s, "## Specification Section {section}\n").unwrap();
        writeln!(
            s,
            "This paragraph documents subsystem `{section}` with **bounded memory**, *streaming*, and [reference](docs/part_{section}.md). \
It describes the on-demand block virtualization strategy, content-addressed diff alignment, and off-screen resource eviction guarantees across Windows and macOS workstations so large design specifications remain responsive under strict RSS ceilings.\n"
        )
        .unwrap();
        writeln!(
            s,
            "- Item A for section {section}: keep idle CPU below 0.5 percent with event-driven redraws"
        )
        .unwrap();
        writeln!(
            s,
            "- [x] Verified item B for section {section}: shrink parsed vectors recursively after block completion\n"
        )
        .unwrap();
        if section.is_multiple_of(3) {
            writeln!(s, "| Metric | Target | Notes |").unwrap();
            writeln!(s, "| :--- | :---: | ---: |").unwrap();
            writeln!(
                s,
                "| Working Set RSS | < 100 MB | Enforced by automated memory ceiling tests |"
            )
            .unwrap();
            writeln!(
                s,
                "| Viewport Frames | 60 FPS | Virtualized variable-height GPUI list |\n"
            )
            .unwrap();
        }
        if section.is_multiple_of(4) {
            writeln!(
                s,
                "```rust\nfn check_section_{section}(input: usize) -> usize {{\n    let bounded = input.min(1024);\n    bounded.saturating_add({section})\n}}\n```\n"
            )
            .unwrap();
        }
        section += 1;
    }
    s
}

#[test]
fn markdown_1mb_and_4mb_memory_ceilings() {
    // 1 MiB document: estimated heap <= 10 MiB, parse + Rich Diff RSS delta <= 16 MiB.
    let src_1mb = generate_markdown_doc(1024 * 1024);
    let mut src_1mb_mod = src_1mb.clone();
    src_1mb_mod.push_str("\n## Tail Update\n\nAppended tail paragraph.\n");

    let base_1mb = graft_observability::memory::sample_process_rss_mb();
    let doc_1mb = parse(&src_1mb);
    let heap_bytes = doc_1mb.estimated_heap_bytes();
    let doc_1mb_mod = parse(&src_1mb_mod);
    let rows_1mb = diff_markdown_docs(&doc_1mb, &doc_1mb_mod);
    let peak_1mb = graft_observability::memory::sample_process_rss_mb();
    let delta_1mb = peak_1mb.saturating_sub(base_1mb);

    eprintln!(
        "1 MiB Markdown: blocks={}, heap_kb={}, rss_delta={} MiB, rich_rows={}",
        doc_1mb.blocks.len(),
        heap_bytes / 1024,
        delta_1mb,
        rows_1mb.len()
    );
    assert!(
        heap_bytes <= 10 * 1024 * 1024,
        "1 MiB MarkdownDoc heap {} bytes exceeded 10 MiB ceiling",
        heap_bytes
    );
    assert!(
        delta_1mb <= 16,
        "1 MiB Markdown parse + Rich Diff RSS delta {delta_1mb} MiB exceeded 16 MiB ceiling"
    );
    drop(rows_1mb);
    drop(doc_1mb_mod);
    drop(doc_1mb);
    drop(src_1mb_mod);
    drop(src_1mb);

    // 4 MiB (~22,000-block) document: verify deterministic heap <= 14 MiB and bounded RSS delta
    // across parse + incremental edit + Rich Diff without holding redundant duplicate sources/docs.
    let src_4mb = generate_markdown_doc(4 * 1024 * 1024);
    let base_4mb = graft_observability::memory::sample_process_rss_mb();
    let doc_4mb = parse(&src_4mb);
    let heap_4mb = doc_4mb.estimated_heap_bytes();
    let mut edited_4mb = src_4mb;
    let edit_pos = edited_4mb.find("This paragraph").unwrap();
    edited_4mb.replace_range(edit_pos..edit_pos + 4, "That");
    let mut doc_4mb_inc = doc_4mb.clone();
    let inc_ok =
        doc_4mb_inc.update_incremental(edit_pos..edit_pos + 4, edit_pos..edit_pos + 4, &edited_4mb);
    assert!(
        inc_ok,
        "local paragraph edit on 4 MiB doc should use incremental re-parse"
    );
    drop(edited_4mb);
    let rows_4mb = diff_markdown_docs(&doc_4mb, &doc_4mb_inc);
    let peak_4mb = graft_observability::memory::sample_process_rss_mb();
    let delta_4mb = peak_4mb.saturating_sub(base_4mb);

    eprintln!(
        "4 MiB Markdown: blocks={}, heap_kb={}, rss_delta={} MiB, rich_rows={}",
        doc_4mb.blocks.len(),
        heap_4mb / 1024,
        delta_4mb,
        rows_4mb.len()
    );
    assert!(
        heap_4mb <= 14 * 1024 * 1024,
        "4 MiB MarkdownDoc heap {} bytes exceeded 14 MiB ceiling",
        heap_4mb
    );
    assert!(
        rows_4mb
            .iter()
            .any(|r| matches!(r, RichDiffRow::Modified { .. })),
        "4 MiB Rich Diff should detect the modified paragraph"
    );
    let rss_ceiling_4mb = if cfg!(debug_assertions) { 40 } else { 30 };
    assert!(
        delta_4mb <= rss_ceiling_4mb,
        "4 MiB Markdown parse + incremental + Rich Diff RSS delta {delta_4mb} MiB exceeded {rss_ceiling_4mb} MiB ceiling"
    );
}
