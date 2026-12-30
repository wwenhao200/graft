// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Ultra-low-memory lexical syntax highlighting powered by `limn-hl` (MIT, zero dependencies)
//! with compact flat-array per-line token storage and sparse checkpoint-resumable scanning.

use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;

pub use limn::{Checkpoint, KIND_COUNT, TokenKind};

/// Maximum single-line byte length before disabling syntax highlighting (protects against minified files).
pub const MAX_HIGHLIGHT_LINE_BYTES: usize = 8 * 1024;
/// Maximum file size (2 MiB) eligible for syntax highlighting.
pub const MAX_HIGHLIGHT_FILE_BYTES: usize = 2 * 1024 * 1024;
/// Number of lines between saved incremental scanner checkpoints.
const CHECKPOINT_STRIDE_LINES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Jsx,
    Python,
    Java,
    Go,
    C,
    Cpp,
    Html,
    Css,
    Scss,
    Json,
    Yaml,
    Toml,
    Markdown,
    Bash,
    Vue,
    Kotlin,
    Sql,
    Xml,
    Diff,
    Dockerfile,
    Makefile,
    Ini,
    Swift,
    CSharp,
    Php,
    Ruby,
    Zig,
    Lua,
    Scala,
    Dart,
    Proto,
    GraphQl,
    PlainText,
}

