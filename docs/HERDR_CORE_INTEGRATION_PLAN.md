# Graft × `herdr-core` Integration Technical Design

> **Status:** Draft for Review  
> **Target Platforms:** Windows 11 (x86_64) & macOS (arm64 / x86_64)  
> **Scope:** Integrate `herdr-core` (`hc`) as Graft's persistent agent runtime while keeping 100% of the desktop UI native in Graft's GPUI IntelliJ Islands workbench, with first-class compatibility for the official **Herdr iOS / iPadOS / Android** companion apps.

---

## 1. Goals & Non-Goals

### Goals
1. **Persistent Agent Execution:** Agents (Claude Code, Codex, Gemini CLI, OpenCode, or custom commands) run inside real PTYs hosted by `herdr-core` and survive Graft restarts or window closes.
2. **Native Mobile Remote Control:** Every agent launched from Graft is automatically visible and controllable in the official **Herdr iOS / iPadOS / Android** app (Inbox sorted by `Blocked` / `Done` / `Working` / `Idle`, live terminal attach, prompt/approval reply).
3. **Git Worktree Binding:** Launch an agent directly onto any Graft Git Worktree (`--cwd <worktree_path>`), with 1-click jump from an agent session to its Worktree Diff / Changes view.
4. **Graft-Native Islands UI:** Zero dependency on `herdr-app` or `Herdr TUI`. Graft renders its own IntelliJ Islands agent inbox, live terminal/output viewer, quick approval bar, multi-machine selector, and mobile pairing wizard.
5. **Graceful Local Fallback:** If `herdr-core` (`hc`) is not installed yet, Graft offers a guided 1-click install flow and falls back to its existing `LocalProcessBackend` (`crates/agent-manager/src/runner.rs`).

### Non-Goals
- Do **not** vendor `herdr-core`'s Rust + Zig 0.16 + `libghostty-vt` C/Zig build chain into Graft's Cargo workspace.
- Do **not** embed `herdr-app`'s web/custom UI or `Herdr TUI`.
- Do **not** build a proprietary cloud relay; rely on `herdr-core`'s native SSH / Tailscale SSH / `iroh` network transport so the official Herdr mobile app works out of the box with zero account or cloud middleman.

---

## 2. Architecture Decision: Why Managed `herdr-core` Runtime + JSON-RPC Client

| Dimension | Option A: Managed `herdr-core` Daemon + Native JSON-RPC Client (**Recommended**) | Option B: Vendor `herdr-core` Crates into Graft | Option C: Keep Custom `runner.rs` Only |
| :--- | :--- | :--- | :--- |
| **Build Complexity** | Zero extra build tools (pure Rust IPC client in Graft) | Requires Zig 0.16 + `libghostty-vt` git submodule on every dev machine & CI | None |
| **Herdr iOS App Compatibility** | **100% Native** (official app talks directly to `herdr-core` socket / `hc connect`) | Breaks if embedded inside Graft process (dies when Graft closes) | **0%** (mobile app cannot see Graft subprocesses) |
| **Agent Survival on App Close** | **Yes** (`herdr-core` daemon holds PTYs independently) | No (tied to Graft PID) | No |
| **Multi-Machine / WSL / SSH** | **Built-in** (`machine.list`, `machine.add`, `box/t3` addressing) | Partial | None |
| **Maintenance & Upgrades** | Independent (`hc update` keeps running terminals alive) | High merge conflict burden | High custom PTY maintenance |

**Decision:** Adopt **Option A**. Graft communicates with `herdr-core` over its official newline-delimited **JSON-RPC 2.0 (OpenRPC)** protocol:
- **macOS:** Direct Unix Domain Socket (`~/.local/state/herdr-core/default/default.sock`) or `hc connect` stdio bridge.
- **Windows:** Direct Windows Named Pipe (`\\.\pipe\...`) or `hc connect` stdio bridge.
- **Auto-discovery:** Resolve `hc` / `herdr-core` from `PATH`, `~/.local/bin/hc`, or `%LOCALAPPDATA%\herdr-core\hc.exe`; if stopped, optionally invoke `hc server start` (preserving clean login environment).

