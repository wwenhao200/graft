# Low-Memory Native Markdown Preview & Rich Diff Design

**Date:** 2026-12-31
**Status:** Draft (pending user approval)
**Scope:** Project 2 of 2 (Pure-Rust GFM Markdown Preview in Project Files, Rich Diff in Working Tree / Commit Diff, and Revision Browser)
**Prerequisite / Sequencing:** Builds directly on top of **Project 1** (`docs/superpowers/specs/2026-12-31-large-file-and-streaming-diff-design.md`), which lands first and provides `FileViewerContent::Large(_)`, `DiffDataState::large_diff_meta`, `RevisionBrowser`'s `256 KiB` streaming preview cap, and macOS `LargeAlloc`.

---

## 1. Intent & Motivation

Developers frequently inspect `README.md`, `CHANGELOG.md`, ADRs, design specs, and documentation PRs/commits directly inside Graft. Today, `.md` files only open as raw source text in `IntCodeEditor` and appear only as raw line-by-line code diffs.

Adding Markdown preview via a WebView or a non-virtualized GPUI element tree would violate Graft's `< 100 MB` RSS budget and cause multi-hundred-millisecond frame stalls on large documents. Inspired by [DEEIX-AI/Winc](https://github.com/DEEIX-AI/Winc)'s pure-Rust Markdown pipeline, this design introduces:
1. A pure-Rust, zero-GUI `crates/markdown` engine (`pulldown-cmark` without HTML output, compact top-level blocks with recursive `shrink_to_fit()`, content hashing, local incremental re-parsing, and block-level Rich Diff alignment).
2. A GPUI variable-height virtualized renderer (`gpui::list(ListState, ...)`) with `SHED_BLOCKS` cache eviction and strict off-screen image/GPU texture release (`window.drop_image()`).
3. Seamless integration across **Project Files** (`Source | Split | Preview`), **Working Tree & Commit Diff** (`Code Diff | Rich Diff`), and **Revision Browser** (`Source | Preview`), backed by automated correctness tests and hard RSS memory ceilings.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **Standard GFM full set in native GPUI**:
  - Headings (`H1`–`H6`) with anchor slugs and collapsible **Table of Contents (TOC)** outline.
  - Paragraphs, hard/soft breaks, inline formatting (bold, italic, strikethrough, inline code, links), thematic rules.
  - Ordered, unordered, nested lists, and GFM task lists (`[ ]` / `[x]`).
  - Blockquotes and GitHub Alerts (`> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`).
  - GFM tables with column alignment and horizontal scrolling (`IntScrollbar`).
  - Fenced & indented code blocks with language badge, one-click Copy button, horizontal scroll, and `graft_syntax` (`limn-hl`) syntax highlighting.
  - `<details>` / `<summary>` collapsible sections and footnotes.
  - Local relative repository images (`PNG`, `JPEG`, `WebP`, `GIF`, `SVG`) decoded off the UI thread with strict off-screen pixel & GPU texture eviction.
- **Three integrated product surfaces**:
  - **Project Files**: `.md` / `.markdown` / `.mdown` / `.mkd` / `.mkdn` files open in **Preview** by default with an IntelliJ-style **`Source | Split | Preview`** toggle (persisted mode, synchronized scroll & live incremental updates in `Split` mode).
  - **Working Tree & Commit Diff**: `.md` files default to `Code Diff` (preserving hunk/line staging) and offer a **`Code Diff | Rich Diff`** toggle aligning old/new top-level Markdown blocks by content hash in both Side-by-Side and Unified layouts.
  - **Revision Browser**: `.md` files support **`Source | Preview`** toggle with commit-revision image resolution.
- **Enforced low-memory discipline**:
  - Automated unit tests and `--verify-ui` RSS gates guaranteeing `<= 30 MiB` peak RSS delta on multi-megabyte Markdown documents and bounded off-screen image retention.

