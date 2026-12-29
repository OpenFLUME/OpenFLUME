//! The inner Newton loop: solve R(x) = 0 for x = [P, ṁ (, h or T)] with
//! everything the outer loop owns (wall temperatures, species, h-map) frozen.
//!
//! One iteration is: residual → Jacobian → scaling → globalized Newton step
//! (`globalization`) → bookkeeping of the best iterate and the stop tests.
//! The loop returns an [`InnerOutcome`] naming WHY it stopped; the outer loop
//! decides what that means for the step.
//!
//! `best_res_norm` is the RAW ‖R‖₂, which sums rows in different units (mass
//! kg/s, momentum Pa, energy W).  It is therefore not a physically meaningful
//! measure of convergence — the momentum and energy rows dominate it by their
//! own magnitudes — and `best_res_norm < tol` is used only as an inner-loop
//! STOPPING rule, where a value that small means every row is small in every
//! unit and stopping is certainly safe.  What certifies a step is the
//! row-floor-scaled norm (`certification`); the raw tol is unreachable for
//! stiff real-fluid steps, which is exactly why the scaled bar exists.

use crate::js_compat::{js_max, js_min};
use crate::solver::kernel::KernelIo;
use crate::solver::linalg::norm2;
use crate::solver::matrix::Matrix;
use crate::solver::types::SolverResult;

use super::certification::certifying_scaled_norm;
use super::globalization::PseudoTransient;
use super::newton_system::Newton;
use super::options::CancelToken;
use super::thresholds::{
    HOPELESS_INNER_IMPROVE_FACTOR, HOPELESS_INNER_MIN_ITER, HOPELESS_INNER_WINDOW,
    INNER_BAIL_BAR_FACTOR, INNER_FLOOR_STALL_ITERS, INNER_NO_PROGRESS_LIMIT, INNER_REL_IMPROVE_BAR,
    MASS_ROW_REFINE_ITERS, NO_RESIDUAL,
};

/// Settings of the inner loop that stay fixed for the whole attempt.
pub(super) struct InnerSettings<'a> {
    pub(super) tol: f64,
    pub(super) max_iterations: usize,
    /// A transient step (dt defined): enables the round-off floor exits.
    pub(super) transient: bool,
    /// Either coupled system running in transient: enables the grind bail-outs.
    pub(super) transient_coupled_system: bool,
    pub(super) use_hybrid: bool,
    pub(super) use_trust_region: bool,
    /// Flow-scaling weight of the mass rows (1 for ordinary flows).
    pub(super) mass_row_weight: f64,
    /// Cooperative cancellation, checked once per Newton iteration.
    pub(super) cancel: Option<&'a CancelToken>,
}

/// State that carries over from one outer iteration's inner solve to the next.
pub(super) struct InnerCarry {
    /// Jacobian workspace (rebuilt every Newton iteration).
    pub(super) jac: Matrix,
    pub(super) ptc: PseudoTransient,
    /// Smallest raw norm at which an earlier inner solve of this attempt hit
    /// its round-off floor (see [`InnerExit::RoundoffFloor`]); ∞ until then.
    pub(super) roundoff_floor: f64,
    /// Newton iterations (Jacobian evaluations) summed over the attempt.
    pub(super) newton_iters: usize,
    /// Trust-region radius in scaled space.
    pub(super) trust_region_delta: f64,
}

/// Best iterate and no-progress bookkeeping of ONE inner solve.
pub(super) struct InnerProgress {
    /// Smallest merit norm seen at any evaluated point.
    pub(super) res_norm: f64,
    /// The iterate that achieved it.
    pub(super) x: Vec<f64>,
    /// Raw ‖R‖₂ at that iterate (equals `res_norm` unless the mass rows are
    /// flow-weighted).
    pub(super) raw_norm: f64,
    /// Iteration at which the raw norm first met `tol` while the mass rows
    /// were flow-weighted.
    raw_met_iter: Option<usize>,
    /// Consecutive iterations without significant relative improvement.
    consecutive_no_progress: usize,
    /// Best merit norm after each iteration, for the sliding hopeless window.
    history: Vec<f64>,
}

impl InnerProgress {
    pub(super) fn new(x: Vec<f64>) -> Self {
        InnerProgress {
            res_norm: NO_RESIDUAL,
            x,
            raw_norm: NO_RESIDUAL,
            raw_met_iter: None,
            consecutive_no_progress: 0,
            history: Vec::new(),
        }
    }
}

