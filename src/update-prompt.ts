/**
 * Startup update check + "update available" prompt.
 *
 * Runs once per window after the UI is up: asks the backend for the latest
 * release (src/updater.ts → `updater_check`), and when a newer version exists
 * shows a wide, prominent modal with the changelog and an in-place
 * Download & install action. Offline/failed checks stay silent — a network
 * hiccup must never interrupt launch or spam an error dialog.
 *
 * The Settings → Updates tab remains the manual path; this module reuses the
 * same client so both entry points share the install/progress/event wiring.
 */

import { getSettings } from "./settings";
import {
  checkForUpdates,
  installUpdate,
  isDevBuild,
  onUpdateDone,
  onUpdateProgress,
  type UpdateInfo,
} from "./updater";

/** Build a classed element (keeps the modal markup below readable). */
function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/**
 * Check for a newer release and, when one exists, display the update prompt.
 * Best-effort: resolves either way and never rejects. Safe to call more than
 * once — only one prompt is ever mounted at a time.
 */
export async function checkForUpdatesOnStartup(): Promise<void> {
  if (document.querySelector(".update-prompt")) return;
  try {
    // Dev builds (`tauri dev`) must never check GitHub or prompt to replace
    // themselves with a published release. The manual Settings check still
    // works if you explicitly want it.
    if (await isDevBuild()) return;
    const info = await checkForUpdates(getSettings().updateSource);
    if (info.updateAvailable) showUpdatePrompt(info);
  } catch (err) {
    // Startup must not fail because GitHub is unreachable or rate-limited.
    console.warn("startup update check failed", err);
  }
}

/**
 * Show the prominent "update available" modal for `info`. The prompt can
 * download & install the release inline, streaming progress through the
 * backend's `updater://progress` / `updater://done` events.
 */
export function showUpdatePrompt(info: UpdateInfo): void {
  // A settings/prompt modal already owns the backdrop: don't stack another.
  if (document.querySelector(".settings-backdrop")) return;

  const backdrop = el("div", "settings-backdrop");
  const modal = el("div", "settings-modal update-prompt");
  modal.setAttribute("role", "dialog");
  modal.setAttribute("aria-modal", "true");
  modal.setAttribute("aria-labelledby", "update-prompt-title");

  // Header.
  const header = el("div", "settings-header");
  const title = el("h1", "settings-title", "Update available");
  title.id = "update-prompt-title";
  const closeBtn = el("button", "settings-close", "×");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Dismiss update prompt");
  header.append(title, closeBtn);
  modal.appendChild(header);

  // Body: big version callout, changelog, install location.
  const body = el("div", "settings-body");
  const hero = el("div", "update-prompt-hero");
  const heroTitle = el("div", "update-prompt-headline", "A newer hiveField is ready.");
  const version = el("div", "update-prompt-version", `v${info.latestVersion}`);
  const running = el("div", "update-prompt-running", `You're running v${info.currentVersion}.`);
  hero.append(heroTitle, version, running);
  body.appendChild(hero);

  const changelog = info.changelog.trim();
  if (changelog) {
    const notesLabel = el("div", "update-prompt-label", "What's new");
    const notes = el("pre", "update-prompt-notes", changelog);
    body.append(notesLabel, notes);
  }

  const installLabel = el("div", "update-prompt-label", "Installs to");
  const installDir = el("code", "update-prompt-dir", info.installDir);
  body.append(installLabel, installDir);

  const statusEl = el("div", "settings-update-status update-prompt-status");
  statusEl.textContent = "Download & install, then restart hiveField to use it.";
  body.appendChild(statusEl);

  const progressBar = el("div", "settings-update-progress-bar");
  const progressLabel = el("span", "settings-update-progress-label", "0%");
  const progressWrap = el("div", "settings-update-progress");
  progressWrap.hidden = true;
  progressWrap.append(progressBar, progressLabel);
  body.appendChild(progressWrap);

  modal.appendChild(body);

  // Footer: dismiss or install now.
  const footer = el("div", "settings-footer");
  const laterBtn = el("button", "settings-reset", "Later");
  laterBtn.type = "button";
  const installBtn = el("button", "settings-done", "Download & install");
  installBtn.type = "button";
  footer.append(laterBtn, installBtn);
  modal.appendChild(footer);

  backdrop.appendChild(modal);
  document.body.appendChild(backdrop);
  installBtn.focus();

  const dismiss = () => backdrop.remove();
  let installing = false;
  let installed = false;

  closeBtn.addEventListener("click", dismiss);
  laterBtn.addEventListener("click", dismiss);
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) dismiss();
  });
  backdrop.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      if (installing) return; // don't hide an in-flight install
      dismiss();
    }
  });

  const setStatus = (text: string, isError = false) => {
    statusEl.textContent = text;
    statusEl.classList.toggle("error", isError);
  };
  const setProgress = (percent: number) => {
    progressBar.style.setProperty("--p", String(Math.max(0, Math.min(100, percent))));
    progressLabel.textContent = `${Math.round(percent)}%`;
  };

  const runInstall = async () => {
    if (installing || installed) return;
    installing = true;
    installBtn.disabled = true;
    laterBtn.disabled = true;
    closeBtn.disabled = true;
    progressWrap.hidden = false;
    setProgress(0);
    setStatus("Downloading & installing…");

    let offProgress: (() => void) | undefined;
    let offDone: (() => void) | undefined;
    try {
      // Subscribe before starting so no early progress/done event is missed.
      offProgress = await onUpdateProgress((progress) => {
        progressWrap.hidden = false;
        setProgress(progress.percent);
      });
      offDone = await onUpdateDone(() => {
        progressWrap.hidden = true;
      });

      const done = await installUpdate(info.source);
      installed = true;
      installing = false;
      progressWrap.hidden = true;
      setStatus(`Installed v${done.version} → ${done.path}. Restart hiveField to use it.`);
      installBtn.textContent = "Restart to finish";
      laterBtn.textContent = "Close";
      laterBtn.disabled = false;
      closeBtn.disabled = false;
    } catch (err) {
      installing = false;
      installBtn.disabled = false;
      laterBtn.disabled = false;
      closeBtn.disabled = false;
      progressWrap.hidden = true;
      setStatus(`Install failed: ${String(err)}`, true);
    } finally {
      offProgress?.();
      offDone?.();
    }
  };

  installBtn.addEventListener("click", () => void runInstall());
}
