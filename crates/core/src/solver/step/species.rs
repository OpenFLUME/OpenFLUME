//! Species transport and the operator-split reaction sub-step.

use crate::fluids::MixtureFluidModel;
use std::sync::Arc;

use crate::chemistry::make_chemistry_rhs;
use crate::fluids::MassFractions;
use crate::js_compat::{js_max, js_min};
use crate::stiff_ode::{Bdf1Options, integrate_bdf1};

use crate::schema::NodeId;
use crate::solver::linalg::solve_dense_multi;
use crate::solver::matrix::Matrix;
use crate::solver::types::{SolverContext, StepState};

/// Largest departure of ΣY from 1 the transient species update may leave
/// before its rounding guard: the implicit solve conserves every species to
/// rounding, so its compositions sum to 1 to a few ulp scaled by the
/// condition of a diagonally dominant system.  Anything larger is a broken
/// invariant of the update, never a property of the model.
const SUM_Y_ROUNDING: f64 = 1e-12;

/// Species transport update (operator-split, once per outer iteration):
/// upwind advection of the mass fractions at the inner Newton's ṁ, implicit
/// in the composition for transient, explicit mixing balance for steady.
pub(super) fn update_species_transport(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    dt: Option<f64>,
    prev_state: Option<&StepState>,
) {
    if !ctx.has_species {
        return;
    }
    if let (Some(dt), Some(prev)) = (dt, prev_state) {
        update_species_transient(ctx, state, x, dt, prev);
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
        let mut y_new = vec![0.0; sp_names.len()];
        if sum_out > 1e-30 {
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

/// Transient species update: the backward-Euler species balance of every
/// internal node, upwind and implicit in the composition,
///
///   m_i^{n+1} Y_ik = m_i^n Y_ik^n + Δt (Σ_in ṁ Y_k,upwind − Σ_out ṁ Y_ik),
///
/// with m_i^{n+1} = m_i^n + Δt (Σ_in ṁ − Σ_out ṁ), the node's mass balance at
/// the same ṁ.  Substituting it removes the outflow:
///
///   (m_i^n/Δt + Σ_in ṁ) Y_ik − Σ_{j internal upstream} ṁ_ji Y_jk
///       = m_i^n/Δt · Y_ik^n + Σ_{b boundary upstream} ṁ_bi Y_bk,
///
/// one linear system for all internal nodes, one right-hand side per
/// species.  Its matrix is a strictly row-diagonally dominant M-matrix
/// (m^n > 0), so Y ≥ 0, and its row sums equal those of the right-hand side
/// when every Y^n and Y_b sums to 1, so ΣY = 1 holds without
/// renormalization.  Each species is conserved to rounding over the whole
/// network: what leaves one node at Y^{n+1} enters its neighbor at the same
/// Y^{n+1}.  m^{n+1} is the mass the step's flows imply; it equals the
/// published ρV to within the node mass balance the step certifies, so a
/// species balances to Y_k times that imbalance.
///
/// The old-time value Y^n carries the old-time mass m^n.  With m^{n+1} on
/// it the update gains (m^{n+1} − m^n)·Y^n each step, a species error of
/// first order in Δt that a renormalization to ΣY = 1 hides.
fn update_species_transient(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    dt: f64,
    prev: &StepState,
) {
    let n_int = ctx.n_int;
    let sp_names = &ctx.species_names;
    let n_sp = sp_names.len();
    let y_of = |st: &StepState, node: usize, sp: &str| -> f64 {
        st.node_y[node]
            .as_ref()
            .and_then(|y| y.get(sp).copied())
            .unwrap_or(0.0)
    };
    let mut row_of = vec![None; ctx.nodes.len()];
    for (i, &node) in ctx.internal_nodes.iter().enumerate() {
        row_of[node] = Some(i);
    }
    let mut a = Matrix::square(n_int);
    let mut rhs = Matrix::zeros(n_int, n_sp);
    for (i, &node) in ctx.internal_nodes.iter().enumerate() {
        let storage = prev.node_rho[node] * ctx.nodes[node].volume / dt;
        a[(i, i)] = storage;
        for (k, sp) in sp_names.iter().enumerate() {
            rhs[(i, k)] = storage * y_of(prev, node, sp);
        }
        for &j in &ctx.incident_branches[node] {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            let (upstream, inflow) = if b.to_idx == node && mdot > 0.0 {
                (b.from_idx, mdot)
            } else if b.from_idx == node && mdot < 0.0 {
                (b.to_idx, -mdot)
            } else {
                continue;
            };
            a[(i, i)] += inflow;
            match row_of[upstream] {
                Some(u) => a[(i, u)] -= inflow,
                None => {
                    for (k, sp) in sp_names.iter().enumerate() {
                        rhs[(i, k)] += inflow * y_of(state, upstream, sp);
                    }
                }
            }
        }
    }
    let y = solve_dense_multi(&a, &rhs);
    for (i, &node) in ctx.internal_nodes.iter().enumerate() {
        let mut sum_y = 0.0;
        for k in 0..n_sp {
            sum_y += y[(i, k)];
        }
        debug_assert!(
            (sum_y - 1.0).abs() < SUM_Y_ROUNDING,
            "species update left ΣY = {sum_y} at node {}",
            ctx.nodes[node].id
        );
        let mut rec = MassFractions::new();
        for (k, sp) in sp_names.iter().enumerate() {
            // Rounding guard only: Y ≥ 0 and ΣY = 1 hold exactly in exact
            // arithmetic (SUM_Y_ROUNDING).
            rec.insert(sp.clone(), js_max(0.0, js_min(1.0, y[(i, k)] / sum_y)));
        }
        state.node_y[node] = Some(Arc::new(rec));
    }
}

thread_local! {
    static FORCE_CHEMISTRY_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test hook: make every reaction sub-step integration on this thread fail, as
/// a stiff integrator exceeding its step budget would.  Not part of the public
/// API.
#[doc(hidden)]
pub fn set_force_chemistry_failure(on: bool) {
    FORCE_CHEMISTRY_FAILURE.with(|c| c.set(on));
}

/// Operator-split reaction sub-step: after the transport solve of a step,
/// integrate the Arrhenius kinetics at every internal node over dt with the
/// node's post-transport (P, Y, T) as the initial condition.  Returns the ids
/// of nodes whose stiff integration FAILED (the caller must not certify).
pub(super) fn run_chemistry_sub_step(
    ctx: &SolverContext,
    state: &mut StepState,
    dt: Option<f64>,
) -> Vec<NodeId> {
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
