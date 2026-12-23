//! Publishing the inner Newton's solution into the node state.

use crate::fluids::{FluidModelExt, MixtureFluidModel};
use crate::solver::mixture::mixture_state_ph;
use crate::solver::props::safe_state_ph;
use crate::solver::types::{SolverContext, SolverError, SolverResult, StepState};

// ──────────────────────────────────────────────────────────────────────────
// Helpers shared by the outer Picard loop of one attempt
// ──────────────────────────────────────────────────────────────────────────

/// True if any internal node currently sits inside the two-phase dome.
pub(super) fn any_two_phase_node(ctx: &SolverContext, state: &StepState) -> SolverResult<bool> {
    for &node in &ctx.internal_nodes {
        // A mixture node's adapter in `node_fluid` holds its initial
        // composition; its published state is read at its own.
        if ctx.node_mixture[node].is_some() {
            if crate::solver::mixture::mixture_in_dome(ctx, state, node) {
                return Ok(true);
            }
            continue;
        }
        let fluid = &ctx.node_fluid[node];
        if !fluid.capabilities().two_phase {
            continue;
        }
        let h = state.h_or_nan(node);
        let ph = safe_state_ph(&**fluid, state.node_p[node], h)?;
        if matches!(ph.quality, Some(q) if q > 0.0 && q < 1.0) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Publish the derived properties of a P–h state into the node state: T,
/// ρ, μ, and (when tracked) quality and phase.
pub(super) fn publish_ph(state: &mut StepState, node: usize, ph: &crate::fluids::PHState) {
    state.node_t[node] = ph.t;
    state.node_rho[node] = ph.rho;
    state.node_mu[node] = ph.mu;
    if let Some(q) = state.node_quality.as_mut() {
        q[node] = ph.quality;
    }
    if let Some(p) = state.node_phase.as_mut() {
        p[node] = Some(ph.phase);
    }
}

/// Set the node's enthalpy \[J/kg\] if the state tracks one.
pub(super) fn set_h(state: &mut StepState, node: usize, h: f64) {
    if let Some(v) = state.node_h.as_mut() {
        v[node] = h;
    }
}

/// Extended system: h was solved by the inner Newton — publish it and sync
/// the derived properties.  Returns |Δh| for the outer settling test.
pub(super) fn sync_extended_node(
    ctx: &SolverContext,
    state: &mut StepState,
    node: usize,
    p_curr: f64,
    h_curr: f64,
) -> SolverResult<f64> {
    let delta_h = (h_curr - state.h_or_nan(node)).abs();
    set_h(state, node, h_curr);
    let ph = if let Some(m) = ctx.node_mixture[node] {
        // The residual's own flash: the published composition, seeded from
        // the state the solve iterated on, so ρ and T are the values the
        // inner Newton's rows held.
        let y = ctx
            .mixture_y(state, node)
            .ok_or(SolverError::Invariant("mixture node without a composition"))?;
        mixture_state_ph(ctx, state, node, m, p_curr, h_curr, &y)?.ph_state()
    } else {
        safe_state_ph(&*ctx.node_fluid[node], p_curr, h_curr)?
    };
    publish_ph(state, node, &ph);
    Ok(delta_h)
}

/// Refresh the derived properties (ρ, μ [, T, quality, phase]) of every fluid
/// node from the just-published P (+ h or T).  Real-fluid property failures
/// keep the previous values rather than crashing.
pub(super) fn refresh_node_properties(
    ctx: &SolverContext,
    state: &mut StepState,
) -> SolverResult<()> {
    for &node in ctx.internal_nodes.iter().chain(ctx.boundary_nodes.iter()) {
        // An internal mixture node's properties were published from its
        // (P, h, Y) by the residual's own flash (`sync_extended_node`); a
        // second flash seeded from that result would move them by the flash
        // tolerance.  A mixture boundary keeps its composition, the one its
        // adapter holds.
        if ctx.node_mixture[node].is_some() && ctx.nodes[node].internal.is_some() {
            continue;
        }
        let p = state.node_p[node];
        let t = state.node_t[node];
        let fluid = &ctx.node_fluid[node];
        if fluid.capabilities().enthalpy_state {
            let (_, clamped) = fluid.clamp_to_valid_ph(p, state.h_or_nan(node));
            set_h(state, node, clamped);
            if let Ok(ph) = safe_state_ph(&**fluid, p, clamped) {
                state.node_rho[node] = ph.rho;
                state.node_mu[node] = ph.mu;
                state.node_t[node] = ph.t;
                if let Some(q) = state.node_quality.as_mut() {
                    q[node] = ph.quality;
                }
                if let Some(ph_v) = state.node_phase.as_mut() {
                    ph_v[node] = Some(ph.phase);
                }
            }
        } else {
            if ctx.has_species
                && let Some(mix) = &ctx.mixture_fluid
            {
                let y = state.node_y[node].as_deref().cloned().unwrap_or_default();
                state.node_rho[node] = mix.density_mix(p, t, &y);
                state.node_mu[node] = mix.viscosity_mix(p, t, &y);
            } else {
                let pt = fluid.state_pt(p, t)?;
                state.node_rho[node] = pt.rho;
                state.node_mu[node] = pt.mu;
            }
            // Mixed-EOS network: keep the analytic entries of nodeH in
            // lockstep with the just-published T.
            if state.node_h.is_some() {
                let h = fluid.enthalpy_pt(p, t)?;
                set_h(state, node, h);
            }
        }
    }
    Ok(())
}
