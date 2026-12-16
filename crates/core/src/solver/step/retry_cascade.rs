//! The retry cascade around one solve attempt.

use crate::diagnostics::get_solver_diagnostics;
use crate::fluids::FluidModelExt;
use crate::fluids::FluidPhase;
use crate::js_compat::js_number_to_string;
use crate::schema::Globalization;

use super::options::{AttemptOverrides, SolveStepOptions, SolveStepResult};
use super::outer_loop::attempt_inner;
use super::thresholds::{DOME_EXIT_MARGIN, DOME_EXIT_MAX_P_RATIO, MAX_OUTER_DEFAULT};
use crate::solver::types::{SolverContext, SolverResult, StepState};

/// Retry cascade for hard transient real-fluid steps (`solveStateStep`).
///
/// The extended-system Newton can stall on dome-edge steps under one
/// globalization yet converge cleanly under another.  Each tier is a complete
/// Newton solve from the same entry state; the first tier to meet the
/// convergence bar wins.  If NO tier converges, the best-residual attempt is
/// returned with `converged = false`.  Only transient real-fluid steps
/// cascade; steady and legacy paths keep their single-attempt behaviour.
pub fn solve_state_step(
    ctx: &mut SolverContext,
    state: &mut StepState,
    options: &mut SolveStepOptions<'_>,
) -> SolverResult<SolveStepResult> {
    // User scripts (Rhai components) observe this solve's cancel token while
    // they run inside it; see `usercode::sandbox` "Fluid calls and
    // cancellation".
    let _cancel_scope = crate::usercode::sandbox::enter_cancel_scope(options.cancel);
    let cascade_eligible =
        ctx.is_real_fluid && options.dt.is_some() && options.steady_solver.is_none();
    if !cascade_eligible {
        return attempt(ctx, state, options, &AttemptOverrides::default());
    }

    let tiers: [(Option<Globalization>, f64); 3] = [
        // Tier 0: exactly as configured.
        (options.globalization, options.relaxation),
        // Tier 1: undamped line search.
        (Some(Globalization::LineSearch), 1.0),
        // Tier 2: trust region at the configured relaxation.
        (Some(Globalization::TrustRegion), options.relaxation),
    ];
    let mut seen: Vec<String> = Vec::new();
    let mut unique: Vec<(Option<Globalization>, f64)> = Vec::new();
    for t in tiers {
        let key = format!(
            "{}@{}",
            match t.0 {
                None => "default",
                Some(Globalization::LineSearch) => "lineSearch",
                Some(Globalization::TrustRegion) => "trustRegion",
            },
            js_number_to_string(t.1)
        );
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        unique.push(t);
    }

    let entry = state.clone();
    let mut best: Option<SolveStepResult> = None;
    let mut best_state: Option<StepState> = None;
    let mut cascade_newton = 0usize;
    let mut cascade_outer = 0usize;
    let configured_max_outer = options.max_outer.unwrap_or(MAX_OUTER_DEFAULT);
    let mut cascade_hit_cap = false;
    let mut tally = |res: &SolveStepResult, budget: usize| {
        cascade_newton += res.newton_iterations;
        cascade_outer += res.outer_iterations;
        if res.hit_outer_cap && budget >= configured_max_outer {
            cascade_hit_cap = true;
        }
    };
    // Adaptive tier ordering: hard dome-edge steps cluster within a run, and
    // the step-control that converged the previous hard step is likely to
    // converge the next one.  Try it first; on success, keep it first.  On
    // failure, the full tier set is still attempted (order is the only thing
    // that changes — the candidate solvers are identical).
    let last_good = ctx.last_good_cascade_tier.unwrap_or(0);
    let mut order: Vec<usize> = (0..unique.len()).collect();
    match order.iter().position(|&i| i == last_good) {
        Some(p) => {
            order.remove(p);
        }
        // `splice(indexOf(x) = -1, 1)` removes the LAST element.
        None => {
            order.pop();
        }
    }
    order.insert(0, last_good);
    for tier_idx in order {
        state.copy_from(&entry);
        // Retry tiers run with a capped budget: a step that converges under a
        // different step-control does so quickly (observed ~20–40 inner
        // iterations, < 5 outer iterations), while a hopeless step burns the
        // full configured budget per tier (the emergent-venturi no-root case
        // costs ~10–30 s per uncapped tier).
        let mut ov = AttemptOverrides::default();
        let budget_outer = if tier_idx == 0 {
            options.max_outer.unwrap_or(MAX_OUTER_DEFAULT)
        } else {
            ov.max_iterations = Some(options.max_iterations.min(35));
            ov.max_outer = Some(configured_max_outer.min(6));
            configured_max_outer.min(6)
        };
        if let Some(&(g, r)) = unique.get(tier_idx) {
            ov.globalization = Some(g);
            ov.relaxation = Some(r);
        }
        let res = attempt(ctx, state, options, &ov)?;
        tally(&res, budget_outer);
        if res.converged {
            ctx.last_good_cascade_tier = Some(tier_idx);
            return Ok(SolveStepResult {
                newton_iterations: cascade_newton,
                outer_iterations: cascade_outer,
                hit_outer_cap: cascade_hit_cap,
                ..res
            });
        }
        if options.should_abort() {
            return Ok(SolveStepResult {
                newton_iterations: cascade_newton,
                outer_iterations: cascade_outer,
                hit_outer_cap: cascade_hit_cap,
                aborted: true,
                ..res
            });
        }
        if best.as_ref().is_none_or(|b| res.residual < b.residual) {
            best = Some(res);
            best_state = Some(state.clone());
        }
    }
    // Dome-exit restart.  The tiers above differ only in step control and all
    // start from the same predictor, so they share its basin of attraction.
    // At a dome edge that basin can hold a spurious local minimum of the
    // residual norm: ρ(P, h) has a kink at the saturation line (∂ρ/∂h|_P jumps
    // by orders of magnitude), and a node whose step solution lies just
    // OUTSIDE the dome (a quench front sweeping a low-quality node back to
    // liquid) is held inside it by the steep mixture branch — Newton, line
    // search, trust region and Levenberg–Marquardt all stall there with the
    // gradient of ‖R‖ at zero and R ≠ 0, while a start on the other side of
    // the edge converges quadratically.  One more attempt therefore starts
    // every node the best attempt left inside the dome just outside its
    // nearer saturation edge.
    let flip = dome_exit_warm_start(ctx, best_state.as_ref().unwrap())?;
    if !flip.is_empty() {
        state.copy_from(&entry);
        let ov = AttemptOverrides {
            globalization: Some(unique[0].0),
            relaxation: Some(unique[0].1),
            max_iterations: Some(options.max_iterations.min(35)),
            max_outer: Some(configured_max_outer.min(6)),
            energy_warm_start: Some(flip),
        };
        let res = attempt(ctx, state, options, &ov)?;
        tally(&res, configured_max_outer.min(6));
        if res.converged {
            return Ok(SolveStepResult {
                newton_iterations: cascade_newton,
                outer_iterations: cascade_outer,
                hit_outer_cap: cascade_hit_cap,
                ..res
            });
        }
        if res.residual < best.as_ref().unwrap().residual {
            best = Some(res);
            best_state = Some(state.clone());
        }
    }
    state.copy_from(best_state.as_ref().unwrap());
    Ok(SolveStepResult {
        newton_iterations: cascade_newton,
        outer_iterations: cascade_outer,
        hit_outer_cap: cascade_hit_cap,
        ..best.unwrap()
    })
}

