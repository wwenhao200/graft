// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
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

/// Target of a clickable `Ctrl+Click` / `Cmd+Click` link detected in terminal output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalLinkTarget {
    Url(String),
    File { path: String, line: Option<usize> },
}

/// Viewport link span on a single terminal row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalLink {
    pub start_col: usize,
    pub end_col: usize,
    pub target: TerminalLinkTarget,
}

/// Visual shape of the terminal cursor requested by the guest program (DECSCUSR).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalCursorShape {
    Block,
    Beam,
    Underline,
    HollowBlock,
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
    pub cursor_shape: TerminalCursorShape,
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

    /// Whether the active application requested xterm bracketed paste mode (`DECSET 2004`).
    pub fn bracketed_paste_enabled(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Whether the active application requested mouse event reporting.
    pub fn mouse_reporting_enabled(&self) -> bool {
        self.term.mode().intersects(
            TermMode::MOUSE_REPORT_CLICK | TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
        )
    }

    /// Whether the active application requested SGR (1006) extended mouse coordinates.
    pub fn sgr_mouse_enabled(&self) -> bool {
        self.term.mode().contains(TermMode::SGR_MOUSE)
    }

    /// Whether the terminal is currently on the alternate screen buffer (e.g. vim, less, TUI agents).
    pub fn alt_screen_active(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Current scrollback viewport metrics: `(display_offset, history_size)`.
    pub fn scrollback_metrics(&self) -> (usize, usize) {
        let grid = self.term.grid();
        (grid.display_offset(), grid.history_size())
    }

    /// Search across visible + scrollback history case-insensitively, returning `(grid_line, start_col, char_len)`.
    pub fn search_scrollback(&self, query: &str) -> Vec<(i32, usize, usize)> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let needle_chars: Vec<char> = needle.chars().collect();
        let grid = self.term.grid();
        let top = grid.topmost_line().0;
        let bottom = grid.bottommost_line().0;
        let mut matches = Vec::new();
        for line_num in top..=bottom {
            let line = Line(line_num);
            let mut row_chars: Vec<(usize, char)> = Vec::with_capacity(self.cols);
            for col_idx in 0..self.cols {
                let cell = &grid[line][Column(col_idx)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let ch = if cell.c == '\0' { ' ' } else { cell.c };
                for lc in ch.to_lowercase() {
                    row_chars.push((col_idx, lc));
                }
            }
            if row_chars.len() < needle_chars.len() {
                continue;
            }
            let mut i = 0;
            while i + needle_chars.len() <= row_chars.len() {
                if row_chars[i..i + needle_chars.len()]
                    .iter()
                    .zip(needle_chars.iter())
                    .all(|((_, a), b)| a == b)
                {
                    let start_col = row_chars[i].0;
                    let end_col = row_chars[i + needle_chars.len() - 1].0;
                    matches.push((line_num, start_col, (end_col - start_col) + 1));
                    i += needle_chars.len();
                } else {
                    i += 1;
                }
            }
        }
        matches
    }

    /// Scroll the viewport so `grid_line` is visible (centered when possible).
    pub fn scroll_to_line(&mut self, grid_line: i32) {
        let target_offset = (-grid_line + (self.rows as i32 / 2)).max(0) as usize;
        let history = self.term.grid().history_size();
        let clamped = target_offset.min(history);
        let current = self.term.grid().display_offset();
        let delta = clamped as i32 - current as i32;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    /// Clear both scrollback history and visible screen buffer.
    pub fn clear_scrollback(&mut self) {
        self.feed(b"\x1b[3J\x1b[2J\x1b[H");
    }

    /// Current live cursor `(row, col)` in viewport coordinates.
    pub fn cursor_position(&self) -> (usize, usize) {
        let point = self.term.grid().cursor.point;
        let row = point.line.0.max(0) as usize;
        let col = point.column.0;
        (
            row.min(self.rows.saturating_sub(1)),
            col.min(self.cols.saturating_sub(1)),
        )
    }

    /// Visual `(row, col)` anchor for IME composition pre-edit and OS candidate windows.
    ///
    /// TUI applications such as Claude Code hide the hardware cursor (`DECTCEM` off) and render
    /// a fake cursor using a single inverse-video blank cell (`\x1b[7m \x1b[27m`), leaving the
    /// PTY cursor one or more columns to the right. When the hardware cursor is hidden and an
    /// isolated inverse-video blank cell sits immediately before the PTY cursor (separated only
    /// by unstyled spaces), anchor IME composition directly over that fake cursor cell so the
    /// pre-edit overlay replaces the block cleanly instead of floating beside it.
    pub fn ime_anchor_position(&self) -> (usize, usize) {
        let (row, col) = self.cursor_position();
        let grid = self.term.grid();
        let display_offset = grid.display_offset() as i32;
        let raw_shape = self.term.cursor_style().shape;
        let cursor_visible = display_offset == 0
            && row < self.rows
            && self.term.mode().contains(TermMode::SHOW_CURSOR)
            && raw_shape != alacritty_terminal::vte::ansi::CursorShape::Hidden;

        if !cursor_visible && display_offset == 0 && row < self.rows && col > 0 {
            let line = Line(row as i32);
            let curr_is_inverse =
                col < self.cols && grid[line][Column(col)].flags.contains(Flags::INVERSE);
            if !curr_is_inverse {
                let mut scan = col;
                while scan > 0 {
                    scan -= 1;
                    let cell = &grid[line][Column(scan)];
                    let is_blank = cell.c == ' ' || cell.c == '\0';
                    let is_inverse = cell.flags.contains(Flags::INVERSE);
                    if is_inverse && is_blank {
                        let prev_is_inverse =
                            scan > 0 && grid[line][Column(scan - 1)].flags.contains(Flags::INVERSE);
                        if !prev_is_inverse {
                            return (row, scan);
                        }
                        break;
                    }
                    if !is_inverse
                        && is_blank
                        && matches!(cell.bg, Color::Named(NamedColor::Background))
                    {
                        continue;
                    }
                    break;
                }
            }
        }
        (row, col)
    }

    /// Detect a clickable HTTP(S) URL or `path/to/file.ext[:line[:col]]` token at viewport `(row, col)`.
    pub fn link_at_cell(&self, row: usize, col: usize) -> Option<TerminalLink> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        let grid = self.term.grid();
        let display_offset = grid.display_offset() as i32;
        let line = Line(row as i32 - display_offset);
        let mut chars: Vec<char> = Vec::with_capacity(self.cols);
        for c_idx in 0..self.cols {
            let ch = grid[line][Column(c_idx)].c;
            chars.push(if ch == '\0' { ' ' } else { ch });
        }
        if chars[col].is_whitespace() {
            return None;
        }
        let mut left = col;
        while left > 0 && !chars[left - 1].is_whitespace() {
            left -= 1;
        }
        let mut right = col;
        while right + 1 < self.cols && !chars[right + 1].is_whitespace() {
            right += 1;
        }
        while left < right && matches!(chars[left], '(' | '[' | '<' | '\'' | '"' | '`') {
            left += 1;
        }
        while right > left
            && matches!(
                chars[right],
                ')' | ']' | '>' | '\'' | '"' | '`' | ',' | ';' | '.' | ':'
            )
        {
            right -= 1;
        }
        if col < left || col > right {
            return None;
        }
        let token: String = chars[left..=right].iter().collect();
        if token.starts_with("https://") || token.starts_with("http://") {
            return Some(TerminalLink {
                start_col: left,
                end_col: right,
                target: TerminalLinkTarget::Url(token),
            });
        }

        let (raw_path, line_num) = parse_file_and_line(&token)?;
        Some(TerminalLink {
            start_col: left,
            end_col: right,
            target: TerminalLinkTarget::File {
                path: raw_path,
                line: line_num,
            },
        })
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
        let raw_shape = self.term.cursor_style().shape;
        let cursor_visible = display_offset == 0
            && cursor_row < self.rows
            && self.term.mode().contains(TermMode::SHOW_CURSOR)
            && raw_shape != alacritty_terminal::vte::ansi::CursorShape::Hidden;
        let cursor_shape = match raw_shape {
            alacritty_terminal::vte::ansi::CursorShape::Beam => TerminalCursorShape::Beam,
            alacritty_terminal::vte::ansi::CursorShape::Underline => TerminalCursorShape::Underline,
            alacritty_terminal::vte::ansi::CursorShape::HollowBlock => {
                TerminalCursorShape::HollowBlock
            }
            _ => TerminalCursorShape::Block,
        };

        let mut out_rows = Vec::with_capacity(self.rows);
        for row_idx in 0..self.rows {
            let line = Line(row_idx as i32 - display_offset);
            let mut runs: Vec<StyledRun> = Vec::new();
            let mut last_was_wide = false;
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
                    && !last_was_wide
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
                    last_was_wide = cell_span > 1;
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
            cursor_shape,
        }
    }
}

fn parse_file_and_line(token: &str) -> Option<(String, Option<usize>)> {
    let mut path_part = token;
    let mut line_num: Option<usize> = None;

    if let Some((before_last, last)) = path_part.rsplit_once(':')
        && !last.is_empty()
        && last.chars().all(|c| c.is_ascii_digit())
    {
        if let Some((before_prev, prev)) = before_last.rsplit_once(':')
            && !prev.is_empty()
            && prev.chars().all(|c| c.is_ascii_digit())
        {
            path_part = before_prev;
            line_num = prev.parse::<usize>().ok().filter(|&n| n >= 1);
        } else {
            path_part = before_last;
            line_num = last.parse::<usize>().ok().filter(|&n| n >= 1);
        }
    }

    let normalized = path_part.replace('\\', "/");
    let trimmed = normalized.strip_prefix("./").unwrap_or(&normalized);
    let has_sep = trimmed.contains('/');
    let file_name = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let has_ext = file_name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (1..=8).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
    });
    if !has_ext || (!has_sep && line_num.is_none()) {
        return None;
    }
    Some((trimmed.to_string(), line_num))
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

    #[test]
    fn respects_dectcem_hide_cursor_and_cursor_shapes() {
        let mut emu = TerminalEmulator::new(80, 24);
        // Simulate a TUI agent (e.g. Claude Code / Ink) hiding the hardware cursor
        // and drawing its own software inverse-video cursor on the left while leaving
        // the terminal cursor parked at the end of the line.
        emu.feed(b"\x1b[?25l> \x1b[7m \x1b[27m                    ");
        let hidden = emu.snapshot(true);
        assert!(!hidden.cursor_visible);
        assert!(
            hidden
                .rows
                .iter()
                .all(|row| row.iter().all(|run| !run.is_cursor)),
            "hidden cursor must not paint a phantom cursor quad"
        );

        // Re-enabling DECTCEM restores cursor visibility and DECSCUSR selects shape.
        emu.feed(b"\x1b[?25h\x1b[5 q");
        let beam = emu.snapshot(true);
        assert!(beam.cursor_visible);
        assert_eq!(beam.cursor_shape, TerminalCursorShape::Beam);

        emu.feed(b"\x1b[3 q");
        assert_eq!(
            emu.snapshot(true).cursor_shape,
            TerminalCursorShape::Underline
        );

        emu.feed(b"\x1b[2 q");
        assert_eq!(emu.snapshot(true).cursor_shape, TerminalCursorShape::Block);
    }

    #[test]
    fn wide_char_run_does_not_absorb_following_narrow_chars() {
        let mut emu = TerminalEmulator::new(80, 24);
        emu.feed("收拾abc".as_bytes());
        let snap = emu.snapshot(true);
        let row = &snap.rows[0];
        assert_eq!(row[0].text, "收");
        assert_eq!(row[0].start_col, 0);
        assert_eq!(row[0].cell_count, 2);
        assert_eq!(row[1].text, "拾");
        assert_eq!(row[1].start_col, 2);
        assert_eq!(row[1].cell_count, 2);
        assert_eq!(row[2].text, "abc");
        assert_eq!(row[2].start_col, 4);
        assert_eq!(row[2].cell_count, 3);
    }

    #[test]
    fn ime_anchor_covers_tui_fake_inverse_cursor_and_ignores_status_bars() {
        // Case A: Claude Code hides hardware cursor and writes an inverse space immediately
        // before the PTY cursor.
        let mut emu = TerminalEmulator::new(80, 24);
        emu.feed("\x1b[?25l> 收拾\x1b[7m \x1b[27m".as_bytes());
        assert_eq!(emu.cursor_position(), (0, 7));
        assert_eq!(emu.ime_anchor_position(), (0, 6));

        // Case B: Fake inverse cursor followed by trailing plain padding spaces.
        let mut emu_padded = TerminalEmulator::new(80, 24);
        emu_padded.feed(b"\x1b[?25l> \x1b[7m \x1b[27m     ");
        assert_eq!(emu_padded.cursor_position(), (0, 8));
        assert_eq!(emu_padded.ime_anchor_position(), (0, 2));

        // Case C: Full-row inverse status bar must NOT shift the IME anchor.
        let mut emu_bar = TerminalEmulator::new(80, 24);
        emu_bar.feed(b"\x1b[?25l\x1b[7m STATUS   \x1b[27m");
        assert_eq!(emu_bar.ime_anchor_position(), emu_bar.cursor_position());

        // Case D: Normal visible hardware cursor uses live cursor_position unchanged.
        let mut emu_vis = TerminalEmulator::new(80, 24);
        emu_vis.feed(b"\x1b[?25h> abc");
        assert_eq!(emu_vis.ime_anchor_position(), (0, 5));
    }
}
