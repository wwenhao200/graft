// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::focus_ring::{
    focus_ring_filled, focus_ring_outlined, focus_ring_outlined_bordered, is_activation_key,
    keyboard_click_event, use_control_focus_handle,
};
use crate::components::palette::{IconSize, IntUiPalette};
use crate::{
    BUTTON_HEIGHT_COMPACT_PX, BUTTON_HEIGHT_PX, BUTTON_MIN_WIDTH_PX, BUTTON_PADDING_X_PX,
    CONTROL_PADDING_X_PX, CONTROL_RADIUS_PX,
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

/// Resolved color tokens for an `IntButton` state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedButtonStyle {
    pub bg: Option<u32>,
    pub hover_bg: Option<u32>,
    pub pressed_bg: u32,
    pub fg: u32,
    pub border: Option<u32>,
    pub hover_border: Option<u32>,
    pub pressed_border: Option<u32>,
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

    /// Resolves button colors strictly aligned to JetBrains Jewel `IntUiButtonStyling.kt`.
    pub fn resolved_style(&self) -> ResolvedButtonStyle {
        let t = self.palette.tokens;
        let is_dark = self.palette.is_dark();
        if self.disabled {
            let (bg, fg, border) = match self.variant {
                IntButtonVariant::Ghost => (None, t.disabled_fg, None),
                IntButtonVariant::Secondary
                | IntButtonVariant::Toggle(_)
                | IntButtonVariant::Primary
                | IntButtonVariant::Danger => {
                    if is_dark {
                        (Some(t.control_border), 0x868A91, None)
                    } else {
                        (Some(t.disabled_bg), t.disabled_fg, None)
                    }
                }
            };
            return ResolvedButtonStyle {
                bg,
                hover_bg: None,
                pressed_bg: bg.unwrap_or(t.disabled_bg),
                fg,
                border,
                hover_border: None,
                pressed_border: None,
            };
        }
        match self.variant {
            IntButtonVariant::Primary => ResolvedButtonStyle {
                bg: Some(t.accent),
                hover_bg: Some(t.accent_hover),
                pressed_bg: t.accent_pressed,
                fg: t.accent_fg,
                border: None,
                hover_border: None,
                pressed_border: None,
            },
            IntButtonVariant::Secondary => {
                if is_dark {
                    ResolvedButtonStyle {
                        bg: None,
                        hover_bg: None,
                        pressed_bg: t.pressed_surface,
                        fg: t.text_primary,
                        border: Some(t.control_border),
                        hover_border: Some(t.text_muted),
                        pressed_border: Some(t.control_border_pressed),
                    }
                } else {
                    ResolvedButtonStyle {
                        bg: Some(t.island_bg),
                        hover_bg: None,
                        pressed_bg: t.pressed_surface,
                        fg: t.text_primary,
                        border: Some(t.control_border),
                        hover_border: Some(t.segmented_selected_border),
                        pressed_border: Some(t.control_border_pressed),
                    }
                }
            }
            IntButtonVariant::Ghost => ResolvedButtonStyle {
                bg: None,
                hover_bg: Some(t.hover_surface),
                pressed_bg: t.pressed_surface,
                fg: t.text_secondary,
                border: None,
                hover_border: None,
                pressed_border: None,
            },
            IntButtonVariant::Danger => ResolvedButtonStyle {
                bg: Some(t.danger),
                hover_bg: Some(t.danger_hover),
                pressed_bg: t.danger_pressed,
                fg: t.danger_fg,
                border: None,
                hover_border: None,
                pressed_border: None,
            },
            IntButtonVariant::Toggle(true) => ResolvedButtonStyle {
                bg: Some(t.selected_active),
                hover_bg: Some(t.selected_active),
                pressed_bg: t.pressed_surface,
                fg: t.text_primary,
                border: Some(t.focus_ring),
                hover_border: Some(t.focus_ring),
                pressed_border: Some(t.focus_ring),
            },
            IntButtonVariant::Toggle(false) => ResolvedButtonStyle {
                bg: None,
                hover_bg: Some(t.hover_surface),
                pressed_bg: t.pressed_surface,
                fg: t.text_secondary,
                border: Some(t.control_border),
                hover_border: Some(t.control_border),
                pressed_border: Some(t.control_border_pressed),
            },
        }
    }
}

