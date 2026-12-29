# Tree-sitter Unified Syntax Highlighting & Memory Footprint Fix

**Date:** 2026-12-29
**Status:** Proposed (awaiting approval)
**Target Crate(s):** Workspace `Cargo.toml`, `graft-syntax`, `graft-app`

## 1. Intent & Why

Live macOS memory profiling (`footprint` + `MallocStackLogging=lite` + `malloc_history`) on Graft v0.1.8 revealed that opening the first syntax-highlighted file (even a 49-line `README.md`) causes `phys_footprint` to jump by **+90 MB** (`83 MB -> 173 MB`) and `Malloc Small` to jump by **+77 MB** (`36 MB -> 113 MB`).

Heap attribution showed **74.80 MB (68.8% of all tracked heap allocations)** came from two completely separate instances of `two_face::syntax::extra_newlines()` compiled with `syntect`'s `regex-fancy` backend:

- **37.40 MB**: `graft::views::diff::syntax::SYNTAX_SET` (initialized by `load_readonly_file_tab` / Diff / Merge)
- **37.40 MB**: `gpui_component::highlighter::syntect_backend::SYNTAXES` (initialized by `IntCodeEditor::set_highlighter`)

Although `two_face::syntax::extra_newlines()` deserialization itself is only ~1.90 MB, `regex-fancy` compiles TextMate grammar rules into permanent `regex-automata` Dense DFA / Thompson NFA tables (~35 MB per instance, especially for grammars like Markdown that embed sub-languages) that are never freed.

Additionally, opening a text file triggers redundant work: `load_readonly_file_tab` highlights the entire file into `CenterFileTab.content.syntax_lines`, and immediately afterward `workbench.rs` calls `sync_file_editor_for_view`, which loads the same file into `IntCodeEditor` and highlights it a second time while the fallback `syntax_lines` go unused.

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- Eliminate the ~75 MB `syntect` / `fancy-regex` DFA heap spike when opening files or viewing diffs.
- Consolidate all syntax highlighting (`IntCodeEditor`, Diff Viewer, 3-Way Merge, and read-only file fallback) onto a single `gpui-kit` / `gpui-component` Tree-sitter backend.
- Remove `syntect` and `two-face` from workspace dependencies completely.
- Eliminate duplicate syntax highlighting when opening text files backed by `IntCodeEditor`.
- Preserve theme-switching fidelity (light/dark themes resolve colors dynamically without re-parsing or stale colors).
- Add automated unit/regression tests and verify real-world memory reduction with `footprint` on macOS.

### Non-Goals
- Adding LSP, semantic tokens, or structural AST editing features.
- Supporting all 200+ TextMate languages out of the box (unlisted languages cleanly fall back to plain text).
- Changing GPUI glyph atlas, `InstanceBufferPool`, or commit-log paging architecture (separate follow-up work if needed).

### Anti-Goals
- Introducing two parallel highlighting engines or retaining `syntect` as a fallback.
- Breaking `macos-latest` or `windows-latest` CI builds (`cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`, `--smoke-test`).
- Bloating compile time and binary size by bundling dozens of unused grammars.

## 3. Constraints

- **Cross-platform:** Must build and pass CI on both `macos-latest` and `windows-latest` (`.github/workflows/ci.yml`).
- **Dependency version:** Reuse `gpui-kit 1.1.0` / `gpui-component 1.1.0` already in `Cargo.lock` without upgrading GPUI.
- **Line-oriented Diff/Merge API:** `crates/app/src/views/diff/syntax.rs` must continue providing `highlight_text_lines`, `build_diff_syntax_cache`, `resolve_captures_style`, and `compose_line_highlights` cleanly for Diff (`unified.rs`, `side_by_side.rs`), Merge (`merge.rs`), and read-only file fallback (`project_files.rs`), while respecting `graft_syntax::should_highlight` size/line guards.

## 4. Approaches Considered

