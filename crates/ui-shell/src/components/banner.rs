// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::OVERLAY_RADIUS_PX;
use crate::components::palette::{IconSize, IntUiPalette};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntBannerKind {
    Info,
    Warning,
    Error,
    Success,
}

impl IntBannerKind {
    pub fn icon_path(self) -> &'static str {
        match self {
            Self::Info => "icons/ui/info.svg",
            Self::Warning => "icons/ui/warning.svg",
            Self::Error => "icons/ui/error.svg",
            Self::Success => "icons/ui/success.svg",
        }
    }

    /// Renders an official JetBrains Int UI two-tone `16×16` filled status icon
    /// (`comp-notification.json`: `status / info`, `status / warning`, `status / error`, `status / success`).
    pub fn render_status_icon(self, p: &IntUiPalette) -> AnyElement {
        let t = p.tokens;
        let is_dark = p.is_dark();
        match self {
            Self::Info => {
                let circle_bg = if is_dark { 0x3574F0 } else { 0x4682FA };
                div()
                    .w(p.s(16.0))
                    .h(p.s(16.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(p.s(14.0))
                            .h(p.s(14.0))
                            .rounded_full()
                            .bg(rgb(circle_bg))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(p.s(1.5))
                            .child(
                                div()
                                    .w(p.s(2.0))
                                    .h(p.s(2.0))
                                    .rounded_full()
                                    .bg(rgb(t.accent_fg)),
                            )
                            .child(
                                div()
                                    .w(p.s(1.8))
                                    .h(p.s(5.0))
                                    .rounded(p.s(1.0))
                                    .bg(rgb(t.accent_fg)),
                            ),
                    )
                    .into_any_element()
            }
            Self::Warning => {
                let tri_bg = if is_dark { 0xF2C55C } else { 0xFFAF0F };
                let glyph_fg = if is_dark { 0x5E4D33 } else { t.accent_fg };
                div()
                    .relative()
                    .w(p.s(16.0))
                    .h(p.s(16.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(p.icon("icons/ui/warning-triangle.svg", IconSize::Md, tri_bg))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .pt(p.s(3.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(p.s(1.2))
                            .child(
                                div()
                                    .w(p.s(1.8))
                                    .h(p.s(4.6))
                                    .rounded(p.s(1.0))
                                    .bg(rgb(glyph_fg)),
                            )
                            .child(
                                div()
                                    .w(p.s(1.8))
                                    .h(p.s(1.8))
                                    .rounded_full()
                                    .bg(rgb(glyph_fg)),
                            ),
                    )
                    .into_any_element()
            }
            Self::Error => {
                let circle_bg = if is_dark { 0xDB5C5C } else { 0xE55765 };
                div()
                    .w(p.s(16.0))
                    .h(p.s(16.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(p.s(14.0))
                            .h(p.s(14.0))
                            .rounded_full()
                            .bg(rgb(circle_bg))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(p.s(1.5))
                            .child(
                                div()
                                    .w(p.s(1.8))
                                    .h(p.s(5.0))
                                    .rounded(p.s(1.0))
                                    .bg(rgb(t.accent_fg)),
                            )
                            .child(
                                div()
                                    .w(p.s(2.0))
                                    .h(p.s(2.0))
                                    .rounded_full()
                                    .bg(rgb(t.accent_fg)),
                            ),
                    )
                    .into_any_element()
            }
            Self::Success => div()
                .w(p.s(16.0))
                .h(p.s(16.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(p.s(14.0))
                        .h(p.s(14.0))
                        .rounded_full()
                        .bg(rgb(t.success))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path("icons/ui/check.svg")
                                .size(p.s(10.0))
                                .text_color(rgb(t.accent_fg))
                                .flex_shrink_0(),
                        ),
                )
                .into_any_element(),
        }
    }
}

/// Int UI inline notification banner (`8px` radius inline card or borderless docked strip,
/// `1px` semantic border, tinted semantic bg, `16px` semantic status icon, message, optional
/// action link and close button).
#[derive(IntoElement)]
pub struct IntBanner {
    kind: IntBannerKind,
    message: SharedString,
    docked: bool,
    action_label: Option<SharedString>,
    on_action: Option<ClickHandler>,
    on_close: Option<ClickHandler>,
    palette: IntUiPalette,
}

impl IntBanner {
    pub fn new(
        kind: IntBannerKind,
        message: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            docked: false,
            action_label: None,
            on_action: None,
            on_close: None,
            palette: palette.clone(),
        }
    }

    /// Render as a full-bleed docked editor/panel banner (no corner radius, bottom border only).
    pub fn docked(mut self) -> Self {
        self.docked = true;
        self
    }

    pub fn info(message: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        Self::new(IntBannerKind::Info, message, palette)
    }

    pub fn warning(message: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        Self::new(IntBannerKind::Warning, message, palette)
    }

    pub fn error(message: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        Self::new(IntBannerKind::Error, message, palette)
    }

    pub fn success(message: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        Self::new(IntBannerKind::Success, message, palette)
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action_label = Some(label.into());
        self.on_action = Some(Rc::new(handler));
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    /// Resolves `(bg, border, accent_icon_color)` from `IntUiTokens`.
    pub fn resolved_colors(&self) -> (u32, u32, u32) {
        let t = self.palette.tokens;
        match self.kind {
            IntBannerKind::Info => (t.banner_info_bg, t.banner_info_border, t.accent),
            IntBannerKind::Warning => (t.banner_warn_bg, t.banner_warn_border, t.warning),
            IntBannerKind::Error => (t.banner_error_bg, t.banner_error_border, t.danger),
            IntBannerKind::Success => (t.banner_success_bg, t.banner_success_border, t.success),
        }
    }
}

impl RenderOnce for IntBanner {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let (bg, border, _icon_col) = self.resolved_colors();

        let p = &self.palette;
        let action_el = self.action_label.map(|label| {
            let mut link = div()
                .id("int-banner-action")
                .text_size(p.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(t.link))
                .cursor_pointer()
                .hover(move |s| s.text_color(rgb(t.link_hover)).underline())
                .whitespace_nowrap()
                .child(label);
            if let Some(cb) = self.on_action {
                link = link.on_click(move |ev, window, cx| cb(ev, window, cx));
            }
            link
        });

        let close_el = self.on_close.map(|cb| {
            div()
                .id("int-banner-close")
                .w(p.s(20.0))
                .h(p.s(20.0))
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
            .w_full()
            .px(p.s(12.0))
            .py(p.s(12.0))
            .when(!self.docked, |el| {
                el.rounded(p.s(OVERLAY_RADIUS_PX as f32))
                    .border_1()
                    .border_color(rgb(border))
            })
            .when(self.docked, |el| el.border_b_1().border_color(rgb(border)))
            .bg(rgb(bg))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(p.s(8.0))
                    .child(self.kind.render_status_icon(p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(p.font(13.0))
                            .line_height(p.line_height(18.0))
                            .text_color(rgb(t.text_primary))
                            .child(self.message),
                    ),
            )
            .when_some(action_el, |el, act| el.child(act))
            .when_some(close_el, |el, btn| el.child(btn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn banner_variants_resolve_distinct_semantic_colors() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let err = IntBanner::error("Failed to open repository", &p).resolved_colors();
        let ok = IntBanner::success("Pushed to origin/main", &p).resolved_colors();
        assert_ne!(err, ok);
        assert_eq!(err.2, p.tokens.danger);
        assert_eq!(ok.2, p.tokens.success);
        assert_eq!(IntBannerKind::Info.icon_path(), "icons/ui/info.svg");
        assert_eq!(IntBannerKind::Warning.icon_path(), "icons/ui/warning.svg");
        assert_eq!(IntBannerKind::Error.icon_path(), "icons/ui/error.svg");
        assert_eq!(IntBannerKind::Success.icon_path(), "icons/ui/success.svg");
    }
}
