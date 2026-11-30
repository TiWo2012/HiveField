//! The experimental TUI application: tabs, status bar, help overlay and the
//! event loop that pumps PTY output into the screen model.

use std::io::stdout;
use std::path::PathBuf;
use std::time::Duration;

use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Widget};
use ratatui::{Frame, Terminal};

use super::input::key_to_bytes;
use super::screen::Cell;
use super::session::Session;

/// Rows reserved for the tab strip and the status bar.
const CHROME_ROWS: u16 = 2;

/// The whole TUI state.
pub struct App {
    sessions: Vec<Session>,
    active: usize,
    cwd: PathBuf,
    cols: u16,
    rows: u16,
    help: bool,
    quit: bool,
    message: Option<String>,
}

impl App {
    pub fn new(cwd: PathBuf, cols: u16, rows: u16) -> Result<Self, String> {
        let mut app = Self {
            sessions: Vec::new(),
            active: 0,
            cwd,
            cols: cols.max(4),
            rows: rows.max(4),
            help: false,
            quit: false,
            message: None,
        };
        app.new_session()?;
        Ok(app)
    }

    fn view_size(&self) -> (u16, u16) {
        (
            self.cols.max(2),
            self.rows.saturating_sub(CHROME_ROWS).max(2),
        )
    }

    fn new_session(&mut self) -> Result<(), String> {
        let (cols, rows) = self.view_size();
        match Session::spawn(&self.cwd, cols, rows) {
            Ok(session) => {
                self.sessions.push(session);
                self.active = self.sessions.len() - 1;
                self.message = None;
                Ok(())
            }
            Err(err) => {
                self.message = Some(err.clone());
                Err(err)
            }
        }
    }

    fn active_session(&self) -> Option<&Session> {
        self.sessions.get(self.active)
    }

    fn active_session_mut(&mut self) -> Option<&mut Session> {
        self.sessions.get_mut(self.active)
    }

    fn close_active(&mut self) {
        if self.sessions.is_empty() {
            self.quit = true;
            return;
        }
        let mut session = self.sessions.remove(self.active);
        session.kill();
        if self.sessions.is_empty() {
            self.quit = true;
        } else if self.active >= self.sessions.len() {
            self.active = self.sessions.len() - 1;
        }
    }

    fn cycle(&mut self, delta: isize) {
        if self.sessions.is_empty() {
            return;
        }
        let len = self.sessions.len() as isize;
        self.active = ((self.active as isize + delta).rem_euclid(len)) as usize;
    }

    /// Pump PTY output and timers. Returns true when a redraw is needed.
    pub fn tick(&mut self) -> bool {
        let mut dirty = false;
        for session in &mut self.sessions {
            dirty |= session.drain();
            if session.bell_flash > 0 {
                session.bell_flash -= 1;
            }
        }
        dirty
    }

