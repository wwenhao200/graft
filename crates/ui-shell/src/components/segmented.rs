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
        let p = &self.palette;
        let t = p.tokens;
        // Official Jewel `SegmentedControl` + `SegmentedControlButton` geometry:
        // `24px` total height, `1px` outer `control_border`, zero double-border trench:
        // the selected segment overlaps the outer `1px` border (`-1px` margin) cleanly.
        div()
            .h(p.s(24.0))
            .flex()
            .items_center()
            .rounded(p.s(CONTROL_RADIUS_PX as f32))
            .border_1()
            .border_color(rgb(t.control_border))
            .children(self.items.into_iter().map(|item| {
                let on_click = item.on_click;
                div()
                    .id(item.id)
                    .px(p.s(10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(p.font(12.0))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(item.active, |el| {
                        el.h(p.s(24.0))
                            .my(px(-1.0))
                            .mx(px(-1.0))
                            .rounded(p.s(CONTROL_RADIUS_PX as f32))
                            .bg(rgb(t.segmented_selected_bg))
                            .border_1()
                            .border_color(rgb(t.segmented_selected_border))
                            .text_color(rgb(t.text_primary))
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!item.active, |el| {
                        el.h(p.s(22.0))
                            .rounded(p.s(3.0))
                            .text_color(rgb(t.text_secondary))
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