### Non-Goals
- Pure-Rust Mermaid diagram layout/rendering and LaTeX math typesetting (Mermaid/math code blocks render cleanly as syntax-highlighted code blocks; can be added later as independent extensions).
- Automatic fetching of remote `http://` / `https://` images (remote images render as a clean link card/placeholder that opens in the system browser, avoiding network stalls and privacy leaks).
- WYSIWYG rich-text editing inside the Preview pane (editing happens in `Source` or `Split` via `IntCodeEditor`; clicking a task checkbox in Project Files Preview optionally toggles `[ ]` <-> `[x]` in the underlying file).
- Rendering `.md` files larger than `2 MiB` as full rich previews (files `> 2 MiB` route to Project 1's `LargeFileEditorView` with an info banner explaining preview is disabled above `2 MiB`).

### Anti-Goals (Failure Conditions)
- **Never embed a WebView, Chromium, or JS runtime.**
- **Never render a full Markdown document into a non-virtualized `div().children(...)` tree**: every preview and Rich Diff pane MUST virtualize top-level blocks with GPUI's `list(ListState, ...)`.
- **Never leak GPU textures or decoded image bitmaps** when scrolling past images or closing/switching tabs: off-screen images MUST drop their `RenderImage` and invoke `window.drop_image(...)`.
- **Never allow path traversal** when resolving relative Markdown image/file links outside the repository root.

---

## 3. Approaches Considered & Selected Approach

### Approach 1 (Selected): Pure-Rust `crates/markdown` + GPUI Variable-Height `list(ListState)` + Sliding-Window Cache Shedding & Off-Screen Image Release
- Separate parsing, recursive `shrink_to_fit()`, incremental re-parse, and hash-based Rich Diff into a GUI-free `crates/markdown` crate using `pulldown-cmark 0.13` (`default-features = false`).
- Render only visible top-level blocks via GPUI's built-in variable-height `list(ListState, ...)` + `IntScrollbar::vertical(&list_state)`.
- Apply Winc's `SHED_BLOCKS = 512` / `NEAR_BLOCKS = 32` sliding-window shedding to derived per-block caches (syntax highlighting tokens, shaped runs) and evict off-screen images via `window.drop_image(...)`.
- **Why selected**: Captures all of Winc's algorithmic memory savings while reusing GPUI's native text shaping, DPI/UI scaling, `IntUiPalette`, `limn-hl` highlighting, and variable-height list virtualization—and makes parsing, incremental updates, Rich Diff alignment, and memory caps 100% unit-testable without a GUI.

### Approach 2 (Not Selected): Non-Virtualized GPUI Element Tree / Third-Party Markdown Widget
- Build the entire document into a single GPUI element tree inside `.overflow_scrollbar()`.
- **Why rejected**: Allocates tens of thousands of GPUI elements and shaped lines on 1–2 MiB docs (blowing the memory budget and stalling frames), cannot evict off-screen images/caches, and cannot align old/new blocks for Side-by-Side Rich Diff.

### Approach 3 (Not Selected): Custom Low-Level `canvas` Typesetting Engine (Full Winc `winc-typeset` Clone)
- Reimplement line breaking, CJK kinsoku rules, bidi layout, and glyph painting manually on `canvas`.
- **Why rejected**: Huge engineering and maintenance cost duplicating layout/text-shaping capabilities GPUI already provides natively, for only a few megabytes of marginal savings over `list(ListState)` + `SHED_BLOCKS` shedding.

---

## 4. Constants & Resource Budgets (Author's Calls)

| Constant | Value | Rationale |
|---|---|---|
| `MAX_MARKDOWN_PREVIEW_BYTES` | `2 MiB` | Aligns with `LARGE_FILE_THRESHOLD`; larger `.md` files open in Project 1's Large-File Viewer with a clear banner. |
| `MAX_NESTING` | `100` | Matches Winc / `markdown-it`; prevents stack overflow on pathological nested `>` quotes or lists. |
| `SHED_BLOCKS` | `512` blocks | Below 512 blocks, keeping per-block derived caches uses `< 2–4 MiB`; above 512 blocks, sliding-window shedding activates. |
| `NEAR_BLOCKS` | `32` blocks | Keep derived caches (code highlight tokens) within `[visible_start - 32 .. visible_end + 32]`; shed everything outside. |
| `IMAGE_KEEP_MARGIN_BLOCKS` | `4` blocks | Retain decoded `RenderImage` only for blocks within `visible_range ± 4`; evict all others via `window.drop_image(...)`. |
| `MAX_IMAGE_FILE_BYTES` | `8 MiB` | Refuse decoding oversized uncompressed images into RAM (show size placeholder instead). |
| `MAX_IMAGE_DIM_PX` | `1,920` px | Downscale huge raster images on the background thread before creating `RenderImage`, bounding per-image memory to `<= ~4–14 MiB` at most and usually `< 1 MiB`. |
| `MAX_SVG_BYTES` | `256 KiB` | Cap local SVG asset size rendered in preview. |
| `MAX_RICH_DIFF_LCS_CELLS` | `500,000` | Same bounded DP cap as `graft-diff-engine` with O(N + M) fallback on huge block diffs. |
| `SPLIT_REPARSE_DEBOUNCE_MS` | `120` ms | Smooth live preview in `Split` mode without re-parsing on every keystroke burst. |

---

## 5. Detailed Design

### 5.1 Part A: `crates/markdown` Pure-Rust Engine

Add workspace member `crates/markdown` (dependencies: `pulldown-cmark = { version = "0.13", default-features = false }`, `memchr`; zero GUI dependencies).

#### Core Data Model
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownDoc {
    pub blocks: Vec<MdBlock>,
    /// 64-bit content hash per top-level block (1:1 with `blocks`), used for cache reuse & Rich Diff.
    pub hashes: Vec<u64>,
    /// 0-based starting source line per top-level block (monotonic), used for Split scroll sync.
    pub source_lines: Vec<usize>,
    /// Byte range in original Markdown source per top-level block.
    pub source_ranges: Vec<Range<usize>>,
    /// Extracted headings (`H1`..`H4`) for the collapsible TOC outline & `#anchor` jumps.
    pub toc: Vec<TocEntry>,
    pub source_len: usize,
    pub has_link_defs: bool,
}
```
- `MdBlock` variants:
  - `Heading { level: u8, text: InlineText, slug: String }`
  - `Paragraph(InlineText)`
  - `Code { lang: String, code: String }`
  - `Quote { alert: Option<AlertKind>, blocks: Vec<MdBlock> }` (`AlertKind`: `Note | Tip | Important | Warning | Caution`)
  - `List { ordered_start: Option<u64>, items: Vec<ListItem> }` (`ListItem { checked: Option<bool>, checkbox_byte_offset: Option<usize>, blocks: Vec<MdBlock> }`)
  - `Table { alignments: Vec<TableAlign>, header: Vec<InlineText>, rows: Vec<Vec<InlineText>> }`
  - `ThematicBreak`
  - `Details { summary: InlineText, blocks: Vec<MdBlock> }`
  - `FootnoteDef { label: String, blocks: Vec<MdBlock> }`
- `InlineText` stores compact flat buffers plus GPUI-compatible inline image segmentation (Author's Call — avoids GPUI `StyledText` `\u{FFFC}` missing-glyph boxes):
  - `segments: Vec<InlineSegment>` where `InlineSegment` is either:
    - `Text(StyledTextBlock)` (`text: String`, `spans: Vec<InlineSpan>` with `byte_range`, bitflags `BOLD | ITALIC | STRIKE | CODE`, optional `link_idx: u32`, and deduplicated `links: Vec<String>`)
    - `Image(InlineImage)` (`alt: String`, `url: String`, `link_url: Option<String>` for linked badges like `[![CI](a.svg)](url)`, `is_remote: bool`)
  - Consecutive `InlineSegment::Image` items (such as README badge rows) render together in a `flex().flex_wrap().items_center().gap(...)` strip with clickable `link_url` wrappers; mid-paragraph images split cleanly between stacked text segments and image strips without emitting `\u{FFFC}` tofu glyphs.
- **Recursive `shrink_to_fit()` (`shrink.rs`)**:
  - Invoked at the end of every parse / incremental update, shrinking `blocks`, `hashes`, `source_lines`, `source_ranges`, `toc`, and every nested `Vec`/`String` so unused doubling capacity is returned immediately (targeting Winc's ~2.5× parse heap reduction).
- **Safe nesting cap (`MAX_NESTING = 100`)**:
  - Deeply nested quotes, lists, or `<details>` beyond depth 100 flatten into the active container without losing text or risking stack overflow on recursive parse, hash, shrink, render, or drop.

#### Incremental Local Re-Parse (`incremental.rs`)
- `MarkdownDoc::update_incremental(&mut self, old_range: Range<usize>, new_range: Range<usize>, new_source: &str) -> bool`:
  - Mirroring Winc's `plan_local`: if `!self.has_link_defs` and the edited window does not touch fences (```` ``` ```` / `~~~`), footnotes (`[^`), link defs (`]:`), or `<details>` boundaries, find the enclosing top-level blocks bounded by blank lines, re-parse only that local window (`<= 64 KiB`), splice into `blocks`/`hashes`/`source_lines`/`source_ranges`, shift trailing byte/line offsets, recompute `toc` only if headings changed, and `shrink_to_fit()` the new blocks.
  - Otherwise return `false` so the caller performs a clean background full re-parse (still `< 10 ms` for a `1 MiB` document).

