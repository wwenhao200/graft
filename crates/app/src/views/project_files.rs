// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::diff::{LineCaptures, highlight_text_lines, resolve_captures_style};
use crate::workbench::GraftWindow;
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_syntax::{LanguageId, detect_language};
use graft_ui_shell::components::{
    IconSize, IntBadge, IntIconButton, IntSpeedSearchBar, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::{
    ActivePane, PANEL_HEADER_HEIGHT_PX, PANEL_PADDING_X_PX, TOOLBAR_ICON_GAP_PX, ToolPanel,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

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
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    entries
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
    let highlight_input = if truncated {
        lines.join("\n")
    } else {
        text
    };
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

struct FlattenedProjectRow {
    name: String,
    rel_path: String,
    is_dir: bool,
    depth: usize,
    expanded: bool,
}

fn flatten_project_tree(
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

impl GraftWindow {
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
        let query_lower = speed_active
            .then(|| self.shell.speed_search.query.to_ascii_lowercase());

        let repo_path = self.active_repo_path();
        let repo_name = repo_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Repository")
            .to_string();
        let repo_path_str = repo_path.to_string_lossy().to_string();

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

        let active_file_path = match &self.active_center_tab {
            crate::workbench::CenterTab::File(path) => Some(path.as_str()),
            _ => None,
        };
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
                            cx.notify();
                        })),
                    ),
            );

        let root_row = div()
            .id("project-tree-root")
            .w_full()
            .h(row_h)
            .pl(p.s(6.0))
            .pr(p.s(8.0))
            .rounded(p.s(4.0))
            .flex()
            .items_center()
            .gap(p.s(5.0))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.hover_surface)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                this.project_root_expanded = !this.project_root_expanded;
                if this.project_root_expanded {
                    this.ensure_project_dir_loaded("");
                }
                cx.notify();
            }))
            .child(p.icon(
                if self.project_root_expanded {
                    "icons/ui/chevron-down.svg"
                } else {
                    "icons/ui/chevron-right.svg"
                },
                IconSize::Xs,
                t.text_muted,
            ))
            .child(p.icon("icons/ui/folder.svg", IconSize::Sm, t.text_secondary))
            .child(
                div()
                    .text_size(p.font(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.text_bright))
                    .whitespace_nowrap()
                    .child(repo_name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(p.font(11.0))
                    .text_color(rgb(t.text_muted))
                    .truncate()
                    .child(repo_path_str),
            );

        let matched_count = rows.len();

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
                div().flex_1().min_h_0().child(
                    div()
                        .id("project-tree-scroll")
                        .size_full()
                        .p(p.s(4.0))
                        .flex()
                        .flex_col()
                        .gap(p.s(1.0))
                        .child(root_row)
                        .children(rows.into_iter().enumerate().map(|(idx, row)| {
                            if row.is_dir {
                                let indent = p.s(6.0 + row.depth as f32 * 14.0);
                                let muted_dir = is_muted_project_dir(&row.name);
                                let rel = row.rel_path.clone();
                                div()
                                    .id(SharedString::from(format!("project-dir-{idx}")))
                                    .w_full()
                                    .h(row_h)
                                    .pl(indent)
                                    .pr(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(5.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.shell.set_active_pane(pane_id);
                                        this.toggle_project_dir(rel.clone(), cx);
                                    }))
                                    .child(p.icon(
                                        if row.expanded {
                                            "icons/ui/chevron-down.svg"
                                        } else {
                                            "icons/ui/chevron-right.svg"
                                        },
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .child(p.icon(
                                        "icons/ui/folder.svg",
                                        IconSize::Sm,
                                        if muted_dir {
                                            t.git_modified
                                        } else {
                                            t.text_muted
                                        },
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(p.font(12.5))
                                            .text_color(rgb(if muted_dir {
                                                t.git_modified
                                            } else {
                                                t.text_primary
                                            }))
                                            .truncate()
                                            .child(row.name),
                                    )
                                    .into_any_element()
                            } else {
                                let indent = p.s(6.0 + row.depth as f32 * 14.0 + 16.0);
                                let selected = active_file_path == Some(row.rel_path.as_str());
                                let rel = row.rel_path.clone();
                                div()
                                    .id(SharedString::from(format!("project-file-{idx}")))
                                    .w_full()
                                    .h(row_h)
                                    .pl(indent)
                                    .pr(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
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
                                        this.open_project_file_tab(rel.clone(), cx);
                                    }))
                                    .child(p.icon("icons/ui/file.svg", IconSize::Sm, t.text_muted))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(p.font(12.5))
                                            .text_color(rgb(t.text_primary))
                                            .truncate()
                                            .child(row.name),
                                    )
                                    .into_any_element()
                            }
                        }))
                        .overflow_scrollbar(),
                ),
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

    /// Read-only syntax-highlighted file viewer for an open `CenterTab::File(path)` tab.
    pub(crate) fn render_file_viewer_pane(
        &self,
        rel_path: &str,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let theme = Theme::global(cx);
        let Some(tab) = self.open_file_tabs.iter().find(|f| f.rel_path == rel_path) else {
            return div().size_full().into_any_element();
        };

        let selected_line = tab.selected_line;
        let soft_wrap = tab.soft_wrap;
        let breadcrumb = tab.rel_path.split('/').collect::<Vec<_>>().join(" › ");
        let path_copy = tab.rel_path.clone();
        let path_wrap = tab.rel_path.clone();
        let path_reload = tab.rel_path.clone();
        let path_select = tab.rel_path.clone();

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
                    .text_size(p.font(11.5))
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
                        el.child(
                            div()
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
                                .text_color(rgb(t.text_secondary))
                                .whitespace_nowrap()
                                .child(format!("Ln {ln}")),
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
                    .child(
                        div()
                            .id("btn-file-viewer-wrap")
                            .h(p.s(20.0))
                            .px(p.s(6.0))
                            .rounded(p.s(4.0))
                            .border_1()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(p.font(11.0))
                            .when(soft_wrap, |s| {
                                s.bg(rgb(t.island_tab_active_bg))
                                    .border_color(rgb(t.island_tab_active_border))
                                    .text_color(rgb(t.text_bright))
                            })
                            .when(!soft_wrap, |s| {
                                s.border_color(transparent_black())
                                    .text_color(rgb(t.text_muted))
                                    .hover(move |h| h.bg(rgb(t.hover_surface)))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(entry) = this
                                    .open_file_tabs
                                    .iter_mut()
                                    .find(|f| f.rel_path == path_wrap)
                                {
                                    entry.soft_wrap = !entry.soft_wrap;
                                    cx.notify();
                                }
                            }))
                            .child("Wrap"),
                    )
                    .child(
                        IntIconButton::new(
                            "btn-file-viewer-reload",
                            "icons/ui/refresh.svg",
                            p,
                        )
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
                                cx.notify();
                            }
                        })),
                    )
                    .child(IntBadge::neutral("Read-only", p)),
            );

        let body: AnyElement = match &tab.content {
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
                        .text_size(p.font(12.5))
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
                .text_size(p.font(12.5))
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
                let code_font_px = p.font(12.5);
                let gutter_font_px = p.font(11.5);

                let rows = lines.iter().enumerate().map(|(idx, line)| {
                    let line_no = idx + 1;
                    let is_selected = selected_line == Some(line_no);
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

                    div()
                        .id(SharedString::from(format!("file-viewer-line-{idx}")))
                        .when(soft_wrap, |el| el.min_h(line_h).w_full())
                        .when(!soft_wrap, |el| el.h(line_h).min_w_full())
                        .flex()
                        .items_start()
                        .cursor_pointer()
                        .when(is_selected, |s| s.bg(rgb(t.selected_inactive)))
                        .when(!is_selected, |s| s.hover(move |h| h.bg(rgb(t.hover_surface))))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.shell.set_active_pane(ActivePane::DiffOrMerge);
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
                                .when(soft_wrap, |el| el.flex_1().min_w_0())
                                .when(!soft_wrap, |el| el.whitespace_nowrap())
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
                                    .when(soft_wrap, |el| el.w_full())
                                    .when(!soft_wrap, |el| el.min_w_full())
                                    .flex()
                                    .flex_col()
                                    .children(rows)
                                    .when(*truncated, |el| {
                                        el.child(
                                            div()
                                                .px(p.s(16.0))
                                                .py(p.s(8.0))
                                                .text_size(p.font(11.5))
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
        };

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
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn scans_directories_first_and_skips_git_dir() {
        let tmp = std::env::temp_dir().join(format!(
            "graft-project-tree-test-{}",
            std::process::id()
        ));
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
}
