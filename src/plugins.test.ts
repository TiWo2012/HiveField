import { beforeEach, describe, expect, test } from "bun:test";

import {
  emitPluginEvent,
  loadPlugins,
  normalizeManifest,
  type PluginDescriptor,
  type PluginHostHooks,
  type PluginLoadError,
  type PluginModule,
  pluginPaletteItems,
  unloadAllPlugins,
} from "./plugins";

function hooks(overrides: Partial<PluginHostHooks> = {}): PluginHostHooks {
  return {
    listSessions: () => [
      { sessionId: 7, mode: "raw", cwd: "/project", title: "shell", active: true },
    ],
    activeSession: () => ({ sessionId: 7, mode: "raw", cwd: "/project", active: true }),
    writeSession: () => {},
    openSession: () => {},
    notify: () => {},
    getCwd: () => "/project",
    ...overrides,
  };
}

function descriptor(name: string, manifest: unknown): PluginDescriptor {
  return { dir: `/plugins/${name}`, name, manifest };
}

/** Build a loader whose read/import steps are backed by an in-memory map. */
function loader(sources: Record<string, string>, modules: Record<string, PluginModule>) {
  return {
    listPlugins: async () => [] as PluginDescriptor[],
    readPluginFile: async (dir: string, file: string) => {
      const key = `${dir}/${file}`;
      const source = sources[key];
      if (source === undefined) throw new Error(`missing ${key}`);
      return source;
    },
    importModule: async (source: string) => {
      const module = modules[source];
      if (!module) throw new Error("bad module");
      return module;
    },
  };
}

beforeEach(async () => {
  await unloadAllPlugins();
});

describe("normalizeManifest", () => {
  test("fills defaults from the folder name and entry module", () => {
    expect(normalizeManifest({}, "hello")).toEqual({
      id: "hello",
      name: "hello",
      version: "0.0.0",
      description: undefined,
      main: "index.js",
      enabled: true,
    });
  });

  test("respects explicit fields and disabled plug-ins", () => {
    const manifest = normalizeManifest(
      {
        id: "com.example.hello",
        name: "Hello",
        version: "1.2.3",
        description: "greets",
        main: "main.mjs",
        enabled: false,
      },
      "folder",
    );
    expect(manifest.id).toBe("com.example.hello");
    expect(manifest.name).toBe("Hello");
    expect(manifest.main).toBe("main.mjs");
    expect(manifest.enabled).toBe(false);
  });

  test("rejects non-objects and unsafe ids", () => {
    expect(() => normalizeManifest(null, "x")).toThrow("must be a JSON object");
    expect(() => normalizeManifest([], "x")).toThrow("must be a JSON object");
    expect(() => normalizeManifest({ id: "../escape" }, "x")).toThrow("invalid plug-in id");
    expect(() => normalizeManifest({ id: "" }, "x")).not.toThrow();
  });
});

