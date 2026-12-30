// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub const INT_UI_DARK_THEME_JSON: &str = include_str!("../../../themes/int-ui-dark.json");
pub const INT_UI_LIGHT_THEME_JSON: &str = include_str!("../../../themes/int-ui-light.json");

/// Embedded SIL OFL-1.1 fonts (`Inter` + `JetBrains Mono`) registered at startup via `add_fonts`.
pub fn bundled_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/JetBrainsMono-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/JetBrainsMono-Medium.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../../../assets/fonts/JetBrainsMono-Bold.ttf"
        )),
    ]
}

/// Embedded 16x16 Int UI SVG icons and brand logo implementing GPUI's `AssetSource`.
pub struct GraftAssets;

const ICON_ENTRIES: &[(&str, &[u8])] = &[
    (
        "icons/app-icon.svg",
        include_bytes!("../../../assets/icons/app-icon.svg"),
    ),
    (
        "icons/ui/graft-mark.svg",
        include_bytes!("../../../assets/icons/ui/graft-mark.svg"),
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
        "icons/ui/head.svg",
        include_bytes!("../../../assets/icons/ui/head.svg"),
    ),
    (
        "icons/ui/remote-branch.svg",
        include_bytes!("../../../assets/icons/ui/remote-branch.svg"),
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
        "icons/ui/chevron-up.svg",
        include_bytes!("../../../assets/icons/ui/chevron-up.svg"),
    ),
    (
        "icons/ui/chevron-down.svg",
        include_bytes!("../../../assets/icons/ui/chevron-down.svg"),
    ),
    (
        "icons/ui/chevron-right.svg",
        include_bytes!("../../../assets/icons/ui/chevron-right.svg"),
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
    (
        "icons/ui/check.svg",
        include_bytes!("../../../assets/icons/ui/check.svg"),
    ),
    (
        "icons/ui/minus.svg",
        include_bytes!("../../../assets/icons/ui/minus.svg"),
    ),
    (
        "icons/ui/settings.svg",
        include_bytes!("../../../assets/icons/ui/settings.svg"),
    ),
    (
        "icons/ui/rollback.svg",
        include_bytes!("../../../assets/icons/ui/rollback.svg"),
    ),
    (
        "icons/ui/wand.svg",
        include_bytes!("../../../assets/icons/ui/wand.svg"),
    ),
    (
        "icons/ui/undo.svg",
        include_bytes!("../../../assets/icons/ui/undo.svg"),
    ),
    (
        "icons/ui/redo.svg",
        include_bytes!("../../../assets/icons/ui/redo.svg"),
    ),
    (
        "icons/ui/history.svg",
        include_bytes!("../../../assets/icons/ui/history.svg"),
    ),
    (
        "icons/ui/console.svg",
        include_bytes!("../../../assets/icons/ui/console.svg"),
    ),
    (
        "icons/ui/external.svg",
        include_bytes!("../../../assets/icons/ui/external.svg"),
    ),
    (
        "icons/ui/trash.svg",
        include_bytes!("../../../assets/icons/ui/trash.svg"),
    ),
    (
        "icons/ui/play.svg",
        include_bytes!("../../../assets/icons/ui/play.svg"),
    ),
    (
        "icons/ui/stop.svg",
        include_bytes!("../../../assets/icons/ui/stop.svg"),
    ),
    (
        "icons/ui/merge.svg",
        include_bytes!("../../../assets/icons/ui/merge.svg"),
    ),
    (
        "icons/ui/tag.svg",
        include_bytes!("../../../assets/icons/ui/tag.svg"),
    ),
    (
        "icons/ui/folder.svg",
        include_bytes!("../../../assets/icons/ui/folder.svg"),
    ),
    (
        "icons/ui/expand-all.svg",
        include_bytes!("../../../assets/icons/ui/expand-all.svg"),
    ),
    (
        "icons/ui/collapse-all.svg",
        include_bytes!("../../../assets/icons/ui/collapse-all.svg"),
    ),
    (
        "icons/ui/info.svg",
        include_bytes!("../../../assets/icons/ui/info.svg"),
    ),
    (
        "icons/ui/warning.svg",
        include_bytes!("../../../assets/icons/ui/warning.svg"),
    ),
    (
        "icons/ui/warning-triangle.svg",
        include_bytes!("../../../assets/icons/ui/warning-triangle.svg"),
    ),
    (
        "icons/ui/error.svg",
        include_bytes!("../../../assets/icons/ui/error.svg"),
    ),
    (
        "icons/ui/success.svg",
        include_bytes!("../../../assets/icons/ui/success.svg"),
    ),
    (
        "icons/ui/question.svg",
        include_bytes!("../../../assets/icons/ui/question.svg"),
    ),
    (
        "icons/ui/more-vertical.svg",
        include_bytes!("../../../assets/icons/ui/more-vertical.svg"),
    ),
    (
        "icons/ui/stripe/project_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/project_20x20.svg"),
    ),
    (
        "icons/ui/stripe/commit_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/commit_20x20.svg"),
    ),
    (
        "icons/ui/stripe/worktree_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/worktree_20x20.svg"),
    ),
    (
        "icons/ui/stripe/branch_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/branch_20x20.svg"),
    ),
    (
        "icons/ui/edit.svg",
        include_bytes!("../../../assets/icons/ui/edit.svg"),
    ),
    (
        "icons/ui/arrow-up.svg",
        include_bytes!("../../../assets/icons/ui/arrow-up.svg"),
    ),
    (
        "icons/ui/arrow-down.svg",
        include_bytes!("../../../assets/icons/ui/arrow-down.svg"),
    ),
    (
        "icons/ui/arrow-left.svg",
        include_bytes!("../../../assets/icons/ui/arrow-left.svg"),
    ),
    (
        "icons/ui/arrow-right.svg",
        include_bytes!("../../../assets/icons/ui/arrow-right.svg"),
    ),
    (
        "icons/ui/diff-side-by-side.svg",
        include_bytes!("../../../assets/icons/ui/diff-side-by-side.svg"),
    ),
    (
        "icons/ui/diff-unified.svg",
        include_bytes!("../../../assets/icons/ui/diff-unified.svg"),
    ),
    (
        "icons/ui/dropdown-corner.svg",
        include_bytes!("../../../assets/icons/ui/dropdown-corner.svg"),
    ),
    (
        "icons/ui/stripe/agent_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/agent_20x20.svg"),
    ),
    (
        "icons/ui/stripe/git_log_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/git_log_20x20.svg"),
    ),
    (
        "icons/ui/stripe/console_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/console_20x20.svg"),
    ),
    (
        "icons/ui/stripe/reflog_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/reflog_20x20.svg"),
    ),
    (
        "icons/ui/stripe/diff_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/diff_20x20.svg"),
    ),
    (
        "icons/ui/stripe/terminal_20x20.svg",
        include_bytes!("../../../assets/icons/ui/stripe/terminal_20x20.svg"),
    ),
    (
        "icons/ui/eye.svg",
        include_bytes!("../../../assets/icons/ui/eye.svg"),
    ),
    (
        "icons/ui/locate.svg",
        include_bytes!("../../../assets/icons/ui/locate.svg"),
    ),
    (
        "icons/ui/files/code.svg",
        include_bytes!("../../../assets/icons/ui/files/code.svg"),
    ),
    (
        "icons/ui/files/class.svg",
        include_bytes!("../../../assets/icons/ui/files/class.svg"),
    ),
    (
        "icons/ui/files/markdown.svg",
        include_bytes!("../../../assets/icons/ui/files/markdown.svg"),
    ),
    (
        "icons/ui/files/config.svg",
        include_bytes!("../../../assets/icons/ui/files/config.svg"),
    ),
    (
        "icons/ui/files/shell.svg",
        include_bytes!("../../../assets/icons/ui/files/shell.svg"),
    ),
    (
        "icons/ui/files/json.svg",
        include_bytes!("../../../assets/icons/ui/files/json.svg"),
    ),
    (
        "icons/ui/files/text.svg",
        include_bytes!("../../../assets/icons/ui/files/text.svg"),
    ),
    (
        "icons/ui/agents/claude.svg",
        include_bytes!("../../../assets/icons/ui/agents/claude.svg"),
    ),
    (
        "icons/ui/agents/codex.svg",
        include_bytes!("../../../assets/icons/ui/agents/codex.svg"),
    ),
    (
        "icons/ui/agents/gemini.svg",
        include_bytes!("../../../assets/icons/ui/agents/gemini.svg"),
    ),
    (
        "icons/ui/agents/copilot.svg",
        include_bytes!("../../../assets/icons/ui/agents/copilot.svg"),
    ),
    (
        "icons/ui/agents/opencode.svg",
        include_bytes!("../../../assets/icons/ui/agents/opencode.svg"),
    ),
    (
        "icons/ui/agents/pi.svg",
        include_bytes!("../../../assets/icons/ui/agents/pi.svg"),
    ),
];

