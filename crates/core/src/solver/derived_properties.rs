//! Reporting-only derived properties, shared by the steady result packer and
//! the transient trajectory recorder so the two modes publish the SAME
//! quantities computed the SAME way.
//!
//! Two rules govern the module:
//!
//! * **Omission** — every field is optional and is OMITTED rather than
//!   defaulted when the underlying model cannot supply it.
//! * **Property lookups never fail** — a failed lookup degrades to `None`.
//!   The one deliberate exception is the component's own pressure-drop
//!   closure: a user component that raises must surface as an error.

use std::f64::consts::PI;

use super::draw::{ActiveDraws, DrawnState, saturated_draw};
use super::kernel::two_phase_restriction_inlet;
use super::pressure_drop::component_pressure_drop;
use super::types::{
    ConductorEntry, MomentumClosure, SolverContext, SolverError, SolverResult, StepState,
};
use crate::components::nozzle::STANDARD_GRAVITY;
use crate::components::{
    CapillaryChannel, DropContext, IdealChamber, NozzleOperatingPoint, orifice_kappa,
};
use crate::fluids::{FluidModelExt, MixtureFluidModel};
use crate::schema::{
    DrawEnd, NodeStateProperties, NozzlePerformance, NozzleRegime, TurbomachinePerformance,
};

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

    // A mixture node reports at its own composition.
    let Ok(fluid) = ctx.fluid_of(state, node) else {
        return NodeStateProperties {
            viscosity,
            ..Default::default()
        };
    };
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
    /// Thrust and exit state of a `nozzle` branch.
    pub nozzle: Option<NozzlePerformance>,
    /// Power, torque and map state of a `turbine` or `compressor` branch.
    pub turbomachine: Option<TurbomachinePerformance>,
    /// The stream leaving through a drawing end — branches with a `draw`
    /// only.
    pub drawn: Option<DrawnStream>,
}

