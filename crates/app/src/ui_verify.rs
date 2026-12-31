// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::app_theme::{apply_intui_locale, init_intui_theme_and_fonts};
use crate::assets::GraftAssets;
use crate::config::{AppSettings, AppState, load_or_default_settings, load_or_default_state};
use crate::workbench::{
    ContextMenuTarget, DiffContent, DiffStagedScope, DiffViewMode, GraftWindow, LogColumn,
    PendingConfirm, PendingResetModal, PendingTextPrompt,
};
use anyhow::{Context as _, Result, anyhow};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::{Root, TitleBar};
use gpui_kit::*;
use graft_agent_manager::presets::AgentPreset;
use graft_agent_manager::state::AgentState;
use graft_agent_manager::{AgentLaunchSpec, ManagedAgent};
use graft_i18n::AppLocale;
use graft_theme_intui::IntUiMode;
use graft_ui_shell::{
    ActivePane, BottomPanel, GitLogPlacement, RightPanel, ToolPanel, WorkspaceMode,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

/// Rich deterministic Git repository fixture for L3 live GPUI tests & L4 PNG captures.
pub struct CaptureFixture {
    pub _root: TempDir,
    pub main_repo: PathBuf,
    pub _linked_worktree: PathBuf,
    pub settings_path: PathBuf,
    pub state_path: PathBuf,
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.env("LC_ALL", "C");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
        cmd.args(["-c", "core.longpaths=true"]);
    }
    let out = cmd
        .args(args)
        .current_dir(dir)
        .output()
        .with_context(|| format!("failed to spawn git {args:?}"))?;
    if !out.status.success() {
        return Err(anyhow!(
            "git {:?} failed in {}: {}",
            args,
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_hash_object(repo: &Path, content: &str) -> Result<String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = Command::new("git");
    cmd.env("LC_ALL", "C");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .args(["hash-object", "-w", "--stdin"])
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(content.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git hash-object failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_update_index_info(repo: &Path, lines: &str) -> Result<()> {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = Command::new("git");
    cmd.env("LC_ALL", "C");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .args(["update-index", "--index-info"])
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(lines.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "git update-index --index-info failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

pub fn build_capture_fixture_repo() -> Result<CaptureFixture> {
    let root = tempfile::tempdir()?;
    let main_repo = root.path().join("graft-demo");
    let linked_worktree = root.path().join("graft-demo-wt-review");
    let settings_path = root.path().join("settings.json");
    let state_path = root.path().join("state.json");
    fs::create_dir_all(main_repo.join("src"))?;
    fs::create_dir_all(main_repo.join("web"))?;

    run_git(&main_repo, &["init", "-b", "main"])?;
    run_git(&main_repo, &["config", "user.name", "Ada Lovelace"])?;
    run_git(&main_repo, &["config", "user.email", "ada@graft.dev"])?;

    // Commit 1: Initial repository scaffold
    fs::write(
        main_repo.join("Cargo.toml"),
        "[package]\nname = \"graft-demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    fs::write(
        main_repo.join("src/engine.rs"),
        r#"// Core diff and cache engine
pub struct DiffEngine {
    max_lines: usize,
    ignore_whitespace: bool,
}

impl DiffEngine {
    pub fn new(max_lines: usize) -> Self {
        Self {
            max_lines,
            ignore_whitespace: false,
        }
    }

    pub fn format_header(&self, file_path: &str, hunks: usize) -> String {
        format!("Diff({file_path}): {hunks} hunk(s), cap={}", self.max_lines)
    }
}
"#,
    )?;
    fs::write(
        main_repo.join("web/app.ts"),
        r#"export interface PanelState {
  active: string;
  density: "default" | "compact";
  worktreeCount: number;
}

export function formatTitle(state: PanelState): string {
  return `Graft (${state.worktreeCount} worktrees) — ${state.active}`;
}
"#,
    )?;
    fs::write(
        main_repo.join("src/conflict_demo.rs"),
        r#"// Conflict resolution demo module
pub const DEFAULT_PORT: u16 = 8080;

pub fn resolve_endpoint(host: &str) -> String {
    format!("http://{host}:{DEFAULT_PORT}/v1")
}

pub fn max_workers() -> usize {
    4
}
"#,
    )?;
    run_git(&main_repo, &["add", "."])?;
    run_git(
        &main_repo,
        &["commit", "-m", "chore: scaffold demo workspace"],
    )?;

    // Commit 2 on main: add changes module
    fs::write(
        main_repo.join("src/changes.rs"),
        r#"#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Indeterminate,
    Checked,
}

pub fn summarize_staged(staged: usize, total: usize) -> CheckState {
    match (staged, total) {
        (0, _) => CheckState::Unchecked,
        (s, t) if s == t => CheckState::Checked,
        _ => CheckState::Indeterminate,
    }
}
"#,
    )?;
    run_git(&main_repo, &["add", "src/changes.rs"])?;
    run_git(
        &main_repo,
        &["commit", "-m", "feat(changes): add tri-state staging model"],
    )?;

    // Side branch `fix/diff-gutter` for realistic 2-lane DAG + merge ring
    run_git(&main_repo, &["checkout", "-b", "fix/diff-gutter"])?;
    fs::write(
        main_repo.join("src/gutter.rs"),
        r#"/// Smooth cubic Bezier band connecting side-pane line spans.
pub struct RibbonBand {
    pub src_y0: f32,
    pub src_y1: f32,
    pub dst_y0: f32,
    pub dst_y1: f32,
}

impl RibbonBand {
    pub fn midpoint(x0: f32, x1: f32) -> f32 {
        x0 + (x1 - x0) * 0.5
    }
}
"#,
    )?;
    run_git(&main_repo, &["add", "src/gutter.rs"])?;
    run_git(
        &main_repo,
        &["commit", "-m", "fix(merge): refine Bezier gutter geometry"],
    )?;

    // Feature branch `feat/intui-redesign` from main
    run_git(&main_repo, &["checkout", "main"])?;
    run_git(&main_repo, &["checkout", "-b", "feat/intui-redesign"])?;
    fs::write(
        main_repo.join("src/workbench.rs"),
        r#"pub const TOOLBAR_HEIGHT_PX: f32 = 38.0;
pub const STRIPE_WIDTH_PX: f32 = 40.0;
pub const STATUS_BAR_HEIGHT_PX: f32 = 25.0;

pub fn accent_hex() -> u32 {
    0x3574F0
}
"#,
    )?;
    run_git(&main_repo, &["add", "src/workbench.rs"])?;
    run_git(
        &main_repo,
        &[
            "commit",
            "-m",
            "feat(shell): adopt JetBrains Int UI chrome tokens",
        ],
    )?;

    // Merge `fix/diff-gutter` into `feat/intui-redesign` (creates hollow merge commit ring)
    run_git(
        &main_repo,
        &[
            "merge",
            "--no-ff",
            "fix/diff-gutter",
            "-m",
            "Merge branch 'fix/diff-gutter' into feat/intui-redesign",
        ],
    )?;

    // Commit 6: Syntax highlighting cache
    fs::write(
        main_repo.join("src/engine.rs"),
        r#"// Core diff and cache engine
pub struct DiffEngine {
    max_lines: usize,
    ignore_whitespace: bool,
    word_diff: bool,
}

impl DiffEngine {
    pub fn new(max_lines: usize) -> Self {
        Self {
            max_lines,
            ignore_whitespace: false,
            word_diff: true,
        }
    }

    pub fn format_header(&self, file_path: &str, hunks: usize) -> String {
        format!(
            "Diff({file_path}): {hunks} hunk(s), cap={}, word={}",
            self.max_lines, self.word_diff
        )
    }
}
"#,
    )?;
    run_git(&main_repo, &["add", "src/engine.rs"])?;
    run_git(
        &main_repo,
        &[
            "commit",
            "-m",
            "feat(diff): enable word-level inline diff and syntax cache",
        ],
    )?;

    // Tag on HEAD so Branches panel and Branch Picker tag loading can be verified end-to-end
    run_git(&main_repo, &["tag", "v0.1.0-fixture"])?;

    // Linked worktree on `review/v2-polish`
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "review/v2-polish",
            linked_worktree.to_string_lossy().as_ref(),
            "main",
        ],
    )?;

    // 1. Partially staged MM file (`src/engine.rs`): stage first edit, then modify again in working tree
    fs::write(
        main_repo.join("src/engine.rs"),
        r#"// Core diff and cache engine (Int UI Islands)
pub struct DiffEngine {
    max_lines: usize,
    ignore_whitespace: bool,
    word_diff: bool,
    syntax_cache_enabled: bool,
}

impl DiffEngine {
    pub fn new(max_lines: usize) -> Self {
        Self {
            max_lines,
            ignore_whitespace: false,
            word_diff: true,
            syntax_cache_enabled: true,
        }
    }

    pub fn format_header(&self, file_path: &str, hunks: usize) -> String {
        format!(
            "Diff({file_path}): {hunks} hunk(s), cap={}, word={}",
            self.max_lines, self.word_diff
        )
    }
}
"#,
    )?;
    run_git(&main_repo, &["add", "src/engine.rs"])?;
    fs::write(
        main_repo.join("src/engine.rs"),
        r#"// Core diff and cache engine (Int UI Islands + Word Diff)
pub struct DiffEngine {
    max_lines: usize,
    ignore_whitespace: bool,
    word_diff: bool,
    syntax_cache_enabled: bool,
}

impl DiffEngine {
    pub fn new(max_lines: usize) -> Self {
        Self {
            max_lines,
            ignore_whitespace: true,
            word_diff: true,
            syntax_cache_enabled: true,
        }
    }

    pub fn format_header(&self, file_path: &str, hunks: usize) -> String {
        let mode = if self.ignore_whitespace { "ws-off" } else { "exact" };
        format!(
            "IntUI Diff({file_path}): {hunks} hunk(s) [{mode}], cap={}",
            self.max_lines
        )
    }
}
"#,
    )?;

    // 2. Staged-only file (`src/changes.rs`)
    fs::write(
        main_repo.join("src/changes.rs"),
        r#"#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Indeterminate,
    Checked,
}

pub fn summarize_staged(staged: usize, total: usize) -> CheckState {
    if total == 0 || staged == 0 {
        return CheckState::Unchecked;
    }
    if staged >= total {
        CheckState::Checked
    } else {
        CheckState::Indeterminate
    }
}
"#,
    )?;
    run_git(&main_repo, &["add", "src/changes.rs"])?;

    // 3. Unstaged TypeScript file (`web/app.ts`)
    fs::write(
        main_repo.join("web/app.ts"),
        r#"export interface PanelState {
  active: string;
  density: "default" | "compact";
  worktreeCount: number;
  accentHex: string;
}

export function formatTitle(state: PanelState): string {
  return `Graft IntUI (${state.worktreeCount} worktrees) — ${state.active}`;
}
"#,
    )?;

    // 4. Untracked file (`src/new_panel.rs`)
    fs::write(
        main_repo.join("src/new_panel.rs"),
        "// New Int UI panel helper\npub const PANEL_RADIUS_PX: f32 = 4.0;\n",
    )?;

    // 5. Real Git 3-way index conflict (`UU src/conflict_demo.rs`) with :1: / :2: / :3: stages
    let base_conflict = r#"// Conflict resolution demo module
pub const DEFAULT_PORT: u16 = 8080;

pub fn resolve_endpoint(host: &str) -> String {
    format!("http://{host}:{DEFAULT_PORT}/v1")
}

pub fn max_workers() -> usize {
    4
}
"#;
    let local_conflict = r#"// Conflict resolution demo module
pub const DEFAULT_PORT: u16 = 8443;

pub fn resolve_endpoint(host: &str) -> String {
    format!("https://{host}:{DEFAULT_PORT}/v2/local")
}

pub fn max_workers() -> usize {
    4
}
"#;
    let remote_conflict = r#"// Conflict resolution demo module
pub const DEFAULT_PORT: u16 = 8080;

pub fn resolve_endpoint(host: &str) -> String {
    format!("https://{host}:{DEFAULT_PORT}/v2/remote")
}

pub fn max_workers() -> usize {
    4
}
"#;
    let h_base = git_hash_object(&main_repo, base_conflict)?;
    let h_local = git_hash_object(&main_repo, local_conflict)?;
    let h_remote = git_hash_object(&main_repo, remote_conflict)?;
    let index_spec = format!(
        "0 0000000000000000000000000000000000000000\tsrc/conflict_demo.rs\n\
         100644 {h_base} 1\tsrc/conflict_demo.rs\n\
         100644 {h_local} 2\tsrc/conflict_demo.rs\n\
         100644 {h_remote} 3\tsrc/conflict_demo.rs\n"
    );
    git_update_index_info(&main_repo, &index_spec)?;
    fs::write(
        main_repo.join("src/conflict_demo.rs"),
        r#"// Conflict resolution demo module
pub const DEFAULT_PORT: u16 = 8443;

pub fn resolve_endpoint(host: &str) -> String {
<<<<<<< HEAD
    format!("https://{host}:{DEFAULT_PORT}/v2/local")
=======
    format!("https://{host}:{DEFAULT_PORT}/v2/remote")
>>>>>>> origin/release-v2
}

pub fn max_workers() -> usize {
    4
}
"#,
    )?;

    Ok(CaptureFixture {
        _root: root,
        main_repo,
        _linked_worktree: linked_worktree,
        settings_path,
        state_path,
    })
}

fn seed_demo_agents_and_console(view: &mut GraftWindow) {
    let main_wt = view.repo_root.clone();
    let second_wt = view
        .workbench
        .worktrees
        .get(1)
        .map(|w| w.path.clone())
        .unwrap_or_else(|| main_wt.clone());

    let mut blocked_agent = ManagedAgent::new(
        "agent-1",
        AgentLaunchSpec {
            name: "Claude Code".to_string(),
            program: "claude".to_string(),
            args: vec!["--worktree".to_string()],
            worktree_path: main_wt,
        },
    );
    blocked_agent.state = AgentState::Blocked;
    blocked_agent.logs.push_chunk(
        "[agent] Scanning crates/app/src/views/diff.rs\n\
         [agent] Found 2 inline diff hunks ready to stage\n\
         [agent] Waiting for confirmation: Apply patch to src/engine.rs? (y/n)\n",
    );

    let mut done_agent = ManagedAgent::new(
        "agent-2",
        AgentLaunchSpec {
            name: "Codex CLI".to_string(),
            program: "codex".to_string(),
            args: vec!["--check".to_string()],
            worktree_path: second_wt,
        },
    );
    done_agent.state = AgentState::Done;
    done_agent.logs.push_chunk(
        "[agent] Checked 134 keys across en.yml and zh-CN.yml\n\
         [agent] All locale keys matched cleanly.\n",
    );

    view.workbench.agents = vec![blocked_agent, done_agent];
    view.agents.selected_id = Some("agent-1".to_string());
    view.record_console_log(
        "git fetch origin --prune".to_string(),
        "From github.com:wwenhao200/graft\n * [up to date] feat/intui-redesign -> origin/feat/intui-redesign".to_string(),
        true,
    );
    view.record_console_log(
        "git status --porcelain=v1 -z".to_string(),
        "5 changed paths (1 conflicted, 1 MM, 1 staged, 1 unstaged, 1 untracked)".to_string(),
        true,
    );
    view.sync_status_bar();
}

#[cfg(target_os = "windows")]
fn extract_native_hwnd(window: &Window) -> Result<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let raw = HasWindowHandle::window_handle(window)
        .map_err(|e| anyhow!("window_handle error: {e}"))?
        .as_raw();
    let RawWindowHandle::Win32(win32) = raw else {
        return Err(anyhow!("expected Win32 window handle"));
    };
    Ok(win32.hwnd.get())
}

#[cfg(not(target_os = "windows"))]
fn extract_native_hwnd(_window: &Window) -> Result<isize> {
    Ok(0)
}

#[cfg(target_os = "windows")]
fn capture_hwnd_png(raw_hwnd: isize, path: &Path) -> Result<()> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);

    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect).context("GetClientRect failed")?;
    }
    let width = (rect.right - rect.left).max(1) as u32;
    let height = (rect.bottom - rect.top).max(1) as u32;

    let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
    unsafe {
        let hdc_window = GetDC(Some(hwnd));
        if hdc_window.is_invalid() {
            return Err(anyhow!("GetDC failed"));
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_window));
        let hbm = CreateCompatibleBitmap(hdc_window, width as i32, height as i32);
        let old = SelectObject(hdc_mem, hbm.into());

        // PW_CLIENTONLY (1) | PW_RENDERFULLCONTENT (2) = 3 captures DXGI/D3D11 client area cleanly
        let ok = PrintWindow(hwnd, hdc_mem, PRINT_WINDOW_FLAGS(3));

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let scanlines = GetDIBits(
            hdc_mem,
            hbm,
            0,
            height,
            Some(bgra.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(Some(hwnd), hdc_window);

        if !ok.as_bool() || scanlines == 0 {
            return Err(anyhow!(
                "PrintWindow/GetDIBits failed (ok={}, scanlines={})",
                ok.as_bool(),
                scanlines
            ));
        }
    }

    // Convert BGRA -> opaque RGBA and verify non-blank pixel content
    let mut rgba = vec![0u8; bgra.len()];
    let mut first_rgb: Option<[u8; 3]> = None;
    let mut varied = false;
    for (src, dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
        let cur = [dst[0], dst[1], dst[2]];
        match first_rgb {
            None => first_rgb = Some(cur),
            Some(f) if f != cur => varied = true,
            _ => {}
        }
    }
    if !varied {
        return Err(anyhow!(
            "captured frame {} is uniform single color ({:?})",
            path.display(),
            first_rgb
        ));
    }

    let img = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| anyhow!("failed to construct RgbaImage"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    img.save(path)
        .with_context(|| format!("failed to save PNG to {}", path.display()))?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn capture_hwnd_png(_raw_hwnd: isize, path: &Path) -> Result<()> {
    Err(anyhow!(
        "PNG screenshot capture ({}) is implemented on Windows PrintWindow",
        path.display()
    ))
}

fn synth_key(key: &str, key_char: Option<&str>, shift: bool, ctrl: bool) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers {
                control: ctrl,
                shift,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        },
        is_held: false,
        prefer_character_input: false,
    }
}

fn dispatch_move(window: &mut Window, cx: &mut App, x: f32, y: f32) {
    let _ = window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(x), px(y)),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
        cx,
    );
}

fn dispatch_click(window: &mut Window, cx: &mut App, x: f32, y: f32, button: MouseButton) {
    let pos = point(px(x), px(y));
    let _ = window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: pos,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    let _ = window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: pos,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
        cx,
    );
}

fn dispatch_scroll(window: &mut Window, cx: &mut App, x: f32, y: f32, dx: f32, dy: f32) {
    let _ = window.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position: point(px(x), px(y)),
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::default(),
        }),
        cx,
    );
}

