// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

/// Maximum single-line byte length before disabling Tree-sitter highlighting.
pub const MAX_HIGHLIGHT_LINE_BYTES: usize = 8 * 1024;
/// Maximum file size (2 MiB) eligible for Tree-sitter highlighting.
pub const MAX_HIGHLIGHT_FILE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageId {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Java,
    Go,
    C,
    Cpp,
    Html,
    Css,
    Json,
    Yaml,
    Toml,
    Markdown,
    Bash,
    Vue,
    Kotlin,
    Sql,
    PlainText,
}

impl LanguageId {
    pub fn display_name(self) -> &'static str {
        match self {
            LanguageId::Rust => "Rust",
            LanguageId::TypeScript => "TypeScript",
            LanguageId::JavaScript => "JavaScript",
            LanguageId::Python => "Python",
            LanguageId::Java => "Java",
            LanguageId::Go => "Go",
            LanguageId::C => "C",
            LanguageId::Cpp => "C++",
            LanguageId::Html => "HTML",
            LanguageId::Css => "CSS",
            LanguageId::Json => "JSON",
            LanguageId::Yaml => "YAML",
            LanguageId::Toml => "TOML",
            LanguageId::Markdown => "Markdown",
            LanguageId::Bash => "Shell",
            LanguageId::Vue => "Vue",
            LanguageId::Kotlin => "Kotlin",
            LanguageId::Sql => "SQL",
            LanguageId::PlainText => "Text",
        }
    }

    /// Map to `gpui-component`'s built-in Tree-sitter language identifier.
    pub fn gpui_language_name(self) -> Option<&'static str> {
        match self {
            LanguageId::Rust => Some("rust"),
            LanguageId::TypeScript => Some("typescript"),
            LanguageId::JavaScript => Some("javascript"),
            LanguageId::Python => Some("python"),
            LanguageId::Java => Some("java"),
            LanguageId::Go => Some("go"),
            LanguageId::C => Some("c"),
            LanguageId::Cpp => Some("cpp"),
            LanguageId::Html => Some("html"),
            LanguageId::Css => Some("css"),
            LanguageId::Json => Some("json"),
            LanguageId::Yaml => Some("yaml"),
            LanguageId::Toml => Some("toml"),
            LanguageId::Markdown => Some("markdown"),
            LanguageId::Bash => Some("bash"),
            LanguageId::Vue => Some("html"),
            LanguageId::Kotlin => Some("kotlin"),
            LanguageId::Sql => Some("sql"),
            LanguageId::PlainText => None,
        }
    }
}

/// Resolve language by exact filename -> extension -> optional shebang line.
pub fn detect_language(path: &Path, first_line: Option<&str>) -> LanguageId {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        match name {
            "Cargo.lock" | "Cargo.toml" => return LanguageId::Toml,
            "Makefile" | "Dockerfile" | ".env" | ".gitignore" | ".dockerignore" | ".npmrc"
            | ".editorconfig" => return LanguageId::Bash,
            _ if name.starts_with(".env.") => return LanguageId::Bash,
            _ => {}
        }
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        return match ext.to_ascii_lowercase().as_str() {
            "rs" => LanguageId::Rust,
            "ts" | "tsx" | "mts" => LanguageId::TypeScript,
            "js" | "jsx" | "mjs" | "cjs" => LanguageId::JavaScript,
            "py" => LanguageId::Python,
            "java" => LanguageId::Java,
            "go" => LanguageId::Go,
            "c" | "h" => LanguageId::C,
            "cc" | "cpp" | "cxx" | "hpp" => LanguageId::Cpp,
            "html" | "htm" => LanguageId::Html,
            "css" | "scss" => LanguageId::Css,
            "json" | "jsonc" => LanguageId::Json,
            "yml" | "yaml" => LanguageId::Yaml,
            "toml" => LanguageId::Toml,
            "md" | "markdown" => LanguageId::Markdown,
            "sh" | "bash" | "zsh" | "env" | "properties" | "ini" | "conf" | "cfg" => {
                LanguageId::Bash
            }
            "vue" => LanguageId::Vue,
            "kt" | "kts" => LanguageId::Kotlin,
            "sql" => LanguageId::Sql,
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
    fn maps_languages_to_gpui_tree_sitter_names() {
        assert_eq!(LanguageId::Rust.gpui_language_name(), Some("rust"));
        assert_eq!(
            LanguageId::TypeScript.gpui_language_name(),
            Some("typescript")
        );
        assert_eq!(LanguageId::Kotlin.gpui_language_name(), Some("kotlin"));
        assert_eq!(LanguageId::PlainText.gpui_language_name(), None);
    }

    #[test]
    fn detects_sql_and_maps_to_tree_sitter_name() {
        assert_eq!(
            detect_language(Path::new("V2__add_internal_contact_table.sql"), None),
            LanguageId::Sql
        );
        assert_eq!(LanguageId::Sql.display_name(), "SQL");
        assert_eq!(LanguageId::Sql.gpui_language_name(), Some("sql"));
    }
}
