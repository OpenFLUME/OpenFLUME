//! Transient thermal-fluid network solver (`transient.ts` + `transient/*`).
//!
//! | module       | role |
//! | ------------ | ---- |
//! | this module  | [`solve_transient`], the t = 0 protocol both steppers share ([`Run`]), and the options/progress types |
//! | `fixed`      | uniform `settings.dt` stepping |
//! | `adaptive`   | step-doubling error control with dt adaptation |
//! | [`setup`]    | boundary conditions, schedule breakpoints, stateful-component lifecycle |
//! | [`recorder`] | trajectory accumulation, TT-WF / fluid-front / capillary histories, partial results |
//!
//! Both steppers solve ONE state per call via
//! [`solve_state_step`] with the options
//! `solver::step_controls` derives from `settings`.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN,
// which is how the TypeScript guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

mod adaptive;
mod fixed;
pub mod recorder;
pub mod setup;

use crate::controller_runtime::{
    ControllerRuntime, controller_result_fields, create_controller_runtime,
};
use crate::js_compat::js_round;
use crate::logic_runtime::{
    LogicEventInfo, LogicRuntime, create_logic_runtime, logic_result_fields,
};
use crate::schema::{
    HookEvent, NetworkConfig, ResolvedNetworkConfig, TimeStepping, TransientResult,
};
use crate::solver::context::{
    build_logic_scope, build_solver_context_resolved, create_initial_state, resolve_config,
};
use crate::solver::step::{CancelToken, SolveStepResult, solve_state_step};
use crate::solver::step_controls::{StepControls, transient_step_controls};
use crate::solver::types::{SolverContext, SolverError, SolverResult, StepState};
use crate::solver::{update_conductor_latches, update_fluid_front_states};

pub use recorder::{Accumulators, HistoryRecorders, gas_volume};
pub use setup::{
    advance_stateful_components, apply_boundary_conditions, collect_schedule_breakpoints,
    restore_stateful_components, snapshot_stateful_components, stateful_component_state,
};

/// One progress report of a transient solve.
#[derive(Debug, Clone)]
pub struct TransientProgress {
    pub step: usize,
    /// Present for fixed stepping only.
    pub total_steps: Option<usize>,
    pub time: f64,
    pub end_time: f64,
    pub dt: Option<f64>,
    /// The trajectory recorded so far.
    pub partial: TransientResult,
}

/// Options of [`solve_transient`].
/// Progress callback of [`solve_transient`].
pub type TransientProgressFn<'a> = Box<dyn FnMut(&TransientProgress) + 'a>;

#[derive(Default)]
pub struct TransientOptions<'a> {
    pub on_progress: Option<TransientProgressFn<'a>>,
    /// Emission cadence override (default ~200 emissions per run).
    pub progress_interval: Option<usize>,
    pub should_abort: Option<Box<dyn Fn() -> bool + 'a>>,
    /// Cooperative cancellation, checked at least once per Newton iteration
    /// and once per time step; a cancelled run returns the partial
    /// trajectory with `aborted: true`.
    pub cancel: Option<CancelToken>,
}

impl TransientOptions<'_> {
    pub(super) fn aborted(&self) -> bool {
        self.should_abort.as_ref().is_some_and(|f| f())
            || self.cancel.as_ref().is_some_and(CancelToken::is_cancelled)
    }
}

/// Upper bound on the fixed-stepping step count `round(endTime / dt)`.
///
/// The TypeScript had no limit: a JS array grows lazily and an absurd ratio
/// simply ran (or hung the tab).  Here an unbounded count reached
/// `Vec::with_capacity` and aborted the process on a failed allocation, and
/// even below that the run is not useful: every step records at least the
/// step statistics plus ~12 f64 per node and ~7 per branch, so the smallest
/// network (one interior node, one branch) keeps ≳ 200 B per step and 10⁷
/// steps is already ≳ 2 GB of history and hours of Newton solves.  Ten
/// million is three orders of magnitude above the longest shipped example
/// (2 400 steps) and the validation suites, so it only rejects inputs that
/// could not complete anyway.  Adaptive stepping has no such count and is
/// not limited.
pub const MAX_TRANSIENT_STEPS: usize = 10_000_000;

