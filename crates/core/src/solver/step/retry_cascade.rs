//! The retry cascade around one solve attempt.

use crate::diagnostics::get_solver_diagnostics;
use crate::fluids::FluidModelExt;
use crate::fluids::FluidPhase;
use crate::js_compat::js_number_to_string;
use crate::schema::Globalization;

use super::options::{AttemptOverrides, Override, SolveStepOptions, SolveStepResult, StepOutcome};
use super::outer_loop::attempt_inner;
use super::thresholds::{DOME_EXIT_MARGIN, DOME_EXIT_MAX_P_RATIO, MAX_OUTER_DEFAULT};
use crate::solver::types::{SolverContext, SolverResult, StepState};

/// Newton iterations allowed per inner solve in every retry tier after the
/// first.  Retry tiers run with a capped budget: a step that converges under a
/// different step-control does so quickly (observed ~20–40 inner iterations,
/// < 5 outer iterations), while a hopeless step burns the full configured
/// budget per tier (the emergent-venturi no-root case costs ~10–30 s per
/// uncapped tier).
const RETRY_TIER_MAX_ITERATIONS: usize = 35;
/// Outer iterations allowed per attempt in every retry tier after the first
/// (see [`RETRY_TIER_MAX_ITERATIONS`]) and in the dome-exit restart.
const RETRY_TIER_MAX_OUTER: usize = 6;

/// Invariant message: at least one tier ran (`tier_attempt_order` is never
/// empty) and a non-converged attempt always becomes the first `best`.
const BEST_IS_SET: &str = "the tier loop runs at least once and keeps its first result";

/// One tier of the cascade: how the Newton step is globalized and relaxed.
#[derive(Clone, Copy)]
struct Tier {
    /// `None` keeps the configured default.
    globalization: Option<Globalization>,
    relaxation: f64,
}

/// The distinct tiers of the cascade, in nominal order.
fn cascade_tiers(options: &SolveStepOptions<'_>) -> Vec<Tier> {
    let tiers = [
        // Tier 0: exactly as configured.
        Tier {
            globalization: options.globalization,
            relaxation: options.relaxation,
        },
        // Tier 1: undamped line search.
        Tier {
            globalization: Some(Globalization::LineSearch),
            relaxation: 1.0,
        },
        // Tier 2: trust region at the configured relaxation.
        Tier {
            globalization: Some(Globalization::TrustRegion),
            relaxation: options.relaxation,
        },
    ];
    let mut seen: Vec<String> = Vec::new();
    let mut unique: Vec<Tier> = Vec::new();
    for t in tiers {
        let key = format!(
            "{}@{}",
            match t.globalization {
                None => "default",
                Some(Globalization::LineSearch) => "lineSearch",
                Some(Globalization::TrustRegion) => "trustRegion",
            },
            js_number_to_string(t.relaxation)
        );
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        unique.push(t);
    }
    unique
}

/// The order in which the tiers are tried.  Adaptive tier ordering: hard
/// dome-edge steps cluster within a run, and the step-control that converged
/// the previous hard step is likely to converge the next one.  Try it first;
/// on success, keep it first.  On failure, the full tier set is still
/// attempted (order is the only thing that changes — the candidate solvers are
/// identical).
fn tier_attempt_order(last_good: usize, n_tiers: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n_tiers).collect();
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
    order
}

/// Iteration counts summed over the attempts of the cascade, reported on
/// whichever result it returns.
struct CascadeTally {
    newton_iterations: usize,
    outer_iterations: usize,
    hit_outer_cap: bool,
    configured_max_outer: usize,
}

impl CascadeTally {
    /// An empty tally for a solve with these options.
    fn new(options: &SolveStepOptions<'_>) -> Self {
        CascadeTally {
            newton_iterations: 0,
            outer_iterations: 0,
            hit_outer_cap: false,
            configured_max_outer: options.max_outer.unwrap_or(MAX_OUTER_DEFAULT),
        }
    }

    /// Add one attempt that ran with an outer budget of `budget_outer`.  Only
    /// an attempt that exhausted the CONFIGURED budget counts as hitting the
    /// outer cap; a capped retry tier running out is expected.
    fn add(&mut self, res: &SolveStepResult, budget_outer: usize) {
        self.newton_iterations += res.newton_iterations;
        self.outer_iterations += res.outer_iterations;
        if res.hit_outer_cap && budget_outer >= self.configured_max_outer {
            self.hit_outer_cap = true;
        }
    }

    /// `res` with the cascade-wide counts substituted for its own.
    fn report(&self, res: SolveStepResult) -> SolveStepResult {
        SolveStepResult {
            newton_iterations: self.newton_iterations,
            outer_iterations: self.outer_iterations,
            hit_outer_cap: self.hit_outer_cap,
            ..res
        }
    }
}

