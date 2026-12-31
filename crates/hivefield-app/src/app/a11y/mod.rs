//! AccessKit wiring: initial tree requests, screen-reader actions and keeping
//! the native adapter in sync with app state. Tree construction lives in
//! `build.rs`; the semantic builder itself is `crate::accessibility`.

mod build;

use accesskit::{Action, ActionData, ActionRequest};
use winit::event_loop::ActiveEventLoop;

use super::*;
use crate::accessibility::{AppAction, TextTarget};

impl App {
    /// Build and push the current tree to AccessKit when accessibility is
    /// active. Also keeps the last tree around so action requests can be
    /// resolved back to app actions by node id.
    pub(super) fn sync_accessibility(&mut self) {
        let Some(mut adapter) = self.accessibility.take() else {
            return;
        };
        adapter.update_if_active(|| {
            let tree = self.build_accessibility_tree();
            let update = tree.to_update();
            self.a11y_tree = Some(tree);
            update
        });
        self.accessibility = Some(adapter);
    }

    /// Fresh tree snapshot for `GET /api/accessibility`; builds even when no
    /// screen reader is attached.
    pub(super) fn accessibility_json(&mut self) -> serde_json::Value {
        let tree = self.build_accessibility_tree();
        let json = tree.to_json();
        self.a11y_tree = Some(tree);
        json
    }