impl RenderOnce for IntButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ResolvedButtonStyle {
            bg,
            hover_bg,
            pressed_bg,
            fg,
            border: border_col,
            hover_border,
            pressed_border,
        } = self.resolved_style();
        let p = &self.palette;
        let t = p.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            BUTTON_HEIGHT_PX as f32
        };
        let pad_x = if self.compact {
            p.s(CONTROL_PADDING_X_PX as f32)
        } else {
            p.s(BUTTON_PADDING_X_PX as f32)
        };
        let min_w_px = if self.compact {
            0.0
        } else {
            BUTTON_MIN_WIDTH_PX as f32
        };
        let text_px = if self.compact { 12.0 } else { 13.0 };
        let gap_px = if self.compact { 5.0 } else { 6.0 };

        let dual_ring = matches!(
            self.variant,
            IntButtonVariant::Primary | IntButtonVariant::Danger
        );

        let focus_handle = (!self.disabled).then(|| use_control_focus_handle(&self.id, window, cx));
        let is_focused = !self.disabled
            && (self.focused || focus_handle.as_ref().is_some_and(|h| h.is_focused(window)));

        let effective_border = if is_focused && !dual_ring && border_col.is_some() {
            Some(t.focus_ring)
        } else {
            border_col
        };
        let radius_px = CONTROL_RADIUS_PX as f32;
        let mut btn = div()
            .id(self.id)
            .when_some(focus_handle.as_ref(), |el, fh| el.track_focus(fh))
            .relative()
            .h(p.s(height_px))
            .when(min_w_px > 0.0, |el| el.min_w(p.s(min_w_px)))
            .px(pad_x)
            .rounded(p.s(radius_px))
            .flex()
            .items_center()
            .justify_center()
            .gap(p.s(gap_px))
            .flex_shrink_0()
            .whitespace_nowrap()
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when_some(effective_border, |el, c| el.border_1().border_color(rgb(c)))
            .when(is_focused, |el| {
                el.child(if dual_ring {
                    focus_ring_filled(radius_px, t.focus_ring, t.focus_ring_inner, p)
                } else if effective_border.is_some() {
                    focus_ring_outlined_bordered(radius_px, t.focus_ring, p)
                } else {
                    focus_ring_outlined(radius_px, t.focus_ring, p)
                })
            })
            .when(!self.disabled, |el| {
                let effective_hover_border = if is_focused { None } else { hover_border };
                el.cursor_pointer()
                    .hover(move |s| {
                        let s = if let Some(hbg) = hover_bg {
                            s.bg(rgb(hbg))
                        } else {
                            s
                        };
                        if let Some(hb) = effective_hover_border {
                            s.border_color(rgb(hb))
                        } else {
                            s
                        }
                    })
                    .active(move |s| {
                        let s = s.bg(rgb(pressed_bg));
                        if let Some(pb) = pressed_border {
                            s.border_color(rgb(pb))
                        } else {
                            s
                        }
                    })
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
                    .font_weight(if dual_ring && !self.disabled {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(fg))
                    .child(self.label),
            );

        if let Some(tip) = self.tooltip {
            btn = btn.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        }

        if !self.disabled {
            if let Some(cb) = self.on_click {
                let cb_key = Rc::clone(&cb);
                let fh_click = focus_handle.clone();
                btn = btn
                    .on_click(move |ev, window, cx| {
                        if let Some(fh) = &fh_click {
                            window.focus(fh, cx);
                        }
                        cb(ev, window, cx);
                    })
                    .on_key_down(move |ev, window, cx| {
                        if is_activation_key(ev) {
                            cx.stop_propagation();
                            cb_key(&keyboard_click_event(ev), window, cx);
                        }
                    });
            } else if let Some(fh_click) = focus_handle {
                btn = btn.on_click(move |_, window, cx| {
                    window.focus(&fh_click, cx);
                });
            }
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

    pub fn resolved_divider_color(&self) -> u32 {
        let t = self.palette.tokens;
        if self.disabled {
            t.disabled_border
        } else if self.variant == IntButtonVariant::Primary {
            t.accent_split_divider
        } else {
            t.control_border
        }
    }
}

impl RenderOnce for IntSplitButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let divider_col = self.resolved_divider_color();
        let p = &self.palette;
        let t = p.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            BUTTON_HEIGHT_PX as f32
        };
        let pad_x = if self.compact {
            CONTROL_PADDING_X_PX as f32
        } else {
            BUTTON_PADDING_X_PX as f32
        };
        let menu_w_px = if self.compact { 22.0 } else { 24.0 };
        let text_px = if self.compact { 12.0 } else { 13.0 };
        let is_primary = self.variant == IntButtonVariant::Primary;

        let (bg, hover_bg, pressed_bg, fg, border_col) = if self.disabled {
            (None, None, t.disabled_bg, t.disabled_fg, t.disabled_border)
        } else if is_primary {
            (
                Some(t.accent),
                Some(t.accent_hover),
                t.accent_pressed,
                t.accent_fg,
                t.accent,
            )
        } else {
            (
                if self.palette.is_dark() {
                    None
                } else {
                    Some(t.island_bg)
                },
                None,
                t.pressed_surface,
                t.text_primary,
                t.control_border,
            )
        };

        let focus_handle = (!self.disabled).then(|| use_control_focus_handle(&self.id, window, cx));
        let is_focused = !self.disabled
            && (self.focused || focus_handle.as_ref().is_some_and(|h| h.is_focused(window)));

        let mut primary_seg = div()
            .id(SharedString::from(format!("{}-primary", self.id)))
            .h_full()
            .px(p.s(pad_x))
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .when(!self.disabled, |el| {
                el.cursor_pointer()
                    .when_some(hover_bg, |el, hbg| el.hover(move |s| s.bg(rgb(hbg))))
                    .active(move |s| s.bg(rgb(pressed_bg)))
            })
            .child(
                div()
                    .text_size(p.font(text_px))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(fg))
                    .child(self.label),
            );
        let key_primary_cb = self.on_primary_click.clone();
        if !self.disabled
            && let Some(cb) = self.on_primary_click
        {
            let fh_click = focus_handle.clone();
            primary_seg = primary_seg.on_click(move |ev, window, cx| {
                if let Some(fh) = &fh_click {
                    window.focus(fh, cx);
                }
                cb(ev, window, cx);
            });
        }

        let mut menu_seg = div()
            .id(SharedString::from(format!("{}-menu", self.id)))
            .w(p.s(menu_w_px))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .when(!self.disabled, |el| {
                el.cursor_pointer()
                    .when_some(hover_bg, |el, hbg| el.hover(move |s| s.bg(rgb(hbg))))
                    .active(move |s| s.bg(rgb(pressed_bg)))
            })
            .child(p.icon("icons/ui/chevron-down.svg", IconSize::Xs, fg));
        if !self.disabled
            && let Some(cb) = self.on_menu_click
        {
            let fh_click = focus_handle.clone();
            menu_seg = menu_seg.on_click(move |ev, window, cx| {
                if let Some(fh) = &fh_click {
                    window.focus(fh, cx);
                }
                cb(ev, window, cx);
            });
        }

        let radius_px = CONTROL_RADIUS_PX as f32;
        let mut root = div()
            .id(self.id)
            .when_some(focus_handle.as_ref(), |el, fh| el.track_focus(fh))
            .relative()
            .h(p.s(height_px))
            .rounded(p.s(radius_px))
            .when(self.disabled || !is_primary, |el| {
                el.border_1()
                    .border_color(rgb(if is_focused { t.focus_ring } else { border_col }))
            })
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when(is_focused, |el| {
                el.child(if is_primary {
                    focus_ring_filled(radius_px, t.focus_ring, t.focus_ring_inner, p)
                } else {
                    focus_ring_outlined_bordered(radius_px, t.focus_ring, p)
                })
            })
            .flex_shrink_0()
            .child(
                // Inner clip wrapper keeps segment hover/active fills inside the 4px corners
                // without clipping the outer 2px vector focus ring.
                div()
                    .size_full()
                    .rounded(p.s(radius_px))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .child(primary_seg)
                    .child(div().w(px(1.0)).h_full().bg(rgb(divider_col)))
                    .child(menu_seg),
            );
        if !self.disabled
            && let Some(cb) = key_primary_cb
        {
            root = root.on_key_down(move |ev, window, cx| {
                if is_activation_key(ev) {
                    cx.stop_propagation();
                    cb(&keyboard_click_event(ev), window, cx);
                }
            });
        }
        root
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        let fg = if self.disabled { t.disabled_fg } else { t.link };
        let focus_handle = (!self.disabled).then(|| use_control_focus_handle(&self.id, window, cx));
        let is_focused = !self.disabled
            && (self.focused || focus_handle.as_ref().is_some_and(|h| h.is_focused(window)));
        let mut el = div()
            .id(self.id)
            .when_some(focus_handle.as_ref(), |d, fh| d.track_focus(fh))
            .relative()
            .px(p.s(2.0))
            .rounded(p.s(3.0))
            .flex()
            .items_center()
            .gap(p.s(4.0))
            .text_size(p.font(13.0))
            .text_color(rgb(fg))
            .when(is_focused, |d| {
                d.child(focus_ring_outlined(3.0, t.focus_ring, p))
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
            let cb_key = Rc::clone(&cb);
            el = el
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .on_key_down(move |ev, window, cx| {
                    if is_activation_key(ev) {
                        cx.stop_propagation();
                        cb_key(&keyboard_click_event(ev), window, cx);
                    }
                });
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
    has_dropdown: bool,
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
            has_dropdown: false,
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

    /// Official Figma Int UI Kit `Toolbar / Icon` (`26x26px` target with `16x16px` icon, `4px` radius).
    pub fn toolbar(mut self) -> Self {
        self.size_px = 26.0;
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

    /// Native IntelliJ / Windows dialog titlebar close button (`44x40px` flush right,
    /// transparent at rest, red on hover), matching `DIALOG_TITLEBAR_HEIGHT_PX`.
    pub fn dialog_close(mut self) -> Self {
        self.dialog_close = true;
        self.size_px = crate::DIALOG_TITLEBAR_HEIGHT_PX as f32;
        self.icon_size = IconSize::Sm;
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

    /// Show IntelliJ's bottom-right corner triangle indicator for icon buttons that open a dropdown menu.
    pub fn has_dropdown(mut self) -> Self {
        self.has_dropdown = true;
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
            44.0
        } else {
            self.size_px
        };

        let focus_handle = (!self.disabled).then(|| use_control_focus_handle(&self.id, window, cx));
        let is_focused = !self.disabled
            && (self.focused || focus_handle.as_ref().is_some_and(|h| h.is_focused(window)));

        let p = &self.palette;
        let mut btn = div()
            .id(self.id)
            .when(self.dialog_close, |el| el.group("dialog-close"))
            .when_some(focus_handle.as_ref(), |el, fh| el.track_focus(fh))
            .relative()
            .w(p.s(width_px))
            .h(p.s(self.size_px))
            .when(self.dialog_close, |el| {
                el.rounded_tr(p.s((crate::OVERLAY_RADIUS_PX as f32 - 1.0).max(0.0)))
            })
            .when(!self.dialog_close, |el| el.rounded(p.s(self.radius_px)))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .text_color(rgb(icon_col))
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when(is_focused, |el| {
                el.child(if self.dialog_close {
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_tr(p.s((crate::OVERLAY_RADIUS_PX as f32 - 1.0).max(0.0)))
                        .border_2()
                        .border_color(rgb(t.focus_ring))
                } else {
                    focus_ring_outlined(self.radius_px, t.focus_ring, p)
                })
            })
            .when(!self.disabled && !self.active && self.dialog_close, |el| {
                el.cursor_pointer()
                    .hover(move |s| {
                        s.bg(rgb(t.dialog_close_hover_bg))
                            .text_color(rgb(t.dialog_close_hover_fg))
                    })
                    .active(move |s| {
                        s.bg(rgb(t.dialog_close_pressed_bg))
                            .text_color(rgb(t.dialog_close_hover_fg))
                    })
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
                    .text_color(rgb(icon_col))
                    .group_hover("dialog-close", move |s| {
                        s.text_color(rgb(t.dialog_close_hover_fg))
                    })
                    .flex_shrink_0()
            } else {
                p.icon(self.icon_path, self.icon_size, icon_col)
            })
            .when(self.has_dropdown, |el| {
                el.child(
                    svg()
                        .path("icons/ui/dropdown-corner.svg")
                        .absolute()
                        .bottom(p.s(3.0))
                        .right(p.s(3.0))
                        .size(p.s(5.0))
                        .text_color(rgb(icon_col))
                        .flex_shrink_0(),
                )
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
            let cb_key = Rc::clone(&cb);
            btn = btn
                .on_mouse_down(MouseButton::Left, |_, window, _| {
                    window.prevent_default();
                })
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .on_key_down(move |ev, window, cx| {
                    if is_activation_key(ev) {
                        cx.stop_propagation();
                        cb_key(&keyboard_click_event(ev), window, cx);
                    }
                });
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

    #[::core::prelude::v1::test]
    fn button_disabled_pressed_and_split_divider_follow_jewel_spec() {
        for mode in [IntUiMode::Dark, IntUiMode::Light] {
            let p = IntUiPalette::from_mode(mode);
            let t = p.tokens;

            let expected_dis_bg = if mode == IntUiMode::Dark {
                t.control_border
            } else {
                t.disabled_bg
            };
            let expected_dis_fg = if mode == IntUiMode::Dark {
                0x868A91
            } else {
                t.disabled_fg
            };

            let prim_dis = IntButton::new("p", "Commit", &p)
                .variant(IntButtonVariant::Primary)
                .disabled(true);
            let s = prim_dis.resolved_style();
            assert_eq!(s.bg, Some(expected_dis_bg));
            assert_eq!(s.fg, expected_dis_fg);
            assert_eq!(s.border, None);

            let sec_dis = IntButton::new("sd", "Apply", &p)
                .variant(IntButtonVariant::Secondary)
                .disabled(true);
            let s = sec_dis.resolved_style();
            assert_eq!(s.bg, Some(expected_dis_bg));
            assert_eq!(s.fg, expected_dis_fg);
            assert_eq!(s.border, None);

            let ghost_dis = IntButton::new("g", "Cancel", &p)
                .variant(IntButtonVariant::Ghost)
                .disabled(true);
            let s = ghost_dis.resolved_style();
            assert_eq!(s.bg, None);
            assert_eq!(s.fg, t.disabled_fg);
            assert_eq!(s.border, None);

            let ghost = IntButton::new("g2", "Ghost", &p).variant(IntButtonVariant::Ghost);
            assert_eq!(ghost.resolved_style().pressed_border, None);

            let sec = IntButton::new("s", "Secondary", &p);
            let pressed_border = sec.resolved_style().pressed_border;
            assert_eq!(pressed_border, Some(t.control_border_pressed));
            assert_ne!(pressed_border, Some(t.focus_ring));

            let split = IntSplitButton::new("sp", "Commit", &p).variant(IntButtonVariant::Primary);
            assert_eq!(split.resolved_divider_color(), t.accent_split_divider);
        }
    }
}
