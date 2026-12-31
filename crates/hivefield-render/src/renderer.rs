//! The 2D renderer: one instanced textured-quad pipeline, an atlas of
//! rasterised glyphs, and helpers for drawing UI chrome and terminal views.

use std::collections::HashMap;

use hivefield_gfx::{
    AddressMode, BlendMode, BufferDesc, BufferId, BufferKind, ClearValue, DrawCmd, FilterMode,
    FrameToken, GfxResult, PipelineDesc, PipelineId, PrimitiveTopology, Rhi, Scissor, SurfaceId,
    TextureDesc, TextureFormat, TextureId, TextureUpdate, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexStep,
};
use hivefield_term::{Cursor, Selection, Symbol, Term, Underline};

use crate::atlas::Atlas;
use crate::fonts::{FontRole, Fonts};
use crate::theme::{Rgba, Theme};

pub const ATLAS_SIZE: u32 = 2048;

/// Full-screen 2D quad shader. Vertex layout:
/// binding 0 (per vertex): pos vec2, uv vec2
/// binding 1 (per instance): rect vec4, uv_rect vec4, color vec4, params vec4
/// `params.x`: 0 = sample texture * color, 1 = glyph mask (texture.r coverage,
/// color tinted), 2 = solid color (texture ignored).
pub const QUAD_WGSL: &str = r#"
struct Push { screen: vec2<f32>, pad: vec2<f32> }
var<push_constant> push: Push;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
  @location(2) @interpolate(flat) mode: f32,
}

@vertex
fn vs(
  @location(0) pos: vec2<f32>,
  @location(1) uv: vec2<f32>,
  @location(2) rect: vec4<f32>,
  @location(3) uv_rect: vec4<f32>,
  @location(4) color: vec4<f32>,
  @location(5) params: vec4<f32>,
) -> VsOut {
  let p = rect.xy + pos * rect.zw;
  var o: VsOut;
  o.pos = vec4<f32>(p.x / push.screen.x * 2.0 - 1.0, 1.0 - p.y / push.screen.y * 2.0, 0.0, 1.0);
  o.uv = uv_rect.xy + uv * (uv_rect.zw - uv_rect.xy);
  o.color = color;
  o.mode = params.x;
  return o;
}

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

@fragment
fn fs(i: VsOut) -> @location(0) vec4<f32> {
  if (i.mode > 1.5) {
    return i.color;
  }
  let t = textureSample(tex, samp, i.uv);
  if (i.mode > 0.5) {
    return vec4<f32>(i.color.rgb, i.color.a * t.r);
  }
  return t * i.color;
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
}

const QUAD_VERTS: [Vertex; 4] = [
    Vertex {
        pos: [0.0, 0.0],
        uv: [0.0, 0.0],
    },
    Vertex {
        pos: [1.0, 0.0],
        uv: [1.0, 0.0],
    },
    Vertex {
        pos: [0.0, 1.0],
        uv: [0.0, 1.0],
    },
    Vertex {
        pos: [1.0, 1.0],
        uv: [1.0, 1.0],
    },
];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct QuadInstance {
    rect: [f32; 4],
    uv_rect: [f32; 4],
    color: [f32; 4],
    params: [f32; 4],
}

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
    pub fn inset(&self, d: f32) -> Rect {
        Rect {
            x: self.x + d,
            y: self.y + d,
            w: (self.w - 2.0 * d).max(0.0),
            h: (self.h - 2.0 * d).max(0.0),
        }
    }
}

/// Terminal text style settings.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalStyle {
    pub px: f32,
    pub line_height: f32,
    /// Weight used for bold cells (regular cells use 400).
    pub bold_weight: u16,
    pub italic: bool,
    /// Terminal font family (`None` = system monospace).
    pub family: Option<String>,
    /// Shape runs of cells so ligature-capable fonts can substitute
    /// programming ligatures (`=>`, `==`, ...). Off by default.
    pub ligatures: bool,
}

impl Default for TerminalStyle {
    fn default() -> Self {
        Self {
            px: 15.0,
            line_height: 1.3,
            bold_weight: 700,
            italic: false,
            family: None,
            ligatures: false,
        }
    }
}

/// What to overlay on a terminal view this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct TerminalView<'a> {
    /// Lines scrolled up from the bottom (0 = live).
    pub scroll_offset: usize,
    pub selection: Option<Selection>,
    pub search: Option<&'a hivefield_term::Search>,
    pub focused: bool,
    pub cursor_on: bool,
    pub theme: Option<&'a Theme>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ImageKey {
    id: u32,
    width: u32,
    height: u32,
    ptr: usize,
    len: usize,
}

pub struct Renderer<R: Rhi> {
    rhi: R,
    pipeline: PipelineId,
    vb: BufferId,
    ib: BufferId,
    ib_capacity: usize,
    atlas: Atlas,
    atlas_texture: TextureId,
    /// Bumped whenever the atlas is reset (all cached glyph UVs change).
    /// Frames and terminal draw caches record the generation they were built
    /// against so stale UVs are never presented.
    atlas_generation: u64,
    /// Generation recorded by `begin()` for the frame currently being built.
    frame_atlas_generation: u64,
    redraw_requested: bool,
    white_uv: [f32; 4],
    instances: Vec<QuadInstance>,
    fonts: Fonts,
    frame_size: (u32, u32),
    metrics_cache: Option<(u32, u16, f32, Option<String>, crate::fonts::CellMetrics)>,
    image_textures: HashMap<ImageKey, TextureId>,
    /// Shape runs of terminal cells with cosmic-text so programming ligatures
    /// (`->`, `=>`, `!=`, ...) can be substituted by ligature-capable fonts.
    /// Off by default so per-cell rendering stays byte-for-byte unchanged.
    ligatures: bool,
}

