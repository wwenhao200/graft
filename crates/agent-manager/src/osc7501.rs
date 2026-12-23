// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::state::AgentState;

/// Extract the latest OSC 7501 agent status sequence from a PTY output chunk.
/// Format: `ESC ] 7501 ; <state> (BEL | ESC \\)`
pub fn extract_latest_state(input: &str) -> Option<AgentState> {
    let mut latest = None;
    let mut rest = input;
    const PREFIX: &str = "\x1b]7501;";

    while let Some(pos) = rest.find(PREFIX) {
        let after = &rest[pos + PREFIX.len()..];
        let end = after.find('\x07').or_else(|| after.find("\x1b\\"));
        let Some(end_idx) = end else { break };
        let payload = &after[..end_idx];
        let state_token = payload.split(';').next().unwrap_or(payload);
        if let Some(parsed) = AgentState::from_protocol_str(state_token) {
            latest = Some(parsed);
        }
        rest = &after[end_idx + 1..];
    }

    latest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_osc7501_sequences_and_keeps_latest() {
        let raw = "hello \x1b]7501;working\x07 mid \x1b]7501;done;ok\x1b\\ tail";
        assert_eq!(extract_latest_state(raw), Some(AgentState::Done));
    }
}
