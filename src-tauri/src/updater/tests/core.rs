use std::cmp::Ordering;
use std::fs;

use crate::updater::asset::*;
use crate::updater::checksum::*;
#[cfg(not(target_os = "windows"))]
use crate::updater::install_dir::*;
use crate::updater::version::*;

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
