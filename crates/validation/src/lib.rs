//! OpenFLUME verification & validation harness (`src/validation/**`).
//!
//! Phase 1: everything that does not need the network solver — the digitized
//! experimental data ([`data`]), the pure comparison metrics and trace
//! plumbing, closed-form references, and the builders of the validation
//! networks (they produce [`openflume_core::schema::NetworkConfig`]s; solving
//! them waits for the solver port).  Report generators come in phase 2.
//!
//! Cases that solve a network take the solver as a closure
//! ([`SteadySolver`] / [`TransientSolver`]) and are split into
//! `*_config` (builder), `*_from_result` (post-processing) and the
//! combined function, so only the solver itself is missing.

// The comparisons keep JS semantics (`!(x > y)` is true for NaN), and the
// module docs are the TypeScript headers carried over verbatim (their list
// layout is not Markdown-clean).
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::manual_range_contains,
    clippy::doc_lazy_continuation,
    clippy::doc_overindented_list_items
)]

pub mod a1_engine;
pub mod cavitation_hord;
pub mod chilldown_metric;
pub mod chilldown_two_phase;
pub mod choked_flow;
pub mod compare_transient;
pub mod data;
pub mod error;
pub mod microfluidics;
pub mod mrs_data;
pub mod mrs_radiator;
pub mod nbs_chilldown;
pub mod nbs_initial_temperature;
pub mod nbs_trace_corpus;
pub mod network;
pub mod real_fluid;
pub mod reports;
pub mod schumann;
pub mod schumann_conjugate;
pub mod station_interp;
pub mod tank_self_pressurization;
pub mod trace_baseline;
pub mod trace_objectives;
pub mod ttwf_fluid_front_trace_evaluation;
pub mod ttwf_trace_evaluation;

pub use error::{Error, Result};

use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};

/// A steady solver: the validation cases take the solver as a closure so the
/// harness does not depend on how (or whether) `openflume-core` exposes one.
pub type SteadySolver<'a> = &'a dyn Fn(&NetworkConfig) -> Result<SteadyResult>;

/// A transient solver (see [`SteadySolver`]).
pub type TransientSolver<'a> = &'a dyn Fn(&NetworkConfig) -> Result<TransientResult>;
