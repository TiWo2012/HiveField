//! Terminal state: grid, scrollback, cursor, modes and editing operations.
//!
//! Byte-stream parsing lives in `perform.rs`; this module holds the state and
//! the operations the `vte::Perform` callbacks invoke.

use std::collections::{HashMap, VecDeque};

use unicode_width::UnicodeWidthChar;

use crate::cell::{Attrs, Cell, Color, Symbol, Underline};
use crate::kitty::{ImageData, KittyState, Placement};

pub const SCROLLBACK_LIMIT: usize = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pen {
    pub fg: Color,
    pub bg: Color,
    pub attrs: Attrs,
    pub link: Option<u16>,
}

impl Default for Pen {
    fn default() -> Self {
        Self { fg: Color::Default, bg: Color::Default, attrs: Attrs::default(), link: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseMode {
    None,
    /// 1000: press/release only.
    Click,
    /// 1002: press/release + drag.
    Drag,
    /// 1003: all motion.
    Motion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Modes {
    pub cursor_visible: bool,
    pub alt_screen: bool,
    pub bracketed_paste: bool,
    pub app_cursor: bool,
    pub origin: bool,
    pub auto_wrap: bool,
    pub insert: bool,
    pub mouse: MouseMode,
    pub mouse_sgr: bool,
    pub mouse_utf8: bool,
    pub focus_events: bool,
    pub reverse_video: bool,
    /// Kitty keyboard protocol flags (`CSI > flags u`), 0 = legacy encoding.
    pub kitty_keyboard: u8,
}

impl Default for Modes {
    fn default() -> Self {
        Self {
            cursor_visible: true,
            alt_screen: false,
            bracketed_paste: false,
            app_cursor: false,
            origin: false,
            auto_wrap: true,
            insert: false,
            mouse: MouseMode::None,
            mouse_sgr: false,
            mouse_utf8: false,
            focus_events: false,
            reverse_video: false,
            kitty_keyboard: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SavedCursor {
    pub cursor: Cursor,
    pub pen: Pen,
    pub pending_wrap: bool,
    pub origin: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEvent {
    Bell,
    Title(String),
    ClipboardStore(String),
    /// OSC 133 prompt mark: 133;A = prompt start, B = prompt end, C = command
    /// start, D = command end (`;exit=N`). `line` is the absolute buffer line
    /// (scrollback + cursor row) and `col` the cursor column at the moment the
    /// mark was parsed, so batched output still records accurate positions.
    PromptMark { kind: char, line: usize, col: usize, exit_code: Option<i32> },
    WorkingDirectory(String),
}

struct AltState {
    grid: Vec<Vec<Cell>>,
    scrollback: VecDeque<Vec<Cell>>,
    cursor: Cursor,
    saved: SavedCursor,
    pen: Pen,
    scroll_top: usize,
    scroll_bottom: usize,
    tabs: Vec<bool>,
}

pub struct Term {
    pub(crate) cols: usize,
    pub(crate) rows: usize,
    pub(crate) grid: Vec<Vec<Cell>>,
    pub(crate) scrollback: VecDeque<Vec<Cell>>,
    pub(crate) scrollback_limit: usize,
    pub(crate) cursor: Cursor,
    pub(crate) saved: SavedCursor,
    pub(crate) pen: Pen,
    pub(crate) modes: Modes,
    pub(crate) scroll_top: usize,
    pub(crate) scroll_bottom: usize,
    pub(crate) tabs: Vec<bool>,
    pub(crate) pending_wrap: bool,
    last_printed: Option<(usize, usize)>,
    alt: Option<AltState>,
    title: Option<String>,
    pub(crate) responses: Vec<u8>,
    pub(crate) events: Vec<TermEvent>,
    pub(crate) kitty: KittyState,
    pub(crate) kitty_stack: Vec<u8>,
    links: Vec<String>,
    link_ids: HashMap<String, u16>,
    pub(crate) parser: vte::Parser,
    pub(crate) apc: Vec<u8>,
    pub(crate) collecting_apc: bool,
    pub(crate) apc_esc: bool,
    pub(crate) apc_pending_esc: bool,
    /// Monotonic counter bumped on every state change (renderer dirty check).
    revision: u64,
    /// Bumped on full-screen invalidation (scrollback edits, reset, clear).
    cleared: u64,
}

impl Term {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(2);
        let mut term = Self {
            cols,
            rows,
            grid: vec![vec![Cell::blank(); cols]; rows],
            scrollback: VecDeque::new(),
            scrollback_limit: SCROLLBACK_LIMIT,
            cursor: Cursor::default(),
            saved: SavedCursor::default(),
            pen: Pen::default(),
            modes: Modes::default(),
            scroll_top: 0,
            scroll_bottom: rows - 1,
            tabs: default_tabs(cols),
            pending_wrap: false,
            last_printed: None,
            alt: None,
            title: None,
            responses: Vec::new(),
            events: Vec::new(),
            kitty: KittyState::default(),
            kitty_stack: Vec::new(),
            links: Vec::new(),
            link_ids: HashMap::new(),
            parser: vte::Parser::new(),
            apc: Vec::new(),
            collecting_apc: false,
            apc_esc: false,
            apc_pending_esc: false,
            revision: 0,
            cleared: 0,
        };
        term.saved = SavedCursor { cursor: term.cursor, pen: term.pen, pending_wrap: false, origin: false };
        term
    }

    pub fn cols(&self) -> usize {
        self.cols
    }
    pub fn rows(&self) -> usize {
        self.rows
    }
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }
    pub fn pen(&self) -> Pen {
        self.pen
    }
    pub fn modes(&self) -> &Modes {
        &self.modes
    }
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn cleared_revision(&self) -> u64 {
        self.cleared
    }
    pub(crate) fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }
    pub fn grid_line(&self, row: usize) -> &[Cell] {
        &self.grid[row]
    }
    pub fn scrollback_line(&self, index: usize) -> Option<&[Cell]> {
        self.scrollback.get(index).map(|v| v.as_slice())
    }

    /// A viewport line: `scroll_offset` lines scrolled up from the live grid
    /// (0 = bottom). Row 0 is the topmost visible row.
    pub fn viewport_line(&self, row: usize, scroll_offset: usize) -> &[Cell] {
        let offset = scroll_offset.min(self.scrollback.len());
        let total = self.scrollback.len() + self.rows;
        let start = total.saturating_sub(self.rows + offset);
        let index = start + row;
        if index < self.scrollback.len() {
            &self.scrollback[index]
        } else {
            &self.grid[index - self.scrollback.len()]
        }
    }

    /// A visible grid cell by viewport coordinates.
    pub fn viewport_cell(&self, row: usize, col: usize, scroll_offset: usize) -> Option<&Cell> {
        self.viewport_line(row, scroll_offset).get(col)
    }

    /// Viewport cell for a selection (row is absolute: scrollback index or
    /// scrollback.len() + grid row).
    pub fn absolute_line_count(&self) -> usize {
        self.scrollback.len() + self.rows
    }

    pub fn absolute_line(&self, index: usize) -> Option<&[Cell]> {
        if index < self.scrollback.len() {
            self.scrollback.get(index).map(|v| v.as_slice())
        } else {
            self.grid.get(index - self.scrollback.len()).map(|v| v.as_slice())
        }
    }

    pub fn images(&self) -> &HashMap<u32, ImageData> {
        &self.kitty.images
    }

    pub fn placements(&self) -> &[Placement] {
        &self.kitty.placements
    }

    pub fn hyperlink(&self, id: u16) -> Option<&str> {
        self.links.get(id as usize).map(|s| s.as_str())
    }

    pub fn take_responses(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.responses)
    }

    pub fn take_events(&mut self) -> Vec<TermEvent> {
        std::mem::take(&mut self.events)
    }

    /// Parse a chunk of terminal output.
    ///
    /// APC strings (`ESC _ ... ST`) are filtered out before the `vte` parser
    /// (which discards them) so Kitty graphics payloads reach the graphics
    /// handler, including when a sequence is split across reads.
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut parser = std::mem::replace(&mut self.parser, vte::Parser::new());
        let mut plain: Vec<u8> = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if self.collecting_apc {
                if self.apc_esc {
                    self.apc_esc = false;
                    if b == b'\\' {
                        self.collecting_apc = false;
                        self.finish_apc();
                        i += 1;
                        continue;
                    }
                    self.apc.push(0x1b);
                }
                match b {
                    0x1b => self.apc_esc = true,
                    0x07 => {
                        self.collecting_apc = false;
                        self.finish_apc();
                    }
                    _ => self.apc.push(b),
                }
                i += 1;
                continue;
            }
            if self.apc_pending_esc {
                self.apc_pending_esc = false;
                if b == b'_' {
                    self.collecting_apc = true;
                    self.apc.clear();
                    self.apc_esc = false;
                    i += 1;
                    continue;
                }
                plain.push(0x1b);
            }
            if b == 0x1b {
                if i + 1 == bytes.len() {
                    // Hold the ESC back: the next read decides whether this is
                    // an APC introducer or a plain escape sequence.
                    self.apc_pending_esc = true;
                    i += 1;
                    continue;
                }
                if bytes[i + 1] == b'_' {
                    if !plain.is_empty() {
                        parser.advance(self, &plain);
                        plain.clear();
                    }
                    self.collecting_apc = true;
                    self.apc.clear();
                    self.apc_esc = false;
                    i += 2;
                    continue;
                }
            }
            plain.push(b);
            i += 1;
        }
        if !plain.is_empty() {
            parser.advance(self, &plain);
        }
        self.parser = parser;
        self.touch();
    }

    /// Dispatch a complete APC payload (bytes after `ESC _`).
    fn finish_apc(&mut self) {
        let payload = std::mem::take(&mut self.apc);
        if payload.first() != Some(&b'G') {
            return;
        }
        let before = self.kitty.placements.len();
        let reply = self.kitty.feed(&payload[1..]);
        // New placements anchor at the cursor cell.
        let (row, col) = (self.cursor.row, self.cursor.col);
        for placement in self.kitty.placements.iter_mut().skip(before) {
            placement.col = col;
            placement.row = row;
        }
        if let Some(reply) = reply {
            self.responses.extend_from_slice(b"\x1b_G");
            self.responses.extend_from_slice(reply.as_bytes());
            self.responses.extend_from_slice(b"\x1b\\");
        }
        self.touch();
    }

    fn blank_row(&self) -> Vec<Cell> {
        vec![Cell::blank(); self.cols]
    }

    fn erased_cell(&self) -> Cell {
        Cell::erased(self.pen.bg, Attrs::default())
    }

    /// Write one printable character at the cursor.
    pub(crate) fn print(&mut self, c: char) {
        let width = UnicodeWidthChar::width(c).unwrap_or(0);
        if c.is_control() {
            return;
        }
        if width == 0 {
            // Combining mark: attach to the last printed cell (or the cell to
            // the left of the cursor) so clusters stay together.
            let target = self.last_printed.or_else(|| {
                let col = if self.pending_wrap { self.cursor.col } else { self.cursor.col.checked_sub(1)? };
                Some((self.cursor.row, col))
            });
            if let Some((row, col)) = target {
                if let Some(cell) = self.grid.get_mut(row).and_then(|r| r.get_mut(col)) {
                    if !cell.symbol.is_continuation() {
                        cell.symbol.append(c);
                        self.pending_wrap = false;
                        self.touch();
                    }
                }
            }
            return;
        }
        if width == 2 && self.cols >= 2 {
            // A wide glyph cannot start in the last column: wrap first.
            if self.cursor.col + 1 >= self.cols {
                if self.modes.auto_wrap {
                    self.cursor.col = 0;
                    self.line_feed();
                } else {
                    self.cursor.col = self.cols.saturating_sub(2);
                }
                self.pending_wrap = false;
            }
        }
        if self.pending_wrap {
            if self.modes.auto_wrap {
                self.cursor.col = 0;
                self.line_feed();
            }
            self.pending_wrap = false;
        }
        if width == 2 && self.cursor.col + 1 >= self.cols {
            // Width changed or wrap disabled: fall back to a single-width cell.
            self.put_cell(c, 1);
            return;
        }
        self.put_cell(c, width);
    }

    fn put_cell(&mut self, c: char, width: usize) {
        let row = self.cursor.row;
        let col = self.cursor.col;
        if self.modes.insert {
            let line = &mut self.grid[row];
            for _ in 0..width {
                line.insert(col, Cell::blank());
                line.pop();
            }
        }
        let pen = self.pen;
        let cell = Cell {
            symbol: Symbol::Char(c),
            fg: pen.fg,
            bg: pen.bg,
            attrs: pen.attrs,
            link: pen.link,
        };
        self.grid[row][col] = cell;
        if width == 2 && col + 1 < self.cols {
            self.grid[row][col + 1] = Cell {
                symbol: Symbol::Empty,
                fg: pen.fg,
                bg: pen.bg,
                attrs: pen.attrs,
                link: pen.link,
            };
        }
        self.last_printed = Some((row, col));
        let advance = width.max(1);
        if col + advance >= self.cols {
            self.cursor.col = self.cols - 1;
            self.pending_wrap = true;
        } else {
            self.cursor.col = col + advance;
            self.pending_wrap = false;
        }
        self.touch();
    }

    /// CSI b (REP): repeat the last printed printable `n` times.
    pub(crate) fn repeat_last(&mut self, n: usize) {
        if let Some((row, col)) = self.last_printed {
            let ch = match &self.grid[row][col].symbol {
                Symbol::Char(c) => Some(*c),
                Symbol::Text(s) => s.chars().next(),
                Symbol::Empty => None,
            };
            if let Some(c) = ch {
                for _ in 0..n.min(1000) {
                    self.print(c);
                }
            }
        }
    }

    pub(crate) fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => self.events.push(TermEvent::Bell),
            0x08 => {
                // BS: clears the pending-wrap latch first, then moves left.
                if self.modes.auto_wrap && self.pending_wrap {
                    self.pending_wrap = false;
                } else if self.cursor.col > 0 {
                    self.cursor.col -= 1;
                }
                self.last_printed = None;
            }
            0x09 => {
                // HT: next tab stop.
                let mut col = self.cursor.col + 1;
                while col < self.cols && !self.tabs.get(col).copied().unwrap_or(false) {
                    col += 1;
                }
                self.cursor.col = col.min(self.cols - 1);
                self.pending_wrap = false;
                self.last_printed = None;
            }
            0x0A | 0x0B | 0x0C => {
                self.line_feed();
                if byte == 0x0C {
                    // Form feed behaves like line feed in terminals.
                }
                self.last_printed = None;
            }
            0x0D => {
                self.cursor.col = 0;
                self.pending_wrap = false;
                self.last_printed = None;
            }
            0x0E | 0x0F => {} // SO/SI charset shift — not supported
            _ => {}
        }
        self.touch();
    }

