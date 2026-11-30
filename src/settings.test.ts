/**
 * Tests for the settings schema versioning: the document keeps its own
 * `schemaVersion` (a newer doc loaded by an older app is not downgraded),
 * and unknown fields from a newer app survive a round-trip through this
 * version (the backend stores the document verbatim, so dropping them would
 * corrupt newer settings).
 */

import { beforeEach, describe, expect, test } from "bun:test";
import {
  applyAppProfile,
  CONTRAST_RATIO_MAX,
  CONTRAST_RATIO_MIN,
  DEFAULT_SETTINGS,
  deleteAppProfile,
  FONT_SIZE_MAX,
  FONT_SIZE_MIN,
  getPersistError,
  getSettings,
  LETTER_SPACING_MAX,
  LETTER_SPACING_MIN,
  LINE_HEIGHT_MAX,
  LINE_HEIGHT_MIN,
  OPACITY_MAX,
  OPACITY_MIN,
  SETTINGS_SCHEMA_VERSION,
  saveAppProfile,
  subscribePersistError,
  updateSettings,
} from "./settings";

beforeEach(async () => {
  // Every test starts from a clean document.
  await updateSettings({ ...DEFAULT_SETTINGS });
});

describe("settings schema versioning", () => {
  test("the default document is stamped with the current schema version", () => {
    expect(DEFAULT_SETTINGS.schemaVersion).toBe(SETTINGS_SCHEMA_VERSION);
    expect(getSettings().schemaVersion).toBe(SETTINGS_SCHEMA_VERSION);
  });

  test("a normal update keeps the current version", async () => {
    await updateSettings({ fontSize: 16 });
    expect(getSettings().schemaVersion).toBe(SETTINGS_SCHEMA_VERSION);
    expect(getSettings().fontSize).toBe(16);
  });

  test("a newer document keeps its own version and unknown fields", async () => {
    await updateSettings({
      schemaVersion: 3,
      futureField: "keep me",
    } as unknown as Partial<typeof DEFAULT_SETTINGS>);
    expect(getSettings().schemaVersion).toBe(3);
    // Unknown keys written by a newer app survive the round-trip.
    expect((getSettings() as unknown as Record<string, unknown>).futureField).toBe("keep me");
  });

  test("a bogus version falls back to the current one", async () => {
    await updateSettings({
      schemaVersion: -5,
    } as unknown as Partial<typeof DEFAULT_SETTINGS>);
    expect(getSettings().schemaVersion).toBe(SETTINGS_SCHEMA_VERSION);
  });

  test("restore defaults resets the version stamp", async () => {
    await updateSettings({ ...DEFAULT_SETTINGS });
    expect(getSettings().schemaVersion).toBe(SETTINGS_SCHEMA_VERSION);
  });
});

