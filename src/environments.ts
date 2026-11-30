/**
 * Execution environments: where a session's shell actually runs.
 *
 * By default a session runs locally (the launch directory / its throwaway
 * worktree). Users can instead define a **Docker** or **SSH** profile and
 * route agent sessions through it:
 *
 *  - `docker` starts one ephemeral container per session (`docker run --rm`),
 *    bind-mounts the session's worktree at `/workspace`, and gives it root
 *    inside the container by default. Optional privileged / host-network
 *    flags make it behave like a disposable machine.
 *  - `ssh` runs the session on a remote host over OpenSSH, optionally with
 *    X11 forwarding (`ssh -X`).
 *
 * The profile shape is persisted verbatim in settings. Values are validated
 * here (and again by the Rust command builder) because they are interpolated
 * into process arguments.
 */

/** The built-in local profile; always available and cannot be edited/deleted. */
export const LOCAL_ENVIRONMENT_ID = "local";

/** A profile the user can route sessions through. */
export type EnvironmentKind = "docker" | "ssh";

/**
 * A saved Docker or SSH environment. The local environment is implicit and
 * has no entry in this list.
 */
export interface EnvironmentProfile {
  /** Stable id referenced by `defaultEnvironment` / `agentEnvironments`. */
  id: string;
  /** Human-readable name shown in selectors and settings. */
  label: string;
  kind: EnvironmentKind;
  /** Docker image (e.g. `ubuntu:24.04`). */
  image: string;
  /** Extra arguments inserted into `docker run` before the image. */
  dockerArgs: string;
  /** Run the container as root (`--user 0:0`). */
  root: boolean;
  /** Give the container elevated privileges (`--privileged`). */
  privileged: boolean;
  /** Share the host network namespace (`--network host`). */
  hostNetwork: boolean;
  /** Forward the host display / SSH X11. */
  x11: boolean;
  /** SSH destination: hostname or IP. */
  host: string;
  /** SSH login user (empty = OpenSSH default / your ssh config). */
  user: string;
  /** SSH port (22 by default). */
  port: number;
  /** SSH identity file (`-i`), empty = ssh config / agent. */
  identityFile: string;
  /** Directory to `cd` into on the remote host (empty = login directory). */
  remoteDir: string;
  /** Extra arguments inserted into the `ssh` command line. */
  sshArgs: string;
}

/**
 * The concrete object sent to the `pty_spawn` backend command. Local sessions
 * omit it entirely, so the backend keeps using its native shell path.
 */
export interface SpawnEnvironment {
  kind: EnvironmentKind;
  label: string;
  image: string;
  dockerArgs: string;
  root: boolean;
  privileged: boolean;
  hostNetwork: boolean;
  x11: boolean;
  host: string;
  user: string;
  port: number;
  identityFile: string;
  remoteDir: string;
  sshArgs: string;
}

export const ENVIRONMENT_KINDS: readonly { value: EnvironmentKind; label: string }[] = [
  { value: "docker", label: "Docker container" },
  { value: "ssh", label: "SSH host" },
];

/** A fresh Docker profile with conservative, useful defaults. */
export function defaultDockerProfile(id: string): EnvironmentProfile {
  return {
    id,
    label: "Docker sandbox",
    kind: "docker",
    image: "ubuntu:24.04",
    dockerArgs: "",
    root: true,
    privileged: false,
    hostNetwork: false,
    x11: false,
    host: "",
    user: "",
    port: 22,
    identityFile: "",
    remoteDir: "",
    sshArgs: "",
  };
}

/** A fresh SSH profile with conservative defaults. */
export function defaultSshProfile(id: string): EnvironmentProfile {
  return {
    id,
    label: "SSH host",
    kind: "ssh",
    image: "",
    dockerArgs: "",
    root: false,
    privileged: false,
    hostNetwork: false,
    x11: false,
    host: "",
    user: "",
    port: 22,
    identityFile: "",
    remoteDir: "",
    sshArgs: "",
  };
}

function str(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value.trim() : fallback;
}

