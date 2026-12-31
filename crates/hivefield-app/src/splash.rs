//! Welcome/splash screen geometry and helpers (pure, unit-testable).
//!
//! Mirrors the old Tauri welcome screen: continue the saved workspace, start a
//! quick session in the current directory, browse/forget recent projects, or
//! skip into a fresh session. Drawing lives in `app.rs`; everything here is
//! layout and formatting so clicks and rendering share the same boxes.

use crate::ui::Box2;

pub const INNER_W: f32 = 620.0;
pub const PAD_X: f32 = 24.0;
pub const PAD_TOP: f32 = 48.0;
pub const PAD_BOTTOM: f32 = 40.0;
pub const SECTION_GAP: f32 = 24.0;
pub const BRAND_H: f32 = 46.0;
pub const RESUME_H: f32 = 50.0;
pub const QUICK_H: f32 = 32.0;
pub const RECENT_ROW_H: f32 = 54.0;
pub const RECENT_GAP: f32 = 6.0;
pub const SKIP_H: f32 = 28.0;

/// What a click on the splash screen activates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplashHit {
    Resume,
    Quick(usize),
    Recent(usize),
    Forget(usize),
    Skip,
}

/// Geometry of every interactive splash element. `scroll` shifts the whole
/// column up; `total_h`/`max_scroll` drive wheel scrolling.
#[derive(Clone, Debug)]
pub struct SplashLayout {
    pub inner: Box2,
    pub logo: Box2,
    pub resume: Box2,
    pub cwd_card: Box2,
    pub quick: Vec<Box2>,
    pub recent_top: f32,
    pub recent_rows: Vec<Box2>,
    pub forget: Vec<Box2>,
    pub skip: Box2,
    #[allow(dead_code)]
    pub total_h: f32,
    pub max_scroll: f32,
}

impl SplashLayout {
    /// Compute the welcome column for a window of `width` x `height` logical
    /// pixels at UI `scale`. `quick_widths` are the measured label widths for
    /// the quick-start buttons; `recent_count` is the number of recent-project
    /// rows (excluding the current directory, which is shown separately).
    pub fn compute(
        width: f32,
        height: f32,
        scale: f32,
        quick_widths: &[f32],
        recent_count: usize,
        skip_width: f32,
        scroll: f32,
    ) -> Self {
        let pad_x = PAD_X * scale;
        let inner_w = INNER_W * scale;
        let inner_w = inner_w.min((width - 2.0 * pad_x).max(0.0));
        let x = ((width - inner_w) / 2.0).floor();
        let mut y = PAD_TOP * scale - scroll;

        // Brand row: logo + name/tagline.
        let logo = Box2::new(x, y, BRAND_H * scale, BRAND_H * scale);
        y += BRAND_H * scale + SECTION_GAP * scale;

        // Continue section: heading (11px + 8px margin), button, hint.
        y += 23.0 * scale;
        let resume = Box2::new(x, y, inner_w, RESUME_H * scale);
        y += RESUME_H * scale + 22.0 * scale + SECTION_GAP * scale;

        // Current directory card: heading + card padding/name/path/actions.
        y += 23.0 * scale;
        let card_x = x;
        let card_top = y;
        let card_pad = 14.0 * scale;
        let actions_top = y + card_pad + 21.0 * scale + 6.0 * scale + 17.0 * scale + 10.0 * scale;
        let avail_w = (inner_w - 2.0 * card_pad).max(0.0);
        let gap = 8.0 * scale;
        let btn_pad = 14.0 * scale;
        let mut rows: Vec<Vec<(usize, f32)>> = Vec::new();
        let mut row: Vec<(usize, f32)> = Vec::new();
        let mut row_w = 0.0f32;
        for (i, tw) in quick_widths.iter().enumerate() {
            let mut w = *tw + 2.0 * btn_pad;
            if w > avail_w {
                w = avail_w;
            }
            let needed = if row.is_empty() { w } else { row_w + gap + w };
            if !row.is_empty() && needed > avail_w {
                rows.push(std::mem::take(&mut row));
                row_w = 0.0;
            }
            if row.is_empty() {
                row_w = w;
            } else {
                row_w += gap + w;
            }
            row.push((i, w));
        }
        if !row.is_empty() {
            rows.push(row);
        }
        let action_rows = rows.len().max(1) as f32;
        let quick_top = actions_top;
        let quick_h = action_rows * QUICK_H * scale + (action_rows - 1.0) * gap;
        let card_h = (quick_top - y) + quick_h + card_pad;
        let cwd_card = Box2::new(card_x, card_top, inner_w, card_h);
        let mut quick = vec![Box2::new(0.0, 0.0, 0.0, 0.0); quick_widths.len()];
        for (r, items) in rows.iter().enumerate() {
            let mut bx = card_x + card_pad;
            let by = quick_top + r as f32 * (QUICK_H * scale + gap);
            for (i, w) in items {
                quick[*i] = Box2::new(bx, by, *w, QUICK_H * scale);
                bx += *w + gap;
            }
        }
        y += card_h + SECTION_GAP * scale;

        // Recent projects heading + rows (or the empty-state line).
        y += 23.0 * scale;
        let recent_top = y;
        let row_h = RECENT_ROW_H * scale;
        let gap = RECENT_GAP * scale;
        let mut recent_rows = Vec::with_capacity(recent_count);
        let mut forget = Vec::with_capacity(recent_count);
        if recent_count == 0 {
            y += 18.0 * scale;
        } else {
            for i in 0..recent_count {
                let ry = y + i as f32 * (row_h + gap);
                let row = Box2::new(x, ry, inner_w, row_h);
                let size = 24.0 * scale;
                let fb = Box2::new(
                    row.x + row.w - size - 10.0 * scale,
                    row.y + (row.h - size) / 2.0,
                    size,
                    size,
                );
                recent_rows.push(row);
                forget.push(fb);
            }
            y += recent_count as f32 * row_h + (recent_count.saturating_sub(1)) as f32 * gap;
        }
        y += 16.0 * scale;

        // Skip link.
        let skip = Box2::new(
            x,
            y,
            (skip_width + 16.0 * scale).min(inner_w),
            SKIP_H * scale,
        );
        y += SKIP_H * scale + PAD_BOTTOM * scale;

        let total_h = y + scroll;
        let max_scroll = (total_h - (height - PAD_BOTTOM * scale).max(0.0)).max(0.0);
        Self {
            inner: Box2::new(x, 0.0, inner_w, height),
            logo,
            resume,
            cwd_card,
            quick,
            recent_top,
            recent_rows,
            forget,
            skip,
            total_h,
            max_scroll,
        }
    }

