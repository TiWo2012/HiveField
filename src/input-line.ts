/**
 * Input-line title tracking and terminal-output parsing: turns the line a
 * user is typing into a pane title once it is submitted, and splits raw PTY
 * output into OSC 133 shell-integration markers + visible text (which drives
 * the tab activity/completion indicators).
 */

/** Maximum length of a pane title derived from a submitted input line. */
const MAX_PANE_TITLE_LEN = 60;

/**
 * Normalize a raw pane title: strip control characters, collapse whitespace,
 * trim, and truncate.
 */
export function sanitizeTitle(raw: string): string {
  let title = raw
    .replace(/[\x00-\x1f\x7f-\x9f]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (title.length > MAX_PANE_TITLE_LEN) {
    title = `${title.slice(0, MAX_PANE_TITLE_LEN - 1)}…`;
  }
  return title;
}

/**
 * Turn a submitted input line into a tab title.
 */
export function inputLineToTitle(line: string): string {
  return sanitizeTitle(line);
}

/** Escape-sequence state needed to tell typed chars from CSI/SS3/OSC sequences. */
export interface InputLineState {
  line: string;
  /** 0 = normal, 1 = just saw ESC, 2 = inside a CSI/SS3/OSC sequence. */
  escape: 0 | 1 | 2;
}

/**
 * Update the pending input line from incoming keystrokes. `onSubmit` fires
 * with the buffered line when it is submitted (Enter), then the buffer resets.
 */
export function trackInputLine(
  state: InputLineState,
  data: string,
  onSubmit: (line: string) => void,
): InputLineState {
  const chars = Array.from(data);
  let { line, escape: escapeState } = state;

  for (let i = 0; i < chars.length; i++) {
    const ch = chars[i];
    const code = ch.codePointAt(0)!;

    if (escapeState === 1) {
      // Just saw ESC: only CSI/OSC/SS3/DCS/APC/PM introducers continue.
      escapeState = [0x5b, 0x5d, 0x50, 0x5e, 0x5f, 0x4f].includes(code) ? 2 : 0;
      continue;
    }
    if (escapeState === 2) {
      // Inside a sequence: a final byte (0x40-0x7e) or BEL ends it.
      if (code === 0x07 || (code >= 0x40 && code <= 0x7e)) escapeState = 0;
      else if (code === 0x1b) escapeState = 1; // possible ST (ESC \)
      continue;
    }

    if (ch === "\x1b") {
      escapeState = 1;
    } else if (ch === "\r" || ch === "\n") {
      onSubmit(line);
      line = "";
    } else if (ch === "\x7f" || ch === "\x08") {
      // Backspace: drop the last code point (surrogate-safe).
      line = Array.from(line).slice(0, -1).join("");
    } else if (ch === "\x15") {
      // Ctrl+U: clear the whole line.
      line = "";
    } else if (ch === "\x17") {
      // Ctrl+W: delete the last word.
      line = line.replace(/\s*\S+\s*$/, "");
    } else if (ch < " ") {
      // Other control characters: not part of the input line.
    } else {
      line += ch;
    }
  }

  return { line, escape: escapeState };
}

/** A parsed OSC 133 shell-integration boundary marker. */
export interface ShellMarker {
  /** A = prompt start, B = prompt end, C = command output start, D = done. */
  type: "A" | "B" | "C" | "D";
  /** Marker payload (`D;0` -> `"0"`); may carry a command line or metadata. */
  payload?: string;
}

/** One ordered piece of a PTY chunk: visible text or a boundary marker. */
export type ShellSegment = { kind: "text"; text: string } | { kind: "marker"; marker: ShellMarker };

/** OSC 133 shell-integration marker regex (ESC ] 133 ; A/B/C/D [;payload] BEL|ST). */
const OSC133_RE = /\x1b\]133;([ABCD])(?:;([^\x07\x1b]*))?(?:\x07|\x1b\\)/g;

/**
 * Split a terminal output chunk into ordered shell-integration markers (OSC
 * 133) and the visible text around them. Callers that anchor command blocks
 * need the order: text before a marker must be parsed by xterm before the
 * marker's buffer line is recorded.
 *
 * Only complete markers (with a BEL/ST terminator) are stripped; a marker
 * split across reads is left in the text so xterm can buffer it like any
 * other OSC instead of leaking its payload bytes.
 */
export function splitShellIntegration(data: string): ShellSegment[] {
  // Fast path: the overwhelmingly common case is ordinary text with no shell
  // integration markers. Skip the regex scan (and the string slices) then.
  if (!data.includes("\x1b]133;")) return [{ kind: "text", text: data }];

  const segments: ShellSegment[] = [];
  let last = 0;
  // Reset `lastIndex` before scanning: the `g` flag persists state across
  // calls, so a preceding chunk whose last match ended at a non-zero position
  // would cause the regex to start scanning the next chunk from that offset,
  // silently missing markers at the beginning of the chunk.
  OSC133_RE.lastIndex = 0;
  for (;;) {
    const match = OSC133_RE.exec(data);
    if (!match) break;
    if (match.index > last) segments.push({ kind: "text", text: data.slice(last, match.index) });
    segments.push({
      kind: "marker",
      marker: {
        type: match[1] as ShellMarker["type"],
        ...(match[2] !== undefined ? { payload: match[2] } : {}),
      },
    });
    last = match.index + match[0].length;
  }
  if (last < data.length) segments.push({ kind: "text", text: data.slice(last) });
  return segments;
}

/**
 * Split a terminal output chunk into shell-integration marker types and the
 * remaining visible text (the compact form used by the tab indicators).
 */
export function analyzeOutput(data: string): { markers: string[]; text: string } {
  if (!data.includes("\x1b]133;")) return { markers: [], text: data };
  const markers: string[] = [];
  let text = "";
  for (const segment of splitShellIntegration(data)) {
    if (segment.kind === "text") text += segment.text;
    else markers.push(segment.marker.type);
  }
  return { markers, text };
}