impl LanguageId {
    pub fn display_name(self) -> &'static str {
        match self {
            LanguageId::Rust => "Rust",
            LanguageId::TypeScript => "TypeScript",
            LanguageId::Tsx => "TSX",
            LanguageId::JavaScript => "JavaScript",
            LanguageId::Jsx => "JSX",
            LanguageId::Python => "Python",
            LanguageId::Java => "Java",
            LanguageId::Go => "Go",
            LanguageId::C => "C",
            LanguageId::Cpp => "C++",
            LanguageId::Html => "HTML",
            LanguageId::Css => "CSS",
            LanguageId::Scss => "SCSS",
            LanguageId::Json => "JSON",
            LanguageId::Yaml => "YAML",
            LanguageId::Toml => "TOML",
            LanguageId::Markdown => "Markdown",
            LanguageId::Bash => "Shell",
            LanguageId::Vue => "Vue",
            LanguageId::Kotlin => "Kotlin",
            LanguageId::Sql => "SQL",
            LanguageId::Xml => "XML",
            LanguageId::Diff => "Diff",
            LanguageId::Dockerfile => "Dockerfile",
            LanguageId::Makefile => "Makefile",
            LanguageId::Ini => "INI",
            LanguageId::Swift => "Swift",
            LanguageId::CSharp => "C#",
            LanguageId::Php => "PHP",
            LanguageId::Ruby => "Ruby",
            LanguageId::Zig => "Zig",
            LanguageId::Lua => "Lua",
            LanguageId::Scala => "Scala",
            LanguageId::Dart => "Dart",
            LanguageId::Proto => "Protobuf",
            LanguageId::GraphQl => "GraphQL",
            LanguageId::PlainText => "Text",
        }
    }

    /// Canonical lowercase language identifier used by `EditorState::set_highlighter`.
    pub fn gpui_language_name(self) -> Option<&'static str> {
        match self {
            LanguageId::Rust => Some("rust"),
            LanguageId::TypeScript => Some("typescript"),
            LanguageId::Tsx => Some("tsx"),
            LanguageId::JavaScript => Some("javascript"),
            LanguageId::Jsx => Some("jsx"),
            LanguageId::Python => Some("python"),
            LanguageId::Java => Some("java"),
            LanguageId::Go => Some("go"),
            LanguageId::C => Some("c"),
            LanguageId::Cpp => Some("cpp"),
            LanguageId::Html => Some("html"),
            LanguageId::Css => Some("css"),
            LanguageId::Scss => Some("scss"),
            LanguageId::Json => Some("json"),
            LanguageId::Yaml => Some("yaml"),
            LanguageId::Toml => Some("toml"),
            LanguageId::Markdown => Some("markdown"),
            LanguageId::Bash => Some("bash"),
            LanguageId::Vue => Some("vue"),
            LanguageId::Kotlin => Some("kotlin"),
            LanguageId::Sql => Some("sql"),
            LanguageId::Xml => Some("xml"),
            LanguageId::Diff => Some("diff"),
            LanguageId::Dockerfile => Some("dockerfile"),
            LanguageId::Makefile => Some("makefile"),
            LanguageId::Ini => Some("ini"),
            LanguageId::Swift => Some("swift"),
            LanguageId::CSharp => Some("csharp"),
            LanguageId::Php => Some("php"),
            LanguageId::Ruby => Some("ruby"),
            LanguageId::Zig => Some("zig"),
            LanguageId::Lua => Some("lua"),
            LanguageId::Scala => Some("scala"),
            LanguageId::Dart => Some("dart"),
            LanguageId::Proto => Some("proto"),
            LanguageId::GraphQl => Some("graphql"),
            LanguageId::PlainText => None,
        }
    }

    /// Parse a canonical language name or common alias back into `LanguageId`.
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => LanguageId::Rust,
            "typescript" | "ts" => LanguageId::TypeScript,
            "tsx" => LanguageId::Tsx,
            "javascript" | "js" => LanguageId::JavaScript,
            "jsx" => LanguageId::Jsx,
            "python" | "py" => LanguageId::Python,
            "java" => LanguageId::Java,
            "go" | "golang" => LanguageId::Go,
            "c" => LanguageId::C,
            "cpp" | "c++" | "cxx" => LanguageId::Cpp,
            "html" | "htm" => LanguageId::Html,
            "css" => LanguageId::Css,
            "scss" | "sass" => LanguageId::Scss,
            "json" | "jsonc" => LanguageId::Json,
            "yaml" | "yml" => LanguageId::Yaml,
            "toml" => LanguageId::Toml,
            "markdown" | "md" => LanguageId::Markdown,
            "bash" | "sh" | "zsh" | "shell" => LanguageId::Bash,
            "vue" => LanguageId::Vue,
            "kotlin" | "kt" => LanguageId::Kotlin,
            "sql" => LanguageId::Sql,
            "xml" | "svg" | "xhtml" => LanguageId::Xml,
            "diff" | "patch" => LanguageId::Diff,
            "dockerfile" | "docker" => LanguageId::Dockerfile,
            "makefile" | "make" => LanguageId::Makefile,
            "ini" | "properties" | "conf" | "cfg" => LanguageId::Ini,
            "swift" => LanguageId::Swift,
            "csharp" | "cs" | "c#" => LanguageId::CSharp,
            "php" => LanguageId::Php,
            "ruby" | "rb" => LanguageId::Ruby,
            "zig" => LanguageId::Zig,
            "lua" => LanguageId::Lua,
            "scala" => LanguageId::Scala,
            "dart" => LanguageId::Dart,
            "proto" | "protobuf" => LanguageId::Proto,
            "graphql" | "gql" => LanguageId::GraphQl,
            _ => LanguageId::PlainText,
        }
    }

    /// Lazily resolve the `limn` grammar for this language without initializing unused grammars.
    fn grammar(self) -> Option<&'static limn::Grammar> {
        Some(match self {
            LanguageId::Rust => limn::lang::rs(),
            LanguageId::TypeScript => limn::lang::ts(),
            LanguageId::Tsx => limn::lang::tsx(),
            LanguageId::JavaScript => limn::lang::js(),
            LanguageId::Jsx => limn::lang::jsx(),
            LanguageId::Python => limn::lang::py(),
            LanguageId::Java => limn::lang::java(),
            LanguageId::Go => limn::lang::go(),
            LanguageId::C => limn::lang::c(),
            LanguageId::Cpp => limn::lang::cpp(),
            LanguageId::Html => limn::lang::html(),
            LanguageId::Css => limn::lang::css(),
            LanguageId::Scss => limn::lang::scss(),
            LanguageId::Json => limn::lang::json(),
            LanguageId::Yaml => limn::lang::yaml(),
            LanguageId::Toml => limn::lang::toml(),
            LanguageId::Markdown => limn::lang::md(),
            LanguageId::Bash => limn::lang::bash(),
            LanguageId::Vue => limn::lang::vue(),
            LanguageId::Kotlin => limn::lang::kt(),
            LanguageId::Sql => limn::lang::sql(),
            LanguageId::Xml => limn::lang::xml(),
            LanguageId::Diff => limn::lang::diff(),
            LanguageId::Dockerfile => limn::lang::docker(),
            LanguageId::Makefile => limn::lang::make(),
            LanguageId::Ini => limn::lang::ini(),
            LanguageId::Swift => limn::lang::swift(),
            LanguageId::CSharp => limn::lang::cs(),
            LanguageId::Php => limn::lang::php(),
            LanguageId::Ruby => limn::lang::rb(),
            LanguageId::Zig => limn::lang::zig(),
            LanguageId::Lua => limn::lang::lua(),
            LanguageId::Scala => limn::lang::scala(),
            LanguageId::Dart => limn::lang::dart(),
            LanguageId::Proto => limn::lang::proto(),
            LanguageId::GraphQl => limn::lang::graphql(),
            LanguageId::PlainText => return None,
        })
    }

    /// Host languages that embed sub-languages (HTML `<script>`/`<style>`, Vue SFCs, Markdown fenced blocks).
    fn needs_embedded_registry(self) -> bool {
        matches!(
            self,
            LanguageId::Html | LanguageId::Vue | LanguageId::Markdown
        )
    }
}

