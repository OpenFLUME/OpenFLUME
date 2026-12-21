//! Outer-loop convergence certification and non-convergence detection.
//!
//! After each outer iteration this decides, in this order:
//!   1. certified (state settled AND the inner residual meets the bar),
//!   2. hopeless / stalled (the step is not going to converge),
//!   3. soft convergence (real-fluid single-phase, with an energy-closure gate
//!      in steady solves).
//!
//! The calibration behind each threshold is in docs/solver-convergence.md.

use crate::solver::energy_closure::{ENERGY_CLOSURE_REL_BOUND, steady_energy_closure};
use crate::solver::thermal::WallMismatch;
use crate::solver::types::{SolverContext, StepState};

use super::outer_coupling::JunctionLag;
use super::outer_loop::{OuterExit, OuterLoop};
use super::thresholds::{
    CERTIFY_FLOOR_POWER, CERTIFY_SCALED_BAR_FACTOR, JUNCTION_PARAM_SETTLE_REL,
    OUTER_PROGRESS_PATIENCE, SETTLE_FACTOR_ANALYTIC, SETTLE_FACTOR_REAL, SETTLE_FACTOR_TWO_PHASE,
};

/// Outer iterations that must have run before the soft-convergence rule may
/// fire.
const SOFT_EXIT_MIN_OUTER: usize = 5;
/// Soft convergence needs the current residual below this multiple of `tol`.
const SOFT_EXIT_RESIDUAL_FACTOR: f64 = 10.0;
/// Soft convergence accepts a settling change up to this multiple of
/// `fluid_tol`.
const SOFT_EXIT_SETTLE_FACTOR: f64 = 10000.0;
/// Consecutive settled-but-unconverged outer iterations that declare a legacy
/// step stalled.
const STALLED_OUTERS_LIMIT: usize = 3;

/// The wall-tie mismatch (`thermal::convection_mismatch`) judged in watts
/// on the CERTIFY_FLOOR_POWER scale of a certifying energy row, at
/// `tol`·CERTIFY_SCALED_BAR_FACTOR, so a step is never certified with more
/// wall heat outside a fluid balance than that row's bar allows (the watts
/// decide on large ties: a 90 kW TT-WF step).  A transient step (`transient`)
/// must also pass the same bar as a fraction of each fluid node's tie heat,
/// so the bar scales with the heat the ties carry: a Darr–Hartwig LH₂ wall
/// carries ~1 kW per node, and on the watt bar alone its chilldown times at
/// tol = 1e-5 sit 98 ms from the converged ones instead of 9 ms.  A steady
/// solve keeps the watt bar alone: at the tolerances steady models use the
/// inner residual of a large network sits at its round-off floor above
/// `tol`, the step can only take the soft exit, and the fraction would ask
/// for a settling the inner Newton does not hold (an MRS radiator panel,
/// 16 segments, tol = 3e-10: the fraction falls by half per outer to 1e-6
/// while the inner residual rises from 1.2e-9 to 1.4e-7, and no solve
/// certifies).
pub(super) fn walls_settled(mismatch: WallMismatch, tol: f64, transient: bool) -> bool {
    let bar = tol * CERTIFY_SCALED_BAR_FACTOR;
    mismatch.heat_w / CERTIFY_FLOOR_POWER < bar && (!transient || mismatch.fraction < bar)
}

/// The node mass imbalance of a transient step
/// (`certification::mass_balance_mismatch`), a fraction of the mass moved
/// through the node, judged at `tol`·CERTIFY_SCALED_BAR_FACTOR like the
/// tie-heat fraction of [`walls_settled`].  The certifying scaled residual
/// judges a mass row against CERTIFY_FLOOR_MASS = 0.1 kg/s, so it cannot see
/// a node in a network whose flows are milligrams per second lose none of the
/// mass its branches carry; this bar does.
pub(super) fn masses_settled(mismatch: f64, tol: f64) -> bool {
    mismatch < tol * CERTIFY_SCALED_BAR_FACTOR
}

