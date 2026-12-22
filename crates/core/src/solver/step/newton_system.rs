//! The scaled Newton system of one inner iteration.
//!
//! [`Newton`] is the workspace of ONE inner Newton solve (one outer
//! iteration): the current iterate x, its residual, the row/column scaling
//! and the scaled Jacobian.  The loop itself is in `inner_newton`, the step
//! globalization in `globalization`; this file holds what is common to both:
//! the merit norm, the scaling, and the (optionally PTC-shifted) linear solve.

use crate::js_compat::js_max;
use crate::solver::dof_map::DofKind;
use crate::solver::kernel::NewtonKernel;
use crate::solver::linalg::{norm2, solve_dense};
use crate::solver::matrix::Matrix;

use super::inner_newton::InnerProgress;
use super::thresholds::{CERTIFY_FLOOR_MASS, CERTIFY_FLOOR_POWER};

/// Scale floors of the Newton COLUMN scaling, the characteristic magnitude of
/// what a column holds: pressure \[Pa\], enthalpy \[J/kg\], mass flow \[kg/s\].
/// (Temperature is its own characteristic scale, floored at 1 K.)
const COLUMN_SCALE_FLOOR_P: f64 = 1e5;
const COLUMN_SCALE_FLOOR_H: f64 = 1e6;
const COLUMN_SCALE_FLOOR_MDOT: f64 = 0.1;

/// Workspace of one inner Newton solve over x = [P, ṁ (, h or T)].
///
/// Scaled quantities (`r_scaled`, `j_scaled`, and the step `dy`) live in the
/// space where column k is divided by `col_scale[k]` and row i by `row_scale[i]`, so the
/// Newton system `j_scaled·dy = −r_scaled` is dimensionless; the unscaled step
/// is `dx = col_scale ∘ dy`.
pub(super) struct Newton<'k> {
    pub(super) kernel: &'k mut NewtonKernel,
    /// Step under-relaxation factor of the line search.
    pub(super) relax: f64,
    pub(super) is_real_fluid: bool,
    pub(super) kinetic_energy: bool,
    pub(super) use_extended_system: bool,
    /// Per-row weights of the merit norm (flow-scaled mass rows); `None` when
    /// every weight is 1.
    pub(super) row_weight: Option<&'k [f64]>,
    /// Steady solves: internal nodes on a compressible-orifice branch.
    pub(super) orifice_nodes: &'k [usize],
    /// The current iterate.
    pub(super) x: Vec<f64>,
    /// Column scale factors.
    pub(super) col_scale: Vec<f64>,
    /// Row scale factors.
    pub(super) row_scale: Vec<f64>,
    /// Residual R(x).
    pub(super) r: Vec<f64>,
    /// Scaled residual R/row_scale.
    pub(super) r_scaled: Vec<f64>,
    /// Merit norm of `r` (the weighted ‖R‖₂).
    pub(super) res_norm: f64,
    /// Scaled Jacobian (J ∘ col_scale / row_scale).
    pub(super) j_scaled: Matrix,
    /// Workspace: `j_scaled` with the PTC shift and the singular-column
    /// regularisation applied (valid only when `scale_and_solve` reported
    /// `shifted`).
    pub(super) j_shifted: Matrix,
    /// Trust-region radius in scaled space; persists across outer iterations.
    pub(super) trust_region_delta: f64,
    /// Best iterate of this inner solve so far.
    pub(super) best: InnerProgress,
    /// Residual at the accepted trial point.  The trial evaluation already
    /// computed R(xtrial) and X then BECOMES xtrial, so this is the next
    /// iteration's base residual; recomputing it would spend a full residual
    /// evaluation (and, for a real fluid, a round of property flashes) per
    /// inner iteration on a bit-identical result.  Left None whenever X
    /// moves by any route that did not evaluate its residual.
    pub(super) pending_r: Option<Vec<f64>>,
    /// The iterate this inner solve starts from is the attempt's warm start
    /// (the previous step's state): it is a candidate for the best iterate
    /// only if it already meets the stopping rule (see `Newton::solve`).
    pub(super) starts_at_warm_start: bool,
}

impl<'k> Newton<'k> {
    /// A fresh workspace for one inner solve starting from `x`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        kernel: &'k mut NewtonKernel,
        relax: f64,
        is_real_fluid: bool,
        kinetic_energy: bool,
        use_extended_system: bool,
        row_weight: Option<&'k [f64]>,
        orifice_nodes: &'k [usize],
        x: Vec<f64>,
        trust_region_delta: f64,
    ) -> Self {
        let best = InnerProgress::new(x.clone());
        Newton {
            kernel,
            relax,
            is_real_fluid,
            kinetic_energy,
            use_extended_system,
            row_weight,
            orifice_nodes,
            x,
            col_scale: Vec::new(),
            row_scale: Vec::new(),
            r: Vec::new(),
            r_scaled: Vec::new(),
            res_norm: 0.0,
            j_scaled: Matrix::default(),
            j_shifted: Matrix::default(),
            trust_region_delta,
            best,
            pending_r: None,
            starts_at_warm_start: false,
        }
    }
}

