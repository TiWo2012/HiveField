# Archived: Switchback-to-xterm.js plan

This document records the Tauri-era plan to switch the old webview renderer
from a Ghostty canvas back to xterm.js. Both renderers and the entire
Tauri/xterm.js frontend (`src/`, `src-tauri/`) were later removed in the
native cutover (commit `125f624`). The current app is a native Rust binary
with its own Vulkan renderer, VT core, renderer and winit UI; see
[NATIVE_VULKAN.md](NATIVE_VULKAN.md) and [ARCHITECTURE.md](ARCHITECTURE.md).

None of the file paths, checks or commands in the original plan apply to the
current tree; it is retained only in Git history.
