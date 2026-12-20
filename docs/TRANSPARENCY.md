# Window transparency and background opacity

hiveField's native app supports a background-opacity setting (0.4–1.0,
default 1.0) and an opt-in transparent window flag (`--transparent`). There is
no CSS, no webview and no backdrop blur: the terminal renderer draws the
terminal background with alpha and the Vulkan surface is either cleared to
opaque black or fully transparent.

## How it works

| Piece | Location | Behaviour |
|---|---|---|
| Window creation | `crates/hivefield-app/src/app.rs` (`App::init`) | `Window::with_transparent(self.options.transparent)`. Default is `false`; pass `--transparent` to request an alpha-capable window. |
| Clear colour | `render_frame` in `app.rs` | `--transparent` clears the swapchain to `[0,0,0,0]`; without the flag it clears to opaque black `[0,0,0,1]`. |
| Opacity setting | `crates/hivefield-app/src/config.rs` | `opacity` is clamped to `MIN_OPACITY = 0.4 ..= MAX_OPACITY = 1.0`; default `1.0`. Adjusted with the −/+ buttons in Settings → General or by editing `native-settings.json`. |
| Background alpha | `config::effective_bg_alpha(base_alpha, opacity)` and `render_frame` | The active theme's background alpha is multiplied by `opacity` and used as the alpha of the terminal background (`draw_theme.bg`). Chrome (tab bar, sidebar, panels, overlays, status bar) uses the opaque theme chrome colours. |

Because the clear is opaque black without `--transparent`, lowering opacity
still changes the terminal background (it blends toward black), but it cannot
reveal the desktop until the app is launched with `--transparent` on a
compositor that supports alpha windows.

## Platform status

- **Linux / X11 / Wayland** — `--transparent` requests a transparent window;
  a compositing WM (Mutter, KWin, picom, sway, etc.) is required to actually
  see the desktop through it. Without a compositor the alpha may render black
  or be ignored; the app remains usable and opacity `1` restores an opaque
  look. The windowed smoke test runs under Xvfb without a compositor, so real
  visual transparency is not verified in CI.
- **macOS** — winit/MoltenVK creates the window with the transparent flag; the
  Mac runtime path has not been visually verified in this repository's CI.
- **Windows** — winit's Win32 window supports the transparent flag; the
  Windows build is not run windowed in CI, so visual behaviour is unverified.
- **No blur** — there is no backdrop blur; only the alpha-blended terminal
  background is visible over the desktop.

## Manual QA checklist

Real visual verification needs a running app with a compositor on each OS:

1. Without `--transparent` (opacity 1): normal opaque window.
2. With `--transparent` and opacity `1`: fully opaque terminal, no black
   corners or smeared chrome.
3. With `--transparent` and opacity `0.75` / `0.4`: desktop shows through the
   terminal area; sidebar, tab bar, panels and status bar remain opaque; text
   stays readable.
4. Switch through all 10 themes at `0.75`: dark and light/high-contrast themes
   remain legible.
5. Restart and confirm the persisted opacity returns; test without a
   compositor on Linux to confirm the opaque/garbled fallback is usable.
