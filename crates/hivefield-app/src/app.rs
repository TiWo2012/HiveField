//! Windowed application: winit event loop, Vulkan swapping, PTY wiring and
//! the custom-drawn UI (tab bar, status bar, search bar, palette, help).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hivefield_gfx::{ClearValue, Rhi, SurfaceId, SurfaceTarget, WindowTarget};
use hivefield_gfx_vk::{VkBackend, VkOptions};
use hivefield_render::{CellMetrics, Rect as DrawRect, Renderer, Rgba, TerminalStyle, TerminalView, Theme};
use hivefield_term::{encode_key, encode_mouse, encode_paste, Key, Mods, MouseButton, MouseEventKind, Search, Selection, SelectionMode, Term};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton as WinitMouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

use crate::commands::{self, Command};
use crate::keys;
use crate::layout::{self, Axis, PaneId, Tab};
use crate::session::{spawn_session, EventSink, Session, SpawnOptions, UserEvent};
use crate::ui::{self, Box2, TabHit};
use crate::Options;

const BLINK: Duration = Duration::from_millis(530);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const UI_PX: f32 = 13.0;
const TERM_PX: f32 = 15.0;
const TERM_LINE_HEIGHT: f32 = 1.3;

struct PaneState {
    term: Term,
    session: Session,
    title: String,
    scroll_offset: usize,
    selection: Option<Selection>,
    select_dragging: bool,
    exited: Option<i32>,
    cols: usize,
    rows: usize,
    had_output: bool,
}

struct SearchUi {
    query: String,
    case_sensitive: bool,
    regex: bool,
    result: Option<Search>,
    error: Option<String>,
    pane: PaneId,
}

struct PaletteUi {
    query: String,
    selected: usize,
    scroll: usize,
    items: Vec<Command>,
}

#[derive(Clone, Copy)]
struct CellHit {
    row: usize,
    col: usize,
    abs_line: usize,
}

#[derive(Clone)]
enum Drag {
    Divider(Vec<bool>),
    Selection(PaneId),
}

pub struct App {
    options: Options,
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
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
    palette: Option<PaletteUi>,
    help_open: bool,
    cursor_on: bool,
    last_blink: Instant,
    needs_redraw: bool,
    pointer: (f32, f32),
    drag: Option<Drag>,
    clipboard: Option<arboard::Clipboard>,
    modifiers: ModifiersState,
    window_focused: bool,
    last_click: Option<(Instant, PaneId, usize, usize, u8)>,
    pane_rects: HashMap<PaneId, layout::Rect>,
    last_title: String,
    quit: bool,
}

impl App {
    pub fn new(options: Options, proxy: EventLoopProxy<UserEvent>) -> Self {
        let themes = Theme::all();
        let theme_index = options
            .theme
            .as_deref()
            .and_then(|name| themes.iter().position(|t| t.name.eq_ignore_ascii_case(name)))
            .unwrap_or(0);
        Self {
            options,
            proxy,
            window: None,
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
            zoom: 1.0,
            theme_index,
            search: None,
            palette: None,
            help_open: false,
            cursor_on: true,
            last_blink: Instant::now(),
            needs_redraw: true,
            pointer: (0.0, 0.0),
            drag: None,
            clipboard: None,
            modifiers: ModifiersState::empty(),
            window_focused: true,
            last_click: None,
            pane_rects: HashMap::new(),
            last_title: String::new(),
            quit: false,
        }
    }

    // ---- geometry ----

    fn content_rect(&self) -> layout::Rect {
        let top = ui::TOP_BAR * self.scale;
        let bottom = ui::STATUS_BAR * self.scale;
        layout::Rect::new(0.0, top, self.width as f32, (self.height as f32 - top - bottom).max(0.0))
    }

    fn tab_bar_box(&self) -> Box2 {
        Box2::new(0.0, 0.0, self.width as f32, ui::TOP_BAR * self.scale)
    }

    fn term_style(&self) -> TerminalStyle {
        TerminalStyle {
            px: TERM_PX * self.zoom * self.scale,
            line_height: TERM_LINE_HEIGHT,
            bold_weight: 700,
            italic: false,
            family: None,
        }
    }

    fn ui_px(&self, base: f32) -> f32 {
        base * self.scale
    }

