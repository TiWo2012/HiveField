//! `vte::Perform` implementation: maps parsed control sequences onto [`Term`].

use vte::{Params, Perform};

use crate::term::Term;

fn arg(params: &Params, i: usize, default: usize) -> usize {
    match params.iter().nth(i).and_then(|g| g.first()).copied() {
        Some(0) | None => default,
        Some(v) => v as usize,
    }
}

fn arg0(params: &Params, i: usize) -> usize {
    params
        .iter()
        .nth(i)
        .and_then(|g| g.first())
        .copied()
        .unwrap_or(0) as usize
}

impl Perform for Term {
    fn print(&mut self, c: char) {
        self.print(c);
    }

    fn execute(&mut self, byte: u8) {
        Term::execute(self, byte);
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {}

    fn put(&mut self, _byte: u8) {}

    fn unhook(&mut self) {}

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        self.osc(params);
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        let private = intermediates.first() == Some(&b'?');
        let inter = intermediates.first().copied();

        // Kitty keyboard protocol: CSI > flags u (push), CSI < n u (pop),
        // CSI = flags u (set), CSI ? u (query).
        if action == 'u' && matches!(inter, Some(b'>') | Some(b'<') | Some(b'=') | Some(b'?')) {
            self.kitty_keyboard_csi(inter.unwrap(), params);
            return;
        }

        match action {
            'A' => self.cursor_up(arg(params, 0, 1)),
            'B' => self.cursor_down(arg(params, 0, 1)),
            'C' => self.cursor_right(arg(params, 0, 1)),
            'D' => self.cursor_left(arg(params, 0, 1)),
            'E' => {
                self.cursor_down(arg(params, 0, 1));
                self.cursor.col = 0;
            }
            'F' => {
                self.cursor_up(arg(params, 0, 1));
                self.cursor.col = 0;
            }
            'G' | '`' => self.set_col(Some(arg(params, 0, 1))),
            'H' | 'f' => self.move_to(Some(arg(params, 0, 1)), Some(arg(params, 1, 1))),
            'I' => {
                for _ in 0..arg(params, 0, 1) {
                    self.execute(0x09);
                }
            }
            'J' => self.erase_in_display(arg0(params, 0)),
            'K' => self.erase_in_line(arg0(params, 0)),
            'L' => self.insert_lines(arg(params, 0, 1)),
            'M' => self.delete_lines(arg(params, 0, 1)),
            'P' => self.delete_chars(arg(params, 0, 1)),
            'S' => self.scroll_up_region(arg(params, 0, 1)),
            'T' => self.scroll_down_region(arg(params, 0, 1)),
            'X' => self.erase_chars(arg(params, 0, 1)),
            'Z' => self.tab_back(arg(params, 0, 1)),
            '@' => self.insert_chars(arg(params, 0, 1)),
            'a' => self.cursor_right(arg(params, 0, 1)),
            'b' => self.repeat_last(arg(params, 0, 1)),
            'd' => self.set_row(Some(arg(params, 0, 1))),
            'e' => self.cursor_down(arg(params, 0, 1)),
            'g' => self.tab_clear(arg0(params, 0)),
            'h' => self.set_mode(params, private, true),
            'l' => self.set_mode(params, private, false),
            'm' => {
                if inter.is_none() {
                    self.sgr(params);
                }
            }
            'n' => match arg0(params, 0) {
                5 => self.responses.extend_from_slice(b"\x1b[0n"),
                6 => {
                    let (mut row, col) = (self.cursor.row + 1, self.cursor.col + 1);
                    if self.modes.origin {
                        row = row.saturating_sub(self.scroll_top);
                    }
                    let reply = format!("\x1b[{row};{col}R");
                    self.responses.extend_from_slice(reply.as_bytes());
                }
                _ => {}
            },
            'c' => match inter {
                Some(b'>') => self.responses.extend_from_slice(b"\x1b[>0;10;1c"),
                Some(b'=') => {}
                _ => {
                    if arg0(params, 0) == 0 {
                        self.responses.extend_from_slice(b"\x1b[?62;22c");
                    }
                }
            },
            'r' => self.set_scroll_region(Some(arg(params, 0, 1)), Some(arg(params, 1, self.rows))),
            's' => {
                if inter.is_none() {
                    self.save_cursor();
                }
            }
            'u' => {
                if inter.is_none() {
                    self.restore_cursor();
                }
            }
            't' => {}                        // window manipulation: ignored
            'q' if inter == Some(b' ') => {} // DECSCUSR cursor style: ignored
            'p' if inter == Some(b'!') => self.soft_reset(),
            'p' if inter == Some(b'"') => {} // DECSCL: ignored
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        if !intermediates.is_empty() {
            // Charset designation (ESC ( B etc.) — ignored.
            return;
        }
        match byte {
            b'7' => self.save_cursor(),
            b'8' => self.restore_cursor(),
            b'D' => self.line_feed(),
            b'E' => {
                self.cursor.col = 0;
                self.line_feed();
            }
            b'H' => self.tab_set(),
            b'M' => self.reverse_index(),
            b'c' => self.hard_reset(),
            b'=' => {} // DECKPAM
            b'>' => {} // DECKPNM
            _ => {}
        }
    }
}
