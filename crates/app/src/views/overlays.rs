// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::*;
use graft_ui_shell::components::IntUiPalette;

impl GraftWindow {
    pub(crate) fn activate_selected_palette_item(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
    }

    pub(crate) fn render_command_palette(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().into_any_element()
    }

    pub(crate) fn render_settings_modal(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().into_any_element()
    }

    pub(crate) fn render_confirm_modal(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().into_any_element()
    }
}
