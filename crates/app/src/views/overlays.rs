// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::{GraftWindow, PendingConfirm};
use gpui_kit::component::input::Input;
use gpui_kit::*;
use graft_i18n::{AppLocale, translate};
use graft_theme_intui::IntUiMode;
use graft_ui_shell::components::{
    CheckState, IntBadge, IntButton, IntButtonVariant, IntCheckbox, IntListRow, IntModalDialog,
    IntSegmentItem, IntSegmentedControl, IntUiPalette, icon_svg,
};
use graft_ui_shell::keymap::{CommandId, filter_commands, shortcut_for, speed_search_matches};
use graft_ui_shell::{GitLogPlacement, RightPanel, ToolPanel};

#[derive(Clone)]
pub(crate) enum PaletteEntry {
    Command {
        cmd: CommandId,
        label: String,
        shortcut: &'static str,
    },
    Worktree {
        idx: usize,
        label: String,
        folder: String,
    },
    Branch {
        name: String,
    },
    Agent {
        id: String,
        name: String,
        state: String,
    },
}

impl GraftWindow {
    pub(crate) fn build_palette_entries(&self) -> Vec<PaletteEntry> {
        let platform = Self::current_platform();
        let q = self.palette_query.trim();
        let mut items = Vec::new();

        for kb in filter_commands(q) {
            items.push(PaletteEntry::Command {
                cmd: kb.command,
                label: kb.label.to_string(),
                shortcut: shortcut_for(kb.command, platform).unwrap_or(""),
            });
        }
        for (idx, wt) in self.workbench.worktrees.iter().enumerate() {
            let label = wt
                .branch
                .clone()
                .unwrap_or_else(|| wt.head_oid.chars().take(7).collect());
            let folder = wt
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if q.is_empty() || speed_search_matches(q, &label) || speed_search_matches(q, &folder) {
                items.push(PaletteEntry::Worktree { idx, label, folder });
            }
        }
        for b in self.workbench.branches.iter().take(20) {
            if !b.is_remote && (q.is_empty() || speed_search_matches(q, &b.name)) {
                items.push(PaletteEntry::Branch {
                    name: b.name.clone(),
                });
            }
        }
        for a in &self.workbench.agents {
            if q.is_empty() || speed_search_matches(q, &a.spec.name) {
                items.push(PaletteEntry::Agent {
                    id: a.id.clone(),
                    name: a.spec.name.clone(),
                    state: Self::agent_state_label(a.state),
                });
            }
        }
        items
    }

    fn execute_palette_entry(
        &mut self,
        entry: PaletteEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        match entry {
            PaletteEntry::Command { cmd, .. } => self.execute_palette_command(cmd, window, cx),
            PaletteEntry::Worktree { idx, .. } => {
                let _ = self.switch_worktree_index(idx, cx);
                cx.notify();
            }
            PaletteEntry::Branch { name } => self.action_click_branch(name, cx),
            PaletteEntry::Agent { id, .. } => {
                self.selected_agent_id = Some(id);
                self.shell.active_left_panel = Some(ToolPanel::Agents);
                self.shell.active_right_panel = Some(RightPanel::AgentLogs);
                cx.notify();
            }
        }
    }

