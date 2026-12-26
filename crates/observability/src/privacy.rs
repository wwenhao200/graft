// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Centralized privacy redaction and identifier hashing for Graft observability.

use sha2::{Digest, Sha256};

/// Redact secrets, bearer tokens, sensitive URL query parameters, and OS user home paths.
pub fn redact(input: &str) -> String {
    let mut out = input.to_string();
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "github_pat_", "Bearer "] {
        let mut start = 0;
        while let Some(rel) = out[start..].find(prefix) {
            let idx = start + rel;
            let token_start = idx + prefix.len();
            let token_end = out[token_start..]
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | ')' | ']' | '}')
                })
                .map(|off| token_start + off)
                .unwrap_or(out.len());
            out.replace_range(token_start..token_end, "[REDACTED]");
            start = token_start + "[REDACTED]".len();
        }
    }

    // Redact sensitive URL query parameters (e.g. ?token=abc&foo=bar)
    for key in ["token=", "access_token=", "api_key=", "apikey=", "secret=", "key="] {
        let mut start = 0;
        while let Some(rel) = out[start..].find(key) {
            let idx = start + rel;
            let preceded_by_delim = idx == 0
                || matches!(
                    out.as_bytes()[idx - 1],
                    b'?' | b'&' | b' ' | b'\t' | b'"' | b'\''
                );
            if !preceded_by_delim {
                start = idx + key.len();
                continue;
            }
            let val_start = idx + key.len();
            let val_end = out[val_start..]
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ')' | ']' | '}' | '#')
                })
                .map(|off| val_start + off)
                .unwrap_or(out.len());
            out.replace_range(val_start..val_end, "[REDACTED]");
            start = val_start + "[REDACTED]".len();
        }
    }

    // Strip local OS user profile names from paths/backtraces so crash reports never leak usernames.
    for (prefix, sep) in [
        (r"C:\Users\", '\\'),
        (r"c:\users\", '\\'),
        (r"C:/Users/", '/'),
        (r"c:/users/", '/'),
        ("/Users/", '/'),
        ("/home/", '/'),
    ] {
        let mut start = 0;
        while let Some(rel) = out[start..].find(prefix) {
            let idx = start + rel;
            let name_start = idx + prefix.len();
            let name_end = out[name_start..]
                .find(|c: char| c == sep || c.is_whitespace() || matches!(c, '"' | '\'' | ':' | ')'))
                .map(|off| name_start + off)
                .unwrap_or(out.len());
            if name_end > name_start {
                out.replace_range(name_start..name_end, "<user>");
                start = name_start + "<user>".len();
            } else {
                start = name_start;
            }
        }
    }

    out
}

/// Produce a stable, short (12 hex chars), irreversible identifier for a repository or path.
pub fn hash_identifier(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"graft-obs-v1:");
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..6])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_tokens_and_home_paths() {
        let raw = concat!(
            "auth failed: Bearer secret123 ghp_abcdef0123456789 ",
            "github_pat_xyz987 ",
            "https://api.example.com/ingest?token=topsecret&v=1 ",
            r"C:\Users\alice\.cargo\src\lib.rs ",
            "/Users/bob/projects/repo ",
            "/home/carol/.config/graft"
        );
        let cleaned = redact(raw);
        assert!(!cleaned.contains("secret123"));
        assert!(!cleaned.contains("abcdef0123456789"));
        assert!(!cleaned.contains("xyz987"));
        assert!(!cleaned.contains("topsecret"));
        assert!(!cleaned.contains("alice"));
        assert!(!cleaned.contains("bob"));
        assert!(!cleaned.contains("carol"));
        assert!(cleaned.contains("Bearer [REDACTED]"));
        assert!(cleaned.contains("ghp_[REDACTED]"));
        assert!(cleaned.contains("token=[REDACTED]&v=1"));
        assert!(cleaned.contains(r"C:\Users\<user>\.cargo"));
        assert!(cleaned.contains("/Users/<user>/projects"));
        assert!(cleaned.contains("/home/<user>/.config"));
    }

    #[test]
    fn hash_identifier_is_stable_and_short() {
        let h1 = hash_identifier(r"E:\code\secret-repo");
        let h2 = hash_identifier(r"E:\code\secret-repo");
        let h3 = hash_identifier(r"E:\code\other-repo");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert_eq!(h1.len(), 12);
        assert!(!h1.contains("secret"));
    }
}
