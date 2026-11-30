//! Experimental terminal UI, launched with `hivefield --tui`.
//!
//! The GUI is the primary product; this module is a deliberately small,
//! dependency-light alternative for machines without a webview (or for users
//! who live in the terminal). It runs the same idea — real `$SHELL` PTYs in
//! tabs — rendered in the current terminal instead of a Tauri window.
//!
//! Layout:
//!   - [`screen`] parses ANSI output into a styled cell grid (with scrollback);
//!   - [`session`] owns a PTY + reader thread + screen;
//!   - [`input`] maps key events to the bytes a shell expects;
//!   - [`app`] is the ratatui UI and event loop.
//!
//! Limits (intentional for the experimental version): no splits, no mouse
//! reporting, no kitty graphics, no settings/workspace persistence, and the
//! shells live only as long as the TUI process.

mod app;
mod input;
mod screen;
mod session;

/// Launch the experimental TUI in the current directory.
///
/// Caller (`main.rs`) decides when to use it (`--tui`), before any Tauri
/// runtime is initialized.
pub fn run() -> Result<(), String> {
    app::run()
}
