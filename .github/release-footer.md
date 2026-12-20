## Downloads

- Linux x86_64: `hivefield-linux-x86_64.tar.gz` (`hivefield` + `hivefield.png`), used by `install.sh` and the updater
- macOS arm64: `hivefield-macos-arm64.tar.gz` (`hivefield` + MoltenVK runtime files + `hivefield.icns`), used by `install.sh` and the updater
- Windows x86_64: `hivefield-windows-x86_64.exe`, used by `install.ps1` and the updater
- `checksums.txt`: SHA-256 digests for every asset (installers and updater refuse mismatches)

No `.deb`/`.rpm`/AppImage, `.dmg`, NSIS or MSI packages are published; the
install scripts register the application launcher entries themselves.

> macOS binaries are unsigned and not notarized — right-click the app and
> choose **Open** the first time (Gatekeeper). Windows binaries are unsigned —
> SmartScreen may prompt. See the README.

### Demo

The installers also seed a throwaway sample project and a **hiveField Demo**
launcher. It runs `hivefield --demo`, which ensures the sample project has a
`README.md` and `todo.txt` and opens the normal app in that directory. Skip it
with `HF_NO_DEMO=1`; run `hivefield --demo` directly any time.
