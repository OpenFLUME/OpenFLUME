//! The step solver (`solver/step.ts`): converge ONE state (a steady state, or
//! one implicit transient step of size dt) with a nested iteration:
//!
//! ```text
//!   solve_state_step          — retry cascade for hard transient real-fluid
//!     └ attempt               — one complete solve attempt:
//!         outer Picard loop   — couples the Newton unknowns to everything
//!           │                   solved segregatedly (enthalpy/temperature
//!           │                   updates, species transport, correlation
//!           │                   h-map refresh, solid-wall Newton)
//!           └ inner Newton    — solves R(x) = 0 for x = [P, ṁ (, h)] using
//!                               the kernel's residual/Jacobians, globalized
//!                               by a trust-region dogleg or line search,
//!                               with optional pseudo-transient continuation
//!                               (PTC) for stiff steady real-fluid cases.
//! ```
//!
//! Which unknowns the inner Newton owns depends on the mode:
//!   - real-fluid transient ("extended system"): [P, ṁ, h] simultaneously;
//!   - steady kineticEnergy ("coupled h-system", any EOS class): [P, ṁ, h]
//!     with stagnation-enthalpy energy rows;
//!   - real-fluid steady (segregated): [P, ṁ] in Newton; h is updated by the
//!     outer loop from the nodal energy balance;
//!   - ideal gas / incompressible ("legacy"): [P, ṁ] in Newton; T is updated
//!     by the outer loop from the nodal energy balance.
//!
//! Convergence certification, stall/hopeless-step detection and their
//! calibration are documented inline and in docs/solver-convergence.md.

use std::sync::Arc;

use indexmap::IndexMap;

use super::conductor_h::{HMap, compute_conductor_h_map, effective_h};
use super::dof_map::{DofKind, DofMap, EnergyKind};
use super::energy_closure::{ENERGY_CLOSURE_REL_BOUND, EnergyClosure, steady_energy_closure};
use super::kernel::{KernelIo, NewtonKernel, use_coupled_h_mode};
use super::linalg::{dot, mat_vec, mat_vec_trans, norm2, solve_dense};
use super::outer_cycle::{
    OuterCycleDetector, OuterRecord, OuterSnapshot, OuterSnapshotBuilder, OuterValue,
    outer_cycle_short_circuit_enabled,
};
use super::props::{clamp_to_valid_ph_for, safe_internal_energy_ph, safe_state_ph};
use super::thermal::{ThermalOptions, solve_thermal_subsystem};
use super::types::{
    ConductorKind, MomentumClosure, SolverContext, SolverError, SolverResult, StepState,
};
use crate::chemistry::make_chemistry_rhs;
use crate::components::{BranchEnd, kinetic_end_area};
use crate::diagnostics::get_solver_diagnostics;
use crate::fluids::{
    FluidModel, FluidModelExt, FluidPhase, IdealGas, MassFractions, MixtureFluidModel,
};
use crate::js_compat::{js_max, js_min, js_number_to_string, js_pow};
use crate::perf::record_outer_cycle_short_circuit;
use crate::schema::{ClosureFluidState, Globalization, JacobianKind, SteadySolverKind};
use crate::stiff_ode::{Bdf1Options, integrate_bdf1};

/// Settle bar for the reacting-junction product-gas property lag: an outer
/// iterate may certify only when the largest relative change any junction's
/// lag update applied to its product fluid's (R, γ, μ, cp) this iteration is
/// below this.  The gas properties are weak functions of (Pc, O/F) — the
/// lag's loop gain is ≪ 1 — so this settles alongside (not after) the state
/// itself; the bar exists so a certified result is never reported against
/// properties that materially moved after its residual was measured.
const JUNCTION_PARAM_SETTLE_REL: f64 = 1e-6;

// ──────────────────────────────────────────────────────────────────────────
// Calibrated thresholds of the step solver.
//
// These used to sit as bare literals at their use sites, which hid the two
// things that actually matter about them: which ones are the SAME quantity
// (the certifying row floors are reused by the Newton row scaling; the
// two-phase, real and analytic settling bars are one family separated by
// cp-magnitude) and which ones are independent knobs.  The measured
// calibration rationale stays at the use site — only the numbers and their
// relationships live here.
// ──────────────────────────────────────────────────────────────────────────

/// Row floors of the CERTIFYING scaled residual: mass rows in kg/s, every
/// other row (momentum in Pa, energy in W) on the coarse power floor.
const CERTIFY_FLOOR_MASS: f64 = 0.1;
const CERTIFY_FLOOR_POWER: f64 = 1e4;
/// Certifying scaled-norm bar for a transient step, as a multiple of `tol`.
/// Converged steps sit at ~1e-5…1e-4, stalled ones at ~0.1…10, so the bar
/// sits inside a ~1000× separation.
const CERTIFY_SCALED_BAR_FACTOR: f64 = 1e3;
/// Outer state-settling bars, as multiples of `tol`: Δh \[J/kg\] with any
/// node in the dome, Δh in a real-fluid network, ΔT \[K\] in an analytic one.
const SETTLE_FACTOR_TWO_PHASE: f64 = 1e6;
const SETTLE_FACTOR_REAL: f64 = 1e7;
const SETTLE_FACTOR_ANALYTIC: f64 = 1e3;
/// Flow-scaled mass rows.  `tol` bounds a residual vector that mixes mass
/// rows \[kg/s\] with momentum \[Pa\] and energy rows, so as an absolute bar it
/// judges a mass imbalance against ~1 kg/s.  In a network whose flows are
/// tiny (microfluidics: 1e-14…1e-8 kg/s) every mass imbalance is already
/// below it: a storage-driven transient (gas cushion, compliance) then
/// "converges" at the warm start with zero Newton iterations and freezes.
/// Below MASS_ROW_REF_FLOW the mass rows are therefore weighted by
/// MASS_ROW_REF_FLOW / F (F = largest |ṁ| of the warm start, weight capped at
/// MASS_ROW_WEIGHT_MAX) in both the stopping test and the line-search merit,
/// so a mass imbalance is judged relative to the flows actually present.  At
/// or above MASS_ROW_REF_FLOW the weight is exactly 1 and every code path is
/// the legacy one, bit for bit.
const MASS_ROW_REF_FLOW: f64 = 1e-3;
const MASS_ROW_WEIGHT_MAX: f64 = 1e9;
/// Floating-point guard for the weighted bar: once the RAW norm meets `tol`,
/// at most this many further iterations are spent trying to meet the
/// weighted bar before the step is accepted on the raw (legacy) criterion —
/// e.g. a network at rest whose mass rows sit at round-off of large storage
/// terms.  A laminar network meets the weighted bar in one iteration.
const MASS_ROW_REFINE_ITERS: usize = 3;
/// cp-magnitude \[J·kg⁻¹·K⁻¹\] mapping a ΔT bar onto the Δh bar, which is
/// what lets one fluidTol judge both energy deltas of a mixed-EOS network.
const T_TO_H_SCALE: f64 = 1e4;
/// "Still far from the bar" gate shared by the inner-loop bail-outs, as a
/// multiple of `tol`: a near-converged grind is left to finish.
const INNER_BAIL_BAR_FACTOR: f64 = 100.0;
/// Inner-loop no-progress bail: this many consecutive iterations whose
/// relative improvement stayed below the bar.
const INNER_REL_IMPROVE_BAR: f64 = 1e-4;
const INNER_NO_PROGRESS_LIMIT: usize = 10;
/// Round-off floor exit (transient only; docs/solver-convergence.md §3.2):
/// after this many consecutive inner iterations without a relative
/// improvement of INNER_REL_IMPROVE_BAR, with the raw norm inside the
/// near-converged band [tol, tol·INNER_BAIL_BAR_FACTOR) and the CERTIFYING
/// scaled residual at the best iterate below tol itself (1000× under the
/// certification bar), the raw norm has reached its floating-point floor just
/// above tol.  Newton cannot improve it, the no-progress bail above is gated
/// off in this band, and without this exit the loop ran to maxIterations on
/// every outer iteration of every step (issue #54: Anzelius–Schumann at
/// N ≥ 60, tol 1e-10, 500 Jacobian builds per step) and then certified the
/// step on the scaled residual anyway.
const INNER_FLOOR_STALL_ITERS: usize = 2;
/// Hopeless inner grind: from `HOPELESS_INNER_MIN_ITER` on, an improvement of
/// less than 10 % over the last `HOPELESS_INNER_WINDOW` iterations.
const HOPELESS_INNER_WINDOW: usize = 20;
const HOPELESS_INNER_MIN_ITER: usize = 35;
const HOPELESS_INNER_IMPROVE_FACTOR: f64 = 0.9;
/// No-progress patience (outer iterations without a > 2 % improvement of the
/// best certifying scaled residual) before an above-bar extended-system step
/// is declared hopeless.  Measured calibration (docs/solver-convergence.md
/// §3): the subcooled-chilldown t = 90 s step descends to ~668 W, pauses
/// through a 12-outer +4 % regime-flip bump, then plunges 40× and certifies
/// (15.9 W) — so the patience must exceed 12; 14 gives ~20 % margin over
/// that measurement.  A limit cycle trips the SAME test ~14 outers after its
/// envelope minimum stops improving (a period-p cycle's minimum is visited
/// once and never improved afterwards — envelope stagnation IS the cycle
/// signature; a separate amplitude-based fast bail was prototyped and
/// rejected: it false-fired on the t = 120 s regime-flip bounce, 246 W →
/// 2.1 kW → converged 3 outers later).
const OUTER_PROGRESS_PATIENCE: usize = 14;
/// Relative improvement of the certifying scaled residual that counts as
/// outer progress.
const OUTER_PROGRESS_IMPROVE_FACTOR: f64 = 0.98;
/// Steady Newton: largest fractional DROP, per iteration, of the pressure of a
/// gas node on a compressible-orifice branch (the 20 % the compressible
/// kineticEnergy mode allows every pressure step).  A steady mass row has no
/// storage term, so nothing in the linear model bounds a pressure step, and
/// the orifice row's Newton target can lie far below zero: on its choked
/// branch it linearises as ṁ ∝ P_up (zero flow only at P_up = 0), and the
/// ṁ|ṁ| tangent of a flow guess that must reverse overshoots by
/// ṁ₀²/(2ρ(C_dA)²), ~1 MPa for a gas.  The 1 Pa positivity clamp then puts
/// the node where the orifice chokes INTO it and no residual depends on its
/// pressure.  Bounding the decrease keeps the pressure positive by damping
/// rather than by clamping (in a transient the storage term ∝ ∂ρ/∂P/dt does
/// so implicitly); increases are left free — they approach no boundary.
/// Pure damping: the root is unchanged.
const STEADY_ORIFICE_MAX_P_DROP: f64 = 0.2;
/// Default cap on the outer (Picard) coupling iterations of one step
/// attempt; `settings.maxOuterIterations` overrides it in transient solves.
pub const MAX_OUTER_DEFAULT: usize = 1000;
/// Fraction of the latent heat h_g − h_f by which the dome-exit restart
/// places a node outside the dome: far enough that the first Jacobian is the
/// single-phase one (the FD columns of a node within a few J/kg of the edge
/// straddle the kink), close enough to stay in the basin of a solution just
/// past the edge.
const DOME_EXIT_MARGIN: f64 = 0.05;
/// Nodes above this fraction of the critical pressure are left alone: the
/// dome closes there and the two edges are no longer distinct branches.
const DOME_EXIT_MAX_P_RATIO: f64 = 0.95;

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

/// Options of [`solve_state_step`] (`SolveStepOptions`).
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

    fn should_abort(&self) -> bool {
        self.should_abort.is_some_and(|f| f()) || self.cancel.is_some_and(CancelToken::is_cancelled)
    }

    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(CancelToken::is_cancelled)
    }
}

/// Per-attempt overrides of the retry cascade.
#[derive(Debug, Clone, Default)]
struct AttemptOverrides {
    globalization: Option<Option<Globalization>>,
    relaxation: Option<f64>,
    max_iterations: Option<usize>,
    max_outer: Option<usize>,
    /// Enthalpy warm start for selected nodes of the extended system,
    /// replacing the explicit predictor there (dome-exit restart).
    energy_warm_start: Option<Vec<(usize, f64)>>,
}

