/**
 * Example hiveField plug-in.
 *
 * Copy this folder into the app's plug-ins directory (see docs/PLUGINS.md),
 * then run "Reload plug-ins" from the command palette (Ctrl+Shift+P).
 */

export function activate(api) {
  api.log(`activated in ${api.cwd ?? "an unknown directory"}`);

  api.commands.register({
    id: "greet",
    title: "Hello: echo a greeting",
    detail: "example plug-in",
    icon: "👋",
    run() {
      const session = api.sessions.active();
      if (!session) {
        api.log("no active session to greet");
        return;
      }
      // Raw PTY bytes: text plus carriage return, exactly like typing it.
      api.sessions.write(session.sessionId, 'echo "hello from a hiveField plug-in"\r');
    },
  });

  api.commands.register({
    id: "notify",
    title: "Hello: desktop notification",
    detail: "example plug-in",
    icon: "🔔",
    run() {
      api.notify("hiveField plug-in", "This notification came from the hello example.");
    },
  });

  api.events.on("session:spawned", ({ sessionId, mode, cwd }) => {
    api.log(`session ${sessionId} started (${mode}) in ${cwd ?? "the launch directory"}`);
  });

  api.events.on("workspace:changed", ({ cwd }) => {
    api.log(`workspace switched to ${cwd}`);
  });
}

export function deactivate() {
  // The host removes every command/listener registered through `api`.
}
