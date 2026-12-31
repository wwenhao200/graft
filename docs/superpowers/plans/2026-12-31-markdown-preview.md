# Low-Memory Native Markdown Preview & Rich Diff Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement a zero-WebView, low-memory native Markdown engine (`crates/markdown`), GPUI variable-height virtualized Markdown renderer with sliding-window cache shedding and off-screen GPU image eviction (`crates/app/src/views/markdown/`), seamless integration across Project Files (`Source | Split | Preview`), Diff Viewer (`Code Diff | Rich Diff`), and Revision Browser (`Source | Preview`), plus automated 1 MiB / 4 MiB / 50-image / `--verify-ui` RSS ceiling gates.

**Architecture:** Pure-Rust `crates/markdown` (`pulldown-cmark 0.13` with `default-features = false`) parses standard GFM + GitHub Alerts + `<details>` + TOC into flat, recursively `shrink_to_fit()`'d top-level `MdBlock`s with 64-bit content hashes, local incremental re-parsing, and bounded LCS `RichDiffRow` alignment. `crates/app/src/views/markdown/` renders only visible blocks via GPUI's native variable-height `list(ListState, ...)` + `IntScrollbar::vertical(&list_state)`, sheds derived `code_hl_cache` outside `visible ± 32` once `blocks > 512`, and decodes local raster (`image 0.25`) + SVG (`resvg`/`usvg`/`tiny-skia`) images off-thread with mandatory off-screen `window.drop_image(...)` eviction.

**Tech Stack:** Rust 2024, `pulldown-cmark 0.13` (`default-features = false`), `memchr`, `image 0.25` (`png`, `jpeg`, `webp`, `gif`), `resvg`/`usvg`/`tiny-skia`, `gpui` (`list`, `ListState`, `RenderImage`, `window.drop_image`), `graft-syntax`, `graft-ui-shell`, `graft-observability`.

**Spec Reference:** `docs/superpowers/specs/2026-12-31-markdown-preview-design.md`

---

### Task 1: `crates/markdown` — Pure-Rust GFM Parser, Recursive `shrink_to_fit()`, Incremental Re-Parse, Block-Level Rich Diff & 1 MiB / 4 MiB RSS Ceiling Tests

**Files:**
- Modify: `Cargo.toml` (add `"crates/markdown"` to workspace members and `graft-markdown` to `[workspace.dependencies]`)
- Create: `crates/markdown/Cargo.toml` (`pulldown-cmark = { version = "0.13", default-features = false }`, `memchr = "2"`; dev-deps: `graft-observability`)
- Create: `crates/markdown/src/lib.rs` (types, constants `MAX_MARKDOWN_PREVIEW_BYTES`, `MAX_NESTING`, `SHED_BLOCKS`, `NEAR_BLOCKS`, `MAX_RICH_DIFF_LCS_CELLS`, `MarkdownDoc`, `MdBlock`, `InlineText`, `InlineSegment`, `StyledTextBlock`, `InlineSpan`, `InlineImage`, `AlertKind`, `ListItem`, `TableAlign`, `TocEntry`, `RichDiffRow`, `is_markdown_path`)
- Create: `crates/markdown/src/parse.rs` (full GFM parser + GitHub Alerts + `<details>`/`<summary>` + footnotes + deduplicated slugs + TOC + exact `checkbox_byte_offset` + `MAX_NESTING = 100` flattening)
- Create: `crates/markdown/src/shrink.rs` (recursive `shrink_to_fit()` + `estimated_heap_bytes()`)
- Create: `crates/markdown/src/incremental.rs` (`MarkdownDoc::update_incremental`)
- Create: `crates/markdown/src/diff.rs` (`diff_markdown_docs` with prefix/suffix hash trim + bounded LCS + same-kind `Modified` pairing)
- Create: `crates/markdown/tests/memory_ceiling.rs` (1 MiB doc `<= 10 MiB` heap / `<= 16 MiB` RSS delta; 4 MiB doc `<= 30 MiB` RSS delta)

