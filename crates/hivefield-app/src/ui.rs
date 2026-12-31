//! Chrome layout helpers (pure geometry, unit-testable without a window).

pub const TOP_BAR: f32 = 34.0;
pub const STATUS_BAR: f32 = 22.0;
pub const SPECIAL_BAR: f32 = 30.0;
pub const SIDEBAR_W: f32 = 236.0;
pub const SIDEBAR_ROW_H: f32 = 30.0;
pub const SIDEBAR_AGENT_ROW_H: f32 = 28.0;
#[allow(dead_code)]
pub const SIDEBAR_HEADER: f32 = 68.0;
pub const SIDEBAR_FOOTER: f32 = 104.0;
/// Fraction of the window width that reveals the auto-hidden sidebar.
pub const SIDEBAR_REVEAL_FRACTION: f32 = 0.10;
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
    let mut x = bar.x + 8.0;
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
    Box2::new(
        tab.x + tab.w - size - 4.0 * scale,
        tab.y + (tab.h - size) / 2.0,
        size,
        size,
    )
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

/// Right-hand overlay listing git changes / todo.txt (between the tab and
/// bottom bars). `extra_bottom` is the special-keys bar height when open.
pub fn git_panel_box(window_w: f32, window_h: f32, scale: f32, extra_bottom: f32) -> Box2 {
    let top = TOP_BAR * scale;
    let bottom = STATUS_BAR * scale + extra_bottom;
    let w = (window_w * 0.42)
        .clamp(240.0 * scale, 420.0 * scale)
        .min(window_w);
    let y = top + 6.0 * scale;
    let h = (window_h - top - bottom - 12.0 * scale).max(0.0);
    Box2::new(window_w - w - 6.0 * scale, y, w, h)
}

/// Search bar under the tab bar, right-aligned.
pub fn search_bar(window_w: f32, top: f32) -> Box2 {
    let w = (window_w - 40.0).clamp(260.0, 460.0);
    Box2::new(window_w - w - 12.0, top + 8.0, w, 30.0)
}

/// Context-menu geometry constants (scaled by the UI scale).
pub const MENU_WIDTH: f32 = 230.0;
pub const MENU_ITEM_H: f32 = 28.0;
pub const MENU_PAD: f32 = 6.0;

/// Context menu panel anchored at the pointer, clamped inside the window so
/// it never opens off-screen.
pub fn context_menu_panel(
    anchor_x: f32,
    anchor_y: f32,
    item_count: usize,
    window_w: f32,
    window_h: f32,
    scale: f32,
) -> Box2 {
    let w = (MENU_WIDTH * scale).min(window_w);
    let h = ((item_count as f32 * MENU_ITEM_H + 2.0 * MENU_PAD) * scale).min(window_h);
    let margin = 4.0 * scale;
    let mut x = anchor_x;
    let mut y = anchor_y;
    if x + w + margin > window_w {
        x = (window_w - w - margin).max(margin);
    }
    if y + h + margin > window_h {
        y = (window_h - h - margin).max(margin);
    }
    Box2::new(x.max(margin), y.max(margin), w, h)
}

/// Item row index under the pointer, if any.
pub fn context_menu_item_at(
    panel: Box2,
    x: f32,
    y: f32,
    item_count: usize,
    scale: f32,
) -> Option<usize> {
    if !panel.contains(x, y) {
        return None;
    }
    let pad = MENU_PAD * scale;
    let row_h = MENU_ITEM_H * scale;
    if x < panel.x + pad || x > panel.x + panel.w - pad {
        return None;
    }
    let rel = y - (panel.y + pad);
    if rel < 0.0 {
        return None;
    }
    let idx = (rel / row_h).floor() as usize;
    (idx < item_count).then_some(idx)
}

/// Maps a pointer y on a pane's scrollbar to a scrollback offset (0 = live
/// bottom, `scrollback` = top). Mirrors the thumb geometry drawn by
/// `hivefield-render`: thumb height scales with rows/total with a 20 px
/// minimum, and the pointer targets the thumb centre.
pub fn scroll_offset_at(y: f32, top: f32, height: f32, rows: usize, scrollback: usize) -> usize {
    if scrollback == 0 || rows == 0 || height <= 0.0 {
        return 0;
    }
    let total = (rows + scrollback) as f32;
    let thumb_h = (height * rows as f32 / total).max(20.0).min(height);
    let travel = (height - thumb_h).max(0.0);
    let frac = if travel > 0.0 {
        ((y - top - thumb_h / 2.0) / travel).clamp(0.0, 1.0)
    } else {
        1.0
    };
    ((scrollback as f32) * (1.0 - frac))
        .round()
        .clamp(0.0, scrollback as f32) as usize
}

/// Geometry of the settings overlay (theme list, font/line-height/bold/
/// opacity steppers, copy-on-select and cursor-blink checkboxes, close).
#[allow(dead_code)]
pub struct SettingsLayout {
    pub panel: Box2,
    pub theme_rows: Vec<Box2>,
    pub font_minus: Box2,
    pub font_plus: Box2,
    pub font_family_minus: Box2,
    pub font_family_plus: Box2,
    pub line_minus: Box2,
    pub line_plus: Box2,
    pub bold_prev: Box2,
    pub bold_next: Box2,
    pub copy_on_select: Box2,
    pub cursor_blink: Box2,
    pub opacity_minus: Box2,
    pub opacity_plus: Box2,
    pub ligatures: Box2,
    pub desktop_notifications: Box2,
    pub auto_balance_panes: Box2,
    pub default_agent_prev: Box2,
    pub default_agent_next: Box2,
    pub worktree_base: Box2,
    pub tab_general: Box2,
    pub tab_agents: Box2,
    pub close: Box2,
}

pub const SETTINGS_ROW_STEP: f32 = 30.0;
pub const SETTINGS_THEME_STEP: f32 = 24.0;

pub fn settings_layout(
    window_w: f32,
    window_h: f32,
    theme_count: usize,
    scale: f32,
) -> SettingsLayout {
    let w = (460.0 * scale).min(window_w - 16.0 * scale);
    let rows_h = theme_count as f32 * SETTINGS_THEME_STEP * scale;
    let x = ((window_w - w) / 2.0).floor().max(0.0);
    // One row each: font size, font family, line height, bold weight,
    // copy-on-select, cursor blink, opacity, ligatures, desktop
    // notifications, auto-balance panes, default agent and worktree base
    // dir, plus 30px for the hint line.
    let font_y_off = 56.0 * scale + rows_h + 10.0 * scale;
    let h = font_y_off + 12.0 * SETTINGS_ROW_STEP * scale + 30.0 * scale;
    let y = ((window_h - h) / 2.0).floor().max(0.0);
    let panel = Box2::new(x, y, w, h);
    let mut theme_rows = Vec::with_capacity(theme_count);
    for i in 0..theme_count {
        theme_rows.push(Box2::new(
            x + 16.0 * scale,
            y + (56.0 + i as f32 * SETTINGS_THEME_STEP) * scale,
            w - 32.0 * scale,
            22.0 * scale,
        ));
    }
    let font_y = y + font_y_off;
    let plus_x = x + w - 46.0 * scale;
    let minus_x = x + w - 96.0 * scale;
    let btn_w = 30.0 * scale;
    let btn_h = 24.0 * scale;
    let font_minus = Box2::new(minus_x, font_y, btn_w, btn_h);
    let font_plus = Box2::new(plus_x, font_y, btn_w, btn_h);
    let family_y = font_y + SETTINGS_ROW_STEP * scale;
    let font_family_minus = Box2::new(minus_x, family_y, btn_w, btn_h);
    let font_family_plus = Box2::new(plus_x, family_y, btn_w, btn_h);
    let line_y = family_y + SETTINGS_ROW_STEP * scale;
    let line_minus = Box2::new(minus_x, line_y, btn_w, btn_h);
    let line_plus = Box2::new(plus_x, line_y, btn_w, btn_h);
    let bold_y = line_y + SETTINGS_ROW_STEP * scale;
    let bold_prev = Box2::new(minus_x, bold_y, btn_w, btn_h);
    let bold_next = Box2::new(plus_x, bold_y, btn_w, btn_h);
    let copy_y = bold_y + SETTINGS_ROW_STEP * scale;
    let copy_on_select = Box2::new(plus_x, copy_y, btn_w, btn_h);
    let blink_y = copy_y + SETTINGS_ROW_STEP * scale;
    let cursor_blink = Box2::new(plus_x, blink_y, btn_w, btn_h);
    let opacity_y = blink_y + SETTINGS_ROW_STEP * scale;
    let opacity_minus = Box2::new(minus_x, opacity_y, btn_w, btn_h);
    let opacity_plus = Box2::new(plus_x, opacity_y, btn_w, btn_h);
    let ligatures_y = opacity_y + SETTINGS_ROW_STEP * scale;
    let ligatures = Box2::new(plus_x, ligatures_y, btn_w, btn_h);
    let notify_y = ligatures_y + SETTINGS_ROW_STEP * scale;
    let desktop_notifications = Box2::new(plus_x, notify_y, btn_w, btn_h);
    let auto_balance_y = notify_y + SETTINGS_ROW_STEP * scale;
    let auto_balance_panes = Box2::new(plus_x, auto_balance_y, btn_w, btn_h);
    let default_agent_y = auto_balance_y + SETTINGS_ROW_STEP * scale;
    let default_agent_prev = Box2::new(minus_x, default_agent_y, btn_w, btn_h);
    let default_agent_next = Box2::new(plus_x, default_agent_y, btn_w, btn_h);
    let worktree_y = default_agent_y + SETTINGS_ROW_STEP * scale;
    let worktree_base = Box2::new(x + 16.0 * scale, worktree_y, w - 32.0 * scale, btn_h);
    let close = Box2::new(
        x + w - 34.0 * scale,
        y + 8.0 * scale,
        24.0 * scale,
        24.0 * scale,
    );
    let (tab_general, tab_agents) = settings_tab_boxes(panel, scale);
    SettingsLayout {
        panel,
        theme_rows,
        font_minus,
        font_plus,
        font_family_minus,
        font_family_plus,
        line_minus,
        line_plus,
        bold_prev,
        bold_next,
        copy_on_select,
        cursor_blink,
        opacity_minus,
        opacity_plus,
        ligatures,
        desktop_notifications,
        auto_balance_panes,
        default_agent_prev,
        default_agent_next,
        worktree_base,
        tab_general,
        tab_agents,
        close,
    }
}