#### Block-Level Rich Diff Aligner (`diff.rs`)
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichDiffRow {
    Unchanged { old_idx: usize, new_idx: usize },
    Modified { old_idx: usize, new_idx: usize },
    Added { new_idx: usize },
    Removed { old_idx: usize },
}
```
- `diff_markdown_docs(old: &MarkdownDoc, new: &MarkdownDoc) -> Vec<RichDiffRow>`:
  - Prefix/suffix-trim matching `old.hashes[i] == new.hashes[j]` in O(N + M).
  - Run bounded LCS (`MAX_RICH_DIFF_LCS_CELLS = 500_000`) on the differing middle band (with O(N + M) hash-bucket fallback if exceeded).
  - Pair adjacent `Removed` + `Added` runs of the same block kind (e.g., Paragraph/Paragraph, Heading/Heading, Code/Code, Table/Table) into `Modified { old_idx, new_idx }` so Side-by-Side Rich Diff aligns edited paragraphs cleanly side-by-side (just like `build_side_by_side_rows` does for code lines!).

---

### 5.2 Part B: GPUI Virtualized Markdown Renderer & Image Eviction

Create `crates/app/src/views/markdown.rs` (plus internal submodules if needed, e.g., `markdown/images.rs`, `markdown/render_blocks.rs`).

#### Virtualized Block List & `SHED_BLOCKS` Cache Shedding
- Store `MarkdownPreviewState`:
  - `doc: Arc<MarkdownDoc>`
  - `list_state: ListState` (GPUI native variable-height virtualized list; attach `IntScrollbar::vertical(&state.list_state)`)
  - `code_hl_cache: HashMap<u64, Arc<HighlightedLines>>` (cached `limn-hl` tokens keyed by block content hash)
  - `collapsed_details: HashSet<usize>`
  - `toc_open: bool`
  - `last_visible_range: Cell<Range<usize>>`
- **Sliding-window shedding**:
  - When `doc.blocks.len() > SHED_BLOCKS (512)`, after each render pass inspect `last_visible_range` and retain in `code_hl_cache` only hashes belonging to blocks in `[start.saturating_sub(NEAR_BLOCKS) .. (end + NEAR_BLOCKS).min(len)]`; call `code_hl_cache.shrink_to_fit()` if capacity exceeds `4×` retained size.
- **Typography & Styling (`AGENTS.md` §5 compliant)**:
  - Prose body: `p.font(14.0)` (`p.ui_font`), line height `1.55×`, max readable column width `p.s(860.0)` centered with `p.s(24.0)` padding.
  - Headings: `H1` `p.font(22.0)` bold + bottom hairline, `H2` `p.font(18.0)` semibold + bottom hairline, `H3` `p.font(15.0)` semibold, `H4`–`H6` `p.font(14.0)` medium/muted.
  - Inline code: `p.mono_font`, `p.code_font(12.0)`, subtle `t.hover_surface` pill with `t.hairline_border`.
  - Code blocks: `t.editor_bg` card, `1px` `t.hairline_border`, `p.s(6.0)` radius, compact top bar with language label + `IntIconButton` Copy button (copies raw code + shows toast), horizontal `.overflow_x_scrollbar()`, `limn-hl` syntax coloring via `resolve_captures_style`.
  - GitHub Alerts: reuse `IntBanner` / semantic tokens (`Note` -> `accent`, `Tip` -> `git_added`, `Important` -> `accent`, `Warning` -> `warning`, `Caution` -> `danger`) with matching bundled SVG icons (`info.svg`, `warning-triangle.svg`, `error.svg`, `success.svg`).
  - GFM Tables: `1px` `t.hairline_border` grid, header row `t.panel_surface` semibold, horizontal `.overflow_x_scrollbar()`.
  - **Prose Copy & `Ctrl+F` Find in `Preview` / `Rich Diff` (Author's Call)**:
    - GPUI 0.3 `StyledText`/`InteractiveText` are not natively drag-selectable; rather than building a second cross-block `TextLayout` selection engine, code blocks have a one-click Copy button and every rendered block supports right-click `"Copy Block Text"` / `"Copy Markdown Source"` (users needing arbitrary mid-paragraph substring selection can switch 1-click to `Source` or `Split`).
    - Pressing `Ctrl+F` in `Preview` opens the existing `file_find` bar in **block-level plain-text search** mode over `doc.blocks` (highlighting matching blocks with an accent border + match counter and jumping via `ListState::scroll_to_reveal_item(block_idx)` on `Enter`/`Shift+Enter`). In `Split` mode, `Ctrl+F` drives the left `IntCodeEditor` and syncs the right Preview to the matching source line.
  - Links: underlined `t.accent` text; clicking `#slug` scrolls `list_state.scroll_to_reveal_item(target_idx)`; clicking a relative repo file path opens it in a Graft file tab; clicking `http(s)://` opens in the system browser.

