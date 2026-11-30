//! A small, self-contained VT100/xterm screen model for the experimental TUI.
//!
//! The GUI renders real shells with xterm.js; the TUI has no browser, so it
//! parses the same ANSI stream with `vte` and keeps a grid of styled cells.
//! It deliberately implements the subset terminal users hit in practice:
//! cursor movement, erase, scroll regions, scrollback, SGR colours, the
//! alternate screen, window titles, and device-status replies. Mouse
//! reporting, sixel/kitty graphics and exotic modes are ignored.
//!
//! The parser lives in [`Screen::feed`]; rendering reads [`Screen::line`] and
//! [`Screen::cursor`]. Responses a program expects on stdin (DSR/DA) are
//! queued in `pending_responses` and drained by the session writer.

use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthChar;
use vte::{Params, Perform};

/// Maximum scrollback lines kept per session (whole-screen scrolls only).
pub const SCROLLBACK_LIMIT: usize = 5_000;

/// One character cell in the emulated grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Grapheme to draw. Empty means "continuation of the wide cell to the
    /// left" and must not emit anything to the output terminal.
    pub symbol: String,
    pub fg: Color,
    pub bg: Color,
    pub modifier: Modifier,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            symbol: " ".to_string(),
            fg: Color::Reset,
            bg: Color::Reset,
            modifier: Modifier::empty(),
        }
    }
}

/// Saved state for the alternate screen (`CSI ?1049h`).
struct AltScreen {
    rows: Vec<Vec<Cell>>,
    cursor_row: usize,
    cursor_col: usize,
}

