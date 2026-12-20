# Window transparency

hiveField Terminal creates its windows with `transparent: true` so the
**Settings → Theme → Background opacity** value can make terminals (and the
dockview area behind them) show the desktop through a blur. The default
opacity is `1` (fully opaque), so transparency is opt-in and a machine without
compositor support still gets a normal opaque window out of the box.

## How it is wired

| Layer | Location | Behaviour |
| --- | --- | --- |
| Native window | `src-tauri/tauri.conf.json` (`app.windows[].transparent`, `app.macOSPrivateApi`) + `src-tauri/src/windows.rs` (extra windows) | Every window is created transparent; macOS needs the private API feature. |
| Cargo feature | `src-tauri/Cargo.toml` (`macos-private-api`) | Compiled in on all platforms; macOS is the only one that needs it. `tauri-build` fails the build if this and `app.macOSPrivateApi` disagree. |
| Theme math | `src/terminal.ts` (`applyUiTheme`, `applyTerminalSettings`) | Converts the active theme's opaque `#rrggbb` terminal background to `rgba(...)` at the configured alpha and sets `data-transparent="true"` on `<html>`. |
| CSS | `src/styles.css` (`[data-transparent="true"]` rules) | Makes `html`/`body`, `.dv-dockview` and `.terminal-panel` transparent; the panel gets `backdrop-filter: blur(18px)` with the `-webkit-` prefix for WebKitGTK. |
| Headless checks | `src/transparency.test.ts` | Asserts the config, Cargo feature, CSS hooks, and that every built-in theme converts to valid `rgba()` at the opacity bounds. |

Sidebar, tabs, status bar, modals and the new-window drop overlay stay
**deliberately opaque**: only the terminal surface is translucent, so text
stays readable over arbitrary desktop content.

## Platform status

Verified by inspection and headless tests in this repository (Linux CI):

- **Linux** — `transparent: true` works under a compositing WM/desktop
  (Mutter, KWin, picom, sway/Wayland). X11 sessions without a compositor, or
  very old WebKitGTK builds, may render the alpha as black and ignore the
  blur; the app still functions, and setting opacity back to `1` restores an
  opaque window.
- **macOS** — requires `app.macOSPrivateApi: true` *and* the
  `macos-private-api` Cargo feature. Both are now enabled, including for
  windows opened with **File → New Window**. Note: Apple rejects App Store
  submissions that use private APIs, which is why the feature was previously
  off; the project distributes via GitHub releases.
- **Windows** — Tauri/WebView2 supports transparent windows; the native title
  bar stays opaque and rounded window corners/shadows may differ from an
  opaque window. No extra flag is required.

## Manual QA still needed

Real visual verification needs a running app on each OS/compositor. Before
calling this done, check on each platform:

1. Fresh start (opacity `1`): window looks exactly as before — no black
   corners, no smeared title bar, terminal background matches the theme.
2. Set opacity to `0.75` and `0.25`; confirm the desktop shows through the
   terminal area with a blur and that sidebar/tabs/status bar stay opaque.
3. Switch through all 11 themes at `0.75`: light themes must not look muddy
   and dark themes must stay readable.
4. **File → New Window** (and Alt-drag an agent to the new-window overlay):
   the new window must be transparent too.
5. Restart with the transparency setting persisted; the state must come back.
6. Linux: repeat on X11 without a compositor to confirm the documented
   fallback (opaque-looking terminals rather than a crash/garbage).
