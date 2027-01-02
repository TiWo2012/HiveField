# Installing & Updating

hiveField ships native prebuilt binaries built by
`.github/workflows/release.yml`: Linux x86_64, macOS arm64 (with the MoltenVK
runtime) and Windows x86_64. Every release also publishes `checksums.txt`
(SHA-256, `sha256sum` format). There are currently no `.deb`, `.rpm`, AppImage,
`.dmg`, `.app` zip, NSIS or MSI packages attached to releases — the installers
below install the tarball/executable and create launcher entries themselves.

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

### Linux

```sh
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
```

The script resolves the latest GitHub release (or `HF_VERSION`), downloads the
matching asset, verifies its SHA-256 against the release's `checksums.txt`, and
installs `hivefield` into `$HF_INSTALL_DIR` or `~/.local/bin`. Re-running it is
how you update. It prints a PATH hint when the install directory is not on your
`PATH` (it does not edit shell startup files).

Requirements: a Vulkan-capable driver (or Mesa lavapipe/SwiftShader with
`--software-vulkan`) and the usual X11/Wayland/fontconfig runtime libraries.

### macOS

The same installer works on macOS and detects the architecture:

```sh
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
```

Current releases publish `hivefield-macos-arm64.tar.gz` containing `hivefield`,
`libMoltenVK.dylib`, `libvulkan.dylib`, `MoltenVK_icd.json` and
`hivefield.icns`. These runtime files must stay next to the `hivefield`
binary. Note that the current `install.sh` extracts the archive but copies only
the `hivefield` binary into `~/.local/bin`, so on macOS you may need to unpack
the release tarball yourself and keep the MoltenVK files beside the binary (or
copy them from the tarball into `~/.local/bin`).

> **Note:** macOS binaries are **unsigned and not notarized**. The first launch
> may require right-click → **Open** (Gatekeeper) or allowing it in System
> Settings.

### Windows

```powershell
irm https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.ps1 | iex
```

The script resolves the latest release (or `HF_VERSION`), downloads
`hivefield-windows-x86_64.exe`, verifies it against `checksums.txt`, installs
it to `%HF_INSTALL_DIR%` or `%LOCALAPPDATA%\hivefield\bin`, adds that directory
to your **user PATH** unless `HF_NO_PATH=1`, and creates Start Menu shortcuts
(best-effort). Open a new terminal for the PATH change to take effect.

| Variable (install.ps1) | Default | Purpose |
|---|---|---|
| `HF_VERSION` | latest release | Pin a release tag, e.g. `v0.2.0` (leading `v` optional) |
| `HF_INSTALL_DIR` | `%LOCALAPPDATA%\hivefield\bin` | Install elsewhere |
| `HF_NO_PATH` | unset | Set to `1` to skip the PATH update |
| `HF_NO_SHORTCUT` | unset | Set to `1` to skip Start Menu shortcuts |
| `HF_DEMO_DIR` | `%APPDATA%\dev.hivefield.terminal\demo` | Demo project directory seeded by the installer |
| `HF_NO_DEMO` | unset | Set to `1` to skip the demo project and launcher |

`install.sh` honors `HF_VERSION`, `HF_INSTALL_DIR`, `HF_DEMO_DIR` and
`HF_NO_DEMO` (`HF_NO_SHORTCUT` is Windows-only).

> **Note:** Windows binaries are unsigned; SmartScreen may warn — choose
> **More info → Run anyway**.

### Try the demo

Both installers create a small sample project and a **hiveField Demo**
launcher (`.desktop` entry on Linux, `hiveField Demo.app` on macOS,
`hiveField Demo.lnk` on Windows). Opening the launcher runs
`hivefield --demo`, which:

- ensures a sample project under the app config directory
  (`<config>/dev.hivefield.terminal/demo`, e.g.
  `~/.config/dev.hivefield.terminal/demo` on Linux) has `README.md` and
  `todo.txt`, creating missing files without overwriting edits;
- launches the normal windowed app with that directory as the project (the
  splash screen appears as usual — there is no compatibility-report overlay or
  pre-opened panes).

The installer's own sample project directory is controlled by `HF_DEMO_DIR`
(defaulting to the OS data directory) and `HF_NO_DEMO=1` skips seeding it and
registering the demo launcher.

## Updating

