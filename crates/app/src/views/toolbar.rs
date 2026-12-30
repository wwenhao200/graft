// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::component::TitleBar;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::{AppLocale, translate};
use graft_theme_intui::IntUiMode;
use graft_ui_shell::components::{
    IconSize, IntBadge, IntIconButton, IntListRow, IntPopoverCard, IntTextField, IntUiPalette,
    IntWorktreeBadge, ScrollableElement,
};
use graft_ui_shell::keymap::speed_search_matches;
use graft_ui_shell::{ActivePane, GitLogPlacement, STRIPE_WIDTH_PX, TOOLBAR_HEIGHT_PX, ToolPanel};
use std::path::{Path, PathBuf};

/// Compare two repository paths cleanly (case-insensitive & slash-normalized on Windows).
pub(crate) fn same_repo_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy();
        let trimmed = s.trim().trim_end_matches(['/', '\\']);
        #[cfg(target_os = "windows")]
        {
            trimmed.replace('\\', "/").to_ascii_lowercase()
        }
        #[cfg(not(target_os = "windows"))]
        {
            trimmed.to_string()
        }
    };
    norm(a) == norm(b)
}

/// Compute IntelliJ New UI 2-letter project monogram (e.g. `graft-demo` -> `GD`, `graft` -> `GR`).
pub(crate) fn project_monogram(repo_name: &str) -> String {
    let parts: Vec<&str> = repo_name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        let a = parts[0].chars().next().unwrap_or('G');
        let b = parts[1].chars().next().unwrap_or('R');
        format!("{a}{b}").to_uppercase()
    } else {
        let mut chars = repo_name.chars().filter(|c| c.is_alphanumeric());
        let a = chars.next().unwrap_or('G');
        let b = chars.next().unwrap_or('R');
        format!("{a}{b}").to_uppercase()
    }
}

