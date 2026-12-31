//! Keyboard encoding: turns logical key presses into the bytes a PTY expects,
//! honouring cursor-key modes and the Kitty keyboard protocol.

use crate::term::Modes;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    BackTab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub super_key: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        shift: false,
        alt: false,
        ctrl: false,
        super_key: false,
    };

    pub fn new(shift: bool, alt: bool, ctrl: bool, super_key: bool) -> Self {
        Self {
            shift,
            alt,
            ctrl,
            super_key,
        }
    }

    pub fn any(self) -> bool {
        self.shift || self.alt || self.ctrl || self.super_key
    }

    /// xterm modifier parameter (1 + bitmask).
    pub fn xterm(self) -> u8 {
        1 + (self.shift as u8)
            + (self.alt as u8) * 2
            + (self.ctrl as u8) * 4
            + (self.super_key as u8) * 8
    }

    /// Kitty modifier parameter (1 + bitmask, same bit order).
    pub fn kitty(self) -> u8 {
        self.xterm()
    }
}

fn csi(params: &str, final_byte: char) -> Vec<u8> {
    format!("\x1b[{params}{final_byte}").into_bytes()
}

fn ss3(rest: &str) -> Vec<u8> {
    format!("\x1bO{rest}").into_bytes()
}

/// Encode a key press. Returns `None` when the key produces no bytes.
pub fn encode_key(key: Key, mods: Mods, modes: &Modes) -> Option<Vec<u8>> {
    let kitty = modes.kitty_keyboard;
    match key {
        Key::Char(c) => encode_char(c, mods, kitty),
        Key::Enter => {
            if mods.ctrl || mods.alt || mods.super_key || (mods.shift && kitty & 1 != 0) {
                if kitty & 1 != 0 {
                    return Some(csi(&format!("13;{}", mods.kitty()), 'u'));
                }
                let mut out = Vec::new();
                if mods.alt {
                    out.push(0x1b);
                }
                out.push(b'\r');
                Some(out)
            } else {
                Some(vec![b'\r'])
            }
        }
        Key::Tab => {
            if mods.shift {
                return Some(if kitty & 1 != 0 {
                    csi(&format!("9;{}", mods.kitty()), 'u')
                } else {
                    b"\x1b[Z".to_vec()
                });
            }
            if (mods.ctrl || mods.alt) && kitty & 1 != 0 {
                return Some(csi(&format!("9;{}", mods.kitty()), 'u'));
            }
            let mut out = Vec::new();
            if mods.alt {
                out.push(0x1b);
            }
            out.push(b'\t');
            Some(out)
        }
        Key::BackTab => Some(if kitty & 1 != 0 {
            csi(&format!("9;{}", mods.kitty()), 'u')
        } else {
            b"\x1b[Z".to_vec()
        }),
        Key::Backspace => {
            let code = if mods.ctrl { 0x08 } else { 0x7f };
            if kitty & 1 != 0 && mods.ctrl {
                return Some(csi(&format!("127;{}", mods.kitty()), 'u'));
            }
            if mods.alt {
                Some(vec![0x1b, code])
            } else {
                Some(vec![code])
            }
        }
        Key::Escape => {
            if mods.alt || (kitty & 1 != 0 && mods.any()) {
                Some(csi(&format!("27;{}", mods.kitty()), 'u'))
            } else {
                Some(vec![0x1b])
            }
        }
        Key::Up | Key::Down | Key::Right | Key::Left => {
            let letter = match key {
                Key::Up => 'A',
                Key::Down => 'B',
                Key::Right => 'C',
                Key::Left => 'D',
                _ => unreachable!(),
            };
            if mods.any() {
                Some(csi(&format!("1;{}", mods.xterm()), letter))
            } else if modes.app_cursor {
                Some(ss3(&letter.to_string()))
            } else {
                Some(csi("", letter))
            }
        }
        Key::Home => Some(modified_or_cursor('H', mods, modes)),
        Key::End => Some(modified_or_cursor('F', mods, modes)),
        Key::PageUp => Some(tilde_key(5, mods)),
        Key::PageDown => Some(tilde_key(6, mods)),
        Key::Insert => Some(tilde_key(2, mods)),
        Key::Delete => Some(tilde_key(3, mods)),
        Key::F(n) => {
            let bytes = match n {
                1 => f_key("P", mods),
                2 => f_key("Q", mods),
                3 => f_key("R", mods),
                4 => f_key("S", mods),
                5 => tilde_key(15, mods),
                6 => tilde_key(17, mods),
                7 => tilde_key(18, mods),
                8 => tilde_key(19, mods),
                9 => tilde_key(20, mods),
                10 => tilde_key(21, mods),
                11 => tilde_key(23, mods),
                12 => tilde_key(24, mods),
                _ => return None,
            };
            Some(bytes)
        }
    }
}

