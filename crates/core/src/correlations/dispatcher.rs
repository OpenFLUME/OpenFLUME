//! The convection h dispatcher: picks the correlation model configured on a
//! conductor, evaluates it, and applies the shared fallback-floor clamp +
//! under-relaxation every model path goes through.
//! Port of `correlations/dispatcher.ts`.

use std::f64::consts::PI;

use super::custom_correlation::evaluate_custom_correlation_h;
use super::darr_hartwig_wrapper::{DarrHartwigHeatFluxArgs, darr_hartwig_heat_flux};
use super::dittus_boelter::dittus_boelter_h;
use super::mass_flux::{conductor_fluid, mass_flux_at_node};
use super::miropolskii::miropolskii_h;
use super::tt_wf_wrapper::{evaluate_tt_wf_conductor, tt_wf_quench_front_z};
use super::types::{
    CorrelationConductor, CorrelationCtx, CorrelationState, FALLBACK_H_FLOOR, H_RELAX,
};
use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, ResolvedClosureParams};
use crate::diagnostics::{
    TtWfEvent, record_darr_hartwig_missing_wall_temp, record_darr_hartwig_property_failure,
    record_darr_hartwig_validity_clamp, record_h_floor_clamp, record_tt_wf_event,
};
use crate::fluid_front::fluid_front_gate;
use crate::fluids::{FluidModel, FluidModelExt, FluidResult};
use crate::schema::CorrelationModel;
use crate::tt_wf::TTWF_INITIAL_STATE;

/// What a model path produced: a raw h that still goes through the shared
/// floor clamp + under-relaxation, or a final value that bypasses both (the
/// closed / partially-open fluid-front gate).
enum HRaw {
    Raw(f64),
    Final(f64),
}

