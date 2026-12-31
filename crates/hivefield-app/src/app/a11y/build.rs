//! Builds the semantic accessibility tree from the current app state. Every
//! control mirrors the geometry and keyboard/mouse behavior used by rendering
//! in `app.rs`; pure tree/id primitives live in `crate::accessibility`.

use accesskit::{NodeId, Role};

use super::*;
use crate::accessibility::{
    node_id, AccessibilityTree, AppAction, TextTarget, TreeBuilder, ROOT_ID,
};
use crate::splash::SplashLayout;

impl App {
    fn a11y_text_width(&mut self, text: &str, px: f32, weight: u16) -> f32 {
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.text_width(text, px, weight)
        } else {
            text.chars().count() as f32 * px * 0.6
        }
    }

    pub(super) fn build_accessibility_tree(&mut self) -> AccessibilityTree {
        let window = Box2::new(0.0, 0.0, self.width as f32, self.height as f32);
        let mut b = TreeBuilder::new(window, "hiveField Terminal");
        if self.splash {
            self.build_splash_a11y(&mut b);
        } else {
            self.build_sidebar_a11y(&mut b);
            self.build_tab_bar_a11y(&mut b);
            self.build_panes_a11y(&mut b);
            self.build_special_keys_a11y(&mut b);
            self.build_status_a11y(&mut b);
            self.build_search_a11y(&mut b);
            self.build_palette_a11y(&mut b);
            self.build_git_a11y(&mut b);
            self.build_settings_a11y(&mut b);
            self.build_todo_a11y(&mut b);
            self.build_files_a11y(&mut b);
            self.build_help_a11y(&mut b);
            self.build_rename_a11y(&mut b);
            self.build_ntfy_a11y(&mut b);
            self.build_dirpicker_a11y(&mut b);
            self.build_menu_a11y(&mut b);
            self.build_form_a11y(&mut b);
        }
        let focus = self.preferred_a11y_focus();
        b.focus(focus);
        b.finish()
    }

    /// Focus follows the app's actual key-routing order: modal text prompts
    /// first, then dialogs/lists, then the active terminal pane.
    fn preferred_a11y_focus(&self) -> NodeId {
        if self.splash {
            return node_id("splash:resume");
        }
        if self.dirpicker.is_some() {
            return node_id("dirpicker:input");
        }
        if let Some(form) = self.form.as_ref() {
            if form.fields.is_empty() {
                return node_id("form");
            }
            return node_id(&format!(
                "form:field:{}",
                form.current.min(form.fields.len() - 1)
            ));
        }
        if self.ntfy_prompt.is_some() {
            return node_id("ntfy:input");
        }
        if self.rename.is_some() {
            return node_id("rename:input");
        }
        if let Some(menu) = self.menu.as_ref() {
            let item = menu
                .hover
                .filter(|i| menu.items.get(*i).map(|m| m.enabled).unwrap_or(false))
                .or_else(|| menu.items.iter().position(|m| m.enabled));
            return match item {
                Some(index) => node_id(&format!("menu:item:{index}")),
                None => node_id("menu"),
            };
        }
        if self.settings_open {
            return node_id("settings");
        }
        if self.todo_open {
            return if self.todo_items.is_empty() {
                node_id("todo")
            } else {
                node_id(&format!(
                    "todo:item:{}",
                    self.todo_selected.min(self.todo_items.len() - 1)
                ))
            };
        }
        if self.files_open {
            return if self.files_entries.is_empty() {
                node_id("files")
            } else {
                node_id(&format!(
                    "file:item:{}",
                    self.files_selected.min(self.files_entries.len() - 1)
                ))
            };
        }
        if self.help_open {
            return node_id("help");
        }
        if self.palette.is_some() {
            return node_id("palette:input");
        }
        if self.search.is_some() {
            return node_id("search:input");
        }
        self.active_pane_id()
            .map(|pane| node_id(&format!("pane:{pane}")))
            .unwrap_or(ROOT_ID)
    }

    fn sidebar_source_action(source: SidebarSource) -> AppAction {
        match source {
            SidebarSource::Agent(index) => AppAction::LaunchAgent(index),
            SidebarSource::Shell => AppAction::LaunchShell,
        }
    }

    // ---- welcome screen ----

    fn build_splash_a11y(&mut self, b: &mut TreeBuilder) {
        let w = self.width as f32;
        let h = self.height as f32;
        let scale = self.scale;
        let layout = if let Some(layout) = &self.splash_layout {
            layout.clone()
        } else {
            let quick = self.splash_quick_sources();
            let labels: Vec<String> = quick
                .iter()
                .map(|(source, label)| match source {
                    SidebarSource::Agent(_) => format!("◆ {label}"),
                    SidebarSource::Shell => format!("› {label}"),
                })
                .collect();
            let widths: Vec<f32> = labels
                .iter()
                .map(|s| s.chars().count() as f32 * 13.0 * scale * 0.6)
                .collect();
            let skip = "Skip — open a fresh session here";
            let skip_w = skip.chars().count() as f32 * 12.0 * scale * 0.6;
            SplashLayout::compute(
                w,
                h,
                scale,
                &widths,
                self.splash_recent_projects().len(),
                skip_w,
                self.splash_scroll,
            )
        };

        let main = b.add(ROOT_ID, "splash", Role::Main, "Welcome to hiveField");
        b.set_bounds_xywh(main, 0.0, 0.0, w, h);
        b.set_description(
            main,
            "Pick a project to get started. Drop a folder here to open it.",
        );

        let heading = b.add(main, "splash:heading", Role::Heading, "hiveField");
        b.set_bounds(heading, layout.logo);
        b.set_description(heading, "Pick a project to get started.");
        b.set_value(heading, "hiveField — Pick a project to get started.");

        let cwd = files::display_path(&self.launch_dir, dirs::home_dir().as_deref());
        let resume_label = if self.splash_has_saved {
            "Continue latest session"
        } else {
            "Start a session here"
        };
        let resume_hint = if self.splash_has_saved {
            format!("Resumes the last layout for {cwd}.")
        } else {
            format!("No saved session for {cwd} yet — starts fresh.")
        };
        let resume = b.add(main, "splash:resume", Role::Button, resume_label);
        b.set_bounds(resume, layout.resume);
        b.set_description(resume, resume_hint);
        b.set_keyboard_shortcut(resume, "Enter");
        b.on_click(resume, AppAction::SplashResume);
        b.on_focus(resume, AppAction::SplashResume);

        let cwd_heading = b.add(
            main,
            "splash:cwd-heading",
            Role::Heading,
            "Current directory",
        );
        b.set_bounds_xywh(
            cwd_heading,
            layout.cwd_card.x,
            layout.cwd_card.y - 23.0 * scale,
            layout.cwd_card.w,
            20.0 * scale,
        );
        let cwd_label = b.add_label(
            main,
            "splash:cwd",
            format!("{} — {cwd}", splash::short_label(&cwd)),
        );
        b.set_bounds(cwd_label, layout.cwd_card);

        let sources = self.splash_quick_sources();
        for (i, (source, label)) in sources.iter().enumerate() {
            let Some(rect) = layout.quick.get(i) else {
                break;
            };
            let action_label = match source {
                SidebarSource::Agent(_) => format!("New {label} session in this directory"),
                SidebarSource::Shell => "New shell session in this directory".to_string(),
            };
            let id = b.add(
                main,
                format!("splash:quick:{i}"),
                Role::Button,
                action_label,
            );
            b.set_bounds(id, *rect);
            b.on_click(id, AppAction::SplashQuick(i));
        }

        let recents = self.splash_recent_projects();
        let recent_heading = b.add(
            main,
            "splash:recent-heading",
            Role::Heading,
            "Recent projects",
        );
        b.set_bounds_xywh(
            recent_heading,
            layout.inner.x,
            layout.recent_top - 23.0 * scale,
            layout.inner.w,
            20.0 * scale,
        );
        if recents.is_empty() {
            let empty = b.add_label(main, "splash:recent-empty", "No recent projects yet — start in the current directory and your layout will be saved here.");
            b.set_bounds_xywh(
                empty,
                layout.inner.x,
                layout.recent_top,
                layout.inner.w,
                20.0 * scale,
            );
        } else {
            let list = b.add(main, "splash:recent-list", Role::List, "Recent projects");
            if let (Some(first), Some(last)) =
                (layout.recent_rows.first(), layout.recent_rows.last())
            {
                b.set_bounds_xywh(list, first.x, first.y, first.w, last.y + last.h - first.y);
            }
            let now = workspace_store::now_ms();
            let home = dirs::home_dir();
            for (i, project) in recents.iter().enumerate() {
                let (Some(row), Some(forget)) = (layout.recent_rows.get(i), layout.forget.get(i))
                else {
                    break;
                };
                let name = splash::short_label(&project.cwd);
                let shown =
                    files::display_path(std::path::Path::new(&project.cwd), home.as_deref());
                let detail = if project.exists {
                    format!("{shown} · {}", splash::time_ago(project.last_opened, now))
                } else {
                    format!("{shown} · missing")
                };
                let item = b.add(
                    list,
                    format!("splash:recent:{i}"),
                    Role::ListItem,
                    format!("{name} — {detail}"),
                );
                b.set_bounds(item, *row);
                b.set_disabled(item, !project.exists);
                b.on_click(item, AppAction::SplashRecent(i));
                let forget_id = b.add(
                    item,
                    format!("splash:forget:{i}"),
                    Role::Button,
                    format!("Forget recent project {name}"),
                );
                b.set_bounds(forget_id, *forget);
                b.on_click(forget_id, AppAction::SplashForget(i));
            }
        }

        let skip = b.add(
            main,
            "splash:skip",
            Role::Button,
            "Skip — open a fresh session here",
        );
        b.set_bounds(skip, layout.skip);
        b.set_keyboard_shortcut(skip, "Escape");
        b.on_click(skip, AppAction::SplashSkip);

        if self.splash_drag_over {
            let drop = b.add(main, "splash:drop", Role::Alert, "Drop to continue");
            b.set_bounds_xywh(drop, 0.0, 0.0, w, h);
            b.set_live(drop, true);
        }
    }

    // ---- main chrome ----

    fn build_sidebar_a11y(&mut self, b: &mut TreeBuilder) {
        if !self.sidebar_visible() {
            return;
        }
        let scale = self.scale;
        let sb = ui::sidebar_box(self.height as f32, scale, self.extra_bottom());
        let region = b.add(ROOT_ID, "sidebar", Role::Complementary, "Sessions sidebar");
        b.set_bounds(region, sb);

        let sources = self.sidebar_sources();
        let lay = ui::sidebar_layout(sb, scale, sources.len());
        let row_h = ui::SIDEBAR_AGENT_ROW_H * scale;
        let visible = ((lay.agents.h / row_h.max(1.0)).floor() as usize).max(1);
        let scroll = self.agent_scroll.min(sources.len().saturating_sub(visible));
        for (i, row) in sources.iter().enumerate().skip(scroll).take(visible) {
            let ry = lay.agents.y + (i - scroll) as f32 * row_h;
            let label = if row.is_default {
                format!("{} (default)", row.label)
            } else {
                row.label.clone()
            };
            let id = b.add(region, format!("sidebar:agent:{i}"), Role::Button, label);
            b.set_bounds_xywh(
                id,
                lay.agents.x + 2.0 * scale,
                ry,
                (lay.agents.w - 4.0 * scale).max(0.0),
                (row_h - 2.0 * scale).max(0.0),
            );
            b.set_description(
                region,
                "Activate an agent to open it in a new tab, or drag it into a pane to split.",
            );
            b.on_click(id, Self::sidebar_source_action(row.source));
        }

        let sessions = b.add(region, "sidebar:sessions", Role::List, "Sessions");
        b.set_bounds(sessions, lay.sessions);
        let rows = self.sidebar_rows();
        let session_h = ui::SIDEBAR_ROW_H * scale;
        let visible = ((lay.sessions.h / session_h.max(1.0)).floor() as usize).max(1);
        let scroll = self.sidebar_scroll.min(rows.len().saturating_sub(visible));
        if rows.is_empty() {
            let empty = b.add_label(sessions, "sidebar:sessions-empty", "No sessions");
            b.set_bounds_xywh(
                empty,
                lay.sessions.x,
                lay.sessions.y,
                lay.sessions.w,
                session_h,
            );
        }
        for (i, row) in rows.iter().enumerate().skip(scroll).take(visible) {
            let ry = lay.sessions.y + (i - scroll) as f32 * session_h;
            let mut description = format!("{} · {}", row.state.label(), row.detail);
            if row.activity {
                description.push_str(" · new output");
            }
            let id = b.add(
                sessions,
                format!("sidebar:session:{}", row.pane),
                Role::ListItem,
                row.title.clone(),
            );
            b.set_bounds_xywh(
                id,
                lay.sessions.x,
                ry,
                lay.sessions.w,
                (session_h - 2.0 * scale).max(0.0),
            );
            b.set_selected(id, row.active);
            b.set_description(id, description);
            b.on_click(
                id,
                AppAction::FocusSession {
                    tab: row.tab,
                    pane: row.pane,
                },
            );
        }
    }

    fn build_tab_bar_a11y(&mut self, b: &mut TreeBuilder) {
        let scale = self.scale;
        let bar = self.tab_bar_box();
        let titles: Vec<String> = self.tabs.iter().map(|t| self.tab_title(t)).collect();
        let px = UI_PX * scale;
        let widths: Vec<f32> = titles
            .iter()
            .map(|t| self.a11y_text_width(t, px, 500))
            .collect();
        let (rects, plus) = ui::tab_layout(&widths, bar);
        let tab_list = b.add(ROOT_ID, "tabbar", Role::TabList, "Tabs");
        b.set_bounds(tab_list, bar);
        for (i, title) in titles.iter().enumerate() {
            let Some(rect) = rects.get(i) else { break };
            let id = b.add(tab_list, format!("tab:{i}"), Role::Tab, title.clone());
            b.set_bounds(id, *rect);
            b.set_selected(id, i == self.active_tab);
            let has_activity = i != self.active_tab
                && self
                    .tabs
                    .get(i)
                    .map(|t| {
                        t.layout
                            .panes()
                            .iter()
                            .any(|p| self.panes.get(p).map(|p| p.has_activity).unwrap_or(false))
                    })
                    .unwrap_or(false);
            if has_activity {
                b.set_description(id, "Has new output");
            }
            b.on_click(id, AppAction::SelectTab(i));
            b.on_focus(id, AppAction::SelectTab(i));
            let close = ui::tab_close_rect(*rect, scale);
            let close_id = b.add(
                id,
                format!("tab:{i}:close"),
                Role::Button,
                format!("Close tab {title}"),
            );
            b.set_bounds(close_id, close);
            b.on_click(close_id, AppAction::CloseTab(i));
        }
        let new_tab = b.add(tab_list, "tab:new", Role::Button, "New tab");
        b.set_bounds(new_tab, plus);
        b.set_keyboard_shortcut(new_tab, Command::NewTab.shortcut());
        b.on_click(new_tab, AppAction::NewTab);
    }

    fn build_panes_a11y(&mut self, b: &mut TreeBuilder) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let content = self.content_rect();
        let rects = tab.visible_rects(content);
        let active = tab.active;
        let tab_count = self.tabs.len();
        for (id, rect) in rects {
            let Some(p) = self.panes.get(&id) else {
                continue;
            };
            let title = pane_label(p);
            let node = b.add(ROOT_ID, format!("pane:{id}"), Role::Terminal, title.clone());
            b.set_bounds_xywh(node, rect.x, rect.y, rect.w, rect.h);
            let cwd = self.pane_cwd(id).or_else(|| p.cwd.clone());
            let state = if let Some(code) = p.exited {
                format!("exited with code {code}")
            } else {
                p.awareness.current().label().to_string()
            };
            let mut description = format!(
                "Terminal pane, tab {} of {}, {} columns by {} rows, {}",
                self.active_tab + 1,
                tab_count,
                p.term.cols(),
                p.term.rows(),
                state
            );
            if let Some(cwd) = cwd {
                description.push_str(&format!(
                    ", {}",
                    files::display_path(&cwd, dirs::home_dir().as_deref())
                ));
            }
            if p.exited.is_some() {
                description.push_str(". Press Enter to restart.");
            }
            if p.scroll_offset > 0 {
                description.push_str(&format!(" Scrolled up {} lines.", p.scroll_offset));
            }
            if tab.is_maximized(id) {
                description.push_str(" Maximized.");
            }
            b.set_description(node, description);
            b.set_value(node, pane_visible_text(p));
            b.set_selected(node, active == id);
            let page = (p.rows.max(1) as isize).min(40);
            b.on_scroll(
                node,
                Some(AppAction::ScrollPane(id, page)),
                Some(AppAction::ScrollPane(id, -page)),
            );
            b.on_click(node, AppAction::FocusPane(id));
            b.on_focus(node, AppAction::FocusPane(id));
        }
    }

    fn build_special_keys_a11y(&mut self, b: &mut TreeBuilder) {
        if !self.special_keys_open {
            return;
        }
        let scale = self.scale;
        let status_y = self.height as f32 - (ui::STATUS_BAR * scale + self.extra_bottom());
        let area = Box2::new(
            0.0,
            status_y - ui::SPECIAL_BAR * scale,
            self.width as f32,
            ui::SPECIAL_BAR * scale,
        );
        let tw: Vec<f32> = SPECIAL_KEYS
            .iter()
            .map(|(label, _)| self.a11y_text_width(label, 12.0 * scale, 500))
            .collect();
        let rects = ui::special_keys_layout(area, &tw, scale);
        let bar = b.add(ROOT_ID, "special_keys", Role::Toolbar, "Special keys");
        b.set_bounds(bar, area);
        for (i, (label, _)) in SPECIAL_KEYS.iter().enumerate() {
            let Some(rect) = rects.get(i) else { break };
            if rect.x + rect.w > area.x + area.w {
                continue;
            }
            let id = b.add(bar, format!("special:key:{i}"), Role::Button, *label);
            b.set_bounds(id, *rect);
            b.on_click(id, AppAction::SpecialKey(i));
        }
    }

    fn build_status_a11y(&mut self, b: &mut TreeBuilder) {
        let scale = self.scale;
        let status = Box2::new(
            0.0,
            self.height as f32 - (ui::STATUS_BAR * scale + self.extra_bottom()),
            self.width as f32,
            ui::STATUS_BAR * scale,
        );
        let mut text = String::new();
        if let Some(renderer) = self.renderer.as_ref() {
            let info = renderer.rhi().device_info();
            text.push_str(&format!(
                "{} renderer, {}",
                info.name,
                if info.software {
                    "software"
                } else {
                    "hardware"
                }
            ));
        } else {
            text.push_str("No renderer");
        }
        let maximized = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|tab| tab.has_maximized());
        text.push_str(&format!(
            ". Workspace {} of {}. {}{}",
            self.active_workspace + 1,
            WORKSPACE_SLOTS,
            if self.broadcast {
                "Broadcast input is on."
            } else {
                "Broadcast input is off."
            },
            if maximized { " Pane is maximized." } else { "" }
        ));
        if let Some(id) = self.active_pane_id() {
            if let Some(p) = self.panes.get(&id) {
                let cursor = p.term.cursor();
                text.push_str(&format!(
                    " Cursor line {}, column {}, grid {} by {}, zoom {} percent.",
                    cursor.row + 1,
                    cursor.col + 1,
                    p.cols,
                    p.rows,
                    (self.zoom * 100.0).round() as i32
                ));
            }
        }
        let node = b.add(ROOT_ID, "status", Role::Status, "Status bar");
        b.set_bounds(node, status);
        b.set_value(node, text);
        b.set_description(
            node,
            "Use the command palette or Ctrl+Shift+B to toggle broadcast input.",
        );

        if let Some((message, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(3) {
                let alert = b.add(ROOT_ID, "announcement", Role::Alert, "Notification");
                b.set_bounds_xywh(alert, status.x, status.y, status.w, status.h);
                b.set_value(alert, message.clone());
                b.set_live(alert, true);
            }
        }
    }

    // ---- search / palette ----

    fn build_search_a11y(&mut self, b: &mut TreeBuilder) {
        let Some((query, regex, case_sensitive, whole_word, counter)) =
            self.search.as_ref().map(|ui| {
                let counter = if let Some(err) = &ui.error {
                    err.clone()
                } else if let Some(result) = &ui.result {
                    let (n, total) = result.position();
                    format!("{n} of {total} matches")
                } else {
                    String::new()
                };
                (
                    ui.query.clone(),
                    ui.regex,
                    ui.case_sensitive,
                    ui.whole_word,
                    counter,
                )
            })
        else {
            return;
        };
        let scale = self.scale;
        let bar = ui::search_bar(self.width as f32, ui::TOP_BAR * scale);
        let region = b.add(ROOT_ID, "search", Role::Search, "Find in terminal");
        b.set_bounds(region, bar);
        let input = b.add(
            region,
            "search:input",
            Role::SearchInput,
            "Find in terminal",
        );
        b.set_bounds(input, bar);
        b.set_value(input, query);
        b.set_placeholder(input, "Find…");
        b.on_set_value(input, TextTarget::SearchQuery);

        if !counter.is_empty() {
            let id = b.add_label(region, "search:counter", counter.clone());
            b.set_bounds_xywh(id, bar.x, bar.y, bar.w, bar.h);
        }
        let cw = self.a11y_text_width(&counter, UI_PX * scale, 500);
        let mut chip_x = bar.x + bar.w - cw - 18.0 * scale;
        for (key, label, on, action) in [
            (
                "regex",
                "Regular expression",
                regex,
                AppAction::SearchToggleRegex,
            ),
            (
                "case",
                "Case sensitive",
                case_sensitive,
                AppAction::SearchToggleCase,
            ),
            (
                "whole",
                "Whole word",
                whole_word,
                AppAction::SearchToggleWholeWord,
            ),
        ] {
            let w = self.a11y_text_width(label, UI_PX * scale, 600);
            chip_x -= w.max(24.0 * scale);
            let id = b.add(region, format!("search:{key}"), Role::CheckBox, label);
            b.set_bounds_xywh(
                id,
                chip_x,
                bar.y + 4.0 * scale,
                w.max(24.0 * scale),
                bar.h - 8.0 * scale,
            );
            b.set_toggled(id, on);
            b.on_click(id, action);
            chip_x -= 8.0 * scale;
        }
    }

    fn build_palette_a11y(&mut self, b: &mut TreeBuilder) {
        let Some(p) = self.palette.as_ref() else {
            return;
        };
        let scale = self.scale;
        let (panel, input, list) =
            ui::palette_panel(self.width as f32, self.height as f32, p.items.len());
        let dialog = b.add(ROOT_ID, "palette", Role::Dialog, "Command palette");
        b.set_bounds(dialog, panel);
        b.set_modal(dialog);
        let input_id = b.add(dialog, "palette:input", Role::TextInput, "Command");
        b.set_bounds(input_id, input);
        b.set_value(input_id, p.query.clone());
        b.set_placeholder(input_id, "Type a command…");
        b.on_set_value(input_id, TextTarget::PaletteQuery);
        b.set_keyboard_shortcut(input_id, "Escape closes");

        let list_id = b.add(dialog, "palette:list", Role::List, "Commands");
        b.set_bounds(list_id, list);
        let row_h = 28.0 * scale;
        let visible = ((list.h / row_h).floor() as usize).max(1);
        if p.items.is_empty() {
            let empty = b.add_label(list_id, "palette:empty", "No matching commands");
            b.set_bounds_xywh(empty, list.x, list.y, list.w, row_h);
        }
        for (row, entry) in p.items.iter().enumerate().skip(p.scroll).take(visible) {
            let ry = list.y + (row - p.scroll) as f32 * row_h;
            let id = b.add(
                list_id,
                format!("palette:item:{row}"),
                Role::ListItem,
                entry.label(),
            );
            b.set_bounds_xywh(id, list.x, ry, list.w, (row_h - 2.0 * scale).max(0.0));
            b.set_selected(id, row == p.selected);
            if !entry.shortcut().is_empty() {
                b.set_description(id, entry.shortcut());
            }
            b.on_click(id, AppAction::PaletteActivate(row));
            b.on_focus(id, AppAction::PaletteSelect(row));
        }
    }

    // ---- side panels / overlays ----

    fn build_git_a11y(&mut self, b: &mut TreeBuilder) {
        if !self.git_panel_open {
            return;
        }
        let scale = self.scale;
        let lay = ui::git_panel_layout(
            self.width as f32,
            self.height as f32,
            scale,
            self.extra_bottom(),
        );
        let panel = lay.panel;
        let summary = self.git_active_summary().cloned();
        let details = self.git_detail_for_active().cloned();
        let title = match &summary {
            Some(s) => format!("Git — {}", s.label()),
            None => "Git".to_string(),
        };
        let region = b.add(ROOT_ID, "git", Role::Complementary, title);
        b.set_bounds(region, panel);

        if let Some((msg, _)) = &self.git_message {
            let id = b.add_label(region, "git:status", msg.clone());
            b.set_bounds(id, lay.message);
        }
        for (i, rect) in lay.toolbar.iter().enumerate() {
            let id = b.add(
                region,
                format!("git:toolbar:{i}"),
                Role::Button,
                ui::GIT_TOOLBAR_LABELS[i],
            );
            b.set_bounds(id, *rect);
            if self.git_busy.is_some() && i < 3 {
                b.set_disabled(id, true);
            } else {
                b.on_click(id, AppAction::GitToolbar(i));
            }
        }
        for (i, rect) in lay.tabs.iter().enumerate() {
            let id = b.add(
                region,
                format!("git:tab:{i}"),
                Role::Tab,
                ui::GIT_TAB_LABELS[i],
            );
            b.set_bounds(id, *rect);
            let selected = matches!(
                (i, self.git_tab),
                (0, GitTab::Changes) | (1, GitTab::Branches) | (2, GitTab::History)
            );
            b.set_selected(id, selected);
            b.on_click(id, AppAction::GitTab(i));
        }

        match self.git_tab {
            GitTab::Changes => {
                let rows = self.git_change_rows();
                if summary.is_none() {
                    let id = b.add_label(
                        region,
                        "git:empty",
                        "Not a git repository (or git is not installed)",
                    );
                    b.set_bounds(id, lay.content);
                } else if rows.is_empty() {
                    let id = b.add_label(region, "git:clean", "Working tree clean");
                    b.set_bounds(id, lay.content);
                } else {
                    let list = b.add(region, "git:changes", Role::List, "Changed files");
                    b.set_bounds(list, lay.content);
                    let row_h = ui::GIT_ROW_H * scale;
                    let visible = ((lay.content.h / row_h).floor() as usize).max(1);
                    for (i, row) in rows.iter().enumerate().skip(self.git_scroll).take(visible) {
                        let ry = lay.content.y + (i - self.git_scroll) as f32 * row_h;
                        match row {
                            GitChangeRow::Header { label } => {
                                let id = b.add_label(
                                    list,
                                    format!("git:change-header:{i}"),
                                    label.clone(),
                                );
                                b.set_bounds_xywh(id, lay.content.x, ry, lay.content.w, row_h);
                            }
                            GitChangeRow::File { path, badge, group } => {
                                let row_id = b.add(
                                    list,
                                    format!("git:file:{i}"),
                                    Role::ListItem,
                                    path.clone(),
                                );
                                b.set_bounds_xywh(row_id, lay.content.x, ry, lay.content.w, row_h);
                                b.set_description(
                                    row_id,
                                    format!("{} ({badge})", group.stage_label()),
                                );
                                let row_rect = Box2::new(
                                    lay.content.x + 4.0 * scale,
                                    ry,
                                    (lay.content.w - 8.0 * scale).max(0.0),
                                    (row_h - 2.0 * scale).max(0.0),
                                );
                                let (stage_rect, discard_rect) =
                                    ui::git_file_action_boxes(row_rect, scale);
                                let stage_id = b.add(
                                    region,
                                    format!("git:file:{i}:stage"),
                                    Role::Button,
                                    group.stage_label(),
                                );
                                b.set_bounds(stage_id, stage_rect);
                                b.on_click(
                                    stage_id,
                                    match group {
                                        GitChangeGroup::Staged => {
                                            AppAction::GitUnstageFile(path.clone())
                                        }
                                        _ => AppAction::GitStageFile(path.clone()),
                                    },
                                );
                                let discard_id = b.add(
                                    region,
                                    format!("git:file:{i}:discard"),
                                    Role::Button,
                                    "Discard",
                                );
                                b.set_bounds(discard_id, discard_rect);
                                b.on_click(
                                    discard_id,
                                    AppAction::GitDiscardFile(
                                        path.clone(),
                                        *group == GitChangeGroup::Untracked,
                                    ),
                                );
                            }
                        }
                    }
                }
            }
            GitTab::Branches => {
                let rows = self.git_branch_rows();
                if details.is_none() {
                    let id = b.add_label(
                        region,
                        "git:branches-empty",
                        "Not a git repository (or git is not installed)",
                    );
                    b.set_bounds(id, lay.content);
                } else if rows.is_empty() {
                    let id = b.add_label(region, "git:branches-empty", "No branches yet");
                    b.set_bounds(id, lay.content);
                } else {
                    let list = b.add(region, "git:branches", Role::List, "Branches");
                    b.set_bounds(list, lay.content);
                    let row_h = ui::GIT_ROW_H * scale;
                    let visible = ((lay.content.h / row_h).floor() as usize).max(1);
                    for (i, row) in rows.iter().enumerate().skip(self.git_scroll).take(visible) {
                        let ry = lay.content.y + (i - self.git_scroll) as f32 * row_h;
                        match row {
                            GitBranchRow::Header(label) => {
                                let id = b.add_label(
                                    list,
                                    format!("git:branch-header:{i}"),
                                    label.clone(),
                                );
                                b.set_bounds_xywh(id, lay.content.x, ry, lay.content.w, row_h);
                            }
                            GitBranchRow::Local {
                                name,
                                upstream,
                                current,
                            } => {
                                let id = b.add(
                                    list,
                                    format!("git:branch:{i}"),
                                    Role::Button,
                                    name.clone(),
                                );
                                b.set_bounds_xywh(id, lay.content.x, ry, lay.content.w, row_h);
                                if let Some(up) = upstream {
                                    b.set_description(id, format!("Tracking {up}"));
                                }
                                if *current {
                                    b.set_selected(id, true);
                                } else {
                                    b.on_click(id, AppAction::GitBranchCheckout(name.clone()));
                                }
                            }
                            GitBranchRow::Remote { name } => {
                                let id = b.add(
                                    list,
                                    format!("git:branch:{i}"),
                                    Role::Button,
                                    name.clone(),
                                );
                                b.set_bounds_xywh(id, lay.content.x, ry, lay.content.w, row_h);
                                b.set_description(id, "Remote branch");
                                b.on_click(id, AppAction::GitBranchRemote(name.clone()));
                            }
                        }
                    }
                }
            }
            GitTab::History => match &details {
                None => {
                    let id = b.add_label(
                        region,
                        "git:history-empty",
                        "Not a git repository (or git is not installed)",
                    );
                    b.set_bounds(id, lay.content);
                }
                Some(details) if details.commits.is_empty() => {
                    let id = b.add_label(region, "git:history-empty", "No commits yet");
                    b.set_bounds(id, lay.content);
                }
                Some(details) => {
                    let list = b.add(region, "git:history", Role::List, "Commit history");
                    b.set_bounds(list, lay.content);
                    let row_h = ui::GIT_COMMIT_ROW_H * scale;
                    let visible = ((lay.content.h / row_h).floor() as usize).max(1);
                    for (i, commit) in details
                        .commits
                        .iter()
                        .enumerate()
                        .skip(self.git_scroll)
                        .take(visible)
                    {
                        let ry = lay.content.y + (i - self.git_scroll) as f32 * row_h;
                        let subject = if commit.subject.is_empty() {
                            "(no subject)"
                        } else {
                            commit.subject.as_str()
                        };
                        let id = b.add(
                            list,
                            format!("git:commit:{i}"),
                            Role::ListItem,
                            format!("{} {subject}", commit.short_hash),
                        );
                        b.set_bounds_xywh(id, lay.content.x, ry, lay.content.w, row_h);
                        let mut description = format!("{} · {}", commit.author, commit.hash);
                        if !commit.refs.is_empty() {
                            description.push_str(&format!(" · {}", commit.refs.join(", ")));
                        }
                        b.set_description(id, description);
                        if self.git_selected_commit.as_deref() == Some(commit.hash.as_str()) {
                            b.set_selected(id, true);
                        }
                        b.on_click(id, AppAction::GitSelectCommit(commit.hash.clone()));
                    }
                }
            },
        }

        if self.git_tab == GitTab::Branches {
            let rect = ui::git_new_branch_box(lay.footer, scale);
            let id = b.add(region, "git:new-branch", Role::Button, "New branch");
            b.set_bounds(id, rect);
            b.on_click(id, AppAction::GitNewBranch);
        } else if self.git_tab == GitTab::History && self.git_selected_commit.is_some() {
            let labels = [
                "Soft rollback",
                "Mixed rollback",
                "Hard rollback",
                "Checkout commit",
            ];
            for (i, rect) in ui::git_footer_actions(lay.footer, scale, 4)
                .iter()
                .enumerate()
            {
                let id = b.add(region, format!("git:footer:{i}"), Role::Button, labels[i]);
                b.set_bounds(id, *rect);
                b.on_click(id, AppAction::GitFooterAction(i));
            }
        }
    }

    fn build_settings_a11y(&mut self, b: &mut TreeBuilder) {
        if !self.settings_open {
            return;
        }
        let scale = self.scale;
        let dialog = b.add(ROOT_ID, "settings", Role::Dialog, "Settings");
        b.set_modal(dialog);
        let close = |b: &mut TreeBuilder, rect: Box2| {
            let id = b.add(dialog, "settings:close", Role::Button, "Close settings");
            b.set_bounds(id, rect);
            b.set_keyboard_shortcut(id, "Escape");
            b.on_click(id, AppAction::SettingsClose);
        };
        match self.settings_page {
            SettingsPage::General => {
                let themes = Theme::all();
                let lay =
                    ui::settings_layout(self.width as f32, self.height as f32, themes.len(), scale);
                b.set_bounds(dialog, lay.panel);
                let all_tabs = ui::settings_tab_boxes_all(lay.panel, scale);
                for (i, (label, rect)) in ui::SETTINGS_TABS.iter().zip(all_tabs.iter()).enumerate()
                {
                    let key = match i {
                        0 => "settings:tab:general".to_string(),
                        1 => "settings:tab:agents".to_string(),
                        other => format!("settings:tab:{other}"),
                    };
                    let tab = b.add(dialog, key, Role::Tab, *label);
                    b.set_bounds(tab, *rect);
                    b.set_selected(tab, i == 0);
                    b.on_click(tab, AppAction::SettingsTabIndex(i));
                }
                close(b, lay.close);
                let heading = b.add(dialog, "settings:theme-label", Role::Heading, "Theme");
                b.set_bounds_xywh(
                    heading,
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 38.0 * scale,
                    lay.panel.w - 32.0 * scale,
                    20.0 * scale,
                );
                let group = b.add(dialog, "settings:themes", Role::RadioGroup, "Theme");
                if let (Some(first), Some(last)) = (lay.theme_rows.first(), lay.theme_rows.last()) {
                    b.set_bounds_xywh(group, first.x, first.y, first.w, last.y + last.h - first.y);
                }
                for (i, row) in lay.theme_rows.iter().enumerate() {
                    let id = b.add(
                        group,
                        format!("settings:theme:{i}"),
                        Role::RadioButton,
                        themes[i].name.clone(),
                    );
                    b.set_bounds(id, *row);
                    b.set_toggled(id, i == self.theme_index);
                    b.on_click(id, AppAction::SetTheme(i));
                }

                let spin = b.add(dialog, "settings:font-size", Role::SpinButton, "Font size");
                b.set_bounds_xywh(
                    spin,
                    lay.font_minus.x,
                    lay.font_minus.y,
                    lay.font_plus.x + lay.font_plus.w - lay.font_minus.x,
                    lay.font_minus.h,
                );
                b.set_value(spin, format!("{:.0} px", self.font_size));
                if let Some(node) = b.node_mut(spin) {
                    node.set_numeric_value(self.font_size as f64);
                    node.set_min_numeric_value(config::MIN_FONT_PX as f64);
                    node.set_max_numeric_value(config::MAX_FONT_PX as f64);
                    node.set_numeric_value_step(1.0);
                }
                b.on_increment(spin, AppAction::FontSizeDelta(1));
                b.on_decrement(spin, AppAction::FontSizeDelta(-1));

                let family = b.add(
                    dialog,
                    "settings:font-family",
                    Role::ComboBox,
                    "Font family",
                );
                b.set_bounds_xywh(
                    family,
                    lay.font_family_minus.x,
                    lay.font_family_minus.y,
                    lay.font_family_plus.x + lay.font_family_plus.w - lay.font_family_minus.x,
                    lay.font_family_minus.h,
                );
                b.set_value(family, self.font_family_label());
                if let Some(node) = b.node_mut(family) {
                    node.set_expanded(false);
                }
                b.on_increment(family, AppAction::FontFamilyDelta(1));
                b.on_decrement(family, AppAction::FontFamilyDelta(-1));
                b.on_click(family, AppAction::FontFamilyDelta(1));

                let line = b.add(
                    dialog,
                    "settings:line-height",
                    Role::SpinButton,
                    "Line height",
                );
                b.set_bounds_xywh(
                    line,
                    lay.line_minus.x,
                    lay.line_minus.y,
                    lay.line_plus.x + lay.line_plus.w - lay.line_minus.x,
                    lay.line_minus.h,
                );
                b.set_value(line, format!("{:.2}", self.line_height));
                if let Some(node) = b.node_mut(line) {
                    node.set_numeric_value(self.line_height as f64);
                    node.set_numeric_value_step(0.1);
                }
                b.on_increment(line, AppAction::LineHeightDelta(1));
                b.on_decrement(line, AppAction::LineHeightDelta(-1));

                let bold = b.add(dialog, "settings:bold", Role::SpinButton, "Bold weight");
                b.set_bounds_xywh(
                    bold,
                    lay.bold_prev.x,
                    lay.bold_prev.y,
                    lay.bold_next.x + lay.bold_next.w - lay.bold_prev.x,
                    lay.bold_prev.h,
                );
                b.set_value(bold, self.bold_weight.to_string());
                if let Some(node) = b.node_mut(bold) {
                    node.set_numeric_value(self.bold_weight as f64);
                    node.set_numeric_value_step(1.0);
                }
                b.on_increment(bold, AppAction::BoldDelta(1));
                b.on_decrement(bold, AppAction::BoldDelta(-1));

                for (key, label, checked, rect, action) in [
                    (
                        "copy-on-select",
                        "Copy on select",
                        self.copy_on_select,
                        lay.copy_on_select,
                        AppAction::ToggleCopyOnSelect,
                    ),
                    (
                        "cursor-blink",
                        "Cursor blink",
                        self.cursor_blink,
                        lay.cursor_blink,
                        AppAction::ToggleCursorBlink,
                    ),
                    (
                        "ligatures",
                        "Font ligatures",
                        self.ligatures,
                        lay.ligatures,
                        AppAction::ToggleLigatures,
                    ),
                    (
                        "desktop-notifications",
                        "Desktop notifications",
                        self.notifications.desktop,
                        lay.desktop_notifications,
                        AppAction::ToggleDesktopNotifications,
                    ),
                ] {
                    let id = b.add(dialog, format!("settings:{key}"), Role::CheckBox, label);
                    b.set_bounds(id, rect);
                    b.set_toggled(id, checked);
                    b.on_click(id, action);
                }

                let agent = b.add(
                    dialog,
                    "settings:default-agent",
                    Role::ComboBox,
                    "New tab opens",
                );
                b.set_bounds_xywh(
                    agent,
                    lay.default_agent_prev.x,
                    lay.default_agent_prev.y,
                    lay.default_agent_next.x + lay.default_agent_next.w - lay.default_agent_prev.x,
                    lay.default_agent_prev.h,
                );
                b.set_value(agent, self.default_agent_label());
                if let Some(node) = b.node_mut(agent) {
                    node.set_expanded(false);
                }
                b.on_increment(agent, AppAction::DefaultAgentDelta(1));
                b.on_decrement(agent, AppAction::DefaultAgentDelta(-1));
                b.on_click(agent, AppAction::DefaultAgentDelta(1));

                let worktree = b.add(
                    dialog,
                    "settings:worktree-base",
                    Role::Button,
                    "Edit worktree base directory",
                );
                b.set_bounds(worktree, lay.worktree_base);
                b.set_description(worktree, self.worktree_base_dir.clone());
                b.set_value(worktree, self.worktree_base_dir.clone());
                b.on_click(worktree, AppAction::EditWorktreeBase);

                let opacity = b.add(
                    dialog,
                    "settings:opacity",
                    Role::SpinButton,
                    "Background opacity",
                );
                b.set_bounds_xywh(
                    opacity,
                    lay.opacity_minus.x,
                    lay.opacity_minus.y,
                    lay.opacity_plus.x + lay.opacity_plus.w - lay.opacity_minus.x,
                    lay.opacity_minus.h,
                );
                b.set_value(opacity, format!("{:.0}%", self.opacity * 100.0));
                if let Some(node) = b.node_mut(opacity) {
                    node.set_numeric_value((self.opacity * 100.0).round() as f64);
                    node.set_numeric_value_step(5.0);
                }
                b.on_increment(opacity, AppAction::OpacityDelta(5));
                b.on_decrement(opacity, AppAction::OpacityDelta(-5));
            }
            SettingsPage::Agents => {
                let lay = ui::agents_settings_layout(
                    self.width as f32,
                    self.height as f32,
                    self.agents.len(),
                    scale,
                );
                b.set_bounds(dialog, lay.panel);
                for (i, (label, rect)) in ui::SETTINGS_TABS.iter().zip(lay.tabs.iter()).enumerate()
                {
                    let key = match i {
                        0 => "settings:tab:general".to_string(),
                        1 => "settings:tab:agents".to_string(),
                        other => format!("settings:tab:{other}"),
                    };
                    let tab = b.add(dialog, key, Role::Tab, *label);
                    b.set_bounds(tab, *rect);
                    b.set_selected(tab, i == 1);
                    b.on_click(tab, AppAction::SettingsTabIndex(i));
                }
                close(b, lay.close);

                let agent = b.add(
                    dialog,
                    "settings:default-agent",
                    Role::ComboBox,
                    "Default agent",
                );
                b.set_bounds_xywh(
                    agent,
                    lay.default_agent_prev.x,
                    lay.default_agent_prev.y,
                    lay.default_agent_next.x + lay.default_agent_next.w - lay.default_agent_prev.x,
                    lay.default_agent_prev.h,
                );
                b.set_value(agent, self.default_agent_label());
                if let Some(node) = b.node_mut(agent) {
                    node.set_expanded(false);
                }
                b.on_increment(agent, AppAction::DefaultAgentDelta(1));
                b.on_decrement(agent, AppAction::DefaultAgentDelta(-1));
                b.on_click(agent, AppAction::DefaultAgentDelta(1));

                let default_id = self.default_agent.as_deref();
                let add_agent = b.add(dialog, "settings:add-agent", Role::Button, "Add agent…");
                b.set_bounds(add_agent, lay.add_agent);
                b.on_click(add_agent, AppAction::EditAgent(None));
                for (i, agent) in self.agents.iter().enumerate() {
                    let Some(row) = lay.agent_rows.get(i) else {
                        break;
                    };
                    let is_default = default_id == Some(agent.id.as_str());
                    let visible = self.agent_is_visible(&agent.id) || is_default;
                    let id = b.add(
                        dialog,
                        format!("settings:agent:{}", agent.id),
                        Role::CheckBox,
                        agent.label.clone(),
                    );
                    b.set_bounds(id, *row);
                    b.set_toggled(id, visible);
                    b.set_disabled(id, is_default);
                    if is_default {
                        b.set_description(id, "Default agent — always visible in the sidebar");
                    }
                    b.on_click(id, AppAction::ToggleAgentVisible(agent.id.clone()));
                    let edit = b.add(
                        dialog,
                        format!("settings:agent-edit:{}", agent.id),
                        Role::Button,
                        format!("Edit {}", agent.label),
                    );
                    b.set_bounds(id, *row);
                    b.on_click(edit, AppAction::EditAgent(Some(agent.id.clone())));
                }
            }
            SettingsPage::Updates => {
                let lay = ui::updates_settings_layout(self.width as f32, self.height as f32, scale);
                b.set_bounds(dialog, lay.panel);
                for (i, (label, rect)) in ui::SETTINGS_TABS.iter().zip(lay.tabs.iter()).enumerate()
                {
                    let key = match i {
                        0 => "settings:tab:general".to_string(),
                        1 => "settings:tab:agents".to_string(),
                        other => format!("settings:tab:{other}"),
                    };
                    let tab = b.add(dialog, key, Role::Tab, *label);
                    b.set_bounds(tab, *rect);
                    b.set_selected(tab, i == 6);
                    b.on_click(tab, AppAction::SettingsTabIndex(i));
                }
                close(b, lay.close);
                let heading = b.add(
                    dialog,
                    "settings:update-version",
                    Role::Heading,
                    format!("Current version: v{}", updater::current_version()),
                );
                b.set_bounds_xywh(
                    heading,
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 38.0 * scale,
                    lay.panel.w - 32.0 * scale,
                    20.0 * scale,
                );
                let status = b.add_label(
                    dialog,
                    "settings:update-status",
                    self.update_state.status_text(),
                );
                b.set_bounds_xywh(
                    status,
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 62.0 * scale,
                    lay.panel.w - 32.0 * scale,
                    20.0 * scale,
                );
                let latest = match self.update_state.info() {
                    Some(info) => match &info.name {
                        Some(name) if !name.trim().is_empty() => {
                            format!("Latest release: v{} — {}", info.version, name)
                        }
                        _ => format!("Latest release: v{}", info.version),
                    },
                    None => "Latest release: —".to_string(),
                };
                let latest_id = b.add_label(dialog, "settings:update-latest", latest);
                b.set_bounds_xywh(
                    latest_id,
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 86.0 * scale,
                    lay.panel.w - 32.0 * scale,
                    20.0 * scale,
                );
                let notes = self
                    .update_state
                    .info()
                    .and_then(|info| info.notes.as_deref())
                    .map(str::trim)
                    .filter(|notes| !notes.is_empty())
                    .unwrap_or("No release notes")
                    .to_string();
                let notes_id = b.add_label(dialog, "settings:update-notes", notes);
                b.set_bounds(notes_id, lay.notes);
                let check = b.add(
                    dialog,
                    "settings:update-check",
                    Role::Button,
                    "Check for updates",
                );
                b.set_bounds(check, lay.check);
                b.set_disabled(check, self.update_state.is_busy());
                b.on_click(check, AppAction::UpdateCheck);
                let install = b.add(
                    dialog,
                    "settings:update-install",
                    Role::Button,
                    self.update_state.install_button_label(),
                );
                b.set_bounds(install, lay.install);
                b.set_disabled(install, self.update_state.install_action().is_none());
                b.on_click(install, AppAction::UpdateInstall);
            }
            SettingsPage::Snippets
            | SettingsPage::Envs
            | SettingsPage::Plugins
            | SettingsPage::Keybindings => {
                let scale = self.scale;
                let panel = match self.settings_page {
                    SettingsPage::Snippets => {
                        ui::list_settings_layout(
                            self.width as f32,
                            self.height as f32,
                            scale,
                            self.snippets.len(),
                        )
                        .panel
                    }
                    SettingsPage::Envs => {
                        ui::list_settings_layout(
                            self.width as f32,
                            self.height as f32,
                            scale,
                            self.envs.len(),
                        )
                        .panel
                    }
                    SettingsPage::Plugins => {
                        ui::list_settings_layout(
                            self.width as f32,
                            self.height as f32,
                            scale,
                            self.plugin_manifests.len(),
                        )
                        .panel
                    }
                    SettingsPage::Keybindings => {
                        ui::keybindings_settings_layout(
                            self.width as f32,
                            self.height as f32,
                            scale,
                            Command::ALL.len(),
                        )
                        .panel
                    }
                    _ => unreachable!(),
                };
                b.set_bounds(dialog, panel);
                let tabs = ui::settings_tab_boxes_all(panel, scale);
                for (i, (label, rect)) in ui::SETTINGS_TABS.iter().zip(tabs.iter()).enumerate() {
                    let id = b.add(dialog, format!("settings:tab:{i}"), Role::Tab, *label);
                    b.set_bounds(id, *rect);
                    b.set_selected(id, i == self.settings_page.tab_index());
                    b.on_click(id, AppAction::SettingsTabIndex(i));
                }
                close(
                    b,
                    Box2::new(
                        panel.x + panel.w - 34.0 * scale,
                        panel.y + 8.0 * scale,
                        24.0 * scale,
                        24.0 * scale,
                    ),
                );
                let heading = match self.settings_page {
                    SettingsPage::Snippets => format!("Prompt snippets ({})", self.snippets.len()),
                    SettingsPage::Envs => format!("Execution environments ({})", self.envs.len()),
                    SettingsPage::Plugins => {
                        format!("Declarative plugins ({})", self.plugin_manifests.len())
                    }
                    SettingsPage::Keybindings => "Custom keybindings".to_string(),
                    _ => String::new(),
                };
                let label = b.add_label(dialog, "settings:page-heading", heading);
                b.set_bounds_xywh(
                    label,
                    panel.x + 16.0 * scale,
                    panel.y + 40.0 * scale,
                    panel.w - 32.0 * scale,
                    20.0 * scale,
                );
            }
        }
    }

    fn build_todo_a11y(&mut self, b: &mut TreeBuilder) {
        if !self.todo_open {
            return;
        }
        let scale = self.scale;
        let lay = self.todo_list_layout();
        let dir_text = self
            .todo_dir
            .as_deref()
            .map(|d| files::display_path(d, dirs::home_dir().as_deref()))
            .unwrap_or_default();
        let region = b.add(
            ROOT_ID,
            "todo",
            Role::Complementary,
            format!("Todo.txt — {dir_text}"),
        );
        b.set_bounds(region, lay.panel);
        b.set_description(region, "Space or Enter toggles the selected task. D opens the dispatch menu for the selected task, A for all open tasks. Up and Down select. Page Up and Page Down scroll. Escape closes.");
        let list = b.add(region, "todo:list", Role::List, "Tasks");
        let list_y = lay.list_y;
        let list_h = lay.list_h;
        if let Some(err) = &self.todo_error {
            let id = b.add_label(region, "todo:error", err.clone());
            b.set_bounds_xywh(id, lay.panel.x, list_y, lay.panel.w, lay.row_h);
        } else if self.todo_items.is_empty() {
            let id = b.add_label(region, "todo:empty", "No tasks");
            b.set_bounds_xywh(id, lay.panel.x, list_y, lay.panel.w, lay.row_h);
        }
        let total = self.todo_items.len();
        let visible = lay.visible;
        let scroll = ui::clamp_list_scroll(self.todo_scroll, total, visible);
        b.set_scroll_y(
            list,
            scroll as f64,
            0.0,
            total.saturating_sub(visible) as f64,
        );
        b.set_bounds_xywh(list, lay.panel.x, list_y, lay.panel.w, list_h);
        for (i, item) in self.todo_items.iter().enumerate() {
            let id = b.add(
                list,
                format!("todo:item:{i}"),
                Role::CheckBox,
                item.text.clone(),
            );
            if i >= scroll && i < scroll + visible {
                b.set_bounds_xywh(
                    id,
                    lay.panel.x + 6.0 * scale,
                    list_y + (i - scroll) as f32 * lay.row_h,
                    (lay.panel.w - 12.0 * scale).max(0.0),
                    (lay.row_h - 2.0 * scale).max(0.0),
                );
            }
            b.set_toggled(id, item.done);
            b.set_selected(id, i == self.todo_selected);
            let task_text = todo::item_task_text(item);
            if let Some(a) = self.todo_assignments.get(&task_text) {
                let state = match self.panes.get(&a.pane) {
                    Some(p) if p.exited.is_some() => AgentState::Exited.label(),
                    Some(p) => p.awareness.peek(Instant::now()).label(),
                    None => "unknown",
                };
                b.set_description(id, format!("Dispatched to {} ({})", a.label, state));
            }
            b.on_click(id, AppAction::TodoToggle(i));
            b.on_focus(id, AppAction::TodoSelect(i));
        }
    }

    fn build_files_a11y(&mut self, b: &mut TreeBuilder) {
        if !self.files_open {
            return;
        }
        let scale = self.scale;
        let panel = ui::files_panel_box(
            self.width as f32,
            self.height as f32,
            scale,
            self.extra_bottom(),
            self.sidebar_inset(),
        );
        let dir_text = self
            .files_dir
            .as_deref()
            .map(|d| files::display_path(d, dirs::home_dir().as_deref()))
            .unwrap_or_default();
        let region = b.add(
            ROOT_ID,
            "files",
            Role::Complementary,
            format!("File explorer — {dir_text}"),
        );
        b.set_bounds(region, panel);
        b.set_description(
            region,
            "Enter opens a folder or inserts a file path. Backspace goes up. Escape closes.",
        );
        let list = b.add(region, "files:list", Role::List, "Files");
        let row_h = 22.0 * scale;
        let list_y = panel.y + 44.0 * scale;
        let list_h = (panel.h - 52.0 * scale).max(0.0);
        let visible = ((list_h / row_h).floor() as usize).max(1);
        let scroll = ui::palette_scroll(
            self.files_selected,
            self.files_entries.len(),
            visible,
            self.files_scroll,
        );
        b.set_scroll_y(
            list,
            scroll as f64,
            0.0,
            self.files_entries.len().saturating_sub(visible) as f64,
        );
        b.set_bounds_xywh(list, panel.x, list_y, panel.w, list_h);
        if let Some(err) = &self.files_error {
            let id = b.add_label(
                region,
                "files:error",
                format!("Cannot read directory: {err}"),
            );
            b.set_bounds_xywh(id, panel.x, list_y, panel.w, row_h);
        } else if self.files_entries.is_empty() {
            let id = b.add_label(region, "files:empty", "Empty directory");
            b.set_bounds_xywh(id, panel.x, list_y, panel.w, row_h);
        }
        for (i, entry) in self.files_entries.iter().enumerate() {
            let label = if entry.is_dir {
                format!("{}/", entry.name)
            } else {
                entry.name.clone()
            };
            let id = b.add(list, format!("file:item:{i}"), Role::ListItem, label);
            if i >= scroll && i < scroll + visible {
                b.set_bounds_xywh(
                    id,
                    panel.x + 6.0 * scale,
                    list_y + (i - scroll) as f32 * row_h,
                    (panel.w - 12.0 * scale).max(0.0),
                    (row_h - 2.0 * scale).max(0.0),
                );
            }
            b.set_selected(id, i == self.files_selected);
            b.set_description(
                id,
                if entry.is_dir {
                    "Folder"
                } else if entry.is_symlink {
                    "Symbolic link"
                } else {
                    "File"
                },
            );
            b.on_click(id, AppAction::FileActivate(i));
            b.on_focus(id, AppAction::FileSelect(i));
        }
    }

    fn build_help_a11y(&mut self, b: &mut TreeBuilder) {
        if !self.help_open {
            return;
        }
        let scale = self.scale;
        let rows = Command::ALL.len() as f32;
        let panel = Box2::new(
            (self.width as f32 - 480.0 * scale) / 2.0,
            ((self.height as f32 - (rows * 24.0 + 64.0) * scale) / 2.0).max(16.0),
            480.0 * scale,
            (rows * 24.0 + 64.0) * scale,
        );
        let dialog = b.add(ROOT_ID, "help", Role::Dialog, "Keyboard shortcuts");
        b.set_bounds(dialog, panel);
        b.set_modal(dialog);
        let close = b.add(
            dialog,
            "help:close",
            Role::Button,
            "Close keyboard shortcuts",
        );
        b.set_bounds_xywh(
            close,
            panel.x + panel.w - 34.0 * scale,
            panel.y + 8.0 * scale,
            24.0 * scale,
            24.0 * scale,
        );
        b.set_keyboard_shortcut(close, "Escape");
        b.on_click(close, AppAction::HelpClose);
        let list = b.add(dialog, "help:list", Role::List, "Shortcuts");
        b.set_bounds_xywh(
            list,
            panel.x + 8.0 * scale,
            panel.y + 36.0 * scale,
            panel.w - 16.0 * scale,
            rows * 24.0 * scale,
        );
        for (i, cmd) in Command::ALL.iter().enumerate() {
            let label = if cmd.shortcut().is_empty() {
                cmd.label().to_string()
            } else {
                format!("{} — {}", cmd.label(), cmd.shortcut())
            };
            let id = b.add(list, format!("help:row:{i}"), Role::ListItem, label);
            b.set_bounds_xywh(
                id,
                panel.x + 8.0 * scale,
                panel.y + (42.0 + i as f32 * 24.0) * scale,
                (panel.w - 16.0 * scale).max(0.0),
                22.0 * scale,
            );
        }
    }

    fn build_rename_a11y(&mut self, b: &mut TreeBuilder) {
        let Some(rename) = self.rename.as_ref() else {
            return;
        };
        let scale = self.scale;
        let w = (360.0 * scale).min(self.width as f32 - 20.0 * scale);
        let h = 36.0 * scale;
        let x = ((self.width as f32 - w) / 2.0).floor();
        let y = ui::TOP_BAR * scale + 10.0 * scale;
        let dialog = b.add(ROOT_ID, "rename", Role::Dialog, "Rename tab");
        b.set_bounds_xywh(dialog, x, y, w, h);
        b.set_modal(dialog);
        let input = b.add(dialog, "rename:input", Role::TextInput, "Tab name");
        b.set_bounds_xywh(input, x, y, w, h);
        b.set_value(input, rename.text.clone());
        b.on_set_value(input, TextTarget::RenameTab);
    }

    fn build_ntfy_a11y(&mut self, b: &mut TreeBuilder) {
        let Some((server_edit, text)) = self.ntfy_prompt.as_ref() else {
            return;
        };
        let scale = self.scale;
        let w = (460.0 * scale).min(self.width as f32 - 20.0 * scale);
        let h = 36.0 * scale;
        let x = ((self.width as f32 - w) / 2.0).floor();
        let y = ui::TOP_BAR * scale + 10.0 * scale;
        let label = if *server_edit {
            "ntfy server"
        } else {
            "ntfy topic"
        };
        let dialog = b.add(ROOT_ID, "ntfy", Role::Dialog, label);
        b.set_bounds_xywh(dialog, x, y, w, h);
        b.set_modal(dialog);
        let input = b.add(dialog, "ntfy:input", Role::TextInput, label);
        b.set_bounds_xywh(input, x, y, w, h);
        b.set_value(input, text.clone());
        if !*server_edit {
            b.set_description(input, format!("Server {}", self.notifications.ntfy.server));
        }
        b.on_set_value(input, TextTarget::NtfyPrompt);
    }

    fn build_dirpicker_a11y(&mut self, b: &mut TreeBuilder) {
        let Some(p) = self.dirpicker.as_ref() else {
            return;
        };
        let scale = self.scale;
        let lay = ui::dir_picker_layout(self.width as f32, self.height as f32, scale);
        let dialog = b.add(ROOT_ID, "dirpicker", Role::Dialog, "Open directory");
        b.set_bounds(dialog, lay.panel);
        b.set_modal(dialog);
        let input = b.add(dialog, "dirpicker:input", Role::TextInput, "Folder path");
        b.set_bounds(input, lay.input);
        b.set_value(input, p.input.clone());
        b.set_placeholder(input, "Type a folder path…");
        b.on_set_value(input, TextTarget::DirPickerInput);

        let list = b.add(dialog, "dirpicker:list", Role::List, "Folders");
        let scroll = ui::palette_scroll(p.selected, p.row_count(), lay.visible, p.scroll);
        b.set_bounds(list, lay.list);
        b.set_scroll_y(
            list,
            scroll as f64,
            0.0,
            p.row_count().saturating_sub(lay.visible) as f64,
        );
        for row in 0..lay.visible {
            let index = scroll + row;
            if index >= p.row_count() {
                break;
            }
            let (label, description) = if index == 0 {
                ("Open this folder".to_string(), "Enter".to_string())
            } else if index == 1 {
                ("Parent folder".to_string(), "..".to_string())
            } else if let Some(entry) = p.entries.get(index - 2) {
                (format!("{}/", entry.name), "Folder".to_string())
            } else {
                continue;
            };
            let id = b.add(
                list,
                format!("dirpicker:row:{index}"),
                Role::ListItem,
                label,
            );
            b.set_bounds_xywh(
                id,
                lay.list.x,
                lay.list.y + row as f32 * lay.row_h,
                lay.list.w,
                (lay.row_h - 2.0 * scale).max(0.0),
            );
            b.set_selected(id, index == p.selected);
            b.set_description(id, description);
            b.on_click(id, AppAction::DirPickerActivate(index));
            b.on_focus(id, AppAction::DirPickerSelect(index));
        }
        if let Some(err) = &p.error {
            let id = b.add(dialog, "dirpicker:error", Role::Alert, "Invalid folder");
            b.set_bounds_xywh(
                id,
                lay.panel.x + 16.0 * scale,
                lay.panel.y + lay.panel.h - 28.0 * scale,
                lay.panel.w - 32.0 * scale,
                20.0 * scale,
            );
            b.set_value(id, err.clone());
        }
    }

    fn build_menu_a11y(&mut self, b: &mut TreeBuilder) {
        let Some(menu) = self.menu.as_ref() else {
            return;
        };
        let scale = self.scale;
        let panel = self.menu_panel(menu);
        let menu_id = b.add(ROOT_ID, "menu", Role::Menu, "Context menu");
        b.set_bounds(menu_id, panel);
        b.set_modal(menu_id);
        let row_h = ui::MENU_ITEM_H * scale;
        for (i, item) in menu.items.iter().enumerate() {
            let id = b.add(
                menu_id,
                format!("menu:item:{i}"),
                Role::MenuItem,
                item.label.clone(),
            );
            b.set_bounds_xywh(
                id,
                panel.x + 4.0 * scale,
                panel.y + (ui::MENU_PAD + i as f32 * ui::MENU_ITEM_H) * scale,
                (panel.w - 8.0 * scale).max(0.0),
                row_h,
            );
            b.set_disabled(id, !item.enabled);
            b.set_selected(id, menu.hover == Some(i));
            if !item.shortcut.is_empty() {
                b.set_keyboard_shortcut(id, item.shortcut);
            }
            b.on_click(id, AppAction::MenuActivate(i));
        }
    }

    fn build_form_a11y(&mut self, b: &mut TreeBuilder) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        let scale = self.scale;
        let heights: Vec<f32> = form
            .fields
            .iter()
            .map(|f| match f.kind {
                FormFieldKind::Multiline => {
                    12.0 + f.input.line_count().clamp(3, 8) as f32 * ui::FORM_MULTILINE_LINE_H
                }
                _ => 28.0,
            })
            .collect();
        let lay = ui::form_layout(self.width as f32, self.height as f32, scale, &heights);
        let dialog = b.add(ROOT_ID, "form", Role::Dialog, form.title.clone());
        b.set_bounds(dialog, lay.panel);
        b.set_modal(dialog);
        b.set_description(
            dialog,
            "Tab moves between fields. Ctrl+Enter saves. Escape cancels.",
        );
        for (i, field) in form.fields.iter().enumerate() {
            let Some(rect) = lay.fields.get(i) else { break };
            if field.kind == FormFieldKind::Toggle {
                let id = b.add(
                    dialog,
                    format!("form:field:{i}"),
                    Role::CheckBox,
                    field.label.clone(),
                );
                b.set_bounds(id, *rect);
                b.set_toggled(id, field.toggle);
                b.on_click(id, AppAction::FormSelect(i));
                b.on_focus(id, AppAction::FormSelect(i));
            } else {
                let id = b.add(
                    dialog,
                    format!("form:field:{i}"),
                    Role::TextInput,
                    field.label.clone(),
                );
                b.set_bounds(id, *rect);
                b.set_value(id, field.input.text().to_string());
                b.on_set_value(id, TextTarget::FormField(i));
                b.on_click(id, AppAction::FormSelect(i));
                b.on_focus(id, AppAction::FormSelect(i));
            }
        }
    }
}
