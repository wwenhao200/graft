// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::{IconSize, IntUiPalette};
use crate::{
    BUTTON_HEIGHT_COMPACT_PX, CONTROL_GAP_PX, CONTROL_PADDING_X_COMPACT_PX, CONTROL_PADDING_X_PX,
    CONTROL_RADIUS_PX, INPUT_HEIGHT_PX,
};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

fn input_focus_ring(color: u32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgb(color).into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(2.0),
        inset: false,
    }]
}

/// Int UI desktop text field container (`28px` default / `24px` compact, `4px` radius,
/// `t.island_bg` fill, `1px` `t.control_border`, zero-shift outer `2px` focus ring,
/// optional leading icon, trailing clear button, and validation error state).
#[derive(IntoElement)]
pub struct IntTextField {
    id: ElementId,
    compact: bool,
    focused: bool,
    disabled: bool,
    leading_icon: Option<&'static str>,
    error: Option<SharedString>,
    show_clear: bool,
    on_clear: Option<ClickHandler>,
    palette: IntUiPalette,
    child: Option<AnyElement>,
}

impl IntTextField {
    pub fn new(id: impl Into<ElementId>, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            compact: false,
            focused: false,
            disabled: false,
            leading_icon: None,
            error: None,
            show_clear: false,
            on_clear: None,
            palette: palette.clone(),
            child: None,
        }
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

    pub fn leading_icon(mut self, icon_path: &'static str) -> Self {
        self.leading_icon = Some(icon_path);
        self
    }

    pub fn error(mut self, message: impl Into<SharedString>) -> Self {
        self.error = Some(message.into());
        self
    }

    pub fn clearable(
        mut self,
        show_clear: bool,
        on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.show_clear = show_clear;
        self.on_clear = Some(Rc::new(on_clear));
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.child = Some(el.into_any_element());
        self
    }

    /// Embed a bound `InputState` using the unified borderless Int UI text input.
    pub fn input(mut self, state: &Entity<InputState>) -> Self {
        self.child = Some(
            Input::new(state)
                .appearance(false)
                .px_0()
                .py_0()
                .h_full()
                .into_any_element(),
        );
        self
    }

    pub fn is_invalid(&self) -> bool {
        self.error.is_some()
    }
}

impl RenderOnce for IntTextField {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        let height_px = if self.compact {
            BUTTON_HEIGHT_COMPACT_PX as f32
        } else {
            INPUT_HEIGHT_PX as f32
        };
        let pad_x = if self.compact {
            CONTROL_PADDING_X_COMPACT_PX as f32
        } else {
            CONTROL_PADDING_X_PX as f32
        };
        let invalid = self.error.is_some();
        let border_col = if self.disabled {
            t.hairline_border
        } else if invalid {
            t.danger
        } else if self.focused {
            t.focus_ring
        } else {
            t.control_border
        };
        let ring_col = if invalid { t.danger } else { t.focus_ring };

        let clear_btn = if self.show_clear && !self.disabled {
            let mut btn = div()
                .id(SharedString::from(format!("{}-clear", self.id)))
                .w(p.s(18.0))
                .h(p.s(18.0))
                .rounded(p.s(4.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(t.hover_surface)))
                .child(p.icon("icons/ui/close.svg", IconSize::Xs, t.text_secondary));
            if let Some(cb) = self.on_clear {
                btn = btn.on_click(move |ev, window, cx| cb(ev, window, cx));
            }
            Some(btn)
        } else {
            None
        };

        let field = div()
            .id(self.id)
            .h(p.s(height_px))
            .w_full()
            .px(p.s(pad_x))
            .rounded(p.s(CONTROL_RADIUS_PX as f32))
            .bg(rgb(if self.disabled {
                t.disabled_bg
            } else {
                t.island_bg
            }))
            .border_1()
            .border_color(rgb(border_col))
            .when(!self.disabled && !self.focused && !invalid, |el| {
                el.hover(move |s| s.border_color(rgb(t.segmented_selected_border)))
            })
            .when(self.focused && !self.disabled, |el| {
                el.shadow(input_focus_ring(ring_col))
            })
            .flex()
            .items_center()
            .gap(p.s(CONTROL_GAP_PX as f32))
            .when_some(self.leading_icon, |el, icon| {
                el.child(p.icon(
                    icon,
                    IconSize::Sm,
                    if self.disabled {
                        t.disabled_fg
                    } else if self.focused {
                        t.text_secondary
                    } else {
                        t.text_muted
                    },
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .when_some(self.child, |el, c| el.child(c)),
            )
            .when_some(clear_btn, |el, btn| el.child(btn));

        if let Some(err_msg) = self.error {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(p.s(4.0))
                .child(field)
                .child(
                    div()
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.danger))
                        .child(err_msg),
                )
                .into_any_element()
        } else {
            field.into_any_element()
        }
    }
}

/// Int UI multi-line text area container (`4px` radius, Focus Ring, optional 72-column guide line).
#[derive(IntoElement)]
pub struct IntTextArea {
    id: ElementId,
    height_px: f32,
    focused: bool,
    disabled: bool,
    column_guide_chars: Option<usize>,
    palette: IntUiPalette,
    child: Option<AnyElement>,
}

impl IntTextArea {
    pub fn new(id: impl Into<ElementId>, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            height_px: 88.0,
            focused: false,
            disabled: false,
            column_guide_chars: None,
            palette: palette.clone(),
            child: None,
        }
    }

    pub fn height(mut self, height_px: f32) -> Self {
        self.height_px = height_px;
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

    /// Show a subtle `1px` vertical column guide (e.g. `72` for Git commit subjects).
    pub fn column_guide(mut self, chars: usize) -> Self {
        self.column_guide_chars = Some(chars);
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.child = Some(el.into_any_element());
        self
    }

    /// Embed a bound `TextareaState` using the unified borderless Int UI multi-line input.
    pub fn textarea(mut self, state: &Entity<TextareaState>) -> Self {
        self.child = Some(
            Textarea::new(state)
                .appearance(false)
                .h_full()
                .into_any_element(),
        );
        self
    }
}

impl RenderOnce for IntTextArea {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        let border_col = if self.disabled {
            t.hairline_border
        } else if self.focused {
            t.focus_ring
        } else {
            t.control_border
        };
        // Approximate scaled monospace advance width (`7.8px * scale` per char + `8px` left padding).
        let guide_left_px = self
            .column_guide_chars
            .map(|cols| p.s_f32(8.0 + (cols as f32) * 7.8));

        div()
            .id(self.id)
            .relative()
            .h(p.s(self.height_px))
            .w_full()
            .rounded(p.s(CONTROL_RADIUS_PX as f32))
            .bg(rgb(if self.disabled {
                t.disabled_bg
            } else {
                t.island_bg
            }))
            .border_1()
            .border_color(rgb(border_col))
            .when(self.focused && !self.disabled, |el| {
                el.shadow(input_focus_ring(t.focus_ring))
            })
            .overflow_hidden()
            .when_some(guide_left_px, |el, left| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(left))
                        .w(px(1.0))
                        .bg(rgb(t.column_guide)),
                )
            })
            .when_some(self.child, |el, c| el.child(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn text_field_tracks_validation_error_state() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let valid = IntTextField::new("tf-ok", &p);
        assert!(!valid.is_invalid());

        let invalid = IntTextField::new("tf-err", &p).error("Branch name cannot contain spaces");
        assert!(invalid.is_invalid());
    }
}
