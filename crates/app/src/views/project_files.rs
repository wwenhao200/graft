// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::diff::{format_byte_size_short, resolve_captures_style};
use crate::views::large_file::LargeFileTabHandle;
use crate::workbench::{CenterTab, GraftWindow, run_bg};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::{DiffLineKind, DiffOptions, build_unified_hunks};
use graft_git_core::pool::{ChangeKind, FileStatusEntry};
use graft_i18n::translate;
use graft_syntax::{HighlightedLines, LanguageId, detect_language};
use graft_ui_shell::components::{
    IconSize, IntBadge, IntButton, IntButtonVariant, IntCodeEditor, IntIconButton, IntScrollbar,
    IntSpeedSearchBar, IntTextField, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{
    ActivePane, PANEL_HEADER_HEIGHT_PX, PANEL_PADDING_X_PX, TOOLBAR_ICON_GAP_PX, ToolPanel,
};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

const MAX_VIEWER_BYTES: u64 = 2 * 1024 * 1024;
const MAX_VIEWER_LINES: usize = 2_000;
const VIEWER_LINE_HEIGHT_PX: f32 = 20.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectFsEntry {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum FileViewerContent {
    Text {
        lines: Vec<String>,
        syntax_lines: HighlightedLines,
        total_lines: usize,
        truncated: bool,
    },
    Large(Arc<LargeFileTabHandle>),
    Binary {
        size_bytes: u64,
    },
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitGutterMark {
    Added,
    Modified,
    DeletedAbove,
}

/// Independent GPUI entity isolating the center File Viewer / Editor pane from `GraftWindow`.
///
/// Pane-local interactions (in-file find/replace typing, soft-wrap toggles, line selection,
/// go-to-line bar) notify only this entity via `GraftWindow::notify_file_editor`, preventing
/// unrelated panels and chrome from repainting on every keystroke or scroll tick.
pub(crate) struct FileEditorPane {
    host: WeakEntity<GraftWindow>,
    _host_sub: Subscription,
}

impl FileEditorPane {
    pub(crate) fn new(host: Entity<GraftWindow>, cx: &mut Context<Self>) -> Self {
        let host_sub = cx.observe(&host, |_, _, cx| cx.notify());
        Self {
            host: host.downgrade(),
            _host_sub: host_sub,
        }
    }
}

impl Render for FileEditorPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = std::time::Instant::now();
        let Some(host) = self.host.upgrade() else {
            return div().size_full().into_any_element();
        };
        let active_path = match &host.read(cx).center_tabs.active {
            CenterTab::File(path) => path.clone(),
            _ => return div().size_full().into_any_element(),
        };
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let content = host.update(cx, |host, host_cx| {
            host.render_file_viewer_pane(&active_path, &p, window, host_cx)
        });
        div()
            .relative()
            .size_full()
            .child(content)
            .child(crate::workbench::frame_paint_probe(
                "file_editor",
                render_started,
                None,
                false,
            ))
            .into_any_element()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CenterFileTab {
    pub rel_path: String,
    pub title: String,
    pub language: LanguageId,
    pub content: FileViewerContent,
    pub selected_line: Option<usize>,
    pub soft_wrap: bool,
    pub git_gutter: HashMap<usize, GitGutterMark>,
}

/// Read immediate children of `repo_root / rel_dir` (skipping `.git`), sorted directories-first.
pub(crate) fn scan_project_dir(repo_root: &Path, rel_dir: &str) -> Vec<ProjectFsEntry> {
    let target = if rel_dir.is_empty() {
        repo_root.to_path_buf()
    } else {
        repo_root.join(rel_dir)
    };
    let Ok(read_dir) = std::fs::read_dir(&target) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case(".git") {
            continue;
        }
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        let rel_path = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        entries.push(ProjectFsEntry {
            name,
            rel_path,
            is_dir,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });
    entries
}

/// Validate that `rel_path` is a clean relative path inside `repo_root` (blocks traversal).
pub(crate) fn resolve_repo_file_path(repo_root: &Path, rel_path: &str) -> Result<PathBuf, String> {
    if rel_path.trim().is_empty() {
        return Err("Empty file path".to_string());
    }
    let rel = Path::new(rel_path);
    if rel.is_absolute() {
        return Err("Absolute file path is not allowed".to_string());
    }
    for comp in rel.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Unsafe file path: {rel_path}"));
            }
            Component::Normal(seg) if seg.to_string_lossy().eq_ignore_ascii_case(".git") => {
                return Err("Access to .git directory is not allowed".to_string());
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    Ok(repo_root.join(rel))
}

/// Create a new empty file at `repo_root / rel_path` (creates parent dirs, refuses overwrite).
pub(crate) fn create_project_file(repo_root: &Path, rel_path: &str) -> Result<(), String> {
    let full = resolve_repo_file_path(repo_root, rel_path)?;
    if full.exists() {
        return Err(format!("Path already exists: {rel_path}"));
    }
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
    }
    std::fs::write(&full, b"").map_err(|e| format!("Failed to create file: {e}"))
}

/// Create a new directory at `repo_root / rel_path` (refuses if already exists).
pub(crate) fn create_project_dir(repo_root: &Path, rel_path: &str) -> Result<(), String> {
    let full = resolve_repo_file_path(repo_root, rel_path)?;
    if full.exists() {
        return Err(format!("Path already exists: {rel_path}"));
    }
    std::fs::create_dir_all(&full).map_err(|e| format!("Failed to create folder: {e}"))
}

/// Rename or move a file or folder inside `repo_root` (refuses overwrite or traversal).
pub(crate) fn rename_project_entry(
    repo_root: &Path,
    old_rel: &str,
    new_rel: &str,
) -> Result<(), String> {
    let src = resolve_repo_file_path(repo_root, old_rel)?;
    let dst = resolve_repo_file_path(repo_root, new_rel)?;
    if !src.exists() {
        return Err(format!("Source path does not exist: {old_rel}"));
    }
    if dst.exists() {
        return Err(format!("Target path already exists: {new_rel}"));
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
    }
    std::fs::rename(&src, &dst).map_err(|e| format!("Failed to rename: {e}"))
}

/// Delete a file or directory inside `repo_root` (blocks repo root, `.git`, and traversal).
pub(crate) fn delete_project_entry(
    repo_root: &Path,
    rel_path: &str,
    is_dir: bool,
) -> Result<(), String> {
    let full = resolve_repo_file_path(repo_root, rel_path)?;
    if full == repo_root {
        return Err("Cannot delete repository root".to_string());
    }
    if !full.exists() {
        return Err(format!("Path does not exist: {rel_path}"));
    }
    if is_dir {
        std::fs::remove_dir_all(&full).map_err(|e| format!("Failed to delete folder: {e}"))
    } else {
        std::fs::remove_file(&full).map_err(|e| format!("Failed to delete file: {e}"))
    }
}

/// Read an editable UTF-8 text file from the repository, returning `(lf_normalized_text, uses_crlf)`.
pub(crate) fn read_editable_file(
    repo_root: &Path,
    rel_path: &str,
) -> Result<(String, bool), String> {
    let full_path = resolve_repo_file_path(repo_root, rel_path)?;
    let meta = std::fs::metadata(&full_path).map_err(|e| format!("Failed to read file: {e}"))?;
    if meta.len() > MAX_VIEWER_BYTES {
        return Err(format!(
            "File is too large to edit ({:.1} KB > {} KB)",
            meta.len() as f64 / 1024.0,
            MAX_VIEWER_BYTES / 1024
        ));
    }
    let bytes = std::fs::read(&full_path).map_err(|e| format!("Failed to read file: {e}"))?;
    if bytes.contains(&0) {
        return Err("Binary files cannot be edited in the text editor".to_string());
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| "File is not valid UTF-8 and cannot be edited".to_string())?;
    let uses_crlf = text.contains("\r\n");
    let normalized = if uses_crlf {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    Ok((normalized, uses_crlf))
}

/// Write edited text back to `repo_root / rel_path`, preserving CRLF when requested.
pub(crate) fn write_editable_file(
    repo_root: &Path,
    rel_path: &str,
    content: &str,
    use_crlf: bool,
) -> Result<(), String> {
    let full_path = resolve_repo_file_path(repo_root, rel_path)?;
    let output = if use_crlf {
        content.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        content.to_string()
    };
    std::fs::write(&full_path, output.as_bytes()).map_err(|e| format!("Failed to write file: {e}"))
}

/// Load a repository file for read-only syntax-highlighted viewing.
pub(crate) fn load_readonly_file_tab(repo_root: &Path, rel_path: &str) -> CenterFileTab {
    let full_path = repo_root.join(rel_path);
    let title = Path::new(rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(rel_path)
        .to_string();

    let meta = match std::fs::metadata(&full_path) {
        Ok(m) => m,
        Err(e) => {
            return CenterFileTab {
                rel_path: rel_path.to_string(),
                title,
                language: LanguageId::PlainText,
                content: FileViewerContent::Error(format!("Failed to read file: {e}")),
                selected_line: None,
                soft_wrap: false,
                git_gutter: HashMap::new(),
            };
        }
    };

    if meta.len() > graft_large_text::LARGE_FILE_THRESHOLD {
        match LargeFileTabHandle::probe_initial(rel_path.to_string(), full_path.clone(), meta.len())
        {
            Ok(handle) if handle.is_binary() => {
                return CenterFileTab {
                    rel_path: rel_path.to_string(),
                    title,
                    language: LanguageId::PlainText,
                    content: FileViewerContent::Binary {
                        size_bytes: meta.len(),
                    },
                    selected_line: None,
                    soft_wrap: false,
                    git_gutter: HashMap::new(),
                };
            }
            Ok(handle) => {
                let lang = handle.language;
                return CenterFileTab {
                    rel_path: rel_path.to_string(),
                    title,
                    language: lang,
                    content: FileViewerContent::Large(Arc::new(handle)),
                    selected_line: None,
                    soft_wrap: false,
                    git_gutter: HashMap::new(),
                };
            }
            Err(err) => {
                return CenterFileTab {
                    rel_path: rel_path.to_string(),
                    title,
                    language: LanguageId::PlainText,
                    content: FileViewerContent::Error(err),
                    selected_line: None,
                    soft_wrap: false,
                    git_gutter: HashMap::new(),
                };
            }
        }
    }

    let bytes = match std::fs::read(&full_path) {
        Ok(b) => b,
        Err(e) => {
            return CenterFileTab {
                rel_path: rel_path.to_string(),
                title,
                language: LanguageId::PlainText,
                content: FileViewerContent::Error(format!("Failed to read file: {e}")),
                selected_line: None,
                soft_wrap: false,
                git_gutter: HashMap::new(),
            };
        }
    };

    if bytes.iter().take(8192).any(|&b| b == 0) {
        return CenterFileTab {
            rel_path: rel_path.to_string(),
            title,
            language: LanguageId::PlainText,
            content: FileViewerContent::Binary {
                size_bytes: bytes.len() as u64,
            },
            selected_line: None,
            soft_wrap: false,
            git_gutter: HashMap::new(),
        };
    }

    let Ok(text) = String::from_utf8(bytes) else {
        return CenterFileTab {
            rel_path: rel_path.to_string(),
            title,
            language: LanguageId::PlainText,
            content: FileViewerContent::Binary {
                size_bytes: meta.len(),
            },
            selected_line: None,
            soft_wrap: false,
            git_gutter: HashMap::new(),
        };
    };

    let first_line = text.lines().next();
    let language = detect_language(Path::new(rel_path), first_line);
    // Count total lines without allocating `String`s beyond `MAX_VIEWER_LINES`.
    let mut total_lines = 0usize;
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        if total_lines < MAX_VIEWER_LINES {
            lines.push(line.trim_end_matches('\r').to_string());
        }
        total_lines += 1;
    }
    lines.shrink_to_fit();
    let truncated = total_lines > MAX_VIEWER_LINES;
    // Active text file tabs are bound to `IntCodeEditor` (`sync_file_editor_for_view`),
    // which provides live `limn-hl` incremental highlighting; avoid duplicate eager highlighting here.
    let syntax_lines = HighlightedLines::default();

    CenterFileTab {
        rel_path: rel_path.to_string(),
        title,
        language,
        content: FileViewerContent::Text {
            lines,
            syntax_lines,
            total_lines,
            truncated,
        },
        selected_line: None,
        soft_wrap: false,
        git_gutter: HashMap::new(),
    }
}

fn is_muted_project_dir(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | "target"
            | "dist"
            | "out"
            | "build"
            | "tmp"
            | ".worktrees"
            | ".vite"
            | ".next"
            | ".turbo"
            | ".e2e-build"
            | ".cdp"
            | ".superpowers"
    )
}

#[derive(Debug, Clone)]
pub(crate) struct FlattenedProjectRow {
    pub(crate) name: String,
    pub(crate) rel_path: String,
    pub(crate) is_dir: bool,
    pub(crate) is_loading: bool,
    pub(crate) depth: usize,
    pub(crate) expanded: bool,
}

/// Normalize a repository-relative path to forward slashes without leading `./` or `/`.
pub(crate) fn normalize_project_rel_path(rel_path: &str) -> String {
    let replaced = rel_path.replace('\\', "/");
    replaced
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

/// Return ancestor relative directory paths for `rel_path` from repository root (`""`)
/// down to its immediate parent directory.
pub(crate) fn ancestor_dirs_for_path(rel_path: &str) -> Vec<String> {
    let norm = normalize_project_rel_path(rel_path);
    if norm.is_empty() {
        return Vec::new();
    }
    let mut dirs = vec![String::new()];
    let mut acc = String::new();
    let segments: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    for seg in segments.iter().take(segments.len().saturating_sub(1)) {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(seg);
        dirs.push(acc.clone());
    }
    dirs
}

/// Resolve the `uniform_list` virtual row index for `target_rel_path` in `flat_rows`
/// (offset by `+1` because virtual index `0` is the repository root row).
pub(crate) fn project_row_virtual_index(
    flat_rows: &[FlattenedProjectRow],
    target_rel_path: &str,
) -> Option<usize> {
    flat_rows
        .iter()
        .position(|row| !row.is_loading && row.rel_path == target_rel_path)
        .map(|idx| idx + 1)
}

pub(crate) fn flatten_project_tree(
    dir_cache: &HashMap<String, Vec<ProjectFsEntry>>,
    expanded_dirs: &HashSet<String>,
    loading_dirs: &HashSet<String>,
    rel_dir: &str,
    depth: usize,
    filter_query: Option<&str>,
    out: &mut Vec<FlattenedProjectRow>,
) {
    let Some(entries) = dir_cache.get(rel_dir) else {
        if loading_dirs.contains(rel_dir) {
            out.push(FlattenedProjectRow {
                name: String::new(),
                rel_path: format!("{rel_dir}/__loading__"),
                is_dir: false,
                is_loading: true,
                depth,
                expanded: false,
            });
        }
        return;
    };
    for entry in entries {
        let matches_filter = match filter_query {
            Some(q) if !q.is_empty() => entry.name.to_ascii_lowercase().contains(q),
            _ => true,
        };
        if entry.is_dir {
            let expanded = expanded_dirs.contains(&entry.rel_path);
            let mut child_rows = Vec::new();
            if expanded {
                flatten_project_tree(
                    dir_cache,
                    expanded_dirs,
                    loading_dirs,
                    &entry.rel_path,
                    depth + 1,
                    filter_query,
                    &mut child_rows,
                );
            }
            if matches_filter || !child_rows.is_empty() {
                out.push(FlattenedProjectRow {
                    name: entry.name.clone(),
                    rel_path: entry.rel_path.clone(),
                    is_dir: true,
                    is_loading: false,
                    depth,
                    expanded,
                });
                out.extend(child_rows);
            }
        } else if matches_filter {
            out.push(FlattenedProjectRow {
                name: entry.name.clone(),
                rel_path: entry.rel_path.clone(),
                is_dir: false,
                is_loading: false,
                depth,
                expanded: false,
            });
        }
    }
}

/// Returns 1-based line numbers matching `query` with optional case sensitivity and regex.
pub(crate) fn find_matching_line_numbers_with_options(
    lines: &[String],
    query: &str,
    case_sensitive: bool,
    use_regex: bool,
) -> Result<Vec<usize>, String> {
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }
    if use_regex {
        let re = regex::RegexBuilder::new(query)
            .case_insensitive(!case_sensitive)
            .build()
            .map_err(|e| e.to_string())?;
        return Ok(lines
            .iter()
            .enumerate()
            .filter_map(|(idx, line)| re.is_match(line).then_some(idx + 1))
            .collect());
    }
    if case_sensitive {
        Ok(lines
            .iter()
            .enumerate()
            .filter_map(|(idx, line)| line.contains(query).then_some(idx + 1))
            .collect())
    } else {
        let needle = query.to_lowercase();
        Ok(lines
            .iter()
            .enumerate()
            .filter_map(|(idx, line)| line.to_lowercase().contains(&needle).then_some(idx + 1))
            .collect())
    }
}

/// Returns 1-based line numbers matching `query` (case-insensitive substring).
#[cfg(test)]
pub(crate) fn find_matching_line_numbers(lines: &[String], query: &str) -> Vec<usize> {
    find_matching_line_numbers_with_options(lines, query, false, false).unwrap_or_default()
}

/// Replace one or all occurrences of `query` in `text`, respecting case sensitivity and regex.
/// When `replace_all` is false and `target_line_1based` is provided, replaces the first match
/// on that line (falling back to the first match in the document if none is on that line).
pub(crate) fn replace_in_text(
    text: &str,
    query: &str,
    replacement: &str,
    case_sensitive: bool,
    use_regex: bool,
    replace_all: bool,
    target_line_1based: Option<usize>,
) -> Result<(String, usize), String> {
    if query.is_empty() {
        return Ok((text.to_string(), 0));
    }
    let pattern = if use_regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| e.to_string())?;

    if replace_all {
        let count = re.find_iter(text).count();
        if count == 0 {
            return Ok((text.to_string(), 0));
        }
        let replaced = if use_regex {
            re.replace_all(text, replacement).into_owned()
        } else {
            re.replace_all(text, regex::NoExpand(replacement))
                .into_owned()
        };
        return Ok((replaced, count));
    }

    // Single replacement: prefer first match on `target_line_1based`.
    let mut match_span = None;
    if let Some(target_ln) = target_line_1based
        && target_ln >= 1
    {
        let mut offset = 0usize;
        for (idx, seg) in text.split_inclusive('\n').enumerate() {
            if idx + 1 == target_ln {
                let line_body = seg.trim_end_matches(['\r', '\n']);
                if let Some(m) = re.find(line_body) {
                    match_span = Some((offset + m.start(), offset + m.end()));
                }
                break;
            }
            offset += seg.len();
        }
    }
    if match_span.is_none()
        && let Some(m) = re.find(text)
    {
        match_span = Some((m.start(), m.end()));
    }

    let Some((start, end)) = match_span else {
        return Ok((text.to_string(), 0));
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start]);
    if use_regex {
        let rep = re.replace(&text[start..end], replacement);
        out.push_str(&rep);
    } else {
        out.push_str(replacement);
    }
    out.push_str(&text[end..]);
    Ok((out, 1))
}

