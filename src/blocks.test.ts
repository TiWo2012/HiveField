/**
 * Tests for command-block detection (src/blocks.ts): OSC 133 boundaries,
 * input-submit fallback, output extraction, failure classification, and
 * previous/next navigation.
 */

import { describe, expect, test } from "bun:test";
import type { IMarker, Terminal } from "@xterm/xterm";
import {
  adjacentBlock,
  BlockTracker,
  blockOutput,
  cleanCommand,
  lastFailure,
  looksLikeFailure,
  parseExitCode,
} from "./blocks";

class FakeMarker implements IMarker {
  readonly id: number;
  readonly line: number;
  isDisposed = false;
  onDispose = () => ({ dispose: () => {} });
  constructor(line: number, id: number) {
    this.line = line;
    this.id = id;
  }
  dispose(): void {
    this.isDisposed = true;
  }
}

/** Minimal terminal surface the tracker touches. */
class FakeTerminal {
  lines: string[] = [""];
  cursorY = 0;
  cursorX = 0;
  baseY = 0;
  type: "normal" | "alternate" = "normal";
  private markerId = 0;

  /** A live view backed by this fake (getters need the instance). */
  asTerminal(): Terminal {
    const self = this;
    return {
      buffer: {
        active: {
          get baseY() {
            return self.baseY;
          },
          get cursorY() {
            return self.cursorY;
          },
          get cursorX() {
            return self.cursorX;
          },
          get type() {
            return self.type;
          },
          getLine(y: number) {
            const text = self.lines[y];
            return text === undefined
              ? undefined
              : {
                  translateToString: (trimRight?: boolean) =>
                    trimRight ? text.replace(/\s+$/, "") : text,
                };
          },
        },
      },
      registerMarker: (offset = 0) =>
        new FakeMarker(self.baseY + self.cursorY + offset, ++self.markerId),
    } as unknown as Terminal;
  }

  typeText(text: string): void {
    this.lines[this.cursorY] = (this.lines[this.cursorY] ?? "") + text;
    this.cursorX += text.length;
  }

  newline(): void {
    this.cursorY++;
    this.cursorX = 0;
    if (this.lines[this.cursorY] === undefined) this.lines[this.cursorY] = "";
  }

  output(...lines: string[]): void {
    for (const line of lines) {
      this.lines[this.cursorY] = line;
      this.newline();
    }
  }
}

function setup() {
  const fake = new FakeTerminal();
  const terminal = fake.asTerminal();
  return { fake, terminal, tracker: new BlockTracker(terminal) };
}

describe("parseExitCode / cleanCommand", () => {
  test("parses the leading integer from a D payload", () => {
    expect(parseExitCode("0")).toBe(0);
    expect(parseExitCode("127")).toBe(127);
    expect(parseExitCode("-1;extra")).toBe(-1);
    expect(parseExitCode(undefined)).toBeUndefined();
    expect(parseExitCode("nope")).toBeUndefined();
    expect(parseExitCode("")).toBeUndefined();
  });

  test("strips controls and trims command text", () => {
    expect(cleanCommand("  echo hi\x07  ")).toBe("echo hi");
    expect(cleanCommand("x".repeat(400))).toHaveLength(300);
  });
});

describe("looksLikeFailure", () => {
  test("recognises common error signatures", () => {
    expect(looksLikeFailure("bash: nope: command not found")).toBe(true);
    expect(looksLikeFailure("cat: missing: No such file or directory")).toBe(true);
    expect(looksLikeFailure("Traceback (most recent call last):")).toBe(true);
    expect(looksLikeFailure("error: bad input")).toBe(true);
    expect(looksLikeFailure("error[E0425]: cannot find value")).toBe(true);
  });

  test("does not flag ordinary prose or success output", () => {
    expect(looksLikeFailure("all good\nno errors today")).toBe(false);
    expect(looksLikeFailure("compiled 4 files")).toBe(false);
  });
});