    pub(super) fn on_accesskit_event(
        &mut self,
        event: accesskit_winit::Event,
        event_loop: &ActiveEventLoop,
    ) {
        if self.window.as_ref().map(|w| w.id()) != Some(event.window_id) {
            return;
        }
        match event.window_event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.needs_redraw = true;
                self.sync_accessibility();
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                self.handle_accesskit_action(request, event_loop);
                self.sync_accessibility();
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.a11y_tree = None;
            }
        }
    }

    fn handle_accesskit_action(&mut self, request: ActionRequest, event_loop: &ActiveEventLoop) {
        let Some(binding) = self
            .a11y_tree
            .as_ref()
            .and_then(|tree| tree.binding(request.target_node))
            .cloned()
        else {
            log::debug!(
                "accessibility action {:?} for unknown node {}",
                request.action,
                request.target_node.0
            );
            return;
        };
        match request.action {
            Action::SetValue => {
                let Some(target) = binding.set_value else {
                    return;
                };
                let Some(ActionData::Value(text)) = request.data else {
                    return;
                };
                self.set_accessibility_value(target, &text);
            }
            Action::Click => {
                let Some(action) = binding.click else { return };
                self.dispatch_accessibility_action(action, event_loop);
            }
            Action::Focus | Action::SetSequentialFocusNavigationStartingPoint => {
                let Some(action) = binding.focus else { return };
                self.dispatch_accessibility_action(action, event_loop);
            }
            Action::Increment | Action::ScrollDown => {
                let Some(action) = binding.increment else {
                    return;
                };
                self.dispatch_accessibility_action(action, event_loop);
            }
            Action::Decrement | Action::ScrollUp => {
                let Some(action) = binding.decrement else {
                    return;
                };
                self.dispatch_accessibility_action(action, event_loop);
            }
            _ => return,
        }
        self.needs_redraw = true;
    }

    fn set_accessibility_value(&mut self, target: TextTarget, value: &str) {
        match target {
            TextTarget::PaletteQuery => {
                if let Some(p) = self.palette.as_mut() {
                    p.query = value.to_string();
                    p.selected = 0;
                    p.scroll = 0;
                }
                self.refilter_palette();
            }
            TextTarget::SearchQuery => {
                if let Some(ui) = self.search.as_mut() {
                    ui.query = value.to_string();
                }
                self.update_search();
            }
            TextTarget::DirPickerInput => {
                if let Some(p) = self.dirpicker.as_mut() {
                    p.input = value.to_string();
                    p.error = None;
                }
            }
            TextTarget::RenameTab => {
                if let Some(ui) = self.rename.as_mut() {
                    ui.text = value.to_string();
                }
            }
            TextTarget::NtfyPrompt => {
                if let Some((_, text)) = self.ntfy_prompt.as_mut() {
                    *text = value.to_string();
                }
            }
            TextTarget::FormField(index) => {
                if let Some(form) = self.form.as_mut() {
                    if let Some(field) = form.fields.get_mut(index) {
                        if field.kind == FormFieldKind::Toggle {
                            field.toggle = matches!(
                                value.trim().to_ascii_lowercase().as_str(),
                                "1" | "true" | "on" | "yes"
                            );
                        } else {
                            field.input.replace_text(value);
                        }
                        form.error = None;
                    }
                }
            }
        }
        self.needs_redraw = true;
    }

    fn dispatch_accessibility_action(&mut self, action: AppAction, event_loop: &ActiveEventLoop) {
        match action {
            AppAction::FocusPane(pane) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.layout.contains(pane)) {
                    if tab.active != pane {
                        tab.clear_maximize();
                    }
                    tab.active = pane;
                }
                self.focus_changed();
            }
            AppAction::SelectTab(index) => {
                if index < self.tabs.len() {
                    self.select_tab(index);
                }
            }
            AppAction::CloseTab(index) => {
                if index < self.tabs.len() {
                    self.close_tab(index);
                }
            }
            AppAction::NewTab => self.new_tab(),
            AppAction::SplashResume => self.splash_continue(),
            AppAction::SplashQuick(index) => {
                if let Some((source, _)) = self.splash_quick_sources().get(index).cloned() {
                    self.splash_launch_source(source);
                }
            }
            AppAction::SplashRecent(index) => {
                let recent = self.splash_recent_projects().get(index).cloned();
                if let Some(project) = recent {
                    if project.exists {
                        self.splash_open_project(project.cwd);
                    }
                }
            }
            AppAction::SplashForget(index) => {
                let recent = self
                    .splash_recent_projects()
                    .get(index)
                    .map(|p| p.cwd.clone());
                if let Some(cwd) = recent {
                    self.splash_forget_project(&cwd);
                }
            }
            AppAction::SplashSkip => self.splash_skip(),
            AppAction::LaunchAgent(index) => {
                if index < self.agents.len() {
                    self.launch_agent(index, None);
                }
            }
            AppAction::LaunchShell => self.launch_sidebar_source(SidebarSource::Shell),
            AppAction::FocusSession { tab, pane } => {
                if let Some(t) = self.tabs.get_mut(tab) {
                    if t.layout.contains(pane) {
                        if t.active != pane {
                            t.clear_maximize();
                        }
                        self.active_tab = tab;
                        t.active = pane;
                        self.focus_changed();
                    }
                }
            }
            AppAction::SpecialKey(index) => {
                if let Some((_, key)) = SPECIAL_KEYS.get(index) {
                    self.send_special_key(*key);
                }
            }
            AppAction::PaletteSelect(index) => {
                if let Some(p) = self.palette.as_mut() {
                    if index < p.items.len() {
                        p.selected = index;
                        p.scroll = ui::palette_scroll(index, p.items.len(), 10, p.scroll);
                    }
                }
            }
            AppAction::PaletteActivate(index) => {
                let entry = self
                    .palette
                    .as_ref()
                    .and_then(|p| p.items.get(index).cloned());
                if entry.is_none() {
                    return;
                }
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
            AppAction::SettingsClose => self.settings_open = false,
            AppAction::SettingsTab(agents) => {
                self.settings_page = if agents {
                    SettingsPage::Agents
                } else {
                    SettingsPage::General
                };
            }
            AppAction::SettingsTabIndex(index) => {
                let page = match index {
                    0 => SettingsPage::General,
                    1 => SettingsPage::Agents,
                    2 => SettingsPage::Snippets,
                    3 => SettingsPage::Envs,
                    4 => SettingsPage::Plugins,
                    5 => SettingsPage::Keybindings,
                    _ => SettingsPage::Updates,
                };
                self.switch_settings_page(page);
            }
            AppAction::SetTheme(index) => self.apply_theme_index(index),
            AppAction::FontSizeDelta(delta) => self.change_font_size(delta as f32),
            AppAction::FontFamilyDelta(delta) => self.cycle_font_family(delta),
            AppAction::LineHeightDelta(delta) => self.change_line_height(delta as f32 * 0.1),
            AppAction::BoldDelta(delta) => self.change_bold_weight(delta),
            AppAction::OpacityDelta(delta) => self.change_opacity(delta as f32 * 0.01),
            AppAction::ToggleCopyOnSelect => {
                let next = !self.copy_on_select;
                self.set_copy_on_select(next);
            }
            AppAction::ToggleCursorBlink => {
                let next = !self.cursor_blink;
                self.set_cursor_blink(next);
            }
            AppAction::ToggleLigatures => {
                let next = !self.ligatures;
                self.set_ligatures(next);
            }
            AppAction::ToggleDesktopNotifications => {
                let next = !self.notifications.desktop;
                self.set_desktop_notifications(next);
            }
            AppAction::DefaultAgentDelta(delta) => self.cycle_default_agent(delta),
            AppAction::EditWorktreeBase => {
                let current = self.worktree_base_dir.clone();
                self.open_form(
                    "Worktree base dir",
                    vec![FormField::text("Base dir", &current)],
                    FormAction::EditWorktreeBase,
                );
            }
            AppAction::ToggleAgentVisible(id) => self.toggle_visible_agent(&id),
            AppAction::EditAgent(id) => self.open_agent_form(id),
            AppAction::UpdateCheck => self.start_update_check(true),
            AppAction::UpdateInstall => {
                if let Some(action) = self.update_state.install_action() {
                    self.start_update_install_action(action);
                }
            }
            AppAction::TodoSelect(index) => {
                if index < self.todo_items.len() {
                    self.todo_selected = index;
                    let lay = self.todo_list_layout();
                    self.todo_reveal_selection(lay.visible);
                }
            }
            AppAction::TodoToggle(index) => {
                if index < self.todo_items.len() {
                    self.todo_selected = index;
                    self.toggle_todo(index);
                }
            }
            AppAction::FileSelect(index) => {
                if index < self.files_entries.len() {
                    self.files_selected = index;
                }
            }
            AppAction::FileActivate(index) => {
                if index < self.files_entries.len() {
                    self.files_selected = index;
                    self.files_activate(index);
                }
            }
            AppAction::HelpClose => self.help_open = false,
            AppAction::DirPickerSelect(index) => {
                let lay = ui::dir_picker_layout(self.width as f32, self.height as f32, self.scale);
                if let Some(p) = self.dirpicker.as_mut() {
                    if index < p.row_count() {
                        p.selected = index;
                        p.scroll = ui::palette_scroll(index, p.row_count(), lay.visible, p.scroll);
                    }
                }
            }
            AppAction::DirPickerActivate(index) => {
                if let Some(p) = self.dirpicker.as_mut() {
                    if index < p.row_count() {
                        p.selected = index;
                    }
                }
                self.dir_picker_activate(index);
            }
            AppAction::FormSelect(index) => {
                if let Some(form) = self.form.as_mut() {
                    if index < form.fields.len() {
                        form.current = index;
                    }
                }
            }
            AppAction::MenuActivate(index) => {
                let Some(menu) = self.menu.take() else { return };
                let Some(item) = menu.items.get(index) else {
                    self.menu = Some(menu);
                    return;
                };
                if item.enabled {
                    let action = item.action.clone();
                    self.activate_menu(action, event_loop);
                } else {
                    self.menu = Some(menu);
                }
            }
            AppAction::SearchToggleCase => {
                if let Some(ui) = self.search.as_mut() {
                    ui.case_sensitive = !ui.case_sensitive;
                }
                self.update_search();
            }
            AppAction::SearchToggleRegex => {
                if let Some(ui) = self.search.as_mut() {
                    ui.regex = !ui.regex;
                }
                self.update_search();
            }
            AppAction::SearchToggleWholeWord => {
                if let Some(ui) = self.search.as_mut() {
                    ui.whole_word = !ui.whole_word;
                }
                self.update_search();
            }
            AppAction::ScrollPane(pane, delta) => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    let max = p.term.scrollback_len() as isize;
                    p.scroll_offset = (p.scroll_offset as isize + delta).clamp(0, max) as usize;
                }
            }
            AppAction::GitToolbar(i) => match i {
                0 => self.start_git_remote(RemoteAction::Fetch),
                1 => self.start_git_remote(RemoteAction::Pull),
                2 => self.start_git_remote(RemoteAction::Push),
                3 => self.run_git_action(|dir| {
                    gitinfo::stage_all(dir).map(|_| "staged all changes".to_string())
                }),
                _ => self.git_open_commit_form(false),
            },
            AppAction::GitTab(i) => {
                self.git_tab = match i {
                    0 => GitTab::Changes,
                    1 => GitTab::Branches,
                    _ => GitTab::History,
                };
                self.git_scroll = 0;
            }
            AppAction::GitStageFile(path) => {
                self.run_git_action(|dir| {
                    gitinfo::stage(dir, std::slice::from_ref(&path))
                        .map(|_| format!("staged {path}"))
                });
            }
            AppAction::GitUnstageFile(path) => {
                self.run_git_action(|dir| {
                    gitinfo::unstage(dir, std::slice::from_ref(&path))
                        .map(|_| format!("unstaged {path}"))
                });
            }
            AppAction::GitDiscardFile(path, untracked) => {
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
            AppAction::GitBranchCheckout(name) => {
                self.run_git_action(|dir| gitinfo::checkout(dir, &name, false));
            }
            AppAction::GitBranchRemote(name) => {
                self.run_git_action(|dir| gitinfo::checkout_remote(dir, &name));
            }
            AppAction::GitSelectCommit(hash) => {
                if self.git_selected_commit.as_deref() == Some(hash.as_str()) {
                    self.git_selected_commit = None;
                } else {
                    self.git_selected_commit = Some(hash);
                }
            }
            AppAction::GitFooterAction(i) => {
                if let Some((commit, subject)) = self.git_selected_commit_info() {
                    let short: String = commit.chars().take(7).collect();
                    let title_subject = if subject.is_empty() {
                        "(no subject)".to_string()
                    } else {
                        subject.clone()
                    };
                    if i < 3 {
                        let mode = [ResetMode::Soft, ResetMode::Mixed, ResetMode::Hard][i.min(2)];
                        self.open_form(
                            &format!("Git: rollback {} to {short}", mode.id()),
                            vec![FormField::text(
                                &format!(
                                    "Reset {} to {short} ({title_subject}) — type yes to confirm",
                                    mode.flag()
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
                            &format!("Git: checkout {short} (detached)"),
                            vec![FormField::text(
                                &format!(
                                    "Checkout {short} ({title_subject}) — type yes to confirm"
                                ),
                                "",
                            )],
                            FormAction::GitCheckoutCommitConfirm { commit, subject },
                        );
                    }
                }
            }
            AppAction::GitNewBranch => {
                self.open_form(
                    "Git: new branch",
                    vec![FormField::text("Branch name", "")],
                    FormAction::GitNewBranch,
                );
            }
        }
        self.needs_redraw = true;
    }
}

/// Visible terminal text, one line per grid row (trailing blanks trimmed).
pub(super) fn pane_visible_text(pane: &PaneState) -> String {
    let rows = pane.term.rows();
    let mut out = String::new();
    for row in 0..rows {
        let line = pane.term.viewport_line(row, pane.scroll_offset);
        let mut text = String::new();
        for cell in line {
            text.push_str(&cell.symbol.text());
        }
        out.push_str(text.trim_end());
        out.push('\n');
    }
    out.trim_end_matches('\n').to_string()
}
