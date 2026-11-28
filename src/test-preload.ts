/**
 * Bun test preload: install a minimal Tauri IPC stand-in.
 *
 * `@tauri-apps/api`'s `invoke()` dereferences `window.__TAURI_INTERNALS__`
 * directly, so any test that exercises code which talks to the backend throws
 * `ReferenceError: window is not defined` in Bun's DOM-less environment. That
 * turns an expected "backend unavailable" path into noisy stack traces.
 *
 * This preload gives every test a `window` with an `__TAURI_INTERNALS__`
 * object whose `invoke` rejects with a clear reason — matching the real
 * behaviour when the app runs outside a Tauri webview. Tests that install
 * their own mock (`@tauri-apps/api/mocks`, or replacing `globalThis.window`)
 * still win: we only fill in what is missing.
 *
 * Wired up via the `[test] preload` list in bunfig.toml.
 */

type TestWindow = {
  __TAURI_INTERNALS__?: {
    invoke?: (cmd: string, args?: Record<string, unknown>, options?: unknown) => Promise<unknown>;
    transformCallback?: (callback?: unknown, once?: boolean) => number;
    unregisterCallback?: (id: number) => void;
    convertFileSrc?: (path: string, protocol?: string) => string;
    [key: string]: unknown;
  };
  [key: string]: unknown;
};

const globalScope = globalThis as unknown as {
  window?: TestWindow;
  document?: unknown;
};

/** The stand-in `window`; existing globals (real or test-provided) win. */
if (globalScope.window === undefined) {
  globalScope.window = {};
}
const testWindow: TestWindow = globalScope.window;

const internals = testWindow.__TAURI_INTERNALS__ ?? {};
testWindow.__TAURI_INTERNALS__ = internals;

// Reject instead of resolve: tests rely on the no-backend path (settings
// persistence falls back, broadcast swallows the failed write). Resolving
// would silently make the backend look available. Reject with a plain string
// so Bun does not print a code frame and stack for this *expected* failure —
// callers only stringify the rejection.
internals.invoke ??= (cmd) => Promise.reject(`Tauri IPC unavailable in tests (invoke("${cmd}"))`);

// @tauri-apps/api/event and a few other modules reach for these even when a
// test only imports the module; harmless no-ops keep those imports quiet.
internals.transformCallback ??= () => 0;
internals.unregisterCallback ??= () => {};
internals.convertFileSrc ??= (path) => path;