/// Enthalpy warm start for the dome-exit restart: every real-fluid internal
/// node that `state` holds inside the two-phase dome (well below the critical
/// pressure) is placed just outside its nearer saturation edge — liquid side
/// for quality < 0.5, vapour side otherwise.
pub(super) fn dome_exit_warm_start(
    ctx: &SolverContext,
    state: &StepState,
) -> SolverResult<Vec<(usize, f64)>> {
    let mut out = Vec::new();
    for &node in &ctx.internal_nodes {
        if state.phase(node) != Some(FluidPhase::TwoPhase) {
            continue;
        }
        let f = &ctx.node_fluid[node];
        if !f.capabilities().saturation {
            continue;
        }
        let p = state.node_p[node];
        if !(p > 0.0) || p >= DOME_EXIT_MAX_P_RATIO * f.critical_pressure() {
            continue;
        }
        let sat = f.saturation(p)?;
        let x = match state.quality(node) {
            Some(q) => q,
            None => (state.h(node).unwrap_or(f64::NAN) - sat.hf) / (sat.hg - sat.hf),
        };
        let margin = DOME_EXIT_MARGIN * (sat.hg - sat.hf);
        out.push((
            node,
            if x < 0.5 {
                sat.hf - margin
            } else {
                sat.hg + margin
            },
        ));
    }
    Ok(out)
}

// ──────────────────────────────────────────────────────────────────────────
// One complete solve attempt
// ──────────────────────────────────────────────────────────────────────────

/// Property-evaluation failure guard around one attempt: a step during which
/// the last-resort property tier fired at all is not certifiable.
pub(super) fn attempt(
    ctx: &mut SolverContext,
    state: &mut StepState,
    options: &mut SolveStepOptions<'_>,
    ov: &AttemptOverrides,
) -> SolverResult<SolveStepResult> {
    // Property-evaluation failure guard.  safe_state_ph's final fallback tier
    // returns a physically wrong but finite state purely to keep the solver
    // alive (diagnostics `last_resort`).  Any residual, Jacobian or node
    // update built on such a value is fiction, and the iteration cannot tell
    // which of its evaluations were affected, so a step during which the tier
    // fired at all is not certifiable.  The counter is thread-local and the
    // solver is single-threaded, so the delta across this attempt is exactly
    // this attempt's count.
    let at_entry = get_solver_diagnostics().state_ph_fallback_count.last_resort;
    let mut result = attempt_inner(ctx, state, options, ov)?;
    let fallbacks = get_solver_diagnostics().state_ph_fallback_count.last_resort - at_entry;
    if fallbacks > 0 {
        result.converged = false;
        result.property_fallbacks = fallbacks;
    }
    Ok(result)
}
