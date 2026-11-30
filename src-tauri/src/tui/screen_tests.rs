use super::*;

fn text(screen: &Screen) -> String {
    (0..screen.rows())
        .map(|row| {
            screen
                .line(row, 0)
                .iter()
                .map(|cell| {
                    if cell.symbol.is_empty() {
                        ""
                    } else {
                        cell.symbol.as_str()
                    }
                })
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string()
}

#[test]
fn plain_text_and_controls_render() {
    let mut screen = Screen::new(10, 3);
    screen.feed(b"hello\r\nworld\r\n!");
    assert_eq!(text(&screen), "hello\nworld\n!");
    assert_eq!(screen.cursor(), (1, 2));
}

#[test]
fn cursor_positioning_and_erase() {
    let mut screen = Screen::new(12, 4);
    screen.feed(b"abcdef\x1b[2;3HXY\x1b[1;2H\x1b[K");
    assert_eq!(text(&screen), "a\n  XY");
    screen.feed(b"\x1b[2Jz");
    assert_eq!(screen.line(0, 0)[1].symbol, "z");
    assert_eq!(screen.line(0, 0)[0].symbol, " ");
}

#[test]
fn sgr_sets_colours_and_resets() {
    let mut screen = Screen::new(10, 2);
    screen.feed(b"\x1b[1;31mred\x1b[0m plain");
    let first = &screen.line(0, 0)[0];
    assert_eq!(first.fg, Color::Indexed(1));
    assert!(first.modifier.contains(Modifier::BOLD));
    let plain = &screen.line(0, 0)[4];
    assert_eq!(plain.fg, Color::Reset);
    assert!(!plain.modifier.contains(Modifier::BOLD));
}

#[test]
fn truecolor_and_256_colour_parse() {
    let mut screen = Screen::new(8, 1);
    screen.feed(b"\x1b[38;5;200mA\x1b[48;2;1;2;3mB");
    assert_eq!(screen.line(0, 0)[0].fg, Color::Indexed(200));
    assert_eq!(screen.line(0, 0)[1].bg, Color::Rgb(1, 2, 3));
}

#[test]
fn scrolling_feeds_scrollback_and_view_offset() {
    let mut screen = Screen::new(8, 3);
    screen.feed(b"one\r\ntwo\r\nthree\r\nfour");
    assert_eq!(screen.scrollback_len(), 1);
    assert_eq!(screen.max_scroll(), 1);
    // Offset 1 shows the line that scrolled off the top.
    assert_eq!(screen.line(0, 1)[0].symbol, "o");
    assert_eq!(screen.line(1, 1)[0].symbol, "t");
}

#[test]
fn alternate_screen_restores_primary() {
    let mut screen = Screen::new(10, 3);
    screen.feed(b"primary");
    screen.feed(b"\x1b[?1049h\x1b[2Jalt");
    assert_eq!(screen.line(0, 0)[0].symbol, "a");
    screen.feed(b"\x1b[?1049l");
    assert_eq!(
        screen
            .line(0, 0)
            .iter()
            .map(|c| c.symbol.clone())
            .collect::<String>(),
        "primary   "
    );
}

#[test]
fn device_status_reports_cursor_and_size() {
    let mut screen = Screen::new(20, 5);
    screen.feed(b"\x1b[3;4H\x1b[6n\x1b[18t");
    let responses = screen.take_responses();
    let text = String::from_utf8(responses).unwrap();
    assert!(text.contains("\x1b[3;4R"));
    assert!(text.contains("\x1b[8;5;20t"));
    assert!(screen.take_responses().is_empty());
}

#[test]
fn window_title_from_osc() {
    let mut screen = Screen::new(10, 2);
    screen.feed(b"\x1b]2;build\x07");
    assert_eq!(screen.title(), Some("build"));
}

#[test]
fn wide_characters_occupy_two_cells() {
    let mut screen = Screen::new(6, 1);
    screen.feed("a界b".as_bytes());
    let line = screen.line(0, 0);
    assert_eq!(line[0].symbol, "a");
    assert_eq!(line[1].symbol, "界");
    assert_eq!(line[2].symbol, "");
    assert_eq!(line[3].symbol, "b");
}

#[test]
fn resize_preserves_overlap_and_clamps_cursor() {
    let mut screen = Screen::new(10, 4);
    screen.feed(b"abcd\r\nefgh\x1b[4;10H");
    screen.resize(6, 2);
    assert_eq!(screen.cols(), 6);
    assert_eq!(screen.rows(), 2);
    assert_eq!(screen.line(0, 0)[0].symbol, "a");
    assert_eq!(screen.line(1, 0)[0].symbol, "e");
    assert_eq!(screen.cursor(), (5, 1));
}

#[test]
fn scroll_region_does_not_touch_scrollback() {
    let mut screen = Screen::new(8, 4);
    screen.feed(b"\x1b[2;3rline\nline\nline");
    assert_eq!(screen.scrollback_len(), 0);
}

#[test]
fn insert_and_delete_lines() {
    let mut screen = Screen::new(8, 3);
    screen.feed(b"a\r\nb\r\nc\x1b[1;2H\x1b[L");
    assert_eq!(text(&screen), "\na\nb");
    screen.feed(b"\x1b[M");
    assert_eq!(text(&screen), "a\nb");
}

#[test]
fn insert_and_delete_chars() {
    let mut screen = Screen::new(8, 1);
    screen.feed(b"abcd\x1b[1;2H\x1b[2@");
    assert_eq!(text(&screen), "a  bcd");
    screen.feed(b"\x1b[2P");
    assert_eq!(text(&screen), "abcd");
}

#[test]
fn bell_is_reported_once() {
    let mut screen = Screen::new(4, 1);
    screen.feed(b"\x07");
    assert!(screen.take_bell());
    assert!(!screen.take_bell());
}
