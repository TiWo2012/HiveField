/**
 * A small single-input modal, used for tab rename and workspace rename.
 * Resolves with the trimmed input on confirm (possibly empty), or `null`
 * when cancelled.
 */

export interface PromptModalOptions {
  title: string;
  label: string;
  placeholder?: string;
  hint?: string;
  value?: string;
  confirmText?: string;
}

export function openPromptModal(opts: PromptModalOptions): Promise<string | null> {
  document.querySelector(".settings-backdrop")?.remove();

  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "settings-backdrop";

    const modal = document.createElement("div");
    modal.className = "settings-modal prompt-modal";

    const header = document.createElement("div");
    header.className = "settings-header";
    const title = document.createElement("h1");
    title.className = "settings-title";
    title.textContent = opts.title;
    const closeBtn = document.createElement("button");
    closeBtn.className = "settings-close";
    closeBtn.type = "button";
    closeBtn.textContent = "×";
    closeBtn.addEventListener("click", () => {
      backdrop.remove();
      resolve(null);
    });
    header.append(title, closeBtn);
    modal.appendChild(header);

    const body = document.createElement("div");
    body.className = "settings-body";
    const label = document.createElement("label");
    label.className = "settings-label";
    label.textContent = opts.label;
    body.appendChild(label);
    const input = document.createElement("input");
    input.className = "settings-text";
    input.placeholder = opts.placeholder ?? "";
    input.autocomplete = "off";
    input.value = opts.value ?? "";
    body.appendChild(input);
    if (opts.hint) {
      const hint = document.createElement("div");
      hint.className = "settings-hint";
      hint.textContent = opts.hint;
      body.appendChild(hint);
    }
    modal.appendChild(body);

    const footer = document.createElement("div");
    footer.className = "settings-footer";
    const cancelBtn = document.createElement("button");
    cancelBtn.className = "settings-reset";
    cancelBtn.type = "button";
    cancelBtn.textContent = "Cancel";
    cancelBtn.addEventListener("click", () => {
      backdrop.remove();
      resolve(null);
    });
    const doneBtn = document.createElement("button");
    doneBtn.className = "settings-done";
    doneBtn.type = "button";
    doneBtn.textContent = opts.confirmText ?? "OK";
    doneBtn.addEventListener("click", () => {
      backdrop.remove();
      resolve(input.value.trim());
    });
    footer.append(cancelBtn, doneBtn);
    modal.appendChild(footer);

    backdrop.appendChild(modal);
    document.body.appendChild(backdrop);
    input.focus();
    input.select();

    backdrop.addEventListener("mousedown", (e) => {
      if (e.target === backdrop) {
        backdrop.remove();
        resolve(null);
      }
    });
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") doneBtn.click();
      if (e.key === "Escape") {
        backdrop.remove();
        resolve(null);
      }
    });
  });
}

export interface ConfirmModalOptions {
  title: string;
  /** Explanatory body text (supports plain text; inserted with textContent). */
  body: string;
  confirmText?: string;
  /** Render the confirm button in the danger style. */
  danger?: boolean;
}

/**
 * Destructive-action confirmation. Resolves `true` only when the user clicks
 * the confirm button; Escape, Cancel, and clicking the backdrop resolve false.
 */
export function openConfirmModal(opts: ConfirmModalOptions): Promise<boolean> {
  document.querySelector(".settings-backdrop")?.remove();

  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "settings-backdrop";

    const modal = document.createElement("div");
    modal.className = "settings-modal prompt-modal";

    const header = document.createElement("div");
    header.className = "settings-header";
    const title = document.createElement("h1");
    title.className = "settings-title";
    title.textContent = opts.title;
    const closeBtn = document.createElement("button");
    closeBtn.className = "settings-close";
    closeBtn.type = "button";
    closeBtn.textContent = "×";
    closeBtn.addEventListener("click", () => {
      backdrop.remove();
      resolve(false);
    });
    header.append(title, closeBtn);
    modal.appendChild(header);

    const body = document.createElement("div");
    body.className = "settings-body";
    const text = document.createElement("div");
    text.className = "settings-hint";
    text.textContent = opts.body;
    body.appendChild(text);
    modal.appendChild(body);

    const footer = document.createElement("div");
    footer.className = "settings-footer";
    const cancelBtn = document.createElement("button");
    cancelBtn.className = "settings-reset";
    cancelBtn.type = "button";
    cancelBtn.textContent = "Cancel";
    cancelBtn.addEventListener("click", () => {
      backdrop.remove();
      resolve(false);
    });
    const confirmBtn = document.createElement("button");
    confirmBtn.className = `settings-done${opts.danger ? " danger" : ""}`;
    confirmBtn.type = "button";
    confirmBtn.textContent = opts.confirmText ?? "Confirm";
    confirmBtn.addEventListener("click", () => {
      backdrop.remove();
      resolve(true);
    });
    footer.append(cancelBtn, confirmBtn);
    modal.appendChild(footer);

    backdrop.appendChild(modal);
    document.body.appendChild(backdrop);
    confirmBtn.focus();

    backdrop.addEventListener("mousedown", (e) => {
      if (e.target === backdrop) {
        backdrop.remove();
        resolve(false);
      }
    });
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        backdrop.remove();
        resolve(false);
      }
    };
    backdrop.addEventListener("keydown", onKey);
  });
}
