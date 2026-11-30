/**
 * Settings → Environments tab: Docker/SSH execution environments and which
 * agent sessions use them.
 *
 * Profiles are stored in `settings.environmentProfiles`. A session uses the
 * per-agent override when one exists, otherwise `defaultEnvironment`; the
 * implicit "local" choice keeps the normal shell path. Each Docker session is
 * a separate ephemeral container, so parallel agents never share a machine.
 */

import { allAgents, RAW_MODE } from "../agents";
import {
  defaultDockerProfile,
  defaultSshProfile,
  type EnvironmentKind,
  type EnvironmentProfile,
  environmentChoices,
  environmentSummary,
  LOCAL_ENVIRONMENT_ID,
  makeEnvironmentId,
} from "../environments";
import { getSettings, updateSettings } from "../settings";
import { setRenderEnvironmentsSection } from "./context";
import { controlRow, el, numberField, section, selectField, textField, toggleField } from "./dom";

function patchProfile(id: string, patch: Partial<EnvironmentProfile>): void {
  const s = getSettings();
  void updateSettings({
    environmentProfiles: s.environmentProfiles.map((p) => (p.id === id ? { ...p, ...patch } : p)),
  });
}

/** Small labelled row used inside a profile card. */
function field(label: string, control: HTMLElement, hint?: string): HTMLElement {
  return controlRow(label, control, hint);
}

function profileCard(profile: EnvironmentProfile): HTMLElement {
  const card = el("div", "settings-env-card");
  const head = el("div", "settings-env-head");
  const title = el("div", "settings-env-title");
  title.textContent = profile.label;
  const kind = el("span", "settings-env-kind");
  kind.textContent = profile.kind === "docker" ? "Docker" : "SSH";
  const summary = el("span", "settings-env-summary");
  summary.textContent = environmentSummary(profile);
  const del = el("button", "settings-custom-agent-delete");
  del.type = "button";
  del.textContent = "×";
  del.title = "Remove this environment";
  del.addEventListener("click", () => {
    const s = getSettings();
    const agentEnvironments = { ...s.agentEnvironments };
    for (const [agent, env] of Object.entries(agentEnvironments)) {
      if (env === profile.id) delete agentEnvironments[agent];
    }
    void updateSettings({
      environmentProfiles: s.environmentProfiles.filter((p) => p.id !== profile.id),
      agentEnvironments,
      ...(s.defaultEnvironment === profile.id ? { defaultEnvironment: LOCAL_ENVIRONMENT_ID } : {}),
    });
  });
  const titleWrap = el("div", "settings-env-title-wrap");
  titleWrap.append(title, kind, summary);
  head.append(titleWrap, del);
  card.appendChild(head);

  card.appendChild(
    field(
      "Name",
      textField(profile.label, (label) => {
        const trimmed = label.trim();
        if (trimmed) patchProfile(profile.id, { label: trimmed });
      }),
    ),
  );

  if (profile.kind === "docker") {
    card.appendChild(
      field(
        "Image",
        textField(profile.image, (image) => patchProfile(profile.id, { image: image.trim() })),
        "Image pulled for each session (e.g. ubuntu:24.04, node:22, rust:1).",
      ),
    );
    card.appendChild(
      field(
        "Extra docker run args",
        textField(profile.dockerArgs, (dockerArgs) => patchProfile(profile.id, { dockerArgs })),
        "Arguments inserted before the image, e.g. --cap-add=SYS_ADMIN -e FOO=bar. Quotes are honored.",
      ),
    );
    card.appendChild(
      field(
        "Run as root",
        toggleField(profile.root, (root) => patchProfile(profile.id, { root })),
        "Passes --user 0:0 so the agent has root inside its own container.",
      ),
    );
    card.appendChild(
      field(
        "Privileged (machine-like)",
        toggleField(profile.privileged, (privileged) => patchProfile(profile.id, { privileged })),
        "Passes --privileged: the container can load modules, mount filesystems, and run nested Docker. Use with care.",
      ),
    );
    card.appendChild(
      field(
        "Host network",
        toggleField(profile.hostNetwork, (hostNetwork) =>
          patchProfile(profile.id, { hostNetwork }),
        ),
        "Shares the host network namespace (--network host).",
      ),
    );
  } else {
    card.appendChild(
      field(
        "Host",
        textField(profile.host, (host) => patchProfile(profile.id, { host: host.trim() })),
        "Hostname or IP reachable by ssh. The rest of your ~/.ssh/config still applies.",
      ),
    );
    card.appendChild(
      field(
        "User",
        textField(profile.user, (user) => patchProfile(profile.id, { user: user.trim() })),
      ),
    );
    card.appendChild(
      field(
        "Port",
        numberField(profile.port, 1, 65535, 1, (port) => patchProfile(profile.id, { port })),
        "22 is the OpenSSH default; set it here to pass -p explicitly.",
      ),
    );
    card.appendChild(
      field(
        "Identity file",
        textField(profile.identityFile, (identityFile) =>
          patchProfile(profile.id, { identityFile: identityFile.trim() }),
        ),
        "Optional -i path; leave empty to use your ssh config / agent.",
      ),
    );
    card.appendChild(
      field(
        "Remote directory",
        textField(profile.remoteDir, (remoteDir) =>
          patchProfile(profile.id, { remoteDir: remoteDir.trim() }),
        ),
        "Directory to cd into on the remote host (empty = login directory).",
      ),
    );
    card.appendChild(
      field(
        "Extra ssh args",
        textField(profile.sshArgs, (sshArgs) => patchProfile(profile.id, { sshArgs })),
        "Inserted before the destination, e.g. -o StrictHostKeyChecking=accept-new -J bastion.",
      ),
    );
  }

  card.appendChild(
    field(
      "X11 forwarding",
      toggleField(profile.x11, (x11) => patchProfile(profile.id, { x11 })),
      profile.kind === "docker"
        ? "Mounts the host X11 socket and DISPLAY so GUI apps work inside the container (you may need xhost +local:docker)."
        : "Passes ssh -X so remote GUI apps can use your local X server.",
    ),
  );

  return card;
}

