/**
 * Sessions section of the General tab: tmux-backed persistent sessions.
 *
 * The toggle is always available, but persistence only works when tmux is
 * installed. We probe the backend once while building the section and show
 * the detected version (or a clear fallback notice) next to the toggle.
 */

import { invoke } from "@tauri-apps/api/core";
import { getSettings, updateSettings } from "../settings";
import { controlRow, el, section, toggleField } from "./dom";

interface TmuxStatus {
  available: boolean;
  version?: string;
}

export function buildSessionsSection(): HTMLElement {
  const s = getSettings();
  const sessionsSection = section("Sessions");

  const status = el("div", "settings-hint");
  status.textContent = "Checking for tmux…";

  sessionsSection.appendChild(
    controlRow(
      "Persistent sessions (tmux)",
      toggleField(s.persistentSessions, (persistentSessions) =>
        updateSettings({ persistentSessions }),
      ),
      "Keep shells and agents running after the window closes or the app crashes, and re-attach them on the next launch. Requires tmux.",
    ),
  );
  sessionsSection.appendChild(status);

  void invoke<TmuxStatus>("tmux_status")
    .then((info) => {
      status.textContent = info.available
        ? `${info.version ?? "tmux"} detected — background sessions will survive closing the window.`
        : "tmux was not found on PATH. Persistent sessions will fall back to normal PTYs that exit with the app.";
    })
    .catch(() => {
      status.textContent =
        "Could not check for tmux. Persistent sessions fall back to normal PTYs when it is unavailable.";
    });

  return sessionsSection;
}