describe("settings normalization", () => {
  test("numeric values are clamped to their bounds", async () => {
    await updateSettings({
      fontSize: 999,
      lineHeight: 99,
      letterSpacing: -99,
      minimumContrastRatio: 99,
      backgroundOpacity: 99,
    } as never);
    const s = getSettings();
    expect(s.fontSize).toBe(FONT_SIZE_MAX);
    expect(s.lineHeight).toBe(LINE_HEIGHT_MAX);
    expect(s.letterSpacing).toBe(LETTER_SPACING_MIN);
    expect(s.minimumContrastRatio).toBe(CONTRAST_RATIO_MAX);
    expect(s.backgroundOpacity).toBe(OPACITY_MAX);

    await updateSettings({
      fontSize: -5,
      lineHeight: 0.1,
      letterSpacing: 99,
      minimumContrastRatio: -1,
      backgroundOpacity: 0.01,
    } as never);
    const s2 = getSettings();
    expect(s2.fontSize).toBe(FONT_SIZE_MIN);
    expect(s2.lineHeight).toBe(LINE_HEIGHT_MIN);
    expect(s2.letterSpacing).toBe(LETTER_SPACING_MAX);
    expect(s2.minimumContrastRatio).toBe(CONTRAST_RATIO_MIN);
    expect(s2.backgroundOpacity).toBe(OPACITY_MIN);
  });

  test("wrong-typed values fall back to defaults", async () => {
    await updateSettings({
      fontSize: "huge",
      cursorBlink: "yes",
      theme: 42,
      fontFamily: "",
    } as never);
    const s = getSettings();
    expect(s.fontSize).toBe(DEFAULT_SETTINGS.fontSize);
    expect(s.cursorBlink).toBe(DEFAULT_SETTINGS.cursorBlink);
    expect(s.theme).toBe(DEFAULT_SETTINGS.theme);
    expect(s.fontFamily).toBe(DEFAULT_SETTINGS.fontFamily);
  });

  test("an unknown theme id falls back to the default theme", async () => {
    await updateSettings({ theme: "no-such-theme" } as never);
    expect(getSettings().theme).toBe(DEFAULT_SETTINGS.theme);
  });

  test("the update source accepts dev and falls back to stable", async () => {
    expect(getSettings().updateSource).toBe("stable");
    await updateSettings({ updateSource: "dev" } as never);
    expect(getSettings().updateSource).toBe("dev");
    await updateSettings({ updateSource: "nightly" } as never);
    expect(getSettings().updateSource).toBe(DEFAULT_SETTINGS.updateSource);
  });

  test("visibleAgents drops ids that are no longer in the registry", async () => {
    await updateSettings({ visibleAgents: ["stale-agent", "codex"] } as never);
    const s = getSettings();
    expect(s.visibleAgents).toContain("codex");
    expect(s.visibleAgents).not.toContain("stale-agent");
  });

  test("an explicit empty visibleAgents hides every agent", async () => {
    await updateSettings({ visibleAgents: [] } as never);
    expect(getSettings().visibleAgents).toEqual([]);
  });

  test("defaultMode keeps known modes and the empty (nothing) value", async () => {
    // Built-in agent id.
    await updateSettings({ defaultMode: "pi" } as never);
    expect(getSettings().defaultMode).toBe("pi");
    // Raw shell is a valid default.
    await updateSettings({ defaultMode: "raw" } as never);
    expect(getSettings().defaultMode).toBe("raw");
    // Empty string = don't auto-open anything.
    await updateSettings({ defaultMode: "" } as never);
    expect(getSettings().defaultMode).toBe("");
  });

  test("defaultMode drops unknown ids and wrong types", async () => {
    // A stale id whose agent was removed falls back to the first built-in.
    await updateSettings({ defaultMode: "no-such-agent" } as never);
    expect(getSettings().defaultMode).toBe(DEFAULT_SETTINGS.defaultMode);
    // A non-string value falls back too.
    await updateSettings({ defaultMode: 42 } as never);
    expect(getSettings().defaultMode).toBe(DEFAULT_SETTINGS.defaultMode);
  });

  test("defaultMode accepts a custom-agent id and drops it when removed", async () => {
    await updateSettings({
      customAgents: [{ id: "custom-1", label: "Custom", command: "echo hi" }],
      defaultMode: "custom-1",
    } as never);
    expect(getSettings().defaultMode).toBe("custom-1");
    // Removing the custom agent makes the id stale → falls back.
    await updateSettings({ customAgents: [] } as never);
    expect(getSettings().defaultMode).toBe(DEFAULT_SETTINGS.defaultMode);
  });

  test("invalid custom agents are dropped, valid ones are kept", async () => {
    await updateSettings({
      customAgents: [
        { id: "ok", label: "OK", command: "echo hi" },
        { id: "", label: "No id", command: "echo hi" },
        { id: "nolabel", label: "  ", command: "echo hi" },
        { id: "nocmd", label: "No cmd", command: "  " },
        // Collides with a built-in agent id → dropped.
        { id: "codex", label: "Collides", command: "echo hi" },
        { id: "dup", label: "Dup A", command: "echo a" },
        { id: "dup", label: "Dup B", command: "echo b" },
      ] as never,
    });
    const customs = getSettings().customAgents;
    expect(customs.map((a) => a.id)).toEqual(["ok", "dup"]);
    expect(customs[0].icon).toBe("✦");
  });

  test("custom agents show up in visibleAgents fallback", async () => {
    await updateSettings({
      customAgents: [{ id: "custom-1", label: "Custom", command: "echo hi" }],
    } as never);
    // Missing visibleAgents key (older doc) → all built-ins + customs.
    const { visibleAgents, ...legacy } = getSettings();
    await updateSettings({ ...legacy, visibleAgents: undefined } as never);
    expect(getSettings().visibleAgents).toContain("custom-1");
  });

  test("accessibility toggles default off, persist, and reject wrong types", async () => {
    expect(DEFAULT_SETTINGS.reduceMotion).toBe(false);
    expect(DEFAULT_SETTINGS.alwaysShowFocus).toBe(false);
    expect(DEFAULT_SETTINGS.reduceTransparency).toBe(false);

    await updateSettings({
      reduceMotion: true,
      alwaysShowFocus: true,
      reduceTransparency: true,
    });
    expect(getSettings().reduceMotion).toBe(true);
    expect(getSettings().alwaysShowFocus).toBe(true);
    expect(getSettings().reduceTransparency).toBe(true);

    await updateSettings({
      reduceMotion: "yes",
      alwaysShowFocus: 1,
      reduceTransparency: null,
    } as never);
    expect(getSettings().reduceMotion).toBe(DEFAULT_SETTINGS.reduceMotion);
    expect(getSettings().alwaysShowFocus).toBe(DEFAULT_SETTINGS.alwaysShowFocus);
    expect(getSettings().reduceTransparency).toBe(DEFAULT_SETTINGS.reduceTransparency);
  });

  test("invalid keybind values fall back to their defaults", async () => {
    await updateSettings({
      keybinds: { newTab: 42, copy: "" } as never,
    });
    const kb = getSettings().keybinds;
    // A non-string value is not a binding → the default stays.
    expect(kb.newTab).toBe(DEFAULT_SETTINGS.keybinds.newTab);
    // Empty string is a valid "unbound" value.
    expect(kb.copy).toBe("");
  });

  test("promptSnippets keeps valid entries and drops non-objects", async () => {
    await updateSettings({
      promptSnippets: [
        { name: "A", content: "a" },
        null,
        "string",
        { name: "B" },
        { content: "c" },
      ] as never,
    });
    expect(getSettings().promptSnippets).toEqual([
      { name: "A", content: "a" },
      { name: "B", content: "" },
      { name: "", content: "c" },
    ]);
  });
});