describe("BlockTracker (OSC 133)", () => {
  test("records command, output, exit code and duration for a failed command", () => {
    const { fake, terminal, tracker } = setup();
    fake.typeText("$ ");
    tracker.handleMarker({ type: "A" });
    tracker.handleMarker({ type: "B" }); // prompt ends after "$ "
    fake.typeText("ls nope");
    fake.newline();
    tracker.handleMarker({ type: "C" });
    fake.output("ls: cannot access 'nope': No such file", "");
    tracker.handleMarker({ type: "D", payload: "2" });

    expect(tracker.blocks).toHaveLength(1);
    const block = tracker.blocks[0];
    expect(block.command).toBe("ls nope");
    expect(block.exitCode).toBe(2);
    expect(block.failed).toBe(true);
    expect(block.running).toBe(false);
    expect(block.source).toBe("osc133");
    expect(block.startedAt).toBeLessThanOrEqual(block.endedAt!);
    expect(blockOutput(terminal, block)).toBe("ls: cannot access 'nope': No such file");
  });

  test("an explicit zero exit code wins over scary-looking output", () => {
    const { fake, tracker } = setup();
    tracker.handleMarker({ type: "A" });
    tracker.handleMarker({ type: "B" });
    fake.typeText("make");
    fake.newline();
    tracker.handleMarker({ type: "C" });
    fake.output("error: this line is part of a log but the build passed");
    tracker.handleMarker({ type: "D", payload: "0" });

    expect(tracker.blocks[0].exitCode).toBe(0);
    expect(tracker.blocks[0].failed).toBe(false);
  });

  test("a new prompt closes a command whose D marker was never emitted", () => {
    const { fake, tracker } = setup();
    tracker.handleMarker({ type: "A" });
    tracker.handleMarker({ type: "B" });
    fake.typeText("sleep 100");
    fake.newline();
    tracker.handleMarker({ type: "C" });
    fake.output("working");
    // Shell killed / exec'd: next prompt arrives without a D.
    tracker.handleMarker({ type: "A" });

    expect(tracker.blocks[0].running).toBe(false);
    expect(tracker.blocks[0].end).toBeDefined();
  });

  test("a D marker without C still produces a block", () => {
    const { tracker } = setup();
    tracker.handleMarker({ type: "A" });
    tracker.handleMarker({ type: "D", payload: "1" });
    expect(tracker.blocks).toHaveLength(1);
    expect(tracker.blocks[0].exitCode).toBe(1);
  });

  test("OSC 133 disables the input-submit fallback", () => {
    const { tracker } = setup();
    tracker.handleMarker({ type: "A" });
    tracker.submitInput("echo should-not-record");
    expect(tracker.blocks).toHaveLength(0);
    expect(tracker.usesShellIntegration).toBe(true);
  });
});

describe("BlockTracker (input fallback)", () => {
  test("submitted lines become blocks; the next submit ends the previous", () => {
    const { fake, tracker } = setup();
    fake.typeText("$ cargo test");
    tracker.submitInput("cargo test");
    fake.newline();
    fake.output("running 3 tests", "error: test failed", "");
    fake.lines[fake.cursorY] = "$ echo done";
    fake.cursorX = 9;
    tracker.submitInput("echo done");

    expect(tracker.blocks).toHaveLength(2);
    const [first, second] = tracker.blocks;
    expect(first.command).toBe("cargo test");
    expect(first.running).toBe(false);
    expect(first.failed).toBe(true); // heuristic: output contains "error:"
    expect(second.command).toBe("echo done");
    expect(second.running).toBe(true);
  });

  test("empty submits do not create blocks but still close the previous one", () => {
    const { fake, tracker } = setup();
    tracker.submitInput("sleep 1");
    fake.output("");
    tracker.submitInput("   ");
    expect(tracker.blocks).toHaveLength(1);
    expect(tracker.blocks[0].running).toBe(false);
  });

  test("alternate-screen programs are ignored", () => {
    const { fake, tracker } = setup();
    fake.type = "alternate";
    tracker.submitInput("dd");
    expect(tracker.blocks).toHaveLength(0);
  });

  test("blockOutput of a running block reads up to the cursor", () => {
    const { fake, terminal, tracker } = setup();
    tracker.submitInput("printf hi");
    fake.newline();
    fake.output("hi");
    expect(blockOutput(terminal, tracker.blocks[0])).toBe("hi");
  });
});

describe("navigation helpers", () => {
  test("lastFailure picks the newest failed block", () => {
    const { fake, tracker } = setup();
    tracker.submitInput("one");
    fake.newline();
    fake.output("error: nope");
    tracker.submitInput("two");
    fake.newline();
    fake.output("ok");
    tracker.submitInput("three");
    fake.newline();
    fake.output("done");
    const failure = lastFailure(tracker.blocks);
    expect(failure?.command).toBe("one");
  });

  test("adjacentBlock walks older/newer starts relative to the viewport", () => {
    // Blocks all start at line 0 in the fake, so build markers by hand.
    const make = (line: number) => ({
      id: line,
      command: `c${line}`,
      start: new FakeMarker(line, line) as unknown as IMarker,
      startedAt: 0,
      running: false,
      source: "input" as const,
      failed: false,
    });
    const blocks = [make(2), make(5), make(9)];
    expect(adjacentBlock(blocks, 5, -1)?.command).toBe("c2");
    expect(adjacentBlock(blocks, 5, 1)?.command).toBe("c9");
    expect(adjacentBlock(blocks, 0, -1)).toBeUndefined();
    expect(adjacentBlock(blocks, 20, 1)).toBeUndefined();
  });
});
