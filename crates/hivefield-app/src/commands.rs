//! Commands shared by keyboard shortcuts and the command palette.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(clippy::enum_variant_names)]
pub enum Command {
    NewTab,
    NewWindow,
    OpenDirectory,
    SplitRight,
    SplitDown,
    MaximizePane,
    BalancePanes,
    ClosePane,
    RenameTab,
    NextTab,
    PrevTab,
    Copy,
    Paste,
    Find,
    Files,
    Todo,
    Git,
    GitStageAll,
    GitCommit,
    GitDiscard,
    Broadcast,
    Palette,
    Settings,
    NextTheme,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ScrollTop,
    ScrollBottom,
    PrevPrompt,
    NextPrompt,
    Sidebar,
    SpecialKeys,
    CopyLastOutput,
    CopyLastCommand,
    RerunLastCommand,
    CopyTranscript,
    SaveTranscript,
    Diagnostics,
    PersistentSessions,
    CheckUpdates,
    SetNtfyTopic,
    SetNtfyServer,
    ReloadConfig,
    AddDockerEnv,
    AddSshEnv,
    Workspace(u8),
    Help,
    Quit,
}

impl Command {
    pub const ALL: &'static [Command] = &[
        Command::NewTab,
        Command::NewWindow,
        Command::OpenDirectory,
        Command::SplitRight,
        Command::SplitDown,
        Command::MaximizePane,
        Command::BalancePanes,
        Command::ClosePane,
        Command::RenameTab,
        Command::NextTab,
        Command::PrevTab,
        Command::Copy,
        Command::Paste,
        Command::Find,
        Command::Files,
        Command::Todo,
        Command::Git,
        Command::GitStageAll,
        Command::GitCommit,
        Command::GitDiscard,
        Command::Broadcast,
        Command::Palette,
        Command::Settings,
        Command::NextTheme,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::ZoomReset,
        Command::ScrollTop,
        Command::ScrollBottom,
        Command::PrevPrompt,
        Command::NextPrompt,
        Command::Sidebar,
        Command::SpecialKeys,
        Command::CopyLastOutput,
        Command::CopyLastCommand,
        Command::RerunLastCommand,
        Command::CopyTranscript,
        Command::SaveTranscript,
        Command::Diagnostics,
        Command::PersistentSessions,
        Command::CheckUpdates,
        Command::SetNtfyTopic,
        Command::SetNtfyServer,
        Command::ReloadConfig,
        Command::AddDockerEnv,
        Command::AddSshEnv,
        Command::Workspace(1),
        Command::Workspace(2),
        Command::Workspace(3),
        Command::Workspace(4),
        Command::Workspace(5),
        Command::Workspace(6),
        Command::Workspace(7),
        Command::Workspace(8),
        Command::Workspace(9),
        Command::Workspace(10),
        Command::Help,
        Command::Quit,
    ];

    /// Stable identifier used for keybinding overrides and config files.
    pub fn id(self) -> &'static str {
        match self {
            Command::NewTab => "new_tab",
            Command::NewWindow => "new_window",
            Command::OpenDirectory => "open_directory",
            Command::SplitRight => "split_right",
            Command::SplitDown => "split_down",
            Command::BalancePanes => "balance_panes",
            Command::ClosePane => "close_pane",
            Command::RenameTab => "rename_tab",
            Command::NextTab => "next_tab",
            Command::PrevTab => "prev_tab",
            Command::Copy => "copy",
            Command::Paste => "paste",
            Command::Find => "find",
            Command::Files => "files",
            Command::Todo => "todo",
            Command::Git => "git",
            Command::GitStageAll => "git_stage_all",
            Command::GitCommit => "git_commit",
            Command::GitDiscard => "git_discard",
            Command::Broadcast => "broadcast",
            Command::Palette => "palette",
            Command::Settings => "settings",
            Command::NextTheme => "next_theme",
            Command::ZoomIn => "zoom_in",
            Command::ZoomOut => "zoom_out",
            Command::ZoomReset => "zoom_reset",
            Command::ScrollTop => "scroll_top",
            Command::ScrollBottom => "scroll_bottom",
            Command::PrevPrompt => "prev_prompt",
            Command::NextPrompt => "next_prompt",
            Command::Sidebar => "sidebar",
            Command::SpecialKeys => "special_keys",
            Command::CopyLastOutput => "copy_last_output",
            Command::CopyLastCommand => "copy_last_command",
            Command::RerunLastCommand => "rerun_last_command",
            Command::Diagnostics => "diagnostics",
            Command::PersistentSessions => "persistent_sessions",
            Command::CheckUpdates => "check_updates",
            Command::SetNtfyTopic => "set_ntfy_topic",
            Command::SetNtfyServer => "set_ntfy_server",
            Command::ReloadConfig => "reload_config",
            Command::AddDockerEnv => "add_docker_env",
            Command::AddSshEnv => "add_ssh_env",
            Command::Workspace(1) => "workspace_1",
            Command::Workspace(2) => "workspace_2",
            Command::Workspace(3) => "workspace_3",
            Command::Workspace(4) => "workspace_4",
            Command::Workspace(5) => "workspace_5",
            Command::Workspace(6) => "workspace_6",
            Command::Workspace(7) => "workspace_7",
            Command::Workspace(8) => "workspace_8",
            Command::Workspace(9) => "workspace_9",
            Command::Workspace(_) => "workspace_10",
            Command::MaximizePane => "maximize_pane",
            Command::CopyTranscript => "copy_transcript",
            Command::SaveTranscript => "save_transcript",
            Command::Help => "help",
            Command::Quit => "quit",
        }
    }

    /// Parse the stable identifier written by [`Command::id`].
    pub fn from_id(id: &str) -> Option<Command> {
        let id = id.trim();
        for cmd in Command::ALL {
            if cmd.id() == id {
                return Some(*cmd);
            }
        }
        None
    }

    pub fn label(self) -> &'static str {
        match self {
            Command::NewTab => "New tab",
            Command::NewWindow => "New window",
            Command::OpenDirectory => "Open directory…",
            Command::SplitRight => "Split right",
            Command::SplitDown => "Split down",
            Command::MaximizePane => "Toggle pane maximize",
            Command::BalancePanes => "Balance panes",
            Command::ClosePane => "Close pane",
            Command::RenameTab => "Rename tab",
            Command::NextTab => "Next tab",
            Command::PrevTab => "Previous tab",
            Command::Copy => "Copy selection",
            Command::Paste => "Paste",
            Command::Find => "Find in terminal",
            Command::Files => "File explorer",
            Command::Todo => "Todo.txt",
            Command::Git => "Git changes",
            Command::GitStageAll => "Git: stage all changes",
            Command::GitCommit => "Git: commit…",
            Command::GitDiscard => "Git: discard tracked changes…",
            Command::Broadcast => "Toggle broadcast input",
            Command::Palette => "Command palette",
            Command::Settings => "Settings",
            Command::NextTheme => "Next theme",
            Command::ZoomIn => "Zoom in",
            Command::ZoomOut => "Zoom out",
            Command::ZoomReset => "Reset zoom",
            Command::ScrollTop => "Scroll to top",
            Command::ScrollBottom => "Scroll to bottom",
            Command::PrevPrompt => "Previous prompt",
            Command::NextPrompt => "Next prompt",
            Command::Sidebar => "Toggle sidebar",
            Command::SpecialKeys => "Toggle special-keys bar",
            Command::CopyLastOutput => "Copy last command output",
            Command::CopyLastCommand => "Copy last command",
            Command::RerunLastCommand => "Rerun last command",
            Command::CopyTranscript => "Copy transcript",
            Command::SaveTranscript => "Save transcript…",
            Command::Diagnostics => "Copy diagnostics",
            Command::PersistentSessions => "Toggle persistent tmux sessions",
            Command::CheckUpdates => "Check for updates",
            Command::SetNtfyTopic => "Set ntfy topic…",
            Command::SetNtfyServer => "Set ntfy server…",
            Command::ReloadConfig => "Reload configuration files",
            Command::AddDockerEnv => "Add Docker environment…",
            Command::AddSshEnv => "Add SSH environment…",
            Command::Workspace(n) => match n {
                1 => "Workspace 1",
                2 => "Workspace 2",
                3 => "Workspace 3",
                4 => "Workspace 4",
                5 => "Workspace 5",
                6 => "Workspace 6",
                7 => "Workspace 7",
                8 => "Workspace 8",
                9 => "Workspace 9",
                _ => "Workspace 10",
            },
            Command::Help => "Keyboard shortcuts",
            Command::Quit => "Quit",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Command::NewTab => "Ctrl+Shift+T",
            Command::NewWindow => "Ctrl+Shift+N",
            Command::OpenDirectory => "Ctrl+Shift+O",
            Command::SplitRight => "Ctrl+Shift+D",
            Command::SplitDown => "Ctrl+Shift+E",
            Command::MaximizePane => "Ctrl+Shift+M",
            Command::BalancePanes => "Ctrl+Shift+A",
            Command::ClosePane => "Ctrl+Shift+W",
            Command::RenameTab => "Ctrl+Shift+R",
            Command::NextTab => "Ctrl+Tab",
            Command::PrevTab => "Ctrl+Shift+Tab",
            Command::Copy => "Ctrl+Shift+C",
            Command::Paste => "Ctrl+Shift+V",
            Command::Find => "Ctrl+Shift+F",
            Command::Files => "Ctrl+Shift+X",
            Command::Todo => "Ctrl+Shift+U",
            Command::Git => "Ctrl+Shift+G",
            Command::GitStageAll | Command::GitCommit | Command::GitDiscard => "",
            Command::Broadcast => "Ctrl+Shift+B",
            Command::Palette => "Ctrl+Shift+P",
            Command::Settings => "Ctrl+Shift+,",
            Command::NextTheme => "Ctrl+Shift+K",
            Command::ZoomIn => "Ctrl+Shift+=",
            Command::ZoomOut => "Ctrl+Shift+-",
            Command::ZoomReset => "Ctrl+Shift+0",
            Command::ScrollTop => "Ctrl+Shift+Home",
            Command::ScrollBottom => "Ctrl+Shift+End",
            Command::PrevPrompt => "Ctrl+Shift+Up",
            Command::NextPrompt => "Ctrl+Shift+Down",
            Command::Sidebar => "Ctrl+Shift+L",
            Command::SpecialKeys => "Ctrl+Shift+S",
            Command::Diagnostics
            | Command::PersistentSessions
            | Command::CheckUpdates
            | Command::CopyLastOutput
            | Command::CopyLastCommand
            | Command::RerunLastCommand
            | Command::CopyTranscript
            | Command::SaveTranscript
            | Command::SetNtfyTopic
            | Command::SetNtfyServer
            | Command::ReloadConfig
            | Command::AddDockerEnv
            | Command::AddSshEnv => "",
            Command::Workspace(n) => match n {
                1 => "Ctrl+1",
                2 => "Ctrl+2",
                3 => "Ctrl+3",
                4 => "Ctrl+4",
                5 => "Ctrl+5",
                6 => "Ctrl+6",
                7 => "Ctrl+7",
                8 => "Ctrl+8",
                9 => "Ctrl+9",
                _ => "Ctrl+0",
            },
            Command::Help => "F1",
            Command::Quit => "Ctrl+Shift+Q",
        }
    }

    /// Palette filter: every whitespace-separated term must appear
    /// (case-insensitively) in the label or the shortcut.
    #[allow(dead_code)]
    pub fn matches(self, query: &str) -> bool {
        let hay = format!("{} {}", self.label(), self.shortcut()).to_lowercase();
        query
            .split_whitespace()
            .all(|term| hay.contains(&term.to_lowercase()))
    }
}

