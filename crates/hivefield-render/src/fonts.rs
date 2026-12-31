//! Font loading, shaping, rasterisation and the glyph cache.
//!
//! `cosmic-text` handles font discovery, fallback and shaping; `swash` (via
//! cosmic-text's `SwashCache`) rasterises glyphs to 8-bit masks or colour
//! bitmaps, which we pack into an [`Atlas`].

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent,
    Weight,
};
use hivefield_gfx::{AddressMode, FilterMode, TextureDesc, TextureFormat};

use crate::atlas::Atlas;

/// Small non-cryptographic hasher for the glyph/metric caches. The hot
/// per-cell glyph lookup happens tens of thousands of times per frame, so the
/// default SipHash cost actually matters; these maps are internal and never
/// exposed to untrusted keys.
#[derive(Default)]
struct FastHasher {
    hash: u64,
}

impl FastHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    fn write(&mut self, bytes: &[u8]) {
        let (chunks, remainder) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.add(u64::from_le_bytes(*chunk));
        }
        let mut rest = 0u64;
        for (i, &b) in remainder.iter().enumerate() {
            rest |= (b as u64) << (i * 8);
        }
        self.add(rest);
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontRole {
    /// Fixed-pitch terminal font.
    Terminal = 0,
    /// UI / chrome font (proportional by default).
    Ui = 1,
}

impl FontRole {
    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
    role: FontRole,
    text: Box<str>,
    px10: u32,
    weight: u16,
    italic: bool,
}

/// One rasterised piece of a glyph (a cluster can shape into several).
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphPart {
    pub uv: [f32; 4],
    pub offset: [f32; 2],
    pub size: [f32; 2],
    /// Colour bitmap (emoji): tint with white, not the text colour.
    pub color: bool,
    /// Byte range of the cluster this glyph came from in the shaped text.
    pub cluster_start: usize,
    pub cluster_end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlyphEntry {
    pub parts: Vec<GlyphPart>,
    pub advance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    /// Advance width of one monospace cell.
    pub width: f32,
    /// Line height in pixels (font size times line height).
    pub height: f32,
    /// Baseline offset from the top of the cell.
    pub ascent: f32,
}

/// Allocation-free key for the hot path: single-character glyphs (nearly all
/// terminal and UI cells) bypass the `Box<str>` key entirely.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SingleGlyphKey {
    role: FontRole,
    ch: char,
    px10: u32,
    weight: u16,
    italic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MetricsKey {
    role: FontRole,
    px10: u32,
    weight: u16,
}

struct CachedMetrics {
    width: f32,
    ascent: f32,
}

/// One rasterised bitmap packed into the atlas, shared by every shaped run
/// that uses the same glyph image (via cosmic-text's cache key).
#[derive(Clone, Copy)]
struct AtlasGlyph {
    uv: [f32; 4],
}

struct PendingGlyph {
    ox: i32,
    oy: i32,
    w: u32,
    h: u32,
    color: bool,
    pixels: Option<Vec<u8>>,
    cache_key: CacheKey,
    cluster_start: usize,
    cluster_end: usize,
}

/// Upper bound on distinct multi-character shaped runs kept in memory. Single
/// character glyphs live in their own bounded cache; run entries are cleared
/// wholesale when this fills so dynamic terminal text cannot grow forever.
const MAX_RUN_CACHE: usize = 2048;

pub struct Fonts {
    font_system: FontSystem,
    swash: SwashCache,
    glyphs: FastMap<GlyphKey, Rc<GlyphEntry>>,
    single: FastMap<SingleGlyphKey, Rc<GlyphEntry>>,
    /// Atlas regions keyed by the underlying glyph image, so the same glyph
    /// shape is only rasterised once even when it appears in many ligature
    /// runs / clusters with different surrounding text.
    atlas_glyphs: FastMap<CacheKey, AtlasGlyph>,
    metrics: FastMap<MetricsKey, CachedMetrics>,
    families: [Option<String>; 2],
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new()
    }
}

