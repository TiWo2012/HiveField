mod api;
mod commands;
mod demo;
mod diagnostics;
mod environment;
mod fonts;
mod git;
mod logging;
mod net;
mod notifications;
mod plugins;
mod pty;
mod settings;
mod state;
mod tui;
mod updater;
mod windows;
mod workspace;
pub(crate) use commands::files::{resolve_scoped_dir, resolve_scoped_path};

/// The local control API's URL/token for `hivefield --api-info`.
pub fn api_info_cli() -> serde_json::Value {
    api::info_cli()
}
pub use commands::system::{diagnostics_cli, install_panic_hook};
pub use demo::{prepare_cli as prepare_demo_cli, prepare_launch as prepare_demo_launch};

/// Launch the experimental terminal UI (`hivefield --tui`).
pub fn run_tui() -> Result<(), String> {
    tui::run()
}
pub use state::{PtyState, Unpoisoned};

use std::path::PathBuf;

use tauri::{Emitter, Manager};

use state::{GitDiffReportState, GitLaunchState};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Capture the repo + HEAD commit the app launched against, so the UI can
    // report changes since startup (see the `git_diff_report` command).
    let launch_state = GitLaunchState::from_dir(
        &workspace::resolve_cwd()
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(".")),
    );
    tauri::Builder::default()
        // Install the logger first so every later plugin / setup log line is
        // captured. The panic hook itself is installed from `main()`.
        .plugin(logging::plugin())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let log_file = app
                .path()
                .app_log_dir()
                .map(|dir| dir.join(logging::LOG_FILE_NAME));
            log::info!(
                "hiveField {} starting on {} {} (pid {})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                std::process::id()
            );
            match log_file {
                Ok(path) => log::info!("logging to {}", path.display()),
                Err(e) => log::warn!("failed to resolve the app log directory: {e}"),
            }
            // `tauri.conf.json` can only carry one static title; mark debug
            // builds here so `tauri dev` is distinguishable from a release
            // install in the title bar too.
            if let Some(window) = app.get_webview_window("main") {
                if let Err(e) = window.set_title(&windows::window_title()) {
                    log::warn!("failed to set the main window title: {e}");
                }
            }
            // Local-only (127.0.0.1) HTTP control API for AI coding agents.
            api::start(app.handle().clone());
            Ok(())
        })
        .manage(PtyState::<tauri::Wry>::default())
        .manage(windows::WindowState::default())
        .manage(git::GitCache::default())
        .manage(launch_state)
        .manage(GitDiffReportState::default())
        .manage(api::ApiBridge::default())
        .invoke_handler(tauri::generate_handler![
            commands::pty::pty_spawn,
            commands::pty::pty_write,
            commands::pty::pty_resize,
            commands::pty::pty_kill,
            commands::pty::pty_ack,
            commands::pty::editor_command,
            commands::pty::tmux_status,
            commands::pty::tmux_sessions,
            commands::pty::tmux_kill,
            commands::settings::settings_get,
            commands::settings::settings_set,
            commands::projects::workspace_cwd,
            commands::projects::window_set_cwd,
            commands::projects::workspace_get,
            commands::projects::workspace_set,
            commands::projects::projects_list,
            commands::projects::project_touch,
            commands::projects::window_new,
            commands::git::git_worktrees,
            commands::git::git_worktree_create,
            commands::git::git_worktree_remove,
            commands::git::git_worktree_auto_create,
            commands::git::git_diff_report,
            commands::git::git_status,
            commands::git::git_log,
            commands::git::git_branches,
            commands::git::git_stage,
            commands::git::git_unstage,
            commands::git::git_discard,
            commands::git::git_commit,
            commands::git::git_rollback,
            commands::git::git_checkout,
            commands::git::git_branch_delete,
            commands::git::git_remote,
            commands::projects::dir_exists,
            commands::bootstrap::project_is_empty,
            commands::bootstrap::project_bootstrap,
            commands::files::file_list,
            commands::files::file_read,
            commands::files::file_write,
            commands::system::open_url,
            plugins::plugins_list,
            plugins::plugins_dir,
            plugins::plugin_read,
            fonts::list_system_fonts,
            notifications::notify_desktop,
            notifications::ntfy_send,
            updater::install::updater_check,
            updater::install::updater_install,
            commands::system::diagnostics,
            commands::system::is_dev_build,
            demo::demo_report,
            api::api_respond,
            api::web_dashboard_url
        ])
        // A minimal File menu exposing "Open Directory…" and "New Window"
        // (plus the standard app menu on macOS). The menu items ask the
        // *focused* window to act — it knows its own launch directory — by
        // broadcasting a `menu://…` event that only the focused window acts on.
        .menu(|app| {
            use tauri::menu::{MenuBuilder, PredefinedMenuItem, SubmenuBuilder};
            let open_directory =
                tauri::menu::MenuItemBuilder::with_id("open_directory", "Open Directory…")
                    .accelerator("CmdOrCtrl+Shift+O")
                    .build(app)?;
            let new_window = tauri::menu::MenuItemBuilder::with_id("new_window", "New Window")
                .accelerator("CmdOrCtrl+Shift+N")
                .build(app)?;
            let web_dashboard =
                tauri::menu::MenuItemBuilder::with_id("web_dashboard", "Web Dashboard")
                    .build(app)?;
            let separator = PredefinedMenuItem::separator(app)?;
            let file = SubmenuBuilder::new(app, "File")
                .item(&open_directory)
                .item(&separator)
                .item(&new_window)
                .item(&web_dashboard)
                .build()?;
            #[cfg(target_os = "macos")]
            let menu = {
                let quit = PredefinedMenuItem::quit(app, None)?;
                let app_menu = SubmenuBuilder::new(app, "hiveField").item(&quit).build()?;
                MenuBuilder::new(app).items(&[&app_menu, &file]).build()?
            };
            #[cfg(not(target_os = "macos"))]
            let menu = MenuBuilder::new(app).item(&file).build()?;
            Ok(menu)
        })
        .on_menu_event(|app, event| {
            // Only the focused window should act: it knows its cwd, and only
            // it should get the folder picker / new window.
            if event.id() == "open_directory" {
                let _ = app.emit("menu://open-directory", ());
            } else if event.id() == "new_window" {
                let _ = app.emit("menu://new-window", ());
            } else if event.id() == "web_dashboard" {
                // Open the built-in browser console in the user's browser. The
                // URL carries the API token in its fragment, so the page can
                // authenticate without a copy/paste step.
                match api::dashboard_url(app) {
                    Ok(url) => {
                        if let Err(e) = commands::system::open_url(url) {
                            log::warn!("failed to open the web dashboard: {e}");
                        }
                    }
                    Err(e) => log::warn!("web dashboard unavailable: {e}"),
                }
            }
        })
        // When a window closes, tear down the sessions it spawned (the shells
        // would otherwise keep running orphaned in the background) and forget
        // its launch directory. Fires for every window, including on app exit.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                let app = window.app_handle();
                let label = window.label().to_string();
                let state = app.state::<PtyState>();
                pty::kill_window_sessions(&state, &label);
                app.state::<windows::WindowState>().remove(&label);
            }
        })
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| log::error!("error while running tauri application: {e}"));
}
#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use tauri::test::MockRuntime;

    use super::*;
    use crate::commands::files::resolve_scoped_path;
    use crate::commands::system::allowed_url_scheme;
    use crate::git;

    #[test]
    fn default_state_starts_with_next_id_one() {
        let state = PtyState::<MockRuntime>::default();
        let first = state.next_id.fetch_add(1, Ordering::Relaxed);
        let second = state.next_id.fetch_add(1, Ordering::Relaxed);
        assert_eq!(first, 1);
        assert_eq!(second, 2);
    }

    #[test]
    fn default_state_has_no_sessions() {
        let state = PtyState::<MockRuntime>::default();
        assert!(state.sessions.lock().unwrap().is_empty());
    }

    #[test]
    fn next_id_is_unique_under_concurrency() {
        let state = std::sync::Arc::new(PtyState::<MockRuntime>::default());
        let mut handles = Vec::new();
        for _ in 0..8 {
            let state = std::sync::Arc::clone(&state);
            handles.push(std::thread::spawn(move || {
                let mut ids = std::collections::HashSet::new();
                for _ in 0..100 {
                    ids.insert(state.next_id.fetch_add(1, Ordering::Relaxed));
                }
                ids
            }));
        }
        let mut all = std::collections::HashSet::new();
        for h in handles {
            all.extend(h.join().unwrap());
        }
        assert_eq!(all.len(), 800, "fetch_add must hand out unique ids");
    }

    #[test]
    fn open_url_accepts_http_https_mailto() {
        for url in [
            "https://example.com",
            "http://example.com/path?q=1",
            "mailto:dev@example.com",
            "  https://trimmed.example.com  ",
        ] {
            assert!(allowed_url_scheme(url.trim()), "{url:?} should be allowed");
        }
    }

    #[test]
    fn open_url_rejects_other_schemes() {
        for url in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<b>hi</b>",
            "ftp://example.com",
            "HTTPS-not-a-url",
            "",
        ] {
            assert!(
                !allowed_url_scheme(url.trim()),
                "{url:?} should be rejected"
            );
        }
    }

    // ---- resolve_scoped_path (file_read / file_write path scoping) ----

    #[test]
    fn scoped_path_allows_files_inside_root() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical root");
        std::fs::write(root.join("todo.txt"), "task").expect("seed file");
        let requested = root.join("todo.txt").to_string_lossy().into_owned();
        let resolved = resolve_scoped_path(&root, &requested).expect("inside root");
        assert_eq!(resolved, root.join("todo.txt"));
    }

    #[test]
    fn scoped_path_allows_new_file_inside_root() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical root");
        let requested = root.join("todo.txt").to_string_lossy().into_owned();
        let resolved = resolve_scoped_path(&root, &requested).expect("new file inside root");
        assert_eq!(resolved, root.join("todo.txt"));
    }

    #[test]
    fn scoped_path_rejects_outside_root() {
        let root_dir = tempfile::tempdir().expect("root");
        let other_dir = tempfile::tempdir().expect("other");
        let root = root_dir.path().canonicalize().expect("canonical root");
        std::fs::write(other_dir.path().join("secret"), "s").expect("seed secret");
        let requested = other_dir
            .path()
            .join("secret")
            .to_string_lossy()
            .into_owned();
        assert!(resolve_scoped_path(&root, &requested).is_err());
    }

    #[test]
    fn scoped_path_rejects_parent_traversal() {
        let root_dir = tempfile::tempdir().expect("root");
        let root = root_dir.path().canonicalize().expect("canonical root");
        let parent = root.parent().expect("root has a parent");
        let outside = tempfile::NamedTempFile::new_in(parent).expect("outside file");
        let requested = root
            .join("..")
            .join(outside.path().file_name().expect("file name"));
        assert!(resolve_scoped_path(&root, &requested.to_string_lossy()).is_err());
    }

    #[test]
    fn scoped_path_rejects_relative_and_empty_paths() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical root");
        assert!(resolve_scoped_path(&root, "todo.txt").is_err());
        assert!(resolve_scoped_path(&root, "").is_err());
        // A path ending in `..` names no file and must be rejected.
        let dotdot = root.join("..").to_string_lossy().into_owned();
        assert!(resolve_scoped_path(&root, &dotdot).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn scoped_path_rejects_symlinks_escaping_root() {
        use std::os::unix::fs::symlink;

        let root_dir = tempfile::tempdir().expect("root");
        let other_dir = tempfile::tempdir().expect("other");
        let root = root_dir.path().canonicalize().expect("canonical root");
        std::fs::write(other_dir.path().join("secret"), "s").expect("seed secret");

        // A symlinked parent directory pointing outside the workspace.
        symlink(other_dir.path(), root.join("link-dir")).expect("symlink dir");
        let via_dir = root.join("link-dir/secret").to_string_lossy().into_owned();
        assert!(resolve_scoped_path(&root, &via_dir).is_err());

        // A final symlink whose target is outside the workspace.
        symlink(other_dir.path().join("secret"), root.join("link-file")).expect("symlink file");
        let via_file = root.join("link-file").to_string_lossy().into_owned();
        assert!(resolve_scoped_path(&root, &via_file).is_err());
    }

    // ---- GitDiffReportState (re-armed "changes since launch" delivery) ----

    fn summary(changed: u64, insertions: u64, deletions: u64) -> git::DiffSummary {
        git::DiffSummary {
            changed,
            insertions,
            deletions,
        }
    }

    #[test]
    fn diff_report_claims_each_change_set_once() {
        let state = GitDiffReportState::default();
        // First delivery of a change set is claimed.
        let first = summary(3, 42, 7);
        assert_eq!(state.claim(&first), Some(first.clone()));
        // Same change set again: nothing new.
        assert_eq!(state.claim(&summary(3, 42, 7)), None);
        // A different change set re-arms the report.
        let second = summary(4, 50, 9);
        assert_eq!(state.claim(&second), Some(second.clone()));
        // ...and is then deduplicated too.
        assert_eq!(state.claim(&summary(4, 50, 9)), None);
    }

    #[test]
    fn diff_report_never_claims_empty_change_sets() {
        let state = GitDiffReportState::default();
        assert_eq!(state.claim(&summary(0, 0, 0)), None);
        // An empty change set must not mark the state as "delivered": a
        // non-empty one right after is still claimed.
        assert_eq!(state.claim(&summary(0, 0, 0)), None);
        assert_eq!(state.claim(&summary(1, 0, 0)), Some(summary(1, 0, 0)));
    }
}
