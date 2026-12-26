// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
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
    if is_managed_by_package_manager(exe_path) {
        return Ok(UpdateDecision::DisabledByPackageManager);
    }
    if !is_newer(current_version, &manifest.version)? {
        return Ok(UpdateDecision::UpToDate);
    }
    match manifest.platforms.get(platform_key) {
        Some(asset) => Ok(UpdateDecision::UpdateAvailable(asset.clone())),
        None => Ok(UpdateDecision::UpToDate),
    }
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
    let mut cmd = Command::new("curl");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Fetch and parse `latest.json` asynchronously via system `curl` (built-in on Windows 10/11 & macOS).
pub async fn fetch_release_manifest(manifest_url: &str) -> Result<ReleaseManifest> {
    let out = build_curl_command()
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "--connect-timeout",
            "5",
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

/// Download a platform release asset into `dest_dir`, verify its SHA-256 checksum,
/// and atomically move the verified file into place.
pub async fn download_and_verify_asset(asset: &PlatformAsset, dest_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("failed to create update directory {}", dest_dir.display()))?;
    let filename = asset_filename_from_url(&asset.url);
    let final_path = dest_dir.join(&filename);
    let part_path = dest_dir.join(format!("{filename}.part"));
    let _ = std::fs::remove_file(&part_path);

    let out = build_curl_command()
        .args(["-fsSL", "--max-time", "180", "--output"])
        .arg(&part_path)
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
        let bytes = std::fs::read(&part_bg).context("failed to read downloaded update archive")?;
        if !verify_sha256(&bytes, &expected_sha) {
            let _ = std::fs::remove_file(&part_bg);
            bail!("SHA-256 checksum verification failed for {name_bg}");
        }
        let _ = std::fs::remove_file(&final_bg);
        std::fs::rename(&part_bg, &final_bg)
            .context("failed to finalize verified update archive")?;
        Ok(final_bg)
    })
    .await
    .context("update verification task panicked")?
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
}
