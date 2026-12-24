// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::{IntUiPalette, icon_svg};
use crate::{BUTTON_HEIGHT_COMPACT_PX, BUTTON_HEIGHT_PX, CONTROL_RADIUS_PX};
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
/// explicit Default / Hover / Pressed / Focused / Disabled / Active states).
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
        let t = self.palette.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            BUTTON_HEIGHT_PX as f32
        };
        // Official Jewel `ButtonMetrics.default` (minSize 72x28, px 12) & `ButtonMetrics.Slim` (24px height)
        let pad_x = if self.compact { px(9.0) } else { px(12.0) };
        let min_w_px = if self.compact { 0.0 } else { 72.0 };
        let text_px = if self.compact { 12.0 } else { 13.0 };

        // Official Jewel `ButtonColors.Default` & `ButtonColors.Outlined`:
        // Outlined dark has Transparent resting/hover bg with Gray5 -> Gray7 border lift & Gray2 press;
        // Outlined light has Gray14 (#FFFFFF) bg with Gray9 -> Gray8 border lift & Gray13 press.
        let is_dark = self.palette.is_dark();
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

        let mut btn = div()
            .id(self.id)
            .h(px(height_px))
            .when(min_w_px > 0.0, |el| el.min_w(px(min_w_px)))
            .px(pad_x)
            .rounded(px(CONTROL_RADIUS_PX as f32))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .whitespace_nowrap()
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when_some(border_col, |el, c| el.border_1().border_color(rgb(c)))
            .when(self.focused && !self.disabled, |el| {
                el.border_2().border_color(rgb(t.focus_ring))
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
                    .active(move |s| s.bg(rgb(pressed_bg)))
            })
            .when_some(self.icon, |el, (path, custom_color)| {
                let icon_col = if self.disabled {
                    t.disabled_fg
                } else {
                    custom_color.unwrap_or(fg)
                };
                el.child(icon_svg(
                    path,
                    if self.compact { 13.0 } else { 15.0 },
                    icon_col,
                ))
            })
            .child(
                div()
                    .text_size(px(text_px))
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

/// Square Int UI icon button for Main Toolbar, Tool Window Stripes, Panel Headers, and row actions.
#[derive(IntoElement)]
pub struct IntIconButton {
    id: ElementId,
    icon_path: &'static str,
    icon_color: Option<u32>,
    size_px: f32,
    icon_size_px: f32,
    radius_px: f32,
    active: bool,
    selected_inactive: bool,
    stripe_style: bool,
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
            icon_size_px: 16.0,
            radius_px: CONTROL_RADIUS_PX as f32,
            active: false,
            selected_inactive: false,
            stripe_style: false,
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
        self.icon_size_px = 14.0;
        self
    }

    /// Official Figma Int UI Kit `Toolbar / Icon` (`26x26px` target with `16x16px` icon, `5px` inset).
    pub fn toolbar(mut self) -> Self {
        self.size_px = 26.0;
        self.icon_size_px = 16.0;
        self.radius_px = 4.0;
        self
    }

    pub fn stripe_style(mut self) -> Self {
        self.stripe_style = true;
        self.size_px = 30.0;
        self.icon_size_px = 16.0;
        self.radius_px = 6.0;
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

        let mut btn = div()
            .id(self.id)
            .relative()
            .w(px(self.size_px))
            .h(px(self.size_px))
            .rounded(px(self.radius_px))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .when_some(bg, |el, c| el.bg(rgb(c)))
            .when(self.focused && !self.disabled, |el| {
                el.border_1().border_color(rgb(t.focus_ring))
            })
            .when(!self.disabled && !self.active, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover_surface)))
                    .active(move |s| s.bg(rgb(t.pressed_surface)))
            })
            .when(!self.disabled && self.active, |el| el.cursor_pointer())
            .child(icon_svg(self.icon_path, self.icon_size_px, icon_col))
            .when_some(self.badge_dot, |el, dot_col| {
                el.child(
                    div()
                        .absolute()
                        .top(px(4.0))
                        .right(px(4.0))
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(dot_col)),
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