fn encode_char(c: char, mods: Mods, kitty: u8) -> Option<Vec<u8>> {
    if mods.ctrl && !mods.alt && !mods.super_key && kitty & 1 == 0 {
        // Legacy control characters.
        if c == ' ' {
            return Some(vec![0]);
        }
        let upper = c.to_ascii_uppercase();
        if ('@'..='_').contains(&upper) {
            return Some(vec![(upper as u8) & 0x1f]);
        }
        if c.is_ascii_lowercase() {
            return Some(vec![(c as u8) & 0x1f]);
        }
        if c == '?' {
            return Some(vec![0x7f]);
        }
    }
    if kitty & 1 != 0 && (mods.ctrl || mods.alt || mods.super_key) {
        return Some(csi(&format!("{};{}", c as u32, mods.kitty()), 'u'));
    }
    let mut out = Vec::with_capacity(5);
    if mods.alt {
        out.push(0x1b);
    }
    let mut buf = [0u8; 4];
    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    Some(out)
}

fn modified_or_cursor(letter: char, mods: Mods, _modes: &Modes) -> Vec<u8> {
    if mods.any() {
        csi(&format!("1;{}", mods.xterm()), letter)
    } else {
        csi("", letter)
    }
}

fn tilde_key(number: u8, mods: Mods) -> Vec<u8> {
    if mods.any() {
        csi(&format!("{number};{}", mods.xterm()), '~')
    } else {
        csi(&number.to_string(), '~')
    }
}

fn f_key(letter: &str, mods: Mods) -> Vec<u8> {
    if mods.any() {
        csi(
            &format!("1;{}", mods.xterm()),
            letter.chars().next().unwrap_or('P'),
        )
    } else {
        ss3(letter)
    }
}

