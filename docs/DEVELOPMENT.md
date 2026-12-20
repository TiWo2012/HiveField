# Development

Building, testing and contributing to the native hiveField Terminal app.
Release cutting is covered in [RELEASING.md](RELEASING.md); architecture details
are in [ARCHITECTURE.md](ARCHITECTURE.md) and [NATIVE_VULKAN.md](NATIVE_VULKAN.md).

## Requirements

- **Rust** (stable) with Cargo, workspace resolver 2.
- **A Vulkan runtime/driver** on Linux/Windows, or MoltenVK on macOS. For CPU
  testing, install Mesa lavapipe or SwiftShader and pass `--software-vulkan`
  (software rendering is never enabled implicitly).
- **Linux build dependencies** (matching CI's `ubuntu-24.04` job):
  `build-essential pkg-config libxkbcommon-dev libwayland-dev libx11-dev
  libxcb1-dev libxkbcommon-x11-dev libfontconfig1-dev`.
- **Windowed smoke test** extras: `xvfb-run`, `xdotool`, `ffmpeg` (optional;
  the script skips if missing).
- **Bun** only for `scripts/version.ts` and `scripts/install-assets.test.ts`.
- **Git** for worktree features and git-panel tests (tests skip cleanly when
  unavailable).

## Build and run

```sh
cargo build --workspace                 # all crates (debug)
cargo build --release -p hivefield-app  # release binary: target/release/hivefield
cargo run -p hivefield-app              # run debug app
cargo run -p hivefield-app -- --doctor  # Vulkan device report, no window
```

`package.json` shortcuts wrap the same commands: `bun run build` (release
binary), `bun run dev` (`cargo run -p hivefield-app`), `bun run test`
(`cargo test --workspace`), `bun run lint` (`cargo fmt --all -- --check` +
`cargo clippy --workspace --all-targets -- -D warnings`), `bun run format`
(`cargo fmt --all`), and `bun run smoke`.

## Checks before committing

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace
cargo test --workspace
bun scripts/version.ts check          # when touching version files
bun test scripts/                      # release asset naming contract
./scripts/native-smoke.sh             # optional windowed smoke test
```

`bun run version:check` is equivalent to `bun scripts/version.ts check`;
`bun run lint` runs fmt check + clippy. The workspace currently has no separate
TypeScript/frontend build or lint step (the Tauri frontend was removed).

## Environment variables

| Variable | Purpose |
|---|---|
| `VK_ICD_FILENAMES` / `VK_DRIVER_FILES` | Select the Vulkan ICD, e.g. a CPU ICD for GPU tests |
| `HF_VK_TEST_CPU_ICD` | CPU ICD path for the `software_gate` integration test (skipped when unset/unavailable) |
| `HF_CPU_ICD` | CPU ICD path for `scripts/native-smoke.sh`; also makes the smoke script assert that CPU devices are refused without `--software-vulkan` |
| `HF_VK_VALIDATION=1` | Honored by default `VkOptions` (tests); the app itself enables validation with `--validation` |
| `HIVEFIELD_LOG=1` | Mirror log lines to stderr in release builds (debug builds always do) |
| `HIVEFIELD_NO_UPDATE_CHECK=1` | Skip the silent startup update check in release builds |
| `HF_SMOKE_OUT` | Directory where `native-smoke.sh` keeps screenshots/logs (default temporary dir) |

## Test suites

`cargo test --workspace` runs unit tests in every crate plus:

- `crates/hivefield-term/tests/vt.rs` — VT behavior through real escape
  sequences and reflow.
- `crates/hivefield-render/tests/render.rs` — mock-backend draw-list assertions
  and real Vulkan offscreen pixel tests.
- `crates/hivefield-gfx-vk/tests/offscreen.rs` — RHI clear/draw/readback on the
  visible Vulkan device.
- `crates/hivefield-gfx-vk/tests/software_gate.rs` — CPU device refusal/allowed
  in its own process.

On machines with only a CPU Vulkan device, point `VK_ICD_FILENAMES` and
`VK_DRIVER_FILES` at its ICD JSON and set `HF_VK_TEST_CPU_ICD` too. The current
suite has roughly 320+ tests.

`scripts/native-smoke.sh` builds the debug `hivefield` binary and runs it under
Xvfb with an isolated config/data/cache directory, driving the UI with
`xdotool` and checking screenshots changed and persisted files/logs (workspace
restore, theme, settings, todo toggle, log file, open directory). It uses the
machine's Vulkan device unless `HF_CPU_ICD` is set, in which case it passes
`--software-vulkan` and verifies that `--doctor` refuses the CPU device without
the flag.

## Continuous integration

`.github/workflows/test.yml` runs:

1. **checks** (Ubuntu): `bun scripts/version.ts check` and
   `bun test scripts/install-assets.test.ts`.
2. **native-linux** (Ubuntu 24.04): installs lavapipe, X11/Wayland build deps,
   Xvfb/xdotool/ffmpeg, runs `cargo test --workspace` with the CPU ICD and
   `./scripts/native-smoke.sh`.
3. **native-macos** (macOS 15 arm64): installs MoltenVK, builds release, runs
   `cargo test --workspace` with MoltenVK's ICD.
4. **native-windows** (windows-latest): builds release and compiles tests
   (`cargo test --workspace --no-run`); tests are not executed on Windows in CI.

## Release build

```sh
cargo build --release -p hivefield-app
```

Local builds report the plain `CARGO_PKG_VERSION`; there is no embedded build
number. Tagged releases are built and published by
`.github/workflows/release.yml` (see [RELEASING.md](RELEASING.md)). Version
files are `package.json`, root `Cargo.toml` (`[workspace.package].version`) and
the five workspace entries in `Cargo.lock`; use
`bun scripts/version.ts show|check|bump|verify-tag` (or the `version:*` scripts
in `package.json`) rather than hand-editing.

## Contributing

1. Branch from `dev`.
2. Keep the Cargo workspace format/clippy/build/test checks green (and the
   version/asset checks when touching those files).
3. Update the relevant docs under `docs/` and `README.md` with behavior changes.
4. Open a pull request against `dev`.

See [AGENTS.md](../AGENTS.md) for repository workflow rules.
