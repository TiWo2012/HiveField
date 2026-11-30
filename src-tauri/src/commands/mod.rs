use crate::{windows, workspace};

pub(crate) mod bootstrap;
pub(crate) mod files;
pub(crate) mod git;
pub(crate) mod projects;
pub(crate) mod pty;
pub(crate) mod settings;
pub(crate) mod system;

/// The directory a command's window resolves its "launch directory" to: the
/// window's registered cwd when it has one (an extra window opened on a
/// project), otherwise the process working directory (the main window).
fn window_cwd(window: &tauri::WebviewWindow) -> Result<String, String> {
    match windows::window_cwd(window) {
        Some(cwd) => Ok(cwd.to_string_lossy().into_owned()),
        None => workspace::resolve_cwd(),
    }
}
