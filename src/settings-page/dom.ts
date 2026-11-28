/**
 * Shared DOM helpers for the settings page: element creation, labelled rows,
 * and the small form controls every section composes its UI from.
 */

import { invoke } from "@tauri-apps/api/core";

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  return node;
}

export function controlRow(label: string, control: HTMLElement, hint?: string): HTMLElement {
  const rowEl = el("label", "settings-row");
  const labelEl = el("span", "settings-label");
  labelEl.textContent = label;
  rowEl.appendChild(labelEl);
  const right = el("span", "settings-control");
  right.appendChild(control);
  rowEl.appendChild(right);
  if (hint) {
    const hintEl = el("span", "settings-hint");
    hintEl.textContent = hint;
    rowEl.appendChild(hintEl);
  }
  return rowEl;
}

export function fontSelect(current: string, onChange?: (v: string) => void): HTMLElement {
  const select = el("select", "settings-select");
  const addOption = (value: string) => {
    const optionEl = el("option");
    optionEl.value = value;
    optionEl.textContent = value;
    select.appendChild(optionEl);
  };

  addOption(current);
  select.value = current;
  select.addEventListener("change", () => onChange?.(select.value));

  invoke<string[]>("list_system_fonts")
    .then((fonts) => {
      // Replace the placeholder option with the full system list, keeping the
      // current font visible (and without duplicates) when it isn't installed.
      select.replaceChildren();
      if (!fonts.includes(current)) addOption(current);
      for (const font of fonts) addOption(font);
      select.value = current;
    })
    .catch((err) => {
      console.error("Failed to load system fonts:", err);
    });

  return select;
}

export function numberField(
  value: number,
  min: number,
  max: number,
  step: number,
  onChange?: (v: number) => void,
): HTMLElement {
  const input = el("input", "settings-number");
  input.type = "number";
  input.min = String(min);
  input.max = String(max);
  input.step = String(step);
  input.value = String(value);
  input.addEventListener("input", () => {
    const v = parseFloat(input.value);
    if (Number.isFinite(v)) onChange?.(v);
  });
  return input;
}

export function textField(value: string, onChange?: (v: string) => void): HTMLElement {
  const input = el("input", "settings-text");
  input.type = "text";
  input.value = value;
  input.addEventListener("change", () => onChange?.(input.value));
  return input;
}

export function passwordField(value: string, onChange?: (v: string) => void): HTMLElement {
  const input = el("input", "settings-text");
  input.type = "password";
  input.autocomplete = "new-password";
  input.value = value;
  input.addEventListener("change", () => onChange?.(input.value));
  return input;
}

export function selectField<T extends string>(
  value: T,
  options: ReadonlyArray<{ value: T; label: string }>,
  onChange?: (v: T) => void,
): HTMLElement {
  const select = el("select", "settings-select");
  for (const opt of options) {
    const optionEl = el("option");
    optionEl.value = opt.value;
    optionEl.textContent = opt.label;
    select.appendChild(optionEl);
  }
  select.value = value;
  select.addEventListener("change", () => onChange?.(select.value as T));
  return select;
}

export function toggleField(value: boolean, onChange?: (v: boolean) => void): HTMLElement {
  const input = el("input", "settings-toggle");
  input.type = "checkbox";
  input.checked = value;
  input.addEventListener("change", () => onChange?.(input.checked));
  return input;
}

export function section(title: string): HTMLElement {
  const sectionEl = el("div", "settings-section");
  const heading = el("h2", "settings-section-title");
  heading.textContent = title;
  sectionEl.appendChild(heading);
  return sectionEl;
}
