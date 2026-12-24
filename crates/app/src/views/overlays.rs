// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::config::AppSettings;
use crate::workbench::{
    ContextMenuTarget, DiffStagedScope, GraftWindow, PendingConfirm, SearchEverywhereScope,
    SettingsCategory,
};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::worktree::resolve_worktree_path;
use graft_i18n::{AppLocale, translate};
use graft_theme_intui::IntUiMode;
use graft_ui_shell::components::{
    CheckState, IconSize, IntBadge, IntButton, IntButtonVariant, IntCheckbox, IntContextMenu,
    IntIconButton, IntLink, IntListRow, IntMenuItem, IntModalDialog, IntSegmentItem,
    IntSegmentedControl, IntTextField, IntToast, IntUiPalette, icon_svg_sized,
};
use graft_ui_shell::keymap::{CommandId, filter_commands, shortcut_for, speed_search_matches};
use graft_ui_shell::{OVERLAY_RADIUS_PX, RightPanel, ToolPanel};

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
        is_remote: bool,
    },
    Agent {
        id: String,
        name: String,
        state: String,
    },
}

impl PaletteEntry {
    fn section_key(&self) -> &'static str {
        match self {
            Self::Command { .. } => "palette.section.commands",
            Self::Branch { .. } => "palette.section.branches",
            Self::Worktree { .. } => "palette.section.worktrees",
            Self::Agent { .. } => "palette.section.agents",
        }
    }
}

fn scope_label(scope: SearchEverywhereScope) -> String {
    match scope {
        SearchEverywhereScope::All => translate("palette.scope.all"),
        SearchEverywhereScope::Actions => translate("palette.section.commands"),
        SearchEverywhereScope::Branches => translate("palette.section.branches"),
        SearchEverywhereScope::Worktrees => translate("palette.section.worktrees"),
        SearchEverywhereScope::Agents => translate("palette.section.agents"),
    }
}

fn category_label(cat: SettingsCategory) -> String {
    match cat {
        SettingsCategory::Appearance => translate("settings.cat.appearance"),
        SettingsCategory::Git => translate("settings.cat.git"),
        SettingsCategory::Worktrees => translate("settings.cat.worktrees"),
        SettingsCategory::Agents => translate("settings.cat.agents"),
        SettingsCategory::Keymap => translate("settings.cat.keymap"),
    }
}

fn category_matches_query(cat: SettingsCategory, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let label = category_label(cat);
    if speed_search_matches(q, &label) {
        return true;
    }
    let keywords: &[&str] = match cat {
        SettingsCategory::Appearance => &[
            "theme", "dark", "light", "language", "locale", "density", "compact",
        ],
        SettingsCategory::Git => &[
            "git",
            "log",
            "placement",
            "bottom",
            "center",
            "refresh",
            "watcher",
        ],
        SettingsCategory::Worktrees => &["worktree", "template", "path", "folder"],
        SettingsCategory::Agents => &["agent", "claude", "codex", "gemini", "opencode", "cli"],
        SettingsCategory::Keymap => &["keymap", "shortcut", "hotkey", "binding", "keyboard"],
    };
    if keywords.iter().any(|kw| speed_search_matches(q, kw)) {
        return true;
    }
    if cat == SettingsCategory::Keymap {
        let platform = GraftWindow::current_platform();
        return filter_commands("").into_iter().any(|kb| {
            speed_search_matches(q, kb.label)
                || shortcut_for(kb.command, platform).is_some_and(|sc| speed_search_matches(q, sc))
        });
    }
    false
}

