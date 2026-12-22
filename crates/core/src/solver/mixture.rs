//! Solver support of `realMixture` nodes: the admissible set of the
//! mass-fraction unknowns and the flow direction a mixture may take.
//!
//! An internal mixture node of N components carries Y_1 … Y_{N−1} as Newton
//! unknowns (`dof_map`); Y_N = 1 − Σ Y_k is implied, so Σ Y = 1 holds by
//! construction.  The property layer (`fluids::real_mixture`) refuses a
//! negative fraction, so a Newton trial is projected back onto the simplex
//! before it is evaluated.

use super::types::{SolverContext, SolverError, SolverResult, StepState};

/// Euclidean projection of `y` onto the probability simplex
/// {y : y_k ≥ 0, Σ y_k = 1}, in place: y_k ← max(y_k − θ, 0) with the θ
/// that restores the sum, found from the sorted values (Held, Wolfe &
/// Crowder, Math. Programming 6:62–88, 1974; the sort form is Duchi et al.,
/// ICML 2008, Fig. 1).  The projection is the nearest admissible
/// composition to the trial, so a step that leaves the simplex in one
/// component keeps its direction in the others; for N = 2 it is the clamp
/// of Y_1 to \[0, 1\].
pub fn project_to_simplex(y: &mut [f64]) {
    let mut u: Vec<f64> = y.to_vec();
    u.sort_by(|a, b| b.total_cmp(a));
    let mut cum = 0.0;
    let mut theta = 0.0;
    for (j, &v) in u.iter().enumerate() {
        cum += v;
        let t = (cum - 1.0) / (j + 1) as f64;
        if v - t > 0.0 {
            theta = t;
        }
    }
    for v in y.iter_mut() {
        let shifted = *v - theta;
        *v = if shifted > 0.0 { shifted } else { 0.0 };
    }
}

/// Project the free mass fractions `free` = Y_1 … Y_{N−1} of one node onto
/// the simplex when the trial left it (a fraction below 0 or the implied
/// Y_N below 0), and leave an admissible trial untouched.  After the
/// projection Y_N is recomputed as 1 − Σ free by the caller, so the
/// rounding of that sum is guarded: a negative remainder is taken from the
/// largest free fraction, which makes Y_N exactly 0.
pub fn project_free_fractions(free: &mut [f64]) {
    let last = 1.0 - free.iter().sum::<f64>();
    if free.iter().all(|&v| v >= 0.0) && last >= 0.0 {
        return;
    }
    let mut full: Vec<f64> = free.to_vec();
    full.push(last);
    project_to_simplex(&mut full);
    free.copy_from_slice(&full[..free.len()]);
    let rem = 1.0 - free.iter().sum::<f64>();
    if rem < 0.0
        && let Some(k) = (0..free.len()).max_by(|&a, &b| free[a].total_cmp(&free[b]))
    {
        free[k] += rem;
    }
}

/// Fail when a published state sends a mixture into an internal node of a
/// pure component fluid ([`SolverError::MixtureIntoPureNode`]): that node
/// has no composition unknowns, so the species the mixture carries in would
/// leave every balance.  Any flow in that direction counts.  A boundary of
/// the component absorbs the flow as a sink and is allowed.
pub fn check_mixture_outflows(ctx: &SolverContext, state: &StepState) -> SolverResult<()> {
    if ctx.mixtures.is_empty() {
        return Ok(());
    }
    for (j, b) in ctx.branches.iter().enumerate() {
        let mdot = state.mdots[j];
        let (src, dst) = if mdot > 0.0 {
            (b.from_idx, b.to_idx)
        } else if mdot < 0.0 {
            (b.to_idx, b.from_idx)
        } else {
            continue;
        };
        if ctx.node_mixture[src].is_some()
            && ctx.node_mixture[dst].is_none()
            && ctx.nodes[dst].internal.is_some()
        {
            let key = &ctx.node_fluid_key[dst];
            return Err(SolverError::MixtureIntoPureNode {
                branch: b.id.clone(),
                from: ctx.nodes[src].id.clone(),
                node: ctx.nodes[dst].id.clone(),
                fluid: if key.is_empty() {
                    "default".to_string()
                } else {
                    key.clone()
                },
                mdot: mdot.abs(),
            });
        }
    }
    Ok(())
}
