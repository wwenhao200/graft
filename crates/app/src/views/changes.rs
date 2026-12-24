// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{DiffStagedScope, GraftWindow, PendingConfirm};
use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::pool::{ChangeKind, FileStatusEntry};
use graft_i18n::translate;
use graft_ui_shell::components::{
    CheckState, IntButton, IntButtonVariant, IntCheckbox, IntIconButton, IntListRow,
    IntSpeedSearchBar, IntUiPalette, icon_svg,
};
use graft_ui_shell::{ActivePane, RightPanel, ToolPanel};

/// Split `"crates/ui-shell/src/lib.rs"` into `("lib.rs", Some("crates/ui-shell/src"))`.
pub(crate) fn split_file_dir_name(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once(['/', '\\']) {
        Some((dir, name)) if !dir.is_empty() => (name, Some(dir)),
        _ => (path, None),
    }
}

/// Map a file's Git index/working-tree status directly to IntelliJ's tri-state checkbox.
pub(crate) fn file_check_state(entry: &FileStatusEntry) -> CheckState {
    match (entry.staged.is_some(), entry.unstaged.is_some()) {
        (true, false) => CheckState::Checked,
        (true, true) => CheckState::Indeterminate,
        (false, _) => CheckState::Unchecked,
    }
}

fn change_code(kind: Option<ChangeKind>) -> char {
    match kind {
        Some(ChangeKind::Added) => 'A',
        Some(ChangeKind::Modified) => 'M',
        Some(ChangeKind::Deleted) => 'D',
        Some(ChangeKind::Renamed) => 'R',
        Some(ChangeKind::Copied) => 'C',
        Some(ChangeKind::Untracked) => '?',
        Some(ChangeKind::Conflicted) => 'U',
        None => ' ',
    }
}

fn git_status_color(entry: &FileStatusEntry, p: &IntUiPalette) -> u32 {
    let t = p.tokens;
    let kind = entry.staged.or(entry.unstaged);
    match kind {
        Some(ChangeKind::Conflicted) => t.git_conflict,
        Some(ChangeKind::Added) => t.git_added,
        Some(ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Copied) => t.git_modified,
        Some(ChangeKind::Deleted) => t.git_deleted,
        Some(ChangeKind::Untracked) => t.git_untracked,
        None => t.text_primary,
    }
}

