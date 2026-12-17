//! Options and results of the step solver.

use std::sync::Arc;

use crate::schema::{ClosureFluidState, Globalization, JacobianKind, SteadySolverKind};

use crate::schema::NodeId;
use crate::solver::energy_closure::EnergyClosure;
use crate::solver::types::{SolverContext, StepState};

/// Cooperative cancellation: a shared flag checked once per Newton iteration
/// and once per outer iteration / time step, and by user scripts while they
/// run inside a solve (`usercode::sandbox`, "Fluid calls and cancellation").
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<std::sync::atomic::AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Per-outer progress callback: `(ctx, state, outer, residual)`.
pub type StepProgress<'a> = dyn FnMut(&SolverContext, &StepState, usize, f64) + 'a;

/// Options of [`solve_state_step`](super::solve_state_step) (`SolveStepOptions`).
pub struct SolveStepOptions<'a> {
    pub dt: Option<f64>,
    pub t: Option<f64>,
    pub tol: f64,
    pub max_iterations: usize,
    pub relaxation: f64,
    pub prev_state: Option<&'a StepState>,
    pub max_outer: Option<usize>,
    pub on_progress: Option<&'a mut StepProgress<'a>>,
    pub should_abort: Option<&'a dyn Fn() -> bool>,
    pub cancel: Option<&'a CancelToken>,
    pub steady_solver: Option<SteadySolverKind>,
    pub globalization: Option<Globalization>,
    pub jacobian: Option<JacobianKind>,
    pub certify_after_coupling: bool,
    /// settings.closureFluidState: "lagged" evaluates convection h
    /// correlations at the FLUID state of `prev_state` and the current wall
    /// temperature (transient only).
    pub closure_fluid_state: Option<ClosureFluidState>,
}

impl SolveStepOptions<'_> {
    pub fn new(tol: f64, max_iterations: usize, relaxation: f64) -> Self {
        SolveStepOptions {
            dt: None,
            t: None,
            tol,
            max_iterations,
            relaxation,
            prev_state: None,
            max_outer: None,
            on_progress: None,
            should_abort: None,
            cancel: None,
            steady_solver: None,
            globalization: None,
            jacobian: None,
            certify_after_coupling: false,
            closure_fluid_state: None,
        }
    }

    pub(super) fn should_abort(&self) -> bool {
        self.should_abort.is_some_and(|f| f()) || self.cancel.is_some_and(CancelToken::is_cancelled)
    }
}

/// A per-attempt override of a setting that is itself optional: keep what the
/// options configured, or replace it (possibly by "not configured").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Override<T> {
    /// Use the value from [`SolveStepOptions`].
    #[default]
    Inherit,
    /// Use this value instead.
    Set(T),
}

/// Per-attempt overrides of the retry cascade.
#[derive(Debug, Clone, Default)]
pub(super) struct AttemptOverrides {
    /// Globalization: `Set(None)` means "the default strategy", distinct from
    /// `Inherit` (whatever `SolveStepOptions::globalization` says).
    pub(super) globalization: Override<Option<Globalization>>,
    pub(super) relaxation: Option<f64>,
    pub(super) max_iterations: Option<usize>,
    pub(super) max_outer: Option<usize>,
    /// Enthalpy warm start for selected nodes of the extended system,
    /// replacing the explicit predictor there (dome-exit restart).
    pub(super) energy_warm_start: Option<Vec<(usize, f64)>>,
}

/// How one state solve ended.  The three are exclusive: an aborted solve
/// never certifies, and a certified one was not aborted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StepOutcome {
    /// The transport Newton met the certifying bar AND every operator-split
    /// sub-step that mutates the state afterwards succeeded.
    Converged,
    /// The solve ran to one of its own exits (stalled, hopeless, outer or
    /// iteration budget, failed sub-step, last-resort property fallback)
    /// without certifying.
    #[default]
    NotConverged,
    /// `should_abort` / the cancel token stopped the solve; the state is the
    /// last iterate, not a solution.
    Aborted,
}

/// Result of one state solve (`SolveStepResult`).  The state is solved in
/// place.
///
/// [`outcome`](Self::outcome) is the single source of truth for the
/// `converged` / `aborted` flags of the public results
/// ([`converged`](Self::converged), [`aborted`](Self::aborted)).
/// `hit_outer_cap` is NOT part of it: it is a statistic about the outer
/// budget that holds for converged results too (a step certified by the best
/// outer iterate after the cap, or by a later retry tier after an earlier
/// tier ran out), so no outcome variant could carry it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SolveStepResult {
    pub outcome: StepOutcome,
    pub iterations: usize,
    /// Inner Newton iterations (Jacobian evaluations) summed over the outer
    /// iterations of this solve.
    pub newton_iterations: usize,
    /// Outer (Picard) coupling iterations (summed over the cascade attempts;
    /// outers skipped by the exact limit-cycle short-circuit count as run).
    pub outer_iterations: usize,
    /// True when an attempt ran its outer budget to the configured cap.
    /// Independent of `outcome`.
    pub hit_outer_cap: bool,
    pub residual: f64,
    pub residual_scaled: Option<f64>,
    pub ptc_delta_tau: Option<f64>,
    pub ptc_shrinks: Option<u32>,
    /// Internal nodes whose reaction sub-step integration failed.
    pub chemistry_failed: Vec<NodeId>,
    /// Last-resort property fallbacks during this step.
    pub property_fallbacks: u64,
    /// Steady solves: energy closure of the returned state
    /// ([`steady_energy_closure`](crate::solver::steady_energy_closure)); None for transient steps and aborted
    /// solves.
    pub energy_closure: Option<EnergyClosure>,
}

impl SolveStepResult {
    /// The solve certified (see [`StepOutcome::Converged`]).
    pub fn converged(&self) -> bool {
        self.outcome == StepOutcome::Converged
    }

    /// The solve was stopped from outside (see [`StepOutcome::Aborted`]).
    pub fn aborted(&self) -> bool {
        self.outcome == StepOutcome::Aborted
    }
}
