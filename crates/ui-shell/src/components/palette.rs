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

    pub const BASE_UI_FONT_PX: f32 = 13.0;
    pub const BASE_MONO_FONT_PX: f32 = 13.0;

    pub fn is_dark(&self) -> bool {
        self.mode == IntUiMode::Dark
    }

    /// Global UI layout/font scale factor derived from the active UI font size (`1.0` at `13px`).
    pub fn ui_scale(&self) -> f32 {
        (self.base_font_size / Self::BASE_UI_FONT_PX).clamp(0.75, 2.5)
    }

    /// Independent Code/Editor scale factor derived from the active monospace font size (`1.0` at `13px`).
    pub fn code_scale(&self) -> f32 {
        (self.mono_font_size / Self::BASE_MONO_FONT_PX).clamp(0.75, 2.5)
    }

    /// Scale a logical UI dimension (height, width, padding, gap, radius) proportionally to `ui_scale`.
    pub fn s_f32(&self, base_px: f32) -> f32 {
        (base_px * self.ui_scale()).round()
    }

    /// Scale a logical UI dimension into GPUI `Pixels`.
    pub fn s(&self, base_px: f32) -> Pixels {
        px(self.s_f32(base_px))
    }

    /// Scale a UI text size proportionally to `ui_scale` (floor `9px`).
    pub fn font(&self, base_px: f32) -> Pixels {
        px((base_px * self.ui_scale()).max(9.0))
    }

    /// Semantic Int UI caption font (`11px` scaled) — badges, timestamps, secondary metadata.
    pub fn font_caption(&self) -> Pixels {
        self.font(11.0)
    }

    /// Semantic Int UI small UI font (`12px` scaled) — compact rows, subtitles, toolbar pills.
    pub fn font_sm(&self) -> Pixels {
        self.font(12.0)
    }

    /// Semantic Int UI default body font (`13px` scaled) — primary controls, lists, menus.
    pub fn font_body(&self) -> Pixels {
        self.font(13.0)
    }

    /// Semantic Int UI section heading font (`16px` scaled — official UI `H2`, `16 / 20`).
    pub fn font_heading(&self) -> Pixels {
        self.font(16.0)
    }

    /// Semantic Int UI page title font (`20px` scaled — official UI `H1`, `20 / 24`).
    pub fn font_title(&self) -> Pixels {
        self.font(20.0)
    }

    /// Official Int UI `Default` / `Medium` UI line height (`16px` scaled).
    pub fn line_height_body(&self) -> Pixels {
        self.s(16.0)
    }

    /// Official Int UI `Paragraph` line height (`18px` scaled).
    pub fn line_height_paragraph(&self) -> Pixels {
        self.s(18.0)
    }

    /// Official Int UI `H2` line height (`20px` scaled).
    pub fn line_height_h2(&self) -> Pixels {
        self.s(20.0)
    }

    /// Official Int UI `H1` line height (`24px` scaled).
    pub fn line_height_h1(&self) -> Pixels {
        self.s(24.0)
    }

    /// Official Int UI `Editor` (`JetBrains Mono`) line height (`22px` code-scaled).
    pub fn line_height_editor(&self) -> Pixels {
        px((22.0 * self.code_scale()).round())
    }

    /// Scale a UI line height proportionally to `ui_scale`.
    pub fn line_height(&self, base_px: f32) -> Pixels {
        self.s(base_px)
    }

    /// Scale a code/editor layout dimension (e.g. diff line height, gutter width) to `code_scale`.
    pub fn code_s_f32(&self, base_px: f32) -> f32 {
        (base_px * self.code_scale()).round()
    }

    /// Scale a code/editor layout dimension into GPUI `Pixels`.
    pub fn code_s(&self, base_px: f32) -> Pixels {
        px(self.code_s_f32(base_px))
    }

    /// Scale a code/editor monospace text size proportionally to `code_scale` (floor `9px`).
    pub fn code_font(&self, base_px: f32) -> Pixels {
        px((base_px * self.code_scale()).max(9.0))
    }

    /// Scale a code/editor monospace line height proportionally to `code_scale`.
    pub fn code_line_height(&self, base_px: f32) -> Pixels {
        self.code_s(base_px)
    }

    /// Scaled pixel-grid Int UI SVG icon (`IconSize` scaled proportionally to `ui_scale`).
    pub fn icon(&self, path: &'static str, size: IconSize, color: u32) -> Svg {
        svg()
            .path(path)
            .size(self.s(size.px_f32()))
            .text_color(rgb(color))
            .flex_shrink_0()
    }

    /// Official Figma Int UI Kit `Popup` drop shadow (`offset (0, 6)`, `20px` blur, scaled).
    pub fn overlay_shadow(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.tokens.overlay_shadow_rgba).into(),
            offset: point(px(0.0), self.s(6.0)),
            blur_radius: self.s(20.0),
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
    /// `32×32px` — headless Alert semantic status icons (`question`, `warning`, `error`, `info`).
    Xl,
}

impl IconSize {
    pub const fn px_f32(self) -> f32 {
        match self {
            Self::Xs => 12.0,
            Self::Sm => 14.0,
            Self::Md => 16.0,
            Self::Lg => 20.0,
            Self::Xl => 32.0,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn ui_and_code_scales_are_independent() {
        let mut p = IntUiPalette::from_mode(IntUiMode::Dark);
        assert!((p.ui_scale() - 1.0).abs() < 1e-4);
        assert!((p.code_scale() - 1.0).abs() < 1e-4);
        assert_eq!(p.s_f32(24.0), 24.0);
        assert_eq!(p.code_s_f32(20.0), 20.0);

        p.base_font_size = 16.25; // 125% zoom
        p.mono_font_size = 19.5; // 150% code scale
        assert!((p.ui_scale() - 1.25).abs() < 1e-4);
        assert!((p.code_scale() - 1.5).abs() < 1e-4);
        assert_eq!(p.s_f32(24.0), 30.0);
        assert_eq!(p.code_s_f32(20.0), 30.0);
        assert_eq!(p.line_height(16.0), px(20.0));
        assert_eq!(p.code_line_height(22.0), px(33.0));
        assert_eq!(IconSize::Xl.px_f32(), 32.0);
        assert_eq!(crate::BUTTON_PADDING_X_PX, 12);
        assert_eq!(crate::DIALOG_FOOTER_HEIGHT_PX, 56);
        assert_eq!(crate::FORM_GROUP_GAP_PX, 20);
        assert_eq!(crate::BUTTON_GROUP_GAP_PX, 12);
        let shadow = p.overlay_shadow();
        assert_eq!(shadow.len(), 1);
        assert_eq!(shadow[0].blur_radius, px(25.0));
    }
}
