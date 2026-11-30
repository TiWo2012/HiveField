/**
 * Per-agent profiles: user overrides layered on top of the agent registry.
 *
 * A profile is keyed by agent mode id and can:
 *  - replace the auto-run command entirely (`command`), e.g. to pin a model;
 *  - append arguments to the registry's command (`extraArgs`);
 *  - force worktree creation on/off (`worktree`), overriding the registry;
 *  - send a startup prompt once the agent has booted (`startupPrompt`).
 *
 * Profiles are normalised here (pure, no settings import) and resolved by
 * `modes.ts`, which is the only settings-aware layer the session launcher
 * uses. This keeps the agent registry itself free of settings imports and
 * avoids a cycle.
 */

/** A user override for one agent mode. */
export interface AgentProfile {
  /** Full command line replacing the agent's default command. */
  command?: string;
  /** Extra arguments appended to the default command (ignored when `command` is set). */
  extraArgs?: string;
  /** Override whether fresh sessions get an isolated git worktree. */
  worktree?: boolean;
  /** Text sent to the agent once it has started (submitted with Enter). */
  startupPrompt?: string;
}

/** Every profile is optional; an empty object means "use the registry default". */
export const EMPTY_AGENT_PROFILE: Readonly<AgentProfile> = {};

/** Whether a profile actually changes anything. */
export function hasAgentProfile(profile: AgentProfile | undefined): boolean {
  if (!profile) return false;
  return Boolean(
    profile.command?.trim() ||
      profile.extraArgs?.trim() ||
      typeof profile.worktree === "boolean" ||
      profile.startupPrompt?.trim(),
  );
}

/**
 * Normalize the persisted `agentProfiles` map: keep only known agent ids,
 * trim string fields, drop empty profiles, and reject non-boolean worktree
 * values. Unknown agent ids are discarded so a removed/renamed agent cannot
 * leave a stale profile that would silently apply to a future registry entry.
 */
export function normalizeAgentProfiles(
  value: unknown,
  knownIds: ReadonlySet<string>,
): Record<string, AgentProfile> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const out: Record<string, AgentProfile> = {};
  for (const [id, raw] of Object.entries(value as Record<string, unknown>)) {
    if (!knownIds.has(id) || !raw || typeof raw !== "object") continue;
    const o = raw as Record<string, unknown>;
    const profile: AgentProfile = {};
    if (typeof o.command === "string" && o.command.trim()) profile.command = o.command.trim();
    if (typeof o.extraArgs === "string" && o.extraArgs.trim())
      profile.extraArgs = o.extraArgs.trim();
    if (typeof o.worktree === "boolean") profile.worktree = o.worktree;
    if (typeof o.startupPrompt === "string" && o.startupPrompt.trim())
      profile.startupPrompt = o.startupPrompt.trim();
    if (hasAgentProfile(profile)) out[id] = profile;
  }
  return out;
}

/**
 * Resolve the command line a mode should auto-run, applying a profile on top
 * of the registry's command. `undefined` means "run the mode id itself".
 */
export function resolveAgentCommand(
  baseCommand: string | undefined,
  profile: AgentProfile | undefined,
): string | undefined {
  if (profile?.command?.trim()) return profile.command.trim();
  if (baseCommand && profile?.extraArgs?.trim()) {
    return `${baseCommand} ${profile.extraArgs.trim()}`;
  }
  return baseCommand;
}

/**
 * Resolve whether a fresh session should get an isolated worktree. A profile's
 * boolean wins; otherwise the registry default applies.
 */
export function resolveAgentWorktree(
  registryDefault: boolean,
  profile: AgentProfile | undefined,
): boolean {
  return typeof profile?.worktree === "boolean" ? profile.worktree : registryDefault;
}

/** The text to send after the agent boots, if any. */
export function resolveStartupPrompt(profile: AgentProfile | undefined): string | undefined {
  const prompt = profile?.startupPrompt?.trim();
  return prompt || undefined;
}
