// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::changes::split_file_dir_name;
use crate::workbench::{
    DiffContent, DiffSource, DiffStagedScope, DiffViewMode, GraftWindow, diff_pane_id_for,
};
use gpui_kit::component::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_diff_engine::{
    DiffHunk, DiffLineKind, InlineSpan, build_side_by_side_rows, compute_inline_diff_spans,
};
use graft_git_core::pool::ChangeKind;
use graft_i18n::translate;
use graft_syntax::{LanguageId, detect_language, should_highlight};
use graft_ui_shell::components::{
    IntBadge, IntButton, IntButtonVariant, IntListRow, IntSegmentItem, IntSegmentedControl,
    IntUiPalette, icon_svg,
};
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

const MAX_DIFF_LINES: usize = 350;

static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

pub(crate) type LineCaptures = Vec<(Range<usize>, &'static str)>;

/// Cached per-line capture spans for the active diff view (immediately dropped on file switch).
#[derive(Debug, Clone, Default)]
pub(crate) struct DiffSyntaxCache {
    pub old_lines: Vec<LineCaptures>,
    pub new_lines: Vec<LineCaptures>,
}

fn find_syntax(lang: LanguageId) -> Option<&'static SyntaxReference> {
    let name = lang.gpui_language_name()?;
    let syntaxes = &*SYNTAX_SET;
    let candidates: &[&str] = match name {
        "rust" => &["rs", "Rust"],
        "typescript" => &["ts", "tsx", "TypeScript"],
        "javascript" => &["js", "jsx", "JavaScript"],
        "python" => &["py", "Python"],
        "java" => &["java", "Java"],
        "go" => &["go", "Go"],
        "c" => &["c", "C"],
        "cpp" => &["cpp", "C++"],
        "html" => &["html", "HTML"],
        "css" => &["css", "CSS"],
        "json" => &["json", "JSON"],
        "yaml" => &["yaml", "yml", "YAML"],
        "toml" => &["toml", "TOML"],
        "markdown" => &["md", "Markdown"],
        "bash" => &["sh", "bash", "Bourne Again Shell (bash)"],
        "kotlin" => &["kt", "Kotlin"],
        other => &[other],
    };
    candidates.iter().find_map(|c| {
        syntaxes
            .find_syntax_by_extension(c)
            .or_else(|| syntaxes.find_syntax_by_token(c))
            .or_else(|| syntaxes.find_syntax_by_name(c))
    })
}

fn map_textmate_scope(scope: Scope) -> Option<&'static str> {
    let s = scope.build_string();
    let is =
        |prefix: &str| s == prefix || s.strip_prefix(prefix).is_some_and(|r| r.starts_with('.'));
    if is("punctuation.definition.string")
        || is("punctuation.definition.comment")
        || is("meta")
        || is("source")
        || is("text")
    {
        return None;
    }
    if is("comment.block.documentation") || is("comment.line.documentation") {
        Some("comment.doc")
    } else if is("comment") {
        Some("comment")
    } else if is("constant.character.escape") {
        Some("string.escape")
    } else if is("string.regexp") {
        Some("string.regex")
    } else if is("string") {
        Some("string")
    } else if is("constant.numeric") {
        Some("number")
    } else if is("constant.language.boolean") {
        Some("boolean")
    } else if is("constant") || is("support.constant") {
        Some("constant")
    } else if is("keyword.operator") {
        Some("operator")
    } else if is("keyword.control.import") || is("meta.preprocessor") {
        Some("preproc")
    } else if is("keyword") || is("storage.modifier") {
        Some("keyword")
    } else if is("storage.type") {
        if [
            "class",
            "enum",
            "function",
            "impl",
            "interface",
            "module",
            "namespace",
            "struct",
            "trait",
            "type",
            "let",
            "var",
            "const",
        ]
        .iter()
        .any(|w| s.contains(w))
        {
            Some("keyword")
        } else {
            Some("type")
        }
    } else if is("entity.name.function") || is("support.function") {
        Some("function")
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("support.type")
    {
        Some("type")
    } else if is("entity.name.tag") {
        Some("tag")
    } else if is("entity.other.attribute-name") {
        Some("attribute")
    } else if is("variable.other.member") || is("variable.other.property") {
        Some("property")
    } else if is("variable.language") {
        Some("variable.special")
    } else if is("punctuation") {
        Some("punctuation")
    } else {
        None
    }
}

