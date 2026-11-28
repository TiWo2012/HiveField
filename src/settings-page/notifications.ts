/**
 * Notification sections of the General tab: desktop / ntfy push settings and
 * the terminal bell behaviour.
 */

import { invoke } from "@tauri-apps/api/core";
import { getSettings, updateSettings } from "../settings";
import { controlRow, el, passwordField, section, textField, toggleField } from "./dom";

export function buildNotificationsSection(): HTMLElement {
  const s = getSettings();
  const notifySection = section("Notifications");
  notifySection.appendChild(
    controlRow(
      "Desktop notifications",
      toggleField(s.desktopNotifications, (desktopNotifications) =>
        updateSettings({ desktopNotifications }),
      ),
      "Show a system notification when a background agent session finishes",
    ),
  );
  notifySection.appendChild(
    controlRow(
      "Push notifications (ntfy)",
      toggleField(s.ntfyEnabled, (ntfyEnabled) => updateSettings({ ntfyEnabled })),
      "Publish agent-done notifications to an ntfy topic; subscribe your phone to receive them",
    ),
  );
  notifySection.appendChild(
    controlRow(
      "Server",
      textField(s.ntfyServer, (ntfyServer) => updateSettings({ ntfyServer })),
      "ntfy base URL (default https://ntfy.sh, self-hosted instances welcome)",
    ),
  );
  notifySection.appendChild(
    controlRow(
      "Topic",
      textField(s.ntfyTopic, (ntfyTopic) => updateSettings({ ntfyTopic })),
      "Published to <server>/<topic>; subscribe a device to receive the push",
    ),
  );
  notifySection.appendChild(
    controlRow(
      "Access token",
      passwordField(s.ntfyToken, (ntfyToken) => updateSettings({ ntfyToken })),
      "Optional ntfy access token, sent as Authorization: Bearer (stored unencrypted in settings.json)",
    ),
  );
  notifySection.appendChild(
    controlRow(
      "Test",
      (() => {
        const actions = el("div", "settings-actions");
        const test = (button: HTMLButtonElement, send: () => Promise<void>) => {
          button.disabled = true;
          button.textContent = "Sending…";
          send()
            .then(() => {
              button.textContent = "Sent ✓";
            })
            .catch((err) => {
              button.textContent = "Failed";
              console.error("notification test failed", err);
            })
            .finally(() => {
              setTimeout(() => {
                button.disabled = false;
                button.textContent = button.dataset.label ?? "Test";
              }, 2500);
            });
        };
        const desktopBtn = el("button", "settings-done");
        desktopBtn.type = "button";
        desktopBtn.dataset.label = "Test desktop";
        desktopBtn.textContent = "Test desktop";
        desktopBtn.addEventListener("click", () =>
          test(desktopBtn, () =>
            invoke("notify_desktop", {
              title: "hiveField test",
              body: "Desktop notifications are working!",
            }),
          ),
        );
        const pushBtn = el("button", "settings-done");
        pushBtn.type = "button";
        pushBtn.dataset.label = "Test push";
        pushBtn.textContent = "Test push";
        pushBtn.addEventListener("click", () =>
          test(pushBtn, () =>
            invoke("ntfy_send", {
              title: "hiveField test",
              body: "Push notifications are working!",
            }),
          ),
        );
        actions.append(desktopBtn, pushBtn);
        return actions;
      })(),
    ),
  );
  return notifySection;
}

export function buildBellSection(): HTMLElement {
  const s = getSettings();
  const bellSection = section("Terminal bell");
  bellSection.appendChild(
    controlRow(
      "Play sound",
      toggleField(s.terminalBellSound, (terminalBellSound) =>
        updateSettings({ terminalBellSound }),
      ),
      "Play a bell tone when a terminal receives the BEL character",
    ),
  );
  bellSection.appendChild(
    controlRow(
      "Notify",
      toggleField(s.terminalBellNotify, (terminalBellNotify) =>
        updateSettings({ terminalBellNotify }),
      ),
      "Show a system notification when a terminal rings while its session is not the one you're looking at",
    ),
  );
  return bellSection;
}
