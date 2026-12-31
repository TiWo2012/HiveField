//! Reusable editable text buffer for forms, prompts and config editors.
//!
//! The native UI draws its own widgets, so richer typing behavior lives here
//! as pure, testable state: a char-boundary-safe cursor, selection range,
//! word/line navigation, multi-line editing and clipboard-friendly insertion.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextInput {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    multiline: bool,
}

impl TextInput {
    pub fn new(multiline: bool) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: None,
            multiline,
        }
    }

    pub fn with_text(text: &str, multiline: bool) -> Self {
        let mut input = Self::new(multiline);
        input.set_text(text);
        input
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    #[allow(dead_code)]
    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set_text(&mut self, text: &str) {
        self.text = sanitize(text, self.multiline);
        self.cursor = self.text.len();
        self.anchor = None;
    }

    /// Replace the contents from an external editor/accessibility setter.
    pub fn replace_text(&mut self, text: &str) {
        self.set_text(text);
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
    }

    /// Normalized `(start, end)` selection if a non-empty range is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some(if anchor < self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        })
    }

    #[allow(dead_code)]
    pub fn selected_text(&self) -> &str {
        match self.selection() {
            Some((start, end)) => &self.text[start..end],
            None => "",
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    pub fn insert(&mut self, input: &str) {
        let insert = sanitize(input, self.multiline);
        self.delete_selection();
        let at = self.cursor.min(self.text.len());
        self.text.insert_str(at, &insert);
        self.cursor = at + insert.len();
        self.anchor = None;
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let prev = prev_boundary(&self.text, self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        self.anchor = None;
    }

    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        self.anchor = None;
    }

    /// Delete the word before the cursor (Ctrl+Backspace / Ctrl+W).
    pub fn delete_word_back(&mut self) {
        if self.delete_selection() {
            return;
        }
        let start = word_left(&self.text, self.cursor);
        if start < self.cursor {
            self.text.replace_range(start..self.cursor, "");
            self.cursor = start;
        }
        self.anchor = None;
    }

    /// Delete the word after the cursor (Ctrl+Delete / Alt+D).
    pub fn delete_word_forward(&mut self) {
        if self.delete_selection() {
            return;
        }
        let end = word_right(&self.text, self.cursor);
        if end > self.cursor {
            self.text.replace_range(self.cursor..end, "");
        }
        self.anchor = None;
    }

    /// Delete from the cursor to the start of the current line (Ctrl+U).
    pub fn delete_to_line_start(&mut self) {
        if self.delete_selection() {
            return;
        }
        let start = line_start(&self.text, self.cursor);
        if start < self.cursor {
            self.text.replace_range(start..self.cursor, "");
            self.cursor = start;
        }
        self.anchor = None;
    }

    /// Delete from the cursor to the end of the current line (Ctrl+K).
    pub fn delete_to_line_end(&mut self) {
        if self.delete_selection() {
            return;
        }
        let end = line_end(&self.text, self.cursor);
        if end > self.cursor {
            self.text.replace_range(self.cursor..end, "");
        }
        self.anchor = None;
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend {
            if let Some((start, _)) = self.selection() {
                self.cursor = start;
                self.anchor = None;
                return;
            }
        }
        let next = prev_boundary(&self.text, self.cursor);
        self.move_cursor_to(next, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend {
            if let Some((_, end)) = self.selection() {
                self.cursor = end;
                self.anchor = None;
                return;
            }
        }
        let next = next_boundary(&self.text, self.cursor);
        self.move_cursor_to(next, extend);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        let next = word_left(&self.text, self.cursor);
        if !extend {
            self.anchor = None;
        }
        self.move_cursor_to(next, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let next = word_right(&self.text, self.cursor);
        if !extend {
            self.anchor = None;
        }
        self.move_cursor_to(next, extend);
    }

    pub fn move_home(&mut self, extend: bool) {
        let next = line_start(&self.text, self.cursor);
        if !extend {
            self.anchor = None;
        }
        self.move_cursor_to(next, extend);
    }

    pub fn move_end(&mut self, extend: bool) {
        let next = line_end(&self.text, self.cursor);
        if !extend {
            self.anchor = None;
        }
        self.move_cursor_to(next, extend);
    }

    /// Move up/down by visual line in multi-line fields. Returns `false` when
    /// already on the first/last line so callers can move between form fields.
    pub fn move_vertical(&mut self, delta: i32, extend: bool) -> bool {
        if !self.multiline {
            return false;
        }
        let start = line_start(&self.text, self.cursor);
        let col = self.text[start..self.cursor].chars().count();
        let target_start = if delta < 0 {
            if start == 0 {
                return false;
            }
            let prev_line_end = start - 1;
            line_start(&self.text, prev_line_end)
        } else {
            let end = line_end(&self.text, self.cursor);
            if end >= self.text.len() {
                return false;
            }
            end + 1
        };
        let target_end = line_end(&self.text, target_start);
        let mut target = target_start;
        for (i, (idx, _)) in self.text[target_start..target_end]
            .char_indices()
            .enumerate()
        {
            if i == col {
                break;
            }
            target = target_start
                + idx
                + self.text[target_start + idx..]
                    .chars()
                    .next()
                    .map(|c| c.len_utf8())
                    .unwrap_or(0);
        }
        if col == 0 {
            target = target_start;
        }
        if !extend {
            self.anchor = None;
        }
        self.move_cursor_to(target, extend);
        true
    }

    fn move_cursor_to(&mut self, next: usize, extend: bool) {
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = next;
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else {
            self.cursor = next;
            self.anchor = None;
        }
    }

    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection() else {
            return false;
        };
        self.text.replace_range(start..end, "");
        self.cursor = start;
        self.anchor = None;
        true
    }

    /// Current zero-based `(line, column_chars)` of the cursor.
    pub fn cursor_line_col(&self) -> (usize, usize) {
        let start = line_start(&self.text, self.cursor);
        let line = self.text[..start].bytes().filter(|b| *b == b'\n').count();
        let col = self.text[start..self.cursor].chars().count();
        (line, col)
    }

    pub fn line_count(&self) -> usize {
        self.text.bytes().filter(|b| *b == b'\n').count() + 1
    }

    /// Lines to render along with the cursor's line/column.
    pub fn lines(&self) -> Vec<&str> {
        self.text.split('\n').collect()
    }
}

fn sanitize(text: &str, multiline: bool) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    if multiline {
        normalized
    } else {
        normalized
            .chars()
            .map(|c| if c == '\n' { ' ' } else { c })
            .collect()
    }
}

fn prev_boundary(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_boundary(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    if i >= text.len() {
        return text.len();
    }
    i += 1;
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn line_start(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    text[..index].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    text[index..]
        .find('\n')
        .map(|i| index + i)
        .unwrap_or(text.len())
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_left(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    while i > 0 {
        let prev = prev_boundary(text, i);
        let c = text[prev..i].chars().next().unwrap_or(' ');
        if !c.is_whitespace() {
            break;
        }
        i = prev;
    }
    while i > 0 {
        let prev = prev_boundary(text, i);
        let c = text[prev..i].chars().next().unwrap_or(' ');
        if is_word_char(c) || !c.is_whitespace() {
            if c.is_whitespace() {
                break;
            }
            i = prev;
        } else {
            break;
        }
    }
    i
}

fn word_right(text: &str, index: usize) -> usize {
    let mut i = index.min(text.len());
    while i < text.len() {
        let next = next_boundary(text, i);
        let c = text[i..next].chars().next().unwrap_or(' ');
        if !c.is_whitespace() {
            break;
        }
        i = next;
    }
    while i < text.len() {
        let next = next_boundary(text, i);
        let c = text[i..next].chars().next().unwrap_or(' ');
        if c.is_whitespace() {
            break;
        }
        i = next;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_backspace_delete_and_unicode_boundaries() {
        let mut t = TextInput::new(false);
        t.insert("héllo");
        assert_eq!(t.text(), "héllo");
        assert_eq!(t.cursor(), "héllo".len());
        t.move_left(false);
        t.move_left(false);
        // Cursor is before the second 'l' (byte index after é and first l).
        let before = t.cursor();
        t.backspace();
        assert_eq!(t.text(), "hélo");
        assert_eq!(t.cursor(), before - 'l'.len_utf8());
        t.delete();
        assert_eq!(t.text(), "héo");
        t.move_home(false);
        t.delete();
        assert_eq!(t.text(), "éo");
        // Single-line input turns newlines from pastes into spaces.
        t.insert("a\nb\r\nc");
        assert_eq!(t.text(), "a b céo");
    }

    #[test]
    fn selection_replacement_and_cursor_moves() {
        let mut t = TextInput::with_text("hello world", false);
        t.select_all();
        assert_eq!(t.selection(), Some((0, 11)));
        assert_eq!(t.selected_text(), "hello world");
        t.insert("hi");
        assert_eq!(t.text(), "hi");
        assert_eq!(t.selection(), None);
        t.move_left(false);
        t.move_left(true);
        t.move_left(true);
        assert_eq!(t.selection(), Some((0, 1)));
        t.backspace();
        assert_eq!(t.text(), "i");
        // Shift+Home extends, plain End clears selection.
        t.move_right(false);
        t.move_home(true);
        assert_eq!(t.selection(), Some((0, 1)));
        t.move_end(false);
        assert_eq!(t.selection(), None);
        assert_eq!(t.cursor(), 1);
        // Collapsing a selection with left/right goes to the edge.
        t.set_text("abcdef");
        t.select_all();
        t.move_left(false);
        assert_eq!(t.cursor(), 0);
        t.select_all();
        t.move_right(false);
        assert_eq!(t.cursor(), 6);
    }

    #[test]
    fn word_and_line_editing_shortcuts() {
        let mut t = TextInput::with_text("one two-three four", false);
        t.move_word_left(false);
        assert_eq!(&t.text()[t.cursor()..], "four");
        t.move_word_left(false);
        assert_eq!(&t.text()[t.cursor()..], "two-three four");
        t.move_word_right(false);
        assert_eq!(&t.text()[t.cursor()..], " four");
        t.delete_word_back();
        assert_eq!(t.text(), "one  four");
        t.move_end(false);
        t.delete_word_back();
        assert_eq!(t.text(), "one  ");
        t.delete_word_forward();
        assert_eq!(t.text(), "one  ");
        let mut line = TextInput::with_text("prefix keep tail", false);
        for _ in 0..4 {
            line.move_left(false);
        }
        // Cursor sits before "tail".
        assert_eq!(&line.text()[line.cursor()..], "tail");
        line.delete_to_line_start();
        assert_eq!(line.text(), "tail");
        line.delete_to_line_end();
        assert_eq!(line.text(), "");
        let mut u = TextInput::with_text("abc def", false);
        u.move_home(false);
        u.move_right(false);
        u.delete_to_line_start();
        assert_eq!(u.text(), "bc def");
    }

    #[test]
    fn multiline_insert_vertical_navigation_and_line_helpers() {
        let mut t = TextInput::with_text("ab\ncdef\ng", true);
        assert_eq!(t.line_count(), 3);
        assert_eq!(t.cursor_line_col(), (2, 1));
        // Move up to line 2 preserving column 1 (clamped to line length).
        assert!(t.move_vertical(-1, false));
        assert_eq!(t.cursor_line_col(), (1, 1));
        assert!(t.move_vertical(-1, false));
        assert_eq!(t.cursor_line_col(), (0, 1));
        assert!(!t.move_vertical(-1, false));
        assert!(t.move_vertical(1, false));
        assert_eq!(t.cursor_line_col(), (1, 1));
        t.move_end(false);
        assert_eq!(t.cursor(), "ab\ncdef".len());
        t.insert("\nnew line");
        assert_eq!(t.text(), "ab\ncdef\nnew line\ng");
        // Single-line sanitizes newlines; multiline preserves them.
        let mut single = TextInput::new(false);
        single.insert("a\nb");
        assert_eq!(single.text(), "a b");
        assert_eq!(t.lines().len(), 4);
    }
}
