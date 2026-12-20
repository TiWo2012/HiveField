# Archived: JavaScript plug-ins (Tauri-era)

This document described the JavaScript/webview plugin host of the removed
Tauri + xterm.js application (`src/plugins.ts`, `src/plugin-api.ts`,
`src-tauri/src/plugins.rs`, and the old JS example under
`examples/plugins/hello/`). That host no longer exists in the current tree:
the native app has no webview and does not execute JavaScript plug-ins.

The current native plugin system is documented in
[NATIVE_PLUGINS.md](NATIVE_PLUGINS.md): declarative `plugin.json` manifests
under `<config>/dev.hivefield.terminal/plugins/<dir>/` contribute shell-command
templates to the command palette, with `{cwd}` and `{selection}` placeholders
and no code execution at load time. A working example lives in
[`examples/plugins/native-hello/plugin.json`](../examples/plugins/native-hello/plugin.json).

The old JavaScript example directory was removed so it cannot be mistaken for
a supported plug-in. Historical details remain in Git history.