- [ ] **Step 1: Scaffold `crates/markdown` with failing unit & memory ceiling tests**
  - GFM fidelity test covering headings + deduplicated slugs + TOC, bold/italic/strike/code/links/inline images/linked badges, ordered/unordered/nested/task lists with exact `checkbox_byte_offset`, all 5 GitHub Alerts, aligned GFM tables, fenced/indented code blocks, `<details>`/`<summary>`, footnotes, and `20,000` nested `> ` stack-safety test (`MAX_NESTING = 100`).
  - 50-edit randomized incremental re-parse parity test matching full `parse`.
  - Rich Diff alignment test covering unchanged, added, removed, same-kind `Modified` pairing, and empty-vs-new docs.
  - 1 MiB & 4 MiB automated RSS ceiling tests in `tests/memory_ceiling.rs`.

- [ ] **Step 2: Implement `parse.rs`, `shrink.rs`, `incremental.rs`, and `diff.rs`**
  - Ensure `InlineText` splits into `InlineSegment::Text` and `InlineSegment::Image` (never emitting `\u{FFFC}` into GPUI `StyledText`).
  - Compute 64-bit FNV-1a content hashes per top-level block; run recursive `shrink_to_fit()` on every parse / incremental update.

- [ ] **Step 3: Verify tests, clippy, fmt, and commit**
  - Run `cargo test -p graft-markdown -- --nocapture`, `cargo clippy -p graft-markdown --all-targets -- -D warnings`, `cargo fmt -p graft-markdown -- --check`.
  - Commit `feat(markdown): add pure-Rust GFM parser, incremental re-parse, Rich Diff aligner, and RSS tests`.

---

### Task 2: GPUI Virtualized Markdown Preview Renderer, `SHED_BLOCKS` Shedding & `MarkdownImageCache` Off-Screen Eviction

**Files:**
- Modify: `crates/app/Cargo.toml` (add `graft-markdown.workspace = true`, enable `jpeg`, `webp`, `gif` on `image = "0.25"`, add `resvg` / `usvg` / `tiny-skia` matching `Cargo.lock` versions under `gui` feature)
- Create: `crates/app/src/views/markdown/mod.rs` (`MarkdownViewMode`, `DiffMarkdownMode`, `MarkdownPreviewState`, `MarkdownRichDiffState`, `SHED_BLOCKS` / `NEAR_BLOCKS` cache shedding, block-level plain-text search, link/checkbox helpers)
- Create: `crates/app/src/views/markdown/images.rs` (`ImageSourceScope`, `ImageKey`, `ImageSlot`, `MarkdownImageCache` with repo-jail path security, off-thread raster + SVG decode capped at `MAX_IMAGE_FILE_BYTES = 8 MiB` / `MAX_IMAGE_DIM_PX = 1,920` / `MAX_SVG_BYTES = 256 KiB`, strict off-screen `window.drop_image(...)` eviction)
- Create: `crates/app/src/views/markdown/render.rs` (GPUI `list(ListState, ...)` + `IntScrollbar::vertical(&list_state)`, collapsible TOC sidebar, all `MdBlock` renderers, code-block Copy + `limn-hl` highlighting, GitHub Alerts, `<details>`, aligned GFM tables, Side-by-Side & Unified Rich Diff list renderers, right-click `"Copy Block Text"` / `"Copy Markdown Source"`)
- Modify: `crates/app/src/views/mod.rs` (declare `pub mod markdown;`)
- Modify: `locales/en.yml`, `locales/zh-CN.yml`

- [ ] **Step 1: Write failing unit tests in `markdown/images.rs` and `markdown/mod.rs`**
  - Path-traversal security (`../../outside.png`, absolute paths, `https://...` never read from disk).
  - 50-image (`1024×1024`) viewport scroll eviction test asserting retained `Ready` slots `<= 12`, evicted slots preserve `(width_px, height_px)` in `MetadataOnly`, and `evict_all` drops retained count to `0`.
  - 1,000-block `SHED_BLOCKS` shedding test asserting `code_hl_cache.len() <= visible_len + 2 * NEAR_BLOCKS`.

