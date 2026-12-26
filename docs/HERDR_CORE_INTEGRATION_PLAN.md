# Graft × `herdr-core` Integration Technical Design

> **Status:** Approved — Implementation in Progress  
> **Target Platforms:** Windows 11 (x86_64) & macOS (arm64 / x86_64)  
> **Scope:** Integrate `herdr-core` (`hc`) as Graft's persistent PTY & agent runtime behind a **minimal two-pane Islands UI** (Left `Agents` list + Full-Width Native Interactive Terminal with `+` Agent Launcher), while staying 100% compatible with the official **Herdr iOS / Android** companion apps in the background.

---

## 1. Goals & Design Principles

1. **Minimal, Distraction-Free Desktop UI:**
   - **Left Dock (`Agents`):** Clean list of active terminals/agents with status dot (`Waiting` / `Running` / `Done` / `Idle`), name, and Worktree branch. No redundant right-hand inspector or embedded Live Diff / mobile simulator panels.
   - **Full-Width Center Terminal Island:** Multi-tab native interactive terminal (`[>_ pwsh ×] [✻ Claude Code ×] [+]`). Clicking `+` opens a compact launcher menu (`Terminal`, `Start an agent` with auto-detected CLIs `1..4` and `not installed` badges, `New worktree...`, `Open worktree...`).
2. **Authentic Native Agent TUI:** Clicking `Claude Code` or `Codex` launches the real CLI inside a `herdr-core` PTY and attaches directly to its interactive TUI via a pure-Rust GPUI terminal (`alacritty_terminal`)—supporting `/` commands, `Shift+Tab`, arrow-key approvals, and full keyboard/IME input.
3. **Zero Build Coupling & Graceful Fallback:** Graft stays 100% pure Rust (no Zig 0.16 / `libghostty-vt` submodule, no Electron). When `hc` is present, Graft connects to the persistent `herdr-core` daemon; when `hc` is missing, Graft falls back cleanly to `LocalProcessRuntime`.
4. **Silent Background Mobile Compatibility:** Every session hosted by `herdr-core` is automatically reachable from the official **Herdr iOS / Android** app over SSH / Tailscale SSH without adding extra UI chrome to Graft.

---

## 2. Architecture Overview

- **Control & Data Plane (`crates/agent-manager`):**
  - `AgentRuntime` trait abstracts `HerdrCoreRuntime` (newline-delimited JSON-RPC 2.0 over `hc connect` / Named Pipe / Unix Socket) and `LocalProcessRuntime` (existing `runner.rs` fallback).
  - `presets.rs` scans `PATH` (including Windows `.exe`/`.cmd`/`.bat`/`.ps1`) to detect installed agent CLIs (`claude`, `codex`, `copilot`, `gemini`, `pi`, `opencode`) and assign quick-launch shortcuts `1..N`.
  - `herdr/attach.rs` manages bidirectional `terminal.attach` streams (raw VT output bytes, raw stdin forwarding, and `RESIZE` synchronization).
- **Interactive Terminal View (`crates/app/src/views/terminal/`):**
  - Pure-Rust `alacritty_terminal` parses VT/ANSI streams from `herdr-core`.
  - Custom GPUI element paints the cell grid, ANSI colors, cursor, and text selection while forwarding keystrokes and pane `RESIZE` dimensions back to `herdr-core`.

---

## 3. Phased Implementation Plan

- **Phase 1 — Runtime Abstraction, `hc` IPC & CLI Auto-Detection (`crates/agent-manager`)**
  - `AgentRuntime` & `AttachHandle` traits + `LocalProcessRuntime` fallback (`runtime.rs`).
  - `herdr/discovery.rs`, `herdr/rpc.rs`, `herdr/transport.rs`, `herdr/attach.rs`, `herdr/mod.rs`.
  - `presets.rs` auto-detection (`Terminal`, `ClaudeCode`, `Codex`, `Copilot`, `GeminiCli`, `Pi`, `OpenCode`).
  - Unit tests covering JSON-RPC framing, mock `hc` runtime calls, `events_lost` recovery, and `PATH` preset detection.
- **Phase 2 — Pure-Rust GPUI Interactive Terminal (`crates/app/src/views/terminal/`)**
  - Integrate `alacritty_terminal` + GPUI cell-grid renderer, keyboard/IME input encoder, and `RESIZE` propagation.
- **Phase 3 — `+` Launcher Menu & Minimal Two-Pane Agents Workspace (`crates/app`)**
  - Wire the tab bar, `+` dropdown launcher (`1..N` hotkeys, `not installed` badges, `New/Open worktree...`), and simplified Left Dock `Agents` list + subtle topbar `hc` status indicator.
