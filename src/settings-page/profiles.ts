/**
 * Profiles tab: per-agent overrides and whole-application settings bundles.
 *
 * Per-agent profiles layer on the agent registry:
 *  - Command override (e.g. `opencode --model gpt-5`)
 *  - Extra arguments appended to the default command
 *  - Worktree policy (registry default / always / never)
 *  - Startup prompt sent once the agent boots
 *
 * App profiles are named snapshots of the rest of the settings, so switching
 * between "review", "docs", and "prototype" setups is one click. Saving a
 * profile with an existing name updates it in place.
 */

import { type AgentDef, allAgents } from "../agents";
import {
  applyAppProfile,
  deleteAppProfile,
  getSettings,
  saveAppProfile,
  updateSettings,
} from "../settings";
import { setRenderProfilesTab } from "./context";
import { el, section, selectField, textField } from "./dom";

/** Update one agent's profile in the persisted map. */
function patchAgentProfile(agentId: string, patch: Record<string, unknown>): void {
  const current = getSettings().agentProfiles;
  const prev = current[agentId] ?? {};
  const next = { ...prev, ...patch };
  const clean: Record<string, unknown> = {};
  if (typeof next.command === "string" && next.command.trim()) clean.command = next.command.trim();
  if (typeof next.extraArgs === "string" && next.extraArgs.trim())
    clean.extraArgs = next.extraArgs.trim();
  if (typeof next.worktree === "boolean") clean.worktree = next.worktree;
  if (typeof next.startupPrompt === "string" && next.startupPrompt.trim())
    clean.startupPrompt = next.startupPrompt.trim();

  const agentProfiles = { ...current };
  if (Object.keys(clean).length === 0) delete agentProfiles[agentId];
  else agentProfiles[agentId] = clean;
  void updateSettings({ agentProfiles });
}

/** One agent's four profile controls. */
function agentProfileCard(agent: AgentDef): HTMLElement {
  const profile = getSettings().agentProfiles[agent.id] ?? {};
  const card = el("div", "settings-profile-card");

  const head = el("div", "settings-profile-head");
  const name = el("span", "settings-profile-name");
  name.textContent = `${agent.icon} ${agent.label}`;
  const badge = el("span", "settings-profile-badge");
  badge.textContent = Object.keys(profile).length > 0 ? "custom" : "registry default";
  badge.classList.toggle("custom", Object.keys(profile).length > 0);
  const clear = el("button", "settings-profile-clear");
  clear.type = "button";
  clear.textContent = "Clear";
  clear.title = "Remove this agent's profile and use the registry default";
  clear.disabled = Object.keys(profile).length === 0;
  clear.addEventListener("click", () => {
    const current = getSettings().agentProfiles;
    const next = { ...current };
    delete next[agent.id];
    void updateSettings({ agentProfiles: next });
  });
  head.append(name, badge, clear);

  const grid = el("div", "settings-profile-grid");

  const command = textField(profile.command ?? "", (value) =>
    patchAgentProfile(agent.id, { command: value }),
  ) as HTMLInputElement;
  command.placeholder = "full command override (blank = registry)";
  const args = textField(profile.extraArgs ?? "", (value) =>
    patchAgentProfile(agent.id, { extraArgs: value }),
  ) as HTMLInputElement;
  args.placeholder = "extra arguments, e.g. --model sonnet";
  const prompt = textField(profile.startupPrompt ?? "", (value) =>
    patchAgentProfile(agent.id, { startupPrompt: value }),
  ) as HTMLInputElement;
  prompt.placeholder = "startup prompt sent once the agent boots";
  prompt.className = "settings-text settings-profile-prompt";

  const worktree = selectField(
    profile.worktree === undefined ? "default" : profile.worktree ? "on" : "off",
    [
      { value: "default", label: "Registry default" },
      { value: "on", label: "Always worktree" },
      { value: "off", label: "Never worktree" },
    ],
    (value) => {
      if (value === "default") {
        const current = getSettings().agentProfiles[agent.id] ?? {};
        const { worktree: _w, ...rest } = current;
        patchAgentProfile(agent.id, { ...rest, worktree: undefined });
      } else {
        patchAgentProfile(agent.id, { worktree: value === "on" });
      }
    },
  );

  const addField = (label: string, control: HTMLElement) => {
    const field = el("label", "settings-profile-field");
    const caption = el("span", "settings-profile-label");
    caption.textContent = label;
    field.append(caption, control);
    grid.appendChild(field);
  };
  addField("Command", command);
  addField("Extra args", args);
  addField("Worktree", worktree);
  addField("Startup prompt", prompt);

  card.append(head, grid);
  return card;
}