/// Cached quads for one terminal pane. Unchanged panes (same terminal
/// revision, geometry, style and view state) reuse their instance list instead
/// of re-resolving every cell and looking up every glyph each frame.
pub struct TerminalCache {
    instances: Vec<QuadInstance>,
    metrics: crate::fonts::CellMetrics,
    term_revision: u64,
    term_cleared: u64,
    cursor: Cursor,
    rect: Rect,
    style: TerminalStyle,
    scroll_offset: usize,
    selection: Option<Selection>,
    focused: bool,
    cursor_on: bool,
    theme: Option<Theme>,
    ligatures: bool,
    atlas_generation: u64,
}

impl TerminalCache {
    fn matches(
        &self,
        term: &Term,
        rect: Rect,
        style: &TerminalStyle,
        view: &TerminalView<'_>,
        ligatures: bool,
        atlas_generation: u64,
    ) -> bool {
        self.term_revision == term.revision()
            && self.term_cleared == term.cleared_revision()
            && self.cursor == term.cursor()
            && self.rect == rect
            && self.style == *style
            && self.scroll_offset == view.scroll_offset
            && self.selection == view.selection
            && self.focused == view.focused
            && self.cursor_on == view.cursor_on
            && self.ligatures == ligatures
            && self.atlas_generation == atlas_generation
            && match (self.theme.as_ref(), view.theme) {
                (Some(cached), Some(current)) => cached == current,
                (None, None) => true,
                _ => false,
            }
    }

    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        term: &Term,
        rect: Rect,
        style: &TerminalStyle,
        view: &TerminalView<'_>,
        ligatures: bool,
        atlas_generation: u64,
        metrics: crate::fonts::CellMetrics,
        instances: &[QuadInstance],
    ) {
        self.term_revision = term.revision();
        self.term_cleared = term.cleared_revision();
        self.cursor = term.cursor();
        self.rect = rect;
        self.style = style.clone();
        self.scroll_offset = view.scroll_offset;
        self.selection = view.selection;
        self.focused = view.focused;
        self.cursor_on = view.cursor_on;
        self.theme = view.theme.cloned();
        self.ligatures = ligatures;
        self.atlas_generation = atlas_generation;
        self.metrics = metrics;
        self.instances.clear();
        self.instances.extend_from_slice(instances);
    }
}

