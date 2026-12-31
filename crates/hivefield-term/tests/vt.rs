//! Behavioural tests for the VT core, driven through real escape sequences.

use hivefield_term::{
    Cell, Color, Key, Mods, MouseButton, MouseEventKind, Search, Selection, SelectionMode, Symbol,
    Term, TermEvent, Underline,
};

fn row_text(term: &Term, row: usize) -> String {
    let mut s = String::new();
    for cell in term.grid_line(row) {
        if !cell.symbol.is_continuation() {
            s.push_str(&cell.symbol.text());
        }
    }
    s.trim_end().to_string()
}

fn text_at(term: &Term, row: usize, col: usize) -> String {
    term.grid_line(row)[col].symbol.text()
}

fn term(cols: usize, rows: usize, input: &str) -> Term {
    let mut t = Term::new(cols, rows);
    t.feed(input.as_bytes());
    t
}

#[test]
fn prints_ascii_and_moves_cursor() {
    let t = term(10, 3, "hello");
    assert_eq!(row_text(&t, 0), "hello");
    assert_eq!((t.cursor().row, t.cursor().col), (0, 5));
}

#[test]
fn wrap_at_right_edge_is_pending_until_next_char() {
    let mut t = Term::new(5, 3);
    t.feed(b"abcde");
    // Cursor stays on the last column with a pending wrap, nothing scrolled yet.
    assert_eq!((t.cursor().row, t.cursor().col), (0, 4));
    assert_eq!(row_text(&t, 0), "abcde");
    t.feed(b"f");
    assert_eq!(row_text(&t, 0), "abcde");
    assert_eq!(row_text(&t, 1), "f");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 1));
}

#[test]
fn cr_lf_bs_tab_behave() {
    let t = term(20, 3, "ab\rZ");
    assert_eq!(row_text(&t, 0), "Zb");
    let t = term(20, 3, "line1\r\nline2");
    assert_eq!(row_text(&t, 1), "line2");
    let t = term(20, 3, "abc\x08X");
    assert_eq!(row_text(&t, 0), "abX");
    let t = term(20, 3, "a\tb");
    assert_eq!(text_at(&t, 0, 8), "b");
    let t = term(4, 3, "abcd\x08X");
    // Backspace after a pending wrap clears the wrap latch; X overwrites the
    // last column instead of wrapping.
    assert_eq!(row_text(&t, 0), "abcX");
    assert_eq!(t.cursor().row, 0);
}

#[test]
fn line_feed_scrolls_into_scrollback_at_bottom() {
    let mut t = Term::new(5, 3);
    t.feed(b"one\r\ntwo\r\nthree\r\nfour");
    assert_eq!(t.scrollback_len(), 1);
    assert_eq!(row_text(&t, 0), "two");
    assert_eq!(row_text(&t, 1), "three");
    assert_eq!(row_text(&t, 2), "four");
    let sb = t.scrollback_line(0).unwrap();
    let sb_text: String = sb
        .iter()
        .filter(|c| !c.symbol.is_continuation())
        .map(|c| c.symbol.text())
        .collect();
    assert_eq!(sb_text.trim_end(), "one");
}

#[test]
fn scrollback_respects_limit_and_viewport_offset() {
    let mut t = Term::new(10, 2);
    t.set_scrollback_limit(3);
    for i in 0..10 {
        t.feed(format!("line{i}\r\n").as_bytes());
    }
    assert_eq!(t.scrollback_len(), 3);
    // Scrolled to the top by 3 lines: oldest retained line is line6, then line7, line8...
    let top = t.viewport_line(0, 3);
    let s: String = top.iter().map(|c| c.symbol.text()).collect();
    assert_eq!(s.trim_end(), "line6");
    // Offset larger than the scrollback clamps to the top.
    assert_eq!(
        t.viewport_line(0, 99)
            .iter()
            .map(|c| c.symbol.text())
            .collect::<String>()
            .trim_end(),
        "line6"
    );
    // Offset 0 is the live grid.
    assert_eq!(
        t.viewport_line(0, 0)
            .iter()
            .map(|c| c.symbol.text())
            .collect::<String>()
            .trim_end(),
        "line9"
    );
}

#[test]
fn alt_screen_switches_and_restores_primary_without_scrollback() {
    let mut t = Term::new(10, 3);
    t.feed(b"primary\r\nsecond");
    t.feed(b"\x1b[?1049h");
    assert!(t.modes().alt_screen);
    assert_eq!(t.scrollback_len(), 0);
    // Alt screen starts blank at the top-left.
    assert_eq!(row_text(&t, 0), "");
    t.feed(b"alt\r\nalt2\r\nalt3\r\nalt4");
    // Scrolling the alternate screen must not enter scrollback.
    assert_eq!(t.scrollback_len(), 0);
    t.feed(b"\x1b[?1049l");
    assert!(!t.modes().alt_screen);
    assert_eq!(row_text(&t, 0), "primary");
    assert_eq!(row_text(&t, 1), "second");
}

