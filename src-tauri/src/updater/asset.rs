use crate::net::HttpClient;

use super::version::UpdateSource;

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
const ASSET_CONTRACT_JSON: &str = include_str!("../../../install-assets.json");

/// Release-asset name templates from `install-assets.json`. `{os}`, `{arch}`,
/// and `{bin}` are substituted by `render_asset_template`.
#[derive(serde::Deserialize)]
pub(crate) struct AssetTemplates {
    #[serde(rename = "unixArchive")]
    pub(crate) unix_archive: String,
    #[serde(rename = "unixBinary")]
    pub(crate) unix_binary: String,
    #[serde(rename = "windowsBinary")]
    pub(crate) windows_binary: String,
    #[serde(rename = "fallbackBinary")]
    pub(crate) fallback_binary: String,
}

/// The platform keys release assets use. Only the contract tests read these;
/// runtime name construction needs just the templates.
#[derive(serde::Deserialize)]
pub(crate) struct PlatformKeys {
    #[allow(dead_code)]
    pub(crate) os: Vec<String>,
    #[allow(dead_code)]
    pub(crate) arch: Vec<String>,
}

/// The canonical release-asset naming contract (repo-root
/// `install-assets.json`).
#[derive(serde::Deserialize)]
pub(crate) struct AssetContract {
    pub(crate) repo: String,
    pub(crate) binary: String,
    #[serde(rename = "windowsBinarySuffix")]
    pub(crate) windows_binary_suffix: String,
    pub(crate) checksums: String,
    #[allow(dead_code)] // contract tests only
    pub(crate) platforms: PlatformKeys,
    pub(crate) templates: AssetTemplates,
}

/// Parse and cache the embedded contract. Panics only if the checked-in
/// manifest is malformed, which the unit tests catch at build time.
pub(crate) fn asset_contract() -> &'static AssetContract {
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
pub(crate) fn render_asset_template(template: &str, os: &str, arch: &str) -> String {
    template
        .replace("{os}", os)
        .replace("{arch}", arch)
        .replace("{bin}", &asset_contract().binary)
}
/// OS/arch keys used in release asset names (must match `install.sh`).
pub(crate) fn platform() -> Result<(&'static str, &'static str), String> {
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
pub(crate) fn asset_name(os: &str, arch: &str) -> String {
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
pub(crate) fn asset_candidates(os: &str, arch: &str) -> Vec<String> {
    let templates = &asset_contract().templates;
    vec![
        asset_name(os, arch),
        render_asset_template(&templates.unix_binary, os, arch),
        render_asset_template(&templates.fallback_binary, os, arch),
    ]
}

/// The installed executable's file name for a platform.
pub(crate) fn bin_name(os: &str) -> String {
    let contract = asset_contract();
    if os == "windows" {
        format!("{}{}", contract.binary, contract.windows_binary_suffix)
    } else {
        contract.binary.clone()
    }
}

/// One release asset.
pub(crate) struct Asset {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) size: u64,
}

/// Pick the release asset matching this platform: the canonical
/// `hivefield-<os>-<arch>.tar.gz` (or `.exe` on Windows) first, then a bare
/// `hivefield-<os>-<arch>` binary, then a plain `hivefield` binary (what the
/// repo's earlier releases publish). Must mirror install.sh's `asset_candidates`.
pub(crate) fn select_asset(release: &serde_json::Value, os: &str, arch: &str) -> Option<Asset> {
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

/// Fetch the release JSON: the latest release, or the release for a pinned
/// tag when `version` is set (`v` prefix optional).
/// Whether a release tag is a CI dev build (`v<version>-dev.<run>`).
pub(crate) fn is_dev_tag(tag: &str) -> bool {
    tag.contains("-dev.")
}

/// Pick the newest dev release from the GitHub releases list response
/// (newest first), ignoring stable releases.
pub(crate) fn select_dev_release(releases: Vec<serde_json::Value>) -> Option<serde_json::Value> {
    releases.into_iter().find(|release| {
        release
            .get("tag_name")
            .and_then(serde_json::Value::as_str)
            .is_some_and(is_dev_tag)
    })
}

/// Fetch the release JSON: the latest release for the selected source, or the
/// release for a pinned tag when `version` is set (`v` prefix optional).
pub(crate) fn fetch_release(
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