/// Initial capacity reserved for the per-step statistic arrays.  Capping the
/// reservation keeps a large-but-legal run from committing memory up front;
/// beyond this the arrays grow geometrically as steps are accepted.
pub(super) const STEP_RESERVE_CAP: usize = 1 << 16;

/// Why `settings.endTime / settings.dt` is not a usable fixed step count.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TransientStepCountError {
    #[error(
        "settings.endTime and settings.dt must be finite (got endTime = {end_time}, dt = {dt})"
    )]
    NonFinite { end_time: f64, dt: f64 },
    #[error(
        "settings.endTime / settings.dt gives {steps:e} fixed time steps, more than the limit of \
         {max}; increase settings.dt, shorten settings.endTime, or use adaptive time stepping",
        max = MAX_TRANSIENT_STEPS
    )]
    TooMany { steps: f64 },
}

/// The number of fixed steps `round(endTime / dt)` (`fixedStepping.ts`),
/// rejected when it is not finite or exceeds [`MAX_TRANSIENT_STEPS`].
/// Callers have already checked `dt > 0` and `endTime > 0`.
pub fn fixed_step_count(end_time: f64, dt: f64) -> Result<usize, TransientStepCountError> {
    if !end_time.is_finite() || !dt.is_finite() {
        return Err(TransientStepCountError::NonFinite { end_time, dt });
    }
    let steps = js_round(end_time / dt);
    if !steps.is_finite() {
        return Err(TransientStepCountError::NonFinite { end_time, dt });
    }
    if steps > MAX_TRANSIENT_STEPS as f64 {
        return Err(TransientStepCountError::TooMany { steps });
    }
    // steps ≤ MAX_TRANSIENT_STEPS and finite here, so the cast is exact (a
    // negative ratio, which validation rejects, saturates to zero steps).
    Ok(steps as usize)
}

fn logic_err(e: impl std::fmt::Display) -> SolverError {
    SolverError::msg(e.to_string())
}

/// Solve a transient network from t = 0 to `settings.endTime`
/// (`solveTransient`).  Backward-Euler time integration with a coupled
/// Newton–Raphson solve at every step.
pub fn solve_transient(
    input: &NetworkConfig,
    options: TransientOptions<'_>,
) -> SolverResult<TransientResult> {
    let config = resolve_config(input, "solveTransient")?;
    let end_time = match config.settings.end_time {
        Some(e) if e > 0.0 => e,
        _ => {
            return Err(SolverError::msg(
                "Transient simulation requires settings.endTime > 0",
            ));
        }
    };
    if config.settings.time_stepping == Some(TimeStepping::Adaptive) {
        adaptive::run_adaptive(&config, end_time, options)
    } else {
        fixed::run_fixed(&config, end_time, options)
    }
}

/// What fixed and adaptive stepping share (`transient/runSetup.ts`).
pub(super) struct Run {
    pub(super) ctx: SolverContext,
    pub(super) state: StepState,
    pub(super) controllers: Option<ControllerRuntime>,
    pub(super) logic: Option<LogicRuntime>,
    pub(super) acc: Accumulators,
    pub(super) history: HistoryRecorders,
    pub(super) controls: StepControls,
}