/// Runs all 16 L3 live GPUI interaction checks inside a real `Root` + `GraftWindow` event loop
/// and optionally captures 8 pixel-accurate 1440x900 PNGs into `capture_dir`.
pub fn run_ui_verification(capture_dir: Option<PathBuf>) -> Result<()> {
    let fixture = build_capture_fixture_repo()?;
    let main_repo = fixture.main_repo.clone();
    let second_repo_check = fixture._linked_worktree.clone();
    let settings_path = fixture.settings_path.clone();
    let state_path = fixture.state_path.clone();

    let settings = AppSettings {
        theme_mode: IntUiMode::Dark,
        locale: AppLocale::En,
        auto_check_updates: false,
        ..Default::default()
    };
    let state = AppState::default();

    let outcome: Arc<Mutex<Option<Result<()>>>> = Arc::new(Mutex::new(None));
    let outcome_inner = Arc::clone(&outcome);

    gpui_kit::application()
        .with_assets(GraftAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            init_intui_theme_and_fonts(IntUiMode::Dark, AppLocale::En, cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1440.0), px(900.0)),
                    cx,
                ))),
                ..TitleBar::window_options()
            };

            let outcome_win = Arc::clone(&outcome_inner);
            let capture_dir = capture_dir.clone();

            gpui_kit::open_window(options, cx, move |window, cx| {
                let view = cx.new(|cx| {
                    GraftWindow::new(
                        Some(main_repo.clone()),
                        settings_path.clone(),
                        state_path.clone(),
                        settings.clone(),
                        state.clone(),
                        window,
                        cx,
                    )
                });
                let root = cx.new(|cx| Root::new(view.clone(), window, cx));

                let handle = window.window_handle();
                let view_task = view.clone();
                let settings_path_check = settings_path.clone();
                let state_path_check = state_path.clone();
                let main_repo_check = main_repo.clone();

                cx.spawn(async move |cx| {
                    let result: Result<()> = async {
                        // Helper: wait briefly for async git load & D3D11 frame presentation
                        async fn settle(ms: u64, cx: &AsyncApp) {
                            cx.background_executor().timer(Duration::from_millis(ms)).await;
                        }

                        settle(450, cx).await;

                        // Wait until initial repo load finishes (up to 3s)
                        for _ in 0..30 {
                            let loaded = view_task.read_with(cx, |v, _| {
                                !v.is_loading && !v.workbench.commits.is_empty()
                            });
                            if loaded {
                                break;
                            }
                            settle(100, cx).await;
                        }

                        // Seed demo agents & console logs and open Commit left dock + select head commit
                        let head_oid = handle
                            .update(cx, |_, window, cx| {
                                view_task.update(cx, |v, cx| {
                                    seed_demo_agents_and_console(v);
                                    v.shell.active_left_panel = Some(ToolPanel::Commit);
                                    v.shell.set_active_pane(ActivePane::CommitLog);
                                    v.focus_handle.focus(window, cx);
                                    let oid = v.workbench.commits.first().map(|c| c.oid.clone());
                                    if let Some(ref o) = oid {
                                        v.select_commit(o.clone(), cx);
                                    }
                                    oid
                                })
                            })?
                            .ok_or_else(|| anyhow!("fixture commits empty"))?;

                        settle(350, cx).await;

                        let native_hwnd = handle.update(cx, |_, window, _| extract_native_hwnd(window))??;

                        // Capture 01: Dark + English + MainCenter (DAG + Commit Inspector + Diff + Changes)
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(native_hwnd, &dir.join("01-dark-en-main.png"))?;
                        }

                        // === L3 Scenario 0 (Fail-Fast Gate): Commit Panel 5,000-File Scroll, Render & Cache-Stability Performance Gate ===
                        // Runs FIRST before all other scenarios: if Commit panel virtualization, cache stability,
                        // memory footprint, or interactive scroll latency regresses, abort immediately.
                        {
                            use graft_git_core::pool::{ChangeKind, FileStatusEntry};
                            use std::time::Instant;

                            // Pause FS auto-refresh and drain any in-flight reload before mounting
                            // synthetic 5,000 entries so background status updates cannot race the gate.
                            let saved_auto_refresh = handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, _| {
                                    let prev = v.settings.auto_refresh;
                                    v.settings.auto_refresh = false;
                                    prev
                                })
                            })?;
                            settle(280, cx).await;
                            for _ in 0..20 {
                                let loading = handle.update(cx, |_, _, cx| {
                                    view_task.read_with(cx, |v, _| v.is_loading)
                                })?;
                                if !loading {
                                    break;
                                }
                                settle(50, cx).await;
                            }

                            let (
                                saved_wt_path,
                                saved_entries,
                                saved_checked,
                                saved_known,
                                saved_tree_view,
                                saved_commit_msg,
                                key_before,
                                cache_ptr_before,
                            ) = handle.update(cx, |_, window, cx| {
                                view_task.update(cx, |v, cx| {
                                    let wt_path = v
                                        .workbench
                                        .active_worktree()
                                        .map(|w| w.path.clone())
                                        .ok_or_else(|| anyhow!("no active worktree for Commit perf gate"))?;
                                    let saved_entries = v
                                        .workbench
                                        .active_context()
                                        .map(|c| c.status_entries.clone())
                                        .unwrap_or_default();
                                    let saved_checked = v.changes_tree.checked_paths.clone();
                                    let saved_known = v.changes_tree.known_status_paths.clone();
                                    let saved_tree_view = v.state.changes_tree_view;
                                    let saved_commit_msg =
                                        v.commit_composer.input.read(cx).value().to_string();

                                    // Inject 5,000 synthetic changed/untracked files across 75 directories.
                                    let mut synth = Vec::with_capacity(5_000);
                                    for i in 0..2_500 {
                                        synth.push(FileStatusEntry {
                                            path: format!(
                                                "crates/pkg_{}/src/sub_{}/file_{i}.rs",
                                                i % 50,
                                                i % 5
                                            ),
                                            original_path: None,
                                            staged: None,
                                            unstaged: Some(ChangeKind::Modified),
                                        });
                                    }
                                    for i in 0..2_500 {
                                        synth.push(FileStatusEntry {
                                            path: format!("docs/dir_{}/note_{i}.md", i % 25),
                                            original_path: None,
                                            staged: None,
                                            unstaged: Some(ChangeKind::Untracked),
                                        });
                                    }

                                    v.shell.active_left_panel = Some(ToolPanel::Commit);
                                    v.commit_composer.panel_tab = 0;
                                    v.state.changes_tree_view = true;
                                    v.workbench.update_worktree_status(wt_path.clone(), synth);
                                    v.changes_tree.status_rev = v.changes_tree.status_rev.wrapping_add(1);
                                    v.sync_commit_checked_paths();

                                    let t_build = Instant::now();
                                    v.ensure_changes_flat_cache();
                                    let build_ms = t_build.elapsed().as_millis();
                                    let row_count = v.changes_tree.flat_cache.rows.len();
                                    let heap_bytes = v.changes_tree.flat_cache.estimated_heap_bytes();
                                    if row_count <= 5_000 {
                                        return Err(anyhow!(
                                            "Commit perf gate: expected >5000 virtual rows in tree mode, got {row_count}"
                                        ));
                                    }
                                    if build_ms >= 500 {
                                        return Err(anyhow!(
                                            "Commit perf gate: 5k-file tree cache build took {build_ms}ms (budget < 500ms)"
                                        ));
                                    }
                                    if heap_bytes >= 2 * 1024 * 1024 {
                                        return Err(anyhow!(
                                            "Commit perf gate: 5k-file ChangesFlatCache heap {heap_bytes} bytes (budget < 2 MiB)"
                                        ));
                                    }
                                    let key_before = v.changes_tree.cache_key.clone();
                                    let cache_ptr = Arc::as_ptr(&v.changes_tree.flat_cache) as usize;
                                    cx.notify();
                                    let _ = window;
                                    Ok((
                                        wt_path,
                                        saved_entries,
                                        saved_checked,
                                        saved_known,
                                        saved_tree_view,
                                        saved_commit_msg,
                                        key_before,
                                        cache_ptr,
                                    ))
                                })
                            })??;

                            // Let GPUI perform initial layout/prepaint/paint of the 5,000-file virtualized list.
                            settle(120, cx).await;

                            // Drive 20 real scroll events, 10 hover moves, 5 checkbox toggles, and 5 commit message edits.
                            let mut active_dispatch_ms = 0u128;
                            for burst in 0..4usize {
                                let t_burst = Instant::now();
                                handle.update(cx, |_, window, cx| {
                                    for step in 0..5usize {
                                        let dy = if (burst + step) % 2 == 0 {
                                            -180.0
                                        } else {
                                            -90.0
                                        };
                                        dispatch_scroll(window, cx, 160.0, 220.0, 0.0, dy);
                                    }
                                    for h in 0..3usize {
                                        dispatch_move(
                                            window,
                                            cx,
                                            155.0,
                                            140.0 + ((burst * 3 + h) % 8) as f32 * 24.0,
                                        );
                                    }
                                    view_task.update(cx, |v, cx| {
                                        let target_path = format!(
                                            "crates/pkg_{}/src/sub_{}/file_{burst}.rs",
                                            burst % 50,
                                            burst % 5
                                        );
                                        v.toggle_commit_file_checked(target_path, cx);
                                        v.commit_composer.input.update(cx, |ed, cx| {
                                            ed.set_value(
                                                format!("perf check burst {burst}"),
                                                window,
                                                cx,
                                            );
                                        });
                                    });
                                })?;
                                active_dispatch_ms += t_burst.elapsed().as_millis();
                                settle(20, cx).await;
                            }

                            // Verify ZERO cache rebuilds during scroll/hover/checkbox/typing and latency within budget.
                            handle.update(cx, |_, window, cx| {
                                view_task.update(cx, |v, cx| {
                                    let cache_ptr_after =
                                        Arc::as_ptr(&v.changes_tree.flat_cache) as usize;
                                    if cache_ptr_after != cache_ptr_before {
                                        let entries_len = v
                                            .workbench
                                            .active_context()
                                            .map(|c| c.status_entries.len())
                                            .unwrap_or(0);
                                        return Err(anyhow!(
                                            "Commit perf gate: ChangesFlatCache was rebuilt during scroll/hover/checkbox/typing! before={key_before:?}, after={:?}, entries_len={entries_len}",
                                            v.changes_tree.cache_key
                                        ));
                                    }
                                    if active_dispatch_ms >= 1_500 {
                                        return Err(anyhow!(
                                            "Commit perf gate: 5k-file interactive scroll/hover/checkbox/typing took {active_dispatch_ms}ms (budget < 1500ms)"
                                        ));
                                    }

                                    // Verify Tree -> Flat switch invalidates cache cleanly and jumping to row 5000 works.
                                    v.toggle_changes_tree_view(cx);
                                    v.ensure_changes_flat_cache();
                                    let flat_ptr = Arc::as_ptr(&v.changes_tree.flat_cache) as usize;
                                    if flat_ptr == cache_ptr_before
                                        || v.changes_tree.flat_cache.rows.len() != 5_002
                                    {
                                        return Err(anyhow!(
                                            "Commit perf gate: toggling tree->flat did not rebuild 5002 flat rows (got {})",
                                            v.changes_tree.flat_cache.rows.len()
                                        ));
                                    }
                                    v.changes_tree.scroll_handle
                                        .scroll_to_item(5_000, ScrollStrategy::Center);
                                    let _ = window;
                                    Ok(())
                                })
                            })??;
                            settle(40, cx).await;

                            // Restore exact fixture state cleanly before Scenarios 1..17.
                            handle.update(cx, |_, window, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.state.changes_tree_view = saved_tree_view;
                                    v.settings.auto_refresh = saved_auto_refresh;
                                    v.workbench
                                        .update_worktree_status(saved_wt_path, saved_entries);
                                    v.changes_tree.checked_paths = saved_checked;
                                    v.changes_tree.known_status_paths = saved_known;
                                    v.commit_composer.input.update(cx, |ed, cx| {
                                        ed.set_value(saved_commit_msg, window, cx);
                                    });
                                    v.changes_tree.status_rev = v.changes_tree.status_rev.wrapping_add(1);
                                    v.ensure_changes_flat_cache();
                                    v.changes_tree.scroll_handle
                                        .scroll_to_item(0, ScrollStrategy::Top);
                                    cx.notify();
                                    if v.changes_tree.flat_cache.rows.len() >= 100 {
                                        return Err(anyhow!(
                                            "Commit perf gate: fixture restore did not shrink cache (rows={})",
                                            v.changes_tree.flat_cache.rows.len()
                                        ));
                                    }
                                    Ok(())
                                })
                            })??;
                            settle(60, cx).await;
                        }

                        // === L3 Scenario 1: Hot-switch Theme (Dark <-> Light) and Locale (en <-> zh-CN) ===
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.set_theme_mode(IntUiMode::Light, cx);
                                v.shell.active_left_panel = Some(ToolPanel::Worktrees);
                                cx.notify();
                            });
                            if Theme::global(cx).mode != ThemeMode::Light {
                                return Err(anyhow!("expected ThemeMode::Light after hot-switch"));
                            }
                            Ok::<(), anyhow::Error>(())
                        })??;
                        settle(280, cx).await;

                        // Capture 02: Light + English + MainCenter + Worktrees dock
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(native_hwnd, &dir.join("02-light-en-main.png"))?;
                        }

                        // Switch back to Dark + Chinese zh-CN and verify gpui-component locale sync
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.set_theme_mode(IntUiMode::Dark, cx);
                                v.set_locale(AppLocale::ZhCn, window, cx);
                                v.shell.active_left_panel = Some(ToolPanel::Commit);
                                cx.notify();
                            });
                            if Theme::global(cx).mode != ThemeMode::Dark {
                                return Err(anyhow!("expected ThemeMode::Dark after restore"));
                            }
                            if graft_i18n::translate("toolbar.commit") != "提交" {
                                return Err(anyhow!("expected graft_i18n ZhCn translation"));
                            }
                            let gpui_loc = gpui_kit::component::locale().to_string();
                            if gpui_loc != "zh-CN" {
                                return Err(anyhow!(
                                    "expected gpui-component locale zh-CN, got {gpui_loc}"
                                ));
                            }
                            Ok::<(), anyhow::Error>(())
                        })??;
                        settle(280, cx).await;

                        // Capture 03: Dark + zh-CN + MainCenter (CJK typography audit)
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(native_hwnd, &dir.join("03-dark-zh-main.png"))?;
                        }

                        // Restore English
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| v.set_locale(AppLocale::En, window, cx));
                            apply_intui_locale(AppLocale::En);
                            if &*gpui_kit::component::locale() != "en" {
                                return Err(anyhow!("expected gpui-component locale en"));
                            }
                            Ok::<(), anyhow::Error>(())
                        })??;

                        // === L3 Scenario 2: Tri-stripe docks + MainCenter <-> BottomDock placement ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.set_git_log_placement(GitLogPlacement::BottomDock, cx);
                                if v.shell.active_bottom_panel != Some(BottomPanel::GitLog) {
                                    return Err(anyhow!(
                                        "expected BottomPanel::GitLog in BottomDock mode"
                                    ));
                                }
                                if v.shell.active_right_panel == Some(RightPanel::Diff) {
                                    return Err(anyhow!(
                                        "RightPanel::Diff must collapse in BottomDock mode"
                                    ));
                                }
                                v.diff_opts.view_mode = DiffViewMode::SideBySide;
                                v.select_working_file(
                                    "src/engine.rs".to_string(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                                Ok(())
                            })
                        })??;
                        settle(350, cx).await;

                        // Capture 04: Dark + BottomDock Git Log + wide Side-by-Side MM Diff
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(native_hwnd, &dir.join("04-dark-en-bottom-diff.png"))?;
                        }

                        // Verify BottomDock select_commit activates ActivePane::BottomDock(GitLog)
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.select_commit(head_oid.clone(), cx);
                                if v.shell.active_pane
                                    != ActivePane::BottomDock(BottomPanel::GitLog)
                                {
                                    return Err(anyhow!(
                                        "BottomDock select_commit must activate BottomDock(GitLog)"
                                    ));
                                }
                                Ok(())
                            })
                        })??;

                        // Verify staging a hunk on MM file automatically refreshes open Diff without re-clicking
                        let initial_hunk_count = handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.select_working_file(
                                    "src/engine.rs".to_string(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                            });
                            Ok::<(), anyhow::Error>(())
                        })?;
                        let _ = initial_hunk_count;
                        for _ in 0..20 {
                            settle(100, cx).await;
                            let ready = handle.update(cx, |_, _, cx| {
                                view_task.read_with(cx, |v, _| {
                                    matches!(
                                        &v.diff_data.source,
                                        crate::workbench::DiffSource::WorkingFile {
                                            path,
                                            scope: DiffStagedScope::Unstaged,
                                            ..
                                        } if path == "src/engine.rs"
                                    ) && matches!(&v.diff_data.content, DiffContent::Hunks(h) if !h.is_empty())
                                })
                            })?;
                            if ready {
                                break;
                            }
                        }

                        let hunks_before = handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                let (count, first_hunk) = match &v.diff_data.content {
                                    DiffContent::Hunks(h) => (h.len(), h.first().cloned()),
                                    _ => (0, None),
                                };
                                let hunk = first_hunk
                                    .ok_or_else(|| anyhow!("expected unstaged hunk in src/engine.rs"))?;
                                v.action_stage_hunk("src/engine.rs".to_string(), hunk, cx);
                                Ok::<usize, anyhow::Error>(count)
                            })
                        })??;
                        let mut refreshed_after_stage = false;
                        let mut hunks_after = hunks_before;
                        let mut stage_status = String::new();
                        for _ in 0..20 {
                            settle(100, cx).await;
                            let (cur, transitioned_to_staged, st) = handle.update(cx, |_, _, cx| {
                                view_task.read_with(cx, |v, _| {
                                    let count = match &v.diff_data.content {
                                        DiffContent::Hunks(h) => h.len(),
                                        _ => 0,
                                    };
                                    let to_staged = matches!(
                                        &v.diff_data.source,
                                        crate::workbench::DiffSource::WorkingFile {
                                            scope: DiffStagedScope::Staged,
                                            has_both_staged_and_unstaged: false,
                                            ..
                                        }
                                    );
                                    (count, to_staged, v.status_message.clone())
                                })
                            })?;
                            hunks_after = cur;
                            stage_status = st;
                            if hunks_after < hunks_before || transitioned_to_staged {
                                refreshed_after_stage = true;
                                break;
                            }
                        }
                        if !refreshed_after_stage {
                            return Err(anyhow!(
                                "Diff did not refresh after action_stage_hunk (before={hunks_before}, after={hunks_after}, status={stage_status:?})"
                            ));
                        }

                        // Switch back to MainCenter and open Agents + Agent Logs + Git Console for Capture 08
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.set_git_log_placement(GitLogPlacement::MainCenter, cx);
                                if v.shell.active_right_panel != Some(RightPanel::Diff) {
                                    return Err(anyhow!(
                                        "expected RightPanel::Diff restored in MainCenter"
                                    ));
                                }
                                v.shell.active_left_panel = Some(ToolPanel::Agents);
                                v.shell.active_right_panel = Some(RightPanel::AgentLogs);
                                v.shell.active_bottom_panel = Some(BottomPanel::Console);
                                cx.notify();
                                Ok(())
                            })
                        })??;
                        settle(250, cx).await;

                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("08-dark-en-agents-console.png"),
                            )?;
                        }

                        // === Agents + Interactive Terminal UI Automation (Crash-Prevention) ===
                        // 1. Open and dismiss the `+` agent launcher popover via Escape
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.toggle_terminal_launcher(120.0, 80.0, cx);
                                if !v.terminal_launcher.open {
                                    return Err(anyhow!(
                                        "expected terminal launcher popover to open"
                                    ));
                                }
                                v.focus_handle.focus(window, cx);
                                Ok(())
                            })
                        })??;
                        settle(120, cx).await;

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(
                                    &synth_key("escape", None, false, false),
                                    window,
                                    cx,
                                );
                                if v.terminal_launcher.open {
                                    return Err(anyhow!(
                                        "Escape must dismiss terminal launcher popover"
                                    ));
                                }
                                Ok(())
                            })
                        })??;

                        // 2. Launch a real interactive Terminal tab from Agents (async off-UI spawn),
                        //    stream PTY output, render paint-time resize observer, test BottomDock switch,
                        //    and close cleanly without blocking or re-entering GPUI App borrow.
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.launch_terminal_tab(
                                    graft_agent_manager::presets::AgentPreset::Terminal,
                                    window,
                                    cx,
                                );
                            });
                        })?;
                        let mut launched_tab_id: Option<String> = None;
                        for _ in 0..30 {
                            settle(100, cx).await;
                            let found = handle.update(cx, |_, _, cx| {
                                view_task.read_with(cx, |v, _| {
                                    v.center_tabs.terminals.last().map(|t| {
                                        (t.id.clone(), v.center_tabs.active.clone())
                                    })
                                })
                            })?;
                            if let Some((id, active)) = found {
                                if active != crate::workbench::CenterTab::Terminal(id.clone()) {
                                    return Err(anyhow!(
                                        "expected active_center_tab to switch to Terminal({id}), got {active:?}"
                                    ));
                                }
                                launched_tab_id = Some(id);
                                break;
                            }
                        }
                        let launched_tab_id = launched_tab_id.ok_or_else(|| {
                            anyhow!("expected launched terminal tab in open_terminal_tabs")
                        })?;
                        settle(300, cx).await;

                        // Send input to live PTY and verify BottomDock layout renders Terminal without crash
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                if let Some(tab) = v
                                    .center_tabs.terminals
                                    .iter()
                                    .find(|t| t.id == launched_tab_id)
                                {
                                    tab.write_bytes(b"echo graft-ui-verify\r", cx);
                                }
                                v.set_git_log_placement(GitLogPlacement::BottomDock, cx);
                                cx.notify();
                                Ok::<(), anyhow::Error>(())
                            })
                        })??;
                        settle(250, cx).await;

                        // Restore MainCenter and close the terminal tab cleanly
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.set_git_log_placement(GitLogPlacement::MainCenter, cx);
                                v.close_center_terminal_tab(&launched_tab_id, cx);
                                if !v.center_tabs.terminals.is_empty() {
                                    return Err(anyhow!(
                                        "expected open_terminal_tabs to be empty after close"
                                    ));
                                }
                                if v.center_tabs.active != crate::workbench::CenterTab::GitLog {
                                    return Err(anyhow!(
                                        "expected active_center_tab to return to GitLog after closing last terminal"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(150, cx).await;

                        // Restore standard MainCenter workspace for Scenarios 3-5
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.shell.active_left_panel = Some(ToolPanel::Commit);
                                v.shell.active_right_panel = Some(RightPanel::Diff);
                                v.shell.active_bottom_panel = None;
                                v.diff_opts.view_mode = DiffViewMode::Unified;
                                v.select_commit(head_oid.clone(), cx);
                            });
                        })?;
                        settle(220, cx).await;

                        // === L3 Scenario 3: ActivePane switching preserves selection (Selected-Active vs Selected-Inactive) ===
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                if v.shell.active_pane != ActivePane::CommitLog {
                                    return Err(anyhow!("expected ActivePane::CommitLog"));
                                }
                                v.shell
                                    .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
                                if v.shell.active_pane == ActivePane::CommitLog {
                                    return Err(anyhow!("active_pane should have switched"));
                                }
                                if v.commit_selection.selected_oid.as_deref() != Some(head_oid.as_str()) {
                                    return Err(anyhow!(
                                        "selected_commit_oid must persist across pane switch"
                                    ));
                                }
                                cx.notify();
                                Ok(())
                            })
                        })??;

                        // === L3 Scenario 4: Speed Search filters lists & never hijacks focused text input ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.shell.set_active_pane(ActivePane::CommitLog);
                                v.focus_handle.focus(window, cx);
                                for ch in ["f", "i", "x"] {
                                    v.handle_key_down(&synth_key(ch, Some(ch), false, false), window, cx);
                                }
                                if !v.shell.speed_search.active || v.shell.speed_search.query != "fix" {
                                    return Err(anyhow!(
                                        "expected active Speed Search 'fix', got {:?}",
                                        v.shell.speed_search
                                    ));
                                }
                                // Escape clears Speed Search
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.shell.speed_search.active {
                                    return Err(anyhow!("Escape must dismiss Speed Search"));
                                }

                                // Focus Commit Textarea -> printable chars must NOT trigger Speed Search
                                v.commit_composer.input.read(cx).focus_handle(cx).focus(window, cx);
                                v.handle_key_down(&synth_key("a", Some("a"), false, false), window, cx);
                                if v.shell.speed_search.active {
                                    return Err(anyhow!(
                                        "Speed Search must never hijack focused text input"
                                    ));
                                }
                                v.focus_handle.focus(window, cx);

                                // Pointer-drag Git Log column resize + reset verification
                                let default_author_w = AppState::default().log_col_author_px;
                                let before_author_w = v.state.log_col_author_px;
                                v.start_log_column_drag(LogColumn::Author, 900.0, cx);
                                v.update_log_column_drag(860.0, cx);
                                v.finish_log_column_drag(cx);
                                if v.state.log_col_author_px != before_author_w + 40 {
                                    return Err(anyhow!(
                                        "expected Author column width {}, got {}",
                                        before_author_w + 40,
                                        v.state.log_col_author_px
                                    ));
                                }
                                v.reset_log_column_width(LogColumn::Author, cx);
                                if v.state.log_col_author_px != default_author_w {
                                    return Err(anyhow!(
                                        "expected Author column reset to {}, got {}",
                                        default_author_w,
                                        v.state.log_col_author_px
                                    ));
                                }

                                // Open +N ref-overflow popover on multi-ref commit for Capture 12
                                let multi_ref_oid = v
                                    .workbench
                                    .commits
                                    .iter()
                                    .find(|c| {
                                        let short: String = c.oid.chars().take(7).collect();
                                        v.workbench
                                            .branches
                                            .iter()
                                            .filter(|b| b.short_oid == short)
                                            .count()
                                            > 1
                                    })
                                    .map(|c| c.oid.clone())
                                    .ok_or_else(|| {
                                        anyhow!("expected a multi-ref commit in fixture")
                                    })?;
                                v.commit_log_filter.ref_overflow_oid = Some(multi_ref_oid);
                                cx.notify();
                                Ok(())
                            })
                        })??;
                        settle(220, cx).await;

                        // Capture 12: Git Log +N Ref Overflow Popover
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("12-dark-en-ref-overflow.png"),
                            )?;
                        }

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.commit_log_filter.ref_overflow_oid.is_some() {
                                    return Err(anyhow!("Escape failed to close ref-overflow popover"));
                                }
                                Ok(())
                            })
                        })??;

                        // === L3 Scenario 5: Branch/Worktree popover, Search Everywhere (double-Shift), Settings persistence & topmost Esc ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.toggle_branch_picker(window, cx);
                                if !v.branch_picker.open {
                                    return Err(anyhow!("branch picker did not open"));
                                }
                                Ok(())
                            })
                        })??;
                        settle(220, cx).await;

                        // Capture 05: Worktrees & Branches searchable popover
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("05-dark-en-branch-popover.png"),
                            )?;
                        }

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.branch_picker.open {
                                    return Err(anyhow!("Escape failed to close branch picker"));
                                }
                                // Single Shift tap (ModifiersChanged + KeyDown) must NOT open Search Everywhere
                                let shift_down = ModifiersChangedEvent {
                                    modifiers: Modifiers {
                                        shift: true,
                                        ..Modifiers::default()
                                    },
                                    capslock: Capslock::default(),
                                };
                                let shift_up = ModifiersChangedEvent {
                                    modifiers: Modifiers::default(),
                                    capslock: Capslock::default(),
                                };
                                v.handle_modifiers_changed(&shift_down, window, cx);
                                v.handle_key_down(&synth_key("shift", None, true, false), window, cx);
                                v.handle_modifiers_changed(&shift_up, window, cx);
                                if v.palette.open {
                                    return Err(anyhow!(
                                        "single Shift tap must NOT falsely open Search Everywhere"
                                    ));
                                }
                                // Second bare Shift edge opens Search Everywhere
                                v.handle_modifiers_changed(&shift_down, window, cx);
                                v.handle_modifiers_changed(&shift_up, window, cx);
                                if !v.palette.open {
                                    return Err(anyhow!("double-Shift failed to open Search Everywhere"));
                                }
                                Ok(())
                            })
                        })??;
                        settle(200, cx).await;

                        // Capture 11: Frameless Search Everywhere Overlay
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("11-dark-en-search-everywhere.png"),
                            )?;
                        }

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.palette.open {
                                    return Err(anyhow!("Escape failed to close Search Everywhere"));
                                }
                                // Settings modal + atomic persistence
                                v.toggle_settings(cx);
                                v.set_compact_density(true, cx);
                                let saved = load_or_default_settings(&settings_path_check);
                                if !saved.compact_density {
                                    return Err(anyhow!("compact_density was not persisted atomically"));
                                }
                                v.set_compact_density(false, cx);
                                Ok(())
                            })
                        })??;
                        settle(220, cx).await;

                        // Capture 06: Settings Modal
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(native_hwnd, &dir.join("06-dark-en-settings.png"))?;
                        }

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.settings_overlay.open {
                                    return Err(anyhow!("Escape failed to close Settings modal"));
                                }
                                // === Light-mode Overlay Parity Captures (Settings + Search Everywhere) ===
                                v.set_theme_mode(IntUiMode::Light, cx);
                                v.toggle_settings(cx);
                                Ok(())
                            })
                        })??;
                        settle(220, cx).await;

                        // Capture 13: Light Settings Modal
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(native_hwnd, &dir.join("13-light-en-settings.png"))?;
                        }

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                v.toggle_palette(window, cx);
                                Ok::<(), anyhow::Error>(())
                            })
                        })??;
                        settle(220, cx).await;

                        // Capture 14: Light Frameless Search Everywhere
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("14-light-en-search-everywhere.png"),
                            )?;
                        }

                        // === Dark-mode IntContextMenu + IntToast verification & Capture 15 ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                v.set_theme_mode(IntUiMode::Dark, cx);
                                let first_commit = v
                                    .workbench
                                    .commits
                                    .first()
                                    .cloned()
                                    .ok_or_else(|| anyhow!("expected head commit for context menu"))?;
                                let short: String = first_commit.oid.chars().take(7).collect();
                                v.open_context_menu(
                                    480.0,
                                    180.0,
                                    crate::workbench::ContextMenuTarget::Commit {
                                        oid: first_commit.oid,
                                        short_oid: short,
                                        summary: first_commit.summary,
                                    },
                                    cx,
                                );
                                v.show_toast(
                                    graft_ui_shell::components::IntBannerKind::Success,
                                    "Git Operation Completed",
                                    Some("Fetched origin (--prune)".to_string()),
                                    cx,
                                );
                                Ok::<(), anyhow::Error>(())
                            })
                        })??;
                        settle(220, cx).await;

                        // Capture 15: Dark MainCenter with IntContextMenu + bottom-right IntToast
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("15-dark-en-context-menu-toast.png"),
                            )?;
                        }

                        // Verify Escape closes context menu first, then toast
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.context_menu.is_some() {
                                    return Err(anyhow!("Escape failed to close IntContextMenu"));
                                }
                                if v.active_toast.is_none() {
                                    return Err(anyhow!(
                                        "first Escape should close context menu before toast"
                                    ));
                                }
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.active_toast.is_some() {
                                    return Err(anyhow!("second Escape failed to dismiss IntToast"));
                                }
                                Ok(())
                            })
                        })??;

                        // === L3 Scenario 6: Editable 3-Way Merge (:1:/:2:/:3:, Auto-resolve, Manual Edit, Undo/Redo, Save & Stage) ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.select_working_file(
                                    "src/conflict_demo.rs".to_string(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                            });
                        })?;
                        settle(380, cx).await;

                        handle.update(cx, |_, _, cx| {
                            view_task.read_with(cx, |v, cx| {
                                if v.shell.workspace_mode != WorkspaceMode::ThreeWayMerge {
                                    return Err(anyhow!("expected WorkspaceMode::ThreeWayMerge"));
                                }
                                let (_, session) = v
                                    .merge.active
                                    .as_ref()
                                    .ok_or_else(|| anyhow!("active_merge missing"))?;
                                if session.remaining_conflicts() == 0 {
                                    return Err(anyhow!("expected unresolved conflict in demo file"));
                                }
                                let editor_text = v
                                    .merge
                                    .editor
                                    .as_ref()
                                    .ok_or_else(|| anyhow!("merge_editor missing"))?
                                    .read(cx)
                                    .value()
                                    .to_string();
                                if !editor_text.contains("DEFAULT_PORT") {
                                    return Err(anyhow!("merge_editor did not load 3-way preview"));
                                }
                                Ok(())
                            })
                        })??;

                        // Capture 07: Full-width 5-track editable 3-Way Merge with Canvas Bezier ribbons
                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("07-dark-en-three-way-merge.png"),
                            )?;
                        }

                        // Apply All Non-Conflicting + Manual Edit + Undo/Redo + Save & Stage
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                let preview_after_auto = {
                                    let (_, session) = v
                                        .merge.active
                                        .as_mut()
                                        .ok_or_else(|| anyhow!("active_merge missing"))?;
                                    let applied = session.apply_all_non_conflicting();
                                    if applied == 0 {
                                        return Err(anyhow!(
                                            "expected at least 1 non-conflicting chunk auto-resolved"
                                        ));
                                    }
                                    if session.remaining_conflicts() != 1 {
                                        return Err(anyhow!(
                                            "expected 1 remaining true conflict after auto-resolve, got {}",
                                            session.remaining_conflicts()
                                        ));
                                    }
                                    session.render_preview_text()
                                };

                                // Sync auto-resolved text into editor, then perform a manual edit via EditorState
                                let editor = v.ensure_merge_editor(window, cx);
                                v.merge.editor_syncing = true;
                                editor.update(cx, |ed, cx| {
                                    ed.set_value(preview_after_auto, window, cx);
                                });
                                v.merge.editor_syncing = false;

                                let manually_resolved = r#"// Conflict resolution demo module