impl<R: Rhi> Renderer<R> {
    pub fn new(mut rhi: R) -> GfxResult<Self> {
        let vb = rhi.create_buffer(BufferDesc {
            size: std::mem::size_of_val(&QUAD_VERTS) as u64,
            kind: BufferKind::Vertex,
        })?;
        rhi.write_buffer(vb, 0, bytemuck::cast_slice(&QUAD_VERTS))?;
        let initial_cap = 4096usize;
        let ib = rhi.create_buffer(BufferDesc {
            size: (initial_cap * std::mem::size_of::<QuadInstance>()) as u64,
            kind: BufferKind::Vertex,
        })?;
        let pipeline = rhi.create_pipeline(&PipelineDesc {
            label: "quad",
            shader_wgsl: QUAD_WGSL,
            vertex_buffers: vec![
                VertexBufferLayout {
                    stride: std::mem::size_of::<Vertex>() as u32,
                    step: VertexStep::PerVertex,
                    attributes: vec![
                        VertexAttribute {
                            location: 0,
                            format: VertexFormat::Float2,
                            offset: 0,
                        },
                        VertexAttribute {
                            location: 1,
                            format: VertexFormat::Float2,
                            offset: 8,
                        },
                    ],
                },
                VertexBufferLayout {
                    stride: std::mem::size_of::<QuadInstance>() as u32,
                    step: VertexStep::PerInstance,
                    attributes: vec![
                        VertexAttribute {
                            location: 2,
                            format: VertexFormat::Float4,
                            offset: 0,
                        },
                        VertexAttribute {
                            location: 3,
                            format: VertexFormat::Float4,
                            offset: 16,
                        },
                        VertexAttribute {
                            location: 4,
                            format: VertexFormat::Float4,
                            offset: 32,
                        },
                        VertexAttribute {
                            location: 5,
                            format: VertexFormat::Float4,
                            offset: 48,
                        },
                    ],
                },
            ],
            push_constant_size: 16,
            blend: BlendMode::Alpha,
            topology: PrimitiveTopology::TriangleStrip,
            sample_count: 1,
        })?;
        let mut atlas = Atlas::new(ATLAS_SIZE, ATLAS_SIZE);
        let atlas_texture = rhi.create_texture(Fonts::atlas_desc(ATLAS_SIZE, ATLAS_SIZE))?;
        // Reserve an opaque white block at the atlas origin for solid quads.
        let white = atlas.alloc(8, 8).expect("atlas origin");
        let white_pixels = vec![255u8; (8 * 8 * 4) as usize];
        atlas.write(white, &white_pixels);
        let white_uv = [
            (white.x as f32 + 0.5) / ATLAS_SIZE as f32,
            (white.y as f32 + 0.5) / ATLAS_SIZE as f32,
            (white.x as f32 + 0.5) / ATLAS_SIZE as f32,
            (white.y as f32 + 0.5) / ATLAS_SIZE as f32,
        ];
        Ok(Self {
            rhi,
            pipeline,
            vb,
            ib,
            ib_capacity: initial_cap,
            atlas,
            atlas_texture,
            atlas_generation: 0,
            frame_atlas_generation: 0,
            redraw_requested: false,
            white_uv,
            instances: Vec::new(),
            fonts: Fonts::new(),
            frame_size: (0, 0),
            metrics_cache: None,
            image_textures: HashMap::new(),
            ligatures: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn atlas_is_initialised(&self) -> bool {
        self.white_uv[0] > 0.0 && self.white_uv[1] > 0.0
    }

    pub fn rhi(&self) -> &R {
        &self.rhi
    }

    pub fn rhi_mut(&mut self) -> &mut R {
        &mut self.rhi
    }

    pub fn into_rhi(self) -> R {
        self.rhi
    }

    pub fn fonts_mut(&mut self) -> &mut Fonts {
        &mut self.fonts
    }

    /// Number of quads queued in the current frame.
    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }

    /// True when the last rendered frame was discarded because the glyph atlas
    /// overflowed while it was being built; the caller should schedule an
    /// immediate redraw so the rebuilt frame is shown instead of a stale one.
    pub fn take_redraw_requested(&mut self) -> bool {
        std::mem::take(&mut self.redraw_requested)
    }

    /// Monospace families available for the terminal font picker.
    pub fn monospace_families(&self) -> Vec<String> {
        self.fonts.monospace_families()
    }

    /// Configure the font family for a role (clears cached glyphs if changed).
    pub fn set_family(&mut self, role: FontRole, family: Option<&str>) {
        self.fonts.set_family(role, family);
        self.metrics_cache = None;
    }

    /// Enable or disable terminal font ligatures (shaped runs). Cached glyphs
    /// are reused across frames; the fixed cell grid is unchanged.
    pub fn set_ligatures(&mut self, enabled: bool) {
        self.ligatures = enabled;
    }

    pub fn ligatures(&self) -> bool {
        self.ligatures
    }

    /// Start a frame of the given pixel size; clears queued quads.
    pub fn begin(&mut self, width: u32, height: u32) {
        self.frame_size = (width.max(1), height.max(1));
        self.instances.clear();
        self.frame_atlas_generation = self.atlas_generation;
        self.redraw_requested = false;
    }

    fn push_quad(&mut self, rect: Rect, uv: [f32; 4], color: Rgba, mode: f32) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        self.instances.push(QuadInstance {
            rect: [rect.x, rect.y, rect.w, rect.h],
            uv_rect: uv,
            color: color.to_array(),
            params: [mode, 0.0, 0.0, 0.0],
        });
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Rgba) {
        self.push_quad(rect, self.white_uv, color, 0.0);
    }

    pub fn stroke_rect(&mut self, rect: Rect, color: Rgba, thickness: f32) {
        let t = thickness;
        self.fill_rect(Rect::new(rect.x, rect.y, rect.w, t), color);
        self.fill_rect(Rect::new(rect.x, rect.y + rect.h - t, rect.w, t), color);
        self.fill_rect(Rect::new(rect.x, rect.y + t, t, rect.h - 2.0 * t), color);
        self.fill_rect(
            Rect::new(rect.x + rect.w - t, rect.y + t, t, rect.h - 2.0 * t),
            color,
        );
    }

    fn reset_atlas(&mut self) {
        self.atlas_generation = self.atlas_generation.wrapping_add(1);
        self.fonts.clear_cache();
        self.atlas = Atlas::new(ATLAS_SIZE, ATLAS_SIZE);
        let white = self.atlas.alloc(8, 8).expect("atlas origin");
        let white_pixels = vec![255u8; (8 * 8 * 4) as usize];
        self.atlas.write(white, &white_pixels);
        self.white_uv = [
            (white.x as f32 + 0.5) / ATLAS_SIZE as f32,
            (white.y as f32 + 0.5) / ATLAS_SIZE as f32,
            (white.x as f32 + 0.5) / ATLAS_SIZE as f32,
            (white.y as f32 + 0.5) / ATLAS_SIZE as f32,
        ];
    }

    fn push_part(&mut self, part: &crate::fonts::GlyphPart, x: f32, y: f32, fg: Rgba) {
        let tint = if part.color {
            Rgba::new(1.0, 1.0, 1.0, fg.a)
        } else {
            fg
        };
        let prect = Rect::new(
            x + part.offset[0],
            y + part.offset[1],
            part.size[0],
            part.size[1],
        );
        self.push_quad(prect, part.uv, tint, if part.color { 0.0 } else { 1.0 });
    }

    fn glyph_with_atlas(
        &mut self,
        role: FontRole,
        text: &str,
        px: f32,
        weight: u16,
        italic: bool,
    ) -> std::rc::Rc<crate::fonts::GlyphEntry> {
        for attempt in 0..2 {
            let mut full = false;
            let entry =
                self.fonts
                    .glyph(&mut self.atlas, role, text, px, weight, italic, &mut full);
            if !full {
                return entry;
            }
            if attempt == 0 {
                self.reset_atlas();
            }
        }
        std::rc::Rc::new(crate::fonts::GlyphEntry {
            parts: Vec::new(),
            advance: 0.0,
        })
    }

    /// Draw a run of UI text with its top-left at `(x, y)`. Returns the
    /// advance width.
    pub fn draw_text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        px: f32,
        weight: u16,
        color: Rgba,
    ) -> f32 {
        let baseline = y + self.fonts.ui_baseline(&mut self.atlas, px, weight);
        let mut pen = x;
        for ch in text.chars() {
            let mut buf = [0u8; 4];
            let s: &str = ch.encode_utf8(&mut buf);
            let entry = self.glyph_with_atlas(FontRole::Ui, s, px, weight, false);
            for part in &entry.parts {
                let tint = if part.color {
                    Rgba::new(1.0, 1.0, 1.0, color.a)
                } else {
                    color
                };
                let rect = Rect::new(
                    pen + part.offset[0],
                    baseline + part.offset[1],
                    part.size[0],
                    part.size[1],
                );
                self.push_quad(rect, part.uv, tint, if part.color { 0.0 } else { 1.0 });
            }
            pen += entry.advance;
        }
        pen - x
    }

