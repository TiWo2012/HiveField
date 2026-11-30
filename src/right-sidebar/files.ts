import { invoke } from "@tauri-apps/api/core";

import { shellQuote } from "../file-drop";
import { getApi, panelToSession } from "../state";

import { el, setMessage } from "./dom";
import { rs } from "./state";
import type { FileEntry } from "./types";

/* ---------------------------------------------------------------------------
 * File explorer
 * --------------------------------------------------------------------------- */

/**
 * In-flight directory loads, keyed by path. Every caller that needs a
 * directory awaits the same promise, so a second request while the first is
 * still running still re-renders once the results arrive instead of resolving
 * immediately against an empty cache (which left newly expanded folders stuck
 * on "Loading…").
 */
const inFlightLoads = new Map<string, Promise<void>>();

function loadDir(path: string): Promise<void> {
  const pending = inFlightLoads.get(path);
  if (pending) return pending;
  const task = (async () => {
    rs.fileLoading.add(path);
    try {
      const entries = await invoke<FileEntry[]>("file_list", { path });
      rs.fileCache.set(path, entries);
    } catch (err) {
      rs.fileCache.set(path, []);
      setMessage(String(err), "error");
    } finally {
      rs.fileLoading.delete(path);
    }
  })().finally(() => inFlightLoads.delete(path));
  inFlightLoads.set(path, task);
  return task;
}

export async function refreshFileTree(force = false): Promise<void> {
  if (!rs.filesEl) return;
  if (rs.fileRoot === undefined) {
    try {
      rs.fileRoot = await invoke<string>("workspace_cwd");
    } catch {
      rs.filesEl.replaceChildren(el("div", "rs-empty", "Workspace unavailable"));
      return;
    }
  }
  if (force) {
    rs.fileCache.clear();
    rs.fileLoading.clear();
  }
  if (rs.fileRoot === undefined) return;
  const root = rs.fileRoot;
  rs.expandedDirs.add(root);
  await loadDir(root);
  renderFileTree();
}

export function renderFileTree(): void {
  if (!rs.filesEl || rs.fileRoot === undefined) return;
  rs.filesEl.replaceChildren();
  const rootName = rs.fileRoot.split(/[\\/]/).filter(Boolean).pop() ?? rs.fileRoot;
  rs.filesEl.appendChild(fileRow(rootName, rs.fileRoot, true, 0));
  renderChildren(rs.fileRoot, 1);
}

function renderChildren(dir: string, depth: number): void {
  if (!rs.filesEl || !rs.expandedDirs.has(dir)) return;
  const entries = rs.fileCache.get(dir);
  if (!entries) {
    const loading = el("div", "rs-empty", "Loading…");
    loading.style.paddingLeft = `${depth * 12 + 8}px`;
    rs.filesEl.appendChild(loading);
    void loadDir(dir).then(() => renderFileTree());
    return;
  }
  for (const entry of entries) {
    if (entry.hidden && !rs.showHiddenFiles) continue;
    rs.filesEl.appendChild(fileRow(entry.name, entry.path, entry.isDir, depth, entry));
    if (entry.isDir) renderChildren(entry.path, depth + 1);
  }
}

function fileRow(
  name: string,
  path: string,
  isDir: boolean,
  depth: number,
  entry?: FileEntry,
): HTMLElement {
  const row = el("div", `rs-file-row${isDir ? " dir" : ""}`);
  row.style.paddingLeft = `${depth * 12 + 6}px`;
  row.title = path;
  if (entry?.hidden) row.classList.add("hidden-file");
  if (entry?.isSymlink) row.classList.add("symlink");

  const expanded = rs.expandedDirs.has(path);
  row.append(el("span", "rs-file-caret", isDir ? (expanded ? "▾" : "▸") : ""));
  row.append(el("span", "rs-file-icon", isDir ? "▦" : fileGlyph(name)));
  row.append(el("span", "rs-file-label", name));

  row.addEventListener("click", () => {
    if (isDir) {
      if (rs.expandedDirs.has(path)) rs.expandedDirs.delete(path);
      else rs.expandedDirs.add(path);
      if (!rs.fileCache.has(path)) void loadDir(path);
      renderFileTree();
      return;
    }
    insertPath(path);
  });
  return row;
}

function fileGlyph(name: string): string {
  const ext = name.includes(".") ? name.split(".").pop()?.toLowerCase() : "";
  switch (ext) {
    case "rs":
      return "◆";
    case "ts":
    case "tsx":
    case "js":
    case "jsx":
      return "◈";
    case "json":
    case "toml":
    case "yaml":
    case "yml":
      return "⚙";
    case "md":
      return "✎";
    case "css":
      return "◐";
    case "png":
    case "jpg":
    case "jpeg":
    case "svg":
    case "gif":
      return "▣";
    default:
      return "·";
  }
}

function insertPath(path: string): void {
  const panel = getApi()?.activePanel;
  const sessionId = panel ? panelToSession.get(panel.id) : undefined;
  if (sessionId === undefined) {
    setMessage("Open a terminal session first", "error");
    return;
  }
  invoke("pty_write", { sessionId, data: shellQuote(path) })
    .then(() => setMessage(`Inserted ${path}`, "ok"))
    .catch((err) => setMessage(String(err), "error"));
}
