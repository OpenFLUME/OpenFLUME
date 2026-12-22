//! Fixed (uniform `settings.dt`) time stepping.

use super::{
    Run, RunStatus, STEP_RESERVE_CAP, TransientOptions, TransientProgress,
    advance_stateful_components, apply_boundary_conditions, fixed_step_count, info, info_iter,
    recorder,
};
use indexmap::IndexMap;

use crate::logic_runtime::{LogicEventInfo, LogicRuntime};
use crate::schema::{HookEvent, ResolvedNetworkConfig, TransientResult};
use crate::solver::heat_exchanger::check_exchanger_outlets;
use crate::solver::step::{CancelToken, SolveStepResult};
use crate::solver::types::{SolverError, SolverResult};
use crate::solver::{update_conductor_latches, update_fluid_front_states};

/// Per-step solver statistics of a fixed run, one entry per step.
#[derive(Default)]
struct StepStatistics {
    residuals: Vec<f64>,
    residuals_scaled: Vec<f64>,
    newton_iterations: Vec<u32>,
    outer_iterations: Vec<u32>,
    converged: Vec<bool>,
    /// Steps whose outer loop ran into its iteration cap.
    outer_cap_steps: u32,
}

impl StepStatistics {
    fn with_capacity(n: usize) -> Self {
        StepStatistics {
            residuals: Vec::with_capacity(n),
            residuals_scaled: Vec::with_capacity(n),
            newton_iterations: Vec::with_capacity(n),
            outer_iterations: Vec::with_capacity(n),
            converged: Vec::with_capacity(n),
            outer_cap_steps: 0,
        }
    }

    fn record(&mut self, res: &SolveStepResult) {
        self.residuals.push(res.residual);
        self.residuals_scaled
            .push(res.residual_scaled.unwrap_or(res.residual));
        self.newton_iterations.push(res.newton_iterations as u32);
        self.outer_iterations.push(res.outer_iterations as u32);
        self.converged.push(res.converged());
        if res.hit_outer_cap {
            self.outer_cap_steps += 1;
        }
    }

    /// Move the statistics into the result.
    fn apply(&mut self, r: &mut TransientResult) {
        r.step_residuals = Some(std::mem::take(&mut self.residuals));
        r.step_residuals_scaled = Some(std::mem::take(&mut self.residuals_scaled));
        r.step_newton_iterations = Some(std::mem::take(&mut self.newton_iterations));
        r.step_outer_iterations = Some(std::mem::take(&mut self.outer_iterations));
        r.step_converged = Some(std::mem::take(&mut self.converged));
        r.outer_cap_steps = Some(self.outer_cap_steps);
    }
}

/// The fixed run: the shared [`Run`] plus the stepper's own state.
struct FixedRun {
    run: Run,
    stats: StepStatistics,
    /// False as soon as one step failed to converge (every step is still
    /// appended to the trajectory).
    all_converged: bool,
    dt: f64,
    cancel: Option<CancelToken>,
}

