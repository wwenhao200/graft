// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::assets::{INT_UI_DARK_THEME_JSON, INT_UI_LIGHT_THEME_JSON, bundled_fonts};
use crate::config::{
    EDITOR_FONT_FAMILY_DEFAULT, EDITOR_FONT_SIZE_MAX_PX, EDITOR_FONT_SIZE_MIN_PX,
    UI_FONT_FAMILY_DEFAULT, UI_FONT_SIZE_MAX_PX, UI_FONT_SIZE_MIN_PX, UI_ZOOM_MAX_PERCENT,
    UI_ZOOM_MIN_PERCENT,
};
use gpui_kit::component::theme::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{App, SharedString, Window, px};
use graft_i18n::AppLocale;
use graft_theme_intui::IntUiMode;
#[cfg(debug_assertions)]
use std::path::PathBuf;

/// Register bundled SIL OFL-1.1 fonts (`Inter` + `JetBrains Mono`), load Int UI Dark/Light
/// themes into `ThemeRegistry` (with live watch in dev mode), and synchronize both
/// `graft-i18n` and `gpui-component` locales.
pub fn init_intui_theme_and_fonts(mode: IntUiMode, locale: AppLocale, cx: &mut App) {
    if let Err(err) = cx.text_system().add_fonts(bundled_fonts()) {
        tracing::warn!("Failed to register bundled Inter/JetBrains Mono fonts: {err}");
    }

    {
        let registry = ThemeRegistry::global_mut(cx);
        if let Err(err) = registry.load_themes_from_str(INT_UI_DARK_THEME_JSON) {
            tracing::warn!("Failed to load Int UI Dark theme: {err}");
        }
        if let Err(err) = registry.load_themes_from_str(INT_UI_LIGHT_THEME_JSON) {
            tracing::warn!("Failed to load Int UI Light theme: {err}");
        }
    }

    #[cfg(debug_assertions)]
    {
        let local_themes_dir = PathBuf::from("themes");
        if local_themes_dir.is_dir() {
            let _ = ThemeRegistry::watch_dir(local_themes_dir, cx, move |cx| {
                apply_intui_mode(mode, cx);
            });
        }
    }

    apply_intui_mode(mode, cx);
    apply_intui_locale(locale);
}

pub fn apply_intui_mode(mode: IntUiMode, cx: &mut App) {
    let target_name = match mode {
        IntUiMode::Dark => "Int UI Dark",
        IntUiMode::Light => "Int UI Light",
    };
    let target_mode = match mode {
        IntUiMode::Dark => ThemeMode::Dark,
        IntUiMode::Light => ThemeMode::Light,
    };
    if let Some(cfg) = ThemeRegistry::global(cx).themes().get(target_name).cloned() {
        let theme = Theme::global_mut(cx);
        match mode {
            IntUiMode::Dark => theme.dark_theme = cfg.clone(),
            IntUiMode::Light => theme.light_theme = cfg.clone(),
        }
        theme.apply_config(&cfg);
    }
    Theme::change(target_mode, None, cx);
}

/// Apply IntelliJ-style global UI zoom + independent UI font/size and Code/Editor font/size.
/// Updates `Theme::font_family`, `Theme::mono_font_family`, `Theme::font_size`,
/// `Theme::mono_font_size`, and `window.set_rem_size(...)` so both `gpui-component` primitives
/// (`Input`, `Textarea`, `Editor`, `Scrollbar`) and `ui-shell` scale together while keeping
/// code/diff typography independently configurable.
pub fn apply_intui_typography(
    ui_zoom_percent: u32,
    ui_font_size_px: u32,
    ui_font_family: &str,
    editor_font_size_px: u32,
    editor_font_family: &str,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    let zoom_scale =
        (ui_zoom_percent.clamp(UI_ZOOM_MIN_PERCENT, UI_ZOOM_MAX_PERCENT) as f32) / 100.0;
    let ui_px = (ui_font_size_px.clamp(UI_FONT_SIZE_MIN_PX, UI_FONT_SIZE_MAX_PX) as f32
        * zoom_scale)
        .clamp(9.0, 36.0);
    let mono_px = (editor_font_size_px.clamp(EDITOR_FONT_SIZE_MIN_PX, EDITOR_FONT_SIZE_MAX_PX)
        as f32
        * zoom_scale)
        .clamp(9.0, 42.0);
    let ui_family = if ui_font_family.trim().is_empty() {
        UI_FONT_FAMILY_DEFAULT
    } else {
        ui_font_family.trim()
    };
    let editor_family = if editor_font_family.trim().is_empty() {
        EDITOR_FONT_FAMILY_DEFAULT
    } else {
        editor_font_family.trim()
    };
    {
        let theme = Theme::global_mut(cx);
        theme.font_family = SharedString::from(ui_family.to_string());
        theme.mono_font_family = SharedString::from(editor_family.to_string());
        theme.font_size = px(ui_px);
        theme.mono_font_size = px(mono_px);
    }
    if let Some(win) = window {
        let ui_scale = (ui_px / 13.0).clamp(0.75, 2.5);
        win.set_rem_size(px(16.0 * ui_scale));
    }
}

pub fn apply_intui_locale(locale: AppLocale) {
    locale.apply();
    gpui_kit::component::set_locale(locale.as_code());
}

#[cfg(test)]
pub(crate) static LOCALE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::theme::ThemeSet;

    #[test]
    fn theme_jsons_deserialize_into_gpui_component_theme_set() {
        let dark: ThemeSet =
            serde_json::from_str(INT_UI_DARK_THEME_JSON).expect("Int UI Dark ThemeSet");
        let light: ThemeSet =
            serde_json::from_str(INT_UI_LIGHT_THEME_JSON).expect("Int UI Light ThemeSet");

        for (label, set) in [("dark", &dark), ("light", &light)] {
            assert_eq!(set.themes.len(), 1, "{label} should contain 1 theme");
            let cfg = &set.themes[0];
            assert_eq!(cfg.font_family.as_deref(), Some("Inter"));
            assert_eq!(cfg.mono_font_family.as_deref(), Some("JetBrains Mono"));
            assert_eq!(cfg.font_size, Some(13.0));
            assert_eq!(cfg.mono_font_size, Some(13.0));
            assert_eq!(cfg.radius, Some(4));
            assert_eq!(cfg.radius_lg, Some(8));
            assert_eq!(cfg.shadow, Some(false));
            let highlight = cfg.highlight.as_ref().expect("highlight config");
            assert!(
                highlight.syntax.keyword.is_some(),
                "{label} highlight.syntax.keyword must be populated"
            );
            assert!(
                highlight.syntax.function.is_some(),
                "{label} highlight.syntax.function must be populated"
            );
            assert!(
                highlight.syntax.string.is_some(),
                "{label} highlight.syntax.string must be populated"
            );
        }
    }

    #[test]
    fn syncs_graft_i18n_and_gpui_component_locale() {
        let _guard = LOCALE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        apply_intui_locale(AppLocale::ZhCn);
        assert_eq!(&*gpui_kit::component::locale(), "zh-CN");
        assert_eq!(graft_i18n::translate("toolbar.commit"), "提交");

        apply_intui_locale(AppLocale::En);
        assert_eq!(&*gpui_kit::component::locale(), "en");
        assert_eq!(graft_i18n::translate("toolbar.commit"), "Commit");
    }
}
