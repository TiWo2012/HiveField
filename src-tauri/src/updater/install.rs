use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::net::HttpClient;

use super::asset::{asset_name, bin_name, fetch_release, platform, select_asset, VERSION_ENV};
use super::checksum::verify_checksum;
use super::install_dir::install_dir;
use super::launcher::*;
use super::version::{current_version, version_cmp, UpdateSource};
/// The `updater_check` result: what the latest release is, which asset
/// matches this platform, and where it would be installed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub source: String,
    pub current_version: String,
    pub latest_version: String,
    pub published_at: String,
    pub changelog: String,
    pub html_url: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub install_dir: String,
    pub update_available: bool,
}

/// Download progress for `updater://progress` events.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub percent: u8,
    pub total: u64,
}

/// Result of a completed install for `updater://done` events / the command
/// return value.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDone {
    pub version: String,
    pub path: String,
}

/// IPC command: check for updates. Returns the latest release info from
/// `TiWo2012/HiveField` plus the install directory; does not download
/// anything. Async + `spawn_blocking`: the GitHub query is a network call and
/// must not block the webview's IPC thread.
#[tauri::command]
pub async fn updater_check(source: Option<String>) -> Result<UpdateInfo, String> {
    let source = UpdateSource::parse(source.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || check_blocking(source))
        .await
        .map_err(|e| format!("update check task failed: {e}"))?
}

pub(crate) fn check_blocking(source: UpdateSource) -> Result<UpdateInfo, String> {
    let client = HttpClient::default();
    let pinned = pinned_version();
    let release = fetch_release(&client, pinned.as_deref(), source)?;
    let (os, arch) = platform()?;
    let asset = select_asset(&release, os, arch).ok_or_else(|| {
        format!(
            "no release asset for {os}-{arch} (expected {})",
            asset_name(os, arch)
        )
    })?;
    let latest = release
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    let current = current_version();
    let update_available = version_cmp(&latest, &current) == Ordering::Greater;
    Ok(UpdateInfo {
        source: source.as_str().to_string(),
        current_version: current,
        latest_version: latest,
        published_at: release
            .get("published_at")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string(),
        changelog: release
            .get("body")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string(),
        html_url: release
            .get("html_url")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string(),
        asset_name: asset.name,
        asset_url: asset.url,
        asset_size: asset.size,
        install_dir: install_dir()?,
        update_available,
    })
}

/// IPC command: download the latest release and install it to the shared
/// install directory. Emits `updater://progress` while downloading and
/// `updater://done` once the binary is in place. Runs on a background thread;
/// the frontend must not invoke a second install while one is running.
#[tauri::command]
pub async fn updater_install(app: AppHandle, source: Option<String>) -> Result<UpdateDone, String> {
    let source = UpdateSource::parse(source.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || install_blocking(&app, source))
        .await
        .map_err(|e| format!("update install task failed: {e}"))?
}

