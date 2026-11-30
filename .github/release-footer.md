## Downloads

### Linux
- Updater tarball (`hivefield-linux-x86_64.tar.gz`) — used by the built-in updater and `install.sh`
- Raw executable, `.deb` package, `.rpm` package, AppImage

### macOS
- Updater tarballs (`hivefield-macos-{x86_64,aarch64}.tar.gz`) — used by the built-in updater and `install.sh`
- `.dmg` and `.app` bundles per architecture

### Windows
- Updater executable (`hivefield-windows-x86_64.exe`) — used by the built-in updater and `install.ps1`
- NSIS installer (`.exe`) and MSI package

> macOS binaries are unsigned and not notarized — right-click the app and
> choose **Open** the first time (Gatekeeper). Windows binaries are unsigned —
> SmartScreen may prompt. See the README.

### Demo

The installers also seed a throwaway sample project and a **hiveField Demo**
launcher. It runs `hivefield --demo`: a few panes open in the demo project and
a host compatibility report (shell, PTY, UTF-8, inline images, WebView, git)
is shown. Skip it with `HF_NO_DEMO=1`; run `hivefield --demo` directly any
time.
