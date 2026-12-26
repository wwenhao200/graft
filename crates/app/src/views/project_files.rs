// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::diff::{LineCaptures, highlight_text_lines, resolve_captures_style};
use crate::workbench::GraftWindow;
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::pool::{ChangeKind, FileStatusEntry};
use graft_i18n::translate;
use graft_syntax::{LanguageId, detect_language};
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
        syntax_lines: Vec<LineCaptures>,
        total_lines: usize,
        truncated: bool,
    },
    Binary {
        size_bytes: u64,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub(crate) struct CenterFileTab {
    pub rel_path: String,
    pub title: String,
    pub language: LanguageId,
    pub content: FileViewerContent,
    pub selected_line: Option<usize>,
    pub soft_wrap: bool,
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
        if name == ".git" {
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
            Component::Normal(seg) if seg == ".git" => {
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
            };
        }
    };

    if meta.len() > MAX_VIEWER_BYTES {
        return CenterFileTab {
            rel_path: rel_path.to_string(),
            title,
            language: detect_language(Path::new(rel_path), None),
            content: FileViewerContent::Binary {
                size_bytes: meta.len(),
            },
            selected_line: None,
            soft_wrap: false,
        };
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
        };
    };

    let first_line = text.lines().next();
    let language = detect_language(Path::new(rel_path), first_line);
    let all_lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    let total_lines = all_lines.len();
    let truncated = total_lines > MAX_VIEWER_LINES;
    let lines = if truncated {
        all_lines[..MAX_VIEWER_LINES].to_vec()
    } else {
        all_lines
    };
    let highlight_input = if truncated { lines.join("\n") } else { text };
    let syntax_lines = highlight_text_lines(&highlight_input, language);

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
    pub(crate) depth: usize,
    pub(crate) expanded: bool,
}

pub(crate) fn flatten_project_tree(
    dir_cache: &HashMap<String, Vec<ProjectFsEntry>>,
    expanded_dirs: &HashSet<String>,
    rel_dir: &str,
    depth: usize,
    filter_query: Option<&str>,
    out: &mut Vec<FlattenedProjectRow>,
) {
    let Some(entries) = dir_cache.get(rel_dir) else {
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
                depth,
                expanded: false,
            });
        }
    }
}

/// Returns 1-based line numbers matching `query` (case-insensitive substring).
pub(crate) fn find_matching_line_numbers(lines: &[String], query: &str) -> Vec<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let needle = trimmed.to_ascii_lowercase();
    lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| {
            if line.to_ascii_lowercase().contains(&needle) {
                Some(idx + 1)
            } else {
                None
            }
        })
        .collect()
}