/// Deterministic accent hue for a project monogram badge (shared by Toolbar & Welcome).
pub(crate) fn project_monogram_bg(name: &str, p: &IntUiPalette) -> u32 {
    let lanes = &p.tokens.dag_lanes;
    let hash = name.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    lanes[hash % lanes.len()]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProjectPickerItem {
    NewRepo,
    OpenRepo,
    CloneRepo,
    AllProjects,
    CurrentRepo,
    OpenRecent(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BranchPickerItem {
    Pull,
    Commit,
    Push,
    NewBranch,
    CheckoutRevision,
    Branch(String),
    Worktree(usize),
    Tag(String),
}

impl GraftWindow {
    /// Merged IntelliJ Islands client-side TitleBar + 40px Main Toolbar.
    pub(crate) fn render_toolbar(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let has_repo = self.has_valid_repo;
        let repo_name = if has_repo {
            self.repo_root
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("graft")
                .to_string()
        } else {
            translate("project.no_repo")
        };
        let branch_label = self
            .shell
            .status
            .active_branch
            .clone()
            .unwrap_or_else(|| "detached".to_string());
        let wt_count = self.shell.status.worktree_count;
        let theme_icon = match self.settings.theme_mode {
            IntUiMode::Dark => "icons/ui/sun.svg",
            IntUiMode::Light => "icons/ui/moon.svg",
        };
        let locale_label = match self.settings.locale {
            AppLocale::En => "中文",
            AppLocale::ZhCn => "EN",
        };
        let sep = || {
            div()
                .w(px(1.0))
                .h(p.s(16.0))
                .mx(p.s(4.0))
                .bg(rgb(t.stripe_separator))
        };
        let project_picker_active = self.project_picker.open;
        let picker_active = self.branch_picker.open;
        let bottom_dock_active = self.shell.git_log_placement == GitLogPlacement::BottomDock;
        let search_tip = format!(
            "{} ({})",
            translate("toolbar.palette"),
            if cfg!(target_os = "macos") {
                "⇧⇧ / ⌘⇧A"
            } else {
                "Shift+Shift / Ctrl+Shift+A"
            }
        );

        let monogram = project_monogram(&repo_name);
        let is_mac_fullscreen = cfg!(target_os = "macos") && window.is_fullscreen();

        TitleBar::new()
            .h(p.s(TOOLBAR_HEIGHT_PX as f32))
            .when(!cfg!(target_os = "macos"), |el| el.pl(px(0.0)))
            // In macOS native fullscreen, macOS moves the three traffic light buttons into
            // the auto-hiding system menu bar, so collapse the 80px+ traffic-light reserve.
            .when(is_mac_fullscreen, |el| el.pl(p.s(8.0)))
            .bg(rgb(t.island_frame_bg))
            .border_b_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(p.s(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(8.0))
                    .child(
                        // Left: Graft Brand Mark aligned directly over Left Stripe + JetBrains Project Widget + Branch Widget + VCS Icons
                        div()
                            .id("toolbar-left-cluster")
                            .occlude()
                            .flex()
                            .items_center()
                            .gap(p.s(2.0))
                            // Brand squircle centered over the Left Tool Window Stripe
                            .when(!cfg!(target_os = "macos"), |el| {
                                el.child(
                                    div()
                                        .w(p.s(STRIPE_WIDTH_PX as f32))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .w(p.s(22.0))
                                                .h(p.s(22.0))
                                                .rounded(p.s(6.0))
                                                .bg(rgb(t.accent))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(p.icon(
                                                    "icons/ui/graft-mark.svg",
                                                    IconSize::Sm,
                                                    t.accent_fg,
                                                )),
                                        ),
                                )
                            })
                            // JetBrains Project Switcher Widget (or clean title on Welcome Screen)
                            .child(if has_repo {
                                let badge_bg = project_monogram_bg(&repo_name, p);
                                div()
                                    .id("toolbar-project-widget")
                                    .h(p.s(28.0))
                                    .px(p.s(6.0))
                                    .rounded(p.s(6.0))
                                    .flex()
                                    .items_center()
                                    .gap(p.s(6.0))
                                    .cursor_pointer()
                                    .when(project_picker_active, |el| el.bg(rgb(t.selected_active)))
                                    .when(!project_picker_active, |el| {
                                        el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .active(move |s| s.bg(rgb(t.pressed_surface)))
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                                        window.prevent_default();
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_project_picker(cx);
                                    }))
                                    .child(
                                        div()
                                            .w(p.s(20.0))
                                            .h(p.s(20.0))
                                            .rounded(p.s(4.0))
                                            .bg(rgb(badge_bg))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(p.font(10.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(t.project_badge_fg))
                                            .child(monogram),
                                    )
                                    .child(
                                        div()
                                            .max_w(p.s(180.0))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(p.font(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text_bright))
                                            .child(repo_name),
                                    )
                                    .child(p.icon(
                                        "icons/ui/chevron-down.svg",
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .into_any_element()
                            } else {
                                div()
                                    .h(p.s(28.0))
                                    .px(p.s(6.0))
                                    .flex()
                                    .items_center()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_secondary))
                                    .child("Welcome to Graft")
                                    .into_any_element()
                            })
                            // VCS Branch & Worktree Widget + VCS actions (visible when a repository is open)
                            .when(has_repo, |el| {
                                el.child(
                                    div()
                                        .id("toolbar-repo-picker")
                                        .h(p.s(28.0))
                                        .px(p.s(7.0))
                                        .rounded(p.s(6.0))
                                        .flex()
                                        .items_center()
                                        .gap(p.s(5.0))
                                        .cursor_pointer()
                                        .when(picker_active, |el| el.bg(rgb(t.selected_active)))
                                        .when(!picker_active, |el| {
                                            el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                .active(move |s| s.bg(rgb(t.pressed_surface)))
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                                            window.prevent_default();
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_branch_picker(window, cx);
                                        }))
                                        .child(p.icon(
                                            "icons/ui/branch.svg",
                                            IconSize::Sm,
                                            t.ref_local_icon,
                                        ))
                                        .child(
                                            div()
                                                .max_w(p.s(200.0))
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_size(p.font(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(t.text_primary))
                                                .child(branch_label),
                                        )
                                        .when(wt_count > 1, |el| {
                                            el.child(IntBadge::colored(
                                                format!("{wt_count} WT"),
                                                t.badge_worktree_bg,
                                                t.badge_worktree_fg,
                                            ))
                                        })
                                        .child(p.icon(
                                            "icons/ui/chevron-down.svg",
                                            IconSize::Xs,
                                            t.icon_default,
                                        )),
                                )
                                .child(sep())
                                // Official IntelliJ Islands Main Toolbar VCS actions (28×28px, 6px radius, 16×16 icon)
                                .child(
                                    IntIconButton::new("btn-pull", "icons/ui/pull.svg", p)
                                        .main_toolbar()
                                        .icon_color(t.accent)
                                        .tooltip(translate("toolbar.update_project"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.action_pull(cx)),
                                        ),
                                )
                                .child(
                                    IntIconButton::new(
                                        "btn-commit-focus",
                                        "icons/ui/commit.svg",
                                        p,
                                    )
                                    .main_toolbar()
                                    .icon_color(t.git_added)
                                    .tooltip(translate("toolbar.commit"))
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.shell.active_left_panel = Some(ToolPanel::Commit);
                                            this.shell.set_active_pane(ActivePane::LeftDock(
                                                ToolPanel::Commit,
                                            ));
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    IntIconButton::new("btn-push", "icons/ui/push.svg", p)
                                        .main_toolbar()
                                        .icon_color(t.git_added)
                                        .tooltip(translate("toolbar.push"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.open_push_modal(cx)),
                                        ),
                                )
                                .child(
                                    IntIconButton::new("btn-fetch", "icons/ui/fetch.svg", p)
                                        .main_toolbar()
                                        .tooltip(translate("toolbar.fetch"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.action_fetch(cx)),
                                        ),
                                )
                                .child(
                                    IntIconButton::new("btn-stash", "icons/ui/stash.svg", p)
                                        .main_toolbar()
                                        .tooltip(translate("toolbar.stash"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.action_stash(cx)),
                                        ),
                                )
                                .child(
                                    IntIconButton::new("btn-refresh", "icons/ui/refresh.svg", p)
                                        .main_toolbar()
                                        .tooltip(translate("toolbar.refresh"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.reload_repo(cx)),
                                        ),
                                )
                            }),
                    )
                    .when(has_repo, |bar| {
                        bar.child(
                            // Right: Uniform 28×28px IntelliJ Islands utility cluster (workbench only)
                            div()
                                .id("toolbar-right-cluster")
                                .occlude()
                                .flex()
                                .items_center()
                                .gap(p.s(2.0))
                                .child(
                                    IntIconButton::new("btn-dock", "icons/ui/dock.svg", p)
                                        .main_toolbar()
                                        .active(bottom_dock_active)
                                        .tooltip(translate("toolbar.toggle_dock"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_git_log_placement(cx);
                                        })),
                                )
                                .child(
                                    IntIconButton::new("btn-palette", "icons/ui/search.svg", p)
                                        .main_toolbar()
                                        .active(self.palette.open)
                                        .tooltip(search_tip)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_palette(window, cx);
                                        })),
                                )
                                .child(sep())
                                .child(
                                    IntIconButton::new("btn-theme", theme_icon, p)
                                        .main_toolbar()
                                        .tooltip(translate("toolbar.theme_toggle"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.toggle_theme(cx)),
                                        ),
                                )
                                .child(
                                    IntIconButton::new("btn-locale", "icons/ui/globe.svg", p)
                                        .main_toolbar()
                                        .tooltip(format!(
                                            "{} ({locale_label})",
                                            translate("toolbar.locale_toggle")
                                        ))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_locale(window, cx);
                                        })),
                                )
                                .child(
                                    IntIconButton::new("btn-settings", "icons/ui/settings.svg", p)
                                        .main_toolbar()
                                        .active(self.settings_overlay.open)
                                        .tooltip(translate("toolbar.settings"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_settings(cx);
                                        })),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Ordered keyboard-navigable rows in the Project Switcher popover.
    pub(crate) fn project_picker_items(&self) -> Vec<ProjectPickerItem> {
        let mut items = vec![
            ProjectPickerItem::NewRepo,
            ProjectPickerItem::OpenRepo,
            ProjectPickerItem::CloneRepo,
        ];
        if self.has_valid_repo {
            items.push(ProjectPickerItem::AllProjects);
            items.push(ProjectPickerItem::CurrentRepo);
        }
        let mut grouped_keys = std::collections::HashSet::new();
        for grp in &self.state.project_groups {
            let mut members = Vec::new();
            for r in &grp.repos {
                let key = crate::config::normalize_repo_key(r);
                grouped_keys.insert(key);
                if !(self.has_valid_repo && same_repo_path(&self.repo_root, Path::new(r))) {
                    members.push(r.clone());
                }
            }
            if members.is_empty() || grp.collapsed {
                continue;
            }
            for repo_str in members {
                items.push(ProjectPickerItem::OpenRecent(repo_str));
            }
        }
        for repo_str in &self.state.recent_repos {
            let key = crate::config::normalize_repo_key(repo_str);
            if grouped_keys.contains(&key) {
                continue;
            }
            if self.has_valid_repo && same_repo_path(&self.repo_root, Path::new(repo_str)) {
                continue;
            }
            items.push(ProjectPickerItem::OpenRecent(repo_str.clone()));
        }
        items
    }

    pub(crate) fn activate_selected_project_picker_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.project_picker_items();
        if items.is_empty() {
            return;
        }
        let idx = self.project_picker.selected_idx.min(items.len() - 1);
        let item = items[idx].clone();
        match item {
            ProjectPickerItem::NewRepo => self.prompt_init_repository(cx),
            ProjectPickerItem::OpenRepo => self.prompt_open_repository(cx),
            ProjectPickerItem::CloneRepo => {
                self.project_picker.open = false;
                self.open_text_prompt(
                    crate::workbench::PendingTextPrompt::CloneRepository,
                    window,
                    cx,
                );
            }
            ProjectPickerItem::AllProjects => self.close_repository(cx),
            ProjectPickerItem::CurrentRepo => {
                self.project_picker.open = false;
                cx.notify();
            }
            ProjectPickerItem::OpenRecent(repo_str) => {
                self.open_recent_repository(PathBuf::from(repo_str), cx);
            }
        }
    }

    /// Ordered keyboard-navigable rows in the Branch & Worktree Switcher popover.
    pub(crate) fn branch_picker_items(&self) -> Vec<BranchPickerItem> {
        let q = self.branch_picker.query.trim();
        let grouped = self.workbench.grouped_branches();
        let filtered_wts: Vec<usize> = self
            .workbench
            .worktrees
            .iter()
            .enumerate()
            .filter(|(_, wt)| {
                let label = wt.branch.as_deref().unwrap_or(wt.head_oid.as_str());
                let dir = wt
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                q.is_empty() || speed_search_matches(q, label) || speed_search_matches(q, dir)
            })
            .map(|(idx, _)| idx)
            .collect();
        let filtered_local: Vec<&graft_git_core::pool::BranchInfo> = grouped
            .local
            .iter()
            .filter(|b| q.is_empty() || speed_search_matches(q, &b.name))
            .collect();
        let filtered_remote: Vec<&graft_git_core::pool::BranchInfo> = grouped
            .remote
            .iter()
            .filter(|b| q.is_empty() || speed_search_matches(q, &b.name))
            .take(30)
            .collect();
        let filtered_tags: Vec<String> = self
            .repo_data
            .tags
            .iter()
            .filter(|tag| {
                q.is_empty() || tag.to_ascii_lowercase().contains(&q.to_ascii_lowercase())
            })
            .cloned()
            .collect();

        let show_actions = q.is_empty();
        let recent_collapsed =
            self.branches_tree.popup_collapsed.contains("recent") && q.is_empty();
        let wt_collapsed = self.branches_tree.popup_collapsed.contains("worktrees") && q.is_empty();
        let local_collapsed = self.branches_tree.popup_collapsed.contains("local") && q.is_empty();
        let remote_collapsed =
            self.branches_tree.popup_collapsed.contains("remote") && q.is_empty();
        let tags_collapsed = self.branches_tree.popup_collapsed.contains("tags") && q.is_empty();

        let mut items = Vec::new();
        if show_actions {
            items.push(BranchPickerItem::Pull);
            items.push(BranchPickerItem::Commit);
            items.push(BranchPickerItem::Push);
            items.push(BranchPickerItem::NewBranch);
            items.push(BranchPickerItem::CheckoutRevision);
        }
        if !recent_collapsed {
            for b in filtered_local.iter().take(5) {
                items.push(BranchPickerItem::Branch(b.name.clone()));
            }
        }
        if !filtered_wts.is_empty() && !wt_collapsed {
            for idx in filtered_wts {
                items.push(BranchPickerItem::Worktree(idx));
            }
        }
        if !local_collapsed {
            for b in &filtered_local {
                items.push(BranchPickerItem::Branch(b.name.clone()));
            }
        }
        if !filtered_remote.is_empty() && !remote_collapsed {
            for b in &filtered_remote {
                items.push(BranchPickerItem::Branch(b.name.clone()));
            }
        }
        if !tags_collapsed {
            for tag in filtered_tags {
                items.push(BranchPickerItem::Tag(tag));
            }
        }
        items
    }

    pub(crate) fn activate_selected_branch_picker_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.branch_picker_items();
        if items.is_empty() {
            return;
        }
        let idx = self.branch_picker.selected_idx.min(items.len() - 1);
        let item = items[idx].clone();
        match item {
            BranchPickerItem::Pull => {
                self.branch_picker.open = false;
                self.action_pull(cx);
            }
            BranchPickerItem::Commit => {
                self.branch_picker.open = false;
                self.shell.active_left_panel = Some(ToolPanel::Commit);
                self.shell
                    .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
                cx.notify();
            }
            BranchPickerItem::Push => {
                self.branch_picker.open = false;
                self.open_push_modal(cx);
            }
            BranchPickerItem::NewBranch => {
                self.open_text_prompt(
                    crate::workbench::PendingTextPrompt::NewBranch { start_point: None },
                    window,
                    cx,
                );
            }
            BranchPickerItem::CheckoutRevision => {
                self.open_text_prompt(
                    crate::workbench::PendingTextPrompt::CheckoutRevision,
                    window,
                    cx,
                );
            }
            BranchPickerItem::Branch(branch_name) => {
                self.branch_picker.open = false;
                self.action_click_branch(branch_name, cx);
            }
            BranchPickerItem::Worktree(idx) => {
                self.branch_picker.open = false;
                let _ = self.switch_worktree_index(idx, cx);
                cx.notify();
            }
            BranchPickerItem::Tag(tag) => {
                self.branch_picker.open = false;
                self.action_checkout_revision(tag, cx);
            }
        }
    }

    pub(crate) fn render_project_picker_popover(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let open_shortcut = if cfg!(target_os = "macos") {
            "⌘O"
        } else {
            "Ctrl+O"
        };
        let left_x = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            76.0
        } else if cfg!(target_os = "macos") {
            8.0
        } else {
            STRIPE_WIDTH_PX as f32
        };

        let total_project_items = self.project_picker_items().len();
        let kbd_sel = if total_project_items == 0 {
            0
        } else {
            self.project_picker
                .selected_idx
                .min(total_project_items - 1)
        };
        let base_actions = 3usize + usize::from(self.has_valid_repo);
        let current_kbd_idx = if self.has_valid_repo {
            Some(base_actions)
        } else {
            None
        };
        let mut recent_kbd_idx = base_actions + usize::from(self.has_valid_repo);

        let render_picker_repo_row = |row_id: String,
                                      repo_str: String,
                                      is_current: bool,
                                      indented: bool,
                                      is_kbd_selected: bool,
                                      cx: &mut Context<Self>|
         -> AnyElement {
            let path_buf = PathBuf::from(&repo_str);
            let meta = self.probe_meta_for(&repo_str);
            let is_missing = !is_current && (!meta.exists || !meta.is_git_repo);
            let branch_label = if is_current {
                self.shell
                    .status
                    .active_branch
                    .clone()
                    .or_else(|| meta.branch.clone())
            } else if is_missing {
                None
            } else {
                meta.branch.clone()
            };
            let folder_name = Path::new(&repo_str)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(repo_str.as_str())
                .to_string();
            let monogram = project_monogram(&folder_name);
            let monogram_bg = if is_missing {
                t.hover_surface
            } else {
                project_monogram_bg(&folder_name, p)
            };
            let monogram_fg = if is_missing {
                t.text_muted
            } else {
                t.accent_fg
            };
            let open_target = path_buf.clone();
            let remove_target = repo_str.clone();
            let group_name = SharedString::from(format!("proj-recent-row-{row_id}"));

            div()
                .id(SharedString::from(format!("proj-recent-{row_id}")))
                .group(group_name.clone())
                .min_h(p.s(54.0))
                .w_full()
                .pl(if indented { p.s(22.0) } else { p.s(8.0) })
                .pr(p.s(8.0))
                .py(p.s(8.0))
                .rounded(p.s(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(p.s(10.0))
                .cursor_pointer()
                .when(is_kbd_selected, |el| el.bg(rgb(t.selected_active)))
                .when(!is_kbd_selected && is_current, |el| {
                    el.bg(rgb(t.hover_surface))
                })
                .when(!is_current && !is_kbd_selected, |el| {
                    el.hover(move |s| s.bg(rgb(t.hover_surface)))
                        .active(move |s| s.bg(rgb(t.pressed_surface)))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_current {
                        this.project_picker.open = false;
                        cx.notify();
                    } else {
                        this.open_recent_repository(open_target.clone(), cx);
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(p.s(8.0))
                        .overflow_hidden()
                        .when(is_missing, |el| el.opacity(0.58))
                        .child(
                            div()
                                .w(p.s(24.0))
                                .h(p.s(24.0))
                                .rounded(p.s(6.0))
                                .bg(rgb(monogram_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .text_size(p.font(10.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(monogram_fg))
                                .child(monogram),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(p.s(3.0))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(p.s(6.0))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_size(p.font(13.0))
                                                .line_height(p.line_height(17.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(if is_missing {
                                                    t.text_muted
                                                } else {
                                                    t.text_bright
                                                }))
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(folder_name),
                                        )
                                        .when(is_missing, |el| {
                                            el.child(
                                                div()
                                                    .px(p.s(4.0))
                                                    .py(px(1.0))
                                                    .rounded(p.s(3.0))
                                                    .bg(rgb(t.hover_surface))
                                                    .border_1()
                                                    .border_color(rgb(t.hairline_border))
                                                    .text_size(p.font(10.0))
                                                    .text_color(rgb(t.text_muted))
                                                    .flex_shrink_0()
                                                    .child(translate("project.missing_badge")),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(p.font(11.0))
                                        .line_height(p.line_height(15.0))
                                        .text_color(rgb(t.text_muted))
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(repo_str.clone()),
                                )
                                .when_some(branch_label, |el, br| {
                                    el.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(p.s(4.0))
                                            .child(p.icon(
                                                "icons/ui/branch.svg",
                                                IconSize::Xs,
                                                t.text_muted,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(p.font(11.0))
                                                    .line_height(p.line_height(15.0))
                                                    .text_color(rgb(t.text_muted))
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(br),
                                            ),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.s(4.0))
                        .flex_shrink_0()
                        .when(!is_current && !row_id.starts_with("open-win-"), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .when(!is_missing, |d| {
                                        d.opacity(0.0).group_hover(group_name, |s| s.opacity(1.0))
                                    })
                                    .child(
                                        IntIconButton::new(
                                            format!("proj-recent-rm-{row_id}"),
                                            "icons/ui/close.svg",
                                            p,
                                        )
                                        .compact()
                                        .tooltip(translate("project.remove_recent"))
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.remove_recent_repository(&remove_target, cx);
                                            }),
                                        ),
                                    ),
                            )
                        })
                        .when(is_current, |el| {
                            el.child(p.icon("icons/ui/check.svg", IconSize::Sm, t.accent))
                        }),
                )
                .into_any_element()
        };

        let current_repo_str = if self.has_valid_repo {
            Some(self.repo_root.to_string_lossy().to_string())
        } else {
            None
        };
        let other_open_repos = self.other_open_project_repos(cx);
        let is_open_anywhere = |candidate: &str| -> bool {
            let p_cand = Path::new(candidate);
            (self.has_valid_repo && same_repo_path(&self.repo_root, p_cand))
                || other_open_repos
                    .iter()
                    .any(|other| same_repo_path(Path::new(other), p_cand))
        };

        let mut grouped_keys = std::collections::HashSet::new();
        let mut recent_items: Vec<AnyElement> = Vec::new();
        for (g_idx, grp) in self.state.project_groups.iter().enumerate() {
            let mut members = Vec::new();
            for r in &grp.repos {
                let key = crate::config::normalize_repo_key(r);
                grouped_keys.insert(key);
                if !is_open_anywhere(r) {
                    members.push(r.clone());
                }
            }
            if members.is_empty() {
                continue;
            }
            let toggle_name = grp.name.clone();
            recent_items.push(
                div()
                    .id(SharedString::from(format!("proj-picker-grp-{g_idx}")))
                    .h(p.s(26.0))
                    .px(p.s(6.0))
                    .rounded(p.s(4.0))
                    .flex()
                    .items_center()
                    .gap(p.s(5.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_project_group_collapsed(&toggle_name, cx);
                    }))
                    .child(p.icon(
                        if grp.collapsed {
                            "icons/ui/chevron-right.svg"
                        } else {
                            "icons/ui/chevron-down.svg"
                        },
                        IconSize::Xs,
                        t.text_muted,
                    ))
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text_secondary))
                            .child(grp.name.clone()),
                    )
                    .into_any_element(),
            );
            if !grp.collapsed {
                for (m_idx, repo_str) in members.into_iter().enumerate() {
                    let row_selected = recent_kbd_idx == kbd_sel;
                    recent_kbd_idx += 1;
                    recent_items.push(render_picker_repo_row(
                        format!("g{g_idx}-m{m_idx}"),
                        repo_str,
                        false,
                        true,
                        row_selected,
                        cx,
                    ));
                }
            }
        }
        for (idx, repo_str) in self.state.recent_repos.iter().enumerate() {
            let key = crate::config::normalize_repo_key(repo_str);
            if grouped_keys.contains(&key) {
                continue;
            }
            if is_open_anywhere(repo_str) {
                continue;
            }
            let row_selected = recent_kbd_idx == kbd_sel;
            recent_kbd_idx += 1;
            recent_items.push(render_picker_repo_row(
                format!("u{idx}"),
                repo_str.clone(),
                false,
                false,
                row_selected,
                cx,
            ));
        }

        IntPopoverCard::new("project-picker-popover", p)
            .position(left_x, (TOOLBAR_HEIGHT_PX + 2) as f32)
            .width(390.0)
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.project_picker.open = false;
                cx.notify();
            }))
            .child(
                div()
                    .p(p.s(8.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(2.0))
                    .child(
                        IntListRow::new("project-picker-new", p)
                            .height(28)
                            .selected(kbd_sel == 0, true)
                            .leading(p.icon("icons/ui/plus.svg", IconSize::Sm, t.icon_default))
                            .label(translate("project.new_repo"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prompt_init_repository(cx);
                            })),
                    )
                    .child(
                        IntListRow::new("project-picker-open", p)
                            .height(28)
                            .selected(kbd_sel == 1, true)
                            .leading(p.icon("icons/ui/folder.svg", IconSize::Sm, t.accent))
                            .label(translate("project.open_repo"))
                            .trailing(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(open_shortcut),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prompt_open_repository(cx);
                            })),
                    )
                    .child(
                        IntListRow::new("project-picker-clone", p)
                            .height(28)
                            .selected(kbd_sel == 2, true)
                            .leading(p.icon("icons/ui/branch.svg", IconSize::Sm, t.icon_default))
                            .label(translate("project.clone_repo"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.project_picker.open = false;
                                this.open_text_prompt(
                                    crate::workbench::PendingTextPrompt::CloneRepository,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .when(self.has_valid_repo, |el| {
                        el.child(
                            IntListRow::new("project-picker-all-projects", p)
                                .height(28)
                                .selected(kbd_sel == 3, true)
                                .leading(p.icon("icons/ui/dock.svg", IconSize::Sm, t.icon_default))
                                .label(translate("project.all_projects"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_repository(cx);
                                })),
                        )
                    })
                    .when(
                        current_repo_str.is_some() || !other_open_repos.is_empty(),
                        |el| {
                            el.child(
                                div()
                                    .mx(p.s(4.0))
                                    .my(p.s(5.0))
                                    .h(px(1.0))
                                    .bg(rgb(t.hairline_border)),
                            )
                            .child(
                                div()
                                    .px(p.s(8.0))
                                    .pt(p.s(3.0))
                                    .pb(p.s(6.0))
                                    .text_size(p.font(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text_secondary))
                                    .child(translate("project.open_projects")),
                            )
                            .when_some(current_repo_str, |inner, cur_path| {
                                inner.child(render_picker_repo_row(
                                    "current".to_string(),
                                    cur_path,
                                    true,
                                    false,
                                    current_kbd_idx == Some(kbd_sel),
                                    cx,
                                ))
                            })
                            .children(
                                other_open_repos
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, other_path)| {
                                        render_picker_repo_row(
                                            format!("open-win-{i}"),
                                            other_path,
                                            false,
                                            false,
                                            false,
                                            cx,
                                        )
                                    }),
                            )
                        },
                    )
                    .child(
                        div()
                            .mx(p.s(4.0))
                            .my(p.s(5.0))
                            .h(px(1.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        div()
                            .px(p.s(8.0))
                            .pt(p.s(2.0))
                            .pb(p.s(4.0))
                            .text_size(p.font(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text_secondary))
                            .child(translate("project.recent_projects")),
                    )
                    .child(if recent_items.is_empty() {
                        div()
                            .px(p.s(8.0))
                            .py(p.s(10.0))
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("project.recent_empty"))
                            .into_any_element()
                    } else {
                        div()
                            .id("project-picker-recent-scroll")
                            .max_h(p.s(320.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .overflow_scrollbar()
                            .children(recent_items)
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    /// Floating searchable Worktrees & Branches Popover anchored below the toolbar selector.
    pub(crate) fn render_branch_picker_popover(
        &self,
        p: &IntUiPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let q = self.branch_picker.query.trim();
        let active_branch = self.shell.status.active_branch.as_deref();
        let grouped = self.workbench.grouped_branches();

        let filtered_wts: Vec<_> = self
            .workbench
            .worktrees
            .iter()
            .enumerate()
            .filter(|(_, wt)| {
                let label = wt.branch.as_deref().unwrap_or(wt.head_oid.as_str());
                let dir = wt
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                q.is_empty() || speed_search_matches(q, label) || speed_search_matches(q, dir)
            })
            .collect();

        let filtered_local: Vec<_> = grouped
            .local
            .iter()
            .filter(|b| q.is_empty() || speed_search_matches(q, &b.name))
            .collect();

        let filtered_remote: Vec<_> = grouped
            .remote
            .iter()
            .filter(|b| q.is_empty() || speed_search_matches(q, &b.name))
            .take(30)
            .collect();

        let section_header =
            |key: &'static str, label: String, collapsed: bool, cx: &mut Context<Self>| {
                div()
                    .id(SharedString::from(format!("branch-popup-sec-{key}")))
                    .px(p.s(8.0))
                    .pt(p.s(7.0))
                    .pb(p.s(3.0))
                    .rounded(p.s(4.0))
                    .flex()
                    .items_center()
                    .gap(p.s(4.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.branches_tree.popup_collapsed.remove(key) {
                            this.branches_tree.popup_collapsed.insert(key);
                        }
                        cx.notify();
                    }))
                    .child(p.icon(
                        if collapsed {
                            "icons/ui/chevron-right.svg"
                        } else {
                            "icons/ui/chevron-down.svg"
                        },
                        IconSize::Xs,
                        t.text_muted,
                    ))
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text_secondary))
                            .child(label),
                    )
            };

        let is_mac = cfg!(target_os = "macos");
        let sc_pull = if is_mac { "⌘T" } else { "Ctrl+T" };
        let sc_commit = if is_mac { "⌘K" } else { "Ctrl+K" };
        let sc_push = if is_mac { "⌘⇧K" } else { "Ctrl+Shift+K" };
        let sc_new_branch = if is_mac { "⌘⌥N" } else { "Ctrl+Alt+N" };

        let action_row = |id: &'static str,
                          icon_path: Option<&'static str>,
                          label: String,
                          shortcut: Option<&'static str>| {
            let mut row = IntListRow::new(id, p)
                .height(self.shell.row_height_px)
                .label(label);
            if let Some(ic) = icon_path {
                row = row.leading(p.icon(ic, IconSize::Sm, t.icon_default));
            } else {
                row = row.leading(div().w(p.s(14.0)).flex_shrink_0());
            }
            if let Some(sc) = shortcut {
                row = row.trailing(
                    div()
                        .font_family(p.mono_font.clone())
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.text_muted))
                        .child(sc),
                );
            }
            row
        };

        let sep_line = || {
            div()
                .mx(p.s(4.0))
                .my(p.s(4.0))
                .h(px(1.0))
                .bg(rgb(t.hairline_border))
        };

        let show_actions = q.is_empty();
        let recent_collapsed =
            self.branches_tree.popup_collapsed.contains("recent") && q.is_empty();
        let wt_collapsed = self.branches_tree.popup_collapsed.contains("worktrees") && q.is_empty();
        let local_collapsed = self.branches_tree.popup_collapsed.contains("local") && q.is_empty();
        let remote_collapsed =
            self.branches_tree.popup_collapsed.contains("remote") && q.is_empty();
        let tags_collapsed = self.branches_tree.popup_collapsed.contains("tags") && q.is_empty();

        // Recent section: HEAD branch + up to 4 recent local branches (grouped by slash folder like IDEA).
        let recent_branches: Vec<_> = filtered_local.iter().copied().take(5).collect();
        let total_branch_items = self.branch_picker_items().len();
        let kbd_sel = if total_branch_items == 0 {
            0
        } else {
            self.branch_picker.selected_idx.min(total_branch_items - 1)
        };
        let recent_start = if show_actions { 5usize } else { 0usize };
        let wt_start = recent_start
            + if !recent_collapsed {
                recent_branches.len()
            } else {
                0
            };
        let local_start = wt_start
            + if !filtered_wts.is_empty() && !wt_collapsed {
                filtered_wts.len()
            } else {
                0
            };
        let remote_start = local_start
            + if !local_collapsed {
                filtered_local.len()
            } else {
                0
            };
        let tags_start = remote_start
            + if !filtered_remote.is_empty() && !remote_collapsed {
                filtered_remote.len()
            } else {
                0
            };

        IntPopoverCard::new("branch-picker-popover", p)
            .position(158.0, (TOOLBAR_HEIGHT_PX + 2) as f32)
            .width(400.0)
            .advertiser(translate("popup.hint_nav"))
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.branch_picker.open = false;
                cx.notify();
            }))
            // Official IDEA Branches Popup top search bar + Collapse/Fetch & Settings icons
            .child(
                div()
                    .h(p.s(37.0))
                    .px(p.s(10.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .child(
                        div().flex_1().min_w_0().child(
                            IntTextField::new("branch-picker-search", p)
                                .compact()
                                .focused(
                                    self.branch_picker.input.focus_handle(cx).is_focused(window),
                                )
                                .leading_icon("icons/ui/search.svg")
                                .input(&self.branch_picker.input),
                        ),
                    )
                    .child(
                        IntIconButton::new("btn-picker-fetch", "icons/ui/fetch.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.fetch"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_picker.open = false;
                                this.action_fetch(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-picker-settings", "icons/ui/settings.svg", p)
                            .toolbar()
                            .tooltip(translate("settings.title"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_picker.open = false;
                                if !this.settings_overlay.open {
                                    this.toggle_settings(cx);
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .id("branch-picker-scroll")
                    .w_full()
                    .min_w_0()
                    .max_h(p.s(460.0))
                    .px(p.s(8.0))
                    .py(p.s(4.0))
                    .pb(p.s(8.0))
                    .overflow_y_scrollbar()
                    // IDEA Quick VCS Actions Cluster
                    .when(show_actions, |el| {
                        el.child(
                            action_row(
                                "picker-act-pull",
                                Some("icons/ui/pull.svg"),
                                translate("popup.update_project"),
                                Some(sc_pull),
                            )
                            .selected(kbd_sel == 0, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_picker.open = false;
                                this.action_pull(cx);
                            })),
                        )
                        .child(
                            action_row(
                                "picker-act-commit",
                                Some("icons/ui/commit.svg"),
                                translate("popup.commit"),
                                Some(sc_commit),
                            )
                            .selected(kbd_sel == 1, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_picker.open = false;
                                this.shell.active_left_panel = Some(ToolPanel::Commit);
                                this.shell
                                    .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
                                cx.notify();
                            })),
                        )
                        .child(
                            action_row(
                                "picker-act-push",
                                Some("icons/ui/push.svg"),
                                translate("popup.push"),
                                Some(sc_push),
                            )
                            .selected(kbd_sel == 2, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_picker.open = false;
                                this.open_push_modal(cx);
                            })),
                        )
                        .child(sep_line())
                        .child(
                            action_row(
                                "picker-act-new-branch",
                                Some("icons/ui/plus.svg"),
                                translate("popup.new_branch"),
                                Some(sc_new_branch),
                            )
                            .selected(kbd_sel == 3, true)
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_text_prompt(
                                        crate::workbench::PendingTextPrompt::NewBranch {
                                            start_point: None,
                                        },
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            action_row(
                                "picker-act-checkout-tag",
                                None,
                                translate("popup.checkout_tag_rev"),
                                None,
                            )
                            .selected(kbd_sel == 4, true)
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_text_prompt(
                                        crate::workbench::PendingTextPrompt::CheckoutRevision,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(sep_line())
                    })
                    // Recent Branches section (hidden when searching with no matches)
                    .when(!recent_branches.is_empty(), |sec| {
                        sec.child(section_header(
                            "recent",
                            translate("popup.recent"),
                            recent_collapsed,
                            cx,
                        ))
                        .when(!recent_collapsed, |el| {
                            let mut seen_folders: std::collections::HashSet<String> =
                                std::collections::HashSet::new();
                            let mut rows: Vec<AnyElement> = Vec::new();
                            for (idx, b) in recent_branches.iter().enumerate() {
                                let is_head = active_branch == Some(b.name.as_str());
                                let branch_name = b.name.clone();
                                let (folder_prefix, display_name) = match b.name.split_once('/') {
                                    Some((prefix, rest)) => {
                                        (Some(prefix.to_string()), rest.to_string())
                                    }
                                    None => (None, b.name.clone()),
                                };
                                if let Some(folder) = folder_prefix.as_ref()
                                    && seen_folders.insert(folder.clone())
                                {
                                    rows.push(
                                        div()
                                            .pl(p.s(14.0))
                                            .h(p.s(22.0))
                                            .flex()
                                            .items_center()
                                            .gap(p.s(5.0))
                                            .child(p.icon(
                                                "icons/ui/chevron-down.svg",
                                                IconSize::Xs,
                                                t.text_muted,
                                            ))
                                            .child(p.icon(
                                                "icons/ui/folder.svg",
                                                IconSize::Sm,
                                                t.icon_default,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(p.font(12.0))
                                                    .text_color(rgb(t.text_primary))
                                                    .child(folder.clone()),
                                            )
                                            .into_any_element(),
                                    );
                                }
                                let mut row = IntListRow::new(format!("picker-recent-{idx}"), p)
                                    .height(self.shell.row_height_px)
                                    .indent(if folder_prefix.is_some() { 2 } else { 1 })
                                    .selected(recent_start + idx == kbd_sel, true)
                                    .leading(p.icon(
                                        if is_head {
                                            "icons/ui/tag.svg"
                                        } else {
                                            "icons/ui/branch.svg"
                                        },
                                        IconSize::Sm,
                                        if is_head {
                                            t.ref_head_icon
                                        } else {
                                            t.icon_default
                                        },
                                    ))
                                    .label(display_name)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.branch_picker.open = false;
                                        this.action_click_branch(branch_name.clone(), cx);
                                    }));
                                if let Some(up) = b.upstream.as_ref() {
                                    row = row.trailing(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(up.clone()),
                                    );
                                }
                                rows.push(
                                    row.trailing(p.icon(
                                        "icons/ui/chevron-right.svg",
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .into_any_element(),
                                );
                            }
                            el.children(rows)
                        })
                    })
                    // Worktrees section
                    .when(!filtered_wts.is_empty(), |el| {
                        el.child(section_header(
                            "worktrees",
                            translate("panel.worktrees"),
                            wt_collapsed,
                            cx,
                        ))
                        .when(!wt_collapsed, |el| {
                            el.children(filtered_wts.into_iter().enumerate().map(
                                |(pos, (idx, wt))| {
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
                                    let mut row = IntListRow::new(format!("picker-wt-{idx}"), p)
                                        .height(self.shell.row_height_px)
                                        .indent(1)
                                        .selected(wt_start + pos == kbd_sel, true)
                                        .leading(p.icon(
                                            "icons/ui/worktree.svg",
                                            IconSize::Md,
                                            t.badge_worktree_fg,
                                        ))
                                        .label(label)
                                        .secondary(folder)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.branch_picker.open = false;
                                            let _ = this.switch_worktree_index(idx, cx);
                                            cx.notify();
                                        }));
                                    if wt.is_main {
                                        row = row.trailing(IntBadge::neutral(
                                            translate("worktree.main_badge"),
                                            p,
                                        ));
                                    }
                                    if wt.dirty_count > 0 {
                                        row = row.trailing(IntBadge::colored(
                                            format!("{}*", wt.dirty_count),
                                            t.badge_head_bg,
                                            t.badge_head_fg,
                                        ));
                                    }
                                    row
                                },
                            ))
                        })
                    })
                    // Local section (hidden when searching with no matches)
                    .when(!filtered_local.is_empty(), |sec| {
                        sec.child(section_header(
                            "local",
                            translate("branches.local"),
                            local_collapsed,
                            cx,
                        ))
                        .when(!local_collapsed, |el| {
                            el.children(filtered_local.into_iter().enumerate().map(|(idx, b)| {
                                let is_head = active_branch == Some(b.name.as_str());
                                let branch_name = b.name.clone();
                                let occupant = graft_git_core::worktree::find_branch_occupant(
                                    &self.workbench.worktrees,
                                    &b.name,
                                )
                                .filter(|wt| {
                                    self.workbench
                                        .active_worktree()
                                        .is_none_or(|cur| cur.path != wt.path)
                                })
                                .and_then(|wt| wt.path.file_name())
                                .and_then(|n| n.to_str())
                                .map(ToOwned::to_owned);

                                let mut row = IntListRow::new(format!("picker-local-{idx}"), p)
                                    .height(self.shell.row_height_px)
                                    .indent(1)
                                    .selected(local_start + idx == kbd_sel, true)
                                    .leading(p.icon(
                                        if is_head {
                                            "icons/ui/tag.svg"
                                        } else {
                                            "icons/ui/branch.svg"
                                        },
                                        IconSize::Sm,
                                        if is_head {
                                            t.ref_head_icon
                                        } else {
                                            t.icon_default
                                        },
                                    ))
                                    .label(b.name.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.branch_picker.open = false;
                                        this.action_click_branch(branch_name.clone(), cx);
                                    }));
                                if let Some(folder) = occupant {
                                    row = row.trailing(IntWorktreeBadge::new(folder, p));
                                } else if let Some(up) = b.upstream.as_ref() {
                                    row = row.trailing(
                                        div()
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(up.clone()),
                                    );
                                }
                                row.trailing(p.icon(
                                    "icons/ui/chevron-right.svg",
                                    IconSize::Xs,
                                    t.text_muted,
                                ))
                            }))
                        })
                    })
                    // Remote section
                    .when(!filtered_remote.is_empty(), |el| {
                        el.child(section_header(
                            "remote",
                            translate("branches.remote"),
                            remote_collapsed,
                            cx,
                        ))
                        .when(!remote_collapsed, |el| {
                            el.children(filtered_remote.into_iter().enumerate().map(|(idx, b)| {
                                let branch_name = b.name.clone();
                                IntListRow::new(format!("picker-remote-{idx}"), p)
                                    .height(self.shell.row_height_px)
                                    .indent(1)
                                    .selected(remote_start + idx == kbd_sel, true)
                                    .leading(p.icon(
                                        "icons/ui/remote-branch.svg",
                                        IconSize::Sm,
                                        t.ref_remote_icon,
                                    ))
                                    .label(b.name.clone())
                                    .secondary(b.short_oid.clone())
                                    .trailing(p.icon(
                                        "icons/ui/chevron-right.svg",
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.branch_picker.open = false;
                                        this.action_click_branch(branch_name.clone(), cx);
                                    }))
                            }))
                        })
                    })
                    // Tags section (hidden when searching with no matches)
                    .when(
                        q.is_empty()
                            || self.repo_data.tags.iter().any(|tag| {
                                tag.to_ascii_lowercase().contains(&q.to_ascii_lowercase())
                            }),
                        |sec| {
                            sec.child(section_header(
                                "tags",
                                translate("popup.tags"),
                                tags_collapsed,
                                cx,
                            ))
                            .when(!tags_collapsed, |el| {
                                let filtered_tags: Vec<String> = self
                                    .repo_data
                                    .tags
                                    .iter()
                                    .filter(|tag| {
                                        q.is_empty()
                                            || tag
                                                .to_ascii_lowercase()
                                                .contains(&q.to_ascii_lowercase())
                                    })
                                    .cloned()
                                    .collect();
                                if filtered_tags.is_empty() {
                                    el.child(
                                        div()
                                            .pl(p.s(26.0))
                                            .py(p.s(4.0))
                                            .text_size(p.font(12.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(translate("popup.tags_empty")),
                                    )
                                } else {
                                    el.children(filtered_tags.into_iter().enumerate().map(
                                        |(i, tag)| {
                                            let checkout_tag = tag.clone();
                                            let tag_selected = tags_start + i == kbd_sel;
                                            div()
                                                .id(SharedString::from(format!("picker-tag-{i}")))
                                                .h(p.s(26.0))
                                                .pl(p.s(22.0))
                                                .pr(p.s(10.0))
                                                .mx(p.s(6.0))
                                                .rounded(p.s(4.0))
                                                .flex()
                                                .items_center()
                                                .gap(p.s(8.0))
                                                .cursor_pointer()
                                                .when(tag_selected, |el| {
                                                    el.bg(rgb(t.selected_active))
                                                })
                                                .when(!tag_selected, |el| {
                                                    el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.branch_picker.open = false;
                                                    this.action_checkout_revision(
                                                        checkout_tag.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(p.icon(
                                                    "icons/ui/tag.svg",
                                                    IconSize::Sm,
                                                    t.text_muted,
                                                ))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(p.font(12.0))
                                                        .text_color(rgb(t.text_primary))
                                                        .truncate()
                                                        .child(tag),
                                                )
                                        },
                                    ))
                                }
                            })
                        },
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::project_monogram;

    #[core::prelude::v1::test]
    fn project_monogram_uses_word_initials_or_first_two_chars() {
        assert_eq!(project_monogram("graft-demo"), "GD");
        assert_eq!(project_monogram("my_repo_name"), "MR");
        assert_eq!(project_monogram("graft"), "GR");
        assert_eq!(project_monogram("x"), "XR");
        assert_eq!(project_monogram("---"), "GR");
    }
}
