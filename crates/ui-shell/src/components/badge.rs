// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::{IconSize, IntUiPalette};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchPillKind {
    Head,
    Local,
    Remote,
}

/// Compact 18px metadata chip (`11px` font, `3px` radius).
#[derive(IntoElement)]
pub struct IntBadge {
    label: SharedString,
    bg: u32,
    fg: u32,
    border: Option<u32>,
    scale: f32,
}

impl IntBadge {
    pub fn neutral(label: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        let t = palette.tokens;
        Self {
            label: label.into(),
            bg: t.hover_surface,
            fg: t.text_secondary,
            border: None,
            scale: palette.ui_scale(),
        }
    }

    pub fn accent(label: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        let t = palette.tokens;
        Self {
            label: label.into(),
            bg: t.badge_local_bg,
            fg: t.badge_local_fg,
            border: None,
            scale: palette.ui_scale(),
        }
    }

    pub fn colored(label: impl Into<SharedString>, bg: u32, fg: u32) -> Self {
        Self {
            label: label.into(),
            bg,
            fg,
            border: None,
            scale: 1.0,
        }
    }

    pub fn scaled(mut self, palette: &IntUiPalette) -> Self {
        self.scale = palette.ui_scale();
        self
    }

    pub fn bordered(mut self, color: u32) -> Self {
        self.border = Some(color);
        self
    }
}

impl RenderOnce for IntBadge {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let s = self.scale;
        div()
            .h(px((18.0 * s).round()))
            .px(px((5.0 * s).round()))
            .rounded(px((3.0 * s).round()))
            .bg(rgb(self.bg))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .when_some(self.border, |el, c| el.border_1().border_color(rgb(c)))
            .text_size(px((11.0 * s).max(9.0)))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(self.fg))
            .child(self.label)
    }
}

/// IntelliJ-style branch ref capsule for Commit Log rows and headers.
#[derive(IntoElement)]
pub struct IntBranchPill {
    name: SharedString,
    kind: BranchPillKind,
    palette: IntUiPalette,
}

impl IntBranchPill {
    pub fn new(
        name: impl Into<SharedString>,
        kind: BranchPillKind,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            palette: palette.clone(),
        }
    }
}

impl RenderOnce for IntBranchPill {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        // Official IntelliJ New UI (`expUI` / `LabelPainter.java`):
        // neutral tinted chip with vibrant `VersionControl.GitLog.*IconColor` icon.
        let (icon_path, icon_color, bg, border) = match self.kind {
            BranchPillKind::Head => (
                "icons/ui/head.svg",
                t.ref_head_icon,
                t.ref_pill_bg,
                t.ref_pill_border,
            ),
            BranchPillKind::Local => (
                "icons/ui/branch.svg",
                t.ref_local_icon,
                t.ref_pill_bg,
                t.ref_pill_border,
            ),
            BranchPillKind::Remote => (
                "icons/ui/remote-branch.svg",
                t.ref_remote_icon,
                t.ref_pill_bg,
                t.ref_pill_border,
            ),
        };
        let p = &self.palette;
        div()
            .h(p.s(18.0))
            .max_w(p.s(136.0))
            .px(p.s(5.0))
            .rounded(p.s(4.0))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .flex()
            .items_center()
            .gap(p.s(4.0))
            .flex_shrink_0()
            .overflow_hidden()
            .child(p.icon(icon_path, IconSize::Xs, icon_color))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(p.font(12.0))
                    .font_weight(if self.kind == BranchPillKind::Head {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(t.text_primary))
                    .child(self.name),
            )
    }
}

/// Worktree-occupied badge shown on Branches and Commit Log refs when checked out in another worktree.
#[derive(IntoElement)]
pub struct IntWorktreeBadge {
    folder: SharedString,
    palette: IntUiPalette,
}

impl IntWorktreeBadge {
    pub fn new(folder: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        Self {
            folder: folder.into(),
            palette: palette.clone(),
        }
    }
}

impl RenderOnce for IntWorktreeBadge {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = &self.palette;
        let t = p.tokens;
        div()
            .h(p.s(18.0))
            .max_w(p.s(92.0))
            .px(p.s(5.0))
            .rounded(p.s(4.0))
            .bg(rgb(t.badge_worktree_bg))
            .border_1()
            .border_color(rgb(t.hairline_border))
            .flex()
            .items_center()
            .gap(p.s(3.0))
            .flex_shrink_0()
            .overflow_hidden()
            .child(p.icon("icons/ui/worktree.svg", IconSize::Xs, t.badge_worktree_fg))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(p.font(11.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(t.badge_worktree_fg))
                    .child(self.folder),
            )
    }
}
