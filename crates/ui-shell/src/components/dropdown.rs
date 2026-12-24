// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::list_row::IntListRow;
use crate::components::palette::{IconSize, IntUiPalette, icon_svg_sized};
use crate::{BUTTON_HEIGHT_COMPACT_PX, CONTROL_RADIUS_PX, INPUT_HEIGHT_PX};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Single option entry for an `IntDropdown` popup menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntDropdownOption {
    pub id: SharedString,
    pub label: SharedString,
    pub selected: bool,
}

impl IntDropdownOption {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        selected: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected,
        }
    }
}

/// Int UI ComboBox / Dropdown trigger (`28px` default / `24px` compact, `4px` radius,
/// selected label + `IconSize::Xs` `chevron-down`, zero-shift outer `2px` focus ring).
#[derive(IntoElement)]
pub struct IntDropdown {
    id: ElementId,
    selected_label: SharedString,
    compact: bool,
    open: bool,
    focused: bool,
    disabled: bool,
    min_width_px: Option<f32>,
    palette: IntUiPalette,
    on_click: Option<ClickHandler>,
}

impl IntDropdown {
    pub fn new(
        id: impl Into<ElementId>,
        selected_label: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            selected_label: selected_label.into(),
            compact: false,
            open: false,
            focused: false,
            disabled: false,
            min_width_px: None,
            palette: palette.clone(),
            on_click: None,
        }
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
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

    pub fn min_width(mut self, width_px: f32) -> Self {
        self.min_width_px = Some(width_px);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Build a standardized `IntListRow` for a dropdown menu option with leading checkmark.
    pub fn option_row(
        option: &IntDropdownOption,
        palette: &IntUiPalette,
        on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> IntListRow {
        let t = palette.tokens;
        let leading = if option.selected {
            icon_svg_sized("icons/ui/check.svg", IconSize::Xs, t.accent).into_any_element()
        } else {
            div().w(px(12.0)).h(px(12.0)).into_any_element()
        };
        IntListRow::new(option.id.clone(), palette)
            .height(24)
            .selected(option.selected, true)
            .leading(leading)
            .label(option.label.clone())
            .on_click(on_select)
    }
}

impl RenderOnce for IntDropdown {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            INPUT_HEIGHT_PX as f32
        };
        let text_px = if self.compact { 12.0 } else { 13.0 };
        let active_focus = (self.focused || self.open) && !self.disabled;
        let border_col = if self.disabled {
            t.hairline_border
        } else if active_focus {
            t.focus_ring
        } else {
            t.control_border
        };
        let fg = if self.disabled {
            t.disabled_fg
        } else {
            t.text_primary
        };
        let focus_halo = vec![BoxShadow {
            color: rgb(t.focus_ring).into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
            inset: false,
        }];

        let mut el = div()
            .id(self.id)
            .h(px(height_px))
            .when_some(self.min_width_px, |d, w| d.min_w(px(w)))
            .px(px(8.0))
            .rounded(px(CONTROL_RADIUS_PX as f32))
            .bg(rgb(if self.disabled {
                t.disabled_bg
            } else {
                t.island_bg
            }))
            .border_1()
            .border_color(rgb(border_col))
            .when(active_focus, |d| d.shadow(focus_halo))
            .when(!self.disabled, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.border_color(rgb(t.segmented_selected_border)))
                    .active(move |s| s.bg(rgb(t.hover_surface)))
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px(text_px))
                    .text_color(rgb(fg))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(self.selected_label),
            )
            .child(icon_svg_sized(
                "icons/ui/chevron-down.svg",
                IconSize::Xs,
                if self.disabled {
                    t.disabled_fg
                } else {
                    t.text_muted
                },
            ));

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            el = el.on_click(move |ev, window, cx| cb(ev, window, cx));
        }
        el
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn dropdown_builder_and_options_construct_cleanly() {
        let p = IntUiPalette::from_mode(IntUiMode::Light);
        let dd = IntDropdown::new("dd-branch", "All branches", &p)
            .compact()
            .open(true);
        assert!(dd.compact);
        assert!(dd.open);

        let opt = IntDropdownOption::new("opt-all", "All branches", true);
        assert!(opt.selected);
    }
}
