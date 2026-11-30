/**
 * Tests for task-dispatch: task-key normalization, assignment bookkeeping and
 * the guards that keep raw/todotxt modes from receiving a task.
 *
 * The session/panel layer is mocked so these stay pure; a real dispatch is
 * covered by the todo.txt panel suite's wiring.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";

mock.module("../sessions", () => ({
  addPanelWithMode: () => ({ id: "panel-1" }),
}));
mock.module("../state", () => ({
  panelToSession: new Map<string, number>(),
}));

const { assignmentFor, dispatchTask, resetTaskAssignments, taskAssignments, taskKey } =
  await import("../task-dispatch");

beforeEach(() => {
  resetTaskAssignments();
});

describe("taskKey", () => {
  test("normalizes surrounding and repeated whitespace", () => {
    expect(taskKey("  fix   the   bug  ")).toBe("fix the bug");
  });

  test("keeps tags and punctuation", () => {
    expect(taskKey("Ship it @work +release!")).toBe("Ship it @work +release!");
  });
});

describe("assignments", () => {
  test("start empty", () => {
    expect(taskAssignments()).toEqual([]);
    expect(assignmentFor("anything")).toBeUndefined();
  });
});

describe("dispatchTask validation", () => {
  test("rejects empty tasks", async () => {
    await expect(dispatchTask("   ", "opencode")).rejects.toThrow("empty task");
  });

  test("rejects the raw shell and the todo.txt renderer", async () => {
    await expect(dispatchTask("do it", "raw")).rejects.toThrow("cannot receive a task");
    await expect(dispatchTask("do it", "todotxt")).rejects.toThrow("cannot receive a task");
  });

  test("rejects unknown modes", async () => {
    await expect(dispatchTask("do it", "not-an-agent")).rejects.toThrow("cannot receive a task");
  });
});
