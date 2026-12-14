//! Boundary conditions (`transient/boundaryConditions.ts`), schedule
//! breakpoints (`transient/breakpoints.ts`) and the stateful-component
//! lifecycle (`transient/statefulComponents.ts`).

use crate::capillary::CapillaryNetworkSnapshot;
use crate::components::{ComponentSnapshot, interpolate_schedule};
use crate::schema::{
    BranchComponent as BranchSpec, ConductionK, ConductorType, NodeKind, ResolvedNetworkConfig,
    SolidKind, SolidPropertySpec,
};
use crate::solver::types::{SolverContext, SolverError, SolverResult, StepState};

/// Time-varying boundary-node / ambient-solid updates applied at the START of
/// every transient step: pressure/temperature schedules, then controller
/// actuation overrides (which always win).  Candidates are computed in locals
/// and committed together, so a failed property evaluation never leaves a node
/// in a mixed state.
pub fn apply_boundary_conditions(
    ctx: &SolverContext,
    state: &mut StepState,
    t: f64,
) -> SolverResult<()> {
    for (i, n) in ctx.nodes.iter().enumerate() {
        if n.kind != NodeKind::Boundary {
            continue;
        }
        let node = &n.config;
        let mut p = state.node_p[i];
        let mut temp = state.node_t[i];
        let mut updated = false;
        if let Some(s) = &node.pressure_schedule
            && !s.is_empty()
        {
            p = interpolate_schedule(s, t);
            updated = true;
        }
        if let Some(s) = &node.temperature_schedule
            && !s.is_empty()
        {
            temp = interpolate_schedule(s, t);
            updated = true;
        }
        if let Some(&po) = ctx.boundary_pressure_override.get(&n.id) {
            p = po;
            updated = true;
        }
        if let Some(&to) = ctx.boundary_temperature_override.get(&n.id) {
            temp = to;
            updated = true;
        }
        if !updated {
            continue;
        }
        let fluid = &ctx.node_fluid[i];
        if fluid.capabilities().enthalpy_state && state.node_h.is_some() {
            // Enthalpy-state NODE (per-node dispatch — mixed-EOS networks carry
            // analytic boundaries too): use the PH path (state_ph) so two-phase
            // boundary nodes receive HEM mixture density and McAdams viscosity
            // consistently with the solver's momentum residual path.  ATOMIC:
            // h and the flash results are fully evaluated before ANY field is
            // written; a failure returns an error with context and leaves the
            // node's previous (consistent) state untouched.
            let res: Result<_, crate::fluids::FluidError> = (|| {
                let h = match n.quality {
                    Some(q) => fluid.enthalpy_pq(p, q)?,
                    None => fluid.enthalpy_pt(p, temp)?,
                };
                Ok((h, fluid.state_ph(p, h)?))
            })();
            let (h, ph) = res.map_err(|e| {
                SolverError::msg(format!(
                    "applyBoundaryConditions: real-fluid update failed for boundary node \"{}\" at t={} (P={}, T={}): {e}",
                    n.id,
                    crate::js_compat::js_number_to_string(t),
                    crate::js_compat::js_number_to_string(p),
                    crate::js_compat::js_number_to_string(temp)
                ))
            })?;
            state.node_p[i] = p;
            state.node_t[i] = ph.t;
            if let Some(v) = state.node_h.as_mut() {
                v[i] = h;
            }
            state.node_rho[i] = ph.rho;
            state.node_mu[i] = ph.mu;
            if let Some(q) = state.node_quality.as_mut() {
                q[i] = ph.quality;
            }
            if let Some(v) = state.node_phase.as_mut() {
                v[i] = Some(ph.phase);
            }
        } else {
            let rho = fluid.density(p, temp)?;
            let mu = fluid.viscosity(p, temp)?;
            state.node_p[i] = p;
            state.node_t[i] = temp;
            state.node_rho[i] = rho;
            state.node_mu[i] = mu;
            if state.node_h.is_some() {
                let h = fluid.enthalpy_pt(p, temp)?;
                if let Some(v) = state.node_h.as_mut() {
                    v[i] = h;
                }
            }
        }
    }
    for (k, s) in ctx.solid_nodes.iter().enumerate() {
        if s.config.solid_type == SolidKind::Ambient
            && let Some(sched) = &s.config.temperature_schedule
            && !sched.is_empty()
        {
            state.solid_t[k] = interpolate_schedule(sched, t);
        }
    }
    Ok(())
}