/// The stream a branch with a `draw` takes from the node it leaves.  Both
/// values are NaN when the flow leaves through an end without a draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawnStream {
    /// Specific enthalpy \[J/kg\]: h_f or h_g at the node pressure, or the
    /// node's own h when the requested phase is absent.
    pub enthalpy: f64,
    /// Vapor quality: 0 for saturated liquid, 1 for saturated vapor, the
    /// node's quality when the end carries the node state (NaN outside the
    /// dome).
    pub quality: f64,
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
    let mut mu = state.node_mu[up];
    let mut up_t = state.node_t[up];
    // The draw of the step that produced `state`; the transient seed
    // reports the draw of the first step, and a steady state draws nothing.
    let draw_basis = match prev {
        Some((p, dt)) => Some((p, dt)),
        None => t.map(|_| (state, 0.0)),
    };
    let mut drawn = None;
    if let Some((basis, dt)) = draw_basis
        && (b.draw.from.is_some() || b.draw.to.is_some())
    {
        let draws = ActiveDraws::for_step(ctx, Some(basis), Some(dt));
        let mut stream = DrawnStream {
            enthalpy: f64::NAN,
            quality: f64::NAN,
        };
        let leaving = if mdot >= 0.0 {
            DrawEnd::From
        } else {
            DrawEnd::To
        };
        if b.draw.at(leaving).is_some() {
            stream.enthalpy = state.h_or_nan(up);
            stream.quality = state.quality(up).unwrap_or(f64::NAN);
        }
        if let Some(phase) = draws.leaving(j, mdot >= 0.0)
            && let Ok(Some(mut d)) = saturated_draw::<f64>(
                &*ctx.node_fluid[up],
                phase,
                state.node_p[up],
                state.h_or_nan(up),
            )
        {
            if let Some(f) = draws.shortfall(ctx, up, phase, |k| state.mdots[k]) {
                d = d.limited(
                    f,
                    DrawnState {
                        h: state.h_or_nan(up),
                        rho: state.node_rho[up],
                        t: state.node_t[up],
                        mu: state.node_mu[up],
                        fraction: 0.0,
                        phase_quality: d.phase_quality,
                    },
                );
            }
            rho = d.rho;
            mu = d.mu;
            up_t = d.t;
            stream.enthalpy = d.h;
            stream.quality = if d.fraction == 1.0 {
                d.phase_quality
            } else {
                ctx.node_fluid[up]
                    .state_ph(state.node_p[up], d.h)
                    .ok()
                    .and_then(|s| s.quality)
                    .unwrap_or(f64::NAN)
            };
        }
        drawn = Some(stream);
    }
    // A tank's liquid zone resting on its lower fill limit feeds its outlets
    // the share φ = ṁ_g/ṁ_out of ullage gas (`solver::tanks`).
    if draw_basis.is_some()
        && let Some(k) = ctx.tanks.iter().position(|tank| tank.liquid == up)
    {
        let mut stream = drawn.unwrap_or(DrawnStream {
            enthalpy: state.h_or_nan(up),
            quality: state.quality(up).unwrap_or(f64::NAN),
        });
        let gas = state.tank_flows[k][2];
        let outflow: f64 = ctx.incident_branches[up]
            .iter()
            .map(|&i| {
                let (bi, m) = (&ctx.branches[i], state.mdots[i]);
                if (bi.from_idx == up && m > 0.0) || (bi.to_idx == up && m < 0.0) {
                    m.abs()
                } else {
                    0.0
                }
            })
            .sum();
        if gas > 0.0 && outflow > 0.0 {
            let phi = (gas / outflow).min(1.0);
            let u = ctx.tanks[k].ullage;
            stream.enthalpy += (state.h_or_nan(u) - stream.enthalpy) * phi;
            rho = 1.0 / (phi / state.node_rho[u] + (1.0 - phi) / rho);
            mu += (state.node_mu[u] - mu) * phi;
            up_t += (state.node_t[u] - up_t) * phi;
            stream.quality = ctx.node_fluid[up]
                .state_ph(state.node_p[up], stream.enthalpy)
                .ok()
                .and_then(|s| s.quality)
                .unwrap_or(f64::NAN);
        }
        drawn = Some(stream);
    }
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
        && ctx
            .fluid_of(state, up)
            .is_ok_and(|f| orifice_kappa(&*f, state.node_p[up], up_t, rho).is_some());

    // A restriction fed by a two-phase mixture uses the homogeneous-equilibrium
    // flow law, so its dP is the endpoint drop too.
    let restriction_hem = matches!(b.closure, MomentumClosure::Orifice | MomentumClosure::Valve)
        && two_phase_restriction_inlet(ctx, state, up);

    let p_from = state.node_p[b.from_idx];
    let p_to = state.node_p[b.to_idx];
    let d_p = if matches!(
        b.closure,
        MomentumClosure::FlowSource
            | MomentumClosure::CavitatingVenturi
            | MomentumClosure::Regulator
            | MomentumClosure::Injector
            | MomentumClosure::Nozzle
            | MomentumClosure::Turbine
            | MomentumClosure::Compressor
    ) || orifice_uses_y
        || restriction_hem
        // State-dependent closure (fill / pinned status): at convergence the
        // momentum row IS P_from − P_to.
        || comp.as_any().is::<CapillaryChannel>()
        // A shut valve's row is ṁ = 0; its drop is the endpoint difference.
        || comp.closed(t)
    {
        p_from - p_to
    } else {
        // A mixture upstream at its own composition, as the momentum row
        // reads it.
        let up_fluid = if ctx.node_mixture[up].is_some() {
            Some(ctx.fluid_of(state, up)?)
        } else {
            None
        };
        let dctx = DropContext {
            t,
            temperature: Some(up_t),
            fluid: Some(up_fluid.as_ref().unwrap_or(&ctx.branch_fluid[j])),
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
        drawn,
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
    // The transient seed (t = 0, no previous step) records the initial
    // conditions: node states and shaft speeds are given, but the branch flow
    // is the `initialMdot` guess, not a solved one.  Performance built from
    // it would be a number no solve produced, so the seed keeps the
    // state-only quantities and leaves the flow-dependent ones NaN.
    let unsolved_flow = t == Some(0.0) && prev.is_none();
    if b.closure == MomentumClosure::Nozzle {
        let p = nozzle_performance(ctx, state, j).map_err(|e| SolverError::NozzlePerformance {
            branch: b.id.clone(),
            source: Box::new(e),
        })?;
        out.nozzle = Some(if unsolved_flow {
            flowless_nozzle(p.regime)
        } else {
            p
        });
    }
    if matches!(
        b.closure,
        MomentumClosure::Turbine | MomentumClosure::Compressor
    ) {
        out.turbomachine = super::turbomachinery::performance(ctx, state, j)
            .ok()
            .map(|p| {
                if unsolved_flow {
                    flowless_machine(&p)
                } else {
                    p
                }
            });
    }
    Ok(out)
}

/// A nozzle sample without thrust: the regime alone, which the chamber and
/// back pressures fix.
fn flowless_nozzle(regime: NozzleRegime) -> NozzlePerformance {
    NozzlePerformance {
        regime,
        thrust: None,
        specific_impulse: None,
        characteristic_velocity: None,
        thrust_coefficient: None,
        exit_mach: None,
        exit_pressure: None,
        exit_velocity: None,
    }
}

/// A turbomachine sample without a solved flow: speed, corrected speed and
/// pressure ratio, which the node states and the shaft speed fix.
fn flowless_machine(p: &TurbomachinePerformance) -> TurbomachinePerformance {
    TurbomachinePerformance {
        speed: p.speed,
        corrected_speed: p.corrected_speed,
        corrected_flow: f64::NAN,
        pressure_ratio: p.pressure_ratio,
        efficiency: f64::NAN,
        power: f64::NAN,
        torque: f64::NAN,
        isentropic_enthalpy_change: p.isentropic_enthalpy_change,
        outlet_temperature: f64::NAN,
        surge_margin: None,
        surge: false,
        choke: false,
        outside_map: false,
    }
}

/// Thrust and exit state of nozzle branch `j` at `state`.
fn nozzle_performance(
    ctx: &SolverContext,
    state: &StepState,
    j: usize,
) -> SolverResult<NozzlePerformance> {
    let b = &ctx.branches[j];
    let mdot = state.mdots[j];
    let p0 = state.node_p[b.from_idx];
    let pb = state.node_p[b.to_idx];
    let Some(op) = nozzle_operating_point(ctx, state, j)? else {
        // No operating point: the back pressure is at or above the chamber
        // pressure.  Equal pressures pass no flow (the subsonic limit);
        // anything else runs backwards.
        let regime = if pb > p0 || mdot < 0.0 {
            NozzleRegime::Reverse
        } else {
            NozzleRegime::Subsonic
        };
        return Ok(flowless_nozzle(regime));
    };
    let nozzle = b.nozzle()?;
    if op.regime == NozzleRegime::ShockInNozzle || !(mdot > 0.0) {
        return Ok(flowless_nozzle(op.regime));
    }
    // Performance from the converged flow (the closure's own ṁ at the root).
    let thrust = nozzle.thrust_efficiency
        * (mdot * op.exit_velocity + (op.exit_pressure - pb) * nozzle.exit_area());
    Ok(NozzlePerformance {
        regime: op.regime,
        thrust: Some(thrust),
        specific_impulse: Some(thrust / (mdot * STANDARD_GRAVITY)),
        characteristic_velocity: Some(p0 * nozzle.throat_area / mdot),
        thrust_coefficient: Some(thrust / (p0 * nozzle.throat_area)),
        exit_mach: op.exit_mach,
        exit_pressure: Some(op.exit_pressure),
        exit_velocity: Some(op.exit_velocity),
    })
}

/// The nozzle operating point of branch `j` with its upstream node as the
/// chamber; `None` when the flow runs backwards (P_to ≥ P_from).
pub fn nozzle_operating_point(
    ctx: &SolverContext,
    state: &StepState,
    j: usize,
) -> SolverResult<Option<NozzleOperatingPoint>> {
    let b = &ctx.branches[j];
    let nozzle = b.nozzle()?;
    let (up, down) = (b.from_idx, b.to_idx);
    let p0 = state.node_p[up];
    let pb = state.node_p[down];
    if !(pb < p0) {
        return Ok(None);
    }
    let fluid = &ctx.fluid_of(state, up)?;
    if let (Some(r), Some(gamma)) = (fluid.gas_constant(), fluid.gamma()) {
        let c = IdealChamber {
            t0: state.node_t[up],
            gamma,
            r,
        };
        return Ok(Some(nozzle.ideal_operating_point(&c, p0, pb)));
    }
    let h0 = match state.node_h.as_ref() {
        Some(h) => h[up],
        None => fluid.enthalpy(p0, state.node_t[up])?,
    };
    Ok(Some(nozzle.real_operating_point(&**fluid, p0, h0, pb)?))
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
