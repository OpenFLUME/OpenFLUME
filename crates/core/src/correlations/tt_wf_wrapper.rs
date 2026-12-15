//! TT-WF — proposed two-temperature / wetted-fraction chilldown closure
//! (port of `correlations/ttWfWrapper.ts`; [`crate::tt_wf`] is the pure local
//! model).
//!
//! This module is the fluid-bound wrapper plus the ACCEPTED-STEP state
//! lifecycle — the exact analogue of the D-H latch discipline in
//! `darr_hartwig_wrapper`:
//!  - [`tt_wf_heat_flux`] / [`evaluate_tt_wf_conductor`] (h-map refresh, inside
//!    solves): read the frozen accepted state and evaluate the flux/h_eff map
//!    with dt = 0 (the proposed state is discarded — nothing outlives the
//!    call);
//!  - [`update_tt_wf_states`]: called ONLY at step boundaries (t = 0
//!    memoryless init; once per ACCEPTED transient step with the accepted
//!    dt).  This is the ONLY place `TtWfSharedState::state` is mutated.
//!    Rejected adaptive trial steps and aborted runs never reach it.

use std::f64::consts::PI;

use indexmap::IndexMap;

use super::dh_sat_bundle::assemble_dh_sat_bundle;
use super::mass_flux::{conductor_fluid, mass_flux_at_node};
use super::types::{
    CorrelationConductor, CorrelationCtx, CorrelationState, TtWfRegimeLabel, TtWfSharedState,
    TtWfStepSnapshot,
};
use crate::dar_hartwig::darr_hartwig_wet_temperature;
use crate::diagnostics::record_tt_wf_evaluation;
use crate::fluids::{FluidModel, FluidModelExt, FluidResult};
use crate::schema::CorrelationModel;
use crate::tt_wf::{
    TTWF_INITIAL_STATE, TtWfEvaluateArgs, TtWfInvalidInput, TtWfOutcome, TtWfParamsPartial,
    TtWfState, TtWfWallContext, evaluate_tt_wf, init_tt_wf_state, tt_wf_evaluation_summary,
};

pub struct TtWfHeatFluxArgs<'a> {
    pub p: f64,
    /// Fluid-node specific enthalpy \[J/kg\].
    pub h_node: f64,
    /// Fluid-node bulk temperature \[K\] (conductor reference).
    pub t_node: f64,
    /// Wall temperature \[K\].
    pub tw: f64,
    /// kg/m²·s (≥ 0, magnitude — the local model has no direction).
    pub g: f64,
    /// m.
    pub d: f64,
    /// m, distance from quench front (pre-floor; floor+count inside).
    pub l: f64,
    /// Re_l,in override (else local-G estimate).
    pub inlet_liquid_reynolds: Option<f64>,
    /// m, Δz of the subcell segment.
    pub segment_length: f64,
    /// Wall energy context (m′_wall, H_s).
    pub wall: TtWfWallContext<'a>,
    /// ACCEPTED state — read-only.
    pub state: TtWfState,
    /// Per-conductor physical params (defaults else).
    pub params: Option<TtWfParamsPartial>,
    /// s — accepted-step size for the state proposal.  Pass 0 for a
    /// flux-only evaluation (h-map refresh inside a solve: the proposal is
    /// discarded).
    pub dt: f64,
}

fn invalid(reason: impl Into<String>) -> TtWfInvalidInput {
    TtWfInvalidInput {
        reason: reason.into(),
    }
}

