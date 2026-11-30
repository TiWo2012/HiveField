/**
 * Project bootstrapping.
 *
 * Opening a blank directory offers to seed it with the files a coding-agent
 * workflow expects — `AGENTS.md`, `README.md`, `.gitignore`, an optional
 * license — and (optionally) a fresh git repository with an initial commit.
 * Existing files are never overwritten; the backend reports them as skipped.
 *
 * The offer is non-blocking by design: it only appears when the folder has no
 * entries besides `.git`, and the palette's "Bootstrap project…" entry lets
 * anyone run it later on a non-empty project too.
 */

import { invoke } from "@tauri-apps/api/core";
import { refreshRightSidebar } from "./right-sidebar";

interface BootstrapResult {
  created: string[];
  skipped: string[];
  gitInitialized: boolean;
  committed: boolean;
  warning: string | null;
}

/** Last path segment, used as the default project name. */
function baseName(cwd: string): string {
  const parts = cwd.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? "project";
}

/**
 * Show the bootstrap dialog when the window's project directory is blank.
 * Any backend error (or a non-blank folder) is a silent no-op: this is an
 * offer, never a blocking step.
 */
export async function offerBootstrapIfEmpty(cwd: string | undefined): Promise<void> {
  let empty = false;
  try {
    empty = await invoke<boolean>("project_is_empty");
  } catch (err) {
    console.error("failed to check whether the project is empty", err);
    return;
  }
  if (empty) void openBootstrapModal(cwd);
}

/**
 * Show the bootstrap dialog for the current project. Resolves once the dialog
 * closes (whether anything was generated or not).
 */
