//! Persisted native-app settings (theme, zoom, font) under the user's config
//! directory. Missing or corrupt files fall back to defaults instead of
//! failing startup.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Reverse-DNS application id shared by the Wayland `xdg_toplevel.app_id`,
/// the X11 `WM_CLASS` class, the Windows `AppUserModelID`, the Linux desktop
/// entry basename, and the macOS bundle identifier. Linux dictation tools
/// (such as Hex) resolve this to the desktop entry's executable to recognise
/// the focused app.
pub const APP_ID: &str = "dev.hivefield.terminal";
/// Short product name used in window titles and accessibility metadata.
pub const APP_NAME: &str = "hiveField";
/// Human-readable launcher name (desktop entry / macOS bundle display name).
pub const APP_DISPLAY_NAME: &str = "hiveField Terminal";
/// Executable basename, also used as the X11 `WM_CLASS` instance.
pub const BIN_NAME: &str = "hivefield";
/// Config/data directory (kept as the app id so existing installs upgrade
/// in place).
pub const APP_DIR: &str = APP_ID;
pub const DEFAULT_THEME: &str = "Hive Dark";
pub const MIN_ZOOM: f32 = 0.5;
pub const MAX_ZOOM: f32 = 3.0;
pub const MIN_FONT_PX: f32 = 6.0;
pub const MAX_FONT_PX: f32 = 48.0;
pub const DEFAULT_FONT_PX: f32 = 15.0;
pub const MIN_LINE_HEIGHT: f32 = 0.9;
pub const MAX_LINE_HEIGHT: f32 = 2.0;
pub const DEFAULT_LINE_HEIGHT: f32 = 1.3;
pub const BOLD_WEIGHTS: [u16; 3] = [600, 700, 800];
pub const DEFAULT_BOLD_WEIGHT: u16 = 700;
pub const MIN_OPACITY: f32 = 0.4;
pub const MAX_OPACITY: f32 = 1.0;
pub const DEFAULT_OPACITY: f32 = 1.0;
pub const DEFAULT_WORKTREE_BASE_DIR: &str = "/tmp";

/// Clamp the terminal background opacity into its supported range. Non-finite
/// values fall back to fully opaque.
pub fn clamp_opacity(opacity: f32) -> f32 {
    if !opacity.is_finite() {
        return DEFAULT_OPACITY;
    }
    opacity.clamp(MIN_OPACITY, MAX_OPACITY)
}

/// Clamp line height into its supported range; non-finite values fall back to
/// the default.
pub fn clamp_line_height(line_height: f32) -> f32 {
    if !line_height.is_finite() {
        return DEFAULT_LINE_HEIGHT;
    }
    line_height.clamp(MIN_LINE_HEIGHT, MAX_LINE_HEIGHT)
}

/// Step through the supported bold font weights (600 / 700 / 800).
pub fn cycle_bold_weight(current: u16, delta: i32) -> u16 {
    let cur = BOLD_WEIGHTS.iter().position(|w| *w == current).unwrap_or(1) as i32;
    BOLD_WEIGHTS[(cur + delta).rem_euclid(BOLD_WEIGHTS.len() as i32) as usize]
}

/// Effective alpha for the terminal background: the theme's own background
/// alpha scaled by the opacity setting.
pub fn effective_bg_alpha(base_alpha: f32, opacity: f32) -> f32 {
    let base = if base_alpha.is_finite() {
        base_alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    (base * clamp_opacity(opacity)).clamp(0.0, 1.0)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedSettings {
    pub theme: String,
    pub zoom: f32,
    pub font_family: Option<String>,
    pub font_size: f32,
    pub line_height: f32,
    pub bold_weight: u16,
    pub copy_on_select: bool,
    pub cursor_blink: bool,
    pub opacity: f32,
    pub ligatures: bool,
    /// Agent id launched for new tabs/fresh workspaces; `None` runs the shell.
    pub default_agent: Option<String>,
    /// Agent ids offered in the left sidebar; `None` shows every agent.
    /// The configured default agent is always shown even when omitted here.
    pub visible_agents: Option<Vec<String>>,
    /// Parent directory for auto-created agent worktrees (default `/tmp`).
    pub worktree_base_dir: String,
    /// Rebalance pane splits automatically when panes are split, closed or
    /// merged. Explicit "Balance panes" still works when disabled.
    pub auto_balance_panes: bool,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            theme: DEFAULT_THEME.to_string(),
            zoom: 1.0,
            font_family: None,
            font_size: DEFAULT_FONT_PX,
            line_height: DEFAULT_LINE_HEIGHT,
            bold_weight: DEFAULT_BOLD_WEIGHT,
            copy_on_select: true,
            cursor_blink: true,
            opacity: DEFAULT_OPACITY,
            ligatures: false,
            default_agent: None,
            visible_agents: None,
            worktree_base_dir: DEFAULT_WORKTREE_BASE_DIR.to_string(),
            auto_balance_panes: true,
        }
    }
}