    pub(crate) fn line_feed(&mut self) {
        self.pending_wrap = false;
        if self.cursor.row == self.scroll_bottom {
            self.scroll_up_region(1);
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        } else {
            // Cursor below the scroll region's bottom edge: stop at last row.
            self.cursor.row = self.rows - 1;
        }
        self.last_printed = None;
        self.touch();
    }

    pub(crate) fn reverse_index(&mut self) {
        self.pending_wrap = false;
        if self.cursor.row == self.scroll_top {
            self.scroll_down_region(1);
        } else if self.cursor.row > 0 {
            self.cursor.row -= 1;
        }
        self.last_printed = None;
        self.touch();
    }

    fn full_screen_region(&self) -> bool {
        self.scroll_top == 0 && self.scroll_bottom == self.rows - 1
    }

    pub(crate) fn scroll_up_region(&mut self, n: usize) {
        let top = self.scroll_top;
        let bottom = self.scroll_bottom;
        let n = n.min(bottom - top + 1);
        let full = self.full_screen_region() && self.alt.is_none();
        for _ in 0..n {
            let removed = self.grid.remove(top);
            if full {
                self.push_scrollback(removed);
            }
            self.grid.insert(bottom, self.blank_row());
        }
        self.touch();
    }

    pub(crate) fn scroll_down_region(&mut self, n: usize) {
        let top = self.scroll_top;
        let bottom = self.scroll_bottom;
        let n = n.min(bottom - top + 1);
        for _ in 0..n {
            self.grid.remove(bottom);
            self.grid.insert(top, self.blank_row());
        }
        self.touch();
    }

