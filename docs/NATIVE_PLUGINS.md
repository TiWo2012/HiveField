# Native plugins (declarative command plugins)

The removed Tauri app's plugin host ran JavaScript modules in the webview
(see the archived note in `docs/PLUGINS.md`). The native Vulkan app has no
webview, so it ships a
smaller, declarative plugin host in `crates/hivefield-app/src/nplugins.rs`:
plugins contribute **shell-command templates** as command-palette entries.
Plugins are data only — nothing is executed at load time.

## Where plugins live

One directory per plugin under the app config dir:

| Platform | Directory |
| --- | --- |
| Linux | `~/.config/dev.hivefield.terminal/plugins/<plugin-dir>/plugin.json` |
| macOS | `~/Library/Application Support/dev.hivefield.terminal/plugins/<plugin-dir>/plugin.json` |
| Windows | `%APPDATA%\dev.hivefield.terminal\plugins\<plugin-dir>\plugin.json` |

Plugins are discovered at startup (folder-name order, then sorted for
display), re-read by the palette action **Reload configuration files**, and
can be created, edited (multi-line JSON editor), disabled or deleted from
**Settings → Plugins** (validation errors stay in the form). Nested
directories and files without `plugin.json` are ignored.

## Manifest format

```json
{
  "id": "hello",
  "name": "Hello hiveField",
  "version": "1.0.0",
  "description": "Example native plugin",
  "enabled": true,
  "commands": [
    {
      "id": "greet",
      "title": "Greet from here",
      "description": "Prints a greeting with the pane's directory",
      "command": "echo hello from {cwd}"
    }
  ]
}
```

| Field | Required | Meaning |
| --- | --- | --- |
| `id` | no | Stable plugin id; defaults to the directory name. Must start with an ASCII letter/digit and contain only letters, digits, `.`, `_`, `-`. Duplicate plugin ids keep the first plugin found. |
| `name` | yes | Display name used in the palette entry. |
| `version` | no | Informational, defaults to `0.0.0`. |
| `description` | no | Informational. |
| `enabled` | no | `false` keeps the plugin on disk but skips it. |
| `commands` | no | Array of command objects (missing/empty means no palette entries). |
| command `id` | yes | Unique within the plugin; duplicate command ids keep the first. |
| command `title` | yes | Short title shown in the palette. |
| command `description` | no | Informational. |
| command `command` | yes | Shell command template (non-empty). |

Unknown/extra fields are ignored. Malformed JSON, a missing `name`, an
invalid `id`, a disabled plugin or an invalid individual command are skipped
with a log warning instead of failing startup. The final command list is
sorted deterministically by `(plugin id, command id)`.

## Palette entries, placeholders and execution

Each command appears in the command palette as
`Plugin: <plugin name>: <title>`, after built-in commands, snippets, agent
launchers and environment profiles. The palette filter matches every query
term against `plugin <plugin id> <plugin name> <title>` (e.g. `plugin hello`
or `hello`). Appending plugin entries last means queries like `split` still
select the built-in Split commands first.

When selected, the template is expanded and written to the **active pane's**
PTY with a trailing `\r` (unless the template already ends in `\r` or `\n`),
so the shell runs it immediately (a toast confirms, or reports that there is
no live/active pane):

- `{cwd}` — the active pane's working directory (live cwd when the platform
  exposes it, otherwise the directory the shell started in), shell-quoted
  with `files::shell_quote`. Missing cwd becomes `.`.
- `{selection}` — the active pane's selected text, shell-quoted. An absent or
  empty selection becomes the empty string.
- Placeholders are only recognised when written exactly as `{cwd}` and
  `{selection}`; they are substituted inside the template as plain text (so
  place quotes in the template yourself if needed). `{cwd}` uses the active
  pane's live current directory when readable, falling back to the directory
  the shell started in and then `.`; safe path characters are left unquoted
  while spaces/special characters are single-quoted. No other variables are
  expanded by the host.

Plugins are trusted shell commands run with your user's privileges — only
install plugins you have reviewed.

## Example

The current native layout/example lives at
[`examples/plugins/native-hello/plugin.json`](../examples/plugins/native-hello/plugin.json)
(two commands: `echo hello from {cwd}` and a selection printer). Copy the
folder into your plugins directory and open the palette.