impl Newton<'_> {
    /// Scale the Jacobian `jac` built at the current (x, r): fill `col_scale`, `row_scale`,
    /// `r_scaled` and `j_scaled`.
    ///
    /// Scaling factors depend on X and R, which are fixed during a single
    /// inner-loop iteration.  They are computed once so the PTC retry loop can
    /// reuse them with different Jacobians.  Column scaling by what the column
    /// HOLDS, and row scaling by the conservation law the row expresses — rows
    /// share the column layout (mass rows sit opposite P columns, momentum
    /// opposite ṁ, energy rows opposite the energy block), so one kind lookup
    /// serves both.
    pub(super) fn scale_system(&mut self, jac: &Matrix) {
        let dof = &self.kernel.dof;
        let n_var = dof.n_var;
        self.col_scale = vec![1.0; n_var];
        self.row_scale = vec![1.0; n_var];
        for k in 0..n_var {
            self.col_scale[k] = match dof.kind_of(k) {
                DofKind::P | DofKind::SurfaceGasPressure => {
                    js_max(js_max(1.0, self.x[k].abs()), COLUMN_SCALE_FLOOR_P)
                }
                DofKind::H => js_max(js_max(1e3, self.x[k].abs()), COLUMN_SCALE_FLOOR_H),
                // Absolute temperature is its own characteristic scale.
                DofKind::T => js_max(1.0, self.x[k].abs()),
                DofKind::Mdot | DofKind::ExchangeFlow => {
                    js_max(js_max(1e-6, self.x[k].abs()), COLUMN_SCALE_FLOOR_MDOT)
                }
                // Interface displacement: its stroke length.
                DofKind::Position => js_max(dof.stroke_of(k), self.x[k].abs()),
                // A mass fraction ranges over [0, 1]: its range is its scale.
                DofKind::MassFraction => 1.0,
            };
        }
        for i in 0..n_var {
            self.row_scale[i] = match dof.kind_of(i) {
                // Mass and species mass rows and the tank complementarity
                // rows [kg/s], and the tank diffusion rows [kg/(m²·s)].
                DofKind::P
                | DofKind::MassFraction
                | DofKind::ExchangeFlow
                | DofKind::SurfaceGasPressure => {
                    js_max(js_max(1e-6, self.r[i].abs()), CERTIFY_FLOOR_MASS)
                }
                // Coupled-compressible energy rows are already divided by the
                // node's stagnation-enthalpy throughput in the kernel, so they
                // arrive dimensionless and O(1).  The 1e4 floor the momentum
                // rows need would flatten them against every other row.
                DofKind::T => js_max(1.0, self.r[i].abs()),
                DofKind::H => {
                    if self.kernel.use_coupled_h {
                        js_max(1.0, self.r[i].abs())
                    } else {
                        js_max(js_max(1.0, self.r[i].abs()), CERTIFY_FLOOR_POWER)
                    }
                }
                // Momentum rows and interface force balances [Pa].
                DofKind::Mdot | DofKind::Position => {
                    js_max(js_max(1.0, self.r[i].abs()), CERTIFY_FLOOR_POWER)
                }
            };
        }
        self.r_scaled = self
            .r
            .iter()
            .zip(&self.row_scale)
            .map(|(v, s)| v / s)
            .collect();
        self.j_scaled.reset(n_var, n_var);
        for (i, row) in jac.rows().enumerate() {
            for k in 0..n_var {
                self.j_scaled[(i, k)] = (row[k] * self.col_scale[k]) / self.row_scale[i];
            }
        }
    }

    /// Residual norm used for stopping and step acceptance: ‖R‖₂ with the
    /// mass-flow rows weighted (mixed units; see the module documentation of
    /// `step` on why this is only a stopping rule, not a certification).
    pub(super) fn merit_norm(&self, r: &[f64]) -> f64 {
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
    /// step, the scaled step and whether the scaled Jacobian actually solved
    /// was the shifted copy `j_shifted` (PTC shift and/or singular-column
    /// regularisation, which are part of this step's linear model) rather
    /// than `j_scaled`.
    pub(super) fn scale_and_solve(&mut self, ptc_tau: Option<f64>) -> (Vec<f64>, Vec<f64>, bool) {
        let n_var = self.kernel.dof.n_var;
        let mut shifted = false;
        // Genuine PTC: add 1/Δτ to scaled diagonals that are
        // structurally small or zero (pressure mass-balance rows and any
        // stiff momentum rows).  Well-conditioned rows (|diag| >= 1) are
        // left untouched so easy problems keep their fast Newton path.
        // The shift goes into a COPY: `j_scaled` is reused by the next retry, and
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
            self.j_shifted.copy_from(&self.j_scaled);
            shifted = true;
            for i in 0..n_var {
                if self.j_scaled[(i, i)].abs() < 1.0 {
                    // A species row is a mass row of one species: the same
                    // storage sign.
                    let kind = self.kernel.dof.kind_of(i);
                    self.j_shifted[(i, i)] +=
                        (if kind == DofKind::P || kind == DofKind::MassFraction {
                            -1.0
                        } else {
                            1.0
                        }) / tau;
                }
            }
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
            if self.kernel.dof.kind_of(k) != DofKind::P {
                continue;
            }
            let mut col_max = 0.0;
            for i in 0..n_var {
                let v = self.j_scaled[(i, k)].abs();
                if v > col_max {
                    col_max = v;
                }
            }
            if col_max < 1e-14 {
                if !shifted {
                    self.j_shifted.copy_from(&self.j_scaled);
                    shifted = true;
                }
                self.j_shifted[(k, k)] = -1.0;
            }
        }
        let rhs: Vec<f64> = self.r_scaled.iter().map(|v| -v).collect();
        let j_solved = if shifted {
            &self.j_shifted
        } else {
            &self.j_scaled
        };
        let dy = solve_dense(j_solved, &rhs);
        let dx: Vec<f64> = dy.iter().zip(&self.col_scale).map(|(v, s)| v * s).collect();
        (dx, dy, shifted)
    }
}