impl Fonts {
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash: SwashCache::new(),
            glyphs: FastMap::default(),
            single: FastMap::default(),
            atlas_glyphs: FastMap::default(),
            metrics: FastMap::default(),
            families: [None, None],
        }
    }

    /// Override the font family for a role (`None` = default monospace / sans).
    pub fn set_family(&mut self, role: FontRole, family: Option<&str>) {
        let idx = role.index();
        let next = family.filter(|f| !f.trim().is_empty());
        let unchanged = match (&self.families[idx], next) {
            (None, None) => true,
            (Some(current), Some(next)) => current == next,
            _ => false,
        };
        if !unchanged {
            self.families[idx] = next.map(str::to_string);
            self.clear_cache();
        }
    }

    pub fn clear_cache(&mut self) {
        self.glyphs.clear();
        self.single.clear();
        self.atlas_glyphs.clear();
        self.metrics.clear();
    }

    /// Monospace font families known to the font database, sorted
    /// case-insensitively and de-duplicated. Used by the font picker.
    pub fn monospace_families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .font_system
            .db()
            .faces()
            .filter(|f| f.monospaced)
            .flat_map(|f| f.families.iter().map(|(name, _)| name.clone()))
            .collect();
        names.sort_by(|a, b| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        names.dedup();
        names
    }

    pub fn cached_glyph_count(&self) -> usize {
        self.glyphs.len() + self.single.len()
    }

    fn attrs_for<'a>(
        family_name: Option<&'a str>,
        role: FontRole,
        weight: u16,
        italic: bool,
    ) -> Attrs<'a> {
        let family = match (family_name, role) {
            (Some(name), _) => Family::Name(name),
            (None, FontRole::Terminal) => Family::Monospace,
            (None, FontRole::Ui) => Family::SansSerif,
        };
        let mut attrs = Attrs::new().family(family).weight(Weight(weight));
        if italic {
            attrs = attrs.style(Style::Italic);
        }
        attrs
    }

    /// Rasterise (or fetch) a glyph cluster, allocating its bitmap in `atlas`.
    ///
    /// `px` is the font size in pixels. `atlas_full` is set when the atlas had
    /// no room, telling the caller to reset the cache and atlas and retry.
    #[allow(clippy::too_many_arguments)]
    pub fn glyph(
        &mut self,
        atlas: &mut Atlas,
        role: FontRole,
        text: &str,
        px: f32,
        weight: u16,
        italic: bool,
        atlas_full: &mut bool,
    ) -> Rc<GlyphEntry> {
        let px10 = (px * 10.0).round() as u32;
        let mut chars = text.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            let single_key = SingleGlyphKey {
                role,
                ch,
                px10,
                weight,
                italic,
            };
            if let Some(entry) = self.single.get(&single_key) {
                return entry.clone();
            }
            let key = GlyphKey {
                role,
                text: text.into(),
                px10,
                weight,
                italic,
            };
            let entry = self.rasterize(atlas, &key, px, atlas_full);
            let rc = Rc::new(entry);
            if !*atlas_full {
                self.single.insert(single_key, rc.clone());
            }
            return rc;
        }
        let key = GlyphKey {
            role,
            text: text.into(),
            px10,
            weight,
            italic,
        };
        if let Some(entry) = self.glyphs.get(&key) {
            return entry.clone();
        }
        let entry = self.rasterize(atlas, &key, px, atlas_full);
        let rc = Rc::new(entry);
        if !*atlas_full {
            if self.glyphs.len() >= MAX_RUN_CACHE {
                self.glyphs.clear();
            }
            self.glyphs.insert(key, rc.clone());
        }
        rc
    }

    fn rasterize(
        &mut self,
        atlas: &mut Atlas,
        key: &GlyphKey,
        px: f32,
        atlas_full: &mut bool,
    ) -> GlyphEntry {
        let family_name = self.families[key.role.index()].clone();
        let attrs = Self::attrs_for(family_name.as_deref(), key.role, key.weight, key.italic);
        let line_height = px * 1.4;
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(px, line_height));
        buffer.set_size(None, None);
        buffer.set_text(&key.text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.font_system, false);
        let Some(run) = buffer.layout_runs().next() else {
            return GlyphEntry {
                parts: Vec::new(),
                advance: 0.0,
            };
        };
        let advance = run.line_w;
        let mut parts = Vec::new();
        let baseline = run.line_y;
        // Collect physical glyphs/images first so the font_system borrow ends
        // before touching the atlas.
        let mut images: Vec<PendingGlyph> = Vec::new();
        for glyph in run.glyphs {
            let cluster = (glyph.start, glyph.end);
            let physical = glyph.physical((0.0, 0.0), 1.0);
            let _ = baseline;
            let Some(image) = self
                .swash
                .get_image(&mut self.font_system, physical.cache_key)
            else {
                continue;
            };
            let (w, h) = (image.placement.width, image.placement.height);
            if w == 0 || h == 0 {
                continue;
            }
            let color = matches!(image.content, SwashContent::Color);
            // Only decode/copy the bitmap when this glyph image is not already
            // in the atlas: shaped runs with different text but the same
            // underlying glyphs share one atlas region.
            let pixels = if self.atlas_glyphs.contains_key(&physical.cache_key) {
                None
            } else {
                Some(match image.content {
                    SwashContent::Mask => {
                        let mut px = Vec::with_capacity((w * h * 4) as usize);
                        for &m in &image.data {
                            px.extend_from_slice(&[m, m, m, 255]);
                        }
                        px
                    }
                    SwashContent::Color => image.data.clone(),
                    SwashContent::SubpixelMask => {
                        let mut px = Vec::with_capacity((w * h * 4) as usize);
                        for chunk in image.data.as_chunks::<3>().0 {
                            let m = chunk[0].max(chunk[1]).max(chunk[2]);
                            px.extend_from_slice(&[m, m, m, 255]);
                        }
                        px
                    }
                })
            };
            let ox = physical.x + image.placement.left;
            // `placement.top` is the distance above the baseline (positive = up).
            let oy = physical.y - image.placement.top;
            images.push(PendingGlyph {
                ox,
                oy,
                w,
                h,
                color,
                pixels,
                cache_key: physical.cache_key,
                cluster_start: cluster.0,
                cluster_end: cluster.1,
            });
        }
        for pending in images {
            let uv = match self.atlas_glyphs.get(&pending.cache_key) {
                Some(glyph) => glyph.uv,
                None => {
                    let Some(pixels) = pending.pixels else {
                        continue;
                    };
                    let Some(region) = atlas.alloc(pending.w, pending.h) else {
                        *atlas_full = true;
                        return GlyphEntry {
                            parts: Vec::new(),
                            advance,
                        };
                    };
                    atlas.write(region, &pixels);
                    let inv_w = 1.0 / atlas.width as f32;
                    let inv_h = 1.0 / atlas.height as f32;
                    let uv = [
                        region.x as f32 * inv_w,
                        region.y as f32 * inv_h,
                        (region.x + region.width) as f32 * inv_w,
                        (region.y + region.height) as f32 * inv_h,
                    ];
                    self.atlas_glyphs
                        .insert(pending.cache_key, AtlasGlyph { uv });
                    uv
                }
            };
            parts.push(GlyphPart {
                uv,
                offset: [pending.ox as f32, pending.oy as f32],
                size: [pending.w as f32, pending.h as f32],
                color: pending.color,
                cluster_start: pending.cluster_start,
                cluster_end: pending.cluster_end,
            });
        }
        GlyphEntry { parts, advance }
    }

    /// Advance width of a single-line string in the given role/size.
    pub fn measure(
        &mut self,
        role: FontRole,
        text: &str,
        px: f32,
        weight: u16,
        italic: bool,
        atlas: &mut Atlas,
    ) -> f32 {
        let mut width = 0.0;
        let mut full = false;
        for ch in text.chars() {
            let mut buf = [0u8; 4];
            let s: &str = ch.encode_utf8(&mut buf);
            let entry = self.glyph(atlas, role, s, px, weight, italic, &mut full);
            width += entry.advance;
        }
        width
    }

    /// Metrics for a fixed-pitch terminal grid: cell width from the terminal
    /// font's `M` advance, cell height = `px * line_height` rounded up, ascent
    /// from the shaped baseline.
    pub fn cell_metrics(
        &mut self,
        atlas: &mut Atlas,
        px: f32,
        weight: u16,
        line_height: f32,
    ) -> CellMetrics {
        let key = MetricsKey {
            role: FontRole::Terminal,
            px10: (px * 10.0).round() as u32,
            weight,
        };
        let (width, ascent) = match self.metrics.get(&key) {
            Some(m) => (m.width, m.ascent),
            None => {
                let mut full = false;
                let entry =
                    self.glyph(atlas, FontRole::Terminal, "M", px, weight, false, &mut full);
                let width = if entry.advance > 0.0 {
                    entry.advance
                } else {
                    px * 0.6
                };
                // Baseline: bottom of the M bitmap sits on the baseline.
                let ascent = entry
                    .parts
                    .iter()
                    .map(|p| p.offset[1] + p.size[1])
                    .fold(0.0f32, f32::max);
                let ascent = if ascent > 0.0 { ascent } else { px * 0.8 };
                if !full {
                    self.metrics.insert(key, CachedMetrics { width, ascent });
                }
                (width, ascent)
            }
        };
        let height = (px * line_height).max(px).ceil();
        CellMetrics {
            width,
            height,
            ascent,
        }
    }

    /// UTF-8 baseline metrics for the UI font at `px`, for positioning text
    /// drawn with [`crate::Renderer::draw_text`].
    pub fn ui_baseline(&mut self, atlas: &mut Atlas, px: f32, weight: u16) -> f32 {
        let mut full = false;
        let entry = self.glyph(atlas, FontRole::Ui, "Mg", px, weight, false, &mut full);
        let bottom = entry
            .parts
            .iter()
            .map(|p| p.offset[1] + p.size[1])
            .fold(0.0f32, f32::max);
        if bottom > 0.0 {
            bottom.max(px * 0.8)
        } else {
            px * 0.8
        }
    }

    pub fn atlas_desc(width: u32, height: u32) -> TextureDesc {
        TextureDesc {
            width,
            height,
            format: TextureFormat::Rgba8Unorm,
            filter: FilterMode::Nearest,
            address: AddressMode::ClampToEdge,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaped_runs_share_atlas_bitmaps() {
        let mut fonts = Fonts::new();
        let mut atlas = Atlas::new(1024, 1024);
        let mut full = false;
        let first = fonts.glyph(
            &mut atlas,
            FontRole::Terminal,
            "ab",
            16.0,
            400,
            false,
            &mut full,
        );
        assert!(!full);
        let after_first = fonts.atlas_glyphs.len();
        assert_eq!(after_first, 2, "two glyph bitmaps for 'a' and 'b'");
        let second = fonts.glyph(
            &mut atlas,
            FontRole::Terminal,
            "ac",
            16.0,
            400,
            false,
            &mut full,
        );
        assert!(!full);
        // 'a' is reused from the atlas; only 'c' adds a new bitmap.
        assert_eq!(fonts.atlas_glyphs.len(), after_first + 1);
        assert_eq!(first.parts[0].uv, second.parts[0].uv);
        // Both shaped runs stay cached.
        assert_eq!(fonts.glyphs.len(), 2);
    }

    #[test]
    fn run_cache_is_bounded_and_keeps_single_glyphs() {
        let mut fonts = Fonts::new();
        let mut atlas = Atlas::new(1024, 1024);
        let mut full = false;
        let single = fonts.glyph(
            &mut atlas,
            FontRole::Terminal,
            "a",
            16.0,
            400,
            false,
            &mut full,
        );
        assert!(!full);
        let entry = Rc::new(GlyphEntry {
            parts: single.parts.clone(),
            advance: single.advance,
        });
        for i in 0..MAX_RUN_CACHE {
            fonts.glyphs.insert(
                GlyphKey {
                    role: FontRole::Terminal,
                    text: format!("run{i}").into(),
                    px10: 160,
                    weight: 400,
                    italic: false,
                },
                entry.clone(),
            );
        }
        fonts.glyph(
            &mut atlas,
            FontRole::Terminal,
            "zz",
            16.0,
            400,
            false,
            &mut full,
        );
        assert!(!full);
        assert!(fonts.glyphs.len() <= MAX_RUN_CACHE);
        assert_eq!(
            fonts.single.len(),
            1,
            "single-char cache survives run eviction"
        );
    }
}
