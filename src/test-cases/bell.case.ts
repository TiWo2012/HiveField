/**
 * Tests for the terminal bell (bell.ts): when a BEL raises a desktop
 * notification, the burst throttle, title resolution for live and parked
 * sessions, and the toggles for the sound/notification halves.
 */

import { beforeEach, describe, expect, mock, setSystemTime, test } from "bun:test";

const invokes: Array<{ cmd: string; args: Record<string, unknown> }> = [];
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    invokes.push({ cmd, args: args ?? {} });
    return undefined;
  },
}));

/** Minimal WebAudio stand-in: records oscillators/gains the bell creates. */
class FakeAudioContext {
  state = "running";
  currentTime = 0;
  destination = { connect() {} };
  oscillators: Array<{ frequency: { value: number }; type: string }> = [];
  gains = 0;
  resume() {
    this.state = "running";
    return Promise.resolve();
  }
  createGain() {
    this.gains++;
    return {
      gain: { value: 1, setValueAtTime() {}, exponentialRampToValueAtTime() {} },
      connect: () => ({ connect() {} }),
    };
  }
  createOscillator() {
    const osc = {
      type: "sine",
      frequency: { value: 0 },
      connect: () => ({ connect() {} }),
      start() {},
      stop() {},
    };
    this.oscillators.push(osc);
    return osc;
  }
}
let audio: FakeAudioContext | undefined;
let sharedAudio: FakeAudioContext | undefined;
const g = globalThis as Record<string, unknown>;
g.window = {
  AudioContext: class extends FakeAudioContext {
    constructor() {
      super();
      sharedAudio ??= this;
      audio = sharedAudio;
    }
  },
} as unknown as Window;

const { handleBell } = await import("../bell");
const { DEFAULT_SETTINGS, updateSettings } = await import("../settings");
const state = await import("../state");

let clock = Date.UTC(2026, 0, 1, 12, 0, 0);

function makeTerminal() {
  return {} as never;
}

function notifyCalls() {
  return invokes.filter((i) => i.cmd === "notify_desktop");
}

beforeEach(async () => {
  clock += 10_000;
  setSystemTime(new Date(clock));
  invokes.length = 0;
  audio = sharedAudio;
  if (sharedAudio) {
    sharedAudio.oscillators = [];
    sharedAudio.gains = 0;
  }
  state.sessions.clear();
  state.panelStatus.clear();
  state.parkedSessions.clear();
  state.setWindowFocused(true);
  state.setApi({
    panels: [],
    activePanel: { id: "panel-1", api: { getParameters: () => ({}) } },
  } as never);
  await updateSettings({
    ...DEFAULT_SETTINGS,
    terminalBellSound: true,
    terminalBellNotify: true,
    desktopNotifications: true,
  });
});

describe("handleBell notifications", () => {
  test("notifies with the live panel title when the pane is not active", () => {
    const terminal = makeTerminal();
    const panel = { id: "panel-2", title: "npm test", api: { getParameters: () => ({}) } };
    state.sessions.set(1, { mode: "raw", terminal, panel } as never);
    state.terminalSessions.set(terminal, 1);

    handleBell(terminal);
    const calls = notifyCalls();
    expect(calls).toHaveLength(1);
    expect(calls[0].args).toEqual({
      title: "Terminal bell",
      body: "“npm test” rang",
    });
  });

  test("does not notify for the active pane while the window is focused", () => {
    const terminal = makeTerminal();
    const panel = { id: "panel-1", title: "shell", api: { getParameters: () => ({}) } };
    state.sessions.set(1, { mode: "raw", terminal, panel } as never);
    state.terminalSessions.set(terminal, 1);

    handleBell(terminal);
    expect(notifyCalls()).toHaveLength(0);
  });

  test("notifies for the active pane when the window is in the background", () => {
    const terminal = makeTerminal();
    const panel = { id: "panel-1", title: "shell", api: { getParameters: () => ({}) } };
    state.sessions.set(1, { mode: "raw", terminal, panel } as never);
    state.terminalSessions.set(terminal, 1);
    state.setWindowFocused(false);

    handleBell(terminal);
    expect(notifyCalls()).toHaveLength(1);
  });

  test("falls back to the parked title for a background session", () => {
    const terminal = makeTerminal();
    const sessionId = 7;
    state.terminalSessions.set(terminal, sessionId);
    state.panelStatus.set(state.parkedKeyFor(sessionId), {
      baseTitle: "codex run",
      indicator: "",
      userTitle: false,
      preRenameTitle: undefined,
      notified: false,
    });

    handleBell(terminal);
    expect(notifyCalls()[0]?.args.body).toBe("“codex run” rang");
  });

  test("uses the generic title when the terminal has no session", () => {
    handleBell(makeTerminal());
    expect(notifyCalls()[0]?.args.body).toBe("“Terminal” rang");
  });

  test("throttles a burst of bells to one notification", () => {
    const terminal = makeTerminal();
    handleBell(terminal);
    handleBell(terminal);
    handleBell(terminal);
    expect(notifyCalls()).toHaveLength(1);
  });

  test("the notify toggle suppresses notifications", async () => {
    await updateSettings({ terminalBellNotify: false });
    handleBell(makeTerminal());
    expect(notifyCalls()).toHaveLength(0);
  });
});

describe("handleBell sound", () => {
  test("plays a synthesized tone with a fundamental and an overtone", () => {
    handleBell(makeTerminal());
    expect(audio).toBeDefined();
    expect(audio?.oscillators.map((o) => o.frequency.value)).toEqual([880, 1760]);
    expect(audio?.gains).toBeGreaterThanOrEqual(3);
  });

  test("the sound toggle suppresses the tone but still notifies", async () => {
    await updateSettings({ terminalBellSound: false });
    if (sharedAudio) sharedAudio.oscillators = [];
    handleBell(makeTerminal());
    expect(sharedAudio?.oscillators ?? []).toHaveLength(0);
    expect(notifyCalls()).toHaveLength(1);
  });

  test("an audio-device failure is swallowed and the notification still fires", () => {
    const ctx = sharedAudio;
    if (!ctx) throw new Error("expected a shared audio context from an earlier test");
    const createGain = ctx.createGain;
    ctx.createGain = () => {
      throw new Error("audio device is gone");
    };
    try {
      expect(() => handleBell(makeTerminal())).not.toThrow();
      expect(notifyCalls()).toHaveLength(1);
    } finally {
      ctx.createGain = createGain;
    }
  });

  test("a missing WebAudio implementation is silent, not fatal", async () => {
    g.window = {} as unknown as Window;
    expect(() => handleBell(makeTerminal())).not.toThrow();
    expect(notifyCalls()).toHaveLength(1);
  });
});