impl PersistedSettings {
    /// Clamp loaded values into supported ranges so a hand-edited file can't
    /// produce an unusable UI.
    pub fn sanitized(mut self) -> Self {
        if !self.zoom.is_finite() || self.zoom < MIN_ZOOM || self.zoom > MAX_ZOOM {
            self.zoom = 1.0;
        }
        if !self.font_size.is_finite()
            || self.font_size < MIN_FONT_PX
            || self.font_size > MAX_FONT_PX
        {
            self.font_size = DEFAULT_FONT_PX;
        }
        if self.theme.trim().is_empty() {
            self.theme = DEFAULT_THEME.to_string();
        }
        if let Some(f) = &self.font_family {
            if f.trim().is_empty() {
                self.font_family = None;
            }
        }
        self.line_height = clamp_line_height(self.line_height);
        if !BOLD_WEIGHTS.contains(&self.bold_weight) {
            self.bold_weight = DEFAULT_BOLD_WEIGHT;
        }
        self.opacity = clamp_opacity(self.opacity);
        self.default_agent = self.default_agent.and_then(|id| {
            let id = id.trim();
            (!id.is_empty()).then(|| id.to_string())
        });
        self.visible_agents = self.visible_agents.map(|list| {
            let mut out = Vec::new();
            for id in list {
                let id = id.trim();
                if !id.is_empty() && !out.iter().any(|seen: &String| seen == id) {
                    out.push(id.to_string());
                }
            }
            out
        });
        self.worktree_base_dir = self.worktree_base_dir.trim().to_string();
        if self.worktree_base_dir.is_empty() {
            self.worktree_base_dir = DEFAULT_WORKTREE_BASE_DIR.to_string();
        }
        self
    }
}

/// `~/.config/dev.hivefield.terminal` (or the platform equivalent).
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join(APP_DIR))
}

pub fn settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("native-settings.json")
}

