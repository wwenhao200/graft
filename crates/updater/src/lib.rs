// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/wwenhao200/graft/releases/latest/download/latest.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifest {
    pub version: String,
    pub pub_date: String,
    pub notes_en: String,
    pub notes_zh: String,
    pub platforms: HashMap<String, PlatformAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlatformAsset {
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    WindowsInstaller,
    WindowsPortable,
    MacOsApp,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateDecision {
    DisabledByPackageManager,
    UpToDate,
    UpdateAvailable(PlatformAsset),
}

pub fn current_platform_key() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x86_64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64")
    )))]
    {
        "unsupported"
    }
}

/// Detect how the current Graft binary was installed (Windows Inno Setup installer,
/// Windows portable ZIP, macOS `.app` bundle, or other).
pub fn detect_install_kind(exe_path: &Path) -> InstallKind {
    let s = exe_path.to_string_lossy();
    if s.contains(".app/Contents/MacOS/") {
        return InstallKind::MacOsApp;
    }
    let is_windows_exe = cfg!(target_os = "windows")
        || exe_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if is_windows_exe {
        if let Some(dir) = exe_path.parent()
            && (dir.join("unins000.exe").is_file() || dir.join("unins001.exe").is_file())
        {
            return InstallKind::WindowsInstaller;
        }
        return InstallKind::WindowsPortable;
    }
    InstallKind::Other
}

/// Return ordered candidate `latest.json` platform keys for the running executable.
/// Windows installer builds prefer `windows-x86_64-setup` and fall back to `windows-x86_64`.
pub fn preferred_platform_keys(exe_path: &Path) -> Vec<&'static str> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        if detect_install_kind(exe_path) == InstallKind::WindowsInstaller {
            return vec!["windows-x86_64-setup", "windows-x86_64"];
        }
        vec!["windows-x86_64"]
    }
    #[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
    {
        let _ = exe_path;
        vec![current_platform_key()]
    }
}

/// Detect whether Graft is installed via a read-only package manager (e.g. Homebrew on macOS).
pub fn is_managed_by_package_manager(exe_path: &Path) -> bool {
    let s = exe_path.to_string_lossy();
    s.starts_with("/opt/homebrew/") || s.starts_with("/usr/local/Cellar/")
}

pub fn select_update_asset(
    manifest: &ReleaseManifest,
    current_version: &str,
    exe_path: &Path,
    platform_key: &str,
) -> Result<UpdateDecision> {
    select_update_asset_for_keys(manifest, current_version, exe_path, &[platform_key])
}

pub fn select_update_asset_for_keys(
    manifest: &ReleaseManifest,
    current_version: &str,
    exe_path: &Path,
    platform_keys: &[&str],
) -> Result<UpdateDecision> {
    if is_managed_by_package_manager(exe_path) {
        return Ok(UpdateDecision::DisabledByPackageManager);
    }
    if !is_newer(current_version, &manifest.version)? {
        return Ok(UpdateDecision::UpToDate);
    }
    for key in platform_keys {
        if let Some(asset) = manifest.platforms.get(*key) {
            return Ok(UpdateDecision::UpdateAvailable(asset.clone()));
        }
    }
    Ok(UpdateDecision::UpToDate)
}

pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = hex::encode(hasher.finalize());
    actual.eq_ignore_ascii_case(expected_hex.trim())
}

pub fn is_newer(current: &str, candidate: &str) -> Result<bool> {
    let cur = semver::Version::parse(current.trim_start_matches('v'))?;
    let next = semver::Version::parse(candidate.trim_start_matches('v'))?;
    Ok(next > cur)
}

/// Parse a `latest.json` release manifest payload.
pub fn parse_release_manifest(raw: &str) -> Result<ReleaseManifest> {
    serde_json::from_str(raw).context("failed to parse release manifest JSON")
}

/// Derive a safe filename from an asset download URL.
pub fn asset_filename_from_url(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let candidate = without_query.rsplit('/').next().unwrap_or("");
    let sanitized: String = candidate
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        "graft-update.bin".to_string()
    } else {
        sanitized
    }
}