#[test]
fn cursor_movement_sequences_and_clamping() {
    let mut t = Term::new(10, 5);
    t.feed(b"\x1b[3;4H");
    assert_eq!((t.cursor().row, t.cursor().col), (2, 3));
    t.feed(b"\x1b[2A");
    assert_eq!(t.cursor().row, 0);
    t.feed(b"\x1b[99A");
    assert_eq!(t.cursor().row, 0);
    t.feed(b"\x1b[2B\x1b[3C");
    assert_eq!((t.cursor().row, t.cursor().col), (2, 6));
    t.feed(b"\x1b[100D");
    assert_eq!(t.cursor().col, 0);
    t.feed(b"\x1b[7G");
    assert_eq!(t.cursor().col, 6);
    t.feed(b"\x1b[4d");
    assert_eq!(t.cursor().row, 3);
    t.feed(b"\x1b[99;99H");
    assert_eq!((t.cursor().row, t.cursor().col), (4, 9));
    t.feed(b"X");
    assert_eq!(text_at(&t, 4, 9), "X");
}

#[test]
fn origin_mode_addresses_relative_to_scroll_region() {
    let mut t = Term::new(10, 6);
    t.feed(b"\x1b[2;4r");
    t.feed(b"\x1b[?6h");
    t.feed(b"\x1b[1;1H");
    assert_eq!(t.cursor().row, 1);
    t.feed(b"\x1b[3;5H");
    assert_eq!(t.cursor().row, 3);
    // Without origin mode, row 1 is absolute 0.
    t.feed(b"\x1b[?6l\x1b[1;1H");
    assert_eq!(t.cursor().row, 0);
}

#[test]
fn scroll_region_limits_vertical_movement_and_scrolling() {
    let mut t = Term::new(6, 5);
    t.feed(b"r0\r\nr1\r\nr2\r\nr3\r\nr4");
    t.feed(b"\x1b[1;1H");
    // Region rows 2..4 (0-based 1..=3): scroll up one line inside it.
    t.feed(b"\x1b[2;4r");
    t.feed(b"\x1b[4;1H\nnew");
    assert_eq!(row_text(&t, 0), "r0");
    assert_eq!(row_text(&t, 1), "r2");
    assert_eq!(row_text(&t, 2), "r3");
    assert_eq!(row_text(&t, 3), "new");
    assert_eq!(row_text(&t, 4), "r4");
    // Scrolling inside a region never feeds scrollback.
    assert_eq!(t.scrollback_len(), 0);
    // Reset region, then CUP is absolute again.
    t.feed(b"\x1b[r\x1b[1;1H");
    assert_eq!((t.cursor().row, t.cursor().col), (0, 0));
}

#[test]
fn reverse_index_scrolls_down_within_region() {
    let mut t = Term::new(5, 4);
    t.feed(b"a\r\nb\r\nc\r\nd");
    t.feed(b"\x1b[2;4r\x1b[2;1H\x1bM");
    assert_eq!(row_text(&t, 0), "a");
    assert_eq!(row_text(&t, 1), "");
    assert_eq!(row_text(&t, 2), "b");
    assert_eq!(row_text(&t, 3), "c");
}

#[test]
fn insert_and_delete_lines_and_scroll_commands() {
    let mut t = Term::new(5, 4);
    t.feed(b"a\r\nb\r\nc\r\nd\x1b[2;1H\x1b[L");
    assert_eq!(row_text(&t, 1), "");
    assert_eq!(row_text(&t, 2), "b");
    assert_eq!(row_text(&t, 3), "c");
    t.feed(b"\x1b[M");
    assert_eq!(row_text(&t, 1), "b");
    assert_eq!(row_text(&t, 2), "c");
    // SU/SD.
    t.feed(b"\x1b[1;1H\x1b[S");
    assert_eq!(row_text(&t, 0), "b");
    t.feed(b"\x1b[T");
    assert_eq!(row_text(&t, 0), "");
    assert_eq!(row_text(&t, 1), "b");
}

#[test]
fn erase_display_and_line_modes() {
    // EL 0: cursor to end of line.
    let t = term(6, 2, "abcdef\x1b[1;3H\x1b[K");
    assert_eq!(row_text(&t, 0), "ab");
    // EL 1: start to cursor inclusive.
    let t = term(6, 2, "abcdef\x1b[1;3H\x1b[1K");
    assert_eq!(row_text(&t, 0), "   def");
    // EL 2: whole line, cursor unchanged.
    let t = term(6, 2, "abcdef\x1b[1;4H\x1b[2K");
    assert_eq!(row_text(&t, 0), "");
    assert_eq!(t.cursor().col, 3);
    // ED 0: cursor to end of screen.
    let t = term(4, 3, "aaaa\r\nbbbb\r\ncccc\x1b[2;3H\x1b[J");
    assert_eq!(row_text(&t, 0), "aaaa");
    assert_eq!(row_text(&t, 1), "bb");
    assert_eq!(row_text(&t, 2), "");
    // ED 1: start of screen to cursor.
    let t = term(4, 3, "aaaa\r\nbbbb\r\ncccc\x1b[2;3H\x1b[1J");
    assert_eq!(row_text(&t, 0), "");
    assert_eq!(row_text(&t, 1), "   b");
    assert_eq!(row_text(&t, 2), "cccc");
    // ED 2: whole screen keeps scrollback; ED 3 clears it too.
    let mut t = term(4, 2, "aaaa\r\nbbbb\r\ncccc");
    assert_eq!(t.scrollback_len(), 1);
    t.feed(b"\x1b[2J");
    assert_eq!(row_text(&t, 0), "");
    assert_eq!(t.scrollback_len(), 1);
    t.feed(b"\x1b[3J");
    assert_eq!(t.scrollback_len(), 0);
}

