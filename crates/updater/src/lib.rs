// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/wwenhao200/graft/releases/latest/download/latest.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub pub_date: String,
    pub notes_en: String,
    pub notes_zh: String,
    pub platforms: HashMap<String, PlatformAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformAsset {
    pub url: String,
    pub sha256: String,
}

/// Detect whether Graft is installed via a read-only package manager (e.g. Homebrew on macOS).
pub fn is_managed_by_package_manager(exe_path: &Path) -> bool {
    let s = exe_path.to_string_lossy();
    s.starts_with("/opt/homebrew/") || s.starts_with("/usr/local/Cellar/")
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
}
