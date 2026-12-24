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
        Self {
            mode,
            tokens: IntUiTokens::for_mode(mode),
            ui_font,
            mono_font,
            base_font_size: 13.0,
            mono_font_size: 13.0,
        }
    }

    pub fn is_dark(&self) -> bool {
        self.mode == IntUiMode::Dark
    }

    /// Official Jewel `PopupContainerColors.shadow` (`0x66000000` Dark / `0x78919191` Light, `12dp` blur).
    pub fn overlay_shadow(&self) -> Vec<BoxShadow> {
        let alpha = if self.is_dark() { 0.40 } else { 0.22 };
        vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, alpha),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(12.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }
}

/// Crisp 16x16 (or custom pixel-grid) Int UI SVG icon helper.
pub fn icon_svg(path: &'static str, size_px: f32, color: u32) -> Svg {
    svg()
        .path(path)
        .size(px(size_px))
        .text_color(rgb(color))
        .flex_shrink_0()
}
