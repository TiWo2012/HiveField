//! User-customizable keyboard shortcuts.
//!
//! Defaults come from [`Command::shortcut`] (plus the few built-in aliases
//! listed in [`default_chords`]). Overrides live in
//! `<config>/dev.hivefield.terminal/native-keybindings.json` as
//!
//! ```json
//! { "bindings": { "new_tab": "Ctrl+Alt+T", "close_pane": null } }
//! ```
//!
//! A string rebinds the command (replacing all of its defaults); `null` (or
//! an empty string) unbinds it. Unknown command ids, unknown chord names and
//! malformed files are skipped rather than failing startup. Custom bindings
//! take precedence over remaining defaults when chords collide.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::Value;
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};

use crate::commands::Command;

/// A non-character key that can be part of a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NamedToken {
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    Space,
    F(u8),
}

impl NamedToken {
    pub fn label(self) -> String {
        match self {
            NamedToken::Tab => "Tab".into(),
            NamedToken::Enter => "Enter".into(),
            NamedToken::Escape => "Esc".into(),
            NamedToken::Backspace => "Backspace".into(),
            NamedToken::Delete => "Delete".into(),
            NamedToken::Insert => "Insert".into(),
            NamedToken::Home => "Home".into(),
            NamedToken::End => "End".into(),
            NamedToken::PageUp => "PageUp".into(),
            NamedToken::PageDown => "PageDown".into(),
            NamedToken::Up => "Up".into(),
            NamedToken::Down => "Down".into(),
            NamedToken::Left => "Left".into(),
            NamedToken::Right => "Right".into(),
            NamedToken::Space => "Space".into(),
            NamedToken::F(n) => format!("F{n}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyToken {
    Char(char),
    Named(NamedToken),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyChord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_key: bool,
    pub key: KeyToken,
}

impl KeyChord {
    pub fn new(key: KeyToken) -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: false,
            super_key: false,
            key,
        }
    }

    pub fn with_mods(mut self, ctrl: bool, shift: bool, alt: bool, super_key: bool) -> Self {
        self.ctrl = ctrl;
        self.shift = shift;
        self.alt = alt;
        self.super_key = super_key;
        self
    }

    /// Whether this chord is a reasonable global shortcut to capture from the
    /// UI: it must involve Ctrl/Alt/Super or be a function key. This keeps a
    /// rebound command from stealing plain typing from terminals and forms.
    pub fn is_safe_binding(self) -> bool {
        self.ctrl
            || self.alt
            || self.super_key
            || matches!(self.key, KeyToken::Named(NamedToken::F(_)))
    }

    /// Parse a chord such as `Ctrl+Shift+T`, `F1`, `Ctrl+Shift+PageDown` or
    /// `Ctrl+Shift+,`. Modifier names are case-insensitive and synonyms like
    /// `Control`, `Cmd` and `Option` are accepted.
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        if input.is_empty() {
            return None;
        }
        // Handle a literal '+' key at the end of the chord ("Ctrl++").
        let (prefix, last_override) = if input == "+" || input == "++" {
            ("", Some("+"))
        } else if let Some(prefix) = input.strip_suffix("++") {
            (prefix, Some("+"))
        } else {
            (input, None)
        };
        let mut parts: Vec<&str> = if let Some(last) = last_override {
            let mut v: Vec<&str> = if prefix.is_empty() {
                Vec::new()
            } else {
                prefix.split('+').collect()
            };
            v.push(last);
            v
        } else {
            input.split('+').collect()
        };
        if parts.iter().any(|p| p.trim().is_empty()) {
            return None;
        }
        let key_text = parts.pop()?;
        let mut chord = KeyChord::new(parse_key(key_text)?);
        for part in parts {
            match part.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" | "option" | "opt" => chord.alt = true,
                "super" | "meta" | "cmd" | "command" | "win" | "windows" => chord.super_key = true,
                _ => return None,
            }
        }
        Some(chord)
    }

    /// Build a chord from a winit key event. Returns `None` for keys that
    /// cannot be represented (dead keys, unknown named keys, multi-character
    /// text input).
    pub fn from_winit(key: &WKey, mods: ModifiersState) -> Option<Self> {
        let key = match key {
            WKey::Named(named) => KeyToken::Named(named_to_token(*named)?),
            WKey::Character(s) => {
                let mut chars = s.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                if c == ' ' {
                    KeyToken::Named(NamedToken::Space)
                } else {
                    KeyToken::Char(normalize_char(c))
                }
            }
            _ => return None,
        };
        Some(KeyChord::new(key).with_mods(
            mods.control_key(),
            mods.shift_key(),
            mods.alt_key(),
            mods.super_key(),
        ))
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            write!(f, "Ctrl+")?;
        }
        if self.shift {
            write!(f, "Shift+")?;
        }
        if self.alt {
            write!(f, "Alt+")?;
        }
        if self.super_key {
            write!(f, "Super+")?;
        }
        match self.key {
            KeyToken::Named(named) => write!(f, "{}", named.label()),
            KeyToken::Char(c) => {
                if c.is_ascii_lowercase() {
                    write!(f, "{}", c.to_ascii_uppercase())
                } else {
                    write!(f, "{c}")
                }
            }
        }
    }
}

