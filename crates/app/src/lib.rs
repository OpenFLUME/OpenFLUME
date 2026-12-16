//! OpenFLUME visual editor.  See `README.md` for the architecture.

// The design-token bans of `clippy.toml` (raw colours, font sizes, radii) are
// opt-in until the screens are migrated to `ui::tokens`: build with
// `--features design-lint` to enforce them.
#![cfg_attr(not(feature = "design-lint"), allow(clippy::disallowed_methods))]

pub mod platform;
pub mod state;
pub mod ui;