describe("agent and application profiles", () => {
  test("agentProfiles keeps known agents only and drops empty entries", async () => {
    await updateSettings({
      agentProfiles: {
        opencode: { command: "opencode --model gpt-5" },
        "not-an-agent": { command: "x" },
        codex: {},
      } as never,
    });
    expect(getSettings().agentProfiles).toEqual({
      opencode: { command: "opencode --model gpt-5" },
    });
  });

  test("a profile's worktree override applies to spawning", async () => {
    await updateSettings({
      agentProfiles: { opencode: { worktree: false, startupPrompt: "  review  " } },
    });
    expect(getSettings().agentProfiles.opencode).toEqual({
      worktree: false,
      startupPrompt: "review",
    });
  });

  test("save, apply and delete an app profile", async () => {
    await updateSettings({ fontSize: 19, theme: "github-light" });
    const saved = await saveAppProfile("review");
    expect(saved).toBeDefined();
    expect(getSettings().appProfiles.map((p) => p.name)).toEqual(["review"]);
    expect(getSettings().activeProfile).toBe(saved!.id);

    await updateSettings({ fontSize: 11 });
    await applyAppProfile(saved!.id);
    expect(getSettings().fontSize).toBe(19);

    await deleteAppProfile(saved!.id);
    expect(getSettings().appProfiles).toEqual([]);
    expect(getSettings().activeProfile).toBe("");
  });

  test("saving the same name updates the bundle in place", async () => {
    await updateSettings({ fontSize: 15 });
    const first = await saveAppProfile("docs");
    await updateSettings({ fontSize: 17 });
    const second = await saveAppProfile("docs");
    expect(second!.id).toBe(first!.id);
    expect(getSettings().appProfiles).toHaveLength(1);
    expect(getSettings().appProfiles[0].settings.fontSize).toBe(17);
  });

  test("app profiles cannot nest profiles or rewrite metadata", async () => {
    await updateSettings({
      appProfiles: [
        {
          id: "p",
          name: "P",
          settings: {
            fontSize: 20,
            schemaVersion: 99,
            appProfiles: [{ id: "nested" }],
            activeProfile: "nested",
          },
        },
      ] as never,
    });
    const stored = getSettings().appProfiles[0];
    expect(stored.settings.fontSize).toBe(20);
    expect((stored.settings as Record<string, unknown>).schemaVersion).toBeUndefined();
    expect((stored.settings as Record<string, unknown>).appProfiles).toBeUndefined();
    expect((stored.settings as Record<string, unknown>).activeProfile).toBeUndefined();
  });
});

describe("settings persistence fallback", () => {
  test("a failed backend write surfaces via getPersistError", async () => {
    // In the test environment the backend IPC is unavailable, so every
    // updateSettings hits the fallback path (exactly what happens in a
    // real webview without the Tauri runtime).
    const errors: (string | undefined)[] = [];
    const unsub = subscribePersistError((err) => errors.push(err));
    await updateSettings({ fontSize: 15 });
    unsub();
    expect(errors.length).toBeGreaterThan(0);
    expect(getPersistError()).toBeDefined();
  });
});
