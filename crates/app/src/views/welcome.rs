// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::config::normalize_repo_key;
use crate::views::toolbar::{project_monogram, project_monogram_bg};
use crate::workbench::{ContextMenuTarget, GraftWindow, PendingTextPrompt, WelcomeNav};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::{AppLocale, translate};
use graft_theme_intui::IntUiMode;
use graft_ui_shell::GitLogPlacement;
use graft_ui_shell::components::{
    IconSize, IntBanner, IntButton, IntButtonVariant, IntIconButton, IntLink, IntListRow,
    IntSegmentItem, IntSegmentedControl, IntTextField, IntUiPalette, ScrollableElement,
};
use graft_ui_shell::keymap::speed_search_matches;
use std::path::{Path, PathBuf};

impl GraftWindow {
    /// Official IntelliJ Islands Two-Column Welcome Screen (`220px` left rail `Projects` / `Customize`
    /// + searchable recent repositories with deterministic monograms and `IntBanner::error`).
    pub(crate) fn render_welcome_screen(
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
        let error_notice = self.open_repo_error.clone();
        let search_q = self.welcome_search_query.trim();
        let matches_search = |repo_str: &str| -> bool {
            if search_q.is_empty() {
                return true;
            }
            let folder_name = Path::new(repo_str)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(repo_str);
            speed_search_matches(search_q, folder_name) || speed_search_matches(search_q, repo_str)
        };

        // Partition recent_repos into named ProjectGroups and ungrouped entries while preserving order.
        let mut grouped_keys = std::collections::HashSet::new();
        let mut group_sections: Vec<(String, bool, Vec<String>)> = Vec::new();
        for grp in &self.state.project_groups {
            let mut members = Vec::new();
            for r in &grp.repos {
                let key = normalize_repo_key(r);
                grouped_keys.insert(key);
                if matches_search(r) {
                    members.push(r.clone());
                }
            }
            if search_q.is_empty() || !members.is_empty() {
                group_sections.push((grp.name.clone(), grp.collapsed, members));
            }
        }
        let ungrouped_recent: Vec<String> = self
            .state
            .recent_repos
            .iter()
            .filter(|r| !grouped_keys.contains(&normalize_repo_key(r)) && matches_search(r))
            .cloned()
            .collect();
        let has_any_visible = !ungrouped_recent.is_empty()
            || group_sections.iter().any(|(_, _, m)| !m.is_empty())
            || (search_q.is_empty() && !group_sections.is_empty());

        let left_rail = div()
            .w(p.s(220.0))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(t.panel_surface))
            .border_r_1()
            .border_color(rgb(t.hairline_border))
            .p(p.s(14.0))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.s(16.0))
                    // Brand header
                    .child(
                        div()
                            .px(p.s(4.0))
                            .flex()
                            .items_center()
                            .gap(p.s(10.0))
                            .child(
                                div()
                                    .w(p.s(34.0))
                                    .h(p.s(34.0))
                                    .rounded(p.s(8.0))
                                    .bg(rgb(t.accent))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(
                                        svg()
                                            .path("icons/ui/graft-mark.svg")
                                            .size(p.s(20.0))
                                            .text_color(rgb(t.accent_fg))
                                            .flex_shrink_0(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(p.font(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text_bright))
                                            .child("Graft"),
                                    )
                                    .child(
                                        div()
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                                    ),
                            ),
                    )
                    // Primary Navigation (`Projects` / `Customize`)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                IntListRow::new("welcome-nav-projects", p)
                                    .height(30)
                                    .selected(self.welcome_nav == WelcomeNav::Projects, true)
                                    .leading(p.icon(
                                        "icons/ui/folder.svg",
                                        IconSize::Md,
                                        if self.welcome_nav == WelcomeNav::Projects {
                                            t.accent
                                        } else {
                                            t.icon_default
                                        },
                                    ))
                                    .label(translate("welcome.nav.projects"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.welcome_nav = WelcomeNav::Projects;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                IntListRow::new("welcome-nav-customize", p)
                                    .height(30)
                                    .selected(self.welcome_nav == WelcomeNav::Customize, true)
                                    .leading(p.icon(
                                        "icons/ui/settings.svg",
                                        IconSize::Md,
                                        if self.welcome_nav == WelcomeNav::Customize {
                                            t.accent
                                        } else {
                                            t.icon_default
                                        },
                                    ))
                                    .label(translate("welcome.nav.customize"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.welcome_nav = WelcomeNav::Customize;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div().px(px(6.0)).child(
                    IntLink::new(
                        "btn-welcome-all-settings",
                        translate("welcome.all_settings"),
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_settings(cx);
                    })),
                ),
            );

        let right_pane: AnyElement = match self.welcome_nav {
            WelcomeNav::Projects => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(rgb(t.island_bg))
                .flex()
                .flex_col()
                .overflow_hidden()
                // Top Search & Primary CTA Header (`56px`)
                .child(
                    div()
                        .h(p.s(56.0))
                        .w_full()
                        .px(p.s(20.0))
                        .border_b_1()
                        .border_color(rgb(t.hairline_border))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(p.s(12.0))
                        .flex_shrink_0()
                        .child(
                            div().flex_1().max_w(p.s(340.0)).child(
                                IntTextField::new("welcome-search-field", p)
                                    .focused(
                                        self.welcome_search_input
                                            .focus_handle(cx)
                                            .is_focused(window),
                                    )
                                    .leading_icon("icons/ui/search.svg")
                                    .clearable(
                                        !self.welcome_search_query.is_empty(),
                                        cx.listener(|this, _, window, cx| {
                                            this.welcome_search_query.clear();
                                            this.welcome_search_input.update(cx, |inp, cx| {
                                                inp.set_value("", window, cx);
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .input(&self.welcome_search_input),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_shrink_0()
                                .child(
                                    IntButton::new(
                                        "btn-welcome-new-repo",
                                        translate("project.new_repo"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Secondary)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.prompt_init_repository(cx);
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-welcome-open-repo",
                                        translate("project.open_repo"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Primary)
                                    .icon("icons/ui/folder.svg")
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.prompt_open_repository(cx);
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-welcome-clone-repo",
                                        translate("project.clone_repo"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Secondary)
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.open_text_prompt(
                                                PendingTextPrompt::CloneRepository,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    IntButton::new(
                                        "btn-welcome-new-group",
                                        translate("project.new_group"),
                                        p,
                                    )
                                    .variant(IntButtonVariant::Secondary)
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.open_text_prompt(
                                                PendingTextPrompt::NewProjectGroup,
                                                window,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .bg(rgb(t.island_tab_bg))
                                        .border_1()
                                        .border_color(rgb(t.hairline_border))
                                        .font_family(p.mono_font.clone())
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(open_shortcut),
                                ),
                        ),
                )
                // Main Projects Body
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .p(p.s(20.0))
                        .flex()
                        .flex_col()
                        .gap(p.s(14.0))
                        .overflow_hidden()
                        .when_some(error_notice, |el, msg| {
                            el.child(IntBanner::error(msg, p).on_close(cx.listener(
                                |this, _, _, cx| {
                                    this.open_repo_error = None;
                                    cx.notify();
                                },
                            )))
                        })
                        .child(
                            div()
                                .text_size(p.font(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text_secondary))
                                .child(translate("project.recent")),
                        )
                        .child(if !has_any_visible {
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(p.s(8.0))
                                .child(
                                    div()
                                        .text_size(p.font(15.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.text_bright))
                                        .child(translate("project.welcome_title")),
                                )
                                .child(
                                    div()
                                        .max_w(p.s(380.0))
                                        .text_size(p.font(13.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(if self.state.recent_repos.is_empty() {
                                            translate("project.welcome_subtitle")
                                        } else {
                                            translate("palette.empty")
                                        }),
                                )
                                .into_any_element()
                        } else {
                            let render_project_row = |row_id: String,
                                                      repo_str: String,
                                                      indented: bool,
                                                      cx: &mut Context<Self>|
                             -> AnyElement {
                                let path_buf = PathBuf::from(&repo_str);
                                let meta = self.probe_meta_for(&repo_str);
                                let is_missing = !meta.exists || !meta.is_git_repo;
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
                                let ctx_repo = repo_str.clone();
                                let ctx_repo_btn = repo_str.clone();
                                let remove_target = repo_str.clone();
                                let group_name =
                                    SharedString::from(format!("welcome-row-{row_id}"));

                                div()
                                    .id(SharedString::from(format!("welcome-recent-{row_id}")))
                                    .group(group_name.clone())
                                    .h(p.s(58.0))
                                    .w_full()
                                    .pl(if indented { p.s(26.0) } else { p.s(10.0) })
                                    .pr(p.s(10.0))
                                    .rounded(p.s(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(p.s(12.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                                    .active(move |s| s.bg(rgb(t.pressed_surface)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_recent_repository(open_target.clone(), cx);
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_context_menu(
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                ContextMenuTarget::WelcomeProject {
                                                    repo_path: ctx_repo.clone(),
                                                },
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(p.s(12.0))
                                            .overflow_hidden()
                                            .when(is_missing, |el| el.opacity(0.58))
                                            .child(
                                                div()
                                                    .w(p.s(28.0))
                                                    .h(p.s(28.0))
                                                    .rounded(p.s(6.0))
                                                    .bg(rgb(monogram_bg))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .flex_shrink_0()
                                                    .text_size(p.font(11.0))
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
                                                    .gap(px(1.0))
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .overflow_hidden()
                                                            .child(
                                                                div()
                                                                    .text_size(p.font(13.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(
                                                                        if is_missing {
                                                                            t.text_muted
                                                                        } else {
                                                                            t.text_bright
                                                                        },
                                                                    ))
                                                                    .overflow_hidden()
                                                                    .text_ellipsis()
                                                                    .whitespace_nowrap()
                                                                    .child(folder_name),
                                                            )
                                                            .when(is_missing, |el| {
                                                                el.child(
                                                                    div()
                                                                        .px(px(5.0))
                                                                        .py(px(1.0))
                                                                        .rounded(px(4.0))
                                                                        .bg(rgb(t.hover_surface))
                                                                        .border_1()
                                                                        .border_color(rgb(
                                                                            t.hairline_border
                                                                        ))
                                                                        .text_size(p.font(10.0))
                                                                        .text_color(rgb(
                                                                            t.text_muted
                                                                        ))
                                                                        .flex_shrink_0()
                                                                        .child(translate(
                                                                            "project.missing_badge",
                                                                        )),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(p.font(12.0))
                                                            .text_color(rgb(t.text_muted))
                                                            .overflow_hidden()
                                                            .text_ellipsis()
                                                            .whitespace_nowrap()
                                                            .child(repo_str.clone()),
                                                    )
                                                    .when_some(
                                                        if is_missing {
                                                            None
                                                        } else {
                                                            meta.branch.clone()
                                                        },
                                                        |el, br| {
                                                            el.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.0))
                                                                    .child(p.icon(
                                                                        "icons/ui/branch.svg",
                                                                        IconSize::Xs,
                                                                        t.text_muted,
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .text_size(p.font(11.0))
                                                                            .text_color(rgb(
                                                                                t.text_muted
                                                                            ))
                                                                            .overflow_hidden()
                                                                            .text_ellipsis()
                                                                            .whitespace_nowrap()
                                                                            .child(br),
                                                                    ),
                                                            )
                                                        },
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.0))
                                            .flex_shrink_0()
                                            .when(!is_missing, |el| {
                                                el.opacity(0.0)
                                                    .group_hover(group_name, |s| s.opacity(1.0))
                                            })
                                            .child(
                                                IntIconButton::new(
                                                    format!("welcome-recent-menu-{row_id}"),
                                                    "icons/ui/folder.svg",
                                                    p,
                                                )
                                                .compact()
                                                .tooltip(translate("project.move_to_group"))
                                                .on_click(cx.listener(
                                                    move |this, ev: &ClickEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        let pos = ev.position();
                                                        this.open_context_menu(
                                                            f32::from(pos.x),
                                                            f32::from(pos.y),
                                                            ContextMenuTarget::WelcomeProject {
                                                                repo_path: ctx_repo_btn.clone(),
                                                            },
                                                            cx,
                                                        );
                                                    },
                                                )),
                                            )
                                            .child(
                                                IntIconButton::new(
                                                    format!("welcome-recent-rm-{row_id}"),
                                                    "icons/ui/close.svg",
                                                    p,
                                                )
                                                .compact()
                                                .tooltip(translate("project.remove_recent"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.remove_recent_repository(
                                                        &remove_target,
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                                    .into_any_element()
                            };

                            let mut list_items: Vec<AnyElement> = Vec::new();
                            for (g_idx, (grp_name, collapsed, members)) in
                                group_sections.iter().enumerate()
                            {
                                let toggle_name = grp_name.clone();
                                let ctx_name = grp_name.clone();
                                let ctx_name_btn = grp_name.clone();
                                let is_expanded = !*collapsed || !search_q.is_empty();
                                let grp_hover =
                                    SharedString::from(format!("welcome-grp-hdr-{g_idx}"));
                                list_items.push(
                                    div()
                                        .id(SharedString::from(format!("welcome-group-{g_idx}")))
                                        .group(grp_hover.clone())
                                        .h(p.s(30.0))
                                        .w_full()
                                        .px(p.s(8.0))
                                        .rounded(p.s(5.0))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(t.hover_surface)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_project_group_collapsed(&toggle_name, cx);
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.open_context_menu(
                                                    f32::from(ev.position.x),
                                                    f32::from(ev.position.y),
                                                    ContextMenuTarget::WelcomeGroup {
                                                        group_name: ctx_name.clone(),
                                                    },
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(p.icon(
                                                    if is_expanded {
                                                        "icons/ui/chevron-down.svg"
                                                    } else {
                                                        "icons/ui/chevron-right.svg"
                                                    },
                                                    IconSize::Xs,
                                                    t.text_muted,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(p.font(13.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(t.text_primary))
                                                        .child(grp_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(p.font(11.0))
                                                        .text_color(rgb(t.text_muted))
                                                        .child(format!("({})", members.len())),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .opacity(0.0)
                                                .group_hover(grp_hover, |s| s.opacity(1.0))
                                                .child(
                                                    IntIconButton::new(
                                                        format!("welcome-grp-menu-{g_idx}"),
                                                        "icons/ui/edit.svg",
                                                        p,
                                                    )
                                                    .compact()
                                                    .tooltip(translate("project.rename_group"))
                                                    .on_click(cx.listener(
                                                        move |this, ev: &ClickEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            let pos = ev.position();
                                                            this.open_context_menu(
                                                                f32::from(pos.x),
                                                                f32::from(pos.y),
                                                                ContextMenuTarget::WelcomeGroup {
                                                                    group_name: ctx_name_btn
                                                                        .clone(),
                                                                },
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                ),
                                        )
                                        .into_any_element(),
                                );
                                if is_expanded {
                                    for (m_idx, repo_str) in members.iter().enumerate() {
                                        list_items.push(render_project_row(
                                            format!("g{g_idx}-m{m_idx}"),
                                            repo_str.clone(),
                                            true,
                                            cx,
                                        ));
                                    }
                                }
                            }
                            if !group_sections.is_empty() && !ungrouped_recent.is_empty() {
                                list_items.push(
                                    div()
                                        .pt(p.s(8.0))
                                        .px(p.s(8.0))
                                        .text_size(p.font(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(t.text_muted))
                                        .child(translate("project.ungrouped"))
                                        .into_any_element(),
                                );
                            }
                            for (idx, repo_str) in ungrouped_recent.into_iter().enumerate() {
                                list_items.push(render_project_row(
                                    format!("u{idx}"),
                                    repo_str,
                                    false,
                                    cx,
                                ));
                            }

                            div()
                                .flex_1()
                                .min_h_0()
                                .child(
                                    div()
                                        .id("welcome-recent-list")
                                        .size_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .children(list_items)
                                        .overflow_scrollbar(),
                                )
                                .into_any_element()
                        }),
                )
                .into_any_element(),
            WelcomeNav::Customize => {
                let is_dark = self.settings.theme_mode == IntUiMode::Dark;
                let is_en = self.settings.locale == AppLocale::En;
                let is_compact = self.settings.compact_density;
                let is_center = self.shell.git_log_placement == GitLogPlacement::MainCenter;
                let pref_row = |label: String, control: AnyElement| {
                    div()
                        .w_full()
                        .max_w(p.s(520.0))
                        .min_h(p.s(34.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(p.s(16.0))
                        .child(
                            div()
                                .text_size(p.font(13.0))
                                .text_color(rgb(t.text_primary))
                                .child(label),
                        )
                        .child(control)
                };

                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rgb(t.island_bg))
                    .p(p.s(28.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(16.0))
                    .child(
                        div()
                            .text_size(p.font(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_bright))
                            .child(translate("welcome.nav.customize")),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(p.s(520.0))
                            .h(px(1.0))
                            .bg(rgb(t.hairline_border)),
                    )
                    .child(pref_row(
                        translate("settings.theme"),
                        IntSegmentedControl::new(
                            vec![
                                IntSegmentItem::new(
                                    "wel-theme-dark",
                                    translate("settings.theme_dark"),
                                    is_dark,
                                    cx.listener(|this, _, _, cx| {
                                        this.set_theme_mode(IntUiMode::Dark, cx);
                                    }),
                                ),
                                IntSegmentItem::new(
                                    "wel-theme-light",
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
                    .child(pref_row(
                        translate("settings.language"),
                        IntSegmentedControl::new(
                            vec![
                                IntSegmentItem::new(
                                    "wel-lang-en",
                                    "English",
                                    is_en,
                                    cx.listener(|this, _, window, cx| {
                                        this.set_locale(AppLocale::En, window, cx);
                                    }),
                                ),
                                IntSegmentItem::new(
                                    "wel-lang-zh",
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
                    .child(pref_row(
                        translate("settings.density"),
                        IntSegmentedControl::new(
                            vec![
                                IntSegmentItem::new(
                                    "wel-density-default",
                                    translate("settings.density_default"),
                                    !is_compact,
                                    cx.listener(|this, _, _, cx| {
                                        this.set_compact_density(false, cx);
                                    }),
                                ),
                                IntSegmentItem::new(
                                    "wel-density-compact",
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
                    .child(pref_row(
                        translate("settings.git_log_placement"),
                        IntSegmentedControl::new(
                            vec![
                                IntSegmentItem::new(
                                    "wel-place-center",
                                    translate("settings.placement_center"),
                                    is_center,
                                    cx.listener(|this, _, _, cx| {
                                        this.set_git_log_placement(GitLogPlacement::MainCenter, cx);
                                    }),
                                ),
                                IntSegmentItem::new(
                                    "wel-place-bottom",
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
                    .into_any_element()
            }
        };

        div()
            .size_full()
            .flex()
            .bg(rgb(t.island_bg))
            .overflow_hidden()
            .child(left_rail)
            .child(right_pane)
            .into_any_element()
    }
}
