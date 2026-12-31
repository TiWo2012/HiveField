//! Built-in updater for the native app.
//!
//! Ported from the Tauri backend's updater (`src-tauri/src/updater/` and
//! `src-tauri/src/net.rs`) without any Tauri dependency. It talks to the
//! GitHub releases feed for `TiWo2012/HiveField` with `ureq` (v3), follows the
//! asset naming contract in the repo-root `install-assets.json` (embedded at
//! compile time), verifies downloads against the release's `checksums.txt`
//! (SHA-256), and unpacks the archive into a staging directory under
//! `<config>/dev.hivefield.terminal/updates/<version>/`.
//!
//! The updater never overwrites the running binary on its own. Installing a
//! staged binary is an explicit step (`--apply-update <staged> <target>` or
//! the `apply_update` helper), which replaces the target via an atomic rename.
//!
//! Network failures are always returned as `Err(String)` — nothing here
//! panics on bad HTTP responses, malformed JSON or truncated archives.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// GitHub repository that hosts releases (shared with install.sh/install.ps1).
pub const REPO: &str = "TiWo2012/HiveField";
/// GitHub Releases API base URL.
pub const API_BASE: &str = "https://api.github.com";
/// Name of the per-release SHA-256 manifest (shared with install.sh/install.ps1).
#[allow(dead_code)]
pub const CHECKSUMS_NAME: &str = "checksums.txt";
/// Name of the installed executable (`.exe` suffix added on Windows).
#[allow(dead_code)]
pub const BIN_NAME: &str = "hivefield";
/// Environment variable that disables the automatic startup update check.
pub const NO_UPDATE_CHECK_ENV: &str = "HIVEFIELD_NO_UPDATE_CHECK";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// The checked-in release-asset naming contract (repo-root
/// `install-assets.json`), embedded so the binary can never disagree with it.
const ASSET_CONTRACT_JSON: &str = include_str!("../../../install-assets.json");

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

#[derive(serde::Deserialize)]
struct AssetContract {
    binary: String,
    #[serde(rename = "windowsBinarySuffix")]
    windows_binary_suffix: String,
    checksums: String,
    templates: AssetTemplates,
}

fn asset_contract() -> &'static AssetContract {
    static CONTRACT: std::sync::OnceLock<AssetContract> = std::sync::OnceLock::new();
    CONTRACT.get_or_init(|| {
        serde_json::from_str(ASSET_CONTRACT_JSON)
            .expect("install-assets.json is embedded and must be valid JSON")
    })
}

fn render_asset_template(template: &str, os: &str, arch: &str) -> String {
    template
        .replace("{os}", os)
        .replace("{arch}", arch)
        .replace("{bin}", &asset_contract().binary)
}

/// The installed executable's file name for a platform.
pub fn bin_name(os: &str) -> String {
    let contract = asset_contract();
    if os == "windows" {
        format!("{}{}", contract.binary, contract.windows_binary_suffix)
    } else {
        contract.binary.clone()
    }
}

/// Canonical asset file name for a platform (from `install-assets.json`).
pub fn asset_name(os: &str, arch: &str) -> String {
    let templates = &asset_contract().templates;
    let template = if os == "windows" {
        &templates.windows_binary
    } else {
        &templates.unix_archive
    };
    render_asset_template(template, os, arch)
}

/// Asset names to try for a platform, in preference order: the canonical
/// asset, then a bare `hivefield-<os>-<arch>` binary, then a plain
/// `hivefield` binary (older releases). Mirrors the Tauri updater and
/// install.sh.
pub fn asset_candidates(os: &str, arch: &str) -> Vec<String> {
    let templates = &asset_contract().templates;
    let mut names = vec![
        asset_name(os, arch),
        render_asset_template(&templates.unix_binary, os, arch),
        render_asset_template(&templates.fallback_binary, os, arch),
    ];
    names.dedup();
    names
}

/// One release asset from the GitHub API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// The running platform's `(os, arch)` keys used in release asset names.
pub fn current_platform() -> Result<(&'static str, &'static str), String> {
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

/// The running binary's version, `CARGO_PKG_VERSION` (0.2.0 today).
pub fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// A release that is newer than the running version and has a matching asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    /// Version without the leading `v` (e.g. `0.3.0`).
    pub version: String,
    /// Release tag as published (e.g. `v0.3.0`).
    pub tag: String,
    /// Release name/title, when present.
    pub name: Option<String>,
    /// Release notes (body), when present.
    pub notes: Option<String>,
    /// Whether the release is marked as a prerelease.
    pub prerelease: bool,
    /// The asset selected for this platform.
    pub asset: ReleaseAsset,
    /// Download URL of the release's `checksums.txt`.
    pub checksums_url: String,
}

// ---------------------------------------------------------------------------
// Version comparison
// ---------------------------------------------------------------------------

fn parse_semver(v: &str) -> Option<semver::Version> {
    let trimmed = v.trim();
    let stripped = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    semver::Version::parse(stripped).ok()
}

/// Numeric-component fallback for non-semver version strings, like the old
/// updater's `parse_version`: `"v0.1.1-build.5"` -> `[0, 1, 1, 5]`.
fn numeric_version(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

/// Whether `candidate` is strictly newer than `current`. Uses semver (leading
/// `v` ignored; prereleases sort before their release, build metadata is
/// ignored); falls back to numeric component comparison for non-semver tags.
pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(mut cur), Some(mut cand)) => {
            // Build metadata is ignored for precedence.
            cur.build = semver::BuildMetadata::EMPTY;
            cand.build = semver::BuildMetadata::EMPTY;
            cand > cur
        }
        _ => {
            let mut left = numeric_version(current);
            let mut right = numeric_version(candidate);
            if right.is_empty() {
                return false;
            }
            let len = left.len().max(right.len());
            left.resize(len, 0);
            right.resize(len, 0);
            right > left
        }
    }
}

