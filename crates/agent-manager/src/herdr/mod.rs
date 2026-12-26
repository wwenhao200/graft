// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

pub mod attach;
pub mod discovery;
pub mod rpc;
pub mod transport;

use crate::AgentLaunchSpec;
use crate::herdr::attach::HerdrAttachHandle;
use crate::herdr::discovery::{HcDiscovery, discover_hc, hc_install_command};
use crate::herdr::rpc::{
    build_terminal_kill_params, build_terminal_read_params, build_terminal_resize_params,
    build_terminal_run_params, build_terminal_send_params, parse_server_status,
    parse_terminal_info, parse_terminal_list,
};
use crate::herdr::transport::{RpcTransport, StdioBridgeTransport};
use crate::runtime::{
    AgentRuntime, AttachHandle, LocalProcessRuntime, RuntimeHealth, RuntimeKind, TerminalInfo,
};
use crate::state::AgentState;
use serde_json::{Value, json};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

/// Persistent agent & terminal runtime backed by an external `herdr-core` (`hc`) daemon.
pub struct HerdrCoreRuntime {
    binary_path: Option<PathBuf>,
    transport: Option<Arc<dyn RpcTransport>>,
    discovered_version: Option<String>,
}

impl HerdrCoreRuntime {
    /// Discover `hc` on the local machine and initialize the runtime.
    pub fn discover() -> Self {
        let info = discover_hc();
        Self::from_discovery(info)
    }

    pub fn from_discovery(info: HcDiscovery) -> Self {
        let transport: Option<Arc<dyn RpcTransport>> = info
            .binary_path
            .clone()
            .map(|p| Arc::new(StdioBridgeTransport::new(p)) as Arc<dyn RpcTransport>);
        Self {
            binary_path: info.binary_path,
            transport,
            discovered_version: info.version,
        }
    }

    /// Construct with a custom `RpcTransport` (used for testing or custom IPC transports).
    pub fn with_transport(
        transport: Arc<dyn RpcTransport>,
        binary_path: Option<PathBuf>,
    ) -> Self {
        Self {
            binary_path,
            transport: Some(transport),
            discovered_version: None,
        }
    }

    fn require_transport(&self) -> io::Result<&Arc<dyn RpcTransport>> {
        self.transport.as_ref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "herdr-core (`hc`) binary not found; install via: {}",
                    hc_install_command()
                ),
            )
        })
    }
}

impl AgentRuntime for HerdrCoreRuntime {
    fn kind(&self) -> RuntimeKind {
        RuntimeKind::HerdrCore
    }

    fn health(&self) -> RuntimeHealth {
        let Some(transport) = &self.transport else {
            return RuntimeHealth::BinaryMissing {
                kind: RuntimeKind::HerdrCore,
                install_hint: hc_install_command().to_string(),
            };
        };

        match transport.call("server.status", json!({})) {
            Ok(val) => {
                let status = parse_server_status(&val);
                let version = status.version.or_else(|| self.discovered_version.clone());
                if status.running {
                    RuntimeHealth::Available {
                        kind: RuntimeKind::HerdrCore,
                        version,
                        daemon_running: true,
                    }
                } else {
                    RuntimeHealth::DaemonStopped {
                        kind: RuntimeKind::HerdrCore,
                        version,
                    }
                }
            }
            Err(_) => RuntimeHealth::DaemonStopped {
                kind: RuntimeKind::HerdrCore,
                version: self.discovered_version.clone(),
            },
        }
    }

    fn list_terminals(&self) -> io::Result<Vec<TerminalInfo>> {
        let val = self.require_transport()?.call("terminal.list", json!({}))?;
        Ok(parse_terminal_list(&val))
    }

    fn launch(&self, spec: &AgentLaunchSpec) -> io::Result<TerminalInfo> {
        let params = build_terminal_run_params(spec);
        let val = self.require_transport()?.call("terminal.run", params)?;
        if let Some(info) = parse_terminal_info(&val) {
            return Ok(info);
        }
        let id = val
            .get("terminal")
            .or_else(|| val.get("id"))
            .and_then(Value::as_str)
            .unwrap_or(&spec.name)
            .to_string();
        Ok(TerminalInfo {
            id,
            name: spec.name.clone(),
            machine: "local".to_string(),
            cwd: spec.worktree_path.clone(),
            state: AgentState::Working,
            alive: true,
            command: Some(spec.program.clone()),
        })
    }

    fn read_snapshot(&self, id: &str, lines: usize) -> io::Result<String> {
        let params = build_terminal_read_params(id, lines);
        let val = self.require_transport()?.call("terminal.read", params)?;
        if let Some(text) = val
            .as_str()
            .or_else(|| val.get("output").and_then(Value::as_str))
            .or_else(|| val.get("text").and_then(Value::as_str))
        {
            return Ok(text.to_string());
        }
        if let Some(lines_arr) = val.get("lines").and_then(Value::as_array) {
            let joined: Vec<&str> = lines_arr.iter().filter_map(Value::as_str).collect();
            return Ok(joined.join("\n"));
        }
        Ok(String::new())
    }