#### Local Image Cache & Strict Off-Screen Eviction (`MarkdownImageCache`)
- Enable `features = ["png", "jpeg", "webp", "gif"]` on the existing `image = "0.25"` dependency in `crates/app/Cargo.toml`.
- Key each image by `ImageKey { source: ImageSourceScope, rel_path: String }` where `ImageSourceScope` is `WorkingTree` or `Commit(oid)`.
- **Security**: Resolve relative image paths against the Markdown file's parent directory using `resolve_repo_file_path` (normalizing `..` and rejecting any path escaping `repo_root` or traversing symlinks outside `repo_root`).
- **Two-stage slot state**:
  - `Loading` -> renders subtle skeleton placeholder.
  - `MetadataOnly { width_px: u32, height_px: u32 }` -> layout size known, pixels currently evicted (renders sized placeholder while background reload runs).
  - `Ready { width_px: u32, height_px: u32, image: Arc<RenderImage> }` -> renders via `gpui::img(Arc::clone(image))` scaled to fit content width while preserving aspect ratio.
  - `Failed(String)` -> renders alt text + muted broken-image indicator.
- **Background decode**:
  - Working tree: read bytes from disk (checking `size <= MAX_IMAGE_FILE_BYTES (8 MiB)`).
  - Commit revision (in Commit Rich Diff / Revision Browser): read bytes via `git show <oid>:<rel_path>` after `git cat-file -s` `<= 8 MiB` check.
  - Decode on `bg_rt` blocking pool, downscale if `max(w, h) > MAX_IMAGE_DIM_PX (1,920)` using fast triangle/catmull filter, convert to BGRA `image::Frame` -> `Arc<RenderImage>`, and drop the intermediate `DynamicImage` immediately!
  - For local `.svg` (`<= MAX_SVG_BYTES = 256 KiB`): rasterize off-thread into a bounded `Arc<RenderImage>` (reusing `resvg`/`usvg`/`tiny-skia` already present in `Cargo.lock`) so SVGs share the exact same `RenderImage` slot lifecycle and off-screen `window.drop_image(...)` eviction!