/// The pinned release tag from `HF_VERSION`, if any (shared with install.sh).
pub(crate) fn pinned_version() -> Option<String> {
    std::env::var(VERSION_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(crate) fn install_blocking(
    app: &AppHandle,
    source: UpdateSource,
) -> Result<UpdateDone, String> {
    let client = HttpClient::default();
    let pinned = pinned_version();
    let release = fetch_release(&client, pinned.as_deref(), source)?;
    let version = release
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    let (os, arch) = platform()?;
    let asset = select_asset(&release, os, arch).ok_or_else(|| {
        format!(
            "no release asset for {os}-{arch} (expected {})",
            asset_name(os, arch)
        )
    })?;

    let install_dir = install_dir()?;
    let install_path = PathBuf::from(&install_dir).join(bin_name(os));
    fs::create_dir_all(Path::new(&install_dir))
        .map_err(|e| format!("failed to create install dir {install_dir}: {e}"))?;

    // Stream the asset to a temp file in the system temp dir (never a
    // half-written file in the install dir).
    let archive_path =
        std::env::temp_dir().join(format!("hivefield-update-{version}-{}", asset.name));
    let _ = fs::remove_file(&archive_path);
    {
        let app = app.clone();
        let total = asset.size;
        client
            .get_to_file(&asset.url, &archive_path, move |percent| {
                let _ = app.emit("updater://progress", UpdateProgress { percent, total });
            })
            .inspect_err(|_| {
                let _ = fs::remove_file(&archive_path);
            })?;
    }

    // Refuse to touch an asset whose digest does not match the release's
    // published checksum manifest.
    if let Err(e) = verify_checksum(&client, &version, &asset, &archive_path) {
        let _ = fs::remove_file(&archive_path);
        return Err(e);
    }

    // Stage the new binary under a temp name, then rename it over the live
    // one: an interrupted install never leaves a truncated binary behind, and
    // the swap is atomic on unix. On Windows replacing a running exe fails;
    // the error tells the user to close the app and retry.
    let staged = install_path.with_file_name(format!(".{}.new", bin_name(os)));
    let _ = fs::remove_file(&staged);
    let stage_result: Result<Option<Vec<u8>>, String> = (|| {
        // Tarballs carry the app icon (hivefield.png on Linux, hivefield.icns
        // on macOS) next to the binary so the launcher entry can be
        // registered with a proper icon.
        let icon = if archive_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gz") || e.eq_ignore_ascii_case("tgz"))
        {
            let (bin, icon) = extract_archive(&archive_path, os)?;
            fs::write(&staged, bin).map_err(|e| format!("failed to write staged binary: {e}"))?;
            icon
        } else {
            fs::copy(&archive_path, &staged)
                .map_err(|e| format!("failed to copy downloaded binary: {e}"))?;
            None
        };
        // Keep the executable bit (no-op on Windows).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&staged)
                .map_err(|e| format!("failed to stat staged binary: {e}"))?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&staged, perms)
                .map_err(|e| format!("failed to chmod staged binary: {e}"))?;
        }
        Ok(icon)
    })();
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos")),
        allow(unused_variables)
    )]
    let icon_bytes = match stage_result {
        Ok(icon) => icon,
        Err(e) => {
            let _ = fs::remove_file(&staged);
            let _ = fs::remove_file(&archive_path);
            return Err(e);
        }
    };

    fs::rename(&staged, &install_path).map_err(|e| {
        let _ = fs::remove_file(&staged);
        format!(
            "failed to install to {}: {e} (close any running hiveField windows and retry)",
            install_path.display()
        )
    })?;
    let _ = fs::remove_file(&archive_path);

    // Launcher integration, best-effort on every platform: the binary is
    // already in place and runnable, so a launcher entry that fails to write
    // (read-only data dirs, missing HOME/APPDATA, …) must not turn a
    // successful update into a reported failure.
    #[cfg(target_os = "linux")]
    if let Err(e) = register_desktop_entry(
        &install_path,
        Some(icon_bytes.as_deref().unwrap_or(EMBEDDED_ICON_PNG)),
    ) {
        log::warn!("{e}");
    }
    #[cfg(target_os = "macos")]
    if let Err(e) = register_app_bundle(&install_path, &version, icon_bytes.as_deref()) {
        log::warn!("{e}");
    }
    #[cfg(target_os = "windows")]
    if let Err(e) = register_start_menu_shortcut(&install_path) {
        log::warn!("{e}");
    }

    let done = UpdateDone {
        version: version.clone(),
        path: install_path.to_string_lossy().into_owned(),
    };
    let _ = app.emit("updater://done", done.clone());
    log::info!(
        "installed hiveField {version} to {}",
        install_path.display()
    );
    Ok(done)
}

/// Extract the `hivefield` (or `hivefield.exe`) binary and, when present,
/// the app icon from a `.tar.gz` archive, wherever they are nested inside
/// it. Returns `(binary bytes, icon bytes)`; the icon backs the Linux
/// `.desktop` entry (PNG) and the macOS Launchpad bundle (`hivefield.icns`),
/// see `icon_asset_names()`. Windows assets are bare executables and never
/// reach this function.
pub(crate) fn extract_archive(
    archive_path: &Path,
    os: &str,
) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    let file = fs::File::open(archive_path)
        .map_err(|e| format!("failed to open downloaded archive: {e}"))?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let wanted = bin_name(os);
    let icon_names = icon_asset_names();
    let mut bin: Option<Vec<u8>> = None;
    let mut icon: Option<Vec<u8>> = None;
    for entry in archive
        .entries()
        .map_err(|e| format!("failed to read archive: {e}"))?
    {
        let mut entry = entry.map_err(|e| format!("failed to read archive entry: {e}"))?;
        let name = entry
            .path()
            .ok()
            .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
            .unwrap_or_default();
        if name == wanted {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed to extract {wanted}: {e}"))?;
            bin = Some(buf);
        } else if icon.is_none() && icon_names.contains(&name.as_str()) {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed to extract {name}: {e}"))?;
            icon = Some(buf);
        }
        if bin.is_some() && (icon.is_some() || icon_names.is_empty()) {
            break;
        }
    }
    let bin = bin.ok_or_else(|| format!("archive does not contain a {wanted} binary"))?;
    Ok((bin, icon))
}

/// The file names a release tarball may carry the app icon under, per OS:
/// Linux ships a PNG for the `.desktop` entry, macOS ships an `.icns` for
/// the Launchpad app bundle. Windows assets are bare executables (never
/// tarballs), so there is no icon to look up.
pub(crate) fn icon_asset_names() -> &'static [&'static str] {
    if cfg!(target_os = "linux") {
        &["hivefield.png", "128x128.png"]
    } else if cfg!(target_os = "macos") {
        &["hivefield.icns"]
    } else {
        &[]
    }
}
