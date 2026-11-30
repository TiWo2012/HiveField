/**
 * Tests for environment profile normalization and per-agent routing.
 */

import { beforeEach, describe, expect, test } from "bun:test";

import {
  defaultDockerProfile,
  defaultSshProfile,
  environmentById,
  environmentChoices,
  environmentSummary,
  LOCAL_ENVIRONMENT_ID,
  makeEnvironmentId,
  normalizeAgentEnvironments,
  normalizeEnvironmentProfiles,
  resolveEnvironment,
  toSpawnEnvironment,
} from "./environments";
import { DEFAULT_SETTINGS, getSettings, updateSettings } from "./settings";

beforeEach(async () => {
  await updateSettings({ ...DEFAULT_SETTINGS });
});

describe("environment profile normalization", () => {
  test("round-trips valid profiles and clamps the port", () => {
    const profiles = normalizeEnvironmentProfiles([
      {
        ...defaultDockerProfile("env-docker"),
        label: "  Sandbox  ",
        image: "  debian:stable-slim ",
        root: false,
        privileged: true,
      },
      { ...defaultSshProfile("env-ssh"), host: "example.test", port: 99999 },
    ]);
    expect(profiles).toHaveLength(2);
    expect(profiles[0]).toMatchObject({
      label: "Sandbox",
      image: "debian:stable-slim",
      root: false,
      privileged: true,
    });
    expect(profiles[1].port).toBe(65535);
  });

  test("drops malformed, duplicate, and local-reserved profiles", () => {
    const profiles = normalizeEnvironmentProfiles([
      { id: LOCAL_ENVIRONMENT_ID, label: "Fake local", kind: "docker" },
      { id: "a", label: "A", kind: "docker" },
      { id: "a", label: "Duplicate", kind: "ssh" },
      { id: "b", label: "Bad kind", kind: "quantum" },
      { id: "", label: "No id", kind: "ssh" },
      { id: "c", label: "", kind: "ssh" },
      null,
      "nope",
    ]);
    expect(profiles.map((p) => p.id)).toEqual(["a"]);
  });

  test("non-array input becomes no profiles", () => {
    expect(normalizeEnvironmentProfiles(undefined)).toEqual([]);
    expect(normalizeEnvironmentProfiles({ id: "x" })).toEqual([]);
  });
});

describe("environment routing", () => {
  const docker = defaultDockerProfile("env-docker");
  const ssh = defaultSshProfile("env-ssh");

  test("per-agent overrides win over the default", () => {
    expect(
      resolveEnvironment([docker, ssh], "env-docker", { opencode: "env-ssh" }, "opencode"),
    ).toBe(ssh);
    expect(resolveEnvironment([docker, ssh], "env-docker", {}, "codex")).toBe(docker);
  });

  test("unknown and local ids resolve to undefined (local)", () => {
    expect(resolveEnvironment([docker], "missing", {}, "codex")).toBeUndefined();
    expect(resolveEnvironment([docker], LOCAL_ENVIRONMENT_ID, {}, "codex")).toBeUndefined();
    expect(resolveEnvironment([docker], "env-docker", { codex: "stale" }, "codex")).toBe(docker);
  });

  test("an explicit local override forces the host despite a remote default", () => {
    expect(
      resolveEnvironment([docker], "env-docker", { codex: LOCAL_ENVIRONMENT_ID }, "codex"),
    ).toBeUndefined();
  });

  test("stale agent mappings are dropped during normalization", () => {
    expect(
      normalizeAgentEnvironments({ codex: "env-docker", pi: "gone", raw: 42 }, [docker]),
    ).toEqual({
      codex: "env-docker",
    });
  });

  test("choices include local first and summaries describe the target", () => {
    expect(environmentChoices([docker])[0]).toEqual({
      id: LOCAL_ENVIRONMENT_ID,
      label: "Local (this machine)",
    });
    expect(environmentChoices([docker])).toHaveLength(2);
    expect(environmentSummary({ ...docker, privileged: true, x11: true })).toContain("privileged");
    expect(environmentSummary({ ...ssh, user: "agent", host: "box" })).toContain("agent@box");
  });

  test("local sessions send no environment to the backend", () => {
    expect(toSpawnEnvironment(undefined)).toBeUndefined();
    expect(environmentById([docker], "env-docker")).toBe(docker);
  });

  test("ids are minted from labels without collisions", () => {
    expect(makeEnvironmentId("My Sandbox!", [])).toBe("env-my-sandbox");
    const existing = [{ ...docker, id: "env-my-sandbox" }];
    expect(makeEnvironmentId("My Sandbox!", existing)).toBe("env-my-sandbox-2");
    expect(makeEnvironmentId("!!!", [])).toBe("env-environment");
  });
});

describe("settings persistence of environments", () => {
  test("profiles, default and per-agent overrides round-trip", async () => {
    const profile = defaultDockerProfile("env-docker");
    await updateSettings({
      environmentProfiles: [profile],
      defaultEnvironment: "env-docker",
      agentEnvironments: { codex: "env-docker" },
    });
    const s = getSettings();
    expect(s.environmentProfiles[0]).toMatchObject({ id: "env-docker", kind: "docker" });
    expect(s.defaultEnvironment).toBe("env-docker");
    expect(s.agentEnvironments).toEqual({ codex: "env-docker" });
  });

  test("a deleted default profile falls back to local", async () => {
    await updateSettings({ defaultEnvironment: "missing" });
    expect(getSettings().defaultEnvironment).toBe(LOCAL_ENVIRONMENT_ID);
  });

  test("overrides for removed profiles are dropped", async () => {
    await updateSettings({
      environmentProfiles: [defaultDockerProfile("env-docker")],
      agentEnvironments: { codex: "env-docker" },
    });
    await updateSettings({ environmentProfiles: [] });
    expect(getSettings().agentEnvironments).toEqual({});
    expect(getSettings().defaultEnvironment).toBe(LOCAL_ENVIRONMENT_ID);
  });
});
