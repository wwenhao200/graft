// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntUiMode {
    Dark,
    Light,
}

/// Git- and Agent-specific semantic colors extending `gpui-component`'s ThemeColor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitThemeExt {
    pub git_added: &'static str,
    pub git_modified: &'static str,
    pub git_deleted: &'static str,
    pub git_conflict: &'static str,
    pub agent_blocked: &'static str,
    pub agent_done: &'static str,
    pub agent_working: &'static str,
    pub agent_idle: &'static str,
    pub agent_unknown: &'static str,
    pub dag_lanes: [&'static str; 6],
}

impl GitThemeExt {
    pub fn for_mode(mode: IntUiMode) -> Self {
        match mode {
            IntUiMode::Dark => Self {
                git_added: "#549159",
                git_modified: "#548AF7",
                git_deleted: "#6F737A",
                git_conflict: "#DB5C5C",
                agent_blocked: "#E5534B",
                agent_done: "#57AB5A",
                agent_working: "#3574F0",
                agent_idle: "#6F737A",
                agent_unknown: "#9E86C8",
                dag_lanes: [
                    "#3574F0", "#549159", "#C77DBB", "#E0A82E", "#2AACB8", "#DB5C5C",
                ],
            },
            IntUiMode::Light => Self {
                git_added: "#067D17",
                git_modified: "#0033B3",
                git_deleted: "#8C8C8C",
                git_conflict: "#CC3636",
                agent_blocked: "#CC3636",
                agent_done: "#067D17",
                agent_working: "#3574F0",
                agent_idle: "#6C707E",
                agent_unknown: "#871094",
                dag_lanes: [
                    "#3574F0", "#067D17", "#871094", "#C27D0E", "#00627A", "#CC3636",
                ],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_tokens_differ() {
        let dark = GitThemeExt::for_mode(IntUiMode::Dark);
        let light = GitThemeExt::for_mode(IntUiMode::Light);
        assert_ne!(dark.git_added, light.git_added);
        assert_eq!(dark.agent_working, "#3574F0");
    }
}
