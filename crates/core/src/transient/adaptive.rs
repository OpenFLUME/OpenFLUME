//! Adaptive time stepping by step-doubling error control.

use super::{
    Run, TransientOptions, TransientProgress, advance_stateful_components,
    apply_boundary_conditions, collect_schedule_breakpoints, info, info_iter, recorder,
    restore_stateful_components, snapshot_stateful_components, stateful_component_state,
};
use crate::js_compat::{js_max, js_min, js_pow};
use crate::logic_runtime::LogicRuntime;
use crate::schema::{HookEvent, ResolvedNetworkConfig, TransientResult, TransientStats};
use crate::solver::step::SolveStepResult;
use crate::solver::types::{SolverError, SolverResult, StepState};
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

/// `settings.timeStepping: 'adaptive'` (`transient/adaptiveStepping.ts`):
/// step-doubling local error estimation over the dynamic states.  A rejected
/// step is retried with a smaller dt; dt is adapted within [dtMin, dtMax] and
/// truncated so every accepted step lands exactly on schedule breakpoints and
/// `endTime`.
#[allow(clippy::too_many_lines)]
pub(super) fn run_adaptive(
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
