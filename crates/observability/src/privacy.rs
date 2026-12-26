// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Centralized privacy redaction and identifier hashing for Graft observability.

use sha2::{Digest, Sha256};

/// Redact secrets, bearer tokens, sensitive URL query parameters, and OS user home paths.
pub fn redact(input: &str) -> String {
    let mut out = input.to_string();

    // Case-sensitive GitHub token prefixes
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"] {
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

    // Case-insensitive "Bearer <token>" redaction
    redact_case_insensitive_prefix(&mut out, "bearer ", |c| {
        c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | ')' | ']' | '}')
    });

    // Case-insensitive sensitive URL/log query parameters (e.g. ?token=abc&foo=bar, API_KEY=xyz)
    for key in [
        "token=",
        "access_token=",
        "api_key=",
        "apikey=",
        "secret=",
        "key=",
    ] {
        redact_query_key_case_insensitive(&mut out, key);
    }

    // Strip local OS user profile names from Windows (<drive>:\Users\<name>, <drive>:/Users/<name>)
    redact_windows_users_path(&mut out);

    // Strip macOS / Linux home directory usernames
    for prefix in ["/Users/", "/home/"] {
        let mut start = 0;
        while let Some(rel) = out[start..].find(prefix) {
            let idx = start + rel;
            let name_start = idx + prefix.len();
            let name_end = out[name_start..]
                .find(|c: char| {
                    c == '/' || c.is_whitespace() || matches!(c, '"' | '\'' | ':' | ')')
                })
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

fn find_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    for i in 0..=(h.len() - n.len()) {
        if h[i..i + n.len()]
            .iter()
            .zip(n.iter())
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            return Some(i);
        }
    }
    None
}

fn redact_case_insensitive_prefix(
    out: &mut String,
    prefix_lower: &str,
    is_delim: impl Fn(char) -> bool,
) {
    let mut start = 0;
    while let Some(rel) = find_ascii_case_insensitive(&out[start..], prefix_lower) {
        let idx = start + rel;
        let val_start = idx + prefix_lower.len();
        let val_end = out[val_start..]
            .find(&is_delim)
            .map(|off| val_start + off)
            .unwrap_or(out.len());
        out.replace_range(val_start..val_end, "[REDACTED]");
        start = val_start + "[REDACTED]".len();
    }
}

fn redact_query_key_case_insensitive(out: &mut String, key_lower: &str) {
    let mut start = 0;
    while let Some(rel) = find_ascii_case_insensitive(&out[start..], key_lower) {
        let idx = start + rel;
        let preceded_by_delim = idx == 0
            || matches!(
                out.as_bytes()[idx - 1],
                b'?' | b'&' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\''
            );
        if !preceded_by_delim {
            start = idx + key_lower.len();
            continue;
        }
        let val_start = idx + key_lower.len();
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

fn redact_windows_users_path(out: &mut String) {
    for (segment, sep) in [(r":\users\", '\\'), (":/users/", '/')] {
        let mut start = 0;
        while let Some(rel) = find_ascii_case_insensitive(&out[start..], segment) {
            let idx = start + rel;
            // Require a preceding ASCII drive letter (e.g. C:\Users\ or D:/Users/)
            let has_drive = idx >= 1 && out.as_bytes()[idx - 1].is_ascii_alphabetic();
            if !has_drive {
                start = idx + segment.len();
                continue;
            }
            let name_start = idx + segment.len();
            let name_end = out[name_start..]
                .find(|c: char| {
                    c == sep || c.is_whitespace() || matches!(c, '"' | '\'' | ':' | ')')
                })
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
            "auth failed: Bearer secret123 bearer lowerTok BEARER UPPERTOK ",
            "ghp_abcdef0123456789 ghr_refresh999 github_pat_xyz987 ",
            "https://api.example.com/ingest?token=topsecret&API_KEY=k999&v=1\n",
            "Token=lineStartTok ",
            r"C:\Users\alice\.cargo\src\lib.rs ",
            r"D:\USERS\dave\repo\main.rs ",
            "E:/users/eve/app ",
            "/Users/bob/projects/repo ",
            "/home/carol/.config/graft"
        );
        let cleaned = redact(raw);
        for leaked in [
            "secret123",
            "lowerTok",
            "UPPERTOK",
            "abcdef0123456789",
            "refresh999",
            "xyz987",
            "topsecret",
            "k999",
            "lineStartTok",
            "alice",
            "dave",
            "eve",
            "bob",
            "carol",
        ] {
            assert!(
                !cleaned.contains(leaked),
                "leaked `{leaked}` in `{cleaned}`"
            );
        }
        assert!(cleaned.contains("Bearer [REDACTED]"));
        assert!(cleaned.contains("bearer [REDACTED]"));
        assert!(cleaned.contains("BEARER [REDACTED]"));
        assert!(cleaned.contains("ghp_[REDACTED]"));
        assert!(cleaned.contains("ghr_[REDACTED]"));
        assert!(cleaned.contains("token=[REDACTED]&API_KEY=[REDACTED]&v=1"));
        assert!(cleaned.contains("Token=[REDACTED]"));
        assert!(cleaned.contains(r"C:\Users\<user>\.cargo"));
        assert!(cleaned.contains(r"D:\USERS\<user>\repo"));
        assert!(cleaned.contains("E:/users/<user>/app"));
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
