// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};

rust_i18n::i18n!("../../locales", fallback = "en");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppLocale {
    En,
    ZhCn,
}

impl AppLocale {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    pub fn detect_system() -> Self {
        match sys_locale::get_locale() {
            Some(loc) if loc.to_lowercase().starts_with("zh") => Self::ZhCn,
            _ => Self::En,
        }
    }

    pub fn apply(self) {
        rust_i18n::set_locale(self.as_code());
    }
}

pub fn translate(key: &str) -> String {
    rust_i18n::t!(key).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_between_en_and_zh_cn() {
        AppLocale::En.apply();
        assert_eq!(translate("toolbar.commit"), "Commit");

        AppLocale::ZhCn.apply();
        assert_eq!(translate("toolbar.commit"), "提交");

        AppLocale::En.apply();
    }
}