/// Curated lazy registry for embedded code regions (Markdown code fences, HTML/Vue `<script>`/`<style>`),
/// avoiding eager initialization of all 180+ `limn-hl` grammars.
fn embedded_registry() -> &'static limn::Registry {
    static REG: OnceLock<limn::Registry> = OnceLock::new();
    REG.get_or_init(|| {
        limn::Registry::new([
            limn::lang::rs().clone(),
            limn::lang::ts().clone(),
            limn::lang::tsx().clone(),
            limn::lang::js().clone(),
            limn::lang::jsx().clone(),
            limn::lang::py().clone(),
            limn::lang::java().clone(),
            limn::lang::go().clone(),
            limn::lang::c().clone(),
            limn::lang::cpp().clone(),
            limn::lang::html().clone(),
            limn::lang::css().clone(),
            limn::lang::scss().clone(),
            limn::lang::json().clone(),
            limn::lang::yaml().clone(),
            limn::lang::toml().clone(),
            limn::lang::bash().clone(),
            limn::lang::kt().clone(),
            limn::lang::sql().clone(),
            limn::lang::xml().clone(),
            limn::lang::diff().clone(),
        ])
    })
}

/// Map a `limn::TokenKind` to the corresponding `gpui-component` `SyntaxColors` capture key.
#[inline]
pub const fn token_kind_capture_name(kind: TokenKind) -> &'static str {
    match kind {
        TokenKind::Plain => "",
        TokenKind::Keyword => "keyword",
        TokenKind::Type => "type",
        TokenKind::Constant => "constant",
        TokenKind::Number => "number",
        TokenKind::String => "string",
        TokenKind::Escape => "string.escape",
        TokenKind::Comment => "comment",
        TokenKind::Func => "function",
        TokenKind::Variable => "variable",
        TokenKind::Property => "property",
        TokenKind::Operator => "operator",
        TokenKind::Punctuation => "punctuation",
        TokenKind::Section => "title",
        TokenKind::Inserted => "string",
        TokenKind::Deleted => "keyword",
        TokenKind::Error => "tag",
    }
}

/// Compact 6-byte (8-byte aligned) line-local syntax token span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactToken {
    pub start: u16,
    pub end: u16,
    pub kind: TokenKind,
}

impl CompactToken {
    #[inline]
    pub const fn byte_range(self) -> Range<usize> {
        (self.start as usize)..(self.end as usize)
    }
}

/// Flat, ultra-low-memory per-line highlight table backed by only two contiguous allocations
/// (`line_starts` + `tokens`) instead of one `Vec` per line and 40-byte `SharedString` tuples.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HighlightedLines {
    /// `line_starts[line]..line_starts[line + 1]` indexes `tokens` for 0-based `line`.
    line_starts: Vec<u32>,
    tokens: Vec<CompactToken>,
}