/// Result of one state solve (`SolveStepResult`).  The state is solved in
/// place.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SolveStepResult {
    /// True only when the transport Newton met the certifying bar AND every
    /// operator-split sub-step that mutates the state afterwards succeeded.
    pub converged: bool,
    pub iterations: usize,
    /// Inner Newton iterations (Jacobian evaluations) summed over the outer
    /// iterations of this solve.
    pub newton_iterations: usize,
    /// Outer (Picard) coupling iterations (summed over the cascade attempts;
    /// outers skipped by the exact limit-cycle short-circuit count as run).
    pub outer_iterations: usize,
    /// True when an attempt ran its outer budget to the configured cap.
    pub hit_outer_cap: bool,
    pub residual: f64,
    pub residual_scaled: Option<f64>,
    pub aborted: bool,
    pub ptc_delta_tau: Option<f64>,
    pub ptc_shrinks: Option<u32>,
    /// Internal nodes whose reaction sub-step integration failed.
    pub chemistry_failed: Vec<String>,
    /// Last-resort property fallbacks during this step.
    pub property_fallbacks: u64,
    /// Steady solves: energy closure of the returned state
    /// ([`steady_energy_closure`]); None for transient steps and aborted
    /// solves.
    pub energy_closure: Option<EnergyClosure>,
}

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
fn dome_exit_warm_start(ctx: &SolverContext, state: &StepState) -> SolverResult<Vec<(usize, f64)>> {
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
// Helpers shared by the outer Picard loop of one attempt
// ──────────────────────────────────────────────────────────────────────────

/// True if any internal node currently sits inside the two-phase dome.
fn any_two_phase_node(ctx: &SolverContext, state: &StepState) -> SolverResult<bool> {
    for &node in &ctx.internal_nodes {
        let fluid = &ctx.node_fluid[node];
        if !fluid.capabilities().two_phase {
            continue;
        }
        let h = state.h(node).unwrap_or(f64::NAN);
        let ph = safe_state_ph(&**fluid, state.node_p[node], h)?;
        if matches!(ph.quality, Some(q) if q > 0.0 && q < 1.0) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn publish_ph(state: &mut StepState, node: usize, ph: &crate::fluids::PHState) {
    state.node_t[node] = ph.t;
    state.node_rho[node] = ph.rho;
    state.node_mu[node] = ph.mu;
    if let Some(q) = state.node_quality.as_mut() {
        q[node] = ph.quality;
    }
    if let Some(p) = state.node_phase.as_mut() {
        p[node] = Some(ph.phase);
    }
}

fn set_h(state: &mut StepState, node: usize, h: f64) {
    if let Some(v) = state.node_h.as_mut() {
        v[node] = h;
    }
}

/// Extended system: h was solved by the inner Newton — publish it and sync
/// the derived properties.  Returns |Δh| for the outer settling test.
fn sync_extended_node(
    ctx: &SolverContext,
    state: &mut StepState,
    node: usize,
    p_curr: f64,
    h_curr: f64,
) -> SolverResult<f64> {
    let delta_h = (h_curr - state.h(node).unwrap_or(f64::NAN)).abs();
    set_h(state, node, h_curr);
    let ph = safe_state_ph(&*ctx.node_fluid[node], p_curr, h_curr)?;
    publish_ph(state, node, &ph);
    Ok(delta_h)
}

/// Segregated real-fluid outer h-update for one internal node: solve the
/// nodal energy balance for h with P and ṁ frozen at the inner Newton's
/// values (transient: implicit internal-energy balance via bracketing +
/// bisection; steady: explicit enthalpy balance), then apply it with
/// under-relaxation `h_relax`.  Returns the applied |Δh|.
#[allow(clippy::too_many_arguments)]
fn update_segregated_real_fluid_node(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    h_map: &HMap,
    node: usize,
    p_curr: f64,
    h_relax: f64,
    dt: Option<f64>,
    prev_state: Option<&StepState>,
) -> SolverResult<f64> {
    let n_int = ctx.n_int;
    let n = &ctx.nodes[node];
    let fluid: &dyn FluidModel = &*ctx.node_fluid[node];
    if !fluid.capabilities().bounded {
        return Err(SolverError::msg(
            "segregated real-fluid update on an analytic node",
        ));
    }
    let incident = &ctx.incident_branches[node];
    let h_curr = state.h(node).unwrap_or(f64::NAN);
    let ph_curr = safe_state_ph(fluid, p_curr, h_curr)?;
    let t_curr = ph_curr.t;

    // Convection heat rate (W) into the fluid node
    let mut q_conv = 0.0;
    for &k in &ctx.convection_conductors[node] {
        let cond = &ctx.conductors[k];
        let ConductorKind::Convection { area, .. } = cond.kind else {
            continue;
        };
        let other = if cond.from == n.id {
            cond.to_ref
        } else {
            cond.from_ref
        };
        let g = effective_h(ctx, Some(h_map), k) * area;
        q_conv += g * (other.temperature(state) - t_curr);
    }

    // Branch enthalpy flows
    let mut h_sum = 0.0;
    let mut sum_out = 0.0;
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.to_idx == node && mdot > 0.0 {
            h_sum += mdot * state.h(b.from_idx).unwrap_or(f64::NAN);
        } else if b.from_idx == node && mdot < 0.0 {
            h_sum += -mdot * state.h(b.to_idx).unwrap_or(f64::NAN);
        } else if b.from_idx == node && mdot > 0.0 {
            sum_out += mdot;
        } else if b.to_idx == node && mdot < 0.0 {
            sum_out += -mdot;
        }
    }

    // HeatedPipe branch heat
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.component.has_branch_heat() {
            let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
            if dn == node {
                let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                let p_up = state.node_p[up];
                let h_up = state.h(up).unwrap_or(f64::NAN);
                // (The TS evaluates the upstream state with THIS node's fluid.)
                let ph_up = safe_state_ph(fluid, p_up, h_up)?;
                h_sum += b.component.branch_heat(
                    mdot,
                    ph_up.t,
                    ph_up.cp.unwrap_or(0.0),
                    Some(&ctx.branch_fluid[j]),
                    Some(p_up),
                    Some(h_up),
                )?;
            }
        }
    }

    let q = ctx.heat_input_of_node(node);

    if let Some(dt) = dt {
        // Transient: implicit solve for h from the internal-energy balance.
        let v_total = n.volume;
        let rho_curr = ph_curr.rho;
        let m_curr = rho_curr * v_total;
        let rho_prev = prev_state.map_or(rho_curr, |p| p.node_rho[node]);
        let m_prev = rho_prev * v_total;
        let u_prev = match prev_state {
            Some(p) => {
                safe_internal_energy_ph(fluid, p.node_p[node], p.h(node).unwrap_or(f64::NAN))?
            }
            None => safe_internal_energy_ph(fluid, p_curr, h_curr)?,
        };
        let rhs = m_prev * u_prev + dt * (h_sum + q + q_conv);

        // Solve m(h)·u(h) + dt·sumOut·h = RHS with a hybrid fallback +
        // bisection.  The Picard loop is unstable in the dome (spectral
        // radius ≫ 1), so the root is bracketed and bisected from a good
        // initial guess.
        let limits = fluid
            .limits()
            .ok_or_else(|| SolverError::msg("bounded fluid without validity limits"))?;
        let energy_residual = |h_test: f64| -> SolverResult<f64> {
            let ph = safe_state_ph(fluid, p_curr, h_test)?;
            let m_test = ph.rho * v_total;
            let u_test = safe_internal_energy_ph(fluid, p_curr, h_test)?;
            // For nodes with no inflow, the outflow must satisfy the mass balance:
            //   sum_out = (m_prev - m_test) / dt.
            // Using the inner-loop mdot would make the energy equation inconsistent
            // when density collapses across the dome.  We keep the inflow fixed
            // (from the inner loop) and adjust only the net outflow side.
            let sum_out_test = js_max(0.0, (m_prev - m_test) / dt);
            Ok(m_test * u_test + dt * sum_out_test * h_test - rhs)
        };
        let mut h_new = h_curr;
        let f_curr = energy_residual(h_curr)?;
        if f_curr.abs() < 1e-12 {
            h_new = h_curr;
        } else {
            // Initial guess from the linearised implicit solve (du/dh ≈ 1)
            let sum_out_guess = js_max(0.0, (m_prev - m_curr) / dt);
            let h_guess = rhs / (m_curr + dt * sum_out_guess);
            let mut h_low = js_min(h_curr, h_guess);
            let mut h_high = js_max(h_curr, h_guess);
            let mut f_low = energy_residual(h_low)?;
            let mut f_high = energy_residual(h_high)?;
            // Same signs: expand outward geometrically on both sides.
            for _ in 0..12 {
                if f_low * f_high <= 0.0 {
                    break;
                }
                h_low = js_max(limits.hmin, h_low - h_low.abs() * 0.5 - 1000.0);
                f_low = energy_residual(h_low)?;
                if f_low * f_high <= 0.0 {
                    break;
                }
                h_high = js_min(limits.hmax, h_high + h_high.abs() * 0.5 + 1000.0);
                f_high = energy_residual(h_high)?;
            }
            if f_low * f_high <= 0.0 {
                for bisect in 0..15 {
                    let h_mid = (h_low + h_high) / 2.0;
                    let f_mid = energy_residual(h_mid)?;
                    if f_mid.abs() < 1e-6 * js_max(1.0, rhs.abs()) {
                        h_new = h_mid;
                        break;
                    }
                    if f_mid * f_low <= 0.0 {
                        h_high = h_mid;
                    } else {
                        h_low = h_mid;
                        f_low = f_mid;
                    }
                    if bisect == 14 {
                        h_new = h_mid;
                    }
                }
            } else {
                // Fallback: pick the endpoint with smaller |F|
                h_new = if f_low.abs() < f_high.abs() {
                    h_low
                } else {
                    h_high
                };
            }
        }
        let h_relaxed = h_curr + h_relax * (h_new - h_curr);
        let (_, clamped) = fluid.clamp_to_valid_ph(p_curr, h_relaxed);
        let delta_h = (clamped - h_curr).abs();
        set_h(state, node, clamped);
        let ph_new = safe_state_ph(fluid, p_curr, clamped)?;
        publish_ph(state, node, &ph_new);
        return Ok(delta_h);
    }

    // Steady: explicit enthalpy balance
    if sum_out > 1e-12 {
        let h_target = (h_sum + q + q_conv) / sum_out;
        let h_new = h_curr + h_relax * (h_target - h_curr);
        let (_, clamped) = fluid.clamp_to_valid_ph(p_curr, h_new);
        let delta_h = (clamped - h_curr).abs();
        set_h(state, node, clamped);
        let ph_new = safe_state_ph(fluid, p_curr, clamped)?;
        publish_ph(state, node, &ph_new);
        return Ok(delta_h);
    }
    Ok(0.0)
}

/// Mixture-aware property access for the legacy energy update.  In a species
/// network a node's assigned fluid is the CARRIER continuum, whose
/// cp/cv/h/u/ρ are NOT the mixture's: reading them mixes substances inside
/// one energy balance (transported enthalpy from the carrier, stored internal
/// energy from the carrier, but the balance's own denominators and the
/// residual kernel's densities from the mixture).  Every property is routed
/// through the mixture rules when a composition exists.  With no species each
/// accessor is exactly the carrier call it replaces, so non-species solves
/// are bit-identical.
struct LegacyProps<'a> {
    ctx: &'a SolverContext,
    mix: Option<&'a crate::fluids::IdealGasMixture>,
}

impl LegacyProps<'_> {
    fn y(&self, state: &StepState, node: usize) -> MassFractions {
        state.node_y[node].as_deref().cloned().unwrap_or_default()
    }

    fn cp(&self, state: &StepState, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.cp_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].cp(p, t)?,
        })
    }

    fn cv(&self, state: &StepState, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.cv_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].cv(p, t)?,
        })
    }

    fn enthalpy(&self, state: &StepState, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.enthalpy_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].enthalpy(p, t)?,
        })
    }

    fn internal_energy(&self, state: &StepState, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.internal_energy_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].internal_energy(p, t)?,
        })
    }

    fn density(&self, state: &StepState, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.density_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].density(p, t)?,
        })
    }

    fn temperature_from_enthalpy(
        &self,
        state: &StepState,
        node: usize,
        p: f64,
        h: f64,
    ) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.temperature_from_enthalpy_mix(p, h, &self.y(state, node)),
            None => self.ctx.node_fluid[node].temperature_from_enthalpy(p, h)?,
        })
    }
}

/// settings.kineticEnergy: specific kinetic energy V²/2 carried by branch j
/// at a node's state, with V = ṁ/(ρA) and the branch's own flow area —
/// stagnation-enthalpy transport for the quasi-1-D compressible
/// formulation.  ρ at the upstream endpoint comes from the current state
/// (Picard-lagged, exact at convergence); ρ at this node uses rhoCurr
/// computed below at the inner Newton's fresh pressure.
fn kinetic_energy_at(ctx: &SolverContext, j: usize, end: BranchEnd, mdot: f64, rho: f64) -> f64 {
    if !ctx.kinetic_energy {
        return 0.0;
    }
    let comp = ctx.branches[j].component.as_ref();
    let Some(a) = kinetic_end_area(comp, end) else {
        return 0.0;
    };
    if !(a > 0.0) || !(rho > 0.0) {
        return 0.0;
    }
    let v = mdot / (rho * a);
    0.5 * v * v
}

/// Per-node adaptive T-Picard damping state (settings.kineticEnergy legacy
/// solves): `(last raw delta, relaxation)`.
type TPicardDamp = IndexMap<usize, (f64, f64)>;

