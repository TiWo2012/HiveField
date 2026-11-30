/**
 * General tab: assembles the appearance, agents, worktree, notification,
 * bell, and preview sections into one scrollable panel.
 */

import { getSettings, updateSettings } from "../settings";
import { buildAgentsSection } from "./agents";
import {
  buildAccessibilitySection,
  buildFontSection,
  buildMouseSection,
  buildPreviewSection,
  buildRenderingSection,
  buildThemeSection,
  buildUnicodeSection,
} from "./appearance";
import { controlRow, el, section, textField } from "./dom";
import { buildBellSection, buildNotificationsSection } from "./notifications";
import { buildSessionsSection } from "./sessions";

export function buildGeneralTab(): HTMLElement {
  const s = getSettings();
  const body = el("div", "settings-tab-panel");

  body.appendChild(buildFontSection());
  body.appendChild(buildUnicodeSection());
  body.appendChild(buildThemeSection());
  body.appendChild(buildRenderingSection());
  body.appendChild(buildMouseSection());
  body.appendChild(buildAccessibilitySection());
  body.appendChild(buildAgentsSection());
  body.appendChild(buildSessionsSection());

  /* --- Worktrees --- */
  const worktreeSection = section("Worktrees");
  worktreeSection.appendChild(
    controlRow(
      "Worktree base dir",
      textField(s.worktreeBaseDir, (worktreeBaseDir) => updateSettings({ worktreeBaseDir })),
      'Where "worktree session" checkouts are created (e.g. /tmp)',
    ),
  );
  body.appendChild(worktreeSection);

  body.appendChild(buildNotificationsSection());
  body.appendChild(buildBellSection());
  body.appendChild(buildPreviewSection());

  return body;
}
