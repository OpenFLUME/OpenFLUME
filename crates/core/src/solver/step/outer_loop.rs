//! One complete solve attempt: the outer Picard loop.
//!
//! An outer iteration freezes everything the Newton system does not own,
//! runs the inner Newton solve (`inner_newton`), and then updates what is
//! solved segregatedly from the Newton solution (`outer_coupling`): node
//! enthalpies / temperatures, species, the reacting-junction product gas, the
//! correlation h-map and the solid-wall subsystem.  `convergence` then decides
//! whether the state has settled, stalled or can go on.
//!
//! [`OuterLoop`] holds the state of the attempt that lives across outer
//! iterations; [`attempt_inner`] drives it.

use indexmap::IndexMap;

use crate::diagnostics::get_solver_diagnostics;
use crate::js_compat::js_min;
use crate::solver::conductor_h::compute_conductor_h_map;
use crate::solver::dof_map::DofMap;
use crate::solver::energy_closure::steady_energy_closure;
use crate::solver::kernel::{KernelIo, NewtonKernel};
use crate::solver::matrix::Matrix;
use crate::solver::thermal::WallMismatch;
use crate::solver::types::{SolverContext, SolverResult, StepState};

use super::attempt_setup::{
    AttemptConfig, MassRowWeights, apply_energy_warm_start, initial_unknowns,
    seed_coupled_enthalpies, seed_extended_enthalpies, seed_node_enthalpies, steady_orifice_nodes,
    step_start_temperatures,
};
use super::certification::{UNWEIGHTED, certifying_scaled_norm, mass_balance_mismatch};
use super::convergence::{masses_settled, walls_settled};
use super::globalization::PseudoTransient;
use super::inner_newton::{InnerCarry, InnerOutcome, InnerSettings};
use super::legacy_energy::TPicardDamp;
use super::limit_cycle::LimitCycleGuard;
use super::newton_system::Newton;
use super::node_properties::any_two_phase_node;
use super::options::{AttemptOverrides, SolveStepOptions, SolveStepResult, StepOutcome};
use super::species::run_chemistry_sub_step;
use super::thresholds::{
    CERTIFY_SCALED_BAR_FACTOR, NO_RESIDUAL, OUTER_PROGRESS_IMPROVE_FACTOR, TWO_PHASE_H_RELAX_MAX,
};

/// Why the outer loop stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OuterExit {
    /// The state settled and the inner residual met the certifying bar.
    Certified,
    /// Real-fluid single-phase soft convergence (see `soft_converged`).
    SoftConverged,
    /// Extended system: the certifying scaled residual stopped improving while
    /// still above the bar (flat no-root grind or limit cycle).
    ResidualStagnated,
    /// Legacy paths: the state stopped moving but the inner Newton never met
    /// tolerance, three outer iterations in a row.
    StateStalled,
    /// An exact limit cycle was detected; the remaining outer iterations were
    /// accounted for arithmetically.
    LimitCycle,
    /// The caller asked to abort.
    Aborted,
    /// `max_outer` outer iterations ran without any of the above.
    OuterCapReached,
}

impl OuterExit {
    /// Whether the outer iteration itself claims convergence (the retained
    /// best-iterate rule and the chemistry sub-step can still withdraw it).
    fn is_converged(self) -> bool {
        matches!(self, OuterExit::Certified | OuterExit::SoftConverged)
    }
}

/// Totals of the attempt that the result reports and that every outer
/// iteration updates.
pub(super) struct StepTotals {
    /// Raw norm at the last inner solve that stopped on its tolerance; stays
    /// at the `NO_RESIDUAL` sentinel until one does.  Sticky: an inner solve
    /// that does not converge leaves it alone.
    pub(super) final_residual: f64,
    /// Iteration index of that same inner solve.
    pub(super) total_iter: usize,
    /// The residual of the MOST RECENT outer iteration (raw norm).
    pub(super) return_residual: f64,
    /// Row-floor-scaled residual norm achieved by the MOST RECENT inner loop.
    /// Unlike `final_residual` (which is only updated when the inner loop
    /// meets tol and otherwise stays at the sentinel), this always reflects the
    /// true convergence of the current iterate on a dimensionless, physically
    /// meaningful scale, and it gates the transient convergence flag
    /// (residual-certification fix for the chilldown parked-state bug, where
    /// steps with ~1e4 W energy residuals were certified as converged).
    pub(super) last_inner_best_res_scaled: f64,
    /// Largest node mass imbalance of a transient step at the same iterate,
    /// as a fraction of the mass moved through the node
    /// (`certification::mass_balance_mismatch`); 0 in a steady solve.
    pub(super) mass_mismatch: f64,
}

