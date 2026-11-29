/**
 * Tests for the shared session-state helpers (state.ts): discarded-session
 * bookkeeping, the sidebar refresh hooks, the dockview api handle, and the
 * panel-id counter.
 */

import { describe, expect, test } from "bun:test";
import {
  closedSessionHistory,
  discardSession,
  isDiscardedSession,
  isPanelActive,
  popClosedSession,
  recordClosedSession,
  refreshSidebarRunning,
  scheduleWorkspaceRefresh,
  setApi,
  setSidebarHooks,
} from "./state";

describe("discarded sessions", () => {
  test("a discarded session id is remembered and queryable", () => {
    expect(isDiscardedSession(1)).toBe(false);
    discardSession(1);
    expect(isDiscardedSession(1)).toBe(true);
  });

  test("the set is bounded to the 200 most recent ids", () => {
    for (let i = 1; i <= 250; i++) discardSession(i);
    expect(isDiscardedSession(250)).toBe(true);
    expect(isDiscardedSession(51)).toBe(true);
    // The 50 oldest ids were evicted once the cap was exceeded.
    expect(isDiscardedSession(50)).toBe(false);
    expect(isDiscardedSession(1)).toBe(false);
  });
});

describe("closed session history", () => {
  test("keeps sessions newest first and pops them one at a time", () => {
    recordClosedSession({ mode: "opencode", cwd: "/tmp/a", title: "a", worktreeWasAuto: true });
    recordClosedSession({
      mode: "raw",
      cwd: "/repo",
      title: "shell@repo",
      worktreeWasAuto: false,
    });
    expect(closedSessionHistory().map((e) => e.mode)).toEqual(["raw", "opencode"]);
    expect(popClosedSession()?.mode).toBe("raw");
    expect(popClosedSession()?.mode).toBe("opencode");
    expect(popClosedSession()).toBeUndefined();
  });

  test("dedupes consecutive identical closes", () => {
    const entry = { mode: "raw", cwd: "/repo", title: "shell", worktreeWasAuto: false };
    recordClosedSession(entry);
    recordClosedSession({ ...entry });
    expect(closedSessionHistory()).toHaveLength(1);
    popClosedSession();
  });

  test("keeps only the ten most recent sessions", () => {
    for (let i = 0; i < 15; i++) {
      recordClosedSession({
        mode: `mode-${i}`,
        title: `title-${i}`,
        worktreeWasAuto: false,
      });
    }
    const history = closedSessionHistory();
    expect(history).toHaveLength(10);
    expect(history[0].mode).toBe("mode-14");
    expect(history[9].mode).toBe("mode-5");
    while (popClosedSession() !== undefined) {
      // drain so later tests start empty
    }
  });
});

describe("sidebar refresh hooks", () => {
  test("hooks are no-ops until registered", () => {
    expect(() => {
      refreshSidebarRunning();
      scheduleWorkspaceRefresh();
    }).not.toThrow();
  });

  test("registered hooks are invoked by the refresh helpers", () => {
    let runningCalls = 0;
    let workspaceCalls = 0;
    setSidebarHooks({
      refreshRunning: () => runningCalls++,
      scheduleWorkspaceRefresh: () => workspaceCalls++,
    });
    refreshSidebarRunning();
    refreshSidebarRunning();
    scheduleWorkspaceRefresh();
    expect(runningCalls).toBe(2);
    expect(workspaceCalls).toBe(1);
  });
});

describe("dockview api handle", () => {
  test("isPanelActive compares against the api's active panel", () => {
    setApi({ activePanel: { id: "panel-7" } } as never);
    expect(isPanelActive("panel-7")).toBe(true);
    expect(isPanelActive("panel-8")).toBe(false);
  });
});
