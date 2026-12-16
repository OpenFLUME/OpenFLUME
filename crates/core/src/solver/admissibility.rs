//! Transonic second-law admissibility audit (`solver/admissibility.ts`,
//! settings.transonicAdmissibility).
//!
//! Applies to CENTRAL-scheme solves only.  The central momentum-flux
//! discretization is an exact integral balance, so besides the physical root
//! it admits discrete "expansion shock" roots (a branch jumping from a
//! subsonic donor endpoint to a supersonic downwind endpoint away from an area
//! minimum).  What distinguishes such a root is the SECOND LAW.  Per audited
//! ideal-gas branch:
//!
//! ```text
//!   Δs = cp·ln(T_dwn/T_don) − R·ln(P_dwn/P_don)   [static endpoint states]
//! ```
//!
//! must satisfy Δs ≥ allowance − tol, where allowance = min(Q̇_in, 0)/(|ṁ|·T_dwn)
//! (heat EXTRACTED at the downwind node legitimately lowers entropy) and
//! tol = TOL_BASE_R·R away from sonic crossings, TOL_NEAR_SONIC_R·R for
//! branches touching the one-hop neighbourhood of a static area minimum.  A
//! second, kinematic test flags any subsonic → supersonic crossing away from
//! an area minimum (quasi-1-D flow with friction ≥ 0 and heating ≥ 0 can cross
//! M = 1 only where dA/dx ≥ 0 just past an area minimum).
//!
//! The audit never touches the residuals: it is ROOT SELECTION.  The steady
//! driver re-seeds a violating root and re-solves the SAME unmodified system.

use crate::math::DetMath;
use std::collections::{HashMap, HashSet};

