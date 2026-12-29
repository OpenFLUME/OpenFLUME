//! Adaptive time stepping by step-doubling error control.

use super::{
    Run, RunStatus, TransientOptions, TransientProgress, advance_stateful_components,
    apply_boundary_conditions, collect_schedule_breakpoints, info, info_iter, recorder,
    restore_stateful_components, snapshot_stateful_components, stateful_component_state,
};
use indexmap::IndexMap;

use super::setup::StatefulComponentSnapshot;
use crate::js_compat::{js_max, js_min, js_pow};
use crate::logic_runtime::{LogicEventInfo, LogicRuntime};
use crate::schema::{
    AdaptiveSettings, HookEvent, ResolvedNetworkConfig, ShaftResult, TransientResult,
    TransientStats,
};
use crate::solver::heat_exchanger::check_exchanger_outlets;
use crate::solver::step::CancelToken;
use crate::solver::step::SolveStepResult;
use crate::solver::turbomachinery::shaft_samples;
use crate::solver::types::{SolverContext, SolverError, SolverResult, StepState};
use crate::solver::{update_conductor_latches, update_fluid_front_states};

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

/// Tolerances and limits of the step-doubling error control
/// (`settings.adaptive`, with the documented defaults filled in).
struct AdaptiveLimits {
    dt_min: f64,
    dt_max: f64,
    rel_tol: f64,
    /// Absolute tolerances of the error norm: pressure \[Pa\], temperature
    /// \[K\], mass flow \[kg/s\] (inertial branches only).
    abs_tol_p: f64,
    abs_tol_t: f64,
    abs_tol_mdot: f64,
    /// Step-size safety factor of the controller.
    safety: f64,
}

/// Absolute enthalpy tolerance \[J/kg\] of the error norm for enthalpy-state
/// fluids.
const ABS_TOL_H: f64 = 1000.0;
/// Bounds of the dt growth factor per step.
const GROWTH_MAX: f64 = 5.0;
const GROWTH_MIN: f64 = 0.2;

impl AdaptiveLimits {
    fn new(a: &AdaptiveSettings) -> Self {
        AdaptiveLimits {
            dt_min: a.dt_min,
            dt_max: a.dt_max,
            rel_tol: a.rel_tol,
            abs_tol_p: a.abs_tol_p.unwrap_or(100.0),
            abs_tol_t: a.abs_tol_t.unwrap_or(0.01),
            abs_tol_mdot: a.abs_tol_mdot.unwrap_or(1e-4),
            safety: a.safety.unwrap_or(0.9),
        }
    }

    /// Step-size factor for a local error estimate `err` (1 = at tolerance):
    /// `safety · err^(-1/2)` (first-order method), limited to
    /// [`GROWTH_MIN`, `GROWTH_MAX`].
    fn growth_of(&self, err: f64) -> f64 {
        let mut g = self.safety * js_pow(err, -0.5);
        if !g.is_finite() || g > GROWTH_MAX {
            g = GROWTH_MAX;
        }
        if g < GROWTH_MIN {
            g = GROWTH_MIN;
        }
        g
    }