---

## 3. System Architecture

```text
┌─────────────────────────────────────────────────────────────────────────┐
│                         Graft Desktop (GPUI)                            │
│  ┌────────────────────┐  ┌─────────────────────┐  ┌──────────────────┐  │
│  │ Left Dock: Agents  │  │ Center Editor Tab:  │  │ Right Inspector: │  │
│  │ • Urgency Inbox    │  │ • Live Agent Output │  │ • Session Meta   │  │
│  │ • Machine Filter   │  │ • Quick Approve/Deny│  │ • Worktree Diff  │  │
│  │ • Preset Launcher  │  │ • Prompt Composer   │  │ • iOS Pairing    │  │
│  └─────────┬──────────┘  └──────────┬──────────┘  └────────┬─────────┘  │
│            └────────────────────────┼──────────────────────┘            │
│                                     ▼                                   │
│                 crates/agent-manager (AgentRuntime trait)               │
│                 ├── HerdrCoreRuntime (JSON-RPC 2.0 + Event Stream)      │
│                 └── LocalProcessRuntime (existing runner.rs fallback)   │
└─────────────────────────────────────┬───────────────────────────────────┘
                                      │ Local Socket / Named Pipe / `hc connect`
                                      ▼
┌─────────────────────────────────────────────────────────────────────────┐
│                       herdr-core (`hc`) Daemon                          │
│  • Persistent PTYs (ConPTY on Windows / PTY on macOS)                   │
│  • OSC 7501 Status Protocol (working / blocked / done / error / idle)   │
│  • Parent-Child Agent Delegation (`hc send`, `hc wait --children`)      │
│  • Multi-Machine Mesh (SSH, WSL, `iroh` P2P Network)                    │
└─────────────────────────────────────▲───────────────────────────────────┘
                                      │ SSH / Tailscale SSH / iroh
                                      │ (`hc connect` over stdio)
┌─────────────────────────────────────┴───────────────────────────────────┐
│                 Herdr iOS / iPadOS / Android Mobile App                 │
│  • Unified Inbox (Needs You / Done / Working / Idle)                    │
│  • Real-time Terminal Attach & Prompt Reply                             │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## 4. `crates/agent-manager` Module Refactor

Keep `crates/agent-manager` strictly headless (zero GPUI dependency) and introduce a clean backend abstraction:

```text
crates/agent-manager/src/
├── lib.rs              # ManagedAgent, AgentLaunchSpec, AgentSummaryCounts, runtime exports
├── state.rs            # AgentState (Blocked, Done, Working, Idle, Unknown) + Error variant
├── osc7501.rs          # OSC 7501 parser (kept for local fallback & unit tests)
├── presets.rs          # Claude Code, Codex, Gemini CLI, OpenCode presets + hc template mapping
├── ring_buffer.rs      # ANSI-cleaned scrollback buffer
├── runner.rs           # Existing LocalProcessRuntime fallback
├── runtime.rs          # NEW: `AgentRuntime` trait + unified `RuntimeEvent` enum
└── herdr/              # NEW: herdr-core integration module
    ├── mod.rs          # HerdrCoreRuntime implementing AgentRuntime
    ├── transport.rs    # Platform IPC: Unix socket (macOS), Named Pipe (Windows), `hc connect` stdio
    ├── rpc.rs          # JSON-RPC 2.0 request/response framing & OpenRPC type definitions
    ├── events.rs       # Streaming event listener (`events` subscription + reconnect/re-snapshot)
    └── discovery.rs    # Locate `hc` binary, check `server.status`, check SSH/Tailscale readiness