/// Parse a GitHub release JSON object into `(tag, version, name, notes,
/// prerelease, assets)`; returns `None` for unusable releases (drafts or
/// entries without a tag).
#[allow(clippy::type_complexity)]
fn parse_release(
    value: &serde_json::Value,
) -> Option<(
    String,
    String,
    Option<String>,
    Option<String>,
    bool,
    Vec<ReleaseAsset>,
)> {
    if value
        .get("draft")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let tag = value.get("tag_name")?.as_str()?.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let name = value
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty());
    let notes = value
        .get("body")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty());
    let prerelease = value
        .get("prerelease")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let mut assets = Vec::new();
    if let Some(list) = value.get("assets").and_then(serde_json::Value::as_array) {
        for asset in list {
            let Some(name) = asset.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            assets.push(ReleaseAsset {
                name: name.to_string(),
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
    Some((tag, version, name, notes, prerelease, assets))
}

/// Pick the release asset matching a platform from the release's assets:
/// the canonical `hivefield-<os>-<arch>.tar.gz` (or `.exe` on Windows) first,
/// then a bare `hivefield-<os>-<arch>` binary, then a plain `hivefield`
/// binary. Checksums, other platforms/arches and unrelated files are skipped.
pub fn select_asset(
    release_assets: &[ReleaseAsset],
    target_os: &str,
    target_arch: &str,
) -> Option<ReleaseAsset> {
    for wanted in asset_candidates(target_os, target_arch) {
        if let Some(asset) = release_assets.iter().find(|a| a.name == wanted) {
            return Some(asset.clone());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Checksums
// ---------------------------------------------------------------------------

/// Parse a `sha256sum`-format manifest into `filename -> lowercase sha256`.
/// Accepts `<hex>  <filename>` and `<hex> *<filename>` lines (two or more
/// spaces or any whitespace); malformed lines and non-64-hex digests are
/// skipped. The first valid entry for a name wins.
pub fn parse_checksums(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(hash) = fields.next() else { continue };
        let Some(file) = fields.next() else { continue };
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let file = file.strip_prefix('*').unwrap_or(file);
        let file = file.strip_prefix("./").unwrap_or(file);
        if file.is_empty() {
            continue;
        }
        out.entry(file.to_string())
            .or_insert_with(|| hash.to_ascii_lowercase());
    }
    out
}

#[allow(dead_code)]
fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Verify `bytes` against an expected SHA-256 hex digest (case-insensitive).
#[allow(dead_code)]
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    let expected = expected_hex.trim().to_ascii_lowercase();
    expected.len() == 64
        && expected.chars().all(|c| c.is_ascii_hexdigit())
        && sha256_hex(bytes) == expected
}

/// SHA-256 of a file, streamed so large archives are not held in memory.
pub fn sha256_file(path: &Path) -> Result<String, String> {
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
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

// ---------------------------------------------------------------------------
// Safe archive extraction
// ---------------------------------------------------------------------------

/// Validate an archive entry path: only normal relative components are
/// allowed (`..`, absolute paths, root/prefix components and empty paths are
/// rejected; `.` components such as a leading `./` are skipped).
pub fn safe_relative_path(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Extract a `.tar.gz` archive into `dest_dir`, rejecting any entry whose
/// path escapes `dest_dir` (absolute paths, `..`), and rejecting symlinks,
/// hard links and device/fifo entries. Returns the list of extracted regular
/// files (relative to `dest_dir`).
pub fn extract_tar_gz(archive_path: &Path, dest_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let open_archive = || -> Result<tar::Archive<flate2::read::GzDecoder<fs::File>>, String> {
        let file = fs::File::open(archive_path)
            .map_err(|e| format!("failed to open {}: {e}", archive_path.display()))?;
        Ok(tar::Archive::new(flate2::read::GzDecoder::new(file)))
    };
    // First pass: validate every entry (path + type) before writing anything,
    // so a malicious entry late in the archive cannot leave partial output.
    {
        let mut archive = open_archive()?;
        let entries = archive
            .entries()
            .map_err(|e| format!("failed to read archive: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("failed to read archive entry: {e}"))?;
            let raw_path = entry
                .path()
                .map_err(|e| format!("invalid archive entry path: {e}"))?
                .into_owned();
            let rel = safe_relative_path(&raw_path).ok_or_else(|| {
                format!("refusing unsafe archive entry path: {}", raw_path.display())
            })?;
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                continue;
            }
            if !kind.is_file() {
                return Err(format!(
                    "refusing non-regular archive entry: {}",
                    raw_path.display()
                ));
            }
            if !dest_dir.join(&rel).starts_with(dest_dir) {
                return Err(format!(
                    "refusing archive entry outside staging dir: {}",
                    raw_path.display()
                ));
            }
        }
    }
    // Second pass: extract the validated entries.
    let mut archive = open_archive()?;
    fs::create_dir_all(dest_dir)
        .map_err(|e| format!("failed to create {}: {e}", dest_dir.display()))?;
    let mut files = Vec::new();
    let entries = archive
        .entries()
        .map_err(|e| format!("failed to read archive: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("failed to read archive entry: {e}"))?;
        let raw_path = entry
            .path()
            .map_err(|e| format!("invalid archive entry path: {e}"))?
            .into_owned();
        let rel = safe_relative_path(&raw_path)
            .ok_or_else(|| format!("refusing unsafe archive entry path: {}", raw_path.display()))?;
        let kind = entry.header().entry_type();
        let dest = dest_dir.join(&rel);
        if kind.is_dir() {
            fs::create_dir_all(&dest)
                .map_err(|e| format!("failed to create {}: {e}", dest.display()))?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
        }
        entry
            .unpack(&dest)
            .map_err(|e| format!("failed to extract {}: {e}", raw_path.display()))?;
        files.push(rel);
    }
    Ok(files)
}

/// Find the executable among extracted files: prefer `bin` at the top level,
/// then any nested file with that name, then the canonical asset names.
fn find_staged_binary(dest_dir: &Path, files: &[PathBuf], os: &str) -> Option<PathBuf> {
    let wanted = bin_name(os);
    let mut named: Vec<&PathBuf> = files
        .iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()) == Some(wanted.as_str()))
        .collect();
    named.sort_by_key(|p| (p.components().count(), p.to_string_lossy().to_lowercase()));
    if let Some(rel) = named.first() {
        return Some(dest_dir.join(rel));
    }
    // Older tarballs may ship the binary under the platform-specific name.
    let alt: Vec<String> = asset_candidates(os, std::env::consts::ARCH)
        .into_iter()
        .filter(|n| !n.ends_with(".tar.gz"))
        .collect();
    for p in files {
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if alt.iter().any(|a| a == name) {
                return Some(dest_dir.join(p));
            }
        }
    }
    None
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)
        .map_err(|e| format!("failed to stat {}: {e}", path.display()))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).map_err(|e| format!("failed to chmod {}: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

fn http_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .user_agent(concat!("hivefield/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_body(Some(READ_TIMEOUT))
        .http_status_as_error(false)
        .build();
    ureq::Agent::new_with_config(config)
}

fn get_text(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| format!("GET {url} failed: {e}"))?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(format!("GET {url} returned HTTP {status}: {}", text.trim()));
    }
    Ok(text)
}

fn download_to_file(agent: &ureq::Agent, url: &str, dest: &Path) -> Result<(), String> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| format!("GET {url} failed: {e}"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("GET {url} returned HTTP {status}"));
    }
    let mut file =
        fs::File::create(dest).map_err(|e| format!("failed to create {}: {e}", dest.display()))?;
    let mut reader = response.body_mut().as_reader();
    let mut buf = [0u8; 256 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("download of {url} failed: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("failed to write {}: {e}", dest.display()))?;
    }
    file.flush()
        .map_err(|e| format!("failed to flush {}: {e}", dest.display()))
}

// ---------------------------------------------------------------------------
// Check for updates
// ---------------------------------------------------------------------------

/// Query the GitHub releases feed for `repo` and return the newest release
/// that is newer than `current_version` and has a matching asset.
///
/// `allow_prerelease` controls whether releases flagged `prerelease` (and
/// semver prerelease tags) are considered.
pub fn check_for_update(
    repo: &str,
    current_version: &str,
    allow_prerelease: bool,
) -> Result<Option<UpdateInfo>, String> {
    let (os, arch) = current_platform()?;
    check_for_update_with(API_BASE, repo, current_version, allow_prerelease, os, arch)
}

/// Like `check_for_update`, with an explicit API base URL and platform so
/// tests can point it at a local HTTP fixture. `api_base` is the GitHub API
/// root (requests go to `<api_base>/repos/<repo>/releases?per_page=30`).
pub fn check_for_update_with(
    api_base: &str,
    repo: &str,
    current_version: &str,
    allow_prerelease: bool,
    target_os: &str,
    target_arch: &str,
) -> Result<Option<UpdateInfo>, String> {
    let url = format!(
        "{}/repos/{}/releases?per_page=30",
        api_base.trim_end_matches('/'),
        repo.trim_matches('/')
    );
    let agent = http_agent();
    let text = get_text(&agent, &url)?;
    let releases: Vec<serde_json::Value> = serde_json::from_str(&text)
        .map_err(|e| format!("failed to parse GitHub releases JSON: {e}"))?;

    let mut best: Option<(semver::Version, UpdateInfo)> = None;
    for value in &releases {
        let Some((tag, version, name, notes, prerelease, assets)) = parse_release(value) else {
            continue;
        };
        if prerelease && !allow_prerelease {
            continue;
        }
        if !allow_prerelease && parse_semver(&version).is_some_and(|v| !v.pre.is_empty()) {
            continue;
        }
        if !is_newer(current_version, &tag) {
            continue;
        }
        let Some(asset) = select_asset(&assets, target_os, target_arch) else {
            continue;
        };
        let checksums_url = assets
            .iter()
            .find(|a| a.name == asset_contract().checksums)
            .map(|a| a.url.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "https://github.com/{repo}/releases/download/{tag}/{}",
                    asset_contract().checksums
                )
            });
        let info = UpdateInfo {
            version: version.clone(),
            tag: tag.clone(),
            name,
            notes,
            prerelease,
            asset,
            checksums_url,
        };
        let key = parse_semver(&version).unwrap_or_else(|| semver::Version::new(0, 0, 0));
        let replace = match &best {
            None => true,
            Some((best_key, _)) => key > *best_key,
        };
        if replace {
            best = Some((key, info));
        }
    }
    Ok(best.map(|(_, info)| info))
}

// ---------------------------------------------------------------------------
// Download, verify, stage
// ---------------------------------------------------------------------------

fn is_safe_path_segment(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.contains('/')
        && !s.contains('\\')
        && !s.contains('\0')
}

/// Download the selected release asset, verify its SHA-256 against the
/// release's `checksums.txt`, and unpack it into
/// `<config_dir>/updates/<version>/staged/`. Returns the path to the staged
/// binary. The running executable is never touched.
///
/// `checksums_url` overrides `update.checksums_url` when given.
pub fn download_and_stage(
    update: &UpdateInfo,
    config_dir: &Path,
    checksums_url: Option<&str>,
) -> Result<PathBuf, String> {
    if !is_safe_path_segment(&update.version) {
        return Err(format!(
            "refusing unsafe version string: {}",
            update.version
        ));
    }
    if !is_safe_path_segment(&update.asset.name) {
        return Err(format!("refusing unsafe asset name: {}", update.asset.name));
    }
    if update.asset.url.is_empty() {
        return Err(format!(
            "release asset {} has no download URL",
            update.asset.name
        ));
    }
    let checksums_url = checksums_url.unwrap_or(&update.checksums_url);
    let agent = http_agent();

    let checksums_text = get_text(&agent, checksums_url).map_err(|e| {
        format!(
            "release {} does not publish {}; refusing to install an unverified binary: {e}",
            update.tag,
            asset_contract().checksums
        )
    })?;
    let checksums = parse_checksums(&checksums_text);
    let expected = checksums.get(&update.asset.name).cloned().ok_or_else(|| {
        format!(
            "{} for release {} has no valid entry for {}; refusing to install",
            asset_contract().checksums,
            update.tag,
            update.asset.name
        )
    })?;

    let version_dir = config_dir.join("updates").join(&update.version);
    if version_dir.exists() {
        fs::remove_dir_all(&version_dir)
            .map_err(|e| format!("failed to clear staging dir {}: {e}", version_dir.display()))?;
    }
    let downloads = version_dir.join("downloads");
    let staged = version_dir.join("staged");
    fs::create_dir_all(&downloads)
        .map_err(|e| format!("failed to create {}: {e}", downloads.display()))?;
    fs::create_dir_all(&staged)
        .map_err(|e| format!("failed to create {}: {e}", staged.display()))?;

    let archive_path = downloads.join(&update.asset.name);
    download_to_file(&agent, &update.asset.url, &archive_path)?;
    let actual = sha256_file(&archive_path)?;
    if actual != expected {
        let _ = fs::remove_file(&archive_path);
        return Err(format!(
            "SHA-256 mismatch for {} (expected {expected}, got {actual}); refusing to install",
            update.asset.name
        ));
    }
    log::info!("verified SHA-256 for {} ({actual})", update.asset.name);

    let os = if update.asset.name.ends_with(".exe") || update.asset.name.contains("windows") {
        "windows"
    } else {
        "linux"
    };
    let lower = update.asset.name.to_ascii_lowercase();
    let binary = if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let files = extract_tar_gz(&archive_path, &staged)?;
        find_staged_binary(&staged, &files, os).ok_or_else(|| {
            format!(
                "archive {} did not contain a {} executable",
                update.asset.name,
                bin_name(os)
            )
        })?
    } else if lower.ends_with(".zip") {
        return Err(format!(
            "zip release asset {} is not supported by this build",
            update.asset.name
        ));
    } else {
        // A bare binary: copy it into the staging directory under the
        // canonical executable name.
        let dest = staged.join(bin_name(os));
        fs::copy(&archive_path, &dest)
            .map_err(|e| format!("failed to stage {}: {e}", dest.display()))?;
        dest
    };
    make_executable(&binary)?;
    log::info!("staged update {} at {}", update.version, binary.display());
    Ok(binary)
}

