//! Semantic accessibility tree for the native app.
//!
//! The GPU-drawn chrome and terminal grids do not create native widgets, so
//! this module builds an AccessKit tree from the same layout and state used for
//! rendering. It is pure (no window or GPU needed), which keeps tree shape,
//! stable node ids, bounds, labels, states and actions unit-testable.

use std::collections::HashMap;

use accesskit::{Action, Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate};
use serde_json::{json, Value};

use crate::layout::PaneId;
use crate::ui::Box2;

/// Stable id of the window/application root.
pub const ROOT_ID: NodeId = NodeId(1);

/// Deterministic 64-bit node id derived from a semantic key. Keys are chosen
/// by the snapshot builder (`"tab:2"`, `"pane:7"`, ...), so focus survives
/// rebuilds when lists reorder or content changes.
pub fn node_id(key: &str) -> NodeId {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Keep clear of the reserved root id and the null id.
    if hash <= ROOT_ID.0 {
        hash = hash.wrapping_add(2);
    }
    NodeId(hash)
}

/// Editable text controls that accept AccessKit `SetValue` actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextTarget {
    PaletteQuery,
    SearchQuery,
    DirPickerInput,
    RenameTab,
    NtfyPrompt,
    FormField(usize),
}

/// Actions a screen reader (or automation through the control API) can ask
/// the app to perform. They mirror what mouse/keyboard input already does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppAction {
    FocusPane(PaneId),
    SelectTab(usize),
    CloseTab(usize),
    NewTab,
    SplashResume,
    SplashQuick(usize),
    SplashRecent(usize),
    SplashForget(usize),
    SplashSkip,
    LaunchAgent(usize),
    LaunchShell,
    FocusSession {
        tab: usize,
        pane: PaneId,
    },
    SpecialKey(usize),
    PaletteSelect(usize),
    PaletteActivate(usize),
    SettingsClose,
    /// `false` = General page, `true` = Agents page.
    #[allow(dead_code)]
    SettingsTab(bool),
    /// Tab index in `ui::SETTINGS_TABS`.
    SettingsTabIndex(usize),
    SetTheme(usize),
    FontSizeDelta(i32),
    FontFamilyDelta(i32),
    /// Tenths of a line-height step (`-1` = -0.1, `1` = +0.1).
    LineHeightDelta(i32),
    BoldDelta(i32),
    /// Percentage points (`-5` = -5%, `5` = +5%).
    OpacityDelta(i32),
    ToggleCopyOnSelect,
    ToggleCursorBlink,
    ToggleLigatures,
    ToggleDesktopNotifications,
    DefaultAgentDelta(i32),
    EditWorktreeBase,
    ToggleAgentVisible(String),
    EditAgent(Option<String>),
    TodoSelect(usize),
    TodoToggle(usize),
    FileSelect(usize),
    FileActivate(usize),
    HelpClose,
    DirPickerSelect(usize),
    DirPickerActivate(usize),
    FormSelect(usize),
    MenuActivate(usize),
    SearchToggleCase,
    SearchToggleRegex,
    SearchToggleWholeWord,
    /// Scroll a terminal pane by a number of rows (negative = toward older
    /// output).
    ScrollPane(PaneId, isize),
    GitToolbar(usize),
    GitTab(usize),
    GitStageFile(String),
    GitUnstageFile(String),
    GitDiscardFile(String, bool),
    GitBranchCheckout(String),
    GitBranchRemote(String),
    GitSelectCommit(String),
    GitFooterAction(usize),
    GitNewBranch,
    UpdateCheck,
    UpdateInstall,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeBinding {
    pub click: Option<AppAction>,
    pub focus: Option<AppAction>,
    pub increment: Option<AppAction>,
    pub decrement: Option<AppAction>,
    pub set_value: Option<TextTarget>,
}

/// Complete semantic tree plus the action bindings needed to dispatch an
/// AccessKit request back into the app.
#[derive(Clone, Debug)]
pub struct AccessibilityTree {
    pub root: NodeId,
    pub focus: NodeId,
    pub nodes: Vec<(NodeId, Node)>,
    pub bindings: HashMap<NodeId, NodeBinding>,
}

impl AccessibilityTree {
    pub fn binding(&self, id: NodeId) -> Option<&NodeBinding> {
        self.bindings.get(&id)
    }

