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
    IntPanelHeader, IntSpeedSearchBar, IntUiPalette, icon_svg,
};
use graft_ui_shell::{ActivePane, ToolPanel};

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
        let staged_full = entries
            .iter()
            .filter(|e| e.staged.is_some() && e.unstaged.is_none())
            .count();
        let any_staged = entries.iter().any(|e| e.staged.is_some());
        let header_check = if total == 0 || !any_staged {
            CheckState::Unchecked
        } else if staged_full == total {
            CheckState::Checked
        } else {
            CheckState::Indeterminate
        };

        let filtered: Vec<(usize, &FileStatusEntry)> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !speed_active || self.shell.speed_search.matches(&e.path))
            .collect();
        let matched = filtered.len();
        let amend_state = if self.amend_commit {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };

        div()
            .id("changes-tool-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.panel_surface))
            .overflow_hidden()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shell.set_active_pane(pane_id);
                cx.notify();
            }))
            .child(
                IntPanelHeader::new(translate("panel.commit"), p)
                    .count(total)
                    .active(pane_active)
                    .action(
                        IntIconButton::new("btn-changes-refresh", "icons/ui/refresh.svg", p)
                            .compact()
                            .tooltip(translate("toolbar.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_active_worktree_status(cx);
                            })),
                    ),
            )
            // Unified IntelliJ Changes tree group header with chevron + tri-state checkbox
            .child(
                div()
                    .h(px(26.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .flex_shrink_0()
                    .child(icon_svg("icons/ui/chevron-down.svg", 12.0, t.text_muted))
                    .child(
                        IntCheckbox::new("chk-changes-all", header_check, p)
                            .label(format!("{} ({total})", translate("changes.header")))
                            .disabled(total == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if header_check == CheckState::Checked {
                                    this.action_unstage_all(cx);
                                } else {
                                    this.action_stage_all(cx);
                                }
                            })),
                    ),
            )
            // Indented Changes File Tree
            .child(
                div()
                    .id("changes-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .pl(px(16.0))
                    .pr(px(4.0))
                    .pb(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .overflow_y_scroll()
                    .when(filtered.is_empty(), |el| {
                        el.child(
                            div()
                                .p(px(10.0))
                                .text_size(px(12.5))
                                .text_color(rgb(t.text_muted))
                                .child(translate("changes.empty")),
                        )
                    })
                    .children(filtered.into_iter().map(|(idx, e)| {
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
                            .label(file_name.to_string())
                            .label_color(status_col)
                            .highlight_ranges(hl)
                            .hover_action(
                                IntIconButton::new(
                                    format!("act-diff-{idx}"),
                                    "icons/ui/diff.svg",
                                    p,
                                )
                                .compact()
                                .tooltip(translate("diff.title"))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.select_working_file(
                                            diff_path.clone(),
                                            DiffStagedScope::Unstaged,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            )
                            .hover_action(
                                IntIconButton::new(
                                    format!("act-rollback-{idx}"),
                                    "icons/ui/rollback.svg",
                                    p,
                                )
                                .compact()
                                .icon_color(t.danger)
                                .tooltip(translate("changes.rollback"))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.pending_confirm = Some(PendingConfirm::DiscardFile {
                                            path: rollback_path.clone(),
                                            is_untracked,
                                        });
                                        cx.notify();
                                    },
                                )),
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
                                this.select_working_file(
                                    path.clone(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                            }));

                        if let Some(dir) = parent_dir {
                            row = row.secondary(dir.to_string());
                        }
                        row
                    })),
            )
            // Bottom IntelliJ Commit Message Editor (full-bleed editor surface + clean 40px action bar)
            .child(
                div()
                    .border_t_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .child(
                        div()
                            .h(px(26.0))
                            .px(px(10.0))
                            .bg(rgb(t.panel_surface))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                IntCheckbox::new("chk-commit-amend", amend_state, p)
                                    .label(translate("changes.commit_amend"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.amend_commit = !this.amend_commit;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h(px(80.0))
                            .w_full()
                            .bg(rgb(t.editor_bg))
                            .child(Textarea::new(&self.commit_input).appearance(false).h_full()),
                    )
                    .child(
                        div()
                            .h(px(40.0))
                            .px(px(10.0))
                            .bg(rgb(t.panel_surface))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                IntButton::new(
                                    "btn-commit-now",
                                    translate("changes.commit_now"),
                                    p,
                                )
                                .variant(IntButtonVariant::Primary)
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.action_commit(false, window, cx);
                                    },
                                )),
                            )
                            .child(
                                IntButton::new(
                                    "btn-commit-push",
                                    translate("changes.commit_and_push"),
                                    p,
                                )
                                .variant(IntButtonVariant::Secondary)
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.action_commit(true, window, cx);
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
