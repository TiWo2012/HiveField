use std::cmp::Ordering;

/// Split a version string into its numeric components, ignoring separators
/// and non-numeric suffixes: `"v0.1.1-build.5"` → `[0, 1, 1, 5]`.
pub(crate) fn parse_version(version: &str) -> Vec<u64> {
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
pub(crate) fn version_cmp(a: &str, b: &str) -> Ordering {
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
pub(crate) fn full_version(pkg_version: &str, build: Option<&str>) -> String {
    match build.map(str::trim) {
        Some(b) if !b.is_empty() => format!("{pkg_version}-build.{b}"),
        _ => pkg_version.to_string(),
    }
}

/// The full version of the running binary: `CARGO_PKG_VERSION` plus the CI
/// build number embedded by build.rs (`HF_BUILD_NUMBER`), when present.
pub(crate) fn current_version() -> String {
    full_version(env!("CARGO_PKG_VERSION"), option_env!("HF_BUILD_NUMBER"))
}