    pub(crate) fn activate_selected_palette_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = self.build_palette_entries();
        if entries.is_empty() {
            self.palette_open = false;
            cx.notify();
            return;
        }
        let idx = self.palette_selected_idx.min(entries.len() - 1);
        let chosen = entries[idx].clone();
        self.execute_palette_entry(chosen, window, cx);
    }

    /// IntelliJ Search Everywhere overlay searching Actions, Worktrees, Branches, and Agents.
    pub(crate) fn render_command_palette(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let entries = self.build_palette_entries();
        let active_idx = if entries.is_empty() {
            0
        } else {
            self.palette_selected_idx.min(entries.len() - 1)
        };

        IntModalDialog::new("search-everywhere-dialog", translate("palette.title"), p)
            .width(520.0)
            .top_offset(56.0)
            .on_close(cx.listener(|this, _, _, cx| {
                this.palette_open = false;
                cx.notify();
            }))
            .body(Input::new(&self.palette_input).cleanable(true))
            .body(
                div()
                    .id("palette-list-scroll")
                    .max_h(px(340.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .overflow_y_scroll()
                    .children(entries.into_iter().enumerate().map(|(idx, entry)| {
                        let selected = idx == active_idx;
                        let entry_click = entry.clone();
                        match entry {
                            PaletteEntry::Command {
                                label, shortcut, ..
                            } => IntListRow::new(format!("pal-item-{idx}"), p)
                                .height(26)
                                .selected(selected, true)
                                .leading(icon_svg("icons/ui/search.svg", 13.0, t.accent))
                                .label(label)
                                .trailing(IntBadge::neutral(
                                    translate("palette.section.commands"),
                                    p,
                                ))
                                .trailing(
                                    div()
                                        .font_family(p.mono_font.clone())
                                        .text_size(px(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(shortcut),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.execute_palette_entry(entry_click.clone(), window, cx);
                                })),
                            PaletteEntry::Worktree { label, folder, .. } => {
                                IntListRow::new(format!("pal-item-{idx}"), p)
                                    .height(26)
                                    .selected(selected, true)
                                    .leading(icon_svg(
                                        "icons/ui/worktree.svg",
                                        13.0,
                                        t.badge_worktree_fg,
                                    ))
                                    .label(label)
                                    .secondary(folder)
                                    .trailing(IntBadge::accent(
                                        translate("palette.section.worktrees"),
                                        p,
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.execute_palette_entry(entry_click.clone(), window, cx);
                                    }))
                            }
                            PaletteEntry::Branch { name } => {
                                IntListRow::new(format!("pal-item-{idx}"), p)
                                    .height(26)
                                    .selected(selected, true)
                                    .leading(icon_svg(
                                        "icons/ui/branch.svg",
                                        13.0,
                                        t.badge_local_fg,
                                    ))
                                    .label(name)
                                    .trailing(IntBadge::neutral(
                                        translate("palette.section.branches"),
                                        p,
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.execute_palette_entry(entry_click.clone(), window, cx);
                                    }))
                            }
                            PaletteEntry::Agent { name, state, .. } => {
                                IntListRow::new(format!("pal-item-{idx}"), p)
                                    .height(26)
                                    .selected(selected, true)
                                    .leading(icon_svg("icons/ui/agent.svg", 13.0, t.accent))
                                    .label(name)
                                    .trailing(IntBadge::neutral(state, p))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.execute_palette_entry(entry_click.clone(), window, cx);
                                    }))
                            }
                        }
                    })),
            )
            .footer(
                div()
                    .w_full()
                    .text_size(px(11.0))
                    .text_color(rgb(t.text_muted))
                    .child(translate("popup.hint_nav")),
            )
            .into_any_element()
    }

    /// Int UI Settings Dialog (`Ctrl+Alt+S` / `Cmd+,`) persisting preferences atomically.
    pub(crate) fn render_settings_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let is_dark = self.settings.theme_mode == IntUiMode::Dark;
        let is_en = self.settings.locale == AppLocale::En;
        let is_compact = self.settings.compact_density;
        let is_center = self.shell.git_log_placement == GitLogPlacement::MainCenter;
        let auto_check = if self.settings.auto_refresh {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };

        let row = |label: String, control: AnyElement| {
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(t.text_primary))
                        .child(label),
                )
                .child(control)
        };

        let section_sep = |title: String, top_gap: f32| {
            div()
                .w_full()
                .h(px(28.0))
                .mt(px(top_gap))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_secondary))
                        .whitespace_nowrap()
                        .child(title),
                )
                .child(div().flex_1().h(px(1.0)).bg(rgb(t.hairline_border)))
        };

        IntModalDialog::new("settings-dialog", translate("settings.title"), p)
            .width(500.0)
            .on_close(cx.listener(|this, _, _, cx| {
                this.settings_open = false;
                cx.notify();
            }))
            .body(section_sep(translate("settings.appearance"), 0.0))
            .body(row(
                translate("settings.theme"),
                IntSegmentedControl::new(
                    vec![
                        IntSegmentItem::new(
                            "set-theme-dark",
                            translate("settings.theme_dark"),
                            is_dark,
                            cx.listener(|this, _, _, cx| {
                                this.set_theme_mode(IntUiMode::Dark, cx);
                            }),
                        ),
                        IntSegmentItem::new(
                            "set-theme-light",
                            translate("settings.theme_light"),
                            !is_dark,
                            cx.listener(|this, _, _, cx| {
                                this.set_theme_mode(IntUiMode::Light, cx);
                            }),
                        ),
                    ],
                    p,
                )
                .into_any_element(),
            ))
            .body(row(
                translate("settings.language"),
                IntSegmentedControl::new(
                    vec![
                        IntSegmentItem::new(
                            "set-lang-en",
                            "English",
                            is_en,
                            cx.listener(|this, _, window, cx| {
                                this.set_locale(AppLocale::En, window, cx);
                            }),
                        ),
                        IntSegmentItem::new(
                            "set-lang-zh",
                            "简体中文",
                            !is_en,
                            cx.listener(|this, _, window, cx| {
                                this.set_locale(AppLocale::ZhCn, window, cx);
                            }),
                        ),
                    ],
                    p,
                )
                .into_any_element(),
            ))
            .body(row(
                translate("settings.density"),
                IntSegmentedControl::new(
                    vec![
                        IntSegmentItem::new(
                            "set-density-default",
                            translate("settings.density_default"),
                            !is_compact,
                            cx.listener(|this, _, _, cx| {
                                this.set_compact_density(false, cx);
                            }),
                        ),
                        IntSegmentItem::new(
                            "set-density-compact",
                            translate("settings.density_compact"),
                            is_compact,
                            cx.listener(|this, _, _, cx| {
                                this.set_compact_density(true, cx);
                            }),
                        ),
                    ],
                    p,
                )
                .into_any_element(),
            ))
            .body(section_sep(translate("settings.git_section"), 12.0))
            .body(row(
                translate("settings.git_log_placement"),
                IntSegmentedControl::new(
                    vec![
                        IntSegmentItem::new(
                            "set-place-center",
                            translate("settings.placement_center"),
                            is_center,
                            cx.listener(|this, _, _, cx| {
                                this.set_git_log_placement(GitLogPlacement::MainCenter, cx);
                            }),
                        ),
                        IntSegmentItem::new(
                            "set-place-bottom",
                            translate("settings.placement_bottom"),
                            !is_center,
                            cx.listener(|this, _, _, cx| {
                                this.set_git_log_placement(GitLogPlacement::BottomDock, cx);
                            }),
                        ),
                    ],
                    p,
                )
                .into_any_element(),
            ))
            .body(row(
                translate("settings.auto_refresh"),
                IntCheckbox::new("set-auto-refresh", auto_check, p)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_auto_refresh(cx);
                    }))
                    .into_any_element(),
            ))
            .body(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(t.text_secondary))
                            .child(translate("settings.worktree_template")),
                    )
                    .child(Input::new(&self.worktree_template_input)),
            )
            .footer(
                IntButton::new("btn-settings-done", translate("settings.close"), p)
                    .variant(IntButtonVariant::Primary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Destructive Action / Dirty Guard Confirmation Modal.
    pub(crate) fn render_confirm_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let Some(pending) = self.pending_confirm.as_ref() else {
            return div().into_any_element();
        };

        let (summary, confirm_label) = match pending {
            PendingConfirm::ForceRemoveWorktree { path, guard } => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                (
                    format!(
                        "{} '{name}'? ({} {} {})",
                        translate("confirm.force_remove_worktree"),
                        guard.dirty_files,
                        translate("confirm.dirty_details"),
                        guard.is_locked
                    ),
                    translate("worktree.confirm_force"),
                )
            }
            PendingConfirm::DiscardFile { path, is_untracked } => (
                if *is_untracked {
                    format!("{} '{path}'?", translate("confirm.delete_untracked"))
                } else {
                    format!("{} '{path}'?", translate("confirm.discard_changes"))
                },
                translate("changes.rollback"),
            ),
            PendingConfirm::ResetHard { target_ref } => (
                format!(
                    "{} '{target_ref}'? {}",
                    translate("confirm.reset_hard"),
                    translate("confirm.reset_hard_warn")
                ),
                translate("reflog.reset_hard"),
            ),
        };

        IntModalDialog::new(
            "destructive-confirm-dialog",
            translate("dialog.destructive_title"),
            p,
        )
        .width(440.0)
        .on_close(cx.listener(|this, _, _, cx| {
            this.pending_confirm = None;
            cx.notify();
        }))
        .body(
            div()
                .text_size(px(13.0))
                .text_color(rgb(t.text_primary))
                .child(summary),
        )
        .footer(
            IntButton::new("btn-confirm-cancel", translate("dialog.cancel"), p)
                .variant(IntButtonVariant::Secondary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pending_confirm = None;
                    cx.notify();
                })),
        )
        .footer(
            IntButton::new("btn-confirm-danger", confirm_label, p)
                .variant(IntButtonVariant::Danger)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.action_confirm_pending(cx);
                })),
        )
        .into_any_element()
    }
}