    fn metrics(&mut self) -> CellMetrics {
        let style = self.term_style();
        match self.renderer.as_mut() {
            Some(r) => r.cell_metrics(&style),
            None => CellMetrics { width: 9.0 * self.zoom * self.scale, height: 19.5 * self.zoom * self.scale, ascent: 12.0 },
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
            if let Some((_, rect)) = tab.layout.rects(area).into_iter().find(|(id, _)| *id == tab.active) {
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
            .layout
            .rects(self.content_rect())
            .into_iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(id, _)| id)
    }

    fn cell_at(&mut self, pane: PaneId, x: f32, y: f32) -> Option<CellHit> {
        let rect = *self.pane_rects.get(&pane)?;
        let m = self.metrics();
        let pane_state = self.panes.get(&pane)?;
        let cols = ((rect.w / m.width).floor() as usize).max(1).min(pane_state.term.cols());
        let rows = ((rect.h / m.height).floor() as usize).max(1).min(pane_state.term.rows());
        let col = (((x - rect.x) / m.width).floor() as isize).clamp(0, cols as isize - 1) as usize;
        let row = (((y - rect.y) / m.height).floor() as isize).clamp(0, rows as isize - 1) as usize;
        let sb = pane_state.term.scrollback_len();
        let offset = pane_state.scroll_offset.min(sb);
        let abs_line = sb - offset + row;
        Some(CellHit { row, col, abs_line })
    }

    // ---- panes / tabs ----

    fn spawn_pane(&mut self, cols: usize, rows: usize) -> Result<PaneId, String> {
        let id = self.next_pane;
        let cwd = self.options.cwd.clone().or_else(|| std::env::current_dir().ok());
        let mut opts = SpawnOptions::default_shell(cols as u16, rows as u16, cwd);
        if let Some(shell) = &self.options.shell {
            opts.program = shell.clone();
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
                title: String::new(),
                scroll_offset: 0,
                selection: None,
                select_dragging: false,
                exited: None,
                cols,
                rows,
                had_output: false,
            },
        );
        Ok(id)
    }

    fn new_tab(&mut self) {
        let (cols, rows) = self.default_grid();
        match self.spawn_pane(cols, rows) {
            Ok(id) => {
                self.tabs.push(Tab::new(id));
                self.active_tab = self.tabs.len() - 1;
                self.focus_changed();
            }
            Err(e) => log::error!("could not start shell: {e}"),
        }
    }