/// Legacy (ideal-gas / incompressible / species-mixture) outer T-update for
/// one internal node: solve the nodal energy balance for T with P and ṁ
/// frozen at the inner Newton's values.  Returns the applied |ΔT| against
/// `old_t` (the node's T at the start of this outer iteration), or 0 when the
/// balance is degenerate.
#[allow(clippy::too_many_arguments)]
fn update_legacy_node(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    h_map: &HMap,
    node: usize,
    p_curr: f64,
    tn_start: f64,
    old_t: f64,
    dt: Option<f64>,
    prev_state: Option<&StepState>,
    t_picard_damp: Option<&mut TPicardDamp>,
) -> SolverResult<f64> {
    let n_int = ctx.n_int;
    let n = &ctx.nodes[node];
    let incident = &ctx.incident_branches[node];
    let t_curr = state.node_t[node];
    let props = LegacyProps {
        ctx,
        mix: if ctx.has_species {
            ctx.mixture_fluid.as_ref()
        } else {
            None
        },
    };
    let cp = props.cp(state, node, p_curr, t_curr)?;
    let rho_curr = props.density(state, node, p_curr, t_curr)?;

    let mut conv_coeff = 0.0;
    let mut conv_rhs = 0.0;
    for &k in &ctx.convection_conductors[node] {
        let cond = &ctx.conductors[k];
        let ConductorKind::Convection { area, .. } = cond.kind else {
            continue;
        };
        let other = if cond.from == n.id {
            cond.to_ref
        } else {
            cond.from_ref
        };
        let g = effective_h(ctx, Some(h_map), k) * area;
        conv_coeff += g;
        conv_rhs += g * other.temperature(state);
    }

    if let Some(dt) = dt {
        let v_total = n.volume;
        let mut v = v_total;
        let mut m_curr = rho_curr * v;
        let m_prev;
        if let (Some((vg0, poly)), Some(prev)) = (n.gas_cushion, prev_state) {
            let p0 = n.pressure.unwrap_or(p_curr);
            let c = p0 * js_pow(vg0, poly);
            let vg_curr = js_pow(c / p_curr, 1.0 / poly);
            let vg_prev = js_pow(c / prev.node_p[node], 1.0 / poly);
            v = v_total - vg_curr;
            m_curr = rho_curr * v;
            m_prev = prev.node_rho[node] * (v_total - vg_prev);
        } else {
            let rho_prev = prev_state.map_or(rho_curr, |p| p.node_rho[node]);
            m_prev = rho_prev * v;
        }
        let tn = tn_start;
        let cv = props.cv(state, node, p_curr, t_curr)?;
        let coeff_storage = (m_curr * cv) / dt;
        let mut coeff_out = 0.0;
        let mut outflow_h = 0.0;
        let mut rhs = (m_prev / dt) * props.internal_energy(state, node, p_curr, tn)?
            + ctx.heat_input_of_node(node);
        for &j in incident {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            if b.to_idx == node && mdot > 0.0 {
                let up = b.from_idx;
                rhs += mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
                rhs += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, state.node_rho[up]);
            } else if b.from_idx == node && mdot < 0.0 {
                let up = b.to_idx;
                rhs += -mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
                rhs += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, state.node_rho[up]);
            } else if b.from_idx == node && mdot > 0.0 {
                coeff_out += mdot * cp;
                outflow_h += mdot * props.enthalpy(state, node, p_curr, t_curr)?;
                outflow_h += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, rho_curr);
            } else if b.to_idx == node && mdot < 0.0 {
                coeff_out += -mdot * cp;
                outflow_h += -mdot * props.enthalpy(state, node, p_curr, t_curr)?;
                outflow_h += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, rho_curr);
            }
        }
        for &j in incident {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            if b.component.has_branch_heat() {
                let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
                if dn == node {
                    let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                    // Non-real path: still hand the branch fluid and the
                    // available upstream pressure/state to the heat closure.
                    let bf = &ctx.branch_fluid[j];
                    let t_up = state.node_t[up];
                    let p_up = state.node_p[up];
                    let cp_up = bf.cp(p_up, t_up)?;
                    rhs +=
                        b.component
                            .branch_heat(mdot, t_up, cp_up, Some(bf), Some(p_up), None)?;
                }
            }
        }
        let denom = coeff_storage + coeff_out + conv_coeff;
        if denom > 1e-12 {
            let u_k = props.internal_energy(state, node, p_curr, t_curr)?;
            let rhs_adj = rhs - (m_curr / dt) * u_k - outflow_h
                + (m_curr / dt) * cv * t_curr
                + coeff_out * t_curr;
            let new_t = (rhs_adj + conv_rhs) / denom;
            state.node_t[node] = new_t;
            return Ok((new_t - old_t).abs());
        }
        return Ok(0.0);
    }

    let mut sum_out = 0.0;
    let mut sum_in = 0.0;
    let mut branch_heat_in = false;
    let mut h_sum = 0.0;
    // Kinetic energy leaving with the outflows at THIS node's state —
    // subtracted so the solved h is the STATIC enthalpy.
    let mut ke_out = 0.0;
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.to_idx == node && mdot > 0.0 {
            sum_in += mdot;
            let up = b.from_idx;
            h_sum += mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
            h_sum += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, state.node_rho[up]);
        } else if b.from_idx == node && mdot < 0.0 {
            sum_in += -mdot;
            let up = b.to_idx;
            h_sum += -mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
            h_sum += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, state.node_rho[up]);
        } else if b.from_idx == node && mdot > 0.0 {
            sum_out += mdot;
            ke_out += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, rho_curr);
        } else if b.to_idx == node && mdot < 0.0 {
            sum_out += -mdot;
            ke_out += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, rho_curr);
        }
    }
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.component.has_branch_heat() {
            let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
            if dn == node {
                let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                let bf = &ctx.branch_fluid[j];
                let t_up = state.node_t[up];
                let p_up = state.node_p[up];
                let cp_up = bf.cp(p_up, t_up)?;
                let qb = b
                    .component
                    .branch_heat(mdot, t_up, cp_up, Some(bf), Some(p_up), None)?;
                h_sum += qb;
                if qb != 0.0 {
                    branch_heat_in = true;
                }
            }
        }
    }
    let q = ctx.heat_input_of_node(node);
    // No enthalpy enters the node at all — no inflow, no heat, no
    // convection — so the steady balance does not determine its T: with only
    // an outflow it returns h = −keOut/ṁ_out ≤ 0, i.e. T ≈ 0 K.  That is what
    // a dead end at its zero-flow root sees once a round-off ṁ ~ 1e-14 kg/s
    // happens to leave it (the next outer then evaluates ρ(P, 0 K) = ∞).
    // Hold T instead.
    if sum_in == 0.0 && q == 0.0 && !branch_heat_in && conv_coeff == 0.0 {
        return Ok(0.0);
    }
    let denom = sum_out * cp + conv_coeff;
    if denom > 1e-12 {
        let mut h_node = (h_sum + q + conv_rhs - ke_out) / (sum_out + conv_coeff / cp);
        if ctx.kinetic_energy && ke_out != 0.0 {
            // The outflow kinetic energy depends on this node's own temperature
            // (through ρ), so solve the scalar energy balance self-consistently
            // instead of lagging KE one outer iteration — at high subsonic Mach
            // the lag destabilises the T-Picard loop.  The fixed point is
            // contractive for subsonic flow (|d(KE)/dh| = (γ−1)M² < 1 for an
            // ideal gas), so a few iterations settle it.
            for _ in 0..60 {
                let t_try = props.temperature_from_enthalpy(state, node, p_curr, h_node)?;
                let rho_try = props.density(state, node, p_curr, t_try)?;
                let mut ke_out_try = 0.0;
                for &j in incident {
                    let b = &ctx.branches[j];
                    let mdot = x[n_int + j];
                    if b.from_idx == node && mdot > 0.0 {
                        ke_out_try +=
                            mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, rho_try);
                    } else if b.to_idx == node && mdot < 0.0 {
                        ke_out_try +=
                            -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, rho_try);
                    }
                }
                let h_next = (h_sum + q + conv_rhs - ke_out_try) / (sum_out + conv_coeff / cp);
                let settled = (h_next - h_node).abs() <= 1e-10 * js_max(1.0, h_node.abs());
                h_node = h_next;
                if settled {
                    break;
                }
            }
        }
        let mut new_t = props.temperature_from_enthalpy(state, node, p_curr, h_node)?;
        if ctx.kinetic_energy {
            // Damp the outer T-Picard.  The stagnation-enthalpy coupling closes a
            // T → ρ → V → T feedback loop through the momentum solve which
            // limit-cycles undamped near choking (per-outer |ΔT| plateaus above
            // the settle bar and the solve never certifies).  The damping is
            // ADAPTIVE per node: a sign flip of the raw update means the local
            // Picard slope is < −1, so the relaxation is halved until the damped
            // map contracts (λ < 2/(1+|slope|)); steady same-sign progress lets it
            // recover.  The fixed point is unchanged.
            let raw_delta = new_t - old_t;
            let mut relax_t = 0.5;
            if let Some(damp) = t_picard_damp {
                if let Some(&(last, relax)) = damp.get(&node) {
                    relax_t = if last * raw_delta < 0.0 {
                        js_max(0.02, relax * 0.5)
                    } else {
                        js_min(0.5, relax * 1.2)
                    };
                }
                damp.insert(node, (raw_delta, relax_t));
            }
            new_t = old_t + relax_t * raw_delta;
        }
        state.node_t[node] = new_t;
        return Ok((new_t - old_t).abs());
    }
    Ok(0.0)
}

/// Species transport update (operator-split, once per outer iteration):
/// upwind advection of the mass fractions at the inner Newton's ṁ, implicit
/// in the node mass for transient (frozen at the step-start composition),
/// explicit mixing balance for steady.  Renormalises to ΣY = 1.
fn update_species_transport(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    dt: Option<f64>,
    prev_state: Option<&StepState>,
) {
    if !ctx.has_species {
        return;
    }
    let n_int = ctx.n_int;
    let sp_names = &ctx.species_names;
    let y_of = |st: &StepState, node: usize, sp: &str| -> f64 {
        st.node_y[node]
            .as_ref()
            .and_then(|y| y.get(sp).copied())
            .unwrap_or(0.0)
    };
    for &node in &ctx.internal_nodes {
        let mut sum_in_y = vec![0.0; sp_names.len()];
        let mut sum_out = 0.0;
        for &j in &ctx.incident_branches[node] {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            if b.to_idx == node && mdot > 0.0 {
                for (k, sp) in sp_names.iter().enumerate() {
                    sum_in_y[k] += mdot * y_of(state, b.from_idx, sp);
                }
            } else if b.from_idx == node && mdot < 0.0 {
                for (k, sp) in sp_names.iter().enumerate() {
                    sum_in_y[k] += -mdot * y_of(state, b.to_idx, sp);
                }
            } else if b.from_idx == node && mdot > 0.0 {
                sum_out += mdot;
            } else if b.to_idx == node && mdot < 0.0 {
                sum_out += -mdot;
            }
        }
        let v = ctx.nodes[node].volume;
        let m = state.node_rho[node] * v;
        let frozen: &StepState = match (dt, prev_state) {
            (Some(_), Some(p)) => p,
            _ => state,
        };
        let mut y_new = vec![0.0; sp_names.len()];
        if let (Some(dt), Some(_)) = (dt, prev_state) {
            let denom = m / dt + sum_out;
            if denom > 1e-30 {
                for (k, sp) in sp_names.iter().enumerate() {
                    y_new[k] = ((m / dt) * y_of(frozen, node, sp) + sum_in_y[k]) / denom;
                }
            } else {
                for (k, sp) in sp_names.iter().enumerate() {
                    y_new[k] = y_of(frozen, node, sp);
                }
            }
        } else if sum_out > 1e-30 {
            for k in 0..sp_names.len() {
                y_new[k] = sum_in_y[k] / sum_out;
            }
        } else {
            for (k, sp) in sp_names.iter().enumerate() {
                y_new[k] = y_of(state, node, sp);
            }
        }
        // Renormalize: divide by total sum to keep ΣY = 1
        let mut sum_y = 0.0;
        for v in &y_new {
            sum_y += v;
        }
        if sum_y > 0.0 {
            for v in &mut y_new {
                *v /= sum_y;
            }
        }
        let mut rec = MassFractions::new();
        for (k, sp) in sp_names.iter().enumerate() {
            // Guard against round-off clipping
            rec.insert(sp.clone(), js_max(0.0, js_min(1.0, y_new[k])));
        }
        state.node_y[node] = Some(Arc::new(rec));
    }
}

/// Refresh the derived properties (ρ, μ [, T, quality, phase]) of every fluid
/// node from the just-published P (+ h or T).  Real-fluid property failures
/// keep the previous values rather than crashing.
fn refresh_node_properties(ctx: &SolverContext, state: &mut StepState) -> SolverResult<()> {
    for &node in ctx.internal_nodes.iter().chain(ctx.boundary_nodes.iter()) {
        let p = state.node_p[node];
        let t = state.node_t[node];
        let fluid = &ctx.node_fluid[node];
        if fluid.capabilities().enthalpy_state {
            let (_, clamped) = fluid.clamp_to_valid_ph(p, state.h(node).unwrap_or(f64::NAN));
            set_h(state, node, clamped);
            if let Ok(ph) = safe_state_ph(&**fluid, p, clamped) {
                state.node_rho[node] = ph.rho;
                state.node_mu[node] = ph.mu;
                state.node_t[node] = ph.t;
                if let Some(q) = state.node_quality.as_mut() {
                    q[node] = ph.quality;
                }
                if let Some(ph_v) = state.node_phase.as_mut() {
                    ph_v[node] = Some(ph.phase);
                }
            }
        } else {
            if ctx.has_species
                && let Some(mix) = &ctx.mixture_fluid
            {
                let y = state.node_y[node].as_deref().cloned().unwrap_or_default();
                state.node_rho[node] = mix.density_mix(p, t, &y);
                state.node_mu[node] = mix.viscosity_mix(p, t, &y);
            } else {
                let pt = fluid.state_pt(p, t)?;
                state.node_rho[node] = pt.rho;
                state.node_mu[node] = pt.mu;
            }
            // Mixed-EOS network: keep the analytic entries of nodeH in
            // lockstep with the just-published T.
            if state.node_h.is_some() {
                let h = fluid.enthalpy_pt(p, t)?;
                set_h(state, node, h);
            }
        }
    }
    Ok(())
}

