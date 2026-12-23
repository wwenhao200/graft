// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct LogRingBuffer {
    capacity: usize,
    lines: VecDeque<String>,
}

impl LogRingBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            lines: VecDeque::with_capacity(capacity.max(1)),
        }
    }

    pub fn push_chunk(&mut self, chunk: &str) {
        let cleaned = strip_ansi(chunk);
        for line in cleaned.lines() {
            if self.lines.len() == self.capacity {
                self.lines.pop_front();
            }
            self.lines.push_back(line.to_string());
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
}
