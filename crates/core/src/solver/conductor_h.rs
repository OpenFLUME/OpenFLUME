//! Convection-conductor coupling: the effective h map and the step-boundary
//! commits of the correlation/front shared states.
//!
//! The convection coefficient h of each conductor can come from a fixed value
//! or from a correlation evaluated at the current fluid/wall state.
//! [`compute_conductor_h_map`] refreshes those values between outer Picard
//! iterations (h is FROZEN inside each inner Newton solve).  The stateful
//! correlations (darrHartwig latch, ttWf wetted fraction, fluid-front
//! fraction) are advanced ONLY at accepted-step boundaries via
//! [`update_conductor_latches`] / [`update_fluid_front_states`] — see the
//! lifecycle notes on [`SolverContext`] and docs/solver-convergence.md.

use std::collections::HashMap;

use indexmap::IndexMap;

use super::types::{ConductorKind, SolverContext, SolverError, SolverResult, StepState};
use crate::correlations::{
    CorrelationState, FALLBACK_H_FLOOR, TtWfStepSnapshot, evaluate_convection_h,
    update_darr_hartwig_latches, update_tt_wf_states,
};
use crate::diagnostics::{FluidFrontEvent, record_fluid_front_event};
use crate::fluid_front::{
    FluidFrontAdvectionInput, FluidFrontBranch, advect_fluid_front_upwind_be,
};

/// Effective convection h per conductor (indexed like `ctx.conductors`; `None`
/// for non-convection conductors).
pub type HMap = Vec<Option<f64>>;

/// `hMap.get(id) ?? type.h ?? FALLBACK_H_FLOOR` for conductor `k`.
#[inline]
pub fn effective_h(ctx: &SolverContext, h_map: Option<&HMap>, k: usize) -> f64 {
    if let Some(m) = h_map
        && let Some(Some(h)) = m.get(k)
    {
        return *h;
    }
    ctx.conductors[k].literal_h().unwrap_or(FALLBACK_H_FLOOR)
}

/// The minimal state expected by the correlation evaluator.  With
/// `fluid_state`, every FLUID input (node P, T, h, quality, phase, μ and the
/// branch flows) comes from it while the WALL temperatures stay those of
/// `state` — the lagged closure fluid state (settings.closureFluidState).
pub fn build_correlation_state(
    ctx: &SolverContext,
    state: &StepState,
    fluid_state: Option<&StepState>,
) -> CorrelationState {
    let fs = fluid_state.unwrap_or(state);
    let ids = || ctx.nodes.iter().map(|n| n.id.to_string());
    let map = |v: &[f64]| -> HashMap<String, f64> { ids().zip(v.iter().copied()).collect() };
    CorrelationState {
        node_p: map(&fs.node_p),
        node_t: map(&fs.node_t),
        node_h: fs.node_h.as_deref().map(map),
        node_quality: fs
            .node_quality
            .as_ref()
            .map(|v| ids().zip(v.iter().copied()).collect()),
        node_phase: fs.node_phase.as_ref().map(|v| {
            ids()
                .zip(v.iter().map(|p| p.map(|p| p.as_str().to_string())))
                .collect()
        }),
        node_mu: Some(map(&fs.node_mu)),
        mdots: fs.mdots.clone(),
        solid_t: Some(
            ctx.solid_nodes
                .iter()
                .map(|s| s.id.to_string())
                .zip(state.solid_t.iter().copied())
                .collect(),
        ),
    }
}

/// Time-step-level update of the correlation accepted-step states: the
/// darrHartwig rewet-hysteresis latches and the ttWf wetted-fraction/latch
/// states.  Call ONLY at step boundaries: once at t = 0 (memoryless
/// initialization — omit `dt`) and once per ACCEPTED step with the accepted
/// step size.  Returns the per-conductor TT-WF snapshots for result recording
/// (`None` when no ttWf conductor is configured).
pub fn update_conductor_latches(
    ctx: &mut SolverContext,
    state: &StepState,
    dt: Option<f64>,
) -> SolverResult<Option<IndexMap<String, TtWfStepSnapshot>>> {
    let has_dh = ctx.corr.dar_hartwig.is_some();
    let has_tt = ctx.corr.tt_wf.is_some();
    if !has_dh && !has_tt {
        return Ok(None);
    }
    let cs = build_correlation_state(ctx, state, None);
    if has_dh {
        update_darr_hartwig_latches(&mut ctx.corr, &ctx.corr_conductors, &cs);
    }
    if !has_tt {
        return Ok(None);
    }
    update_tt_wf_states(&mut ctx.corr, &ctx.corr_conductors, &cs, dt).map_err(SolverError::from)
}

