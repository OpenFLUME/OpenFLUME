//! UI-agnostic application state.  No egui imports anywhere below this
//! module: everything is plain data and pure transitions, unit-tested without
//! a window.  See the crate README for the architecture.

pub mod canvas_geometry;
pub mod canvas_layout;
pub mod component_registry;
pub mod connection_geometry;
pub mod connection_rules;
pub mod format;
pub mod formula_completion;
pub mod ids;
pub mod js_fmt;
pub mod persistence;
pub mod repeat_selection;
pub mod selection;
pub mod store;
pub mod units;
pub mod workspace;
