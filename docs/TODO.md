# Graft Feature & UI Backlog (`TODO`)

This document tracks UI-stubbed controls, pending backend integrations, and known UI polish items across the Graft desktop client.

---

## 1. UI Popover & Layout Fixes

- [x] **Commit References (`+N` Ref Overflow) Popover Positioning & Clipping** (`crates/app/src/views/commit_log.rs`, `workbench.rs`)
  - Rendered in a top-level viewport-clamped overlay anchored directly beneath the clicked ref cluster with full-screen outside-click / `Esc` dismissal and unclipped width/close button.

---

## 2. Commit Log (`crates/app/src/views/commit_log.rs`)

- [x] **Regex (`.*`) Search Filter** (`btn-log-regex`, line 819)
  - Compile the filter query as a regex (with graceful invalid-pattern handling) when `commit_log_filter_regex` is enabled instead of showing the TODO toast.
- [x] **Date Range Filter Dropdown** (`dd-log-date`, line 866)
  - Implement IntelliJ-style Date filter presets (e.g., Last 24 Hours, Last 7 Days, Last 30 Days, Custom Range) and filter commits by timestamp.
- [x] **Paths Filter Dropdown** (`dd-log-paths`, line 879)
  - Implement path/directory filtering for commits (querying `git log -- <paths>` or filtering by touched paths).
- [x] **OS Local Timezone Offset for Commit Timestamps** (`format_idea_commit_time`)
  - Queries OS local timezone dynamically (Windows `GetTimeZoneInformation`, Unix/macOS `date +%z` cached) with deterministic offset-parameterized unit tests.
- [x] **Graph Options Popover** (`btn-log-graph-options` in `>` overflow bar)
  - Implement IntelliJ Graph Options menu (Show First Parent Only, Collapse Linear Branches, Expand Linear Branches, IntelliSort).
- [x] **Cherry-Pick Toolbar Action** (`btn-log-cherry-pick`)
  - Cherry-pick the currently selected commit(s) onto the active branch with conflict handling and status refresh.
- [x] **Presentation Settings Popover** (`btn-log-presentation-settings`)
  - Implement IntelliJ Git Log Presentation Settings (Show Commit Timestamp, Show Tag Names, Compact References View, Show Author/Date/Hash columns, Long Edges).
- [x] **Go to Hash/Branch/Tag Quick Jump** (`btn-log-goto-ref`)
  - Open a quick-jump input popup to navigate directly to any commit hash, branch, or tag in the Commit Log.
- [x] **Branch Filter Popover — `Select...` Multi-Branch Dialog** (`log-branch-dropdown-menu`)
  - `Local >`, `<remote>/... >` submenus, `★ <remote>/<branch>` direct filtering, and DAG-reachable arbitrary branch/remote filtering are wired; `Select...` multi-branch dialog remains pending.
- [x] **Search History Persistence** (`log-search-history-popover`, `config.rs`)
  - Persists recent Commit Log search queries (`log_search_history`, deduplicated & capped at 12) in `AppState` across sessions.

### Commit Context Menu (`crates/app/src/views/overlays.rs`)
- [x] **Create Patch...** — Generate a `.patch` file from the selected commit via `git format-patch -1 <oid>`.
- [x] **Cherry-Pick** — Run `git cherry-pick <oid>` onto the active branch.
- [x] **Checkout Revision** — Detach HEAD at `<oid>` via `git checkout <oid>`.
- [x] **Show Repository at Revision** — Browse the repository file tree at `<oid>`.
- [x] **Compare with Local** — Diff the selected commit tree against the current working tree.
- [x] **Reset Current Branch to Here...** — Prompt for Soft / Mixed / Hard / Keep mode and run `git reset --<mode> <oid>`.
- [x] **Revert Commit** — Run `git revert <oid>` with conflict handling.
- [x] **Undo Commit...** — Undo the latest commit (`git reset --soft HEAD~1`) when the selected commit is `HEAD`.
- [x] **Edit Commit Message... (`F2`)** — Reword the commit message (amend for `HEAD`, or interactive rebase for older commits).
- [x] **Fixup... / Squash Into... / Drop Commits / Squash Commits... / Interactively Rebase from Here...** — Implement interactive rebase workflows (`git rebase -i`).
- [x] **Push All up to Here...** — Push commits up to `<oid>` (`git push <remote> <oid>:<branch>`).
- [x] **Rebase `<branch>` onto Selected Commit** — Rebase the active branch onto `<oid>`.
- [x] **New Branch... (`Ctrl+Alt+N`)** — Prompt for a new branch name and create/checkout at `<oid>`.
- [x] **New Tag...** — Prompt for a tag name (and optional annotation) and run `git tag`.
- [x] **Go to Child Commit (`←`) / Go to Parent Commit (`→`)** — Jump selection in the Commit Log to the child or parent commit of `<oid>`.
- [x] **View in Browser** — Open the commit URL on the configured remote host (GitHub / GitLab / Bitbucket) in the default browser.