/// The best outer iterate seen, and the progress clock of the hopeless-step
/// detector.
pub(super) struct OuterProgress {
    /// Best certifying scaled residual seen so far, counting only
    /// improvements of more than 2 % (`OUTER_PROGRESS_IMPROVE_FACTOR`).  A step
    /// that cannot converge (e.g. the emergent-venturi no-root discretisation)
    /// crawls at < 2 % per outer without ever reaching the convergence bar.
    pub(super) scaled_best_ever: f64,
    /// The outer index at which `scaled_best_ever` was last improved.
    pub(super) scaled_best_outer: usize,
    /// Most-converged outer iterate (scaled residual of the inner Newton's best
    /// point).  Restored on a non-converged exit so the returned state is the
    /// best discrete solution found, and its scaled value gates the converged
    /// flag.
    pub(super) best_scaled: f64,
    /// Raw residual of that outer iterate.
    pub(super) best_raw: f64,
    pub(super) best_state: Option<StepState>,
    /// `wall_mismatch` of that outer iterate, measured with its wall solve.
    pub(super) best_wall_mismatch: WallMismatch,
    /// `mass_mismatch` of that outer iterate.
    pub(super) best_mass_mismatch: f64,
    /// The best iterate was updated this outer: snapshot the state AFTER the
    /// sync + wall solve.
    pub(super) best_pending: bool,
}

/// What an outer iteration records about its start, for the limit-cycle
/// bookkeeping.
pub(super) struct IterationStart {
    pub(super) newton_iters: usize,
    pub(super) last_resort_fallbacks: u64,
}

/// State of one attempt that lives across its outer iterations.
pub(super) struct OuterLoop<'a> {
    pub(super) cfg: AttemptConfig<'a>,
    pub(super) kernel: NewtonKernel,
    /// The unknowns x = [P of internal nodes, ṁ of branches (, h or T)]: the
    /// Newton iterate carried from one outer iteration to the next.
    pub(super) x: Vec<f64>,
    /// The attempt's warm start x, for the best-iterate rule of
    /// `Newton::solve`; empty in a steady solve, which has no previous step.
    x_warm: Vec<f64>,
    pub(super) weights: MassRowWeights,
    pub(super) orifice_nodes: Vec<usize>,
    /// Node temperatures at the start of the step.
    pub(super) start_t: Vec<f64>,
    pub(super) inner_settings: InnerSettings<'a>,
    pub(super) inner: InnerCarry,
    /// Per-node adaptive T-Picard damping (settings.kineticEnergy only).
    pub(super) t_picard_damp: Option<TPicardDamp>,
    pub(super) limit_cycle: Option<LimitCycleGuard>,
    /// Assigned at the top of every outer iteration for real-fluid transient
    /// solves; false otherwise.
    pub(super) any_node_two_phase: bool,
    /// Under-relaxation of the segregated real-fluid h update.  For steady
    /// real-fluid h-updates, full relaxation is stable because the energy
    /// balance is linear in h when P/ṁ are frozen.  Under-relaxation was
    /// causing 40+ outer iterations to hit the 1e-7 tolerance.  For transient
    /// real-fluid solves the value is reassigned at the top of every outer
    /// iteration (heavy under-relaxation, only while a node is in the
    /// two-phase dome) — see `refresh_dome_relaxation`.
    pub(super) h_relax: f64,
    pub(super) totals: StepTotals,
    pub(super) progress: OuterProgress,
    /// Consecutive settled outer iterations without inner-Newton convergence
    /// (legacy state-motion stall test, NON-extended paths only — the extended
    /// system uses the residual-trend detector).  Used to break out instead of
    /// grinding to max_outer.
    pub(super) stalled_outers: usize,
    /// Outer iterations started (counts the iteration in progress).
    pub(super) outers_run: usize,
    /// Largest wall-tie mismatch of a fluid node in this outer iteration
    /// (`thermal::convection_mismatch`).
    pub(super) wall_mismatch: WallMismatch,
}