impl HighlightedLines {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.line_starts.len() <= 1
    }

    /// Number of highlighted lines stored.
    #[inline]
    pub fn len(&self) -> usize {
        self.line_starts.len().saturating_sub(1)
    }

    /// Return the compact token slice for 0-based `line_idx` (empty slice if out of bounds).
    #[inline]
    pub fn line(&self, line_idx: usize) -> &[CompactToken] {
        let Some(&start) = self.line_starts.get(line_idx) else {
            return &[];
        };
        let Some(&end) = self.line_starts.get(line_idx + 1) else {
            return &[];
        };
        self.tokens
            .get((start as usize)..(end as usize))
            .unwrap_or(&[])
    }

    /// Total compact tokens stored across all lines.
    #[inline]
    pub fn token_count(&self) -> usize {
        self.tokens.len()
    }

    /// Approximate heap bytes occupied by this cache.
    #[inline]
    pub fn estimated_heap_bytes(&self) -> usize {
        self.line_starts.capacity() * std::mem::size_of::<u32>()
            + self.tokens.capacity() * std::mem::size_of::<CompactToken>()
    }
}

/// Resolve language by exact filename -> extension -> optional shebang line.
pub fn detect_language(path: &Path, first_line: Option<&str>) -> LanguageId {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        match name {
            "Cargo.lock" | "Cargo.toml" => return LanguageId::Toml,
            "Makefile" | "GNUmakefile" => return LanguageId::Makefile,
            "Dockerfile" => return LanguageId::Dockerfile,
            ".env" | ".gitignore" | ".dockerignore" | ".npmrc" | ".editorconfig" => {
                return LanguageId::Ini;
            }
            _ if name.starts_with(".env.") => return LanguageId::Ini,
            _ if name.starts_with("Dockerfile.") => return LanguageId::Dockerfile,
            _ => {}
        }
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        return match ext.to_ascii_lowercase().as_str() {
            "rs" => LanguageId::Rust,
            "ts" | "mts" | "cts" => LanguageId::TypeScript,
            "tsx" => LanguageId::Tsx,
            "js" | "mjs" | "cjs" => LanguageId::JavaScript,
            "jsx" => LanguageId::Jsx,
            "py" | "pyi" => LanguageId::Python,
            "java" => LanguageId::Java,
            "go" => LanguageId::Go,
            "c" | "h" => LanguageId::C,
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => LanguageId::Cpp,
            "html" | "htm" => LanguageId::Html,
            "css" => LanguageId::Css,
            "scss" | "sass" => LanguageId::Scss,
            "json" | "jsonc" => LanguageId::Json,
            "yml" | "yaml" => LanguageId::Yaml,
            "toml" => LanguageId::Toml,
            "md" | "markdown" => LanguageId::Markdown,
            "sh" | "bash" | "zsh" => LanguageId::Bash,
            "vue" => LanguageId::Vue,
            "kt" | "kts" => LanguageId::Kotlin,
            "sql" => LanguageId::Sql,
            "xml" | "svg" | "xhtml" | "plist" | "csproj" | "gradle" => LanguageId::Xml,
            "diff" | "patch" => LanguageId::Diff,
            "env" | "properties" | "ini" | "conf" | "cfg" => LanguageId::Ini,
            "swift" => LanguageId::Swift,
            "cs" => LanguageId::CSharp,
            "php" => LanguageId::Php,
            "rb" => LanguageId::Ruby,
            "zig" => LanguageId::Zig,
            "lua" => LanguageId::Lua,
            "scala" | "sc" => LanguageId::Scala,
            "dart" => LanguageId::Dart,
            "proto" => LanguageId::Proto,
            "graphql" | "gql" => LanguageId::GraphQl,
            _ => LanguageId::PlainText,
        };
    }

    if let Some(line) = first_line
        && line.starts_with("#!")
    {
        if line.contains("python") {
            return LanguageId::Python;
        }
        if line.contains("bash") || line.contains("sh") {
            return LanguageId::Bash;
        }
        if line.contains("node") {
            return LanguageId::JavaScript;
        }
    }

    LanguageId::PlainText
}

pub fn should_highlight(content: &str) -> bool {
    if content.len() > MAX_HIGHLIGHT_FILE_BYTES {
        return false;
    }
    !content.lines().any(|l| l.len() > MAX_HIGHLIGHT_LINE_BYTES)
}