    fn push_scrollback(&mut self, line: Vec<Cell>) {
        if self.scrollback_limit == 0 {
            return;
        }
        while self.scrollback.len() >= self.scrollback_limit {
            self.scrollback.pop_front();
            self.cleared = self.cleared.wrapping_add(1);
        }
        self.scrollback.push_back(line);
    }

    // ---- cursor movement ----

    pub(crate) fn cursor_up(&mut self, n: usize) {
        let top = if self.cursor.row >= self.scroll_top { self.scroll_top } else { 0 };
        self.cursor.row = self.cursor.row.saturating_sub(n).max(top);
        self.pending_wrap = false;
        self.last_printed = None;
    }

    pub(crate) fn cursor_down(&mut self, n: usize) {
        let bottom = if self.cursor.row <= self.scroll_bottom { self.scroll_bottom } else { self.rows - 1 };
        self.cursor.row = (self.cursor.row + n).min(bottom);
        self.pending_wrap = false;
        self.last_printed = None;
    }

    pub(crate) fn cursor_left(&mut self, n: usize) {
        self.cursor.col = self.cursor.col.saturating_sub(n);
        self.pending_wrap = false;
        self.last_printed = None;
    }

    pub(crate) fn cursor_right(&mut self, n: usize) {
        self.cursor.col = (self.cursor.col + n).min(self.cols - 1);
        self.pending_wrap = false;
        self.last_printed = None;
    }

