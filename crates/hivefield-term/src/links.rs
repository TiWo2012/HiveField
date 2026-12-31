//! Link detection over terminal cells: explicit OSC 8 hyperlinks first,
//! then bare URLs in the visible text.

use regex::Regex;
use std::sync::OnceLock;

fn url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?:https?://|www\.)[^\s<>"']+"#).expect("valid url regex"))
}

/// Trim punctuation that commonly follows a URL in prose, keeping balanced
/// closing parentheses that belong to the URL.
fn trim_url(raw: &str) -> &str {
    let mut s = raw;
    while let Some(last) = s.chars().last() {
        let strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' => s.matches('(').count() < s.matches(')').count(),
            ']' => s.matches('[').count() < s.matches(']').count(),
            '}' => s.matches('{').count() < s.matches('}').count(),
            _ => false,
        };
        if !strip {
            break;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
    s
}

fn normalize(url: &str) -> String {
    if url.starts_with("www.") {
        format!("https://{url}")
    } else {
        url.to_string()
    }
}

use crate::term::Term;

/// The link at an absolute buffer position (same coordinates as `Selection`),
/// if any: an OSC 8 hyperlink on the cell, or a bare URL spanning it.
pub fn link_at(term: &Term, abs_line: usize, col: usize) -> Option<String> {
    let cells = term.absolute_line(abs_line)?;
    if let Some(cell) = cells.get(col) {
        if let Some(id) = cell.link {
            if let Some(url) = term.hyperlink(id) {
                return Some(url.to_string());
            }
        }
    }
    // Build the text with a map from cell column -> byte range.
    let mut text = String::new();
    let mut spans: Vec<(usize, usize, usize)> = Vec::new(); // (col, start_byte, end_byte)
    for (c, cell) in cells.iter().enumerate() {
        if cell.symbol.is_continuation() {
            continue;
        }
        let s = cell.symbol.text();
        let start = text.len();
        text.push_str(&s);
        spans.push((c, start, text.len()));
    }
    // Byte range of the glyph at `col` (continuation cells resolve to the
    // wide glyph's first cell).
    let byte_range = spans
        .iter()
        .rev()
        .find(|(c, _, _)| *c <= col)
        .or_else(|| spans.first())
        .map(|(_, start, end)| (*start, *end))?;
    for m in url_regex().find_iter(&text) {
        let trimmed = trim_url(m.as_str());
        if trimmed.is_empty() {
            continue;
        }
        let start = m.start();
        let end = start + trimmed.len();
        // A click anywhere inside the printed glyphs of the URL counts; allow
        // the click to land on the second half of a wide glyph too.
        if byte_range.1 > start && byte_range.0 < end {
            return Some(normalize(trimmed));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::Term;

    fn term_with(input: &str) -> Term {
        let mut t = Term::new(80, 4);
        t.feed(input.as_bytes());
        t
    }

    #[test]
    fn detects_bare_urls_and_trims_trailing_punctuation() {
        let t = term_with("see https://example.com/path?q=1, and (http://a.b/c)");
        // "see " = 4 cols; URL starts at col 4.
        assert_eq!(
            link_at(&t, 0, 4).as_deref(),
            Some("https://example.com/path?q=1")
        );
        assert_eq!(
            link_at(&t, 0, 20).as_deref(),
            Some("https://example.com/path?q=1")
        );
        let text = "see https://example.com/path?q=1, and (http://a.b/c)";
        let paren_col = text.find("(http").unwrap();
        assert_eq!(
            link_at(&t, 0, paren_col),
            None,
            "the opening paren is not part of the link"
        );
        assert_eq!(
            link_at(&t, 0, paren_col + 1).as_deref(),
            Some("http://a.b/c")
        );
        assert_eq!(
            link_at(&t, 0, paren_col + 10).as_deref(),
            Some("http://a.b/c")
        );
        // Balanced parentheses stay part of the URL.
        let t = term_with("https://en.wikipedia.org/wiki/Foo_(bar)");
        assert_eq!(
            link_at(&t, 0, 0).as_deref(),
            Some("https://en.wikipedia.org/wiki/Foo_(bar)")
        );
    }

    #[test]
    fn www_urls_get_a_scheme() {
        let t = term_with("visit www.example.org now");
        assert_eq!(
            link_at(&t, 0, 7).as_deref(),
            Some("https://www.example.org")
        );
        assert_eq!(link_at(&t, 0, 0), None);
        assert_eq!(link_at(&t, 0, 22), None);
    }

    #[test]
    fn osc8_hyperlink_wins_over_text_and_applies_to_all_cells() {
        let mut t = Term::new(40, 2);
        t.feed(b"\x1b]8;;https://hivefield.example/docs\x1b\\docs\x1b]8;;\x1b\\");
        assert_eq!(
            link_at(&t, 0, 0).as_deref(),
            Some("https://hivefield.example/docs")
        );
        assert_eq!(
            link_at(&t, 0, 3).as_deref(),
            Some("https://hivefield.example/docs")
        );
        assert_eq!(link_at(&t, 0, 5), None);
        // The link follows lines into scrollback.
        for i in 0..10 {
            t.feed(format!("line{i}\r\n").as_bytes());
        }
        let sb = t.scrollback_len();
        assert!(sb >= 5);
        assert_eq!(
            link_at(&t, 0, 1).as_deref(),
            Some("https://hivefield.example/docs")
        );
    }

    #[test]
    fn columns_after_the_url_are_not_links() {
        let t = term_with("https://a.b/c then text");
        assert!(link_at(&t, 0, 0).is_some());
        assert!(link_at(&t, 0, 12).is_some(), "last character of the URL");
        assert!(link_at(&t, 0, 13).is_none(), "col 13 is past the URL");
        assert!(link_at(&t, 5, 0).is_none(), "line without content");
    }

    #[test]
    fn supports_wide_characters_around_urls() {
        let t = term_with("看 https://例子.example/x 好");
        // "看 " occupies 3 cells (wide 2 + space): URL starts at col 3.
        assert_eq!(link_at(&t, 0, 3).as_deref(), Some("https://例子.example/x"));
    }
}
