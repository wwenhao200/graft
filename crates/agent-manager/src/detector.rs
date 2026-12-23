// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::osc7501;
use crate::ring_buffer::strip_ansi;
use crate::state::AgentState;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DetectionTier {
    Osc7501,
    Hook,
    Heuristic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookEvent {
    SessionStart,
    Working,
    ApprovalNeeded,
    Completed,
    Stopped,
}

impl HookEvent {
    pub fn to_agent_state(self) -> AgentState {
        match self {
            Self::SessionStart | Self::Stopped => AgentState::Idle,
            Self::Working => AgentState::Working,
            Self::ApprovalNeeded => AgentState::Blocked,
            Self::Completed => AgentState::Done,
        }
    }
}

/// 3-tier status detector: OSC 7501 -> Hook event -> Heuristic text fallback.
pub fn detect_state(chunk: &str, hook: Option<HookEvent>) -> Option<(AgentState, DetectionTier)> {
    if let Some(state) = osc7501::extract_latest_state(chunk) {
        return Some((state, DetectionTier::Osc7501));
    }

    if let Some(event) = hook {
        return Some((event.to_agent_state(), DetectionTier::Hook));
    }

    let lower = strip_ansi(chunk).to_ascii_lowercase();
    if lower.contains("[y/n]")
        || lower.contains("approve?")
        || lower.contains("allow once")
        || lower.contains("waiting for approval")
        || lower.contains("permission required")
    {
        return Some((AgentState::Blocked, DetectionTier::Heuristic));
    }
    if lower.contains("task completed")
        || lower.contains("all checks passed")
        || lower.contains("finished successfully")
    {
        return Some((AgentState::Done, DetectionTier::Heuristic));
    }
    if lower.contains("running tool") || lower.contains("thinking...") {
        return Some((AgentState::Working, DetectionTier::Heuristic));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prioritizes_osc7501_over_hook_and_heuristic() {
        let chunk = "\x1b]7501;done\x07 waiting for approval [y/N]";
        assert_eq!(
            detect_state(chunk, Some(HookEvent::Working)),
            Some((AgentState::Done, DetectionTier::Osc7501))
        );
    }

    #[test]
    fn uses_hook_when_no_osc7501_present() {
        assert_eq!(
            detect_state("ordinary output", Some(HookEvent::ApprovalNeeded)),
            Some((AgentState::Blocked, DetectionTier::Hook))
        );
    }

    #[test]
    fn falls_back_to_heuristic_prompts() {
        assert_eq!(
            detect_state("Apply patch? [y/N]", None),
            Some((AgentState::Blocked, DetectionTier::Heuristic))
        );
        assert_eq!(
            detect_state("Task completed in 12s", None),
            Some((AgentState::Done, DetectionTier::Heuristic))
        );
    }
}