/// Adaptive stepping's schedule events: times an accepted step must land on
/// exactly.  Sorted, deduplicated.
pub fn collect_schedule_breakpoints(config: &ResolvedNetworkConfig, end_time: f64) -> Vec<f64> {
    let mut bps: Vec<f64> = vec![end_time];
    let mut add = |t: f64| {
        if t > 0.0 && t < end_time && !bps.contains(&t) {
            bps.push(t);
        }
    };
    for node in &config.nodes {
        for s in [&node.pressure_schedule, &node.temperature_schedule]
            .into_iter()
            .flatten()
        {
            for p in s {
                add(p[0]);
            }
        }
    }
    for s in config.solid_nodes.iter().flatten() {
        for p in s.temperature_schedule.iter().flatten() {
            add(p[0]);
        }
        // Time-varying cp knots are events.
        if let Some(SolidPropertySpec::TimeTable { time_table }) = &s.cp {
            for p in time_table {
                add(p[0]);
            }
        }
    }
    for b in &config.branches {
        match &b.component {
            BranchSpec::Valve {
                position_schedule: Some(s),
                ..
            } => {
                for p in s {
                    add(p[0]);
                }
            }
            BranchSpec::FlowSource {
                mass_flow_schedule: Some(s),
                ..
            } => {
                for p in s {
                    add(p[0]);
                }
            }
            _ => {}
        }
    }
    for c in config.conductors.iter().flatten() {
        if let ConductorType::Conduction {
            k: ConductionK::Property(SolidPropertySpec::TimeTable { time_table }),
            ..
        } = &c.spec
        {
            for p in time_table {
                add(p[0]);
            }
        }
    }
    bps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    bps
}

/// Advance every stateful component by one ACCEPTED step of size `dt` ending
/// at time `t` (exactly once per accepted step, never during the Newton
/// solve).  The capillary network advances after the per-branch components.
pub fn advance_stateful_components(ctx: &mut SolverContext, state: &StepState, dt: f64, t: f64) {
    for j in 0..ctx.branches.len() {
        let b = &mut ctx.branches[j];
        if !b.component.is_stateful() {
            continue;
        }
        let p_from = state.node_p[b.from_idx];
        let p_to = state.node_p[b.to_idx];
        b.component.advance_state(dt, state.mdots[j], p_from, p_to);
    }
    if let Some(mut cap) = ctx.capillary.take() {
        cap.advance(ctx, state, dt, t);
        ctx.capillary = Some(cap);
    }
}

/// Per-branch snapshots (None for stateless branches) plus the capillary state.
pub struct StatefulComponentSnapshot {
    branches: Vec<Option<ComponentSnapshot>>,
    capillary: Option<CapillaryNetworkSnapshot>,
}

pub fn snapshot_stateful_components(ctx: &SolverContext) -> StatefulComponentSnapshot {
    StatefulComponentSnapshot {
        branches: ctx
            .branches
            .iter()
            .map(|b| {
                if b.component.is_stateful() {
                    b.component.snapshot_state()
                } else {
                    None
                }
            })
            .collect(),
        capillary: ctx.capillary.as_ref().map(|c| c.snapshot(&ctx.branches)),
    }
}

pub fn restore_stateful_components(ctx: &mut SolverContext, snap: &StatefulComponentSnapshot) {
    for (j, b) in ctx.branches.iter_mut().enumerate() {
        if b.component.is_stateful()
            && let Some(s) = &snap.branches[j]
        {
            b.component.restore_state(s.as_ref());
        }
    }
    if let Some(s) = snap.capillary.as_ref()
        && let Some(mut cap) = ctx.capillary.take()
    {
        cap.restore(&mut ctx.branches, s);
        ctx.capillary = Some(cap);
    }
}

/// Concatenated O(1) dynamic state of every stateful component, for the
/// adaptive error norm.
pub fn stateful_component_state(ctx: &SolverContext) -> Vec<f64> {
    let mut out = Vec::new();
    for b in &ctx.branches {
        out.extend(b.component.dynamic_state());
    }
    if let Some(cap) = &ctx.capillary {
        out.extend(cap.dynamic_state(&ctx.branches));
    }
    out
}
