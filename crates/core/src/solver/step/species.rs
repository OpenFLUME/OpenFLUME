//! Species transport and the operator-split reaction sub-step.

use crate::fluids::MixtureFluidModel;
use std::sync::Arc;

use crate::chemistry::make_chemistry_rhs;
use crate::fluids::MassFractions;
use crate::js_compat::{js_max, js_min};
use crate::stiff_ode::{Bdf1Options, integrate_bdf1};

use crate::schema::NodeId;
use crate::solver::types::{SolverContext, StepState};

/// Species transport update (operator-split, once per outer iteration):
/// upwind advection of the mass fractions at the inner Newton's ṁ, implicit
/// in the node mass for transient (frozen at the step-start composition),
/// explicit mixing balance for steady.  Renormalises to ΣY = 1.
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
        let v = ctx.nodes[node].volume;
        let m = state.node_rho[node] * v;
        let frozen: &StepState = match (dt, prev_state) {
            (Some(_), Some(p)) => p,
            _ => state,
        };
        let mut y_new = vec![0.0; sp_names.len()];
        if let (Some(dt), Some(_)) = (dt, prev_state) {
            let denom = m / dt + sum_out;
            if denom > 1e-30 {
                for (k, sp) in sp_names.iter().enumerate() {
                    y_new[k] = ((m / dt) * y_of(frozen, node, sp) + sum_in_y[k]) / denom;
                }
            } else {
                for (k, sp) in sp_names.iter().enumerate() {
                    y_new[k] = y_of(frozen, node, sp);
                }
            }
        } else if sum_out > 1e-30 {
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

thread_local! {
    static FORCE_CHEMISTRY_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test hook (the TS suite mocks `integrateBDF1`): make every reaction
/// sub-step integration on this thread fail, as a stiff integrator exceeding
/// its step budget would.  Not part of the public API.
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
