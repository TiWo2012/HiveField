import { awarenessFor } from "../agent-awareness";
import { isKnownModeAll, modeIconAll, modeLabelAll } from "../agents";
import { customs, DEFAULT_MODE, type Mode } from "../modes";
import { killParkedSession, shortLabel } from "../sessions";
import {
  getApi,
  isPanelActive,
  panelStatus,
  panelToSession,
  parkedKeyFor,
  parkedSessions,
  sessions,
} from "../state";
import { INDICATOR_ACTIVITY, INDICATOR_DONE, INDICATOR_PREFIX_RE } from "../titles";

import { sidebarState } from "./state";
import { switchToWorkspace } from "./workspaces";

/** Status glyph for a sidebar session row (active / waiting / busy / done). */
function sessionStatusGlyph(panelId: string): { glyph: string; cls: string } {
  const st = panelStatus.get(panelId);
  const indicator = st?.indicator ?? "";
  const activity = awarenessFor(panelId)?.activity;
  if (isPanelActive(panelId)) return { glyph: "▮", cls: "active" };
  // Awareness is more specific than the quiet-window indicator: a prompt
  // that needs an answer wins over a generic ✓.
  if (activity === "waiting") return { glyph: "✋", cls: "waiting" };
  if (activity === "working") return { glyph: "●", cls: "activity" };
  if (indicator === INDICATOR_ACTIVITY) return { glyph: "●", cls: "activity" };
  if (indicator === INDICATOR_DONE) return { glyph: "✓", cls: "done" };
  return { glyph: "", cls: "" };
}

/**
 * Coalesce sidebar refreshes to at most one per animation frame.
 *
 * Output bursts from several terminals can change titles/indicators many
 * times in a single frame. Rebuilding the Running list for each change made
 * the UI stutter with ten sessions all producing output, when one rebuild per
 * frame shows exactly the same result. The hook stays fire-and-forget; callers
 * never read the DOM back synchronously.
 */
let sidebarRefreshQueued = false;

export function refreshSidebarRunning(): void {
  if (sidebarRefreshQueued) return;
  if (typeof requestAnimationFrame !== "function") {
    renderSidebarRunning();
    return;
  }
  sidebarRefreshQueued = true;
  requestAnimationFrame(() => {
    sidebarRefreshQueued = false;
    renderSidebarRunning();
  });
}

/**
 * Rebuild the "Running" sidebar list from the live dockview layout. The list
 * is small, so it's fine to re-render on every title/indicator/active-panel
 * change (renderTitle/setIndicator and the panel lifecycle hooks keep it in
 * sync). Newest session first.
 */
