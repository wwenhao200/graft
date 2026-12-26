// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};

/// Simple dimensions adapter passed to `alacritty_terminal::Term`.
#[derive(Debug, Clone, Copy)]
struct TermDimensions {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermDimensions {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Contiguous run of characters sharing identical ANSI styling on a single terminal row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledRun {
    pub start_col: usize,
    pub cell_count: usize,
    pub text: String,
    pub fg: u32,
    pub bg: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub is_cursor: bool,
}

/// Renderable snapshot of the visible terminal grid.
#[derive(Debug, Clone)]
pub struct TerminalSnapshot {
    pub cols: usize,
    pub rows_count: usize,
    pub rows: Vec<Vec<StyledRun>>,
    #[allow(dead_code)]
    pub cursor_row: usize,
    #[allow(dead_code)]
    pub cursor_col: usize,
    #[allow(dead_code)]
    pub cursor_visible: bool,
}

/// Pure-Rust VT/ANSI terminal emulator backed by `alacritty_terminal`.
pub struct TerminalEmulator {
    term: Term<VoidListener>,
    processor: Processor,
    cols: usize,
    rows: usize,
}

impl TerminalEmulator {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(20);
        let rows = rows.max(4);
        let config = Config {
            scrolling_history: 2000,
            ..Config::default()
        };
        let dims = TermDimensions { cols, rows };
        let term = Term::new(config, &dims, VoidListener);
        Self {
            term,
            processor: Processor::new(),
            cols,
            rows,
        }
    }

    /// Feed raw PTY/VT bytes into the terminal state machine.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.processor.advance(&mut self.term, bytes);
    }