    /// Error estimate: weighted RMS of the difference between the one-step
    /// (`s1`) and the two-half-step (`s2`) solutions over every DYNAMIC state
    /// — internal-node P and T (or h for enthalpy-state fluids), solid T, the
    /// mass flow of branches with fluid inertia (an ODE state, not an
    /// algebraic result), the interface displacements, and the components' own
    /// integrated state (`components1`, `components2`).  Each term is scaled by
    /// `abs_tol + rel_tol·|y₂|`; an error of 1 is exactly at tolerance.  The
    /// mass fractions of a mixture node are not terms of their own: their
    /// error enters through the node's P and h.
    fn error_norm(
        &self,
        ctx: &SolverContext,
        s1: &StepState,
        s2: &StepState,
        components1: &[f64],
        components2: &[f64],
    ) -> f64 {
        let rel_tol = self.rel_tol;
        let mut sum_sq = 0.0;
        let mut n_vars = 0usize;
        for &i in &ctx.internal_nodes {
            let y2p = s2.node_p[i];
            let diff_p = y2p - s1.node_p[i];
            let scale_p = self.abs_tol_p + rel_tol * y2p.abs();
            sum_sq += js_pow(diff_p / scale_p, 2.0);
            n_vars += 1;
            if ctx.node_fluid[i].capabilities().enthalpy_state {
                let y2h = s2.h_or_nan(i);
                let diff_h = y2h - s1.h_or_nan(i);
                let scale_h = ABS_TOL_H + rel_tol * y2h.abs();
                sum_sq += js_pow(diff_h / scale_h, 2.0);
            } else {
                let y2t = s2.node_t[i];
                let diff_t = y2t - s1.node_t[i];
                let scale_t = self.abs_tol_t + rel_tol * y2t.abs();
                sum_sq += js_pow(diff_t / scale_t, 2.0);
            }
            n_vars += 1;
        }
        for &k in &ctx.solid_unknowns {
            let y2t = s2.solid_t[k];
            let diff_t = y2t - s1.solid_t[k];
            let scale_t = self.abs_tol_t + rel_tol * y2t.abs();
            sum_sq += js_pow(diff_t / scale_t, 2.0);
            n_vars += 1;
        }
        for j in 0..ctx.branches.len() {
            if ctx.branches[j].inertia != Some(true) {
                continue;
            }
            let y2m = s2.mdots[j];
            let diff_m = y2m - s1.mdots[j];
            let scale_m = self.abs_tol_mdot + rel_tol * y2m.abs();
            sum_sq += js_pow(diff_m / scale_m, 2.0);
            n_vars += 1;
        }
        for (k, itf) in ctx.interfaces.iter().enumerate() {
            // Absolute displacement tolerance: 0.1 % of the stroke.
            let y2x = s2.iface_x[k];
            let diff_x = y2x - s1.iface_x[k];
            let scale_x = 1e-3 * itf.stroke() + rel_tol * y2x.abs();
            sum_sq += js_pow(diff_x / scale_x, 2.0);
            n_vars += 1;
        }
        for k in 0..components2.len() {
            let diff_c = components2[k] - components1[k];
            let scale_c = ABS_TOL_COMPONENT + rel_tol * components2[k].abs();
            sum_sq += js_pow(diff_c / scale_c, 2.0);
            n_vars += 1;
        }
        if n_vars > 0 {
            (sum_sq / n_vars as f64).sqrt()
        } else {
            0.0
        }
    }
}

/// What the accepted step leaves for its commit.
struct AcceptedStep {
    /// The mid-point state of the two half steps.
    mid: StepState,
    /// One sample of every shaft at the accepted state.
    shafts: Vec<ShaftResult>,
    /// Newton iteration count and residual of the second half step.
    iterations: usize,
    residual: f64,
}

/// How the candidate loop of one step ended.
enum StepLoopExit {
    /// A candidate was accepted; the accepted state is in `Run::state`.
    Accepted(Box<AcceptedStep>),
    /// dt was halved down to `dt_min` and a Newton solve still failed.
    FailedAtMinDt,
    /// A logic rule asked to stop the run.
    UserTerminated,
    /// The caller aborted the run.
    Aborted,
}

/// What to do after a failed candidate.
enum Halved {
    /// dt was halved: try again.
    Retry,
    /// Already at `dt_min`: give up on this step.
    GiveUp,
}

/// The adaptive run: the shared [`Run`] plus the stepper's own state.
struct AdaptiveRun {
    run: Run,
    limits: AdaptiveLimits,
    stats: Stats,
    all_converged: bool,
    /// dt proposed for the next step.
    current_dt: f64,
    cancel: Option<CancelToken>,
}

