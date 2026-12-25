# Graft Project Dashboard, Grouping & Toolbar Dropdowns — Development Plan (M5)

This document specifies the design and phased implementation plan for upgrading Graft's Welcome / Projects Dashboard, Toolbar Project Switcher, and Toolbar Branch Switcher to achieve 1:1 IntelliJ IDEA Islands parity, adding **Project Groups**, **live branch display per project**, **Clone/Init Repository flows**, and **proactive missing-project detection with grayed-out UI state**.

---

## 1. Requirements & Visual Parity Targets

1. **IntelliJ IDEA-Style Welcome / Projects Dashboard (`crates/app/src/views/welcome.rs`)**
   - **Left Rail (`220px`)**: Graft brand mark + version (`0.1.2`), primary navigation (`Projects`, `Customize`), and bottom-left Settings gear shortcut (`All Settings...`).
   - **Top Bar (`56px`)**: `Search projects` input (filters across all groups and ungrouped projects; auto-expands groups with matches) + action buttons: `Open`, `Clone Repository`, `New Group` (and `New Repository`).
   - **Collapsible Project Groups**:
     - Group header rows (`v <Group Name>` / `> <Group Name>`) with project count and hover/context actions (`Rename Group`, `Delete Group`).
     - Projects can be assigned to any group, moved between groups, or moved back to Ungrouped.
   - **3-Line Project Rows**:
     - Left: `28x28` rounded monogram avatar badge (deterministic color palette when healthy; **neutral gray dimmed badge** when missing).
     - Line 1: Project folder name (`text_bright`, or muted + `Missing` badge when directory is gone).
     - Line 2: Full repository path (`text_muted`).
     - Line 3: Git branch icon + current branch name (e.g., `⎇ release`, `⎇ master`), hidden or replaced with missing-path hint when unavailable.
     - Right (hover): Quick `Move to Group` menu trigger + `Remove from Recent` button.

2. **Proactive Missing-Project Detection & Grayed-Out Display**
   - **Startup check**: If `last_repo_path` in `state.json` no longer exists on disk (or is no longer a valid Git repository), launch directly into the Welcome / Projects Dashboard with an informative warning banner rather than leaving the workbench broken.
   - **Runtime active-repo check**: When the currently open repository is deleted or moved on disk (detected during `reload_repo`, filesystem watcher callbacks, or manual refresh), proactively transition back to the Welcome / Projects Dashboard (`close_repository`) with a warning banner naming the missing path, and mark the entry as missing.
   - **Grayed-out presentation**: Both the Welcome Dashboard and the Toolbar Project Switcher render missing projects in a grayed-out state (muted gray monogram, dimmed title/path, `Missing` pill badge). Clicking a missing project re-probes disk: if restored, it opens normally; if still absent, it shows a clear error banner/toast and offers one-click removal.

3. **Toolbar Project Switcher Dropdown (`crates/app/src/views/toolbar.rs`)**
   - Anchor below the top-left Project widget (`[AO] automatedOperation v`).
   - **Top Actions**: `New / Init Repository...`, `Open...` (`Ctrl+O` / `⌘O`), `Clone Repository...`, `All Projects...` (return to Welcome Dashboard), `New Group...`.
   - **Open Projects Section**: Displays the currently active repository with colored monogram, full path, and current branch (`⎇ master`).
   - **Recent Projects Section**: Displays collapsible `ProjectGroup` sections + ungrouped recent repositories (excluding the currently open repo to avoid duplication), each with monogram, path, branch, and grayed-out styling when missing.

4. **Toolbar Branch Switcher Dropdown (`crates/app/src/views/toolbar.rs`)**
   - Anchor below the top-left Branch widget (`⎇ master v`).
   - Polish top quick actions (`Update Project / Pull`, `Commit...`, `Push...`, `Fetch`, `New Branch...`, `Checkout Tag or Revision...`).
   - Ensure every local/remote branch row in the dropdown supports quick checkout on click and right-click / trailing menu actions (`New Branch from Here...`, `Merge into Current`, `Rebase Current onto`, `Rename...`, `Delete`) consistent with the Branches dock.

---

## 2. Architecture & Data Model

### 2.1 Persisted Grouping State (`crates/app/src/config.rs`)
Extend `AppState` (with `#[serde(default)]` for 100% backwards compatibility with existing `state.json`):

```rust
pub const MAX_RECENT_REPOS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectGroup {
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub repos: Vec<String>,
}
```

Add `#[serde(default)] pub project_groups: Vec<ProjectGroup>` to `AppState`, along with unit-tested helpers:
- `create_project_group(&mut self, name: String) -> bool` (trims, rejects empty/duplicate names case-insensitively)
- `rename_project_group(&mut self, old_name: &str, new_name: String) -> bool`
- `delete_project_group(&mut self, name: &str) -> bool` (removes group; member repos remain in `recent_repos` as ungrouped)
- `toggle_project_group_collapsed(&mut self, name: &str)`
- `assign_repo_to_group(&mut self, repo_path: &str, group_name: Option<&str>)` (enforces each repo belongs to at most one group using normalized path keys)
- `remove_recent_repo(&mut self, path: &str)` updated to also prune the removed repo from any `ProjectGroup.repos`

