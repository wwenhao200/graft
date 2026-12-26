// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::herdr::rpc::{
    FRAME_CLOSE, FRAME_CREDIT, FRAME_DATA, FRAME_RESIZE, FRAME_SIZE_CONTROL, HELLO_FRAMED_LINE,
    RpcRequest, RpcWireMessage, build_terminal_attach_params, encode_frame, parse_wire_message,
    read_frame,
};
use crate::osc7501::extract_latest_state;
use crate::runtime::{AttachHandle, TerminalAttachChunk};
use crate::state::AgentState;
use serde_json::Value;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

const INITIAL_STREAM_CREDIT: u32 = 1024 * 1024;

/// Live bidirectional `terminal.attach` session connected to a `herdr-core` PTY
/// using the official framed binary protocol from `herdrdev/herdr-app`.
///
/// Streams raw VT/ANSI output bytes, `SIZE_CONTROL` resize frames, and `CLOSE` events on a
/// background reader thread while refilling flow-control `CREDIT` frames and invoking `wakeup`
/// immediately on every chunk (zero idle UI polling).
pub struct HerdrAttachHandle {
    channel: u32,
    child: Child,
    writer_tx: Option<Sender<Vec<u8>>>,
    rx: Receiver<TerminalAttachChunk>,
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
        let mut reader = BufReader::new(stdout);

        // 1. Framed hello handshake.
        stdin.write_all(HELLO_FRAMED_LINE.as_bytes())?;
        stdin.flush()?;
        let mut hello_line = String::new();
        if reader.read_line(&mut hello_line)? == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "hc connect closed stdout before hello reply",
            ));
        }
        let hello_val: Value = serde_json::from_str(hello_line.trim())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if let Some(err) = hello_val.get("error") {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(format!("herdr-core refused hello: {err}")));
        }

        // 2. Call `terminal.attach` on channel 0 to allocate the binary stream channel.
        let attach_req = RpcRequest::new(
            1,
            "terminal.attach",
            build_terminal_attach_params(&terminal_id, cols, rows),
        );
        let req_bytes = serde_json::to_vec(&attach_req)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        stdin.write_all(&encode_frame(0, FRAME_DATA, &req_bytes))?;
        stdin.flush()?;

        let mut early_frames: Vec<(u32, u8, Vec<u8>)> = Vec::new();
        let channel = loop {
            let Some((ch, kind, payload)) = read_frame(&mut reader)? else {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "hc connect closed stdout before terminal.attach reply",
                ));
            };
            if ch != 0 {
                early_frames.push((ch, kind, payload));
                continue;
            }
            if kind != FRAME_DATA {
                continue;
            }
            let text = String::from_utf8_lossy(&payload);
            if let Ok(RpcWireMessage::Response(resp)) = parse_wire_message(text.trim())
                && resp.id == 1
            {
                if let Some(err) = resp.error {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::other(format!(
                        "terminal.attach RPC error {}: {}",
                        err.code, err.message
                    )));
                }
                let result = resp.result.unwrap_or(Value::Null);
                let Some(ch) = result.get("channel").and_then(Value::as_u64) else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::other("terminal.attach reply missing channel"));
                };
                break ch as u32;
            }
        };

        // 3. Dedicated writer thread so UI input/resize/credit never block on pipe backpressure.
        let (writer_tx, writer_rx) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            while let Ok(frame) = writer_rx.recv() {
                if stdin.write_all(&frame).is_err() || stdin.flush().is_err() {
                    break;
                }
            }
        });

        // Grant initial stream flow-control credit immediately.
        let _ = writer_tx.send(encode_frame(
            channel,
            FRAME_CREDIT,
            &INITIAL_STREAM_CREDIT.to_le_bytes(),
        ));

        // 4. Background framed reader thread.
        let (tx, rx) = mpsc::channel();
        let credit_tx = writer_tx.clone();
        thread::spawn(move || {
            let handle_frame = |ch: u32, kind: u8, payload: Vec<u8>| -> bool {
                if ch != channel {
                    return true;
                }
                if kind == FRAME_DATA && !payload.is_empty() {
                    let credit = payload.len().min(u32::MAX as usize) as u32;
                    let _ =
                        credit_tx.send(encode_frame(channel, FRAME_CREDIT, &credit.to_le_bytes()));
                    let text = String::from_utf8_lossy(&payload);
                    if let Some(state) = extract_latest_state(&text) {
                        let _ = tx.send(TerminalAttachChunk::StateChanged(state));
                    }
                }
                if let Some(chunk) = decode_framed_channel_event(kind, payload) {
                    let is_closed = matches!(chunk, TerminalAttachChunk::Closed(_));
                    if tx.send(chunk).is_err() {
                        return false;
                    }
                    if let Some(cb) = &wakeup {
                        cb();
                    }
                    if is_closed {
                        return false;
                    }
                }
                true
            };

            for (ch, kind, payload) in early_frames {
                if !handle_frame(ch, kind, payload) {
                    return;
                }
            }

            loop {
                match read_frame(&mut reader) {
                    Ok(Some((ch, kind, payload))) => {
                        if !handle_frame(ch, kind, payload) {
                            break;
                        }
                    }
                    Ok(None) | Err(_) => {
                        let _ = tx.send(TerminalAttachChunk::Closed(None));
                        if let Some(cb) = &wakeup {
                            cb();
                        }
                        break;
                    }
                }
            }
        });

        Ok(Self {
            channel,
            child,
            writer_tx: Some(writer_tx),
            rx,
        })
    }

    fn send_frame(&self, kind: u8, payload: &[u8]) -> io::Result<()> {
        if let Some(tx) = self.writer_tx.as_ref() {
            tx.send(encode_frame(self.channel, kind, payload))
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "hc writer closed"))?;
        }
        Ok(())
    }
}

