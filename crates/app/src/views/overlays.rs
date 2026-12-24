// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::config::{
    AppSettings, EDITOR_FONT_FAMILY_PRESETS, EDITOR_FONT_SIZE_PRESETS, UI_FONT_FAMILY_PRESETS,
    UI_FONT_SIZE_PRESETS, UI_ZOOM_PRESETS,
};
use crate::workbench::{
    ContextMenuTarget, DiffStagedScope, GraftWindow, PendingConfirm, SearchEverywhereScope,
    SettingsCategory, SettingsDropdown,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_git_core::worktree::resolve_worktree_path;
use graft_i18n::{AppLocale, translate};
use graft_theme_intui::IntUiMode;
use graft_ui_shell::components::{
    CheckState, IconSize, IntBadge, IntButton, IntButtonVariant, IntCheckbox, IntContextMenu,
    IntDropdown, IntDropdownOption, IntLink, IntListRow, IntMenuItem, IntModalDialog, IntTextField,
    IntToast, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::keymap::{CommandId, filter_commands, shortcut_for, speed_search_matches};
use graft_ui_shell::{RightPanel, ToolPanel};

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
        SettingsCategory::Notifications => translate("settings.cat.notifications"),
        SettingsCategory::Editor => translate("settings.cat.editor"),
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
            "theme", "dark", "light", "language", "locale", "density", "compact", "zoom", "scale",
            "font", "size", "缩放", "字体",
        ],
        SettingsCategory::Notifications => &[
            "notification", "notifications", "balloon", "system", "toast", "alert", "popup",
            "通知", "系统通知", "气泡",
        ],
        SettingsCategory::Editor => &[
            "editor",
            "code",
            "font",
            "size",
            "mono",
            "diff",
            "merge",
            "console",
            "代码",
            "字体",
            "编辑器",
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
                            .h(p.s(22.0))
                            .w_full()
                            .px(p.s(10.0))
                            .mt(p.s(if idx == 0 { 0.0 } else { 4.0 }))
                            .flex()
                            .items_center()
                            .text_size(p.font(11.0))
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
                        CommandId::ZoomIn | CommandId::ZoomOut | CommandId::ResetZoom => {
                            ("icons/ui/search.svg", t.icon_default)
                        }
                        CommandId::OpenSettings => ("icons/ui/settings.svg", t.icon_default),
                    };
                    IntListRow::new(format!("pal-item-{idx}"), p)
                        .height(26)
                        .selected(selected, true)
                        .leading(p.icon(icon_path, IconSize::Sm, icon_col))
                        .label(label.clone())
                        .trailing(
                            div()
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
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
                        .leading(p.icon(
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
                        .leading(p.icon(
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
                        .leading(p.icon("icons/ui/agent.svg", IconSize::Sm, t.accent))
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

        IntModalDialog::new("search-everywhere-popup", "", p)
            .headless()
            .width(600.0)
            .top_offset(64.0)
            .flush_body()
            .dismiss_on_backdrop(true)
            .on_close(cx.listener(|this, _, _, cx| {
                this.palette_open = false;
                cx.notify();
            }))
            // 36px Scope Tab Bar + Include Remotes
            .body(
                div()
                    .h(p.s(graft_ui_shell::PANEL_HEADER_HEIGHT_PX as f32))
                    .w_full()
                    .px(p.s(12.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(graft_ui_shell::CONTROL_GAP_PX as f32))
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
                                .text_size(p.font(13.0))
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
                                this.palette_include_remotes = !this.palette_include_remotes;
                                this.palette_selected_idx = 0;
                                cx.notify();
                            })),
                    ),
            )
            // 40px Borderless Search Input Row
            .body(
                div()
                    .h(p.s(40.0))
                    .w_full()
                    .px(p.s(12.0))
                    .bg(rgb(t.island_bg))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .gap(p.s(8.0))
                    .child(
                        div().flex_1().min_w_0().child(
                            IntTextField::new("palette-search-field", p)
                                .focused(true)
                                .leading_icon("icons/ui/search.svg")
                                .clearable(
                                    !self.palette_query.is_empty(),
                                    cx.listener(|this, _, window, cx| {
                                        this.palette_query.clear();
                                        this.palette_input
                                            .update(cx, |inp, cx| inp.set_value("", window, cx));
                                        cx.notify();
                                    }),
                                )
                                .input(&self.palette_input),
                        ),
                    ),
            )
            // Grouped Results List (`max_h: 360px`)
            .body(if is_empty {
                div()
                    .h(p.s(120.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(p.font(13.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("palette.empty")),
                    )
                    .when(can_reset_scope, |el| {
                        el.child(
                            IntLink::new("btn-se-reset-scope", translate("palette.reset_scope"), p)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.palette_scope = SearchEverywhereScope::All;
                                    this.palette_selected_idx = 0;
                                    cx.notify();
                                })),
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
                    .children(list_elements)
                    .overflow_scrollbar()
                    .into_any_element()
            })
            // 28px Bottom Advertiser Hint Bar
            .body(
                div()
                    .h(p.s(28.0))
                    .w_full()
                    .px(p.s(12.0))
                    .bg(rgb(t.popup_advertiser_bg))
                    .border_t_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(p.font(11.0))
                    .text_color(rgb(t.text_muted))
                    .child(translate("palette.hint_tabs")),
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
                .min_h(p.s(32.0))
                .flex()
                .items_center()
                .gap(p.s(16.0))
                .child(
                    div()
                        .w(p.s(168.0))
                        .flex_shrink_0()
                        .text_size(p.font(13.0))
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

        type DropdownOptionItem = (
            IntDropdownOption,
            Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
        );
        let open_dd = self.settings_open_dropdown;
        let combo_box = |dd_kind: SettingsDropdown,
                         trigger_id: &'static str,
                         menu_id: &'static str,
                         selected_label: String,
                         options: Vec<DropdownOptionItem>,
                         cx: &mut Context<Self>| {
            let is_open = open_dd == Some(dd_kind);
            div()
                .relative()
                .child(
                    IntDropdown::new(trigger_id, selected_label, p)
                        .min_width(220.0)
                        .open(is_open)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.settings_open_dropdown =
                                if this.settings_open_dropdown == Some(dd_kind) {
                                    None
                                } else {
                                    Some(dd_kind)
                                };
                            cx.notify();
                        })),
                )
                .when(is_open, |el| {
                    let mut panel = IntDropdown::menu_panel(menu_id, 220.0, p)
                        .max_h(p.s(220.0))
                        .on_click(|_, _, cx| cx.stop_propagation());
                    for (opt, handler) in options {
                        panel =
                            panel.child(IntDropdown::option_row(&opt, p, move |ev, win, app| {
                                handler(ev, win, app);
                            }));
                    }
                    el.child(
                        deferred(
                            div()
                                .absolute()
                                .top(p.s(32.0))
                                .left_0()
                                .child(panel.overflow_scrollbar()),
                        )
                        .with_priority(2),
                    )
                })
                .into_any_element()
        };

        let right_body: AnyElement = match active_cat {
            SettingsCategory::Appearance => {
                let theme_label = if is_dark {
                    translate("settings.theme_dark")
                } else {
                    translate("settings.theme_light")
                };
                let theme_ctrl = combo_box(
                    SettingsDropdown::Theme,
                    "set-dd-theme",
                    "set-dd-theme-menu",
                    theme_label,
                    vec![
                        (
                            IntDropdownOption::new(
                                "set-theme-dark",
                                translate("settings.theme_dark"),
                                is_dark,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.theme_mode = IntUiMode::Dark,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                        (
                            IntDropdownOption::new(
                                "set-theme-light",
                                translate("settings.theme_light"),
                                !is_dark,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.theme_mode = IntUiMode::Light,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                    ],
                    cx,
                );
                let lang_label = if is_en {
                    "English".to_string()
                } else {
                    "简体中文".to_string()
                };
                let lang_ctrl = combo_box(
                    SettingsDropdown::Language,
                    "set-dd-language",
                    "set-dd-language-menu",
                    lang_label,
                    vec![
                        (
                            IntDropdownOption::new("set-lang-en", "English", is_en),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.locale = AppLocale::En,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                        (
                            IntDropdownOption::new("set-lang-zh", "简体中文", !is_en),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.locale = AppLocale::ZhCn,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                    ],
                    cx,
                );
                let density_label = if is_compact {
                    translate("settings.density_compact")
                } else {
                    translate("settings.density_default")
                };
                let density_ctrl = combo_box(
                    SettingsDropdown::Density,
                    "set-dd-density",
                    "set-dd-density-menu",
                    density_label,
                    vec![
                        (
                            IntDropdownOption::new(
                                "set-density-default",
                                translate("settings.density_default"),
                                !is_compact,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.compact_density = false,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                        (
                            IntDropdownOption::new(
                                "set-density-compact",
                                translate("settings.density_compact"),
                                is_compact,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.compact_density = true,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                    ],
                    cx,
                );
                let cur_zoom = draft.ui_zoom_percent;
                let zoom_ctrl = combo_box(
                    SettingsDropdown::UiZoom,
                    "set-dd-ui-zoom",
                    "set-dd-ui-zoom-menu",
                    format!("{cur_zoom}%"),
                    UI_ZOOM_PRESETS
                        .iter()
                        .map(|&pct| {
                            (
                                IntDropdownOption::new(
                                    format!("set-zoom-{pct}"),
                                    format!("{pct}%"),
                                    cur_zoom == pct,
                                ),
                                Box::new(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.settings_open_dropdown = None;
                                    this.update_settings_draft(
                                        |d| d.ui_zoom_percent = pct,
                                        Some(window),
                                        cx,
                                    );
                                }))
                                    as Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
                            )
                        })
                        .collect(),
                    cx,
                );
                let cur_ui_family = draft.ui_font_family.clone();
                let ui_family_ctrl = combo_box(
                    SettingsDropdown::UiFontFamily,
                    "set-dd-ui-family",
                    "set-dd-ui-family-menu",
                    cur_ui_family.clone(),
                    UI_FONT_FAMILY_PRESETS
                        .iter()
                        .map(|&fam| {
                            let fam_str = fam.to_string();
                            (
                                IntDropdownOption::new(
                                    format!("set-ui-family-{fam}"),
                                    fam,
                                    cur_ui_family == fam,
                                ),
                                Box::new(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.settings_open_dropdown = None;
                                    let selected = fam_str.clone();
                                    this.update_settings_draft(
                                        move |d| d.ui_font_family = selected,
                                        Some(window),
                                        cx,
                                    );
                                }))
                                    as Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
                            )
                        })
                        .collect(),
                    cx,
                );
                let cur_ui_font = draft.ui_font_size_px;
                let ui_font_ctrl = combo_box(
                    SettingsDropdown::UiFontSize,
                    "set-dd-ui-font",
                    "set-dd-ui-font-menu",
                    format!("{cur_ui_font}px"),
                    UI_FONT_SIZE_PRESETS
                        .iter()
                        .map(|&sz| {
                            (
                                IntDropdownOption::new(
                                    format!("set-ui-font-{sz}"),
                                    format!("{sz}px"),
                                    cur_ui_font == sz,
                                ),
                                Box::new(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.settings_open_dropdown = None;
                                    this.update_settings_draft(
                                        |d| d.ui_font_size_px = sz,
                                        Some(window),
                                        cx,
                                    );
                                }))
                                    as Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
                            )
                        })
                        .collect(),
                    cx,
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(p.s(12.0))
                    .child(form_row(translate("settings.theme"), theme_ctrl))
                    .child(form_row(translate("settings.language"), lang_ctrl))
                    .child(form_row(translate("settings.ui_zoom"), zoom_ctrl))
                    .child(form_row(
                        translate("settings.ui_font_family"),
                        ui_family_ctrl,
                    ))
                    .child(form_row(translate("settings.ui_font_size"), ui_font_ctrl))
                    .child(form_row(translate("settings.density"), density_ctrl))
                    .into_any_element()
            }
            SettingsCategory::Notifications => {
                let balloon_state = if draft.display_balloon_notifications {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                let system_state = if draft.enable_system_notifications {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(p.s(8.0))
                    .child(
                        div()
                            .id("set-notif-balloon-row")
                            .min_h(p.s(28.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_settings_draft(
                                    |d| {
                                        d.display_balloon_notifications =
                                            !d.display_balloon_notifications;
                                    },
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(IntCheckbox::new("set-notif-balloon", balloon_state, p))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(translate("settings.notifications_balloon")),
                            ),
                    )
                    .child(
                        div()
                            .id("set-notif-system-row")
                            .min_h(p.s(28.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_settings_draft(
                                    |d| {
                                        d.enable_system_notifications =
                                            !d.enable_system_notifications;
                                    },
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(IntCheckbox::new("set-notif-system", system_state, p))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(translate("settings.notifications_system")),
                            ),
                    )
                    .into_any_element()
            }
            SettingsCategory::Editor => {
                let cur_code_family = draft.editor_font_family.clone();
                let code_family_ctrl = combo_box(
                    SettingsDropdown::EditorFontFamily,
                    "set-dd-editor-family",
                    "set-dd-editor-family-menu",
                    cur_code_family.clone(),
                    EDITOR_FONT_FAMILY_PRESETS
                        .iter()
                        .map(|&fam| {
                            let fam_str = fam.to_string();
                            (
                                IntDropdownOption::new(
                                    format!("set-editor-family-{fam}"),
                                    fam,
                                    cur_code_family == fam,
                                ),
                                Box::new(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.settings_open_dropdown = None;
                                    let selected = fam_str.clone();
                                    this.update_settings_draft(
                                        move |d| d.editor_font_family = selected,
                                        Some(window),
                                        cx,
                                    );
                                }))
                                    as Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
                            )
                        })
                        .collect(),
                    cx,
                );
                let cur_code_font = draft.editor_font_size_px;
                let code_font_ctrl = combo_box(
                    SettingsDropdown::EditorFontSize,
                    "set-dd-editor-font",
                    "set-dd-editor-font-menu",
                    format!("{cur_code_font}px"),
                    EDITOR_FONT_SIZE_PRESETS
                        .iter()
                        .map(|&sz| {
                            (
                                IntDropdownOption::new(
                                    format!("set-editor-font-{sz}"),
                                    format!("{sz}px"),
                                    cur_code_font == sz,
                                ),
                                Box::new(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.settings_open_dropdown = None;
                                    this.update_settings_draft(
                                        |d| d.editor_font_size_px = sz,
                                        Some(window),
                                        cx,
                                    );
                                }))
                                    as Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
                            )
                        })
                        .collect(),
                    cx,
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(p.s(12.0))
                    .child(form_row(
                        translate("settings.editor_font_family"),
                        code_family_ctrl,
                    ))
                    .child(form_row(
                        translate("settings.editor_font_size"),
                        code_font_ctrl,
                    ))
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("settings.editor_font_hint")),
                    )
                    .child(
                        div()
                            .p(p.s(10.0))
                            .rounded(p.s(6.0))
                            .bg(rgb(t.panel_surface))
                            .border_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .flex_col()
                            .gap(p.s(6.0))
                            .child(
                                div()
                                    .text_size(p.font(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_secondary))
                                    .child(translate("settings.editor_font_preview")),
                            )
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.code_font(13.0))
                                    .flex()
                                    .flex_col()
                                    .gap(p.s(2.0))
                                    .child(
                                        div()
                                            .text_color(rgb(t.text_primary))
                                            .child("fn merge_branch(repo: &Repo, name: &str) -> Result<()> {"),
                                    )
                                    .child(
                                        div()
                                            .px(p.s(4.0))
                                            .bg(rgb(t.diff_del_bg))
                                            .text_color(rgb(t.text_primary))
                                            .child("-   let scale = 1.0;"),
                                    )
                                    .child(
                                        div()
                                            .px(p.s(4.0))
                                            .bg(rgb(t.diff_add_bg))
                                            .text_color(rgb(t.text_primary))
                                            .child("+   let scale = settings.ui_zoom_percent as f32 / 100.0;"),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(t.text_primary))
                                            .child("}"),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            SettingsCategory::Git => {
                let placement_label = if is_center {
                    translate("settings.placement_center")
                } else {
                    translate("settings.placement_bottom")
                };
                let placement_ctrl = combo_box(
                    SettingsDropdown::GitLogPlacement,
                    "set-dd-placement",
                    "set-dd-placement-menu",
                    placement_label,
                    vec![
                        (
                            IntDropdownOption::new(
                                "set-place-center",
                                translate("settings.placement_center"),
                                is_center,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.git_log_placement_bottom = false,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                        (
                            IntDropdownOption::new(
                                "set-place-bottom",
                                translate("settings.placement_bottom"),
                                !is_center,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.git_log_placement_bottom = true,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                    ],
                    cx,
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(form_row(
                        translate("settings.git_log_placement"),
                        placement_ctrl,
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
                    .into_any_element()
            }
            SettingsCategory::Worktrees => div()
                .flex()
                .flex_col()
                .gap(p.s(10.0))
                .child(
                    div()
                        .text_size(p.font(13.0))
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
                        .input(&self.worktree_template_input),
                )
                .child(
                    div()
                        .p(p.s(10.0))
                        .rounded(p.s(6.0))
                        .bg(rgb(t.panel_surface))
                        .border_1()
                        .border_color(rgb(t.hairline_border))
                        .flex()
                        .flex_col()
                        .gap(p.s(4.0))
                        .child(
                            div()
                                .text_size(p.font(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(t.text_secondary))
                                .child(translate("settings.worktree_preview")),
                        )
                        .child(
                            div()
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(12.0))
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
                    .gap(p.s(8.0))
                    .children(presets.into_iter().map(|(name, bin)| {
                        div()
                            .h(p.s(34.0))
                            .px(p.s(10.0))
                            .rounded(p.s(6.0))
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
                                    .gap(p.s(8.0))
                                    .child(p.icon("icons/ui/agent.svg", IconSize::Sm, t.accent))
                                    .child(
                                        div()
                                            .text_size(p.font(13.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(name),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(12.0))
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
                    .gap(p.s(2.0))
                    .child(
                        div()
                            .h(p.s(24.0))
                            .px(p.s(8.0))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(p.font(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_muted))
                            .child(translate("settings.keymap_action"))
                            .child(translate("settings.keymap_shortcut")),
                    )
                    .children(bindings.into_iter().map(|kb| {
                        let sc = shortcut_for(kb.command, platform).unwrap_or("");
                        div()
                            .h(p.s(26.0))
                            .px(p.s(8.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(kb.label),
                            )
                            .child(
                                div()
                                    .px(p.s(6.0))
                                    .py(p.s(1.0))
                                    .rounded(p.s(3.0))
                                    .bg(rgb(t.island_tab_bg))
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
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

        IntModalDialog::new("settings-dialog-card", translate("settings.title"), p)
            .title_icon(
                div()
                    .w(p.s(18.0))
                    .h(p.s(18.0))
                    .rounded(p.s(4.0))
                    .bg(rgb(t.accent))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(p.icon("icons/ui/graft-mark.svg", IconSize::Xs, t.accent_fg)),
            )
            .width(760.0)
            .height(540.0)
            .card_bg(t.island_bg)
            .header_bar(true)
            .flush_body()
            .flush_footer()
            .on_close(cx.listener(|this, _, window, cx| {
                this.cancel_settings_draft(Some(window), cx);
            }))
            .on_card_click(cx.listener(|this, _, _, cx| {
                if this.settings_open_dropdown.is_some() {
                    this.settings_open_dropdown = None;
                    cx.notify();
                }
            }))
            // Two-Column Body (`220px` sidebar + scrollable right pane)
            .body(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(p.s(220.0))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(t.island_bg))
                            .border_r_1()
                            .border_color(rgb(t.hairline_border))
                            .py(p.s(10.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(8.0))
                            .child(
                                div().px(p.s(10.0)).child(
                                    IntTextField::new("settings-search-field", p)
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
                                                this.settings_search_input.update(cx, |inp, cx| {
                                                    inp.set_value("", window, cx)
                                                });
                                                cx.notify();
                                            }),
                                        )
                                        .input(&self.settings_search_input),
                                ),
                            )
                            .child(
                                div().flex_1().min_h_0().child(
                                    div()
                                        .id("settings-left-nav-scroll")
                                        .size_full()
                                        .px(px(6.0))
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
                                                    this.settings_open_dropdown = None;
                                                    cx.notify();
                                                }))
                                        }))
                                        .overflow_scrollbar(),
                                ),
                            ),
                    )
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            div()
                                .id("settings-right-scroll")
                                .size_full()
                                .px(p.s(20.0))
                                .py(p.s(16.0))
                                .flex()
                                .flex_col()
                                .gap(p.s(16.0))
                                .child(
                                    div()
                                        .text_size(p.font(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.text_bright))
                                        .child(category_label(active_cat)),
                                )
                                .child(right_body)
                                .overflow_scrollbar(),
                        ),
                    ),
            )
            // 48px Footer (`Reset to Defaults` left, OS-specific `OK / Cancel / Apply` right)
            .footer(
                div()
                    .h(p.s(48.0))
                    .w_full()
                    .px(p.s(16.0))
                    .bg(rgb(t.island_bg))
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
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reset_settings_draft_to_defaults(window, cx);
                        })),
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

        let alert_width = match pending {
            PendingConfirm::DiscardFile { .. } => graft_ui_shell::ALERT_WIDTH_DEFAULT_PX as f32,
            PendingConfirm::ForceRemoveWorktree { .. } | PendingConfirm::ResetHard { .. } => {
                graft_ui_shell::ALERT_WIDTH_WIDE_PX as f32
            }
        };

        IntModalDialog::new(
            "destructive-confirm-dialog",
            translate("dialog.destructive_title"),
            p,
        )
        .width(alert_width)
        .on_close(cx.listener(|this, _, _, cx| {
            this.pending_confirm = None;
            cx.notify();
        }))
        .body(
            div()
                .text_size(p.font(13.0))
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
                oid: _,
                short_oid,
                summary: _,
            } => {
                let copy_hash = short_oid.clone();
                let cur_branch = self
                    .shell
                    .status
                    .active_branch
                    .clone()
                    .unwrap_or_else(|| "HEAD".to_string());
                let rebase_label = translate("context.rebase_onto_commit")
                    .replace("{branch}", &cur_branch);
                let todo_item = |id: &'static str,
                                 label: String,
                                 icon: Option<&'static str>,
                                 shortcut: Option<&'static str>,
                                 disabled: bool,
                                 cx: &mut Context<Self>| {
                    let toast_title = label.clone();
                    let mut item = IntMenuItem::action(id, label).disabled(disabled);
                    if let Some(ic) = icon {
                        item = item.with_icon(ic);
                    }
                    if let Some(sc) = shortcut {
                        item = item.with_shortcut(sc);
                    }
                    item.on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.push_toast(
                            toast_title.clone(),
                            translate("toast.todo_feature"),
                            false,
                            cx,
                        );
                    }))
                };
                vec![
                    IntMenuItem::action("ctx-commit-hash", translate("context.copy_hash"))
                        .with_icon("icons/ui/commit.svg")
                        .with_shortcut("Ctrl+Alt+Shift+C")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_hash.clone(), cx);
                        })),
                    // TODO: implement Create Patch from commit
                    todo_item(
                        "ctx-commit-create-patch",
                        translate("context.create_patch"),
                        Some("icons/ui/plus.svg"),
                        None,
                        false,
                        cx,
                    ),
                    // TODO: implement Cherry-Pick commit
                    todo_item(
                        "ctx-commit-cherry-pick",
                        translate("context.cherry_pick"),
                        Some("icons/ui/merge.svg"),
                        None,
                        false,
                        cx,
                    ),
                    IntMenuItem::Separator,
                    // TODO: implement Checkout Revision
                    todo_item(
                        "ctx-commit-checkout",
                        translate("context.checkout_revision"),
                        None,
                        None,
                        false,
                        cx,
                    ),
                    // TODO: implement Show Repository at Revision
                    todo_item(
                        "ctx-commit-show-repo",
                        translate("context.show_repo_at_revision"),
                        None,
                        None,
                        false,
                        cx,
                    ),
                    // TODO: implement Compare with Local
                    todo_item(
                        "ctx-commit-compare-local",
                        translate("context.compare_with_local"),
                        None,
                        None,
                        false,
                        cx,
                    ),
                    IntMenuItem::Separator,
                    // TODO: implement Reset Current Branch to Here (Soft/Mixed/Hard/Keep modal)
                    todo_item(
                        "ctx-commit-reset",
                        translate("context.reset_branch_here"),
                        Some("icons/ui/undo.svg"),
                        None,
                        false,
                        cx,
                    ),
                    // TODO: implement Revert Commit
                    todo_item(
                        "ctx-commit-revert",
                        translate("context.revert_commit"),
                        None,
                        None,
                        false,
                        cx,
                    ),
                    // TODO: implement Undo Commit (HEAD commit only)
                    todo_item(
                        "ctx-commit-undo",
                        translate("context.undo_commit"),
                        None,
                        None,
                        true,
                        cx,
                    ),
                    IntMenuItem::Separator,
                    // TODO: implement Edit Commit Message / Fixup / Squash / Drop / Interactive Rebase / Push All up to Here
                    todo_item(
                        "ctx-commit-edit-msg",
                        translate("context.edit_commit_message"),
                        None,
                        Some("F2"),
                        true,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-fixup",
                        translate("context.fixup"),
                        None,
                        None,
                        true,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-squash-into",
                        translate("context.squash_into"),
                        None,
                        None,
                        true,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-drop",
                        translate("context.drop_commits"),
                        None,
                        None,
                        true,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-squash",
                        translate("context.squash_commits"),
                        None,
                        None,
                        true,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-irebase",
                        translate("context.interactive_rebase"),
                        None,
                        None,
                        true,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-push-up-to",
                        translate("context.push_all_up_to_here"),
                        None,
                        None,
                        false,
                        cx,
                    ),
                    IntMenuItem::Separator,
                    // TODO: implement Rebase onto Selected Commit, New Branch from commit, New Tag on commit
                    todo_item(
                        "ctx-commit-rebase-onto",
                        rebase_label,
                        None,
                        None,
                        false,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-new-branch",
                        translate("context.new_branch"),
                        None,
                        Some("Ctrl+Alt+N"),
                        false,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-new-tag",
                        translate("context.new_tag"),
                        None,
                        None,
                        false,
                        cx,
                    ),
                    IntMenuItem::Separator,
                    // TODO: implement Go to Child / Parent Commit navigation
                    todo_item(
                        "ctx-commit-go-child",
                        translate("context.go_to_child"),
                        None,
                        Some("←"),
                        false,
                        cx,
                    ),
                    todo_item(
                        "ctx-commit-go-parent",
                        translate("context.go_to_parent"),
                        None,
                        Some("→"),
                        false,
                        cx,
                    ),
                    IntMenuItem::Separator,
                    // TODO: implement View Commit in Browser (open GitHub/GitLab remote commit URL)
                    todo_item(
                        "ctx-commit-view-browser",
                        translate("context.view_in_browser"),
                        Some("icons/ui/globe.svg"),
                        None,
                        false,
                        cx,
                    ),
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
                            this.open_working_diff_tab(diff_path.clone(), cx);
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

        let clamped_top = if items.len() > 10 {
            menu.top_px.min(180.0)
        } else {
            menu.top_px
        };
        IntContextMenu::new("graft-context-menu", p)
            .position(menu.left_px, clamped_top)
            .min_width(if items.len() > 10 { 280.0 } else { 210.0 })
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
