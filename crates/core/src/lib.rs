//! OpenFLUME core: a finite-volume thermo-fluid network simulator.
//!
//! The crate owns the persisted model (`schema`, `config`, the `.fn` `text`
//! format, `variants`), semantic `validate`ion, the fluid models (`fluids`,
//! backed by `openflume-heos` for real fluids), branch `components`, heat
//! transfer `correlations`, the steady and transient `solver`s, and the
//! sandboxed (Rhai) `usercode` extension points. See `docs/architecture.md`.
//!
//! The solver entry points are [`solver::solve_steady`] and
//! [`transient::solve_transient`]; both accept a cooperative cancel token.

pub mod capillary;
pub mod chemistry;
pub mod closure_params;
pub mod combustion;
pub mod components;
pub mod config;
pub mod constants;
pub mod continuation;
pub mod controller_runtime;
pub mod correlations;
pub mod dar_hartwig;
pub mod diagnostics;
pub mod dual;
pub mod fluid_assignment;
pub mod fluid_front;
pub mod fluids;
pub mod formula_fields;
pub mod geometry;
pub mod graph;
pub mod heat_pipe;
pub mod isolation;
pub mod js_compat;
pub mod logic_runtime;
/// Deterministic elementary functions, JavaScript family: V8's `Math.*`
/// (`openflume_heos::math::js`; see `openflume_heos::math` for the families).
pub use openflume_heos::math::js as math;
pub mod model_advisor;
pub mod param_bindings;
pub mod perf;
pub mod phase_change;
pub mod repeat;
pub mod result_findings;
pub mod scalar;
pub mod schema;
pub mod smooth;
pub mod solid_properties;
pub mod solver;
pub mod stiff_ode;
pub mod text;
pub mod thermoelectric;
pub mod topology;
pub mod transient;
pub mod tt_wf;
pub mod usercode;
pub mod validate;
pub mod variants;