#[test]
fn erased_cells_take_the_current_background_colour() {
    let mut t = Term::new(4, 2);
    t.feed(b"abcdef");
    t.feed(b"\x1b[41m\x1b[1;1H\x1b[K");
    let line = t.grid_line(0);
    for (i, cell) in line.iter().enumerate() {
        assert_eq!(cell.bg, Color::Indexed(1), "cell {i}");
        assert_eq!(cell.symbol, Symbol::Char(' '));
    }
    // SGR 49 restores default background for later erases.
    t.feed(b"\x1b[49m\x1b[2;1H\x1b[K");
    assert_eq!(t.grid_line(1)[0].bg, Color::Default);
}

#[test]
fn sgr_colours_and_attributes() {
    let mut t = Term::new(20, 2);
    t.feed(b"\x1b[1;3;4;7;9;31;44mA\x1b[0mB");
    let a = &t.grid_line(0)[0];
    assert!(a.attrs.bold && a.attrs.italic && a.attrs.inverse && a.attrs.strikethrough);
    assert_eq!(a.attrs.underline, Underline::Single);
    assert_eq!(a.fg, Color::Indexed(1));
    assert_eq!(a.bg, Color::Indexed(4));
    let b = &t.grid_line(0)[1];
    assert_eq!(b.fg, Color::Default);
    assert_eq!(b.bg, Color::Default);
    assert_eq!(b.attrs, Default::default());
}

#[test]
fn sgr_256_and_truecolor_in_both_syntaxes() {
    let mut t = Term::new(20, 2);
    t.feed(b"\x1b[38;5;200;48;5;17mA");
    let a = &t.grid_line(0)[0];
    assert_eq!(a.fg, Color::Indexed(200));
    assert_eq!(a.bg, Color::Indexed(17));
    t.feed(b"\x1b[38;2;10;20;30;48;2;40;50;60mB");
    let b = &t.grid_line(0)[1];
    assert_eq!(b.fg, Color::Rgb(10, 20, 30));
    assert_eq!(b.bg, Color::Rgb(40, 50, 60));
    // Colon sub-parameter form.
    t.feed(b"\x1b[38:2::1:2:3;48:5:9mC");
    let c = &t.grid_line(0)[2];
    assert_eq!(c.fg, Color::Rgb(1, 2, 3));
    assert_eq!(c.bg, Color::Indexed(9));
    // Bright colours and default restore.
    t.feed(b"\x1b[91;102mD\x1b[39;49mE");
    let d = &t.grid_line(0)[3];
    assert_eq!(d.fg, Color::Indexed(9));
    assert_eq!(d.bg, Color::Indexed(10));
    let e = &t.grid_line(0)[4];
    assert_eq!(e.fg, Color::Default);
    assert_eq!(e.bg, Color::Default);
}

#[test]
fn sgr_underline_styles_and_attribute_off_codes() {
    let mut t = Term::new(20, 2);
    t.feed(b"\x1b[4:3mA\x1b[4:2mB\x1b[4:0mC\x1b[1;2mD\x1b[22;24mE");
    assert_eq!(t.grid_line(0)[0].attrs.underline, Underline::Curly);
    assert_eq!(t.grid_line(0)[1].attrs.underline, Underline::Double);
    assert_eq!(t.grid_line(0)[2].attrs.underline, Underline::None);
    assert!(t.grid_line(0)[3].attrs.bold && t.grid_line(0)[3].attrs.dim);
    assert!(!t.grid_line(0)[4].attrs.bold && !t.grid_line(0)[4].attrs.dim);
    // 21 also means double underline; 53/55 overline.
    t.feed(b"\x1b[21;53mF\x1b[55mG");
    assert_eq!(t.grid_line(0)[5].attrs.underline, Underline::Double);
    assert!(t.grid_line(0)[5].attrs.overline);
    assert!(!t.grid_line(0)[6].attrs.overline);
}

#[test]
fn wide_characters_occupy_two_cells_and_wrap_together() {
    let mut t = Term::new(5, 3);
    t.feed("你好".as_bytes());
    assert_eq!(t.grid_line(0)[0].symbol, Symbol::Char('你'));
    assert_eq!(t.grid_line(0)[1].symbol, Symbol::Empty);
    assert_eq!(t.grid_line(0)[2].symbol, Symbol::Char('好'));
    assert_eq!(t.grid_line(0)[3].symbol, Symbol::Empty);
    // Next wide glyph doesn't fit in the last column: wraps to next row.
    t.feed("吗".as_bytes());
    assert_eq!(row_text(&t, 0), "你好");
    assert_eq!(t.grid_line(1)[0].symbol, Symbol::Char('吗'));
    assert_eq!(t.grid_line(1)[1].symbol, Symbol::Empty);
}

#[test]
fn combining_marks_attach_to_the_previous_cell() {
    let mut t = Term::new(5, 2);
    t.feed("e\u{301}x".as_bytes());
    assert_eq!(t.grid_line(0)[0].symbol, Symbol::Text("e\u{301}".into()));
    assert_eq!(t.grid_line(0)[1].symbol, Symbol::Char('x'));
    assert_eq!(t.cursor().col, 2);
}

