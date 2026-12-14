//! VT terminal core for hiveField's native renderer.
//!
//! Pure state (no GPU, no window): parses shell output with `vte`, owns the
//! grid and scrollback, selection, search, input/mouse encoders and Kitty
//! graphics state. The renderer reads [`Term`] through its public accessors.

pub mod cell;
pub mod input;
pub mod kitty;
pub mod links;
pub mod mouse;
mod perform;
pub mod search;
pub mod selection;
pub mod term;

pub use cell::{Attrs, Cell, Color, Symbol, Underline};
pub use input::{encode_key, encode_paste, Key, Mods};
pub use kitty::{ImageData, Placement};
pub use links::link_at;
pub use mouse::{encode_mouse, MouseButton, MouseEventKind};
pub use search::{Match, Search, SearchError};
pub use selection::{Selection, SelectionMode};
pub use term::{Cursor, Modes, MouseMode, Pen, Term, TermEvent, SCROLLBACK_LIMIT};