function agentProfilesSection(): HTMLElement {
  const sec = section("Agent profiles");
  const hint = el("div", "settings-hint");
  hint.textContent =
    "Per-agent overrides applied when a session starts. A command override replaces the registry command; extra args append to it. The startup prompt is typed in once the agent has booted.";
  sec.appendChild(hint);
  const list = el("div", "settings-profile-list");
  for (const agent of allAgents(getSettings().customAgents)) {
    // Todo.txt is a renderer, not a shell command; skip it.
    if (agent.id === "todotxt") continue;
    list.appendChild(agentProfileCard(agent));
  }
  sec.appendChild(list);
  return sec;
}

function appProfilesSection(): HTMLElement {
  const sec = section("Application profiles");
  const hint = el("div", "settings-hint");
  hint.textContent =
    "Save the current settings as a named profile, then apply it to switch theme, fonts, agent roster, profiles, keybinds and notification settings in one click. Applying a profile does not delete your other profiles.";
  sec.appendChild(hint);

  const list = el("div", "settings-app-profile-list");
  const profiles = getSettings().appProfiles;
  if (profiles.length === 0) {
    const empty = el("div", "settings-hint");
    empty.textContent = "No profiles saved yet — name the current setup below.";
    list.appendChild(empty);
  } else {
    for (const profile of profiles) {
      const row = el("div", "settings-app-profile");
      const name = el("span", "settings-app-profile-name");
      name.textContent = profile.name;
      if (profile.id === getSettings().activeProfile) {
        const badge = el("span", "settings-profile-badge custom");
        badge.textContent = "active";
        row.append(name, badge);
      } else {
        row.appendChild(name);
      }

      const apply = el("button", "settings-done");
      apply.type = "button";
      apply.textContent = "Apply";
      apply.disabled = profile.id === getSettings().activeProfile;
      apply.addEventListener("click", () => void applyAppProfile(profile.id));

      const del = el("button", "settings-custom-agent-delete");
      del.type = "button";
      del.textContent = "×";
      del.title = `Delete the “${profile.name}” profile`;
      del.addEventListener("click", () => void deleteAppProfile(profile.id));

      row.append(apply, del);
      list.appendChild(row);
    }
  }
  sec.appendChild(list);

  const form = el("div", "settings-custom-agent-form");
  const nameInput = el("input", "settings-text");
  nameInput.type = "text";
  nameInput.placeholder = "Profile name, e.g. review";
  const save = el("button", "settings-done");
  save.type = "button";
  save.textContent = "Save current as profile";
  const submit = () => {
    const name = nameInput.value.trim();
    if (!name) {
      nameInput.focus();
      return;
    }
    nameInput.value = "";
    void saveAppProfile(name);
  };
  save.addEventListener("click", submit);
  nameInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      submit();
    }
  });
  form.append(nameInput, save);
  sec.appendChild(form);

  const active = profiles.find((p) => p.id === getSettings().activeProfile);
  if (active) {
    const current = el("div", "settings-hint");
    current.textContent = `Active profile: ${active.name}`;
    sec.appendChild(current);
  }

  return sec;
}

/** Build the Profiles tab and register its refresh hook. */
export function buildProfilesTab(): HTMLElement {
  const body = el("div", "settings-tab-panel");
  const container = el("div", "settings-profiles");
  body.appendChild(container);

  const render = () => {
    container.replaceChildren(agentProfilesSection(), appProfilesSection());
  };
  setRenderProfilesTab(render);
  render();
  return body;
}
