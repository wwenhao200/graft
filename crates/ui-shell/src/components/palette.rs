// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;
use graft_theme_intui::{IntUiMode, IntUiTokens};

/// Unified runtime Int UI palette derived from `gpui-component`'s active `Theme`
/// paired with JetBrains Jewel `IntUiTokens`.
#[derive(Debug, Clone)]
pub struct IntUiPalette {
    pub mode: IntUiMode,
    pub tokens: IntUiTokens,
    pub ui_font: SharedString,
    pub mono_font: SharedString,
    pub base_font_size: f32,
    pub mono_font_size: f32,
}

impl IntUiPalette {
    pub fn from_mode(mode: IntUiMode) -> Self {
        Self {
            mode,
            tokens: IntUiTokens::for_mode(mode),
            ui_font: SharedString::from("Inter"),
            mono_font: SharedString::from("JetBrains Mono"),
            base_font_size: 13.0,
            mono_font_size: 13.0,
        }
    }

    pub fn from_theme(theme: &Theme) -> Self {
        let mode = match theme.mode {
            ThemeMode::Dark => IntUiMode::Dark,
            ThemeMode::Light => IntUiMode::Light,
        };
        let ui_font = if theme.font_family.is_empty() {
            SharedString::from("Inter")
        } else {
            theme.font_family.clone()
        };
        let mono_font = if theme.mono_font_family.is_empty() {
            SharedString::from("JetBrains Mono")
        } else {
            theme.mono_font_family.clone()
        };
        let base_font_size = {
            let sz: f32 = theme.font_size.into();
            if sz > 0.0 { sz } else { 13.0 }
        };
        let mono_font_size = {
            let sz: f32 = theme.mono_font_size.into();
            if sz > 0.0 { sz } else { 13.0 }
        };
        Self {
            mode,
            tokens: IntUiTokens::for_mode(mode),
            ui_font,
            mono_font,
            base_font_size,
            mono_font_size,
        }
    }

    pub fn is_dark(&self) -> bool {
        self.mode == IntUiMode::Dark
    }

    /// Official Figma Int UI Kit `Popup` drop shadow (`offset (0, 6)`, `20px` blur).
    pub fn overlay_shadow(&self) -> Vec<BoxShadow> {
        let alpha = if self.is_dark() { 0.45 } else { 0.24 };
        vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, alpha),
            offset: point(px(0.0), px(6.0)),
            blur_radius: px(20.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }
}

/// Discrete Int UI pixel-grid icon sizes aligned to `INT_UI_DESIGN.md` §6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSize {
    /// `12×12px` — inline badges, tree chevrons, checkbox glyphs, status bar icons.
    Xs,
    /// `14×14px` — compact controls, row actions, file/branch list glyphs.
    Sm,
    /// `16×16px` — default Main Toolbar, panel headers, dialogs, buttons.
    Md,
    /// `20×20px` — Left & Right Tool Window Stripe icons (`icons/ui/stripe/*_20x20.svg`).
    Lg,
}

impl IconSize {
    pub const fn px_f32(self) -> f32 {
        match self {
            Self::Xs => 12.0,
            Self::Sm => 14.0,
            Self::Md => 16.0,
            Self::Lg => 20.0,
        }
    }
}

/// Crisp pixel-grid Int UI SVG icon helper enforcing `IconSize` (`12/14/16/20px`).
pub fn icon_svg_sized(path: &'static str, size: IconSize, color: u32) -> Svg {
    svg()
        .path(path)
        .size(px(size.px_f32()))
        .text_color(rgb(color))
        .flex_shrink_0()
}
