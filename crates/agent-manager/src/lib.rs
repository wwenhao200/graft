// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod detector;
pub mod herdr;
pub mod osc7501;
pub mod presets;
pub mod pty;
pub mod ring_buffer;
pub mod runner;
pub mod runtime;
pub mod state;

use crate::detector::{DetectionTier, HookEvent, detect_state};
use crate::ring_buffer::LogRingBuffer;
use crate::state::AgentState;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentLaunchSpec {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub worktree_path: PathBuf,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgentSummaryCounts {
    pub total: usize,
    pub blocked: usize,
    pub done: usize,
    pub working: usize,
}

#[derive(Debug, Clone)]
pub struct ManagedAgent {
    pub id: String,
    pub spec: AgentLaunchSpec,
    pub state: AgentState,
    pub last_detection_tier: Option<DetectionTier>,
    pub logs: LogRingBuffer,
}

impl ManagedAgent {
    pub fn new(id: impl Into<String>, spec: AgentLaunchSpec) -> Self {
        Self {
            id: id.into(),
            spec,
            state: AgentState::Unknown,
            last_detection_tier: None,
            logs: LogRingBuffer::new(2000),
        }
    }

    /// Ingest raw PTY chunk: run 3-tier status detection, strip ANSI, and append to ring buffer.
    pub fn ingest_pty_output(&mut self, chunk: &str) {
        if let Some((next_state, tier)) = detect_state(chunk, None) {
            self.state = next_state;
            self.last_detection_tier = Some(tier);
        }
        self.logs.push_chunk(chunk);
    }

    /// Apply an explicit lifecycle hook event (Tier 2).
    pub fn apply_hook_event(&mut self, event: HookEvent) {
        self.state = event.to_agent_state();
        self.last_detection_tier = Some(DetectionTier::Hook);
    }

    /// Format a prompt or approval reply for PTY stdin injection.
    pub fn format_injection_payload(input: &str) -> String {
        let trimmed = input.trim_end_matches(['\r', '\n']);
        format!("{trimmed}\n")
    }
}

pub fn summarize_agents(agents: &[ManagedAgent]) -> AgentSummaryCounts {
    let mut counts = AgentSummaryCounts {
        total: agents.len(),
        ..AgentSummaryCounts::default()
    };
    for agent in agents {
        match agent.state {
            AgentState::Blocked => counts.blocked += 1,
            AgentState::Done => counts.done += 1,
            AgentState::Working => counts.working += 1,
            AgentState::Idle | AgentState::Unknown => {}
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ingests_osc7501_and_cleans_logs() {
        let mut agent = ManagedAgent::new(
            "a1",
            AgentLaunchSpec {
                name: "Claude".into(),
                program: "claude".into(),
                args: vec![],
                worktree_path: PathBuf::from("E:/code/graft"),
            },
        );
        agent.ingest_pty_output(
            "\x1b[32mRunning tests\x1b[0m\n\x1b]7501;blocked\x07Need approval\n",
        );
        assert_eq!(agent.state, AgentState::Blocked);
        assert_eq!(agent.last_detection_tier, Some(DetectionTier::Osc7501));
        assert_eq!(
            agent.logs.snapshot(),
            vec!["Running tests", "Need approval"]
        );

        let counts = summarize_agents(&[agent]);
        assert_eq!(counts.blocked, 1);
        assert_eq!(counts.total, 1);
        assert_eq!(ManagedAgent::format_injection_payload("yes"), "yes\n");
    }
}
