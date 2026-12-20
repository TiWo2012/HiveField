# Installing & Updating

> **Note:** the release/install pipeline now builds the native Cargo
> workspace and publishes `hivefield-{linux,macos}-{arch}.tar.gz`,
> `hivefield-windows-x86_64.exe` and `checksums.txt` (see
> `.github/workflows/release.yml`). Some Tauri-era details below are historical.

hiveField ships prebuilt binaries for **Linux**, **macOS**, and **Windows**
(every release is built by CI and tested on all three OSes).

- [Installing](#installing)
  - [Linux](#linux)
  - [macOS](#macos)
  - [Windows](#windows)
  - [Try the demo](#try-the-demo)
- [Updating](#updating)
  - [Install location](#install-location)
  - [Application launcher entries](#application-launcher-entries)
  - [Release assets & checksums](#release-assets--checksums)

## Installing

Grab the latest release from the
[releases page](https://github.com/TiWo2012/HiveField/releases), or use the
installer for your platform below.

### Linux

```sh
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
```

The script downloads the latest release, installs `hivefield` to
`~/.local/bin` (or `$HF_INSTALL_DIR`), and prints a PATH hint when needed.
`.deb`, `.rpm`, and AppImage packages are also attached to each
[release](https://github.com/TiWo2012/HiveField/releases).

### macOS

The same installer works on macOS — both Intel (`x86_64`) and Apple Silicon
(`aarch64`) — it detects your architecture automatically:

```sh
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
```

This installs the `hivefield` CLI to `~/.local/bin`. Prefer a GUI app?
Download the `.dmg` (drag `hiveField Terminal.app` into Applications) or the
`.app` zip from the [releases page](https://github.com/TiWo2012/HiveField/releases).

> **Note:** macOS binaries are currently **unsigned and not notarized**.
> The first time you launch the app, right-click it and choose **Open**
> (Gatekeeper), or run the raw binary from a terminal.

### Windows

Install from **PowerShell** (no git clone needed):

```powershell
irm https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.ps1 | iex
```

The script downloads the latest release, installs `hivefield.exe` to
`%LOCALAPPDATA%\hivefield\bin`, and adds that directory to your **user PATH**
so `hivefield` works from any terminal. Open a new terminal afterwards for the
PATH change to take effect.

| Variable | Default | Purpose |
|----------|---------|---------|
| `HF_VERSION` | latest release | Pin a release tag, e.g. `v0.2.0` |
| `HF_INSTALL_DIR` | `%LOCALAPPDATA%\hivefield\bin` | Install elsewhere |
| `HF_NO_PATH` | unset | Set to `1` to skip the PATH update |
| `HF_NO_SHORTCUT` | unset | Set to `1` to skip the Start Menu shortcut |
| `HF_DEMO_DIR` | `%APPDATA%\dev.hivefield.terminal\demo` | Demo project location |
| `HF_NO_DEMO` | unset | Set to `1` to skip the demo project and launcher |

Prefer an installer? Grab the **NSIS setup** (`.exe`) or **MSI** package from
the [releases page](https://github.com/TiWo2012/HiveField/releases); the
installer ensures WebView2 is present if missing.

> **Note:** Windows binaries are unsigned; SmartScreen may show a warning —
> choose **More info → Run anyway**.

### Try the demo

Both installers also create a small, disposable sample project and a
**hiveField Demo** launcher. Opening it runs `hivefield --demo`, which:

- creates (or reuses) a throwaway project in the app data directory —
  `~/.local/share/dev.hivefield.terminal/demo` on Linux,
  `~/Library/Application Support/dev.hivefield.terminal/demo` on macOS, or
  `%APPDATA%\dev.hivefield.terminal\demo` on Windows;
- opens a few panes there (two shells plus the Todo.txt renderer) so you can
  try splits, the palette, search, and the right sidebar without touching
  your own repositories;
- shows a host compatibility report: shell, PTY device, UTF-8 locale, inline
  image support, WebView version, and git availability.

The project is safe to edit or delete; the next demo launch recreates missing
files. Use `HF_DEMO_DIR` to choose another location, or `HF_NO_DEMO=1` to skip
the demo entirely. Run `hivefield --demo` directly to open it without the
launcher, and `hivefield --demo-prepare` to only create the files (useful for
provisioning scripts).

## Updating

hiveField can update itself from the [TiWo2012/HiveField](https://github.com/TiWo2012/HiveField)
GitHub releases — the app checks the releases API, downloads the latest
release, and installs it. There are two ways to update:

**In-app (Settings → Updates)** — shows your current version, the latest
release with its changelog, and the install location; *Check for updates*
queries GitHub and *Download & install* fetches the release (with a progress
bar) and installs it. The **Update source** dropdown follows either **Stable
(master)** releases or **Dev (dev branch)** prereleases. Restart hiveField to
run the new version.

**Terminal** — the same install, from a shell:

```sh
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.ps1 | iex
```

### Install location

Both install to the **same location** (the app's updater and the installers
share the rule):

1. `$HF_INSTALL_DIR` when set, otherwise
2. `$HOME/.local/bin` (unix) / `%LOCALAPPDATA%\hivefield\bin` (Windows)

### Application launcher entries

Installing also registers hiveField in your OS's application launcher, and
the entry is (re)written on every install or update so it always points at
the current install location:

- **Linux** — a `.desktop` entry under
  `$XDG_DATA_HOME/applications/hivefield.desktop` (`~/.local/share/applications`
  by default) plus the app icon in the hicolor theme under the same data
  directory. The icon is bundled with the installer and the built-in updater,
  so the entry gets the hiveField icon even when the release asset is a bare
  binary or an older release that shipped none.
- **macOS** — a minimal `hiveField Terminal.app` bundle in `~/Applications`
  (Launchpad, Spotlight, Finder) wrapping the installed binary, with the
  release's icon when it ships one.
- **Windows** — a `hiveField.lnk` Start Menu shortcut under
  `%APPDATA%\Microsoft\Windows\Start Menu\Programs`.

A second **hiveField Demo** launcher is created next to the normal entry on
all three platforms (`hivefield-demo.desktop`, `hiveField Demo.app`,
`hiveField Demo.lnk`); it runs `hivefield --demo`.

All of these are best-effort: a launcher entry that fails to write (read-only
data dirs, missing `HOME`/`APPDATA`) is skipped with a warning and never
undoes a successful install. `install.ps1` honors `HF_NO_SHORTCUT=1` to skip
the Start Menu shortcut (mirroring `HF_NO_PATH`), and both installers honor
`HF_NO_DEMO=1` to skip the demo project and launcher.

### Release assets & checksums

`install.sh` / `install.ps1` also honor `HF_VERSION` to pin a release tag
(`HF_VERSION=v0.2.0`). The release assets are named
`hivefield-<os>-<arch>.tar.gz` (containing the `hivefield` binary) on unix and
`hivefield-windows-<arch>.exe` on Windows; the release workflow publishes them
automatically for Linux, macOS (x86_64 + aarch64), and Windows. If a release
lacks the tarball, a bare `hivefield-<os>-<arch>` binary is used instead. The
naming patterns live in the repo-root `install-assets.json`, which the updater
embeds and `scripts/install-assets.test.ts` checks against both installers —
change the manifest, not the hard-coded copies.

Every release also publishes a `checksums.txt` (SHA-256 in `sha256sum`
format). The built-in updater, `install.sh`, and `install.ps1` download it and
**refuse to install** when the asset has no entry or its digest does not
match, so a corrupted or tampered download never replaces a working binary.

For how releases are cut, see [RELEASING.md](RELEASING.md).
