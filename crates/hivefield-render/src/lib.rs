//! 2D renderer for hiveField's native UI and terminal, built on the
//! backend-agnostic `hivefield-gfx` RHI.

pub mod atlas;
pub mod fonts;
pub mod renderer;
pub mod theme;

pub use fonts::{CellMetrics, FontRole, Fonts, GlyphEntry, GlyphPart};
pub use renderer::{
    Rect, Renderer, TerminalCache, TerminalStyle, TerminalView, ATLAS_SIZE, QUAD_WGSL,
};
pub use theme::{Rgba, Theme};
