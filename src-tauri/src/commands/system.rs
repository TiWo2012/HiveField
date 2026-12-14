use crate::{diagnostics, logging};
/// Only schemes the terminal should ever hand to the OS opener.
pub(crate) fn allowed_url_scheme(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

/// IPC command: open a URL in the system's default browser / handler.
/// Only `http`, `https` and `mailto` schemes are accepted.
#[tauri::command]
pub(crate) fn open_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !allowed_url_scheme(trimmed) {
        return Err(format!(
            "refusing to open URL with disallowed scheme: {trimmed}"
        ));
    }
    use std::process::Command;
    if cfg!(target_os = "macos") {
        Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("failed to launch 'open': {e}"))?;
    } else if cfg!(target_os = "windows") {
        // `cmd /C start` would re-parse the URL as a command line and break
        // on `&` (a legal URL character), truncating the URL and executing
        // the remainder. rundll32 hands the URL to the shell's protocol
        // handler as a single argument with no command interpreter involved.
        Command::new("rundll32")
            .arg("url.dll,FileProtocolHandler")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("failed to launch 'start': {e}"))?;
    } else {
        Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("failed to launch xdg-open: {e}"))?;
    }
    Ok(())
}

/// IPC command: whether this is a debug build (what `tauri dev` produces).
/// The frontend uses it to skip the automatic startup update check while
/// developing, so a dev build never prompts to install a release over itself.
#[tauri::command]
pub(crate) fn is_dev_build() -> bool {
    cfg!(debug_assertions)
}

/// IPC command: return a flat diagnostics blob — version, OS/arch, install
/// dir, launch dir, git context, settings schema version, worktree base dir,
/// and the log file path — for pasting into bug reports
/// (palette action "Copy diagnostics"). Same data as `hivefield --doctor`
/// (see [`diagnostics_cli`]).
#[tauri::command]
pub(crate) fn diagnostics(app: tauri::AppHandle) -> serde_json::Value {
    diagnostics::from_app(&app)
}

/// The diagnostics blob for `hivefield --doctor`: same data as the
/// `diagnostics` IPC command, resolved without a Tauri app so `main()` can
/// print it before the app boots.
pub fn diagnostics_cli() -> serde_json::Value {
    diagnostics::collect_cli()
}

/// Install the process-wide panic hook (see `logging::install_panic_hook`).
/// Called by `main()` before the Tauri app boots so panics during startup are
/// recorded too, not just panics after the logger plugin is initialized.
pub fn install_panic_hook() {
    logging::install_panic_hook();
}
