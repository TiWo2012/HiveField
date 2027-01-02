//! hivefield — native, Vulkan-rendered terminal.

mod accessibility;
mod agents;
mod app;
mod awareness;
mod blocks;
mod commands;
mod config;
mod control_api;
mod envs;
mod files;
mod gitgraph;
mod gitinfo;
mod keybindings;
mod keys;
mod layout;
mod notify;
mod nplugins;
mod session;
mod shell_env;
mod snippets;
mod splash;
mod text_input;
mod tmux;
mod todo;
mod transcript;
mod ui;
mod updater;
mod workspace_store;
mod worktree;

use std::path::PathBuf;
use std::process::ExitCode;

use hivefield_gfx::Rhi;
use hivefield_gfx_vk::{VkBackend, VkOptions};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// Explicit opt-in for CPU Vulkan devices (`--software-vulkan`).
    pub software: bool,
    pub cwd: Option<PathBuf>,
    pub shell: Option<String>,
    pub theme: Option<String>,
    pub font: Option<String>,
    pub font_size: Option<f32>,
    pub no_restore: bool,
    /// Create a transparent window so the opacity setting can reveal the
    /// desktop (needs a compositor; off by default).
    pub transparent: bool,
    pub demo: bool,
    pub validation: bool,
}

#[derive(Debug, PartialEq)]
pub enum Cli {
    Run(Options),
    Doctor(Options),
    ApiInfo,
    /// `--check-updates`: query GitHub releases and report; exit code 0 when
    /// up to date, 10 when an update is available, 2 on error.
    CheckUpdates {
        allow_prerelease: bool,
    },
    /// `--download-update`: check and stage the new binary under
    /// `<config>/dev.hivefield.terminal/updates/<version>/` (exit 0 up to
    /// date or staged, 2 on error).
    DownloadUpdate {
        allow_prerelease: bool,
    },
    /// `--apply-update <staged> <target>`: copy a staged binary over the
    /// target path via rename.
    ApplyUpdate {
        staged: PathBuf,
        target: PathBuf,
    },
    Version,
    Help,
    Error(String),
}