    /// Handle a key press. Returns true when a redraw is needed.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        if self.help {
            if matches!(
                key.code,
                KeyCode::F(1) | KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter
            ) || key.code == KeyCode::Char('?')
            {
                self.help = false;
                return true;
            }
            return false;
        }
        match key.code {
            KeyCode::F(1) => {
                self.help = true;
                true
            }
            KeyCode::F(2) => {
                let _ = self.new_session();
                true
            }
            KeyCode::F(3) => {
                self.close_active();
                true
            }
            KeyCode::F(4) => {
                self.cycle(1);
                true
            }
            KeyCode::F(5) => {
                self.cycle(-1);
                true
            }
            KeyCode::F(6) => self.scroll(-1),
            KeyCode::F(7) => self.scroll(1),
            KeyCode::F(10) => {
                self.quit = true;
                true
            }
            KeyCode::PageUp if key.modifiers.contains(KeyModifiers::SHIFT) => self.scroll(-1),
            KeyCode::PageDown if key.modifiers.contains(KeyModifiers::SHIFT) => self.scroll(1),
            _ => {
                let app_cursor = self
                    .active_session()
                    .map(|session| session.screen.app_cursor)
                    .unwrap_or(false);
                if let (Some(session), Some(bytes)) =
                    (self.active_session_mut(), key_to_bytes(key, app_cursor))
                {
                    session.write(&bytes);
                    true
                } else {
                    false
                }
            }
        }
    }

    fn scroll(&mut self, direction: isize) -> bool {
        let (_, view_rows) = self.view_size();
        let amount = (view_rows as isize / 2).max(1);
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        // `direction` -1 = up (older lines), +1 = down.
        session.scroll_by(-direction * amount);
        true
    }

    /// Handle a terminal resize: resize every PTY (agents redraw on SIGWINCH).
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols.max(4);
        self.rows = rows.max(4);
        let (cols, rows) = self.view_size();
        for session in &mut self.sessions {
            session.resize(cols, rows);
            session.scroll_to_bottom();
        }
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let chunks = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area);

        self.render_tabs(frame, chunks[0]);
        self.render_terminal(frame, chunks[1]);
        self.render_status(frame, chunks[2]);
        if self.help {
            render_help(frame, area);
        }
    }

    fn render_tabs(&self, frame: &mut Frame, area: Rect) {
        let mut spans = Vec::new();
        if self.sessions.is_empty() {
            spans.push(Span::styled(
                " no sessions ",
                Style::default().fg(Color::DarkGray),
            ));
        }
        for (index, session) in self.sessions.iter().enumerate() {
            let label = truncate(&session.label(), 20);
            let text = format!(" {}:{} ", index + 1, label);
            let style = if index == self.active {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray).bg(Color::Indexed(236))
            };
            spans.push(Span::styled(text, style));
        }
        spans.push(Span::styled(
            " hiveField TUI (experimental) ",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::ITALIC),
        ));
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    fn render_terminal(&self, frame: &mut Frame, area: Rect) {
        let Some(session) = self.active_session() else {
            let hint = Paragraph::new("No session. F2 starts one, F10 quits.")
                .alignment(Alignment::Center)
                .style(Style::default().fg(Color::Gray));
            frame.render_widget(hint, area);
            return;
        };
        frame.render_widget(TerminalView { session }, area);

        let (cursor_col, cursor_row) = session.screen.cursor();
        let live = session.scroll == 0 && !session.is_closed();
        if live && session.screen.cursor_visible {
            let x = area.x + (cursor_col as u16).min(area.width.saturating_sub(1));
            let y = area.y + (cursor_row as u16).min(area.height.saturating_sub(1));
            frame.set_cursor_position((x, y));
        }
    }

    fn render_status(&self, frame: &mut Frame, area: Rect) {
        let session = self.active_session();
        let mut style = Style::default().fg(Color::Black).bg(Color::Indexed(250));
        let mut text = String::new();

        if session.map(|s| s.bell_flash > 0).unwrap_or(false) {
            style = Style::default().fg(Color::Black).bg(Color::Yellow);
            text.push_str(" BEL ");
        }
        if let Some(message) = &self.message {
            style = Style::default().fg(Color::White).bg(Color::Red);
            text.push_str(&format!(" {message} "));
        } else if let Some(session) = session {
            if session.scroll > 0 {
                text.push_str(&format!(" SCROLL -{} ", session.scroll));
            }
            if let Some(code) = session.exit_code {
                text.push_str(&format!(" exited({code}) "));
            }
            text.push_str(&format!(
                " {} ",
                truncate(&session.cwd().to_string_lossy(), 40)
            ));
        }
        text.push_str(" | F1 help  F2 new  F3 close  F4/F5 tabs  F6/F7 scroll  F10 quit ");
        frame.render_widget(Paragraph::new(text).style(style), area);
    }
}

/// Draw one session's emulated grid into the ratatui buffer.
struct TerminalView<'a> {
    session: &'a Session,
}