/// One complete solve attempt (`attempt_inner`): the outer loop to its exit,
/// then the restore-best-iterate / chemistry / energy-closure epilogue.
pub(super) fn attempt_inner(
    ctx: &mut SolverContext,
    state: &mut StepState,
    options: &mut SolveStepOptions<'_>,
    overrides: &AttemptOverrides,
) -> SolverResult<SolveStepResult> {
    let mut attempt = OuterLoop::new(ctx, state, options, overrides)?;
    let mut exit = OuterExit::OuterCapReached;
    for outer in 0..attempt.cfg.max_outer {
        if let Some(e) = attempt.iterate(ctx, state, options, outer)? {
            exit = e;
            break;
        }
    }
    attempt.finish(ctx, state, exit)
}

impl<'a> OuterLoop<'a> {
    /// Everything before the first outer iteration: resolve the settings,
    /// choose the Newton system, warm-start x from `state`, build the kernel.
    fn new(
        ctx: &SolverContext,
        state: &mut StepState,
        options: &SolveStepOptions<'a>,
        overrides: &AttemptOverrides,
    ) -> SolverResult<Self> {
        let cfg = AttemptConfig::resolve(ctx, options, overrides);
        let dof = DofMap::uniform(ctx, cfg.use_extended_system, cfg.use_coupled_h);
        if cfg.use_coupled_h {
            seed_node_enthalpies(ctx, state)?;
        }

        // ── Warm start: assemble the unknown vector from the current state ──
        let mut x = initial_unknowns(ctx, state, &dof);
        let weights = MassRowWeights::new(ctx, &dof, &x);
        if cfg.use_coupled_h {
            seed_coupled_enthalpies(ctx, state, &dof, &mut x);
        }
        if cfg.use_extended_system {
            seed_extended_enthalpies(ctx, state, &cfg, &dof, &mut x)?;
            if let Some(ws) = &overrides.energy_warm_start {
                apply_energy_warm_start(ctx, ws, &dof, &mut x);
            }
        }

        // The residual evaluator and Jacobian builders for this attempt.
        let h_map0 = compute_conductor_h_map(ctx, state, None, cfg.t, cfg.lagged_fluid_state)?;
        let orifice_nodes = steady_orifice_nodes(ctx, &dof, cfg.dt);
        let mut kernel = {
            let io = KernelIo {
                ctx,
                state,
                prev_state: cfg.prev_state,
            };
            NewtonKernel::new(
                &io,
                cfg.dt,
                cfg.t,
                cfg.use_extended_system,
                cfg.use_coupled_h,
                dof,
                h_map0,
            )?
        };
        kernel.set_mdot_fd_floor(weights.mdot_fd_floor());
        let start_t = step_start_temperatures(ctx, state, cfg.prev_state);

        let inner_settings = InnerSettings {
            tol: cfg.tol,
            max_iterations: cfg.max_iterations,
            transient: cfg.dt.is_some(),
            transient_coupled_system: cfg.transient_coupled_system,
            use_hybrid: cfg.use_hybrid,
            use_trust_region: cfg.use_trust_region,
            mass_row_weight: weights.weight,
            cancel: options.cancel,
        };
        let inner = InnerCarry {
            jac: Matrix::default(),
            ptc: PseudoTransient::new(cfg.ptc_active),
            roundoff_floor: f64::INFINITY,
            newton_iters: 0,
            trust_region_delta: 1.0,
        };
        let limit_cycle = LimitCycleGuard::for_attempt(ctx, &cfg, options.on_progress.is_some());
        let t_picard_damp: Option<TPicardDamp> = if ctx.kinetic_energy {
            Some(IndexMap::new())
        } else {
            None
        };
        let x_warm = if cfg.dt.is_some() {
            x.clone()
        } else {
            Vec::new()
        };
        Ok(OuterLoop {
            cfg,
            kernel,
            x,
            x_warm,
            weights,
            orifice_nodes,
            start_t,
            inner_settings,
            inner,
            t_picard_damp,
            limit_cycle,
            any_node_two_phase: false,
            h_relax: 1.0,
            totals: StepTotals {
                final_residual: NO_RESIDUAL,
                total_iter: 0,
                return_residual: NO_RESIDUAL,
                last_inner_best_res_scaled: NO_RESIDUAL,
                mass_mismatch: NO_RESIDUAL,
            },
            progress: OuterProgress {
                scaled_best_ever: NO_RESIDUAL,
                scaled_best_outer: 0,
                best_scaled: NO_RESIDUAL,
                best_raw: NO_RESIDUAL,
                best_state: None,
                best_wall_mismatch: WallMismatch {
                    heat_w: NO_RESIDUAL,
                    fraction: NO_RESIDUAL,
                },
                best_mass_mismatch: NO_RESIDUAL,
                best_pending: false,
            },
            stalled_outers: 0,
            outers_run: 0,
            wall_mismatch: WallMismatch::default(),
        })
    }