fn highlight_text_lines(text: &str, lang: LanguageId) -> Vec<LineCaptures> {
    if text.is_empty() || !should_highlight(text) {
        return Vec::new();
    }
    let Some(syntax) = find_syntax(lang) else {
        return Vec::new();
    };
    let syntaxes = &*SYNTAX_SET;
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut scope_cache: HashMap<Scope, Option<&'static str>> = HashMap::new();
    let mut result = Vec::new();

    for raw_line in LinesWithEndings::from(text) {
        let trimmed_len = raw_line.trim_end_matches(['\r', '\n']).len();
        let mut line_caps: LineCaptures = Vec::new();
        if let Ok(ops) = parser.parse_line(raw_line, syntaxes) {
            let mut cursor = 0usize;
            for (idx, op) in ops {
                let end = idx.min(trimmed_len);
                if end > cursor
                    && let Some(cap) = scopes.as_slice().iter().rev().find_map(|sc| {
                        *scope_cache
                            .entry(*sc)
                            .or_insert_with(|| map_textmate_scope(*sc))
                    })
                {
                    if let Some(last) = line_caps.last_mut()
                        && last.1 == cap
                        && last.0.end == cursor
                    {
                        last.0.end = end;
                    } else {
                        line_caps.push((cursor..end, cap));
                    }
                }
                let _ = scopes.apply(&op);
                cursor = idx.min(trimmed_len);
            }
            if trimmed_len > cursor
                && let Some(cap) = scopes.as_slice().iter().rev().find_map(|sc| {
                    *scope_cache
                        .entry(*sc)
                        .or_insert_with(|| map_textmate_scope(*sc))
                })
            {
                if let Some(last) = line_caps.last_mut()
                    && last.1 == cap
                    && last.0.end == cursor
                {
                    last.0.end = trimmed_len;
                } else {
                    line_caps.push((cursor..trimmed_len, cap));
                }
            }
        }
        result.push(line_caps);
    }
    result
}

pub(crate) fn build_diff_syntax_cache(
    old_text: &str,
    new_text: &str,
    lang: LanguageId,
) -> DiffSyntaxCache {
    DiffSyntaxCache {
        old_lines: highlight_text_lines(old_text, lang),
        new_lines: highlight_text_lines(new_text, lang),
    }
}

/// Merge syntax foreground runs with translucent word-diff background spans into sorted,
/// non-overlapping GPUI `StyledText` highlight runs.
pub(crate) fn compose_line_highlights(
    line_len: usize,
    syntax_runs: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let clamped_syntax = syntax_runs.iter().filter_map(|(r, st)| {
        let s = r.start.min(line_len);
        let e = r.end.min(line_len);
        (e > s).then_some((s..e, *st))
    });
    let changed_words = word_spans.iter().filter_map(|sp| {
        if !sp.changed {
            return None;
        }
        let s = sp.range.start.min(line_len);
        let e = sp.range.end.min(line_len);
        (e > s).then_some((
            s..e,
            HighlightStyle {
                background_color: Some(word_bg),
                ..Default::default()
            },
        ))
    });
    combine_highlights(clamped_syntax, changed_words).collect()
}

fn resolve_line_syntax(
    cache: Option<&DiffSyntaxCache>,
    is_new: bool,
    line_no_1based: Option<usize>,
    theme: &Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let (Some(cache), Some(ln)) = (cache, line_no_1based) else {
        return Vec::new();
    };
    let lines = if is_new {
        &cache.new_lines
    } else {
        &cache.old_lines
    };
    let Some(caps) = lines.get(ln.saturating_sub(1)) else {
        return Vec::new();
    };
    caps.iter()
        .filter_map(|(range, name)| {
            theme
                .highlight_theme
                .style(name)
                .map(|st| (range.clone(), st))
        })
        .collect()
}

