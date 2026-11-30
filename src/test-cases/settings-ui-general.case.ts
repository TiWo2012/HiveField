/**
 * Tests for the remaining settings controls: numeric/text/select inputs,
 * toggles, and the notification test buttons.
 */

import { describe, expect, test } from "bun:test";

import { flush, invoked, rowByLabel, settings, settingsUi, testState } from "./settings-ui.setup";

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
      "Reduce motion",
      "Always show focus indicators",
      "Reduce transparency",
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
    expect(s.reduceMotion).toBe(toggles["Reduce motion"]);
    expect(s.alwaysShowFocus).toBe(toggles["Always show focus indicators"]);
    expect(s.reduceTransparency).toBe(toggles["Reduce transparency"]);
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
    testState.failingCommand = "ntfy_send";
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