fn normalize_char(c: char) -> char {
    match c {
        '<' => ',',
        '_' => '-',
        '+' => '=',
        '\r' | '\n' => ' ',
        c if c.is_ascii_uppercase() => c.to_ascii_lowercase(),
        c => c,
    }
}

fn named_to_token(named: NamedKey) -> Option<NamedToken> {
    Some(match named {
        NamedKey::Tab => NamedToken::Tab,
        NamedKey::Enter => NamedToken::Enter,
        NamedKey::Escape => NamedToken::Escape,
        NamedKey::Backspace => NamedToken::Backspace,
        NamedKey::Delete => NamedToken::Delete,
        NamedKey::Insert => NamedToken::Insert,
        NamedKey::Home => NamedToken::Home,
        NamedKey::End => NamedToken::End,
        NamedKey::PageUp => NamedToken::PageUp,
        NamedKey::PageDown => NamedToken::PageDown,
        NamedKey::ArrowUp => NamedToken::Up,
        NamedKey::ArrowDown => NamedToken::Down,
        NamedKey::ArrowLeft => NamedToken::Left,
        NamedKey::ArrowRight => NamedToken::Right,
        NamedKey::Space => NamedToken::Space,
        NamedKey::F1 => NamedToken::F(1),
        NamedKey::F2 => NamedToken::F(2),
        NamedKey::F3 => NamedToken::F(3),
        NamedKey::F4 => NamedToken::F(4),
        NamedKey::F5 => NamedToken::F(5),
        NamedKey::F6 => NamedToken::F(6),
        NamedKey::F7 => NamedToken::F(7),
        NamedKey::F8 => NamedToken::F(8),
        NamedKey::F9 => NamedToken::F(9),
        NamedKey::F10 => NamedToken::F(10),
        NamedKey::F11 => NamedToken::F(11),
        NamedKey::F12 => NamedToken::F(12),
        _ => return None,
    })
}

fn parse_key(text: &str) -> Option<KeyToken> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let named = match lower.as_str() {
        "tab" => Some(NamedToken::Tab),
        "enter" | "return" => Some(NamedToken::Enter),
        "esc" | "escape" => Some(NamedToken::Escape),
        "backspace" | "bksp" => Some(NamedToken::Backspace),
        "delete" | "del" => Some(NamedToken::Delete),
        "insert" | "ins" => Some(NamedToken::Insert),
        "home" => Some(NamedToken::Home),
        "end" => Some(NamedToken::End),
        "pageup" | "pgup" => Some(NamedToken::PageUp),
        "pagedown" | "pgdn" => Some(NamedToken::PageDown),
        "up" | "arrowup" => Some(NamedToken::Up),
        "down" | "arrowdown" => Some(NamedToken::Down),
        "left" | "arrowleft" => Some(NamedToken::Left),
        "right" | "arrowright" => Some(NamedToken::Right),
        "space" => Some(NamedToken::Space),
        _ => {
            if let Some(rest) = lower.strip_prefix('f') {
                if let Ok(n) = rest.parse::<u8>() {
                    if (1..=12).contains(&n) {
                        return Some(KeyToken::Named(NamedToken::F(n)));
                    }
                }
            }
            None
        }
    };
    if let Some(named) = named {
        return Some(KeyToken::Named(named));
    }
    let named_char = match lower.as_str() {
        "comma" => Some(','),
        "period" | "dot" => Some('.'),
        "slash" => Some('/'),
        "backslash" => Some('\\'),
        "minus" | "hyphen" => Some('-'),
        "equal" | "equals" => Some('='),
        "plus" => Some('='),
        "underscore" => Some('-'),
        "semicolon" => Some(';'),
        "quote" | "apostrophe" => Some('\''),
        "bracketleft" => Some('['),
        "bracketright" => Some(']'),
        "backquote" | "grave" => Some('`'),
        _ => None,
    };
    if let Some(c) = named_char {
        return Some(KeyToken::Char(c));
    }
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(KeyToken::Char(normalize_char(c)))
}

