import type { FileEntry, GitBranches, GitCommit, GitStatus, TabId } from "./types";

/** How often the git pane re-reads status/history while visible. */
export const GIT_POLL_MS = 5000;
/** Commit rows / graph geometry (must match styles.css row height). */
export const ROW_HEIGHT = 26;
export const LANE_WIDTH = 12;

/** DOM references and cached data shared across the right-sidebar sections. */
export const rs = {
  rootEl: null as HTMLElement | null,
  collapseEl: null as HTMLButtonElement | null,
  gitPaneEl: null as HTMLElement | null,
  filesPaneEl: null as HTMLElement | null,
  messageEl: null as HTMLElement | null,
  branchEl: null as HTMLElement | null,
  actionsEl: null as HTMLElement | null,
  commitInput: null as HTMLTextAreaElement | null,
  stageAllInput: null as HTMLInputElement | null,
  amendInput: null as HTMLInputElement | null,
  changesEl: null as HTMLElement | null,
  branchesEl: null as HTMLElement | null,
  historyEl: null as HTMLElement | null,
  filesEl: null as HTMLElement | null,

  activeTab: "git" as TabId,
  status: null as GitStatus | null,
  commits: [] as GitCommit[],
  branches: null as GitBranches | null,
  selectedCommit: null as string | null,
  refreshing: false,
  pollTimer: undefined as ReturnType<typeof setInterval> | undefined,
  messageTimer: undefined as ReturnType<typeof setTimeout> | undefined,

  fileRoot: undefined as string | undefined,
  fileCache: new Map<string, FileEntry[]>(),
  fileLoading: new Set<string>(),
  expandedDirs: new Set<string>(),
  showHiddenFiles: false,
};
