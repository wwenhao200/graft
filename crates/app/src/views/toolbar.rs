// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::component::TitleBar;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::{AppLocale, translate};
use graft_theme_intui::IntUiMode;
use graft_ui_shell::components::{
    BranchPillKind, IconSize, IntBadge, IntBranchPill, IntIconButton, IntListRow, IntPopoverCard,
    IntUiPalette, IntWorktreeBadge, icon_svg_sized,
};
use graft_ui_shell::keymap::speed_search_matches;
use graft_ui_shell::{ActivePane, GitLogPlacement, STRIPE_WIDTH_PX, TOOLBAR_HEIGHT_PX, ToolPanel};
use std::path::{Path, PathBuf};

/// Compare two repository paths cleanly (case-insensitive & slash-normalized on Windows).
fn same_repo_path(a: &Path, b: &Path) -> bool {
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

impl GraftWindow {
    /// Merged IntelliJ Islands client-side TitleBar + 40px Main Toolbar.
    pub(crate) fn render_toolbar(&self, p: &IntUiPalette, cx: &mut Context<Self>) -> AnyElement {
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
                .h(px(16.0))
                .mx(px(4.0))
                .bg(rgb(t.stripe_separator))
        };
        let project_picker_active = self.project_picker_open;
        let picker_active = self.branch_picker_open;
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

        TitleBar::new()
            .h(px(TOOLBAR_HEIGHT_PX as f32))
            .when(!cfg!(target_os = "macos"), |el| el.pl(px(0.0)))
            .bg(rgb(t.island_frame_bg))
            .border_b_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        // Left: Graft Brand Mark aligned directly over 38px Left Stripe + JetBrains Project Widget + Branch Widget + VCS Icons
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            // Brand squircle centered over the 38px Left Tool Window Stripe
                            .when(!cfg!(target_os = "macos"), |el| {
                                el.child(
                                    div()
                                        .w(px(STRIPE_WIDTH_PX as f32))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .w(px(22.0))
                                                .h(px(22.0))
                                                .rounded(px(6.0))
                                                .bg(rgb(t.accent))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon_svg_sized(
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
                                    .h(px(28.0))
                                    .px(px(6.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .when(project_picker_active, |el| el.bg(rgb(t.selected_active)))
                                    .when(!project_picker_active, |el| {
                                        el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                            .active(move |s| s.bg(rgb(t.pressed_surface)))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_project_picker(cx);
                                    }))
                                    .child(
                                        div()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .rounded(px(4.0))
                                            .bg(rgb(badge_bg))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(t.project_badge_fg))
                                            .child(monogram),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(180.0))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text_bright))
                                            .child(repo_name),
                                    )
                                    .child(icon_svg_sized(
                                        "icons/ui/chevron-down.svg",
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .into_any_element()
                            } else {
                                div()
                                    .h(px(28.0))
                                    .px(px(6.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child("Graft")
                                    .into_any_element()
                            })
                            // VCS Branch & Worktree Widget + VCS actions (visible when a repository is open)
                            .when(has_repo, |el| {
                                el.child(
                                    div()
                                        .id("toolbar-repo-picker")
                                        .h(px(28.0))
                                        .px(px(7.0))
                                        .rounded(px(6.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .cursor_pointer()
                                        .when(picker_active, |el| el.bg(rgb(t.selected_active)))
                                        .when(!picker_active, |el| {
                                            el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                .active(move |s| s.bg(rgb(t.pressed_surface)))
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_branch_picker(window, cx);
                                        }))
                                        .child(icon_svg_sized(
                                            "icons/ui/branch.svg",
                                            IconSize::Sm,
                                            t.ref_local_icon,
                                        ))
                                        .child(
                                            div()
                                                .max_w(px(200.0))
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_size(px(13.0))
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
                                        .child(icon_svg_sized(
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
                                            cx.listener(|this, _, _, cx| this.action_push(cx)),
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
                    .child(
                        // Right: Uniform 28×28px IntelliJ Islands utility cluster
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .when(has_repo, |el| {
                                el.child(
                                    IntIconButton::new("btn-dock", "icons/ui/dock.svg", p)
                                        .main_toolbar()
                                        .active(bottom_dock_active)
                                        .tooltip(translate("toolbar.toggle_dock"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_git_log_placement(cx);
                                        })),
                                )
                            })
                            .child(
                                IntIconButton::new("btn-palette", "icons/ui/search.svg", p)
                                    .main_toolbar()
                                    .active(self.palette_open)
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
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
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
                                    .active(self.settings_open)
                                    .tooltip(translate("toolbar.settings"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_settings(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Floating Project Switcher Popover anchored below the toolbar Project Widget.
    pub(crate) fn render_project_picker_popover(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let open_shortcut = if cfg!(target_os = "macos") {
            "⌘O"
        } else {
            "Ctrl+O"
        };
        let left_x = if cfg!(target_os = "macos") {
            76.0
        } else {
            STRIPE_WIDTH_PX as f32
        };

        IntPopoverCard::new("project-picker-popover", p)
            .position(left_x, (TOOLBAR_HEIGHT_PX + 4) as f32)
            .width(380.0)
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.project_picker_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .p(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        IntListRow::new("project-picker-open", p)
                            .height(28)
                            .leading(icon_svg_sized("icons/ui/plus.svg", IconSize::Sm, t.accent))
                            .label(translate("project.open_repo"))
                            .trailing(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(px(11.0))
                                    .text_color(rgb(t.text_muted))
                                    .child(open_shortcut),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prompt_open_repository(cx);
                            })),
                    )
                    .when(self.has_valid_repo, |el| {
                        el.child(
                            IntListRow::new("project-picker-close", p)
                                .height(26)
                                .leading(icon_svg_sized(
                                    "icons/ui/close.svg",
                                    IconSize::Sm,
                                    t.text_muted,
                                ))
                                .label(translate("project.close_repo"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_repository(cx);
                                })),
                        )
                    })
                    .child(
                        div()
                            .mx(px(4.0))
                            .my(px(4.0))
                            .h(px(1.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(3.0))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(t.text_secondary))
                            .child(translate("project.recent")),
                    )
                    .child(if self.state.recent_repos.is_empty() {
                        div()
                            .px(px(8.0))
                            .py(px(10.0))
                            .text_size(px(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("project.recent_empty"))
                            .into_any_element()
                    } else {
                        div()
                            .id("project-picker-recent-scroll")
                            .max_h(px(300.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .overflow_y_scroll()
                            .children(self.state.recent_repos.iter().enumerate().map(
                                |(idx, repo_str)| {
                                    let path_buf = PathBuf::from(repo_str);
                                    let is_current = self.has_valid_repo
                                        && same_repo_path(&self.repo_root, &path_buf);
                                    let folder_name = Path::new(repo_str)
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or(repo_str.as_str())
                                        .to_string();
                                    let monogram = project_monogram(&folder_name);
                                    let open_target = path_buf.clone();
                                    let remove_target = repo_str.clone();
                                    let group_name =
                                        SharedString::from(format!("proj-recent-row-{idx}"));

                                    div()
                                        .id(format!("proj-recent-{idx}"))
                                        .group(group_name.clone())
                                        .h(px(40.0))
                                        .w_full()
                                        .px(px(6.0))
                                        .rounded(px(6.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .cursor_pointer()
                                        .when(is_current, |el| el.bg(rgb(t.selected_active)))
                                        .when(!is_current, |el| {
                                            el.hover(move |s| s.bg(rgb(t.hover_surface)))
                                                .active(move |s| s.bg(rgb(t.pressed_surface)))
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_recent_repository(open_target.clone(), cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .w(px(22.0))
                                                        .h(px(22.0))
                                                        .rounded(px(6.0))
                                                        .bg(rgb(t.project_badge_bg))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_shrink_0()
                                                        .text_size(px(10.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(t.project_badge_fg))
                                                        .child(monogram),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(1.0))
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .text_size(px(13.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(t.text_bright))
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .whitespace_nowrap()
                                                                .child(folder_name),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.0))
                                                                .text_color(rgb(t.text_muted))
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .whitespace_nowrap()
                                                                .child(repo_str.clone()),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .flex_shrink_0()
                                                .child(
                                                    div()
                                                        .hidden()
                                                        .group_hover(group_name, |s| s.flex())
                                                        .child(
                                                            IntIconButton::new(
                                                                format!("proj-recent-rm-{idx}"),
                                                                "icons/ui/close.svg",
                                                                p,
                                                            )
                                                            .compact()
                                                            .tooltip(translate(
                                                                "project.remove_recent",
                                                            ))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.remove_recent_repository(
                                                                        &remove_target,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                )
                                                .when(is_current, |el| {
                                                    el.child(icon_svg_sized(
                                                        "icons/ui/check.svg",
                                                        IconSize::Sm,
                                                        t.accent,
                                                    ))
                                                }),
                                        )
                                },
                            ))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    /// Floating searchable Worktrees & Branches Popover anchored below the toolbar selector.
    pub(crate) fn render_branch_picker_popover(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let q = self.branch_picker_query.trim();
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

        let section_header = |label: String| {
            div()
                .px(px(8.0))
                .pt(px(8.0))
                .pb(px(3.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(icon_svg_sized(
                    "icons/ui/chevron-down.svg",
                    IconSize::Xs,
                    t.text_muted,
                ))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.text_secondary))
                        .child(label),
                )
        };

        IntPopoverCard::new("branch-picker-popover", p)
            .position(158.0, (TOOLBAR_HEIGHT_PX + 4) as f32)
            .width(400.0)
            .advertiser(translate("popup.hint_nav"))
            .on_dismiss(cx.listener(|this, _, _, cx| {
                this.branch_picker_open = false;
                cx.notify();
            }))
            // Official Figma `Popup / Branches` borderless top search bar + Fetch & Settings icons
            .child(
                div()
                    .h(px(37.0))
                    .px(px(14.0))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon_svg_sized(
                        "icons/ui/search.svg",
                        IconSize::Md,
                        t.text_muted,
                    ))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.branch_picker_input)
                                .appearance(false)
                                .cleanable(true),
                        ),
                    )
                    .child(
                        IntIconButton::new("btn-picker-fetch", "icons/ui/fetch.svg", p)
                            .toolbar()
                            .tooltip(translate("toolbar.fetch"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_picker_open = false;
                                this.action_fetch(cx);
                            })),
                    )
                    .child(
                        IntIconButton::new("btn-picker-settings", "icons/ui/settings.svg", p)
                            .toolbar()
                            .tooltip(translate("settings.title"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.branch_picker_open = false;
                                if !this.settings_open {
                                    this.toggle_settings(cx);
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .id("branch-picker-scroll")
                    .max_h(px(420.0))
                    .px(px(8.0))
                    .pb(px(8.0))
                    .overflow_y_scroll()
                    .child(section_header(translate("panel.worktrees")))
                    .children(filtered_wts.into_iter().map(|(idx, wt)| {
                        let active = idx == self.workbench.active_worktree_idx;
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
                            .selected(active, true)
                            .leading(icon_svg_sized(
                                "icons/ui/worktree.svg",
                                IconSize::Md,
                                t.badge_worktree_fg,
                            ))
                            .label(label)
                            .secondary(folder)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.branch_picker_open = false;
                                let _ = this.switch_worktree_index(idx, cx);
                                cx.notify();
                            }));
                        if wt.is_main {
                            row = row
                                .trailing(IntBadge::neutral(translate("worktree.main_badge"), p));
                        }
                        if wt.dirty_count > 0 {
                            row = row.trailing(IntBadge::colored(
                                format!("{}*", wt.dirty_count),
                                t.badge_head_bg,
                                t.badge_head_fg,
                            ));
                        }
                        row
                    }))
                    .child(
                        div()
                            .mx(px(4.0))
                            .my(px(4.0))
                            .h(px(1.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(section_header(translate("branches.local")))
                    .children(filtered_local.into_iter().enumerate().map(|(idx, b)| {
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
                            .selected(is_head, true)
                            .leading(icon_svg_sized(
                                if is_head {
                                    "icons/ui/head.svg"
                                } else {
                                    "icons/ui/branch.svg"
                                },
                                IconSize::Md,
                                if is_head {
                                    t.ref_head_icon
                                } else {
                                    t.icon_default
                                },
                            ))
                            .label(b.name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.branch_picker_open = false;
                                this.action_click_branch(branch_name.clone(), cx);
                            }));
                        if let Some(folder) = occupant {
                            row = row.trailing(IntWorktreeBadge::new(folder, p));
                        } else if is_head {
                            row = row.trailing(IntBranchPill::new("HEAD", BranchPillKind::Head, p));
                        }
                        row.trailing(icon_svg_sized(
                            "icons/ui/chevron-right.svg",
                            IconSize::Xs,
                            t.text_muted,
                        ))
                    }))
                    .when(!filtered_remote.is_empty(), |el| {
                        el.child(section_header(translate("branches.remote")))
                            .children(filtered_remote.into_iter().enumerate().map(|(idx, b)| {
                                let branch_name = b.name.clone();
                                IntListRow::new(format!("picker-remote-{idx}"), p)
                                    .height(self.shell.row_height_px)
                                    .leading(icon_svg_sized(
                                        "icons/ui/remote-branch.svg",
                                        IconSize::Md,
                                        t.ref_remote_icon,
                                    ))
                                    .label(b.name.clone())
                                    .secondary(b.short_oid.clone())
                                    .trailing(icon_svg_sized(
                                        "icons/ui/chevron-right.svg",
                                        IconSize::Xs,
                                        t.text_muted,
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.branch_picker_open = false;
                                        this.action_click_branch(branch_name.clone(), cx);
                                    }))
                            }))
                    }),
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