    /// One outer iteration: inner Newton, publish and couple, then decide
    /// whether to stop.  `Some(exit)` ends the loop.
    fn iterate(
        &mut self,
        ctx: &mut SolverContext,
        state: &mut StepState,
        options: &mut SolveStepOptions<'_>,
        outer: usize,
    ) -> SolverResult<Option<OuterExit>> {
        self.outers_run = outer + 1;
        let start = IterationStart {
            newton_iters: self.inner.newton_iters,
            last_resort_fallbacks: if self.limit_cycle.is_some() {
                get_solver_diagnostics().state_ph_fallback_count.last_resort
            } else {
                0
            },
        };
        self.kernel.invalidate_stag_t_cache();
        self.refresh_dome_relaxation(ctx, state)?;

        let inner_outcome = self.run_inner_newton(ctx, state)?;
        if !self.cfg.check_after_coupling {
            self.track_progress(outer);
        }

        // ── Outer state sync: publish the inner Newton's solution and update
        //    everything solved segregatedly ──
        let fluid_deltas = self.publish_newton_solution(ctx, state)?;
        let lag = self.update_junction_product_gas(ctx, state)?;
        let max_delta_solid_t = self.refresh_coupled_models(ctx, state, &lag)?;
        if self.cfg.check_after_coupling {
            self.recertify_after_coupling(ctx, state, outer);
        }
        if self.progress.best_pending {
            self.progress.best_pending = false;
            self.progress.best_state = Some(state.clone());
            self.progress.best_wall_mismatch = self.wall_mismatch;
        }

        // The two per-node energy deltas live in different units (Δh in J/kg,
        // ΔT in K) and are judged against ONE fluid_tol.  In a real-fluid
        // network fluid_tol is tol·1e7 (h-scale) and in an analytic network
        // tol·1e3 (T-scale) — a 1e4 J·kg⁻¹·K⁻¹ factor, cp-magnitude, so mapping
        // ΔT through it preserves BOTH historical bars exactly: pure networks
        // see one term and the identical test, mixed networks require each
        // class to meet its own bar.
        let max_delta_t = fluid_deltas.combined(ctx.is_real_fluid, max_delta_solid_t);

        if std::env::var_os("FN_DEBUG_OUTER").is_some() {
            eprintln!(
                "[outer {outer}] res={:e} maxDeltaT={max_delta_t:e} jnParamDelta={:e} newton={} wallW={:e} wallFrac={:e}",
                self.totals.return_residual,
                lag.max_param_delta,
                self.inner.newton_iters,
                self.wall_mismatch.heat_w,
                self.wall_mismatch.fraction
            );
        }
        if let Some(cb) = options.on_progress.as_mut() {
            cb(ctx, state, outer, self.totals.return_residual);
        }
        if options.should_abort() {
            return Ok(Some(OuterExit::Aborted));
        }

        if let Some(exit) = self.judge_convergence(ctx, state, outer, max_delta_t, &lag) {
            return Ok(Some(exit));
        }
        Ok(self.short_circuit_limit_cycle(ctx, state, outer, &start, &inner_outcome))
    }

