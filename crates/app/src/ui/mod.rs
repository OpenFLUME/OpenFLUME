//! egui presentation.  The studio layout: toolbar on top, project outline on the
//! left, workspace tabs with the active view in the centre, and the contextual
//! property inspector on the right.  All behaviour lives in `crate::state`;
//! this module only draws it and forwards gestures.

pub mod app;
pub mod canvas;
pub mod canvas_glyph;
pub mod components;
pub mod ctx;
pub mod dialogs;
pub mod fonts;
pub mod form;
pub mod icons;
pub mod inspector;
pub mod library;
pub mod model_views;
pub mod outline;
pub mod palette;
pub mod parts;
pub mod plot_grid;
pub mod results;
pub mod setup;
pub mod specimen;
pub mod surface;
pub mod sweep;
pub mod theme;
pub mod tokens;

pub use app::StudioApp;