impl GraftWindow {
    pub(crate) fn render_changes_panel(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let pane_id = ActivePane::LeftDock(ToolPanel::Commit);
        let pane_active = self.shell.active_pane == pane_id;
        let speed_active = self.shell.speed_search.is_active_for(pane_id);
        let entries = self
            .workbench
            .active_context()
            .map(|c| c.status_entries.as_slice())
            .unwrap_or(&[]);

        let total = entries.len();
        let staged_any_count = entries
            .iter()
            .filter(|e| e.staged.is_some() && e.staged != Some(ChangeKind::Conflicted))
            .count();
        let tracked_entries: Vec<(usize, &FileStatusEntry)> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked))
                    && (!speed_active || self.shell.speed_search.matches(&e.path))
            })
            .collect();
        let untracked_entries: Vec<(usize, &FileStatusEntry)> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.staged.is_none()
                    && e.unstaged == Some(ChangeKind::Untracked)
                    && (!speed_active || self.shell.speed_search.matches(&e.path))
            })
            .collect();

        let tracked_total = entries
            .iter()
            .filter(|e| !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked)))
            .count();
        let tracked_staged_full = entries
            .iter()
            .filter(|e| {
                !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked))
                    && e.staged.is_some()
                    && e.unstaged.is_none()
            })
            .count();
        let tracked_any_staged = entries.iter().any(|e| {
            !(e.staged.is_none() && e.unstaged == Some(ChangeKind::Untracked)) && e.staged.is_some()
        });
        let header_check = if tracked_total == 0 || !tracked_any_staged {
            CheckState::Unchecked
        } else if tracked_staged_full == tracked_total {
            CheckState::Checked
        } else {
            CheckState::Indeterminate
        };

        let matched = tracked_entries.len() + untracked_entries.len();
        let amend_state = if self.amend_commit {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let subject_len = self
            .commit_input
            .read(cx)
            .value()
            .lines()
            .next()
            .map(|l| l.chars().count())
            .unwrap_or(0);

        let build_file_row = |(idx, e): (usize, &FileStatusEntry), cx: &mut Context<Self>| {
            let path = e.path.clone();
            let diff_path = e.path.clone();
            let stage_path = e.path.clone();
            let rollback_path = e.path.clone();
            let is_untracked = e.unstaged == Some(ChangeKind::Untracked);
            let is_conflicted = e.staged == Some(ChangeKind::Conflicted)
                || e.unstaged == Some(ChangeKind::Conflicted);
            let check = file_check_state(e);
            let selected = self.selected_file_path.as_deref() == Some(e.path.as_str());
            let (file_name, parent_dir) = split_file_dir_name(&e.path);
            let status_col = git_status_color(e, p);
            let badge = format!("{}{}", change_code(e.staged), change_code(e.unstaged))
                .trim()
                .to_string();
            let hl = if speed_active {
                self.shell.speed_search.match_ranges(file_name)
            } else {
                Vec::new()
            };

            let mut row = IntListRow::new(format!("change-row-{idx}"), p)
                .height(self.shell.row_height_px)
                .selected(selected, pane_active)
                .leading(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            IntCheckbox::new(format!("chk-file-{idx}"), check, p).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if is_conflicted {
                                        this.select_working_file(
                                            stage_path.clone(),
                                            DiffStagedScope::Unstaged,
                                            window,
                                            cx,
                                        );
                                    } else if check == CheckState::Checked {
                                        this.action_unstage_file(stage_path.clone(), cx);
                                    } else {
                                        this.action_stage_file(stage_path.clone(), cx);
                                    }
                                }),
                            ),
                        )
                        .child(icon_svg("icons/ui/file.svg", 13.0, status_col)),
                )
                .label(file_name.to_string())
                .label_color(status_col)
                .highlight_ranges(hl)
                .hover_action(
                    IntIconButton::new(format!("act-diff-{idx}"), "icons/ui/diff.svg", p)
                        .compact()
                        .tooltip(translate("diff.title"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.select_working_file(
                                diff_path.clone(),
                                DiffStagedScope::Unstaged,
                                window,
                                cx,
                            );
                        })),
                )
                .hover_action(
                    IntIconButton::new(format!("act-rollback-{idx}"), "icons/ui/rollback.svg", p)
                        .compact()
                        .icon_color(t.danger)
                        .tooltip(translate("changes.rollback"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.pending_confirm = Some(PendingConfirm::DiscardFile {
                                path: rollback_path.clone(),
                                is_untracked,
                            });
                            cx.notify();
                        })),
                )
                .trailing(
                    div()
                        .font_family(p.mono_font.clone())
                        .text_size(px(11.0))
                        .text_color(rgb(status_col))
                        .child(badge),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.shell.set_active_pane(pane_id);
                    this.select_working_file(path.clone(), DiffStagedScope::Unstaged, window, cx);
                }));

            if let Some(dir) = parent_dir {
                row = row.secondary(dir.to_string());
            }
            row
        };

        let tracked_rows: Vec<_> = tracked_entries
            .into_iter()
            .map(|item| build_file_row(item, cx))
            .collect();
        let untracked_count = untracked_entries.len();
        let untracked_rows: Vec<_> = untracked_entries
            .into_iter()
            .map(|item| build_file_row(item, cx))
            .collect();

        div()
            .id("changes-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.island_bg))
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            // Official JetBrains Islands Commit Header (`[Commit]  Worktrees  Branches`)
            .child(
                div()
                    .h(px(36.0))
                    .w_full()
                    .px(px(10.0))
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.island_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(if pane_active {
                                        t.island_tab_active_bg
                                    } else {
                                        t.island_tab_bg
                                    }))
                                    .border_1()
                                    .border_color(rgb(if pane_active {
                                        t.island_tab_active_border
                                    } else {
                                        t.island_tab_border
                                    }))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_bright))
                                    .child(translate("panel.commit")),
                            )
                            .child(
                                div()
                                    .id("commit-tab-worktrees")
                                    .h(px(24.0))
                                    .px(px(7.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .text_color(rgb(t.text_secondary))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_primary))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.shell.active_left_panel = Some(ToolPanel::Worktrees);
                                        this.shell.set_active_pane(ActivePane::LeftDock(
                                            ToolPanel::Worktrees,
                                        ));
                                        cx.notify();
                                    }))
                                    .child(translate("panel.worktrees")),
                            )
                            .child(
                                div()
                                    .id("commit-tab-branches")
                                    .h(px(24.0))
                                    .px(px(7.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.5))
                                    .text_color(rgb(t.text_secondary))
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_primary))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.shell.active_left_panel = Some(ToolPanel::Branches);
                                        this.shell.set_active_pane(ActivePane::LeftDock(
                                            ToolPanel::Branches,
                                        ));
                                        cx.notify();
                                    }))
                                    .child(translate("panel.branches")),
                            ),
                    )
                    .child(
                        IntIconButton::new("btn-commit-collapse", "icons/ui/minus.svg", p)
                            .compact()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shell.active_left_panel = None;
                                cx.notify();
                            })),
                    ),
            )
            // Official Figma Int UI Commit Toolbar (`34px` height, `26x26px` `Toolbar / Icon` buttons)
            .child(
                div()
                    .h(px(34.0))
                    .w_full()
                    .px(px(7.0))
                    .py(px(4.0))
                    .bg(rgb(t.island_bg))
                    .flex()
                    .items_center()
                    .gap(px(1.0))
                    .flex_shrink_0()
                    .child(
                        IntIconButton::new("btn-changes-refresh", "icons/ui/refresh.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_active_worktree_status(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-stage-all", "icons/ui/check.svg", p)
                            .toolbar()
                            .tooltip(translate("changes.stage_all"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_stage_all(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-unstage-all", "icons/ui/rollback.svg", p)
                            .toolbar()
                            .tooltip(translate("changes.unstage_all"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_unstage_all(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-stash", "icons/ui/stash.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.stash"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_stash(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-changes-diff-preview", "icons/ui/diff.svg", p)
                            .toolbar()
                            .tooltip(translate("diff.title"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shell.active_right_panel = Some(RightPanel::Diff);
                                cx.notify();
                            })),
                    ),
            )
            // Official IntelliJ Commit Tree (`Changes` + separate `Unversioned Files` node)
            .child(
                div()
                    .id("changes-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .px(px(4.0))
                    .py(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .overflow_y_scroll()
                    .when(total == 0, |el| {
                        el.child(
                            div()
                                .p(px(10.0))
                                .text_size(px(12.5))
                                .text_color(rgb(t.text_muted))
                                .child(translate("changes.empty")),
                        )
                    })
                    .when(total > 0, |el| {
                        el.child(
                            div()
                                .h(px(24.0))
                                .px(px(4.0))
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .child(icon_svg("icons/ui/chevron-down.svg", 12.0, t.text_muted))
                                .child(
                                    IntCheckbox::new("chk-changes-all", header_check, p)
                                        .label(format!(
                                            "{} ({tracked_total})",
                                            translate("changes.header")
                                        ))
                                        .disabled(tracked_total == 0)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if header_check == CheckState::Checked {
                                                this.action_unstage_all(cx);
                                            } else {
                                                this.action_stage_all(cx);
                                            }
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .pl(px(10.0))
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .children(tracked_rows),
                        )
                    })
                    .when(untracked_count > 0, |el| {
                        el.child(
                            div()
                                .h(px(24.0))
                                .mt(px(4.0))
                                .px(px(4.0))
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .flex_shrink_0()
                                .child(icon_svg("icons/ui/chevron-down.svg", 12.0, t.text_muted))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(t.text_secondary))
                                        .child(format!(
                                            "{} ({untracked_count})",
                                            translate("changes.unversioned")
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .pl(px(10.0))
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .children(untracked_rows),
                        )
                    }),
            )
            // Bottom IntelliJ Islands Commit Message Composer (inset rounded bordered editor + clean action row)
            .child(
                div()
                    .border_t_1()
                    .border_color(rgb(t.island_border))
                    .bg(rgb(t.island_bg))
                    .pt(px(6.0))
                    .pb(px(10.0))
                    .px(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .h(px(20.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                IntCheckbox::new("chk-commit-amend", amend_state, p)
                                    .label(translate("changes.commit_amend"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.amend_commit = !this.amend_commit;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .when(staged_any_count > 0, |el| {
                                        el.child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(t.git_modified))
                                                .whitespace_nowrap()
                                                .child(format!(
                                                    "{staged_any_count} {}",
                                                    translate("changes.staged_count")
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(t.hairline_border))
                                                .child("·"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .font_family(p.mono_font.clone())
                                            .text_size(px(11.0))
                                            .text_color(rgb(if subject_len > 72 {
                                                t.warning
                                            } else {
                                                t.text_muted
                                            }))
                                            .child(format!("{subject_len}/72")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .h(px(84.0))
                            .w_full()
                            .rounded(px(6.0))
                            .bg(rgb(t.island_bg))
                            .border_1()
                            .border_color(rgb(t.island_border))
                            .font_family(p.mono_font.clone())
                            .overflow_hidden()
                            .child(Textarea::new(&self.commit_input).appearance(false).h_full()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        IntButton::new(
                                            "btn-commit-now",
                                            translate("changes.commit_now"),
                                            p,
                                        )
                                        .variant(IntButtonVariant::Primary)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.action_commit(false, window, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        IntButton::new(
                                            "btn-commit-push",
                                            translate("changes.commit_and_push"),
                                            p,
                                        )
                                        .variant(IntButtonVariant::Secondary)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.action_commit(true, window, cx);
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                IntIconButton::new(
                                    "btn-commit-options",
                                    "icons/ui/settings.svg",
                                    p,
                                )
                                .compact()
                                .tooltip(translate("settings.title"))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.settings_open = true;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .when(speed_active, |el| {
                el.child(
                    IntSpeedSearchBar::new(
                        self.shell.speed_search.query.clone(),
                        matched,
                        total,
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
}

#[cfg(test)]
mod tests {
    use super::{file_check_state, split_file_dir_name};
    use graft_git_core::pool::{ChangeKind, FileStatusEntry};
    use graft_ui_shell::components::CheckState;

    #[core::prelude::v1::test]
    fn splits_file_name_and_muted_parent_directory() {
        assert_eq!(
            split_file_dir_name("crates/ui-shell/src/lib.rs"),
            ("lib.rs", Some("crates/ui-shell/src"))
        );
        assert_eq!(split_file_dir_name("README.md"), ("README.md", None));
    }

    #[core::prelude::v1::test]
    fn computes_tri_state_checkbox_for_staged_unstaged_and_mm_files() {
        let staged_only = FileStatusEntry {
            path: "a.rs".into(),
            original_path: None,
            staged: Some(ChangeKind::Modified),
            unstaged: None,
        };
        let unstaged_only = FileStatusEntry {
            path: "b.rs".into(),
            original_path: None,
            staged: None,
            unstaged: Some(ChangeKind::Modified),
        };
        let partial_mm = FileStatusEntry {
            path: "c.rs".into(),
            original_path: None,
            staged: Some(ChangeKind::Modified),
            unstaged: Some(ChangeKind::Modified),
        };
        assert_eq!(file_check_state(&staged_only), CheckState::Checked);
        assert_eq!(file_check_state(&unstaged_only), CheckState::Unchecked);
        assert_eq!(file_check_state(&partial_mm), CheckState::Indeterminate);
    }
}