/// `settings.timeStepping: 'adaptive'`: step-doubling local error estimation
/// over the dynamic states.  A rejected step is retried with a smaller dt; dt
/// is adapted within [dtMin, dtMax] and truncated so every accepted step lands
/// exactly on schedule breakpoints and `endTime`.
///
/// Each step of size dt is solved twice by backward Euler from the accepted
/// state: once as one step (`s1`) and once as two steps of dt/2 (`s2`, the
/// accepted solution).  `‖s2 − s1‖` weighted by [`AdaptiveLimits`] estimates
/// the local error of the one-step solution; the step is accepted when it is
/// ≤ 1, and dt is rescaled by `safety·err^(-1/2)`.  A candidate whose Newton
/// does not certify halves dt instead; a step already at `dt_min` that fails
/// error control is accepted anyway (the stats expose the accuracy limit),
/// one that fails the Newton solve ends the run.
pub(super) fn run_adaptive(
    config: &ResolvedNetworkConfig,
    end_time: f64,
    mut options: TransientOptions<'_>,
) -> SolverResult<TransientResult> {
    let a = config
        .settings
        .adaptive
        .clone()
        .ok_or(SolverError::MissingAdaptiveSettings)?;
    let limits = AdaptiveLimits::new(&a);
    let dt_initial = a
        .dt_initial
        .or(config.settings.dt)
        .unwrap_or_else(|| (limits.dt_min * limits.dt_max).sqrt());
    let current_dt = js_min(limits.dt_max, js_max(limits.dt_min, dt_initial));

    let run = Run::prepare(config)?;
    let mut ar = AdaptiveRun {
        run,
        limits,
        stats: Stats {
            accepted: 0,
            rejected: 0,
            dt_at_min: 0,
            min_dt: current_dt,
            max_dt: current_dt,
            outer_cap_steps: 0,
        },
        all_converged: true,
        current_dt,
        cancel: options.cancel.clone(),
    };

    if let Some(cb) = options.on_progress.as_mut() {
        cb(&TransientProgress {
            step: 0,
            total_steps: None,
            time: 0.0,
            end_time,
            dt: Some(ar.current_dt),
            partial: ar.run.partial(0, RunStatus::running(true)),
        });
    }
    if ar.run.fire_logic_init()? {
        let mut p = ar.run.partial(0, RunStatus::running(true));
        ar.stats.apply(&mut p);
        return Ok(ar.run.with_runtime_fields(p));
    }

    let bps = collect_schedule_breakpoints(config, end_time);
    let mut t = 0.0;
    let mut next_bp = 0usize;
    let progress_interval = options
        .progress_interval
        .unwrap_or_else(|| ((end_time / (ar.current_dt * 200.0)).floor() as usize).max(1));
    // `t` accumulates the accepted dts, so after the step that lands on
    // endTime it can sit a few ulps short of it (0.49999999999999994 for 0.5).
    // Treating that residue as "one more step" would attempt a ~1e-16 s step,
    // which a stiff momentum row (fluid inertia: (L/A)·Δṁ/dt) cannot converge
    // — and the run would be reported unconverged at its own end time.
    let t_eps = 1e-12 * js_max(end_time, 1.0);
    let reached_end = |t: f64| end_time - t <= t_eps;

    while !reached_end(t) {
        if options.aborted() {
            return ar.stop_run(true, info(t, Some(ar.current_dt)));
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
        let mut dt = js_min(js_min(ar.current_dt, max_dt_now), end_time - t);
        if dt <= 0.0 {
            dt = ar.limits.dt_min;
        }

        let accepted = match ar.step_loop(&options, t, &mut dt)? {
            StepLoopExit::Aborted => return ar.stop_run(true, info(t, Some(dt))),
            StepLoopExit::UserTerminated => return ar.stop_run(false, info(t, Some(dt))),
            // A stop requested by a stepRejected rule ends the run at the last
            // ACCEPTED state.
            StepLoopExit::FailedAtMinDt if ar.run.user_terminated() => {
                return ar.stop_run(false, info(t, Some(dt)));
            }
            StepLoopExit::FailedAtMinDt => break,
            StepLoopExit::Accepted(_) if ar.run.user_terminated() => {
                return ar.stop_run(false, info(t, Some(dt)));
            }
            StepLoopExit::Accepted(accepted) => accepted,
        };

        t += dt;
        ar.stats.accepted += 1;
        ar.commit_accepted_step(config, t, dt, &accepted)?;
        if ar.run.user_terminated() {
            return ar.stop_run(
                false,
                info_iter(t, dt, Some(accepted.iterations), Some(accepted.residual)),
            );
        }
        if ((ar.stats.accepted as usize).is_multiple_of(progress_interval) || reached_end(t))
            && let Some(cb) = options.on_progress.as_mut()
        {
            cb(&TransientProgress {
                step: ar.stats.accepted as usize,
                total_steps: None,
                time: t,
                end_time,
                dt: Some(dt),
                partial: ar.run.partial(
                    ar.stats.accepted as usize,
                    RunStatus::running(ar.all_converged),
                ),
            });
        }
    }

    if ar.run.logic.is_some() {
        if reached_end(t) && ar.all_converged {
            ar.run
                .fire(HookEvent::Converged, None, info(t, Some(ar.current_dt)))?;
        }
        ar.run
            .fire(HookEvent::SolveEnd, None, info(t, Some(ar.current_dt)))?;
    }
    let mut r = recorder::build_full(&ar.run.acc, &ar.run.history, ar.all_converged);
    ar.stats.apply(&mut r);
    Ok(ar.run.with_runtime_fields(r))
}

impl AdaptiveRun {
    /// End the run early at the last accepted state: fire `solveEnd` with
    /// `solve_end` and return the partial trajectory.
    fn stop_run(
        &mut self,
        aborted: bool,
        solve_end: LogicEventInfo,
    ) -> SolverResult<TransientResult> {
        self.run.fire(HookEvent::SolveEnd, None, solve_end)?;
        let mut p = self.run.partial(
            self.stats.accepted as usize,
            RunStatus {
                all_converged: self.all_converged,
                aborted,
            },
        );
        self.stats.apply(&mut p);
        Ok(self.run.with_runtime_fields(p))
    }

    /// One backward-Euler candidate from `from`, boundary conditions at its
    /// target time; None when the Newton did not certify.
    fn candidate(
        &mut self,
        from: &StepState,
        step_dt: f64,
        target: f64,
    ) -> SolverResult<Option<(StepState, SolveStepResult)>> {
        let mut s = from.clone();
        apply_boundary_conditions(&self.run.ctx, &mut s, target)?;
        let res = self
            .run
            .solve(&mut s, step_dt, target, from, self.cancel.as_ref())?;
        if res.hit_outer_cap {
            self.stats.outer_cap_steps += 1;
        }
        Ok(res.converged().then_some((s, res)))
    }

    /// Roll back the speculative `stepStart` register writes and fire
    /// `stepRejected` for a candidate of size `dt` starting at `t`.
    fn reject_candidate(
        &mut self,
        logic_snapshot: Option<&IndexMap<String, f64>>,
        t: f64,
        dt: f64,
    ) -> SolverResult<()> {
        if self.run.logic.is_none() {
            return Ok(());
        }
        if let (Some(snap), Some(l)) = (logic_snapshot, self.run.logic.as_mut()) {
            l.restore(snap);
        }
        self.run
            .fire(HookEvent::StepRejected, None, info(t + dt, Some(dt)))
    }

    /// A candidate failed to certify: return the stateful components to the
    /// accepted state's, reject the candidate and halve dt, or give up when
    /// dt is already at its minimum.
    fn halve_or_give_up(
        &mut self,
        components_at_start: &StatefulComponentSnapshot,
        logic_snapshot: Option<&IndexMap<String, f64>>,
        t: f64,
        dt: &mut f64,
    ) -> SolverResult<Halved> {
        restore_stateful_components(&mut self.run.ctx, components_at_start);
        self.reject_candidate(logic_snapshot, t, *dt)?;
        if *dt <= self.limits.dt_min {
            self.all_converged = false;
            return Ok(Halved::GiveUp);
        }
        *dt = js_max(self.limits.dt_min, *dt / 2.0);
        Ok(Halved::Retry)
    }

    /// The candidate loop of one step starting at `t`: solve dt once and as
    /// two half steps, accept on the error estimate, otherwise shrink dt
    /// (`dt` is updated in place) and retry.
    fn step_loop(
        &mut self,
        options: &TransientOptions<'_>,
        t: f64,
        dt: &mut f64,
    ) -> SolverResult<StepLoopExit> {
        loop {
            if self.run.user_terminated() {
                return Ok(StepLoopExit::UserTerminated);
            }
            if options.aborted() {
                return Ok(StepLoopExit::Aborted);
            }
            // stepStart register writes are SPECULATIVE: rolled back before
            // stepRejected fires.
            let logic_snapshot = self.run.logic.as_ref().map(LogicRuntime::snapshot);
            self.run
                .fire(HookEvent::StepStart, None, info(t + *dt, Some(*dt)))?;
            if self.run.user_terminated() {
                return Ok(StepLoopExit::UserTerminated);
            }
            if self.run.logic.is_some() {
                self.run.execute_registers()?;
            }
            // Stateful components advance along EACH candidate trajectory;
            // every exit that does not accept returns them to the accepted
            // state's components.
            let components_at_start = snapshot_stateful_components(&self.run.ctx);

            let base = self.run.state.clone();
            // One full BE step of size dt.
            let Some((s1, _)) = self.candidate(&base, *dt, t + *dt)? else {
                match self.halve_or_give_up(&components_at_start, logic_snapshot.as_ref(), t, dt)? {
                    Halved::Retry => continue,
                    Halved::GiveUp => return Ok(StepLoopExit::FailedAtMinDt),
                }
            };
            advance_stateful_components(&mut self.run.ctx, &s1, *dt, t + *dt);
            let components1 = stateful_component_state(&self.run.ctx);
            restore_stateful_components(&mut self.run.ctx, &components_at_start);

            // Two BE steps of dt/2.
            let Some((s_mid, _)) = self.candidate(&base, *dt / 2.0, t + *dt / 2.0)? else {
                match self.halve_or_give_up(&components_at_start, logic_snapshot.as_ref(), t, dt)? {
                    Halved::Retry => continue,
                    Halved::GiveUp => return Ok(StepLoopExit::FailedAtMinDt),
                }
            };
            advance_stateful_components(&mut self.run.ctx, &s_mid, *dt / 2.0, t + *dt / 2.0);
            let Some((s2, res2)) = self.candidate(&s_mid, *dt / 2.0, t + *dt)? else {
                match self.halve_or_give_up(&components_at_start, logic_snapshot.as_ref(), t, dt)? {
                    Halved::Retry => continue,
                    Halved::GiveUp => return Ok(StepLoopExit::FailedAtMinDt),
                }
            };
            // The shaft sample of the accepted state, taken at the speeds the
            // second half step was solved at, before they advance from it.
            let shafts = shaft_samples(&self.run.ctx, &s2, t + *dt)?;
            advance_stateful_components(&mut self.run.ctx, &s2, *dt / 2.0, t + *dt);
            let components2 = stateful_component_state(&self.run.ctx);

            let err = self
                .limits
                .error_norm(&self.run.ctx, &s1, &s2, &components1, &components2);
            let limits = &self.limits;
            if err <= 1.0 {
                self.current_dt = js_min(
                    limits.dt_max,
                    js_max(limits.dt_min, *dt * limits.growth_of(err)),
                );
            } else {
                self.stats.rejected += 1;
                if *dt <= limits.dt_min {
                    // Accepted at the error-control floor: nonlinear
                    // convergence holds; stats expose the accuracy limit.
                    self.stats.dt_at_min += 1;
                    self.current_dt = limits.dt_min;
                } else {
                    restore_stateful_components(&mut self.run.ctx, &components_at_start);
                    self.reject_candidate(logic_snapshot.as_ref(), t, *dt)?;
                    let mut dt_new = *dt * self.limits.growth_of(err);
                    if dt_new < self.limits.dt_min {
                        dt_new = self.limits.dt_min;
                    }
                    *dt = dt_new;
                    continue;
                }
            }
            self.run.state = s2;
            return Ok(StepLoopExit::Accepted(Box::new(AcceptedStep {
                mid: s_mid,
                shafts,
                iterations: res2.iterations,
                residual: res2.residual,
            })));
        }
    }

    /// Commit an accepted step ending at `t` (`dt` long): the accepted-step
    /// states of the stateful correlations, the trajectory record and the
    /// controllers, then the `stepAccepted` hook.
    fn commit_accepted_step(
        &mut self,
        config: &ResolvedNetworkConfig,
        t: f64,
        dt: f64,
        accepted: &AcceptedStep,
    ) -> SolverResult<()> {
        let run = &mut self.run;
        // darrHartwig + ttWf: the step was ACCEPTED (state = s2) — commit the
        // accepted-step correlation states exactly once per accepted step, with
        // the accepted dt.  Rejected trial steps (the candidate loop) never
        // reach this call, so their proposals never touch the committed state.
        // The fluid-front commit receives the accepted HALF-step state as well:
        // its two-substep update follows the accepted trajectory
        // (update_fluid_front_states has the rationale).
        check_exchanger_outlets(&run.ctx, &run.state)?;
        crate::solver::mixture::check_mixture_outflows(&run.ctx, &run.state)?;
        let s = update_conductor_latches(&mut run.ctx, &run.state, Some(dt))?;
        run.history.record_tt_wf(s);
        let f = update_fluid_front_states(&mut run.ctx, &run.state, Some(dt), Some(&accepted.mid));
        run.history.record_fluid_front(f);
        if dt < self.stats.min_dt {
            self.stats.min_dt = dt;
        }
        if dt > self.stats.max_dt {
            self.stats.max_dt = dt;
        }
        // The accepted state is the second half-step solution: its momentum
        // rows were solved from the mid state with dt/2.
        recorder::record_transient_step(
            &run.ctx,
            config,
            &mut run.acc,
            t,
            &run.state,
            Some((&accepted.mid, dt / 2.0)),
        )?;
        recorder::record_shaft_samples(&run.ctx, &mut run.acc, &accepted.shafts);
        run.history.record_capillary(&run.ctx, t);
        if let Some(c) = run.controllers.as_mut() {
            c.execute_pid(&mut run.ctx, &run.state, dt)?;
        }
        run.fire(
            HookEvent::StepAccepted,
            None,
            info_iter(t, dt, Some(accepted.iterations), Some(accepted.residual)),
        )
    }
}
