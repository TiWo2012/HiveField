/**
 * Shared state for the settings modal modules.
 *
 * The modal is built once and kept around across open/close cycles, so the
 * tabs publish their refresh callbacks here for the overlay's settings
 * subscription, and the overlay publishes its tab switcher and root element
 * for the public open/close helpers and the keybind recorder.
 */

let overlay: HTMLElement | null = null;
let previewEl: HTMLElement | null = null;
/** Refresh the Keybinds tab rows whenever settings change (see openSettings). */
let renderKeybindRows: (() => void) | null = null;
/** Refresh the Agents section (checklist + custom-agent editor) on settings change. */
let renderAgentsSection: (() => void) | null = null;
/** Refresh the Profiles tab (agent profiles + app profiles) on settings change. */
let renderProfilesTab: (() => void) | null = null;
/** Refresh the Environments tab (profiles + per-agent routing) on settings change. */
let renderEnvironmentsSection: (() => void) | null = null;
/** Switch the settings modal to a given tab (assigned by buildOverlay). */
let activateTab: ((id: string) => void) | null = null;

export function getOverlayEl(): HTMLElement | null {
  return overlay;
}

export function setOverlayEl(value: HTMLElement | null): void {
  overlay = value;
}

export function getPreviewEl(): HTMLElement | null {
  return previewEl;
}

export function setPreviewEl(value: HTMLElement | null): void {
  previewEl = value;
}

export function getRenderKeybindRows(): (() => void) | null {
  return renderKeybindRows;
}

export function setRenderKeybindRows(fn: (() => void) | null): void {
  renderKeybindRows = fn;
}

export function getRenderAgentsSection(): (() => void) | null {
  return renderAgentsSection;
}

export function setRenderAgentsSection(fn: (() => void) | null): void {
  renderAgentsSection = fn;
}

export function getRenderProfilesTab(): (() => void) | null {
  return renderProfilesTab;
}

export function setRenderProfilesTab(fn: (() => void) | null): void {
  renderProfilesTab = fn;
}

export function getRenderEnvironmentsSection(): (() => void) | null {
  return renderEnvironmentsSection;
}

export function setRenderEnvironmentsSection(fn: (() => void) | null): void {
  renderEnvironmentsSection = fn;
}

export function getActivateTab(): ((id: string) => void) | null {
  return activateTab;
}

export function setActivateTab(fn: ((id: string) => void) | null): void {
  activateTab = fn;
}
