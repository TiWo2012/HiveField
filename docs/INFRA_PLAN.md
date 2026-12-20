# Archived: Infrastructure plan (Tauri-era)

This was an audit/backlog for the removed Tauri application. The paths
(`src-tauri/`, `src/`, `bunfig.toml`, `scripts/setup.ts`,
`scripts/coverage-gate.ts`) no longer exist; the doc is kept as history only.
Current development and release workflows are documented in
[DEVELOPMENT.md](DEVELOPMENT.md) and [RELEASING.md](RELEASING.md).

For accuracy, the current repository state differs from the old plan's
"all done" notes:

- Logging writes append-only to `<config>/dev.hivefield.terminal/logs/hivefield.log`
  at Info level (no rotation, no panic hook, `HIVEFIELD_LOG=1` only mirrors to
  stderr).
- `hivefield --doctor` prints Vulkan device diagnostics; the palette
  **Copy diagnostics** copies a broader `key: value` blob (no log file path).
- `.github/workflows/test.yml` runs version and install-asset contract checks
  plus Linux (lavapipe tests + windowed smoke), macOS (MoltenVK build/tests)
  and Windows (build + test compile) jobs — not coverage or frontend lint gates.
- `.github/workflows/release.yml` builds Linux x86_64, macOS arm64 and Windows
  x86_64 artifacts on tag pushes and `workflow_dispatch`, verifies checksums
  against `checksums.txt` in installers/updater, and generates notes with
  git-cliff.
- Version single-sourcing lives in `scripts/version.ts` (`package.json`,
  root `Cargo.toml` `[workspace.package]`, `Cargo.lock` workspace crates).
- The optional pre-commit hook (`.githooks/pre-commit`) is updated for the
  native Cargo workspace (cargo tests plus optional version/asset checks when
  bun is installed).
- Frontend CSP/IPC path scoping items no longer apply (no webview); the native
  control API has its own loopback Host guard and bearer token.
