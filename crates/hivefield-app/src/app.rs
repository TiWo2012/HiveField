//! Windowed application: winit event loop, Vulkan swapping, PTY wiring and
//! the custom-drawn UI (tab bar, status bar, search bar, palette, help).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hivefield_gfx::{ClearValue, Rhi, SurfaceId, SurfaceTarget, WindowTarget};
use hivefield_gfx_vk::{VkBackend, VkOptions};
use hivefield_render::{
    CellMetrics, Rect as DrawRect, Renderer, Rgba, TerminalCache, TerminalStyle, TerminalView,
    Theme,
};
use hivefield_term::{
    encode_key, encode_mouse, encode_paste, link_at, Key, Mods, MouseButton, MouseEventKind,
    MouseMode, Search, Selection, SelectionMode, Term,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{
    ElementState, Ime, KeyEvent, MouseButton as WinitMouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};
use winit::window::{CursorIcon, UserAttentionType, Window, WindowId};

use crate::agents::{self, Agent, CustomAgent};
use crate::awareness::{AgentState, Awareness};
use crate::blocks::{self, BlockMark, CommandBlock};
use crate::commands::{self, Command};
use crate::config::{self, PersistedSettings};
use crate::envs::{self, EnvProfile};
use crate::files::{self, FileEntry};
use crate::gitgraph;
use crate::gitinfo::{self, GitSummary, RemoteAction, ResetMode};
use crate::keybindings::{self, KeyChord, Keybindings};
use crate::keys;
use crate::layout::{self, Axis, PaneId, Tab};
use crate::notify::{self, NotificationConfig};
use crate::nplugins::{self, PluginCommand, PluginManifestSummary};
use crate::session::{spawn_session, EventSink, Session, SpawnOptions, UserEvent};
use crate::snippets::{self, Snippet};
use crate::splash::{self, SplashHit, SplashLayout};
use crate::text_input::TextInput;
use crate::tmux;
use crate::todo;
use crate::transcript;
use crate::ui::{self, Box2, TabHit};
use crate::updater;
use crate::workspace_store::{
    self, SavedAxis, SavedLayout, SavedSlot, SavedTab, SavedWorkspace, WORKSPACE_SLOTS,
};
use crate::worktree;
use crate::Options;

mod a11y;
mod editors;

const BLINK: Duration = Duration::from_millis(530);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Dwell time in the left-edge strip before the auto-revealed sidebar opens,
/// so pointer travel to select text near the pane's left edge does not grab it.
const SIDEBAR_REVEAL_DELAY: Duration = Duration::from_millis(200);
const UI_PX: f32 = 13.0;
/// Maximum PTY bytes fed to any one pane's VT parser per frame. Output beyond
/// this stays buffered in the session and is drained on following frames, so
/// four flooding panes cannot monopolize the UI thread for a whole frame.
const PTY_FRAME_BYTES: usize = 32 * 1024;

struct PaneState {
    term: Term,
    session: Session,
    /// Directory the shell was started in (fallback when the live cwd isn't
    /// readable).
    cwd: Option<PathBuf>,
    title: String,
    scroll_offset: usize,
    selection: Option<Selection>,
    select_dragging: bool,
    exited: Option<i32>,
    cols: usize,
    rows: usize,
    had_output: bool,
    /// Output arrived while this pane's tab was in the background.
    has_activity: bool,
    /// Absolute buffer lines where OSC 133 prompt marks (`133;A`) arrived.
    prompt_marks: Vec<usize>,
    /// tmux session backing this pane (persistent sessions); killed on close.
    tmux_session: Option<String>,
    /// Docker container backing this pane (execution environments).
    container: Option<String>,
    /// All OSC 133 marks (A/B/C/D) with absolute line, column and exit code;
    /// used to derive command blocks.
    block_marks: Vec<BlockMark>,
    /// Output-derived activity tracker for the sessions sidebar/notifications.
    awareness: Awareness,
    /// Cached per-pane quads; reused on frames where this pane didn't change.
    render_cache: Option<TerminalCache>,
    /// Throwaway git worktree this pane's agent runs in, if any.
    worktree: Option<PathBuf>,
    /// Repository the worktree belongs to.
    worktree_repo: Option<PathBuf>,
    /// When true, closing this pane keeps the worktree on disk.
    worktree_kept: bool,
}

/// Kill a pane's PTY and its external backing resources (tmux session,
/// container). Used on pane-removal paths; quitting the app keeps tmux
/// sessions alive so they can be re-attached next launch.
fn terminate_pane(p: &mut PaneState) {
    p.session.kill();
    if let Some(name) = p.tmux_session.take() {
        tmux::kill_session(&name);
    }
    if let Some(name) = p.container.take() {
        envs::cleanup_container(&name);
    }
}

struct SearchUi {
    query: String,
    case_sensitive: bool,
    regex: bool,
    whole_word: bool,
    result: Option<Search>,
    error: Option<String>,
    pane: PaneId,
}

#[derive(Clone, Debug, PartialEq)]
enum PaletteEntry {
    Command {
        cmd: Command,
        label: &'static str,
        shortcut: String,
    },
    Snippet {
        index: usize,
        label: String,
    },
    Agent {
        index: usize,
        axis: Option<Axis>,
        label: String,
    },
    Env {
        index: usize,
        axis: Option<Axis>,
        label: String,
    },
    Plugin {
        index: usize,
        label: String,
    },
    RemoveEnv {
        index: usize,
        label: String,
    },
}

impl PaletteEntry {
    fn label(&self) -> &str {
        match self {
            PaletteEntry::Command { label, .. } => label,
            PaletteEntry::Snippet { label, .. } => label,
            PaletteEntry::Agent { label, .. } => label,
            PaletteEntry::Env { label, .. } => label,
            PaletteEntry::Plugin { label, .. } => label,
            PaletteEntry::RemoveEnv { label, .. } => label,
        }
    }
    fn shortcut(&self) -> &str {
        match self {
            PaletteEntry::Command { shortcut, .. } => shortcut,
            PaletteEntry::Snippet { .. } => "",
            PaletteEntry::Agent { .. } => "",
            PaletteEntry::Env { .. } => "",
            PaletteEntry::Plugin { .. } | PaletteEntry::RemoveEnv { .. } => "",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FormAction {
    AddDockerEnv,
    AddSshEnv,
    EditEnv(usize),
    AddSnippet,
    EditSnippet(usize),
    /// `None` adds a new custom agent; `Some(id)` edits that agent (built-in
    /// agents become a custom override with the same id).
    EditAgent(Option<String>),
    AddPlugin,
    EditPlugin(String),
    GitCommit,
    GitDiscardConfirm,
    GitDiscardPathConfirm {
        path: String,
        untracked: bool,
    },
    GitNewBranch,
    GitRollbackConfirm {
        commit: String,
        subject: String,
        mode: ResetMode,
    },
    GitCheckoutCommitConfirm {
        commit: String,
        subject: String,
    },
    EditWorktreeBase,
    SaveTranscript,
    WorktreeCommit(PaneId),
    WorktreeLand(PaneId),
    WorktreeRemoveConfirm(PaneId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitTab {
    Changes,
    Branches,
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitChangeGroup {
    Staged,
    Unstaged,
    Untracked,
    Conflicted,
}

impl GitChangeGroup {
    fn stage_label(self) -> &'static str {
        match self {
            GitChangeGroup::Staged => "Unstage",
            _ => "Stage",
        }
    }
}

#[derive(Clone, Debug)]
enum GitChangeRow {
    Header {
        label: String,
    },
    File {
        path: String,
        badge: char,
        group: GitChangeGroup,
    },
}

#[derive(Clone, Debug)]
enum GitBranchRow {
    Header(String),
    Local {
        name: String,
        upstream: Option<String>,
        current: bool,
    },
    Remote {
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormFieldKind {
    Text,
    Multiline,
    Toggle,
}

#[derive(Clone, Debug)]
struct FormField {
    label: String,
    kind: FormFieldKind,
    input: TextInput,
    toggle: bool,
}

impl FormField {
    fn text(label: &str, value: &str) -> Self {
        Self {
            label: label.to_string(),
            kind: FormFieldKind::Text,
            input: TextInput::with_text(value, false),
            toggle: false,
        }
    }
    fn multiline(label: &str, value: &str) -> Self {
        Self {
            label: label.to_string(),
            kind: FormFieldKind::Multiline,
            input: TextInput::with_text(value, true),
            toggle: false,
        }
    }
    fn toggle(label: &str, value: bool) -> Self {
        Self {
            label: label.to_string(),
            kind: FormFieldKind::Toggle,
            input: TextInput::new(false),
            toggle: value,
        }
    }
    fn value(&self) -> String {
        self.input.text().trim().to_string()
    }
    fn raw(&self) -> &str {
        self.input.text()
    }
}

#[derive(Clone)]
struct FormUi {
    title: String,
    fields: Vec<FormField>,
    current: usize,
    action: FormAction,
    error: Option<String>,
}

struct PaletteUi {
    query: String,
    selected: usize,
    scroll: usize,
    items: Vec<PaletteEntry>,
}

/// Modal folder browser opened by "Open directory…" (Ctrl+Shift+O).
struct DirPickerUi {
    /// Directory currently being browsed.
    dir: PathBuf,
    /// Editable path field; Enter navigates to a typed path, or activates the
    /// selected row when the text still matches `dir`.
    input: String,
    /// Subdirectories of `dir` (`dir` itself, ".." and these are the rows).
    entries: Vec<FileEntry>,
    selected: usize,
    scroll: usize,
    error: Option<String>,
}

impl DirPickerUi {
    fn row_count(&self) -> usize {
        2 + self.entries.len()
    }
}

#[derive(Clone, Copy)]
struct CellHit {
    row: usize,
    col: usize,
    abs_line: usize,
}

struct TabDrag {
    from: usize,
    target: usize,
    pointer: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarSource {
    Agent(usize),
    Shell,
}

#[derive(Clone, Debug)]
struct SidebarSourceRow {
    source: SidebarSource,
    label: String,
    is_default: bool,
}

struct AgentDrag {
    source: SidebarSource,
    pointer: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct AgentDropTarget {
    pane: PaneId,
    axis: Axis,
    before: bool,
    preview: layout::Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsPage {
    General,
    Agents,
    Snippets,
    Envs,
    Plugins,
    Keybindings,
    Updates,
}

impl SettingsPage {
    fn tab_index(self) -> usize {
        match self {
            SettingsPage::General => 0,
            SettingsPage::Agents => 1,
            SettingsPage::Snippets => 2,
            SettingsPage::Envs => 3,
            SettingsPage::Plugins => 4,
            SettingsPage::Keybindings => 5,
            SettingsPage::Updates => 6,
        }
    }
}

/// State of the Settings -> Updates page. All network/download/apply work
/// happens on worker threads; results arrive as update `UserEvent`s.
#[derive(Clone, Debug, PartialEq)]
enum UpdateUiState {
    Idle,
    Checking,
    UpToDate,
    Available(updater::UpdateInfo),
    Downloading(updater::UpdateInfo),
    Installing {
        info: updater::UpdateInfo,
        staged: PathBuf,
    },
    Installed {
        version: String,
        path: PathBuf,
    },
    Failed {
        message: String,
        info: Option<updater::UpdateInfo>,
        staged: Option<PathBuf>,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum UpdateInstallAction {
    /// Download, verify, stage and install the available release.
    Download(updater::UpdateInfo),
    /// Retry installing an already staged binary after an apply failure.
    Apply {
        info: updater::UpdateInfo,
        staged: PathBuf,
    },
}

impl UpdateUiState {
    fn is_busy(&self) -> bool {
        matches!(
            self,
            UpdateUiState::Checking
                | UpdateUiState::Downloading(_)
                | UpdateUiState::Installing { .. }
        )
    }

    fn info(&self) -> Option<&updater::UpdateInfo> {
        match self {
            UpdateUiState::Available(info)
            | UpdateUiState::Downloading(info)
            | UpdateUiState::Installing { info, .. } => Some(info),
            UpdateUiState::Failed { info, .. } => info.as_ref(),
            _ => None,
        }
    }

    fn install_action(&self) -> Option<UpdateInstallAction> {
        match self {
            UpdateUiState::Available(info) => Some(UpdateInstallAction::Download(info.clone())),
            UpdateUiState::Failed {
                info: Some(info),
                staged: Some(staged),
                ..
            } => Some(UpdateInstallAction::Apply {
                info: info.clone(),
                staged: staged.clone(),
            }),
            UpdateUiState::Failed {
                info: Some(info),
                staged: None,
                ..
            } => Some(UpdateInstallAction::Download(info.clone())),
            _ => None,
        }
    }

    fn status_text(&self) -> String {
        match self {
            UpdateUiState::Idle => "Not checked yet — click Check for updates.".to_string(),
            UpdateUiState::Checking => "Checking for updates…".to_string(),
            UpdateUiState::UpToDate => {
                format!("Up to date (v{}).", updater::current_version())
            }
            UpdateUiState::Available(info) => {
                format!("Update v{} is available.", info.version)
            }
            UpdateUiState::Downloading(info) => {
                format!("Downloading, verifying and installing v{}…", info.version)
            }
            UpdateUiState::Installing { info, .. } => {
                format!("Installing v{}…", info.version)
            }
            UpdateUiState::Installed { version, .. } => {
                format!("Installed v{version}. Restart hiveField to use it.")
            }
            UpdateUiState::Failed { message, .. } => message.clone(),
        }
    }

    fn is_error(&self) -> bool {
        matches!(self, UpdateUiState::Failed { .. })
    }

    fn install_button_label(&self) -> &'static str {
        match self {
            UpdateUiState::Downloading(_) => "Downloading…",
            UpdateUiState::Installing { .. } => "Installing…",
            UpdateUiState::Installed { .. } => "Installed ✓",
            UpdateUiState::Failed {
                staged: Some(_), ..
            } => "Install update",
            _ => "Download & install",
        }
    }
}

struct RenameUi {
    tab: usize,
    text: String,
}

struct SidebarRow {
    tab: usize,
    pane: PaneId,
    title: String,
    detail: String,
    active: bool,
    activity: bool,
    exited: bool,
    state: AgentState,
    /// Compact worktree badge (diff stats / clean / stale) when the pane owns one.
    worktree_badge: Option<String>,
    worktree_dirty: bool,
}

/// What interactive close flow is waiting on a worktree cleanup prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PendingClose {
    Pane(PaneId),
    Tab { index: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptAction {
    Keep,
    Land,
    Discard,
    RemoveStale,
    Cancel,
}

/// Modal prompt shown when closing a pane whose worktree is dirty or stale.
struct WorktreePrompt {
    pane: PaneId,
    status: worktree::WorktreeStatus,
    pending: PendingClose,
    actions: Vec<PromptAction>,
    buttons: Vec<&'static str>,
    selected: usize,
    error: Option<String>,
}

#[derive(Clone)]
enum Drag {
    Divider(Vec<bool>),
    Selection(PaneId),
    Scrollbar(PaneId),
    TodoScrollbar,
    GitScrollbar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuAction {
    Copy,
    Paste,
    SelectAll,
    ClearScrollback,
    CopyTranscript,
    SaveTranscript,
    CopyLastOutput,
    RerunLastCommand,
    SplitRight,
    SplitDown,
    MaximizePane,
    BalancePanes,
    ClosePane,
    /// Open a second menu listing the agents to receive one task (`Some`) or
    /// every open task (`None`).
    TodoOpenAgentMenu(Option<String>),
    /// Send a task (`Some`) or every open task (`None`) to one agent.
    TodoDispatch {
        task: Option<String>,
        agent: usize,
    },
    ReviewWorktree,
}

/// A dispatched task waiting for its agent pane to boot before the task text
/// is typed into the prompt.
struct TodoPrompt {
    pane: PaneId,
    text: String,
    due: Instant,
}

#[derive(Clone, Debug)]
struct MenuItem {
    action: MenuAction,
    label: String,
    shortcut: &'static str,
    enabled: bool,
}

struct ContextMenu {
    anchor: (f32, f32),
    items: Vec<MenuItem>,
    hover: Option<usize>,
}

pub struct App {
    options: Options,
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
    /// Platform accessibility adapter (AT-SPI / NSAccessibility / UIA).
    accessibility: Option<accesskit_winit::Adapter>,
    /// Last tree pushed to AccessKit; maps action node ids back to app actions.
    a11y_tree: Option<crate::accessibility::AccessibilityTree>,
    renderer: Option<Renderer<VkBackend>>,
    surface: Option<SurfaceId>,
    scale: f32,
    width: u32,
    height: u32,
    panes: HashMap<PaneId, PaneState>,
    tabs: Vec<Tab>,
    active_tab: usize,
    next_pane: PaneId,
    theme: Theme,
    zoom: f32,
    theme_index: usize,
    search: Option<SearchUi>,
    default_agent: Option<String>,
    visible_agents: Option<Vec<String>>,
    worktree_base_dir: String,
    auto_balance_panes: bool,
    palette: Option<PaletteUi>,
    dirpicker: Option<DirPickerUi>,
    help_open: bool,
    cursor_on: bool,
    last_blink: Instant,
    needs_redraw: bool,
    pointer: (f32, f32),
    drag: Option<Drag>,
    /// A left press in a mouse-reporting pane whose click is held back until
    /// release: a drag turns it into local text selection, a click is still
    /// forwarded to the program.
    pending_remote_click: Option<PaneId>,
    clipboard: Option<arboard::Clipboard>,
    modifiers: ModifiersState,
    window_focused: bool,
    last_click: Option<(Instant, PaneId, usize, usize, u8)>,
    pane_rects: HashMap<PaneId, layout::Rect>,
    last_title: String,
    quit: bool,
    launch_dir: PathBuf,
    /// `PATH` recovered from the user's login shell, used for spawned panes so
    /// GUI launches find the same tools as a terminal launch.
    path_env: Option<String>,
    config_dir: Option<PathBuf>,
    api_server: Option<crate::control_api::ServerHandle>,
    font_size: f32,
    font_family: Option<String>,
    line_height: f32,
    bold_weight: u16,
    cursor_blink: bool,
    opacity: f32,
    hover_link: Option<String>,
    link_cursor: bool,
    osc52_pending: Option<String>,
    git: HashMap<PaneId, (PathBuf, Option<GitSummary>)>,
    git_query: Option<(PathBuf, Instant)>,
    git_pending: bool,
    git_panel_open: bool,
    git_tab: GitTab,
    git_scroll: usize,
    git_selected_commit: Option<String>,
    /// Last git operation result: `(message, is_error)`.
    git_message: Option<(String, bool)>,
    /// Label of a running background network operation.
    git_busy: Option<String>,
    git_details: Option<(PathBuf, gitinfo::GitDetails)>,
    git_details_query: Option<(PathBuf, Instant)>,
    git_details_pending: bool,
    last_git_details_tick: Instant,
    last_git_tick: Instant,
    worktree_status: HashMap<PaneId, worktree::WorktreeStatus>,
    worktree_pending: HashSet<PaneId>,
    last_worktree_tick: Instant,
    worktree_panel_open: bool,
    worktree_panel_pane: Option<PaneId>,
    worktree_scroll: usize,
    worktree_prompt: Option<WorktreePrompt>,
    menu: Option<ContextMenu>,
    settings_open: bool,
    settings_page: SettingsPage,
    update_state: UpdateUiState,
    broadcast: bool,
    files_open: bool,
    files_dir: Option<PathBuf>,
    files_entries: Vec<FileEntry>,
    files_selected: usize,
    files_scroll: usize,
    files_error: Option<String>,
    last_autoscroll: Instant,
    special_keys_open: bool,
    toast: Option<(String, Instant)>,
    backend_diag: Vec<(String, String)>,
    copy_on_select: bool,
    ligatures: bool,
    ntfy_prompt: Option<(bool, String)>, // (editing server?, text)
    splash: bool,
    splash_recents: Vec<workspace_store::RecentProject>,
    splash_has_saved: bool,
    splash_scroll: f32,
    splash_drag_over: bool,
    splash_layout: Option<SplashLayout>,
    form: Option<FormUi>,
    left_down: bool,
    tab_press: Option<(usize, usize, (f32, f32))>,
    tab_drag: Option<TabDrag>,
    hover_block: Option<(PaneId, usize, usize)>,
    active_workspace: usize,
    stashed_workspaces: Vec<Option<(Vec<Tab>, usize)>>,
    rename: Option<RenameUi>,
    last_tab_click: Option<(Instant, usize)>,
    snippets: Vec<Snippet>,
    agents: Vec<Agent>,
    custom_agents: Vec<CustomAgent>,
    envs: Vec<EnvProfile>,
    persistent: bool,
    tmux_available: Option<bool>,
    tmux_warned: bool,
    plugin_commands: Vec<PluginCommand>,
    plugin_manifests: Vec<PluginManifestSummary>,
    keybindings: Keybindings,
    key_capture: Option<Command>,
    settings_scroll: usize,
    sidebar_open: bool,
    sidebar_hover_open: bool,
    /// When the pointer entered the edge strip and started the reveal timer.
    sidebar_reveal_pending: Option<Instant>,
    sidebar_scroll: usize,
    agent_scroll: usize,
    agent_press: Option<(SidebarSource, (f32, f32))>,
    agent_drag: Option<AgentDrag>,
    font_families: Vec<String>,
    todo_open: bool,
    todo_dir: Option<PathBuf>,
    todo_lines: Vec<String>,
    todo_items: Vec<todo::TodoItem>,
    todo_selected: usize,
    todo_scroll: usize,
    todo_error: Option<String>,
    todo_assignments: todo::TaskAssignments,
    todo_prompts: Vec<TodoPrompt>,
    notifications: NotificationConfig,
}

/// Build the drag sources shown in the left sidebar: the configured default
/// agent first (always visible), then other visible agents in registry order,
/// and finally the raw shell. `visible == None` means every agent is shown.
fn build_sidebar_sources(
    agents: &[Agent],
    default_agent: Option<&str>,
    visible: Option<&[String]>,
) -> Vec<SidebarSourceRow> {
    let mut out = Vec::new();
    let mut default_index = None;
    if let Some(id) = default_agent {
        if let Some((index, agent)) = agents.iter().enumerate().find(|(_, a)| a.id == id) {
            default_index = Some(index);
            out.push(SidebarSourceRow {
                source: SidebarSource::Agent(index),
                label: agent.label.clone(),
                is_default: true,
            });
        }
    }
    for (index, agent) in agents.iter().enumerate() {
        if Some(index) == default_index {
            continue;
        }
        let shown = match visible {
            None => true,
            Some(ids) => ids.iter().any(|id| id == &agent.id),
        };
        if shown {
            out.push(SidebarSourceRow {
                source: SidebarSource::Agent(index),
                label: agent.label.clone(),
                is_default: false,
            });
        }
    }
    out.push(SidebarSourceRow {
        source: SidebarSource::Shell,
        label: "Shell".to_string(),
        is_default: false,
    });
    out
}

/// Pick the split direction for a sidebar drag dropped at `(x, y)`: the
/// nearest of the pane's four edges wins, so the preview follows the pointer
/// instead of falling back to a right split for most of the pane. The exact
/// centre splits right.
fn drop_zone(rect: layout::Rect, x: f32, y: f32) -> (Axis, bool) {
    let rx = (x - rect.x) / rect.w.max(1.0);
    let ry = (y - rect.y) / rect.h.max(1.0);
    let left = rx;
    let right = 1.0 - rx;
    let top = ry;
    let bottom = 1.0 - ry;
    if right <= left && right <= top && right <= bottom {
        (Axis::Horizontal, false)
    } else if left <= top && left <= bottom {
        (Axis::Horizontal, true)
    } else if top <= bottom {
        (Axis::Vertical, true)
    } else {
        (Axis::Vertical, false)
    }
}

fn pane_label(p: &PaneState) -> String {
    if p.title.trim().is_empty() {
        "shell".to_string()
    } else {
        p.title.clone()
    }
}

/// Live activity glyph shown beside a dispatched task's agent badge.
fn assignment_glyph(state: Option<AgentState>) -> &'static str {
    match state {
        Some(AgentState::Waiting) => "✋",
        Some(AgentState::Working) => "●",
        Some(AgentState::Idle) => "✓",
        Some(AgentState::Starting) => "…",
        Some(AgentState::Exited) => "✕",
        None => "",
    }
}

impl App {
    pub fn new(options: Options, proxy: EventLoopProxy<UserEvent>) -> Self {
        let config_dir = config::config_dir();
        let persisted = config_dir
            .as_deref()
            .map(config::load_settings)
            .unwrap_or_default();
        let themes = Theme::all();
        let wanted_theme = options
            .theme
            .clone()
            .unwrap_or_else(|| persisted.theme.clone());
        let theme_index = themes
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(&wanted_theme))
            .unwrap_or(0);
        let launch_dir = options
            .cwd
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .and_then(|d| d.canonicalize().ok().or(Some(d)))
            .unwrap_or_else(|| PathBuf::from("."));
        let font_size = options
            .font_size
            .unwrap_or(persisted.font_size)
            .clamp(config::MIN_FONT_PX, config::MAX_FONT_PX);
        let font_family = options
            .font
            .clone()
            .or_else(|| persisted.font_family.clone())
            .filter(|f| !f.trim().is_empty());
        let zoom = persisted.zoom;
        let line_height = config::clamp_line_height(persisted.line_height);
        let bold_weight = if config::BOLD_WEIGHTS.contains(&persisted.bold_weight) {
            persisted.bold_weight
        } else {
            config::DEFAULT_BOLD_WEIGHT
        };
        let copy_on_select = persisted.copy_on_select;
        let ligatures = persisted.ligatures;
        let cursor_blink = persisted.cursor_blink;
        let default_agent = persisted.default_agent.clone();
        let visible_agents = persisted.visible_agents.clone();
        let worktree_base_dir = persisted.worktree_base_dir.clone();
        let auto_balance_panes = persisted.auto_balance_panes;
        let opacity = config::clamp_opacity(persisted.opacity);
        let snippets = config_dir
            .as_deref()
            .map(snippets::load_snippets)
            .unwrap_or_default();
        let custom_agents = agents::load_custom_agents(config_dir.as_deref());
        let agents = agents::load_agents(config_dir.as_deref());
        let envs = config_dir
            .as_deref()
            .map(envs::load_profiles)
            .unwrap_or_default();
        let persistent = config_dir
            .as_deref()
            .map(tmux::load_settings)
            .unwrap_or_default()
            .persistent;
        let notifications = config_dir
            .as_deref()
            .map(notify::load_notifications)
            .unwrap_or_default();
        let plugin_commands = nplugins::load_plugins(config_dir.as_deref());
        let plugin_manifests = config_dir
            .as_deref()
            .map(|d| nplugins::list_plugin_manifests(&d.join(nplugins::PLUGINS_DIR)))
            .unwrap_or_default();
        let keybindings = config_dir
            .as_deref()
            .map(keybindings::load_keybindings)
            .unwrap_or_default();
        Self {
            options,
            proxy,
            window: None,
            accessibility: None,
            a11y_tree: None,
            renderer: None,
            surface: None,
            scale: 1.0,
            width: 0,
            height: 0,
            panes: HashMap::new(),
            tabs: Vec::new(),
            active_tab: 0,
            next_pane: 1,
            theme: themes[theme_index].clone(),
            zoom,
            theme_index,
            search: None,
            default_agent,
            visible_agents,
            worktree_base_dir,
            auto_balance_panes,
            palette: None,
            dirpicker: None,
            help_open: false,
            cursor_on: true,
            last_blink: Instant::now(),
            needs_redraw: true,
            pointer: (0.0, 0.0),
            drag: None,
            pending_remote_click: None,
            clipboard: None,
            modifiers: ModifiersState::empty(),
            window_focused: true,
            last_click: None,
            pane_rects: HashMap::new(),
            last_title: String::new(),
            quit: false,
            launch_dir,
            path_env: crate::shell_env::resolved_path(),
            config_dir,
            api_server: None,
            font_size,
            font_family,
            line_height,
            bold_weight,
            cursor_blink,
            opacity,
            hover_link: None,
            link_cursor: false,
            osc52_pending: None,
            git: HashMap::new(),
            git_query: None,
            git_pending: false,
            git_panel_open: false,
            git_tab: GitTab::Changes,
            git_scroll: 0,
            git_selected_commit: None,
            git_message: None,
            git_busy: None,
            git_details: None,
            git_details_query: None,
            git_details_pending: false,
            last_git_details_tick: Instant::now(),
            last_git_tick: Instant::now(),
            worktree_status: HashMap::new(),
            worktree_pending: HashSet::new(),
            last_worktree_tick: Instant::now(),
            worktree_panel_open: false,
            worktree_panel_pane: None,
            worktree_scroll: 0,
            worktree_prompt: None,
            menu: None,
            settings_open: false,
            settings_page: SettingsPage::General,
            update_state: UpdateUiState::Idle,
            broadcast: false,
            files_open: false,
            files_dir: None,
            files_entries: Vec::new(),
            files_selected: 0,
            files_scroll: 0,
            files_error: None,
            last_autoscroll: Instant::now(),
            special_keys_open: false,
            toast: None,
            backend_diag: Vec::new(),
            copy_on_select,
            ligatures,
            ntfy_prompt: None,
            splash: true,
            splash_recents: Vec::new(),
            splash_has_saved: false,
            splash_scroll: 0.0,
            splash_drag_over: false,
            splash_layout: None,
            form: None,
            left_down: false,
            tab_press: None,
            tab_drag: None,
            hover_block: None,
            active_workspace: 0,
            stashed_workspaces: vec![None; WORKSPACE_SLOTS],
            rename: None,
            last_tab_click: None,
            snippets,
            agents,
            custom_agents,
            envs,
            persistent,
            tmux_available: None,
            tmux_warned: false,
            plugin_commands,
            plugin_manifests,
            keybindings,
            key_capture: None,
            settings_scroll: 0,
            sidebar_open: false,
            sidebar_hover_open: false,
            sidebar_reveal_pending: None,
            sidebar_scroll: 0,
            agent_scroll: 0,
            agent_press: None,
            agent_drag: None,
            font_families: Vec::new(),
            todo_open: false,
            todo_dir: None,
            todo_lines: Vec::new(),
            todo_items: Vec::new(),
            todo_selected: 0,
            todo_scroll: 0,
            todo_error: None,
            todo_assignments: todo::TaskAssignments::new(),
            todo_prompts: Vec::new(),
            notifications,
        }
    }

    // ---- geometry ----

    fn extra_bottom(&self) -> f32 {
        if self.special_keys_open {
            ui::SPECIAL_BAR * self.scale
        } else {
            0.0
        }
    }

    fn sidebar_inset(&self) -> f32 {
        if self.sidebar_open {
            ui::SIDEBAR_W * self.scale
        } else {
            0.0
        }
    }

    /// The sidebar is visible when pinned (Ctrl+Shift+L) or when the pointer
    /// is inside the left-edge reveal strip / the revealed sidebar itself.
    fn sidebar_visible(&self) -> bool {
        self.sidebar_open || self.sidebar_hover_open
    }

    fn sidebar_sources(&self) -> Vec<SidebarSourceRow> {
        build_sidebar_sources(
            &self.agents,
            self.default_agent.as_deref(),
            self.visible_agents.as_deref(),
        )
    }

    fn agent_is_visible(&self, id: &str) -> bool {
        match &self.visible_agents {
            None => true,
            Some(ids) => ids.iter().any(|v| v == id),
        }
    }

    fn toggle_visible_agent(&mut self, id: &str) {
        let mut ids: Vec<String> = if let Some(ids) = &self.visible_agents {
            ids.clone()
        } else {
            self.agents.iter().map(|a| a.id.clone()).collect()
        };
        if let Some(pos) = ids.iter().position(|v| v == id) {
            ids.remove(pos);
        } else {
            // Keep registry order so the sidebar stays in a stable order.
            let mut next = ids;
            next.push(id.to_string());
            ids = self
                .agents
                .iter()
                .filter(|a| next.iter().any(|v| v == &a.id))
                .map(|a| a.id.clone())
                .collect();
        }
        self.visible_agents = Some(ids);
        self.agent_scroll = self
            .agent_scroll
            .min(self.sidebar_sources().len().saturating_sub(1));
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn source_label(&self, source: SidebarSource) -> String {
        match source {
            SidebarSource::Agent(index) => self
                .agents
                .get(index)
                .map(|a| a.label.clone())
                .unwrap_or_else(|| "Agent".to_string()),
            SidebarSource::Shell => "Shell".to_string(),
        }
    }

    /// Recompute the transient edge-revealed sidebar state from the pointer.
    /// Opening requires a short dwell in the edge strip and never happens while
    /// a button is held, so starting or dragging a text selection near the
    /// left edge of a pane is not stolen by the sidebar.
    fn update_sidebar_hover(&mut self) -> bool {
        if self.sidebar_open {
            let changed = self.sidebar_hover_open || self.sidebar_reveal_pending.is_some();
            self.sidebar_hover_open = false;
            self.sidebar_reveal_pending = None;
            return changed;
        }
        let (x, y) = self.pointer;
        let in_edge = self.width > 0
            && self.height > 0
            && x >= 0.0
            && x <= self.width as f32 * ui::SIDEBAR_REVEAL_FRACTION
            && y >= 0.0
            && y <= self.height as f32;
        let sb = ui::sidebar_box(self.height as f32, self.scale, self.extra_bottom());
        let inside = self.sidebar_hover_open && sb.contains(x, y);
        let modal = self.splash
            || self.palette.is_some()
            || self.help_open
            || self.settings_open
            || self.dirpicker.is_some()
            || self.form.is_some()
            || self.rename.is_some()
            || self.worktree_prompt.is_some();
        // While dragging an agent, don't pop the sidebar back open over the
        // workspace drop target.
        let reveal_edge = in_edge && self.agent_drag.is_none() && !self.left_down;
        let wants = !modal && (reveal_edge || inside);
        if !wants {
            let changed = self.sidebar_hover_open || self.sidebar_reveal_pending.is_some();
            self.sidebar_hover_open = false;
            self.sidebar_reveal_pending = None;
            return changed;
        }
        if self.sidebar_hover_open {
            self.sidebar_reveal_pending = None;
            return false;
        }
        let now = Instant::now();
        let since = *self.sidebar_reveal_pending.get_or_insert(now);
        if now.duration_since(since) < SIDEBAR_REVEAL_DELAY {
            return false;
        }
        self.sidebar_reveal_pending = None;
        self.sidebar_hover_open = true;
        true
    }

    /// Split target and preview rectangle for dropping an agent at `(x, y)`.
    fn agent_drop_target(&self, x: f32, y: f32) -> Option<AgentDropTarget> {
        if self.sidebar_visible() {
            let sb = ui::sidebar_box(self.height as f32, self.scale, self.extra_bottom());
            if sb.contains(x, y) {
                return None;
            }
        }
        let area = self.content_rect();
        if !area.contains(x, y) {
            return None;
        }
        let tab = self.tabs.get(self.active_tab)?;
        let (pane, rect) = tab
            .visible_rects(area)
            .into_iter()
            .find(|(_, r)| r.contains(x, y))?;
        let (axis, before) = drop_zone(rect, x, y);
        const PLACEHOLDER: PaneId = PaneId::MAX;
        let mut preview = tab.layout.clone();
        if !preview.split_side(pane, PLACEHOLDER, axis, before) {
            return None;
        }
        if self.auto_balance_panes {
            preview.balance();
        }
        let preview = preview
            .rects(area)
            .into_iter()
            .find(|(id, _)| *id == PLACEHOLDER)?
            .1;
        Some(AgentDropTarget {
            pane,
            axis,
            before,
            preview,
        })
    }

    fn content_rect(&self) -> layout::Rect {
        let top = ui::TOP_BAR * self.scale;
        let bottom = (ui::STATUS_BAR
            + if self.special_keys_open {
                ui::SPECIAL_BAR
            } else {
                0.0
            })
            * self.scale;
        let inset = self.sidebar_inset();
        layout::Rect::new(
            inset,
            top,
            (self.width as f32 - inset).max(0.0),
            (self.height as f32 - top - bottom).max(0.0),
        )
    }

    fn tab_bar_box(&self) -> Box2 {
        let inset = if self.sidebar_visible() {
            ui::SIDEBAR_W * self.scale
        } else {
            0.0
        };
        ui::tab_bar_box(self.width as f32, self.scale, inset)
    }

    fn term_style(&self) -> TerminalStyle {
        TerminalStyle {
            px: self.font_size * self.zoom * self.scale,
            line_height: self.line_height,
            bold_weight: self.bold_weight,
            italic: false,
            family: self.font_family.clone(),
            ligatures: self.ligatures,
        }
    }

    fn metrics(&mut self) -> CellMetrics {
        let style = self.term_style();
        match self.renderer.as_mut() {
            Some(r) => r.cell_metrics(&style),
            None => CellMetrics {
                width: 9.0 * self.zoom * self.scale,
                height: 19.5 * self.zoom * self.scale,
                ascent: 12.0,
            },
        }
    }

    fn grid_for_rect(&mut self, rect: layout::Rect) -> (usize, usize) {
        let m = self.metrics();
        let cols = ((rect.w / m.width).floor() as usize).max(2);
        let rows = ((rect.h / m.height).floor() as usize).max(1);
        (cols, rows)
    }

    /// Grid size a new pane would get if it filled the whole content area.
    fn default_grid(&mut self) -> (usize, usize) {
        let area = self.content_rect();
        if let Some(tab) = self.tabs.get(self.active_tab) {
            if let Some((_, rect)) = tab
                .visible_rects(area)
                .into_iter()
                .find(|(id, _)| *id == tab.active)
            {
                return self.grid_for_rect(rect);
            }
        }
        self.grid_for_rect(area)
    }

    fn active_pane_id(&self) -> Option<PaneId> {
        self.tabs.get(self.active_tab).map(|t| t.active)
    }

    fn pane_at(&self, x: f32, y: f32) -> Option<PaneId> {
        self.tabs
            .get(self.active_tab)?
            .visible_rects(self.content_rect())
            .into_iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(id, _)| id)
    }

    fn cell_at(&mut self, pane: PaneId, x: f32, y: f32) -> Option<CellHit> {
        let rect = *self.pane_rects.get(&pane)?;
        let m = self.metrics();
        let pane_state = self.panes.get(&pane)?;
        let cols = ((rect.w / m.width).floor() as usize)
            .max(1)
            .min(pane_state.term.cols());
        let rows = ((rect.h / m.height).floor() as usize)
            .max(1)
            .min(pane_state.term.rows());
        let col = (((x - rect.x) / m.width).floor() as isize).clamp(0, cols as isize - 1) as usize;
        let row = (((y - rect.y) / m.height).floor() as isize).clamp(0, rows as isize - 1) as usize;
        let sb = pane_state.term.scrollback_len();
        let offset = pane_state.scroll_offset.min(sb);
        let abs_line = sb - offset + row;
        Some(CellHit { row, col, abs_line })
    }

    // ---- panes / tabs ----

    fn spawn_pane(
        &mut self,
        cols: usize,
        rows: usize,
        cwd_override: Option<PathBuf>,
    ) -> Result<PaneId, String> {
        self.spawn_pane_with(cols, rows, cwd_override, None, Vec::new(), String::new())
    }

    fn spawn_pane_with(
        &mut self,
        cols: usize,
        rows: usize,
        cwd_override: Option<PathBuf>,
        program: Option<String>,
        args: Vec<String>,
        title: String,
    ) -> Result<PaneId, String> {
        self.spawn_pane_ex(cols, rows, cwd_override, program, args, title, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_pane_ex(
        &mut self,
        cols: usize,
        rows: usize,
        cwd_override: Option<PathBuf>,
        program: Option<String>,
        args: Vec<String>,
        title: String,
        env_profile: Option<&EnvProfile>,
    ) -> Result<PaneId, String> {
        let id = self.next_pane;
        let cwd = cwd_override
            .or_else(|| Some(self.launch_dir.clone()))
            .or_else(|| std::env::current_dir().ok());
        let mut opts = SpawnOptions::default_shell(cols as u16, rows as u16, cwd.clone());
        match program {
            Some(p) => {
                opts.program = p;
                opts.args = args;
            }
            None => {
                if let Some(shell) = &self.options.shell {
                    opts.program = shell.clone();
                }
            }
        }
        let mut container: Option<String> = None;
        let mut launch_program = opts.program.clone();
        let mut launch_args = opts.args.clone();
        if let Some(profile) = env_profile {
            let cmd = envs::build_command(profile, cwd.as_deref(), id)?;
            for (k, v) in &cmd.env {
                opts.env.push((k.clone(), v.clone()));
            }
            container = cmd.container;
            launch_program = cmd.program;
            launch_args = cmd.args;
        }
        let mut tmux_session: Option<String> = None;
        if self.persistent {
            let available = *self.tmux_available.get_or_insert_with(tmux::available);
            if available {
                let base_cwd = cwd.clone().unwrap_or_else(|| PathBuf::from("."));
                let name = tmux::session_name(&base_cwd, self.active_workspace, id as usize);
                let (program, args) = tmux::new_session_command(
                    &name,
                    cwd.as_deref(),
                    Some((&launch_program, &launch_args)),
                );
                launch_program = program;
                launch_args = args;
                tmux_session = Some(name);
            } else if !self.tmux_warned {
                self.tmux_warned = true;
                log::warn!(
                    "persistent sessions requested but tmux is not installed; using plain PTYs"
                );
                self.toast = Some((
                    "Persistent tmux sessions unavailable: tmux not found".to_string(),
                    Instant::now(),
                ));
            }
        }
        opts.program = launch_program;
        opts.args = launch_args;
        if let Some(path) = &self.path_env {
            opts.env.push(("PATH".into(), path.clone()));
        }
        let session = spawn_session(id, &opts, self.proxy.clone())?;
        let mut term = Term::new(cols, rows);
        term.set_scrollback_limit(hivefield_term::SCROLLBACK_LIMIT);
        self.next_pane += 1;
        self.panes.insert(
            id,
            PaneState {
                term,
                session,
                cwd,
                title,
                scroll_offset: 0,
                selection: None,
                select_dragging: false,
                exited: None,
                cols,
                rows,
                had_output: false,
                has_activity: false,
                prompt_marks: Vec::new(),
                tmux_session,
                container,
                block_marks: Vec::new(),
                awareness: Awareness::new(Instant::now()),
                render_cache: None,
                worktree: None,
                worktree_repo: None,
                worktree_kept: false,
            },
        );
        Ok(id)
    }

    fn set_persistent(&mut self, on: bool) {
        self.persistent = on;
        self.tmux_warned = false;
        if let Some(dir) = self.config_dir.as_ref() {
            if let Err(e) = tmux::save_settings(dir, &tmux::SessionSettings { persistent: on }) {
                log::warn!("could not save session settings: {e}");
            }
        }
    }

    fn new_tab(&mut self) {
        let (cols, rows) = self.default_grid();
        let agent = self
            .default_agent
            .clone()
            .and_then(|id| self.agents.iter().find(|a| a.id == id).cloned());
        let spawned = match agent {
            Some(agent) => self.spawn_agent_pane(&agent, cols, rows, &self.launch_dir.clone()),
            None => self.spawn_pane(cols, rows, None),
        };
        match spawned {
            Ok(id) => {
                self.tabs.push(Tab::new(id));
                self.active_tab = self.tabs.len() - 1;
                self.focus_changed();
                self.save_workspace();
            }
            Err(e) => log::error!("could not start shell: {e}"),
        }
    }

    fn new_shell_tab(&mut self) {
        let (cols, rows) = self.default_grid();
        match self.spawn_pane(cols, rows, None) {
            Ok(id) => {
                self.tabs.push(Tab::new(id));
                self.active_tab = self.tabs.len() - 1;
                self.focus_changed();
                self.save_workspace();
            }
            Err(e) => {
                log::error!("could not start shell: {e}");
                self.toast = Some((format!("Could not start shell: {e}"), Instant::now()));
            }
        }
        self.needs_redraw = true;
    }

    fn split_active(&mut self, axis: Axis) {
        let area = self.content_rect();
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        // Splitting while zoomed first restores the underlying split tree so
        // the new pane is sized against the pane's real slot.
        tab.clear_maximize();
        let Some((_, rect)) = tab
            .visible_rects(area)
            .into_iter()
            .find(|(id, _)| *id == tab.active)
        else {
            return;
        };
        // Approximate the new pane's share of the split.
        let ratio = 0.5f32;
        let new_rect = match axis {
            Axis::Horizontal => layout::Rect::new(
                rect.x + rect.w * ratio,
                rect.y,
                rect.w * (1.0 - ratio),
                rect.h,
            ),
            Axis::Vertical => layout::Rect::new(
                rect.x,
                rect.y + rect.h * ratio,
                rect.w,
                rect.h * (1.0 - ratio),
            ),
        };
        let (cols, rows) = self.grid_for_rect(new_rect);
        let active = self.active_pane_id();
        match self.spawn_pane(cols, rows, None) {
            Ok(id) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if !tab.split_active(id, axis, self.auto_balance_panes) {
                        if let Some(p) = self.panes.remove(&id) {
                            self.dispose_pane(p);
                        }
                    }
                }
                let _ = active;
                self.focus_changed();
                self.save_workspace();
            }
            Err(e) => log::error!("could not start shell: {e}"),
        }
    }

    fn toggle_maximize_active(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let pane = tab.active;
        if tab.toggle_maximize(pane) {
            self.focus_changed();
        }
    }

    fn balance_panes(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        tab.clear_maximize();
        tab.layout.balance();
        self.focus_changed();
        self.save_workspace();
    }

    fn close_active_pane(&mut self) {
        let Some(id) = self.active_pane_id() else {
            return;
        };
        self.request_close_pane(id, PendingClose::Pane(id));
    }

    /// Close a whole tab and every pane in it. If any pane owns a dirty or
    /// stale worktree, prompt for cleanup one pane at a time first.
    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let panes = self.tabs[index].layout.panes();
        for id in panes {
            let Some(p) = self.panes.get(&id) else {
                continue;
            };
            let Some(wt) = p.worktree.clone() else {
                continue;
            };
            if p.worktree_kept {
                continue;
            }
            let repo = p.worktree_repo.clone().unwrap_or_default();
            let status = worktree::inspect_worktree(&repo, &wt);
            self.worktree_status.insert(id, status.clone());
            if status.dirty || status.stale {
                self.open_worktree_prompt(id, status, PendingClose::Tab { index });
                return;
            }
        }
        self.close_tab_now(index);
    }

    fn close_tab_now(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(index);
        for id in tab.layout.panes() {
            self.worktree_status.remove(&id);
            self.worktree_pending.remove(&id);
            if let Some(p) = self.panes.remove(&id) {
                self.dispose_pane(p);
            }
        }
        if self.tabs.is_empty() {
            self.active_tab = 0;
            self.new_tab();
            return;
        }
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if index < self.active_tab {
            self.active_tab -= 1;
        }
        self.focus_changed();
        self.save_workspace();
    }

    fn close_pane_now(&mut self, id: PaneId) {
        let Some(tab_index) = self.tabs.iter().position(|t| t.layout.contains(id)) else {
            return;
        };
        let tab_stays = self.tabs[tab_index].remove_pane(id, self.auto_balance_panes);
        self.worktree_status.remove(&id);
        self.worktree_pending.remove(&id);
        if let Some(p) = self.panes.remove(&id) {
            self.dispose_pane(p);
        }
        if !tab_stays {
            self.tabs.remove(tab_index);
            if self.tabs.is_empty() {
                self.active_tab = 0;
                self.new_tab();
                return;
            }
            if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            } else if tab_index < self.active_tab {
                self.active_tab -= 1;
            }
        }
        if self.worktree_panel_pane == Some(id) {
            self.worktree_panel_open = false;
            self.worktree_panel_pane = None;
        }
        self.focus_changed();
        self.save_workspace();
    }

    /// Close `id` now, or open a cleanup prompt when its worktree is dirty or
    /// stale. Kept and clean worktrees close without prompting.
    fn request_close_pane(&mut self, id: PaneId, pending: PendingClose) {
        let Some(p) = self.panes.get(&id) else { return };
        if let Some(wt) = p.worktree.clone() {
            let repo = p.worktree_repo.clone().unwrap_or_default();
            let kept = p.worktree_kept;
            let status = worktree::inspect_worktree(&repo, &wt);
            self.worktree_status.insert(id, status.clone());
            if !kept && (status.dirty || status.stale) {
                self.open_worktree_prompt(id, status, pending);
                return;
            }
        }
        match pending {
            PendingClose::Pane(id) => self.close_pane_now(id),
            PendingClose::Tab { index } => self.close_tab_now(index),
        }
    }

    fn open_worktree_prompt(
        &mut self,
        pane: PaneId,
        status: worktree::WorktreeStatus,
        pending: PendingClose,
    ) {
        let (actions, buttons) = if status.dirty {
            (
                vec![
                    PromptAction::Keep,
                    PromptAction::Land,
                    PromptAction::Discard,
                    PromptAction::Cancel,
                ],
                vec!["Keep & close", "Land & close", "Discard & close", "Cancel"],
            )
        } else {
            (
                vec![
                    PromptAction::RemoveStale,
                    PromptAction::Keep,
                    PromptAction::Cancel,
                ],
                vec!["Remove stale & close", "Keep & close", "Cancel"],
            )
        };
        self.worktree_prompt = Some(WorktreePrompt {
            pane,
            status,
            pending,
            actions,
            buttons,
            selected: 0,
            error: None,
        });
        self.needs_redraw = true;
    }

    fn resolve_worktree_prompt(&mut self, action: PromptAction) {
        let Some(prompt) = self.worktree_prompt.take() else {
            return;
        };
        let pane = prompt.pane;
        let pending = prompt.pending.clone();
        let Some(wt) = self.panes.get(&pane).and_then(|p| p.worktree.clone()) else {
            match pending {
                PendingClose::Pane(id) => self.close_pane_now(id),
                PendingClose::Tab { index } => self.close_tab_now(index),
            }
            return;
        };
        let repo = self
            .panes
            .get(&pane)
            .and_then(|p| p.worktree_repo.clone())
            .unwrap_or_default();
        match action {
            PromptAction::Cancel => {
                self.needs_redraw = true;
                return;
            }
            PromptAction::Keep => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.worktree_kept = true;
                }
                if let Some(s) = self.worktree_status.get_mut(&pane) {
                    s.kept = true;
                }
                self.toast = Some((
                    format!("Kept worktree {}", prompt.status.name),
                    Instant::now(),
                ));
            }
            PromptAction::Discard | PromptAction::RemoveStale => {
                let outcome = worktree::remove_worktree_outcome(&repo, &wt, false);
                if !outcome.removed
                    && !outcome.reason.is_empty()
                    && outcome.reason != "removed"
                    && outcome.reason != "discarded uncommitted changes"
                {
                    log::warn!(
                        "could not remove worktree {}: {}",
                        wt.display(),
                        outcome.reason
                    );
                }
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.worktree = None;
                    p.worktree_repo = None;
                    p.worktree_kept = false;
                }
                self.worktree_status.remove(&pane);
                if outcome.discarded_changes {
                    self.toast = Some((
                        format!(
                            "Removed worktree {} (discarded uncommitted changes)",
                            outcome.name
                        ),
                        Instant::now(),
                    ));
                }
            }
            PromptAction::Land => match worktree::land_worktree(&repo, &wt, None) {
                Ok(result) => {
                    if let Some(p) = self.panes.get_mut(&pane) {
                        if result.removed {
                            p.worktree = None;
                            p.worktree_repo = None;
                            p.worktree_kept = false;
                        }
                    }
                    self.worktree_status.remove(&pane);
                    self.toast = Some((result.summary, Instant::now()));
                }
                Err(e) => {
                    let mut again = WorktreePrompt {
                        pane,
                        status: prompt.status,
                        pending,
                        actions: prompt.actions,
                        buttons: prompt.buttons,
                        selected: prompt.selected,
                        error: Some(e),
                    };
                    again.selected = again.buttons.len().saturating_sub(1);
                    self.worktree_prompt = Some(again);
                    self.needs_redraw = true;
                    return;
                }
            },
        }
        match pending {
            PendingClose::Pane(id) => self.close_pane_now(id),
            PendingClose::Tab { index } => self.close_tab(index),
        }
        self.needs_redraw = true;
    }

    fn worktree_prompt_button_at(&self, x: f32, y: f32) -> Option<usize> {
        let prompt = self.worktree_prompt.as_ref()?;
        let (_panel, buttons) = ui::worktree_prompt_layout(
            self.width as f32,
            self.height as f32,
            self.scale,
            prompt.status.files.len(),
            prompt.buttons.len(),
        );
        buttons.iter().position(|b| b.contains(x, y))
    }

    fn restart_pane(&mut self, pane: PaneId) {
        let Some((cols, rows)) = self.panes.get(&pane).map(|p| (p.cols, p.rows)) else {
            return;
        };
        let cwd = self
            .panes
            .get(&pane)
            .and_then(|p| p.cwd.clone())
            .or_else(|| self.options.cwd.clone())
            .or_else(|| std::env::current_dir().ok());
        let mut opts = SpawnOptions::default_shell(cols as u16, rows as u16, cwd.clone());
        if let Some(shell) = &self.options.shell {
            opts.program = shell.clone();
        }
        if let Some(path) = &self.path_env {
            opts.env.push(("PATH".into(), path.clone()));
        }
        let mut tmux_session = self.panes.get(&pane).and_then(|p| p.tmux_session.clone());
        if self.persistent && self.tmux_available.unwrap_or_else(tmux::available) {
            let base_cwd = cwd.clone().unwrap_or_else(|| PathBuf::from("."));
            let name = tmux_session.clone().unwrap_or_else(|| {
                tmux::session_name(&base_cwd, self.active_workspace, pane as usize)
            });
            let (program, args) =
                tmux::new_session_command(&name, cwd.as_deref(), Some((&opts.program, &opts.args)));
            opts.program = program;
            opts.args = args;
            tmux_session = Some(name);
        }
        match spawn_session(pane, &opts, self.proxy.clone()) {
            Ok(session) => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.session = session;
                    p.term = Term::new(cols, rows);
                    p.exited = None;
                    p.scroll_offset = 0;
                    p.selection = None;
                    p.title.clear();
                    p.had_output = false;
                    p.has_activity = false;
                    p.prompt_marks.clear();
                    p.block_marks.clear();
                    p.tmux_session = tmux_session;
                    p.container = None;
                }
                self.needs_redraw = true;
            }
            Err(e) => log::error!("restart failed: {e}"),
        }
    }

    // ---- persistence ----

    fn persist_settings(&self) {
        let Some(dir) = self.config_dir.as_ref() else {
            return;
        };
        let settings = PersistedSettings {
            theme: self.theme.name.clone(),
            zoom: self.zoom,
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            line_height: self.line_height,
            bold_weight: self.bold_weight,
            copy_on_select: self.copy_on_select,
            cursor_blink: self.cursor_blink,
            opacity: self.opacity,
            ligatures: self.ligatures,
            default_agent: self.default_agent.clone(),
            visible_agents: self.visible_agents.clone(),
            worktree_base_dir: self.worktree_base_dir.clone(),
            auto_balance_panes: self.auto_balance_panes,
        };
        if let Err(e) = config::save_settings(dir, &settings) {
            log::warn!("could not save settings: {e}");
        }
    }

    fn workspace_file(&self) -> Option<PathBuf> {
        let dir = self.config_dir.as_ref()?;
        Some(workspace_store::workspace_path(dir, &self.launch_dir))
    }

    fn snapshot_slot(&self, tabs: &[Tab], active_tab: usize) -> SavedSlot {
        let mut saved_tabs = Vec::new();
        for tab in tabs {
            let mut indices: HashMap<PaneId, usize> = HashMap::new();
            let mut panes: Vec<Option<String>> = Vec::new();
            for id in tab.layout.panes() {
                indices.insert(id, panes.len());
                let cwd = self
                    .panes
                    .get(&id)
                    .and_then(|p| p.session.current_cwd().or_else(|| p.cwd.clone()))
                    .and_then(|p| p.to_str().map(|s| s.to_string()));
                panes.push(cwd);
            }
            saved_tabs.push(SavedTab {
                layout: Some(snapshot_layout(&tab.layout, &indices)),
                active: indices.get(&tab.active).copied().unwrap_or(0),
                panes,
                name: tab.name.clone(),
            });
        }
        SavedSlot {
            tabs: saved_tabs,
            active_tab: active_tab.min(tabs.len().saturating_sub(1)),
        }
    }

    fn snapshot_workspace(&self) -> SavedWorkspace {
        let mut workspaces = vec![SavedSlot::default(); WORKSPACE_SLOTS];
        for (i, slot) in workspaces.iter_mut().enumerate() {
            if i == self.active_workspace {
                *slot = self.snapshot_slot(&self.tabs, self.active_tab);
            } else if let Some(Some((tabs, active))) = self.stashed_workspaces.get(i) {
                *slot = self.snapshot_slot(tabs, *active);
            }
        }
        let active = workspaces[self.active_workspace].clone();
        SavedWorkspace {
            tabs: active.tabs,
            active_tab: active.active_tab,
            workspaces,
            active_workspace: self.active_workspace,
            cwd: Some(self.launch_dir.to_string_lossy().into_owned()),
            last_opened: workspace_store::now_ms(),
        }
    }

    /// Spawn panes for one saved slot. Returns `None` when no tab could be
    /// restored (partially spawned panes are killed).
    fn restore_slot(&mut self, slot: &SavedSlot) -> Option<(Vec<Tab>, usize)> {
        let mut tabs: Vec<Tab> = Vec::new();
        for saved_tab in &slot.tabs {
            let Some(saved_layout) = saved_tab.layout.as_ref() else {
                continue;
            };
            let mut map: HashMap<usize, PaneId> = HashMap::new();
            let mut ids: Vec<PaneId> = Vec::new();
            let mut failed = false;
            for idx in saved_layout.leaves() {
                let cwd = saved_tab
                    .panes
                    .get(idx)
                    .cloned()
                    .flatten()
                    .map(PathBuf::from)
                    .filter(|p| p.is_dir());
                match self.spawn_pane(2, 2, cwd) {
                    Ok(id) => {
                        map.insert(idx, id);
                        ids.push(id);
                    }
                    Err(e) => {
                        log::warn!("workspace restore: could not start shell: {e}");
                        failed = true;
                        break;
                    }
                }
            }
            let live = if failed {
                None
            } else {
                restore_layout(saved_layout, &map)
            };
            let Some(live) = live else {
                for id in ids {
                    if let Some(p) = self.panes.remove(&id) {
                        self.dispose_pane(p);
                    }
                }
                continue;
            };
            let active = map
                .get(&saved_tab.active)
                .copied()
                .unwrap_or_else(|| map.values().next().copied().unwrap_or(0));
            tabs.push(Tab {
                layout: live,
                active,
                name: saved_tab.name.clone().filter(|n| !n.trim().is_empty()),
                maximized: None,
            });
        }
        if tabs.is_empty() {
            return None;
        }
        let active = slot.active_tab.min(tabs.len() - 1);
        Some((tabs, active))
    }

    fn restore_workspace(&mut self) -> bool {
        let Some(path) = self.workspace_file() else {
            return false;
        };
        let Some(saved) = workspace_store::load_workspace(&path) else {
            return false;
        };
        self.stashed_workspaces = vec![None; WORKSPACE_SLOTS];
        let active_slot = saved.active_workspace.min(WORKSPACE_SLOTS - 1);
        let mut any = false;
        for (i, slot) in saved.workspaces.iter().enumerate().take(WORKSPACE_SLOTS) {
            if slot.tabs.is_empty() {
                continue;
            }
            if let Some((tabs, active)) = self.restore_slot(slot) {
                any = true;
                if i == active_slot {
                    self.tabs = tabs;
                    self.active_tab = active;
                    self.active_workspace = i;
                } else {
                    self.stashed_workspaces[i] = Some((tabs, active));
                }
            }
        }
        if !any {
            return false;
        }
        let restored_slots = (self.tabs.is_empty()) as u8;
        if self.tabs.is_empty() {
            // The requested slot failed: switch to whichever slot came back.
            if let Some((i, Some((_, _)))) = self
                .stashed_workspaces
                .iter()
                .enumerate()
                .find(|(_, s)| s.is_some())
            {
                self.active_workspace = i;
                self.switch_to_stashed(i);
            }
        }
        let _ = restored_slots;
        log::info!("restored workspace: {} tab(s)", self.tabs.len());
        self.focus_changed();
        true
    }

    fn switch_to_stashed(&mut self, slot: usize) {
        if let Some((tabs, active)) = self.stashed_workspaces.get_mut(slot).and_then(|s| s.take()) {
            self.tabs = tabs;
            self.active_tab = active.min(self.tabs.len().saturating_sub(1));
        }
    }

    fn save_workspace(&self) {
        let Some(path) = self.workspace_file() else {
            return;
        };
        let snapshot = self.snapshot_workspace();
        if snapshot.tabs.is_empty() {
            return;
        }
        if let Err(e) = workspace_store::save_workspace(&path, &snapshot) {
            log::warn!("could not save workspace: {e}");
        }
    }

    // ---- splash / welcome screen ----

    fn refresh_splash(&mut self) {
        self.splash_recents = self
            .config_dir
            .as_deref()
            .map(workspace_store::list_recent)
            .unwrap_or_default();
        self.splash_has_saved = self
            .workspace_file()
            .and_then(|p| workspace_store::load_workspace(&p))
            .is_some();
    }

    fn splash_recent_projects(&self) -> Vec<workspace_store::RecentProject> {
        self.splash_recents
            .iter()
            .filter(|p| std::path::Path::new(&p.cwd) != self.launch_dir.as_path())
            .cloned()
            .collect()
    }

    /// Quick-start session buttons for the current directory: visible agents
    /// in registry order plus the raw shell, capped at four like the old app.
    fn splash_quick_sources(&self) -> Vec<(SidebarSource, String)> {
        let mut out: Vec<(SidebarSource, String)> = self
            .agents
            .iter()
            .enumerate()
            .filter(|(_, a)| self.agent_is_visible(&a.id))
            .map(|(i, a)| (SidebarSource::Agent(i), a.label.clone()))
            .collect();
        out.push((SidebarSource::Shell, "Shell".to_string()));
        out.truncate(4);
        out
    }

    /// Dismiss the splash and restore the saved workspace (if any); with no
    /// saved layout, start the configured default session in the launch dir.
    fn splash_continue(&mut self) {
        self.splash = false;
        self.splash_drag_over = false;
        let restored = !self.options.no_restore && self.restore_workspace();
        if restored {
            self.save_workspace();
            self.focus_changed();
        } else {
            self.new_tab();
        }
        self.needs_redraw = true;
    }

    fn splash_skip(&mut self) {
        self.splash = false;
        self.splash_drag_over = false;
        if self.tabs.is_empty() {
            self.new_tab();
        }
        self.needs_redraw = true;
    }

    /// Dismiss the splash and start the chosen quick session in this project.
    fn splash_launch_source(&mut self, source: SidebarSource) {
        self.splash = false;
        self.splash_drag_over = false;
        let cwd = self.launch_dir.clone();
        let (cols, rows) = self.default_grid();
        let spawned = match source {
            SidebarSource::Agent(index) => match self.agents.get(index).cloned() {
                Some(agent) => self.spawn_agent_pane(&agent, cols, rows, &cwd),
                None => Err("agent is no longer available".to_string()),
            },
            SidebarSource::Shell => self.spawn_pane(cols, rows, Some(cwd)),
        };
        match spawned {
            Ok(id) => {
                self.tabs.push(Tab::new(id));
                self.active_tab = self.tabs.len() - 1;
                self.focus_changed();
                self.save_workspace();
            }
            Err(e) => {
                log::warn!("could not start session from splash: {e}");
                self.toast = Some((format!("Could not start session: {e}"), Instant::now()));
                self.splash = true;
                self.refresh_splash();
            }
        }
        self.needs_redraw = true;
    }

    /// Open a recent project from the splash, switching the window's project.
    fn splash_open_project(&mut self, cwd: String) {
        let dir = PathBuf::from(cwd);
        if !dir.is_dir() {
            self.refresh_splash();
            self.needs_redraw = true;
            return;
        }
        self.splash = false;
        self.splash_drag_over = false;
        self.open_directory(dir);
    }

    /// Forget a recent project by deleting its saved workspace.
    fn splash_forget_project(&mut self, cwd: &str) {
        if let Some(dir) = self.config_dir.as_deref() {
            if let Err(e) = workspace_store::remove_workspace(dir, std::path::Path::new(cwd)) {
                log::warn!("could not forget project {cwd}: {e}");
                self.toast = Some((format!("Could not forget project: {e}"), Instant::now()));
            }
        }
        self.refresh_splash();
        self.needs_redraw = true;
    }

    /// A file/folder dropped onto the welcome screen dismisses it and
    /// continues: restore the saved layout and land the path in the shell, or
    /// (with nothing saved here) make a dropped folder the new project dir.
    fn splash_drop(&mut self, path: &std::path::Path) {
        self.splash = false;
        self.splash_drag_over = false;
        let restored = !self.options.no_restore && self.restore_workspace();
        if restored {
            self.save_workspace();
            self.on_dropped_file(path);
        } else if path.is_dir() {
            self.open_directory(path.to_path_buf());
        } else {
            self.new_tab();
            self.on_dropped_file(path);
        }
        self.focus_changed();
        self.needs_redraw = true;
    }

    fn splash_click(&mut self, x: f32, y: f32) {
        let Some(hit) = self.splash_layout.as_ref().and_then(|l| l.hit(x, y)) else {
            return;
        };
        match hit {
            SplashHit::Resume => self.splash_continue(),
            SplashHit::Quick(i) => {
                if let Some((source, _)) = self.splash_quick_sources().get(i).cloned() {
                    self.splash_launch_source(source);
                }
            }
            SplashHit::Recent(i) => {
                let recents = self.splash_recent_projects();
                if let Some(project) = recents.get(i) {
                    if project.exists {
                        self.splash_open_project(project.cwd.clone());
                    }
                }
            }
            SplashHit::Forget(i) => {
                let recents = self.splash_recent_projects();
                if let Some(project) = recents.get(i) {
                    self.splash_forget_project(&project.cwd);
                }
            }
            SplashHit::Skip => self.splash_skip(),
        }
        self.needs_redraw = true;
    }

    // ---- git summary ----

    fn pane_cwd(&self, pane: PaneId) -> Option<PathBuf> {
        let p = self.panes.get(&pane)?;
        p.session.current_cwd().or_else(|| p.cwd.clone())
    }

    /// Kick off a background `git status` for the active pane when its
    /// directory changed or the last result is stale.
    fn tick_git(&mut self, force: bool) {
        let now = Instant::now();
        if !force && now.duration_since(self.last_git_tick) < Duration::from_millis(1500) {
            return;
        }
        self.last_git_tick = now;
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        let Some(dir) = self.pane_cwd(pane) else {
            return;
        };
        let fresh = match &self.git_query {
            Some((qdir, at)) => {
                *qdir == dir && now.duration_since(*at) < Duration::from_millis(2500)
            }
            None => false,
        };
        if self.git_pending
            && self
                .git_query
                .as_ref()
                .map(|(d, _)| *d == dir)
                .unwrap_or(false)
        {
            return;
        }
        let has_result = self.git.get(&pane).map(|(d, _)| *d == dir).unwrap_or(false);
        if !force && fresh && has_result {
            return;
        }
        self.git_query = Some((dir.clone(), now));
        self.git_pending = true;
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("git-status".into())
            .spawn(move || {
                let summary = gitinfo::read_status(&dir);
                proxy.send(UserEvent::Git { pane, dir, summary });
            });
    }

    fn tick_git_details(&mut self, force: bool) {
        let now = Instant::now();
        if !force && now.duration_since(self.last_git_details_tick) < Duration::from_millis(2500) {
            return;
        }
        self.last_git_details_tick = now;
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        let Some(dir) = self.pane_cwd(pane) else {
            return;
        };
        if self.git_details_pending
            && self
                .git_details_query
                .as_ref()
                .map(|(d, _)| *d == dir)
                .unwrap_or(false)
        {
            return;
        }
        let fresh = match &self.git_details_query {
            Some((qdir, at)) => {
                *qdir == dir && now.duration_since(*at) < Duration::from_millis(5000)
            }
            None => false,
        };
        let has_result = self
            .git_details
            .as_ref()
            .map(|(d, _)| *d == dir)
            .unwrap_or(false);
        if !force && fresh && has_result {
            return;
        }
        self.git_details_query = Some((dir.clone(), now));
        self.git_details_pending = true;
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("git-details".into())
            .spawn(move || {
                let details = gitinfo::read_details(&dir);
                proxy.send(UserEvent::GitDetails { dir, details });
            });
    }

    fn git_detail_for_active(&self) -> Option<&gitinfo::GitDetails> {
        let pane = self.active_pane_id()?;
        let dir = self.pane_cwd(pane)?;
        let (stored_dir, details) = self.git_details.as_ref()?;
        (*stored_dir == dir).then_some(details)
    }

    fn git_active_summary(&self) -> Option<&GitSummary> {
        let pane = self.active_pane_id()?;
        self.git
            .get(&pane)
            .and_then(|(_, summary)| summary.as_ref())
    }

    fn compact_git_text(text: &str, fallback: &str) -> String {
        let joined = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let msg = if joined.is_empty() {
            fallback.to_string()
        } else {
            joined
        };
        if msg.chars().count() > 240 {
            let mut out: String = msg.chars().take(239).collect();
            out.push('…');
            out
        } else {
            msg
        }
    }

    fn set_git_message(&mut self, message: String, error: bool) {
        self.git_message = Some((message.clone(), error));
        self.toast = Some((message, Instant::now()));
        self.needs_redraw = true;
    }

    /// Force a status + history refresh after any git mutation.
    fn git_after_change(&mut self) {
        self.git_query = None;
        self.git_pending = false;
        self.git_details_query = None;
        self.git_details_pending = false;
        self.tick_git(true);
        if self.git_panel_open {
            self.tick_git_details(true);
        }
        self.needs_redraw = true;
    }

    fn run_git_action<F>(&mut self, action: F)
    where
        F: FnOnce(&std::path::Path) -> Result<String, String>,
    {
        let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
            self.set_git_message("Git: no active directory".to_string(), true);
            return;
        };
        match action(&dir) {
            Ok(out) => {
                let summary = Self::compact_git_text(&out, "done");
                self.set_git_message(format!("Git: {summary}"), false);
                self.git_after_change();
            }
            Err(e) => {
                let summary = Self::compact_git_text(&e, "failed");
                self.set_git_message(format!("Git failed: {summary}"), true);
                self.git_after_change();
            }
        }
    }

    fn start_git_remote(&mut self, action: RemoteAction) {
        if let Some(busy) = &self.git_busy {
            self.set_git_message(format!("Git: {busy} already in progress…"), false);
            return;
        }
        let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
            self.set_git_message("Git: no active directory".to_string(), true);
            return;
        };
        self.git_busy = Some(action.label().to_string());
        self.git_message = None;
        self.needs_redraw = true;
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("git-remote".into())
            .spawn(move || {
                let result = gitinfo::remote(&dir, action);
                proxy.send(UserEvent::GitAction { action, result });
            });
    }

    fn git_change_rows(&self) -> Vec<GitChangeRow> {
        let Some(s) = self.git_active_summary() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let groups: [(GitChangeGroup, &str); 4] = [
            (GitChangeGroup::Conflicted, "Conflicts"),
            (GitChangeGroup::Staged, "Staged"),
            (GitChangeGroup::Unstaged, "Changes"),
            (GitChangeGroup::Untracked, "Untracked"),
        ];
        for (group, label) in groups {
            let files: Vec<&gitinfo::ChangedFile> = s
                .files
                .iter()
                .filter(|f| match group {
                    GitChangeGroup::Conflicted => f.is_conflicted(),
                    GitChangeGroup::Staged => f.is_staged(),
                    GitChangeGroup::Unstaged => f.is_unstaged(),
                    GitChangeGroup::Untracked => f.is_untracked(),
                })
                .collect();
            if files.is_empty() {
                continue;
            }
            out.push(GitChangeRow::Header {
                label: format!("{label} ({})", files.len()),
            });
            for file in files {
                let badge = match group {
                    GitChangeGroup::Conflicted => 'U',
                    GitChangeGroup::Untracked => '?',
                    GitChangeGroup::Unstaged => {
                        if file.worktree == 'D' {
                            'D'
                        } else {
                            'M'
                        }
                    }
                    GitChangeGroup::Staged => match file.index {
                        'A' => 'A',
                        'R' => 'R',
                        'D' => 'D',
                        'C' => 'C',
                        _ => 'M',
                    },
                };
                out.push(GitChangeRow::File {
                    path: file.path.clone(),
                    badge,
                    group,
                });
            }
        }
        out
    }

    fn git_branch_rows(&self) -> Vec<GitBranchRow> {
        let Some(details) = self.git_detail_for_active() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if !details.branches.local.is_empty() {
            out.push(GitBranchRow::Header(format!(
                "Local ({})",
                details.branches.local.len()
            )));
            for branch in &details.branches.local {
                out.push(GitBranchRow::Local {
                    name: branch.name.clone(),
                    upstream: branch.upstream.clone(),
                    current: branch.current,
                });
            }
        }
        if !details.branches.remote.is_empty() {
            out.push(GitBranchRow::Header(format!(
                "Remote ({})",
                details.branches.remote.len()
            )));
            for branch in &details.branches.remote {
                out.push(GitBranchRow::Remote {
                    name: branch.name.clone(),
                });
            }
        }
        out
    }

    fn git_selected_commit_info(&self) -> Option<(String, String)> {
        let hash = self.git_selected_commit.as_ref()?;
        let details = self.git_detail_for_active()?;
        let commit = details.commits.iter().find(|c| &c.hash == hash)?;
        Some((commit.hash.clone(), commit.subject.clone()))
    }

    fn git_tab_row_metrics(&self, lay: &ui::GitPanelLayout) -> (usize, f32, usize) {
        let scale = self.scale;
        let (total, row_h) = match self.git_tab {
            GitTab::Changes => (self.git_change_rows().len(), ui::GIT_ROW_H * scale),
            GitTab::Branches => (self.git_branch_rows().len(), ui::GIT_ROW_H * scale),
            GitTab::History => {
                let total = self
                    .git_detail_for_active()
                    .map(|d| d.commits.len())
                    .unwrap_or(0);
                (total, ui::GIT_COMMIT_ROW_H * scale)
            }
        };
        let visible = if row_h > 0.0 {
            ((lay.content.h / row_h).floor() as usize).max(1)
        } else {
            1
        };
        (total, row_h, visible)
    }

    fn git_open_commit_form(&mut self, stage_all_default: bool) {
        self.open_form(
            "Git: commit",
            vec![
                FormField::text("Message", ""),
                FormField::toggle("Stage all changes", stage_all_default),
            ],
            FormAction::GitCommit,
        );
    }

    fn git_panel_click(&mut self, x: f32, y: f32) {
        let lay = ui::git_panel_layout(
            self.width as f32,
            self.height as f32,
            self.scale,
            self.extra_bottom(),
        );
        // Toolbar.
        for (i, rect) in lay.toolbar.iter().enumerate() {
            if !rect.contains(x, y) {
                continue;
            }
            match i {
                0 => self.start_git_remote(RemoteAction::Fetch),
                1 => self.start_git_remote(RemoteAction::Pull),
                2 => self.start_git_remote(RemoteAction::Push),
                3 => self.run_git_action(|dir| {
                    gitinfo::stage_all(dir).map(|_| "staged all changes".to_string())
                }),
                _ => self.git_open_commit_form(false),
            }
            return;
        }
        // Tabs.
        for (i, rect) in lay.tabs.iter().enumerate() {
            if !rect.contains(x, y) {
                continue;
            }
            self.git_tab = match i {
                0 => GitTab::Changes,
                1 => GitTab::Branches,
                _ => GitTab::History,
            };
            self.git_scroll = 0;
            self.needs_redraw = true;
            return;
        }
        // Footer actions.
        if self.git_tab == GitTab::Branches {
            if ui::git_new_branch_box(lay.footer, self.scale).contains(x, y) {
                self.open_form(
                    "Git: new branch",
                    vec![FormField::text("Branch name", "")],
                    FormAction::GitNewBranch,
                );
                return;
            }
        } else if self.git_tab == GitTab::History {
            if let Some((commit, subject)) = self.git_selected_commit_info() {
                let boxes = ui::git_footer_actions(lay.footer, self.scale, 4);
                if let Some(i) = boxes.iter().position(|r| r.contains(x, y)) {
                    let title_subject = if subject.is_empty() {
                        "(no subject)".to_string()
                    } else {
                        subject.clone()
                    };
                    if i < 3 {
                        let mode = [ResetMode::Soft, ResetMode::Mixed, ResetMode::Hard][i];
                        self.open_form(
                            &format!(
                                "Git: rollback {} to {}",
                                mode.id(),
                                &commit[..commit.len().min(7)]
                            ),
                            vec![FormField::text(
                                &format!(
                                    "Reset {} to {} ({}) — type yes to confirm",
                                    mode.flag(),
                                    &commit[..commit.len().min(7)],
                                    title_subject
                                ),
                                "",
                            )],
                            FormAction::GitRollbackConfirm {
                                commit,
                                subject,
                                mode,
                            },
                        );
                    } else {
                        self.open_form(
                            &format!(
                                "Git: checkout {} (detached)",
                                &commit[..commit.len().min(7)]
                            ),
                            vec![FormField::text(
                                &format!(
                                    "Checkout {} ({}) — type yes to confirm",
                                    &commit[..commit.len().min(7)],
                                    title_subject
                                ),
                                "",
                            )],
                            FormAction::GitCheckoutCommitConfirm { commit, subject },
                        );
                    }
                    return;
                }
            }
        }
        if !lay.content.contains(x, y) {
            return;
        }
        let (total, row_h, visible) = self.git_tab_row_metrics(&lay);
        if total > visible && x >= lay.content.x + lay.content.w - 8.0 * self.scale {
            self.git_scroll = ui::list_scroll_at(y, lay.content.y, lay.content.h, visible, total);
            self.drag = Some(Drag::GitScrollbar);
            self.needs_redraw = true;
            return;
        }
        let total = total.max(1);
        self.git_scroll = ui::clamp_list_scroll(self.git_scroll, total, visible);
        let Some(idx) = ui::list_row_at(lay.content.y, lay.content.h, y, self.git_scroll, row_h)
        else {
            return;
        };
        match self.git_tab {
            GitTab::Changes => {
                let rows = self.git_change_rows();
                let Some(GitChangeRow::File { path, group, .. }) = rows.get(idx).cloned() else {
                    return;
                };
                let row_y = lay.content.y + (idx - self.git_scroll) as f32 * row_h;
                let row_rect = Box2::new(
                    lay.content.x + 4.0 * self.scale,
                    row_y,
                    (lay.content.w - 8.0 * self.scale).max(0.0),
                    (row_h - 2.0 * self.scale).max(0.0),
                );
                let (stage_rect, discard_rect) = ui::git_file_action_boxes(row_rect, self.scale);
                if stage_rect.contains(x, y) {
                    match group {
                        GitChangeGroup::Staged => self.run_git_action(|dir| {
                            gitinfo::unstage(dir, std::slice::from_ref(&path))
                                .map(|_| format!("unstaged {path}"))
                        }),
                        _ => self.run_git_action(|dir| {
                            gitinfo::stage(dir, std::slice::from_ref(&path))
                                .map(|_| format!("staged {path}"))
                        }),
                    }
                } else if discard_rect.contains(x, y) {
                    let untracked = group == GitChangeGroup::Untracked;
                    let title = if untracked {
                        format!("Git: delete untracked {path}")
                    } else {
                        format!("Git: discard changes to {path}")
                    };
                    let prompt = if untracked {
                        "Type yes to delete this untracked file"
                    } else {
                        "Type yes to discard changes (index and working tree)"
                    };
                    self.open_form(
                        &title,
                        vec![FormField::text(prompt, "")],
                        FormAction::GitDiscardPathConfirm { path, untracked },
                    );
                }
            }
            GitTab::Branches => {
                let rows = self.git_branch_rows();
                match rows.get(idx).cloned() {
                    Some(GitBranchRow::Local {
                        name,
                        current: false,
                        ..
                    }) => {
                        self.run_git_action(|dir| gitinfo::checkout(dir, &name, false));
                    }
                    Some(GitBranchRow::Remote { name }) => {
                        self.run_git_action(|dir| gitinfo::checkout_remote(dir, &name));
                    }
                    _ => {}
                }
            }
            GitTab::History => {
                let Some(details) = self.git_detail_for_active().cloned() else {
                    return;
                };
                let Some(commit) = details.commits.get(idx) else {
                    return;
                };
                if self.git_selected_commit.as_deref() == Some(commit.hash.as_str()) {
                    self.git_selected_commit = None;
                } else {
                    self.git_selected_commit = Some(commit.hash.clone());
                }
                self.needs_redraw = true;
            }
        }
    }

    fn git_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if !self.git_panel_open {
            return false;
        }
        if self.shortcut(key, mods).is_some() {
            return false;
        }
        let lay = ui::git_panel_layout(
            self.width as f32,
            self.height as f32,
            self.scale,
            self.extra_bottom(),
        );
        let (total, _, visible) = self.git_tab_row_metrics(&lay);
        let page = visible.saturating_sub(1).max(1);
        if self.git_tab == GitTab::History {
            let hashes: Vec<String> = self
                .git_detail_for_active()
                .map(|d| d.commits.iter().map(|c| c.hash.clone()).collect())
                .unwrap_or_default();
            if !hashes.is_empty() {
                let current = self
                    .git_selected_commit
                    .as_ref()
                    .and_then(|h| hashes.iter().position(|x| x == h));
                let target = match key {
                    WKey::Named(NamedKey::ArrowUp) => Some(match current {
                        Some(i) => i.saturating_sub(1),
                        None => 0,
                    }),
                    WKey::Named(NamedKey::ArrowDown) => Some(match current {
                        Some(i) => (i + 1).min(hashes.len() - 1),
                        None => 0,
                    }),
                    WKey::Named(NamedKey::Home) => Some(0),
                    WKey::Named(NamedKey::End) => Some(hashes.len() - 1),
                    _ => None,
                };
                if let Some(idx) = target {
                    self.git_selected_commit = Some(hashes[idx].clone());
                    self.git_scroll =
                        ui::palette_scroll(idx, hashes.len(), visible, self.git_scroll);
                    self.needs_redraw = true;
                    return true;
                }
            }
        }
        match key {
            WKey::Named(NamedKey::Escape) => {
                self.git_panel_open = false;
            }
            WKey::Named(NamedKey::ArrowUp) => {
                self.git_scroll = ui::scroll_list(self.git_scroll, -1, total, visible);
            }
            WKey::Named(NamedKey::ArrowDown) => {
                self.git_scroll = ui::scroll_list(self.git_scroll, 1, total, visible);
            }
            WKey::Named(NamedKey::PageUp) => {
                self.git_scroll =
                    ui::scroll_list(self.git_scroll, -(page as isize), total, visible);
            }
            WKey::Named(NamedKey::PageDown) => {
                self.git_scroll = ui::scroll_list(self.git_scroll, page as isize, total, visible);
            }
            WKey::Named(NamedKey::Home) => {
                self.git_scroll = 0;
            }
            WKey::Named(NamedKey::End) => {
                self.git_scroll = ui::clamp_list_scroll(total, total, visible);
            }
            _ => return false,
        }
        self.needs_redraw = true;
        true
    }

    // ---- links ----

    /// Update the hovered link under the pointer (only with Ctrl held) and
    /// the window cursor shape. Returns the link, if any.
    fn refresh_hover_link(&mut self) -> Option<String> {
        let link = if self.modifiers.control_key()
            && self.drag.is_none()
            && self.palette.is_none()
            && !self.help_open
        {
            let (x, y) = self.pointer;
            self.pane_at(x, y).and_then(|pane| {
                let hit = self.cell_at(pane, x, y)?;
                let term = &self.panes.get(&pane)?.term;
                link_at(term, hit.abs_line, hit.col)
            })
        } else {
            None
        };
        if link != self.hover_link {
            self.hover_link = link.clone();
            self.needs_redraw = true;
        }
        let want_cursor = self.hover_link.is_some();
        if want_cursor != self.link_cursor {
            self.link_cursor = want_cursor;
            if let Some(w) = &self.window {
                w.set_cursor(if want_cursor {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Default
                });
            }
        }
        self.hover_link.clone()
    }

    // ---- context menu / settings ----

    fn open_context_menu(&mut self, pane: PaneId, x: f32, y: f32) {
        let (has_selection, has_scrollback, has_transcript) = match self.panes.get(&pane) {
            Some(p) => (
                p.selection.is_some(),
                p.term.scrollback_len() > 0,
                !p.term.transcript().is_empty(),
            ),
            None => return,
        };
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if tab.layout.contains(pane) {
                if tab.active != pane {
                    tab.clear_maximize();
                }
                tab.active = pane;
            }
        }
        let maximized = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.is_maximized(pane))
            .unwrap_or(false);
        let has_block = self
            .panes
            .get(&pane)
            .map(|p| blocks::last_block(&p.block_marks, &p.term).is_some())
            .unwrap_or(false);
        let has_worktree = self
            .panes
            .get(&pane)
            .map(|p| p.worktree.is_some())
            .unwrap_or(false);
        let items = vec![
            MenuItem {
                action: MenuAction::Copy,
                label: "Copy".to_string(),
                shortcut: "Ctrl+Shift+C",
                enabled: has_selection,
            },
            MenuItem {
                action: MenuAction::Paste,
                label: "Paste".to_string(),
                shortcut: "Ctrl+Shift+V",
                enabled: true,
            },
            MenuItem {
                action: MenuAction::SelectAll,
                label: "Select all".to_string(),
                shortcut: "",
                enabled: true,
            },
            MenuItem {
                action: MenuAction::CopyTranscript,
                label: "Copy transcript".to_string(),
                shortcut: "",
                enabled: has_transcript,
            },
            MenuItem {
                action: MenuAction::SaveTranscript,
                label: "Save transcript…".to_string(),
                shortcut: "",
                enabled: has_transcript,
            },
            MenuItem {
                action: MenuAction::ClearScrollback,
                label: "Clear scrollback".to_string(),
                shortcut: "",
                enabled: has_scrollback,
            },
            MenuItem {
                action: MenuAction::CopyLastOutput,
                label: "Copy last command output".to_string(),
                shortcut: "",
                enabled: has_block,
            },
            MenuItem {
                action: MenuAction::RerunLastCommand,
                label: "Rerun last command".to_string(),
                shortcut: "",
                enabled: has_block,
            },
            MenuItem {
                action: MenuAction::SplitRight,
                label: "Split right".to_string(),
                shortcut: "Ctrl+Shift+D",
                enabled: true,
            },
            MenuItem {
                action: MenuAction::SplitDown,
                label: "Split down".to_string(),
                shortcut: "Ctrl+Shift+E",
                enabled: true,
            },
            MenuItem {
                action: MenuAction::MaximizePane,
                label: if maximized {
                    "Restore pane size"
                } else {
                    "Maximize pane"
                }
                .to_string(),
                shortcut: "Ctrl+Shift+M",
                enabled: true,
            },
            MenuItem {
                action: MenuAction::BalancePanes,
                label: "Balance panes".to_string(),
                shortcut: "Ctrl+Shift+A",
                enabled: true,
            },
            MenuItem {
                action: MenuAction::ReviewWorktree,
                label: "Review worktree changes…".to_string(),
                shortcut: "",
                enabled: has_worktree,
            },
            MenuItem {
                action: MenuAction::ClosePane,
                label: "Close pane".to_string(),
                shortcut: "Ctrl+Shift+W",
                enabled: true,
            },
        ];
        self.menu = Some(ContextMenu {
            anchor: (x, y),
            items,
            hover: None,
        });
        self.needs_redraw = true;
    }

    fn activate_menu(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
        let anchor = self.menu.as_ref().map(|m| m.anchor).unwrap_or((0.0, 0.0));
        self.menu = None;
        match action {
            MenuAction::Copy => self.copy_selection(),
            MenuAction::Paste => self.paste_clipboard(),
            MenuAction::SelectAll => {
                if let Some(id) = self.active_pane_id() {
                    if let Some(p) = self.panes.get_mut(&id) {
                        let last = p.term.absolute_line_count().saturating_sub(1);
                        p.selection = Some(Selection {
                            anchor: (0, 0),
                            focus: (last, usize::MAX / 2),
                            mode: SelectionMode::Line,
                        });
                        p.scroll_offset = 0;
                    }
                }
            }
            MenuAction::ClearScrollback => {
                if let Some(id) = self.active_pane_id() {
                    if let Some(p) = self.panes.get_mut(&id) {
                        p.term.feed(b"\x1b[2J\x1b[3J\x1b[H");
                        p.selection = None;
                        p.scroll_offset = 0;
                    }
                }
            }
            MenuAction::CopyTranscript => self.copy_transcript(),
            MenuAction::SaveTranscript => self.start_save_transcript(),
            MenuAction::CopyLastOutput => self.copy_last_output(),
            MenuAction::RerunLastCommand => self.rerun_last_command(),
            MenuAction::SplitRight => self.split_active(Axis::Horizontal),
            MenuAction::SplitDown => self.split_active(Axis::Vertical),
            MenuAction::MaximizePane => self.toggle_maximize_active(),
            MenuAction::BalancePanes => self.balance_panes(),
            MenuAction::ClosePane => self.close_active_pane(),
            MenuAction::ReviewWorktree => {
                if let Some(id) = self.active_pane_id() {
                    self.open_worktree_panel(id);
                }
            }
            MenuAction::TodoOpenAgentMenu(task) => {
                self.open_todo_agent_chooser(task, anchor);
            }
            MenuAction::TodoDispatch { task, agent } => {
                let cwd = self.todo_dir.clone().unwrap_or_else(|| self.todo_cwd());
                if let Some(text) = task {
                    if let Err(e) = self.dispatch_todo_task(&text, agent, &cwd) {
                        self.toast =
                            Some((format!("Could not dispatch task: {e}"), Instant::now()));
                    }
                } else {
                    match self.dispatch_todo_all(&cwd, agent, false, None) {
                        Ok(list) => {
                            let label = self
                                .agents
                                .get(agent)
                                .map(|a| a.label.clone())
                                .unwrap_or_else(|| "agent".into());
                            self.toast = Some((
                                format!(
                                    "Dispatched {} task{} to {label}",
                                    list.len(),
                                    if list.len() == 1 { "" } else { "s" }
                                ),
                                Instant::now(),
                            ));
                        }
                        Err(e) => {
                            self.toast =
                                Some((format!("Could not dispatch tasks: {e}"), Instant::now()));
                        }
                    }
                }
            }
        }
        let _ = event_loop;
        self.needs_redraw = true;
    }

    fn menu_panel(&self, menu: &ContextMenu) -> Box2 {
        ui::context_menu_panel(
            menu.anchor.0,
            menu.anchor.1,
            menu.items.len(),
            self.width as f32,
            self.height as f32,
            self.scale,
        )
    }

    fn apply_theme_index(&mut self, index: usize) {
        let themes = Theme::all();
        if index < themes.len() {
            self.theme_index = index;
            self.theme = themes[index].clone();
            self.persist_settings();
            self.needs_redraw = true;
        }
    }

    fn change_font_size(&mut self, delta: f32) {
        self.font_size = (self.font_size + delta).clamp(8.0, 32.0);
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn change_line_height(&mut self, delta: f32) {
        // Snap to two decimals so persisted values stay tidy.
        let next = ((self.line_height + delta) * 100.0).round() / 100.0;
        self.line_height = config::clamp_line_height(next);
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn change_bold_weight(&mut self, delta: i32) {
        self.bold_weight = config::cycle_bold_weight(self.bold_weight, delta);
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn change_opacity(&mut self, delta: f32) {
        let next = ((self.opacity + delta) * 100.0).round() / 100.0;
        self.opacity = config::clamp_opacity(next);
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn set_copy_on_select(&mut self, value: bool) {
        self.copy_on_select = value;
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn set_auto_balance_panes(&mut self, value: bool) {
        self.auto_balance_panes = value;
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn set_ligatures(&mut self, value: bool) {
        self.ligatures = value;
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn set_desktop_notifications(&mut self, value: bool) {
        self.notifications.desktop = value;
        if let Some(dir) = &self.config_dir {
            if let Err(e) = notify::save_notifications(dir, &self.notifications) {
                log::warn!("could not save notification settings: {e}");
            }
        }
        self.needs_redraw = true;
    }

    fn ntfy_prompt_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if self.ntfy_prompt.is_none() {
            return false;
        }
        let ctrl_or_alt = mods.control_key() || mods.alt_key() || mods.super_key();
        match key {
            WKey::Named(NamedKey::Escape) if !ctrl_or_alt => {
                self.ntfy_prompt = None;
            }
            WKey::Named(NamedKey::Enter) if !ctrl_or_alt => {
                let (server_edit, value) =
                    self.ntfy_prompt.take().unwrap_or((false, String::new()));
                let value = value.trim().to_string();
                let msg = if server_edit {
                    let server = if value.is_empty() {
                        notify::DEFAULT_NTFY_SERVER.to_string()
                    } else {
                        value.clone()
                    };
                    self.notifications.ntfy.server = server.clone();
                    format!("ntfy server set: {server}")
                } else {
                    self.notifications.ntfy.topic = value.clone();
                    if value.is_empty() {
                        "ntfy disabled (empty topic)".to_string()
                    } else {
                        format!("ntfy topic set: {value}")
                    }
                };
                if let Some(dir) = &self.config_dir {
                    if let Err(e) = notify::save_notifications(dir, &self.notifications) {
                        log::warn!("could not save notification settings: {e}");
                    }
                }
                self.toast = Some((msg, Instant::now()));
            }
            WKey::Named(NamedKey::Backspace) if !ctrl_or_alt => {
                if let Some((_, text)) = self.ntfy_prompt.as_mut() {
                    text.pop();
                }
            }
            WKey::Named(NamedKey::Space) if !ctrl_or_alt => {
                if let Some((_, text)) = self.ntfy_prompt.as_mut() {
                    text.push(' ');
                }
            }
            WKey::Character(c) if !ctrl_or_alt => {
                if let Some((_, text)) = self.ntfy_prompt.as_mut() {
                    text.push_str(c);
                }
            }
            _ => return true,
        }
        self.needs_redraw = true;
        true
    }

    fn save_envs(&mut self) {
        if let Some(dir) = &self.config_dir {
            if let Err(e) = envs::save_profiles(dir, &self.envs) {
                log::warn!("could not save environments: {e}");
            }
        }
    }

    fn git_stage_all(&mut self) {
        self.run_git_action(|dir| {
            gitinfo::stage_all(dir).map(|_| "staged all changes".to_string())
        });
    }

    fn remove_env(&mut self, index: usize) {
        if index < self.envs.len() {
            let removed = self.envs.remove(index);
            self.save_envs();
            self.toast = Some((
                format!("Removed environment: {}", removed.name),
                Instant::now(),
            ));
            self.needs_redraw = true;
        }
    }

    fn reload_config(&mut self) {
        let Some(dir) = self.config_dir.clone() else {
            return;
        };
        self.snippets = snippets::load_snippets(&dir);
        self.custom_agents = agents::load_custom_agents(Some(&dir));
        self.agents = agents::load_agents(Some(&dir));
        self.envs = envs::load_profiles(&dir);
        self.notifications = notify::load_notifications(&dir);
        self.plugin_commands = nplugins::load_plugins(Some(&dir));
        self.plugin_manifests = nplugins::list_plugin_manifests(&dir.join(nplugins::PLUGINS_DIR));
        self.keybindings = keybindings::load_keybindings(&dir);
        self.key_capture = None;
        self.persistent = tmux::load_settings(&dir).persistent;
        let settings = config::load_settings(&dir);
        self.default_agent = settings.default_agent;
        self.visible_agents = settings.visible_agents;
        self.worktree_base_dir = settings.worktree_base_dir;
        self.auto_balance_panes = settings.auto_balance_panes;
        self.agent_scroll = self
            .agent_scroll
            .min(self.sidebar_sources().len().saturating_sub(1));
        if self.files_open {
            self.refresh_files();
        }
        if self.todo_open {
            self.refresh_todo();
        }
        self.toast = Some((
            format!(
                "Reloaded config: {} snippets, {} agents, {} environments, {} plugins",
                self.snippets.len(),
                self.agents.len(),
                self.envs.len(),
                self.plugin_commands.len()
            ),
            Instant::now(),
        ));
        self.needs_redraw = true;
    }

    fn set_cursor_blink(&mut self, value: bool) {
        self.cursor_blink = value;
        if !value {
            self.cursor_on = true;
        }
        self.persist_settings();
        self.needs_redraw = true;
    }

    // ---- fonts / todo.txt ----

    /// Step through "System monospace" and every detected monospace family.
    fn cycle_font_family(&mut self, delta: i32) {
        let mut options: Vec<Option<String>> = vec![None];
        options.extend(self.font_families.iter().cloned().map(Some));
        let current = options
            .iter()
            .position(|o| *o == self.font_family)
            .unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(options.len() as i32) as usize;
        self.font_family = options[next].clone();
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn font_family_label(&self) -> String {
        self.font_family
            .clone()
            .unwrap_or_else(|| "System monospace".to_string())
    }

    fn todo_list_layout(&self) -> ui::TodoListLayout {
        ui::todo_list_layout(
            self.width as f32,
            self.height as f32,
            self.scale,
            self.extra_bottom(),
        )
    }

    fn todo_reveal_selection(&mut self, visible: usize) {
        self.todo_scroll = ui::palette_scroll(
            self.todo_selected,
            self.todo_items.len(),
            visible,
            self.todo_scroll,
        );
    }

    fn todo_clamp_selection_to_view(&mut self, visible: usize) {
        let total = self.todo_items.len();
        if total == 0 {
            self.todo_selected = 0;
            self.todo_scroll = 0;
            return;
        }
        self.todo_scroll = ui::clamp_list_scroll(self.todo_scroll, total, visible);
        let last = (self.todo_scroll + visible.max(1) - 1).min(total - 1);
        self.todo_selected = self.todo_selected.clamp(self.todo_scroll, last);
    }

    fn refresh_todo(&mut self) {
        let Some(dir) = self.todo_dir.clone() else {
            return;
        };
        let path = todo::todo_path(&dir);
        match todo::load(&path) {
            Ok((lines, items)) => {
                self.todo_lines = lines;
                self.todo_items = items;
                self.todo_error = None;
                self.todo_selected = self
                    .todo_selected
                    .min(self.todo_items.len().saturating_sub(1));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.todo_lines.clear();
                self.todo_items.clear();
                self.todo_error = Some("No todo.txt in this directory".to_string());
            }
            Err(e) => {
                self.todo_lines.clear();
                self.todo_items.clear();
                self.todo_error = Some(format!("Could not read todo.txt: {e}"));
            }
        }
        let lay = self.todo_list_layout();
        self.todo_clamp_selection_to_view(lay.visible);
    }

    fn open_todo(&mut self) {
        let dir = self
            .active_pane_id()
            .and_then(|p| self.pane_cwd(p))
            .filter(|d| d.is_dir())
            .unwrap_or_else(|| self.launch_dir.clone());
        self.todo_dir = Some(dir);
        self.todo_selected = 0;
        self.todo_scroll = 0;
        self.refresh_todo();
        self.needs_redraw = true;
    }

    fn toggle_todo(&mut self, item_index: usize) {
        let Some(item) = self.todo_items.get(item_index).cloned() else {
            return;
        };
        let Some(dir) = self.todo_dir.clone() else {
            return;
        };
        let path = todo::todo_path(&dir);
        match todo::toggle_in_file(&path, item.line, &todo::today()) {
            Ok((lines, items)) => {
                self.todo_lines = lines;
                self.todo_items = items;
                self.todo_error = None;
                self.todo_selected = self
                    .todo_selected
                    .min(self.todo_items.len().saturating_sub(1));
            }
            Err(e) => {
                self.todo_error = Some(format!("Could not update todo.txt: {e}"));
            }
        }
        let lay = self.todo_list_layout();
        self.todo_clamp_selection_to_view(lay.visible);
        self.needs_redraw = true;
    }

    /// Directory the todo panel/API works in: the open panel's directory,
    /// otherwise the active pane's cwd, otherwise the launch directory.
    fn todo_cwd(&self) -> PathBuf {
        self.todo_dir
            .clone()
            .or_else(|| {
                self.active_pane_id()
                    .and_then(|p| self.pane_cwd(p))
                    .filter(|d| d.is_dir())
            })
            .unwrap_or_else(|| self.launch_dir.clone())
    }

    fn open_todo_context_menu(&mut self, item_index: usize, x: f32, y: f32) {
        let Some(item) = self.todo_items.get(item_index) else {
            return;
        };
        let text = todo::item_task_text(item);
        let has_open = self.todo_items.iter().any(|i| !i.done);
        let items = vec![
            MenuItem {
                action: MenuAction::TodoOpenAgentMenu(Some(text)),
                label: "Send task to agent…".to_string(),
                shortcut: "",
                enabled: !item.done,
            },
            MenuItem {
                action: MenuAction::TodoOpenAgentMenu(None),
                label: "Dispatch open tasks to agent…".to_string(),
                shortcut: "",
                enabled: has_open,
            },
        ];
        self.todo_selected = item_index;
        self.menu = Some(ContextMenu {
            anchor: (x, y),
            items,
            hover: None,
        });
        self.needs_redraw = true;
    }

    fn open_todo_agent_chooser(&mut self, task: Option<String>, anchor: (f32, f32)) {
        if self.agents.is_empty() {
            self.toast = Some(("No agents configured".to_string(), Instant::now()));
            return;
        }
        let items = self
            .agents
            .iter()
            .enumerate()
            .map(|(i, agent)| MenuItem {
                action: MenuAction::TodoDispatch {
                    task: task.clone(),
                    agent: i,
                },
                label: agent.label.clone(),
                shortcut: "",
                enabled: true,
            })
            .collect();
        self.menu = Some(ContextMenu {
            anchor,
            items,
            hover: None,
        });
        self.needs_redraw = true;
    }

    /// Spawn a fresh independent agent pane/tab for one task, remember the
    /// assignment, and queue the task text to be typed after the agent boots.
    fn dispatch_todo_task(
        &mut self,
        text: &str,
        agent_index: usize,
        cwd: &std::path::Path,
    ) -> Result<todo::TaskAssignment, String> {
        let task = text.trim();
        if task.is_empty() {
            return Err("cannot dispatch an empty task".to_string());
        }
        let agent = self
            .agents
            .get(agent_index)
            .cloned()
            .ok_or_else(|| "unknown agent".to_string())?;
        let (cols, rows) = self.default_grid();
        let pane = self.spawn_agent_pane(&agent, cols, rows, cwd)?;
        self.tabs.push(Tab::new(pane));
        self.active_tab = self.tabs.len() - 1;
        self.focus_changed();
        self.save_workspace();
        let assignment = todo::TaskAssignment {
            key: todo::task_key(task),
            task: task.to_string(),
            mode: agent.id.clone(),
            label: agent.label.clone(),
            pane,
            at: todo::now_ms(),
        };
        self.todo_assignments.insert(assignment.clone());
        self.todo_prompts.push(TodoPrompt {
            pane,
            text: task.to_string(),
            due: Instant::now() + todo::AGENT_BOOT,
        });
        self.needs_redraw = true;
        Ok(assignment)
    }

    /// Dispatch the open tasks in `<cwd>/todo.txt`, one independent agent
    /// tab per task. Already-assigned tasks are skipped unless
    /// `include_assigned` is set; dispatching never ticks tasks off.
    fn dispatch_todo_all(
        &mut self,
        cwd: &std::path::Path,
        agent_index: usize,
        include_assigned: bool,
        texts: Option<&[String]>,
    ) -> Result<Vec<todo::TaskAssignment>, String> {
        let path = todo::todo_path(cwd);
        let (_, items) = match todo::load(&path) {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), Vec::new()),
            Err(e) => return Err(format!("could not read todo.txt: {e}")),
        };
        let targets =
            todo::tasks_to_dispatch(&items, texts, include_assigned, &self.todo_assignments);
        let mut out = Vec::new();
        for text in targets {
            out.push(self.dispatch_todo_task(&text, agent_index, cwd)?);
        }
        Ok(out)
    }

    /// Type queued task prompts into their agent panes once each has booted.
    /// Returns the next pending deadline, if any, so the event loop wakes up.
    fn tick_todo_prompts(&mut self, now: Instant) -> Option<Instant> {
        if self.todo_prompts.is_empty() {
            return None;
        }
        let mut next: Option<Instant> = None;
        let mut remaining = Vec::new();
        for prompt in self.todo_prompts.drain(..) {
            if now < prompt.due {
                next = Some(next.map_or(prompt.due, |n: Instant| n.min(prompt.due)));
                remaining.push(prompt);
                continue;
            }
            if let Some(pane) = self.panes.get_mut(&prompt.pane) {
                if pane.exited.is_none() {
                    // \r, not \n: TUI agents read raw-mode stdin where Enter is CR.
                    let mut data = prompt.text.into_bytes();
                    data.push(b'\r');
                    pane.session.write(&data);
                    pane.scroll_offset = 0;
                }
            }
        }
        self.todo_prompts = remaining;
        next
    }

    fn todo_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if !self.todo_open {
            return false;
        }
        if self.shortcut(key, mods).is_some() {
            return false;
        }
        let lay = self.todo_list_layout();
        let total = self.todo_items.len();
        let page = lay.visible.saturating_sub(1).max(1);
        match key {
            WKey::Named(NamedKey::Escape) => self.todo_open = false,
            WKey::Named(NamedKey::ArrowUp) => {
                if total > 0 {
                    self.todo_selected = commands::move_selection(self.todo_selected, total, -1);
                    self.todo_reveal_selection(lay.visible);
                }
            }
            WKey::Named(NamedKey::ArrowDown) => {
                if total > 0 {
                    self.todo_selected = commands::move_selection(self.todo_selected, total, 1);
                    self.todo_reveal_selection(lay.visible);
                }
            }
            WKey::Named(NamedKey::PageUp) => {
                self.todo_scroll =
                    ui::scroll_list(self.todo_scroll, -(page as isize), total, lay.visible);
                self.todo_clamp_selection_to_view(lay.visible);
            }
            WKey::Named(NamedKey::PageDown) => {
                self.todo_scroll =
                    ui::scroll_list(self.todo_scroll, page as isize, total, lay.visible);
                self.todo_clamp_selection_to_view(lay.visible);
            }
            WKey::Named(NamedKey::Home) => {
                if total > 0 {
                    self.todo_selected = 0;
                    self.todo_scroll = 0;
                }
            }
            WKey::Named(NamedKey::End) => {
                if total > 0 {
                    self.todo_selected = total - 1;
                    self.todo_scroll = ui::clamp_list_scroll(total, total, lay.visible);
                }
            }
            WKey::Character(c)
                if !mods.control_key()
                    && !mods.alt_key()
                    && !mods.super_key()
                    && c.as_str().eq_ignore_ascii_case("d") =>
            {
                if total > 0 {
                    let idx = self.todo_selected;
                    let anchor = (
                        lay.panel.x + 40.0 * self.scale,
                        lay.panel.y + 50.0 * self.scale,
                    );
                    self.open_todo_context_menu(idx, anchor.0, anchor.1);
                }
            }
            WKey::Character(c)
                if !mods.control_key()
                    && !mods.alt_key()
                    && !mods.super_key()
                    && c.as_str().eq_ignore_ascii_case("a") =>
            {
                if self.todo_items.iter().any(|i| !i.done) {
                    let anchor = (
                        lay.panel.x + 40.0 * self.scale,
                        lay.panel.y + 50.0 * self.scale,
                    );
                    self.open_todo_agent_chooser(None, anchor);
                }
            }
            WKey::Named(NamedKey::Enter) | WKey::Named(NamedKey::Space) if total > 0 => {
                let idx = self.todo_selected;
                self.toggle_todo(idx);
            }
            _ => {}
        }
        self.needs_redraw = true;
        true
    }

    // ---- special keys / diagnostics / drops ----

    fn send_special_key(&mut self, key: SpecialKey) {
        let mut wrote = false;
        for id in self.input_targets() {
            let Some(pane) = self.panes.get_mut(&id) else {
                continue;
            };
            if pane.exited.is_some() {
                continue;
            }
            let bytes = special_key_bytes(key, pane.term.modes());
            if !bytes.is_empty() {
                pane.session.write(&bytes);
                pane.scroll_offset = 0;
                wrote = true;
            }
        }
        if wrote {
            self.needs_redraw = true;
        }
    }

    fn diagnostics_text(&self) -> String {
        let mut extra: Vec<(&str, String)> = vec![
            (
                "app",
                format!("hivefield {} (native renderer)", env!("CARGO_PKG_VERSION")),
            ),
            (
                "renderer",
                "custom 2D renderer, Vulkan-only backend".to_string(),
            ),
            ("launch_dir", self.launch_dir.display().to_string()),
            (
                "shell",
                self.options
                    .shell
                    .clone()
                    .unwrap_or_else(|| "$SHELL".to_string()),
            ),
            ("theme", self.theme.name.clone()),
            ("zoom", format!("{:.0}%", self.zoom * 100.0)),
            (
                "font",
                format!("{} {:.0}px", self.font_family_label(), self.font_size),
            ),
            ("tabs", self.tabs.len().to_string()),
            ("panes", self.panes.len().to_string()),
            ("broadcast", self.broadcast.to_string()),
            (
                "term",
                std::env::var("TERM").unwrap_or_else(|_| "unset".into()),
            ),
        ];
        extra.sort_by(|a, b| a.0.cmp(b.0));
        build_diagnostics(&self.backend_diag, &extra)
    }

    fn on_dropped_file(&mut self, path: &std::path::Path) {
        if self.splash {
            self.splash_drop(path);
            return;
        }
        let text = files::shell_quote(&path.to_string_lossy());
        let Some(id) = self.active_pane_id() else {
            return;
        };
        if let Some(pane) = self.panes.get_mut(&id) {
            if pane.exited.is_none() {
                pane.session.write(text.as_bytes());
                pane.scroll_offset = 0;
                self.needs_redraw = true;
            }
        }
    }

    fn sidebar_rows(&self) -> Vec<SidebarRow> {
        let mut rows = Vec::new();
        for (ti, tab) in self.tabs.iter().enumerate() {
            for pane_id in tab.layout.panes() {
                let Some(p) = self.panes.get(&pane_id) else {
                    continue;
                };
                let title = match &tab.name {
                    Some(name) => name.clone(),
                    None => {
                        if p.title.is_empty() {
                            "shell".to_string()
                        } else {
                            p.title.clone()
                        }
                    }
                };
                let (worktree_badge, worktree_dirty) =
                    if let Some(status) = self.worktree_status.get(&pane_id) {
                        (Some(status.badge_label()), status.dirty)
                    } else if let Some(wt) = &p.worktree {
                        let name = wt
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("worktree");
                        let mut label = format!("⎇ {name}");
                        if p.worktree_kept {
                            label.push_str(" · kept");
                        }
                        (Some(label), false)
                    } else {
                        (None, false)
                    };
                rows.push(SidebarRow {
                    tab: ti,
                    pane: pane_id,
                    title,
                    detail: format!("tab {}", ti + 1),
                    active: ti == self.active_tab && pane_id == tab.active,
                    activity: p.has_activity,
                    exited: p.exited.is_some(),
                    state: p.awareness.peek(Instant::now()),
                    worktree_badge,
                    worktree_dirty,
                });
            }
        }
        rows
    }

    fn click_sidebar(&mut self, x: f32, y: f32, sb: Box2) {
        let sources = self.sidebar_sources();
        let lay = ui::sidebar_layout(sb, self.scale, sources.len());
        if lay.agents.contains(x, y) {
            let row_h = ui::SIDEBAR_AGENT_ROW_H * self.scale;
            if let Some(idx) =
                ui::list_row_at(lay.agents.y, lay.agents.h, y, self.agent_scroll, row_h)
            {
                if let Some(row) = sources.get(idx) {
                    self.agent_press = Some((row.source, (x, y)));
                    self.needs_redraw = true;
                }
            }
            return;
        }
        if lay.sessions.contains(x, y) {
            let rows = self.sidebar_rows();
            let row_h = ui::SIDEBAR_ROW_H * self.scale;
            let Some(idx) = ui::list_row_at(
                lay.sessions.y,
                lay.sessions.h,
                y,
                self.sidebar_scroll,
                row_h,
            ) else {
                return;
            };
            let Some(row) = rows.get(idx) else { return };
            let row_y = lay.sessions.y + (idx - self.sidebar_scroll) as f32 * row_h;
            let badge_click = row.worktree_badge.is_some() && (y - row_y) > row_h * 0.45;
            if let Some(tab) = self.tabs.get_mut(row.tab) {
                if tab.active != row.pane {
                    tab.clear_maximize();
                }
                tab.active = row.pane;
            }
            self.active_tab = row.tab;
            if let Some(p) = self.panes.get_mut(&row.pane) {
                p.has_activity = false;
            }
            self.focus_changed();
            if badge_click {
                self.open_worktree_panel(row.pane);
            }
        }
    }

    fn launch_sidebar_source(&mut self, source: SidebarSource) {
        match source {
            SidebarSource::Agent(index) => self.launch_agent(index, None),
            SidebarSource::Shell => self.new_shell_tab(),
        }
    }

    /// Drop a dragged sidebar source onto a pane edge (or centre) to split
    /// that pane and launch the agent there.
    fn drop_agent_drag(&mut self, drag: AgentDrag, x: f32, y: f32) {
        let Some(target) = self.agent_drop_target(x, y) else {
            self.toast = Some((
                "Drop on a pane to launch in the workspace".to_string(),
                Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        };
        let base_cwd = self
            .pane_cwd(target.pane)
            .filter(|d| d.is_dir())
            .or_else(|| {
                self.active_pane_id()
                    .and_then(|p| self.pane_cwd(p))
                    .filter(|d| d.is_dir())
            })
            .unwrap_or_else(|| self.launch_dir.clone());
        let (cols, rows) = self.grid_for_rect(target.preview);
        let spawned = match drag.source {
            SidebarSource::Agent(index) => match self.agents.get(index).cloned() {
                Some(agent) => self.spawn_agent_pane(&agent, cols, rows, &base_cwd),
                None => Err("agent is no longer available".to_string()),
            },
            SidebarSource::Shell => self.spawn_pane(cols, rows, Some(base_cwd)),
        };
        match spawned {
            Ok(id) => {
                let mut inserted = false;
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if tab
                        .layout
                        .split_side(target.pane, id, target.axis, target.before)
                    {
                        tab.clear_maximize();
                        if self.auto_balance_panes {
                            tab.layout.balance();
                        }
                        tab.active = id;
                        inserted = true;
                    }
                }
                if inserted {
                    self.focus_changed();
                    self.save_workspace();
                } else {
                    if let Some(p) = self.panes.remove(&id) {
                        self.dispose_pane(p);
                    }
                    self.toast = Some(("Could not place the new pane".to_string(), Instant::now()));
                }
            }
            Err(e) => {
                self.toast = Some((
                    format!("Could not start {}: {e}", self.source_label(drag.source)),
                    Instant::now(),
                ));
            }
        }
        self.needs_redraw = true;
    }

    /// Finish a tab drag: if released over the terminal content, merge the
    /// dragged tab's layout into the active tab as a split (horizontal for
    /// left/right halves, vertical for top/bottom halves).
    fn drop_tab_drag(&mut self, drag: TabDrag, x: f32, y: f32) {
        let area = self.content_rect();
        let inside = x >= area.x && x <= area.x + area.w && y >= area.y && y <= area.y + area.h;
        if !inside
            || drag.from >= self.tabs.len()
            || drag.target >= self.tabs.len()
            || drag.from == drag.target
            || self.tabs.len() <= 1
        {
            self.needs_redraw = true;
            return;
        }
        // Axis: which half of the content rectangle is closer to the pointer?
        let dx = ((x - (area.x + area.w / 2.0)) / (area.w / 2.0).max(1.0)).abs();
        let dy = ((y - (area.y + area.h / 2.0)) / (area.h / 2.0).max(1.0)).abs();
        let axis = if dx >= dy {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };

        let moved_tab = self.tabs.remove(drag.from);
        let target_tab = if drag.from < drag.target {
            drag.target - 1
        } else {
            drag.target
        };
        let merged = match self.tabs.get_mut(target_tab) {
            Some(tab) => {
                let active = tab.active;
                let merged = tab
                    .layout
                    .merge_split(active, moved_tab.layout.clone(), axis, 0.5);
                if merged {
                    tab.clear_maximize();
                    if self.auto_balance_panes {
                        tab.layout.balance();
                    }
                }
                merged
            }
            None => false,
        };
        if !merged {
            // Should not happen; put the tab back so nothing is lost.
            self.tabs.insert(drag.from, moved_tab);
            self.needs_redraw = true;
            return;
        }
        self.active_tab = target_tab;
        self.focus_changed();
        self.save_workspace();
        self.toast = Some(("Tab merged as a split".to_string(), Instant::now()));
        self.needs_redraw = true;
    }

    fn update_hover_block(&mut self) {
        let hover = if self.drag.is_none()
            && self.agent_drag.is_none()
            && !self.left_down
            && self.palette.is_none()
            && !self.help_open
            && !self.settings_open
            && self.dirpicker.is_none()
        {
            let (x, y) = self.pointer;
            self.pane_at(x, y).and_then(|pane| {
                let hit = self.cell_at(pane, x, y)?;
                let p = self.panes.get(&pane)?;
                let block = blocks::block_at(&p.block_marks, &p.term, hit.abs_line)?;
                Some((pane, block.command_line, block.end_line))
            })
        } else {
            None
        };
        if hover != self.hover_block {
            self.hover_block = hover;
            self.needs_redraw = true;
        }
    }

    fn focus_changed(&mut self) {
        self.hover_block = None;
        self.tab_drag = None;
        self.tab_press = None;
        self.agent_press = None;
        self.agent_drag = None;
        self.search = None;
        self.drag = None;
        self.needs_redraw = true;
    }

    fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() && index != self.active_tab {
            self.active_tab = index;
            if let Some(tab) = self.tabs.get(index) {
                for id in tab.layout.panes() {
                    if let Some(p) = self.panes.get_mut(&id) {
                        p.has_activity = false;
                    }
                }
            }
            self.focus_changed();
        }
    }

    fn cycle_tab(&mut self, delta: i32) {
        if self.tabs.is_empty() {
            return;
        }
        let len = self.tabs.len() as i32;
        let next = (self.active_tab as i32 + delta).rem_euclid(len) as usize;
        self.select_tab(next);
    }

    // ---- clipboard ----

    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(c) => self.clipboard = Some(c),
                Err(e) => log::warn!("clipboard unavailable: {e}"),
            }
        }
        self.clipboard.as_mut()
    }

    fn copy_selection(&mut self) {
        let Some(id) = self.active_pane_id() else {
            return;
        };
        self.copy_pane_selection(id);
    }

    fn copy_pane_selection(&mut self, pane: PaneId) {
        let text = match self.panes.get(&pane) {
            Some(p) => match p.selection {
                Some(sel) => sel.text(&p.term),
                None => return,
            },
            None => return,
        };
        if text.is_empty() {
            return;
        }
        if let Some(cb) = self.clipboard() {
            if let Err(e) = cb.set_text(text) {
                log::warn!("clipboard copy failed: {e}");
            }
        }
    }

    fn paste_clipboard(&mut self) {
        let text = match self.clipboard() {
            Some(cb) => match cb.get_text() {
                Ok(text) => text,
                Err(e) => {
                    log::warn!("clipboard paste failed: {e}");
                    return;
                }
            },
            None => return,
        };
        let mut wrote = false;
        for id in self.input_targets() {
            if let Some(pane) = self.panes.get_mut(&id) {
                if pane.exited.is_some() {
                    continue;
                }
                let bytes = encode_paste(&text, pane.term.modes().bracketed_paste);
                pane.session.write(&bytes);
                pane.scroll_offset = 0;
                wrote = true;
            }
        }
        if wrote {
            self.needs_redraw = true;
        }
    }

    /// Panes that receive keyboard input: the active one, or every live pane
    /// when broadcast is on.
    fn input_targets(&self) -> Vec<PaneId> {
        if !self.broadcast {
            return self.active_pane_id().into_iter().collect();
        }
        let mut ids: Vec<PaneId> = self.tabs.iter().flat_map(|t| t.layout.panes()).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    // ---- file explorer ----

    fn refresh_files(&mut self) {
        let Some(dir) = self.files_dir.clone() else {
            self.files_entries.clear();
            return;
        };
        match files::list_dir(&dir) {
            Ok(entries) => {
                self.files_entries = entries;
                self.files_error = None;
                self.files_selected = self
                    .files_selected
                    .min(self.files_entries.len().saturating_sub(1));
            }
            Err(e) => {
                self.files_entries.clear();
                self.files_error = Some(e.to_string());
            }
        }
    }

    /// Kill a pane's PTY and clean up any throwaway worktree it owns. Kept
    /// worktrees stay on disk; dirty worktrees are only force-removed here
    /// when callers already resolved the interactive cleanup prompt.
    fn dispose_pane(&mut self, mut p: PaneState) {
        terminate_pane(&mut p);
        let kept = p.worktree_kept;
        if let (Some(wt), Some(repo)) = (p.worktree.take(), p.worktree_repo.take()) {
            let outcome = worktree::remove_worktree_outcome(&repo, &wt, kept);
            if outcome.kept {
                log::info!("kept worktree {}", wt.display());
                self.toast = Some((format!("Kept worktree {}", outcome.name), Instant::now()));
            } else if outcome.discarded_changes {
                log::info!(
                    "removed worktree {} (discarded uncommitted changes)",
                    wt.display()
                );
                self.toast = Some((
                    format!(
                        "Removed worktree {} (discarded uncommitted changes)",
                        outcome.name
                    ),
                    Instant::now(),
                ));
            } else if outcome.removed {
                log::info!("removed worktree {}", wt.display());
            } else {
                log::warn!(
                    "could not remove worktree {}: {}",
                    wt.display(),
                    outcome.reason
                );
            }
        }
    }

    // ---- worktree status / review / land ----

    /// Kick off background worktree status refreshes for panes that own one.
    fn tick_worktree(&mut self, force: bool) {
        let now = Instant::now();
        if !force && now.duration_since(self.last_worktree_tick) < Duration::from_millis(2000) {
            return;
        }
        self.last_worktree_tick = now;
        let targets: Vec<(PaneId, PathBuf, PathBuf, bool)> = self
            .panes
            .iter()
            .filter_map(|(id, p)| {
                if self.worktree_pending.contains(id) {
                    return None;
                }
                Some((
                    *id,
                    p.worktree.clone()?,
                    p.worktree_repo.clone().unwrap_or_default(),
                    p.worktree_kept,
                ))
            })
            .collect();
        for (pane, wt, repo, kept) in targets {
            self.worktree_pending.insert(pane);
            let proxy = self.proxy.clone();
            let _ = std::thread::Builder::new()
                .name("worktree-status".into())
                .spawn(move || {
                    let mut status = worktree::inspect_worktree(&repo, &wt);
                    status.kept = kept;
                    proxy.send(UserEvent::Worktree { pane, status });
                });
        }
    }

    fn refresh_worktree_status(&mut self, pane: PaneId) -> Option<worktree::WorktreeStatus> {
        let p = self.panes.get(&pane)?;
        let status = match (&p.worktree, &p.worktree_repo) {
            (Some(wt), Some(repo)) => {
                let mut s = worktree::inspect_worktree(repo, wt);
                s.kept = p.worktree_kept;
                s
            }
            _ => return None,
        };
        self.worktree_status.insert(pane, status.clone());
        Some(status)
    }

    fn open_worktree_panel(&mut self, pane: PaneId) {
        if self
            .panes
            .get(&pane)
            .and_then(|p| p.worktree.as_ref())
            .is_none()
        {
            self.toast = Some(("This pane has no worktree".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        }
        self.worktree_panel_pane = Some(pane);
        self.worktree_panel_open = true;
        self.worktree_scroll = 0;
        self.git_panel_open = false;
        self.todo_open = false;
        self.settings_open = false;
        self.menu = None;
        self.refresh_worktree_status(pane);
        self.needs_redraw = true;
    }

    fn worktree_keep(&mut self, pane: PaneId) {
        let Some(p) = self.panes.get_mut(&pane) else {
            return;
        };
        let Some(wt) = p.worktree.clone() else { return };
        p.worktree_kept = true;
        if let Some(s) = self.worktree_status.get_mut(&pane) {
            s.kept = true;
        }
        let name = wt
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("worktree");
        self.toast = Some((format!("Kept worktree {name}"), Instant::now()));
        self.needs_redraw = true;
    }

    fn worktree_commit(&mut self, pane: PaneId, message: &str) {
        let Some((wt, repo)) = self
            .panes
            .get(&pane)
            .and_then(|p| p.worktree.clone().zip(p.worktree_repo.clone()))
        else {
            self.toast = Some(("This pane has no worktree".to_string(), Instant::now()));
            return;
        };
        match worktree::commit_worktree(&repo, &wt, message) {
            Ok(line) => {
                self.toast = Some((format!("Worktree: {line}"), Instant::now()));
                self.refresh_worktree_status(pane);
            }
            Err(e) => self.toast = Some((format!("Worktree commit failed: {e}"), Instant::now())),
        }
        self.needs_redraw = true;
    }

    fn worktree_land(&mut self, pane: PaneId, message: Option<&str>) {
        let Some((wt, repo)) = self
            .panes
            .get(&pane)
            .and_then(|p| p.worktree.clone().zip(p.worktree_repo.clone()))
        else {
            self.toast = Some(("This pane has no worktree".to_string(), Instant::now()));
            return;
        };
        match worktree::land_worktree(&repo, &wt, message) {
            Ok(result) => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    if result.removed {
                        p.worktree = None;
                        p.worktree_repo = None;
                        p.worktree_kept = false;
                    }
                }
                if result.removed {
                    self.worktree_status.remove(&pane);
                } else {
                    self.refresh_worktree_status(pane);
                }
                if self.worktree_panel_pane == Some(pane) {
                    self.worktree_panel_open = false;
                    self.worktree_panel_pane = None;
                }
                self.toast = Some((result.summary, Instant::now()));
            }
            Err(e) => self.toast = Some((e, Instant::now())),
        }
        self.needs_redraw = true;
    }

    fn worktree_remove(&mut self, pane: PaneId) {
        let Some((wt, repo)) = self
            .panes
            .get(&pane)
            .and_then(|p| p.worktree.clone().zip(p.worktree_repo.clone()))
        else {
            return;
        };
        let outcome = worktree::remove_worktree_outcome(&repo, &wt, false);
        if let Some(p) = self.panes.get_mut(&pane) {
            p.worktree = None;
            p.worktree_repo = None;
            p.worktree_kept = false;
        }
        self.worktree_status.remove(&pane);
        if self.worktree_panel_pane == Some(pane) {
            self.worktree_panel_open = false;
            self.worktree_panel_pane = None;
        }
        let msg = if outcome.discarded_changes {
            format!(
                "Removed worktree {} (discarded uncommitted changes)",
                outcome.name
            )
        } else if outcome.removed {
            format!("Removed worktree {}", outcome.name)
        } else {
            format!(
                "Could not remove worktree {}: {}",
                outcome.name, outcome.reason
            )
        };
        self.toast = Some((msg, Instant::now()));
        self.needs_redraw = true;
    }

    fn activate_worktree_panel_button(&mut self, pane: PaneId, index: usize) {
        let wt = self.panes.get(&pane).and_then(|p| p.worktree.clone());
        let Some(wt) = wt else { return };
        let name = wt
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("worktree")
            .to_string();
        let status = self.refresh_worktree_status(pane);
        match index {
            0 => {
                self.open_form(
                    "Commit worktree changes",
                    vec![FormField::text(
                        "Message",
                        &format!("Worktree changes from {name}"),
                    )],
                    FormAction::WorktreeCommit(pane),
                );
            }
            1 => self.worktree_keep(pane),
            2 => {
                self.open_form(
                    "Land worktree into main checkout",
                    vec![FormField::text(
                        "Commit message (if dirty)",
                        &format!("Land changes from {name}"),
                    )],
                    FormAction::WorktreeLand(pane),
                );
            }
            3 => {
                let dirty = status.map(|s| s.dirty).unwrap_or(false);
                if dirty {
                    self.open_form(
                        "Remove worktree",
                        vec![FormField::text("Type yes to confirm", "")],
                        FormAction::WorktreeRemoveConfirm(pane),
                    );
                } else {
                    self.worktree_remove(pane);
                }
            }
            _ => {}
        }
        self.needs_redraw = true;
    }

    fn worktree_prompt_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        let Some(prompt) = self.worktree_prompt.as_mut() else {
            return false;
        };
        let _ = mods;
        match key {
            WKey::Named(NamedKey::Escape) => {
                self.worktree_prompt = None;
            }
            WKey::Named(NamedKey::ArrowLeft) | WKey::Named(NamedKey::Tab) => {
                let n = prompt.actions.len().max(1);
                prompt.selected = (prompt.selected + n - 1) % n;
            }
            WKey::Named(NamedKey::ArrowRight) => {
                let n = prompt.actions.len().max(1);
                prompt.selected = (prompt.selected + 1) % n;
            }
            WKey::Named(NamedKey::Enter) | WKey::Named(NamedKey::Space) => {
                let action = prompt.actions.get(prompt.selected).copied();
                if let Some(action) = action {
                    self.resolve_worktree_prompt(action);
                }
            }
            _ => {}
        }
        self.needs_redraw = true;
        true
    }

    fn fire_awareness_notification(
        &mut self,
        label: String,
        next: AgentState,
        reason: &str,
        now: Instant,
    ) {
        let (title, body) = notify::notification_text(&label, next, reason);
        notify::dispatch(&self.notifications, &title, &body);
        log::info!("notification: {title} — {body}");
        self.toast = Some((title, now));
        self.needs_redraw = true;
    }

    /// Re-classify every pane at `now`, redraw on changes and notify for
    /// background transitions. Returns true while any pane has a pending
    /// timed transition (so the event loop keeps ticking).
    fn tick_awareness(&mut self, now: Instant) -> bool {
        let active_pane = self.active_pane_id();
        let mut busy = false;
        let mut transitions: Vec<(PaneId, String, AgentState, AgentState, &'static str)> =
            Vec::new();
        for (id, p) in self.panes.iter_mut() {
            let prev = p.awareness.current();
            let next = p.awareness.state(now);
            if p.awareness.is_busy() {
                busy = true;
            }
            if next != prev {
                transitions.push((*id, pane_label(p), prev, next, p.awareness.reason()));
            }
        }
        for (id, label, prev, next, reason) in transitions {
            self.needs_redraw = true;
            let active_focused = self.window_focused && active_pane == Some(id);
            if notify::should_notify(prev, next, active_focused) {
                self.fire_awareness_notification(label, next, reason, now);
            }
        }
        busy
    }

    /// Resolve the working directory for an agent launch, creating a
    /// throwaway worktree when the agent asks for one and the cwd is in a git
    /// repository. Falls back to `base_cwd` with a toast message otherwise.
    fn prepare_agent_worktree(
        &mut self,
        agent: &Agent,
        base_cwd: &std::path::Path,
    ) -> (PathBuf, Option<(PathBuf, PathBuf)>, Option<String>) {
        if !agent.worktree {
            return (base_cwd.to_path_buf(), None, None);
        }
        let Some(found_repo) = gitinfo::find_repo_dir(base_cwd) else {
            return (
                base_cwd.to_path_buf(),
                None,
                Some(format!(
                    "{}: no git repository here; started in {}",
                    agent.label,
                    base_cwd.display()
                )),
            );
        };
        // Launching from inside a worktree must still target/name the main
        // repository, not treat the current worktree as the project root.
        let repo = worktree::resolve_main_repo(&found_repo).unwrap_or(found_repo);
        let base = worktree::resolve_base_dir(&self.worktree_base_dir);
        let timestamp = worktree::now_timestamp();
        let wt = worktree::allocate_worktree_path(&base, &repo, &timestamp);
        match worktree::create_worktree(&repo, &wt) {
            Ok(()) => {
                let name = wt
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("worktree")
                    .to_string();
                (
                    wt.clone(),
                    Some((wt, repo)),
                    Some(format!("Agent started in worktree {name}")),
                )
            }
            Err(e) => {
                log::warn!("worktree for {} failed: {e}", agent.id);
                (
                    base_cwd.to_path_buf(),
                    None,
                    Some(format!(
                        "Could not create worktree for {}: {e}; started in {}",
                        agent.label,
                        base_cwd.display()
                    )),
                )
            }
        }
    }

    fn attach_worktree(&mut self, pane: PaneId, info: Option<(PathBuf, PathBuf)>) {
        if let (Some((wt, repo)), Some(p)) = (info, self.panes.get_mut(&pane)) {
            p.worktree = Some(wt);
            p.worktree_repo = Some(repo);
        }
    }

    fn discard_failed_worktree(&self, info: Option<&(PathBuf, PathBuf)>) {
        if let Some((wt, repo)) = info {
            let _ = worktree::remove_worktree(repo, wt);
        }
    }

    fn default_agent_label(&self) -> String {
        match &self.default_agent {
            None => "Shell".to_string(),
            Some(id) => self
                .agents
                .iter()
                .find(|a| &a.id == id)
                .map(|a| a.label.clone())
                .unwrap_or_else(|| format!("{id} (missing)")),
        }
    }

    fn cycle_default_agent(&mut self, delta: i32) {
        let mut options: Vec<Option<String>> = vec![None];
        options.extend(self.agents.iter().map(|a| Some(a.id.clone())));
        let current = options
            .iter()
            .position(|o| o == &self.default_agent)
            .unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(options.len() as i32) as usize;
        self.default_agent = options.into_iter().nth(next).flatten();
        self.persist_settings();
        self.needs_redraw = true;
    }

    fn editor_command() -> String {
        std::env::var("EDITOR")
            .ok()
            .filter(|e| !e.trim().is_empty())
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    "notepad".to_string()
                } else {
                    "vi".to_string()
                }
            })
    }

    /// Spawn one pane running `agent`, creating its throwaway worktree when
    /// configured. Does not attach the pane to a tab; callers do that.
    fn spawn_agent_pane(
        &mut self,
        agent: &Agent,
        cols: usize,
        rows: usize,
        base_cwd: &std::path::Path,
    ) -> Result<PaneId, String> {
        let (cwd, wt_info, launch_toast) = self.prepare_agent_worktree(agent, base_cwd);
        let editor = Self::editor_command();
        let (program, args) = agents::resolve_program(agent, &editor);
        match self.spawn_pane_with(
            cols,
            rows,
            Some(cwd),
            Some(program),
            args,
            agent.label.clone(),
        ) {
            Ok(id) => {
                self.attach_worktree(id, wt_info);
                if self
                    .panes
                    .get(&id)
                    .and_then(|p| p.worktree.as_ref())
                    .is_some()
                {
                    self.tick_worktree(true);
                }
                if let Some(msg) = launch_toast {
                    self.toast = Some((msg, Instant::now()));
                }
                Ok(id)
            }
            Err(e) => {
                self.discard_failed_worktree(wt_info.as_ref());
                Err(e)
            }
        }
    }

    fn launch_agent(&mut self, index: usize, axis: Option<Axis>) {
        let Some(agent) = self.agents.get(index).cloned() else {
            return;
        };
        let base_cwd = self
            .active_pane_id()
            .and_then(|p| self.pane_cwd(p))
            .filter(|d| d.is_dir())
            .unwrap_or_else(|| self.launch_dir.clone());
        match axis {
            None => {
                let (cols, rows) = self.default_grid();
                match self.spawn_agent_pane(&agent, cols, rows, &base_cwd) {
                    Ok(id) => {
                        self.tabs.push(Tab::new(id));
                        self.active_tab = self.tabs.len() - 1;
                        self.focus_changed();
                        self.save_workspace();
                    }
                    Err(e) => {
                        log::warn!("could not start {}: {e}", agent.id);
                        self.toast = Some((
                            format!("Could not start {}: {e}", agent.label),
                            Instant::now(),
                        ));
                    }
                }
            }
            Some(axis) => {
                let area = self.content_rect();
                let Some(tab) = self.tabs.get_mut(self.active_tab) else {
                    return;
                };
                tab.clear_maximize();
                let Some((_, rect)) = tab
                    .visible_rects(area)
                    .into_iter()
                    .find(|(id, _)| *id == tab.active)
                else {
                    return;
                };
                let new_rect = match axis {
                    Axis::Horizontal => {
                        layout::Rect::new(rect.x + rect.w * 0.5, rect.y, rect.w * 0.5, rect.h)
                    }
                    Axis::Vertical => {
                        layout::Rect::new(rect.x, rect.y + rect.h * 0.5, rect.w, rect.h * 0.5)
                    }
                };
                let (cols, rows) = self.grid_for_rect(new_rect);
                match self.spawn_agent_pane(&agent, cols, rows, &base_cwd) {
                    Ok(id) => {
                        let mut split_ok = false;
                        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                            split_ok = tab.split_active(id, axis, self.auto_balance_panes);
                        }
                        if !split_ok {
                            let removed = self.panes.remove(&id);
                            if let Some(p) = removed {
                                self.dispose_pane(p);
                            }
                        }
                        self.focus_changed();
                        self.save_workspace();
                    }
                    Err(e) => {
                        log::warn!("could not start {}: {e}", agent.id);
                        self.toast = Some((
                            format!("Could not start {}: {e}", agent.label),
                            Instant::now(),
                        ));
                    }
                }
            }
        }
        self.needs_redraw = true;
    }

    fn launch_env(&mut self, index: usize, axis: Option<Axis>) {
        let Some(profile) = self.envs.get(index).cloned() else {
            return;
        };
        let cwd = self
            .active_pane_id()
            .and_then(|p| self.pane_cwd(p))
            .filter(|d| d.is_dir())
            .unwrap_or_else(|| self.launch_dir.clone());
        let title = profile.name.clone();
        match axis {
            None => {
                let (cols, rows) = self.default_grid();
                match self.spawn_pane_ex(
                    cols,
                    rows,
                    Some(cwd),
                    None,
                    Vec::new(),
                    title,
                    Some(&profile),
                ) {
                    Ok(id) => {
                        self.tabs.push(Tab::new(id));
                        self.active_tab = self.tabs.len() - 1;
                        self.focus_changed();
                        self.save_workspace();
                    }
                    Err(e) => {
                        log::warn!("could not start environment {}: {e}", profile.name);
                        self.toast = Some((
                            format!("Could not start environment {}: {e}", profile.name),
                            Instant::now(),
                        ));
                    }
                }
            }
            Some(axis) => {
                let area = self.content_rect();
                let Some(tab) = self.tabs.get_mut(self.active_tab) else {
                    return;
                };
                tab.clear_maximize();
                let Some((_, rect)) = tab
                    .visible_rects(area)
                    .into_iter()
                    .find(|(id, _)| *id == tab.active)
                else {
                    return;
                };
                let new_rect = match axis {
                    Axis::Horizontal => {
                        layout::Rect::new(rect.x + rect.w * 0.5, rect.y, rect.w * 0.5, rect.h)
                    }
                    Axis::Vertical => {
                        layout::Rect::new(rect.x, rect.y + rect.h * 0.5, rect.w, rect.h * 0.5)
                    }
                };
                let (cols, rows) = self.grid_for_rect(new_rect);
                match self.spawn_pane_ex(
                    cols,
                    rows,
                    Some(cwd),
                    None,
                    Vec::new(),
                    title,
                    Some(&profile),
                ) {
                    Ok(id) => {
                        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                            if !tab.split_active(id, axis, self.auto_balance_panes) {
                                if let Some(mut p) = self.panes.remove(&id) {
                                    terminate_pane(&mut p);
                                }
                            }
                        }
                        self.focus_changed();
                        self.save_workspace();
                    }
                    Err(e) => {
                        log::warn!("could not start environment {}: {e}", profile.name);
                        self.toast = Some((
                            format!("Could not start environment {}: {e}", profile.name),
                            Instant::now(),
                        ));
                    }
                }
            }
        }
        self.needs_redraw = true;
    }

    // ---- open directory picker ----

    fn load_dir_picker_entries(picker: &mut DirPickerUi) {
        match files::list_dirs(&picker.dir) {
            Ok(entries) => {
                picker.entries = entries;
                picker.error = None;
                let rows = picker.row_count();
                picker.selected = picker.selected.min(rows.saturating_sub(1));
            }
            Err(e) => {
                picker.entries.clear();
                picker.selected = 0;
                picker.error = Some(format!("Cannot read directory: {e}"));
            }
        }
    }

    fn open_dir_picker(&mut self) {
        let start = self
            .active_pane_id()
            .and_then(|p| self.pane_cwd(p))
            .filter(|d| d.is_dir())
            .unwrap_or_else(|| self.launch_dir.clone());
        let dir = start.canonicalize().unwrap_or(start);
        let mut picker = DirPickerUi {
            input: dir.display().to_string(),
            dir,
            entries: Vec::new(),
            selected: 0,
            scroll: 0,
            error: None,
        };
        Self::load_dir_picker_entries(&mut picker);
        self.dirpicker = Some(picker);
        self.palette = None;
        self.search = None;
        self.menu = None;
        self.help_open = false;
        self.settings_open = false;
        self.files_open = false;
        self.todo_open = false;
        self.git_panel_open = false;
        self.splash = false;
        self.needs_redraw = true;
    }

    fn dir_picker_enter(&mut self, dir: PathBuf) {
        let dir = dir.canonicalize().unwrap_or(dir);
        if !dir.is_dir() {
            if let Some(p) = self.dirpicker.as_mut() {
                p.error = Some(format!("Not a directory: {}", dir.display()));
            }
            self.needs_redraw = true;
            return;
        }
        if let Some(p) = self.dirpicker.as_mut() {
            p.dir = dir;
            p.input = p.dir.display().to_string();
            p.entries.clear();
            p.selected = 0;
            p.scroll = 0;
            p.error = None;
            Self::load_dir_picker_entries(p);
        }
        self.needs_redraw = true;
    }

    fn dir_picker_move(&mut self, delta: i32) {
        if let Some(p) = self.dirpicker.as_mut() {
            let rows = p.row_count();
            p.selected = commands::move_selection(p.selected, rows, delta);
        }
        self.needs_redraw = true;
    }

    /// Re-scope the window to `dir` as its project: save the outgoing
    /// directory's workspace, close its panes, then restore the chosen
    /// directory's saved workspace (or start a fresh shell there).
    fn open_directory(&mut self, dir: PathBuf) {
        self.dirpicker = None;
        let canonical = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if !canonical.is_dir() {
            self.toast = Some((
                format!("Not a directory: {}", dir.display()),
                Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        if canonical == self.launch_dir {
            // Selecting the project already open behaves like the old app:
            // start another session in it instead of pretending to switch.
            self.new_tab();
            self.toast = Some((
                "Opened a new tab in this directory".to_string(),
                Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        self.save_workspace();
        let tabs = std::mem::take(&mut self.tabs);
        self.active_tab = 0;
        for tab in tabs {
            for id in tab.layout.panes() {
                if let Some(p) = self.panes.remove(&id) {
                    self.dispose_pane(p);
                }
            }
        }
        self.git.clear();
        self.git_query = None;
        self.git_pending = false;
        self.worktree_status.clear();
        self.worktree_pending.clear();
        self.worktree_panel_open = false;
        self.worktree_panel_pane = None;
        self.worktree_prompt = None;
        self.git_details = None;
        self.git_details_query = None;
        self.git_details_pending = false;
        self.git_selected_commit = None;
        self.git_message = None;
        self.git_scroll = 0;
        self.search = None;
        self.palette = None;
        self.menu = None;
        self.help_open = false;
        self.settings_open = false;
        self.files_open = false;
        self.todo_open = false;
        self.todo_dir = None;
        self.git_panel_open = false;
        self.splash = false;
        self.launch_dir = canonical.clone();
        self.active_workspace = 0;
        self.stashed_workspaces = vec![None; WORKSPACE_SLOTS];
        if !self.restore_workspace() {
            self.new_tab();
        }
        let shown = files::display_path(&canonical, dirs::home_dir().as_deref());
        log::info!("opened directory: {}", canonical.display());
        self.toast = Some((format!("Opened {shown}"), Instant::now()));
        self.focus_changed();
        self.save_workspace();
        self.needs_redraw = true;
    }

    fn dir_picker_activate(&mut self, index: usize) {
        let Some(p) = self.dirpicker.as_ref() else {
            return;
        };
        if index >= p.row_count() {
            return;
        }
        if index == 0 {
            let dir = p.dir.clone();
            self.open_directory(dir);
            return;
        }
        if index == 1 {
            let parent = files::parent_dir(&p.dir);
            match parent {
                Some(parent) => self.dir_picker_enter(parent),
                None => {
                    if let Some(p) = self.dirpicker.as_mut() {
                        p.error = Some("Already at the filesystem root".to_string());
                    }
                    self.needs_redraw = true;
                }
            }
            return;
        }
        let Some(entry) = p.entries.get(index - 2).cloned() else {
            return;
        };
        self.dir_picker_enter(entry.path);
    }

    fn dir_picker_submit_input(&mut self) {
        let Some(p) = self.dirpicker.as_ref() else {
            return;
        };
        let typed = p.input.trim().to_string();
        if typed.is_empty() {
            if let Some(p) = self.dirpicker.as_mut() {
                p.error = Some("Enter a directory path".to_string());
            }
            self.needs_redraw = true;
            return;
        }
        if typed == p.dir.display().to_string() {
            let selected = p.selected;
            self.dir_picker_activate(selected);
            return;
        }
        match files::resolve_dir_input(&typed, &p.dir, dirs::home_dir().as_deref()) {
            Some(path) => {
                if path == p.dir {
                    if let Some(p) = self.dirpicker.as_mut() {
                        p.input = p.dir.display().to_string();
                        p.error = None;
                    }
                    self.needs_redraw = true;
                } else {
                    self.dir_picker_enter(path);
                }
            }
            None => {
                if let Some(p) = self.dirpicker.as_mut() {
                    p.error = Some(format!("Not a directory: {typed}"));
                }
                self.needs_redraw = true;
            }
        }
    }

    fn dir_picker_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if self.dirpicker.is_none() {
            return false;
        }
        if let Some(cmd) = self.shortcut(key, mods) {
            // The shortcut chord wins over the modal. Ctrl+Shift+O closes the
            // picker when it is already open (and opens it otherwise).
            if cmd == Command::OpenDirectory {
                self.dirpicker = None;
                self.needs_redraw = true;
                return true;
            }
            self.dirpicker = None;
            self.needs_redraw = true;
            return false;
        }
        let ctrl_or_alt = mods.control_key() || mods.alt_key() || mods.super_key();
        if mods.control_key() && !mods.alt_key() && !mods.shift_key() && !mods.super_key() {
            if let WKey::Character(s) = key {
                if s.eq_ignore_ascii_case("u") {
                    if let Some(p) = self.dirpicker.as_mut() {
                        p.input.clear();
                        p.error = None;
                    }
                    self.needs_redraw = true;
                    return true;
                }
            }
        }
        match key {
            WKey::Named(NamedKey::Escape) if !ctrl_or_alt => {
                self.dirpicker = None;
            }
            WKey::Named(NamedKey::ArrowUp) => self.dir_picker_move(-1),
            WKey::Named(NamedKey::ArrowDown) => self.dir_picker_move(1),
            WKey::Named(NamedKey::PageUp) => self.dir_picker_move(-10),
            WKey::Named(NamedKey::PageDown) => self.dir_picker_move(10),
            WKey::Named(NamedKey::Enter) if !ctrl_or_alt => self.dir_picker_submit_input(),
            WKey::Named(NamedKey::Backspace) if !ctrl_or_alt => {
                if let Some(p) = self.dirpicker.as_mut() {
                    p.input.pop();
                    p.error = None;
                }
            }
            WKey::Named(NamedKey::Space) if !ctrl_or_alt => {
                if let Some(p) = self.dirpicker.as_mut() {
                    p.input.push(' ');
                    p.error = None;
                }
            }
            WKey::Character(s) if !ctrl_or_alt => {
                if let Some(p) = self.dirpicker.as_mut() {
                    p.input.push_str(s);
                    p.error = None;
                }
            }
            _ => {}
        }
        self.needs_redraw = true;
        true
    }

    fn open_files(&mut self) {
        let dir = self
            .active_pane_id()
            .and_then(|p| self.pane_cwd(p))
            .filter(|d| d.is_dir())
            .or_else(|| Some(self.launch_dir.clone()));
        self.files_dir = dir;
        self.files_selected = 0;
        self.files_scroll = 0;
        self.refresh_files();
        self.needs_redraw = true;
    }

    fn files_enter(&mut self, dir: PathBuf, select: Option<String>) {
        self.files_dir = Some(dir);
        self.files_selected = 0;
        self.files_scroll = 0;
        self.refresh_files();
        if let Some(name) = select {
            self.files_selected = self
                .files_entries
                .iter()
                .position(|e| e.name == name)
                .unwrap_or(0);
        }
        self.needs_redraw = true;
    }

    fn files_insert_path(&mut self, path: &std::path::Path) {
        let text = files::shell_quote(&path.to_string_lossy());
        let Some(id) = self.active_pane_id() else {
            return;
        };
        if let Some(pane) = self.panes.get_mut(&id) {
            if pane.exited.is_none() {
                pane.session.write(text.as_bytes());
                pane.scroll_offset = 0;
                self.needs_redraw = true;
            }
        }
    }

    fn files_activate(&mut self, index: usize) {
        let Some(entry) = self.files_entries.get(index).cloned() else {
            return;
        };
        if entry.is_dir {
            self.files_enter(entry.path, None);
        } else {
            self.files_insert_path(&entry.path);
            self.files_open = false;
            self.needs_redraw = true;
        }
    }

    fn files_move(&mut self, delta: i32) {
        let len = self.files_entries.len();
        if len == 0 {
            return;
        }
        self.files_selected = commands::move_selection(self.files_selected, len, delta);
        self.needs_redraw = true;
    }

    fn files_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if !self.files_open {
            return false;
        }
        if self.shortcut(key, mods).is_some() {
            return false;
        }
        match key {
            WKey::Named(NamedKey::Escape) => {
                self.files_open = false;
            }
            WKey::Named(NamedKey::ArrowUp) | WKey::Named(NamedKey::ArrowLeft) => {
                self.files_move(-1)
            }
            WKey::Named(NamedKey::ArrowDown) | WKey::Named(NamedKey::ArrowRight) => {
                self.files_move(1)
            }
            WKey::Named(NamedKey::Enter) => self.files_activate(self.files_selected),
            WKey::Named(NamedKey::Backspace) => {
                let current = self
                    .files_entries
                    .get(self.files_selected)
                    .map(|e| e.name.clone());
                if let Some(parent) = self.files_dir.as_deref().and_then(files::parent_dir) {
                    let select = self
                        .files_dir
                        .as_ref()
                        .and_then(|d| d.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .or(current);
                    self.files_enter(parent, select);
                }
            }
            _ => {}
        }
        self.needs_redraw = true;
        true
    }

    /// Continue a selection drag that left the pane vertically, scrolling the
    /// viewport one line per tick and extending the selection to the edge.
    fn autoscroll_selection(&mut self) {
        let Some(Drag::Selection(pane)) = self.drag.clone() else {
            return;
        };
        let dragging = self
            .panes
            .get(&pane)
            .map(|p| p.select_dragging)
            .unwrap_or(false);
        if !dragging {
            return;
        }
        let Some(rect) = self.pane_rects.get(&pane).copied() else {
            return;
        };
        let (px, py) = self.pointer;
        let above = py < rect.y;
        let below = py > rect.y + rect.h;
        if !above && !below {
            return;
        }
        let now = Instant::now();
        if now.duration_since(self.last_autoscroll) < Duration::from_millis(45) {
            return;
        }
        self.last_autoscroll = now;
        let m = self.metrics();
        let cols = ((rect.w / m.width).floor() as usize).max(1);
        let col = (((px - rect.x) / m.width).floor() as isize).clamp(0, cols as isize - 1) as usize;
        let Some(p) = self.panes.get_mut(&pane) else {
            return;
        };
        let sb = p.term.scrollback_len();
        let old = p.scroll_offset.min(sb);
        let new_off = if above {
            (old + 1).min(sb)
        } else {
            old.saturating_sub(1)
        };
        if new_off == old {
            return;
        }
        p.scroll_offset = new_off;
        let rows = ((rect.h / m.height).floor() as usize)
            .max(1)
            .min(p.term.rows());
        let row = if above { 0 } else { rows - 1 };
        let abs_line = sb - new_off + row;
        if let Some(sel) = p.selection.as_mut() {
            sel.extend_to(abs_line, col.min(p.term.cols().saturating_sub(1)));
        }
        self.needs_redraw = true;
    }

    // ---- search ----

    fn open_search(&mut self) {
        let Some(pane) = self.active_pane_id() else {
            return;
        };
        self.palette = None;
        self.help_open = false;
        match &mut self.search {
            Some(ui) if ui.pane == pane => {
                self.search = None;
            }
            _ => {
                self.search = Some(SearchUi {
                    query: String::new(),
                    case_sensitive: false,
                    regex: false,
                    whole_word: false,
                    result: None,
                    error: None,
                    pane,
                });
            }
        }
        self.needs_redraw = true;
    }

    fn update_search(&mut self) {
        let Some(ui) = self.search.as_mut() else {
            return;
        };
        let pane_id = ui.pane;
        let Some(pane) = self.panes.get(&pane_id) else {
            ui.result = None;
            return;
        };
        if ui.query.is_empty() {
            ui.result = Some(
                Search::new("", ui.case_sensitive, ui.regex, ui.whole_word)
                    .map(|mut s| {
                        s.clear();
                        s
                    })
                    .unwrap_or_else(|_| {
                        Search::new("", false, false, false).expect("empty search")
                    }),
            );
            ui.error = None;
            return;
        }
        match Search::new(&ui.query, ui.case_sensitive, ui.regex, ui.whole_word) {
            Ok(mut search) => {
                let sb = pane.term.scrollback_len();
                let preferred = sb.saturating_sub(pane.scroll_offset) + pane.term.cursor().row;
                search.run(&pane.term, preferred);
                ui.result = Some(search);
                ui.error = None;
            }
            Err(e) => {
                ui.result = None;
                ui.error = Some(e.to_string());
            }
        }
        // Bring the current match to the top of the viewport (or back to the
        // live grid when the match is there).
        let jump = ui
            .result
            .as_ref()
            .and_then(|s| s.current())
            .map(|m| (m.line, pane.term.scrollback_len()));
        if let Some((line, sb)) = jump {
            let offset = ui::reveal_line_offset(line, sb);
            if let Some(pane) = self.panes.get_mut(&pane_id) {
                pane.scroll_offset = offset;
            }
        }
    }

    fn search_navigate(&mut self, forward: bool) {
        let Some(ui) = self.search.as_mut() else {
            return;
        };
        let Some(result) = ui.result.as_mut() else {
            return;
        };
        let line = if forward {
            result.next().map(|m| m.line)
        } else {
            result.prev().map(|m| m.line)
        };
        let pane_id = ui.pane;
        if let (Some(line), Some(pane)) = (line, self.panes.get_mut(&pane_id)) {
            let sb = pane.term.scrollback_len();
            pane.scroll_offset = ui::reveal_line_offset(line, sb);
        }
    }

    fn search_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if self.search.is_none() {
            return false;
        }
        if self.shortcut(key, mods).is_some() {
            return false;
        }
        // Alt+R toggles regex, Alt+C toggles case sensitivity, Alt+W whole word.
        if mods.alt_key() && !mods.control_key() {
            if let WKey::Character(ch) = key {
                match ch.chars().next().map(|c| c.to_ascii_lowercase()) {
                    Some('r') => {
                        if let Some(ui) = self.search.as_mut() {
                            ui.regex = !ui.regex;
                        }
                        self.update_search();
                        return true;
                    }
                    Some('c') => {
                        if let Some(ui) = self.search.as_mut() {
                            ui.case_sensitive = !ui.case_sensitive;
                        }
                        self.update_search();
                        return true;
                    }
                    Some('w') => {
                        if let Some(ui) = self.search.as_mut() {
                            ui.whole_word = !ui.whole_word;
                        }
                        self.update_search();
                        return true;
                    }
                    _ => {}
                }
            }
        }
        let ctrl_or_alt = mods.control_key() || mods.alt_key() || mods.super_key();
        match key {
            WKey::Named(NamedKey::Escape) => {
                self.search = None;
            }
            WKey::Named(NamedKey::Enter) => self.search_navigate(!mods.shift_key()),
            WKey::Named(NamedKey::Backspace) => {
                if let Some(ui) = self.search.as_mut() {
                    ui.query.pop();
                }
                self.update_search();
            }
            WKey::Character(s) if !ctrl_or_alt => {
                if let Some(ui) = self.search.as_mut() {
                    ui.query.push_str(s);
                }
                self.update_search();
            }
            WKey::Named(NamedKey::Space) if !ctrl_or_alt => {
                if let Some(ui) = self.search.as_mut() {
                    ui.query.push(' ');
                }
                self.update_search();
            }
            WKey::Named(NamedKey::Tab) if mods.control_key() => return false,
            _ => {}
        }
        true
    }

    // ---- palette ----

    fn open_palette(&mut self) {
        if self.palette.is_some() {
            self.palette = None;
        } else {
            self.search = None;
            self.help_open = false;
            self.settings_open = false;
            self.menu = None;
            let items = palette_entries_keybound(
                "",
                &self.snippets,
                &self.agents,
                &self.envs,
                &self.plugin_commands,
                &self.keybindings,
            );
            self.palette = Some(PaletteUi {
                query: String::new(),
                selected: 0,
                scroll: 0,
                items,
            });
        }
        self.needs_redraw = true;
    }

    fn refilter_palette(&mut self) {
        let query = match self.palette.as_ref() {
            Some(p) => p.query.clone(),
            None => return,
        };
        let items = palette_entries_keybound(
            &query,
            &self.snippets,
            &self.agents,
            &self.envs,
            &self.plugin_commands,
            &self.keybindings,
        );
        if let Some(p) = self.palette.as_mut() {
            p.items = items;
            p.selected = 0;
            p.scroll = 0;
        }
    }

    fn insert_snippet(&mut self, index: usize) {
        let Some(snippet) = self.snippets.get(index).cloned() else {
            return;
        };
        let bytes = encode_paste(&snippet.text, false);
        let mut wrote = false;
        for id in self.input_targets() {
            if let Some(pane) = self.panes.get_mut(&id) {
                if pane.exited.is_some() {
                    continue;
                }
                pane.session.write(&bytes);
                pane.scroll_offset = 0;
                wrote = true;
            }
        }
        if wrote {
            self.needs_redraw = true;
        }
    }

    fn active_block(&self) -> Option<CommandBlock> {
        let id = self.active_pane_id()?;
        let p = self.panes.get(&id)?;
        blocks::last_block(&p.block_marks, &p.term)
    }

    /// Default save-form value for the active pane's transcript: a unique
    /// `~/hivefield-<title>-<UTC timestamp>.txt` (falling back to the pane's
    /// cwd when no home directory is known).
    fn transcript_default_input(&self, pane: PaneId) -> String {
        let Some(p) = self.panes.get(&pane) else {
            return String::new();
        };
        let home = dirs::home_dir();
        let dir = home
            .clone()
            .or_else(|| self.pane_cwd(pane))
            .or_else(|| p.cwd.clone())
            .unwrap_or_else(|| self.launch_dir.clone());
        let title = pane_label(p);
        let name = transcript::default_file_name(&title, &transcript::utc_timestamp());
        let path = transcript::unique_path(&dir, &name);
        files::display_path(&path, home.as_deref())
    }

    /// Copy the active pane's plain-text scrollback + visible grid (current
    /// buffer, no escape sequences) to the system clipboard.
    fn copy_transcript(&mut self) {
        let Some(id) = self.active_pane_id() else {
            return;
        };
        let text = self
            .panes
            .get(&id)
            .map(|p| p.term.transcript())
            .unwrap_or_default();
        if text.is_empty() {
            self.toast = Some(("Nothing to export in this pane".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        }
        let lines = text.lines().count();
        if let Some(cb) = self.clipboard() {
            match cb.set_text(text) {
                Ok(()) => {
                    self.toast =
                        Some((format!("Copied transcript ({lines} lines)"), Instant::now()))
                }
                Err(e) => {
                    self.toast = Some((format!("Could not copy transcript: {e}"), Instant::now()))
                }
            }
        } else {
            self.toast = Some(("Clipboard unavailable".to_string(), Instant::now()));
        }
        self.needs_redraw = true;
    }

    /// Open the save-path form for the active pane's transcript.
    fn start_save_transcript(&mut self) {
        let Some(id) = self.active_pane_id() else {
            self.toast = Some(("No active pane to export".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        };
        let has_text = self
            .panes
            .get(&id)
            .map(|p| !p.term.transcript().is_empty())
            .unwrap_or(false);
        if !has_text {
            self.toast = Some(("Nothing to export in this pane".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        }
        let default_path = self.transcript_default_input(id);
        self.palette = None;
        self.search = None;
        self.help_open = false;
        self.settings_open = false;
        self.menu = None;
        self.open_form(
            "Save transcript",
            vec![FormField::text("File path", &default_path)],
            FormAction::SaveTranscript,
        );
    }

    fn copy_last_output(&mut self) {
        let Some(block) = self.active_block() else {
            self.toast = Some(("No completed command block yet".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        };
        if block.output.is_empty() {
            self.toast = Some((
                "Last command produced no output".to_string(),
                Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        if let Some(cb) = self.clipboard() {
            match cb.set_text(block.output) {
                Ok(()) => {
                    self.toast = Some(("Copied last command output".to_string(), Instant::now()))
                }
                Err(e) => {
                    self.toast = Some((format!("Could not copy output: {e}"), Instant::now()))
                }
            }
        } else {
            self.toast = Some(("Clipboard unavailable".to_string(), Instant::now()));
        }
        self.needs_redraw = true;
    }

    fn copy_last_command(&mut self) {
        let Some(block) = self.active_block() else {
            self.toast = Some(("No completed command block yet".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        };
        if block.command.is_empty() {
            self.toast = Some((
                "Last command block has no command text".to_string(),
                Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        if let Some(cb) = self.clipboard() {
            match cb.set_text(block.command) {
                Ok(()) => self.toast = Some(("Copied last command".to_string(), Instant::now())),
                Err(e) => {
                    self.toast = Some((format!("Could not copy command: {e}"), Instant::now()))
                }
            }
        } else {
            self.toast = Some(("Clipboard unavailable".to_string(), Instant::now()));
        }
        self.needs_redraw = true;
    }

    /// Rerun the active pane's last completed command. Always targets only the
    /// active pane (not every pane while broadcast is on) so a broadcast rerun
    /// can't submit the same command in unrelated shells; a multi-line command
    /// is sent as-is with newlines and a final carriage return.
    fn rerun_last_command(&mut self) {
        let Some(block) = self.active_block() else {
            self.toast = Some(("No completed command block yet".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        };
        if block.command.is_empty() {
            self.toast = Some((
                "Last command block has no command text".to_string(),
                Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        let Some(id) = self.active_pane_id() else {
            return;
        };
        let Some(pane) = self.panes.get_mut(&id) else {
            return;
        };
        if pane.exited.is_some() {
            self.toast = Some(("Pane has exited".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        }
        let mut bytes = block.command.clone().into_bytes();
        bytes.push(b'\r');
        pane.session.write(&bytes);
        pane.scroll_offset = 0;
        let label: String = block
            .command
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(40)
            .collect();
        self.toast = Some((format!("Rerun: {label}"), Instant::now()));
        self.needs_redraw = true;
    }

    /// Run a plugin command in the active pane: substitute `{cwd}` and
    /// `{selection}`, write the expanded line to the PTY (trailing `\r`
    /// submits it), and toast the outcome.
    fn run_plugin_command(&mut self, index: usize) {
        let Some(cmd) = self.plugin_commands.get(index).cloned() else {
            return;
        };
        let Some(id) = self.active_pane_id() else {
            self.toast = Some(("Plugin command: no active pane".to_string(), Instant::now()));
            self.needs_redraw = true;
            return;
        };
        let cwd = self.pane_cwd(id);
        let selection = self
            .panes
            .get(&id)
            .and_then(|p| p.selection.map(|sel| sel.text(&p.term)));
        let exited = self
            .panes
            .get(&id)
            .map(|p| p.exited.is_some())
            .unwrap_or(true);
        if exited {
            self.toast = Some((
                format!("Plugin command: pane has exited (cannot run {})", cmd.title),
                Instant::now(),
            ));
            self.needs_redraw = true;
            return;
        }
        let line = nplugins::expand_command(&cmd, cwd.as_deref(), selection.as_deref());
        if let Some(pane) = self.panes.get_mut(&id) {
            pane.session.write(line.as_bytes());
            pane.scroll_offset = 0;
        }
        self.toast = Some((format!("Plugin: {}", cmd.title), Instant::now()));
        self.needs_redraw = true;
    }

    /// Kick off a GitHub release check on a worker thread; the result comes
    /// back as `UserEvent::UpdateCheck` so the UI thread never blocks.
    fn start_update_check(&mut self, manual: bool) {
        if manual {
            if self.update_state.is_busy() {
                return;
            }
            self.update_state = UpdateUiState::Checking;
            self.needs_redraw = true;
        }
        let proxy = self.proxy.clone();
        let current = updater::current_version();
        let spawned = std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let result = updater::check_for_update(updater::REPO, &current, false);
                let _ = proxy.send_event(UserEvent::UpdateCheck { result, manual });
            });
        if let Err(e) = spawned {
            log::warn!("could not spawn update-check thread: {e}");
            if manual {
                self.update_state = UpdateUiState::Failed {
                    message: format!("Could not start update check: {e}"),
                    info: None,
                    staged: None,
                };
                self.needs_redraw = true;
            }
        }
    }

    /// Download, verify, stage and install an available release on a worker
    /// thread, reporting back via `UserEvent::UpdateInstall`.
    fn start_update_download(&mut self, info: updater::UpdateInfo) {
        let Some(config_dir) = self.config_dir.clone().or_else(config::config_dir) else {
            self.update_state = UpdateUiState::Failed {
                message: "Could not resolve the config directory for staging updates.".into(),
                info: Some(info),
                staged: None,
            };
            self.needs_redraw = true;
            return;
        };
        let proxy = self.proxy.clone();
        let worker_info = info.clone();
        let version = info.version.clone();
        self.update_state = UpdateUiState::Downloading(info.clone());
        self.needs_redraw = true;
        let spawned = std::thread::Builder::new()
            .name("update-install".into())
            .spawn(move || {
                let (staged, result) =
                    match updater::download_and_stage(&worker_info, &config_dir, None) {
                        Ok(staged) => {
                            let target = std::env::current_exe().map_err(|e| {
                                format!("could not locate the running executable: {e}")
                            });
                            let outcome = target.and_then(|target| {
                                updater::apply_update(&staged, &target)?;
                                Ok(target)
                            });
                            (Some(staged), outcome)
                        }
                        Err(e) => (None, Err(e)),
                    };
                let _ = proxy.send_event(UserEvent::UpdateInstall {
                    version,
                    staged,
                    result,
                });
            });
        if let Err(e) = spawned {
            log::warn!("could not spawn update-install thread: {e}");
            self.update_state = UpdateUiState::Failed {
                message: format!("Could not start update install: {e}"),
                info: Some(info),
                staged: None,
            };
            self.needs_redraw = true;
        }
    }

    /// Apply an already downloaded and verified staging binary.
    fn start_apply_staged_update(&mut self, info: updater::UpdateInfo, staged: PathBuf) {
        let proxy = self.proxy.clone();
        let version = info.version.clone();
        let worker_staged = staged.clone();
        self.update_state = UpdateUiState::Installing {
            info: info.clone(),
            staged: staged.clone(),
        };
        self.needs_redraw = true;
        let spawned = std::thread::Builder::new()
            .name("update-apply".into())
            .spawn(move || {
                let result = std::env::current_exe()
                    .map_err(|e| format!("could not locate the running executable: {e}"))
                    .and_then(|target| {
                        updater::apply_update(&worker_staged, &target)?;
                        Ok(target)
                    });
                let _ = proxy.send_event(UserEvent::UpdateInstall {
                    version,
                    staged: Some(worker_staged),
                    result,
                });
            });
        if let Err(e) = spawned {
            log::warn!("could not spawn update-apply thread: {e}");
            self.update_state = UpdateUiState::Failed {
                message: format!("Could not start update install: {e}"),
                info: Some(info),
                staged: Some(staged),
            };
            self.needs_redraw = true;
        }
    }

    fn start_update_install_action(&mut self, action: UpdateInstallAction) {
        match action {
            UpdateInstallAction::Download(info) => self.start_update_download(info),
            UpdateInstallAction::Apply { info, staged } => {
                self.start_apply_staged_update(info, staged)
            }
        }
    }

    fn jump_prompt(&mut self, forward: bool) {
        let Some(id) = self.active_pane_id() else {
            return;
        };
        let Some(p) = self.panes.get_mut(&id) else {
            return;
        };
        let sb = p.term.scrollback_len();
        let offset = p.scroll_offset.min(sb);
        let current_top = sb - offset;
        let target = prompt_target(&p.prompt_marks, current_top, forward);
        p.scroll_offset = match target {
            Some(line) if line < sb => sb - line,
            Some(_) => 0,
            None if forward => 0,
            None => sb,
        };
        self.needs_redraw = true;
    }

    fn palette_key(
        &mut self,
        key: &WKey,
        mods: ModifiersState,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        if self.palette.is_none() {
            return false;
        }
        if self.shortcut(key, mods).is_some() {
            return false;
        }
        let ctrl_or_alt = mods.control_key() || mods.alt_key() || mods.super_key();
        match key {
            WKey::Named(NamedKey::Escape) => self.palette = None,
            WKey::Named(NamedKey::Enter) => {
                let entry = self
                    .palette
                    .as_ref()
                    .and_then(|p| p.items.get(p.selected).cloned());
                self.palette = None;
                match entry {
                    Some(PaletteEntry::Command { cmd, .. }) => self.run_command(cmd, event_loop),
                    Some(PaletteEntry::Snippet { index, .. }) => self.insert_snippet(index),
                    Some(PaletteEntry::Agent { index, axis, .. }) => self.launch_agent(index, axis),
                    Some(PaletteEntry::Env { index, axis, .. }) => self.launch_env(index, axis),
                    Some(PaletteEntry::Plugin { index, .. }) => self.run_plugin_command(index),
                    Some(PaletteEntry::RemoveEnv { index, .. }) => self.remove_env(index),
                    None => {}
                }
            }
            WKey::Named(NamedKey::ArrowUp) => {
                if let Some(p) = self.palette.as_mut() {
                    p.selected = commands::move_selection(p.selected, p.items.len(), -1);
                    p.scroll = ui::palette_scroll(p.selected, p.items.len(), 10, p.scroll);
                }
            }
            WKey::Named(NamedKey::ArrowDown) => {
                if let Some(p) = self.palette.as_mut() {
                    p.selected = commands::move_selection(p.selected, p.items.len(), 1);
                    p.scroll = ui::palette_scroll(p.selected, p.items.len(), 10, p.scroll);
                }
            }
            WKey::Named(NamedKey::Backspace) => {
                if let Some(p) = self.palette.as_mut() {
                    p.query.pop();
                }
                self.refilter_palette();
            }
            WKey::Character(s) if !ctrl_or_alt => {
                if let Some(p) = self.palette.as_mut() {
                    p.query.push_str(s);
                }
                self.refilter_palette();
            }
            WKey::Named(NamedKey::Space) if !ctrl_or_alt => {
                if let Some(p) = self.palette.as_mut() {
                    p.query.push(' ');
                }
                self.refilter_palette();
            }
            _ => {}
        }
        self.needs_redraw = true;
        true
    }

    // ---- commands ----

    fn run_command(&mut self, cmd: Command, event_loop: &ActiveEventLoop) {
        match cmd {
            Command::NewTab => {
                self.new_tab();
            }
            Command::OpenDirectory => {
                self.open_dir_picker();
            }
            Command::NewWindow => {
                let cwd = self
                    .active_pane_id()
                    .and_then(|p| self.pane_cwd(p))
                    .unwrap_or_else(|| self.launch_dir.clone());
                match std::env::current_exe() {
                    Ok(exe) => {
                        let mut cmd = ProcessCommand::new(exe);
                        cmd.arg("--cwd").arg(&cwd);
                        if self.options.software {
                            cmd.arg("--software-vulkan");
                        }
                        cmd.stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null());
                        if let Err(e) = cmd.spawn() {
                            self.toast =
                                Some((format!("Could not open a new window: {e}"), Instant::now()));
                            self.needs_redraw = true;
                        }
                    }
                    Err(e) => {
                        self.toast = Some((
                            format!("Could not locate the hivefield binary: {e}"),
                            Instant::now(),
                        ));
                        self.needs_redraw = true;
                    }
                }
            }
            Command::SplitRight => {
                self.help_open = false;
                self.split_active(Axis::Horizontal);
            }
            Command::SplitDown => {
                self.help_open = false;
                self.split_active(Axis::Vertical);
            }
            Command::MaximizePane => {
                self.help_open = false;
                self.toggle_maximize_active();
            }
            Command::BalancePanes => {
                self.help_open = false;
                self.balance_panes();
            }
            Command::ClosePane => self.close_active_pane(),
            Command::RenameTab => self.start_rename(self.active_tab),
            Command::Workspace(n) => self.switch_workspace((n as usize).saturating_sub(1)),
            Command::NextTab => self.cycle_tab(1),
            Command::PrevTab => self.cycle_tab(-1),
            Command::Copy => self.copy_selection(),
            Command::Paste => self.paste_clipboard(),
            Command::Find => self.open_search(),
            Command::Files => {
                self.files_open = !self.files_open;
                if self.files_open {
                    self.settings_open = false;
                    self.menu = None;
                    self.open_files();
                }
            }
            Command::Todo => {
                self.todo_open = !self.todo_open;
                if self.todo_open {
                    self.git_panel_open = false;
                    self.worktree_panel_open = false;
                    self.settings_open = false;
                    self.menu = None;
                    self.open_todo();
                }
            }
            Command::Broadcast => {
                self.broadcast = !self.broadcast;
            }
            Command::Git => {
                self.git_panel_open = !self.git_panel_open;
                if self.git_panel_open {
                    self.todo_open = false;
                    self.worktree_panel_open = false;
                    self.git_query = None;
                    self.git_pending = false;
                    self.git_details_query = None;
                    self.git_details_pending = false;
                    self.tick_git(true);
                    self.tick_git_details(true);
                }
                self.needs_redraw = true;
            }
            Command::Palette => self.open_palette(),
            Command::Settings => {
                self.settings_open = !self.settings_open;
                self.key_capture = None;
                if self.settings_open {
                    self.settings_page = SettingsPage::General;
                    self.settings_scroll = 0;
                    self.sidebar_hover_open = false;
                    self.sidebar_reveal_pending = None;
                    self.palette = None;
                    self.search = None;
                    self.help_open = false;
                    self.git_panel_open = false;
                    self.worktree_panel_open = false;
                    self.menu = None;
                }
            }
            Command::NextTheme => {
                let themes = Theme::all();
                self.theme_index = (self.theme_index + 1) % themes.len();
                self.theme = themes[self.theme_index].clone();
                self.persist_settings();
                self.needs_redraw = true;
            }
            Command::ZoomIn => {
                self.zoom = (self.zoom * 1.1).min(config::MAX_ZOOM);
                self.persist_settings();
                self.needs_redraw = true;
            }
            Command::ZoomOut => {
                self.zoom = (self.zoom / 1.1).max(config::MIN_ZOOM);
                self.persist_settings();
                self.needs_redraw = true;
            }
            Command::ZoomReset => {
                self.zoom = 1.0;
                self.persist_settings();
                self.needs_redraw = true;
            }
            Command::ScrollTop => {
                if let Some(id) = self.active_pane_id() {
                    if let Some(p) = self.panes.get_mut(&id) {
                        p.scroll_offset = p.term.scrollback_len();
                        self.needs_redraw = true;
                    }
                }
            }
            Command::ScrollBottom => {
                if let Some(id) = self.active_pane_id() {
                    if let Some(p) = self.panes.get_mut(&id) {
                        p.scroll_offset = 0;
                        self.needs_redraw = true;
                    }
                }
            }
            Command::PrevPrompt => self.jump_prompt(false),
            Command::NextPrompt => self.jump_prompt(true),
            Command::CopyLastOutput => self.copy_last_output(),
            Command::CopyLastCommand => self.copy_last_command(),
            Command::RerunLastCommand => self.rerun_last_command(),
            Command::CopyTranscript => self.copy_transcript(),
            Command::SaveTranscript => self.start_save_transcript(),
            Command::Sidebar => {
                self.sidebar_open = !self.sidebar_open;
                self.sidebar_hover_open = false;
                self.sidebar_reveal_pending = None;
                self.sidebar_scroll = 0;
                self.agent_scroll = 0;
                self.needs_redraw = true;
            }
            Command::SpecialKeys => {
                self.special_keys_open = !self.special_keys_open;
                self.needs_redraw = true;
            }
            Command::PersistentSessions => {
                let on = !self.persistent;
                self.set_persistent(on);
                let state = if on { "on" } else { "off" };
                self.toast = Some((
                    format!("Persistent tmux sessions {state} (takes effect for new panes)"),
                    Instant::now(),
                ));
            }
            Command::CheckUpdates => {
                self.start_update_check(true);
                self.toast = Some(("Checking for updates…".to_string(), Instant::now()));
            }
            Command::SetNtfyTopic => {
                self.ntfy_prompt = Some((false, self.notifications.ntfy.topic.clone()));
                self.needs_redraw = true;
            }
            Command::SetNtfyServer => {
                self.ntfy_prompt = Some((true, self.notifications.ntfy.server.clone()));
                self.needs_redraw = true;
            }
            Command::ReloadConfig => self.reload_config(),
            Command::GitStageAll => self.git_stage_all(),
            Command::GitCommit => self.git_open_commit_form(true),
            Command::GitDiscard => self.open_form(
                "Git: discard tracked changes",
                vec![FormField::text("Type yes to confirm", "")],
                FormAction::GitDiscardConfirm,
            ),
            Command::AddDockerEnv => self.open_env_form(None, "docker"),
            Command::AddSshEnv => self.open_env_form(None, "ssh"),
            Command::Diagnostics => {
                let blob = self.diagnostics_text();
                if let Some(cb) = self.clipboard() {
                    match cb.set_text(blob) {
                        Ok(()) => {
                            self.toast = Some((
                                "Diagnostics copied to clipboard".to_string(),
                                Instant::now(),
                            ))
                        }
                        Err(e) => {
                            self.toast =
                                Some((format!("Could not copy diagnostics: {e}"), Instant::now()))
                        }
                    }
                } else {
                    self.toast = Some(("Clipboard unavailable".to_string(), Instant::now()));
                }
                self.needs_redraw = true;
            }
            Command::Help => {
                self.help_open = !self.help_open;
                self.needs_redraw = true;
            }
            Command::Quit => {
                self.quit = true;
                event_loop.exit();
            }
        }
        self.needs_redraw = true;
    }

    // ---- PTY events ----

    /// Drain the pane's coalesced PTY buffer and feed it to the terminal.
    /// Called on the per-pane wake-up event; the wake stays unacknowledged
    /// until the rendered frame completes (see [`Self::ack_pty_output`]).
    fn drain_pty_output(&mut self, pane: PaneId) {
        let data = match self.panes.get(&pane) {
            Some(p) => p.session.take_output_limited(PTY_FRAME_BYTES),
            None => return,
        };
        if !data.is_empty() {
            self.on_pty_output(pane, &data);
        }
    }

    fn ack_pty_output(&mut self) {
        for p in self.panes.values() {
            p.session.ack_output();
        }
    }

    fn on_pty_output(&mut self, pane: PaneId, data: &[u8]) {
        let visible_tab = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.layout.contains(pane))
            .unwrap_or(false);
        let Some(p) = self.panes.get_mut(&pane) else {
            return;
        };
        p.term.feed(data);
        let _ = p.awareness.on_output(Instant::now(), data);
        p.had_output = true;
        let had_activity = p.has_activity;
        if !visible_tab {
            p.has_activity = true;
        }
        let mut bell = false;
        let mut title_changed = false;
        let responses = p.term.take_responses();
        if !responses.is_empty() {
            p.session.write(&responses);
        }
        for event in p.term.take_events() {
            match event {
                hivefield_term::TermEvent::Title(t) => {
                    if p.title != t {
                        p.title = t;
                        title_changed = true;
                    }
                }
                hivefield_term::TermEvent::ClipboardStore(text) => {
                    self.osc52_pending = Some(text);
                }
                hivefield_term::TermEvent::Bell => {
                    bell = true;
                }
                hivefield_term::TermEvent::PromptMark {
                    kind,
                    line,
                    col,
                    exit_code,
                } if !p.term.modes().alt_screen => {
                    blocks::record_mark(&mut p.block_marks, kind, line, col, exit_code);
                    if kind == 'A' && p.prompt_marks.last() != Some(&line) {
                        p.prompt_marks.push(line);
                        if p.prompt_marks.len() > 500 {
                            p.prompt_marks.remove(0);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(text) = self.osc52_pending.take() {
            if let Some(cb) = self.clipboard() {
                let _ = cb.set_text(text);
            }
        }
        if bell && !self.window_focused {
            if let Some(w) = &self.window {
                w.request_user_attention(Some(UserAttentionType::Critical));
            }
        }
        if let Some(ui) = self.search.as_mut() {
            if ui.pane == pane && !ui.query.is_empty() {
                let query = ui.query.clone();
                let case_sensitive = ui.case_sensitive;
                let regex = ui.regex;
                let whole_word = ui.whole_word;
                let Some(pane_ref) = self.panes.get(&pane) else {
                    return;
                };
                if let Ok(mut search) = Search::new(&query, case_sensitive, regex, whole_word) {
                    let sb = pane_ref.term.scrollback_len();
                    let preferred =
                        sb.saturating_sub(pane_ref.scroll_offset) + pane_ref.term.cursor().row;
                    search.run(&pane_ref.term, preferred);
                    if let Some(ui) = self.search.as_mut() {
                        ui.result = Some(search);
                    }
                }
            }
        }
        // Background-tab output only needs a redraw when something visible
        // changes (first activity dot or a tab title) — not every frame.
        if visible_tab || title_changed || !had_activity {
            self.needs_redraw = true;
        }
    }

    fn on_pty_exit(&mut self, pane: PaneId, code: Option<i32>) {
        // Flush any final bytes that arrived with the exit notification.
        self.drain_pty_output(pane);
        let active_focused = self.window_focused && self.active_pane_id() == Some(pane);
        let now = Instant::now();
        let mut transition = None;
        let Some(p) = self.panes.get_mut(&pane) else {
            return;
        };
        p.exited = p.session.poll_exit().or(code).or(Some(0));
        let prev = p.awareness.current();
        let next = p.awareness.on_exit(now);
        if notify::should_notify(prev, next, active_focused) {
            transition = Some((pane_label(p), next, p.awareness.reason()));
        }
        self.needs_redraw = true;
        if let Some((label, next, reason)) = transition {
            self.fire_awareness_notification(label, next, reason, now);
        }
    }

    fn handle_key(&mut self, event: KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = self.modifiers;
        let key = event.logical_key.clone();
        if self.splash {
            let plain = !mods.control_key() && !mods.alt_key() && !mods.super_key();
            match &key {
                WKey::Named(NamedKey::Enter) | WKey::Named(NamedKey::Space) if plain => {
                    self.splash_continue();
                    return;
                }
                WKey::Named(NamedKey::Escape) if plain => {
                    self.splash_skip();
                    return;
                }
                _ => {}
            }
            // Let global shortcuts through instead of requiring a throwaway
            // key just to dismiss the welcome screen.
            if self.shortcut(&key, mods).is_none() {
                return;
            }
            self.splash = false;
            self.splash_drag_over = false;
            self.needs_redraw = true;
        }
        if self.dirpicker.is_some() && self.dir_picker_key(&key, mods) {
            return;
        }
        if self.worktree_prompt.is_some() && self.worktree_prompt_key(&key, mods) {
            return;
        }
        if self.form.is_some() && self.form_key(&key, mods) {
            return;
        }
        if self.ntfy_prompt.is_some() && self.ntfy_prompt_key(&key, mods) {
            return;
        }
        if self.rename.is_some() && self.rename_key(&key, mods) {
            return;
        }
        if self.key_capture.is_some()
            && self.settings_open
            && self.settings_page == SettingsPage::Keybindings
            && self.key_capture_key(&key, mods)
        {
            return;
        }
        if let Some(menu) = self.menu.take() {
            let mut reopen = false;
            match key {
                WKey::Named(NamedKey::Escape) => {}
                WKey::Named(NamedKey::ArrowUp) => {
                    let hover = prev_enabled(&menu.items, menu.hover);
                    let mut m = menu;
                    m.hover = hover;
                    reopen = true;
                    self.menu = Some(m);
                }
                WKey::Named(NamedKey::ArrowDown) => {
                    let hover = next_enabled(&menu.items, menu.hover);
                    let mut m = menu;
                    m.hover = hover;
                    reopen = true;
                    self.menu = Some(m);
                }
                WKey::Named(NamedKey::Enter) => {
                    if let Some(idx) = menu.hover {
                        if let Some(item) = menu.items.get(idx) {
                            if item.enabled {
                                let action = item.action.clone();
                                self.activate_menu(action, event_loop);
                                return;
                            }
                        }
                    }
                    reopen = true;
                    self.menu = Some(menu);
                }
                _ => {}
            }
            if reopen || self.menu.is_some() {
                self.needs_redraw = true;
                return;
            }
            // Any other key closes the menu and continues to its normal handler.
            self.needs_redraw = true;
        }
        if self.settings_open {
            if self.settings_key(&key, mods) {
                return;
            }
            if matches!(key, WKey::Named(NamedKey::Escape)) && self.shortcut(&key, mods).is_none() {
                self.settings_open = false;
                self.key_capture = None;
                self.needs_redraw = true;
                return;
            }
            if self.shortcut(&key, mods).is_none() {
                return;
            }
        }
        if self.todo_open && self.todo_key(&key, mods) {
            return;
        }
        if self.files_open && self.files_key(&key, mods) {
            return;
        }
        if self.git_panel_open && self.git_key(&key, mods) {
            return;
        }
        if self.worktree_panel_open
            && matches!(key, WKey::Named(NamedKey::Escape))
            && self.shortcut(&key, mods).is_none()
        {
            self.worktree_panel_open = false;
            self.worktree_panel_pane = None;
            self.needs_redraw = true;
            return;
        }
        if self.help_open {
            let closes = matches!(
                key,
                WKey::Named(NamedKey::Escape) | WKey::Named(NamedKey::F1)
            ) || self.shortcut(&key, mods) == Some(Command::Help);
            if closes {
                self.help_open = false;
                self.needs_redraw = true;
                return;
            }
            if self.shortcut(&key, mods).is_none() {
                return;
            }
        }
        if self.palette.is_some() && self.palette_key(&key, mods, event_loop) {
            return;
        }
        if self.search.is_some() && self.search_key(&key, mods) {
            return;
        }
        if let Some(cmd) = self.shortcut(&key, mods) {
            self.run_command(cmd, event_loop);
            return;
        }
        let Some(pane_id) = self.active_pane_id() else {
            return;
        };
        let exited = self
            .panes
            .get(&pane_id)
            .map(|p| p.exited.is_some())
            .unwrap_or(false);
        if exited {
            if matches!(key, WKey::Named(NamedKey::Enter)) {
                self.restart_pane(pane_id);
            }
            return;
        }
        let Some((k, m)) = keys::to_terminal_key(&key, mods) else {
            return;
        };
        let mut wrote = false;
        for id in self.input_targets() {
            let Some(pane) = self.panes.get_mut(&id) else {
                continue;
            };
            if pane.exited.is_some() {
                continue;
            }
            if let Some(bytes) = encode_key(k, m, pane.term.modes()) {
                pane.session.write(&bytes);
                pane.scroll_offset = 0;
                wrote = true;
            }
        }
        if wrote {
            self.needs_redraw = true;
        }
    }

    fn on_ime_commit(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(form) = self.form.as_mut() {
            if let Some(field) = form.fields.get_mut(form.current) {
                if field.kind != FormFieldKind::Toggle {
                    field.input.insert(text);
                }
            }
            form.error = None;
            self.needs_redraw = true;
            return;
        }
        if let Some(rename) = self.rename.as_mut() {
            rename.text.push_str(&text.replace(['\r', '\n'], " "));
            self.needs_redraw = true;
            return;
        }
        if let Some((_, prompt)) = self.ntfy_prompt.as_mut() {
            prompt.push_str(&text.replace(['\r', '\n'], " "));
            self.needs_redraw = true;
            return;
        }
        if let Some(picker) = self.dirpicker.as_mut() {
            picker.input.push_str(&text.replace(['\r', '\n'], " "));
            picker.error = None;
            self.needs_redraw = true;
            return;
        }
        if self.palette.is_some() || self.search.is_some() {
            return;
        }
        let mut wrote = false;
        for id in self.input_targets() {
            if let Some(pane) = self.panes.get_mut(&id) {
                if pane.exited.is_some() {
                    continue;
                }
                pane.session.write(text.as_bytes());
                pane.scroll_offset = 0;
                wrote = true;
            }
        }
        if wrote {
            self.needs_redraw = true;
        }
    }

    // ---- mouse ----

    fn mouse_button(&self, button: WinitMouseButton) -> Option<MouseButton> {
        match button {
            WinitMouseButton::Left => Some(MouseButton::Left),
            WinitMouseButton::Middle => Some(MouseButton::Middle),
            WinitMouseButton::Right => Some(MouseButton::Right),
            _ => None,
        }
    }

    fn send_mouse(
        &mut self,
        pane: PaneId,
        kind: MouseEventKind,
        button: MouseButton,
        col: usize,
        row: usize,
    ) {
        let mods = self.modifiers;
        let m = Mods::new(
            mods.shift_key(),
            mods.alt_key(),
            mods.control_key(),
            mods.super_key(),
        );
        if let Some(p) = self.panes.get_mut(&pane) {
            if let Some(bytes) = encode_mouse(kind, button, col, row, m, p.term.modes()) {
                p.session.write(&bytes);
            }
        }
    }

    /// Whether the terminal UI should handle this mouse event itself instead
    /// of forwarding it to the program running in the pane. Hold Shift to
    /// bypass mouse reporting (the standard terminal escape hatch) so text
    /// can still be selected and copied from full-screen TUIs.
    fn local_mouse(&self, mode: MouseMode) -> bool {
        mode == MouseMode::None || self.modifiers.shift_key()
    }

    fn on_mouse_input(
        &mut self,
        state: ElementState,
        button: WinitMouseButton,
        event_loop: &ActiveEventLoop,
    ) {
        let (x, y) = self.pointer;
        let Some(mb) = self.mouse_button(button) else {
            return;
        };
        let left = mb == MouseButton::Left;
        match state {
            ElementState::Pressed => {
                self.left_down = left;
                if left {
                    self.agent_press = None;
                }
                if self.splash {
                    if left {
                        self.left_down = false;
                        self.splash_click(x, y);
                    }
                    self.needs_redraw = true;
                    return;
                }
                if self.dirpicker.is_some() {
                    if left {
                        let lay = ui::dir_picker_layout(
                            self.width as f32,
                            self.height as f32,
                            self.scale,
                        );
                        let mut activate = None;
                        if lay.panel.contains(x, y) {
                            let row = ui::list_row_at(
                                lay.list.y,
                                lay.list.h,
                                y,
                                self.dirpicker.as_ref().map(|p| p.scroll).unwrap_or(0),
                                lay.row_h,
                            );
                            if y >= lay.list.y && y < lay.list.y + lay.list.h {
                                if let Some(idx) = row {
                                    let valid = self
                                        .dirpicker
                                        .as_ref()
                                        .map(|p| idx < p.row_count())
                                        .unwrap_or(false);
                                    if valid {
                                        if let Some(p) = self.dirpicker.as_mut() {
                                            p.selected = idx;
                                        }
                                        activate = Some(idx);
                                    }
                                }
                            }
                        } else {
                            self.dirpicker = None;
                        }
                        if let Some(idx) = activate {
                            self.dir_picker_activate(idx);
                        }
                        self.needs_redraw = true;
                    }
                    return;
                }
                if self.worktree_prompt.is_some() {
                    if left {
                        if let Some(idx) = self.worktree_prompt_button_at(x, y) {
                            if let Some(action) = self
                                .worktree_prompt
                                .as_ref()
                                .and_then(|p| p.actions.get(idx).copied())
                            {
                                self.resolve_worktree_prompt(action);
                            }
                        }
                    }
                    self.needs_redraw = true;
                    return;
                }
                if self.form.is_some() && left {
                    self.form_click(x, y);
                    return;
                }
                if let Some(menu) = self.menu.take() {
                    let panel = self.menu_panel(&menu);
                    self.needs_redraw = true;
                    if left {
                        if let Some(idx) =
                            ui::context_menu_item_at(panel, x, y, menu.items.len(), self.scale)
                        {
                            if let Some(item) = menu.items.get(idx) {
                                if item.enabled {
                                    let action = item.action.clone();
                                    self.activate_menu(action, event_loop);
                                    return;
                                }
                                self.menu = Some(menu);
                                return;
                            }
                        }
                        return;
                    }
                    // Right/middle clicks elsewhere close the menu and act on
                    // what's under the pointer.
                }
                if self.settings_open && left {
                    self.settings_click(x, y);
                    return;
                }
                if self.todo_open {
                    let lay = self.todo_list_layout();
                    if lay.panel.contains(x, y) {
                        let total = self.todo_items.len();
                        if left {
                            if total > lay.visible
                                && ui::todo_scrollbar_contains(lay, x, y, self.scale)
                            {
                                self.todo_scroll = ui::list_scroll_at(
                                    y,
                                    lay.list_y,
                                    lay.list_h,
                                    lay.visible,
                                    total,
                                );
                                self.todo_clamp_selection_to_view(lay.visible);
                                self.drag = Some(Drag::TodoScrollbar);
                            } else if let Some(idx) = ui::list_row_at(
                                lay.list_y,
                                lay.list_h,
                                y,
                                self.todo_scroll,
                                lay.row_h,
                            ) {
                                if idx < total {
                                    self.todo_selected = idx;
                                    self.toggle_todo(idx);
                                }
                            }
                        } else if mb == MouseButton::Right {
                            if let Some(idx) = ui::list_row_at(
                                lay.list_y,
                                lay.list_h,
                                y,
                                self.todo_scroll,
                                lay.row_h,
                            ) {
                                if idx < total {
                                    self.open_todo_context_menu(idx, x, y);
                                }
                            }
                        }
                        self.needs_redraw = true;
                        return;
                    }
                    if left {
                        self.todo_open = false;
                        self.needs_redraw = true;
                        return;
                    }
                }
                if self.files_open && left {
                    let panel = ui::files_panel_box(
                        self.width as f32,
                        self.height as f32,
                        self.scale,
                        self.extra_bottom(),
                        self.sidebar_inset(),
                    );
                    if panel.contains(x, y) {
                        let row_h = 22.0 * self.scale;
                        let list_y = panel.y + 44.0 * self.scale;
                        let list_h = (panel.h - 52.0 * self.scale).max(0.0);
                        if let Some(idx) =
                            ui::list_row_at(list_y, list_h, y, self.files_scroll, row_h)
                        {
                            if idx < self.files_entries.len() {
                                self.files_selected = idx;
                                self.files_activate(idx);
                            }
                        }
                        self.needs_redraw = true;
                        return;
                    }
                    self.files_open = false;
                    self.needs_redraw = true;
                }
                if left && self.palette.is_none() && self.help_open {
                    self.help_open = false;
                    self.needs_redraw = true;
                    return;
                }
                // Tab bar.
                let bar = self.tab_bar_box();
                if bar.contains(x, y) {
                    let titles: Vec<String> = self.tabs.iter().map(|t| self.tab_title(t)).collect();
                    let widths: Vec<f32> = titles
                        .iter()
                        .map(|s| self.measure_ui(s, UI_PX, 500))
                        .collect();
                    let (rects, plus) = ui::tab_layout(&widths, bar);
                    if let TabHit::Tab(i) = ui::tab_hit(&rects, plus, x, y) {
                        let close = ui::tab_close_rect(rects[i], self.scale);
                        if left && close.contains(x, y) {
                            self.close_tab(i);
                            return;
                        }
                        if mb == MouseButton::Middle {
                            self.close_tab(i);
                            return;
                        }
                        if left {
                            let now = Instant::now();
                            let double = matches!(self.last_tab_click, Some((t, j)) if j == i && now.duration_since(t) <= DOUBLE_CLICK);
                            let prev_active = self.active_tab;
                            self.last_tab_click = Some((now, i));
                            self.select_tab(i);
                            if double {
                                self.start_rename(i);
                            } else if self.tabs.len() > 1 {
                                // Dragging a tab into the content area splits it
                                // into another tab: the previously active one, or
                                // the nearest other tab when dragging the active
                                // tab itself.
                                let target = if prev_active != i {
                                    prev_active
                                } else if i == 0 {
                                    1
                                } else {
                                    0
                                };
                                if target < self.tabs.len() && target != i {
                                    self.tab_press = Some((i, target, (x, y)));
                                }
                            }
                            return;
                        }
                    }
                    if left {
                        match ui::tab_hit(&rects, plus, x, y) {
                            TabHit::NewTab => {
                                self.new_tab();
                                return;
                            }
                            _ => return,
                        }
                    }
                    return;
                }
                let bars_extra = self.extra_bottom();
                let special_area = ui::Box2::new(
                    0.0,
                    self.height as f32 - (ui::STATUS_BAR * self.scale + bars_extra),
                    self.width as f32,
                    bars_extra,
                );
                if self.special_keys_open
                    && left
                    && special_area.h > 0.0
                    && special_area.contains(x, y)
                {
                    let tw: Vec<f32> = SPECIAL_KEYS
                        .iter()
                        .map(|(label, _)| self.measure_ui(label, 12.0 * self.scale, 500))
                        .collect();
                    let rects = ui::special_keys_layout(special_area, &tw, self.scale);
                    if let Some(idx) = ui::special_key_at(special_area, &rects, x, y) {
                        if let Some((_, key)) = SPECIAL_KEYS.get(idx) {
                            self.send_special_key(*key);
                        }
                    }
                    return;
                }
                if self.sidebar_visible() {
                    let sb = ui::sidebar_box(self.height as f32, self.scale, self.extra_bottom());
                    if sb.contains(x, y) {
                        if left {
                            self.click_sidebar(x, y, sb);
                        }
                        return;
                    }
                }
                if y < self.content_rect().y || y > self.content_rect().y + self.content_rect().h {
                    return;
                }
                if self.worktree_panel_open {
                    let panel = ui::git_panel_box(
                        self.width as f32,
                        self.height as f32,
                        self.scale,
                        self.extra_bottom(),
                    );
                    if panel.contains(x, y) {
                        if left {
                            if let Some(pane) = self.worktree_panel_pane.or(self.active_pane_id()) {
                                let buttons = ui::worktree_panel_buttons(panel, self.scale, 4);
                                if let Some(idx) = buttons.iter().position(|b| b.contains(x, y)) {
                                    self.activate_worktree_panel_button(pane, idx);
                                }
                            }
                        }
                        return;
                    } else if left {
                        self.worktree_panel_open = false;
                        self.worktree_panel_pane = None;
                        self.needs_redraw = true;
                    }
                }
                if self.git_panel_open {
                    let lay = ui::git_panel_layout(
                        self.width as f32,
                        self.height as f32,
                        self.scale,
                        self.extra_bottom(),
                    );
                    if lay.panel.contains(x, y) {
                        if left {
                            self.git_panel_click(x, y);
                        }
                        self.needs_redraw = true;
                        return;
                    }
                    self.git_panel_open = false;
                    self.needs_redraw = true;
                }
                // Search bar click stays in the search bar.
                if self.search.is_some() {
                    let sb = ui::search_bar(self.width as f32, ui::TOP_BAR * self.scale);
                    if sb.contains(x, y) {
                        return;
                    }
                    self.search = None;
                }
                // Divider drag.
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    if !tab.has_maximized() {
                        if let Some((path, _)) = tab.layout.divider_at(self.content_rect(), x, y) {
                            self.drag = Some(Drag::Divider(path));
                            return;
                        }
                    }
                }
                let Some(pane) = self.pane_at(x, y) else {
                    return;
                };
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if tab.active != pane {
                        tab.clear_maximize();
                        tab.active = pane;
                        self.search = None;
                    }
                }
                let mouse_mode = self
                    .panes
                    .get(&pane)
                    .map(|p| p.term.modes().mouse)
                    .unwrap_or(MouseMode::None);
                let local_mouse = self.local_mouse(mouse_mode);
                if mb == MouseButton::Middle && local_mouse {
                    self.paste_clipboard();
                    return;
                }
                if !left {
                    if mb == MouseButton::Right && local_mouse {
                        self.open_context_menu(pane, x, y);
                        return;
                    }
                    if let Some(hit) = self.cell_at(pane, x, y) {
                        self.send_mouse(pane, MouseEventKind::Press, mb, hit.col, hit.row);
                    }
                    return;
                }
                let exited = self
                    .panes
                    .get(&pane)
                    .map(|p| p.exited.is_some())
                    .unwrap_or(false);
                if exited {
                    self.restart_pane(pane);
                    return;
                }
                // Scrollbar drag (strip at the right edge of the pane).
                let sb = self
                    .panes
                    .get(&pane)
                    .map(|p| p.term.scrollback_len())
                    .unwrap_or(0);
                if sb > 0 && local_mouse {
                    if let Some(rect) = self.pane_rects.get(&pane).copied() {
                        if x >= rect.x + rect.w - 8.0 {
                            let rows = self.panes.get(&pane).map(|p| p.rows).unwrap_or(1);
                            let offset = ui::scroll_offset_at(y, rect.y, rect.h, rows, sb);
                            if let Some(p) = self.panes.get_mut(&pane) {
                                p.scroll_offset = offset;
                            }
                            self.drag = Some(Drag::Scrollbar(pane));
                            self.needs_redraw = true;
                            return;
                        }
                    }
                }
                // In mouse-reporting panes a plain left click belongs to the
                // program, but a left drag should still select text locally.
                // Hold the press until release: a drag becomes a local
                // selection, while a click is delivered to the program below.
                let deferred_click = !local_mouse && !self.modifiers.control_key();
                if !local_mouse && !deferred_click {
                    if let Some(hit) = self.cell_at(pane, x, y) {
                        self.send_mouse(pane, MouseEventKind::Press, mb, hit.col, hit.row);
                    }
                    return;
                }
                // Ctrl+click opens a link (OSC 8 or bare URL).
                if self.modifiers.control_key() {
                    let link = self.cell_at(pane, x, y).and_then(|hit| {
                        let term = &self.panes.get(&pane)?.term;
                        link_at(term, hit.abs_line, hit.col)
                    });
                    if let Some(url) = link {
                        open_url(&url);
                        return;
                    }
                }
                // Selection.
                let Some(hit) = self.cell_at(pane, x, y) else {
                    return;
                };
                let now = Instant::now();
                let count = match self.last_click {
                    Some((t, p, r, c, n))
                        if p == pane
                            && r == hit.row
                            && c == hit.col
                            && now.duration_since(t) <= DOUBLE_CLICK =>
                    {
                        (n % 3) + 1
                    }
                    _ => 1,
                };
                self.last_click = Some((now, pane, hit.row, hit.col, count));
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.selection = if deferred_click {
                        Some(Selection::new(hit.abs_line, hit.col, SelectionMode::Simple))
                    } else {
                        match count {
                            2 => Selection::word_at(&p.term, hit.abs_line, hit.col),
                            3 => Some(Selection::line_at(hit.abs_line, hit.col)),
                            _ => Some(Selection::new(hit.abs_line, hit.col, SelectionMode::Simple)),
                        }
                    };
                    p.select_dragging = deferred_click || count == 1;
                }
                self.pending_remote_click = deferred_click.then_some(pane);
                self.drag = Some(Drag::Selection(pane));
                self.needs_redraw = true;
            }
            ElementState::Released => {
                self.left_down = false;
                self.tab_press = None;
                let pending_remote_click = self.pending_remote_click.take();
                if left {
                    if let Some(drag) = self.agent_drag.take() {
                        self.drop_agent_drag(drag, x, y);
                        return;
                    }
                    if let Some((source, start)) = self.agent_press.take() {
                        let moved = ((x - start.0).powi(2) + (y - start.1).powi(2)).sqrt();
                        if moved <= 8.0 * self.scale {
                            self.launch_sidebar_source(source);
                        }
                        return;
                    }
                    if let Some(drag) = self.tab_drag.take() {
                        self.drop_tab_drag(drag, x, y);
                        return;
                    }
                    if matches!(self.drag, Some(Drag::TodoScrollbar | Drag::GitScrollbar)) {
                        self.drag = None;
                        return;
                    }
                }
                if !left {
                    let Some(pane) = self.pane_at(x, y) else {
                        return;
                    };
                    let mode = self
                        .panes
                        .get(&pane)
                        .map(|p| p.term.modes().mouse)
                        .unwrap_or(MouseMode::None);
                    if !self.local_mouse(mode) {
                        if let Some(hit) = self.cell_at(pane, x, y) {
                            self.send_mouse(pane, MouseEventKind::Release, mb, hit.col, hit.row);
                        }
                    }
                    return;
                }
                if let Some(Drag::Selection(pane)) = self.drag.take() {
                    let selection = self.panes.get(&pane).and_then(|p| p.selection);
                    let single = selection.map(|sel| is_single_click(&sel)).unwrap_or(false);
                    if pending_remote_click == Some(pane) && single {
                        // The press was held back in case it became a drag; it
                        // was only a click, so deliver it to the program now.
                        if let Some(p) = self.panes.get_mut(&pane) {
                            p.selection = None;
                            p.select_dragging = false;
                        }
                        if let Some(hit) = self.cell_at(pane, x, y) {
                            self.send_mouse(
                                pane,
                                MouseEventKind::Press,
                                MouseButton::Left,
                                hit.col,
                                hit.row,
                            );
                            self.send_mouse(
                                pane,
                                MouseEventKind::Release,
                                MouseButton::Left,
                                hit.col,
                                hit.row,
                            );
                        }
                        self.needs_redraw = true;
                    } else {
                        let copies = selection.map(|sel| !is_single_click(&sel)).unwrap_or(false);
                        if let Some(p) = self.panes.get_mut(&pane) {
                            p.select_dragging = false;
                        }
                        if copies && self.copy_on_select {
                            self.copy_pane_selection(pane);
                        }
                    }
                } else if let Some(pane) = self.pane_at(x, y) {
                    let mouse_mode = self
                        .panes
                        .get(&pane)
                        .map(|p| p.term.modes().mouse)
                        .unwrap_or(MouseMode::None);
                    if !self.local_mouse(mouse_mode) {
                        if let Some(hit) = self.cell_at(pane, x, y) {
                            self.send_mouse(
                                pane,
                                MouseEventKind::Release,
                                MouseButton::Left,
                                hit.col,
                                hit.row,
                            );
                        }
                    }
                }
                self.drag = None;
                let _ = event_loop;
            }
        }
    }

    fn on_cursor_moved(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
        if self.splash {
            // Hover states on the welcome screen follow the pointer.
            self.needs_redraw = true;
            return;
        }
        if self.update_sidebar_hover() {
            self.needs_redraw = true;
        }
        if self.left_down {
            if let Some((source, start)) = self.agent_press {
                let moved = ((x - start.0).powi(2) + (y - start.1).powi(2)).sqrt();
                if self.agent_drag.is_none() && moved > 8.0 * self.scale {
                    self.agent_press = None;
                    self.agent_drag = Some(AgentDrag {
                        source,
                        pointer: (x, y),
                    });
                    self.needs_redraw = true;
                }
            }
            if let Some((from, target, start)) = self.tab_press {
                let moved = ((x - start.0).powi(2) + (y - start.1).powi(2)).sqrt();
                if self.tab_drag.is_none() && moved > 8.0 * self.scale {
                    self.tab_drag = Some(TabDrag {
                        from,
                        target,
                        pointer: (x, y),
                    });
                }
            }
        }
        if let Some(drag) = self.agent_drag.as_mut() {
            drag.pointer = (x, y);
            self.needs_redraw = true;
            return;
        }
        if let Some(drag) = self.tab_drag.as_mut() {
            drag.pointer = (x, y);
            self.needs_redraw = true;
            return;
        }
        match self.drag.clone() {
            Some(Drag::Divider(path)) => {
                let area = self.content_rect();
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if tab.layout.drag_divider(area, &path, x, y) {
                        self.needs_redraw = true;
                    }
                }
            }
            Some(Drag::Scrollbar(pane)) => {
                let sb = self
                    .panes
                    .get(&pane)
                    .map(|p| p.term.scrollback_len())
                    .unwrap_or(0);
                if let (Some(rect), Some(p)) = (
                    self.pane_rects.get(&pane).copied(),
                    self.panes.get_mut(&pane),
                ) {
                    p.scroll_offset = ui::scroll_offset_at(y, rect.y, rect.h, p.rows, sb);
                    self.needs_redraw = true;
                }
            }
            Some(Drag::TodoScrollbar) => {
                let lay = self.todo_list_layout();
                let total = self.todo_items.len();
                self.todo_scroll =
                    ui::list_scroll_at(y, lay.list_y, lay.list_h, lay.visible, total);
                self.todo_clamp_selection_to_view(lay.visible);
                self.needs_redraw = true;
            }
            Some(Drag::GitScrollbar) => {
                let lay = ui::git_panel_layout(
                    self.width as f32,
                    self.height as f32,
                    self.scale,
                    self.extra_bottom(),
                );
                let (total, _, visible) = self.git_tab_row_metrics(&lay);
                self.git_scroll =
                    ui::list_scroll_at(y, lay.content.y, lay.content.h, visible, total);
                self.needs_redraw = true;
            }
            Some(Drag::Selection(pane)) => {
                let dragging = self
                    .panes
                    .get(&pane)
                    .map(|p| p.select_dragging)
                    .unwrap_or(false);
                if !dragging {
                    return;
                }
                let Some(hit) = self.cell_at(pane, x, y) else {
                    return;
                };
                if let Some(p) = self.panes.get_mut(&pane) {
                    if let Some(sel) = p.selection.as_mut() {
                        sel.extend_to(hit.abs_line, hit.col);
                        self.needs_redraw = true;
                    }
                }
            }
            None => {
                // Drag-reporting modes (1002/1003) with the button held.
                if !self.modifiers.shift_key() {
                    if let Some(pane) = self.pane_at(x, y) {
                        let mode = self
                            .panes
                            .get(&pane)
                            .map(|p| p.term.modes().mouse)
                            .unwrap_or(MouseMode::None);
                        if matches!(mode, MouseMode::Drag | MouseMode::Motion) {
                            if let Some(hit) = self.cell_at(pane, x, y) {
                                let button = if mode == MouseMode::Motion {
                                    MouseButton::None
                                } else {
                                    MouseButton::Left
                                };
                                self.send_mouse(
                                    pane,
                                    MouseEventKind::Motion,
                                    button,
                                    hit.col,
                                    hit.row,
                                );
                            }
                        }
                    }
                }
            }
        }
        self.refresh_hover_link();
        self.update_hover_block();
    }

    fn on_mouse_wheel(&mut self, delta: MouseScrollDelta) {
        if self.splash {
            let lines = match delta {
                MouseScrollDelta::LineDelta(_, y) => y,
                MouseScrollDelta::PixelDelta(p) => p.y as f32 / 24.0,
            };
            if lines == 0.0 {
                return;
            }
            let max = self
                .splash_layout
                .as_ref()
                .map(|l| l.max_scroll)
                .unwrap_or(0.0);
            let step = if lines > 0.0 { -1.0 } else { 1.0 } * 64.0 * self.scale;
            self.splash_scroll = (self.splash_scroll + step).clamp(0.0, max);
            self.needs_redraw = true;
            return;
        }
        if self.dirpicker.is_some() || self.worktree_prompt.is_some() {
            return;
        }
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => p.y as f32 / 24.0,
        };
        if lines == 0.0 {
            return;
        }
        if self.settings_open && self.handle_settings_wheel(lines) {
            return;
        }
        let (x, y) = self.pointer;
        if self.worktree_panel_open {
            let panel = ui::git_panel_box(
                self.width as f32,
                self.height as f32,
                self.scale,
                self.extra_bottom(),
            );
            if panel.contains(x, y) {
                let total = self
                    .worktree_panel_pane
                    .or(self.active_pane_id())
                    .and_then(|id| self.worktree_status.get(&id))
                    .map(|s| s.files.len())
                    .unwrap_or(0);
                let row_h = 20.0 * self.scale;
                let list_h =
                    (panel.h - 73.0 * self.scale - 54.0 * self.scale - 8.0 * self.scale).max(0.0);
                let visible = ((list_h / row_h.max(1.0)).floor() as usize).max(1);
                let step = if lines > 0.0 { -1 } else { 1 };
                let max = total.saturating_sub(visible);
                self.worktree_scroll =
                    (self.worktree_scroll as isize + step).clamp(0, max as isize) as usize;
                self.needs_redraw = true;
                return;
            }
        }
        if self.git_panel_open {
            let lay = ui::git_panel_layout(
                self.width as f32,
                self.height as f32,
                self.scale,
                self.extra_bottom(),
            );
            if lay.panel.contains(x, y) {
                let (total, _, visible) = self.git_tab_row_metrics(&lay);
                let step = -(lines * 3.0).round() as isize;
                self.git_scroll = ui::scroll_list(self.git_scroll, step, total, visible);
                self.needs_redraw = true;
                return;
            }
        }
        if self.todo_open {
            let lay = self.todo_list_layout();
            if lay.panel.contains(x, y) {
                let step = -(lines * 3.0).round() as isize;
                self.todo_scroll =
                    ui::scroll_list(self.todo_scroll, step, self.todo_items.len(), lay.visible);
                self.todo_clamp_selection_to_view(lay.visible);
                self.needs_redraw = true;
                return;
            }
        }
        if self.sidebar_visible() {
            let sb = ui::sidebar_box(self.height as f32, self.scale, self.extra_bottom());
            if sb.contains(x, y) {
                let sources = self.sidebar_sources();
                let lay = ui::sidebar_layout(sb, self.scale, sources.len());
                let step = if lines > 0.0 { -1 } else { 1 };
                if lay.agents.contains(x, y) {
                    let row_h = ui::SIDEBAR_AGENT_ROW_H * self.scale;
                    let visible = ((lay.agents.h / row_h.max(1.0)).floor() as usize).max(1);
                    let max = sources.len().saturating_sub(visible);
                    self.agent_scroll =
                        (self.agent_scroll as isize + step).clamp(0, max as isize) as usize;
                } else if lay.sessions.contains(x, y) {
                    let row_h = ui::SIDEBAR_ROW_H * self.scale;
                    let visible = ((lay.sessions.h / row_h.max(1.0)).floor() as usize).max(1);
                    let max = self.sidebar_rows().len().saturating_sub(visible);
                    self.sidebar_scroll =
                        (self.sidebar_scroll as isize + step).clamp(0, max as isize) as usize;
                }
                self.needs_redraw = true;
                return;
            }
        }
        let Some(pane) = self.pane_at(x, y) else {
            return;
        };
        let mouse_mode = self
            .panes
            .get(&pane)
            .map(|p| p.term.modes().mouse)
            .unwrap_or(MouseMode::None);
        if !self.local_mouse(mouse_mode) {
            let button = if lines > 0.0 {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            let count = lines.abs().ceil().min(10.0) as usize;
            if let Some(hit) = self.cell_at(pane, x, y) {
                for _ in 0..count {
                    self.send_mouse(pane, MouseEventKind::Press, button, hit.col, hit.row);
                }
            }
            return;
        }
        if let Some(p) = self.panes.get_mut(&pane) {
            let sb = p.term.scrollback_len();
            if sb == 0 {
                return;
            }
            let step = (lines * 3.0).round() as isize;
            let next = (p.scroll_offset as isize + step).clamp(0, sb as isize) as usize;
            if next != p.scroll_offset {
                p.scroll_offset = next;
                self.needs_redraw = true;
            }
        }
    }

    // ---- rendering ----

    fn measure_ui(&mut self, text: &str, px: f32, weight: u16) -> f32 {
        match self.renderer.as_mut() {
            Some(r) => r.text_width(text, px, weight),
            None => text.chars().count() as f32 * px * 0.6,
        }
    }

    fn tab_title(&self, tab: &Tab) -> String {
        let pane = self.panes.get(&tab.active);
        let base = match &tab.name {
            Some(name) => name.clone(),
            None => pane
                .map(|p| {
                    if p.title.is_empty() {
                        "shell".to_string()
                    } else {
                        p.title.clone()
                    }
                })
                .unwrap_or_else(|| "shell".to_string()),
        };
        if pane.map(|p| p.exited.is_some()).unwrap_or(false) {
            format!("{base} (exited)")
        } else {
            base
        }
    }

    // ---- workspace slots / tab rename ----

    fn switch_workspace(&mut self, slot: usize) {
        let slot = slot.min(WORKSPACE_SLOTS - 1);
        if slot == self.active_workspace {
            return;
        }
        if self.stashed_workspaces.len() < WORKSPACE_SLOTS {
            self.stashed_workspaces
                .resize_with(WORKSPACE_SLOTS, || None);
        }
        let mut tabs = std::mem::take(&mut self.tabs);
        for tab in &mut tabs {
            tab.clear_maximize();
        }
        self.stashed_workspaces[self.active_workspace] = Some((tabs, self.active_tab));
        match self.stashed_workspaces[slot].take() {
            Some((tabs, active)) if !tabs.is_empty() => {
                self.active_tab = active.min(tabs.len() - 1);
                self.tabs = tabs;
            }
            _ => {
                self.tabs.clear();
                self.active_tab = 0;
            }
        }
        self.active_workspace = slot;
        self.search = None;
        self.palette = None;
        self.menu = None;
        self.rename = None;
        self.help_open = false;
        self.settings_open = false;
        if self.tabs.is_empty() {
            self.new_tab();
        }
        self.focus_changed();
        self.needs_redraw = true;
    }

    fn start_rename(&mut self, tab_index: usize) {
        let Some(tab) = self.tabs.get(tab_index) else {
            return;
        };
        // Start from the tab name, or the automatic title without the
        // "(exited)" status suffix so renaming an exited pane doesn't bake
        // the suffix into the custom name.
        let initial = tab.name.clone().unwrap_or_else(|| {
            self.panes
                .get(&tab.active)
                .map(|p| {
                    if p.title.is_empty() {
                        "shell".to_string()
                    } else {
                        p.title.clone()
                    }
                })
                .unwrap_or_else(|| "shell".to_string())
        });
        self.rename = Some(RenameUi {
            tab: tab_index,
            text: initial,
        });
        self.needs_redraw = true;
    }

    fn commit_rename(&mut self) {
        let Some(ui) = self.rename.take() else { return };
        let name = ui.text.trim().to_string();
        if let Some(tab) = self.tabs.get_mut(ui.tab) {
            tab.name = if name.is_empty() { None } else { Some(name) };
        }
        self.save_workspace();
        self.needs_redraw = true;
    }

    fn rename_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if self.rename.is_none() {
            return false;
        }
        let ctrl_or_alt = mods.control_key() || mods.alt_key() || mods.super_key();
        match key {
            WKey::Named(NamedKey::Escape) if !ctrl_or_alt => {
                self.rename = None;
            }
            WKey::Named(NamedKey::Enter) if !ctrl_or_alt => self.commit_rename(),
            WKey::Named(NamedKey::Backspace) if !ctrl_or_alt => {
                if let Some(ui) = self.rename.as_mut() {
                    ui.text.pop();
                }
            }
            WKey::Named(NamedKey::Space) if !ctrl_or_alt => {
                if let Some(ui) = self.rename.as_mut() {
                    ui.text.push(' ');
                }
            }
            WKey::Character(s) if !ctrl_or_alt => {
                if let Some(ui) = self.rename.as_mut() {
                    ui.text.push_str(s);
                }
            }
            _ => return true,
        }
        self.needs_redraw = true;
        true
    }

    fn render(&mut self) {
        self.render_frame();
        // Acknowledge PTY wake-ups only after the frame is on screen. While
        // output floods, each pane gets at most one queued wake per frame and
        // the reader thread blocks on a full buffer instead of swamping the
        // event loop. Minimized windows skip the ack so output stays
        // backpressured until it can actually be drawn.
        if self.width > 0 && self.height > 0 {
            self.ack_pty_output();
        }
    }

    fn render_splash(
        &mut self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        draw_theme: &Theme,
        scale: f32,
    ) {
        let w = self.width as f32;
        let h = self.height as f32;
        renderer.fill_rect(DrawRect::new(0.0, 0.0, w, h), draw_theme.bg);

        let subtext = theme.chrome_fg.scale_rgb(0.66);
        let card_bg = theme.chrome_bg;
        let red = theme.palette[1];

        let quick_sources = self.splash_quick_sources();
        let quick_labels: Vec<String> = quick_sources
            .iter()
            .map(|(source, label)| match source {
                SidebarSource::Agent(_) => format!("◆ {label}"),
                SidebarSource::Shell => format!("› {label}"),
            })
            .collect();
        let quick_widths: Vec<f32> = quick_labels
            .iter()
            .map(|s| renderer.text_width(s, 13.0 * scale, 600))
            .collect();
        let recents = self.splash_recent_projects();
        let skip_label = "Skip — open a fresh session here";
        let skip_w = renderer.text_width(skip_label, 12.0 * scale, 500);
        let mut layout = SplashLayout::compute(
            w,
            h,
            scale,
            &quick_widths,
            recents.len(),
            skip_w,
            self.splash_scroll,
        );
        if layout.max_scroll <= 0.0 {
            self.splash_scroll = 0.0;
        } else if self.splash_scroll > layout.max_scroll {
            self.splash_scroll = layout.max_scroll;
            layout = SplashLayout::compute(
                w,
                h,
                scale,
                &quick_widths,
                recents.len(),
                skip_w,
                self.splash_scroll,
            );
        }
        self.splash_layout = Some(layout.clone());
        let hover = layout.hit(self.pointer.0, self.pointer.1);
        let heading_color = theme.chrome_fg.scale_rgb(0.55);

        if self.splash_drag_over {
            renderer.fill_rect(DrawRect::new(0.0, 0.0, w, h), theme.accent.with_alpha(0.08));
            renderer.stroke_rect(
                DrawRect::new(
                    layout.inner.x,
                    16.0 * scale,
                    layout.inner.w,
                    (h - 32.0 * scale).max(0.0),
                ),
                theme.accent,
                1.5 * scale,
            );
        }

        // Brand row: logo tile + title/tagline.
        let logo_bg = theme.accent.with_alpha(0.18).over(card_bg);
        renderer.fill_rect(
            DrawRect::new(layout.logo.x, layout.logo.y, layout.logo.w, layout.logo.h),
            logo_bg,
        );
        renderer.stroke_rect(
            DrawRect::new(layout.logo.x, layout.logo.y, layout.logo.w, layout.logo.h),
            theme.accent.with_alpha(0.55).over(card_bg),
            1.0 * scale,
        );
        let glyph = "✦";
        let gw = renderer.text_width(glyph, 24.0 * scale, 700);
        renderer.draw_text(
            layout.logo.x + (layout.logo.w - gw) / 2.0,
            layout.logo.y + (layout.logo.h - 24.0 * scale * 1.25) / 2.0,
            glyph,
            24.0 * scale,
            700,
            theme.accent,
        );
        let bx = layout.logo.x + layout.logo.w + 16.0 * scale;
        renderer.draw_text(
            bx,
            layout.logo.y + 1.0 * scale,
            "hiveField",
            20.0 * scale,
            700,
            theme.chrome_fg,
        );
        renderer.draw_text(
            bx,
            layout.logo.y + 28.0 * scale,
            "Pick a project to get started.",
            13.0 * scale,
            500,
            subtext,
        );

        // Continue section.
        renderer.draw_text(
            layout.inner.x,
            layout.resume.y - 23.0 * scale,
            "CONTINUE",
            11.0 * scale,
            700,
            heading_color,
        );
        let resume_hover = hover == Some(SplashHit::Resume);
        let resume_bg = theme
            .accent
            .with_alpha(if resume_hover { 0.26 } else { 0.14 })
            .over(card_bg);
        renderer.fill_rect(
            DrawRect::new(
                layout.resume.x,
                layout.resume.y,
                layout.resume.w,
                layout.resume.h,
            ),
            resume_bg,
        );
        renderer.stroke_rect(
            DrawRect::new(
                layout.resume.x,
                layout.resume.y,
                layout.resume.w,
                layout.resume.h,
            ),
            theme.accent,
            1.0 * scale,
        );
        let resume_label = if self.splash_has_saved {
            "Continue latest session"
        } else {
            "Start a session here"
        };
        renderer.draw_text(
            layout.resume.x + 16.0 * scale,
            layout.resume.y + (layout.resume.h - 14.0 * scale * 1.3) / 2.0,
            resume_label,
            14.0 * scale,
            700,
            theme.chrome_fg,
        );
        let arrow = "→";
        let aw = renderer.text_width(arrow, 16.0 * scale, 700);
        renderer.draw_text(
            layout.resume.x + layout.resume.w - aw - 16.0 * scale,
            layout.resume.y + (layout.resume.h - 16.0 * scale * 1.25) / 2.0,
            arrow,
            16.0 * scale,
            700,
            theme.accent,
        );
        let cwd_display = files::display_path(&self.launch_dir, dirs::home_dir().as_deref());
        let resume_hint = if self.splash_has_saved {
            format!("Resumes the last layout for {cwd_display}.")
        } else {
            format!("No saved session for {cwd_display} yet — starts fresh.")
        };
        let resume_hint = truncate_ui(renderer, &resume_hint, 11.0 * scale, 500, layout.inner.w);
        renderer.draw_text(
            layout.inner.x,
            layout.resume.y + layout.resume.h + 6.0 * scale,
            &resume_hint,
            11.0 * scale,
            500,
            subtext,
        );

        // Current directory card + quick-start session buttons.
        renderer.draw_text(
            layout.inner.x,
            layout.cwd_card.y - 23.0 * scale,
            "CURRENT DIRECTORY",
            11.0 * scale,
            700,
            heading_color,
        );
        let card = layout.cwd_card;
        renderer.fill_rect(DrawRect::new(card.x, card.y, card.w, card.h), card_bg);
        renderer.stroke_rect(
            DrawRect::new(card.x, card.y, card.w, card.h),
            theme.border,
            1.0 * scale,
        );
        let cwd_text = self.launch_dir.to_string_lossy();
        let cwd_name = splash::short_label(&cwd_text);
        renderer.draw_text(
            card.x + 14.0 * scale,
            card.y + 14.0 * scale,
            &cwd_name,
            15.0 * scale,
            700,
            theme.chrome_fg,
        );
        let cwd_path = truncate_ui(
            renderer,
            &cwd_display,
            12.0 * scale,
            500,
            (card.w - 28.0 * scale).max(0.0),
        );
        renderer.draw_text(
            card.x + 14.0 * scale,
            card.y + 41.0 * scale,
            &cwd_path,
            12.0 * scale,
            500,
            subtext,
        );
        for (i, label) in quick_labels.iter().enumerate() {
            let Some(b) = layout.quick.get(i) else { break };
            let hovered = hover == Some(SplashHit::Quick(i));
            let primary = i == 0;
            let (fill, border, fg, weight) = if primary {
                (theme.accent, theme.accent, theme.bg, 700)
            } else if hovered {
                (
                    theme.accent.with_alpha(0.22).over(card_bg),
                    theme.accent,
                    theme.chrome_fg,
                    600,
                )
            } else {
                (theme.border, theme.border, theme.chrome_fg, 500)
            };
            renderer.fill_rect(DrawRect::new(b.x, b.y, b.w, b.h), fill);
            renderer.stroke_rect(DrawRect::new(b.x, b.y, b.w, b.h), border, 1.0 * scale);
            let shown = truncate_ui(
                renderer,
                label,
                13.0 * scale,
                weight,
                (b.w - 16.0 * scale).max(0.0),
            );
            let lw = renderer.text_width(&shown, 13.0 * scale, weight);
            renderer.draw_text(
                b.x + (b.w - lw) / 2.0,
                b.y + (b.h - 13.0 * scale * 1.3) / 2.0,
                &shown,
                13.0 * scale,
                weight,
                fg,
            );
        }

        // Recent projects section.
        let recent_heading_y = layout.recent_top - 23.0 * scale;
        renderer.draw_text(
            layout.inner.x,
            recent_heading_y,
            "RECENT PROJECTS",
            11.0 * scale,
            700,
            heading_color,
        );
        let rh_w = renderer.text_width("RECENT PROJECTS", 11.0 * scale, 700);
        renderer.draw_text(
            layout.inner.x + rh_w + 8.0 * scale,
            recent_heading_y + 0.5 * scale,
            "directories with a saved workspace",
            11.0 * scale,
            500,
            heading_color.scale_rgb(0.85),
        );
        if recents.is_empty() {
            let empty = "No recent projects yet — start in the current directory and your layout will be saved here.";
            let empty = truncate_ui(renderer, empty, 12.0 * scale, 500, layout.inner.w);
            renderer.draw_text(
                layout.inner.x,
                layout.recent_top,
                &empty,
                12.0 * scale,
                500,
                subtext,
            );
        } else {
            let now = workspace_store::now_ms();
            let home = dirs::home_dir();
            for (i, project) in recents.iter().enumerate() {
                let Some(row) = layout.recent_rows.get(i) else {
                    break;
                };
                let Some(fb) = layout.forget.get(i) else {
                    break;
                };
                let row_hover = project.exists && hover == Some(SplashHit::Recent(i));
                let forget_hover = hover == Some(SplashHit::Forget(i));
                let fill = if row_hover {
                    theme.accent.with_alpha(0.10).over(card_bg)
                } else {
                    card_bg
                };
                let border = if row_hover {
                    theme.accent.with_alpha(0.65).over(theme.bg)
                } else {
                    theme.border
                };
                renderer.fill_rect(DrawRect::new(row.x, row.y, row.w, row.h), fill);
                renderer.stroke_rect(
                    DrawRect::new(row.x, row.y, row.w, row.h),
                    border,
                    1.0 * scale,
                );
                let faded = if project.exists { 1.0 } else { 0.55 };
                let icon_color = if project.exists {
                    theme.accent
                } else {
                    red.scale_rgb(faded)
                };
                renderer.draw_text(
                    row.x + 14.0 * scale,
                    row.y + 15.0 * scale,
                    "◆",
                    14.0 * scale,
                    700,
                    icon_color,
                );
                let mx = row.x + 38.0 * scale;
                let max_w = (fb.x - mx - 8.0 * scale).max(0.0);
                let name = splash::short_label(&project.cwd);
                let name = truncate_ui(renderer, &name, 13.0 * scale, 600, max_w);
                renderer.draw_text(
                    mx,
                    row.y + 8.0 * scale,
                    &name,
                    13.0 * scale,
                    if row_hover { 700 } else { 600 },
                    if project.exists {
                        theme.chrome_fg
                    } else {
                        theme.chrome_fg.scale_rgb(faded)
                    },
                );
                let shown_cwd =
                    files::display_path(std::path::Path::new(&project.cwd), home.as_deref());
                let detail = if project.exists {
                    format!(
                        "{shown_cwd} · {}",
                        splash::time_ago(project.last_opened, now)
                    )
                } else {
                    format!("{shown_cwd} · missing")
                };
                let detail = truncate_ui(renderer, &detail, 11.0 * scale, 500, max_w);
                renderer.draw_text(
                    mx,
                    row.y + 29.0 * scale,
                    &detail,
                    11.0 * scale,
                    500,
                    if project.exists {
                        subtext
                    } else {
                        subtext.scale_rgb(faded)
                    },
                );
                if forget_hover {
                    renderer.fill_rect(DrawRect::new(fb.x, fb.y, fb.w, fb.h), red);
                }
                let xw = renderer.text_width("✕", 12.0 * scale, 600);
                renderer.draw_text(
                    fb.x + (fb.w - xw) / 2.0,
                    fb.y + (fb.h - 12.0 * scale * 1.3) / 2.0,
                    "✕",
                    12.0 * scale,
                    600,
                    if forget_hover {
                        theme.bg
                    } else {
                        theme.chrome_fg.scale_rgb(0.5)
                    },
                );
            }
        }

        // Skip link, underlined to match the old splash's text-link style.
        let skip_hover = hover == Some(SplashHit::Skip);
        let skip_color = if skip_hover {
            theme.accent
        } else {
            theme.chrome_fg.scale_rgb(0.72)
        };
        renderer.draw_text(
            layout.skip.x + 4.0 * scale,
            layout.skip.y + 6.0 * scale,
            skip_label,
            12.0 * scale,
            500,
            skip_color,
        );
        renderer.fill_rect(
            DrawRect::new(
                layout.skip.x + 4.0 * scale,
                layout.skip.y + 6.0 * scale + 12.0 * scale * 1.35,
                skip_w,
                1.0 * scale,
            ),
            if skip_hover {
                theme.accent
            } else {
                theme.border
            },
        );

        if self.splash_drag_over {
            let msg = "Drop to continue";
            let tw = renderer.text_width(msg, 14.0 * scale, 700);
            let bw = tw + 36.0 * scale;
            let bh = 38.0 * scale;
            let bx = (w - bw) / 2.0;
            let by = (h - bh) / 2.0;
            renderer.fill_rect(DrawRect::new(bx, by, bw, bh), theme.accent);
            renderer.draw_text(
                bx + (bw - tw) / 2.0,
                by + (bh - 14.0 * scale * 1.3) / 2.0,
                msg,
                14.0 * scale,
                700,
                theme.bg,
            );
        }
    }

    fn render_git_panel(&mut self, renderer: &mut Renderer<VkBackend>, theme: &Theme, scale: f32) {
        let lay = ui::git_panel_layout(
            self.width as f32,
            self.height as f32,
            scale,
            self.extra_bottom(),
        );
        let panel = lay.panel;
        renderer.fill_rect(
            DrawRect::new(panel.x, panel.y, panel.w, panel.h),
            theme.chrome_bg,
        );
        renderer.stroke_rect(
            DrawRect::new(panel.x, panel.y, panel.w, panel.h),
            theme.border,
            1.0 * scale,
        );

        let summary = self.git_active_summary().cloned();
        let details = self.git_detail_for_active().cloned();
        let selected_info = self.git_selected_commit_info();

        let title = match &summary {
            Some(s) => format!("Git  ·  {}", s.label()),
            None => "Git".to_string(),
        };
        let title = truncate_ui(renderer, &title, 14.0 * scale, 700, panel.w - 24.0 * scale);
        renderer.draw_text(
            panel.x + 12.0 * scale,
            panel.y + 8.0 * scale,
            &title,
            14.0 * scale,
            700,
            theme.chrome_fg,
        );

        // Message / status line.
        let (status, status_color) = if let Some(busy) = &self.git_busy {
            (format!("{busy}…"), theme.accent)
        } else if let Some((msg, is_error)) = &self.git_message {
            (
                msg.clone(),
                if *is_error {
                    Rgba::from_hex("#f38ba8")
                } else {
                    Rgba::from_hex("#a6e3a1")
                },
            )
        } else if self.git_tab == GitTab::History {
            if let Some((hash, subject)) = &selected_info {
                let short: String = hash.chars().take(7).collect();
                (
                    format!("{short} · {subject}"),
                    theme.chrome_fg.scale_rgb(0.78),
                )
            } else {
                (String::new(), theme.chrome_fg)
            }
        } else if let Some(s) = &summary {
            match &s.upstream {
                Some(up) => (
                    format!("upstream {up} · ↑{} ↓{}", s.ahead, s.behind),
                    theme.chrome_fg.scale_rgb(0.6),
                ),
                None => ("no upstream".to_string(), theme.chrome_fg.scale_rgb(0.55)),
            }
        } else {
            (
                "Not a git repository (or git is not installed)".to_string(),
                theme.chrome_fg.scale_rgb(0.65),
            )
        };
        if !status.is_empty() {
            let status = truncate_ui(renderer, &status, 11.5 * scale, 500, lay.message.w);
            renderer.draw_text(
                lay.message.x,
                lay.message.y,
                &status,
                11.5 * scale,
                500,
                status_color,
            );
        }
        renderer.fill_rect(
            DrawRect::new(
                panel.x + 10.0 * scale,
                panel.y + 44.0 * scale,
                panel.w - 20.0 * scale,
                1.0 * scale,
            ),
            theme.border,
        );

        // Toolbar.
        for (i, rect) in lay.toolbar.iter().enumerate() {
            let label = ui::GIT_TOOLBAR_LABELS[i];
            let busy_disabled = self.git_busy.is_some() && i < 3;
            let bg = if busy_disabled {
                theme.chrome_bg.scale_rgb(0.9)
            } else {
                theme.accent.with_alpha(0.12)
            };
            let fg = if busy_disabled {
                theme.chrome_fg.scale_rgb(0.45)
            } else {
                theme.chrome_fg
            };
            renderer.fill_rect(DrawRect::new(rect.x, rect.y, rect.w, rect.h), bg);
            renderer.stroke_rect(
                DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                theme.border,
                1.0 * scale,
            );
            let tw = renderer.text_width(label, 11.5 * scale, 600);
            renderer.draw_text(
                rect.x + ((rect.w - tw) / 2.0).max(2.0 * scale),
                rect.y + 5.0 * scale,
                label,
                11.5 * scale,
                600,
                fg,
            );
        }

        // Tabs.
        for (i, rect) in lay.tabs.iter().enumerate() {
            let active = matches!(
                (i, self.git_tab),
                (0, GitTab::Changes) | (1, GitTab::Branches) | (2, GitTab::History)
            );
            let label = ui::GIT_TAB_LABELS[i];
            if active {
                renderer.fill_rect(
                    DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                    theme.accent.with_alpha(0.22),
                );
                renderer.fill_rect(
                    DrawRect::new(rect.x, rect.y + rect.h - 2.0 * scale, rect.w, 2.0 * scale),
                    theme.accent,
                );
            } else {
                renderer.fill_rect(
                    DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                    theme.chrome_fg.with_alpha(0.05),
                );
            }
            let tw = renderer.text_width(label, 12.0 * scale, if active { 700 } else { 500 });
            renderer.draw_text(
                rect.x + ((rect.w - tw) / 2.0).max(2.0 * scale),
                rect.y + 4.0 * scale,
                label,
                12.0 * scale,
                if active { 700 } else { 500 },
                if active {
                    theme.accent
                } else {
                    theme.chrome_fg.scale_rgb(0.75)
                },
            );
        }

        let (total, row_h, visible) = self.git_tab_row_metrics(&lay);
        self.git_scroll = ui::clamp_list_scroll(self.git_scroll, total, visible);
        let content = lay.content;

        match self.git_tab {
            GitTab::Changes => {
                let rows = self.git_change_rows();
                if summary.is_none() {
                    renderer.draw_text(
                        content.x + 2.0 * scale,
                        content.y + 4.0 * scale,
                        "Not a git repository (or git is not installed)",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.65),
                    );
                } else if rows.is_empty() {
                    renderer.draw_text(
                        content.x + 2.0 * scale,
                        content.y + 4.0 * scale,
                        "Working tree clean",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.65),
                    );
                    if let Some(up) = summary.as_ref().and_then(|s| s.upstream.as_ref()) {
                        renderer.draw_text(
                            content.x + 2.0 * scale,
                            content.y + 24.0 * scale,
                            &format!("upstream: {up}"),
                            UI_PX * scale,
                            400,
                            theme.chrome_fg.scale_rgb(0.5),
                        );
                    }
                } else {
                    for (i, row) in rows.iter().enumerate().skip(self.git_scroll).take(visible) {
                        let ry = content.y + (i - self.git_scroll) as f32 * row_h;
                        match row {
                            GitChangeRow::Header { label } => {
                                renderer.fill_rect(
                                    DrawRect::new(content.x, ry, content.w, row_h - 1.0 * scale),
                                    theme.chrome_fg.with_alpha(0.06),
                                );
                                renderer.draw_text(
                                    content.x + 4.0 * scale,
                                    ry + 4.0 * scale,
                                    label,
                                    11.5 * scale,
                                    700,
                                    theme.accent,
                                );
                            }
                            GitChangeRow::File { path, badge, group } => {
                                let color = match badge {
                                    'A' => Rgba::from_hex("#a6e3a1"),
                                    'U' | '!' => Rgba::from_hex("#f38ba8"),
                                    'R' | 'C' => Rgba::from_hex("#89b4fa"),
                                    '?' => theme.chrome_fg.scale_rgb(0.6),
                                    _ => Rgba::from_hex("#f9e2af"),
                                };
                                let row_rect = Box2::new(
                                    content.x + 4.0 * scale,
                                    ry,
                                    (content.w - 8.0 * scale).max(0.0),
                                    (row_h - 2.0 * scale).max(0.0),
                                );
                                let (stage_rect, discard_rect) =
                                    ui::git_file_action_boxes(row_rect, scale);
                                renderer.draw_text(
                                    content.x + 4.0 * scale,
                                    ry + 3.0 * scale,
                                    &badge.to_string(),
                                    UI_PX * scale,
                                    700,
                                    color,
                                );
                                let path_w =
                                    (stage_rect.x - (content.x + 20.0 * scale) - 4.0 * scale)
                                        .max(20.0 * scale);
                                let shown = truncate_ui(renderer, path, UI_PX * scale, 400, path_w);
                                renderer.draw_text(
                                    content.x + 20.0 * scale,
                                    ry + 3.0 * scale,
                                    &shown,
                                    UI_PX * scale,
                                    400,
                                    theme.chrome_fg,
                                );
                                let stage_label = if *group == GitChangeGroup::Staged {
                                    "−"
                                } else {
                                    "+"
                                };
                                for (rect, label, fg) in [
                                    (stage_rect, stage_label, theme.accent),
                                    (discard_rect, "↺", Rgba::from_hex("#f38ba8")),
                                ] {
                                    renderer.fill_rect(
                                        DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                                        fg.with_alpha(0.12),
                                    );
                                    renderer.stroke_rect(
                                        DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                                        fg.with_alpha(0.4),
                                        1.0 * scale,
                                    );
                                    let tw = renderer.text_width(label, 12.0 * scale, 700);
                                    renderer.draw_text(
                                        rect.x + (rect.w - tw) / 2.0,
                                        rect.y + 1.0 * scale,
                                        label,
                                        12.0 * scale,
                                        700,
                                        fg,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            GitTab::Branches => {
                let rows = self.git_branch_rows();
                if details.is_none() {
                    renderer.draw_text(
                        content.x + 2.0 * scale,
                        content.y + 4.0 * scale,
                        "Not a git repository (or git is not installed)",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.65),
                    );
                } else if rows.is_empty() {
                    renderer.draw_text(
                        content.x + 2.0 * scale,
                        content.y + 4.0 * scale,
                        "No branches yet",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.65),
                    );
                } else {
                    for (i, row) in rows.iter().enumerate().skip(self.git_scroll).take(visible) {
                        let ry = content.y + (i - self.git_scroll) as f32 * row_h;
                        match row {
                            GitBranchRow::Header(label) => {
                                renderer.fill_rect(
                                    DrawRect::new(content.x, ry, content.w, row_h - 1.0 * scale),
                                    theme.chrome_fg.with_alpha(0.06),
                                );
                                renderer.draw_text(
                                    content.x + 4.0 * scale,
                                    ry + 4.0 * scale,
                                    label,
                                    11.5 * scale,
                                    700,
                                    theme.accent,
                                );
                            }
                            GitBranchRow::Local {
                                name,
                                upstream,
                                current,
                            } => {
                                if *current {
                                    renderer.fill_rect(
                                        DrawRect::new(
                                            content.x,
                                            ry,
                                            content.w,
                                            row_h - 2.0 * scale,
                                        ),
                                        theme.accent.with_alpha(0.16),
                                    );
                                }
                                let mark = if *current { "✓ " } else { "  " };
                                let fg = if *current {
                                    theme.accent
                                } else {
                                    theme.chrome_fg
                                };
                                let label = format!("{mark}{name}");
                                let label = truncate_ui(
                                    renderer,
                                    &label,
                                    UI_PX * scale,
                                    if *current { 700 } else { 400 },
                                    content.w - 12.0 * scale,
                                );
                                renderer.draw_text(
                                    content.x + 4.0 * scale,
                                    ry + 3.0 * scale,
                                    &label,
                                    UI_PX * scale,
                                    if *current { 700 } else { 400 },
                                    fg,
                                );
                                if let Some(up) = upstream {
                                    let uw = renderer.text_width(up, 10.5 * scale, 400);
                                    if uw < content.w * 0.42 {
                                        renderer.draw_text(
                                            content.x + content.w - uw - 4.0 * scale,
                                            ry + 4.0 * scale,
                                            up,
                                            10.5 * scale,
                                            400,
                                            theme.chrome_fg.scale_rgb(0.5),
                                        );
                                    }
                                }
                            }
                            GitBranchRow::Remote { name } => {
                                let label = truncate_ui(
                                    renderer,
                                    name,
                                    UI_PX * scale,
                                    400,
                                    content.w - 12.0 * scale,
                                );
                                renderer.draw_text(
                                    content.x + 18.0 * scale,
                                    ry + 3.0 * scale,
                                    &label,
                                    UI_PX * scale,
                                    400,
                                    theme.chrome_fg.scale_rgb(0.72),
                                );
                            }
                        }
                    }
                }
            }
            GitTab::History => match &details {
                None => {
                    renderer.draw_text(
                        content.x + 2.0 * scale,
                        content.y + 4.0 * scale,
                        "Not a git repository (or git is not installed)",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.65),
                    );
                }
                Some(details) if details.commits.is_empty() => {
                    renderer.draw_text(
                        content.x + 2.0 * scale,
                        content.y + 4.0 * scale,
                        "No commits yet",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.65),
                    );
                }
                Some(details) => {
                    let graph = gitgraph::layout(&details.commits);
                    let graph_w =
                        ((graph.lane_count as f32 * 11.0 + 12.0) * scale).min(content.w * 0.32);
                    let lane_w = if graph.lane_count > 0 {
                        ((graph_w - 12.0 * scale) / graph.lane_count as f32).max(2.0 * scale)
                    } else {
                        11.0 * scale
                    };
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let colors = [
                        "#89b4fa", "#a6e3a1", "#f9e2af", "#f5c2e7", "#94e2d5", "#fab387",
                        "#cba6f7", "#f38ba8",
                    ];
                    let lane_color = |c: usize| Rgba::from_hex(colors[c % colors.len()]);
                    let top = self.git_scroll as isize;
                    let bottom = top + visible as isize;
                    let thick = (1.5 * scale).max(1.0);
                    // Graph edges behind the commit rows.
                    for edge in &graph.edges {
                        let min_row = edge.from_row.min(edge.to_row) as isize;
                        let max_row = edge.from_row.max(edge.to_row) as isize;
                        if max_row < top || min_row >= bottom {
                            continue;
                        }
                        let y1 =
                            content.y + (edge.from_row as isize - top) as f32 * row_h + row_h / 2.0;
                        let y2 =
                            content.y + (edge.to_row as isize - top) as f32 * row_h + row_h / 2.0;
                        let ymin = y1.min(y2).max(content.y);
                        let ymax = y1.max(y2).min(content.y + content.h);
                        if ymax <= ymin {
                            continue;
                        }
                        let color = lane_color(edge.color).with_alpha(0.55);
                        let x1 = content.x + 7.0 * scale + edge.from_lane as f32 * lane_w;
                        let x2 = content.x + 7.0 * scale + edge.to_lane as f32 * lane_w;
                        renderer.fill_rect(
                            DrawRect::new(x1 - thick / 2.0, ymin, thick, ymax - ymin),
                            color,
                        );
                        if (x2 - x1).abs() > 0.5 {
                            renderer.fill_rect(
                                DrawRect::new(x2 - thick / 2.0, ymin, thick, ymax - ymin),
                                color,
                            );
                            if y2 >= content.y && y2 <= content.y + content.h {
                                let hx = x1.min(x2);
                                renderer.fill_rect(
                                    DrawRect::new(
                                        hx,
                                        y2 - thick / 2.0,
                                        (x2 - x1).abs() + thick,
                                        thick,
                                    ),
                                    color,
                                );
                            }
                        }
                    }
                    let text_x = content.x + graph_w;
                    let text_w = (content.x + content.w - text_x - 4.0 * scale).max(30.0 * scale);
                    for (i, commit) in details
                        .commits
                        .iter()
                        .enumerate()
                        .skip(self.git_scroll)
                        .take(visible)
                    {
                        let Some((_, grow)) = graph.by_hash.get(&commit.hash) else {
                            continue;
                        };
                        let ry = content.y + (i - self.git_scroll) as f32 * row_h;
                        let selected =
                            self.git_selected_commit.as_deref() == Some(commit.hash.as_str());
                        if selected {
                            renderer.fill_rect(
                                DrawRect::new(content.x, ry, content.w, row_h - 2.0 * scale),
                                theme.accent.with_alpha(0.18),
                            );
                        }
                        let cx = content.x + 7.0 * scale + grow.lane as f32 * lane_w;
                        let cy = ry + row_h / 2.0;
                        let dot = if selected { 7.0 * scale } else { 5.0 * scale };
                        renderer.fill_rect(
                            DrawRect::new(cx - dot / 2.0, cy - dot / 2.0 - 2.0 * scale, dot, dot),
                            lane_color(grow.color),
                        );
                        let subject = if commit.subject.is_empty() {
                            "(no subject)"
                        } else {
                            commit.subject.as_str()
                        };
                        let subject =
                            truncate_ui(renderer, subject, UI_PX * scale * 0.92, 500, text_w);
                        renderer.draw_text(
                            text_x,
                            ry + 3.0 * scale,
                            &subject,
                            UI_PX * scale * 0.92,
                            500,
                            theme.chrome_fg,
                        );
                        let mut meta = commit.short_hash.clone();
                        if !commit.refs.is_empty() {
                            meta.push_str(" · ");
                            meta.push_str(&commit.refs.join(", "));
                        }
                        meta.push_str(&format!(
                            " · {} · {}",
                            commit.author,
                            splash::time_ago((commit.time.max(0) as u64) * 1000, now_ms)
                        ));
                        let meta = truncate_ui(renderer, &meta, 10.5 * scale, 400, text_w);
                        renderer.draw_text(
                            text_x,
                            ry + 18.0 * scale,
                            &meta,
                            10.5 * scale,
                            400,
                            theme.chrome_fg.scale_rgb(0.58),
                        );
                    }
                }
            },
        }

        // Scrollbar.
        if total > visible && content.h > 0.0 {
            let track_w = 8.0 * scale;
            let track_x = content.x + content.w - track_w;
            renderer.fill_rect(
                DrawRect::new(track_x, content.y, track_w, content.h),
                theme.chrome_bg.with_alpha(0.6),
            );
            let thumb_h = (content.h * visible as f32 / total as f32)
                .max(20.0 * scale)
                .min(content.h);
            let max_scroll = total - visible;
            let frac = if max_scroll > 0 {
                self.git_scroll as f32 / max_scroll as f32
            } else {
                0.0
            };
            let thumb_y = content.y + (content.h - thumb_h) * frac.clamp(0.0, 1.0);
            renderer.fill_rect(
                DrawRect::new(track_x + 2.0 * scale, thumb_y, 4.0 * scale, thumb_h),
                theme.accent.with_alpha(0.7),
            );
        }

        // Footer.
        match self.git_tab {
            GitTab::Changes => {
                let hint = "Click +/− to stage/unstage · ↺ discards · scroll for more";
                let hint = truncate_ui(renderer, hint, 11.0 * scale, 400, lay.footer.w);
                renderer.draw_text(
                    lay.footer.x,
                    lay.footer.y + 3.0 * scale,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
            GitTab::Branches => {
                let add = ui::git_new_branch_box(lay.footer, scale);
                renderer.fill_rect(
                    DrawRect::new(add.x, add.y, add.w, add.h),
                    theme.accent.with_alpha(0.14),
                );
                renderer.stroke_rect(
                    DrawRect::new(add.x, add.y, add.w, add.h),
                    theme.accent.with_alpha(0.45),
                    1.0 * scale,
                );
                let label = "＋ New branch…";
                let tw = renderer.text_width(label, 11.5 * scale, 600);
                renderer.draw_text(
                    add.x + ((add.w - tw) / 2.0).max(2.0 * scale),
                    add.y + 3.0 * scale,
                    label,
                    11.5 * scale,
                    600,
                    theme.accent,
                );
                let hint = truncate_ui(
                    renderer,
                    "Click a branch to switch",
                    11.0 * scale,
                    400,
                    (lay.footer.w - add.w - 8.0 * scale).max(0.0),
                );
                renderer.draw_text(
                    add.x + add.w + 8.0 * scale,
                    lay.footer.y + 3.0 * scale,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
            GitTab::History => {
                if selected_info.is_some() {
                    let labels = ["Soft", "Mixed", "Hard", "Checkout"];
                    for (i, rect) in ui::git_footer_actions(lay.footer, scale, 4)
                        .iter()
                        .enumerate()
                    {
                        let danger = matches!(i, 2 | 3);
                        let fg = if danger {
                            Rgba::from_hex("#f38ba8")
                        } else {
                            theme.accent
                        };
                        renderer.fill_rect(
                            DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                            fg.with_alpha(0.13),
                        );
                        renderer.stroke_rect(
                            DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                            fg.with_alpha(0.4),
                            1.0 * scale,
                        );
                        let label = labels[i];
                        let tw = renderer.text_width(label, 11.5 * scale, 600);
                        renderer.draw_text(
                            rect.x + ((rect.w - tw) / 2.0).max(2.0 * scale),
                            rect.y + 3.0 * scale,
                            label,
                            11.5 * scale,
                            600,
                            fg,
                        );
                    }
                } else {
                    let hint = "Click a commit to select · then rollback or checkout below";
                    let hint = truncate_ui(renderer, hint, 11.0 * scale, 400, lay.footer.w);
                    renderer.draw_text(
                        lay.footer.x,
                        lay.footer.y + 3.0 * scale,
                        &hint,
                        11.0 * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.55),
                    );
                }
            }
        }
    }

    fn render_frame(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = window.inner_size();
        self.width = size.width;
        self.height = size.height;
        self.scale = window.scale_factor() as f32;
        if self.width == 0 || self.height == 0 {
            return;
        }
        let Some(surface) = self.surface else { return };
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };
        let theme = self.theme.clone();
        let mut draw_theme = theme.clone();
        draw_theme.bg = theme
            .bg
            .with_alpha(config::effective_bg_alpha(theme.bg.a, self.opacity));
        let scale = self.scale;
        let content = self.content_rect();
        let style = self.term_style();
        let metrics = renderer.cell_metrics(&style);
        let active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
        let rects: Vec<(PaneId, layout::Rect)> = self
            .tabs
            .get(active_tab)
            .map(|t| t.visible_rects(content))
            .unwrap_or_default();
        let dividers: Vec<(layout::Rect, Axis)> = self
            .tabs
            .get(active_tab)
            .map(|t| t.visible_dividers(content))
            .unwrap_or_default();
        let active_pane = self.tabs.get(active_tab).map(|t| t.active);
        let search_pane = self.search.as_ref().map(|s| s.pane);

        // Keep terminal grids and PTYs in sync with their pixel rectangles.
        self.pane_rects.clear();
        for (id, rect) in &rects {
            self.pane_rects.insert(*id, *rect);
            let cols = ((rect.w / metrics.width).floor() as usize).max(2);
            let rows = ((rect.h / metrics.height).floor() as usize).max(1);
            if let Some(p) = self.panes.get_mut(id) {
                if p.cols != cols || p.rows != rows {
                    p.cols = cols;
                    p.rows = rows;
                    p.term.resize(cols, rows);
                    p.session.resize(cols, rows);
                }
            }
        }

        renderer.begin(self.width, self.height);
        for (id, rect) in &rects {
            let Some(p) = self.panes.get_mut(id) else {
                continue;
            };
            let view = TerminalView {
                scroll_offset: p.scroll_offset,
                selection: p.selection,
                search: if search_pane == Some(*id) {
                    self.search.as_ref().and_then(|s| s.result.as_ref())
                } else {
                    None
                },
                focused: self.window_focused && active_pane == Some(*id),
                cursor_on: self.cursor_on,
                theme: Some(&draw_theme),
            };
            let draw_rect = DrawRect::new(rect.x, rect.y, rect.w, rect.h);
            let pane_metrics = renderer.draw_terminal_cached(
                &mut p.render_cache,
                &p.term,
                draw_rect,
                &style,
                &view,
            );
            let vis_rows = ((rect.h / pane_metrics.height).floor() as usize)
                .max(1)
                .min(p.term.rows());
            let sb = p.term.scrollback_len();
            for row in blocks::separator_rows(&p.block_marks, sb, p.scroll_offset.min(sb), vis_rows)
            {
                let y = rect.y + (row as f32 + 1.0) * pane_metrics.height - 1.0 * scale;
                renderer.fill_rect(
                    DrawRect::new(rect.x, y, (rect.w - 6.0).max(0.0), 1.0 * scale),
                    theme.accent.with_alpha(0.28),
                );
            }
            if let Some((hover_pane, start_line, end_line)) = self.hover_block {
                if hover_pane == *id {
                    let top_abs = sb - p.scroll_offset.min(sb);
                    let first = start_line.max(top_abs);
                    let last = end_line.min(top_abs + vis_rows.saturating_sub(1));
                    if first <= last {
                        let y = rect.y + (first - top_abs) as f32 * pane_metrics.height;
                        let h = (last - first + 1) as f32 * pane_metrics.height;
                        renderer.fill_rect(
                            DrawRect::new(rect.x, y, (rect.w - 6.0).max(0.0), h),
                            theme.accent.with_alpha(0.07),
                        );
                    }
                }
            }
        }
        for (rect, _) in &dividers {
            renderer.fill_rect(
                DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                theme.chrome_bg,
            );
        }

        // ---- left sidebar: agent drag sources + sessions ----
        if self.sidebar_visible() {
            let sb = ui::sidebar_box(self.height as f32, scale, self.extra_bottom());
            let sources = self.sidebar_sources();
            let lay = ui::sidebar_layout(sb, scale, sources.len());
            renderer.fill_rect(DrawRect::new(sb.x, sb.y, sb.w, sb.h), theme.chrome_bg);
            renderer.fill_rect(
                DrawRect::new(sb.x + sb.w - 1.0 * scale, sb.y, 1.0 * scale, sb.h),
                theme.border,
            );

            // Agent drag sources: default agent first, then configured agents.
            renderer.draw_text(
                sb.x + 12.0 * scale,
                sb.y + 6.0 * scale,
                "New session",
                14.0 * scale,
                700,
                theme.chrome_fg,
            );
            let agent_row_h = ui::SIDEBAR_AGENT_ROW_H * scale;
            let agent_visible = ((lay.agents.h / agent_row_h.max(1.0)).floor() as usize).max(1);
            self.agent_scroll = self
                .agent_scroll
                .min(sources.len().saturating_sub(agent_visible));
            let active_source = self
                .agent_drag
                .as_ref()
                .map(|d| d.source)
                .or_else(|| self.agent_press.as_ref().map(|(source, _)| *source));
            for (i, row) in sources
                .iter()
                .enumerate()
                .skip(self.agent_scroll)
                .take(agent_visible)
            {
                let ry = lay.agents.y + (i - self.agent_scroll) as f32 * agent_row_h;
                let is_active = active_source == Some(row.source);
                if is_active {
                    renderer.fill_rect(
                        DrawRect::new(
                            lay.agents.x + 2.0 * scale,
                            ry,
                            lay.agents.w - 4.0 * scale,
                            agent_row_h - 2.0 * scale,
                        ),
                        theme.accent.with_alpha(0.28),
                    );
                } else if row.is_default {
                    renderer.fill_rect(
                        DrawRect::new(
                            lay.agents.x + 2.0 * scale,
                            ry,
                            lay.agents.w - 4.0 * scale,
                            agent_row_h - 2.0 * scale,
                        ),
                        theme.accent.with_alpha(0.12),
                    );
                }
                let glyph = if row.is_default {
                    "★"
                } else if matches!(row.source, SidebarSource::Shell) {
                    "›"
                } else {
                    "◆"
                };
                let glyph_fg = if row.is_default {
                    theme.accent
                } else {
                    theme.chrome_fg.scale_rgb(0.6)
                };
                renderer.draw_text(
                    lay.agents.x + 8.0 * scale,
                    ry + 6.0 * scale,
                    glyph,
                    12.0 * scale,
                    700,
                    glyph_fg,
                );
                let reserve = if row.is_default { 54.0 * scale } else { 0.0 };
                let label = truncate_ui(
                    &mut renderer,
                    &row.label,
                    12.5 * scale,
                    if row.is_default { 700 } else { 500 },
                    (lay.agents.w - 30.0 * scale - reserve).max(0.0),
                );
                renderer.draw_text(
                    lay.agents.x + 24.0 * scale,
                    ry + 6.0 * scale,
                    &label,
                    12.5 * scale,
                    if row.is_default { 700 } else { 500 },
                    theme.chrome_fg,
                );
                if row.is_default {
                    let badge = "default";
                    let bw = renderer.text_width(badge, 10.0 * scale, 600);
                    renderer.draw_text(
                        lay.agents.x + lay.agents.w - bw - 8.0 * scale,
                        ry + 8.0 * scale,
                        badge,
                        10.0 * scale,
                        600,
                        theme.accent,
                    );
                }
            }

            // Divider and sessions section header.
            renderer.fill_rect(
                DrawRect::new(
                    sb.x + 8.0 * scale,
                    lay.sessions_title_y - 5.0 * scale,
                    (sb.w - 16.0 * scale).max(0.0),
                    1.0 * scale,
                ),
                theme.border,
            );
            renderer.draw_text(
                lay.sessions.x + 8.0 * scale,
                lay.sessions_title_y,
                "Sessions",
                13.0 * scale,
                700,
                theme.chrome_fg,
            );
            let ws = format!("WS {}/{}", self.active_workspace + 1, WORKSPACE_SLOTS);
            let wsw = renderer.text_width(&ws, 11.0 * scale, 600);
            renderer.draw_text(
                lay.sessions.x + lay.sessions.w - wsw - 6.0 * scale,
                lay.sessions_title_y + 1.0 * scale,
                &ws,
                11.0 * scale,
                600,
                theme.accent,
            );

            let rows = self.sidebar_rows();
            let row_h = ui::SIDEBAR_ROW_H * scale;
            let visible = ((lay.sessions.h / row_h.max(1.0)).floor() as usize).max(1);
            self.sidebar_scroll = self.sidebar_scroll.min(rows.len().saturating_sub(visible));
            if rows.is_empty() {
                renderer.draw_text(
                    lay.sessions.x + 8.0 * scale,
                    lay.sessions.y + 6.0 * scale,
                    "(no sessions)",
                    12.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.6),
                );
            }
            for (i, row) in rows
                .iter()
                .enumerate()
                .skip(self.sidebar_scroll)
                .take(visible)
            {
                let ry = lay.sessions.y + (i - self.sidebar_scroll) as f32 * row_h;
                if row.active {
                    renderer.fill_rect(
                        DrawRect::new(lay.sessions.x, ry, lay.sessions.w, row_h - 2.0 * scale),
                        theme.accent.with_alpha(0.22),
                    );
                }
                let prefix = if row.active { "▸ " } else { "  " };
                let title = format!("{prefix}{}", row.title);
                let fg = if row.exited {
                    theme.chrome_fg.scale_rgb(0.55)
                } else {
                    theme.chrome_fg
                };
                let title_y = if row.worktree_badge.is_some() {
                    ry + 3.0 * scale
                } else {
                    ry + 6.0 * scale
                };
                let title = truncate_ui(
                    &mut renderer,
                    &title,
                    12.5 * scale,
                    if row.active { 700 } else { 500 },
                    lay.sessions.w - 104.0 * scale,
                );
                renderer.draw_text(
                    lay.sessions.x + 8.0 * scale,
                    title_y,
                    &title,
                    12.5 * scale,
                    if row.active { 700 } else { 500 },
                    fg,
                );
                if row.activity {
                    renderer.draw_text(
                        lay.sessions.x + lay.sessions.w - 20.0 * scale,
                        ry + 6.0 * scale,
                        "●",
                        10.0 * scale,
                        700,
                        theme.accent,
                    );
                }
                let state_color = match row.state {
                    AgentState::Working => theme.accent,
                    AgentState::Waiting => theme.palette[1],
                    AgentState::Starting => theme.chrome_fg.scale_rgb(0.7),
                    AgentState::Idle | AgentState::Exited => theme.chrome_fg.scale_rgb(0.45),
                };
                let state_text = row.state.label();
                let state_w = renderer.text_width(state_text, 10.5 * scale, 600);
                let right_edge = lay.sessions.x + lay.sessions.w
                    - 22.0 * scale
                    - if row.activity { 8.0 * scale } else { 0.0 };
                renderer.draw_text(
                    right_edge - state_w,
                    ry + 8.0 * scale,
                    state_text,
                    10.5 * scale,
                    600,
                    state_color,
                );
                let detail_w = renderer.text_width(&row.detail, 10.5 * scale, 400);
                renderer.draw_text(
                    right_edge - state_w - detail_w - 6.0 * scale,
                    ry + 8.0 * scale,
                    &row.detail,
                    10.5 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.5),
                );
                if let Some(badge) = &row.worktree_badge {
                    let color = if row.worktree_dirty {
                        Rgba::from_hex("#f9e2af")
                    } else {
                        theme.accent.with_alpha(0.85)
                    };
                    let badge = truncate_ui(
                        &mut renderer,
                        badge,
                        10.5 * scale,
                        600,
                        lay.sessions.w - 24.0 * scale,
                    );
                    renderer.draw_text(
                        lay.sessions.x + 12.0 * scale,
                        ry + 16.0 * scale,
                        &badge,
                        10.5 * scale,
                        600,
                        color,
                    );
                }
            }

            let hints = [
                "Drag an agent into the workspace",
                "Ctrl+Shift+L  pin sidebar",
                "Ctrl+Shift+T  new tab",
                "Ctrl+Shift+P  commands",
                "Ctrl+Shift+F  find",
            ];
            for (i, hint) in hints.iter().enumerate() {
                renderer.draw_text(
                    sb.x + 12.0 * scale,
                    lay.footer_y + i as f32 * 16.0 * scale,
                    hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
        }

        // ---- agent drag preview overlay ----
        if let Some(drag) = self.agent_drag.as_ref() {
            let (px, py) = drag.pointer;
            if let Some(target) = self.agent_drop_target(px, py) {
                let r = target.preview;
                renderer.fill_rect(
                    DrawRect::new(r.x, r.y, r.w, r.h),
                    theme.accent.with_alpha(0.18),
                );
                renderer.stroke_rect(DrawRect::new(r.x, r.y, r.w, r.h), theme.accent, 2.0 * scale);
                let direction = match (target.axis, target.before) {
                    (Axis::Horizontal, true) => "Split left",
                    (Axis::Horizontal, false) => "Split right",
                    (Axis::Vertical, true) => "Split up",
                    (Axis::Vertical, false) => "Split down",
                };
                let label = format!("{direction} · {:.0} × {:.0} px", r.w, r.h);
                let label = truncate_ui(
                    &mut renderer,
                    &label,
                    12.0 * scale,
                    700,
                    (r.w - 28.0 * scale).max(0.0),
                );
                let lw = renderer.text_width(&label, 12.0 * scale, 700);
                let bx = r.x + 8.0 * scale;
                let by = r.y + 8.0 * scale;
                renderer.fill_rect(
                    DrawRect::new(
                        bx - 6.0 * scale,
                        by - 4.0 * scale,
                        lw + 12.0 * scale,
                        24.0 * scale,
                    ),
                    theme.chrome_bg.with_alpha(0.94),
                );
                renderer.stroke_rect(
                    DrawRect::new(
                        bx - 6.0 * scale,
                        by - 4.0 * scale,
                        lw + 12.0 * scale,
                        24.0 * scale,
                    ),
                    theme.accent,
                    1.0 * scale,
                );
                renderer.draw_text(
                    bx,
                    by + 1.0 * scale,
                    &label,
                    12.0 * scale,
                    700,
                    theme.accent,
                );
            }
            let label = format!("+ {}", self.source_label(drag.source));
            let tw = renderer.text_width(&label, 12.5 * scale, 600);
            let bw = tw + 20.0 * scale;
            let bh = 26.0 * scale;
            let gx =
                ((px + 14.0 * scale).min(self.width as f32 - bw - 4.0 * scale)).max(4.0 * scale);
            let gy =
                ((py + 14.0 * scale).min(self.height as f32 - bh - 4.0 * scale)).max(4.0 * scale);
            renderer.fill_rect(DrawRect::new(gx, gy, bw, bh), theme.chrome_bg);
            renderer.stroke_rect(DrawRect::new(gx, gy, bw, bh), theme.accent, 1.0 * scale);
            renderer.draw_text(
                gx + 10.0 * scale,
                gy + 5.0 * scale,
                &label,
                12.5 * scale,
                600,
                theme.chrome_fg,
            );
        }

        // ---- file explorer ----
        if self.files_open {
            let panel = ui::files_panel_box(
                self.width as f32,
                self.height as f32,
                scale,
                self.extra_bottom(),
                self.sidebar_inset(),
            );
            renderer.fill_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.chrome_bg,
            );
            renderer.stroke_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.border,
                1.0 * scale,
            );
            let dir_text = self
                .files_dir
                .as_deref()
                .map(|d| files::display_path(d, dirs::home_dir().as_deref()))
                .unwrap_or_default();
            let title = truncate_ui(
                &mut renderer,
                &dir_text,
                UI_PX * scale,
                700,
                panel.w - 24.0 * scale,
            );
            renderer.draw_text(
                panel.x + 12.0 * scale,
                panel.y + 10.0 * scale,
                &title,
                UI_PX * scale,
                700,
                theme.chrome_fg,
            );
            renderer.fill_rect(
                DrawRect::new(
                    panel.x + 10.0 * scale,
                    panel.y + 34.0 * scale,
                    panel.w - 20.0 * scale,
                    1.0 * scale,
                ),
                theme.border,
            );
            let row_h = 22.0 * scale;
            let list_y = panel.y + 44.0 * scale;
            let list_h = (panel.h - 52.0 * scale).max(0.0);
            let visible = ((list_h / row_h).floor() as usize).max(1);
            self.files_scroll = ui::palette_scroll(
                self.files_selected,
                self.files_entries.len(),
                visible,
                self.files_scroll,
            );
            if let Some(err) = &self.files_error {
                let msg = format!("Cannot read directory: {err}");
                let msg = truncate_ui(
                    &mut renderer,
                    &msg,
                    UI_PX * scale,
                    400,
                    panel.w - 24.0 * scale,
                );
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    list_y,
                    &msg,
                    UI_PX * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.7),
                );
            } else if self.files_entries.is_empty() {
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    list_y,
                    "(empty directory)",
                    UI_PX * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.6),
                );
            }
            for (i, entry) in self
                .files_entries
                .iter()
                .enumerate()
                .skip(self.files_scroll)
                .take(visible)
            {
                let ry = list_y + (i - self.files_scroll) as f32 * row_h;
                let selected = i == self.files_selected;
                if selected {
                    renderer.fill_rect(
                        DrawRect::new(
                            panel.x + 6.0 * scale,
                            ry,
                            panel.w - 12.0 * scale,
                            row_h - 2.0 * scale,
                        ),
                        theme.accent.with_alpha(0.22),
                    );
                }
                let label = if entry.is_dir {
                    format!("{}/", entry.name)
                } else {
                    entry.name.clone()
                };
                let fg = if entry.is_dir {
                    theme.accent
                } else {
                    theme.chrome_fg.scale_rgb(0.9)
                };
                let label = truncate_ui(
                    &mut renderer,
                    &label,
                    UI_PX * scale,
                    if entry.is_dir { 700 } else { 400 },
                    panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    panel.x + 14.0 * scale,
                    ry + 4.0 * scale,
                    &label,
                    UI_PX * scale,
                    if entry.is_dir { 700 } else { 400 },
                    fg,
                );
            }
            let hint = "Enter open · Backspace up · Esc close";
            renderer.draw_text(
                panel.x + 12.0 * scale,
                panel.y + panel.h - 20.0 * scale,
                hint,
                11.0 * scale,
                400,
                theme.chrome_fg.scale_rgb(0.55),
            );
        }

        // ---- tab bar ----
        let bar = self.tab_bar_box();
        renderer.fill_rect(DrawRect::new(bar.x, bar.y, bar.w, bar.h), theme.chrome_bg);
        let titles: Vec<String> = self.tabs.iter().map(|t| self.tab_title(t)).collect();
        let widths: Vec<f32> = titles
            .iter()
            .map(|t| renderer.text_width(t, UI_PX * scale, 500))
            .collect();
        let (tab_rects, plus_rect) = ui::tab_layout(&widths, bar);
        for (i, tab_rect) in tab_rects.iter().enumerate() {
            let active = i == active_tab;
            if active {
                renderer.fill_rect(
                    DrawRect::new(tab_rect.x, tab_rect.y, tab_rect.w, tab_rect.h),
                    theme.bg,
                );
                renderer.fill_rect(
                    DrawRect::new(
                        tab_rect.x,
                        tab_rect.y + tab_rect.h - 2.0 * scale,
                        tab_rect.w,
                        2.0 * scale,
                    ),
                    theme.accent,
                );
            }
            let fg = if active {
                theme.chrome_fg
            } else {
                theme.chrome_fg.scale_rgb(0.72)
            };
            let max_w = tab_rect.w - 34.0 * scale;
            let weight = if active { 700 } else { 500 };
            let label = truncate_ui(&mut renderer, &titles[i], UI_PX * scale, weight, max_w);
            let ty = tab_rect.y + (tab_rect.h - UI_PX * scale * 1.25) / 2.0;
            renderer.draw_text(
                tab_rect.x + 10.0 * scale,
                ty,
                &label,
                UI_PX * scale,
                weight,
                fg,
            );
            let close = ui::tab_close_rect(*tab_rect, scale);
            let close_fg = theme.chrome_fg.scale_rgb(if active { 0.8 } else { 0.55 });
            let x_label = "×";
            let xw = renderer.text_width(x_label, UI_PX * scale, 500);
            renderer.draw_text(
                close.x + (close.w - xw) / 2.0,
                close.y + (close.h - UI_PX * scale * 1.25) / 2.0,
                x_label,
                UI_PX * scale,
                500,
                close_fg,
            );
            let has_activity = !active
                && self
                    .tabs
                    .get(i)
                    .map(|t| {
                        t.layout
                            .panes()
                            .iter()
                            .any(|id| self.panes.get(id).map(|p| p.has_activity).unwrap_or(false))
                    })
                    .unwrap_or(false);
            if has_activity {
                renderer.draw_text(
                    close.x - 12.0 * scale,
                    ty,
                    "●",
                    UI_PX * scale * 0.8,
                    700,
                    theme.accent,
                );
            }
        }
        let plus_fg = theme.chrome_fg.scale_rgb(0.85);
        let plus_label = "+";
        let plus_w = renderer.text_width(plus_label, UI_PX * scale * 1.3, 400);
        renderer.fill_rect(
            DrawRect::new(plus_rect.x, plus_rect.y, plus_rect.w, plus_rect.h),
            theme.chrome_bg.scale_rgb(1.12),
        );
        renderer.draw_text(
            plus_rect.x + (plus_rect.w - plus_w) / 2.0,
            plus_rect.y + (plus_rect.h - UI_PX * scale * 1.3 * 1.25) / 2.0,
            plus_label,
            UI_PX * scale * 1.3,
            400,
            plus_fg,
        );
        let theme_label = format!("{}  ·  Ctrl+Shift+P", theme.name);
        let theme_w = renderer.text_width(&theme_label, UI_PX * scale, 400);
        if plus_rect.x + plus_rect.w + theme_w + 24.0 * scale < bar.w {
            renderer.draw_text(
                bar.x + bar.w - theme_w - 12.0 * scale,
                bar.y + (bar.h - UI_PX * scale * 1.25) / 2.0,
                &theme_label,
                UI_PX * scale,
                400,
                theme.chrome_fg.scale_rgb(0.7),
            );
        }

        // ---- special-keys bar ----
        let status = Box2::new(
            0.0,
            self.height as f32 - (ui::STATUS_BAR * scale + self.extra_bottom()),
            self.width as f32,
            ui::STATUS_BAR * scale,
        );
        if self.special_keys_open {
            let area = Box2::new(
                0.0,
                status.y - ui::SPECIAL_BAR * scale,
                self.width as f32,
                ui::SPECIAL_BAR * scale,
            );
            renderer.fill_rect(
                DrawRect::new(area.x, area.y, area.w, area.h),
                theme.chrome_bg,
            );
            renderer.fill_rect(
                DrawRect::new(area.x, area.y, area.w, 1.0 * scale),
                theme.border,
            );
            let tw: Vec<f32> = SPECIAL_KEYS
                .iter()
                .map(|(label, _)| renderer.text_width(label, 12.0 * scale, 500))
                .collect();
            let rects = ui::special_keys_layout(area, &tw, scale);
            for (i, (label, _)) in SPECIAL_KEYS.iter().enumerate() {
                let Some(r) = rects.get(i) else { continue };
                if r.x + r.w > area.x + area.w {
                    continue;
                }
                renderer.fill_rect(DrawRect::new(r.x, r.y, r.w, r.h), theme.border);
                let lw = renderer.text_width(label, 12.0 * scale, 500);
                renderer.draw_text(
                    r.x + (r.w - lw) / 2.0,
                    r.y + (r.h - 12.0 * scale * 1.25) / 2.0,
                    label,
                    12.0 * scale,
                    500,
                    theme.chrome_fg,
                );
            }
        }

        // ---- status bar ----
        renderer.fill_rect(
            DrawRect::new(status.x, status.y, status.w, status.h),
            theme.chrome_bg,
        );
        let info = renderer.rhi().device_info();
        let mut left = format!("VULKAN · {}", info.name);
        if info.software {
            left.push_str(" · SOFTWARE");
        }
        left.push_str(&format!(
            " · WS {}/{}",
            self.active_workspace + 1,
            WORKSPACE_SLOTS
        ));
        if self.broadcast {
            left.push_str(" · BROADCAST");
        }
        let spx = 12.0 * scale;
        let sy = status.y + (status.h - spx * 1.25) / 2.0;
        renderer.draw_text(
            10.0 * scale,
            sy,
            &left,
            spx,
            500,
            if info.software || self.broadcast {
                theme.accent
            } else {
                theme.chrome_fg.scale_rgb(0.85)
            },
        );
        let right = match active_pane.and_then(|id| self.panes.get(&id).map(|p| (id, p))) {
            Some((_, p)) => {
                let c = p.term.cursor();
                format!(
                    "Ln {}, Col {}  ·  {}×{}  ·  {}%",
                    c.row + 1,
                    c.col + 1,
                    p.cols,
                    p.rows,
                    (self.zoom * 100.0).round() as i32
                )
            }
            None => String::new(),
        };
        let right_w = renderer.text_width(&right, spx, 400);
        renderer.draw_text(
            status.w - right_w - 10.0 * scale,
            sy,
            &right,
            spx,
            400,
            theme.chrome_fg.scale_rgb(0.85),
        );
        let left_w = renderer.text_width(&left, spx, 500);
        let mut used = left_w + 10.0 * scale;
        if let Some(pane) = active_pane {
            if let Some((_, Some(summary))) = self.git.get(&pane) {
                let label = truncate_ui(
                    &mut renderer,
                    &format!("git: {}", summary.label()),
                    spx,
                    500,
                    (status.w * 0.3).max(60.0),
                );
                let gw = renderer.text_width(&label, spx, 500);
                used += 16.0 * scale;
                renderer.draw_text(used, sy, &label, spx, 500, theme.accent);
                used += gw;
            }
        }
        let hint: Option<String> = match (&self.toast, &self.hover_link) {
            (Some((text, at)), _) if at.elapsed() < Duration::from_secs(3) => Some(text.clone()),
            (_, Some(url)) => Some(format!("Ctrl+click to open {url}")),
            _ => None,
        };
        if let Some(hint) = hint {
            let avail = status.w - right_w - used - 40.0 * scale;
            if avail > 80.0 * scale {
                let hint = truncate_ui(&mut renderer, &hint, spx, 500, avail);
                renderer.draw_text(used + 20.0 * scale, sy, &hint, spx, 500, theme.accent);
            }
        }

        // ---- exited banner on the active pane ----
        if let Some(id) = active_pane {
            if let Some(p) = self.panes.get(&id) {
                if let Some(code) = p.exited {
                    if let Some(rect) = self.pane_rects.get(&id) {
                        let msg =
                            format!("Process exited with code {code} — press Enter to restart");
                        let w = renderer.text_width(&msg, 14.0 * scale, 500);
                        let bx = rect.x + (rect.w - w - 24.0 * scale) / 2.0;
                        let by = rect.y + rect.h - 44.0 * scale;
                        renderer.fill_rect(
                            DrawRect::new(bx, by, w + 24.0 * scale, 30.0 * scale),
                            theme.chrome_bg,
                        );
                        renderer.stroke_rect(
                            DrawRect::new(bx, by, w + 24.0 * scale, 30.0 * scale),
                            theme.accent,
                            1.0 * scale,
                        );
                        renderer.draw_text(
                            bx + 12.0 * scale,
                            by + 6.0 * scale,
                            &msg,
                            14.0 * scale,
                            500,
                            theme.chrome_fg,
                        );
                    }
                }
            }
        }

        // ---- search bar ----
        if let Some(ui) = self.search.as_ref() {
            let bar = ui::search_bar(self.width as f32, ui::TOP_BAR * scale);
            renderer.fill_rect(DrawRect::new(bar.x, bar.y, bar.w, bar.h), theme.chrome_bg);
            renderer.stroke_rect(
                DrawRect::new(bar.x, bar.y, bar.w, bar.h),
                if ui.error.is_some() {
                    Rgba::from_hex("#f38ba8")
                } else {
                    theme.accent
                },
                1.0 * scale,
            );
            let text = if ui.query.is_empty() {
                "Find…".to_string()
            } else {
                ui.query.clone()
            };
            let fg = if ui.query.is_empty() {
                theme.chrome_fg.scale_rgb(0.6)
            } else {
                theme.chrome_fg
            };
            renderer.draw_text(
                bar.x + 10.0 * scale,
                bar.y + 6.0 * scale,
                &text,
                UI_PX * scale,
                500,
                fg,
            );
            let counter = if let Some(err) = &ui.error {
                err.clone()
            } else if let Some(result) = &ui.result {
                let (n, total) = result.position();
                format!("{n}/{total}")
            } else {
                String::new()
            };
            let cw = renderer.text_width(&counter, UI_PX * scale, 500);
            renderer.draw_text(
                bar.x + bar.w - cw - 10.0 * scale,
                bar.y + 6.0 * scale,
                &counter,
                UI_PX * scale,
                500,
                theme.accent,
            );
            // Toggle indicators: "Aa" = case sensitive, ".*" = regex, "\\b" = whole word.
            let mut chip_x = bar.x + bar.w - cw - 18.0 * scale;
            for (label, on) in [
                (".*", ui.regex),
                ("Aa", ui.case_sensitive),
                ("\\b", ui.whole_word),
            ] {
                let w = renderer.text_width(label, UI_PX * scale * 0.9, 600);
                chip_x -= w;
                let fg = if on {
                    theme.accent
                } else {
                    theme.chrome_fg.scale_rgb(0.4)
                };
                renderer.draw_text(
                    chip_x,
                    bar.y + 7.0 * scale,
                    label,
                    UI_PX * scale * 0.9,
                    600,
                    fg,
                );
                chip_x -= 8.0 * scale;
            }
        }

        // ---- command palette ----
        if let Some(p) = self.palette.as_ref() {
            renderer.fill_rect(
                DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32),
                Rgba::new(0.0, 0.0, 0.0, 0.45),
            );
            let (panel, input, list) =
                ui::palette_panel(self.width as f32, self.height as f32, p.items.len());
            renderer.fill_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.chrome_bg,
            );
            renderer.stroke_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.accent,
                1.0 * scale,
            );
            let q = if p.query.is_empty() {
                "Type a command…".to_string()
            } else {
                p.query.clone()
            };
            renderer.draw_text(
                input.x + 6.0 * scale,
                input.y + 4.0 * scale,
                &q,
                15.0 * scale,
                500,
                if p.query.is_empty() {
                    theme.chrome_fg.scale_rgb(0.55)
                } else {
                    theme.chrome_fg
                },
            );
            renderer.fill_rect(
                DrawRect::new(
                    panel.x + 10.0 * scale,
                    panel.y + 34.0 * scale,
                    panel.w - 20.0 * scale,
                    1.0 * scale,
                ),
                theme.border,
            );
            let row_h = 28.0 * scale;
            let visible = ((list.h / row_h).floor() as usize).max(1);
            if p.items.is_empty() {
                renderer.draw_text(
                    list.x + 8.0 * scale,
                    list.y + 6.0 * scale,
                    "No matching commands",
                    UI_PX * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.6),
                );
            }
            for (row, entry) in p.items.iter().enumerate().skip(p.scroll).take(visible) {
                let ry = list.y + (row - p.scroll) as f32 * row_h;
                let selected = row == p.selected;
                if selected {
                    renderer.fill_rect(
                        DrawRect::new(list.x, ry, list.w, row_h - 2.0 * scale),
                        theme.accent.with_alpha(0.25),
                    );
                }
                let label = entry.label().to_string();
                let shortcut = entry.shortcut().to_string();
                renderer.draw_text(
                    list.x + 10.0 * scale,
                    ry + 5.0 * scale,
                    &label,
                    UI_PX * scale,
                    if selected { 700 } else { 500 },
                    theme.chrome_fg,
                );
                if !shortcut.is_empty() {
                    let sw = renderer.text_width(&shortcut, UI_PX * scale, 400);
                    renderer.draw_text(
                        list.x + list.w - sw - 10.0 * scale,
                        ry + 5.0 * scale,
                        &shortcut,
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.65),
                    );
                }
            }
        }

        // ---- git panel ----
        if self.git_panel_open {
            self.render_git_panel(&mut renderer, &theme, scale);
        }

        // ---- worktree review panel ----
        if self.worktree_panel_open {
            let target = self.worktree_panel_pane.or(active_pane);
            let still_valid = target
                .and_then(|id| self.panes.get(&id))
                .map(|p| p.worktree.is_some())
                .unwrap_or(false);
            if !still_valid {
                self.worktree_panel_open = false;
                self.worktree_panel_pane = None;
            } else if let Some(pane) = target {
                let panel = ui::git_panel_box(
                    self.width as f32,
                    self.height as f32,
                    scale,
                    self.extra_bottom(),
                );
                renderer.fill_rect(
                    DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                    theme.chrome_bg,
                );
                renderer.stroke_rect(
                    DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                    theme.accent.with_alpha(0.7),
                    1.0 * scale,
                );
                let p = self.panes.get(&pane);
                let wt_path = p.and_then(|p| p.worktree.clone()).unwrap_or_default();
                let kept = p.map(|p| p.worktree_kept).unwrap_or(false);
                let status = self.worktree_status.get(&pane).cloned();
                let name = wt_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("worktree")
                    .to_string();
                let title = format!("Worktree · {name}");
                let title = truncate_ui(
                    &mut renderer,
                    &title,
                    14.0 * scale,
                    700,
                    panel.w - 24.0 * scale,
                );
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    panel.y + 10.0 * scale,
                    &title,
                    14.0 * scale,
                    700,
                    theme.chrome_fg,
                );
                let subtitle = match &status {
                    Some(s) if s.stale => {
                        "stale · directory missing or git metadata broken".to_string()
                    }
                    Some(s) => format!(
                        "{}{} · {}",
                        s.stats_label(),
                        if s.commits > 0 && !s.stats_label().contains('↑') {
                            format!(" · {} commits", s.commits)
                        } else {
                            String::new()
                        },
                        if kept || s.kept {
                            "kept"
                        } else if s.dirty {
                            "dirty"
                        } else {
                            "clean"
                        }
                    ),
                    None => "loading…".to_string(),
                };
                let subtitle = truncate_ui(
                    &mut renderer,
                    &subtitle,
                    11.5 * scale,
                    500,
                    panel.w - 24.0 * scale,
                );
                let sub_color = if status.as_ref().map(|s| s.dirty || s.stale).unwrap_or(false) {
                    Rgba::from_hex("#f9e2af")
                } else {
                    theme.chrome_fg.scale_rgb(0.65)
                };
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    panel.y + 29.0 * scale,
                    &subtitle,
                    11.5 * scale,
                    500,
                    sub_color,
                );
                renderer.fill_rect(
                    DrawRect::new(
                        panel.x + 10.0 * scale,
                        panel.y + 48.0 * scale,
                        panel.w - 20.0 * scale,
                        1.0 * scale,
                    ),
                    theme.border,
                );
                let repo_line = status
                    .as_ref()
                    .map(|s| format!("main: {}", s.repo.display()))
                    .unwrap_or_default();
                if !repo_line.is_empty() {
                    let repo_line = truncate_ui(
                        &mut renderer,
                        &repo_line,
                        10.5 * scale,
                        400,
                        panel.w - 24.0 * scale,
                    );
                    renderer.draw_text(
                        panel.x + 12.0 * scale,
                        panel.y + 55.0 * scale,
                        &repo_line,
                        10.5 * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.5),
                    );
                }
                let list_y = panel.y + 73.0 * scale;
                let buttons_y = panel.y + panel.h - 54.0 * scale;
                let list_h = (buttons_y - 8.0 * scale - list_y).max(0.0);
                let row_h = 20.0 * scale;
                let visible = ((list_h / row_h.max(1.0)).floor() as usize).max(1);
                match &status {
                    Some(s) if s.stale => {
                        let msg =
                            "This worktree is stale. Remove it to clean up the leftover directory.";
                        let msg = truncate_ui(
                            &mut renderer,
                            msg,
                            UI_PX * scale,
                            400,
                            panel.w - 24.0 * scale,
                        );
                        renderer.draw_text(
                            panel.x + 12.0 * scale,
                            list_y,
                            &msg,
                            UI_PX * scale,
                            400,
                            theme.chrome_fg.scale_rgb(0.65),
                        );
                    }
                    Some(s) if s.files.is_empty() => {
                        let msg = if s.commits > 0 {
                            format!("Clean working tree · {} commit(s) ahead of main", s.commits)
                        } else {
                            "Working tree clean".to_string()
                        };
                        let msg = truncate_ui(
                            &mut renderer,
                            &msg,
                            UI_PX * scale,
                            400,
                            panel.w - 24.0 * scale,
                        );
                        renderer.draw_text(
                            panel.x + 12.0 * scale,
                            list_y,
                            &msg,
                            UI_PX * scale,
                            400,
                            theme.chrome_fg.scale_rgb(0.65),
                        );
                    }
                    Some(s) => {
                        let total = s.files.len();
                        let max_scroll = total.saturating_sub(visible);
                        self.worktree_scroll = self.worktree_scroll.min(max_scroll);
                        for (row, file) in s
                            .files
                            .iter()
                            .enumerate()
                            .skip(self.worktree_scroll)
                            .take(visible)
                        {
                            let ry = list_y + (row - self.worktree_scroll) as f32 * row_h;
                            let color = match file.status.as_str() {
                                "?" => theme.chrome_fg.scale_rgb(0.6),
                                "U" => Rgba::from_hex("#f38ba8"),
                                "R" => Rgba::from_hex("#89b4fa"),
                                "A" => Rgba::from_hex("#a6e3a1"),
                                _ => Rgba::from_hex("#f9e2af"),
                            };
                            renderer.draw_text(
                                panel.x + 12.0 * scale,
                                ry,
                                &file.status,
                                UI_PX * scale,
                                700,
                                color,
                            );
                            let stats = format!("+{} -{}", file.insertions, file.deletions);
                            let stats_w = renderer.text_width(&stats, 10.5 * scale, 500);
                            renderer.draw_text(
                                panel.x + panel.w - stats_w - 12.0 * scale,
                                ry + 1.0 * scale,
                                &stats,
                                10.5 * scale,
                                500,
                                theme.chrome_fg.scale_rgb(0.55),
                            );
                            let path = truncate_ui(
                                &mut renderer,
                                &file.path,
                                UI_PX * scale,
                                400,
                                panel.w - 56.0 * scale - stats_w,
                            );
                            renderer.draw_text(
                                panel.x + 28.0 * scale,
                                ry,
                                &path,
                                UI_PX * scale,
                                400,
                                theme.chrome_fg,
                            );
                        }
                        if total > visible {
                            let more = format!("… {} more (scroll)", total - visible);
                            renderer.draw_text(
                                panel.x + 12.0 * scale,
                                buttons_y - 16.0 * scale,
                                &more,
                                10.5 * scale,
                                400,
                                theme.chrome_fg.scale_rgb(0.55),
                            );
                        }
                    }
                    None => {
                        renderer.draw_text(
                            panel.x + 12.0 * scale,
                            list_y,
                            "Reading worktree…",
                            UI_PX * scale,
                            400,
                            theme.chrome_fg.scale_rgb(0.65),
                        );
                    }
                }
                let labels = [
                    "Commit…",
                    if kept { "Kept ✓" } else { "Keep" },
                    "Land main",
                    "Remove",
                ];
                let buttons = ui::worktree_panel_buttons(panel, scale, labels.len());
                for (i, b) in buttons.iter().enumerate() {
                    let hovered = b.contains(self.pointer.0, self.pointer.1);
                    let bg = if hovered {
                        theme.accent.with_alpha(0.28)
                    } else {
                        theme.chrome_bg.with_alpha(0.7)
                    };
                    renderer.fill_rect(DrawRect::new(b.x, b.y, b.w, b.h), bg);
                    renderer.stroke_rect(
                        DrawRect::new(b.x, b.y, b.w, b.h),
                        if hovered { theme.accent } else { theme.border },
                        1.0 * scale,
                    );
                    let fg = if i == 2 {
                        theme.accent
                    } else {
                        theme.chrome_fg
                    };
                    let lw = renderer.text_width(labels[i], 11.0 * scale, 600);
                    renderer.draw_text(
                        b.x + (b.w - lw).max(0.0) / 2.0,
                        b.y + 5.0 * scale,
                        labels[i],
                        11.0 * scale,
                        600,
                        fg,
                    );
                }
                let hint =
                    "Commit · Keep on close · Land = cherry-pick into main checkout · Remove";
                let hint = truncate_ui(
                    &mut renderer,
                    hint,
                    10.5 * scale,
                    400,
                    panel.w - 24.0 * scale,
                );
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    panel.y + panel.h - 18.0 * scale,
                    &hint,
                    10.5 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
        }

        // ---- settings overlay ----
        if self.settings_open {
            self.render_settings_overlay(&mut renderer, &theme, scale);
        }

        // ---- todo.txt panel ----
        if self.todo_open {
            let lay = ui::todo_list_layout(
                self.width as f32,
                self.height as f32,
                scale,
                self.extra_bottom(),
            );
            let panel = lay.panel;
            renderer.fill_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.chrome_bg,
            );
            renderer.stroke_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.border,
                1.0 * scale,
            );
            let dir_text = self
                .todo_dir
                .as_deref()
                .map(|d| files::display_path(d, dirs::home_dir().as_deref()))
                .unwrap_or_default();
            let title = truncate_ui(
                &mut renderer,
                &format!("Todo.txt  ·  {dir_text}"),
                14.0 * scale,
                700,
                panel.w - 24.0 * scale,
            );
            renderer.draw_text(
                panel.x + 12.0 * scale,
                panel.y + 10.0 * scale,
                &title,
                14.0 * scale,
                700,
                theme.chrome_fg,
            );
            renderer.fill_rect(
                DrawRect::new(
                    panel.x + 10.0 * scale,
                    panel.y + 34.0 * scale,
                    panel.w - 20.0 * scale,
                    1.0 * scale,
                ),
                theme.border,
            );
            let row_h = lay.row_h;
            let list_y = lay.list_y;
            let list_h = lay.list_h;
            let visible = lay.visible;
            let total = self.todo_items.len();
            self.todo_scroll = ui::clamp_list_scroll(self.todo_scroll, total, visible);
            if let Some(err) = &self.todo_error {
                let msg = truncate_ui(
                    &mut renderer,
                    err,
                    UI_PX * scale,
                    400,
                    panel.w - 24.0 * scale,
                );
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    list_y,
                    &msg,
                    UI_PX * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.7),
                );
            } else if self.todo_items.is_empty() {
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    list_y,
                    "(no tasks)",
                    UI_PX * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.6),
                );
            }
            for (i, item) in self
                .todo_items
                .iter()
                .enumerate()
                .skip(self.todo_scroll)
                .take(visible)
            {
                let ry = list_y + (i - self.todo_scroll) as f32 * row_h;
                let selected = i == self.todo_selected;
                if selected {
                    renderer.fill_rect(
                        DrawRect::new(
                            panel.x + 6.0 * scale,
                            ry,
                            panel.w - 12.0 * scale,
                            row_h - 2.0 * scale,
                        ),
                        theme.accent.with_alpha(0.22),
                    );
                }
                let (mark, mark_color) = if item.done {
                    ("[x]", Rgba::from_hex("#a6e3a1"))
                } else {
                    ("[ ]", theme.chrome_fg.scale_rgb(0.75))
                };
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    ry + 4.0 * scale,
                    mark,
                    UI_PX * scale,
                    700,
                    mark_color,
                );
                let fg = if item.done {
                    theme.chrome_fg.scale_rgb(0.5)
                } else {
                    theme.chrome_fg
                };
                // Dispatched tasks carry an agent/activity badge on the right.
                let text_for_assignment = todo::item_task_text(item);
                let assignment = self.todo_assignments.get(&text_for_assignment);
                let state = assignment.and_then(|a| match self.panes.get(&a.pane) {
                    Some(p) if p.exited.is_some() => Some(AgentState::Exited),
                    Some(p) => Some(p.awareness.peek(Instant::now())),
                    None => None,
                });
                let badge_text = assignment.map(|a| {
                    let glyph = assignment_glyph(state);
                    if glyph.is_empty() {
                        format!("→ {}", a.label)
                    } else {
                        format!("→ {} {}", a.label, glyph)
                    }
                });
                let badge = badge_text
                    .as_deref()
                    .map(|b| truncate_ui(&mut renderer, b, 10.5 * scale, 600, panel.w * 0.45));
                let badge_w = badge
                    .as_deref()
                    .map(|b| renderer.text_width(b, 10.5 * scale, 600))
                    .unwrap_or(0.0);
                let reserved = if badge.is_some() {
                    badge_w + 12.0 * scale
                } else {
                    0.0
                };
                let label = truncate_ui(
                    &mut renderer,
                    &item.text,
                    UI_PX * scale,
                    if item.done { 400 } else { 500 },
                    (panel.w - 64.0 * scale - reserved).max(40.0 * scale),
                );
                renderer.draw_text(
                    panel.x + 42.0 * scale,
                    ry + 4.0 * scale,
                    &label,
                    UI_PX * scale,
                    if item.done { 400 } else { 500 },
                    fg,
                );
                if let Some(badge) = badge {
                    let badge_color = match state {
                        Some(AgentState::Working) => theme.accent,
                        Some(AgentState::Waiting) => theme.palette[1],
                        Some(AgentState::Starting) => theme.chrome_fg.scale_rgb(0.7),
                        Some(AgentState::Idle) | Some(AgentState::Exited) => {
                            theme.chrome_fg.scale_rgb(0.45)
                        }
                        None => theme.chrome_fg.scale_rgb(0.55),
                    };
                    let bx = panel.x + panel.w - 16.0 * scale - badge_w;
                    renderer.draw_text(
                        bx,
                        ry + 5.0 * scale,
                        &badge,
                        10.5 * scale,
                        600,
                        badge_color,
                    );
                }
            }
            if total > visible && list_h > 0.0 {
                let track_w = 8.0 * scale;
                let track_x = panel.x + panel.w - track_w;
                renderer.fill_rect(
                    DrawRect::new(track_x, list_y, track_w, list_h),
                    theme.chrome_bg.with_alpha(0.6),
                );
                let thumb_h = (list_h * visible as f32 / total as f32)
                    .max(20.0 * scale)
                    .min(list_h);
                let max_scroll = total - visible;
                let frac = if max_scroll > 0 {
                    self.todo_scroll as f32 / max_scroll as f32
                } else {
                    0.0
                };
                let thumb_y = list_y + (list_h - thumb_h) * frac.clamp(0.0, 1.0);
                renderer.fill_rect(
                    DrawRect::new(track_x + 2.0 * scale, thumb_y, 4.0 * scale, thumb_h),
                    theme.accent.with_alpha(0.7),
                );
            }
            let hint = "Space toggle · D dispatch · A all · Right-click agent · Esc";
            renderer.draw_text(
                panel.x + 12.0 * scale,
                panel.y + panel.h - 20.0 * scale,
                hint,
                11.0 * scale,
                400,
                theme.chrome_fg.scale_rgb(0.55),
            );
        }

        // ---- help overlay ----
        if self.help_open {
            renderer.fill_rect(
                DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32),
                Rgba::new(0.0, 0.0, 0.0, 0.45),
            );
            let rows = Command::ALL.len() as f32;
            let panel = Box2::new(
                (self.width as f32 - 480.0 * scale) / 2.0,
                ((self.height as f32 - (rows * 24.0 + 64.0) * scale) / 2.0).max(16.0),
                480.0 * scale,
                (rows * 24.0 + 64.0) * scale,
            );
            renderer.fill_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.chrome_bg,
            );
            renderer.stroke_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.accent,
                1.0 * scale,
            );
            renderer.draw_text(
                panel.x + 16.0 * scale,
                panel.y + 12.0 * scale,
                "Keyboard shortcuts",
                16.0 * scale,
                700,
                theme.chrome_fg,
            );
            for (i, cmd) in Command::ALL.iter().enumerate() {
                let ry = panel.y + (42.0 + i as f32 * 24.0) * scale;
                renderer.draw_text(
                    panel.x + 16.0 * scale,
                    ry,
                    cmd.label(),
                    UI_PX * scale,
                    400,
                    theme.chrome_fg,
                );
                let shortcut = self.keybindings.palette_shortcut(*cmd);
                if !shortcut.is_empty() {
                    let sw = renderer.text_width(&shortcut, UI_PX * scale, 500);
                    renderer.draw_text(
                        panel.x + panel.w - sw - 16.0 * scale,
                        ry,
                        &shortcut,
                        UI_PX * scale,
                        500,
                        theme.accent,
                    );
                }
            }
        }

        // ---- tab rename prompt ----
        if let Some(rename) = self.rename.as_ref() {
            let w = (360.0 * scale).min(self.width as f32 - 20.0 * scale);
            let h = 36.0 * scale;
            let x = ((self.width as f32 - w) / 2.0).floor();
            let y = ui::TOP_BAR * scale + 10.0 * scale;
            renderer.fill_rect(DrawRect::new(x, y, w, h), theme.chrome_bg);
            renderer.stroke_rect(DrawRect::new(x, y, w, h), theme.accent, 1.0 * scale);
            let label = format!("Rename tab: {}", rename.text);
            let label = truncate_ui(&mut renderer, &label, 14.0 * scale, 500, w - 20.0 * scale);
            renderer.draw_text(
                x + 10.0 * scale,
                y + 8.0 * scale,
                &label,
                14.0 * scale,
                500,
                theme.chrome_fg,
            );
            let caret =
                renderer.text_width(&format!("Rename tab: {}", rename.text), 14.0 * scale, 500);
            if caret + 8.0 * scale < w {
                renderer.fill_rect(
                    DrawRect::new(
                        x + 10.0 * scale + caret + 1.0,
                        y + 8.0 * scale,
                        1.5 * scale,
                        17.0 * scale,
                    ),
                    theme.accent,
                );
            }
        }

        // ---- ntfy topic prompt ----
        if let Some((server_edit, text)) = self.ntfy_prompt.as_ref() {
            let w = (460.0 * scale).min(self.width as f32 - 20.0 * scale);
            let h = 36.0 * scale;
            let x = ((self.width as f32 - w) / 2.0).floor();
            let y = ui::TOP_BAR * scale + 10.0 * scale;
            renderer.fill_rect(DrawRect::new(x, y, w, h), theme.chrome_bg);
            renderer.stroke_rect(DrawRect::new(x, y, w, h), theme.accent, 1.0 * scale);
            let label = if *server_edit {
                format!("ntfy server: {text}")
            } else {
                format!(
                    "ntfy topic (server {}): {}",
                    self.notifications.ntfy.server, text
                )
            };
            let label = truncate_ui(&mut renderer, &label, 14.0 * scale, 500, w - 20.0 * scale);
            renderer.draw_text(
                x + 10.0 * scale,
                y + 8.0 * scale,
                &label,
                14.0 * scale,
                500,
                theme.chrome_fg,
            );
        }

        // ---- tab drag indicator ----
        if let Some(drag) = self.tab_drag.as_ref() {
            let area = self.content_rect();
            let (px, py) = drag.pointer;
            if px >= area.x
                && px <= area.x + area.w
                && py >= area.y
                && py <= area.y + area.h
                && drag.from != drag.target
                && self.tabs.len() > 1
            {
                let dx = ((px - (area.x + area.w / 2.0)) / (area.w / 2.0).max(1.0)).abs();
                let dy = ((py - (area.y + area.h / 2.0)) / (area.h / 2.0).max(1.0)).abs();
                let preview = if dx >= dy {
                    let half = area.w / 2.0;
                    DrawRect::new(
                        if px < area.x + half {
                            area.x
                        } else {
                            area.x + half
                        },
                        area.y,
                        half,
                        area.h,
                    )
                } else {
                    let half = area.h / 2.0;
                    DrawRect::new(
                        area.x,
                        if py < area.y + half {
                            area.y
                        } else {
                            area.y + half
                        },
                        area.w,
                        half,
                    )
                };
                renderer.fill_rect(preview, theme.accent.with_alpha(0.16));
                renderer.stroke_rect(preview, theme.accent, 2.0 * scale);
            }
            let title = self.tab_title(&self.tabs[drag.from.min(self.tabs.len() - 1)]);
            let label = truncate_ui(
                &mut renderer,
                &format!("Drag to a pane half to split: {title}"),
                13.0 * scale,
                600,
                self.width as f32 - 80.0 * scale,
            );
            let lw = renderer.text_width(&label, 13.0 * scale, 600);
            let bx = ((self.width as f32 - lw) / 2.0).max(8.0);
            let by = ui::TOP_BAR * scale + 12.0 * scale;
            renderer.fill_rect(
                DrawRect::new(
                    bx - 12.0 * scale,
                    by - 6.0 * scale,
                    lw + 24.0 * scale,
                    28.0 * scale,
                ),
                theme.chrome_bg,
            );
            renderer.draw_text(bx, by, &label, 13.0 * scale, 600, theme.accent);
        }

        // ---- form overlay (environment / git prompts) ----
        if self.form.is_some() {
            self.render_form_overlay(&mut renderer, &theme, scale);
        }

        // ---- worktree cleanup prompt ----
        if let Some(prompt) = self.worktree_prompt.as_ref() {
            let detail = prompt.status.files.len();
            let (panel, buttons) = ui::worktree_prompt_layout(
                self.width as f32,
                self.height as f32,
                scale,
                detail,
                prompt.buttons.len(),
            );
            renderer.fill_rect(
                DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32),
                Rgba::new(0.0, 0.0, 0.0, 0.5),
            );
            renderer.fill_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.chrome_bg,
            );
            renderer.stroke_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.accent,
                1.0 * scale,
            );
            let title = if prompt.status.dirty {
                format!("Close pane with dirty worktree {}?", prompt.status.name)
            } else {
                format!("Close pane with stale worktree {}?", prompt.status.name)
            };
            let title = truncate_ui(
                &mut renderer,
                &title,
                14.5 * scale,
                700,
                panel.w - 24.0 * scale,
            );
            renderer.draw_text(
                panel.x + 12.0 * scale,
                panel.y + 10.0 * scale,
                &title,
                14.5 * scale,
                700,
                theme.chrome_fg,
            );
            let mut lines: Vec<String> = Vec::new();
            lines.push(format!("Path: {}", prompt.status.path.display()));
            if prompt.status.dirty {
                lines.push(format!(
                    "{} uncommitted change(s) · {}",
                    prompt.status.files.len(),
                    prompt.status.stats_label()
                ));
            } else {
                lines.push("The worktree directory or its git metadata is stale.".to_string());
            }
            for f in prompt.status.files.iter().take(8) {
                lines.push(format!(
                    "  {} {} (+{} -{})",
                    f.status, f.path, f.insertions, f.deletions
                ));
            }
            if prompt.status.files.len() > 8 {
                lines.push(format!("  … {} more", prompt.status.files.len() - 8));
            }
            let mut ly = panel.y + 34.0 * scale;
            for line in lines.iter().take(11) {
                let shown = truncate_ui(
                    &mut renderer,
                    line,
                    11.5 * scale,
                    400,
                    panel.w - 24.0 * scale,
                );
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    ly,
                    &shown,
                    11.5 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.75),
                );
                ly += 17.0 * scale;
            }
            if let Some(err) = &prompt.error {
                let err = truncate_ui(
                    &mut renderer,
                    err,
                    11.0 * scale,
                    500,
                    panel.w - 24.0 * scale,
                );
                renderer.draw_text(
                    panel.x + 12.0 * scale,
                    buttons.first().map(|b| b.y - 20.0 * scale).unwrap_or(ly),
                    &err,
                    11.0 * scale,
                    500,
                    Rgba::from_hex("#f38ba8"),
                );
            }
            for (i, b) in buttons.iter().enumerate() {
                let hovered = b.contains(self.pointer.0, self.pointer.1);
                let selected = i == prompt.selected || hovered;
                let bg = if selected {
                    theme.accent.with_alpha(0.3)
                } else {
                    theme.chrome_bg.with_alpha(0.7)
                };
                renderer.fill_rect(DrawRect::new(b.x, b.y, b.w, b.h), bg);
                renderer.stroke_rect(
                    DrawRect::new(b.x, b.y, b.w, b.h),
                    if selected { theme.accent } else { theme.border },
                    1.0 * scale,
                );
                let label = prompt.buttons.get(i).copied().unwrap_or("");
                let label = truncate_ui(&mut renderer, label, 11.0 * scale, 600, b.w - 8.0 * scale);
                let lw = renderer.text_width(&label, 11.0 * scale, 600);
                renderer.draw_text(
                    b.x + (b.w - lw).max(0.0) / 2.0,
                    b.y + 5.0 * scale,
                    &label,
                    11.0 * scale,
                    600,
                    theme.chrome_fg,
                );
            }
            let hint = "←/→ select · Enter confirm · Esc cancel";
            let hint = truncate_ui(
                &mut renderer,
                hint,
                10.5 * scale,
                400,
                panel.w - 24.0 * scale,
            );
            renderer.draw_text(
                panel.x + 12.0 * scale,
                panel.y + panel.h - 14.0 * scale,
                &hint,
                10.5 * scale,
                400,
                theme.chrome_fg.scale_rgb(0.55),
            );
        }

        // ---- splash / welcome overlay ----
        if self.splash {
            self.render_splash(&mut renderer, &theme, &draw_theme, scale);
        }

        // ---- open directory picker (modal) ----
        if self.dirpicker.is_some() {
            renderer.fill_rect(
                DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32),
                Rgba::new(0.0, 0.0, 0.0, 0.55),
            );
            let lay = ui::dir_picker_layout(self.width as f32, self.height as f32, scale);
            renderer.fill_rect(
                DrawRect::new(lay.panel.x, lay.panel.y, lay.panel.w, lay.panel.h),
                theme.chrome_bg,
            );
            renderer.stroke_rect(
                DrawRect::new(lay.panel.x, lay.panel.y, lay.panel.w, lay.panel.h),
                theme.accent,
                1.0 * scale,
            );
            renderer.draw_text(
                lay.panel.x + 16.0 * scale,
                lay.panel.y + 10.0 * scale,
                "Open directory",
                15.0 * scale,
                700,
                theme.chrome_fg,
            );
            renderer.fill_rect(
                DrawRect::new(lay.input.x, lay.input.y, lay.input.w, lay.input.h),
                theme.bg,
            );
            renderer.stroke_rect(
                DrawRect::new(lay.input.x, lay.input.y, lay.input.w, lay.input.h),
                theme.accent,
                1.0 * scale,
            );
            let footer_y = lay.panel.y + lay.panel.h - 22.0 * scale;
            if let Some(p) = self.dirpicker.as_mut() {
                let scroll = ui::palette_scroll(p.selected, p.row_count(), lay.visible, p.scroll);
                p.scroll = scroll;
                let (field_text, field_fg) = if p.input.is_empty() {
                    (
                        "Type a folder path…".to_string(),
                        theme.chrome_fg.scale_rgb(0.5),
                    )
                } else {
                    (p.input.clone(), theme.chrome_fg)
                };
                let shown = truncate_ui(
                    &mut renderer,
                    &field_text,
                    UI_PX * scale,
                    500,
                    (lay.input.w - 16.0 * scale).max(0.0),
                );
                renderer.draw_text(
                    lay.input.x + 8.0 * scale,
                    lay.input.y + 6.0 * scale,
                    &shown,
                    UI_PX * scale,
                    500,
                    field_fg,
                );
                if !p.input.is_empty() {
                    let caret_w = renderer.text_width(&shown, UI_PX * scale, 500);
                    if caret_w + 12.0 * scale < lay.input.w {
                        renderer.fill_rect(
                            DrawRect::new(
                                lay.input.x + 8.0 * scale + caret_w + 1.0,
                                lay.input.y + 7.0 * scale,
                                1.5 * scale,
                                16.0 * scale,
                            ),
                            theme.accent,
                        );
                    }
                }
                for row in 0..lay.visible {
                    let idx = scroll + row;
                    if idx >= p.row_count() {
                        break;
                    }
                    let ry = lay.list.y + row as f32 * lay.row_h;
                    let selected = idx == p.selected;
                    if selected {
                        renderer.fill_rect(
                            DrawRect::new(lay.list.x, ry, lay.list.w, lay.row_h - 2.0 * scale),
                            theme.accent.with_alpha(0.22),
                        );
                    }
                    let (label, fg) = if idx == 0 {
                        ("Open this folder".to_string(), theme.accent)
                    } else if idx == 1 {
                        (
                            "..  parent folder".to_string(),
                            theme.chrome_fg.scale_rgb(0.75),
                        )
                    } else if let Some(entry) = p.entries.get(idx - 2) {
                        (format!("{}/", entry.name), theme.chrome_fg)
                    } else {
                        continue;
                    };
                    let max_w = lay.list.w - 26.0 * scale;
                    let label = truncate_ui(
                        &mut renderer,
                        &label,
                        UI_PX * scale,
                        if selected { 700 } else { 500 },
                        max_w,
                    );
                    renderer.draw_text(
                        lay.list.x + 10.0 * scale,
                        ry + 4.0 * scale,
                        &label,
                        UI_PX * scale,
                        if selected { 700 } else { 500 },
                        fg,
                    );
                    if idx == 0 {
                        let shortcut = "Enter";
                        let sw = renderer.text_width(shortcut, UI_PX * scale, 400);
                        renderer.draw_text(
                            lay.list.x + lay.list.w - sw - 10.0 * scale,
                            ry + 4.0 * scale,
                            shortcut,
                            UI_PX * scale,
                            400,
                            theme.chrome_fg.scale_rgb(0.6),
                        );
                    }
                }
                if let Some(err) = &p.error {
                    let err = truncate_ui(
                        &mut renderer,
                        err,
                        11.0 * scale,
                        500,
                        (lay.panel.w - 32.0 * scale).max(0.0),
                    );
                    renderer.draw_text(
                        lay.panel.x + 16.0 * scale,
                        footer_y,
                        &err,
                        11.0 * scale,
                        500,
                        Rgba::from_hex("#f38ba8"),
                    );
                } else {
                    let hint = "Type a path + Enter · Up/Down select · Enter open · Esc cancel";
                    renderer.draw_text(
                        lay.panel.x + 16.0 * scale,
                        footer_y,
                        hint,
                        11.0 * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.55),
                    );
                }
            }
        }

        // ---- context menu (topmost) ----
        if let Some(menu) = self.menu.as_ref() {
            let panel = self.menu_panel(menu);
            renderer.fill_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.chrome_bg,
            );
            renderer.stroke_rect(
                DrawRect::new(panel.x, panel.y, panel.w, panel.h),
                theme.border,
                1.0 * scale,
            );
            let row_h = ui::MENU_ITEM_H * scale;
            for (i, item) in menu.items.iter().enumerate() {
                let ry = panel.y + ui::MENU_PAD * scale + i as f32 * row_h;
                let hovered = menu.hover == Some(i);
                if hovered && item.enabled {
                    renderer.fill_rect(
                        DrawRect::new(panel.x + 4.0 * scale, ry, panel.w - 8.0 * scale, row_h),
                        theme.accent.with_alpha(0.25),
                    );
                }
                let fg = if item.enabled {
                    theme.chrome_fg
                } else {
                    theme.chrome_fg.scale_rgb(0.4)
                };
                renderer.draw_text(
                    panel.x + 14.0 * scale,
                    ry + 5.0 * scale,
                    &item.label,
                    UI_PX * scale,
                    if hovered { 700 } else { 500 },
                    fg,
                );
                if !item.shortcut.is_empty() {
                    let sw = renderer.text_width(item.shortcut, UI_PX * scale, 400);
                    renderer.draw_text(
                        panel.x + panel.w - sw - 12.0 * scale,
                        ry + 5.0 * scale,
                        item.shortcut,
                        UI_PX * scale,
                        400,
                        fg.scale_rgb(0.8),
                    );
                }
            }
        }

        window.pre_present_notify();
        // A transparent window clears to fully transparent so the compositor
        // shows the desktop through the opacity-scaled terminal background;
        // otherwise the clear stays opaque black and opacity dims the terminal
        // background over it.
        let clear = if self.options.transparent {
            ClearValue {
                color: [0.0, 0.0, 0.0, 0.0],
            }
        } else {
            ClearValue {
                color: [0.0, 0.0, 0.0, 1.0],
            }
        };
        match renderer.render(surface, clear) {
            Ok(true) => {}
            Ok(false) => {
                if renderer.take_redraw_requested() {
                    self.needs_redraw = true;
                } else {
                    log::warn!("frame skipped (surface not ready)");
                }
            }
            Err(e) => log::error!("render failed: {e}"),
        }

        // Window title follows the active pane.
        let title = match active_pane.and_then(|id| self.panes.get(&id)) {
            Some(p) if !p.title.is_empty() => {
                format!("{} — {}", p.title, config::APP_NAME)
            }
            _ => config::APP_NAME.to_string(),
        };
        if title != self.last_title {
            self.last_title = title.clone();
            window.set_title(&title);
        }
        self.renderer = Some(renderer);
        self.sync_accessibility();
    }

    fn init(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        log::info!("creating {} window", config::APP_DISPLAY_NAME);
        #[cfg(target_os = "windows")]
        set_windows_app_user_model_id(config::APP_ID);
        let window_icon = load_window_icon();
        #[allow(unused_mut)]
        let mut attrs = Window::default_attributes()
            .with_title(config::APP_NAME)
            .with_inner_size(LogicalSize::new(1100.0, 700.0))
            .with_min_inner_size(LogicalSize::new(420.0, 260.0))
            .with_transparent(self.options.transparent)
            .with_window_icon(window_icon.clone())
            // AccessKit must attach before the window is shown for the first time.
            .with_visible(false);
        // Linux window identity: Wayland's xdg_toplevel.app_id and X11's
        // WM_CLASS class/instance. Both use the reverse-DNS app id so desktop
        // launchers, portals, and dictation tools (Hex's app recognition,
        // including its YOLO mode app list) resolve hiveField consistently.
        #[cfg(target_os = "linux")]
        {
            attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(
                attrs,
                config::APP_ID,
                config::BIN_NAME,
            );
            attrs = winit::platform::x11::WindowAttributesExtX11::with_name(
                attrs,
                config::APP_ID,
                config::BIN_NAME,
            );
        }
        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs
                .with_class_name(config::APP_ID)
                .with_taskbar_icon(window_icon);
        }
        let window = event_loop
            .create_window(attrs)
            .map_err(|e| format!("failed to create window: {e}"))?;
        let accessibility = accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        );
        window.set_ime_allowed(true);
        let window = Arc::new(window);
        let size = window.inner_size();
        let scale = window.scale_factor() as f32;
        let raw_window = window
            .window_handle()
            .map_err(|e| format!("window handle: {e}"))?
            .as_raw();
        let raw_display = window
            .display_handle()
            .map_err(|e| format!("display handle: {e}"))?
            .as_raw();
        let target = WindowTarget {
            window: raw_window,
            display: raw_display,
            width: size.width.max(1),
            height: size.height.max(1),
            transparent: self.options.transparent,
        };
        let vk_options = VkOptions {
            allow_software: self.options.software,
            app_name: config::APP_NAME.into(),
            validation: self.options.validation,
        };
        log::info!(
            "initialising Vulkan ({}x{}, scale {scale})",
            size.width,
            size.height
        );
        let backend = VkBackend::new(&vk_options, Some(target)).map_err(|e| e.to_string())?;
        log::info!("Vulkan ready: {}", backend.device_info().name);
        let mut renderer = Renderer::new(backend).map_err(|e| e.to_string())?;
        let surface = renderer
            .rhi_mut()
            .create_surface(SurfaceTarget::Window(target))
            .map_err(|e| e.to_string())?;
        log::info!("swapchain created");
        let info = renderer.rhi().device_info().clone();
        log::info!(
            "renderer: vulkan device {} (software={})",
            info.name,
            info.software
        );
        self.font_families = renderer.monospace_families();
        self.backend_diag = renderer.rhi().diagnostics();
        self.accessibility = Some(accessibility);
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.surface = Some(surface);
        self.width = size.width;
        self.height = size.height;
        self.scale = scale;
        self.refresh_splash();
        if self.options.no_restore {
            self.splash = false;
            self.new_tab();
        } else {
            // Every launch opens on the welcome screen; the saved layout is
            // restored (or a fresh session started) when the user continues.
            self.splash = true;
            self.splash_drag_over = false;
            self.splash_scroll = 0.0;
        }
        self.start_control_api();
        if let Some(window) = self.window.as_ref() {
            window.set_visible(true);
        }
        self.needs_redraw = true;
        Ok(())
    }
}

/// A single click creates a Simple selection with anchor == focus; that is
/// a cursor placement, not something worth copying on release. Dragged
/// selections and word/line selections (double/triple click) do copy.
fn is_single_click(sel: &Selection) -> bool {
    sel.anchor == sel.focus && sel.mode == SelectionMode::Simple
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpecialKey {
    Esc,
    Tab,
    CtrlC,
    CtrlD,
    CtrlL,
    CtrlZ,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Text(&'static str),
}

const SPECIAL_KEYS: &[(&str, SpecialKey)] = &[
    ("Esc", SpecialKey::Esc),
    ("Tab", SpecialKey::Tab),
    ("Ctrl+C", SpecialKey::CtrlC),
    ("Ctrl+D", SpecialKey::CtrlD),
    ("Ctrl+L", SpecialKey::CtrlL),
    ("Ctrl+Z", SpecialKey::CtrlZ),
    ("↑", SpecialKey::Up),
    ("↓", SpecialKey::Down),
    ("←", SpecialKey::Left),
    ("→", SpecialKey::Right),
    ("Home", SpecialKey::Home),
    ("End", SpecialKey::End),
    ("PgUp", SpecialKey::PageUp),
    ("PgDn", SpecialKey::PageDown),
    ("|", SpecialKey::Text("|")),
    ("~", SpecialKey::Text("~")),
    ("/", SpecialKey::Text("/")),
    ("-", SpecialKey::Text("-")),
];

fn special_key_bytes(key: SpecialKey, modes: &hivefield_term::Modes) -> Vec<u8> {
    let arrow = |k: Key| encode_key(k, Mods::NONE, modes).unwrap_or_default();
    match key {
        SpecialKey::Esc => vec![0x1b],
        SpecialKey::Tab => vec![b'\t'],
        SpecialKey::CtrlC => vec![0x03],
        SpecialKey::CtrlD => vec![0x04],
        SpecialKey::CtrlL => vec![0x0c],
        SpecialKey::CtrlZ => vec![0x1a],
        SpecialKey::Up => arrow(Key::Up),
        SpecialKey::Down => arrow(Key::Down),
        SpecialKey::Left => arrow(Key::Left),
        SpecialKey::Right => arrow(Key::Right),
        SpecialKey::Home => arrow(Key::Home),
        SpecialKey::End => arrow(Key::End),
        SpecialKey::PageUp => arrow(Key::PageUp),
        SpecialKey::PageDown => arrow(Key::PageDown),
        SpecialKey::Text(s) => s.as_bytes().to_vec(),
    }
}

/// Join key/value diagnostics into a stable `key: value` blob (keys sorted).
fn build_diagnostics(backend: &[(String, String)], extra: &[(&str, String)]) -> String {
    let mut rows: Vec<(String, String)> = backend.to_vec();
    rows.extend(extra.iter().map(|(k, v)| (k.to_string(), v.clone())));
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::new();
    for (k, v) in rows {
        out.push_str(&format!("{k}: {v}\n"));
    }
    out
}

/// Command palette entries for a query: matching commands first, then
/// matching snippets (`snippet <name>` terms), matching agent launchers
/// (`agent <name>`), environment profiles (`env <name>`), and finally plugin
/// commands (`plugin <name> <title>` terms, appended last so exact-match
/// behavior for the built-ins is unchanged).
#[allow(dead_code)]
fn palette_entries(query: &str, snippets: &[Snippet], agents: &[Agent]) -> Vec<PaletteEntry> {
    palette_entries_all(query, snippets, agents, &[], &[])
}

#[allow(dead_code)]
fn palette_entries_with_envs(
    query: &str,
    snippets: &[Snippet],
    agents: &[Agent],
    envs: &[EnvProfile],
) -> Vec<PaletteEntry> {
    palette_entries_all(query, snippets, agents, envs, &[])
}

fn palette_entries_all(
    query: &str,
    snippets: &[Snippet],
    agents: &[Agent],
    envs: &[EnvProfile],
    plugins: &[PluginCommand],
) -> Vec<PaletteEntry> {
    palette_entries_keybound(
        query,
        snippets,
        agents,
        envs,
        plugins,
        &Keybindings::default(),
    )
}

fn palette_entries_keybound(
    query: &str,
    snippets: &[Snippet],
    agents: &[Agent],
    envs: &[EnvProfile],
    plugins: &[PluginCommand],
    keybindings: &Keybindings,
) -> Vec<PaletteEntry> {
    let terms: Vec<String> = query.split_whitespace().map(|t| t.to_lowercase()).collect();
    let mut out: Vec<PaletteEntry> = Command::ALL
        .iter()
        .copied()
        .filter(|cmd| {
            let shortcut = keybindings.palette_shortcut(*cmd);
            let hay = format!("{} {}", cmd.label(), shortcut).to_lowercase();
            terms.iter().all(|t| hay.contains(t))
        })
        .map(|cmd| PaletteEntry::Command {
            cmd,
            label: cmd.label(),
            shortcut: keybindings.palette_shortcut(cmd),
        })
        .collect();
    for (index, snippet) in snippets.iter().enumerate() {
        let hay = format!("snippet {}", snippet.name).to_lowercase();
        if terms.iter().all(|t| hay.contains(t)) {
            out.push(PaletteEntry::Snippet {
                index,
                label: format!("Snippet: {}", snippet.name),
            });
        }
    }
    for (index, agent) in agents.iter().enumerate() {
        let hay = format!("agent {} {}", agent.id, agent.label).to_lowercase();
        if terms.iter().all(|t| hay.contains(t)) {
            let (new_tab, split_right) = agents::palette_labels(agent);
            out.push(PaletteEntry::Agent {
                index,
                axis: None,
                label: new_tab,
            });
            out.push(PaletteEntry::Agent {
                index,
                axis: Some(Axis::Horizontal),
                label: split_right,
            });
        }
    }
    for (index, profile) in envs.iter().enumerate() {
        let hay = format!("env {} {}", profile.name, profile.kind).to_lowercase();
        if terms.iter().all(|t| hay.contains(t)) {
            out.push(PaletteEntry::Env {
                index,
                axis: None,
                label: format!("Env: {} (new tab)", profile.name),
            });
            out.push(PaletteEntry::Env {
                index,
                axis: Some(Axis::Horizontal),
                label: format!("Env: {} (split right)", profile.name),
            });
        }
    }
    for (index, plugin) in plugins.iter().enumerate() {
        if plugin.matches(query) {
            out.push(PaletteEntry::Plugin {
                index,
                label: plugin.palette_label(),
            });
        }
    }
    if terms.iter().any(|t| t == "remove") {
        for (index, profile) in envs.iter().enumerate() {
            let hay = format!("remove env {} {}", profile.name, profile.kind).to_lowercase();
            if terms.iter().all(|t| hay.contains(t)) {
                out.push(PaletteEntry::RemoveEnv {
                    index,
                    label: format!("Remove env: {}", profile.name),
                });
            }
        }
    }
    out
}

/// Prompt-mark target for Ctrl+Shift+Up/Down: the nearest mark before or
/// after the current viewport top (`current_top` is an absolute buffer line).
fn prompt_target(marks: &[usize], current_top: usize, forward: bool) -> Option<usize> {
    if forward {
        marks.iter().copied().filter(|m| *m > current_top).min()
    } else {
        marks.iter().copied().filter(|m| *m < current_top).max()
    }
}

fn next_enabled(items: &[MenuItem], current: Option<usize>) -> Option<usize> {
    let n = items.len();
    if n == 0 {
        return None;
    }
    let start = current.map(|i| (i + 1) % n).unwrap_or(0);
    (0..n).map(|k| (start + k) % n).find(|i| items[*i].enabled)
}

fn prev_enabled(items: &[MenuItem], current: Option<usize>) -> Option<usize> {
    let n = items.len();
    if n == 0 {
        return None;
    }
    let start = current.map(|i| (i + n - 1) % n).unwrap_or(n - 1);
    (0..n)
        .map(|k| (start + n - k) % n)
        .find(|i| items[*i].enabled)
}

fn snapshot_layout(layout: &layout::Layout, indices: &HashMap<PaneId, usize>) -> SavedLayout {
    match layout {
        layout::Layout::Leaf(id) => SavedLayout::Leaf(indices.get(id).copied().unwrap_or(0)),
        layout::Layout::Split {
            axis,
            ratio,
            first,
            second,
        } => SavedLayout::Split {
            axis: match axis {
                Axis::Horizontal => SavedAxis::Horizontal,
                Axis::Vertical => SavedAxis::Vertical,
            },
            ratio: *ratio,
            first: Box::new(snapshot_layout(first, indices)),
            second: Box::new(snapshot_layout(second, indices)),
        },
    }
}

fn restore_layout(saved: &SavedLayout, map: &HashMap<usize, PaneId>) -> Option<layout::Layout> {
    match saved {
        SavedLayout::Leaf(i) => map.get(i).map(|id| layout::Layout::leaf(*id)),
        SavedLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let first = restore_layout(first, map)?;
            let second = restore_layout(second, map)?;
            Some(layout::Layout::Split {
                axis: match axis {
                    SavedAxis::Horizontal => Axis::Horizontal,
                    SavedAxis::Vertical => Axis::Vertical,
                },
                ratio: if ratio.is_finite() {
                    ratio.clamp(0.1, 0.9)
                } else {
                    0.5
                },
                first: Box::new(first),
                second: Box::new(second),
            })
        }
    }
}

/// Open a web/mail link with the platform's default handler. Other schemes
/// are refused so terminal output can't launch arbitrary programs.
fn open_url(url: &str) {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:"))
    {
        log::warn!("refusing to open non-web link: {url}");
        return;
    }
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut c = ProcessCommand::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = ProcessCommand::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = ProcessCommand::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Err(e) = command.spawn() {
        log::warn!("could not open link {url}: {e}");
    }
}

fn truncate_ui(
    renderer: &mut Renderer<VkBackend>,
    text: &str,
    px: f32,
    weight: u16,
    max_w: f32,
) -> String {
    if renderer.text_width(text, px, weight) <= max_w {
        return text.to_string();
    }
    let mut out: String = text.chars().collect();
    while !out.is_empty() && renderer.text_width(&format!("{out}…"), px, weight) > max_w {
        out.pop();
    }
    format!("{out}…")
}

// ---- control API bridge (see control_api.rs) ----

impl App {
    fn start_control_api(&mut self) {
        let handler = Arc::new(crate::control_api::ProxyHandler::new(self.proxy.clone()));
        match crate::control_api::start(handler) {
            Ok(server) => {
                log::info!("control API listening on {}", server.info.url);
                self.api_server = Some(server);
            }
            Err(e) => log::warn!("could not start control API: {e}"),
        }
    }

    fn api_status_snapshot(&self) -> crate::control_api::StatusSnapshot {
        let info = self
            .renderer
            .as_ref()
            .map(|r| r.rhi().device_info().clone());
        crate::control_api::StatusSnapshot {
            version: crate::control_api::VERSION.to_string(),
            backend: self
                .renderer
                .as_ref()
                .map(|r| r.rhi().backend_name().to_string())
                .unwrap_or_default(),
            device: info.as_ref().map(|i| i.name.clone()).unwrap_or_default(),
            software: info.map(|i| i.software).unwrap_or(false),
            theme: self.theme.name.clone(),
            zoom: self.zoom,
            font_size: self.font_size,
            active_workspace: self.active_workspace,
            tabs: self.tabs.len(),
            panes: self.panes.len(),
            broadcast: self.broadcast,
            launch_dir: self.launch_dir.display().to_string(),
        }
    }

    fn api_tabs_snapshot(&self) -> Vec<crate::control_api::TabSnapshot> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| crate::control_api::TabSnapshot {
                index,
                title: self.tab_title(tab),
                active: index == self.active_tab,
                panes: tab.layout.panes(),
            })
            .collect()
    }

    fn worktree_status_for(
        &self,
        _pane: PaneId,
        p: &PaneState,
    ) -> Option<worktree::WorktreeStatus> {
        let wt = p.worktree.as_ref()?;
        let repo = p.worktree_repo.clone().unwrap_or_default();
        let mut status = worktree::inspect_worktree(&repo, wt);
        status.kept = p.worktree_kept || status.kept;
        Some(status)
    }

    fn api_worktree_snapshot(
        &self,
        pane: Option<PaneId>,
        status: &worktree::WorktreeStatus,
    ) -> crate::control_api::WorktreeSnapshot {
        crate::control_api::WorktreeSnapshot {
            pane,
            path: status.path.display().to_string(),
            repo: status.repo.display().to_string(),
            name: status.name.clone(),
            exists: status.exists,
            dirty: status.dirty,
            stale: status.stale,
            kept: status.kept,
            files: status.files.len() as u32,
            insertions: status.insertions,
            deletions: status.deletions,
            commits: status.commits,
            changed_files: status
                .files
                .iter()
                .map(|f| crate::control_api::WorktreeFileSnapshot {
                    path: f.path.clone(),
                    status: f.status.clone(),
                    insertions: f.insertions,
                    deletions: f.deletions,
                })
                .collect(),
        }
    }

    fn api_worktrees_snapshot(&self) -> Vec<crate::control_api::WorktreeSnapshot> {
        let mut ids: Vec<PaneId> = self.panes.keys().copied().collect();
        ids.sort_unstable();
        let mut out = Vec::new();
        for id in ids {
            let Some(p) = self.panes.get(&id) else {
                continue;
            };
            if let Some(status) = self.worktree_status_for(id, p) {
                out.push(self.api_worktree_snapshot(Some(id), &status));
            }
        }
        out
    }

    fn api_panes_snapshot(&self) -> Vec<crate::control_api::PaneSnapshot> {
        let mut out = Vec::new();
        for (tab_index, tab) in self.tabs.iter().enumerate() {
            for id in tab.layout.panes() {
                let Some(p) = self.panes.get(&id) else {
                    continue;
                };
                let exited = p.exited.is_some();
                let cwd = self
                    .pane_cwd(id)
                    .or_else(|| p.cwd.clone())
                    .and_then(|p| p.to_str().map(|s| s.to_string()));
                let worktree = self
                    .worktree_status_for(id, p)
                    .map(|s| self.api_worktree_snapshot(Some(id), &s));
                out.push(crate::control_api::PaneSnapshot {
                    id,
                    title: if p.title.is_empty() {
                        "shell".to_string()
                    } else {
                        p.title.clone()
                    },
                    tab: tab_index,
                    cwd,
                    cols: p.term.cols(),
                    rows: p.term.rows(),
                    active: tab.active == id,
                    exited,
                    activity: p.has_activity,
                    state: Some(if exited { "exited" } else { "running" }.to_string()),
                    worktree,
                });
            }
        }
        out
    }

    fn api_settings_snapshot(&self) -> crate::control_api::SettingsSnapshot {
        crate::control_api::SettingsSnapshot {
            theme: self.theme.name.clone(),
            zoom: self.zoom,
            font_size: self.font_size,
            font_family: self.font_family.clone(),
        }
    }

    fn todo_assignment_json(&self, a: &todo::TaskAssignment) -> serde_json::Value {
        use serde_json::json;
        let (state, reason) = match self.panes.get(&a.pane) {
            Some(p) => {
                let state = if p.exited.is_some() {
                    AgentState::Exited
                } else {
                    p.awareness.peek(Instant::now())
                };
                (
                    state.label().to_string(),
                    Some(p.awareness.reason().to_string()),
                )
            }
            None => ("unknown".to_string(), None),
        };
        json!({
            "key": a.key,
            "task": a.task,
            "mode": a.mode,
            "label": a.label,
            "pane": a.pane,
            "at": a.at,
            "state": state,
            "reason": reason,
        })
    }

    fn api_tasks_snapshot(&self, cwd: &std::path::Path) -> serde_json::Value {
        use serde_json::json;
        let path = todo::todo_path(cwd);
        let items = match todo::load(&path) {
            Ok((_, items)) => items,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => Vec::new(),
        };
        let tasks: Vec<serde_json::Value> = items
            .iter()
            .map(|item| {
                let task = todo::item_task_text(item);
                let assignment = self
                    .todo_assignments
                    .get(&task)
                    .map(|a| self.todo_assignment_json(a));
                json!({
                    "line": item.line,
                    "text": item.text,
                    "raw": item.raw,
                    "done": item.done,
                    "completion_date": item.completion_date,
                    "assignment": assignment,
                })
            })
            .collect();
        json!({
            "cwd": cwd.display().to_string(),
            "tasks": tasks,
        })
    }

    /// Close a pane via the control API. Dirty/stale worktrees are kept by
    /// default so the API can never silently discard agent work; pass
    /// `force: true` to discard and remove. Returns the worktree outcome.
    fn api_close_pane_id(
        &mut self,
        id: PaneId,
        force: bool,
    ) -> Result<Option<worktree::CloseOutcome>, String> {
        let Some(tab_index) = self.tabs.iter().position(|t| t.layout.contains(id)) else {
            return Err(format!("unknown pane: {id}"));
        };
        let mut outcome = None;
        let wt_info = self.panes.get(&id).and_then(|p| {
            Some((
                p.worktree.clone()?,
                p.worktree_repo.clone().unwrap_or_default(),
                p.worktree_kept,
            ))
        });
        if let Some((wt, repo, kept)) = wt_info {
            let mut status = worktree::inspect_worktree(&repo, &wt);
            status.kept = kept;
            if kept || (!force && (status.dirty || status.stale)) {
                outcome = Some(worktree::remove_worktree_outcome(&repo, &wt, true));
            } else {
                outcome = Some(worktree::remove_worktree_outcome(&repo, &wt, false));
            }
            if let Some(p) = self.panes.get_mut(&id) {
                p.worktree = None;
                p.worktree_repo = None;
                p.worktree_kept = false;
            }
            self.worktree_status.remove(&id);
            self.worktree_pending.remove(&id);
        }
        let tab_stays = self.tabs[tab_index].remove_pane(id, self.auto_balance_panes);
        if let Some(p) = self.panes.remove(&id) {
            self.dispose_pane(p);
        }
        if !tab_stays {
            self.tabs.remove(tab_index);
            if self.tabs.is_empty() {
                self.active_tab = 0;
                self.new_tab();
                return Ok(outcome);
            }
            if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            } else if tab_index < self.active_tab {
                self.active_tab -= 1;
            }
        }
        if self.worktree_panel_pane == Some(id) {
            self.worktree_panel_open = false;
            self.worktree_panel_pane = None;
        }
        self.focus_changed();
        self.save_workspace();
        Ok(outcome)
    }

    fn api_body_pane(
        &self,
        body: &serde_json::Value,
    ) -> Result<PaneId, crate::control_api::ApiResponse> {
        use crate::control_api::ApiResponse;
        match body.get("pane") {
            None | Some(serde_json::Value::Null) => self
                .active_pane_id()
                .ok_or_else(|| ApiResponse::error(400, "no active pane")),
            Some(v) => match v.as_u64() {
                Some(id) if self.panes.contains_key(&id) => Ok(id),
                Some(id) if self.tabs.iter().any(|t| t.layout.contains(id)) => Ok(id),
                Some(id) => Err(ApiResponse::error(404, format!("unknown pane: {id}"))),
                None => Err(ApiResponse::error(
                    400,
                    "field \"pane\" must be a pane id number",
                )),
            },
        }
    }

    fn api_pane_worktree(
        &self,
        pane: PaneId,
    ) -> Result<(PathBuf, PathBuf), crate::control_api::ApiResponse> {
        let Some(p) = self.panes.get(&pane) else {
            return Err(crate::control_api::ApiResponse::error(
                404,
                format!("unknown pane: {pane}"),
            ));
        };
        match (&p.worktree, &p.worktree_repo) {
            (Some(wt), Some(repo)) => Ok((wt.clone(), repo.clone())),
            _ => Err(crate::control_api::ApiResponse::error(
                400,
                format!("pane {pane} has no worktree"),
            )),
        }
    }

    fn handle_api_request(
        &mut self,
        request: crate::control_api::ApiRequest,
    ) -> crate::control_api::ApiResponse {
        use crate::control_api::{panes_json, tabs_json, ApiResponse, Route};
        use serde_json::{json, Value};
        let body = || request.body.clone().unwrap_or_else(|| json!({}));
        match request.route {
            Route::Tasks => {
                let cwd = crate::control_api::query_param(&request.query, "cwd")
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.todo_cwd());
                ApiResponse::ok(self.api_tasks_snapshot(&cwd))
            }
            Route::DispatchTasks => {
                let body = body();
                let cwd = match body.get("cwd") {
                    None | Some(Value::Null) => self.todo_cwd(),
                    Some(Value::String(s)) if !s.trim().is_empty() => PathBuf::from(s.trim()),
                    Some(_) => {
                        return ApiResponse::error(400, "field \"cwd\" must be a non-empty string")
                    }
                };
                let mode = match body.get("mode").or_else(|| body.get("agent")) {
                    Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                    Some(Value::Null) | None => match &self.default_agent {
                        Some(id) => id.clone(),
                        None => {
                            return ApiResponse::error(
                                400,
                                "missing field: mode (no default agent configured)",
                            )
                        }
                    },
                    Some(_) => return ApiResponse::error(400, "field \"mode\" must be a string"),
                };
                if mode == "raw" || mode == "shell" || mode == "todotxt" {
                    return ApiResponse::error(400, format!("mode '{mode}' cannot receive a task"));
                }
                let Some(agent_index) = self.agents.iter().position(|a| a.id == mode) else {
                    return ApiResponse::error(400, format!("unknown agent: {mode}"));
                };
                let include_assigned = match body.get("includeAssigned") {
                    None | Some(Value::Null) => false,
                    Some(Value::Bool(b)) => *b,
                    Some(_) => {
                        return ApiResponse::error(
                            400,
                            "field \"includeAssigned\" must be a boolean",
                        )
                    }
                };
                let texts: Option<Vec<String>> = match body.get("texts") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(values)) => {
                        let mut out = Vec::new();
                        for v in values {
                            let Some(s) = v.as_str() else {
                                return ApiResponse::error(
                                    400,
                                    "field \"texts\" must be an array of strings",
                                );
                            };
                            out.push(s.to_string());
                        }
                        Some(out)
                    }
                    Some(_) => {
                        return ApiResponse::error(
                            400,
                            "field \"texts\" must be an array of strings",
                        )
                    }
                };
                match self.dispatch_todo_all(&cwd, agent_index, include_assigned, texts.as_deref())
                {
                    Ok(dispatched) => {
                        let dispatched: Vec<Value> = dispatched
                            .iter()
                            .map(|a| self.todo_assignment_json(a))
                            .collect();
                        ApiResponse::ok(json!({
                            "cwd": cwd.display().to_string(),
                            "mode": mode,
                            "dispatched": dispatched,
                        }))
                    }
                    Err(e) => ApiResponse::error(500, e),
                }
            }
            Route::Status => ApiResponse::ok(self.api_status_snapshot().to_json()),
            Route::Panes => ApiResponse::ok(panes_json(&self.api_panes_snapshot())),
            Route::Tabs => ApiResponse::ok(tabs_json(&self.api_tabs_snapshot())),
            Route::NewTab => {
                let before = self.tabs.len();
                self.new_tab();
                if self.tabs.len() <= before {
                    return ApiResponse::error(500, "could not start a shell for the new tab");
                }
                self.needs_redraw = true;
                ApiResponse::ok(json!({ "ok": true, "tabs": tabs_json(&self.api_tabs_snapshot()) }))
            }
            Route::SplitPane => {
                let body = body();
                let axis = match body.get("axis").and_then(Value::as_str) {
                    Some("horizontal") => Axis::Horizontal,
                    Some("vertical") => Axis::Vertical,
                    Some(other) => {
                        return ApiResponse::error(
                            400,
                            format!("invalid axis: {other} (expected horizontal or vertical)"),
                        );
                    }
                    None => return ApiResponse::error(400, "missing field: axis"),
                };
                let before = self.panes.len();
                self.split_active(axis);
                if self.panes.len() == before {
                    return ApiResponse::error(500, "could not split the active pane");
                }
                self.needs_redraw = true;
                ApiResponse::ok(
                    json!({ "ok": true, "panes": panes_json(&self.api_panes_snapshot()) }),
                )
            }
            Route::ClosePane => {
                let body = body();
                let force = match body.get("force") {
                    None | Some(Value::Null) => false,
                    Some(Value::Bool(b)) => *b,
                    Some(_) => return ApiResponse::error(400, "field \"force\" must be a boolean"),
                };
                let pane = match body.get("pane") {
                    None | Some(Value::Null) => None,
                    Some(v) => match v.as_u64() {
                        Some(id) => Some(id),
                        None => {
                            return ApiResponse::error(
                                400,
                                "field \"pane\" must be a pane id number",
                            )
                        }
                    },
                };
                let outcome = match pane {
                    Some(id) => match self.api_close_pane_id(id, force) {
                        Ok(outcome) => outcome,
                        Err(e) => return ApiResponse::error(404, e),
                    },
                    None => {
                        let Some(id) = self.active_pane_id() else {
                            return ApiResponse::error(400, "no active pane to close");
                        };
                        match self.api_close_pane_id(id, force) {
                            Ok(outcome) => outcome,
                            Err(e) => return ApiResponse::error(404, e),
                        }
                    }
                };
                self.needs_redraw = true;
                ApiResponse::ok(json!({
                    "ok": true,
                    "panes": panes_json(&self.api_panes_snapshot()),
                    "worktree": outcome.as_ref().map(|o| o.to_json()),
                }))
            }
            Route::Worktrees => ApiResponse::ok(crate::control_api::worktrees_json(
                &self.api_worktrees_snapshot(),
            )),
            Route::WorktreeCommit => {
                let body = body();
                let pane = match self.api_body_pane(&body) {
                    Ok(p) => p,
                    Err(resp) => return resp,
                };
                let message = match body.get("message").and_then(Value::as_str) {
                    Some(m) if !m.trim().is_empty() => m.trim().to_string(),
                    _ => {
                        return ApiResponse::error(
                            400,
                            "missing or invalid field: message (non-empty string)",
                        )
                    }
                };
                let (wt, repo) = match self.api_pane_worktree(pane) {
                    Ok(paths) => paths,
                    Err(resp) => return resp,
                };
                match worktree::commit_worktree(&repo, &wt, &message) {
                    Ok(line) => {
                        let status = self.refresh_worktree_status(pane);
                        self.needs_redraw = true;
                        ApiResponse::ok(json!({
                            "ok": true,
                            "result": line,
                            "worktree": status.as_ref().map(|s| self.api_worktree_snapshot(Some(pane), s)),
                        }))
                    }
                    Err(e) => ApiResponse::error(500, e),
                }
            }
            Route::WorktreeKeep => {
                let body = body();
                let pane = match self.api_body_pane(&body) {
                    Ok(p) => p,
                    Err(resp) => return resp,
                };
                if let Err(resp) = self.api_pane_worktree(pane) {
                    return resp;
                }
                self.worktree_keep(pane);
                let status = self.refresh_worktree_status(pane);
                ApiResponse::ok(json!({
                    "ok": true,
                    "worktree": status.as_ref().map(|s| self.api_worktree_snapshot(Some(pane), s)),
                }))
            }
            Route::WorktreeLand => {
                let body = body();
                let pane = match self.api_body_pane(&body) {
                    Ok(p) => p,
                    Err(resp) => return resp,
                };
                let message = match body.get("message") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
                    Some(_) => {
                        return ApiResponse::error(
                            400,
                            "field \"message\" must be a non-empty string",
                        )
                    }
                };
                let (wt, repo) = match self.api_pane_worktree(pane) {
                    Ok(paths) => paths,
                    Err(resp) => return resp,
                };
                match worktree::land_worktree(&repo, &wt, message.as_deref()) {
                    Ok(result) => {
                        if result.removed {
                            if let Some(p) = self.panes.get_mut(&pane) {
                                p.worktree = None;
                                p.worktree_repo = None;
                                p.worktree_kept = false;
                            }
                            self.worktree_status.remove(&pane);
                        } else {
                            self.refresh_worktree_status(pane);
                        }
                        self.worktree_panel_open = false;
                        self.worktree_panel_pane = None;
                        self.needs_redraw = true;
                        ApiResponse::ok(json!({
                            "ok": true,
                            "commits": result.commits,
                            "committed_dirty": result.committed_dirty,
                            "removed": result.removed,
                            "summary": result.summary,
                            "worktree": self
                                .panes
                                .get(&pane)
                                .and_then(|p| self.worktree_status_for(pane, p))
                                .map(|s| self.api_worktree_snapshot(Some(pane), &s)),
                        }))
                    }
                    Err(e) => ApiResponse::error(500, e),
                }
            }
            Route::WorktreeRemove => {
                let body = body();
                let pane = match self.api_body_pane(&body) {
                    Ok(p) => p,
                    Err(resp) => return resp,
                };
                let (wt, repo) = match self.api_pane_worktree(pane) {
                    Ok(paths) => paths,
                    Err(resp) => return resp,
                };
                let outcome = worktree::remove_worktree_outcome(&repo, &wt, false);
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.worktree = None;
                    p.worktree_repo = None;
                    p.worktree_kept = false;
                }
                self.worktree_status.remove(&pane);
                if self.worktree_panel_pane == Some(pane) {
                    self.worktree_panel_open = false;
                    self.worktree_panel_pane = None;
                }
                self.needs_redraw = true;
                if outcome.removed || !wt.exists() {
                    ApiResponse::ok(json!({ "ok": true, "worktree": outcome.to_json() }))
                } else {
                    ApiResponse::error(500, outcome.reason)
                }
            }
            Route::Input => {
                let body = body();
                let Some(data) = body.get("data").and_then(Value::as_str) else {
                    return ApiResponse::error(400, "missing or invalid field: data (string)");
                };
                let pane = match body.get("pane") {
                    None | Some(Value::Null) => None,
                    Some(v) => match v.as_u64() {
                        Some(id) => Some(id),
                        None => {
                            return ApiResponse::error(
                                400,
                                "field \"pane\" must be a pane id number",
                            )
                        }
                    },
                };
                let targets: Vec<PaneId> = match pane {
                    Some(id) => {
                        if !self.panes.contains_key(&id) {
                            return ApiResponse::error(404, format!("unknown pane: {id}"));
                        }
                        vec![id]
                    }
                    None => self.input_targets(),
                };
                let mut written = Vec::new();
                for id in targets {
                    if let Some(p) = self.panes.get_mut(&id) {
                        if p.exited.is_some() {
                            continue;
                        }
                        p.session.write(data.as_bytes());
                        p.scroll_offset = 0;
                        written.push(id);
                    }
                }
                if !written.is_empty() {
                    self.needs_redraw = true;
                }
                ApiResponse::ok(json!({ "ok": true, "targets": written }))
            }
            Route::Accessibility => ApiResponse::ok(self.accessibility_json()),
            Route::GetSettings => ApiResponse::ok(self.api_settings_snapshot().to_json()),
            Route::PatchSettings => {
                let body = body();
                let mut new_theme: Option<usize> = None;
                let mut new_zoom: Option<f32> = None;
                let mut new_font: Option<f32> = None;
                if let Some(v) = body.get("theme") {
                    let Some(name) = v.as_str() else {
                        return ApiResponse::error(400, "field \"theme\" must be a string");
                    };
                    let themes = Theme::all();
                    match themes
                        .iter()
                        .position(|t| t.name.eq_ignore_ascii_case(name.trim()))
                    {
                        Some(index) => new_theme = Some(index),
                        None => return ApiResponse::error(400, format!("unknown theme: {name}")),
                    }
                }
                if let Some(v) = body.get("zoom") {
                    let Some(z) = v.as_f64().filter(|z| z.is_finite()) else {
                        return ApiResponse::error(400, "field \"zoom\" must be a number");
                    };
                    let z = z as f32;
                    if !(config::MIN_ZOOM..=config::MAX_ZOOM).contains(&z) {
                        return ApiResponse::error(
                            400,
                            format!(
                                "zoom must be between {} and {}",
                                config::MIN_ZOOM,
                                config::MAX_ZOOM
                            ),
                        );
                    }
                    new_zoom = Some(z);
                }
                if let Some(v) = body.get("font_size") {
                    let Some(f) = v.as_f64().filter(|f| f.is_finite()) else {
                        return ApiResponse::error(400, "field \"font_size\" must be a number");
                    };
                    let f = f as f32;
                    if !(config::MIN_FONT_PX..=config::MAX_FONT_PX).contains(&f) {
                        return ApiResponse::error(
                            400,
                            format!(
                                "font_size must be between {} and {}",
                                config::MIN_FONT_PX,
                                config::MAX_FONT_PX
                            ),
                        );
                    }
                    new_font = Some(f);
                }
                let mut changed = false;
                if let Some(index) = new_theme {
                    let themes = Theme::all();
                    self.theme_index = index;
                    self.theme = themes[index].clone();
                    changed = true;
                }
                if let Some(z) = new_zoom {
                    self.zoom = z;
                    changed = true;
                }
                if let Some(f) = new_font {
                    self.font_size = f;
                    changed = true;
                }
                if changed {
                    self.persist_settings();
                    self.needs_redraw = true;
                }
                ApiResponse::ok(self.api_settings_snapshot().to_json())
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Tear down platform accessibility before the window it references,
        // then Vulkan before the window. The driver's Wayland WSI uses the
        // wl_surface during swapchain/surface destruction; dropping `window`
        // first leaves it dangling and segfaults inside libwayland-client.
        self.accessibility = None;
        self.renderer = None;
        self.surface = None;
        self.window = None;
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        if let Err(e) = self.init(event_loop) {
            eprintln!("hivefield: {e}");
            self.quit = true;
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if let (Some(adapter), Some(window)) = (self.accessibility.as_mut(), self.window.as_ref()) {
            adapter.process_event(window, &event);
        }
        match event {
            WindowEvent::CloseRequested => {
                self.quit = true;
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                self.width = size.width;
                self.height = size.height;
                if let (Some(r), Some(s)) = (self.renderer.as_mut(), self.surface) {
                    if size.width > 0 && size.height > 0 {
                        if let Err(e) = r.rhi_mut().resize_surface(s, size.width, size.height) {
                            log::warn!("resize failed: {e}");
                        }
                    }
                }
                self.needs_redraw = true;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(w) = &self.window {
                    self.scale = w.scale_factor() as f32;
                }
                self.needs_redraw = true;
            }
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                self.refresh_hover_link();
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if !is_synthetic {
                    self.handle_key(event, event_loop);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => self.on_ime_commit(&text),
            WindowEvent::HoveredFile(_) => {
                if self.splash && !self.splash_drag_over {
                    self.splash_drag_over = true;
                    self.needs_redraw = true;
                }
            }
            WindowEvent::HoveredFileCancelled => {
                if self.splash_drag_over {
                    self.splash_drag_over = false;
                    self.needs_redraw = true;
                }
            }
            WindowEvent::DroppedFile(path) => self.on_dropped_file(&path),
            WindowEvent::CursorMoved { position, .. } => {
                self.on_cursor_moved(position.x as f32, position.y as f32)
            }
            WindowEvent::CursorLeft { .. } => {
                self.sidebar_reveal_pending = None;
                if self.sidebar_hover_open && !self.sidebar_open {
                    self.sidebar_hover_open = false;
                    self.needs_redraw = true;
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.on_mouse_input(state, button, event_loop)
            }
            WindowEvent::MouseWheel { delta, .. } => self.on_mouse_wheel(delta),
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                self.cursor_on = true;
                self.last_blink = Instant::now();
                self.needs_redraw = true;
            }
            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::AccessKit(event) => self.on_accesskit_event(event, event_loop),
            UserEvent::Output { pane } => self.drain_pty_output(pane),
            UserEvent::Exit { pane, code } => self.on_pty_exit(pane, code),
            UserEvent::Git { pane, dir, summary } => {
                self.git_pending = false;
                self.git.insert(pane, (dir, summary));
                self.needs_redraw = true;
            }
            UserEvent::Worktree { pane, mut status } => {
                self.worktree_pending.remove(&pane);
                if self
                    .panes
                    .get(&pane)
                    .and_then(|p| p.worktree.as_ref())
                    .is_some()
                {
                    if let Some(p) = self.panes.get(&pane) {
                        if let Some(wt) = &p.worktree {
                            status.kept = p.worktree_kept || status.kept;
                            if status.path != *wt {
                                status.path = wt.clone();
                            }
                        }
                    }
                    self.worktree_status.insert(pane, status);
                    self.needs_redraw = true;
                }
            }
            UserEvent::GitDetails { dir, details } => {
                self.git_details_pending = false;
                if let Some(selected) = &self.git_selected_commit {
                    if !details.commits.iter().any(|c| &c.hash == selected) {
                        self.git_selected_commit = None;
                    }
                }
                self.git_details = Some((dir, details));
                self.needs_redraw = true;
            }
            UserEvent::GitAction { action, result } => {
                self.git_busy = None;
                match result {
                    Ok(out) => {
                        let summary =
                            Self::compact_git_text(&out, &format!("{} done", action.label()));
                        self.set_git_message(
                            format!("Git {}: {}", action.label().to_lowercase(), summary),
                            false,
                        );
                    }
                    Err(e) => {
                        let summary = Self::compact_git_text(&e, "failed");
                        self.set_git_message(
                            format!("Git {} failed: {}", action.label().to_lowercase(), summary),
                            true,
                        );
                    }
                }
                self.git_after_change();
            }
            UserEvent::ApiRequest {
                id: _,
                request,
                reply,
            } => {
                let response = self.handle_api_request(request);
                let _ = reply.send(response);
            }
            UserEvent::UpdateCheck { result, manual } => match result {
                Ok(Some(info)) => {
                    self.update_state = UpdateUiState::Available(info.clone());
                    self.toast = Some((
                        format!(
                            "Update v{} available — open Settings → Updates",
                            info.version
                        ),
                        Instant::now(),
                    ));
                    self.needs_redraw = true;
                }
                Ok(None) => {
                    if manual {
                        self.update_state = UpdateUiState::UpToDate;
                        self.toast = Some((
                            format!("Up to date (v{})", updater::current_version()),
                            Instant::now(),
                        ));
                        self.needs_redraw = true;
                    }
                }
                Err(e) => {
                    log::warn!("update check failed: {e}");
                    if manual {
                        self.update_state = UpdateUiState::Failed {
                            message: format!("Update check failed: {e}"),
                            info: None,
                            staged: None,
                        };
                        self.toast = Some((format!("Update check failed: {e}"), Instant::now()));
                        self.needs_redraw = true;
                    }
                }
            },
            UserEvent::UpdateInstall {
                version,
                staged,
                result,
            } => {
                let info = match &self.update_state {
                    UpdateUiState::Failed { info, .. } => info.clone(),
                    state => state.info().cloned(),
                };
                match result {
                    Ok(target) => {
                        self.update_state = UpdateUiState::Installed {
                            version: version.clone(),
                            path: target.clone(),
                        };
                        self.toast = Some((
                            format!(
                                "Installed v{version} → {}. Restart hiveField to use it.",
                                target.display()
                            ),
                            Instant::now(),
                        ));
                    }
                    Err(e) => {
                        log::warn!("update install failed: {e}");
                        let message = if let Some(staged) = &staged {
                            format!(
                                "Update v{version} was downloaded but could not be installed: {e} (staged at {})",
                                staged.display()
                            )
                        } else {
                            format!("Update v{version} failed: {e}")
                        };
                        self.toast = Some((format!("Update failed: {e}"), Instant::now()));
                        self.update_state = UpdateUiState::Failed {
                            message,
                            info,
                            staged,
                        };
                    }
                }
                self.needs_redraw = true;
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.quit {
            event_loop.exit();
            return;
        }
        self.tick_git(false);
        if self.git_panel_open {
            self.tick_git_details(false);
        }
        self.tick_worktree(false);
        self.autoscroll_selection();
        let now = Instant::now();
        if self.update_sidebar_hover() {
            self.needs_redraw = true;
        }
        let awareness_busy = self.tick_awareness(now);
        let todo_prompt_due = self.tick_todo_prompts(now);
        if self.cursor_blink && now.duration_since(self.last_blink) >= BLINK {
            self.last_blink = now;
            self.cursor_on = !self.cursor_on;
            self.needs_redraw = true;
        }
        if self.needs_redraw {
            self.needs_redraw = false;
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        let mut deadline = if self.cursor_blink {
            self.last_blink + BLINK
        } else {
            Instant::now() + Duration::from_secs(60)
        };
        if awareness_busy {
            deadline = deadline.min(now + Duration::from_millis(250));
        }
        if let Some(since) = self.sidebar_reveal_pending {
            deadline = deadline.min(since + SIDEBAR_REVEAL_DELAY);
        }
        if let Some(due) = todo_prompt_due {
            deadline = deadline.min(due);
        }
        if matches!(self.drag, Some(Drag::Selection(_))) {
            deadline = deadline.min(Instant::now() + Duration::from_millis(30));
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(server) = self.api_server.take() {
            server.stop();
        }
        self.save_workspace();
        self.persist_settings();
        let panes: Vec<PaneState> = self.panes.drain().map(|(_, p)| p).collect();
        for pane in panes {
            self.dispose_pane(pane);
        }
    }
}

/// The embedded app icon for X11/Windows windows; macOS uses the .icns in
/// the .app bundle.
fn load_window_icon() -> Option<winit::window::Icon> {
    let bytes = include_bytes!("../../../assets/icons/128x128.png");
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    winit::window::Icon::from_rgba(image.into_raw(), width, height).ok()
}

/// Give the process an explicit Windows AppUserModelID so taskbar grouping,
/// notifications, and app-aware tools identify hiveField by its app id.
#[cfg(target_os = "windows")]
fn set_windows_app_user_model_id(app_id: &str) {
    #[link(name = "shell32")]
    extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }
    let wide: Vec<u16> = app_id.encode_utf16().chain(std::iter::once(0)).collect();
    // Best-effort: an older shell without this API must never block startup.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }
}

pub fn run(options: Options) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|e| format!("event loop: {e}"))?;
    let proxy = event_loop.create_proxy();
    // Release builds run one silent background update check at startup
    // (debug builds and HIVEFIELD_NO_UPDATE_CHECK=1 skip it). Failures are
    // logged only and never block or disturb startup.
    if updater::auto_check_enabled() {
        let check_proxy = proxy.clone();
        let current = updater::current_version();
        let _ = std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let result = updater::check_for_update(updater::REPO, &current, false);
                let _ = check_proxy.send_event(UserEvent::UpdateCheck {
                    result,
                    manual: false,
                });
            });
    }
    let mut app = App::new(options, proxy);
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop: {e}"))
}

#[allow(dead_code)]
fn _unused(_: &dyn EventSink, _: Key, _: SelectionMode) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> HashMap<PaneId, usize> {
        HashMap::from([(10, 0), (20, 1), (30, 2)])
    }

    fn items(enabled: &[bool]) -> Vec<MenuItem> {
        enabled
            .iter()
            .map(|e| MenuItem {
                action: MenuAction::Copy,
                label: "x".to_string(),
                shortcut: "",
                enabled: *e,
            })
            .collect()
    }

    #[test]
    fn sidebar_sources_put_default_first_then_visible_agents_and_shell() {
        let agents = agents::builtin_agents();
        let all = build_sidebar_sources(&agents, Some("claude"), None);
        assert_eq!(all[0].label, "Claude Code");
        assert!(all[0].is_default);
        assert!(matches!(all[0].source, SidebarSource::Agent(_)));
        assert_eq!(all.len(), agents.len() + 1, "every agent plus shell");
        assert!(matches!(all.last().unwrap().source, SidebarSource::Shell));
        assert!(!all[1].is_default);
        assert!(all.iter().skip(1).all(|r| r.label != "Claude Code"));
        let visible = vec!["codex".to_string(), "aider".to_string()];
        let some = build_sidebar_sources(&agents, Some("claude"), Some(&visible));
        let labels: Vec<&str> = some.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Claude Code", "Codex", "Aider", "Shell"]);
        let none = build_sidebar_sources(&agents, None, Some(&visible));
        let labels: Vec<&str> = none.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Codex", "Aider", "Shell"]);
        let empty = build_sidebar_sources(&agents, None, Some(&[]));
        assert_eq!(empty.len(), 1);
        assert!(matches!(empty[0].source, SidebarSource::Shell));
        let missing = build_sidebar_sources(&agents, Some("nope"), Some(&[]));
        assert_eq!(missing.len(), 1);
    }

    #[test]
    fn sidebar_drop_zone_picks_the_nearest_pane_edge() {
        let rect = layout::Rect::new(10.0, 20.0, 200.0, 100.0);
        // Anywhere in the left half splits left, even away from the extreme
        // edge; the same for the right half, top and bottom.
        assert_eq!(drop_zone(rect, 89.0, 70.0), (Axis::Horizontal, true));
        assert_eq!(drop_zone(rect, 110.0, 70.0), (Axis::Horizontal, false));
        assert_eq!(drop_zone(rect, 189.0, 70.0), (Axis::Horizontal, false));
        assert_eq!(drop_zone(rect, 110.0, 45.0), (Axis::Vertical, true));
        assert_eq!(drop_zone(rect, 110.0, 100.0), (Axis::Vertical, false));
        // The exact centre keeps the right-split fallback.
        assert_eq!(drop_zone(rect, 110.0, 70.0), (Axis::Horizontal, false));
        // Degenerate rectangles never divide by zero.
        let _ = drop_zone(layout::Rect::new(0.0, 0.0, 0.0, 0.0), 0.0, 0.0);
    }

    #[test]
    fn menu_navigation_skips_disabled_items_and_wraps() {
        let it = items(&[true, false, true, true]);
        assert_eq!(next_enabled(&it, None), Some(0));
        assert_eq!(next_enabled(&it, Some(0)), Some(2));
        assert_eq!(next_enabled(&it, Some(3)), Some(0));
        assert_eq!(prev_enabled(&it, None), Some(3));
        assert_eq!(prev_enabled(&it, Some(2)), Some(0));
        assert_eq!(prev_enabled(&it, Some(0)), Some(3));
        // All disabled / empty lists have no selection.
        assert_eq!(next_enabled(&items(&[false, false]), None), None);
        assert_eq!(prev_enabled(&items(&[false, false]), Some(0)), None);
        assert_eq!(next_enabled(&[], None), None);
        assert_eq!(prev_enabled(&[], Some(0)), None);
        // Single enabled item stays put.
        let one = items(&[false, true, false]);
        assert_eq!(next_enabled(&one, Some(1)), Some(1));
        assert_eq!(prev_enabled(&one, Some(1)), Some(1));
    }

    #[test]
    fn assignment_glyphs_cover_each_agent_state() {
        assert_eq!(assignment_glyph(Some(AgentState::Waiting)), "✋");
        assert_eq!(assignment_glyph(Some(AgentState::Working)), "●");
        assert_eq!(assignment_glyph(Some(AgentState::Idle)), "✓");
        assert_eq!(assignment_glyph(Some(AgentState::Starting)), "…");
        assert_eq!(assignment_glyph(Some(AgentState::Exited)), "✕");
        assert_eq!(assignment_glyph(None), "");
    }

    #[test]
    fn special_keys_map_to_expected_terminal_bytes() {
        let mut modes = hivefield_term::Modes::default();
        assert_eq!(special_key_bytes(SpecialKey::Esc, &modes), vec![0x1b]);
        assert_eq!(special_key_bytes(SpecialKey::Tab, &modes), vec![b'\t']);
        assert_eq!(special_key_bytes(SpecialKey::CtrlC, &modes), vec![0x03]);
        assert_eq!(special_key_bytes(SpecialKey::CtrlD, &modes), vec![0x04]);
        assert_eq!(special_key_bytes(SpecialKey::CtrlL, &modes), vec![0x0c]);
        assert_eq!(special_key_bytes(SpecialKey::CtrlZ, &modes), vec![0x1a]);
        assert_eq!(special_key_bytes(SpecialKey::Up, &modes), b"\x1b[A");
        assert_eq!(special_key_bytes(SpecialKey::End, &modes), b"\x1b[F");
        assert_eq!(special_key_bytes(SpecialKey::PageDown, &modes), b"\x1b[6~");
        assert_eq!(special_key_bytes(SpecialKey::Text("|"), &modes), b"|");
        // Application cursor mode is honoured for arrows.
        modes.app_cursor = true;
        assert_eq!(special_key_bytes(SpecialKey::Up, &modes), b"\x1bOA");
        assert_eq!(special_key_bytes(SpecialKey::Down, &modes), b"\x1bOB");
        // Labels and table stay in sync and have no duplicate labels.
        let mut labels: Vec<&str> = SPECIAL_KEYS.iter().map(|(l, _)| *l).collect();
        assert!(labels.contains(&"Esc") && labels.contains(&"Ctrl+C") && labels.contains(&"PgDn"));
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), SPECIAL_KEYS.len());
    }

    #[test]
    fn diagnostics_blob_is_sorted_key_value_lines() {
        let backend = vec![
            ("device".to_string(), "GPU".to_string()),
            ("backend".to_string(), "vulkan".to_string()),
        ];
        let extra: Vec<(&str, String)> = vec![
            ("zoom", "100%".to_string()),
            ("app", "hivefield".to_string()),
        ];
        let blob = build_diagnostics(&backend, &extra);
        assert_eq!(
            blob,
            "app: hivefield\nbackend: vulkan\ndevice: GPU\nzoom: 100%\n"
        );
        assert_eq!(build_diagnostics(&[], &[]), "");
    }

    #[test]
    fn palette_entries_lists_commands_then_matching_snippets() {
        let snippets = vec![
            Snippet {
                name: "git status".into(),
                text: "git status -sb".into(),
            },
            Snippet {
                name: "list files".into(),
                text: "ls -la".into(),
            },
        ];
        let all = palette_entries_all("", &snippets, &[], &[], &[]);
        assert_eq!(all.len(), commands::Command::ALL.len() + 2);
        assert!(matches!(
            all[0],
            PaletteEntry::Command {
                cmd: Command::NewTab,
                ..
            }
        ));
        assert_eq!(all.last().unwrap().label(), "Snippet: list files");
        assert_eq!(all.last().unwrap().shortcut(), "");
        let git = palette_entries_all("git", &snippets, &[], &[], &[]);
        assert!(git.iter().any(|e| e.label() == "Snippet: git status"));
        assert!(!git.iter().any(|e| e.label() == "Snippet: list files"));
        assert!(git.iter().any(|e| matches!(
            e,
            PaletteEntry::Command {
                cmd: Command::Git,
                ..
            }
        )));
        let snip = palette_entries_all("snippet list", &snippets, &[], &[], &[]);
        assert_eq!(
            snip,
            vec![PaletteEntry::Snippet {
                index: 1,
                label: "Snippet: list files".into()
            }]
        );
        assert!(palette_entries_all("snippet nothing", &snippets, &[], &[], &[]).is_empty());
        // No snippets configured: behaves like the command list alone.
        assert_eq!(palette_entries_all("split", &[], &[], &[], &[]).len(), 2);
        // Agents add a New-tab and a Split-right entry each.
        let agents = agents::builtin_agents();
        let agent_entries = palette_entries_all("agent codex", &snippets, &agents, &[], &[]);
        assert_eq!(agent_entries.len(), 2);
        assert_eq!(agent_entries[0].label(), "New tab: Codex");
        assert!(matches!(
            agent_entries[0],
            PaletteEntry::Agent { axis: None, .. }
        ));
        assert_eq!(agent_entries[1].label(), "Split right: Codex");
        assert!(matches!(
            agent_entries[1],
            PaletteEntry::Agent {
                axis: Some(Axis::Horizontal),
                ..
            }
        ));
        let all_agents = palette_entries_all("agent", &[], &agents, &[], &[]);
        assert_eq!(all_agents.len(), agents.len() * 2);
        assert!(palette_entries_all("agent no-such", &[], &agents, &[], &[]).is_empty());
    }

    #[test]
    fn palette_entries_appends_matching_plugin_commands_last() {
        use crate::nplugins::PluginCommand;
        let snippets = vec![Snippet {
            name: "git status".into(),
            text: "git status -sb".into(),
        }];
        let plugins = vec![
            PluginCommand {
                plugin_id: "hello".into(),
                plugin_name: "Hello".into(),
                plugin_version: "1.0.0".into(),
                id: "greet".into(),
                title: "Greet".into(),
                description: String::new(),
                command: "echo hi".into(),
            },
            PluginCommand {
                plugin_id: "split-tools".into(),
                plugin_name: "Split Tools".into(),
                plugin_version: "1.0.0".into(),
                id: "pane".into(),
                title: "Pane info".into(),
                description: String::new(),
                command: "echo pane".into(),
            },
        ];
        let all = palette_entries_all("", &snippets, &[], &[], &plugins);
        // Commands first, then snippet, then plugins in order.
        assert!(matches!(
            all[0],
            PaletteEntry::Command {
                cmd: Command::NewTab,
                ..
            }
        ));
        assert_eq!(all[all.len() - 3].label(), "Snippet: git status");
        assert_eq!(all[all.len() - 2].label(), "Plugin: Hello: Greet");
        assert_eq!(all[all.len() - 1].label(), "Plugin: Split Tools: Pane info");
        assert_eq!(all[all.len() - 1].shortcut(), "");
        let hello = palette_entries_all("plugin hello", &snippets, &[], &[], &plugins);
        assert_eq!(
            hello,
            vec![PaletteEntry::Plugin {
                index: 0,
                label: "Plugin: Hello: Greet".into()
            }]
        );
        let greet = palette_entries_all("greet", &snippets, &[], &[], &plugins);
        assert_eq!(greet.len(), 1);
        // A plugin whose name contains "split" is appended after the built-in
        // split commands, so the default selection still runs Split right.
        let split = palette_entries_all("split", &snippets, &[], &[], &plugins);
        assert!(matches!(
            split[0],
            PaletteEntry::Command {
                cmd: Command::SplitRight,
                ..
            }
        ));
        assert!(matches!(
            split[1],
            PaletteEntry::Command {
                cmd: Command::SplitDown,
                ..
            }
        ));
        assert!(matches!(split.last().unwrap(), PaletteEntry::Plugin { .. }));
        assert!(palette_entries_all("plugin zzz", &snippets, &[], &[], &plugins).is_empty());
    }

    #[test]
    fn palette_entries_include_env_profiles_for_new_tab_and_split() {
        let envs = vec![
            EnvProfile {
                name: "dev container".into(),
                kind: "docker".into(),
                ..Default::default()
            },
            EnvProfile {
                name: "prod".into(),
                kind: "ssh".into(),
                host: "example.com".into(),
                ..Default::default()
            },
        ];
        let dev = palette_entries_with_envs("env dev", &[], &[], &envs);
        assert_eq!(dev.len(), 2);
        assert_eq!(dev[0].label(), "Env: dev container (new tab)");
        assert_eq!(dev[0].shortcut(), "");
        assert!(matches!(
            dev[0],
            PaletteEntry::Env {
                index: 0,
                axis: None,
                ..
            }
        ));
        assert_eq!(dev[1].label(), "Env: dev container (split right)");
        assert!(matches!(
            dev[1],
            PaletteEntry::Env {
                index: 0,
                axis: Some(Axis::Horizontal),
                ..
            }
        ));
        let prod = palette_entries_with_envs("env prod", &[], &[], &envs);
        assert_eq!(prod.len(), 2);
        assert!(prod.iter().all(|e| e.label().starts_with("Env: prod")));
        let all = palette_entries_with_envs("env", &[], &[], &envs);
        // Four launch entries plus the two "Add … environment…" commands.
        assert_eq!(
            all.iter()
                .filter(|e| matches!(e, PaletteEntry::Env { .. }))
                .count(),
            4
        );
        assert_eq!(all.len(), 6);
        let no_profiles = palette_entries_with_envs("env", &[], &[], &[]);
        assert_eq!(no_profiles.len(), 2);
        assert!(no_profiles
            .iter()
            .all(|e| matches!(e, PaletteEntry::Command { .. })));
        // Removal entries only appear when the query mentions "remove", so
        // listing environments is unchanged.
        let remove = palette_entries_with_envs("remove env dev", &[], &[], &envs);
        assert_eq!(remove.len(), 1);
        assert_eq!(remove[0].label(), "Remove env: dev container");
        assert!(matches!(
            remove[0],
            PaletteEntry::RemoveEnv { index: 0, .. }
        ));
        assert!(
            palette_entries_with_envs("remove env prod", &[], &[], &envs)
                .iter()
                .all(|e| e.label() == "Remove env: prod")
        );
        // The persistent-sessions toggle is discoverable in the palette.
        assert!(palette_entries_all("persistent", &[], &[], &[], &[])
            .iter()
            .any(|e| matches!(
                e,
                PaletteEntry::Command {
                    cmd: Command::PersistentSessions,
                    ..
                }
            )));
    }

    #[test]
    fn prompt_target_finds_previous_and_next_marks() {
        let marks = [3, 10, 20, 35];
        assert_eq!(prompt_target(&marks, 40, false), Some(35));
        assert_eq!(prompt_target(&marks, 40, true), None);
        assert_eq!(prompt_target(&marks, 20, false), Some(10));
        assert_eq!(prompt_target(&marks, 20, true), Some(35));
        assert_eq!(prompt_target(&marks, 0, false), None);
        assert_eq!(prompt_target(&marks, 0, true), Some(3));
        assert_eq!(prompt_target(&[], 5, false), None);
        assert_eq!(prompt_target(&[], 5, true), None);
        // Duplicate marks (same line) do not confuse navigation.
        let dup = [5, 5, 9];
        assert_eq!(prompt_target(&dup, 9, false), Some(5));
        assert_eq!(prompt_target(&dup, 6, false), Some(5));
        assert_eq!(prompt_target(&dup, 5, true), Some(9));
    }

    #[test]
    fn mouse_multi_click_selections_copy_but_single_click_does_not() {
        let click = Selection::new(2, 3, SelectionMode::Simple);
        assert!(is_single_click(&click));
        let drag = Selection {
            anchor: (2, 3),
            focus: (2, 5),
            mode: SelectionMode::Simple,
        };
        assert!(!is_single_click(&drag));
        let word = Selection::word_at(&Term::new(10, 2), 0, 0).unwrap();
        assert!(!is_single_click(&word));
        let line = Selection::line_at(1, 0);
        assert!(!is_single_click(&line));
    }

    #[test]
    fn snapshot_and_restore_roundtrip_a_nested_split_tree() {
        let mut live = layout::Layout::leaf(10);
        live.split(10, 20, Axis::Horizontal);
        live.split(20, 30, Axis::Vertical);
        if let layout::Layout::Split { ratio, .. } = &mut live {
            *ratio = 0.33;
        }
        let saved = snapshot_layout(&live, &ids());
        // Leaf order is preserved: 10 -> 0, 20 -> 1, 30 -> 2.
        if let SavedLayout::Split {
            axis,
            ratio,
            first,
            second,
        } = &saved
        {
            assert_eq!(*axis, SavedAxis::Horizontal);
            assert!((ratio - 0.33).abs() < 1e-6);
            assert_eq!(**first, SavedLayout::Leaf(0));
            match &**second {
                SavedLayout::Split {
                    axis,
                    first,
                    second,
                    ..
                } => {
                    assert_eq!(*axis, SavedAxis::Vertical);
                    assert_eq!(**first, SavedLayout::Leaf(1));
                    assert_eq!(**second, SavedLayout::Leaf(2));
                }
                other => panic!("unexpected {other:?}"),
            }
        } else {
            panic!("expected a split, got {saved:?}");
        }
        let reverse: HashMap<usize, PaneId> = HashMap::from([(0, 10), (1, 20), (2, 30)]);
        let restored = restore_layout(&saved, &reverse).expect("restore");
        assert_eq!(restored, live);
        assert_eq!(
            restored
                .rects(layout::Rect::new(0.0, 0.0, 100.0, 80.0))
                .len(),
            3
        );
    }

    #[test]
    fn restore_layout_rejects_missing_panes_and_clamps_ratios() {
        let map: HashMap<usize, PaneId> = HashMap::from([(0, 10)]);
        let saved = SavedLayout::Split {
            axis: SavedAxis::Horizontal,
            ratio: 50.0,
            first: Box::new(SavedLayout::Leaf(0)),
            second: Box::new(SavedLayout::Leaf(1)),
        };
        assert!(restore_layout(&saved, &map).is_none(), "leaf 1 has no pane");
        let single = SavedLayout::Split {
            axis: SavedAxis::Vertical,
            ratio: f32::NAN,
            first: Box::new(SavedLayout::Leaf(0)),
            second: Box::new(SavedLayout::Leaf(0)),
        };
        match restore_layout(&single, &map).unwrap() {
            layout::Layout::Split { ratio, .. } => assert_eq!(ratio, 0.5),
            other => panic!("unexpected {other:?}"),
        }
    }

    fn sample_update_info(version: &str) -> updater::UpdateInfo {
        updater::UpdateInfo {
            version: version.to_string(),
            tag: format!("v{version}"),
            name: Some(format!("hiveField {version}")),
            notes: Some("- Fixed things\n- Added updates UI".to_string()),
            prerelease: false,
            asset: updater::ReleaseAsset {
                name: "hivefield-linux-x86_64.tar.gz".to_string(),
                url: "https://example.invalid/asset".to_string(),
                size: 42,
            },
            checksums_url: "https://example.invalid/checksums.txt".to_string(),
        }
    }

    #[test]
    fn update_ui_state_offers_install_actions_for_the_right_phases() {
        let info = sample_update_info("0.3.0");
        let idle = UpdateUiState::Idle;
        assert!(!idle.is_busy());
        assert_eq!(idle.install_action(), None);
        assert!(!idle.is_error());
        assert!(idle.status_text().contains("Not checked"));

        let available = UpdateUiState::Available(info.clone());
        assert_eq!(
            available.install_action(),
            Some(UpdateInstallAction::Download(info.clone()))
        );
        assert!(available.status_text().contains("0.3.0"));
        assert_eq!(available.install_button_label(), "Download & install");

        for busy in [
            UpdateUiState::Checking,
            UpdateUiState::Downloading(info.clone()),
            UpdateUiState::Installing {
                info: info.clone(),
                staged: PathBuf::from("/tmp/staged"),
            },
        ] {
            assert!(busy.is_busy());
            assert_eq!(busy.install_action(), None);
        }
        assert_eq!(
            UpdateUiState::Checking.status_text(),
            "Checking for updates…"
        );
        assert!(UpdateUiState::UpToDate
            .status_text()
            .contains(&updater::current_version()));

        let staged = PathBuf::from("/tmp/updates/0.3.0/staged/hivefield");
        let apply_failed = UpdateUiState::Failed {
            message: "download ok but install failed".to_string(),
            info: Some(info.clone()),
            staged: Some(staged.clone()),
        };
        assert!(apply_failed.is_error());
        assert_eq!(
            apply_failed.install_action(),
            Some(UpdateInstallAction::Apply {
                info: info.clone(),
                staged,
            })
        );
        assert_eq!(apply_failed.install_button_label(), "Install update");

        let download_failed = UpdateUiState::Failed {
            message: "network down".to_string(),
            info: Some(info.clone()),
            staged: None,
        };
        assert_eq!(
            download_failed.install_action(),
            Some(UpdateInstallAction::Download(info))
        );
        assert_eq!(download_failed.install_button_label(), "Download & install");

        let check_failed = UpdateUiState::Failed {
            message: "offline".to_string(),
            info: None,
            staged: None,
        };
        assert_eq!(check_failed.install_action(), None);
        assert_eq!(check_failed.status_text(), "offline");

        let installed = UpdateUiState::Installed {
            version: "0.3.0".to_string(),
            path: PathBuf::from("/usr/local/bin/hivefield"),
        };
        assert_eq!(installed.install_action(), None);
        assert_eq!(installed.install_button_label(), "Installed ✓");
        assert!(installed.status_text().contains("Restart"));
    }

    #[test]
    fn settings_pages_have_unique_tab_indices() {
        let pages = [
            SettingsPage::General,
            SettingsPage::Agents,
            SettingsPage::Snippets,
            SettingsPage::Envs,
            SettingsPage::Plugins,
            SettingsPage::Keybindings,
            SettingsPage::Updates,
        ];
        for (i, page) in pages.iter().enumerate() {
            assert_eq!(page.tab_index(), i);
        }
    }

    #[test]
    fn snapshot_assigns_indices_in_layout_order_not_id_order() {
        let mut live = layout::Layout::leaf(30);
        live.split(30, 10, Axis::Horizontal);
        let saved = snapshot_layout(&live, &ids());
        match saved {
            SavedLayout::Split { first, second, .. } => {
                assert_eq!(*first, SavedLayout::Leaf(2)); // pane 30 -> index 2
                assert_eq!(*second, SavedLayout::Leaf(0)); // pane 10 -> index 0
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
