use std::fs;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::path::PathBuf;

use crate::updater::install::*;
use crate::updater::launcher::*;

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
        PathBuf::from("C:\\Users\\u\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs")
    );
}

#[cfg(target_os = "windows")]
#[test]
fn start_menu_programs_dir_requires_appdata() {
    assert!(start_menu_programs_dir(None).is_err());
}
