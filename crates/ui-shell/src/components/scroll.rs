// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Unified IntelliJ Islands scrollbar primitives re-exported from `ui-shell`.
//!
//! All views in `graft-app` should import scrollable traits and scrollbar
//! overlays from `graft_ui_shell::components` so scrollbar visuals, hit areas,
//! and horizontal/vertical behavior remain consistent across every pane.

pub use gpui_kit::component::scroll::{ScrollableElement, Scrollbar, ScrollbarAxis};

/// Alias for the unified Int UI scrollbar overlay element.
pub type IntScrollbar = Scrollbar;
