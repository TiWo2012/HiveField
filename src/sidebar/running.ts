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
 * A row's rendered state. Rows are keyed by panel/session so a title or
 * indicator change can update just that row instead of rebuilding the list.
 * That matters while several agents stream output: `renderTitle` fires on
 * every changed tab title, and recreating every row (plus its click handlers)
 * each frame was far more expensive than the text update itself.
 */
interface RunningRowModel {
  key: string;
  kind: "live" | "background";
  mode: Mode;
  title: string;
  cwd?: string;
  glyph: string;
  statusClass: string;
  active: boolean;
  tooltip: string;
  statusTitle?: string;
  closeTitle?: string;
  onClick: () => void;
  onClose: () => void;
}

interface RunningRowRecord {
  key: string;
  sig: string;
  el: HTMLDivElement;
  icon: HTMLSpanElement;
  body: HTMLDivElement;
  title: HTMLDivElement;
  cwd: HTMLDivElement | null;
  status: HTMLSpanElement;
  close: HTMLButtonElement;
}

const runningRows = new Map<string, RunningRowRecord>();
const rowActions = new Map<string, RunningRowModel>();
let rowsContainer: HTMLElement | null = null;
let emptyEl: HTMLDivElement | null = null;

function rowSignature(row: RunningRowModel): string {
  return [
    row.kind,
    row.mode,
    row.title,
    row.cwd ?? "",
    row.glyph,
    row.statusClass,
    row.active ? "1" : "0",
    row.tooltip,
    row.statusTitle ?? "",
    row.closeTitle ?? "",
  ].join("\u0000");
}

function createRow(row: RunningRowModel): RunningRowRecord {
  const el = document.createElement("div");
  el.className = "sidebar-session";

  const icon = document.createElement("span");
  icon.className = "sidebar-session-icon";
  el.appendChild(icon);

  const body = document.createElement("div");
  body.className = "sidebar-session-body";
  const title = document.createElement("div");
  title.className = "sidebar-session-title";
  body.appendChild(title);
  el.appendChild(body);

  const status = document.createElement("span");
  status.className = "sidebar-session-status";
  el.appendChild(status);

  // Hover-only ✕ closes the session (same as Ctrl+Shift+W on its tab) or kills
  // a background one. The handler stays attached for the row's lifetime and
  // looks up the current model, so reusing rows can't leave a stale closure.
  const close = document.createElement("button");
  close.className = "sidebar-session-close";
  close.type = "button";
  close.textContent = "×";
  close.addEventListener("click", (e) => {
    e.stopPropagation();
    rowActions.get(el.dataset.rowKey ?? "")?.onClose();
  });
  el.appendChild(close);

  el.addEventListener("click", () => rowActions.get(el.dataset.rowKey ?? "")?.onClick());

  const record: RunningRowRecord = {
    key: row.key,
    sig: "",
    el,
    icon,
    body,
    title,
    cwd: null,
    status,
    close,
  };
  updateRow(record, row);
  return record;
}

function updateRow(record: RunningRowRecord, row: RunningRowModel): void {
  const sig = rowSignature(row);
  if (record.sig === sig) return;
  record.sig = sig;
  record.key = row.key;
  record.el.dataset.rowKey = row.key;
  record.el.className = `sidebar-session${row.kind === "background" ? " background" : ""}${
    row.active ? " active" : ""
  }`;
  record.el.dataset.mode = row.mode;
  record.el.title = row.tooltip;

  record.icon.textContent = modeIconAll(row.mode, customs());
  record.title.textContent = row.title;

  if (row.cwd) {
    if (!record.cwd) {
      record.cwd = document.createElement("div");
      record.cwd.className = "sidebar-session-cwd";
      record.body.appendChild(record.cwd);
    }
    record.cwd.textContent = shortLabel(row.cwd);
    record.cwd.title = row.cwd;
  } else if (record.cwd) {
    record.cwd.remove();
    record.cwd = null;
  }

  record.status.className = `sidebar-session-status${row.statusClass}`;
  record.status.textContent = row.glyph;
  record.status.title = row.statusTitle ?? "";
  record.close.title = row.closeTitle ?? "";
}

/**
 * Reconcile the "Running" sidebar list with the live dockview layout.
 *
 * The rows are keyed by panel id / parked session id: unchanged rows are left
 * alone, changed rows are patched in place, and only rows that appear or
 * disappear are created/removed. Newest session first.
 */
function renderSidebarRunning(): void {
  const container = sidebarState.runningEl;
  if (!container) return;

  // `buildSidebar` replaces the container; drop records tied to the old one.
  if (rowsContainer !== container) {
    runningRows.clear();
    rowActions.clear();
    rowsContainer = container;
    emptyEl = null;
  }

  const models: RunningRowModel[] = [];
  const panels = getApi()?.panels ?? [];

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

    models.push({
      key: `panel:${panel.id}`,
      kind: "live",
      mode,
      // The tab title carries the indicator prefix; our own status glyph
      // shows it, so strip it here to avoid double-indicating.
      title: (panel.title ?? "").replace(INDICATOR_PREFIX_RE, ""),
      cwd,
      glyph,
      statusClass: cls ? ` ${cls}` : "",
      active: cls === "active",
      tooltip: (panel.title ?? "") + (cwd ? ` — ${cwd}` : ""),
      onClick: () => {
        panel.api.setActive();
        const sid = panelToSession.get(panel.id);
        const e = sid !== undefined ? sessions.get(sid) : undefined;
        e?.terminal.focus();
      },
      onClose: () => panel.api.close(),
    });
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

    models.push({
      key: `parked:${sessionId}`,
      kind: "background",
      mode: entry.mode,
      title: baseTitle.replace(INDICATOR_PREFIX_RE, ""),
      cwd: entry.cwd,
      glyph: glyph || "◌",
      statusClass: cls ? ` ${cls}` : " background",
      active: false,
      tooltip:
        `${baseTitle} — running in the background (workspace ${parked.slot})` +
        (entry.cwd ? ` — ${entry.cwd}` : ""),
      statusTitle: `Background session (workspace ${parked.slot})`,
      closeTitle: "Kill background session",
      onClick: () => switchToWorkspace(parked.slot),
      onClose: () => killParkedSession(sessionId),
    });
  }

  rowActions.clear();
  for (const row of models) rowActions.set(row.key, row);

  if (models.length === 0) {
    if (emptyEl?.parentElement === container) return;
    for (const record of runningRows.values()) record.el.remove();
    runningRows.clear();
    emptyEl = document.createElement("div");
    emptyEl.className = "sidebar-empty";
    emptyEl.textContent = "No sessions — drag one in above";
    container.appendChild(emptyEl);
    return;
  }

  emptyEl?.remove();
  emptyEl = null;

  // Remove disappeared rows first so they can't offset the ordering below.
  const keys = new Set(models.map((row) => row.key));
  for (const [key, record] of runningRows) {
    if (!keys.has(key)) {
      record.el.remove();
      runningRows.delete(key);
    }
  }

  models.forEach((row, index) => {
    let record = runningRows.get(row.key);
    if (!record) {
      record = createRow(row);
      runningRows.set(row.key, record);
    } else {
      updateRow(record, row);
    }
    // Move reused rows into place only when the order actually changed.
    const current = container.children[index] ?? null;
    if (current !== record.el) container.insertBefore(record.el, current);
  });
}
