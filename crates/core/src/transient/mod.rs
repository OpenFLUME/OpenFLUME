//! Transient thermal-fluid network solver (`transient.ts` + `transient/*`).
//!
//! | module       | role |
//! | ------------ | ---- |
//! | this module  | [`solve_transient`]: fixed (uniform `settings.dt`) and adaptive (step-doubling error control) time stepping, and the t = 0 protocol both share |
//! | [`setup`]    | boundary conditions, schedule breakpoints, stateful-component lifecycle |
//! | [`recorder`] | trajectory accumulation, TT-WF / fluid-front / capillary histories, partial results |
//!
//! Both steppers solve ONE state per call via
//! [`solve_state_step`] with the options
//! `solver::step_controls` derives from `settings`.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN,
// which is how the TypeScript guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod recorder;
pub mod setup;

use crate::controller_runtime::{
    ControllerRuntime, controller_result_fields, create_controller_runtime,
};
use crate::js_compat::{js_max, js_min, js_pow, js_round};
use crate::logic_runtime::{
    LogicEventInfo, LogicRuntime, create_logic_runtime, logic_result_fields,
};
use crate::schema::{
    HookEvent, NetworkConfig, ResolvedNetworkConfig, TimeStepping, TransientResult, TransientStats,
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
    fn aborted(&self) -> bool {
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
const STEP_RESERVE_CAP: usize = 1 << 16;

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
        run_adaptive(&config, end_time, options)
    } else {
        run_fixed(&config, end_time, options)
    }
}

/// What fixed and adaptive stepping share (`transient/runSetup.ts`).
struct Run {
    ctx: SolverContext,
    state: StepState,
    controllers: Option<ControllerRuntime>,
    logic: Option<LogicRuntime>,
    acc: Accumulators,
    history: HistoryRecorders,
    controls: StepControls,
}

