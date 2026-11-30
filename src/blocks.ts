/**
 * Command blocks: prompt-boundary detection that turns the terminal's
 * scrollback into addressable units (command, output, exit status, duration).
 *
 * Boundaries come from OSC 133 shell-integration markers when the shell emits
 * them (A = prompt start, B = prompt end, C = output start, D = done with an
 * optional exit code). Plain shells without integration fall back to the
 * submitted input line, which still gives navigable command/output ranges.
 *
 * Buffer positions are anchored with xterm `IMarker`s rather than line
 * numbers: markers are updated automatically when the scrollback is trimmed
 * or reflowed by a resize, so a block keeps pointing at the same text.
 */

import type { IMarker, Terminal } from "@xterm/xterm";

import type { ShellMarker } from "./input-line";

/** How many commands one terminal remembers (oldest markers are disposed). */
const MAX_BLOCKS = 500;

/** Where a block's boundaries came from. */
export type BlockSource = "osc133" | "input";

/** One command in a terminal's scrollback. */
export interface CommandBlock {
  /** Monotonic per-terminal id, shown in the blocks panel. */
  id: number;
  /** The command line (from the buffer when OSC 133 is available). */
  command: string;
  /** Marker at the prompt / command start (the first line of the block). */
  start: IMarker;
  /** Marker at the first output line, when one was observed. */
  output?: IMarker;
  /** Marker at the last output line; absent while the command runs. */
  end?: IMarker;
  /** Process exit code from `OSC 133;D;<code>` when the shell reports it. */
  exitCode?: number;
  /** Wall-clock start/end, for the duration shown in the UI. */
  startedAt: number;
  endedAt?: number;
  /** True until the next prompt (or the D marker) arrives. */
  running: boolean;
  source: BlockSource;
  /** Non-zero exit code, or a conservative output heuristic in fallback mode. */
  failed: boolean;
}

/** Strip control characters from a command line before showing it in the UI. */
export function cleanCommand(raw: string): string {
  return raw
    .replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f]/g, "")
    .trim()
    .slice(0, 300);
}

/** Parse the optional exit code out of an `OSC 133;D;<code>` payload. */
export function parseExitCode(payload: string | undefined): number | undefined {
  if (!payload) return undefined;
  const match = /^\s*(-?\d+)/.exec(payload);
  if (!match) return undefined;
  const code = Number.parseInt(match[1], 10);
  return Number.isFinite(code) ? code : undefined;
}

/**
 * Conservative failure heuristic for shells that do not report an exit code.
 * Only unmistakable error signatures count, so "jump to failure" does not
 * light up on every command that happens to print "error" in prose.
 */
const FAILURE_PATTERN =
  /command not found|No such file or directory|Permission denied|Traceback \(most recent call last\)|npm ERR!|(?:^|\n)\s*(?:error|fatal|panic|failed)\b|error\[E\d+\]/i;

export function looksLikeFailure(output: string): boolean {
  return FAILURE_PATTERN.test(output);
}

/**
 * The exact text between a block's output marker and its end marker. While a
 * command is still running the end is the cursor line, so the caller sees the
 * output produced so far.
 */
export function blockOutput(terminal: Terminal, block: CommandBlock): string {
  const buffer = terminal.buffer.active;
  const start =
    block.output && !block.output.isDisposed
      ? block.output.line
      : block.start.isDisposed
        ? -1
        : block.start.line + 1;
  if (start < 0) return "";
  const end = block.end && !block.end.isDisposed ? block.end.line : buffer.baseY + buffer.cursorY;
  if (end < start) return "";

  const lines: string[] = [];
  for (let y = start; y <= end; y++) {
    const line = buffer.getLine(y);
    lines.push(line ? line.translateToString(true) : "");
  }
  // Output parsers almost always end with a newline; trailing blank lines are
  // noise when the text is copied or pasted into another command.
  while (lines.length > 0 && lines[lines.length - 1].trim() === "") lines.pop();
  return lines.join("\n");
}

