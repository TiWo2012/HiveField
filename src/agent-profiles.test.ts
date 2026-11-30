import { describe, expect, test } from "bun:test";
import {
  hasAgentProfile,
  normalizeAgentProfiles,
  resolveAgentCommand,
  resolveAgentWorktree,
  resolveStartupPrompt,
} from "./agent-profiles";

const KNOWN = new Set(["opencode", "codex", "custom-a"]);

describe("normalizeAgentProfiles", () => {
  test("keeps known agents and trims fields", () => {
    const out = normalizeAgentProfiles(
      {
        opencode: {
          command: "  opencode --model gpt-5 ",
          extraArgs: " --foo ",
          worktree: false,
          startupPrompt: "  review this  ",
        },
      },
      KNOWN,
    );
    expect(out).toEqual({
      opencode: {
        command: "opencode --model gpt-5",
        extraArgs: "--foo",
        worktree: false,
        startupPrompt: "review this",
      },
    });
  });

  test("drops unknown ids, empty profiles and invalid types", () => {
    const out = normalizeAgentProfiles(
      {
        "no-such-agent": { command: "nope" },
        codex: {},
        "custom-a": { worktree: "yes", command: 42 },
        opencode: { command: "" },
      },
      KNOWN,
    );
    expect(out).toEqual({});
  });

  test("rejects non-object input", () => {
    expect(normalizeAgentProfiles(null, KNOWN)).toEqual({});
    expect(normalizeAgentProfiles([], KNOWN)).toEqual({});
    expect(normalizeAgentProfiles("x", KNOWN)).toEqual({});
  });
});

describe("resolveAgentCommand", () => {
  test("command override wins", () => {
    expect(resolveAgentCommand("opencode", { command: "opencode --model x" })).toBe(
      "opencode --model x",
    );
  });

  test("extra args append to the registry command", () => {
    expect(resolveAgentCommand("cursor-agent", { extraArgs: "--foo" })).toBe("cursor-agent --foo");
  });

  test("falls back to the registry command", () => {
    expect(resolveAgentCommand("opencode", undefined)).toBe("opencode");
    expect(resolveAgentCommand(undefined, {})).toBeUndefined();
  });
});

describe("worktree + startup prompt", () => {
  test("a profile boolean overrides the registry default", () => {
    expect(resolveAgentWorktree(true, { worktree: false })).toBe(false);
    expect(resolveAgentWorktree(false, { worktree: true })).toBe(true);
    expect(resolveAgentWorktree(true, {})).toBe(true);
  });

  test("startup prompts are trimmed and empty ones ignored", () => {
    expect(resolveStartupPrompt({ startupPrompt: "  do it " })).toBe("do it");
    expect(resolveStartupPrompt({ startupPrompt: "   " })).toBeUndefined();
  });

  test("hasAgentProfile distinguishes empty from configured", () => {
    expect(hasAgentProfile({})).toBe(false);
    expect(hasAgentProfile(undefined)).toBe(false);
    expect(hasAgentProfile({ worktree: false })).toBe(true);
  });
});