/// Commands shown in the palette, in order, filtered by `query`.
#[allow(dead_code)]
pub fn palette_items(query: &str) -> Vec<Command> {
    Command::ALL
        .iter()
        .copied()
        .filter(|c| c.matches(query))
        .collect()
}

/// Move a palette selection up/down with wrapping.
pub fn move_selection(selected: usize, len: usize, delta: i32) -> usize {
    if len == 0 {
        return 0;
    }
    let cur = selected.min(len - 1) as i32;
    (cur + delta).rem_euclid(len as i32) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_label_and_unique_shortcut_text() {
        let mut labels = std::collections::HashSet::new();
        for c in Command::ALL {
            assert!(!c.label().is_empty());
            if !matches!(
                c,
                Command::Diagnostics
                    | Command::PersistentSessions
                    | Command::CheckUpdates
                    | Command::SetNtfyTopic
                    | Command::SetNtfyServer
                    | Command::ReloadConfig
                    | Command::AddDockerEnv
                    | Command::AddSshEnv
                    | Command::GitStageAll
                    | Command::GitCommit
                    | Command::GitDiscard
                    | Command::CopyLastOutput
                    | Command::CopyLastCommand
                    | Command::RerunLastCommand
                    | Command::CopyTranscript
                    | Command::SaveTranscript
            ) {
                assert!(!c.shortcut().is_empty());
            }
            assert!(labels.insert(c.label()), "duplicate label for {c:?}");
        }
        assert_eq!(Command::ALL.len(), 58);
    }

    #[test]
    fn empty_query_lists_everything_in_order() {
        assert_eq!(palette_items(""), Command::ALL.to_vec());
        assert_eq!(palette_items("   "), Command::ALL.to_vec());
    }

    #[test]
    fn filter_is_case_insensitive_and_multi_term() {
        assert_eq!(
            palette_items("SPLIT"),
            vec![Command::SplitRight, Command::SplitDown]
        );
        assert_eq!(palette_items("balance"), vec![Command::BalancePanes]);
        assert_eq!(palette_items("ctrl+shift+a"), vec![Command::BalancePanes]);
        assert_eq!(palette_items("split right"), vec![Command::SplitRight]);
        assert_eq!(
            palette_items("zoom"),
            vec![Command::ZoomIn, Command::ZoomOut, Command::ZoomReset]
        );
        assert_eq!(
            palette_items("git"),
            vec![
                Command::Git,
                Command::GitStageAll,
                Command::GitCommit,
                Command::GitDiscard
            ]
        );
        assert_eq!(palette_items("settings"), vec![Command::Settings]);
        assert_eq!(
            palette_items("file"),
            vec![Command::Files, Command::ReloadConfig]
        );
        assert_eq!(palette_items("broadcast"), vec![Command::Broadcast]);
        assert_eq!(palette_items("todo"), vec![Command::Todo]);
        assert_eq!(palette_items("special"), vec![Command::SpecialKeys]);
        assert_eq!(palette_items("diagnostics"), vec![Command::Diagnostics]);
        assert_eq!(
            palette_items("check for updates"),
            vec![Command::CheckUpdates]
        );
        assert_eq!(palette_items("updates"), vec![Command::CheckUpdates]);
        assert_eq!(palette_items("rename"), vec![Command::RenameTab]);
        assert_eq!(palette_items("workspace 10"), vec![Command::Workspace(10)]);
        assert_eq!(palette_items("ctrl+0"), vec![Command::Workspace(10)]);
        assert_eq!(palette_items("workspace").len(), 10);
        assert_eq!(
            palette_items("prompt"),
            vec![Command::PrevPrompt, Command::NextPrompt]
        );
        assert_eq!(palette_items("sidebar"), vec![Command::Sidebar]);
        assert_eq!(
            palette_items("ntfy"),
            vec![Command::SetNtfyTopic, Command::SetNtfyServer]
        );
        assert_eq!(palette_items("reload"), vec![Command::ReloadConfig]);
        assert_eq!(palette_items("docker"), vec![Command::AddDockerEnv]);
        assert_eq!(palette_items("ssh"), vec![Command::AddSshEnv]);
        assert_eq!(palette_items("new tab"), vec![Command::NewTab]);
        assert_eq!(
            palette_items("open directory"),
            vec![Command::OpenDirectory]
        );
        assert_eq!(palette_items("ctrl+shift+o"), vec![Command::OpenDirectory]);
        assert_eq!(palette_items("ctrl+shift+tab"), vec![Command::PrevTab]);
        assert_eq!(palette_items("rerun"), vec![Command::RerunLastCommand]);
        assert_eq!(
            palette_items("last command"),
            vec![
                Command::CopyLastOutput,
                Command::CopyLastCommand,
                Command::RerunLastCommand
            ]
        );
        assert_eq!(
            palette_items("last command output"),
            vec![Command::CopyLastOutput]
        );
        assert_eq!(
            palette_items("transcript"),
            vec![Command::CopyTranscript, Command::SaveTranscript]
        );
        assert_eq!(palette_items("scrollback"), Vec::<Command>::new());
        assert!(palette_items("no-such-command").is_empty());
    }

    #[test]
    fn selection_wraps_around() {
        assert_eq!(move_selection(0, 3, -1), 2);
        assert_eq!(move_selection(2, 3, 1), 0);
        assert_eq!(move_selection(1, 3, 1), 2);
        assert_eq!(move_selection(99, 3, 0), 2);
        assert_eq!(move_selection(5, 0, 1), 0);
    }
}