/// Default chords for a command: its primary shortcut plus built-in aliases.
pub fn default_chords(cmd: Command) -> Vec<KeyChord> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<KeyChord>, text: &str| {
        if let Some(chord) = KeyChord::parse(text) {
            if !out.contains(&chord) {
                out.push(chord);
            }
        }
    };
    push(&mut out, cmd.shortcut());
    match cmd {
        Command::Paste => push(&mut out, "Ctrl+V"),
        Command::PrevTab => push(&mut out, "Ctrl+Shift+PageUp"),
        Command::NextTab => push(&mut out, "Ctrl+Shift+PageDown"),
        // macOS convention: Cmd+, toggles Settings as well.
        Command::Settings => push(&mut out, "Super+,"),
        _ => {}
    }
    out
}

/// Saved keybinding overrides. An entry of `Some(None)` unbinds a command;
/// `Some(Some(chord))` replaces its default(s).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keybindings {
    overrides: BTreeMap<Command, Option<KeyChord>>,
}

impl Keybindings {
    #[allow(dead_code)]
    pub fn overrides(&self) -> &BTreeMap<Command, Option<KeyChord>> {
        &self.overrides
    }

    pub fn is_custom(&self, cmd: Command) -> bool {
        self.overrides.contains_key(&cmd)
    }

    pub fn is_unbound(&self, cmd: Command) -> bool {
        matches!(self.overrides.get(&cmd), Some(None))
    }

    #[allow(dead_code)]
    pub fn custom_chord(&self, cmd: Command) -> Option<KeyChord> {
        self.overrides.get(&cmd).and_then(|o| *o)
    }

    /// Resolved chords for a command (empty when it is unbound).
    pub fn chords(&self, cmd: Command) -> Vec<KeyChord> {
        match self.overrides.get(&cmd) {
            Some(Some(chord)) => vec![*chord],
            Some(None) => Vec::new(),
            None => default_chords(cmd),
        }
    }