/// Assemble the property bundle and evaluate the TT-WF closure.  Never panics
/// into the solver and never returns a non-finite flux/h: any property failure
/// or invalid input comes back as `Err` (caller substitutes the fallback h
/// floor and counts it).
pub fn tt_wf_heat_flux(fluid: &dyn FluidModel, args: &TtWfHeatFluxArgs<'_>) -> TtWfOutcome {
    let bundle = match assemble_dh_sat_bundle(fluid, args.p) {
        Ok(Some(b)) => b,
        Ok(None) => return Err(invalid("saturation property failure")),
        Err(e) => return Err(invalid(e.to_string())),
    };
    let sat = bundle.sat;
    // Re_l,in: configured value (one global per pipe) or local-G estimate.
    let re_lin = args
        .inlet_liquid_reynolds
        .unwrap_or((args.g * args.d) / sat.muf);
    let vapor = |t: f64| bundle.vapor.props(t);
    let outcome = evaluate_tt_wf(&TtWfEvaluateArgs {
        sat: &sat,
        vapor_props: &vapor,
        tw: args.tw,
        t_node: args.t_node,
        h_node: args.h_node,
        g: args.g,
        d: args.d,
        l: args.l,
        re_lin,
        segment_length: args.segment_length,
        dt: args.dt,
        state: args.state,
        wall: args.wall,
        params: args.params,
    });
    if let Some(e) = bundle.vapor.take_error() {
        return Err(invalid(e.to_string()));
    }
    if let Ok(r) = &outcome
        && (!r.h_eff.is_finite() || !r.q_bar.is_finite())
    {
        return Err(invalid("non-finite flux/hEff"));
    }
    outcome
}

/// Quench-front axial coordinate for the TT-WF L bookkeeping: the most
/// downstream axial position whose ACCEPTED latch is rewetted (mirrors the D-H
/// convention, SPEC §3.4).  `-∞` when nothing is latched yet.  Reads the
/// frozen accepted states — call BEFORE mutating any of them.
pub fn tt_wf_quench_front_z(shared: &TtWfSharedState) -> f64 {
    let mut z_qf = f64::NEG_INFINITY;
    for (id, st) in &shared.state {
        if !st.rewet_latched {
            continue;
        }
        if let Some(&zp) = shared.axial_position.get(id)
            && zp > z_qf
        {
            z_qf = zp;
        }
    }
    z_qf
}

/// Assemble the per-conductor local state and evaluate the TT-WF closure.
/// Shared by the h-map path (via `evaluate_convection_h`) and the commit path.
/// L = z − z_qf uses the supplied (frozen) front coordinate.
///
/// `Err` only out of the unguarded `enthalpy_pt` of the no-node-enthalpy
/// path (the TypeScript lets that throw); the closure itself reports through
/// the inner [`TtWfOutcome`].
#[allow(clippy::too_many_arguments)]
pub fn evaluate_tt_wf_conductor(
    ctx: &CorrelationCtx,
    cond: &CorrelationConductor,
    state: &CorrelationState,
    fluid: &dyn FluidModel,
    shared: &TtWfSharedState,
    accepted: TtWfState,
    z_qf: f64,
    dt: f64,
) -> FluidResult<TtWfOutcome> {
    let Some(corr) = cond.correlation.as_ref() else {
        return Ok(Err(invalid(
            "missing wall temperature/context or segmentLength",
        )));
    };
    let fluid_node_id = if ctx.node_map.contains_key(&cond.from) {
        &cond.from
    } else {
        &cond.to
    };
    let wall_node_id = if *fluid_node_id == cond.from {
        &cond.to
    } else {
        &cond.from
    };
    let tw = state
        .solid_t
        .as_ref()
        .and_then(|m| m.get(wall_node_id))
        .copied();
    let wall = shared.wall.get(&cond.id);
    let (Some(tw), Some(wall), Some(segment_length)) = (tw, wall, corr.segment_length) else {
        // validate makes this unreachable (solid wall endpoint with thermal
        // mass + segmentLength are required); loud, never silently repaired.
        return Ok(Err(invalid(
            "missing wall temperature/context or segmentLength",
        )));
    };
    let p = state.node_p.get(fluid_node_id).copied().unwrap_or(1e5);
    let t_node = state.node_t.get(fluid_node_id).copied().unwrap_or(300.0);
    let h_node_raw = state
        .node_h
        .as_ref()
        .and_then(|m| m.get(fluid_node_id))
        .copied();
    let h_node = match h_node_raw {
        Some(h) => fluid.clamp_to_valid_ph(p, h).1,
        None => fluid.enthalpy_pt(p, t_node)?,
    };
    // ttWf is a named model: validate requires a positive diameter.
    let d = corr.named_diameter();
    let flow_area = corr.flow_area.unwrap_or((PI / 4.0) * d * d);
    let g = mass_flux_at_node(fluid_node_id, &ctx.branches, &state.mdots) / flow_area;
    let z = corr.axial_position.unwrap_or(0.0);
    let l = if z_qf > f64::NEG_INFINITY {
        z - z_qf
    } else {
        z
    };
    Ok(tt_wf_heat_flux(
        fluid,
        &TtWfHeatFluxArgs {
            p,
            h_node,
            t_node,
            tw,
            g,
            d,
            l,
            inlet_liquid_reynolds: corr.inlet_liquid_reynolds,
            segment_length,
            wall: wall.as_context(),
            state: accepted,
            params: Some(TtWfParamsPartial {
                front_energy_factor: corr.front_energy_factor,
                rewet_hysteresis_offset_k: corr.rewet_hysteresis_offset_k,
            }),
            dt,
        },
    ))
}

