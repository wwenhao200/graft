// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::OVERLAY_RADIUS_PX;
use crate::components::palette::{IntUiPalette, icon_svg};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Elevated Int UI floating popover card (`6px` radius, subtle shadow, backdrop click-away).
#[derive(IntoElement)]
pub struct IntPopoverCard {
    id: ElementId,
    top_px: f32,
    left_px: f32,
    width_px: f32,
    advertiser: Option<SharedString>,
    palette: IntUiPalette,
    on_dismiss: Option<ClickHandler>,
    children: Vec<AnyElement>,
}

impl IntPopoverCard {
    pub fn new(id: impl Into<ElementId>, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            top_px: 42.0,
            left_px: 10.0,
            width_px: 360.0,
            advertiser: None,
            palette: palette.clone(),
            on_dismiss: None,
            children: Vec::new(),
        }
    }

    pub fn advertiser(mut self, hint: impl Into<SharedString>) -> Self {
        self.advertiser = Some(hint.into());
        self
    }

    pub fn position(mut self, left_px: f32, top_px: f32) -> Self {
        self.left_px = left_px;
        self.top_px = top_px;
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px;
        self
    }

    pub fn on_dismiss(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl RenderOnce for IntPopoverCard {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let mut backdrop = div()
            .id(SharedString::from(format!("{}-backdrop", self.id)))
            .absolute()
            .inset_0();
        if let Some(cb) = self.on_dismiss {
            backdrop = backdrop.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        div().absolute().inset_0().child(backdrop).child(
            div()
                .id(self.id)
                .absolute()
                .top(px(self.top_px))
                .left(px(self.left_px))
                .w(px(self.width_px))
                .rounded(px((OVERLAY_RADIUS_PX + 2) as f32))
                .bg(rgb(t.popover_surface))
                .border_1()
                .border_color(rgb(t.popup_border))
                .shadow(self.palette.overlay_shadow())
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_click(|_, _, cx| cx.stop_propagation())
                .children(self.children)
                .when_some(self.advertiser, |el, hint| {
                    el.child(
                        div()
                            .min_h(px(22.0))
                            .px(px(12.0))
                            .py(px(4.0))
                            .bg(rgb(t.popup_advertiser_bg))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .text_size(px(11.0))
                            .text_color(rgb(t.text_muted))
                            .child(hint),
                    )
                }),
        )
    }
}

/// Centered Int UI desktop modal dialog (`6px` radius, dimmed scrim, subtle shadow, header/body/footer).
#[derive(IntoElement)]
pub struct IntModalDialog {
    id: ElementId,
    title: SharedString,
    width_px: f32,
    top_offset_px: Option<f32>,
    palette: IntUiPalette,
    on_close: Option<ClickHandler>,
    body: Vec<AnyElement>,
    footer: Vec<AnyElement>,
}

impl IntModalDialog {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            width_px: 480.0,
            top_offset_px: None,
            palette: palette.clone(),
            on_close: None,
            body: Vec::new(),
            footer: Vec::new(),
        }
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px;
        self
    }

    pub fn top_offset(mut self, top_px: f32) -> Self {
        self.top_offset_px = Some(top_px);
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    pub fn body(mut self, el: impl IntoElement) -> Self {
        self.body.push(el.into_any_element());
        self
    }

    pub fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer.push(el.into_any_element());
        self
    }
}

impl RenderOnce for IntModalDialog {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let scrim = if self.palette.is_dark() {
            hsla(0.0, 0.0, 0.0, 0.48)
        } else {
            hsla(0.0, 0.0, 0.0, 0.22)
        };
        let close_cb = self.on_close.clone();

        let mut close_btn = div()
            .id(SharedString::from(format!("{}-close", self.id)))
            .w(px(24.0))
            .h(px(24.0))
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.hover_surface)))
            .child(icon_svg("icons/ui/close.svg", 14.0, t.text_secondary));
        if let Some(cb) = close_cb {
            close_btn = close_btn.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        let card = div()
            .id(self.id.clone())
            .w(px(self.width_px))
            .rounded(px((OVERLAY_RADIUS_PX + 2) as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(self.palette.overlay_shadow())
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(38.0))
                    .px(px(16.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_bright))
                            .child(self.title),
                    )
                    .child(close_btn),
            )
            .child(
                div()
                    .px(px(16.0))
                    .py(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .children(self.body),
            )
            .when(!self.footer.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(16.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(rgb(t.hairline_border))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .children(self.footer),
                )
            });

        let mut overlay = div()
            .id(SharedString::from(format!("{}-scrim", self.id)))
            .absolute()
            .inset_0()
            .bg(scrim)
            .flex()
            .justify_center()
            .when_some(self.top_offset_px, |el, top| el.items_start().pt(px(top)))
            .when(self.top_offset_px.is_none(), |el| el.items_center());

        if let Some(cb) = self.on_close {
            overlay = overlay.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        overlay.child(card)
    }
}
