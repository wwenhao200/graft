// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::CONTROL_RADIUS_PX;
use crate::components::palette::IntUiPalette;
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

/// Compact Int UI mutually-exclusive segmented switcher (`4px` outer radius, `3px` pill items).
#[derive(IntoElement)]
pub struct IntSegmentedControl {
    items: Vec<IntSegmentItem>,
    palette: IntUiPalette,
}

impl IntSegmentedControl {
    pub fn new(items: Vec<IntSegmentItem>, palette: &IntUiPalette) -> Self {
        Self {
            items,
            palette: palette.clone(),
        }
    }
}

impl RenderOnce for IntSegmentedControl {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        // Official Jewel `SegmentedControlStyle` + `SegmentedControlButtonStyle`:
        // Transparent outer frame with 1px `control_border` (Gray5 Dark / Gray9 Light),
        // 3px corner radius, flush 1px padding, and 22px segment buttons with Gray7/Gray8 selected border.
        div()
            .flex()
            .items_center()
            .p(px(1.0))
            .rounded(px(CONTROL_RADIUS_PX as f32))
            .border_1()
            .border_color(rgb(t.control_border))
            .children(self.items.into_iter().map(|item| {
                let on_click = item.on_click;
                div()
                    .id(item.id)
                    .h(px(22.0))
                    .px(px(10.0))
                    .rounded(px(3.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(item.active, |el| {
                        el.bg(rgb(t.segmented_selected_bg))
                            .border_1()
                            .border_color(rgb(t.segmented_selected_border))
                            .text_color(rgb(t.text_bright))
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!item.active, |el| {
                        el.text_color(rgb(t.text_secondary))
                            .hover(move |s| {
                                s.bg(rgb(t.hover_surface)).text_color(rgb(t.text_primary))
                            })
                            .active(move |s| s.bg(rgb(t.pressed_surface)))
                    })
                    .on_click(move |ev, window, cx| on_click(ev, window, cx))
                    .child(item.label)
            }))
    }
}