/// Push a compact token onto `tokens`, merging with the previous token on the same line
/// if contiguous and sharing the same `TokenKind`.
#[inline]
fn push_compact_token(
    tokens: &mut Vec<CompactToken>,
    line_token_start: usize,
    local_start: usize,
    local_end: usize,
    kind: TokenKind,
) {
    if local_end <= local_start || local_end > u16::MAX as usize {
        return;
    }
    let s = local_start as u16;
    let e = local_end as u16;
    if tokens.len() > line_token_start
        && let Some(last) = tokens.last_mut()
        && last.kind == kind
        && last.end == s
    {
        last.end = e;
        return;
    }
    tokens.push(CompactToken {
        start: s,
        end: e,
        kind,
    });
}

/// Stream-highlight `text` into a compact two-allocation [`HighlightedLines`] table.
///
/// Allocates no AST, no intermediate `Vec<Token>`, no `Rope`, and no `SharedString`.
pub fn highlight_lines(text: &str, lang: LanguageId) -> HighlightedLines {
    if text.is_empty() || !should_highlight(text) {
        return HighlightedLines::default();
    }
    let Some(grammar) = lang.grammar() else {
        return HighlightedLines::default();
    };
    let reg = lang.needs_embedded_registry().then(embedded_registry);

    // Pre-scan line boundaries `(content_start, content_end)` stripping trailing `\r`/`\n`.
    let mut line_bounds: Vec<(usize, usize)> = Vec::new();
    let mut offset = 0usize;
    for raw_line in text.split_inclusive('\n') {
        let content_len = raw_line.trim_end_matches(['\r', '\n']).len();
        line_bounds.push((offset, offset + content_len));
        offset += raw_line.len();
    }
    let line_count = line_bounds.len();
    let mut line_starts = Vec::with_capacity(line_count + 1);
    line_starts.push(0u32);
    let mut tokens: Vec<CompactToken> = Vec::with_capacity(line_count.saturating_mul(6));
    let mut cur_line = 0usize;

    let advance_to_line =
        |target_line: usize, cur_line: &mut usize, line_starts: &mut Vec<u32>, tok_len: usize| {
            while *cur_line < target_line {
                line_starts.push(tok_len as u32);
                *cur_line += 1;
            }
        };

    limn::each_token(text, Some(grammar), reg, |tok| {
        if tok.kind == TokenKind::Plain || tok.is_empty() {
            return;
        }
        let span_start = tok.start as usize;
        let span_end = (tok.end as usize).min(text.len());
        if span_end <= span_start {
            return;
        }

        // Advance linearly past lines that end at or before `span_start`.
        while cur_line < line_count && line_bounds[cur_line].1 <= span_start {
            line_starts.push(tokens.len() as u32);
            cur_line += 1;
        }
        if cur_line >= line_count {
            return;
        }

        let mut scan_line = cur_line;
        while scan_line < line_count {
            let (line_start, line_end) = line_bounds[scan_line];
            if line_start >= span_end {
                break;
            }
            advance_to_line(scan_line, &mut cur_line, &mut line_starts, tokens.len());
            let seg_start = span_start.max(line_start);
            let seg_end = span_end.min(line_end);
            if seg_end > seg_start {
                let line_tok_start = *line_starts.last().unwrap_or(&0) as usize;
                push_compact_token(
                    &mut tokens,
                    line_tok_start,
                    seg_start - line_start,
                    seg_end - line_start,
                    tok.kind,
                );
            }
            if span_end <= line_end {
                break;
            }
            scan_line += 1;
        }
    });

    while line_starts.len() <= line_count {
        line_starts.push(tokens.len() as u32);
    }
    tokens.shrink_to_fit();

    HighlightedLines {
        line_starts,
        tokens,
    }
}

