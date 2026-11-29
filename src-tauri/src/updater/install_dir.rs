use std::path::Path;

use super::asset::INSTALL_DIR_ENV;

/// Resolve the install directory: `HF_INSTALL_DIR` env override, else the
/// platform default. Mirrors `install.sh`'s `install_dir()`.
pub fn install_dir() -> Result<String, String> {
    if let Ok(dir) = std::env::var(INSTALL_DIR_ENV) {
        let dir = dir.trim();
        if !dir.is_empty() {
            return Ok(dir.to_string());
        }
    }
    default_install_dir(
        std::env::var("HOME").ok(),
        std::env::var("LOCALAPPDATA").ok(),
    )
}

/// The platform default install dir, parameterized for tests.
pub(crate) fn default_install_dir(
    home: Option<String>,
    local_app_data: Option<String>,
) -> Result<String, String> {
    if cfg!(target_os = "windows") {
        let base = local_app_data.ok_or_else(|| {
            format!("{INSTALL_DIR_ENV} is not set and LOCALAPPDATA is unavailable; set {INSTALL_DIR_ENV} to choose an install location")
        })?;
        Ok(Path::new(&base)
            .join("hivefield")
            .join("bin")
            .to_string_lossy()
            .into_owned())
    } else {
        let home = home.ok_or_else(|| {
            format!("{INSTALL_DIR_ENV} is not set and HOME is unavailable; set {INSTALL_DIR_ENV} to choose an install location")
        })?;
        Ok(Path::new(&home)
            .join(".local")
            .join("bin")
            .to_string_lossy()
            .into_owned())
    }
}
