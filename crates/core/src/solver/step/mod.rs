//! The step solver (`solver/step.ts`): converge ONE state (a steady state, or
//! one implicit transient step of size dt) with a nested iteration:
//!
//! ```text
//!   solve_state_step          — retry cascade for hard transient real-fluid
//!     └ attempt               — one complete solve attempt:
//!         outer Picard loop   — couples the Newton unknowns to everything
//!           │                   solved segregatedly (enthalpy/temperature
//!           │                   updates, species transport, correlation
//!           │                   h-map refresh, solid-wall Newton)
//!           └ inner Newton    — solves R(x) = 0 for x = [P, ṁ (, h)] using
//!                               the kernel's residual/Jacobians, globalized
//!                               by a trust-region dogleg or line search,
//!                               with optional pseudo-transient continuation
//!                               (PTC) for stiff steady real-fluid cases.
//! ```
//!
//! Which unknowns the inner Newton owns depends on the mode:
//!   - real-fluid transient ("extended system"): [P, ṁ, h] simultaneously;
//!   - steady kineticEnergy ("coupled h-system", any EOS class): [P, ṁ, h]
//!     with stagnation-enthalpy energy rows;
//!   - real-fluid steady (segregated): [P, ṁ] in Newton; h is updated by the
//!     outer loop from the nodal energy balance;
//!   - ideal gas / incompressible ("legacy"): [P, ṁ] in Newton; T is updated
//!     by the outer loop from the nodal energy balance.
//!
//! Convergence certification, stall/hopeless-step detection and their
//! calibration are documented inline and in docs/solver-convergence.md.

mod attempt_setup;
mod certification;
mod convergence;
mod globalization;
mod inner_newton;
mod legacy_energy;
mod limit_cycle;
mod newton_system;
mod node_properties;
mod options;
mod outer_coupling;
mod outer_loop;
mod real_fluid_energy;
mod retry_cascade;
mod species;
mod thresholds;

pub use options::{CancelToken, SolveStepOptions, SolveStepResult, StepProgress};
pub use retry_cascade::solve_state_step;
pub use species::set_force_chemistry_failure;
pub use thresholds::MAX_OUTER_DEFAULT;
