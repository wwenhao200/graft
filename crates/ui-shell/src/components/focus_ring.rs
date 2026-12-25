// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::IntUiPalette;
use gpui_kit::*;

/// Zero-shift `2px` vector focus ring overlay for outlined or borderless controls
/// (Secondary/Ghost buttons, text inputs, dropdowns, unchecked checkboxes, links, icon buttons,
/// segmented controls, and list rows).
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

/// Zero-shift `2px` outer vector focus ring + `1px` inner cutout gap for filled accent controls
/// (Primary/Danger buttons, Primary split buttons, and Checked/Indeterminate checkboxes).
///
/// Geometry: `inset(-3px)` expands `3px` around the control — outermost `2px` renders `ring_color`,
/// inner `1px` renders `gap_color` (`focus_ring_inner`), leaving `0px` layout shift.
pub fn focus_ring_filled(radius_px: f32, ring_color: u32, gap_color: u32, p: &IntUiPalette) -> Div {
    div()
        .absolute()
        .inset(px(-3.0))
        .rounded(p.s(radius_px + 2.5))
        .border_2()
        .border_color(rgb(ring_color))
        .child(
            div()
                .size_full()
                .rounded(p.s(radius_px + 1.0))
                .border_1()
                .border_color(rgb(gap_color)),
        )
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