    /// Hit-test a pointer position against the splash controls.
    pub fn hit(&self, x: f32, y: f32) -> Option<SplashHit> {
        if self.resume.contains(x, y) {
            return Some(SplashHit::Resume);
        }
        if let Some(i) = self.quick.iter().position(|b| b.contains(x, y)) {
            return Some(SplashHit::Quick(i));
        }
        for i in 0..self.recent_rows.len() {
            if self
                .forget
                .get(i)
                .map(|b| b.contains(x, y))
                .unwrap_or(false)
            {
                return Some(SplashHit::Forget(i));
            }
            if self
                .recent_rows
                .get(i)
                .map(|b| b.contains(x, y))
                .unwrap_or(false)
            {
                return Some(SplashHit::Recent(i));
            }
        }
        if self.skip.contains(x, y) {
            return Some(SplashHit::Skip);
        }
        None
    }
}

/// Last path segment for a directory label.
pub fn short_label(cwd: &str) -> String {
    let last = cwd.split(['/', '\\']).rfind(|s| !s.is_empty());
    last.unwrap_or(cwd).to_string()
}

/// Relative "time ago" label for a last-opened timestamp (epoch ms).
pub fn time_ago(epoch_ms: u64, now_ms: u64) -> String {
    if epoch_ms == 0 {
        return "never".to_string();
    }
    if now_ms <= epoch_ms {
        return "just now".to_string();
    }
    let diff = now_ms - epoch_ms;
    let minutes = diff / 60_000;
    if minutes < 1 {
        return "just now".to_string();
    }
    if minutes < 60 {
        return format!("{minutes}m ago");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    let days = hours / 24;
    if days < 7 {
        return if days == 1 {
            "yesterday".to_string()
        } else {
            format!("{days}d ago")
        };
    }
    let weeks = days / 7;
    if weeks < 5 {
        return format!("{weeks}w ago");
    }
    format_date(epoch_ms)
}

/// Format epoch milliseconds as `Mon D, YYYY` without pulling in a date crate.
fn format_date(epoch_ms: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = (epoch_ms / 86_400_000) as i64;
    // Howard Hinnant's civil_from_days: days since 1970-01-01 -> (y, m, d).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{} {}, {}", MONTHS[(m - 1) as usize], d, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_label_uses_last_segment() {
        assert_eq!(short_label("/home/user/project"), "project");
        assert_eq!(short_label("/home/user/project/"), "project");
        assert_eq!(short_label("C:\\work\\repo"), "repo");
        assert_eq!(short_label("/"), "/");
    }

    #[test]
    fn time_ago_formats_relative_and_absolute_dates() {
        let now = 1_800_000_000_000u64;
        assert_eq!(time_ago(0, now), "never");
        assert_eq!(time_ago(now, now), "just now");
        assert_eq!(time_ago(now - 30_000, now), "just now");
        assert_eq!(time_ago(now - 5 * 60_000, now), "5m ago");
        assert_eq!(time_ago(now - 3 * 3_600_000, now), "3h ago");
        assert_eq!(time_ago(now - 30 * 3_600_000, now), "yesterday");
        assert_eq!(time_ago(now - 3 * 86_400_000, now), "3d ago");
        assert_eq!(time_ago(now - 14 * 86_400_000, now), "2w ago");
        // Older than five weeks falls back to a calendar date.
        let old = time_ago(now - 400 * 86_400_000, now);
        assert!(
            old.contains(",") && old.len() >= 11,
            "unexpected date {old}"
        );
        assert_eq!(format_date(0), "Jan 1, 1970");
    }

    #[test]
    fn layout_places_sections_and_hit_tests_controls() {
        let widths = vec![90.0, 80.0, 70.0];
        let lay = SplashLayout::compute(1100.0, 700.0, 1.0, &widths, 2, 220.0, 0.0);
        assert_eq!(lay.inner.w, 620.0);
        assert_eq!(lay.inner.x, 240.0);
        assert_eq!(lay.resume.w, 620.0);
        assert_eq!(lay.resume.h, RESUME_H);
        assert!(lay.logo.x == lay.inner.x && lay.logo.w == BRAND_H);
        assert_eq!(lay.quick.len(), 3);
        assert!(lay.quick[0].y > lay.resume.y);
        assert!(lay.recent_rows.len() == 2);
        assert!(lay.cwd_card.y > lay.resume.y);
        assert!(lay.cwd_card.y + lay.cwd_card.h < lay.recent_top);
        assert!(lay.recent_rows[0].y >= lay.recent_top);
        assert!(lay.skip.y > lay.recent_rows[1].y);
        // Hit testing each control.
        assert_eq!(
            lay.hit(lay.resume.x + 5.0, lay.resume.y + 5.0),
            Some(SplashHit::Resume)
        );
        assert_eq!(
            lay.hit(lay.quick[1].x + 5.0, lay.quick[1].y + 5.0),
            Some(SplashHit::Quick(1))
        );
        assert_eq!(
            lay.hit(lay.recent_rows[0].x + 30.0, lay.recent_rows[0].y + 5.0),
            Some(SplashHit::Recent(0))
        );
        assert_eq!(
            lay.hit(lay.forget[1].x + 5.0, lay.forget[1].y + 5.0),
            Some(SplashHit::Forget(1))
        );
        assert_eq!(
            lay.hit(lay.skip.x + 5.0, lay.skip.y + 5.0),
            Some(SplashHit::Skip)
        );
        assert_eq!(lay.hit(5.0, 5.0), None);
    }

    #[test]
    fn layout_wraps_quick_buttons_and_scrolls_tall_content() {
        let widths = vec![250.0, 250.0, 250.0];
        let lay = SplashLayout::compute(800.0, 500.0, 1.0, &widths, 12, 200.0, 0.0);
        // Buttons wrap at the card width instead of overflowing.
        assert!(lay.quick[0].y == lay.quick[1].y || lay.quick[1].y > lay.quick[0].y);
        assert!(lay
            .quick
            .iter()
            .all(|b| b.x + b.w <= lay.inner.x + lay.inner.w + 0.01));
        assert!(lay.max_scroll > 0.0, "many recents should scroll");
        let scrolled = SplashLayout::compute(800.0, 500.0, 1.0, &widths, 12, 200.0, 100.0);
        assert_eq!(scrolled.resume.y, lay.resume.y - 100.0);
        assert_eq!(scrolled.total_h, lay.total_h);
        // Small windows shrink the inner column instead of overflowing.
        let small = SplashLayout::compute(320.0, 240.0, 1.0, &widths, 0, 200.0, 0.0);
        assert_eq!(small.inner.w, 272.0);
        assert_eq!(small.max_scroll, (small.total_h - 200.0).max(0.0));
    }
}