describe("loadPlugins", () => {
  test("activates a plug-in, registers commands and receives events", async () => {
    const seen: unknown[] = [];
    const module: PluginModule = {
      activate(api) {
        expect(api.id).toBe("hello");
        expect(api.cwd).toBe("/project");
        expect(api.sessions.active()?.sessionId).toBe(7);
        api.commands.register({
          id: "greet",
          title: "Say hello",
          run: () => {},
        });
        api.events.on("session:spawned", (payload) => {
          seen.push(payload);
        });
      },
    };
    const deps = loader({ "/plugins/hello/index.js": "hello-source" }, { "hello-source": module });
    deps.listPlugins = async () => [
      descriptor("hello", { id: "hello", name: "Hello", version: "1.0.0" }),
    ];

    const report = await loadPlugins({ ...deps, hooks: hooks() });

    expect(report.errors).toEqual([]);
    expect(report.loaded.map((p) => p.id)).toEqual(["hello"]);
    expect(pluginPaletteItems()).toEqual([
      {
        id: "plugin:hello:greet",
        label: "Say hello",
        detail: "plug-in: Hello",
        icon: "🔌",
        group: "Plugins",
        run: expect.any(Function),
      },
    ]);

    emitPluginEvent("session:spawned", {
      sessionId: 7,
      mode: "raw",
      panelId: "panel-1",
    });
    expect(seen).toHaveLength(1);
  });

  test("skips disabled plug-ins", async () => {
    const deps = loader({}, {});
    deps.listPlugins = async () => [descriptor("off", { id: "off", enabled: false })];
    const report = await loadPlugins({ ...deps, hooks: hooks() });
    expect(report).toEqual({ loaded: [], errors: [] });
  });

  test("reports bad manifests, import failures and missing activate()", async () => {
    const errors: PluginLoadError[] = [];
    const deps = loader(
      { "/plugins/ok/index.js": "bad-source" },
      { "bad-source": {} as PluginModule },
    );
    deps.listPlugins = async () => [
      { dir: "/plugins/broken", name: "broken", manifest: undefined, error: "invalid JSON" },
      descriptor("badid", { id: "!" }),
      descriptor("missing", { id: "missing" }),
      descriptor("ok", { id: "ok" }),
    ];
    const report = await loadPlugins({
      ...deps,
      hooks: hooks(),
      onError: (error) => errors.push(error),
    });

    expect(report.loaded).toEqual([]);
    expect(errors.map((e) => e.id)).toEqual([undefined, "!", "missing", "ok"]);
    expect(errors[0].message).toBe("invalid JSON");
    expect(errors[1].message).toContain("invalid manifest");
    expect(errors[2].message).toContain("missing /plugins/missing/index.js");
    expect(errors[3].message).toContain("activate(api)");
  });

  test("does not activate two plug-ins with the same id", async () => {
    const deps = loader(
      { "/plugins/a/index.js": "a", "/plugins/b/index.js": "b" },
      {
        a: { activate: () => {} },
        b: { activate: () => {} },
      },
    );
    deps.listPlugins = async () => [
      descriptor("a", { id: "same" }),
      descriptor("b", { id: "same" }),
    ];
    const errors: PluginLoadError[] = [];
    const report = await loadPlugins({
      ...deps,
      hooks: hooks(),
      onError: (error) => errors.push(error),
    });
    expect(report.loaded.map((p) => p.dir)).toEqual(["/plugins/a"]);
    expect(errors[0].message).toContain("duplicate plug-in id");
  });

  test("rolls back a failed activation's contributions", async () => {
    const deps = loader(
      { "/plugins/broken/index.js": "broken" },
      {
        broken: {
          activate(api) {
            api.commands.register({ id: "cmd", title: "Doomed", run: () => {} });
            api.events.on("settings:changed", () => {});
            throw new Error("boom");
          },
        },
      },
    );
    deps.listPlugins = async () => [descriptor("broken", { id: "broken" })];
    const errors: PluginLoadError[] = [];
    const report = await loadPlugins({
      ...deps,
      hooks: hooks(),
      onError: (error) => errors.push(error),
    });

    expect(report.loaded).toEqual([]);
    expect(errors[0].message).toContain("activate() failed: boom");
    expect(pluginPaletteItems()).toEqual([]);
    // The rolled-back listener must not fire either.
    emitPluginEvent("settings:changed", {});
  });

  test("unload calls deactivate and removes commands/listeners", async () => {
    let deactivated = 0;
    let fired = 0;
    const deps = loader(
      { "/plugins/hello/index.js": "hello" },
      {
        hello: {
          activate(api) {
            api.commands.register({ id: "cmd", title: "Cmd", run: () => {} });
            api.events.on("session:closed", () => {
              fired++;
            });
          },
          deactivate() {
            deactivated++;
          },
        },
      },
    );
    deps.listPlugins = async () => [descriptor("hello", { id: "hello" })];
    await loadPlugins({ ...deps, hooks: hooks() });
    expect(pluginPaletteItems()).toHaveLength(1);

    await unloadAllPlugins();

    expect(deactivated).toBe(1);
    expect(pluginPaletteItems()).toEqual([]);
    emitPluginEvent("session:closed", {
      sessionId: 1,
      mode: "raw",
      panelId: "p",
    });
    expect(fired).toBe(0);
  });

  test("one throwing event handler does not stop the others", async () => {
    const seen: number[] = [];
    const deps = loader(
      { "/plugins/a/index.js": "a", "/plugins/b/index.js": "b" },
      {
        a: {
          activate(api) {
            api.events.on("session:spawned", () => {
              throw new Error("bad handler");
            });
          },
        },
        b: {
          activate(api) {
            api.events.on("session:spawned", () => {
              seen.push(1);
            });
          },
        },
      },
    );
    deps.listPlugins = async () => [descriptor("a", { id: "a" }), descriptor("b", { id: "b" })];
    await loadPlugins({ ...deps, hooks: hooks() });

    emitPluginEvent("session:spawned", { sessionId: 1, mode: "raw", panelId: "p" });
    expect(seen).toEqual([1]);
  });

  test("returns an error report when discovery itself fails", async () => {
    const errors: PluginLoadError[] = [];
    const report = await loadPlugins({
      listPlugins: async () => {
        throw new Error("ipc down");
      },
      readPluginFile: async () => "",
      hooks: hooks(),
      onError: (error) => errors.push(error),
    });
    expect(report.loaded).toEqual([]);
    expect(errors[0].message).toContain("failed to list plug-ins: ipc down");
  });
});