pub fn parse_cli<I: IntoIterator<Item = String>>(args: I) -> Cli {
    let mut options = Options::default();
    let mut doctor = false;
    let mut api_info = false;
    let mut check_updates = false;
    let mut download_update = false;
    let mut allow_prerelease = false;
    let mut apply_update: Option<(PathBuf, PathBuf)> = None;
    let mut version = false;
    let mut help = false;
    let mut iter = args.into_iter();
    let _program = iter.next();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--software-vulkan" | "--software" => options.software = true,
            "--doctor" | "doctor" => doctor = true,
            "--api-info" => api_info = true,
            "--check-updates" => check_updates = true,
            "--download-update" => download_update = true,
            "--prerelease" => allow_prerelease = true,
            "--apply-update" => {
                let staged = iter.next();
                let target = iter.next();
                match (staged, target) {
                    (Some(staged), Some(target)) => {
                        apply_update = Some((PathBuf::from(staged), PathBuf::from(target)))
                    }
                    _ => {
                        return Cli::Error(
                            "--apply-update needs <staged> <target> arguments".into(),
                        )
                    }
                }
            }
            "--version" | "-V" => version = true,
            "--help" | "-h" => help = true,
            "--validation" => options.validation = true,
            "--no-restore" => options.no_restore = true,
            "--demo" => options.demo = true,
            "--transparent" => options.transparent = true,
            "--font" => match iter.next() {
                Some(font) => options.font = Some(font),
                None => return Cli::Error("--font needs a family name".into()),
            },
            "--font-size" => match iter.next().and_then(|v| v.parse::<f32>().ok()) {
                Some(px) => options.font_size = Some(px),
                None => return Cli::Error("--font-size needs a number of pixels".into()),
            },
            "--cwd" => match iter.next() {
                Some(dir) => options.cwd = Some(PathBuf::from(dir)),
                None => return Cli::Error("--cwd needs a directory argument".into()),
            },
            "--shell" => match iter.next() {
                Some(shell) => options.shell = Some(shell),
                None => return Cli::Error("--shell needs a program argument".into()),
            },
            "--theme" => match iter.next() {
                Some(theme) => options.theme = Some(theme),
                None => return Cli::Error("--theme needs a theme name".into()),
            },
            other => {
                if let Some(dir) = other.strip_prefix("--cwd=") {
                    options.cwd = Some(PathBuf::from(dir));
                } else if let Some(shell) = other.strip_prefix("--shell=") {
                    options.shell = Some(shell.to_string());
                } else if let Some(theme) = other.strip_prefix("--theme=") {
                    options.theme = Some(theme.to_string());
                } else if let Some(font) = other.strip_prefix("--font=") {
                    options.font = Some(font.to_string());
                } else if let Some(px) = other
                    .strip_prefix("--font-size=")
                    .and_then(|v| v.parse::<f32>().ok())
                {
                    options.font_size = Some(px);
                } else if other.starts_with('-') {
                    return Cli::Error(format!("unknown option: {other} (try --help)"));
                } else if options.cwd.is_none() {
                    // A bare argument is a starting directory, like the Tauri app.
                    options.cwd = Some(PathBuf::from(other));
                } else {
                    return Cli::Error(format!("unexpected argument: {other}"));
                }
            }
        }
    }
    if help {
        return Cli::Help;
    }
    if version {
        return Cli::Version;
    }
    if let Some((staged, target)) = apply_update {
        return Cli::ApplyUpdate { staged, target };
    }
    if check_updates {
        return Cli::CheckUpdates { allow_prerelease };
    }
    if download_update {
        return Cli::DownloadUpdate { allow_prerelease };
    }
    if doctor {
        return Cli::Doctor(options);
    }
    if api_info {
        return Cli::ApiInfo;
    }
    Cli::Run(options)
}

/// Create (or refresh) a small sample project used by `--demo`, returning the
/// directory. Existing user edits are left alone; files are only created when
/// missing.
pub fn prepare_demo_dir(base: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(base)?;
    let readme = base.join("README.md");
    if !readme.exists() {
        std::fs::write(
            &readme,
            "# hiveField demo project\n\nThis directory was created by `hivefield --demo`.\n\n- Open another folder with Ctrl+Shift+O\n- Open the file explorer with Ctrl+Shift+X\n- View this folder's todo.txt with Ctrl+Shift+U\n- Broadcast input across panes with Ctrl+Shift+B\n- Open the command palette with Ctrl+Shift+P\n",
        )?;
    }
    let todo = base.join("todo.txt");
    if !todo.exists() {
        std::fs::write(&todo, "(A) try the command palette +hivefield @demo\ntoggle me with Ctrl+Shift+U\nx 2026-01-01 already completed task\n")?;
    }
    Ok(base.to_path_buf())
}

