//! The scaled Newton system of one inner iteration.

use crate::solver::dof_map::DofKind;
use crate::solver::kernel::NewtonKernel;
use crate::solver::linalg::{norm2, solve_dense};

/// Inner-loop linearisation state shared by the step-trial helpers.
pub(super) struct Newton<'k> {
    pub(super) kernel: &'k mut NewtonKernel,
    pub(super) relax: f64,
    pub(super) is_real_fluid: bool,
    pub(super) kinetic_energy: bool,
    pub(super) use_extended_system: bool,
    pub(super) row_weight: Option<Vec<f64>>,
    pub(super) orifice_nodes: Vec<usize>,
    pub(super) x: Vec<f64>,
    pub(super) sx: Vec<f64>,
    pub(super) sr: Vec<f64>,
    pub(super) r: Vec<f64>,
    pub(super) rscaled: Vec<f64>,
    pub(super) res_norm: f64,
    pub(super) jscaled: Vec<Vec<f64>>,
    pub(super) trust_region_delta: f64,
}

impl Newton<'_> {
    /// Residual norm used for stopping and step acceptance: ‖R‖₂ with the
    /// mass-flow rows weighted.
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
    /// step, the scaled step and the scaled Jacobian actually solved
    /// (including the PTC shift, which is part of this step's linear model).
    pub(super) fn scale_and_solve(
        &self,
        ptc_tau: Option<f64>,
    ) -> (Vec<f64>, Vec<f64>, Option<Vec<Vec<f64>>>) {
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
}
