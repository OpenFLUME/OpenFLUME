//! Darr–Hartwig 2020 LH2 set — fluid-bound wrapper + step-level latch update
//! (port of `correlations/darrHartwigWrapper.ts`).
//!
//! The pure algebra lives in [`crate::dar_hartwig`] (every constant cited to
//! the spec); this section only assembles the property bundle from a real
//! fluid and maps results onto the conductor framework.  See that module's
//! header for the h_eff-secant integration contract, the blends, and the latch
//! design.

use std::f64::consts::PI;

use super::dh_sat_bundle::assemble_dh_sat_bundle;
use super::mass_flux::{conductor_fluid, mass_flux_at_node};
use super::types::{CorrelationConductor, CorrelationCtx, CorrelationState, DhLatchEntry};
use crate::dar_hartwig::{
    DH_HYSTERESIS, DhEvaluateArgs, DhResult, darr_hartwig_wet_temperature, evaluate_darr_hartwig,
};
use crate::fluids::{FluidModel, FluidModelExt};
use crate::schema::CorrelationModel;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DarrHartwigHeatFluxArgs {
    pub p: f64,
    /// Fluid-node specific enthalpy [J/kg] (x_e from enthalpy).
    pub h_node: f64,
    /// Fluid-node bulk temperature \[K\] (conductor reference).
    pub t_node: f64,
    /// Wall temperature \[K\].
    pub tw: f64,
    /// kg/m²·s.
    pub g: f64,
    /// m.
    pub d: f64,
    /// m, distance from quench front (pre-floor; floor+count inside).
    pub l: f64,
    /// Re_l,in override (else local-G estimate).
    pub inlet_liquid_reynolds: Option<f64>,
    /// Frozen step-level rewet latch.
    pub latched: bool,
}

/// A failed Darr–Hartwig evaluation (any property failure, invalid saturation
/// state, or non-finite result).  The caller substitutes the fallback h floor
/// and counts it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct DarrHartwigHeatFluxFailure {
    pub reason: String,
}

pub type DarrHartwigHeatFluxOutcome = Result<DhResult, DarrHartwigHeatFluxFailure>;

fn failure(reason: impl Into<String>) -> DarrHartwigHeatFluxFailure {
    DarrHartwigHeatFluxFailure {
        reason: reason.into(),
    }
}

/// Assemble the property bundle and evaluate the Darr–Hartwig regime map.
/// Returns `Err` on ANY property failure (caller substitutes the fallback h
/// floor and counts it) — the correlation never panics into the solver and
/// never returns a non-finite h.
pub fn darr_hartwig_heat_flux(
    fluid: &dyn FluidModel,
    args: &DarrHartwigHeatFluxArgs,
) -> DarrHartwigHeatFluxOutcome {
    let bundle = match assemble_dh_sat_bundle(fluid, args.p) {
        Ok(Some(b)) => b,
        Ok(None) => return Err(failure("invalid saturation state")),
        Err(e) => return Err(failure(e.to_string())),
    };
    let sat = bundle.sat;
    // Equilibrium quality from node enthalpy: x_e = (h − h_f)/h_fg ∈ ℝ.
    let xe = (args.h_node - sat.hf) / sat.hfg;
    // Re_l,in: configured value (one global per pipe) or local-G estimate.
    let re_lin = args
        .inlet_liquid_reynolds
        .unwrap_or((args.g * args.d) / sat.muf);
    let vapor = |t: f64| bundle.vapor.props(t);
    let result = evaluate_darr_hartwig(&DhEvaluateArgs {
        sat: &sat,
        vapor_props: &vapor,
        tw: args.tw,
        t_node: args.t_node,
        g: args.g,
        xe,
        d: args.d,
        l: args.l,
        re_lin,
        latched: args.latched,
    });
    if let Some(e) = bundle.vapor.take_error() {
        return Err(failure(e.to_string()));
    }
    if !result.h_eff.is_finite() || !result.q_flux.is_finite() {
        return Err(failure("non-finite flux/hEff"));
    }
    Ok(result)
}

/// Step-level rewet-hysteresis latch update for darrHartwig conductors
/// (SPEC §7.4 — solver stabilization, not in P1).  Call ONLY at time-step
/// boundaries: once at t = 0 (memoryless initialization from the ICs) and
/// once per ACCEPTED step.  Never call from inside a solve — the latch is
/// frozen while Newton runs so the regime map cannot flap mid-iteration.
///
/// Semantics per conductor: T_w ≤ T_wet ⇒ latched (rewetted); a latched
/// conductor stays latched until T_w > T_wet + DH_HYSTERESIS (2 K).  While
/// latched, evaluation shifts the FB boundary to T_wet,eff = T_wet + 2 K.
/// Property failure keeps the previous latch (robustness).
pub fn update_darr_hartwig_latches(
    ctx: &mut CorrelationCtx,
    conductors: &[CorrelationConductor],
    state: &CorrelationState,
) {
    if ctx.dar_hartwig.is_none() || !ctx.is_real_fluid {
        return;
    }
    // The latch store is mutated while the rest of the context is read.
    let mut shared = ctx.dar_hartwig.take().unwrap_or_default();
    for cond in conductors {
        let Some(corr) = &cond.correlation else {
            continue;
        };
        if corr.model != CorrelationModel::DarrHartwig {
            continue;
        }
        let fluid_node_id = if ctx.node_map.contains_key(&cond.from) {
            &cond.from
        } else {
            &cond.to
        };
        let fluid = conductor_fluid(ctx, fluid_node_id);
        if !fluid.capabilities().saturation {
            continue; // analytic node: no D-H latch
        }
        let wall_node_id = if *fluid_node_id == cond.from {
            &cond.to
        } else {
            &cond.from
        };
        let Some(tw) = state
            .solid_t
            .as_ref()
            .and_then(|m| m.get(wall_node_id))
            .copied()
        else {
            continue; // keep previous latch
        };
        let p = state.node_p.get(fluid_node_id).copied().unwrap_or(1e5);
        let d = corr.named_diameter();
        let flow_area = corr.flow_area.unwrap_or((PI / 4.0) * d * d);
        let g = mass_flux_at_node(fluid_node_id, &ctx.branches, &state.mdots) / flow_area;
        let t_wet = (|| {
            let sat = fluid.saturation(p).ok()?;
            let sigma = fluid.surface_tension(p).ok()?;
            Some(
                darr_hartwig_wet_temperature(g, d, sat.rhof, sigma, fluid.critical_temperature())
                    .t_wet,
            )
        })();
        let Some(t_wet) = t_wet else {
            continue; // property failure: keep previous latch
        };
        let mut entry = shared.latch.get(&cond.id).copied().unwrap_or(DhLatchEntry {
            rewet_latched: tw <= t_wet,
        });
        if tw <= t_wet {
            entry.rewet_latched = true;
        } else if tw > t_wet + DH_HYSTERESIS {
            entry.rewet_latched = false;
        }
        shared.latch.insert(cond.id.clone(), entry);
    }
    ctx.dar_hartwig = Some(shared);
}
