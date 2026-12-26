// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::runner::{AgentProcessEvent, AgentProcessHandle};
use crate::state::AgentState;
use crate::{AgentLaunchSpec, ManagedAgent};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Identifies which runtime backend is hosting agent and terminal sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeKind {
    HerdrCore,
    LocalProcess,
}

/// Health and availability snapshot of the active runtime backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeHealth {
    Available {
        kind: RuntimeKind,
        version: Option<String>,
        daemon_running: bool,
    },
    BinaryMissing {
        kind: RuntimeKind,
        install_hint: String,
    },
    DaemonStopped {
        kind: RuntimeKind,
        version: Option<String>,
    },
}

/// Summary metadata for a live terminal or coding-agent session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInfo {
    /// Local or machine-qualified terminal identifier (e.g. `t1` or `wsl/t3`).
    pub id: String,
    /// Human-readable display name or tab title.
    pub name: String,
    /// Machine host identifier (`local` for this machine, or remote machine name).
    pub machine: String,
    /// Working directory bound to this terminal (typically a Git Worktree path).
    pub cwd: PathBuf,
    /// Current OSC 7501 / inferred agent lifecycle state.
    pub state: AgentState,
    /// Whether the underlying PTY / process is currently alive.
    pub alive: bool,
    /// Optional command or executable name running inside the terminal.
    pub command: Option<String>,
}

/// Live events emitted from an attached interactive terminal stream (`terminal.attach`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalAttachChunk {
    /// Raw VT/ANSI output bytes to feed into a terminal emulator (e.g. `alacritty_terminal`).
    Output(Vec<u8>),
    /// The remote/daemon terminal resized to `(cols, rows)`.
    Resized { cols: u16, rows: u16 },
    /// Lifecycle state transition (e.g. OSC 7501 `blocked` / `working` / `done`).
    StateChanged(AgentState),
    /// The attached terminal exited or detached.
    Closed(Option<i32>),
}

/// Global runtime events emitted across all managed terminals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRuntimeEvent {
    Snapshot(Vec<TerminalInfo>),
    TerminalUpdated(TerminalInfo),
    TerminalRemoved(String),
    /// Event stream overflowed; caller must re-fetch full state via `list_terminals()`.
    EventsLost,
}

/// Bidirectional handle to an interactively attached terminal session.
pub trait AttachHandle: Send {
    /// Write raw VT/UTF-8 bytes directly to the attached PTY stdin.
    fn write_raw(&mut self, bytes: &[u8]) -> io::Result<()>;

    /// Notify the backend that the attached GPUI terminal viewport resized.
    fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()>;

    /// Drain all pending chunks without blocking the UI thread.
    fn poll_chunks(&mut self) -> Vec<TerminalAttachChunk>;

    /// Detach cleanly without killing the underlying `herdr-core` terminal.
    fn detach(&mut self) -> io::Result<()>;
}

/// Unified headless backend trait implemented by `HerdrCoreRuntime` and `LocalProcessRuntime`.
pub trait AgentRuntime: Send + Sync {
    fn kind(&self) -> RuntimeKind;
    fn health(&self) -> RuntimeHealth;
    fn list_terminals(&self) -> io::Result<Vec<TerminalInfo>>;
    fn launch(&self, spec: &AgentLaunchSpec) -> io::Result<TerminalInfo>;
    fn read_snapshot(&self, id: &str, lines: usize) -> io::Result<String>;
    fn send_input(&self, id: &str, input: &str) -> io::Result<()>;
    fn resize(&self, id: &str, cols: u16, rows: u16) -> io::Result<()>;
    fn kill(&self, id: &str) -> io::Result<()>;
    fn attach(
        &self,
        id: &str,
        cols: u16,
        rows: u16,
        wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Box<dyn AttachHandle>>;
}

/// Fallback runtime backed by Graft's existing piped `AgentProcessHandle` (`runner.rs`).
pub struct LocalProcessRuntime {
    sessions: Mutex<HashMap<String, LocalSession>>,
    next_id: Mutex<u64>,
}

struct LocalSession {
    info: TerminalInfo,
    agent: ManagedAgent,
    handle: AgentProcessHandle,
}

impl Default for LocalProcessRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalProcessRuntime {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            next_id: Mutex::new(1),
        }
    }

    fn poll_session_locked(session: &mut LocalSession) {
        for ev in session.handle.poll_events() {
            match ev {
                AgentProcessEvent::Output(line) => {
                    session.agent.ingest_pty_output(&line);
                    session.info.state = session.agent.state;
                }
                AgentProcessEvent::Exited(_) => {
                    session.info.alive = false;
                    if session.info.state == AgentState::Working {
                        session.info.state = AgentState::Done;
                    }
                }
            }
        }
    }
}