    /// Human-readable binding for overlays and the palette. Multiple chords
    /// (defaults/aliases) are joined with ` / `; unbound commands are `(none)`.
    pub fn shortcut_text(&self, cmd: Command) -> String {
        let chords = self.chords(cmd);
        if chords.is_empty() {
            "(none)".to_string()
        } else {
            chords
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" / ")
        }
    }

    /// Plain shortcut text for the palette (empty when unbound, matching the
    /// old behavior of commands without a shortcut).
    pub fn palette_shortcut(&self, cmd: Command) -> String {
        self.chords(cmd)
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(" / ")
    }

    pub fn set(&mut self, cmd: Command, chord: Option<KeyChord>) {
        self.overrides.insert(cmd, chord);
    }

    #[allow(dead_code)]
    pub fn reset(&mut self, cmd: Command) {
        self.overrides.remove(&cmd);
    }

    pub fn reset_all(&mut self) {
        self.overrides.clear();
    }

    /// Find another command that already uses `chord` (for a conflict hint in
    /// the editor). The result excludes `cmd` itself and ignores commands
    /// whose default is shadowed by the override being edited.
    pub fn conflict(&self, cmd: Command, chord: KeyChord) -> Option<Command> {
        // Custom overrides win, so only an explicit binding on another
        // command stays in the way.
        for (other, binding) in &self.overrides {
            if *other != cmd {
                if let Some(bound) = binding {
                    if *bound == chord {
                        return Some(*other);
                    }
                }
            }
        }
        for other in Command::ALL {
            if *other == cmd || self.overrides.contains_key(other) {
                continue;
            }
            if default_chords(*other).contains(&chord) {
                return Some(*other);
            }
        }
        None
    }

    /// Resolve a chord to a command. Explicit custom bindings are checked
    /// before remaining defaults so rebinding a chord steals it cleanly.
    pub fn matches_chord(&self, chord: KeyChord) -> Option<Command> {
        for cmd in Command::ALL {
            if let Some(Some(bound)) = self.overrides.get(cmd) {
                if *bound == chord {
                    return Some(*cmd);
                }
            }
        }
        for cmd in Command::ALL {
            if self.overrides.contains_key(cmd) {
                continue;
            }
            if default_chords(*cmd).contains(&chord) {
                return Some(*cmd);
            }
        }
        None
    }

    pub fn resolve(&self, key: &WKey, mods: ModifiersState) -> Option<Command> {
        let chord = KeyChord::from_winit(key, mods)?;
        self.matches_chord(chord)
    }

    /// Tolerant JSON parser. Accepts both `{ "bindings": { ... } }` and a
    /// bare command-id map `{ "new_tab": "Ctrl+Alt+T" }`.
    pub fn parse(json: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(json) else {
            return Self::default();
        };
        let Some(object) = value.as_object() else {
            return Self::default();
        };
        let map = object
            .get("bindings")
            .and_then(Value::as_object)
            .unwrap_or(object);
        let mut out = Self::default();
        for (id, value) in map {
            let Some(cmd) = Command::from_id(id) else {
                log::warn!("ignoring keybinding for unknown command {id:?}");
                continue;
            };
            let binding = match value {
                Value::Null => Some(None),
                Value::String(text) if text.trim().is_empty() => Some(None),
                Value::String(text) => match KeyChord::parse(text) {
                    Some(chord) => Some(Some(chord)),
                    None => {
                        log::warn!("ignoring invalid key chord {text:?} for {id}");
                        None
                    }
                },
                _ => None,
            };
            if let Some(binding) = binding {
                out.overrides.insert(cmd, binding);
            }
        }
        out
    }

    /// Serialize as pretty JSON in the documented `bindings` shape.
    pub fn to_json(&self) -> String {
        let mut bindings = serde_json::Map::new();
        let mut entries: Vec<(String, Option<String>)> = self
            .overrides
            .iter()
            .map(|(cmd, binding)| (cmd.id().to_string(), binding.map(|c| c.to_string())))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, binding) in entries {
            bindings.insert(
                id,
                match binding {
                    Some(chord) => Value::String(chord),
                    None => Value::Null,
                },
            );
        }
        let mut root = serde_json::Map::new();
        root.insert("bindings".into(), Value::Object(bindings));
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_else(|_| "{}".into())
    }
}

pub fn keybindings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("native-keybindings.json")
}

pub fn load_keybindings(config_dir: &Path) -> Keybindings {
    let path = keybindings_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => Keybindings::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Keybindings::default(),
        Err(e) => {
            log::warn!("could not read keybindings at {}: {e}", path.display());
            Keybindings::default()
        }
    }
}