    /// CUP / HVP / VPA: 1-based row/col, relative to the scroll region when
    /// origin mode is set.
    pub(crate) fn move_to(&mut self, row: Option<usize>, col: Option<usize>) {
        let row = row.unwrap_or(1).max(1) - 1;
        let col = col.unwrap_or(1).max(1) - 1;
        if self.modes.origin {
            let height = self.scroll_bottom - self.scroll_top + 1;
            self.cursor.row = self.scroll_top + row.min(height - 1);
        } else {
            self.cursor.row = row.min(self.rows - 1);
        }
        self.cursor.col = col.min(self.cols - 1);
        self.pending_wrap = false;
        self.last_printed = None;
    }

    pub(crate) fn set_col(&mut self, col: Option<usize>) {
        self.cursor.col = (col.unwrap_or(1).max(1) - 1).min(self.cols - 1);
        self.pending_wrap = false;
        self.last_printed = None;
    }

    pub(crate) fn set_row(&mut self, row: Option<usize>) {
        let row = row.unwrap_or(1).max(1) - 1;
        if self.modes.origin {
            let height = self.scroll_bottom - self.scroll_top + 1;
            self.cursor.row = self.scroll_top + row.min(height - 1);
        } else {
            self.cursor.row = row.min(self.rows - 1);
        }
        self.pending_wrap = false;
        self.last_printed = None;
    }

    pub(crate) fn set_scroll_region(&mut self, top: Option<usize>, bottom: Option<usize>) {
        let top = top.unwrap_or(1).max(1) - 1;
        let bottom = bottom.unwrap_or(self.rows).max(1) - 1;
        let bottom = bottom.min(self.rows - 1);
        if top < bottom {
            self.scroll_top = top;
            self.scroll_bottom = bottom;
        } else {
            self.scroll_top = 0;
            self.scroll_bottom = self.rows - 1;
        }
        self.move_to(Some(1), Some(1));
    }