impl AgentRuntime for LocalProcessRuntime {
    fn kind(&self) -> RuntimeKind {
        RuntimeKind::LocalProcess
    }

    fn health(&self) -> RuntimeHealth {
        RuntimeHealth::Available {
            kind: RuntimeKind::LocalProcess,
            version: Some(env!("CARGO_PKG_VERSION").to_string()),
            daemon_running: true,
        }
    }

    fn list_terminals(&self) -> io::Result<Vec<TerminalInfo>> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| io::Error::other("local runtime lock poisoned"))?;
        let mut out = Vec::with_capacity(guard.len());
        for session in guard.values_mut() {
            Self::poll_session_locked(session);
            out.push(session.info.clone());
        }
        out.sort_by(|a, b| a.state.cmp(&b.state).then_with(|| a.id.cmp(&b.id)));
        Ok(out)
    }

    fn launch(&self, spec: &AgentLaunchSpec) -> io::Result<TerminalInfo> {
        let handle = AgentProcessHandle::spawn(spec)?;
        let id = {
            let mut seq = self
                .next_id
                .lock()
                .map_err(|_| io::Error::other("local runtime id lock poisoned"))?;
            let id = format!("local-{}", *seq);
            *seq += 1;
            id
        };
        let info = TerminalInfo {
            id: id.clone(),
            name: spec.name.clone(),
            machine: "local".to_string(),
            cwd: spec.worktree_path.clone(),
            state: AgentState::Working,
            alive: true,
            command: Some(spec.program.clone()),
        };
        let mut agent = ManagedAgent::new(id.clone(), spec.clone());
        agent.state = AgentState::Working;

        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| io::Error::other("local runtime lock poisoned"))?;
        guard.insert(
            id,
            LocalSession {
                info: info.clone(),
                agent,
                handle,
            },
        );
        Ok(info)
    }

    fn read_snapshot(&self, id: &str, lines: usize) -> io::Result<String> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| io::Error::other("local runtime lock poisoned"))?;
        let session = guard
            .get_mut(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("unknown id: {id}")))?;
        Self::poll_session_locked(session);
        let snap = session.agent.logs.snapshot();
        let start = snap.len().saturating_sub(lines);
        Ok(snap[start..].join("\n"))
    }

    fn send_input(&self, id: &str, input: &str) -> io::Result<()> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| io::Error::other("local runtime lock poisoned"))?;
        let session = guard
            .get_mut(id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("unknown id: {id}")))?;
        session.handle.send_input(input)
    }

    fn resize(&self, _id: &str, _cols: u16, _rows: u16) -> io::Result<()> {
        // Piped fallback processes do not have a PTY size; no-op cleanly.
        Ok(())
    }

    fn kill(&self, id: &str) -> io::Result<()> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| io::Error::other("local runtime lock poisoned"))?;
        if let Some(mut session) = guard.remove(id) {
            session.handle.stop()?;
        }
        Ok(())
    }

    fn attach(
        &self,
        id: &str,
        _cols: u16,
        _rows: u16,
        _wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Box<dyn AttachHandle>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "interactive PTY attach for `{id}` requires herdr-core (`hc`); LocalProcessRuntime only supports piped output"
            ),
        ))
    }
}
