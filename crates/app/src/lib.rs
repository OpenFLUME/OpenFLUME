//! OpenFLUME visual editor.  See `README.md` for the architecture.

// The design-token bans of `clippy.toml` (raw colours, font sizes, radii)
// apply to the whole crate; only `ui/tokens.rs` may construct values.

pub mod platform;
pub mod state;
pub mod ui;
