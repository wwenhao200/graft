// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::IntUiPalette;
use gpui_kit::*;
use std::cell::Cell;

thread_local! {
    static TAB_STOPS_SUPPRESSED: Cell<bool> = const { Cell::new(false) };
}

/// Temporarily suppresses `tab_stop` registration for `Int*` controls during GPUI's
/// pre-order `RenderOnce` traversal (used to trap `Tab` focus inside open modal dialogs).
pub fn set_tab_stops_suppressed(suppressed: bool) {
    TAB_STOPS_SUPPRESSED.with(|c| c.set(suppressed));
}

fn tab_stops_suppressed() -> bool {
    TAB_STOPS_SUPPRESSED.with(Cell::get)
}

/// Layout-transparent `RenderOnce` wrapper that sets whether descendant `Int*` controls
/// participate in `Tab` focus traversal during GPUI's pre-order element layout pass.
#[derive(IntoElement)]
pub struct TabStopScope {
    suppressed: bool,
    child: AnyElement,
}

impl TabStopScope {
    pub fn new(suppressed: bool, child: impl IntoElement) -> Self {
        Self {
            suppressed,
            child: child.into_any_element(),
        }
    }
}

impl RenderOnce for TabStopScope {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        set_tab_stops_suppressed(self.suppressed);
        self.child
    }
}

/// Zero-shift `2px` vector focus ring overlay for borderless controls
/// (Ghost buttons, links, icon buttons, toolbar dropdowns, and list rows).
///
/// The parent element MUST be `.relative()` and MUST NOT clip its own bounds with
/// `.overflow_hidden()` (place `.overflow_hidden()` on an inner child wrapper instead).
pub fn focus_ring_outlined(radius_px: f32, color: u32, p: &IntUiPalette) -> Div {
    div()
        .absolute()
        .inset(px(-1.0))
        .rounded(p.s(radius_px + 1.0))
        .border_2()
        .border_color(rgb(color))
}

/// Zero-shift `2px` vector focus ring overlay for controls that already carry a `1px` border
/// (Secondary/Toggle buttons, text inputs, dropdowns, and unchecked checkboxes).
///
/// Because GPUI positions `.absolute()` children relative to the parent's *padding box*
/// (inside the `1px` border), `inset(-2px)` places the `2px` focus ring at `[-1px .. +1px]`
/// around the control's border box — matching JetBrains Int UI's outer 2px blue ring 1:1.
pub fn focus_ring_outlined_bordered(radius_px: f32, color: u32, p: &IntUiPalette) -> Div {
    div()
        .absolute()
        .inset(px(-2.0))
        .rounded(p.s(radius_px + 1.0))
        .border_2()
        .border_color(rgb(color))
}

/// Zero-shift `2px` outer vector focus ring + `1px` inner cutout gap for filled accent controls
/// (Primary/Danger buttons, Primary split buttons, and Checked/Indeterminate checkboxes).
///
/// Rendered as two sibling overlays inside a borderless wrapper because GPUI paints a `Div`'s
/// own border *after* its children — nesting `border_1()` inside `border_2()` would cause the
/// outer blue border to paint over the straight edges of the inner cutout gap.
///
/// Geometry (parent must be borderless & `.relative()`, without `.overflow_hidden()`):
/// - `[-1px .. 0px]`: `1px` inner cutout gap (`gap_color`, radius `r + 1`)
/// - `[-3px .. -1px]`: `2px` outer focus ring (`ring_color`, radius `r + 3`)
pub fn focus_ring_filled(radius_px: f32, ring_color: u32, gap_color: u32, p: &IntUiPalette) -> Div {
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .absolute()
                .inset(px(-1.0))
                .rounded(p.s(radius_px + 1.0))
                .border_1()
                .border_color(rgb(gap_color)),
        )
        .child(
            div()
                .absolute()
                .inset(px(-3.0))
                .rounded(p.s(radius_px + 3.0))
                .border_2()
                .border_color(rgb(ring_color)),
        )
}

/// Allocates or retrieves a persistent, tab-stoppable GPUI `FocusHandle` keyed to `id`
/// so stateless `RenderOnce` controls automatically participate in keyboard Tab traversal
/// and render official Int UI focus rings when focused.
pub fn use_control_focus_handle(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    let key = ElementId::Name(SharedString::from(format!("int-focus-{id}")));
    let handle = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle());
    handle.read(cx).clone().tab_stop(!tab_stops_suppressed())
}

/// Returns `true` when `ev` is an unmodified `Enter` or `Space` activation keystroke.
pub fn is_activation_key(ev: &KeyDownEvent) -> bool {
    let mods = ev.keystroke.modifiers;
    if mods.control || mods.alt || mods.platform || mods.function {
        return false;
    }
    matches!(ev.keystroke.key.as_str(), "enter" | "space")
}

/// Synthesizes a GPUI `ClickEvent::Keyboard` so focused controls can reuse their `on_click`
/// handler when activated via `Enter` or `Space`.
pub fn keyboard_click_event(_ev: &KeyDownEvent) -> ClickEvent {
    ClickEvent::Keyboard(KeyboardClickEvent::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn focus_ring_helpers_construct_for_dark_and_light_modes() {
        for mode in [IntUiMode::Dark, IntUiMode::Light] {
            let mut p = IntUiPalette::from_mode(mode);
            let t = p.tokens;
            let _outlined = focus_ring_outlined(4.0, t.focus_ring, &p);
            let _filled = focus_ring_filled(3.0, t.focus_ring, t.focus_ring_inner, &p);
            p.base_font_size = 19.5; // 150% scale
            let _scaled = focus_ring_outlined(4.0, t.focus_ring, &p);
        }
    }
}