/// Labels and order of the settings overlay tabs.
pub const SETTINGS_TABS: [&str; 7] = [
    "General", "Agents", "Snippets", "Envs", "Plugins", "Keys", "Updates",
];

/// Geometry of every settings page tab in the title row, left to right.
pub fn settings_tab_boxes_all(panel: Box2, scale: f32) -> [Box2; 7] {
    let gap = 4.0 * scale;
    let right = panel.x + panel.w - 40.0 * scale;
    let left = panel.x + 92.0 * scale;
    let w = (((right - left) - gap * 6.0) / 7.0).max(24.0 * scale);
    let h = 24.0 * scale;
    let y = panel.y + 8.0 * scale;
    std::array::from_fn(|i| Box2::new(left + i as f32 * (w + gap), y, w, h))
}

/// The General / Agents page tabs in the settings overlay title row.
pub fn settings_tab_boxes(panel: Box2, scale: f32) -> (Box2, Box2) {
    let tabs = settings_tab_boxes_all(panel, scale);
    (tabs[0], tabs[1])
}

/// Geometry of the settings overlay's Agents page: default-agent stepper,
/// two-column visibility checklist and tabs/close controls.
#[allow(dead_code)]
pub struct AgentsSettingsLayout {
    pub panel: Box2,
    pub tab_general: Box2,
    pub tab_agents: Box2,
    pub tabs: [Box2; 7],
    pub close: Box2,
    pub default_agent_prev: Box2,
    pub default_agent_next: Box2,
    pub agent_rows: Vec<Box2>,
    pub add_agent: Box2,
}

pub const AGENT_SETTINGS_ROW_H: f32 = 26.0;

pub fn agents_settings_layout(
    window_w: f32,
    window_h: f32,
    agent_count: usize,
    scale: f32,
) -> AgentsSettingsLayout {
    let w = (460.0 * scale).min(window_w - 16.0 * scale);
    let columns = 2usize;
    let row_count = agent_count.div_ceil(columns);
    let h = (160.0 + row_count as f32 * AGENT_SETTINGS_ROW_H) * scale;
    let x = ((window_w - w) / 2.0).floor().max(0.0);
    let y = ((window_h - h) / 2.0).floor().max(0.0);
    let panel = Box2::new(x, y, w, h);
    let tabs = settings_tab_boxes_all(panel, scale);
    let (tab_general, tab_agents) = (tabs[0], tabs[1]);
    let close = Box2::new(
        x + w - 34.0 * scale,
        y + 8.0 * scale,
        24.0 * scale,
        24.0 * scale,
    );
    let btn_w = 30.0 * scale;
    let btn_h = 24.0 * scale;
    let default_y = y + 42.0 * scale;
    let default_agent_next = Box2::new(x + w - 46.0 * scale, default_y, btn_w, btn_h);
    let default_agent_prev = Box2::new(x + w - 96.0 * scale, default_y, btn_w, btn_h);
    let col_gap = 8.0 * scale;
    let col_w = ((w - 32.0 * scale - col_gap) / columns as f32).max(0.0);
    let mut agent_rows = Vec::with_capacity(agent_count);
    for i in 0..agent_count {
        let col = i % columns;
        let row = i / columns;
        agent_rows.push(Box2::new(
            x + 16.0 * scale + col as f32 * (col_w + col_gap),
            y + (92.0 + row as f32 * AGENT_SETTINGS_ROW_H) * scale,
            col_w,
            22.0 * scale,
        ));
    }
    let add_agent = Box2::new(
        x + w - 136.0 * scale,
        y + h - 34.0 * scale,
        120.0 * scale,
        24.0 * scale,
    );
    AgentsSettingsLayout {
        panel,
        tab_general,
        tab_agents,
        tabs,
        close,
        default_agent_prev,
        default_agent_next,
        agent_rows,
        add_agent,
    }
}

/// One row of a config list page: the row itself opens the edit form and the
/// two small buttons on the right edit/delete the entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListRowLayout {
    pub row: Box2,
    pub edit: Box2,
    pub delete: Box2,
}

/// Geometry of the Snippets / Environments / Plugins settings pages: a
/// scrollable single-column list with an Add button.
#[allow(dead_code)]
pub struct ListSettingsLayout {
    pub panel: Box2,
    pub tabs: [Box2; 7],
    pub close: Box2,
    pub add: Box2,
    pub add2: Box2,
    pub rows: Vec<ListRowLayout>,
    pub list: Box2,
    pub row_h: f32,
    pub visible: usize,
    pub max_visible: usize,
    pub hint_y: f32,
}

pub const LIST_SETTINGS_ROW_H: f32 = 28.0;
pub const LIST_SETTINGS_MAX_ROWS: usize = 12;

pub fn list_settings_layout(
    window_w: f32,
    window_h: f32,
    scale: f32,
    item_count: usize,
) -> ListSettingsLayout {
    let w = (560.0 * scale).min(window_w - 16.0 * scale);
    let visible = item_count.clamp(1, LIST_SETTINGS_MAX_ROWS);
    let h = (122.0 + visible as f32 * LIST_SETTINGS_ROW_H) * scale;
    let x = ((window_w - w) / 2.0).floor().max(0.0);
    let y = ((window_h - h) / 2.0).floor().max(0.0);
    let panel = Box2::new(x, y, w, h);
    let tabs = settings_tab_boxes_all(panel, scale);
    let close = Box2::new(
        x + w - 34.0 * scale,
        y + 8.0 * scale,
        24.0 * scale,
        24.0 * scale,
    );
    let add = Box2::new(
        x + w - 116.0 * scale,
        y + 44.0 * scale,
        100.0 * scale,
        24.0 * scale,
    );
    let add2 = Box2::new(
        x + w - 228.0 * scale,
        y + 44.0 * scale,
        106.0 * scale,
        24.0 * scale,
    );
    let list_y = y + 78.0 * scale;
    let row_h = LIST_SETTINGS_ROW_H * scale;
    let list = Box2::new(
        x + 12.0 * scale,
        list_y,
        w - 24.0 * scale,
        visible as f32 * row_h,
    );
    let mut rows = Vec::with_capacity(visible);
    for i in 0..visible {
        let ry = list_y + i as f32 * row_h;
        let delete = Box2::new(
            x + w - 32.0 * scale,
            ry + 1.0 * scale,
            22.0 * scale,
            22.0 * scale,
        );
        let edit = Box2::new(
            delete.x - 52.0 * scale,
            ry + 1.0 * scale,
            48.0 * scale,
            22.0 * scale,
        );
        let row = Box2::new(
            x + 16.0 * scale,
            ry + 1.0 * scale,
            (edit.x - x - 16.0 * scale - 6.0 * scale).max(0.0),
            22.0 * scale,
        );
        rows.push(ListRowLayout { row, edit, delete });
    }
    ListSettingsLayout {
        panel,
        tabs,
        close,
        add,
        add2,
        rows,
        list,
        row_h,
        visible,
        max_visible: LIST_SETTINGS_MAX_ROWS,
        hint_y: y + h - 26.0 * scale,
    }
}