impl GraftWindow {
    pub(crate) fn build_palette_entries(&self) -> Vec<PaletteEntry> {
        let platform = Self::current_platform();
        let q = self.palette_query.trim();
        let scope = self.palette_scope;
        let include_remotes = self.palette_include_remotes;
        let mut items = Vec::new();

        if matches!(
            scope,
            SearchEverywhereScope::All | SearchEverywhereScope::Actions
        ) {
            for kb in filter_commands(q) {
                items.push(PaletteEntry::Command {
                    cmd: kb.command,
                    label: kb.label.to_string(),
                    shortcut: shortcut_for(kb.command, platform).unwrap_or(""),
                });
            }
        }
        if matches!(
            scope,
            SearchEverywhereScope::All | SearchEverywhereScope::Branches
        ) {
            let limit = if scope == SearchEverywhereScope::Branches {
                50
            } else {
                20
            };
            let mut added = 0usize;
            for b in &self.workbench.branches {
                if !include_remotes && b.is_remote {
                    continue;
                }
                if q.is_empty() || speed_search_matches(q, &b.name) {
                    items.push(PaletteEntry::Branch {
                        name: b.name.clone(),
                        is_remote: b.is_remote,
                    });
                    added += 1;
                    if added >= limit {
                        break;
                    }
                }
            }
        }
        if matches!(
            scope,
            SearchEverywhereScope::All | SearchEverywhereScope::Worktrees
        ) {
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
                if q.is_empty()
                    || speed_search_matches(q, &label)
                    || speed_search_matches(q, &folder)
                {
                    items.push(PaletteEntry::Worktree { idx, label, folder });
                }
            }
        }
        if matches!(
            scope,
            SearchEverywhereScope::All | SearchEverywhereScope::Agents
        ) {
            for a in &self.workbench.agents {
                if q.is_empty() || speed_search_matches(q, &a.spec.name) {
                    items.push(PaletteEntry::Agent {
                        id: a.id.clone(),
                        name: a.spec.name.clone(),
                        state: Self::agent_state_label(a.state),
                    });
                }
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
            PaletteEntry::Branch { name, .. } => self.action_click_branch(name, cx),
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

    /// Official IntelliJ Islands Frameless Search Everywhere Popup (`600px` wide, 5 scope tabs,
    /// `Include remotes` toggle, grouped results with non-selectable section headers, Advertiser bar).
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
        let show_section_headers = self.palette_scope == SearchEverywhereScope::All;
        let remotes_check = if self.palette_include_remotes {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };

        let mut list_elements: Vec<AnyElement> = Vec::new();
        let mut last_section: Option<&'static str> = None;

        for (idx, entry) in entries.iter().enumerate() {
            if show_section_headers {
                let sec = entry.section_key();
                if last_section != Some(sec) {
                    last_section = Some(sec);
                    list_elements.push(
                        div()
                            .h(px(22.0))
                            .w_full()
                            .px(px(10.0))
                            .mt(px(if idx == 0 { 0.0 } else { 4.0 }))
                            .flex()
                            .items_center()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_muted))
                            .child(translate(sec))
                            .into_any_element(),
                    );
                }
            }

            let selected = idx == active_idx;
            let entry_click = entry.clone();
            let row = match entry {
                PaletteEntry::Command {
                    cmd,
                    label,
                    shortcut,
                } => {
                    let (icon_path, icon_col) = match cmd {
                        CommandId::SearchEverywhere => ("icons/ui/search.svg", t.accent),
                        CommandId::OpenRepository => ("icons/ui/folder.svg", t.icon_default),
                        CommandId::Commit | CommandId::AmendCommit => {
                            ("icons/ui/commit.svg", t.accent)
                        }
                        CommandId::Push => ("icons/ui/push.svg", t.git_added),
                        CommandId::Pull => ("icons/ui/pull.svg", t.accent),
                        CommandId::Fetch => ("icons/ui/fetch.svg", t.icon_default),
                        CommandId::BranchesPopup => ("icons/ui/branch.svg", t.ref_local_icon),
                        CommandId::WorktreeSwitcher => {
                            ("icons/ui/worktree.svg", t.badge_worktree_fg)
                        }
                        CommandId::ToggleAgentsPanel => ("icons/ui/agent.svg", t.accent),
                        CommandId::ToggleGitLogPlacement => ("icons/ui/dock.svg", t.icon_default),
                        CommandId::ToggleDiff
                        | CommandId::NextDiffChange
                        | CommandId::PrevDiffChange => ("icons/ui/diff.svg", t.icon_default),
                        CommandId::ToggleConsole => ("icons/ui/console.svg", t.icon_default),
                        CommandId::ToggleReflog => ("icons/ui/history.svg", t.icon_default),
                        CommandId::OpenSettings => ("icons/ui/settings.svg", t.icon_default),
                    };
                    IntListRow::new(format!("pal-item-{idx}"), p)
                        .height(26)
                        .selected(selected, true)
                        .leading(icon_svg_sized(icon_path, IconSize::Sm, icon_col))
                        .label(label.clone())
                        .trailing(
                            div()
                                .font_family(p.mono_font.clone())
                                .text_size(px(11.0))
                                .text_color(rgb(t.text_muted))
                                .child(*shortcut),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.execute_palette_entry(entry_click.clone(), window, cx);
                        }))
                }
                PaletteEntry::Worktree { label, folder, .. } => {
                    IntListRow::new(format!("pal-item-{idx}"), p)
                        .height(26)
                        .selected(selected, true)
                        .leading(icon_svg_sized(
                            "icons/ui/worktree.svg",
                            IconSize::Sm,
                            t.badge_worktree_fg,
                        ))
                        .label(label.clone())
                        .secondary(folder.clone())
                        .trailing(IntBadge::accent(translate("palette.section.worktrees"), p))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.execute_palette_entry(entry_click.clone(), window, cx);
                        }))
                }
                PaletteEntry::Branch { name, is_remote } => {
                    IntListRow::new(format!("pal-item-{idx}"), p)
                        .height(26)
                        .selected(selected, true)
                        .leading(icon_svg_sized(
                            "icons/ui/branch.svg",
                            IconSize::Sm,
                            if *is_remote {
                                t.ref_remote_icon
                            } else {
                                t.ref_local_icon
                            },
                        ))
                        .label(name.clone())
                        .trailing(IntBadge::neutral(
                            if *is_remote {
                                translate("branches.remote")
                            } else {
                                translate("branches.local")
                            },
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
                        .leading(icon_svg_sized("icons/ui/agent.svg", IconSize::Sm, t.accent))
                        .label(name.clone())
                        .trailing(IntBadge::neutral(state.clone(), p))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.execute_palette_entry(entry_click.clone(), window, cx);
                        }))
                }
            };
            list_elements.push(row.into_any_element());
        }

        let is_empty = list_elements.is_empty();
        let can_reset_scope = self.palette_scope != SearchEverywhereScope::All;

        div()
            .id("search-everywhere-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(64.0))
            .bg(rgba(0x00000044))
            .on_click(cx.listener(|this, _, _, cx| {
                this.palette_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("search-everywhere-popup")
                    .w(px(600.0))
                    .max_w_full()
                    .rounded(px(OVERLAY_RADIUS_PX as f32))
                    .bg(rgb(t.popover_surface))
                    .border_1()
                    .border_color(rgb(t.popup_border))
                    .shadow(p.overlay_shadow())
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    // 36px Scope Tab Bar + Include Remotes
                    .child(
                        div()
                            .h(px(36.0))
                            .w_full()
                            .px(px(12.0))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(div().h_full().flex().items_center().gap(px(14.0)).children(
                                SearchEverywhereScope::ALL_TABS.into_iter().map(|tab| {
                                    let active = self.palette_scope == tab;
                                    div()
                                        .id(SharedString::from(format!("se-tab-{tab:?}")))
                                        .relative()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(px(13.0))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(if active {
                                            t.text_bright
                                        } else {
                                            t.text_secondary
                                        }))
                                        .hover(move |s| s.text_color(rgb(t.text_primary)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.palette_scope = tab;
                                            this.palette_selected_idx = 0;
                                            cx.notify();
                                        }))
                                        .child(scope_label(tab))
                                        .when(active, |el| {
                                            el.child(
                                                div()
                                                    .absolute()
                                                    .bottom_0()
                                                    .left_0()
                                                    .right_0()
                                                    .h(px(2.0))
                                                    .rounded_t(px(2.0))
                                                    .bg(rgb(t.accent)),
                                            )
                                        })
                                }),
                            ))
                            .child(
                                IntCheckbox::new("chk-se-remotes", remotes_check, p)
                                    .label(translate("palette.include_remotes"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.palette_include_remotes =
                                            !this.palette_include_remotes;
                                        this.palette_selected_idx = 0;
                                        cx.notify();
                                    })),
                            ),
                    )
                    // 40px Borderless Search Input Row
                    .child(
                        div()
                            .h(px(40.0))
                            .w_full()
                            .px(px(12.0))
                            .bg(rgb(t.island_bg))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon_svg_sized(
                                "icons/ui/search.svg",
                                IconSize::Md,
                                t.text_muted,
                            ))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.palette_input)
                                        .appearance(false)
                                        .cleanable(true),
                                ),
                            ),
                    )
                    // Grouped Results List (`max_h: 360px`)
                    .child(if is_empty {
                        div()
                            .h(px(120.0))
                            .w_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(translate("palette.empty")),
                            )
                            .when(can_reset_scope, |el| {
                                el.child(
                                    IntLink::new(
                                        "btn-se-reset-scope",
                                        translate("palette.reset_scope"),
                                        p,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.palette_scope = SearchEverywhereScope::All;
                                            this.palette_selected_idx = 0;
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .into_any_element()
                    } else {
                        div()
                            .id("palette-list-scroll")
                            .max_h(px(360.0))
                            .p(px(6.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .overflow_y_scroll()
                            .children(list_elements)
                            .into_any_element()
                    })
                    // 28px Bottom Advertiser Hint Bar
                    .child(
                        div()
                            .h(px(28.0))
                            .w_full()
                            .px(px(12.0))
                            .bg(rgb(t.popup_advertiser_bg))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("palette.hint_tabs")),
                    ),
            )
            .into_any_element()
    }

    /// Official IntelliJ Islands Two-Column Settings Dialog (`760×540`, 5 categories, search filter,
    /// transactional live preview with `Cancel`/`Esc` rollback, `Apply`, `OK`, `Reset to Defaults`).
    pub(crate) fn render_settings_modal(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let draft: &AppSettings = self.settings_draft.as_ref().unwrap_or(&self.settings);
        let has_changes = self.settings_has_pending_changes();
        let is_dark = draft.theme_mode == IntUiMode::Dark;
        let is_en = draft.locale == AppLocale::En;
        let is_compact = draft.compact_density;
        let is_center = !draft.git_log_placement_bottom;
        let auto_check = if draft.auto_refresh {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let tree_check = if self.state.changes_tree_view {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let worktree_preview = resolve_worktree_path(
            &self.repo_root,
            &draft.worktree_path_template,
            "feat/example",
        )
        .display()
        .to_string();

        let visible_categories: Vec<SettingsCategory> = SettingsCategory::ALL
            .into_iter()
            .filter(|&cat| category_matches_query(cat, &self.settings_search_query))
            .collect();
        let active_cat = if visible_categories.contains(&self.settings_category) {
            self.settings_category
        } else {
            visible_categories
                .first()
                .copied()
                .unwrap_or(SettingsCategory::Appearance)
        };

        let form_row = |label: String, control: AnyElement| {
            div()
                .w_full()
                .min_h(px(32.0))
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(
                    div()
                        .w(px(168.0))
                        .flex_shrink_0()
                        .text_size(px(13.0))
                        .text_color(rgb(t.text_primary))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .child(control),
                )
        };

        let right_body: AnyElement = match active_cat {
            SettingsCategory::Appearance => div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(form_row(
                    translate("settings.theme"),
                    IntSegmentedControl::new(
                        vec![
                            IntSegmentItem::new(
                                "set-theme-dark",
                                translate("settings.theme_dark"),
                                is_dark,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.theme_mode = IntUiMode::Dark,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                            IntSegmentItem::new(
                                "set-theme-light",
                                translate("settings.theme_light"),
                                !is_dark,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.theme_mode = IntUiMode::Light,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                        ],
                        p,
                    )
                    .into_any_element(),
                ))
                .child(form_row(
                    translate("settings.language"),
                    IntSegmentedControl::new(
                        vec![
                            IntSegmentItem::new(
                                "set-lang-en",
                                "English",
                                is_en,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.locale = AppLocale::En,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                            IntSegmentItem::new(
                                "set-lang-zh",
                                "简体中文",
                                !is_en,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.locale = AppLocale::ZhCn,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                        ],
                        p,
                    )
                    .into_any_element(),
                ))
                .child(form_row(
                    translate("settings.density"),
                    IntSegmentedControl::new(
                        vec![
                            IntSegmentItem::new(
                                "set-density-default",
                                translate("settings.density_default"),
                                !is_compact,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.compact_density = false,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                            IntSegmentItem::new(
                                "set-density-compact",
                                translate("settings.density_compact"),
                                is_compact,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.compact_density = true,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                        ],
                        p,
                    )
                    .into_any_element(),
                ))
                .into_any_element(),
            SettingsCategory::Git => div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(form_row(
                    translate("settings.git_log_placement"),
                    IntSegmentedControl::new(
                        vec![
                            IntSegmentItem::new(
                                "set-place-center",
                                translate("settings.placement_center"),
                                is_center,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.git_log_placement_bottom = false,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                            IntSegmentItem::new(
                                "set-place-bottom",
                                translate("settings.placement_bottom"),
                                !is_center,
                                cx.listener(|this, _, window, cx| {
                                    this.update_settings_draft(
                                        |d| d.git_log_placement_bottom = true,
                                        Some(window),
                                        cx,
                                    );
                                }),
                            ),
                        ],
                        p,
                    )
                    .into_any_element(),
                ))
                .child(form_row(
                    translate("settings.auto_refresh"),
                    IntCheckbox::new("set-auto-refresh", auto_check, p)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.update_settings_draft(
                                |d| d.auto_refresh = !d.auto_refresh,
                                Some(window),
                                cx,
                            );
                        }))
                        .into_any_element(),
                ))
                .child(form_row(
                    translate("changes.group_by_dir"),
                    IntCheckbox::new("set-changes-tree", tree_check, p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_changes_tree_view(cx);
                        }))
                        .into_any_element(),
                ))
                .into_any_element(),
            SettingsCategory::Worktrees => div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_primary))
                        .child(translate("settings.worktree_template")),
                )
                .child(
                    IntTextField::new("set-wt-template-field", p)
                        .focused(
                            self.worktree_template_input
                                .focus_handle(cx)
                                .is_focused(window),
                        )
                        .child(Input::new(&self.worktree_template_input).appearance(false)),
                )
                .child(
                    div()
                        .p(px(10.0))
                        .rounded(px(6.0))
                        .bg(rgb(t.panel_surface))
                        .border_1()
                        .border_color(rgb(t.hairline_border))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(t.text_secondary))
                                .child(translate("settings.worktree_preview")),
                        )
                        .child(
                            div()
                                .font_family(p.mono_font.clone())
                                .text_size(px(12.0))
                                .text_color(rgb(t.text_primary))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(worktree_preview),
                        ),
                )
                .into_any_element(),
            SettingsCategory::Agents => {
                let presets = [
                    ("Claude Code", "claude"),
                    ("Codex CLI", "codex"),
                    ("Gemini CLI", "gemini"),
                    ("OpenCode", "opencode"),
                ];
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(presets.into_iter().map(|(name, bin)| {
                        div()
                            .h(px(34.0))
                            .px(px(10.0))
                            .rounded(px(6.0))
                            .bg(rgb(t.panel_surface))
                            .border_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(icon_svg_sized(
                                        "icons/ui/agent.svg",
                                        IconSize::Sm,
                                        t.accent,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(name),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(px(12.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(bin),
                            )
                    }))
                    .into_any_element()
            }
            SettingsCategory::Keymap => {
                let platform = Self::current_platform();
                let kq = self.settings_search_query.trim();
                let bindings: Vec<_> = filter_commands("")
                    .into_iter()
                    .filter(|kb| {
                        kq.is_empty()
                            || speed_search_matches(kq, kb.label)
                            || shortcut_for(kb.command, platform)
                                .is_some_and(|sc| speed_search_matches(kq, sc))
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .h(px(24.0))
                            .px(px(8.0))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_muted))
                            .child(translate("settings.keymap_action"))
                            .child(translate("settings.keymap_shortcut")),
                    )
                    .children(bindings.into_iter().map(|kb| {
                        let sc = shortcut_for(kb.command, platform).unwrap_or("");
                        div()
                            .h(px(26.0))
                            .px(px(8.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(kb.label),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(3.0))
                                    .bg(rgb(t.island_tab_bg))
                                    .font_family(p.mono_font.clone())
                                    .text_size(px(11.0))
                                    .text_color(rgb(t.text_secondary))
                                    .child(sc),
                            )
                    }))
                    .into_any_element()
            }
        };

        let btn_ok = IntButton::new("btn-settings-ok", translate("settings.ok"), p)
            .variant(IntButtonVariant::Primary)
            .on_click(cx.listener(|this, _, window, cx| {
                this.apply_settings_draft(true, Some(window), cx);
            }));
        let btn_cancel = IntButton::new("btn-settings-cancel", translate("dialog.cancel"), p)
            .variant(IntButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, window, cx| {
                this.cancel_settings_draft(Some(window), cx);
            }));
        let btn_apply = IntButton::new("btn-settings-apply", translate("settings.apply"), p)
            .variant(IntButtonVariant::Secondary)
            .disabled(!has_changes)
            .on_click(cx.listener(|this, _, window, cx| {
                this.apply_settings_draft(false, Some(window), cx);
            }));

        div()
            .id("settings-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000055))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, window, cx| {
                this.cancel_settings_draft(Some(window), cx);
            }))
            .child(
                div()
                    .id("settings-dialog-card")
                    .w(px(760.0))
                    .h(px(540.0))
                    .max_w_full()
                    .max_h_full()
                    .rounded(px(OVERLAY_RADIUS_PX as f32))
                    .bg(rgb(t.island_bg))
                    .border_1()
                    .border_color(rgb(t.popup_border))
                    .shadow(p.overlay_shadow())
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    // 36px Dialog Title Bar
                    .child(
                        div()
                            .h(px(36.0))
                            .w_full()
                            .px(px(14.0))
                            .bg(rgb(t.panel_surface))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(translate("settings.title")),
                            )
                            .child(
                                IntIconButton::new("btn-settings-x", "icons/ui/close.svg", p)
                                    .compact()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_settings_draft(Some(window), cx);
                                    })),
                            ),
                    )
                    // Two-Column Body (`210px` sidebar + scrollable right pane)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .overflow_hidden()
                            .child(
                                div()
                                    .w(px(220.0))
                                    .h_full()
                                    .flex_shrink_0()
                                    .bg(rgb(t.panel_surface))
                                    .border_r_1()
                                    .border_color(rgb(t.hairline_border))
                                    .p(px(10.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .child(
                                        IntTextField::new("settings-search-field", p)
                                            .compact()
                                            .focused(
                                                self.settings_search_input
                                                    .focus_handle(cx)
                                                    .is_focused(window),
                                            )
                                            .leading_icon("icons/ui/search.svg")
                                            .clearable(
                                                !self.settings_search_query.is_empty(),
                                                cx.listener(|this, _, window, cx| {
                                                    this.settings_search_query.clear();
                                                    this.settings_search_input
                                                        .update(cx, |inp, cx| {
                                                            inp.set_value("", window, cx)
                                                        });
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                Input::new(&self.settings_search_input)
                                                    .appearance(false),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .children(visible_categories.into_iter().map(|cat| {
                                                let selected = cat == active_cat;
                                                IntListRow::new(format!("set-cat-{cat:?}"), p)
                                                    .height(28)
                                                    .selected(selected, true)
                                                    .label(category_label(cat))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.settings_category = cat;
                                                        cx.notify();
                                                    }))
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("settings-right-scroll")
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .p(px(20.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(14.0))
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .pb(px(8.0))
                                            .border_b_1()
                                            .border_color(rgb(t.hairline_border))
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text_bright))
                                            .child(category_label(active_cat)),
                                    )
                                    .child(right_body),
                            ),
                    )
                    // 48px Footer (`Reset to Defaults` left, OS-specific `OK / Cancel / Apply` right)
                    .child(
                        div()
                            .h(px(48.0))
                            .w_full()
                            .px(px(16.0))
                            .bg(rgb(t.panel_surface))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_shrink_0()
                            .child(
                                IntLink::new(
                                    "btn-settings-reset",
                                    translate("settings.reset_defaults"),
                                    p,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.reset_settings_draft_to_defaults(window, cx);
                                    },
                                )),
                            )
                            .child(if cfg!(target_os = "macos") {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(btn_cancel)
                                    .child(btn_apply)
                                    .child(btn_ok)
                            } else {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(btn_ok)
                                    .child(btn_cancel)
                                    .child(btn_apply)
                            }),
                    ),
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

    /// Floating 8px-radius IntelliJ Islands right-click Context Menu.
    pub(crate) fn render_context_menu(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(menu) = self.context_menu.as_ref() else {
            return div().into_any_element();
        };

        let items: Vec<IntMenuItem> = match &menu.target {
            ContextMenuTarget::Commit {
                oid,
                short_oid,
                summary,
            } => {
                let view_oid = oid.clone();
                let copy_hash = short_oid.clone();
                let copy_msg = summary.clone();
                vec![
                    IntMenuItem::action("ctx-commit-view", translate("context.view_commit"))
                        .with_icon("icons/ui/diff.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.select_commit(view_oid.clone(), cx);
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-commit-hash", translate("context.copy_hash"))
                        .with_icon("icons/ui/commit.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_hash.clone(), cx);
                        })),
                    IntMenuItem::action("ctx-commit-msg", translate("context.copy_message"))
                        .with_icon("icons/ui/file.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_msg.clone(), cx);
                        })),
                ]
            }
            ContextMenuTarget::Branch { name } => {
                let checkout_name = name.clone();
                let copy_name = name.clone();
                vec![
                    IntMenuItem::action(
                        "ctx-branch-checkout",
                        translate("context.checkout_branch"),
                    )
                    .with_icon("icons/ui/branch.svg")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_click_branch(checkout_name.clone(), cx);
                    })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-branch-copy", translate("context.copy_branch"))
                        .with_icon("icons/ui/file.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_name.clone(), cx);
                        })),
                ]
            }
            ContextMenuTarget::ChangeFile {
                path,
                is_staged,
                is_untracked,
            } => {
                let diff_path = path.clone();
                let stage_path = path.clone();
                let copy_path = path.clone();
                let rollback_path = path.clone();
                let staged = *is_staged;
                let untracked = *is_untracked;
                vec![
                    IntMenuItem::action("ctx-file-diff", translate("context.open_diff"))
                        .with_icon("icons/ui/diff.svg")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.select_working_file(
                                diff_path.clone(),
                                DiffStagedScope::Unstaged,
                                window,
                                cx,
                            );
                        })),
                    IntMenuItem::action(
                        "ctx-file-stage",
                        if staged {
                            translate("context.unstage_file")
                        } else {
                            translate("context.stage_file")
                        },
                    )
                    .with_icon(if staged {
                        "icons/ui/minus.svg"
                    } else {
                        "icons/ui/plus.svg"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        if staged {
                            this.action_unstage_file(stage_path.clone(), cx);
                        } else {
                            this.action_stage_file(stage_path.clone(), cx);
                        }
                    })),
                    IntMenuItem::action("ctx-file-copy", translate("context.copy_path"))
                        .with_icon("icons/ui/file.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_path.clone(), cx);
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-file-rollback", translate("context.rollback_file"))
                        .with_icon("icons/ui/rollback.svg")
                        .danger()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.pending_confirm = Some(PendingConfirm::DiscardFile {
                                path: rollback_path.clone(),
                                is_untracked: untracked,
                            });
                            cx.notify();
                        })),
                ]
            }
        };

        IntContextMenu::new("graft-context-menu", p)
            .position(menu.left_px, menu.top_px)
            .min_width(210.0)
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }))
            .items(items)
            .into_any_element()
    }

    /// Bottom-right floating IntelliJ Islands notification balloon (`IntToast`).
    pub(crate) fn render_toast_overlay(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(toast) = self.active_toast.as_ref() else {
            return div().into_any_element();
        };
        let mut el = IntToast::new(
            format!("graft-toast-{}", toast.id),
            toast.kind,
            toast.title.clone(),
            p,
        )
        .on_dismiss(cx.listener(|this, _, _, cx| {
            this.dismiss_toast(cx);
        }));
        if let Some(body) = toast.body.as_ref() {
            el = el.body(body.clone());
        }
        div()
            .absolute()
            .bottom(px(34.0))
            .right(px(52.0))
            .child(el)
            .into_any_element()
    }
}