    pub(crate) fn save_cursor(&mut self) {
        self.saved = SavedCursor {
            cursor: self.cursor,
            pen: self.pen,
            pending_wrap: self.pending_wrap,
            origin: self.modes.origin,
        };
    }

    pub(crate) fn restore_cursor(&mut self) {
        self.cursor = self.saved.cursor;
        self.pen = self.saved.pen;
        self.pending_wrap = self.saved.pending_wrap;
        self.modes.origin = self.saved.origin;
        self.cursor.row = self.cursor.row.min(self.rows - 1);
        self.cursor.col = self.cursor.col.min(self.cols - 1);
        self.last_printed = None;
    }

    // ---- erasing / editing ----

    pub(crate) fn erase_in_line(&mut self, mode: usize) {
        let erased = self.erased_cell();
        let row = self.cursor.row;
        let col = self.cursor.col;
        match mode {
            0 => {
                for c in col..self.cols {
                    self.grid[row][c] = erased.clone();
                }
            }
            1 => {
                for c in 0..=col.min(self.cols - 1) {
                    self.grid[row][c] = erased.clone();
                }
            }
            2 => {
                for c in 0..self.cols {
                    self.grid[row][c] = erased.clone();
                }
            }
            _ => {}
        }
        self.pending_wrap = false;
        self.last_printed = None;
        self.touch();
    }

    pub(crate) fn erase_in_display(&mut self, mode: usize) {
        let erased = self.erased_cell();
        let row = self.cursor.row;
        let col = self.cursor.col;
        match mode {
            0 => {
                for c in col..self.cols {
                    self.grid[row][c] = erased.clone();
                }
                for r in row + 1..self.rows {
                    for c in 0..self.cols {
                        self.grid[r][c] = erased.clone();
                    }
                }
            }
            1 => {
                for r in 0..row {
                    for c in 0..self.cols {
                        self.grid[r][c] = erased.clone();
                    }
                }
                for c in 0..=col.min(self.cols - 1) {
                    self.grid[row][c] = erased.clone();
                }
            }
            2 | 3 => {
                for r in 0..self.rows {
                    for c in 0..self.cols {
                        self.grid[r][c] = erased.clone();
                    }
                }
                if mode == 3 {
                    self.scrollback.clear();
                }
                self.cleared = self.cleared.wrapping_add(1);
            }
            _ => {}
        }
        self.pending_wrap = false;
        self.last_printed = None;
        self.touch();
    }

    pub(crate) fn erase_chars(&mut self, n: usize) {
        let erased = self.erased_cell();
        let row = self.cursor.row;
        let end = (self.cursor.col + n.max(1)).min(self.cols);
        for c in self.cursor.col..end {
            self.grid[row][c] = erased.clone();
        }
        self.touch();
    }

    pub(crate) fn insert_chars(&mut self, n: usize) {
        let n = n.max(1).min(self.cols - self.cursor.col);
        let row = self.cursor.row;
        let col = self.cursor.col;
        let blank = self.erased_cell();
        for _ in 0..n {
            self.grid[row].insert(col, blank.clone());
            self.grid[row].pop();
        }
        self.touch();
    }

    pub(crate) fn delete_chars(&mut self, n: usize) {
        let n = n.max(1).min(self.cols - self.cursor.col);
        let row = self.cursor.row;
        let col = self.cursor.col;
        for _ in 0..n {
            self.grid[row].remove(col);
            self.grid[row].push(Cell::blank());
        }
        self.touch();
    }

    pub(crate) fn insert_lines(&mut self, n: usize) {
        if self.cursor.row < self.scroll_top || self.cursor.row > self.scroll_bottom {
            return;
        }
        let row = self.cursor.row;
        let bottom = self.scroll_bottom;
        let n = n.max(1).min(bottom - row + 1);
        for _ in 0..n {
            self.grid.remove(bottom);
            self.grid.insert(row, self.blank_row());
        }
        self.cursor.col = 0;
        self.pending_wrap = false;
        self.touch();
    }

    pub(crate) fn delete_lines(&mut self, n: usize) {
        if self.cursor.row < self.scroll_top || self.cursor.row > self.scroll_bottom {
            return;
        }
        let row = self.cursor.row;
        let bottom = self.scroll_bottom;
        let n = n.max(1).min(bottom - row + 1);
        for _ in 0..n {
            self.grid.remove(row);
            self.grid.insert(bottom, self.blank_row());
        }
        self.cursor.col = 0;
        self.pending_wrap = false;
        self.touch();
    }

    // ---- tabs ----

    pub(crate) fn tab_clear(&mut self, mode: usize) {
        match mode {
            0 => {
                if let Some(t) = self.tabs.get_mut(self.cursor.col) {
                    *t = false;
                }
            }
            3 => self.tabs.iter_mut().for_each(|t| *t = false),
            _ => {}
        }
    }

    pub(crate) fn tab_set(&mut self) {
        if let Some(t) = self.tabs.get_mut(self.cursor.col) {
            *t = true;
        }
    }

