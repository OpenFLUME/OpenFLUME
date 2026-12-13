//! UI-agnostic application state.  No egui imports anywhere below this
//! module: everything is plain data and pure transitions, unit-tested without
//! a window.  See the crate README for the architecture.

pub mod format;
pub mod js_fmt;
pub mod units;
