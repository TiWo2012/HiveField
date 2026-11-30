// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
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
