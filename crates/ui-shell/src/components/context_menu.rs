// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::OVERLAY_RADIUS_PX;
use crate::components::palette::{IconSize, IntUiPalette};
use crate::components::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Item entry inside an `IntContextMenu`.
pub enum IntMenuItem {
    Action {
        id: ElementId,
        label: SharedString,
        icon: Option<&'static str>,
        shortcut: Option<SharedString>,
        checked: Option<bool>,
        submenu: bool,
        danger: bool,
        disabled: bool,
        on_click: Option<ClickHandler>,
    },
    Separator,
}

impl IntMenuItem {
    pub fn action(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            checked: None,
            submenu: false,
            danger: false,
            disabled: false,
            on_click: None,
        }
    }

    pub fn with_icon(mut self, path: &'static str) -> Self {
        if let Self::Action { icon, .. } = &mut self {
            *icon = Some(path);
        }
        self
    }

    pub fn with_shortcut(mut self, text: impl Into<SharedString>) -> Self {
        if let Self::Action { shortcut, .. } = &mut self {
            *shortcut = Some(text.into());
        }
        self
    }

    pub fn checked(mut self, value: Option<bool>) -> Self {
        if let Self::Action { checked, .. } = &mut self {
            *checked = value;
        }
        self
    }

    pub fn submenu(mut self, value: bool) -> Self {
        if let Self::Action { submenu, .. } = &mut self {
            *submenu = value;
        }
        self
    }

    pub fn danger(mut self) -> Self {
        if let Self::Action { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }

    pub fn disabled(mut self, value: bool) -> Self {
        if let Self::Action { disabled, .. } = &mut self {
            *disabled = value;
        }
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        if let Self::Action { on_click, .. } = &mut self {
            *on_click = Some(Rc::new(handler));
        }
        self
    }
}

type DismissHandler = Rc<dyn Fn(&(), &mut Window, &mut App)>;

/// Int UI floating context menu (`8px` radius, `t.popover_surface`, `1px` `t.popup_border`,
/// `overlay_shadow()`, `24px` rows with `16px` icon gutter and right-aligned mono shortcuts).
#[derive(IntoElement)]
pub struct IntContextMenu {
    id: ElementId,
    left_px: f32,
    top_px: f32,
    min_width_px: f32,
    palette: IntUiPalette,
    on_dismiss: Option<DismissHandler>,
    items: Vec<IntMenuItem>,
}

impl IntContextMenu {
    pub fn new(id: impl Into<ElementId>, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            left_px: 12.0,
            top_px: 44.0,
            min_width_px: 200.0,
            palette: palette.clone(),
            on_dismiss: None,
            items: Vec::new(),
        }
    }

    pub fn position(mut self, left_px: f32, top_px: f32) -> Self {
        self.left_px = left_px;
        self.top_px = top_px;
        self
    }

    pub fn min_width(mut self, width_px: f32) -> Self {
        self.min_width_px = width_px;
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn item(mut self, item: IntMenuItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = IntMenuItem>) -> Self {
        self.items.extend(items);
        self
    }
}

