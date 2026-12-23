// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOS,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    SearchEverywhere,
    Commit,
    AmendCommit,
    Push,
    Pull,
    Fetch,
    BranchesPopup,
    WorktreeSwitcher,
    ToggleAgentsPanel,
    ToggleGitLogPlacement,
    NextDiffChange,
    PrevDiffChange,
    OpenSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keybinding {
    pub command: CommandId,
    pub mac: &'static str,
    pub windows: &'static str,
    pub label: &'static str,
}

/// Core IntelliJ-aligned keymap table for macOS and Windows.
pub const KEYMAP: &[Keybinding] = &[
    Keybinding {
        command: CommandId::SearchEverywhere,
        mac: "Shift+Shift",
        windows: "Shift+Shift",
        label: "Search Everywhere",
    },
    Keybinding {
        command: CommandId::Commit,
        mac: "Cmd+K",
        windows: "Ctrl+K",
        label: "Commit Changes",
    },
    Keybinding {
        command: CommandId::AmendCommit,
        mac: "Cmd+Shift+K",
        windows: "Ctrl+Shift+K",
        label: "Amend / Push",
    },
    Keybinding {
        command: CommandId::Push,
        mac: "Cmd+Shift+K",
        windows: "Ctrl+Shift+K",
        label: "Push Commits",
    },
    Keybinding {
        command: CommandId::Pull,
        mac: "Cmd+T",
        windows: "Ctrl+T",
        label: "Update / Pull",
    },
    Keybinding {
        command: CommandId::Fetch,
        mac: "Cmd+Shift+T",
        windows: "Ctrl+Shift+T",
        label: "Fetch Remotes",
    },
    Keybinding {
        command: CommandId::BranchesPopup,
        mac: "Cmd+Shift+`",
        windows: "Ctrl+Shift+`",
        label: "Branches Popup",
    },
    Keybinding {
        command: CommandId::WorktreeSwitcher,
        mac: "Cmd+Alt+W",
        windows: "Ctrl+Alt+W",
        label: "Switch Worktree",
    },
    Keybinding {
        command: CommandId::ToggleAgentsPanel,
        mac: "Cmd+Alt+A",
        windows: "Ctrl+Alt+A",
        label: "Toggle Agents Panel",
    },
    Keybinding {
        command: CommandId::ToggleGitLogPlacement,
        mac: "Cmd+9",
        windows: "Alt+9",
        label: "Toggle Git Log Dock",
    },
    Keybinding {
        command: CommandId::NextDiffChange,
        mac: "F7",
        windows: "F7",
        label: "Next Diff Change",
    },
    Keybinding {
        command: CommandId::PrevDiffChange,
        mac: "Shift+F7",
        windows: "Shift+F7",
        label: "Previous Diff Change",
    },
    Keybinding {
        command: CommandId::OpenSettings,
        mac: "Cmd+,",
        windows: "Ctrl+Alt+S",
        label: "Settings",
    },
];

pub fn shortcut_for(command: CommandId, platform: Platform) -> Option<&'static str> {
    KEYMAP
        .iter()
        .find(|kb| kb.command == command)
        .map(|kb| match platform {
            Platform::MacOS => kb.mac,
            Platform::Windows => kb.windows,
        })
}

/// Fast case-insensitive ordered subsequence match for Int UI Speed Search & Command Palette.
pub fn speed_search_matches(query: &str, candidate: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let mut cand_chars = candidate.chars().flat_map(char::to_lowercase);
    for qc in q.chars().flat_map(char::to_lowercase) {
        if !cand_chars.any(|cc| cc == qc) {
            return false;
        }
    }
    true
}

pub fn filter_commands(query: &str) -> Vec<&'static Keybinding> {
    KEYMAP
        .iter()
        .filter(|kb| speed_search_matches(query, kb.label))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_platform_shortcuts() {
        assert_eq!(
            shortcut_for(CommandId::Commit, Platform::Windows),
            Some("Ctrl+K")
        );
        assert_eq!(
            shortcut_for(CommandId::Commit, Platform::MacOS),
            Some("Cmd+K")
        );
        assert_eq!(
            shortcut_for(CommandId::OpenSettings, Platform::Windows),
            Some("Ctrl+Alt+S")
        );
    }

    #[test]
    fn speed_search_filters_command_palette() {
        assert!(speed_search_matches("swt", "Switch Worktree"));
        assert!(!speed_search_matches("zzz", "Switch Worktree"));
        let hits = filter_commands("git log");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].command, CommandId::ToggleGitLogPlacement);
    }
}