/// The emulated terminal: grid + scrollback + parser pending state.
pub struct Screen {
    cols: usize,
    rows: usize,
    grid: Vec<Vec<Cell>>,
    scrollback: Vec<Vec<Cell>>,
    pub cursor_row: usize,
    pub cursor_col: usize,
    saved_cursor: (usize, usize),
    scroll_top: usize,
    scroll_bottom: usize,
    pub cursor_visible: bool,
    pub app_cursor: bool,
    wrap: bool,
    pending_wrap: bool,
    last_cell: Option<(usize, usize)>,
    fg: Color,
    bg: Color,
    modifier: Modifier,
    alt: Option<AltScreen>,
    title: Option<String>,
    parser: vte::Parser,
    pending_responses: Vec<u8>,
    bell: u32,
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(2);
        let mut screen = Self {
            cols,
            rows,
            grid: vec![vec![Cell::default(); cols]; rows],
            scrollback: Vec::new(),
            cursor_row: 0,
            cursor_col: 0,
            saved_cursor: (0, 0),
            scroll_top: 0,
            scroll_bottom: rows - 1,
            cursor_visible: true,
            app_cursor: false,
            wrap: true,
            pending_wrap: false,
            last_cell: None,
            fg: Color::Reset,
            bg: Color::Reset,
            modifier: Modifier::empty(),
            alt: None,
            title: None,
            parser: vte::Parser::new(),
            pending_responses: Vec::new(),
            bell: 0,
        };
        screen.reset_style();
        screen
    }

    #[cfg(test)]
    pub fn cols(&self) -> usize {
        self.cols
    }

    #[cfg(test)]
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Window title set by OSC 0/2, when the shell has set one.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Number of lines currently scrolled off the top.
    #[cfg(test)]
    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }

    /// Largest valid scroll offset for the viewport.
    pub fn max_scroll(&self) -> usize {
        self.scrollback.len()
    }

    /// How many times a BEL arrived (the TUI can flash the shell).
    pub fn take_bell(&mut self) -> bool {
        let rang = self.bell > 0;
        self.bell = 0;
        rang
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.cursor_col, self.cursor_row)
    }

    /// Drain bytes the shell expects as a reply (DSR, DA, window size).
    pub fn take_responses(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending_responses)
    }

    /// Parse a chunk of shell output into the grid.
    pub fn feed(&mut self, bytes: &[u8]) {
        // `advance` needs `&mut self` for `Perform`; the split borrow makes the
        // parser and the screen fields coexist.
        let mut parser = std::mem::replace(&mut self.parser, vte::Parser::new());
        parser.advance(self, bytes);
        self.parser = parser;
    }

    /// Resize the grid, preserving the overlapping top-left region.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(2);
        let rows = rows.max(2);
        if cols == self.cols && rows == self.rows {
            return;
        }
        let mut grid = vec![vec![Cell::default(); cols]; rows];
        for (row, line) in self.grid.iter().take(rows).enumerate() {
            for (col, cell) in line.iter().take(cols).enumerate() {
                grid[row][col] = cell.clone();
            }
        }
        self.grid = grid;
        self.cols = cols;
        self.rows = rows;
        self.cursor_col = self.cursor_col.min(cols - 1);
        self.cursor_row = self.cursor_row.min(rows - 1);
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.pending_wrap = false;
        self.last_cell = None;
        // A wide glyph at the old right edge may now be cut; blank the cell
        // after it rather than leaving half a glyph.
        for row in &mut self.grid {
            for col in 0..cols {
                if row[col].symbol.is_empty() && (col == 0 || row[col - 1].symbol.is_empty()) {
                    row[col].symbol = " ".to_string();
                }
            }
        }
    }

    /// A viewport line, combining scrollback and the live grid.
    ///
    /// `offset` is lines scrolled up from the bottom (0 = live screen).
    pub fn line(&self, row: usize, offset: usize) -> &[Cell] {
        let total = self.scrollback.len() + self.rows;
        let start = total.saturating_sub(self.rows + offset);
        let index = start + row;
        if index < self.scrollback.len() {
            &self.scrollback[index]
        } else {
            &self.grid[index - self.scrollback.len()]
        }
    }

    fn blank(&self) -> Cell {
        Cell {
            symbol: " ".to_string(),
            fg: Color::Reset,
            bg: self.bg,
            modifier: Modifier::empty(),
        }
    }

    fn blank_row(&self) -> Vec<Cell> {
        vec![self.blank(); self.cols]
    }

    fn reset_style(&mut self) {
        self.fg = Color::Reset;
        self.bg = Color::Reset;
        self.modifier = Modifier::empty();
    }

    fn reset(&mut self) {
        self.grid = vec![vec![Cell::default(); self.cols]; self.rows];
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.saved_cursor = (0, 0);
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.cursor_visible = true;
        self.app_cursor = false;
        self.wrap = true;
        self.pending_wrap = false;
        self.last_cell = None;
        self.alt = None;
        self.reset_style();
    }

    fn clamp_row(&self, row: usize) -> usize {
        row.min(self.rows - 1)
    }

    fn clamp_col(&self, col: usize) -> usize {
        col.min(self.cols - 1)
    }

    fn linefeed(&mut self) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_bottom {
            self.scroll_up(1);
        } else if self.cursor_row + 1 < self.rows {
            self.cursor_row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_top {
            self.scroll_down(1);
        } else if self.cursor_row > 0 {
            self.cursor_row -= 1;
        }
    }

    /// Scroll the region up by `n`, feeding whole-screen scrolls to scrollback.
    fn scroll_up(&mut self, n: usize) {
        let n = n.min(self.scroll_bottom - self.scroll_top + 1);
        let full_screen = self.scroll_top == 0 && self.scroll_bottom == self.rows - 1;
        for _ in 0..n {
            if full_screen {
                let line = self.grid.remove(self.scroll_top);
                self.scrollback.push(line);
            } else {
                self.grid.remove(self.scroll_top);
            }
            let insert_at = self.scroll_bottom + 1 - 1;
            let row = self.blank_row();
            self.grid.insert(insert_at.min(self.grid.len()), row);
        }
        if self.scrollback.len() > SCROLLBACK_LIMIT {
            let excess = self.scrollback.len() - SCROLLBACK_LIMIT;
            self.scrollback.drain(0..excess);
        }
    }

    /// Scroll the region down by `n` (no scrollback interaction).
    fn scroll_down(&mut self, n: usize) {
        let n = n.min(self.scroll_bottom - self.scroll_top + 1);
        for _ in 0..n {
            self.grid.remove(self.scroll_bottom);
            let row = self.blank_row();
            self.grid.insert(self.scroll_top, row);
        }
    }

    fn erase_line_range(&mut self, row: usize, from: usize, to: usize) {
        let cols = self.cols;
        let from = from.min(cols);
        let to = to.min(cols);
        let blank = self.blank();
        for cell in &mut self.grid[row][from..to] {
            *cell = blank.clone();
        }
    }

    fn set_cell(&mut self, row: usize, col: usize, symbol: String, wide: bool) {
        let cell = Cell {
            symbol,
            fg: self.fg,
            bg: self.bg,
            modifier: self.modifier,
        };
        self.grid[row][col] = cell;
        if wide && col + 1 < self.cols {
            self.grid[row][col + 1] = Cell {
                symbol: String::new(),
                fg: self.fg,
                bg: self.bg,
                modifier: self.modifier,
            };
        }
    }

    fn sgr(&mut self, params: &[u16]) {
        if params.is_empty() {
            self.reset_style();
            return;
        }
        let mut i = 0;
        while i < params.len() {
            match params[i] {
                0 => self.reset_style(),
                1 => self.modifier |= Modifier::BOLD,
                2 => self.modifier |= Modifier::DIM,
                3 => self.modifier |= Modifier::ITALIC,
                4 => self.modifier |= Modifier::UNDERLINED,
                5 | 6 => self.modifier |= Modifier::SLOW_BLINK,
                7 => self.modifier |= Modifier::REVERSED,
                8 => self.modifier |= Modifier::HIDDEN,
                9 => self.modifier |= Modifier::CROSSED_OUT,
                21 => self.modifier.remove(Modifier::BOLD),
                22 => self.modifier.remove(Modifier::BOLD | Modifier::DIM),
                23 => self.modifier.remove(Modifier::ITALIC),
                24 => self.modifier.remove(Modifier::UNDERLINED),
                25 => self
                    .modifier
                    .remove(Modifier::SLOW_BLINK | Modifier::RAPID_BLINK),
                27 => self.modifier.remove(Modifier::REVERSED),
                28 => self.modifier.remove(Modifier::HIDDEN),
                29 => self.modifier.remove(Modifier::CROSSED_OUT),
                30..=37 => self.fg = Color::Indexed((params[i] - 30) as u8),
                39 => self.fg = Color::Reset,
                40..=47 => self.bg = Color::Indexed((params[i] - 40) as u8),
                49 => self.bg = Color::Reset,
                90..=97 => self.fg = Color::Indexed((params[i] - 90 + 8) as u8),
                100..=107 => self.bg = Color::Indexed((params[i] - 100 + 8) as u8),
                38 | 48 => {
                    let (color, used) = parse_extended_color(&params[i + 1..]);
                    if let Some(color) = color {
                        if params[i] == 38 {
                            self.fg = color;
                        } else {
                            self.bg = color;
                        }
                    }
                    i += used;
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn device_status(&mut self, params: &[u16]) {
        match params.first().copied().unwrap_or(0) {
            5 => self.pending_responses.extend_from_slice(b"\x1b[0n"),
            6 => {
                let response = format!("\x1b[{};{}R", self.cursor_row + 1, self.cursor_col + 1);
                self.pending_responses
                    .extend_from_slice(response.as_bytes());
            }
            _ => {}
        }
    }

    fn set_mode(&mut self, params: &[u16], private: bool, enable: bool) {
        if !private {
            return;
        }
        for &mode in params {
            match (mode, enable) {
                (25, v) => self.cursor_visible = v,
                (1, v) => self.app_cursor = v,
                (7, v) => {
                    self.wrap = v;
                    if !v {
                        self.pending_wrap = false;
                    }
                }
                (1049 | 47 | 1047, true) => {
                    if self.alt.is_none() {
                        self.alt = Some(AltScreen {
                            rows: std::mem::take(&mut self.grid),
                            cursor_row: self.cursor_row,
                            cursor_col: self.cursor_col,
                        });
                        self.grid = vec![vec![Cell::default(); self.cols]; self.rows];
                        self.cursor_row = 0;
                        self.cursor_col = 0;
                        self.scroll_top = 0;
                        self.scroll_bottom = self.rows - 1;
                        self.pending_wrap = false;
                    }
                }
                (1049 | 47 | 1047, false) => {
                    if let Some(mut alt) = self.alt.take() {
                        self.cursor_row = alt.cursor_row.min(self.rows - 1);
                        self.cursor_col = alt.cursor_col.min(self.cols - 1);
                        // Resize the saved primary grid if the window changed
                        // size while the alternate screen was active.
                        alt.rows.resize(self.rows, self.blank_row());
                        for row in &mut alt.rows {
                            row.resize(self.cols, Cell::default());
                        }
                        self.grid = alt.rows;
                    }
                }
                _ => {}
            }
        }
    }
}

/// Parse a `38`/`48` SGR colour payload (`;5;n` or `;2;r;g;b`). Returns the
/// colour and how many parameters were consumed after the 38/48 itself.
fn parse_extended_color(params: &[u16]) -> (Option<Color>, usize) {
    match params.first().copied() {
        Some(5) => match params.get(1) {
            Some(&index) => (Some(Color::Indexed(index as u8)), 2),
            None => (None, 1),
        },
        Some(2) => {
            // Colon form may carry an extra colour-space id before r/g/b.
            let (r, g, b) = if params.len() >= 5 {
                (params[2], params[3], params[4])
            } else {
                (params[1], params[2], params[3])
            };
            (
                Some(Color::Rgb(r as u8, g as u8, b as u8)),
                if params.len() >= 5 { 5 } else { 4 },
            )
        }
        _ => (None, 1),
    }
}

impl Perform for Screen {
    fn print(&mut self, c: char) {
        let width = UnicodeWidthChar::width(c).unwrap_or(1);
        if width == 0 {
            if let Some((row, col)) = self.last_cell {
                self.grid[row][col].symbol.push(c);
            }
            return;
        }
        let width = width.min(2);
        if self.pending_wrap {
            self.cursor_col = 0;
            self.linefeed();
        }
        if width == 2 && self.cursor_col + 1 >= self.cols {
            if self.wrap {
                self.cursor_col = 0;
                self.linefeed();
            } else {
                self.cursor_col = self.cols - 1;
            }
        }
        let row = self.clamp_row(self.cursor_row);
        let col = self.clamp_col(self.cursor_col);
        let mut symbol = String::new();
        symbol.push(c);
        self.set_cell(row, col, symbol, width == 2);
        self.last_cell = Some((row, col));
        self.cursor_row = row;
        self.cursor_col = col + width;
        if self.cursor_col >= self.cols {
            self.cursor_col = self.cols - 1;
            if self.wrap {
                self.pending_wrap = true;
            }
        }
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => self.bell += 1,
            0x08 => {
                self.pending_wrap = false;
                self.cursor_col = self.cursor_col.saturating_sub(1);
            }
            0x09 => {
                self.pending_wrap = false;
                let next = ((self.cursor_col / 8) + 1) * 8;
                self.cursor_col = next.min(self.cols - 1);
            }
            0x0a..=0x0c => self.linefeed(),
            0x0d => {
                self.pending_wrap = false;
                self.cursor_col = 0;
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        let flat: Vec<u16> = params.iter().flatten().copied().collect();
        let n = |i: usize, default: usize| -> usize {
            match flat.get(i).copied() {
                Some(0) | None => default,
                Some(v) => v as usize,
            }
        };
        let private = intermediates.first() == Some(&b'?');
        match action {
            'm' => self.sgr(&flat),
            'H' | 'f' => {
                self.cursor_row = self.clamp_row(n(0, 1) - 1);
                self.cursor_col = self.clamp_col(n(1, 1) - 1);
                self.pending_wrap = false;
            }
            'A' => {
                self.cursor_row = self.cursor_row.saturating_sub(n(0, 1));
                self.pending_wrap = false;
            }
            'B' | 'e' => {
                self.cursor_row = self.clamp_row(self.cursor_row + n(0, 1));
                self.pending_wrap = false;
            }
            'C' | 'a' => {
                self.cursor_col = self.clamp_col(self.cursor_col + n(0, 1));
                self.pending_wrap = false;
            }
            'D' => {
                self.cursor_col = self.cursor_col.saturating_sub(n(0, 1));
                self.pending_wrap = false;
            }
            'E' => {
                self.cursor_row = self.clamp_row(self.cursor_row + n(0, 1));
                self.cursor_col = 0;
                self.pending_wrap = false;
            }
            'F' => {
                self.cursor_row = self.cursor_row.saturating_sub(n(0, 1));
                self.cursor_col = 0;
                self.pending_wrap = false;
            }
            'G' | '`' => {
                self.cursor_col = self.clamp_col(n(0, 1) - 1);
                self.pending_wrap = false;
            }
            'd' => {
                self.cursor_row = self.clamp_row(n(0, 1) - 1);
                self.pending_wrap = false;
            }
            'J' => {
                let mode = flat.first().copied().unwrap_or(0);
                match mode {
                    0 => {
                        self.erase_line_range(self.cursor_row, self.cursor_col, self.cols);
                        for row in self.cursor_row + 1..self.rows {
                            self.erase_line_range(row, 0, self.cols);
                        }
                    }
                    1 => {
                        for row in 0..self.cursor_row {
                            self.erase_line_range(row, 0, self.cols);
                        }
                        self.erase_line_range(self.cursor_row, 0, self.cursor_col + 1);
                    }
                    _ => {
                        for row in 0..self.rows {
                            self.erase_line_range(row, 0, self.cols);
                        }
                        if mode == 3 {
                            self.scrollback.clear();
                        }
                    }
                }
                self.pending_wrap = false;
            }
            'K' => {
                let mode = flat.first().copied().unwrap_or(0);
                match mode {
                    0 => self.erase_line_range(self.cursor_row, self.cursor_col, self.cols),
                    1 => self.erase_line_range(self.cursor_row, 0, self.cursor_col + 1),
                    _ => self.erase_line_range(self.cursor_row, 0, self.cols),
                }
                self.pending_wrap = false;
            }
            'X' => {
                let count = n(0, 1);
                let end = (self.cursor_col + count).min(self.cols);
                self.erase_line_range(self.cursor_row, self.cursor_col, end);
            }
            'L' => {
                let count = n(0, 1);
                for _ in 0..count.min(self.rows - self.cursor_row) {
                    self.grid.remove(self.scroll_bottom);
                    let row = self.blank_row();
                    self.grid.insert(self.cursor_row, row);
                }
            }
            'M' => {
                let count = n(0, 1);
                for _ in 0..count.min(self.rows - self.cursor_row) {
                    self.grid.remove(self.cursor_row);
                    let row = self.blank_row();
                    self.grid.insert(self.scroll_bottom, row);
                }
            }
            '@' => {
                let count = n(0, 1).min(self.cols - self.cursor_col);
                let blank = self.blank();
                let row = &mut self.grid[self.cursor_row];
                for _ in 0..count {
                    row.insert(self.cursor_col, blank.clone());
                }
                row.truncate(self.cols);
            }
            'P' => {
                let count = n(0, 1).min(self.cols - self.cursor_col);
                let row = &mut self.grid[self.cursor_row];
                row.drain(self.cursor_col..self.cursor_col + count);
                row.resize(self.cols, Cell::default());
            }
            'r' => {
                let top = n(0, 1).saturating_sub(1);
                let bottom = n(1, self.rows).saturating_sub(1);
                if top < bottom && bottom < self.rows {
                    self.scroll_top = top;
                    self.scroll_bottom = bottom;
                    self.cursor_row = 0;
                    self.cursor_col = 0;
                }
            }
            'S' => self.scroll_up(n(0, 1)),
            'T' => self.scroll_down(n(0, 1)),
            'n' => self.device_status(&flat),
            'c' => {
                if flat.first().copied().unwrap_or(0) == 0 {
                    // VT100 with advanced video; enough for readline/agents.
                    self.pending_responses.extend_from_slice(b"\x1b[?1;2c");
                }
            }
            't' => {
                if flat.first().copied() == Some(18) {
                    let response = format!("\x1b[8;{};{}t", self.rows, self.cols);
                    self.pending_responses
                        .extend_from_slice(response.as_bytes());
                }
            }
            'h' => self.set_mode(&flat, private, true),
            'l' => self.set_mode(&flat, private, false),
            's' => self.saved_cursor = (self.cursor_row, self.cursor_col),
            'u' => {
                self.cursor_row = self.clamp_row(self.saved_cursor.0);
                self.cursor_col = self.clamp_col(self.saved_cursor.1);
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, byte: u8) {
        match byte {
            b'7' => self.saved_cursor = (self.cursor_row, self.cursor_col),
            b'8' => {
                self.cursor_row = self.clamp_row(self.saved_cursor.0);
                self.cursor_col = self.clamp_col(self.saved_cursor.1);
            }
            b'M' => self.reverse_index(),
            b'D' => self.linefeed(),
            b'E' => {
                self.cursor_col = 0;
                self.linefeed();
            }
            b'c' => self.reset(),
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if params.len() >= 2 && (params[0] == b"0" || params[0] == b"2") {
            let title = String::from_utf8_lossy(params[1]).trim().to_string();
            if !title.is_empty() {
                self.title = Some(title);
            }
        }
    }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