/// Geometry of the Settings -> Keys page: scrollable command rows, click a
/// row to capture a new chord, plus a "Reset all" button.
#[allow(dead_code)]
pub struct KeybindingsSettingsLayout {
    pub panel: Box2,
    pub tabs: [Box2; 7],
    pub close: Box2,
    pub rows: Vec<Box2>,
    pub list: Box2,
    pub row_h: f32,
    pub visible: usize,
    pub max_visible: usize,
    pub reset_all: Box2,
    pub hint_y: f32,
}

pub const KEYBINDING_SETTINGS_ROW_H: f32 = 26.0;
pub const KEYBINDING_SETTINGS_MAX_ROWS: usize = 13;

pub fn keybindings_settings_layout(
    window_w: f32,
    window_h: f32,
    scale: f32,
    item_count: usize,
) -> KeybindingsSettingsLayout {
    let w = (520.0 * scale).min(window_w - 16.0 * scale);
    let visible = item_count.clamp(1, KEYBINDING_SETTINGS_MAX_ROWS);
    let h = (94.0 + visible as f32 * KEYBINDING_SETTINGS_ROW_H + 38.0) * scale;
    let x = ((window_w - w) / 2.0).floor().max(0.0);
    let y = ((window_h - h) / 2.0).floor().max(0.0);
    let panel = Box2::new(x, y, w, h);
    let tabs = settings_tab_boxes_all(panel, scale);
    let close = Box2::new(
        x + w - 34.0 * scale,
        y + 8.0 * scale,
        24.0 * scale,
        24.0 * scale,
    );
    let list_y = y + 54.0 * scale;
    let row_h = KEYBINDING_SETTINGS_ROW_H * scale;
    let list = Box2::new(
        x + 12.0 * scale,
        list_y,
        w - 24.0 * scale,
        visible as f32 * row_h,
    );
    let mut rows = Vec::with_capacity(visible);
    for i in 0..visible {
        rows.push(Box2::new(
            x + 16.0 * scale,
            list_y + i as f32 * row_h + 1.0 * scale,
            w - 32.0 * scale,
            22.0 * scale,
        ));
    }
    let reset_all = Box2::new(
        x + w - 116.0 * scale,
        y + h - 34.0 * scale,
        100.0 * scale,
        24.0 * scale,
    );
    KeybindingsSettingsLayout {
        panel,
        tabs,
        close,
        rows,
        list,
        row_h,
        visible,
        max_visible: KEYBINDING_SETTINGS_MAX_ROWS,
        reset_all,
        hint_y: y + h - 22.0 * scale,
    }
}

/// Geometry of the Settings -> Updates page: current version/status rows,
/// a release-notes box, and the Check / Download & install buttons.
#[allow(dead_code)]
pub struct UpdatesSettingsLayout {
    pub panel: Box2,
    pub tabs: [Box2; 7],
    pub close: Box2,
    pub notes: Box2,
    pub check: Box2,
    pub install: Box2,
    pub hint_y: f32,
}

pub const UPDATES_SETTINGS_H: f32 = 360.0;

pub fn updates_settings_layout(window_w: f32, window_h: f32, scale: f32) -> UpdatesSettingsLayout {
    let w = (580.0 * scale).min(window_w - 16.0 * scale);
    let h = UPDATES_SETTINGS_H * scale;
    let x = ((window_w - w) / 2.0).floor().max(0.0);
    let y = ((window_h - h) / 2.0).floor().max(0.0);
    let panel = Box2::new(x, y, w, h);
    let tabs = settings_tab_boxes_all(panel, scale);
    let close = Box2::new(
        x + w - 34.0 * scale,
        y + 8.0 * scale,
        24.0 * scale,
        24.0 * scale,
    );
    let notes = Box2::new(
        x + 16.0 * scale,
        y + 124.0 * scale,
        w - 32.0 * scale,
        122.0 * scale,
    );
    let check = Box2::new(
        x + 16.0 * scale,
        y + 260.0 * scale,
        160.0 * scale,
        26.0 * scale,
    );
    let install = Box2::new(
        check.x + check.w + 10.0 * scale,
        check.y,
        190.0 * scale,
        26.0 * scale,
    );
    UpdatesSettingsLayout {
        panel,
        tabs,
        close,
        notes,
        check,
        install,
        hint_y: y + h - 24.0 * scale,
    }
}

/// Modal form overlay geometry from the per-field heights (unscaled logical
/// pixels: 30 for a single-line/toggle row, more for a multi-line editor).
pub struct FormLayout {
    pub panel: Box2,
    pub fields: Vec<Box2>,
    pub footer_y: f32,
}

/// Text field heights: single-line row height and per-line height for
/// multi-line editors.
#[allow(dead_code)]
pub const FORM_ROW_H: f32 = 32.0;
pub const FORM_MULTILINE_LINE_H: f32 = 17.0;

pub fn form_layout(window_w: f32, window_h: f32, scale: f32, field_heights: &[f32]) -> FormLayout {
    let w = (560.0 * scale).min(window_w - 20.0 * scale);
    let body: f32 = field_heights.iter().map(|h| (h + 6.0) * scale).sum::<f32>();
    let h = (58.0 * scale + body + 34.0 * scale).min(window_h - 20.0 * scale);
    let x = ((window_w - w) / 2.0).floor().max(0.0);
    let y = ((window_h - h) / 2.0).floor().max(0.0);
    let panel = Box2::new(x, y, w, h);
    let mut fields = Vec::with_capacity(field_heights.len());
    let mut cy = y + 42.0 * scale;
    for h_logical in field_heights {
        let fh = h_logical * scale;
        fields.push(Box2::new(x + 10.0 * scale, cy, w - 20.0 * scale, fh));
        cy += (h_logical + 6.0) * scale;
    }
    FormLayout {
        panel,
        fields,
        footer_y: y + h - 24.0 * scale,
    }
}

/// Top tab bar, inset to the right of the sidebar when it is visible.
pub fn tab_bar_box(window_w: f32, scale: f32, left_inset: f32) -> Box2 {
    let w = window_w.max(0.0);
    let inset = left_inset.clamp(0.0, w);
    Box2::new(inset, 0.0, (w - inset).max(0.0), TOP_BAR * scale)
}

/// Left-hand sessions sidebar, spanning from the top of the window down to
/// the bottom status/special-keys bars so the tab bar sits beside it.
pub fn sidebar_box(window_h: f32, scale: f32, extra_bottom: f32) -> Box2 {
    let bottom = STATUS_BAR * scale + extra_bottom;
    Box2::new(0.0, 0.0, SIDEBAR_W * scale, (window_h - bottom).max(0.0))
}

/// Geometry of the scrollable session list inside the sidebar.
#[allow(dead_code)]
pub fn sidebar_list_box(sidebar: Box2, scale: f32) -> Box2 {
    let y = sidebar.y + SIDEBAR_HEADER * scale;
    let h = (sidebar.h - (SIDEBAR_HEADER + SIDEBAR_FOOTER) * scale).max(0.0);
    Box2::new(
        sidebar.x + 4.0 * scale,
        y,
        (sidebar.w - 8.0 * scale).max(0.0),
        h,
    )
}

/// Layout of the auto-hidden left sidebar: a compact agent drag-source list
/// on top, then the sessions list, then shortcut hints pinned to the bottom.
pub struct SidebarLayout {
    pub agents: Box2,
    pub sessions: Box2,
    pub sessions_title_y: f32,
    pub footer_y: f32,
}

