// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::AgentLaunchSpec;
use crate::runtime::{AgentRuntimeEvent, TerminalInfo};
use crate::state::AgentState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;
use std::path::PathBuf;

pub const JSONRPC_VERSION: &str = "2.0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcRequest {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
}

impl RpcRequest {
    pub fn new(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            method: method.into(),
            params,
        }
    }

    pub fn to_ndjson_line(&self) -> io::Result<String> {
        let mut line = serde_json::to_string(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        Ok(line)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RpcWireMessage {
    Response(RpcResponse),
    Notification(RpcNotification),
}

/// Parse a single newline-delimited JSON-RPC 2.0 frame into either a response or notification.
pub fn parse_wire_message(line: &str) -> io::Result<RpcWireMessage> {
    let val: Value =
        serde_json::from_str(line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if val.get("id").is_some() && !val.get("id").is_some_and(Value::is_null) {
        let resp: RpcResponse = serde_json::from_value(val)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(RpcWireMessage::Response(resp))
    } else if val.get("method").is_some() {
        let note: RpcNotification = serde_json::from_value(val)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(RpcWireMessage::Notification(note))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "JSON-RPC frame missing both `id` and `method`",
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatus {
    pub running: bool,
    pub version: Option<String>,
}

pub fn parse_server_status(value: &Value) -> ServerStatus {
    let running = value
        .get("running")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    ServerStatus { running, version }
}

pub fn parse_terminal_info(value: &Value) -> Option<TerminalInfo> {
    let id = value
        .get("id")
        .or_else(|| value.get("address"))
        .or_else(|| value.get("name"))
        .and_then(Value::as_str)?
        .to_string();
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_string();
    let machine = value
        .get("machine")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            id.split_once('/')
                .map(|(m, _)| m.to_string())
                .unwrap_or_else(|| "local".to_string())
        });
    let cwd = value
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_default();
    let state = value
        .get("state")
        .or_else(|| value.get("status"))
        .and_then(Value::as_str)
        .and_then(AgentState::from_protocol_str)
        .unwrap_or(AgentState::Idle);
    let alive = value
        .get("alive")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let command = value
        .get("command")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    Some(TerminalInfo {
        id,
        name,
        machine,
        cwd,
        state,
        alive,
        command,
    })
}

pub fn parse_terminal_list(value: &Value) -> Vec<TerminalInfo> {
    let arr = value
        .as_array()
        .or_else(|| value.get("terminals").and_then(Value::as_array));
    let Some(items) = arr else {
        return Vec::new();
    };
    let mut out: Vec<TerminalInfo> = items.iter().filter_map(parse_terminal_info).collect();
    out.sort_by(|a, b| a.state.cmp(&b.state).then_with(|| a.id.cmp(&b.id)));
    out
}

pub fn parse_runtime_event(note: &RpcNotification) -> Option<AgentRuntimeEvent> {
    let method = note.method.as_str();
    let kind = note
        .params
        .get("type")
        .or_else(|| note.params.get("event"))
        .and_then(Value::as_str)
        .unwrap_or(method);

    match kind {
        "events_lost" => Some(AgentRuntimeEvent::EventsLost),
        "terminal.removed" | "terminal.exited" | "removed" => {
            let id = note
                .params
                .get("id")
                .or_else(|| note.params.get("terminal"))
                .and_then(Value::as_str)?
                .to_string();
            Some(AgentRuntimeEvent::TerminalRemoved(id))
        }
        "terminal.updated" | "terminal.created" | "terminal.state" | "updated" => {
            let target = note.params.get("terminal").unwrap_or(&note.params);
            parse_terminal_info(target).map(AgentRuntimeEvent::TerminalUpdated)
        }
        "snapshot" => Some(AgentRuntimeEvent::Snapshot(parse_terminal_list(&note.params))),
        _ => None,
    }
}

pub fn build_terminal_run_params(spec: &AgentLaunchSpec) -> Value {
    let mut argv = Vec::with_capacity(1 + spec.args.len());
    argv.push(spec.program.clone());
    argv.extend(spec.args.iter().cloned());

    json!({
        "name": spec.name,
        "cwd": spec.worktree_path.to_string_lossy(),
        "command": argv,
        "bg": true,
    })
}

pub fn build_terminal_read_params(id: &str, lines: usize) -> Value {
    json!({
        "terminal": id,
        "lines": lines,
    })
}

pub fn build_terminal_send_params(id: &str, input: &str) -> Value {
    json!({
        "terminal": id,
        "text": input,
    })
}

pub fn build_terminal_resize_params(id: &str, cols: u16, rows: u16) -> Value {
    json!({
        "terminal": id,
        "cols": cols,
        "rows": rows,
    })
}

pub fn build_terminal_kill_params(id: &str) -> Value {
    json!({
        "terminal": id,
    })
}

pub fn build_terminal_attach_params(id: &str, cols: u16, rows: u16) -> Value {
    json!({
        "terminal": id,
        "cols": cols,
        "rows": rows,
        "observe": false,
        "resize_notifications": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_ndjson_request_and_parses_response_and_notification() {
        let req = RpcRequest::new(7, "terminal.list", json!({}));
        let line = req.to_ndjson_line().expect("serialize request");
        assert!(line.ends_with('\n'));
        assert!(line.contains("\"method\":\"terminal.list\""));

        let resp_msg =
            parse_wire_message(r#"{"jsonrpc":"2.0","id":7,"result":{"terminals":[]}}"#)
                .expect("parse response");
        assert!(matches!(resp_msg, RpcWireMessage::Response(r) if r.id == 7));

        let note_msg =
            parse_wire_message(r#"{"jsonrpc":"2.0","method":"events","params":{"type":"events_lost"}}"#)
                .expect("parse notification");
        match note_msg {
            RpcWireMessage::Notification(n) => {
                assert_eq!(parse_runtime_event(&n), Some(AgentRuntimeEvent::EventsLost));
            }
            _ => panic!("expected notification"),
        }
    }

    #[test]
    fn parses_terminal_list_sorted_by_urgency() {
        let payload = json!({
            "terminals": [
                { "id": "t2", "name": "pwsh", "cwd": "E:/code/graft", "state": "idle", "alive": true },
                { "id": "wsl/t3", "name": "Codex", "cwd": "/home/dev/graft", "state": "working", "alive": true },
                { "id": "t1", "name": "Claude Code", "cwd": "E:/code/graft", "state": "blocked", "alive": true }
            ]
        });
        let list = parse_terminal_list(&payload);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, "t1");
        assert_eq!(list[0].state, AgentState::Blocked);
        assert_eq!(list[1].id, "wsl/t3");
        assert_eq!(list[1].machine, "wsl");
        assert_eq!(list[2].id, "t2");
    }
}
