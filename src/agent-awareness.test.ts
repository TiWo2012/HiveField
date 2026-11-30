import { beforeEach, describe, expect, test } from "bun:test";
import {
  awarenessFor,
  classifyActivity,
  clearAwareness,
  detectWaitingPrompt,
  lastVisibleLine,
  markCommandDone,
  markCommandStart,
  markExited,
  markStarting,
  observeOutput,
  resetAwareness,
  settleAwareness,
  stripAnsi,
  subscribeAwareness,
  transferAwareness,
  WORKING_WINDOW_MS,
} from "./agent-awareness";

beforeEach(() => {
  resetAwareness();
});

describe("stripAnsi", () => {
  test("keeps plain text and newlines", () => {
    expect(stripAnsi("hello\nworld")).toBe("hello\nworld");
  });

  test("removes CSI sequences", () => {
    expect(stripAnsi("\x1b[31mred\x1b[0m text")).toBe("red text");
    expect(stripAnsi("\x1b[2K\x1b[1Gdone")).toBe("done");
  });

  test("removes OSC titles terminated by BEL or ST", () => {
    expect(stripAnsi("\x1b]0;my title\x07text")).toBe("text");
    expect(stripAnsi("\x1b]2;title\x1b\\text")).toBe("text");
  });

  test("removes private/APC payloads", () => {
    expect(stripAnsi("before\x1b_Gi=1;AAAA\x1b\\after")).toBe("beforeafter");
  });
});

describe("lastVisibleLine", () => {
  test("returns the last non-blank line after \r redraws", () => {
    expect(lastVisibleLine("one\r\ntwo\rthree\n\n   \n")).toBe("three");
  });

  test("strips ANSI before choosing the line", () => {
    expect(lastVisibleLine("\x1b[31mquestion?\x1b[0m\n")).toBe("question?");
  });
});

describe("detectWaitingPrompt", () => {
  test.each([
    "Do you want to continue?",
    "Would you like to apply this patch?",
    "Proceed? (y/n)",
    "Overwrite existing file? [y/N]",
    "Press Enter to continue",
    "Waiting for your input",
    "Input needed",
    "Needs your approval",
  ])("detects %s", (line) => {
    expect(detectWaitingPrompt(`some output\n${line}`)).toBeDefined();
  });

  test("detects a bare TUI/shell prompt marker", () => {
    expect(detectWaitingPrompt("some output\n>")).toBeDefined();
    expect(detectWaitingPrompt("│ >")).toBeDefined();
    expect(detectWaitingPrompt("$ ")).toBeDefined();
    expect(detectWaitingPrompt("❯")).toBeDefined();
  });

  test("does not fire on ordinary output", () => {
    expect(detectWaitingPrompt("build succeeded\n42 tests passed")).toBeUndefined();
    expect(detectWaitingPrompt("src/foo.ts:12 > something")).toBeUndefined();
  });

  test("does not treat 'esc to interrupt' as waiting", () => {
    expect(detectWaitingPrompt("Thinking… (esc to interrupt)")).toBeUndefined();
  });
});

describe("classifyActivity", () => {
  test("starts before any output", () => {
    expect(classifyActivity("", 5000, false).activity).toBe("starting");
  });

  test("recent output is working", () => {
    expect(classifyActivity("doing work", 10).activity).toBe("working");
  });

  test("a settled prompt is waiting", () => {
    const r = classifyActivity("some output\nDo you want to continue?", WORKING_WINDOW_MS + 10);
    expect(r.activity).toBe("waiting");
    expect(r.reason).toBe("asks a question");
  });

  test("settled non-prompt output is idle", () => {
    expect(classifyActivity("all tests passed", WORKING_WINDOW_MS + 10).activity).toBe("idle");
  });

  test("busy markers win over a quiet window", () => {
    expect(classifyActivity("Working…", 60_000).activity).toBe("working");
    expect(classifyActivity("Running tests… (esc to interrupt)", 60_000).activity).toBe("working");
  });
});

describe("stateful tracking", () => {
  test("a fresh session starts, then works, then waits on a prompt", () => {
    markStarting("panel-1", { mode: "opencode", label: "opencode" });
    expect(awarenessFor("panel-1")?.activity).toBe("starting");

    observeOutput("panel-1", "Do you want to continue?");
    expect(awarenessFor("panel-1")?.activity).toBe("working");

    // Drive the settle clock past the working window.
    const settled = settleAwareness("panel-1", Date.now() + WORKING_WINDOW_MS + 50);
    expect(settled?.activity).toBe("waiting");
    expect(settled?.reason).toBe("asks a question");
  });

  test("notifies once per waiting episode", () => {
    const events: string[] = [];
    subscribeAwareness((key, next) => events.push(`${key}:${next.activity}`));
    markStarting("panel-1", { mode: "opencode", label: "opencode" });
    observeOutput("panel-1", "Proceed? (y/n)");
    settleAwareness("panel-1", Date.now() + WORKING_WINDOW_MS + 50);
    settleAwareness("panel-1", Date.now() + WORKING_WINDOW_MS + 100);
    expect(events.filter((e) => e.endsWith(":waiting"))).toHaveLength(1);
  });

  test("OSC markers flip working and settle to idle", () => {
    observeOutput("panel-1", "hello");
    markCommandStart("panel-1");
    expect(awarenessFor("panel-1")?.activity).toBe("working");
    markCommandDone("panel-1");
    expect(settleAwareness("panel-1", Date.now() + WORKING_WINDOW_MS + 50)?.activity).toBe("idle");
  });

  test("transfer moves the record to the parked key", () => {
    observeOutput("panel-1", "hi");
    transferAwareness("panel-1", "parked:7");
    expect(awarenessFor("panel-1")).toBeUndefined();
    expect(awarenessFor("parked:7")?.activity).toBe("working");
  });

  test("clear and exit stop tracking", () => {
    observeOutput("panel-1", "hi");
    markExited("panel-1");
    expect(awarenessFor("panel-1")?.activity).toBe("exited");
    clearAwareness("panel-1");
    expect(awarenessFor("panel-1")).toBeUndefined();
  });
});