### Approach A: Curated Tree-sitter Language Set via `gpui-kit` (Selected)
- Switch `gpui-kit` in workspace `Cargo.toml` from `syntect` to `tree-sitter` plus curated language features matching `graft-syntax` (~19 common languages: `rust`, `java`, `typescript`, `tsx`, `javascript`, `python`, `go`, `c`, `cpp`, `html`, `css`, `yaml`, `toml`, `markdown`, `markdown-inline`, `bash`, `kotlin`, `sql`, `diff`; `json` is built into `tree-sitter`).
- Remove `syntect` and `two-face` from workspace and `graft-app` dependencies.
- Rewrite `crates/app/src/views/diff/syntax.rs` to use `gpui_kit::component::highlighter::SyntaxHighlighter` (sharing `LanguageRegistry` with `IntCodeEditor`).
- Stop eagerly running `highlight_text_lines` in `load_readonly_file_tab` when the file will be rendered by `IntCodeEditor`; only compute `syntax_lines` lazily if the non-editor fallback renderer is actually used.
- **Trade-offs:** Fastest build times, smallest binary size increase, and complete elimination of the ~75 MB DFA heap bloat. Niche languages (Ruby, PHP, Swift, C#, Zig, etc.) fall back to plain text until added as a one-line feature flag.

### Approach B: Full `gpui-kit/tree-sitter-languages` Bundle (Rejected)
- Same architecture as Approach A, but enables all ~34 grammars via `tree-sitter-languages`.
- **Trade-offs:** Broadest out-of-the-box language coverage, at the cost of significantly slower cold builds and a larger release binary for grammars rarely needed in typical workflows.

### Approach C: Keep `syntect`, Deduplicate `SyntaxSet` Only (Rejected)
- Reuse a single `two_face::syntax::extra_newlines()` instance across the process.
- **Trade-offs:** Cuts ~37 MB immediately with minimal diff, but still leaves ~37 MB of permanent `fancy-regex` DFA tables in memory on first file open, failing the goal of a permanent root-cause fix.

## 5. Design Decisions

1. **Dependencies (`Cargo.toml` & `crates/app/Cargo.toml`)**
   - Replace `"syntect"` in `gpui-kit` features with:
     - `"tree-sitter"` (includes `json` and `plain`)
     - `"tree-sitter-rust"`, `"tree-sitter-java"`, `"tree-sitter-typescript"`, `"tree-sitter-tsx"`, `"tree-sitter-javascript"`, `"tree-sitter-python"`, `"tree-sitter-go"`, `"tree-sitter-c"`, `"tree-sitter-cpp"`, `"tree-sitter-html"`, `"tree-sitter-css"`, `"tree-sitter-yaml"`, `"tree-sitter-toml"`, `"tree-sitter-markdown"`, `"tree-sitter-markdown-inline"`, `"tree-sitter-bash"`, `"tree-sitter-kotlin"`, `"tree-sitter-sql"`, `"tree-sitter-diff"`.
   - Remove `syntect` and `two-face` from `[workspace.dependencies]` and `crates/app/Cargo.toml`.
   - Add `LanguageId::Sql` (`.sql`) and `tsx` distinction if needed in `graft-syntax` so SQL files (like migration scripts) highlight properly.

2. **Unified Highlighting Engine (`crates/app/src/views/diff/syntax.rs`)**
   - Remove `SYNTAX_SET`, `find_syntax`, and `map_textmate_scope`.
   - Use `gpui_kit::component::highlighter::SyntaxHighlighter::new(lang_name)` + `highlighter.update(None, &rope, Some(budget))` inside `highlight_text_lines`.
   - Extract per-line highlight spans cleanly across newline boundaries while keeping theme independence (either resolving capture names via a lightweight `HighlightStyleResolver` adapter or using `SyntaxHighlighter`'s capture/style pipeline so light/dark theme switches stay accurate).
   - Keep `should_highlight(text)` guard (`MAX_HIGHLIGHT_FILE_BYTES`, `MAX_HIGHLIGHT_LINE_BYTES`) and bounded parse timeout so malformed/minified files cannot stall the background worker.

3. **Eliminating Redundant File-Tab Highlighting (`crates/app/src/views/project_files.rs`)**
   - In `load_readonly_file_tab`, leave `syntax_lines` empty by default (no eager full-file parse on file open), because `workbench.rs` immediately binds active text tabs to `IntCodeEditor` (`sync_file_editor_for_view`).
   - Only populate `syntax_lines` if a tab actually renders through the non-editor fallback path (e.g., when another file has unsaved edits in `self.file_editor`), or compute it lazily on fallback.

4. **Verification Plan**
   - Existing unit tests in `graft-syntax` and `graft-app` (`--features gui`) plus new unit tests verifying Tree-sitter highlighting output for Rust, Markdown, Java, and SQL, and verifying no `syntect`/`two-face` dependency remains.
   - `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p graft-app --features gui --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p graft-app --features gui`, and `--smoke-test`.
   - Rebuild and measure with `footprint` on macOS opening `README.md`, `pom.xml`, and `Repository Diff` in `cj-chain-ai-parent`, confirming `Malloc Small` no longer jumps by ~75 MB.

## 6. Left to the Builder

- Exact implementation details of mapping `SyntaxHighlighter::styles()` (or capture extraction) to per-line `LineCaptures` / `Vec<(Range<usize>, SharedString)>` without re-parsing on theme switch.
- Checking whether `gpui-component` already re-exports `ropey::Rope` (or adding `ropey` as a direct dependency of `graft-app` if needed by `SyntaxHighlighter::update`).
- Updating any doc comments mentioning `syntect` (e.g. `merge.rs:99`).
