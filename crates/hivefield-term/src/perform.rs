//! `vte::Perform` implementation: maps parsed control sequences onto [`Term`].

use vte::{Params, Perform};

use crate::term::Term;

fn groups(params: &Params) -> Vec<Vec<u16>> {
    params.iter().map(|g| g.to_vec()).collect()
}

fn arg(p: &[Vec<u16>], i: usize, default: usize) -> usize {
    match p.get(i).and_then(|g| g.first()).copied() {
        Some(0) | None => default,
        Some(v) => v as usize,
    }
}

fn arg0(p: &[Vec<u16>], i: usize) -> usize {
    p.get(i).and_then(|g| g.first()).copied().unwrap_or(0) as usize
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
        let p = groups(params);
        let private = intermediates.first() == Some(&b'?');
        let inter = intermediates.first().copied();

        // Kitty keyboard protocol: CSI > flags u (push), CSI < n u (pop),
        // CSI = flags u (set), CSI ? u (query).
        if action == 'u' && matches!(inter, Some(b'>') | Some(b'<') | Some(b'=') | Some(b'?')) {
            self.kitty_keyboard_csi(inter.unwrap(), &p);
            return;
        }

        match action {
            'A' => self.cursor_up(arg(&p, 0, 1)),
            'B' => self.cursor_down(arg(&p, 0, 1)),
            'C' => self.cursor_right(arg(&p, 0, 1)),
            'D' => self.cursor_left(arg(&p, 0, 1)),
            'E' => {
                self.cursor_down(arg(&p, 0, 1));
                self.cursor.col = 0;
            }
            'F' => {
                self.cursor_up(arg(&p, 0, 1));
                self.cursor.col = 0;
            }
            'G' | '`' => self.set_col(Some(arg(&p, 0, 1))),
            'H' | 'f' => self.move_to(Some(arg(&p, 0, 1)), Some(arg(&p, 1, 1))),
            'I' => {
                for _ in 0..arg(&p, 0, 1) {
                    self.execute(0x09);
                }
            }
            'J' => self.erase_in_display(arg0(&p, 0)),
            'K' => self.erase_in_line(arg0(&p, 0)),
            'L' => self.insert_lines(arg(&p, 0, 1)),
            'M' => self.delete_lines(arg(&p, 0, 1)),
            'P' => self.delete_chars(arg(&p, 0, 1)),
            'S' => self.scroll_up_region(arg(&p, 0, 1)),
            'T' => self.scroll_down_region(arg(&p, 0, 1)),
            'X' => self.erase_chars(arg(&p, 0, 1)),
            'Z' => self.tab_back(arg(&p, 0, 1)),
            '@' => self.insert_chars(arg(&p, 0, 1)),
            'a' => self.cursor_right(arg(&p, 0, 1)),
            'b' => self.repeat_last(arg(&p, 0, 1)),
            'd' => self.set_row(Some(arg(&p, 0, 1))),
            'e' => self.cursor_down(arg(&p, 0, 1)),
            'g' => self.tab_clear(arg0(&p, 0)),
            'h' => {
                if private {
                    let nums: Vec<u16> = p.iter().filter_map(|g| g.first().copied()).collect();
                    self.set_mode(&nums, true, true);
                } else {
                    let nums: Vec<u16> = p.iter().filter_map(|g| g.first().copied()).collect();
                    self.set_mode(&nums, false, true);
                }
            }
            'l' => {
                let nums: Vec<u16> = p.iter().filter_map(|g| g.first().copied()).collect();
                self.set_mode(&nums, private, false);
            }
            'm' => {
                if inter.is_none() {
                    self.sgr(&p);
                }
            }
            'n' => match arg0(&p, 0) {
                5 => self.responses.extend_from_slice(b"\x1b[0n"),
                6 => {
                    let (mut row, mut col) = (self.cursor.row + 1, self.cursor.col + 1);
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
                    if arg0(&p, 0) == 0 {
                        self.responses.extend_from_slice(b"\x1b[?62;22c");
                    }
                }
            },
            'r' => self.set_scroll_region(Some(arg(&p, 0, 1)), Some(arg(&p, 1, self.rows))),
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
            't' => {} // window manipulation: ignored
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