function renderSidebarRunning(): void {
  if (!sidebarState.runningEl) return;
  sidebarState.runningEl.replaceChildren();

  const panels = getApi()?.panels ?? [];
  if (panels.length === 0 && parkedSessions.size === 0) {
    const empty = document.createElement("div");
    empty.className = "sidebar-empty";
    empty.textContent = "No sessions — drag one in above";
    sidebarState.runningEl.appendChild(empty);
    return;
  }

  for (const panel of [...panels].reverse()) {
    const params = panel.api.getParameters() as Record<string, unknown>;
    const mode: Mode =
      typeof params.mode === "string" && isKnownModeAll(params.mode, customs())
        ? params.mode
        : DEFAULT_MODE;
    const sessionId = panelToSession.get(panel.id);
    const entry = sessionId !== undefined ? sessions.get(sessionId) : undefined;
    const cwd = entry?.cwd ?? (typeof params.cwd === "string" ? params.cwd : undefined);
    const { glyph, cls } = sessionStatusGlyph(panel.id);

    const item = document.createElement("div");
    item.className = "sidebar-session";
    item.dataset.mode = mode;
    if (cls === "active") item.classList.add("active");
    item.title = (panel.title ?? "") + (cwd ? ` — ${cwd}` : "");

    const icon = document.createElement("span");
    icon.className = "sidebar-session-icon";
    icon.textContent = modeIconAll(mode, customs());
    item.appendChild(icon);

    const body = document.createElement("div");
    body.className = "sidebar-session-body";

    // The tab title carries the ●/✓ indicator prefix; our own status glyph
    // shows it, so strip it here to avoid double-indicating.
    const label = document.createElement("div");
    label.className = "sidebar-session-title";
    label.textContent = (panel.title ?? "").replace(INDICATOR_PREFIX_RE, "");
    body.appendChild(label);

    if (cwd) {
      const dir = document.createElement("div");
      dir.className = "sidebar-session-cwd";
      dir.textContent = shortLabel(cwd);
      dir.title = cwd;
      body.appendChild(dir);
    }
    item.appendChild(body);

    const status = document.createElement("span");
    status.className = `sidebar-session-status${cls ? ` ${cls}` : ""}`;
    status.textContent = glyph;
    item.appendChild(status);

    // Click focuses the pane and its terminal.
    item.addEventListener("click", () => {
      panel.api.setActive();
      const sid = panelToSession.get(panel.id);
      const e = sid !== undefined ? sessions.get(sid) : undefined;
      e?.terminal.focus();
    });

    // Hover-only ✕ closes the session (same as Ctrl+Shift+W on its tab).
    const close = document.createElement("button");
    close.className = "sidebar-session-close";
    close.type = "button";
    close.textContent = "×";
    close.addEventListener("click", (e) => {
      e.stopPropagation();
      panel.api.close();
    });
    item.appendChild(close);

    sidebarState.runningEl.appendChild(item);
  }

  // Background sessions: parked when their workspace was left, still running.
  // Clicking one jumps back to the workspace slot it belongs to; ✕ kills it.
  for (const [sessionId, parked] of parkedSessions) {
    const entry = sessions.get(sessionId);
    if (!entry) continue;
    const parkedKey = parkedKeyFor(sessionId);
    const st = panelStatus.get(parkedKey);
    const baseTitle = st?.baseTitle ?? entry.panel?.title ?? modeLabelAll(entry.mode, customs());
    const { glyph, cls } = sessionStatusGlyph(parkedKey);

    const item = document.createElement("div");
    item.className = "sidebar-session background";
    item.dataset.mode = entry.mode;
    item.title =
      `${baseTitle} — running in the background (workspace ${parked.slot})` +
      (entry.cwd ? ` — ${entry.cwd}` : "");

    const icon = document.createElement("span");
    icon.className = "sidebar-session-icon";
    icon.textContent = modeIconAll(entry.mode, customs());
    item.appendChild(icon);

    const body = document.createElement("div");
    body.className = "sidebar-session-body";

    const label = document.createElement("div");
    label.className = "sidebar-session-title";
    label.textContent = baseTitle.replace(INDICATOR_PREFIX_RE, "");
    body.appendChild(label);

    if (entry.cwd) {
      const dir = document.createElement("div");
      dir.className = "sidebar-session-cwd";
      dir.textContent = shortLabel(entry.cwd);
      dir.title = entry.cwd;
      body.appendChild(dir);
    }
    item.appendChild(body);

    const status = document.createElement("span");
    status.className = `sidebar-session-status${cls ? ` ${cls}` : " background"}`;
    status.textContent = glyph || "◌";
    status.title = `Background session (workspace ${parked.slot})`;
    item.appendChild(status);

    // Click jumps back to the workspace slot this session belongs to.
    item.addEventListener("click", () => switchToWorkspace(parked.slot));

    // Hover-only ✕ kills the background session.
    const close = document.createElement("button");
    close.className = "sidebar-session-close";
    close.type = "button";
    close.textContent = "×";
    close.title = "Kill background session";
    close.addEventListener("click", (e) => {
      e.stopPropagation();
      killParkedSession(sessionId);
    });
    item.appendChild(close);

    sidebarState.runningEl.appendChild(item);
  }
}
