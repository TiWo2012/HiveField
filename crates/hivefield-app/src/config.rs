//! Persisted native-app settings (theme, zoom, font) under the user's config
//! directory. Missing or corrupt files fall back to defaults instead of
//! failing startup.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const APP_DIR: &str = "dev.hivefield.terminal";
pub const DEFAULT_THEME: &str = "Hive Dark";
pub const MIN_ZOOM: f32 = 0.5;
pub const MAX_ZOOM: f32 = 3.0;
pub const MIN_FONT_PX: f32 = 6.0;
pub const MAX_FONT_PX: f32 = 48.0;
pub const DEFAULT_FONT_PX: f32 = 15.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedSettings {
    pub theme: String,
    pub zoom: f32,
    pub font_family: Option<String>,
    pub font_size: f32,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self { theme: DEFAULT_THEME.to_string(), zoom: 1.0, font_family: None, font_size: DEFAULT_FONT_PX }
    }
}

impl PersistedSettings {
    /// Clamp loaded values into supported ranges so a hand-edited file can't
    /// produce an unusable UI.
    pub fn sanitized(mut self) -> Self {
        if !self.zoom.is_finite() || self.zoom < MIN_ZOOM || self.zoom > MAX_ZOOM {
            self.zoom = 1.0;
        }
        if !self.font_size.is_finite() || self.font_size < MIN_FONT_PX || self.font_size > MAX_FONT_PX {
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
        let s = PersistedSettings { theme: "  ".into(), zoom: 99.0, font_family: Some(" ".into()), font_size: -3.0 }.sanitized();
        assert_eq!(s, PersistedSettings::default());
        let s = PersistedSettings { theme: "Nord".into(), zoom: f32::NAN, font_family: None, font_size: 999.0 }.sanitized();
        assert_eq!(s.zoom, 1.0);
        assert_eq!(s.font_size, DEFAULT_FONT_PX);
        // Boundaries stay valid.
        let s = PersistedSettings { theme: "Nord".into(), zoom: 0.5, font_family: None, font_size: 48.0 }.sanitized();
        assert_eq!((s.zoom, s.font_size), (0.5, 48.0));
    }

    #[test]
    fn partial_json_fills_missing_fields_with_defaults() {
        let dir = temp_dir("partial");
        std::fs::write(settings_path(&dir), r#"{ "theme": "Gruvbox Dark", "zoom": 1.5 }"#).unwrap();
        let s = load_settings(&dir);
        assert_eq!(s.theme, "Gruvbox Dark");
        assert_eq!(s.zoom, 1.5);
        assert_eq!(s.font_size, DEFAULT_FONT_PX);
        assert_eq!(s.font_family, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
