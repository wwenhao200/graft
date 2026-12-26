// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOS,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    SearchEverywhere,
    OpenRepository,
    Commit,
    AmendCommit,
    Push,
    Pull,
    Fetch,
    ManageRemotes,
    BranchesPopup,
    WorktreeSwitcher,
    ToggleAgentsPanel,
    ToggleGitLogPlacement,
    ToggleDiff,
    ToggleConsole,
    ToggleReflog,
    NextDiffChange,
    PrevDiffChange,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    OpenSettings,
    OpenDiagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keybinding {
    pub command: CommandId,
    pub mac: &'static str,
    pub windows: &'static str,
    pub label: &'static str,
}

/// Core IntelliJ-aligned keymap table for macOS and Windows (Spec Section 4.4).
pub const KEYMAP: &[Keybinding] = &[
    Keybinding {
        command: CommandId::SearchEverywhere,
        mac: "Cmd+Shift+A",
        windows: "Ctrl+Shift+A",
        label: "Search Everywhere",
    },
    Keybinding {
        command: CommandId::OpenRepository,
        mac: "Cmd+O",
        windows: "Ctrl+O",
        label: "Open Repository...",
    },
    Keybinding {
        command: CommandId::Commit,
        mac: "Cmd+K",
        windows: "Ctrl+K",
        label: "Commit Changes",
    },
    Keybinding {
        command: CommandId::AmendCommit,
        mac: "Cmd+Alt+K",
        windows: "Ctrl+Alt+K",
        label: "Toggle Amend Commit",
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
        label: "Update Project / Pull",
    },
    Keybinding {
        command: CommandId::Fetch,
        mac: "Cmd+Shift+T",
        windows: "Ctrl+Shift+T",
        label: "Fetch Remotes",
    },
    Keybinding {
        command: CommandId::ManageRemotes,
        mac: "",
        windows: "",
        label: "Manage Remotes...",
    },
    Keybinding {
        command: CommandId::BranchesPopup,
        mac: "Cmd+Shift+B",
        windows: "Ctrl+Shift+B",
        label: "Worktrees & Branches Popup",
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
        command: CommandId::ToggleDiff,
        mac: "Cmd+D",
        windows: "Ctrl+D",
        label: "Show / Focus Diff",
    },
    Keybinding {
        command: CommandId::ToggleConsole,
        mac: "Cmd+Alt+C",
        windows: "Ctrl+Alt+C",
        label: "Toggle Git Console",
    },
    Keybinding {
        command: CommandId::ToggleReflog,
        mac: "Cmd+Alt+R",
        windows: "Ctrl+Alt+R",
        label: "Toggle Reflog",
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
        command: CommandId::ZoomIn,
        mac: "Cmd+=",
        windows: "Ctrl+=",
        label: "Zoom In IDE",
    },
    Keybinding {
        command: CommandId::ZoomOut,
        mac: "Cmd+-",
        windows: "Ctrl+-",
        label: "Zoom Out IDE",
    },
    Keybinding {
        command: CommandId::ResetZoom,
        mac: "Cmd+0",
        windows: "Ctrl+0",
        label: "Reset IDE Zoom",
    },
    Keybinding {
        command: CommandId::OpenSettings,
        mac: "Cmd+,",
        windows: "Ctrl+Alt+S",
        label: "Settings",
    },
    Keybinding {
        command: CommandId::OpenDiagnostics,
        mac: "",
        windows: "",
        label: "Diagnostics: Performance & Crash Monitor",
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

/// Detects IntelliJ's signature double-Shift (`Shift+Shift`) within 350ms without intervening keys.
#[derive(Debug, Clone, Default)]
pub struct DoubleShiftTracker {
    last_shift: Option<Instant>,
}

impl DoubleShiftTracker {
    pub const THRESHOLD: Duration = Duration::from_millis(350);

    pub fn record_shift(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.last_shift
            && now.saturating_duration_since(prev) <= Self::THRESHOLD
        {
            self.last_shift = None;
            return true;
        }
        self.last_shift = Some(now);
        false
    }

    pub fn reset(&mut self) {
        self.last_shift = None;
    }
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

    #[test]
    fn aligns_section_4_4_shortcuts_and_double_shift() {
        assert_eq!(
            shortcut_for(CommandId::SearchEverywhere, Platform::Windows),
            Some("Ctrl+Shift+A")
        );
        assert_eq!(
            shortcut_for(CommandId::BranchesPopup, Platform::Windows),
            Some("Ctrl+Shift+B")
        );
        assert_eq!(
            shortcut_for(CommandId::ToggleDiff, Platform::MacOS),
            Some("Cmd+D")
        );

        let mut tracker = DoubleShiftTracker::default();
        let t0 = Instant::now();
        assert!(!tracker.record_shift(t0));
        assert!(tracker.record_shift(t0 + Duration::from_millis(200)));
        assert!(!tracker.record_shift(t0 + Duration::from_millis(700)));
    }
}