/// Diagnostics-only snapshot from an evaluation outcome (regime label of the
/// area-dominant side at the COMMITTED fWet).
fn tt_wf_snapshot_from(
    outcome: &TtWfOutcome,
    committed: TtWfState,
    fallback: TtWfRegimeLabel,
) -> TtWfStepSnapshot {
    let mut regime = fallback;
    if let Ok(r) = outcome {
        regime = if committed.f_wet >= 0.5 {
            r.wet_regime
        } else {
            r.dry_regime
        };
    }
    TtWfStepSnapshot {
        f_wet: committed.f_wet,
        rewet_latched: committed.rewet_latched,
        regime,
    }
}

/// THE TT-WF accepted-step state lifecycle (Phase-2 integration).
///
/// Call ONLY at time-step boundaries:
///  - `dt == None`: t = 0 memoryless initialization (Phase-1 contract):
///    a wall at/below T_wet(G, P) starts wetted (f = 1, latched); a hotter
///    wall starts UNWETTED (f = 0, unlatched) — never arbitrarily wet.
///  - `dt = Some(accepted step size)`: evaluate the closure ONCE per conductor
///    at the accepted local state and commit the proposed fWet/latch.  A
///    failed evaluation keeps the previous state (robustness, as the D-H
///    latch) and is counted via `record_tt_wf_evaluation` (invalidInput).
///
/// NEVER call from inside a solve: the state is frozen through all
/// Newton/Picard iterations and rejected adaptive trials.  L (quench-front
/// distance) uses the START-of-step accepted latches (frozen step-level
/// semantics, exactly the D-H latch bookkeeping).
///
/// D-H validity clamps of the evaluation are NOT mapped here — they are
/// counted on the h-map path (`evaluate_convection_h`), which evaluates the
/// same accepted state at the end of the step.  TT-WF-specific counters
/// (fWetClamp/latch/limiter/invalidInput) are mapped HERE, once per accepted
/// step, so the counters track accepted-time events only.
///
/// Returns one snapshot per ttWf conductor (for the transient result's ttWf
/// recording), or `None` when no ttWf state is configured.  `Err` only for an
/// unguarded property failure (see [`evaluate_tt_wf_conductor`]); conductors
/// processed before it keep their committed state, as in the TypeScript.
pub fn update_tt_wf_states(
    ctx: &mut CorrelationCtx,
    conductors: &[CorrelationConductor],
    state: &CorrelationState,
    dt: Option<f64>,
) -> FluidResult<Option<IndexMap<String, TtWfStepSnapshot>>> {
    if ctx.tt_wf.is_none() || !ctx.is_real_fluid {
        return Ok(None);
    }
    // The state store is mutated while the rest of the context is read.
    let mut shared = ctx.tt_wf.take().unwrap_or_default();
    let result = update_tt_wf_states_inner(ctx, &mut shared, conductors, state, dt);
    ctx.tt_wf = Some(shared);
    result.map(Some)
}