fn change_kind_priority(kind: ChangeKind) -> u8 {
    match kind {
        ChangeKind::Conflicted => 5,
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied => 4,
        ChangeKind::Added => 3,
        ChangeKind::Deleted => 2,
        ChangeKind::Untracked => 1,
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
    pub(crate) fn sync_file_viewer_find_selection(&mut self) {
        let crate::workbench::CenterTab::File(active_path) = &self.active_center_tab else {
            return;
        };
        let active_path = active_path.clone();
        let query = self.file_viewer_find_query.clone();
        if let Some(tab) = self
            .open_file_tabs
            .iter_mut()
            .find(|t| t.rel_path == active_path)
            && let FileViewerContent::Text { lines, .. } = &tab.content
        {
            let matches = find_matching_line_numbers(lines, &query);
            if matches.is_empty() {
                self.file_viewer_find_match_idx = 0;
            } else {
                let idx = self.file_viewer_find_match_idx % matches.len();
                self.file_viewer_find_match_idx = idx;
                tab.selected_line = Some(matches[idx]);
            }
        }
    }

    /// Steps forward (`delta > 0`) or backward (`delta < 0`) through in-file find matches.
    pub(crate) fn step_file_viewer_find(&mut self, delta: isize) {
        let crate::workbench::CenterTab::File(active_path) = &self.active_center_tab else {
            return;
        };
        let active_path = active_path.clone();
        let query = self.file_viewer_find_query.clone();
        if let Some(tab) = self
            .open_file_tabs
            .iter_mut()
            .find(|t| t.rel_path == active_path)
            && let FileViewerContent::Text { lines, .. } = &tab.content
        {
            let matches = find_matching_line_numbers(lines, &query);
            if matches.is_empty() {
                self.file_viewer_find_match_idx = 0;
                return;
            }
            let len = matches.len() as isize;
            let cur = (self.file_viewer_find_match_idx % matches.len()) as isize;
            let next = (cur + delta).rem_euclid(len) as usize;
            self.file_viewer_find_match_idx = next;
            tab.selected_line = Some(matches[next]);
        }
    }

    /// Handles keyboard navigation (`up`/`down`/`left`/`right`/`enter`) in the Project tree.
    pub(crate) fn handle_project_tree_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let pane_id = ActivePane::LeftDock(ToolPanel::Project);
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let query_lower = speed_active.then(|| self.shell.speed_search.query.to_ascii_lowercase());

        let mut rows = Vec::new();
        if self.project_root_expanded {
            flatten_project_tree(
                &self.project_dir_cache,
                &self.project_expanded_dirs,
                "",
                1,
                query_lower.as_deref(),
                &mut rows,
            );
        }
        if rows.is_empty() {
            return false;
        }

        let current_path =
            self.project_selected_path
                .as_deref()
                .or(match &self.active_center_tab {
                    crate::workbench::CenterTab::File(path) => Some(path.as_str()),
                    _ => None,
                });
        let cur_idx = current_path
            .and_then(|p| rows.iter().position(|r| r.rel_path == p))
            .unwrap_or(0);

        match key {
            "down" => {
                let next = (cur_idx + 1).min(rows.len() - 1);
                self.project_selected_path = Some(rows[next].rel_path.clone());
                cx.notify();
                true
            }
            "up" => {
                let prev = cur_idx.saturating_sub(1);
                self.project_selected_path = Some(rows[prev].rel_path.clone());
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
                        self.project_selected_path = Some(rows[cur_idx + 1].rel_path.clone());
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
                    self.project_selected_path = Some(parent.to_string());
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
                    self.project_selected_path = Some(rel.clone());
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
            if self.project_root_expanded {
                flatten_project_tree(
                    &self.project_dir_cache,
                    &self.project_expanded_dirs,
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
            .unwrap_or(self.project_flat_rows.as_slice());

        let active_file_path = match &self.active_center_tab {
            crate::workbench::CenterTab::File(path) => Some(path.as_str()),
            _ => None,
        };
        let selected_tree_path = self.project_selected_path.as_deref().or(active_file_path);
        let sel_bg = if pane_active {
            rgb(t.selected_active)
        } else {
            rgb(t.selected_inactive)
        };
        let row_h = p.s(self.shell.row_height_px as f32);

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
                        IntIconButton::new("btn-project-refresh", "icons/ui/refresh.svg", p)
                            .compact()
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
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.project_expanded_dirs.clear();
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
        let root_expanded = self.project_root_expanded;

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
                                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.shell.set_active_pane(pane_id);
                                                    this.project_root_expanded =
                                                        !this.project_root_expanded;
                                                    if this.project_root_expanded {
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
                                        if row.is_dir {
                                            let indent = p_list.s(6.0 + row.depth as f32 * 14.0);
                                            let muted_dir = is_muted_project_dir(&row.name);
                                            let git_tint = this
                                                .project_git_tint_dirs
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
                                                    this.project_selected_path = Some(rel.clone());
                                                    this.toggle_project_dir(rel.clone(), cx);
                                                }))
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.shell.set_active_pane(pane_id);
                                                            this.project_selected_path =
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
                                                .project_git_tint_files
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
                                                    this.project_selected_path = Some(rel.clone());
                                                    this.open_project_file_tab(rel.clone(), cx);
                                                }))
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.shell.set_active_pane(pane_id);
                                                            this.project_selected_path =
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
                        .track_scroll(&self.project_tree_scroll_handle),
                    )
                    .child(IntScrollbar::vertical(&self.project_tree_scroll_handle)),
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

    /// Load a text file into `self.file_editor` for read-only viewing (free text selection,
    /// cursor navigation, and copy) without entering edit mode or jumping scroll on Edit/Done.
    pub(crate) fn sync_file_editor_for_view(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_text_tab = self
            .open_file_tabs
            .iter()
            .any(|t| t.rel_path == rel_path && matches!(t.content, FileViewerContent::Text { .. }));
        if !is_text_tab {
            return;
        }
        let root = self.active_repo_path();
        let Ok((text, uses_crlf)) = read_editable_file(&root, rel_path) else {
            return;
        };
        let lang = detect_language(Path::new(rel_path), text.lines().next())
            .gpui_language_name()
            .unwrap_or("text");
        self.file_editor_syncing = true;
        self.file_editor.update(cx, |ed, cx| {
            ed.set_value(text, window, cx);
            ed.set_highlighter(lang, cx);
        });
        self.file_editor_syncing = false;
        self.file_editor_loaded_path = Some(rel_path.to_string());
        self.file_editor_crlf = uses_crlf;
    }

    /// Enter inline edit mode for an open `CenterTab::File(path)` tab, preserving scroll and
    /// cursor position when the file is already loaded in `self.file_editor`.
    pub(crate) fn enter_file_edit_mode(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_editor_path.as_deref() == Some(rel_path) {
            self.file_editor.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        if self.file_editor_path.is_some() && self.file_editor_dirty {
            self.push_toast(
                translate("file_viewer.edit_failed"),
                translate("file_viewer.unsaved_other"),
                true,
                cx,
            );
            return;
        }
        if self.file_editor_loaded_path.as_deref() != Some(rel_path) {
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
            self.file_editor_syncing = true;
            self.file_editor.update(cx, |ed, cx| {
                ed.set_value(text, window, cx);
                ed.set_highlighter(lang, cx);
            });
            self.file_editor_syncing = false;
            self.file_editor_loaded_path = Some(rel_path.to_string());
            self.file_editor_crlf = uses_crlf;
        }
        self.file_editor_path = Some(rel_path.to_string());
        self.file_editor_dirty = false;
        self.file_viewer_find_open = false;
        self.shell.set_active_pane(ActivePane::DiffOrMerge);
        self.file_editor.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(crate) fn save_active_file_editor(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rel_path) = self.file_editor_path.clone() else {
            return false;
        };
        let content = self.file_editor.read(cx).value().to_string();
        let root = self.active_repo_path();
        if let Err(err) = write_editable_file(&root, &rel_path, &content, self.file_editor_crlf) {
            self.push_toast(translate("file_viewer.save_failed"), err, true, cx);
            return false;
        }
        self.file_editor_dirty = false;
        if let Some(entry) = self
            .open_file_tabs
            .iter_mut()
            .find(|f| f.rel_path == rel_path)
        {
            let prev_wrap = entry.soft_wrap;
            let prev_line = entry.selected_line;
            let mut reloaded = load_readonly_file_tab(&root, &rel_path);
            reloaded.soft_wrap = prev_wrap;
            if let FileViewerContent::Text { total_lines, .. } = &reloaded.content {
                reloaded.selected_line = prev_line.filter(|&ln| ln >= 1 && ln <= *total_lines);
            }
            *entry = reloaded;
        }
        self.push_toast(translate("file_viewer.saved"), rel_path, false, cx);
        self.reload_repo(cx);
        cx.notify();
        true
    }

    pub(crate) fn exit_file_edit_mode(&mut self, cx: &mut Context<Self>) {
        if self.file_editor_dirty {
            // Discard unsaved edits by forcing a fresh reload from disk on the next frame.
            self.file_editor_loaded_path = None;
        }
        self.file_editor_path = None;
        self.file_editor_dirty = false;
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
        let Some(tab) = self.open_file_tabs.iter().find(|f| f.rel_path == rel_path) else {
            return div().size_full().into_any_element();
        };

        let selected_line = tab.selected_line;
        let soft_wrap = tab.soft_wrap;
        let is_editing = self.file_editor_path.as_deref() == Some(tab.rel_path.as_str());
        let is_dirty = is_editing && self.file_editor_dirty;
        let can_edit = matches!(&tab.content, FileViewerContent::Text { .. });
        let editor_backed = can_edit
            && (is_editing
                || self.file_editor_loaded_path.as_deref() == Some(tab.rel_path.as_str()));
        let breadcrumb = tab.rel_path.split('/').collect::<Vec<_>>().join(" › ");
        let path_copy = tab.rel_path.clone();
        let path_wrap = tab.rel_path.clone();
        let path_reload = tab.rel_path.clone();
        let path_select = tab.rel_path.clone();
        let path_edit_btn = tab.rel_path.clone();

        let selected_line_text: Option<String> = match (&tab.content, selected_line) {
            (FileViewerContent::Text { lines, .. }, Some(ln)) if ln >= 1 => {
                lines.get(ln - 1).cloned()
            }
            _ => None,
        };

        let find_matches: Vec<usize> = if self.file_viewer_find_open {
            match &tab.content {
                FileViewerContent::Text { lines, .. } => {
                    find_matching_line_numbers(lines, &self.file_viewer_find_query)
                }
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let find_match_set: HashSet<usize> = find_matches.iter().copied().collect();
        let active_find_line: Option<usize> = if find_matches.is_empty() {
            None
        } else {
            Some(find_matches[self.file_viewer_find_match_idx % find_matches.len()])
        };

        let line_count_label = match &tab.content {
            FileViewerContent::Text { total_lines, .. } => format!("{total_lines} lines"),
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
                    .when_some(selected_line, |el, ln| {
                        let copy_text = selected_line_text.clone();
                        el.child(
                            div()
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_secondary))
                                .whitespace_nowrap()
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
                    .when(!is_editing, |el| {
                        el.child(
                            IntIconButton::new("btn-file-viewer-find", "icons/ui/search.svg", p)
                                .compact()
                                .active(self.file_viewer_find_open)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.file_viewer_find_open = !this.file_viewer_find_open;
                                    if this.file_viewer_find_open {
                                        this.file_viewer_find_input
                                            .read(cx)
                                            .focus_handle(cx)
                                            .focus(window, cx);
                                        this.sync_file_viewer_find_selection();
                                    }
                                    cx.notify();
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
                    .when(!editor_backed, |el| {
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
                                        .open_file_tabs
                                        .iter_mut()
                                        .find(|f| f.rel_path == path_wrap)
                                    {
                                        entry.soft_wrap = !entry.soft_wrap;
                                        cx.notify();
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
                                if let Some(entry) = this
                                    .open_file_tabs
                                    .iter_mut()
                                    .find(|f| f.rel_path == path_reload)
                                {
                                    let prev_wrap = entry.soft_wrap;
                                    let prev_line = entry.selected_line;
                                    let mut reloaded = load_readonly_file_tab(&root, &path_reload);
                                    reloaded.soft_wrap = prev_wrap;
                                    if let FileViewerContent::Text { total_lines, .. } =
                                        &reloaded.content
                                    {
                                        reloaded.selected_line =
                                            prev_line.filter(|&ln| ln >= 1 && ln <= *total_lines);
                                    }
                                    *entry = reloaded;
                                    if this.file_editor_path.as_deref()
                                        == Some(path_reload.as_str())
                                    {
                                        this.file_editor_path = None;
                                        this.file_editor_dirty = false;
                                        this.file_editor_crlf = false;
                                    }
                                    if this.file_editor_loaded_path.as_deref()
                                        == Some(path_reload.as_str())
                                    {
                                        this.file_editor_loaded_path = None;
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .when(is_editing, |el| {
                        el.child(if is_dirty {
                            IntBadge::accent(translate("file_viewer.modified"), p)
                        } else {
                            IntBadge::neutral(translate("file_viewer.editing"), p)
                        })
                        .child(
                            IntButton::new(
                                "btn-file-viewer-save",
                                translate("file_viewer.save"),
                                p,
                            )
                            .variant(IntButtonVariant::Primary)
                            .compact()
                            .disabled(!is_dirty)
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.save_active_file_editor(cx);
                            })),
                        )
                        .child(
                            IntButton::new(
                                "btn-file-viewer-done",
                                if is_dirty {
                                    translate("file_viewer.discard")
                                } else {
                                    translate("file_viewer.done")
                                },
                                p,
                            )
                            .variant(IntButtonVariant::Ghost)
                            .compact()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.exit_file_edit_mode(cx);
                            })),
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
                                    this.enter_file_edit_mode(&p_btn, window, cx);
                                },
                            )),
                        )
                        .child(IntBadge::neutral(translate("file_viewer.read_only"), p))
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
                .child(
                    IntCodeEditor::new(&self.file_editor)
                        .bordered(false)
                        .readonly(!is_editing)
                        .h_full(),
                )
                .into_any_element()
        } else {
            match &tab.content {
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
                                                .open_file_tabs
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
                                                let highlights = syntax_lines
                                                    .get(idx)
                                                    .map(|caps| resolve_captures_style(caps, theme))
                                                    .unwrap_or_default();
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
                                                                    .open_file_tabs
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
                            let highlights = syntax_lines
                                .get(idx)
                                .map(|caps| resolve_captures_style(caps, theme))
                                .unwrap_or_default();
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
                                        .open_file_tabs
                                        .iter_mut()
                                        .find(|f| f.rel_path == path_for_line)
                                    {
                                        entry.selected_line = Some(line_no);
                                        cx.notify();
                                    }
                                }))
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

        let find_bar = (self.file_viewer_find_open && !is_editing).then(|| {
            let find_focused = self
                .file_viewer_find_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
            let count_label = if self.file_viewer_find_query.trim().is_empty() {
                String::new()
            } else if find_matches.is_empty() {
                "0 results".to_string()
            } else {
                format!(
                    "{}/{}",
                    (self.file_viewer_find_match_idx % find_matches.len()) + 1,
                    find_matches.len()
                )
            };
            div()
                .id("file-viewer-find-bar")
                .h(p.s(32.0))
                .w_full()
                .px(p.s(12.0))
                .bg(rgb(t.panel_surface))
                .border_b_1()
                .border_color(rgb(t.hairline_border))
                .flex()
                .items_center()
                .gap(p.s(6.0))
                .flex_shrink_0()
                .child(p.icon("icons/ui/search.svg", IconSize::Sm, t.text_muted))
                .child(
                    div().w(p.s(220.0)).flex_shrink_0().child(
                        IntTextField::new("file-viewer-find-field", p)
                            .focused(find_focused)
                            .compact()
                            .clearable(
                                !self.file_viewer_find_query.is_empty(),
                                cx.listener(|this, _, window, cx| {
                                    this.file_viewer_find_query.clear();
                                    this.file_viewer_find_match_idx = 0;
                                    this.file_viewer_find_input.update(cx, |inp, cx| {
                                        inp.set_value("", window, cx);
                                    });
                                    cx.notify();
                                }),
                            )
                            .input(&self.file_viewer_find_input),
                    ),
                )
                .when(!count_label.is_empty(), |el| {
                    el.child(
                        div()
                            .font_family(p.mono_font.clone())
                            .text_size(p.font(11.0))
                            .text_color(rgb(if find_matches.is_empty() {
                                t.danger
                            } else {
                                t.text_muted
                            }))
                            .whitespace_nowrap()
                            .child(count_label),
                    )
                })
                .child(
                    IntIconButton::new("btn-file-find-prev", "icons/ui/arrow-up.svg", p)
                        .compact()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.step_file_viewer_find(-1);
                            cx.notify();
                        })),
                )
                .child(
                    IntIconButton::new("btn-file-find-next", "icons/ui/arrow-down.svg", p)
                        .compact()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.step_file_viewer_find(1);
                            cx.notify();
                        })),
                )
                .child(div().flex_1())
                .child(
                    IntIconButton::new("btn-file-find-close", "icons/ui/close.svg", p)
                        .compact()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.file_viewer_find_open = false;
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
}
