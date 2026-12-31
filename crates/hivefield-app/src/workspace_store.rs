//! Serialising and restoring the window layout (tabs, split tree, pane cwds)
//! per launch directory.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SavedAxis {
    Horizontal,
    Vertical,
}

/// Layout tree in pane indices (index into [`SavedTab::panes`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SavedLayout {
    Leaf(usize),
    Split {
        axis: SavedAxis,
        ratio: f32,
        first: Box<SavedLayout>,
        second: Box<SavedLayout>,
    },
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedTab {
    pub layout: Option<SavedLayout>,
    /// Index into `panes`.
    pub active: usize,
    /// Working directory for each pane (None = launch dir).
    pub panes: Vec<Option<String>>,
    /// User-assigned tab name, if any.
    #[serde(default)]
    pub name: Option<String>,
}

/// One workspace slot (up to ten per launch directory).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedSlot {
    pub tabs: Vec<SavedTab>,
    pub active_tab: usize,
}

pub const WORKSPACE_SLOTS: usize = 10;

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedWorkspace {
    /// Tabs of the active workspace (kept as top-level fields for
    /// compatibility with files written before workspace slots existed).
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active_tab: usize,
    /// All ten slots; empty in old files, in which case `tabs` is slot 0.
    #[serde(default)]
    pub workspaces: Vec<SavedSlot>,
    #[serde(default)]
    pub active_workspace: usize,
    /// Canonical launch directory this workspace belongs to (used to build
    /// the recent-projects list on the splash screen). Older files lack it;
    /// `list_recent` recovers those from pane cwds and the filename hash.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Epoch milliseconds when the project was last opened/saved.
    #[serde(default)]
    pub last_opened: u64,
}

impl SavedWorkspace {
    /// Normalise into exactly [`WORKSPACE_SLOTS`] slots, preferring the
    /// explicit `workspaces` list and falling back to the legacy top-level
    /// tabs. Invalid tabs are dropped, empty slots remain empty and the
    /// active slot is clamped to a non-empty slot when possible.
    pub fn normalize(mut self) -> Self {
        if self.workspaces.is_empty() {
            self.workspaces = vec![SavedSlot {
                tabs: std::mem::take(&mut self.tabs),
                active_tab: self.active_tab,
            }];
        } else {
            // Keep the legacy fields in sync with the active slot.
            let idx = self.active_workspace.min(self.workspaces.len() - 1);
            self.tabs = self.workspaces[idx].tabs.clone();
            self.active_tab = self.workspaces[idx].active_tab;
        }
        for slot in &mut self.workspaces {
            slot.tabs.retain(|t| t.is_valid());
            if slot.tabs.is_empty() {
                slot.active_tab = 0;
            } else {
                slot.active_tab = slot.active_tab.min(slot.tabs.len() - 1);
            }
        }
        self.workspaces.truncate(WORKSPACE_SLOTS);
        while self.workspaces.len() < WORKSPACE_SLOTS {
            self.workspaces.push(SavedSlot::default());
        }
        self.active_workspace = self.active_workspace.min(WORKSPACE_SLOTS - 1);
        if self.workspaces[self.active_workspace].tabs.is_empty() {
            if let Some(first) = self.workspaces.iter().position(|s| !s.tabs.is_empty()) {
                self.active_workspace = first;
            }
        }
        self.tabs = self.workspaces[self.active_workspace].tabs.clone();
        self.active_tab = self.workspaces[self.active_workspace].active_tab;
        self
    }

    /// True when no slot has any tabs.
    pub fn is_empty(&self) -> bool {
        self.workspaces.iter().all(|s| s.tabs.is_empty()) && self.tabs.is_empty()
    }
}

impl SavedLayout {
    pub fn leaves(&self) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }
    fn collect(&self, out: &mut Vec<usize>) {
        match self {
            SavedLayout::Leaf(i) => out.push(*i),
            SavedLayout::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    /// Clamp ratios and drop references to panes that don't exist in a tab
    /// with `pane_count` panes. Returns `None` when nothing valid remains.
    pub fn validated(&self, pane_count: usize) -> Option<SavedLayout> {
        match self {
            SavedLayout::Leaf(i) => (*i < pane_count).then_some(SavedLayout::Leaf(*i)),
            SavedLayout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first = first.validated(pane_count);
                let second = second.validated(pane_count);
                match (first, second) {
                    (Some(f), Some(s)) => Some(SavedLayout::Split {
                        axis: *axis,
                        ratio: if ratio.is_finite() {
                            ratio.clamp(0.1, 0.9)
                        } else {
                            0.5
                        },
                        first: Box::new(f),
                        second: Box::new(s),
                    }),
                    // A split with one valid side collapses to that side.
                    (Some(f), None) => Some(f),
                    (None, Some(s)) => Some(s),
                    (None, None) => None,
                }
            }
        }
    }
}

