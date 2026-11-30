/*
 * hiveField web console.
 *
 * Served by the loopback control API (src-tauri/src/api/server.rs) and driven
 * entirely by the same `/v1` endpoints agents use, so the browser view and the
 * desktop windows share one source of truth: panes, PTY scrollback, git, files
 * and workspace state all change live in both places.
 */

"use strict";

(() => {
  const TOKEN_KEY = "hivefield.console.token";
  const THEME_KEY = "hivefield.console.theme";
  const MAX_OUTPUT_CHARS = 250_000;
  const OUTPUT_POLL_MS = 550;

  const $ = (selector) => document.querySelector(selector);
  const el = {
    app: $("#app"),
    projectCwd: $("#project-cwd"),
    connection: $("#connection"),
    connectionText: $("#connection-text"),
    windowPicker: $("#window-picker"),
    windowSelect: $("#window-select"),
    themeToggle: $("#theme-toggle"),
    tokenButton: $("#token-button"),
    statPanes: $("#stat-panes"),
    statSessions: $("#stat-sessions"),
    statChanges: $("#stat-changes"),
    statBranch: $("#stat-branch"),
    paneList: $("#pane-list"),
    paneEmpty: $("#pane-empty"),
    newMode: $("#new-mode"),
    newPane: $("#new-pane"),
    splitPane: $("#split-pane"),
    workspaceStrip: $("#workspace-strip"),
    broadcastToggle: $("#broadcast-toggle"),
    sidebarToggle: $("#sidebar-toggle"),
    terminalHeading: $("#terminal-heading"),
    terminalMeta: $("#terminal-meta"),
    terminalOutput: $("#terminal-output"),
    terminalEmpty: $("#terminal-empty"),
    terminalInput: $("#terminal-input"),
    terminalFocus: $("#terminal-focus"),
    terminalClear: $("#terminal-clear"),
    terminalClose: $("#terminal-close"),
    sendInput: $("#send-input"),
    keyRow: $("#key-row"),
    gitSummary: $("#git-summary"),
    gitChanges: $("#git-changes"),
    gitLog: $("#git-log"),
    gitRefresh: $("#git-refresh"),
    filesRoot: $("#files-root"),
    filesRefresh: $("#files-refresh"),
    filesBreadcrumb: $("#files-breadcrumb"),
    fileList: $("#file-list"),
    fileView: $("#file-view"),
    fileViewName: $("#file-view-name"),
    fileViewContent: $("#file-view-content"),
    fileViewClose: $("#file-view-close"),
    gate: $("#gate"),
    gateForm: $("#gate-form"),
    gateError: $("#gate-error"),
    tokenInput: $("#token-input"),
    toast: $("#toast"),
  };

  const state = {
    token: "",
    window: null,
    connected: false,
    panes: [],
    sessions: [],
    parked: [],
    workspace: { cwd: null, slot: 1, slots: [] },
    broadcasting: false,
    sidebarVisible: true,
    selectedSession: null,
    outputOffset: 0,
    outputSession: null,
    outputBusy: false,
    tailBusy: false,
    stateBusy: false,
    gitBusy: false,
    windows: [],
    filesProject: null,
    filePath: "",
    fileCwd: "",
    filesBusy: false,
    inputHistory: [],
    historyIndex: -1,
    timers: [],
    toastTimer: null,
    lastError: null,
  };

  class ApiFailure extends Error {
    constructor(message, status) {
      super(message);
      this.status = status;
    }
  }

  /* ------------------------------------------------------------------ */
  /* Small helpers                                                       */
  /* ------------------------------------------------------------------ */

  function escapeHtml(value) {
    return String(value ?? "").replace(/[&<>"']/g, (ch) => {
      switch (ch) {
        case "&":
          return "&amp;";
        case "<":
          return "&lt;";
        case ">":
          return "&gt;";
        case '"':
          return "&quot;";
        default:
          return "&#39;";
      }
    });
  }

  function shortPath(path, base) {
    if (!path) return "";
    if (base && path.startsWith(base)) {
      const rest = path.slice(base.length).replace(/^[/\\]/, "");
      return rest ? `./${rest}` : ".";
    }
    const parts = path.split(/[/\\]/).filter(Boolean);
    return parts.length > 2 ? `…/${parts.slice(-2).join("/")}` : path;
  }

  function relativeTime(seconds) {
    const diff = Math.max(0, Math.floor(Date.now() / 1000 - Number(seconds || 0)));
    if (diff < 60) return "just now";
    if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
    if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
    if (diff < 86400 * 30) return `${Math.floor(diff / 86400)}d ago`;
    return new Date(Number(seconds) * 1000).toLocaleDateString();
  }

  function toast(message, isError = false) {
    el.toast.textContent = message;
    el.toast.classList.toggle("error", isError);
    el.toast.hidden = false;
    clearTimeout(state.toastTimer);
    state.toastTimer = setTimeout(() => {
      el.toast.hidden = true;
    }, isError ? 6000 : 3200);
  }

  function setConnection(status, text) {
    el.connection.dataset.state = status;
    el.connectionText.textContent = text;
  }

  function applyTheme(theme) {
    document.documentElement.dataset.theme = theme === "light" ? "light" : "dark";
    localStorage.setItem(THEME_KEY, theme === "light" ? "light" : "dark");
  }

  /* ------------------------------------------------------------------ */
  /* API access                                                          */
  /* ------------------------------------------------------------------ */

  function apiUrl(path) {
    const url = new URL(path, location.origin);
    if (state.window) url.searchParams.set("window", state.window);
    return `${url.pathname}${url.search}`;
  }

  async function api(path, options = {}) {
    const headers = { Authorization: `Bearer ${state.token}` };
    let body;
    if (options.body !== undefined) {
      headers["Content-Type"] = "application/json";
      body = JSON.stringify(options.body);
    }
    let response;
    try {
      response = await fetch(apiUrl(path), {
        method: options.method || "GET",
        headers,
        body,
        cache: "no-store",
      });
    } catch (err) {
      throw new ApiFailure(`Cannot reach hiveField: ${err.message}`, 0);
    }
    if (response.status === 401) {
      handleUnauthorized();
      throw new ApiFailure("Invalid API token", 401);
    }
    let payload = null;
    try {
      payload = await response.json();
    } catch {
      // A non-JSON response (e.g. a 204) has no data.
    }
    if (!response.ok || !payload || payload.ok === false) {
      throw new ApiFailure(
        (payload && payload.error) || `HTTP ${response.status}`,
        response.status,
      );
    }
    return payload.data;
  }

  function handleUnauthorized() {
    if (!state.connected && !el.gate.hidden) return;
    state.connected = false;
    stopPolling();
    showGate("That token is no longer valid. Paste the current token from the app.");
  }

  function showGate(message = "") {
    el.gate.hidden = false;
    el.gateError.textContent = message;
    el.tokenInput.focus();
    el.tokenInput.select();
  }

  function hideGate() {
    el.gate.hidden = true;
    el.gateError.textContent = "";
  }

  function takeTokenFromUrl() {
    let token = "";
    if (location.hash.length > 1) {
      const params = new URLSearchParams(location.hash.slice(1));
      token = params.get("token") || "";
    }
    if (!token) {
      const params = new URLSearchParams(location.search);
      token = params.get("token") || "";
    }
    if (token || location.hash || location.search) {
      // Never leave the token in the address bar / history.
      history.replaceState(null, "", location.pathname);
    }
    return token.trim();
  }

  /* ------------------------------------------------------------------ */
  /* Connection lifecycle                                                */
  /* ------------------------------------------------------------------ */

  async function connect(token) {
    state.token = token.trim();
    el.gateError.textContent = "";
    try {
      await api("/v1/info");
    } catch (err) {
      showGate(
        err.status === 401
          ? "That token was rejected. Check `hivefield --api-info` and try again."
          : err.message,
      );
      return false;
    }
    localStorage.setItem(TOKEN_KEY, state.token);
    hideGate();
    el.app.hidden = false;
    state.connected = true;
    setConnection("live", "live");
    await refreshWindows();
    await Promise.allSettled([refreshState(), refreshGit()]);
    startPolling();
    return true;
  }

  function startPolling() {
    stopPolling();
    state.timers.push(setInterval(refreshState, 1200));
    state.timers.push(setInterval(pollOutput, OUTPUT_POLL_MS));
    state.timers.push(setInterval(refreshGit, 4000));
    state.timers.push(setInterval(refreshWindows, 6000));
  }

  function stopPolling() {
    for (const timer of state.timers) clearInterval(timer);
    state.timers = [];
  }

  /* ------------------------------------------------------------------ */
  /* State polling                                                       */
  /* ------------------------------------------------------------------ */

  async function refreshState() {
    if (state.stateBusy || !state.connected || document.hidden) return;
    state.stateBusy = true;
    try {
      const data = await api("/v1/state");
      state.panes = Array.isArray(data.panes) ? data.panes : [];
      state.sessions = Array.isArray(data.sessions) ? data.sessions : [];
      state.parked = Array.isArray(data.parked) ? data.parked : [];
      state.workspace = data.workspace || state.workspace;
      state.broadcasting = Boolean(data.broadcasting);
      state.sidebarVisible = Boolean(data.sidebarVisible);
      syncSelection();
      renderPanes();
      renderWorkspaces();
      renderStats();
      renderToggles();
      renderTerminalHeader();
      const cwd = state.workspace.cwd || null;
      if (cwd !== state.filesProject) {
        state.filesProject = cwd;
        state.filePath = "";
        state.fileCwd = "";
        el.fileView.hidden = true;
        void refreshFiles();
      }
      if (state.lastError) {
        state.lastError = null;
        setConnection("live", "live");
      }
    } catch (err) {
      state.lastError = err.message;
      setConnection("error", err.status === 0 ? "offline" : "error");
      if (err.status !== 401) toast(err.message, true);
    } finally {
      state.stateBusy = false;
    }
  }

  function syncSelection() {
    if (state.selectedSession !== null) {
      const still = state.sessions.some((session) => session.id === state.selectedSession);
      if (still) return;
      state.selectedSession = null;
      clearOutput();
    }
    const active = state.panes.find((pane) => pane.active && pane.sessionId !== null);
    const first = state.panes.find((pane) => pane.sessionId !== null);
    const pick = active || first;
    if (pick) selectSession(pick.sessionId);
  }

  function selectSession(sessionId) {
    if (sessionId === null || sessionId === undefined) return;
    if (state.selectedSession === sessionId && state.outputSession === sessionId) {
      // Already attached; just make sure the view reflects the selection.
      renderPanes();
      renderTerminalHeader();
      return;
    }
    state.selectedSession = sessionId;
    clearOutput();
    state.outputSession = sessionId;
    el.terminalOutput.hidden = false;
    el.terminalEmpty.hidden = true;
    renderPanes();
    renderTerminalHeader();
    void loadTail(sessionId);
  }

  function clearOutput() {
    el.terminalOutput.textContent = "";
    state.outputOffset = 0;
    state.outputSession = null;
  }

  function deselectSession() {
    state.selectedSession = null;
    state.outputSession = null;
    state.outputOffset = 0;
    el.terminalOutput.textContent = "";
    el.terminalOutput.hidden = true;
    el.terminalEmpty.hidden = false;
    renderPanes();
    renderTerminalHeader();
  }

  async function loadTail(sessionId) {
    state.tailBusy = true;
    try {
      const data = await api(
        `/v1/sessions/${sessionId}/output?tail=1&limit=65536&stripAnsi=1`,
      );
      if (state.selectedSession !== sessionId) return;
      el.terminalOutput.textContent = normalizeOutput(data.data || "").slice(-MAX_OUTPUT_CHARS);
      state.outputOffset = data.next;
      scrollOutputToBottom();
    } catch (err) {
      if (err.status === 404) {
        deselectSession();
      } else if (err.status !== 401) {
        toast(`Could not read session ${sessionId}: ${err.message}`, true);
      }
    } finally {
      state.tailBusy = false;
    }
  }

  async function pollOutput() {
    if (!state.connected || document.hidden) return;
    const sessionId = state.selectedSession;
    if (
      sessionId === null ||
      state.outputBusy ||
      state.tailBusy ||
      state.outputSession !== sessionId
    ) {
      return;
    }
    state.outputBusy = true;
    try {
      const data = await api(
        `/v1/sessions/${sessionId}/output?offset=${state.outputOffset}&limit=65536&stripAnsi=1`,
      );
      if (state.selectedSession !== sessionId) return;
      if (data.truncated) {
        // The ring buffer dropped old bytes; keep the view coherent.
        el.terminalOutput.textContent = "";
        state.outputOffset = data.start;
      }
      if (data.data) appendOutput(data.data);
      state.outputOffset = data.next;
    } catch (err) {
      if (err.status === 404) deselectSession();
    } finally {
      state.outputBusy = false;
    }
  }

  function normalizeOutput(text) {
    return text.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  }

  function appendOutput(text) {
    const nearBottom =
      el.terminalOutput.scrollTop + el.terminalOutput.clientHeight >=
      el.terminalOutput.scrollHeight - 48;
    const combined = (el.terminalOutput.textContent + normalizeOutput(text)).slice(
      -MAX_OUTPUT_CHARS,
    );
    el.terminalOutput.textContent = combined;
    if (nearBottom) scrollOutputToBottom();
  }

  function scrollOutputToBottom() {
    el.terminalOutput.scrollTop = el.terminalOutput.scrollHeight;
  }

  /* ------------------------------------------------------------------ */
  /* Rendering: panes, workspaces, stats                                 */
  /* ------------------------------------------------------------------ */

  function paneForSession(sessionId) {
    return state.panes.find((pane) => pane.sessionId === sessionId) || null;
  }

  function renderPanes() {
    el.paneEmpty.hidden = state.panes.length > 0;
    el.paneList.innerHTML = state.panes
      .map((pane) => {
        const selected = pane.sessionId !== null && pane.sessionId === state.selectedSession;
        const badges = [
          pane.active ? '<span class="badge active">active</span>' : "",
          pane.maximized ? '<span class="badge">maximized</span>' : "",
          pane.parked ? '<span class="badge parked">parked</span>' : "",
        ].join("");
        return `
          <div class="pane${selected ? " selected" : ""}" role="listitem" tabindex="0"
               data-pane="${escapeHtml(pane.id)}"
               data-session="${pane.sessionId === null ? "" : pane.sessionId}"
               title="${escapeHtml(pane.cwd || "")}">
            <div class="pane-main">
              <span class="pane-title">${escapeHtml(pane.title || "pane")}</span>
              <span class="pane-meta">${escapeHtml(pane.mode || "raw")}${
                pane.sessionId !== null ? ` · session #${pane.sessionId}` : " · no session"
              }</span>
              <span class="pane-cwd">${escapeHtml(
                shortPath(pane.cwd, state.workspace.cwd),
              )}</span>
              ${badges ? `<div class="pane-badges">${badges}</div>` : ""}
            </div>
            <div class="pane-actions">
              <button type="button" data-act="focus" title="Focus in desktop">◎</button>
              <button type="button" data-act="split" title="Split right">⇥</button>
              <button type="button" data-act="close" title="Close pane">✕</button>
            </div>
          </div>`;
      })
      .join("");
  }

  function renderWorkspaces() {
    const slots = new Map();
    for (const entry of state.workspace.slots || []) slots.set(entry.slot, entry);
    const current = state.workspace.slot || 1;
    let html = "";
    for (let slot = 1; slot <= 10; slot += 1) {
      const entry = slots.get(slot);
      const classes = ["workspace"];
      if (slot === current) classes.push("current");
      if (!entry || (!entry.hasLayout && !entry.name)) classes.push("empty");
      const label = entry && entry.name ? entry.name : `${slot}`;
      const title = entry
        ? `Workspace ${slot}${entry.name ? ` · ${entry.name}` : ""}${
            entry.hasLayout ? " · saved" : ""
          }`
        : `Workspace ${slot} (empty)`;
      html += `<button type="button" class="${classes.join(
        " ",
      )}" data-slot="${slot}" title="${escapeHtml(title)}">${escapeHtml(label)}</button>`;
    }
    el.workspaceStrip.innerHTML = html;
  }

  function renderStats() {
    const changes = countChanges();
    el.statPanes.textContent = state.panes.length;
    el.statSessions.textContent = state.sessions.length;
    el.statChanges.textContent = changes;
    const branch = state.git && state.git.branch ? state.git.branch : "—";
    el.statBranch.textContent = branch;
    el.projectCwd.textContent = state.workspace.cwd || "no project directory";
    el.projectCwd.title = state.workspace.cwd || "";
  }

  function renderToggles() {
    el.broadcastToggle.checked = state.broadcasting;
    el.sidebarToggle.checked = state.sidebarVisible;
  }

  function renderTerminalHeader() {
    const pane = state.selectedSession !== null ? paneForSession(state.selectedSession) : null;
    const session = state.selectedSession !== null
      ? state.sessions.find((entry) => entry.id === state.selectedSession)
      : null;
    if (!pane && !session) {
      el.terminalHeading.textContent = "Terminal";
      el.terminalMeta.textContent = "";
      el.terminalOutput.hidden = true;
      el.terminalEmpty.hidden = false;
      setTerminalButtonsEnabled(false);
      return;
    }
    el.terminalHeading.textContent = pane ? pane.title : `session #${state.selectedSession}`;
    const parts = [];
    if (pane && pane.mode) parts.push(pane.mode);
    parts.push(`session #${state.selectedSession}`);
    const cwd = (session && session.cwd) || (pane && pane.cwd);
    if (cwd) parts.push(shortPath(cwd));
    el.terminalMeta.textContent = parts.join(" · ");
    setTerminalButtonsEnabled(true);
  }

  function setTerminalButtonsEnabled(enabled) {
    for (const button of [el.terminalFocus, el.terminalClear, el.terminalClose]) {
      button.disabled = !enabled;
    }
  }

  /* ------------------------------------------------------------------ */
  /* Layout interactions                                                 */
  /* ------------------------------------------------------------------ */

  async function doPaneAction(action, pane) {
    try {
      if (action === "focus") {
        await api(`/v1/panes/${encodeURIComponent(pane.id)}/focus`, { method: "POST" });
        toast(`Focused “${pane.title}” in the desktop window.`);
      } else if (action === "split") {
        await api(`/v1/panes/${encodeURIComponent(pane.id)}/split`, {
          method: "POST",
          body: { mode: el.newMode.value, direction: "right" },
        });
        toast(`Split “${pane.title}” with a new ${el.newMode.value} pane.`);
      } else if (action === "close") {
        if (!confirm(`Close pane “${pane.title}” and kill its session?`)) return;
        await api(`/v1/panes/${encodeURIComponent(pane.id)}`, { method: "DELETE" });
        if (pane.sessionId === state.selectedSession) deselectSession();
        toast(`Closed “${pane.title}”.`);
      }
      await refreshState();
    } catch (err) {
      if (err.status !== 401) toast(err.message, true);
    }
  }

  async function createPane() {
    try {
      await api("/v1/panes", { method: "POST", body: { mode: el.newMode.value } });
      toast(`Opened a new ${el.newMode.value} pane.`);
      await refreshState();
    } catch (err) {
      if (err.status !== 401) toast(err.message, true);
    }
  }

  async function switchWorkspace(slot) {
    try {
      await api("/v1/workspaces/switch", { method: "POST", body: { slot } });
      state.selectedSession = null;
      clearOutput();
      await refreshState();
      toast(`Switched to workspace ${slot}.`);
    } catch (err) {
      if (err.status !== 401) toast(err.message, true);
    }
  }

  async function setBroadcast(enabled) {
    try {
      const data = await api("/v1/broadcast", { method: "PUT", body: { enabled } });
      state.broadcasting = Boolean(data.enabled);
      renderToggles();
      toast(`Broadcast input ${state.broadcasting ? "enabled" : "disabled"}.`);
    } catch (err) {
      renderToggles();
      if (err.status !== 401) toast(err.message, true);
    }
  }

  async function setSidebar(visible) {
    try {
      const data = await api("/v1/sidebar", { method: "PUT", body: { visible } });
      state.sidebarVisible = Boolean(data.visible);
      renderToggles();
      toast(`Desktop sidebar ${state.sidebarVisible ? "shown" : "hidden"}.`);
    } catch (err) {
      renderToggles();
      if (err.status !== 401) toast(err.message, true);
    }
  }

  async function sendInput(text, submit = true) {
    if (state.selectedSession === null) {
      toast("Select a pane first.", true);
      return;
    }
    if (!text && !submit) return;
    const data = submit ? `${text}\r` : text;
    try {
      await api(`/v1/sessions/${state.selectedSession}/input`, {
        method: "POST",
        body: { data },
      });
    } catch (err) {
      if (err.status !== 401) toast(err.message, true);
    }
  }

  async function sendKey(key) {
    if (state.selectedSession === null) {
      toast("Select a pane first.", true);
      return;
    }
    try {
      await api(`/v1/sessions/${state.selectedSession}/key`, {
        method: "POST",
        body: { key },
      });
    } catch (err) {
      if (err.status !== 401) toast(err.message, true);
    }
  }

  /* ------------------------------------------------------------------ */
  /* Git                                                                 */
  /* ------------------------------------------------------------------ */

  function countChanges() {
    const git = state.git;
    if (!git) return 0;
    return (
      (git.staged || []).length +
      (git.unstaged || []).length +
      (git.untracked || []).length +
      (git.conflicted || []).length
    );
  }

  async function refreshGit() {
    if (state.gitBusy || !state.connected || document.hidden) return;
    state.gitBusy = true;
    try {
      const [status, log] = await Promise.all([
        api("/v1/git/status"),
        api("/v1/git/log?limit=8"),
      ]);
      state.git = status;
      state.gitLog = Array.isArray(log) ? log : [];
      renderGit();
      renderStats();
    } catch (err) {
      if (err.status !== 401) {
        el.gitSummary.textContent = `Git unavailable: ${err.message}`;
      }
    } finally {
      state.gitBusy = false;
    }
  }

  function renderGit() {
    const git = state.git || {};
    if (!git.root) {
      el.gitSummary.textContent = "Not a git repository (or git is unavailable).";
      el.gitChanges.innerHTML = "";
      el.gitLog.innerHTML = "";
      return;
    }
    const branch = git.detached ? "detached HEAD" : git.branch || "no branch";
    const sync = [
      git.ahead ? `<span class="ahead">↑${git.ahead}</span>` : "",
      git.behind ? `<span class="behind">↓${git.behind}</span>` : "",
    ]
      .filter(Boolean)
      .join(" ");
    el.gitSummary.innerHTML = `
      <div class="git-line"><span class="git-branch">${escapeHtml(branch)}</span><span>${sync}</span></div>
      <div class="git-line"><span>${escapeHtml(shortPath(git.root, state.workspace.cwd))}</span><span>${countChanges()} changed</span></div>
      ${git.upstream ? `<div class="git-line"><span>${escapeHtml(git.upstream)}</span><span></span></div>` : ""}
    `;

    const sections = [
      ["conflicted", "Conflicts", "!"],
      ["staged", "Staged", "●"],
      ["unstaged", "Changes", "●"],
      ["untracked", "Untracked", "?"],
    ];
    let html = "";
    for (const [key, label, glyph] of sections) {
      const files = git[key] || [];
      if (!files.length) continue;
      html += `<div class="section-label">${label} (${files.length})</div>`;
      for (const file of files) {
        html += `<button type="button" class="file-row" data-path="${escapeHtml(
          file.path,
        )}" title="${escapeHtml(file.path)}">
          <span class="code">${escapeHtml(glyph)}</span>
          <span class="path">${escapeHtml(file.path)}</span>
        </button>`;
      }
    }
    el.gitChanges.innerHTML = html;

    el.gitLog.innerHTML = (state.gitLog || [])
      .map(
        (commit) => `<li class="commit">
          <div class="commit-subject" title="${escapeHtml(commit.subject)}">${escapeHtml(
            commit.subject,
          )}</div>
          <div class="commit-meta"><span class="commit-hash">${escapeHtml(
            commit.shortHash,
          )}</span> · ${escapeHtml(commit.author)} · ${relativeTime(commit.time)}</div>
        </li>`,
      )
      .join("");
  }

  async function openRepoFile(relativePath) {
    if (!state.git || !state.git.root) return;
    const absolute = `${state.git.root.replace(/[/\\]$/, "")}/${relativePath}`;
    await openFile(absolute, relativePath);
  }

  /* ------------------------------------------------------------------ */
  /* Files                                                               */
  /* ------------------------------------------------------------------ */

  async function refreshFiles(path) {
    if (state.filesBusy || !state.connected) return;
    if (typeof path === "string") state.filePath = path;
    state.filesBusy = true;
    try {
      const query = new URLSearchParams();
      if (state.filePath) query.set("path", state.filePath);
      const suffix = query.toString() ? `?${query}` : "";
      const data = await api(`/v1/files${suffix}`);
      state.fileCwd = data.path;
      renderFiles(data);
    } catch (err) {
      if (err.status !== 401) toast(`Files: ${err.message}`, true);
    } finally {
      state.filesBusy = false;
    }
  }

  function renderFiles(data) {
    el.filesBreadcrumb.textContent = shortPath(data.path, state.workspace.cwd);
    el.filesBreadcrumb.title = data.path || "";
    const entries = Array.isArray(data.entries) ? data.entries : [];
    el.fileList.innerHTML =
      entries
        .map((entry) => {
          const glyph = entry.isDir ? "▸" : "·";
          return `<button type="button" class="file-row${entry.isDir ? " dir" : ""}"
            data-dir="${entry.isDir ? escapeHtml(entry.path) : ""}"
            data-file="${entry.isDir ? "" : escapeHtml(entry.path)}"
            data-name="${escapeHtml(entry.name)}"
            title="${escapeHtml(entry.path)}">
            <span class="glyph">${glyph}</span>
            <span class="path">${escapeHtml(entry.name)}</span>
          </button>`;
        })
        .join("") || '<p class="empty">Empty directory.</p>';
  }

  async function openFile(path, name) {
    try {
      const data = await api(`/v1/files/content?path=${encodeURIComponent(path)}`);
      if (data.content.length > MAX_OUTPUT_CHARS) {
        el.fileViewContent.textContent =
          data.content.slice(0, MAX_OUTPUT_CHARS) + "\n\n… (truncated in this view)";
      } else {
        el.fileViewContent.textContent = data.content;
      }
      el.fileViewName.textContent = name || data.path;
      el.fileViewName.title = data.path;
      el.fileView.hidden = false;
    } catch (err) {
      if (err.status !== 401) toast(`Cannot open file: ${err.message}`, true);
    }
  }

  /* ------------------------------------------------------------------ */
  /* Windows                                                             */
  /* ------------------------------------------------------------------ */

  async function refreshWindows() {
    if (!state.connected) return;
    try {
      const windows = await api("/v1/windows");
      state.windows = Array.isArray(windows) ? windows : [];
      if (state.window && !state.windows.some((win) => win.label === state.window)) {
        state.window = null;
        state.selectedSession = null;
        clearOutput();
      }
      if (!state.window && state.windows.length) {
        const focused = state.windows.find((win) => win.focused);
        const main = state.windows.find((win) => win.label === "main");
        state.window = (focused || main || state.windows[0]).label;
      }
      renderWindowPicker();
    } catch (err) {
      if (err.status !== 401) setConnection("error", "error");
    }
  }

  function renderWindowPicker() {
    const multiple = state.windows.length > 1;
    el.windowPicker.hidden = !multiple;
    if (!multiple) return;
    el.windowSelect.innerHTML = state.windows
      .map(
        (win) =>
          `<option value="${escapeHtml(win.label)}"${win.label === state.window ? " selected" : ""}>${escapeHtml(
            win.label,
          )}${win.cwd ? ` · ${escapeHtml(shortPath(win.cwd))}` : ""}</option>`,
      )
      .join("");
  }

  /* ------------------------------------------------------------------ */
  /* Events                                                              */
  /* ------------------------------------------------------------------ */

  function wireEvents() {
    el.gateForm.addEventListener("submit", async (event) => {
      event.preventDefault();
      const token = el.tokenInput.value.trim();
      if (!token) {
        el.gateError.textContent = "Paste the API token to connect.";
        return;
      }
      el.gateError.textContent = "Connecting…";
      await connect(token);
    });

    el.tokenButton.addEventListener("click", () => {
      el.tokenInput.value = state.token;
      showGate("");
    });

    el.themeToggle.addEventListener("click", () => {
      applyTheme(document.documentElement.dataset.theme === "light" ? "dark" : "light");
    });

    el.windowSelect.addEventListener("change", async () => {
      state.window = el.windowSelect.value;
      state.selectedSession = null;
      state.filesProject = null;
      clearOutput();
      deselectSession();
      await Promise.allSettled([refreshState(), refreshGit(), refreshFiles("")]);
    });

    el.paneList.addEventListener("click", (event) => {
      const row = event.target.closest(".pane");
      if (!row) return;
      const pane = state.panes.find((entry) => entry.id === row.dataset.pane);
      if (!pane) return;
      const button = event.target.closest("button[data-act]");
      if (button) {
        event.stopPropagation();
        void doPaneAction(button.dataset.act, pane);
        return;
      }
      if (pane.sessionId === null) {
        toast("This pane has no live session.");
        return;
      }
      selectSession(pane.sessionId);
    });
    el.paneList.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      const row = event.target.closest(".pane");
      if (!row) return;
      event.preventDefault();
      row.click();
    });

    el.newPane.addEventListener("click", () => void createPane());
    el.splitPane.addEventListener("click", () => {
      const pane =
        (state.selectedSession !== null && paneForSession(state.selectedSession)) ||
        state.panes.find((entry) => entry.active) ||
        state.panes[0];
      if (!pane) {
        void createPane();
        return;
      }
      void doPaneAction("split", pane);
    });

    el.workspaceStrip.addEventListener("click", (event) => {
      const button = event.target.closest("button[data-slot]");
      if (button) void switchWorkspace(Number(button.dataset.slot));
    });

    el.broadcastToggle.addEventListener("change", () =>
      void setBroadcast(el.broadcastToggle.checked),
    );
    el.sidebarToggle.addEventListener("change", () => void setSidebar(el.sidebarToggle.checked));

    el.terminalClear.addEventListener("click", () => {
      el.terminalOutput.textContent = "";
    });
    el.terminalFocus.addEventListener("click", () => {
      const pane = paneForSession(state.selectedSession);
      if (pane) void doPaneAction("focus", pane);
    });
    el.terminalClose.addEventListener("click", () => {
      const pane = paneForSession(state.selectedSession);
      if (pane) void doPaneAction("close", pane);
    });

    el.sendInput.addEventListener("click", () => {
      void sendInput(el.terminalInput.value, false);
      el.terminalInput.value = "";
    });

    el.terminalInput.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.shiftKey) {
        event.preventDefault();
        const value = el.terminalInput.value;
        el.terminalInput.value = "";
        if (value) {
          state.inputHistory.push(value);
          state.historyIndex = state.inputHistory.length;
        }
        void sendInput(value, true);
        return;
      }
      if (event.key === "ArrowUp" && el.terminalInput.value === "" && state.inputHistory.length) {
        event.preventDefault();
        state.historyIndex = Math.max(0, state.historyIndex - 1);
        el.terminalInput.value = state.inputHistory[state.historyIndex] || "";
        return;
      }
      if (
        event.key === "ArrowDown" &&
        el.terminalInput.value === "" &&
        state.historyIndex < state.inputHistory.length
      ) {
        event.preventDefault();
        state.historyIndex = Math.min(state.inputHistory.length, state.historyIndex + 1);
        el.terminalInput.value = state.inputHistory[state.historyIndex] || "";
      }
    });

    el.keyRow.addEventListener("click", (event) => {
      const button = event.target.closest("button[data-key]");
      if (button) void sendKey(button.dataset.key);
    });

    el.gitRefresh.addEventListener("click", () => void refreshGit());
    el.gitChanges.addEventListener("click", (event) => {
      const button = event.target.closest("button[data-path]");
      if (button) void openRepoFile(button.dataset.path);
    });

    el.filesRoot.addEventListener("click", () => void refreshFiles(""));
    el.filesRefresh.addEventListener("click", () => void refreshFiles());
    el.fileList.addEventListener("click", (event) => {
      const button = event.target.closest("button.file-row");
      if (!button) return;
      if (button.dataset.dir) {
        void refreshFiles(button.dataset.dir);
      } else if (button.dataset.file) {
        void openFile(button.dataset.file, button.dataset.name);
      }
    });
    el.fileViewClose.addEventListener("click", () => {
      el.fileView.hidden = true;
    });
  }

  /* ------------------------------------------------------------------ */
  /* Boot                                                                */
  /* ------------------------------------------------------------------ */

  function boot() {
    applyTheme(localStorage.getItem(THEME_KEY) || "dark");
    wireEvents();
    setTerminalButtonsEnabled(false);
    el.terminalOutput.hidden = true;
    el.terminalEmpty.hidden = false;
    const token = takeTokenFromUrl() || localStorage.getItem(TOKEN_KEY) || "";
    if (!token) {
      showGate("");
      return;
    }
    void connect(token);
  }

  boot();
})();
