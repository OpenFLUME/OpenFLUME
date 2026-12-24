//! Globalization of the Newton step: what to do with the full Newton step
//! `dx = −J⁻¹R` when the linear model is not trustworthy.
//!
//! Two strategies, selected per attempt (`AttemptConfig::use_trust_region`):
//!   - backtracking **line search** ([`Newton::try_step`]) with box clamps —
//!     the only strategy for ideal-gas / incompressible networks and for the
//!     retry-cascade tier that asks for it;
//!   - **trust-region dogleg** ([`Newton::dogleg_trial`]) in scaled space —
//!     the default for real fluids.
//!
//! Steady real-fluid solves may additionally wrap either strategy in
//! **pseudo-transient continuation** ([`PseudoTransient`]): a 1/Δτ shift on
//! the weak diagonals of the Jacobian, retried with smaller Δτ when no step
//! reduces the merit norm.  [`Newton::globalized_step`] picks the combination.

use crate::fluids::FluidModelExt;
use crate::fluids::FluidPhase;
use crate::js_compat::{js_max, js_min};

use super::newton_system::Newton;
use super::thresholds::STEADY_ORIFICE_MAX_P_DROP;
use crate::solver::dof_map::{DofKind, DofMap, EnergyKind};
use crate::solver::kernel::KernelIo;
use crate::solver::linalg::{dot, norm2};
use crate::solver::matrix::Matrix;
use crate::solver::props::clamp_to_valid_ph_for;
use crate::solver::types::SolverResult;

/// A trial point the globalization accepted as the next iterate.
pub(super) struct AcceptedStep {
    /// Merit norm at `x_trial`.
    pub(super) trial_norm: f64,
    pub(super) x_trial: Vec<f64>,
    /// R(x_trial), when the trial evaluation produced it (it becomes the next
    /// iteration's base residual).
    pub(super) r_trial: Option<Vec<f64>>,
}

/// Pseudo-transient continuation (PTC) state for steady real-fluid solves.
/// Adds 1/Δτ directly to each scaled diagonal to regularize stiff/choked-
/// flow cases.  Global Δτ ensures pressure variables (structural zero
/// diagonal, zero residual by mass conservation) grow alongside the
/// momentum variables, rather than staying pinned at the initial small
/// value.  Δτ grows via SER (switched evolution relaxation: Δτ scales with
/// the residual reduction) as the residual drops, recovering exact Newton
/// at Δτ → ∞.
pub(super) struct PseudoTransient {
    pub(super) active: bool,
    /// Current pseudo-time step Δτ (0 when inactive).
    pub(super) delta_tau: f64,
    /// Number of retries that reduced Δτ; reported in the step result.
    pub(super) shrinks: u32,
}

/// Initial Δτ: 1/Δτ = 20, dominant for weak diagonals.
const PTC_INITIAL_DELTA_TAU: f64 = 0.05;
/// Hard floor on Δτ, to prevent the freezing death spiral.
const PTC_MIN_DELTA_TAU: f64 = 0.005;
/// Cap on Δτ; at Δτ → ∞ the shift vanishes and the step is exact Newton.
const PTC_MAX_DELTA_TAU: f64 = 1e12;
/// Largest factor by which one accepted step may grow Δτ.
const PTC_GROWTH_CAP: f64 = 5.0;
/// Factor applied to Δτ when a shifted solve fails to reduce the residual.
const PTC_SHRINK_FACTOR: f64 = 0.2;
/// Shifted retries after the unshifted Newton step fails.
const PTC_MAX_RETRIES: usize = 5;

impl PseudoTransient {
    /// Initial Δτ when active; the state is inert otherwise.
    pub(super) fn new(active: bool) -> Self {
        PseudoTransient {
            active,
            delta_tau: if active { PTC_INITIAL_DELTA_TAU } else { 0.0 },
            shrinks: 0,
        }
    }

    /// SER growth after an accepted step; `ratio` = ‖R‖ before / after.
    fn grow(&mut self, ratio: f64) {
        self.delta_tau = js_min(
            self.delta_tau * js_min(PTC_GROWTH_CAP, js_max(1.0, ratio)),
            PTC_MAX_DELTA_TAU,
        );
    }

