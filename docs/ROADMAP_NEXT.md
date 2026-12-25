# Graft Next-Phase Roadmap & Gap Analysis

This document captures the remaining feature gaps after completing the initial `docs/TODO.md` backlog (Batches 1–7, click-to-edit File Editor, draggable Side-by-Side Diff splitter, and Branches/Tags context operations), and defines a phased execution plan (M1–M4).

## 1. Current Baseline

- **Commit Log:** Regex & case-sensitive search with persisted history, date/path/multi-branch filters, presentation settings, graph options, quick-jump to ref, and full commit context menu (`cherry-pick`, `revert`, `checkout`, `undo HEAD`, `create patch`, `rebase onto`, `push up to`, `edit commit message`, `fixup/squash/drop`, `show repository at revision`, `compare with local`, `view in browser`).
- **Diff Viewer:** Side-by-Side & Unified modes, draggable center splitter (`18%–82%` + double-click 50/50 reset), hunk navigation & stage/unstage/revert, word/line/none highlight modes, visible whitespaces, soft-wrap, align changes, and live `git blame --porcelain` gutter.
- **File Editor:** Project tree viewer, syntax-highlighted preview, in-file find, click-to-edit (`Edit` button, read-only badge click, or double-click line), `Ctrl+S`/`Cmd+S` save with CRLF preservation, path-traversal protection, dirty tab indicator, and automatic repo status refresh.
- **Branches, Tags, Stash & Shelf:** Grouped local/remote branch tree with worktree badges, live Git tags section, branch context menu (`checkout`, `new branch from here`, `merge`, `rebase`, `rename`, `delete`), Stash browser (`apply`/`pop`/`drop`), and local Shelf patch storage.
- **Verification:** `check-i18n.py` (416 keys), `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` (0 warnings), 135 workspace unit/integration tests, 11 L3 live GPUI `--verify-ui` scenarios, and clean Windows GUI release build passing.

## 2. Prioritized Feature Gaps

### P0 — Core Git Safety & Workflow Closure
- [x] **P0-1: 4-Mode Reset Dialog (`Soft` / `Mixed` / `Hard` / `Keep`)** — Upgrade `Reset Current Branch to Here...` from hard-only confirmation to an IntelliJ-style mode selector (default `Mixed`, warning badge on `Hard`).
- [x] **P0-2: In-Progress Operation / Conflict Recovery Banner** — Detect active `MERGE_HEAD`, `rebase-merge`/`rebase-apply`, `CHERRY_PICK_HEAD`, and `REVERT_HEAD` states and display a top banner with one-click `Continue`, `Abort`, and `Skip` (where applicable) actions.
- [x] **P0-3: Push Options & Remote Selection** — Support `--force-with-lease`, `Push Tags`, target remote selection (`git remote -v`), and unified Push dialog across toolbar, branch popup, command palette, and `Ctrl+Shift+K`. (Follow-up: remote add/remove UI in Settings/Remotes if needed.)
- [x] **P0-4: Visual Interactive Rebase Editor** — Modal commit list (`ctx-commit-irebase`) allowing per-commit action selection (`pick`, `squash`, `fixup`, `drop` with first-commit guard) and up/down reordering. (Follow-up: `reword`/`edit` pause support if needed.)
- [ ] **P0-5: Line-Level Staging & Editable Right Pane in Diff** — Fine-grained line staging patches and direct editing on the working-tree side of Side-by-Side Diff.

### P1 — Editor, Diff & Tool Window Polish
- [x] **P1-1: File Editor Dirty-Tab Guard & Project Tree CRUD** — Unsaved-changes confirmation on dirty tab close (`CloseDirtyFileTab`), and right-click Create File / Create Folder / Rename / Delete in Project Explorer with `.git` & path-traversal protection. (Follow-up: in-editor Find/Replace & live soft-wrap toggle in edit mode.)
- [x] **P1-2: Diff Split Ratio Persistence & Expandable Folded Unchanged Regions** — Persist `diff_split_ratio` in `AppState` (`diff_split_ratio_permille`, clamped `0.18..=0.82`) and expand/collapse folded unchanged regions via `··· N unchanged lines ···` click or toolbar toggle (`diff_options.context_lines` `3` vs `100_000`). (Follow-up: stacked multi-file continuous diff scroll.)
- [x] **P1-3: Stash & Shelf File-Level Preview + Partial Shelve** — Inspect files and unified patch previews inside any Stash (`git stash show -p`) or Shelf entry before applying/unshelving, and shelve only staged/checked files (`Shelve Staged`).
- [x] **P1-4: Commit Panel Enhancements** — Auto-populate `HEAD` commit message on Amend toggle when empty; add `Sign-off (-s)` and `Bypass Hooks (--no-verify)` options. (Follow-up: `GPG Sign (-S)` option if needed.)

### P2 — Advanced Git, UI Regression & Release Engineering
- [ ] **P2-1: Submodules & Git LFS Awareness** — Surface submodule status/update actions and LFS pointer badges.
- [ ] **P2-2: Worktree & AI Agent Workflow Polish** — `New Worktree from Branch...` in branch context menu and persisted agent session history.
- [x] **P2-3: Expanded L3 GPUI UI Verification** — Added automated `--verify-ui` coverage (Scenarios 8–10, 10 total) for File Editor edit/dirty-tab-guard/save, Diff splitter drag & persistence, expandable folded unchanged regions, 4-mode Reset modal, Push dialog, Interactive Rebase modal, Commit Amend autofill, Branch context menu, and Conflict/Operation banner.
- [x] **P2-4: Windows & macOS Release Pipeline** — Verified reproducible GUI release build (`cargo build -p graft-app --release --features gui`, `dist/graft.exe` + `--smoke-test`) alongside `.github/workflows/release.yml` (Windows `.zip` + macOS `.app`/`.tar.gz` + `SHA256SUMS.txt` + `latest.json`).

## 3. Phased Execution Plan

1. **M1 (Completed):** P0-2 (Conflict Recovery Banner) + P0-1 (4-Mode Reset Dialog) + P0-3 (Push Options & Remote Selection) + unit/integration tests + code review.
2. **M2 (Completed):** P1-1 (Dirty-tab guard & Project CRUD) + P1-2 (`diff_split_ratio` persistence) + P1-3 (Stash/Shelf preview & partial shelve).
3. **M3 (Completed):** P0-4 (Visual Interactive Rebase) + P1-4 (Commit Amend autofill & options) + P1-2 (Expandable folded diff blocks).
4. **M4 (Completed):** P2-3 (Expanded L3 UI verification — 10 live GPUI scenarios) + P2-4 (Clean GUI release build, `cargo fmt` parity, and full workspace regression).
5. **M5 (Completed):** IntelliJ IDEA-style Welcome/Projects Dashboard (`docs/PROJECT_DASHBOARD_PLAN.md`) with collapsible `ProjectGroup` grouping, live `.git/HEAD` branch display per project, Clone/Init repository flows, proactive missing-project redirect to Welcome Dashboard with grayed-out UI state, upgraded Toolbar Project Switcher (`Open Projects` + grouped `Recent Projects`), and L3 `--verify-ui` Scenario 11.
