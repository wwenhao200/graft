// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::workbench::GraftWindow;
use gpui_kit::*;
use graft_syntax::LanguageId;
use graft_ui_shell::components::IntUiPalette;

#[derive(Debug, Clone, Default)]
pub(crate) struct DiffSyntaxCache;

pub(crate) fn build_diff_syntax_cache(
    _old_text: &str,
    _new_text: &str,
    _lang: LanguageId,
) -> DiffSyntaxCache {
    DiffSyntaxCache
}

impl GraftWindow {
    pub(crate) fn render_diff_pane(
        &self,
        _p: &IntUiPalette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().size_full().into_any_element()
    }
}
