use std::fs;
use std::path::{Path, PathBuf};

/// The Info.plist for the minimal Launchpad `.app` bundle. `version` is the
/// full release version (e.g. `"0.1.2-build.12"`); the short version string
/// (shown by Finder/About) drops the `-build.N` suffix. Must match
/// install.sh's plist.
#[cfg(target_os = "macos")]
pub(crate) fn info_plist(version: &str) -> String {
    let short = version.split("-build.").next().unwrap_or(version);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>hiveField</string>
  <key>CFBundleDisplayName</key>
  <string>hiveField Terminal</string>
  <key>CFBundleIdentifier</key>
  <string>dev.hivefield.terminal</string>
  <key>CFBundleExecutable</key>
  <string>hivefield</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleVersion</key>
  <string>{version}</string>
  <key>CFBundleShortVersionString</key>
  <string>{short}</string>
  <key>LSMinimumSystemVersion</key>
  <string>10.13</string>
</dict>
</plist>
"#,
        version = version,
        short = short,
    )
}

/// macOS: create/refresh a minimal `.app` bundle around the installed
/// binary under `apps_dir` (`~/Applications`) so hiveField shows up in
/// Launchpad, Spotlight, and Finder's Applications. The bundle is assembled
/// in a temp dir and swapped in, so an interrupted registration never leaves
/// a half-written bundle behind; the new bundle replaces the old one on
/// every update. Parameterized on the applications dir for tests;
/// `register_app_bundle` resolves it from the environment.
#[cfg(target_os = "macos")]
pub(crate) fn register_app_bundle_in(
    apps_dir: &Path,
    install_path: &Path,
    version: &str,
    icon: Option<&[u8]>,
) -> Result<(), String> {
    fs::create_dir_all(apps_dir).map_err(|e| {
        format!(
            "failed to create applications dir {}: {e}",
            apps_dir.display()
        )
    })?;
    let app_dir = apps_dir.join("hiveField Terminal.app");
    let tmp_dir = apps_dir.join(format!("hiveField Terminal.app.new.{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    let macos_dir = tmp_dir.join("Contents").join("MacOS");
    let resources_dir = tmp_dir.join("Contents").join("Resources");
    fs::create_dir_all(&macos_dir)
        .and_then(|_| fs::create_dir_all(&resources_dir))
        .map_err(|e| format!("failed to create bundle dirs: {e}"))?;

    fs::copy(install_path, macos_dir.join("hivefield"))
        .map_err(|e| format!("failed to copy binary into the app bundle: {e}"))?;
    fs::write(
        tmp_dir.join("Contents").join("Info.plist"),
        info_plist(version),
    )
    .map_err(|e| format!("failed to write Info.plist: {e}"))?;
    if let Some(bytes) = icon {
        fs::write(resources_dir.join("icon.icns"), bytes)
            .map_err(|e| format!("failed to write icon.icns: {e}"))?;
    }

    // rename(2) cannot replace a non-empty directory, so drop the old bundle
    // first. The binary itself lives in ~/.local/bin — the bundle copy is not
    // what the user is running — so this never kills a live app.
    let _ = fs::remove_dir_all(&app_dir);
    fs::rename(&tmp_dir, &app_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&tmp_dir);
        format!("failed to install app bundle {}: {e}", app_dir.display())
    })?;
    log::info!(
        "registered app bundle {} for {}",
        app_dir.display(),
        install_path.display()
    );
    Ok(())
}

/// Resolve `~/Applications` from the environment and register the Launchpad
/// app bundle there (see `register_app_bundle_in`).
#[cfg(target_os = "macos")]
pub(crate) fn register_app_bundle(
    install_path: &Path,
    version: &str,
    icon: Option<&[u8]>,
) -> Result<(), String> {
    let home = std::env::var("HOME")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "HOME is unavailable; cannot register the app in Launchpad".to_string())?;
    register_app_bundle_in(
        &Path::new(&home).join("Applications"),
        install_path,
        version,
        icon,
    )
}
