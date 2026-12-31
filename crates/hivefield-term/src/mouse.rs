//! Mouse reporting encoders (X10, SGR 1006, UTF-8 1005).

use crate::input::Mods;
use crate::term::Modes;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    /// Button reported for motion with no button held (1003 mode).
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
    Press,
    Release,
    Motion,
}

fn button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::None => 3,
        MouseButton::WheelUp => 64,
        MouseButton::WheelDown => 65,
        MouseButton::WheelLeft => 66,
        MouseButton::WheelRight => 67,
    }
}

fn modifier_bits(mods: Mods) -> u8 {
    (mods.shift as u8) + (mods.alt as u8) * 2 + (mods.ctrl as u8) * 4
}

/// Encode one mouse event for the active reporting mode. `col`/`row` are
/// zero-based cell coordinates. Returns `None` when the program hasn't asked
/// for mouse reporting or the event isn't reportable in the active mode
/// (e.g. plain motion in 1000 mode).
pub fn encode_mouse(
    kind: MouseEventKind,
    button: MouseButton,
    col: usize,
    row: usize,
    mods: Mods,
    modes: &Modes,
) -> Option<Vec<u8>> {
    use crate::term::MouseMode;
    if modes.mouse == MouseMode::None {
        return None;
    }
    let wheel = matches!(
        button,
        MouseButton::WheelUp
            | MouseButton::WheelDown
            | MouseButton::WheelLeft
            | MouseButton::WheelRight
    );
    match kind {
        MouseEventKind::Motion => {
            let allowed = match modes.mouse {
                MouseMode::Motion => true,
                MouseMode::Drag => button != MouseButton::None,
                _ => false,
            };
            if !allowed {
                return None;
            }
        }
        MouseEventKind::Press | MouseEventKind::Release => {}
    }

    let mut code = button_code(button);
    if kind == MouseEventKind::Release && !modes.mouse_sgr {
        code = 3;
    }
    if kind == MouseEventKind::Motion {
        code |= 32;
    }
    code |= modifier_bits(mods);

    let x = col as u32 + 1;
    let y = row as u32 + 1;
    if modes.mouse_sgr {
        let final_byte = if kind == MouseEventKind::Release && !wheel {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{x};{y}{final_byte}").into_bytes());
    }

    // Legacy encoding: one byte per field offset by 32. Coordinates beyond
    // 222 wrap, matching xterm's X10 limit.
    let cb = 32 + code;
    let cx = 32 + (x.min(255)) as u8 as u32;
    let cy = 32 + (y.min(255)) as u8 as u32;
    if modes.mouse_utf8 {
        let mut out = Vec::from(b"\x1b[M".as_slice());
        for v in [cb as u32, cx, cy] {
            push_utf8(&mut out, v);
        }
        Some(out)
    } else {
        Some(vec![0x1b, b'[', b'M', cb, cx as u8, cy as u8])
    }
}

fn push_utf8(out: &mut Vec<u8>, v: u32) {
    if let Some(c) = char::from_u32(v) {
        let mut buf = [0u8; 4];
        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{Modes, MouseMode};

    fn sgr_modes() -> Modes {
        Modes {
            mouse: MouseMode::Click,
            mouse_sgr: true,
            ..Modes::default()
        }
    }

    #[test]
    fn no_reporting_when_mouse_mode_is_off() {
        let m = Modes::default();
        assert!(encode_mouse(
            MouseEventKind::Press,
            MouseButton::Left,
            1,
            1,
            Mods::NONE,
            &m
        )
        .is_none());
    }

    #[test]
    fn sgr_press_release_and_coordinates_are_one_based() {
        let m = sgr_modes();
        assert_eq!(
            encode_mouse(
                MouseEventKind::Press,
                MouseButton::Left,
                0,
                0,
                Mods::NONE,
                &m
            )
            .unwrap(),
            b"\x1b[<0;1;1M"
        );
        assert_eq!(
            encode_mouse(
                MouseEventKind::Release,
                MouseButton::Left,
                4,
                9,
                Mods::NONE,
                &m
            )
            .unwrap(),
            b"\x1b[<0;5;10m"
        );
        assert_eq!(
            encode_mouse(
                MouseEventKind::Press,
                MouseButton::Right,
                2,
                3,
                Mods::new(true, false, false, false),
                &m
            )
            .unwrap(),
            b"\x1b[<3;3;4M"
        );
        assert_eq!(
            encode_mouse(
                MouseEventKind::Press,
                MouseButton::WheelUp,
                0,
                0,
                Mods::NONE,
                &m
            )
            .unwrap(),
            b"\x1b[<64;1;1M"
        );
        assert_eq!(
            encode_mouse(
                MouseEventKind::Press,
                MouseButton::WheelDown,
                0,
                0,
                Mods::NONE,
                &m
            )
            .unwrap(),
            b"\x1b[<65;1;1M"
        );
    }

    #[test]
    fn legacy_x10_encoding() {
        let m = Modes {
            mouse: MouseMode::Click,
            ..Modes::default()
        };
        assert_eq!(
            encode_mouse(
                MouseEventKind::Press,
                MouseButton::Left,
                0,
                0,
                Mods::NONE,
                &m
            )
            .unwrap(),
            vec![0x1b, b'[', b'M', 32, 33, 33]
        );
        // Release always encodes as button 3 in legacy mode.
        assert_eq!(
            encode_mouse(
                MouseEventKind::Release,
                MouseButton::Left,
                1,
                1,
                Mods::NONE,
                &m
            )
            .unwrap(),
            vec![0x1b, b'[', b'M', 35, 34, 34]
        );
    }

    #[test]
    fn motion_is_only_reported_in_drag_or_motion_modes() {
        let mut m = sgr_modes();
        assert!(encode_mouse(
            MouseEventKind::Motion,
            MouseButton::Left,
            1,
            1,
            Mods::NONE,
            &m
        )
        .is_none());
        m.mouse = MouseMode::Drag;
        assert_eq!(
            encode_mouse(
                MouseEventKind::Motion,
                MouseButton::Left,
                1,
                1,
                Mods::NONE,
                &m
            )
            .unwrap(),
            b"\x1b[<32;2;2M"
        );
        assert!(encode_mouse(
            MouseEventKind::Motion,
            MouseButton::None,
            1,
            1,
            Mods::NONE,
            &m
        )
        .is_none());
        m.mouse = MouseMode::Motion;
        assert_eq!(
            encode_mouse(
                MouseEventKind::Motion,
                MouseButton::None,
                1,
                1,
                Mods::NONE,
                &m
            )
            .unwrap(),
            b"\x1b[<35;2;2M"
        );
    }

    #[test]
    fn wheel_is_reported_in_click_mode_without_release_semantics() {
        let m = sgr_modes();
        assert_eq!(
            encode_mouse(
                MouseEventKind::Press,
                MouseButton::WheelUp,
                0,
                0,
                Mods::NONE,
                &m
            )
            .unwrap(),
            b"\x1b[<64;1;1M"
        );
    }

    #[test]
    fn utf8_coordinates_use_utf8_bytes() {
        let m = Modes {
            mouse: MouseMode::Click,
            mouse_utf8: true,
            ..Modes::default()
        };
        // Coordinate 200 -> codepoint 232 -> UTF-8 C3 A8.
        let out = encode_mouse(
            MouseEventKind::Press,
            MouseButton::Left,
            199,
            0,
            Mods::NONE,
            &m,
        )
        .unwrap();
        assert_eq!(&out[..3], b"\x1b[M");
        assert_eq!(&out[3..], &[32, 0xC3, 0xA8, 33]);
    }
}