impl AssetSource for GraftAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = ICON_ENTRIES.iter().find(|(key, _)| *key == path) {
            return Ok(Some(Cow::Borrowed(*bytes)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items: Vec<SharedString> = ICON_ENTRIES
            .iter()
            .filter(|(key, _)| key.starts_with(path))
            .map(|(key, _)| SharedString::from(*key))
            .collect();
        if let Ok(kit_items) = gpui_kit::assets::Assets.list(path) {
            items.extend(kit_items);
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_registered_svg_icons_conform_to_int_ui_grid() {
        for (key, bytes) in ICON_ENTRIES {
            assert!(!bytes.is_empty(), "empty SVG asset: {key}");
            let text = std::str::from_utf8(bytes)
                .unwrap_or_else(|e| panic!("non-UTF8 SVG asset {key}: {e}"));
            if *key == "icons/app-icon.svg" || *key == "icons/ui/graft-mark.svg" {
                assert!(text.contains("<svg"), "{key} must be a valid SVG");
                continue;
            }
            assert!(
                text.contains("JetBrains") || text.contains("Graft Contributors"),
                "UI icon {key} must be an official JetBrains Int UI or Graft Contributors (Apache-2.0) SVG"
            );
            if *key == "icons/ui/dropdown-corner.svg" {
                assert!(
                    text.contains(r#"viewBox="0 0 5 5""#),
                    "dropdown corner badge {key} must use 5x5 viewBox"
                );
            } else if key.starts_with("icons/ui/stripe/") {
                assert!(
                    text.contains(r#"viewBox="0 0 20 20""#),
                    "stripe icon {key} must use 20x20 viewBox"
                );
            } else {
                assert!(
                    text.contains(r#"viewBox="0 0 16 16""#),
                    "UI icon {key} must use 16x16 viewBox"
                );
            }
            assert!(
                text.contains("currentColor"),
                "monochrome Int UI icon {key} must use currentColor"
            );
            assert!(
                !text.contains("#6C707E") && !text.contains("#CED0D6") && !text.contains("#EBECF0"),
                "Int UI icon {key} must not hardcode raw JetBrains neutral hex colors"
            );
        }
    }

    #[test]
    fn semantic_status_and_project_stripe_icons_load() {
        let required = [
            "icons/ui/info.svg",
            "icons/ui/warning.svg",
            "icons/ui/error.svg",
            "icons/ui/success.svg",
            "icons/ui/question.svg",
            "icons/ui/more-vertical.svg",
            "icons/ui/stripe/project_20x20.svg",
        ];
        for key in required {
            let loaded = GraftAssets
                .load(key)
                .expect("asset load should not error")
                .unwrap_or_else(|| panic!("missing required SVG icon {key}"));
            let text = std::str::from_utf8(&loaded).expect("valid utf-8 svg");
            assert!(text.contains("<svg"), "{key} must contain <svg");
        }
    }

    #[test]
    fn bundled_commit_panel_icons_load_as_valid_svg() {
        let required = [
            "icons/ui/eye.svg",
            "icons/ui/locate.svg",
            "icons/ui/files/code.svg",
            "icons/ui/files/class.svg",
            "icons/ui/files/markdown.svg",
            "icons/ui/files/config.svg",
            "icons/ui/files/shell.svg",
            "icons/ui/files/json.svg",
            "icons/ui/files/text.svg",
        ];
        for key in required {
            let loaded = GraftAssets
                .load(key)
                .expect("asset load should not error")
                .unwrap_or_else(|| panic!("missing required Commit panel SVG icon {key}"));
            let text = std::str::from_utf8(&loaded).expect("valid utf-8 svg");
            assert!(text.contains("<svg"), "{key} must contain <svg");
            assert!(
                text.contains(r#"viewBox="0 0 16 16""#),
                "{key} must use 16x16 viewBox"
            );
        }
    }
}
