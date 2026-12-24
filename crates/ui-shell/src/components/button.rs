// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::{IconSize, IntUiPalette};
use crate::{
    BUTTON_HEIGHT_COMPACT_PX, BUTTON_HEIGHT_PX, CONTROL_PADDING_X_COMPACT_PX, CONTROL_PADDING_X_PX,
    CONTROL_RADIUS_PX,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntButtonVariant {
    Primary,
    Secondary,
    Ghost,
    Danger,
    Toggle(bool),
}


/// Int UI desktop button (`28px` default / `24px` compact, `4px` radius, adaptive width for CJK/EN,
/// explicit Default / Hover / Pressed / Focused / Disabled / Active states, zero-shift focus ring).
#[derive(IntoElement)]
pub struct IntButton {
    id: ElementId,
    label: SharedString,
    variant: IntButtonVariant,
    compact: bool,
    icon: Option<(&'static str, Option<u32>)>,
    disabled: bool,
    focused: bool,
    tooltip: Option<SharedString>,
    palette: IntUiPalette,
    on_click: Option<ClickHandler>,
}

impl IntButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant: IntButtonVariant::Secondary,
            compact: false,
            icon: None,
            disabled: false,
            focused: false,
            tooltip: None,
            palette: palette.clone(),
            on_click: None,
        }
    }

    pub fn variant(mut self, variant: IntButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn icon(mut self, path: &'static str) -> Self {
        self.icon = Some((path, None));
        self
    }

    pub fn icon_colored(mut self, path: &'static str, color: u32) -> Self {
        self.icon = Some((path, Some(color)));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IntButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            BUTTON_HEIGHT_PX as f32
        };
        let pad_x = if self.compact {
            p.s(CONTROL_PADDING_X_COMPACT_PX as f32)
        } else {
            p.s(CONTROL_PADDING_X_PX as f32)
        };
        let min_w_px = if self.compact { 0.0 } else { 72.0 };
        let text_px = if self.compact { 12.0 } else { 13.0 };

        let is_dark = self.palette.is_dark();
        let dual_ring = matches!(
            self.variant,
            IntButtonVariant::Primary | IntButtonVariant::Danger
        );
        let (bg, hover_bg, pressed_bg, fg, border_col, hover_border) = if self.disabled {
            (
                None,
                t.disabled_bg,
                t.disabled_bg,
                t.disabled_fg,
                Some(t.hairline_border),
                None,
            )
        } else {
            match self.variant {
                IntButtonVariant::Primary => (
                    Some(t.accent),
                    t.accent_hover,
                    t.accent_pressed,
                    t.accent_fg,
                    Some(t.accent),
                    Some(t.accent_hover),
                ),
                IntButtonVariant::Secondary => {
                    if is_dark {
                        (
                            None,
                            t.island_tab_bg,
                            t.panel_surface,
                            t.text_primary,
                            Some(t.control_border),
                            Some(t.text_muted),
                        )
                    } else {
                        (
                            Some(t.island_bg),
                            t.island_bg,
                            t.panel_surface,
                            t.text_primary,
                            Some(t.control_border),
                            Some(t.segmented_selected_border),
                        )
                    }
                }
                IntButtonVariant::Ghost => (
                    None,
                    t.hover_surface,
                    t.pressed_surface,
                    t.text_secondary,
                    None,
                    None,
                ),
                IntButtonVariant::Danger => (
                    Some(t.danger),
                    t.danger_hover,
                    t.danger_pressed,
                    t.danger_fg,
                    Some(t.danger),
                    Some(t.danger_hover),
                ),
                IntButtonVariant::Toggle(true) => (
                    Some(t.selected_active),
                    t.selected_active,
                    t.pressed_surface,
                    t.text_primary,
                    Some(t.focus_ring),
                    Some(t.focus_ring),
                ),
                IntButtonVariant::Toggle(false) => (
                    None,
                    t.hover_surface,
                    t.pressed_surface,
                    t.text_secondary,
                    Some(t.control_border),
                    Some(t.control_border),
                ),
            }
        };

        let radius = p.s(CONTROL_RADIUS_PX as f32);
        let mut btn = div()
            .id(self.id)
            .relative()
            .h(p.s(height_px))
            .when(min_w_px > 0.0, |el| el.min_w(p.s(min_w_px)))
            .px(pad_x)
            .rounded(radius)
            .flex()
            .items_center()
            .justify_center()
            .gap(p.s(5.0))
            .flex_shrink_0()
            .whitespace_nowrap()
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when_some(border_col, |el, c| {
                el.border_1().border_color(rgb(if self.focused && !self.disabled && !dual_ring {
                    t.focus_ring
                } else {
                    c
                }))
            })
            // Crisp IntelliJ Islands double-line focus ring (pure vector borders, zero drop-shadow blur)
            .when(self.focused && !self.disabled && dual_ring, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset(px(-3.0))
                        .rounded(p.s(CONTROL_RADIUS_PX as f32 + 2.5))
                        .border_2()
                        .border_color(rgb(t.focus_ring)),
                )
            })
            .when(!self.disabled, |el| {
                el.cursor_pointer()
                    .hover(move |s| {
                        let s = s.bg(rgb(hover_bg));
                        if let Some(hb) = hover_border {
                            s.border_color(rgb(hb))
                        } else {
                            s
                        }
                    })
                    .active(move |s| s.bg(rgb(pressed_bg)).border_1().border_color(rgb(t.focus_ring)))
            })
            .when_some(self.icon, |el, (path, custom_color)| {
                let icon_col = if self.disabled {
                    t.disabled_fg
                } else {
                    custom_color.unwrap_or(fg)
                };
                el.child(p.icon(
                    path,
                    if self.compact {
                        IconSize::Sm
                    } else {
                        IconSize::Md
                    },
                    icon_col,
                ))
            })
            .child(
                div()
                    .text_size(p.font(text_px))
                    .font_weight(match self.variant {
                        IntButtonVariant::Primary | IntButtonVariant::Danger => FontWeight::MEDIUM,
                        _ => FontWeight::NORMAL,
                    })
                    .text_color(rgb(fg))
                    .child(self.label),
            );

        if let Some(tip) = self.tooltip {
            btn = btn.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        }

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            btn = btn.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        btn
    }
}

