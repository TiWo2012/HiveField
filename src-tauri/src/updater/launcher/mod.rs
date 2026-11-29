//! Per-platform application-launcher registration (Linux desktop entry,
//! macOS Launchpad bundle, Windows Start Menu shortcut). Each backend is
//! best-effort: failures are logged by the caller and never fail an install.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux::*;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;
#[cfg(target_os = "windows")]
pub(crate) use windows::*;