/// Incremental, checkpoint-resumable syntax highlighter for editable code buffers
/// (`IntCodeEditor`). Keeps only flat compact tokens and sparse `limn::Checkpoint`s
/// every [`CHECKPOINT_STRIDE_LINES`] lines — zero AST, zero C parse tables.
#[derive(Debug, Clone)]
pub struct IncrementalHighlighter {
    lang: LanguageId,
    /// Document byte start of each line (`len == line_count + 1`, last entry == `doc_len`).
    line_byte_starts: Vec<u32>,
    /// Content end (excluding `\r`/`\n`) of each line (`len == line_count`).
    line_content_ends: Vec<u32>,
    /// `line_starts[i]..line_starts[i+1]` slices `tokens` for line `i`.
    line_starts: Vec<u32>,
    tokens: Vec<CompactToken>,
    /// Sparse `(line_idx, Checkpoint)` entries saved at `line_idx % CHECKPOINT_STRIDE_LINES == 0`.
    checkpoints: Vec<(u32, Checkpoint)>,
}

impl IncrementalHighlighter {
    pub fn new(lang: LanguageId) -> Self {
        Self {
            lang,
            line_byte_starts: Vec::new(),
            line_content_ends: Vec::new(),
            line_starts: Vec::new(),
            tokens: Vec::new(),
            checkpoints: Vec::new(),
        }
    }

    pub fn language(&self) -> LanguageId {
        self.lang
    }

    pub fn clear(&mut self) {
        self.line_byte_starts.clear();
        self.line_content_ends.clear();
        self.line_starts.clear();
        self.tokens.clear();
        self.checkpoints.clear();
    }

    pub fn line_count(&self) -> usize {
        self.line_content_ends.len()
    }

    pub fn estimated_heap_bytes(&self) -> usize {
        self.line_byte_starts.capacity() * std::mem::size_of::<u32>()
            + self.line_content_ends.capacity() * std::mem::size_of::<u32>()
            + self.line_starts.capacity() * std::mem::size_of::<u32>()
            + self.tokens.capacity() * std::mem::size_of::<CompactToken>()
            + self.checkpoints.capacity() * std::mem::size_of::<(u32, Checkpoint)>()
    }

