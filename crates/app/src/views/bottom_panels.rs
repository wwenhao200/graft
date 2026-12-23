// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::*;
use graft_ui_shell::components::IntUiPalette;

impl GraftWindow {
    pub(crate) fn render_git_console(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().size_full().into_any_element()
    }

    pub(crate) fn render_reflog_panel(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().size_full().into_any_element()
    }
}