fn build_curl_command() -> Command {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("curl");
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        Command::new("curl")
    }
}

/// Validate that an updater URL uses HTTPS and contains no whitespace or control characters.
pub fn validate_https_url(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        bail!("updater URL must use https://");
    }
    if url.len() <= "https://".len() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("updater URL is malformed");
    }
    Ok(())
}

/// Stream a file through SHA-256 in 64 KiB chunks without loading the entire archive into RAM.
pub fn verify_sha256_file(path: &Path, expected_hex: &str) -> Result<bool> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("failed to open {} for SHA-256 verification", path.display()))?;
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .context("failed to read downloaded update archive")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    Ok(actual.eq_ignore_ascii_case(expected_hex.trim()))
}

/// Fetch and parse `latest.json` asynchronously via system `curl` (built-in on Windows 10/11 & macOS).
pub async fn fetch_release_manifest(manifest_url: &str) -> Result<ReleaseManifest> {
    validate_https_url(manifest_url)?;
    let out = build_curl_command()
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "10",
            "--connect-timeout",
            "5",
            "--",
            manifest_url,
        ])
        .output()
        .await
        .context("failed to spawn curl for update check")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("update manifest fetch failed: {}", stderr.trim());
    }
    let body = String::from_utf8(out.stdout).context("release manifest is not valid UTF-8")?;
    parse_release_manifest(&body)
}

/// Check whether `asset` is already downloaded inside `dest_dir` and matches its SHA-256 checksum.
pub fn find_cached_verified_asset(asset: &PlatformAsset, dest_dir: &Path) -> Option<PathBuf> {
    let filename = asset_filename_from_url(&asset.url);
    let final_path = dest_dir.join(filename);
    if final_path.is_file() && verify_sha256_file(&final_path, &asset.sha256).unwrap_or(false) {
        Some(final_path)
    } else {
        None
    }
}

/// Download a platform release asset into `dest_dir`, verify its SHA-256 checksum via streaming I/O,
/// and atomically move the verified file into place. Reuses any already-verified local file.
pub async fn download_and_verify_asset(asset: &PlatformAsset, dest_dir: &Path) -> Result<PathBuf> {
    validate_https_url(&asset.url)?;
    let asset_check = asset.clone();
    let dir_check = dest_dir.to_path_buf();
    if let Ok(Some(cached)) =
        tokio::task::spawn_blocking(move || find_cached_verified_asset(&asset_check, &dir_check))
            .await
    {
        return Ok(cached);
    }

    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("failed to create update directory {}", dest_dir.display()))?;
    let filename = asset_filename_from_url(&asset.url);
    let final_path = dest_dir.join(&filename);
    let part_path = dest_dir.join(format!("{filename}.{}.part", std::process::id()));
    let _ = std::fs::remove_file(&part_path);

    let out = build_curl_command()
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "180",
            "--output",
        ])
        .arg(&part_path)
        .arg("--")
        .arg(&asset.url)
        .output()
        .await
        .context("failed to spawn curl for update download")?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part_path);
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("update download failed: {}", stderr.trim());
    }

    let expected_sha = asset.sha256.clone();
    let part_bg = part_path.clone();
    let final_bg = final_path.clone();
    let name_bg = filename.clone();
    tokio::task::spawn_blocking(move || -> Result<PathBuf> {
        let ok = verify_sha256_file(&part_bg, &expected_sha)?;
        if !ok {
            let _ = std::fs::remove_file(&part_bg);
            bail!("SHA-256 checksum verification failed for {name_bg}");
        }
        if final_bg.exists() {
            let _ = std::fs::remove_file(&final_bg);
        }
        std::fs::rename(&part_bg, &final_bg)
            .context("failed to finalize verified update archive")?;
        Ok(final_bg)
    })
    .await
    .context("update verification task panicked")?
}