    /// Real-fluid transient: refresh whether any node sits in the two-phase
    /// dome, and with it the h under-relaxation (heavy inside the dome, where
    /// the Picard loop is unstable).
    fn refresh_dome_relaxation(
        &mut self,
        ctx: &SolverContext,
        state: &StepState,
    ) -> SolverResult<()> {
        if ctx.is_real_fluid && self.cfg.dt.is_some() {
            self.any_node_two_phase = any_two_phase_node(ctx, state)?;
            self.h_relax = if self.any_node_two_phase {
                js_min(self.cfg.relax, TWO_PHASE_H_RELAX_MAX)
            } else {
                1.0
            };
        }
        Ok(())
    }

    /// Inner Newton loop over x = [P, ṁ (, h)], then its bookkeeping: the
    /// totals the outer loop reports and the row-floor-scaled residual of the
    /// inner loop's best point.
    fn run_inner_newton(
        &mut self,
        ctx: &SolverContext,
        state: &StepState,
    ) -> SolverResult<InnerOutcome> {
        let starts_at_warm_start = self.x == self.x_warm;
        let mut newton = Newton::new(
            &mut self.kernel,
            self.cfg.relax,
            ctx.is_real_fluid,
            ctx.kinetic_energy,
            self.cfg.use_extended_system,
            self.weights.per_row.as_deref(),
            &self.orifice_nodes,
            std::mem::take(&mut self.x),
            self.inner.trust_region_delta,
        );
        newton.starts_at_warm_start = starts_at_warm_start;
        let io = KernelIo {
            ctx,
            state,
            prev_state: self.cfg.prev_state,
        };
        let outcome = newton.solve(&io, &self.inner_settings, &mut self.inner)?;

        // Row-floor-scaled residual norm of the inner loop's best point, for the
        // transient convergence flag.  Computed FRESH at the restored best
        // iterate because best_res_norm can also improve via the accepted-step
        // update inside the inner loop (where the trial's residual vector is not
        // retained), so a cached scaled value can go stale.  One extra residual
        // evaluation per outer iteration (the inner loop performs hundreds).
        // Coupling settling between Picard outer iterations is governed
        // separately by the maxDeltaT < fluid_tol check.
        let return_residual = outcome.return_residual();
        let (scaled, mass_mismatch) =
            if self.cfg.dt.is_some() && outcome.best_res_norm < NO_RESIDUAL {
                let mut rb = Vec::new();
                match newton.kernel.compute_residual(&io, &newton.x, &mut rb) {
                    Ok(()) => (
                        certifying_scaled_norm(&newton.kernel.dof, &rb, UNWEIGHTED),
                        mass_balance_mismatch(
                            &newton.kernel.node_mass_balances(&io, &newton.x, &rb),
                            self.weights.guard_flow(),
                        ),
                    ),
                    Err(_) => (NO_RESIDUAL, NO_RESIDUAL),
                }
            } else {
                (return_residual, 0.0)
            };
        self.inner.trust_region_delta = newton.trust_region_delta;
        self.x = std::mem::take(&mut newton.x);

        if let Some(stop) = outcome.stop() {
            self.totals.final_residual = stop.final_residual;
            self.totals.total_iter = stop.iteration;
        }
        self.totals.return_residual = return_residual;
        self.totals.last_inner_best_res_scaled = scaled;
        self.totals.mass_mismatch = mass_mismatch;
        Ok(outcome)
    }

    /// Update the progress clock and the best outer iterate from the current
    /// certifying scaled residual.
    pub(super) fn track_progress(&mut self, outer: usize) {
        let scaled = self.totals.last_inner_best_res_scaled;
        if scaled < self.progress.scaled_best_ever * OUTER_PROGRESS_IMPROVE_FACTOR {
            self.progress.scaled_best_ever = scaled;
            self.progress.scaled_best_outer = outer;
        }
        if scaled < self.progress.best_scaled {
            self.progress.best_scaled = scaled;
            self.progress.best_raw = self.totals.return_residual;
            self.progress.best_mass_mismatch = self.totals.mass_mismatch;
            // Snapshot AFTER the sync + wall solve.
            self.progress.best_pending = true;
        }
    }

