// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};

/// 5-state coding-agent lifecycle ordered by user urgency:
/// `Blocked` > `Done` > `Working` > `Idle` > `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AgentState {
    Blocked = 0,
    Done = 1,
    Working = 2,
    Idle = 3,
    Unknown = 4,
}

impl AgentState {
    pub fn from_protocol_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "blocked" | "needs_approval" | "waiting" | "error" | "failed" => Some(Self::Blocked),
            "done" | "completed" | "finished" => Some(Self::Done),
            "working" | "running" | "busy" => Some(Self::Working),
            "idle" | "ready" => Some(Self::Idle),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_by_urgency_order() {
        let mut states = vec![
            AgentState::Idle,
            AgentState::Unknown,
            AgentState::Done,
            AgentState::Blocked,
            AgentState::Working,
        ];
        states.sort();
        assert_eq!(
            states,
            vec![
                AgentState::Blocked,
                AgentState::Done,
                AgentState::Working,
                AgentState::Idle,
                AgentState::Unknown,
            ]
        );
    }
}
