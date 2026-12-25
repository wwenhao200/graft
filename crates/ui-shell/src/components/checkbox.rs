// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::focus_ring::{
    focus_ring_filled, focus_ring_outlined_bordered, is_activation_key, keyboard_click_event,
    use_control_focus_handle,
};
use crate::components::palette::{IconSize, IntUiPalette};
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

/// Int UI 16×16 (`3px` radius) desktop checkbox with all 7 interactive states
/// and zero-shift outer `2px` focus ring.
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

    /// Computes `(box_bg, box_border, icon_color)` for the current state matrix.
    pub fn resolved_colors(&self) -> (u32, u32, u32) {
        let t = self.palette.tokens;
        let filled = self.state.is_checked_or_indeterminate();
        let box_bg = if self.disabled {
            if filled {
                t.disabled_accent_bg
            } else {
                t.disabled_bg
            }
        } else if filled {
            t.accent
        } else {
            t.island_bg
        };
        let box_border = if self.disabled {
            if filled {
                t.disabled_accent_bg
            } else {
                t.disabled_border
            }
        } else if filled {
            t.accent
        } else if self.focused {
            t.focus_ring
        } else {
            t.checkbox_border
        };
        let icon_color = if self.disabled {
            t.disabled_fg
        } else {
            t.accent_fg
        };
        (box_bg, box_border, icon_color)
    }
}

impl RenderOnce for IntCheckbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let filled = self.state.is_checked_or_indeterminate();
        let focus_handle = (!self.disabled).then(|| use_control_focus_handle(&self.id, window, cx));
        let is_focused = !self.disabled
            && (self.focused || focus_handle.as_ref().is_some_and(|h| h.is_focused(window)));
        let (box_bg, mut box_border, icon_color) = self.resolved_colors();
        if is_focused && !filled {
            box_border = t.focus_ring;
        }
        let hover_border = t.segmented_selected_border;
        let label_color = if self.disabled {
            t.disabled_fg
        } else {
            t.text_primary
        };

        let p = &self.palette;
        let box_id = SharedString::from(format!("{}-box", self.id));
        let radius_px = CHECKBOX_RADIUS_PX as f32;
        let indicator = div()
            .id(box_id)
            .relative()
            .w(p.s(CHECKBOX_SIZE_PX as f32))
            .h(p.s(CHECKBOX_SIZE_PX as f32))
            .rounded(p.s(radius_px))
            .bg(rgb(box_bg))
            .when(!filled, |el| el.border_1().border_color(rgb(box_border)))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .when(!self.disabled && !filled, |el| {
                el.hover(move |s| s.border_color(rgb(hover_border)))
                    .active(move |s| s.bg(rgb(t.pressed_surface)).border_color(rgb(hover_border)))
            })
            .when(!self.disabled && filled, |el| {
                el.hover(move |s| s.bg(rgb(t.accent_hover)).border_color(rgb(t.accent_hover)))
                    .active(move |s| {
                        s.bg(rgb(t.accent_pressed))
                            .border_color(rgb(t.accent_pressed))
                    })
            })
            .when(is_focused, |el| {
                el.child(if filled {
                    focus_ring_filled(radius_px, t.focus_ring, t.focus_ring_inner, p)
                } else {
                    focus_ring_outlined_bordered(radius_px, t.focus_ring, p)
                })
            })
            .when(self.state == CheckState::Checked, |el| {
                el.child(p.icon("icons/ui/check.svg", IconSize::Xs, icon_color))
            })
            .when(self.state == CheckState::Indeterminate, |el| {
                el.child(
                    div()
                        .w(p.s(8.0))
                        .h(p.s(2.0))
                        .rounded(p.s(1.0))
                        .bg(rgb(icon_color)),
                )
            });

        let mut row = div()
            .id(self.id)
            .when_some(focus_handle.as_ref(), |el, fh| el.track_focus(fh))
            .flex()
            .items_center()
            .gap(p.s(8.0))
            .flex_shrink_0()
            .when(!self.disabled, |el| el.cursor_pointer())
            .child(indicator)
            .when_some(self.label, |el, text| {
                el.child(
                    div()
                        .text_size(p.font(13.0))
                        .text_color(rgb(label_color))
                        .child(text),
                )
            });

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            let cb_key = Rc::clone(&cb);
            let fh_click = focus_handle.clone();
            row = row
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
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn checkbox_disabled_checked_preserves_muted_accent_fill() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let disabled_checked = IntCheckbox::new("cb-1", CheckState::Checked, &p).disabled(true);
        let (bg, border, icon) = disabled_checked.resolved_colors();
        assert_eq!(bg, p.tokens.disabled_accent_bg);
        assert_eq!(border, p.tokens.disabled_accent_bg);
        assert_eq!(icon, p.tokens.disabled_fg);

        let disabled_unchecked = IntCheckbox::new("cb-2", CheckState::Unchecked, &p).disabled(true);
        let (bg_u, border_u, _) = disabled_unchecked.resolved_colors();
        assert_eq!(bg_u, p.tokens.disabled_bg);
        assert_eq!(border_u, p.tokens.disabled_border);
    }

    #[::core::prelude::v1::test]
    fn check_state_from_staged_counts() {
        assert_eq!(CheckState::from_staged_counts(0, 0), CheckState::Unchecked);
        assert_eq!(CheckState::from_staged_counts(0, 3), CheckState::Unchecked);
        assert_eq!(
            CheckState::from_staged_counts(1, 3),
            CheckState::Indeterminate
        );
        assert_eq!(CheckState::from_staged_counts(3, 3), CheckState::Checked);
    }
}
