/**
 * Floating command-block navigator over the terminal workspace.
 *
 * A compact list of the active pane's commands (newest first) with one-click
 * jump, rerun, and copy-output actions. It is deliberately an overlay rather
 * than inline decorations: it works with the DOM renderer, keeps the terminal
 * untouched, and gives keyboard users a single list to walk with the
 * previous/next-block shortcuts.
 */

import { invoke } from "@tauri-apps/api/core";

import {
  adjacentBlock,
  blockOutput,
  blocksFor,
  type CommandBlock,
  lastFailure,
  subscribeBlocks,
} from "./blocks";
import { copyText } from "./clipboard";
import { activeSessionEntry } from "./sessions";
import type { SessionEntry } from "./state";
import { terminalSessions } from "./state";
import { setFollowing } from "./terminal";

export interface BlocksUiContext {
  /** Element the floating panel is attached to (the terminal workspace). */
  container: HTMLElement;
}

let panel: HTMLElement | null = null;
let listEl: HTMLElement | null = null;
let emptyEl: HTMLElement | null = null;
let countEl: HTMLElement | null = null;
let failureBtn: HTMLButtonElement | null = null;
let open = false;
let unsubscribe: (() => void) | null = null;
let renderQueued = false;

/** Find the session entry backing the active panel, if it is a terminal. */
function activeEntry(): SessionEntry | undefined {
  return activeSessionEntry();
}

function formatDuration(block: CommandBlock): string {
  const end = block.endedAt ?? Date.now();
  const ms = Math.max(0, end - block.startedAt);
  if (ms < 1000) return `${ms}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 1 : 0)}s`;
  const minutes = Math.floor(ms / 60_000);
  const seconds = Math.round((ms % 60_000) / 1000);
  return `${minutes}m ${seconds}s`;
}

function statusClass(block: CommandBlock): string {
  if (block.running) return "running";
  if (block.failed) return "failed";
  return "ok";
}

function statusTitle(block: CommandBlock): string {
  if (block.running) return "Running";
  if (block.exitCode !== undefined) return `Exit code ${block.exitCode}`;
  return block.failed ? "Failed (detected from output)" : "Finished";
}

function jumpToBlock(entry: SessionEntry, block: CommandBlock): void {
  if (block.start.isDisposed) return;
  setFollowing(entry.terminal, false);
  entry.terminal.scrollToLine(Math.max(0, block.start.line));
  entry.terminal.focus();
}

function rerunBlock(entry: SessionEntry, block: CommandBlock): void {
  const command = block.command.trim();
  if (!command) return;
  const sessionId = terminalSessions.get(entry.terminal);
  if (sessionId === undefined) return;
  invoke("pty_write", { sessionId, data: `${command}\r` }).catch((err) =>
    console.error("failed to rerun command block", err),
  );
  setFollowing(entry.terminal, true);
  entry.terminal.scrollToBottom();
  entry.terminal.focus();
}

async function copyOutput(entry: SessionEntry, block: CommandBlock): Promise<string> {
  const text = blockOutput(entry.terminal, block);
  if (!text) return "";
  await copyText(text);
  return text;
}

function actionButton(label: string, title: string, onClick: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "block-action";
  button.textContent = label;
  button.title = title;
  button.addEventListener("click", (event) => {
    event.stopPropagation();
    onClick();
  });
  return button;
}

function renderRow(entry: SessionEntry, block: CommandBlock): HTMLElement {
  const row = document.createElement("div");
  row.className = `block-row ${statusClass(block)}`;
  row.dataset.blockId = String(block.id);
  row.tabIndex = 0;
  row.setAttribute("role", "button");
  row.title = "Jump to this command";
  row.addEventListener("click", () => jumpToBlock(entry, block));
  row.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      jumpToBlock(entry, block);
    }
  });

  const status = document.createElement("span");
  status.className = "block-status";
  status.textContent = block.running ? "◌" : block.failed ? "✕" : "✓";
  status.title = statusTitle(block);

  const main = document.createElement("div");
  main.className = "block-main";

  const command = document.createElement("div");
  command.className = "block-command";
  command.textContent = block.command || "(no command)";
  command.title = block.command;

  const meta = document.createElement("div");
  meta.className = "block-meta";
  const details = [`#${block.id}`, formatDuration(block)];
  if (block.exitCode !== undefined) details.push(`exit ${block.exitCode}`);
  else if (block.running) details.push("running");
  else if (block.failed) details.push("failed");
  meta.textContent = details.join(" · ");

  main.append(command, meta);

  const actions = document.createElement("div");
  actions.className = "block-actions";
  actions.append(
    actionButton("⤓", "Jump to block", () => jumpToBlock(entry, block)),
    actionButton("↺", "Rerun command", () => rerunBlock(entry, block)),
    actionButton("⧉", "Copy output", () => {
      void copyOutput(entry, block)
        .then((text) => {
          if (!text) return;
          const buttons = actions.querySelectorAll<HTMLButtonElement>(".block-action");
          const copy = buttons[2];
          if (!copy) return;
          copy.textContent = "✓";
          setTimeout(() => {
            copy.textContent = "⧉";
          }, 1200);
        })
        .catch((err) => console.error("failed to copy command block output", err));
    }),
  );

  row.append(status, main, actions);
  return row;
}