impl Run {
    /// The t = 0 protocol.  ORDER is part of the numerical contract:
    /// controllers write `initialOutput` before the t = 0 boundary
    /// application; the accepted-state latches are seeded from the
    /// fully-initialised t = 0 state; the logic runtime's `init` fires last.
    pub(super) fn prepare(config: &ResolvedNetworkConfig) -> SolverResult<Run> {
        let mut ctx = build_solver_context_resolved(config)?;
        let mut controllers = create_controller_runtime(config, &ctx)?;
        if let Some(c) = controllers.as_mut() {
            c.initialize(&mut ctx)?;
        }
        let mut state = create_initial_state(&ctx, config)?;
        apply_boundary_conditions(&ctx, &mut state, 0.0)?;
        let mut history = HistoryRecorders::default();
        history.record_tt_wf(update_conductor_latches(&mut ctx, &state, None)?);
        history.record_fluid_front(update_fluid_front_states(&mut ctx, &state, None, None));
        history.record_capillary(&ctx, 0.0);
        let logic = create_logic_runtime(config).map_err(logic_err)?;
        let acc = recorder::init_transient_results(&ctx, &state)?;
        Ok(Run {
            ctx,
            state,
            controllers,
            logic,
            acc,
            history,
            controls: transient_step_controls(&config.settings),
        })
    }

    pub(super) fn partial(
        &self,
        step_index: usize,
        converged: bool,
        aborted: bool,
    ) -> TransientResult {
        recorder::build_partial(&self.acc, &self.history, step_index, converged, aborted)
    }

    pub(super) fn with_runtime_fields(&self, mut r: TransientResult) -> TransientResult {
        let lf = logic_result_fields(self.logic.as_ref());
        r.user_terminated = lf.user_terminated;
        r.termination_reason = lf.termination_reason;
        r.final_registers = lf.final_registers;
        r.final_controller_outputs = controller_result_fields(self.controllers.as_ref());
        r
    }

    pub(super) fn fire(
        &mut self,
        event: HookEvent,
        state: Option<&StepState>,
        info: LogicEventInfo,
    ) -> SolverResult<()> {
        if let Some(l) = self.logic.as_mut() {
            let scope = build_logic_scope(&self.ctx, state.unwrap_or(&self.state));
            l.fire(event, &scope, info).map_err(logic_err)?;
        }
        Ok(())
    }

    pub(super) fn user_terminated(&self) -> bool {
        self.logic.as_ref().is_some_and(|l| l.user_terminated)
    }

    /// Logic `init` at t = 0; true when a rule stopped the run before the
    /// first step.
    pub(super) fn fire_logic_init(&mut self) -> SolverResult<bool> {
        if self.logic.is_none() {
            return Ok(false);
        }
        self.fire(HookEvent::Init, None, info(0.0, None))?;
        if let (Some(c), Some(l)) = (self.controllers.as_mut(), self.logic.as_ref()) {
            c.sync_registers(&mut self.ctx, l)?;
        }
        if self.user_terminated() {
            self.fire(HookEvent::SolveEnd, None, info(0.0, None))?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn execute_registers(&mut self) -> SolverResult<()> {
        if let (Some(c), Some(l)) = (self.controllers.as_mut(), self.logic.as_ref()) {
            c.execute_registers(&mut self.ctx, l)?;
        }
        Ok(())
    }

    pub(super) fn solve(
        &mut self,
        state: &mut StepState,
        dt: f64,
        t: f64,
        prev: &StepState,
        cancel: Option<&CancelToken>,
    ) -> SolverResult<SolveStepResult> {
        let mut opts = self.controls.options();
        opts.dt = Some(dt);
        opts.t = Some(t);
        opts.prev_state = Some(prev);
        opts.cancel = cancel;
        solve_state_step(&mut self.ctx, state, &mut opts)
    }
}

pub(super) fn info(t: f64, dt: Option<f64>) -> LogicEventInfo {
    LogicEventInfo {
        t,
        dt,
        iter: None,
        residual: None,
    }
}

pub(super) fn info_iter(
    t: f64,
    dt: f64,
    iter: Option<usize>,
    residual: Option<f64>,
) -> LogicEventInfo {
    LogicEventInfo {
        t,
        dt: Some(dt),
        iter: iter.map(|i| i as f64),
        residual,
    }
}