fn help_text() -> String {
    format!(
        "hivefield {version} — native Vulkan-rendered terminal\n\n\
         USAGE:\n    hivefield [OPTIONS] [DIRECTORY]\n\n\
         OPTIONS:\n\
         \x20   --software-vulkan        Allow a CPU Vulkan device (lavapipe/SwiftShader).\n\
         \x20                          Software rendering is never chosen implicitly.\n\
         \x20   --doctor                 Print Vulkan device diagnostics and exit.\n\
         \x20   --api-info               Print the running app's control API url/token/pid JSON and exit.\n\
         \x20   --check-updates          Check GitHub releases for a newer version. Exit 0 up to\n\
         \x20                          date, 10 update available, 2 error. --prerelease includes\n\
         \x20                          prereleases.\n\
         \x20   --download-update        Check, download, verify and stage a newer binary under\n\
         \x20                          <config>/dev.hivefield.terminal/updates/<version>/.\n\
         \x20   --apply-update <staged> <target>\n\
         \x20                          Copy a staged binary over <target> (atomic rename).\n\
         \x20   --cwd <DIR>              Starting directory for new shells.\n\
         \x20   --shell <PROGRAM>        Shell program to run (default: $SHELL).\n\
         \x20   --theme <NAME>           Start with a built-in theme (e.g. \"Hive Dark\").\n\
         \x20   --font <FAMILY>          Terminal font family (default: system monospace).\n\
         \x20   --font-size <PX>         Terminal font size in pixels (default 15).\n\
         \x20   --no-restore             Do not restore the previous tabs/splits for this directory.\n\
         \x20   --demo                   Launch in a sample project directory (README, todo.txt).\n\
         \x20   --transparent            Create a transparent window (needs a compositor; honours the opacity setting).\n\
         \x20   --validation             Enable Vulkan validation layers when installed.\n\
         \x20   -V, --version            Print version and exit.\n\
         \x20   -h, --help               Print this help and exit.\n\n\
         KEYBOARD:\n\
         \x20   Ctrl+Shift+T             New tab\n\
         \x20   Ctrl+Shift+O             Open directory\n\
         \x20   Ctrl+Shift+X             File explorer\n\
         \x20   Ctrl+Tab / Ctrl+Shift+Tab  Next / previous tab\n\
         \x20   Ctrl+Shift+D / E         Split right / down\n\
         \x20   Ctrl+Shift+M             Toggle pane maximize\n\
         \x20   Ctrl+Shift+A             Balance panes\n\
         \x20   Ctrl+Shift+W             Close pane\n\
         \x20   Ctrl+Shift+C / V         Copy selection / paste\n\
         \x20   Ctrl+Shift+F             Find in terminal (Alt+R regex, Alt+C case, Alt+W whole word)\n\
         \x20   Ctrl+click               Open a link under the pointer\n\
         \x20   Ctrl+Shift+N             New window\n\
         \x20   Ctrl+Shift+P             Command palette\n\
         \x20   Ctrl+Shift+K             Next theme\n\
         \x20   Ctrl+Shift+= / - / 0     Zoom in / out / reset\n\
         \x20   Ctrl+Shift+Home / End    Scroll to top / bottom\n\
         \x20   F1                       Keyboard shortcuts\n",
        version = env!("CARGO_PKG_VERSION")
    )
}

/// Exit code for `--check-updates`: 0 when up to date, 10 when an update is
/// available (errors use 2, matching CLI usage errors).
pub const UPDATE_AVAILABLE_EXIT: u8 = 10;

fn check_updates(allow_prerelease: bool) -> ExitCode {
    let current = updater::current_version();
    match updater::check_for_update(updater::REPO, &current, allow_prerelease) {
        Ok(Some(info)) => {
            println!("Update available: v{} (current v{})", info.version, current);
            println!("  asset: {}", info.asset.name);
            if let Some(name) = &info.name {
                println!("  release: {name}");
            }
            if let Some(notes) = &info.notes {
                let first_lines: Vec<&str> = notes.lines().take(8).collect();
                if !first_lines.is_empty() {
                    println!("  notes:");
                    for line in first_lines {
                        println!("    {line}");
                    }
                }
            }
            println!("Run `hivefield --download-update` to stage it, then `hivefield --apply-update <staged> <target>` to install.");
            ExitCode::from(UPDATE_AVAILABLE_EXIT)
        }
        Ok(None) => {
            println!("Up to date (v{current})");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Update check failed: {e}");
            ExitCode::from(2)
        }
    }
}