    pub fn text_width(&mut self, text: &str, px: f32, weight: u16) -> f32 {
        let mut width = 0.0;
        for ch in text.chars() {
            let mut buf = [0u8; 4];
            let s: &str = ch.encode_utf8(&mut buf);
            let entry = self.glyph_with_atlas(FontRole::Ui, s, px, weight, false);
            width += entry.advance;
        }
        width
    }

    /// Metrics of the terminal cell grid for a style (applies the font family).
    pub fn cell_metrics(&mut self, style: &TerminalStyle) -> crate::fonts::CellMetrics {
        let px10 = (style.px * 10.0).round() as u32;
        let weight = 400u16;
        // The family is applied through Fonts::set_family, which invalidates
        // its caches; mirror that in our metrics cache key.
        self.fonts
            .set_family(FontRole::Terminal, style.family.as_deref());
        if let Some((p, w, lh, family, m)) = &self.metrics_cache {
            if *p == px10
                && *w == weight
                && (*lh - style.line_height).abs() < 1e-4
                && family.as_deref() == style.family.as_deref()
            {
                return *m;
            }
        }
        let m = self
            .fonts
            .cell_metrics(&mut self.atlas, style.px, weight, style.line_height);
        self.metrics_cache = Some((px10, weight, style.line_height, style.family.clone(), m));
        m
    }

    /// Draw a terminal view into `rect`, reusing `cache` when the pane has not
    /// changed since its quads were last built. Returns the cell metrics used.
    pub fn draw_terminal_cached(
        &mut self,
        cache: &mut Option<TerminalCache>,
        term: &Term,
        rect: Rect,
        style: &TerminalStyle,
        view: &TerminalView<'_>,
    ) -> crate::fonts::CellMetrics {
        // Search highlights change without touching the terminal revision; just
        // bypass the cache for those frames.
        if view.search.is_some() {
            return self.draw_terminal(term, rect, style, view);
        }
        let ligatures = self.ligatures;
        if let Some(cached) = cache.as_ref() {
            if cached.matches(term, rect, style, view, ligatures, self.atlas_generation) {
                self.instances.extend_from_slice(&cached.instances);
                return cached.metrics;
            }
        }
        let start = self.instances.len();
        let generation_before = self.atlas_generation;
        let metrics = self.draw_terminal(term, rect, style, view);
        if self.atlas_generation != generation_before {
            // The atlas overflowed mid-draw; this pane's quads contain stale
            // UVs. Drop its cache so the immediate redraw rebuilds it.
            *cache = None;
            return metrics;
        }
        let atlas_generation = self.atlas_generation;
        let cached = cache.get_or_insert(TerminalCache {
            instances: Vec::new(),
            metrics,
            term_revision: 0,
            term_cleared: 0,
            cursor: Cursor::default(),
            rect,
            style: style.clone(),
            scroll_offset: 0,
            selection: None,
            focused: false,
            cursor_on: false,
            theme: None,
            ligatures,
            atlas_generation,
        });
        cached.update(
            term,
            rect,
            style,
            view,
            ligatures,
            atlas_generation,
            metrics,
            &self.instances[start..],
        );
        metrics
    }