/// Evaluate the state-dependent heat-transfer coefficient for a convection
/// conductor.  Returns the constant h if no correlation is configured.
///
/// `Err` is a property failure the TypeScript lets propagate (the
/// dittusBoelter / miropolskii / ttWf / darrHartwig paths call the fluid
/// outside any `try`); custom-expression failures never reach here (they fall
/// back to the floor inside the custom model).
pub fn evaluate_convection_h(
    cond: &CorrelationConductor,
    ctx: &CorrelationCtx,
    state: &CorrelationState,
    prev_h: Option<f64>,
    t: Option<f64>,
) -> FluidResult<f64> {
    let Some(corr) = &cond.correlation else {
        return Ok(cond.h.unwrap_or(FALLBACK_H_FLOOR));
    };

    let fluid_node_id: &str = if ctx.node_map.contains_key(&cond.from) {
        &cond.from
    } else {
        &cond.to
    };
    // Named models: validation requires a positive diameter, so the
    // (optionally-typed) field is always set on those paths.  'custom'
    // carries its own optional geometry (evaluate_custom_correlation_h) and
    // never reads D/flowArea/G here.
    let d = corr.named_diameter();
    let flow_area = corr.flow_area.unwrap_or((PI / 4.0) * d * d);
    let closure = ctx
        .closure_params
        .as_ref()
        .unwrap_or(&DEFAULT_CLOSURE_PARAMS);

    let g = mass_flux_at_node(fluid_node_id, &ctx.branches, &state.mdots) / flow_area;
    let fallback_h = cond.h.unwrap_or(FALLBACK_H_FLOOR);

    let h_raw = match corr.model {
        CorrelationModel::Custom => {
            // User h expression (safe expression language — the schema
            // documents the scope).  Same cadence as the named models:
            // evaluated HERE, at h-map refresh; the result flows through the
            // shared floor clamp + under-relaxation below, and failures /
            // non-finite values come back as the fallback floor (never an
            // error into the solver).
            HRaw::Raw(evaluate_custom_correlation_h(
                cond,
                corr,
                ctx,
                state,
                fluid_node_id,
                t,
            ))
        }
        CorrelationModel::DittusBoelter => {
            let fluid = conductor_fluid(ctx, fluid_node_id);
            match fluid.capabilities().enthalpy_state {
                // Analytic (P–T) models do not carry thermal conductivity; use
                // fallback floor
                false => HRaw::Raw(fallback_h),
                true => HRaw::Raw(dittus_boelter_raw(
                    fluid,
                    state,
                    fluid_node_id,
                    g,
                    d,
                    closure,
                    fallback_h,
                )?),
            }
        }
        CorrelationModel::Miropolskii => match conductor_fluid(ctx, fluid_node_id) {
            fluid if !fluid.capabilities().saturation => HRaw::Raw(fallback_h),
            fluid => {
                let p = state.node_p.get(fluid_node_id).copied().unwrap_or(1e5);
                let h_node = state
                    .node_h
                    .as_ref()
                    .and_then(|m| m.get(fluid_node_id))
                    .copied();
                HRaw::Raw(match h_node {
                    Some(h_node) => miropolskii_h(g, d, fluid, p, h_node, closure)?,
                    None => {
                        let t_node = state.node_t.get(fluid_node_id).copied().unwrap_or(300.0);
                        let h_val = fluid.enthalpy_pt(p, t_node)?;
                        miropolskii_h(g, d, fluid, p, h_val, closure)?
                    }
                })
            }
        },
        CorrelationModel::TtWf => match conductor_fluid(ctx, fluid_node_id) {
            fluid if !fluid.capabilities().saturation => HRaw::Raw(fallback_h),
            fluid => tt_wf_raw(cond, ctx, state, fluid, fluid_node_id, prev_h, fallback_h)?,
        },
        CorrelationModel::DarrHartwig => match conductor_fluid(ctx, fluid_node_id) {
            fluid if !fluid.capabilities().saturation => HRaw::Raw(fallback_h),
            fluid => HRaw::Raw(darr_hartwig_raw(
                cond,
                ctx,
                state,
                fluid,
                fluid_node_id,
                g,
                d,
                fallback_h,
            )?),
        },
    };

    let mut h_raw = match h_raw {
        HRaw::Final(h) => return Ok(h),
        HRaw::Raw(h) => h,
    };

    // Apply explicit floor (fallback or user-supplied).  When the clamp binds
    // the correlation's gradient w.r.t. its coefficients is exactly zero, so
    // count bindings for calibration pre-flight diagnostics (see diagnostics).
    let floor = cond.h.unwrap_or(FALLBACK_H_FLOOR);
    if h_raw < floor {
        record_h_floor_clamp();
        h_raw = floor;
    }

    // Under-relax across outer iterations for stability
    if let Some(prev) = prev_h
        && prev.is_finite()
    {
        h_raw = prev + H_RELAX * (h_raw - prev);
    }

    Ok(h_raw)
}

fn dittus_boelter_raw(
    fluid: &dyn FluidModel,
    state: &CorrelationState,
    fluid_node_id: &str,
    g: f64,
    d: f64,
    closure: &ResolvedClosureParams,
    fallback_h: f64,
) -> FluidResult<f64> {
    let p = state.node_p.get(fluid_node_id).copied().unwrap_or(1e5);
    let h_node = state
        .node_h
        .as_ref()
        .and_then(|m| m.get(fluid_node_id))
        .copied();
    let (mu, k, cp) = if let Some(h_node) = h_node {
        let (c_p, c_h) = fluid.clamp_to_valid_ph(p, h_node);
        let ph = fluid.state_ph(c_p, c_h)?;
        (ph.mu, ph.k.unwrap_or(0.0), ph.cp.unwrap_or(0.0))
    } else {
        let t = state.node_t.get(fluid_node_id).copied().unwrap_or(300.0);
        // One PT evaluation serves μ, cp and the h that locates k on the
        // (P, h) path.
        let pt = fluid.state_pt(p, t)?;
        let k = fluid.state_ph(p, pt.h)?.k.unwrap_or(0.0);
        (pt.mu, k, pt.cp)
    };
    if mu > 0.0 && k > 0.0 && cp > 0.0 {
        Ok(dittus_boelter_h(g, d, mu, k, cp, &closure.dittus_boelter))
    } else {
        Ok(fallback_h)
    }
}

