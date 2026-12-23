//! Mapping winit key/modifier state onto app commands and terminal keys.

use hivefield_term::{Key, Mods};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};

use crate::commands::Command;

/// Global shortcut (independent of terminal routing). Returns `None` if the
/// chord is not a hiveField shortcut and should go to the shell.
pub fn shortcut(key: &WKey, mods: ModifiersState) -> Option<Command> {
    let ctrl_shift = mods.control_key() && mods.shift_key();
    let ctrl = mods.control_key();
    // F1 works anywhere.
    if let WKey::Named(NamedKey::F1) = key {
        if !ctrl && !mods.alt_key() {
            return Some(Command::Help);
        }
    }
    if ctrl_shift && !mods.alt_key() {
        match key {
            WKey::Character(s) => {
                let c = s.chars().next()?.to_ascii_lowercase();
                return match c {
                    't' => Some(Command::NewTab),
                    'n' => Some(Command::NewWindow),
                    'w' => Some(Command::ClosePane),
                    'd' => Some(Command::SplitRight),
                    'e' => Some(Command::SplitDown),
                    'a' => Some(Command::BalancePanes),
                    'm' => Some(Command::MaximizePane),
                    'c' => Some(Command::Copy),
                    'v' => Some(Command::Paste),
                    'f' => Some(Command::Find),
                    'g' => Some(Command::Git),
                    'o' => Some(Command::OpenDirectory),
                    'x' => Some(Command::Files),
                    'b' => Some(Command::Broadcast),
                    'u' => Some(Command::Todo),
                    's' => Some(Command::SpecialKeys),
                    'l' => Some(Command::Sidebar),
                    'r' => Some(Command::RenameTab),
                    'p' => Some(Command::Palette),
                    ',' | '<' => Some(Command::Settings),
                    'k' => Some(Command::NextTheme),
                    'q' => Some(Command::Quit),
                    '+' | '=' => Some(Command::ZoomIn),
                    '-' | '_' => Some(Command::ZoomOut),
                    '0' => Some(Command::ZoomReset),
                    _ => None,
                };
            }
            WKey::Named(NamedKey::Tab) => return Some(Command::PrevTab),
            WKey::Named(NamedKey::PageUp) => return Some(Command::PrevTab),
            WKey::Named(NamedKey::PageDown) => return Some(Command::NextTab),
            WKey::Named(NamedKey::Home) => return Some(Command::ScrollTop),
            WKey::Named(NamedKey::End) => return Some(Command::ScrollBottom),
            WKey::Named(NamedKey::ArrowUp) => return Some(Command::PrevPrompt),
            WKey::Named(NamedKey::ArrowDown) => return Some(Command::NextPrompt),
            _ => {}
        }
    }
    // Ctrl+Tab (no shift) cycles tabs; Ctrl+1..9/0 switch workspace slots.
    if ctrl && !mods.shift_key() && !mods.alt_key() {
        if let WKey::Named(NamedKey::Tab) = key {
            return Some(Command::NextTab);
        }
        if let WKey::Character(s) = key {
            let mut chars = s.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if let Some(digit) = c.to_digit(10) {
                    return Some(Command::Workspace(if digit == 0 { 10 } else { digit as u8 }));
                }
                if c.eq_ignore_ascii_case(&'v') {
                    return Some(Command::Paste);
                }
            }
        }
    }
    if ctrl && mods.alt_key() && !mods.shift_key() {
        // no extra bindings
    }
    None
}