hiveField checks GitHub releases for `TiWo2012/HiveField` using semantic
version comparison. There are two update paths; neither replaces a running
binary behind your back:

**Installers (recommended)** — re-run the same `install.sh` or `install.ps1`
command shown above; it always fetches the latest release, verifies
`checksums.txt`, and overwrites the installed binary.

**Built-in updater CLI** — check, download/verify/stage, then explicitly apply:

```sh
hivefield --check-updates        # exit 0 up to date, 10 update available, 2 error
hivefield --download-update      # verify + stage under <config>/dev.hivefield.terminal/updates/<version>/
hivefield --apply-update <staged> <target-binary>
```

Add `--prerelease` to `--check-updates`/`--download-update` to include dev
prereleases. In the app, open **Settings → Updates** to check for a newer
stable release, read its release notes, and **Download & install** it over the
running binary (SHA-256 verified; restart to use it). The palette's **Check
for updates** runs the same background check. See
[NATIVE_UPDATER.md](NATIVE_UPDATER.md) for staging layout and security details.
There is no stable/dev update-source selector in the native app.

### Install location

`install.sh` installs to `$HF_INSTALL_DIR` when set, otherwise
`$HOME/.local/bin`. `install.ps1` installs to `$HF_INSTALL_DIR` when set,
otherwise `%LOCALAPPDATA%\hivefield\bin`. The built-in updater's
`--apply-update <staged> <target>` writes to whatever `<target>` path you pass.

### Application launcher entries

Installing registers hiveField in the OS launcher (best-effort; failures warn
and never undo a successful binary install). Re-running the installer refreshes
the entry to point at the current install location:

- **Linux** — `$XDG_DATA_HOME/applications/dev.hivefield.terminal.desktop`
  (`~/.local/share/applications` by default) plus the icon in the hicolor theme
  (`.../icons/hicolor/128x128/apps/dev.hivefield.terminal.png`, with a legacy
  `hivefield.png` alias). The desktop entry is named for the reverse-DNS
  application id and sets `StartupWMClass=dev.hivefield.terminal`, matching the
  window's Wayland `app_id` and X11 `WM_CLASS`, so launchers and app-aware tools
  such as dictation apps identify hiveField correctly. The icon is bundled inside
  `install.sh` as a fallback when the release asset lacks one, so the entry
  still gets the hiveField icon.
- **macOS** — a minimal `hiveField Terminal.app` bundle in `~/Applications`
  (Launchpad/Spotlight/Finder) wrapping the installed binary, with the
  release's `.icns` when present.
- **Windows** — `hiveField.lnk` under
  `%APPDATA%\Microsoft\Windows\Start Menu\Programs`.

A second **hiveField Demo** launcher is created next to the normal entry on
all three platforms (`dev.hivefield.terminal.demo.desktop`, `hiveField Demo.app`,
`hiveField Demo.lnk`); it runs the installed binary with `--demo`. On Windows,
`HF_NO_SHORTCUT=1` skips both Start Menu shortcuts and `HF_NO_DEMO=1` skips
the demo project/launcher; on Unix `HF_NO_DEMO=1` skips the demo project and
launcher.

### Release assets & checksums

The release workflow publishes:

| Asset | Platform | Contents |
|---|---|---|
| `hivefield-linux-x86_64.tar.gz` | Linux x86_64 | `hivefield`, `hivefield.png` |
| `hivefield-macos-arm64.tar.gz` | macOS arm64 | `hivefield`, `libMoltenVK.dylib`, `libvulkan.dylib`, `MoltenVK_icd.json`, `hivefield.icns` |
| `hivefield-windows-x86_64.exe` | Windows x86_64 | bare executable |
| `checksums.txt` | all | SHA-256 digests in `sha256sum` format |

The naming contract lives in `install-assets.json` at the repo root and is
embedded by the updater; `scripts/install-assets.test.ts` asserts that
`install.sh`, `install.ps1` and the updater agree with it. If a release lacks
the canonical tarball, the updater and `install.sh` fall back to a bare
`hivefield-<os>-<arch>` binary and then a plain `hivefield` binary.

Every release publishes `checksums.txt`; the built-in updater, `install.sh`
and `install.ps1` download it and **refuse to install** when the manifest or
entry is missing or the SHA-256 digest does not match.

For how releases are cut, see [RELEASING.md](RELEASING.md).