#[test]
fn insert_and_delete_characters() {
    let mut t = term(6, 2, "abcdef\x1b[1;2H\x1b[2@");
    assert_eq!(row_text(&t, 0), "a  bcd");
    t.feed(b"\x1b[2P");
    assert_eq!(row_text(&t, 0), "abcd");
    t.feed(b"\x1b[1;2H\x1b[2X");
    assert_eq!(row_text(&t, 0), "a  d");
    // Insert mode (IRM) shifts text on print.
    let mut t = Term::new(6, 2);
    t.feed(b"abcde\x1b[1;2H\x1b[4hX\x1b[4l");
    assert_eq!(row_text(&t, 0), "aXbcde");
}

#[test]
fn repeat_character_and_tab_stops() {
    let t = term(20, 2, "ab\x1b[3b");
    assert_eq!(row_text(&t, 0), "abbbb");
    let mut t = Term::new(30, 2);
    t.feed(b"\x1b[3g"); // clear all tabs
    t.feed(b"\x1b[1;6H\x1bH"); // set tab at col 5
    t.feed(b"\x1b[1;1H\tX");
    assert_eq!(text_at(&t, 0, 5), "X");
    t.feed(b"\x1b[1;20H\x1b[Z");
    assert_eq!(t.cursor().col, 5);
}

#[test]
fn osc_sets_title_and_emits_event() {
    let mut t = Term::new(10, 2);
    t.feed(b"\x1b]2;hello title\x07");
    assert_eq!(t.title(), Some("hello title"));
    assert_eq!(
        t.take_events(),
        vec![TermEvent::Title("hello title".into())]
    );
    // ST-terminated OSC 0 also works and updates the title.
    t.feed(b"\x1b]0;second\x1b\\");
    assert_eq!(t.title(), Some("second"));
}

#[test]
fn osc8_hyperlinks_attach_to_printed_cells() {
    let mut t = Term::new(20, 2);
    t.feed(b"\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\ plain");
    let link_cell = &t.grid_line(0)[0];
    let id = link_cell.link.expect("link id");
    assert_eq!(t.hyperlink(id), Some("https://example.com"));
    // Cell after the closing OSC 8 has no link.
    assert_eq!(t.grid_line(0)[5].link, None);
    assert_eq!(t.grid_line(0)[0].symbol.text(), "l");
}

#[test]
fn osc52_and_osc133_and_osc7_events() {
    let mut t = Term::new(10, 2);
    // "hi" base64 = aGk=
    t.feed(b"\x1b]52;c;aGk=\x07");
    t.feed(b"\x1b]133;A\x07\x1b]133;D;exit=3\x07");
    t.feed(b"\x1b]7;file://host/tmp\x07");
    let events = t.take_events();
    assert!(
        events.contains(&TermEvent::ClipboardStore("hi".into())),
        "{events:?}"
    );
    assert!(
        events.contains(&TermEvent::PromptMark {
            kind: 'A',
            line: 0,
            col: 0,
            exit_code: None
        }),
        "{events:?}"
    );
    assert!(
        events.contains(&TermEvent::PromptMark {
            kind: 'D',
            line: 0,
            col: 0,
            exit_code: Some(3)
        }),
        "{events:?}"
    );
    assert!(
        events.contains(&TermEvent::WorkingDirectory("file://host/tmp".into())),
        "{events:?}"
    );
}

#[test]
fn device_status_and_attribute_replies() {
    let mut t = Term::new(10, 5);
    t.feed(b"\x1b[2;3H\x1b[6n");
    assert_eq!(t.take_responses(), b"\x1b[2;3R");
    t.feed(b"\x1b[5n");
    assert_eq!(t.take_responses(), b"\x1b[0n");
    t.feed(b"\x1b[c");
    assert_eq!(t.take_responses(), b"\x1b[?62;22c");
    t.feed(b"\x1b[>c");
    assert_eq!(t.take_responses(), b"\x1b[>0;10;1c");
}

#[test]
fn modes_private_and_standard() {
    let mut t = Term::new(10, 3);
    t.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?25l");
    let m = t.modes();
    assert!(
        m.app_cursor && m.bracketed_paste && m.mouse_sgr && m.focus_events && !m.cursor_visible
    );
    assert_eq!(m.mouse, hivefield_term::MouseMode::Drag);
    t.feed(b"\x1b[?1l\x1b[?2004l\x1b[?1002l\x1b[?25h");
    let m = t.modes();
    assert!(!m.app_cursor && !m.bracketed_paste && m.cursor_visible);
    assert_eq!(m.mouse, hivefield_term::MouseMode::None);
    // 1003 replaces 1000 mode with full motion.
    t.feed(b"\x1b[?1000h\x1b[?1003h");
    assert_eq!(t.modes().mouse, hivefield_term::MouseMode::Motion);
    t.feed(b"\x1b[?1003l");
    assert_eq!(t.modes().mouse, hivefield_term::MouseMode::None);
}

#[test]
fn autowrap_off_overwrites_last_column() {
    let mut t = Term::new(4, 2);
    t.feed(b"\x1b[?7l");
    t.feed(b"abcdef");
    assert_eq!(row_text(&t, 0), "abcf");
    assert_eq!(row_text(&t, 1), "");
    // With autowrap on again, the same input wraps instead of overwriting.
    let mut wrapped = Term::new(4, 2);
    wrapped.feed(b"1234X");
    assert_eq!(row_text(&wrapped, 0), "1234");
    assert_eq!(row_text(&wrapped, 1), "X");
    t.feed(b"\x1b[?7h");
    assert!(t.modes().auto_wrap);
}

