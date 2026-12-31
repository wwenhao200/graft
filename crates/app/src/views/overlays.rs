// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::config::{
    AppSettings, EDITOR_FONT_FAMILY_PRESETS, EDITOR_FONT_SIZE_PRESETS, ProjectOpenBehavior,
    UI_FONT_FAMILY_PRESETS, UI_FONT_SIZE_PRESETS, UI_ZOOM_PRESETS,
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
    CheckState, IconSize, IntAlertDialog, IntAlertKind, IntBadge, IntButton, IntButtonVariant,
    IntCheckbox, IntContextMenu, IntDropdown, IntDropdownOption, IntIconButton, IntLink,
    IntListRow, IntMenuItem, IntModalDialog, IntPopoverBackdrop, IntPopoverCard, IntScrollbar,
    IntTextField, IntToast, IntUiPalette, ScrollableElement,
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
        SettingsCategory::Diagnostics => translate("settings.cat.diagnostics"),
        SettingsCategory::Keymap => translate("settings.cat.keymap"),
        SettingsCategory::Updates => translate("settings.updates"),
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
            "theme",
            "dark",
            "light",
            "language",
            "locale",
            "density",
            "compact",
            "zoom",
            "scale",
            "font",
            "size",
            "open project",
            "new window",
            "this window",
            "current window",
            "window",
            "缩放",
            "字体",
            "打开项目",
            "新窗口",
            "当前窗口",
            "窗口",
        ],
        SettingsCategory::Notifications => &[
            "notification",
            "notifications",
            "balloon",
            "system",
            "toast",
            "alert",
            "popup",
            "通知",
            "系统通知",
            "气泡",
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
        SettingsCategory::Diagnostics => &[
            "diagnostics",
            "observability",
            "telemetry",
            "crash",
            "jank",
            "freeze",
            "performance",
            "logs",
            "诊断",
            "卡顿",
            "崩溃",
            "日志",
        ],
        SettingsCategory::Keymap => &["keymap", "shortcut", "hotkey", "binding", "keyboard"],
        SettingsCategory::Updates => &[
            "update", "updates", "version", "upgrade", "check", "download",
        ],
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
        let q = self.palette.query.trim();
        let scope = self.palette.scope;
        let include_remotes = self.palette.include_remotes;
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
        self.palette.open = false;
        match entry {
            PaletteEntry::Command { cmd, .. } => self.execute_palette_command(cmd, window, cx),
            PaletteEntry::Worktree { idx, .. } => {
                let _ = self.switch_worktree_index(idx, cx);
                cx.notify();
            }
            PaletteEntry::Branch { name, .. } => self.action_click_branch(name, cx),
            PaletteEntry::Agent { id, .. } => {
                self.agents.selected_id = Some(id);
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
            self.palette.open = false;
            cx.notify();
            return;
        }
        let idx = self.palette.selected_idx.min(entries.len() - 1);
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
            self.palette.selected_idx.min(entries.len() - 1)
        };
        let show_section_headers = self.palette.scope == SearchEverywhereScope::All;
        let remotes_check = if self.palette.include_remotes {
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
                        CommandId::OpenSettings | CommandId::ManageRemotes => {
                            ("icons/ui/settings.svg", t.icon_default)
                        }
                        CommandId::OpenDiagnostics => ("icons/ui/info.svg", t.accent),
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
                        .leading(p.icon("icons/ui/worktree.svg", IconSize::Sm, t.badge_worktree_fg))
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
        let can_reset_scope = self.palette.scope != SearchEverywhereScope::All;

        IntModalDialog::new("search-everywhere-popup", "", p)
            .headless()
            .width(600.0)
            .top_offset(64.0)
            .flush_body()
            .dismiss_on_backdrop(true)
            .on_close(cx.listener(|this, _, _, cx| {
                this.palette.open = false;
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
                    .child(
                        div()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(p.s(14.0))
                            .children(SearchEverywhereScope::ALL_TABS.into_iter().map(|tab| {
                                let active = self.palette.scope == tab;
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
                                        this.palette.scope = tab;
                                        this.palette.selected_idx = 0;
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
                                                .h(p.s(2.0))
                                                .rounded_t(p.s(2.0))
                                                .bg(rgb(t.accent)),
                                        )
                                    })
                            })),
                    )
                    .child(
                        IntCheckbox::new("chk-se-remotes", remotes_check, p)
                            .label(translate("palette.include_remotes"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.palette.include_remotes = !this.palette.include_remotes;
                                this.palette.selected_idx = 0;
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
                                    !self.palette.query.is_empty(),
                                    cx.listener(|this, _, window, cx| {
                                        this.palette.query.clear();
                                        this.palette
                                            .input
                                            .update(cx, |inp, cx| inp.set_value("", window, cx));
                                        cx.notify();
                                    }),
                                )
                                .input(&self.palette.input),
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
                    .gap(p.s(6.0))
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
                                    this.palette.scope = SearchEverywhereScope::All;
                                    this.palette.selected_idx = 0;
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element()
            } else {
                div()
                    .id("palette-list-scroll")
                    .max_h(p.s(360.0))
                    .p(p.s(6.0))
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
        let draft: &AppSettings = self
            .settings_overlay
            .draft
            .as_ref()
            .unwrap_or(&self.settings);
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
        let gpg_sign_check = if draft.commit_gpg_sign {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let check_todo_state = if draft.commit_check_todo {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let check_line_len_state = if draft.commit_check_line_length {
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
            .filter(|&cat| category_matches_query(cat, &self.settings_overlay.search_query))
            .collect();
        let active_cat = if visible_categories.contains(&self.settings_overlay.category) {
            self.settings_overlay.category
        } else {
            visible_categories
                .first()
                .copied()
                .unwrap_or(SettingsCategory::Appearance)
        };

        // Official Int UI `04-spacing.json` & `comp-dialog.json`:
        // - Labelled input/dropdown row: 40px height (28px control + 6px top/bottom inset), 0px extra gap between related rows.
        // - Group header (`comp-group-header.json`): 28px height, 13px/16px Medium text + 1px hairline separator.
        let form_row = |label: String, control: AnyElement| {
            div()
                .w_full()
                .h(p.s(40.0))
                .flex()
                .items_center()
                .gap(p.s(12.0))
                .child(
                    div()
                        .w(p.s(132.0))
                        .flex_shrink_0()
                        .text_size(p.font(13.0))
                        .line_height(p.line_height(16.0))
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
        let group_header = |title: String| {
            div()
                .w_full()
                .h(p.s(28.0))
                .flex()
                .items_center()
                .gap(p.s(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(p.font(13.0))
                        .line_height(p.line_height(16.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_primary))
                        .child(title),
                )
                .child(div().flex_1().h(px(1.0)).bg(rgb(t.hairline_border)))
        };

        type DropdownOptionItem = (
            IntDropdownOption,
            Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
        );
        let open_dd = self.settings_overlay.open_dropdown;
        let combo_box = |dd_kind: SettingsDropdown,
                         trigger_id: &'static str,
                         menu_id: &'static str,
                         selected_label: String,
                         options: Vec<DropdownOptionItem>,
                         cx: &mut Context<Self>| {
            let is_open = open_dd == Some(dd_kind);
            IntDropdown::anchored_popover(
                IntDropdown::new(trigger_id, selected_label, p)
                    .min_width(220.0)
                    .open(is_open)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.settings_overlay.open_dropdown =
                            if this.settings_overlay.open_dropdown == Some(dd_kind) {
                                None
                            } else {
                                Some(dd_kind)
                            };
                        cx.notify();
                    })),
                is_open,
                false,
                32.0,
                2,
                p,
                || {
                    let mut list = div()
                        .id(SharedString::from(format!("{menu_id}-scroll")))
                        .w_full()
                        .max_h(p.s(260.0))
                        .flex()
                        .flex_col()
                        .gap(p.s(2.0));
                    for (opt, handler) in options {
                        list = list.child(IntDropdown::option_row(&opt, p, move |ev, win, app| {
                            handler(ev, win, app);
                        }));
                    }
                    IntDropdown::menu_panel(menu_id, 220.0, p)
                        .child(list.overflow_scrollbar())
                        .into_any_element()
                },
            )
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
                                this.settings_overlay.open_dropdown = None;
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
                                this.settings_overlay.open_dropdown = None;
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
                                this.settings_overlay.open_dropdown = None;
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
                                this.settings_overlay.open_dropdown = None;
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
                                this.settings_overlay.open_dropdown = None;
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
                                this.settings_overlay.open_dropdown = None;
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
                                    this.settings_overlay.open_dropdown = None;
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
                                    this.settings_overlay.open_dropdown = None;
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
                                    this.settings_overlay.open_dropdown = None;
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
                let cur_open_in = draft.open_project_in;
                let open_project_label = match cur_open_in {
                    ProjectOpenBehavior::Ask => translate("settings.open_project_ask"),
                    ProjectOpenBehavior::NewWindow => translate("settings.open_project_new_window"),
                    ProjectOpenBehavior::ThisWindow => {
                        translate("settings.open_project_this_window")
                    }
                };
                let open_project_ctrl = combo_box(
                    SettingsDropdown::OpenProjectIn,
                    "set-dd-open-project-in",
                    "set-dd-open-project-in-menu",
                    open_project_label,
                    vec![
                        (
                            IntDropdownOption::new(
                                "set-open-project-ask",
                                translate("settings.open_project_ask"),
                                cur_open_in == ProjectOpenBehavior::Ask,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_overlay.open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.open_project_in = ProjectOpenBehavior::Ask,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                        (
                            IntDropdownOption::new(
                                "set-open-project-new",
                                translate("settings.open_project_new_window"),
                                cur_open_in == ProjectOpenBehavior::NewWindow,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_overlay.open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.open_project_in = ProjectOpenBehavior::NewWindow,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                        (
                            IntDropdownOption::new(
                                "set-open-project-this",
                                translate("settings.open_project_this_window"),
                                cur_open_in == ProjectOpenBehavior::ThisWindow,
                            ),
                            Box::new(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.settings_overlay.open_dropdown = None;
                                this.update_settings_draft(
                                    |d| d.open_project_in = ProjectOpenBehavior::ThisWindow,
                                    Some(window),
                                    cx,
                                );
                            })),
                        ),
                    ],
                    cx,
                );
                let confirm_exit_state = if draft.confirm_before_exit {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(form_row(translate("settings.theme"), theme_ctrl))
                            .child(form_row(translate("settings.language"), lang_ctrl))
                            .child(form_row(translate("settings.ui_zoom"), zoom_ctrl))
                            .child(form_row(
                                translate("settings.ui_font_family"),
                                ui_family_ctrl,
                            ))
                            .child(form_row(translate("settings.ui_font_size"), ui_font_ctrl))
                            .child(form_row(translate("settings.density"), density_ctrl)),
                    )
                    .child(
                        div()
                            .pt(p.s(graft_ui_shell::FORM_GROUP_GAP_PX as f32))
                            .flex()
                            .flex_col()
                            .child(group_header(translate("settings.group_system")))
                            .child(form_row(
                                translate("settings.open_project_in"),
                                open_project_ctrl,
                            ))
                            .child(
                                div()
                                    .id("set-confirm-before-exit-row")
                                    .h(p.s(32.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.update_settings_draft(
                                            |d| {
                                                d.confirm_before_exit = !d.confirm_before_exit;
                                            },
                                            Some(window),
                                            cx,
                                        );
                                    }))
                                    .child(IntCheckbox::new(
                                        "set-confirm-before-exit",
                                        confirm_exit_state,
                                        p,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(p.font(13.0))
                                            .line_height(p.line_height(16.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(translate("settings.confirm_before_exit")),
                                    ),
                            ),
                    )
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
                    .child(
                        div()
                            .id("set-notif-balloon-row")
                            .h(p.s(32.0))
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
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(t.text_primary))
                                    .whitespace_nowrap()
                                    .child(translate("settings.notifications_balloon")),
                            ),
                    )
                    .child(
                        div()
                            .id("set-notif-system-row")
                            .h(p.s(32.0))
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
                                    .line_height(p.line_height(16.0))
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
                                    this.settings_overlay.open_dropdown = None;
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
                                    this.settings_overlay.open_dropdown = None;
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
                            .pt(p.s(4.0))
                            .pb(p.s(12.0))
                            .text_size(p.font(12.0))
                            .line_height(p.line_height(16.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("settings.editor_font_hint")),
                    )
                    .child(
                        div()
                            .p(p.s(12.0))
                            .rounded(p.s(6.0))
                            .bg(rgb(t.island_bg))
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
                                this.settings_overlay.open_dropdown = None;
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
                                this.settings_overlay.open_dropdown = None;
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
                    .child(form_row(
                        translate("settings.git_log_placement"),
                        placement_ctrl,
                    ))
                    .child(
                        div()
                            .id("set-auto-refresh-row")
                            .h(p.s(32.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_settings_draft(
                                    |d| d.auto_refresh = !d.auto_refresh,
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(IntCheckbox::new("set-auto-refresh", auto_check, p))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(translate("settings.auto_refresh")),
                            ),
                    )
                    .child(
                        div()
                            .id("set-changes-tree-row")
                            .h(p.s(32.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_changes_tree_view(cx);
                            }))
                            .child(IntCheckbox::new("set-changes-tree", tree_check, p))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(translate("changes.group_by_dir")),
                            ),
                    )
                    .child(
                        div()
                            .pt(p.s(graft_ui_shell::FORM_GROUP_GAP_PX as f32))
                            .flex()
                            .flex_col()
                            .child(group_header(translate("settings.group_commit")))
                            .child(
                                div()
                                    .id("set-commit-gpg-sign-row")
                                    .h(p.s(32.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.update_settings_draft(
                                            |d| d.commit_gpg_sign = !d.commit_gpg_sign,
                                            Some(window),
                                            cx,
                                        );
                                    }))
                                    .child(IntCheckbox::new(
                                        "set-commit-gpg-sign",
                                        gpg_sign_check,
                                        p,
                                    ))
                                    .child(
                                        div()
                                            .text_size(p.font(13.0))
                                            .line_height(p.line_height(16.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(translate("changes.commit_gpg_sign")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("set-commit-check-todo-row")
                                    .h(p.s(32.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.update_settings_draft(
                                            |d| d.commit_check_todo = !d.commit_check_todo,
                                            Some(window),
                                            cx,
                                        );
                                    }))
                                    .child(IntCheckbox::new(
                                        "set-commit-check-todo",
                                        check_todo_state,
                                        p,
                                    ))
                                    .child(
                                        div()
                                            .text_size(p.font(13.0))
                                            .line_height(p.line_height(16.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(translate("changes.opt_check_todo")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("set-commit-check-line-len-row")
                                    .h(p.s(32.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.update_settings_draft(
                                            |d| {
                                                d.commit_check_line_length =
                                                    !d.commit_check_line_length
                                            },
                                            Some(window),
                                            cx,
                                        );
                                    }))
                                    .child(IntCheckbox::new(
                                        "set-commit-check-line-len",
                                        check_line_len_state,
                                        p,
                                    ))
                                    .child(
                                        div()
                                            .text_size(p.font(13.0))
                                            .line_height(p.line_height(16.0))
                                            .text_color(rgb(t.text_primary))
                                            .child(translate("changes.opt_check_line_length")),
                                    ),
                            ),
                    )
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
                        .bg_color(t.combo_bg)
                        .focused(
                            self.worktree_inputs
                                .template_input
                                .focus_handle(cx)
                                .is_focused(window),
                        )
                        .input(&self.worktree_inputs.template_input),
                )
                .child(
                    div()
                        .p(p.s(12.0))
                        .rounded(p.s(6.0))
                        .bg(rgb(t.island_bg))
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
            SettingsCategory::Diagnostics => {
                let local_enabled = draft.telemetry.local_diagnostics_enabled;
                let remote_enabled = draft.telemetry.remote_upload_enabled;
                let local_state = if local_enabled {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                let indicator_state = if draft.telemetry.show_health_indicator {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                let remote_state = if remote_enabled {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                let crashes_state = if draft.telemetry.upload_crashes {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                let perf_state = if draft.telemetry.upload_performance {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("set-diag-local-row")
                            .h(p.s(32.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_settings_draft(
                                    |d| {
                                        d.telemetry.local_diagnostics_enabled =
                                            !d.telemetry.local_diagnostics_enabled;
                                    },
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(IntCheckbox::new("set-diag-local", local_state, p))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(translate("settings.diagnostics.local_enabled")),
                            ),
                    )
                    .child(
                        div()
                            .id("set-diag-indicator-row")
                            .pl(p.s(graft_ui_shell::FORM_INDENT_PX as f32))
                            .h(p.s(32.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .when(local_enabled, |el| el.cursor_pointer())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !local_enabled {
                                    return;
                                }
                                this.update_settings_draft(
                                    |d| {
                                        d.telemetry.show_health_indicator =
                                            !d.telemetry.show_health_indicator;
                                    },
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(
                                IntCheckbox::new("set-diag-indicator", indicator_state, p)
                                    .disabled(!local_enabled),
                            )
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(if local_enabled {
                                        t.text_primary
                                    } else {
                                        t.disabled_fg
                                    }))
                                    .child(translate("settings.diagnostics.health_indicator")),
                            ),
                    )
                    .child(
                        div()
                            .pt(p.s(graft_ui_shell::FORM_GROUP_GAP_PX as f32))
                            .child(group_header(translate(
                                "settings.diagnostics.remote_section",
                            ))),
                    )
                    .child(
                        div()
                            .id("set-diag-remote-row")
                            .h(p.s(32.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_settings_draft(
                                    |d| {
                                        d.telemetry.remote_upload_enabled =
                                            !d.telemetry.remote_upload_enabled;
                                    },
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(IntCheckbox::new("set-diag-remote", remote_state, p))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(translate("settings.diagnostics.remote_enabled")),
                            ),
                    )
                    .child(
                        div()
                            .id("set-diag-crashes-row")
                            .pl(p.s(graft_ui_shell::FORM_INDENT_PX as f32))
                            .h(p.s(32.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .when(remote_enabled, |el| el.cursor_pointer())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !remote_enabled {
                                    return;
                                }
                                this.update_settings_draft(
                                    |d| d.telemetry.upload_crashes = !d.telemetry.upload_crashes,
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(
                                IntCheckbox::new("set-diag-crashes", crashes_state, p)
                                    .disabled(!remote_enabled),
                            )
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(if remote_enabled {
                                        t.text_primary
                                    } else {
                                        t.disabled_fg
                                    }))
                                    .child(translate("settings.diagnostics.upload_crashes")),
                            ),
                    )
                    .child(
                        div()
                            .id("set-diag-perf-row")
                            .pl(p.s(graft_ui_shell::FORM_INDENT_PX as f32))
                            .h(p.s(32.0))
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .when(remote_enabled, |el| el.cursor_pointer())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !remote_enabled {
                                    return;
                                }
                                this.update_settings_draft(
                                    |d| {
                                        d.telemetry.upload_performance =
                                            !d.telemetry.upload_performance;
                                    },
                                    Some(window),
                                    cx,
                                );
                            }))
                            .child(
                                IntCheckbox::new("set-diag-perf", perf_state, p)
                                    .disabled(!remote_enabled),
                            )
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(16.0))
                                    .text_color(rgb(if remote_enabled {
                                        t.text_primary
                                    } else {
                                        t.disabled_fg
                                    }))
                                    .child(translate("settings.diagnostics.upload_perf")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .pt(p.s(4.0))
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("settings.diagnostics.privacy_note")),
                    )
                    .child(
                        div().pt(p.s(6.0)).flex().items_center().child(
                            IntButton::new(
                                "set-open-diag-btn",
                                translate("settings.diagnostics.open_monitor"),
                                p,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_diagnostics(cx);
                            })),
                        ),
                    )
                    .into_any_element()
            }
            SettingsCategory::Keymap => {
                let platform = Self::current_platform();
                let kq = self.settings_overlay.search_query.trim();
                let bindings: Vec<_> = filter_commands("")
                    .into_iter()
                    .filter(|kb| {
                        let Some(sc) =
                            shortcut_for(kb.command, platform).filter(|sc| !sc.is_empty())
                        else {
                            return false;
                        };
                        kq.is_empty()
                            || speed_search_matches(kq, kb.label)
                            || speed_search_matches(kq, sc)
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
            SettingsCategory::Updates => {
                let auto_update_check = if draft.auto_check_updates {
                    CheckState::Checked
                } else {
                    CheckState::Unchecked
                };
                #[derive(Clone, Copy, PartialEq, Eq)]
                enum UpdaterButtonAction {
                    Check,
                    Download,
                    Open,
                    Disabled,
                }
                let (update_btn_label, update_status_text, update_action) = match &self.update_state
                {
                    crate::workbench::AppUpdateState::Idle => (
                        translate("updater.check_now"),
                        None,
                        UpdaterButtonAction::Check,
                    ),
                    crate::workbench::AppUpdateState::Checking => (
                        translate("updater.checking"),
                        Some(translate("updater.checking")),
                        UpdaterButtonAction::Disabled,
                    ),
                    crate::workbench::AppUpdateState::UpToDate => (
                        translate("updater.check_now"),
                        Some(translate("updater.up_to_date")),
                        UpdaterButtonAction::Check,
                    ),
                    crate::workbench::AppUpdateState::ManagedByPackageManager => (
                        translate("updater.check_now"),
                        Some(translate("updater.managed_by_pm")),
                        UpdaterButtonAction::Disabled,
                    ),
                    crate::workbench::AppUpdateState::Available { version, .. } => (
                        translate("updater.download_btn").replace("{version}", version),
                        Some(format!("v{version}")),
                        UpdaterButtonAction::Download,
                    ),
                    crate::workbench::AppUpdateState::Downloading { version } => (
                        translate("updater.pill_downloading").replace("{version}", version),
                        None,
                        UpdaterButtonAction::Disabled,
                    ),
                    crate::workbench::AppUpdateState::Downloaded { version, .. } => (
                        if cfg!(target_os = "windows") {
                            translate("updater.restart_update_btn")
                        } else {
                            translate("updater.open_file_btn")
                        },
                        Some(format!("v{version}")),
                        UpdaterButtonAction::Open,
                    ),
                    crate::workbench::AppUpdateState::Failed(err) => (
                        translate("updater.check_now"),
                        Some(err.clone()),
                        UpdaterButtonAction::Check,
                    ),
                };
                let is_primary_update_btn = update_action == UpdaterButtonAction::Download
                    || (cfg!(target_os = "windows") && update_action == UpdaterButtonAction::Open);
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(p.s(12.0))
                    .child(
                        IntCheckbox::new("set-auto-check-updates", auto_update_check, p)
                            .label(translate("settings.auto_check_updates"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.update_settings_draft(
                                    |d| d.auto_check_updates = !d.auto_check_updates,
                                    None,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(10.0))
                            .child(
                                IntButton::new("set-updater-action-btn", update_btn_label, p)
                                    .variant(if is_primary_update_btn {
                                        IntButtonVariant::Primary
                                    } else {
                                        IntButtonVariant::Secondary
                                    })
                                    .disabled(update_action == UpdaterButtonAction::Disabled)
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| match update_action {
                                            UpdaterButtonAction::Check => {
                                                this.check_for_updates(false, cx)
                                            }
                                            UpdaterButtonAction::Download => {
                                                this.download_available_update(cx)
                                            }
                                            UpdaterButtonAction::Open => {
                                                this.open_downloaded_update(cx)
                                            }
                                            UpdaterButtonAction::Disabled => {}
                                        },
                                    )),
                            )
                            .when_some(update_status_text, |el, msg| {
                                el.child(
                                    div()
                                        .min_w_0()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_muted))
                                        .truncate()
                                        .child(msg),
                                )
                            }),
                    )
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
            .native_window()
            .width(800.0)
            .height(560.0)
            .card_bg(t.panel_surface)
            .header_bar(true)
            .flush_body()
            .flush_footer()
            .on_close(cx.listener(|this, _, window, cx| {
                this.cancel_settings_draft(Some(window), cx);
            }))
            .on_card_click(cx.listener(|this, _, _, cx| {
                if this.settings_overlay.open_dropdown.is_some() {
                    this.settings_overlay.open_dropdown = None;
                    cx.notify();
                }
            }))
            // Official `int-ui-spec/comp-dialog.json` Two-Column Settings Layout:
            // unified `t.panel_surface` (`#2B2D30` Dark / `#F7F8FA` Light) across title bar,
            // sidebar, content pane, and footer separated by 1px `t.hairline_border`.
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
                            .bg(rgb(t.panel_surface))
                            .border_r_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(p.s(40.0))
                                    .px(p.s(12.0))
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .child(
                                        IntTextField::new("settings-search-field", p)
                                            .compact()
                                            .bg_color(t.combo_bg)
                                            .focused(
                                                self.settings_overlay
                                                    .search_input
                                                    .focus_handle(cx)
                                                    .is_focused(window),
                                            )
                                            .leading_icon("icons/ui/search.svg")
                                            .clearable(
                                                !self.settings_overlay.search_query.is_empty(),
                                                cx.listener(|this, _, window, cx| {
                                                    this.settings_overlay.search_query.clear();
                                                    this.settings_overlay
                                                        .search_input
                                                        .update(cx, |inp, cx| {
                                                            inp.set_value("", window, cx)
                                                        });
                                                    cx.notify();
                                                }),
                                            )
                                            .input(&self.settings_overlay.search_input),
                                    ),
                            )
                            .child(
                                div().flex_1().min_h_0().child(
                                    div()
                                        .id("settings-left-nav-scroll")
                                        .size_full()
                                        .px(p.s(12.0))
                                        .py(p.s(8.0))
                                        .flex()
                                        .flex_col()
                                        .children(visible_categories.into_iter().map(|cat| {
                                            let selected = cat == active_cat;
                                            IntListRow::new(format!("set-cat-{cat:?}"), p)
                                                .height(graft_ui_shell::ROW_HEIGHT_DEFAULT_PX)
                                                .selected(selected, true)
                                                .label(category_label(cat))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.settings_overlay.category = cat;
                                                    this.settings_overlay.open_dropdown = None;
                                                    cx.notify();
                                                }))
                                        }))
                                        .overflow_scrollbar(),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(rgb(t.panel_surface))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .pt(p.s(8.0))
                                    .px(p.s(graft_ui_shell::DIALOG_PADDING_X_PX as f32))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .h(p.s(28.0))
                                            .flex()
                                            .items_center()
                                            .text_size(p.font(13.0))
                                            .line_height(p.line_height(16.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text_primary))
                                            .child(category_label(active_cat)),
                                    ),
                            )
                            .child(
                                div().flex_1().min_h_0().child(
                                    div()
                                        .id("settings-right-scroll")
                                        .size_full()
                                        .px(p.s(graft_ui_shell::DIALOG_PADDING_X_PX as f32))
                                        .pt(p.s(8.0))
                                        .pb(p.s(graft_ui_shell::DIALOG_PADDING_Y_PX as f32))
                                        .flex()
                                        .flex_col()
                                        .child(right_body)
                                        .overflow_y_scrollbar(),
                                ),
                            ),
                    ),
            )
            // 56px Dialog Footer per `int-ui-spec/comp-dialog.json` (`Reset to Defaults` left, OS-specific `OK / Cancel / Apply` right)
            .footer(
                div()
                    .h(p.s(graft_ui_shell::DIALOG_FOOTER_HEIGHT_PX as f32))
                    .w_full()
                    .px(p.s(graft_ui_shell::DIALOG_PADDING_X_PX as f32))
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
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reset_settings_draft_to_defaults(window, cx);
                        })),
                    )
                    .child(if cfg!(target_os = "macos") {
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(graft_ui_shell::BUTTON_GROUP_GAP_PX as f32))
                            .child(btn_cancel)
                            .child(btn_apply)
                            .child(btn_ok)
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(graft_ui_shell::BUTTON_GROUP_GAP_PX as f32))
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
        let Some(pending) = self.modals.pending_confirm.as_ref() else {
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
            PendingConfirm::DiscardFiles { targets } => {
                let mut reverted = 0usize;
                let mut unstaged = 0usize;
                let mut deleted = 0usize;
                for tgt in targets {
                    match tgt.kind {
                        graft_git_core::ops::RollbackKind::TrackedToHead
                        | graft_git_core::ops::RollbackKind::RevertRename => reverted += 1,
                        graft_git_core::ops::RollbackKind::UnstageAdded => unstaged += 1,
                        graft_git_core::ops::RollbackKind::DeleteUntracked => deleted += 1,
                    }
                }
                let mut lines = Vec::new();
                if reverted > 0 {
                    lines.push(
                        translate("changes.rollback_summary_revert")
                            .replace("{count}", &reverted.to_string()),
                    );
                }
                if unstaged > 0 {
                    lines.push(
                        translate("changes.rollback_summary_unstage")
                            .replace("{count}", &unstaged.to_string()),
                    );
                }
                if deleted > 0 {
                    lines.push(
                        translate("changes.rollback_summary_delete")
                            .replace("{count}", &deleted.to_string()),
                    );
                }
                (lines.join("\n"), translate("changes.rollback"))
            }
            PendingConfirm::CommitCheckWarnings { warnings, .. } => {
                (warnings.join("\n\n"), translate("changes.commit_anyway"))
            }
            PendingConfirm::ResetHard { target_ref } => (
                format!(
                    "{} '{target_ref}'? {}",
                    translate("confirm.reset_hard"),
                    translate("confirm.reset_hard_warn")
                ),
                translate("reflog.reset_hard"),
            ),
            PendingConfirm::DropCommit { oid } => (
                translate("confirm.drop_commit")
                    .replace("{oid}", &oid.chars().take(7).collect::<String>()),
                translate("context.drop_commits"),
            ),
            PendingConfirm::DropCommits { oids } => (
                translate("confirm.drop_commits").replace("{count}", &oids.len().to_string()),
                translate("context.drop_selected").replace("{count}", &oids.len().to_string()),
            ),
            PendingConfirm::DeleteBranch { name } => (
                translate("confirm.delete_branch").replace("{name}", name),
                translate("context.delete_branch"),
            ),
            PendingConfirm::DeleteRemoteBranch { full_name, .. } => (
                translate("confirm.delete_remote_branch").replace("{name}", full_name),
                translate("context.delete_remote_branch"),
            ),
            PendingConfirm::DeleteTag { name } => (
                translate("confirm.delete_tag").replace("{name}", name),
                translate("context.delete_tag"),
            ),
            PendingConfirm::CloseDirtyFileTab { rel_path } => (
                format!("{} '{rel_path}'?", translate("confirm.close_dirty_tab")),
                translate("confirm.discard_and_close"),
            ),
            PendingConfirm::DeleteProjectEntry { rel_path, .. } => (
                format!(
                    "{} '{rel_path}'?",
                    translate("confirm.delete_project_entry")
                ),
                translate("context.delete"),
            ),
            PendingConfirm::ApplyPatchFile { path, files } => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let preview = if files.is_empty() {
                    String::new()
                } else {
                    let shown: Vec<&str> = files.iter().take(4).map(String::as_str).collect();
                    let more = if files.len() > 4 {
                        format!(" (+{})", files.len() - 4)
                    } else {
                        String::new()
                    };
                    format!("\n{}{more}", shown.join(", "))
                };
                (
                    format!(
                        "{}{preview}",
                        translate("dnd.apply_patch_summary")
                            .replace("{name}", &name)
                            .replace("{count}", &files.len().to_string())
                    ),
                    translate("dnd.apply_patch_confirm"),
                )
            }
        };

        let is_apply_patch = matches!(pending, PendingConfirm::ApplyPatchFile { .. });
        let is_commit_check = matches!(pending, PendingConfirm::CommitCheckWarnings { .. });
        let is_rollback_multi = matches!(pending, PendingConfirm::DiscardFiles { .. });
        let (is_wide, alert_kind) = match pending {
            PendingConfirm::DiscardFile { .. }
            | PendingConfirm::DeleteBranch { .. }
            | PendingConfirm::DeleteRemoteBranch { .. }
            | PendingConfirm::DeleteTag { .. }
            | PendingConfirm::CloseDirtyFileTab { .. }
            | PendingConfirm::DeleteProjectEntry { .. } => (false, IntAlertKind::Warning),
            PendingConfirm::DiscardFiles { .. }
            | PendingConfirm::CommitCheckWarnings { .. }
            | PendingConfirm::ForceRemoveWorktree { .. } => (true, IntAlertKind::Warning),
            PendingConfirm::ResetHard { .. }
            | PendingConfirm::DropCommit { .. }
            | PendingConfirm::DropCommits { .. } => (true, IntAlertKind::Error),
            PendingConfirm::ApplyPatchFile { .. } => (true, IntAlertKind::Info),
        };

        let dialog_title = if is_apply_patch {
            translate("dnd.apply_patch_title")
        } else if is_commit_check {
            translate("changes.commit_checks_title")
        } else if is_rollback_multi {
            translate("changes.rollback_confirm_title")
        } else {
            translate("dialog.destructive_title")
        };
        let cancel_label = if is_commit_check {
            translate("changes.review_changes")
        } else {
            translate("dialog.cancel")
        };

        IntAlertDialog::new("destructive-confirm-dialog", dialog_title, summary, p)
            .kind(alert_kind)
            .wide(is_wide)
            .on_cancel(cx.listener(|this, _, _, cx| {
                this.modals.pending_confirm = None;
                cx.notify();
            }))
            .secondary_action(
                IntButton::new("btn-confirm-cancel", cancel_label, p)
                    .variant(IntButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.modals.pending_confirm = None;
                        cx.notify();
                    })),
            )
            .primary_action(
                IntButton::new("btn-confirm-danger", confirm_label, p)
                    .variant(if is_apply_patch {
                        IntButtonVariant::Primary
                    } else {
                        IntButtonVariant::Danger
                    })
                    .focused(true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_confirm_pending(cx);
                    })),
            )
            .into_any_element()
    }

    /// IntelliJ IDEA-style "Open Project" dialog asking whether to open in This Window
    /// or New Window, with a persistent "Don't ask again" checkbox.
    pub(crate) fn render_open_project_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(modal) = self.modals.pending_open_project.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let repo_name = modal
            .repo_root
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| modal.repo_root.display().to_string());
        let repo_path_str = modal.repo_root.display().to_string();
        let message = translate("open_project_modal.message").replace("{name}", &repo_name);
        let dont_ask_state = if modal.dont_ask_again {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };

        IntAlertDialog::new(
            "open-project-dialog",
            translate("open_project_modal.title"),
            message,
            p,
        )
        .kind(IntAlertKind::Question)
        .wide(true)
        .on_cancel(cx.listener(|this, _, _, cx| {
            this.modals.pending_open_project = None;
            cx.notify();
        }))
        .body_extra(
            div()
                .w_full()
                .font_family(p.mono_font.clone())
                .text_size(p.font(11.0))
                .text_color(rgb(t.text_muted))
                .truncate()
                .child(repo_path_str),
        )
        .checkbox(
            div()
                .id("open-project-dont-ask-row")
                .pt(p.s(4.0))
                .pb(p.s(2.0))
                .flex()
                .items_center()
                .gap(p.s(8.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(m) = this.modals.pending_open_project.as_mut() {
                        m.dont_ask_again = !m.dont_ask_again;
                        cx.notify();
                    }
                }))
                .child(IntCheckbox::new(
                    "chk-open-project-dont-ask",
                    dont_ask_state,
                    p,
                ))
                .child(
                    div()
                        .text_size(p.font(13.0))
                        .line_height(p.line_height(16.0))
                        .text_color(rgb(t.text_primary))
                        .child(translate("open_project_modal.dont_ask")),
                ),
        )
        .primary_action(
            IntButton::new(
                "btn-open-project-this-window",
                translate("open_project_modal.this_window"),
                p,
            )
            .variant(IntButtonVariant::Primary)
            .focused(true)
            .on_click(cx.listener(|this, _, _, cx| {
                this.action_confirm_open_project(false, cx);
            })),
        )
        .extra_action(
            IntButton::new(
                "btn-open-project-new-window",
                translate("open_project_modal.new_window"),
                p,
            )
            .variant(IntButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, _, cx| {
                this.action_confirm_open_project(true, cx);
            })),
        )
        .secondary_action(
            IntButton::new("btn-open-project-cancel", translate("dialog.cancel"), p)
                .variant(IntButtonVariant::Secondary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modals.pending_open_project = None;
                    cx.notify();
                })),
        )
        .into_any_element()
    }

    /// IntelliJ IDEA-style headless Alert Dialog (`int-ui-spec/comp-alert.json`) shown when
    /// closing the last open project window.
    pub(crate) fn render_confirm_exit_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(modal) = self.modals.pending_confirm_exit else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let dont_ask_state = if modal.dont_ask_again {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };

        IntAlertDialog::new(
            "confirm-exit-dialog",
            translate("confirm_exit_modal.title"),
            translate("confirm_exit_modal.message"),
            p,
        )
        .kind(IntAlertKind::Question)
        .on_cancel(cx.listener(|this, _, _, cx| {
            this.modals.pending_confirm_exit = None;
            cx.notify();
        }))
        .checkbox(
            div()
                .id("confirm-exit-dont-ask-row")
                .pt(p.s(4.0))
                .pb(p.s(2.0))
                .flex()
                .items_center()
                .gap(p.s(8.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(m) = this.modals.pending_confirm_exit.as_mut() {
                        m.dont_ask_again = !m.dont_ask_again;
                        cx.notify();
                    }
                }))
                .child(IntCheckbox::new(
                    "chk-confirm-exit-dont-ask",
                    dont_ask_state,
                    p,
                ))
                .child(
                    div()
                        .text_size(p.font(13.0))
                        .line_height(p.line_height(16.0))
                        .text_color(rgb(t.text_primary))
                        .child(translate("confirm_exit_modal.dont_ask")),
                ),
        )
        .primary_action(
            IntButton::new(
                "btn-confirm-exit-ok",
                translate("confirm_exit_modal.exit"),
                p,
            )
            .variant(IntButtonVariant::Primary)
            .focused(true)
            .on_click(cx.listener(|this, _, window, cx| {
                this.action_confirm_exit(window, cx);
            })),
        )
        .secondary_action(
            IntButton::new("btn-confirm-exit-cancel", translate("dialog.cancel"), p)
                .variant(IntButtonVariant::Secondary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modals.pending_confirm_exit = None;
                    cx.notify();
                })),
        )
        .into_any_element()
    }

    /// Top warning banner when a Merge / Rebase / Cherry-Pick / Revert is in progress.
    pub(crate) fn render_repo_operation_banner(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(op) = self.repo_data.op_state else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let msg = match op {
            graft_git_core::ops::RepoOperationState::Merge => translate("op_banner.merge"),
            graft_git_core::ops::RepoOperationState::Rebase => translate("op_banner.rebase"),
            graft_git_core::ops::RepoOperationState::CherryPick => {
                translate("op_banner.cherry_pick")
            }
            graft_git_core::ops::RepoOperationState::Revert => translate("op_banner.revert"),
        };
        let can_skip = !matches!(op, graft_git_core::ops::RepoOperationState::Merge);
        div()
            .id("repo-operation-banner")
            .w_full()
            .h(p.s(32.0))
            .px(p.s(12.0))
            .bg(rgb(t.selected_inactive))
            .border_b_1()
            .border_color(rgb(t.warning))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(8.0))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(8.0))
                    .min_w_0()
                    .child(p.icon("icons/ui/warning.svg", IconSize::Sm, t.warning))
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text_bright))
                            .truncate()
                            .child(msg),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .flex_shrink_0()
                    .child(
                        IntButton::new("btn-op-continue", translate("op_banner.continue"), p)
                            .variant(IntButtonVariant::Primary)
                            .compact()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_continue_repo_op(op, cx);
                            })),
                    )
                    .when(can_skip, |el| {
                        el.child(
                            IntButton::new("btn-op-skip", translate("op_banner.skip"), p)
                                .variant(IntButtonVariant::Secondary)
                                .compact()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_skip_repo_op(op, cx);
                                })),
                        )
                    })
                    .child(
                        IntButton::new("btn-op-abort", translate("op_banner.abort"), p)
                            .variant(IntButtonVariant::Danger)
                            .compact()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.action_abort_repo_op(op, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// IntelliJ-style 4-mode Git Reset modal (`Soft` / `Mixed` / `Hard` / `Keep`).
    pub(crate) fn render_reset_mode_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(modal) = self.modals.pending_reset.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let selected_mode = modal.mode;
        let short_ref: String = modal.target_ref.chars().take(7).collect();
        let target_ref_exec = modal.target_ref.clone();
        let options = [
            (
                graft_git_core::ops::ResetMode::Soft,
                "Soft (--soft)",
                translate("reset_modal.soft_desc"),
            ),
            (
                graft_git_core::ops::ResetMode::Mixed,
                "Mixed (--mixed)",
                translate("reset_modal.mixed_desc"),
            ),
            (
                graft_git_core::ops::ResetMode::Hard,
                "Hard (--hard)",
                translate("reset_modal.hard_desc"),
            ),
            (
                graft_git_core::ops::ResetMode::Keep,
                "Keep (--keep)",
                translate("reset_modal.keep_desc"),
            ),
        ];

        let cancel_btn = IntButton::new("btn-reset-cancel", translate("dialog.cancel"), p)
            .variant(IntButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, _, cx| {
                this.modals.pending_reset = None;
                cx.notify();
            }));
        let confirm_btn = IntButton::new("btn-reset-confirm", translate("reset_modal.confirm"), p)
            .variant(if selected_mode == graft_git_core::ops::ResetMode::Hard {
                IntButtonVariant::Danger
            } else {
                IntButtonVariant::Primary
            })
            .focused(true)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.modals.pending_reset = None;
                this.action_reset_with_mode(target_ref_exec.clone(), selected_mode, cx);
            }));

        let mut dialog =
            IntModalDialog::new("reset-mode-dialog", translate("reset_modal.title"), p)
                .native_window()
                .width(460.0)
                .on_close(cx.listener(|this, _, _, cx| {
                    this.modals.pending_reset = None;
                    cx.notify();
                }))
                .body(
                    div()
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_muted))
                        .truncate()
                        .child(format!("{short_ref} · {}", modal.summary)),
                )
                .body(
                    div().flex().flex_col().gap(p.s(6.0)).children(
                        options
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (mode, label, desc))| {
                                let active = selected_mode == mode;
                                let is_hard = mode == graft_git_core::ops::ResetMode::Hard;
                                div()
                                    .id(SharedString::from(format!("reset-mode-opt-{idx}")))
                                    .w_full()
                                    .px(p.s(10.0))
                                    .py(p.s(8.0))
                                    .rounded(p.s(6.0))
                                    .border_1()
                                    .cursor_pointer()
                                    .when(active, |s| {
                                        s.bg(rgb(t.selected_inactive)).border_color(rgb(
                                            if is_hard { t.danger } else { t.accent },
                                        ))
                                    })
                                    .when(!active, |s| {
                                        s.border_color(rgb(t.hairline_border))
                                            .hover(move |h| h.bg(rgb(t.hover_surface)))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(m) = this.modals.pending_reset.as_mut() {
                                            m.mode = mode;
                                            cx.notify();
                                        }
                                    }))
                                    .flex()
                                    .flex_col()
                                    .gap(p.s(2.0))
                                    .child(
                                        div()
                                            .text_size(p.font(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(if is_hard && active {
                                                t.danger
                                            } else {
                                                t.text_bright
                                            }))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(desc),
                                    )
                            }),
                    ),
                );
        if cfg!(target_os = "macos") {
            dialog = dialog.footer(cancel_btn).footer(confirm_btn);
        } else {
            dialog = dialog.footer(confirm_btn).footer(cancel_btn);
        }
        dialog.into_any_element()
    }

    /// Push Options standalone native window body + footer supporting remote selection,
    /// target branch override, `--force-with-lease`, and `--tags`.
    pub(crate) fn render_push_window_content(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(modal) = self.modals.pending_push.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let remote_val = modal.remote.clone();
        let branch_val = modal.branch.clone();
        let target_branch_val = modal.target_branch.clone();
        let force_lease = modal.force_with_lease;
        let push_tags = modal.push_tags;
        let push_tags_all = modal.push_tags_all;
        let is_loading = modal.is_loading;
        let is_new_branch = modal.is_new_branch;
        let selected_commit_oid = modal.selected_commit_oid.clone();
        let selected_file = modal.selected_file.clone();
        let push_menu_open = modal.push_menu_open;
        let push_tags_menu_open = modal.push_tags_menu_open;
        let remote_menu_open = modal.remote_menu_open;
        let target_branch_menu_open = modal.target_branch_menu_open;
        let target_branch_input = modal.target_branch_input.clone();
        let split_right_width_px = modal.split_right_width_px;
        let is_dragging_split = self.push_split_drag.is_some();

        let remotes_list: Vec<String> = if self.repo_data.remotes.is_empty() {
            vec!["origin".to_string()]
        } else {
            self.repo_data
                .remotes
                .iter()
                .map(|(n, _)| n.clone())
                .collect()
        };

        // Candidate target branches on the currently selected remote (plus current local branch)
        let remote_prefix = format!("{remote_val}/");
        let mut target_branch_candidates: Vec<String> = Vec::new();
        for b in &self.workbench.branches {
            if b.is_remote
                && let Some(stripped) = b.name.strip_prefix(&remote_prefix)
                && !stripped.is_empty()
                && stripped != "HEAD"
                && !target_branch_candidates.iter().any(|x| x == stripped)
            {
                target_branch_candidates.push(stripped.to_string());
            }
        }
        if !target_branch_candidates.iter().any(|x| x == &branch_val) {
            target_branch_candidates.insert(0, branch_val.clone());
        }
        if !target_branch_candidates
            .iter()
            .any(|x| x == &target_branch_val)
        {
            target_branch_candidates.insert(0, target_branch_val.clone());
        }

        // Collect files for the right-hand tree: either the selected commit's files or
        // the deduplicated union across all outgoing commits when the branch row is selected.
        // Also record the owning commit OID for each file so Diff works in merged view too.
        let mut file_commit_oids: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let active_files: Vec<graft_git_core::pool::CommitFileChange> =
            if let Some(sel_oid) = selected_commit_oid.as_deref() {
                let files = modal
                    .commits
                    .iter()
                    .find(|c| c.oid == sel_oid)
                    .map(|c| c.files.clone())
                    .unwrap_or_default();
                for f in &files {
                    file_commit_oids.insert(f.path.clone(), sel_oid.to_string());
                }
                files
            } else {
                let mut seen = std::collections::HashSet::new();
                let mut merged = Vec::new();
                for commit in &modal.commits {
                    for f in &commit.files {
                        if seen.insert(f.path.clone()) {
                            file_commit_oids.insert(f.path.clone(), commit.oid.clone());
                            merged.push(f.clone());
                        }
                    }
                }
                merged
            };
        let total_files = active_files.len();
        let all_dir_keys = crate::views::diff::collect_commit_file_dir_keys(&active_files);
        let file_tree = crate::views::diff::build_commit_file_tree(&active_files);
        let mut flat_rows = Vec::new();
        crate::views::diff::flatten_commit_file_tree(
            &file_tree,
            "",
            0,
            &modal.collapsed_dirs,
            &mut flat_rows,
        );

        let header_selected = selected_commit_oid.is_none();
        let sep_color = if header_selected {
            t.text_bright
        } else {
            t.text_muted
        };
        let link_color = if header_selected {
            t.text_bright
        } else {
            t.accent
        };

        // Build left-pane branch header + outgoing commits list
        let left_pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(t.editor_bg))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("push-branch-mapping-row")
                    .w_full()
                    .min_w_0()
                    .h(p.s(28.0))
                    .px(p.s(12.0))
                    .flex()
                    .items_center()
                    .gap(p.s(4.0))
                    .cursor_pointer()
                    .text_size(p.font(12.0))
                    .when(header_selected, |el| el.bg(rgb(t.selected_active)))
                    .when(!header_selected, |el| {
                        el.hover(move |s| s.bg(rgb(t.hover_surface)))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(m) = this.modals.pending_push.as_mut() {
                            m.selected_commit_oid = None;
                            m.selected_file = None;
                            m.push_menu_open = false;
                            m.push_tags_menu_open = false;
                            m.remote_menu_open = false;
                            m.target_branch_menu_open = false;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .text_color(rgb(t.text_bright))
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(branch_val.clone()),
                    )
                    .child(div().text_color(rgb(sep_color)).flex_shrink_0().child("→"))
                    .child(
                        div()
                            .id("push-remote-link")
                            .px(p.s(4.0))
                            .py(p.s(1.0))
                            .rounded(p.s(3.0))
                            .text_color(rgb(link_color))
                            .underline()
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(m) = this.modals.pending_push.as_mut() {
                                    m.remote_menu_open = !m.remote_menu_open;
                                    m.target_branch_menu_open = false;
                                    m.push_menu_open = false;
                                    m.push_tags_menu_open = false;
                                    cx.notify();
                                }
                            }))
                            .child(remote_val.clone()),
                    )
                    .child(div().text_color(rgb(sep_color)).flex_shrink_0().child(":"))
                    .child(
                        div()
                            .id("push-target-branch-link")
                            .px(p.s(4.0))
                            .py(p.s(1.0))
                            .rounded(p.s(3.0))
                            .text_color(rgb(link_color))
                            .underline()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.toggle_push_target_branch_menu(window, cx);
                            }))
                            .child(target_branch_val.clone()),
                    )
                    .when(is_new_branch, |el| {
                        el.child(
                            div()
                                .px(p.s(6.0))
                                .py(p.s(1.0))
                                .rounded(p.s(4.0))
                                .bg(rgb(if header_selected {
                                    t.selected_inactive
                                } else {
                                    t.hover_surface
                                }))
                                .border_1()
                                .border_color(rgb(if header_selected {
                                    t.text_bright
                                } else {
                                    t.hairline_border
                                }))
                                .text_size(p.font(11.0))
                                .text_color(rgb(if header_selected {
                                    t.text_bright
                                } else {
                                    t.text_secondary
                                }))
                                .flex_shrink_0()
                                .child(translate("push_modal.new_badge")),
                        )
                    })
                    .child(div().flex_1().min_w(p.s(4.0))),
            )
            .child(
                div()
                    .id("push-commits-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(p.s(2.0))
                    .flex()
                    .flex_col()
                    .overflow_y_scrollbar()
                    .overflow_x_hidden()
                    .when(is_loading, |el| {
                        el.child(
                            div()
                                .px(p.s(22.0))
                                .py(p.s(10.0))
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_muted))
                                .child(translate("push_modal.loading")),
                        )
                    })
                    .when(!is_loading && modal.commits.is_empty(), |el| {
                        el.child(
                            div()
                                .px(p.s(22.0))
                                .py(p.s(10.0))
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_muted))
                                .child(translate("push_modal.empty")),
                        )
                    })
                    .children(modal.commits.iter().enumerate().map(|(idx, c)| {
                        let is_sel = selected_commit_oid.as_deref() == Some(c.oid.as_str());
                        let oid_pick = c.oid.clone();
                        div()
                            .id(SharedString::from(format!("push-commit-row-{idx}")))
                            .w_full()
                            .min_w_0()
                            .h(p.s(24.0))
                            .pl(p.s(22.0))
                            .pr(p.s(10.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(p.s(8.0))
                            .overflow_hidden()
                            .cursor_pointer()
                            .when(is_sel, |el| el.bg(rgb(t.selected_active)))
                            .when(!is_sel, |el| el.hover(move |s| s.bg(rgb(t.hover_surface))))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = this.modals.pending_push.as_mut() {
                                    m.selected_commit_oid = Some(oid_pick.clone());
                                    m.selected_file = None;
                                    m.push_menu_open = false;
                                    m.push_tags_menu_open = false;
                                    m.remote_menu_open = false;
                                    m.target_branch_menu_open = false;
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(if is_sel {
                                        t.text_bright
                                    } else {
                                        t.text_primary
                                    }))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(c.summary.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(if is_sel {
                                        t.text_bright
                                    } else {
                                        t.text_muted
                                    }))
                                    .child(c.short_oid.clone()),
                            )
                    })),
            );

        // Draggable vertical divider between left commits pane and right files pane
        let middle_splitter = div()
            .id("push-modal-splitter")
            .w(p.s(5.0))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(t.panel_surface))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        this.reset_push_split_width(cx);
                    } else {
                        this.begin_push_split_drag(f32::from(ev.position.x), cx);
                    }
                }),
            )
            .child(
                div()
                    .w(px(if is_dragging_split { 2.0 } else { 1.0 }))
                    .h_full()
                    .bg(rgb(if is_dragging_split {
                        t.accent
                    } else {
                        t.hairline_border
                    })),
            )
            .hover(move |s| s.bg(rgb(t.hover_surface)));

        // Build right-pane changed files toolbar + directory tree
        let diff_oid = selected_commit_oid.clone().or_else(|| {
            selected_file
                .as_deref()
                .and_then(|path| file_commit_oids.get(path).cloned())
        });
        let diff_file = selected_file.clone();
        let can_show_diff = diff_oid.is_some() && diff_file.is_some();
        let has_dirs = !all_dir_keys.is_empty();
        let all_dirs_collapsed = has_dirs
            && all_dir_keys
                .iter()
                .all(|k| modal.collapsed_dirs.contains(k));
        let all_dir_keys_toggle = all_dir_keys.clone();
        let file_count_label = if total_files == 1 {
            translate("push_modal.file_single")
        } else {
            translate("push_modal.files_count").replace("{count}", &total_files.to_string())
        };

        let mut tree_rows_el: Vec<AnyElement> = Vec::with_capacity(flat_rows.len());
        for (idx, row) in flat_rows.into_iter().enumerate() {
            match row {
                crate::views::diff::CommitFileTreeRow::Dir {
                    key,
                    label,
                    file_count,
                    depth,
                    expanded,
                } => {
                    let toggle_key = key.clone();
                    let indent = p.s(10.0 + (depth as f32) * 14.0);
                    let count_text = if file_count == 1 {
                        translate("push_modal.file_single")
                    } else {
                        translate("push_modal.files_count")
                            .replace("{count}", &file_count.to_string())
                    };
                    tree_rows_el.push(
                        div()
                            .id(SharedString::from(format!("push-tree-dir-{idx}")))
                            .w_full()
                            .min_w_0()
                            .h(p.s(24.0))
                            .pl(indent)
                            .pr(p.s(10.0))
                            .flex()
                            .items_center()
                            .gap(p.s(5.0))
                            .overflow_hidden()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = this.modals.pending_push.as_mut() {
                                    if !m.collapsed_dirs.remove(&toggle_key) {
                                        m.collapsed_dirs.insert(toggle_key.clone());
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .w(p.s(12.0))
                                    .flex_shrink_0()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(if expanded { "▾" } else { "▸" }),
                            )
                            .child(p.icon("icons/ui/folder.svg", IconSize::Sm, t.text_secondary))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_primary))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .whitespace_nowrap()
                                    .child(count_text),
                            )
                            .into_any_element(),
                    );
                }
                crate::views::diff::CommitFileTreeRow::File {
                    label,
                    change,
                    depth,
                } => {
                    let fpath = change.path.clone();
                    let row_diff_oid = selected_commit_oid
                        .clone()
                        .or_else(|| file_commit_oids.get(&fpath).cloned());
                    let is_sel = selected_file.as_deref() == Some(fpath.as_str());
                    let color = crate::views::diff::commit_change_color(change.status, p);
                    let indent = p.s(24.0 + (depth as f32) * 14.0);
                    tree_rows_el.push(
                        div()
                            .id(SharedString::from(format!("push-tree-file-{idx}")))
                            .w_full()
                            .min_w_0()
                            .h(p.s(24.0))
                            .pl(indent)
                            .pr(p.s(10.0))
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .overflow_hidden()
                            .cursor_pointer()
                            .when(is_sel, |el| el.bg(rgb(t.selected_active)))
                            .when(!is_sel, |el| el.hover(move |s| s.bg(rgb(t.hover_surface))))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                if let Some(m) = this.modals.pending_push.as_mut() {
                                    m.selected_file = Some(fpath.clone());
                                }
                                if ev.click_count() >= 2
                                    && let Some(oid) = row_diff_oid.clone()
                                {
                                    this.close_push_window(Some(window), cx);
                                    this.activate_main_window(cx);
                                    this.select_commit_file(oid.clone(), fpath.clone(), cx);
                                    this.open_commit_diff_tab(oid, fpath.clone(), cx);
                                    return;
                                }
                                cx.notify();
                            }))
                            .child(p.icon("icons/ui/file.svg", IconSize::Sm, color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(color))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(label),
                            )
                            .into_any_element(),
                    );
                }
            }
        }

        let right_pane = div()
            .w(p.s(split_right_width_px))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(t.panel_surface))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .h(p.s(30.0))
                    .pl(p.s(10.0))
                    .pr(p.s(8.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(6.0))
                            .child(
                                IntIconButton::new("push-show-diff-btn", "icons/ui/diff.svg", p)
                                    .compact()
                                    .tooltip(translate("push_modal.show_diff"))
                                    .disabled(!can_show_diff)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let (Some(oid), Some(path)) =
                                            (diff_oid.clone(), diff_file.clone())
                                        {
                                            this.close_push_window(Some(window), cx);
                                            this.activate_main_window(cx);
                                            this.select_commit_file(oid.clone(), path.clone(), cx);
                                            this.open_commit_diff_tab(oid, path, cx);
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(file_count_label),
                            ),
                    )
                    .child(
                        IntIconButton::new(
                            "push-tree-toggle-all",
                            if all_dirs_collapsed {
                                "icons/ui/chevron-down.svg"
                            } else {
                                "icons/ui/chevron-up.svg"
                            },
                            p,
                        )
                        .compact()
                        .disabled(!has_dirs)
                        .tooltip(if all_dirs_collapsed {
                            translate("context.expand_all")
                        } else {
                            translate("context.collapse_all")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(m) = this.modals.pending_push.as_mut() {
                                if all_dirs_collapsed {
                                    m.collapsed_dirs.clear();
                                } else {
                                    m.collapsed_dirs =
                                        all_dir_keys_toggle.iter().cloned().collect();
                                }
                                cx.notify();
                            }
                        })),
                    ),
            )
            .child(
                div()
                    .id("push-files-tree-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(p.s(4.0))
                    .flex()
                    .flex_col()
                    .overflow_scrollbar()
                    .when(tree_rows_el.is_empty() && !is_loading, |el| {
                        el.child(
                            div()
                                .px(p.s(12.0))
                                .py(p.s(10.0))
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_muted))
                                .child(translate("push_modal.no_changed_files")),
                        )
                    })
                    .children(tree_rows_el),
            );

        // Floating dropdown for selecting a remote (mounted on outer body so left_pane does not clip it)
        let remote_dropdown_menu = if remote_menu_open {
            let cur_remote = remote_val.clone();
            let cur_branch = branch_val.clone();
            let cur_target = target_branch_val.clone();
            Some(
                div()
                    .id("push-remote-dropdown-menu")
                    .absolute()
                    .top(p.s(30.0))
                    .left(p.s(56.0))
                    .w(p.s(190.0))
                    .p(p.s(4.0))
                    .rounded(p.s(6.0))
                    .bg(rgb(t.panel_surface))
                    .border_1()
                    .border_color(rgb(t.popup_border))
                    .shadow(p.overlay_shadow())
                    .flex()
                    .flex_col()
                    .gap(p.s(2.0))
                    .children(remotes_list.into_iter().enumerate().map(|(idx, r_name)| {
                        let is_active = r_name == cur_remote;
                        let r_pick = r_name.clone();
                        let b_pick = cur_branch.clone();
                        let t_pick = cur_target.clone();
                        div()
                            .id(SharedString::from(format!("push-remote-opt-{idx}")))
                            .h(p.s(26.0))
                            .px(p.s(8.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_primary))
                            .hover(move |s| s.bg(rgb(t.hover_surface)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(m) = this.modals.pending_push.as_mut() {
                                    m.remote_menu_open = false;
                                    if m.remote != r_pick {
                                        m.remote = r_pick.clone();
                                        m.is_loading = true;
                                        m.commits.clear();
                                        m.selected_commit_oid = None;
                                        m.selected_file = None;
                                        this.load_push_preview_async(
                                            r_pick.clone(),
                                            b_pick.clone(),
                                            t_pick.clone(),
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(r_name)
                            .when(is_active, |s| {
                                s.child(div().text_color(rgb(t.accent)).child("✓"))
                            })
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .my(p.s(2.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        div()
                            .id("push-remote-opt-manage")
                            .h(p.s(26.0))
                            .px(p.s(8.0))
                            .rounded(p.s(4.0))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_secondary))
                            .hover(move |s| {
                                s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_bright))
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_remotes_modal_on_main_window(window, cx);
                            }))
                            .child(translate("push_modal.remotes_btn")),
                    ),
            )
        } else {
            None
        };

        // Floating dropdown for editing or picking the target branch on the selected remote
        let target_branch_dropdown_menu = if target_branch_menu_open {
            let cur_target = target_branch_val.clone();
            let input_for_apply = target_branch_input.clone();
            Some(
                div()
                    .id("push-target-branch-menu")
                    .absolute()
                    .top(p.s(30.0))
                    .left(p.s(110.0))
                    .w(p.s(260.0))
                    .p(p.s(6.0))
                    .rounded(p.s(6.0))
                    .bg(rgb(t.panel_surface))
                    .border_1()
                    .border_color(rgb(t.popup_border))
                    .shadow(p.overlay_shadow())
                    .flex()
                    .flex_col()
                    .gap(p.s(6.0))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                    }))
                    .when_some(target_branch_input, |el, input_entity| {
                        let apply_input = input_for_apply.clone();
                        el.child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(p.s(4.0))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        IntTextField::new("push-target-branch-input", p)
                                            .focused(true)
                                            .input(&input_entity),
                                    ),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-push-target-apply",
                                        translate("settings.ok"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Primary)
                                    .compact()
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if let Some(inp) = apply_input.as_ref() {
                                                let val = inp.read(cx).value().to_string();
                                                this.set_push_target_branch(val, cx);
                                            }
                                        },
                                    )),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("push-target-branch-list")
                            .w_full()
                            .max_h(p.s(180.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .overflow_scrollbar()
                            .children(target_branch_candidates.into_iter().enumerate().map(
                                |(idx, b_name)| {
                                    let is_active = b_name == cur_target;
                                    let b_pick = b_name.clone();
                                    div()
                                        .id(SharedString::from(format!("push-target-opt-{idx}")))
                                        .w_full()
                                        .min_w_0()
                                        .h(p.s(24.0))
                                        .px(p.s(8.0))
                                        .rounded(p.s(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(p.s(6.0))
                                        .cursor_pointer()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.set_push_target_branch(b_pick.clone(), cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(b_name),
                                        )
                                        .when(is_active, |s| {
                                            s.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(rgb(t.accent))
                                                    .child("✓"),
                                            )
                                        })
                                },
                            )),
                    ),
            )
        } else {
            None
        };

        let push_btn_bg = if force_lease { t.danger } else { t.accent };
        let push_btn_hover = if force_lease {
            t.danger_hover
        } else {
            t.accent_hover
        };
        let push_btn_pressed = if force_lease {
            t.danger_pressed
        } else {
            t.accent_pressed
        };
        let push_btn_fg = if force_lease {
            t.danger_fg
        } else {
            t.accent_fg
        };
        let push_btn_label = if force_lease {
            translate("push_modal.force_push")
        } else {
            translate("push_modal.confirm")
        };
        let remote_push = remote_val.clone();
        let branch_push = branch_val.clone();
        let target_branch_push = target_branch_val.clone();

        let push_split_btn = div()
            .h(p.s(28.0))
            .rounded(p.s(4.0))
            .bg(rgb(push_btn_bg))
            .flex()
            .items_center()
            .child(
                div()
                    .id("btn-push-confirm")
                    .h_full()
                    .px(p.s(14.0))
                    .rounded_l(p.s(4.0))
                    .bg(rgb(push_btn_bg))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(p.font(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(push_btn_fg))
                    .hover(move |s| s.bg(rgb(push_btn_hover)))
                    .active(move |s| s.bg(rgb(push_btn_pressed)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_push_window(Some(window), cx);
                        this.action_push_with_options(
                            remote_push.clone(),
                            branch_push.clone(),
                            target_branch_push.clone(),
                            force_lease,
                            push_tags,
                            push_tags_all,
                            cx,
                        );
                    }))
                    .child(push_btn_label),
            )
            .child(div().w(px(1.0)).h(p.s(16.0)).bg(rgba(0xFFFFFF44)))
            .child(
                div()
                    .id("btn-push-split-caret")
                    .h_full()
                    .px(p.s(7.0))
                    .rounded_r(p.s(4.0))
                    .bg(rgb(push_btn_bg))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(p.font(11.0))
                    .text_color(rgb(push_btn_fg))
                    .hover(move |s| s.bg(rgb(push_btn_hover)))
                    .active(move |s| s.bg(rgb(push_btn_pressed)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(m) = this.modals.pending_push.as_mut() {
                            m.push_menu_open = !m.push_menu_open;
                            m.push_tags_menu_open = false;
                            m.remote_menu_open = false;
                            m.target_branch_menu_open = false;
                            cx.notify();
                        }
                    }))
                    .child("▾"),
            );

        let cancel_btn = IntButton::new("btn-push-cancel", translate("dialog.cancel"), p)
            .variant(IntButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_push_window(Some(window), cx);
            }));

        // Flush IntelliJ-style 56px footer bar per `int-ui-spec/comp-dialog.json`
        let footer_bar = div()
            .relative()
            .w_full()
            .h(p.s(graft_ui_shell::DIALOG_FOOTER_HEIGHT_PX as f32))
            .px(p.s(graft_ui_shell::DIALOG_PADDING_X_PX as f32))
            .border_t_1()
            .border_color(rgb(t.hairline_border))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(p.s(8.0))
                    .child(
                        IntCheckbox::new(
                            "push-opt-tags",
                            if push_tags {
                                CheckState::Checked
                            } else {
                                CheckState::Unchecked
                            },
                            p,
                        )
                        .label(translate("push_modal.push_tags_label"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.modals.pending_push.as_mut() {
                                m.push_tags = !m.push_tags;
                                m.push_tags_menu_open = false;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        div()
                            .id("push-tags-mode-btn")
                            .w(p.s(132.0))
                            .h(p.s(26.0))
                            .px(p.s(8.0))
                            .rounded(p.s(4.0))
                            .border_1()
                            .border_color(rgb(if push_tags {
                                t.popup_border
                            } else {
                                t.hairline_border
                            }))
                            .bg(rgb(t.editor_bg))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(p.font(12.0))
                            .text_color(rgb(if push_tags {
                                t.text_primary
                            } else {
                                t.text_muted
                            }))
                            .when(push_tags, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.border_color(rgb(t.accent)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(m) = this.modals.pending_push.as_mut() {
                                            m.push_tags_menu_open = !m.push_tags_menu_open;
                                            m.push_menu_open = false;
                                            m.remote_menu_open = false;
                                            m.target_branch_menu_open = false;
                                            cx.notify();
                                        }
                                    }))
                            })
                            .child(if push_tags_all {
                                translate("push_modal.tags_all")
                            } else {
                                translate("push_modal.tags_current_branch")
                            })
                            .child(div().text_size(p.font(11.0)).child("▾")),
                    )
                    .when(push_tags && push_tags_menu_open, |el| {
                        el.child(
                            div()
                                .id("push-tags-mode-menu")
                                .absolute()
                                .left(p.s(92.0))
                                .bottom(p.s(32.0))
                                .w(p.s(144.0))
                                .p(p.s(4.0))
                                .rounded(p.s(6.0))
                                .bg(rgb(t.panel_surface))
                                .border_1()
                                .border_color(rgb(t.popup_border))
                                .shadow(p.overlay_shadow())
                                .flex()
                                .flex_col()
                                .gap(p.s(2.0))
                                .child(
                                    div()
                                        .id("push-tags-opt-all")
                                        .h(p.s(24.0))
                                        .px(p.s(8.0))
                                        .rounded(p.s(4.0))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(m) = this.modals.pending_push.as_mut() {
                                                m.push_tags_all = true;
                                                m.push_tags_menu_open = false;
                                                cx.notify();
                                            }
                                        }))
                                        .child(translate("push_modal.tags_all")),
                                )
                                .child(
                                    div()
                                        .id("push-tags-opt-branch")
                                        .h(p.s(24.0))
                                        .px(p.s(8.0))
                                        .rounded(p.s(4.0))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(m) = this.modals.pending_push.as_mut() {
                                                m.push_tags_all = false;
                                                m.push_tags_menu_open = false;
                                                cx.notify();
                                            }
                                        }))
                                        .child(translate("push_modal.tags_current_branch")),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(p.s(8.0))
                    .when(push_menu_open, |el| {
                        let menu = div()
                            .id("push-split-dropdown-menu")
                            .absolute()
                            .bottom(p.s(36.0))
                            .w(p.s(220.0))
                            .p(p.s(4.0))
                            .rounded(p.s(6.0))
                            .bg(rgb(t.panel_surface))
                            .border_1()
                            .border_color(rgb(t.popup_border))
                            .shadow(p.overlay_shadow())
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .child(
                                div()
                                    .id("push-mode-normal")
                                    .h(p.s(26.0))
                                    .px(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_primary))
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(m) = this.modals.pending_push.as_mut() {
                                            m.force_with_lease = false;
                                            m.push_menu_open = false;
                                            cx.notify();
                                        }
                                    }))
                                    .child(translate("push_modal.confirm"))
                                    .when(!force_lease, |s| {
                                        s.child(div().text_color(rgb(t.accent)).child("✓"))
                                    }),
                            )
                            .child(
                                div()
                                    .id("push-mode-force-lease")
                                    .h(p.s(26.0))
                                    .px(p.s(8.0))
                                    .rounded(p.s(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .text_size(p.font(12.0))
                                    .text_color(rgb(t.text_primary))
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(m) = this.modals.pending_push.as_mut() {
                                            m.force_with_lease = true;
                                            m.push_menu_open = false;
                                            cx.notify();
                                        }
                                    }))
                                    .child(translate("push_modal.force_push_lease"))
                                    .when(force_lease, |s| {
                                        s.child(div().text_color(rgb(t.accent)).child("✓"))
                                    }),
                            );
                        let aligned_menu = if cfg!(target_os = "macos") {
                            menu.right_0()
                        } else {
                            menu.right(p.s(82.0))
                        };
                        el.child(aligned_menu)
                    })
                    .child(if cfg!(target_os = "macos") {
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(graft_ui_shell::BUTTON_GROUP_GAP_PX as f32))
                            .child(cancel_btn)
                            .child(push_split_btn)
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(graft_ui_shell::BUTTON_GROUP_GAP_PX as f32))
                            .child(push_split_btn)
                            .child(cancel_btn)
                    }),
            );

        div()
            .id("push-options-window-content")
            .size_full()
            .bg(rgb(t.panel_surface))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = this.modals.pending_push.as_mut()
                    && (m.remote_menu_open
                        || m.target_branch_menu_open
                        || m.push_menu_open
                        || m.push_tags_menu_open)
                {
                    m.remote_menu_open = false;
                    m.target_branch_menu_open = false;
                    m.push_menu_open = false;
                    m.push_tags_menu_open = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id("push-modal-body")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if this.push_split_drag.is_some() {
                            if ev.pressed_button == Some(MouseButton::Left) {
                                this.update_push_split_drag(f32::from(ev.position.x), cx);
                            } else {
                                this.finish_push_split_drag(cx);
                            }
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.finish_push_split_drag(cx);
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.finish_push_split_drag(cx);
                        }),
                    )
                    .child(left_pane)
                    .child(middle_splitter)
                    .child(right_pane)
                    .when_some(remote_dropdown_menu, |el, menu| el.child(menu))
                    .when_some(target_branch_dropdown_menu, |el, menu| el.child(menu)),
            )
            .child(footer_bar)
            .into_any_element()
    }

    /// Visual Interactive Rebase editor modal (`pick` / `squash` / `fixup` / `drop` + reorder).
    pub(crate) fn render_interactive_rebase_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(modal) = self.modals.pending_rebase.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let entries = modal.entries.clone();
        let total = entries.len();
        let cancel_btn = IntButton::new("btn-rebase-cancel", translate("dialog.cancel"), p)
            .variant(IntButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, _, cx| {
                this.modals.pending_rebase = None;
                cx.notify();
            }));
        let start_btn = IntButton::new("btn-rebase-start", translate("rebase_modal.start"), p)
            .variant(IntButtonVariant::Primary)
            .focused(true)
            .on_click(cx.listener(|this, _, _, cx| {
                this.action_run_interactive_rebase(cx);
            }));
        let mut dialog = IntModalDialog::new(
            "interactive-rebase-dialog",
            translate("rebase_modal.title"),
            p,
        )
        .native_window()
        .width(560.0)
        .on_close(cx.listener(|this, _, _, cx| {
            this.modals.pending_rebase = None;
            cx.notify();
        }))
        .body(
            div()
                .text_size(p.font(11.0))
                .text_color(rgb(t.text_muted))
                .child(translate("rebase_modal.subtitle")),
        )
        .body(
            div()
                .id("interactive-rebase-list")
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .gap(p.s(4.0))
                .overflow_scrollbar()
                .children(entries.into_iter().enumerate().map(|(idx, entry)| {
                    let badge_color = match entry.action {
                        graft_git_core::ops::RebaseAction::Pick => t.accent,
                        graft_git_core::ops::RebaseAction::Reword => t.git_modified,
                        graft_git_core::ops::RebaseAction::Edit => t.warning,
                        graft_git_core::ops::RebaseAction::Squash => t.git_added,
                        graft_git_core::ops::RebaseAction::Fixup => t.text_secondary,
                        graft_git_core::ops::RebaseAction::Drop => t.danger,
                    };
                    let is_dropped = entry.action == graft_git_core::ops::RebaseAction::Drop;
                    let is_reword = entry.action == graft_git_core::ops::RebaseAction::Reword;
                    let is_edit = entry.action == graft_git_core::ops::RebaseAction::Edit;
                    let reword_input = if is_reword {
                        modal.reword_inputs.get(&entry.oid).cloned()
                    } else {
                        None
                    };
                    div()
                        .id(SharedString::from(format!("rebase-plan-row-{idx}")))
                        .w_full()
                        .px(p.s(8.0))
                        .py(p.s(5.0))
                        .rounded(p.s(5.0))
                        .border_1()
                        .border_color(rgb(t.hairline_border))
                        .bg(rgb(t.editor_bg))
                        .flex()
                        .flex_col()
                        .gap(p.s(5.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(p.s(8.0))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("rebase-action-pill-{idx}")))
                                        .w(p.s(56.0))
                                        .py(p.s(2.0))
                                        .rounded(p.s(4.0))
                                        .border_1()
                                        .border_color(rgb(badge_color))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .font_family(p.mono_font.clone())
                                        .text_size(p.font(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(badge_color))
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let mut reword_target: Option<(String, String)> = None;
                                            if let Some(m) = this.modals.pending_rebase.as_mut()
                                                && let Some(item) = m.entries.get_mut(idx)
                                            {
                                                let mut next = item.action.next_cycle();
                                                if idx == 0
                                                    && matches!(
                                                        next,
                                                        graft_git_core::ops::RebaseAction::Squash
                                                            | graft_git_core::ops::RebaseAction::Fixup
                                                    )
                                                {
                                                    next = graft_git_core::ops::RebaseAction::Drop;
                                                }
                                                item.action = next;
                                                if next == graft_git_core::ops::RebaseAction::Reword
                                                {
                                                    let oid = item.oid.clone();
                                                    let initial = item
                                                        .reword_message
                                                        .clone()
                                                        .unwrap_or_else(|| item.summary.clone());
                                                    reword_target = Some((oid, initial));
                                                }
                                            }
                                            if let Some((oid, initial)) = reword_target {
                                                this.ensure_rebase_reword_input(
                                                    oid, initial, window, cx,
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child(entry.action.as_keyword()),
                                )
                                .child(
                                    div()
                                        .font_family(p.mono_font.clone())
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(entry.short_oid),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(if is_dropped {
                                            t.text_muted
                                        } else {
                                            t.text_primary
                                        }))
                                        .truncate()
                                        .child(entry.summary),
                                )
                                .when(is_edit, |row| {
                                    row.child(
                                        div()
                                            .px(p.s(5.0))
                                            .py(p.s(1.0))
                                            .rounded(p.s(3.0))
                                            .bg(rgb(t.hover_surface))
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.warning))
                                            .flex_shrink_0()
                                            .child(translate("rebase_modal.pauses_badge")),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(p.s(2.0))
                                        .flex_shrink_0()
                                        .child(
                                            IntIconButton::new(
                                                SharedString::from(format!("rebase-move-up-{idx}")),
                                                "icons/ui/chevron-up.svg",
                                                p,
                                            )
                                            .compact()
                                            .disabled(idx == 0)
                                            .on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    if let Some(m) = this.modals.pending_rebase.as_mut()
                                                        && idx > 0
                                                        && idx < m.entries.len()
                                                    {
                                                        m.entries.swap(idx - 1, idx);
                                                        if matches!(
                                                            m.entries[0].action,
                                                            graft_git_core::ops::RebaseAction::Squash
                                                                | graft_git_core::ops::RebaseAction::Fixup
                                                        ) {
                                                            m.entries[0].action =
                                                                graft_git_core::ops::RebaseAction::Pick;
                                                        }
                                                        cx.notify();
                                                    }
                                                },
                                            )),
                                        )
                                        .child(
                                            IntIconButton::new(
                                                SharedString::from(format!(
                                                    "rebase-move-down-{idx}"
                                                )),
                                                "icons/ui/chevron-down.svg",
                                                p,
                                            )
                                            .compact()
                                            .disabled(idx + 1 >= total)
                                            .on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    if let Some(m) = this.modals.pending_rebase.as_mut()
                                                        && idx + 1 < m.entries.len()
                                                    {
                                                        m.entries.swap(idx, idx + 1);
                                                        cx.notify();
                                                    }
                                                },
                                            )),
                                        ),
                                ),
                        )
                        .when_some(reword_input, |card, input| {
                            card.child(div().w_full().pl(p.s(64.0)).child(
                                IntTextField::new(
                                    SharedString::from(format!("rebase-reword-input-{idx}")),
                                    p,
                                )
                                .input(&input),
                            ))
                        })
                })),
        );
        if cfg!(target_os = "macos") {
            dialog = dialog.footer(cancel_btn).footer(start_btn);
        } else {
            dialog = dialog.footer(start_btn).footer(cancel_btn);
        }
        dialog.into_any_element()
    }

    /// Manage Remotes modal (`git remote add/set-url/rename/remove` + per-remote Fetch / Fetch & Prune).
    pub(crate) fn render_remotes_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(modal) = self.modals.pending_remotes.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let remotes = modal.remotes.clone();
        let is_loading = modal.is_loading;
        let selected_name = modal.selected_remote.clone();
        let selected_entry = selected_name
            .as_deref()
            .and_then(|sel| remotes.iter().find(|(n, _)| n == sel).cloned());
        let form_open = modal.form_open;
        let fetch_after_save = modal.fetch_after_save;
        let editing_orig = modal.editing_original_name.clone();
        let is_editing = editing_orig.is_some();
        let name_input = modal.name_input.clone();
        let url_input = modal.url_input.clone();
        let name_col_w = p.s(110.0);

        let selected_for_remove = selected_entry.as_ref().map(|(n, _)| n.clone());
        let selected_for_edit = selected_entry.clone();
        let selected_for_fetch = selected_entry.as_ref().map(|(n, _)| n.clone());
        let selected_for_prune = selected_entry.as_ref().map(|(n, _)| n.clone());

        let dialog =
            IntModalDialog::new("manage-remotes-dialog", translate("remotes_modal.title"), p)
                .native_window()
                .width(560.0)
                .on_close(cx.listener(|this, _, _, cx| {
                    this.modals.pending_remotes = None;
                    cx.notify();
                }))
                .body(
                    // IntelliJ IDEA Git Remotes bordered table card: [+ - edit] toolbar + [Name | URL] table
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .rounded(p.s(4.0))
                        .border_1()
                        .border_color(rgb(t.hairline_border))
                        .bg(rgb(t.editor_bg))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        // Top mini toolbar: + (Add), - (Remove), Pencil (Edit) + subtle Fetch actions
                        .child(
                            div()
                                .w_full()
                                .h(p.s(30.0))
                                .px(p.s(6.0))
                                .border_b_1()
                                .border_color(rgb(t.hairline_border))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(p.s(2.0))
                                        .child(
                                            IntIconButton::new(
                                                "btn-remotes-add",
                                                "icons/ui/plus.svg",
                                                p,
                                            )
                                            .compact()
                                            .tooltip(translate("remotes_modal.add_title"))
                                            .on_click(
                                                cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    if let Some(m) =
                                                        this.modals.pending_remotes.as_mut()
                                                    {
                                                        m.form_open = true;
                                                        m.fetch_after_save = true;
                                                        m.editing_original_name = None;
                                                        let ni = m.name_input.clone();
                                                        let ui = m.url_input.clone();
                                                        ni.update(cx, |ed, cx| {
                                                            ed.set_value("", window, cx);
                                                        });
                                                        ui.update(cx, |ed, cx| {
                                                            ed.set_value("", window, cx);
                                                        });
                                                        ni.read(cx)
                                                            .focus_handle(cx)
                                                            .focus(window, cx);
                                                        cx.notify();
                                                    }
                                                }),
                                            ),
                                        )
                                        .child(
                                            IntIconButton::new(
                                                "btn-remotes-remove",
                                                "icons/ui/minus.svg",
                                                p,
                                            )
                                            .compact()
                                            .disabled(selected_for_remove.is_none())
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if let Some(name) = selected_for_remove.clone()
                                                    {
                                                        this.action_remove_remote(name, cx);
                                                    }
                                                }),
                                            ),
                                        )
                                        .child(
                                            IntIconButton::new(
                                                "btn-remotes-edit",
                                                "icons/ui/edit.svg",
                                                p,
                                            )
                                            .compact()
                                            .disabled(selected_for_edit.is_none())
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    if let Some((r_name, r_url)) =
                                                        selected_for_edit.clone()
                                                        && let Some(m) =
                                                            this.modals.pending_remotes.as_mut()
                                                    {
                                                        m.form_open = true;
                                                        m.fetch_after_save = false;
                                                        m.editing_original_name =
                                                            Some(r_name.clone());
                                                        let ni = m.name_input.clone();
                                                        let ui = m.url_input.clone();
                                                        ni.update(cx, |ed, cx| {
                                                            ed.set_value(r_name, window, cx);
                                                        });
                                                        ui.update(cx, |ed, cx| {
                                                            ed.set_value(r_url, window, cx);
                                                        });
                                                        ui.read(cx)
                                                            .focus_handle(cx)
                                                            .focus(window, cx);
                                                        cx.notify();
                                                    }
                                                }),
                                            ),
                                        ),
                                )
                                .when_some(selected_for_fetch, |el, name_fetch| {
                                    let name_prune =
                                        selected_for_prune.unwrap_or_else(|| name_fetch.clone());
                                    el.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(p.s(2.0))
                                            .child(
                                                IntButton::new(
                                                    "btn-remote-fetch-selected",
                                                    translate("remotes_modal.fetch"),
                                                    p,
                                                )
                                                .variant(IntButtonVariant::Ghost)
                                                .compact()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.action_fetch_remote(
                                                        name_fetch.clone(),
                                                        false,
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                IntButton::new(
                                                    "btn-remote-prune-selected",
                                                    translate("remotes_modal.fetch_prune"),
                                                    p,
                                                )
                                                .variant(IntButtonVariant::Ghost)
                                                .compact()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.action_fetch_remote(
                                                        name_prune.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                                }),
                        )
                        // Table column header: Name | URL
                        .child(
                            div()
                                .w_full()
                                .h(p.s(26.0))
                                .border_b_1()
                                .border_color(rgb(t.hairline_border))
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .w(name_col_w)
                                        .h_full()
                                        .flex_shrink_0()
                                        .px(p.s(10.0))
                                        .border_r_1()
                                        .border_color(rgb(t.hairline_border))
                                        .flex()
                                        .items_center()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(translate("remotes_modal.name_label")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .px(p.s(10.0))
                                        .flex()
                                        .items_center()
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(translate("remotes_modal.url_label")),
                                ),
                        )
                        // Scrollable selectable remote rows
                        .child(
                            div()
                                .id("manage-remotes-list")
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .flex()
                                .flex_col()
                                .overflow_scrollbar()
                                .when(is_loading && remotes.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .px(p.s(10.0))
                                            .py(p.s(10.0))
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(translate("remotes_modal.loading")),
                                    )
                                })
                                .when(!is_loading && remotes.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .px(p.s(10.0))
                                            .py(p.s(10.0))
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(translate("remotes_modal.empty")),
                                    )
                                })
                                .children(remotes.into_iter().enumerate().map(
                                    |(idx, (r_name, r_url))| {
                                        let is_selected =
                                            selected_name.as_deref() == Some(r_name.as_str());
                                        let name_click = r_name.clone();
                                        let url_click = r_url.clone();
                                        div()
                                            .id(SharedString::from(format!("remote-row-{idx}")))
                                            .w_full()
                                            .h(p.s(26.0))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .when(is_selected, |el| el.bg(rgb(t.selected_active)))
                                            .when(!is_selected, |el| {
                                                el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                            })
                                            .on_click(cx.listener(
                                                move |this, ev: &ClickEvent, window, cx| {
                                                    cx.stop_propagation();
                                                    if let Some(m) =
                                                        this.modals.pending_remotes.as_mut()
                                                    {
                                                        m.selected_remote =
                                                            Some(name_click.clone());
                                                        if ev.click_count() >= 2 {
                                                            m.form_open = true;
                                                            m.fetch_after_save = false;
                                                            m.editing_original_name =
                                                                Some(name_click.clone());
                                                            let ni = m.name_input.clone();
                                                            let ui = m.url_input.clone();
                                                            ni.update(cx, |ed, cx| {
                                                                ed.set_value(
                                                                    name_click.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                            ui.update(cx, |ed, cx| {
                                                                ed.set_value(
                                                                    url_click.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                            ui.read(cx)
                                                                .focus_handle(cx)
                                                                .focus(window, cx);
                                                        }
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .w(name_col_w)
                                                    .flex_shrink_0()
                                                    .px(p.s(10.0))
                                                    .truncate()
                                                    .text_size(p.font(13.0))
                                                    .text_color(rgb(if is_selected {
                                                        t.text_bright
                                                    } else {
                                                        t.text_primary
                                                    }))
                                                    .child(r_name),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(p.s(10.0))
                                                    .truncate()
                                                    .text_size(p.font(13.0))
                                                    .text_color(rgb(if is_selected {
                                                        t.text_bright
                                                    } else {
                                                        t.text_primary
                                                    }))
                                                    .child(r_url),
                                            )
                                    },
                                )),
                        ),
                );

        let remotes_dialog = dialog.footer(
            IntButton::new("btn-remotes-close", translate("settings.ok"), p)
                .variant(IntButtonVariant::Primary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modals.pending_remotes = None;
                    cx.notify();
                })),
        );

        if !form_open {
            return remotes_dialog.into_any_element();
        }

        let define_title = match &editing_orig {
            Some(orig) => translate("remotes_modal.edit_title").replace("{name}", orig),
            None => translate("remotes_modal.define_title"),
        };
        let cancel_btn = IntButton::new("btn-remote-cancel-edit", translate("dialog.cancel"), p)
            .variant(IntButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                if let Some(m) = this.modals.pending_remotes.as_mut() {
                    m.form_open = false;
                    m.editing_original_name = None;
                    let ni = m.name_input.clone();
                    let ui = m.url_input.clone();
                    ni.update(cx, |ed, cx| {
                        ed.set_value("", window, cx);
                    });
                    ui.update(cx, |ed, cx| {
                        ed.set_value("", window, cx);
                    });
                    cx.notify();
                }
            }));
        let ok_btn = IntButton::new("btn-remote-save", translate("settings.ok"), p)
            .variant(IntButtonVariant::Primary)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.action_save_remote_form(window, cx);
            }));

        let label_w = p.s(54.0);
        let mut define_dialog = IntModalDialog::new("define-remote-dialog", define_title, p)
            .width(440.0)
            .header_bar(true)
            .on_close(cx.listener(|this, _, window, cx| {
                if let Some(m) = this.modals.pending_remotes.as_mut() {
                    m.form_open = false;
                    m.editing_original_name = None;
                    let ni = m.name_input.clone();
                    let ui = m.url_input.clone();
                    ni.update(cx, |ed, cx| ed.set_value("", window, cx));
                    ui.update(cx, |ed, cx| ed.set_value("", window, cx));
                    cx.notify();
                }
            }))
            .body(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(p.s(10.0))
                    .child(
                        div()
                            .w(label_w)
                            .flex_shrink_0()
                            .text_size(p.font(13.0))
                            .text_color(rgb(t.text_primary))
                            .child(translate("remotes_modal.name_label")),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            IntTextField::new("remote-name-input", p)
                                .focused(!is_editing)
                                .input(&name_input),
                        ),
                    ),
            )
            .body(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(p.s(10.0))
                    .child(
                        div()
                            .w(label_w)
                            .flex_shrink_0()
                            .text_size(p.font(13.0))
                            .text_color(rgb(t.text_primary))
                            .child(translate("remotes_modal.url_label")),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            IntTextField::new("remote-url-input", p)
                                .focused(is_editing)
                                .input(&url_input),
                        ),
                    ),
            )
            .body(
                div().w_full().pt(p.s(2.0)).child(
                    IntCheckbox::new(
                        "remote-fetch-checkbox",
                        if fetch_after_save {
                            CheckState::Checked
                        } else {
                            CheckState::Unchecked
                        },
                        p,
                    )
                    .label(translate("remotes_modal.fetch_after_save"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(m) = this.modals.pending_remotes.as_mut() {
                            m.fetch_after_save = !m.fetch_after_save;
                            cx.notify();
                        }
                    })),
                ),
            );

        if cfg!(target_os = "macos") {
            define_dialog = define_dialog.footer(cancel_btn).footer(ok_btn);
        } else {
            define_dialog = define_dialog.footer(ok_btn).footer(cancel_btn);
        }

        div()
            .absolute()
            .inset_0()
            .child(remotes_dialog)
            .child(define_dialog)
            .into_any_element()
    }

    /// Modal showing changed files between two arbitrary commits; clicking a file opens its diff.
    pub(crate) fn render_commit_compare_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(cmp) = self.modals.commit_compare.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let title = format!(
            "{} ({}..{} · {})",
            translate("compare_commits.title"),
            cmp.old_short,
            cmp.new_short,
            translate("compare_commits.files_count")
                .replace("{count}", &cmp.files.len().to_string())
        );
        let file_count = cmp.files.len();
        let scroll_handle = cmp.scroll_handle.clone();
        let p_vlist = p.clone();
        let old_line = format!("{}  {}", cmp.old_short, cmp.old_summary);
        let new_line = format!("{}  {}", cmp.new_short, cmp.new_summary);

        IntModalDialog::new("commit-compare-modal", title, p)
            .native_window()
            .width(560.0)
            .on_close(cx.listener(|this, _, _, cx| {
                this.modals.commit_compare = None;
                cx.notify();
            }))
            .body(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(p.s(8.0))
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .p(p.s(8.0))
                            .rounded(p.s(4.0))
                            .border_1()
                            .border_color(rgb(t.hairline_border))
                            .bg(rgb(t.editor_bg))
                            .flex()
                            .flex_col()
                            .gap(p.s(3.0))
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_secondary))
                                    .truncate()
                                    .child(
                                        translate("compare_commits.base_label")
                                            .replace("{line}", &old_line),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_primary))
                                    .truncate()
                                    .child(
                                        translate("compare_commits.target_label")
                                            .replace("{line}", &new_line),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("commit-compare-file-list")
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .rounded(p.s(4.0))
                            .border_1()
                            .border_color(rgb(t.hairline_border))
                            .bg(rgb(t.editor_bg))
                            .p(p.s(4.0))
                            .flex()
                            .flex_col()
                            .when(file_count == 0, |el| {
                                el.child(
                                    div()
                                        .px(p.s(8.0))
                                        .py(p.s(10.0))
                                        .text_size(p.font(12.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(translate("compare_commits.empty")),
                                )
                            })
                            .when(file_count > 0, |el| {
                                el.child(
                                    uniform_list(
                                        "commit-compare-file-vlist",
                                        file_count,
                                        cx.processor(
                                            move |this,
                                                  range: std::ops::Range<usize>,
                                                  _,
                                                  cx| {
                                                let Some(cmp) = this.modals.commit_compare.as_ref()
                                                else {
                                                    return Vec::new();
                                                };
                                                let p = &p_vlist;
                                                let t = p.tokens;
                                                range
                                                    .filter_map(|idx| {
                                                        let (status, path) = cmp.files.get(idx)?;
                                                        let is_sel = cmp
                                                            .selected_file
                                                            .as_deref()
                                                            == Some(path.as_str());
                                                        let path_click = path.clone();
                                                        let status_col = if status.starts_with('A')
                                                        {
                                                            t.git_added
                                                        } else if status.starts_with('D') {
                                                            t.git_deleted
                                                        } else {
                                                            t.git_modified
                                                        };
                                                        Some(
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "cmp-file-{idx}"
                                                                )))
                                                                .w_full()
                                                                .h(p.s(26.0))
                                                                .px(p.s(8.0))
                                                                .rounded(p.s(4.0))
                                                                .flex()
                                                                .items_center()
                                                                .gap(p.s(8.0))
                                                                .cursor_pointer()
                                                                .when(is_sel, |s| {
                                                                    s.bg(rgb(t.selected_active))
                                                                })
                                                                .when(!is_sel, |s| {
                                                                    s.hover(move |h| {
                                                                        h.bg(rgb(t.hover_surface))
                                                                    })
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        this.select_compare_commit_file(
                                                                            path_click.clone(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .w(p.s(24.0))
                                                                        .flex_shrink_0()
                                                                        .font_family(
                                                                            p.mono_font.clone(),
                                                                        )
                                                                        .text_size(p.font(11.0))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(status_col))
                                                                        .child(status.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .text_size(p.font(12.0))
                                                                        .text_color(rgb(
                                                                            t.text_primary,
                                                                        ))
                                                                        .truncate()
                                                                        .child(path.clone()),
                                                                )
                                                                .into_any_element(),
                                                        )
                                                    })
                                                    .collect()
                                            },
                                        ),
                                    )
                                    .size_full()
                                    .track_scroll(&scroll_handle),
                                )
                                .child(IntScrollbar::vertical(&scroll_handle))
                            }),
                    ),
            )
            .footer(
                IntButton::new("btn-commit-compare-close", translate("dialog.close"), p)
                    .variant(IntButtonVariant::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.modals.commit_compare = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Checkbox multi-branch filter dialog opened via `Branch -> Select...` in Commit Log.
    pub(crate) fn render_branch_filter_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(modal) = self.modals.branch_filter_modal.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let selected = modal.selected.clone();
        let mut branch_names: Vec<(String, bool)> = self
            .workbench
            .branches
            .iter()
            .map(|b| (b.name.clone(), b.is_remote))
            .collect();
        branch_names.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let sel_count = selected.len();

        let modal_title = format!("{} ({sel_count})", translate("branch_filter.title"));

        IntModalDialog::new("branch-filter-modal", modal_title, p)
            .native_window()
            .width(420.0)
            .on_close(cx.listener(|this, _, _, cx| {
                this.modals.branch_filter_modal = None;
                cx.notify();
            }))
            .body(
                div()
                    .id("branch-filter-list")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .rounded(p.s(4.0))
                    .border_1()
                    .border_color(rgb(t.hairline_border))
                    .bg(rgb(t.editor_bg))
                    .p(p.s(6.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(4.0))
                    .overflow_scrollbar()
                    .when(branch_names.is_empty(), |el| {
                        el.child(
                            div()
                                .px(p.s(6.0))
                                .py(p.s(8.0))
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_muted))
                                .child(translate("branch_filter.empty")),
                        )
                    })
                    .children(branch_names.into_iter().enumerate().map(
                        |(idx, (name, is_remote))| {
                            let checked = selected.contains(&name);
                            let toggle_name = name.clone();
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(p.s(6.0))
                                .px(p.s(4.0))
                                .py(p.s(2.0))
                                .rounded(p.s(4.0))
                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                .child(
                                    IntCheckbox::new(
                                        SharedString::from(format!("chk-br-filter-{idx}")),
                                        if checked {
                                            CheckState::Checked
                                        } else {
                                            CheckState::Unchecked
                                        },
                                        p,
                                    )
                                    .label(name)
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if let Some(m) =
                                                this.modals.branch_filter_modal.as_mut()
                                            {
                                                if !m.selected.remove(&toggle_name) {
                                                    m.selected.insert(toggle_name.clone());
                                                }
                                                cx.notify();
                                            }
                                        },
                                    )),
                                )
                                .when(is_remote, |el| {
                                    el.child(
                                        div()
                                            .text_size(p.font(10.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(translate("branch_filter.remote_badge")),
                                    )
                                })
                        },
                    )),
            )
            .footer(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        IntButton::new("btn-br-filter-clear", translate("branch_filter.clear"), p)
                            .variant(IntButtonVariant::Ghost)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.modals.branch_filter_modal.as_mut() {
                                    m.selected.clear();
                                    cx.notify();
                                }
                            })),
                    )
                    .child({
                        let cancel_btn =
                            IntButton::new("btn-br-filter-cancel", translate("dialog.cancel"), p)
                                .variant(IntButtonVariant::Secondary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modals.branch_filter_modal = None;
                                    cx.notify();
                                }));
                        let apply_btn = IntButton::new(
                            "btn-br-filter-apply",
                            translate("branch_filter.apply"),
                            p,
                        )
                        .variant(IntButtonVariant::Primary)
                        .focused(true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.modals.branch_filter_modal.take() {
                                let mut chosen: Vec<String> = m.selected.into_iter().collect();
                                chosen.sort();
                                this.commit_log_filter.current_branch_only = false;
                                this.commit_log_filter.branch_filter = None;
                                this.commit_log_filter.multi_branch_filter = chosen;
                                cx.notify();
                            }
                        }));
                        let row = div()
                            .flex()
                            .items_center()
                            .gap(p.s(graft_ui_shell::BUTTON_GROUP_GAP_PX as f32));
                        if cfg!(target_os = "macos") {
                            row.child(cancel_btn).child(apply_btn)
                        } else {
                            row.child(apply_btn).child(cancel_btn)
                        }
                    }),
            )
            .into_any_element()
    }

    /// IntelliJ Islands compact horizontal-label input dialog for New Branch / New Tag / Checkout / Rename.
    pub(crate) fn render_text_prompt_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(prompt) = self.modals.pending_prompt.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let is_new_branch = matches!(
            prompt,
            crate::workbench::PendingTextPrompt::NewBranch { .. }
        );
        let (title, field_label, subtitle, confirm_label) = match prompt {
            crate::workbench::PendingTextPrompt::NewBranch { start_point } => {
                let title = match start_point {
                    Some(sp) => {
                        let ref_label =
                            if sp.len() >= 40 && sp.bytes().all(|b| b.is_ascii_hexdigit()) {
                                sp.chars().take(7).collect::<String>()
                            } else {
                                sp.clone()
                            };
                        translate("prompt.create_branch_from").replace("{ref}", &ref_label)
                    }
                    None => match self.shell.status.active_branch.as_deref() {
                        Some(cur) if !cur.is_empty() => {
                            translate("prompt.create_branch_from").replace("{ref}", cur)
                        }
                        _ => translate("popup.new_branch"),
                    },
                };
                (
                    title,
                    translate("prompt.branch_name"),
                    None,
                    translate("dialog.prompt.create"),
                )
            }
            crate::workbench::PendingTextPrompt::NewTag { target_oid } => (
                format!(
                    "{} ({})",
                    translate("context.new_tag"),
                    target_oid.chars().take(7).collect::<String>()
                ),
                translate("prompt.tag_name"),
                None,
                translate("dialog.prompt.create"),
            ),
            crate::workbench::PendingTextPrompt::CheckoutRevision => (
                translate("popup.checkout_tag_rev"),
                translate("prompt.revision"),
                None,
                translate("dialog.prompt.checkout"),
            ),
            crate::workbench::PendingTextPrompt::FilterByPath => (
                translate("commit_log.filter_paths"),
                translate("prompt.path"),
                None,
                translate("dialog.prompt.apply"),
            ),
            crate::workbench::PendingTextPrompt::FilterByBranches => (
                translate("prompt.select_branches"),
                translate("prompt.branches"),
                None,
                translate("dialog.prompt.apply"),
            ),
            crate::workbench::PendingTextPrompt::ShelveChanges { paths } => (
                translate("shelf.shelve_now"),
                translate("prompt.shelf_name"),
                if paths.is_empty() {
                    None
                } else {
                    Some(
                        translate("prompt.shelving_files")
                            .replace("{count}", &paths.len().to_string()),
                    )
                },
                translate("dialog.prompt.create"),
            ),
            crate::workbench::PendingTextPrompt::EditCommitMessage { .. } => (
                translate("context.edit_commit_message"),
                translate("prompt.message"),
                None,
                translate("dialog.prompt.save"),
            ),
            crate::workbench::PendingTextPrompt::RenameBranch { old_name } => (
                format!("{} ({old_name})", translate("context.rename_branch")),
                translate("prompt.new_name"),
                None,
                translate("dialog.prompt.rename"),
            ),
            crate::workbench::PendingTextPrompt::SetBranchUpstream {
                branch,
                current_upstream,
            } => (
                translate("prompt.set_upstream_title").replace("{branch}", branch),
                translate("prompt.upstream_branch"),
                current_upstream
                    .as_deref()
                    .map(|u| translate("context.tracked_branch").replace("{upstream}", u)),
                translate("dialog.prompt.track"),
            ),
            crate::workbench::PendingTextPrompt::NewProjectFile { parent_dir } => (
                translate("context.new_file"),
                translate("prompt.file_name"),
                if parent_dir.is_empty() {
                    None
                } else {
                    Some(translate("prompt.folder_prefix").replace("{dir}", parent_dir))
                },
                translate("dialog.prompt.create"),
            ),
            crate::workbench::PendingTextPrompt::NewProjectFolder { parent_dir } => (
                translate("context.new_folder"),
                translate("prompt.folder_name"),
                if parent_dir.is_empty() {
                    None
                } else {
                    Some(translate("prompt.parent_prefix").replace("{dir}", parent_dir))
                },
                translate("dialog.prompt.create"),
            ),
            crate::workbench::PendingTextPrompt::RenameProjectEntry { old_rel, .. } => (
                translate("context.rename"),
                translate("prompt.new_path"),
                Some(translate("prompt.current_prefix").replace("{path}", old_rel)),
                translate("dialog.prompt.rename"),
            ),
            crate::workbench::PendingTextPrompt::NewProjectGroup => (
                translate("project.new_group"),
                translate("prompt.group_name"),
                None,
                translate("dialog.prompt.create"),
            ),
            crate::workbench::PendingTextPrompt::RenameProjectGroup { old_name } => (
                format!("{} ({old_name})", translate("project.rename_group")),
                translate("prompt.group_name"),
                None,
                translate("dialog.prompt.rename"),
            ),
            crate::workbench::PendingTextPrompt::CloneRepository => (
                translate("project.clone_title"),
                translate("prompt.url"),
                Some(translate("project.clone_dir_label")),
                translate("project.clone_action"),
            ),
        };

        let use_fixed_label_col = is_new_branch || subtitle.is_some();
        let label_col_w = p.s(88.0);
        let mut dialog = IntModalDialog::new("text-prompt-dialog", title, p)
            .native_window()
            .width(460.0)
            .on_close(cx.listener(|this, _, _, cx| {
                this.modals.pending_prompt = None;
                cx.notify();
            }));

        dialog = dialog.body(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(p.s(10.0))
                .child(
                    div()
                        .when(use_fixed_label_col, |el| el.w(label_col_w))
                        .flex_shrink_0()
                        .text_size(p.font(13.0))
                        .text_color(rgb(t.text_primary))
                        .whitespace_nowrap()
                        .child(field_label),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        IntTextField::new("text-prompt-input-wrap", p)
                            .bg_color(t.combo_bg)
                            .focused(true)
                            .input(&self.modals.prompt_input),
                    ),
                ),
        );

        if is_new_branch {
            let checkout_checked = self.modals.prompt_branch_checkout;
            let overwrite_checked = self.modals.prompt_branch_overwrite;
            dialog = dialog.body(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(p.s(10.0))
                    .child(div().w(label_col_w).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(p.s(16.0))
                            .child(
                                IntCheckbox::new(
                                    "prompt-branch-checkout",
                                    if checkout_checked {
                                        CheckState::Checked
                                    } else {
                                        CheckState::Unchecked
                                    },
                                    p,
                                )
                                .label(translate("prompt.checkout_branch"))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.modals.prompt_branch_checkout =
                                            !this.modals.prompt_branch_checkout;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                IntCheckbox::new(
                                    "prompt-branch-overwrite",
                                    if overwrite_checked {
                                        CheckState::Checked
                                    } else {
                                        CheckState::Unchecked
                                    },
                                    p,
                                )
                                .label(translate("prompt.overwrite_branch"))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.modals.prompt_branch_overwrite =
                                            !this.modals.prompt_branch_overwrite;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        } else if let Some(sub) = subtitle {
            dialog = dialog.body(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(p.s(10.0))
                    .child(div().w(label_col_w).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(p.font(12.0))
                            .font_family(p.mono_font.clone())
                            .text_color(rgb(t.text_muted))
                            .child(sub),
                    ),
            );
        }

        let confirm_btn = IntButton::new("btn-prompt-confirm", confirm_label, p)
            .variant(IntButtonVariant::Primary)
            .focused(true)
            .on_click(cx.listener(|this, _, _, cx| {
                this.submit_pending_prompt(cx);
            }));
        let cancel_btn = IntButton::new("btn-prompt-cancel", translate("dialog.cancel"), p)
            .variant(IntButtonVariant::Secondary)
            .on_click(cx.listener(|this, _, _, cx| {
                this.modals.pending_prompt = None;
                cx.notify();
            }));
        if cfg!(target_os = "macos") {
            dialog = dialog.footer(cancel_btn).footer(confirm_btn);
        } else {
            dialog = dialog.footer(confirm_btn).footer(cancel_btn);
        }
        dialog.into_any_element()
    }

    /// Two-pane read-only Repository Tree Browser at a specific commit revision.
    pub(crate) fn render_revision_browser_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(rb) = self.modals.revision_browser.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let title = format!(
            "{} ({})",
            translate("context.show_repo_at_revision"),
            rb.short_oid
        );
        let file_count = rb.files.len();
        let scroll_handle = rb.scroll_handle.clone();
        let p_vlist = p.clone();
        let preview_text = rb.preview_text.clone();
        let selected_file = rb.selected_file.clone();
        let rb_oid = rb.oid.clone();
        let is_selected_md = selected_file
            .as_deref()
            .is_some_and(graft_markdown::is_markdown_path);
        let rb_md_preview_mode = rb.markdown_preview_mode;
        let rb_md_toc_open = rb.markdown_preview.as_ref().is_some_and(|st| st.toc_open);

        IntModalDialog::new("revision-browser-dialog", title, p)
            .native_window()
            .width(820.0)
            .height(540.0)
            .header_bar(true)
            .flush_body()
            .on_close(cx.listener(|this, _, _, cx| {
                this.modals.revision_browser = None;
                this.evict_all_markdown_images(cx);
                cx.notify();
            }))
            .body(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("rev-browser-file-list")
                            .relative()
                            .w(p.s(260.0))
                            .h_full()
                            .border_r_1()
                            .border_color(rgb(t.hairline_border))
                            .p(p.s(6.0))
                            .child(
                                uniform_list(
                                    "rev-browser-file-vlist",
                                    file_count,
                                    cx.processor(
                                        move |this, range: std::ops::Range<usize>, _, cx| {
                                            let Some(rb) = this.modals.revision_browser.as_ref()
                                            else {
                                                return Vec::new();
                                            };
                                            let p = &p_vlist;
                                            range
                                                .filter_map(|i| {
                                                    let fpath = rb.files.get(i)?;
                                                    let active = rb.selected_file.as_deref()
                                                        == Some(fpath.as_str());
                                                    let pick = fpath.clone();
                                                    Some(
                                                        IntListRow::new(
                                                            SharedString::from(format!(
                                                                "rev-file-{i}"
                                                            )),
                                                            p,
                                                        )
                                                        .selected(active, true)
                                                        .label(fpath.clone())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.select_revision_browser_file(
                                                                    pick.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .into_any_element(),
                                                    )
                                                })
                                                .collect()
                                        },
                                    ),
                                )
                                .size_full()
                                .track_scroll(&scroll_handle),
                            )
                            .child(IntScrollbar::vertical(&scroll_handle)),
                    )
                    .child(if is_selected_md {
                        let sel_path = selected_file.unwrap_or_default();
                        let content_el = if rb_md_preview_mode {
                            self.render_markdown_preview_pane(
                                crate::views::markdown::render::MarkdownPreviewOwner::RevisionBrowser,
                                sel_path.clone(),
                                crate::views::markdown::images::ImageSourceScope::Commit(rb_oid),
                                false,
                                p,
                                cx,
                            )
                        } else {
                            div()
                                .id("rev-browser-preview")
                                .size_full()
                                .p(p.s(10.0))
                                .bg(rgb(t.editor_bg))
                                .font_family(p.mono_font.clone())
                                .text_size(p.code_font(12.0))
                                .text_color(rgb(t.text_primary))
                                .child(preview_text)
                                .overflow_scrollbar()
                                .into_any_element()
                        };
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .h(p.s(28.0))
                                    .px(p.s(10.0))
                                    .bg(rgb(t.panel_surface))
                                    .border_b_1()
                                    .border_color(rgb(t.hairline_border))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(p.s(8.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.text_secondary))
                                            .truncate()
                                            .child(sel_path),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(p.s(4.0))
                                            .child(
                                                div()
                                                    .p(p.s(1.0))
                                                    .rounded(p.s(4.0))
                                                    .border_1()
                                                    .border_color(rgb(t.hairline_border))
                                                    .bg(rgb(t.editor_bg))
                                                    .flex()
                                                    .items_center()
                                                    .gap(p.s(1.0))
                                                    .child(
                                                        div()
                                                            .id("btn-rev-md-source")
                                                            .h(p.s(20.0))
                                                            .px(p.s(7.0))
                                                            .rounded(p.s(3.0))
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .text_size(p.font(11.0))
                                                            .text_color(rgb(if !rb_md_preview_mode {
                                                                t.text_bright
                                                            } else {
                                                                t.text_secondary
                                                            }))
                                                            .when(!rb_md_preview_mode, |d| {
                                                                d.bg(rgb(t.selected_active))
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some(rb) = this
                                                                    .modals
                                                                    .revision_browser
                                                                    .as_mut()
                                                                {
                                                                    rb.markdown_preview_mode =
                                                                        false;
                                                                    rb.markdown_preview = None;
                                                                }
                                                                this.evict_all_markdown_images(cx);
                                                                cx.notify();
                                                            }))
                                                            .child(translate(
                                                                "markdown.mode_source",
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("btn-rev-md-preview")
                                                            .h(p.s(20.0))
                                                            .px(p.s(7.0))
                                                            .rounded(p.s(3.0))
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .text_size(p.font(11.0))
                                                            .text_color(rgb(if rb_md_preview_mode {
                                                                t.text_bright
                                                            } else {
                                                                t.text_secondary
                                                            }))
                                                            .when(rb_md_preview_mode, |d| {
                                                                d.bg(rgb(t.selected_active))
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some(rb) = this
                                                                    .modals
                                                                    .revision_browser
                                                                    .as_mut()
                                                                {
                                                                    rb.markdown_preview_mode = true;
                                                                }
                                                                this.sync_revision_browser_markdown_preview();
                                                                cx.notify();
                                                            }))
                                                            .child(translate(
                                                                "markdown.mode_preview",
                                                            )),
                                                    ),
                                            )
                                            .when(rb_md_preview_mode, |el| {
                                                el.child(
                                                    IntIconButton::new(
                                                        "btn-rev-md-toc",
                                                        "icons/ui/dock.svg",
                                                        p,
                                                    )
                                                    .toolbar()
                                                    .active(rb_md_toc_open)
                                                    .tooltip(translate("markdown.toc_toggle"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_markdown_toc(
                                                            &crate::views::markdown::render::MarkdownPreviewOwner::RevisionBrowser,
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            }),
                                    ),
                            )
                            .child(div().flex_1().min_h_0().w_full().child(content_el))
                            .into_any_element()
                    } else {
                        div()
                            .id("rev-browser-preview")
                            .flex_1()
                            .h_full()
                            .p(p.s(10.0))
                            .bg(rgb(t.editor_bg))
                            .font_family(p.mono_font.clone())
                            .text_size(p.code_font(12.0))
                            .text_color(rgb(t.text_primary))
                            .child(preview_text)
                            .overflow_scrollbar()
                            .into_any_element()
                    }),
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
                let copy_hash = short_oid.clone();
                let oid_patch = oid.clone();
                let oid_cherry = oid.clone();
                let oid_checkout = oid.clone();
                let oid_show_repo = oid.clone();
                let oid_compare_local = oid.clone();
                let oid_reset = oid.clone();
                let oid_revert = oid.clone();
                let oid_fixup = oid.clone();
                let oid_squash_into = oid.clone();
                let oid_drop = oid.clone();
                let oid_squash_rebase = oid.clone();
                let oid_irebase = oid.clone();
                let oid_push = oid.clone();
                let oid_rebase = oid.clone();
                let oid_new_branch = oid.clone();
                let oid_new_tag = oid.clone();
                let oid_child = oid.clone();
                let oid_parent = oid.clone();
                let oid_browser = oid.clone();
                let current_summary = summary.clone();
                let summary_reset = summary.clone();

                let active_repo = self.active_repo_path();
                let active_head_oid = self
                    .workbench
                    .worktrees
                    .iter()
                    .find(|w| w.path == active_repo)
                    .or_else(|| self.workbench.worktrees.first())
                    .map(|w| w.head_oid.as_str())
                    .filter(|h| !h.is_empty());
                let is_head = match active_head_oid {
                    Some(h) => oid.as_str() == h,
                    None => self
                        .workbench
                        .commits
                        .first()
                        .is_some_and(|c| c.oid == *oid),
                } && self
                    .workbench
                    .commits
                    .iter()
                    .find(|c| c.oid == *oid)
                    .is_some_and(|c| !c.parents.is_empty());
                let has_parent = self
                    .workbench
                    .commits
                    .iter()
                    .find(|c| c.oid == *oid)
                    .is_some_and(|c| !c.parents.is_empty());
                let has_child = self
                    .workbench
                    .commits
                    .iter()
                    .any(|c| c.parents.iter().any(|p| p == oid));

                let cur_branch = self
                    .shell
                    .status
                    .active_branch
                    .clone()
                    .unwrap_or_else(|| "HEAD".to_string());
                let rebase_label =
                    translate("context.rebase_onto_commit").replace("{branch}", &cur_branch);
                let multi_oids = self.commit_selection.selected_oids.clone();
                let multi_count = multi_oids.len();
                let mut items = Vec::new();
                if multi_count > 1 {
                    if multi_count == 2 {
                        let cmp_a = multi_oids[0].clone();
                        let cmp_b = multi_oids[1].clone();
                        items.push(
                            IntMenuItem::action(
                                "ctx-commit-compare-two",
                                translate("context.compare_selected_commits"),
                            )
                            .with_icon("icons/ui/commit.svg")
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.action_compare_two_commits(
                                        cmp_a.clone(),
                                        cmp_b.clone(),
                                        cx,
                                    );
                                },
                            )),
                        );
                    }
                    let cp_oids = multi_oids.clone();
                    items.push(
                        IntMenuItem::action(
                            "ctx-commit-batch-cherry-pick",
                            translate("context.cherry_pick_selected")
                                .replace("{count}", &multi_count.to_string()),
                        )
                        .with_icon("icons/ui/merge.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_batch_cherry_pick(cp_oids.clone(), cx);
                        })),
                    );
                    let sq_oids = multi_oids.clone();
                    items.push(
                        IntMenuItem::action(
                            "ctx-commit-batch-squash",
                            translate("context.squash_selected")
                                .replace("{count}", &multi_count.to_string()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_batch_squash_commits(sq_oids.clone(), cx);
                        })),
                    );
                    let dr_oids = multi_oids.clone();
                    items.push(
                        IntMenuItem::action(
                            "ctx-commit-batch-drop",
                            translate("context.drop_selected")
                                .replace("{count}", &multi_count.to_string()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.modals.pending_confirm = Some(PendingConfirm::DropCommits {
                                oids: dr_oids.clone(),
                            });
                            cx.notify();
                        })),
                    );
                    items.push(IntMenuItem::Separator);
                }
                items.extend(vec![
                    IntMenuItem::action("ctx-commit-hash", translate("context.copy_hash"))
                        .with_icon("icons/ui/commit.svg")
                        .with_shortcut("Ctrl+Alt+Shift+C")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_hash.clone(), cx);
                        })),
                    IntMenuItem::action(
                        "ctx-commit-create-patch",
                        translate("context.create_patch"),
                    )
                    .with_icon("icons/ui/plus.svg")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_create_patch(oid_patch.clone(), cx);
                    })),
                    IntMenuItem::action("ctx-commit-cherry-pick", translate("context.cherry_pick"))
                        .with_icon("icons/ui/merge.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_cherry_pick_commit(oid_cherry.clone(), cx);
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action(
                        "ctx-commit-checkout",
                        translate("context.checkout_revision"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_checkout_revision(oid_checkout.clone(), cx);
                    })),
                    IntMenuItem::action(
                        "ctx-commit-show-repo",
                        translate("context.show_repo_at_revision"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_show_repo_at_revision(oid_show_repo.clone(), cx);
                    })),
                    IntMenuItem::action(
                        "ctx-commit-compare-local",
                        translate("context.compare_with_local"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_compare_commit_with_local(oid_compare_local.clone(), cx);
                    })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-commit-reset", translate("context.reset_branch_here"))
                        .with_icon("icons/ui/undo.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.modals.pending_reset = Some(crate::workbench::PendingResetModal {
                                target_ref: oid_reset.clone(),
                                summary: summary_reset.clone(),
                                mode: graft_git_core::ops::ResetMode::Mixed,
                            });
                            cx.notify();
                        })),
                    IntMenuItem::action("ctx-commit-revert", translate("context.revert_commit"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_revert_commit(oid_revert.clone(), cx);
                        })),
                    IntMenuItem::action("ctx-commit-undo", translate("context.undo_commit"))
                        .disabled(!is_head)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_undo_head_commit(cx);
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action(
                        "ctx-commit-edit-msg",
                        translate("context.edit_commit_message"),
                    )
                    .with_shortcut("F2")
                    .disabled(!is_head)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.context_menu = None;
                        this.open_text_prompt(
                            crate::workbench::PendingTextPrompt::EditCommitMessage {
                                current_summary: current_summary.clone(),
                            },
                            window,
                            cx,
                        );
                    })),
                    IntMenuItem::action("ctx-commit-fixup", translate("context.fixup")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_commit_fixup(oid_fixup.clone(), cx);
                        }),
                    ),
                    IntMenuItem::action("ctx-commit-squash-into", translate("context.squash_into"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_commit_squash(oid_squash_into.clone(), cx);
                        })),
                    IntMenuItem::action("ctx-commit-drop", translate("context.drop_commits"))
                        .disabled(!has_parent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.modals.pending_confirm = Some(PendingConfirm::DropCommit {
                                oid: oid_drop.clone(),
                            });
                            cx.notify();
                        })),
                    IntMenuItem::action("ctx-commit-squash", translate("context.squash_commits"))
                        .disabled(!has_parent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_rebase_autosquash(oid_squash_rebase.clone(), cx);
                        })),
                    IntMenuItem::action(
                        "ctx-commit-irebase",
                        translate("context.interactive_rebase"),
                    )
                    .disabled(!has_parent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.open_interactive_rebase_modal(oid_irebase.clone(), cx);
                    })),
                    IntMenuItem::action(
                        "ctx-commit-push-up-to",
                        translate("context.push_all_up_to_here"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_push_up_to(oid_push.clone(), cx);
                    })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-commit-rebase-onto", rebase_label).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_rebase_onto(oid_rebase.clone(), cx);
                        }),
                    ),
                    IntMenuItem::action("ctx-commit-new-branch", translate("context.new_branch"))
                        .with_shortcut("Ctrl+Alt+N")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.open_text_prompt(
                                crate::workbench::PendingTextPrompt::NewBranch {
                                    start_point: Some(oid_new_branch.clone()),
                                },
                                window,
                                cx,
                            );
                        })),
                    IntMenuItem::action("ctx-commit-new-tag", translate("context.new_tag"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.open_text_prompt(
                                crate::workbench::PendingTextPrompt::NewTag {
                                    target_oid: oid_new_tag.clone(),
                                },
                                window,
                                cx,
                            );
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-commit-go-child", translate("context.go_to_child"))
                        .with_shortcut("←")
                        .disabled(!has_child)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_go_to_child_commit(&oid_child, cx);
                        })),
                    IntMenuItem::action("ctx-commit-go-parent", translate("context.go_to_parent"))
                        .with_shortcut("→")
                        .disabled(!has_parent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_go_to_parent_commit(&oid_parent, cx);
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action(
                        "ctx-commit-view-browser",
                        translate("context.view_in_browser"),
                    )
                    .with_icon("icons/ui/globe.svg")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_view_commit_in_browser(oid_browser.clone(), cx);
                    })),
                ]);
                items
            }
            ContextMenuTarget::Branch { name, is_remote } => {
                let checkout_name = name.clone();
                let new_branch_sp = name.clone();
                let merge_name = name.clone();
                let rebase_name = name.clone();
                let rename_name = name.clone();
                let copy_name = name.clone();
                let delete_name = name.clone();
                let filter_name = name.clone();
                let compare_name = name.clone();
                let update_name = name.clone();
                let push_name = name.clone();
                let tag_name = name.clone();
                let wt_name = name.clone();
                let fav_name = name.clone();
                let current_branch = self
                    .shell
                    .status
                    .active_branch
                    .clone()
                    .unwrap_or_else(|| "HEAD".to_string());
                let is_current = self.shell.status.active_branch.as_deref() == Some(name.as_str());
                let is_favorite = self.is_branch_favorite(name.as_str());
                let remote = *is_remote;
                let new_from_label =
                    translate("context.new_branch_from_named").replace("{branch}", name.as_str());
                let merge_label = translate("context.merge_branch_into")
                    .replace("{branch}", name.as_str())
                    .replace("{current}", &current_branch);
                let rebase_label = translate("context.rebase_current_onto_branch")
                    .replace("{current}", &current_branch)
                    .replace("{branch}", name.as_str());
                let compare_label =
                    translate("context.compare_with_named").replace("{current}", &current_branch);
                let mut items = vec![
                    IntMenuItem::action(
                        "ctx-branch-checkout",
                        if remote {
                            translate("context.checkout_remote_branch")
                        } else {
                            translate("context.checkout_branch")
                        },
                    )
                    .with_icon("icons/ui/branch.svg")
                    .disabled(is_current && !remote)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        if remote {
                            this.action_checkout_remote_branch(checkout_name.clone(), cx);
                        } else {
                            this.action_click_branch(checkout_name.clone(), cx);
                        }
                    })),
                    IntMenuItem::action("ctx-branch-new-from", new_from_label)
                        .with_icon("icons/ui/plus.svg")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.open_text_prompt(
                                crate::workbench::PendingTextPrompt::NewBranch {
                                    start_point: Some(new_branch_sp.clone()),
                                },
                                window,
                                cx,
                            );
                        })),
                    IntMenuItem::action(
                        "ctx-branch-favorite",
                        if is_favorite {
                            translate("context.remove_favorite")
                        } else {
                            translate("context.add_favorite")
                        },
                    )
                    .with_icon("icons/ui/tag.svg")
                    .disabled(is_current)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.toggle_branch_favorite(fav_name.clone(), cx);
                    })),
                ];
                if !remote {
                    let tracked_upstream = self
                        .workbench
                        .branches
                        .iter()
                        .find(|b| !b.is_remote && b.name == name.as_str())
                        .and_then(|b| b.upstream.clone());
                    let preferred_origin = format!("origin/{name}");
                    let matching_remote = self
                        .workbench
                        .branches
                        .iter()
                        .find(|b| b.is_remote && b.name == preferred_origin)
                        .or_else(|| {
                            self.workbench.branches.iter().find(|b| {
                                b.is_remote
                                    && b.name
                                        .split_once('/')
                                        .is_some_and(|(_, leaf)| leaf == name.as_str())
                            })
                        })
                        .map(|b| b.name.clone());
                    let untrack_name = name.clone();
                    let track_branch_name = name.clone();
                    let set_up_branch_name = name.clone();
                    let set_up_current = tracked_upstream.clone();

                    items.push(IntMenuItem::Separator);
                    items.push(
                        IntMenuItem::action(
                            "ctx-branch-update",
                            translate("context.update_branch"),
                        )
                        .with_icon("icons/ui/pull.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_update_branch(update_name.clone(), cx);
                        })),
                    );
                    items.push(
                        IntMenuItem::action("ctx-branch-push", translate("context.push_branch"))
                            .with_icon("icons/ui/push.svg")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.open_push_modal_for_branch(push_name.clone(), cx);
                            })),
                    );
                    items.push(IntMenuItem::Separator);
                    if let Some(ref up) = tracked_upstream {
                        items.push(
                            IntMenuItem::action(
                                "ctx-branch-tracked-info",
                                translate("context.tracked_branch").replace("{upstream}", up),
                            )
                            .with_icon("icons/ui/remote-branch.svg")
                            .disabled(true),
                        );
                        items.push(
                            IntMenuItem::action(
                                "ctx-branch-stop-tracking",
                                translate("context.stop_tracking_branch").replace("{upstream}", up),
                            )
                            .with_icon("icons/ui/close.svg")
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.action_unset_branch_upstream(untrack_name.clone(), cx);
                                },
                            )),
                        );
                    } else if let Some(remote_ref) = matching_remote {
                        let remote_for_click = remote_ref.clone();
                        items.push(
                            IntMenuItem::action(
                                "ctx-branch-track-matching",
                                translate("context.track_remote_branch_named")
                                    .replace("{upstream}", &remote_ref),
                            )
                            .with_icon("icons/ui/remote-branch.svg")
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.action_set_branch_upstream(
                                        track_branch_name.clone(),
                                        remote_for_click.clone(),
                                        cx,
                                    );
                                },
                            )),
                        );
                    }
                    items.push(
                        IntMenuItem::action(
                            "ctx-branch-set-upstream",
                            translate("context.set_upstream_branch"),
                        )
                        .with_icon("icons/ui/remote-branch.svg")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.context_menu = None;
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::SetBranchUpstream {
                                        branch: set_up_branch_name.clone(),
                                        current_upstream: set_up_current.clone(),
                                    },
                                    window,
                                    cx,
                                );
                            },
                        )),
                    );
                }
                items.push(IntMenuItem::Separator);
                items.push(
                    IntMenuItem::action("ctx-branch-merge", merge_label)
                        .with_icon("icons/ui/merge.svg")
                        .disabled(is_current && !remote)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_merge_branch(merge_name.clone(), cx);
                        })),
                );
                items.push(
                    IntMenuItem::action("ctx-branch-rebase", rebase_label)
                        .with_icon("icons/ui/branch.svg")
                        .disabled(is_current && !remote)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_rebase_onto(rebase_name.clone(), cx);
                        })),
                );
                items.push(IntMenuItem::Separator);
                items.push(
                    IntMenuItem::action(
                        "ctx-branch-filter-log",
                        translate("context.filter_log_by_branch"),
                    )
                    .with_icon("icons/ui/search.svg")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.action_filter_log_by_branch(filter_name.clone(), cx);
                    })),
                );
                items.push(
                    IntMenuItem::action("ctx-branch-compare", compare_label)
                        .with_icon("icons/ui/diff.svg")
                        .disabled(is_current && !remote)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_compare_commit_with_local(compare_name.clone(), cx);
                        })),
                );
                if !remote {
                    items.push(
                        IntMenuItem::action("ctx-branch-tag", translate("context.new_tag_here"))
                            .with_icon("icons/ui/tag.svg")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.context_menu = None;
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::NewTag {
                                        target_oid: tag_name.clone(),
                                    },
                                    window,
                                    cx,
                                );
                            })),
                    );
                    items.push(
                        IntMenuItem::action(
                            "ctx-branch-worktree",
                            translate("context.add_worktree_for_branch"),
                        )
                        .with_icon("icons/ui/worktree.svg")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.context_menu = None;
                                this.action_add_worktree_for_branch(wt_name.clone(), window, cx);
                            },
                        )),
                    );
                    items.push(IntMenuItem::Separator);
                    items.push(
                        IntMenuItem::action(
                            "ctx-branch-rename",
                            translate("context.rename_branch"),
                        )
                        .with_icon("icons/ui/edit.svg")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.context_menu = None;
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::RenameBranch {
                                        old_name: rename_name.clone(),
                                    },
                                    window,
                                    cx,
                                );
                            },
                        )),
                    );
                }
                items.push(IntMenuItem::Separator);
                items.push(
                    IntMenuItem::action("ctx-branch-copy", translate("context.copy_branch"))
                        .with_icon("icons/ui/file.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_name.clone(), cx);
                        })),
                );
                if !remote {
                    items.push(
                        IntMenuItem::action(
                            "ctx-branch-delete",
                            translate("context.delete_branch"),
                        )
                        .with_icon("icons/ui/trash.svg")
                        .danger()
                        .disabled(is_current)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.modals.pending_confirm = Some(PendingConfirm::DeleteBranch {
                                name: delete_name.clone(),
                            });
                            cx.notify();
                        })),
                    );
                } else if let Some((remote_name, remote_branch)) = delete_name.split_once('/') {
                    let remote_name = remote_name.to_string();
                    let remote_branch = remote_branch.to_string();
                    let full_name = delete_name.clone();
                    items.push(
                        IntMenuItem::action(
                            "ctx-branch-delete-remote",
                            translate("context.delete_remote_branch"),
                        )
                        .with_icon("icons/ui/trash.svg")
                        .danger()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.modals.pending_confirm =
                                Some(PendingConfirm::DeleteRemoteBranch {
                                    remote: remote_name.clone(),
                                    branch: remote_branch.clone(),
                                    full_name: full_name.clone(),
                                });
                            cx.notify();
                        })),
                    );
                }
                items
            }
            ContextMenuTarget::BranchFolder { .. } => {
                vec![
                    IntMenuItem::action("ctx-bfolder-expand", translate("context.expand_all"))
                        .with_icon("icons/ui/expand-all.svg")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            this.expand_all_branch_dirs(cx);
                        })),
                    IntMenuItem::action("ctx-bfolder-collapse", translate("context.collapse_all"))
                        .with_icon("icons/ui/collapse-all.svg")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            this.collapse_all_branch_dirs(cx);
                        })),
                ]
            }
            ContextMenuTarget::Tag { name } => {
                let checkout_tag = name.clone();
                let copy_tag = name.clone();
                let delete_tag = name.clone();
                vec![
                    IntMenuItem::action("ctx-tag-checkout", translate("context.checkout_tag"))
                        .with_icon("icons/ui/tag.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.action_checkout_revision(checkout_tag.clone(), cx);
                        })),
                    IntMenuItem::action("ctx-tag-copy", translate("context.copy_tag"))
                        .with_icon("icons/ui/file.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(copy_tag.clone(), cx);
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-tag-delete", translate("context.delete_tag"))
                        .danger()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.modals.pending_confirm = Some(PendingConfirm::DeleteTag {
                                name: delete_tag.clone(),
                            });
                            cx.notify();
                        })),
                ]
            }
            ContextMenuTarget::ChangeFile {
                path,
                is_staged,
                is_untracked,
            } => {
                let diff_path = path.clone();
                let edit_path = path.clone();
                let history_path = path.clone();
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
                    IntMenuItem::action("ctx-file-edit", translate("context.open_in_editor"))
                        .with_icon("icons/ui/file.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.open_project_file_tab(edit_path.clone(), cx);
                        })),
                    IntMenuItem::action(
                        "ctx-file-history",
                        translate("commit_details.file_history"),
                    )
                    .with_icon("icons/ui/history.svg")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.set_commit_log_path_filter(Some(history_path.clone()), cx);
                    })),
                    IntMenuItem::Separator,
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
                            this.modals.pending_confirm = Some(PendingConfirm::DiscardFile {
                                path: rollback_path.clone(),
                                is_untracked: untracked,
                            });
                            cx.notify();
                        })),
                ]
            }
            ContextMenuTarget::ProjectFs { rel_path, is_dir } => {
                let is_root = rel_path.is_empty();
                let dir_target = if *is_dir {
                    rel_path.clone()
                } else {
                    rel_path
                        .rsplit_once('/')
                        .map(|(p, _)| p.to_string())
                        .unwrap_or_default()
                };
                let new_file_dir = dir_target.clone();
                let new_folder_dir = dir_target;
                let rename_rel = rel_path.clone();
                let delete_rel = rel_path.clone();
                let copy_rel = rel_path.clone();
                let entry_is_dir = *is_dir;
                let mut out = vec![
                    IntMenuItem::action("ctx-proj-new-file", translate("context.new_file"))
                        .with_icon("icons/ui/plus.svg")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.open_text_prompt(
                                crate::workbench::PendingTextPrompt::NewProjectFile {
                                    parent_dir: new_file_dir.clone(),
                                },
                                window,
                                cx,
                            );
                        })),
                    IntMenuItem::action("ctx-proj-new-folder", translate("context.new_folder"))
                        .with_icon("icons/ui/folder.svg")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.open_text_prompt(
                                crate::workbench::PendingTextPrompt::NewProjectFolder {
                                    parent_dir: new_folder_dir.clone(),
                                },
                                window,
                                cx,
                            );
                        })),
                ];
                if !is_root {
                    out.push(IntMenuItem::Separator);
                    out.push(
                        IntMenuItem::action("ctx-proj-rename", translate("context.rename"))
                            .with_icon("icons/ui/file.svg")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.context_menu = None;
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::RenameProjectEntry {
                                        old_rel: rename_rel.clone(),
                                        is_dir: entry_is_dir,
                                    },
                                    window,
                                    cx,
                                );
                            })),
                    );
                    out.push(
                        IntMenuItem::action("ctx-proj-copy-path", translate("context.copy_path"))
                            .with_icon("icons/ui/file.svg")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.copy_to_clipboard(copy_rel.clone(), cx);
                            })),
                    );
                    out.push(IntMenuItem::Separator);
                    out.push(
                        IntMenuItem::action("ctx-proj-delete", translate("context.delete"))
                            .with_icon("icons/ui/trash.svg")
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.modals.pending_confirm =
                                    Some(PendingConfirm::DeleteProjectEntry {
                                        rel_path: delete_rel.clone(),
                                        is_dir: entry_is_dir,
                                    });
                                cx.notify();
                            })),
                    );
                }
                out
            }
            ContextMenuTarget::WelcomeProject { repo_path } => {
                let mut out: Vec<IntMenuItem> = Vec::new();
                let open_path = std::path::PathBuf::from(&repo_path);
                let current_group = self.state.group_for_repo(repo_path).map(str::to_string);
                out.push(
                    IntMenuItem::action("ctx-welcome-open", translate("project.open_repo"))
                        .with_icon("icons/ui/folder.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.open_recent_repository(open_path.clone(), cx);
                        })),
                );
                if !self.state.project_groups.is_empty() {
                    out.push(IntMenuItem::Separator);
                    for (g_idx, grp) in self.state.project_groups.iter().enumerate() {
                        let g_name = grp.name.clone();
                        let target_repo = repo_path.clone();
                        let is_assigned = current_group
                            .as_deref()
                            .is_some_and(|c| c.eq_ignore_ascii_case(&g_name));
                        let label = if is_assigned {
                            format!("✓ {}: {}", translate("project.move_to_group"), g_name)
                        } else {
                            format!("{}: {}", translate("project.move_to_group"), g_name)
                        };
                        out.push(
                            IntMenuItem::action(format!("ctx-welcome-grp-{g_idx}"), label)
                                .with_icon("icons/ui/folder.svg")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.assign_repo_to_group(&target_repo, Some(&g_name), cx);
                                })),
                        );
                    }
                    if current_group.is_some() {
                        let target_repo = repo_path.clone();
                        out.push(
                            IntMenuItem::action(
                                "ctx-welcome-ungroup",
                                format!(
                                    "{}: {}",
                                    translate("project.move_to_group"),
                                    translate("project.ungrouped")
                                ),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.assign_repo_to_group(&target_repo, None, cx);
                                },
                            )),
                        );
                    }
                }
                out.push(IntMenuItem::Separator);
                out.push(
                    IntMenuItem::action("ctx-welcome-new-grp", translate("project.new_group"))
                        .with_icon("icons/ui/plus.svg")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.context_menu = None;
                            this.open_text_prompt(
                                crate::workbench::PendingTextPrompt::NewProjectGroup,
                                window,
                                cx,
                            );
                        })),
                );
                let rm_repo = repo_path.clone();
                out.push(
                    IntMenuItem::action("ctx-welcome-rm", translate("project.remove_recent"))
                        .with_icon("icons/ui/trash.svg")
                        .danger()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.remove_recent_repository(&rm_repo, cx);
                        })),
                );
                out
            }
            ContextMenuTarget::WelcomeGroup { group_name } => {
                let rename_name = group_name.clone();
                let delete_name = group_name.clone();
                vec![
                    IntMenuItem::action("ctx-grp-rename", translate("project.rename_group"))
                        .with_icon("icons/ui/edit.svg")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.open_text_prompt(
                                crate::workbench::PendingTextPrompt::RenameProjectGroup {
                                    old_name: rename_name.clone(),
                                },
                                window,
                                cx,
                            );
                        })),
                    IntMenuItem::Separator,
                    IntMenuItem::action("ctx-grp-delete", translate("project.delete_group"))
                        .with_icon("icons/ui/trash.svg")
                        .danger()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.delete_project_group(&delete_name, cx);
                        })),
                ]
            }
            ContextMenuTarget::EditorTab { tab } => {
                let total_closable = self.center_tabs.diffs.len()
                    + self.center_tabs.files.len()
                    + self.center_tabs.terminals.len();
                let is_closable = !matches!(tab, crate::workbench::CenterTab::GitLog);
                let has_other_closable = if is_closable {
                    total_closable > 1
                } else {
                    total_closable > 0
                };
                let (left_closable, right_closable) = self.center_tab_side_counts(tab);
                let tab_close = tab.clone();
                let tab_close_others = tab.clone();
                let tab_close_left = tab.clone();
                let tab_close_right = tab.clone();

                let mut out: Vec<IntMenuItem> = vec![
                    IntMenuItem::action("ctx-tab-close", translate("context.close_tab"))
                        .with_shortcut("Ctrl+F4")
                        .disabled(!is_closable)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            match &tab_close {
                                crate::workbench::CenterTab::Diff(key) => {
                                    this.close_center_diff_tab(key, cx);
                                }
                                crate::workbench::CenterTab::File(rel_path) => {
                                    this.close_center_file_tab(rel_path, cx);
                                }
                                crate::workbench::CenterTab::Terminal(term_id) => {
                                    this.close_center_terminal_tab(term_id, cx);
                                }
                                crate::workbench::CenterTab::GitLog => {}
                            }
                        })),
                    IntMenuItem::action(
                        "ctx-tab-close-others",
                        translate("context.close_other_tabs"),
                    )
                    .disabled(!has_other_closable)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.close_other_center_tabs(&tab_close_others, cx);
                    })),
                    IntMenuItem::action("ctx-tab-close-left", translate("context.close_tabs_left"))
                        .disabled(left_closable == 0)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.close_center_tabs_to_left(&tab_close_left, cx);
                        })),
                    IntMenuItem::action(
                        "ctx-tab-close-right",
                        translate("context.close_tabs_right"),
                    )
                    .disabled(right_closable == 0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.close_center_tabs_to_right(&tab_close_right, cx);
                    })),
                    IntMenuItem::action("ctx-tab-close-all", translate("context.close_all_tabs"))
                        .disabled(total_closable == 0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            this.close_all_center_tabs(cx);
                        })),
                ];

                if let crate::workbench::CenterTab::Diff(diff_key) = tab {
                    let key_separate = diff_key.clone();
                    out.push(IntMenuItem::Separator);
                    out.push(
                        IntMenuItem::action(
                            "ctx-tab-separate-window",
                            translate("context.show_diff_separate_window"),
                        )
                        .with_icon("icons/ui/external.svg")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            if this.center_tabs.active
                                != crate::workbench::CenterTab::Diff(key_separate.clone())
                            {
                                this.activate_center_diff_tab(key_separate.clone(), cx);
                            }
                            this.open_diff_in_separate_window(cx);
                        })),
                    );
                }

                out.push(IntMenuItem::Separator);
                out.push(
                    IntMenuItem::action(
                        "ctx-tab-configure",
                        translate("context.configure_editor_tabs"),
                    )
                    .with_icon("icons/ui/settings.svg")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.open_settings_at(crate::workbench::SettingsCategory::Editor, cx);
                    })),
                );

                let rel_path_opt: Option<String> = match tab {
                    crate::workbench::CenterTab::Diff(key) => {
                        if self.center_tabs.active == *tab {
                            match &self.diff_data.source {
                                crate::workbench::DiffSource::WorkingFile { path, .. }
                                | crate::workbench::DiffSource::CommitFile { path, .. } => {
                                    Some(path.clone())
                                }
                                crate::workbench::DiffSource::None => Some(key.path().to_string()),
                            }
                        } else {
                            Some(key.path().to_string())
                        }
                    }
                    crate::workbench::CenterTab::File(rel_path) => Some(rel_path.clone()),
                    crate::workbench::CenterTab::GitLog
                    | crate::workbench::CenterTab::Terminal(_) => None,
                };

                if let Some(rel_path) = rel_path_opt {
                    let copy_path = rel_path;
                    out.push(IntMenuItem::Separator);
                    out.push(
                        IntMenuItem::action("ctx-tab-copy-path", translate("context.copy_path"))
                            .with_icon("icons/ui/file.svg")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.copy_to_clipboard(copy_path.clone(), cx);
                            })),
                    );
                }
                out.push(
                    IntMenuItem::action(
                        "ctx-tab-open-in-fm",
                        translate("context.open_in_file_manager"),
                    )
                    .with_icon("icons/ui/folder.svg")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.open_repo_root_in_file_manager(cx);
                    })),
                );

                out
            }
            ContextMenuTarget::MarkdownBlock {
                plain_text,
                markdown_source,
            } => {
                let plain_copy = plain_text.clone();
                let src_copy = markdown_source.clone();
                vec![
                    IntMenuItem::action("ctx-md-copy-text", translate("markdown.copy_block_text"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.copy_to_clipboard(plain_copy.clone(), cx);
                            cx.notify();
                        })),
                    IntMenuItem::action(
                        "ctx-md-copy-source",
                        translate("markdown.copy_markdown_source"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.copy_to_clipboard(src_copy.clone(), cx);
                        cx.notify();
                    })),
                ]
            }
            ContextMenuTarget::DiffGutter => {
                vec![
                    IntMenuItem::action("ctx-diff-gutter-blame", translate("diff.settings.blame"))
                        .checked(Some(self.diff_opts.show_blame))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            this.diff_opts.show_blame = !this.diff_opts.show_blame;
                            this.load_diff_blame_if_needed(cx);
                            cx.notify();
                        })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-separate",
                        translate("diff.settings.separate_window"),
                    )
                    .with_icon("icons/ui/external.svg")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.open_diff_in_separate_window(cx);
                    })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-all-files",
                        translate("diff.settings.all_files"),
                    )
                    .checked(Some(self.diff_opts.all_files_mode))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.toggle_diff_all_files_mode(cx);
                    })),
                    IntMenuItem::Separator,
                    IntMenuItem::action(
                        "ctx-diff-gutter-ignore-ws",
                        translate("diff.ignore_whitespaces"),
                    )
                    .checked(Some(self.diff_data.options.ignore_whitespace))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_data.options.ignore_whitespace =
                            !this.diff_data.options.ignore_whitespace;
                        this.recompute_diff();
                        this.sync_continuous_diff_state(cx);
                        cx.notify();
                    })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-word-hl",
                        translate("diff.highlight_words"),
                    )
                    .checked(Some(
                        self.diff_opts.highlight_mode == crate::workbench::DiffHighlightMode::Words,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_opts.highlight_mode = match this.diff_opts.highlight_mode {
                            crate::workbench::DiffHighlightMode::Words => {
                                crate::workbench::DiffHighlightMode::Lines
                            }
                            _ => crate::workbench::DiffHighlightMode::Words,
                        };
                        cx.notify();
                    })),
                    IntMenuItem::Separator,
                    IntMenuItem::action(
                        "ctx-diff-gutter-show-ws",
                        translate("diff.settings.show_whitespaces"),
                    )
                    .checked(Some(self.diff_opts.show_whitespaces))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_opts.show_whitespaces = !this.diff_opts.show_whitespaces;
                        cx.notify();
                    })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-line-nums",
                        translate("diff.settings.show_line_numbers"),
                    )
                    .checked(Some(self.diff_opts.show_line_numbers))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_opts.show_line_numbers = !this.diff_opts.show_line_numbers;
                        cx.notify();
                    })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-indent-guides",
                        translate("diff.settings.indent_guides"),
                    )
                    .checked(Some(self.diff_opts.show_indent_guides))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_opts.show_indent_guides = !this.diff_opts.show_indent_guides;
                        cx.notify();
                    })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-soft-wrap",
                        translate("diff.settings.soft_wrap"),
                    )
                    .checked(Some(self.diff_opts.soft_wrap))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_opts.soft_wrap = !this.diff_opts.soft_wrap;
                        cx.notify();
                    })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-syntax",
                        translate("diff.settings.highlighting_level"),
                    )
                    .checked(Some(self.diff_opts.show_syntax))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_opts.show_syntax = !this.diff_opts.show_syntax;
                        cx.notify();
                    })),
                    IntMenuItem::action(
                        "ctx-diff-gutter-breadcrumbs",
                        translate("diff.settings.breadcrumbs"),
                    )
                    .checked(Some(self.diff_opts.show_breadcrumbs))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        this.diff_opts.show_breadcrumbs = !this.diff_opts.show_breadcrumbs;
                        cx.notify();
                    })),
                ]
            }
        };

        IntContextMenu::new("graft-context-menu", p)
            .position(menu.left_px, menu.top_px)
            .min_width(if items.len() > 10 { 260.0 } else { 220.0 })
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
            .bottom(p.s(34.0))
            .right(p.s(52.0))
            .child(el)
            .into_any_element()
    }

    /// IntelliJ IDEA Commit Options floating popover anchored beside the left Commit island (`⚙`).
    pub(crate) fn render_commit_options_popover(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let card_w = p.s_f32(328.0);
        let margin = p.s_f32(12.0);
        // `self.shell.docks.left_width_px` is already in unscaled window pixels; only scale stripe & gap.
        let desired_left = p.s_f32(graft_ui_shell::STRIPE_WIDTH_PX as f32)
            + self.shell.docks.left_width_px as f32
            + p.s_f32(10.0);
        let left = desired_left
            .min((vp_w - card_w - margin).max(margin))
            .max(margin);
        let desired_bottom = p.s_f32(graft_ui_shell::STATUS_BAR_HEIGHT_PX as f32 + 12.0);
        let max_h = (vp_h - desired_bottom - margin).clamp(p.s_f32(220.0), p.s_f32(460.0));

        let signoff_state = if self.commit_composer.signoff {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let gpg_state = if self.settings.commit_gpg_sign {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let run_hooks_state = if !self.commit_composer.no_verify {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let check_todo_state = if self.settings.commit_check_todo {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let check_line_len_state = if self.settings.commit_check_line_length {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let author_has_text = !self
            .commit_composer
            .author_input
            .read(cx)
            .value()
            .trim()
            .is_empty();

        let section_header = |title: String| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(p.s(8.0))
                .child(
                    div()
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_secondary))
                        .whitespace_nowrap()
                        .child(title),
                )
                .child(div().flex_1().h(px(1.0)).bg(rgb(t.hairline_border)))
        };

        let card = div()
            .id("commit-options-popover")
            .occlude()
            .w(px(card_w))
            .max_h(px(max_h))
            .rounded(p.s(graft_ui_shell::OVERLAY_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(p.overlay_shadow())
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("commit-options-popover-scroll")
                    .w_full()
                    .max_h(px(max_h))
                    .px(p.s(16.0))
                    .py(p.s(14.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(14.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(p.s(10.0))
                            .child(section_header(translate("changes.opt_section_git")))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .child(
                                        div()
                                            .text_size(p.font(13.0))
                                            .text_color(rgb(t.text_primary))
                                            .whitespace_nowrap()
                                            .child(translate("changes.opt_author")),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            IntTextField::new("input-commit-author", p)
                                                .compact()
                                                .focused(
                                                    self.commit_composer
                                                        .author_input
                                                        .focus_handle(cx)
                                                        .is_focused(window),
                                                )
                                                .clearable(
                                                    author_has_text,
                                                    cx.listener(|this, _, window, cx| {
                                                        this.commit_composer.author_input.update(
                                                            cx,
                                                            |input, cx| {
                                                                input.set_value("", window, cx);
                                                            },
                                                        );
                                                        cx.notify();
                                                    }),
                                                )
                                                .input(&self.commit_composer.author_input),
                                        ),
                                    ),
                            )
                            .child(
                                IntCheckbox::new("chk-opt-signoff", signoff_state, p)
                                    .label(translate("changes.commit_signoff"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.commit_composer.signoff =
                                            !this.commit_composer.signoff;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IntCheckbox::new("chk-opt-gpg-sign", gpg_state, p)
                                    .label(translate("changes.commit_gpg_sign"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.commit_gpg_sign =
                                            !this.settings.commit_gpg_sign;
                                        this.persist_settings();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IntCheckbox::new("chk-opt-run-hooks", run_hooks_state, p)
                                    .label(translate("changes.opt_run_hooks"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.commit_composer.no_verify =
                                            !this.commit_composer.no_verify;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(p.s(10.0))
                            .child(section_header(translate("changes.opt_section_checks")))
                            .child(
                                IntCheckbox::new("chk-opt-check-todo", check_todo_state, p)
                                    .label(translate("changes.opt_check_todo"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.commit_check_todo =
                                            !this.settings.commit_check_todo;
                                        this.persist_settings();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IntCheckbox::new("chk-opt-check-line-len", check_line_len_state, p)
                                    .label(translate("changes.opt_check_line_length"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings.commit_check_line_length =
                                            !this.settings.commit_check_line_length;
                                        this.persist_settings();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .pt(p.s(10.0))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .child(
                                IntLink::new(
                                    "link-commit-open-settings",
                                    translate("changes.open_in_settings"),
                                    p,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.commit_composer.options_open = false;
                                        this.open_settings_at(SettingsCategory::Git, cx);
                                    },
                                )),
                            ),
                    )
                    .overflow_scrollbar(),
            );

        deferred(
            IntPopoverBackdrop::new("commit-options-popover-backdrop")
                .on_dismiss(cx.listener(|this, _, _, cx| {
                    this.commit_composer.options_open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .absolute()
                        .left(px(left))
                        .bottom(px(desired_bottom))
                        .child(card),
                ),
        )
        .with_priority(4)
        .into_any_element()
    }
}

/// Compute a screen position for the Git Blame hover popover that keeps the card inside the
/// viewport AND never covers the hovered blame row (flips cleanly above the row near the bottom).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_blame_popover_position(
    left_px: f32,
    anchor_y: f32,
    row_height_px: f32,
    card_w: f32,
    card_h: f32,
    vp_w: f32,
    vp_h: f32,
    margin: f32,
) -> (f32, f32) {
    let left = left_px
        .min((vp_w - card_w - margin).max(margin))
        .max(margin);
    let clearance = (row_height_px * 0.65).max(12.0) + 6.0;
    let below_top = anchor_y + clearance;
    let top = if below_top + card_h + margin <= vp_h {
        below_top
    } else {
        (anchor_y - card_h - clearance).max(margin)
    };
    (left, top)
}

impl GraftWindow {
    /// Interactive IntelliJ-style Git Blame hover popover (auto-dismissing on leave,
    /// positioned off the hovered blame row, with click-to-jump commit link and copy actions).
    pub(crate) fn render_blame_popover(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(pop) = self.blame_hover.popover.as_ref() else {
            return div().into_any_element();
        };
        let t = p.tokens;
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let card_w = p.s_f32(460.0);
        let card_h = p.s_f32(220.0);
        let margin = p.s_f32(12.0);
        let (left, top) = compute_blame_popover_position(
            pop.left_px,
            pop.anchor_y,
            pop.row_height_px,
            card_w,
            card_h,
            vp_w,
            vp_h,
            margin,
        );

        let author_line = if pop.author_email.is_empty() {
            format!("Author: {}", pop.author)
        } else {
            format!("Author: {} {}", pop.author, pop.author_email)
        };
        let date_line = format!("Date: {}", pop.date_str);
        let path_line = format!("Path: {}", pop.path);
        let summary_display = {
            let clean = pop.summary.trim().replace(['\r', '\n'], " ");
            let mut chars = clean.chars();
            let head: String = chars.by_ref().take(120).collect();
            if chars.next().is_some() {
                format!("{head}…")
            } else {
                head
            }
        };

        let has_commit = GraftWindow::is_valid_blame_commit_oid(&pop.oid);
        let oid_jump = pop.oid.clone();
        let oid_copy = pop.oid.clone();
        let path_jump = (!pop.path.is_empty()).then(|| pop.path.clone());
        let author_copy = if pop.author_email.is_empty() {
            pop.author.clone()
        } else {
            format!("{} {}", pop.author, pop.author_email)
        };
        let date_copy = pop.date_str.clone();
        let path_copy = pop.path.clone();
        let summary_copy = pop.summary.clone();

        // Render via IntPopoverCard in non-occluding mode so dragging splitters/scrollbars and
        // clicking blame gutter rows never conflict with an active blame tooltip.
        let content = div()
            .id("blame-popover-body")
            .w_full()
            .px(p.s(8.0))
            .py(p.s(8.0))
            .flex()
            .flex_col()
            .gap(p.s(2.0))
            .font_family(p.ui_font.clone())
            .text_size(p.font(12.0))
            .line_height(p.s(16.0))
            .text_color(rgb(t.text_primary))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_blame_popover_hovered(*hovered, cx);
            }))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(p.s(4.0))
                    .child(
                        div()
                            .id("blame-pop-oid")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(p.s(4.0))
                            .rounded(p.s(4.0))
                            .px(p.s(6.0))
                            .py(p.s(3.0))
                            .when(has_commit, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.jump_to_commit_from_blame(
                                            oid_jump.clone(),
                                            path_jump.clone(),
                                            cx,
                                        );
                                    }))
                            })
                            .child("commit")
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .font_family(p.mono_font.clone())
                                    .text_color(rgb(t.link))
                                    .child(pop.oid.clone()),
                            ),
                    )
                    .when(has_commit, |row| {
                        row.child(
                            IntButton::new(
                                "blame-pop-copy-oid",
                                translate("diff.blame.copy_hash"),
                                p,
                            )
                            .variant(IntButtonVariant::Ghost)
                            .compact()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.copy_to_clipboard_silent(oid_copy.clone(), cx);
                                },
                            )),
                        )
                    }),
            )
            .child(
                div()
                    .id("blame-pop-author")
                    .w_full()
                    .flex()
                    .items_center()
                    .rounded(p.s(4.0))
                    .px(p.s(6.0))
                    .py(p.s(3.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_to_clipboard_silent(author_copy.clone(), cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(author_line),
                    ),
            )
            .child(
                div()
                    .id("blame-pop-date")
                    .w_full()
                    .flex()
                    .items_center()
                    .rounded(p.s(4.0))
                    .px(p.s(6.0))
                    .py(p.s(3.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_to_clipboard_silent(date_copy.clone(), cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(date_line),
                    ),
            )
            .when(!pop.path.is_empty(), |el| {
                el.child(
                    div()
                        .id("blame-pop-path")
                        .w_full()
                        .flex()
                        .items_center()
                        .rounded(p.s(4.0))
                        .px(p.s(6.0))
                        .py(p.s(3.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_to_clipboard_silent(path_copy.clone(), cx);
                        }))
                        .child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(path_line),
                        ),
                )
            })
            .when(!summary_display.is_empty(), |el| {
                el.child(
                    div()
                        .w_full()
                        .my(p.s(3.0))
                        .h(px(1.0))
                        .bg(rgb(t.popup_border)),
                )
                .child(
                    div()
                        .id("blame-pop-summary")
                        .w_full()
                        .rounded(p.s(4.0))
                        .px(p.s(6.0))
                        .py(p.s(3.0))
                        .overflow_hidden()
                        .text_color(rgb(t.text_bright))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_to_clipboard_silent(summary_copy.clone(), cx);
                        }))
                        .child(summary_display),
                )
            });

        IntPopoverCard::new("blame-popover-card", p)
            .width(460.0)
            .screen_position(left, top)
            .non_occluding()
            .advertiser(translate("diff.blame.click_hint"))
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.dismiss_blame_popover(cx);
            }))
            .child(content)
            .into_any_element()
    }

    /// IntelliJ IDEA-style "Show All Open Tabs" overflow dropdown pinned to the right
    /// of the center editor tab bar so every open Diff, File, and Terminal tab is reachable
    /// in one click even when dozens of tabs are open.
    pub(crate) fn render_center_tabs_overflow_popover(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let right_dock_w = if self.shell.active_right_panel.is_some() {
            p.s_f32(self.shell.docks.right_width_px as f32) + p.s_f32(48.0)
        } else {
            p.s_f32(48.0)
        };
        let card_w = p.s_f32(300.0);
        let left = (vp_w - right_dock_w - card_w - p.s_f32(8.0)).max(p.s_f32(12.0));
        let top = p.s_f32(graft_ui_shell::TOOLBAR_HEIGHT_PX as f32)
            + p.s_f32(graft_ui_shell::PANEL_HEADER_HEIGHT_PX as f32)
            + p.s_f32(6.0);

        let mut rows: Vec<AnyElement> = Vec::new();
        let git_log_active = self.center_tabs.active == crate::workbench::CenterTab::GitLog;
        rows.push(
            IntListRow::new("overflow-tab-git-log", p)
                .height(26)
                .selected(git_log_active, true)
                .leading(p.icon(
                    "icons/ui/stripe/git_log_20x20.svg",
                    IconSize::Sm,
                    if git_log_active {
                        t.accent
                    } else {
                        t.text_muted
                    },
                ))
                .label(translate("panel.git_log"))
                .label_weight(if git_log_active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.center_tabs.tab_overflow_open = false;
                    this.center_tabs.active = crate::workbench::CenterTab::GitLog;
                    this.diff_data.compare_labels = None;
                    this.clear_diff_hunk_status();
                    this.shell
                        .set_active_pane(crate::workbench::commit_log_pane_id_for(
                            this.shell.git_log_placement,
                        ));
                    cx.notify();
                }))
                .into_any_element(),
        );

        let total_overflow_tabs = (self.center_tabs.diffs.len()
            + self.center_tabs.files.len()
            + self.center_tabs.terminals.len())
        .max(1);
        let tab_scroll_frac = |flat_idx: usize| -> f32 {
            if total_overflow_tabs <= 1 {
                0.0
            } else {
                (flat_idx as f32) / ((total_overflow_tabs - 1) as f32)
            }
        };

        for (idx, tab) in self.center_tabs.diffs.iter().enumerate() {
            let is_active =
                self.center_tabs.active == crate::workbench::CenterTab::Diff(tab.key.clone());
            let key_activate = tab.key.clone();
            let key_close = tab.key.clone();
            let scroll_frac = tab_scroll_frac(idx);
            let sub = match &tab.key {
                crate::workbench::DiffTabKey::WorkingFile { path } => path.clone(),
                crate::workbench::DiffTabKey::CommitFile {
                    oid,
                    parent_oid,
                    path,
                } => match parent_oid {
                    Some(p_oid) => format!(
                        "{}..{} · {path}",
                        &p_oid[..p_oid.len().min(7)],
                        &oid[..oid.len().min(7)]
                    ),
                    None => format!("{} · {path}", &oid[..oid.len().min(7)]),
                },
            };
            rows.push(
                IntListRow::new(format!("overflow-tab-diff-{idx}"), p)
                    .height(26)
                    .selected(is_active, true)
                    .leading(p.icon(
                        "icons/ui/diff.svg",
                        IconSize::Sm,
                        if is_active {
                            t.git_modified
                        } else {
                            t.text_muted
                        },
                    ))
                    .label(tab.title.clone())
                    .secondary(sub)
                    .trailing(
                        IntIconButton::new(
                            format!("overflow-tab-diff-close-{idx}"),
                            "icons/ui/close.svg",
                            p,
                        )
                        .toolbar()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_center_diff_tab(&key_close, cx);
                            if this.center_tabs.diffs.is_empty()
                                && this.center_tabs.files.is_empty()
                                && this.center_tabs.terminals.is_empty()
                            {
                                this.center_tabs.tab_overflow_open = false;
                            }
                        })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.center_tabs.tab_overflow_open = false;
                        this.activate_center_diff_tab(key_activate.clone(), cx);
                        this.scroll_center_tabs_to_fraction(scroll_frac);
                    }))
                    .into_any_element(),
            );
        }

        let file_tab_offset = self.center_tabs.diffs.len();
        for (idx, tab) in self.center_tabs.files.iter().enumerate() {
            let is_active =
                self.center_tabs.active == crate::workbench::CenterTab::File(tab.rel_path.clone());
            let path_activate = tab.rel_path.clone();
            let path_close = tab.rel_path.clone();
            let scroll_frac = tab_scroll_frac(file_tab_offset + idx);
            let sub = tab.rel_path.clone();
            rows.push(
                IntListRow::new(format!("overflow-tab-file-{idx}"), p)
                    .height(26)
                    .selected(is_active, true)
                    .leading(p.icon(
                        "icons/ui/file.svg",
                        IconSize::Sm,
                        if is_active { t.accent } else { t.text_muted },
                    ))
                    .label(tab.title.clone())
                    .secondary(sub)
                    .trailing(
                        IntIconButton::new(
                            format!("overflow-tab-file-close-{idx}"),
                            "icons/ui/close.svg",
                            p,
                        )
                        .toolbar()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_center_file_tab(&path_close, cx);
                            if this.center_tabs.diffs.is_empty()
                                && this.center_tabs.files.is_empty()
                                && this.center_tabs.terminals.is_empty()
                            {
                                this.center_tabs.tab_overflow_open = false;
                            }
                        })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.center_tabs.tab_overflow_open = false;
                        this.activate_center_file_tab(path_activate.clone(), cx);
                        this.scroll_center_tabs_to_fraction(scroll_frac);
                    }))
                    .into_any_element(),
            );
        }

        let term_tab_offset = file_tab_offset + self.center_tabs.files.len();
        for (idx, tab) in self.center_tabs.terminals.iter().enumerate() {
            let is_active =
                self.center_tabs.active == crate::workbench::CenterTab::Terminal(tab.id.clone());
            let id_activate = tab.id.clone();
            let id_close = tab.id.clone();
            let scroll_frac = tab_scroll_frac(term_tab_offset + idx);
            let (icon_path, icon_color) = Self::agent_preset_icon(tab.preset, p);
            rows.push(
                IntListRow::new(format!("overflow-tab-term-{idx}"), p)
                    .height(26)
                    .selected(is_active, true)
                    .leading(p.icon(icon_path, IconSize::Sm, icon_color))
                    .label(tab.title.clone())
                    .trailing(
                        IntIconButton::new(
                            format!("overflow-tab-term-close-{idx}"),
                            "icons/ui/close.svg",
                            p,
                        )
                        .toolbar()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_center_terminal_tab(&id_close, cx);
                            if this.center_tabs.diffs.is_empty()
                                && this.center_tabs.files.is_empty()
                                && this.center_tabs.terminals.is_empty()
                            {
                                this.center_tabs.tab_overflow_open = false;
                            }
                        })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.center_tabs.tab_overflow_open = false;
                        this.center_tabs.active =
                            crate::workbench::CenterTab::Terminal(id_activate.clone());
                        this.shell
                            .set_active_pane(graft_ui_shell::ActivePane::DiffOrMerge);
                        if let Some(t) = this
                            .center_tabs
                            .terminals
                            .iter()
                            .find(|t| t.id == id_activate)
                        {
                            t.focus(window, cx);
                        }
                        this.scroll_center_tabs_to_fraction(scroll_frac);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(p.s(10.0))
                    .py(p.s(6.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .text_size(p.font(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.text_muted))
                    .child(translate("center_tabs.open_tabs_title")),
            )
            .child(
                div()
                    .id("center-tabs-overflow-list")
                    .w_full()
                    .max_h(p.s(320.0))
                    .p(p.s(4.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(1.0))
                    .children(rows)
                    .overflow_scrollbar(),
            );

        IntPopoverCard::new("center-tabs-overflow-popover", p)
            .width(300.0)
            .screen_position(left, top)
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.center_tabs.tab_overflow_open = false;
                cx.notify();
            }))
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod blame_popover_tests {
    use super::compute_blame_popover_position;

    #[test]
    fn blame_popover_places_below_row_without_covering_hovered_line() {
        let (left, top) =
            compute_blame_popover_position(200.0, 300.0, 20.0, 460.0, 220.0, 1440.0, 900.0, 12.0);
        assert_eq!(left, 200.0);
        assert!(
            top > 300.0 + 12.0,
            "expected popover cleanly below hovered row y=300, got top={top}"
        );
    }

    #[test]
    fn blame_popover_flips_above_row_near_bottom_edge_instead_of_overlapping() {
        let (_, top) =
            compute_blame_popover_position(200.0, 820.0, 20.0, 460.0, 220.0, 1440.0, 900.0, 12.0);
        assert!(
            top + 220.0 < 820.0 - 12.0,
            "expected popover flipped cleanly above hovered row y=820, got top={top}"
        );
    }
}
