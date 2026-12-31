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
        Self {
            fg: Color::Default,
            bg: Color::Default,
            attrs: Attrs::default(),
            link: None,
        }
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
    PromptMark {
        kind: char,
        line: usize,
        col: usize,
        exit_code: Option<i32>,
    },
    WorkingDirectory(String),
}

/// One terminal row: its cells plus whether the row soft-wraps into the next
/// row (`wrapped = true`) or ends with a hard line break / screen edge
/// (`wrapped = false`). Reflow uses this to reconstruct logical lines.
///
/// Edge cases: trailing blank cells are trimmed when joining logical lines
/// (except on soft-wrapped rows that fill the grid width, where trailing
/// spaces may be real content; a wide glyph that wrapped early still trims the
/// unused last cell). Explicit erase/insert/delete edits clear `wrapped` on
/// the affected rows, and resize/scroll preserve the flag with the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub cells: Vec<Cell>,
    pub wrapped: bool,
}

impl Row {
    fn blank(cols: usize) -> Self {
        Self {
            cells: vec![Cell::blank(); cols],
            wrapped: false,
        }
    }
}

struct AltState {
    grid: Vec<Row>,
    scrollback: VecDeque<Row>,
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
    pub(crate) grid: Vec<Row>,
    pub(crate) scrollback: VecDeque<Row>,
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
            grid: vec![Row::blank(cols); rows],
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
        term.saved = SavedCursor {
            cursor: term.cursor,
            pen: term.pen,
            pending_wrap: false,
            origin: false,
        };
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
        &self.grid[row].cells
    }
    pub fn scrollback_line(&self, index: usize) -> Option<&[Cell]> {
        self.scrollback.get(index).map(|v| v.cells.as_slice())
    }

    /// A viewport line: `scroll_offset` lines scrolled up from the live grid
    /// (0 = bottom). Row 0 is the topmost visible row.
    pub fn viewport_line(&self, row: usize, scroll_offset: usize) -> &[Cell] {
        let offset = scroll_offset.min(self.scrollback.len());
        let total = self.scrollback.len() + self.rows;
        let start = total.saturating_sub(self.rows + offset);
        let index = start + row;
        if index < self.scrollback.len() {
            &self.scrollback[index].cells
        } else {
            &self.grid[index - self.scrollback.len()].cells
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
            self.scrollback.get(index).map(|v| v.cells.as_slice())
        } else {
            self.grid
                .get(index - self.scrollback.len())
                .map(|v| v.cells.as_slice())
        }
    }

    /// Plain-text transcript of the current buffer: every scrollback line
    /// followed by the live grid, one line per row, with trailing spaces
    /// removed from each line and trailing blank viewport rows omitted.
    /// Styling/escape sequences are already parsed away into cells.
    pub fn transcript(&self) -> String {
        let mut lines: Vec<String> = Vec::with_capacity(self.absolute_line_count());
        for index in 0..self.absolute_line_count() {
            let Some(cells) = self.absolute_line(index) else {
                continue;
            };
            let mut line = String::with_capacity(cells.len());
            for cell in cells {
                match &cell.symbol {
                    Symbol::Empty => {}
                    Symbol::Char(c) => line.push(*c),
                    Symbol::Text(text) => line.push_str(text),
                }
            }
            while line.ends_with(' ') {
                line.pop();
            }
            lines.push(line);
        }
        while lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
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
        if bytes.is_empty() {
            return;
        }
        // Fast path: no APC introducer (`ESC _`) and no held-back ESC. Feed
        // the parser zero-copy instead of scanning/copying every byte into a
        // temporary plain buffer. This is the path virtually all PTY output
        // takes (including normal CSI colour/cursor sequences).
        if !self.collecting_apc && !self.apc_pending_esc && !needs_apc_scan(bytes) {
            let mut parser = std::mem::replace(&mut self.parser, vte::Parser::new());
            parser.advance(self, bytes);
            self.parser = parser;
            self.touch();
            return;
        }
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

    fn blank_row(&self) -> Row {
        Row::blank(self.cols)
    }

    fn erased_cell(&self) -> Cell {
        Cell::erased(self.pen.bg, Attrs::default())
    }

    /// Write one printable character at the cursor.
    pub(crate) fn print(&mut self, c: char) {
        // Common fast path: printable ASCII is always single-width.
        if c.is_ascii() {
            if c.is_ascii_control() {
                return;
            }
            if self.pending_wrap {
                if self.modes.auto_wrap {
                    self.grid[self.cursor.row].wrapped = true;
                    self.cursor.col = 0;
                    self.line_feed();
                }
                self.pending_wrap = false;
            }
            self.put_cell(c, 1);
            return;
        }
        let width = UnicodeWidthChar::width(c).unwrap_or(0);
        if c.is_control() {
            return;
        }
        if width == 0 {
            // Combining mark: attach to the last printed cell (or the cell to
            // the left of the cursor) so clusters stay together.
            let target = self.last_printed.or_else(|| {
                let col = if self.pending_wrap {
                    self.cursor.col
                } else {
                    self.cursor.col.checked_sub(1)?
                };
                Some((self.cursor.row, col))
            });
            if let Some((row, col)) = target {
                if let Some(cell) = self.grid.get_mut(row).and_then(|r| r.cells.get_mut(col)) {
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
                    // The current row soft-wraps into the next one.
                    self.grid[self.cursor.row].wrapped = true;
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
                self.grid[self.cursor.row].wrapped = true;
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
                line.cells.insert(col, Cell::blank());
                line.cells.pop();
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
        self.grid[row].cells[col] = cell;
        if width == 2 && col + 1 < self.cols {
            self.grid[row].cells[col + 1] = Cell {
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
            let ch = match &self.grid[row].cells[col].symbol {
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
            0x0A..=0x0C => {
                // An explicit line feed ends the current row as a hard break.
                if let Some(row) = self.grid.get_mut(self.cursor.row) {
                    row.wrapped = false;
                }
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

    fn push_scrollback(&mut self, line: Row) {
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
        let top = if self.cursor.row >= self.scroll_top {
            self.scroll_top
        } else {
            0
        };
        self.cursor.row = self.cursor.row.saturating_sub(n).max(top);
        self.pending_wrap = false;
        self.last_printed = None;
    }

    pub(crate) fn cursor_down(&mut self, n: usize) {
        let bottom = if self.cursor.row <= self.scroll_bottom {
            self.scroll_bottom
        } else {
            self.rows - 1
        };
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
                    self.grid[row].cells[c] = erased.clone();
                }
            }
            1 => {
                for c in 0..=col.min(self.cols - 1) {
                    self.grid[row].cells[c] = erased.clone();
                }
            }
            2 => {
                for c in 0..self.cols {
                    self.grid[row].cells[c] = erased.clone();
                }
            }
            _ => {}
        }
        // Editing a row can break a soft wrap; treat it as a hard-ended row.
        if mode <= 2 {
            self.grid[row].wrapped = false;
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
                    self.grid[row].cells[c] = erased.clone();
                }
                for r in row + 1..self.rows {
                    for c in 0..self.cols {
                        self.grid[r].cells[c] = erased.clone();
                    }
                }
                for r in row..self.rows {
                    self.grid[r].wrapped = false;
                }
            }
            1 => {
                for r in 0..row {
                    for c in 0..self.cols {
                        self.grid[r].cells[c] = erased.clone();
                    }
                    self.grid[r].wrapped = false;
                }
                for c in 0..=col.min(self.cols - 1) {
                    self.grid[row].cells[c] = erased.clone();
                }
                self.grid[row].wrapped = false;
            }
            2 | 3 => {
                for r in 0..self.rows {
                    for c in 0..self.cols {
                        self.grid[r].cells[c] = erased.clone();
                    }
                    self.grid[r].wrapped = false;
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
            self.grid[row].cells[c] = erased.clone();
        }
        self.grid[row].wrapped = false;
        self.touch();
    }

    pub(crate) fn insert_chars(&mut self, n: usize) {
        let n = n.max(1).min(self.cols - self.cursor.col);
        let row = self.cursor.row;
        let col = self.cursor.col;
        let blank = self.erased_cell();
        for _ in 0..n {
            self.grid[row].cells.insert(col, blank.clone());
            self.grid[row].cells.pop();
        }
        self.grid[row].wrapped = false;
        self.touch();
    }

    pub(crate) fn delete_chars(&mut self, n: usize) {
        let n = n.max(1).min(self.cols - self.cursor.col);
        let row = self.cursor.row;
        let col = self.cursor.col;
        for _ in 0..n {
            self.grid[row].cells.remove(col);
            self.grid[row].cells.push(Cell::blank());
        }
        self.grid[row].wrapped = false;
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
        if row > 0 {
            // A blank line inserted inside a wrapped logical line cuts it.
            self.grid[row - 1].wrapped = false;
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
        if row > 0 {
            self.grid[row - 1].wrapped = false;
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

    pub(crate) fn sgr(&mut self, params: &vte::Params) {
        // Stack-copy the group slices so the SGR hot path allocates nothing.
        let mut groups: [&[u16]; 32] = [&[]; 32];
        let mut len = 0;
        for group in params.iter() {
            if len == groups.len() {
                break;
            }
            groups[len] = group;
            len += 1;
        }
        let params = &groups[..len];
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

    pub(crate) fn set_mode(&mut self, params: &vte::Params, private: bool, set: bool) {
        for group in params.iter() {
            let p = group.first().copied().unwrap_or(0);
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
                1000 => {
                    self.modes.mouse = if set {
                        MouseMode::Click
                    } else {
                        MouseMode::None
                    }
                }
                1002 => {
                    self.modes.mouse = if set {
                        MouseMode::Drag
                    } else {
                        MouseMode::None
                    }
                }
                1003 => {
                    self.modes.mouse = if set {
                        MouseMode::Motion
                    } else {
                        MouseMode::None
                    }
                }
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
                    row.cells.fill(Cell::blank());
                    row.wrapped = false;
                }
                self.cursor = Cursor::default();
            }
            return;
        }
        let alt_grid = if clear {
            vec![Row::blank(self.cols); self.rows]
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
        self.saved = SavedCursor {
            cursor: Cursor::default(),
            pen: Pen::default(),
            pending_wrap: false,
            origin: false,
        };
        self.tabs = default_tabs(self.cols);
        self.pending_wrap = false;
        self.touch();
    }

    /// RIS (ESC c): full reset, including scrollback and alternate screen.
    pub(crate) fn hard_reset(&mut self) {
        self.alt = None;
        self.grid = vec![Row::blank(self.cols); self.rows];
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
            params
                .get(idx)
                .map(|p| String::from_utf8_lossy(p).into_owned())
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
                    if let Ok(decoded) =
                        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
                    {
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
                self.events.push(TermEvent::PromptMark {
                    kind,
                    line,
                    col,
                    exit_code,
                });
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
    pub(crate) fn kitty_keyboard_csi(&mut self, inter: u8, p: &vte::Params) {
        let first = || p.iter().next().and_then(|g| g.first()).copied();
        match inter {
            b'>' => {
                self.kitty_stack.push(self.modes.kitty_keyboard);
                self.modes.kitty_keyboard = first().unwrap_or(0) as u8;
            }
            b'<' => {
                let n = first().filter(|v| *v > 0).unwrap_or(1);
                for _ in 0..n {
                    if let Some(v) = self.kitty_stack.pop() {
                        self.modes.kitty_keyboard = v;
                    }
                }
            }
            b'=' => {
                self.modes.kitty_keyboard = first().unwrap_or(0) as u8;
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

    /// Resize the terminal.
    ///
    /// Changing the width reflows the primary screen (scrollback + grid):
    /// soft-wrapped rows are joined into logical lines, rewrapped to the new
    /// width preserving cells/styles/wide-glyph pairs, and the cursor keeps
    /// its logical line and offset. Height-only changes (and the alternate
    /// screen on any resize) keep the classic overlap behaviour: the
    /// top-left region is preserved and newly exposed area is blank.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(2);
        let rows = rows.max(2);
        let old_cols = self.cols;
        let old_rows = self.rows;
        if cols == old_cols && rows == old_rows {
            return;
        }
        if cols != old_cols {
            if let Some(alt) = &mut self.alt {
                // Currently on the alternate screen: it is not reflowed, but
                // the parked primary buffer behind it is.
                resize_grid_overlap(&mut self.grid, old_cols, cols, rows);
                fix_wide_rows(&mut self.grid);
                self.cursor.row = self.cursor.row.min(rows - 1);
                self.cursor.col = self.cursor.col.min(cols - 1);
                reflow_buffer(
                    &mut alt.grid,
                    &mut alt.scrollback,
                    &mut alt.cursor,
                    cols,
                    rows,
                    self.scrollback_limit,
                );
            } else {
                reflow_buffer(
                    &mut self.grid,
                    &mut self.scrollback,
                    &mut self.cursor,
                    cols,
                    rows,
                    self.scrollback_limit,
                );
            }
        } else {
            // Height-only resize keeps the overlap-preserving behaviour.
            resize_grid_overlap(&mut self.grid, old_cols, cols, rows);
            self.cursor.row = self.cursor.row.min(rows - 1);
            self.cursor.col = self.cursor.col.min(cols - 1);
            if let Some(alt) = &mut self.alt {
                resize_grid_overlap(&mut alt.grid, old_cols, cols, rows);
                alt.cursor.row = alt.cursor.row.min(rows - 1);
                alt.cursor.col = alt.cursor.col.min(cols - 1);
            }
            let _ = old_rows;
        }
        self.grid.truncate(rows);
        while self.grid.len() < rows {
            self.grid.push(Row::blank(cols));
        }
        self.cols = cols;
        self.rows = rows;
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.pending_wrap = false;
        self.last_printed = None;
        self.tabs = default_tabs(cols);
        self.cleared = self.cleared.wrapping_add(1);
        self.touch();
    }

    /// Scrollback limit (0 disables scrollback).
    pub fn set_scrollback_limit(&mut self, limit: usize) {
        self.scrollback_limit = limit;
        while self.scrollback.len() > limit {
            self.scrollback.pop_front();
        }
    }
}

/// Overlap-preserving resize used for height-only changes and the alternate
/// screen: keep the top-left region, blank the newly exposed area.
fn resize_grid_overlap(grid: &mut Vec<Row>, old_cols: usize, new_cols: usize, new_rows: usize) {
    if new_cols != old_cols {
        for row in grid.iter_mut() {
            row.cells.resize(new_cols, Cell::blank());
            // The old soft-wrap boundary is meaningless after hard truncation.
            row.wrapped = false;
        }
    }
    grid.truncate(new_rows);
    while grid.len() < new_rows {
        grid.push(Row::blank(new_cols));
    }
}

fn fix_wide_rows(rows: &mut [Row]) {
    for row in rows.iter_mut() {
        let cells = &mut row.cells;
        for col in 0..cells.len() {
            if cells[col].symbol.is_continuation() {
                let orphan = col == 0
                    || (!cells[col - 1].symbol.is_continuation()
                        && UnicodeWidthChar::width(
                            cells[col - 1].symbol.text().chars().next().unwrap_or(' '),
                        )
                        .unwrap_or(1)
                            != 2);
                if orphan {
                    cells[col].symbol = Symbol::Char(' ');
                }
            } else if UnicodeWidthChar::width(
                cells[col].symbol.text().chars().next().unwrap_or(' '),
            )
            .unwrap_or(1)
                == 2
                && (col + 1 >= cells.len() || !cells[col + 1].symbol.is_continuation())
            {
                cells[col].symbol = Symbol::Char(' ');
            }
        }
    }
}

fn trimmed_len(cells: &[Cell]) -> usize {
    cells
        .iter()
        .rposition(|c| !c.is_blank())
        .map(|i| i + 1)
        .unwrap_or(0)
}

fn padded_row(mut cells: Vec<Cell>, cols: usize, wrapped: bool) -> Row {
    cells.resize(cols, Cell::blank());
    Row { cells, wrapped }
}

/// Split one logical line (cell sequence with continuation cells for wide
/// glyphs) into rows of `cols` cells, never splitting a wide glyph.
fn rewrap_line(cells: &[Cell], cols: usize) -> Vec<Row> {
    if cells.is_empty() {
        return vec![Row::blank(cols)];
    }
    let mut rows = Vec::new();
    let mut cur: Vec<Cell> = Vec::with_capacity(cols);
    let mut i = 0;
    while i < cells.len() {
        let cell = &cells[i];
        let is_cont = cell.symbol.is_continuation();
        let width = if is_cont {
            1
        } else {
            UnicodeWidthChar::width(cell.symbol.text().chars().next().unwrap_or(' '))
                .unwrap_or(1)
                .clamp(1, 2)
        };
        if cur.len() + width > cols && !cur.is_empty() {
            rows.push(padded_row(std::mem::take(&mut cur), cols, true));
        }
        if is_cont {
            // Orphan continuation cell: repair to a space rather than keep it.
            let mut fixed = cell.clone();
            fixed.symbol = Symbol::Char(' ');
            cur.push(fixed);
            i += 1;
            continue;
        }
        if width == 2 && cols >= 2 {
            if cur.len() + 2 > cols && !cur.is_empty() {
                rows.push(padded_row(std::mem::take(&mut cur), cols, true));
            }
            cur.push(cell.clone());
            if cells
                .get(i + 1)
                .map(|c| c.symbol.is_continuation())
                .unwrap_or(false)
            {
                cur.push(cells[i + 1].clone());
                i += 2;
            } else {
                let mut cont = cell.clone();
                cont.symbol = Symbol::Empty;
                cur.push(cont);
                i += 1;
            }
        } else {
            cur.push(cell.clone());
            i += 1;
        }
    }
    if !cur.is_empty() {
        rows.push(padded_row(cur, cols, false));
    }
    if rows.is_empty() {
        rows.push(Row::blank(cols));
    }
    rows
}

/// Reflow a primary buffer (scrollback + grid) to `new_cols` x `new_rows`.
/// The last `new_rows` rows form the grid; older rows stay in scrollback,
/// bounded by `scrollback_limit`.
fn reflow_buffer(
    grid: &mut Vec<Row>,
    scrollback: &mut VecDeque<Row>,
    cursor: &mut Cursor,
    new_cols: usize,
    new_rows: usize,
    scrollback_limit: usize,
) {
    let old_sb = scrollback.len();
    let total_rows = old_sb + grid.len();
    if total_rows == 0 {
        *grid = vec![Row::blank(new_cols); new_rows];
        *cursor = Cursor::default();
        scrollback.clear();
        return;
    }
    let cursor_abs = (old_sb + cursor.row.min(grid.len().saturating_sub(1))).min(total_rows - 1);

    let mut lines: Vec<Vec<Cell>> = Vec::new();
    let mut row_map: Vec<(usize, usize)> = Vec::with_capacity(total_rows);
    {
        let rows_ref: Vec<&Row> = scrollback.iter().chain(grid.iter()).collect();
        let mut current: Vec<Cell> = Vec::new();
        for (i, row) in rows_ref.iter().enumerate() {
            let line_idx = lines.len();
            let start = current.len();
            row_map.push((line_idx, start));
            // A soft-wrapped row normally fills the full width, including any
            // trailing spaces that were printed. Trim only when the next row
            // starts with a wide glyph (which may have wrapped early, leaving
            // an unused last cell on this row), or when the row ends hard.
            let early_wide_wrap = row.wrapped
                && rows_ref
                    .get(i + 1)
                    .map(|next| {
                        next.cells
                            .first()
                            .map(|c| {
                                !c.symbol.is_continuation()
                                    && UnicodeWidthChar::width(
                                        c.symbol.text().chars().next().unwrap_or(' '),
                                    )
                                    .unwrap_or(1)
                                        == 2
                            })
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
            let len = if row.wrapped && !early_wide_wrap {
                row.cells.len()
            } else {
                trimmed_len(&row.cells)
            };
            current.extend_from_slice(&row.cells[..len]);
            if !row.wrapped {
                lines.push(std::mem::take(&mut current));
            }
        }
        let pending_last = row_map
            .last()
            .map(|(li, _)| *li == lines.len())
            .unwrap_or(false);
        if pending_last {
            lines.push(current);
        }
    }

    let mut new_rows_vec: Vec<Row> = Vec::new();
    let mut line_starts: Vec<usize> = Vec::with_capacity(lines.len());
    let mut line_segs: Vec<usize> = Vec::with_capacity(lines.len());
    for line in &lines {
        line_starts.push(new_rows_vec.len());
        let segs = rewrap_line(line, new_cols);
        line_segs.push(segs.len());
        new_rows_vec.extend(segs);
    }

    // Map cursor's logical line + offset back to its new row/column.
    let (cline, coff) = row_map[cursor_abs];
    let offset = coff + cursor.col;
    let start = line_starts[cline];
    let segs = line_segs[cline].max(1);
    let mut seg = offset / new_cols;
    let mut col = offset % new_cols;
    if seg >= segs {
        seg = segs - 1;
        col = offset.min(new_cols - 1);
    }
    let cursor_flat = start + seg;
    let new_cursor_col = col.min(new_cols - 1);

    let total_new = new_rows_vec.len();
    let mut sb_start = total_new.saturating_sub(new_rows);
    if cursor_flat < sb_start {
        // Keep the cursor on screen even when shrinking expanded its line.
        sb_start = cursor_flat;
    }
    let mut new_sb: Vec<Row> = new_rows_vec[..sb_start].to_vec();
    if new_sb.len() > scrollback_limit {
        let drop = new_sb.len() - scrollback_limit;
        new_sb.drain(..drop);
    }
    scrollback.clear();
    scrollback.extend(new_sb);
    let mut new_grid: Vec<Row> =
        new_rows_vec[sb_start..(sb_start + new_rows).min(total_new)].to_vec();
    while new_grid.len() < new_rows {
        new_grid.push(Row::blank(new_cols));
    }
    *grid = new_grid;
    let grid_row = cursor_flat.saturating_sub(sb_start).min(new_rows - 1);
    *cursor = Cursor {
        row: grid_row,
        col: new_cursor_col,
    };
}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|c| c > 0 && c % 8 == 0).collect()
}

/// Parse SGR 38/48 extended colour starting at `params[i]`. Returns the colour
/// and how many extra parameter groups were consumed.
fn parse_extended_color(params: &[&[u16]], i: usize) -> Option<(Color, usize)> {
    let group = params[i];
    // Colon form: 38:5:n or 38:2:cs:r:g:b (colons arrive as sub-parameters).
    if group.len() > 1 {
        match group[1] {
            5 => return group.get(2).map(|n| (Color::Indexed(*n as u8), 0)),
            2 => {
                if group.len() >= 6 {
                    return Some((
                        Color::Rgb(group[3] as u8, group[4] as u8, group[5] as u8),
                        0,
                    ));
                }
                if group.len() >= 5 {
                    return Some((
                        Color::Rgb(group[2] as u8, group[3] as u8, group[4] as u8),
                        0,
                    ));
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

fn needs_apc_scan(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i..].iter().position(|&b| b == 0x1b) {
            Some(rel) => {
                let pos = i + rel;
                if pos + 1 == bytes.len() || bytes[pos + 1] == b'_' {
                    return true;
                }
                i = pos + 1;
            }
            None => return false,
        }
    }
    false
}

#[allow(dead_code)]
fn _unused(c: &Cell) -> bool {
    c.is_blank()
}
