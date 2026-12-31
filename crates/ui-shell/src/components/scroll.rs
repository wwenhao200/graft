// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Unified IntelliJ Islands scrollbar primitives re-exported from `ui-shell`.
//!
//! All views in `graft-app` should import scrollable traits and scrollbar
//! overlays from `graft_ui_shell::components` so scrollbar visuals, hit areas,
//! and horizontal/vertical behavior remain consistent across every pane.

pub use gpui_kit::component::scroll::{ScrollableElement, Scrollbar, ScrollbarAxis};
use gpui_kit::*;

/// Alias for the unified Int UI scrollbar overlay element.
pub type IntScrollbar = Scrollbar;

/// Wrap a stateful `Div` with vertical scrolling bound to an explicit `ScrollHandle`
/// and a paired `IntScrollbar::vertical(handle)` overlay so programmatic `set_offset(...)`
/// calls and user scrollbar dragging share the exact same `ScrollHandle`.
pub fn scrollable_y_with_handle(content: Stateful<Div>, handle: &ScrollHandle) -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(content.overflow_y_scroll().track_scroll(handle).size_full())
        .child(IntScrollbar::vertical(handle))
        .into_any_element()
}

/// Wrap a stateful `Div` with horizontal scrolling bound to an explicit `ScrollHandle`
/// and a paired `IntScrollbar::horizontal(handle)` overlay so programmatic `set_offset(...)`
/// calls, mouse-wheel horizontal panning, and scrollbar dragging share the exact same handle.
pub fn scrollable_x_with_handle(content: Stateful<Div>, handle: &ScrollHandle) -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(content.overflow_x_scroll().track_scroll(handle).size_full())
        .child(IntScrollbar::horizontal(handle))
        .into_any_element()
}

/// Wrap a stateful `Div` with both vertical and horizontal scrolling bound to an explicit
/// `ScrollHandle` and paired vertical + horizontal `IntScrollbar` overlays.
pub fn scrollable_xy_with_handle(content: Stateful<Div>, handle: &ScrollHandle) -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(content.overflow_scroll().track_scroll(handle).size_full())
        .child(IntScrollbar::vertical(handle))
        .child(IntScrollbar::horizontal(handle))
        .into_any_element()
}
