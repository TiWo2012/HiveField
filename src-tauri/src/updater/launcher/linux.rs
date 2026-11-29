use std::fs;
use std::path::{Path, PathBuf};

/// The XDG data home: `XDG_DATA_HOME` when set, else `$HOME/.local/share`.
/// The Linux `.desktop` entry and app icon are installed under this
/// directory. Parameterized for tests; mirrors install.sh's data-home logic.
#[cfg(target_os = "linux")]
pub(crate) fn xdg_data_home(xdg: Option<String>, home: Option<String>) -> Result<PathBuf, String> {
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
pub(crate) const EMBEDDED_ICON_PNG: &[u8] = include_bytes!("../../../icons/128x128.png");

/// The freedesktop `.desktop` entry for an installed hiveField binary. The
/// Exec path is double-quoted per the Desktop Entry spec so install dirs
/// containing spaces resolve correctly. Must match install.sh's entry.
#[cfg(target_os = "linux")]
pub(crate) fn desktop_entry(exec_path: &Path, icon_name: &str) -> String {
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
pub(crate) fn register_desktop_entry_in(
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
pub(crate) fn register_desktop_entry(
    install_path: &Path,
    icon: Option<&[u8]>,
) -> Result<(), String> {
    let data_home = xdg_data_home(
        std::env::var("XDG_DATA_HOME").ok(),
        std::env::var("HOME").ok(),
    )?;
    register_desktop_entry_in(&data_home, install_path, icon)
}