/// Paste payload wrapped in bracketed-paste markers when the program asked
/// for them. Newlines are normalised to `\r` (what a terminal sends for
/// Enter) and the payload is filtered for embedded end markers.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    let clean = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        let clean = clean.replace("\x1b[201~", "");
        let mut out = Vec::with_capacity(clean.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(clean.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        clean.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{Modes, MouseMode};

    fn modes() -> Modes {
        Modes::default()
    }

    fn key(k: Key, m: Mods) -> Vec<u8> {
        encode_key(k, m, &modes()).unwrap()
    }

    #[test]
    fn plain_characters_and_alt_prefix() {
        assert_eq!(key(Key::Char('a'), Mods::NONE), b"a");
        assert_eq!(
            key(Key::Char('a'), Mods::new(false, true, false, false)),
            b"\x1ba"
        );
        assert_eq!(key(Key::Char('é'), Mods::NONE), "é".as_bytes());
    }

    #[test]
    fn legacy_ctrl_letters_maps_to_control_bytes() {
        assert_eq!(
            key(Key::Char('c'), Mods::new(false, false, true, false)),
            vec![0x03]
        );
        assert_eq!(
            key(Key::Char('d'), Mods::new(false, false, true, false)),
            vec![0x04]
        );
        assert_eq!(
            key(Key::Char(' '), Mods::new(false, false, true, false)),
            vec![0x00]
        );
        assert_eq!(
            key(Key::Char('['), Mods::new(false, false, true, false)),
            vec![0x1b]
        );
        assert_eq!(
            key(Key::Char('?'), Mods::new(false, false, true, false)),
            vec![0x7f]
        );
    }

    #[test]
    fn enter_tab_backspace_escape() {
        assert_eq!(key(Key::Enter, Mods::NONE), b"\r");
        assert_eq!(key(Key::Tab, Mods::NONE), b"\t");
        assert_eq!(
            key(Key::Tab, Mods::new(true, false, false, false)),
            b"\x1b[Z"
        );
        assert_eq!(key(Key::Backspace, Mods::NONE), b"\x7f");
        assert_eq!(
            key(Key::Backspace, Mods::new(false, true, false, false)),
            vec![0x1b, 0x7f]
        );
        assert_eq!(key(Key::Escape, Mods::NONE), vec![0x1b]);
        assert_eq!(
            key(Key::Enter, Mods::new(false, true, false, false)),
            vec![0x1b, b'\r']
        );
    }

    #[test]
    fn arrows_follow_cursor_key_mode_and_modifiers() {
        assert_eq!(key(Key::Up, Mods::NONE), b"\x1b[A");
        let mut m = modes();
        m.app_cursor = true;
        assert_eq!(encode_key(Key::Up, Mods::NONE, &m).unwrap(), b"\x1bOA");
        assert_eq!(
            key(Key::Up, Mods::new(true, false, false, false)),
            b"\x1b[1;2A"
        );
        assert_eq!(
            key(Key::Right, Mods::new(false, false, true, false)),
            b"\x1b[1;5C"
        );
        assert_eq!(
            key(Key::Left, Mods::new(false, true, false, false)),
            b"\x1b[1;3D"
        );
    }

    #[test]
    fn navigation_and_function_keys() {
        assert_eq!(key(Key::PageUp, Mods::NONE), b"\x1b[5~");
        assert_eq!(key(Key::PageDown, Mods::NONE), b"\x1b[6~");
        assert_eq!(key(Key::Delete, Mods::NONE), b"\x1b[3~");
        assert_eq!(key(Key::Insert, Mods::NONE), b"\x1b[2~");
        assert_eq!(key(Key::Home, Mods::NONE), b"\x1b[H");
        assert_eq!(
            key(Key::End, Mods::new(false, false, true, false)),
            b"\x1b[1;5F"
        );
        assert_eq!(key(Key::F(1), Mods::NONE), b"\x1bOP");
        assert_eq!(key(Key::F(4), Mods::NONE), b"\x1bOS");
        assert_eq!(key(Key::F(5), Mods::NONE), b"\x1b[15~");
        assert_eq!(key(Key::F(12), Mods::NONE), b"\x1b[24~");
        assert_eq!(
            key(Key::F(3), Mods::new(true, false, false, false)),
            b"\x1b[1;2R"
        );
        assert_eq!(
            key(Key::F(12), Mods::new(false, false, true, false)),
            b"\x1b[24;5~"
        );
    }

    #[test]
    fn kitty_keyboard_disambiguates_modified_keys() {
        let mut m = modes();
        m.kitty_keyboard = 1;
        assert_eq!(
            encode_key(Key::Char('c'), Mods::new(false, false, true, false), &m).unwrap(),
            b"\x1b[99;5u"
        );
        assert_eq!(
            encode_key(Key::Char('a'), Mods::new(false, false, false, false), &m).unwrap(),
            b"a"
        );
        assert_eq!(encode_key(Key::Up, Mods::NONE, &m).unwrap(), b"\x1b[A");
        assert_eq!(
            encode_key(Key::Enter, Mods::new(true, false, false, false), &m).unwrap(),
            b"\x1b[13;2u"
        );
        assert_eq!(
            encode_key(Key::Escape, Mods::new(false, false, true, false), &m).unwrap(),
            b"\x1b[27;5u"
        );
    }

    #[test]
    fn paste_wraps_in_bracketed_markers_when_enabled() {
        assert_eq!(encode_paste("a\nb", false), b"a\rb");
        assert_eq!(encode_paste("a\nb", true), b"\x1b[200~a\rb\x1b[201~");
        assert_eq!(encode_paste("x\x1b[201~y", true), b"\x1b[200~xy\x1b[201~");
        assert_eq!(encode_paste("a\r\nb", true), b"\x1b[200~a\rb\x1b[201~");
    }

    #[test]
    fn mouse_modes_gate_mouse_encoding() {
        let mut m = modes();
        m.mouse = MouseMode::None;
        assert!(crate::mouse::encode_mouse(
            crate::mouse::MouseEventKind::Press,
            crate::mouse::MouseButton::Left,
            0,
            0,
            Mods::NONE,
            &m
        )
        .is_none());
    }
}
