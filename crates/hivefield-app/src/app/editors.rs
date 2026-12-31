//! Settings pages, config editors (snippets / agents / environments / plugins
//! / keybindings) and the richer multi-field form overlay.

use super::*;

fn field_text(form: &FormUi, i: usize) -> String {
    form.fields.get(i).map(|f| f.value()).unwrap_or_default()
}

fn field_raw(form: &FormUi, i: usize) -> String {
    form.fields
        .get(i)
        .map(|f| f.raw().to_string())
        .unwrap_or_default()
}

fn field_toggle(form: &FormUi, i: usize) -> bool {
    form.fields.get(i).map(|f| f.toggle).unwrap_or(false)
}

fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty()
                || a.chars()
                    .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'))
            {
                format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn docker_fields(p: &EnvProfile) -> Vec<FormField> {
    vec![
        FormField::text("Name", &p.name),
        FormField::text("Image", &p.image),
        FormField::text("Extra docker args", &join_args(&p.docker_args)),
        FormField::toggle("Run as root", p.root),
        FormField::toggle("Privileged", p.privileged),
        FormField::toggle("Host network", p.host_network),
        FormField::toggle("X11 forwarding", p.x11),
        FormField::toggle("Mount current dir", p.mount_cwd),
    ]
}

fn ssh_fields(p: &EnvProfile) -> Vec<FormField> {
    vec![
        FormField::text("Name", &p.name),
        FormField::text("Host", &p.host),
        FormField::text("User", &p.user),
        FormField::text("Remote dir", &p.remote_dir),
        FormField::text(
            "Port",
            &if p.port == 0 {
                String::new()
            } else {
                p.port.to_string()
            },
        ),
        FormField::text("Identity file", &p.identity_file),
        FormField::text("Extra ssh args", &join_args(&p.ssh_args)),
        FormField::toggle("X11 forwarding", p.x11),
    ]
}

impl App {
    pub(super) fn shortcut(&self, key: &WKey, mods: ModifiersState) -> Option<Command> {
        keys::shortcut_with(key, mods, &self.keybindings)
    }

    fn save_keybindings_file(&mut self) {
        if let Some(dir) = self.config_dir.clone() {
            if let Err(e) = keybindings::save_keybindings(&dir, &self.keybindings) {
                log::warn!("could not save keybindings: {e}");
                self.toast = Some((format!("Could not save keybindings: {e}"), Instant::now()));
            }
        }
    }

    fn save_snippets_file(&mut self) {
        if let Some(dir) = self.config_dir.clone() {
            if let Err(e) = snippets::save_snippets(&dir, &self.snippets) {
                log::warn!("could not save snippets: {e}");
                self.toast = Some((format!("Could not save snippets: {e}"), Instant::now()));
            }
        }
    }

    fn save_custom_agents_file(&mut self) {
        if let Some(dir) = self.config_dir.clone() {
            if let Err(e) = agents::save_custom_agents(&dir, &self.custom_agents) {
                log::warn!("could not save agents: {e}");
                self.toast = Some((format!("Could not save agents: {e}"), Instant::now()));
            }
        }
        self.agents = agents::merge_custom(agents::builtin_agents(), &self.custom_agents);
    }

    fn refresh_plugins(&mut self) {
        if let Some(dir) = self.config_dir.clone() {
            self.plugin_manifests =
                nplugins::list_plugin_manifests(&dir.join(nplugins::PLUGINS_DIR));
            self.plugin_commands = nplugins::load_plugins(Some(&dir));
        }
    }

    // ---- form overlay ----

    pub(super) fn open_form(&mut self, title: &str, fields: Vec<FormField>, action: FormAction) {
        self.form = Some(FormUi {
            title: title.to_string(),
            fields,
            current: 0,
            action,
            error: None,
        });
        self.needs_redraw = true;
    }

    pub(super) fn open_snippet_form(&mut self, index: Option<usize>) {
        let (title, name, text, action) = match index {
            Some(i) if i < self.snippets.len() => {
                let s = self.snippets[i].clone();
                ("Edit snippet", s.name, s.text, FormAction::EditSnippet(i))
            }
            _ => (
                "Add snippet",
                String::new(),
                String::new(),
                FormAction::AddSnippet,
            ),
        };
        self.open_form(
            title,
            vec![
                FormField::text("Name", &name),
                FormField::multiline("Text", &text),
            ],
            action,
        );
    }

    pub(super) fn open_agent_form(&mut self, id: Option<String>) {
        let is_custom = id
            .as_ref()
            .map(|id| self.custom_agents.iter().any(|c| c.id == *id))
            .unwrap_or(false);
        let mut fields = Vec::new();
        if let Some(agent) = id
            .as_ref()
            .and_then(|id| self.agents.iter().find(|a| a.id == *id))
            .cloned()
        {
            fields.push(FormField::text("Id", &agent.id));
            fields.push(FormField::text("Label", &agent.label));
            fields.push(FormField::text("Command", &agent.program));
            fields.push(FormField::text("Args", &join_args(&agent.args)));
            fields.push(FormField::toggle("Worktree isolation", agent.worktree));
            if is_custom {
                fields.push(FormField::toggle("Remove custom override", false));
            }
        } else {
            fields.push(FormField::text("Id", ""));
            fields.push(FormField::text("Label", ""));
            fields.push(FormField::text("Command", ""));
            fields.push(FormField::text("Args", ""));
            fields.push(FormField::toggle("Worktree isolation", true));
        }
        let title = match &id {
            Some(id) => format!("Edit agent: {id}"),
            None => "Add custom agent".to_string(),
        };
        self.open_form(&title, fields, FormAction::EditAgent(id));
    }

    pub(super) fn open_env_form(&mut self, index: Option<usize>, kind: &str) {
        let kind_lower = kind.trim().to_ascii_lowercase();
        match index.and_then(|i| self.envs.get(i).cloned().map(|p| (i, p))) {
            Some((i, profile)) => {
                let is_docker = profile.kind.eq_ignore_ascii_case("docker");
                let fields = if is_docker {
                    docker_fields(&profile)
                } else {
                    ssh_fields(&profile)
                };
                let title = if is_docker {
                    "Edit Docker environment"
                } else {
                    "Edit SSH environment"
                };
                self.open_form(title, fields, FormAction::EditEnv(i));
            }
            None if kind_lower == "ssh" => {
                let profile = EnvProfile {
                    port: 22,
                    ..EnvProfile::default()
                };
                self.open_form(
                    "Add SSH environment",
                    ssh_fields(&profile),
                    FormAction::AddSshEnv,
                );
            }
            None => {
                let profile = EnvProfile {
                    kind: "docker".into(),
                    image: "ubuntu:24.04".into(),
                    mount_cwd: true,
                    ..EnvProfile::default()
                };
                self.open_form(
                    "Add Docker environment",
                    docker_fields(&profile),
                    FormAction::AddDockerEnv,
                );
            }
        }
    }

    pub(super) fn open_plugin_form(&mut self, dir: Option<String>) {
        let original = dir.clone();
        let (folder, json, title) = match dir.clone().and_then(|dir| self.plugin_manifests.iter().find(|p| p.dir == dir).cloned()) {
            Some(summary) => {
                let json = if summary.json.trim().is_empty() {
                    format!("{{\n  \"id\": \"{}\",\n  \"name\": \"{}\",\n  \"commands\": []\n}}", summary.id, summary.name)
                } else {
                    summary.json
                };
                (summary.dir, json, "Edit plugin manifest")
            }
            None => (
                String::new(),
                "{\n  \"name\": \"My Plugin\",\n  \"version\": \"1.0.0\",\n  \"description\": \"\",\n  \"enabled\": true,\n  \"commands\": []\n}".to_string(),
                "Add plugin",
            ),
        };
        let action = match original {
            Some(dir) => FormAction::EditPlugin(dir),
            None => FormAction::AddPlugin,
        };
        self.open_form(
            title,
            vec![
                FormField::text("Folder", &folder),
                FormField::multiline("plugin.json", &json),
            ],
            action,
        );
    }

    fn form_field_heights(form: &FormUi) -> Vec<f32> {
        form.fields
            .iter()
            .map(|f| match f.kind {
                FormFieldKind::Multiline => {
                    12.0 + f.input.line_count().clamp(3, 8) as f32 * ui::FORM_MULTILINE_LINE_H
                }
                _ => 28.0,
            })
            .collect()
    }

    pub(super) fn form_click(&mut self, x: f32, y: f32) {
        let w = self.width as f32;
        let h = self.height as f32;
        let scale = self.scale;
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let heights = Self::form_field_heights(form);
        let lay = ui::form_layout(w, h, scale, &heights);
        if !lay.panel.contains(x, y) {
            return;
        }
        for (i, rect) in lay.fields.iter().enumerate() {
            if rect.contains(x, y) {
                form.current = i;
                if let Some(field) = form.fields.get_mut(i) {
                    if field.kind == FormFieldKind::Toggle && x >= rect.x + 148.0 * scale {
                        field.toggle = !field.toggle;
                        form.error = None;
                    }
                }
                self.needs_redraw = true;
                return;
            }
        }
    }

    pub(super) fn form_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if self.form.is_none() {
            return false;
        }
        let ctrl = mods.control_key();
        let shift = mods.shift_key();
        let alt = mods.alt_key();
        let super_key = mods.super_key();
        let any_mod = ctrl || alt || super_key;
        let paste_requested = (ctrl || super_key)
            && !alt
            && matches!(key, WKey::Character(s) if s.eq_ignore_ascii_case("v"));
        let pasted = if paste_requested {
            self.clipboard().and_then(|cb| cb.get_text().ok())
        } else {
            None
        };

        let mut submit = false;
        let mut cancel = false;
        let mut navigate = 0i32;

        {
            let Some(form) = self.form.as_mut() else {
                return false;
            };
            let n = form.fields.len();
            if n == 0 {
                if matches!(key, WKey::Named(NamedKey::Escape)) {
                    self.form = None;
                    self.needs_redraw = true;
                }
                return true;
            }
            form.current = form.current.min(n - 1);

            if paste_requested {
                if let Some(text) = pasted {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            field.input.insert(&text);
                            form.error = None;
                        }
                    }
                }
                self.needs_redraw = true;
                return true;
            }

            match key {
                WKey::Named(NamedKey::Escape) if !any_mod => {
                    cancel = true;
                }
                WKey::Named(NamedKey::Tab) => {
                    navigate = if shift { -1 } else { 1 };
                }
                WKey::Named(NamedKey::Enter) if ctrl && !alt && !super_key => {
                    submit = true;
                }
                WKey::Named(NamedKey::Enter) if !any_mod => {
                    let multiline = form
                        .fields
                        .get(form.current)
                        .map(|f| f.kind == FormFieldKind::Multiline)
                        .unwrap_or(false);
                    if multiline {
                        if let Some(field) = form.fields.get_mut(form.current) {
                            field.input.insert("\n");
                            form.error = None;
                        }
                    } else if form.current + 1 < n {
                        form.current += 1;
                    } else {
                        submit = true;
                    }
                }
                WKey::Named(NamedKey::ArrowUp) if !any_mod => {
                    let multiline = form
                        .fields
                        .get(form.current)
                        .map(|f| f.kind == FormFieldKind::Multiline)
                        .unwrap_or(false);
                    let moved = if multiline {
                        form.fields
                            .get_mut(form.current)
                            .map(|f| f.input.move_vertical(-1, shift))
                            .unwrap_or(false)
                    } else {
                        false
                    };
                    if !moved {
                        form.current = if form.current == 0 {
                            n - 1
                        } else {
                            form.current - 1
                        };
                    }
                }
                WKey::Named(NamedKey::ArrowDown) if !any_mod => {
                    let multiline = form
                        .fields
                        .get(form.current)
                        .map(|f| f.kind == FormFieldKind::Multiline)
                        .unwrap_or(false);
                    let moved = if multiline {
                        form.fields
                            .get_mut(form.current)
                            .map(|f| f.input.move_vertical(1, shift))
                            .unwrap_or(false)
                    } else {
                        false
                    };
                    if !moved {
                        form.current = (form.current + 1) % n;
                    }
                }
                WKey::Named(NamedKey::ArrowLeft) => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            if ctrl && !alt && !super_key {
                                field.input.move_word_left(shift);
                            } else if !any_mod {
                                field.input.move_left(shift);
                            }
                        }
                    }
                }
                WKey::Named(NamedKey::ArrowRight) => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            if ctrl && !alt && !super_key {
                                field.input.move_word_right(shift);
                            } else if !any_mod {
                                field.input.move_right(shift);
                            }
                        }
                    }
                }
                WKey::Named(NamedKey::Home) if !any_mod => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            field.input.move_home(shift);
                        }
                    }
                }
                WKey::Named(NamedKey::End) if !any_mod => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            field.input.move_end(shift);
                        }
                    }
                }
                WKey::Named(NamedKey::Backspace) if !alt && !super_key => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            if ctrl {
                                field.input.delete_word_back();
                            } else {
                                field.input.backspace();
                            }
                            form.error = None;
                        }
                    }
                }
                WKey::Named(NamedKey::Delete) if !alt && !super_key => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            if ctrl {
                                field.input.delete_word_forward();
                            } else {
                                field.input.delete();
                            }
                            form.error = None;
                        }
                    }
                }
                WKey::Character(s) if ctrl && !alt && !super_key => {
                    match s.chars().next().map(|c| c.to_ascii_lowercase()) {
                        Some('a') => {
                            if let Some(field) = form.fields.get_mut(form.current) {
                                if field.kind != FormFieldKind::Toggle {
                                    field.input.select_all();
                                }
                            }
                        }
                        Some('u') => {
                            if let Some(field) = form.fields.get_mut(form.current) {
                                if field.kind != FormFieldKind::Toggle {
                                    field.input.delete_to_line_start();
                                    form.error = None;
                                }
                            }
                        }
                        Some('k') => {
                            if let Some(field) = form.fields.get_mut(form.current) {
                                if field.kind != FormFieldKind::Toggle {
                                    field.input.delete_to_line_end();
                                    form.error = None;
                                }
                            }
                        }
                        Some('w') => {
                            if let Some(field) = form.fields.get_mut(form.current) {
                                if field.kind != FormFieldKind::Toggle {
                                    field.input.delete_word_back();
                                    form.error = None;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                WKey::Character(s) if !any_mod => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind != FormFieldKind::Toggle {
                            field.input.insert(s);
                            form.error = None;
                        }
                    }
                }
                WKey::Named(NamedKey::Space) if !any_mod => {
                    if let Some(field) = form.fields.get_mut(form.current) {
                        if field.kind == FormFieldKind::Toggle {
                            field.toggle = !field.toggle;
                            form.error = None;
                        } else {
                            field.input.insert(" ");
                            form.error = None;
                        }
                    }
                }
                _ => {}
            }
        }

        if cancel {
            self.form = None;
        } else if submit {
            self.submit_form();
        } else if navigate != 0 {
            if let Some(form) = self.form.as_mut() {
                let n = form.fields.len().max(1) as i32;
                form.current = ((form.current as i32 + navigate).rem_euclid(n)) as usize;
            }
        }
        self.needs_redraw = true;
        true
    }

    pub(super) fn submit_form(&mut self) {
        let Some(form) = self.form.clone() else {
            return;
        };
        match self.apply_form(&form) {
            Ok(()) => self.form = None,
            Err(msg) => {
                if let Some(f) = self.form.as_mut() {
                    f.error = Some(msg);
                }
            }
        }
        self.needs_redraw = true;
    }

    fn apply_form(&mut self, form: &FormUi) -> Result<(), String> {
        match &form.action {
            FormAction::AddDockerEnv => {
                let profile = EnvProfile {
                    name: field_text(form, 0),
                    kind: "docker".into(),
                    image: field_text(form, 1),
                    docker_args: envs::split_args(&field_raw(form, 2)),
                    root: field_toggle(form, 3),
                    privileged: field_toggle(form, 4),
                    host_network: field_toggle(form, 5),
                    x11: field_toggle(form, 6),
                    mount_cwd: field_toggle(form, 7),
                    ..EnvProfile::default()
                };
                envs::validate(&profile)?;
                if profile.image.is_empty() {
                    return Err("Docker image is required".into());
                }
                let name = profile.name.clone();
                self.envs.push(profile);
                self.save_envs();
                self.toast = Some((format!("Added Docker environment: {name}"), Instant::now()));
            }
            FormAction::AddSshEnv => {
                let port = parse_port(&field_text(form, 4), 22)?;
                let profile = EnvProfile {
                    name: field_text(form, 0),
                    kind: "ssh".into(),
                    host: field_text(form, 1),
                    user: field_text(form, 2),
                    remote_dir: field_text(form, 3),
                    port,
                    identity_file: field_text(form, 5),
                    ssh_args: envs::split_args(&field_raw(form, 6)),
                    x11: field_toggle(form, 7),
                    ..EnvProfile::default()
                };
                envs::validate(&profile)?;
                let name = profile.name.clone();
                self.envs.push(profile);
                self.save_envs();
                self.toast = Some((format!("Added SSH environment: {name}"), Instant::now()));
            }
            FormAction::EditEnv(index) => {
                let Some(existing) = self.envs.get(*index).cloned() else {
                    return Err("Environment no longer exists".into());
                };
                let profile = if existing.kind.eq_ignore_ascii_case("docker") {
                    EnvProfile {
                        name: field_text(form, 0),
                        kind: "docker".into(),
                        image: field_text(form, 1),
                        docker_args: envs::split_args(&field_raw(form, 2)),
                        root: field_toggle(form, 3),
                        privileged: field_toggle(form, 4),
                        host_network: field_toggle(form, 5),
                        x11: field_toggle(form, 6),
                        mount_cwd: field_toggle(form, 7),
                        ..EnvProfile::default()
                    }
                } else {
                    let port = parse_port(&field_text(form, 4), 22)?;
                    EnvProfile {
                        name: field_text(form, 0),
                        kind: "ssh".into(),
                        host: field_text(form, 1),
                        user: field_text(form, 2),
                        remote_dir: field_text(form, 3),
                        port,
                        identity_file: field_text(form, 5),
                        ssh_args: envs::split_args(&field_raw(form, 6)),
                        x11: field_toggle(form, 7),
                        ..EnvProfile::default()
                    }
                };
                envs::validate(&profile)?;
                if profile.kind == "docker" && profile.image.is_empty() {
                    return Err("Docker image is required".into());
                }
                let name = profile.name.clone();
                if let Some(slot) = self.envs.get_mut(*index) {
                    *slot = profile;
                }
                self.save_envs();
                self.toast = Some((format!("Updated environment: {name}"), Instant::now()));
            }
            FormAction::AddSnippet => {
                let name = field_text(form, 0);
                if name.is_empty() {
                    return Err("Snippet needs a name".into());
                }
                self.snippets.push(Snippet {
                    name: name.clone(),
                    text: field_raw(form, 1),
                });
                self.save_snippets_file();
                self.toast = Some((format!("Added snippet: {name}"), Instant::now()));
            }
            FormAction::EditSnippet(index) => {
                let name = field_text(form, 0);
                if name.is_empty() {
                    return Err("Snippet needs a name".into());
                }
                let Some(slot) = self.snippets.get_mut(*index) else {
                    return Err("Snippet no longer exists".into());
                };
                slot.name = name.clone();
                slot.text = field_raw(form, 1);
                self.save_snippets_file();
                self.toast = Some((format!("Updated snippet: {name}"), Instant::now()));
            }
            FormAction::EditAgent(original) => {
                let remove = original
                    .as_ref()
                    .map(|id| self.custom_agents.iter().any(|c| c.id == *id))
                    .unwrap_or(false)
                    && field_toggle(form, 5);
                if remove {
                    let id = original.clone().unwrap_or_default();
                    self.custom_agents.retain(|c| c.id != id);
                    self.save_custom_agents_file();
                    self.toast = Some((format!("Removed custom agent: {id}"), Instant::now()));
                    return Ok(());
                }
                let id = field_text(form, 0);
                let label = field_text(form, 1);
                let command = field_text(form, 2);
                if id.is_empty() {
                    return Err("Agent needs an id".into());
                }
                if command.is_empty() {
                    return Err("Agent needs a command".into());
                }
                let args = envs::split_args(&field_raw(form, 3));
                let worktree = field_toggle(form, 4);
                if let Some(orig) = original {
                    if orig != &id {
                        self.custom_agents.retain(|c| c.id != *orig);
                    }
                }
                let entry = CustomAgent {
                    id: id.clone(),
                    label: (!label.is_empty()).then_some(label),
                    command,
                    args,
                    worktree,
                };
                if let Some(existing) = self.custom_agents.iter_mut().find(|c| c.id == id) {
                    *existing = entry;
                } else {
                    self.custom_agents.push(entry);
                }
                self.save_custom_agents_file();
                self.toast = Some((format!("Saved agent: {id}"), Instant::now()));
            }
            FormAction::AddPlugin => {
                let dir = field_text(form, 0);
                let json = field_raw(form, 1);
                let Some(config_dir) = self.config_dir.clone() else {
                    return Err("No config directory available".into());
                };
                let root = config_dir.join(nplugins::PLUGINS_DIR);
                nplugins::write_plugin_manifest(&root, &dir, &json)?;
                self.refresh_plugins();
                self.toast = Some((format!("Added plugin: {dir}"), Instant::now()));
            }
            FormAction::EditPlugin(original) => {
                let dir = field_text(form, 0);
                let json = field_raw(form, 1);
                let Some(config_dir) = self.config_dir.clone() else {
                    return Err("No config directory available".into());
                };
                let root = config_dir.join(nplugins::PLUGINS_DIR);
                nplugins::write_plugin_manifest(&root, &dir, &json)?;
                if !original.is_empty() && original != &dir {
                    if let Err(e) = nplugins::remove_plugin_manifest(&root, original) {
                        log::warn!("could not remove old plugin folder {original}: {e}");
                    }
                }
                self.refresh_plugins();
                self.toast = Some((format!("Saved plugin: {dir}"), Instant::now()));
            }
            FormAction::GitCommit => {
                let message = field_text(form, 0);
                let stage_all = field_toggle(form, 1);
                let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
                    return Err("Git: no active directory".into());
                };
                let (msg, failed) = match gitinfo::commit(&dir, &message, stage_all) {
                    Ok(line) => (format!("Git: {line}"), false),
                    Err(e) => (
                        format!("Git commit failed: {}", Self::compact_git_text(&e, "error")),
                        true,
                    ),
                };
                self.set_git_message(msg, failed);
                self.git_after_change();
            }
            FormAction::GitDiscardConfirm => {
                if !field_text(form, 0).eq_ignore_ascii_case("yes") {
                    return Err("Git discard cancelled (type yes to confirm)".into());
                }
                let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
                    return Err("Git: no active directory".into());
                };
                let (msg, failed) = match gitinfo::discard_tracked_changes(&dir) {
                    Ok(()) => ("Git: discarded tracked changes".to_string(), false),
                    Err(e) => (
                        format!(
                            "Git discard failed: {}",
                            Self::compact_git_text(&e, "error")
                        ),
                        true,
                    ),
                };
                self.set_git_message(msg, failed);
                self.git_after_change();
            }
            FormAction::GitDiscardPathConfirm { path, untracked } => {
                if !field_text(form, 0).eq_ignore_ascii_case("yes") {
                    return Err("Git discard cancelled (type yes to confirm)".into());
                }
                let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
                    return Err("Git: no active directory".into());
                };
                let paths = vec![path.clone()];
                let result = gitinfo::discard(&dir, &paths, *untracked);
                let (msg, failed) = match result {
                    Ok(()) if *untracked => (format!("Git: deleted untracked {path}"), false),
                    Ok(()) => (format!("Git: discarded changes to {path}"), false),
                    Err(e) => (
                        format!(
                            "Git discard failed: {}",
                            Self::compact_git_text(&e, "error")
                        ),
                        true,
                    ),
                };
                self.set_git_message(msg, failed);
                self.git_after_change();
            }
            FormAction::GitNewBranch => {
                let name = field_text(form, 0);
                if name.is_empty() {
                    return Err("Branch name is empty".into());
                }
                let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
                    return Err("Git: no active directory".into());
                };
                let (msg, failed) = match gitinfo::checkout(&dir, &name, true) {
                    Ok(out) => (
                        format!(
                            "Git: {}",
                            Self::compact_git_text(&out, &format!("created branch {name}"))
                        ),
                        false,
                    ),
                    Err(e) => (
                        format!("Git branch failed: {}", Self::compact_git_text(&e, "error")),
                        true,
                    ),
                };
                self.set_git_message(msg, failed);
                self.git_after_change();
            }
            FormAction::GitRollbackConfirm {
                commit,
                subject,
                mode,
            } => {
                if !field_text(form, 0).eq_ignore_ascii_case("yes") {
                    return Err("Git rollback cancelled (type yes to confirm)".into());
                }
                let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
                    return Err("Git: no active directory".into());
                };
                let short: String = commit.chars().take(7).collect();
                let (msg, failed) = match gitinfo::rollback(&dir, commit, *mode) {
                    Ok(out) => (
                        format!(
                            "Git: reset {} to {short} — {}",
                            mode.flag(),
                            Self::compact_git_text(&out, subject)
                        ),
                        false,
                    ),
                    Err(e) => (
                        format!(
                            "Git rollback failed: {}",
                            Self::compact_git_text(&e, "error")
                        ),
                        true,
                    ),
                };
                self.git_selected_commit = None;
                self.set_git_message(msg, failed);
                self.git_after_change();
            }
            FormAction::GitCheckoutCommitConfirm { commit, subject } => {
                if !field_text(form, 0).eq_ignore_ascii_case("yes") {
                    return Err("Git checkout cancelled (type yes to confirm)".into());
                }
                let Some(dir) = self.active_pane_id().and_then(|p| self.pane_cwd(p)) else {
                    return Err("Git: no active directory".into());
                };
                let short: String = commit.chars().take(7).collect();
                let (msg, failed) = match gitinfo::checkout(&dir, commit, false) {
                    Ok(out) => (
                        format!(
                            "Git: checked out {short} — {}",
                            Self::compact_git_text(&out, subject)
                        ),
                        false,
                    ),
                    Err(e) => (
                        format!(
                            "Git checkout failed: {}",
                            Self::compact_git_text(&e, "error")
                        ),
                        true,
                    ),
                };
                self.git_selected_commit = None;
                self.set_git_message(msg, failed);
                self.git_after_change();
            }
            FormAction::WorktreeCommit(pane) => {
                let message = field_text(form, 0);
                if message.is_empty() {
                    return Err("Commit message is empty".into());
                }
                self.worktree_commit(*pane, &message);
            }
            FormAction::WorktreeLand(pane) => {
                let message = field_text(form, 0);
                let message = (!message.is_empty()).then_some(message.as_str());
                self.worktree_land(*pane, message);
            }
            FormAction::WorktreeRemoveConfirm(pane) => {
                if !field_text(form, 0).eq_ignore_ascii_case("yes") {
                    return Err("Worktree removal cancelled (type yes to confirm)".into());
                }
                self.worktree_remove(*pane);
            }
            FormAction::SaveTranscript => {
                let raw = field_text(form, 0);
                let Some(id) = self.active_pane_id() else {
                    return Err("No active pane to export".into());
                };
                let text = self
                    .panes
                    .get(&id)
                    .map(|p| p.term.transcript())
                    .unwrap_or_default();
                if text.is_empty() {
                    return Err("Nothing to export in this pane".into());
                }
                let cwd = self
                    .pane_cwd(id)
                    .or_else(|| self.panes.get(&id).and_then(|p| p.cwd.clone()))
                    .unwrap_or_else(|| self.launch_dir.clone());
                let home = dirs::home_dir();
                let outcome = transcript::resolve_export_path(&raw, &cwd, home.as_deref())
                    .and_then(|path| transcript::write_new(&path, &text).map(|()| path));
                match outcome {
                    Ok(path) => {
                        let shown = files::display_path(&path, home.as_deref());
                        self.toast = Some((format!("Saved transcript to {shown}"), Instant::now()));
                    }
                    Err(e) => {
                        return Err(format!("Could not save transcript: {e}"));
                    }
                }
            }
            FormAction::EditWorktreeBase => {
                let raw = field_text(form, 0);
                let base = worktree::resolve_base_dir(&raw);
                self.worktree_base_dir = base.to_string_lossy().into_owned();
                self.persist_settings();
                self.toast = Some((
                    format!("Worktree base dir: {}", self.worktree_base_dir),
                    Instant::now(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn render_form_overlay(
        &mut self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        scale: f32,
    ) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        let heights = Self::form_field_heights(form);
        let lay = ui::form_layout(self.width as f32, self.height as f32, scale, &heights);
        renderer.fill_rect(
            DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32),
            Rgba::new(0.0, 0.0, 0.0, 0.45),
        );
        let p = lay.panel;
        renderer.fill_rect(DrawRect::new(p.x, p.y, p.w, p.h), theme.chrome_bg);
        renderer.stroke_rect(DrawRect::new(p.x, p.y, p.w, p.h), theme.accent, 1.0 * scale);
        renderer.draw_text(
            p.x + 16.0 * scale,
            p.y + 12.0 * scale,
            &form.title,
            15.0 * scale,
            700,
            theme.chrome_fg,
        );
        for (i, field) in form.fields.iter().enumerate() {
            let Some(rect) = lay.fields.get(i) else { break };
            let active = i == form.current;
            if active {
                renderer.fill_rect(
                    DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                    theme.accent.with_alpha(0.14),
                );
                renderer.stroke_rect(
                    DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                    theme.accent.with_alpha(0.55),
                    1.0 * scale,
                );
            }
            let label_fg = if active {
                theme.accent
            } else {
                theme.chrome_fg.scale_rgb(0.75)
            };
            let label = truncate_ui(
                renderer,
                &format!("{}:", field.label),
                UI_PX * scale,
                600,
                136.0 * scale,
            );
            renderer.draw_text(
                rect.x + 6.0 * scale,
                rect.y + 5.0 * scale,
                &label,
                UI_PX * scale,
                600,
                label_fg,
            );
            let value_x = rect.x + 150.0 * scale;
            let value_w = (rect.x + rect.w - 8.0 * scale - value_x).max(20.0 * scale);
            match field.kind {
                FormFieldKind::Toggle => {
                    let box_size = 17.0 * scale;
                    let by = rect.y + (rect.h - box_size) / 2.0;
                    renderer
                        .fill_rect(DrawRect::new(value_x, by, box_size, box_size), theme.border);
                    if field.toggle {
                        renderer.draw_text(
                            value_x + 3.0 * scale,
                            by - 1.0 * scale,
                            "✓",
                            13.0 * scale,
                            700,
                            theme.accent,
                        );
                    }
                    renderer.draw_text(
                        value_x + 26.0 * scale,
                        rect.y + 5.0 * scale,
                        if field.toggle { "on" } else { "off" },
                        UI_PX * scale,
                        500,
                        if field.toggle {
                            theme.accent
                        } else {
                            theme.chrome_fg.scale_rgb(0.65)
                        },
                    );
                }
                FormFieldKind::Text | FormFieldKind::Multiline => {
                    let multiline = field.kind == FormFieldKind::Multiline;
                    let input = &field.input;
                    if multiline {
                        let mut base = 0usize;
                        let lines = input.lines();
                        let (cursor_line, _) = input.cursor_line_col();
                        let sel = input.selection();
                        let line_h = ui::FORM_MULTILINE_LINE_H * scale;
                        for (li, line) in lines.iter().enumerate() {
                            let ly = rect.y + 4.0 * scale + li as f32 * line_h;
                            if ly + line_h > rect.y + rect.h + 1.0 * scale {
                                break;
                            }
                            let line_start = base;
                            let line_end = base + line.len();
                            base = line_end + 1;
                            let shown = truncate_ui(renderer, line, UI_PX * scale, 500, value_w);
                            if let (Some((s, e)), _) = (sel, ()) {
                                let s_rel = s.saturating_sub(line_start).min(line.len());
                                let e_rel = e.saturating_sub(line_start).min(line.len());
                                if s_rel < e_rel {
                                    let pre = &line[..s_rel];
                                    let mid = &line[s_rel..e_rel];
                                    let px = value_x + renderer.text_width(pre, UI_PX * scale, 500);
                                    let mw = renderer.text_width(mid, UI_PX * scale, 500);
                                    renderer.fill_rect(
                                        DrawRect::new(px, ly, mw.max(1.0), 16.0 * scale),
                                        theme.accent.with_alpha(0.32),
                                    );
                                }
                            }
                            renderer.draw_text(
                                value_x,
                                ly,
                                &shown,
                                UI_PX * scale,
                                500,
                                theme.chrome_fg,
                            );
                            if active && li == cursor_line && sel.is_none() {
                                let cx = value_x
                                    + renderer.text_width(line, UI_PX * scale, 500).min(value_w);
                                renderer.fill_rect(
                                    DrawRect::new(cx + 1.0, ly, 1.5 * scale, 16.0 * scale),
                                    theme.accent,
                                );
                            }
                        }
                        let _ = cursor_line;
                    } else {
                        let text = input.text();
                        let col = input.cursor();
                        let col_chars = text[..col].chars().count();
                        let max_chars =
                            ((value_w / (UI_PX * scale * 0.62)).floor() as usize).max(4);
                        let start_char = col_chars.saturating_sub(max_chars.saturating_sub(1));
                        let shown: String = text.chars().skip(start_char).take(max_chars).collect();
                        if let Some((s, e)) = input.selection() {
                            let s_col = text[..s].chars().count().saturating_sub(start_char);
                            let e_col = text[..e].chars().count().saturating_sub(start_char);
                            if s_col < e_col && s_col < max_chars {
                                let start_byte = shown
                                    .char_indices()
                                    .nth(s_col)
                                    .map(|(i, _)| i)
                                    .unwrap_or(shown.len());
                                let end_byte = shown
                                    .char_indices()
                                    .nth(e_col)
                                    .map(|(i, _)| i)
                                    .unwrap_or(shown.len());
                                let px = value_x
                                    + renderer.text_width(&shown[..start_byte], UI_PX * scale, 500);
                                let mw = renderer.text_width(
                                    &shown[start_byte..end_byte],
                                    UI_PX * scale,
                                    500,
                                );
                                renderer.fill_rect(
                                    DrawRect::new(
                                        px,
                                        rect.y + 4.0 * scale,
                                        mw.max(1.0),
                                        17.0 * scale,
                                    ),
                                    theme.accent.with_alpha(0.32),
                                );
                            }
                        }
                        let shown = truncate_ui(renderer, &shown, UI_PX * scale, 500, value_w);
                        let fg = if text.is_empty() && !active {
                            theme.chrome_fg.scale_rgb(0.4)
                        } else {
                            theme.chrome_fg
                        };
                        renderer.draw_text(
                            value_x,
                            rect.y + 5.0 * scale,
                            &shown,
                            UI_PX * scale,
                            500,
                            fg,
                        );
                        if active && input.selection().is_none() {
                            let shown_cursor = col_chars.saturating_sub(start_char);
                            let visible: String =
                                text.chars().skip(start_char).take(shown_cursor).collect();
                            let cx = value_x + renderer.text_width(&visible, UI_PX * scale, 500);
                            renderer.fill_rect(
                                DrawRect::new(
                                    cx.min(value_x + value_w) + 1.0,
                                    rect.y + 4.0 * scale,
                                    1.5 * scale,
                                    17.0 * scale,
                                ),
                                theme.accent,
                            );
                        }
                    }
                }
            }
        }
        if let Some(error) = &form.error {
            let msg = truncate_ui(renderer, error, 11.5 * scale, 500, p.w - 32.0 * scale);
            renderer.draw_text(
                p.x + 16.0 * scale,
                lay.footer_y,
                &msg,
                11.5 * scale,
                500,
                Rgba::from_hex("#f38ba8"),
            );
        } else {
            let hint = if form
                .fields
                .iter()
                .any(|f| f.kind == FormFieldKind::Multiline)
            {
                "Tab/Shift+Tab fields · Arrows/Home/End edit · Ctrl+V paste · Enter newline · Ctrl+Enter save · Esc cancel"
            } else {
                "Tab/Shift+Tab fields · Arrows/Home/End edit · Ctrl+V paste · Enter next/save · Esc cancel"
            };
            let hint = truncate_ui(renderer, hint, 11.0 * scale, 400, p.w - 32.0 * scale);
            renderer.draw_text(
                p.x + 16.0 * scale,
                lay.footer_y,
                &hint,
                11.0 * scale,
                400,
                theme.chrome_fg.scale_rgb(0.55),
            );
        }
    }

    // ---- settings pages ----

    pub(super) fn switch_settings_page(&mut self, page: SettingsPage) {
        if self.settings_page != page {
            self.settings_page = page;
            self.settings_scroll = 0;
            self.key_capture = None;
            self.needs_redraw = true;
        }
    }

    fn settings_tab_click(&mut self, tabs: &[Box2; 7], x: f32, y: f32) -> bool {
        for (i, tab) in tabs.iter().enumerate() {
            if tab.contains(x, y) {
                let page = match i {
                    0 => SettingsPage::General,
                    1 => SettingsPage::Agents,
                    2 => SettingsPage::Snippets,
                    3 => SettingsPage::Envs,
                    4 => SettingsPage::Plugins,
                    5 => SettingsPage::Keybindings,
                    _ => SettingsPage::Updates,
                };
                self.switch_settings_page(page);
                return true;
            }
        }
        false
    }

    pub(super) fn settings_click(&mut self, x: f32, y: f32) {
        let w = self.width as f32;
        let h = self.height as f32;
        let scale = self.scale;
        match self.settings_page {
            SettingsPage::General => {
                let lay = ui::settings_layout(w, h, Theme::all().len(), scale);
                if lay.close.contains(x, y) || !lay.panel.contains(x, y) {
                    self.settings_open = false;
                    self.key_capture = None;
                    self.needs_redraw = true;
                    return;
                }
                if self.settings_tab_click(&ui::settings_tab_boxes_all(lay.panel, scale), x, y) {
                    return;
                }
                if let Some(idx) = lay.theme_rows.iter().position(|r| r.contains(x, y)) {
                    self.apply_theme_index(idx);
                    return;
                }
                if lay.font_minus.contains(x, y) {
                    self.change_font_size(-1.0);
                } else if lay.font_plus.contains(x, y) {
                    self.change_font_size(1.0);
                } else if lay.font_family_minus.contains(x, y) {
                    self.cycle_font_family(-1);
                } else if lay.font_family_plus.contains(x, y) {
                    self.cycle_font_family(1);
                } else if lay.line_minus.contains(x, y) {
                    self.change_line_height(-0.1);
                } else if lay.line_plus.contains(x, y) {
                    self.change_line_height(0.1);
                } else if lay.bold_prev.contains(x, y) {
                    self.change_bold_weight(-1);
                } else if lay.bold_next.contains(x, y) {
                    self.change_bold_weight(1);
                } else if lay.copy_on_select.contains(x, y) {
                    let next = !self.copy_on_select;
                    self.set_copy_on_select(next);
                } else if lay.cursor_blink.contains(x, y) {
                    let next = !self.cursor_blink;
                    self.set_cursor_blink(next);
                } else if lay.opacity_minus.contains(x, y) {
                    self.change_opacity(-0.05);
                } else if lay.opacity_plus.contains(x, y) {
                    self.change_opacity(0.05);
                } else if lay.ligatures.contains(x, y) {
                    let next = !self.ligatures;
                    self.set_ligatures(next);
                } else if lay.desktop_notifications.contains(x, y) {
                    let next = !self.notifications.desktop;
                    self.set_desktop_notifications(next);
                } else if lay.auto_balance_panes.contains(x, y) {
                    let next = !self.auto_balance_panes;
                    self.set_auto_balance_panes(next);
                } else if lay.default_agent_prev.contains(x, y) {
                    self.cycle_default_agent(-1);
                } else if lay.default_agent_next.contains(x, y) {
                    self.cycle_default_agent(1);
                } else if lay.worktree_base.contains(x, y) {
                    let current = self.worktree_base_dir.clone();
                    self.open_form(
                        "Worktree base dir",
                        vec![FormField::text("Base dir", &current)],
                        FormAction::EditWorktreeBase,
                    );
                }
            }
            SettingsPage::Agents => {
                let lay = ui::agents_settings_layout(w, h, self.agents.len(), scale);
                if lay.close.contains(x, y) || !lay.panel.contains(x, y) {
                    self.settings_open = false;
                    self.key_capture = None;
                    self.needs_redraw = true;
                    return;
                }
                if self.settings_tab_click(&lay.tabs, x, y) {
                    return;
                }
                if lay.default_agent_prev.contains(x, y) {
                    self.cycle_default_agent(-1);
                } else if lay.default_agent_next.contains(x, y) {
                    self.cycle_default_agent(1);
                } else if lay.add_agent.contains(x, y) {
                    self.open_agent_form(None);
                } else if let Some(idx) = lay.agent_rows.iter().position(|r| r.contains(x, y)) {
                    if let Some(agent) = self.agents.get(idx).cloned() {
                        let checkbox = lay.agent_rows[idx].x + 20.0 * scale;
                        if x <= checkbox {
                            self.toggle_visible_agent(&agent.id);
                        } else {
                            self.open_agent_form(Some(agent.id));
                        }
                    }
                }
            }
            SettingsPage::Snippets => {
                let lay = ui::list_settings_layout(w, h, scale, self.snippets.len());
                if lay.close.contains(x, y) || !lay.panel.contains(x, y) {
                    self.settings_open = false;
                    self.key_capture = None;
                    self.needs_redraw = true;
                    return;
                }
                if self.settings_tab_click(&lay.tabs, x, y) {
                    return;
                }
                if lay.add.contains(x, y) {
                    self.open_snippet_form(None);
                    return;
                }
                let scroll = self
                    .settings_scroll
                    .min(self.snippets.len().saturating_sub(lay.visible));
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) = (scroll + i < self.snippets.len()).then_some(scroll + i) else {
                        break;
                    };
                    if row.delete.contains(x, y) {
                        let removed = self.snippets.remove(idx);
                        self.save_snippets_file();
                        self.toast =
                            Some((format!("Removed snippet: {}", removed.name), Instant::now()));
                        self.settings_scroll = self
                            .settings_scroll
                            .min(self.snippets.len().saturating_sub(lay.visible));
                        return;
                    }
                    if row.edit.contains(x, y) || row.row.contains(x, y) {
                        self.open_snippet_form(Some(idx));
                        return;
                    }
                }
            }
            SettingsPage::Envs => {
                let lay = ui::list_settings_layout(w, h, scale, self.envs.len());
                if lay.close.contains(x, y) || !lay.panel.contains(x, y) {
                    self.settings_open = false;
                    self.key_capture = None;
                    self.needs_redraw = true;
                    return;
                }
                if self.settings_tab_click(&lay.tabs, x, y) {
                    return;
                }
                if lay.add.contains(x, y) {
                    self.open_env_form(None, "docker");
                    return;
                }
                if lay.add2.contains(x, y) {
                    self.open_env_form(None, "ssh");
                    return;
                }
                let scroll = self
                    .settings_scroll
                    .min(self.envs.len().saturating_sub(lay.visible));
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) = (scroll + i < self.envs.len()).then_some(scroll + i) else {
                        break;
                    };
                    if row.delete.contains(x, y) {
                        self.remove_env(idx);
                        self.settings_scroll = self
                            .settings_scroll
                            .min(self.envs.len().saturating_sub(lay.visible));
                        return;
                    }
                    if row.edit.contains(x, y) || row.row.contains(x, y) {
                        let kind = self
                            .envs
                            .get(idx)
                            .map(|p| p.kind.clone())
                            .unwrap_or_default();
                        self.open_env_form(Some(idx), &kind);
                        return;
                    }
                }
            }
            SettingsPage::Plugins => {
                let lay = ui::list_settings_layout(w, h, scale, self.plugin_manifests.len());
                if lay.close.contains(x, y) || !lay.panel.contains(x, y) {
                    self.settings_open = false;
                    self.key_capture = None;
                    self.needs_redraw = true;
                    return;
                }
                if self.settings_tab_click(&lay.tabs, x, y) {
                    return;
                }
                if lay.add.contains(x, y) {
                    self.open_plugin_form(None);
                    return;
                }
                let scroll = self
                    .settings_scroll
                    .min(self.plugin_manifests.len().saturating_sub(lay.visible));
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) =
                        (scroll + i < self.plugin_manifests.len()).then_some(scroll + i)
                    else {
                        break;
                    };
                    let dir = self.plugin_manifests[idx].dir.clone();
                    if row.delete.contains(x, y) {
                        let result = self
                            .config_dir
                            .clone()
                            .ok_or_else(|| "No config directory available".to_string())
                            .and_then(|c| {
                                nplugins::remove_plugin_manifest(
                                    &c.join(nplugins::PLUGINS_DIR),
                                    &dir,
                                )
                            });
                        match result {
                            Ok(()) => {
                                self.refresh_plugins();
                                self.settings_scroll = self
                                    .settings_scroll
                                    .min(self.plugin_manifests.len().saturating_sub(lay.visible));
                                self.toast =
                                    Some((format!("Removed plugin: {dir}"), Instant::now()));
                            }
                            Err(e) => {
                                self.toast =
                                    Some((format!("Could not remove plugin: {e}"), Instant::now()))
                            }
                        }
                        return;
                    }
                    if row.edit.contains(x, y) || row.row.contains(x, y) {
                        self.open_plugin_form(Some(dir));
                        return;
                    }
                }
            }
            SettingsPage::Keybindings => {
                let lay = ui::keybindings_settings_layout(w, h, scale, Command::ALL.len());
                if lay.close.contains(x, y) || !lay.panel.contains(x, y) {
                    self.settings_open = false;
                    self.key_capture = None;
                    self.needs_redraw = true;
                    return;
                }
                if self.settings_tab_click(&lay.tabs, x, y) {
                    return;
                }
                if lay.reset_all.contains(x, y) {
                    self.keybindings.reset_all();
                    self.save_keybindings_file();
                    self.key_capture = None;
                    self.toast = Some((
                        "Reset all keybindings to defaults".to_string(),
                        Instant::now(),
                    ));
                    return;
                }
                let scroll = self
                    .settings_scroll
                    .min(Command::ALL.len().saturating_sub(lay.visible));
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) = (scroll + i < Command::ALL.len()).then_some(scroll + i) else {
                        break;
                    };
                    if row.contains(x, y) {
                        self.key_capture = Some(Command::ALL[idx]);
                        self.needs_redraw = true;
                        return;
                    }
                }
            }
            SettingsPage::Updates => {
                let lay = ui::updates_settings_layout(w, h, scale);
                if lay.close.contains(x, y) || !lay.panel.contains(x, y) {
                    self.settings_open = false;
                    self.key_capture = None;
                    self.needs_redraw = true;
                    return;
                }
                if self.settings_tab_click(&lay.tabs, x, y) {
                    return;
                }
                if lay.check.contains(x, y) {
                    self.start_update_check(true);
                    return;
                }
                if lay.install.contains(x, y) {
                    if let Some(action) = self.update_state.install_action() {
                        self.start_update_install_action(action);
                    }
                    return;
                }
            }
        }
        self.needs_redraw = true;
    }

    pub(super) fn handle_settings_wheel(&mut self, lines: f32) -> bool {
        let w = self.width as f32;
        let h = self.height as f32;
        let scale = self.scale;
        let step = if lines > 0.0 { -1 } else { 1 };
        let (total, visible, panel) = match self.settings_page {
            SettingsPage::Snippets => {
                let lay = ui::list_settings_layout(w, h, scale, self.snippets.len());
                (self.snippets.len(), lay.visible, lay.panel)
            }
            SettingsPage::Envs => {
                let lay = ui::list_settings_layout(w, h, scale, self.envs.len());
                (self.envs.len(), lay.visible, lay.panel)
            }
            SettingsPage::Plugins => {
                let lay = ui::list_settings_layout(w, h, scale, self.plugin_manifests.len());
                (self.plugin_manifests.len(), lay.visible, lay.panel)
            }
            SettingsPage::Keybindings => {
                let lay = ui::keybindings_settings_layout(w, h, scale, Command::ALL.len());
                (Command::ALL.len(), lay.visible, lay.panel)
            }
            _ => return false,
        };
        if !panel.contains(self.pointer.0, self.pointer.1) {
            return false;
        }
        let max = total.saturating_sub(visible);
        self.settings_scroll = (self.settings_scroll.min(max) as isize + step as isize)
            .clamp(0, max as isize) as usize;
        self.needs_redraw = true;
        true
    }

    pub(super) fn settings_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        if self.settings_page != SettingsPage::Keybindings {
            return false;
        }
        let any_mod = mods.control_key() || mods.alt_key() || mods.super_key();
        if any_mod {
            return false;
        }
        let max = Command::ALL
            .len()
            .saturating_sub(ui::KEYBINDING_SETTINGS_MAX_ROWS);
        let page = ui::KEYBINDING_SETTINGS_MAX_ROWS.saturating_sub(1);
        let next = match key {
            WKey::Named(NamedKey::ArrowUp) => self.settings_scroll.saturating_sub(1),
            WKey::Named(NamedKey::ArrowDown) => (self.settings_scroll + 1).min(max),
            WKey::Named(NamedKey::PageUp) => self.settings_scroll.saturating_sub(page),
            WKey::Named(NamedKey::PageDown) => (self.settings_scroll + page).min(max),
            WKey::Named(NamedKey::Home) => 0,
            WKey::Named(NamedKey::End) => max,
            _ => return false,
        };
        self.settings_scroll = next.min(max);
        self.needs_redraw = true;
        true
    }

    pub(super) fn key_capture_key(&mut self, key: &WKey, mods: ModifiersState) -> bool {
        let Some(cmd) = self.key_capture else {
            return false;
        };
        let plain = !mods.control_key() && !mods.alt_key() && !mods.super_key();
        if plain && matches!(key, WKey::Named(NamedKey::Escape)) {
            self.key_capture = None;
            self.needs_redraw = true;
            return true;
        }
        if plain
            && matches!(
                key,
                WKey::Named(NamedKey::Backspace) | WKey::Named(NamedKey::Delete)
            )
        {
            self.keybindings.set(cmd, None);
            self.save_keybindings_file();
            self.key_capture = None;
            self.toast = Some((format!("Unbound: {}", cmd.label()), Instant::now()));
            self.needs_redraw = true;
            return true;
        }
        if let Some(chord) = KeyChord::from_winit(key, mods) {
            if chord.is_safe_binding() {
                let conflict = self.keybindings.conflict(cmd, chord);
                self.keybindings.set(cmd, Some(chord));
                self.save_keybindings_file();
                let mut msg = format!("Bound {} to {chord}", cmd.label());
                if let Some(other) = conflict {
                    msg.push_str(&format!(" (replaces {})", other.label()));
                }
                self.toast = Some((msg, Instant::now()));
                self.key_capture = None;
            } else {
                self.toast = Some((
                    "Use Ctrl/Alt/Super or a function key for shortcuts".to_string(),
                    Instant::now(),
                ));
            }
        }
        self.needs_redraw = true;
        true
    }

    // ---- settings rendering ----

    fn render_settings_tabs(
        &self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        tabs: &[Box2; 7],
        active_index: usize,
        scale: f32,
    ) {
        for (i, (rect, label)) in tabs.iter().zip(ui::SETTINGS_TABS.iter()).enumerate() {
            let active = i == active_index;
            if active {
                renderer.fill_rect(
                    DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                    theme.accent.with_alpha(0.24),
                );
                renderer.stroke_rect(
                    DrawRect::new(rect.x, rect.y, rect.w, rect.h),
                    theme.accent,
                    1.0 * scale,
                );
            } else {
                renderer.fill_rect(DrawRect::new(rect.x, rect.y, rect.w, rect.h), theme.border);
            }
            let font = 10.5 * scale;
            let tw = renderer.text_width(label, font, 600);
            renderer.draw_text(
                rect.x + ((rect.w - tw) / 2.0).max(2.0),
                rect.y + 5.0 * scale,
                label,
                font,
                600,
                if active {
                    theme.accent
                } else {
                    theme.chrome_fg.scale_rgb(0.75)
                },
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_frame(
        &self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        panel: Box2,
        close: Box2,
        tabs: &[Box2; 7],
        active_index: usize,
        scale: f32,
    ) {
        renderer.fill_rect(
            DrawRect::new(0.0, 0.0, self.width as f32, self.height as f32),
            Rgba::new(0.0, 0.0, 0.0, 0.45),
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
            "Settings",
            16.0 * scale,
            700,
            theme.chrome_fg,
        );
        self.render_settings_tabs(renderer, theme, tabs, active_index, scale);
        renderer.draw_text(
            close.x + 5.0 * scale,
            close.y + 2.0 * scale,
            "×",
            16.0 * scale,
            500,
            theme.chrome_fg.scale_rgb(0.75),
        );
    }

    fn render_small_button(
        &self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        rect: Box2,
        label: &str,
        scale: f32,
    ) {
        self.render_small_button_enabled(renderer, theme, rect, label, scale, true);
    }

    fn render_small_button_enabled(
        &self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        rect: Box2,
        label: &str,
        scale: f32,
        enabled: bool,
    ) {
        let bg = if enabled {
            theme.border
        } else {
            theme.border.with_alpha(0.45)
        };
        renderer.fill_rect(DrawRect::new(rect.x, rect.y, rect.w, rect.h), bg);
        let font = 11.0 * scale;
        let tw = renderer.text_width(label, font, 500);
        let fg = if enabled {
            theme.chrome_fg
        } else {
            theme.chrome_fg.scale_rgb(0.4)
        };
        renderer.draw_text(
            rect.x + ((rect.w - tw) / 2.0).max(2.0),
            rect.y + 4.0 * scale,
            label,
            font,
            500,
            fg,
        );
    }

    fn render_list_scrollbar(
        &self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        list: Box2,
        total: usize,
        visible: usize,
        scale: f32,
    ) {
        if total <= visible || list.h <= 0.0 {
            return;
        }
        let track_w = 6.0 * scale;
        let track_x = list.x + list.w - track_w;
        renderer.fill_rect(
            DrawRect::new(track_x, list.y, track_w, list.h),
            theme.chrome_bg.with_alpha(0.8),
        );
        let thumb_h = (list.h * visible as f32 / total as f32)
            .max(16.0 * scale)
            .min(list.h);
        let max_scroll = total - visible;
        let frac = if max_scroll > 0 {
            self.settings_scroll.min(max_scroll) as f32 / max_scroll as f32
        } else {
            0.0
        };
        let thumb_y = list.y + (list.h - thumb_h) * frac.clamp(0.0, 1.0);
        renderer.fill_rect(
            DrawRect::new(track_x + 1.0 * scale, thumb_y, 4.0 * scale, thumb_h),
            theme.accent.with_alpha(0.7),
        );
    }

    pub(super) fn render_settings_overlay(
        &mut self,
        renderer: &mut Renderer<VkBackend>,
        theme: &Theme,
        scale: f32,
    ) {
        let w = self.width as f32;
        let h = self.height as f32;
        match self.settings_page {
            SettingsPage::General => {
                let themes = Theme::all();
                let lay = ui::settings_layout(w, h, themes.len(), scale);
                self.render_settings_frame(
                    renderer,
                    theme,
                    lay.panel,
                    lay.close,
                    &ui::settings_tab_boxes_all(lay.panel, scale),
                    0,
                    scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 38.0 * scale,
                    "Theme",
                    UI_PX * scale,
                    700,
                    theme.chrome_fg.scale_rgb(0.7),
                );
                for (i, row) in lay.theme_rows.iter().enumerate() {
                    let current = i == self.theme_index;
                    if current {
                        renderer.fill_rect(
                            DrawRect::new(row.x, row.y, row.w, row.h),
                            theme.accent.with_alpha(0.22),
                        );
                    }
                    let label =
                        format!("{}{}", if current { "✓  " } else { "    " }, themes[i].name);
                    renderer.draw_text(
                        row.x + 8.0 * scale,
                        row.y + 4.0 * scale,
                        &label,
                        UI_PX * scale,
                        if current { 700 } else { 500 },
                        theme.chrome_fg,
                    );
                }
                let font_label = format!("Font size: {:.0} px", self.font_size);
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.font_minus.y + 3.0 * scale,
                    &font_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                for (rect, glyph) in [
                    (&lay.font_minus, "−"),
                    (&lay.font_plus, "+"),
                    (&lay.font_family_minus, "‹"),
                    (&lay.font_family_plus, "›"),
                    (&lay.line_minus, "−"),
                    (&lay.line_plus, "+"),
                    (&lay.bold_prev, "‹"),
                    (&lay.bold_next, "›"),
                    (&lay.opacity_minus, "−"),
                    (&lay.opacity_plus, "+"),
                    (&lay.default_agent_prev, "‹"),
                    (&lay.default_agent_next, "›"),
                ] {
                    renderer.fill_rect(DrawRect::new(rect.x, rect.y, rect.w, rect.h), theme.border);
                    let gw = renderer.text_width(glyph, 15.0 * scale, 700);
                    renderer.draw_text(
                        rect.x + (rect.w - gw) / 2.0,
                        rect.y + 1.0 * scale,
                        glyph,
                        15.0 * scale,
                        700,
                        theme.chrome_fg,
                    );
                }
                let family_label = format!("Font: {}", self.font_family_label());
                let family_label = truncate_ui(
                    renderer,
                    &family_label,
                    UI_PX * scale,
                    500,
                    lay.panel.w - 150.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.font_family_minus.y + 3.0 * scale,
                    &family_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                let line_label = format!("Line height: {:.2}", self.line_height);
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.line_minus.y + 3.0 * scale,
                    &line_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                let bold_label = format!("Bold weight: {}", self.bold_weight);
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.bold_prev.y + 3.0 * scale,
                    &bold_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                for (rect, label, checked) in [
                    (&lay.copy_on_select, "Copy on select", self.copy_on_select),
                    (&lay.cursor_blink, "Cursor blink", self.cursor_blink),
                    (&lay.ligatures, "Font ligatures", self.ligatures),
                    (
                        &lay.desktop_notifications,
                        "Desktop notifications",
                        self.notifications.desktop,
                    ),
                    (
                        &lay.auto_balance_panes,
                        "Auto-balance panes",
                        self.auto_balance_panes,
                    ),
                ] {
                    renderer.draw_text(
                        lay.panel.x + 16.0 * scale,
                        rect.y + 3.0 * scale,
                        label,
                        UI_PX * scale,
                        500,
                        theme.chrome_fg,
                    );
                    renderer.fill_rect(DrawRect::new(rect.x, rect.y, rect.w, rect.h), theme.border);
                    if checked {
                        renderer.draw_text(
                            rect.x + 7.0 * scale,
                            rect.y + 3.0 * scale,
                            "✓",
                            13.0 * scale,
                            700,
                            theme.accent,
                        );
                    }
                }
                let default_agent_label = format!("New tab opens: {}", self.default_agent_label());
                let default_agent_label = truncate_ui(
                    renderer,
                    &default_agent_label,
                    UI_PX * scale,
                    500,
                    lay.panel.w - 150.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.default_agent_prev.y + 3.0 * scale,
                    &default_agent_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                let worktree_label = format!("Worktree base dir: {}", self.worktree_base_dir);
                let worktree_label = truncate_ui(
                    renderer,
                    &worktree_label,
                    UI_PX * scale,
                    500,
                    lay.panel.w - 100.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.worktree_base.y + 3.0 * scale,
                    &worktree_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                let edit_label = "Edit…";
                let ew = renderer.text_width(edit_label, 12.0 * scale, 500);
                renderer.draw_text(
                    lay.panel.x + lay.panel.w - ew - 16.0 * scale,
                    lay.worktree_base.y + 4.0 * scale,
                    edit_label,
                    12.0 * scale,
                    500,
                    theme.accent,
                );
                let opacity_label = format!("Background opacity: {:.0}%", self.opacity * 100.0);
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.opacity_minus.y + 3.0 * scale,
                    &opacity_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                let hint = if self.options.transparent {
                    format!("Zoom {:.0}% (Ctrl+Shift+= / - / 0)  ·  Ctrl+Shift+K next theme  ·  transparent window  ·  Esc close", self.zoom * 100.0)
                } else {
                    format!("Zoom {:.0}% (Ctrl+Shift+= / - / 0)  ·  Ctrl+Shift+K next theme  ·  --transparent for desktop alpha  ·  Esc close", self.zoom * 100.0)
                };
                let hint = truncate_ui(
                    renderer,
                    &hint,
                    11.5 * scale,
                    400,
                    lay.panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.worktree_base.y + 34.0 * scale,
                    &hint,
                    11.5 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.6),
                );
            }
            SettingsPage::Agents => {
                let lay = ui::agents_settings_layout(w, h, self.agents.len(), scale);
                self.render_settings_frame(
                    renderer, theme, lay.panel, lay.close, &lay.tabs, 1, scale,
                );
                let default_label = format!("Default agent: {}", self.default_agent_label());
                let default_label = truncate_ui(
                    renderer,
                    &default_label,
                    UI_PX * scale,
                    500,
                    lay.panel.w - 150.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.default_agent_prev.y + 3.0 * scale,
                    &default_label,
                    UI_PX * scale,
                    500,
                    theme.chrome_fg,
                );
                for (rect, glyph) in [
                    (&lay.default_agent_prev, "‹"),
                    (&lay.default_agent_next, "›"),
                ] {
                    renderer.fill_rect(DrawRect::new(rect.x, rect.y, rect.w, rect.h), theme.border);
                    let gw = renderer.text_width(glyph, 15.0 * scale, 700);
                    renderer.draw_text(
                        rect.x + (rect.w - gw) / 2.0,
                        rect.y + 1.0 * scale,
                        glyph,
                        15.0 * scale,
                        700,
                        theme.chrome_fg,
                    );
                }
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 72.0 * scale,
                    "Shown in sidebar — click the box to toggle, click a name to edit",
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.65),
                );
                let default_id = self.default_agent.as_deref();
                for (i, agent) in self.agents.iter().enumerate() {
                    let Some(row) = lay.agent_rows.get(i) else {
                        break;
                    };
                    let is_default = default_id == Some(agent.id.as_str());
                    let visible = self.agent_is_visible(&agent.id) || is_default;
                    renderer.stroke_rect(
                        DrawRect::new(row.x, row.y, 16.0 * scale, 16.0 * scale),
                        theme.border,
                        1.0 * scale,
                    );
                    if visible {
                        renderer.draw_text(
                            row.x + 2.0 * scale,
                            row.y - 1.0 * scale,
                            "✓",
                            13.0 * scale,
                            700,
                            theme.accent,
                        );
                    }
                    let prefix = if is_default { "★ " } else { "" };
                    let custom = self.custom_agents.iter().any(|c| c.id == agent.id);
                    let suffix = if custom { " ✎" } else { "" };
                    let label = format!("{prefix}{}{suffix}", agent.label);
                    let label = truncate_ui(
                        renderer,
                        &label,
                        12.5 * scale,
                        if is_default { 700 } else { 500 },
                        (row.w - 24.0 * scale).max(0.0),
                    );
                    let fg = if visible {
                        theme.chrome_fg
                    } else {
                        theme.chrome_fg.scale_rgb(0.45)
                    };
                    renderer.draw_text(
                        row.x + 22.0 * scale,
                        row.y - 1.0 * scale,
                        &label,
                        12.5 * scale,
                        if is_default { 700 } else { 500 },
                        fg,
                    );
                }
                self.render_small_button(renderer, theme, lay.add_agent, "Add agent…", scale);
                let hint = "Custom agents: native-agents.json · click a name to edit or override";
                let hint = truncate_ui(
                    renderer,
                    hint,
                    11.0 * scale,
                    400,
                    lay.panel.w - 180.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + lay.panel.h - 22.0 * scale,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
            SettingsPage::Snippets => {
                let lay = ui::list_settings_layout(w, h, scale, self.snippets.len());
                self.render_settings_frame(
                    renderer, theme, lay.panel, lay.close, &lay.tabs, 2, scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 50.0 * scale,
                    "Prompt snippets (snippets.json)",
                    UI_PX * scale,
                    600,
                    theme.chrome_fg.scale_rgb(0.75),
                );
                self.render_small_button(renderer, theme, lay.add, "+ Add", scale);
                let total = self.snippets.len();
                let visible = lay.visible;
                let scroll = self.settings_scroll.min(total.saturating_sub(visible));
                if total == 0 {
                    renderer.draw_text(
                        lay.list.x + 8.0 * scale,
                        lay.list.y + 6.0 * scale,
                        "(no snippets yet)",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.55),
                    );
                }
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) = (scroll + i < total).then_some(scroll + i) else {
                        break;
                    };
                    let snippet = &self.snippets[idx];
                    renderer.fill_rect(
                        DrawRect::new(row.row.x, row.row.y, row.row.w, row.row.h),
                        theme.border.with_alpha(0.35),
                    );
                    let label = truncate_ui(
                        renderer,
                        &snippet.name,
                        UI_PX * scale,
                        600,
                        row.row.w - 12.0 * scale,
                    );
                    renderer.draw_text(
                        row.row.x + 6.0 * scale,
                        row.row.y + 3.0 * scale,
                        &label,
                        UI_PX * scale,
                        600,
                        theme.chrome_fg,
                    );
                    let preview = snippet.text.replace('\n', " ⏎ ");
                    let preview =
                        truncate_ui(renderer, &preview, 11.0 * scale, 400, row.row.w * 0.45);
                    let pw = renderer.text_width(&preview, 11.0 * scale, 400);
                    renderer.draw_text(
                        row.row.x + row.row.w - pw - 6.0 * scale,
                        row.row.y + 5.0 * scale,
                        &preview,
                        11.0 * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.5),
                    );
                    self.render_small_button(renderer, theme, row.edit, "Edit", scale);
                    self.render_small_button(renderer, theme, row.delete, "×", scale);
                }
                self.render_list_scrollbar(renderer, theme, lay.list, total, visible, scale);
                let hint = "Click a row to edit · + Add new · × delete · wheel scrolls · Esc close";
                let hint = truncate_ui(
                    renderer,
                    hint,
                    11.0 * scale,
                    400,
                    lay.panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.hint_y,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
            SettingsPage::Envs => {
                let lay = ui::list_settings_layout(w, h, scale, self.envs.len());
                self.render_settings_frame(
                    renderer, theme, lay.panel, lay.close, &lay.tabs, 3, scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 50.0 * scale,
                    "Execution environments (native-environments.json)",
                    UI_PX * scale,
                    600,
                    theme.chrome_fg.scale_rgb(0.75),
                );
                self.render_small_button(renderer, theme, lay.add2, "+ Docker…", scale);
                self.render_small_button(renderer, theme, lay.add, "+ SSH…", scale);
                let total = self.envs.len();
                let visible = lay.visible;
                let scroll = self.settings_scroll.min(total.saturating_sub(visible));
                if total == 0 {
                    renderer.draw_text(
                        lay.list.x + 8.0 * scale,
                        lay.list.y + 6.0 * scale,
                        "(no environments yet)",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.55),
                    );
                }
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) = (scroll + i < total).then_some(scroll + i) else {
                        break;
                    };
                    let profile = &self.envs[idx];
                    renderer.fill_rect(
                        DrawRect::new(row.row.x, row.row.y, row.row.w, row.row.h),
                        theme.border.with_alpha(0.35),
                    );
                    let label = format!("{} ({})", profile.name, profile.kind);
                    let label = truncate_ui(
                        renderer,
                        &label,
                        UI_PX * scale,
                        600,
                        row.row.w - 12.0 * scale,
                    );
                    renderer.draw_text(
                        row.row.x + 6.0 * scale,
                        row.row.y + 3.0 * scale,
                        &label,
                        UI_PX * scale,
                        600,
                        theme.chrome_fg,
                    );
                    let detail = if profile.kind.eq_ignore_ascii_case("docker") {
                        if profile.image.trim().is_empty() {
                            "ubuntu:24.04".to_string()
                        } else {
                            profile.image.clone()
                        }
                    } else {
                        let host = if profile.user.trim().is_empty() {
                            profile.host.clone()
                        } else {
                            format!("{}@{}", profile.user, profile.host)
                        };
                        if profile.port != 0 && profile.port != 22 {
                            format!("{host}:{}", profile.port)
                        } else {
                            host
                        }
                    };
                    let detail =
                        truncate_ui(renderer, &detail, 11.0 * scale, 400, row.row.w * 0.42);
                    let dw = renderer.text_width(&detail, 11.0 * scale, 400);
                    renderer.draw_text(
                        row.row.x + row.row.w - dw - 6.0 * scale,
                        row.row.y + 5.0 * scale,
                        &detail,
                        11.0 * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.5),
                    );
                    self.render_small_button(renderer, theme, row.edit, "Edit", scale);
                    self.render_small_button(renderer, theme, row.delete, "×", scale);
                }
                self.render_list_scrollbar(renderer, theme, lay.list, total, visible, scale);
                let hint =
                    "Click a row to edit · + Docker / + SSH · × remove · wheel scrolls · Esc close";
                let hint = truncate_ui(
                    renderer,
                    hint,
                    11.0 * scale,
                    400,
                    lay.panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.hint_y,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
            SettingsPage::Plugins => {
                let lay = ui::list_settings_layout(w, h, scale, self.plugin_manifests.len());
                self.render_settings_frame(
                    renderer, theme, lay.panel, lay.close, &lay.tabs, 4, scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 50.0 * scale,
                    "Declarative plugins (plugins/<folder>/plugin.json)",
                    UI_PX * scale,
                    600,
                    theme.chrome_fg.scale_rgb(0.75),
                );
                self.render_small_button(renderer, theme, lay.add, "+ Add", scale);
                let total = self.plugin_manifests.len();
                let visible = lay.visible;
                let scroll = self.settings_scroll.min(total.saturating_sub(visible));
                if total == 0 {
                    renderer.draw_text(
                        lay.list.x + 8.0 * scale,
                        lay.list.y + 6.0 * scale,
                        "(no plugins installed)",
                        UI_PX * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.55),
                    );
                }
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) = (scroll + i < total).then_some(scroll + i) else {
                        break;
                    };
                    let entry = &self.plugin_manifests[idx];
                    renderer.fill_rect(
                        DrawRect::new(row.row.x, row.row.y, row.row.w, row.row.h),
                        theme.border.with_alpha(0.35),
                    );
                    let mut label = format!("{} v{}", entry.name, entry.version);
                    if !entry.enabled {
                        label.push_str(" (disabled)");
                    }
                    if entry.error.is_some() {
                        label.push_str(" (invalid)");
                    }
                    let label = truncate_ui(
                        renderer,
                        &label,
                        UI_PX * scale,
                        600,
                        row.row.w - 12.0 * scale,
                    );
                    let fg = if entry.error.is_some() {
                        Rgba::from_hex("#f38ba8")
                    } else {
                        theme.chrome_fg
                    };
                    renderer.draw_text(
                        row.row.x + 6.0 * scale,
                        row.row.y + 3.0 * scale,
                        &label,
                        UI_PX * scale,
                        600,
                        fg,
                    );
                    let detail = entry.error.clone().unwrap_or_else(|| {
                        if entry.description.is_empty() {
                            format!("{} · {} command(s)", entry.dir, entry.command_count)
                        } else {
                            format!("{} · {} command(s)", entry.description, entry.command_count)
                        }
                    });
                    let detail =
                        truncate_ui(renderer, &detail, 11.0 * scale, 400, row.row.w * 0.44);
                    let dw = renderer.text_width(&detail, 11.0 * scale, 400);
                    renderer.draw_text(
                        row.row.x + row.row.w - dw - 6.0 * scale,
                        row.row.y + 5.0 * scale,
                        &detail,
                        11.0 * scale,
                        400,
                        theme.chrome_fg.scale_rgb(0.5),
                    );
                    self.render_small_button(renderer, theme, row.edit, "Edit", scale);
                    self.render_small_button(renderer, theme, row.delete, "×", scale);
                }
                self.render_list_scrollbar(renderer, theme, lay.list, total, visible, scale);
                let hint = "Click a row to edit plugin.json · + Add new · × delete folder · Reload configuration applies changes";
                let hint = truncate_ui(
                    renderer,
                    hint,
                    11.0 * scale,
                    400,
                    lay.panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.hint_y,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
            SettingsPage::Keybindings => {
                let lay = ui::keybindings_settings_layout(w, h, scale, Command::ALL.len());
                self.render_settings_frame(
                    renderer, theme, lay.panel, lay.close, &lay.tabs, 5, scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 40.0 * scale,
                    "Custom keybindings (native-keybindings.json)",
                    UI_PX * scale,
                    600,
                    theme.chrome_fg.scale_rgb(0.75),
                );
                let total = Command::ALL.len();
                let visible = lay.visible;
                let scroll = self.settings_scroll.min(total.saturating_sub(visible));
                for (i, row) in lay.rows.iter().enumerate() {
                    let Some(idx) = (scroll + i < total).then_some(scroll + i) else {
                        break;
                    };
                    let cmd = Command::ALL[idx];
                    let capturing = self.key_capture == Some(cmd);
                    if capturing {
                        renderer.fill_rect(
                            DrawRect::new(row.x, row.y, row.w, row.h),
                            theme.accent.with_alpha(0.28),
                        );
                        renderer.stroke_rect(
                            DrawRect::new(row.x, row.y, row.w, row.h),
                            theme.accent,
                            1.0 * scale,
                        );
                    } else if self.keybindings.is_custom(cmd) {
                        renderer.fill_rect(
                            DrawRect::new(row.x, row.y, row.w, row.h),
                            theme.accent.with_alpha(0.10),
                        );
                    }
                    renderer.draw_text(
                        row.x + 6.0 * scale,
                        row.y + 4.0 * scale,
                        cmd.label(),
                        UI_PX * scale,
                        500,
                        theme.chrome_fg,
                    );
                    let binding_label = if capturing {
                        "Press a key chord…".to_string()
                    } else if self.keybindings.is_unbound(cmd) {
                        "(none)".to_string()
                    } else {
                        self.keybindings.shortcut_text(cmd)
                    };
                    let font = if capturing {
                        11.5 * scale
                    } else {
                        UI_PX * scale
                    };
                    let sw = renderer.text_width(&binding_label, font, 500);
                    let fg = if capturing {
                        theme.accent
                    } else if self.keybindings.is_unbound(cmd) {
                        theme.chrome_fg.scale_rgb(0.4)
                    } else if self.keybindings.is_custom(cmd) {
                        theme.accent
                    } else {
                        theme.chrome_fg.scale_rgb(0.7)
                    };
                    renderer.draw_text(
                        row.x + row.w - sw - 8.0 * scale,
                        row.y + 4.0 * scale,
                        &binding_label,
                        font,
                        500,
                        fg,
                    );
                }
                self.render_list_scrollbar(renderer, theme, lay.list, total, visible, scale);
                self.render_small_button(renderer, theme, lay.reset_all, "Reset all", scale);
                let hint = if self.key_capture.is_some() {
                    "Press a key chord · Backspace/Delete unbinds · Esc cancels"
                } else {
                    "Click a row to rebind · ↑/↓ scroll · wheel scrolls · Esc close"
                };
                let hint = truncate_ui(
                    renderer,
                    hint,
                    11.0 * scale,
                    400,
                    lay.panel.w - 150.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.hint_y,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
            SettingsPage::Updates => {
                let lay = ui::updates_settings_layout(w, h, scale);
                self.render_settings_frame(
                    renderer, theme, lay.panel, lay.close, &lay.tabs, 6, scale,
                );
                let current = format!(
                    "Current version: v{}  ·  Stable releases (master)",
                    updater::current_version()
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 40.0 * scale,
                    &current,
                    UI_PX * scale,
                    600,
                    theme.chrome_fg.scale_rgb(0.8),
                );
                let status = self.update_state.status_text();
                let status = truncate_ui(
                    renderer,
                    &status,
                    UI_PX * scale,
                    500,
                    lay.panel.w - 32.0 * scale,
                );
                let status_fg = if self.update_state.is_error() {
                    Rgba::from_hex("#f38ba8")
                } else {
                    theme.chrome_fg
                };
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 64.0 * scale,
                    &status,
                    UI_PX * scale,
                    500,
                    status_fg,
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
                let latest = truncate_ui(
                    renderer,
                    &latest,
                    11.5 * scale,
                    400,
                    lay.panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + 88.0 * scale,
                    &latest,
                    11.5 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.65),
                );
                renderer.fill_rect(
                    DrawRect::new(lay.notes.x, lay.notes.y, lay.notes.w, lay.notes.h),
                    theme.chrome_bg.with_alpha(0.8),
                );
                renderer.stroke_rect(
                    DrawRect::new(lay.notes.x, lay.notes.y, lay.notes.w, lay.notes.h),
                    theme.border,
                    1.0 * scale,
                );
                let notes = self
                    .update_state
                    .info()
                    .and_then(|info| info.notes.as_deref())
                    .map(str::trim)
                    .filter(|notes| !notes.is_empty());
                match notes {
                    Some(notes) => {
                        let line_h = 15.0 * scale;
                        let max_lines =
                            ((lay.notes.h - 12.0 * scale) / line_h).floor().max(0.0) as usize;
                        for (i, line) in notes.lines().take(max_lines).enumerate() {
                            let line = truncate_ui(
                                renderer,
                                line,
                                11.0 * scale,
                                400,
                                lay.notes.w - 16.0 * scale,
                            );
                            renderer.draw_text(
                                lay.notes.x + 8.0 * scale,
                                lay.notes.y + 6.0 * scale + i as f32 * line_h,
                                &line,
                                11.0 * scale,
                                400,
                                theme.chrome_fg.scale_rgb(0.75),
                            );
                        }
                    }
                    None => {
                        renderer.draw_text(
                            lay.notes.x + 8.0 * scale,
                            lay.notes.y + 6.0 * scale,
                            "Release notes will appear here after checking for updates.",
                            11.0 * scale,
                            400,
                            theme.chrome_fg.scale_rgb(0.5),
                        );
                    }
                }
                let busy = self.update_state.is_busy();
                let check_label = if matches!(self.update_state, UpdateUiState::Checking) {
                    "Checking…"
                } else {
                    "Check for updates"
                };
                self.render_small_button_enabled(
                    renderer,
                    theme,
                    lay.check,
                    check_label,
                    scale,
                    !busy,
                );
                let install_enabled = self.update_state.install_action().is_some();
                let install_label = self.update_state.install_button_label();
                self.render_small_button_enabled(
                    renderer,
                    theme,
                    lay.install,
                    install_label,
                    scale,
                    install_enabled,
                );
                let target = std::env::current_exe()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "current executable".to_string());
                let install_target = truncate_ui(
                    renderer,
                    &format!("Installs to: {target}"),
                    11.0 * scale,
                    400,
                    lay.panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.panel.y + lay.panel.h - 44.0 * scale,
                    &install_target,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
                let hint = "Checks github.com/TiWo2012/HiveField · downloads and verifies SHA-256 · restart after install · Esc close";
                let hint = truncate_ui(
                    renderer,
                    hint,
                    11.0 * scale,
                    400,
                    lay.panel.w - 32.0 * scale,
                );
                renderer.draw_text(
                    lay.panel.x + 16.0 * scale,
                    lay.hint_y,
                    &hint,
                    11.0 * scale,
                    400,
                    theme.chrome_fg.scale_rgb(0.55),
                );
            }
        }
    }
}

fn parse_port(raw: &str, default: u16) -> Result<u16, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(default);
    }
    raw.parse::<u16>()
        .map_err(|_| format!("Port must be a number 0-65535 (got {raw:?})"))
}