#[test]
fn kitty_keyboard_protocol_push_pop_set_and_query() {
    let mut t = Term::new(10, 2);
    assert_eq!(t.modes().kitty_keyboard, 0);
    t.feed(b"\x1b[>1u");
    assert_eq!(t.modes().kitty_keyboard, 1);
    t.feed(b"\x1b[>5u");
    assert_eq!(t.modes().kitty_keyboard, 5);
    t.feed(b"\x1b[?u");
    assert_eq!(t.take_responses(), b"\x1b[?5u");
    t.feed(b"\x1b[<u");
    assert_eq!(t.modes().kitty_keyboard, 1);
    t.feed(b"\x1b[<2u");
    assert_eq!(t.modes().kitty_keyboard, 0);
    t.feed(b"\x1b[=8u");
    assert_eq!(t.modes().kitty_keyboard, 8);
}

#[test]
fn kitty_graphics_apc_is_handled_even_when_split_across_reads() {
    let mut t = Term::new(10, 3);
    t.feed(b"\x1b[2;3H");
    // 1x1 RGBA green pixel, transmit and display, image id 5.
    let full = b"\x1b_Ga=T,f=32,s=1,v=1,i=5;AP8A/w==\x1b\\";
    // Feed byte by byte: ESC _ and ST markers span chunks.
    for b in full.chunks(1) {
        t.feed(b);
    }
    assert!(t.images().contains_key(&5), "image stored");
    let placements = t.placements();
    assert_eq!(placements.len(), 1);
    assert_eq!((placements[0].col, placements[0].row), (2, 1));
    // Reply goes back to the program as a kitty APC.
    assert_eq!(t.take_responses(), b"\x1b_GOK\x1b\\");
    // Normal text still renders around it.
    t.feed(b"X");
    assert_eq!(text_at(&t, 1, 2), "X");
}

#[test]
fn kitty_graphics_cleared_when_entering_alt_screen() {
    let mut t = Term::new(10, 3);
    t.feed(b"\x1b_Ga=T,f=32,s=1,v=1,i=1;AAAA/w==\x1b\\");
    assert_eq!(t.placements().len(), 1);
    t.feed(b"\x1b[?1049h");
    assert_eq!(t.placements().len(), 0);
    assert!(t.images().is_empty());
}

#[test]
fn save_and_restore_cursor() {
    let mut t = Term::new(10, 4);
    t.feed(b"\x1b[2;5H\x1b[31m\x1b[s\x1b[4;1H\x1b[32mX\x1b[uY");
    assert_eq!(t.cursor().row, 1);
    assert_eq!(t.cursor().col, 5);
    let cell = &t.grid_line(1)[4];
    assert_eq!(cell.symbol.text(), "Y");
    // DECSC saves the pen too: restored Y is red, not green.
    assert_eq!(t.grid_line(1)[4].fg, Color::Indexed(1));
    // ESC 7 / ESC 8 variant.
    t.feed(b"\x1b[1;1H\x1b7\x1b[3;3H\x1b8Z");
    assert_eq!(text_at(&t, 0, 0), "Z");
}

#[test]
fn soft_and_hard_reset() {
    let mut t = Term::new(6, 3);
    t.feed(b"\x1b[?1h\x1b[?25l\x1b[2;3r\x1b[41mhello\r\nworld\x1b[!p");
    assert!(!t.modes().app_cursor && t.modes().cursor_visible);
    assert_eq!(t.pen().bg, Color::Default);
    // Soft reset keeps content.
    assert_eq!(row_text(&t, 0), "hello");
    assert_eq!(t.grid_line(0)[0].bg, Color::Indexed(1));
    t.feed(b"\x1bc");
    assert_eq!(row_text(&t, 0), "");
    assert_eq!(t.scrollback_len(), 0);
    assert_eq!(t.title(), None);
}

#[test]
fn resize_preserves_content_and_clamps_cursor() {
    // Width changes reflow primary-screen logical lines rather than truncating
    // them; hard newlines still keep the three lines separate.
    let mut t = Term::new(6, 3);
    t.feed(b"abcdef\r\nghijkl\r\nmnopqr");
    t.feed(b"\x1b[3;6H");
    t.resize(4, 2);
    assert_eq!(t.cols(), 4);
    assert_eq!(t.rows(), 2);
    // The three 6-column hard lines wrap to 4 columns each (2 rows per line);
    // the last two rows are visible and the rest is scrollback.
    assert_eq!(row_text(&t, 0), "mnop");
    assert_eq!(row_text(&t, 1), "qr");
    assert_eq!(t.scrollback_len(), 4);
    assert_eq!((t.cursor().row, t.cursor().col), (1, 1));
    t.resize(8, 4);
    assert_eq!(row_text(&t, 0), "abcdef");
    assert_eq!(row_text(&t, 1), "ghijkl");
    assert_eq!(row_text(&t, 2), "mnopqr");
    assert_eq!(row_text(&t, 3), "");
    assert_eq!(t.scrollback_len(), 0);
    assert_eq!((t.cursor().row, t.cursor().col), (2, 5));
    // Wide glyphs are never split across rows when reflowing.
    let mut t = Term::new(6, 3);
    t.feed("a你b".as_bytes());
    t.resize(2, 3);
    assert_eq!(t.scrollback_len(), 2);
    let wide = t.scrollback_line(1).unwrap();
    assert_eq!(wide[0].symbol, Symbol::Char('你'));
    assert!(wide[1].symbol.is_continuation());
    assert_eq!(row_text(&t, 0), "b");
    t.resize(6, 3);
    assert_eq!(row_text(&t, 0), "a你b");
}