/// Int UI Split Button: primary action segment + `1px` vertical divider + `22px` dropdown trigger.
#[derive(IntoElement)]
pub struct IntSplitButton {
    id: ElementId,
    label: SharedString,
    variant: IntButtonVariant,
    compact: bool,
    disabled: bool,
    focused: bool,
    palette: IntUiPalette,
    on_primary_click: Option<ClickHandler>,
    on_menu_click: Option<ClickHandler>,
}

impl IntSplitButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant: IntButtonVariant::Secondary,
            compact: false,
            disabled: false,
            focused: false,
            palette: palette.clone(),
            on_primary_click: None,
            on_menu_click: None,
        }
    }

    pub fn variant(mut self, variant: IntButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn on_primary_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_primary_click = Some(Rc::new(handler));
        self
    }

    pub fn on_menu_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_menu_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IntSplitButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            BUTTON_HEIGHT_PX as f32
        };
        let text_px = if self.compact { 12.0 } else { 13.0 };
        let is_primary = self.variant == IntButtonVariant::Primary;

        let (bg, hover_bg, pressed_bg, fg, border_col, divider_col) = if self.disabled {
            (
                None,
                t.disabled_bg,
                t.disabled_bg,
                t.disabled_fg,
                t.hairline_border,
                t.hairline_border,
            )
        } else if is_primary {
            (
                Some(t.accent),
                t.accent_hover,
                t.accent_pressed,
                t.accent_fg,
                t.accent,
                t.accent_pressed,
            )
        } else {
            (
                if self.palette.is_dark() {
                    None
                } else {
                    Some(t.island_bg)
                },
                if self.palette.is_dark() {
                    t.island_tab_bg
                } else {
                    t.hover_surface
                },
                t.pressed_surface,
                t.text_primary,
                t.control_border,
                t.control_border,
            )
        };

        let mut primary_seg = div()
            .id(SharedString::from(format!("{}-primary", self.id)))
            .h_full()
            .px(p.s(8.0))
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .when(!self.disabled, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .active(move |s| s.bg(rgb(pressed_bg)))
            })
            .child(
                div()
                    .text_size(p.font(text_px))
                    .font_weight(if is_primary {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(fg))
                    .child(self.label),
            );
        if !self.disabled
            && let Some(cb) = self.on_primary_click
        {
            primary_seg = primary_seg.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        let mut menu_seg = div()
            .id(SharedString::from(format!("{}-menu", self.id)))
            .w(p.s(22.0))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .when(!self.disabled, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover_bg)))
                    .active(move |s| s.bg(rgb(pressed_bg)))
            })
            .child(p.icon("icons/ui/chevron-down.svg", IconSize::Xs, fg));
        if !self.disabled
            && let Some(cb) = self.on_menu_click
        {
            menu_seg = menu_seg.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        div()
            .id(self.id)
            .relative()
            .h(p.s(height_px))
            .rounded(p.s(CONTROL_RADIUS_PX as f32))
            .border_1()
            .border_color(rgb(if self.focused && !self.disabled && !is_primary {
                t.focus_ring
            } else {
                border_col
            }))
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when(self.focused && !self.disabled && is_primary, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset(px(-3.0))
                        .rounded(p.s(CONTROL_RADIUS_PX as f32 + 2.5))
                        .border_2()
                        .border_color(rgb(t.focus_ring)),
                )
            })
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(primary_seg)
            .child(div().w(px(1.0)).h_full().bg(rgb(divider_col)))
            .child(menu_seg)
    }
}

