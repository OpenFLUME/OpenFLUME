//! Fixed (uniform `settings.dt`) time stepping.

use super::{
    Run, STEP_RESERVE_CAP, TransientOptions, TransientProgress, advance_stateful_components,
    apply_boundary_conditions, fixed_step_count, info, info_iter, recorder,
};
use crate::logic_runtime::LogicRuntime;
use crate::schema::{HookEvent, ResolvedNetworkConfig, TransientResult};
use crate::solver::types::{SolverError, SolverResult};
use crate::solver::{update_conductor_latches, update_fluid_front_states};

/// `settings.timeStepping: 'fixed'` (`transient/fixedStepping.ts`): uniform
/// dt; every step is appended to the trajectory, even a non-converged one.
pub(super) fn run_fixed(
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