pub const DEFAULT_PORT: u16 = 8443;

pub fn resolve_endpoint(host: &str) -> String {
    format!("https://{host}:{DEFAULT_PORT}/v2/unified")
}

pub fn max_workers() -> usize {
    4
}
"#;
                                editor.update(cx, |ed, cx| {
                                    ed.set_value(manually_resolved, window, cx);
                                });
                                // Also ensure sync ran synchronously
                                if let Some((_, session)) = v.merge.active.as_mut() {
                                    session.sync_manual_document(manually_resolved);
                                    if session.remaining_conflicts() != 0 {
                                        return Err(anyhow!(
                                            "manual edit should resolve remaining conflict"
                                        ));
                                    }
                                    if !session.undo() || session.remaining_conflicts() != 1 {
                                        return Err(anyhow!(
                                            "Undo should restore unresolved conflict state"
                                        ));
                                    }
                                    if !session.redo() || session.remaining_conflicts() != 0 {
                                        return Err(anyhow!(
                                            "Redo should re-apply manual resolution"
                                        ));
                                    }
                                }

                                v.action_save_merge_result(cx);
                                Ok(())
                            })
                        })??;

                        settle(450, cx).await;

                        let saved_disk =
                            fs::read_to_string(main_repo_check.join("src/conflict_demo.rs"))?;
                        if !saved_disk.contains("/v2/unified") || saved_disk.contains("<<<<<<<") {
                            return Err(anyhow!(
                                "saved merge file mismatch: {saved_disk}"
                            ));
                        }

                        // === L3 Scenario 7: Project Switcher popover, Close -> Welcome screen, and Reopen ===
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.toggle_project_picker(cx);
                                if !v.project_picker.open {
                                    return Err(anyhow!("project picker did not open"));
                                }
                                if v.state.recent_repos.is_empty() {
                                    return Err(anyhow!("expected active repo recorded in recent_repos"));
                                }
                                Ok(())
                            })
                        })??;
                        settle(220, cx).await;

                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("09-dark-en-project-picker.png"),
                            )?;
                        }

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.project_picker.open {
                                    return Err(anyhow!("Escape failed to close project picker"));
                                }
                                v.close_repository(cx);
                                if v.has_valid_repo {
                                    return Err(anyhow!("close_repository did not transition to Welcome state"));
                                }
                                Ok(())
                            })
                        })??;
                        settle(240, cx).await;

                        if let Some(ref dir) = capture_dir {
                            capture_hwnd_png(
                                native_hwnd,
                                &dir.join("10-dark-en-welcome.png"),
                            )?;
                        }

                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_repository(main_repo_check.clone(), cx);
                                if !v.has_valid_repo {
                                    return Err(anyhow!("open_repository did not reopen fixture repo"));
                                }
                                Ok(())
                            })
                        })??;
                        settle(450, cx).await;

                        // === L3 Scenario 8: File Editor click-to-edit, dirty-tab guard, and save ===
                        let file_editor_entity = handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_project_file_tab("src/new_panel.rs".to_string(), cx);
                                v.enter_file_edit_mode("src/new_panel.rs", window, cx);
                                if v.file_editor.path.as_deref() != Some("src/new_panel.rs") {
                                    return Err(anyhow!("File Editor failed to enter edit mode"));
                                }
                                v.file_editor
                                    .editor
                                    .clone()
                                    .ok_or_else(|| anyhow!("file_editor missing"))
                            })
                        })??;
                        settle(60, cx).await;

                        // Update file_editor outside view_task.update so cx.subscribe(&file_editor) fires cleanly
                        handle.update(cx, |_, window, cx| {
                            file_editor_entity.update(cx, |ed, cx| {
                                ed.set_value(
                                    "// Edited via L3 verify\npub const PANEL_RADIUS_PX: f32 = 8.0;\n",
                                    window,
                                    cx,
                                );
                                cx.emit(gpui_kit::component::input::InputEvent::Change);
                            });
                        })?;
                        settle(120, cx).await;

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                if !v.file_editor.dirty {
                                    return Err(anyhow!("expected file_editor_dirty after edit"));
                                }
                                v.close_center_file_tab("src/new_panel.rs", cx);
                                if !matches!(
                                    v.modals.pending_confirm,
                                    Some(PendingConfirm::CloseDirtyFileTab { .. })
                                ) {
                                    return Err(anyhow!(
                                        "expected CloseDirtyFileTab confirm guard on dirty tab close"
                                    ));
                                }
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.modals.pending_confirm.is_some() {
                                    return Err(anyhow!("Escape failed to dismiss dirty-tab guard"));
                                }
                                if !v.save_active_file_editor(cx) {
                                    return Err(anyhow!("save_active_file_editor returned false"));
                                }
                                Ok(())
                            })
                        })??;
                        settle(150, cx).await;
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                if v.file_editor.dirty {
                                    return Err(anyhow!("file_editor_dirty should clear after save"));
                                }
                                v.close_center_file_tab("src/new_panel.rs", cx);
                                if v.modals.pending_confirm.is_some() {
                                    return Err(anyhow!("clean file tab close should not prompt"));
                                }
                                Ok(())
                            })
                        })??;
                        settle(60, cx).await;

                        let edited_disk =
                            fs::read_to_string(main_repo_check.join("src/new_panel.rs"))?;
                        if !edited_disk.contains("PANEL_RADIUS_PX: f32 = 8.0;") {
                            return Err(anyhow!(
                                "saved file editor content mismatch: {edited_disk}"
                            ));
                        }

                        // === L3 Scenario 9: Diff splitter drag persistence & expandable folded regions ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.diff_opts.view_mode = DiffViewMode::SideBySide;
                                v.begin_diff_split_drag(600.0, window, cx);
                                v.update_diff_split_drag(700.0, cx);
                                v.finish_diff_split_drag(cx);
                                if v.diff_viewport.split_ratio <= 0.52 {
                                    return Err(anyhow!(
                                        "expected diff_split_ratio > 0.52 after drag, got {}",
                                        v.diff_viewport.split_ratio
                                    ));
                                }
                                let persisted = load_or_default_state(&state_path_check);
                                if persisted.diff_split_ratio_permille <= 520 {
                                    return Err(anyhow!(
                                        "diff_split_ratio_permille not persisted, got {}",
                                        persisted.diff_split_ratio_permille
                                    ));
                                }
                                v.reset_diff_split_ratio(cx);
                                if (v.diff_viewport.split_ratio - 0.5).abs() > 0.001 {
                                    return Err(anyhow!(
                                        "reset_diff_split_ratio did not restore 0.5, got {}",
                                        v.diff_viewport.split_ratio
                                    ));
                                }
                                if v.diff_data.options.context_lines != 100_000 {
                                    return Err(anyhow!(
                                        "expected default diff context_lines=100_000, got {}",
                                        v.diff_data.options.context_lines
                                    ));
                                }
                                v.toggle_diff_collapse_unchanged(cx);
                                if v.diff_data.options.context_lines != 3 {
                                    return Err(anyhow!(
                                        "expected collapsed diff context_lines=3, got {}",
                                        v.diff_data.options.context_lines
                                    ));
                                }
                                v.toggle_diff_collapse_unchanged(cx);
                                if v.diff_data.options.context_lines != 100_000 {
                                    return Err(anyhow!(
                                        "expected re-expanded diff context_lines=100_000, got {}",
                                        v.diff_data.options.context_lines
                                    ));
                                }
                                Ok(())
                            })
                        })??;

                        // === L3 Scenario 10: Reset/Push/Rebase modals, Commit Amend autofill, Branch menu & Conflict banner ===
                        let rebase_base_oid = handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                // 4-Mode Reset Modal
                                v.modals.pending_reset = Some(PendingResetModal {
                                    target_ref: head_oid.clone(),
                                    summary: "HEAD".to_string(),
                                    mode: graft_git_core::ops::ResetMode::Mixed,
                                });
                                cx.notify();
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.modals.pending_reset.is_some() {
                                    return Err(anyhow!("Escape failed to dismiss 4-mode Reset modal"));
                                }

                                // Push Dialog
                                v.open_push_modal(cx);
                                if v.modals.pending_push.is_none() {
                                    return Err(anyhow!("open_push_modal did not open Push dialog"));
                                }
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.modals.pending_push.is_some() {
                                    return Err(anyhow!("Escape failed to dismiss Push dialog"));
                                }

                                // Branch Context Menu
                                v.open_context_menu(
                                    320.0,
                                    200.0,
                                    ContextMenuTarget::Branch {
                                        name: "main".to_string(),
                                        is_remote: false,
                                    },
                                    cx,
                                );
                                if v.context_menu.is_none() {
                                    return Err(anyhow!("Branch context menu did not open"));
                                }
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.context_menu.is_some() {
                                    return Err(anyhow!("Escape failed to close Branch context menu"));
                                }

                                // Conflict / In-Progress Operation Banner render smoke
                                v.repo_data.op_state = Some(graft_git_core::ops::RepoOperationState::Merge);
                                cx.notify();

                                // Pick an ancestor commit for Interactive Rebase modal
                                let base = v
                                    .workbench
                                    .commits
                                    .last()
                                    .map(|c| c.oid.clone())
                                    .ok_or_else(|| anyhow!("missing ancestor commit for rebase test"))?;
                                Ok(base)
                            })
                        })??;
                        settle(140, cx).await;

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.repo_data.op_state = None;
                                v.open_interactive_rebase_modal(rebase_base_oid.clone(), cx);
                                // Also test Commit Amend autofill on empty textarea
                                v.commit_composer.input.update(cx, |ed, cx| ed.set_value("", window, cx));
                                v.toggle_amend_commit(window, cx);
                            });
                        })?;
                        settle(450, cx).await;

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                let rebase = v
                                    .modals.pending_rebase
                                    .as_ref()
                                    .ok_or_else(|| anyhow!("Interactive Rebase modal did not load entries"))?;
                                if rebase.entries.is_empty() {
                                    return Err(anyhow!("Interactive Rebase plan is empty"));
                                }
                                if rebase.entries[0].action != graft_git_core::ops::RebaseAction::Pick {
                                    return Err(anyhow!("first rebase commit must default to Pick"));
                                }
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.modals.pending_rebase.is_some() {
                                    return Err(anyhow!("Escape failed to dismiss Interactive Rebase modal"));
                                }
                                if !v.commit_composer.amend_commit {
                                    return Err(anyhow!("expected amend_commit to be true"));
                                }
                                let amend_msg = v.commit_composer.input.read(cx).value().to_string();
                                if !amend_msg.contains("word-level inline diff") {
                                    return Err(anyhow!(
                                        "Amend autofill did not load HEAD commit message, got: {amend_msg:?}"
                                    ));
                                }
                                v.toggle_amend_commit(window, cx);
                                Ok(())
                            })
                        })??;

                        // === L3 Scenario 11: Project Groups, Branch Probe, Grayed Missing Project & Proactive Welcome Redirect ===
                        let ephemeral_repo = main_repo_check
                            .parent()
                            .unwrap_or(main_repo_check.as_path())
                            .join("ephemeral-missing-demo");
                        fs::create_dir_all(&ephemeral_repo)?;
                        run_git(&ephemeral_repo, &["init", "-b", "main"])?;
                        let main_repo_str = main_repo_check.to_string_lossy().to_string();

                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.create_project_group("Product Center".to_string(), cx);
                                v.assign_repo_to_group(&main_repo_str, Some("Product Center"), cx);
                                let probe = v.probe_meta_for(&main_repo_str);
                                if !probe.exists || !probe.is_git_repo || probe.branch.is_none() {
                                    return Err(anyhow!(
                                        "expected healthy repo probe with branch, got {probe:?}"
                                    ));
                                }
                                let persisted = load_or_default_state(&state_path_check);
                                if persisted.group_for_repo(&main_repo_str) != Some("Product Center")
                                {
                                    return Err(anyhow!("project group assignment not persisted"));
                                }
                                // Open ephemeral repo, delete it on disk, and verify reload_repo redirects to Welcome Dashboard
                                v.open_repository(ephemeral_repo.clone(), cx);
                                Ok(())
                            })
                        })??;
                        // Wait for background git load in ephemeral_repo to finish before deleting on Windows
                        for _ in 0..30 {
                            let done = view_task.read_with(cx, |v, _| !v.is_loading);
                            if done {
                                break;
                            }
                            settle(100, cx).await;
                        }

                        // Release OS file-watcher handle so Windows allows deleting the temp repo dir
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, _| {
                                v.fs_watcher.watcher = None;
                            });
                        })?;
                        settle(120, cx).await;

                        let mut rm_err = None;
                        for _ in 0..10 {
                            match fs::remove_dir_all(&ephemeral_repo) {
                                Ok(()) => {
                                    rm_err = None;
                                    break;
                                }
                                Err(err) => {
                                    rm_err = Some(err);
                                    settle(100, cx).await;
                                }
                            }
                        }
                        if let Some(err) = rm_err {
                            return Err(err.into());
                        }
                        let ephemeral_str = ephemeral_repo.to_string_lossy().to_string();
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.reload_repo(cx);
                            });
                        })?;
                        settle(150, cx).await;
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                if v.has_valid_repo {
                                    return Err(anyhow!(
                                        "deleted active repo must proactively return to Welcome Dashboard"
                                    ));
                                }
                                if v.open_repo_error.is_none() {
                                    return Err(anyhow!(
                                        "expected missing-repo warning banner on Welcome Dashboard"
                                    ));
                                }
                                let missing_probe = v.probe_meta_for(&ephemeral_str);
                                if missing_probe.exists || missing_probe.is_git_repo {
                                    return Err(anyhow!(
                                        "expected missing probe for deleted repo, got {missing_probe:?}"
                                    ));
                                }
                                v.open_repository(main_repo_check.clone(), cx);
                                Ok(())
                            })
                        })??;
                        settle(350, cx).await;

                        // === L3 Scenario 12: Real Pointer Hover, Click, Right-Click & Scroll Interaction Sweep ===
                        // Exercises real GPUI hitboxes, hover/group_hover styles, prepaint/paint invariants,
                        // context menus, and scroll containers across every workbench surface.

                        // 12a. Top toolbar hover sweep
                        for x in [120.0_f32, 260.0, 420.0, 560.0, 1180.0, 1280.0] {
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, x, 20.0);
                            })?;
                            settle(24, cx).await;
                        }

                        // 12b. Left dock Commit panel: hover every IntListRow, left-click, right-click, scroll
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.shell.active_left_panel = Some(ToolPanel::Commit);
                                cx.notify();
                            });
                        })?;
                        settle(80, cx).await;
                        for y in [140.0_f32, 168.0, 196.0, 224.0, 252.0, 280.0, 320.0] {
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, 140.0, y);
                            })?;
                            settle(24, cx).await;
                        }
                        handle.update(cx, |_, window, cx| {
                            dispatch_click(window, cx, 140.0, 196.0, MouseButton::Left);
                            dispatch_scroll(window, cx, 140.0, 220.0, 0.0, -80.0);
                            dispatch_click(window, cx, 140.0, 196.0, MouseButton::Right);
                        })?;
                        settle(60, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 180.0, 220.0);
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                            });
                        })?;
                        settle(40, cx).await;

                        // 12c. Left dock Branches panel: verify tags auto-loaded, hover rows, right-click menu hover, dual-axis scroll
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.shell.active_left_panel = Some(ToolPanel::Branches);
                                cx.notify();
                            });
                        })?;
                        settle(120, cx).await;
                        handle.update(cx, |_, _, cx| {
                            let tags = view_task.read(cx).repo_data.tags.clone();
                            if !tags.iter().any(|t| t == "v0.1.0-fixture") {
                                return Err(anyhow!(
                                    "Expected Branches panel to auto-load local tag 'v0.1.0-fixture', got {:?}",
                                    tags
                                ));
                            }
                            Ok(())
                        })??;
                        for y in [140.0_f32, 168.0, 196.0, 224.0, 252.0, 280.0] {
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, 140.0, y);
                            })?;
                            settle(24, cx).await;
                        }
                        handle.update(cx, |_, window, cx| {
                            dispatch_scroll(window, cx, 140.0, 220.0, -40.0, -60.0);
                            dispatch_click(window, cx, 140.0, 168.0, MouseButton::Right);
                        })?;
                        settle(60, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 190.0, 200.0);
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                            });
                        })?;
                        settle(40, cx).await;

                        // 12d. Left dock Project panel: hover virtualized uniform_list rows & scroll
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.shell.active_left_panel = Some(ToolPanel::Project);
                                cx.notify();
                            });
                        })?;
                        settle(100, cx).await;
                        for y in [140.0_f32, 168.0, 196.0, 224.0, 252.0] {
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, 140.0, y);
                            })?;
                            settle(24, cx).await;
                        }
                        handle.update(cx, |_, window, cx| {
                            dispatch_scroll(window, cx, 140.0, 200.0, 0.0, -80.0);
                        })?;
                        settle(40, cx).await;

                        // 12e. Center Git Log + Right Commit Details/Diff hover, click & scroll sweep
                        for y in [160.0_f32, 192.0, 224.0, 256.0] {
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, 560.0, y);
                            })?;
                            settle(24, cx).await;
                        }
                        handle.update(cx, |_, window, cx| {
                            dispatch_click(window, cx, 560.0, 192.0, MouseButton::Left);
                            dispatch_scroll(window, cx, 560.0, 220.0, 0.0, -100.0);
                        })?;
                        settle(120, cx).await;
                        for y in [150.0_f32, 190.0, 230.0, 270.0, 360.0, 460.0] {
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, 1140.0, y);
                            })?;
                            settle(24, cx).await;
                        }
                        handle.update(cx, |_, window, cx| {
                            dispatch_scroll(window, cx, 1140.0, 420.0, 0.0, -120.0);
                        })?;
                        settle(40, cx).await;
                        // Verify right-dock Commit Details vertical splitter tracks cursor 1:1 at active ui_scale
                        handle.update(cx, |_, _, cx| {
                            let ui_scale = graft_ui_shell::components::IntUiPalette::from_theme(
                                gpui_kit::component::theme::Theme::global(cx),
                            )
                            .ui_scale()
                            .max(0.5);
                            view_task.update(cx, |v, cx| {
                                let pane_h = v.commit_details_ui.measured_pane_height_px.get();
                                if pane_h <= 40.0 {
                                    return Err(anyhow!(
                                        "Expected right Commit Details pane height to be measured (>40px), got {pane_h}"
                                    ));
                                }
                                let start_h = v.commit_details_ui.height_px;
                                let max_h = (pane_h / ui_scale
                                    - crate::views::diff::COMMIT_DETAILS_TOP_RESERVE_PX)
                                    .clamp(
                                        crate::views::diff::COMMIT_DETAILS_MIN_HEIGHT_PX,
                                        crate::views::diff::COMMIT_DETAILS_MAX_HEIGHT_PX,
                                    );
                                let drag_dy = 60.0_f32;
                                v.begin_commit_details_drag(500.0, start_h, ui_scale, max_h, cx);
                                v.update_commit_details_drag(500.0 - drag_dy, cx);
                                v.finish_commit_details_drag(cx);
                                let rendered_delta =
                                    (v.commit_details_ui.height_px - start_h) * ui_scale;
                                if (rendered_delta - drag_dy).abs() > 1.5 {
                                    return Err(anyhow!(
                                        "Commit Details vertical drag did not track cursor 1:1 at ui_scale={ui_scale}: expected ~{drag_dy}px, got {rendered_delta}px"
                                    ));
                                }
                                v.commit_details_ui.height_px = start_h;
                                cx.notify();
                                Ok(())
                            })
                        })??;
                        settle(40, cx).await;

                        // 12f. File Viewer readonly -> Edit -> Done scroll-preservation & hover sweep
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_project_file_tab("src/new_panel.rs".to_string(), cx);
                            });
                        })?;
                        settle(160, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 640.0, 220.0);
                            dispatch_scroll(window, cx, 640.0, 240.0, 0.0, -60.0);
                            view_task.update(cx, |v, cx| {
                                v.enter_file_edit_mode("src/new_panel.rs", window, cx);
                            });
                        })?;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 660.0, 220.0);
                            view_task.update(cx, |v, cx| {
                                v.exit_file_edit_mode(cx);
                                if v.file_editor.path.is_some() {
                                    return Err(anyhow!(
                                        "exit_file_edit_mode did not clear file_editor_path"
                                    ));
                                }
                                if v.file_editor.loaded_path.as_deref() != Some("src/new_panel.rs")
                                {
                                    return Err(anyhow!(
                                        "clean Done must keep file_editor_loaded_path to preserve scroll"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(60, cx).await;

                        // === L3 Scenario 13: Push Commits Modal (Preview Loading, Commit Selection, File Tree & Tag Dropdown) ===
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_push_modal(cx);
                            });
                        })?;
                        for _ in 0..30 {
                            let loaded = view_task.read_with(cx, |v, _| {
                                v.modals.pending_push.as_ref().is_some_and(|m| !m.is_loading)
                            });
                            if loaded {
                                break;
                            }
                            settle(100, cx).await;
                        }
                        let push_dir_key = handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                let m = v
                                    .modals.pending_push
                                    .as_mut()
                                    .ok_or_else(|| anyhow!("Push modal closed unexpectedly"))?;
                                if m.is_loading {
                                    return Err(anyhow!(
                                        "Push modal preview did not finish loading within 3s"
                                    ));
                                }
                                if m.commits.is_empty() {
                                    return Err(anyhow!(
                                        "Push modal preview returned zero outgoing commits"
                                    ));
                                }
                                let first_oid = m.commits[0].oid.clone();
                                m.selected_commit_oid = Some(first_oid.clone());
                                let dir_key = m.commits[0]
                                    .files
                                    .iter()
                                    .find_map(|f| f.path.rsplit_once('/').map(|(d, _)| d.to_string()))
                                    .unwrap_or_else(|| "src".to_string());
                                m.collapsed_dirs.insert(dir_key.clone());
                                m.push_tags = true;
                                m.push_tags_menu_open = true;
                                m.push_tags_all = true;
                                cx.notify();
                                Ok(dir_key)
                            })
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                let m = v
                                    .modals.pending_push
                                    .as_mut()
                                    .ok_or_else(|| anyhow!("Push modal missing during toggle"))?;
                                if !m.collapsed_dirs.remove(&push_dir_key) {
                                    return Err(anyhow!(
                                        "Push modal file tree dir '{push_dir_key}' was not collapsed"
                                    ));
                                }
                                m.push_tags_all = false;
                                m.push_tags_menu_open = false;
                                cx.notify();
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.modals.pending_push.is_some() {
                                    return Err(anyhow!(
                                        "Escape failed to dismiss Push modal after preview interaction"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(60, cx).await;

                        // === L3 Scenario 14: Create Branch Modal Checkbox Toggles ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_text_prompt(
                                    PendingTextPrompt::NewBranch { start_point: None },
                                    window,
                                    cx,
                                );
                                if !v.modals.prompt_branch_checkout || v.modals.prompt_branch_overwrite {
                                    return Err(anyhow!(
                                        "Create Branch defaults must be checkout=true, overwrite=false"
                                    ));
                                }
                                v.modals.prompt_branch_checkout = false;
                                v.modals.prompt_branch_overwrite = true;
                                cx.notify();
                                Ok(())
                            })
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                if v.modals.prompt_branch_checkout || !v.modals.prompt_branch_overwrite {
                                    return Err(anyhow!(
                                        "Create Branch checkbox toggles did not persist across render"
                                    ));
                                }
                                // Re-opening NewBranch must reset checkbox defaults cleanly
                                v.open_text_prompt(
                                    PendingTextPrompt::NewBranch {
                                        start_point: Some("main".to_string()),
                                    },
                                    window,
                                    cx,
                                );
                                if !v.modals.prompt_branch_checkout || v.modals.prompt_branch_overwrite {
                                    return Err(anyhow!(
                                        "Re-opening Create Branch did not reset checkbox defaults"
                                    ));
                                }
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.modals.pending_prompt.is_some() {
                                    return Err(anyhow!(
                                        "Escape failed to dismiss Create Branch modal"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(60, cx).await;

                        // === L3 Scenario 15: Terminal Canvas Dimension Sync & Text Extraction ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.launch_terminal_tab(AgentPreset::Terminal, window, cx);
                            });
                        })?;
                        for _ in 0..30 {
                            let ready =
                                view_task.read_with(cx, |v, _| !v.center_tabs.terminals.is_empty());
                            if ready {
                                break;
                            }
                            settle(100, cx).await;
                        }
                        settle(220, cx).await;
                        let term_id = handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                let tab = v
                                    .center_tabs.terminals
                                    .first()
                                    .ok_or_else(|| anyhow!("Terminal tab failed to launch"))?;
                                let id = tab.id.clone();
                                let pane_entity = tab.view.clone();
                                pane_entity.update(cx, |pane, cx| {
                                    let (m_cols, m_rows) = pane.measured_dims.get();
                                    if m_cols < 20 || m_rows < 4 {
                                        return Err(anyhow!(
                                            "Terminal canvas measured_dims out of bounds: ({m_cols}, {m_rows})"
                                        ));
                                    }
                                    let _ = pane.drain_stream(cx);
                                    if pane.emulator.cols() != m_cols as usize
                                        || pane.emulator.rows() != m_rows as usize
                                    {
                                        return Err(anyhow!(
                                            "Terminal emulator dims ({}, {}) did not sync with measured ({m_cols}, {m_rows})",
                                            pane.emulator.cols(),
                                            pane.emulator.rows()
                                        ));
                                    }

                                    // Verify explicit dimension sync on resize
                                    pane.measured_dims.set((96, 28));
                                    let _ = pane.drain_stream(cx);
                                    if pane.emulator.cols() != 96 || pane.emulator.rows() != 28 {
                                        return Err(anyhow!(
                                            "Terminal resize sync failed: got ({}, {})",
                                            pane.emulator.cols(),
                                            pane.emulator.rows()
                                        ));
                                    }

                                    // Feed deterministic ANSI text and verify multi-line extraction
                                    pane.emulator.feed(
                                        b"\x1b[2J\x1b[H\x1b[32mGRAFT_VERIFY_LINE_1\x1b[0m\r\nSECOND_ROW_TOKEN_42\r\n",
                                    );
                                    pane.invalidate_snapshot();
                                    let row0 = pane.emulator.extract_text_range((0, 0), (0, 18));
                                    if row0 != "GRAFT_VERIFY_LINE_1" {
                                        return Err(anyhow!(
                                            "Terminal single-row extraction mismatch: {row0:?}"
                                        ));
                                    }
                                    let multi = pane.emulator.extract_text_range((0, 6), (1, 18));
                                    if multi != "VERIFY_LINE_1\nSECOND_ROW_TOKEN_42" {
                                        return Err(anyhow!(
                                            "Terminal multi-row extraction mismatch: {multi:?}"
                                        ));
                                    }
                                    cx.notify();
                                    Ok::<(), anyhow::Error>(())
                                })?;
                                Ok::<String, anyhow::Error>(id)
                            })
                        })??;
                        settle(100, cx).await;
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.close_center_terminal_tab(&term_id, cx);
                                if !v.center_tabs.terminals.is_empty() {
                                    return Err(anyhow!(
                                        "close_center_terminal_tab did not remove terminal tab"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(60, cx).await;

                        // === L3 Scenario 16: Context Menu Dismissal on Scroll & Outside Click ===
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_context_menu(
                                    360.0,
                                    220.0,
                                    ContextMenuTarget::Branch {
                                        name: "main".to_string(),
                                        is_remote: false,
                                    },
                                    cx,
                                );
                            });
                        })?;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            let open = view_task.read(cx).context_menu.is_some();
                            if !open {
                                return Err(anyhow!(
                                    "Context menu not open before scroll dismissal check"
                                ));
                            }
                            dispatch_scroll(window, cx, 80.0, 80.0, 0.0, -60.0);
                            Ok(())
                        })??;
                        settle(60, cx).await;
                        handle.update(cx, |_, _, cx| {
                            if view_task.read(cx).context_menu.is_some() {
                                return Err(anyhow!(
                                    "Context menu was not dismissed by wheel scroll on backdrop"
                                ));
                            }
                            view_task.update(cx, |v, cx| {
                                v.open_context_menu(
                                    360.0,
                                    220.0,
                                    ContextMenuTarget::Branch {
                                        name: "main".to_string(),
                                        is_remote: false,
                                    },
                                    cx,
                                );
                            });
                            Ok(())
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_click(window, cx, 80.0, 80.0, MouseButton::Left);
                        })?;
                        settle(60, cx).await;
                        handle.update(cx, |_, _, cx| {
                            if view_task.read(cx).context_menu.is_some() {
                                return Err(anyhow!(
                                    "Context menu was not dismissed by outside left click"
                                ));
                            }
                            view_task.update(cx, |v, cx| {
                                v.open_context_menu(
                                    360.0,
                                    220.0,
                                    ContextMenuTarget::Branch {
                                        name: "main".to_string(),
                                        is_remote: false,
                                    },
                                    cx,
                                );
                            });
                            Ok(())
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_click(window, cx, 80.0, 80.0, MouseButton::Right);
                        })?;
                        settle(60, cx).await;
                        handle.update(cx, |_, _, cx| {
                            if view_task.read(cx).context_menu.is_some() {
                                return Err(anyhow!(
                                    "Context menu was not dismissed by outside right click"
                                ));
                            }
                            Ok(())
                        })??;

                        // === L3 Scenario 17: IntelliJ IDEA Commit Panel Redesign (Popovers, Group Selection, Splitter, Commit Options & Settings Mirror) ===
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.shell.active_left_panel = Some(ToolPanel::Commit);
                                v.shell
                                    .set_active_pane(ActivePane::LeftDock(ToolPanel::Commit));
                                v.commit_composer.panel_tab = 0;
                                v.changes_tree.selected_node = Some(
                                    crate::workbench::ChangesSelection::Group(
                                        crate::workbench::ChangesGroupKind::Changes,
                                    ),
                                );
                                // Open `⋮` More Options menu, settle, then verify switching to Shelf -> Stash -> Commit
                                v.commit_composer.more_menu_open = true;
                                cx.notify();
                                let _ = window;
                            });
                        })?;
                        settle(80, cx).await;
                        // Pointer hover sweep across the Commit panel & `⋮` popover
                        handle.update(cx, |_, window, cx| {
                            for (x, y) in [
                                (120.0, 62.0),
                                (290.0, 62.0),
                                (80.0, 96.0),
                                (160.0, 96.0),
                                (220.0, 96.0),
                                (150.0, 140.0),
                                (150.0, 210.0),
                            ] {
                                dispatch_move(window, cx, x, y);
                            }
                            // Horizontal + vertical wheel sweep over the Changes tree viewport
                            dispatch_scroll(window, cx, 160.0, 200.0, -40.0, -60.0);
                            dispatch_scroll(window, cx, 160.0, 200.0, 40.0, 60.0);
                        })?;
                        settle(60, cx).await;
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.commit_composer.more_menu_open = false;
                                // Open `👁▾` View Options popover and toggle Ignored Files + Directory grouping
                                v.changes_tree.view_options_open = true;
                                cx.notify();
                                let _ = window;
                            });
                        })?;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 180.0, 130.0);
                            dispatch_move(window, cx, 180.0, 170.0);
                            view_task.update(cx, |v, cx| {
                                v.changes_tree.view_options_open = false;
                                v.toggle_changes_show_ignored(cx);
                                if !v.state.changes_show_ignored {
                                    return Err(anyhow!(
                                        "toggle_changes_show_ignored did not enable show_ignored"
                                    ));
                                }
                                v.toggle_changes_tree_view(cx);
                                // Select Unversioned Files group & verify IDEA-style in-memory checkbox does not auto-stage
                                v.changes_tree.selected_node = Some(
                                    crate::workbench::ChangesSelection::Group(
                                        crate::workbench::ChangesGroupKind::Unversioned,
                                    ),
                                );
                                if let Some(untracked_path) = v
                                    .workbench
                                    .active_context()
                                    .and_then(|c| {
                                        c.status_entries.iter().find(|e| {
                                            e.staged.is_none()
                                                && e.unstaged
                                                    == Some(graft_git_core::pool::ChangeKind::Untracked)
                                        })
                                    })
                                    .map(|e| e.path.clone())
                                {
                                    v.toggle_commit_file_checked(untracked_path.clone(), cx);
                                    if !v.changes_tree.checked_paths.contains(&untracked_path) {
                                        return Err(anyhow!(
                                            "toggle_commit_file_checked did not record untracked file in commit_checked_paths"
                                        ));
                                    }
                                    // Unchecking removes cleanly without invoking git add
                                    v.toggle_commit_file_checked(untracked_path.clone(), cx);
                                    if v.changes_tree.checked_paths.contains(&untracked_path) {
                                        return Err(anyhow!(
                                            "second toggle_commit_file_checked did not uncheck file"
                                        ));
                                    }
                                }
                                // Drag composer splitter upward and verify clamped height update
                                let prev_h = v.state.commit_composer_height_px;
                                v.start_commit_composer_drag(600.0, prev_h, 1.0, cx);
                                v.update_commit_composer_drag(540.0, cx);
                                v.finish_commit_composer_drag(cx);
                                if v.state.commit_composer_height_px <= prev_h {
                                    return Err(anyhow!(
                                        "Dragging commit composer splitter upward did not grow height ({} -> {})",
                                        prev_h,
                                        v.state.commit_composer_height_px
                                    ));
                                }
                                // Open `last commit ⌄` and message-actions popovers sequentially
                                v.commit_composer.amend_target_open = true;
                                cx.notify();
                                let _ = window;
                                Ok(())
                            })
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 150.0, 560.0);
                            view_task.update(cx, |v, cx| {
                                v.commit_composer.amend_target_open = false;
                                v.commit_composer.msg_actions_open = true;
                                cx.notify();
                                let _ = window;
                            });
                        })?;
                        settle(80, cx).await;
                        // Open `⚙` Commit Options popover, sweep hover, type Author, toggle checks, and dismiss with outside click
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.commit_composer.msg_actions_open = false;
                                v.commit_composer.options_open = true;
                                v.commit_composer.author_input.update(cx, |ed, cx| {
                                    ed.set_value("Jane Doe <jane@example.com>", window, cx);
                                });
                                v.settings.commit_check_line_length = true;
                                cx.notify();
                            });
                        })?;
                        settle(100, cx).await;
                        handle.update(cx, |_, window, cx| {
                            for (x, y) in [(420.0, 540.0), (420.0, 620.0), (420.0, 720.0)] {
                                dispatch_move(window, cx, x, y);
                            }
                            // Click backdrop outside Commit Options popover -> must close popover cleanly
                            dispatch_click(window, cx, 980.0, 120.0, MouseButton::Left);
                        })?;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            if view_task.read(cx).commit_composer.options_open {
                                return Err(anyhow!(
                                    "Commit Options popover was not dismissed by outside click"
                                ));
                            }
                            view_task.update(cx, |v, cx| {
                                // Open Settings directly on SettingsCategory::Git (as `Open in Settings...` does)
                                v.open_settings_at(crate::workbench::SettingsCategory::Git, cx);
                                if !v.settings_overlay.open
                                    || v.settings_overlay.category
                                        != crate::workbench::SettingsCategory::Git
                                {
                                    return Err(anyhow!(
                                        "open_settings_at(Git) did not open Git settings category"
                                    ));
                                }
                                let _ = window;
                                Ok(())
                            })
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                // Restore default view toggles cleanly
                                v.toggle_changes_show_ignored(cx);
                                v.toggle_changes_tree_view(cx);
                                v.settings.commit_check_line_length = false;
                                v.commit_composer.author_input.update(cx, |ed, cx| {
                                    ed.set_value("", window, cx);
                                });
                                cx.notify();
                            });
                        })?;
                        settle(60, cx).await;

                        // === L3 Scenario 16: Multi-Window Open Project Dialog, Don't Ask Again & Settings ===
                        let second_repo = second_repo_check.clone();
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.settings.open_project_in =
                                    crate::config::ProjectOpenBehavior::Ask;
                                v.request_open_repository(second_repo.clone(), cx);
                                if v.modals.pending_open_project.is_none() {
                                    return Err(anyhow!(
                                        "request_open_repository in Ask mode did not open Open Project modal"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            // Pointer hover over Open Project modal (checkbox & buttons)
                            for (x, y) in [(660.0, 460.0), (760.0, 520.0), (850.0, 520.0)] {
                                dispatch_move(window, cx, x, y);
                            }
                            view_task.update(cx, |v, cx| {
                                if let Some(m) = v.modals.pending_open_project.as_mut() {
                                    m.dont_ask_again = true;
                                }
                                v.action_confirm_open_project(true, cx);
                                if v.settings.open_project_in
                                    != crate::config::ProjectOpenBehavior::NewWindow
                                {
                                    return Err(anyhow!(
                                        "Don't ask again + New Window did not persist ProjectOpenBehavior::NewWindow"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(240, cx).await;
                        handle.update(cx, |_, window, cx| {
                            let second_windows: Vec<AnyWindowHandle> = cx
                                .try_global::<crate::workbench::ProjectWindowsRegistry>()
                                .map(|reg| {
                                    let main_id = view_task.read(cx).own_window_id;
                                    reg.windows
                                        .iter()
                                        .filter(|(id, _, w)| *id != main_id && w.upgrade().is_some())
                                        .map(|(_, h, _)| *h)
                                        .collect()
                                })
                                .unwrap_or_default();
                            if second_windows.is_empty() {
                                return Err(anyhow!(
                                    "Confirming New Window did not open a second GraftWindow"
                                ));
                            }
                            // Verify Settings -> Appearance can change `open_project_in` back to Ask
                            view_task.update(cx, |v, cx| {
                                v.open_settings_at(
                                    crate::workbench::SettingsCategory::Appearance,
                                    cx,
                                );
                                v.update_settings_draft(
                                    |d| d.open_project_in = crate::config::ProjectOpenBehavior::Ask,
                                    Some(window),
                                    cx,
                                );
                                v.apply_settings_draft(true, Some(window), cx);
                                if v.settings.open_project_in
                                    != crate::config::ProjectOpenBehavior::Ask
                                {
                                    return Err(anyhow!(
                                        "Settings did not reset open_project_in back to Ask"
                                    ));
                                }
                                Ok(())
                            })?;
                            for h in second_windows {
                                let _ = h.update(cx, |_, w, _| w.remove_window());
                            }
                            Ok(())
                        })??;
                        settle(80, cx).await;

                        // === L3 Scenario 17: Git Blame Gutter Click-to-Jump & Conflict-Free Hover Popover ===
                        let blame_oid = handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.diff_opts.show_blame = true;
                                v.diff_opts.view_mode = crate::workbench::DiffViewMode::SideBySide;
                                v.open_working_diff_tab("src/engine.rs".to_string(), cx);
                                v.select_working_file(
                                    "src/engine.rs".to_string(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                                v.load_diff_blame_if_needed(cx);
                                v.workbench.commits.first().map(|c| c.oid.clone())
                            })
                        })?;
                        settle(350, cx).await;

                        if let Some(target_oid) = blame_oid {
                            // 1. Open blame hover popover and sweep pointer across popover + diff without panics.
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.blame_hover.popover =
                                        Some(crate::workbench::ActiveBlamePopover {
                                            left_px: 640.0,
                                            anchor_y: 300.0,
                                            row_height_px: 20.0,
                                            oid: target_oid.clone(),
                                            author: "Verify Bot".to_string(),
                                            author_email: "bot@graft.dev".to_string(),
                                            date_str: "2026/09/03 10:00".to_string(),
                                            path: "src/engine.rs".to_string(),
                                            summary: "Verify blame click jump".to_string(),
                                        });
                                    cx.notify();
                                })
                            })?;
                            settle(80, cx).await;
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, 680.0, 340.0);
                            })?;
                            settle(40, cx).await;

                            // 2. Jump from blame dismisses popover, opens right Commit Details, and preserves center Diff tab.
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.jump_to_commit_from_blame(
                                        target_oid.clone(),
                                        Some("src/engine.rs".to_string()),
                                        cx,
                                    );
                                    if v.blame_hover.popover.is_some() {
                                        return Err(anyhow!(
                                            "jump_to_commit_from_blame must dismiss blame hover popover"
                                        ));
                                    }
                                    if v.commit_selection.selected_oid.as_deref()
                                        != Some(target_oid.as_str())
                                    {
                                        return Err(anyhow!(
                                            "jump_to_commit_from_blame did not select target commit"
                                        ));
                                    }
                                    if v.shell.active_right_panel != Some(RightPanel::Diff) {
                                        return Err(anyhow!(
                                            "jump_to_commit_from_blame must open RightPanel::Diff Commit Details"
                                        ));
                                    }
                                    if !matches!(
                                        v.center_tabs.active,
                                        crate::workbench::CenterTab::Diff(_)
                                    ) {
                                        return Err(anyhow!(
                                            "jump_to_commit_from_blame should keep the active center Diff tab open"
                                        ));
                                    }
                                    Ok(())
                                })
                            })??;
                            settle(250, cx).await;
                            // Sweep right Commit Details panel & blame gutter to verify zero prepaint/paint hazards.
                            handle.update(cx, |_, window, cx| {
                                dispatch_move(window, cx, 720.0, 300.0);
                                dispatch_move(window, cx, 1280.0, 300.0);
                            })?;
                            settle(60, cx).await;
                        }

                        // === L3 Scenario 18: Scrollable Center Tab Bar + Overflow Popover + Background Cache Trim ===
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                for i in 0..8 {
                                    v.open_working_diff_tab(
                                        format!("src/module_{i}/very_long_component_name_{i}.rs"),
                                        cx,
                                    );
                                }
                                v.center_tabs.tab_overflow_open = true;
                                cx.notify();
                            })
                        })?;
                        settle(120, cx).await;
                        handle.update(cx, |_, window, cx| {
                            // Sweep across the scrollable center tab strip and the open tabs overflow popover.
                            dispatch_move(window, cx, 500.0, 56.0);
                            dispatch_move(window, cx, 760.0, 56.0);
                            dispatch_move(window, cx, 880.0, 140.0);
                            view_task.update(cx, |v, cx| {
                                v.trim_background_window_caches();
                                v.center_tabs.tab_overflow_open = false;
                                cx.notify();
                            });
                        })?;
                        settle(80, cx).await;

                        // === L3 Scenario 19: Compact References View Toggle + IDEA-Style Merge Commit Details ===
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.center_tabs.active = crate::workbench::CenterTab::GitLog;
                                v.shell.active_right_panel = Some(RightPanel::Diff);
                                v.commit_log_filter.compact_refs = true;
                                v.notify_commit_log(cx);
                                cx.notify();
                            })
                        })?;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            // Sweep Git Log filter toolbar and compact ref clusters.
                            dispatch_move(window, cx, 520.0, 96.0);
                            dispatch_move(window, cx, 720.0, 96.0);
                            dispatch_move(window, cx, 560.0, 175.0);
                            view_task.update(cx, |v, cx| {
                                v.commit_log_filter.compact_refs = false;
                                v.commit_selection.details = Some(
                                    graft_git_core::pool::CommitDetails {
                                        oid: "deadbeef1234567890abcdef1234567890abcdef".to_string(),
                                        parents: vec![
                                            "a3f1067c00000000000000000000000000000001".to_string(),
                                            "b4e2178d00000000000000000000000000000002".to_string(),
                                        ],
                                        author: "Verify Bot".to_string(),
                                        timestamp: 1_760_000_000,
                                        summary: "Merge branch 'feat/ui' into 'main'".to_string(),
                                        body: String::new(),
                                        files: vec![graft_git_core::pool::CommitFileChange {
                                            status: graft_git_core::pool::ChangeKind::Modified,
                                            path: "crates/app/src/main.rs".to_string(),
                                            original_path: None,
                                        }],
                                        merge_conflicts: Vec::new(),
                                        merge_parents: vec![
                                            graft_git_core::pool::MergeParentChanges {
                                                parent_oid:
                                                    "a3f1067c00000000000000000000000000000001"
                                                        .to_string(),
                                                parent_summary:
                                                    "chore: reduce log noise".to_string(),
                                                files: vec![
                                                    graft_git_core::pool::CommitFileChange {
                                                        status:
                                                            graft_git_core::pool::ChangeKind::Modified,
                                                        path: "crates/app/src/main.rs".to_string(),
                                                        original_path: None,
                                                    },
                                                ],
                                            },
                                            graft_git_core::pool::MergeParentChanges {
                                                parent_oid:
                                                    "b4e2178d00000000000000000000000000000002"
                                                        .to_string(),
                                                parent_summary: "feat: add merge details"
                                                    .to_string(),
                                                files: vec![
                                                    graft_git_core::pool::CommitFileChange {
                                                        status:
                                                            graft_git_core::pool::ChangeKind::Added,
                                                        path: "crates/git-core/src/merge.rs"
                                                            .to_string(),
                                                        original_path: None,
                                                    },
                                                ],
                                            },
                                        ],
                                    },
                                );
                                v.notify_commit_log(cx);
                                cx.notify();
                            });
                        })?;
                        settle(100, cx).await;
                        handle.update(cx, |_, window, cx| {
                            // Sweep expanded ref pills and right-side Merge Commit Details pane.
                            dispatch_move(window, cx, 560.0, 175.0);
                            dispatch_move(window, cx, 1240.0, 130.0);
                            dispatch_move(window, cx, 1240.0, 175.0);
                            dispatch_move(window, cx, 1240.0, 220.0);
                            // Also open local branch context menu to verify tracked upstream & Stop Tracking items render cleanly.
                            view_task.update(cx, |v, cx| {
                                if let Some(local_br) =
                                    v.workbench.branches.iter().find(|b| !b.is_remote).cloned()
                                {
                                    v.open_context_menu(
                                        260.0,
                                        220.0,
                                        crate::workbench::ContextMenuTarget::Branch {
                                            name: local_br.name,
                                            is_remote: false,
                                        },
                                        cx,
                                    );
                                }
                            });
                        })?;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 310.0, 320.0);
                            dispatch_move(window, cx, 310.0, 370.0);
                            view_task.update(cx, |v, cx| {
                                v.context_menu = None;
                                // Verify closing the last open project window triggers Confirm Exit modal.
                                let should_close_multi = v.handle_window_should_close(2, cx);
                                if !should_close_multi || v.modals.pending_confirm_exit.is_some() {
                                    return Err(anyhow!(
                                        "Non-last project window must close without Confirm Exit modal"
                                    ));
                                }
                                let should_close_last = v.handle_window_should_close(1, cx);
                                if should_close_last || v.modals.pending_confirm_exit.is_none() {
                                    return Err(anyhow!(
                                        "Last open project window must show Confirm Exit modal"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(80, cx).await;
                        handle.update(cx, |_, window, cx| {
                            // Sweep Confirm Exit modal and dismiss with Escape.
                            dispatch_move(window, cx, 720.0, 450.0);
                            dispatch_move(window, cx, 860.0, 500.0);
                            view_task.update(cx, |v, cx| {
                                v.handle_key_down(&synth_key("escape", None, false, false), window, cx);
                                if v.modals.pending_confirm_exit.is_some() {
                                    return Err(anyhow!(
                                        "Escape failed to dismiss Confirm Exit modal"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(60, cx).await;

                        // === L3 Scenario 20: Large File (16 MiB), Streaming Large Diff (4 MiB), Large Conflict & Hard RSS Gate ===
                        let active_repo = handle.update(cx, |_, _, cx| {
                            view_task.read(cx).active_repo_path()
                        })?;
                        {
                            use std::io::Write;
                            let run_git_fixture = |args: &[&str]| -> Result<()> {
                                let out = std::process::Command::new("git")
                                    .current_dir(&active_repo)
                                    .env("LC_ALL", "C")
                                    .args(args)
                                    .output()?;
                                if !out.status.success() {
                                    return Err(anyhow!(
                                        "fixture git {:?} failed: {}",
                                        args,
                                        String::from_utf8_lossy(&out.stderr)
                                    ));
                                }
                                Ok(())
                            };

                            // 1. 16 MiB untracked log with unique needle at ~75% offset.
                            let logs_dir = active_repo.join("logs");
                            fs::create_dir_all(&logs_dir)?;
                            let log_16mb = logs_dir.join("app_16mb.log");
                            {
                                let f = fs::File::create(&log_16mb)?;
                                let mut w = std::io::BufWriter::with_capacity(256 * 1024, f);
                                let total_lines = 260_000usize;
                                let needle_line = (total_lines * 3) / 4;
                                for i in 0..total_lines {
                                    if i == needle_line {
                                        writeln!(
                                            w,
                                            "2026-12-31T12:00:00Z ERROR VERIFY_NEEDLE_75PCT row={i:07} payload-ok"
                                        )?;
                                    } else {
                                        writeln!(
                                            w,
                                            "2026-12-31T12:00:00Z INFO  worker-heartbeat-msg row={i:07} payload-ok"
                                        )?;
                                    }
                                }
                                w.flush()?;
                            }

                            // 2. Tracked 4 MiB file + 4 MiB conflicted file (`:1:/:2:/:3:` stages).
                            let data_dir = active_repo.join("data");
                            fs::create_dir_all(&data_dir)?;
                            let tracked_4mb = data_dir.join("large_tracked.txt");
                            let conflict_4mb = data_dir.join("large_conflict.txt");
                            let write_4mb = |p: &Path, tag: &str| -> Result<()> {
                                let f = fs::File::create(p)?;
                                let mut w = std::io::BufWriter::with_capacity(256 * 1024, f);
                                for i in 0..70_000usize {
                                    if i == 0 {
                                        writeln!(w, "HEADER-{tag}-0000000 payload-0123456789abcdef0123456789abcdef")?;
                                    } else {
                                        writeln!(w, "ROW-{i:07} stable-payload-0123456789abcdef0123456789abcdef")?;
                                    }
                                }
                                w.flush()?;
                                Ok(())
                            };
                            write_4mb(&tracked_4mb, "BASE")?;
                            write_4mb(&conflict_4mb, "BASE")?;
                            run_git_fixture(&["add", "data/large_tracked.txt", "data/large_conflict.txt"])?;
                            run_git_fixture(&["commit", "-m", "fixture: add 4 MiB tracked & conflict base"])?;

                            let cur_branch = String::from_utf8_lossy(
                                &std::process::Command::new("git")
                                    .current_dir(&active_repo)
                                    .args(["rev-parse", "--abbrev-ref", "HEAD"])
                                    .output()?
                                    .stdout,
                            )
                            .trim()
                            .to_string();
                            run_git_fixture(&["checkout", "-b", "verify-large-conflict-side"])?;
                            write_4mb(&conflict_4mb, "THEIRS")?;
                            run_git_fixture(&["add", "data/large_conflict.txt"])?;
                            run_git_fixture(&["commit", "-m", "fixture: theirs 4 MiB edit"])?;

                            run_git_fixture(&["checkout", &cur_branch])?;
                            write_4mb(&conflict_4mb, "OURS")?;
                            run_git_fixture(&["add", "data/large_conflict.txt"])?;
                            run_git_fixture(&["commit", "-m", "fixture: ours 4 MiB edit"])?;

                            // Trigger a real merge conflict (exit 1 expected).
                            let _ = std::process::Command::new("git")
                                .current_dir(&active_repo)
                                .env("LC_ALL", "C")
                                .args(["merge", "verify-large-conflict-side"])
                                .output()?;

                            // Modify 5 lines at the tail of `data/large_tracked.txt`.
                            {
                                let mut f = fs::OpenOptions::new().append(true).open(&tracked_4mb)?;
                                for k in 0..5 {
                                    writeln!(f, "WORKING_EDIT_{k} streaming-diff-line")?;
                                }
                                f.flush()?;
                            }
                        }

                        // Refresh status cleanly & capture baseline RSS after closing prior scenario tabs.
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.close_all_center_tabs(cx);
                                v.reload_active_worktree_status(cx);
                            });
                        })?;
                        settle(300, cx).await;
                        let rss_before_trim =
                            graft_observability::memory::sample_process_rss_mb();
                        crate::workbench::reclaim_diff_and_os_heap();
                        // Render one clean post-trim frame so GPUI's already-allocated D3D11/font
                        // working set is resident before taking the baseline RSS measurement.
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 700.0, 260.0);
                        })?;
                        settle(120, cx).await;

                        let baseline_rss_mb =
                            graft_observability::memory::sample_process_rss_mb();
                        tracing::info!(rss_before_trim, baseline_rss_mb, "Scenario 20 RSS start");
                        let mut peak_rss_mb = baseline_rss_mb;
                        let mut record_rss = |label: &'static str| {
                            let cur = graft_observability::memory::sample_process_rss_mb();
                            tracing::info!(step = label, rss_mb = cur, "Scenario 20 RSS sample");
                            if cur > peak_rss_mb {
                                peak_rss_mb = cur;
                            }
                        };

                        // 20a. Open 16 MiB log, wait for background checkpoint indexing, sweep mouse/scroll.
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_project_file_tab("logs/app_16mb.log".to_string(), cx);
                            });
                        })?;
                        for _ in 0..40 {
                            settle(100, cx).await;
                            let ready = handle.update(cx, |_, _, cx| {
                                view_task.read(cx).center_tabs.files.iter().any(|t| {
                                    t.rel_path == "logs/app_16mb.log"
                                        && matches!(
                                            &t.content,
                                            crate::views::project_files::FileViewerContent::Large(h)
                                                if h.is_indexed()
                                        )
                                })
                            })?;
                            if ready {
                                break;
                            }
                        }
                        record_rss("20a_indexed");
                        handle.update(cx, |_, window, cx| -> anyhow::Result<()> {
                            let indexed_lines = view_task
                                .read(cx)
                                .center_tabs
                                .files
                                .iter()
                                .find(|t| t.rel_path == "logs/app_16mb.log")
                                .and_then(|t| match &t.content {
                                    crate::views::project_files::FileViewerContent::Large(h)
                                        if h.is_indexed() =>
                                    {
                                        Some(h.line_count())
                                    }
                                    _ => None,
                                })
                                .ok_or_else(|| {
                                    anyhow!("logs/app_16mb.log did not finish indexing as Large tab")
                                })?;
                            if indexed_lines < 200_000 {
                                return Err(anyhow!(
                                    "Expected >200k lines in 16 MiB log, got {indexed_lines}"
                                ));
                            }
                            dispatch_move(window, cx, 700.0, 260.0);
                            dispatch_scroll(window, cx, 700.0, 260.0, 0.0, -320.0);
                            dispatch_move(window, cx, 700.0, 420.0);
                            dispatch_scroll(window, cx, 700.0, 420.0, 0.0, 200.0);
                            Ok(())
                        })??;
                        settle(80, cx).await;
                        record_rss("20a_scrolled");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_file_viewer_find(false, window, cx);
                                v.file_find.query = "VERIFY_NEEDLE_75PCT".to_string();
                                v.start_large_file_search("logs/app_16mb.log", cx);
                            });
                        })?;
                        for _ in 0..40 {
                            settle(100, cx).await;
                            let done = handle.update(cx, |_, _, cx| {
                                view_task
                                    .read(cx)
                                    .center_tabs
                                    .files
                                    .iter()
                                    .find(|t| t.rel_path == "logs/app_16mb.log")
                                    .and_then(|t| match &t.content {
                                        crate::views::project_files::FileViewerContent::Large(h) => {
                                            h.search_progress().map(|p| p.done)
                                        }
                                        _ => None,
                                    })
                                    .unwrap_or(false)
                            })?;
                            if done {
                                break;
                            }
                        }
                        record_rss("20b_searched");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                let match_count = v
                                    .center_tabs
                                    .files
                                    .iter()
                                    .find(|t| t.rel_path == "logs/app_16mb.log")
                                    .and_then(|t| match &t.content {
                                        crate::views::project_files::FileViewerContent::Large(h) => {
                                            h.search_progress().map(|p| p.matches.len())
                                        }
                                        _ => None,
                                    })
                                    .unwrap_or(0);
                                if match_count != 1 {
                                    return Err(anyhow!(
                                        "Expected 1 streaming match for VERIFY_NEEDLE_75PCT, got {match_count}"
                                    ));
                                }
                                v.jump_large_file_match("logs/app_16mb.log", 1, cx);
                                v.open_file_viewer_goto(window, cx);
                                v.file_find.goto_input.update(cx, |inp, cx| {
                                    inp.set_value("10", window, cx);
                                });
                                v.submit_file_viewer_goto(window, cx);
                                Ok(())
                            })
                        })??;
                        settle(80, cx).await;
                        record_rss("20b_jumped");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.enter_large_file_edit_mode("logs/app_16mb.log", window, cx);
                                let handle_arc = v
                                    .center_tabs
                                    .files
                                    .iter()
                                    .find(|t| t.rel_path == "logs/app_16mb.log")
                                    .and_then(|t| match &t.content {
                                        crate::views::project_files::FileViewerContent::Large(h) => {
                                            Some(std::sync::Arc::clone(h))
                                        }
                                        _ => None,
                                    })
                                    .ok_or_else(|| anyhow!("missing LargeFileTabHandle"))?;
                                {
                                    let mut g = handle_arc.inner.lock().unwrap();
                                    let crate::views::large_file::LargeFileInner {
                                        text: Some(lt),
                                        editor_state,
                                        ..
                                    } = &mut *g
                                    else {
                                        return Err(anyhow!("LargeText not indexed"));
                                    };
                                    editor_state.set_cursor(0, lt.total_chars(), false);
                                    editor_state
                                        .replace_text(lt, None, "[VERIFY-EDIT] ")
                                        .map_err(|e| anyhow!("large edit failed: {e}"))?;
                                    if !lt.is_dirty() {
                                        return Err(anyhow!("LargeText must be dirty after edit"));
                                    }
                                    if !editor_state.undo(lt) || lt.is_dirty() {
                                        return Err(anyhow!("LargeText undo failed"));
                                    }
                                    if !editor_state.redo(lt) || !lt.is_dirty() {
                                        return Err(anyhow!("LargeText redo failed"));
                                    }
                                }
                                if v.active_dirty_file_path().as_deref()
                                    != Some("logs/app_16mb.log")
                                {
                                    return Err(anyhow!(
                                        "active_dirty_file_path did not report dirty large file"
                                    ));
                                }
                                v.save_large_file("logs/app_16mb.log", false, cx);
                                Ok(())
                            })
                        })??;
                        for _ in 0..40 {
                            settle(100, cx).await;
                            let clean = handle.update(cx, |_, _, cx| {
                                view_task.read(cx).active_dirty_file_path().is_none()
                            })?;
                            if clean {
                                break;
                            }
                        }
                        record_rss("20c_saved");
                        {
                            use std::io::Read as _;
                            let mut f = fs::File::open(active_repo.join("logs/app_16mb.log"))?;
                            let mut head = [0u8; 32];
                            let n = f.read(&mut head)?;
                            let head_str = String::from_utf8_lossy(&head[..n]);
                            if !head_str.starts_with("[VERIFY-EDIT] ") {
                                return Err(anyhow!(
                                    "Saved 16 MiB file did not start with [VERIFY-EDIT]: {head_str:?}"
                                ));
                            }
                        }
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.file_find.open = false;
                                v.close_center_file_tab("logs/app_16mb.log", cx);
                            });
                        })?;
                        settle(80, cx).await;
                        record_rss("20c_closed");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_working_diff_tab("data/large_tracked.txt".to_string(), cx);
                                v.select_working_file(
                                    "data/large_tracked.txt".to_string(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                            });
                        })?;
                        settle(400, cx).await;
                        record_rss("20d_diff_loaded");
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 980.0, 320.0);
                            view_task.update(cx, |v, cx| {
                                if v.diff_data.large_diff_meta.is_none() {
                                    return Err(anyhow!(
                                        "4 MiB tracked diff did not populate large_diff_meta"
                                    ));
                                }
                                v.action_stage_hunk_by_idx(0, cx);
                                Ok(())
                            })
                        })??;
                        settle(300, cx).await;
                        record_rss("20d_hunk_staged");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_working_diff_tab("data/large_conflict.txt".to_string(), cx);
                                v.select_working_file(
                                    "data/large_conflict.txt".to_string(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                            });
                        })?;
                        settle(400, cx).await;
                        record_rss("20e_conflict_loaded");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                if v.shell.workspace_mode
                                    == graft_ui_shell::WorkspaceMode::ThreeWayMerge
                                {
                                    return Err(anyhow!(
                                        "4 MiB conflicted file must NOT enter ThreeWayMerge"
                                    ));
                                }
                                if v.diff_data.large_conflict_notice.is_none() {
                                    return Err(anyhow!(
                                        "4 MiB conflicted file must set large_conflict_notice"
                                    ));
                                }
                                v.open_file_from_diff_banner(
                                    "data/large_conflict.txt".to_string(),
                                    window,
                                    cx,
                                );
                                Ok(())
                            })
                        })??;
                        settle(300, cx).await;
                        record_rss("20e_conflict_opened_large");
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                let opened_large = v.center_tabs.files.iter().any(|t| {
                                    t.rel_path == "data/large_conflict.txt"
                                        && matches!(
                                            &t.content,
                                            crate::views::project_files::FileViewerContent::Large(_)
                                        )
                                });
                                if !opened_large {
                                    return Err(anyhow!(
                                        "Open Full File from large conflict banner did not open Large tab"
                                    ));
                                }
                                v.close_all_center_tabs(cx);
                                Ok(())
                            })
                        })??;
                        settle(120, cx).await;
                        crate::workbench::reclaim_diff_and_os_heap();
                        settle(120, cx).await;

                        let final_rss_mb =
                            graft_observability::memory::sample_process_rss_mb();
                        let peak_delta_mb = peak_rss_mb.saturating_sub(baseline_rss_mb);
                        let final_ceiling_mb = if cfg!(debug_assertions) { 160 } else { 100 };
                        tracing::info!(
                            baseline_rss_mb,
                            peak_rss_mb,
                            peak_delta_mb,
                            final_rss_mb,
                            final_ceiling_mb,
                            "Scenario 20 Large File & Streaming Diff RSS gate"
                        );
                        if peak_delta_mb > 40 {
                            return Err(anyhow!(
                                "Scenario 20 peak RSS delta {peak_delta_mb} MiB exceeded 40 MiB ceiling (baseline={baseline_rss_mb}, peak={peak_rss_mb})"
                            ));
                        }
                        if final_rss_mb > final_ceiling_mb {
                            return Err(anyhow!(
                                "Scenario 20 post-close RSS {final_rss_mb} MiB exceeded {final_ceiling_mb} MiB ceiling"
                            ));
                        }

                        // 21. Native Markdown Preview (`Source | Split | Preview`, TOC, local PNG,
                        //     checkbox toggle, 1 MiB 2,500+ block doc) + Rich Diff (SBS & Unified)
                        //     + Revision Browser `.md` Preview + Hard 30 MiB RSS Gate.
                        {
                            use std::fmt::Write as _;
                            let docs_dir = active_repo.join("docs");
                            fs::create_dir_all(&docs_dir)?;

                            // 21.1 Generate real 128x128 local PNG fixture (`docs/sample.png`).
                            let sample_png = docs_dir.join("sample.png");
                            let png_img = image::RgbaImage::from_pixel(
                                128,
                                128,
                                image::Rgba([53, 116, 240, 255]),
                            );
                            png_img.save(&sample_png)?;

                            // 21.2 Rich GFM guide (`docs/guide.md`).
                            let guide_md = "\
# Graft Markdown Guide

## Overview

A paragraph with **bold**, *italic*, `inline_code`, and [Details](#details-section).

![Sample Diagram](sample.png)

> [!NOTE]
> Native GPUI Markdown preview with zero WebView overhead.

- [ ] Verify checkbox toggle
- [x] Already done task

| Column A | Column B | Column C |
| :--- | :---: | ---: |
| left | center | 42 |

```rust
fn verify_markdown() -> bool {
    true
}
```

### Details Section

<details>
<summary>Expandable Notes</summary>

Hidden detail paragraph inside details block.

</details>
";
                            fs::write(docs_dir.join("guide.md"), guide_md)?;

                            // Clean up Scenario 20's intentional merge conflict state before committing README.md.
                            let _ = std::process::Command::new("git")
                                .current_dir(&active_repo)
                                .env("LC_ALL", "C")
                                .args(["merge", "--abort"])
                                .output();

                            // 21.3 Ensure tracked `README.md` exists and has working-tree edits.
                            let readme_path = active_repo.join("README.md");
                            if !readme_path.exists() {
                                fs::write(
                                    &readme_path,
                                    "# Fixture Repo\n\nOriginal overview paragraph.\n\n## Removed Section\n\nWill be deleted.\n",
                                )?;
                                let st = std::process::Command::new("git")
                                    .current_dir(&active_repo)
                                    .env("LC_ALL", "C")
                                    .args(["add", "README.md"])
                                    .status()?;
                                if !st.success() {
                                    return Err(anyhow!("git add README.md failed"));
                                }
                                let st = std::process::Command::new("git")
                                    .current_dir(&active_repo)
                                    .env("LC_ALL", "C")
                                    .args(["commit", "-m", "fixture: add README.md"])
                                    .status()?;
                                if !st.success() {
                                    return Err(anyhow!("git commit README.md failed"));
                                }
                            }
                            fs::write(
                                &readme_path,
                                "# Fixture Repo\n\nUpdated overview paragraph with **Rich Diff** verification.\n\n## Added Section\n\nBrand new section added in working tree.\n",
                            )?;

                            // 21.4 Generate 1 MiB Markdown spec (> 2,500 blocks > SHED_BLOCKS).
                            let mut big_md = String::with_capacity(1024 * 1024 + 8192);
                            let mut sec = 0usize;
                            while big_md.len() < 1024 * 1024 {
                                writeln!(big_md, "## Spec Section {sec}\n")?;
                                writeln!(
                                    big_md,
                                    "Section `{sec}` covers **virtualized GPUI list rendering**, recursive vector shrinking, content-addressed Rich Diff alignment, and sliding-window cache shedding for large technical specifications so memory remains tightly bounded across Windows and macOS workstations.\n"
                                )?;
                                writeln!(
                                    big_md,
                                    "- Item {sec}.1: virtualize top-level blocks with GPUI variable-height list\n- [x] Item {sec}.2: evict off-screen images and derived syntax caches cleanly\n"
                                )?;
                                if sec.is_multiple_of(4) {
                                    writeln!(
                                        big_md,
                                        "```rust\nfn spec_{sec}(v: usize) -> usize {{\n    let clamped = v.min(1024);\n    clamped.saturating_add({sec})\n}}\n```\n"
                                    )?;
                                }
                                sec += 1;
                            }
                            fs::write(docs_dir.join("large_spec.md"), big_md)?;
                        }

                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.close_all_center_tabs(cx);
                                v.state.markdown_view_mode =
                                    crate::views::markdown::MarkdownViewMode::Preview;
                                v.reload_active_worktree_status(cx);
                            });
                            dispatch_move(window, cx, 700.0, 260.0);
                        })?;
                        settle(260, cx).await;
                        crate::workbench::reclaim_diff_and_os_heap();
                        handle.update(cx, |_, window, cx| {
                            dispatch_move(window, cx, 700.0, 260.0);
                        })?;
                        settle(120, cx).await;

                        let md_baseline_rss_mb =
                            graft_observability::memory::sample_process_rss_mb();
                        let mut md_peak_rss_mb = md_baseline_rss_mb;
                        let mut record_md_rss = |label: &'static str| {
                            let cur = graft_observability::memory::sample_process_rss_mb();
                            tracing::info!(step = label, rss_mb = cur, "Scenario 21 RSS sample");
                            if cur > md_peak_rss_mb {
                                md_peak_rss_mb = cur;
                            }
                        };

                        // 21a. Open `docs/guide.md` in default Preview mode, verify TOC, local PNG,
                        //      checkbox toggle, Split live re-parse, and Source toggle.
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_project_file_tab("docs/guide.md".to_string(), cx);
                            });
                        })?;
                        for _ in 0..30 {
                            settle(80, cx).await;
                            let ready = handle.update(cx, |_, _, cx| {
                                view_task
                                    .read(cx)
                                    .markdown_previews
                                    .contains_key("docs/guide.md")
                            })?;
                            if ready {
                                break;
                            }
                        }
                        settle(160, cx).await;
                        record_md_rss("21a_guide_preview");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                if v.state.markdown_view_mode
                                    != crate::views::markdown::MarkdownViewMode::Preview
                                {
                                    return Err(anyhow!(
                                        "docs/guide.md did not open in default Preview mode"
                                    ));
                                }
                                let st = v
                                    .markdown_previews
                                    .get("docs/guide.md")
                                    .ok_or_else(|| anyhow!("missing MarkdownPreviewState for docs/guide.md"))?;
                                if st.doc.toc.len() < 3 {
                                    return Err(anyhow!(
                                        "expected >= 3 TOC entries in docs/guide.md, got {}",
                                        st.doc.toc.len()
                                    ));
                                }
                                let cb_off = st
                                    .doc
                                    .blocks
                                    .iter()
                                    .find_map(|b| match b {
                                        graft_markdown::MdBlock::List { items, .. } => items
                                            .iter()
                                            .find_map(|it| it.checkbox_byte_offset),
                                        _ => None,
                                    })
                                    .ok_or_else(|| anyhow!("missing task checkbox byte offset"))?;
                                v.toggle_markdown_toc(
                                    &crate::views::markdown::render::MarkdownPreviewOwner::ProjectFile(
                                        "docs/guide.md".to_string(),
                                    ),
                                    cx,
                                );
                                if let Some(st2) = v.markdown_previews.get("docs/guide.md") {
                                    st2.jump_to_slug("details-section");
                                }
                                v.toggle_markdown_task_checkbox("docs/guide.md", cb_off, window, cx);
                                Ok(())
                            })?;
                            dispatch_move(window, cx, 720.0, 280.0);
                            dispatch_scroll(window, cx, 720.0, 280.0, 0.0, -160.0);
                            Ok::<_, anyhow::Error>(())
                        })??;
                        settle(200, cx).await;
                        record_md_rss("21a_guide_checkbox_toc");

                        // Verify checkbox write-through persisted `[x] Verify checkbox toggle`.
                        {
                            let disk_guide = fs::read_to_string(active_repo.join("docs/guide.md"))?;
                            if !disk_guide.contains("- [x] Verify checkbox toggle") {
                                return Err(anyhow!(
                                    "Markdown Preview checkbox toggle did not write through to docs/guide.md"
                                ));
                            }
                        }

                        // Switch to Split mode -> type live edit -> verify debounced preview updates -> discard & switch Source -> Preview.
                        let split_editor = handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.set_project_markdown_mode(
                                    "docs/guide.md",
                                    crate::views::markdown::MarkdownViewMode::Split,
                                    window,
                                    cx,
                                );
                                v.file_editor.editor.clone()
                            })
                        })?;
                        if let Some(ed) = split_editor {
                            handle.update(cx, |_, window, cx| {
                                ed.update(cx, |inp, cx| {
                                    inp.insert(
                                        "\n## Split Live Heading\n\nLive split body.\n",
                                        window,
                                        cx,
                                    );
                                });
                            })?;
                        }
                        settle(260, cx).await;
                        record_md_rss("21a_guide_split_live");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                let has_live = v
                                    .markdown_previews
                                    .get("docs/guide.md")
                                    .is_some_and(|st| {
                                        st.doc
                                            .toc
                                            .iter()
                                            .any(|e| e.title.contains("Split Live Heading"))
                                    });
                                if !has_live {
                                    return Err(anyhow!(
                                        "Split mode live edit did not update MarkdownPreviewState"
                                    ));
                                }
                                // Discard unsaved edit cleanly before switching modes.
                                v.exit_file_edit_mode(cx);
                                v.set_project_markdown_mode(
                                    "docs/guide.md",
                                    crate::views::markdown::MarkdownViewMode::Source,
                                    window,
                                    cx,
                                );
                                v.set_project_markdown_mode(
                                    "docs/guide.md",
                                    crate::views::markdown::MarkdownViewMode::Preview,
                                    window,
                                    cx,
                                );
                                Ok(())
                            })?;
                            dispatch_move(window, cx, 720.0, 300.0);
                            Ok::<_, anyhow::Error>(())
                        })??;
                        settle(120, cx).await;

                        // 21b. Open modified `README.md` in Diff -> Rich Diff (Side-by-Side & Unified)
                        //      -> switch back to Code Diff and verify hunk staging still works.
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_working_diff_tab("README.md".to_string(), cx);
                                v.select_working_file(
                                    "README.md".to_string(),
                                    DiffStagedScope::Unstaged,
                                    window,
                                    cx,
                                );
                            });
                        })?;
                        settle(320, cx).await;
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.set_diff_markdown_mode(
                                    crate::views::markdown::DiffMarkdownMode::Rich,
                                    cx,
                                );
                            });
                        })?;
                        for _ in 0..30 {
                            settle(60, cx).await;
                            let ready = handle.update(cx, |_, _, cx| {
                                view_task.read(cx).diff_data.markdown_rich_diff.is_some()
                            })?;
                            if ready {
                                break;
                            }
                        }
                        record_md_rss("21b_rich_diff_sbs");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                let rich = v
                                    .diff_data
                                    .markdown_rich_diff
                                    .as_ref()
                                    .ok_or_else(|| anyhow!("README.md Rich Diff did not load"))?;
                                if rich.rows.is_empty() {
                                    return Err(anyhow!("README.md Rich Diff rows were empty"));
                                }
                                v.diff_opts.view_mode = DiffViewMode::Unified;
                                cx.notify();
                                Ok(())
                            })?;
                            dispatch_move(window, cx, 960.0, 320.0);
                            dispatch_scroll(window, cx, 960.0, 320.0, 0.0, -180.0);
                            Ok::<_, anyhow::Error>(())
                        })??;
                        settle(120, cx).await;
                        record_md_rss("21b_rich_diff_unified");
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                v.diff_opts.view_mode = DiffViewMode::SideBySide;
                                v.set_diff_markdown_mode(
                                    crate::views::markdown::DiffMarkdownMode::Code,
                                    cx,
                                );
                                if v.diff_data.markdown_rich_diff.is_some() {
                                    return Err(anyhow!(
                                        "Switching back to Code Diff must drop markdown_rich_diff"
                                    ));
                                }
                                v.action_stage_hunk_by_idx(0, cx);
                                Ok(())
                            })
                        })??;
                        settle(260, cx).await;

                        // 21c. Open `1 MiB` `docs/large_spec.md` (> 2,500 blocks > SHED_BLOCKS),
                        //      sweep real ScrollWheel top/middle/bottom, close all tabs, verify cleanup.
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.open_project_file_tab("docs/large_spec.md".to_string(), cx);
                            });
                        })?;
                        for _ in 0..40 {
                            settle(80, cx).await;
                            let ready = handle.update(cx, |_, _, cx| {
                                view_task
                                    .read(cx)
                                    .markdown_previews
                                    .contains_key("docs/large_spec.md")
                            })?;
                            if ready {
                                break;
                            }
                        }
                        record_md_rss("21c_large_spec_loaded");
                        handle.update(cx, |_, window, cx| {
                            view_task.update(cx, |v, _| -> anyhow::Result<()> {
                                let blocks = v
                                    .markdown_previews
                                    .get("docs/large_spec.md")
                                    .map(|s| s.doc.blocks.len())
                                    .unwrap_or(0);
                                if blocks <= graft_markdown::SHED_BLOCKS {
                                    return Err(anyhow!(
                                        "docs/large_spec.md expected > SHED_BLOCKS, got {blocks}"
                                    ));
                                }
                                Ok(())
                            })?;
                            dispatch_move(window, cx, 720.0, 320.0);
                            dispatch_scroll(window, cx, 720.0, 320.0, 0.0, -480.0);
                            dispatch_scroll(window, cx, 720.0, 320.0, 0.0, -480.0);
                            dispatch_scroll(window, cx, 720.0, 320.0, 0.0, 480.0);
                            Ok::<_, anyhow::Error>(())
                        })??;
                        settle(120, cx).await;
                        record_md_rss("21c_large_spec_scrolled");

                        // 21d. Revision Browser `.md` Preview check.
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.action_show_repo_at_revision("HEAD".to_string(), cx);
                            });
                        })?;
                        for _ in 0..25 {
                            settle(80, cx).await;
                            let ready = handle.update(cx, |_, _, cx| {
                                view_task.read(cx).modals.revision_browser.is_some()
                            })?;
                            if ready {
                                break;
                            }
                        }
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| {
                                v.select_revision_browser_file("README.md".to_string(), cx);
                            });
                        })?;
                        settle(220, cx).await;
                        record_md_rss("21d_revision_browser_md");
                        handle.update(cx, |_, _, cx| {
                            view_task.update(cx, |v, cx| -> anyhow::Result<()> {
                                let has_rb_md = v
                                    .modals
                                    .revision_browser
                                    .as_ref()
                                    .and_then(|rb| rb.markdown_preview.as_ref())
                                    .is_some();
                                if !has_rb_md {
                                    return Err(anyhow!(
                                        "Revision Browser did not populate Markdown preview for README.md"
                                    ));
                                }
                                v.modals.revision_browser = None;
                                v.close_all_center_tabs(cx);
                                v.evict_all_markdown_images(cx);
                                let retained_imgs = v.markdown_image_cache.borrow().ready_count();
                                if retained_imgs != 0 {
                                    return Err(anyhow!(
                                        "Expected 0 retained Markdown images after close, got {retained_imgs}"
                                    ));
                                }
                                Ok(())
                            })
                        })??;
                        settle(120, cx).await;
                        crate::workbench::reclaim_diff_and_os_heap();
                        settle(120, cx).await;

                        let md_final_rss_mb =
                            graft_observability::memory::sample_process_rss_mb();
                        let md_peak_delta_mb = md_peak_rss_mb.saturating_sub(md_baseline_rss_mb);
                        tracing::info!(
                            baseline_rss_mb = md_baseline_rss_mb,
                            peak_rss_mb = md_peak_rss_mb,
                            peak_delta_mb = md_peak_delta_mb,
                            final_rss_mb = md_final_rss_mb,
                            final_ceiling_mb,
                            "Scenario 21 Markdown Preview & Rich Diff RSS gate"
                        );
                        if md_peak_delta_mb > 30 {
                            return Err(anyhow!(
                                "Scenario 21 Markdown peak RSS delta {md_peak_delta_mb} MiB exceeded 30 MiB ceiling (baseline={md_baseline_rss_mb}, peak={md_peak_rss_mb})"
                            ));
                        }
                        if md_final_rss_mb > final_ceiling_mb {
                            return Err(anyhow!(
                                "Scenario 21 post-close RSS {md_final_rss_mb} MiB exceeded {final_ceiling_mb} MiB ceiling"
                            ));
                        }

                        // === L3 Scenario 22: Diff Horizontal Scrollbar Persistence Across Tab Switches + !soft_wrap Text Selection ===
                        {
                            // Create a modified file with long lines (>160 chars) so both Side-by-Side
                            // and Unified views have deterministic horizontal overflow.
                            let long_rel = "src/long_diff_demo.rs";
                            let long_path = main_repo.join(long_rel);
                            let base_line = "pub fn compute_sku_matching_rule_with_extended_parameters(rule_id: u64, supplier_code: &str, warehouse_region: &str, fallback_strategy: &str) -> bool { true }\n";
                            let mod_line = "pub fn compute_sku_matching_rule_with_extended_parameters(rule_id: u64, supplier_code: &str, warehouse_region: &str, fallback_strategy: &str) -> bool { rule_id > 0 }\n";
                            fs::write(&long_path, format!("{base_line}{base_line}{base_line}"))?;
                            for git_args in [
                                vec!["add", long_rel],
                                vec!["commit", "-m", "fixture: add long diff demo"],
                            ] {
                                let st = std::process::Command::new("git")
                                    .current_dir(&main_repo)
                                    .env("LC_ALL", "C")
                                    .args(&git_args)
                                    .status()?;
                                if !st.success() {
                                    return Err(anyhow!("git {:?} failed", git_args));
                                }
                            }
                            fs::write(&long_path, format!("{mod_line}{base_line}{base_line}"))?;

                            let key_long = crate::workbench::DiffTabKey::WorkingFile {
                                path: long_rel.to_string(),
                            };
                            let key_readme = crate::workbench::DiffTabKey::WorkingFile {
                                path: "README.md".to_string(),
                            };

                            handle.update(cx, |_, window, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.diff_opts.view_mode = DiffViewMode::SideBySide;
                                    v.diff_opts.soft_wrap = false;
                                    v.diff_opts.all_files_mode = false;
                                    v.diff_data.continuous_state = None;
                                    v.open_working_diff_tab(long_rel.to_string(), cx);
                                    v.select_working_file(
                                        long_rel.to_string(),
                                        DiffStagedScope::Unstaged,
                                        window,
                                        cx,
                                    );
                                });
                            })?;
                            settle(260, cx).await;

                            let assert_hscroll_visible = |label: &str,
                                                          handle: &AnyWindowHandle,
                                                          view_task: &Entity<GraftWindow>,
                                                          cx: &mut AsyncApp|
                             -> Result<()> {
                                handle.update(cx, |_, window, cx| {
                                    let win_h = f32::from(window.bounds().size.height);
                                    let bounds = view_task
                                        .read(cx)
                                        .diff_viewport
                                        .last_hscroll_bar_bounds
                                        .get();
                                    let w = f32::from(bounds.size.width);
                                    let h = f32::from(bounds.size.height);
                                    let bottom = f32::from(bounds.bottom());
                                    if w < 120.0 || h < 8.0 || bottom > win_h + 1.0 {
                                        return Err(anyhow!(
                                            "Scenario 22 ({label}): Side-by-Side horizontal scrollbar missing or clipped (w={w:.1}, h={h:.1}, bottom={bottom:.1}, win_h={win_h:.1})"
                                        ));
                                    }
                                    Ok(())
                                })?
                            };

                            assert_hscroll_visible("initial_open", &handle, &view_task, cx)?;

                            // Switch to Git Log tab, then click back to Diff tab -> hscroll must remain visible.
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.center_tabs.active = crate::workbench::CenterTab::GitLog;
                                    cx.notify();
                                });
                            })?;
                            settle(100, cx).await;
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.activate_center_diff_tab(key_long.clone(), cx);
                                });
                            })?;
                            settle(160, cx).await;
                            assert_hscroll_visible("after_git_log_switch", &handle, &view_task, cx)?;

                            // Switch to a Project File tab, then click back to Diff tab -> hscroll must remain visible.
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.open_project_file_tab("src/engine.rs".to_string(), cx);
                                });
                            })?;
                            settle(160, cx).await;
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.activate_center_diff_tab(key_long.clone(), cx);
                                });
                            })?;
                            settle(160, cx).await;
                            assert_hscroll_visible("after_file_tab_switch", &handle, &view_task, cx)?;

                            // Switch to a second Diff tab, then click back to the first Diff tab -> hscroll must remain visible.
                            handle.update(cx, |_, window, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.open_working_diff_tab("README.md".to_string(), cx);
                                    v.select_working_file(
                                        "README.md".to_string(),
                                        DiffStagedScope::Unstaged,
                                        window,
                                        cx,
                                    );
                                });
                            })?;
                            settle(200, cx).await;
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.activate_center_diff_tab(key_long.clone(), cx);
                                });
                            })?;
                            settle(200, cx).await;
                            assert_hscroll_visible("after_second_diff_switch", &handle, &view_task, cx)?;

                            // Verify real mouse drag text selection works when `!soft_wrap` (both unscrolled and horizontally scrolled).
                            let (orig_x, orig_y) = handle.update(cx, |_, _, cx| {
                                let v = view_task.read(cx);
                                (
                                    v.diff_viewport.left_code_origin_x.get(),
                                    v.diff_viewport.left_code_origin_y.get(),
                                )
                            })?;
                            if orig_x <= 10.0 || orig_y <= 10.0 {
                                return Err(anyhow!(
                                    "Scenario 22: left_code_origin was not measured (x={orig_x:.1}, y={orig_y:.1})"
                                ));
                            }
                            let drag_y = orig_y + 10.0;
                            handle.update(cx, |_, window, cx| {
                                let start = point(px(orig_x + 18.0), px(drag_y));
                                let end = point(px(orig_x + 130.0), px(drag_y));
                                let _ = window.dispatch_event(
                                    PlatformInput::MouseDown(MouseDownEvent {
                                        button: MouseButton::Left,
                                        position: start,
                                        modifiers: Modifiers::default(),
                                        click_count: 1,
                                        first_mouse: false,
                                    }),
                                    cx,
                                );
                                let _ = window.dispatch_event(
                                    PlatformInput::MouseMove(MouseMoveEvent {
                                        position: end,
                                        pressed_button: Some(MouseButton::Left),
                                        modifiers: Modifiers::default(),
                                    }),
                                    cx,
                                );
                                let _ = window.dispatch_event(
                                    PlatformInput::MouseUp(MouseUpEvent {
                                        button: MouseButton::Left,
                                        position: end,
                                        modifiers: Modifiers::default(),
                                        click_count: 1,
                                    }),
                                    cx,
                                );
                            })?;
                            settle(80, cx).await;
                            handle.update(cx, |_, _, cx| {
                                let v = view_task.read(cx);
                                let sel_text = v.extract_selected_diff_text();
                                if sel_text.as_deref().unwrap_or("").is_empty() {
                                    return Err(anyhow!(
                                        "Scenario 22: mouse drag text selection in !soft_wrap Side-by-Side Diff produced empty selection (orig=({orig_x:.1},{orig_y:.1}), sel={:?})",
                                        v.diff_viewport.selection
                                    ));
                                }
                                Ok(())
                            })??;

                            // Also scroll horizontally and verify drag-selection still hits text past the initial viewport.
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.diff_viewport.selection = None;
                                    v.scroll_diff_horizontal(180.0, 600.0, 600.0, cx);
                                    v.notify_diff_viewer(cx);
                                });
                            })?;
                            settle(100, cx).await;
                            let (scrolled_orig_x, scrolled_orig_y) = handle.update(cx, |_, _, cx| {
                                let v = view_task.read(cx);
                                (
                                    v.diff_viewport.left_code_origin_x.get(),
                                    v.diff_viewport.left_code_origin_y.get(),
                                )
                            })?;
                            handle.update(cx, |_, window, cx| {
                                let visible_x = orig_x + 40.0;
                                let start = point(px(visible_x), px(scrolled_orig_y + 10.0));
                                let end = point(px(visible_x + 110.0), px(scrolled_orig_y + 10.0));
                                let _ = window.dispatch_event(
                                    PlatformInput::MouseDown(MouseDownEvent {
                                        button: MouseButton::Left,
                                        position: start,
                                        modifiers: Modifiers::default(),
                                        click_count: 1,
                                        first_mouse: false,
                                    }),
                                    cx,
                                );
                                let _ = window.dispatch_event(
                                    PlatformInput::MouseMove(MouseMoveEvent {
                                        position: end,
                                        pressed_button: Some(MouseButton::Left),
                                        modifiers: Modifiers::default(),
                                    }),
                                    cx,
                                );
                                let _ = window.dispatch_event(
                                    PlatformInput::MouseUp(MouseUpEvent {
                                        button: MouseButton::Left,
                                        position: end,
                                        modifiers: Modifiers::default(),
                                        click_count: 1,
                                    }),
                                    cx,
                                );
                            })?;
                            settle(80, cx).await;
                            handle.update(cx, |_, _, cx| {
                                let v = view_task.read(cx);
                                let sel_text = v.extract_selected_diff_text();
                                if sel_text.as_deref().unwrap_or("").is_empty() {
                                    return Err(anyhow!(
                                        "Scenario 22: scrolled !soft_wrap mouse drag produced empty selection (scrolled_orig_x={scrolled_orig_x:.1}, sel={:?})",
                                        v.diff_viewport.selection
                                    ));
                                }
                                Ok(())
                            })??;

                            // Verify Unified Diff mode (!soft_wrap) also has horizontal overflow scrollability.
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.diff_opts.view_mode = DiffViewMode::Unified;
                                    v.notify_diff_viewer(cx);
                                    cx.notify();
                                });
                            })?;
                            settle(140, cx).await;
                            handle.update(cx, |_, _, cx| {
                                let max_x = f32::from(
                                    view_task.read(cx).diff_data.body_scroll_handle.max_offset().x,
                                );
                                if max_x <= 1.0 {
                                    return Err(anyhow!(
                                        "Scenario 22: Unified Diff (!soft_wrap) horizontal max_offset().x={max_x:.1} should be > 1.0"
                                    ));
                                }
                                Ok(())
                            })??;

                            // Restore default mode & clean up Scenario 22 tabs.
                            handle.update(cx, |_, _, cx| {
                                view_task.update(cx, |v, cx| {
                                    v.diff_opts.view_mode = DiffViewMode::SideBySide;
                                    v.close_center_diff_tab(&key_readme, cx);
                                    v.close_center_diff_tab(&key_long, cx);
                                    v.force_close_center_file_tab("src/engine.rs", cx);
                                });
                            })?;
                            settle(80, cx).await;
                        }

                        Ok(())
                    }
                    .await;

                    if let Ok(mut guard) = outcome_win.lock() {
                        *guard = Some(result);
                    }
                    cx.update(|cx| cx.quit());
                })
                .detach();

                root
            })
            .detach_and_log_err(cx);
        });

    outcome
        .lock()
        .ok()
        .and_then(|mut g| g.take())
        .unwrap_or_else(|| Err(anyhow!("UI verification exited without recording a result")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_git_core::pool::GitReadPool;

    #[core::prelude::v1::test]
    fn fixture_repo_creates_commits_worktrees_mm_file_and_three_way_stages() {
        let fixture = build_capture_fixture_repo().expect("fixture build");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("rt");
        let pool = GitReadPool::new(2);

        let (wts, commits, status, stages) = rt.block_on(async {
            let wts = pool
                .list_worktrees(&fixture.main_repo)
                .await
                .expect("worktrees");
            let commits = pool
                .load_commit_log(&fixture.main_repo, 0, 50)
                .await
                .expect("commits");
            let status = pool.read_status(&fixture.main_repo).await.expect("status");
            let stages = pool
                .read_merge_stages(&fixture.main_repo, "src/conflict_demo.rs")
                .await
                .expect("merge stages");
            (wts, commits, status, stages)
        });

        assert!(wts.len() >= 2, "expected main + linked worktree");
        assert!(commits.len() >= 5, "expected multi-commit DAG");
        assert!(
            commits.iter().any(|c| c.parents.len() >= 2),
            "expected merge commit for hollow ring & 2-lane DAG"
        );
        let engine_mm = status
            .iter()
            .find(|e| e.path == "src/engine.rs")
            .expect("engine.rs status");
        assert!(
            engine_mm.staged.is_some() && engine_mm.unstaged.is_some(),
            "expected partially staged MM file"
        );
        let (base, local, remote) = stages.expect("real :1:/:2:/:3: stages");
        assert!(base.contains("8080"));
        assert!(local.contains("8443") && local.contains("/v2/local"));
        assert!(remote.contains("8080") && remote.contains("/v2/remote"));
    }

    #[core::prelude::v1::test]
    fn ui_and_gpui_safety_guardrails() {
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root");
        let crates_dir = workspace_root.join("crates");
        let views_dir = workspace_root.join("crates/app/src/views");

        fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    collect_rs_files(&path, out);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }

        /// Strip only the trailing `#[cfg(test)] mod ...` block without truncating
        /// files that declare `#[cfg(test)] use ...` or `#[cfg(test)] fn ...` near the top.
        fn strip_test_module(src: &str) -> &str {
            let mut offset = 0usize;
            while let Some(pos) = src[offset..].find("#[cfg(test)]") {
                let abs = offset + pos;
                let after = src[abs + "#[cfg(test)]".len()..].trim_start();
                if after.starts_with("mod ") {
                    return &src[..abs];
                }
                offset = abs + "#[cfg(test)]".len();
            }
            src
        }

        // 1. Prevent GPUI 0.3 `must call prepaint before paint` panic:
        //    never pair `.hidden()` with `.group_hover(` in any crate.
        let mut all_rs = Vec::new();
        collect_rs_files(&crates_dir, &mut all_rs);
        for file in &all_rs {
            let src = fs::read_to_string(file).expect("read rs");
            let code_before_tests = strip_test_module(&src);
            if code_before_tests.contains(".hidden()")
                && code_before_tests.contains(".group_hover(")
            {
                panic!(
                    "GPUI prepaint/paint hazard in {}: `.hidden()` combined with `.group_hover(` causes `must call prepaint before paint` panic. Use `.opacity(0.0).group_hover(..., |s| s.opacity(1.0))` instead.",
                    file.display()
                );
            }
        }

        // 2. Enforce AGENTS.md §5 ui-shell & typography guardrails in crates/app/src/views/.
        let mut view_rs = Vec::new();
        collect_rs_files(&views_dir, &mut view_rs);
        assert!(!view_rs.is_empty(), "expected view source files");
        for file in &view_rs {
            let src = fs::read_to_string(file).expect("read view rs");
            let code_before_tests = strip_test_module(&src);
            for (needle, reason) in [
                (
                    "gpui_kit::component::input",
                    "import IntTextField/IntTextArea/IntCodeEditor from graft_ui_shell::components",
                ),
                (
                    "gpui_kit::component::scroll",
                    "import ScrollableElement/IntScrollbar from graft_ui_shell::components",
                ),
                (
                    ".overflow_scroll(",
                    "use .overflow_scrollbar() instead of raw .overflow_scroll()",
                ),
                (
                    ".overflow_x_scroll(",
                    "use .overflow_x_scrollbar() instead of raw .overflow_x_scroll()",
                ),
                (
                    ".overflow_y_scroll(",
                    "use .overflow_y_scrollbar() instead of raw .overflow_y_scroll()",
                ),
                (
                    "icon_svg_sized(",
                    "use p.icon(path, IconSize::..., color) instead of icon_svg_sized()",
                ),
                (
                    ".text_size(px(",
                    "use p.font(...) or p.code_font(...) instead of raw .text_size(px(...))",
                ),
                (
                    ".shadow_lg(",
                    "use p.overlay_shadow() or ui-shell popover components instead of raw .shadow_lg()",
                ),
                (
                    ".shadow_md(",
                    "use p.overlay_shadow() or ui-shell popover components instead of raw .shadow_md()",
                ),
                (
                    "rgb(0x",
                    "use IntUiTokens from palette instead of hardcoded hex rgb(0x...)",
                ),
                (
                    ".font_family(\"",
                    "use p.ui_font or p.mono_font instead of hardcoded .font_family(\"...\")",
                ),
                (
                    "svg().path(",
                    "use p.icon(path, IconSize::..., color) instead of raw svg().path(...)",
                ),
                (
                    ".font(10.5)",
                    "use integer IntelliJ type scale (11/12/13/15/18) instead of fractional 10.5px",
                ),
                (
                    ".font(11.5)",
                    "use integer IntelliJ type scale (11/12/13/15/18) instead of fractional 11.5px",
                ),
                (
                    ".font(12.5)",
                    "use integer IntelliJ type scale (11/12/13/15/18) instead of fractional 12.5px",
                ),
                (
                    ".code_font(12.5)",
                    "use integer code type scale (11/12/13) instead of fractional 12.5px",
                ),
            ] {
                assert!(
                    !code_before_tests.contains(needle),
                    "AGENTS.md guardrail violation in {}: found `{needle}` — {reason}",
                    file.display()
                );
            }
        }

        // 2b. Large-file architecture guardrails (zero mmap in crates/large-text, virtualized viewer + scrollbar).
        let large_text_cargo =
            fs::read_to_string(workspace_root.join("crates/large-text/Cargo.toml"))
                .expect("read large-text Cargo.toml");
        assert!(
            !large_text_cargo.contains("memmap2"),
            "crates/large-text must never use memmap2 (SIGBUS risk on external truncation)"
        );
        let mut large_text_rs = Vec::new();
        collect_rs_files(
            &workspace_root.join("crates/large-text/src"),
            &mut large_text_rs,
        );
        assert!(!large_text_rs.is_empty(), "expected large-text src files");
        for file in &large_text_rs {
            let src = fs::read_to_string(file).expect("read large-text rs");
            let code = strip_test_module(&src);
            assert!(
                !code.contains("memmap2") && !code.contains("libc::mmap"),
                "crates/large-text must never mmap user files: {}",
                file.display()
            );
        }
        let large_file_view =
            fs::read_to_string(views_dir.join("large_file.rs")).expect("read large_file.rs");
        let large_file_code = strip_test_module(&large_file_view);
        assert!(
            large_file_code.contains("\"large-file-vlist\"")
                && large_file_code.contains("IntScrollbar::vertical"),
            "large_file.rs must render via virtualized uniform_list(\"large-file-vlist\") + IntScrollbar::vertical"
        );

        // 2c. Markdown architecture guardrails (zero WebView, default-features = false on pulldown-cmark,
        //     GPUI variable-height list() virtualization + IntScrollbar::vertical).
        let md_cargo = fs::read_to_string(workspace_root.join("crates/markdown/Cargo.toml"))
            .expect("read markdown Cargo.toml");
        assert!(
            md_cargo.contains("default-features = false"),
            "crates/markdown/Cargo.toml must disable pulldown-cmark default features"
        );
        for forbidden in ["wry", "webkit", "cef", "chromium", "tauri", "tao"] {
            assert!(
                !md_cargo.contains(forbidden),
                "crates/markdown/Cargo.toml must never depend on WebView crate `{forbidden}`"
            );
        }
        let md_render = fs::read_to_string(views_dir.join("markdown/render.rs"))
            .expect("read markdown/render.rs");
        let md_render_code = strip_test_module(&md_render);
        assert!(
            md_render_code.contains("list(") && md_render_code.contains("IntScrollbar::vertical"),
            "markdown/render.rs must virtualize top-level blocks with GPUI `list(` + `IntScrollbar::vertical`"
        );

        // 3. Verify every `"icons/...svg"` literal referenced in any crate resolves via GraftAssets.
        let assets = crate::assets::GraftAssets;
        for file in &all_rs {
            let src = fs::read_to_string(file).expect("read rs");
            let code_before_tests = strip_test_module(&src);
            let mut rest = code_before_tests;
            while let Some(idx) = rest.find("\"icons/") {
                let after_quote = &rest[idx + 1..];
                if let Some(end_quote) = after_quote.find('"') {
                    let candidate = &after_quote[..end_quote];
                    if candidate.ends_with(".svg")
                        && !candidate.contains('{')
                        && !candidate.contains('*')
                    {
                        let found = <crate::assets::GraftAssets as gpui::AssetSource>::load(
                            &assets, candidate,
                        )
                        .ok()
                        .flatten()
                        .is_some();
                        assert!(
                            found,
                            "Missing SVG icon asset referenced in {}: `{candidate}` is not registered in crates/app/src/assets.rs",
                            file.display()
                        );
                    }
                    rest = &after_quote[end_quote + 1..];
                } else {
                    break;
                }
            }
        }

        // 4. Commit panel virtualization & allocation regression guardrails.
        let changes_rs = fs::read_to_string(workspace_root.join("crates/app/src/views/changes.rs"))
            .expect("read views/changes.rs");
        let changes_code = strip_test_module(&changes_rs);
        assert!(
            changes_code.contains("uniform_list(")
                && changes_code.contains("\"changes-tree-vlist\""),
            "Commit panel regression: changes.rs must virtualize rows with `uniform_list(\"changes-tree-vlist\", ...)`"
        );
        assert!(
            changes_code.contains("IntScrollbar::vertical(&self.changes_tree.scroll_handle)"),
            "Commit panel regression: changes.rs must attach `IntScrollbar::vertical(&self.changes_tree.scroll_handle)` to the virtualized list"
        );
        let workbench_rs = fs::read_to_string(workspace_root.join("crates/app/src/workbench.rs"))
            .expect("read workbench.rs");
        assert!(
            workbench_rs.contains("fn ensure_changes_flat_cache"),
            "Commit panel regression: workbench.rs must maintain cached flat rows via `ensure_changes_flat_cache`"
        );
        if let Some(sync_start) = workbench_rs.find("fn sync_commit_checked_paths") {
            let sync_body = &workbench_rs[sync_start..];
            let sync_end = sync_body
                .find("fn ensure_changes_flat_cache")
                .unwrap_or(sync_body.len());
            assert!(
                !sync_body[..sync_end].contains("status_entries.clone()"),
                "Commit panel regression: sync_commit_checked_paths must borrow status_entries as a slice instead of cloning the full Vec"
            );
        }

        // 5. Diff viewer quadratic memory regression guardrail:
        //    never clone a full DiffHunk inside diff render loops or click closures
        //    (capture `hunk_idx: usize` and look up `&DiffHunk` on click instead).
        let diff_dir = workspace_root.join("crates/app/src/views/diff");
        let mut diff_rs = Vec::new();
        collect_rs_files(&diff_dir, &mut diff_rs);
        assert!(!diff_rs.is_empty(), "expected diff view source files");
        for file in &diff_rs {
            let src = fs::read_to_string(file).expect("read diff view rs");
            let code_before_tests = strip_test_module(&src);
            assert!(
                !code_before_tests.contains("hunk.clone()"),
                "Diff viewer quadratic memory hazard in {}: do not call `hunk.clone()` during render; capture `hunk_idx: usize` and use `action_*_by_idx` instead.",
                file.display()
            );
        }

        // 6. Virtualization & full-buffer clone guardrails for high-cardinality views.
        let agents_rs = fs::read_to_string(workspace_root.join("crates/app/src/views/agents.rs"))
            .expect("read views/agents.rs");
        let agents_code = strip_test_module(&agents_rs);
        assert!(
            agents_code.contains("\"agent-log-vlist\"") && !agents_code.contains("logs.snapshot()"),
            "Agent Logs regression: agents.rs must virtualize log lines via `agent-log-vlist` without calling `logs.snapshot()` per frame"
        );
        let overlays_rs =
            fs::read_to_string(workspace_root.join("crates/app/src/views/overlays.rs"))
                .expect("read views/overlays.rs");
        let overlays_code = strip_test_module(&overlays_rs);
        assert!(
            overlays_code.contains("\"rev-browser-file-vlist\"")
                && overlays_code.contains("\"commit-compare-file-vlist\""),
            "Modal virtualization regression: RevisionBrowser and CommitCompare file lists must use `uniform_list`"
        );
        assert!(
            !changes_code.contains("patch_preview.clone()"),
            "Changes regression: render must borrow `self.modals.patch_preview.as_ref()` instead of cloning the full patch every frame"
        );
    }
}
