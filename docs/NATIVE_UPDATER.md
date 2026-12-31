# Native updater

`crates/hivefield-app/src/updater.rs` is the native updater (ported from the
removed Tauri updater without any Tauri dependency). It talks to
the GitHub releases feed for `TiWo2012/HiveField`, follows the asset naming
contract in the repo-root `install-assets.json` (embedded at compile time),
verifies downloads against the release's `checksums.txt` (SHA-256), and
unpacks `.tar.gz` archives (or bare binaries / Windows `.exe`) into a staging
directory. The running binary is **never** replaced automatically.

## Release conventions

- Repository: `TiWo2012/HiveField`; API: `https://api.github.com` (public,
  unauthenticated, 30 releases requested).
- Version comparison uses semver against `CARGO_PKG_VERSION` (`0.2.0`),
  tolerating a leading `v`; prereleases sort before their release and build
  metadata is ignored. Non-semver tags fall back to numeric component
  comparison.
- Asset preference per platform (`install-assets.json`):
  1. `hivefield-<os>-<arch>.tar.gz` (Unix) / `hivefield-windows-<arch>.exe`
  2. bare `hivefield-<os>-<arch>`
  3. plain `hivefield`
  Checksums, other platforms/arches and unrelated files are ignored.
- Every release is expected to ship `checksums.txt` in `sha256sum` format
  (`<sha256>  <filename>`, optional `*` binary marker). A missing manifest,
  missing entry or digest mismatch is fatal — an unverified binary is never
  staged.
- Archives are extracted with a strict safe-path check: absolute paths, `..`
  traversal, symlinks/hard links and device entries are rejected before
  anything is written to the staging directory.

## CLI

```sh
hivefield --check-updates      # report; exit 0 up to date, 10 update available, 2 error
hivefield --check-updates --prerelease
hivefield --download-update    # check, download, verify, stage (exit 0 up to date/staged, 2 error)
hivefield --apply-update <staged-binary> <target-binary>
```

- `--check-updates` prints the current version, and on a newer release the
  new version, selected asset, a few lines of release notes, and next steps.
- `--download-update` stages the verified binary under
  `<config>/dev.hivefield.terminal/updates/<version>/staged/` (verified
  downloads are kept under `.../downloads/`) and prints the staged path plus
  the `--apply-update` command. It does not touch the installed binary.
  `.tar.gz` archives are extracted with path-traversal/symlink/device
  rejection; `.zip` assets are rejected with an error as unsupported.
- `--apply-update` copies `<staged>` to a sibling temporary file of `<target>`
  and renames it over `<target>` (atomic on the same filesystem), marking it
  executable on Unix. Run it explicitly — the app never does this behind your
  back and does not choose an install location for you.

## Settings page, palette command and startup check

- **Settings → Updates** shows the running version, the latest release with
  its release notes, and two actions: **Check for updates** and **Download &
  install**. Checking runs on a worker thread and updates the page status
  (checking / up to date / update available / error). Download & install
  downloads, verifies and stages the selected asset, then applies the staged
  binary over the running executable (`std::env::current_exe()`) via
  `apply_update`; the page reports progress in its status line and asks for a
  restart after success. If applying fails, the verified staged binary is kept
  so **Install update** can retry without downloading again. The UI thread
  never blocks, and no update is downloaded or applied unless the user clicks
  the button.
- Palette entry **Check for updates** (under `Ctrl+Shift+P`) runs the same
  stable check on a worker thread and reports via a toast:
  `Up to date (v0.2.0)`, `Update v0.3.0 available — open Settings → Updates`,
  or `Update check failed: …`. It checks stable releases only
  (`allow_prerelease = false`). The UI thread never blocks.
- Release builds (`!cfg!(debug_assertions)`) also run one silent background
  stable check at startup; failures are logged only. Debug builds and
  `HIVEFIELD_NO_UPDATE_CHECK=1` skip it. Newer releases found by either check
  are shown as a toast and appear on the Updates page.
- The CLI (`--download-update` with optional `--prerelease`, then
  `--apply-update <staged> <target>`) remains available for scripted installs
  and explicit target paths. There is still no stable/dev update-source
  selector in the app.

## Tests

No test calls live GitHub. Version/asset/checksum/extraction logic is unit
tested, and `check_for_update_with` / `download_and_stage` are exercised
against an in-process `std::net::TcpListener` HTTP fixture: release JSON,
prerelease policy, checksum mismatch, missing entries, HTTP errors, malformed
JSON, bare-binary staging and malicious archive rejection.
