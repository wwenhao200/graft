// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::focus_ring::{
    focus_ring_outlined, focus_ring_outlined_bordered, is_activation_key, keyboard_click_event,
    use_control_focus_handle,
};
use crate::components::list_row::IntListRow;
use crate::components::palette::{IconSize, IntUiPalette};
use crate::{BUTTON_HEIGHT_COMPACT_PX, CONTROL_GAP_PX, CONTROL_RADIUS_PX, INPUT_HEIGHT_PX};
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

/// Int UI ComboBox / Toolbar Dropdown trigger (`28px` default / `24px` compact or toolbar,
/// `4px` radius, selected label + chevron-down, zero-shift outer `2px` vector focus ring).
#[derive(IntoElement)]
pub struct IntDropdown {
    id: ElementId,
    selected_label: SharedString,
    compact: bool,
    toolbar: bool,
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
            toolbar: false,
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

    /// Borderless `24px` `Toolbar / Dropdown` trigger with hover/open pill fill.
    pub fn toolbar(mut self) -> Self {
        self.toolbar = true;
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

    /// Resolves `(bg, border)` for the trigger in its current state.
    /// ComboBox uses `t.combo_bg` (`#FFFFFF` Light / `#2B2D30` Dark); Toolbar mode is borderless
    /// and transparent at rest.
    pub fn resolved_trigger_colors(&self) -> (Option<u32>, Option<u32>) {
        let t = self.palette.tokens;
        if self.toolbar {
            let bg = if self.open && !self.disabled {
                Some(t.pressed_surface)
            } else {
                None
            };
            return (bg, None);
        }
        let active_focus = (self.focused || self.open) && !self.disabled;
        let bg = Some(if self.disabled {
            t.disabled_input_bg
        } else {
            t.combo_bg
        });
        let border = Some(if self.disabled {
            t.disabled_border
        } else if active_focus {
            t.focus_ring
        } else {
            t.control_border
        });
        (bg, border)
    }

    /// Build a standardized IntelliJ Islands ComboBox popup container (`8px` radius, `4px` pad,
    /// `popup_bg` fill, `popup_border` stroke, soft elevation shadow, occluded & click-isolated).
    pub fn menu_panel(
        id: impl Into<ElementId>,
        min_width_px: f32,
        palette: &IntUiPalette,
    ) -> Stateful<Div> {
        let t = palette.tokens;
        div()
            .id(id)
            .min_w(palette.s(min_width_px))
            .p(palette.s(4.0))
            .rounded(palette.s(crate::OVERLAY_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(palette.overlay_shadow())
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(palette.s(2.0))
    }

    /// Anchor a deferred floating popover/dropdown panel directly to its trigger element,
    /// guaranteeing consistent `.relative()` hosting, `.occlude()`, and z-priority across views.
    pub fn anchored_popover(
        trigger: impl IntoElement,
        open: bool,
        align_right: bool,
        offset_y_px: f32,
        priority: usize,
        palette: &IntUiPalette,
        build_panel: impl FnOnce() -> AnyElement,
    ) -> Div {
        div()
            .relative()
            .flex_shrink_0()
            .child(trigger)
            .when(open, |el| {
                let mut host = div()
                    .absolute()
                    .top(palette.s(offset_y_px))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
                host = if align_right {
                    host.right_0()
                } else {
                    host.left_0()
                };
                el.child(deferred(host.child(build_panel())).with_priority(priority))
            })
    }

    /// Build a clean IntelliJ Islands ComboBox option row (`26px` height, `5px` radius,
    /// blue `#2E436E` selection highlight with aligned text — 1:1 with IDEA Settings dropdowns).
    pub fn option_row(
        option: &IntDropdownOption,
        palette: &IntUiPalette,
        on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> IntListRow {
        IntListRow::new(option.id.clone(), palette)
            .height(26)
            .selected(option.selected, true)
            .label(option.label.clone())
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                on_select(ev, window, cx);
            })
    }

    /// Build an IntelliJ Int UI checkable popup menu row (`26px` height, leading `14px` checkmark
    /// slot, standard hover fill instead of blue single-select background).
    pub fn check_row(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
        palette: &IntUiPalette,
        on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> IntListRow {
        let t = palette.tokens;
        let check_slot = if checked {
            div()
                .w(palette.s(14.0))
                .h(palette.s(14.0))
                .flex()
                .items_center()
                .justify_center()
                .child(palette.icon("icons/ui/check.svg", IconSize::Xs, t.text_primary))
        } else {
            div().w(palette.s(14.0)).h(palette.s(14.0))
        };
        IntListRow::new(id, palette)
            .height(26)
            .leading(check_slot)
            .label(label)
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                on_toggle(ev, window, cx);
            })
    }
}

impl RenderOnce for IntDropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (bg_col, mut border_col) = self.resolved_trigger_colors();
        let t = self.palette.tokens;
        let height_px = if self.toolbar || self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            INPUT_HEIGHT_PX as f32
        };
        let text_px = if self.compact { 12.0 } else { 13.0 };
        let (pad_left, pad_right) = if self.toolbar {
            (6.0, 6.0)
        } else if self.compact {
            (8.0, 5.0)
        } else {
            (9.0, 6.0)
        };
        let gap_px = if self.toolbar {
            4.0
        } else if self.compact {
            CONTROL_GAP_PX as f32
        } else {
            8.0
        };
        let chevron_size = if self.toolbar || self.compact {
            IconSize::Sm
        } else {
            IconSize::Md
        };
        let focus_handle = (!self.disabled).then(|| use_control_focus_handle(&self.id, window, cx));
        let is_focused = !self.disabled
            && (self.focused || focus_handle.as_ref().is_some_and(|h| h.is_focused(window)));
        let active_focus = (is_focused || self.open) && !self.disabled;
        if active_focus && !self.toolbar {
            border_col = Some(t.focus_ring);
        }
        let fg = if self.disabled {
            t.disabled_fg
        } else {
            t.text_primary
        };

        let p = &self.palette;
        let mut el = div()
            .id(self.id)
            .when_some(focus_handle.as_ref(), |d, fh| d.track_focus(fh))
            .relative()
            .h(p.s(height_px))
            .when_some(self.min_width_px, |d, w| d.min_w(p.s(w)))
            .pl(p.s(pad_left))
            .pr(p.s(pad_right))
            .rounded(p.s(CONTROL_RADIUS_PX as f32))
            .when_some(bg_col, |d, bg| d.bg(rgb(bg)))
            .when_some(border_col, |d, border| {
                d.border_1().border_color(rgb(border))
            })
            .when(active_focus && (!self.toolbar || is_focused), |d| {
                d.child(if self.toolbar {
                    focus_ring_outlined(CONTROL_RADIUS_PX as f32, t.focus_ring, p)
                } else {
                    focus_ring_outlined_bordered(CONTROL_RADIUS_PX as f32, t.focus_ring, p)
                })
            })
            .when(!self.disabled, |d| {
                d.cursor_pointer()
                    .when(self.toolbar, |d| {
                        d.hover(move |s| s.bg(rgb(t.hover_surface)))
                    })
                    .when(!self.toolbar && !active_focus, |d| {
                        d.hover(move |s| s.border_color(rgb(t.segmented_selected_border)))
                    })
                    .active(move |s| s.bg(rgb(t.pressed_surface)))
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(gap_px))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(p.font(text_px))
                    .text_color(rgb(fg))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(self.selected_label),
            )
            .child(p.icon(
                "icons/ui/chevron-down.svg",
                chevron_size,
                if self.disabled {
                    t.disabled_fg
                } else {
                    t.text_secondary
                },
            ));

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            let cb_key = Rc::clone(&cb);
            let fh_click = focus_handle.clone();
            el = el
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
        let p_light = IntUiPalette::from_mode(IntUiMode::Light);
        let dd_light = IntDropdown::new("dd-branch", "All branches", &p_light);
        assert_eq!(
            dd_light.resolved_trigger_colors(),
            (Some(0xFFFFFF), Some(p_light.tokens.control_border))
        );

        let p_dark = IntUiPalette::from_mode(IntUiMode::Dark);
        let dd_dark = IntDropdown::new("dd-branch-d", "All branches", &p_dark);
        assert_eq!(
            dd_dark.resolved_trigger_colors(),
            (Some(0x2B2D30), Some(p_dark.tokens.control_border))
        );

        let tb = IntDropdown::new("dd-tb", "Filter", &p_dark).toolbar();
        assert_eq!(tb.resolved_trigger_colors(), (None, None));
        assert!(tb.toolbar);

        let dd_disabled = IntDropdown::new("dd-disabled", "Disabled", &p_light).disabled(true);
        assert_eq!(
            dd_disabled.resolved_trigger_colors(),
            (
                Some(p_light.tokens.disabled_input_bg),
                Some(p_light.tokens.disabled_border)
            )
        );
        assert_eq!(p_light.tokens.disabled_input_bg, 0xF7F8FA);
        assert_eq!(p_light.tokens.disabled_bg, 0xEBECF0);

        let opt = IntDropdownOption::new("opt-all", "All branches", true);
        assert!(opt.selected);
    }
}