/// Int UI text link (`13px`, `t.link` with hover underline, optional external icon, focus ring).
#[derive(IntoElement)]
pub struct IntLink {
    id: ElementId,
    label: SharedString,
    external: bool,
    disabled: bool,
    focused: bool,
    palette: IntUiPalette,
    on_click: Option<ClickHandler>,
}

impl IntLink {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            external: false,
            disabled: false,
            focused: false,
            palette: palette.clone(),
            on_click: None,
        }
    }

    pub fn external(mut self, external: bool) -> Self {
        self.external = external;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IntLink {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        let fg = if self.disabled { t.disabled_fg } else { t.link };
        let mut el = div()
            .id(self.id)
            .px(p.s(2.0))
            .rounded(p.s(3.0))
            .flex()
            .items_center()
            .gap(p.s(4.0))
            .text_size(p.font(13.0))
            .text_color(rgb(fg))
            .when(self.focused && !self.disabled, |d| {
                d.border_1().border_color(rgb(t.focus_ring))
            })
            .when(!self.disabled, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.text_color(rgb(t.link_hover)).underline())
            })
            .child(self.label)
            .when(self.external, |d| {
                d.child(p.icon("icons/ui/external.svg", IconSize::Xs, fg))
            });

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            el = el.on_click(move |ev, window, cx| cb(ev, window, cx));
        }
        el
    }
}

/// Square Int UI icon button for Main Toolbar, Tool Window Stripes, Panel Headers, and row actions.
#[derive(IntoElement)]
pub struct IntIconButton {
    id: ElementId,
    icon_path: &'static str,
    icon_color: Option<u32>,
    size_px: f32,
    icon_size: IconSize,
    radius_px: f32,
    active: bool,
    selected_inactive: bool,
    stripe_style: bool,
    dialog_close: bool,
    disabled: bool,
    focused: bool,
    badge_dot: Option<u32>,
    tooltip: Option<SharedString>,
    palette: IntUiPalette,
    on_click: Option<ClickHandler>,
}

