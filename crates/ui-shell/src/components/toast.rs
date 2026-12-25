// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::OVERLAY_RADIUS_PX;
use crate::components::banner::IntBannerKind;
use crate::components::palette::{IconSize, IntUiPalette};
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

    pub fn resolved_icon(&self) -> (&'static str, u32) {
        let t = self.palette.tokens;
        let color = match self.kind {
            IntBannerKind::Info => t.accent,
            IntBannerKind::Warning => t.warning,
            IntBannerKind::Error => t.danger,
            IntBannerKind::Success => t.success,
        };
        (self.kind.icon_path(), color)
    }
}

impl RenderOnce for IntToast {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let (icon_path, icon_col) = self.resolved_icon();
        let p = &self.palette;
        let t = p.tokens;

        let dismiss_el = self.on_dismiss.map(|cb| {
            div()
                .id(SharedString::from(format!("{}-dismiss", self.id)))
                .w(p.s(18.0))
                .h(p.s(18.0))
                .rounded(p.s(4.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(t.hover_surface)))
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .child(p.icon("icons/ui/close.svg", IconSize::Xs, t.text_secondary))
        });

        div()
            .id(self.id)
            .w(p.s(320.0))
            .px(p.s(12.0))
            .py(p.s(10.0))
            .rounded(p.s(OVERLAY_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(p.overlay_shadow())
            .flex()
            .items_start()
            .justify_between()
            .gap(p.s(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(p.s(8.0))
                    .child(div().pt(p.s(1.0)).flex_shrink_0().child(p.icon(
                        icon_path,
                        IconSize::Md,
                        icon_col,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(p.s(2.0))
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(self.title),
                            )
                            .when_some(self.body, |el, msg| {
                                el.child(
                                    div()
                                        .text_size(p.font(12.0))
                                        .line_height(p.line_height(16.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(msg),
                                )
                            }),
                    ),
            )
            .when_some(dismiss_el, |el, btn| el.child(btn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn toast_resolves_semantic_status_svgs() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        assert_eq!(
            IntToast::new("t1", IntBannerKind::Info, "Info", &p)
                .resolved_icon()
                .0,
            "icons/ui/info.svg"
        );
        assert_eq!(
            IntToast::new("t2", IntBannerKind::Warning, "Warn", &p)
                .resolved_icon()
                .0,
            "icons/ui/warning.svg"
        );
        assert_eq!(
            IntToast::new("t3", IntBannerKind::Error, "Err", &p)
                .resolved_icon()
                .0,
            "icons/ui/error.svg"
        );
        assert_eq!(
            IntToast::new("t4", IntBannerKind::Success, "Ok", &p)
                .resolved_icon()
                .0,
            "icons/ui/success.svg"
        );
    }
}
