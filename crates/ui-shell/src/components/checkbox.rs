// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::{IntUiPalette, icon_svg};
use crate::{CHECKBOX_RADIUS_PX, CHECKBOX_SIZE_PX};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

/// Tri-state checkbox model matching IntelliJ Commit changelist semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Checked,
    Indeterminate,
}

impl CheckState {
    pub fn from_staged_counts(staged: usize, total: usize) -> Self {
        if total == 0 || staged == 0 {
            Self::Unchecked
        } else if staged >= total {
            Self::Checked
        } else {
            Self::Indeterminate
        }
    }

    pub fn is_checked_or_indeterminate(self) -> bool {
        matches!(self, Self::Checked | Self::Indeterminate)
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Int UI 16×16 (`2px` radius) desktop checkbox with all 7 interactive states.
#[derive(IntoElement)]
pub struct IntCheckbox {
    id: ElementId,
    state: CheckState,
    label: Option<SharedString>,
    disabled: bool,
    focused: bool,
    palette: IntUiPalette,
    on_click: Option<ClickHandler>,
}

impl IntCheckbox {
    pub fn new(id: impl Into<ElementId>, state: CheckState, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            state,
            label: None,
            disabled: false,
            focused: false,
            palette: palette.clone(),
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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

impl RenderOnce for IntCheckbox {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let filled = self.state.is_checked_or_indeterminate();
        let box_bg = if self.disabled {
            t.disabled_bg
        } else if filled {
            t.accent
        } else {
            t.island_bg
        };
        let box_border = if self.disabled {
            t.hairline_border
        } else if self.focused || filled {
            t.focus_ring
        } else {
            t.control_border
        };
        // Official Jewel `CheckboxMetrics`: calm neutral hover border lift (not electric focus ring on hover)
        let hover_border = t.segmented_selected_border;
        let icon_color = if self.disabled {
            t.disabled_fg
        } else {
            t.accent_fg
        };
        let label_color = if self.disabled {
            t.disabled_fg
        } else {
            t.text_primary
        };

        let indicator = div()
            .w(px(CHECKBOX_SIZE_PX as f32))
            .h(px(CHECKBOX_SIZE_PX as f32))
            .rounded(px(CHECKBOX_RADIUS_PX.max(3) as f32))
            .bg(rgb(box_bg))
            .border_1()
            .border_color(rgb(box_border))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .when(!self.disabled && !filled, |el| {
                el.hover(move |s| s.border_color(rgb(hover_border)))
            })
            .when(self.focused && !self.disabled, |el| {
                el.border_2().border_color(rgb(t.focus_ring))
            })
            .when(self.state == CheckState::Checked, |el| {
                el.child(icon_svg("icons/ui/check.svg", 12.0, icon_color))
            })
            .when(self.state == CheckState::Indeterminate, |el| {
                el.child(icon_svg("icons/ui/minus.svg", 12.0, icon_color))
            });

        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .when(!self.disabled, |el| el.cursor_pointer())
            .child(indicator)
            .when_some(self.label, |el, text| {
                el.child(
                    div()
                        .text_size(px(self.palette.base_font_size))
                        .text_color(rgb(label_color))
                        .child(text),
                )
            });

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            row = row.on_click(move |ev, window, cx| cb(ev, window, cx));
        }
        row
    }
}