    /// A shifted retry did not reduce the residual: shorten Δτ (more shift).
    fn shrink(&mut self) {
        let new_tau = js_max(self.delta_tau * PTC_SHRINK_FACTOR, PTC_MIN_DELTA_TAU);
        if new_tau < self.delta_tau {
            self.shrinks += 1;
        }
        self.delta_tau = new_tau;
    }

    /// The Δτ of retry `ptc_retry`: the first attempt is the plain Newton
    /// step (no shift).
    fn shift_for_retry(&self, ptc_retry: usize) -> Option<f64> {
        if ptc_retry > 0 {
            Some(self.delta_tau)
        } else {
            None
        }
    }
}

/// Outcome of one line-search trial (`Newton::try_step`).
pub(super) struct TrialResult {
    pub(super) trial_norm: f64,
    pub(super) xtrial: Vec<f64>,
    pub(super) reduced: bool,
    pub(super) rtrial: Option<Vec<f64>>,
    pub(super) threw: bool,
}

/// Backtracking line search: at most this many halvings of the step.
const LINE_SEARCH_MAX_HALVINGS: usize = 8;

/// The physically admissible box a trial iterate is projected into.
/// Pressure \[Pa\]: the lower bound is the positivity clamp (see
/// `STEADY_ORIFICE_MAX_P_DROP` for why the Newton step is damped before it
/// reaches it); mass flow \[kg/s\]: symmetric bound; analytic temperature
/// \[K\]: "T in [1, 1e5] K directly".
const P_BOX_MIN: f64 = 1.0;
const P_BOX_MAX: f64 = 1e9;
const MDOT_BOX: f64 = 1e3;
const T_BOX_MIN: f64 = 1.0;
const T_BOX_MAX: f64 = 1e5;

/// Trust-region radius limits (scaled space) and the number of radius
/// reductions tried per Newton iteration before the trust region gives up.
pub(super) const TR_MAX_DELTA: f64 = 1e6;
pub(super) const TR_MIN_DELTA: f64 = 1e-12;
pub(super) const TR_MAX_RETRIES: usize = 2;

