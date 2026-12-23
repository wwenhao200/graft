// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::*;
use graft_ui_shell::components::IntUiPalette;

impl GraftWindow {
    pub(crate) fn render_agents_panel(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().size_full().into_any_element()
    }

    pub(crate) fn render_agent_log_pane(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().size_full().into_any_element()
    }
}
