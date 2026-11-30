//! Translate crossterm key events into the byte sequences a shell expects.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Encode a key press for the PTY. `app_cursor` selects the DECCKM variants
/// (`ESC O A` instead of `ESC [ A`), matching what full-screen programs ask
/// for with `CSI ?1h`.
pub fn key_to_bytes(key: KeyEvent, app_cursor: bool) -> Option<Vec<u8>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);

    let mut bytes = match key.code {
        KeyCode::Char(c) => {
            if ctrl {
                ctrl_byte(c)?
            } else {
                let mut buf = [0u8; 4];
                c.encode_utf8(&mut buf).as_bytes().to_vec()
            }
        }
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Esc => vec![0x1b],
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        KeyCode::Insert => b"\x1b[2~".to_vec(),
        KeyCode::Home => cursor_key(b'H', app_cursor, &[]),
        KeyCode::End => cursor_key(b'F', app_cursor, &[]),
        KeyCode::PageUp => b"\x1b[5~".to_vec(),
        KeyCode::PageDown => b"\x1b[6~".to_vec(),
        KeyCode::Up => arrow(b'A', shift, alt, app_cursor),
        KeyCode::Down => arrow(b'B', shift, alt, app_cursor),
        KeyCode::Right => arrow(b'C', shift, alt, app_cursor),
        KeyCode::Left => arrow(b'D', shift, alt, app_cursor),
        KeyCode::F(n) => function_key(n)?,
        KeyCode::Null => return None,
        _ => return None,
    };
    if alt
        && !matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Right | KeyCode::Left
        )
    {
        bytes.insert(0, 0x1b);
    }
    Some(bytes)
}

fn cursor_key(final_byte: u8, app_cursor: bool, prefix: &[u8]) -> Vec<u8> {
    if prefix.is_empty() && app_cursor {
        vec![0x1b, b'O', final_byte]
    } else if prefix.is_empty() {
        vec![0x1b, b'[', final_byte]
    } else {
        let mut out = b"\x1b[".to_vec();
        out.extend_from_slice(prefix);
        out.push(final_byte);
        out
    }
}

fn arrow(final_byte: u8, shift: bool, alt: bool, app_cursor: bool) -> Vec<u8> {
    let modifier = modifier_code(shift, alt);
    match modifier {
        None => cursor_key(final_byte, app_cursor, &[]),
        Some(code) => {
            let prefix = format!("1;{code}");
            cursor_key(final_byte, false, prefix.as_bytes())
        }
    }
}

fn modifier_code(shift: bool, alt: bool) -> Option<u8> {
    let code = 1 + (shift as u8) + 2 * (alt as u8);
    (code > 1).then_some(code)
}

fn ctrl_byte(c: char) -> Option<Vec<u8>> {
    let byte = match c {
        ' ' | '@' => 0x00,
        'a'..='z' => (c as u8) - b'a' + 1,
        'A'..='Z' => (c as u8) - b'A' + 1,
        '[' => 0x1b,
        '\\' => 0x1c,
        ']' => 0x1d,
        '^' => 0x1e,
        '_' => 0x1f,
        '?' => 0x7f,
        _ => return None,
    };
    Some(vec![byte])
}

fn function_key(n: u8) -> Option<Vec<u8>> {
    let bytes = match n {
        1 => b"\x1bOP".to_vec(),
        2 => b"\x1bOQ".to_vec(),
        3 => b"\x1bOR".to_vec(),
        4 => b"\x1bOS".to_vec(),
        5 => b"\x1b[15~".to_vec(),
        6 => b"\x1b[17~".to_vec(),
        7 => b"\x1b[18~".to_vec(),
        8 => b"\x1b[19~".to_vec(),
        9 => b"\x1b[20~".to_vec(),
        10 => b"\x1b[21~".to_vec(),
        11 => b"\x1b[23~".to_vec(),
        12 => b"\x1b[24~".to_vec(),
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn plain_and_control_chars() {
        assert_eq!(
            key_to_bytes(key(KeyCode::Char('x'), KeyModifiers::NONE), false),
            Some(b"x".to_vec())
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Char('c'), KeyModifiers::CONTROL), false),
            Some(vec![3])
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Char(' '), KeyModifiers::CONTROL), false),
            Some(vec![0])
        );
    }

    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(
            key_to_bytes(key(KeyCode::Char('b'), KeyModifiers::ALT), false),
            Some(b"\x1bb".to_vec())
        );
    }

    #[test]
    fn arrows_follow_cursor_mode() {
        assert_eq!(
            key_to_bytes(key(KeyCode::Up, KeyModifiers::NONE), false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Up, KeyModifiers::NONE), true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Right, KeyModifiers::SHIFT), false),
            Some(b"\x1b[1;2C".to_vec())
        );
    }

    #[test]
    fn editing_and_function_keys() {
        assert_eq!(
            key_to_bytes(key(KeyCode::Backspace, KeyModifiers::NONE), false),
            Some(vec![0x7f])
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::Delete, KeyModifiers::NONE), false),
            Some(b"\x1b[3~".to_vec())
        );
        assert_eq!(
            key_to_bytes(key(KeyCode::F(5), KeyModifiers::NONE), false),
            Some(b"\x1b[15~".to_vec())
        );
    }
}