#[test]
fn reflow_shrink_then_grow_restores_wrapped_text() {
    let mut t = Term::new(10, 2);
    t.feed(b"0123456789abcdefghij");
    assert_eq!(row_text(&t, 0), "0123456789");
    assert_eq!(row_text(&t, 1), "abcdefghij");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 9));

    t.resize(5, 2);
    assert_eq!(t.scrollback_len(), 2);
    assert_eq!(row_text(&t, 0), "abcde");
    assert_eq!(row_text(&t, 1), "fghij");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 4));

    t.resize(10, 2);
    assert_eq!(t.scrollback_len(), 0);
    assert_eq!(row_text(&t, 0), "0123456789");
    assert_eq!(row_text(&t, 1), "abcdefghij");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 9));
}

#[test]
fn reflow_scrollback_lines_expand_and_collapse() {
    let mut t = Term::new(10, 2);
    t.feed(b"0123456789ABCDEFGHIJ\r\nend");
    assert_eq!(t.scrollback_len(), 1);
    assert_eq!(row_text(&t, 0), "ABCDEFGHIJ");
    assert_eq!(row_text(&t, 1), "end");

    t.resize(5, 2);
    assert_eq!(t.scrollback_len(), 3);
    assert_eq!(row_text(&t, 0), "FGHIJ");
    assert_eq!(row_text(&t, 1), "end");
    let sb_text = |t: &Term, i: usize| -> String {
        t.scrollback_line(i)
            .unwrap()
            .iter()
            .filter(|c| !c.symbol.is_continuation())
            .map(|c| c.symbol.text())
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    assert_eq!(sb_text(&t, 0), "01234");
    assert_eq!(sb_text(&t, 1), "56789");
    assert_eq!(sb_text(&t, 2), "ABCDE");

    t.resize(10, 2);
    assert_eq!(t.scrollback_len(), 1);
    assert_eq!(sb_text(&t, 0), "0123456789");
    assert_eq!(row_text(&t, 0), "ABCDEFGHIJ");
    assert_eq!(row_text(&t, 1), "end");
}

#[test]
fn reflow_keeps_hard_newlines_separate() {
    let mut t = Term::new(6, 2);
    t.feed(b"abcdef\r\nghijkl");
    t.resize(4, 2);
    assert_eq!(t.scrollback_len(), 2);
    let sb_text = |t: &Term, i: usize| -> String {
        t.scrollback_line(i)
            .unwrap()
            .iter()
            .filter(|c| !c.symbol.is_continuation())
            .map(|c| c.symbol.text())
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    assert_eq!(sb_text(&t, 0), "abcd");
    assert_eq!(sb_text(&t, 1), "ef");
    assert_eq!(row_text(&t, 0), "ghij");
    assert_eq!(row_text(&t, 1), "kl");
    t.resize(10, 2);
    assert_eq!(t.scrollback_len(), 0);
    assert_eq!(row_text(&t, 0), "abcdef");
    assert_eq!(row_text(&t, 1), "ghijkl");
    // A short line is not joined with the next one when widening.
    let mut t = Term::new(4, 3);
    t.feed(b"ab\r\ncd");
    t.resize(8, 3);
    assert_eq!(row_text(&t, 0), "ab");
    assert_eq!(row_text(&t, 1), "cd");
}

#[test]
fn reflow_tracks_cursor_logical_position() {
    let mut t = Term::new(10, 4);
    t.feed(b"hello world");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 1));
    t.resize(6, 4);
    assert_eq!(row_text(&t, 0), "hello");
    assert_eq!(row_text(&t, 1), "world");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 5));
    t.feed(b"!");
    assert_eq!(row_text(&t, 1), "world!");

    // Cursor on the second hard line keeps its offset inside that line.
    let mut t = Term::new(10, 4);
    t.feed(b"abc\r\ndef");
    t.feed(b"\x1b[2;3H");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 2));
    t.resize(6, 4);
    assert_eq!(row_text(&t, 0), "abc");
    assert_eq!(row_text(&t, 1), "def");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 2));

    // Cursor after a wrapped line maps to the matching wrapped row.
    let mut t = Term::new(10, 4);
    t.feed(b"0123456789abcd");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 4));
    t.resize(5, 4);
    assert_eq!(t.scrollback_len(), 1);
    assert_eq!(row_text(&t, 0), "56789");
    assert_eq!(row_text(&t, 1), "abcd");
    assert_eq!(row_text(&t, 2), "");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 4));
}

#[test]
fn reflow_preserves_wide_characters_at_wrap_boundaries() {
    // Early wrap of a wide glyph leaves an unused last cell; widening must not
    // turn that blank into a space in the logical line.
    let mut t = Term::new(5, 3);
    t.feed("abcd你".as_bytes());
    assert_eq!(row_text(&t, 0), "abcd");
    assert_eq!(row_text(&t, 1), "你");
    t.resize(8, 3);
    assert_eq!(row_text(&t, 0), "abcd你");
    assert_eq!(row_text(&t, 1), "");

    // Narrowing puts the wide pair on the next row intact.
    let mut t = Term::new(4, 2);
    t.feed("a你b".as_bytes());
    t.resize(2, 2);
    assert_eq!(t.scrollback_len(), 1);
    assert_eq!(row_text(&t, 0), "你");
    assert_eq!(t.grid_line(0)[0].symbol, Symbol::Char('你'));
    assert!(t.grid_line(0)[1].symbol.is_continuation());
    assert_eq!(row_text(&t, 1), "b");
    t.resize(4, 2);
    assert_eq!(row_text(&t, 0), "a你b");
}