export function openBootstrapModal(cwd: string | undefined): Promise<void> {
  document.querySelector(".settings-backdrop")?.remove();

  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "settings-backdrop";

    const modal = document.createElement("div");
    modal.className = "settings-modal bootstrap-modal";

    const header = document.createElement("div");
    header.className = "settings-header";
    const title = document.createElement("h1");
    title.className = "settings-title";
    title.textContent = "Bootstrap project";
    const closeBtn = document.createElement("button");
    closeBtn.className = "settings-close";
    closeBtn.type = "button";
    closeBtn.textContent = "×";
    closeBtn.setAttribute("aria-label", "Close");
    header.append(title, closeBtn);
    modal.appendChild(header);

    const body = document.createElement("div");
    body.className = "settings-body";

    const intro = document.createElement("p");
    intro.className = "settings-hint bootstrap-intro";
    intro.textContent = `Add starter files to ${cwd || "this project"}. Existing files are left untouched.`;
    body.appendChild(intro);

    const nameLabel = document.createElement("label");
    nameLabel.className = "settings-label";
    nameLabel.textContent = "Project name";
    const nameInput = document.createElement("input");
    nameInput.className = "settings-text";
    nameInput.type = "text";
    nameInput.autocomplete = "off";
    nameInput.value = baseName(cwd ?? "");
    nameLabel.appendChild(nameInput);
    body.appendChild(nameLabel);

    const filesTitle = document.createElement("h2");
    filesTitle.className = "settings-section-title bootstrap-section-title";
    filesTitle.textContent = "Files";
    body.appendChild(filesTitle);

    const checkbox = (
      labelText: string,
      hintText: string,
      checked: boolean,
    ): { row: HTMLLabelElement; input: HTMLInputElement } => {
      const row = document.createElement("label");
      row.className = "settings-agent bootstrap-check";
      const input = document.createElement("input");
      input.type = "checkbox";
      input.checked = checked;
      const text = document.createElement("span");
      text.className = "bootstrap-check-text";
      const strong = document.createElement("span");
      strong.className = "settings-agent-name";
      strong.textContent = labelText;
      const hint = document.createElement("span");
      hint.className = "bootstrap-check-hint";
      hint.textContent = hintText;
      text.append(strong, hint);
      row.append(input, text);
      return { row, input };
    };

    const agents = checkbox("AGENTS.md", "Instructions for coding agents", true);
    const readme = checkbox("README.md", "Title and getting-started sections", true);
    const gitignore = checkbox(".gitignore", "Common OS, editor, secret and build noise", true);
    body.append(agents.row, readme.row, gitignore.row);

    const licenseLabel = document.createElement("label");
    licenseLabel.className = "settings-label bootstrap-license";
    const licenseText = document.createElement("span");
    licenseText.textContent = "License";
    const licenseSelect = document.createElement("select");
    licenseSelect.className = "settings-select";
    for (const [value, label] of [
      ["", "None"],
      ["mit", "MIT"],
      ["isc", "ISC"],
    ] as const) {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = label;
      licenseSelect.appendChild(option);
    }
    licenseLabel.append(licenseText, licenseSelect);
    body.appendChild(licenseLabel);

    const git = checkbox("Initialize git", "Run git init and commit the generated files", true);
    body.append(git.row);

    const status = document.createElement("p");
    status.className = "settings-hint bootstrap-status";
    status.hidden = true;
    body.appendChild(status);

    modal.appendChild(body);

    const footer = document.createElement("div");
    footer.className = "settings-footer";
    const cancelBtn = document.createElement("button");
    cancelBtn.className = "settings-reset";
    cancelBtn.type = "button";
    cancelBtn.textContent = "Cancel";
    const doneBtn = document.createElement("button");
    doneBtn.className = "settings-done";
    doneBtn.type = "button";
    doneBtn.textContent = "Bootstrap";
    footer.append(cancelBtn, doneBtn);
    modal.appendChild(footer);

    backdrop.appendChild(modal);
    document.body.appendChild(backdrop);
    nameInput.focus();
    nameInput.select();

    const close = () => {
      backdrop.remove();
      resolve();
    };
    const fail = (message: string) => {
      status.hidden = false;
      status.textContent = message;
      doneBtn.disabled = false;
      doneBtn.textContent = "Bootstrap";
    };

    closeBtn.addEventListener("click", close);
    cancelBtn.addEventListener("click", close);
    backdrop.addEventListener("mousedown", (e) => {
      if (e.target === backdrop) close();
    });

    doneBtn.addEventListener("click", () => {
      doneBtn.disabled = true;
      doneBtn.textContent = "Bootstrapping…";
      status.hidden = true;
      void invoke<BootstrapResult>("project_bootstrap", {
        options: {
          name: nameInput.value.trim() || baseName(cwd ?? ""),
          agents: agents.input.checked,
          readme: readme.input.checked,
          gitignore: gitignore.input.checked,
          license: licenseSelect.value || null,
          git: git.input.checked,
        },
      })
        .then((result) => {
          close();
          showBootstrapToast(result);
          // The project may have just become a git repository.
          if (result.gitInitialized) refreshRightSidebar();
        })
        .catch((err) => {
          console.error("failed to bootstrap project", err);
          fail(typeof err === "string" ? err : "Failed to bootstrap the project.");
        });
    });

    backdrop.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        close();
      }
    });
  });
}

/** Small confirmation toast summarising what was created. */
function showBootstrapToast(result: BootstrapResult): void {
  const toast = document.createElement("div");
  toast.className = "hivefield-toast bootstrap-toast";

  const text = document.createElement("span");
  const count = result.created.length;
  const parts = [`${count} file${count === 1 ? "" : "s"} created`];
  if (result.gitInitialized) parts.push("git initialized");
  if (result.committed) parts.push("initial commit made");
  if (result.warning) parts.push(result.warning);
  text.textContent = parts.join(" · ");

  const close = document.createElement("button");
  close.type = "button";
  close.className = "git-diff-dismiss";
  close.textContent = "✕";
  close.setAttribute("aria-label", "Dismiss");
  close.addEventListener("click", () => toast.remove());

  toast.append(text, close);
  document.body.appendChild(toast);
  setTimeout(() => toast.remove(), result.warning ? 12_000 : 6_000);
}
