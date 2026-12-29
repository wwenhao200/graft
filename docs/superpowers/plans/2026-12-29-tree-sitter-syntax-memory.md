# Tree-sitter Unified Syntax Highlighting & Memory Footprint Fix Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace both duplicate `syntect` + `two-face` (`regex-fancy`) highlighters with a single curated `gpui-kit` Tree-sitter backend and remove redundant read-only file pre-highlighting so opening files/diffs no longer spikes heap memory by ~75 MB.

**Architecture:** `gpui-kit 1.1.0` switches from its `syntect` feature to `tree-sitter` plus 19 curated language grammar features (`json` is built into `tree-sitter`), removing `syntect` and `two-face` from the workspace entirely. `crates/app/src/views/diff/syntax.rs` delegates per-line highlighting to `gpui_kit::component::highlighter::SyntaxHighlighter` (sharing `LanguageRegistry` with `IntCodeEditor`), and `crates/app/src/views/project_files.rs` skips eager `syntax_lines` computation in `load_readonly_file_tab` because active text tabs render via `IntCodeEditor`.

**Tech Stack:** Rust (2024 edition), `gpui-kit 1.1.0` (`tree-sitter` + curated `tree-sitter-*` features), `gpui-component 1.1.0` (`SyntaxHighlighter`), `ropey`, macOS `footprint` for live memory verification.

**Spec:** `docs/superpowers/specs/2026-12-29-tree-sitter-syntax-memory-design.md`

## Global Constraints