/**
 * Per-terminal block tracker. Active boundaries are kept as markers so a
 * resize between markers does not shift them.
 */
export class BlockTracker {
  readonly blocks: CommandBlock[] = [];

  private readonly terminal: Terminal;
  private nextId = 1;
  /** True once this terminal has seen any OSC 133 marker (disables fallback). */
  private sawOsc133 = false;
  private promptStart?: IMarker;
  private commandStart?: { marker: IMarker; column: number };
  private pendingInput = "";
  private active?: CommandBlock;

  constructor(terminal: Terminal) {
    this.terminal = terminal;
  }

  /** Whether shell integration is driving this terminal's boundaries. */
  get usesShellIntegration(): boolean {
    return this.sawOsc133;
  }

  /** Record an OSC 133 marker in the order it appeared in the output. */
  handleMarker(marker: ShellMarker): void {
    this.sawOsc133 = true;
    switch (marker.type) {
      case "A":
        // A previous command with no D marker (e.g. the shell was killed) is
        // over; its last output line is the one before the new prompt.
        this.finishActive(-1);
        this.disposePendingMarkers();
        this.promptStart = this.anchor();
        this.pendingInput = "";
        break;
      case "B":
        this.disposeCommandStart();
        if (!this.promptStart) this.promptStart = this.anchor();
        this.commandStart = {
          marker: this.anchor(),
          column: Math.max(0, this.terminal.buffer.active.cursorX),
        };
        break;
      case "C":
        this.startOscBlock(marker.payload);
        break;
      case "D": {
        const exitCode = parseExitCode(marker.payload);
        // Some shells emit D without C (e.g. a prompt that never ran a
        // command); materialise the block so it is still navigable.
        if (!this.active) this.startOscBlock();
        this.finishActive(0, exitCode);
        this.disposePendingMarkers();
        break;
      }
    }
    notifyBlocksChanged();
  }

  /**
   * Fallback boundary detection for shells without OSC 133: every submitted
   * input line starts a command, and the next submit ends the previous one.
   * Alternate-screen programs (vim, less, full-screen TUIs) are ignored so
   * their keystrokes never create phantom blocks.
   */
  submitInput(line: string): void {
    if (this.sawOsc133) return;
    const buffer = this.terminal.buffer.active;
    if (buffer.type === "alternate") return;

    // The Enter that submits this line also ends the previous command: its
    // output stops on the line above the new command line.
    this.finishActive(-1);
    const command = cleanCommand(line);
    if (!command) return;

    const block: CommandBlock = {
      id: this.nextId++,
      command,
      start: this.anchor(),
      // The command echo/newline lands on the next line, which tracks reflow
      // just like the start marker.
      output: this.anchor(1),
      startedAt: Date.now(),
      running: true,
      source: "input",
      failed: false,
    };
    this.push(block);
    this.active = block;
    notifyBlocksChanged();
  }

  /** Disposed terminals must not keep markers or listeners alive. */
  dispose(): void {
    this.finishActive(0);
    this.disposePendingMarkers();
    for (const block of this.blocks) disposeBlock(block);
    this.blocks.length = 0;
  }

  private startOscBlock(payload?: string): void {
    // A second C without a D means the previous command never reported its
    // end; close it just before this new output.
    this.finishActive(-1);

    const start = this.promptStart ?? this.commandStart?.marker ?? this.anchor();
    this.promptStart = undefined; // ownership transferred (or unused)
    const command =
      cleanCommand(this.commandText()) ||
      cleanCommand(this.pendingInput) ||
      cleanCommand(payload ?? "");
    const commandMarker = this.commandStart?.marker;
    this.commandStart = undefined;
    if (commandMarker && commandMarker !== start) commandMarker.dispose();

    const block: CommandBlock = {
      id: this.nextId++,
      command,
      start,
      output: this.anchor(),
      startedAt: Date.now(),
      running: true,
      source: "osc133",
      failed: false,
    };
    this.push(block);
    this.active = block;
    this.pendingInput = "";
  }