    pub(crate) fn tab_back(&mut self, n: usize) {
        let mut col = self.cursor.col;
        for _ in 0..n.max(1) {
            while col > 0 {
                col -= 1;
                if self.tabs.get(col).copied().unwrap_or(false) {
                    break;
                }
            }
        }
        self.cursor.col = col;
        self.pending_wrap = false;
    }

    // ---- SGR ----

    pub(crate) fn sgr(&mut self, params: &[Vec<u16>]) {
        if params.is_empty() {
            self.pen.fg = Color::Default;
            self.pen.bg = Color::Default;
            self.pen.attrs = Attrs::default();
            return;
        }
        let mut i = 0;
        while i < params.len() {
            let p = params[i].first().copied().unwrap_or(0);
            match p {
                0 => {
                    self.pen.fg = Color::Default;
                    self.pen.bg = Color::Default;
                    self.pen.attrs = Attrs::default();
                }
                1 => self.pen.attrs.bold = true,
                2 => self.pen.attrs.dim = true,
                3 => self.pen.attrs.italic = true,
                4 => {
                    // 4:0 = off, 4:1..5 = styles, plain 4 = single.
                    let sub = params[i].get(1).copied().unwrap_or(1);
                    self.pen.attrs.underline = match sub {
                        0 => Underline::None,
                        2 => Underline::Double,
                        3 => Underline::Curly,
                        4 => Underline::Dotted,
                        5 => Underline::Dashed,
                        _ => Underline::Single,
                    };
                }
                5 | 6 => self.pen.attrs.blink = true,
                7 => self.pen.attrs.inverse = true,
                8 => self.pen.attrs.hidden = true,
                9 => self.pen.attrs.strikethrough = true,
                21 => self.pen.attrs.underline = Underline::Double,
                22 => {
                    self.pen.attrs.bold = false;
                    self.pen.attrs.dim = false;
                }
                23 => self.pen.attrs.italic = false,
                24 => self.pen.attrs.underline = Underline::None,
                25 => self.pen.attrs.blink = false,
                27 => self.pen.attrs.inverse = false,
                28 => self.pen.attrs.hidden = false,
                29 => self.pen.attrs.strikethrough = false,
                30..=37 => self.pen.fg = Color::Indexed((p - 30) as u8),
                38 => {
                    if let Some((color, consumed)) = parse_extended_color(params, i) {
                        self.pen.fg = color;
                        i += consumed;
                    }
                }
                39 => self.pen.fg = Color::Default,
                40..=47 => self.pen.bg = Color::Indexed((p - 40) as u8),
                48 => {
                    if let Some((color, consumed)) = parse_extended_color(params, i) {
                        self.pen.bg = color;
                        i += consumed;
                    }
                }
                49 => self.pen.bg = Color::Default,
                53 => self.pen.attrs.overline = true,
                55 => self.pen.attrs.overline = false,
                90..=97 => self.pen.fg = Color::Indexed((p - 90 + 8) as u8),
                100..=107 => self.pen.bg = Color::Indexed((p - 100 + 8) as u8),
                _ => {}
            }
            i += 1;
        }
    }

    // ---- modes ----

    pub(crate) fn set_mode(&mut self, params: &[u16], private: bool, set: bool) {
        for &p in params {
            if !private {
                match p {
                    4 => self.modes.insert = set,
                    20 => {} // LNM: line feed implies CR (ignored: shells use ONLCR)
                    _ => {}
                }
                continue;
            }
            match p {
                1 => self.modes.app_cursor = set,
                5 => self.modes.reverse_video = set,
                6 => {
                    self.modes.origin = set;
                    self.move_to(Some(1), Some(1));
                }
                7 => {
                    self.modes.auto_wrap = set;
                    if !set {
                        self.pending_wrap = false;
                    }
                }
                25 => self.modes.cursor_visible = set,
                1000 => self.modes.mouse = if set { MouseMode::Click } else { MouseMode::None },
                1002 => self.modes.mouse = if set { MouseMode::Drag } else { MouseMode::None },
                1003 => self.modes.mouse = if set { MouseMode::Motion } else { MouseMode::None },
                1004 => self.modes.focus_events = set,
                1005 => self.modes.mouse_utf8 = set,
                1006 => self.modes.mouse_sgr = set,
                2004 => self.modes.bracketed_paste = set,
                47 | 1047 | 1049 => {
                    if set {
                        self.enter_alt(p == 1049);
                    } else {
                        self.leave_alt();
                    }
                }
                _ => {}
            }
        }
        self.touch();
    }