impl SavedTab {
    /// True when the tab has a usable layout whose leaves are all valid
    /// panes and every pane is referenced at most once.
    pub fn is_valid(&self) -> bool {
        let Some(layout) = &self.layout else {
            return false;
        };
        let leaves = layout.leaves();
        if leaves.is_empty() || self.panes.is_empty() {
            return false;
        }
        let mut seen = std::collections::HashSet::new();
        leaves
            .iter()
            .all(|i| *i < self.panes.len() && seen.insert(*i))
            && layout.validated(self.panes.len()).as_ref() == Some(layout)
            && self.active < self.panes.len()
    }
}

/// Stable FNV-1a hash of the canonical launch directory (used as a filename
/// suffix, so layouts are remembered per project).
pub fn workspace_key(dir: &Path) -> String {
    let text = dir.to_string_lossy();
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub fn workspace_path(config_dir: &Path, launch_dir: &Path) -> PathBuf {
    config_dir.join(format!(
        "native-workspace-{}.json",
        workspace_key(launch_dir)
    ))
}

pub fn load_workspace(path: &Path) -> Option<SavedWorkspace> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return None,
    };
    match serde_json::from_str::<SavedWorkspace>(&text) {
        Ok(ws) => {
            let ws = ws.normalize();
            if ws.is_empty() {
                return None;
            }
            Some(ws)
        }
        Err(e) => {
            log::warn!("ignoring unreadable workspace at {}: {e}", path.display());
            None
        }
    }
}

pub fn save_workspace(path: &Path, workspace: &SavedWorkspace) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(workspace).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

/// Epoch milliseconds since the Unix epoch (used for `last_opened` stamps).
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// One entry in the recent-projects list shown on the welcome/splash screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentProject {
    pub cwd: String,
    pub last_opened: u64,
    pub exists: bool,
}

/// Derive the launch directory for an older workspace file that predates the
/// `cwd` field: walk up from each saved pane cwd until a directory's hash
/// matches the filename key.
fn infer_workspace_cwd(key: &str, ws: &SavedWorkspace) -> Option<String> {
    let mut candidates: Vec<&str> = Vec::new();
    for tab in &ws.tabs {
        candidates.extend(tab.panes.iter().flatten().map(String::as_str));
    }
    for slot in &ws.workspaces {
        for tab in &slot.tabs {
            candidates.extend(tab.panes.iter().flatten().map(String::as_str));
        }
    }
    for pane_cwd in candidates {
        let mut cur = Path::new(pane_cwd);
        loop {
            if workspace_key(cur) == key {
                return Some(cur.to_string_lossy().into_owned());
            }
            match cur.parent() {
                Some(parent) => cur = parent,
                None => break,
            }
        }
    }
    None
}

/// List every stored workspace as a recent project, most recently opened
/// first. Missing directories stay listed (the splash greys them out) so the
/// user can forget them.
pub fn list_recent(config_dir: &Path) -> Vec<RecentProject> {
    let Ok(entries) = std::fs::read_dir(config_dir) else {
        return Vec::new();
    };
    let mut out: Vec<RecentProject> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(key) = name
            .strip_prefix("native-workspace-")
            .and_then(|s| s.strip_suffix(".json"))
        else {
            continue;
        };
        let Some(ws) = load_workspace(&path) else {
            continue;
        };
        let cwd = ws
            .cwd
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| infer_workspace_cwd(key, &ws));
        let Some(cwd) = cwd else { continue };
        if out.iter().any(|p| p.cwd == cwd) {
            continue;
        }
        let exists = Path::new(&cwd).is_dir();
        out.push(RecentProject {
            cwd,
            last_opened: ws.last_opened,
            exists,
        });
    }
    out.sort_by(|a, b| {
        b.last_opened
            .cmp(&a.last_opened)
            .then_with(|| a.cwd.cmp(&b.cwd))
    });
    out
}