/// Parse a Go-to-Line query such as `"42"` or `"42:10"` and clamp to `1..=total_lines`.
pub(crate) fn parse_goto_line(input: &str, total_lines: usize) -> Option<usize> {
    if total_lines == 0 {
        return None;
    }
    let line_part = input.trim().split(':').next()?.trim();
    let parsed: usize = line_part.parse().ok()?;
    if parsed == 0 {
        return Some(1);
    }
    Some(parsed.min(total_lines))
}

/// Compute 1-based line Git gutter marks comparing `HEAD` text against current working text.
pub(crate) fn compute_git_gutter_marks(
    head_text: &str,
    working_text: &str,
) -> HashMap<usize, GitGutterMark> {
    let mut marks = HashMap::new();
    let hunks = build_unified_hunks(head_text, working_text, DiffOptions::default());
    for hunk in &hunks {
        let mut new_ln = hunk.new_start;
        let mut i = 0usize;
        while i < hunk.lines.len() {
            match hunk.lines[i].0 {
                DiffLineKind::Context | DiffLineKind::Padding => {
                    new_ln += 1;
                    i += 1;
                }
                DiffLineKind::Removed => {
                    let mut removed = 0usize;
                    while i < hunk.lines.len() && hunk.lines[i].0 == DiffLineKind::Removed {
                        removed += 1;
                        i += 1;
                    }
                    let mut added = 0usize;
                    while i < hunk.lines.len() && hunk.lines[i].0 == DiffLineKind::Added {
                        let mark = if added < removed {
                            GitGutterMark::Modified
                        } else {
                            GitGutterMark::Added
                        };
                        marks.insert(new_ln, mark);
                        new_ln += 1;
                        added += 1;
                        i += 1;
                    }
                    if added == 0 {
                        marks
                            .entry(new_ln.max(1))
                            .or_insert(GitGutterMark::DeletedAbove);
                    }
                }
                DiffLineKind::Added => {
                    while i < hunk.lines.len() && hunk.lines[i].0 == DiffLineKind::Added {
                        marks.insert(new_ln, GitGutterMark::Added);
                        new_ln += 1;
                        i += 1;
                    }
                }
            }
        }
    }
    marks
}

fn change_kind_priority(kind: ChangeKind) -> u8 {
    match kind {
        ChangeKind::Conflicted => 5,
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied => 4,
        ChangeKind::Added => 3,
        ChangeKind::Deleted => 2,
        ChangeKind::Untracked => 1,
        ChangeKind::Ignored => 0,
    }
}

fn change_kind_color(kind: ChangeKind, p: &IntUiPalette) -> u32 {
    let t = p.tokens;
    match kind {
        ChangeKind::Conflicted => t.git_conflict,
        ChangeKind::Added => t.git_added,
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied => t.git_modified,
        ChangeKind::Deleted => t.git_deleted,
        ChangeKind::Untracked => t.git_untracked,
        ChangeKind::Ignored => t.text_muted,
    }
}

pub(crate) fn build_git_status_kind_maps(
    entries: &[FileStatusEntry],
) -> (HashMap<String, ChangeKind>, HashMap<String, ChangeKind>) {
    let mut file_kinds: HashMap<String, ChangeKind> = HashMap::new();
    let mut dir_kinds: HashMap<String, ChangeKind> = HashMap::new();

    for entry in entries {
        let Some(kind) = entry.staged.or(entry.unstaged) else {
            continue;
        };
        let normalized = entry.path.replace('\\', "/");
        if kind == ChangeKind::Ignored {
            let trimmed = normalized.trim_end_matches('/');
            if normalized.ends_with('/') {
                dir_kinds.entry(trimmed.to_string()).or_insert(kind);
            } else {
                file_kinds.entry(trimmed.to_string()).or_insert(kind);
            }
            // Do not propagate Ignored status upward to tracked parent directories.
            continue;
        }
        file_kinds
            .entry(normalized.clone())
            .and_modify(|existing| {
                if change_kind_priority(kind) > change_kind_priority(*existing) {
                    *existing = kind;
                }
            })
            .or_insert(kind);

        let mut cursor = normalized.as_str();
        while let Some((parent, _)) = cursor.rsplit_once('/') {
            if parent.is_empty() {
                break;
            }
            dir_kinds
                .entry(parent.to_string())
                .and_modify(|existing| {
                    if change_kind_priority(kind) > change_kind_priority(*existing) {
                        *existing = kind;
                    }
                })
                .or_insert(kind);
            cursor = parent;
        }
    }

    (file_kinds, dir_kinds)
}