/// Time-step-level update of the FLUID-FRONT transport state.  Call ONLY at
/// step boundaries, together with [`update_conductor_latches`]: once at t = 0
/// (omit `dt` — warm-filled init, a = 0 everywhere; previous node masses
/// seeded from the IC) and once per ACCEPTED transient step.  With adaptive
/// step doubling `mid_state` is the accepted half-step state and the commit
/// is two half commits along the accepted trajectory.
pub fn update_fluid_front_states(
    ctx: &mut SolverContext,
    state: &StepState,
    dt: Option<f64>,
    mid_state: Option<&StepState>,
) -> Option<IndexMap<String, f64>> {
    let ff = ctx.corr.fluid_front.as_mut()?;
    let node_mass_of = |st: &StepState, id: &str| -> f64 {
        match ctx.node_index.get(id) {
            Some(&i) => st.node_rho[i] * ctx.nodes[i].volume,
            None => 0.0,
        }
    };
    let Some(dt) = dt else {
        // t = 0: warm-filled line — no cryogenic inlet fluid has arrived yet.
        for id in ff.node_ids.clone() {
            ff.a.insert(id.clone(), 0.0);
            ff.prev_mass.insert(id.clone(), node_mass_of(state, &id));
        }
        return Some(ff.a.clone());
    };
    let branches: Vec<FluidFrontBranch<'_>> = ctx
        .branches
        .iter()
        .map(|b| FluidFrontBranch {
            from: b.from.as_str(),
            to: b.to.as_str(),
        })
        .collect();
    let commit_one = |ff: &mut crate::fluid_front::FluidFrontSharedState,
                      end_state: &StepState,
                      sub_dt: f64|
     -> Result<(), ()> {
        let mut mass = IndexMap::new();
        for id in &ff.node_ids {
            mass.insert(id.clone(), node_mass_of(end_state, id));
        }
        let res = advect_fluid_front_upwind_be(&FluidFrontAdvectionInput {
            node_ids: &ff.node_ids,
            branches: &branches,
            mdots: &end_state.mdots,
            mass: &mass,
            prev_mass: &ff.prev_mass,
            a_prev: &ff.a,
            boundary: &ff.boundary,
            dt: sub_dt,
        })
        .map_err(|_| ())?;
        for id in ff.node_ids.clone() {
            ff.a.insert(id.clone(), res.a_next[&id]);
            ff.prev_mass.insert(id.clone(), mass[&id]);
        }
        for _ in 0..res.bounds_clamp_corrections {
            record_fluid_front_event(FluidFrontEvent::BoundsClamp);
        }
        Ok(())
    };
    let ok = match mid_state {
        Some(mid) => commit_one(ff, mid, dt / 2.0).and_then(|_| commit_one(ff, state, dt / 2.0)),
        None => commit_one(ff, state, dt),
    };
    match ok {
        Ok(()) => record_fluid_front_event(FluidFrontEvent::Commit),
        Err(()) => record_fluid_front_event(FluidFrontEvent::InvalidInput),
    }
    Some(ff.a.clone())
}

/// The effective h for every convection conductor from the current state
/// (`computeConductorHMap`).  `t` is the solve time exposed to custom-model h
/// expressions (0 when omitted).  `lagged_fluid_state`
/// (settings.closureFluidState = "lagged"; transient steps only): the
/// start-of-(sub)step state whose FLUID-node quantities feed the
/// correlations, while the wall temperatures still come from `state`.
pub fn compute_conductor_h_map(
    ctx: &SolverContext,
    state: &StepState,
    prev_map: Option<&HMap>,
    t: Option<f64>,
    lagged_fluid_state: Option<&StepState>,
) -> SolverResult<HMap> {
    let mut map: HMap = vec![None; ctx.conductors.len()];
    let cs = if ctx.any_correlation {
        Some(build_correlation_state(ctx, state, lagged_fluid_state))
    } else {
        None
    };
    let empty = CorrelationState::default();
    for (k, cond) in ctx.conductors.iter().enumerate() {
        let ConductorKind::Convection { .. } = cond.kind else {
            continue;
        };
        let cc = cond.correlation_conductor.as_ref().expect(
            "convection conductor has a correlation view (set for every Convection \
conductor by context build)",
        );
        let prev_h = prev_map.and_then(|m| m[k]);
        map[k] = Some(evaluate_convection_h(
            cc,
            &ctx.corr,
            cs.as_ref().unwrap_or(&empty),
            prev_h,
            t,
        )?);
    }
    if !ctx.tanks.is_empty() {
        super::tanks::scale_band_conductors(ctx, state, &mut map);
    }
    Ok(map)
}
