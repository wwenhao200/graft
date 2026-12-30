// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::collections::VecDeque;

/// Hard per-session memory ceiling for ANSI-stripped read-only logs (< 1 MB).
pub const MAX_SESSION_LOG_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct LogRingBuffer {
    max_lines: usize,
    max_bytes: usize,
    current_bytes: usize,
    lines: VecDeque<String>,
}

impl LogRingBuffer {
    pub fn new(max_lines: usize) -> Self {
        Self::with_limits(max_lines, MAX_SESSION_LOG_BYTES)
    }

    pub fn with_limits(max_lines: usize, max_bytes: usize) -> Self {
        let cap = max_lines.max(1);
        Self {
            max_lines: cap,
            max_bytes: max_bytes.max(1),
            current_bytes: 0,
            lines: VecDeque::with_capacity(cap.min(1024)),
        }
    }

    pub fn current_bytes(&self) -> usize {
        self.current_bytes
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn get(&self, idx: usize) -> Option<&str> {
        self.lines.get(idx).map(String::as_str)
    }

    pub fn push_chunk(&mut self, chunk: &str) {
        let cleaned = strip_ansi(chunk);
        for line in cleaned.lines() {
            let line_str = if line.len() > self.max_bytes {
                let mut end = self.max_bytes.min(line.len());
                while end > 0 && !line.is_char_boundary(end) {
                    end -= 1;
                }
                line[..end].to_string()
            } else {
                line.to_string()
            };
            while self.lines.len() >= self.max_lines
                || (self.current_bytes + line_str.len() > self.max_bytes && !self.lines.is_empty())
            {
                if let Some(evicted) = self.lines.pop_front() {
                    self.current_bytes = self.current_bytes.saturating_sub(evicted.len());
                }
            }
            self.current_bytes += line_str.len();
            self.lines.push_back(line_str);
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }
}

/// Minimal ANSI CSI/OSC stripper for read-only log drawers.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_ring_buffer_capacity() {
        let mut buf = LogRingBuffer::new(2);
        buf.push_chunk("line1\nline2\nline3\n");
        assert_eq!(buf.snapshot(), vec!["line2", "line3"]);
    }

    #[test]
    fn enforces_byte_cap_under_one_megabyte() {
        let mut buf = LogRingBuffer::with_limits(100, 12);
        buf.push_chunk("123456\n789012\nabcdef\n");
        assert!(buf.current_bytes() <= 12);
        assert_eq!(buf.snapshot(), vec!["789012", "abcdef"]);
        assert_eq!(buf.len(), 2);
        assert_eq!(buf.get(0), Some("789012"));
    }

    #[test]
    fn truncates_oversized_multibyte_utf8_lines_without_panicking() {
        let mut buf = LogRingBuffer::with_limits(8, 10);
        // Each CJK char is 3 bytes; byte 10 lands mid-codepoint (bytes 9..12).
        buf.push_chunk("你好世界测试数据\n");
        assert_eq!(buf.len(), 1);
        assert_eq!(buf.get(0), Some("你好世"));
        assert!(buf.current_bytes() <= 10);
    }
}
