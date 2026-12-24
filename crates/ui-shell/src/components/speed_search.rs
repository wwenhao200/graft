// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::CONTROL_RADIUS_PX;
use crate::components::palette::{IconSize, IntUiPalette, icon_svg_sized};
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// IntelliJ-style floating Speed Search filter box pinned at the top-right of a focused list/tree.
#[derive(IntoElement)]
pub struct IntSpeedSearchBar {
    query: SharedString,
    matched: usize,
    total: usize,
    palette: IntUiPalette,
    on_clear: Option<ClickHandler>,
}

impl IntSpeedSearchBar {
    pub fn new(
        query: impl Into<SharedString>,
        matched: usize,
        total: usize,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            query: query.into(),
            matched,
            total,
            palette: palette.clone(),
            on_clear: None,
        }
    }

    pub fn on_clear(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_clear = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IntSpeedSearchBar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let has_matches = self.matched > 0;
        let border_col = if has_matches { t.focus_ring } else { t.danger };

        let mut close_btn = div()
            .id("speed-search-clear")
            .w(px(18.0))
            .h(px(18.0))
            .rounded(px(3.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.hover_surface)))
            .child(icon_svg_sized(
                "icons/ui/close.svg",
                IconSize::Xs,
                t.text_secondary,
            ));
        if let Some(cb) = self.on_clear {
            close_btn = close_btn.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        div()
            .absolute()
            .top(px(6.0))
            .right(px(10.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(CONTROL_RADIUS_PX as f32))
            .bg(rgb(t.island_bg))
            .border_1()
            .border_color(rgb(border_col))
            .shadow(self.palette.overlay_shadow())
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(icon_svg_sized(
                "icons/ui/search.svg",
                IconSize::Sm,
                t.icon_default,
            ))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(if has_matches {
                        t.text_primary
                    } else {
                        t.danger
                    }))
                    .child(self.query),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(t.text_muted))
                    .child(format!("{}/{}", self.matched, self.total)),
            )
            .child(close_btn)
    }
}