impl OuterLoop<'_> {
    /// The state-settling bar of this outer iteration: Δh \[J/kg\] (or ΔT \[K\]
    /// mapped through `T_TO_H_SCALE`) must fall below it.
    fn fluid_tol(&self, ctx: &SolverContext) -> f64 {
        let tol = self.cfg.tol;
        if self.any_node_two_phase {
            tol * SETTLE_FACTOR_TWO_PHASE
        } else if ctx.is_real_fluid {
            tol * SETTLE_FACTOR_REAL
        } else {
            tol * SETTLE_FACTOR_ANALYTIC
        }
    }

    /// Does the inner residual of THIS outer iteration meet the certifying
    /// bar?
    ///
    /// Every TRANSIENT step, whatever the EOS, certifies on the row-floor
    /// scaled residual of its best inner iterate: scaled norm < tol*1e3,
    /// the scaled-norm analogue of the state-settling fluid_tol.  The raw-norm
    /// tol is unreachable for stiff steps (it would require sub-µW energy
    /// residuals), which is why the legacy code bypassed the residual check
    /// for transient entirely — and thereby hid the subcooled-chilldown
    /// parked-state bug, where a stalled inner Newton with ~2.5e4 W of energy
    /// imbalance (scaled norm ~1.3) was certified as converged.  Genuinely
    /// converged steps sit at the FD-Newton noise floor (scaled ~1e-5…1e-4,
    /// i.e. ~1 W energy imbalance); stalled steps sit at scaled ~0.1…10 — a
    /// ~1000× separation, so the bar is robust to its exact placement.
    /// Non-real-fluid transients kept the bypass for a while longer on the
    /// argument that a small dt keeps the state near the previous solution;
    /// that argument bounds the ERROR of an unconverged step, not the claim
    /// that it converged, so it too now certifies on the scaled residual.
    /// Steady solves (dt = None) insist on the raw tol, to avoid garbage
    /// temperature updates from unconverged mass/momentum residuals.
    fn inner_residual_meets_bar(&self, ctx: &SolverContext) -> bool {
        let tol = self.cfg.tol;
        if self.cfg.dt.is_some() {
            self.totals.last_inner_best_res_scaled < tol * CERTIFY_SCALED_BAR_FACTOR
        } else if ctx.is_real_fluid {
            self.totals.final_residual < tol
        } else {
            // Legacy steady: judge by the CURRENT outer's inner residual, not
            // the sticky final_residual — an inner loop that converged at an
            // early outer iteration must not certify a later outer whose
            // Newton drifted (observed as a certified supersonic "shock
            // train" in the compressible duct validation).
            self.totals.return_residual < tol
        }
    }

    /// The convergence decision of one outer iteration: `Some(exit)` ends the
    /// outer loop.  `max_delta_t` is the combined state change of this
    /// iteration (see `FluidDeltas::combined`).
    pub(super) fn judge_convergence(
        &mut self,
        ctx: &SolverContext,
        state: &StepState,
        outer: usize,
        max_delta_t: f64,
        lag: &JunctionLag,
    ) -> Option<OuterExit> {
        let fluid_tol = self.fluid_tol(ctx);
        // Reacting junctions: the product-gas property lag must have settled
        // — a residual measured against properties that materially moved
        // this outer iteration must not certify (see
        // JUNCTION_PARAM_SETTLE_REL).
        let junctions_settled = lag.max_param_delta < JUNCTION_PARAM_SETTLE_REL;
        if max_delta_t < fluid_tol
            && self.inner_residual_meets_bar(ctx)
            && junctions_settled
            && self.walls_settled()
            && masses_settled(self.totals.mass_mismatch, self.cfg.tol)
        {
            return Some(OuterExit::Certified);
        }
        if let Some(exit) =
            self.detect_non_convergence(outer, max_delta_t, fluid_tol, junctions_settled)
        {
            return Some(exit);
        }
        if self.soft_converged(ctx, state, outer, max_delta_t, fluid_tol) {
            return Some(OuterExit::SoftConverged);
        }
        None
    }

    /// Do the fluid energy balances of this outer iteration agree with the
    /// conductor heat at the walls just solved?  See [`walls_settled`].
    fn walls_settled(&self) -> bool {
        walls_settled(self.wall_mismatch, self.cfg.tol, self.cfg.dt.is_some())
    }

    /// Outer-loop non-convergence detection.
    ///
    /// Extended system (transient real-fluid): judge by the RESIDUAL TREND of
    /// the certifying scaled residual, never by state motion.  Rationale
    /// (measured, docs/solver-convergence.md): near the saturated-liquid dome
    /// edge a converging coupled Picard iteration legitimately moves the state
    /// by less than fluid_tol per outer while the residual descends
    /// geometrically (~0.83/outer, no floor, certifying around outer ~19–25 on
    /// the subcooled-chilldown trailing steps); the legacy state-motion stall
    /// test killed those at outer ~9–25, ~0.5 kW short of the bar, and the
    /// 5-outer hopeless rule killed the converging t = 90 s step mid-bump.
    ///
    /// The detector has ONE trigger, above-bar only: the best certifying
    /// scaled residual has not improved by > 2 % for OUTER_PROGRESS_PATIENCE
    /// outer iterations (scaled_best_outer records the last material
    /// improvement).  Any descent faster than ~2 % per 14 outers resets the
    /// clock every window and is never cut off — the iteration grinds as long
    /// as it is converging.  A flat no-root grind trips it; a limit cycle trips
    /// it ~14 outers after its envelope minimum is first visited (a cycle's
    /// minimum never improves afterwards — envelope stagnation IS the cycle
    /// signature).  Iteration caps are unchanged.  Non-extended paths keep the
    /// legacy state-motion stall test.
    fn detect_non_convergence(
        &mut self,
        outer: usize,
        max_delta_t: f64,
        fluid_tol: f64,
        junctions_settled: bool,
    ) -> Option<OuterExit> {
        if self.cfg.use_extended_system {
            if self.totals.last_inner_best_res_scaled > self.cfg.tol * CERTIFY_SCALED_BAR_FACTOR
                && outer - self.progress.scaled_best_outer >= OUTER_PROGRESS_PATIENCE
            {
                return Some(OuterExit::ResidualStagnated);
            }
        } else if max_delta_t < fluid_tol && junctions_settled && self.walls_settled() {
            // Legacy stalled-step test (non-extended paths): the state
            // stopped moving but the inner Newton did not meet tolerance.  A
            // still-moving junction property lag or wall is NOT a stall —
            // they keep the residual moving, so let the iteration continue.
            self.stalled_outers += 1;
            if self.stalled_outers >= STALLED_OUTERS_LIMIT {
                return Some(OuterExit::StateStalled);
            }
        } else {
            self.stalled_outers = 0;
        }
        None
    }

    /// Soft convergence for real-fluid single-phase: if the inner loop is
    /// well-converged and the outer loop change is within a reasonable bound,
    /// accept it to avoid limit cycles caused by strong P-T-h coupling.  Skip
    /// for two-phase where h_relax is already very tight and accuracy matters
    /// more.  Uses the CURRENT outer's residual (return_residual), not the
    /// sticky final_residual — a residual met at an early outer iteration must
    /// not certify a later outer whose inner loop drifted far from
    /// convergence.
    ///
    /// Steady solves additionally require the candidate to CLOSE ITS ENERGY
    /// BALANCE (global and every node within ENERGY_CLOSURE_REL_BOUND of the
    /// throughput scale; see energy_closure.rs).  The per-outer Δh bar alone
    /// does not bound the remaining error of the segregated energy sweep: it
    /// converges geometrically (ratio ρ per outer), so its remaining error is ≈
    /// Δh/(1 − ρ), and in a closed real-fluid loop (ρ → 1) the Δh bar alone
    /// certifies states far from closure (a pumped water loop: 2.2e-3 of its
    /// throughput, 0.9 % of its duty, at outer 13; closes to 8.8e-5 at outer 33
    /// under the gate — docs/solver-convergence.md §3.4).  A refused candidate
    /// keeps iterating to the strict settle bar or the outer cap, with the
    /// usual non-convergence reporting.  Transient steps keep the Δh bar alone
    /// (their extended system solves h inside the Newton).
    fn soft_converged(
        &self,
        ctx: &SolverContext,
        state: &StepState,
        outer: usize,
        max_delta_t: f64,
        fluid_tol: f64,
    ) -> bool {
        if !(ctx.is_real_fluid
            && self.cfg.any_dome_fluid
            && !self.any_node_two_phase
            && outer >= SOFT_EXIT_MIN_OUTER
            && self.totals.return_residual < self.cfg.tol * SOFT_EXIT_RESIDUAL_FACTOR
            && max_delta_t < SOFT_EXIT_SETTLE_FACTOR * fluid_tol
            && self.walls_settled()
            && masses_settled(self.totals.mass_mismatch, self.cfg.tol))
        {
            return false;
        }
        let closes = match self.cfg.dt {
            Some(_) => true,
            None => steady_energy_closure(
                ctx,
                state,
                &self.kernel.conductor_h_map,
                self.cfg.use_coupled_h,
            )
            .is_ok_and(|c| c.within(ENERGY_CLOSURE_REL_BOUND)),
        };
        if std::env::var_os("FN_DEBUG_OUTER").is_some() {
            eprintln!("[outer {outer}] soft-exit candidate: closes={closes}");
        }
        closes
    }
}
