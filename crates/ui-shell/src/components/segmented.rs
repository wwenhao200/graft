// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::focus_ring::focus_ring_outlined;
use crate::components::palette::IntUiPalette;
use crate::{BUTTON_HEIGHT_COMPACT_PX, BUTTON_HEIGHT_PX, CONTROL_RADIUS_PX};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub struct IntSegmentItem {
    pub id: ElementId,
    pub label: SharedString,
    pub active: bool,
    pub on_click: ClickHandler,
}

impl IntSegmentItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active,
            on_click: Rc::new(on_click),
        }
    }
}

/// Int UI mutually-exclusive segmented switcher (`28px` default / `24px` compact, `4px` radius,
/// explicit `focused` and `disabled` states with zero-shift `2px` vector focus ring).
#[derive(IntoElement)]
pub struct IntSegmentedControl {
    items: Vec<IntSegmentItem>,
    compact: bool,
    focused: bool,
    disabled: bool,
    palette: IntUiPalette,
}

impl IntSegmentedControl {
    pub fn new(items: Vec<IntSegmentItem>, palette: &IntUiPalette) -> Self {
        Self {
            items,
            compact: true,
            focused: false,
            disabled: false,
            palette: palette.clone(),
        }
    }

    pub fn default_size(mut self) -> Self {
        self.compact = false;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for IntSegmentedControl {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            BUTTON_HEIGHT_PX as f32
        };
        let text_px = if self.compact { 12.0 } else { 13.0 };
        let radius_px = CONTROL_RADIUS_PX as f32;
        let outer_border = if self.disabled {
            t.disabled_border
        } else {
            t.control_border
        };
        let disabled = self.disabled;

        div()
            .relative()
            .h(p.s(height_px))
            .flex()
            .items_center()
            .rounded(p.s(radius_px))
            .border_1()
            .border_color(rgb(outer_border))
            .when(self.focused && !disabled, |el| {
                el.child(focus_ring_outlined(radius_px, t.focus_ring, p))
            })
            .children(self.items.into_iter().map(|item| {
                let on_click = item.on_click;
                let mut seg = div()
                    .id(item.id)
                    .px(p.s(if self.compact { 10.0 } else { 12.0 }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(p.font(text_px))
                    .font_weight(FontWeight::NORMAL)
                    .whitespace_nowrap()
                    .when(!disabled, |el| el.cursor_pointer())
                    .when(item.active, |el| {
                        el.h(p.s(height_px))
                            .my(px(-1.0))
                            .mx(px(-1.0))
                            .rounded(p.s(radius_px))
                            .bg(rgb(if disabled {
                                t.disabled_bg
                            } else {
                                t.segmented_selected_bg
                            }))
                            .border_1()
                            .border_color(rgb(if disabled {
                                t.disabled_border
                            } else {
                                t.segmented_selected_border
                            }))
                            .text_color(rgb(if disabled {
                                t.disabled_fg
                            } else {
                                t.text_primary
                            }))
                    })
                    .when(!item.active, |el| {
                        el.h(p.s(height_px - 2.0))
                            .rounded(p.s(3.0))
                            .text_color(rgb(if disabled {
                                t.disabled_fg
                            } else {
                                t.text_secondary
                            }))
                            .when(!disabled, |d| {
                                d.hover(move |s| {
                                    s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_primary))
                                })
                                .active(move |s| s.bg(rgb(t.pressed_surface)))
                            })
                    })
                    .child(item.label);
                if !disabled {
                    seg = seg.on_click(move |ev, window, cx| on_click(ev, window, cx));
                }
                seg
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn segmented_control_supports_default_compact_focused_and_disabled() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let ctrl = IntSegmentedControl::new(Vec::new(), &p)
            .default_size()
            .focused(true)
            .disabled(false);
        assert!(!ctrl.compact);
        assert!(ctrl.focused);
        assert!(!ctrl.disabled);
    }
}
