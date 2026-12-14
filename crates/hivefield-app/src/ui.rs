//! Chrome layout helpers (pure geometry, unit-testable without a window).

pub const TOP_BAR: f32 = 34.0;
pub const STATUS_BAR: f32 = 22.0;
pub const TAB_MIN_W: f32 = 110.0;
pub const TAB_MAX_W: f32 = 220.0;
pub const TAB_GAP: f32 = 4.0;
pub const PLUS_W: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Box2 {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
}

/// Scrollback offset that brings absolute buffer line `line` to the top row
/// of the viewport (0 when the line is already in the live grid).
pub fn reveal_line_offset(line: usize, scrollback: usize) -> usize {
    if line < scrollback {
        (scrollback - line).min(scrollback)
    } else {
        0
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    pub tab_bar: Box2,
    pub status_bar: Box2,
    pub content: Box2,
}

/// Split the window into tab bar (top), status bar (bottom) and content.
#[allow(dead_code)]
pub fn chrome(window_w: f32, window_h: f32) -> Chrome {
    let w = window_w.max(0.0);
    let h = window_h.max(0.0);
    let top = TOP_BAR.min(h);
    let bottom = STATUS_BAR.min(h - top);
    Chrome {
        tab_bar: Box2::new(0.0, 0.0, w, top),
        status_bar: Box2::new(0.0, h - bottom, w, bottom),
        content: Box2::new(0.0, top, w, (h - top - bottom).max(0.0)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabHit {
    Tab(usize),
    NewTab,
    None,
}

/// Lay out tabs left-to-right in the tab bar from pre-measured label widths
/// (so tabs shrink/grow between the min and max width). Tabs that don't fit
/// are drawn clipped; they still exist in the model.
pub fn tab_layout(text_widths: &[f32], bar: Box2) -> (Vec<Box2>, Box2) {
    let mut rects = Vec::with_capacity(text_widths.len());
    let mut x = 8.0;
    let pad = 30.0;
    for text_w in text_widths {
        let w = (text_w + pad).clamp(TAB_MIN_W, TAB_MAX_W);
        rects.push(Box2::new(x, 5.0, w, bar.h - 10.0));
        x += w + TAB_GAP;
    }
    let plus = Box2::new(x, 5.0, PLUS_W, bar.h - 10.0);
    (rects, plus)
}

/// The close-button square at the right edge of a tab, sized relative to
/// the current UI scale.
pub fn tab_close_rect(tab: Box2, scale: f32) -> Box2 {
    let size = (tab.h - 6.0 * scale).max(8.0);
    Box2::new(tab.x + tab.w - size - 4.0 * scale, tab.y + (tab.h - size) / 2.0, size, size)
}

pub fn tab_hit(rects: &[Box2], plus: Box2, x: f32, y: f32) -> TabHit {
    for (i, r) in rects.iter().enumerate() {
        if r.contains(x, y) {
            return TabHit::Tab(i);
        }
    }
    if plus.contains(x, y) {
        return TabHit::NewTab;
    }
    TabHit::None
}

/// Centered command-palette panel.
pub fn palette_panel(window_w: f32, window_h: f32, item_count: usize) -> (Box2, Box2, Box2) {
    let w = (window_w - 80.0).clamp(320.0, 620.0);
    let item_h = 28.0;
    let max_items = 10usize;
    let rows = item_count.clamp(1, max_items) as f32;
    let input_h = 36.0;
    let h = input_h + rows * item_h + 12.0;
    let x = ((window_w - w) / 2.0).floor();
    let y = ((window_h * 0.22).max(20.0)).floor();
    let panel = Box2::new(x, y, w, h);
    let input = Box2::new(x + 10.0, y + 8.0, w - 20.0, input_h - 8.0);
    let list = Box2::new(x + 8.0, y + input_h + 4.0, w - 16.0, rows * item_h);
    (panel, input, list)
}

/// Index of the palette row under `y` given the list box and scroll offset.
#[allow(dead_code)]
pub fn palette_row_at(list: Box2, y: f32, scroll: usize, item_h: f32) -> Option<usize> {
    if y < list.y || y >= list.y + list.h {
        return None;
    }
    Some(scroll + ((y - list.y) / item_h).floor() as usize)
}

/// Right-hand overlay listing git changes (between the tab and status bars).
pub fn git_panel_box(window_w: f32, window_h: f32, scale: f32) -> Box2 {
    let top = TOP_BAR * scale;
    let bottom = STATUS_BAR * scale;
    let w = (window_w * 0.42).clamp(240.0 * scale, 420.0 * scale).min(window_w);
    let y = top + 6.0 * scale;
    let h = (window_h - top - bottom - 12.0 * scale).max(0.0);
    Box2::new(window_w - w - 6.0 * scale, y, w, h)
}

/// Search bar under the tab bar, right-aligned.
pub fn search_bar(window_w: f32, top: f32) -> Box2 {
    let w = (window_w - 40.0).clamp(260.0, 460.0);
    Box2::new(window_w - w - 12.0, top + 8.0, w, 30.0)
}

/// Keep the selected palette item inside a window of `visible` rows.
pub fn palette_scroll(selected: usize, count: usize, visible: usize, current_scroll: usize) -> usize {
    if count <= visible {
        return 0;
    }
    let mut scroll = current_scroll.min(count - visible);
    if selected < scroll {
        scroll = selected;
    } else if selected >= scroll + visible {
        scroll = selected + 1 - visible;
    }
    scroll
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(text: &str) -> f32 {
        text.chars().count() as f32 * 13.0 * 0.6
    }

    #[test]
    fn chrome_splits_window_into_three_bands() {
        let c = chrome(1000.0, 700.0);
        assert_eq!(c.tab_bar, Box2::new(0.0, 0.0, 1000.0, 34.0));
        assert_eq!(c.status_bar, Box2::new(0.0, 678.0, 1000.0, 22.0));
        assert_eq!(c.content, Box2::new(0.0, 34.0, 1000.0, 644.0));
        // Tiny windows don't produce negative sizes.
        let c = chrome(100.0, 40.0);
        assert!(c.content.h >= 0.0);
        assert!(c.status_bar.h >= 0.0);
    }

    #[test]
    fn tab_layout_clamps_widths_and_places_plus_button() {
        let bar = chrome(1000.0, 700.0).tab_bar;
        let widths: Vec<f32> = ["x", "a much longer tab title that should hit the maximum width limit"].iter().map(|t| measure(t)).collect();
        let (rects, plus) = tab_layout(&widths, bar);
        assert_eq!(rects[0].w, TAB_MIN_W);
        assert_eq!(rects[1].w, TAB_MAX_W);
        assert_eq!(rects[0].x, 8.0);
        assert_eq!(rects[1].x, 8.0 + TAB_MIN_W + TAB_GAP);
        assert_eq!(plus.x, rects[1].x + rects[1].w + TAB_GAP);
        assert!(rects[0].y > 0.0 && rects[0].h < bar.h);
    }

    #[test]
    fn tab_hit_testing_distinguishes_tabs_new_tab_and_miss() {
        let bar = chrome(1000.0, 700.0).tab_bar;
        let widths: Vec<f32> = ["one", "two"].iter().map(|t| measure(t)).collect();
        let (rects, plus) = tab_layout(&widths, bar);
        assert_eq!(tab_hit(&rects, plus, rects[0].x + 5.0, bar.h / 2.0), TabHit::Tab(0));
        assert_eq!(tab_hit(&rects, plus, rects[1].x + 5.0, bar.h / 2.0), TabHit::Tab(1));
        assert_eq!(tab_hit(&rects, plus, plus.x + 5.0, bar.h / 2.0), TabHit::NewTab);
        assert_eq!(tab_hit(&rects, plus, 999.0, bar.h / 2.0), TabHit::None);
        assert_eq!(tab_hit(&rects, plus, rects[0].x + 5.0, bar.h + 10.0), TabHit::None);
    }

    #[test]
    fn tab_close_button_sits_inside_the_tab_right_edge() {
        let tab = Box2::new(100.0, 5.0, 140.0, 24.0);
        let close = tab_close_rect(tab, 1.0);
        assert!(close.x >= tab.x && close.y >= tab.y);
        assert!(close.x + close.w <= tab.x + tab.w);
        assert!(close.y + close.h <= tab.y + tab.h);
        assert!(close.x > tab.x + tab.w / 2.0, "close button is on the right half");
        assert!(close.w > 0.0 && close.h > 0.0);
        // Hit at the centre of the close button is inside it but the left
        // side of the tab is not.
        assert!(close.contains(close.x + close.w / 2.0, close.y + close.h / 2.0));
        assert!(!close.contains(tab.x + 10.0, tab.y + tab.h / 2.0));
    }

    #[test]
    fn palette_panel_is_centered_and_clamps_item_count() {
        let (panel, input, list) = palette_panel(1000.0, 700.0, 5);
        assert_eq!(panel.w, 620.0);
        assert_eq!(panel.x, 190.0);
        assert!(panel.x + panel.w <= 1000.0);
        assert!(input.x > panel.x && input.x + input.w < panel.x + panel.w);
        assert_eq!(list.h, 5.0 * 28.0);
        // Many items clamp the list to 10 rows.
        let (_, _, list) = palette_panel(1000.0, 700.0, 40);
        assert_eq!(list.h, 280.0);
        // Small window reduces panel width.
        let (panel, _, _) = palette_panel(360.0, 300.0, 0);
        assert_eq!(panel.w, 320.0);
    }

    #[test]
    fn palette_row_hit_testing_and_scroll_window() {
        let (_, _, list) = palette_panel(1000.0, 700.0, 5);
        assert_eq!(palette_row_at(list, list.y + 1.0, 0, 28.0), Some(0));
        assert_eq!(palette_row_at(list, list.y + 30.0, 0, 28.0), Some(1));
        assert_eq!(palette_row_at(list, list.y + 30.0, 4, 28.0), Some(5));
        assert_eq!(palette_row_at(list, list.y - 1.0, 0, 28.0), None);
        assert_eq!(palette_row_at(list, list.y + list.h + 1.0, 0, 28.0), None);
        assert_eq!(palette_scroll(0, 5, 10, 3), 0);
        assert_eq!(palette_scroll(2, 20, 10, 0), 0);
        assert_eq!(palette_scroll(10, 20, 10, 0), 1);
        assert_eq!(palette_scroll(1, 20, 10, 5), 1);
        assert_eq!(palette_scroll(19, 20, 10, 0), 10);
    }

    #[test]
    fn reveal_line_offset_scrolls_to_scrollback_lines_only() {
        assert_eq!(reveal_line_offset(0, 100), 100);
        assert_eq!(reveal_line_offset(40, 100), 60);
        assert_eq!(reveal_line_offset(99, 100), 1);
        assert_eq!(reveal_line_offset(100, 100), 0);
        assert_eq!(reveal_line_offset(130, 100), 0);
        assert_eq!(reveal_line_offset(5, 0), 0);
    }

    #[test]
    fn git_panel_sits_on_the_right_between_the_bars() {
        let p = git_panel_box(1100.0, 700.0, 1.0);
        assert_eq!(p.w, 420.0);
        assert_eq!(p.x + p.w, 1100.0 - 6.0);
        assert_eq!(p.y, 40.0);
        assert_eq!(p.y + p.h, 700.0 - 22.0 - 6.0);
        // Narrow windows clamp to a usable fraction without leaving the window.
        let p = git_panel_box(400.0, 300.0, 1.0);
        assert_eq!(p.w, 240.0);
        assert!(p.x >= 0.0 && p.x + p.w <= 400.0);
        // HiDPI scaling scales the panel.
        let p2 = git_panel_box(2200.0, 1400.0, 2.0);
        assert_eq!(p2.w, 840.0);
    }

    #[test]
    fn search_bar_sits_under_the_tab_bar() {
        let c = chrome(1000.0, 700.0);
        let bar = search_bar(1000.0, c.tab_bar.h);
        assert!(bar.x + bar.w <= 1000.0 - 11.0);
        assert!(bar.y > c.tab_bar.h);
        assert!(bar.y < c.content.y + 20.0);
        // Narrow window still yields a usable bar inside the window.
        let bar = search_bar(300.0, 34.0);
        assert!(bar.w >= 200.0 && bar.x >= 0.0 && bar.x + bar.w <= 300.0);
    }
}