#[test]
fn resize_alt_screen_overlap_and_primary_reflow() {
    let mut t = Term::new(10, 4);
    t.feed(b"0123456789abcdef");
    assert_eq!(row_text(&t, 0), "0123456789");
    assert_eq!(row_text(&t, 1), "abcdef");
    t.feed(b"\x1b[?1049h");
    assert!(t.modes().alt_screen);
    t.feed(b"alt text");
    assert_eq!(row_text(&t, 0), "alt text");

    t.resize(5, 4);
    // The alternate screen keeps overlap truncation, not reflow.
    assert!(t.modes().alt_screen);
    assert_eq!(row_text(&t, 0), "alt t");
    assert_eq!(row_text(&t, 1), "");
    assert_eq!(t.scrollback_len(), 0);

    t.feed(b"\x1b[?1049l");
    assert!(!t.modes().alt_screen);
    // The parked primary buffer was reflowed while hidden.
    assert_eq!(t.scrollback_len(), 2);
    assert_eq!(row_text(&t, 0), "abcde");
    assert_eq!(row_text(&t, 1), "f");
    assert_eq!(row_text(&t, 2), "");
    assert_eq!(row_text(&t, 3), "");
    assert_eq!((t.cursor().row, t.cursor().col), (1, 1));
}

#[test]
fn resize_same_size_is_noop() {
    let mut t = Term::new(8, 3);
    t.feed(b"hello\r\nworld");
    let rev = t.revision();
    let cleared = t.cleared_revision();
    let cursor = t.cursor();
    let cols = t.cols();
    let rows = t.rows();
    t.resize(cols, rows);
    assert_eq!(t.revision(), rev);
    assert_eq!(t.cleared_revision(), cleared);
    assert_eq!(t.cursor(), cursor);
    assert_eq!(row_text(&t, 0), "hello");
    assert_eq!(row_text(&t, 1), "world");
}

#[test]
fn transcript_exports_scrollback_and_visible_grid_as_plain_text() {
    let mut t = Term::new(12, 3);
    t.feed(b"\x1b[31mfirst\x1b[0m line\r\nsecond\r\nthird\r\nfourth\r\nfifth   ");
    // Three-row grid: two lines scrolled into scrollback, three visible.
    assert_eq!(t.scrollback_len(), 2);
    assert_eq!(t.transcript(), "first line\nsecond\nthird\nfourth\nfifth");
    // Empty panes export nothing, and trailing blank grid rows are omitted.
    assert_eq!(Term::new(10, 3).transcript(), "");
    let mut blank = Term::new(10, 4);
    blank.feed(b"top\r\n\r\nmiddle");
    assert_eq!(blank.transcript(), "top\n\nmiddle");
    // Wide characters are emitted once (continuation cells don't add spaces).
    let mut wide = Term::new(8, 2);
    wide.feed("a世b".as_bytes());
    assert_eq!(wide.transcript(), "a世b");
    // Alternate-screen contents are exported while active; primary returns
    // with its scrollback intact afterward.
    let mut alt = Term::new(8, 2);
    alt.feed(b"primary\r\nkeep\x1b[?1049halt");
    assert_eq!(alt.transcript(), "alt");
    alt.feed(b"\x1b[?1049l");
    assert_eq!(alt.transcript(), "primary\nkeep");
}

#[test]
fn selection_simple_word_line_and_block_text() {
    let mut t = Term::new(12, 4);
    t.feed(b"hello world\r\nfoo bar\r\nbaz qux");
    // Simple multi-line selection from (0,3) to (1,2).
    let sel = Selection {
        anchor: (0, 3),
        focus: (1, 2),
        mode: SelectionMode::Simple,
    };
    assert_eq!(sel.text(&t), "lo world\nfoo");
    // Reverse dragging normalises.
    let sel = Selection {
        anchor: (1, 2),
        focus: (0, 3),
        mode: SelectionMode::Simple,
    };
    assert_eq!(sel.text(&t), "lo world\nfoo");
    // Word selection.
    let sel = Selection::word_at(&t, 1, 5).unwrap();
    assert_eq!(sel.text(&t), "bar");
    let sel = Selection::word_at(&t, 0, 1).unwrap();
    assert_eq!(sel.text(&t), "hello");
    // Line selection includes the whole line.
    let sel = Selection::line_at(1, 0);
    assert_eq!(sel.text(&t), "foo bar");
    // Block selection keeps columns across lines.
    let sel = Selection {
        anchor: (0, 0),
        focus: (1, 2),
        mode: SelectionMode::Block,
    };
    assert_eq!(sel.text(&t), "hel\nfoo");
}