    /// Draw a terminal view into `rect`. Returns the cell metrics used.
    pub fn draw_terminal(
        &mut self,
        term: &Term,
        rect: Rect,
        style: &TerminalStyle,
        view: &TerminalView<'_>,
    ) -> crate::fonts::CellMetrics {
        let fallback_theme;
        let theme = match view.theme {
            Some(theme) => theme,
            None => {
                fallback_theme = Theme::dark();
                &fallback_theme
            }
        };
        let metrics = self.cell_metrics(style);
        let cell_w = metrics.width.max(1.0);
        let cell_h = metrics.height.max(1.0);
        let vis_cols = ((rect.w / cell_w).floor() as usize).max(1);
        let vis_rows = ((rect.h / cell_h).floor() as usize).max(1);
        self.fill_rect(rect, theme.bg);

        let sb = term.scrollback_len();
        let offset = view.scroll_offset.min(sb);
        let first_abs = sb - offset;
        let cols = term.cols().min(vis_cols);
        let use_ligatures = self.ligatures || style.ligatures;

        for row in 0..vis_rows.min(term.rows()) {
            let cells = term.viewport_line(row, offset);
            let abs_line = first_abs + row;
            let y = rect.y + row as f32 * cell_h;
            // Shaping offsets are relative to the baseline; place that baseline
            // `ascent` pixels below the top of the cell so glyphs sit in their row.
            let baseline_y = y + metrics.ascent;
            let selection_span = view
                .selection
                .and_then(|s| s.span_on(abs_line, cells.len()));
            if !use_ligatures {
                for col in 0..cols {
                    let Some(cell) = cells.get(col) else { break };
                    if cell.symbol.is_continuation() {
                        continue;
                    }
                    let mut fg = theme.resolve(cell.fg, theme.fg);
                    let mut bg = theme.resolve(cell.bg, theme.bg);
                    let attrs = cell.attrs;
                    if attrs.bold && matches!(cell.fg, hivefield_term::Color::Indexed(i) if i < 8) {
                        if let hivefield_term::Color::Indexed(i) = cell.fg {
                            fg = theme.indexed(i + 8);
                        }
                    }
                    if attrs.dim {
                        fg = fg.scale_rgb(0.66);
                    }
                    if attrs.inverse {
                        std::mem::swap(&mut fg, &mut bg);
                    }
                    if attrs.hidden {
                        fg = bg;
                    }
                    if let Some((c0, c1)) = selection_span {
                        if col >= c0 && col < c1 {
                            bg = theme.selection.over(bg);
                        }
                    }
                    if let Some(search) = view.search {
                        for (i, m) in search.matches.iter().enumerate() {
                            if m.line == abs_line && col >= m.start && col < m.end {
                                let tint = if search.current == Some(i) {
                                    theme.accent.with_alpha(0.65)
                                } else {
                                    theme.accent.with_alpha(0.3)
                                };
                                bg = tint.over(bg);
                                break;
                            }
                        }
                    }
                    let x = rect.x + col as f32 * cell_w;
                    let is_cursor = view.focused
                        && view.cursor_on
                        && offset == 0
                        && term.modes().cursor_visible
                        && term.cursor().row == row
                        && term.cursor().col == col;
                    if is_cursor {
                        bg = theme.cursor;
                        fg = theme.bg;
                    }
                    let cell_rect = Rect::new(x, y, cell_w, cell_h);
                    if bg != theme.bg || is_cursor {
                        self.fill_rect(cell_rect, bg);
                    }
                    let blank = matches!(cell.symbol, Symbol::Char(' '));
                    if !blank {
                        let mut buf = [0u8; 4];
                        let text: &str = match &cell.symbol {
                            Symbol::Empty => " ",
                            Symbol::Char(c) => c.encode_utf8(&mut buf),
                            Symbol::Text(s) => s.as_ref(),
                        };
                        let weight = if attrs.bold { style.bold_weight } else { 400 };
                        let italic = attrs.italic || style.italic;
                        let entry = self.glyph_with_atlas(
                            FontRole::Terminal,
                            text,
                            style.px,
                            weight,
                            italic,
                        );
                        for part in &entry.parts {
                            let tint = if part.color {
                                Rgba::new(1.0, 1.0, 1.0, fg.a)
                            } else {
                                fg
                            };
                            let prect = Rect::new(
                                x + part.offset[0],
                                baseline_y + part.offset[1],
                                part.size[0],
                                part.size[1],
                            );
                            self.push_quad(
                                prect,
                                part.uv,
                                tint,
                                if part.color { 0.0 } else { 1.0 },
                            );
                        }
                    }
                    let color = fg;
                    match attrs.underline {
                        Underline::None => {}
                        Underline::Double => {
                            self.fill_rect(Rect::new(x, y + cell_h - 3.0, cell_w, 1.0), color);
                            self.fill_rect(Rect::new(x, y + cell_h - 1.0, cell_w, 1.0), color);
                        }
                        Underline::Curly | Underline::Dotted | Underline::Dashed => {
                            self.fill_rect(
                                Rect::new(x, y + cell_h - 2.0, cell_w * 0.6, 1.0),
                                color,
                            );
                        }
                        Underline::Single => {
                            self.fill_rect(Rect::new(x, y + cell_h - 2.0, cell_w, 1.0), color)
                        }
                    }
                    if attrs.strikethrough {
                        self.fill_rect(
                            Rect::new(x, y + (cell_h * 0.55).round(), cell_w, 1.0),
                            color,
                        );
                    }
                    if attrs.overline {
                        self.fill_rect(Rect::new(x, y, cell_w, 1.0), color);
                    }
                }
            } else {
                // Ligature path: draw cell backgrounds first (so a shaped
                // glyph spanning several cells is never covered by a later
                // cell's background), then shape runs of consecutive cells
                // with the same weight/italic and draw their glyph quads.
                let mut infos: Vec<(usize, f32, Rgba, Rgba, hivefield_term::Attrs, bool)> =
                    Vec::with_capacity(cols);
                for col in 0..cols {
                    let Some(cell) = cells.get(col) else { break };
                    if cell.symbol.is_continuation() {
                        continue;
                    }
                    let mut fg = theme.resolve(cell.fg, theme.fg);
                    let mut bg = theme.resolve(cell.bg, theme.bg);
                    let attrs = cell.attrs;
                    if attrs.bold && matches!(cell.fg, hivefield_term::Color::Indexed(i) if i < 8) {
                        if let hivefield_term::Color::Indexed(i) = cell.fg {
                            fg = theme.indexed(i + 8);
                        }
                    }
                    if attrs.dim {
                        fg = fg.scale_rgb(0.66);
                    }
                    if attrs.inverse {
                        std::mem::swap(&mut fg, &mut bg);
                    }
                    if attrs.hidden {
                        fg = bg;
                    }
                    if let Some((c0, c1)) = selection_span {
                        if col >= c0 && col < c1 {
                            bg = theme.selection.over(bg);
                        }
                    }
                    if let Some(search) = view.search {
                        for (i, m) in search.matches.iter().enumerate() {
                            if m.line == abs_line && col >= m.start && col < m.end {
                                let tint = if search.current == Some(i) {
                                    theme.accent.with_alpha(0.65)
                                } else {
                                    theme.accent.with_alpha(0.3)
                                };
                                bg = tint.over(bg);
                                break;
                            }
                        }
                    }
                    let x = rect.x + col as f32 * cell_w;
                    let is_cursor = view.focused
                        && view.cursor_on
                        && offset == 0
                        && term.modes().cursor_visible
                        && term.cursor().row == row
                        && term.cursor().col == col;
                    if is_cursor {
                        bg = theme.cursor;
                        fg = theme.bg;
                    }
                    let cell_rect = Rect::new(x, y, cell_w, cell_h);
                    if bg != theme.bg || is_cursor {
                        self.fill_rect(cell_rect, bg);
                    }
                    let has_glyph = !matches!(cell.symbol, Symbol::Char(' '));
                    infos.push((col, x, fg, bg, attrs, has_glyph));
                }

                // Draw shaped runs of consecutive same-style cells.
                let mut i = 0;
                while i < infos.len() {
                    let (col, x, fg, _bg, attrs, has_glyph) = infos[i];
                    if !has_glyph {
                        i += 1;
                        continue;
                    }
                    let weight = if attrs.bold { style.bold_weight } else { 400 };
                    let italic = attrs.italic || style.italic;
                    let mut text = String::new();
                    let mut byte_map: Vec<(usize, usize, Rgba)> = Vec::new();
                    let mut j = i;
                    let mut prev_col: Option<usize> = None;
                    while j < infos.len() && j - i < 64 {
                        let (c, _cx, cfg, _cbg, cattrs, chas) = infos[j];
                        if !chas {
                            break;
                        }
                        if let Some(pc) = prev_col {
                            if c != pc + 1 {
                                break;
                            }
                        }
                        let cw = if cattrs.bold { style.bold_weight } else { 400 };
                        let ci = cattrs.italic || style.italic;
                        if cw != weight || ci != italic {
                            break;
                        }
                        let Some(cell) = cells.get(c) else { break };
                        let start = text.len();
                        match &cell.symbol {
                            Symbol::Empty => text.push(' '),
                            Symbol::Char(ch) => text.push(*ch),
                            Symbol::Text(t) => text.push_str(t),
                        }
                        let end = text.len();
                        byte_map.push((start, end, cfg));
                        prev_col = Some(c);
                        j += 1;
                    }
                    let count = j - i;
                    if count == 1 && infos[i].0 == col {
                        // Single cell: regular per-cell glyph path.
                        let cell = &cells[col];
                        let mut buf = [0u8; 4];
                        let txt: &str = match &cell.symbol {
                            Symbol::Empty => " ",
                            Symbol::Char(ch) => ch.encode_utf8(&mut buf),
                            Symbol::Text(t) => t.as_ref(),
                        };
                        let entry = self.glyph_with_atlas(
                            FontRole::Terminal,
                            txt,
                            style.px,
                            weight,
                            italic,
                        );
                        for part in &entry.parts {
                            self.push_part(part, x, baseline_y, fg);
                        }
                    } else if count > 1 {
                        let entry = self.glyph_with_atlas(
                            FontRole::Terminal,
                            &text,
                            style.px,
                            weight,
                            italic,
                        );
                        if entry.parts.is_empty() {
                            // Atlas overflow / cache miss fallback: per cell.
                            for &(c, cx, kfg, _kbg, kattrs, _) in &infos[i..j] {
                                let cell = &cells[c];
                                let kw = if kattrs.bold { style.bold_weight } else { 400 };
                                let ki = kattrs.italic || style.italic;
                                let mut buf = [0u8; 4];
                                let txt: &str = match &cell.symbol {
                                    Symbol::Empty => " ",
                                    Symbol::Char(ch) => ch.encode_utf8(&mut buf),
                                    Symbol::Text(t) => t.as_ref(),
                                };
                                let e = self.glyph_with_atlas(
                                    FontRole::Terminal,
                                    txt,
                                    style.px,
                                    kw,
                                    ki,
                                );
                                for part in &e.parts {
                                    self.push_part(part, cx, baseline_y, kfg);
                                }
                            }
                        } else {
                            for part in &entry.parts {
                                let part_fg = byte_map
                                    .iter()
                                    .rev()
                                    .find(|(start, _, _)| part.cluster_start >= *start)
                                    .map(|(_, _, cfg)| *cfg)
                                    .unwrap_or(fg);
                                self.push_part(part, x, baseline_y, part_fg);
                            }
                        }
                    } else {
                        // Should not happen (at least the starting cell is
                        // in the run), but never spin without progress.
                        let cell = &cells.get(col);
                        if let Some(cell) = cell {
                            let mut buf = [0u8; 4];
                            let txt: &str = match &cell.symbol {
                                Symbol::Empty => " ",
                                Symbol::Char(ch) => ch.encode_utf8(&mut buf),
                                Symbol::Text(t) => t.as_ref(),
                            };
                            let entry = self.glyph_with_atlas(
                                FontRole::Terminal,
                                txt,
                                style.px,
                                weight,
                                italic,
                            );
                            for part in &entry.parts {
                                self.push_part(part, x, baseline_y, fg);
                            }
                        }
                    }
                    i = j.max(i + 1);
                }

                // Decorations and underlines stay per-cell and colour-accurate.
                for &(_col, x, fg, _bg, attrs, _has_glyph) in &infos {
                    match attrs.underline {
                        Underline::None => {}
                        Underline::Double => {
                            self.fill_rect(Rect::new(x, y + cell_h - 3.0, cell_w, 1.0), fg);
                            self.fill_rect(Rect::new(x, y + cell_h - 1.0, cell_w, 1.0), fg);
                        }
                        Underline::Curly | Underline::Dotted | Underline::Dashed => {
                            self.fill_rect(Rect::new(x, y + cell_h - 2.0, cell_w * 0.6, 1.0), fg);
                        }
                        Underline::Single => {
                            self.fill_rect(Rect::new(x, y + cell_h - 2.0, cell_w, 1.0), fg)
                        }
                    }
                    if attrs.strikethrough {
                        self.fill_rect(Rect::new(x, y + (cell_h * 0.55).round(), cell_w, 1.0), fg);
                    }
                    if attrs.overline {
                        self.fill_rect(Rect::new(x, y, cell_w, 1.0), fg);
                    }
                }
            }
        }

        // Kitty graphics placements anchored to grid cells.
        if !term.placements().is_empty() {
            let placements: Vec<_> = term.placements().to_vec();
            for p in placements {
                let Some(img) = term.images().get(&p.image_id) else {
                    continue;
                };
                let key = ImageKey {
                    id: p.image_id,
                    width: img.width,
                    height: img.height,
                    ptr: img.rgba.as_ptr() as usize,
                    len: img.rgba.len(),
                };
                let texture = match self.image_textures.get(&key) {
                    Some(t) => *t,
                    None => {
                        match self.rhi.create_texture(TextureDesc {
                            width: img.width,
                            height: img.height,
                            format: TextureFormat::Rgba8Unorm,
                            filter: FilterMode::Linear,
                            address: AddressMode::ClampToEdge,
                        }) {
                            Ok(t) => {
                                let _ = self.rhi.update_texture(
                                    t,
                                    &TextureUpdate {
                                        x: 0,
                                        y: 0,
                                        width: img.width,
                                        height: img.height,
                                        data: &img.rgba,
                                    },
                                );
                                self.image_textures.insert(key, t);
                                t
                            }
                            Err(_) => continue,
                        }
                    }
                };
                let row = p.row + offset;
                if row >= vis_rows || p.col >= cols {
                    continue;
                }
                let w = if p.cols > 0 {
                    p.cols as f32 * cell_w
                } else {
                    img.width as f32
                };
                let h = if p.rows > 0 {
                    p.rows as f32 * cell_h
                } else {
                    img.height as f32
                };
                self.instances.push(QuadInstance {
                    rect: [
                        rect.x + p.col as f32 * cell_w,
                        rect.y + row as f32 * cell_h,
                        w,
                        h,
                    ],
                    uv_rect: [0.0, 0.0, 1.0, 1.0],
                    color: [1.0, 1.0, 1.0, 1.0],
                    params: [0.0, 0.0, 0.0, 0.0],
                });
                let _ = texture;
            }
        }

        // Scrollbar.
        if sb > 0 {
            let track_x = rect.x + rect.w - 6.0;
            let track = Rect::new(track_x, rect.y, 6.0, rect.h);
            self.fill_rect(track, theme.chrome_bg.with_alpha(0.6));
            let total = (term.rows() + sb) as f32;
            let thumb_h = (rect.h * term.rows() as f32 / total).max(20.0);
            let max_off = sb as f32;
            let frac = if max_off > 0.0 {
                (sb - offset) as f32 / max_off
            } else {
                1.0
            };
            let thumb_y = rect.y + (rect.h - thumb_h) * frac.clamp(0.0, 1.0);
            self.fill_rect(
                Rect::new(track_x + 1.0, thumb_y, 4.0, thumb_h),
                theme.accent.with_alpha(0.7),
            );
        }
        metrics
    }

