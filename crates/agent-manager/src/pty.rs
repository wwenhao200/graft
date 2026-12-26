// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::AgentLaunchSpec;
use crate::osc7501::extract_latest_state;
use crate::runtime::{AttachHandle, TerminalAttachChunk};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

/// Real local ConPTY (Windows) / Unix PTY (macOS) interactive terminal handle.
///
/// Used as a seamless local fallback when `herdr-core` (`hc`) is not yet installed so users can
/// immediately launch and interact with `pwsh`, `claude`, `codex`, etc. inside Graft's GPUI
/// terminal view.
pub struct LocalPtyHandle {
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    rx: Receiver<TerminalAttachChunk>,
}

impl LocalPtyHandle {
    /// Spawn a real interactive PTY for `spec` with initial `(cols, rows)` dimensions.
    pub fn spawn(
        spec: &AgentLaunchSpec,
        cols: u16,
        rows: u16,
        wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| io::Error::other(format!("openpty failed: {e}")))?;

        let mut cmd = build_pty_command(spec);
        cmd.cwd(&spec.worktree_path);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| io::Error::other(format!("pty spawn `{}` failed: {e}", spec.program)))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| io::Error::other(format!("pty clone reader failed: {e}")))?;
        let writer =
            Arc::new(Mutex::new(Some(pair.master.take_writer().map_err(
                |e| io::Error::other(format!("pty take writer failed: {e}")),
            )?)));
        let reader_writer = writer.clone();

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = tx.send(TerminalAttachChunk::Closed(None));
                        if let Some(cb) = &wakeup {
                            cb();
                        }
                        break;
                    }
                    Ok(n) => {
                        let bytes = buf[..n].to_vec();
                        // Windows ConPTY emits DSR (`ESC [ 6 n`) on startup and blocks until
                        // the terminal replies with a cursor position report (`ESC [ 1 ; 1 R`).
                        if bytes.windows(4).any(|w| w == b"\x1b[6n")
                            && let Ok(mut guard) = reader_writer.lock()
                            && let Some(w) = guard.as_mut()
                        {
                            let _ = w.write_all(b"\x1b[1;1R");
                            let _ = w.flush();
                        }
                        let mut receiver_alive = true;
                        let text = String::from_utf8_lossy(&bytes);
                        if let Some(state) = extract_latest_state(&text)
                            && tx.send(TerminalAttachChunk::StateChanged(state)).is_err()
                        {
                            receiver_alive = false;
                        }
                        if receiver_alive && tx.send(TerminalAttachChunk::Output(bytes)).is_err() {
                            receiver_alive = false;
                        }
                        if receiver_alive && let Some(cb) = &wakeup {
                            cb();
                        }
                        // Important on Windows ConPTY: never break early when the UI receiver
                        // drops. Keep draining `reader` until EOF so `ClosePseudoConsole` on
                        // `MasterPty::drop` cannot deadlock waiting for pipe space.
                    }
                }
            }
        });

        Ok(Self {
            master: Some(pair.master),
            writer,
            child: Some(child),
            rx,
        })
    }
}

fn build_pty_command(spec: &AgentLaunchSpec) -> CommandBuilder {
    // On Windows, npm-installed CLIs like `codex` or `opencode` often resolve to `.ps1` or `.cmd`
    // shims that ConPTY cannot execute directly without PowerShell / cmd.
    #[cfg(target_os = "windows")]
    {
        if let Some(resolved) = crate::presets::find_executable_in_path(&spec.program) {
            let ext = resolved
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            if ext.as_deref() == Some("ps1") {
                let shell = crate::presets::default_shell_program();
                let mut cmd = CommandBuilder::new(shell);
                cmd.arg("-NoLogo");
                cmd.arg("-ExecutionPolicy");
                cmd.arg("Bypass");
                cmd.arg("-File");
                cmd.arg(resolved.to_string_lossy().as_ref());
                for arg in &spec.args {
                    cmd.arg(arg);
                }
                return cmd;
            }
            if matches!(ext.as_deref(), Some("cmd" | "bat")) {
                let mut cmd = CommandBuilder::new("cmd.exe");
                cmd.arg("/C");
                cmd.arg(resolved.to_string_lossy().as_ref());
                for arg in &spec.args {
                    cmd.arg(arg);
                }
                return cmd;
            }
            let mut cmd = CommandBuilder::new(resolved.to_string_lossy().as_ref());
            for arg in &spec.args {
                cmd.arg(arg);
            }
            return cmd;
        }
    }

    let mut cmd = CommandBuilder::new(&spec.program);
    for arg in &spec.args {
        cmd.arg(arg);
    }
    cmd
}

impl AttachHandle for LocalPtyHandle {
    fn write_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        if let Ok(mut guard) = self.writer.lock()
            && let Some(writer) = guard.as_mut()
        {
            writer.write_all(bytes)?;
            writer.flush()?;
        }
        Ok(())
    }

    fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
        if let Some(master) = self.master.as_ref() {
            master
                .resize(PtySize {
                    rows: rows.max(4),
                    cols: cols.max(20),
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| io::Error::other(format!("pty resize failed: {e}")))?;
        }
        Ok(())
    }

    fn poll_chunks(&mut self) -> Vec<TerminalAttachChunk> {
        let mut out = Vec::new();
        while let Ok(chunk) = self.rx.try_recv() {
            out.push(chunk);
        }
        out
    }

    fn detach(&mut self) -> io::Result<()> {
        if let Ok(mut guard) = self.writer.lock() {
            guard.take();
        }
        let child = self.child.take();
        let master = self.master.take();
        if child.is_some() || master.is_some() {
            // Tear down child + ConPTY master off the UI thread so `ClosePseudoConsole`
            // can never stall or deadlock the GPUI main loop.
            thread::spawn(move || {
                if let Some(mut child) = child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                drop(master);
            });
        }
        Ok(())
    }
}

impl Drop for LocalPtyHandle {
    fn drop(&mut self) {
        let _ = self.detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn spawns_local_pty_and_streams_output() {
        #[cfg(target_os = "windows")]
        let spec = AgentLaunchSpec {
            name: "PtyTest".into(),
            program: "cmd.exe".into(),
            args: vec!["/C".into(), "echo hello-graft-pty".into()],
            worktree_path: std::env::temp_dir(),
        };
        #[cfg(not(target_os = "windows"))]
        let spec = AgentLaunchSpec {
            name: "PtyTest".into(),
            program: "sh".into(),
            args: vec!["-c".into(), "echo hello-graft-pty".into()],
            worktree_path: std::env::temp_dir(),
        };

        let mut pty = LocalPtyHandle::spawn(&spec, 80, 24, None).expect("spawn local pty");
        let mut collected = String::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            for chunk in pty.poll_chunks() {
                if let TerminalAttachChunk::Output(bytes) = chunk {
                    collected.push_str(&String::from_utf8_lossy(&bytes));
                }
            }
            if collected.contains("hello-graft-pty") {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        assert!(
            collected.contains("hello-graft-pty"),
            "expected pty output to contain marker, got: {collected:?}"
        );
    }
}