fn styled_code_line(
    text: &str,
    syntax: &[(Range<usize>, HighlightStyle)],
    word_spans: &[InlineSpan],
    word_bg: Hsla,
) -> AnyElement {
    let display = if text.is_empty() { " " } else { text };
    let runs = compose_line_highlights(display.len(), syntax, word_spans, word_bg);
    if runs.is_empty() {
        div().child(display.to_string()).into_any_element()
    } else {
        StyledText::new(display.to_string())
            .with_highlights(runs)
            .into_any_element()
    }
}

fn commit_change_color(kind: ChangeKind, p: &IntUiPalette) -> u32 {
    let t = p.tokens;
    match kind {
        ChangeKind::Added => t.git_added,
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied => t.git_modified,
        ChangeKind::Deleted => t.git_deleted,
        ChangeKind::Conflicted => t.git_conflict,
        ChangeKind::Untracked => t.git_untracked,
    }
}

impl GraftWindow {
    pub(crate) fn render_diff_pane(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement {
        let t = p.tokens;
        let pane_id = diff_pane_id_for(self.shell.git_log_placement);

        let (subtitle, lang_badge, mm_scope_toggle) = match &self.diff_source {
            DiffSource::None => (String::new(), None, None),
            DiffSource::WorkingFile {
                path,
                scope,
                has_both_staged_and_unstaged,
                new_bytes,
                ..
            } => {
                let first_line = std::str::from_utf8(new_bytes)
                    .ok()
                    .and_then(|s| s.lines().next());
                let lang = detect_language(Path::new(path), first_line).display_name();
                let mm = (*has_both_staged_and_unstaged).then_some((path.clone(), *scope));
                (path.clone(), Some(lang), mm)
            }
            DiffSource::CommitFile {
                path, new_bytes, ..
            } => {
                let first_line = std::str::from_utf8(new_bytes)
                    .ok()
                    .and_then(|s| s.lines().next());
                let lang = detect_language(Path::new(path), first_line).display_name();
                (path.clone(), Some(lang), None)
            }
        };

        let has_mm_toggle = mm_scope_toggle.is_some();
        let unified_active = self.diff_view_mode == DiffViewMode::Unified;
        let ws_active = self.diff_options.ignore_whitespace;

        let commit_inspector = self
            .selected_commit_details
            .as_ref()
            .map(|details| self.render_commit_details_header(details, p, cx));

        let body = match &self.diff_content {
            DiffContent::Empty => div()
                .p(px(16.0))
                .text_size(px(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.empty"))
                .into_any_element(),
            DiffContent::Binary => div()
                .p(px(16.0))
                .text_size(px(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.binary_file"))
                .into_any_element(),
            DiffContent::LfsPointer => div()
                .p(px(16.0))
                .text_size(px(13.0))
                .text_color(rgb(t.text_muted))
                .child(translate("diff.lfs_pointer"))
                .into_any_element(),
            DiffContent::Hunks(hunks) => match self.diff_view_mode {
                DiffViewMode::Unified => self.render_unified_hunks(hunks, p, cx).into_any_element(),
                DiffViewMode::SideBySide => self
                    .render_side_by_side_hunks(hunks, p, cx)
                    .into_any_element(),
            },
        };

        let header = div()
            .h(px(32.0))
            .w_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .bg(rgb(t.panel_surface))
            .border_b_1()
            .border_color(rgb(t.hairline_border))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .overflow_hidden()
                    .child(icon_svg("icons/ui/file.svg", 14.0, t.icon_default))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_bright))
                            .child(if subtitle.is_empty() {
                                translate("diff.title")
                            } else {
                                subtitle
                            }),
                    )
                    .when_some(lang_badge, |el, lang| {
                        el.child(div().flex_shrink_0().child(IntBadge::neutral(lang, p)))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .when_some(mm_scope_toggle, |el, (path, scope)| {
                        let p_un = path.clone();
                        let p_st = path;
                        el.child(IntSegmentedControl::new(
                            vec![
                                IntSegmentItem::new(
                                    "diff-scope-unstaged",
                                    translate("diff.unstaged_tab"),
                                    scope == DiffStagedScope::Unstaged,
                                    cx.listener(move |this, _, window, cx| {
                                        this.select_working_file(
                                            p_un.clone(),
                                            DiffStagedScope::Unstaged,
                                            window,
                                            cx,
                                        );
                                    }),
                                ),
                                IntSegmentItem::new(
                                    "diff-scope-staged",
                                    translate("diff.staged_tab"),
                                    scope == DiffStagedScope::Staged,
                                    cx.listener(move |this, _, window, cx| {
                                        this.select_working_file(
                                            p_st.clone(),
                                            DiffStagedScope::Staged,
                                            window,
                                            cx,
                                        );
                                    }),
                                ),
                            ],
                            p,
                        ))
                    })
                    .child(IntSegmentedControl::new(
                        vec![
                            IntSegmentItem::new(
                                "btn-diff-unified",
                                translate("diff.unified"),
                                unified_active,
                                cx.listener(|this, _, _, cx| {
                                    this.diff_view_mode = DiffViewMode::Unified;
                                    cx.notify();
                                }),
                            ),
                            IntSegmentItem::new(
                                "btn-diff-sbs",
                                translate("diff.side_by_side"),
                                !unified_active,
                                cx.listener(|this, _, _, cx| {
                                    this.diff_view_mode = DiffViewMode::SideBySide;
                                    cx.notify();
                                }),
                            ),
                        ],
                        p,
                    ))
                    .child(
                        IntButton::new(
                            "btn-diff-ws",
                            if has_mm_toggle {
                                "WS".to_string()
                            } else {
                                translate("diff.ignore_ws")
                            },
                            p,
                        )
                        .variant(IntButtonVariant::Toggle(ws_active))
                        .compact()
                        .tooltip(translate("diff.ignore_ws"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.diff_options.ignore_whitespace =
                                !this.diff_options.ignore_whitespace;
                            this.recompute_diff();
                            cx.notify();
                        })),
                    ),
            );

        div()
            .id("diff-pane-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.editor_bg))
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .when_some(commit_inspector, |el, inspector| el.child(inspector))
            .child(header)
            .child(
                div()
                    .id("diff-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_commit_details_header(
        &self,
        details: &graft_git_core::pool::CommitDetails,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let short_oid: String = details.oid.chars().take(10).collect();
        let commit_oid = details.oid.clone();
        let pane_active = self.shell.active_pane == diff_pane_id_for(self.shell.git_log_placement);

        div()
            .w_full()
            .flex()
            .flex_col()
            .bg(rgb(t.panel_surface))
            .border_b_1()
            .border_color(rgb(t.hairline_border))
            .flex_shrink_0()
            .child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(details.summary.clone()),
                            )
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(px(11.5))
                                    .text_color(rgb(t.text_muted))
                                    .child(short_oid),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(t.text_secondary))
                            .child(format!(
                                "{} · {} {}",
                                details.author,
                                details.files.len(),
                                translate("commit_log.details_files")
                            )),
                    )
                    .when(!details.body.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(t.text_primary))
                                .child(details.body.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .id("commit-files-scroll")
                    .max_h(px(128.0))
                    .px(px(4.0))
                    .pb(px(4.0))
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(rgb(t.hairline_border))
                    .children(details.files.iter().enumerate().map(|(idx, f)| {
                        let (fname, dir) = split_file_dir_name(&f.path);
                        let selected =
                            self.selected_commit_file.as_deref() == Some(f.path.as_str());
                        let fpath = f.path.clone();
                        let oid_click = commit_oid.clone();
                        let col = commit_change_color(f.status, p);
                        let mut row = IntListRow::new(format!("commit-file-{idx}"), p)
                            .height(22)
                            .selected(selected, pane_active)
                            .leading(icon_svg("icons/ui/file.svg", 13.0, col))
                            .label(fname.to_string())
                            .label_color(col)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_commit_file(oid_click.clone(), fpath.clone(), cx);
                            }));
                        if let Some(d) = dir {
                            row = row.secondary(d.to_string());
                        }
                        row
                    })),
            )
            .into_any_element()
    }

    fn render_hunk_header(
        &self,
        hunk_idx: usize,
        mode_tag: char,
        hunk: &DiffHunk,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let working_info = match &self.diff_source {
            DiffSource::WorkingFile { path, scope, .. } => Some((path.clone(), *scope)),
            _ => None,
        };
        let hunk_for_stage = hunk.clone();
        let hunk_for_revert = hunk.clone();

        div()
            .h(px(24.0))
            .px(px(8.0))
            .bg(rgb(t.diff_hunk_bg))
            .border_y_1()
            .border_color(rgb(t.hairline_border))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(p.mono_font.clone())
                    .text_size(px(12.0))
                    .text_color(rgb(t.text_muted))
                    .child(format!(
                        "@@ -{},{} +{},{} @@",
                        hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
                    )),
            )
            .when_some(working_info, |el, (file_path, scope)| {
                let fp_revert = file_path.clone();
                let is_staged_view = scope == DiffStagedScope::Staged;
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .when(!is_staged_view, |row| {
                            row.child(
                                IntButton::new(
                                    format!("btn-revert-hunk-{mode_tag}-{hunk_idx}"),
                                    translate("diff.revert_hunk"),
                                    p,
                                )
                                .variant(IntButtonVariant::Ghost)
                                .compact()
                                .icon_colored("icons/ui/rollback.svg", t.danger)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.action_revert_hunk(
                                            fp_revert.clone(),
                                            hunk_for_revert.clone(),
                                            cx,
                                        );
                                    },
                                )),
                            )
                        })
                        .child(
                            IntButton::new(
                                format!("btn-stage-hunk-{mode_tag}-{hunk_idx}"),
                                if is_staged_view {
                                    translate("diff.unstage_hunk")
                                } else {
                                    translate("diff.stage_hunk")
                                },
                                p,
                            )
                            .variant(IntButtonVariant::Secondary)
                            .compact()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if is_staged_view {
                                        this.action_unstage_hunk(
                                            file_path.clone(),
                                            hunk_for_stage.clone(),
                                            cx,
                                        );
                                    } else {
                                        this.action_stage_hunk(
                                            file_path.clone(),
                                            hunk_for_stage.clone(),
                                            cx,
                                        );
                                    }
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_unified_hunks(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = p.tokens;
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = self.diff_syntax_cache.as_ref();
        let mut rendered: Vec<AnyElement> = Vec::new();

        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if rendered.len() >= MAX_DIFF_LINES {
                break;
            }
            rendered.push(self.render_hunk_header(hunk_idx, 'u', hunk, p, cx));
            // Use side-by-side pairing to get word-level inline diffs for adjacent Removed/Added runs.
            let sbs_rows = build_side_by_side_rows(hunk);
            let mut old_word_map: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            let mut new_word_map: HashMap<usize, Vec<InlineSpan>> = HashMap::new();
            for r in &sbs_rows {
                if r.left_kind == DiffLineKind::Removed && r.right_kind == DiffLineKind::Added {
                    let (ow, nw) = compute_inline_diff_spans(&r.left_text, &r.right_text);
                    if let Some(lno) = r.left_line_no {
                        old_word_map.insert(lno, ow);
                    }
                    if let Some(rno) = r.right_line_no {
                        new_word_map.insert(rno, nw);
                    }
                }
            }

            let mut old_ln = hunk.old_start;
            let mut new_ln = hunk.new_start;
            for (kind, text) in &hunk.lines {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let (prefix, bg, sign_fg, line_label, syntax_runs, word_spans, word_bg) = match kind
                {
                    DiffLineKind::Added => {
                        let ln = new_ln;
                        new_ln += 1;
                        let syn = resolve_line_syntax(cache, true, Some(ln), Theme::global(cx));
                        let ws = new_word_map.get(&ln).cloned().unwrap_or_default();
                        (
                            '+',
                            t.diff_add_bg,
                            t.git_added,
                            format!("{ln:>4}"),
                            syn,
                            ws,
                            add_word_bg,
                        )
                    }
                    DiffLineKind::Removed => {
                        let ln = old_ln;
                        old_ln += 1;
                        let syn = resolve_line_syntax(cache, false, Some(ln), Theme::global(cx));
                        let ws = old_word_map.get(&ln).cloned().unwrap_or_default();
                        (
                            '-',
                            t.diff_del_bg,
                            t.git_conflict,
                            format!("{ln:>4}"),
                            syn,
                            ws,
                            del_word_bg,
                        )
                    }
                    DiffLineKind::Context | DiffLineKind::Padding => {
                        let ln = new_ln;
                        old_ln += 1;
                        new_ln += 1;
                        let syn = resolve_line_syntax(cache, true, Some(ln), Theme::global(cx));
                        (
                            ' ',
                            t.editor_bg,
                            t.text_muted,
                            format!("{ln:>4}"),
                            syn,
                            Vec::new(),
                            add_word_bg,
                        )
                    }
                };
                rendered.push(
                    div()
                        .w_full()
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .font_family(p.mono_font.clone())
                        .text_size(px(12.5))
                        .bg(rgb(bg))
                        .child(
                            div()
                                .w(px(42.0))
                                .h_full()
                                .pr(px(6.0))
                                .flex()
                                .items_center()
                                .justify_end()
                                .flex_shrink_0()
                                .bg(rgb(t.editor_bg))
                                .border_r_1()
                                .border_color(rgb(t.hairline_border))
                                .text_size(px(11.5))
                                .text_color(rgb(t.text_muted))
                                .child(line_label),
                        )
                        .child(
                            div()
                                .w(px(16.0))
                                .pl(px(4.0))
                                .flex_shrink_0()
                                .text_color(rgb(sign_fg))
                                .child(prefix.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(rgb(t.text_primary))
                                .child(styled_code_line(text, &syntax_runs, &word_spans, word_bg)),
                        )
                        .into_any_element(),
                );
            }
        }
        div().flex().flex_col().children(rendered)
    }

    fn render_side_by_side_hunks(
        &self,
        hunks: &[DiffHunk],
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = p.tokens;
        let add_word_bg: Hsla = rgb(t.diff_add_word_bg).into();
        let del_word_bg: Hsla = rgb(t.diff_del_word_bg).into();
        let cache = self.diff_syntax_cache.as_ref();
        let mut rendered: Vec<AnyElement> = Vec::new();

        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            if rendered.len() >= MAX_DIFF_LINES {
                break;
            }
            rendered.push(self.render_hunk_header(hunk_idx, 's', hunk, p, cx));
            for row in build_side_by_side_rows(hunk) {
                if rendered.len() >= MAX_DIFF_LINES {
                    break;
                }
                let (l_words, r_words) = if row.left_kind == DiffLineKind::Removed
                    && row.right_kind == DiffLineKind::Added
                {
                    compute_inline_diff_spans(&row.left_text, &row.right_text)
                } else {
                    (Vec::new(), Vec::new())
                };
                let l_bg = match row.left_kind {
                    DiffLineKind::Removed => t.diff_del_bg,
                    DiffLineKind::Padding => t.panel_surface,
                    _ => t.editor_bg,
                };
                let r_bg = match row.right_kind {
                    DiffLineKind::Added => t.diff_add_bg,
                    DiffLineKind::Padding => t.panel_surface,
                    _ => t.editor_bg,
                };
                let l_num = row
                    .left_line_no
                    .map(|n| format!("{n:>3}"))
                    .unwrap_or_default();
                let r_num = row
                    .right_line_no
                    .map(|n| format!("{n:>3}"))
                    .unwrap_or_default();
                let l_syn = resolve_line_syntax(cache, false, row.left_line_no, Theme::global(cx));
                let r_syn = resolve_line_syntax(cache, true, row.right_line_no, Theme::global(cx));

                rendered.push(
                    div()
                        .w_full()
                        .h(px(20.0))
                        .flex()
                        .font_family(p.mono_font.clone())
                        .text_size(px(12.5))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .bg(rgb(l_bg))
                                .overflow_hidden()
                                .border_r_1()
                                .border_color(rgb(t.hairline_border))
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .h_full()
                                        .pr(px(5.0))
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .flex_shrink_0()
                                        .bg(rgb(t.editor_bg))
                                        .border_r_1()
                                        .border_color(rgb(t.hairline_border))
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(l_num),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .px(px(6.0))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_color(rgb(t.text_primary))
                                        .child(styled_code_line(
                                            &row.left_text,
                                            &l_syn,
                                            &l_words,
                                            del_word_bg,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .bg(rgb(r_bg))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .h_full()
                                        .pr(px(5.0))
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .flex_shrink_0()
                                        .bg(rgb(t.editor_bg))
                                        .border_r_1()
                                        .border_color(rgb(t.hairline_border))
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(r_num),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .px(px(6.0))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_color(rgb(t.text_primary))
                                        .child(styled_code_line(
                                            &row.right_text,
                                            &r_syn,
                                            &r_words,
                                            add_word_bg,
                                        )),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        div().flex().flex_col().children(rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::{build_diff_syntax_cache, compose_line_highlights};
    use gpui_kit::{HighlightStyle, Hsla, rgb};
    use graft_diff_engine::InlineSpan;
    use graft_syntax::LanguageId;

    #[core::prelude::v1::test]
    fn skips_syntax_highlighting_for_oversized_or_minified_files() {
        let minified = "a".repeat(10 * 1024);
        let cache = build_diff_syntax_cache(&minified, &minified, LanguageId::JavaScript);
        assert!(cache.old_lines.is_empty());
        assert!(cache.new_lines.is_empty());
    }

    #[core::prelude::v1::test]
    fn highlights_rust_keywords_and_strings() {
        let src = "pub fn greet() -> &'static str { \"hello\" }\n";
        let cache = build_diff_syntax_cache(src, src, LanguageId::Rust);
        assert_eq!(cache.new_lines.len(), 1);
        let captures: Vec<&str> = cache.new_lines[0].iter().map(|(_, cap)| *cap).collect();
        assert!(
            captures.contains(&"keyword"),
            "expected keyword in {captures:?}"
        );
        assert!(
            captures.contains(&"string"),
            "expected string in {captures:?}"
        );
    }

    #[core::prelude::v1::test]
    fn composes_syntax_foreground_with_word_diff_background_without_overlapping_ranges() {
        let line = "let foo = 1;";
        let fg_a = HighlightStyle {
            color: Some(rgb(0xCF8E6D).into()),
            ..Default::default()
        };
        let fg_b = HighlightStyle {
            color: Some(rgb(0x2AACB8).into()),
            ..Default::default()
        };
        let syntax = vec![(0..3, fg_a), (10..11, fg_b)];
        let words = vec![
            InlineSpan {
                range: 0..4,
                changed: false,
            },
            InlineSpan {
                range: 4..7,
                changed: true,
            },
            InlineSpan {
                range: 7..12,
                changed: false,
            },
        ];
        let word_bg: Hsla = rgb(0x315237).into();
        let runs = compose_line_highlights(line.len(), &syntax, &words, word_bg);
        assert!(!runs.is_empty());
        let mut prev_end = 0;
        for (r, _) in &runs {
            assert!(r.start >= prev_end, "overlapping ranges: {runs:?}");
            assert!(r.end <= line.len());
            prev_end = r.end;
        }
        assert!(
            runs.iter()
                .any(|(r, st)| *r == (4..7) && st.background_color == Some(word_bg))
        );
    }
}
