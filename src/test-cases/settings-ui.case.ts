/**
 * Tests for the settings modal (settings-ui.ts): tab navigation, live
 * settings controls, the snippets/custom-agent editors, keybind recording,
 * and the updates tab wired to the updater client.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";
import { Window as HappyWindow } from "happy-dom";

const win = new HappyWindow({ url: "http://localhost/" }) as unknown as Window;
const g = globalThis as Record<string, unknown>;
for (const key of [
  "window",
  "document",
  "navigator",
  "localStorage",
  "HTMLElement",
  "HTMLInputElement",
  "HTMLButtonElement",
  "HTMLTextAreaElement",
  "Node",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "CustomEvent",
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

const invoked: Array<{ cmd: string; args: unknown }> = [];
let failingCommand: string | undefined;
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invoked.push({ cmd, args });
    if (cmd === failingCommand) throw new Error(`${cmd} failed`);
    if (cmd === "list_system_fonts") return ["Maple Mono", "JetBrains Mono"];
    return undefined;
  },
}));
mock.module("@tauri-apps/api/event", () => ({
  listen: async () => () => {},
}));

const baseUpdateInfo = {
  source: "stable",
  currentVersion: "1.0.0",
  latestVersion: "1.2.0",
  publishedAt: "",
  changelog: "New things",
  htmlUrl: "",
  assetName: "app.tar.gz",
  assetUrl: "",
  assetSize: 100,
  installDir: "/opt/hivefield",
  updateAvailable: true,
};
let updateInfo = { ...baseUpdateInfo };
mock.module("../updater", () => ({
  checkForUpdates: async () => updateInfo,
  installUpdate: async () => {
    // Simulate the backend landing the new version: the follow-up check
    // reports the running app as current.
    updateInfo = { ...updateInfo, currentVersion: "1.2.0", updateAvailable: false };
    return { version: "1.2.0", path: "/opt/hivefield" };
  },
  onUpdateProgress: async () => () => {},
  onUpdateDone: async () => () => {},
}));

const settingsUi = await import("../settings-ui");
const settings = await import("../settings");

const overlay = (): HTMLElement | null => document.querySelector(".settings-backdrop");
const rows = (): HTMLElement[] => Array.from(document.querySelectorAll(".settings-row"));

function rowByLabel(label: string): HTMLElement {
  const row = rows().find((r) => r.querySelector(".settings-label")?.textContent?.trim() === label);
  if (!row) throw new Error(`no settings row labelled ${label}`);
  return row;
}

function tab(id: string): HTMLButtonElement {
  return document.querySelector<HTMLButtonElement>(`.settings-tab[data-tab="${id}"]`)!;
}

function press(key: string, init: Record<string, unknown> = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key,
    bubbles: true,
    cancelable: true,
    ...init,
  });
  document.dispatchEvent(event);
  return event as unknown as KeyboardEvent;
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(async () => {
  await settings.updateSettings({ ...settings.DEFAULT_SETTINGS });
  updateInfo = { ...baseUpdateInfo };
  failingCommand = undefined;
  // The overlay is built once and detached while closed; keep it mounted so
  // per-test transient UI state (the keybind filter) can be reset.
  settingsUi.openSettings();
  const search = document.querySelector<HTMLInputElement>(".settings-keybind-search");
  if (search?.value) {
    search.value = "";
    search.dispatchEvent(new Event("input", { bubbles: true }));
  }
});

describe("modal lifecycle", () => {
  test("openSettings builds the modal with all four tabs", () => {
    settingsUi.openSettings();
    expect(overlay()).not.toBeNull();
    expect(document.querySelector(".settings-title")?.textContent).toBe("Settings");
    expect(
      Array.from(document.querySelectorAll(".settings-tab")).map((t) => t.textContent),
    ).toEqual(["General", "Updates", "Snippets", "Keybinds"]);
    expect(tab("general").classList.contains("active")).toBe(true);
    expect(document.querySelector(".settings-tab-panel.active")).not.toBeNull();
  });

  test("closeSettings removes the overlay and toggle reopens it", () => {
    settingsUi.openSettings();
    settingsUi.closeSettings();
    expect(overlay()).toBeNull();
    settingsUi.toggleSettings();
    expect(overlay()).not.toBeNull();
    settingsUi.toggleSettings();
    expect(overlay()).toBeNull();
  });

  test("openSettings(tab) activates that tab and focuses the keybind search", () => {
    settingsUi.openSettings("keybinds");
    expect(tab("keybinds").classList.contains("active")).toBe(true);
    const search = document.querySelector<HTMLInputElement>(".settings-keybind-search")!;
    expect(document.activeElement).toBe(search);
  });

  test("Escape closes the modal", () => {
    settingsUi.openSettings();
    const event = press("Escape");
    expect(event.defaultPrevented).toBe(true);
    expect(overlay()).toBeNull();
  });

  test("clicking the backdrop closes it, clicking the modal does not", () => {
    settingsUi.openSettings();
    document
      .querySelector(".settings-modal")
      ?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(overlay()).not.toBeNull();
    overlay()?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(overlay()).toBeNull();
  });

  test("clicking a tab switches the visible panel", () => {
    settingsUi.openSettings();
    tab("snippets").dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(tab("snippets").classList.contains("active")).toBe(true);
    expect(document.querySelectorAll(".settings-tab-panel.active")).toHaveLength(1);
  });
});

describe("general controls", () => {
  test("changing font size updates the settings store immediately", () => {
    settingsUi.openSettings();
    const input = rowByLabel("Font size").querySelector<HTMLInputElement>("input")!;
    input.value = "18";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    expect(settings.getSettings().fontSize).toBe(18);
  });

  test("toggling cursor blink persists the checkbox state", () => {
    settingsUi.openSettings();
    const input = rowByLabel("Cursor blink").querySelector<HTMLInputElement>("input")!;
    expect(input.checked).toBe(true);
    input.checked = false;
    input.dispatchEvent(new Event("change", { bubbles: true }));
    expect(settings.getSettings().cursorBlink).toBe(false);
  });

  test("selecting a theme updates the setting", () => {
    settingsUi.openSettings();
    const select = rowByLabel("Color theme").querySelector<HTMLSelectElement>("select")!;
    const other = Array.from(select.options).find((o) => o.value !== settings.getSettings().theme)!;
    select.value = other.value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(settings.getSettings().theme).toBe(other.value);
  });

  test("the agent checklist hides a newly unchecked agent", () => {
    settingsUi.openSettings();
    const agentRow = Array.from(document.querySelectorAll<HTMLElement>(".settings-agent")).find(
      (el) => el.textContent?.includes("opencode"),
    )!;
    const cb = agentRow.querySelector<HTMLInputElement>("input")!;
    cb.checked = false;
    cb.dispatchEvent(new Event("change", { bubbles: true }));
    expect(settings.getSettings().visibleAgents).not.toContain("opencode");
  });

  test("adding a custom agent registers and offers it immediately", async () => {
    settingsUi.openSettings();
    const form = document.querySelector<HTMLElement>(".settings-custom-agent-form")!;
    const [label, command, icon] = Array.from(form.querySelectorAll<HTMLInputElement>("input"));
    label.value = "My Agent";
    command.value = "my-agent --flag";
    icon.value = "✧";
    form
      .querySelector<HTMLButtonElement>(".settings-done")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    const s = settings.getSettings();
    expect(s.customAgents).toHaveLength(1);
    expect(s.customAgents[0]).toMatchObject({
      label: "My Agent",
      command: "my-agent --flag",
      icon: "✧",
    });
    expect(s.visibleAgents).toContain(s.customAgents[0].id);
    // The editor re-rendered with the new row.
    expect(document.querySelector(".settings-custom-agent-name")?.textContent).toBe("My Agent");
  });

  test("the reset button restores defaults", async () => {
    settingsUi.openSettings();
    await settings.updateSettings({ fontSize: 30 });
    document
      .querySelector<HTMLButtonElement>(".settings-footer .settings-reset")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(settings.getSettings().fontSize).toBe(settings.DEFAULT_SETTINGS.fontSize);
  });
});

describe("snippets tab", () => {
  test("the add button appends a snippet", async () => {
    settingsUi.openSettings("snippets");
    const initial = settings.getSettings().promptSnippets.length;
    expect(document.querySelectorAll(".settings-snippet")).toHaveLength(initial);
    document
      .querySelector<HTMLButtonElement>(".settings-snippet-add")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    const snippets = settings.getSettings().promptSnippets;
    expect(snippets).toHaveLength(initial + 1);
    expect(snippets.at(-1)).toEqual({ name: "New prompt", content: "" });
  });

  test("editing a snippet's name and content writes through", async () => {
    settingsUi.openSettings("snippets");
    const row = document.querySelector<HTMLElement>(".settings-snippet")!;
    const name = row.querySelector<HTMLInputElement>(".settings-snippet-name")!;
    name.value = "Renamed";
    name.dispatchEvent(new Event("change", { bubbles: true }));
    const content = row.querySelector<HTMLTextAreaElement>(".settings-snippet-content")!;
    content.value = "New body";
    content.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();
    expect(settings.getSettings().promptSnippets[0]).toMatchObject({
      name: "Renamed",
      content: "New body",
    });
  });

  test("the remove button deletes that snippet", async () => {
    settingsUi.openSettings("snippets");
    const initial = settings.getSettings().promptSnippets.length;
    const first = settings.getSettings().promptSnippets[0];
    document
      .querySelector<HTMLElement>(".settings-snippet")!
      .querySelector<HTMLButtonElement>(".settings-snippet-remove")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    const snippets = settings.getSettings().promptSnippets;
    expect(snippets).toHaveLength(initial - 1);
    expect(snippets[0]).not.toEqual(first);
  });
});

describe("keybinds tab", () => {
  test("the search box filters rows by label", () => {
    settingsUi.openSettings("keybinds");
    const before = document.querySelectorAll(".keybind-row").length;
    const search = document.querySelector<HTMLInputElement>(".settings-keybind-search")!;
    search.value = "fullscreen";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    const after = document.querySelectorAll(".keybind-row").length;
    expect(after).toBeGreaterThan(0);
    expect(after).toBeLessThan(before);
  });

  test("recording a new combo rebinds the action", async () => {
    settingsUi.openSettings("keybinds");
    const paletteBtn = (): HTMLButtonElement =>
      document.querySelector<HTMLButtonElement>('.settings-keybind-key[data-action="palette"]')!;
    paletteBtn().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(paletteBtn().classList.contains("recording")).toBe(true);
    press("X", { ctrlKey: true, altKey: true });
    await flush();
    expect(settings.getSettings().keybinds.palette).toBe("Ctrl+Alt+X");
    expect(paletteBtn().classList.contains("recording")).toBe(false);
    expect(paletteBtn().textContent).toBe("Ctrl+Alt+X");
  });

  test("a plain letter is rejected with an explanatory message", async () => {
    settingsUi.openSettings("keybinds");
    document
      .querySelector<HTMLButtonElement>('.settings-keybind-key[data-action="palette"]')!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    press("q");
    expect(document.querySelector(".settings-keybind-message")?.textContent).toContain(
      "needs a modifier",
    );
  });

  test("Backspace unbinds the action and Escape cancels recording", async () => {
    settingsUi.openSettings("keybinds");
    const btn = (): HTMLButtonElement =>
      document.querySelector<HTMLButtonElement>('.settings-keybind-key[data-action="palette"]')!;
    btn().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    press("Backspace");
    await flush();
    expect(settings.getSettings().keybinds.palette).toBe("");
    expect(btn().textContent).toBe("unbound");

    btn().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    press("Escape");
    expect(btn().classList.contains("recording")).toBe(false);
  });

  test("the reset button restores default keybinds", async () => {
    settingsUi.openSettings("keybinds");
    await settings.updateSettings({
      keybinds: { ...settings.getSettings().keybinds, palette: "" },
    });
    document
      .querySelector<HTMLButtonElement>(".settings-keybind-footer .settings-reset")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(settings.getSettings().keybinds.palette).toBe(
      settings.DEFAULT_SETTINGS.keybinds.palette,
    );
  });
});

describe("updates tab", () => {
  function updateButtons(): HTMLButtonElement[] {
    const panel = document.querySelector<HTMLElement>(".settings-tab-panel.active")!;
    return Array.from(
      panel.querySelectorAll<HTMLButtonElement>(".settings-actions .settings-done"),
    );
  }

  test("the update source selector persists the chosen release stream", () => {
    settingsUi.openSettings("updates");
    const select = rowByLabel("Update source").querySelector<HTMLSelectElement>("select")!;
    expect(select.value).toBe("stable");
    expect(Array.from(select.options).map((o) => o.value)).toEqual(["stable", "dev"]);
    select.value = "dev";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(settings.getSettings().updateSource).toBe("dev");
  });

  test("checking renders version info and enables install", async () => {
    settingsUi.openSettings("updates");
    const [check, install] = updateButtons();
    check.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    const values = Array.from(document.querySelectorAll(".settings-update-value")).map(
      (el) => el.textContent,
    );
    expect(values.slice(0, 3)).toEqual(["1.0.0", "1.2.0", "/opt/hivefield"]);
    expect(document.querySelector(".settings-update-status")?.textContent).toContain(
      "newer version",
    );
    expect(install.disabled).toBe(false);
    expect(document.querySelector(".settings-update-notes")?.textContent).toBe("New things");
  });

  test("installing reports success, notifies and refreshes the version", async () => {
    settingsUi.openSettings("updates");
    const [check, install] = updateButtons();
    check.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    install.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    // The follow-up check re-renders the version rows after the install.
    const values = Array.from(document.querySelectorAll(".settings-update-value")).map(
      (el) => el.textContent,
    );
    expect(values[0]).toBe("1.2.0");
    expect(document.querySelector(".settings-update-status")?.textContent).toContain(
      "latest version",
    );
    expect(invoked.some((i) => i.cmd === "notify_desktop")).toBe(true);
  });

  test("a failed check is shown as an error", async () => {
    updateInfo = null as never;
    settingsUi.openSettings("updates");
    const [check] = updateButtons();
    check.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(document.querySelector(".settings-update-status")?.textContent).toContain(
      "Check failed",
    );
  });
});

describe("remaining general controls", () => {
  function setNumber(label: string, value: number): void {
    const input = rowByLabel(label).querySelector<HTMLInputElement>("input")!;
    input.value = String(value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
  function setText(label: string, value: string): void {
    const input = rowByLabel(label).querySelector<HTMLInputElement>("input")!;
    input.value = value;
    input.dispatchEvent(new Event("change", { bubbles: true }));
  }
  function setSelect(label: string, value: string): void {
    const select = rowByLabel(label).querySelector<HTMLSelectElement>("select")!;
    select.value = value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  }
  function flip(label: string): boolean {
    const input = rowByLabel(label).querySelector<HTMLInputElement>("input")!;
    const next = !input.checked;
    input.checked = next;
    input.dispatchEvent(new Event("change", { bubbles: true }));
    return next;
  }

  test("numeric and select controls write through immediately", () => {
    settingsUi.openSettings();
    setNumber("Line height", 1.6);
    setNumber("Letter spacing", 1.5);
    setNumber("Background opacity", 0.75);
    setNumber("Minimum contrast ratio", 3.5);
    setSelect("Font weight", "bold");
    setSelect("Bold weight", "normal");
    setSelect("Unicode version", "6");

    const s = settings.getSettings();
    expect(s.lineHeight).toBe(1.6);
    expect(s.letterSpacing).toBe(1.5);
    expect(s.backgroundOpacity).toBe(0.75);
    expect(s.minimumContrastRatio).toBe(3.5);
    expect(s.fontWeight).toBe("bold");
    expect(s.fontWeightBold).toBe("normal");
    expect(s.unicodeVersion).toBe("6");
  });

  test("text fields and toggles write through on change", () => {
    settingsUi.openSettings();
    setText("Worktree base dir", "/tmp/worktrees");
    setText("Server", "https://ntfy.example.com");
    setText("Topic", "hivefield-agent");
    setText("Access token", "secret-token");

    const toggles: Record<string, boolean> = {};
    for (const label of [
      "Font ligatures",
      "Copy on select",
      "Middle-click paste",
      "Desktop notifications",
      "Push notifications (ntfy)",
      "Play sound",
      "Notify",
    ]) {
      toggles[label] = flip(label);
    }

    const s = settings.getSettings();
    expect(s.worktreeBaseDir).toBe("/tmp/worktrees");
    expect(s.ntfyServer).toBe("https://ntfy.example.com");
    expect(s.ntfyTopic).toBe("hivefield-agent");
    expect(s.ntfyToken).toBe("secret-token");
    expect(s.fontLigatures).toBe(toggles["Font ligatures"]);
    expect(s.copyOnSelect).toBe(toggles["Copy on select"]);
    expect(s.pasteWithMiddleClick).toBe(toggles["Middle-click paste"]);
    expect(s.desktopNotifications).toBe(toggles["Desktop notifications"]);
    expect(s.ntfyEnabled).toBe(toggles["Push notifications (ntfy)"]);
    expect(s.terminalBellSound).toBe(toggles["Play sound"]);
    expect(s.terminalBellNotify).toBe(toggles.Notify);
  });

  test("the notification test buttons report success", async () => {
    invoked.length = 0;
    settingsUi.openSettings();
    const buttons = Array.from(
      rowByLabel("Test").querySelectorAll<HTMLButtonElement>(".settings-done"),
    );
    expect(buttons.map((b) => b.textContent)).toEqual(["Test desktop", "Test push"]);

    for (const button of buttons) {
      button.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      await flush();
      expect(button.textContent).toBe("Sent ✓");
      expect(button.disabled).toBe(true);
    }
    expect(invoked.filter((i) => i.cmd === "notify_desktop")).toHaveLength(1);
    expect(invoked.filter((i) => i.cmd === "ntfy_send")).toHaveLength(1);

    // Let the buttons' 2.5s reset timers run so the next test starts enabled.
    await new Promise((resolve) => setTimeout(resolve, 2600));
  });

  test("a failed notification test reports failure and logs", async () => {
    invoked.length = 0;
    settingsUi.openSettings();
    const button = rowByLabel("Test").querySelectorAll<HTMLButtonElement>(".settings-done")[1];
    const errors: unknown[] = [];
    const original = console.error;
    console.error = (...args: unknown[]) => errors.push(args);
    failingCommand = "ntfy_send";
    try {
      button.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      await flush();
    } finally {
      console.error = original;
    }
    expect(button.textContent).toBe("Failed");
    expect(errors).toHaveLength(1);
  });
});
