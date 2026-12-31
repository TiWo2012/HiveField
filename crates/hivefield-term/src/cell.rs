//! Cells, colours and text attributes for the terminal grid.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attrs {
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: Underline,
    pub blink: bool,
    pub inverse: bool,
    pub hidden: bool,
    pub strikethrough: bool,
    pub overline: bool,
}

impl Attrs {
    pub fn is_plain(&self) -> bool {
        *self == Attrs::default()
    }
}

/// Cell contents. Wide characters occupy one cell and are followed by a
/// [`Symbol::Empty`] continuation cell; combining marks are appended to a
/// [`Symbol::Text`] on the cell they combine with.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Symbol {
    /// Continuation of a wide glyph to the left (or cleared space).
    Empty,
    Char(char),
    Text(Box<str>),
}

impl Default for Symbol {
    fn default() -> Self {
        Symbol::Char(' ')
    }
}

impl Symbol {
    pub fn text(&self) -> String {
        match self {
            Symbol::Empty => " ".to_string(),
            Symbol::Char(c) => c.to_string(),
            Symbol::Text(s) => s.to_string(),
        }
    }

    /// Borrow the text when it is a multi-character cluster.
    pub fn text_ref(&self) -> Option<&str> {
        match self {
            Symbol::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_continuation(&self) -> bool {
        matches!(self, Symbol::Empty)
    }

    /// Append a zero-width character (combining mark, ZWJ sequence) to an
    /// existing symbol.
    pub fn append(&mut self, c: char) {
        let mut s = match self {
            Symbol::Empty => String::new(),
            Symbol::Char(ch) => ch.to_string(),
            Symbol::Text(t) => t.to_string(),
        };
        s.push(c);
        *self = Symbol::Text(s.into_boxed_str());
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (None, _) => Symbol::Empty,
            (Some(c), None) => Symbol::Char(c),
            _ => Symbol::Text(s.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Cell {
    pub symbol: Symbol,
    pub fg: Color,
    pub bg: Color,
    pub attrs: Attrs,
    /// OSC 8 hyperlink id, index into the terminal's link table.
    pub link: Option<u16>,
}

impl Cell {
    pub fn blank() -> Self {
        Self::default()
    }

    /// A space that keeps the current background/attributes (used by erase
    /// operations, which must paint the current background colour).
    pub fn erased(bg: Color, attrs: Attrs) -> Self {
        Self {
            symbol: Symbol::Char(' '),
            fg: Color::Default,
            bg,
            attrs,
            link: None,
        }
    }

    pub fn is_blank(&self) -> bool {
        matches!(self.symbol, Symbol::Char(' '))
            && self.bg == Color::Default
            && self.fg == Color::Default
            && self.attrs.is_plain()
            && self.link.is_none()
    }
}