- **Mandatory off-screen eviction**:
  - Each frame collects `kept_keys`: all `ImageKey`s referenced by blocks inside `[visible_start.saturating_sub(IMAGE_KEEP_MARGIN_BLOCKS) .. visible_end + IMAGE_KEEP_MARGIN_BLOCKS]`.
  - Any `Ready` slot whose key is not in `kept_keys` transitions to `MetadataOnly { width_px, height_px }` and passes its `Arc<RenderImage>` to `window.drop_image(render_img)` so both CPU heap and GPU atlas VRAM are reclaimed immediately!
  - Closing a Markdown tab, switching away from Rich Diff, or switching repos calls `evict_all(window)` dropping every retained `RenderImage` via `window.drop_image(...)`.

---

### 5.3 Part C: Surface Integrations

#### 1. Project Files (`crates/app/src/views/project_files.rs`)
- Add `MarkdownViewMode { Source, Split, Preview }` (default: `Preview`, persisted in `AppState::markdown_view_mode`).
- When an active `CenterFileTab` has `is_markdown_path(&tab.rel_path)`:
  - If `FileViewerContent::Large(_)` (`> 2 MiB`): render Project 1's Large-File Viewer with an info banner (`"Large Markdown file (> 2 MiB): preview disabled to protect memory"`).
  - If `FileViewerContent::Text { .. }` (`<= 2 MiB`):
    - Add a compact segmented toggle pill in the File Viewer header: **`Source` | `Split` | `Preview`** + TOC toggle icon button (when in `Split` or `Preview`).
    - **`Preview`**: full-width virtualized Markdown Preview (`list(ListState, ...)`) + optional collapsible TOC sidebar (`220px` scaled).
      - **Task Checkbox Toggling (Author's Call)**: in Project Files `Preview`, when the tab is clean (not open in `FileEditorState`), clicking a GFM task checkbox (`[ ]`/`[x]`) performs a direct CRLF-preserving single-byte atomic write-through (`' '` <-> `'x'`) on the background thread and refreshes `MarkdownDoc` immediately (avoiding mounting `IntCodeEditor` or conflicting with the global single-dirty-tab lock). When the tab is already open for editing (e.g., in `Split`), clicking a task checkbox mutates the live `IntCodeEditor` buffer at `checkbox_byte_offset` so undo/redo and `Ctrl+S` stay unified. In `Rich Diff` and `Revision Browser`, checkboxes are strictly read-only.
    - **`Split` (Author's Call)**: left `IntCodeEditor` | draggable `4px` splitter | right virtualized Markdown Preview. Switching a Markdown tab into `Split` automatically calls `enter_file_edit_mode` when no other file tab is dirty (so typing starts immediately with live `120 ms`-debounced incremental preview updates); if another file tab currently has unsaved edits, `Split` opens read-only with a non-blocking toast (`file_viewer.unsaved_other`) rather than blocking `Split`. Scrolling or moving cursor in the editor maps the active source line to `source_lines.partition_point(...)` and syncs the Preview `ListState` smoothly.
    - **`Source`**: existing `IntCodeEditor` unchanged.

#### 2. Working Tree & Commit Diff (`crates/app/src/views/diff/`)
- Add `DiffMarkdownMode { Code, Rich }` (default: `Code`, resets to `Code` when switching to a non-Markdown file).
- **Single-File Diff Scope (Author's Call)**: `Rich Diff` applies to single-file diff views; if `diff_opts.all_files_mode` (continuous multi-file `uniform_list`) is active, the `Rich Diff` toggle is hidden/disabled (or clicking it exits `all_files_mode` for the active `.md` file), keeping `continuous.rs` fast and fixed-height.
- When `is_markdown_path(active_path)` and `large_diff_meta.is_none()` (both sides `<= 2 MiB`) and non-binary:
  - Add a compact **`Code Diff` | `Rich Diff`** toggle pill in the Diff Viewer toolbar.
  - Switching to **`Rich Diff`** parses `(old_text, new_text)` into `(Arc<MarkdownDoc>, Arc<MarkdownDoc>, Vec<RichDiffRow>)` on the background thread (stored in `DiffDataState::markdown_rich_diff`, dropped immediately when switching back to `Code Diff` or changing files!).
  - **Side-by-Side Rich Diff**: a single GPUI `list(ListState, ...)` iterating `rich_rows` so left (old) and right (new) paired blocks align row-for-row horizontally:
    - `Unchanged`: normal old block | normal new block.
    - `Modified`: old block with subtle blue/red tint + left accent bar | new block with blue tint + left accent bar.
    - `Added`: aligned empty subtle hatch/filler | new block with green tint + green gutter bar.
    - `Removed`: old block with red tint + red gutter bar | aligned empty subtle filler.
  - **Unified Rich Diff**: single `list(ListState, ...)` rendering each `RichDiffRow` vertically (showing `Removed` blocks with red gutter/tint inline before `Added`/`Modified` new blocks).
  - Compact top note reminds users that hunk/line staging is available in `Code Diff` mode (with a one-click `"Switch to Code Diff"` action).
  - Relative images resolve against the working tree (new side of Working Tree diff) or the respective Git revision (`parent_oid` / `oid` / `:0:` / `HEAD`) via `ImageSourceScope`.

#### 3. Revision Browser (`crates/app/src/views/overlays.rs`)
- When `rb.selected_file` satisfies `is_markdown_path`:
  - Show a compact **`Source` | `Preview`** toggle in the `rev-browser-preview` header (default `Preview` for `.md` files `<= 256 KiB`, instant switch to `Source`).
  - Reuses the exact same virtualized `render_markdown_preview(...)` component with `ImageSourceScope::Commit(rb.oid)`.

---

## 6. What Is Left to the Builder

- Exact internal submodule breakdown in `crates/markdown` (`parse.rs`, `shrink.rs`, `incremental.rs`, `diff.rs`, `slug.rs`) and `crates/app/src/views/markdown/`.
- Exact i18n keys in `locales/en.yml` and `locales/zh-CN.yml`.
- Exact `Split` divider drag state wiring in `FileEditorPane` / `GraftWindow`.
- Exact slug deduplication algorithm for duplicate Markdown headings (`heading`, `heading-1`, `heading-2`).

---

## 7. Automated Tests, Memory Ceilings & Acceptance Criteria

All memory ceilings below are enforced as **automated test assertions** using `graft_observability::memory::sample_process_rss_mb()` and explicit structural/cache accounting so regressions fail CI automatically.

### 7.1 Automated Unit & Integration Tests (`cargo test --workspace --all-features`)

1. **`crates/markdown` Parser, Incremental & Rich Diff Suite**:
   - **GFM fidelity**: headings + slugs + TOC, bold/italic/strike/inline code/links, ordered/unordered/nested/task lists (with exact `checkbox_byte_offset`), blockquotes + all 5 GitHub Alert kinds, aligned GFM tables, fenced/indented code blocks, `<details>`, footnotes, and `MAX_NESTING = 100` stack-safety test with `20,000` nested `> ` prefixes.
   - **Incremental re-parse parity**: 50 randomized edits (paragraph edits, insertions, deletions, heading edits, fence fallback) asserting `update_incremental` matches full `parse` identically.
   - **Rich Diff alignment**: insertions, deletions, paragraph edits (`Modified` pairing), reordered sections, and empty-vs-new document diffs.
   - **Automated 1 MiB & 4 MiB Markdown Memory Ceiling Tests**:
     - Generate a `1 MiB` Markdown document (mixed headings, paragraphs, GFM tables, fenced Rust/TS code blocks, lists):
       - Assert estimated heap size of `MarkdownDoc` after `shrink_to_fit()` **`<= 10 MiB`**.
       - Assert process RSS delta during parse + Rich Diff **`<= 16 MiB`**.
     - Generate a `4 MiB` (~10,000-block) Markdown document:
       - Assert parse + incremental edit + Rich Diff keeps process RSS delta **`<= 30 MiB`**.

2. **Image Cache, Security & Off-Screen Eviction Suite (`crates/app`)**:
   - **Path-traversal security**: assert `../../outside.png`, absolute paths, and `https://example.com/x.png` are never read from disk or network.
   - **Off-screen eviction & `SHED_BLOCKS` shedding**:
     - Populate `MarkdownImageCache` with 50 distinct `1024×1024` generated PNGs and simulate scrolling a 4-block viewport across blocks `0..50`: assert active retained `RenderImage` slots never exceed **`<= 12`**, every evicted slot transitions to `MetadataOnly` preserving `(width_px, height_px)`, and `evict_all` drops retained bitmaps to `0`.
     - Populate `code_hl_cache` across 1,000 fenced code blocks (`> SHED_BLOCKS`) and simulate scrolling: assert retained cache entries never exceed `visible_len + 2 * NEAR_BLOCKS`.

3. **Static Architecture Guardrails (`ui_and_gpui_safety_guardrails`)**:
   - Assert `crates/app/src/views/markdown.rs` uses GPUI `list(` (variable-height virtualization) and `IntScrollbar::vertical` — never renders full `doc.blocks` eagerly.
   - Assert `crates/markdown/Cargo.toml` pulls zero WebView/HTML-rendering crates and disables `pulldown-cmark` default features.

### 7.2 Automated Live GPUI L3 Verification & Hard RSS Gate (`--verify-ui`)

Extend `crates/app/src/ui_verify.rs` with a dedicated **Markdown Preview & Rich Diff Scenario**:
- Add fixture Markdown files:
  - `docs/guide.md` containing H1–H3 headings, GFM table, fenced Rust code block, GitHub `[!NOTE]` Alert, task list, `<details>`, and a local PNG image (`docs/sample.png`).
  - A modified `README.md` in the working tree (added heading, modified paragraph, deleted section).
  - A generated `1 MiB` Markdown document (`docs/large_spec.md`) with 2,500+ blocks (`> SHED_BLOCKS`).
- **Interactive checks + real pointer sweeps**:
  - Open `docs/guide.md` -> assert default `Preview` mode renders -> toggle TOC -> jump to heading -> toggle `Split` -> type in editor and verify live preview updates -> toggle `Source` -> pointer sweeps across all surfaces.
  - Open modified `README.md` in Diff -> toggle `Rich Diff` in both Side-by-Side and Unified modes -> pointer sweeps -> switch back to `Code Diff` and verify hunk staging still works.
  - Open `docs/large_spec.md` (`1 MiB`) -> scroll top/middle/bottom via real `ScrollWheel` events -> close tab.
- **Hard Automated RSS Gate inside `--verify-ui`** (sampled via `sample_process_rss_mb()`):
  - Peak RSS delta during `docs/large_spec.md` + `docs/guide.md` (with image) + `Rich Diff` **`<= 30 MiB`**.
  - Total process RSS after closing Markdown tabs + `window.drop_image(...)` + `trim_os_working_set()`: **`<= 160 MiB` (debug) / `<= 100 MiB` (release)** (fails `--verify-ui` if exceeded).

### 7.3 Full Graft Quality Gate
- `cargo fmt --all -- --check`
- `python scripts/check-i18n.py`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --all-features`
- `cargo run -p graft-app --features gui -- --verify-ui`
- `.\target\debug\graft.exe --smoke-test`
