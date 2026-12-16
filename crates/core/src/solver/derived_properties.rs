//! Reporting-only derived properties (`solver/derivedProperties.ts`), shared
//! by the steady result packer and the transient trajectory recorder so the
//! two modes publish the SAME quantities computed the SAME way.
//!
//! Two rules govern the module:
//!
//! * **Omission** — every field is optional and is OMITTED rather than
//!   defaulted when the underlying model cannot supply it.
//! * **Property lookups never fail** — a failed lookup degrades to `None`.
//!   The one deliberate exception is the component's own pressure-drop
//!   closure: a user component that raises must surface as an error.

use std::f64::consts::PI;

use super::pressure_drop::component_pressure_drop;
use super::types::{
    ConductorEntry, MomentumClosure, SolverContext, SolverError, SolverResult, StepState,
};
use crate::components::{CapillaryChannel, DropContext, orifice_kappa};
use crate::fluids::{FluidModelExt, MixtureFluidModel};
use crate::schema::NodeStateProperties;

/// Finite value or `None` (`attempt`).
fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

/// Reporting properties of one fluid node at the given solver state.
/// Enthalpy-state fluids are evaluated on the (P, h) path so the values stay
/// correct inside the two-phase dome; P–T models use their PT closures
/// directly.
pub fn node_derived_properties(
    ctx: &SolverContext,
    state: &StepState,
    node: usize,
) -> NodeStateProperties {
    let p = state.node_p[node];
    let t = state.node_t[node];
    if !p.is_finite() || !t.is_finite() {
        return NodeStateProperties::default();
    }
    let mu = state.node_mu[node];
    let viscosity = (mu.is_finite() && mu > 0.0).then_some(mu);

    // Species networks carry composition: the mixture rules define h, u, cp, μ.
    if ctx.has_species
        && let Some(mix) = &ctx.mixture_fluid
        && let Some(y) = state.node_y[node].as_deref()
    {
        return NodeStateProperties {
            enthalpy: finite(Some(mix.enthalpy_mix(p, t, y))),
            internal_energy: finite(Some(mix.internal_energy_mix(p, t, y))),
            specific_heat: finite(Some(mix.cp_mix(p, t, y))),
            viscosity: viscosity.or_else(|| finite(Some(mix.viscosity_mix(p, t, y)))),
            speed_of_sound: finite(Some((mix.gamma_mix(p, t, y) * mix.r_mix(y) * t).sqrt())),
            ..Default::default()
        };
    }

    let fluid = &ctx.node_fluid[node];
    if fluid.capabilities().enthalpy_state {
        let h = match state.h(node) {
            Some(h) => Some(h),
            None => finite(fluid.enthalpy(p, t).ok()),
        };
        let Some(h) = h else {
            return NodeStateProperties {
                viscosity,
                ..Default::default()
            };
        };
        let bulk = fluid.reporting_ph(p, h);
        return NodeStateProperties {
            enthalpy: Some(h),
            viscosity,
            internal_energy: bulk.internal_energy,
            entropy: bulk.entropy,
            specific_heat: bulk.specific_heat,
            cv: bulk.cv,
            thermal_conductivity: bulk.thermal_conductivity,
            speed_of_sound: bulk.speed_of_sound,
        };
    }
    // One PT evaluation serves h, u and cp.
    let pt = fluid.state_pt(p, t).ok();
    NodeStateProperties {
        enthalpy: finite(pt.map(|s| s.h)),
        internal_energy: finite(pt.map(|s| s.u)),
        entropy: finite(fluid.entropy(p, t).ok()),
        viscosity,
        specific_heat: finite(pt.map(|s| s.cp)),
        cv: None,
        thermal_conductivity: finite(fluid.thermal_conductivity(p, t).ok()),
        speed_of_sound: finite(fluid.speed_of_sound(p, t).ok()),
    }
}

/// Reporting properties for every fluid node (node-index order).
pub fn node_derived_map(ctx: &SolverContext, state: &StepState) -> Vec<NodeStateProperties> {
    (0..ctx.nodes.len())
        .map(|i| node_derived_properties(ctx, state, i))
        .collect()
}

/// Flow quantities of one branch derived from its mass flow and endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BranchDerivedProperties {
    /// Bulk velocity V = ṁ/(ρA) at the upstream endpoint state \[m/s\].
    pub velocity: f64,
    /// Branch pressure drop \[Pa\], signed with the flow direction.
    pub d_p: f64,
    /// Reynolds number based on the component's characteristic length.
    pub reynolds: f64,
    pub mach: Option<f64>,
    pub volumetric_flow: Option<f64>,
    pub mass_flux: Option<f64>,
    pub dynamic_pressure: Option<f64>,
}

