// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::OVERLAY_RADIUS_PX;
use crate::components::banner::IntBannerKind;
use crate::components::palette::{IconSize, IntUiPalette, icon_svg_sized};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Int UI bottom-right floating notification balloon (`8px` radius, `overlay_shadow()`,
/// semantic icon + title + optional body + dismiss button).
#[derive(IntoElement)]
pub struct IntToast {
    id: ElementId,
    kind: IntBannerKind,
    title: SharedString,
    body: Option<SharedString>,
    palette: IntUiPalette,
    on_dismiss: Option<ClickHandler>,
}

impl IntToast {
    pub fn new(
        id: impl Into<ElementId>,
        kind: IntBannerKind,
        title: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            title: title.into(),
            body: None,
            palette: palette.clone(),
            on_dismiss: None,
        }
    }

    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn on_dismiss(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IntToast {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let (icon_path, icon_col) = match self.kind {
            IntBannerKind::Info => ("icons/ui/search.svg", t.accent),
            IntBannerKind::Warning => ("icons/ui/lock.svg", t.warning),
            IntBannerKind::Error => ("icons/ui/close.svg", t.danger),
            IntBannerKind::Success => ("icons/ui/check.svg", t.git_added),
        };

        let dismiss_el = self.on_dismiss.map(|cb| {
            div()
                .id(SharedString::from(format!("{}-dismiss", self.id)))
                .w(px(18.0))
                .h(px(18.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(t.hover_surface)))
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .child(icon_svg_sized(
                    "icons/ui/close.svg",
                    IconSize::Xs,
                    t.text_secondary,
                ))
        });

        div()
            .id(self.id)
            .w(px(320.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(OVERLAY_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(self.palette.overlay_shadow())
            .flex()
            .items_start()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded_full()
                            .bg(rgb(t.hover_surface))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(icon_svg_sized(icon_path, IconSize::Xs, icon_col)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(self.title),
                            )
                            .when_some(self.body, |el, msg| {
                                el.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(rgb(t.text_secondary))
                                        .child(msg),
                                )
                            }),
                    ),
            )
            .when_some(dismiss_el, |el, btn| el.child(btn))
    }
}
