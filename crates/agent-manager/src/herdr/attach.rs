// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::herdr::rpc::{
    RpcRequest, RpcWireMessage, build_terminal_attach_params, build_terminal_resize_params,
    parse_wire_message,
};
use crate::runtime::{AttachHandle, TerminalAttachChunk};
use crate::state::AgentState;
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

/// Live bidirectional `terminal.attach` session connected to a `herdr-core` PTY.
///
/// Streams raw VT/ANSI output bytes and `RESIZE` notifications on a background thread and invokes
/// `wakeup` immediately on every chunk (zero idle UI polling).
pub struct HerdrAttachHandle {
    terminal_id: String,
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<TerminalAttachChunk>,
    next_id: AtomicU64,
}

impl HerdrAttachHandle {
    pub fn connect(
        binary_path: &Path,
        terminal_id: impl Into<String>,
        cols: u16,
        rows: u16,
        wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        let terminal_id = terminal_id.into();
        let mut cmd = Command::new(binary_path);
        cmd.arg("connect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn()?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("hc attach stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("hc attach stdout unavailable"))?;

        let attach_req = RpcRequest::new(
            1,
            "terminal.attach",
            build_terminal_attach_params(&terminal_id, cols, rows),
        );
        stdin.write_all(attach_req.to_ndjson_line()?.as_bytes())?;
        stdin.flush()?;

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => {
                        let _ = tx.send(TerminalAttachChunk::Closed(None));
                        if let Some(cb) = &wakeup {
                            cb();
                        }
                        break;
                    }
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Some(chunk) = decode_attach_frame(trimmed) {
                            if tx.send(chunk).is_err() {
                                break;
                            }
                            if let Some(cb) = &wakeup {
                                cb();
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            terminal_id,
            child,
            stdin: Some(stdin),
            rx,
            next_id: AtomicU64::new(2),
        })
    }

    fn send_rpc(&mut self, method: &str, params: Value) -> io::Result<()> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = RpcRequest::new(id, method, params);
        let line = req.to_ndjson_line()?;
        if let Some(stdin) = self.stdin.as_mut() {
            stdin.write_all(line.as_bytes())?;
            stdin.flush()?;
        }
        Ok(())
    }
}

impl AttachHandle for HerdrAttachHandle {
    fn write_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        let text = String::from_utf8_lossy(bytes);
        self.send_rpc(
            "terminal.input",
            json!({
                "terminal": self.terminal_id,
                "data": text,
            }),
        )
    }

    fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
        let params = build_terminal_resize_params(&self.terminal_id, cols, rows);
        self.send_rpc("terminal.resize", params)
    }

    fn poll_chunks(&mut self) -> Vec<TerminalAttachChunk> {
        let mut out = Vec::new();
        while let Ok(chunk) = self.rx.try_recv() {
            out.push(chunk);
        }
        out
    }

    fn detach(&mut self) -> io::Result<()> {
        // Closing the `hc connect` bridge detaches without killing the remote `hc` PTY.
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        Ok(())
    }
}

impl Drop for HerdrAttachHandle {
    fn drop(&mut self) {
        let _ = self.detach();
    }
}

/// Decode a single JSON-RPC notification or response frame from an attached stream.
pub fn decode_attach_frame(line: &str) -> Option<TerminalAttachChunk> {
    let msg = parse_wire_message(line).ok()?;
    let params = match msg {
        RpcWireMessage::Notification(n) => n.params,
        RpcWireMessage::Response(r) => r.result?,
    };

    if let Some(data) = params
        .get("data")
        .or_else(|| params.get("output"))
        .or_else(|| params.get("screen"))
        .and_then(Value::as_str)
    {
        return Some(TerminalAttachChunk::Output(data.as_bytes().to_vec()));
    }

    if let (Some(cols), Some(rows)) = (
        params.get("cols").and_then(Value::as_u64),
        params.get("rows").and_then(Value::as_u64),
    ) {
        return Some(TerminalAttachChunk::Resized {
            cols: cols.min(u16::MAX as u64) as u16,
            rows: rows.min(u16::MAX as u64) as u16,
        });
    }

    if let Some(state_str) = params.get("state").and_then(Value::as_str)
        && let Some(state) = AgentState::from_protocol_str(state_str)
    {
        return Some(TerminalAttachChunk::StateChanged(state));
    }

    if params.get("exited").and_then(Value::as_bool) == Some(true) {
        let code = params
            .get("exit_code")
            .and_then(Value::as_i64)
            .map(|c| c as i32);
        return Some(TerminalAttachChunk::Closed(code));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_output_resize_and_state_frames() {
        let out = decode_attach_frame(
            r#"{"jsonrpc":"2.0","method":"terminal.output","params":{"data":"\u001b[32mhi\u001b[0m"}}"#,
        );
        assert_eq!(
            out,
            Some(TerminalAttachChunk::Output(b"\x1b[32mhi\x1b[0m".to_vec()))
        );

        let resized = decode_attach_frame(
            r#"{"jsonrpc":"2.0","method":"terminal.resize","params":{"cols":120,"rows":40}}"#,
        );
        assert_eq!(
            resized,
            Some(TerminalAttachChunk::Resized {
                cols: 120,
                rows: 40
            })
        );

        let state = decode_attach_frame(
            r#"{"jsonrpc":"2.0","method":"terminal.state","params":{"state":"blocked"}}"#,
        );
        assert_eq!(
            state,
            Some(TerminalAttachChunk::StateChanged(AgentState::Blocked))
        );
    }
}
