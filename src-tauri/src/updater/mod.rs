//! Built-in updater: checks the `TiWo2012/HiveField` GitHub repository for
//! releases, downloads the latest one, and installs it to the same location
//! the repo's `install.sh` installer uses (`curl | sh`, see the repo root).
//!
//! The install-location logic MUST stay in sync with `install.sh` — both
//! honor the `HF_INSTALL_DIR` environment variable and otherwise fall back to
//! `$HOME/.local/bin` (unix) / `%LOCALAPPDATA%\hivefield\bin` (Windows).
//! Release assets are expected to follow the naming convention
//! `hivefield-<os>-<arch>.tar.gz` (unix, containing a `hivefield` binary) and
//! `hivefield-windows-<arch>.exe` (Windows); a bare `hivefield-<os>-<arch>`
//! binary is accepted as a fallback. The `.github/workflows/release.yml`
//! workflow publishes exactly these assets.
//!
//! The names themselves live in the repo-root `install-assets.json` — the
//! single source of truth shared with `install.sh` and `install.ps1`. This
//! module embeds that manifest at compile time (`include_str!`), and
//! `scripts/install-assets.test.ts` asserts the shell installers still match
//! it. Update the manifest, not the hard-coded names, when the convention
//! changes.
//!
//! Every release also ships `checksums.txt` (SHA-256 per asset, `sha256sum`
//! format). `install_blocking` downloads it, looks up the selected asset's
//! digest, and refuses to install on a missing entry or a mismatch — the same
//! contract install.sh and install.ps1 honor.
//!
//! IPC surface:
//!
//!   - `updater_check()`  — query the latest release; return the version,
//!     changelog, matching asset, and the install directory (no download).
//!   - `updater_install()` — download the latest release and install it,
//!     emitting `updater://progress` while the download advances and
//!     `updater://done` once it is in place.
//!
//! Every platform also gets an application-launcher entry, (re)written on
//! each install/update so it always points at the current install location:
//!
//!   - Linux: a freedesktop `.desktop` menu entry (and the app icon PNG,
//!     shipped inside the release tarball) under `$XDG_DATA_HOME` (default
//!     `~/.local/share`) — `register_desktop_entry()` / install.sh's
//!     `install_desktop_entry()`.
//!   - macOS: a minimal `.app` bundle in `~/Applications` (Launchpad,
//!     Spotlight, Finder) wrapping the installed binary, with the icon
//!     (`hivefield.icns`) shipped inside the release tarball —
//!     `register_app_bundle()` / install.sh's `install_app_bundle()`.
//!   - Windows: a Start Menu shortcut (`hiveField.lnk` under
//!     `%APPDATA%\Microsoft\Windows\Start Menu\Programs`) created via
//!     PowerShell's WScript.Shell COM — `register_start_menu_shortcut()` /
//!     install.ps1's `New-StartMenuShortcut`.
//!
//! All three are best-effort: a launcher entry that fails to write (read-only
//! data dirs, missing HOME/APPDATA) warns but never fails the install.
//!
//! Both honor the `HF_VERSION` env var to pin a specific release tag (used by
//! tests/CI and matching install.sh).
//!
//! Version comparison: release tags are `v<version>-build.<run_number>` (see
//! `.github/workflows/release.yml`), so the running binary embeds its own CI
//! build number at compile time (build.rs reads `HF_BUILD_NUMBER`) and reports
//! e.g. `0.1.1-build.9` as its version. Without the build number a freshly
//! installed release would compare as older than its own tag and the updater
//! would claim an update is available forever.

mod asset;
mod checksum;
pub(crate) mod install;
mod install_dir;
mod launcher;
mod version;

#[cfg(test)]
mod tests;

pub(crate) use install_dir::install_dir;
