//! The OpenFLUME command-line layer: load a model, patch it, validate, solve,
//! sweep, render results and serve the web build.
//!
//! The `openflume` binary is a thin clap front end over this library. The
//! Python extension (`crates/python`) uses the same functions, so the two
//! interfaces cannot drift: one definition of "load a model", "apply a path
//! assignment" and "run a sweep".

// See crates/heos/src/lib.rs.
#![warn(clippy::must_use_candidate)]

pub mod assign;
pub mod error;
pub mod examples;
pub mod model;
pub mod output;
pub mod props;
pub mod run;
pub mod serve;
pub mod sweep;
