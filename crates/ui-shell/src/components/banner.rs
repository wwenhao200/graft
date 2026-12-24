// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::{IconSize, IntUiPalette, icon_svg_sized};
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

/// Int UI inline notification banner (`6px` radius, `1px` semantic border, tinted semantic bg,
/// `16px` status icon, message, optional action link and close button).
#[derive(IntoElement)]
pub struct IntBanner {
    kind: IntBannerKind,
    message: SharedString,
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
            action_label: None,
            on_action: None,
            on_close: None,
            palette: palette.clone(),
        }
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
        let (bg, border, icon_col) = self.resolved_colors();
        let icon_path = match self.kind {
            IntBannerKind::Info => "icons/ui/search.svg",
            IntBannerKind::Warning => "icons/ui/lock.svg",
            IntBannerKind::Error => "icons/ui/close.svg",
            IntBannerKind::Success => "icons/ui/check.svg",
        };

        let action_el = self.action_label.map(|label| {
            let mut link = div()
                .id("int-banner-action")
                .text_size(px(12.5))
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
                .w(px(20.0))
                .h(px(20.0))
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
            .w_full()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_svg_sized(icon_path, IconSize::Md, icon_col))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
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
    }
}
