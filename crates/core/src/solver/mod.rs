//! Thermal-fluid network solver.
//!
//! Start with the two drivers and drill down as needed:
//!
//! | module                 | role |
//! | ---------------------- | ---- |
//! | [`steady`]             | [`solve_steady`] — the steady-state driver (`solve_transient` lives in [`crate::transient`] and uses the same step solver with a dt) |
//! | [`step`]               | [`solve_state_step`] — converge ONE state: the retry cascade, the outer Picard loop, the inner Newton loop with trust-region/line-search globalization and PTC |
//! | [`kernel`]             | the residual R(x) over x = [P, ṁ (, h)] and the FD + hybrid-dual Jacobian builders, written once generic over the evaluation scalar |
//! | [`thermal`]            | the segregated solid/ambient wall subsystem |
//! | [`conductor_h`]        | convection h-map refresh + step-boundary commits of the stateful correlation/front models |
//! | [`context`]            | [`build_solver_context`] / [`create_initial_state`] / [`build_logic_scope`] |
//! | [`types`]              | [`SolverContext`] and [`StepState`] |
//! | [`dof_map`]            | column layout of the Newton unknown vector |
//! | `draw`                 | phase-selective outflow of a branch end (`Branch::draw`) |
//! | [`pressure_drop`]      | branch ΔP wrapper (elevation term + zero-flow linearisation) |
//! | [`safe_props`]         | crash-proof real-fluid property access ([`props`] adapts it to [`SolverError`]) |
//! | [`linalg`]             | dense Gaussian elimination + small vector helpers |
//! | [`derived_properties`] | reporting-only derived quantities shared by the steady packer and the transient recorder |
//! | [`junction_summary`]   | reacting-junction reporting summary |
//! | [`heat_exchanger`]     | heat-exchanger duties at a solved state (closure, result) |
//! | [`turbomachinery`]     | turbine and compressor work, performance and shaft speed (steady balance, spin-up) |
//! | [`energy_closure`]     | steady energy closure of a candidate state (soft-exit gate, result report) |
//! | [`admissibility`]      | transonic second-law audit (root selection) |
//! | [`step_controls`]      | the one place `settings` becomes step options |

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN, which
// is how the guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod admissibility;
pub mod conductor_h;
pub mod context;
pub mod derived_properties;
pub mod dof_map;
pub(crate) mod draw;
pub mod energy_closure;
pub mod heat_exchanger;
pub mod interfaces;
pub mod junction_summary;
pub mod kernel;
mod law_memo;
pub mod linalg;
pub mod matrix;
pub mod mixture;
pub mod outer_cycle;
pub mod pressure_drop;
pub mod props;
pub mod safe_props;
pub mod steady;
pub mod step;
pub mod step_controls;
pub mod tanks;
pub mod thermal;
pub mod turbomachinery;
pub mod types;

pub use conductor_h::{
    HMap, compute_conductor_h_map, update_conductor_latches, update_fluid_front_states,
};
pub use context::{
    build_logic_scope, build_solver_context, build_solver_context_resolved, create_initial_state,
};
pub use derived_properties::{
    branch_derived_properties, conductor_heat_flux, node_derived_properties,
};
pub use energy_closure::{ENERGY_CLOSURE_REL_BOUND, EnergyClosure, steady_energy_closure};
pub use junction_summary::compute_junction_summaries;
pub use kernel::{JacobianProbeResult, ProbeOptions, probe_jacobians};
pub use pressure_drop::component_pressure_drop;
pub use steady::{SteadyOptions, solve_steady};
pub use step::{CancelToken, SolveStepOptions, SolveStepResult, StepOutcome, solve_state_step};
pub use thermal::{ThermalOptions, compute_conductor_heat_rate, probe_thermal_subsystem};
pub use types::{ConductorEntry, SolverContext, SolverError, SolverResult, StepState};