impl Newton<'_> {
    /// One globalized Newton step from the current iterate, or `None` when
    /// no acceptable step was found (the inner loop then stops).
    ///
    /// The four combinations (strategy × PTC) differ in what "acceptable"
    /// means: with PTC, a step must reduce the merit norm, else Δτ is shrunk
    /// and the solve retried; without PTC the line search accepts anything
    /// it could evaluate, and the trust region falls back to the line search
    /// and accepts unconditionally (the legacy non-PTC behaviour).
    pub(super) fn globalized_step(
        &mut self,
        io: &KernelIo<'_>,
        use_trust_region: bool,
        ptc: &mut PseudoTransient,
    ) -> SolverResult<Option<AcceptedStep>> {
        match (use_trust_region, ptc.active) {
            (false, true) => self.line_search_with_ptc(io, ptc),
            (false, false) => self.line_search_direct(io),
            (true, true) => Ok(self.trust_region_with_ptc(io, ptc)),
            (true, false) => self.trust_region_direct(io),
        }
    }

    /// Legacy line-search path with pseudo-transient continuation.
    fn line_search_with_ptc(
        &mut self,
        io: &KernelIo<'_>,
        ptc: &mut PseudoTransient,
    ) -> SolverResult<Option<AcceptedStep>> {
        for ptc_retry in 0..=PTC_MAX_RETRIES {
            let (dx, _, _) = self.scale_and_solve(ptc.shift_for_retry(ptc_retry));
            let result = self.try_step(io, &dx)?;
            if result.reduced {
                ptc.grow(self.res_norm / result.trial_norm);
                return Ok(Some(AcceptedStep {
                    trial_norm: result.trial_norm,
                    x_trial: result.xtrial,
                    r_trial: result.rtrial,
                }));
            } else if ptc_retry > 0 {
                ptc.shrink();
            }
        }
        Ok(None)
    }

    /// Legacy line-search / direct-step path, no PTC.
    fn line_search_direct(&mut self, io: &KernelIo<'_>) -> SolverResult<Option<AcceptedStep>> {
        let (dx, _, _) = self.scale_and_solve(None);
        let result = self.try_step(io, &dx)?;
        if result.threw {
            // The trial's residual could not be evaluated, so its norm is
            // unknown.  Accepting it would move X to a point nothing has
            // measured and record the CURRENT norm as that point's — the
            // iteration then either grinds on a worse iterate or fails at the
            // top of the next one and reverts to best_x anyway.  Rejecting
            // lands on that same best_x one iteration earlier.
            Ok(None)
        } else {
            Ok(Some(AcceptedStep {
                trial_norm: result.trial_norm,
                x_trial: result.xtrial,
                r_trial: result.rtrial,
            }))
        }
    }

    /// Trust-region dogleg path (scaled space) with pseudo-transient
    /// continuation.
    fn trust_region_with_ptc(
        &mut self,
        io: &KernelIo<'_>,
        ptc: &mut PseudoTransient,
    ) -> Option<AcceptedStep> {
        for ptc_retry in 0..=PTC_MAX_RETRIES {
            let (_, dy, shifted) = self.scale_and_solve(ptc.shift_for_retry(ptc_retry));
            if let Some((tn, xt, rt)) = self.dogleg_with_solved_jacobian(io, &dy, shifted) {
                ptc.grow(self.res_norm / tn);
                return Some(AcceptedStep {
                    trial_norm: tn,
                    x_trial: xt,
                    r_trial: Some(rt),
                });
            } else if ptc_retry > 0 {
                ptc.shrink();
            }
        }
        None
    }

    /// Non-PTC real-fluid path with trust region.
    fn trust_region_direct(&mut self, io: &KernelIo<'_>) -> SolverResult<Option<AcceptedStep>> {
        let (dx, dy, shifted) = self.scale_and_solve(None);
        if let Some((tn, xt, rt)) = self.dogleg_with_solved_jacobian(io, &dy, shifted) {
            Ok(Some(AcceptedStep {
                trial_norm: tn,
                x_trial: xt,
                r_trial: Some(rt),
            }))
        } else {
            // Fallback to the legacy line search; preserve legacy
            // unconditional acceptance for the non-PTC path.
            let result = self.try_step(io, &dx)?;
            Ok(Some(AcceptedStep {
                trial_norm: result.trial_norm,
                x_trial: result.xtrial,
                r_trial: result.rtrial,
            }))
        }
    }

    /// Steady compressible-orifice nodes: limit the fractional drop of a gas
    /// node's pressure per iteration (see `STEADY_ORIFICE_MAX_P_DROP`).
    pub(super) fn bound_orifice_pressure_drop(&self, io: &KernelIo<'_>, xt: &mut [f64]) {
        for &node in self.orifice_nodes {
            let f = &io.ctx.node_fluid[node];
            // A mixture node is compressible as a pure two-phase one is:
            // anything but an all-liquid state.
            let gas = f.metadata().ideal_gas.is_some()
                || ((f.capabilities().two_phase || io.ctx.node_mixture[node].is_some())
                    && io.state.phase(node) != Some(FluidPhase::Liquid));
            if !gas {
                continue;
            }
            let c = self.kernel.dof.internal_pressure_col(node);
            let floor = (1.0 - STEADY_ORIFICE_MAX_P_DROP) * self.x[c];
            if xt[c] < floor {
                xt[c] = floor;
            }
        }
    }

    /// Project a trial iterate back into the physically admissible box.
    pub(super) fn clamp_trial_to_bounds(&self, io: &KernelIo<'_>, xt: &mut [f64]) {
        self.bound_orifice_pressure_drop(io, xt);
        let dof = &self.kernel.dof;
        for &node in &io.ctx.internal_nodes {
            let c = dof.internal_pressure_col(node);
            xt[c] = js_max(P_BOX_MIN, js_min(P_BOX_MAX, xt[c]));
        }
        for j in 0..io.ctx.n_branch {
            let c = dof.mdot_col(j);
            xt[c] = js_max(-MDOT_BOX, js_min(MDOT_BOX, xt[c]));
        }
        project_interfaces_to_stops(io, dof, xt);
        project_mass_fractions(dof, xt);
        for &node in &dof.energy_nodes {
            if dof.energy_kind(node) != EnergyKind::H {
                continue;
            }
            let hc = dof.energy_col_of(node);
            let (_, ch) = clamp_to_valid_ph_for(
                &*io.ctx.node_fluid[node],
                xt[dof.internal_pressure_col(node)],
                xt[hc],
            );
            xt[hc] = ch;
        }
    }

    /// Try a step from the current X with a given dX and return the best
    /// trial (`tryStep`).
    pub(super) fn try_step(
        &mut self,
        io: &KernelIo<'_>,
        dx_try: &[f64],
    ) -> SolverResult<TrialResult> {
        if !self.is_real_fluid {
            return self.try_step_single(io, dx_try);
        }
        self.try_step_backtracking(io, dx_try)
    }

    /// Ideal-gas / incompressible trial: a single clamped Newton step (no
    /// backtracking), accepted or rejected by the caller on the merit norm.
    fn try_step_single(&mut self, io: &KernelIo<'_>, dx_try: &[f64]) -> SolverResult<TrialResult> {
        let n = self.x.len();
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
                if kind == DofKind::P || kind == DofKind::SurfaceGasPressure {
                    let max_step = 0.2 * js_max(self.x[k].abs(), 1e3);
                    step = js_max(-max_step, js_min(max_step, step));
                } else if kind == DofKind::Mdot {
                    let max_step = js_max(self.x[k].abs(), 0.1) * 0.5;
                    step = js_max(-max_step, js_min(max_step, step));
                } else if matches!(
                    kind,
                    DofKind::Position | DofKind::MassFraction | DofKind::ExchangeFlow
                ) {
                    // Bounded by the stop and simplex projections below; a
                    // tank flow by its complementarity row.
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
            let c = dof.internal_pressure_col(node);
            xt[c] = js_max(P_BOX_MIN, js_min(P_BOX_MAX, xt[c]));
        }
        project_interfaces_to_stops(io, dof, &mut xt);
        project_mass_fractions(dof, &mut xt);
        for &node in &dof.energy_nodes {
            // Keep the energy unknown physical: T in [1, 1e5] K directly;
            // an h column gets the SAME temperature box mapped through
            // the node fluid's own h(P, T), or the real-fluid envelope.
            let c = dof.energy_col_of(node);
            if dof.energy_kind(node) == EnergyKind::T {
                xt[c] = js_max(T_BOX_MIN, js_min(T_BOX_MAX, xt[c]));
            } else {
                let f = &io.ctx.node_fluid[node];
                let p_trial = xt[dof.internal_pressure_col(node)];
                if f.capabilities().bounded {
                    xt[c] = clamp_to_valid_ph_for(&**f, p_trial, xt[c]).1;
                } else {
                    let h_min = f.enthalpy_pt(p_trial, T_BOX_MIN)?;
                    let h_max = f.enthalpy_pt(p_trial, T_BOX_MAX)?;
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
        Ok(TrialResult {
            trial_norm: tn,
            xtrial: xt,
            reduced: tn < self.res_norm,
            rtrial: Some(rtrial),
            threw: false,
        })
    }

    /// Real-fluid trial: backtracking line search (up to `LINE_SEARCH_MAX_HALVINGS`
    /// halvings of the step), returning the first step that reduces the merit
    /// norm or else the best one tried.
    fn try_step_backtracking(
        &mut self,
        io: &KernelIo<'_>,
        dx_try: &[f64],
    ) -> SolverResult<TrialResult> {
        let n = self.x.len();
        let mut alpha = 1.0;
        let mut best_trial_norm = 1e99;
        let mut best_xtrial = self.x.clone();
        let mut best_rtrial: Option<Vec<f64>> = None;
        for _ in 0..LINE_SEARCH_MAX_HALVINGS {
            let mut xt = self.x.clone();
            for k in 0..n {
                let mut step = alpha * self.relax * dx_try[k];
                let kind = self.kernel.dof.kind_of(k);
                if matches!(
                    kind,
                    DofKind::P
                        | DofKind::Position
                        | DofKind::MassFraction
                        | DofKind::ExchangeFlow
                        | DofKind::SurfaceGasPressure
                ) {
                    // No clamp for P, an interface displacement, a mass
                    // fraction or a tank flow — the line search controls the
                    // step size (and the stops, the simplex and the
                    // complementarity rows bound x).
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
    pub(super) fn evaluate_trial(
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

    /// [`dogleg_trial`](Self::dogleg_trial) with the Jacobian the Newton step
    /// was solved with: the shifted copy when `shifted`, else `j_scaled`.  The
    /// matrix is moved out of the workspace for the call (the trial evaluation
    /// needs `&mut self`) and put back afterwards.
    fn dogleg_with_solved_jacobian(
        &mut self,
        io: &KernelIo<'_>,
        dy: &[f64],
        shifted: bool,
    ) -> Option<(f64, Vec<f64>, Vec<f64>)> {
        let j = if shifted {
            std::mem::take(&mut self.j_shifted)
        } else {
            std::mem::take(&mut self.j_scaled)
        };
        let trial = self.dogleg_trial(io, dy, &j);
        if shifted {
            self.j_shifted = j;
        } else {
            self.j_scaled = j;
        }
        trial
    }

    /// Trust-region dogleg trial in scaled space.  On acceptance returns the
    /// trial norm, point and residual.
    pub(super) fn dogleg_trial(
        &mut self,
        io: &KernelIo<'_>,
        dy: &[f64],
        j_solved: &Matrix,
    ) -> Option<(f64, Vec<f64>, Vec<f64>)> {
        let n_var = self.kernel.dof.n_var;
        let g = j_solved.mat_vec_trans(&self.r_scaled);
        let norm_g = norm2(&g);
        let jg = if norm_g > 0.0 {
            j_solved.mat_vec(&g)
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
        let normr = norm2(&self.r_scaled);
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
                    // `if (tau < 0) tau = 0; if (tau > 1) tau = 1;`.
                    // `f64::clamp` is that exactly (NaN and −0 pass through;
                    // constant bounds, so it cannot panic); `js_clamp` is not:
                    // its `Math.max(-0, 0)` turns −0 into +0.
                    tau = tau.clamp(0.0, 1.0);
                }
                a.iter().zip(b).map(|(v, bi)| bi + tau * v).collect()
            };
            let dx_try: Vec<f64> = dy_try
                .iter()
                .zip(&self.col_scale)
                .map(|(v, s)| v * s)
                .collect();
            let (tn, xt, rtrial, threw) = self.evaluate_trial(io, &dx_try);
            let r_trial_scaled: Vec<f64> = rtrial
                .iter()
                .zip(&self.row_scale)
                .map(|(v, s)| v / s)
                .collect();
            let model_res = j_solved.mat_vec(&dy_try);
            let mut model_norm2 = 0.0;
            for i in 0..n_var {
                let v = self.r_scaled[i] + model_res[i];
                model_norm2 += v * v;
            }
            let pred_val = 0.5 * (norm_r2 - model_norm2);
            let nrt = norm2(&r_trial_scaled);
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

/// Project the mass fractions of every mixture node onto the simplex
/// (`solver::mixture::project_free_fractions`): the property layer refuses a
/// negative fraction, and the projection is the nearest composition it
/// accepts.
fn project_mass_fractions(dof: &DofMap, xt: &mut [f64]) {
    for &node in &dof.mixture_nodes {
        let (c0, n) = dof.y_cols(node).expect("mixture node");
        crate::solver::mixture::project_free_fractions(&mut xt[c0..c0 + n]);
    }
}

/// Project every interface displacement onto its stroke \[x_min, x_max\]:
/// the solution lies there, and outside it a chamber volume can turn
/// negative.
fn project_interfaces_to_stops(io: &KernelIo<'_>, dof: &DofMap, xt: &mut [f64]) {
    for (k, itf) in io.ctx.interfaces.iter().enumerate() {
        let c = dof.position_col(k);
        xt[c] = js_max(itf.x_min, js_min(itf.x_max, xt[c]));
    }
}