impl Run {
    /// The t = 0 protocol.  ORDER is part of the numerical contract:
    /// controllers write `initialOutput` before the t = 0 boundary
    /// application; the accepted-state latches are seeded from the
    /// fully-initialised t = 0 state; the logic runtime's `init` fires last.
    fn prepare(config: &ResolvedNetworkConfig) -> SolverResult<Run> {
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

    fn partial(&self, step_index: usize, converged: bool, aborted: bool) -> TransientResult {
        recorder::build_partial(&self.acc, &self.history, step_index, converged, aborted)
    }

    fn with_runtime_fields(&self, mut r: TransientResult) -> TransientResult {
        let lf = logic_result_fields(self.logic.as_ref());
        r.user_terminated = lf.user_terminated;
        r.termination_reason = lf.termination_reason;
        r.final_registers = lf.final_registers;
        r.final_controller_outputs = controller_result_fields(self.controllers.as_ref());
        r
    }

    fn fire(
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

    fn user_terminated(&self) -> bool {
        self.logic.as_ref().is_some_and(|l| l.user_terminated)
    }

    /// Logic `init` at t = 0; true when a rule stopped the run before the
    /// first step.
    fn fire_logic_init(&mut self) -> SolverResult<bool> {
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

    fn execute_registers(&mut self) -> SolverResult<()> {
        if let (Some(c), Some(l)) = (self.controllers.as_mut(), self.logic.as_ref()) {
            c.execute_registers(&mut self.ctx, l)?;
        }
        Ok(())
    }

    fn solve(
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

fn info(t: f64, dt: Option<f64>) -> LogicEventInfo {
    LogicEventInfo {
        t,
        dt,
        iter: None,
        residual: None,
    }
}

fn info_iter(t: f64, dt: f64, iter: Option<usize>, residual: Option<f64>) -> LogicEventInfo {
    LogicEventInfo {
        t,
        dt: Some(dt),
        iter: iter.map(|i| i as f64),
        residual,
    }
}

/// `settings.timeStepping: 'fixed'` (`transient/fixedStepping.ts`): uniform
/// dt; every step is appended to the trajectory, even a non-converged one.
fn run_fixed(
    config: &ResolvedNetworkConfig,
    end_time: f64,
    mut options: TransientOptions<'_>,
) -> SolverResult<TransientResult> {
    let dt = match config.settings.dt {
        Some(dt) if dt > 0.0 => dt,
        _ => {
            return Err(SolverError::msg(
                "Transient simulation requires settings.dt > 0",
            ));
        }
    };
    let steps = fixed_step_count(end_time, dt)?;
    let mut run = Run::prepare(config)?;
    let progress_interval = options
        .progress_interval
        .unwrap_or_else(|| (((steps as f64) / 200.0).floor() as usize).max(1));
    if let Some(cb) = options.on_progress.as_mut() {
        cb(&TransientProgress {
            step: 0,
            total_steps: Some(steps),
            time: 0.0,
            end_time,
            dt: Some(dt),
            partial: run.partial(0, true, false),
        });
    }
    if run.fire_logic_init()? {
        let p = run.partial(0, true, false);
        return Ok(run.with_runtime_fields(p));
    }

    let mut all_converged = true;
    let reserve = steps.min(STEP_RESERVE_CAP);
    let mut step_residuals = Vec::with_capacity(reserve);
    let mut step_residuals_scaled = Vec::with_capacity(reserve);
    let mut step_newton = Vec::with_capacity(reserve);
    let mut step_outer = Vec::with_capacity(reserve);
    let mut outer_cap_steps = 0u32;
    let cancel = options.cancel.clone();

    for step in 1..=steps {
        if options.aborted() {
            run.fire(
                HookEvent::SolveEnd,
                None,
                info((step - 1) as f64 * dt, Some(dt)),
            )?;
            let p = run.partial(step - 1, all_converged, true);
            return Ok(run.with_runtime_fields(p));
        }
        let t = step as f64 * dt;
        // Logic stepStart before the candidate solve (state = last accepted
        // step); its register writes commit only if the step converges.
        let logic_snapshot = run.logic.as_ref().map(LogicRuntime::snapshot);
        run.fire(HookEvent::StepStart, None, info(t, Some(dt)))?;
        if run.user_terminated() {
            run.fire(HookEvent::SolveEnd, None, info(t - dt, Some(dt)))?;
            let p = run.partial(step - 1, all_converged, false);
            return Ok(run.with_runtime_fields(p));
        }
        if run.logic.is_some() {
            run.execute_registers()?;
        }
        let prev = run.state.clone();
        let mut state = std::mem::take(&mut run.state);
        apply_boundary_conditions(&run.ctx, &mut state, t)?;
        let res = run.solve(&mut state, dt, t, &prev, cancel.as_ref());
        run.state = state;
        let res = res?;

        if !res.converged {
            all_converged = false;
        }
        // Stateful extensions advance only from a genuinely converged step.
        if res.converged {
            let s = update_conductor_latches(&mut run.ctx, &run.state, Some(dt))?;
            run.history.record_tt_wf(s);
            let f = update_fluid_front_states(&mut run.ctx, &run.state, Some(dt), None);
            run.history.record_fluid_front(f);
        }
        step_residuals.push(res.residual);
        step_residuals_scaled.push(res.residual_scaled.unwrap_or(res.residual));
        step_newton.push(res.newton_iterations as u32);
        step_outer.push(res.outer_iterations as u32);
        if res.hit_outer_cap {
            outer_cap_steps += 1;
        }

        recorder::record_transient_step(
            &run.ctx,
            config,
            &mut run.acc,
            t,
            &run.state,
            Some((&prev, dt)),
        )?;

        if res.converged {
            // Branch-owned dynamics advance from the ACCEPTED state; PIDs run
            // against it; both take effect on the NEXT step.
            advance_stateful_components(&mut run.ctx, &run.state, dt, t);
            if let Some(c) = run.controllers.as_mut() {
                c.execute_pid(&mut run.ctx, &run.state, dt)?;
            }
            run.fire(
                HookEvent::StepAccepted,
                None,
                info_iter(t, dt, Some(res.iterations), Some(res.residual)),
            )?;
        } else {
            if let (Some(snap), Some(l)) = (logic_snapshot.as_ref(), run.logic.as_mut()) {
                l.restore(snap);
            }
            run.fire(
                HookEvent::StepRejected,
                Some(&prev),
                info_iter(t, dt, Some(res.iterations), Some(res.residual)),
            )?;
        }
        run.history.record_capillary(&run.ctx, t);
        if run.user_terminated() {
            run.fire(
                HookEvent::SolveEnd,
                None,
                info_iter(t, dt, Some(res.iterations), Some(res.residual)),
            )?;
            let mut p = run.partial(step, all_converged, false);
            p.step_residuals = Some(step_residuals);
            p.step_residuals_scaled = Some(step_residuals_scaled);
            p.step_newton_iterations = Some(step_newton);
            p.step_outer_iterations = Some(step_outer);
            p.outer_cap_steps = Some(outer_cap_steps);
            return Ok(run.with_runtime_fields(p));
        }
        if (step.is_multiple_of(progress_interval) || step == steps)
            && let Some(cb) = options.on_progress.as_mut()
        {
            cb(&TransientProgress {
                step,
                total_steps: Some(steps),
                time: t,
                end_time,
                dt: None,
                partial: run.partial(step, all_converged, false),
            });
        }
    }

    if run.logic.is_some() {
        if all_converged {
            run.fire(HookEvent::Converged, None, info(end_time, Some(dt)))?;
        }
        run.fire(HookEvent::SolveEnd, None, info(end_time, Some(dt)))?;
    }
    let mut r = recorder::build_full(&run.acc, &run.history, all_converged);
    r.step_residuals = Some(step_residuals);
    r.step_residuals_scaled = Some(step_residuals_scaled);
    r.step_newton_iterations = Some(step_newton);
    r.step_outer_iterations = Some(step_outer);
    r.outer_cap_steps = Some(outer_cap_steps);
    Ok(run.with_runtime_fields(r))
}

/// Adaptive-stepping statistics.
#[derive(Debug, Clone, Copy)]
struct Stats {
    accepted: u32,
    rejected: u32,
    dt_at_min: u32,
    min_dt: f64,
    max_dt: f64,
    outer_cap_steps: u32,
}

impl Stats {
    fn apply(&self, r: &mut TransientResult) {
        r.stats = Some(TransientStats {
            steps: self.accepted,
            rejected_steps: self.rejected,
            min_dt: self.min_dt,
            max_dt: self.max_dt,
            dt_at_min_count: Some(self.dt_at_min),
            accuracy_limited: Some(self.dt_at_min > 0),
        });
        r.outer_cap_steps = Some(self.outer_cap_steps);
    }
}

/// Component dynamic states are O(1) dimensionless (fractional opening).
const ABS_TOL_COMPONENT: f64 = 1e-3;

/// `settings.timeStepping: 'adaptive'` (`transient/adaptiveStepping.ts`):
/// step-doubling local error estimation over the dynamic states.  A rejected
/// step is retried with a smaller dt; dt is adapted within [dtMin, dtMax] and
/// truncated so every accepted step lands exactly on schedule breakpoints and
/// `endTime`.
#[allow(clippy::too_many_lines)]
fn run_adaptive(
    config: &ResolvedNetworkConfig,
    end_time: f64,
    mut options: TransientOptions<'_>,
) -> SolverResult<TransientResult> {
    let a = config
        .settings
        .adaptive
        .clone()
        .ok_or_else(|| SolverError::msg("adaptive time stepping requires settings.adaptive"))?;
    let dt_min = a.dt_min;
    let dt_max = a.dt_max;
    let rel_tol = a.rel_tol;
    let abs_tol_p = a.abs_tol_p.unwrap_or(100.0);
    let abs_tol_t = a.abs_tol_t.unwrap_or(0.01);
    let abs_tol_mdot = a.abs_tol_mdot.unwrap_or(1e-4);
    let safety = a.safety.unwrap_or(0.9);
    let dt_initial = a
        .dt_initial
        .or(config.settings.dt)
        .unwrap_or_else(|| (dt_min * dt_max).sqrt());
    let mut current_dt = js_min(dt_max, js_max(dt_min, dt_initial));

    let mut run = Run::prepare(config)?;
    let mut stats = Stats {
        accepted: 0,
        rejected: 0,
        dt_at_min: 0,
        min_dt: current_dt,
        max_dt: current_dt,
        outer_cap_steps: 0,
    };
    let mut all_converged = true;
    let cancel = options.cancel.clone();

    if let Some(cb) = options.on_progress.as_mut() {
        cb(&TransientProgress {
            step: 0,
            total_steps: None,
            time: 0.0,
            end_time,
            dt: Some(current_dt),
            partial: run.partial(0, true, false),
        });
    }
    if run.fire_logic_init()? {
        let mut p = run.partial(0, true, false);
        stats.apply(&mut p);
        return Ok(run.with_runtime_fields(p));
    }

    let bps = collect_schedule_breakpoints(config, end_time);
    let mut t = 0.0;
    let mut next_bp = 0usize;
    let progress_interval = options
        .progress_interval
        .unwrap_or_else(|| ((end_time / (current_dt * 200.0)).floor() as usize).max(1));
    // `t` accumulates the accepted dts, so after the step that lands on
    // endTime it can sit a few ulps short of it (0.49999999999999994 for 0.5).
    // Treating that residue as "one more step" would attempt a ~1e-16 s step,
    // which a stiff momentum row (fluid inertia: (L/A)·Δṁ/dt) cannot converge
    // — and the run would be reported unconverged at its own end time.
    let t_eps = 1e-12 * js_max(end_time, 1.0);
    let reached_end = |t: f64| end_time - t <= t_eps;

    while !reached_end(t) {
        if options.aborted() {
            run.fire(HookEvent::SolveEnd, None, info(t, Some(current_dt)))?;
            let mut p = run.partial(stats.accepted as usize, all_converged, true);
            stats.apply(&mut p);
            return Ok(run.with_runtime_fields(p));
        }
        while next_bp < bps.len() && bps[next_bp] <= t {
            next_bp += 1;
        }
        let next_event = if next_bp < bps.len() {
            bps[next_bp]
        } else {
            end_time
        };
        let max_dt_now = next_event - t;
        let mut dt = js_min(js_min(current_dt, max_dt_now), end_time - t);
        if dt <= 0.0 {
            dt = dt_min;
        }

        let mut step_accepted = false;
        let mut nr_failed_at_min = false;
        let mut accepted_mid: Option<StepState> = None;
        let mut accepted_iter: Option<usize> = None;
        let mut accepted_residual: Option<f64> = None;
        let certified_accepted = true;
        let lifecycle_base_state = run.state.clone();

        while !step_accepted {
            if run.user_terminated() {
                break;
            }
            if options.aborted() {
                run.fire(HookEvent::SolveEnd, None, info(t, Some(dt)))?;
                let mut p = run.partial(stats.accepted as usize, all_converged, true);
                stats.apply(&mut p);
                return Ok(run.with_runtime_fields(p));
            }
            // stepStart register writes are SPECULATIVE: rolled back before
            // stepRejected fires.
            let logic_snapshot = run.logic.as_ref().map(LogicRuntime::snapshot);
            run.fire(HookEvent::StepStart, None, info(t + dt, Some(dt)))?;
            if run.user_terminated() {
                run.fire(HookEvent::SolveEnd, None, info(t, Some(dt)))?;
                let mut p = run.partial(stats.accepted as usize, all_converged, false);
                stats.apply(&mut p);
                return Ok(run.with_runtime_fields(p));
            }
            if run.logic.is_some() {
                run.execute_registers()?;
            }
            let reject_candidate = |run: &mut Run, dt: f64| -> SolverResult<()> {
                if run.logic.is_none() {
                    return Ok(());
                }
                if let (Some(snap), Some(l)) = (logic_snapshot.as_ref(), run.logic.as_mut()) {
                    l.restore(snap);
                }
                run.fire(HookEvent::StepRejected, None, info(t + dt, Some(dt)))
            };

            // One backward-Euler candidate from `from`, boundary conditions at
            // its target time; None when the Newton did not certify.
            let candidate = |run: &mut Run,
                             stats: &mut Stats,
                             from: &StepState,
                             step_dt: f64,
                             target: f64|
             -> SolverResult<Option<(StepState, SolveStepResult)>> {
                let mut s = from.clone();
                apply_boundary_conditions(&run.ctx, &mut s, target)?;
                let res = run.solve(&mut s, step_dt, target, from, cancel.as_ref())?;
                if res.hit_outer_cap {
                    stats.outer_cap_steps += 1;
                }
                Ok(res.converged.then_some((s, res)))
            };
            // Stateful components advance along EACH candidate trajectory;
            // every exit that does not accept returns them to the accepted
            // state's components.
            let components_at_start = snapshot_stateful_components(&run.ctx);

            macro_rules! halve_or_give_up {
                () => {{
                    restore_stateful_components(&mut run.ctx, &components_at_start);
                    reject_candidate(&mut run, dt)?;
                    if dt <= dt_min {
                        all_converged = false;
                        nr_failed_at_min = true;
                        break;
                    }
                    dt = js_max(dt_min, dt / 2.0);
                    continue;
                }};
            }

            let base = run.state.clone();
            // One full BE step of size dt.
            let Some((s1, _)) = candidate(&mut run, &mut stats, &base, dt, t + dt)? else {
                halve_or_give_up!();
            };
            advance_stateful_components(&mut run.ctx, &s1, dt, t + dt);
            let components1 = stateful_component_state(&run.ctx);
            restore_stateful_components(&mut run.ctx, &components_at_start);

            // Two BE steps of dt/2.
            let Some((s_mid, _)) = candidate(&mut run, &mut stats, &base, dt / 2.0, t + dt / 2.0)?
            else {
                halve_or_give_up!();
            };
            advance_stateful_components(&mut run.ctx, &s_mid, dt / 2.0, t + dt / 2.0);
            let Some((s2, res2)) = candidate(&mut run, &mut stats, &s_mid, dt / 2.0, t + dt)?
            else {
                halve_or_give_up!();
            };
            advance_stateful_components(&mut run.ctx, &s2, dt / 2.0, t + dt);
            let components2 = stateful_component_state(&run.ctx);

            // Error estimate: weighted RMS over every DYNAMIC state — internal-node
            // P and T (or h for enthalpy-state fluids), solid T, the mass flow of
            // branches with fluid inertia (an ODE state, not an algebraic result),
            // and the components' own integrated state.
            let ctx = &run.ctx;
            let mut sum_sq = 0.0;
            let mut n_vars = 0usize;
            for &i in &ctx.internal_nodes {
                let y2p = s2.node_p[i];
                let diff_p = y2p - s1.node_p[i];
                let scale_p = abs_tol_p + rel_tol * y2p.abs();
                sum_sq += js_pow(diff_p / scale_p, 2.0);
                n_vars += 1;
                if ctx.node_fluid[i].capabilities().enthalpy_state {
                    let y2h = s2.h(i).unwrap_or(f64::NAN);
                    let diff_h = y2h - s1.h(i).unwrap_or(f64::NAN);
                    let scale_h = 1000.0 + rel_tol * y2h.abs();
                    sum_sq += js_pow(diff_h / scale_h, 2.0);
                } else {
                    let y2t = s2.node_t[i];
                    let diff_t = y2t - s1.node_t[i];
                    let scale_t = abs_tol_t + rel_tol * y2t.abs();
                    sum_sq += js_pow(diff_t / scale_t, 2.0);
                }
                n_vars += 1;
            }
            for &k in &ctx.solid_unknowns {
                let y2t = s2.solid_t[k];
                let diff_t = y2t - s1.solid_t[k];
                let scale_t = abs_tol_t + rel_tol * y2t.abs();
                sum_sq += js_pow(diff_t / scale_t, 2.0);
                n_vars += 1;
            }
            for j in 0..ctx.branches.len() {
                if ctx.branches[j].inertia != Some(true) {
                    continue;
                }
                let y2m = s2.mdots[j];
                let diff_m = y2m - s1.mdots[j];
                let scale_m = abs_tol_mdot + rel_tol * y2m.abs();
                sum_sq += js_pow(diff_m / scale_m, 2.0);
                n_vars += 1;
            }
            for k in 0..components2.len() {
                let diff_c = components2[k] - components1[k];
                let scale_c = ABS_TOL_COMPONENT + rel_tol * components2[k].abs();
                sum_sq += js_pow(diff_c / scale_c, 2.0);
                n_vars += 1;
            }
            let err = if n_vars > 0 {
                (sum_sq / n_vars as f64).sqrt()
            } else {
                0.0
            };

            let growth_of = |err: f64| {
                let mut g = safety * js_pow(err, -0.5);
                if !g.is_finite() || g > 5.0 {
                    g = 5.0;
                }
                if g < 0.2 {
                    g = 0.2;
                }
                g
            };
            if err <= 1.0 {
                step_accepted = true;
                run.state = s2;
                accepted_mid = Some(s_mid);
                accepted_iter = Some(res2.iterations);
                accepted_residual = Some(res2.residual);
                current_dt = js_min(dt_max, js_max(dt_min, dt * growth_of(err)));
            } else {
                stats.rejected += 1;
                if dt <= dt_min {
                    // Accepted at the error-control floor: nonlinear
                    // convergence holds; stats expose the accuracy limit.
                    step_accepted = true;
                    stats.dt_at_min += 1;
                    run.state = s2;
                    accepted_mid = Some(s_mid);
                    accepted_iter = Some(res2.iterations);
                    accepted_residual = Some(res2.residual);
                    current_dt = dt_min;
                } else {
                    restore_stateful_components(&mut run.ctx, &components_at_start);
                    reject_candidate(&mut run, dt)?;
                    let mut dt_new = dt * growth_of(err);
                    if dt_new < dt_min {
                        dt_new = dt_min;
                    }
                    dt = dt_new;
                }
            }
        }

        // A stop requested by a stepRejected rule ends the run at the last
        // ACCEPTED state.
        if run.user_terminated() {
            run.fire(HookEvent::SolveEnd, None, info(t, Some(dt)))?;
            let mut p = run.partial(stats.accepted as usize, all_converged, false);
            stats.apply(&mut p);
            return Ok(run.with_runtime_fields(p));
        }
        if nr_failed_at_min {
            break;
        }

        t += dt;
        stats.accepted += 1;
        // darrHartwig + ttWf: the step was ACCEPTED (state = s2) — commit the
        // accepted-step correlation states exactly once per accepted step, with
        // the accepted dt.  Rejected trial steps (the candidate loop above)
        // never reach this call, so their proposals never touch the committed
        // state.  The fluid-front commit receives the accepted HALF-step state
        // as well: its two-substep update follows the accepted trajectory
        // (update_fluid_front_states has the rationale).
        if certified_accepted {
            let s = update_conductor_latches(&mut run.ctx, &run.state, Some(dt))?;
            run.history.record_tt_wf(s);
            let f = update_fluid_front_states(
                &mut run.ctx,
                &run.state,
                Some(dt),
                accepted_mid.as_ref(),
            );
            run.history.record_fluid_front(f);
        }
        if dt < stats.min_dt {
            stats.min_dt = dt;
        }
        if dt > stats.max_dt {
            stats.max_dt = dt;
        }
        // The accepted state is the second half-step solution: its momentum
        // rows were solved from the mid state with dt/2.
        recorder::record_transient_step(
            &run.ctx,
            config,
            &mut run.acc,
            t,
            &run.state,
            accepted_mid.as_ref().map(|m| (m, dt / 2.0)),
        )?;
        run.history.record_capillary(&run.ctx, t);
        if certified_accepted && let Some(c) = run.controllers.as_mut() {
            c.execute_pid(&mut run.ctx, &run.state, dt)?;
        }
        let ev = if certified_accepted {
            HookEvent::StepAccepted
        } else {
            HookEvent::StepRejected
        };
        let scope_state = if certified_accepted {
            None
        } else {
            Some(&lifecycle_base_state)
        };
        run.fire(
            ev,
            scope_state,
            info_iter(t, dt, accepted_iter, accepted_residual),
        )?;
        if run.user_terminated() {
            run.fire(
                HookEvent::SolveEnd,
                None,
                info_iter(t, dt, accepted_iter, accepted_residual),
            )?;
            let mut p = run.partial(stats.accepted as usize, all_converged, false);
            stats.apply(&mut p);
            return Ok(run.with_runtime_fields(p));
        }
        if ((stats.accepted as usize).is_multiple_of(progress_interval) || reached_end(t))
            && let Some(cb) = options.on_progress.as_mut()
        {
            cb(&TransientProgress {
                step: stats.accepted as usize,
                total_steps: None,
                time: t,
                end_time,
                dt: Some(dt),
                partial: run.partial(stats.accepted as usize, all_converged, false),
            });
        }
    }

    if run.logic.is_some() {
        if reached_end(t) && all_converged {
            run.fire(HookEvent::Converged, None, info(t, Some(current_dt)))?;
        }
        run.fire(HookEvent::SolveEnd, None, info(t, Some(current_dt)))?;
    }
    let mut r = recorder::build_full(&run.acc, &run.history, all_converged);
    stats.apply(&mut r);
    Ok(run.with_runtime_fields(r))
}
