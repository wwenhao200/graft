// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod osc7501;
pub mod ring_buffer;
pub mod state;

use crate::ring_buffer::LogRingBuffer;
use crate::state::AgentState;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentLaunchSpec {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub worktree_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ManagedAgent {
    pub id: String,
    pub spec: AgentLaunchSpec,
    pub state: AgentState,
    pub logs: LogRingBuffer,
}

impl ManagedAgent {
    pub fn new(id: impl Into<String>, spec: AgentLaunchSpec) -> Self {
        Self {
            id: id.into(),
            spec,
            state: AgentState::Unknown,
            logs: LogRingBuffer::new(500),
        }
    }

    /// Ingest raw PTY chunk: parse OSC 7501 status updates, strip ANSI, and append to ring buffer.
    pub fn ingest_pty_output(&mut self, chunk: &str) {
        if let Some(next_state) = osc7501::extract_latest_state(chunk) {
            self.state = next_state;
        }
        self.logs.push_chunk(chunk);
    }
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
        assert_eq!(
            agent.logs.snapshot(),
            vec!["Running tests", "Need approval"]
        );
    }
}