/// PowerShell helper script that waits for the running Graft PID to exit, applies either
/// an Inno Setup `.exe` installer silently or extracts a portable `.zip` in place with
/// rollback protection, cleans up the package, and relaunches Graft automatically.
pub fn build_windows_update_script() -> &'static str {
    r#"param(
    [Parameter(Mandatory=$true)][int]$ParentPid,
    [Parameter(Mandatory=$true)][string]$PackagePath,
    [Parameter(Mandatory=$true)][string]$CurrentExe
)
$ErrorActionPreference = 'Stop'

for ($i = 0; $i -lt 150; $i++) {
    if (-not (Get-Process -Id $ParentPid -ErrorAction SilentlyContinue)) {
        break
    }
    Start-Sleep -Milliseconds 200
}
Start-Sleep -Milliseconds 400

$targetDir = Split-Path -Parent $CurrentExe
$ext = [System.IO.Path]::GetExtension($PackagePath).ToLowerInvariant()
$logPath = Join-Path $env:TEMP 'graft-update.log'

try {
    if ($ext -eq '.exe') {
        $proc = Start-Process -FilePath $PackagePath -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-' -Wait -PassThru
        if ($proc.ExitCode -eq 0) {
            Remove-Item -LiteralPath $PackagePath -Force -ErrorAction SilentlyContinue
        } else {
            "Installer exited with code $($proc.ExitCode)" | Out-File -FilePath $logPath -Encoding utf8
        }
    } elseif ($ext -eq '.zip') {
        $stage = Join-Path $env:TEMP ("graft-update-stage-" + $ParentPid)
        if (Test-Path -LiteralPath $stage) {
            Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
        }
        Expand-Archive -LiteralPath $PackagePath -DestinationPath $stage -Force
        $stagedExe = Join-Path $stage 'graft.exe'
        if (-not (Test-Path -LiteralPath $stagedExe)) {
            throw "Extracted archive does not contain graft.exe"
        }
        $backupExe = "$CurrentExe.bak"
        try {
            if (Test-Path -LiteralPath $CurrentExe) {
                Move-Item -LiteralPath $CurrentExe -Destination $backupExe -Force
            }
            Copy-Item -Path (Join-Path $stage '*') -Destination $targetDir -Recurse -Force
            Remove-Item -LiteralPath $backupExe -Force -ErrorAction SilentlyContinue
            Remove-Item -LiteralPath $PackagePath -Force -ErrorAction SilentlyContinue
        } catch {
            if ((Test-Path -LiteralPath $backupExe) -and -not (Test-Path -LiteralPath $CurrentExe)) {
                Move-Item -LiteralPath $backupExe -Destination $CurrentExe -Force -ErrorAction SilentlyContinue
            }
            throw
        } finally {
            Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
} catch {
    ($_ | Out-String) | Out-File -FilePath $logPath -Encoding utf8
} finally {
    if (Test-Path -LiteralPath $CurrentExe) {
        Start-Process -FilePath $CurrentExe -WorkingDirectory $targetDir
    }
    Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}
"#
}

#[cfg(target_os = "windows")]
fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

/// Spawn a detached hidden PowerShell helper on Windows that waits for `current_pid` to exit,
/// applies `downloaded_path` (`.exe` installer or portable `.zip`), and relaunches `current_exe`.
#[cfg(target_os = "windows")]
pub fn launch_windows_update_and_restart(
    downloaded_path: &Path,
    current_exe: &Path,
    current_pid: u32,
) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    // NOTE: CREATE_NO_WINDOW and DETACHED_PROCESS are mutually exclusive in CreateProcessW
    // (combining them fails with ERROR_INVALID_PARAMETER). Use CREATE_NO_WINDOW with
    // CREATE_NEW_PROCESS_GROUP and null stdio instead.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let downloaded_clean = strip_windows_verbatim_prefix(downloaded_path);
    let current_exe_clean = strip_windows_verbatim_prefix(current_exe);

    if !downloaded_clean.is_file() {
        bail!(
            "downloaded update file does not exist: {}",
            downloaded_clean.display()
        );
    }
    let script_path = std::env::temp_dir().join(format!("graft-apply-update-{current_pid}.ps1"));
    std::fs::write(&script_path, build_windows_update_script()).with_context(|| {
        format!(
            "failed to write Windows update script {}",
            script_path.display()
        )
    })?;

    let powershell = std::env::var_os("SystemRoot")
        .map(|root| {
            PathBuf::from(root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        })
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));

    std::process::Command::new(powershell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .arg("-ParentPid")
        .arg(current_pid.to_string())
        .arg("-PackagePath")
        .arg(&downloaded_clean)
        .arg("-CurrentExe")
        .arg(&current_exe_clean)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .context("failed to spawn Windows auto-update helper")?;
    Ok(())
}