impl AttachHandle for HerdrAttachHandle {
    fn write_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.send_frame(FRAME_DATA, bytes)
    }

    fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
        let mut payload = [0u8; 4];
        payload[0..2].copy_from_slice(&cols.to_le_bytes());
        payload[2..4].copy_from_slice(&rows.to_le_bytes());
        self.send_frame(FRAME_RESIZE, &payload)
    }

    fn poll_chunks(&mut self) -> Vec<TerminalAttachChunk> {
        let mut out = Vec::new();
        while let Ok(chunk) = self.rx.try_recv() {
            out.push(chunk);
        }
        out
    }

    fn detach(&mut self) -> io::Result<()> {
        // Send CLOSE on our attach channel so the remote `herdr-core` terminal stays alive.
        let _ = self.send_frame(FRAME_CLOSE, &[]);
        self.writer_tx.take();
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

/// Decode a binary channel frame from an attached `herdr-core` terminal stream.
pub fn decode_framed_channel_event(kind: u8, payload: Vec<u8>) -> Option<TerminalAttachChunk> {
    match kind {
        FRAME_DATA if !payload.is_empty() => Some(TerminalAttachChunk::Output(payload)),
        FRAME_SIZE_CONTROL if payload.len() >= 4 => {
            let cols = u16::from_le_bytes([payload[0], payload[1]]);
            let rows = u16::from_le_bytes([payload[2], payload[3]]);
            Some(TerminalAttachChunk::Resized { cols, rows })
        }
        FRAME_CLOSE => {
            let code = serde_json::from_slice::<Value>(&payload)
                .ok()
                .and_then(|v| v.get("exit_code").and_then(Value::as_i64))
                .map(|c| c as i32);
            Some(TerminalAttachChunk::Closed(code))
        }
        _ => None,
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

        assert_eq!(
            decode_framed_channel_event(FRAME_DATA, b"\x1b[?25lhi".to_vec()),
            Some(TerminalAttachChunk::Output(b"\x1b[?25lhi".to_vec()))
        );
        assert_eq!(
            decode_framed_channel_event(FRAME_SIZE_CONTROL, vec![120, 0, 40, 0, 1]),
            Some(TerminalAttachChunk::Resized {
                cols: 120,
                rows: 40
            })
        );
        assert_eq!(
            decode_framed_channel_event(FRAME_CLOSE, br#"{"exit_code":0}"#.to_vec()),
            Some(TerminalAttachChunk::Closed(Some(0)))
        );
    }
}
