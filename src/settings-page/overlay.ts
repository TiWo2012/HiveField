/**
 * The settings modal shell: open/close/toggle entry points, keyboard
 * dismissal, tab bar, footer, and the persisted-settings error banner.
 */

import { resetSettings, subscribe, subscribePersistError } from "../settings";
import {
  getActivateTab,
  getOverlayEl,
  getPreviewEl,
  getRenderAgentsSection,
  getRenderEnvironmentsSection,
  getRenderKeybindRows,
  getRenderProfilesTab,
  setActivateTab,
  setOverlayEl,
} from "./context";
import { el } from "./dom";
import { buildEnvironmentsTab } from "./environments";
import { buildGeneralTab } from "./general";
import { buildKeybindsTab } from "./keybinds";
import { buildProfilesTab } from "./profiles";
import { buildSnippetsTab } from "./snippets";
import { buildUpdatesTab } from "./updates";

export type SettingsTabId =
  | "general"
  | "profiles"
  | "environments"
  | "updates"
  | "snippets"
  | "keybinds";

export function openSettings(tab?: SettingsTabId): void {
  if (!getOverlayEl()) {
    setOverlayEl(buildOverlay());
    subscribe((s) => {
      const previewEl = getPreviewEl();
      if (previewEl) {
        previewEl.style.fontFamily = `"${s.fontFamily}", monospace`;
        previewEl.style.fontSize = `${s.fontSize}px`;
      }
      getRenderKeybindRows()?.();
      getRenderAgentsSection()?.();
      getRenderProfilesTab()?.();
      getRenderEnvironmentsSection()?.();
    });
    document.addEventListener("keydown", onKeydown);
  }
  const overlay = getOverlayEl();
  if (!overlay) return;
  if (!overlay.isConnected) document.body.appendChild(overlay);
  if (tab) {
    getActivateTab()?.(tab);
    // Pop the Keybinds tab straight into its search field so the palette
    // action lands the user in a ready-to-type filter.
    if (tab === "keybinds") {
      overlay.querySelector<HTMLInputElement>(".settings-keybind-search")?.focus();
    }
  }
}

export function closeSettings(): void {
  getOverlayEl()?.remove();
}

export function toggleSettings(): void {
  if (getOverlayEl()?.isConnected) closeSettings();
  else openSettings();
}

function onKeydown(e: KeyboardEvent): void {
  if (e.key === "Escape" && getOverlayEl()?.isConnected) {
    e.preventDefault();
    e.stopPropagation();
    closeSettings();
  }
}

/* ---- Build the modal ---- */

function buildOverlay(): HTMLElement {
  const backdrop = el("div", "settings-backdrop");
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) closeSettings();
  });

  const modal = el("div", "settings-modal");

  const header = el("div", "settings-header");
  const title = el("h1", "settings-title");
  title.textContent = "Settings";
  const closeBtn = el("button", "settings-close");
  closeBtn.type = "button";
  closeBtn.textContent = "×";
  closeBtn.title = "Close (Esc)";
  closeBtn.addEventListener("click", closeSettings);
  header.append(title, closeBtn);
  modal.appendChild(header);

  // Tab bar: General | Environments | Updates | Snippets | Keybinds.
  const body = el("div", "settings-body");
  const tabbar = el("div", "settings-tabs");
  const tabButtons: HTMLButtonElement[] = [];
  const panels: Record<string, HTMLElement> = {};
  const switchTab = (id: string) => {
    for (const btn of tabButtons) {
      btn.classList.toggle("active", btn.dataset.tab === id);
    }
    for (const [panelId, panelEl] of Object.entries(panels)) {
      panelEl.classList.toggle("active", panelId === id);
    }
  };
  setActivateTab(switchTab);
  const addTab = (id: string, label: string, panel: HTMLElement) => {
    const btn = el("button", "settings-tab");
    btn.type = "button";
    btn.textContent = label;
    btn.dataset.tab = id;
    btn.addEventListener("click", () => switchTab(id));
    tabButtons.push(btn);
    tabbar.appendChild(btn);
    panels[id] = panel;
    body.appendChild(panel);
  };
  modal.appendChild(tabbar);
  addTab("general", "General", buildGeneralTab());
  addTab("profiles", "Profiles", buildProfilesTab());
  addTab("environments", "Environments", buildEnvironmentsTab());
  addTab("updates", "Updates", buildUpdatesTab());
  addTab("snippets", "Snippets", buildSnippetsTab());
  addTab("keybinds", "Keybinds", buildKeybindsTab());
  switchTab("general");
  modal.appendChild(body);

  const footer = el("div", "settings-footer");
  const resetBtn = el("button", "settings-reset");
  resetBtn.type = "button";
  resetBtn.textContent = "Reset to defaults";
  resetBtn.addEventListener("click", () => resetSettings());
  const doneBtn = el("button", "settings-done");
  doneBtn.type = "button";
  doneBtn.textContent = "Close";
  doneBtn.addEventListener("click", closeSettings);
  footer.append(resetBtn, doneBtn);
  modal.appendChild(footer);

  // Backend-persistence failures are otherwise invisible: the frontend keeps
  // applying changes and localStorage caches them, so a dead settings.json
  // write would silently diverge from what the user sees. Surface it here.
  const persistStatus = el("div", "settings-persist-status");
  persistStatus.hidden = true;
  persistStatus.textContent = "Saved in this window only — writing to disk failed.";
  subscribePersistError((err) => {
    persistStatus.hidden = err === undefined;
    persistStatus.title = err ?? "";
  });
  modal.appendChild(persistStatus);

  backdrop.appendChild(modal);
  return backdrop;
}
