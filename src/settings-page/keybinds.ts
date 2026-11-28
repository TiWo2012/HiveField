/**
 * Keybinds tab: every configurable shortcut as a click-to-record row, with a
 * live search filter, duplicate-binding warnings, and reset-to-defaults.
 */

import {
  DEFAULT_KEYBINDS,
  formatKeybind,
  KEYBIND_ACTIONS,
  type KeybindAction,
  keybindEqual,
  keybindSearchMatches,
  keyNeedsModifier,
  parseKeybind,
} from "../keybinds";
import { getSettings, updateSettings } from "../settings";
import { getOverlayEl, setRenderKeybindRows } from "./context";
import { el } from "./dom";

export function buildKeybindsTab(): HTMLElement {
  const panel = el("div", "settings-tab-panel");

  const hint = el("div", "settings-hint");
  hint.textContent =
    "Click a binding and press the new keys. Backspace unbinds it, Esc cancels. Plain letters/digits/symbols need a modifier (Ctrl/Alt/Meta) so they don't swallow terminal typing.";
  panel.appendChild(hint);

  // Live filter over action label, group, and binding keys (see
  // keybindSearchMatches). Esc clears the filter when it's non-empty and lets
  // the modal's Esc-to-close handler take over otherwise.
  const search = el("input", "settings-keybind-search");
  search.type = "search";
  search.placeholder = "Search keybindings…";
  search.spellcheck = false;
  search.autocomplete = "off";
  search.autocapitalize = "off";
  search.addEventListener("input", () => render());
  search.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && search.value) {
      e.preventDefault();
      e.stopPropagation();
      search.value = "";
      render();
    }
  });
  panel.appendChild(search);

  const list = el("div", "settings-keybinds");
  panel.appendChild(list);

  const message = el("div", "settings-keybind-message");
  panel.appendChild(message);

  const footer = el("div", "settings-keybind-footer");
  const resetBtn = el("button", "settings-reset");
  resetBtn.type = "button";
  resetBtn.textContent = "Reset keybinds to defaults";
  resetBtn.addEventListener("click", () => {
    void updateSettings({ keybinds: { ...DEFAULT_KEYBINDS } });
  });
  footer.appendChild(resetBtn);
  panel.appendChild(footer);

  let recording: KeybindAction | null = null;

  const showMessage = (text: string) => {
    message.textContent = text;
    message.classList.add("error");
  };
  const clearMessage = () => {
    message.textContent = "";
    message.classList.remove("error");
  };

  const stopRecording = (): void => {
    recording = null;
    render();
  };

  const render = (): void => {
    const kb = getSettings().keybinds;

    // Group every action by its current binding to flag duplicates.
    const byBinding = new Map<string, KeybindAction[]>();
    for (const def of KEYBIND_ACTIONS) {
      const binding = kb[def.id];
      if (!binding) continue;
      const bucket = byBinding.get(binding) ?? [];
      bucket.push(def.id);
      byBinding.set(binding, bucket);
    }
    const conflicting = new Set<KeybindAction>();
    for (const bucket of byBinding.values()) {
      if (bucket.length > 1) for (const id of bucket) conflicting.add(id);
    }

    list.replaceChildren();
    const query = search.value;
    let lastGroup = "";
    let visibleCount = 0;
    for (const def of KEYBIND_ACTIONS) {
      const binding = kb[def.id];
      if (!keybindSearchMatches(def, binding, query)) continue;
      if (def.group !== lastGroup) {
        lastGroup = def.group;
        const groupTitle = el("div", "settings-keybind-group");
        groupTitle.textContent = def.group;
        list.appendChild(groupTitle);
      }
      const row = el("div", "settings-row keybind-row");
      const label = el("span", "settings-label");
      label.textContent = def.label;
      row.appendChild(label);

      const btn = el("button", "settings-keybind-key");
      btn.type = "button";
      btn.dataset.action = def.id;
      btn.textContent = binding || "unbound";
      if (!binding) btn.classList.add("unbound");
      if (conflicting.has(def.id)) btn.classList.add("conflict");
      if (recording === def.id) {
        btn.classList.add("recording");
        btn.textContent = "Press keys…";
      }
      btn.title = conflicting.has(def.id)
        ? "Bound to more than one action — the others won't fire"
        : binding
          ? `Click to rebind (currently ${binding})`
          : "Click to bind";
      btn.addEventListener("click", () => {
        recording = def.id;
        render();
      });
      row.appendChild(btn);
      list.appendChild(row);
      visibleCount++;
    }
    if (visibleCount === 0) {
      const empty = el("div", "settings-keybind-empty");
      empty.textContent = `No keybindings match “${query}”.`;
      list.appendChild(empty);
    }
  };
  setRenderKeybindRows(render);

  // Capture recorded keys. Registered once (the overlay persists across
  // open/close); only acts while a row is recording. Capture phase +
  // stopImmediatePropagation so the combo never reaches the app's own global
  // shortcuts, xterm, or the modal's Esc-to-close handler.
  window.addEventListener(
    "keydown",
    (e) => {
      if (recording === null) return;
      // The modal may have been closed mid-recording (e.g. via × or the
      // backdrop); drop the stale recording state so it doesn't linger.
      if (!getOverlayEl()?.isConnected) {
        recording = null;
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        stopRecording();
        return;
      }
      if (e.key === "Backspace") {
        e.preventDefault();
        e.stopImmediatePropagation();
        const kb = getSettings().keybinds;
        void updateSettings({ keybinds: { ...kb, [recording]: "" } });
        stopRecording();
        return;
      }
      const formatted = formatKeybind(e);
      if (!formatted) return; // modifier-only keydown; keep waiting
      e.preventDefault();
      e.stopImmediatePropagation();

      const parsed = parseKeybind(formatted);
      if (!parsed) return;
      if (keyNeedsModifier(parsed.key) && !parsed.ctrl && !parsed.alt && !parsed.meta) {
        showMessage(
          `"${formatted}" needs a modifier (Ctrl/Alt/Meta) so it doesn't swallow terminal typing.`,
        );
        return;
      }
      const kb = getSettings().keybinds;
      const clash = KEYBIND_ACTIONS.find(
        (a) => a.id !== recording && kb[a.id] && keybindEqual(kb[a.id], formatted),
      );
      if (clash) {
        showMessage(`"${formatted}" is already bound to "${clash.label}".`);
        return;
      }
      clearMessage();
      void updateSettings({ keybinds: { ...kb, [recording]: formatted } });
      stopRecording();
    },
    true,
  );

  render();
  return panel;
}