fn update_tt_wf_states_inner(
    ctx: &CorrelationCtx,
    shared: &mut TtWfSharedState,
    conductors: &[CorrelationConductor],
    state: &CorrelationState,
    dt: Option<f64>,
) -> FluidResult<IndexMap<String, TtWfStepSnapshot>> {
    let mut snapshots = IndexMap::new();
    // Front coordinate from the START-of-step accepted latches (frozen
    // step-level semantics) — computed before any commit mutates the map.
    let z_qf = tt_wf_quench_front_z(shared);
    for cond in conductors {
        let Some(corr) = &cond.correlation else {
            continue;
        };
        if corr.model != CorrelationModel::TtWf {
            continue;
        }

        let fluid_node_id = if ctx.node_map.contains_key(&cond.from) {
            &cond.from
        } else {
            &cond.to
        };
        let fluid = conductor_fluid(ctx, fluid_node_id);
        if !fluid.capabilities().saturation {
            continue; // analytic node: no ttWf state
        }

        let Some(dt) = dt else {
            // ── t = 0 memoryless initialization (no counters: not a step) ──
            let mut init = TTWF_INITIAL_STATE;
            let wall_node_id = if *fluid_node_id == cond.from {
                &cond.to
            } else {
                &cond.from
            };
            let tw = state
                .solid_t
                .as_ref()
                .and_then(|m| m.get(wall_node_id))
                .copied();
            if let Some(tw) = tw {
                let p = state.node_p.get(fluid_node_id).copied().unwrap_or(1e5);
                let d = corr.named_diameter();
                let flow_area = corr.flow_area.unwrap_or((PI / 4.0) * d * d);
                let g = mass_flux_at_node(fluid_node_id, &ctx.branches, &state.mdots) / flow_area;
                let t_wet = (|| {
                    let sat = fluid.saturation(p).ok()?;
                    let sigma = fluid.surface_tension(p).ok()?;
                    Some(
                        darr_hartwig_wet_temperature(
                            g,
                            d,
                            sat.rhof,
                            sigma,
                            fluid.critical_temperature(),
                        )
                        .t_wet,
                    )
                })();
                // property failure at t=0: hot/dry default
                if let Some(t_wet) = t_wet {
                    init = init_tt_wf_state(tw, t_wet);
                }
            }
            shared.state.insert(cond.id.clone(), init);
            // Regime label from a counters-free dt = 0 evaluation (diagnostics only).
            let outcome =
                evaluate_tt_wf_conductor(ctx, cond, state, fluid, shared, init, z_qf, 0.0)?;
            let fallback = shared
                .last_snapshot
                .get(&cond.id)
                .map_or(TtWfRegimeLabel::Fb, |s| s.regime);
            let snap = tt_wf_snapshot_from(&outcome, init, fallback);
            shared.last_snapshot.insert(cond.id.clone(), snap);
            snapshots.insert(cond.id.clone(), snap);
            continue;
        };

        // ── accepted-step commit: exactly once per conductor per accepted step ──
        let prev = shared
            .state
            .get(&cond.id)
            .copied()
            .unwrap_or(TTWF_INITIAL_STATE);
        let outcome = evaluate_tt_wf_conductor(ctx, cond, state, fluid, shared, prev, z_qf, dt)?;
        // TT-WF-specific counters (accepted-time events)
        record_tt_wf_evaluation(&tt_wf_evaluation_summary(&outcome));
        let committed = match &outcome {
            Ok(r) => r.proposed_state,
            Err(_) => prev,
        };
        if outcome.is_ok() {
            shared.state.insert(cond.id.clone(), committed);
        }
        let fallback = shared
            .last_snapshot
            .get(&cond.id)
            .map_or(TtWfRegimeLabel::Fb, |s| s.regime);
        let snap = tt_wf_snapshot_from(&outcome, committed, fallback);
        shared.last_snapshot.insert(cond.id.clone(), snap);
        snapshots.insert(cond.id.clone(), snap);
    }
    Ok(snapshots)
}