    /// Re-highlight the document, resuming from the nearest sparse checkpoint before
    /// `edit_start_byte` when available so typing near the bottom of large files only
    /// re-scans the affected tail.
    pub fn update(&mut self, text: &str, edit_start_byte: Option<usize>) {
        if text.is_empty() || !should_highlight(text) {
            self.clear();
            return;
        }
        let Some(grammar) = self.lang.grammar() else {
            self.clear();
            return;
        };
        let reg = self.lang.needs_embedded_registry().then(embedded_registry);

        // Determine the nearest valid checkpoint strictly before the edited line so
        // edits at column 0 or line-join deletions never reuse a stale boundary checkpoint.
        let (resume_line, resume_byte, resume_cp) = if let Some(edit_byte) = edit_start_byte
            && !self.line_content_ends.is_empty()
        {
            let dirty_line = self
                .line_byte_starts
                .partition_point(|&start| (start as usize) <= edit_byte)
                .saturating_sub(1)
                .min(self.line_content_ends.len().saturating_sub(1));
            self.checkpoints
                .iter()
                .rev()
                .find(|(cp_line, _)| (*cp_line as usize) < dirty_line)
                .and_then(|(cp_line, cp)| {
                    let l = *cp_line as usize;
                    let b = *self.line_byte_starts.get(l)? as usize;
                    if b < text.len() && text.is_char_boundary(b) {
                        Some((l, b, cp.clone()))
                    } else {
                        None
                    }
                })
                .unwrap_or((0, 0, Checkpoint::default()))
        } else {
            (0, 0, Checkpoint::default())
        };

        if resume_line == 0 {
            self.clear();
            self.line_byte_starts.push(0);
            self.line_starts.push(0);
        } else {
            let keep_tokens = *self.line_starts.get(resume_line).unwrap_or(&0) as usize;
            self.line_byte_starts.truncate(resume_line + 1);
            self.line_content_ends.truncate(resume_line);
            self.line_starts.truncate(resume_line + 1);
            self.tokens.truncate(keep_tokens);
            self.checkpoints
                .retain(|(cp_line, _)| (*cp_line as usize) <= resume_line);
        }

        // Index line boundaries for the tail `[resume_byte..]`.
        let tail = &text[resume_byte..];
        let mut offset = resume_byte;
        for raw_line in tail.split_inclusive('\n') {
            let content_len = raw_line.trim_end_matches(['\r', '\n']).len();
            self.line_content_ends.push((offset + content_len) as u32);
            offset += raw_line.len();
            self.line_byte_starts.push(offset as u32);
        }

        let total_lines = self.line_content_ends.len();
        let mut cur_line = resume_line;
        let line_byte_starts = &self.line_byte_starts;
        let line_content_ends = &self.line_content_ends;
        let line_starts = &mut self.line_starts;
        let tokens = &mut self.tokens;
        let checkpoints = &mut self.checkpoints;
        let mut next_cp_line =
            ((resume_line / CHECKPOINT_STRIDE_LINES) + 1) * CHECKPOINT_STRIDE_LINES;

        limn::scan_from(
            tail,
            resume_byte,
            &resume_cp,
            Some(grammar),
            reg,
            |tok| {
                if tok.kind == TokenKind::Plain || tok.is_empty() {
                    return;
                }
                let span_start = tok.start as usize;
                let span_end = (tok.end as usize).min(text.len());
                if span_end <= span_start {
                    return;
                }

                while cur_line < total_lines && (line_content_ends[cur_line] as usize) <= span_start
                {
                    line_starts.push(tokens.len() as u32);
                    cur_line += 1;
                }
                if cur_line >= total_lines {
                    return;
                }

                let mut scan_line = cur_line;
                while scan_line < total_lines {
                    let line_start = line_byte_starts[scan_line] as usize;
                    let line_end = line_content_ends[scan_line] as usize;
                    if line_start >= span_end {
                        break;
                    }
                    while cur_line < scan_line {
                        line_starts.push(tokens.len() as u32);
                        cur_line += 1;
                    }
                    let seg_start = span_start.max(line_start);
                    let seg_end = span_end.min(line_end);
                    if seg_end > seg_start {
                        let line_tok_start = *line_starts.last().unwrap_or(&0) as usize;
                        push_compact_token(
                            tokens,
                            line_tok_start,
                            seg_start - line_start,
                            seg_end - line_start,
                            tok.kind,
                        );
                    }
                    if span_end <= line_end {
                        break;
                    }
                    scan_line += 1;
                }
            },
            |abs_byte, cp| {
                while next_cp_line < total_lines
                    && let Some(&target_byte) = line_byte_starts.get(next_cp_line)
                    && (target_byte as usize) < abs_byte
                {
                    next_cp_line += CHECKPOINT_STRIDE_LINES;
                }
                if next_cp_line < total_lines
                    && let Some(&target_byte) = line_byte_starts.get(next_cp_line)
                    && abs_byte == target_byte as usize
                {
                    checkpoints.push((next_cp_line as u32, cp.clone()));
                    next_cp_line += CHECKPOINT_STRIDE_LINES;
                }
                true
            },
        );

        while line_starts.len() <= total_lines {
            line_starts.push(tokens.len() as u32);
        }
    }

