//! The one place `settings` becomes step-solver options
//! (`solver/stepControls.ts`).
//!
//! Steady and transient solves share the same Newton kernel but not the same
//! defaults:
//!  - globalization defaults to `trustRegion` for steady solves (far from the
//!    root, the dogleg's step-length control earns its keep) and to
//!    `lineSearch` for transient steps (start at the previous accepted state);
//!  - `steadySolver` (PTC vs direct Newton) exists only for steady solves;
//!  - `certifyAfterCoupling`, `maxOuter` (settings.maxOuterIterations) and
//!    `closureFluidState` are transient-only.

use super::step::SolveStepOptions;
use crate::schema::{ClosureFluidState, Globalization, JacobianKind, Settings, SteadySolverKind};

/// Fields of the step options that come from `settings`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepControls {
    pub tol: f64,
    pub max_iterations: usize,
    pub relaxation: f64,
    pub jacobian: JacobianKind,
    pub globalization: Globalization,
    pub steady_solver: Option<SteadySolverKind>,
    pub certify_after_coupling: bool,
    pub max_outer: Option<usize>,
    pub closure_fluid_state: Option<ClosureFluidState>,
}

impl StepControls {
    /// Step options for these controls (callbacks/dt/t/prev filled by the
    /// driver).
    pub fn options<'a>(&self) -> SolveStepOptions<'a> {
        let mut o = SolveStepOptions::new(self.tol, self.max_iterations, self.relaxation);
        o.jacobian = Some(self.jacobian);
        o.globalization = Some(self.globalization);
        o.steady_solver = self.steady_solver;
        o.certify_after_coupling = self.certify_after_coupling;
        o.max_outer = self.max_outer;
        o.closure_fluid_state = self.closure_fluid_state;
        o
    }
}

pub fn steady_step_controls(settings: &Settings) -> StepControls {
    StepControls {
        tol: settings.tolerance,
        max_iterations: settings.max_iterations as usize,
        relaxation: settings.relaxation.unwrap_or(1.0),
        jacobian: settings.jacobian.unwrap_or(JacobianKind::Hybrid),
        globalization: settings.globalization.unwrap_or(Globalization::TrustRegion),
        steady_solver: Some(settings.steady_solver.unwrap_or(SteadySolverKind::Ptc)),
        certify_after_coupling: false,
        max_outer: None,
        closure_fluid_state: None,
    }
}

pub fn transient_step_controls(settings: &Settings) -> StepControls {
    StepControls {
        tol: settings.tolerance,
        max_iterations: settings.max_iterations as usize,
        relaxation: settings.relaxation.unwrap_or(1.0),
        jacobian: settings.jacobian.unwrap_or(JacobianKind::Hybrid),
        globalization: settings.globalization.unwrap_or(Globalization::LineSearch),
        steady_solver: None,
        certify_after_coupling: settings.certify_after_coupling == Some(true),
        // None keeps the attempt's built-in default (1000 outers).
        max_outer: settings.max_outer_iterations.map(|v| v as usize),
        closure_fluid_state: Some(
            settings
                .closure_fluid_state
                .unwrap_or(ClosureFluidState::Current),
        ),
    }
}
