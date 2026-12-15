<p align="center">
  <img src="assets/logo-badge.svg" width="112" alt="hiveField logo: a robotic beehive spaceship orbited by worker bees">
</p>

# hiveField Terminal

A fully native desktop terminal built in Rust, designed for coding-agent
workflows. Every session runs your real `$SHELL` in a PTY inside a tabbed,
split-pane interface. Everything on screen — chrome, text shaping, the
terminal grid, even the Vulkan draw calls — is this repository: **no webview,
no xterm.js, no browser engine**.

- **Custom Vulkan renderer** behind a backend-agnostic graphics interface
  (`hivefield-gfx`); native Vulkan on Linux/Windows, **MoltenVK** on macOS.
  Software Vulkan (lavapipe/SwiftShader) is used only with an explicit
  `--software-vulkan`.
- **Own VT core** (`hivefield-term`): scrollback, reflow on resize, alternate
  screen, truecolor, wide chars, IME, Kitty graphics + keyboard protocol,
  mouse reporting, OSC 133 prompt marks, selection, regex search.
- **Terminal workflow**: tabs, splits with draggable dividers and
  drag-tab-to-split, ten workspace slots, scrollback search, copy-on-select,
  broadcast input, command palette, snippets, special-keys bar, splash screen.
- **Coding agents**: built-in launcher for opencode, pi, Codex, Copilot,
  Claude Code, Gemini CLI, Aider, Cursor, Amp, Qwen, Goose, Crush, Cody,
  OpenHands and `$EDITOR`, custom agents, per-agent git worktree isolation,
  output-aware awareness states with desktop/ntfy notifications.
- **Sessions**: tmux-persistent sessions and Docker / SSH execution
  environments.
- **Panels**: sessions sidebar, file explorer, todo.txt, git changes with
  stage/commit/discard actions, settings overlay (themes, fonts, ligatures,
  spacing, opacity, notifications).
- **Automation**: loopback HTTP control API with an embedded web dashboard,
  a declarative plugin command host, a built-in updater, and a local
  smoke-test script.

Full architecture, feature matrix, config formats and remaining notes live in
[docs/NATIVE_VULKAN.md](docs/NATIVE_VULKAN.md).

---

## Installation

### Prebuilt binaries

Download the latest release from the [releases page](https://github.com/TiWo2012/HiveField/releases),
or use the installers (they verify the SHA-256 checksum from `checksums.txt`):

```sh
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh

# Windows (PowerShell)
irm https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.ps1 | iex
```

macOS builds ship the MoltenVK runtime (`libvulkan.dylib`, `libMoltenVK.dylib`,
`MoltenVK_icd.json`); keep them next to the `hivefield` binary.

### From source

Requirements: a Rust toolchain and a Vulkan driver (or Mesa lavapipe for
`--software-vulkan`). On Linux you also need the usual winit/fontconfig build
dependencies (`libxkbcommon-dev`, `libwayland-dev`, `libx11-dev`,
`libxcb1-dev`, `libfontconfig1-dev`).

```sh
cargo build --release -p hivefield-app
./target/release/hivefield
```

## Running

```sh
hivefield                         # hardware Vulkan
hivefield --doctor                # Vulkan device report, no window
hivefield --software-vulkan       # explicit CPU Vulkan opt-in (lavapipe/SwiftShader)
hivefield --demo                  # launch in a prepared sample project
hivefield --help                  # all flags and shortcuts
```

Themes, zoom, fonts and other settings persist under
`<config>/dev.hivefield.terminal/` (`native-settings.json`), together with
per-directory workspace layouts, snippets, agents, environments, notification
settings and plugins. The config directory is watched by the palette command
**Reload configuration files**.

Control API clients and scripts can read `hivefield --api-info` for the
loopback URL and bearer token; the web dashboard is served at that URL. See
[docs/API.md](docs/API.md), [docs/NATIVE_PLUGINS.md](docs/NATIVE_PLUGINS.md)
and [docs/NATIVE_UPDATER.md](docs/NATIVE_UPDATER.md).

## Development

```sh
cargo test --workspace            # unit + offscreen GPU tests
bun scripts/version.ts check      # version files agree
bun test scripts/                  # release asset contract
./scripts/native-smoke.sh         # windowed smoke test (xvfb, xdotool, ffmpeg)
```

The GPU tests run on whatever Vulkan device is visible; point
`VK_ICD_FILENAMES` at a CPU ICD (lavapipe or SwiftShader) on machines without
a GPU. See [docs/NATIVE_VULKAN.md](docs/NATIVE_VULKAN.md) for test coverage
details and `scripts/native-smoke.sh` for the hermetic windowed check.

The workspace lives under `crates/`:

| Crate | Role |
|---|---|
| `hivefield-gfx` | backend-agnostic rendering hardware interface + device policy |
| `hivefield-gfx-vk` | Vulkan implementation (MoltenVK-compatible) |
| `hivefield-term` | VT core: parser, grid, scrollback, input encoding, search, links |
| `hivefield-render` | 2D renderer: glyph atlas, ligatures, themes, terminal view |
| `hivefield-app` | the `hivefield` binary: windowing, UI, PTY, panels, API, updater |

## License

MIT — see [LICENSE](LICENSE).
