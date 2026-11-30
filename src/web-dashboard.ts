/**
 * The built-in browser console: a single page (served by the local control
 * API) that mirrors the desktop windows' panes, PTY output, git state and
 * files, and can drive them through the same `/v1` endpoints.
 *
 * The backend builds the URL with the API token in the fragment, so opening
 * it does not require copying the token by hand.
 */

import { invoke } from "@tauri-apps/api/core";

/** Open the web console in the system browser. */
export async function openWebDashboard(): Promise<void> {
  const url = await invoke<string>("web_dashboard_url");
  await invoke("open_url", { url });
}