- Must build and pass CI on both `macos-latest` and `windows-latest` (`.github/workflows/ci.yml`: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p graft-app --features gui --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p graft-app --features gui`, `cargo run -p graft-app --features gui -- --smoke-test`).
- Reuse `gpui-kit 1.1.0` / `gpui-component 1.1.0` already locked in `Cargo.lock`; do not upgrade GPUI.
- Completely remove `syntect` and `two-face` from workspace and `graft-app` dependencies (`cargo tree -p graft-app --features gui` must show zero matches for `syntect`, `two-face`, and `fancy-regex`).
- Preserve theme-switching fidelity: cached per-line captures must remain theme-independent so `resolve_captures_style(caps, theme)` reflects light/dark theme switches without re-parsing.
- Preserve `graft_syntax::should_highlight` guards (`MAX_HIGHLIGHT_FILE_BYTES = 2 MiB`, `MAX_HIGHLIGHT_LINE_BYTES = 8 KiB`) and bounded Tree-sitter parse timeout so malformed/minified files cannot stall background workers.
- Full English Apache-2.0 repo: all code, comments, and commit messages in English.

## Review Focus

1. **Multi-byte UTF-8 lines (e.g., Chinese Markdown tables in `README.md`)**: byte-offset splitting from whole-document Tree-sitter spans into per-line ranges must produce valid UTF-8 char boundaries strictly within `0..trimmed_len` and never panic in `StyledText`.
2. **Multi-line tokens (block comments `/* ... */`, Markdown fenced code blocks)**: a single highlight span crossing `\n` must be split cleanly at each line boundary so every covered line receives its own local range.
3. **CRLF (`\r\n`) line endings**: per-line highlight ranges must be clamped to exclude trailing `\r` and `\n`, matching `lines` in Diff/Merge/FileViewer.
4. **Oversized or minified files & unknown languages**: inputs failing `should_highlight` or mapped to `LanguageId::PlainText` must return `Vec::new()` immediately without initializing a parser.
5. **Fallback read-only file renderer (when another file has unsaved edits in `self.file_editor`)**: skipping eager `syntax_lines` in `load_readonly_file_tab` must not break or crash the fallback `uniform_list` / `soft_wrap` renderer when `editor_backed == false`.

---

## File Map

- Modify: `crates/syntax/src/lib.rs` — Add `LanguageId::Sql` (`.sql` -> `"sql"`) and unit test coverage.
- Modify: `Cargo.toml` — Remove `syntect` and `two-face` from `[workspace.dependencies]`; switch `gpui-kit` features from `"syntect"` to `"tree-sitter"` + 19 curated language features; add `ropey` if not re-exported by `gpui-kit`.
- Modify: `crates/app/Cargo.toml` — Remove `syntect` and `two-face` optional deps and `gui` feature entries; add `ropey` if needed.
- Modify: `crates/app/src/views/diff/syntax.rs` — Replace `syntect`/`two-face` implementation with `gpui_kit::component::highlighter::SyntaxHighlighter`, preserve theme-independent per-line `LineCaptures`, and add unit tests covering Review Focus items 1–4.
- Modify: `crates/app/src/views/merge.rs` — Update doc comment at line 99 (`syntect` -> `tree-sitter`) and ensure `LineCaptures` type compatibility.
- Modify: `crates/app/src/views/project_files.rs` — Stop eagerly running `highlight_text_lines` in `load_readonly_file_tab`, handle empty `syntax_lines` cleanly in fallback rendering (or compute lazily on fallback), and add unit test covering Review Focus item 5.

---

### Task 1: Add `LanguageId::Sql` to `graft-syntax`

**Files:**
- Modify: `crates/syntax/src/lib.rs`
- Test: `crates/syntax/src/lib.rs` (`mod tests`)

**Interfaces:**
- Consumes: existing `LanguageId`, `detect_language` in `crates/syntax/src/lib.rs`
- Produces: `LanguageId::Sql` with `display_name() -> "SQL"`, `gpui_language_name() -> Some("sql")`, and `.sql` extension detection in `detect_language`.

- [ ] **Step 1: Write the failing test in `crates/syntax/src/lib.rs`**

Add a unit test in `crates/syntax/src/lib.rs` asserting:
- `detect_language(Path::new("V2__add_internal_contact_table.sql"), None) == LanguageId::Sql`
- `LanguageId::Sql.display_name() == "SQL"`
- `LanguageId::Sql.gpui_language_name() == Some("sql")`

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p graft-syntax detects_sql`
Expected: FAIL with `no variant or associated item named 'Sql' found for enum 'LanguageId'`.

- [ ] **Step 3: Implement `LanguageId::Sql` in `crates/syntax/src/lib.rs`**

Add `Sql` variant to `LanguageId`, map `"SQL"` in `display_name`, `Some("sql")` in `gpui_language_name`, and `"sql" => LanguageId::Sql` in `detect_language`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p graft-syntax`
Expected: PASS (all `graft-syntax` tests green).

- [ ] **Step 5: Commit**

```bash
git add crates/syntax/src/lib.rs
git commit -m "feat(syntax): add SQL language detection for Tree-sitter highlighting"
```

---

### Task 2: Switch Workspace Dependencies from `syntect`/`two-face` to Curated `gpui-kit` Tree-sitter

**Files:**
- Modify: `Cargo.toml`
- Modify: `crates/app/Cargo.toml`
- Modify: `Cargo.lock` (regenerated by Cargo)

**Interfaces:**
- Consumes: `gpui-kit 1.1.0` feature flags verified from registry (`tree-sitter`, `tree-sitter-rust`, `tree-sitter-java`, `tree-sitter-typescript`, `tree-sitter-tsx`, `tree-sitter-javascript`, `tree-sitter-python`, `tree-sitter-go`, `tree-sitter-c`, `tree-sitter-cpp`, `tree-sitter-html`, `tree-sitter-css`, `tree-sitter-yaml`, `tree-sitter-toml`, `tree-sitter-markdown`, `tree-sitter-markdown-inline`, `tree-sitter-bash`, `tree-sitter-kotlin`, `tree-sitter-sql`, `tree-sitter-diff`)
- Produces: `gpui_kit::component::highlighter::SyntaxHighlighter` and `gpui_kit::component::highlighter::LanguageRegistry` enabled under `graft-app`'s `gui` feature; zero `syntect` or `two-face` dependencies in the workspace.

- [ ] **Step 1: Update `Cargo.toml` and `crates/app/Cargo.toml`**

1. In root `Cargo.toml`:
   - Remove `syntect = ...` and `two-face = ...` from `[workspace.dependencies]`.
   - Change `gpui-kit` features from `["gpui-pre", "component", "assets", "syntect"]` to:
     ```toml
     gpui-kit = { version = "1.1.0", default-features = false, features = [
         "gpui-pre",
         "component",
         "assets",
         "tree-sitter",
         "tree-sitter-rust",
         "tree-sitter-java",
         "tree-sitter-typescript",
         "tree-sitter-tsx",
         "tree-sitter-javascript",
         "tree-sitter-python",
         "tree-sitter-go",
         "tree-sitter-c",
         "tree-sitter-cpp",
         "tree-sitter-html",
         "tree-sitter-css",
         "tree-sitter-yaml",
         "tree-sitter-toml",
         "tree-sitter-markdown",
         "tree-sitter-markdown-inline",
         "tree-sitter-bash",
         "tree-sitter-kotlin",
         "tree-sitter-sql",
         "tree-sitter-diff",
     ] }
     ```
   - Check whether `gpui_kit::component::input::Rope` (or `gpui_kit::component::Rope`) is re-exported; if not, add `ropey` matching the version already in `Cargo.lock` to `[workspace.dependencies]` and `crates/app/Cargo.toml` (under `gui` feature).
2. In `crates/app/Cargo.toml`:
   - Remove `"dep:syntect"` and `"dep:two-face"` from the `gui` feature list, and remove `syntect` and `two-face` from `[dependencies]`.

- [ ] **Step 2: Verify dependency tree has zero `syntect` / `two-face` / `fancy-regex`**

Run: `cargo tree -p graft-app --features gui -i syntect` (and same for `two-face`, `fancy-regex`)
Expected: each returns an error stating package ID specification did not match any packages (confirming complete removal). Note: `cargo check -p graft-app --features gui` will still fail at `crates/app/src/views/diff/syntax.rs` until Task 3 rewrites it.

- [ ] **Step 3: Do not commit broken build yet — proceed directly into Task 3 or commit Task 2 + Task 3 together once `graft-app` compiles cleanly.**

---

### Task 3: Rewrite `diff/syntax.rs` to Use `gpui-kit` `SyntaxHighlighter`

**Files:**
- Modify: `crates/app/src/views/diff/syntax.rs`
- Modify: `crates/app/src/views/merge.rs` (doc comment at line 99 only, plus any `LineCaptures` import check)
- Test: `crates/app/src/views/diff/syntax.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `gpui_kit::component::highlighter::SyntaxHighlighter`, `graft_syntax::{LanguageId, should_highlight}`, `Theme`
- Produces:
  - `pub(crate) type LineCaptures = Vec<(Range<usize>, SharedString)>;` (or `Vec<(Range<usize>, &'static str)>` if interned; `SharedString` avoids any static table while remaining cheap `Arc`-like cloneable)
  - `pub(crate) fn highlight_text_lines(text: &str, lang: LanguageId) -> Vec<LineCaptures>`
  - `pub(crate) fn build_diff_syntax_cache(old_text: &str, new_text: &str, lang: LanguageId) -> DiffSyntaxCache`
  - `pub(crate) fn resolve_captures_style(caps: &[(Range<usize>, SharedString)], theme: &Theme) -> Vec<(Range<usize>, HighlightStyle)>`

**Implementation Notes (Capture Extraction & Line Splitting):**
- `SyntaxHighlighter::styles(&range, resolver)` accepts any `&dyn gpui_base::input::HighlightStyleResolver` (check its exact path in `gpui_kit` / `gpui_component`). To keep `LineCaptures` theme-independent (so switching light/dark themes works without re-parsing), inspect `SyntaxHighlighter` in `gpui-component-1.1.0/src/highlighter/highlighter.rs`:
  - Either use a tiny local `HighlightStyleResolver` that assigns each unique capture name a synthetic index encoded in `HighlightStyle` (e.g., recording names in a `RefCell<Vec<SharedString>>` and encoding the index into a `HighlightStyle` field or alpha/hue slot) so `styles()` returns the exact resolved non-overlapping capture ranges, **or** query `LanguageRegistry::singleton()` / `SyntaxHighlighter` directly if a capture-name accessor exists.
  - Convert whole-document byte ranges `(doc_start..doc_end, capture_name)` into per-line local byte ranges `Vec<LineCaptures>` in a single linear pass over line byte offsets `(line_start, line_trimmed_end)`:
    - For each line, intersect spans overlapping `line_start..line_trimmed_end`, subtract `line_start`, clamp to `0..trimmed_len`, and merge adjacent spans with identical capture names.
    - This naturally handles multi-line tokens (block comments, fenced code blocks), CRLF (`\r\n` excluded from `line_trimmed_end`), and multi-byte UTF-8 characters (all byte offsets come from Tree-sitter UTF-8 byte indices).
  - Pass a bounded parse timeout (e.g., `Some(Duration::from_millis(250))`) to `highlighter.update(None, &rope, timeout)`.

- [ ] **Step 1: Write unit tests in `crates/app/src/views/diff/syntax.rs` covering all Review Focus cases**

Add `#[cfg(test)] mod tests` with tests:
1. `highlights_rust_java_markdown_and_sql`: verifies non-empty capture spans for small Rust (`fn main() { let x = 42; }`), Java (`public class A { int n = 1; }`), Markdown (`# Title\n\n```bash\necho hi\n````), and SQL (`SELECT id FROM users WHERE active = 1;`).
2. `handles_multibyte_utf8_and_crlf_line_splitting`: tests Chinese Markdown + `\r\n` line endings; asserts every returned `(range, _)` satisfies `range.start < range.end && range.end <= line.len()` and `line.is_char_boundary(range.start) && line.is_char_boundary(range.end)`.
3. `splits_multiline_tokens_across_lines`: tests a multi-line Rust block comment `/* line1\nline2\n*/\nfn f() {}`; asserts both line 0 and line 1 receive comment captures within their own line lengths.
4. `skips_plain_text_empty_and_oversized_lines`: asserts `highlight_text_lines("", LanguageId::Rust)`, `highlight_text_lines("hello", LanguageId::PlainText)`, and a line exceeding `MAX_HIGHLIGHT_LINE_BYTES` all return empty `Vec`.

- [ ] **Step 2: Rewrite `highlight_text_lines` and `resolve_captures_style` in `crates/app/src/views/diff/syntax.rs`**

Remove `SYNTAX_SET`, `find_syntax`, `map_textmate_scope`, and all `syntect` imports; implement the Tree-sitter `SyntaxHighlighter` pipeline and line splitter described above. Update the doc comment in `crates/app/src/views/merge.rs:99` from `syntect` to `tree-sitter`.

- [ ] **Step 3: Run tests and clippy on `graft-app`**

Run: `cargo test -p graft-app --features gui views::diff::syntax::tests`
Expected: PASS (all 4 new tests green).

Run: `cargo clippy -p graft-app --features gui --all-targets -- -D warnings`
Expected: exit 0 with zero warnings.

- [ ] **Step 4: Commit Task 2 + Task 3 together**

```bash
git add Cargo.toml Cargo.lock crates/app/Cargo.toml crates/app/src/views/diff/syntax.rs crates/app/src/views/merge.rs
git commit -m "perf(syntax): replace dual syntect backends with unified gpui-kit Tree-sitter"
```

---

### Task 4: Remove Redundant Eager Pre-Highlighting in `project_files.rs` & Full Verification

**Files:**
- Modify: `crates/app/src/views/project_files.rs`
- Test: `crates/app/src/views/project_files.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `highlight_text_lines` from `crates/app/src/views/diff/syntax.rs`
- Produces: `load_readonly_file_tab(repo_root: &Path, rel_path: &str) -> CenterFileTab` returning `FileViewerContent::Text` with `syntax_lines: Vec::new()` (no eager full-file Tree-sitter parse on open when `IntCodeEditor` will own rendering).

- [ ] **Step 1: Write the failing test in `crates/app/src/views/project_files.rs`**

Add a unit test `load_readonly_file_tab_defers_syntax_highlighting` that writes a small Rust file (`fn main() {}\n`) to a temp dir, calls `load_readonly_file_tab(&tmp, "main.rs")`, and asserts:
- `tab.language == LanguageId::Rust`
- `matches!(tab.content, FileViewerContent::Text { ref lines, ref syntax_lines, total_lines: 1, truncated: false } if lines.len() == 1 && syntax_lines.is_empty())`

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p graft-app --features gui load_readonly_file_tab_defers_syntax_highlighting`
Expected: FAIL because `syntax_lines` is currently eagerly populated with 1 element.

- [ ] **Step 3: Update `load_readonly_file_tab` in `crates/app/src/views/project_files.rs`**

Remove the eager `highlight_text_lines(&highlight_input, language)` call in `load_readonly_file_tab` and set `syntax_lines: Vec::new()`. Confirm the fallback renderer (`!editor_backed` branch in `render_file_viewer_pane`) safely handles empty `syntax_lines` via `syntax_lines.get(idx)...unwrap_or_default()` (already safe; verify no unused-import warning on `highlight_text_lines` — remove the unused import from `project_files.rs` if no longer called there).

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p graft-app --features gui views::project_files::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/views/project_files.rs
git commit -m "perf(files): skip redundant eager syntax highlighting in load_readonly_file_tab"
```

- [ ] **Step 6: Run full CI gate locally**

Run all commands from `.github/workflows/ci.yml`:
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p graft-app --features gui --all-targets -- -D warnings
cargo test --workspace
cargo test -p graft-app --features gui
cargo run -p graft-app --features gui -- --smoke-test
```
Expected: all 6 commands exit 0.

- [ ] **Step 7: Live macOS `footprint` memory verification**

Build release binary (`cargo build --release -p graft-app --features gui`), launch against `/Users/dile/code/javacode/cj-chain-ai-parent`, record `footprint -p <pid>` at:
1. Initial Git Log baseline
2. After opening `README.md` (49 lines)
3. After opening `pom.xml` (195 lines) and `Repository Diff`

Expected: `Malloc Small` increase on opening `README.md` drops from **+77 MB** (`36 MB -> 113 MB`) to **< 15 MB**, and total `phys_footprint` stays well below the previous `173–226 MB` range. Report exact before/after numbers to the user.