impl GraftWindow {
    /// Syncs the active file tab's `selected_line` to the current in-file find match.
    /// Collect matching 1-based line numbers for `active_path`, reading live text from
    /// `self.file_editor.editor` whenever the active file is editor-backed so we never retain
    /// a duplicate `Vec<String>` copy in `tab.content`.
    fn collect_file_viewer_find_matches(
        &self,
        active_path: &str,
        cx: &Context<Self>,
    ) -> Result<Vec<usize>, String> {
        let query = &self.file_find.query;
        let case_sensitive = self.file_find.case_sensitive;
        let use_regex = self.file_find.regex;
        let editor_backed = self.file_editor.path.as_deref() == Some(active_path)
            || self.file_editor.loaded_path.as_deref() == Some(active_path);
        if editor_backed && let Some(ed) = self.file_editor.editor.as_ref() {
            let live_lines: Vec<String> = ed
                .read(cx)
                .value()
                .lines()
                .map(|l| l.trim_end_matches('\r').to_string())
                .collect();
            return find_matching_line_numbers_with_options(
                &live_lines,
                query,
                case_sensitive,
                use_regex,
            );
        }
        if let Some(tab) = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == active_path)
            && let FileViewerContent::Text { lines, .. } = &tab.content
        {
            return find_matching_line_numbers_with_options(
                lines,
                query,
                case_sensitive,
                use_regex,
            );
        }
        Ok(Vec::new())
    }

    pub(crate) fn sync_file_viewer_find_selection(&mut self, cx: &mut Context<Self>) {
        let crate::workbench::CenterTab::File(active_path) = &self.center_tabs.active else {
            return;
        };
        let active_path = active_path.clone();
        let is_large =
            self.center_tabs.files.iter().any(|t| {
                t.rel_path == active_path && matches!(t.content, FileViewerContent::Large(_))
            });
        if is_large {
            self.start_large_file_search(&active_path, cx);
            return;
        }
        let matches = self
            .collect_file_viewer_find_matches(&active_path, cx)
            .unwrap_or_default();
        let mut target_line = None;
        if let Some(tab) = self
            .center_tabs
            .files
            .iter_mut()
            .find(|t| t.rel_path == active_path)
        {
            if matches.is_empty() {
                self.file_find.match_idx = 0;
            } else {
                let idx = self.file_find.match_idx % matches.len();
                self.file_find.match_idx = idx;
                tab.selected_line = Some(matches[idx]);
                target_line = Some(matches[idx]);
            }
        }
        if let Some(ln) = target_line {
            self.file_viewer_scroll_handle
                .scroll_to_item(ln.saturating_sub(1), ScrollStrategy::Center);
        }
    }

    /// Steps forward (`delta > 0`) or backward (`delta < 0`) through in-file find matches.
    pub(crate) fn step_file_viewer_find(&mut self, delta: isize, cx: &mut Context<Self>) {
        let crate::workbench::CenterTab::File(active_path) = &self.center_tabs.active else {
            return;
        };
        let active_path = active_path.clone();
        let is_large =
            self.center_tabs.files.iter().any(|t| {
                t.rel_path == active_path && matches!(t.content, FileViewerContent::Large(_))
            });
        if is_large {
            self.jump_large_file_match(&active_path, delta, cx);
            return;
        }
        if graft_markdown::is_markdown_path(&active_path)
            && self.state.markdown_view_mode == crate::views::markdown::MarkdownViewMode::Preview
            && let Some(st) = self.markdown_previews.get_mut(&active_path)
        {
            st.step_search_match(delta);
            self.notify_file_editor(cx);
            return;
        }
        let matches = self
            .collect_file_viewer_find_matches(&active_path, cx)
            .unwrap_or_default();
        if matches.is_empty() {
            self.file_find.match_idx = 0;
            return;
        }
        let len = matches.len() as isize;
        let cur = (self.file_find.match_idx % matches.len()) as isize;
        let next = (cur + delta).rem_euclid(len) as usize;
        self.file_find.match_idx = next;
        let target_line = matches[next];
        if let Some(tab) = self
            .center_tabs
            .files
            .iter_mut()
            .find(|t| t.rel_path == active_path)
        {
            tab.selected_line = Some(target_line);
        }
        self.file_viewer_scroll_handle
            .scroll_to_item(target_line.saturating_sub(1), ScrollStrategy::Center);
    }

    /// Open Find (or Find & Replace) bar in the active File Editor tab.
    pub(crate) fn open_file_viewer_find(
        &mut self,
        with_replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_find.open = true;
        if with_replace {
            self.file_find.replace_open = true;
        }
        self.file_find.goto_open = false;
        self.file_find
            .find_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        self.sync_file_viewer_find_selection(cx);
        cx.notify();
    }

    /// Open the compact Go-to-Line (`Ctrl+G`) bar for the active File Editor tab.
    pub(crate) fn open_file_viewer_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_find.goto_open = true;
        let prefill = if let crate::workbench::CenterTab::File(ref path) = self.center_tabs.active {
            self.center_tabs
                .files
                .iter()
                .find(|t| t.rel_path == *path)
                .and_then(|t| t.selected_line)
                .map(|ln| ln.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        self.file_find.goto_input.update(cx, |inp, cx| {
            inp.set_value(prefill, window, cx);
        });
        self.file_find
            .goto_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }

    /// Jump to the parsed line number from `file_viewer_goto_input` and close the Go-to-Line bar.
    pub(crate) fn submit_file_viewer_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let crate::workbench::CenterTab::File(active_path) = self.center_tabs.active.clone() else {
            self.file_find.goto_open = false;
            cx.notify();
            return;
        };
        let raw = self.file_find.goto_input.read(cx).value().to_string();
        let mut jumped = None;
        let mut large_jump_ln: Option<usize> = None;
        if let Some(tab) = self
            .center_tabs
            .files
            .iter_mut()
            .find(|t| t.rel_path == active_path)
        {
            match &tab.content {
                FileViewerContent::Text { total_lines, .. } => {
                    if let Some(ln) = parse_goto_line(&raw, *total_lines) {
                        tab.selected_line = Some(ln);
                        jumped = Some(ln);
                    }
                }
                FileViewerContent::Large(handle) => {
                    let total = handle.line_count();
                    if let Some(ln) = parse_goto_line(&raw, total) {
                        tab.selected_line = Some(ln);
                        if let Ok(mut g) = handle.inner.lock() {
                            g.selected_line = Some(ln);
                        }
                        large_jump_ln = Some(ln);
                    }
                }
                _ => {}
            }
        }
        if let Some(ln) = large_jump_ln {
            self.large_scroll_handle_for(&active_path)
                .scroll_to_item(ln.saturating_sub(1), ScrollStrategy::Center);
        } else if let Some(ln) = jumped {
            self.file_viewer_scroll_handle
                .scroll_to_item(ln.saturating_sub(1), ScrollStrategy::Center);
            if self.file_editor.path.as_deref() == Some(active_path.as_str())
                && let Some(editor) = self.file_editor.editor.as_ref()
            {
                editor.read(cx).focus_handle(cx).focus(window, cx);
            }
        }
        self.file_find.goto_open = false;
        cx.notify();
    }

    /// Replace current or all matches in the active File Editor tab, entering edit mode if needed.
    pub(crate) fn replace_in_active_file(
        &mut self,
        replace_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::workbench::CenterTab::File(active_path) = self.center_tabs.active.clone() else {
            return;
        };
        let is_large =
            self.center_tabs.files.iter().any(|t| {
                t.rel_path == active_path && matches!(t.content, FileViewerContent::Large(_))
            });
        if is_large {
            if replace_all {
                self.push_toast(
                    translate("file_viewer.replace_all"),
                    translate("file_viewer.large_replace_all_disabled"),
                    false,
                    cx,
                );
            } else {
                self.replace_current_large_file_match(&active_path, window, cx);
            }
            return;
        }
        let query = self.file_find.query.clone();
        if query.is_empty() {
            return;
        }
        let replacement = self.file_find.replace_query.clone();
        let case_sensitive = self.file_find.case_sensitive;
        let use_regex = self.file_find.regex;
        let target_line = self
            .center_tabs
            .files
            .iter()
            .find(|t| t.rel_path == active_path)
            .and_then(|t| t.selected_line);

        if self.file_editor.path.as_deref() != Some(active_path.as_str()) {
            self.enter_file_edit_mode(&active_path, window, cx);
            if self.file_editor.path.as_deref() != Some(active_path.as_str()) {
                return;
            }
        }

        let file_editor = self.ensure_file_editor(window, cx);
        let current_text = file_editor.read(cx).value().to_string();
        match replace_in_text(
            &current_text,
            &query,
            &replacement,
            case_sensitive,
            use_regex,
            replace_all,
            target_line,
        ) {
            Ok((new_text, count)) if count > 0 => {
                self.file_editor.syncing = true;
                file_editor.update(cx, |ed, cx| {
                    ed.set_value(new_text.clone(), window, cx);
                });
                self.file_editor.syncing = false;
                self.file_editor.dirty = true;

                // Keep the tab's line vector synchronized for match counting and Go-to-Line.
                if let Some(tab) = self
                    .center_tabs
                    .files
                    .iter_mut()
                    .find(|t| t.rel_path == active_path)
                    && let FileViewerContent::Text {
                        lines,
                        total_lines,
                        truncated,
                        ..
                    } = &mut tab.content
                {
                    let updated: Vec<String> = new_text
                        .lines()
                        .map(|l| l.trim_end_matches('\r').to_string())
                        .collect();
                    *total_lines = updated.len();
                    *truncated = updated.len() > MAX_VIEWER_LINES;
                    *lines = if *truncated {
                        updated[..MAX_VIEWER_LINES].to_vec()
                    } else {
                        updated
                    };
                }
                self.sync_file_viewer_find_selection(cx);
                self.push_toast(
                    translate("file_viewer.replace"),
                    format!("{count} {}", translate("file_viewer.replaced_toast")),
                    false,
                    cx,
                );
                cx.notify();
            }
            Ok(_) => {}
            Err(err) => {
                self.push_toast(translate("file_viewer.invalid_regex"), err, true, cx);
            }
        }
    }

    /// Asynchronously compute live Git gutter marks (`Added` / `Modified` / `DeletedAbove`) against `HEAD`.
    pub(crate) fn load_file_tab_git_gutter(&mut self, rel_path: String, cx: &mut Context<Self>) {
        if !self.has_valid_repo {
            return;
        }
        // Skip full-file git gutter diffing for large files (> 2 MiB) to keep RSS bounded.
        let is_large_tab =
            self.center_tabs.files.iter().any(|t| {
                t.rel_path == rel_path && matches!(t.content, FileViewerContent::Large(_))
            });
        if is_large_tab {
            return;
        }
        // Skip full-file git gutter diffing when viewing a Markdown file in Preview mode
        // (no source gutter is rendered in Preview).
        if graft_markdown::is_markdown_path(&rel_path)
            && self.state.markdown_view_mode == crate::views::markdown::MarkdownViewMode::Preview
        {
            return;
        }
        let repo = self.active_repo_path();
        if std::fs::metadata(repo.join(&rel_path))
            .map(|m| m.len())
            .unwrap_or(0)
            > graft_large_text::LARGE_FILE_THRESHOLD
        {
            return;
        }
        let pool = self.pool.clone();
        let bg_rt = Arc::clone(&self.bg_rt);
        let req_gen = self.repo_generation;
        let path_bg = rel_path.clone();

        cx.spawn(async move |this, cx| {
            let marks = run_bg(&bg_rt, async move {
                let (head_bytes, working_bytes) = pool
                    .read_working_file_pair(&repo, &path_bg)
                    .await
                    .unwrap_or_default();
                if head_bytes.iter().take(8192).any(|&b| b == 0)
                    || working_bytes.iter().take(8192).any(|&b| b == 0)
                {
                    return HashMap::new();
                }
                let head_text = String::from_utf8_lossy(&head_bytes);
                let working_text = String::from_utf8_lossy(&working_bytes);
                compute_git_gutter_marks(&head_text, &working_text)
            })
            .await
            .ok();

            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen {
                    return;
                }
                if let Some(marks) = marks
                    && let Some(tab) = view
                        .center_tabs
                        .files
                        .iter_mut()
                        .find(|t| t.rel_path == rel_path)
                {
                    tab.git_gutter = marks;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Handles keyboard navigation (`up`/`down`/`left`/`right`/`enter`) in the Project tree.
    pub(crate) fn handle_project_tree_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let pane_id = ActivePane::LeftDock(ToolPanel::Project);
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let query_lower = speed_active.then(|| self.shell.speed_search.query.to_ascii_lowercase());

        let mut rows = Vec::new();
        if self.project_tree.root_expanded {
            flatten_project_tree(
                &self.project_tree.dir_cache,
                &self.project_tree.expanded_dirs,
                &self.project_tree.loading_dirs,
                "",
                1,
                query_lower.as_deref(),
                &mut rows,
            );
        }
        rows.retain(|r| !r.is_loading);
        if rows.is_empty() {
            return false;
        }

        let current_path =
            self.project_tree
                .selected_path
                .as_deref()
                .or(match &self.center_tabs.active {
                    crate::workbench::CenterTab::File(path) => Some(path.as_str()),
                    _ => None,
                });
        let cur_idx = current_path
            .and_then(|p| rows.iter().position(|r| r.rel_path == p))
            .unwrap_or(0);

        match key {
            "down" => {
                let next = (cur_idx + 1).min(rows.len() - 1);
                self.project_tree.selected_path = Some(rows[next].rel_path.clone());
                cx.notify();
                true
            }
            "up" => {
                let prev = cur_idx.saturating_sub(1);
                self.project_tree.selected_path = Some(rows[prev].rel_path.clone());
                cx.notify();
                true
            }
            "right" => {
                let row = &rows[cur_idx];
                if row.is_dir {
                    if !row.expanded {
                        let rel = row.rel_path.clone();
                        self.toggle_project_dir(rel, cx);
                    } else if cur_idx + 1 < rows.len() {
                        self.project_tree.selected_path = Some(rows[cur_idx + 1].rel_path.clone());
                        cx.notify();
                    }
                }
                true
            }
            "left" => {
                let row = &rows[cur_idx];
                if row.is_dir && row.expanded {
                    let rel = row.rel_path.clone();
                    self.toggle_project_dir(rel, cx);
                } else if let Some((parent, _)) = row.rel_path.rsplit_once('/') {
                    self.project_tree.selected_path = Some(parent.to_string());
                    cx.notify();
                }
                true
            }
            "enter" => {
                let row = &rows[cur_idx];
                let rel = row.rel_path.clone();
                if row.is_dir {
                    self.toggle_project_dir(rel, cx);
                } else {
                    self.project_tree.selected_path = Some(rel.clone());
                    self.open_project_file_tab(rel, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// Left-dock IntelliJ IDEA Project file explorer (lazy directory tree).
    pub(crate) fn render_project_panel(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Project);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let query_lower = speed_active.then(|| self.shell.speed_search.query.to_ascii_lowercase());

        let repo_path = self.active_repo_path();
        let repo_name = repo_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Repository")
            .to_string();
        let repo_path_str = repo_path.to_string_lossy().to_string();

        let filtered_rows: Option<Vec<FlattenedProjectRow>> = if let Some(ref q) = query_lower {
            let mut out = Vec::new();
            if self.project_tree.root_expanded {
                flatten_project_tree(
                    &self.project_tree.dir_cache,
                    &self.project_tree.expanded_dirs,
                    &self.project_tree.loading_dirs,
                    "",
                    1,
                    Some(q.as_str()),
                    &mut out,
                );
            }
            Some(out)
        } else {
            None
        };
        let rows_slice: &[FlattenedProjectRow] = filtered_rows
            .as_deref()
            .unwrap_or(self.project_tree.flat_rows.as_slice());

        let active_file_path = match &self.center_tabs.active {
            crate::workbench::CenterTab::File(path) => Some(path.as_str()),
            _ => None,
        };
        let selected_tree_path = self
            .project_tree
            .selected_path
            .as_deref()
            .or(active_file_path);
        let sel_bg = if pane_active {
            rgb(t.selected_active)
        } else {
            rgb(t.selected_inactive)
        };
        let row_h = p.s(self.shell.row_height_px as f32);

        let locate_enabled = self.opened_file_in_project_path().is_some();

        let header = div()
            .h(p.s(PANEL_HEADER_HEIGHT_PX as f32))
            .w_full()
            .px(p.s(PANEL_PADDING_X_PX as f32))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(rgb(t.island_border))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(p.font(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if pane_active {
                        t.text_bright
                    } else {
                        t.text_primary
                    }))
                    .child(translate("panel.project")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(TOOLBAR_ICON_GAP_PX as f32))
                    .child(
                        IntIconButton::new("btn-project-locate", "icons/ui/locate.svg", p)
                            .compact()
                            .disabled(!locate_enabled)
                            .tooltip(translate("changes.locate_opened_file"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.select_opened_file_in_project(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-project-refresh", "icons/ui/refresh.svg", p)
                            .compact()
                            .tooltip(translate("toolbar.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.refresh_project_tree(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new(
                            "btn-project-collapse-all",
                            "icons/ui/collapse-all.svg",
                            p,
                        )
                        .compact()
                        .tooltip(translate("changes.collapse_all"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.project_tree.expanded_dirs.clear();
                            this.rebuild_project_flat_rows();
                            cx.notify();
                        })),
                    ),
            );

        let matched_count = rows_slice.len();
        let total_virtual_rows = 1 + matched_count;
        let rows_for_list: Arc<Vec<FlattenedProjectRow>> = Arc::new(rows_slice.to_vec());
        let p_list = p.clone();
        let selected_owned = selected_tree_path.map(ToOwned::to_owned);
        let root_expanded = self.project_tree.root_expanded;

        div()
            .id("project-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .child(header)
            .child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        uniform_list(
                            "project-tree-list",
                            total_virtual_rows,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let t = p_list.tokens;
                                range
                                    .map(|virtual_idx| {
                                        if virtual_idx == 0 {
                                            let is_ctx_root = matches!(
                                                this.context_menu.as_ref().map(|m| &m.target),
                                                Some(
                                                    crate::workbench::ContextMenuTarget::ProjectFs {
                                                        rel_path,
                                                        is_dir: true,
                                                    }
                                                ) if rel_path.is_empty()
                                            );
                                            return div()
                                                .id("project-tree-root")
                                                .w_full()
                                                .h(row_h)
                                                .pl(p_list.s(6.0))
                                                .pr(p_list.s(8.0))
                                                .rounded(p_list.s(4.0))
                                                .flex()
                                                .items_center()
                                                .gap(p_list.s(5.0))
                                                .cursor_pointer()
                                                .when(is_ctx_root, |el| {
                                                    el.bg(rgb(t.selected_active))
                                                })
                                                .when(!is_ctx_root, |el| {
                                                    el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.shell.set_active_pane(pane_id);
                                                    this.project_tree.root_expanded =
                                                        !this.project_tree.root_expanded;
                                                    if this.project_tree.root_expanded {
                                                        this.ensure_project_dir_loaded_async(
                                                            String::new(),
                                                            cx,
                                                        );
                                                    } else {
                                                        this.rebuild_project_flat_rows();
                                                        cx.notify();
                                                    }
                                                }))
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.shell.set_active_pane(pane_id);
                                                            this.open_context_menu(
                                                                f32::from(ev.position.x),
                                                                f32::from(ev.position.y),
                                                                crate::workbench::ContextMenuTarget::ProjectFs {
                                                                    rel_path: String::new(),
                                                                    is_dir: true,
                                                                },
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                .child(p_list.icon(
                                                    if root_expanded {
                                                        "icons/ui/chevron-down.svg"
                                                    } else {
                                                        "icons/ui/chevron-right.svg"
                                                    },
                                                    IconSize::Xs,
                                                    t.text_muted,
                                                ))
                                                .child(p_list.icon(
                                                    "icons/ui/folder.svg",
                                                    IconSize::Sm,
                                                    t.text_secondary,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(p_list.font_body())
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(t.text_bright))
                                                        .whitespace_nowrap()
                                                        .child(repo_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(p_list.font(11.0))
                                                        .text_color(rgb(t.text_muted))
                                                        .truncate()
                                                        .child(repo_path_str.clone()),
                                                )
                                                .into_any_element();
                                        }
                                        let idx = virtual_idx - 1;
                                        let Some(row) = rows_for_list.get(idx) else {
                                            return div().h(row_h).into_any_element();
                                        };
                                        if row.is_loading {
                                            let indent =
                                                p_list.s(6.0 + row.depth as f32 * 14.0 + 16.0);
                                            return div()
                                                .id(SharedString::from(format!(
                                                    "project-loading-{idx}"
                                                )))
                                                .w_full()
                                                .h(row_h)
                                                .pl(indent)
                                                .pr(p_list.s(8.0))
                                                .flex()
                                                .items_center()
                                                .text_size(p_list.font(11.0))
                                                .text_color(rgb(t.text_muted))
                                                .child(translate("project.loading_dir"))
                                                .into_any_element();
                                        }
                                        if row.is_dir {
                                            let indent = p_list.s(6.0 + row.depth as f32 * 14.0);
                                            let muted_dir = is_muted_project_dir(&row.name);
                                            let git_tint = this
                                                .project_tree.git_tint_dirs
                                                .get(&row.rel_path)
                                                .copied()
                                                .map(|k| change_kind_color(k, &p_list));
                                            let selected =
                                                selected_owned.as_deref() == Some(row.rel_path.as_str());
                                            let dir_text_color = git_tint.unwrap_or(if muted_dir {
                                                t.text_muted
                                            } else {
                                                t.text_primary
                                            });
                                            let dir_icon_color = git_tint.unwrap_or(t.text_muted);
                                            let rel = row.rel_path.clone();
                                            let ctx_rel = row.rel_path.clone();
                                            div()
                                                .id(SharedString::from(format!("project-dir-{idx}")))
                                                .w_full()
                                                .h(row_h)
                                                .pl(indent)
                                                .pr(p_list.s(8.0))
                                                .rounded(p_list.s(4.0))
                                                .flex()
                                                .items_center()
                                                .gap(p_list.s(5.0))
                                                .cursor_pointer()
                                                .when(selected, |s| s.bg(sel_bg))
                                                .hover(move |s| {
                                                    if selected {
                                                        s
                                                    } else {
                                                        s.bg(rgb(t.hover_surface))
                                                    }
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.shell.set_active_pane(pane_id);
                                                    this.project_tree.selected_path = Some(rel.clone());
                                                    this.toggle_project_dir(rel.clone(), cx);
                                                }))
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.shell.set_active_pane(pane_id);
                                                            this.project_tree.selected_path =
                                                                Some(ctx_rel.clone());
                                                            this.open_context_menu(
                                                                f32::from(ev.position.x),
                                                                f32::from(ev.position.y),
                                                                crate::workbench::ContextMenuTarget::ProjectFs {
                                                                    rel_path: ctx_rel.clone(),
                                                                    is_dir: true,
                                                                },
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                .child(p_list.icon(
                                                    if row.expanded {
                                                        "icons/ui/chevron-down.svg"
                                                    } else {
                                                        "icons/ui/chevron-right.svg"
                                                    },
                                                    IconSize::Xs,
                                                    t.text_muted,
                                                ))
                                                .child(p_list.icon(
                                                    "icons/ui/folder.svg",
                                                    IconSize::Sm,
                                                    dir_icon_color,
                                                ))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(p_list.font_body())
                                                        .text_color(rgb(dir_text_color))
                                                        .truncate()
                                                        .child(row.name.clone()),
                                                )
                                                .into_any_element()
                                        } else {
                                            let indent =
                                                p_list.s(6.0 + row.depth as f32 * 14.0 + 16.0);
                                            let selected =
                                                selected_owned.as_deref() == Some(row.rel_path.as_str());
                                            let file_git_color = this
                                                .project_tree.git_tint_files
                                                .get(&row.rel_path)
                                                .copied()
                                                .map(|k| change_kind_color(k, &p_list));
                                            let file_text_color =
                                                file_git_color.unwrap_or(t.text_primary);
                                            let file_icon_color =
                                                file_git_color.unwrap_or(t.text_muted);
                                            let rel = row.rel_path.clone();
                                            let ctx_rel = row.rel_path.clone();
                                            div()
                                                .id(SharedString::from(format!("project-file-{idx}")))
                                                .w_full()
                                                .h(row_h)
                                                .pl(indent)
                                                .pr(p_list.s(8.0))
                                                .rounded(p_list.s(4.0))
                                                .flex()
                                                .items_center()
                                                .gap(p_list.s(6.0))
                                                .cursor_pointer()
                                                .when(selected, |s| s.bg(sel_bg))
                                                .hover(move |s| {
                                                    if selected {
                                                        s
                                                    } else {
                                                        s.bg(rgb(t.hover_surface))
                                                    }
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.shell.set_active_pane(pane_id);
                                                    this.project_tree.selected_path = Some(rel.clone());
                                                    this.open_project_file_tab(rel.clone(), cx);
                                                }))
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.shell.set_active_pane(pane_id);
                                                            this.project_tree.selected_path =
                                                                Some(ctx_rel.clone());
                                                            this.open_context_menu(
                                                                f32::from(ev.position.x),
                                                                f32::from(ev.position.y),
                                                                crate::workbench::ContextMenuTarget::ProjectFs {
                                                                    rel_path: ctx_rel.clone(),
                                                                    is_dir: false,
                                                                },
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                .child(p_list.icon(
                                                    "icons/ui/file.svg",
                                                    IconSize::Sm,
                                                    file_icon_color,
                                                ))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(p_list.font_body())
                                                        .text_color(rgb(file_text_color))
                                                        .truncate()
                                                        .child(row.name.clone()),
                                                )
                                                .into_any_element()
                                        }
                                    })
                                    .collect()
                            }),
                        )
                        .size_full()
                        .p(p.s(4.0))
                        .track_scroll(&self.project_tree.scroll_handle),
                    )
                    .child(IntScrollbar::vertical(&self.project_tree.scroll_handle)),
            )
            .when(speed_active, |el| {
                el.child(
                    IntSpeedSearchBar::new(
                        self.shell.speed_search.query.clone(),
                        matched_count,
                        matched_count,
                        p,
                    )
                    .on_clear(cx.listener(|this, _, _, cx| {
                        this.shell.speed_search.clear();
                        cx.notify();
                    })),
                )
            })
            .into_any_element()
    }

    /// Load a text file into `self.file_editor.editor` for read-only viewing (free text selection,
    /// cursor navigation, and copy) without entering edit mode or jumping scroll on Edit/Done.
    pub(crate) fn sync_file_editor_for_view(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_text_tab =
            self.center_tabs.files.iter().any(|t| {
                t.rel_path == rel_path && matches!(t.content, FileViewerContent::Text { .. })
            });
        if !is_text_tab {
            return;
        }
        // Never eagerly mount `IntCodeEditor` (Rope + full-file syntax highlighter) for Markdown
        // files viewed in `Preview` mode — keeps 1–2 MiB Markdown previews ~30 MiB lighter.
        if graft_markdown::is_markdown_path(rel_path)
            && self.state.markdown_view_mode == crate::views::markdown::MarkdownViewMode::Preview
        {
            return;
        }
        let root = self.active_repo_path();
        let Ok((text, uses_crlf)) = read_editable_file(&root, rel_path) else {
            return;
        };
        let lang = detect_language(Path::new(rel_path), text.lines().next())
            .gpui_language_name()
            .unwrap_or("text");
        let total_line_count = text.lines().count();
        let file_editor = self.ensure_file_editor(window, cx);
        self.file_editor.syncing = true;
        file_editor.update(cx, |ed, cx| {
            ed.set_value(text, window, cx);
            ed.set_highlighter(lang, cx);
        });
        self.file_editor.syncing = false;
        self.file_editor.loaded_path = Some(rel_path.to_string());
        self.file_editor.crlf = uses_crlf;
        // Once `EditorState` owns the active file's Rope + incremental highlighter, drop the
        // redundant per-line `Vec<String>` and `HighlightedLines` from `tab.content` so we never
        // hold two full copies of the file and syntax tokens in RAM simultaneously.
        if let Some(tab) = self
            .center_tabs
            .files
            .iter_mut()
            .find(|t| t.rel_path == rel_path)
            && let FileViewerContent::Text {
                lines,
                syntax_lines,
                total_lines,
                truncated,
            } = &mut tab.content
        {
            lines.clear();
            lines.shrink_to_fit();
            *syntax_lines = HighlightedLines::default();
            *total_lines = total_line_count;
            *truncated = total_line_count > MAX_VIEWER_LINES;
        }
    }

    /// Enter inline edit mode for an open `CenterTab::File(path)` tab, preserving scroll and
    /// cursor position when the file is already loaded in `self.file_editor.editor`.
    pub(crate) fn enter_file_edit_mode(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_editor.path.as_deref() == Some(rel_path) {
            let file_editor = self.ensure_file_editor(window, cx);
            file_editor.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(dirty_other) = self.active_dirty_file_path()
            && dirty_other != rel_path
        {
            self.push_toast(
                translate("file_viewer.edit_failed"),
                translate("file_viewer.unsaved_other"),
                true,
                cx,
            );
            return;
        }
        if self.file_editor.loaded_path.as_deref() != Some(rel_path) {
            let root = self.active_repo_path();
            let (text, uses_crlf) = match read_editable_file(&root, rel_path) {
                Ok(res) => res,
                Err(err) => {
                    self.push_toast(translate("file_viewer.edit_failed"), err, true, cx);
                    return;
                }
            };
            let lang = detect_language(Path::new(rel_path), text.lines().next())
                .gpui_language_name()
                .unwrap_or("text");
            let file_editor = self.ensure_file_editor(window, cx);
            self.file_editor.syncing = true;
            file_editor.update(cx, |ed, cx| {
                ed.set_value(text, window, cx);
                ed.set_highlighter(lang, cx);
            });
            self.file_editor.syncing = false;
            self.file_editor.loaded_path = Some(rel_path.to_string());
            self.file_editor.crlf = uses_crlf;
        }
        let file_editor = self.ensure_file_editor(window, cx);
        self.file_editor.path = Some(rel_path.to_string());
        self.file_editor.dirty = false;
        self.shell.set_active_pane(ActivePane::DiffOrMerge);
        file_editor.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(crate) fn save_active_file_editor(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rel_path) = self.file_editor.path.clone() else {
            return false;
        };
        let Some(editor) = self.file_editor.editor.as_ref() else {
            return false;
        };
        let content = editor.read(cx).value().to_string();
        let root = self.active_repo_path();
        let crlf = self.file_editor.crlf;
        let req_gen = self.repo_generation;
        let bg_rt = std::sync::Arc::clone(&self.bg_rt);
        let rel_bg = rel_path.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::workbench::run_bg(&bg_rt, async move {
                tokio::task::spawn_blocking(move || -> Result<CenterFileTab, String> {
                    write_editable_file(&root, &rel_bg, &content, crlf)?;
                    Ok(load_readonly_file_tab(&root, &rel_bg))
                })
                .await
                .map_err(|e| e.to_string())?
            })
            .await;
            let _ = this.update(cx, |view, cx| {
                if view.repo_generation != req_gen || !view.has_valid_repo {
                    return;
                }
                match result {
                    Ok(Ok(mut reloaded)) => {
                        if view.file_editor.path.as_deref() == Some(rel_path.as_str()) {
                            view.file_editor.dirty = false;
                        }
                        if let Some(entry) = view
                            .center_tabs
                            .files
                            .iter_mut()
                            .find(|f| f.rel_path == rel_path)
                        {
                            let prev_wrap = entry.soft_wrap;
                            let prev_line = entry.selected_line;
                            reloaded.soft_wrap = prev_wrap;
                            if let FileViewerContent::Text { total_lines, .. } = &reloaded.content {
                                reloaded.selected_line =
                                    prev_line.filter(|&ln| ln >= 1 && ln <= *total_lines);
                            }
                            *entry = reloaded;
                        }
                        if graft_markdown::is_markdown_path(&rel_path) {
                            view.markdown_previews.remove(&rel_path);
                            if view.state.markdown_view_mode
                                != crate::views::markdown::MarkdownViewMode::Source
                            {
                                view.ensure_project_markdown_preview(&rel_path, None, cx);
                            }
                        }
                        view.push_toast(
                            translate("file_viewer.saved"),
                            rel_path.clone(),
                            false,
                            cx,
                        );
                        view.load_file_tab_git_gutter(rel_path, cx);
                        view.reload_active_worktree_status(cx);
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        view.push_toast(translate("file_viewer.save_failed"), err, true, cx);
                        cx.notify();
                    }
                    Err(err) => {
                        view.push_toast(
                            translate("file_viewer.save_failed"),
                            err.to_string(),
                            true,
                            cx,
                        );
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        true
    }

    pub(crate) fn exit_file_edit_mode(&mut self, cx: &mut Context<Self>) {
        if self.file_editor.dirty {
            // Discard unsaved edits by forcing a fresh reload from disk on the next frame.
            self.file_editor.loaded_path = None;
        }
        self.file_editor.path = None;
        self.file_editor.dirty = false;
        cx.notify();
    }

    pub(crate) fn render_file_viewer_pane(
        &self,
        rel_path: &str,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let theme = Theme::global(cx);
        let Some(tab) = self
            .center_tabs
            .files
            .iter()
            .find(|f| f.rel_path == rel_path)
        else {
            return div().size_full().into_any_element();
        };

        let selected_line = match &tab.content {
            FileViewerContent::Large(h) => h.inner.lock().ok().and_then(|g| g.selected_line),
            _ => tab.selected_line,
        };
        let soft_wrap = tab.soft_wrap;
        let large_handle = match &tab.content {
            FileViewerContent::Large(h) => Some(Arc::clone(h)),
            _ => None,
        };
        let is_large = large_handle.is_some();
        let is_markdown = graft_markdown::is_markdown_path(&tab.rel_path);
        let is_markdown_text = is_markdown && matches!(tab.content, FileViewerContent::Text { .. });
        let md_mode = self.state.markdown_view_mode;
        let md_toc_open = is_markdown_text
            && self
                .markdown_previews
                .get(&tab.rel_path)
                .is_some_and(|st| st.toc_open);
        let is_editing = self.file_editor.path.as_deref() == Some(tab.rel_path.as_str())
            || large_handle.as_ref().is_some_and(|h| h.is_edit_mode());
        let is_dirty = (self.file_editor.path.as_deref() == Some(tab.rel_path.as_str())
            && self.file_editor.dirty)
            || large_handle.as_ref().is_some_and(|h| h.is_dirty());
        let can_edit_large = large_handle
            .as_ref()
            .is_some_and(|h| h.is_indexed() && h.readonly_reason().is_none());
        let large_save_blocked = large_handle.as_ref().is_some_and(|h| {
            h.inner.lock().ok().is_some_and(|g| {
                g.external_conflict == Some(graft_large_text::IntegrityState::BackingCorrupted)
            })
        });
        let can_edit = matches!(&tab.content, FileViewerContent::Text { .. }) || can_edit_large;
        let can_find = can_edit || is_large;
        let editor_backed = matches!(&tab.content, FileViewerContent::Text { .. })
            && (is_editing
                || self.file_editor.loaded_path.as_deref() == Some(tab.rel_path.as_str()));
        let breadcrumb = tab.rel_path.split('/').collect::<Vec<_>>().join(" › ");
        let path_copy = tab.rel_path.clone();
        let path_wrap = tab.rel_path.clone();
        let path_reload = tab.rel_path.clone();
        let path_select = tab.rel_path.clone();
        let path_edit_btn = tab.rel_path.clone();

        let selected_line_text: Option<String> = match selected_line {
            Some(ln) if ln >= 1 => {
                if editor_backed && let Some(ed) = self.file_editor.editor.as_ref() {
                    ed.read(cx)
                        .value()
                        .lines()
                        .nth(ln - 1)
                        .map(|l| l.trim_end_matches('\r').to_string())
                } else if let FileViewerContent::Text { lines, .. } = &tab.content {
                    lines.get(ln - 1).cloned()
                } else {
                    None
                }
            }
            _ => None,
        };

        let (find_matches, find_regex_invalid): (Vec<usize>, bool) = if self.file_find.open {
            match self.collect_file_viewer_find_matches(&tab.rel_path, cx) {
                Ok(m) => (m, false),
                Err(_) => (Vec::new(), true),
            }
        } else {
            (Vec::new(), false)
        };
        let find_match_set: HashSet<usize> = find_matches.iter().copied().collect();
        let active_find_line: Option<usize> = if find_matches.is_empty() {
            None
        } else {
            Some(find_matches[self.file_find.match_idx % find_matches.len()])
        };

        let line_count_label = match &tab.content {
            FileViewerContent::Text { total_lines, .. } => format!("{total_lines} lines"),
            FileViewerContent::Large(handle) => {
                let sz = format_byte_size_short(handle.file_size());
                if handle.is_indexed() {
                    format!("{sz} · {} lines", handle.line_count())
                } else {
                    let pct = (handle.progress.fraction() * 100.0).round() as u32;
                    format!("{sz} · {pct}%")
                }
            }
            FileViewerContent::Binary { size_bytes } => format!("{size_bytes} bytes"),
            FileViewerContent::Error(_) => "Error".to_string(),
        };

        let meta_bar = div()
            .h(p.s(28.0))
            .w_full()
            .px(p.s(12.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(8.0))
            .bg(rgb(t.panel_surface))
            .border_b_1()
            .border_color(rgb(t.hairline_border))
            .flex_shrink_0()
            .child(
                div()
                    .id("file-viewer-breadcrumb")
                    .flex_1()
                    .min_w_0()
                    .px(p.s(4.0))
                    .py(p.s(2.0))
                    .rounded(p.s(4.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .text_size(p.font(11.0))
                    .text_color(rgb(t.text_secondary))
                    .truncate()
                    .on_click(cx.listener(move |_this, _, _, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(path_copy.clone()));
                    }))
                    .child(breadcrumb),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .flex_shrink_0()
                    .when(is_markdown_text, |el| {
                        use crate::views::markdown::MarkdownViewMode;
                        let rel_src = tab.rel_path.clone();
                        let rel_split = tab.rel_path.clone();
                        let rel_prev = tab.rel_path.clone();
                        let rel_toc = tab.rel_path.clone();
                        let seg_btn = |id: &'static str,
                                       label: String,
                                       active: bool,
                                       target_mode: MarkdownViewMode,
                                       rel_click: String| {
                            div()
                                .id(id)
                                .h(p.s(20.0))
                                .px(p.s(7.0))
                                .rounded(p.s(3.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(p.font(11.0))
                                .text_color(rgb(if active {
                                    t.text_bright
                                } else {
                                    t.text_secondary
                                }))
                                .when(active, |d| d.bg(rgb(t.selected_active)))
                                .when(!active, |d| d.hover(move |s| s.bg(rgb(t.hover_surface))))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.set_project_markdown_mode(
                                        &rel_click,
                                        target_mode,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(label)
                        };
                        el.child(
                            div()
                                .p(p.s(1.0))
                                .rounded(p.s(4.0))
                                .border_1()
                                .border_color(rgb(t.hairline_border))
                                .bg(rgb(t.editor_bg))
                                .flex()
                                .items_center()
                                .gap(p.s(1.0))
                                .child(seg_btn(
                                    "btn-md-mode-source",
                                    translate("markdown.mode_source"),
                                    md_mode == MarkdownViewMode::Source,
                                    MarkdownViewMode::Source,
                                    rel_src,
                                ))
                                .child(seg_btn(
                                    "btn-md-mode-split",
                                    translate("markdown.mode_split"),
                                    md_mode == MarkdownViewMode::Split,
                                    MarkdownViewMode::Split,
                                    rel_split,
                                ))
                                .child(seg_btn(
                                    "btn-md-mode-preview",
                                    translate("markdown.mode_preview"),
                                    md_mode == MarkdownViewMode::Preview,
                                    MarkdownViewMode::Preview,
                                    rel_prev,
                                )),
                        )
                        .when(md_mode != MarkdownViewMode::Source, |el2| {
                            el2.child(
                                IntIconButton::new("btn-md-toc-toggle", "icons/ui/dock.svg", p)
                                    .toolbar()
                                    .active(md_toc_open)
                                    .tooltip(translate("markdown.toc_toggle"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_markdown_toc(
                                            &crate::views::markdown::render::MarkdownPreviewOwner::ProjectFile(
                                                rel_toc.clone(),
                                            ),
                                            cx,
                                        );
                                    })),
                            )
                        })
                    })
                    .when_some(selected_line, |el, ln| {
                        let copy_text = selected_line_text.clone();
                        el.child(
                            div()
                                .id("btn-file-viewer-goto-ln")
                                .px(p.s(5.0))
                                .py(p.s(2.0))
                                .rounded(p.s(4.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_secondary))
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_file_viewer_goto(window, cx);
                                }))
                                .child(format!("Ln {ln}")),
                        )
                        .when_some(copy_text, |el, line_str| {
                            el.child(
                                IntButton::new(
                                    "btn-file-viewer-copy-line",
                                    translate("file_viewer.copy_line"),
                                    p,
                                )
                                .variant(IntButtonVariant::Ghost)
                                .compact()
                                .on_click(cx.listener(
                                    move |_this, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            line_str.clone(),
                                        ));
                                    },
                                )),
                            )
                        })
                    })
                    .when(can_find && selected_line.is_none(), |el| {
                        el.child(
                            div()
                                .id("btn-file-viewer-goto-empty")
                                .px(p.s(5.0))
                                .py(p.s(2.0))
                                .rounded(p.s(4.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_muted))
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_file_viewer_goto(window, cx);
                                }))
                                .child("Ln —"),
                        )
                    })
                    .when(can_find, |el| {
                        el.child(
                            IntIconButton::new("btn-file-viewer-find", "icons/ui/search.svg", p)
                                .compact()
                                .active(self.file_find.open)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    if this.file_find.open {
                                        this.file_find.open = false;
                                        this.file_find.replace_open = false;
                                        this.notify_file_editor(cx);
                                    } else {
                                        this.open_file_viewer_find(false, window, cx);
                                    }
                                })),
                        )
                    })
                    .child(IntBadge::neutral(tab.language.display_name(), p))
                    .child(
                        div()
                            .text_size(p.font(11.0))
                            .text_color(rgb(t.text_muted))
                            .whitespace_nowrap()
                            .child(line_count_label),
                    )
                    .when(!editor_backed && !is_large, |el| {
                        let path_wrap = path_wrap.clone();
                        el.child(
                            IntButton::new(
                                "btn-file-viewer-wrap",
                                translate("file_viewer.wrap"),
                                p,
                            )
                            .variant(if soft_wrap {
                                IntButtonVariant::Secondary
                            } else {
                                IntButtonVariant::Ghost
                            })
                            .compact()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(entry) = this
                                        .center_tabs
                                        .files
                                        .iter_mut()
                                        .find(|f| f.rel_path == path_wrap)
                                    {
                                        entry.soft_wrap = !entry.soft_wrap;
                                        this.notify_file_editor(cx);
                                    }
                                },
                            )),
                        )
                    })
                    .child(
                        IntIconButton::new("btn-file-viewer-reload", "icons/ui/refresh.svg", p)
                            .compact()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let root = this.active_repo_path();
                                let req_gen = this.repo_generation;
                                let bg_rt = std::sync::Arc::clone(&this.bg_rt);
                                let rel_bg = path_reload.clone();
                                let rel_ui = path_reload.clone();
                                cx.spawn(async move |this, cx| {
                                    let reloaded = crate::workbench::run_bg(&bg_rt, async move {
                                        tokio::task::spawn_blocking(move || {
                                            load_readonly_file_tab(&root, &rel_bg)
                                        })
                                        .await
                                        .ok()
                                    })
                                    .await
                                    .ok()
                                    .flatten();
                                    let _ = this.update(cx, |view, cx| {
                                        if view.repo_generation != req_gen || !view.has_valid_repo {
                                            return;
                                        }
                                        if let Some(mut reloaded) = reloaded
                                            && let Some(entry) = view
                                                .center_tabs
                                                .files
                                                .iter_mut()
                                                .find(|f| f.rel_path == rel_ui)
                                        {
                                            let prev_wrap = entry.soft_wrap;
                                            let prev_line = entry.selected_line;
                                            reloaded.soft_wrap = prev_wrap;
                                            if let FileViewerContent::Text { total_lines, .. } =
                                                &reloaded.content
                                            {
                                                reloaded.selected_line = prev_line
                                                    .filter(|&ln| ln >= 1 && ln <= *total_lines);
                                            }
                                            if let FileViewerContent::Large(old_h) = &entry.content
                                            {
                                                old_h.cancel_background_work();
                                            }
                                            if view
                                                .center_tabs
                                                .large_editor
                                                .as_ref()
                                                .is_some_and(|(p, _)| p == &rel_ui)
                                            {
                                                view.center_tabs.large_editor = None;
                                            }
                                            let new_large = match &reloaded.content {
                                                FileViewerContent::Large(h) => Some(Arc::clone(h)),
                                                _ => None,
                                            };
                                            *entry = reloaded;
                                            if let Some(h) = new_large {
                                                view.ensure_large_file_indexing(
                                                    rel_ui.clone(),
                                                    h,
                                                    cx,
                                                );
                                            }
                                            if view.file_editor.path.as_deref()
                                                == Some(rel_ui.as_str())
                                            {
                                                view.file_editor.path = None;
                                                view.file_editor.dirty = false;
                                                view.file_editor.crlf = false;
                                            }
                                            if view.file_editor.loaded_path.as_deref()
                                                == Some(rel_ui.as_str())
                                            {
                                                view.file_editor.loaded_path = None;
                                            }
                                            view.load_file_tab_git_gutter(rel_ui.clone(), cx);
                                            cx.notify();
                                        }
                                    });
                                })
                                .detach();
                            })),
                    )
                    .when(is_editing, |el| {
                        let save_rel = tab.rel_path.clone();
                        let save_disabled = is_large && is_dirty && large_save_blocked;
                        el.child(
                            IntButton::new(
                                "btn-file-viewer-save",
                                if is_dirty {
                                    translate("file_viewer.save")
                                } else {
                                    translate("file_viewer.done")
                                },
                                p,
                            )
                            .variant(if is_dirty {
                                IntButtonVariant::Secondary
                            } else {
                                IntButtonVariant::Ghost
                            })
                            .icon_colored(
                                "icons/ui/check.svg",
                                if is_dirty { t.accent } else { t.text_secondary },
                            )
                            .compact()
                            .disabled(save_disabled)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if is_large {
                                        if is_dirty {
                                            this.save_large_file(&save_rel, false, cx);
                                        } else {
                                            this.exit_large_file_edit_mode(&save_rel, cx);
                                        }
                                    } else if is_dirty {
                                        if this.save_active_file_editor(cx) {
                                            this.exit_file_edit_mode(cx);
                                        }
                                    } else {
                                        this.exit_file_edit_mode(cx);
                                    }
                                },
                            )),
                        )
                    })
                    .when(!is_editing && can_edit, |el| {
                        let p_btn = path_edit_btn.clone();
                        el.child(
                            IntButton::new(
                                "btn-file-viewer-edit",
                                translate("file_viewer.edit"),
                                p,
                            )
                            .variant(IntButtonVariant::Ghost)
                            .icon("icons/ui/edit.svg")
                            .compact()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if is_large {
                                        this.enter_large_file_edit_mode(&p_btn, window, cx);
                                    } else {
                                        this.enter_file_edit_mode(&p_btn, window, cx);
                                    }
                                },
                            )),
                        )
                    })
                    .when(!is_editing && !can_edit, |el| {
                        el.child(IntBadge::neutral(translate("file_viewer.read_only"), p))
                    }),
            );

        let body: AnyElement = if editor_backed {
            div()
                .id("editable-file-editor-body")
                .flex_1()
                .min_h_0()
                .size_full()
                .bg(rgb(t.editor_bg))
                .text_size(p.code_font(12.0))
                .line_height(p.s(VIEWER_LINE_HEIGHT_PX))
                .when_some(self.file_editor.editor.as_ref(), |this, editor| {
                    this.child(
                        IntCodeEditor::new(editor)
                            .bordered(false)
                            .readonly(!is_editing)
                            .h_full(),
                    )
                })
                .into_any_element()
        } else {
            match &tab.content {
                FileViewerContent::Large(handle) => {
                    self.render_large_file_viewer(tab, handle, p, window, cx)
                }
                FileViewerContent::Binary { size_bytes } => div()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .bg(rgb(t.editor_bg))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(p.s(6.0))
                    .child(p.icon("icons/ui/file.svg", IconSize::Lg, t.text_muted))
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(format!(
                                "Binary or oversized file ({:.1} KB) — preview skipped.",
                                *size_bytes as f64 / 1024.0
                            )),
                    )
                    .into_any_element(),
                FileViewerContent::Error(msg) => div()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .bg(rgb(t.editor_bg))
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(p.s(20.0))
                    .text_size(p.font(12.0))
                    .text_color(rgb(t.danger))
                    .child(msg.clone())
                    .into_any_element(),
                FileViewerContent::Text {
                    lines,
                    syntax_lines,
                    total_lines,
                    truncated,
                } => {
                    let digits = (*total_lines).max(1).to_string().len();
                    let gutter_w = p.s((digits as f32 * 8.0 + 24.0).max(42.0));
                    let line_h = p.s(VIEWER_LINE_HEIGHT_PX);
                    let code_font_px = p.code_font(12.0);
                    let gutter_font_px = p.font(11.0);

                    let line_count = lines.len();
                    let total_virtual_rows = line_count + usize::from(*truncated);
                    let total_lines_copy = *total_lines;
                    let truncated_copy = *truncated;
                    let tab_rel_path = tab.rel_path.clone();

                    if !soft_wrap {
                        let p_vlist = p.clone();
                        let find_match_rc = std::rc::Rc::new(find_match_set);
                        let scroll_handle = self.file_viewer_scroll_handle.clone();
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .size_full()
                            .bg(rgb(t.editor_bg))
                            .py(p.s(6.0))
                            .child(
                                uniform_list(
                                    "readonly-file-viewer-vlist",
                                    total_virtual_rows,
                                    cx.processor(
                                        move |this, range: std::ops::Range<usize>, _window, cx| {
                                            let theme = Theme::global(cx);
                                            let t = p_vlist.tokens;
                                            let Some(cur_tab) = this
                                                .center_tabs.files
                                                .iter()
                                                .find(|f| f.rel_path == tab_rel_path)
                                            else {
                                                return Vec::new();
                                            };
                                            let FileViewerContent::Text {
                                                lines,
                                                syntax_lines,
                                                ..
                                            } = &cur_tab.content
                                            else {
                                                return Vec::new();
                                            };
                                            let cur_selected = cur_tab.selected_line;
                                            let mut items = Vec::with_capacity(range.len());
                                            for idx in range {
                                                if idx >= lines.len() {
                                                    if truncated_copy {
                                                        items.push(
                                                            div()
                                                                .id("file-viewer-truncated-row")
                                                                .h(line_h)
                                                                .px(p_vlist.s(16.0))
                                                                .flex()
                                                                .items_center()
                                                                .text_size(p_vlist.font(11.0))
                                                                .text_color(rgb(t.text_muted))
                                                                .child(format!(
                                                                    "Showing first {MAX_VIEWER_LINES} of {total_lines_copy} lines (read-only preview)."
                                                                ))
                                                                .into_any_element(),
                                                        );
                                                    }
                                                    continue;
                                                }
                                                let line = &lines[idx];
                                                let line_no = idx + 1;
                                                let is_selected = cur_selected == Some(line_no);
                                                let is_active_find =
                                                    active_find_line == Some(line_no);
                                                let is_find_match =
                                                    find_match_rc.contains(&line_no);
                                                let path_for_line = tab_rel_path.clone();
                                                let display_line = if line.is_empty() {
                                                    " ".to_string()
                                                } else {
                                                    line.clone()
                                                };
                                                let highlights = resolve_captures_style(
                                                    syntax_lines.line(idx),
                                                    theme,
                                                );
                                                let styled = if highlights.is_empty() {
                                                    StyledText::new(display_line)
                                                } else {
                                                    StyledText::new(display_line)
                                                        .with_highlights(highlights)
                                                };
                                                let row_bg = if is_active_find {
                                                    Some(rgb(t.selected_active))
                                                } else if is_find_match {
                                                    Some(rgb(t.island_tab_active_bg))
                                                } else if is_selected {
                                                    Some(rgb(t.selected_inactive))
                                                } else {
                                                    None
                                                };
                                                let gutter_mark = cur_tab.git_gutter.get(&line_no).copied();
                                                let gutter_bar_color = gutter_mark.map(|m| match m {
                                                    GitGutterMark::Added => t.diff_add_gutter,
                                                    GitGutterMark::Modified => t.diff_mod_gutter,
                                                    GitGutterMark::DeletedAbove => t.diff_del_gutter,
                                                });
                                                items.push(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "file-viewer-line-{idx}"
                                                        )))
                                                        .h(line_h)
                                                        .w_full()
                                                        .flex()
                                                        .items_start()
                                                        .cursor_pointer()
                                                        .when_some(row_bg, |s, bg| s.bg(bg))
                                                        .when(row_bg.is_none(), |s| {
                                                            s.hover(move |h| {
                                                                h.bg(rgb(t.hover_surface))
                                                            })
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this,
                                                                  ev: &ClickEvent,
                                                                  window,
                                                                  cx| {
                                                                cx.stop_propagation();
                                                                this.shell.set_active_pane(
                                                                    ActivePane::DiffOrMerge,
                                                                );
                                                                if ev.click_count() >= 2 {
                                                                    this.enter_file_edit_mode(
                                                                        &path_for_line,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                    return;
                                                                }
                                                                if let Some(entry) = this
                                                                    .center_tabs.files
                                                                    .iter_mut()
                                                                    .find(|f| {
                                                                        f.rel_path == path_for_line
                                                                    })
                                                                {
                                                                    entry.selected_line =
                                                                        Some(line_no);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .w(px(3.0))
                                                                .h(if matches!(
                                                                    gutter_mark,
                                                                    Some(GitGutterMark::DeletedAbove)
                                                                ) {
                                                                    px(4.0)
                                                                } else {
                                                                    line_h
                                                                })
                                                                .flex_shrink_0()
                                                                .when_some(gutter_bar_color, |s, c| {
                                                                    s.bg(rgb(c))
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(gutter_w)
                                                                .h(line_h)
                                                                .pr(p_vlist.s(12.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_end()
                                                                .flex_shrink_0()
                                                                .border_r_1()
                                                                .border_color(rgb(
                                                                    t.hairline_border,
                                                                ))
                                                                .font_family(
                                                                    p_vlist.mono_font.clone(),
                                                                )
                                                                .text_size(gutter_font_px)
                                                                .font_weight(if is_selected {
                                                                    FontWeight::MEDIUM
                                                                } else {
                                                                    FontWeight::NORMAL
                                                                })
                                                                .text_color(rgb(if is_selected {
                                                                    t.text_bright
                                                                } else {
                                                                    t.text_muted
                                                                }))
                                                                .child(line_no.to_string()),
                                                        )
                                                        .child(
                                                            div()
                                                                .pl(p_vlist.s(12.0))
                                                                .pr(p_vlist.s(16.0))
                                                                .py(p_vlist.s(1.0))
                                                                .whitespace_nowrap()
                                                                .font_family(
                                                                    p_vlist.mono_font.clone(),
                                                                )
                                                                .text_size(code_font_px)
                                                                .text_color(rgb(t.text_primary))
                                                                .child(styled),
                                                        )
                                                        .into_any_element(),
                                                );
                                            }
                                            items
                                        },
                                    ),
                                )
                                .size_full()
                                .track_scroll(&scroll_handle),
                            )
                            .child(IntScrollbar::vertical(&scroll_handle))
                            .into_any_element()
                    } else {
                        let rows = lines.iter().enumerate().map(|(idx, line)| {
                            let line_no = idx + 1;
                            let is_selected = selected_line == Some(line_no);
                            let is_active_find = active_find_line == Some(line_no);
                            let is_find_match = find_match_set.contains(&line_no);
                            let path_for_line = path_select.clone();
                            let display_line = if line.is_empty() {
                                " ".to_string()
                            } else {
                                line.clone()
                            };
                            let highlights = resolve_captures_style(syntax_lines.line(idx), theme);
                            let styled = if highlights.is_empty() {
                                StyledText::new(display_line)
                            } else {
                                StyledText::new(display_line).with_highlights(highlights)
                            };

                            let row_bg = if is_active_find {
                                Some(rgb(t.selected_active))
                            } else if is_find_match {
                                Some(rgb(t.island_tab_active_bg))
                            } else if is_selected {
                                Some(rgb(t.selected_inactive))
                            } else {
                                None
                            };

                            let gutter_mark = tab.git_gutter.get(&line_no).copied();
                            let gutter_bar_color = gutter_mark.map(|m| match m {
                                GitGutterMark::Added => t.diff_add_gutter,
                                GitGutterMark::Modified => t.diff_mod_gutter,
                                GitGutterMark::DeletedAbove => t.diff_del_gutter,
                            });

                            div()
                                .id(SharedString::from(format!("file-viewer-line-{idx}")))
                                .min_h(line_h)
                                .w_full()
                                .flex()
                                .items_start()
                                .cursor_pointer()
                                .when_some(row_bg, |s, bg| s.bg(bg))
                                .when(row_bg.is_none(), |s| {
                                    s.hover(move |h| h.bg(rgb(t.hover_surface)))
                                })
                                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.shell.set_active_pane(ActivePane::DiffOrMerge);
                                    if ev.click_count() >= 2 {
                                        this.enter_file_edit_mode(&path_for_line, window, cx);
                                        return;
                                    }
                                    if let Some(entry) = this
                                        .center_tabs
                                        .files
                                        .iter_mut()
                                        .find(|f| f.rel_path == path_for_line)
                                    {
                                        entry.selected_line = Some(line_no);
                                        cx.notify();
                                    }
                                }))
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h(
                                            if matches!(
                                                gutter_mark,
                                                Some(GitGutterMark::DeletedAbove)
                                            ) {
                                                px(4.0)
                                            } else {
                                                line_h
                                            },
                                        )
                                        .flex_shrink_0()
                                        .when_some(gutter_bar_color, |s, c| s.bg(rgb(c))),
                                )
                                .child(
                                    div()
                                        .w(gutter_w)
                                        .h(line_h)
                                        .pr(p.s(12.0))
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .flex_shrink_0()
                                        .border_r_1()
                                        .border_color(rgb(t.hairline_border))
                                        .font_family(p.mono_font.clone())
                                        .text_size(gutter_font_px)
                                        .font_weight(if is_selected {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(if is_selected {
                                            t.text_bright
                                        } else {
                                            t.text_muted
                                        }))
                                        .child(line_no.to_string()),
                                )
                                .child(
                                    div()
                                        .pl(p.s(12.0))
                                        .pr(p.s(16.0))
                                        .py(p.s(1.0))
                                        .flex_1()
                                        .min_w_0()
                                        .font_family(p.mono_font.clone())
                                        .text_size(code_font_px)
                                        .text_color(rgb(t.text_primary))
                                        .child(styled),
                                )
                        });

                        div()
                            .flex_1()
                            .min_h_0()
                            .size_full()
                            .bg(rgb(t.editor_bg))
                            .child(
                                div()
                                    .id("readonly-file-viewer-scroll")
                                    .size_full()
                                    .py(p.s(6.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .children(rows)
                                            .when(*truncated, |el| {
                                                el.child(
                                                    div()
                                                        .px(p.s(16.0))
                                                        .py(p.s(8.0))
                                                        .text_size(p.font(11.0))
                                                        .text_color(rgb(t.text_muted))
                                                        .child(format!(
                                                            "Showing first {MAX_VIEWER_LINES} of {total_lines} lines (read-only preview)."
                                                        )),
                                                )
                                            }),
                                    )
                                    .overflow_scrollbar(),
                            )
                            .into_any_element()
                    }
                }
            }
        };

        let body: AnyElement = if is_markdown && is_large {
            div()
                .flex_1()
                .min_h_0()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .px(p.s(8.0))
                        .py(p.s(4.0))
                        .flex_shrink_0()
                        .child(graft_ui_shell::components::IntBanner::new(
                            graft_ui_shell::components::IntBannerKind::Info,
                            translate("markdown.large_preview_disabled"),
                            p,
                        )),
                )
                .child(div().flex_1().min_h_0().size_full().child(body))
                .into_any_element()
        } else if is_markdown_text {
            use crate::views::markdown::MarkdownViewMode;
            use crate::views::markdown::images::ImageSourceScope;
            use crate::views::markdown::render::MarkdownPreviewOwner;
            match md_mode {
                MarkdownViewMode::Preview => self.render_markdown_preview_pane(
                    MarkdownPreviewOwner::ProjectFile(tab.rel_path.clone()),
                    tab.rel_path.clone(),
                    ImageSourceScope::WorkingTree,
                    true,
                    p,
                    cx,
                ),
                MarkdownViewMode::Split => {
                    let preview_el = self.render_markdown_preview_pane(
                        MarkdownPreviewOwner::ProjectFile(tab.rel_path.clone()),
                        tab.rel_path.clone(),
                        ImageSourceScope::WorkingTree,
                        true,
                        p,
                        cx,
                    );
                    div()
                        .flex_1()
                        .min_h_0()
                        .size_full()
                        .flex()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .child(body),
                        )
                        .child(
                            div()
                                .w(p.s(4.0))
                                .h_full()
                                .flex_shrink_0()
                                .bg(rgb(t.panel_surface))
                                .border_x_1()
                                .border_color(rgb(t.hairline_border)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_hidden()
                                .child(preview_el),
                        )
                        .into_any_element()
                }
                MarkdownViewMode::Source => body,
            }
        } else {
            body
        };

        let find_bar = self.file_find.open.then(|| {
            let find_focused = self
                .file_find
                .find_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
            let replace_focused = self
                .file_find
                .replace_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
            let case_on = self.file_find.case_sensitive;
            let regex_on = self.file_find.regex;
            let replace_open = self.file_find.replace_open;
            let count_label = if is_markdown_text
                && md_mode == crate::views::markdown::MarkdownViewMode::Preview
            {
                if self.file_find.query.trim().is_empty() {
                    String::new()
                } else if let Some(st) = self.markdown_previews.get(&tab.rel_path) {
                    if st.search_matches.is_empty() {
                        "0 results".to_string()
                    } else {
                        format!(
                            "{}/{}",
                            (st.active_search_match % st.search_matches.len()) + 1,
                            st.search_matches.len()
                        )
                    }
                } else {
                    "0 results".to_string()
                }
            } else if let Some(ref lh) = large_handle {
                if self.file_find.query.trim().is_empty() {
                    String::new()
                } else if let Some(sp) = lh.search_progress() {
                    if sp.error.is_some() {
                        translate("file_viewer.invalid_regex").to_string()
                    } else if !sp.done {
                        let pct = if sp.total_bytes > 0 {
                            ((sp.bytes_scanned as f64 / sp.total_bytes as f64) * 100.0).round()
                                as u32
                        } else {
                            0
                        };
                        translate("file_viewer.large_search_scanning")
                            .replace("{pct}", &pct.to_string())
                    } else if sp.matches.is_empty() {
                        "0 results".to_string()
                    } else if sp.capped {
                        translate("file_viewer.large_search_capped")
                            .replace("{count}", &sp.matches.len().to_string())
                    } else {
                        let cur = lh
                            .inner
                            .lock()
                            .map(|g| g.search_match_idx % sp.matches.len())
                            .unwrap_or(0);
                        format!("{}/{}", cur + 1, sp.matches.len())
                    }
                } else {
                    String::new()
                }
            } else if find_regex_invalid {
                translate("file_viewer.invalid_regex").to_string()
            } else if self.file_find.query.trim().is_empty() {
                String::new()
            } else if find_matches.is_empty() {
                "0 results".to_string()
            } else {
                format!(
                    "{}/{}",
                    (self.file_find.match_idx % find_matches.len()) + 1,
                    find_matches.len()
                )
            };
            div()
                .id("file-viewer-find-bar")
                .w_full()
                .bg(rgb(t.panel_surface))
                .border_b_1()
                .border_color(rgb(t.hairline_border))
                .flex()
                .flex_col()
                .flex_shrink_0()
                .child(
                    div()
                        .h(p.s(36.0))
                        .w_full()
                        .px(p.s(12.0))
                        .flex()
                        .items_center()
                        .gap(p.s(6.0))
                        .child(
                            IntIconButton::new(
                                "btn-file-find-toggle-replace",
                                if replace_open {
                                    "icons/ui/chevron-down.svg"
                                } else {
                                    "icons/ui/chevron-right.svg"
                                },
                                p,
                            )
                            .compact()
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.file_find.replace_open = !this.file_find.replace_open;
                                    if this.file_find.replace_open {
                                        this.file_find
                                            .replace_input
                                            .read(cx)
                                            .focus_handle(cx)
                                            .focus(window, cx);
                                    }
                                    this.notify_file_editor(cx);
                                },
                            )),
                        )
                        .child(p.icon("icons/ui/search.svg", IconSize::Sm, t.text_muted))
                        .child(
                            div().w(p.s(220.0)).flex_shrink_0().child(
                                IntTextField::new("file-viewer-find-field", p)
                                    .focused(find_focused)
                                    .compact()
                                    .clearable(
                                        !self.file_find.query.is_empty(),
                                        cx.listener(|this, _, window, cx| {
                                            this.file_find.query.clear();
                                            this.file_find.match_idx = 0;
                                            this.file_find.find_input.update(cx, |inp, cx| {
                                                inp.set_value("", window, cx);
                                            });
                                            this.notify_file_editor(cx);
                                        }),
                                    )
                                    .input(&self.file_find.find_input),
                            ),
                        )
                        .child(
                            IntButton::new("btn-file-find-case", "Aa", p)
                                .variant(if case_on {
                                    IntButtonVariant::Secondary
                                } else {
                                    IntButtonVariant::Ghost
                                })
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.file_find.case_sensitive = !this.file_find.case_sensitive;
                                    this.file_find.match_idx = 0;
                                    this.sync_file_viewer_find_selection(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            IntButton::new("btn-file-find-regex", ".*", p)
                                .variant(if regex_on {
                                    IntButtonVariant::Secondary
                                } else {
                                    IntButtonVariant::Ghost
                                })
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.file_find.regex = !this.file_find.regex;
                                    this.file_find.match_idx = 0;
                                    this.sync_file_viewer_find_selection(cx);
                                    cx.notify();
                                })),
                        )
                        .when(!count_label.is_empty(), |el| {
                            el.child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(
                                        if find_regex_invalid || find_matches.is_empty() {
                                            t.danger
                                        } else {
                                            t.text_muted
                                        },
                                    ))
                                    .whitespace_nowrap()
                                    .child(count_label),
                            )
                        })
                        .child(
                            IntIconButton::new("btn-file-find-prev", "icons/ui/arrow-up.svg", p)
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.step_file_viewer_find(-1, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            IntIconButton::new("btn-file-find-next", "icons/ui/arrow-down.svg", p)
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.step_file_viewer_find(1, cx);
                                    cx.notify();
                                })),
                        )
                        .child(div().flex_1())
                        .child(
                            IntIconButton::new("btn-file-find-close", "icons/ui/close.svg", p)
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.file_find.open = false;
                                    this.file_find.replace_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .when(replace_open, |el| {
                    el.child(
                        div()
                            .id("file-viewer-replace-row")
                            .h(p.s(34.0))
                            .w_full()
                            .px(p.s(12.0))
                            .pl(p.s(38.0))
                            .pb(p.s(2.0))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .child(
                                div().w(p.s(220.0)).flex_shrink_0().child(
                                    IntTextField::new("file-viewer-replace-field", p)
                                        .focused(replace_focused)
                                        .compact()
                                        .input(&self.file_find.replace_input),
                                ),
                            )
                            .child(
                                IntButton::new(
                                    "btn-file-replace-one",
                                    translate("file_viewer.replace"),
                                    p,
                                )
                                .variant(IntButtonVariant::Secondary)
                                .compact()
                                .disabled(self.file_find.query.is_empty() || find_regex_invalid)
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.replace_in_active_file(false, window, cx);
                                    },
                                )),
                            )
                            .child(
                                IntButton::new(
                                    "btn-file-replace-all",
                                    translate("file_viewer.replace_all"),
                                    p,
                                )
                                .variant(IntButtonVariant::Ghost)
                                .compact()
                                .disabled(
                                    is_large
                                        || self.file_find.query.is_empty()
                                        || find_regex_invalid,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.replace_in_active_file(true, window, cx);
                                    },
                                )),
                            ),
                    )
                })
        });

        let goto_bar = self.file_find.goto_open.then(|| {
            let goto_focused = self
                .file_find
                .goto_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
            div()
                .id("file-viewer-goto-bar")
                .h(p.s(36.0))
                .w_full()
                .px(p.s(12.0))
                .bg(rgb(t.panel_surface))
                .border_b_1()
                .border_color(rgb(t.hairline_border))
                .flex()
                .items_center()
                .gap(p.s(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .text_size(p.font(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_secondary))
                        .whitespace_nowrap()
                        .child(translate("file_viewer.goto_line")),
                )
                .child(
                    div().w(p.s(140.0)).flex_shrink_0().child(
                        IntTextField::new("file-viewer-goto-field", p)
                            .focused(goto_focused)
                            .compact()
                            .input(&self.file_find.goto_input),
                    ),
                )
                .child(
                    IntButton::new("btn-file-goto-submit", translate("file_viewer.go"), p)
                        .variant(IntButtonVariant::Secondary)
                        .compact()
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.submit_file_viewer_goto(window, cx);
                        })),
                )
                .child(div().flex_1())
                .child(
                    IntIconButton::new("btn-file-goto-close", "icons/ui/close.svg", p)
                        .compact()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.file_find.goto_open = false;
                            cx.notify();
                        })),
                )
        });

        div()
            .id("center-readonly-file-viewer")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(|this, _, _, cx| {
                this.shell.set_active_pane(ActivePane::DiffOrMerge);
                cx.notify();
            }))
            .child(meta_bar)
            .children(goto_bar)
            .children(find_bar)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn find_matching_line_numbers_matches_case_insensitively() {
        let lines = vec![
            "fn main() {".to_string(),
            "    println!(\"Hello Graft\");".to_string(),
            "    // GRAFT is fast".to_string(),
            "}".to_string(),
        ];
        assert_eq!(find_matching_line_numbers(&lines, "graft"), vec![2, 3]);
        assert!(find_matching_line_numbers(&lines, "   ").is_empty());
        assert!(find_matching_line_numbers(&lines, "missing").is_empty());
    }

    #[core::prelude::v1::test]
    fn find_and_replace_supports_case_regex_and_single_vs_all() {
        let lines = vec![
            "alpha beta Alpha".to_string(),
            "num 123 and 456".to_string(),
            "ALPHA end".to_string(),
        ];
        assert_eq!(
            find_matching_line_numbers_with_options(&lines, "Alpha", true, false).unwrap(),
            vec![1]
        );
        assert_eq!(
            find_matching_line_numbers_with_options(&lines, r"\d{3}", false, true).unwrap(),
            vec![2]
        );
        assert!(find_matching_line_numbers_with_options(&lines, "[unclosed", false, true).is_err());

        let doc = lines.join("\n");
        let (single, cnt1) =
            replace_in_text(&doc, "alpha", "X", false, false, false, Some(3)).unwrap();
        assert_eq!(cnt1, 1);
        assert!(single.ends_with("X end"));
        assert!(single.starts_with("alpha beta Alpha"));

        let (all, cnt_all) =
            replace_in_text(&doc, r"\b\d+\b", "NUM", false, true, true, None).unwrap();
        assert_eq!(cnt_all, 2);
        assert!(all.contains("num NUM and NUM"));
    }

    #[core::prelude::v1::test]
    fn parse_goto_line_handles_line_colon_col_and_clamping() {
        assert_eq!(parse_goto_line("42", 100), Some(42));
        assert_eq!(parse_goto_line("42:10", 100), Some(42));
        assert_eq!(parse_goto_line("999", 50), Some(50));
        assert_eq!(parse_goto_line("0", 50), Some(1));
        assert_eq!(parse_goto_line("abc", 50), None);
        assert_eq!(parse_goto_line("5", 0), None);
    }

    #[core::prelude::v1::test]
    fn compute_git_gutter_marks_detects_added_modified_and_deleted_above() {
        let head = "line1\nline2\nline3\nline4\nline5\n";
        let working = "line1\nline2_mod\nline3\nline5\nline6_added\n";
        let marks = compute_git_gutter_marks(head, working);
        assert_eq!(marks.get(&2), Some(&GitGutterMark::Modified));
        assert_eq!(marks.get(&4), Some(&GitGutterMark::DeletedAbove));
        assert_eq!(marks.get(&5), Some(&GitGutterMark::Added));
        assert_eq!(marks.get(&1), None);
    }

    #[core::prelude::v1::test]
    fn scans_directories_first_and_skips_git_dir() {
        let tmp =
            std::env::temp_dir().join(format!("graft-project-tree-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join(".git")).unwrap();
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join(".env.production"), "VITE_APP_ENV=production\n").unwrap();
        std::fs::write(tmp.join("README.md"), "# Graft\n").unwrap();

        let entries = scan_project_dir(&tmp, "");
        let names: Vec<(&str, bool)> = entries
            .iter()
            .map(|e| (e.name.as_str(), e.is_dir))
            .collect();
        assert_eq!(
            names,
            vec![
                ("src", true),
                (".env.production", false),
                ("README.md", false),
            ]
        );

        let tab = load_readonly_file_tab(&tmp, ".env.production");
        assert_eq!(tab.title, ".env.production");
        assert!(matches!(
            tab.content,
            FileViewerContent::Text { total_lines: 1, .. }
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[core::prelude::v1::test]
    fn editable_file_rejects_traversal_and_preserves_crlf() {
        let tmp = std::env::temp_dir().join(format!("graft-file-edit-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        assert!(resolve_repo_file_path(&tmp, "../secret.txt").is_err());
        assert!(resolve_repo_file_path(&tmp, "").is_err());
        assert!(resolve_repo_file_path(&tmp, "src/main.rs").is_ok());

        let crlf_path = tmp.join("win.txt");
        std::fs::write(&crlf_path, b"line1\r\nline2\r\n").unwrap();
        let (text, uses_crlf) = read_editable_file(&tmp, "win.txt").unwrap();
        assert!(uses_crlf);
        assert_eq!(text, "line1\nline2\n");

        write_editable_file(&tmp, "win.txt", "line1\nline2-edited\n", uses_crlf).unwrap();
        let raw = std::fs::read(&crlf_path).unwrap();
        assert_eq!(raw, b"line1\r\nline2-edited\r\n");

        let bin_path = tmp.join("bin.dat");
        std::fs::write(&bin_path, b"\x00\x01\x02").unwrap();
        assert!(read_editable_file(&tmp, "bin.dat").is_err());

        // Project FS CRUD helpers & .git guard
        assert!(create_project_file(&tmp, ".git/evil").is_err());
        create_project_dir(&tmp, "notes").unwrap();
        create_project_file(&tmp, "notes/todo.txt").unwrap();
        assert!(create_project_file(&tmp, "notes/todo.txt").is_err());
        rename_project_entry(&tmp, "notes/todo.txt", "notes/done.txt").unwrap();
        assert!(tmp.join("notes/done.txt").exists());
        delete_project_entry(&tmp, "notes/done.txt", false).unwrap();
        delete_project_entry(&tmp, "notes", true).unwrap();
        assert!(!tmp.join("notes").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[core::prelude::v1::test]
    fn flattens_lazy_loading_placeholder_until_dir_is_cached() {
        let mut cache = HashMap::new();
        cache.insert(
            String::new(),
            vec![ProjectFsEntry {
                name: "packages".to_string(),
                rel_path: "packages".to_string(),
                is_dir: true,
            }],
        );
        let mut expanded = HashSet::new();
        expanded.insert("packages".to_string());
        let mut loading = HashSet::new();
        loading.insert("packages".to_string());

        let mut rows = Vec::new();
        flatten_project_tree(&cache, &expanded, &loading, "", 1, None, &mut rows);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].rel_path, "packages");
        assert!(rows[0].is_dir);
        assert!(rows[1].is_loading);
        assert_eq!(rows[1].depth, 2);

        loading.remove("packages");
        cache.insert(
            "packages".to_string(),
            vec![ProjectFsEntry {
                name: "core".to_string(),
                rel_path: "packages/core".to_string(),
                is_dir: true,
            }],
        );
        rows.clear();
        flatten_project_tree(&cache, &expanded, &loading, "", 1, None, &mut rows);
        assert_eq!(rows.len(), 2);
        assert!(!rows[1].is_loading);
        assert_eq!(rows[1].rel_path, "packages/core");
    }

    #[core::prelude::v1::test]
    fn git_status_kind_maps_do_not_propagate_ignored_to_parent_dirs() {
        let entries = vec![
            FileStatusEntry {
                path: "src/debug.log".into(),
                original_path: None,
                staged: None,
                unstaged: Some(ChangeKind::Ignored),
            },
            FileStatusEntry {
                path: "target/".into(),
                original_path: None,
                staged: None,
                unstaged: Some(ChangeKind::Ignored),
            },
        ];
        let (files, dirs) = build_git_status_kind_maps(&entries);
        assert_eq!(files.get("src/debug.log"), Some(&ChangeKind::Ignored));
        assert_eq!(dirs.get("target"), Some(&ChangeKind::Ignored));
        assert_eq!(
            dirs.get("src"),
            None,
            "Ignored child files must not tint tracked parent directories"
        );
    }

    #[core::prelude::v1::test]
    fn load_readonly_file_tab_defers_syntax_highlighting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("README.md");
        std::fs::write(&file_path, "# Title\n\nSome `code` here.\n").expect("write");

        let tab = load_readonly_file_tab(dir.path(), "README.md");
        assert_eq!(tab.language, LanguageId::Markdown);
        match tab.content {
            FileViewerContent::Text {
                lines,
                syntax_lines,
                total_lines,
                truncated,
            } => {
                assert_eq!(total_lines, 3);
                assert_eq!(lines.len(), 3);
                assert!(!truncated);
                assert!(
                    syntax_lines.is_empty(),
                    "load_readonly_file_tab should defer syntax highlighting to IntCodeEditor"
                );
            }
            other => panic!("expected Text content, got {other:?}"),
        }
    }

    #[core::prelude::v1::test]
    fn ancestor_dirs_and_virtual_row_index_resolve_nested_opened_files() {
        assert_eq!(ancestor_dirs_for_path("README.md"), vec![""]);
        assert_eq!(
            ancestor_dirs_for_path("crates/app/src/views/stripes.rs"),
            vec![
                "",
                "crates",
                "crates/app",
                "crates/app/src",
                "crates/app/src/views"
            ]
        );
        assert_eq!(
            ancestor_dirs_for_path(r".\crates\app\Cargo.toml"),
            vec!["", "crates", "crates/app"]
        );
        assert!(ancestor_dirs_for_path("").is_empty());

        let rows = vec![
            FlattenedProjectRow {
                name: "src".to_string(),
                rel_path: "src".to_string(),
                is_dir: true,
                is_loading: false,
                depth: 1,
                expanded: true,
            },
            FlattenedProjectRow {
                name: String::new(),
                rel_path: "src/__loading__".to_string(),
                is_dir: false,
                is_loading: true,
                depth: 2,
                expanded: false,
            },
            FlattenedProjectRow {
                name: "main.rs".to_string(),
                rel_path: "src/main.rs".to_string(),
                is_dir: false,
                is_loading: false,
                depth: 2,
                expanded: false,
            },
        ];
        assert_eq!(project_row_virtual_index(&rows, "src/main.rs"), Some(3));
        assert_eq!(project_row_virtual_index(&rows, "src/__loading__"), None);
        assert_eq!(project_row_virtual_index(&rows, "missing.rs"), None);
    }
}