    fn flush_atlas(&mut self) -> GfxResult<()> {
        let (full, dirty) = self.atlas.take_dirty();
        if !full && dirty.is_empty() {
            return Ok(());
        }
        if full {
            let update = TextureUpdate {
                x: 0,
                y: 0,
                width: self.atlas.width,
                height: self.atlas.height,
                data: &self.atlas.data,
            };
            self.rhi.update_texture(self.atlas_texture, &update)?;
            return Ok(());
        }
        for r in dirty {
            let row_bytes = (r.width * 4) as usize;
            let mut buf = Vec::with_capacity(row_bytes * r.height as usize);
            for row in 0..r.height {
                let start = (((r.y + row) * self.atlas.width + r.x) * 4) as usize;
                buf.extend_from_slice(&self.atlas.data[start..start + row_bytes]);
            }
            let update = TextureUpdate {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
                data: &buf,
            };
            self.rhi.update_texture(self.atlas_texture, &update)?;
        }
        Ok(())
    }

    fn ensure_instance_capacity(&mut self) -> GfxResult<()> {
        if self.instances.len() <= self.ib_capacity {
            return Ok(());
        }
        let mut cap = self.ib_capacity.max(1024);
        while cap < self.instances.len() {
            cap *= 2;
        }
        self.ib = self.rhi.create_buffer(BufferDesc {
            size: (cap * std::mem::size_of::<QuadInstance>()) as u64,
            kind: BufferKind::Vertex,
        })?;
        self.ib_capacity = cap;
        Ok(())
    }

