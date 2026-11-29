//! Built-in updater: checks the `TiWo2012/HiveField` GitHub repository for
//! releases, downloads the selected one, and installs it to the same location
//! the repo's `install.sh` installer uses (`curl | sh`, see the repo root).
//!
//! Two release sources are supported (`UpdateSource`):
//!   - `stable` — `/releases/latest`, i.e. the newest non-prerelease release
//!     built from `master`.
//!   - `dev` — the newest `v<version>-dev.<run>` prerelease built from `dev`.
//!     GitHub's `/latest` endpoint skips prereleases, so this lists releases
//!     and picks the newest dev tag itself.
//!
//! The install-location logic MUST stay in sync with `install.sh` — both
//! honor the `HF_INSTALL_DIR` environment variable and otherwise fall back to
//! `$HOME/.local/bin` (unix) / `%LOCALAPPDATA%\hivefield\bin` (Windows).
//! Release assets are expected to follow the naming convention
//! `hivefield-<os>-<arch>.tar.gz` (unix, containing a `hivefield` binary) and
//! `hivefield-windows-<arch>.exe` (Windows); a bare `hivefield-<os>-<arch>`
//! binary is accepted as a fallback. The `.github/workflows/release.yml`
//! workflow publishes exactly these assets.
//!
//! The names themselves live in the repo-root `install-assets.json` — the
//! single source of truth shared with `install.sh` and `install.ps1`. This
//! module embeds that manifest at compile time (`include_str!`), and
//! `scripts/install-assets.test.ts` asserts the shell installers still match
//! it. Update the manifest, not the hard-coded names, when the convention
//! changes.
//!
//! Every release also ships `checksums.txt` (SHA-256 per asset, `sha256sum`
//! format). `install_blocking` downloads it, looks up the selected asset's
//! digest, and refuses to install on a missing entry or a mismatch — the same
//! contract install.sh and install.ps1 honor.
//!
//! IPC surface:
//!
//!   - `updater_check(source)`  — query the latest release for `stable` or
//!     `dev`; return the version, changelog, matching asset, and the install
//!     directory (no download).
//!   - `updater_install(source)` — download that release and install it,
//!     emitting `updater://progress` while the download advances and
//!     `updater://done` once it is in place.
//!
//! Every platform also gets an application-launcher entry, (re)written on
//! each install/update so it always points at the current install location:
//!
//!   - Linux: a freedesktop `.desktop` menu entry (and the app icon PNG,
//!     shipped inside the release tarball) under `$XDG_DATA_HOME` (default
//!     `~/.local/share`) — `register_desktop_entry()` / install.sh's
//!     `install_desktop_entry()`.
//!   - macOS: a minimal `.app` bundle in `~/Applications` (Launchpad,
//!     Spotlight, Finder) wrapping the installed binary, with the icon
//!     (`hivefield.icns`) shipped inside the release tarball —
//!     `register_app_bundle()` / install.sh's `install_app_bundle()`.
//!   - Windows: a Start Menu shortcut (`hiveField.lnk` under
//!     `%APPDATA%\Microsoft\Windows\Start Menu\Programs`) created via
//!     PowerShell's WScript.Shell COM — `register_start_menu_shortcut()` /
//!     install.ps1's `New-StartMenuShortcut`.
//!
//! All three are best-effort: a launcher entry that fails to write (read-only
//! data dirs, missing HOME/APPDATA) warns but never fails the install.
//!
//! Both honor the `HF_VERSION` env var to pin a specific release tag (used by
//! tests/CI and matching install.sh).
//!
//! Version comparison: stable release tags are `v<version>-build.<run_number>`
//! and dev tags are `v<version>-dev.<run_number>` (see
//! `.github/workflows/release.yml`), so the running binary embeds its own CI
//! build number at compile time (build.rs reads `HF_BUILD_NUMBER`) and reports
//! e.g. `0.1.1-build.9` as its version. Without the build number a freshly
//! installed release would compare as older than its own tag and the updater
//! would claim an update is available forever. Dev tags parse to the same
//! numeric components as the matching build tag, so a dev binary also compares
//! equal to its own release.

use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::net::HttpClient;

/// GitHub repository that hosts releases (shared with install.sh/install.ps1).
pub const REPO: &str = "TiWo2012/HiveField";
/// GitHub Releases API base for `TiWo2012/HiveField`.
pub const API_BASE: &str = "https://api.github.com/repos/TiWo2012/HiveField/releases";
/// Name of the per-release SHA-256 manifest (shared with install.sh/install.ps1).
pub const CHECKSUMS_NAME: &str = "checksums.txt";
/// Env override shared with `install.sh`; wins over the platform default.
pub const INSTALL_DIR_ENV: &str = "HF_INSTALL_DIR";
/// Env override to pin a release tag (shared with `install.sh`).
pub const VERSION_ENV: &str = "HF_VERSION";
/// Name of the installed executable (`.exe` suffix added on Windows).
/// Mirrors `install-assets.json`'s `binary` field; the contract test below
/// asserts the two agree.
pub const BIN_NAME: &str = "hivefield";

/// The checked-in release-asset naming contract, embedded at compile time so
/// the binary can never disagree with the manifest it was built from.
const ASSET_CONTRACT_JSON: &str = include_str!("../../install-assets.json");

/// Release-asset name templates from `install-assets.json`. `{os}`, `{arch}`,
/// and `{bin}` are substituted by `render_asset_template`.
#[derive(serde::Deserialize)]
struct AssetTemplates {
    #[serde(rename = "unixArchive")]
    unix_archive: String,
    #[serde(rename = "unixBinary")]
    unix_binary: String,
    #[serde(rename = "windowsBinary")]
    windows_binary: String,
    #[serde(rename = "fallbackBinary")]
    fallback_binary: String,
}