    fn send_input(&self, id: &str, input: &str) -> io::Result<()> {
        let params = build_terminal_send_params(id, input);
        self.require_transport()?.call("terminal.send", params)?;
        Ok(())
    }

    fn resize(&self, id: &str, cols: u16, rows: u16) -> io::Result<()> {
        let params = build_terminal_resize_params(id, cols, rows);
        self.require_transport()?.call("terminal.resize", params)?;
        Ok(())
    }

    fn kill(&self, id: &str) -> io::Result<()> {
        let params = build_terminal_kill_params(id);
        self.require_transport()?.call("terminal.kill", params)?;
        Ok(())
    }

    fn attach(
        &self,
        id: &str,
        cols: u16,
        rows: u16,
        wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Box<dyn AttachHandle>> {
        let binary = self.binary_path.as_deref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "herdr-core (`hc`) binary not found; install via: {}",
                    hc_install_command()
                ),
            )
        })?;
        let handle = HerdrAttachHandle::connect(binary, id, cols, rows, wakeup)?;
        Ok(Box::new(handle))
    }
}

/// Select `HerdrCoreRuntime` when `hc` is installed on the machine, otherwise fall back
/// transparently to `LocalProcessRuntime`.
pub fn select_default_runtime() -> Box<dyn AgentRuntime> {
    let herdr = HerdrCoreRuntime::discover();
    if matches!(
        herdr.health(),
        RuntimeHealth::Available { .. } | RuntimeHealth::DaemonStopped { .. }
    ) {
        Box::new(herdr)
    } else {
        Box::new(LocalProcessRuntime::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::herdr::transport::MockRpcTransport;

    #[test]
    fn executes_core_openrpc_lifecycle_against_mock_transport() {
        let mock = Arc::new(MockRpcTransport::new(|method, _params| match method {
            "server.status" => Ok(json!({ "running": true, "version": "0.1.23" })),
            "terminal.run" => Ok(json!({
                "id": "t1",
                "name": "Claude Code",
                "cwd": "E:/code/rustpro/graft",
                "state": "working",
                "alive": true,
                "command": "claude"
            })),
            "terminal.list" => Ok(json!({
                "terminals": [{
                    "id": "t1",
                    "name": "Claude Code",
                    "cwd": "E:/code/rustpro/graft",
                    "state": "blocked",
                    "alive": true
                }]
            })),
            "terminal.read" => Ok(json!({ "lines": ["line 1", "line 2"] })),
            "terminal.send" | "terminal.resize" | "terminal.kill" => Ok(json!({ "ok": true })),
            other => Err(io::Error::other(format!("unexpected method: {other}"))),
        }));

        let runtime = HerdrCoreRuntime::with_transport(mock.clone(), None);
        assert_eq!(runtime.kind(), RuntimeKind::HerdrCore);
        assert_eq!(
            runtime.health(),
            RuntimeHealth::Available {
                kind: RuntimeKind::HerdrCore,
                version: Some("0.1.23".to_string()),
                daemon_running: true,
            }
        );

        let launched = runtime
            .launch(&AgentLaunchSpec {
                name: "Claude Code".into(),
                program: "claude".into(),
                args: vec![],
                worktree_path: PathBuf::from("E:/code/rustpro/graft"),
            })
            .expect("launch terminal");
        assert_eq!(launched.id, "t1");
        assert_eq!(launched.state, AgentState::Working);

        let listed = runtime.list_terminals().expect("list terminals");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].state, AgentState::Blocked);

        let snap = runtime.read_snapshot("t1", 50).expect("read snapshot");
        assert_eq!(snap, "line 1\nline 2");

        runtime.send_input("t1", "y").expect("send input");
        runtime.resize("t1", 120, 36).expect("resize");
        runtime.kill("t1").expect("kill");

        let called: Vec<String> = mock
            .recorded_calls()
            .into_iter()
            .map(|(m, _)| m)
            .collect();
        assert_eq!(
            called,
            vec![
                "server.status",
                "terminal.run",
                "terminal.list",
                "terminal.read",
                "terminal.send",
                "terminal.resize",
                "terminal.kill",
            ]
        );
    }

    #[test]
    fn reports_binary_missing_when_hc_is_absent() {
        let rt = HerdrCoreRuntime::from_discovery(HcDiscovery {
            binary_path: None,
            version: None,
            install_command: hc_install_command(),
        });
        assert!(matches!(rt.health(), RuntimeHealth::BinaryMissing { .. }));
    }
}