impl RenderOnce for IntContextMenu {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let mut backdrop = div()
            .id(SharedString::from(format!("{}-backdrop", self.id)))
            .absolute()
            .inset_0()
            .occlude();
        if let Some(cb) = self.on_dismiss {
            let cb_left = Rc::clone(&cb);
            let cb_right = Rc::clone(&cb);
            let cb_mid = Rc::clone(&cb);
            let cb_scroll = Rc::clone(&cb);
            backdrop = backdrop
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    cb_left(&(), window, cx);
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    cb_right(&(), window, cx);
                })
                .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    cx.stop_propagation();
                    cb_mid(&(), window, cx);
                })
                .on_scroll(move |_, window, cx| {
                    cx.stop_propagation();
                    cb_scroll(&(), window, cx);
                });
        } else {
            backdrop = backdrop
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation());
        }

        let p = &self.palette;
        let mono_font = p.mono_font.clone();
        let mut est_height_px = p.s_f32(16.0);
        for item in &self.items {
            est_height_px += match item {
                IntMenuItem::Separator => p.s_f32(9.0),
                IntMenuItem::Action { .. } => p.s_f32(24.0),
            };
        }
        let est_width_px = p.s_f32(self.min_width_px);
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).max(320.0);
        let vp_h = f32::from(vp.height).max(240.0);
        let margin = 8.0_f32;
        let max_menu_h = (vp_h - margin * 2.0).max(120.0);
        let clamped_left = self
            .left_px
            .clamp(margin, (vp_w - est_width_px - margin).max(margin));
        let clamped_top = if self.top_px + est_height_px > vp_h - margin {
            (self.top_px - est_height_px)
                .max(margin)
                .min((vp_h - est_height_px.min(max_menu_h) - margin).max(margin))
        } else {
            self.top_px.max(margin)
        };
        let needs_scroll = est_height_px > max_menu_h;
        let rows: Vec<AnyElement> = self
            .items
            .into_iter()
            .map(|item| match item {
                IntMenuItem::Separator => div()
                    .my(p.s(4.0))
                    .h(px(1.0))
                    .bg(rgb(t.hairline_border))
                    .into_any_element(),
                IntMenuItem::Action {
                    id,
                    label,
                    icon,
                    shortcut,
                    checked,
                    submenu,
                    danger,
                    disabled,
                    on_click,
                } => {
                    let fg = if disabled {
                        t.disabled_fg
                    } else if danger {
                        t.danger
                    } else {
                        t.text_primary
                    };
                    let icon_col = if disabled {
                        t.disabled_fg
                    } else if danger {
                        t.danger
                    } else {
                        t.icon_default
                    };
                    let effective_icon = icon.or_else(|| {
                        if checked == Some(true) {
                            Some("icons/ui/check.svg")
                        } else {
                            None
                        }
                    });
                    let mut row = div()
                        .id(id)
                        .h(p.s(24.0))
                        .w_full()
                        .px(p.s(8.0))
                        .rounded(p.s(4.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(p.s(12.0))
                        .when(!disabled, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(rgb(t.selected_active)))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(8.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .w(p.s(16.0))
                                        .h(p.s(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .when_some(effective_icon, |el, path| {
                                            el.child(p.icon(path, IconSize::Md, icon_col))
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(p.font(13.0))
                                        .text_color(rgb(fg))
                                        .whitespace_nowrap()
                                        .child(label),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(p.s(6.0))
                                .flex_shrink_0()
                                .when_some(shortcut, |el, sc| {
                                    el.child(
                                        div()
                                            .font_family(mono_font.clone())
                                            .text_size(p.font(13.0))
                                            .text_color(rgb(if disabled {
                                                t.disabled_fg
                                            } else {
                                                t.text_secondary
                                            }))
                                            .whitespace_nowrap()
                                            .child(sc),
                                    )
                                })
                                .when(submenu, |el| {
                                    el.child(p.icon(
                                        "icons/ui/chevron-right.svg",
                                        IconSize::Sm,
                                        if disabled {
                                            t.disabled_fg
                                        } else {
                                            t.text_muted
                                        },
                                    ))
                                }),
                        );
                    if !disabled && let Some(cb) = on_click {
                        row = row.on_click(move |ev, window, cx| cb(ev, window, cx));
                    }
                    row.into_any_element()
                }
            })
            .collect();

        let mut menu_box = div()
            .id(self.id)
            .occlude()
            .absolute()
            .top(px(clamped_top))
            .left(px(clamped_left))
            .min_w(p.s(self.min_width_px))
            .px(p.s(12.0))
            .py(p.s(8.0))
            .rounded(p.s(OVERLAY_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(p.overlay_shadow())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation());

        if needs_scroll {
            menu_box = menu_box.h(px(max_menu_h)).child(
                div()
                    .id(SharedString::from("ctx-menu-scroll-body"))
                    .size_full()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .overflow_y_scrollbar(),
            );
        } else {
            menu_box = menu_box.children(rows);
        }

        div().absolute().inset_0().child(backdrop).child(menu_box)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn context_menu_builders_preserve_items_and_separators() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let menu = IntContextMenu::new("ctx-branch", &p)
            .item(IntMenuItem::action("ctx-checkout", "Checkout").with_shortcut("Enter"))
            .item(IntMenuItem::Separator)
            .item(IntMenuItem::action("ctx-delete", "Delete").danger());
        assert_eq!(menu.items.len(), 3);
    }
}