/// Convert a winit key event into a terminal key + modifiers.
pub fn to_terminal_key(key: &WKey, mods: ModifiersState) -> Option<(Key, Mods)> {
    let m = Mods::new(mods.shift_key(), mods.alt_key(), mods.control_key(), mods.super_key());
    match key {
        WKey::Named(named) => {
            let k = match named {
                NamedKey::Enter => Key::Enter,
                NamedKey::Tab => Key::Tab,
                NamedKey::Backspace => Key::Backspace,
                NamedKey::Escape => Key::Escape,
                NamedKey::ArrowUp => Key::Up,
                NamedKey::ArrowDown => Key::Down,
                NamedKey::ArrowLeft => Key::Left,
                NamedKey::ArrowRight => Key::Right,
                NamedKey::Home => Key::Home,
                NamedKey::End => Key::End,
                NamedKey::PageUp => Key::PageUp,
                NamedKey::PageDown => Key::PageDown,
                NamedKey::Insert => Key::Insert,
                NamedKey::Delete => Key::Delete,
                NamedKey::Space => Key::Char(' '),
                NamedKey::F1 => Key::F(1),
                NamedKey::F2 => Key::F(2),
                NamedKey::F3 => Key::F(3),
                NamedKey::F4 => Key::F(4),
                NamedKey::F5 => Key::F(5),
                NamedKey::F6 => Key::F(6),
                NamedKey::F7 => Key::F(7),
                NamedKey::F8 => Key::F(8),
                NamedKey::F9 => Key::F(9),
                NamedKey::F10 => Key::F(10),
                NamedKey::F11 => Key::F(11),
                NamedKey::F12 => Key::F(12),
                _ => return None,
            };
            // Shift+Tab is encoded as BackTab by dropping shift from the mods
            // and using the dedicated key.
            if let (Key::Tab, true) = (k, mods.shift_key()) {
                return Some((Key::BackTab, Mods::new(false, m.alt, m.ctrl, m.super_key)));
            }
            Some((k, m))
        }
        WKey::Character(s) => {
            let c = s.chars().next()?;
            // Shift is already reflected in the produced character.
            Some((Key::Char(c), Mods::new(false, mods.alt_key(), mods.control_key(), mods.super_key())))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::SmolStr;

    fn ch(s: &str) -> WKey {
        WKey::Character(SmolStr::new(s))
    }

    fn ctrl_shift() -> ModifiersState {
        ModifiersState::CONTROL | ModifiersState::SHIFT
    }

    #[test]
    fn ctrl_shift_shortcuts_map_to_commands() {
        assert_eq!(shortcut(&ch("T"), ctrl_shift()), Some(Command::NewTab));
        assert_eq!(shortcut(&ch("n"), ctrl_shift()), Some(Command::NewWindow));
        assert_eq!(shortcut(&ch("d"), ctrl_shift()), Some(Command::SplitRight));
        assert_eq!(shortcut(&ch("E"), ctrl_shift()), Some(Command::SplitDown));
        assert_eq!(shortcut(&ch("a"), ctrl_shift()), Some(Command::BalancePanes));
        assert_eq!(shortcut(&ch("m"), ctrl_shift()), Some(Command::MaximizePane));
        assert_eq!(shortcut(&ch("M"), ctrl_shift()), Some(Command::MaximizePane));
        assert_eq!(shortcut(&ch("w"), ctrl_shift()), Some(Command::ClosePane));
        assert_eq!(shortcut(&ch("P"), ctrl_shift()), Some(Command::Palette));
        assert_eq!(shortcut(&ch(","), ctrl_shift()), Some(Command::Settings));
        // Ctrl+Shift+, produces '<' on a US layout.
        assert_eq!(shortcut(&ch("<"), ctrl_shift()), Some(Command::Settings));
        assert_eq!(shortcut(&ch("f"), ctrl_shift()), Some(Command::Find));
        assert_eq!(shortcut(&ch("G"), ctrl_shift()), Some(Command::Git));
        assert_eq!(shortcut(&ch("O"), ctrl_shift()), Some(Command::OpenDirectory));
        assert_eq!(shortcut(&ch("X"), ctrl_shift()), Some(Command::Files));
        assert_eq!(shortcut(&ch("b"), ctrl_shift()), Some(Command::Broadcast));
        assert_eq!(shortcut(&ch("U"), ctrl_shift()), Some(Command::Todo));
        assert_eq!(shortcut(&ch("S"), ctrl_shift()), Some(Command::SpecialKeys));
        assert_eq!(shortcut(&ch("R"), ctrl_shift()), Some(Command::RenameTab));
        assert_eq!(shortcut(&ch("L"), ctrl_shift()), Some(Command::Sidebar));
        assert_eq!(shortcut(&ch("C"), ctrl_shift()), Some(Command::Copy));
        assert_eq!(shortcut(&ch("v"), ctrl_shift()), Some(Command::Paste));
        assert_eq!(shortcut(&ch("K"), ctrl_shift()), Some(Command::NextTheme));
        assert_eq!(shortcut(&ch("="), ctrl_shift()), Some(Command::ZoomIn));
        assert_eq!(shortcut(&ch("+"), ctrl_shift()), Some(Command::ZoomIn));
        assert_eq!(shortcut(&ch("_"), ctrl_shift()), Some(Command::ZoomOut));
        assert_eq!(shortcut(&ch("0"), ctrl_shift()), Some(Command::ZoomReset));
        assert_eq!(shortcut(&ch("Q"), ctrl_shift()), Some(Command::Quit));
    }

    #[test]
    fn named_key_shortcuts() {
        assert_eq!(shortcut(&WKey::Named(NamedKey::Tab), ModifiersState::CONTROL), Some(Command::NextTab));
        for (key, slot) in [("1", 1), ("5", 5), ("9", 9), ("0", 10)] {
            assert_eq!(shortcut(&ch(key), ModifiersState::CONTROL), Some(Command::Workspace(slot)));
        }
        // Ctrl+Shift+digit is not a workspace switch.
        assert_eq!(shortcut(&ch("1"), ctrl_shift()), None);
        // Plain Ctrl+V also pastes; Shift and Alt variants do not.
        assert_eq!(shortcut(&ch("v"), ModifiersState::CONTROL), Some(Command::Paste));
        assert_eq!(shortcut(&ch("V"), ModifiersState::CONTROL), Some(Command::Paste));
        assert_eq!(shortcut(&ch("v"), ModifiersState::CONTROL | ModifiersState::ALT), None);
        // Multi-character key events don't match.
        assert_eq!(shortcut(&ch("12"), ModifiersState::CONTROL), None);
        assert_eq!(shortcut(&WKey::Named(NamedKey::Tab), ctrl_shift()), Some(Command::PrevTab));
        assert_eq!(shortcut(&WKey::Named(NamedKey::PageUp), ctrl_shift()), Some(Command::PrevTab));
        assert_eq!(shortcut(&WKey::Named(NamedKey::PageDown), ctrl_shift()), Some(Command::NextTab));
        assert_eq!(shortcut(&WKey::Named(NamedKey::Home), ctrl_shift()), Some(Command::ScrollTop));
        assert_eq!(shortcut(&WKey::Named(NamedKey::End), ctrl_shift()), Some(Command::ScrollBottom));
        assert_eq!(shortcut(&WKey::Named(NamedKey::ArrowUp), ctrl_shift()), Some(Command::PrevPrompt));
        assert_eq!(shortcut(&WKey::Named(NamedKey::ArrowDown), ctrl_shift()), Some(Command::NextPrompt));
        assert_eq!(shortcut(&WKey::Named(NamedKey::F1), ModifiersState::empty()), Some(Command::Help));
    }

    #[test]
    fn plain_keys_and_ctrl_letters_are_not_shortcuts() {
        assert_eq!(shortcut(&ch("c"), ModifiersState::CONTROL), None);
        assert_eq!(shortcut(&ch("t"), ModifiersState::empty()), None);
        assert_eq!(shortcut(&ch("t"), ModifiersState::ALT), None);
        assert_eq!(shortcut(&WKey::Named(NamedKey::Enter), ModifiersState::empty()), None);
        assert_eq!(shortcut(&ch("t"), ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SHIFT), None);
    }

    #[test]
    fn terminal_keys_cover_named_keys_and_characters() {
        let none = ModifiersState::empty();
        assert_eq!(to_terminal_key(&WKey::Named(NamedKey::Enter), none), Some((Key::Enter, Mods::NONE)));
        assert_eq!(to_terminal_key(&WKey::Named(NamedKey::ArrowUp), none), Some((Key::Up, Mods::NONE)));
        assert_eq!(to_terminal_key(&WKey::Named(NamedKey::F5), none), Some((Key::F(5), Mods::NONE)));
        assert_eq!(to_terminal_key(&ch("a"), none), Some((Key::Char('a'), Mods::NONE)));
        assert_eq!(to_terminal_key(&WKey::Named(NamedKey::Space), none), Some((Key::Char(' '), Mods::NONE)));
        assert_eq!(to_terminal_key(&WKey::Named(NamedKey::Fn), none), None);
        assert_eq!(to_terminal_key(&WKey::Dead(None), none), None);
    }

    #[test]
    fn modifiers_are_preserved_and_shift_tab_becomes_backtab() {
        let ctrl = ModifiersState::CONTROL;
        let (k, m) = to_terminal_key(&ch("c"), ctrl).unwrap();
        assert_eq!((k, m), (Key::Char('c'), Mods { shift: false, alt: false, ctrl: true, super_key: false }));
        let (k, m) = to_terminal_key(&WKey::Named(NamedKey::Tab), ctrl | ModifiersState::SHIFT).unwrap();
        assert_eq!(k, Key::BackTab);
        assert_eq!(m, Mods { shift: false, alt: false, ctrl: true, super_key: false });
        // Shift is baked into the character, not the modifier set.
        let (k, m) = to_terminal_key(&ch("A"), ModifiersState::SHIFT).unwrap();
        assert_eq!((k, m), (Key::Char('A'), Mods::NONE));
    }
}