impl IntIconButton {
    pub fn new(id: impl Into<ElementId>, icon_path: &'static str, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            icon_path,
            icon_color: None,
            size_px: BUTTON_HEIGHT_PX as f32,
            icon_size: IconSize::Md,
            radius_px: CONTROL_RADIUS_PX as f32,
            active: false,
            selected_inactive: false,
            stripe_style: false,
            dialog_close: false,
            disabled: false,
            focused: false,
            badge_dot: None,
            tooltip: None,
            palette: palette.clone(),
            on_click: None,
        }
    }

    pub fn compact(mut self) -> Self {
        self.size_px = 22.0;
        self.icon_size = IconSize::Sm;
        self
    }

    /// Official Figma Int UI Kit `Toolbar / Icon` (`24x24px` compact target with `16x16px` icon, `4px` radius).
    pub fn toolbar(mut self) -> Self {
        self.size_px = BUTTON_HEIGHT_COMPACT_PX as f32;
        self.icon_size = IconSize::Md;
        self.radius_px = CONTROL_RADIUS_PX as f32;
        self
    }

    /// IntelliJ Islands Main Toolbar button (`28x28px` target, `16x16px` icon, `6px` radius).
    pub fn main_toolbar(mut self) -> Self {
        self.size_px = 28.0;
        self.icon_size = IconSize::Md;
        self.radius_px = 6.0;
        self
    }

    /// IntelliJ Islands Tool Window Stripe button (`32x32px` target, `20x20px` icon, `6px` radius).
    pub fn stripe_style(mut self) -> Self {
        self.stripe_style = true;
        self.size_px = 32.0;
        self.icon_size = IconSize::Lg;
        self.radius_px = 6.0;
        self
    }

    /// Native IntelliJ / Windows dialog titlebar close button (`40x36px` flush right, transparent at rest, red on hover).
    pub fn dialog_close(mut self) -> Self {
        self.dialog_close = true;
        self.size_px = 36.0;
        self.icon_size = IconSize::Md;
        self.radius_px = 0.0;
        self.icon_color = Some(self.palette.tokens.text_secondary);
        self
    }

    pub fn icon_color(mut self, color: u32) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Official Jewel `IconButtonColors.backgroundSelected` (panel open, another pane focused).
    pub fn selected_inactive(mut self, selected_inactive: bool) -> Self {
        self.selected_inactive = selected_inactive;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn badge_dot(mut self, color: u32) -> Self {
        self.badge_dot = Some(color);
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IntIconButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let bg = if self.disabled {
            None
        } else if self.active {
            Some(if self.stripe_style {
                t.accent
            } else {
                t.selected_active
            })
        } else if self.selected_inactive {
            Some(if self.stripe_style {
                t.stripe_selected_inactive
            } else {
                t.selected_inactive
            })
        } else {
            None
        };
        let icon_col = if self.disabled {
            t.disabled_fg
        } else if self.active && self.stripe_style {
            t.accent_fg
        } else if self.selected_inactive && self.stripe_style {
            t.text_primary
        } else {
            self.icon_color.unwrap_or(if self.active {
                t.accent
            } else {
                t.icon_default
            })
        };
        let cutout_ring_bg = bg.unwrap_or(t.island_frame_bg);

        let width_px = if self.dialog_close {
            40.0
        } else {
            self.size_px
        };

        let p = &self.palette;
        let mut btn = div()
            .id(self.id)
            .relative()
            .w(p.s(width_px))
            .h(p.s(self.size_px))
            .rounded(p.s(self.radius_px))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .text_color(rgb(icon_col))
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when(self.focused && !self.disabled, |el| {
                el.border_1().border_color(rgb(t.focus_ring))
            })
            .when(!self.disabled && !self.active && self.dialog_close, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(rgb(0xC42B1C)).text_color(rgb(0xFFFFFF)))
                    .active(|s| s.bg(rgb(0xA82417)).text_color(rgb(0xFFFFFF)))
            })
            .when(!self.disabled && !self.active && !self.dialog_close, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .active(move |s| s.bg(rgb(t.pressed_surface)))
            })
            .when(!self.disabled && self.active, |el| el.cursor_pointer())
            .child(if self.dialog_close {
                svg()
                    .path(self.icon_path)
                    .size(p.s(self.icon_size.px_f32()))
                    .flex_shrink_0()
            } else {
                p.icon(self.icon_path, self.icon_size, icon_col)
            })
            .when_some(self.badge_dot, |el, dot_col| {
                el.child(
                    div()
                        .absolute()
                        .top(p.s(3.0))
                        .right(p.s(3.0))
                        .w(p.s(8.0))
                        .h(p.s(8.0))
                        .rounded_full()
                        .bg(rgb(dot_col))
                        .border(px(1.5))
                        .border_color(rgb(cutout_ring_bg)),
                )
            });

        if let Some(tip) = self.tooltip {
            btn = btn.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        }

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            btn = btn.on_click(move |ev, window, cx| cb(ev, window, cx));
        }

        btn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn split_button_and_link_builders_construct_cleanly() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let split = IntSplitButton::new("commit-push", "Commit and Push", &p)
            .variant(IntButtonVariant::Primary)
            .focused(true);
        assert_eq!(split.variant, IntButtonVariant::Primary);
        assert!(split.focused);

        let link = IntLink::new("docs-link", "Open Docs", &p).external(true);
        assert!(link.external);
        assert!(!link.disabled);
    }

    #[::core::prelude::v1::test]
    fn primary_and_secondary_buttons_preserve_focus_state() {
        let p = IntUiPalette::from_mode(IntUiMode::Light);
        let ok = IntButton::new("ok", "OK", &p)
            .variant(IntButtonVariant::Primary)
            .focused(true);
        let cancel = IntButton::new("cancel", "Cancel", &p).focused(true);
        assert!(ok.focused);
        assert!(cancel.focused);
    }
}