### 2.2 Fast Non-Blocking Repo Probe (`crates/git-core/src/ops.rs` & `crates/app/src/workbench.rs`)
Avoid spawning `git` subprocesses for every recent project row:
- Add `ProjectProbeInfo { pub exists: bool, pub is_git_repo: bool, pub branch: Option<String> }` and `probe_repo_fast(path: &Path) -> ProjectProbeInfo`:
  1. Check `path.is_dir()`. If false, return `{ exists: false, is_git_repo: false, branch: None }`.
  2. Inspect `path.join(".git")`:
     - If directory, read `.git/HEAD`.
     - If file (linked worktree / submodule), parse `gitdir: <target>` and read `<target>/HEAD`.
  3. Parse `HEAD`: `ref: refs/heads/<branch>` → `Some(<branch>)`; detached 40-hex OID → `Some(<short-7>)`.
- Cache results in `GraftWindow.recent_repo_meta: HashMap<String, ProjectProbeInfo>` and refresh on startup, `open_repository`, `close_repository`, `toggle_project_picker`, and `refresh_recent_repo_meta()`.

### 2.3 Git Clone & Init Operations (`crates/git-core/src/ops.rs`)
- `pub async fn clone_repository(url: &str, target_dir: &Path) -> Result<PathBuf>` (`git clone -- <url> <target_dir>`)
- `pub async fn init_repository(target_dir: &Path) -> Result<PathBuf>` (`git init -b main`)
- Add a clean `PendingCloneModal { url, parent_dir }` (or modal with URL + target directory picker) and `PendingTextPrompt` variants for `NewProjectGroup` and `RenameProjectGroup { old_name }`.

### 2.4 Missing-Project Proactive Redirect (`crates/app/src/workbench.rs` & `crates/app/src/main.rs`)
- In `GraftWindow::reload_repo` (and fs-watcher refresh): before running Git reads, verify `self.repo_root.is_dir()` and `probe_repo_fast(&self.repo_root).is_git_repo`. If missing:
  - Call `self.close_repository(cx)` to return to the Welcome / Projects Dashboard.
  - Refresh `self.recent_repo_meta` so the missing repo immediately renders grayed out.
  - Set `self.open_repo_error = Some(...)` so the Welcome Dashboard displays a clear banner explaining that the project directory no longer exists.
- In `main.rs`: when `last_repo_path` is set in `state.json` but no longer exists on disk, open directly into the Welcome Dashboard (rather than silently opening the current working directory) and surface the missing-project notice.

---

## 3. Phased Implementation Plan

### Phase M5-A — Data Model, Fast Probing, Missing-Repo Guard & Git Clone/Init
- **Files:** `crates/app/src/config.rs`, `crates/git-core/src/ops.rs`, `crates/app/src/workbench.rs`, `crates/app/src/main.rs`
- **Deliverables:**
  - `ProjectGroup` serialization + CRUD helpers in `AppState` + unit tests.
  - `probe_repo_fast` reading `.git/HEAD` (normal repos + worktrees) + unit tests.
  - `ops::clone_repository` & `ops::init_repository` + integration tests on temp repos.
  - Proactive missing-repo detection on startup & active-repo reload returning to Welcome Dashboard.

### Phase M5-B — Welcome / Projects Dashboard with Groups & Grayed-Out Missing Rows
- **Files:** `crates/app/src/views/welcome.rs`, `crates/app/src/views/overlays.rs`, `locales/en.yml`, `locales/zh-CN.yml`
- **Deliverables:**
  - Upgraded Welcome Dashboard header (`Search projects`, `Open`, `Clone Repository`, `New Group`, `New Repository`) and left rail with version label + Settings gear.
  - Collapsible group sections (`v <Group>`), group create/rename/delete modals, and per-project `Move to Group` context/action menu.
  - 3-line project rows (monogram + name + path + `⎇ branch`) and grayed-out styling + `Missing` badge for nonexistent paths.
  - Clone Repository modal (URL + destination folder picker).
  - Full English & Chinese i18n parity in `locales/en.yml` and `locales/zh-CN.yml`.

### Phase M5-C — Toolbar Project & Branch Dropdown Parity + Verification
- **Files:** `crates/app/src/views/toolbar.rs`, `crates/app/src/views/overlays.rs`, `crates/app/src/ui_verify.rs`, `docs/ROADMAP_NEXT.md`
- **Deliverables:**
  - Upgraded `render_project_picker_popover`: top actions (`New Repository...`, `Open...`, `Clone Repository...`, `All Projects...`, `New Group...`), `Open Projects` section with branch, and grouped `Recent Projects` section with branch & grayed-out missing projects.
  - Enhanced `render_branch_picker_popover`: quick actions + right-click branch context menu from dropdown rows.
  - **L3 `--verify-ui` Scenario 11**: create/collapse/assign project groups, verify branch metadata rendering, simulate missing project path -> verify grayed-out state and proactive redirect to Welcome Dashboard.
  - Full gate verification: `scripts/check-i18n.py`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-features --bins --lib`, and `--verify-ui`.

---

## 4. Acceptance Criteria
- [ ] Creating, collapsing/expanding, renaming, and deleting project groups persists across restarts in `state.json`.
- [ ] Each healthy project row on both Welcome Dashboard and Project Switcher displays monogram, folder name, full path, and current Git branch.
- [ ] Deleting/moving an active project directory on disk proactively redirects to the Welcome Dashboard with a warning banner.
- [ ] Missing projects render visibly grayed out with a `Missing` badge on both the Welcome Dashboard and Project Switcher dropdown, and can be removed in one click.
- [ ] Toolbar Project Switcher shows `Open Projects` and grouped `Recent Projects`; Branch Switcher supports full quick actions and per-branch operations.
- [ ] All CI/local gates pass (`check-i18n.py`, `cargo fmt --check`, `cargo clippy -D warnings`, full `cargo test`, and L3 `--verify-ui`).
