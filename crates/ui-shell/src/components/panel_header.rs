// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::badge::IntBadge;
use crate::components::palette::IntUiPalette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Compact 32px IntelliJ New UI tool-window header bar with active blue tab underline, count, and actions.
#[derive(IntoElement)]
pub struct IntPanelHeader {
    title: SharedString,
    count: Option<usize>,
    active: bool,
    palette: IntUiPalette,
    actions: Vec<AnyElement>,
}

impl IntPanelHeader {
    pub fn new(title: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        Self {
            title: title.into(),
            count: None,
            active: false,
            palette: palette.clone(),
            actions: Vec::new(),
        }
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }
}

impl RenderOnce for IntPanelHeader {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        div()
            .h(px(32.0))
            .w_full()
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .bg(rgb(t.panel_surface))
            .border_b_1()
            .border_color(rgb(t.hairline_border))
            .flex_shrink_0()
            .child(
                div()
                    .relative()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(if self.active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(if self.active {
                                t.text_bright
                            } else {
                                t.text_secondary
                            }))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(self.title),
                    )
                    .when_some(self.count, |el, n| {
                        el.child(IntBadge::neutral(n.to_string(), &self.palette))
                    })
                    .when(self.active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.5))
                                .rounded_t(px(2.0))
                                .bg(rgb(t.accent)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .flex_shrink_0()
                    .children(self.actions),
            )
    }
}