#[test]
fn selection_uses_absolute_lines_including_scrollback() {
    let mut t = Term::new(10, 2);
    t.feed(b"zero\r\none\r\ntwo\r\nthree");
    // Scrollback holds "zero", "one"; grid holds "two", "three".
    assert_eq!(t.scrollback_len(), 2);
    let sel = Selection {
        anchor: (0, 0),
        focus: (3, 4),
        mode: SelectionMode::Simple,
    };
    assert_eq!(sel.text(&t), "zero\none\ntwo\nthree");
    assert_eq!(sel.span_on(1, 10), Some((0, 10)));
    assert_eq!(sel.span_on(4, 10), None);
}

#[test]
fn search_finds_matches_across_scrollback_and_wraps() {
    let mut t = Term::new(20, 3);
    t.feed(b"alpha Beta\r\ngamma beta\r\ndelta\r\nbeta beta one");
    let mut s = Search::new("beta", false, false, false).unwrap();
    assert_eq!(s.run(&t, 0), 4);
    assert_eq!(
        s.matches[0],
        hivefield_term::Match {
            line: 0,
            start: 6,
            end: 10
        }
    );
    assert_eq!(s.matches[1].line, 1);
    assert_eq!(s.position(), (1, 4));
    assert_eq!(s.next().unwrap().line, 1);
    assert_eq!(s.position(), (2, 4));
    s.prev();
    s.prev();
    // Wraps to the last match.
    assert_eq!(s.current().unwrap().line, 3);
    // Case-sensitive search finds only lowercase.
    let mut cs = Search::new("Beta", true, false, false).unwrap();
    assert_eq!(cs.run(&t, 0), 1);
    // Regex mode with alternation.
    let mut re = Search::new("alpha|delta", false, true, false).unwrap();
    assert_eq!(re.run(&t, 0), 2);
    // Invalid regex is an error, not a panic.
    assert!(Search::new("(", false, true, false).is_err());
    // No matches.
    let mut none = Search::new("zzz", false, false, false).unwrap();
    assert_eq!(none.run(&t, 0), 0);
    assert!(none.next().is_none());
    assert_eq!(none.position(), (0, 0));
}

#[test]
fn search_whole_word_matches_only_complete_words() {
    let mut t = Term::new(24, 4);
    t.feed(b"beta betamax beta\r\nbeta2 foo_beta\r\nfoo beta_bar beta");
    // Whole-word literal search excludes substrings like "betamax"/"beta2".
    let mut ww = Search::new("beta", false, false, true).unwrap();
    assert_eq!(ww.run(&t, 0), 3);
    for (m, line) in ww.matches.iter().zip([0, 0, 2]) {
        assert_eq!(m.line, line);
    }
    // Case-insensitive whole-word search works too.
    let mut ci = Search::new("beta", false, false, true).unwrap();
    assert_eq!(ci.run(&t, 0), 3);
    // Composes with regex mode.
    let mut re = Search::new("beta(2)?", false, true, true).unwrap();
    assert_eq!(re.run(&t, 0), 4);
    // Composes with case sensitivity.
    let mut cs = Search::new("Beta", true, false, true).unwrap();
    t.feed(b"\r\nBeta beta");
    assert_eq!(cs.run(&t, 0), 1);
    // An empty whole-word pattern does not error or match.
    let mut empty = Search::new("", false, false, true).unwrap();
    assert_eq!(empty.run(&t, 0), 0);
}

#[test]
fn key_encoding_respects_terminal_modes_end_to_end() {
    let mut t = Term::new(10, 2);
    t.feed(b"\x1b[?1h\x1b[>1u");
    let up = hivefield_term::encode_key(Key::Up, Mods::NONE, t.modes()).unwrap();
    assert_eq!(up, b"\x1bOA");
    let ctrl_c = hivefield_term::encode_key(
        Key::Char('c'),
        Mods::new(false, false, true, false),
        t.modes(),
    )
    .unwrap();
    assert_eq!(ctrl_c, b"\x1b[99;5u");
    let mouse = hivefield_term::encode_mouse(
        MouseEventKind::Press,
        MouseButton::Left,
        0,
        0,
        Mods::NONE,
        t.modes(),
    );
    assert!(mouse.is_none());
    t.feed(b"\x1b[?1000h\x1b[?1006h");
    let mouse = hivefield_term::encode_mouse(
        MouseEventKind::Press,
        MouseButton::Left,
        0,
        0,
        Mods::NONE,
        t.modes(),
    )
    .unwrap();
    assert_eq!(mouse, b"\x1b[<0;1;1M");
}

#[test]
fn utf8_and_everything_roundtrips_through_feed_in_chunks() {
    let mut t = Term::new(16, 4);
    let mut data = Vec::new();
    data.extend_from_slice("héllo ".as_bytes());
    data.extend_from_slice("世界".as_bytes());
    data.extend_from_slice(b"\x1b[32mgreen\x1b[0m");
    for chunk in data.chunks(3) {
        t.feed(chunk);
    }
    assert_eq!(row_text(&t, 0), "héllo 世界green");
    let green = &t.grid_line(0)[10];
    assert_eq!(green.fg, Color::Indexed(2));
    assert_eq!(green.symbol.text(), "g");
}

#[test]
fn revision_counter_advances_on_change() {
    let mut t = Term::new(5, 2);
    let r0 = t.revision();
    t.feed(b"x");
    let r1 = t.revision();
    assert_ne!(r0, r1);
    let c0 = t.cleared_revision();
    t.feed(b"\x1b[2J");
    assert_ne!(t.cleared_revision(), c0);
}

#[allow(dead_code)]
fn _cell_type_used(_: Cell) {}
