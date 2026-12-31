//! Command blocks derived from OSC 133 prompt marks (`A`/`B`/`C`/`D`).
//!
//! The app records every OSC 133 mark with its absolute buffer line and cursor
//! column. A command block spans from the `C` (command start) mark through the
//! matching `D` (command end, `exit=N`) mark: the command text is the text
//! typed between the preceding `B` (prompt end) and `C`, and the output is
//! every line after the command line up to and including the `D` line,
//! trimmed of trailing whitespace and blank edge lines.

use hivefield_term::{Symbol, Term};

/// Maximum number of OSC 133 marks kept per pane.
pub const MAX_MARKS: usize = 2000;

/// One OSC 133 mark in absolute buffer coordinates (line 0 = oldest
/// scrollback line, `scrollback_len() + cursor.row`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockMark {
    pub kind: char,
    pub line: usize,
    pub col: usize,
    pub exit_code: Option<i32>,
}

/// Record a mark in chronological order, capping the history so long-lived
/// panes don't grow without bound.
pub fn record_mark(
    marks: &mut Vec<BlockMark>,
    kind: char,
    line: usize,
    col: usize,
    exit_code: Option<i32>,
) {
    if !matches!(kind, 'A' | 'B' | 'C' | 'D') {
        return;
    }
    marks.push(BlockMark {
        kind,
        line,
        col,
        exit_code,
    });
    if marks.len() > MAX_MARKS {
        marks.remove(0);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandBlock {
    /// Command text (without the shell prompt prefix).
    pub command: String,
    /// Command output lines, trailing blank lines removed.
    pub output: String,
    /// Exit status from `133;D;exit=N`, if the shell reported one.
    pub exit_code: Option<i32>,
    /// Absolute line where `133;C` was emitted (the command line).
    pub command_line: usize,
    /// Absolute line where `133;D` was emitted.
    pub end_line: usize,
}

#[derive(Clone, Copy)]
struct Span {
    b: Option<BlockMark>,
    c: BlockMark,
    d: BlockMark,
}

/// Pair up `B` (prompt end, optional) + `C` (command start) with the next `D`
/// (command end). Unclosed or orphan marks are ignored.
fn block_spans(marks: &[BlockMark]) -> Vec<Span> {
    let mut out = Vec::new();
    let mut pending_b: Option<BlockMark> = None;
    let mut open: Option<(Option<BlockMark>, BlockMark)> = None;
    for &m in marks {
        match m.kind {
            'A' => {
                // A fresh prompt starts: drop any unclosed block.
                pending_b = None;
                open = None;
            }
            'B' => pending_b = Some(m),
            'C' => open = Some((pending_b.take(), m)),
            'D' => {
                if let Some((b, c)) = open.take() {
                    out.push(Span { b, c, d: m });
                }
            }
            _ => {}
        }
    }
    out
}

fn line_chars(get: &dyn Fn(usize) -> Option<String>, line: usize) -> Vec<char> {
    get(line).unwrap_or_default().chars().collect()
}

fn command_text(
    get: &dyn Fn(usize) -> Option<String>,
    b: Option<BlockMark>,
    c: BlockMark,
) -> String {
    let b = b.filter(|b| b.line <= c.line);
    let start_line = b.map(|m| m.line).unwrap_or(c.line);
    let start_col = b
        .filter(|m| m.line == start_line)
        .map(|m| m.col)
        .unwrap_or(0);
    let mut lines: Vec<String> = Vec::new();
    for line in start_line..=c.line {
        let chars = line_chars(get, line);
        let from = if line == start_line {
            start_col.min(chars.len())
        } else {
            0
        };
        let mut text: String = chars[from..].iter().collect();
        while text.ends_with(' ') {
            text.pop();
        }
        lines.push(text);
    }
    lines.join("\n").trim().to_string()
}

fn output_text(get: &dyn Fn(usize) -> Option<String>, c: BlockMark, d: BlockMark) -> String {
    if d.line <= c.line {
        return String::new();
    }
    let mut lines: Vec<String> = Vec::new();
    for line in (c.line + 1)..=d.line {
        let mut text = get(line).unwrap_or_default();
        while text.ends_with(' ') {
            text.pop();
        }
        lines.push(text);
    }
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn build_block(get: &dyn Fn(usize) -> Option<String>, span: Span) -> CommandBlock {
    CommandBlock {
        command: command_text(get, span.b, span.c),
        output: output_text(get, span.c, span.d),
        exit_code: span.d.exit_code,
        command_line: span.c.line,
        end_line: span.d.line,
    }
}

/// Text of one absolute terminal line, trailing blanks removed. Wide-character
/// continuation cells contribute nothing.
pub fn term_line_text(term: &Term, line: usize) -> Option<String> {
    let cells = term.absolute_line(line)?;
    let mut out = String::new();
    for cell in cells {
        match &cell.symbol {
            Symbol::Empty => {}
            Symbol::Char(' ') => out.push(' '),
            Symbol::Char(c) => out.push(*c),
            Symbol::Text(t) => out.push_str(t),
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    Some(out)
}

/// Last completed command block, using a plain line-text accessor.
pub fn last_block_with(
    marks: &[BlockMark],
    get: &dyn Fn(usize) -> Option<String>,
) -> Option<CommandBlock> {
    let spans = block_spans(marks);
    spans.last().map(|s| build_block(get, *s))
}

/// Last completed command block in `term`.
pub fn last_block(marks: &[BlockMark], term: &Term) -> Option<CommandBlock> {
    let get = |line| term_line_text(term, line);
    last_block_with(marks, &get)
}

/// Completed command block whose span contains absolute `line`, using a plain
/// line-text accessor.
pub fn block_at_with(
    marks: &[BlockMark],
    get: &dyn Fn(usize) -> Option<String>,
    abs_line: usize,
) -> Option<CommandBlock> {
    let spans = block_spans(marks);
    spans
        .iter()
        .rev()
        .find(|s| {
            let start = s.b.map(|b| b.line.min(s.c.line)).unwrap_or(s.c.line);
            abs_line >= start && abs_line <= s.d.line
        })
        .map(|s| build_block(get, *s))
}

/// Completed command block whose span contains absolute `line` in `term`.
#[allow(dead_code)]
pub fn block_at(marks: &[BlockMark], term: &Term, abs_line: usize) -> Option<CommandBlock> {
    let get = |line| term_line_text(term, line);
    block_at_with(marks, &get, abs_line)
}

/// Viewport rows (0-based within the visible grid) that should show a
/// command-block separator: the bottom edge of each OSC 133 `D` (command end)
/// mark visible in the current viewport. Sorted and de-duplicated.
pub fn separator_rows(
    marks: &[BlockMark],
    scrollback: usize,
    offset: usize,
    rows: usize,
) -> Vec<usize> {
    let offset = offset.min(scrollback);
    let top = scrollback - offset;
    let mut out: Vec<usize> = marks
        .iter()
        .filter(|m| m.kind == 'D')
        .filter_map(|m| {
            if m.line >= top && m.line < top + rows {
                Some(m.line - top)
            } else {
                None
            }
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hivefield_term::TermEvent;

    fn collect(term: &mut Term, bytes: &[u8], marks: &mut Vec<BlockMark>) {
        term.feed(bytes);
        for event in term.take_events() {
            if let TermEvent::PromptMark {
                kind,
                line,
                col,
                exit_code,
            } = event
            {
                record_mark(marks, kind, line, col, exit_code);
            }
        }
        let _ = term.take_responses();
    }

    #[test]
    fn extracts_command_output_and_exit_code_from_osc133() {
        let mut term = Term::new(40, 10);
        term.set_scrollback_limit(100);
        let mut marks = Vec::new();
        collect(
            &mut term,
            b"\x1b]133;A\x07$ \x1b]133;B\x07echo hi\x1b]133;C\x07\r\nhi\r\n\x1b]133;D;exit=0\x07",
            &mut marks,
        );
        assert_eq!(marks.len(), 4);
        // All four marks came from one PTY chunk yet carry distinct lines.
        assert!(marks.iter().any(|m| m.kind == 'C' && m.line == 0));
        assert!(marks.iter().any(|m| m.kind == 'D' && m.line == 2));
        let block = last_block(&marks, &term).expect("block");
        assert_eq!(block.command, "echo hi");
        assert_eq!(block.output, "hi");
        assert_eq!(block.exit_code, Some(0));
        assert_eq!(block.command_line, 0);
        assert_eq!(block.end_line, 2);
    }

    #[test]
    fn extracts_multiline_command_and_multiline_output() {
        let mut term = Term::new(40, 12);
        term.set_scrollback_limit(100);
        let mut marks = Vec::new();
        collect(
            &mut term,
            b"\x1b]133;A\x07$ \x1b]133;B\x07echo a \\\r\nb\x1b]133;C\x07\r\na b\r\nline two\r\n\x1b]133;D;exit=7\x07",
            &mut marks,
        );
        let block = last_block(&marks, &term).expect("block");
        assert_eq!(block.command, "echo a \\\nb");
        assert_eq!(block.output, "a b\nline two");
        assert_eq!(block.exit_code, Some(7));
    }

    #[test]
    fn last_block_returns_latest_completed_block_and_scrollback_offsets_hold() {
        let mut term = Term::new(20, 3);
        term.set_scrollback_limit(100);
        let mut marks = Vec::new();
        // First command.
        collect(
            &mut term,
            b"\x1b]133;A\x07$ \x1b]133;B\x07one\x1b]133;C\x07\r\n1\x1b]133;D;exit=0\x07\r\n",
            &mut marks,
        );
        // Second command; enough lines scroll the first into scrollback.
        collect(&mut term, b"\x1b]133;A\x07$ \x1b]133;B\x07two\x1b]133;C\x07\r\n2a\r\n2b\r\n2c\r\n\x1b]133;D;exit=1\x07", &mut marks);
        assert!(term.scrollback_len() > 0);
        let block = last_block(&marks, &term).expect("block");
        assert_eq!(block.command, "two");
        assert_eq!(block.output, "2a\n2b\n2c");
        assert_eq!(block.exit_code, Some(1));
        // The first block is still addressable by its absolute lines.
        let first = block_at(&marks, &term, 0).expect("first block");
        assert_eq!(first.command, "one");
        assert_eq!(first.output, "1");
        assert_eq!(first.exit_code, Some(0));
        assert!(block_at(&marks, &term, block.end_line + 5).is_none());
    }

    #[test]
    fn missing_and_incomplete_marks_yield_no_block() {
        let lines = |n: usize| Some(format!("line {n}"));
        let get: &dyn Fn(usize) -> Option<String> = &lines;
        assert_eq!(last_block_with(&[], get), None);
        let mk = |kind, line| BlockMark {
            kind,
            line,
            col: 0,
            exit_code: None,
        };
        // A/B only, D without C, and C without D never form a block.
        assert_eq!(last_block_with(&[mk('A', 0), mk('B', 0)], get), None);
        assert_eq!(last_block_with(&[mk('D', 0)], get), None);
        assert_eq!(last_block_with(&[mk('C', 0)], get), None);
        assert_eq!(last_block_with(&[mk('C', 0), mk('B', 1)], get), None);
        // A new C before D abandons the first incomplete block.
        let marks = [mk('C', 0), mk('C', 2)];
        assert_eq!(last_block_with(&marks, get), None);
        // A mark for another kind is ignored.
        let marks = [mk('X', 0), mk('C', 1), mk('D', 3)];
        let block = last_block_with(&marks, get).expect("block");
        assert_eq!(block.command, "line 1");
        assert_eq!(block.output, "line 2\nline 3");
        assert_eq!(block.exit_code, None);
    }

    #[test]
    fn command_without_b_mark_uses_whole_c_line_and_empty_output_is_allowed() {
        let mut term = Term::new(30, 6);
        term.set_scrollback_limit(100);
        let mut marks = Vec::new();
        collect(
            &mut term,
            b"\x1b]133;C\x07true\x1b]133;D;exit=0\x07",
            &mut marks,
        );
        let block = last_block(&marks, &term).expect("block");
        assert_eq!(block.command, "true");
        assert_eq!(block.output, "");
        assert_eq!(block.exit_code, Some(0));
    }

    #[test]
    fn separator_rows_maps_visible_command_end_marks_to_viewport_rows() {
        let mut marks = Vec::new();
        record_mark(&mut marks, 'D', 10, 0, Some(0));
        record_mark(&mut marks, 'A', 11, 0, None);
        record_mark(&mut marks, 'D', 12, 0, Some(0));
        record_mark(&mut marks, 'D', 30, 0, Some(0));
        record_mark(&mut marks, 'D', 19, 0, Some(0));
        // Scrollback 20, live bottom, 10 visible rows: lines 20..30 visible, so
        // the mark at line 30 sits just below the viewport.
        assert_eq!(separator_rows(&marks, 20, 0, 10), Vec::<usize>::new());
        // One extra row brings the mark at line 30 into view (bottom row).
        assert_eq!(separator_rows(&marks, 20, 0, 12), vec![10]);
        // Scrolled up 15 lines: top = 5, rows 5..15 -> marks at 10 and 12.
        assert_eq!(separator_rows(&marks, 20, 15, 10), vec![5, 7]);
        // Scrolled to the top: top = 0, rows 0..14 include marks at 10 and 12.
        assert_eq!(separator_rows(&marks, 20, 20, 14), vec![10, 12]);
        // Offset larger than scrollback clamps.
        assert_eq!(separator_rows(&marks, 20, 99, 14), vec![10, 12]);
        // Marks outside the viewport are ignored; no marks -> empty.
        assert!(separator_rows(&marks, 20, 0, 3).is_empty());
        assert!(separator_rows(&[], 20, 0, 10).is_empty());
    }
}
