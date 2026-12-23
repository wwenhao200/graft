// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;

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
}