pub fn sidebar_layout(sidebar: Box2, scale: f32, agent_count: usize) -> SidebarLayout {
    let title_h = 26.0 * scale;
    let footer_h = SIDEBAR_FOOTER * scale;
    let left = sidebar.x + 4.0 * scale;
    let w = (sidebar.w - 8.0 * scale).max(0.0);
    let agents_top = sidebar.y + title_h;
    let usable = (sidebar.h - title_h - footer_h).max(0.0);
    let row_h = SIDEBAR_AGENT_ROW_H * scale;
    let max_rows = ((usable * 0.42) / row_h.max(1.0)).floor() as usize;
    let rows = agent_count.min(max_rows);
    let agents = Box2::new(left, agents_top, w, rows as f32 * row_h);
    let sessions_title_y = agents_top + agents.h + 8.0 * scale;
    let sessions_top = sessions_title_y + 20.0 * scale;
    let sessions_h = (sidebar.y + sidebar.h - footer_h - sessions_top).max(0.0);
    let sessions = Box2::new(left, sessions_top, w, sessions_h);
    let footer_y = (sidebar.y + sidebar.h - footer_h + 4.0 * scale).max(sidebar.y);
    SidebarLayout {
        agents,
        sessions,
        sessions_title_y,
        footer_y,
    }
}

/// Left-hand file explorer panel (between the tab and bottom bars).
/// `extra_bottom` is the height of the special-keys bar when it is open;
/// `left_inset` is the width of the sessions sidebar when it is open.
pub fn files_panel_box(
    window_w: f32,
    window_h: f32,
    scale: f32,
    extra_bottom: f32,
    left_inset: f32,
) -> Box2 {
    let top = TOP_BAR * scale;
    let bottom = STATUS_BAR * scale + extra_bottom;
    let available = (window_w - left_inset).max(0.0);
    let w = (window_w * 0.34)
        .clamp(220.0 * scale, 360.0 * scale)
        .min(available);
    Box2::new(
        left_inset + 6.0 * scale,
        top + 6.0 * scale,
        w,
        (window_h - top - bottom - 12.0 * scale).max(0.0),
    )
}

/// Geometry of the modal Open Directory picker: centered panel, editable
/// path field and scrolling list of folder rows.
pub struct DirPickerLayout {
    pub panel: Box2,
    pub input: Box2,
    pub list: Box2,
    pub row_h: f32,
    pub visible: usize,
}

pub fn dir_picker_layout(window_w: f32, window_h: f32, scale: f32) -> DirPickerLayout {
    let w = (560.0 * scale)
        .min((window_w - 20.0 * scale).max(0.0))
        .min(window_w);
    let h = (460.0 * scale)
        .min((window_h - 20.0 * scale).max(0.0))
        .min(window_h);
    let x = ((window_w - w) / 2.0).floor().max(0.0);
    let y = ((window_h - h) / 2.0).floor().max(0.0);
    let panel = Box2::new(x, y, w, h);
    let input = Box2::new(
        x + 12.0 * scale,
        y + 40.0 * scale,
        (w - 24.0 * scale).max(0.0),
        30.0 * scale,
    );
    let list_y = y + 80.0 * scale;
    let list_h = (y + h - 30.0 * scale - list_y).max(0.0);
    let list = Box2::new(x + 8.0 * scale, list_y, (w - 16.0 * scale).max(0.0), list_h);
    let row_h = 26.0 * scale;
    let visible = ((list.h / row_h).floor() as usize).max(1);
    DirPickerLayout {
        panel,
        input,
        list,
        row_h,
        visible,
    }
}

/// Lay out special-key buttons left to right from their measured label
/// widths. Buttons that don't fit are placed off-panel (and never hit).
pub fn special_keys_layout(area: Box2, text_widths: &[f32], scale: f32) -> Vec<Box2> {
    let gap = 4.0 * scale;
    let padding = 18.0 * scale;
    let h = (area.h - 6.0 * scale).max(0.0);
    let y = area.y + 3.0 * scale;
    let mut x = area.x + 6.0 * scale;
    let mut out = Vec::with_capacity(text_widths.len());
    for w in text_widths {
        let bw = w + padding;
        if x + bw > area.x + area.w - 4.0 * scale {
            out.push(Box2::new(area.x + area.w + 100.0, y, bw, h));
            continue;
        }
        out.push(Box2::new(x, y, bw, h));
        x += bw + gap;
    }
    out
}

/// Index of the special-key button under `(x, y)`.
pub fn special_key_at(area: Box2, rects: &[Box2], x: f32, y: f32) -> Option<usize> {
    if !area.contains(x, y) {
        return None;
    }
    rects
        .iter()
        .position(|r| r.contains(x, y) && r.x >= area.x && r.x + r.w <= area.x + area.w)
}

/// Row index under `y` within a list starting at `list_y` with `row_h` rows,
/// offset by `scroll`.
pub fn list_row_at(list_y: f32, list_h: f32, y: f32, scroll: usize, row_h: f32) -> Option<usize> {
    if y < list_y || y >= list_y + list_h || row_h <= 0.0 {
        return None;
    }
    Some(scroll + ((y - list_y) / row_h).floor() as usize)
}