    fn enter_alt(&mut self, clear: bool) {
        if self.alt.is_some() {
            // Already on the alternate screen: 1049 clears it.
            if clear {
                for row in &mut self.grid {
                    row.fill(Cell::blank());
                }
                self.cursor = Cursor::default();
            }
            return;
        }
        let alt_grid = if clear {
            vec![vec![Cell::blank(); self.cols]; self.rows]
        } else {
            self.grid.clone()
        };
        let saved = AltState {
            grid: std::mem::replace(&mut self.grid, alt_grid),
            scrollback: std::mem::take(&mut self.scrollback),
            cursor: self.cursor,
            saved: self.saved,
            pen: self.pen,
            scroll_top: self.scroll_top,
            scroll_bottom: self.scroll_bottom,
            tabs: self.tabs.clone(),
        };
        self.alt = Some(saved);
        self.modes.alt_screen = true;
        self.cursor = Cursor::default();
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.pending_wrap = false;
        self.last_printed = None;
        self.kitty.clear();
        self.cleared = self.cleared.wrapping_add(1);
    }

    fn leave_alt(&mut self) {
        let Some(state) = self.alt.take() else { return };
        self.grid = state.grid;
        self.scrollback = state.scrollback;
        self.cursor = state.cursor;
        self.saved = state.saved;
        self.pen = state.pen;
        self.scroll_top = state.scroll_top;
        self.scroll_bottom = state.scroll_bottom;
        self.tabs = state.tabs;
        self.modes.alt_screen = false;
        self.pending_wrap = false;
        self.last_printed = None;
        self.kitty.clear();
        self.cleared = self.cleared.wrapping_add(1);
    }

    /// DECSTR (CSI ! p): soft reset.
    pub(crate) fn soft_reset(&mut self) {
        self.modes.cursor_visible = true;
        self.modes.app_cursor = false;
        self.modes.origin = false;
        self.modes.auto_wrap = true;
        self.modes.insert = false;
        self.modes.bracketed_paste = false;
        self.modes.mouse = MouseMode::None;
        self.modes.mouse_sgr = false;
        self.modes.mouse_utf8 = false;
        self.modes.focus_events = false;
        self.modes.kitty_keyboard = 0;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.pen = Pen::default();
        self.saved = SavedCursor { cursor: Cursor::default(), pen: Pen::default(), pending_wrap: false, origin: false };
        self.tabs = default_tabs(self.cols);
        self.pending_wrap = false;
        self.touch();
    }

    /// RIS (ESC c): full reset, including scrollback and alternate screen.
    pub(crate) fn hard_reset(&mut self) {
        self.alt = None;
        self.grid = vec![vec![Cell::blank(); self.cols]; self.rows];
        self.scrollback.clear();
        self.cursor = Cursor::default();
        self.pen = Pen::default();
        self.modes = Modes::default();
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.tabs = default_tabs(self.cols);
        self.pending_wrap = false;
        self.last_printed = None;
        self.kitty.clear();
        self.links.clear();
        self.link_ids.clear();
        self.title = None;
        self.cleared = self.cleared.wrapping_add(1);
        self.touch();
    }

    // ---- OSC ----