/// `settings.timeStepping: 'fixed'`: uniform dt; every step is appended to the
/// trajectory, even a non-converged one.
pub(super) fn run_fixed(
    config: &ResolvedNetworkConfig,
    end_time: f64,
    mut options: TransientOptions<'_>,
) -> SolverResult<TransientResult> {
    let dt = match config.settings.dt {
        Some(dt) if dt > 0.0 => dt,
        _ => {
            return Err(SolverError::NonPositiveDt);
        }
    };
    let steps = fixed_step_count(end_time, dt)?;
    let run = Run::prepare(config)?;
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
            partial: run.partial(0, RunStatus::running(true)),
        });
    }
    let mut fr = FixedRun {
        run,
        stats: StepStatistics::with_capacity(steps.min(STEP_RESERVE_CAP)),
        all_converged: true,
        dt,
        cancel: options.cancel.clone(),
    };
    if fr.run.fire_logic_init()? {
        let p = fr.run.partial(0, RunStatus::running(true));
        return Ok(fr.run.with_runtime_fields(p));
    }

    for step in 1..=steps {
        if options.aborted() {
            return fr.stop_run(
                step - 1,
                true,
                false,
                info((step - 1) as f64 * dt, Some(dt)),
            );
        }
        let t = step as f64 * dt;
        // Logic stepStart before the candidate solve (state = last accepted
        // step); its register writes commit only if the step converges.
        let logic_snapshot = fr.run.logic.as_ref().map(LogicRuntime::snapshot);
        fr.run.fire(HookEvent::StepStart, None, info(t, Some(dt)))?;
        if fr.run.user_terminated() {
            return fr.stop_run(step - 1, false, false, info(t - dt, Some(dt)));
        }
        if fr.run.logic.is_some() {
            fr.run.execute_registers()?;
        }
        let res = fr.advance(config, t, logic_snapshot.as_ref())?;
        if fr.run.user_terminated() {
            return fr.stop_run(
                step,
                false,
                true,
                info_iter(t, dt, Some(res.iterations), Some(res.residual)),
            );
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
                partial: fr.run.partial(step, RunStatus::running(fr.all_converged)),
            });
        }
    }

    if fr.run.logic.is_some() {
        if fr.all_converged {
            fr.run
                .fire(HookEvent::Converged, None, info(end_time, Some(dt)))?;
        }
        fr.run
            .fire(HookEvent::SolveEnd, None, info(end_time, Some(dt)))?;
    }
    let mut r = recorder::build_full(&fr.run.acc, &fr.run.history, fr.all_converged);
    fr.stats.apply(&mut r);
    Ok(fr.run.with_runtime_fields(r))
}

impl FixedRun {
    /// End the run early after `completed` steps: fire `solveEnd` and return
    /// the partial trajectory, with the per-step statistics when the last
    /// step was recorded.
    fn stop_run(
        &mut self,
        completed: usize,
        aborted: bool,
        with_stats: bool,
        solve_end: LogicEventInfo,
    ) -> SolverResult<TransientResult> {
        self.run.fire(HookEvent::SolveEnd, None, solve_end)?;
        let mut p = self.run.partial(
            completed,
            RunStatus {
                all_converged: self.all_converged,
                aborted,
            },
        );
        if with_stats {
            self.stats.apply(&mut p);
        }
        Ok(self.run.with_runtime_fields(p))
    }

    /// Solve the step ending at `t` and commit it to the run: the state, the
    /// statistics, the trajectory record and the lifecycle hook (accepted if
    /// the step converged, rejected otherwise).
    fn advance(
        &mut self,
        config: &ResolvedNetworkConfig,
        t: f64,
        logic_snapshot: Option<&IndexMap<String, f64>>,
    ) -> SolverResult<SolveStepResult> {
        let dt = self.dt;
        let run = &mut self.run;
        let prev = run.state.clone();
        let mut state = std::mem::take(&mut run.state);
        apply_boundary_conditions(&run.ctx, &mut state, t)?;
        let res = run.solve(&mut state, dt, t, &prev, self.cancel.as_ref());
        run.state = state;
        let res = res?;

        if !res.converged() {
            self.all_converged = false;
        }
        // Stateful extensions advance only from a genuinely converged step.
        if res.converged() {
            check_exchanger_outlets(&run.ctx, &run.state)?;
            crate::solver::mixture::check_mixture_outflows(&run.ctx, &run.state)?;
            let s = update_conductor_latches(&mut run.ctx, &run.state, Some(dt))?;
            run.history.record_tt_wf(s);
            let f = update_fluid_front_states(&mut run.ctx, &run.state, Some(dt), None);
            run.history.record_fluid_front(f);
        } else {
            run.history.hold_committed_states();
        }
        self.stats.record(&res);

        recorder::record_transient_step(
            &run.ctx,
            config,
            &mut run.acc,
            t,
            &run.state,
            Some((&prev, dt)),
        )?;
        // The shaft sample belongs to the state just solved: its speed is the
        // one the step was solved at and its torques come from that state.
        // The speed advance below takes effect on the next step.
        recorder::record_shaft_step(&run.ctx, &mut run.acc, t, &run.state)?;

        if res.converged() {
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
            if let (Some(snap), Some(l)) = (logic_snapshot, run.logic.as_mut()) {
                l.restore(snap);
            }
            run.fire(
                HookEvent::StepRejected,
                Some(&prev),
                info_iter(t, dt, Some(res.iterations), Some(res.residual)),
            )?;
        }
        run.history.record_capillary(&run.ctx, t);
        Ok(res)
    }
}