thread_local! {
    static FORCE_CHEMISTRY_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test hook (the TS suite mocks `integrateBDF1`): make every reaction
/// sub-step integration on this thread fail, as a stiff integrator exceeding
/// its step budget would.  Not part of the public API.
#[doc(hidden)]
pub fn set_force_chemistry_failure(on: bool) {
    FORCE_CHEMISTRY_FAILURE.with(|c| c.set(on));
}

/// Operator-split reaction sub-step: after the transport solve of a step,
/// integrate the Arrhenius kinetics at every internal node over dt with the
/// node's post-transport (P, Y, T) as the initial condition.  Returns the ids
/// of nodes whose stiff integration FAILED (the caller must not certify).
fn run_chemistry_sub_step(
    ctx: &SolverContext,
    state: &mut StepState,
    dt: Option<f64>,
) -> Vec<String> {
    let mut failed = Vec::new();
    let (Some(dt), true, Some(reactions), Some(mix)) = (
        dt,
        ctx.has_species,
        ctx.reactions.as_ref(),
        ctx.mixture_fluid.as_ref(),
    ) else {
        return failed;
    };
    if reactions.is_empty() {
        return failed;
    }
    for &node in &ctx.internal_nodes {
        let p = state.node_p[node];
        let t = state.node_t[node];
        let y = state.node_y[node].as_deref().cloned().unwrap_or_default();
        let cp = mix.cp_mix(p, t, &y);
        let r_mix = mix.r_mix(&y);
        let mut y0: Vec<f64> = ctx
            .species_names
            .iter()
            .map(|sp| y.get(sp).copied().unwrap_or(0.0))
            .collect();
        y0.push(t);
        let f = make_chemistry_rhs(p, reactions, &ctx.species_names, r_mix, cp);
        if FORCE_CHEMISTRY_FAILURE.with(std::cell::Cell::get) {
            failed.push(ctx.nodes[node].id.clone());
            continue;
        }
        match integrate_bdf1(
            f,
            &y0,
            0.0,
            dt,
            Bdf1Options {
                atol: Some(1e-10),
                rtol: Some(1e-6),
                dt_max: Some(dt),
                dt_min: Some(dt * 1e-6),
                max_steps: Some(1000),
            },
        ) {
            Ok(res) => {
                let mut rec = MassFractions::new();
                let mut sum_y = 0.0;
                for (i, sp) in ctx.species_names.iter().enumerate() {
                    let v = js_max(0.0, js_min(1.0, res.y[i]));
                    rec.insert(sp.clone(), v);
                    sum_y += v;
                }
                if sum_y > 0.0 {
                    for v in rec.values_mut() {
                        *v /= sum_y;
                    }
                }
                state.node_y[node] = Some(Arc::new(rec));
                state.node_t[node] = res.y[ctx.species_names.len()];
            }
            Err(_) => failed.push(ctx.nodes[node].id.clone()),
        }
    }
    failed
}

// ──────────────────────────────────────────────────────────────────────────
// One complete solve attempt
// ──────────────────────────────────────────────────────────────────────────

/// Property-evaluation failure guard around one attempt: a step during which
/// the last-resort property tier fired at all is not certifiable.
fn attempt(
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

/// Inner-loop linearisation state shared by the step-trial helpers.
struct Newton<'k> {
    kernel: &'k mut NewtonKernel,
    relax: f64,
    is_real_fluid: bool,
    kinetic_energy: bool,
    use_extended_system: bool,
    row_weight: Option<Vec<f64>>,
    orifice_nodes: Vec<usize>,
    x: Vec<f64>,
    sx: Vec<f64>,
    sr: Vec<f64>,
    r: Vec<f64>,
    rscaled: Vec<f64>,
    res_norm: f64,
    jscaled: Vec<Vec<f64>>,
    trust_region_delta: f64,
}

struct TrialResult {
    trial_norm: f64,
    xtrial: Vec<f64>,
    reduced: bool,
    rtrial: Option<Vec<f64>>,
    threw: bool,
}

const TR_MAX_DELTA: f64 = 1e6;
const TR_MIN_DELTA: f64 = 1e-12;
const TR_MAX_RETRIES: usize = 2;

impl Newton<'_> {
    /// Residual norm used for stopping and step acceptance: ‖R‖₂ with the
    /// mass-flow rows weighted.
    fn merit_norm(&self, r: &[f64]) -> f64 {
        match &self.row_weight {
            None => norm2(r),
            Some(w) => {
                let mut acc = 0.0;
                for i in 0..r.len() {
                    let v = r[i] * w[i];
                    acc += v * v;
                }
                acc.sqrt()
            }
        }
    }

    /// Solve the scaled Newton system for the step.  Returns the unscaled
    /// step, the scaled step and the scaled Jacobian actually solved
    /// (including the PTC shift, which is part of this step's linear model).
    fn scale_and_solve(&self, ptc_tau: Option<f64>) -> (Vec<f64>, Vec<f64>, Option<Vec<Vec<f64>>>) {
        let dof = &self.kernel.dof;
        let n_var = dof.n_var;
        let mut jsc: Option<Vec<Vec<f64>>> = None;
        // Genuine PTC: add 1/Δτ to scaled diagonals that are
        // structurally small or zero (pressure mass-balance rows and any
        // stiff momentum rows).  Well-conditioned rows (|diag| >= 1) are
        // left untouched so easy problems keep their fast Newton path.
        // The shift goes into a COPY: `jscaled` is reused by the next retry, and
        // the threshold is judged on the UNSHIFTED diagonal.
        //
        // Sign: a mass row is Σṁ_in − d(ρV)/dt, so the storage it lacks in a
        // steady solve enters its P diagonal NEGATIVELY (−V ∂ρ/∂P / Δτ).  That
        // is the pseudo-time sign for the mass rows: net inflow raises the
        // node pressure.  A positive shift there runs pseudo-time backwards —
        // net inflow LOWERS P — and drives a node fed by a choked orifice to
        // the pressure floor.  The other rows keep the historical +1/Δτ.
        if let Some(tau) = ptc_tau
            && tau > 0.0
        {
            let mut m = self.jscaled.clone();
            for i in 0..n_var {
                if self.jscaled[i][i].abs() < 1.0 {
                    m[i][i] += (if dof.kind_of(i) == DofKind::P {
                        -1.0
                    } else {
                        1.0
                    }) / tau;
                }
            }
            jsc = Some(m);
        }
        // A pressure column with no entry at all: no residual depends on this
        // node's pressure (a node whose every incident branch is a compressible
        // orifice choked INTO it — downstream pressure has no effect on choked
        // flow).  The steady Jacobian is then exactly singular, and the dense
        // solver's 1e-14 pivot fixes the step's direction by the sign of
        // round-off; with a positive pivot it is the backwards-pseudo-time
        // direction above.  Give the mass row a unit pseudo-storage of the
        // physical sign instead, so the node pressure moves with its net
        // inflow (by at most ~one column scale per iteration).  Only a column
        // the solver would hit as a zero pivot anyway is touched.
        for k in 0..n_var {
            if dof.kind_of(k) != DofKind::P {
                continue;
            }
            let mut col_max = 0.0;
            for i in 0..n_var {
                let v = self.jscaled[i][k].abs();
                if v > col_max {
                    col_max = v;
                }
            }
            if col_max < 1e-14 {
                let m = jsc.get_or_insert_with(|| self.jscaled.clone());
                m[k][k] = -1.0;
            }
        }
        let rhs: Vec<f64> = self.rscaled.iter().map(|v| -v).collect();
        let dy = solve_dense(jsc.as_ref().unwrap_or(&self.jscaled), &rhs);
        let dx: Vec<f64> = dy.iter().zip(&self.sx).map(|(v, s)| v * s).collect();
        (dx, dy, jsc)
    }

    fn bound_orifice_pressure_drop(&self, io: &KernelIo<'_>, xt: &mut [f64]) {
        for &node in &self.orifice_nodes {
            let f = &io.ctx.node_fluid[node];
            let gas = f.metadata().ideal_gas.is_some()
                || (f.capabilities().two_phase && io.state.phase(node) != Some(FluidPhase::Liquid));
            if !gas {
                continue;
            }
            let c = self.kernel.dof.pressure_col(node).unwrap();
            let floor = (1.0 - STEADY_ORIFICE_MAX_P_DROP) * self.x[c];
            if xt[c] < floor {
                xt[c] = floor;
            }
        }
    }

    /// Project a trial iterate back into the physically admissible box.
    fn clamp_trial_to_bounds(&self, io: &KernelIo<'_>, xt: &mut [f64]) {
        self.bound_orifice_pressure_drop(io, xt);
        let dof = &self.kernel.dof;
        for &node in &io.ctx.internal_nodes {
            let c = dof.pressure_col(node).unwrap();
            xt[c] = js_max(1.0, js_min(1e9, xt[c]));
        }
        for j in 0..io.ctx.n_branch {
            let c = dof.mdot_col(j);
            xt[c] = js_max(-1e3, js_min(1e3, xt[c]));
        }
        for &node in &dof.energy_nodes {
            if dof.energy_kind(node) != EnergyKind::H {
                continue;
            }
            let hc = dof.energy_col(node).unwrap();
            let (_, ch) = clamp_to_valid_ph_for(
                &*io.ctx.node_fluid[node],
                xt[dof.pressure_col(node).unwrap()],
                xt[hc],
            );
            xt[hc] = ch;
        }
    }

    /// Try a step from the current X with a given dX and return the best
    /// trial (`tryStep`).
    fn try_step(&mut self, io: &KernelIo<'_>, dx_try: &[f64]) -> SolverResult<TrialResult> {
        let n = self.x.len();
        if !self.is_real_fluid {
            let mut xt = self.x.clone();
            for k in 0..n {
                let mut step = 1.0 * self.relax * dx_try[k];
                if self.kinetic_energy {
                    // Compressible mode: the discrete equations of a near-choked
                    // duct admit spurious mixed subsonic/supersonic roots.  An
                    // unclamped Newton step can throw an interior node's pressure
                    // across the sonic transition into the wrong root's basin (and
                    // the residual there is just as small, so it certifies).  Limit
                    // each iteration to a 20 % pressure move, a bounded ṁ move and
                    // a 20 % temperature move — pure damping, the converged
                    // solution is unchanged.
                    let kind = self.kernel.dof.kind_of(k);
                    if kind == DofKind::P {
                        let max_step = 0.2 * js_max(self.x[k].abs(), 1e3);
                        step = js_max(-max_step, js_min(max_step, step));
                    } else if kind == DofKind::Mdot {
                        let max_step = js_max(self.x[k].abs(), 0.1) * 0.5;
                        step = js_max(-max_step, js_min(max_step, step));
                    } else {
                        let max_step = 0.2 * js_max(self.x[k].abs(), 50.0);
                        step = js_max(-max_step, js_min(max_step, step));
                    }
                }
                xt[k] += step;
            }
            self.bound_orifice_pressure_drop(io, &mut xt);
            let dof = &self.kernel.dof;
            for &node in &io.ctx.internal_nodes {
                let c = dof.pressure_col(node).unwrap();
                xt[c] = js_max(1.0, js_min(1e9, xt[c]));
            }
            for &node in &dof.energy_nodes {
                // Keep the energy unknown physical: T in [1, 1e5] K directly;
                // an h column gets the SAME temperature box mapped through
                // the node fluid's own h(P, T), or the real-fluid envelope.
                let c = dof.energy_col(node).unwrap();
                if dof.energy_kind(node) == EnergyKind::T {
                    xt[c] = js_max(1.0, js_min(1e5, xt[c]));
                } else {
                    let f = &io.ctx.node_fluid[node];
                    let p_trial = xt[dof.pressure_col(node).unwrap()];
                    if f.capabilities().bounded {
                        xt[c] = clamp_to_valid_ph_for(&**f, p_trial, xt[c]).1;
                    } else {
                        let h_min = f.enthalpy_pt(p_trial, 1.0)?;
                        let h_max = f.enthalpy_pt(p_trial, 1e5)?;
                        xt[c] = js_max(h_min, js_min(h_max, xt[c]));
                    }
                }
            }
            let mut rtrial = Vec::new();
            if self.kernel.compute_residual(io, &xt, &mut rtrial).is_err() {
                return Ok(TrialResult {
                    trial_norm: self.res_norm,
                    xtrial: xt,
                    reduced: false,
                    rtrial: None,
                    threw: true,
                });
            }
            let tn = self.merit_norm(&rtrial);
            return Ok(TrialResult {
                trial_norm: tn,
                xtrial: xt,
                reduced: tn < self.res_norm,
                rtrial: Some(rtrial),
                threw: false,
            });
        }
        let mut alpha = 1.0;
        let mut best_trial_norm = 1e99;
        let mut best_xtrial = self.x.clone();
        let mut best_rtrial: Option<Vec<f64>> = None;
        for _ in 0..8 {
            let mut xt = self.x.clone();
            for k in 0..n {
                let mut step = alpha * self.relax * dx_try[k];
                let kind = self.kernel.dof.kind_of(k);
                if kind == DofKind::P {
                    // No clamp for P — the line search controls the step size
                } else if kind == DofKind::Mdot {
                    let max_step = js_min(js_max(self.x[k].abs(), 0.1) * 0.5, 10.0);
                    step = js_max(-max_step, js_min(max_step, step));
                } else if !self.use_extended_system {
                    // For extended-system h variables (the branch below) the
                    // backtracking line search controls the step size rather
                    // than this small fixed bound: the h equation can be stiff
                    // (dh ~1e5 J/kg needed), and clamping to 5e3 forces
                    // hundreds of iterations.  The bounds check below and the
                    // line search backtrack provide the necessary safeguards.
                    let max_step = js_min(self.x[k].abs() * 0.05, 5000.0);
                    step = js_max(-max_step, js_min(max_step, step));
                } else {
                    // Extended system: clamp h-step to avoid overshooting
                    // across the dome, but allow larger steps than the
                    // segregated path.  Use a floor so that when h is near
                    // zero the solver can still escape the clamped region
                    // (e.g. crossing from positive h to negative h in the
                    // two-phase dome).
                    let max_step = js_min(js_max(self.x[k].abs(), 1000.0) * 0.5, 50000.0);
                    step = js_max(-max_step, js_min(max_step, step));
                }
                xt[k] += step;
            }
            self.clamp_trial_to_bounds(io, &mut xt);
            let mut rtrial = Vec::new();
            if self.kernel.compute_residual(io, &xt, &mut rtrial).is_err() {
                alpha *= 0.5;
                continue;
            }
            let tn = self.merit_norm(&rtrial);
            if tn < best_trial_norm {
                best_trial_norm = tn;
                best_xtrial = xt.clone();
                best_rtrial = Some(rtrial.clone());
            }
            if tn < self.res_norm {
                return Ok(TrialResult {
                    trial_norm: tn,
                    xtrial: xt,
                    reduced: true,
                    rtrial: Some(rtrial),
                    threw: false,
                });
            }
            alpha *= 0.5;
        }
        if best_trial_norm < 1e99 {
            return Ok(TrialResult {
                trial_norm: best_trial_norm,
                xtrial: best_xtrial,
                reduced: best_trial_norm < self.res_norm,
                rtrial: best_rtrial,
                threw: false,
            });
        }
        Ok(TrialResult {
            trial_norm: 1e99,
            xtrial: self.x.clone(),
            reduced: false,
            rtrial: None,
            threw: false,
        })
    }

    /// Single trial step (no backtracking), used by the trust region.
    fn evaluate_trial(
        &mut self,
        io: &KernelIo<'_>,
        dx_try: &[f64],
    ) -> (f64, Vec<f64>, Vec<f64>, bool) {
        let mut xt = self.x.clone();
        for k in 0..xt.len() {
            xt[k] += dx_try[k];
        }
        self.clamp_trial_to_bounds(io, &mut xt);
        let mut rtrial = Vec::new();
        if self.kernel.compute_residual(io, &xt, &mut rtrial).is_err() {
            // Rtrial stands in for the model comparison only (zero actual
            // reduction ⇒ rejected); it is NOT the residual at Xt.
            return (1e99, xt, self.r.clone(), true);
        }
        let tn = self.merit_norm(&rtrial);
        (tn, xt, rtrial, false)
    }

    /// Trust-region dogleg trial in scaled space.  On acceptance returns the
    /// trial norm, point and residual.
    fn dogleg_trial(
        &mut self,
        io: &KernelIo<'_>,
        dy: &[f64],
        jsc: &[Vec<f64>],
    ) -> Option<(f64, Vec<f64>, Vec<f64>)> {
        let n_var = self.kernel.dof.n_var;
        let g = mat_vec_trans(jsc, &self.rscaled);
        let norm_g = norm2(&g);
        let jg = if norm_g > 0.0 {
            mat_vec(jsc, &g)
        } else {
            Vec::new()
        };
        let norm_jg = norm2(&jg);
        let alpha = if norm_g > 0.0 && norm_jg > 0.0 {
            (norm_g * norm_g) / (norm_jg * norm_jg)
        } else {
            0.0
        };
        let dy_c: Vec<f64> = g.iter().map(|v| -alpha * v).collect();
        let norm_dy_n = norm2(dy);
        let norm_dy_c = norm2(&dy_c);
        let normr = norm2(&self.rscaled);
        let norm_r2 = normr * normr;
        for _ in 0..TR_MAX_RETRIES {
            let dy_try: Vec<f64> = if norm_dy_n <= self.trust_region_delta {
                dy.to_vec()
            } else if norm_dy_c >= self.trust_region_delta {
                dy_c.iter()
                    .map(|v| v * (self.trust_region_delta / norm_dy_c))
                    .collect()
            } else {
                let a: Vec<f64> = dy.iter().zip(&dy_c).map(|(v, c)| v - c).collect();
                let b = &dy_c;
                let a_dot_b = dot(&a, b);
                let a_norm2 = dot(&a, &a);
                let b_norm2 = dot(b, b);
                let c = b_norm2 - self.trust_region_delta * self.trust_region_delta;
                let disc = 4.0 * a_dot_b * a_dot_b - 4.0 * a_norm2 * c;
                let mut tau = 0.0;
                if disc >= 0.0 && a_norm2 > 0.0 {
                    tau = (-2.0 * a_dot_b + disc.sqrt()) / (2.0 * a_norm2);
                    // TS: `if (tau < 0) tau = 0; if (tau > 1) tau = 1;`.
                    // `f64::clamp` is that exactly (NaN and −0 pass through;
                    // constant bounds, so it cannot panic); `js_clamp` is
                    // not: its `Math.max(-0, 0)` turns −0 into +0.
                    tau = tau.clamp(0.0, 1.0);
                }
                a.iter().zip(b).map(|(v, bi)| bi + tau * v).collect()
            };
            let dx_try: Vec<f64> = dy_try.iter().zip(&self.sx).map(|(v, s)| v * s).collect();
            let (tn, xt, rtrial, threw) = self.evaluate_trial(io, &dx_try);
            let rtrial_scaled: Vec<f64> = rtrial.iter().zip(&self.sr).map(|(v, s)| v / s).collect();
            let model_res = mat_vec(jsc, &dy_try);
            let mut model_norm2 = 0.0;
            for i in 0..n_var {
                let v = self.rscaled[i] + model_res[i];
                model_norm2 += v * v;
            }
            let pred_val = 0.5 * (norm_r2 - model_norm2);
            let nrt = norm2(&rtrial_scaled);
            let ared_val = 0.5 * (norm_r2 - nrt * nrt);
            let mut rho = if pred_val > 0.0 {
                ared_val / pred_val
            } else {
                -1.0
            };
            if !rho.is_finite() {
                rho = -1.0;
            }
            if rho >= 0.1 && !threw {
                if rho > 0.75 && norm2(&dy_try) >= 0.9 * self.trust_region_delta {
                    self.trust_region_delta = js_min(self.trust_region_delta * 2.0, TR_MAX_DELTA);
                }
                return Some((tn, xt, rtrial));
            }
            self.trust_region_delta *= 0.25;
            if self.trust_region_delta < TR_MIN_DELTA {
                break;
            }
        }
        None
    }
}