pub fn save_keybindings(config_dir: &Path, bindings: &Keybindings) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let path = keybindings_path(config_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{}\n", bindings.to_json()))?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::SmolStr;

    fn ch(s: &str) -> WKey {
        WKey::Character(SmolStr::new(s))
    }

    #[test]
    fn parses_and_formats_chords_roundtrip() {
        let cases = [
            (
                "Ctrl+Shift+T",
                "Ctrl+Shift+T",
                true,
                true,
                false,
                false,
                KeyToken::Char('t'),
            ),
            (
                "ctrl+alt+tab",
                "Ctrl+Alt+Tab",
                true,
                false,
                true,
                false,
                KeyToken::Named(NamedToken::Tab),
            ),
            (
                "F5",
                "F5",
                false,
                false,
                false,
                false,
                KeyToken::Named(NamedToken::F(5)),
            ),
            (
                "Ctrl+Shift+Up",
                "Ctrl+Shift+Up",
                true,
                true,
                false,
                false,
                KeyToken::Named(NamedToken::Up),
            ),
            (
                "Super+Space",
                "Super+Space",
                false,
                false,
                false,
                true,
                KeyToken::Named(NamedToken::Space),
            ),
            (
                "Ctrl+Shift+,",
                "Ctrl+Shift+,",
                true,
                true,
                false,
                false,
                KeyToken::Char(','),
            ),
            (
                "Ctrl++",
                "Ctrl+=",
                true,
                false,
                false,
                false,
                KeyToken::Char('='),
            ),
        ];
        for (input, text, ctrl, shift, alt, super_key, key) in cases {
            let chord = KeyChord::parse(input).unwrap_or_else(|| panic!("parse {input}"));
            assert_eq!(
                (
                    chord.ctrl,
                    chord.shift,
                    chord.alt,
                    chord.super_key,
                    chord.key
                ),
                (ctrl, shift, alt, super_key, key)
            );
            assert_eq!(chord.to_string(), text);
            assert_eq!(
                KeyChord::parse(&chord.to_string()),
                Some(chord),
                "roundtrip {input}"
            );
        }
        for bad in ["", "Ctrl+", "Hyper+A", "Ctrl+NotAKey", "F13", "Ctrl+A+B"] {
            assert!(KeyChord::parse(bad).is_none(), "expected invalid {bad:?}");
        }
    }

    #[test]
    fn chord_matching_maps_shifted_punctuation_and_rejects_multi_char() {
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let settings = KeyChord::parse("Ctrl+Shift+,").unwrap();
        assert_eq!(KeyChord::from_winit(&ch(","), ctrl_shift), Some(settings));
        assert_eq!(KeyChord::from_winit(&ch("<"), ctrl_shift), Some(settings));
        assert_eq!(
            KeyChord::from_winit(&ch("12"), ModifiersState::CONTROL),
            None
        );
        assert_eq!(
            KeyChord::from_winit(&WKey::Dead(None), ModifiersState::empty()),
            None
        );
        assert_eq!(
            KeyChord::from_winit(&WKey::Named(NamedKey::ArrowUp), ctrl_shift)
                .unwrap()
                .key,
            KeyToken::Named(NamedToken::Up)
        );
        assert!(!KeyChord::parse("Shift+T").unwrap().is_safe_binding());
        assert!(!KeyChord::parse("A").unwrap().is_safe_binding());
        assert!(KeyChord::parse("F1").unwrap().is_safe_binding());
        assert!(KeyChord::parse("Ctrl+A").unwrap().is_safe_binding());
    }

    #[test]
    fn defaults_cover_every_default_shortcut_and_aliases() {
        for cmd in Command::ALL {
            let expected = !cmd.shortcut().is_empty();
            assert_eq!(!default_chords(*cmd).is_empty(), expected, "{cmd:?}");
        }
        let kb = Keybindings::default();
        assert_eq!(
            kb.resolve(&ch("T"), ModifiersState::CONTROL | ModifiersState::SHIFT),
            Some(Command::NewTab)
        );
        assert_eq!(
            kb.resolve(&ch("<"), ModifiersState::CONTROL | ModifiersState::SHIFT),
            Some(Command::Settings)
        );
        assert_eq!(
            kb.resolve(&ch(","), ModifiersState::SUPER),
            Some(Command::Settings)
        );
        assert_eq!(
            kb.resolve(&ch("+"), ModifiersState::CONTROL | ModifiersState::SHIFT),
            Some(Command::ZoomIn)
        );
        assert_eq!(
            kb.resolve(&ch("v"), ModifiersState::CONTROL),
            Some(Command::Paste)
        );
        assert_eq!(
            kb.resolve(&ch("v"), ModifiersState::CONTROL | ModifiersState::SHIFT),
            Some(Command::Paste)
        );
        assert_eq!(
            kb.resolve(
                &WKey::Named(NamedKey::PageUp),
                ModifiersState::CONTROL | ModifiersState::SHIFT
            ),
            Some(Command::PrevTab)
        );
        assert_eq!(
            kb.resolve(
                &WKey::Named(NamedKey::PageDown),
                ModifiersState::CONTROL | ModifiersState::SHIFT
            ),
            Some(Command::NextTab)
        );
        assert_eq!(
            kb.resolve(&WKey::Named(NamedKey::Tab), ModifiersState::CONTROL),
            Some(Command::NextTab)
        );
        assert_eq!(
            kb.resolve(&WKey::Named(NamedKey::F1), ModifiersState::empty()),
            Some(Command::Help)
        );
        assert_eq!(kb.resolve(&ch("c"), ModifiersState::CONTROL), None);
    }

    #[test]
    fn overrides_rebind_unbind_and_steal_conflicting_defaults() {
        let mut kb = Keybindings::default();
        let custom = KeyChord::parse("Ctrl+Alt+T").unwrap();
        kb.set(Command::NewTab, Some(custom));
        assert!(kb.is_custom(Command::NewTab));
        assert_eq!(
            kb.resolve(&ch("t"), ModifiersState::CONTROL | ModifiersState::ALT),
            Some(Command::NewTab)
        );
        assert_eq!(
            kb.resolve(&ch("t"), ModifiersState::CONTROL | ModifiersState::SHIFT),
            None
        );
        // Rebinding Close Pane onto New Tab's old chord steals it from New Tab.
        let steal = KeyChord::parse("Ctrl+Shift+T").unwrap();
        kb.set(Command::ClosePane, Some(steal));
        assert_eq!(
            kb.resolve(&ch("T"), ModifiersState::CONTROL | ModifiersState::SHIFT),
            Some(Command::ClosePane)
        );
        // Unbind a default.
        kb.set(Command::Quit, None);
        assert_eq!(
            kb.resolve(&ch("q"), ModifiersState::CONTROL | ModifiersState::SHIFT),
            None
        );
        assert_eq!(kb.shortcut_text(Command::Quit), "(none)");
        assert_eq!(kb.palette_shortcut(Command::Quit), "");
        // Rebinding Paste drops its Ctrl+V alias but keeps only the new chord.
        let paste = KeyChord::parse("Ctrl+Alt+V").unwrap();
        kb.set(Command::Paste, Some(paste));
        assert_eq!(kb.chords(Command::Paste), vec![paste]);
        assert_eq!(kb.resolve(&ch("v"), ModifiersState::CONTROL), None);
        assert_eq!(
            kb.resolve(&ch("v"), ModifiersState::CONTROL | ModifiersState::ALT),
            Some(Command::Paste)
        );
        // Reset restores defaults.
        kb.reset(Command::NewTab);
        assert!(!kb.is_custom(Command::NewTab));
        kb.reset_all();
        assert_eq!(kb, Keybindings::default());
    }

    #[test]
    fn conflict_reports_other_command() {
        let mut kb = Keybindings::default();
        let chord = KeyChord::parse("Ctrl+V").unwrap();
        assert_eq!(kb.conflict(Command::NewTab, chord), Some(Command::Paste));
        assert_eq!(kb.conflict(Command::Paste, chord), None);
        let custom = KeyChord::parse("Ctrl+Alt+P").unwrap();
        kb.set(Command::NewTab, Some(custom));
        assert_eq!(kb.conflict(Command::Copy, custom), Some(Command::NewTab));
    }

    #[test]
    fn parse_and_save_roundtrip_and_tolerate_bad_entries() {
        let json = r#"{
            "bindings": {
                "new_tab": "Ctrl+Alt+T",
                "close_pane": null,
                "paste": "",
                "quit": "NotAChord",
                "no_such_command": "Ctrl+Alt+X",
                "next_tab": 42
            }
        }"#;
        let kb = Keybindings::parse(json);
        assert_eq!(
            kb.custom_chord(Command::NewTab),
            KeyChord::parse("Ctrl+Alt+T")
        );
        assert!(kb.is_unbound(Command::ClosePane));
        assert!(kb.is_unbound(Command::Paste));
        assert!(!kb.is_custom(Command::Quit));
        assert!(!kb.is_custom(Command::NextTab));
        assert_eq!(kb.overrides().len(), 3);
        // Bare map form is accepted too.
        let bare = Keybindings::parse(r#"{"split_right": "Ctrl+Alt+D"}"#);
        assert_eq!(
            bare.custom_chord(Command::SplitRight),
            KeyChord::parse("Ctrl+Alt+D")
        );
        assert_eq!(Keybindings::parse("not json"), Keybindings::default());
        assert_eq!(Keybindings::parse("[]"), Keybindings::default());
        let dir =
            std::env::temp_dir().join(format!("hivefield-keybindings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        save_keybindings(&dir, &kb).unwrap();
        let loaded = load_keybindings(&dir);
        assert_eq!(loaded, kb);
        // The saved JSON is valid and uses the documented shape.
        let saved = std::fs::read_to_string(keybindings_path(&dir)).unwrap();
        let value: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(value["bindings"]["new_tab"], "Ctrl+Alt+T");
        assert!(value["bindings"]["close_pane"].is_null());
        std::fs::write(keybindings_path(&dir), "{broken").unwrap();
        assert_eq!(load_keybindings(&dir), Keybindings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
