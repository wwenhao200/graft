# Contributing to Graft

Thank you for contributing to **Graft**! All repository documentation, issues, pull requests, code comments, and commit messages are written in **English** (the app itself supports both `en` and `zh-CN` at runtime).

## Issue-Driven Development Workflow

1. **Pick or create an issue first**: Every change maps to an open GitHub Issue in `wwenhao200/graft`.
2. **Implement continuously until acceptance criteria are met**: Complete all checklist items and tests for the issue before moving to the next ticket.
3. **Mandatory Post-Issue Code Review & Cleanup**:
   - Run `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
   - Run `python scripts/check-i18n.py` and `cargo test --workspace`.
   - For UI changes, run `--smoke-test` and `--ui-capture` layout/visual checks.
   - Audit resource usage (idle CPU, RSS, bounded caches, Windows ConPTY Job Object process cleanup), dead code, panics/`unwrap()` in production paths, and Apache-2.0 SPDX headers.
4. **Commit Cleanly Without Rewriting History**:
   - Record review and cleanup fixes as normal follow-up commits (e.g., `fix:` or `refactor:`).
   - Do **not** amend or force-push already-created history so remote pushes stay safe and linear.

## Licensing

All contributions are licensed under the **Apache License, Version 2.0**.