/// Keep the selected palette item inside a window of `visible` rows.
pub fn palette_scroll(
    selected: usize,
    count: usize,
    visible: usize,
    current_scroll: usize,
) -> usize {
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

/// Clamp a top-based list scroll offset to the valid range for `count` rows
/// with `visible` rows on screen.
pub fn clamp_list_scroll(scroll: usize, count: usize, visible: usize) -> usize {
    scroll.min(count.saturating_sub(visible.max(1)))
}

/// Scroll a top-based list by `delta` rows (negative scrolls towards the top),
/// clamped to its valid range.
pub fn scroll_list(scroll: usize, delta: isize, count: usize, visible: usize) -> usize {
    let max = count.saturating_sub(visible.max(1)) as isize;
    (scroll.min(max as usize) as isize)
        .saturating_add(delta)
        .clamp(0, max) as usize
}

/// Map a pointer y on a top-based list's scrollbar track to a first-visible-row
/// offset. Mirrors the thumb geometry used when drawing the todo.txt panel:
/// thumb height scales with visible/count with a 20 px minimum, and the
/// pointer targets the thumb centre.
pub fn list_scroll_at(y: f32, top: f32, height: f32, visible: usize, count: usize) -> usize {
    if visible == 0 || count <= visible || height <= 0.0 {
        return 0;
    }
    let max = count - visible;
    let thumb_h = (height * visible as f32 / count as f32)
        .max(20.0)
        .min(height);
    let travel = (height - thumb_h).max(0.0);
    let frac = if travel > 0.0 {
        ((y - top - thumb_h / 2.0) / travel).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((max as f32) * frac).round().clamp(0.0, max as f32) as usize
}

/// Geometry of the git panel's fixed chrome (header, toolbar, tabs, list and
/// footer). Shared by rendering and hit-testing so clicks always line up.
#[derive(Clone, Debug, PartialEq)]
pub struct GitPanelLayout {
    pub panel: Box2,
    pub message: Box2,
    pub toolbar: Vec<Box2>,
    pub tabs: Vec<Box2>,
    pub content: Box2,
    pub footer: Box2,
}

pub const GIT_TOOLBAR_LABELS: [&str; 5] = ["Fetch", "Pull", "Push", "Stage all", "Commit"];
pub const GIT_TAB_LABELS: [&str; 3] = ["Changes", "Branches", "History"];
pub const GIT_ROW_H: f32 = 24.0;
pub const GIT_COMMIT_ROW_H: f32 = 34.0;

pub fn git_panel_layout(
    window_w: f32,
    window_h: f32,
    scale: f32,
    extra_bottom: f32,
) -> GitPanelLayout {
    let panel = git_panel_box(window_w, window_h, scale, extra_bottom);
    let pad = 10.0 * scale;
    let x = panel.x + pad;
    let w = (panel.w - pad * 2.0).max(0.0);
    let message = Box2::new(x, panel.y + 30.0 * scale, w, 14.0 * scale);

    let toolbar_y = panel.y + 50.0 * scale;
    let btn_gap = 4.0 * scale;
    let btn_count = GIT_TOOLBAR_LABELS.len() as f32;
    let btn_w = ((w - btn_gap * (btn_count - 1.0)) / btn_count).max(0.0);
    let toolbar = (0..GIT_TOOLBAR_LABELS.len())
        .map(|i| {
            Box2::new(
                x + i as f32 * (btn_w + btn_gap),
                toolbar_y,
                btn_w,
                24.0 * scale,
            )
        })
        .collect();

    let tabs_y = panel.y + 79.0 * scale;
    let tab_gap = 3.0 * scale;
    let tabs = (0..3)
        .map(|i| {
            Box2::new(
                x + i as f32 * ((w - tab_gap * 2.0) / 3.0 + tab_gap),
                tabs_y,
                ((w - tab_gap * 2.0) / 3.0).max(0.0),
                23.0 * scale,
            )
        })
        .collect();

    let content_y = panel.y + 109.0 * scale;
    let footer_h = 20.0 * scale;
    let footer_y = panel.y + panel.h - footer_h - 5.0 * scale;
    let content = Box2::new(
        x,
        content_y,
        w,
        (footer_y - 4.0 * scale - content_y).max(0.0),
    );
    let footer = Box2::new(x, footer_y, w, footer_h);
    GitPanelLayout {
        panel,
        message,
        toolbar,
        tabs,
        content,
        footer,
    }
}

/// Split the git panel footer into `count` equal action buttons.
pub fn git_footer_actions(footer: Box2, scale: f32, count: usize) -> Vec<Box2> {
    if count == 0 {
        return Vec::new();
    }
    let gap = 4.0 * scale;
    let w = ((footer.w - gap * (count as f32 - 1.0)) / count as f32).max(0.0);
    (0..count)
        .map(|i| Box2::new(footer.x + i as f32 * (w + gap), footer.y, w, footer.h))
        .collect()
}

/// Left-aligned "New branch…" button in the Branches footer.
pub fn git_new_branch_box(footer: Box2, scale: f32) -> Box2 {
    Box2::new(footer.x, footer.y, (130.0 * scale).min(footer.w), footer.h)
}

/// Mini stage/unstage and discard buttons at the right edge of a git file row.
pub fn git_file_action_boxes(row: Box2, scale: f32) -> (Box2, Box2) {
    let size = 18.0 * scale;
    let y = row.y + (row.h - size).max(0.0) / 2.0;
    let discard = Box2::new(row.x + (row.w - size - 2.0 * scale).max(0.0), y, size, size);
    let stage = Box2::new((discard.x - size - 4.0 * scale).max(row.x), y, size, size);
    (stage, discard)
}

/// Geometry of the scrollable task list inside the todo.txt overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TodoListLayout {
    pub panel: Box2,
    pub list_y: f32,
    pub list_h: f32,
    pub row_h: f32,
    pub visible: usize,
}

/// Size and list metrics for the todo.txt panel at the current window scale.
pub fn todo_list_layout(
    window_w: f32,
    window_h: f32,
    scale: f32,
    extra_bottom: f32,
) -> TodoListLayout {
    let panel = git_panel_box(window_w, window_h, scale, extra_bottom);
    let row_h = 24.0 * scale;
    let list_y = panel.y + 44.0 * scale;
    let list_h = (panel.h - 56.0 * scale).max(0.0);
    let visible = if row_h > 0.0 {
        ((list_h / row_h).floor() as usize).max(1)
    } else {
        1
    };
    TodoListLayout {
        panel,
        list_y,
        list_h,
        row_h,
        visible,
    }
}

/// Layout for the worktree cleanup modal: centered panel plus a row of
/// action buttons along the bottom. `detail_lines` reserves room for the
/// changed-file list.
pub fn worktree_prompt_layout(
    window_w: f32,
    window_h: f32,
    scale: f32,
    detail_lines: usize,
    button_count: usize,
) -> (Box2, Vec<Box2>) {
    let w = (window_w - 60.0 * scale)
        .clamp(340.0 * scale, 560.0 * scale)
        .min(window_w);
    let lines = detail_lines.min(10) as f32;
    let h = (170.0 + lines * 17.0) * scale;
    let h = h.min((window_h - 20.0 * scale).max(80.0 * scale));
    let x = ((window_w - w) / 2.0).floor();
    let y = ((window_h - h) / 2.0).max(8.0 * scale).floor();
    let panel = Box2::new(x, y, w, h);
    let pad = 12.0 * scale;
    let gap = 6.0 * scale;
    let btn_h = 26.0 * scale;
    let count = button_count.max(1) as f32;
    let btn_w = ((w - pad * 2.0 - gap * (count - 1.0)) / count).max(0.0);
    let by = panel.y + panel.h - btn_h - pad;
    let buttons = (0..button_count.max(1))
        .map(|i| Box2::new(panel.x + pad + i as f32 * (btn_w + gap), by, btn_w, btn_h))
        .collect();
    (panel, buttons)
}

/// Action buttons for the right-hand worktree review panel.
pub fn worktree_panel_buttons(panel: Box2, scale: f32, button_count: usize) -> Vec<Box2> {
    let pad = 10.0 * scale;
    let gap = 5.0 * scale;
    let btn_h = 24.0 * scale;
    let count = button_count.max(1) as f32;
    let btn_w = ((panel.w - pad * 2.0 - gap * (count - 1.0)) / count).max(0.0);
    let by = panel.y + panel.h - btn_h - 30.0 * scale;
    (0..button_count.max(1))
        .map(|i| Box2::new(panel.x + pad + i as f32 * (btn_w + gap), by, btn_w, btn_h))
        .collect()
}

/// Whether `(x, y)` is on the todo.txt list's scrollbar track.
pub fn todo_scrollbar_contains(lay: TodoListLayout, x: f32, y: f32, scale: f32) -> bool {
    let track_w = 8.0 * scale;
    x >= lay.panel.x + lay.panel.w - track_w
        && y >= lay.list_y
        && y <= lay.list_y + lay.list_h
        && lay.list_h > 0.0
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
    fn tab_bar_sits_next_to_the_sidebar_when_visible() {
        let sidebar = sidebar_box(700.0, 1.0, 0.0);
        let bar = tab_bar_box(1000.0, 1.0, sidebar.w);
        assert_eq!(bar, Box2::new(SIDEBAR_W, 0.0, 1000.0 - SIDEBAR_W, TOP_BAR));
        assert_eq!(bar.y, sidebar.y);
        assert_eq!(bar.h, TOP_BAR);
        // Tabs are laid out relative to the inset bar.
        let (rects, plus) = tab_layout(&[40.0], bar);
        assert_eq!(rects[0].x, bar.x + 8.0);
        assert_eq!(plus.x, rects[0].x + rects[0].w + TAB_GAP);
        // Without a sidebar the bar fills the window; widths clamp safely.
        assert_eq!(
            tab_bar_box(1000.0, 1.0, 0.0),
            Box2::new(0.0, 0.0, 1000.0, TOP_BAR)
        );
        assert_eq!(
            tab_bar_box(100.0, 1.0, 500.0),
            Box2::new(100.0, 0.0, 0.0, TOP_BAR)
        );
    }

    #[test]
    fn tab_layout_clamps_widths_and_places_plus_button() {
        let bar = chrome(1000.0, 700.0).tab_bar;
        let widths: Vec<f32> = [
            "x",
            "a much longer tab title that should hit the maximum width limit",
        ]
        .iter()
        .map(|t| measure(t))
        .collect();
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
        assert_eq!(
            tab_hit(&rects, plus, rects[0].x + 5.0, bar.h / 2.0),
            TabHit::Tab(0)
        );
        assert_eq!(
            tab_hit(&rects, plus, rects[1].x + 5.0, bar.h / 2.0),
            TabHit::Tab(1)
        );
        assert_eq!(
            tab_hit(&rects, plus, plus.x + 5.0, bar.h / 2.0),
            TabHit::NewTab
        );
        assert_eq!(tab_hit(&rects, plus, 999.0, bar.h / 2.0), TabHit::None);
        assert_eq!(
            tab_hit(&rects, plus, rects[0].x + 5.0, bar.h + 10.0),
            TabHit::None
        );
    }

    #[test]
    fn tab_close_button_sits_inside_the_tab_right_edge() {
        let tab = Box2::new(100.0, 5.0, 140.0, 24.0);
        let close = tab_close_rect(tab, 1.0);
        assert!(close.x >= tab.x && close.y >= tab.y);
        assert!(close.x + close.w <= tab.x + tab.w);
        assert!(close.y + close.h <= tab.y + tab.h);
        assert!(
            close.x > tab.x + tab.w / 2.0,
            "close button is on the right half"
        );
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
    fn list_scroll_clamps_and_wheel_tracks_map_to_rows() {
        assert_eq!(clamp_list_scroll(0, 5, 10), 0);
        assert_eq!(clamp_list_scroll(9, 20, 10), 9);
        assert_eq!(clamp_list_scroll(99, 20, 10), 10);
        assert_eq!(clamp_list_scroll(99, 0, 10), 0);
        assert_eq!(scroll_list(0, -3, 20, 10), 0);
        assert_eq!(scroll_list(0, 3, 20, 10), 3);
        assert_eq!(scroll_list(5, -2, 20, 10), 3);
        assert_eq!(scroll_list(9, 5, 20, 10), 10);
        assert_eq!(scroll_list(0, 3, 5, 10), 0);
        // Top of the track maps to the first row, bottom to the last window.
        assert_eq!(list_scroll_at(0.0, 0.0, 100.0, 10, 20), 0);
        assert_eq!(list_scroll_at(100.0, 0.0, 100.0, 10, 20), 10);
        // Track shorter than the minimum thumb stays at the top.
        assert_eq!(list_scroll_at(10.0, 0.0, 15.0, 5, 10), 0);
        // Non-overflowing or degenerate lists never scroll.
        assert_eq!(list_scroll_at(50.0, 0.0, 100.0, 10, 10), 0);
        assert_eq!(list_scroll_at(50.0, 0.0, 0.0, 10, 20), 0);
        assert_eq!(list_scroll_at(50.0, 0.0, 100.0, 0, 20), 0);
    }

    #[test]
    fn todo_list_layout_reserves_header_hint_and_scrollbar() {
        let lay = todo_list_layout(1000.0, 700.0, 1.0, 0.0);
        assert_eq!(lay.row_h, 24.0);
        assert_eq!(lay.list_y, lay.panel.y + 44.0);
        assert_eq!(lay.list_h, lay.panel.h - 56.0);
        assert_eq!(lay.visible, (lay.list_h / lay.row_h).floor() as usize);
        assert!(todo_scrollbar_contains(
            lay,
            lay.panel.x + lay.panel.w - 4.0,
            lay.list_y + 4.0,
            1.0
        ));
        assert!(!todo_scrollbar_contains(
            lay,
            lay.panel.x + lay.panel.w - 40.0,
            lay.list_y + 4.0,
            1.0
        ));
        assert!(!todo_scrollbar_contains(
            lay,
            lay.panel.x + lay.panel.w - 4.0,
            lay.list_y - 2.0,
            1.0
        ));
        // Scale applies to the row height and geometry.
        let scaled = todo_list_layout(1000.0, 700.0, 2.0, 0.0);
        assert_eq!(scaled.row_h, 48.0);
        assert_eq!(scaled.list_y, scaled.panel.y + 88.0);
        assert_eq!(
            scaled.visible,
            (scaled.list_h / scaled.row_h).floor() as usize
        );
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
    fn context_menu_clamps_to_the_window_and_hits_items() {
        // Opening near the bottom-right flips the panel fully inside.
        let p = context_menu_panel(1050.0, 690.0, 4, 1100.0, 700.0, 1.0);
        assert_eq!(p.w, MENU_WIDTH);
        assert_eq!(p.h, 4.0 * MENU_ITEM_H + 2.0 * MENU_PAD);
        assert!(p.x + p.w <= 1100.0 - 4.0);
        assert!(p.y + p.h <= 700.0 - 4.0);
        // Opening at the top-left keeps the anchor.
        let p = context_menu_panel(50.0, 60.0, 3, 1100.0, 700.0, 1.0);
        assert_eq!((p.x, p.y), (50.0, 60.0));
        // Row hit testing: padding is dead space, rows map in order.
        assert_eq!(context_menu_item_at(p, 100.0, p.y + 2.0, 3, 1.0), None);
        assert_eq!(
            context_menu_item_at(p, 100.0, p.y + 6.0 + 1.0, 3, 1.0),
            Some(0)
        );
        assert_eq!(
            context_menu_item_at(p, 100.0, p.y + 6.0 + 28.0 * 2.0 + 5.0, 3, 1.0),
            Some(2)
        );
        assert_eq!(
            context_menu_item_at(p, 100.0, p.y + 6.0 + 28.0 * 3.0 + 5.0, 3, 1.0),
            None
        );
        assert_eq!(context_menu_item_at(p, 10.0, p.y + 10.0, 3, 1.0), None);
        // Scaled menus keep proportional rows.
        let p2 = context_menu_panel(100.0, 100.0, 2, 2000.0, 1400.0, 2.0);
        assert_eq!(p2.w, MENU_WIDTH * 2.0);
        assert_eq!(
            context_menu_item_at(p2, 150.0, p2.y + 12.0 + 28.0 * 2.0 + 10.0, 2, 2.0),
            Some(1)
        );
    }

    #[test]
    fn scrollbar_pointer_maps_to_scrollback_offset() {
        // 100px tall track, 10 visible rows, 100 scrollback lines.
        assert_eq!(scroll_offset_at(0.0, 0.0, 100.0, 10, 0), 0);
        // At the very top the thumb centre is below the pointer -> clamp to top.
        assert_eq!(scroll_offset_at(0.0, 0.0, 100.0, 10, 100), 100);
        assert_eq!(scroll_offset_at(100.0, 0.0, 100.0, 10, 100), 0);
        // Monotonic: dragging down decreases the offset toward live.
        let mut prev = 101;
        for y in [0.0, 20.0, 40.0, 60.0, 80.0, 100.0] {
            let off = scroll_offset_at(y, 0.0, 100.0, 10, 100);
            assert!(off <= prev, "offset grew while dragging down at y={y}");
            prev = off;
        }
        // Offset respects the track's vertical origin: the midpoint of the
        // track is halfway through the scrollback, the bottom is live.
        assert_eq!(scroll_offset_at(250.0, 200.0, 100.0, 10, 100), 50);
        assert_eq!(scroll_offset_at(400.0, 200.0, 100.0, 10, 100), 0);
        assert_eq!(scroll_offset_at(200.0, 200.0, 100.0, 10, 100), 100);
        // Degenerate geometry never panics.
        assert_eq!(scroll_offset_at(10.0, 0.0, 0.0, 10, 100), 0);
        assert_eq!(scroll_offset_at(10.0, 0.0, 10.0, 0, 100), 0);
        assert_eq!(
            scroll_offset_at(10.0, 0.0, 15.0, 5, 10),
            0,
            "track shorter than minimum thumb"
        );
    }

    #[test]
    fn settings_layout_places_rows_buttons_and_close_inside_panel() {
        let l = settings_layout(1100.0, 700.0, 4, 1.0);
        assert_eq!(l.panel.w, 460.0);
        assert_eq!(l.theme_rows.len(), 4);
        for (i, row) in l.theme_rows.iter().enumerate() {
            assert!(row.x > l.panel.x && row.x + row.w < l.panel.x + l.panel.w);
            assert!(row.y >= l.panel.y);
            if i > 0 {
                assert!(row.y > l.theme_rows[i - 1].y);
            }
        }
        assert!(l.font_minus.x < l.font_plus.x);
        assert!(
            l.font_family_minus.y > l.font_minus.y,
            "font family row is below font size"
        );
        assert!(l.font_family_minus.x < l.font_family_plus.x);
        assert!(
            l.line_minus.y > l.font_family_minus.y,
            "line height row is below font family"
        );
        assert!(l.line_minus.x < l.line_plus.x);
        assert!(
            l.bold_prev.y > l.line_minus.y,
            "bold row is below line height"
        );
        assert!(l.bold_prev.x < l.bold_next.x);
        assert!(
            l.copy_on_select.y > l.bold_prev.y,
            "copy-on-select is below bold"
        );
        assert!(
            l.cursor_blink.y > l.copy_on_select.y,
            "cursor blink is below copy-on-select"
        );
        assert!(
            l.opacity_minus.y > l.cursor_blink.y,
            "opacity is below cursor blink"
        );
        assert!(l.opacity_minus.x < l.opacity_plus.x);
        assert!(
            l.auto_balance_panes.y > l.desktop_notifications.y,
            "auto-balance is below desktop notifications"
        );
        assert!(
            l.default_agent_prev.y > l.auto_balance_panes.y,
            "default agent is below auto-balance"
        );
        assert!(l.default_agent_prev.x < l.default_agent_next.x);
        assert!(
            l.worktree_base.y > l.default_agent_prev.y,
            "worktree base dir is below default agent"
        );
        assert!(l_controls_inside(&l));
        assert!(l.close.x + l.close.w <= l.panel.x + l.panel.w && l.close.y >= l.panel.y);
        // The full 10-theme panel fits inside the default 1100x700 window.
        let ten = settings_layout(1100.0, 700.0, 10, 1.0);
        assert!(
            ten.panel.y >= 0.0 && ten.panel.y + ten.panel.h <= 700.0,
            "10-theme panel must fit in 700px"
        );
        assert!(ten.panel.x >= 0.0 && ten.panel.x + ten.panel.w <= 1100.0);
        // Small windows keep the panel on-screen.
        let small = settings_layout(300.0, 200.0, 4, 1.0);
        assert!(small.panel.w <= 300.0 && small.panel.x >= 0.0 && small.panel.y >= 0.0);
    }

    fn l_controls_inside(l: &SettingsLayout) -> bool {
        let inside = |b: Box2| {
            b.x >= l.panel.x
                && b.x + b.w <= l.panel.x + l.panel.w
                && b.y >= l.panel.y
                && b.y + b.h <= l.panel.y + l.panel.h
        };
        inside(l.font_minus)
            && inside(l.font_plus)
            && inside(l.font_family_minus)
            && inside(l.font_family_plus)
            && inside(l.line_minus)
            && inside(l.line_plus)
            && inside(l.bold_prev)
            && inside(l.bold_next)
            && inside(l.copy_on_select)
            && inside(l.cursor_blink)
            && inside(l.opacity_minus)
            && inside(l.opacity_plus)
            && inside(l.auto_balance_panes)
            && inside(l.default_agent_prev)
            && inside(l.default_agent_next)
            && inside(l.worktree_base)
    }

    #[test]
    fn sidebar_layout_puts_agents_above_sessions_and_footer() {
        let sb = sidebar_box(700.0, 1.0, 0.0);
        let lay = sidebar_layout(sb, 1.0, 16);
        assert!(lay.agents.y > sb.y && lay.agents.h > 0.0);
        assert!(lay.agents.h <= 8.0 * SIDEBAR_AGENT_ROW_H + 0.01);
        assert!(lay.sessions.y > lay.agents.y + lay.agents.h);
        assert!(lay.sessions_title_y > lay.agents.y + lay.agents.h);
        assert!(lay.footer_y > lay.sessions.y + lay.sessions.h);
        assert!(lay.sessions.y + lay.sessions.h <= lay.footer_y);
        // Zero agents leaves the sessions list at the top.
        let empty = sidebar_layout(sb, 1.0, 0);
        assert_eq!(empty.agents.h, 0.0);
        assert!(empty.sessions.y < lay.sessions.y);
        // Tiny windows never underflow.
        let tiny = sidebar_box(50.0, 1.0, 0.0);
        let tiny_lay = sidebar_layout(tiny, 1.0, 16);
        assert!(tiny_lay.agents.h >= 0.0 && tiny_lay.sessions.h >= 0.0);
        assert_eq!(SIDEBAR_REVEAL_FRACTION, 0.10);
    }

    #[test]
    fn agents_settings_layout_fits_rows_tabs_and_controls() {
        let l = agents_settings_layout(1100.0, 700.0, 15, 1.0);
        assert_eq!(l.panel.w, 460.0);
        assert_eq!(l.agent_rows.len(), 15);
        assert!(l.panel.x >= 0.0 && l.panel.x + l.panel.w <= 1100.0);
        assert!(l.panel.y >= 0.0 && l.panel.y + l.panel.h <= 700.0);
        let inside = |b: Box2| {
            b.x >= l.panel.x
                && b.x + b.w <= l.panel.x + l.panel.w
                && b.y >= l.panel.y
                && b.y + b.h <= l.panel.y + l.panel.h
        };
        assert!(inside(l.tab_general) && inside(l.tab_agents) && inside(l.close));
        assert!(inside(l.default_agent_prev) && inside(l.default_agent_next));
        for row in &l.agent_rows {
            assert!(inside(*row));
        }
        // Two columns: rows 0 and 1 share a y, rows 0 and 2 share an x.
        assert_eq!(l.agent_rows[0].y, l.agent_rows[1].y);
        assert!(l.agent_rows[1].x > l.agent_rows[0].x + l.agent_rows[0].w - 0.01);
        assert_eq!(l.agent_rows[0].x, l.agent_rows[2].x);
        assert!(l.agent_rows[2].y > l.agent_rows[0].y);
        // Tabs line up with the general settings overlay.
        let g = settings_layout(1100.0, 700.0, 10, 1.0);
        assert!(g.tab_general.w > 0.0 && g.tab_agents.x > g.tab_general.x);
        assert!(g.tab_agents.x + g.tab_agents.w <= g.close.x);
    }

    #[test]
    fn sidebar_geometry_splits_header_list_and_footer() {
        let sidebar = sidebar_box(700.0, 1.0, 0.0);
        assert_eq!(sidebar, Box2::new(0.0, 0.0, SIDEBAR_W, 700.0 - STATUS_BAR));
        let list = sidebar_list_box(sidebar, 1.0);
        assert_eq!(list.x, 4.0);
        assert_eq!(list.y, SIDEBAR_HEADER);
        assert_eq!(list.y + list.h, sidebar.y + sidebar.h - SIDEBAR_FOOTER);
        // With the special-keys bar open the sidebar ends above both bars.
        let with_bar = sidebar_box(700.0, 1.0, SPECIAL_BAR);
        assert_eq!(with_bar.y + with_bar.h, 700.0 - STATUS_BAR - SPECIAL_BAR);
        // Rows inside the list map to session indices with scrolling.
        assert_eq!(
            list_row_at(list.y, list.h, list.y + 2.0, 0, SIDEBAR_ROW_H),
            Some(0)
        );
        assert_eq!(
            list_row_at(
                list.y,
                list.h,
                list.y + SIDEBAR_ROW_H + 1.0,
                2,
                SIDEBAR_ROW_H
            ),
            Some(3)
        );
        assert_eq!(
            list_row_at(list.y, list.h, list.y - 1.0, 0, SIDEBAR_ROW_H),
            None
        );
        // Tiny windows collapse the list instead of underflowing.
        let tiny = sidebar_box(50.0, 1.0, 0.0);
        let list = sidebar_list_box(tiny, 1.0);
        assert!(list.h >= 0.0);
    }

    #[test]
    fn special_keys_layout_places_buttons_left_to_right_and_hits_them() {
        let area = Box2::new(0.0, 648.0, 600.0, SPECIAL_BAR);
        let widths = vec![20.0, 24.0, 40.0, 40.0, 20.0, 20.0];
        let rects = special_keys_layout(area, &widths, 1.0);
        assert_eq!(rects.len(), widths.len());
        assert_eq!(rects[0].x, 6.0);
        assert_eq!(rects[0].w, 38.0);
        assert_eq!(rects[1].x, 6.0 + 38.0 + 4.0);
        for r in &rects {
            assert_eq!(r.y, area.y + 3.0);
            assert_eq!(r.h, SPECIAL_BAR - 6.0);
        }
        // Hit testing the centre of button 2 and the gap between buttons.
        let b2 = rects[2];
        assert_eq!(
            special_key_at(area, &rects, b2.x + 5.0, b2.y + 5.0),
            Some(2)
        );
        assert_eq!(
            special_key_at(area, &rects, rects[0].x + rects[0].w + 1.0, b2.y + 5.0),
            None
        );
        assert_eq!(special_key_at(area, &rects, b2.x + 5.0, area.y - 1.0), None);
        // Overflowing buttons are pushed outside the area and never hit.
        let many = vec![80.0; 12];
        let rects = special_keys_layout(area, &many, 1.0);
        assert_eq!(rects.len(), 12);
        let last = rects[11];
        assert!(last.x > area.x + area.w);
        assert_eq!(
            special_key_at(area, &rects, last.x + 5.0, last.y + 5.0),
            None
        );
    }

    #[test]
    fn files_panel_sits_on_the_left_and_list_rows_map_to_entries() {
        let p = files_panel_box(1100.0, 700.0, 1.0, 0.0, 0.0);
        assert_eq!(p.x, 6.0);
        assert_eq!(p.w, 360.0);
        assert_eq!(p.y, 40.0);
        assert_eq!(p.y + p.h, 700.0 - 22.0 - 6.0);
        let p = files_panel_box(500.0, 300.0, 1.0, 0.0, 0.0);
        assert_eq!(p.w, 220.0);
        // With the special-keys bar open the panel ends above both bars.
        let with_bar = files_panel_box(1100.0, 700.0, 1.0, SPECIAL_BAR, 0.0);
        assert_eq!(with_bar.y + with_bar.h, 700.0 - 22.0 - SPECIAL_BAR - 6.0);
        // With the sidebar open the explorer shifts right by its width.
        let inset = SIDEBAR_W;
        let with_sidebar = files_panel_box(1100.0, 700.0, 1.0, 0.0, inset);
        assert_eq!(with_sidebar.x, inset + 6.0);
        assert!(with_sidebar.x + with_sidebar.w <= 1100.0);
        assert_eq!(list_row_at(100.0, 200.0, 100.0, 0, 22.0), Some(0));
        assert_eq!(list_row_at(100.0, 200.0, 121.0, 0, 22.0), Some(0));
        assert_eq!(list_row_at(100.0, 200.0, 122.0, 3, 22.0), Some(4));
        assert_eq!(list_row_at(100.0, 200.0, 99.0, 0, 22.0), None);
        assert_eq!(list_row_at(100.0, 200.0, 300.0, 0, 22.0), None);
        assert_eq!(list_row_at(100.0, 200.0, 150.0, 0, 0.0), None);
    }

    #[test]
    fn dir_picker_is_centered_with_input_and_scrolling_list_inside_panel() {
        let l = dir_picker_layout(1100.0, 700.0, 1.0);
        assert_eq!(l.panel.w, 560.0);
        assert_eq!(l.panel.h, 460.0);
        assert_eq!(l.panel.x, 270.0);
        assert_eq!(l.panel.y, 120.0);
        assert!(l.input.x >= l.panel.x && l.input.x + l.input.w <= l.panel.x + l.panel.w);
        assert!(l.list.y > l.input.y + l.input.h);
        assert!(l.list.y + l.list.h <= l.panel.y + l.panel.h);
        assert_eq!(l.row_h, 26.0);
        assert_eq!(l.visible, 13);
        // Small windows shrink the panel and keep it on-screen.
        let small = dir_picker_layout(300.0, 200.0, 1.0);
        assert_eq!(small.panel.x, 10.0);
        assert_eq!(small.panel.y, 10.0);
        assert!(small.panel.w <= 300.0 && small.panel.h <= 200.0);
        assert!(small.panel.x + small.panel.w <= 300.0 && small.panel.y + small.panel.h <= 200.0);
        // HiDPI scales everything.
        let hidpi = dir_picker_layout(2200.0, 1400.0, 2.0);
        assert_eq!(hidpi.panel.w, 1120.0);
        assert_eq!(hidpi.row_h, 52.0);
    }

    #[test]
    fn git_panel_sits_on_the_right_between_the_bars() {
        let p = git_panel_box(1100.0, 700.0, 1.0, 0.0);
        assert_eq!(p.w, 420.0);
        assert_eq!(p.x + p.w, 1100.0 - 6.0);
        assert_eq!(p.y, 40.0);
        assert_eq!(p.y + p.h, 700.0 - 22.0 - 6.0);
        // Narrow windows clamp to a usable fraction without leaving the window.
        let p = git_panel_box(400.0, 300.0, 1.0, 0.0);
        assert_eq!(p.w, 240.0);
        assert_eq!(
            git_panel_box(1100.0, 700.0, 1.0, SPECIAL_BAR).y
                + git_panel_box(1100.0, 700.0, 1.0, SPECIAL_BAR).h,
            700.0 - 22.0 - SPECIAL_BAR - 6.0
        );
        assert!(p.x >= 0.0 && p.x + p.w <= 400.0);
        // HiDPI scaling scales the panel.
        let p2 = git_panel_box(2200.0, 1400.0, 2.0, 0.0);
        assert_eq!(p2.w, 840.0);
    }

    #[test]
    fn git_panel_layout_fits_toolbar_tabs_and_content_inside_panel() {
        let lay = git_panel_layout(1100.0, 700.0, 1.0, 0.0);
        assert_eq!(lay.toolbar.len(), 5);
        assert_eq!(lay.tabs.len(), 3);
        for rect in lay.toolbar.iter().chain(lay.tabs.iter()) {
            assert!(rect.x >= lay.panel.x && rect.x + rect.w <= lay.panel.x + lay.panel.w + 0.01);
            assert!(rect.y >= lay.panel.y && rect.y + rect.h <= lay.panel.y + lay.panel.h);
        }
        assert!(lay.content.y > lay.tabs[0].y + lay.tabs[0].h);
        assert!(lay.content.y + lay.content.h <= lay.footer.y);
        assert!(lay.footer.y + lay.footer.h <= lay.panel.y + lay.panel.h);
        assert_eq!(git_footer_actions(lay.footer, 1.0, 4).len(), 4);
        let (stage, discard) = git_file_action_boxes(Box2::new(10.0, 10.0, 200.0, 22.0), 1.0);
        assert!(stage.x < discard.x && discard.x + discard.w <= 210.0);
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

    #[test]
    fn settings_tabs_fit_all_pages_and_new_layouts_stay_on_screen() {
        let g = settings_layout(1100.0, 700.0, 4, 1.0);
        assert_eq!(SETTINGS_TABS.len(), 7);
        let tabs = settings_tab_boxes_all(g.panel, 1.0);
        assert!(tabs[0].x >= g.panel.x + 80.0);
        for pair in tabs.windows(2) {
            assert!(pair[1].x > pair[0].x);
            assert!(pair[1].x + pair[1].w <= g.close.x + 0.01);
        }
        for l in [
            list_settings_layout(1100.0, 700.0, 1.0, 3),
            list_settings_layout(1100.0, 700.0, 1.0, 30),
        ] {
            assert!(l.panel.x >= 0.0 && l.panel.x + l.panel.w <= 1100.0);
            assert!(l.panel.y >= 0.0 && l.panel.y + l.panel.h <= 700.0);
            assert_eq!(l.rows.len(), l.visible);
            assert!(l.visible <= l.max_visible);
            for r in &l.rows {
                assert!(r.row.x >= l.panel.x && r.delete.x + r.delete.w <= l.panel.x + l.panel.w);
                assert!(r.row.x + r.row.w <= r.edit.x);
            }
            assert!(l.close.x + l.close.w <= l.panel.x + l.panel.w);
            assert!(l.add.x + l.add.w <= l.panel.x + l.panel.w);
        }
        let k = keybindings_settings_layout(1100.0, 700.0, 1.0, 55);
        assert_eq!(k.rows.len(), k.max_visible);
        assert!(k.panel.y >= 0.0 && k.panel.y + k.panel.h <= 700.0);
        assert!(k.reset_all.y > k.list.y + k.list.h - 0.01);
        let f = form_layout(1100.0, 700.0, 1.0, &[30.0, 30.0, 120.0]);
        assert_eq!(f.fields.len(), 3);
        assert!(f.fields[2].h > f.fields[0].h);
        assert!(f.fields[2].y + f.fields[2].h < f.footer_y + 20.0);
        let small = form_layout(300.0, 200.0, 1.0, &[30.0, 200.0]);
        assert!(
            small.panel.w <= 300.0
                && small.panel.h <= 200.0
                && small.panel.x >= 0.0
                && small.panel.y >= 0.0
        );
    }

    #[test]
    fn updates_settings_layout_keeps_controls_and_notes_inside_panel() {
        let l = updates_settings_layout(1100.0, 700.0, 1.0);
        assert_eq!(l.panel.w, 580.0);
        assert_eq!(l.panel.h, UPDATES_SETTINGS_H);
        assert!(l.panel.x >= 0.0 && l.panel.x + l.panel.w <= 1100.0);
        assert!(l.panel.y >= 0.0 && l.panel.y + l.panel.h <= 700.0);
        let inside = |b: Box2| {
            b.x >= l.panel.x
                && b.x + b.w <= l.panel.x + l.panel.w
                && b.y >= l.panel.y
                && b.y + b.h <= l.panel.y + l.panel.h
        };
        assert!(inside(l.notes) && inside(l.check) && inside(l.install) && inside(l.close));
        assert!(l.notes.y > l.tabs[0].y + l.tabs[0].h);
        assert!(l.check.y > l.notes.y + l.notes.h);
        assert!(l.install.x > l.check.x + l.check.w);
        assert_eq!(l.tabs.len(), SETTINGS_TABS.len());
        let hidpi = updates_settings_layout(2200.0, 1400.0, 2.0);
        assert_eq!(hidpi.panel.w, 1160.0);
        assert_eq!(hidpi.panel.h, UPDATES_SETTINGS_H * 2.0);
    }

    #[test]
    fn worktree_prompt_layout_centers_panel_and_buttons_inside() {
        let (panel, buttons) = worktree_prompt_layout(1000.0, 700.0, 1.0, 4, 4);
        assert!(panel.x > 0.0 && panel.y > 0.0);
        assert!(panel.x + panel.w < 1000.0 && panel.y + panel.h < 700.0);
        assert_eq!(buttons.len(), 4);
        for b in &buttons {
            assert!(b.x >= panel.x && b.x + b.w <= panel.x + panel.w + 0.01);
            assert!(b.y >= panel.y && b.y + b.h <= panel.y + panel.h + 0.01);
            assert!(b.w > 0.0 && b.h > 0.0);
        }
        let panel_buttons = worktree_panel_buttons(panel, 1.0, 4);
        assert_eq!(panel_buttons.len(), 4);
        assert!(panel_buttons[0].y < panel.y + panel.h);
    }
}