    /// Emit document-absolute byte spans `(abs_start..abs_end, TokenKind)` overlapping `range`
    /// in strict ascending order.
    pub fn emit_range(&self, range: &Range<usize>, mut f: impl FnMut(Range<usize>, TokenKind)) {
        let total_lines = self.line_content_ends.len();
        if total_lines == 0 || range.is_empty() {
            return;
        }
        let first_line = self
            .line_byte_starts
            .partition_point(|&start| (start as usize) <= range.start)
            .saturating_sub(1)
            .min(total_lines - 1);

        for line in first_line..total_lines {
            let line_start = self.line_byte_starts[line] as usize;
            if line_start >= range.end {
                break;
            }
            let tok_start = self.line_starts[line] as usize;
            let tok_end = self.line_starts[line + 1] as usize;
            for tok in &self.tokens[tok_start..tok_end] {
                let abs_start = line_start + tok.start as usize;
                let abs_end = line_start + tok.end as usize;
                if abs_end <= range.start {
                    continue;
                }
                if abs_start >= range.end {
                    break;
                }
                let s = abs_start.max(range.start);
                let e = abs_end.min(range.end);
                if e > s {
                    f(s..e, tok.kind);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_filename_extension_and_shebang() {
        assert_eq!(
            detect_language(Path::new("Cargo.toml"), None),
            LanguageId::Toml
        );
        assert_eq!(
            detect_language(Path::new("src/main.rs"), None),
            LanguageId::Rust
        );
        assert_eq!(detect_language(Path::new("App.vue"), None), LanguageId::Vue);
        assert_eq!(detect_language(Path::new("pom.xml"), None), LanguageId::Xml);
        assert_eq!(
            detect_language(Path::new("script"), Some("#!/usr/bin/env python3")),
            LanguageId::Python
        );
    }

    #[test]
    fn skips_minified_long_lines() {
        assert!(should_highlight("fn main() {}\n"));
        let minified = "a".repeat(MAX_HIGHLIGHT_LINE_BYTES + 1);
        assert!(!should_highlight(&minified));
    }

    #[test]
    fn maps_languages_to_canonical_names_and_back() {
        assert_eq!(LanguageId::Rust.gpui_language_name(), Some("rust"));
        assert_eq!(
            LanguageId::TypeScript.gpui_language_name(),
            Some("typescript")
        );
        assert_eq!(LanguageId::Kotlin.gpui_language_name(), Some("kotlin"));
        assert_eq!(LanguageId::Xml.gpui_language_name(), Some("xml"));
        assert_eq!(LanguageId::PlainText.gpui_language_name(), None);
        assert_eq!(LanguageId::from_name("rust"), LanguageId::Rust);
        assert_eq!(LanguageId::from_name("tsx"), LanguageId::Tsx);
        assert_eq!(LanguageId::from_name("xml"), LanguageId::Xml);
        assert_eq!(LanguageId::from_name("unknown"), LanguageId::PlainText);
    }

    #[test]
    fn detects_sql_and_highlights_compactly() {
        assert_eq!(
            detect_language(Path::new("V2__add_internal_contact_table.sql"), None),
            LanguageId::Sql
        );
        assert_eq!(LanguageId::Sql.display_name(), "SQL");
        assert_eq!(LanguageId::Sql.gpui_language_name(), Some("sql"));

        let hl = highlight_lines(
            "SELECT id, name FROM users WHERE active = 1;\n",
            LanguageId::Sql,
        );
        assert_eq!(hl.len(), 1);
        assert!(
            hl.line(0).iter().any(|t| t.kind == TokenKind::Keyword),
            "expected SQL keyword token, got {:?}",
            hl.line(0)
        );
    }

    #[test]
    fn compact_storage_uses_tiny_heap_footprint_for_large_files() {
        let mut src = String::with_capacity(120_000);
        for i in 0..2_000 {
            src.push_str(&format!(
                "pub fn compute_{i}(value: usize) -> usize {{ value + {i} }} // line {i}\n"
            ));
        }
        let hl = highlight_lines(&src, LanguageId::Rust);
        assert_eq!(hl.len(), 2_000);
        assert!(hl.token_count() > 8_000);
        // 2,000 lines with compact 6/8-byte tokens must stay well under 512 KB (vs multi-MB AST/SharedString).
        assert!(
            hl.estimated_heap_bytes() < 512 * 1024,
            "expected < 512 KB heap, got {} bytes",
            hl.estimated_heap_bytes()
        );
    }

    #[test]
    fn incremental_highlighter_matches_full_scan_after_tail_edit() {
        let mut doc = String::new();
        for i in 0..160 {
            doc.push_str(&format!("let var_{i} = {i};\n"));
        }
        let mut inc = IncrementalHighlighter::new(LanguageId::Rust);
        inc.update(&doc, None);
        assert!(
            !inc.checkpoints.is_empty(),
            "expected sparse checkpoints for 160-line file"
        );

        let edit_pos = doc.find("let var_140").unwrap();
        doc.insert_str(edit_pos, "/* block\ncomment */\n");
        inc.update(&doc, Some(edit_pos));

        let mut fresh = IncrementalHighlighter::new(LanguageId::Rust);
        fresh.update(&doc, None);

        let mut inc_spans = Vec::new();
        inc.emit_range(&(0..doc.len()), |r, k| inc_spans.push((r, k)));
        let mut fresh_spans = Vec::new();
        fresh.emit_range(&(0..doc.len()), |r, k| fresh_spans.push((r, k)));
        assert_eq!(inc_spans, fresh_spans);
    }
}
