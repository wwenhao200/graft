// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::palette::{IconSize, IntUiPalette, icon_svg_sized};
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
}

impl IntBadge {
    pub fn neutral(label: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        let t = palette.tokens;
        Self {
            label: label.into(),
            bg: t.hover_surface,
            fg: t.text_secondary,
            border: None,
        }
    }

    pub fn accent(label: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        let t = palette.tokens;
        Self {
            label: label.into(),
            bg: t.badge_local_bg,
            fg: t.badge_local_fg,
            border: None,
        }
    }

    pub fn colored(label: impl Into<SharedString>, bg: u32, fg: u32) -> Self {
        Self {
            label: label.into(),
            bg,
            fg,
            border: None,
        }
    }

    pub fn bordered(mut self, color: u32) -> Self {
        self.border = Some(color);
        self
    }
}

impl RenderOnce for IntBadge {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .h(px(18.0))
            .px(px(5.0))
            .rounded(px(3.0))
            .bg(rgb(self.bg))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .when_some(self.border, |el, c| el.border_1().border_color(rgb(c)))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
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
        div()
            .h(px(18.0))
            .max_w(px(136.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .overflow_hidden()
            .child(icon_svg_sized(icon_path, IconSize::Xs, icon_color))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .font_weight(if self.kind == BranchPillKind::Head {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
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
        let t = self.palette.tokens;
        div()
            .h(px(18.0))
            .max_w(px(92.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .bg(rgb(t.badge_worktree_bg))
            .border_1()
            .border_color(rgb(t.hairline_border))
            .flex()
            .items_center()
            .gap(px(3.0))
            .flex_shrink_0()
            .overflow_hidden()
            .child(icon_svg_sized(
                "icons/ui/worktree.svg",
                IconSize::Xs,
                t.badge_worktree_fg,
            ))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(t.badge_worktree_fg))
                    .child(self.folder),
            )
    }
}