/// Filename inside `%TEMP%` where the Windows PowerShell update helper writes
/// diagnostics when an unattended update fails before relaunching Graft.
pub const WINDOWS_UPDATE_LOG_FILENAME: &str = "graft-update.log";

/// Read and clear any failure message left behind by a previous Windows
/// restart-to-update attempt so the UI can notify the user on startup.
pub fn take_windows_update_failure() -> Option<String> {
    let log_path = std::env::temp_dir().join(WINDOWS_UPDATE_LOG_FILENAME);
    if !log_path.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(&log_path).ok()?;
    let _ = std::fs::remove_file(&log_path);
    let trimmed = content.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(not(target_os = "windows"))]
pub fn launch_windows_update_and_restart(
    _downloaded_path: &Path,
    _current_exe: &Path,
    _current_pid: u32,
) -> Result<()> {
    bail!("Windows restart-to-update is only supported on Windows")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_sha256_and_semver() {
        assert!(!verify_sha256(
            b"graft",
            "d4234a5d074b4498a9a16f7e2f4b86a94b4d2a1b2e9c7a8d5f6e3c2b1a098765"
        ));
        let mut h = Sha256::new();
        h.update(b"graft");
        let expected = hex::encode(h.finalize());
        assert!(verify_sha256(b"graft", &expected));
        assert!(is_newer("0.1.0", "v0.2.0").is_ok_and(|v| v));
        assert!(is_newer("0.2.0", "0.1.9").is_ok_and(|v| !v));
        assert!(is_managed_by_package_manager(Path::new(
            "/opt/homebrew/bin/graft"
        )));
    }

    #[test]
    fn selects_platform_asset_and_respects_package_manager() {
        let mut platforms = HashMap::new();
        platforms.insert(
            "windows-x86_64".to_string(),
            PlatformAsset {
                url: "https://example.com/graft-setup.exe".to_string(),
                sha256: "abc".to_string(),
            },
        );
        let manifest = ReleaseManifest {
            version: "0.2.0".to_string(),
            pub_date: "2026-12-23T00:00:00Z".to_string(),
            notes_en: "Release notes".to_string(),
            notes_zh: "更新说明".to_string(),
            platforms,
        };

        assert_eq!(
            select_update_asset(
                &manifest,
                "0.1.0",
                Path::new("/opt/homebrew/bin/graft"),
                "windows-x86_64"
            )
            .unwrap(),
            UpdateDecision::DisabledByPackageManager
        );
        assert!(matches!(
            select_update_asset(
                &manifest,
                "0.1.0",
                Path::new("C:/Program Files/Graft/graft.exe"),
                "windows-x86_64"
            )
            .unwrap(),
            UpdateDecision::UpdateAvailable(_)
        ));
    }

    #[test]
    fn parses_manifest_and_sanitizes_asset_filename() {
        let raw = r#"{
            "version": "0.2.0",
            "pub_date": "2026-12-26T00:00:00Z",
            "notes_en": "Fixes",
            "notes_zh": "修复",
            "platforms": {
                "windows-x86_64": {
                    "url": "https://github.com/wwenhao200/graft/releases/download/v0.2.0/graft-v0.2.0-windows-x86_64.zip?download=1",
                    "sha256": "deadbeef"
                }
            }
        }"#;
        let parsed = parse_release_manifest(raw).expect("manifest json");
        assert_eq!(parsed.version, "0.2.0");
        assert_eq!(
            asset_filename_from_url(&parsed.platforms["windows-x86_64"].url),
            "graft-v0.2.0-windows-x86_64.zip"
        );
        assert_eq!(
            asset_filename_from_url("https://example.com/"),
            "graft-update.bin"
        );
    }

    #[test]
    fn validates_https_urls_and_streams_sha256() {
        assert!(validate_https_url(DEFAULT_MANIFEST_URL).is_ok());
        assert!(validate_https_url("http://example.com/latest.json").is_err());
        assert!(validate_https_url("-o /tmp/evil").is_err());
        assert!(validate_https_url("file:///etc/passwd").is_err());
        assert!(validate_https_url("https://example.com/has space").is_err());

        let tmp = std::env::temp_dir().join(format!("graft-sha-test-{}.bin", std::process::id()));
        std::fs::write(&tmp, b"graft-stream-sha256").expect("write temp file");
        let expected = hex::encode(Sha256::digest(b"graft-stream-sha256"));
        assert!(verify_sha256_file(&tmp, &expected).expect("verify ok"));
        assert!(!verify_sha256_file(&tmp, "0000").expect("verify mismatch"));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn detects_windows_installer_vs_portable_and_selects_preferred_keys() {
        let base = std::env::temp_dir().join(format!("graft-install-kind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let exe = base.join("graft.exe");
        std::fs::write(&exe, b"exe").unwrap();

        assert_eq!(detect_install_kind(&exe), InstallKind::WindowsPortable);
        let unins = base.join("unins000.exe");
        std::fs::write(&unins, b"unins").unwrap();
        assert_eq!(detect_install_kind(&exe), InstallKind::WindowsInstaller);

        let zip_url = [
            "https",
            "://",
            "releases.local/graft-v0.2.0-windows-x86_64.zip",
        ]
        .concat();
        let setup_url = [
            "https",
            "://",
            "releases.local/graft-v0.2.0-windows-x86_64-setup.exe",
        ]
        .concat();
        let mut platforms = HashMap::new();
        platforms.insert(
            "windows-x86_64".to_string(),
            PlatformAsset {
                url: zip_url,
                sha256: "aaa".to_string(),
            },
        );
        platforms.insert(
            "windows-x86_64-setup".to_string(),
            PlatformAsset {
                url: setup_url,
                sha256: "bbb".to_string(),
            },
        );
        let manifest = ReleaseManifest {
            version: "0.2.0".to_string(),
            pub_date: "2026-12-27T00:00:00Z".to_string(),
            notes_en: String::new(),
            notes_zh: String::new(),
            platforms,
        };
        let selected = select_update_asset_for_keys(
            &manifest,
            "0.1.5",
            &exe,
            &["windows-x86_64-setup", "windows-x86_64"],
        )
        .unwrap();
        match selected {
            UpdateDecision::UpdateAvailable(asset) => {
                assert!(asset.url.ends_with("-setup.exe"));
            }
            other => panic!("expected setup asset, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn reuses_cached_verified_asset_and_generates_windows_update_scripts() {
        let dir = std::env::temp_dir().join(format!("graft-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("graft-v0.2.0-windows-x86_64.zip");
        std::fs::write(&file, b"verified-zip-payload").unwrap();
        let sha = hex::encode(Sha256::digest(b"verified-zip-payload"));

        let zip_url = [
            "https",
            "://",
            "releases.local/graft-v0.2.0-windows-x86_64.zip",
        ]
        .concat();
        let good_asset = PlatformAsset {
            url: zip_url,
            sha256: sha,
        };
        assert_eq!(
            find_cached_verified_asset(&good_asset, &dir).as_deref(),
            Some(file.as_path())
        );

        let bad_asset = PlatformAsset {
            url: good_asset.url.clone(),
            sha256: "deadbeef".to_string(),
        };
        assert!(find_cached_verified_asset(&bad_asset, &dir).is_none());

        let script = build_windows_update_script();
        assert!(script.contains("/VERYSILENT"));
        assert!(script.contains("Expand-Archive"));
        assert!(script.contains(".bak"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