    /// Resize the virtual terminal grid.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(20);
        let rows = rows.max(4);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(TermDimensions { cols, rows });
    }

    /// Scroll the viewport through scrollback history (`delta > 0` scrolls up).
    pub fn scroll_lines(&mut self, delta: i32) {
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    /// Jump back to the live bottom of the terminal.
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Extract plain text from an inclusive `(row, col)` viewport selection range.
    pub fn extract_text_range(&self, start: (usize, usize), end: (usize, usize)) -> String {
        let ((r0, c0), (r1, c1)) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let grid = self.term.grid();
        let display_offset = grid.display_offset() as i32;
        let max_row = self.rows.saturating_sub(1);
        let max_col = self.cols.saturating_sub(1);
        let r0 = r0.min(max_row);
        let r1 = r1.min(max_row);
        let mut out_lines = Vec::with_capacity(r1 - r0 + 1);
        for row_idx in r0..=r1 {
            let line = Line(row_idx as i32 - display_offset);
            let col_start = if row_idx == r0 { c0.min(max_col) } else { 0 };
            let col_end = if row_idx == r1 {
                c1.min(max_col)
            } else {
                max_col
            };
            let mut s = String::new();
            for col_idx in col_start..=col_end {
                let cell = &grid[line][Column(col_idx)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let ch = if cell.c == '\0' { ' ' } else { cell.c };
                s.push(ch);
            }
            out_lines.push(s.trim_end_matches(' ').to_string());
        }
        out_lines.join("\n")
    }

    /// Find the inclusive `(start_col, end_col)` word bounds on `row` around `col` (for double-click selection).
    pub fn word_bounds_at(&self, row: usize, col: usize) -> (usize, usize) {
        if row >= self.rows || col >= self.cols {
            return (col, col);
        }
        let grid = self.term.grid();
        let display_offset = grid.display_offset() as i32;
        let line = Line(row as i32 - display_offset);
        let is_word_char = |c: char| -> bool {
            c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '\\' | ':')
        };
        let at_ch = grid[line][Column(col)].c;
        let target_is_word = is_word_char(at_ch);
        let mut left = col;
        while left > 0 {
            let prev = grid[line][Column(left - 1)].c;
            if is_word_char(prev) != target_is_word {
                break;
            }
            left -= 1;
        }
        let mut right = col;
        while right + 1 < self.cols {
            let next = grid[line][Column(right + 1)].c;
            if is_word_char(next) != target_is_word {
                break;
            }
            right += 1;
        }
        (left, right)
    }

    /// Produce a grid-aligned styled-run snapshot for GPUI canvas painting.
    pub fn snapshot(&self, dark_mode: bool) -> TerminalSnapshot {
        let default_fg = if dark_mode { 0xDFE1E5 } else { 0x1E1F22 };
        let default_bg = if dark_mode { 0x16171A } else { 0xFFFFFF };
        let grid = self.term.grid();
        let display_offset = grid.display_offset() as i32;
        let cursor = grid.cursor.point;
        let cursor_row = (cursor.line.0 + display_offset).max(0) as usize;
        let cursor_col = cursor.column.0;
        let cursor_visible = display_offset == 0 && cursor_row < self.rows;

        let mut out_rows = Vec::with_capacity(self.rows);
        for row_idx in 0..self.rows {
            let line = Line(row_idx as i32 - display_offset);
            let mut runs: Vec<StyledRun> = Vec::new();
            for col_idx in 0..self.cols {
                let cell = &grid[line][Column(col_idx)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let cell_span = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                let is_cursor = cursor_visible && row_idx == cursor_row && col_idx == cursor_col;
                let inverse = cell.flags.contains(Flags::INVERSE);
                let mut fg = resolve_color(cell.fg, dark_mode, default_fg, default_bg);
                let mut bg_opt = match cell.bg {
                    Color::Named(NamedColor::Background) => None,
                    other => Some(resolve_color(other, dark_mode, default_fg, default_bg)),
                };
                if inverse {
                    let old_fg = fg;
                    fg = bg_opt.unwrap_or(default_bg);
                    bg_opt = Some(old_fg);
                }
                let bold = cell.flags.contains(Flags::BOLD);
                let italic = cell.flags.contains(Flags::ITALIC);
                let underline = cell.flags.contains(Flags::UNDERLINE);
                let ch = if cell.c == '\0' { ' ' } else { cell.c };

                // Keep wide chars (CJK/emoji) as isolated runs so their exact 2-cell grid column
                // never drifts from subsequent ASCII/box-drawing characters on the same row.
                if !is_cursor
                    && cell_span == 1
                    && let Some(last) = runs.last_mut()
                    && !last.is_cursor
                    && last.start_col + last.cell_count == col_idx
                    && last.fg == fg
                    && last.bg == bg_opt
                    && last.bold == bold
                    && last.italic == italic
                    && last.underline == underline
                {
                    last.text.push(ch);
                    last.cell_count += 1;
                } else {
                    let mut text = String::with_capacity(if is_cursor { 4 } else { 16 });
                    text.push(ch);
                    runs.push(StyledRun {
                        start_col: col_idx,
                        cell_count: cell_span,
                        text,
                        fg,
                        bg: bg_opt,
                        bold,
                        italic,
                        underline,
                        is_cursor,
                    });
                }
            }
            // Trim trailing unstyled spaces after the cursor to keep GPUI text layout fast.
            while let Some(last) = runs.last_mut() {
                if !last.is_cursor && last.bg.is_none() && !last.underline {
                    let trimmed = last.text.trim_end_matches(' ');
                    let removed = last.text.len() - trimmed.len();
                    if removed > 0 {
                        let new_len = trimmed.len();
                        last.text.truncate(new_len);
                        last.cell_count = last.cell_count.saturating_sub(removed);
                    }
                    if last.text.is_empty() {
                        runs.pop();
                        continue;
                    }
                }
                break;
            }
            out_rows.push(runs);
        }

        TerminalSnapshot {
            cols: self.cols,
            rows_count: self.rows,
            rows: out_rows,
            cursor_row,
            cursor_col,
            cursor_visible,
        }
    }
}

fn resolve_color(color: Color, dark: bool, default_fg: u32, default_bg: u32) -> u32 {
    match color {
        Color::Spec(rgb) => ((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | (rgb.b as u32),
        Color::Indexed(idx) => xterm_256_color(idx, dark),
        Color::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground => default_fg,
            NamedColor::Background => default_bg,
            NamedColor::Black => xterm_256_color(0, dark),
            NamedColor::Red => xterm_256_color(1, dark),
            NamedColor::Green => xterm_256_color(2, dark),
            NamedColor::Yellow => xterm_256_color(3, dark),
            NamedColor::Blue => xterm_256_color(4, dark),
            NamedColor::Magenta => xterm_256_color(5, dark),
            NamedColor::Cyan => xterm_256_color(6, dark),
            NamedColor::White => xterm_256_color(7, dark),
            NamedColor::BrightBlack | NamedColor::DimBlack => xterm_256_color(8, dark),
            NamedColor::BrightRed | NamedColor::DimRed => xterm_256_color(9, dark),
            NamedColor::BrightGreen | NamedColor::DimGreen => xterm_256_color(10, dark),
            NamedColor::BrightYellow | NamedColor::DimYellow => xterm_256_color(11, dark),
            NamedColor::BrightBlue | NamedColor::DimBlue => xterm_256_color(12, dark),
            NamedColor::BrightMagenta | NamedColor::DimMagenta => xterm_256_color(13, dark),
            NamedColor::BrightCyan | NamedColor::DimCyan => xterm_256_color(14, dark),
            NamedColor::BrightWhite | NamedColor::DimWhite => xterm_256_color(15, dark),
            _ => default_fg,
        },
    }
}

fn xterm_256_color(idx: u8, dark: bool) -> u32 {
    const ANSI_DARK: [u32; 16] = [
        0x2B2D30, 0xE05D5D, 0x6AAB73, 0xD9A343, 0x56A8F5, 0xC69DF7, 0x4EC9B0, 0xDFE1E5, 0x6F737A,
        0xFF7B72, 0x7EE787, 0xE3B341, 0x79C0FF, 0xD2A8FF, 0x56D4DD, 0xFFFFFF,
    ];
    const ANSI_LIGHT: [u32; 16] = [
        0x1E1F22, 0xC93C37, 0x2E7D32, 0xB26A00, 0x1D5FD6, 0x8250DF, 0x0F766E, 0x5A5D63, 0x6F737A,
        0xD93F3C, 0x388E3C, 0xC67D00, 0x3574F0, 0x9B6CE8, 0x0D9488, 0x1E1F22,
    ];

    if idx < 16 {
        return if dark {
            ANSI_DARK[idx as usize]
        } else {
            ANSI_LIGHT[idx as usize]
        };
    }
    if idx >= 232 {
        let level = 8u32 + (idx as u32 - 232) * 10;
        return (level << 16) | (level << 8) | level;
    }
    let n = idx - 16;
    let r = (n / 36) as u32;
    let g = ((n % 36) / 6) as u32;
    let b = (n % 6) as u32;
    let to_byte = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
    (to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ansi_colors_and_cursor_movement() {
        let mut emu = TerminalEmulator::new(80, 24);
        emu.feed(b"\x1b[32mHello\x1b[0m Graft\r\nLine 2");
        let snap = emu.snapshot(true);
        assert_eq!(snap.rows[0].len(), 2);
        assert_eq!(snap.rows[0][0].text, "Hello");
        assert_eq!(snap.rows[0][0].fg, 0x6AAB73);
        assert_eq!(snap.rows[0][1].text, " Graft");
        assert_eq!(snap.rows[1][0].text, "Line 2");
        assert!(snap.rows[1][1].is_cursor);
        assert_eq!(snap.cursor_row, 1);
        assert_eq!(snap.cursor_col, 6);
    }
}