    pub(crate) fn osc(&mut self, params: &[&[u8]]) {
        let Some(kind) = params.first().and_then(|p| std::str::from_utf8(p).ok()) else {
            return;
        };
        let text = |idx: usize| -> Option<String> {
            params.get(idx).map(|p| String::from_utf8_lossy(p).into_owned())
        };
        match kind {
            "0" | "2" => {
                if let Some(t) = text(1) {
                    self.title = Some(t.clone());
                    self.events.push(TermEvent::Title(t));
                }
            }
            "1" => {}
            "8" => {
                // OSC 8 ; params ; URI  — empty URI clears the active link.
                let uri = text(2).unwrap_or_default();
                if uri.is_empty() {
                    self.pen.link = None;
                } else {
                    let id = match self.link_ids.get(&uri) {
                        Some(id) => *id,
                        None => {
                            let id = self.links.len() as u16;
                            self.links.push(uri.clone());
                            self.link_ids.insert(uri, id);
                            id
                        }
                    };
                    self.pen.link = Some(id);
                }
            }
            "52" => {
                // OSC 52 ; selection ; base64 data — copy to clipboard event.
                if let Some(data) = params.get(2) {
                    if let Ok(decoded) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data) {
                        if let Ok(s) = String::from_utf8(decoded) {
                            self.events.push(TermEvent::ClipboardStore(s));
                        }
                    }
                }
            }
            "133" => {
                let kind = text(1).and_then(|s| s.chars().next()).unwrap_or('?');
                let exit_code = params
                    .iter()
                    .skip(2)
                    .filter_map(|p| std::str::from_utf8(p).ok())
                    .find_map(|s| s.strip_prefix("exit=").and_then(|v| v.parse::<i32>().ok()));
                let line = self.scrollback.len() + self.cursor.row;
                let col = self.cursor.col;
                self.events.push(TermEvent::PromptMark { kind, line, col, exit_code });
            }
            "7" => {
                if let Some(uri) = text(1) {
                    self.events.push(TermEvent::WorkingDirectory(uri));
                }
            }
            _ => {}
        }
    }

    /// Kitty keyboard protocol stack commands (`CSI > flags u`,
    /// `CSI < n u`, `CSI = flags u`, `CSI ? u`).
    pub(crate) fn kitty_keyboard_csi(&mut self, inter: u8, p: &[Vec<u16>]) {
        match inter {
            b'>' => {
                self.kitty_stack.push(self.modes.kitty_keyboard);
                self.modes.kitty_keyboard = p.first().and_then(|g| g.first()).copied().unwrap_or(0) as u8;
            }
            b'<' => {
                let n = p.first().and_then(|g| g.first()).copied().filter(|v| *v > 0).unwrap_or(1);
                for _ in 0..n {
                    if let Some(v) = self.kitty_stack.pop() {
                        self.modes.kitty_keyboard = v;
                    }
                }
            }
            b'=' => {
                self.modes.kitty_keyboard = p.first().and_then(|g| g.first()).copied().unwrap_or(0) as u8;
            }
            b'?' => {
                let reply = format!("\x1b[?{}u", self.modes.kitty_keyboard);
                self.responses.extend_from_slice(reply.as_bytes());
            }
            _ => {}
        }
        self.touch();
    }

    // ---- resize ----

    /// Resize the visible grid, preserving the overlapping top-left region.
    /// Lines pushed out of the bottom are dropped; newly exposed area is blank.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(2);
        let rows = rows.max(2);
        if cols == self.cols && rows == self.rows {
            return;
        }
        let mut grid = vec![vec![Cell::blank(); cols]; rows];
        for (r, line) in self.grid.iter().take(rows).enumerate() {
            for (c, cell) in line.iter().take(cols).enumerate() {
                grid[r][c] = cell.clone();
            }
        }
        self.grid = grid;
        self.cols = cols;
        self.rows = rows;
        self.cursor.row = self.cursor.row.min(rows - 1);
        self.cursor.col = self.cursor.col.min(cols - 1);
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.pending_wrap = false;
        self.last_printed = None;
        self.tabs = default_tabs(cols);
        self.fix_wide_cells();
        if let Some(alt) = &mut self.alt {
            // Keep the parked primary buffer at the new size too.
            alt.grid.resize_with(rows, || vec![Cell::blank(); cols]);
            for line in &mut alt.grid {
                line.resize(cols, Cell::blank());
            }
            alt.cursor.row = alt.cursor.row.min(rows - 1);
            alt.cursor.col = alt.cursor.col.min(cols - 1);
        }
        self.cleared = self.cleared.wrapping_add(1);
        self.touch();
    }

    /// Repair wide-glyph pairs that a resize may have split.
    fn fix_wide_cells(&mut self) {
        for row in &mut self.grid {
            for col in 0..row.len() {
                if row[col].symbol.is_continuation() {
                    if col == 0 || (!row[col - 1].symbol.is_continuation() && UnicodeWidthChar::width(row[col - 1].symbol.text().chars().next().unwrap_or(' ')).unwrap_or(1) != 2) {
                        row[col].symbol = Symbol::Char(' ');
                    }
                } else if UnicodeWidthChar::width(row[col].symbol.text().chars().next().unwrap_or(' ')).unwrap_or(1) == 2 {
                    if col + 1 >= row.len() || !row[col + 1].symbol.is_continuation() {
                        row[col].symbol = Symbol::Char(' ');
                    }
                }
            }
        }
    }

    /// Scrollback limit (0 disables scrollback).
    pub fn set_scrollback_limit(&mut self, limit: usize) {
        self.scrollback_limit = limit;
        while self.scrollback.len() > limit {
            self.scrollback.pop_front();
        }
    }

}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|c| c > 0 && c % 8 == 0).collect()
}

/// Parse SGR 38/48 extended colour starting at `params[i]`. Returns the colour
/// and how many extra parameter groups were consumed.
fn parse_extended_color(params: &[Vec<u16>], i: usize) -> Option<(Color, usize)> {
    let group = &params[i];
    // Colon form: 38:5:n or 38:2:cs:r:g:b (colons arrive as sub-parameters).
    if group.len() > 1 {
        match group[1] {
            5 => return group.get(2).map(|n| (Color::Indexed(*n as u8), 0)),
            2 => {
                if group.len() >= 6 {
                    return Some((Color::Rgb(group[3] as u8, group[4] as u8, group[5] as u8), 0));
                }
                if group.len() >= 5 {
                    return Some((Color::Rgb(group[2] as u8, group[3] as u8, group[4] as u8), 0));
                }
            }
            _ => {}
        }
        return None;
    }
    // Semicolon form: 38 ; 5 ; n or 38 ; 2 ; r ; g ; b
    let mode = params.get(i + 1)?.first().copied()?;
    match mode {
        5 => {
            let n = params.get(i + 2)?.first().copied()?;
            Some((Color::Indexed(n as u8), 2))
        }
        2 => {
            let r = params.get(i + 2)?.first().copied()?;
            let g = params.get(i + 3)?.first().copied()?;
            let b = params.get(i + 4)?.first().copied()?;
            Some((Color::Rgb(r as u8, g as u8, b as u8), 4))
        }
        _ => None,
    }
}

#[allow(dead_code)]
fn _unused(c: &Cell) -> bool {
    c.is_blank()
}
