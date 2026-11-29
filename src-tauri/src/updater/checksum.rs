use std::fs;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::net::HttpClient;

use super::asset::{Asset, CHECKSUMS_NAME, REPO};
/// Download URL for the release's checksum manifest. `version` is the tag
/// without its `v` prefix (as stored in `UpdateInfo.latest_version`).
pub(crate) fn checksums_url(version: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{version}/{CHECKSUMS_NAME}")
}

/// Find an asset's SHA-256 in a `sha256sum`-format manifest (`<hex>  <name>`
/// per line, optional `*` binary marker before the name). Returns the digest
/// lowercased, or `None` when the asset has no (well-formed) entry. Must stay
/// in sync with install.sh's `verify_checksum` and install.ps1's
/// `Get-ExpectedChecksum`.
pub(crate) fn parse_checksums(text: &str, asset_name: &str) -> Option<String> {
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
pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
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
pub(crate) fn verify_checksum(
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
