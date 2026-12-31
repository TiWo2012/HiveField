//! Compact lane assignment for the git panel's commit history graph.
//!
//! Commits arrive newest first. Each commit is assigned a lane; its first
//! parent continues in that lane and merge parents fan out into free lanes.
//! Shared parents collapse back onto the first lane that reaches them.

use std::collections::HashMap;

use crate::gitinfo::GitCommit;

pub const GRAPH_COLORS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub lane: usize,
    pub color: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphEdge {
    pub from_row: usize,
    pub from_lane: usize,
    pub to_row: usize,
    pub to_lane: usize,
    pub color: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphLayout {
    /// One entry per commit, in the same order as the input (duplicates are
    /// skipped, so use `by_hash` to look up a commit's row).
    pub rows: Vec<(String, GraphRow)>,
    pub by_hash: HashMap<String, (usize, GraphRow)>,
    pub edges: Vec<GraphEdge>,
    pub lane_count: usize,
}

pub fn layout(commits: &[GitCommit]) -> GraphLayout {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows: Vec<(String, GraphRow)> = Vec::new();
    let mut by_hash: HashMap<String, (usize, GraphRow)> = HashMap::new();

    for commit in commits {
        if commit.hash.is_empty() || by_hash.contains_key(&commit.hash) {
            continue;
        }
        let mut lane = lanes
            .iter()
            .position(|h| h.as_deref() == Some(commit.hash.as_str()));
        if lane.is_none() {
            lane = lanes.iter().position(Option::is_none);
        }
        let lane = lane.unwrap_or_else(|| {
            lanes.push(None);
            lanes.len() - 1
        });

        // If another lane was also waiting for this commit (two branches just
        // merged into it), collapse it so the drawing converges.
        for (i, slot) in lanes.iter_mut().enumerate() {
            if i != lane && slot.as_deref() == Some(commit.hash.as_str()) {
                *slot = None;
            }
        }

        let row = GraphRow {
            lane,
            color: lane % GRAPH_COLORS,
        };
        let index = rows.len();
        rows.push((commit.hash.clone(), row));
        by_hash.insert(commit.hash.clone(), (index, row));

        let mut parents = commit.parents.iter();
        lanes[lane] = parents.next().cloned();
        for parent in parents {
            if parent.is_empty() || lanes.iter().any(|h| h.as_deref() == Some(parent.as_str())) {
                continue;
            }
            let free = match lanes.iter().position(Option::is_none) {
                Some(free) => free,
                None => {
                    lanes.push(None);
                    lanes.len() - 1
                }
            };
            lanes[free] = Some(parent.clone());
        }
    }

    let lane_count = rows
        .iter()
        .map(|(_, row)| row.lane + 1)
        .max()
        .unwrap_or(1)
        .max(1);
    let mut edges = Vec::new();
    let commits_by_hash: HashMap<&str, &GitCommit> =
        commits.iter().map(|c| (c.hash.as_str(), c)).collect();
    for (from_row, (hash, row)) in rows.iter().enumerate() {
        let Some(commit) = commits_by_hash.get(hash.as_str()) else {
            continue;
        };
        for parent_hash in &commit.parents {
            let Some((to_row, parent)) = by_hash.get(parent_hash) else {
                continue;
            };
            edges.push(GraphEdge {
                from_row,
                from_lane: row.lane,
                to_row: *to_row,
                to_lane: parent.lane,
                color: row.color,
            });
        }
    }

    GraphLayout {
        rows,
        by_hash,
        edges,
        lane_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str, parents: &[&str]) -> GitCommit {
        GitCommit {
            hash: hash.to_string(),
            short_hash: hash.chars().take(7).collect(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author: String::new(),
            email: String::new(),
            time: 0,
            subject: String::new(),
            refs: Vec::new(),
        }
    }

    #[test]
    fn linear_history_stays_in_one_lane() {
        let l = layout(&[commit("c", &["b"]), commit("b", &["a"]), commit("a", &[])]);
        assert_eq!(
            l.rows.iter().map(|(_, r)| r.lane).collect::<Vec<_>>(),
            vec![0, 0, 0]
        );
        assert_eq!(l.lane_count, 1);
        assert_eq!(l.edges.len(), 2);
        assert_eq!(
            (
                l.edges[0].from_row,
                l.edges[0].from_lane,
                l.edges[0].to_row,
                l.edges[0].to_lane
            ),
            (0, 0, 1, 0)
        );
    }

    #[test]
    fn branches_use_separate_lanes_and_merge_edges_converge() {
        let l = layout(&[
            commit("merge", &["b", "c"]),
            commit("b", &["base"]),
            commit("c", &["base"]),
            commit("base", &[]),
        ]);
        assert_eq!(l.by_hash["merge"].1.lane, 0);
        assert_eq!(l.by_hash["b"].1.lane, 0);
        assert_eq!(l.by_hash["c"].1.lane, 1);
        assert_eq!(l.by_hash["base"].1.lane, 0);
        assert_eq!(l.lane_count, 2);
        assert_eq!(l.edges.len(), 4);
        assert!(l.edges.iter().any(|e| e.from_lane == 0 && e.to_lane == 1));
        assert_eq!(l.by_hash["c"].1.color, 1 % GRAPH_COLORS);
    }

    #[test]
    fn disconnected_roots_reuse_a_freed_lane() {
        let l = layout(&[commit("a", &[]), commit("b", &[])]);
        assert_eq!(l.by_hash["a"].1.lane, 0);
        assert_eq!(l.by_hash["b"].1.lane, 0);
        assert_eq!(l.lane_count, 1);
        assert!(l.edges.is_empty());
    }

    #[test]
    fn missing_parents_are_not_connected_and_duplicates_are_skipped() {
        let l = layout(&[commit("tip", &["missing"]), commit("tip", &["missing"])]);
        assert_eq!(l.rows.len(), 1);
        assert!(l.edges.is_empty());
        assert_eq!(l.lane_count, 1);
    }

    #[test]
    fn empty_history_is_one_lane() {
        let l = layout(&[]);
        assert!(l.rows.is_empty());
        assert!(l.edges.is_empty());
        assert_eq!(l.lane_count, 1);
    }
}