#[allow(clippy::too_many_lines)]
fn attempt_inner(
    ctx: &mut SolverContext,
    state: &mut StepState,
    options: &mut SolveStepOptions<'_>,
    ov: &AttemptOverrides,
) -> SolverResult<SolveStepResult> {
    let n_int = ctx.n_int;
    let n_branch = ctx.n_branch;
    let max_iterations = ov.max_iterations.unwrap_or(options.max_iterations);
    let dt = options.dt;
    let t = options.t;
    let tol = options.tol;
    let relax = ov.relaxation.unwrap_or(options.relaxation);
    let globalization = match ov.globalization {
        Some(g) => g,
        None => options.globalization,
    };
    let prev_state = options.prev_state;
    let max_outer = ov
        .max_outer
        .or(options.max_outer)
        .unwrap_or(MAX_OUTER_DEFAULT);
    // Lagged closure fluid state (settings.closure_fluid_state = "lagged"):
    // the h correlations read the fluid state of the start of this (sub)step
    // — prev_state, the accepted state the step's storage terms are taken
    // from (the initial state on the first step; the start of the half step
    // under adaptive step-doubling; the same state for every retry tier) —
    // and the CURRENT wall temperature.  Within the step h then depends only
    // on the wall iterate.  h stays frozen inside each inner Newton solve
    // either way (no h derivative enters the Jacobian), so nothing else
    // changes.  Steady solves (no dt / prev_state) are unaffected.
    let lagged = if options.closure_fluid_state == Some(ClosureFluidState::Lagged) && dt.is_some() {
        prev_state
    } else {
        None
    };
    // Extended system: for real-fluid transient single-phase, solve [P, mdot, h]
    // simultaneously.  The 3×3 Jacobian is ill-conditioned in the two-phase dome
    // because density collapses and the FD derivatives become noisy, so we fall
    // back to the segregated (Picard-like) outer loop for dome nodes.
    // Assigned (with h_relax) at the top of every outer iteration for
    // real-fluid transient solves; false otherwise.
    let mut any_node_two_phase = false;
    // The soft convergence below exists for the strong P–T–h coupling of
    // EOS fluids with a dome.  A network whose enthalpy-state fluids are
    // all single-phase fits (`incompCoolant`) settles to the full fluid_tol
    // instead: its Jacobi energy sweep converges geometrically, and the soft
    // bound (10⁴·fluid_tol of h per outer) would otherwise certify a closed
    // loop with a ~1 % energy imbalance.  Networks with a HEOS fluid keep the
    // soft rule, gated in steady solves on the energy closure (below).
    let any_dome_fluid = ctx.node_fluid.iter().any(|f| f.capabilities().two_phase);
    // For steady real-fluid h-updates, full relaxation is stable because the
    // energy balance is linear in h when P/ṁ are frozen.  Under-relaxation was
    // causing 40+ outer iterations to hit the 1e-7 tolerance.  For transient
    // real-fluid solves the value is reassigned at the top of every outer
    // iteration (heavy under-relaxation, 0.1, only while a node is in the
    // two-phase dome) — see the any_two_phase_node refresh in the outer loop
    // below.
    let mut h_relax = 1.0;
    let use_extended_system = ctx.is_real_fluid && dt.is_some();
    let use_coupled_h = use_coupled_h_mode(ctx, dt);
    // Either coupled Newton system running IN TRANSIENT: the real-fluid
    // extended system, or use_coupled_h's now-transient-capable analytic path
    // (a reacting junction's closure row, in particular — see the doc comment
    // at use_coupled_h_mode). Both are large, expensive-per-iteration systems
    // (every node carries an energy column) that a hopeless step can grind on
    // for the full max_iterations/max_outer budget with no other guard: the
    // three grind-detection bails below were written when only the real-fluid
    // extended system could reach this loop with dt defined, so they gated on
    // ctx.isRealFluid/useExtendedSystem specifically. A steady coupled-h solve
    // doesn't need this — a hopeless STEADY solve just returns non-converged
    // once — but a hopeless TRANSIENT step left ungated burns the entire
    // budget every single timestep of a run.
    let transient_coupled_system = use_extended_system || (use_coupled_h && dt.is_some());
    // certify_after_coupling (EXPERIMENTAL, opt-in): when on, the certifying
    // scaled residual is re-measured AFTER the correlation h-map update and
    // wall re-solve of each outer iteration, and the best-outer / hopeless-step
    // bookkeeping tracks that post-coupling value (the pre-coupling inner-Newton
    // residual converges against the PREVIOUS outer's coupling and would
    // falsely certify — the energy-certification finding).  Only meaningful
    // for the extended system (real-fluid transient).
    let check_after_coupling = options.certify_after_coupling && use_extended_system;
    let dof = DofMap::uniform(ctx, use_extended_system, use_coupled_h);
    let n_var = dof.n_var;

    // The coupled h-system reads every node's enthalpy — boundaries included
    // — through state.nodeH; analytic nodes get h = h(P, T) (exact).
    if use_coupled_h {
        if state.node_h.is_none() {
            state.node_h = Some(vec![f64::NAN; ctx.nodes.len()]);
        }
        for i in 0..ctx.nodes.len() {
            let f = &ctx.node_fluid[i];
            if !f.capabilities().enthalpy_state {
                let h = f.enthalpy_pt(state.node_p[i], state.node_t[i])?;
                set_h(state, i, h);
            }
        }
    }

    // ── Warm start: assemble the unknown vector from the current state ─────
    let mut x = vec![0.0; n_var];
    for &node in &ctx.internal_nodes {
        x[dof.pressure_col(node).unwrap()] = state.node_p[node];
    }
    for j in 0..n_branch {
        x[dof.mdot_col(j)] = state.mdots[j];
    }

    // Flow-scaled mass rows (weight fixed for the whole step).
    let mut flow_scale = 0.0;
    for j in 0..n_branch {
        flow_scale = js_max(flow_scale, x[dof.mdot_col(j)].abs());
    }
    let mass_row_weight = if flow_scale >= MASS_ROW_REF_FLOW {
        1.0
    } else {
        js_min(
            MASS_ROW_WEIGHT_MAX,
            MASS_ROW_REF_FLOW / js_max(flow_scale, MASS_ROW_REF_FLOW / MASS_ROW_WEIGHT_MAX),
        )
    };
    // Rows whose residual is a mass flow: every nodal mass balance, plus the
    // branch rows that impose ṁ directly (flow sources, cavitating venturis).
    let row_weight: Option<Vec<f64>> = if mass_row_weight == 1.0 {
        None
    } else {
        let mut w: Vec<f64> = (0..n_var)
            .map(|i| {
                if dof.kind_of(i) == DofKind::P {
                    mass_row_weight
                } else {
                    1.0
                }
            })
            .collect();
        for j in 0..n_branch {
            if matches!(
                ctx.branches[j].closure,
                MomentumClosure::FlowSource | MomentumClosure::CavitatingVenturi
            ) {
                w[dof.mdot_col(j)] = mass_row_weight;
            }
        }
        Some(w)
    };

    if use_coupled_h {
        for &node in &dof.energy_nodes {
            let f = &ctx.node_fluid[node];
            let (_, ch) = clamp_to_valid_ph_for(
                &**f,
                x[dof.pressure_col(node).unwrap()],
                state.h(node).unwrap_or(f64::NAN),
            );
            x[dof.energy_col(node).unwrap()] = ch;
        }
    }
    if use_extended_system {
        // Explicit enthalpy predictor for each internal node: keep the
        // previous enthalpy plus the Pv work term, and let Newton correct it.
        // For high-pressure real fluids h and u differ significantly
        // (h = u + P/ρ), so using RHS/m_prev (= u) as the h guess would place
        // the initial iterate far from the physical solution.
        for &node in &dof.energy_nodes {
            let n = &ctx.nodes[node];
            let fluid = &ctx.node_fluid[node];
            let (h_prev, p_prev) = match prev_state {
                Some(p) => (p.h(node).unwrap_or(f64::NAN), p.node_p[node]),
                None => (state.h(node).unwrap_or(f64::NAN), state.node_p[node]),
            };
            let ph_prev = safe_state_ph(&**fluid, p_prev, h_prev)?;
            let m_prev = ph_prev.rho * n.volume;
            let u_prev = safe_internal_energy_ph(&**fluid, p_prev, h_prev)?;
            let q = ctx.heat_input_of_node(node);
            let dt_local = dt.unwrap_or(0.0);
            let rhs = m_prev * u_prev + dt_local * q;
            let h_guess = rhs / m_prev + p_prev / ph_prev.rho;
            let (_, ch) =
                clamp_to_valid_ph_for(&**fluid, x[dof.pressure_col(node).unwrap()], h_guess);
            x[dof.energy_col(node).unwrap()] = ch;
        }
        // For the extended system we keep the previous mdot as the warm-start
        // rather than overwriting it with the mass-balance predictor.  The
        // mass-balance predictor can set mdot→0 for orifices (where the flow is
        // driven by ΔP, not by density changes), making the 3×3 Jacobian singular
        // at mdot=0 because d(dP)/dmdot=0 for incompressible orifices.  Keeping
        // the previous iterate avoids this singular start and lets the Newton
        // method correct mdot from the momentum balance directly.
        // (The mdot variables were already initialised from state.mdots at the
        // warm-start above, so no further action is needed here.)
        if let Some(ws) = &ov.energy_warm_start {
            for &(node, h) in ws {
                let Some(col) = dof.energy_col(node) else {
                    continue;
                };
                if dof.energy_kind(node) != EnergyKind::H {
                    continue;
                }
                let (_, ch) = clamp_to_valid_ph_for(
                    &*ctx.node_fluid[node],
                    x[dof.pressure_col(node).unwrap()],
                    h,
                );
                x[col] = ch;
            }
        }
    }

    // The residual evaluator and Jacobian builders for this attempt.
    let h_map0 = compute_conductor_h_map(ctx, state, None, t, lagged)?;
    let mut kernel = {
        let io = KernelIo {
            ctx,
            state,
            prev_state,
        };
        NewtonKernel::new(&io, dt, t, use_extended_system, use_coupled_h, dof, h_map0)?
    };

    let mut start_t = vec![0.0; ctx.nodes.len()];
    for &node in &ctx.internal_nodes {
        start_t[node] = prev_state.map_or(state.node_t[node], |p| p.node_t[node]);
    }

    // Row floors for the CERTIFYING scaled residual: mass rows in kg/s, every
    // other row (momentum in Pa, extended-system energy in W) on the coarse
    // floor.  Deliberately separate from the Newton row scaling sr above —
    // that exists to condition the linear solve and leaves the exact step
    // invariant, whereas this judges whether a step may be called converged.
    let certifying_row_floor = |dof: &DofMap, row: usize| -> f64 {
        if dof.kind_of(row) == DofKind::P {
            CERTIFY_FLOOR_MASS
        } else {
            CERTIFY_FLOOR_POWER
        }
    };

    let mut outer_converged = false;
    let mut final_residual = 1e99;
    let mut total_iter = 0usize;
    let mut newton_iters = 0usize;
    let mut roundoff_floor = f64::INFINITY;
    let floor_test_scaled_norm = |dof: &DofMap, rv: &[f64]| -> f64 {
        let mut acc = 0.0;
        for i in 0..dof.n_var {
            let floor = if dof.kind_of(i) == DofKind::P {
                CERTIFY_FLOOR_MASS / mass_row_weight
            } else {
                CERTIFY_FLOOR_POWER
            };
            let v = rv[i] / floor;
            acc += v * v;
        }
        acc.sqrt()
    };
    // Row-floor-scaled residual norm achieved by the MOST RECENT inner loop.
    // Unlike final_residual (which is only updated when the inner loop meets
    // tol and otherwise stays at the 1e99 sentinel), this always reflects the
    // true convergence of the current iterate on a dimensionless, physically
    // meaningful scale, and it gates the transient real-fluid convergence
    // flag below (residual-certification fix for the chilldown parked-state
    // bug, where steps with ~1e4 W energy residuals were certified as
    // converged).
    let mut last_inner_best_res_scaled = 1e99;
    let mut return_residual = 1e99;
    // Consecutive settled outer iterations without inner-Newton convergence
    // (legacy state-motion stall test, NON-extended paths only — the extended
    // system uses the residual-trend detector at the bottom of the outer
    // loop).  Used to break out instead of grinding to max_outer.
    let mut stalled_outers = 0usize;
    // Hopeless-step detection: best scaled residual seen so far and the outer
    // index it was last improved on (by > 2 %).  A step that cannot converge
    // (e.g. the emergent-venturi no-root discretisation) crawls at < 2 % per
    // outer without ever reaching the convergence bar; break out after a few
    // outers of no improvement instead of burning the full max_outer budget.
    let mut scaled_best_ever = 1e99;
    let mut scaled_best_outer = 0usize;
    // Most-converged outer iterate (scaled residual of the inner Newton's
    // best point).  Restored on a non-converged exit so the returned state is
    // the best discrete solution found, and its scaled value gates the
    // converged flag.
    let mut best_outer_scaled = 1e99;
    let mut best_outer_raw = 1e99;
    let mut best_outer_state: Option<StepState> = None;
    let mut best_outer_pending = false;

    // PTC (pseudo-transient continuation) state for steady real-fluid solves.
    // Adds 1/Δτ directly to each scaled diagonal to regularize stiff/choked-
    // flow cases.  Global Δτ ensures pressure variables (structural zero
    // diagonal, zero residual by mass conservation) grow alongside the
    // momentum variables, rather than staying pinned at the initial small
    // value.  Δτ grows via SER as the residual drops, recovering exact Newton
    // at Δτ → ∞.
    let ptc_active = dt.is_none()
        && ctx.is_real_fluid
        && options.steady_solver.unwrap_or(SteadySolverKind::Ptc) != SteadySolverKind::Direct;
    let ptc_delta_tau0 = 0.05; // 1/Δτ = 20, dominant for weak diagonals
    let ptc_min_tau = 0.005; // hard floor to prevent the freezing death spiral
    let ptc_max_tau = 1e12;
    let ptc_growth_cap = 5.0;
    let ptc_shrink_factor = 0.2;
    let mut ptc_shrinks = 0u32;
    let ptc_max_retries = 5;
    let mut delta_tau = if ptc_active { ptc_delta_tau0 } else { 0.0 };

    let use_trust_region = globalization.unwrap_or(Globalization::TrustRegion)
        == Globalization::TrustRegion
        && ctx.is_real_fluid;

    let mut t_picard_damp: Option<TPicardDamp> = if ctx.kinetic_energy {
        Some(IndexMap::new())
    } else {
        None
    };

    // Steady solves: internal nodes on a compressible-orifice branch.
    let mut orifice_nodes = Vec::new();
    if dt.is_none() {
        for b in &ctx.branches {
            if b.closure != MomentumClosure::Orifice {
                continue;
            }
            for id in [b.from_idx, b.to_idx] {
                if !orifice_nodes.contains(&id) && kernel.dof.pressure_col(id).is_some() {
                    orifice_nodes.push(id);
                }
            }
        }
    }

    // Exact limit-cycle detection (outer_cycle).  Restricted to the
    // configurations whose outer-to-outer carried state is fully captured by
    // snapshot_outer_carry below: the transient real-fluid extended system with
    // no species transport, no reacting junctions (their product-gas swap
    // mutates ctx), no per-outer progress callback (it would be called fewer
    // times) and the default pre-coupling certification bookkeeping.
    let mut cycle_detector = if outer_cycle_short_circuit_enabled()
        && use_extended_system
        && dt.is_some()
        && !ctx.has_species
        && ctx.junctions.is_empty()
        && !check_after_coupling
        && options.on_progress.is_none()
    {
        Some(OuterCycleDetector::new())
    } else {
        None
    };
    let mut outer_records: Vec<OuterRecord> = Vec::new();

    let use_hybrid = options.jacobian.unwrap_or(JacobianKind::Hybrid) == JacobianKind::Hybrid;
    let mut jac: Vec<Vec<f64>> = Vec::new();
    let mut trust_region_delta = 1.0;
    let mut outers_run = 0usize;

    for outer in 0..max_outer {
        outers_run = outer + 1;
        let newton_iters_at_outer_start = newton_iters;
        let last_resort_at_outer_start = if cycle_detector.is_some() {
            get_solver_diagnostics().state_ph_fallback_count.last_resort
        } else {
            0
        };
        let mut inner_stop_assigned = false;
        kernel.invalidate_stag_t_cache();
        if ctx.is_real_fluid && dt.is_some() {
            any_node_two_phase = any_two_phase_node(ctx, state)?;
            h_relax = if any_node_two_phase {
                js_min(relax, 0.1)
            } else {
                1.0
            };
        }

        // ── Inner Newton loop over x = [P, ṁ (, h)] ─────────────────────
        // `best_res_norm` is the RAW ‖R‖₂ (mixed units); `< tol` is only a
        // STOPPING rule.  What certifies a step is the row-floor-scaled norm.
        let mut nw = Newton {
            kernel: &mut kernel,
            relax,
            is_real_fluid: ctx.is_real_fluid,
            kinetic_energy: ctx.kinetic_energy,
            use_extended_system,
            row_weight: row_weight.clone(),
            orifice_nodes: orifice_nodes.clone(),
            x: std::mem::take(&mut x),
            sx: Vec::new(),
            sr: Vec::new(),
            r: Vec::new(),
            rscaled: Vec::new(),
            res_norm: 0.0,
            jscaled: Vec::new(),
            trust_region_delta,
        };
        let io = KernelIo {
            ctx,
            state,
            prev_state,
        };
        // ── Inner Newton loop over x = [P, ṁ (, h)] ─────────────────────────
        //
        // `best_res_norm` is the RAW ‖R‖₂, which sums rows in different units
        // (mass kg/s, momentum Pa, energy W).  It is therefore not a physically
        // meaningful measure of convergence — the momentum and energy rows
        // dominate it by their own magnitudes — and `best_res_norm < tol` is used
        // only as an inner-loop STOPPING rule, where a value that small means
        // every row is small in every unit and stopping is certainly safe.  What
        // certifies a step is the row-floor-scaled norm computed below
        // (`last_inner_best_res_scaled`, floors from certifyingRowFloor); the raw tol
        // is unreachable for stiff real-fluid steps, which is exactly why the
        // scaled bar exists.
        let mut best_res_norm = 1e99;
        let mut best_x = nw.x.clone();
        let mut best_raw_norm = 1e99;
        let mut raw_met_iter: Option<usize> = None;
        let mut accepted_on_raw_norm = false;
        let mut consecutive_no_progress = 0usize;
        let mut best_history: Vec<f64> = Vec::new();
        // Residual at the accepted trial point.  The trial evaluation already
        // computed R(xtrial) and X then BECOMES xtrial, so this is the next
        // iteration's base residual; recomputing it would spend a full residual
        // evaluation (and, for a real fluid, a round of property flashes) per
        // inner iteration on a bit-identical result.  Left None whenever X
        // moves by any route that did not evaluate its residual.
        let mut pending_r: Option<Vec<f64>> = None;

        let mut accept_on_raw = |nw: &mut Newton<'_>,
                                 best_x: &[f64],
                                 best_raw_norm: f64,
                                 iter: usize,
                                 final_residual: &mut f64,
                                 total_iter: &mut usize,
                                 inner_stop_assigned: &mut bool| {
            accepted_on_raw_norm = true;
            *final_residual = best_raw_norm;
            *total_iter = iter;
            *inner_stop_assigned = true;
            nw.x.copy_from_slice(best_x);
        };

        for iter in 0..max_iterations {
            if options.cancelled() {
                break;
            }
            if let Some(pr) = pending_r.take() {
                nw.r = pr;
            } else {
                let mut r = std::mem::take(&mut nw.r);
                if nw.kernel.compute_residual(&io, &nw.x, &mut r).is_err() {
                    // Property failure during NR: revert to best known state
                    if best_res_norm < 1e99 {
                        nw.x.copy_from_slice(&best_x);
                    }
                    nw.r = r;
                    break;
                }
                nw.r = r;
            }
            nw.res_norm = nw.merit_norm(&nw.r);
            if nw.res_norm < best_res_norm {
                best_res_norm = nw.res_norm;
                best_x.copy_from_slice(&nw.x);
                best_raw_norm = if mass_row_weight == 1.0 {
                    nw.res_norm
                } else {
                    norm2(&nw.r)
                };
            }
            if best_res_norm < tol {
                // inner loop converged
                final_residual = best_res_norm;
                total_iter = iter;
                inner_stop_assigned = true;
                nw.x.copy_from_slice(&best_x);
                break;
            }
            // An earlier inner loop of this solve exited on its round-off
            // floor and this one starts no higher: accept without iterating.
            if iter == 0
                && dt.is_some()
                && roundoff_floor.is_finite()
                && nw.res_norm <= roundoff_floor * (1.0 + INNER_REL_IMPROVE_BAR)
                && floor_test_scaled_norm(&nw.kernel.dof, &nw.r) < tol
            {
                break;
            }
            if mass_row_weight != 1.0 && best_raw_norm < tol {
                match raw_met_iter {
                    None => raw_met_iter = Some(iter),
                    Some(m) if iter - m >= MASS_ROW_REFINE_ITERS => {
                        accept_on_raw(
                            &mut nw,
                            &best_x,
                            best_raw_norm,
                            iter,
                            &mut final_residual,
                            &mut total_iter,
                            &mut inner_stop_assigned,
                        );
                        break;
                    }
                    _ => {}
                }
            }
            newton_iters += 1;
            {
                let x_cur = nw.x.clone();
                let r_cur = std::mem::take(&mut nw.r);
                let res = if use_hybrid {
                    nw.kernel
                        .hybrid_jacobian(&io, &x_cur, Some(&r_cur), &mut jac)
                } else {
                    nw.kernel
                        .numerical_jacobian(&io, &x_cur, Some(&r_cur), &mut jac)
                };
                nw.r = r_cur;
                res?;
            }

            // Scaling factors depend on X and R, which are fixed during a single
            // inner-loop iteration.  Compute them once so the PTC retry loop can
            // reuse them with different Jacobians.
            // Column scaling by what the column HOLDS, and row scaling by the
            // conservation law the row expresses — rows share the column layout
            // (mass rows sit opposite P columns, momentum rows opposite ṁ, energy
            // rows opposite the energy block), so one kind lookup serves both.
            let dof = &nw.kernel.dof;
            nw.sx = vec![1.0; n_var];
            nw.sr = vec![1.0; n_var];
            for k in 0..n_var {
                nw.sx[k] = match dof.kind_of(k) {
                    DofKind::P => js_max(js_max(1.0, nw.x[k].abs()), 1e5),
                    DofKind::H => js_max(js_max(1e3, nw.x[k].abs()), 1e6),
                    // Absolute temperature is its own characteristic scale.
                    DofKind::T => js_max(1.0, nw.x[k].abs()),
                    DofKind::Mdot => js_max(js_max(1e-6, nw.x[k].abs()), 0.1),
                };
            }
            for i in 0..n_var {
                nw.sr[i] = match dof.kind_of(i) {
                    // Mass rows [kg/s].
                    DofKind::P => js_max(js_max(1e-6, nw.r[i].abs()), CERTIFY_FLOOR_MASS),
                    // Coupled-compressible energy rows are already divided by the
                    // node's stagnation-enthalpy throughput in the kernel, so they
                    // arrive dimensionless and O(1).  The 1e4 floor the momentum
                    // rows need would flatten them against every other row.
                    DofKind::T => js_max(1.0, nw.r[i].abs()),
                    DofKind::H => {
                        if use_coupled_h {
                            js_max(1.0, nw.r[i].abs())
                        } else {
                            js_max(js_max(1.0, nw.r[i].abs()), CERTIFY_FLOOR_POWER)
                        }
                    }
                    // Momentum rows [Pa].
                    DofKind::Mdot => js_max(js_max(1.0, nw.r[i].abs()), CERTIFY_FLOOR_POWER),
                };
            }
            nw.rscaled = nw.r.iter().zip(&nw.sr).map(|(v, s)| v / s).collect();
            nw.jscaled = jac
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let mut out = vec![0.0; n_var];
                    for k in 0..n_var {
                        out[k] = (row[k] * nw.sx[k]) / nw.sr[i];
                    }
                    out
                })
                .collect();

            let mut step_accepted = false;
            let mut trial_norm = 1e99;
            let mut xtrial = nw.x.clone();

            if !ctx.is_real_fluid || !use_trust_region {
                // Legacy line-search / direct-step path.
                if ptc_active {
                    for ptc_retry in 0..=ptc_max_retries {
                        let use_ptc = ptc_retry > 0;
                        let (dx, _, _) =
                            nw.scale_and_solve(if use_ptc { Some(delta_tau) } else { None });
                        let result = nw.try_step(&io, &dx)?;
                        if result.reduced {
                            trial_norm = result.trial_norm;
                            xtrial = result.xtrial;
                            pending_r = result.rtrial;
                            step_accepted = true;
                            // SER growth after an accepted step.
                            let ratio = nw.res_norm / result.trial_norm;
                            delta_tau = js_min(
                                delta_tau * js_min(ptc_growth_cap, js_max(1.0, ratio)),
                                ptc_max_tau,
                            );
                            break;
                        } else if use_ptc {
                            let new_tau = js_max(delta_tau * ptc_shrink_factor, ptc_min_tau);
                            if new_tau < delta_tau {
                                ptc_shrinks += 1;
                            }
                            delta_tau = new_tau;
                        }
                    }
                } else {
                    let (dx, _, _) = nw.scale_and_solve(None);
                    let result = nw.try_step(&io, &dx)?;
                    if result.threw {
                        // The trial's residual could not be evaluated, so its norm is
                        // unknown.  Accepting it would move X to a point nothing has
                        // measured and record the CURRENT norm as that point's — the
                        // iteration then either grinds on a worse iterate or fails at the
                        // top of the next one and reverts to best_x anyway.  Rejecting
                        // lands on that same best_x one iteration earlier.
                        step_accepted = false;
                    } else {
                        trial_norm = result.trial_norm;
                        xtrial = result.xtrial;
                        pending_r = result.rtrial;
                        step_accepted = true;
                    }
                }
            } else if ptc_active {
                // Trust-region dogleg path (scaled space).
                for ptc_retry in 0..=ptc_max_retries {
                    let use_ptc = ptc_retry > 0;
                    let (_, dy, jsc) =
                        nw.scale_and_solve(if use_ptc { Some(delta_tau) } else { None });
                    let jsc = jsc.unwrap_or_else(|| nw.jscaled.clone());
                    if let Some((tn, xt, rt)) = nw.dogleg_trial(&io, &dy, &jsc) {
                        trial_norm = tn;
                        xtrial = xt;
                        pending_r = Some(rt);
                        step_accepted = true;
                        let ratio = nw.res_norm / trial_norm;
                        delta_tau = js_min(
                            delta_tau * js_min(ptc_growth_cap, js_max(1.0, ratio)),
                            ptc_max_tau,
                        );
                        break;
                    } else if use_ptc {
                        let new_tau = js_max(delta_tau * ptc_shrink_factor, ptc_min_tau);
                        if new_tau < delta_tau {
                            ptc_shrinks += 1;
                        }
                        delta_tau = new_tau;
                    }
                }
            } else {
                // Non-PTC real-fluid path with trust region.
                let (dx, dy, jsc) = nw.scale_and_solve(None);
                let jsc = jsc.unwrap_or_else(|| nw.jscaled.clone());
                if let Some((tn, xt, rt)) = nw.dogleg_trial(&io, &dy, &jsc) {
                    trial_norm = tn;
                    xtrial = xt;
                    pending_r = Some(rt);
                    step_accepted = true;
                } else {
                    // Fallback to the legacy line search; preserve legacy
                    // unconditional acceptance for the non-PTC path.
                    let result = nw.try_step(&io, &dx)?;
                    trial_norm = result.trial_norm;
                    xtrial = result.xtrial;
                    pending_r = result.rtrial;
                    step_accepted = true;
                }
            }

            if step_accepted {
                nw.x.copy_from_slice(&xtrial);
                let mut bail = false;
                if trial_norm < best_res_norm {
                    // Count only SIGNIFICANT improvement as progress: a stuck
                    // iteration can otherwise reset the no-progress counter
                    // forever with ~1e-5-relative crawl steps (the
                    // emergent-venturi no-root grind: 100+ iterations of
                    // 7e-5-relative improvements after the descent is done).
                    // The threshold is far below what a converging Newton
                    // iteration produces (orders of magnitude), and the
                    // still-far-from-the-bar gate below protects
                    // near-converged grinds, so convergence paths are
                    // unaffected.
                    let rel_improve = (best_res_norm - trial_norm) / js_max(best_res_norm, 1e-300);
                    best_res_norm = trial_norm;
                    best_x.copy_from_slice(&nw.x);
                    if mass_row_weight != 1.0 {
                        best_raw_norm = pending_r.as_deref().map_or(1e99, norm2);
                    }
                    if rel_improve > INNER_REL_IMPROVE_BAR {
                        consecutive_no_progress = 0;
                    } else {
                        consecutive_no_progress += 1;
                        bail = true;
                    }
                } else {
                    consecutive_no_progress += 1;
                    bail = true;
                }
                if bail {
                    if transient_coupled_system
                        && consecutive_no_progress >= INNER_NO_PROGRESS_LIMIT
                        && best_res_norm > tol * INNER_BAIL_BAR_FACTOR
                    {
                        break;
                    }
                    // Round-off floor test (§3.2): evaluated only every
                    // INNER_FLOOR_STALL_ITERS no-progress iterations inside
                    // the near-converged band.
                    if dt.is_some()
                        && consecutive_no_progress >= INNER_FLOOR_STALL_ITERS
                        && consecutive_no_progress.is_multiple_of(INNER_FLOOR_STALL_ITERS)
                        && best_res_norm < tol * INNER_BAIL_BAR_FACTOR
                    {
                        let mut rb = Vec::new();
                        if nw.kernel.compute_residual(&io, &best_x, &mut rb).is_ok()
                            && floor_test_scaled_norm(&nw.kernel.dof, &rb) < tol
                        {
                            roundoff_floor = js_min(roundoff_floor, best_res_norm);
                            nw.x.copy_from_slice(&best_x);
                            break;
                        }
                    }
                }
            }
            if !step_accepted {
                // No step reduces the weighted merit: with flow-scaled mass
                // rows that is round-off once the raw norm meets tol.
                if mass_row_weight != 1.0 && best_raw_norm < tol {
                    accept_on_raw(
                        &mut nw,
                        &best_x,
                        best_raw_norm,
                        iter,
                        &mut final_residual,
                        &mut total_iter,
                        &mut inner_stop_assigned,
                    );
                }
                break;
            }
            if best_res_norm < tol {
                // inner loop converged
                final_residual = best_res_norm;
                total_iter = iter;
                inner_stop_assigned = true;
                nw.x.copy_from_slice(&best_x);
                break;
            }
            // Hopeless inner grind: far from convergence and not improving
            // (< 10 % over the last HOPELESS_INNER_WINDOW iterations).
            // Converging Newton sequences descend many orders of magnitude
            // faster than this once they engage, so the break can only fire on
            // steps that are not going to converge this outer — stopping the
            // grind just makes the retry cascade cheaper (it bounds the
            // emergent-venturi no-root case, which otherwise burns the full
            // max_iterations budget per outer).
            //
            // The reference is the best norm from HOPELESS_INNER_WINDOW
            // iterations ago, so the window SLIDES (docs/solver-convergence.md
            // §3.1).  A single anchored mark (the earlier form, captured once at
            // iteration 15) is a 20-iteration window only on its first
            // evaluation: by iteration 100 it compares against 85 iterations of
            // history, and any early descent it recorded keeps excusing an
            // arbitrarily long flat grind afterwards.  At the first evaluation
            // the two forms agree exactly.
            if best_history.len() <= iter {
                best_history.resize(iter + 1, f64::NAN);
            }
            best_history[iter] = best_res_norm;
            if transient_coupled_system
                && iter >= HOPELESS_INNER_MIN_ITER
                && best_res_norm > tol * INNER_BAIL_BAR_FACTOR
                && best_res_norm
                    > HOPELESS_INNER_IMPROVE_FACTOR * best_history[iter - HOPELESS_INNER_WINDOW]
            {
                break;
            }
        }

        // Restore the best-known state so the next inner loop starts from the
        // most promising point.
        if best_res_norm < 1e99 {
            nw.x.copy_from_slice(&best_x);
        }
        return_residual = if accepted_on_raw_norm {
            best_raw_norm
        } else {
            best_res_norm
        };
        // Row-floor-scaled residual norm of the inner loop's best point, for the
        // transient convergence flag below.  Computed FRESH at the
        // restored best_x because best_res_norm can also improve via the
        // accepted-step update inside the inner loop (where the trial's
        // residual vector is not retained), so a cached scaled value can go
        // stale.  One extra residual evaluation per outer iteration (the inner
        // loop performs hundreds).  Coupling settling between Picard outer
        // iterations is governed separately by the maxDeltaT < fluid_tol check.
        if dt.is_some() && best_res_norm < 1e99 {
            let mut rb = Vec::new();
            last_inner_best_res_scaled = match nw.kernel.compute_residual(&io, &nw.x, &mut rb) {
                Ok(()) => {
                    let mut acc = 0.0;
                    for i in 0..n_var {
                        let v = rb[i] / certifying_row_floor(&nw.kernel.dof, i);
                        acc += v * v;
                    }
                    acc.sqrt()
                }
                Err(_) => 1e99,
            };
        } else {
            last_inner_best_res_scaled = return_residual;
        }
        trust_region_delta = nw.trust_region_delta;
        x = std::mem::take(&mut nw.x);
        drop(nw);

        if !check_after_coupling {
            if last_inner_best_res_scaled < scaled_best_ever * OUTER_PROGRESS_IMPROVE_FACTOR {
                scaled_best_ever = last_inner_best_res_scaled;
                scaled_best_outer = outer;
            }
            if last_inner_best_res_scaled < best_outer_scaled {
                best_outer_scaled = last_inner_best_res_scaled;
                best_outer_raw = return_residual;
                // Snapshot AFTER the sync + wall solve below.
                best_outer_pending = true;
            }
        }

        // ── Outer state sync: publish the inner Newton's solution and update
        //    everything solved segregatedly ──
        let old_t: Vec<f64> = state.node_t.clone();
        let mut max_delta_fluid_t = 0.0;
        let mut max_delta_fluid_h = 0.0;
        for i in 0..n_int {
            let node = ctx.internal_nodes[i];
            let p_curr = x[kernel.dof.pressure_col(node).unwrap()];
            if use_coupled_h || use_extended_system {
                // h was solved in the inner Newton — publish it directly.
                let h_curr = x[kernel.dof.energy_col(node).unwrap()];
                if ctx.node_fluid[node].capabilities().enthalpy_state {
                    max_delta_fluid_h = js_max(
                        max_delta_fluid_h,
                        sync_extended_node(ctx, state, node, p_curr, h_curr)?,
                    );
                } else {
                    set_h(state, node, h_curr);
                    let ph = ctx.node_fluid[node].state_ph(p_curr, h_curr)?;
                    max_delta_fluid_t = js_max(max_delta_fluid_t, (ph.t - old_t[node]).abs());
                    state.node_t[node] = ph.t;
                    state.node_rho[node] = ph.rho;
                    state.node_mu[node] = ph.mu;
                }
            } else if ctx.node_fluid[node].capabilities().enthalpy_state {
                max_delta_fluid_h = js_max(
                    max_delta_fluid_h,
                    update_segregated_real_fluid_node(
                        ctx,
                        state,
                        &x,
                        &kernel.conductor_h_map,
                        node,
                        p_curr,
                        h_relax,
                        dt,
                        prev_state,
                    )?,
                );
            } else {
                max_delta_fluid_t = js_max(
                    max_delta_fluid_t,
                    update_legacy_node(
                        ctx,
                        state,
                        &x,
                        &kernel.conductor_h_map,
                        node,
                        p_curr,
                        start_t[node],
                        old_t[node],
                        dt,
                        prev_state,
                        t_picard_damp.as_mut(),
                    )?,
                );
            }
        }

        update_species_transport(ctx, state, &x, dt, prev_state);

        for i in 0..n_int {
            state.node_p[ctx.internal_nodes[i]] = x[i];
        }

        // ── Reacting-junction product-gas property lag (Picard) ─────────────
        // T0 itself is coupled inside the Newton residual (kernel.ts); only the
        // weakly-sensitive property closure (R, γ, μ, cp) of each junction's
        // product continuum is refreshed here, from the model at the
        // just-published (Pc, per-role ṁ).  The swap goes through the LIVE
        // named-fluid map backing fluidAssignment, so the property refresh
        // below and the next inner Newton read the updated gas.  The largest
        // relative parameter change gates certification (settle criterion).
        let mut max_junction_param_delta = 0.0;
        let mut swapped: Vec<String> = Vec::new();
        if !ctx.junctions.is_empty() && ctx.has_named_fluids {
            let mut swaps: Vec<(String, IdealGas)> = Vec::new();
            for jn in &ctx.junctions {
                let mut by_role = IndexMap::new();
                for (role, idxs) in &jn.role_branches {
                    let mut sum = 0.0;
                    for &jb in idxs {
                        sum += x[n_int + jb].abs();
                    }
                    by_role.insert(role.clone(), sum);
                }
                let pc = state.node_p[jn.node_idx];
                let gas = jn
                    .model
                    .evaluate(pc, &by_role)
                    .map_err(|e| SolverError::msg(e.to_string()))?
                    .gas;
                let Some(current) = named_model(ctx, &jn.product_fluid_name) else {
                    continue;
                };
                let Some(ig) = current.as_any().downcast_ref::<IdealGas>() else {
                    continue; // validated upstream
                };
                let rel = |next: f64, prev: f64| (next - prev).abs() / js_max(prev.abs(), 1e-12);
                let delta = js_max(
                    js_max(rel(gas.r, ig.r), rel(gas.gamma, ig.gamma)),
                    js_max(rel(gas.mu, ig.mu), rel(gas.cp, ig.cp(pc, gas.t0)?)),
                );
                max_junction_param_delta = js_max(max_junction_param_delta, delta);
                if delta > 0.0 {
                    swaps.push((
                        jn.product_fluid_name.clone(),
                        IdealGas::new(gas.r, gas.gamma, gas.mu, gas.cp),
                    ));
                }
            }
            for (name, next) in swaps {
                ctx.fluid_assignment.set_named(&name, Arc::new(next));
                swapped.push(name);
            }
            if !swapped.is_empty() {
                ctx.refresh_fluid_tables();
            }
        }

        refresh_node_properties(ctx, state)?;
        // A product-fluid swap re-interprets h = cp·T.  refresh_node_properties
        // above re-derived state.node_h from the (continuous) temperature under
        // the NEW cp; the inner Newton's persistent unknown vector must follow,
        // or the next outer warm-starts from enthalpies that decode to
        // (cp_old/cp_new)-scaled temperatures and can strand the Newton.
        if !swapped.is_empty() && use_coupled_h {
            for &node in &kernel.dof.energy_nodes {
                let named = ctx.nodes[node].config.fluid.as_deref();
                if named.is_some_and(|n| swapped.iter().any(|s| s == n)) {
                    x[kernel.dof.energy_col(node).unwrap()] = state.h(node).unwrap_or(f64::NAN);
                }
            }
        }
        state.mdots[..n_branch].copy_from_slice(&x[n_int..n_int + n_branch]);
        kernel.invalidate_stag_t_cache();

        // Recompute correlation-based h after the state update, then solve the
        // thermal subsystem.
        kernel.conductor_h_map =
            compute_conductor_h_map(ctx, state, Some(&kernel.conductor_h_map), t, lagged)?;
        let mut max_delta_solid_t = 0.0;
        if ctx.n_solid > 0 {
            let res = solve_thermal_subsystem(
                ctx,
                state,
                ThermalOptions { dt, prev_state, t },
                tol,
                Some(&kernel.conductor_h_map),
            )?;
            max_delta_solid_t = res.max_delta_t;
        }

        // certify_after_coupling (opt-in): re-measure the scaled residual at the
        // POST-wall-solve / POST-h-map state.  X still holds the inner Newton's
        // best point; state.solid_t and kernel.conductor_h_map now reflect this
        // outer's coupling, so compute_residual(X) measures the residual at the
        // actual candidate-certified state.  This replaces the pre-coupling
        // metric for certification, best-outer tracking, and hopeless-step
        // detection (the pre-coupling value converges against the previous
        // outer's coupling and would falsely certify — the certification-lag
        // finding).
        if check_after_coupling {
            let io = KernelIo {
                ctx,
                state,
                prev_state,
            };
            let mut rc = Vec::new();
            match kernel.compute_residual(&io, &x, &mut rc) {
                Ok(()) => {
                    let mut raw = 0.0;
                    let mut acc = 0.0;
                    for i in 0..n_var {
                        raw += rc[i] * rc[i];
                        let v = rc[i] / certifying_row_floor(&kernel.dof, i);
                        acc += v * v;
                    }
                    return_residual = raw.sqrt();
                    last_inner_best_res_scaled = acc.sqrt();
                }
                Err(_) => {
                    last_inner_best_res_scaled = 1e99;
                    return_residual = 1e99;
                }
            }
            if last_inner_best_res_scaled < scaled_best_ever * OUTER_PROGRESS_IMPROVE_FACTOR {
                scaled_best_ever = last_inner_best_res_scaled;
                scaled_best_outer = outer;
            }
            if last_inner_best_res_scaled < best_outer_scaled {
                best_outer_scaled = last_inner_best_res_scaled;
                best_outer_raw = return_residual;
                best_outer_pending = true;
            }
        }

        if best_outer_pending {
            best_outer_pending = false;
            best_outer_state = Some(state.clone());
        }

        // ── Convergence certification and stall detection ────────────────────
        // The two per-node energy deltas live in different units (Δh in J/kg,
        // ΔT in K) and are judged against ONE fluid_tol below.  In a real-fluid
        // network fluid_tol is tol·1e7 (h-scale) and in an analytic network
        // tol·1e3 (T-scale) — a 1e4 J·kg⁻¹·K⁻¹ factor, cp-magnitude, so mapping
        // ΔT through it preserves BOTH historical bars exactly: pure networks
        // see one term and the identical test, mixed networks require each
        // class to meet its own bar.
        let max_delta_fluid = if ctx.is_real_fluid {
            js_max(max_delta_fluid_h, max_delta_fluid_t * T_TO_H_SCALE)
        } else {
            max_delta_fluid_t
        };
        let max_delta_t = js_max(max_delta_fluid, max_delta_solid_t);

        if std::env::var_os("FN_DEBUG_OUTER").is_some() {
            eprintln!(
                "[outer {outer}] res={return_residual:e} maxDeltaT={max_delta_t:e} jnParamDelta={max_junction_param_delta:e} newton={newton_iters}"
            );
        }
        if let Some(cb) = options.on_progress.as_mut() {
            cb(ctx, state, outer, return_residual);
        }
        if options.should_abort() {
            return Ok(SolveStepResult {
                converged: outer_converged,
                iterations: total_iter,
                newton_iterations: newton_iters,
                outer_iterations: outers_run,
                residual: return_residual,
                residual_scaled: Some(last_inner_best_res_scaled),
                aborted: true,
                ..Default::default()
            });
        }

        let fluid_tol = if any_node_two_phase {
            tol * SETTLE_FACTOR_TWO_PHASE
        } else if ctx.is_real_fluid {
            tol * SETTLE_FACTOR_REAL
        } else {
            tol * SETTLE_FACTOR_ANALYTIC
        };
        // Every TRANSIENT step, whatever the EOS, certifies on the row-floor
        // scaled residual of its best inner iterate: scaled norm < tol*1e3,
        // the scaled-norm analogue of the state-settling fluid_tol used
        // below.  The raw-norm tol is unreachable for stiff steps (it would
        // require sub-µW energy residuals), which is why the legacy code
        // bypassed the residual check for transient entirely — and thereby
        // hid the subcooled-chilldown parked-state bug, where a stalled inner
        // Newton with ~2.5e4 W of energy imbalance (scaled norm ~1.3) was
        // certified as converged.  Genuinely converged steps sit at the
        // FD-Newton noise floor (scaled ~1e-5…1e-4, i.e. ~1 W energy
        // imbalance); stalled steps sit at scaled ~0.1…10 — a ~1000×
        // separation, so the bar is robust to its exact placement.
        // Non-real-fluid transients kept the bypass for a while longer on the
        // argument that a small dt keeps the state near the previous
        // solution; that argument bounds the ERROR of an unconverged step,
        // not the claim that it converged, so it too now certifies on the
        // scaled residual.  Steady solves (dt = None) insist on the raw tol,
        // to avoid garbage temperature updates from unconverged
        // mass/momentum residuals.
        let inner_converged = if dt.is_some() {
            last_inner_best_res_scaled < tol * CERTIFY_SCALED_BAR_FACTOR
        } else if ctx.is_real_fluid {
            final_residual < tol
        } else {
            // Legacy steady: judge by the CURRENT outer's inner residual, not
            // the sticky final_residual — an inner loop that converged at an
            // early outer iteration must not certify a later outer whose
            // Newton drifted (observed as a certified supersonic "shock
            // train" in the compressible duct validation).
            return_residual < tol
        };
        // Reacting junctions: the product-gas property lag must have settled
        // — a residual measured against properties that materially moved
        // this outer iteration must not certify (see
        // JUNCTION_PARAM_SETTLE_REL).
        let junctions_settled = max_junction_param_delta < JUNCTION_PARAM_SETTLE_REL;
        if max_delta_t < fluid_tol && inner_converged && junctions_settled {
            outer_converged = true;
            break;
        }
        // ── Outer-loop non-convergence detection ────────────────────────
        // Extended system (transient real-fluid): judge by the RESIDUAL TREND
        // of the certifying scaled residual, never by state motion.
        // Rationale (measured, docs/solver-convergence.md): near the
        // saturated-liquid dome edge a converging coupled Picard iteration
        // legitimately moves the state by less than fluid_tol per outer while
        // the residual descends geometrically (~0.83/outer, no floor,
        // certifying around outer ~19–25 on the subcooled-chilldown trailing
        // steps); the legacy state-motion stall test killed those at outer
        // ~9–25, ~0.5 kW short of the bar, and the 5-outer hopeless rule
        // killed the converging t = 90 s step mid-bump.
        //
        // The detector has ONE trigger, above-bar only: the best certifying
        // scaled residual has not improved by > 2 % for
        // OUTER_PROGRESS_PATIENCE outer iterations (scaled_best_outer records
        // the last material improvement).  Any descent faster than ~2 % per
        // 14 outers resets the clock every window and is never cut off — the
        // iteration grinds as long as it is converging.  A flat no-root grind
        // trips it; a limit cycle trips it ~14 outers after its envelope
        // minimum is first visited (a cycle's minimum never improves
        // afterwards — envelope stagnation IS the cycle signature).
        // Iteration caps are unchanged.  Non-extended paths keep the legacy
        // state-motion stall test.
        if use_extended_system {
            if last_inner_best_res_scaled > tol * CERTIFY_SCALED_BAR_FACTOR
                && outer - scaled_best_outer >= OUTER_PROGRESS_PATIENCE
            {
                outer_converged = false;
                break;
            }
        } else if max_delta_t < fluid_tol && junctions_settled {
            // Legacy stalled-step test (non-extended paths): the state
            // stopped moving but the inner Newton did not meet tolerance.  A
            // still-moving junction property lag is NOT a stall — the
            // properties keep the residual moving, so let the iteration
            // continue.
            stalled_outers += 1;
            if stalled_outers >= 3 {
                outer_converged = false;
                break;
            }
        } else {
            stalled_outers = 0;
        }
        // Soft convergence for real-fluid single-phase: if the inner loop is
        // well-converged and the outer loop change is within a reasonable
        // bound, accept it to avoid limit cycles caused by strong P-T-h
        // coupling.  Skip for two-phase where h_relax is already very tight
        // and accuracy matters more.  Uses the CURRENT outer's residual
        // (return_residual), not the sticky final_residual — a residual met
        // at an early outer iteration must not certify a later outer whose
        // inner loop drifted far from convergence.
        //
        // Steady solves additionally require the candidate to CLOSE ITS
        // ENERGY BALANCE (global and every node within
        // ENERGY_CLOSURE_REL_BOUND of the throughput scale; see
        // energy_closure.rs).  The per-outer Δh bar alone does not bound the
        // remaining error of the segregated energy sweep: it converges
        // geometrically (ratio ρ per outer), so its remaining error is
        // ≈ Δh/(1 − ρ), and in a closed real-fluid loop (ρ → 1) the TS rule
        // certified states far from closure (a pumped water loop: 2.2e-3 of
        // its throughput, 0.9 % of its duty, at outer 13; closes to 8.8e-5 at
        // outer 33 under the gate — docs/solver-convergence.md §3.4).  A refused candidate
        // keeps iterating to the strict settle bar or the outer cap, with
        // the usual non-convergence reporting.  Transient steps keep the TS
        // rule (their extended system solves h inside the Newton).
        if ctx.is_real_fluid
            && any_dome_fluid
            && !any_node_two_phase
            && outer >= 5
            && return_residual < tol * 10.0
            && max_delta_t < 10000.0 * fluid_tol
        {
            let closes = match dt {
                Some(_) => true,
                None => steady_energy_closure(ctx, state, &kernel.conductor_h_map, use_coupled_h)
                    .is_ok_and(|c| c.within(ENERGY_CLOSURE_REL_BOUND)),
            };
            if std::env::var_os("FN_DEBUG_OUTER").is_some() {
                eprintln!("[outer {outer}] soft-exit candidate: closes={closes}");
            }
            if closes {
                outer_converged = true;
                break;
            }
        }

        // ── Exact limit-cycle short-circuit (outer_cycle) ────────────────
        if let Some(det) = cycle_detector.as_mut() {
            let rec = OuterRecord {
                newton_iters: (newton_iters - newton_iters_at_outer_start) as u64,
                inner_stop_assigned,
                final_residual,
                total_iter: total_iter as u64,
                return_residual,
                last_inner_best_res_scaled,
                above_bar: !(last_inner_best_res_scaled <= tol * CERTIFY_SCALED_BAR_FACTOR),
                last_resort_delta: get_solver_diagnostics().state_ph_fallback_count.last_resort
                    - last_resort_at_outer_start,
            };
            if outer_records.len() <= outer {
                outer_records.resize(outer + 1, OuterRecord::default());
            }
            outer_records[outer] = rec;
            let snap = snapshot_outer_carry(
                ctx,
                state,
                &x,
                trust_region_delta,
                delta_tau,
                roundoff_floor,
                stalled_outers,
                &kernel.conductor_h_map,
                t_picard_damp.as_ref(),
            );
            if let Some(j) = det.record(outer, snap) {
                // The end-state of `outer` equals that of outer j: outers
                // outer+1, outer+2, … would replay j+1 … outer verbatim until
                // max_outer.  Short-circuit only when that replay provably cannot
                // change the outcome, i.e. when the orbit
                //   • starts at j+1 ≥ 5, so the outer ≥ 5 soft-convergence test has
                //     already been evaluated (and failed) on every orbit member;
                //   • stays at or below the certifying bar throughout, so the
                //     above-bar residual-trend detector (the only outer-index-
                //     dependent exit) can never fire;
                //   • recorded no last-resort property fallback (that global count
                //     is reported per attempt as propertyFallbacks).
                // The convergence test failed on every member, and no member can
                // improve the best-outer bookkeeping again (strict <), so running on
                // would end at max_outer with the state restored from bestOuterState
                // — exactly what the post-loop code below does after this break.
                // Only the per-outer counters of the skipped replay remain; they are
                // accumulated here so the reported values are identical too.
                let period = outer - j;
                let mut replayable = j + 1 >= 5 && best_outer_state.is_some();
                let mut m = j + 1;
                while replayable && m <= outer {
                    let r = &outer_records[m];
                    if r.above_bar || r.last_resort_delta != 0 {
                        replayable = false;
                    }
                    m += 1;
                }
                if replayable {
                    for m in outer + 1..max_outer {
                        let r = outer_records[j + 1 + ((m - j - 1) % period)];
                        newton_iters += r.newton_iters as usize;
                        if r.inner_stop_assigned {
                            final_residual = r.final_residual;
                            total_iter = r.total_iter as usize;
                        }
                        return_residual = r.return_residual;
                        last_inner_best_res_scaled = r.last_inner_best_res_scaled;
                    }
                    record_outer_cycle_short_circuit((max_outer - 1 - outer) as u64);
                    outers_run = max_outer;
                    outer_converged = false;
                    break;
                }
            }
        }
    }

    let hit_outer_cap = !outer_converged && outers_run >= max_outer;

    // Non-converged exit (stalled / hopeless / max_outer): restore the
    // most-converged outer iterate found (its residual is measured against
    // its own final coupling), and judge the converged flag by the same bar.
    // For the limit-cycling dome-edge steps this rescues a fully-converged
    // Picard iterate that the oscillating later outers would have buried;
    // for unsolvable steps (no root within reach) the best iterate
    // is still far above the bar and the flag stays false.
    if !outer_converged && let Some(best) = &best_outer_state {
        state.copy_from(best);
        return_residual = best_outer_raw;
        last_inner_best_res_scaled = best_outer_scaled;
        if dt.is_some() {
            outer_converged = best_outer_scaled < tol * CERTIFY_SCALED_BAR_FACTOR;
        }
    }

    // Operator split: the reaction sub-step runs after the transport solve;
    // its own failure withdraws the certification.
    let chemistry_failed = run_chemistry_sub_step(ctx, state, dt);

    // Reported on every steady result, at the returned state with the
    // solver's last h map (the one its next energy update would use; on a
    // non-converged exit restored from best_outer_state, the map of the last
    // outer).  A property failure leaves it absent rather than failing an
    // otherwise packaged solve.
    let energy_closure = match dt {
        Some(_) => None,
        None => steady_energy_closure(ctx, state, &kernel.conductor_h_map, use_coupled_h).ok(),
    };

    Ok(SolveStepResult {
        converged: outer_converged && chemistry_failed.is_empty(),
        iterations: total_iter,
        newton_iterations: newton_iters,
        outer_iterations: outers_run,
        hit_outer_cap,
        residual: if return_residual < 1e99 {
            return_residual
        } else {
            final_residual
        },
        residual_scaled: Some(last_inner_best_res_scaled),
        aborted: false,
        ptc_delta_tau: ptc_active.then_some(delta_tau),
        ptc_shrinks: ptc_active.then_some(ptc_shrinks),
        chemistry_failed,
        property_fallbacks: 0,
        energy_closure,
    })
}