/// The platform keys release assets use. Only the contract tests read these;
/// runtime name construction needs just the templates.
#[derive(serde::Deserialize)]
struct PlatformKeys {
    #[allow(dead_code)]
    os: Vec<String>,
    #[allow(dead_code)]
    arch: Vec<String>,
}

/// The canonical release-asset naming contract (repo-root
/// `install-assets.json`).
#[derive(serde::Deserialize)]
struct AssetContract {
    repo: String,
    binary: String,
    #[serde(rename = "windowsBinarySuffix")]
    windows_binary_suffix: String,
    checksums: String,
    #[allow(dead_code)] // contract tests only
    platforms: PlatformKeys,
    templates: AssetTemplates,
}

/// Parse and cache the embedded contract. Panics only if the checked-in
/// manifest is malformed, which the unit tests catch at build time.
fn asset_contract() -> &'static AssetContract {
    static CONTRACT: std::sync::OnceLock<AssetContract> = std::sync::OnceLock::new();
    CONTRACT.get_or_init(|| {
        let contract: AssetContract = serde_json::from_str(ASSET_CONTRACT_JSON)
            .expect("install-assets.json is embedded and must be valid JSON");
        // Keep the public constants in lockstep with the manifest even in a
        // non-test build; the unit tests assert the same thing.
        debug_assert_eq!(contract.repo, REPO);
        debug_assert_eq!(contract.binary, BIN_NAME);
        debug_assert_eq!(contract.checksums, CHECKSUMS_NAME);
        contract
    })
}

/// Substitute the manifest placeholders in an asset-name template.
fn render_asset_template(template: &str, os: &str, arch: &str) -> String {
    template
        .replace("{os}", os)
        .replace("{arch}", arch)
        .replace("{bin}", &asset_contract().binary)
}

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
fn default_install_dir(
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

/// The XDG data home: `XDG_DATA_HOME` when set, else `$HOME/.local/share`.
/// The Linux `.desktop` entry and app icon are installed under this
/// directory. Parameterized for tests; mirrors install.sh's data-home logic.
#[cfg(target_os = "linux")]
fn xdg_data_home(xdg: Option<String>, home: Option<String>) -> Result<PathBuf, String> {
    if let Some(dir) = xdg.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = home.ok_or_else(|| {
        "XDG_DATA_HOME is not set and HOME is unavailable; cannot register a desktop menu entry"
            .to_string()
    })?;
    Ok(Path::new(&home).join(".local").join("share"))
}

/// The project icon, embedded at compile time. Releases normally ship
/// `hivefield.png` in the update tarball, but older releases and bare-binary
/// assets do not; falling back to this guarantees the `.desktop` entry always
/// gets the hiveField icon instead of a generic terminal icon.
#[cfg(target_os = "linux")]
const EMBEDDED_ICON_PNG: &[u8] = include_bytes!("../icons/128x128.png");

/// The freedesktop `.desktop` entry for an installed hiveField binary. The
/// Exec path is double-quoted per the Desktop Entry spec so install dirs
/// containing spaces resolve correctly. Must match install.sh's entry.
#[cfg(target_os = "linux")]
fn desktop_entry(exec_path: &Path, icon_name: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=hiveField Terminal\n\
         GenericName=Terminal\n\
         Comment=A desktop terminal for coding-agent workflows\n\
         Exec=\"{}\"\n\
         Icon={icon_name}\n\
         Terminal=false\n\
         Categories=TerminalEmulator;System;Utility;\n\
         Keywords=terminal;shell;console;\n\
         StartupNotify=true\n",
        exec_path.display()
    )
}

/// Linux: write the `.desktop` menu entry — and the app icon, when the
/// release ships one — under `data_home`: `applications/hivefield.desktop`
/// and `icons/hicolor/128x128/apps/hivefield.png`. Parameterized on the data
/// home for tests; `register_desktop_entry` resolves it from the env.
#[cfg(target_os = "linux")]
fn register_desktop_entry_in(
    data_home: &Path,
    install_path: &Path,
    icon: Option<&[u8]>,
) -> Result<(), String> {
    let icon_name = match icon {
        Some(bytes) => {
            let icon_path = data_home
                .join("icons")
                .join("hicolor")
                .join("128x128")
                .join("apps")
                .join("hivefield.png");
            fs::create_dir_all(icon_path.parent().expect("icon path has a parent"))
                .map_err(|e| format!("failed to create icon dir: {e}"))?;
            fs::write(&icon_path, bytes)
                .map_err(|e| format!("failed to write icon {}: {e}", icon_path.display()))?;
            "hivefield"
        }
        // Older releases / bare-binary assets ship no icon: fall back to a
        // stock terminal icon most themes provide.
        None => "utilities-terminal",
    };
    let apps_dir = data_home.join("applications");
    fs::create_dir_all(&apps_dir).map_err(|e| {
        format!(
            "failed to create applications dir {}: {e}",
            apps_dir.display()
        )
    })?;
    let desktop_path = apps_dir.join("hivefield.desktop");
    fs::write(&desktop_path, desktop_entry(install_path, icon_name)).map_err(|e| {
        format!(
            "failed to write desktop entry {}: {e}",
            desktop_path.display()
        )
    })?;
    log::info!(
        "registered desktop entry {} for {}",
        desktop_path.display(),
        install_path.display()
    );
    Ok(())
}

/// Resolve the XDG data home from the environment and register the desktop
/// entry there (see `register_desktop_entry_in`).
#[cfg(target_os = "linux")]
fn register_desktop_entry(install_path: &Path, icon: Option<&[u8]>) -> Result<(), String> {
    let data_home = xdg_data_home(
        std::env::var("XDG_DATA_HOME").ok(),
        std::env::var("HOME").ok(),
    )?;
    register_desktop_entry_in(&data_home, install_path, icon)
}