    #[cfg(test)]
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|(node_id, _)| *node_id == id)
            .map(|(_, node)| node)
    }

    pub fn to_update(&self) -> TreeUpdate {
        TreeUpdate {
            nodes: self.nodes.clone(),
            tree: Some(TreeInfo {
                root: self.root,
                toolkit_name: Some("hiveField".to_string()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
            tree_id: TreeId::ROOT,
            focus: self.focus,
        }
    }

    /// JSON-friendly dump used by `GET /api/accessibility` and tests.
    pub fn to_json(&self) -> Value {
        let nodes: Vec<Value> = self
            .nodes
            .iter()
            .map(|(id, node)| {
                let mut obj = json!({
                    "id": id.0,
                    "role": format!("{:?}", node.role()),
                    "label": node.label(),
                    "children": node.children().iter().map(|c| c.0).collect::<Vec<_>>(),
                    "bounds": node.bounds().map(|r| json!({
                        "x": r.x0, "y": r.y0, "w": r.x1 - r.x0, "h": r.y1 - r.y0
                    })),
                });
                if let Some(value) = node.value() {
                    obj["value"] = json!(value);
                }
                if let Some(description) = node.description() {
                    obj["description"] = json!(description);
                }
                if let Some(placeholder) = node.placeholder() {
                    obj["placeholder"] = json!(placeholder);
                }
                if let Some(shortcut) = node.keyboard_shortcut() {
                    obj["shortcut"] = json!(shortcut);
                }
                if let Some(selected) = node.is_selected() {
                    obj["selected"] = json!(selected);
                }
                if let Some(toggled) = node.toggled() {
                    obj["checked"] = json!(toggled == Toggled::True);
                }
                if node.is_disabled() {
                    obj["disabled"] = json!(true);
                }
                if node.is_read_only() {
                    obj["readOnly"] = json!(true);
                }
                if node.is_modal() {
                    obj["modal"] = json!(true);
                }
                let actions: Vec<&str> = [
                    (Action::Click, "click"),
                    (Action::Focus, "focus"),
                    (Action::Increment, "increment"),
                    (Action::Decrement, "decrement"),
                    (Action::SetValue, "setValue"),
                    (Action::ScrollUp, "scrollUp"),
                    (Action::ScrollDown, "scrollDown"),
                ]
                .into_iter()
                .filter(|(action, _)| node.supports_action(*action))
                .map(|(_, name)| name)
                .collect();
                if !actions.is_empty() {
                    obj["actions"] = json!(actions);
                }
                obj
            })
            .collect();
        json!({
            "root": self.root.0,
            "focus": self.focus.0,
            "nodes": nodes,
        })
    }
}

/// Builder that keeps the AccessKit parent/child relationships, deterministic
/// ids and action bindings in sync.
pub struct TreeBuilder {
    nodes: Vec<(NodeId, Node)>,
    index: HashMap<NodeId, usize>,
    bindings: HashMap<NodeId, NodeBinding>,
    focus: NodeId,
    root: NodeId,
}

impl TreeBuilder {
    pub fn new(window: Box2, label: impl Into<String>) -> Self {
        let mut builder = Self {
            nodes: Vec::new(),
            index: HashMap::new(),
            bindings: HashMap::new(),
            focus: ROOT_ID,
            root: ROOT_ID,
        };
        let mut root = Node::new(Role::Window);
        root.set_label(label);
        root.set_bounds(rect(window));
        builder.nodes.push((ROOT_ID, root));
        builder.index.insert(ROOT_ID, 0);
        builder
    }

    fn push(&mut self, id: NodeId, node: Node) {
        if let Some(&slot) = self.index.get(&id) {
            self.nodes[slot].1 = node;
        } else {
            let slot = self.nodes.len();
            self.nodes.push((id, node));
            self.index.insert(id, slot);
        }
    }

    /// Add a child node. `key` must be unique within the tree; it determines
    /// the node id. Duplicate keys are treated as an update of that node but
    /// are not added as a child twice.
    pub fn add(
        &mut self,
        parent: NodeId,
        key: impl AsRef<str>,
        role: Role,
        label: impl Into<String>,
    ) -> NodeId {
        let key = key.as_ref();
        let id = node_id(key);
        let label = label.into();
        if self.index.contains_key(&id) {
            return id;
        }
        let mut node = Node::new(role);
        node.set_label(label);
        self.push(id, node);
        if let Some(parent_node) = self.node_mut(parent) {
            if !parent_node.children().contains(&id) {
                parent_node.push_child(id);
            }
        }
        id
    }

    /// Add a non-interactive text label. Labels expose their text through
    /// `value`, as AccessKit expects for `Role::Label`.
    #[allow(dead_code)]
    pub fn add_label(
        &mut self,
        parent: NodeId,
        key: impl AsRef<str>,
        text: impl Into<String>,
    ) -> NodeId {
        let text = text.into();
        let id = self.add(parent, key, Role::Label, "");
        if let Some(node) = self.node_mut(id) {
            node.set_value(text);
        }
        id
    }

    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let slot = *self.index.get(&id)?;
        Some(&mut self.nodes[slot].1)
    }

    pub fn bindings_mut(&mut self, id: NodeId) -> &mut NodeBinding {
        self.bindings.entry(id).or_default()
    }

    #[allow(dead_code)]
    pub fn set_bounds(&mut self, id: NodeId, bounds: Box2) {
        if let Some(node) = self.node_mut(id) {
            node.set_bounds(rect(bounds));
        }
    }

    pub fn set_bounds_xywh(&mut self, id: NodeId, x: f32, y: f32, w: f32, h: f32) {
        self.set_bounds(id, Box2::new(x, y, w, h));
    }

    #[allow(dead_code)]
    pub fn set_label(&mut self, id: NodeId, label: impl Into<String>) {
        let label = label.into();
        if let Some(node) = self.node_mut(id) {
            node.set_label(label);
        }
    }

    pub fn set_description(&mut self, id: NodeId, description: impl Into<String>) {
        if let Some(node) = self.node_mut(id) {
            node.set_description(description);
        }
    }

    pub fn set_value(&mut self, id: NodeId, value: impl Into<String>) {
        if let Some(node) = self.node_mut(id) {
            node.set_value(value);
        }
    }

    pub fn set_selected(&mut self, id: NodeId, selected: bool) {
        if let Some(node) = self.node_mut(id) {
            node.set_selected(selected);
        }
    }

    pub fn set_toggled(&mut self, id: NodeId, checked: bool) {
        if let Some(node) = self.node_mut(id) {
            node.set_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            });
        }
    }

    pub fn set_disabled(&mut self, id: NodeId, disabled: bool) {
        if let Some(node) = self.node_mut(id) {
            if disabled {
                node.set_disabled();
            } else {
                node.clear_disabled();
            }
        }
    }

    pub fn set_modal(&mut self, id: NodeId) {
        if let Some(node) = self.node_mut(id) {
            node.set_modal();
        }
    }

    pub fn set_live(&mut self, id: NodeId, atomic: bool) {
        if let Some(node) = self.node_mut(id) {
            node.set_live(accesskit::Live::Polite);
            if atomic {
                node.set_live_atomic();
            }
        }
    }

    pub fn set_keyboard_shortcut(&mut self, id: NodeId, shortcut: impl Into<String>) {
        if let Some(node) = self.node_mut(id) {
            node.set_keyboard_shortcut(shortcut);
        }
    }

    pub fn set_placeholder(&mut self, id: NodeId, placeholder: impl Into<String>) {
        if let Some(node) = self.node_mut(id) {
            node.set_placeholder(placeholder);
        }
    }

    pub fn set_scroll_y(&mut self, id: NodeId, y: f64, min: f64, max: f64) {
        if let Some(node) = self.node_mut(id) {
            node.set_scroll_y(y);
            node.set_scroll_y_min(min);
            node.set_scroll_y_max(max);
        }
    }

    pub fn on_click(&mut self, id: NodeId, action: AppAction) {
        if let Some(node) = self.node_mut(id) {
            node.add_action(Action::Click);
        }
        self.bindings_mut(id).click = Some(action);
    }

    pub fn on_focus(&mut self, id: NodeId, action: AppAction) {
        if let Some(node) = self.node_mut(id) {
            node.add_action(Action::Focus);
        }
        self.bindings_mut(id).focus = Some(action);
    }

    pub fn on_increment(&mut self, id: NodeId, action: AppAction) {
        if let Some(node) = self.node_mut(id) {
            node.add_action(Action::Increment);
        }
        self.bindings_mut(id).increment = Some(action);
    }

    pub fn on_decrement(&mut self, id: NodeId, action: AppAction) {
        if let Some(node) = self.node_mut(id) {
            node.add_action(Action::Decrement);
        }
        self.bindings_mut(id).decrement = Some(action);
    }

    pub fn on_set_value(&mut self, id: NodeId, target: TextTarget) {
        if let Some(node) = self.node_mut(id) {
            node.add_action(Action::SetValue);
        }
        self.bindings_mut(id).set_value = Some(target);
    }

    pub fn on_scroll(&mut self, id: NodeId, up: Option<AppAction>, down: Option<AppAction>) {
        if let Some(node) = self.node_mut(id) {
            if up.is_some() {
                node.add_action(Action::ScrollUp);
            }
            if down.is_some() {
                node.add_action(Action::ScrollDown);
            }
        }
        let binding = self.bindings_mut(id);
        if let Some(up) = up {
            binding.decrement = Some(up);
        }
        if let Some(down) = down {
            binding.increment = Some(down);
        }
    }

    pub fn focus(&mut self, id: NodeId) {
        self.focus = id;
    }

    pub fn finish(self) -> AccessibilityTree {
        let TreeBuilder {
            nodes,
            index,
            bindings,
            focus,
            root,
        } = self;
        let focus = if index.contains_key(&focus) {
            focus
        } else {
            root
        };
        AccessibilityTree {
            root,
            focus,
            nodes,
            bindings,
        }
    }
}