### Branches Tree (`crates/app/src/views/branches.rs`)
- [x] **Tags Section Backend Integration**
  - Load repository tags (`git tag --list --sort=-creatordate`) into `WorkbenchState` and render them under the `Tags` collapsible section with `icons/ui/tag.svg` (`t.text_muted`), click-to-filter/jump, and right-click tag actions.

### Commit Details & Changed Files Inspector (`crates/app/src/views/diff.rs`)
- [x] **Revert Selected Changes** (`btn-commit-revert-file`)
  - Restore selected file(s) from the commit's parent revision into the working tree.
- [x] **Show File History** (`btn-commit-file-history`)
  - Open a dedicated per-file Git history tab (`git log --follow -- <path>`).
- [x] **Group By Module** (`opt-commit-group-module`, `Ctrl+Alt+M`)
  - Group changed files by Cargo crate / workspace module root.

---

## 3. Changes / Commit Tool Window (`crates/app/src/views/changes.rs`)

- [x] **Shelf Tab & Patch Storage** (`Shelf`, line 534)
  - Implement IntelliJ-style local Shelf storage (shelve selected files/hunks as patch files under app data, list shelved changelists, preview diff, unshelve, and delete).
- [x] **Stash Browser Tab** (`Stash`, line 551)
  - Wire a full Stash browser tab (`git stash list`, file list preview, diff inspection, Apply, Pop, Drop, and Create Stash).

---

## 4. Diff Viewer (`crates/app/src/views/diff.rs`)

### Toolbar Navigation & Display
- [x] **Previous / Next Diff Hunk Navigation** (`btn-diff-prev-change`, `btn-diff-next-change`)
  - Tracks active hunk index (`diff_active_hunk_idx`) with `cur/total` counter and prev/next cycling in the Diff toolbar.
- [x] **Collapse Unchanged Fragments** (`diff_collapse_unchanged`)
  - Toolbar toggle is wired; expandable folded unchanged-region separator bars remain pending.
- [x] **Diff Highlighting Mode Selector** (line 994)
  - Implement `Highlight words`, `Highlight split changes`, `Highlight lines`, and `Do not highlight` modes.

### Diff Settings Menu (`diff-settings-popover-card`)
- [x] **Git Blame / Annotate Gutter** (`diff-opt-blame`, lines 1271, 2006)
  - Run `git blame --porcelain` asynchronously and render real per-line commit date, author, and hover details in the gutter.
- [x] **Show All Changed Files in Continuous Scroll** (`diff-opt-all-files`, line 1299)
  - Render a multi-file continuous diff scroll view across all modified files in the active commit or working tree.
- [x] **Show Whitespaces** (`diff-opt-whitespaces`, line 1325)
  - Render visible space (`·`) and tab (`→`) glyphs inside diff code lines when enabled.
- [x] **Show Indent Guides** (`diff-opt-indent-guides`, line 1354)
  - Paint vertical indent guide rules aligned to indentation columns in diff lines.
- [x] **Soft-Wrap Lines** (`diff-opt-soft-wrap`, line 1369)
  - Toggle line wrapping vs. horizontal scrolling in both Unified and Side-by-Side diff views.
- [x] **Highlighting Level Submenu** (`diff-opt-highlighting-level`, line 1384)
  - Implement syntax / inspection highlighting level options.
- [x] **Breadcrumbs Submenu** (`diff-opt-breadcrumbs`, line 1403)
  - Implement code structure breadcrumbs toggle and placement options.
- [x] **Align Changes Mode** (`diff-opt-align-changes`, line 1422)
  - Toggle aligned side-by-side filler padding rows vs. compact unaligned columns.

---

## 5. Main Toolbar & Branches Popup (`crates/app/src/views/toolbar.rs`)

- [x] **New Branch Modal Dialog** (line 855)
  - Wire a dedicated modal dialog for creating a new branch (branch name validation, optional start point / checkout toggle).
- [x] **Checkout Tag or Revision Modal Dialog** (line 876)
  - Wire a modal dialog to check out any arbitrary tag, commit SHA, or revspec.
- [x] **Real Git Tags in Branches Popup** (`Tags` section, line 1127)
  - Load real repository tags (`git tag --sort=-creatordate`) via `GitReadPool` and render them in the Branches popup with checkout / filter actions.