    fn split_active(&mut self, axis: Axis) {
        let Some(tab) = self.tabs.get(self.active_tab) else { return };
        let area = self.content_rect();
        let Some((_, rect)) = tab.layout.rects(area).into_iter().find(|(id, _)| *id == tab.active) else { return };
        // Approximate the new pane's share of the split.
        let ratio = 0.5f32;
        let new_rect = match axis {
            Axis::Horizontal => layout::Rect::new(rect.x + rect.w * ratio, rect.y, rect.w * (1.0 - ratio), rect.h),
            Axis::Vertical => layout::Rect::new(rect.x, rect.y + rect.h * ratio, rect.w, rect.h * (1.0 - ratio)),
        };
        let (cols, rows) = self.grid_for_rect(new_rect);
        match self.spawn_pane(cols, rows) {
            Ok(id) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if !tab.split_active(id, axis) {
                        if let Some(mut p) = self.panes.remove(&id) {
                            p.session.kill();
                        }
                    }
                }
                self.focus_changed();
            }
            Err(e) => log::error!("could not start shell: {e}"),
        }
    }

    fn close_active_pane(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else { return };
        let id = tab.active;
        let tab_stays = tab.remove_pane(id);
        if let Some(mut p) = self.panes.remove(&id) {
            p.session.kill();
        }
        if !tab_stays {
            self.tabs.remove(self.active_tab);
            if self.tabs.is_empty() {
                self.new_tab();
                return;
            }
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        }
        self.focus_changed();
    }

    fn restart_pane(&mut self, pane: PaneId) {
        let Some((cols, rows)) = self.panes.get(&pane).map(|p| (p.cols, p.rows)) else { return };
        let cwd = self.options.cwd.clone().or_else(|| std::env::current_dir().ok());
        let mut opts = SpawnOptions::default_shell(cols as u16, rows as u16, cwd);
        if let Some(shell) = &self.options.shell {
            opts.program = shell.clone();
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
                }
                self.needs_redraw = true;
            }
            Err(e) => log::error!("restart failed: {e}"),
        }
    }

    fn focus_changed(&mut self) {
        self.search = None;
        self.drag = None;
        self.needs_redraw = true;
    }

    fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() && index != self.active_tab {
            self.active_tab = index;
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
        let Some(id) = self.active_pane_id() else { return };
        let Some(pane) = self.panes.get(&id) else { return };
        let Some(sel) = pane.selection else { return };
        let text = sel.text(&pane.term);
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
        let Some(id) = self.active_pane_id() else { return };
        let Some(text) = self.clipboard().and_then(|cb| cb.get_text().ok()) else { return };
        if let Some(pane) = self.panes.get_mut(&id) {
            if pane.exited.is_some() {
                return;
            }
            let bytes = encode_paste(&text, pane.term.modes().bracketed_paste);
            pane.session.write(&bytes);
            pane.scroll_offset = 0;
            self.needs_redraw = true;
        }
    }

    // ---- search ----

    fn open_search(&mut self) {
        let Some(pane) = self.active_pane_id() else { return };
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
                    result: None,
                    error: None,
                    pane,
                });
            }
        }
        self.needs_redraw = true;
    }

    fn update_search(&mut self) {
        let Some(ui) = self.search.as_mut() else { return };
        let pane_id = ui.pane;
        let Some(pane) = self.panes.get(&pane_id) else {
            ui.result = None;
            return;
        };
        if ui.query.is_empty() {
            ui.result = Some(Search::new("", ui.case_sensitive, ui.regex).map(|mut s| {
                s.clear();
                s
            }).unwrap_or_else(|_| Search::new("", false, false).expect("empty search")));
            ui.error = None;
            return;
        }
        match Search::new(&ui.query, ui.case_sensitive, ui.regex) {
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
        // Jump to the current match if it is in scrollback.
        let jump = ui.result.as_ref().and_then(|s| s.current()).map(|m| (m.line, pane.term.scrollback_len()));
        if let (Some((line, sb)), Some(pane)) = (jump, self.panes.get_mut(&pane_id)) {
            if line < sb {
                let want = sb - line;
                pane.scroll_offset = want.min(sb);
            }
        }
    }

    fn search_navigate(&mut self, forward: bool) {
        let Some(ui) = self.search.as_mut() else { return };
        let Some(result) = ui.result.as_mut() else { return };
        let line = if forward { result.next().map(|m| m.line) } else { result.prev().map(|m| m.line) };
        let pane_id = ui.pane;
        if let (Some(line), Some(pane)) = (line, self.panes.get_mut(&pane_id)) {
            let sb = pane.term.scrollback_len();
            if line < sb {
                pane.scroll_offset = (sb - line).min(sb);
            } else {
                pane.scroll_offset = 0;
            }
        }
    }

    fn search_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if self.search.is_none() {
            return false;
        }
        if keys::shortcut(key, mods).is_some() {
            return false;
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
            self.palette = Some(PaletteUi { query: String::new(), selected: 0, scroll: 0, items: commands::palette_items("") });
        }
        self.needs_redraw = true;
    }

    fn refilter_palette(&mut self) {
        if let Some(p) = self.palette.as_mut() {
            p.items = commands::palette_items(&p.query);
            p.selected = 0;
            p.scroll = 0;
        }
    }

    fn palette_key(&mut self, key: &WKey, mods: ModifiersState, event_loop: &ActiveEventLoop) -> bool {
        if self.palette.is_none() {
            return false;
        }
        if keys::shortcut(key, mods).is_some() {
            return false;
        }
        let ctrl_or_alt = mods.control_key() || mods.alt_key() || mods.super_key();
        match key {
            WKey::Named(NamedKey::Escape) => self.palette = None,
            WKey::Named(NamedKey::Enter) => {
                let cmd = self.palette.as_ref().and_then(|p| p.items.get(p.selected).copied());
                self.palette = None;
                if let Some(cmd) = cmd {
                    self.run_command(cmd, event_loop);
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
            Command::SplitRight => {
                self.help_open = false;
                self.split_active(Axis::Horizontal);
            }
            Command::SplitDown => {
                self.help_open = false;
                self.split_active(Axis::Vertical);
            }
            Command::ClosePane => self.close_active_pane(),
            Command::NextTab => self.cycle_tab(1),
            Command::PrevTab => self.cycle_tab(-1),
            Command::Copy => self.copy_selection(),
            Command::Paste => self.paste_clipboard(),
            Command::Find => self.open_search(),
            Command::Palette => self.open_palette(),
            Command::NextTheme => {
                let themes = Theme::all();
                self.theme_index = (self.theme_index + 1) % themes.len();
                self.theme = themes[self.theme_index].clone();
                self.needs_redraw = true;
            }
            Command::ZoomIn => {
                self.zoom = (self.zoom * 1.1).min(3.0);
                self.needs_redraw = true;
            }
            Command::ZoomOut => {
                self.zoom = (self.zoom / 1.1).max(0.5);
                self.needs_redraw = true;
            }
            Command::ZoomReset => {
                self.zoom = 1.0;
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

    fn on_pty_output(&mut self, pane: PaneId, data: &[u8]) {
        let Some(p) = self.panes.get_mut(&pane) else { return };
        p.term.feed(data);
        p.had_output = true;
        let responses = p.term.take_responses();
        if !responses.is_empty() {
            p.session.write(&responses);
        }
        for event in p.term.take_events() {
            match event {
                hivefield_term::TermEvent::Title(t) => {
                    p.title = t;
                }
                hivefield_term::TermEvent::ClipboardStore(text) => {
                    if let Some(cb) = self.clipboard.as_mut() {
                        let _ = cb.set_text(text);
                    }
                }
                _ => {}
            }
        }
        if let Some(ui) = self.search.as_mut() {
            if ui.pane == pane && !ui.query.is_empty() {
                let query = ui.query.clone();
                let case_sensitive = ui.case_sensitive;
                let regex = ui.regex;
                let Some(pane_ref) = self.panes.get(&pane) else { return };
                if let Ok(mut search) = Search::new(&query, case_sensitive, regex) {
                    let sb = pane_ref.term.scrollback_len();
                    let preferred = sb.saturating_sub(pane_ref.scroll_offset) + pane_ref.term.cursor().row;
                    search.run(&pane_ref.term, preferred);
                    if let Some(ui) = self.search.as_mut() {
                        ui.result = Some(search);
                    }
                }
            }
        }
        self.needs_redraw = true;
    }

    fn on_pty_exit(&mut self, pane: PaneId, code: Option<i32>) {
        let Some(p) = self.panes.get_mut(&pane) else { return };
        p.exited = p.session.poll_exit().or(code).or(Some(0));
        self.needs_redraw = true;
    }

    fn handle_key(&mut self, event: KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = self.modifiers;
        let key = event.logical_key.clone();
        if self.help_open {
            let closes = matches!(key, WKey::Named(NamedKey::Escape) | WKey::Named(NamedKey::F1)) || keys::shortcut(&key, mods) == Some(Command::Help);
            if closes {
                self.help_open = false;
                self.needs_redraw = true;
                return;
            }
            if keys::shortcut(&key, mods).is_none() {
                return;
            }
        }
        if self.palette.is_some() && self.palette_key(&key, mods, event_loop) {
            return;
        }
        if self.search.is_some() && self.search_key(&key, mods) {
            return;
        }
        if let Some(cmd) = keys::shortcut(&key, mods) {
            self.run_command(cmd, event_loop);
            return;
        }
        let Some(pane_id) = self.active_pane_id() else { return };
        let exited = self.panes.get(&pane_id).map(|p| p.exited.is_some()).unwrap_or(false);
        if exited {
            if matches!(key, WKey::Named(NamedKey::Enter)) {
                self.restart_pane(pane_id);
            }
            return;
        }
        let Some((k, m)) = keys::to_terminal_key(&key, mods) else { return };
        if let Some(pane) = self.panes.get_mut(&pane_id) {
            if let Some(bytes) = encode_key(k, m, pane.term.modes()) {
                pane.session.write(&bytes);
                pane.scroll_offset = 0;
                self.needs_redraw = true;
            }
        }
    }

    fn on_ime_commit(&mut self, text: &str) {
        if self.palette.is_some() || self.search.is_some() {
            return;
        }
        let Some(pane_id) = self.active_pane_id() else { return };
        if let Some(pane) = self.panes.get_mut(&pane_id) {
            if pane.exited.is_some() || text.is_empty() {
                return;
            }
            pane.session.write(text.as_bytes());
            pane.scroll_offset = 0;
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

    fn send_mouse(&mut self, pane: PaneId, kind: MouseEventKind, button: MouseButton, col: usize, row: usize) {
        let mods = self.modifiers;
        let m = Mods::new(mods.shift_key(), mods.alt_key(), mods.control_key(), mods.super_key());
        if let Some(p) = self.panes.get_mut(&pane) {
            if let Some(bytes) = encode_mouse(kind, button, col, row, m, p.term.modes()) {
                p.session.write(&bytes);
            }
        }
    }

    fn on_mouse_input(&mut self, state: ElementState, button: WinitMouseButton, event_loop: &ActiveEventLoop) {
        let (x, y) = self.pointer;
        let Some(mb) = self.mouse_button(button) else { return };
        let left = mb == MouseButton::Left;
        match state {
            ElementState::Pressed => {
                if left && self.palette.is_none() && self.help_open {
                    self.help_open = false;
                    self.needs_redraw = true;
                    return;
                }
                // Tab bar.
                let bar = self.tab_bar_box();
                if left && bar.contains(x, y) {
                    let widths: Vec<f32> = self.tabs.iter().map(|t| self.tab_title(t)).collect::<Vec<_>>().iter().map(|s| self.measure_ui(s, UI_PX, 500)).collect();
                    let (rects, plus) = ui::tab_layout(&widths, bar);
                    match ui::tab_hit(&rects, plus, x, y) {
                        TabHit::Tab(i) => {
                            self.select_tab(i);
                            return;
                        }
                        TabHit::NewTab => {
                            self.new_tab();
                            return;
                        }
                        TabHit::None => return,
                    }
                }
                if y < self.content_rect().y || y > self.content_rect().y + self.content_rect().h {
                    return;
                }
                // Search bar click stays in the search bar.
                if let Some(ui) = self.search.as_ref() {
                    let sb = ui::search_bar(self.width as f32, ui::TOP_BAR * self.scale);
                    if sb.contains(x, y) {
                        return;
                    }
                    self.search = None;
                }
                // Divider drag.
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    if let Some((path, _)) = tab.layout.divider_at(self.content_rect(), x, y) {
                        self.drag = Some(Drag::Divider(path));
                        return;
                    }
                }
                let Some(pane) = self.pane_at(x, y) else { return };
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if tab.active != pane {
                        tab.active = pane;
                        self.search = None;
                    }
                }
                if !left {
                    if let Some(hit) = self.cell_at(pane, x, y) {
                        self.send_mouse(pane, MouseEventKind::Press, mb, hit.col, hit.row);
                    }
                    return;
                }
                let exited = self.panes.get(&pane).map(|p| p.exited.is_some()).unwrap_or(false);
                if exited {
                    self.restart_pane(pane);
                    return;
                }
                let mouse_mode = self.panes.get(&pane).map(|p| p.term.modes().mouse).unwrap_or(hivefield_term::MouseMode::None);
                if mouse_mode != hivefield_term::MouseMode::None {
                    if let Some(hit) = self.cell_at(pane, x, y) {
                        self.send_mouse(pane, MouseEventKind::Press, mb, hit.col, hit.row);
                    }
                    return;
                }
                // Selection.
                let Some(hit) = self.cell_at(pane, x, y) else { return };
                let now = Instant::now();
                let count = match self.last_click {
                    Some((t, p, r, c, n)) if p == pane && r == hit.row && c == hit.col && now.duration_since(t) <= DOUBLE_CLICK => (n % 3) + 1,
                    _ => 1,
                };
                self.last_click = Some((now, pane, hit.row, hit.col, count));
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.selection = match count {
                        2 => Selection::word_at(&p.term, hit.abs_line, hit.col),
                        3 => Some(Selection::line_at(hit.abs_line, hit.col)),
                        _ => Some(Selection::new(hit.abs_line, hit.col, SelectionMode::Simple)),
                    };
                    p.select_dragging = count == 1;
                }
                self.drag = Some(Drag::Selection(pane));
                self.needs_redraw = true;
            }
            ElementState::Released => {
                if !left {
                    let Some(pane) = self.pane_at(x, y) else { return };
                    if let Some(hit) = self.cell_at(pane, x, y) {
                        self.send_mouse(pane, MouseEventKind::Release, mb, hit.col, hit.row);
                    }
                    return;
                }
                if let Some(Drag::Selection(pane)) = self.drag.take() {
                    if let Some(p) = self.panes.get_mut(&pane) {
                        p.select_dragging = false;
                    }
                    let mouse_mode = self.panes.get(&pane).map(|p| p.term.modes().mouse).unwrap_or(hivefield_term::MouseMode::None);
                    if mouse_mode != hivefield_term::MouseMode::None {
                        if let Some(hit) = self.cell_at(pane, x, y) {
                            self.send_mouse(pane, MouseEventKind::Release, MouseButton::Left, hit.col, hit.row);
                        }
                    }
                } else if let Some(pane) = self.pane_at(x, y) {
                    let mouse_mode = self.panes.get(&pane).map(|p| p.term.modes().mouse).unwrap_or(hivefield_term::MouseMode::None);
                    if mouse_mode != hivefield_term::MouseMode::None {
                        if let Some(hit) = self.cell_at(pane, x, y) {
                            self.send_mouse(pane, MouseEventKind::Release, MouseButton::Left, hit.col, hit.row);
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
        match self.drag.clone() {
            Some(Drag::Divider(path)) => {
                let area = self.content_rect();
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if tab.layout.drag_divider(area, &path, x, y) {
                        self.needs_redraw = true;
                    }
                }
            }
            Some(Drag::Selection(pane)) => {
                let dragging = self.panes.get(&pane).map(|p| p.select_dragging).unwrap_or(false);
                if !dragging {
                    return;
                }
                let Some(hit) = self.cell_at(pane, x, y) else { return };
                if let Some(p) = self.panes.get_mut(&pane) {
                    if let Some(sel) = p.selection.as_mut() {
                        sel.extend_to(hit.abs_line, hit.col);
                        self.needs_redraw = true;
                    }
                }
            }
            None => {
                // Drag-reporting modes (1002/1003) with the button held.
                if let Some(pane) = self.pane_at(x, y) {
                    let mode = self.panes.get(&pane).map(|p| p.term.modes().mouse).unwrap_or(hivefield_term::MouseMode::None);
                    if matches!(mode, hivefield_term::MouseMode::Drag | hivefield_term::MouseMode::Motion) {
                        if let Some(hit) = self.cell_at(pane, x, y) {
                            let button = if mode == hivefield_term::MouseMode::Motion { MouseButton::None } else { MouseButton::Left };
                            self.send_mouse(pane, MouseEventKind::Motion, button, hit.col, hit.row);
                        }
                    }
                }
            }
        }
    }

    fn on_mouse_wheel(&mut self, delta: MouseScrollDelta) {
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => p.y as f32 / 24.0,
        };
        if lines == 0.0 {
            return;
        }
        let (x, y) = self.pointer;
        let Some(pane) = self.pane_at(x, y) else { return };
        let mouse_mode = self.panes.get(&pane).map(|p| p.term.modes().mouse).unwrap_or(hivefield_term::MouseMode::None);
        if mouse_mode != hivefield_term::MouseMode::None {
            let button = if lines > 0.0 { MouseButton::WheelUp } else { MouseButton::WheelDown };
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
        let base = pane
            .map(|p| if p.title.is_empty() { "shell".to_string() } else { p.title.clone() })
            .unwrap_or_else(|| "shell".to_string());
        if pane.map(|p| p.exited.is_some()).unwrap_or(false) {
            format!("{base} (exited)")
        } else {
            base
        }
    }

    fn render(&mut self) {
        let Some(window) = self.window.clone() else { return };
        let size = window.inner_size();
        self.width = size.width;
        self.height = size.height;
        self.scale = window.scale_factor() as f32;
        if self.width == 0 || self.height == 0 {
            return;
        }
        let Some(surface) = self.surface else { return };
        let Some(mut renderer) = self.renderer.take() else { return };
        let theme = self.theme.clone();
        let scale = self.scale;
        let content = self.content_rect();
        let style = self.term_style();
        let metrics = renderer.cell_metrics(&style);
        let active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
        let rects: Vec<(PaneId, layout::Rect)> = self
            .tabs
            .get(active_tab)
            .map(|t| t.layout.rects(content))
            .unwrap_or_default();
        let dividers: Vec<(layout::Rect, Axis)> = self.tabs.get(active_tab).map(|t| t.layout.dividers(content)).unwrap_or_default();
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
            let Some(p) = self.panes.get(id) else { continue };
            let view = TerminalView {
                scroll_offset: p.scroll_offset,
                selection: p.selection,
                search: if search_pane == Some(*id) { self.search.as_ref().and_then(|s| s.result.as_ref()) } else { None },
                focused: self.window_focused && active_pane == Some(*id),
                cursor_on: self.cursor_on,
                theme: Some(&theme),
            };
            let draw_rect = DrawRect::new(rect.x, rect.y, rect.w, rect.h);
            renderer.draw_terminal(&p.term, draw_rect, &style, &view);
        }
        for (rect, _) in &dividers {
            renderer.fill_rect(DrawRect::new(rect.x, rect.y, rect.w, rect.h), theme.chrome_bg);
        }

        // ---- tab bar ----
        let bar = self.tab_bar_box();
        renderer.fill_rect(DrawRect::new(bar.x, bar.y, bar.w, bar.h), theme.chrome_bg);
        let titles: Vec<String> = self.tabs.iter().map(|t| self.tab_title(t)).collect();
        let widths: Vec<f32> = titles.iter().map(|t| renderer.text_width(t, UI_PX * scale, 500)).collect();
        let (tab_rects, plus_rect) = ui::tab_layout(&widths, bar);
        for (i, tab_rect) in tab_rects.iter().enumerate() {
            let active = i == active_tab;
            if active {
                renderer.fill_rect(DrawRect::new(tab_rect.x, tab_rect.y, tab_rect.w, tab_rect.h), theme.bg);
                renderer.fill_rect(DrawRect::new(tab_rect.x, tab_rect.y + tab_rect.h - 2.0 * scale, tab_rect.w, 2.0 * scale), theme.accent);
            }
            let fg = if active { theme.chrome_fg } else { theme.chrome_fg.scale_rgb(0.72) };
            let max_w = tab_rect.w - 18.0 * scale;
            let weight = if active { 700 } else { 500 };
            let label = truncate_ui(&mut renderer, &titles[i], UI_PX * scale, weight, max_w);
            let ty = tab_rect.y + (tab_rect.h - UI_PX * scale * 1.25) / 2.0;
            renderer.draw_text(tab_rect.x + 10.0 * scale, ty, &label, UI_PX * scale, weight, fg);
        }
        let plus_fg = theme.chrome_fg.scale_rgb(0.85);
        let plus_label = "+";
        let plus_w = renderer.text_width(plus_label, UI_PX * scale * 1.3, 400);
        renderer.fill_rect(DrawRect::new(plus_rect.x, plus_rect.y, plus_rect.w, plus_rect.h), theme.chrome_bg.scale_rgb(1.12));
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
            renderer.draw_text(bar.w - theme_w - 12.0 * scale, bar.y + (bar.h - UI_PX * scale * 1.25) / 2.0, &theme_label, UI_PX * scale, 400, theme.chrome_fg.scale_rgb(0.7));
        }

        // ---- status bar ----
        let status = Box2::new(0.0, self.height as f32 - ui::STATUS_BAR * scale, self.width as f32, ui::STATUS_BAR * scale);
        renderer.fill_rect(DrawRect::new(status.x, status.y, status.w, status.h), theme.chrome_bg);
        let info = renderer.rhi().device_info();
        let mut left = format!("VULKAN · {}", info.name);
        if info.software {
            left.push_str(" · SOFTWARE");
        }
        let spx = 12.0 * scale;
        let sy = status.y + (status.h - spx * 1.25) / 2.0;
        renderer.draw_text(10.0 * scale, sy, &left, spx, 500, if info.software { theme.accent } else { theme.chrome_fg.scale_rgb(0.85) });
        let right = match active_pane.and_then(|id| self.panes.get(&id).map(|p| (id, p))) {
            Some((_, p)) => {
                let c = p.term.cursor();
                format!("Ln {}, Col {}  ·  {}×{}  ·  {}%", c.row + 1, c.col + 1, p.cols, p.rows, (self.zoom * 100.0).round() as i32)
            }
            None => String::new(),
        };
        let right_w = renderer.text_width(&right, spx, 400);
        renderer.draw_text(status.w - right_w - 10.0 * scale, sy, &right, spx, 400, theme.chrome_fg.scale_rgb(0.85));

        // ---- exited banner on the active pane ----
        if let Some(id) = active_pane {
            if let Some(p) = self.panes.get(&id) {
                if let Some(code) = p.exited {
                    if let Some(rect) = self.pane_rects.get(&id) {
                        let msg = format!("Process exited with code {code} — press Enter to restart");
                        let w = renderer.text_width(&msg, 14.0 * scale, 500);
                        let bx = rect.x + (rect.w - w - 24.0 * scale) / 2.0;
                        let by = rect.y + rect.h - 44.0 * scale;
                        renderer.fill_rect(DrawRect::new(bx, by, w + 24.0 * scale, 30.0 * scale), theme.chrome_bg);
                        renderer.stroke_rect(DrawRect::new(bx, by, w + 24.0 * scale, 30.0 * scale), theme.accent, 1.0 * scale);
                        renderer.draw_text(bx + 12.0 * scale, by + 6.0 * scale, &msg, 14.0 * scale, 500, theme.chrome_fg);
                    }
                }
            }
        }

        // ---- search bar ----
        if let Some(ui) = self.search.as_ref() {
            let bar = ui::search_bar(self.width as f32, ui::TOP_BAR * scale);
            renderer.fill_rect(DrawRect::new(bar.x, bar.y, bar.w, bar.h), theme.chrome_bg);
            renderer.stroke_rect(DrawRect::new(bar.x, bar.y, bar.w, bar.h), if ui.error.is_some() { Rgba::from_hex("#f38ba8") } else { theme.accent }, 1.0 * scale);
            let text = if ui.query.is_empty() { "Find…".to_string() } else { ui.query.clone() };
            let fg = if ui.query.is_empty() { theme.chrome_fg.scale_rgb(0.6) } else { theme.chrome_fg };
            renderer.draw_text(bar.x + 10.0 * scale, bar.y + 6.0 * scale, &text, UI_PX * scale, 500, fg);
            let counter = if let Some(err) = &ui.error {
                err.clone()
            } else if let Some(result) = &ui.result {
                let (n, total) = result.position();
                format!("{n}/{total}")
            } else {
                String::new()
            };
            let cw = renderer.text_width(&counter, UI_PX * scale, 500);
            renderer.draw_text(bar.x + bar.w - cw - 10.0 * scale, bar.y + 6.0 * scale, &counter, UI_PX * scale, 500, theme.accent);
        }

        // ---- command palette ----
        if let Some(p) = self.palette.as_ref() {
            renderer.fill_rect(DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32), Rgba::new(0.0, 0.0, 0.0, 0.45));
            let (panel, input, list) = ui::palette_panel(self.width as f32, self.height as f32, p.items.len());
            renderer.fill_rect(DrawRect::new(panel.x, panel.y, panel.w, panel.h), theme.chrome_bg);
            renderer.stroke_rect(DrawRect::new(panel.x, panel.y, panel.w, panel.h), theme.accent, 1.0 * scale);
            let q = if p.query.is_empty() { "Type a command…".to_string() } else { p.query.clone() };
            renderer.draw_text(input.x + 6.0 * scale, input.y + 4.0 * scale, &q, 15.0 * scale, 500, if p.query.is_empty() { theme.chrome_fg.scale_rgb(0.55) } else { theme.chrome_fg });
            renderer.fill_rect(DrawRect::new(panel.x + 10.0 * scale, panel.y + 34.0 * scale, panel.w - 20.0 * scale, 1.0 * scale), theme.border);
            let row_h = 28.0 * scale;
            let visible = ((list.h / row_h).floor() as usize).max(1);
            if p.items.is_empty() {
                renderer.draw_text(list.x + 8.0 * scale, list.y + 6.0 * scale, "No matching commands", UI_PX * scale, 400, theme.chrome_fg.scale_rgb(0.6));
            }
            for (row, cmd) in p.items.iter().enumerate().skip(p.scroll).take(visible) {
                let ry = list.y + (row - p.scroll) as f32 * row_h;
                let selected = row == p.selected;
                if selected {
                    renderer.fill_rect(DrawRect::new(list.x, ry, list.w, row_h - 2.0 * scale), theme.accent.with_alpha(0.25));
                }
                renderer.draw_text(list.x + 10.0 * scale, ry + 5.0 * scale, cmd.label(), UI_PX * scale, if selected { 700 } else { 500 }, theme.chrome_fg);
                let sw = renderer.text_width(cmd.shortcut(), UI_PX * scale, 400);
                renderer.draw_text(list.x + list.w - sw - 10.0 * scale, ry + 5.0 * scale, cmd.shortcut(), UI_PX * scale, 400, theme.chrome_fg.scale_rgb(0.65));
            }
        }

        // ---- help overlay ----
        if self.help_open {
            renderer.fill_rect(DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32), Rgba::new(0.0, 0.0, 0.0, 0.45));
            let rows = Command::ALL.len() as f32;
            let panel = Box2::new((self.width as f32 - 480.0 * scale) / 2.0, ((self.height as f32 - (rows * 24.0 + 64.0) * scale) / 2.0).max(16.0), 480.0 * scale, (rows * 24.0 + 64.0) * scale);
            renderer.fill_rect(DrawRect::new(panel.x, panel.y, panel.w, panel.h), theme.chrome_bg);
            renderer.stroke_rect(DrawRect::new(panel.x, panel.y, panel.w, panel.h), theme.accent, 1.0 * scale);
            renderer.draw_text(panel.x + 16.0 * scale, panel.y + 12.0 * scale, "Keyboard shortcuts", 16.0 * scale, 700, theme.chrome_fg);
            for (i, cmd) in Command::ALL.iter().enumerate() {
                let ry = panel.y + (42.0 + i as f32 * 24.0) * scale;
                renderer.draw_text(panel.x + 16.0 * scale, ry, cmd.label(), UI_PX * scale, 400, theme.chrome_fg);
                let sw = renderer.text_width(cmd.shortcut(), UI_PX * scale, 500);
                renderer.draw_text(panel.x + panel.w - sw - 16.0 * scale, ry, cmd.shortcut(), UI_PX * scale, 500, theme.accent);
            }
        }

        window.pre_present_notify();
        let clear = ClearValue { color: theme.bg.to_array() };
        match renderer.render(surface, clear) {
            Ok(true) => {}
            Ok(false) => log::warn!("frame skipped (surface not ready)"),
            Err(e) => log::error!("render failed: {e}"),
        }

        // Window title follows the active pane.
        let title = match active_pane.and_then(|id| self.panes.get(&id)) {
            Some(p) if !p.title.is_empty() => format!("{} — hiveField", p.title),
            _ => "hiveField".to_string(),
        };
        if title != self.last_title {
            self.last_title = title.clone();
            window.set_title(&title);
        }
        self.renderer = Some(renderer);
    }

    fn init(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        log::info!("creating window");
        let attrs = Window::default_attributes()
            .with_title("hiveField")
            .with_inner_size(LogicalSize::new(1100.0, 700.0))
            .with_min_inner_size(LogicalSize::new(420.0, 260.0));
        let window = event_loop.create_window(attrs).map_err(|e| format!("failed to create window: {e}"))?;
        window.set_ime_allowed(true);
        let window = Arc::new(window);
        let size = window.inner_size();
        let scale = window.scale_factor() as f32;
        let raw_window = window.window_handle().map_err(|e| format!("window handle: {e}"))?.as_raw();
        let raw_display = window.display_handle().map_err(|e| format!("display handle: {e}"))?.as_raw();
        let target = WindowTarget {
            window: raw_window,
            display: raw_display,
            width: size.width.max(1),
            height: size.height.max(1),
            transparent: false,
        };
        let vk_options = VkOptions { allow_software: self.options.software, app_name: "hiveField".into(), validation: self.options.validation };
        log::info!("initialising Vulkan ({}x{}, scale {scale})", size.width, size.height);
        let backend = VkBackend::new(&vk_options, Some(target)).map_err(|e| e.to_string())?;
        log::info!("Vulkan ready: {}", backend.device_info().name);
        let mut renderer = Renderer::new(backend).map_err(|e| e.to_string())?;
        let surface = renderer.rhi_mut().create_surface(SurfaceTarget::Window(target)).map_err(|e| e.to_string())?;
        log::info!("swapchain created");
        let info = renderer.rhi().device_info().clone();
        log::info!("renderer: vulkan device {} (software={})", info.name, info.software);
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.surface = Some(surface);
        self.width = size.width;
        self.height = size.height;
        self.scale = scale;
        self.new_tab();
        self.needs_redraw = true;
        Ok(())
    }
}

fn truncate_ui(renderer: &mut Renderer<VkBackend>, text: &str, px: f32, weight: u16, max_w: f32) -> String {
    if renderer.text_width(text, px, weight) <= max_w {
        return text.to_string();
    }
    let mut out: String = text.chars().collect();
    while !out.is_empty() && renderer.text_width(&format!("{out}…"), px, weight) > max_w {
        out.pop();
    }
    format!("{out}…")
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

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _window_id: WindowId, event: WindowEvent) {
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
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                if !is_synthetic {
                    self.handle_key(event, event_loop);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => self.on_ime_commit(&text),
            WindowEvent::CursorMoved { position, .. } => self.on_cursor_moved(position.x as f32, position.y as f32),
            WindowEvent::MouseInput { state, button, .. } => self.on_mouse_input(state, button, event_loop),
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

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Output { pane, data } => self.on_pty_output(pane, &data),
            UserEvent::Exit { pane, code } => self.on_pty_exit(pane, code),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.quit {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        if now.duration_since(self.last_blink) >= BLINK {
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
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.last_blink + BLINK));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        for (_, mut pane) in self.panes.drain() {
            pane.session.kill();
        }
    }
}

pub fn run(options: Options) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().map_err(|e| format!("event loop: {e}"))?;
    let proxy = event_loop.create_proxy();
    let mut app = App::new(options, proxy);
    event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"))
}

#[allow(dead_code)]
fn _unused(_: &dyn EventSink, _: Key, _: SelectionMode) {}
