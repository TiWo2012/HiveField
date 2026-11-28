/**
 * Settings page — a modal overlay with four tabs:
 *
 *  - **General**: font / Unicode / theme / rendering / mouse / agents /
 *    worktrees / notifications / bell options. Every control writes straight
 *    into the settings store, so changes apply live to all open terminals.
 *  - **Updates**: self-update panel.
 *  - **Snippets**: prompt snippet editor.
 *  - **Keybinds**: every configurable keyboard shortcut, click-to-record.
 *
 * The implementation lives in `./settings-page/`, split by section. This
 * module is the stable entry point the rest of the app imports from.
 */

export {
  closeSettings,
  openSettings,
  type SettingsTabId,
  toggleSettings,
} from "./settings-page/overlay";