/// The best-residual attempt of the cascade so far, with the state it left.
struct BestAttempt {
    result: SolveStepResult,
    state: StepState,
}

impl BestAttempt {
    /// The residual attempts are ranked by: the certifying scaled norm, the
    /// measure each attempt already chose its own best outer iterate by.
    /// The raw norm sums kg/s, Pa and W, so in it a mass row 0.1 kg/s out of
    /// balance weighs as much as an energy row 0.1 W out of balance.
    fn rank(res: &SolveStepResult) -> f64 {
        res.residual_scaled.unwrap_or(res.residual)
    }

    /// Keep `res` (and the state it left) if it beats the best so far.
    fn offer(best: &mut Option<BestAttempt>, res: SolveStepResult, state: &StepState) {
        if best
            .as_ref()
            .is_none_or(|b| Self::rank(&res) < Self::rank(&b.result))
        {
            *best = Some(BestAttempt {
                result: res,
                state: state.clone(),
            });
        }
    }
}

/// Overrides of tier `tier_idx` and its outer-iteration budget.
fn tier_overrides(
    options: &SolveStepOptions<'_>,
    tiers: &[Tier],
    tier_idx: usize,
    configured_max_outer: usize,
) -> (AttemptOverrides, usize) {
    let mut overrides = AttemptOverrides::default();
    let budget_outer = if tier_idx == 0 {
        configured_max_outer
    } else {
        overrides.max_iterations = Some(options.max_iterations.min(RETRY_TIER_MAX_ITERATIONS));
        overrides.max_outer = Some(configured_max_outer.min(RETRY_TIER_MAX_OUTER));
        configured_max_outer.min(RETRY_TIER_MAX_OUTER)
    };
    if let Some(t) = tiers.get(tier_idx) {
        overrides.globalization = Override::Set(t.globalization);
        overrides.relaxation = Some(t.relaxation);
    }
    (overrides, budget_outer)
}

/// Retry cascade for hard transient real-fluid steps (`solveStateStep`).
///
/// The extended-system Newton can stall on dome-edge steps under one
/// globalization yet converge cleanly under another.  Each tier is a complete
/// Newton solve from the same entry state; the first tier to meet the
/// convergence bar wins.  If NO tier converges, the attempt with the smallest
/// certifying scaled residual is returned with `converged = false`.  Only transient real-fluid steps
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

    let tiers = cascade_tiers(options);
    let entry = state.clone();
    let mut best: Option<BestAttempt> = None;
    let mut tally = CascadeTally::new(options);
    let last_good = ctx.last_good_cascade_tier.unwrap_or(0);
    for tier_idx in tier_attempt_order(last_good, tiers.len()) {
        state.copy_from(&entry);
        let (overrides, budget_outer) =
            tier_overrides(options, &tiers, tier_idx, tally.configured_max_outer);
        let res = attempt(ctx, state, options, &overrides)?;
        tally.add(&res, budget_outer);
        if res.converged() {
            ctx.last_good_cascade_tier = Some(tier_idx);
            return Ok(tally.report(res));
        }
        if options.should_abort() {
            return Ok(tally.report(SolveStepResult {
                outcome: StepOutcome::Aborted,
                ..res
            }));
        }
        BestAttempt::offer(&mut best, res, state);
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
    let flip = dome_exit_warm_start(ctx, &best.as_ref().expect(BEST_IS_SET).state)?;
    if !flip.is_empty() {
        state.copy_from(&entry);
        let overrides = AttemptOverrides {
            globalization: Override::Set(tiers[0].globalization),
            relaxation: Some(tiers[0].relaxation),
            max_iterations: Some(options.max_iterations.min(RETRY_TIER_MAX_ITERATIONS)),
            max_outer: Some(tally.configured_max_outer.min(RETRY_TIER_MAX_OUTER)),
            energy_warm_start: Some(flip),
        };
        let res = attempt(ctx, state, options, &overrides)?;
        tally.add(&res, tally.configured_max_outer.min(RETRY_TIER_MAX_OUTER));
        if res.converged() {
            return Ok(tally.report(res));
        }
        BestAttempt::offer(&mut best, res, state);
    }
    let best = best.expect(BEST_IS_SET);
    state.copy_from(&best.state);
    Ok(tally.report(best.result))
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
            None => (state.h_or_nan(node) - sat.hf) / (sat.hg - sat.hf),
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
    overrides: &AttemptOverrides,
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
    let mut result = attempt_inner(ctx, state, options, overrides)?;
    let fallbacks = get_solver_diagnostics().state_ph_fallback_count.last_resort - at_entry;
    if fallbacks > 0 {
        if result.outcome == StepOutcome::Converged {
            result.outcome = StepOutcome::NotConverged;
        }
        result.property_fallbacks = fallbacks;
    }
    Ok(result)
}