/// The Info.plist for the minimal Launchpad `.app` bundle. `version` is the
/// full release version (e.g. `"0.1.2-build.12"`); the short version string
/// (shown by Finder/About) drops the `-build.N` suffix. Must match
/// install.sh's plist.
#[cfg(target_os = "macos")]
fn info_plist(version: &str) -> String {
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
fn register_app_bundle_in(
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
fn register_app_bundle(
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

/// The user's Start Menu "Programs" directory. Parameterized for tests;
/// mirrors install.ps1's shortcut location.
#[cfg(target_os = "windows")]
fn start_menu_programs_dir(appdata: Option<String>) -> Result<PathBuf, String> {
    let appdata = appdata
        .ok_or_else(|| "APPDATA is unavailable; cannot create a Start Menu shortcut".to_string())?;
    Ok(Path::new(&appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs"))
}

/// Windows: create/refresh the Start Menu shortcut pointing at the installed
/// executable. Writes the `.lnk` through PowerShell's WScript.Shell COM —
/// the same mechanism install.ps1 uses; reimplementing the MS-SHLLINK
/// binary format by hand is not worth it. The shortcut is rewritten on every
/// install/update so it always points at the current install location.
/// Best-effort: a failure (no PowerShell, locked Start Menu dir, …) is
/// returned to the caller, which only logs it.
#[cfg(target_os = "windows")]
fn register_start_menu_shortcut_in(programs_dir: &Path, install_path: &Path) -> Result<(), String> {
    fs::create_dir_all(programs_dir).map_err(|e| {
        format!(
            "failed to create Start Menu dir {}: {e}",
            programs_dir.display()
        )
    })?;
    let lnk_path = programs_dir.join("hiveField.lnk");
    // Single-quoted PowerShell strings are literal except '' -> '; double any
    // quotes in the paths (rare, but install dirs are user-controlled).
    let ps_quote = |s: std::borrow::Cow<'_, str>| s.replace('\'', "''");
    let script = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $s = $ws.CreateShortcut('{lnk}'); \
         $s.TargetPath = '{exe}'; \
         $s.WorkingDirectory = '{wd}'; \
         $s.Description = 'hiveField Terminal'; \
         $s.Save()",
        lnk = ps_quote(lnk_path.to_string_lossy()),
        exe = ps_quote(install_path.to_string_lossy()),
        wd = ps_quote(
            install_path
                .parent()
                .map(Path::to_string_lossy)
                .unwrap_or_default()
        ),
    );
    let script: &str = &script;
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|e| format!("failed to run powershell to create the shortcut: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "powershell failed to create the Start Menu shortcut: {}",
            stderr.trim()
        ));
    }
    log::info!(
        "registered Start Menu shortcut {} for {}",
        lnk_path.display(),
        install_path.display()
    );
    Ok(())
}

/// Resolve the Start Menu programs dir from the environment and register the
/// shortcut there (see `register_start_menu_shortcut_in`).
#[cfg(target_os = "windows")]
fn register_start_menu_shortcut(install_path: &Path) -> Result<(), String> {
    let programs_dir = start_menu_programs_dir(std::env::var("APPDATA").ok())?;
    register_start_menu_shortcut_in(&programs_dir, install_path)
}

/// OS/arch keys used in release asset names (must match `install.sh`).
fn platform() -> Result<(&'static str, &'static str), String> {
    let os = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => return Err(format!("unsupported architecture: {other}")),
    };
    Ok((os, arch))
}

/// The canonical asset file name for a platform (from `install-assets.json`;
/// must match `install.sh`'s `asset_candidates` and `install.ps1`'s `$asset`).
fn asset_name(os: &str, arch: &str) -> String {
    let templates = &asset_contract().templates;
    let template = if os == "windows" {
        &templates.windows_binary
    } else {
        &templates.unix_archive
    };
    render_asset_template(template, os, arch)
}

/// Asset names to try for a platform, in preference order: the canonical
/// asset first, then a bare `hivefield-<os>-<arch>` binary, then the plain
/// `hivefield` binary older releases publish. Must mirror install.sh's
/// `asset_candidates` (install.ps1 only downloads the canonical Windows
/// asset).
fn asset_candidates(os: &str, arch: &str) -> Vec<String> {
    let templates = &asset_contract().templates;
    vec![
        asset_name(os, arch),
        render_asset_template(&templates.unix_binary, os, arch),
        render_asset_template(&templates.fallback_binary, os, arch),
    ]
}

/// The installed executable's file name for a platform.
fn bin_name(os: &str) -> String {
    let contract = asset_contract();
    if os == "windows" {
        format!("{}{}", contract.binary, contract.windows_binary_suffix)
    } else {
        contract.binary.clone()
    }
}

/// Download URL for the release's checksum manifest. `version` is the tag
/// without its `v` prefix (as stored in `UpdateInfo.latest_version`).
fn checksums_url(version: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{version}/{CHECKSUMS_NAME}")
}

