// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::{AgentLaunchSpec, ManagedAgent};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentProcessEvent {
    Output(String),
    Exited(Option<i32>),
}

/// Live handle to a spawned Coding Agent CLI subprocess bound to a worktree.
pub struct AgentProcessHandle {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<AgentProcessEvent>,
    exited: bool,
}

impl AgentProcessHandle {
    pub fn spawn(spec: &AgentLaunchSpec) -> std::io::Result<Self> {
        Self::spawn_internal(spec, None)
    }

    /// Spawn an agent subprocess and invoke `on_event` whenever stdout/stderr emits a line or closes,
    /// enabling strictly event-driven UI updates with zero idle polling.
    pub fn spawn_with_wakeup(
        spec: &AgentLaunchSpec,
        on_event: Arc<dyn Fn() + Send + Sync>,
    ) -> std::io::Result<Self> {
        Self::spawn_internal(spec, Some(on_event))
    }

    fn spawn_internal(
        spec: &AgentLaunchSpec,
        wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> std::io::Result<Self> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .current_dir(&spec.worktree_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel();

        if let Some(out) = stdout {
            let tx_out = tx.clone();
            let wake_out = wakeup.clone();
            thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    if tx_out.send(AgentProcessEvent::Output(line)).is_err() {
                        break;
                    }
                    if let Some(cb) = &wake_out {
                        cb();
                    }
                }
                if let Some(cb) = &wake_out {
                    cb();
                }
            });
        }

        if let Some(err) = stderr {
            let tx_err = tx;
            let wake_err = wakeup;
            thread::spawn(move || {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(Result::ok) {
                    if tx_err.send(AgentProcessEvent::Output(line)).is_err() {
                        break;
                    }
                    if let Some(cb) = &wake_err {
                        cb();
                    }
                }
                if let Some(cb) = &wake_err {
                    cb();
                }
            });
        }

        Ok(Self {
            child,
            stdin,
            rx,
            exited: false,
        })
    }

    pub fn send_input(&mut self, input: &str) -> std::io::Result<()> {
        let payload = ManagedAgent::format_injection_payload(input);
        if let Some(stdin) = self.stdin.as_mut() {
            stdin.write_all(payload.as_bytes())?;
            stdin.flush()?;
        }
        Ok(())
    }

    /// Send Ctrl+C byte if possible, otherwise cleanly stop the piped agent process.
    pub fn send_interrupt_or_stop(&mut self) -> std::io::Result<()> {
        if let Some(stdin) = self.stdin.as_mut() {
            let _ = stdin.write_all(&[0x03]);
            let _ = stdin.flush();
        }
        self.stop()
    }

    pub fn poll_events(&mut self) -> Vec<AgentProcessEvent> {
        let mut events = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            events.push(ev);
        }
        if !self.exited
            && let Ok(Some(status)) = self.child.try_wait()
        {
            self.exited = true;
            events.push(AgentProcessEvent::Exited(status.code()));
        }
        events
    }

    pub fn is_running(&mut self) -> bool {
        if self.exited {
            return false;
        }
        match self.child.try_wait() {
            Ok(Some(_)) => {
                self.exited = true;
                false
            }
            Ok(None) => true,
            Err(_) => false,
        }
    }

    pub fn stop(&mut self) -> std::io::Result<()> {
        self.stdin.take();
        if !self.exited {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.exited = true;
        }
        Ok(())
    }
}

impl Drop for AgentProcessHandle {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn spawns_process_streams_output_and_exits() {
        let worktree = std::env::temp_dir();
        #[cfg(target_os = "windows")]
        let spec = AgentLaunchSpec {
            name: "EchoTest".into(),
            program: "cmd".into(),
            args: vec!["/C".into(), "echo hello-graft-agent".into()],
            worktree_path: worktree,
        };
        #[cfg(not(target_os = "windows"))]
        let spec = AgentLaunchSpec {
            name: "EchoTest".into(),
            program: "sh".into(),
            args: vec!["-c".into(), "echo hello-graft-agent".into()],
            worktree_path: worktree,
        };

        let mut handle = AgentProcessHandle::spawn(&spec).expect("spawn test agent process");
        let mut collected = Vec::new();
        let mut exited = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !exited {
            for ev in handle.poll_events() {
                match ev {
                    AgentProcessEvent::Output(line) => collected.push(line),
                    AgentProcessEvent::Exited(_) => exited = true,
                }
            }
            if !exited {
                thread::sleep(Duration::from_millis(20));
            }
        }
        // Drain any trailing lines flushed right around exit.
        for ev in handle.poll_events() {
            if let AgentProcessEvent::Output(line) = ev {
                collected.push(line);
            }
        }
        assert!(exited, "process should exit cleanly");
        assert!(
            collected.iter().any(|l| l.contains("hello-graft-agent")),
            "expected echoed line, got {collected:?}"
        );
    }

    #[test]
    fn invokes_wakeup_callback_on_output_without_polling() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let worktree = std::env::temp_dir();
        #[cfg(target_os = "windows")]
        let spec = AgentLaunchSpec {
            name: "WakeupTest".into(),
            program: "cmd".into(),
            args: vec!["/C".into(), "echo wake-up-now".into()],
            worktree_path: worktree,
        };
        #[cfg(not(target_os = "windows"))]
        let spec = AgentLaunchSpec {
            name: "WakeupTest".into(),
            program: "sh".into(),
            args: vec!["-c".into(), "echo wake-up-now".into()],
            worktree_path: worktree,
        };

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let mut handle = AgentProcessHandle::spawn_with_wakeup(
            &spec,
            Arc::new(move || {
                hits_clone.fetch_add(1, Ordering::SeqCst);
            }),
        )
        .expect("spawn with wakeup");

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && hits.load(Ordering::SeqCst) == 0 {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(hits.load(Ordering::SeqCst) >= 1);
        let _ = handle.send_interrupt_or_stop();
    }
}
