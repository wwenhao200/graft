// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::OVERLAY_RADIUS_PX;
use crate::components::button::IntIconButton;
use crate::components::palette::IntUiPalette;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Elevated Int UI floating popover card (`8px` radius, subtle shadow, backdrop click-away).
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
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation());
        if let Some(cb) = self.on_dismiss {
            backdrop = backdrop.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        let p = &self.palette;
        div().absolute().inset_0().child(backdrop).child(
            div()
                .id(self.id)
                .absolute()
                .top(p.s(self.top_px))
                .left(p.s(self.left_px))
                .w(p.s(self.width_px))
                .rounded(p.s(OVERLAY_RADIUS_PX as f32))
                .bg(rgb(t.popover_surface))
                .border_1()
                .border_color(rgb(t.popup_border))
                .shadow(p.overlay_shadow())
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_click(|_, _, cx| cx.stop_propagation())
                .children(self.children)
                .when_some(self.advertiser, |el, hint| {
                    el.child(
                        div()
                            .min_h(p.s(22.0))
                            .px(p.s(12.0))
                            .py(p.s(4.0))
                            .bg(rgb(t.popup_advertiser_bg))
                            .border_t_1()
                            .border_color(rgb(t.hairline_border))
                            .flex()
                            .items_center()
                            .text_size(p.font(11.0))
                            .text_color(rgb(t.text_muted))
                            .child(hint),
                    )
                }),
        )
    }
}

/// Centered Int UI desktop modal dialog (`8px` radius, dimmed scrim, subtle shadow, header/body/footer).
#[derive(IntoElement)]
pub struct IntModalDialog {
    id: ElementId,
    title: SharedString,
    title_icon: Option<AnyElement>,
    width_px: f32,
    height_px: Option<f32>,
    top_offset_px: Option<f32>,
    card_bg: Option<u32>,
    header_bar: bool,
    headless: bool,
    flush_body: bool,
    flush_footer: bool,
    dismiss_on_backdrop: bool,
    palette: IntUiPalette,
    on_close: Option<ClickHandler>,
    on_card_click: Option<ClickHandler>,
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
            title_icon: None,
            width_px: 480.0,
            height_px: None,
            top_offset_px: None,
            card_bg: None,
            header_bar: false,
            headless: false,
            flush_body: false,
            flush_footer: false,
            dismiss_on_backdrop: false,
            palette: palette.clone(),
            on_close: None,
            on_card_click: None,
            body: Vec::new(),
            footer: Vec::new(),
        }
    }

    /// Optional leading icon rendered next to the dialog title (e.g. app icon in IDEA Settings).
    pub fn title_icon(mut self, icon: impl IntoElement) -> Self {
        self.title_icon = Some(icon.into_any_element());
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px;
        self
    }

    pub fn height(mut self, height_px: f32) -> Self {
        self.height_px = Some(height_px);
        self
    }

    pub fn top_offset(mut self, top_px: f32) -> Self {
        self.top_offset_px = Some(top_px);
        self
    }

    pub fn card_bg(mut self, bg: u32) -> Self {
        self.card_bg = Some(bg);
        self
    }

    /// Render a `36px` IDEA window-style header bar with bottom hairline border (IDEA Settings style).
    pub fn header_bar(mut self, enabled: bool) -> Self {
        self.header_bar = enabled;
        self
    }

    /// Omit the title bar completely (e.g. Search Everywhere / Command Palette).
    pub fn headless(mut self) -> Self {
        self.headless = true;
        self
    }

    /// Mount body children flush inside a flex-1 container without default `20px` padding.
    pub fn flush_body(mut self) -> Self {
        self.flush_body = true;
        self
    }

    /// Mount footer children flush without default padded right-aligned wrapper.
    pub fn flush_footer(mut self) -> Self {
        self.flush_footer = true;
        self
    }

    /// Allow clicking outside the dialog on the dimmed scrim to dismiss it (default `false` for true modals).
    pub fn dismiss_on_backdrop(mut self, enabled: bool) -> Self {
        self.dismiss_on_backdrop = enabled;
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    pub fn on_card_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_card_click = Some(Rc::new(handler));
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

        let mut close_btn = IntIconButton::new(
            SharedString::from(format!("{}-close", self.id)),
            "icons/ui/close.svg",
            &self.palette,
        )
        .dialog_close();
        if let Some(cb) = close_cb {
            close_btn = close_btn.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        let p = &self.palette;
        let card_bg = self.card_bg.unwrap_or(t.popover_surface);
        let card_click_cb = self.on_card_click;
        let mut card = div()
            .id(self.id.clone())
            .w(p.s(self.width_px))
            .max_w_full()
            .when_some(self.height_px, |el, h| el.h(p.s(h)).max_h_full())
            .rounded(p.s(OVERLAY_RADIUS_PX as f32))
            .bg(rgb(card_bg))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(p.overlay_shadow())
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                if let Some(cb) = &card_click_cb {
                    cb(ev, window, cx);
                }
            });

        if !self.headless {
            let header = div()
                .h(p.s(36.0))
                .w_full()
                .pl(p.s(if self.header_bar { 12.0 } else { 20.0 }))
                .pr_0()
                .when(self.header_bar, |el| {
                    el.bg(rgb(card_bg))
                        .border_b_1()
                        .border_color(rgb(t.hairline_border))
                })
                .flex()
                .items_center()
                .justify_between()
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.s(8.0))
                        .when_some(self.title_icon, |el, icon| el.child(icon))
                        .child(
                            div()
                                .text_size(p.font(13.0))
                                .font_weight(if self.header_bar {
                                    FontWeight::NORMAL
                                } else {
                                    FontWeight::SEMIBOLD
                                })
                                .text_color(rgb(if self.header_bar {
                                    t.text_primary
                                } else {
                                    t.text_bright
                                }))
                                .child(self.title),
                        ),
                )
                .child(close_btn);
            card = card.child(header);
        }

        if self.flush_body {
            card = card.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .children(self.body),
            );
        } else {
            card = card.child(
                div()
                    .px(p.s(20.0))
                    .pt(p.s(6.0))
                    .pb(p.s(12.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(8.0))
                    .children(self.body),
            );
        }

        if !self.footer.is_empty() {
            if self.flush_footer {
                card = card.children(self.footer);
            } else {
                card = card.child(
                    div()
                        .px(p.s(20.0))
                        .pt(p.s(8.0))
                        .pb(p.s(14.0))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(p.s(12.0))
                        .children(self.footer),
                );
            }
        }

        let mut overlay = div()
            .id(SharedString::from(format!("{}-scrim", self.id)))
            .absolute()
            .inset_0()
            .bg(scrim)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .justify_center()
            .when_some(self.top_offset_px, |el, top| el.items_start().pt(p.s(top)))
            .when(self.top_offset_px.is_none(), |el| el.items_center());

        if self.dismiss_on_backdrop {
            if let Some(cb) = self.on_close {
                overlay = overlay.on_click(move |ev, window, cx| cb(ev, window, cx));
            }
        } else {
            overlay = overlay.on_click(|_, _, cx| cx.stop_propagation());
        }

        overlay.child(card)
    }
}