function addProfileForm(): HTMLElement {
  const form = el("div", "settings-env-form");
  const name = el("input", "settings-text");
  name.type = "text";
  name.placeholder = "Environment name";
  const kind = selectField<EnvironmentKind>(
    "docker",
    [
      { value: "docker", label: "Docker container" },
      { value: "ssh", label: "SSH host" },
    ],
    undefined,
  ) as HTMLSelectElement;
  const add = el("button", "settings-done");
  add.type = "button";
  add.textContent = "Add environment";
  const submit = () => {
    const label = name.value.trim();
    if (!label) {
      name.focus();
      return;
    }
    const s = getSettings();
    const id = makeEnvironmentId(label, s.environmentProfiles);
    const profile = kind.value === "ssh" ? defaultSshProfile(id) : defaultDockerProfile(id);
    profile.label = label;
    void updateSettings({ environmentProfiles: [...s.environmentProfiles, profile] });
  };
  add.addEventListener("click", submit);
  name.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      submit();
    }
  });
  form.append(name, kind, add);
  return form;
}

function profilesSection(): HTMLElement {
  const s = getSettings();
  const sec = section("Profiles");
  const list = el("div", "settings-env-list");
  if (s.environmentProfiles.length === 0) {
    const empty = el("div", "settings-hint");
    empty.textContent =
      "No Docker or SSH environments yet. Sessions run locally until you add one and select it below.";
    list.appendChild(empty);
  } else {
    for (const profile of s.environmentProfiles) list.appendChild(profileCard(profile));
  }
  sec.appendChild(list);
  sec.appendChild(addProfileForm());
  const hint = el("div", "settings-hint");
  hint.textContent =
    "Each Docker session gets its own ephemeral container; the session's worktree is mounted at /workspace. Closing the session removes the container. SSH sessions skip the local worktree and use the remote directory.";
  sec.appendChild(hint);
  return sec;
}

function defaultSection(): HTMLElement {
  const s = getSettings();
  const sec = section("Execution");
  const choices = environmentChoices(s.environmentProfiles);
  sec.appendChild(
    controlRow(
      "Default environment",
      selectField(
        s.defaultEnvironment,
        choices.map((c) => ({ value: c.id, label: c.label })),
        (defaultEnvironment) => updateSettings({ defaultEnvironment }),
      ),
      "Where new sessions run. A per-agent override below wins over this default.",
    ),
  );
  return sec;
}

function routingSection(): HTMLElement {
  const s = getSettings();
  const sec = section("Per-agent environments");
  const wrap = el("div", "settings-env-routing");
  const choices = environmentChoices(s.environmentProfiles);
  const agents = [...allAgents(s.customAgents), { id: RAW_MODE, label: "raw term", icon: "$" }];
  for (const agent of agents) {
    const row = el("div", "settings-env-route");
    const name = el("span", "settings-env-route-name");
    name.textContent = `${agent.icon} ${agent.label}`;
    const select = selectField(
      s.agentEnvironments[agent.id] ?? "",
      [
        { value: "", label: "Use default" },
        ...choices.map((c) => ({ value: c.id, label: c.label })),
      ],
      (value) => {
        const cur = getSettings();
        const next = { ...cur.agentEnvironments };
        if (value === "") delete next[agent.id];
        else next[agent.id] = value;
        void updateSettings({ agentEnvironments: next });
      },
    );
    row.append(name, select);
    wrap.appendChild(row);
  }
  sec.appendChild(wrap);
  const hint = el("div", "settings-hint");
  hint.textContent =
    "Give every agent worker its own container or machine by assigning a profile here; unassigned agents use the default environment.";
  sec.appendChild(hint);
  return sec;
}

export function buildEnvironmentsTab(): HTMLElement {
  const body = el("div", "settings-tab-panel");
  const defaultContainer = el("div");
  const routingContainer = el("div");
  const profilesContainer = el("div");
  body.append(defaultContainer, routingContainer, profilesContainer);

  const render = () => {
    defaultContainer.replaceChildren(defaultSection());
    routingContainer.replaceChildren(routingSection());
    profilesContainer.replaceChildren(profilesSection());
  };
  setRenderEnvironmentsSection(render);
  render();
  return body;
}
