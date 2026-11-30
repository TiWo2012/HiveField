// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `hivefield --demo-prepare`: create/refresh the sample project, print
    // its path, and exit. Provisioning scripts can use this to populate the
    // demo folder without a display; it never boots the GUI.
    if std::env::args().any(|a| a == "--demo-prepare") {
        match hivefield_lib::prepare_demo_cli() {
            Ok(dir) => println!("{}", dir.display()),
            Err(e) => {
                eprintln!("failed to prepare the hiveField demo project: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    // `hivefield --demo`: enter the sample project (created on first use),
    // then boot the app there with the compatibility report enabled. A setup
    // failure must not block the GUI — it launches in the normal directory
    // instead.
    if std::env::args().any(|a| a == "--demo") {
        if let Err(e) = hivefield_lib::prepare_demo_launch() {
            eprintln!("hiveField demo setup failed; launching normally: {e}");
        }
    }
    // `hivefield --doctor`: print the diagnostics blob (same data as the
    // palette's "Copy diagnostics") to stdout and exit without booting the
    // app — for users who can't open the UI. Note: release builds hide the
    // console on Windows (`windows_subsystem`), so there the palette action
    // is the way to get diagnostics.
    if std::env::args().any(|a| a == "--doctor" || a == "doctor") {
        let blob = hivefield_lib::diagnostics_cli();
        println!(
            "{}",
            serde_json::to_string_pretty(&blob).expect("diagnostics blob must serialize")
        );
        return;
    }
    // `hivefield --api-info`: print the local control API URL and bearer token
    // (same JSON an agent needs), also without booting the app.
    if std::env::args().any(|a| a == "--api-info" || a == "api-info") {
        let info = hivefield_lib::api_info_cli();
        println!(
            "{}",
            serde_json::to_string_pretty(&info).expect("api info must serialize")
        );
        return;
    }
    // `hivefield --tui`: run the experimental terminal UI instead of the
    // Tauri window. It owns the terminal (raw mode/alternate screen) and
    // restores it on exit; the GUI path below is never touched.
    if std::env::args().any(|a| a == "--tui" || a == "tui") {
        if let Err(err) = hivefield_lib::run_tui() {
            eprintln!("hivefield --tui: {err}");
            std::process::exit(1);
        }
        return;
    }
    // Install the panic hook before booting Tauri: a panic during startup gets
    // the same payload + backtrace trail as one after the logger is ready.
    hivefield_lib::install_panic_hook();
    hivefield_lib::run();
}