    /// Epilogue after the loop: restore the best iterate on a non-converged
    /// exit, run the reaction sub-step, report.
    fn finish(
        mut self,
        ctx: &SolverContext,
        state: &mut StepState,
        exit: OuterExit,
    ) -> SolverResult<SolveStepResult> {
        let dt = self.cfg.dt;
        let tol = self.cfg.tol;
        if exit == OuterExit::Aborted {
            return Ok(SolveStepResult {
                outcome: StepOutcome::Aborted,
                iterations: self.totals.total_iter,
                newton_iterations: self.inner.newton_iters,
                outer_iterations: self.outers_run,
                residual: self.totals.return_residual,
                residual_scaled: Some(self.totals.last_inner_best_res_scaled),
                ..Default::default()
            });
        }
        let mut outer_converged = exit.is_converged();
        let hit_outer_cap = !outer_converged && self.outers_run >= self.cfg.max_outer;

        // Non-converged exit (stalled / hopeless / max_outer): restore the
        // most-converged outer iterate found (its residual is measured against
        // its own final coupling), and judge the converged flag by the same
        // bars as a certified exit: the scaled residual, the wall ties and the
        // node mass balances.  An iterate whose fluid balances never received
        // the heat its walls carry has not closed its energy balance, whatever
        // its residual: in a dome-edge limit cycle of the outer iteration the
        // best iterate meets the residual bar with kilowatts of wall heat
        // unaccounted.  An iterate whose node lost none of the mass its
        // branches carried has not closed its mass balance either: the scaled
        // residual judges a mass row against 0.1 kg/s, so a small volume
        // drained at 5e-6 kg/s meets it at its warm start (issue #91).  For
        // unsolvable steps (no root within reach) the best iterate is still
        // far above the bar and the flag stays false.
        if !outer_converged && let Some(best) = &self.progress.best_state {
            state.copy_from(best);
            self.totals.return_residual = self.progress.best_raw;
            self.totals.last_inner_best_res_scaled = self.progress.best_scaled;
            self.totals.mass_mismatch = self.progress.best_mass_mismatch;
            if dt.is_some() {
                outer_converged = self.progress.best_scaled < tol * CERTIFY_SCALED_BAR_FACTOR
                    && walls_settled(self.progress.best_wall_mismatch, tol, true)
                    && masses_settled(self.progress.best_mass_mismatch, tol);
            }
        }

        // Operator split: the reaction sub-step runs after the transport solve;
        // its own failure withdraws the certification.
        let chemistry_failed = run_chemistry_sub_step(ctx, state, dt);

        // Reported on every steady result, at the returned state with the
        // solver's last h map (the one its next energy update would use; on a
        // non-converged exit restored from the best outer iterate, the map of
        // the last outer).  A property failure leaves it absent rather than
        // failing an otherwise packaged solve.
        let energy_closure = match dt {
            Some(_) => None,
            None => steady_energy_closure(
                ctx,
                state,
                &self.kernel.conductor_h_map,
                self.cfg.use_coupled_h,
            )
            .ok(),
        };

        Ok(SolveStepResult {
            outcome: if outer_converged && chemistry_failed.is_empty() {
                StepOutcome::Converged
            } else {
                StepOutcome::NotConverged
            },
            iterations: self.totals.total_iter,
            newton_iterations: self.inner.newton_iters,
            outer_iterations: self.outers_run,
            hit_outer_cap,
            residual: if self.totals.return_residual < NO_RESIDUAL {
                self.totals.return_residual
            } else {
                self.totals.final_residual
            },
            residual_scaled: Some(self.totals.last_inner_best_res_scaled),
            ptc_delta_tau: self.cfg.ptc_active.then_some(self.inner.ptc.delta_tau),
            ptc_shrinks: self.cfg.ptc_active.then_some(self.inner.ptc.shrinks),
            chemistry_failed,
            property_fallbacks: 0,
            energy_closure,
        })
    }
}