fn named_model(ctx: &SolverContext, name: &str) -> Option<crate::components::SharedFluid> {
    ctx.fluid_assignment.named(name).cloned()
}

#[allow(clippy::too_many_arguments)]
fn snapshot_outer_carry(
    ctx: &SolverContext,
    state: &StepState,
    x: &[f64],
    trust_region_delta: f64,
    delta_tau: f64,
    roundoff_floor: f64,
    stalled_outers: usize,
    h_map: &HMap,
    damp: Option<&TPicardDamp>,
) -> OuterSnapshot {
    let ids: Vec<&str> = ctx.nodes.iter().map(|n| n.id.as_str()).collect();
    let num_map = |v: &[f64]| -> Vec<(&str, OuterValue<'_>)> {
        ids.iter()
            .zip(v)
            .map(|(k, x)| (*k, OuterValue::Num(*x)))
            .collect()
    };
    let mut b = OuterSnapshotBuilder::new();
    b.array(x)
        .num(trust_region_delta)
        .num(delta_tau)
        .num(roundoff_floor)
        .num(stalled_outers as f64)
        .array(&state.mdots);
    b.map("P", Some(&num_map(&state.node_p)));
    b.map("T", Some(&num_map(&state.node_t)));
    b.map("rho", Some(&num_map(&state.node_rho)));
    b.map("mu", Some(&num_map(&state.node_mu)));
    let h = state.node_h.as_ref().map(|v| num_map(v));
    b.map("h", h.as_deref());
    let q = state.node_quality.as_ref().map(|v| {
        ids.iter()
            .zip(v)
            .map(|(k, q)| (*k, q.map_or(OuterValue::Undefined, OuterValue::Num)))
            .collect::<Vec<_>>()
    });
    b.map("x", q.as_deref());
    let ph = state.node_phase.as_ref().map(|v| {
        ids.iter()
            .zip(v)
            .map(|(k, p)| {
                (
                    *k,
                    p.map_or(OuterValue::Undefined, |p| OuterValue::Str(p.as_str())),
                )
            })
            .collect::<Vec<_>>()
    });
    b.map("phase", ph.as_deref());
    // Species records (empty without species, like the TS empty map).
    let y_recs: Vec<(&str, Vec<(&str, f64)>)> = ids
        .iter()
        .zip(&state.node_y)
        .filter_map(|(k, y)| {
            y.as_ref()
                .map(|y| (*k, y.iter().map(|(s, v)| (s.as_str(), *v)).collect()))
        })
        .collect();
    let y_map: Vec<(&str, OuterValue<'_>)> = y_recs
        .iter()
        .map(|(k, rec)| (*k, OuterValue::Record(rec.as_slice())))
        .collect();
    b.map("Y", Some(&y_map));
    let solid: Vec<(&str, OuterValue<'_>)> = ctx
        .solid_nodes
        .iter()
        .zip(&state.solid_t)
        .map(|(s, t)| (s.id.as_str(), OuterValue::Num(*t)))
        .collect();
    b.map("solidT", Some(&solid));
    let hc: Vec<(&str, OuterValue<'_>)> = ctx
        .conductors
        .iter()
        .zip(h_map)
        .filter_map(|(c, h)| h.map(|h| (c.id.as_str(), OuterValue::Num(h))))
        .collect();
    b.map("hc", Some(&hc));
    if let Some(damp) = damp {
        for (&node, &(l, r)) in damp {
            let tag = format!("damp:{}", ctx.nodes[node].id);
            b.map(
                &tag,
                Some(&[("l", OuterValue::Num(l)), ("r", OuterValue::Num(r))]),
            );
        }
    }
    b.build()
}
