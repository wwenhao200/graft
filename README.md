<p align="center">
  <img src="assets/icons/app-icon.svg" width="128" height="128" alt="Graft App Icon" />
</p>

<h1 align="center">Graft</h1>

<p align="center">
  <strong>A native, GPU-accelerated desktop Git client for Windows &amp; macOS built with Rust &amp; GPUI Kit, styled after IntelliJ New UI (Int UI), with first-class Git Worktree and built-in Coding Agent management.</strong>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache%202.0-blue.svg" alt="License: Apache-2.0" /></a>
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-orange.svg" alt="Rust" />
  <img src="https://img.shields.io/badge/UI-GPUI%20Kit%20%2F%20Int%20UI-3574F0.svg" alt="GPUI Kit / Int UI" />
  <img src="https://img.shields.io/badge/Platforms-Windows%20%7C%20macOS-lightgrey.svg" alt="Platforms" />
</p>

---

## Overview

**Graft** reimagines the focused Git workflow of [rebased](https://github.com/detachhead/rebased) and IntelliJ New UI in native **Rust + [gpui-kit](https://github.com/longbridge/gpui-kit)**—delivering 120 FPS GPU-accelerated rendering, `< 300ms` cold startup, `< 100MB` memory footprint, `< 0.5%` idle CPU, and zero JVM or project-indexing overhead.

Built for modern multi-branch and AI-assisted development on **Windows and macOS**, Graft elevates **Git Worktrees** and **Coding Agent orchestration** to first-class citizens in a single unified window.

## Key Features

- **IntelliJ New UI (Int UI) Aesthetics**: 13px compact desktop density, 14-step neutral dark/light grays (`#1E1F22` / `#2B2D30`), `#3574F0` focus accent, bundled open-source **Inter** + **JetBrains Mono** (SIL OFL-1.1), OS-native CJK fallback (`PingFang SC` / `Microsoft YaHei UI`), and 16×16 crisp SVG iconography.
- **100K+ Commit Log & Canvas DAG**: Virtualized commit table paired with GPU-accelerated Bezier branch lane rendering and Git Log in the primary center area (toggleable to the bottom Tool Window).
- **Split Read/Write Git Engine**: Fast non-blocking background reads (`gix` / bounded thread pool) paired with system `git` CLI (`LC_ALL=C`, `-c core.longpaths=true` on Windows) for full compatibility with SSH/GPG signing, credential helpers, hooks, and interactive rebase.
- **First-Class Git Worktrees**:
  - Instant single-window switching (`< 50ms`) across main and linked worktrees while sharing one `.git` object store and Commit DAG.
  - Branch occupancy badges with smart jump ("Switch to Worktree" instead of raw checkout errors).
  - Full lifecycle operations (`Create` with path templates, `Lock/Unlock`, `Move`, `Prune`, Dirty Guard, and Windows long-path-safe deletion).
- **Built-in Coding Agent Manager (`crates/agent-manager`)**:
  - Self-contained Rust PTY process hosting (`portable-pty`: macOS PTY + Windows ConPTY with Job Object process-tree cleanup) for Claude Code, Codex, Gemini CLI, OpenCode, and custom CLI agents—zero external runtime dependencies and no heavy embedded terminal emulator.
  - 5-state machine (`blocked` → `done` → `working` → `idle` → `unknown`) driven by OSC 7501, lifecycle hooks, and heuristic fallback.
  - Read-only ring-buffer log drawer (`< 1MB/session`), quick prompt/approval injection, and one-click jump to the agent's Worktree Diff.
- **Tree-sitter Syntax Highlighting & Diff / 3-Way Merge**:
  - Built-in `tree-sitter` highlighting mapped to Int UI code colors with large-file guards, Ignore Whitespace/CRLF toggle, and non-UTF-8/LFS safe fallback.
  - Dual-pane/unified Diff with hunk staging/revert, evolving toward an Apache-2.0 3-way merge engine inspired by `intellij-community/platform/diff-impl`.
- **Native i18n**: Runtime hot-switching between **English (`en`)** and **Simplified Chinese (`zh-CN`)** without restarting (`rust-i18n`).
- **Safety & Diagnostics**: Default `--force-with-lease`, destructive-action confirmations, lightweight Reflog viewer, local rolling logs, and zero repository root pollution (no `.graft/` or `.idea/`).
- **Packaging & Auto-Update**: Native Windows (`.exe`/`.msi`) and macOS (`.dmg`) installers via `cargo-packager` and static GitHub Releases (`latest.json` + SHA256) self-updating.

## Architecture

```text
graft/
├── Cargo.toml                  # Workspace manifest & cargo-packager metadata
├── LICENSE                     # Apache License 2.0
├── NOTICE                      # Third-party attributions (Apache-2.0 & SIL OFL-1.1)
├── CONTRIBUTING.md             # Issue-driven dev, test gate & code review guidelines
├── AGENTS.md                   # Coding agent execution protocol & resource budgets
├── INT_UI_DESIGN.md            # Int UI layout, spacing & state guidelines
├── locales/                    # en.yml, zh-CN.yml & Git terminology glossary
├── themes/                     # int-ui-dark.json & int-ui-light.json
├── assets/
│   ├── fonts/                  # Bundled Inter & JetBrains Mono + OFL.txt
│   └── icons/                  # app-icon.svg & 16x16 Int UI SVG icon set
└── crates/
    ├── app/                    # Entry point, window init, config/state, logs & keybindings
    ├── i18n/                   # rust-i18n setup, sys-locale detection & live locale switching
    ├── theme-intui/            # ThemeRegistry loader, GitThemeExt tokens & icon registry
    ├── syntax/                 # File-type routing, large-file guard & Tree-sitter setup
    ├── updater/                # GitHub Releases latest.json checker & SHA256 updater
    ├── agent-manager/          # Lightweight PTY hosting, 5-state detection & log ring buffer
    ├── ui-shell/               # Main Toolbar, Tool Window Stripe, Dock & Status Bar
    ├── git-core/               # Read/write Git engine, Worktree ops & DAG lane allocator
    ├── diff-engine/            # Line/word diff, hunk patches & 3-way merge state machine
    └── views/                  # Commit, Worktrees, Agents, Log/DAG & Diff/Merge views
```

## Roadmap

Development is tracked issue-by-issue in [GitHub Issues](https://github.com/wwenhao200/graft/issues):

- **Phase 0**: Cargo Workspace, Int UI Theme Tokens, Bundled Fonts, i18n, Settings & Tree-sitter Base
- **Phase 1**: Int UI Shell, 100K+ Virtual Commit Log + Canvas DAG & Single-Window Worktree Switching
- **Phase 2**: Git CLI Write Engine, Dual-Pane Tree-sitter Diff, Hunk Staging, Reflog & Worktree Occupancy
- **Phase 3a**: Full Git Worktree Lifecycle Management & Windows Long-Path Safety
- **Phase 3b**: Self-Contained `crates/agent-manager` & Native Int UI `Agents` Panel
- **Phase 3c / 4**: Windows & macOS Packaging (`cargo-packager`), Auto-Updater & 3-Way Merge Engine

## Development

### Prerequisites

- Rust stable toolchain (see `rust-toolchain.toml`)
- System `git` CLI available on `PATH`
- Windows 10/11 or macOS 13+

### Build & Verify

```bash
python scripts/check-i18n.py
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p graft-app
```

## License

Graft is licensed under the **Apache License, Version 2.0**. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for details.

Bundled fonts (**Inter** and **JetBrains Mono**) are distributed under the **SIL Open Font License 1.1**.
