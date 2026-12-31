//! Regex search over the terminal buffer (scrollback + visible grid).

use regex::{Regex, RegexBuilder};

use crate::term::Term;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Absolute buffer line.
    pub line: usize,
    /// Column range, `end` exclusive.
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub struct Search {
    regex: Regex,
    pub matches: Vec<Match>,
    pub current: Option<usize>,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("invalid regular expression: {0}")]
    Regex(#[from] regex::Error),
}

impl Search {
    pub fn new(
        pattern: &str,
        case_sensitive: bool,
        use_regex: bool,
        whole_word: bool,
    ) -> Result<Self, SearchError> {
        let source = if use_regex {
            pattern.to_string()
        } else {
            regex::escape(pattern)
        };
        // Match whole words by requiring word boundaries on both ends of the
        // (escaped or regex) pattern. Grouping keeps alternations contained.
        let source = if whole_word && !source.is_empty() {
            format!(r"\b(?:{source})\b")
        } else {
            source
        };
        let regex = RegexBuilder::new(&source)
            .case_insensitive(!case_sensitive)
            .size_limit(16 * 1024 * 1024)
            .build()?;
        Ok(Self {
            regex,
            matches: Vec::new(),
            current: None,
        })
    }

    /// Re-run the search over the full buffer, returning the match count.
    /// The cursor position is kept if it still exists, otherwise the search
    /// wraps to the nearest match at/after `preferred_line`.
    pub fn run(&mut self, term: &Term, preferred_line: usize) -> usize {
        self.matches.clear();
        let total = term.absolute_line_count();
        for line in 0..total {
            let Some(cells) = term.absolute_line(line) else {
                continue;
            };
            let mut text = String::with_capacity(cells.len());
            // Map from byte index to column index for non-continuation cells.
            let mut col_of_byte: Vec<(usize, usize)> = Vec::with_capacity(cells.len());
            for (col, cell) in cells.iter().enumerate() {
                if cell.symbol.is_continuation() {
                    continue;
                }
                let s = cell.symbol.text();
                let start_byte = text.len();
                text.push_str(&s);
                col_of_byte.push((start_byte, col));
            }
            if text.is_empty() {
                continue;
            }
            for m in self.regex.find_iter(&text) {
                if m.start() == m.end() {
                    continue;
                }
                let start_col = col_for_byte(&col_of_byte, m.start(), cells.len());
                let end_col =
                    col_for_byte(&col_of_byte, m.end().saturating_sub(1), cells.len()) + 1;
                let end_col = end_col.min(cells.len());
                self.matches.push(Match {
                    line,
                    start: start_col,
                    end: end_col,
                });
            }
        }
        self.current = if self.matches.is_empty() {
            None
        } else {
            let idx = self
                .matches
                .iter()
                .position(|m| m.line >= preferred_line)
                .unwrap_or(0);
            Some(idx)
        };
        self.matches.len()
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<&Match> {
        let len = self.matches.len();
        if len == 0 {
            return None;
        }
        let next = match self.current {
            Some(i) => (i + 1) % len,
            None => 0,
        };
        self.current = Some(next);
        self.matches.get(next)
    }

    #[allow(clippy::should_implement_trait)]
    pub fn prev(&mut self) -> Option<&Match> {
        let len = self.matches.len();
        if len == 0 {
            return None;
        }
        let prev = match self.current {
            Some(i) => (i + len - 1) % len,
            None => len - 1,
        };
        self.current = Some(prev);
        self.matches.get(prev)
    }

    pub fn current(&self) -> Option<&Match> {
        self.current.and_then(|i| self.matches.get(i))
    }

    /// 1-based index of the current match for a "n/m" counter.
    pub fn position(&self) -> (usize, usize) {
        (self.current.map(|i| i + 1).unwrap_or(0), self.matches.len())
    }

    pub fn clear(&mut self) {
        self.matches.clear();
        self.current = None;
    }
}

fn col_for_byte(map: &[(usize, usize)], byte: usize, fallback_len: usize) -> usize {
    match map.binary_search_by_key(&byte, |(b, _)| *b) {
        Ok(i) => map[i].1,
        Err(0) => 0,
        Err(i) => map[i - 1].1,
    }
    .min(fallback_len.saturating_sub(1))
}
