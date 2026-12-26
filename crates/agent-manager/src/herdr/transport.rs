// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::herdr::rpc::{
    FRAME_DATA, HELLO_FRAMED_LINE, RpcRequest, RpcWireMessage, encode_frame, parse_wire_message,
    read_frame,
};
use serde_json::Value;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Abstraction over a JSON-RPC 2.0 transport connected to `herdr-core`.
pub trait RpcTransport: Send + Sync {
    fn call(&self, method: &str, params: Value) -> io::Result<Value>;
}

struct BridgeProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for BridgeProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Cross-platform transport that talks newline-delimited JSON-RPC 2.0 over `hc connect` stdio.
///
/// Works identically on Windows 11 (bridging the local Named Pipe), macOS (bridging the Unix
/// Domain Socket), and remote hosts without platform-specific unsafe FFI.
pub struct StdioBridgeTransport {
    binary_path: PathBuf,
    conn: Mutex<Option<BridgeProcess>>,
    next_id: AtomicU64,
}

impl StdioBridgeTransport {
    pub fn new(binary_path: PathBuf) -> Self {
        Self {
            binary_path,
            conn: Mutex::new(None),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn binary_path(&self) -> &PathBuf {
        &self.binary_path
    }

    fn spawn_bridge(&self) -> io::Result<BridgeProcess> {
        let mut cmd = Command::new(&self.binary_path);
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
            .ok_or_else(|| io::Error::other("hc connect stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("hc connect stdout unavailable"))?;
        let mut stdout = BufReader::new(stdout);

        // Perform the official `herdr-core` framed handshake (`hello { framed: true }`).
        stdin.write_all(HELLO_FRAMED_LINE.as_bytes())?;
        stdin.flush()?;
        let mut hello_line = String::new();
        let n = stdout.read_line(&mut hello_line)?;
        if n == 0 {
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

        Ok(BridgeProcess {
            child,
            stdin,
            stdout,
        })
    }
}

impl RpcTransport for StdioBridgeTransport {
    fn call(&self, method: &str, params: Value) -> io::Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = RpcRequest::new(id, method, params);
        let req_bytes =
            serde_json::to_vec(&req).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let frame = encode_frame(0, FRAME_DATA, &req_bytes);

        let mut guard = self
            .conn
            .lock()
            .map_err(|_| io::Error::other("herdr transport lock poisoned"))?;

        if guard.is_none() {
            *guard = Some(self.spawn_bridge()?);
        }

        let result = {
            let bridge = guard
                .as_mut()
                .ok_or_else(|| io::Error::other("herdr bridge missing"))?;
            bridge.stdin.write_all(&frame)?;
            bridge.stdin.flush()?;

            loop {
                let Some((channel, kind, payload)) = read_frame(&mut bridge.stdout)? else {
                    break Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "hc connect closed stdout before response",
                    ));
                };
                if channel != 0 || kind != FRAME_DATA {
                    continue;
                }
                let text = String::from_utf8_lossy(&payload);
                match parse_wire_message(text.trim())? {
                    RpcWireMessage::Response(resp) if resp.id == id => {
                        if let Some(err) = resp.error {
                            break Err(io::Error::other(format!(
                                "herdr-core RPC error {}: {}",
                                err.code, err.message
                            )));
                        }
                        break Ok(resp.result.unwrap_or(Value::Null));
                    }
                    RpcWireMessage::Response(_) | RpcWireMessage::Notification(_) => {
                        // Skip out-of-band notifications while awaiting our request ID.
                        continue;
                    }
                }
            }
        };

        if result.is_err() {
            // Reset broken bridge so the next call reconnects cleanly.
            *guard = None;
        }
        result
    }
}

type MockHandler = Box<dyn Fn(&str, Value) -> io::Result<Value> + Send + Sync>;

/// Deterministic in-memory transport for unit-testing `HerdrCoreRuntime` without a live `hc`.
pub struct MockRpcTransport {
    handler: MockHandler,
    calls: Mutex<Vec<(String, Value)>>,
}

impl MockRpcTransport {
    pub fn new<F>(handler: F) -> Self
    where
        F: Fn(&str, Value) -> io::Result<Value> + Send + Sync + 'static,
    {
        Self {
            handler: Box::new(handler),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn recorded_calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl RpcTransport for MockRpcTransport {
    fn call(&self, method: &str, params: Value) -> io::Result<Value> {
        if let Ok(mut guard) = self.calls.lock() {
            guard.push((method.to_string(), params.clone()));
        }
        (self.handler)(method, params)
    }
}
