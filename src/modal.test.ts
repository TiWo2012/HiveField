/**
 * Tests for the shared prompt/confirm modals (modal.ts): content wiring,
 * every way to confirm or cancel, and the "only one modal at a time" rule.
 */

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { Window as HappyWindow } from "happy-dom";

let restoreWindow: (() => void) | undefined;
let restoreDocument: (() => void) | undefined;
let modal: typeof import("./modal");

function press(target: EventTarget, key: string): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}

function click(selector: string): void {
  const el = document.querySelector<HTMLElement>(selector);
  if (!el) throw new Error(`no element matching ${selector}`);
  el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
}

beforeAll(async () => {
  const g = globalThis as Record<string, unknown>;
  const win = new HappyWindow({ url: "http://localhost/" }) as unknown as Window;
  const hadWindow = "window" in g;
  const hadDocument = "document" in g;
  const oldWindow = g.window;
  const oldDocument = g.document;
  g.window = win;
  g.document = (win as unknown as Record<string, unknown>).document;
  g.HTMLElement = (win as unknown as Record<string, unknown>).HTMLElement;
  g.HTMLButtonElement = (win as unknown as Record<string, unknown>).HTMLButtonElement;
  g.HTMLInputElement = (win as unknown as Record<string, unknown>).HTMLInputElement;
  g.Node = (win as unknown as Record<string, unknown>).Node;
  g.Event = (win as unknown as Record<string, unknown>).Event;
  g.KeyboardEvent = (win as unknown as Record<string, unknown>).KeyboardEvent;
  g.MouseEvent = (win as unknown as Record<string, unknown>).MouseEvent;
  restoreWindow = () => {
    if (hadWindow) g.window = oldWindow;
    else delete g.window;
  };
  restoreDocument = () => {
    if (hadDocument) g.document = oldDocument;
    else delete g.document;
  };
  modal = await import("./modal");
});

afterAll(() => {
  restoreDocument?.();
  restoreWindow?.();
});

describe("openPromptModal", () => {
  test("renders the title, label, hint, placeholder and starting value", () => {
    const promise = modal.openPromptModal({
      title: "Rename tab",
      label: "Name",
      placeholder: "tab name",
      hint: "Shown in the tab strip",
      value: "shell",
      confirmText: "Rename",
    });

    expect(document.querySelector(".settings-title")?.textContent).toBe("Rename tab");
    expect(document.querySelector(".settings-label")?.textContent).toBe("Name");
    expect(document.querySelector(".settings-hint")?.textContent).toBe("Shown in the tab strip");
    const input = document.querySelector<HTMLInputElement>(".settings-text")!;
    expect(input.placeholder).toBe("tab name");
    expect(input.value).toBe("shell");
    expect(document.querySelector(".settings-done")?.textContent).toBe("Rename");
    expect(document.activeElement).toBe(input);

    click(".settings-done");
    return promise.then((value) => expect(value).toBe("shell"));
  });

  test("trims the confirmed value (and allows an empty one)", async () => {
    const promise = modal.openPromptModal({ title: "Rename", label: "Name", value: "  docs  " });
    click(".settings-done");
    expect(await promise).toBe("docs");

    const empty = modal.openPromptModal({ title: "Rename", label: "Name", value: "   " });
    click(".settings-done");
    expect(await empty).toBe("");
  });

  test("Enter confirms and Escape cancels", async () => {
    const confirmed = modal.openPromptModal({ title: "Rename", label: "Name", value: "x" });
    const input = document.querySelector<HTMLInputElement>(".settings-text")!;
    const enter = press(input, "Enter");
    expect(enter.defaultPrevented).toBe(false);
    expect(await confirmed).toBe("x");

    const cancelled = modal.openPromptModal({ title: "Rename", label: "Name", value: "y" });
    press(document.querySelector(".settings-text")!, "Escape");
    expect(await cancelled).toBeNull();
    expect(document.querySelector(".settings-backdrop")).toBeNull();
  });

  test("cancel, the close button and a backdrop click all resolve null", async () => {
    for (const cancel of [
      () => click(".settings-reset"),
      () => click(".settings-close"),
      () =>
        document
          .querySelector(".settings-backdrop")!
          .dispatchEvent(new MouseEvent("mousedown", { bubbles: true })),
    ]) {
      const promise = modal.openPromptModal({ title: "Rename", label: "Name" });
      cancel();
      expect(await promise).toBeNull();
      expect(document.querySelector(".settings-backdrop")).toBeNull();
    }
  });

  test("clicking inside the modal does not close it", async () => {
    const promise = modal.openPromptModal({ title: "Rename", label: "Name", value: "kept" });
    document
      .querySelector(".settings-modal")!
      .dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(document.querySelector(".settings-backdrop")).not.toBeNull();
    click(".settings-done");
    expect(await promise).toBe("kept");
  });

  test("opening a second modal removes the first overlay", async () => {
    const first = modal.openPromptModal({ title: "First", label: "Name" });
    expect(document.querySelector(".settings-title")?.textContent).toBe("First");

    const second = modal.openPromptModal({ title: "Second", label: "Name" });
    expect(document.querySelectorAll(".settings-backdrop")).toHaveLength(1);
    expect(document.querySelector(".settings-title")?.textContent).toBe("Second");

    click(".settings-done");
    expect(await second).toBe("");
    // The first promise is intentionally left pending when its DOM is
    // replaced; cancel it to keep the test process free of dangling state.
    void first;
  });
});

describe("openConfirmModal", () => {
  test("renders the body and resolves true only when confirmed", async () => {
    const promise = modal.openConfirmModal({
      title: "Delete workspace",
      body: "This cannot be undone.",
      confirmText: "Delete",
      danger: true,
    });
    expect(document.querySelector(".settings-title")?.textContent).toBe("Delete workspace");
    expect(document.querySelector(".settings-hint")?.textContent).toBe("This cannot be undone.");
    const confirm = document.querySelector(".settings-done")!;
    expect(confirm.textContent).toBe("Delete");
    expect(confirm.classList.contains("danger")).toBe(true);
    expect(document.activeElement).toBe(confirm);

    click(".settings-done");
    expect(await promise).toBe(true);
  });

  test("defaults the confirm label and danger style", async () => {
    const promise = modal.openConfirmModal({ title: "Sure?", body: "Continue" });
    const confirm = document.querySelector(".settings-done")!;
    expect(confirm.textContent).toBe("Confirm");
    expect(confirm.classList.contains("danger")).toBe(false);
    click(".settings-done");
    expect(await promise).toBe(true);
  });

  test("cancel, close, Escape and backdrop all resolve false", async () => {
    for (const cancel of [
      () => click(".settings-reset"),
      () => click(".settings-close"),
      () => press(document.querySelector(".settings-backdrop")!, "Escape"),
      () =>
        document
          .querySelector(".settings-backdrop")!
          .dispatchEvent(new MouseEvent("mousedown", { bubbles: true })),
    ]) {
      const promise = modal.openConfirmModal({ title: "Sure?", body: "Continue" });
      cancel();
      expect(await promise).toBe(false);
      expect(document.querySelector(".settings-backdrop")).toBeNull();
    }
  });

  test("clicking the dialog body does not confirm or close", async () => {
    const promise = modal.openConfirmModal({ title: "Sure?", body: "Continue" });
    document
      .querySelector(".settings-modal")!
      .dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(document.querySelector(".settings-backdrop")).not.toBeNull();
    click(".settings-done");
    expect(await promise).toBe(true);
  });
});
