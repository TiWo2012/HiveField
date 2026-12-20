# Plug-ins

> **Note:** the JS/webview plugin host was removed with the Tauri frontend.
> The native app uses a declarative command-plugin format documented in
> [NATIVE_PLUGINS.md](NATIVE_PLUGINS.md); this file is kept as history.

hiveField can load small JavaScript plug-ins that add commands to the command
palette and react to app events (sessions opening/closing, workspace changes,
settings changes). Plug-ins run inside the app's webview and can drive PTYs
through the host API.

- [Where plug-ins live](#where-plug-ins-live)
- [Anatomy of a plug-in](#anatomy-of-a-plug-in)
- [The `activate(api)` API](#the-activateapi-api)
- [Events](#events)
- [Loading, reloading and failures](#loading-reloading-and-failures)
- [Example](#example)
- [Security model](#security-model)

## Where plug-ins live

The backend looks in `<app config dir>/plugins/`, one directory per plug-in:

| Platform | Directory |
| --- | --- |
| Linux | `~/.config/dev.hivefield.terminal/plugins/` |
| macOS | `~/Library/Application Support/dev.hivefield.terminal/plugins/` |
| Windows | `%APPDATA%\dev.hivefield.terminal\plugins\` |

The directory is created on first launch. `plugins_dir` returns the exact
path, and `hivefield --doctor` (or **Copy diagnostics**) shows the config
locations for your install.

A plug-in directory looks like this:

```
plugins/
└── hello/
    ├── plugin.json     # manifest
    └── index.js        # ES module entry point (default)
```

## Anatomy of a plug-in

`plugin.json` is a small JSON object:

```json
{
  "id": "hello",
  "name": "Hello hiveField",
  "version": "1.0.0",
  "description": "Example plug-in",
  "main": "index.js",
  "enabled": true
}
```

| Field | Required | Meaning |
| --- | --- | --- |
| `id` | recommended | Stable id, also the command/event namespace. Defaults to the folder name. Must start with a letter or digit and contain only letters, digits, `.`, `_` and `-`. |
| `name` | no | Display name in palette details. Defaults to `id`. |
| `version` | no | Informational; shown in logs and defaults to `0.0.0`. |
| `description` | no | Informational. |
| `main` | no | Entry module relative to the plug-in directory. Defaults to `index.js`; must be `.js` or `.mjs` and cannot escape the folder. |
| `enabled` | no | Set to `false` to keep a plug-in on disk but stop loading it. |

The entry module must export `activate(api)` and may export `deactivate()`:

```js
export function activate(api) {
  api.commands.register({
    id: "greet",
    title: "Hello: greet the active session",
    run() {
      const session = api.sessions.active();
      if (session) api.sessions.write(session.sessionId, "echo hello\r");
    },
  });
}

export function deactivate() {
  // Optional cleanup; registered commands/listeners are removed for you.
}
```

Entry modules are imported as native ES modules. `import` statements for
files *inside the plug-in directory* are not resolved by the browser — bundle
shared code into the entry module (or keep plug-ins single-file).

## The `activate(api)` API

| Member | Description |
| --- | --- |
| `api.id` / `api.name` / `api.version` | The validated manifest values. |
| `api.cwd` | The window's current project directory (live getter). |
| `api.commands.register(command)` | Add a command to the **Plugins** group of the command palette. Returns a disposer. |
| `api.events.on(event, handler)` | Subscribe to a host event. Returns an unsubscribe function. |
| `api.sessions.list()` | Snapshot of open sessions: `{ sessionId, mode, cwd?, title?, active }`. |
| `api.sessions.active()` | The session in the focused pane, or `undefined`. |
| `api.sessions.write(sessionId, data)` | Write raw bytes to a session's PTY (append `\r` to submit a line). |
| `api.sessions.open({ mode?, cwd? })` | Open a new session tab. `mode` is an agent id or `"raw"` (the default). |
| `api.notify(title, body)` | Show a native desktop notification. |
| `api.log(...args)` | `console.info` prefixed with `[plugin:<id>]`, for logs. |

The `command` object is:

```ts
{
  id: string;          // unique within this plug-in
  title: string;       // palette label
  detail?: string;     // right-aligned palette hint (defaults to "plug-in: <name>")
  icon?: string;       // leading glyph (defaults to 🔌)
  run(): void | Promise<void>;
}
```

Commands are namespaced (`<plugin id>:<command id>`), so two plug-ins can use
the same command id. Registering a duplicate id inside one plug-in throws.

## Events

| Event | Payload |
| --- | --- |
| `session:spawned` | `{ sessionId, mode, cwd?, panelId, title? }` — a PTY was spawned and attached to a pane. |
| `session:closed` | `{ sessionId, mode, cwd?, panelId, title? }` — a pane closed and its PTY was killed (parked background sessions are not "closed"). |
| `workspace:changed` | `{ cwd }` — the window switched project via **Open Directory…** or a recent project. |
| `settings:changed` | `{}` — settings were loaded or changed; read them through your own cached state if needed. |

Handlers may be async. A throwing or rejecting handler is logged and does not
affect the app or other plug-ins.

## Loading, reloading and failures

Plug-ins load once at startup, after the layout and settings are ready. To
pick up a new or edited plug-in, run **Reload plug-ins** from the command
palette (`Ctrl+Shift+P`). Reloading calls `deactivate()` on every loaded
plug-in, removes all its commands/listeners, then re-scans the directory.

Failures are isolated per plug-in: an invalid manifest, unreadable entry file,
missing `activate()`, or a throw inside `activate()` is logged and that
plug-in is skipped. Everything else keeps running. On startup the log is
written to the normal app log (`hivefield --doctor` prints the path).

## Example

[`examples/plugins/hello`](../examples/plugins/hello) is a complete example
with two palette commands (write into the active session, show a desktop
notification) and event logging. Copy the folder into your plug-ins
directory and reload from the palette.

## Security model

Plug-ins are **trusted code**, not a sandbox:

- They run as ES modules inside the app's webview, with access to the same
  DOM and Tauri IPC bridge as the app itself.
- The host only enforces file scoping for loading (`plugin_read` can only
  read modules inside that plug-in's folder), not for what a loaded plug-in
  does at runtime.
- The webview CSP allows `blob:` scripts specifically so entry modules can be
  imported from disk.

Only install plug-ins you wrote or have reviewed, just as you would with an
editor extension or a shell script. Remove the folder (or set
`"enabled": false`) to disable one.