/// Find an asset's SHA-256 in a `sha256sum`-format manifest (`<hex>  <name>`
/// per line, optional `*` binary marker before the name). Returns the digest
/// lowercased, or `None` when the asset has no (well-formed) entry. Must stay
/// in sync with install.sh's `verify_checksum` and install.ps1's
/// `Get-ExpectedChecksum`.
fn parse_checksums(text: &str, asset_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(hash) = fields.next() else {
            continue;
        };
        let Some(file) = fields.next() else {
            continue;
        };
        let file = file.strip_prefix('*').unwrap_or(file);
        if file != asset_name {
            continue;
        }
        if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// SHA-256 of a file, streaming it so a large release archive is never read
/// into memory at once.
fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 256 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// Verify a downloaded release asset against the release's `checksums.txt`.
/// A missing manifest, a missing entry, or a digest mismatch is fatal — an
/// unverified binary is never installed (docs/INFRA_PLAN.md §5). Mirrors
/// install.sh's `verify_checksum` / install.ps1's checksum block.
fn verify_checksum(
    client: &HttpClient,
    version: &str,
    asset: &Asset,
    archive_path: &Path,
) -> Result<(), String> {
    let url = checksums_url(version);
    let text = client.get_text(&url).map_err(|e| {
        format!(
            "release v{version} does not publish {CHECKSUMS_NAME}; refusing to install an unverified binary: {e}"
        )
    })?;
    let expected = parse_checksums(&text, &asset.name).ok_or_else(|| {
        format!(
            "{CHECKSUMS_NAME} for release v{version} has no valid entry for {}; refusing to install",
            asset.name
        )
    })?;
    let actual = sha256_file(archive_path)?;
    if actual != expected {
        return Err(format!(
            "SHA-256 mismatch for {} (expected {expected}, got {actual}); refusing to install",
            asset.name
        ));
    }
    log::info!("verified SHA-256 for {} ({actual})", asset.name);
    Ok(())
}

/// One release asset.
struct Asset {
    name: String,
    url: String,
    size: u64,
}

/// Pick the release asset matching this platform: the canonical
/// `hivefield-<os>-<arch>.tar.gz` (or `.exe` on Windows) first, then a bare
/// `hivefield-<os>-<arch>` binary, then a plain `hivefield` binary (what the
/// repo's earlier releases publish). Must mirror install.sh's `asset_candidates`.
fn select_asset(release: &serde_json::Value, os: &str, arch: &str) -> Option<Asset> {
    let assets = release.get("assets")?.as_array()?;
    // `asset_candidates` already returns distinct names for the current
    // convention; `dedup` keeps the search correct if a future manifest
    // makes a fallback equal the primary.
    let mut wanted = asset_candidates(os, arch);
    wanted.dedup();
    for name in wanted {
        for asset in assets {
            // Skip malformed entries instead of aborting the whole search.
            let Some(asset_name) = asset.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if asset_name != name {
                continue;
            }
            return Some(Asset {
                name: asset_name.to_string(),
                url: asset
                    .get("browser_download_url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                size: asset
                    .get("size")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            });
        }
    }
    None
}

/// Whether a release tag is a CI dev build (`v<version>-dev.<run>`).
fn is_dev_tag(tag: &str) -> bool {
    tag.contains("-dev.")
}

/// Pick the newest dev release from the GitHub releases list response
/// (newest first), ignoring stable releases.
fn select_dev_release(releases: Vec<serde_json::Value>) -> Option<serde_json::Value> {
    releases.into_iter().find(|release| {
        release
            .get("tag_name")
            .and_then(serde_json::Value::as_str)
            .is_some_and(is_dev_tag)
    })
}

/// Fetch the release JSON: the latest release for the selected source, or the
/// release for a pinned tag when `version` is set (`v` prefix optional).
fn fetch_release(
    client: &HttpClient,
    version: Option<&str>,
    source: UpdateSource,
) -> Result<serde_json::Value, String> {
    let url = match version {
        Some(v) => format!("{API_BASE}/tags/{}", v.trim_start_matches('v')),
        None => match source {
            UpdateSource::Stable => format!("{API_BASE}/latest"),
            // `/latest` only sees non-prereleases, so list releases and pick
            // the newest tag minted by the dev-branch release run.
            UpdateSource::Dev => format!("{API_BASE}?per_page=100"),
        },
    };
    let text = client.get_text(&url)?;
    if version.is_none() && source == UpdateSource::Dev {
        let releases: Vec<serde_json::Value> = serde_json::from_str(&text)
            .map_err(|e| format!("failed to parse GitHub releases JSON: {e}"))?;
        return select_dev_release(releases).ok_or_else(|| {
            "no dev release found; pushing to the dev branch publishes one automatically"
                .to_string()
        });
    }
    serde_json::from_str(&text).map_err(|e| format!("failed to parse GitHub release JSON: {e}"))
}

/// Split a version string into its numeric components, ignoring separators
/// and non-numeric suffixes: `"v0.1.1-build.5"` → `[0, 1, 1, 5]`.
fn parse_version(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches('v')
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

/// Compare two version strings numerically, component by component (missing
/// components count as 0). `"0.1.1" < "0.1.1-build.5"` because the build
/// number makes the latter's component list longer.
fn version_cmp(a: &str, b: &str) -> Ordering {
    let mut left = parse_version(a);
    let mut right = parse_version(b);
    let len = left.len().max(right.len());
    left.resize(len, 0);
    right.resize(len, 0);
    left.cmp(&right)
}

/// Build a version string from a package version and an optional build
/// number: `("0.1.1", Some("9"))` → `"0.1.1-build.9"`, `("0.1.1", None)`
/// → `"0.1.1"`. Blank build numbers are treated as absent (local/dev builds).
fn full_version(pkg_version: &str, build: Option<&str>) -> String {
    match build.map(str::trim) {
        Some(b) if !b.is_empty() => format!("{pkg_version}-build.{b}"),
        _ => pkg_version.to_string(),
    }
}

/// The full version of the running binary: `CARGO_PKG_VERSION` plus the CI
/// build number embedded by build.rs (`HF_BUILD_NUMBER`), when present.
fn current_version() -> String {
    full_version(env!("CARGO_PKG_VERSION"), option_env!("HF_BUILD_NUMBER"))
}

/// Which release stream the updater should follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateSource {
    /// Latest non-prerelease release (built from `master`).
    Stable,
    /// Newest prerelease tagged `-dev.<run>` (built from `dev`).
    Dev,
}

impl UpdateSource {
    /// Parse the IPC argument. Missing/blank defaults to stable for
    /// compatibility; `main`/`master` are accepted aliases for stable.
    fn parse(value: Option<&str>) -> Result<Self, String> {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") | Some("stable") | Some("main") | Some("master") => Ok(Self::Stable),
            Some("dev") => Ok(Self::Dev),
            Some(other) => Err(format!(
                "unknown update source \"{other}\" (expected \"stable\" or \"dev\")"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Dev => "dev",
        }
    }
}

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

fn check_blocking(source: UpdateSource) -> Result<UpdateInfo, String> {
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
fn pinned_version() -> Option<String> {
    std::env::var(VERSION_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn install_blocking(app: &AppHandle, source: UpdateSource) -> Result<UpdateDone, String> {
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
fn extract_archive(archive_path: &Path, os: &str) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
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
fn icon_asset_names() -> &'static [&'static str] {
    if cfg!(target_os = "linux") {
        &["hivefield.png", "128x128.png"]
    } else if cfg!(target_os = "macos") {
        &["hivefield.icns"]
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_install_dir_is_home_local_bin_on_unix() {
        // Windows resolves LOCALAPPDATA instead; the unix branch is the one
        // exercised by install.sh's curl|sh flow.
        #[cfg(not(target_os = "windows"))]
        assert_eq!(
            default_install_dir(Some("/home/u".to_string()), None).unwrap(),
            "/home/u/.local/bin"
        );
    }

    #[test]
    fn default_install_dir_requires_home() {
        #[cfg(not(target_os = "windows"))]
        assert!(default_install_dir(None, None).is_err());
    }

    #[test]
    fn asset_name_matches_convention() {
        assert_eq!(
            asset_name("linux", "x86_64"),
            "hivefield-linux-x86_64.tar.gz"
        );
        assert_eq!(
            asset_name("linux", "aarch64"),
            "hivefield-linux-aarch64.tar.gz"
        );
        assert_eq!(
            asset_name("macos", "aarch64"),
            "hivefield-macos-aarch64.tar.gz"
        );
        assert_eq!(
            asset_name("windows", "x86_64"),
            "hivefield-windows-x86_64.exe"
        );
    }

    #[test]
    fn bin_name_gets_exe_suffix_on_windows() {
        assert_eq!(bin_name("windows"), "hivefield.exe");
        assert_eq!(bin_name("linux"), "hivefield");
        assert_eq!(bin_name("macos"), "hivefield");
    }

    #[test]
    fn embedded_contract_matches_the_public_constants() {
        let contract = asset_contract();
        assert_eq!(contract.repo, REPO);
        assert_eq!(contract.binary, BIN_NAME);
        assert_eq!(contract.checksums, CHECKSUMS_NAME);
        assert_eq!(contract.templates.fallback_binary, BIN_NAME);
        assert_eq!(
            format!("{}{}", contract.binary, contract.windows_binary_suffix),
            "hivefield.exe"
        );
    }

    #[test]
    fn asset_candidates_match_the_manifest_for_every_platform() {
        let contract = asset_contract();
        for os in &contract.platforms.os {
            for arch in &contract.platforms.arch {
                let candidates = asset_candidates(os, arch);
                let expected = vec![
                    asset_name(os, arch),
                    render_asset_template(&contract.templates.unix_binary, os, arch),
                    contract.templates.fallback_binary.clone(),
                ];
                assert_eq!(candidates, expected, "{os}-{arch}");
                // The canonical name is always first and platform-correct.
                assert_eq!(candidates[0], asset_name(os, arch));
                if os == "windows" {
                    assert_eq!(
                        candidates[0],
                        render_asset_template(&contract.templates.windows_binary, os, arch)
                    );
                    assert!(candidates[0].ends_with(".exe"));
                } else {
                    assert!(candidates[0].ends_with(".tar.gz"));
                }
            }
        }
    }

    #[test]
    fn manifest_covers_every_supported_platform_key() {
        // The runtime platform() only emits these keys; an asset name for a
        // key outside the manifest would fail to render meaningfully.
        let contract = asset_contract();
        for os in ["linux", "macos", "windows"] {
            assert!(contract.platforms.os.iter().any(|k| k == os), "{os}");
        }
        for arch in ["x86_64", "aarch64"] {
            assert!(contract.platforms.arch.iter().any(|k| k == arch), "{arch}");
        }
    }

    #[test]
    fn update_source_parses_aliases_and_rejects_unknown_values() {
        assert_eq!(UpdateSource::parse(None), Ok(UpdateSource::Stable));
        assert_eq!(UpdateSource::parse(Some("")), Ok(UpdateSource::Stable));
        assert_eq!(
            UpdateSource::parse(Some("stable")),
            Ok(UpdateSource::Stable)
        );
        assert_eq!(
            UpdateSource::parse(Some("master")),
            Ok(UpdateSource::Stable)
        );
        assert_eq!(UpdateSource::parse(Some("MAIN")), Ok(UpdateSource::Stable));
        assert_eq!(UpdateSource::parse(Some(" dev ")), Ok(UpdateSource::Dev));
        assert!(UpdateSource::parse(Some("nightly")).is_err());
    }

    #[test]
    fn dev_tags_are_recognized() {
        assert!(is_dev_tag("v0.2.0-dev.42"));
        assert!(!is_dev_tag("v0.2.0"));
        assert!(!is_dev_tag("v0.2.0-build.42"));
    }

    #[test]
    fn select_dev_release_skips_stable_releases() {
        let releases = serde_json::json!([
            {"tag_name": "v0.2.0"},
            {"tag_name": "v0.2.0-build.99"},
            {"tag_name": "v0.2.0-dev.42"},
            {"tag_name": "v0.2.0-dev.41"},
        ]);
        let selected = select_dev_release(releases.as_array().unwrap().clone()).unwrap();
        assert_eq!(selected["tag_name"], "v0.2.0-dev.42");
    }

    #[test]
    fn select_dev_release_returns_none_when_no_dev_build_exists() {
        let releases = serde_json::json!([{"tag_name": "v0.2.0"}]);
        assert!(select_dev_release(releases.as_array().unwrap().clone()).is_none());
    }

    #[test]
    fn checksums_url_points_at_the_release_manifest() {
        assert_eq!(
            checksums_url("0.2.0-build.9"),
            "https://github.com/TiWo2012/HiveField/releases/download/v0.2.0-build.9/checksums.txt"
        );
        assert_eq!(
            checksums_url("0.2.0-dev.42"),
            "https://github.com/TiWo2012/HiveField/releases/download/v0.2.0-dev.42/checksums.txt"
        );
    }

    #[test]
    fn parse_checksums_finds_the_asset_digest() {
        let text = "\
ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  hivefield-linux-x86_64.tar.gz
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  hivefield-macos-aarch64.tar.gz
";
        assert_eq!(
            parse_checksums(text, "hivefield-linux-x86_64.tar.gz").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(
            parse_checksums(text, "hivefield-macos-aarch64.tar.gz").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn parse_checksums_handles_uppercase_and_binary_markers() {
        let text = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD *hivefield\n";
        assert_eq!(
            parse_checksums(text, "hivefield").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn parse_checksums_ignores_missing_or_malformed_entries() {
        let text = "\
not-a-hash  hivefield-linux-x86_64.tar.gz
ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  hivefield-macos-aarch64.tar.gz
";
        // Wrong/malformed digest for the looked-up asset is not accepted...
        assert!(parse_checksums(text, "hivefield-linux-x86_64.tar.gz").is_none());
        // ...and an asset absent from the manifest yields nothing.
        assert!(parse_checksums(text, "hivefield-windows-x86_64.exe").is_none());
        assert!(parse_checksums("", "hivefield").is_none());
    }

    #[test]
    fn sha256_file_matches_the_known_digest_of_abc() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("abc");
        fs::write(&file, b"abc").unwrap();
        assert_eq!(
            sha256_file(&file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn parse_version_ignores_prefixes_and_suffixes() {
        assert_eq!(parse_version("0.1.1"), vec![0, 1, 1]);
        assert_eq!(parse_version("v0.1.1"), vec![0, 1, 1]);
        assert_eq!(parse_version("0.1.1-build.5"), vec![0, 1, 1, 5]);
        assert_eq!(parse_version("0.10.0"), vec![0, 10, 0]);
    }

    #[test]
    fn version_cmp_compares_numerically() {
        assert_eq!(version_cmp("0.1.1", "0.1.1"), Ordering::Equal);
        assert_eq!(version_cmp("0.1.1", "0.1.2"), Ordering::Less);
        assert_eq!(version_cmp("0.2.0", "0.10.0"), Ordering::Less);
        assert_eq!(version_cmp("0.1.2", "0.1.1"), Ordering::Greater);
        assert_eq!(version_cmp("0.1.1-build.5", "0.1.1"), Ordering::Greater);
        assert_eq!(version_cmp("v0.1.1", "0.1.1"), Ordering::Equal);
    }

    #[test]
    fn full_version_appends_build_number_when_present() {
        assert_eq!(full_version("0.1.1", Some("9")), "0.1.1-build.9");
        assert_eq!(full_version("0.1.1", Some(" 12 ")), "0.1.1-build.12");
    }

    #[test]
    fn full_version_omits_build_suffix_when_absent() {
        assert_eq!(full_version("0.1.1", None), "0.1.1");
        assert_eq!(full_version("0.1.1", Some("")), "0.1.1");
        assert_eq!(full_version("0.1.1", Some("   ")), "0.1.1");
    }

    #[test]
    fn current_version_always_starts_with_the_package_version() {
        assert!(current_version().starts_with(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn current_version_matches_the_embedded_build_number() {
        // Verifies build.rs wiring: when HF_BUILD_NUMBER is set at compile
        // time, current_version() must carry the same suffix release tags do.
        // Vacuously true when the env var is absent (local/dev builds).
        if let Some(build) = option_env!("HF_BUILD_NUMBER") {
            assert_eq!(
                current_version(),
                format!("{}-build.{}", env!("CARGO_PKG_VERSION"), build.trim())
            );
        }
    }

    #[test]
    fn same_release_tag_compares_equal_when_build_number_is_embedded() {
        // Regression: a release tag "v0.1.1-build.9" used to compare Greater
        // than the running "0.1.1" (no build number), so the updater claimed
        // an update was available even right after installing that release.
        // A binary built from the release embeds the build number and must
        // compare equal to its own tag.
        assert_eq!(
            version_cmp("0.1.1-build.9", &full_version("0.1.1", Some("9"))),
            Ordering::Equal
        );
        // A newer build of the same version still counts as an update.
        assert_eq!(
            version_cmp("0.1.1-build.10", &full_version("0.1.1", Some("9"))),
            Ordering::Greater
        );
        // And a newer version series wins over an older, higher build.
        assert_eq!(
            version_cmp("0.1.2-build.1", &full_version("0.1.1", Some("50"))),
            Ordering::Greater
        );
        // Without an embedded build number the tag still reads as newer — the
        // old bug, kept here to document what build.rs's HF_BUILD_NUMBER
        // embedding fixes.
        assert_eq!(
            version_cmp("0.1.1-build.9", &full_version("0.1.1", None)),
            Ordering::Greater
        );
    }

    fn release_json(assets: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "tag_name": "v0.2.0",
            "assets": assets.iter().map(|name| serde_json::json!({
                "name": name,
                "browser_download_url": format!("https://github.com/TiWo2012/HiveField/releases/download/v0.2.0/{name}"),
                "size": 1234,
            })).collect::<Vec<_>>(),
        })
    }

    #[test]
    fn select_asset_prefers_the_canonical_tarball() {
        let release = release_json(&[
            "hivefield-linux-x86_64.tar.gz",
            "hivefield-linux-x86_64",
            "hivefield-linux-x86_64.deb",
            "hivefield-linux-x86_64.AppImage",
        ]);
        let asset = select_asset(&release, "linux", "x86_64").expect("asset found");
        assert_eq!(asset.name, "hivefield-linux-x86_64.tar.gz");
        assert!(asset
            .url
            .starts_with("https://github.com/TiWo2012/HiveField"));
    }

    #[test]
    fn select_asset_falls_back_to_a_bare_binary() {
        let release = release_json(&["hivefield-macos-aarch64"]);
        let asset = select_asset(&release, "macos", "aarch64").expect("asset found");
        assert_eq!(asset.name, "hivefield-macos-aarch64");
    }

    #[test]
    fn select_asset_falls_back_to_a_plain_hivefield_binary() {
        // The repo's earlier releases publish the raw binary as `hivefield`.
        let release = release_json(&["hivefield", "hiveField.Terminal_0.1.1_amd64.AppImage"]);
        let asset = select_asset(&release, "linux", "x86_64").expect("asset found");
        assert_eq!(asset.name, "hivefield");
    }

    #[test]
    fn select_asset_prefers_windows_exe() {
        let release = release_json(&["hivefield-windows-x86_64.exe", "hivefield-windows-x86_64"]);
        let asset = select_asset(&release, "windows", "x86_64").expect("asset found");
        assert_eq!(asset.name, "hivefield-windows-x86_64.exe");
    }

    #[test]
    fn select_asset_returns_none_when_platform_is_missing() {
        let release = release_json(&["hivefield-linux-aarch64.tar.gz"]);
        assert!(select_asset(&release, "linux", "x86_64").is_none());
        assert!(select_asset(&release, "windows", "x86_64").is_none());
    }

    #[test]
    fn select_asset_ignores_unrelated_assets() {
        let release = release_json(&[
            "hivefield_0.2.0_amd64.deb",
            "hivefield-linux-x86_64.AppImage",
        ]);
        assert!(select_asset(&release, "linux", "x86_64").is_none());
    }

    #[test]
    fn select_asset_matches_the_real_repo_release() {
        // Snapshot of the asset list TiWo2012/HiveField's latest release
        // published (v0.1.1-build.9) when the updater was written.
        let release = serde_json::json!({
            "tag_name": "v0.1.1-build.9",
            "assets": [
                { "name": "hivefield", "browser_download_url": "https://github.com/TiWo2012/HiveField/releases/download/v0.1.1-build.9/hivefield", "size": 21294736 },
                { "name": "hiveField.Terminal-0.1.1-1.x86_64.rpm", "browser_download_url": "https://example.com/x.rpm", "size": 6380059 },
                { "name": "hiveField.Terminal_0.1.1_amd64.AppImage", "browser_download_url": "https://example.com/x.AppImage", "size": 80579064 },
                { "name": "hiveField.Terminal_0.1.1_amd64.deb", "browser_download_url": "https://example.com/x.deb", "size": 6376710 },
            ],
        });
        let asset = select_asset(&release, "linux", "x86_64").expect("asset found");
        assert_eq!(asset.name, "hivefield");
        assert_eq!(asset.size, 21294736);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_data_home_honors_the_env_override() {
        assert_eq!(
            xdg_data_home(
                Some("/custom/data".to_string()),
                Some("/home/u".to_string())
            )
            .unwrap(),
            PathBuf::from("/custom/data")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_data_home_defaults_to_home_local_share() {
        assert_eq!(
            xdg_data_home(None, Some("/home/u".to_string())).unwrap(),
            PathBuf::from("/home/u/.local/share")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_data_home_requires_home_without_override() {
        assert!(xdg_data_home(None, None).is_err());
        assert!(xdg_data_home(Some("  ".to_string()), None).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn desktop_entry_points_at_the_installed_binary() {
        let entry = desktop_entry(Path::new("/home/u/.local/bin/hivefield"), "hivefield");
        assert!(entry.contains("Exec=\"/home/u/.local/bin/hivefield\""));
        assert!(entry.contains("Icon=hivefield"));
        assert!(entry.contains("Type=Application"));
        assert!(entry.contains("Terminal=false"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn desktop_entry_quotes_exec_paths_with_spaces() {
        // The Desktop Entry spec requires quoting so install dirs containing
        // spaces (e.g. a custom HF_INSTALL_DIR) still resolve.
        let entry = desktop_entry(Path::new("/opt/My Apps/hivefield"), "hivefield");
        assert!(entry.contains("Exec=\"/opt/My Apps/hivefield\""));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn register_desktop_entry_writes_menu_entry_and_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let data_home = tmp.path().join("data");
        let bin = tmp.path().join("bin").join("hivefield");
        register_desktop_entry_in(&data_home, &bin, Some(&[1, 2, 3])).unwrap();

        let desktop = data_home.join("applications").join("hivefield.desktop");
        assert!(desktop.exists());
        let text = fs::read_to_string(&desktop).unwrap();
        assert!(text.contains(&format!("Exec=\"{}\"", bin.display())));
        assert!(text.contains("Icon=hivefield"));

        let icon = data_home
            .join("icons")
            .join("hicolor")
            .join("128x128")
            .join("apps")
            .join("hivefield.png");
        assert_eq!(fs::read(&icon).unwrap(), vec![1, 2, 3]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn embedded_icon_is_a_png_used_when_the_archive_has_none() {
        assert_eq!(&EMBEDDED_ICON_PNG[..8], b"\x89PNG\r\n\x1a\n");

        let tmp = tempfile::tempdir().unwrap();
        let data_home = tmp.path().join("data");
        let bin = tmp.path().join("bin").join("hivefield");
        register_desktop_entry_in(&data_home, &bin, Some(EMBEDDED_ICON_PNG)).unwrap();

        let icon = data_home
            .join("icons")
            .join("hicolor")
            .join("128x128")
            .join("apps")
            .join("hivefield.png");
        assert_eq!(fs::read(&icon).unwrap(), EMBEDDED_ICON_PNG);
        let text =
            fs::read_to_string(data_home.join("applications").join("hivefield.desktop")).unwrap();
        assert!(text.contains("Icon=hivefield"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn register_desktop_entry_without_icon_falls_back_to_a_generic_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let data_home = tmp.path().join("data");
        let bin = tmp.path().join("bin").join("hivefield");
        register_desktop_entry_in(&data_home, &bin, None).unwrap();

        let desktop = data_home.join("applications").join("hivefield.desktop");
        let text = fs::read_to_string(&desktop).unwrap();
        assert!(text.contains("Icon=utilities-terminal"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn extract_archive_returns_the_binary_and_icon_wherever_they_are_nested() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("release.tar.gz");
        let file = fs::File::create(&archive).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut tar = tar::Builder::new(encoder);
        let mut bin_header = tar::Header::new_gnu();
        bin_header.set_size(4);
        bin_header.set_mode(0o755);
        bin_header.set_cksum();
        tar.append_data(&mut bin_header, "release/hivefield", &b"BIN\0"[..])
            .unwrap();
        let mut icon_header = tar::Header::new_gnu();
        icon_header.set_size(3);
        icon_header.set_mode(0o644);
        icon_header.set_cksum();
        tar.append_data(&mut icon_header, "release/hivefield.png", &b"ICO"[..])
            .unwrap();
        let encoder = tar.into_inner().unwrap();
        encoder.finish().unwrap();

        let (bin, icon) = extract_archive(&archive, "linux").unwrap();
        assert_eq!(bin, b"BIN\0");
        assert_eq!(icon.as_deref(), Some(&b"ICO"[..]));
    }

    #[test]
    fn extract_archive_returns_none_icon_when_archive_has_no_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("release.tar.gz");
        let file = fs::File::create(&archive).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut tar = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, "hivefield", &b"BIN"[..])
            .unwrap();
        let encoder = tar.into_inner().unwrap();
        encoder.finish().unwrap();

        let (bin, icon) = extract_archive(&archive, "linux").unwrap();
        assert_eq!(bin, b"BIN");
        assert!(icon.is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn info_plist_contains_required_keys_and_version() {
        let plist = info_plist("0.1.2-build.12");
        assert!(plist.contains("<key>CFBundleIdentifier</key>"));
        assert!(plist.contains("<string>dev.hivefield.terminal</string>"));
        assert!(plist.contains("<key>CFBundleExecutable</key>"));
        assert!(plist.contains("<string>hivefield</string>"));
        assert!(plist.contains("<string>0.1.2-build.12</string>"));
        assert!(plist.contains("<key>CFBundleShortVersionString</key>"));
        // The short version string drops the build suffix Finder shows.
        assert!(plist.contains("<string>0.1.2</string>"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn info_plist_keeps_versions_without_a_build_suffix() {
        let plist = info_plist("0.2.0");
        assert!(plist.contains("<string>0.2.0</string>"));
        assert!(!plist.contains("build"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn register_app_bundle_writes_bundle_structure_and_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let apps_dir = tmp.path().join("Applications");
        let bin = tmp.path().join("bin").join("hivefield");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, b"BIN").unwrap();

        register_app_bundle_in(&apps_dir, &bin, "0.1.2-build.12", Some(&[1, 2, 3])).unwrap();

        let app = apps_dir.join("hiveField Terminal.app");
        assert!(app
            .join("Contents")
            .join("MacOS")
            .join("hivefield")
            .exists());
        assert_eq!(
            fs::read(app.join("Contents").join("MacOS").join("hivefield")).unwrap(),
            b"BIN"
        );
        let plist = fs::read_to_string(app.join("Contents").join("Info.plist")).unwrap();
        assert!(plist.contains("<string>0.1.2-build.12</string>"));
        assert_eq!(
            fs::read(app.join("Contents").join("Resources").join("icon.icns")).unwrap(),
            vec![1, 2, 3]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn register_app_bundle_replaces_the_previous_bundle_on_update() {
        let tmp = tempfile::tempdir().unwrap();
        let apps_dir = tmp.path().join("Applications");
        let bin = tmp.path().join("bin").join("hivefield");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, b"BIN").unwrap();

        register_app_bundle_in(&apps_dir, &bin, "0.1.2-build.12", Some(&[1, 2, 3])).unwrap();
        // A newer release with no icon: the plist version must move forward
        // and the stale icon must be gone, not merged with the old bundle.
        register_app_bundle_in(&apps_dir, &bin, "0.2.0-build.13", None).unwrap();

        let app = apps_dir.join("hiveField Terminal.app");
        let plist = fs::read_to_string(app.join("Contents").join("Info.plist")).unwrap();
        assert!(plist.contains("<string>0.2.0-build.13</string>"));
        assert!(!plist.contains("0.1.2"));
        assert!(!app
            .join("Contents")
            .join("Resources")
            .join("icon.icns")
            .exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn extract_archive_pulls_the_icns_on_macos() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("release.tar.gz");
        let file = fs::File::create(&archive).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut tar = tar::Builder::new(encoder);
        let mut bin_header = tar::Header::new_gnu();
        bin_header.set_size(4);
        bin_header.set_mode(0o755);
        bin_header.set_cksum();
        tar.append_data(&mut bin_header, "release/hivefield", &b"BIN\0"[..])
            .unwrap();
        let mut icns_header = tar::Header::new_gnu();
        icns_header.set_size(3);
        icns_header.set_mode(0o644);
        icns_header.set_cksum();
        tar.append_data(&mut icns_header, "release/hivefield.icns", &b"ICN"[..])
            .unwrap();
        let encoder = tar.into_inner().unwrap();
        encoder.finish().unwrap();

        let (bin, icon) = extract_archive(&archive, "macos").unwrap();
        assert_eq!(bin, b"BIN\0");
        assert_eq!(icon.as_deref(), Some(&b"ICN"[..]));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn start_menu_programs_dir_resolves_under_appdata() {
        assert_eq!(
            start_menu_programs_dir(Some("C:\\Users\\u\\AppData\\Roaming".to_string())).unwrap(),
            PathBuf::from(
                "C:\\Users\\u\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs"
            )
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn start_menu_programs_dir_requires_appdata() {
        assert!(start_menu_programs_dir(None).is_err());
    }
}