    /// Upload the queued quads and any dirty atlas regions, render the frame
    /// to `surface`, and present it. Returns `false` when the surface skipped
    /// the frame (minimised / out of date).
    pub fn render(&mut self, surface: SurfaceId, clear: ClearValue) -> GfxResult<bool> {
        // The atlas was replaced while this frame was being built, so quads
        // queued before the reset point still reference UVs in the discarded
        // atlas. Dropping the frame keeps the previous complete frame on
        // screen; the next redraw rebuilds every glyph against the new atlas.
        if self.atlas_generation != self.frame_atlas_generation {
            self.redraw_requested = true;
            return Ok(false);
        }
        self.flush_atlas()?;
        self.ensure_instance_capacity()?;
        if !self.instances.is_empty() {
            self.rhi
                .write_buffer(self.ib, 0, bytemuck::cast_slice(&self.instances))?;
        }
        let Some(token) = self.rhi.begin_frame(surface, clear)? else {
            return Ok(false);
        };
        self.draw_instances(token)?;
        self.rhi.end_frame(token)?;
        Ok(true)
    }

    fn draw_instances(&mut self, token: FrameToken) -> GfxResult<()> {
        if self.instances.is_empty() {
            return Ok(());
        }
        let push = [
            self.frame_size.0 as f32,
            self.frame_size.1 as f32,
            0.0f32,
            0.0f32,
        ];
        let push_bytes: &[u8] = bytemuck::cast_slice(&push);
        let cmd = DrawCmd {
            pipeline: self.pipeline,
            vertex_buffer: self.vb,
            instance_buffer: Some(self.ib),
            first_instance: 0,
            instance_count: self.instances.len() as u32,
            vertex_count: 4,
            texture: self.atlas_texture,
            push_constants: push_bytes,
            scissor: None,
        };
        self.rhi.draw(token, &cmd)
    }
}

