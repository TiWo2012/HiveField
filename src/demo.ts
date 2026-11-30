/**
 * Installable compatibility demo (`hivefield --demo`).
 *
 * The backend creates a throwaway sample project and reports what it detected
 * on the host (shell, PTY, UTF-8, inline images, WebView, git). This module
 * opens a small demo workspace and renders that report as an overlay, so a
 * freshly installed copy can prove the terminal works without touching the
 * user's own repositories.
 */

import { invoke } from "@tauri-apps/api/core";

export type DemoCheckStatus = "ok" | "warn" | "fail";

export interface DemoCheck {
  id: string;
  label: string;
  status: DemoCheckStatus;
  detail: string;
}

export interface DemoReport {
  active: boolean;
  dir: string;
  os: string;
  arch: string;
  version: string;
  checks: DemoCheck[];
  summary: string;
}

/** Fetch the backend report; null when the app was not started with `--demo`. */
export async function fetchDemoReport(): Promise<DemoReport | null> {
  return invoke<DemoReport>("demo_report");
}

/** Human summary, used by the overlay and by tests. */
export function summarizeDemoChecks(checks: readonly DemoCheck[]): string {
  const ok = checks.filter((c) => c.status === "ok").length;
  const warn = checks.filter((c) => c.status === "warn").length;
  const fail = checks.filter((c) => c.status === "fail").length;
  if (fail === 0 && warn === 0) return `All ${ok} compatibility checks passed.`;
  return `${ok} ok, ${warn} warnings, ${fail} failed.`;
}

/** Status glyph used by the report rows. */
export function demoStatusIcon(status: DemoCheckStatus): string {
  if (status === "ok") return "✓";
  if (status === "warn") return "!";
  return "×";
}

/** Render the compatibility report as a dismissable overlay. */
export function showDemoReport(report: DemoReport): void {
  document.querySelector(".demo-backdrop")?.remove();

  const backdrop = document.createElement("div");
  backdrop.className = "settings-backdrop demo-backdrop";

  const modal = document.createElement("div");
  modal.className = "settings-modal demo-modal";

  const header = document.createElement("div");
  header.className = "settings-header";
  const title = document.createElement("h1");
  title.className = "settings-title";
  title.textContent = "Demo & compatibility";
  const closeBtn = document.createElement("button");
  closeBtn.className = "settings-close";
  closeBtn.type = "button";
  closeBtn.textContent = "×";
  closeBtn.setAttribute("aria-label", "Close the compatibility report");
  header.append(title, closeBtn);
  modal.appendChild(header);

  const body = document.createElement("div");
  body.className = "settings-body demo-body";

  const intro = document.createElement("p");
  intro.className = "demo-intro";
  intro.textContent =
    "This is a throwaway sample project. Nothing here touches your repositories — edit it, split panes, or delete it at any time.";
  body.appendChild(intro);

  const location = document.createElement("p");
  location.className = "demo-path";
  location.textContent = report.dir;
  location.title = report.dir;
  body.appendChild(location);

  const summary = document.createElement("p");
  summary.className = "demo-summary";
  summary.textContent = report.summary || summarizeDemoChecks(report.checks);
  body.appendChild(summary);

  const list = document.createElement("ul");
  list.className = "demo-checks";
  for (const check of report.checks) {
    const item = document.createElement("li");
    item.className = `demo-check demo-check-${check.status}`;
    const icon = document.createElement("span");
    icon.className = "demo-check-icon";
    icon.textContent = demoStatusIcon(check.status);
    const text = document.createElement("div");
    const label = document.createElement("div");
    label.className = "demo-check-label";
    label.textContent = check.label;
    const detail = document.createElement("div");
    detail.className = "demo-check-detail";
    detail.textContent = check.detail;
    text.append(label, detail);
    item.append(icon, text);
    list.appendChild(item);
  }
  body.appendChild(list);

  const tip = document.createElement("p");
  tip.className = "demo-tip";
  tip.textContent =
    "Tip: run `hivefield --doctor` any time for the full diagnostics blob, or close this window and explore the Todo.txt pane.";
  body.appendChild(tip);
  modal.appendChild(body);

  const footer = document.createElement("div");
  footer.className = "settings-footer";
  const done = document.createElement("button");
  done.type = "button";
  done.className = "settings-done";
  done.textContent = "Explore the demo";
  footer.appendChild(done);
  modal.appendChild(footer);

  const hide = () => backdrop.remove();
  closeBtn.addEventListener("click", hide);
  done.addEventListener("click", hide);
  backdrop.addEventListener("mousedown", (event) => {
    if (event.target === backdrop) hide();
  });
  backdrop.addEventListener("keydown", (event) => {
    if (event.key === "Escape") hide();
  });

  backdrop.appendChild(modal);
  document.body.appendChild(backdrop);
  done.focus();
}
