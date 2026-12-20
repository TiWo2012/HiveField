# Development

> **Note:** the Tauri/bun development workflow described here no longer
> applies. See the Development section of [NATIVE_VULKAN.md](NATIVE_VULKAN.md)
> for the native Cargo workspace workflow.

Building, checking, releasing, and contributing to hiveField Terminal.

- [Requirements](#requirements)
- [Development setup](#development-setup)
- [Checks before committing](#checks-before-committing)
- [Build a release](#build-a-release)
- [Contributing](#contributing)

## Requirements

- **Rust** (stable) with Tauri v2 system dependencies
  ([see Tauri docs](https://v2.tauri.app/start/prerequisites/))
- **Bun** — used as the package manager, bundler, and test runner
- **Linux**: `build-essential`, `pkg-config`, `libwebkit2gtk-4.1-dev`,
  `libxdo-dev`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`
- **macOS**: Xcode Command Line Tools
- **Windows**: Microsoft Visual Studio C++ Build Tools, WebView2

## Development setup

```sh
# Install frontend dependencies
bun install

# One-time: install the repository Git hooks (core.hooksPath -> .githooks)
bun run setup

# Build the Rust backend
(cd src-tauri && cargo build)

# Launch in dev mode (builds once; no file watching, hot reload or dev server)
bun run tauri dev
# or directly:
bun run dev
```

Dev launches disable Tauri's file watcher and built-in static dev server
(`--no-watch --no-dev-server`), so merging branches or changing files does not
rebuild or restart the running app. Re-run the command to pick up changes.

`bun run setup` installs the checked-in `.githooks/pre-commit` hook, which runs
`bun run build`, the TypeScript typecheck, and `cargo test` when the commit
touches frontend or Rust files. Use `git commit --no-verify` (or
`HF_SKIP_PRECOMMIT=1`) to bypass it for a work-in-progress commit.

## Checks before committing

```sh
bun run build          # bundle frontend
bunx tsc --noEmit      # typecheck
bun test               # frontend tests + docs drift guards
bun run test:coverage  # same tests + project-wide coverage floors (./coverage)
bun run check          # Biome lint + format check (no writes)
(cd src-tauri && cargo test)  # Rust tests
(cd src-tauri && cargo fmt --check)                          # Rust formatting
(cd src-tauri && cargo clippy --all-targets -- -D warnings)  # Rust lints
```

`bun run format` rewrites TypeScript/CSS/JSON with Biome; `cargo fmt` does the
same for the Rust sources.

## Build a release

Tagged releases are built and published by the `Release` GitHub workflow, not
by hand. The version is single-sourced across `package.json`,
`src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json`:

```sh
bun run version:check       # fail if the version files disagree
bun run version:bump patch  # rewrite all three files (+ Cargo.lock)
```

A push to `master` publishes a build release (`v0.1.2-build.12`) and a push
to `dev` publishes a dev prerelease (`v0.1.2-dev.12`). To cut a clean release,
run **Actions → Release → Run workflow** with a `version` or
`bump` input; `dry_run` builds every artifact without publishing. See
[RELEASING.md](RELEASING.md) for the full process, tag rules, and
changelog generation.

For a local build:

```sh
bun run tauri build
```

Outputs are in `src-tauri/target/release/bundle/`.

## Contributing

1. Create a feature branch from `dev`
2. Make your changes, commit early and often
3. Run `bun run setup` once to install the pre-commit hook
4. Run `bun run build`, `bunx tsc --noEmit`, `bun test`, `bun run check`, and
   `cargo test` / `cargo fmt --check` / `cargo clippy` in `src-tauri/` before
   opening a PR
5. Open a pull request against `dev`

See [AGENTS.md](../AGENTS.md) for agent workflow conventions used in this repo.
