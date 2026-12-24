// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::toolbar::{project_monogram, project_monogram_bg};
use crate::workbench::{GraftWindow, WelcomeNav};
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

        let filtered_recent: Vec<(usize, &String)> = self
            .state
            .recent_repos
            .iter()
            .enumerate()
            .filter(|(_, repo_str)| {
                if search_q.is_empty() {
                    return true;
                }
                let folder_name = Path::new(repo_str)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(repo_str.as_str());
                speed_search_matches(search_q, folder_name)
                    || speed_search_matches(search_q, repo_str)
            })
            .collect();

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
                                            .child("Islands UI"),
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
                        .child(if filtered_recent.is_empty() {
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
                                        .children(filtered_recent.into_iter().map(
                                            |(idx, repo_str)| {
                                                let path_buf = PathBuf::from(repo_str);
                                                let folder_name = Path::new(repo_str)
                                                    .file_name()
                                                    .and_then(|n| n.to_str())
                                                    .unwrap_or(repo_str.as_str())
                                                    .to_string();
                                                let monogram = project_monogram(&folder_name);
                                                let monogram_bg =
                                                    project_monogram_bg(&folder_name, p);
                                                let open_target = path_buf.clone();
                                                let remove_target = repo_str.clone();
                                                let group_name = SharedString::from(format!(
                                                    "welcome-row-{idx}"
                                                ));

                                                div()
                                        .id(format!("welcome-recent-{idx}"))
                                        .group(group_name.clone())
                                        .h(p.s(48.0))
                                        .w_full()
                                        .px(p.s(10.0))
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
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(p.s(12.0))
                                                .overflow_hidden()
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
                                                        .text_color(rgb(t.accent_fg))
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
                                                                .text_size(p.font(13.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(t.text_bright))
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .whitespace_nowrap()
                                                                .child(folder_name),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(p.font(12.0))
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
                                                .flex_shrink_0()
                                                .opacity(0.0)
                                                .group_hover(group_name, |s| s.opacity(1.0))
                                                .child(
                                                    IntIconButton::new(
                                                        format!("welcome-recent-rm-{idx}"),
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
                                            },
                                        ))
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