/// Explicitly install a staged binary over `target`: copies to a temporary
/// sibling and renames it into place (atomic on the same filesystem).
pub fn apply_update(staged: &Path, target: &Path) -> Result<(), String> {
    if !staged.is_file() {
        return Err(format!("staged binary not found: {}", staged.display()));
    }
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let tmp = target.with_extension("update-tmp");
    fs::copy(staged, &tmp).map_err(|e| {
        format!(
            "failed to copy {} to {}: {e}",
            staged.display(),
            tmp.display()
        )
    })?;
    make_executable(&tmp)?;
    fs::rename(&tmp, target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("failed to replace {}: {e}", target.display())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Automatic startup check policy
// ---------------------------------------------------------------------------

/// Pure policy for the automatic startup check: debug builds and
/// `HIVEFIELD_NO_UPDATE_CHECK=1` skip it; release builds otherwise run one
/// silent background check.
pub fn auto_check_enabled_for(debug_build: bool, env_value: Option<&str>) -> bool {
    if debug_build {
        return false;
    }
    !matches!(env_value.map(str::trim), Some("1"))
}

/// Whether the running build should perform the automatic startup check.
pub fn auto_check_enabled() -> bool {
    auto_check_enabled_for(
        cfg!(debug_assertions),
        std::env::var(NO_UPDATE_CHECK_ENV).ok().as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "hivefield-updater-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn asset(name: &str) -> ReleaseAsset {
        ReleaseAsset {
            name: name.into(),
            url: format!("https://example.invalid/{name}"),
            size: 10,
        }
    }

    // ---- version comparison ----

    #[test]
    fn is_newer_handles_semver_and_leading_v() {
        assert!(is_newer("0.2.0", "v0.3.0"));
        assert!(is_newer("0.2.0", "0.2.1"));
        assert!(is_newer("0.2.0", "0.10.0"));
        assert!(is_newer("v0.2.0", "v0.3.0"));
        assert!(!is_newer("0.2.0", "v0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.3.0", "0.2.9"));
        assert!(!is_newer("0.3.0", "0.3.0+build.7"));
        assert!(is_newer("0.2.0", "0.3.0-beta.1"));
        assert!(is_newer("0.3.0-beta.1", "0.3.0"));
        assert!(is_newer("0.3.0-beta.1", "0.3.0-beta.2"));
        assert!(!is_newer("0.3.0", "0.3.0-rc.1"));
        // Semver prerelease tags sort before their release.
        assert!(!is_newer("0.2.0", "0.2.0-build.5"));
        // Non-semver fallback still compares numeric components.
        assert!(is_newer("0.2.0", "0.2.0_build_5"));
        assert!(!is_newer("0.2.0", "not-a-version"));
        assert!(!is_newer("0.2.0", ""));
    }

    // ---- asset selection ----

    #[test]
    fn asset_names_follow_install_assets_contract() {
        assert_eq!(
            asset_name("linux", "x86_64"),
            "hivefield-linux-x86_64.tar.gz"
        );
        assert_eq!(
            asset_name("macos", "aarch64"),
            "hivefield-macos-aarch64.tar.gz"
        );
        assert_eq!(
            asset_name("windows", "x86_64"),
            "hivefield-windows-x86_64.exe"
        );
        assert_eq!(bin_name("linux"), "hivefield");
        assert_eq!(bin_name("windows"), "hivefield.exe");
        assert_eq!(
            asset_candidates("linux", "x86_64"),
            vec![
                "hivefield-linux-x86_64.tar.gz",
                "hivefield-linux-x86_64",
                "hivefield"
            ]
        );
    }

    #[test]
    fn select_asset_picks_platform_asset_and_skips_unrelated_files() {
        let assets = vec![
            asset("checksums.txt"),
            asset("README.md"),
            asset("hivefield-windows-x86_64.exe"),
            asset("hivefield-linux-aarch64.tar.gz"),
            asset("hivefield-linux-x86_64.tar.gz"),
            asset("hivefield-macos-x86_64.tar.gz"),
            asset("hivefield-macos-aarch64.tar.gz"),
            asset("hivefield-linux-x86_64"),
        ];
        assert_eq!(
            select_asset(&assets, "linux", "x86_64").unwrap().name,
            "hivefield-linux-x86_64.tar.gz"
        );
        assert_eq!(
            select_asset(&assets, "linux", "aarch64").unwrap().name,
            "hivefield-linux-aarch64.tar.gz"
        );
        assert_eq!(
            select_asset(&assets, "macos", "x86_64").unwrap().name,
            "hivefield-macos-x86_64.tar.gz"
        );
        assert_eq!(
            select_asset(&assets, "macos", "aarch64").unwrap().name,
            "hivefield-macos-aarch64.tar.gz"
        );
        assert_eq!(
            select_asset(&assets, "windows", "x86_64").unwrap().name,
            "hivefield-windows-x86_64.exe"
        );
        assert!(select_asset(&assets, "windows", "aarch64").is_none());
        // Only unrelated files: no match.
        let junk = vec![
            asset("checksums.txt"),
            asset("hivefield-freebsd-x86_64.tar.gz"),
            asset("notes.txt"),
        ];
        assert!(select_asset(&junk, "linux", "x86_64").is_none());
        assert!(select_asset(&[], "linux", "x86_64").is_none());
    }

    #[test]
    fn select_asset_falls_back_to_bare_binary_then_plain_name() {
        let bare = vec![asset("checksums.txt"), asset("hivefield-linux-x86_64")];
        assert_eq!(
            select_asset(&bare, "linux", "x86_64").unwrap().name,
            "hivefield-linux-x86_64"
        );
        let plain = vec![asset("checksums.txt"), asset("hivefield")];
        assert_eq!(
            select_asset(&plain, "linux", "x86_64").unwrap().name,
            "hivefield"
        );
        let both = vec![asset("hivefield"), asset("hivefield-linux-x86_64")];
        assert_eq!(
            select_asset(&both, "linux", "x86_64").unwrap().name,
            "hivefield-linux-x86_64"
        );
    }

    // ---- checksums ----

    #[test]
    fn parse_checksums_accepts_sha256sum_lines_and_skips_junk() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let upper = abc.to_ascii_uppercase();
        let text = format!(
            "# comment\n{upper}  hivefield-linux-x86_64.tar.gz\n{abc} *hivefield-windows-x86_64.exe\n\
             deadbeef  short.txt\n{abc}  too-few-columns-is-fine.txt\nnothex {abc}  ignored.txt\n\
             {abc}  ./hivefield-macos-aarch64.tar.gz\n"
        );
        let map = parse_checksums(&text);
        assert_eq!(
            map.get("hivefield-linux-x86_64.tar.gz").map(String::as_str),
            Some(abc)
        );
        assert_eq!(
            map.get("hivefield-windows-x86_64.exe").map(String::as_str),
            Some(abc)
        );
        assert_eq!(
            map.get("hivefield-macos-aarch64.tar.gz")
                .map(String::as_str),
            Some(abc)
        );
        assert_eq!(map.get("short.txt"), None);
        assert!(!map.contains_key("ignored.txt"));
        assert!(parse_checksums("").is_empty());
    }

    #[test]
    fn verify_sha256_matches_known_vector_and_rejects_bad_digests() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_sha256(b"abc", abc));
        assert!(verify_sha256(b"abc", &abc.to_ascii_uppercase()));
        assert!(!verify_sha256(b"abcd", abc));
        assert!(!verify_sha256(b"abc", "deadbeef"));
        assert!(!verify_sha256(b"abc", &format!("z{}", &abc[1..])));
        assert!(!verify_sha256(b"abc", ""));
    }

    // ---- archive extraction ----

    fn make_tar_gz(
        entries: &[(&str, &[u8])],
        extra_headers: impl FnOnce(&mut tar::Builder<flate2::write::GzEncoder<Vec<u8>>>),
    ) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        extra_headers(&mut builder);
        let encoder = builder.into_inner().unwrap();
        encoder.finish().unwrap()
    }

    fn raw_entry(
        builder: &mut tar::Builder<flate2::write::GzEncoder<Vec<u8>>>,
        name: &[u8],
        data: &[u8],
        typeflag: u8,
    ) {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::new(typeflag));
        {
            let gnu = header.as_gnu_mut().unwrap();
            gnu.name[..name.len()].copy_from_slice(name);
        }
        header.set_cksum();
        builder.append(&header, data).unwrap();
    }

    #[test]
    fn safe_relative_path_rejects_traversal_and_absolute_paths() {
        assert_eq!(
            safe_relative_path(Path::new("hivefield")),
            Some(PathBuf::from("hivefield"))
        );
        assert_eq!(
            safe_relative_path(Path::new("./bin/hivefield")),
            Some(PathBuf::from("bin/hivefield"))
        );
        assert_eq!(safe_relative_path(Path::new("../evil")), None);
        assert_eq!(safe_relative_path(Path::new("a/../../evil")), None);
        assert_eq!(safe_relative_path(Path::new("/etc/passwd")), None);
        assert_eq!(safe_relative_path(Path::new("")), None);
        assert_eq!(safe_relative_path(Path::new("./")), None);
    }

    #[test]
    fn extracts_tar_gz_and_finds_binary() {
        let dir = temp_dir("extract");
        let bytes = make_tar_gz(
            &[
                ("./hivefield", b"#!/bin/sh\necho new\n"),
                ("./share/readme.txt", b"hi"),
            ],
            |_| {},
        );
        let archive = dir.join("hivefield-linux-x86_64.tar.gz");
        fs::write(&archive, bytes).unwrap();
        let staged = dir.join("staged");
        let files = extract_tar_gz(&archive, &staged).unwrap();
        assert_eq!(files.len(), 2);
        let bin = find_staged_binary(&staged, &files, "linux").expect("binary");
        assert_eq!(fs::read_to_string(&bin).unwrap(), "#!/bin/sh\necho new\n");
        make_executable(&bin).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&bin).unwrap().permissions().mode() & 0o111,
                0o111
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_malicious_archive_entries() {
        let dir = temp_dir("malicious");
        for (label, name, typeflag) in [
            ("traversal", b"../evil".as_slice(), b'0'),
            ("nested-traversal", b"a/../../evil".as_slice(), b'0'),
            ("absolute", b"/tmp/hivefield-evil".as_slice(), b'0'),
            ("symlink", b"hivefield".as_slice(), b'2'),
        ] {
            let bytes = make_tar_gz(&[("./hivefield", b"ok")], |b| {
                raw_entry(b, name, b"pwned", typeflag)
            });
            let archive = dir.join(format!("{label}.tar.gz"));
            fs::write(&archive, bytes).unwrap();
            let staged = dir.join(format!("staged-{label}"));
            let err = extract_tar_gz(&archive, &staged).expect_err(label);
            assert!(err.contains("refusing"), "{label}: {err}");
        }
        assert!(!dir.join("evil").exists());
        assert!(!dir.parent().unwrap().join("evil").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // ---- local HTTP fixture ----

    type Routes = HashMap<String, (u16, Vec<u8>)>;

    /// A tiny single-threaded HTTP/1.1 fixture on 127.0.0.1. The route map is
    /// built after binding so payload URLs can embed the fixture's own base.
    struct Fixture {
        base: String,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl Fixture {
        fn start(build: impl FnOnce(&str) -> Routes) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let base = format!("http://{addr}");
            let routes = Arc::new(build(&base));
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = stop.clone();
            let handle = std::thread::spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = handle_conn(stream, &routes);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2))
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base,
                stop,
                handle: Some(handle),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn handle_conn(mut stream: std::net::TcpStream, routes: &Routes) -> std::io::Result<()> {
        use std::io::Write as _;
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut reader = std::io::BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header)? == 0 || header == "\r\n" || header == "\n" {
                break;
            }
        }
        let (status, body) = routes
            .get(&path)
            .cloned()
            .unwrap_or((404, b"not found".to_vec()));
        let head = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(&body)?;
        stream.flush()
    }

    fn linux_archive() -> Vec<u8> {
        make_tar_gz(&[("hivefield", b"#!/bin/sh\necho updated\n")], |_| {})
    }

    fn release_json(tag: &str, prerelease: bool, asset_urls: &[(&str, &str)]) -> serde_json::Value {
        let assets: Vec<serde_json::Value> = asset_urls
            .iter()
            .map(|(name, url)| serde_json::json!({ "name": name, "browser_download_url": url, "size": 10 }))
            .collect();
        serde_json::json!({
            "tag_name": tag,
            "name": format!("hivefield {tag}"),
            "body": "notes",
            "draft": false,
            "prerelease": prerelease,
            "assets": assets,
        })
    }

    const RELEASES_PATH: &str = "/repos/acme/app/releases?per_page=30";

    fn insert_releases(map: &mut Routes, releases: &[serde_json::Value]) {
        map.insert(
            RELEASES_PATH.to_string(),
            (200, serde_json::to_vec(releases).unwrap()),
        );
    }

    #[test]
    fn check_for_update_against_local_fixture_finds_newer_release() {
        let archive = linux_archive();
        let digest = sha256_hex(&archive);
        let archive_for_route = archive.clone();
        let fixture = Fixture::start(move |base| {
            let mut map = Routes::new();
            let checksums = format!("{digest}  hivefield-linux-x86_64.tar.gz\n");
            let releases = vec![
                release_json(
                    "v0.2.0",
                    false,
                    &[(
                        "hivefield-linux-x86_64.tar.gz",
                        &format!("{base}/dl/old.tar.gz"),
                    )],
                ),
                release_json(
                    "v0.3.0",
                    false,
                    &[
                        ("checksums.txt", &format!("{base}/dl/checksums.txt")),
                        (
                            "hivefield-linux-x86_64.tar.gz",
                            &format!("{base}/dl/hivefield-linux-x86_64.tar.gz"),
                        ),
                    ],
                ),
            ];
            insert_releases(&mut map, &releases);
            map.insert(
                "/dl/checksums.txt".to_string(),
                (200, checksums.into_bytes()),
            );
            map.insert(
                "/dl/hivefield-linux-x86_64.tar.gz".to_string(),
                (200, archive_for_route),
            );
            map
        });

        let info =
            check_for_update_with(&fixture.base, "acme/app", "0.2.0", false, "linux", "x86_64")
                .unwrap()
                .expect("update");
        assert_eq!(info.version, "0.3.0");
        assert_eq!(info.tag, "v0.3.0");
        assert_eq!(info.asset.name, "hivefield-linux-x86_64.tar.gz");
        assert_eq!(
            info.checksums_url,
            format!("{}/dl/checksums.txt", fixture.base)
        );
        assert_eq!(info.notes.as_deref(), Some("notes"));

        // Up to date: no newer release.
        assert!(check_for_update_with(
            &fixture.base,
            "acme/app",
            "0.3.0",
            false,
            "linux",
            "x86_64"
        )
        .unwrap()
        .is_none());
        // Newer release exists but has no asset for this platform -> no update.
        assert!(check_for_update_with(
            &fixture.base,
            "acme/app",
            "0.2.0",
            false,
            "windows",
            "aarch64"
        )
        .unwrap()
        .is_none());

        // Download, verify and stage.
        let config = temp_dir("config");
        let staged = download_and_stage(&info, &config, None).unwrap();
        assert_eq!(
            staged,
            config
                .join("updates")
                .join("0.3.0")
                .join("staged")
                .join("hivefield")
        );
        assert_eq!(
            fs::read_to_string(&staged).unwrap(),
            "#!/bin/sh\necho updated\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&staged).unwrap().permissions().mode() & 0o111,
                0o111
            );
        }
        // The verified download is kept under updates/<version>/downloads.
        assert!(config
            .join("updates")
            .join("0.3.0")
            .join("downloads")
            .join("hivefield-linux-x86_64.tar.gz")
            .is_file());

        // Apply the staged binary explicitly over a target.
        let target = config.join("bin").join("hivefield");
        apply_update(&staged, &target).unwrap();
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "#!/bin/sh\necho updated\n"
        );
        // Applying a missing staged file fails cleanly.
        assert!(apply_update(&config.join("nope"), &target).is_err());
        let _ = fs::remove_dir_all(&config);
    }

    #[test]
    fn check_for_update_respects_prerelease_policy() {
        let build = |releases: Vec<serde_json::Value>| {
            move |_base: &str| {
                let mut map = Routes::new();
                insert_releases(&mut map, &releases);
                map
            }
        };
        let fixture = Fixture::start(build(vec![
            release_json(
                "v0.4.0-rc.1",
                true,
                &[("hivefield-linux-x86_64.tar.gz", "http://x/rc.tar.gz")],
            ),
            release_json(
                "v0.3.0",
                false,
                &[("hivefield-linux-x86_64.tar.gz", "http://x/stable.tar.gz")],
            ),
        ]));
        let stable =
            check_for_update_with(&fixture.base, "acme/app", "0.2.0", false, "linux", "x86_64")
                .unwrap()
                .unwrap();
        assert_eq!(stable.version, "0.3.0");
        assert!(!stable.prerelease);
        let pre =
            check_for_update_with(&fixture.base, "acme/app", "0.2.0", true, "linux", "x86_64")
                .unwrap()
                .unwrap();
        assert_eq!(pre.version, "0.4.0-rc.1");
        assert!(pre.prerelease);

        // A semver-prerelease tag is skipped too when only stable releases
        // are requested, even if the JSON doesn't flag it as a prerelease.
        let fixture = Fixture::start(build(vec![release_json(
            "v0.5.0-beta.1",
            false,
            &[("hivefield-linux-x86_64.tar.gz", "http://x/a")],
        )]));
        assert!(check_for_update_with(
            &fixture.base,
            "acme/app",
            "0.2.0",
            false,
            "linux",
            "x86_64"
        )
        .unwrap()
        .is_none());
        assert!(
            check_for_update_with(&fixture.base, "acme/app", "0.2.0", true, "linux", "x86_64")
                .unwrap()
                .is_some()
        );

        // Drafts are ignored, and a release without a matching asset doesn't
        // hide a valid stable one.
        let fixtures = Fixture::start(build(vec![
            serde_json::json!({ "tag_name": "v9.0.0", "draft": true, "prerelease": false, "assets": [] }),
            release_json(
                "v0.6.0",
                false,
                &[("hivefield-windows-x86_64.exe", "http://x/w.exe")],
            ),
            release_json(
                "v0.5.0",
                false,
                &[("hivefield-linux-x86_64.tar.gz", "http://x/l.tar.gz")],
            ),
        ]));
        let info = check_for_update_with(
            &fixtures.base,
            "acme/app",
            "0.2.0",
            false,
            "linux",
            "x86_64",
        )
        .unwrap()
        .unwrap();
        assert_eq!(info.version, "0.5.0");
    }

    #[test]
    fn download_rejects_checksum_mismatch_missing_entry_and_http_errors() {
        let archive = linux_archive();
        let good = sha256_hex(&archive);
        let archive_for_route = archive.clone();
        let fixture = Fixture::start(move |base| {
            let mut map = Routes::new();
            map.insert(
                "/dl/archive.tar.gz".to_string(),
                (200, archive_for_route.clone()),
            );
            map.insert(
                "/dl/bad-checksums.txt".to_string(),
                (
                    200,
                    format!("{}  hivefield-linux-x86_64.tar.gz\n", sha256_hex(b"other"))
                        .into_bytes(),
                ),
            );
            map.insert(
                "/dl/other-checksums.txt".to_string(),
                (200, format!("{good}  something-else.tar.gz\n").into_bytes()),
            );
            map.insert(
                "/dl/good-checksums.txt".to_string(),
                (
                    200,
                    format!("{good}  hivefield-linux-x86_64.tar.gz\n").into_bytes(),
                ),
            );
            let _ = base;
            map
        });
        let info = |name: &str, archive_url: &str, checksums_url: &str| UpdateInfo {
            version: "0.3.0".into(),
            tag: "v0.3.0".into(),
            name: None,
            notes: None,
            prerelease: false,
            asset: ReleaseAsset {
                name: name.into(),
                url: archive_url.into(),
                size: archive.len() as u64,
            },
            checksums_url: checksums_url.into(),
        };
        let config = temp_dir("bad");

        // Wrong digest: refused, nothing staged.
        let bad = info(
            "hivefield-linux-x86_64.tar.gz",
            &format!("{}/dl/archive.tar.gz", fixture.base),
            &format!("{}/dl/bad-checksums.txt", fixture.base),
        );
        let err = download_and_stage(&bad, &config, None).unwrap_err();
        assert!(err.contains("mismatch"), "{err}");
        assert!(!config.join("updates/0.3.0/staged/hivefield").exists());

        // Missing checksum entry for the selected asset.
        let missing = info(
            "hivefield-linux-x86_64.tar.gz",
            &format!("{}/dl/archive.tar.gz", fixture.base),
            &format!("{}/dl/other-checksums.txt", fixture.base),
        );
        let err = download_and_stage(&missing, &config, None).unwrap_err();
        assert!(err.contains("no valid entry"), "{err}");

        // Missing checksums.txt (404).
        let no_manifest = info(
            "hivefield-linux-x86_64.tar.gz",
            &format!("{}/dl/archive.tar.gz", fixture.base),
            &format!("{}/dl/nope.txt", fixture.base),
        );
        let err = download_and_stage(&no_manifest, &config, None).unwrap_err();
        assert!(err.contains("checksums.txt"), "{err}");

        // Valid manifest, missing archive (404).
        let gone = info(
            "hivefield-linux-x86_64.tar.gz",
            &format!("{}/dl/missing.tar.gz", fixture.base),
            &format!("{}/dl/good-checksums.txt", fixture.base),
        );
        let err = download_and_stage(&gone, &config, None).unwrap_err();
        assert!(err.contains("HTTP 404"), "{err}");

        // Explicit checksums URL overrides the one in UpdateInfo.
        let good = info(
            "hivefield-linux-x86_64.tar.gz",
            &format!("{}/dl/archive.tar.gz", fixture.base),
            "http://127.0.0.1:1/ignored",
        );
        let checksums = format!("{}/dl/good-checksums.txt", fixture.base);
        let staged = download_and_stage(&good, &config, Some(&checksums)).unwrap();
        assert!(staged.is_file());

        // Unsafe names/versions are refused before touching the filesystem.
        let mut evil = gone.clone();
        evil.version = "../escape".into();
        assert!(download_and_stage(&evil, &config, None)
            .unwrap_err()
            .contains("unsafe version"));
        let mut evil = gone.clone();
        evil.asset.name = "../../x.tar.gz".into();
        assert!(download_and_stage(&evil, &config, None)
            .unwrap_err()
            .contains("unsafe asset"));
        let _ = fs::remove_dir_all(&config);
    }

    #[test]
    fn download_rejects_malicious_archive_after_checksum_passes() {
        // Even a correctly checksummed archive with a traversal entry must be
        // rejected by extraction.
        let bytes = make_tar_gz(&[("hivefield", b"ok")], |b| {
            raw_entry(b, b"../evil", b"pwned", b'0')
        });
        let digest = sha256_hex(&bytes);
        let bytes_for_route = bytes.clone();
        let fixture = Fixture::start(move |base| {
            let mut map = Routes::new();
            map.insert(
                "/dl/archive.tar.gz".to_string(),
                (200, bytes_for_route.clone()),
            );
            map.insert(
                "/dl/checksums.txt".to_string(),
                (
                    200,
                    format!("{digest}  hivefield-linux-x86_64.tar.gz\n").into_bytes(),
                ),
            );
            let _ = base;
            map
        });
        let info = UpdateInfo {
            version: "0.3.0".into(),
            tag: "v0.3.0".into(),
            name: None,
            notes: None,
            prerelease: false,
            asset: ReleaseAsset {
                name: "hivefield-linux-x86_64.tar.gz".into(),
                url: format!("{}/dl/archive.tar.gz", fixture.base),
                size: bytes.len() as u64,
            },
            checksums_url: format!("{}/dl/checksums.txt", fixture.base),
        };
        let config = temp_dir("malicious-dl");
        let err = download_and_stage(&info, &config, None).unwrap_err();
        assert!(err.contains("refusing unsafe archive entry"), "{err}");
        assert!(!config.join("updates/0.3.0/staged/hivefield").exists());
        assert!(!config.join("updates/0.3.0/evil").exists());
        let _ = fs::remove_dir_all(&config);
    }

    #[test]
    fn check_for_update_errors_are_strings_not_panics() {
        // Malformed JSON.
        let fixture = Fixture::start(|_| {
            let mut map = Routes::new();
            map.insert(RELEASES_PATH.to_string(), (200, b"{not json".to_vec()));
            map
        });
        let err =
            check_for_update_with(&fixture.base, "acme/app", "0.2.0", false, "linux", "x86_64")
                .unwrap_err();
        assert!(err.contains("failed to parse"), "{err}");

        // HTTP 500.
        let fixture = Fixture::start(|_| {
            let mut map = Routes::new();
            map.insert(RELEASES_PATH.to_string(), (500, b"boom".to_vec()));
            map
        });
        let err =
            check_for_update_with(&fixture.base, "acme/app", "0.2.0", false, "linux", "x86_64")
                .unwrap_err();
        assert!(err.contains("HTTP 500"), "{err}");

        // Connection refused.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let err = check_for_update_with(
            &format!("http://{addr}"),
            "acme/app",
            "0.2.0",
            false,
            "linux",
            "x86_64",
        )
        .unwrap_err();
        assert!(err.contains("GET"), "{err}");
    }

    #[test]
    fn stages_bare_binary_assets_and_refuses_zip() {
        let binary = b"#!/bin/sh\necho bare\n".to_vec();
        let digest = sha256_hex(&binary);
        let binary_for_route = binary.clone();
        let fixture = Fixture::start(move |base| {
            let mut map = Routes::new();
            map.insert(
                "/dl/hivefield-linux-x86_64".to_string(),
                (200, binary_for_route.clone()),
            );
            map.insert(
                "/dl/checksums.txt".to_string(),
                (
                    200,
                    format!("{digest}  hivefield-linux-x86_64\n").into_bytes(),
                ),
            );
            map.insert(
                "/dl/hivefield-windows-x86_64.exe".to_string(),
                (200, b"MZfake".to_vec()),
            );
            map.insert(
                "/dl/checksums-win.txt".to_string(),
                (
                    200,
                    format!("{}  hivefield-windows-x86_64.exe\n", sha256_hex(b"MZfake"))
                        .into_bytes(),
                ),
            );
            let _ = base;
            map
        });
        let base = &fixture.base;
        let config = temp_dir("bare");
        let info = UpdateInfo {
            version: "0.3.0".into(),
            tag: "v0.3.0".into(),
            name: None,
            notes: None,
            prerelease: false,
            asset: ReleaseAsset {
                name: "hivefield-linux-x86_64".into(),
                url: format!("{base}/dl/hivefield-linux-x86_64"),
                size: binary.len() as u64,
            },
            checksums_url: format!("{base}/dl/checksums.txt"),
        };
        let staged = download_and_stage(&info, &config, None).unwrap();
        assert_eq!(staged, config.join("updates/0.3.0/staged/hivefield"));
        assert_eq!(fs::read(&staged).unwrap(), binary);

        let win = UpdateInfo {
            version: "0.3.1".into(),
            tag: "v0.3.1".into(),
            name: None,
            notes: None,
            prerelease: false,
            asset: ReleaseAsset {
                name: "hivefield-windows-x86_64.exe".into(),
                url: format!("{base}/dl/hivefield-windows-x86_64.exe"),
                size: 6,
            },
            checksums_url: format!("{base}/dl/checksums-win.txt"),
        };
        let staged = download_and_stage(&win, &config, None).unwrap();
        assert_eq!(staged, config.join("updates/0.3.1/staged/hivefield.exe"));
        assert_eq!(fs::read(&staged).unwrap(), b"MZfake");

        // A zip asset whose bytes match the manifest is refused explicitly.
        let mut zip = win.clone();
        zip.version = "0.3.2".into();
        zip.asset.name = "hivefield-windows-x86_64.zip".into();
        zip.asset.url = format!("{base}/dl/hivefield-windows-x86_64.exe");
        let err = download_and_stage(&zip, &config, Some(&format!("{base}/dl/checksums-win.txt")))
            .unwrap_err();
        assert!(err.contains("zip"), "{err}");
        let _ = fs::remove_dir_all(&config);
    }

    #[test]
    fn startup_auto_check_policy_skips_debug_and_env_opt_out() {
        assert!(!auto_check_enabled_for(true, None));
        assert!(!auto_check_enabled_for(true, Some("0")));
        assert!(auto_check_enabled_for(false, None));
        assert!(auto_check_enabled_for(false, Some("0")));
        assert!(!auto_check_enabled_for(false, Some("1")));
        assert!(!auto_check_enabled_for(false, Some(" 1 ")));
        // Debug test builds never auto-check.
        assert!(!auto_check_enabled());
    }
}
