// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::views::toolbar::project_monogram;
use crate::workbench::GraftWindow;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IntButton, IntButtonVariant, IntIconButton, IntUiPalette, icon_svg,
};
use std::path::{Path, PathBuf};

impl GraftWindow {
    /// Clean JetBrains Islands Welcome / Open Repository Island shown when launched outside a Git repo
    /// or after closing the active repository.
    pub(crate) fn render_welcome_screen(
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
        let error_notice = self.open_repo_error.clone();

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(t.island_bg))
            .px(px(24.0))
            .py(px(28.0))
            .child(
                div()
                    .w(px(540.0))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    // Hero header: Brand squircle + Welcome title + subtitle
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .child(
                                div()
                                    .w(px(46.0))
                                    .h(px(46.0))
                                    .rounded(px(11.0))
                                    .bg(rgb(t.accent))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(icon_svg("icons/ui/graft-mark.svg", 26.0, t.accent_fg)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text_bright))
                                            .child(translate("project.welcome_title")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(translate("project.welcome_subtitle")),
                                    ),
                            ),
                    )
                    // Primary CTA button row
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                IntButton::new(
                                    "btn-welcome-open-repo",
                                    translate("project.open_repo"),
                                    p,
                                )
                                .variant(IntButtonVariant::Primary)
                                .icon("icons/ui/plus.svg")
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
                                    .text_size(px(11.5))
                                    .text_color(rgb(t.text_muted))
                                    .child(open_shortcut),
                            ),
                    )
                    // Inline validation error shown only when opening a non-Git folder
                    .when_some(error_notice, |el, msg| {
                        el.child(
                            div()
                                .w_full()
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(6.0))
                                .bg(rgb(t.panel_surface))
                                .border_1()
                                .border_color(rgb(t.git_deleted))
                                .text_size(px(12.5))
                                .text_color(rgb(t.git_deleted))
                                .child(msg),
                        )
                    })
                    .child(div().w_full().h(px(1.0)).bg(rgb(t.hairline_border)))
                    // Recent Repositories section (IntelliJ 2-line project rows)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_secondary))
                                    .child(translate("project.recent")),
                            )
                            .child(if self.state.recent_repos.is_empty() {
                                div()
                                    .py(px(14.0))
                                    .text_size(px(12.5))
                                    .text_color(rgb(t.text_muted))
                                    .child(translate("project.recent_empty"))
                                    .into_any_element()
                            } else {
                                div()
                                    .id("welcome-recent-list")
                                    .max_h(px(280.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .overflow_y_scroll()
                                    .children(self.state.recent_repos.iter().enumerate().map(
                                        |(idx, repo_str)| {
                                            let path_buf = PathBuf::from(repo_str);
                                            let folder_name = Path::new(repo_str)
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or(repo_str.as_str())
                                                .to_string();
                                            let monogram = project_monogram(&folder_name);
                                            let open_target = path_buf.clone();
                                            let remove_target = repo_str.clone();
                                            let group_name =
                                                SharedString::from(format!("welcome-row-{idx}"));

                                            div()
                                                .id(format!("welcome-recent-{idx}"))
                                                .group(group_name.clone())
                                                .h(px(44.0))
                                                .w_full()
                                                .px(px(8.0))
                                                .rounded(px(6.0))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(10.0))
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(rgb(t.hover_surface)))
                                                .active(move |s| s.bg(rgb(t.pressed_surface)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_recent_repository(
                                                        open_target.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(10.0))
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .w(px(26.0))
                                                                .h(px(26.0))
                                                                .rounded(px(6.0))
                                                                .bg(rgb(t.project_badge_bg))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .flex_shrink_0()
                                                                .text_size(px(11.0))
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
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(rgb(
                                                                            t.text_bright
                                                                        ))
                                                                        .overflow_hidden()
                                                                        .text_ellipsis()
                                                                        .whitespace_nowrap()
                                                                        .child(folder_name),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.5))
                                                                        .text_color(rgb(
                                                                            t.text_muted
                                                                        ))
                                                                        .overflow_hidden()
                                                                        .text_ellipsis()
                                                                        .whitespace_nowrap()
                                                                        .child(repo_str.clone()),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .hidden()
                                                        .flex_shrink_0()
                                                        .group_hover(group_name, |s| s.flex())
                                                        .child(
                                                            IntIconButton::new(
                                                                format!("welcome-recent-rm-{idx}"),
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
                                        },
                                    ))
                                    .into_any_element()
                            }),
                    )
                    // Subtle keyboard shortcut hint footer
                    .child(
                        div()
                            .pt(px(4.0))
                            .text_size(px(11.5))
                            .text_color(rgb(t.text_muted))
                            .child(format!(
                                "{} {}",
                                translate("project.welcome_hint"),
                                open_shortcut
                            )),
                    ),
            )
            .into_any_element()
    }
}