```

### Key OpenRPC Method Mapping

| Graft Action | `herdr-core` JSON-RPC Method | Notes |
| :--- | :--- | :--- |
| Check daemon health & version | `server.status` | Detects running core, version, and logout-linger status |
| List all live agents & terminals | `terminal.list` | Includes local and remote (`box/t3`) terminals |
| Launch agent on a Git Worktree | `terminal.run` | Passes `cwd = worktree_path`, `bg = true`, `name`, command/template |
| Read terminal snapshot / history | `terminal.read` | Fetches recent lines without stealing focus |
| Send prompt / approval (`y` / text) | `terminal.send` | Respects `herdr-core` draft-wait delivery semantics |
| Interrupt / Terminate agent | `terminal.kill` / `Ctrl+C` | Clean job-object cleanup on Windows, SIGHUP on macOS |
| Real-time status & output updates | Event subscription (`events`) | Event-driven UI wakeup; handles `events_lost` via full re-snapshot |
| List / Add remote machines | `machine.list`, `machine.add` | Supports SSH hosts, WSL (`wsl.exe`), and `iroh` network |

---

## 5. Mobile Remote Management (Herdr iOS / Android)

Because Graft launches agents inside `herdr-core`, mobile remote control works natively with the official **Herdr** iOS/Android app:

1. **Prerequisites Check (built into Graft's Right Inspector → Mobile Remote card):**
   - `herdr-core` daemon status: Running / Stopped (1-click Start).
   - **Windows OpenSSH Server** (`sshd` service running) / **macOS Remote Login** enabled.
   - **Tailscale** IP / MagicDNS detected (for zero-port-forwarding access outside LAN).
   - **Windows Admin Key Hint:** Automatically detects if the Windows user is in the Administrators group and reminds/guides placing the iPhone's SSH public key in `C:\ProgramData\ssh\administrators_authorized_keys` (instead of `~/.ssh/authorized_keys`).
2. **Real-Time Bidirectional Sync:**
   - Start `Claude Code` on worktree `feat/auth` inside Graft → appears immediately in Herdr iOS Inbox.
   - Agent hits a tool-approval prompt → emits OSC 7501 `blocked` → triggers Graft desktop notification + red dot in Left Dock + top of Herdr iOS Inbox.
   - User taps **Approve** or replies on iPhone → `herdr-core` injects input into the PTY → Graft's center terminal & status badge update immediately via the event stream.

---

## 6. Phased Implementation Plan

- **Phase 1 — Runtime Abstraction & `hc` Transport (`crates/agent-manager`)**
  - Define `AgentRuntime` trait; wrap `runner.rs` as `LocalProcessRuntime`.
  - Implement `herdr/discovery.rs`, `herdr/transport.rs` (`hc connect` stdio + native socket/pipe), and `herdr/rpc.rs` (`server.status`, `terminal.list`, `terminal.run`, `terminal.read`, `terminal.send`, `terminal.kill`).
  - Add unit & integration tests with mock JSON-RPC frames.
- **Phase 2 — Streaming Events & Worktree Binding (`crates/app`)**
  - Subscribe to `herdr-core` events on a background thread and invoke GPUI wakeup callback (zero idle polling).
  - Match each terminal's `cwd` against Graft's known Git Worktrees so every agent row shows its Worktree branch badge and offers a 1-click **View Diff** action.
- **Phase 3 — Islands UI Upgrade (`crates/app/src/views/agents.rs` + Center Agent Tab)**
  - Upgrade Left Dock `Agents` panel to urgency-grouped inbox (`Needs You` / `Working` / `Done` / `Idle`) with machine filter pills.
  - Add Center Editor `Agent` tab (live ANSI output viewer, quick Approve/Deny bar when `Blocked`, bottom prompt input, Worktree Diff split toggle).
  - Add Right Inspector **Mobile Remote Status & Pairing Guide** card (daemon check, SSH/Tailscale check, 1-click copy SSH target).
- **Phase 4 — Multi-Machine & Templates**
  - Support `machine.list` / `machine.add` (SSH / WSL) and `hc templates` presets directly from the New Agent dialog.