fn rect(b: Box2) -> Rect {
    Rect::new(
        b.x as f64,
        b.y as f64,
        (b.x + b.w) as f64,
        (b.y + b.h) as f64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_distinct() {
        assert_eq!(node_id("tab:1"), node_id("tab:1"));
        assert_ne!(node_id("tab:1"), node_id("tab:2"));
        assert_ne!(node_id("root"), ROOT_ID);
        assert_ne!(node_id("pane:0"), NodeId(0));
    }

    #[test]
    fn builder_links_children_sets_bounds_and_bindings() {
        let mut b = TreeBuilder::new(Box2::new(0.0, 0.0, 1000.0, 700.0), "hiveField");
        let tabs = b.add(ROOT_ID, "tabs", Role::TabList, "Tabs");
        let tab = b.add(tabs, "tab:0", Role::Tab, "shell");
        b.set_bounds(tab, Box2::new(8.0, 5.0, 120.0, 24.0));
        b.set_selected(tab, true);
        b.on_click(tab, AppAction::SelectTab(0));
        let input = b.add(
            ROOT_ID,
            "search:input",
            Role::SearchInput,
            "Find in terminal",
        );
        b.set_value(input, "needle");
        b.on_set_value(input, TextTarget::SearchQuery);
        b.focus(input);

        let tree = b.finish();
        assert_eq!(tree.focus, input);
        let root = tree.node(ROOT_ID).unwrap();
        assert_eq!(root.role(), Role::Window);
        assert_eq!(root.children(), &[tabs, input]);
        assert_eq!(
            root.bounds(),
            Some(rect(Box2::new(0.0, 0.0, 1000.0, 700.0)))
        );
        let tab_node = tree.node(tab).unwrap();
        assert_eq!(tab_node.role(), Role::Tab);
        assert_eq!(tab_node.label(), Some("shell"));
        assert_eq!(tab_node.is_selected(), Some(true));
        assert!(tab_node.supports_action(Action::Click));
        assert_eq!(
            tree.binding(tab).unwrap().click,
            Some(AppAction::SelectTab(0))
        );
        let input_node = tree.node(input).unwrap();
        assert_eq!(input_node.role(), Role::SearchInput);
        assert_eq!(input_node.value(), Some("needle"));
        assert!(input_node.supports_action(Action::SetValue));
        assert_eq!(
            tree.binding(input).unwrap().set_value,
            Some(TextTarget::SearchQuery)
        );

        let update = tree.to_update();
        assert_eq!(update.focus, input);
        assert_eq!(update.tree.as_ref().unwrap().root, ROOT_ID);
        let json = tree.to_json();
        assert_eq!(json["root"], 1);
        assert_eq!(json["focus"], input.0);
        let tab_json = json["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == tab.0)
            .unwrap();
        assert_eq!(tab_json["role"], "Tab");
        assert_eq!(tab_json["selected"], true);
        assert_eq!(tab_json["actions"], json!(["click"]));
    }

    #[test]
    fn duplicate_keys_do_not_duplicate_children() {
        let mut b = TreeBuilder::new(Box2::new(0.0, 0.0, 10.0, 10.0), "root");
        let a = b.add(ROOT_ID, "same", Role::Button, "One");
        let again = b.add(ROOT_ID, "same", Role::Button, "Two");
        assert_eq!(a, again);
        assert_eq!(b.finish().node(ROOT_ID).unwrap().children(), &[a]);
    }
}