/// Forget a project by deleting its saved workspace file (idempotent).
pub fn remove_workspace(config_dir: &Path, cwd: &Path) -> std::io::Result<()> {
    let path = workspace_path(config_dir, cwd);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SavedWorkspace {
        SavedWorkspace {
            tabs: vec![
                SavedTab {
                    layout: Some(SavedLayout::Split {
                        axis: SavedAxis::Horizontal,
                        ratio: 0.4,
                        first: Box::new(SavedLayout::Leaf(0)),
                        second: Box::new(SavedLayout::Leaf(1)),
                    }),
                    active: 1,
                    panes: vec![Some("/tmp/a".into()), None],
                    name: None,
                },
                SavedTab {
                    layout: Some(SavedLayout::Leaf(0)),
                    active: 0,
                    panes: vec![None],
                    name: None,
                },
            ],
            active_tab: 1,
            workspaces: Vec::new(),
            active_workspace: 0,
            cwd: None,
            last_opened: 0,
        }
    }

    #[test]
    fn roundtrips_through_disk() {
        let dir = std::env::temp_dir().join(format!("hivefield-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = workspace_path(&dir, Path::new("/projects/demo"));
        let ws = sample();
        save_workspace(&path, &ws).unwrap();
        // Legacy-shaped input normalises into ten slots with the tabs in slot 0.
        let loaded = load_workspace(&path).unwrap();
        assert_eq!(loaded.workspaces.len(), WORKSPACE_SLOTS);
        assert_eq!(loaded.workspaces[0].tabs, ws.tabs);
        assert_eq!(loaded.workspaces[0].active_tab, 1);
        assert!(loaded.workspaces[1..].iter().all(|s| s.tabs.is_empty()));
        assert_eq!((loaded.active_workspace, loaded.active_tab), (0, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_corrupt_files_return_none() {
        let dir = std::env::temp_dir().join(format!("hivefield-ws2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = workspace_path(&dir, Path::new("/x"));
        assert_eq!(load_workspace(&path), None);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(load_workspace(&path), None);
        std::fs::write(&path, r#"{"tabs":[],"active_tab":0}"#).unwrap();
        assert_eq!(load_workspace(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_differ_by_directory_and_are_stable() {
        let a = workspace_key(Path::new("/projects/one"));
        let b = workspace_key(Path::new("/projects/two"));
        assert_eq!(a, workspace_key(Path::new("/projects/one")));
        assert_ne!(a, b);
        assert_eq!(a.len(), 16);
        assert!(workspace_key(Path::new("/projects/one"))
            .chars()
            .all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn validation_rejects_bad_indices_and_duplicates() {
        let mut tab = SavedTab {
            layout: Some(SavedLayout::Split {
                axis: SavedAxis::Vertical,
                ratio: 0.5,
                first: Box::new(SavedLayout::Leaf(0)),
                second: Box::new(SavedLayout::Leaf(1)),
            }),
            active: 0,
            panes: vec![None, None],
            name: None,
        };
        assert!(tab.is_valid());
        // Out-of-range pane index.
        tab.panes = vec![None];
        assert!(!tab.is_valid());
        // Duplicate leaf.
        tab.panes = vec![None, None];
        tab.layout = Some(SavedLayout::Split {
            axis: SavedAxis::Vertical,
            ratio: 0.5,
            first: Box::new(SavedLayout::Leaf(0)),
            second: Box::new(SavedLayout::Leaf(0)),
        });
        assert!(!tab.is_valid());
        // Active out of range.
        tab.layout = Some(SavedLayout::Leaf(0));
        tab.active = 1;
        tab.panes = vec![None];
        assert!(!tab.is_valid());
    }

    #[test]
    fn validation_clamps_ratios_and_collapses_partial_splits() {
        let bad = SavedLayout::Split {
            axis: SavedAxis::Horizontal,
            ratio: 7.0,
            first: Box::new(SavedLayout::Leaf(0)),
            second: Box::new(SavedLayout::Leaf(5)), // missing pane
        };
        assert_eq!(bad.validated(1), Some(SavedLayout::Leaf(0)));
        let good = SavedLayout::Split {
            axis: SavedAxis::Horizontal,
            ratio: 7.0,
            first: Box::new(SavedLayout::Leaf(0)),
            second: Box::new(SavedLayout::Leaf(1)),
        };
        match good.validated(2).unwrap() {
            SavedLayout::Split { ratio, .. } => assert_eq!(ratio, 0.9),
            other => panic!("unexpected {other:?}"),
        }
        let nan = SavedLayout::Split {
            axis: SavedAxis::Vertical,
            ratio: f32::NAN,
            first: Box::new(SavedLayout::Leaf(0)),
            second: Box::new(SavedLayout::Leaf(1)),
        };
        match nan.validated(2).unwrap() {
            SavedLayout::Split { ratio, .. } => assert_eq!(ratio, 0.5),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(SavedLayout::Leaf(3).validated(2), None);
    }

    #[test]
    fn workspace_slots_roundtrip_and_normalise() {
        let dir = std::env::temp_dir().join(format!("hivefield-ws-slots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = workspace_path(&dir, Path::new("/projects/slots"));
        let slot_tab = |cwd: &str| SavedTab {
            layout: Some(SavedLayout::Leaf(0)),
            active: 0,
            panes: vec![Some(cwd.into())],
            name: None,
        };
        let ws = SavedWorkspace {
            workspaces: vec![
                SavedSlot {
                    tabs: vec![slot_tab("/a")],
                    active_tab: 0,
                },
                SavedSlot::default(),
                SavedSlot {
                    tabs: vec![slot_tab("/c1"), slot_tab("/c2")],
                    active_tab: 5,
                },
            ],
            active_workspace: 2,
            ..Default::default()
        };
        let ws = ws.normalize();
        assert_eq!(ws.workspaces.len(), WORKSPACE_SLOTS);
        assert_eq!(ws.active_workspace, 2);
        // Active tab index clamped, legacy fields mirror the active slot.
        assert_eq!(ws.workspaces[2].active_tab, 1);
        assert_eq!(ws.tabs, ws.workspaces[2].tabs);
        assert_eq!(ws.active_tab, 1);
        save_workspace(&path, &ws).unwrap();
        assert_eq!(load_workspace(&path), Some(ws.clone()));

        // An active slot with no tabs falls back to the first non-empty slot.
        let mut fallback = ws.clone();
        fallback.workspaces[2].tabs.clear();
        let n = fallback.normalize();
        assert_eq!(n.active_workspace, 0);
        // An all-empty workspace is considered empty.
        let empty = SavedWorkspace {
            workspaces: vec![SavedSlot::default(); 3],
            active_workspace: 2,
            ..Default::default()
        };
        assert!(empty.normalize().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loading_drops_invalid_tabs_and_fixes_active_tab() {
        let dir = std::env::temp_dir().join(format!("hivefield-ws3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = workspace_path(&dir, Path::new("/p"));
        let mut ws = sample();
        ws.tabs.push(SavedTab {
            layout: Some(SavedLayout::Leaf(9)),
            active: 0,
            panes: vec![None],
            name: None,
        });
        ws.active_tab = 99;
        save_workspace(&path, &ws).unwrap();
        let loaded = load_workspace(&path).unwrap();
        assert_eq!(loaded.tabs.len(), 2);
        assert_eq!(loaded.active_tab, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_projects_sort_by_last_opened_and_recover_legacy_cwd() {
        let dir = std::env::temp_dir().join(format!("hivefield-ws-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("project-a");
        let b = dir.join("project-b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let ws = |cwd: Option<&str>, opened: u64| SavedWorkspace {
            cwd: cwd.map(str::to_string),
            last_opened: opened,
            ..sample()
        };
        save_workspace(
            &workspace_path(&dir, &a),
            &ws(Some(a.to_str().unwrap()), 100),
        )
        .unwrap();
        save_workspace(
            &workspace_path(&dir, &b),
            &ws(Some(b.to_str().unwrap()), 200),
        )
        .unwrap();
        let recent = list_recent(&dir);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].cwd, b.to_str().unwrap());
        assert_eq!(recent[0].last_opened, 200);
        assert!(recent[0].exists);
        assert_eq!(recent[1].cwd, a.to_str().unwrap());
        // A legacy file without cwd recovers the directory matching its filename key.
        let mut legacy = ws(None, 50);
        legacy.tabs[0].panes = vec![
            Some(dir.join("project-a/sub").to_string_lossy().into_owned()),
            None,
        ];
        save_workspace(&workspace_path(&dir, &a), &legacy).unwrap();
        let recent = list_recent(&dir);
        assert_eq!(
            recent
                .iter()
                .find(|p| p.cwd == a.to_str().unwrap())
                .unwrap()
                .last_opened,
            50
        );
        // Missing directories stay listed but are flagged.
        std::fs::remove_dir_all(&b).unwrap();
        assert!(
            !list_recent(&dir)
                .iter()
                .find(|p| p.cwd == b.to_str().unwrap())
                .unwrap()
                .exists
        );
        // Forgetting removes the workspace file and the recent entry.
        remove_workspace(&dir, &a).unwrap();
        assert!(list_recent(&dir)
            .iter()
            .all(|p| p.cwd != a.to_str().unwrap()));
        remove_workspace(&dir, &a).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
