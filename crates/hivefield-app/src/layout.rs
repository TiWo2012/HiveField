//! Pane split tree: pure geometry and tree operations (no windowing).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

pub type PaneId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Children sit side by side (vertical divider, split "right").
    Horizontal,
    /// Children stack (horizontal divider, split "down").
    Vertical,
}

pub const DIVIDER: f32 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Leaf(PaneId),
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}

impl Layout {
    pub fn leaf(id: PaneId) -> Self {
        Layout::Leaf(id)
    }

    pub fn contains(&self, id: PaneId) -> bool {
        match self {
            Layout::Leaf(p) => *p == id,
            Layout::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    #[allow(dead_code)]
    pub fn first(&self) -> PaneId {
        match self {
            Layout::Leaf(p) => *p,
            Layout::Split { first, .. } => first.first(),
        }
    }

    pub fn panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<PaneId>) {
        match self {
            Layout::Leaf(p) => out.push(*p),
            Layout::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    /// Split the leaf `target`, placing `new` after it along `axis`.
    pub fn split(&mut self, target: PaneId, new: PaneId, axis: Axis) -> bool {
        match self {
            Layout::Leaf(p) if *p == target => {
                let old = Layout::Leaf(*p);
                *self = Layout::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(old),
                    second: Box::new(Layout::Leaf(new)),
                };
                true
            }
            Layout::Leaf(_) => false,
            Layout::Split { first, second, .. } => {
                first.split(target, new, axis) || second.split(target, new, axis)
            }
        }
    }

    /// Split the leaf `target` along `axis`, placing `new` before or after
    /// it. Used when dropping an agent on a pane edge (left/above = before).
    pub fn split_side(&mut self, target: PaneId, new: PaneId, axis: Axis, before: bool) -> bool {
        match self {
            Layout::Leaf(p) if *p == target => {
                let old = Layout::Leaf(*p);
                let (first, second) = if before {
                    (Box::new(Layout::Leaf(new)), Box::new(old))
                } else {
                    (Box::new(old), Box::new(Layout::Leaf(new)))
                };
                *self = Layout::Split {
                    axis,
                    ratio: 0.5,
                    first,
                    second,
                };
                true
            }
            Layout::Leaf(_) => false,
            Layout::Split { first, second, .. } => {
                first.split_side(target, new, axis, before)
                    || second.split_side(target, new, axis, before)
            }
        }
    }

    /// Merge `other` into this tree by splitting the leaf `target` along
    /// `axis`, with `other` placed after the target. Used when dragging a tab
    /// into a pane to turn it into a split.
    pub fn merge_split(&mut self, target: PaneId, other: Layout, axis: Axis, ratio: f32) -> bool {
        match self {
            Layout::Leaf(p) if *p == target => {
                let old = Layout::Leaf(*p);
                *self = Layout::Split {
                    axis,
                    ratio: ratio.clamp(0.1, 0.9),
                    first: Box::new(old),
                    second: Box::new(other),
                };
                true
            }
            Layout::Leaf(_) => false,
            Layout::Split { first, second, .. } => {
                first.merge_split(target, other.clone(), axis, ratio)
                    || second.merge_split(target, other, axis, ratio)
            }
        }
    }

    /// Remove a leaf, collapsing its parent split. Returns `None` when the
    /// tree becomes empty (the removed leaf was the last pane).
    pub fn remove(mut self, target: PaneId) -> Option<Layout> {
        if !self.contains(target) {
            return Some(self);
        }
        match &mut self {
            Layout::Leaf(_) => None,
            Layout::Split { first, second, .. } => {
                let first_has = first.contains(target);
                let second_has = second.contains(target);
                if first_has && !second_has {
                    let taken = std::mem::replace(first.as_mut(), Layout::Leaf(0));
                    match taken.remove(target) {
                        Some(rest) => {
                            **first = rest;
                            Some(self)
                        }
                        None => Some(*second.clone()),
                    }
                } else if second_has && !first_has {
                    let taken = std::mem::replace(second.as_mut(), Layout::Leaf(0));
                    match taken.remove(target) {
                        Some(rest) => {
                            **second = rest;
                            Some(self)
                        }
                        None => Some(*first.clone()),
                    }
                } else {
                    // Target is a pane id that only appears once; this branch
                    // is unreachable for well-formed trees.
                    Some(self)
                }
            }
        }
    }

    /// Number of equally-sized cells this subtree spans along `axis`.
    /// Splits on the same axis add their spans; perpendicular splits share
    /// the larger span of their children.
    fn axis_span(&self, axis: Axis) -> usize {
        match self {
            Layout::Leaf(_) => 1,
            Layout::Split {
                axis: split_axis,
                first,
                second,
                ..
            } => {
                let a = first.axis_span(axis);
                let b = second.axis_span(axis);
                if *split_axis == axis {
                    a + b
                } else {
                    a.max(b)
                }
            }
        }
    }

    /// Rescale every split so sibling subtrees get space proportional to the
    /// number of panes they contain along the split axis. This makes panes
    /// share equal widths/heights wherever the topology allows (e.g. three
    /// panes split successively to the right become three equal columns).
    pub fn balance(&mut self) {
        match self {
            Layout::Leaf(_) => {}
            Layout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let a = first.axis_span(*axis).max(1) as f32;
                let b = second.axis_span(*axis).max(1) as f32;
                *ratio = (a / (a + b)).clamp(0.05, 0.95);
                first.balance();
                second.balance();
            }
        }
    }

    /// Compute the pixel rectangle of every pane inside `area`.
    pub fn rects(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        let mut out = Vec::new();
        self.rects_into(area, &mut out);
        out
    }

    fn rects_into(&self, area: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            Layout::Leaf(p) => out.push((*p, area)),
            Layout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let ratio = ratio.clamp(0.05, 0.95);
                match axis {
                    Axis::Horizontal => {
                        let avail = (area.w - DIVIDER).max(0.0);
                        let fw = (avail * ratio).round();
                        first.rects_into(Rect::new(area.x, area.y, fw, area.h), out);
                        second.rects_into(
                            Rect::new(area.x + fw + DIVIDER, area.y, avail - fw, area.h),
                            out,
                        );
                    }
                    Axis::Vertical => {
                        let avail = (area.h - DIVIDER).max(0.0);
                        let fh = (avail * ratio).round();
                        first.rects_into(Rect::new(area.x, area.y, area.w, fh), out);
                        second.rects_into(
                            Rect::new(area.x, area.y + fh + DIVIDER, area.w, avail - fh),
                            out,
                        );
                    }
                }
            }
        }
    }

    /// Find the divider under `(x, y)`. Returns the path to the split (a
    /// sequence of `false` = first child / `true` = second child) and its
    /// axis.
    pub fn divider_at(&self, area: Rect, x: f32, y: f32) -> Option<(Vec<bool>, Axis)> {
        match self {
            Layout::Leaf(_) => None,
            Layout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let ratio = ratio.clamp(0.05, 0.95);
                match axis {
                    Axis::Horizontal => {
                        let avail = (area.w - DIVIDER).max(0.0);
                        let fw = (avail * ratio).round();
                        let dx = area.x + fw;
                        if x >= dx - 1.0
                            && x <= dx + DIVIDER + 1.0
                            && y >= area.y
                            && y <= area.y + area.h
                        {
                            return Some((Vec::new(), *axis));
                        }
                        let first_area = Rect::new(area.x, area.y, fw, area.h);
                        let second_area =
                            Rect::new(area.x + fw + DIVIDER, area.y, avail - fw, area.h);
                        if let Some((mut path, a)) = first.divider_at(first_area, x, y) {
                            path.insert(0, false);
                            return Some((path, a));
                        }
                        if let Some((mut path, a)) = second.divider_at(second_area, x, y) {
                            path.insert(0, true);
                            return Some((path, a));
                        }
                    }
                    Axis::Vertical => {
                        let avail = (area.h - DIVIDER).max(0.0);
                        let fh = (avail * ratio).round();
                        let dy = area.y + fh;
                        if y >= dy - 1.0
                            && y <= dy + DIVIDER + 1.0
                            && x >= area.x
                            && x <= area.x + area.w
                        {
                            return Some((Vec::new(), *axis));
                        }
                        let first_area = Rect::new(area.x, area.y, area.w, fh);
                        let second_area =
                            Rect::new(area.x, area.y + fh + DIVIDER, area.w, avail - fh);
                        if let Some((mut path, a)) = first.divider_at(first_area, x, y) {
                            path.insert(0, false);
                            return Some((path, a));
                        }
                        if let Some((mut path, a)) = second.divider_at(second_area, x, y) {
                            path.insert(0, true);
                            return Some((path, a));
                        }
                    }
                }
                None
            }
        }
    }

    /// All dividers with their pixel rectangles (for drawing).
    pub fn dividers(&self, area: Rect) -> Vec<(Rect, Axis)> {
        let mut out = Vec::new();
        self.dividers_into(area, &mut out);
        out
    }

    fn dividers_into(&self, area: Rect, out: &mut Vec<(Rect, Axis)>) {
        match self {
            Layout::Leaf(_) => {}
            Layout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let ratio = ratio.clamp(0.05, 0.95);
                match axis {
                    Axis::Horizontal => {
                        let avail = (area.w - DIVIDER).max(0.0);
                        let fw = (avail * ratio).round();
                        out.push((Rect::new(area.x + fw, area.y, DIVIDER, area.h), *axis));
                        first.dividers_into(Rect::new(area.x, area.y, fw, area.h), out);
                        second.dividers_into(
                            Rect::new(area.x + fw + DIVIDER, area.y, avail - fw, area.h),
                            out,
                        );
                    }
                    Axis::Vertical => {
                        let avail = (area.h - DIVIDER).max(0.0);
                        let fh = (avail * ratio).round();
                        out.push((Rect::new(area.x, area.y + fh, area.w, DIVIDER), *axis));
                        first.dividers_into(Rect::new(area.x, area.y, area.w, fh), out);
                        second.dividers_into(
                            Rect::new(area.x, area.y + fh + DIVIDER, area.w, avail - fh),
                            out,
                        );
                    }
                }
            }
        }
    }

    /// Update the ratio of the split at `path` so its divider sits at the
    /// pointer position along the split's axis, within `area`.
    pub fn drag_divider(
        &mut self,
        area: Rect,
        path: &[bool],
        pointer_x: f32,
        pointer_y: f32,
    ) -> bool {
        match self {
            Layout::Leaf(_) => false,
            Layout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                if path.is_empty() {
                    match axis {
                        Axis::Horizontal => {
                            let avail = (area.w - DIVIDER).max(0.0);
                            if avail <= 0.0 {
                                return false;
                            }
                            *ratio = ((pointer_x - area.x - DIVIDER / 2.0) / avail).clamp(0.1, 0.9);
                        }
                        Axis::Vertical => {
                            let avail = (area.h - DIVIDER).max(0.0);
                            if avail <= 0.0 {
                                return false;
                            }
                            *ratio = ((pointer_y - area.y - DIVIDER / 2.0) / avail).clamp(0.1, 0.9);
                        }
                    }
                    return true;
                }
                let r = ratio.clamp(0.05, 0.95);
                let (child_area, child) = match (axis, path[0]) {
                    (Axis::Horizontal, false) => {
                        let avail = (area.w - DIVIDER).max(0.0);
                        let fw = (avail * r).round();
                        (Rect::new(area.x, area.y, fw, area.h), first.as_mut())
                    }
                    (Axis::Horizontal, true) => {
                        let avail = (area.w - DIVIDER).max(0.0);
                        let fw = (avail * r).round();
                        (
                            Rect::new(area.x + fw + DIVIDER, area.y, avail - fw, area.h),
                            second.as_mut(),
                        )
                    }
                    (Axis::Vertical, false) => {
                        let avail = (area.h - DIVIDER).max(0.0);
                        let fh = (avail * r).round();
                        (Rect::new(area.x, area.y, area.w, fh), first.as_mut())
                    }
                    (Axis::Vertical, true) => {
                        let avail = (area.h - DIVIDER).max(0.0);
                        let fh = (avail * r).round();
                        (
                            Rect::new(area.x, area.y + fh + DIVIDER, area.w, avail - fh),
                            second.as_mut(),
                        )
                    }
                };
                child.drag_divider(child_area, &path[1..], pointer_x, pointer_y)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub layout: Layout,
    pub active: PaneId,
    /// User-assigned tab name (overrides shell/OSC titles when set).
    pub name: Option<String>,
    /// Pane temporarily zoomed to fill the whole content area. Transient:
    /// the underlying split tree stays intact and is restored by toggling
    /// again (or by any structural layout change).
    pub maximized: Option<PaneId>,
}

impl Tab {
    pub fn new(id: PaneId) -> Self {
        Self {
            layout: Layout::leaf(id),
            active: id,
            name: None,
            maximized: None,
        }
    }

    /// True when some pane in this tab is currently maximized.
    pub fn has_maximized(&self) -> bool {
        self.maximized.is_some_and(|id| self.layout.contains(id))
    }

    /// True when `pane` is the maximized pane.
    pub fn is_maximized(&self, pane: PaneId) -> bool {
        self.maximized == Some(pane) && self.layout.contains(pane)
    }

    /// Maximize `pane` to fill the tab, or restore the split layout when it is
    /// already the maximized pane. Makes `pane` the active pane.
    pub fn toggle_maximize(&mut self, pane: PaneId) -> bool {
        if !self.layout.contains(pane) {
            return false;
        }
        self.active = pane;
        self.maximized = if self.is_maximized(pane) {
            None
        } else {
            Some(pane)
        };
        true
    }

    /// Drop any maximize state without touching the split tree.
    pub fn clear_maximize(&mut self) {
        self.maximized = None;
    }

    /// Pane rectangles to draw/hit-test: only the maximized pane at full area
    /// while zoomed, otherwise the normal split layout.
    pub fn visible_rects(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        if self.has_maximized() {
            return vec![(self.maximized.unwrap(), area)];
        }
        self.layout.rects(area)
    }

    /// Dividers to draw/hit-test; none while a pane is maximized.
    pub fn visible_dividers(&self, area: Rect) -> Vec<(Rect, Axis)> {
        if self.has_maximized() {
            Vec::new()
        } else {
            self.layout.dividers(area)
        }
    }

    /// Split the active pane; the new pane becomes active. When
    /// `auto_balance` is set the layout is rebalanced so every pane keeps an
    /// equal share of the available space.
    pub fn split_active(&mut self, new_pane: PaneId, axis: Axis, auto_balance: bool) -> bool {
        let ok = self.layout.split(self.active, new_pane, axis);
        if ok {
            self.maximized = None;
            if auto_balance {
                self.layout.balance();
            }
            self.active = new_pane;
        }
        ok
    }

    /// Remove a pane. Returns `false` when it was the last pane (caller
    /// closes the tab); otherwise picks a neighbour as the new active pane.
    /// When `auto_balance` is set the remaining splits are rebalanced.
    pub fn remove_pane(&mut self, pane: PaneId, auto_balance: bool) -> bool {
        if !self.layout.contains(pane) {
            return true;
        }
        let panes = self.layout.panes();
        let Some(layout) = self.layout.clone().remove(pane) else {
            return false;
        };
        self.layout = layout;
        if self.maximized == Some(pane) || !self.has_maximized() {
            self.maximized = None;
        }
        if auto_balance {
            self.layout.balance();
        }
        if self.active == pane {
            let remaining = self.layout.panes();
            let idx = panes.iter().position(|p| *p == pane).unwrap_or(0);
            let next = remaining
                .get(idx.saturating_sub(1))
                .or_else(|| remaining.first())
                .copied();
            if let Some(p) = next {
                self.active = p;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0.0, 0.0, 100.0, 80.0);

    #[test]
    fn single_leaf_fills_area() {
        let l = Layout::leaf(1);
        assert_eq!(l.rects(AREA), vec![(1, AREA)]);
        assert!(l.dividers(AREA).is_empty());
        assert_eq!(l.panes(), vec![1]);
    }

    #[test]
    fn horizontal_split_divides_width_with_divider_gap() {
        let mut l = Layout::leaf(1);
        assert!(l.split(1, 2, Axis::Horizontal));
        let rects = l.rects(AREA);
        assert_eq!(rects.len(), 2);
        // avail = 96, half = 48.
        assert_eq!(rects[0], (1, Rect::new(0.0, 0.0, 48.0, 80.0)));
        assert_eq!(rects[1], (2, Rect::new(52.0, 0.0, 48.0, 80.0)));
        assert_eq!(
            l.dividers(AREA),
            vec![(Rect::new(48.0, 0.0, 4.0, 80.0), Axis::Horizontal)]
        );
    }

    #[test]
    fn vertical_split_divides_height() {
        let mut l = Layout::leaf(1);
        l.split(1, 2, Axis::Vertical);
        let rects = l.rects(AREA);
        assert_eq!(rects[0], (1, Rect::new(0.0, 0.0, 100.0, 38.0)));
        assert_eq!(rects[1], (2, Rect::new(0.0, 42.0, 100.0, 38.0)));
    }

    #[test]
    fn nested_splits_keep_geometry_consistent() {
        let mut l = Layout::leaf(1);
        assert!(l.split(1, 2, Axis::Horizontal));
        assert!(l.split(2, 3, Axis::Vertical));
        assert!(!l.split(99, 4, Axis::Horizontal));
        let rects = l.rects(AREA);
        assert_eq!(rects.len(), 3);
        // Pane 1 keeps the left half; pane 2 is top-right, pane 3 bottom-right.
        assert_eq!(rects[0], (1, Rect::new(0.0, 0.0, 48.0, 80.0)));
        assert_eq!(rects[1], (2, Rect::new(52.0, 0.0, 48.0, 38.0)));
        assert_eq!(rects[2], (3, Rect::new(52.0, 42.0, 48.0, 38.0)));
    }

    #[test]
    fn remove_collapses_parent_and_last_returns_none() {
        let mut l = Layout::leaf(1);
        l.split(1, 2, Axis::Horizontal);
        l.split(2, 3, Axis::Vertical);
        let l = l.remove(3).unwrap();
        assert_eq!(l.panes(), vec![1, 2]);
        assert_eq!(l.rects(AREA).len(), 2);
        let l = l.remove(2).unwrap();
        assert_eq!(l, Layout::leaf(1));
        assert!(l.remove(1).is_none());
        // Removing an absent pane is a no-op.
        let l = Layout::leaf(5);
        assert_eq!(l.clone().remove(9), Some(l));
    }

    #[test]
    fn divider_hit_testing_finds_nested_dividers() {
        let mut l = Layout::leaf(1);
        l.split(1, 2, Axis::Horizontal);
        l.split(2, 3, Axis::Vertical);
        // Outer vertical divider at x = 48..52.
        assert_eq!(
            l.divider_at(AREA, 50.0, 10.0),
            Some((vec![], Axis::Horizontal))
        );
        // Inner horizontal divider in the right half at y = 38..42.
        assert_eq!(
            l.divider_at(AREA, 70.0, 40.0),
            Some((vec![true], Axis::Vertical))
        );
        assert_eq!(l.divider_at(AREA, 10.0, 40.0), None);
        assert_eq!(Layout::leaf(1).divider_at(AREA, 10.0, 10.0), None);
    }

    #[test]
    fn dragging_dividers_updates_ratios_and_clamps() {
        let mut l = Layout::leaf(1);
        l.split(1, 2, Axis::Horizontal);
        l.split(2, 3, Axis::Vertical);
        // Drag outer divider to x = 30 -> (30 - 2) / 96 = 0.2917.
        assert!(l.drag_divider(AREA, &[], 30.0, 0.0));
        let rects = l.rects(AREA);
        assert!((rects[0].1.w - 28.0).abs() <= 1.0, "{rects:?}");
        let outer = &rects[0].1.w;
        // Clamp near extremes.
        l.drag_divider(AREA, &[], -1000.0, 0.0);
        assert!((l.rects(AREA)[0].1.w - 9.6).abs() <= 1.0);
        l.drag_divider(AREA, &[], 100000.0, 0.0);
        assert!((l.rects(AREA)[0].1.w - 86.4).abs() <= 1.0);
        let split = l.rects(AREA);
        assert_eq!(split[1].1.x, 100.0 - split[1].1.w);
        assert_eq!(split[1].1.x, split[0].1.w + DIVIDER);
        let _ = outer;
        // Reset outer, then drag inner divider (path [true]).
        l.drag_divider(AREA, &[], 50.0, 0.0);
        assert!(l.drag_divider(AREA, &[true], 70.0, 60.0));
        let rects = l.rects(AREA);
        let h1 = rects[1].1.h;
        let h2 = rects[2].1.h;
        // Right half spans y 0..80: avail 76, ratio = (60 - 0 - 2)/76 = 0.763.
        assert!((h1 / (h1 + h2) - 0.763).abs() < 0.02, "{rects:?}");
        assert!(
            (rects[2].1.y - (rects[1].1.y + h1 + DIVIDER)).abs() < 0.01,
            "{rects:?}"
        );
        assert_eq!(h1 + h2, 76.0);
        // Bad path is ignored.
        assert!(!l.drag_divider(AREA, &[false, true, true], 10.0, 10.0));
    }

    #[test]
    fn tab_split_and_remove_pick_sensible_active_pane() {
        let mut tab = Tab::new(1);
        assert!(tab.split_active(2, Axis::Horizontal, true));
        assert_eq!(tab.active, 2);
        assert!(tab.split_active(3, Axis::Vertical, true));
        assert_eq!(tab.active, 3);
        // Removing the active pane activates a neighbour, not the removed id.
        assert!(tab.remove_pane(3, true));
        assert_ne!(tab.active, 3);
        assert!(tab.layout.contains(tab.active));
        assert!(tab.remove_pane(2, true));
        assert_eq!(tab.active, 1);
        // Removing the last pane tells the caller to close the tab.
        assert!(!tab.remove_pane(1, true));
        // Removing an unknown pane is a no-op.
        let mut tab = Tab::new(7);
        assert!(tab.remove_pane(42, true));
        assert_eq!(tab.active, 7);
    }

    #[test]
    fn degenerate_areas_do_not_panic() {
        let mut l = Layout::leaf(1);
        l.split(1, 2, Axis::Horizontal);
        let tiny = Rect::new(0.0, 0.0, 1.0, 1.0);
        let rects = l.rects(tiny);
        assert_eq!(rects.len(), 2);
        l.drag_divider(tiny, &[], 0.0, 0.0);
        let _ = l.dividers(Rect::new(0.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn balance_equalizes_same_axis_columns_and_rows() {
        let mut l = Layout::leaf(1);
        l.split(1, 2, Axis::Horizontal);
        l.split(2, 3, Axis::Horizontal);
        l.balance();
        let rects = l.rects(AREA);
        let widths: Vec<f32> = rects.iter().map(|(_, r)| r.w).collect();
        let max = widths.iter().cloned().fold(f32::MIN, f32::max);
        let min = widths.iter().cloned().fold(f32::MAX, f32::min);
        assert!(max - min <= 2.0, "columns should be equal: {rects:?}");

        let mut v = Layout::leaf(1);
        v.split(1, 2, Axis::Vertical);
        v.split(2, 3, Axis::Vertical);
        v.balance();
        let rects = v.rects(AREA);
        let heights: Vec<f32> = rects.iter().map(|(_, r)| r.h).collect();
        let max = heights.iter().cloned().fold(f32::MIN, f32::max);
        let min = heights.iter().cloned().fold(f32::MAX, f32::min);
        assert!(max - min <= 2.0, "rows should be equal: {rects:?}");
    }

    #[test]
    fn balance_keeps_mixed_topology_and_equalizes_each_split() {
        let mut l = Layout::leaf(1);
        l.split(1, 2, Axis::Horizontal);
        l.split(2, 3, Axis::Vertical);
        if let Layout::Split { ratio, .. } = &mut l {
            *ratio = 0.8;
        }
        l.balance();
        let rects = l.rects(AREA);
        assert_eq!(rects[0].1.w, rects[1].1.w);
        assert_eq!(rects[1].1.h, rects[2].1.h);
    }

    #[test]
    fn tab_splits_and_closes_rebalance_automatically() {
        let mut tab = Tab::new(1);
        assert!(tab.split_active(2, Axis::Horizontal, true));
        assert!(tab.split_active(3, Axis::Horizontal, true));
        let rects = tab.layout.rects(AREA);
        let widths: Vec<f32> = rects.iter().map(|(_, r)| r.w).collect();
        assert!(
            widths.iter().cloned().fold(f32::MIN, f32::max)
                - widths.iter().cloned().fold(f32::MAX, f32::min)
                <= 2.0,
            "{rects:?}"
        );
        // Removing a pane rebalances the remaining split.
        assert!(tab.remove_pane(3, true));
        let rects = tab.layout.rects(AREA);
        assert_eq!(rects[0].1.w, rects[1].1.w);
        // A dragged ratio is reset by the next split.
        let mut tab2 = Tab::new(1);
        tab2.layout.split(1, 2, Axis::Vertical);
        if let Layout::Split { ratio, .. } = &mut tab2.layout {
            *ratio = 0.2;
        }
        assert!(tab2.split_active(3, Axis::Horizontal, true));
        let rects = tab2.layout.rects(AREA);
        assert_eq!(rects[0].1.h, rects[1].1.h);
    }

    #[test]
    fn tab_without_auto_balance_keeps_existing_ratios() {
        let mut tab = Tab::new(1);
        assert!(tab.split_active(2, Axis::Horizontal, false));
        if let Layout::Split { ratio, .. } = &mut tab.layout {
            *ratio = 0.25;
        }
        assert!(tab.split_active(3, Axis::Horizontal, false));
        let rects = tab.layout.rects(AREA);
        assert!(
            rects[0].1.w < 30.0,
            "outer ratio must not be balanced: {rects:?}"
        );
        assert!((rects[1].1.w - rects[2].1.w).abs() <= 1.0, "{rects:?}");
        // Removing a pane leaves the outer split ratio alone too.
        assert!(tab.remove_pane(3, false));
        let rects = tab.layout.rects(AREA);
        assert!(rects[0].1.w < 30.0, "removal must not rebalance: {rects:?}");
        assert!(rects[1].1.w > 60.0, "{rects:?}");
        // Automatic balancing restores equal shares when enabled.
        let mut balanced = Tab::new(1);
        assert!(balanced.split_active(2, Axis::Horizontal, true));
        if let Layout::Split { ratio, .. } = &mut balanced.layout {
            *ratio = 0.25;
        }
        assert!(balanced.split_active(3, Axis::Horizontal, true));
        let widths: Vec<f32> = balanced
            .layout
            .rects(AREA)
            .iter()
            .map(|(_, r)| r.w)
            .collect();
        let max = widths.iter().cloned().fold(f32::MIN, f32::max);
        let min = widths.iter().cloned().fold(f32::MAX, f32::min);
        assert!(max - min <= 2.0, "{widths:?}");
    }

    #[test]
    fn split_side_places_new_pane_before_or_after_the_target() {
        let mut l = Layout::leaf(1);
        assert!(l.split_side(1, 2, Axis::Horizontal, true));
        let rects = l.rects(Rect::new(0.0, 0.0, 100.0, 40.0));
        assert_eq!(rects[0].0, 2, "new pane sits before the target");
        assert_eq!(rects[1].0, 1);
        assert!(rects[0].1.x < rects[1].1.x);

        let mut l = Layout::leaf(1);
        assert!(l.split_side(1, 2, Axis::Vertical, false));
        let rects = l.rects(Rect::new(0.0, 0.0, 100.0, 40.0));
        assert_eq!(rects[0].0, 1);
        assert_eq!(rects[1].0, 2);
        assert!(rects[1].1.y > rects[0].1.y);
        assert!(!l.split_side(99, 3, Axis::Horizontal, false));
    }

    #[test]
    fn merge_split_turns_a_dragged_tab_layout_into_a_split() {
        // Target tree has panes 1 and 2 side by side.
        let mut target = Layout::leaf(1);
        target.split(1, 2, Axis::Horizontal);
        // Dragged tab contains panes 3 (top) and 4 (bottom).
        let mut dragged = Layout::leaf(3);
        dragged.split(3, 4, Axis::Vertical);
        // Merge into pane 2 vertically (dragged layout goes below pane 2).
        assert!(target.merge_split(2, dragged.clone(), Axis::Vertical, 0.5));
        let rects = target.rects(AREA);
        assert_eq!(rects.len(), 4);
        assert_eq!(rects[0].0, 1);
        assert_eq!(rects[1].0, 2);
        assert_eq!(rects[2].0, 3);
        assert_eq!(rects[3].0, 4);
        // Pane 2 and the dragged layout share the right half vertically.
        let right_x = rects[1].1.x;
        assert_eq!(rects[2].1.x, right_x);
        assert_eq!(rects[3].1.x, right_x);
        assert!((rects[2].1.w - rects[1].1.w).abs() < 0.01);
        // Unknown targets leave the tree untouched, ratio is clamped.
        assert!(!target
            .clone()
            .merge_split(99, Layout::leaf(9), Axis::Horizontal, 0.5));
        let mut single = Layout::leaf(1);
        assert!(single.merge_split(1, Layout::leaf(2), Axis::Horizontal, 5.0));
        match &single {
            Layout::Split { ratio, .. } => assert_eq!(*ratio, 0.9),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(single.panes(), vec![1, 2]);
    }

    #[test]
    fn maximize_shows_only_the_zoomed_pane_and_restores_layout() {
        let mut tab = Tab::new(1);
        assert!(tab.split_active(2, Axis::Horizontal, true));
        assert!(tab.split_active(3, Axis::Vertical, true));
        let normal = tab.layout.rects(AREA);
        assert_eq!(normal.len(), 3);

        // Maximizing pane 2 hides the others visually but keeps them alive.
        assert!(tab.toggle_maximize(2));
        assert_eq!(tab.active, 2);
        assert!(tab.is_maximized(2));
        assert!(tab.has_maximized());
        assert_eq!(tab.visible_rects(AREA), vec![(2, AREA)]);
        assert!(tab.visible_dividers(AREA).is_empty());
        assert_eq!(tab.layout.panes(), vec![1, 2, 3]);

        // Toggling the same pane restores the original split geometry.
        assert!(tab.toggle_maximize(2));
        assert!(!tab.has_maximized());
        assert_eq!(tab.visible_rects(AREA), normal);
        assert_eq!(tab.visible_dividers(AREA), tab.layout.dividers(AREA));

        // Maximizing another pane switches the zoom target.
        assert!(tab.toggle_maximize(3));
        assert_eq!(tab.visible_rects(AREA), vec![(3, AREA)]);
        assert!(tab.toggle_maximize(1));
        assert_eq!(tab.visible_rects(AREA), vec![(1, AREA)]);
        assert!(!tab.toggle_maximize(99));
        assert!(!tab.is_maximized(99));
    }

    #[test]
    fn structural_changes_clear_maximize() {
        // Splitting a maximized tab restores and splits the underlying tree.
        let mut tab = Tab::new(1);
        tab.split_active(2, Axis::Horizontal, true);
        tab.toggle_maximize(2);
        assert!(tab.split_active(3, Axis::Vertical, true));
        assert!(!tab.has_maximized());
        assert_eq!(tab.visible_rects(AREA).len(), 3);

        // Removing the maximized pane clears the state; removing another pane
        // while a different pane is maximized keeps the zoom.
        let mut tab = Tab::new(1);
        tab.split_active(2, Axis::Horizontal, true);
        tab.split_active(3, Axis::Horizontal, true);
        tab.toggle_maximize(2);
        assert!(tab.remove_pane(1, true));
        assert!(tab.is_maximized(2));
        assert_eq!(tab.visible_rects(AREA), vec![(2, AREA)]);
        let mut tab = Tab::new(1);
        tab.split_active(2, Axis::Horizontal, true);
        tab.toggle_maximize(2);
        assert!(tab.remove_pane(2, true));
        assert!(!tab.has_maximized());

        // Explicit clear leaves the split tree alone.
        let mut tab = Tab::new(1);
        tab.split_active(2, Axis::Horizontal, true);
        tab.toggle_maximize(2);
        tab.clear_maximize();
        assert!(!tab.has_maximized());
        assert_eq!(tab.visible_rects(AREA).len(), 2);
    }
}