- [ ] **Step 2: Implement `markdown/{mod,images,render}.rs`**
  - Strictly obey `AGENTS.md` §5 (zero `.text_size(px(...))`, zero raw `.overflow_*_scroll()`, zero `icon_svg_sized(...)`, use `IntScrollbar::vertical` & `p.font`/`p.code_font`/`p.s`/`p.icon`).

- [ ] **Step 3: Verify tests, dual clippy, i18n, fmt, and commit**
  - Commit `feat(markdown-ui): add GPUI virtualized Markdown preview, SHED_BLOCKS shedding, and image eviction cache`.

---

### Task 3: Surface Integrations — Project Files (`Source | Split | Preview`), Diff (`Code Diff | Rich Diff`), and Revision Browser (`Source | Preview`)

**Files:**
- Modify: `crates/app/src/config.rs` (persist `markdown_view_mode: MarkdownViewMode` in `AppState`, default `Preview`)
- Modify: `crates/app/src/window_state.rs` (add `markdown_preview_states`, `markdown_image_cache`, `markdown_split_ratio`, `diff_markdown_mode`, `diff_markdown_rich`, `revision_browser.markdown_mode` & `markdown_preview`)
- Modify: `crates/app/src/views/project_files.rs` (integrate `Source | Split | Preview` segmented toggle, TOC toggle, auto-edit on `Split` with `120 ms` debounced incremental updates & scroll sync, task checkbox direct atomic write-through / live edit buffer toggle, block-level `Ctrl+F` in `Preview`)
- Modify: `crates/app/src/views/diff/mod.rs` & `crates/app/src/workbench.rs` (integrate single-file `Code Diff | Rich Diff` toggle for `.md` `<= 2 MiB` non-binary diffs, auto-exit `all_files_mode` when switching to Rich Diff, background parse + drop on tab/file close, `window.drop_image(...)` cleanup on tab close & repo switch)
- Modify: `crates/app/src/views/overlays.rs` (integrate Revision Browser `Source | Preview` toggle for `.md` files with `ImageSourceScope::Commit(oid)`)
- Modify: `locales/en.yml`, `locales/zh-CN.yml`

- [ ] **Step 1: Wire Project Files, Diff Rich Diff, and Revision Browser integrations**
- [ ] **Step 2: Run i18n check, dual clippy, and unit tests**
- [ ] **Step 3: Commit** `feat(app): wire Markdown Preview, Split live sync, Rich Diff, and Revision Browser preview`.

---

### Task 4: Static Guardrails, Live GPUI L3 Verification (`--verify-ui`) with Hard RSS Gate & Final Whole-Branch Review

**Files:**
- Modify: `crates/app/src/ui_verify.rs`
  - Extend `ui_and_gpui_safety_guardrails` to verify `crates/markdown/Cargo.toml` has `default-features = false` & zero WebView crates, and `crates/app/src/views/markdown/` uses GPUI `list(` + `IntScrollbar::vertical`.
  - Add **Scenario 21: Markdown Preview (`Source | Split | Preview` + TOC + local PNG + task checkbox + `1 MiB` 2,500-block doc scroll) + Rich Diff (Side-by-Side & Unified) + Hard RSS Gate** (`<= 30 MiB` peak RSS delta, `<= 160 MiB` debug / `<= 100 MiB` release post-close).

- [ ] **Step 1: Add static guardrails and Scenario 21 to `crates/app/src/ui_verify.rs`**
- [ ] **Step 2: Run full 7-command Graft quality gate**
- [ ] **Step 3: Commit** `test(verify-ui): add Markdown preview, Rich Diff, and 30 MiB RSS gate scenario`.
- [ ] **Step 4: Dispatch independent fresh reviewer subagent over full branch diff (`git diff 1c0ea1e..HEAD`), fix any Critical/Important findings, and re-run full verification gate.**