impl Widget for TerminalView<'_> {
    fn render(self, area: Rect, buf: &mut ratatui::buffer::Buffer) {
        let screen = &self.session.screen;
        let offset = self.session.scroll;
        for row in 0..area.height as usize {
            let line = screen.line(row, offset);
            for col in 0..area.width as usize {
                let Some(cell) = line.get(col) else {
                    continue;
                };
                write_cell(buf, area.x + col as u16, area.y + row as u16, cell);
            }
        }
    }
}

fn write_cell(buf: &mut ratatui::buffer::Buffer, x: u16, y: u16, cell: &Cell) {
    let target = &mut buf[(x, y)];
    target.set_symbol(&cell.symbol);
    target.set_style(
        Style::default()
            .fg(cell.fg)
            .bg(cell.bg)
            .add_modifier(cell.modifier),
    );
}

fn truncate(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.pop();
        out.push('…');
    }
    out
}

fn render_help(frame: &mut Frame, area: Rect) {
    let popup = centered_rect(64, 18, area);
    frame.render_widget(Clear, popup);
    let lines = vec![
        Line::from(Span::styled(
            "hiveField --tui (experimental)",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from("F1        show / hide this help"),
        Line::from("F2        new shell tab in the launch directory"),
        Line::from("F3        close the active tab (last tab quits)"),
        Line::from("F4 / F5   next / previous tab"),
        Line::from("F6 / F7   scroll up / down (Shift+PgUp/PgDn too)"),
        Line::from("F10       quit and terminate every shell"),
        Line::from(""),
        Line::from("Every other key — including Ctrl+C, arrows and Alt chords —"),
        Line::from("goes straight to the active shell, so agents (opencode,"),
        Line::from("claude, codex, …) run exactly as they do in the GUI."),
        Line::from(""),
        Line::from("Press Esc, Enter or F1 to close this help."),
    ];
    let paragraph = Paragraph::new(lines)
        .block(Block::bordered().title(" Help ").style(Style::default()))
        .style(Style::default().fg(Color::White).bg(Color::Indexed(235)));
    frame.render_widget(paragraph, popup);
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// Restore the user's terminal; safe to call more than once.
fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(
        stdout(),
        LeaveAlternateScreen,
        ratatui::crossterm::cursor::Show
    );
}

/// RAII guard so an error (or a panic) never leaves the terminal raw.
struct TuiGuard;

impl TuiGuard {
    fn enter() -> Result<Self, String> {
        enable_raw_mode().map_err(|e| format!("failed to enable raw mode: {e}"))?;
        execute!(stdout(), EnterAlternateScreen)
            .map_err(|e| format!("failed to enter the alternate screen: {e}"))?;
        Ok(Self)
    }
}

impl Drop for TuiGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Run the experimental TUI until the user quits.
pub fn run() -> Result<(), String> {
    use std::io::IsTerminal;
    if !std::io::stdout().is_terminal() {
        return Err("--tui needs an interactive terminal (stdout is not a TTY)".to_string());
    }
    let (cols, rows) = ratatui::crossterm::terminal::size()
        .map_err(|e| format!("failed to read the terminal size: {e}"))?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    // Make panics visible: leave the alternate screen before the default hook
    // prints the payload.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        default_hook(info);
    }));

    let _guard = TuiGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))
        .map_err(|e| format!("failed to create the TUI backend: {e}"))?;
    let mut app = App::new(cwd, cols, rows)?;

    let mut dirty = true;
    while !app.quit {
        dirty |= app.tick();
        if dirty {
            terminal
                .draw(|frame| app.render(frame))
                .map_err(|e| format!("failed to draw the TUI: {e}"))?;
            dirty = false;
        }
        if event::poll(Duration::from_millis(16)).map_err(|e| format!("input error: {e}"))? {
            match event::read().map_err(|e| format!("input error: {e}"))? {
                Event::Key(key) => dirty |= app.handle_key(key),
                Event::Resize(cols, rows) => {
                    app.resize(cols, rows);
                    dirty = true;
                }
                _ => {}
            }
        }
    }

    // Explicitly terminate shells before dropping the guard so the terminal is
    // restored as soon as possible.
    for session in &mut app.sessions {
        session.kill();
    }
    Ok(())
}
