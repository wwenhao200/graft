$ErrorActionPreference = 'Stop'
$Repo = "wwenhao200/graft"

$issues = @(
  @{
    Title = "[Phase 0] Initialize Cargo Workspace, Int UI Theme Tokens, Fonts, i18n & Tree-sitter Base"
    Body = @"
## Goal
Bootstrap the ``graft`` Rust Cargo workspace for Windows & macOS with IntelliJ New UI (Int UI) theme tokens, bundled fonts, native i18n, settings persistence, and Tree-sitter syntax highlighting base.

## Tasks
- [ ] Initialize Cargo workspace (``crates/app``, ``i18n``, ``theme-intui``, ``syntax``, ``updater``, ``agent-manager``, ``ui-shell``, ``git-core``, ``diff-engine``, ``views``)
- [ ] Author ``INT_UI_DESIGN.md`` from Figma Int UI Kit & JetBrains Jewel specs (13px base, 4px radius, ``#3574F0`` focus accent)
- [ ] Create ``themes/int-ui-dark.json`` and ``themes/int-ui-light.json`` with ``GitThemeExt``
- [ ] Bundle ``Inter`` (UI) and ``JetBrains Mono`` (code) under SIL OFL-1.1 with OS CJK fallback (``PingFang SC`` / ``Microsoft YaHei UI``)
- [ ] Inject 16x16 Int UI SVG icons + ``assets/icons/app-icon.svg``
- [ ] Implement ``crates/i18n`` (``rust-i18n`` + ``sys-locale``) with ``locales/en.yml``, ``locales/zh-CN.yml``, and ``scripts/check-i18n.py``
- [ ] Implement ``crates/syntax`` file-type router & large-file guard
- [ ] Implement atomic ``settings.json`` / ``state.json`` persistence (zero repo-root pollution) and rolling logs + panic hook

## Acceptance Criteria
- Workspace compiles and passes ``cargo fmt``, ``cargo clippy -D warnings``, ``cargo test``, and ``python scripts/check-i18n.py``
- Light/Dark themes and ``en``/``zh-CN`` locales hot-switch cleanly without restart
"@
  },
  @{
    Title = "[Phase 1] Build Int UI Shell, 100K+ Virtual Commit Log + Canvas DAG & Single-Window Worktree Switching"
    Body = @"
## Goal
Implement the IntelliJ/Rebased-inspired desktop shell, async read-only Git engine, virtualized Commit Log with Canvas DAG, and instant single-window Worktree switching.

## Tasks
- [ ] Build custom ``crates/ui-shell`` components: compact Main Toolbar, Tool Window Stripe, Dock layout (Git Log in main center area by default, toggleable to bottom), and Status Bar
- [ ] Implement async read-only Git engine in ``crates/git-core`` on a bounded thread pool (<= 4 workers)
- [ ] Render 100K+ virtualized Commit Log with deterministic lane allocation and GPUI ``canvas`` Bezier DAG graph
- [ ] Build Branches tree, Changed Files tree (22-24px row height), and ``Worktrees`` panel
- [ ] Implement instant single-window Worktree context switching (< 50ms) sharing one ``.git`` object store and Commit DAG

## Acceptance Criteria
- Cold start < 300ms, typical repo RSS < 100MB, idle CPU < 0.5%, 120 FPS DAG scrolling
- Switching Worktrees updates Commit/Changes/Diff in-window without reloading DAG
"@
  },
  @{
    Title = "[Phase 2] Implement Git CLI Write Engine, Dual-Pane Tree-sitter Diff, Hunk Staging, Reflog & Worktree Awareness"
    Body = @"
## Goal
Complete daily Git write workflows, high-performance dual-pane Diff with hunk staging, destructive-action guards + Reflog, and multi-worktree occupancy awareness.

## Tasks
- [ ] Implement async ``git`` CLI executor in ``crates/git-core`` with ``LC_ALL=C`` enforced and ``-c core.longpaths=true`` on Windows
- [ ] Support Commit, Amend, Push (default ``--force-with-lease``), Pull, Fetch, Checkout, Stash, destructive-action confirmations, and read-only Reflog panel
- [ ] Add Worktree occupancy badges on Branches/Log capsules with smart jump ("Switch to Worktree" / "Create Worktree from Commit")
- [ ] Add debounced multi-worktree file watching via ``notify`` (ignoring ``.git/objects/``, ``target/``, ``node_modules/``, ``dist/``) with single-flight status refresh
- [ ] Build read-only dual-pane & unified Diff (``imara-diff``) with Tree-sitter highlighting, Ignore Whitespace/CRLF toggle, non-UTF-8/LFS safe fallback, and Hunk-level stage/revert
- [ ] Implement Speed Search, macOS/Windows IntelliJ keymap, and global Command Palette
"@
  },
  @{
    Title = "[Phase 3a] Full Git Worktree Lifecycle Management & Windows Long-Path Safety"
    Body = @"
## Goal
Deliver first-class Git Worktree lifecycle operations surpassing standard IDE worktree support.

## Tasks
- [ ] Implement ``Create Worktree`` dialog from any branch/tag/commit with configurable path templates (e.g., ``../<repo>-worktrees/<branch>``) and optional new branch creation
- [ ] Implement ``Lock`` / ``Unlock`` (with lock reason), ``Move``, and one-click ``Prune``
- [ ] Add Dirty Guard confirmation before worktree removal (detecting uncommitted changes and unpushed commits)
- [ ] Enforce ``-c core.longpaths=true`` and long-path-safe directory cleanup on Windows
- [ ] Add quick actions to open any Worktree in an external editor (VS Code / Cursor / Zed / IDEA) or system terminal
"@
  },
  @{
    Title = "[Phase 3b] Build Self-Contained crates/agent-manager & Native Int UI Agents Panel"
    Body = @"
## Goal
Implement a zero-external-dependency Rust coding-agent manager inspired by Herdr's core state model, fully integrated into Graft's Int UI and Worktree/Diff workflow (without embedding a full terminal emulator).

## Tasks
- [ ] Implement lightweight PTY hosting in ``crates/agent-manager`` using ``portable-pty`` (macOS PTY + Windows ConPTY with Windows Job Object process-tree teardown)
- [ ] Maintain a fixed-size ANSI-stripped ring buffer (< 1MB/session) for status detection and read-only log inspection
- [ ] Implement 5-state machine sorted by urgency (``blocked`` -> ``done`` -> ``working`` -> ``idle`` -> ``unknown``)
- [ ] Build 3-tier status detection: OSC 7501 parser, lifecycle Hook callbacks, and heuristic fallback
- [ ] Build native Int UI ``Agents`` panel grouped by Repository/Worktree and Status Bar summary badges (``blocked`` / ``done``)
- [ ] Support launching agents from Worktrees (Claude Code, Codex, Gemini CLI, OpenCode, custom), read-only log drawer, prompt/approval injection, stop/restart, and one-click jump to Worktree Diff review
"@
  },
  @{
    Title = "[Phase 3c / 4] Windows & macOS Packaging (cargo-packager), Auto-Updater & 3-Way Merge Engine"
    Body = @"
## Goal
Ship automated Windows & macOS releases, zero-server GitHub Releases auto-updating, and native 3-way merge conflict resolution.

## Tasks
- [ ] Configure ``[package.metadata.packager]`` and ``.github/workflows/ci.yml`` + ``release.yml`` for macOS (``.dmg``) and Windows (NSIS ``.exe``/``.msi``)
- [ ] Generate static ``latest.json`` release manifest with SHA256 hashes and implement ``crates/updater`` (auto-disabling self-update under Homebrew / read-only package-manager paths)
- [ ] Add Interactive Rebase dialog, Cherry-pick, File History, Blame, multi-repo tabs, Submodule read-only jump, and external merge tool fallback
- [ ] Port 3-way chunking, auto-merge non-conflicting changes, conflict state machine, and anchor-map alignment from Apache-2.0 ``intellij-community/platform/diff-impl`` (``TextMergeViewer``) into ``crates/diff-engine`` with proper ``NOTICE`` attribution
- [ ] Build GPUI 3-pane Merge editor with Canvas Bezier gutter ribbons and interactive ``<<`` / ``>>`` / ``x`` actions in ``crates/views``
"@
  }
)

foreach ($issue in $issues) {
  gh issue create -R $Repo --title $issue.Title --body $issue.Body
}
Write-Host "All 6 roadmap issues created in $Repo."