/// darrHartwig — Darr–Hartwig 2020 LH2 set (`dar_hartwig`; integration
/// contract documented there).  Returns h_eff = q″/(T_w − T_node), guarded.
#[allow(clippy::too_many_arguments)]
fn darr_hartwig_raw(
    cond: &CorrelationConductor,
    ctx: &CorrelationCtx,
    state: &CorrelationState,
    fluid: &dyn FluidModel,
    fluid_node_id: &str,
    g: f64,
    d: f64,
    fallback_h: f64,
) -> FluidResult<f64> {
    let Some(corr) = &cond.correlation else {
        return Ok(fallback_h);
    };
    let p = state.node_p.get(fluid_node_id).copied().unwrap_or(1e5);
    let h_node_raw = state
        .node_h
        .as_ref()
        .and_then(|m| m.get(fluid_node_id))
        .copied();
    let t_node = state.node_t.get(fluid_node_id).copied().unwrap_or(300.0);
    let wall_node_id = if fluid_node_id == cond.from {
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
        // The model's regime map is wall-temperature driven; without a solid
        // endpoint temperature it cannot evaluate — documented fallback.
        record_darr_hartwig_missing_wall_temp();
        return Ok(fallback_h);
    };
    let h_node = match h_node_raw {
        Some(h) => fluid.clamp_to_valid_ph(p, h).1,
        None => fluid.enthalpy_pt(p, t_node)?,
    };
    // Quench-front distance L (SPEC §3.4): z_qf = most-downstream axial
    // position whose frozen step-level latch is rewetted; L = z − z_qf,
    // else L = z before any rewet.  Floor + counter live in the core.
    let z = corr.axial_position.unwrap_or(0.0);
    let mut z_qf = f64::NEG_INFINITY;
    let shared = ctx.dar_hartwig.as_ref();
    if let Some(shared) = shared {
        for (id, entry) in &shared.latch {
            if !entry.rewet_latched {
                continue;
            }
            if let Some(&zp) = shared.axial_position.get(id)
                && zp > z_qf
            {
                z_qf = zp;
            }
        }
    }
    let l = if z_qf > f64::NEG_INFINITY {
        z - z_qf
    } else {
        z
    };
    let latched = shared
        .and_then(|s| s.latch.get(&cond.id))
        .is_some_and(|e| e.rewet_latched);
    match darr_hartwig_heat_flux(
        fluid,
        &DarrHartwigHeatFluxArgs {
            p,
            h_node,
            t_node,
            tw,
            g,
            d,
            l,
            inlet_liquid_reynolds: corr.inlet_liquid_reynolds,
            latched,
        },
    ) {
        Err(_) => {
            record_darr_hartwig_property_failure();
            Ok(fallback_h)
        }
        Ok(result) => {
            for c in &result.clamps {
                record_darr_hartwig_validity_clamp((*c).into());
            }
            Ok(result.h_eff)
        }
    }
}