function render(): void {
  renderQueued = false;
  if (!open || !listEl) return;
  const entry = activeEntry();
  const blocks = entry ? blocksFor(entry.terminal).blocks : [];
  const visible = blocks.slice(-200).reverse();

  if (countEl) countEl.textContent = blocks.length > 0 ? String(blocks.length) : "";
  if (failureBtn) failureBtn.disabled = !lastFailure(blocks);

  listEl.replaceChildren();
  for (const block of visible) {
    if (entry) listEl.appendChild(renderRow(entry, block));
  }
  if (emptyEl) emptyEl.hidden = visible.length > 0;
}

function scheduleRender(): void {
  if (renderQueued || !open) return;
  renderQueued = true;
  requestAnimationFrame(render);
}

export function openBlocks(): void {
  if (!panel) return;
  // Never stack over the settings modal or command palette.
  if (document.querySelector(".settings-backdrop")) return;
  const palette = document.querySelector<HTMLElement>(".palette-backdrop");
  if (palette && !palette.hidden) return;
  open = true;
  panel.hidden = false;
  render();
}

export function closeBlocks(): void {
  if (!open || !panel) return;
  open = false;
  panel.hidden = true;
  activeEntry()?.terminal.focus();
}

export function toggleBlocks(): void {
  if (open) closeBlocks();
  else openBlocks();
}

export function isBlocksOpen(): boolean {
  return open;
}

/** Re-render the open panel (e.g. after the active pane changes). */
export function refreshBlocks(): void {
  scheduleRender();
}

/** Jump to the most recent failed block. Returns false when there is none. */
export function jumpToLastFailure(): boolean {
  const entry = activeEntry();
  if (!entry) return false;
  const failure = lastFailure(blocksFor(entry.terminal).blocks);
  if (!failure) return false;
  jumpToBlock(entry, failure);
  return true;
}

/** Walk the active terminal's blocks (previous/next relative to the viewport). */
export function jumpToAdjacentBlock(direction: -1 | 1): boolean {
  const entry = activeEntry();
  if (!entry) return false;
  const viewportTop = entry.terminal.buffer.active.viewportY;
  const target = adjacentBlock(blocksFor(entry.terminal).blocks, viewportTop, direction);
  if (!target) return false;
  jumpToBlock(entry, target);
  return true;
}

export function initBlocksUi(ctx: BlocksUiContext): void {
  panel = document.createElement("div");
  panel.className = "blocks-panel";
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-label", "Command blocks");
  panel.hidden = true;

  const header = document.createElement("div");
  header.className = "blocks-header";

  const title = document.createElement("span");
  title.className = "blocks-title";
  title.textContent = "Command blocks";

  countEl = document.createElement("span");
  countEl.className = "blocks-count";

  failureBtn = document.createElement("button");
  failureBtn.type = "button";
  failureBtn.className = "blocks-failure";
  failureBtn.textContent = "⚠ Jump to failure";
  failureBtn.title = "Jump to the most recent failed command";
  failureBtn.addEventListener("click", () => jumpToLastFailure());

  const closeBtn = document.createElement("button");
  closeBtn.type = "button";
  closeBtn.className = "blocks-close";
  closeBtn.textContent = "✕";
  closeBtn.title = "Close command blocks (Esc)";
  closeBtn.setAttribute("aria-label", "Close command blocks");
  closeBtn.addEventListener("click", () => closeBlocks());

  header.append(title, countEl, failureBtn, closeBtn);

  listEl = document.createElement("div");
  listEl.className = "blocks-list";
  listEl.setAttribute("role", "list");

  emptyEl = document.createElement("div");
  emptyEl.className = "blocks-empty";
  emptyEl.textContent = "Run a command to see it here.";
  emptyEl.hidden = true;

  panel.append(header, emptyEl, listEl);
  ctx.container.appendChild(panel);

  unsubscribe = subscribeBlocks(scheduleRender);

  // Esc closes the panel. Capture phase so it does not also reach the shell
  // while the panel is open.
  window.addEventListener(
    "keydown",
    (event) => {
      if (open && event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeBlocks();
      }
    },
    true,
  );
}

/** Tear down the panel (tests / hot reload). */
export function disposeBlocksUi(): void {
  unsubscribe?.();
  unsubscribe = null;
  panel?.remove();
  panel = null;
  listEl = null;
  emptyEl = null;
  countEl = null;
  failureBtn = null;
  open = false;
}