/// Why an inner Newton solve stopped.  The first four with an iteration index
/// "certify" the inner solve (the outer loop records `final_residual` and the
/// iteration count); the others just end it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum InnerExit {
    /// Cooperative cancellation was requested.
    Cancelled,
    /// The residual could not be evaluated at the current iterate (a property
    /// failure); the best known iterate is kept.
    ResidualUnavailable,
    /// The merit norm met `tol`.
    Converged { iteration: usize },
    /// An earlier inner solve of this attempt exited on its round-off floor
    /// and this one starts no higher: accepted without iterating.
    CarriedRoundoffFloor,
    /// Flow-scaled mass rows: the raw norm met `tol` but the weighted merit
    /// cannot get there (round-off) — accepted on the raw (legacy) criterion.
    AcceptedOnRawNorm { iteration: usize },
    /// Transient coupled system, far from the bar: too many consecutive
    /// iterations without significant improvement.
    NoProgress,
    /// Transient: the raw norm sits at its floating-point floor just above
    /// `tol` while the certifying scaled residual is below `tol`.
    RoundoffFloor,
    /// No trial step could be accepted.
    NoAcceptableStep,
    /// Transient coupled system, far from the bar: less than 10 % improvement
    /// over the last `HOPELESS_INNER_WINDOW` iterations.
    HopelessGrind,
    /// `max_iterations` reached.
    IterationLimit,
}

/// What an inner solve found.  The final iterate is in `Newton::x`.
pub(super) struct InnerOutcome {
    pub(super) exit: InnerExit,
    /// Smallest merit norm reached.
    pub(super) best_res_norm: f64,
    /// Raw ‖R‖₂ at that iterate.
    pub(super) best_raw_norm: f64,
}

/// `(final_residual, iterations)` an exit assigns to the attempt's totals.
pub(super) struct InnerStop {
    pub(super) final_residual: f64,
    pub(super) iteration: usize,
}

impl InnerOutcome {
    /// The totals recorded by the exits that certify the inner solve.
    pub(super) fn stop(&self) -> Option<InnerStop> {
        match self.exit {
            InnerExit::Converged { iteration } => Some(InnerStop {
                final_residual: self.best_res_norm,
                iteration,
            }),
            InnerExit::AcceptedOnRawNorm { iteration } => Some(InnerStop {
                final_residual: self.best_raw_norm,
                iteration,
            }),
            _ => None,
        }
    }

    /// The residual reported for this outer iteration.
    pub(super) fn return_residual(&self) -> f64 {
        match self.exit {
            InnerExit::AcceptedOnRawNorm { .. } => self.best_raw_norm,
            _ => self.best_res_norm,
        }
    }
}

