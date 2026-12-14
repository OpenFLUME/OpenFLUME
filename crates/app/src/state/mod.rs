//! UI-agnostic application state.  No egui imports anywhere below this
//! module: everything is plain data and pure transitions, unit-tested without
//! a window.  See the crate README for the architecture.

pub mod canvas_geometry;
pub mod canvas_layout;
pub mod channel_export;
pub mod channels;
pub mod component_authoring;
pub mod component_library;
pub mod component_registry;
pub mod component_trust;
pub mod connection_geometry;
pub mod connection_rules;
pub mod convergence_diary;
pub mod csv;
pub mod diary_presentation;
pub mod entity_summary;
pub mod example_link;
pub mod examples;
pub mod fields;
pub mod fluids_ui;
pub mod format;
pub mod formula_binding;
pub mod formula_browser_layout;
pub mod formula_chip_edit;
pub mod formula_completion;
pub mod ids;
pub mod js_fmt;
pub mod library_scan;
pub mod palette;
pub mod persistence;
pub mod physical_layout;
pub mod problem_templates;
pub mod projection3d;
pub mod provenance;
pub mod repeat_selection;
pub mod schedule_parse;
pub mod selection;
pub mod settings_json;
pub mod solve;
pub mod solver_runner;
pub mod store;
pub mod text_sync;
pub mod units;
pub mod validation;
pub mod workspace;
pub mod zoom_tiers;