fn download_update(allow_prerelease: bool) -> ExitCode {
    let current = updater::current_version();
    let info = match updater::check_for_update(updater::REPO, &current, allow_prerelease) {
        Ok(Some(info)) => info,
        Ok(None) => {
            println!("Up to date (v{current})");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("Update check failed: {e}");
            return ExitCode::from(2);
        }
    };
    let Some(config_dir) = config::config_dir() else {
        eprintln!("Update failed: could not resolve the config directory");
        return ExitCode::from(2);
    };
    match updater::download_and_stage(&info, &config_dir, None) {
        Ok(staged) => {
            println!("Staged update v{} at {}", info.version, staged.display());
            println!(
                "Install it with: hivefield --apply-update {} <target-binary>",
                staged.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Update failed: {e}");
            ExitCode::from(2)
        }
    }
}

fn apply_update(staged: &std::path::Path, target: &std::path::Path) -> ExitCode {
    match updater::apply_update(staged, target) {
        Ok(()) => {
            println!("Installed {} -> {}", staged.display(), target.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Apply update failed: {e}");
            ExitCode::from(2)
        }
    }
}

fn doctor(options: &Options) -> ExitCode {
    let vk_options = VkOptions {
        allow_software: options.software,
        app_name: config::APP_NAME.into(),
        validation: options.validation,
    };
    match VkBackend::new(&vk_options, None) {
        Ok(backend) => {
            let info = backend.device_info();
            println!("hivefield {} (native renderer)", env!("CARGO_PKG_VERSION"));
            println!("renderer: custom 2D renderer, Vulkan-only backend");
            for (key, value) in backend.diagnostics() {
                println!("{key}: {value}");
            }
            println!("hivefield_backend: {}", backend.backend_name());
            if info.software {
                println!(
                    "note: using a software Vulkan device because --software-vulkan was passed"
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("hivefield --doctor: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `--api-info`: print the running app's `{ url, token, pid }` JSON, or `{}`
/// when the native app is not running.
fn print_api_info() -> ExitCode {
    match control_api::read_default_api_info() {
        Some(info) => {
            match serde_json::to_string_pretty(&info) {
                Ok(json) => println!("{json}"),
                Err(e) => {
                    eprintln!("hivefield --api-info: {e}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        None => {
            eprintln!(
                "hivefield --api-info: no running native control API ({} not found)",
                control_api::api_info_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "native-api.json".into())
            );
            println!("{{}}");
            ExitCode::SUCCESS
        }
    }
}

struct AppLogger {
    file: Option<std::sync::Mutex<std::fs::File>>,
    stderr: bool,
}

impl log::Log for AppLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }
    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!("[{}] {}\n", record.level(), record.args());
        if self.stderr {
            eprint!("{line}");
        }
        if let Some(file) = &self.file {
            use std::io::Write;
            if let Ok(mut f) = file.lock() {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
    fn flush(&self) {
        if let Some(file) = &self.file {
            if let Ok(mut f) = file.lock() {
                use std::io::Write;
                let _ = f.flush();
            }
        }
    }
}

fn init_logging() {
    let stderr = cfg!(debug_assertions) || std::env::var_os("HIVEFIELD_LOG").is_some();
    // Append to <config>/dev.hivefield.terminal/logs/hivefield.log. Failures
    // to open the log file are ignored: logging must never block startup.
    let file = config::config_dir()
        .and_then(|dir| {
            let logs = dir.join("logs");
            std::fs::create_dir_all(&logs).ok()?;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(logs.join("hivefield.log"))
                .ok()
        })
        .map(std::sync::Mutex::new);
    let logger = Box::leak(Box::new(AppLogger { file, stderr }));
    let _ = log::set_logger(logger);
    log::set_max_level(log::LevelFilter::Info);
}

fn main() -> ExitCode {
    init_logging();
    let cli = parse_cli(std::env::args());
    match cli {
        Cli::Help => {
            print!("{}", help_text());
            ExitCode::SUCCESS
        }
        Cli::Version => {
            println!("hivefield {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Cli::Error(message) => {
            eprintln!("hivefield: {message}");
            ExitCode::from(2)
        }
        Cli::Doctor(options) => doctor(&options),
        Cli::ApiInfo => print_api_info(),
        Cli::CheckUpdates { allow_prerelease } => check_updates(allow_prerelease),
        Cli::DownloadUpdate { allow_prerelease } => download_update(allow_prerelease),
        Cli::ApplyUpdate { staged, target } => apply_update(&staged, &target),
        Cli::Run(mut options) => {
            if options.demo {
                let base = config::config_dir()
                    .unwrap_or_else(std::env::temp_dir)
                    .join("demo");
                match prepare_demo_dir(&base) {
                    Ok(dir) => options.cwd = Some(dir),
                    Err(e) => eprintln!("hivefield: could not prepare the demo project: {e}"),
                }
            }
            match app::run(options) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("hivefield: {e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        parse_cli(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn defaults_to_run_with_no_options() {
        assert_eq!(parse(&["hivefield"]), Cli::Run(Options::default()));
    }

    #[test]
    fn software_flag_has_two_spellings() {
        let expected = Options {
            software: true,
            ..Default::default()
        };
        assert_eq!(
            parse(&["hivefield", "--software-vulkan"]),
            Cli::Run(expected.clone())
        );
        assert_eq!(parse(&["hivefield", "--software"]), Cli::Run(expected));
        assert!(!Options::default().software);
    }

    #[test]
    fn doctor_version_and_help_are_modes() {
        assert_eq!(
            parse(&["hivefield", "--doctor"]),
            Cli::Doctor(Options::default())
        );
        assert_eq!(
            parse(&["hivefield", "--doctor", "--software-vulkan"]),
            Cli::Doctor(Options {
                software: true,
                ..Options::default()
            })
        );
        assert_eq!(parse(&["hivefield", "--version"]), Cli::Version);
        assert_eq!(parse(&["hivefield", "-V"]), Cli::Version);
        assert_eq!(parse(&["hivefield", "--help"]), Cli::Help);
        assert_eq!(parse(&["hivefield", "-h"]), Cli::Help);
    }

    #[test]
    fn directory_shell_theme_and_cwd_forms() {
        let cli = parse(&[
            "hivefield",
            "/tmp/project",
            "--shell",
            "/bin/zsh",
            "--theme=Nord",
            "--cwd=/var",
        ]);
        match cli {
            Cli::Run(o) => {
                assert_eq!(o.cwd, Some(PathBuf::from("/var")));
                assert_eq!(o.shell.as_deref(), Some("/bin/zsh"));
                assert_eq!(o.theme.as_deref(), Some("Nord"));
            }
            other => panic!("unexpected {other:?}"),
        }
        match parse(&["hivefield", "/tmp/project"]) {
            Cli::Run(o) => assert_eq!(o.cwd, Some(PathBuf::from("/tmp/project"))),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn font_and_restore_options_parse() {
        match parse(&[
            "hivefield",
            "--font",
            "Maple Mono NF",
            "--font-size",
            "17.5",
            "--no-restore",
        ]) {
            Cli::Run(o) => {
                assert_eq!(o.font.as_deref(), Some("Maple Mono NF"));
                assert_eq!(o.font_size, Some(17.5));
                assert!(o.no_restore);
            }
            other => panic!("unexpected {other:?}"),
        }
        match parse(&["hivefield", "--font=Iosevka", "--font-size=14"]) {
            Cli::Run(o) => {
                assert_eq!(o.font.as_deref(), Some("Iosevka"));
                assert_eq!(o.font_size, Some(14.0));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(parse(&["hivefield", "--font"]), Cli::Error(m) if m.contains("--font")));
        assert!(
            matches!(parse(&["hivefield", "--font-size", "big"]), Cli::Error(m) if m.contains("--font-size"))
        );
    }

    #[test]
    fn demo_flag_parses_and_prepares_a_sample_project() {
        match parse(&["hivefield", "--demo"]) {
            Cli::Run(o) => assert!(o.demo),
            other => panic!("unexpected {other:?}"),
        }
        assert!(!Options::default().demo);
        assert!(help_text().contains("--demo"));
        let base = std::env::temp_dir().join(format!("hivefield-demo-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = prepare_demo_dir(&base).unwrap();
        assert!(dir.join("README.md").exists());
        assert!(dir.join("todo.txt").exists());
        // A second call keeps user edits.
        std::fs::write(dir.join("todo.txt"), "my own task\n").unwrap();
        prepare_demo_dir(&base).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("todo.txt")).unwrap(),
            "my own task\n"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn bad_arguments_report_errors_instead_of_panicking() {
        assert!(matches!(parse(&["hivefield", "--nope"]), Cli::Error(m) if m.contains("--nope")));
    }

    #[test]
    fn transparent_flag_opts_into_alpha_window() {
        assert!(!Options::default().transparent);
        match parse(&["hivefield", "--transparent"]) {
            Cli::Run(o) => assert!(o.transparent),
            other => panic!("unexpected {other:?}"),
        }
        assert!(
            matches!(parse(&["hivefield", "--doctor", "--transparent"]), Cli::Doctor(o) if o.transparent)
        );
        assert!(matches!(parse(&["hivefield", "--shell"]), Cli::Error(m) if m.contains("--shell")));
        assert!(matches!(parse(&["hivefield", "--cwd"]), Cli::Error(m) if m.contains("--cwd")));
        assert!(matches!(parse(&["hivefield", "--theme"]), Cli::Error(m) if m.contains("--theme")));
        assert!(
            matches!(parse(&["hivefield", "a", "b"]), Cli::Error(m) if m.contains("unexpected"))
        );
    }

    #[test]
    fn api_info_flag_is_a_mode_and_documented_in_help() {
        assert_eq!(parse(&["hivefield", "--api-info"]), Cli::ApiInfo);
        assert!(help_text().contains("--api-info"));
    }

    #[test]
    fn help_text_documents_software_mode_and_shortcuts() {
        let h = help_text();
        assert!(h.contains("--software-vulkan"));
        assert!(h.contains("never chosen implicitly"));
        assert!(h.contains("Ctrl+Shift+P"));
        assert!(h.contains("--doctor"));
        assert!(h.contains("--api-info"));
        assert!(h.contains("--transparent"));
        assert!(h.contains("--check-updates"));
        assert!(h.contains("--apply-update"));
        assert!(h.contains("Ctrl+Shift+N"));
        assert!(h.contains("Ctrl+Shift+O"));
        assert!(h.contains("Ctrl+Shift+X"));
    }

    #[test]
    fn update_cli_flags_parse() {
        assert_eq!(
            parse(&["hivefield", "--check-updates"]),
            Cli::CheckUpdates {
                allow_prerelease: false
            }
        );
        assert_eq!(
            parse(&["hivefield", "--check-updates", "--prerelease"]),
            Cli::CheckUpdates {
                allow_prerelease: true
            }
        );
        assert_eq!(
            parse(&["hivefield", "--download-update"]),
            Cli::DownloadUpdate {
                allow_prerelease: false
            }
        );
        assert_eq!(
            parse(&[
                "hivefield",
                "--apply-update",
                "/tmp/staged/hivefield",
                "/usr/local/bin/hivefield"
            ]),
            Cli::ApplyUpdate {
                staged: PathBuf::from("/tmp/staged/hivefield"),
                target: PathBuf::from("/usr/local/bin/hivefield")
            }
        );
        assert!(
            matches!(parse(&["hivefield", "--apply-update"]), Cli::Error(m) if m.contains("--apply-update"))
        );
        assert!(
            matches!(parse(&["hivefield", "--apply-update", "only-one"]), Cli::Error(m) if m.contains("--apply-update"))
        );
    }
}
