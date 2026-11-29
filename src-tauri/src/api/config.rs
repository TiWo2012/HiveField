use std::hash::{BuildHasher, Hasher};
#[cfg(unix)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::settings;

/// Bundle identifier from `tauri.conf.json`; also used by the `--api-info` CLI
/// to resolve the token file without a Tauri context.
pub(crate) const BUNDLE_IDENTIFIER: &str = "dev.hivefield.terminal";

/// Default loopback port. Override with `HIVEFIELD_API_PORT` or the
/// `apiPort` setting.
pub(crate) const DEFAULT_PORT: u16 = 4777;

/// Largest request body accepted (settings and file writes are the big ones).
pub(crate) const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// How long a UI request may take before the HTTP call gives up.
pub(crate) const BRIDGE_TIMEOUT: Duration = Duration::from_secs(20);
pub(crate) struct ApiConfig {
    pub(crate) enabled: bool,
    pub(crate) port: u16,
    pub(crate) token: String,
    pub(crate) token_path: PathBuf,
}

pub(crate) fn resolve_config(app: &AppHandle) -> Result<ApiConfig, String> {
    let stored = settings::SettingsStore::load(app)?.read();
    let token_path = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("failed to resolve the app config dir: {e}"))?
        .join("api-token");

    let env_disabled = matches!(
        std::env::var("HIVEFIELD_API")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "0" | "false" | "off" | "no"
    );
    let enabled = !env_disabled
        && stored
            .get("apiEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
    let port = std::env::var("HIVEFIELD_API_PORT")
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .or_else(|| {
            stored
                .get("apiPort")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0)
        })
        .unwrap_or(DEFAULT_PORT);
    let token = match std::env::var("HIVEFIELD_API_TOKEN") {
        Ok(token) if !token.trim().is_empty() => token.trim().to_string(),
        _ => load_or_create_token(&token_path)?,
    };
    Ok(ApiConfig {
        enabled,
        port,
        token,
        token_path,
    })
}

/// Read the bearer token, generating and persisting one on first launch.
pub(crate) fn load_or_create_token(path: &Path) -> Result<String, String> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let token = random_token();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    write_private_file(path, &token)?;
    Ok(token)
}

/// Write a file readable only by the current user (0600 on unix).
pub(crate) fn write_private_file(path: &Path, contents: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("failed to create {}: {e}", path.display()))?;
        file.write_all(contents.as_bytes())
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        // Best-effort: fix a pre-existing file created with wider permissions.
        let _ = std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))
    }
}

/// A 32-hex-character token. `RandomState` is seeded from OS entropy, so two
/// instances plus the clock/pid give an unpredictable value without a new
/// dependency.
pub(crate) fn random_token() -> String {
    use std::process;
    let mix = |salt: u8| {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u8(salt);
        hasher.write_u32(process::id());
        hasher.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        hasher.finish()
    };
    format!("{:016x}{:016x}", mix(1), mix(2))
}