  private finishActive(offset: number, exitCode?: number): void {
    const block = this.active;
    if (!block) return;
    this.active = undefined;
    block.end = this.anchor(offset);
    block.running = false;
    block.endedAt = Date.now();
    if (exitCode !== undefined) block.exitCode = exitCode;
    // Fall back to an output signature only when the shell reports no status;
    // an explicit 0 must never be overridden by a scary-looking log line.
    block.failed =
      exitCode !== undefined ? exitCode !== 0 : looksLikeFailure(blockOutput(this.terminal, block));
  }

  /** Command text between the B marker and the current (C) cursor line. */
  private commandText(): string {
    const command = this.commandStart;
    if (!command) return "";
    const startLine = command.marker.line;
    if (startLine < 0) return "";
    const buffer = this.terminal.buffer.active;
    const endLine = buffer.baseY + buffer.cursorY;

    if (endLine <= startLine) {
      const line = buffer.getLine(startLine)?.translateToString(true) ?? "";
      return line.slice(command.column, Math.max(command.column, buffer.cursorX));
    }

    const lines: string[] = [];
    for (let y = startLine; y < endLine; y++) {
      let text = buffer.getLine(y)?.translateToString(true) ?? "";
      if (y === startLine && command.column > 0) text = text.slice(command.column);
      lines.push(text);
    }
    return lines.join("\n");
  }

  private anchor(offset = 0): IMarker {
    return this.terminal.registerMarker(offset);
  }

  private push(block: CommandBlock): void {
    this.blocks.push(block);
    while (this.blocks.length > MAX_BLOCKS) {
      const oldest = this.blocks.shift();
      if (oldest) disposeBlock(oldest);
    }
  }

  private disposeCommandStart(): void {
    this.commandStart?.marker.dispose();
    this.commandStart = undefined;
  }

  private disposePendingMarkers(): void {
    this.promptStart?.dispose();
    this.promptStart = undefined;
    this.disposeCommandStart();
  }
}

function disposeBlock(block: CommandBlock): void {
  block.start.dispose();
  block.output?.dispose();
  block.end?.dispose();
}

/** One tracker per terminal (created lazily on the first output/input). */
const trackers = new WeakMap<Terminal, BlockTracker>();

export function blocksFor(terminal: Terminal): BlockTracker {
  let tracker = trackers.get(terminal);
  if (!tracker) {
    tracker = new BlockTracker(terminal);
    trackers.set(terminal, tracker);
  }
  return tracker;
}

/* ---------------------------------------------------------------------------
 * Change notifications: the floating blocks panel re-renders when a block is
 * created/finished without polling the tracker.
 * ------------------------------------------------------------------------- */

const listeners = new Set<() => void>();

export function subscribeBlocks(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function notifyBlocksChanged(): void {
  for (const listener of listeners) listener();
}

/** Most recent failed block, if any (used by "jump to failure"). */
export function lastFailure(blocks: readonly CommandBlock[]): CommandBlock | undefined {
  for (let i = blocks.length - 1; i >= 0; i--) {
    if (blocks[i].failed) return blocks[i];
  }
  return undefined;
}

/**
 * The block before/after the current viewport top. "Previous" means an older
 * block (smaller line) and "next" a newer one, so repeated presses walk the
 * scrollback.
 */
export function adjacentBlock(
  blocks: readonly CommandBlock[],
  viewportTop: number,
  direction: -1 | 1,
): CommandBlock | undefined {
  let best: CommandBlock | undefined;
  for (const block of blocks) {
    if (block.start.isDisposed) continue;
    const line = block.start.line;
    if (direction < 0) {
      if (line < viewportTop && (!best || line > best.start.line)) best = block;
    } else if (line > viewportTop && (!best || line < best.start.line)) {
      best = block;
    }
  }
  return best;
}
