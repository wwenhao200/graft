# Coding Agent Execution Protocol for Graft

When working on `wwenhao200/graft` (via Claude Code, Codex, Gemini CLI, or OpenCode):

1. **Language & Target Platforms**: Write all code, comments, commit messages, PRs, docs, and issue updates in **English**. Focus on **Windows and macOS** (Linux deferred).
2. **Autonomous Continuous Execution**: Follow the roadmap issues in order (`Phase 0` -> `Phase 1` -> `Phase 2` -> `Phase 3a` -> `Phase 3b` -> `Phase 3c/4`). Do not stop between sub-tasks until the active issue's acceptance criteria are fully satisfied and verified.
3. **UI + Feature Test, Review & Fix Loop**:
   - Write L1/L2/L3 (`#[gpui::test]`) tests alongside implementation, and run `--smoke-test` / `--ui-capture` checks for UI changes.
   - When a bug is found, add a minimal regression test first, fix it, and re-run the full gate (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `python scripts/check-i18n.py`, `cargo test --workspace`).
   - After all checks pass, perform a self code review and cleanup pass, re-run checks, and commit fixes as normal follow-up commits (`fix:` / `refactor:`). **Do not** rewrite commit history (`--amend` / `autosquash` / force-push).
4. **Architectural & Resource Guardrails**:
   - Strictly follow `INT_UI_DESIGN.md` (13px density, 4px radius, `#3574F0` focus, bundled `Inter` + `JetBrains Mono` under SIL OFL-1.1; never use `JetBrains Sans`).
   - Keep `git` CLI subprocesses pinned to `LC_ALL=C` and inject `-c core.longpaths=true` on Windows.
   - Keep `crates/agent-manager` 100% self-contained in Rust (no external `herdr` runtime dependency, no embedded full terminal emulator).
   - **Resource Budget**: Keep idle CPU `< 0.5%` (event-driven redraws only, zero polling loops), RSS `< 100 MB` on typical repos (bounded LRU caches, immediate drop of unused Diff/Tree-sitter trees, `< 1 MB` ring buffer per agent), bounded Git worker concurrency (`<= 4`), and clean Windows ConPTY Job Object process-tree teardown.
   - Preserve Apache-2.0 and SIL OFL-1.1 attributions in `NOTICE`.