/// ttWf — PROPOSED TT-WF chilldown closure (`tt_wf`).
/// PHASE 2: integrated.  Reads the frozen ACCEPTED fWet/latch from
/// `ctx.tt_wf` and evaluates the flux map with dt = 0 — the proposed state is
/// DISCARDED (nothing outlives the call); the state advances only via
/// `update_tt_wf_states` at accepted step boundaries.  Returns
/// h_eff = q_bar/(T_w − T_node), guarded (same secant contract as
/// darrHartwig).
fn tt_wf_raw(
    cond: &CorrelationConductor,
    ctx: &CorrelationCtx,
    state: &CorrelationState,
    fluid: &dyn FluidModel,
    fluid_node_id: &str,
    prev_h: Option<f64>,
    fallback_h: f64,
) -> FluidResult<HRaw> {
    let Some(shared) = &ctx.tt_wf else {
        // No shared state (context built without ttWf plumbing): loud
        // fallback, never the silent darrHartwig fall-through.
        record_tt_wf_event(TtWfEvent::InvalidInput);
        return Ok(HRaw::Raw(fallback_h));
    };
    let wall_node_id = if fluid_node_id == cond.from {
        &cond.to
    } else {
        &cond.from
    };
    if state
        .solid_t
        .as_ref()
        .and_then(|m| m.get(wall_node_id))
        .is_none()
    {
        // The model's regime map is wall-temperature driven; without a solid
        // endpoint temperature it cannot evaluate — documented fallback
        // (same as darrHartwig's missing-wall path).
        record_darr_hartwig_missing_wall_temp();
        return Ok(HRaw::Raw(fallback_h));
    }
    let accepted = shared
        .state
        .get(&cond.id)
        .copied()
        .unwrap_or(TTWF_INITIAL_STATE);
    let outcome = evaluate_tt_wf_conductor(
        ctx,
        cond,
        state,
        fluid,
        shared,
        accepted,
        tt_wf_quench_front_z(shared),
        0.0,
    )?;
    let Ok(r) = outcome else {
        record_tt_wf_event(TtWfEvent::InvalidInput);
        return Ok(HRaw::Raw(fallback_h));
    };
    // D-H validity guards pass through to the shared D-H counters
    // (per-evaluation, exactly as the darrHartwig branch).
    for c in &r.clamps {
        record_darr_hartwig_validity_clamp((*c).into());
    }
    let h_raw = r.h_eff;
    // FLUID-FRONT DRY-SIDE GATE (opt-in: correlation.fluid_front;
    // docs/fluid-front-transport.md).  Scales ONLY the (1−fWet)·q_Dry term of
    // the area average by g = smoothstep(a) at the ACCEPTED frozen front
    // fraction of the conductor's fluid node; the wet term, the front
    // evolution (commit path — not here), and all validity guards are
    // untouched.  qBar'/qBar rescales BOTH q and h_eff consistently (same
    // reference T_w − T_node), so no re-evaluation of the guarded secant is
    // needed.  A closed gate (a = 0 ⇒ g = 0 with fWet < 1 or qDry = 0) returns
    // h = 0 BEFORE the floor/relax — "closed" means zero dry-side heat
    // exchange, not ~FALLBACK_H_FLOOR leakage.  A PARTIALLY open gate
    // (0 < s < 1) returns the gated h with the shared under-relaxation but
    // WITHOUT the fallback-h floor clamp: the floor guards correlation
    // FAILURES, while a gate-suppressed h below the floor is the closure
    // working as designed (a nearly-closed gate must not be floored back up to
    // ~5 W/m²K of pre-front leakage).
    let gated = cond.correlation.as_ref().is_some_and(|c| c.fluid_front);
    if gated && let Some(front) = &ctx.fluid_front {
        // The conductor's fluid node may be a BOUNDARY node (e.g. conv0 → the
        // cryogenic inlet f0 in the chilldown builder).  Boundary nodes carry
        // no transported state — their front fraction IS the configured
        // boundary value (fluidFrontInlet, default 0): a cryogenic-inlet-
        // attached conductor sees a = 1 (fully open gate from t = 0), an
        // ordinary warm boundary sees a = 0 (closed).  Without this consult a
        // boundary-attached gated conductor would read a = 0 forever.
        let a = front
            .a
            .get(fluid_node_id)
            .or_else(|| front.boundary.get(fluid_node_id))
            .copied()
            .unwrap_or(0.0);
        let g = fluid_front_gate(a);
        if g != 1.0 {
            let f = accepted.f_wet;
            let q_bar_gated = (1.0 - f) * g * r.q_dry + f * r.q_wet;
            if r.q_bar != 0.0 && q_bar_gated.is_finite() {
                let s = q_bar_gated / r.q_bar;
                if s == 0.0 {
                    return Ok(HRaw::Final(0.0));
                }
                if s != 1.0 {
                    let mut h_gated = r.h_eff * s;
                    if let Some(prev) = prev_h
                        && prev.is_finite()
                    {
                        h_gated = prev + H_RELAX * (h_gated - prev);
                    }
                    return Ok(HRaw::Final(h_gated));
                }
            }
        }
    }
    Ok(HRaw::Raw(h_raw))
}