impl Newton<'_> {
    /// Run the inner loop to one of its exits, then leave the best iterate in
    /// `self.x` so the next inner loop starts from the most promising point.
    ///
    /// The warm start of a transient step is the previous step's state: its
    /// flows ran for a step while its node masses stayed where they were, so
    /// it breaks every node mass balance by ṁ·Δt.  Its merit norm, which
    /// sums mass rows in kg/s with momentum rows in Pa and energy rows in W,
    /// barely sees that imbalance, and a step whose Newton cannot lower the
    /// norm (no descent near a zero-flow singularity of the Jacobian) kept
    /// the warm start as its best iterate and published the previous state
    /// as its own (issue #95).  The warm start is therefore the best iterate
    /// only when it already meets the stopping rule; otherwise the best
    /// iterate is the best point the Newton steps reached.
    pub(super) fn solve(
        &mut self,
        io: &KernelIo<'_>,
        settings: &InnerSettings<'_>,
        carry: &mut InnerCarry,
    ) -> SolverResult<InnerOutcome> {
        let exit = self.iterate(io, settings, carry)?;
        if self.best.res_norm < NO_RESIDUAL {
            self.x.copy_from_slice(&self.best.x);
        }
        Ok(InnerOutcome {
            exit,
            best_res_norm: self.best.res_norm,
            best_raw_norm: self.best.raw_norm,
        })
    }

    /// The Newton iterations.  Every exit leaves it to `solve` to restore the
    /// best iterate.
    fn iterate(
        &mut self,
        io: &KernelIo<'_>,
        s: &InnerSettings<'_>,
        carry: &mut InnerCarry,
    ) -> SolverResult<InnerExit> {
        for iter in 0..s.max_iterations {
            if s.cancel.is_some_and(CancelToken::is_cancelled) {
                return Ok(InnerExit::Cancelled);
            }
            if !self.load_base_residual(io) {
                return Ok(InnerExit::ResidualUnavailable);
            }
            self.res_norm = self.merit_norm(&self.r);
            if !(iter == 0 && self.starts_at_warm_start && !self.meets_stopping_rule(s)) {
                self.note_base_iterate(s.mass_row_weight);
            }
            if self.best.res_norm < s.tol {
                return Ok(InnerExit::Converged { iteration: iter });
            }
            // An earlier inner loop of this solve exited on its round-off
            // floor and this one starts no higher: accept without iterating.
            if iter == 0
                && s.transient
                && carry.roundoff_floor.is_finite()
                && self.res_norm <= carry.roundoff_floor * (1.0 + INNER_REL_IMPROVE_BAR)
                && certifying_scaled_norm(&self.kernel.dof, &self.r, s.mass_row_weight) < s.tol
            {
                return Ok(InnerExit::CarriedRoundoffFloor);
            }
            if s.mass_row_weight != 1.0 && self.best.raw_norm < s.tol {
                match self.best.raw_met_iter {
                    None => self.best.raw_met_iter = Some(iter),
                    Some(m) if iter - m >= MASS_ROW_REFINE_ITERS => {
                        return Ok(InnerExit::AcceptedOnRawNorm { iteration: iter });
                    }
                    _ => {}
                }
            }
            carry.newton_iters += 1;
            if s.use_hybrid {
                self.kernel
                    .hybrid_jacobian(io, &self.x, Some(&self.r), &mut carry.jac)?;
            } else {
                self.kernel
                    .numerical_jacobian(io, &self.x, Some(&self.r), &mut carry.jac)?;
            }
            self.scale_system(&carry.jac);

            let Some(step) = self.globalized_step(io, s.use_trust_region, &mut carry.ptc)? else {
                // No step reduces the weighted merit: with flow-scaled mass
                // rows that is round-off once the raw norm meets tol.
                if s.mass_row_weight != 1.0 && self.best.raw_norm < s.tol {
                    return Ok(InnerExit::AcceptedOnRawNorm { iteration: iter });
                }
                return Ok(InnerExit::NoAcceptableStep);
            };
            self.x.copy_from_slice(&step.x_trial);
            self.pending_r = step.r_trial;
            if self.note_accepted_step(step.trial_norm, s.mass_row_weight)
                && let Some(exit) = self.stalled_exit(io, s, carry)?
            {
                return Ok(exit);
            }
            if self.best.res_norm < s.tol {
                return Ok(InnerExit::Converged { iteration: iter });
            }
            if self.hopeless_grind(iter, s) {
                return Ok(InnerExit::HopelessGrind);
            }
        }
        Ok(InnerExit::IterationLimit)
    }

    /// Make `self.r` the residual at the current iterate: the one the last
    /// accepted trial already computed, or a fresh evaluation.  False (with
    /// the best known iterate restored) when the evaluation fails — a
    /// property failure during Newton.
    fn load_base_residual(&mut self, io: &KernelIo<'_>) -> bool {
        if let Some(pr) = self.pending_r.take() {
            self.r = pr;
            return true;
        }
        let mut r = std::mem::take(&mut self.r);
        let ok = self.kernel.compute_residual(io, &self.x, &mut r).is_ok();
        if !ok && self.best.res_norm < NO_RESIDUAL {
            self.x.copy_from_slice(&self.best.x);
        }
        self.r = r;
        ok
    }

    /// Does the current iterate already meet the inner stopping rule, on the
    /// merit norm or (flow-weighted mass rows) on the raw norm?
    fn meets_stopping_rule(&self, s: &InnerSettings<'_>) -> bool {
        self.res_norm < s.tol || (s.mass_row_weight != 1.0 && norm2(&self.r) < s.tol)
    }

    /// Record the current iterate as the best one if its merit norm is the
    /// smallest seen.
    fn note_base_iterate(&mut self, mass_row_weight: f64) {
        if self.res_norm < self.best.res_norm {
            self.best.res_norm = self.res_norm;
            self.best.x.copy_from_slice(&self.x);
            self.best.raw_norm = if mass_row_weight == 1.0 {
                self.res_norm
            } else {
                norm2(&self.r)
            };
        }
    }

    /// Bookkeeping for an accepted trial point (already copied into `self.x`).
    /// Returns true when the iteration made no significant progress ("bail"
    /// candidate for the stall tests).
    ///
    /// Count only SIGNIFICANT improvement as progress: a stuck iteration can
    /// otherwise reset the no-progress counter forever with ~1e-5-relative
    /// crawl steps (the emergent-venturi no-root grind: 100+ iterations of
    /// 7e-5-relative improvements after the descent is done).  The threshold is
    /// far below what a converging Newton iteration produces (orders of
    /// magnitude), and the still-far-from-the-bar gate of the bail-outs
    /// protects near-converged grinds, so convergence paths are unaffected.
    fn note_accepted_step(&mut self, trial_norm: f64, mass_row_weight: f64) -> bool {
        let best = &mut self.best;
        if trial_norm < best.res_norm {
            let rel_improve = (best.res_norm - trial_norm) / js_max(best.res_norm, 1e-300);
            best.res_norm = trial_norm;
            best.x.copy_from_slice(&self.x);
            if mass_row_weight != 1.0 {
                best.raw_norm = self.pending_r.as_deref().map_or(NO_RESIDUAL, norm2);
            }
            if rel_improve > INNER_REL_IMPROVE_BAR {
                best.consecutive_no_progress = 0;
                false
            } else {
                best.consecutive_no_progress += 1;
                true
            }
        } else {
            best.consecutive_no_progress += 1;
            true
        }
    }

    /// Stall exits, evaluated after an iteration without significant progress
    /// (transient coupled systems only, bar the round-off floor test which is
    /// for any transient).
    fn stalled_exit(
        &mut self,
        io: &KernelIo<'_>,
        s: &InnerSettings<'_>,
        carry: &mut InnerCarry,
    ) -> SolverResult<Option<InnerExit>> {
        let no_progress = self.best.consecutive_no_progress;
        if s.transient_coupled_system
            && no_progress >= INNER_NO_PROGRESS_LIMIT
            && self.best.res_norm > s.tol * INNER_BAIL_BAR_FACTOR
        {
            return Ok(Some(InnerExit::NoProgress));
        }
        // Round-off floor test (docs/solver-convergence.md §3.2): evaluated
        // only every INNER_FLOOR_STALL_ITERS no-progress iterations inside the
        // near-converged band.
        if s.transient
            && no_progress >= INNER_FLOOR_STALL_ITERS
            && no_progress.is_multiple_of(INNER_FLOOR_STALL_ITERS)
            && self.best.res_norm < s.tol * INNER_BAIL_BAR_FACTOR
        {
            let mut rb = Vec::new();
            if self
                .kernel
                .compute_residual(io, &self.best.x, &mut rb)
                .is_ok()
                && certifying_scaled_norm(&self.kernel.dof, &rb, s.mass_row_weight) < s.tol
            {
                carry.roundoff_floor = js_min(carry.roundoff_floor, self.best.res_norm);
                return Ok(Some(InnerExit::RoundoffFloor));
            }
        }
        Ok(None)
    }

    /// Hopeless inner grind: far from convergence and not improving
    /// (< 10 % over the last HOPELESS_INNER_WINDOW iterations).  Converging
    /// Newton sequences descend many orders of magnitude faster than this once
    /// they engage, so the break can only fire on steps that are not going to
    /// converge this outer — stopping the grind just makes the retry cascade
    /// cheaper (it bounds the emergent-venturi no-root case, which otherwise
    /// burns the full max_iterations budget per outer).
    ///
    /// The reference is the best norm from HOPELESS_INNER_WINDOW iterations
    /// ago, so the window SLIDES (docs/solver-convergence.md §3.1).  A single
    /// anchored mark (the earlier form, captured once at iteration 15) is a
    /// 20-iteration window only on its first evaluation: by iteration 100 it
    /// compares against 85 iterations of history, and any early descent it
    /// recorded keeps excusing an arbitrarily long flat grind afterwards.  At
    /// the first evaluation the two forms agree exactly.
    fn hopeless_grind(&mut self, iter: usize, s: &InnerSettings<'_>) -> bool {
        let best = &mut self.best;
        if best.history.len() <= iter {
            best.history.resize(iter + 1, f64::NAN);
        }
        best.history[iter] = best.res_norm;
        s.transient_coupled_system
            && iter >= HOPELESS_INNER_MIN_ITER
            && best.res_norm > s.tol * INNER_BAIL_BAR_FACTOR
            && best.res_norm
                > HOPELESS_INNER_IMPROVE_FACTOR * best.history[iter - HOPELESS_INNER_WINDOW]
    }
}
