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
    Split { axis: SavedAxis, ratio: f32, first: Box<SavedLayout>, second: Box<SavedLayout> },
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedTab {
    pub layout: Option<SavedLayout>,
    /// Index into `panes`.
    pub active: usize,
    /// Working directory for each pane (None = launch dir).
    pub panes: Vec<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedWorkspace {
    pub tabs: Vec<SavedTab>,
    pub active_tab: usize,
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
            SavedLayout::Split { axis, ratio, first, second } => {
                let first = first.validated(pane_count);
                let second = second.validated(pane_count);
                match (first, second) {
                    (Some(f), Some(s)) => Some(SavedLayout::Split {
                        axis: *axis,
                        ratio: if ratio.is_finite() { ratio.clamp(0.1, 0.9) } else { 0.5 },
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
        let Some(layout) = &self.layout else { return false };
        let leaves = layout.leaves();
        if leaves.is_empty() || self.panes.is_empty() {
            return false;
        }
        let mut seen = std::collections::HashSet::new();
        leaves.iter().all(|i| *i < self.panes.len() && seen.insert(*i))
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
    config_dir.join(format!("native-workspace-{}.json", workspace_key(launch_dir)))
}

pub fn load_workspace(path: &Path) -> Option<SavedWorkspace> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return None,
    };
    match serde_json::from_str::<SavedWorkspace>(&text) {
        Ok(mut ws) => {
            ws.tabs.retain(|t| t.is_valid());
            if ws.tabs.is_empty() {
                return None;
            }
            ws.active_tab = ws.active_tab.min(ws.tabs.len() - 1);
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
                },
                SavedTab { layout: Some(SavedLayout::Leaf(0)), active: 0, panes: vec![None] },
            ],
            active_tab: 1,
        }
    }

    #[test]
    fn roundtrips_through_disk() {
        let dir = std::env::temp_dir().join(format!("hivefield-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = workspace_path(&dir, Path::new("/projects/demo"));
        let ws = sample();
        save_workspace(&path, &ws).unwrap();
        assert_eq!(load_workspace(&path), Some(ws));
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
        assert!(workspace_key(Path::new("/projects/one")).chars().all(|c| c.is_ascii_hexdigit()));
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
        let nan = SavedLayout::Split { axis: SavedAxis::Vertical, ratio: f32::NAN, first: Box::new(SavedLayout::Leaf(0)), second: Box::new(SavedLayout::Leaf(1)) };
        match nan.validated(2).unwrap() {
            SavedLayout::Split { ratio, .. } => assert_eq!(ratio, 0.5),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(SavedLayout::Leaf(3).validated(2), None);
    }

    #[test]
    fn loading_drops_invalid_tabs_and_fixes_active_tab() {
        let dir = std::env::temp_dir().join(format!("hivefield-ws3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = workspace_path(&dir, Path::new("/p"));
        let mut ws = sample();
        ws.tabs.push(SavedTab { layout: Some(SavedLayout::Leaf(9)), active: 0, panes: vec![None] });
        ws.active_tab = 99;
        save_workspace(&path, &ws).unwrap();
        let loaded = load_workspace(&path).unwrap();
        assert_eq!(loaded.tabs.len(), 2);
        assert_eq!(loaded.active_tab, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
