// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::CONTROL_RADIUS_PX;
use crate::components::palette::{IconSize, IntUiPalette};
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

    pub fn resolved_border_color(&self) -> u32 {
        let t = self.palette.tokens;
        if self.matched > 0 {
            t.hairline_border
        } else {
            t.danger
        }
    }
}

impl RenderOnce for IntSpeedSearchBar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let border_col = self.resolved_border_color();
        let p = &self.palette;
        let t = p.tokens;
        let has_matches = self.matched > 0;

        let mut close_btn = div()
            .id("speed-search-clear")
            .w(p.s(18.0))
            .h(p.s(18.0))
            .rounded(p.s(3.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.hover_surface)))
            .child(p.icon("icons/ui/close.svg", IconSize::Xs, t.text_secondary));
        if let Some(cb) = self.on_clear {
            close_btn = close_btn.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        div()
            .absolute()
            .top(p.s(6.0))
            .right(p.s(10.0))
            .h(p.s(26.0))
            .px(p.s(8.0))
            .rounded(p.s(CONTROL_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(border_col))
            .shadow(p.overlay_shadow())
            .flex()
            .items_center()
            .gap(p.s(6.0))
            .child(p.icon("icons/ui/search.svg", IconSize::Sm, t.icon_default))
            .child(
                div()
                    .text_size(p.font(13.0))
                    .text_color(rgb(if has_matches {
                        t.text_primary
                    } else {
                        t.danger
                    }))
                    .child(self.query),
            )
            .child(
                div()
                    .text_size(p.font(11.0))
                    .text_color(rgb(t.text_muted))
                    .child(format!("{}/{}", self.matched, self.total)),
            )
            .child(close_btn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn speed_search_border_reflects_match_status() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let matched = IntSpeedSearchBar::new("main", 2, 10, &p);
        assert_eq!(matched.resolved_border_color(), p.tokens.hairline_border);

        let unmatched = IntSpeedSearchBar::new("zzz", 0, 10, &p);
        assert_eq!(unmatched.resolved_border_color(), p.tokens.danger);
    }
}
