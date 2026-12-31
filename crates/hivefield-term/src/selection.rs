//! Text selection over the scrollback + grid.

use unicode_width::UnicodeWidthChar;

use crate::term::Term;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionMode {
    #[default]
    Simple,
    Word,
    Line,
    Block,
}

/// A selection in absolute buffer coordinates: `line` counts from the first
/// scrollback line (0) through the live grid (the cursor rendering swaps to
/// the viewport by adding `scrollback_len() - scroll_offset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (usize, usize),
    pub focus: (usize, usize),
    pub mode: SelectionMode,
}

/// Half-open column range on one line.
pub type Span = (usize, usize);

impl Selection {
    pub fn new(line: usize, col: usize, mode: SelectionMode) -> Self {
        Self {
            anchor: (line, col),
            focus: (line, col),
            mode,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus && self.mode != SelectionMode::Line
    }

    pub fn normalized(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// Columns selected on `line`, or `None` when the line isn't selected.
    pub fn span_on(&self, line: usize, line_len: usize) -> Option<Span> {
        let (start, end) = self.normalized();
        let last_col = line_len.saturating_sub(1);
        match self.mode {
            SelectionMode::Block => {
                if line < start.0 || line > end.0 {
                    return None;
                }
                let c0 = start.1.min(last_col);
                let c1 = (end.1 + 1).min(line_len);
                (c0 < c1).then_some((c0, c1))
            }
            _ => {
                if line < start.0 || line > end.0 {
                    return None;
                }
                if start.0 == end.0 {
                    let c0 = start.1.min(last_col);
                    let c1 = (end.1 + 1).min(line_len);
                    return (c0 < c1).then_some((c0, c1));
                }
                if line == start.0 {
                    return Some((start.1.min(last_col), line_len));
                }
                if line == end.0 {
                    return Some((0, (end.1 + 1).min(line_len)));
                }
                Some((0, line_len))
            }
        }
    }

    /// Selected text with trailing blanks trimmed from each line (simple,
    /// word and line modes); block mode keeps column alignment.
    pub fn text(&self, term: &Term) -> String {
        let (start, end) = self.normalized();
        let mut out = String::new();
        let first = start.0;
        let last = end.0.min(term.absolute_line_count().saturating_sub(1));
        for line in first..=last {
            let Some(cells) = term.absolute_line(line) else {
                continue;
            };
            let Some((c0, c1)) = self.span_on(line, cells.len()) else {
                continue;
            };
            let mut text = String::new();
            for cell in &cells[c0..c1] {
                if cell.symbol.is_continuation() {
                    continue;
                }
                text.push_str(&cell.symbol.text());
            }
            if self.mode != SelectionMode::Block {
                while text.ends_with(' ') {
                    text.pop();
                }
            }
            if line > first {
                out.push('\n');
            }
            out.push_str(&text);
        }
        out
    }

    /// Word selection around (line, col): expands to the maximal run of
    /// non-whitespace characters (or a run of whitespace if clicked there).
    pub fn word_at(term: &Term, line: usize, col: usize) -> Option<Selection> {
        let cells = term.absolute_line(line)?;
        let is_space = |c: usize| -> bool {
            cells
                .get(c)
                .map(|cell| cell.symbol.is_continuation() || cell.symbol.text().starts_with(' '))
                .unwrap_or(true)
        };
        let col = col.min(cells.len().saturating_sub(1));
        let space = is_space(col);
        let mut start = col;
        while start > 0 && is_space(start - 1) == space {
            start -= 1;
        }
        let mut end = col;
        while end + 1 < cells.len() && is_space(end + 1) == space {
            end += 1;
        }
        Some(Selection {
            anchor: (line, start),
            focus: (line, end),
            mode: SelectionMode::Word,
        })
    }

    /// Whole-line selection at (line, col).
    pub fn line_at(line: usize, col: usize) -> Selection {
        Selection {
            anchor: (line, col),
            focus: (line, usize::MAX / 2),
            mode: SelectionMode::Line,
        }
    }

    /// Extend the selection to a new focus point (drag).
    pub fn extend_to(&mut self, line: usize, col: usize) {
        if self.mode == SelectionMode::Word {
            // Word selections are re-expanded around the new focus line.
            self.mode = SelectionMode::Simple;
        }
        self.focus = (line, col);
    }
}

/// A word/character boundary helper used by double-click hit testing.
pub fn char_width_at(cells: &[crate::cell::Cell], col: usize) -> usize {
    cells
        .get(col)
        .and_then(|c| c.symbol.text().chars().next())
        .and_then(UnicodeWidthChar::width)
        .unwrap_or(1)
        .max(1)
}
