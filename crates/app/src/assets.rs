// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub const INT_UI_DARK_THEME_JSON: &str = include_str!("../../../themes/int-ui-dark.json");
pub const INT_UI_LIGHT_THEME_JSON: &str = include_str!("../../../themes/int-ui-light.json");

/// Embedded 16x16 Int UI SVG icons and brand logo implementing GPUI's `AssetSource`.
pub struct GraftAssets;

const ICON_ENTRIES: &[(&str, &[u8])] = &[
    (
        "icons/app-icon.svg",
        include_bytes!("../../../assets/icons/app-icon.svg"),
    ),
    (
        "icons/ui/worktree.svg",
        include_bytes!("../../../assets/icons/ui/worktree.svg"),
    ),
    (
        "icons/ui/branch.svg",
        include_bytes!("../../../assets/icons/ui/branch.svg"),
    ),
    (
        "icons/ui/commit.svg",
        include_bytes!("../../../assets/icons/ui/commit.svg"),
    ),
    (
        "icons/ui/diff.svg",
        include_bytes!("../../../assets/icons/ui/diff.svg"),
    ),
    (
        "icons/ui/agent.svg",
        include_bytes!("../../../assets/icons/ui/agent.svg"),
    ),
    (
        "icons/ui/fetch.svg",
        include_bytes!("../../../assets/icons/ui/fetch.svg"),
    ),
    (
        "icons/ui/pull.svg",
        include_bytes!("../../../assets/icons/ui/pull.svg"),
    ),
    (
        "icons/ui/push.svg",
        include_bytes!("../../../assets/icons/ui/push.svg"),
    ),
    (
        "icons/ui/stash.svg",
        include_bytes!("../../../assets/icons/ui/stash.svg"),
    ),
    (
        "icons/ui/refresh.svg",
        include_bytes!("../../../assets/icons/ui/refresh.svg"),
    ),
    (
        "icons/ui/search.svg",
        include_bytes!("../../../assets/icons/ui/search.svg"),
    ),
    (
        "icons/ui/terminal.svg",
        include_bytes!("../../../assets/icons/ui/terminal.svg"),
    ),
    (
        "icons/ui/lock.svg",
        include_bytes!("../../../assets/icons/ui/lock.svg"),
    ),
    (
        "icons/ui/unlock.svg",
        include_bytes!("../../../assets/icons/ui/unlock.svg"),
    ),
    (
        "icons/ui/close.svg",
        include_bytes!("../../../assets/icons/ui/close.svg"),
    ),
    (
        "icons/ui/sun.svg",
        include_bytes!("../../../assets/icons/ui/sun.svg"),
    ),
    (
        "icons/ui/moon.svg",
        include_bytes!("../../../assets/icons/ui/moon.svg"),
    ),
    (
        "icons/ui/globe.svg",
        include_bytes!("../../../assets/icons/ui/globe.svg"),
    ),
    (
        "icons/ui/dock.svg",
        include_bytes!("../../../assets/icons/ui/dock.svg"),
    ),
    (
        "icons/ui/chevron-down.svg",
        include_bytes!("../../../assets/icons/ui/chevron-down.svg"),
    ),
    (
        "icons/ui/file.svg",
        include_bytes!("../../../assets/icons/ui/file.svg"),
    ),
    (
        "icons/ui/plus.svg",
        include_bytes!("../../../assets/icons/ui/plus.svg"),
    ),
    (
        "icons/ui/auto.svg",
        include_bytes!("../../../assets/icons/ui/auto.svg"),
    ),
];

impl AssetSource for GraftAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICON_ENTRIES
            .iter()
            .find(|(key, _)| *key == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICON_ENTRIES
            .iter()
            .filter(|(key, _)| key.starts_with(path))
            .map(|(key, _)| SharedString::from(*key))
            .collect())
    }
}