pub fn load_settings(config_dir: &Path) -> PersistedSettings {
    let path = settings_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<PersistedSettings>(&text) {
            Ok(s) => s.sanitized(),
            Err(e) => {
                log::warn!("ignoring unreadable settings at {}: {e}", path.display());
                PersistedSettings::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PersistedSettings::default(),
        Err(e) => {
            log::warn!("could not read settings at {}: {e}", path.display());
            PersistedSettings::default()
        }
    }
}

pub fn save_settings(config_dir: &Path, settings: &PersistedSettings) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let path = settings_path(config_dir);
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hivefield-cfg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_yields_defaults() {
        let dir = temp_dir("missing");
        assert_eq!(load_settings(&dir), PersistedSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrips_through_disk() {
        let dir = temp_dir("roundtrip");
        let settings = PersistedSettings {
            theme: "Nord".into(),
            zoom: 1.25,
            font_family: Some("Maple Mono NF".into()),
            font_size: 16.0,
            line_height: 1.5,
            bold_weight: 800,
            copy_on_select: false,
            cursor_blink: false,
            opacity: 0.8,
            ligatures: true,
            default_agent: Some("opencode".into()),
            visible_agents: Some(vec!["opencode".into(), "codex".into()]),
            worktree_base_dir: "/var/tmp/hivefield".into(),
            auto_balance_panes: false,
        };
        save_settings(&dir, &settings).unwrap();
        assert_eq!(load_settings(&dir), settings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_falls_back_to_defaults() {
        let dir = temp_dir("corrupt");
        std::fs::write(settings_path(&dir), "{ not json").unwrap();
        assert_eq!(load_settings(&dir), PersistedSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn out_of_range_values_are_sanitized() {
        let s = PersistedSettings {
            theme: "  ".into(),
            zoom: 99.0,
            font_family: Some(" ".into()),
            font_size: -3.0,
            line_height: 99.0,
            bold_weight: 123,
            copy_on_select: false,
            cursor_blink: false,
            opacity: 99.0,
            ligatures: false,
            default_agent: Some("  ".into()),
            visible_agents: Some(vec![
                " opencode ".into(),
                "".into(),
                "opencode".into(),
                "codex".into(),
            ]),
            worktree_base_dir: "  ".into(),
            ..PersistedSettings::default()
        }
        .sanitized();
        assert_eq!(
            s,
            PersistedSettings {
                line_height: MAX_LINE_HEIGHT,
                copy_on_select: false,
                cursor_blink: false,
                visible_agents: Some(vec!["opencode".into(), "codex".into()]),
                ..PersistedSettings::default()
            }
        );
        let s = PersistedSettings {
            theme: "Nord".into(),
            zoom: f32::NAN,
            font_family: None,
            font_size: 999.0,
            line_height: f32::NAN,
            bold_weight: 600,
            default_agent: Some(" codex ".into()),
            ..PersistedSettings::default()
        }
        .sanitized();
        assert_eq!(s.zoom, 1.0);
        assert_eq!(s.font_size, DEFAULT_FONT_PX);
        assert_eq!(s.line_height, DEFAULT_LINE_HEIGHT);
        assert_eq!(s.bold_weight, 600);
        assert_eq!(s.default_agent.as_deref(), Some("codex"));
        // Boundaries stay valid.
        let s = PersistedSettings {
            theme: "Nord".into(),
            zoom: 0.5,
            font_family: None,
            font_size: 48.0,
            line_height: 0.9,
            opacity: 0.4,
            ..PersistedSettings::default()
        }
        .sanitized();
        assert_eq!((s.zoom, s.font_size), (0.5, 48.0));
        assert_eq!((s.line_height, s.opacity), (0.9, 0.4));
    }

    #[test]
    fn partial_json_fills_missing_fields_with_defaults() {
        let dir = temp_dir("partial");
        std::fs::write(
            settings_path(&dir),
            r#"{ "theme": "Gruvbox Dark", "zoom": 1.5 }"#,
        )
        .unwrap();
        let s = load_settings(&dir);
        assert_eq!(s.theme, "Gruvbox Dark");
        assert_eq!(s.zoom, 1.5);
        assert_eq!(s.font_size, DEFAULT_FONT_PX);
        assert_eq!(s.font_family, None);
        assert_eq!(s.line_height, DEFAULT_LINE_HEIGHT);
        assert_eq!(s.bold_weight, DEFAULT_BOLD_WEIGHT);
        assert!(s.copy_on_select);
        assert!(s.cursor_blink);
        assert_eq!(s.opacity, DEFAULT_OPACITY);
        assert_eq!(s.default_agent, None);
        assert_eq!(s.visible_agents, None);
        assert_eq!(s.worktree_base_dir, DEFAULT_WORKTREE_BASE_DIR);
        assert!(s.auto_balance_panes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opacity_and_line_height_helpers_clamp() {
        assert_eq!(clamp_opacity(0.1), MIN_OPACITY);
        assert_eq!(clamp_opacity(1.5), MAX_OPACITY);
        assert_eq!(clamp_opacity(f32::NAN), DEFAULT_OPACITY);
        assert_eq!(clamp_opacity(f32::INFINITY), DEFAULT_OPACITY);
        assert_eq!(clamp_opacity(0.75), 0.75);
        assert_eq!(effective_bg_alpha(1.0, 0.5), 0.5);
        assert_eq!(effective_bg_alpha(0.8, 0.5), 0.4);
        assert_eq!(effective_bg_alpha(1.0, 0.1), MIN_OPACITY);
        assert_eq!(effective_bg_alpha(1.0, 5.0), 1.0);
        assert_eq!(effective_bg_alpha(1.0, f32::NAN), DEFAULT_OPACITY);
        assert_eq!(clamp_line_height(0.2), MIN_LINE_HEIGHT);
        assert_eq!(clamp_line_height(9.0), MAX_LINE_HEIGHT);
        assert_eq!(clamp_line_height(f32::NAN), DEFAULT_LINE_HEIGHT);
        assert_eq!(cycle_bold_weight(700, 1), 800);
        assert_eq!(cycle_bold_weight(800, 1), 600);
        assert_eq!(cycle_bold_weight(600, -1), 800);
        assert_eq!(cycle_bold_weight(700, -1), 600);
    }

    #[test]
    fn application_identity_is_reverse_dns_and_internally_consistent() {
        assert_eq!(APP_ID, "dev.hivefield.terminal");
        assert_eq!(APP_DIR, APP_ID);
        assert!(APP_ID.contains('.') && !APP_ID.contains(' '));
        assert_eq!(APP_NAME, "hiveField");
        assert_eq!(APP_DISPLAY_NAME, "hiveField Terminal");
        assert_eq!(BIN_NAME, "hivefield");
        // The Linux desktop entry id is the app id; no stale alias.
        assert_eq!(
            format!("{APP_ID}.desktop"),
            "dev.hivefield.terminal.desktop"
        );
    }
}
