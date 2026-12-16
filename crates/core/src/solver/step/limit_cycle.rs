//! Exact limit-cycle detection (`outer_cycle`) for the outer loop.
//!
//! A transient real-fluid step can fall into an exact limit cycle of the outer
//! Picard iteration: the state handed from one outer iteration to the next is
//! bit-identical to that of an earlier outer, so the remaining iterations
//! would replay the same orbit until `max_outer`.  When that replay provably
//! cannot change the outcome, the loop stops and the per-outer counters of the
//! skipped replay are accumulated arithmetically, so the reported values are
//! identical to a full grind.

use crate::perf::record_outer_cycle_short_circuit;
use crate::solver::conductor_h::HMap;
use crate::solver::outer_cycle::{
    OuterCycleDetector, OuterRecord, OuterSnapshot, OuterSnapshotBuilder, OuterValue,
    outer_cycle_short_circuit_enabled,
};
use crate::solver::types::{SolverContext, StepState};

use super::attempt_setup::AttemptConfig;
use super::inner_newton::InnerOutcome;
use super::legacy_energy::TPicardDamp;
use super::outer_loop::{IterationStart, OuterExit, OuterLoop, StepTotals};
use super::thresholds::CERTIFY_SCALED_BAR_FACTOR;
use crate::diagnostics::get_solver_diagnostics;

/// Outer index from which the orbit may begin: the outer ≥ 5 soft-convergence
/// test must already have been evaluated (and failed) on every orbit member.
const FIRST_REPLAYABLE_OUTER: usize = 5;

/// Detector and per-outer records of one attempt.
pub(super) struct LimitCycleGuard {
    detector: OuterCycleDetector,
    records: Vec<OuterRecord>,
}

impl LimitCycleGuard {
    /// The detector is restricted to the configurations whose outer-to-outer
    /// carried state is fully captured by [`snapshot_outer_carry`]: the
    /// transient real-fluid extended system with no species transport, no
    /// reacting junctions (their product-gas swap mutates ctx), no per-outer
    /// progress callback (it would be called fewer times) and the default
    /// pre-coupling certification bookkeeping.
    pub(super) fn for_attempt(
        ctx: &SolverContext,
        cfg: &AttemptConfig<'_>,
        has_progress_callback: bool,
    ) -> Option<Self> {
        if outer_cycle_short_circuit_enabled()
            && cfg.use_extended_system
            && cfg.dt.is_some()
            && !ctx.has_species
            && ctx.junctions.is_empty()
            && !cfg.check_after_coupling
            && !has_progress_callback
        {
            Some(LimitCycleGuard {
                detector: OuterCycleDetector::new(),
                records: Vec::new(),
            })
        } else {
            None
        }
    }

    /// The orbit j+1 … outer replays verbatim until `max_outer`; it may be
    /// skipped only when that replay provably cannot change the outcome, i.e.
    /// when the orbit
    ///   • starts at j+1 ≥ 5, so the outer ≥ 5 soft-convergence test has
    ///     already been evaluated (and failed) on every orbit member;
    ///   • stays at or below the certifying bar throughout, so the above-bar
    ///     residual-trend detector (the only outer-index-dependent exit) can
    ///     never fire;
    ///   • recorded no last-resort property fallback (that global count is
    ///     reported per attempt as propertyFallbacks);
    /// and a best outer iterate exists to be restored.
    fn orbit_is_replayable(&self, j: usize, outer: usize, has_best_outer_state: bool) -> bool {
        let mut replayable = j + 1 >= FIRST_REPLAYABLE_OUTER && has_best_outer_state;
        let mut m = j + 1;
        while replayable && m <= outer {
            let r = &self.records[m];
            if r.above_bar || r.last_resort_delta != 0 {
                replayable = false;
            }
            m += 1;
        }
        replayable
    }

    /// Accumulate the per-outer counters of the skipped outers
    /// `outer+1 … max_outer-1`, each replaying record `j + 1 + ((m-j-1) mod
    /// period)`.
    fn replay_skipped_outers(
        &self,
        j: usize,
        outer: usize,
        max_outer: usize,
        newton_iters: &mut usize,
        totals: &mut StepTotals,
    ) {
        let period = outer - j;
        for m in outer + 1..max_outer {
            let r = self.records[j + 1 + ((m - j - 1) % period)];
            *newton_iters += r.newton_iters as usize;
            if r.inner_stop_assigned {
                totals.final_residual = r.final_residual;
                totals.total_iter = r.total_iter as usize;
            }
            totals.return_residual = r.return_residual;
            totals.last_inner_best_res_scaled = r.last_inner_best_res_scaled;
        }
    }
}

impl OuterLoop<'_> {
    /// Exact limit-cycle short-circuit: record this outer iteration and, when
    /// its end-state equals that of an earlier outer, stop if the replay
    /// provably cannot change the outcome.
    ///
    /// The end-state of `outer` equals that of outer j: outers outer+1,
    /// outer+2, … would replay j+1 … outer verbatim until max_outer.  The
    /// convergence test failed on every member, and no member can improve the
    /// best-outer bookkeeping again (strict <), so running on would end at
    /// max_outer with the state restored from the best outer iterate — exactly
    /// what `finish` does after this stop.  Only the per-outer counters of the
    /// skipped replay remain; they are accumulated here so the reported values
    /// are identical too.
    pub(super) fn short_circuit_limit_cycle(
        &mut self,
        ctx: &SolverContext,
        state: &StepState,
        outer: usize,
        start: &IterationStart,
        inner_outcome: &InnerOutcome,
    ) -> Option<OuterExit> {
        let guard = self.limit_cycle.as_mut()?;
        let rec = OuterRecord {
            newton_iters: (self.inner.newton_iters - start.newton_iters) as u64,
            inner_stop_assigned: inner_outcome.stop().is_some(),
            final_residual: self.totals.final_residual,
            total_iter: self.totals.total_iter as u64,
            return_residual: self.totals.return_residual,
            last_inner_best_res_scaled: self.totals.last_inner_best_res_scaled,
            above_bar: !(self.totals.last_inner_best_res_scaled
                <= self.cfg.tol * CERTIFY_SCALED_BAR_FACTOR),
            last_resort_delta: get_solver_diagnostics().state_ph_fallback_count.last_resort
                - start.last_resort_fallbacks,
        };
        if guard.records.len() <= outer {
            guard.records.resize(outer + 1, OuterRecord::default());
        }
        guard.records[outer] = rec;
        let snap = snapshot_outer_carry(
            ctx,
            state,
            &self.x,
            self.inner.trust_region_delta,
            self.inner.ptc.delta_tau,
            self.inner.roundoff_floor,
            self.stalled_outers,
            &self.kernel.conductor_h_map,
            self.t_picard_damp.as_ref(),
        );
        let j = guard.detector.record(outer, snap)?;
        if !guard.orbit_is_replayable(j, outer, self.progress.best_state.is_some()) {
            return None;
        }
        guard.replay_skipped_outers(
            j,
            outer,
            self.cfg.max_outer,
            &mut self.inner.newton_iters,
            &mut self.totals,
        );
        record_outer_cycle_short_circuit((self.cfg.max_outer - 1 - outer) as u64);
        self.outers_run = self.cfg.max_outer;
        Some(OuterExit::LimitCycle)
    }
}

/// Bit-exact image of everything one outer iteration hands to the next, for
/// the cycle detector.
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