/// Flow quantities of branch `j` at the given solver state.
///
/// ΔP is the component's own closure evaluated at this state (elevation head
/// included), which is exactly the branch momentum row.  With
/// settings.momentumFlux the acceleration term is part of that row too; its
/// value is scheme-dependent, so the converged row itself is used:
/// P_from − P_to less the fluid-inertia term (supplied via `prev`/`dt` by the
/// transient recorder; zero for steady solves).
pub fn branch_derived_properties(
    ctx: &SolverContext,
    state: &StepState,
    j: usize,
    node_props: Option<&[NodeStateProperties]>,
    t: Option<f64>,
    prev: Option<(&StepState, f64)>,
) -> SolverResult<BranchDerivedProperties> {
    let b = &ctx.branches[j];
    let comp = b.component.as_ref();
    let mdot = state.mdots[j];
    let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
    let down = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
    let mut rho = state.node_rho[up];
    let mu = state.node_mu[up];
    if comp.elevation_change() != 0.0 {
        rho = 0.5 * (rho + state.node_rho[down]);
    }
    // Upstream-endpoint flow area (areaOut when the flow enters at the
    // tapered component's outlet end).
    let flow_area = if mdot >= 0.0 {
        comp.area()
    } else {
        comp.area_out().or_else(|| comp.area())
    };
    let a = flow_area.unwrap_or(1.0);
    let v = mdot / (rho * a);
    let char_len = match comp.as_pipe() {
        Some(p) => p.diameter,
        None => comp
            .hydraulic_diameter()
            .unwrap_or(if comp.area().is_some_and(|x| x != 0.0) {
                ((4.0 * a) / PI).sqrt()
            } else {
                1.0
            }),
    };
    let re = (rho * v.abs() * char_len) / mu;

    // An Orifice whose fluid supplies κ uses the Y-factor ṁ residual, so the
    // reported dP is the converged endpoint drop.
    let two_phase_up = matches!(state.quality(up), Some(q) if q > 0.0 && q < 1.0);
    let orifice_uses_y = b.closure == MomentumClosure::Orifice
        && !two_phase_up
        && orifice_kappa(
            &*ctx.node_fluid[up],
            state.node_p[up],
            state.node_t[up],
            rho,
        )
        .is_some();

    let p_from = state.node_p[b.from_idx];
    let p_to = state.node_p[b.to_idx];
    let d_p = if matches!(
        b.closure,
        MomentumClosure::FlowSource | MomentumClosure::CavitatingVenturi | MomentumClosure::Regulator
    ) || orifice_uses_y
        // State-dependent closure (fill / pinned status): at convergence the
        // momentum row IS P_from − P_to.
        || comp.as_any().is::<CapillaryChannel>()
    {
        p_from - p_to
    } else {
        let dctx = DropContext {
            t,
            temperature: Some(state.node_t[up]),
            fluid: Some(&ctx.branch_fluid[j]),
            p_from: Some(p_from),
            p_to: Some(p_to),
        };
        let mut dp = component_pressure_drop(mdot, rho, mu, comp, &dctx).map_err(|source| {
            SolverError::BranchPressureDrop {
                branch: b.id.clone(),
                source,
            }
        })?;
        if ctx.momentum_flux {
            let mut inertia = 0.0;
            if let (Some((prev, dt)), Some((l, area))) = (prev, b.pipe_inertia) {
                inertia = ((l / area) * (mdot - prev.mdots[j])) / dt;
            }
            dp = p_from - p_to - inertia;
        }
        dp
    };

    let mut out = BranchDerivedProperties {
        velocity: v,
        d_p,
        reynolds: re,
        ..Default::default()
    };
    let a_sound = node_props
        .and_then(|np| np[up].speed_of_sound)
        .or_else(|| branch_sound_speed(ctx, state, j, up));
    if let Some(a_s) = a_sound
        && a_s > 0.0
    {
        out.mach = Some(v.abs() / a_s);
    }
    if rho > 0.0 {
        out.volumetric_flow = Some(mdot / rho);
    }
    if let Some(fa) = flow_area
        && fa > 0.0
    {
        out.mass_flux = Some(mdot / fa);
        out.dynamic_pressure = Some(0.5 * rho * v * v);
    }
    Ok(out)
}

/// Sound speed of the branch fluid at the upstream endpoint, or `None`.
fn branch_sound_speed(ctx: &SolverContext, state: &StepState, j: usize, up: usize) -> Option<f64> {
    let fluid = &ctx.branch_fluid[j];
    // Enthalpy-state fluids publish sound speed through the P–h reporting
    // path; the P–T inverse would evaluate the wrong state in the dome.
    if fluid.capabilities().enthalpy_state {
        return None;
    }
    finite(
        fluid
            .speed_of_sound(state.node_p[up], state.node_t[up])
            .ok(),
    )
}

/// Wall heat flux q″ = Q/A \[W/m²\].
pub fn conductor_heat_flux(cond: &ConductorEntry, heat_rate: f64) -> Option<f64> {
    let area = cond.area();
    if !area.is_finite() || area <= 0.0 {
        return None;
    }
    if !heat_rate.is_finite() {
        return None;
    }
    Some(heat_rate / area)
}