#[allow(dead_code)]
fn _unused(_: FilterMode, _: Scissor) {}

#[cfg(test)]
mod tests {
    use super::*;
    use hivefield_gfx::mock::MockBackend;
    use hivefield_gfx::SurfaceTarget;

    #[test]
    fn frame_is_dropped_and_redrawn_when_atlas_resets_mid_frame() {
        let mut r = Renderer::new(MockBackend::new()).unwrap();
        assert!(r.atlas_is_initialised());
        let surface = r
            .rhi_mut()
            .create_surface(SurfaceTarget::Offscreen {
                width: 64,
                height: 64,
            })
            .unwrap();
        let clear = ClearValue {
            color: [0.0, 0.0, 0.0, 1.0],
        };

        r.begin(64, 64);
        r.fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rgba::new(1.0, 1.0, 1.0, 1.0),
        );
        // Simulate an atlas overflow part-way through building the frame.
        r.reset_atlas();
        r.fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rgba::new(1.0, 1.0, 1.0, 1.0),
        );
        assert!(
            !r.render(surface, clear).unwrap(),
            "stale frame must not be presented"
        );
        assert!(r.take_redraw_requested());
        assert!(!r.take_redraw_requested());

        // The next frame builds entirely against the new atlas and presents.
        r.begin(64, 64);
        r.fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rgba::new(1.0, 1.0, 1.0, 1.0),
        );
        assert!(r.render(surface, clear).unwrap());
        assert!(!r.take_redraw_requested());
    }
}