use super::conductor_h::compute_conductor_h_map;
use super::thermal::compute_conductor_heat_rate;
use super::types::{MomentumClosure, SolverContext, SolverResult, StepState, TempRef};
use crate::components::Pump;
use crate::fluids::FluidModelExt;
use crate::js_compat::js_min;
use crate::schema::{BranchId, NodeId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViolationKind {
    Entropy,
    SonicCrossing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdmissibilityViolation {
    pub branch_id: BranchId,
    pub donor: NodeId,
    pub downwind: NodeId,
    pub donor_idx: usize,
    pub downwind_idx: usize,
    /// Flow entropy change donor → downwind \[J/(kg·K)\].
    pub delta_s: f64,
    /// Cooling allowance (≤ 0).
    pub allowance: f64,
    pub tolerance: f64,
    pub kind: ViolationKind,
    pub mach_donor: f64,
    pub mach_downwind: f64,
    /// Root-selection defect (> 0).
    pub defect: f64,
}

/// Entropy-defect tolerances in units of R.  Measured anchors on the thruster
/// grid: physical sonic-cell smear 0.035·R, shallowest observed artifact
/// 0.108·R.
const TOL_NEAR_SONIC_R: f64 = 0.05;
const TOL_BASE_R: f64 = 0.015;
const MDOT_FLOOR: f64 = 1e-9;

/// Total defect — the root-selection score (0 = fully admissible).
pub fn violation_score(violations: &[AdmissibilityViolation]) -> f64 {
    let mut s = 0.0;
    for v in violations {
        s += v.defect;
    }
    s
}

fn area_at(ctx: &SolverContext, j: usize, node: usize) -> Option<f64> {
    let b = &ctx.branches[j];
    let a = b.component.area()?;
    Some(if node == b.from_idx {
        a
    } else {
        b.component.area_out().unwrap_or(a)
    })
}

fn opens_wider(ctx: &SolverContext, node: usize, area: f64) -> bool {
    for (j, b) in ctx.branches.iter().enumerate() {
        if b.from_idx != node && b.to_idx != node {
            continue;
        }
        if let Some(a) = area_at(ctx, j, node)
            && a > area * (1.0 + 1e-9)
        {
            return true;
        }
    }
    false
}

/// Static area minima of the areal-branch graph plus their one-hop neighbours.
fn near_sonic_nodes(ctx: &SolverContext) -> HashSet<usize> {
    let mut incident: indexmap::IndexMap<usize, Vec<(f64, f64)>> = indexmap::IndexMap::new();
    let mut neighbors: HashMap<usize, Vec<usize>> = HashMap::new();
    for b in &ctx.branches {
        let Some(area) = b.component.area() else {
            continue;
        };
        let area_out = b.component.area_out().unwrap_or(area);
        for (n, at_node, far, other) in [
            (b.from_idx, area, area_out, b.to_idx),
            (b.to_idx, area_out, area, b.from_idx),
        ] {
            incident.entry(n).or_default().push((at_node, far));
            neighbors.entry(n).or_default().push(other);
        }
    }
    let mut near = HashSet::new();
    for (n, list) in &incident {
        // Strict local minimum: no incident branch narrows away from the node
        // and at least one widens away from it.
        if list.len() >= 2
            && list.iter().all(|(a, f)| a <= f)
            && list.iter().any(|(a, f)| *a < f * (1.0 - 1e-9))
        {
            near.insert(*n);
            for nb in neighbors.get(n).into_iter().flatten() {
                near.insert(*nb);
            }
        }
    }
    near
}

/// Audit every ideal-gas areal branch of a converged state against the second
/// law.  Returns the violating branches (empty ⇔ admissible root).
pub fn audit_second_law(
    ctx: &SolverContext,
    state: &StepState,
) -> SolverResult<Vec<AdmissibilityViolation>> {
    let near_sonic = near_sonic_nodes(ctx);
    let mut junction_inlets = HashSet::new();
    for jn in &ctx.junctions {
        for idxs in jn.role_branches.values() {
            junction_inlets.extend(idxs.iter().copied());
        }
    }

    // Heat into each fluid node [W] at the converged state.
    let h_map = compute_conductor_h_map(ctx, state, None, None, None)?;
    let mut node_q = vec![0.0; ctx.nodes.len()];
    for (k, cond) in ctx.conductors.iter().enumerate() {
        if matches!(cond.from_ref, TempRef::Missing) || matches!(cond.to_ref, TempRef::Missing) {
            continue;
        }
        let tf = cond.from_ref.temperature(state);
        let tt = cond.to_ref.temperature(state);
        let q = compute_conductor_heat_rate(ctx, k, tf, tt, Some(&h_map), None)?;
        if let TempRef::Fluid(i) = cond.from_ref {
            node_q[i] += -q;
        }
        if let TempRef::Fluid(i) = cond.to_ref {
            node_q[i] += q;
        }
    }
    for (i, q) in node_q.iter_mut().enumerate() {
        let q_in = ctx.heat_input_of_node(i);
        if q_in != 0.0 {
            *q += q_in;
        }
    }

    let mut violations = Vec::new();
    for j in 0..ctx.n_branch {
        let b = &ctx.branches[j];
        if junction_inlets.contains(&j) {
            continue; // unlike fluids meet at the node
        }
        if b.component.area().is_none() {
            continue;
        }
        if b.component.as_any().is::<Pump>()
            || matches!(
                b.closure,
                MomentumClosure::Regulator | MomentumClosure::FlowSource
            )
        {
            continue; // work input / enforced flow — not a passive entropy path
        }
        let fluid = &ctx.branch_fluid[j];
        let (Some(r), Some(gamma)) = (fluid.gas_constant(), fluid.gamma()) else {
            continue;
        };
        let mdot = state.mdots[j];
        if !(mdot.abs() > MDOT_FLOOR) {
            continue;
        }
        let donor = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
        let dwn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
        if ctx.nodes[dwn].internal.is_none() {
            continue;
        }
        let (p_don, p_dwn, t_don, t_dwn) = (
            state.node_p[donor],
            state.node_p[dwn],
            state.node_t[donor],
            state.node_t[dwn],
        );
        if !(p_don > 0.0) || !(p_dwn > 0.0) || !(t_don > 0.0) || !(t_dwn > 0.0) {
            continue;
        }
        let cp = (gamma * r) / (gamma - 1.0);
        let delta_s = cp * (t_dwn / t_don).dln() - r * (p_dwn / p_don).dln();
        let allowance = js_min(node_q[dwn], 0.0) / (mdot.abs() * t_dwn);
        let touches_throat = near_sonic.contains(&donor) || near_sonic.contains(&dwn);
        let tolerance = (if touches_throat {
            TOL_NEAR_SONIC_R
        } else {
            TOL_BASE_R
        }) * r;

        // Always present: branches without a flow area were skipped above.
        let (Some(a_don), Some(a_dwn)) = (area_at(ctx, j, donor), area_at(ctx, j, dwn)) else {
            continue;
        };
        let rho_don = state.node_rho[donor];
        let rho_dwn = state.node_rho[dwn];
        let mach_donor = mdot.abs() / (rho_don * a_don * (gamma * r * t_don).sqrt());
        let mach_downwind = mdot.abs() / (rho_dwn * a_dwn * (gamma * r * t_dwn).sqrt());

        let entropy_short = allowance - tolerance - delta_s;
        let crossing = mach_donor < 1.0
            && mach_downwind > 1.0
            && !touches_throat
            && allowance == 0.0
            && !opens_wider(ctx, dwn, a_dwn);
        if entropy_short > 0.0 || crossing {
            violations.push(AdmissibilityViolation {
                branch_id: b.id.clone(),
                donor: ctx.nodes[donor].id.clone(),
                downwind: ctx.nodes[dwn].id.clone(),
                donor_idx: donor,
                downwind_idx: dwn,
                delta_s,
                allowance,
                tolerance,
                kind: if crossing {
                    ViolationKind::SonicCrossing
                } else {
                    ViolationKind::Entropy
                },
                mach_donor,
                mach_downwind,
                defect: crate::js_compat::js_max(entropy_short, 0.0)
                    + if crossing {
                        r * (mach_downwind / mach_donor).dln()
                    } else {
                        0.0
                    },
            });
        }
    }
    Ok(violations)
}

/// Re-seeded warm start from an inadmissible converged root: each violating
/// branch's downwind node is pulled onto its donor's state.
pub fn reseed_inadmissible(
    ctx: &SolverContext,
    state: &StepState,
    violations: &[AdmissibilityViolation],
) -> StepState {
    let mut seeded = state.clone();
    for v in violations {
        if ctx.nodes[v.downwind_idx].internal.is_none() {
            continue;
        }
        let (d, w) = (v.donor_idx, v.downwind_idx);
        seeded.node_p[w] = state.node_p[d];
        seeded.node_t[w] = state.node_t[d];
        seeded.node_rho[w] = state.node_rho[d];
        seeded.node_mu[w] = state.node_mu[d];
        if let (Some(sh), Some(h)) = (seeded.node_h.as_mut(), state.h(d)) {
            sh[w] = h;
        }
    }
    seeded
}
