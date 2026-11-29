use std::fs;
use std::path::{Path, PathBuf};

/// The user's Start Menu "Programs" directory. Parameterized for tests;
/// mirrors install.ps1's shortcut location.
#[cfg(target_os = "windows")]
pub(crate) fn start_menu_programs_dir(appdata: Option<String>) -> Result<PathBuf, String> {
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
pub(crate) fn register_start_menu_shortcut_in(
    programs_dir: &Path,
    install_path: &Path,
) -> Result<(), String> {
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
pub(crate) fn register_start_menu_shortcut(install_path: &Path) -> Result<(), String> {
    let programs_dir = start_menu_programs_dir(std::env::var("APPDATA").ok())?;
    register_start_menu_shortcut_in(&programs_dir, install_path)
}
