// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::assets::{INT_UI_DARK_THEME_JSON, INT_UI_LIGHT_THEME_JSON, bundled_fonts};
use gpui_kit::App;
use gpui_kit::component::theme::{Theme, ThemeMode, ThemeRegistry};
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

pub fn apply_intui_locale(locale: AppLocale) {
    locale.apply();
    gpui_kit::component::set_locale(locale.as_code());
}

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
            assert_eq!(cfg.radius_lg, Some(6));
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
        apply_intui_locale(AppLocale::ZhCn);
        assert_eq!(&*gpui_kit::component::locale(), "zh-CN");
        assert_eq!(graft_i18n::translate("toolbar.commit"), "提交");

        apply_intui_locale(AppLocale::En);
        assert_eq!(&*gpui_kit::component::locale(), "en");
        assert_eq!(graft_i18n::translate("toolbar.commit"), "Commit");
    }
}