function bool(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function port(value: unknown): number {
  const n = typeof value === "number" && Number.isFinite(value) ? Math.floor(value) : 22;
  return Math.max(1, Math.min(65535, n));
}

/**
 * Normalize persisted environment profiles: drop malformed entries, reserve
 * the local id, and clamp numeric fields. Unknown fields are intentionally
 * dropped here (the settings document keeps them at the top level, but a
 * profile is a typed record).
 */
export function normalizeEnvironmentProfiles(value: unknown): EnvironmentProfile[] {
  if (!Array.isArray(value)) return [];
  const out: EnvironmentProfile[] = [];
  const taken = new Set<string>([LOCAL_ENVIRONMENT_ID]);
  for (const item of value) {
    if (!item || typeof item !== "object") continue;
    const o = item as Record<string, unknown>;
    const id = str(o.id);
    const label = str(o.label);
    const kind = o.kind === "ssh" ? "ssh" : o.kind === "docker" ? "docker" : undefined;
    if (!id || !label || !kind || taken.has(id)) continue;
    taken.add(id);
    out.push({
      id,
      label,
      kind,
      image: str(o.image),
      dockerArgs: str(o.dockerArgs),
      root: bool(o.root, kind === "docker"),
      privileged: bool(o.privileged, false),
      hostNetwork: bool(o.hostNetwork, false),
      x11: bool(o.x11, false),
      host: str(o.host),
      user: str(o.user),
      port: port(o.port),
      identityFile: str(o.identityFile),
      remoteDir: str(o.remoteDir),
      sshArgs: str(o.sshArgs),
    });
  }
  return out;
}

/**
 * Normalize the per-agent environment map. Keys are agent ids (built-in,
 * custom, or `raw`); values must reference an existing profile. A stale
 * mapping is dropped rather than silently jumping to a different environment.
 */
export function normalizeAgentEnvironments(
  value: unknown,
  profiles: readonly EnvironmentProfile[],
): Record<string, string> {
  if (!value || typeof value !== "object") return {};
  // Local is a valid explicit override: it forces an agent back to the host
  // even when the general default is a Docker/SSH profile.
  const valid = new Set<string>([LOCAL_ENVIRONMENT_ID, ...profiles.map((p) => p.id)]);
  const out: Record<string, string> = {};
  for (const [agent, env] of Object.entries(value as Record<string, unknown>)) {
    if (typeof env !== "string" || !valid.has(env) || !agent) continue;
    out[agent] = env;
  }
  return out;
}

/** All environments offered in selectors, including the implicit local one. */
export function environmentChoices(
  profiles: readonly EnvironmentProfile[],
): ReadonlyArray<{ id: string; label: string }> {
  return [
    { id: LOCAL_ENVIRONMENT_ID, label: "Local (this machine)" },
    ...profiles.map((p) => ({ id: p.id, label: `${p.label} (${p.kind})` })),
  ];
}

/** Look up a profile by id (never returns the local pseudo-profile). */
export function environmentById(
  profiles: readonly EnvironmentProfile[],
  id: string,
): EnvironmentProfile | undefined {
  return profiles.find((p) => p.id === id);
}

/**
 * Resolve the profile a session should use: a per-agent override wins over
 * the default. Unknown/stale ids resolve to local (undefined).
 */
export function resolveEnvironment(
  profiles: readonly EnvironmentProfile[],
  defaultEnvironment: string,
  agentEnvironments: Readonly<Record<string, string>>,
  agentId: string,
): EnvironmentProfile | undefined {
  const assigned = agentEnvironments[agentId];
  // An explicit "local" override beats the default profile.
  if (assigned === LOCAL_ENVIRONMENT_ID) return undefined;
  const override = assigned ? environmentById(profiles, assigned) : undefined;
  // A stale override (profile removed) falls back to the default rather than
  // silently forcing local, matching the settings normalization.
  return override ?? environmentById(profiles, defaultEnvironment);
}

/** The object to pass to `pty_spawn`, or undefined for a local session. */
export function toSpawnEnvironment(
  profile: EnvironmentProfile | undefined,
): SpawnEnvironment | undefined {
  if (!profile) return undefined;
  return {
    kind: profile.kind,
    label: profile.label,
    image: profile.image,
    dockerArgs: profile.dockerArgs,
    root: profile.root,
    privileged: profile.privileged,
    hostNetwork: profile.hostNetwork,
    x11: profile.x11,
    host: profile.host,
    user: profile.user,
    port: profile.port,
    identityFile: profile.identityFile,
    remoteDir: profile.remoteDir,
    sshArgs: profile.sshArgs,
  };
}

/** A short one-line description for settings lists. */
export function environmentSummary(profile: EnvironmentProfile): string {
  if (profile.kind === "docker") {
    const bits = [profile.image || "ubuntu:24.04"];
    if (profile.root) bits.push("root");
    if (profile.privileged) bits.push("privileged");
    if (profile.x11) bits.push("X11");
    return bits.join(" · ");
  }
  const dest = profile.user ? `${profile.user}@${profile.host || "host"}` : profile.host || "host";
  const bits = [dest];
  if (profile.port !== 22) bits.push(`port ${profile.port}`);
  if (profile.x11) bits.push("X11");
  return bits.join(" · ");
}

/**
 * Mint a stable profile id from a label, deduplicated against existing ids.
 * Mirrors `makeCustomAgentId` so settings records stay human-readable.
 */
export function makeEnvironmentId(label: string, existing: readonly EnvironmentProfile[]): string {
  const slug =
    label
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "environment";
  const taken = new Set<string>([LOCAL_ENVIRONMENT_ID, ...existing.map((p) => p.id)]);
  let id = `env-${slug}`;
  let n = 2;
  while (taken.has(id)) id = `env-${slug}-${n++}`;
  return id;
}
