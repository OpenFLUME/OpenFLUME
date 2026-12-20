//! Branch-component registry: one arm per member of the schema's component
//! enum.
//!
//! The match is exhaustive over [`schema::BranchComponent`], so a new schema
//! variant without a constructor is a compile error, and there is no runtime
//! "unknown type" path that could silently substitute a resistance. This is the
//! place a new component is plugged in.  It is also the seam for the other
//! per-type concerns that still live in parallel chains (`validate::branches`,
//! `param_bindings`).

use super::capillary_channel::CapillaryChannelOptions;
use super::heated_pipe::MiropolskiiPipeH;
use super::turbomachinery::{Compressor, MapScaling, Turbine, TurbineFlow, VelocityRatioLaw};
use super::{
    AreaChange, Bend, BranchComponent, CapillaryChannel, CavitatingVenturi, CheckValve,
    CustomResistance, DpTable, DynamicCheckValve, FlowResistance, FlowSource, HeatExchanger,
    HeatExchangerSpec, HeatedPipe, Injector, Nozzle, Orifice, Pipe, Pump, RectChannel, Regulator,
    ReliefValve, UserDefinedComponent, Valve,
};
use crate::closure_params::ResolvedClosureParams;
use crate::schema::{self, Extrapolate, InjectorModel, OptParamExt, TurbineFlowModel};
use crate::usercode::sandbox::{UserCodeError, UserComponentDefinition};

/// What a constructor may need beyond its own config.
pub struct ConstructEnv<'a> {
    pub branch_id: &'a str,
    pub closure_params: &'a ResolvedClosureParams,
    /// Compiles a FRESH user-component definition for this branch (see
    /// `factory` for why per-branch compilation matters).
    pub user_definition: &'a dyn Fn(&str) -> Result<UserComponentDefinition, UserCodeError>,
    /// The Miropolskii boiling correlation for `heatedPipe`
    /// ([`crate::correlations::miropolskii_pipe_h`] from [`ConstructEnv::new`]).
    pub miropolskii_pipe_h: MiropolskiiPipeH,
}

impl<'a> ConstructEnv<'a> {
    pub fn new(
        branch_id: &'a str,
        closure_params: &'a ResolvedClosureParams,
        user_definition: &'a dyn Fn(&str) -> Result<UserComponentDefinition, UserCodeError>,
    ) -> Self {
        Self {
            branch_id,
            closure_params,
            user_definition,
            miropolskii_pipe_h: crate::correlations::miropolskii_pipe_h,
        }
    }
}

/// A constructed component plus whether its ṁ is a dynamic state
/// (`(L/A)·dṁ/dt`, `pipe.inertia`).
pub struct Constructed {
    pub component: Box<dyn BranchComponent>,
    pub inertia: Option<bool>,
}

/// Construct the runtime component for a RESOLVED component config (every
/// [`schema::Param`] is a value; `Param::resolved` is infallible there).
pub fn construct_branch_component(
    c: &schema::BranchComponent,
    env: &ConstructEnv<'_>,
) -> Result<Constructed, UserCodeError> {
    use schema::BranchComponent as C;
    let sj = env.closure_params.swamee_jain;
    let mut inertia = None;
    let component: Box<dyn BranchComponent> = match c {
        C::Pipe {
            length,
            diameter,
            roughness,
            elevation_change,
            inertia: pipe_inertia,
            friction_factor,
            diameter_out,
        } => {
            inertia = *pipe_inertia;
            Box::new(
                Pipe::new(length.resolved(), diameter.resolved(), roughness.resolved())
                    .with_elevation_change(elevation_change.resolved().unwrap_or(0.0))
                    .with_friction_params(sj)
                    .with_fixed_friction_factor(*friction_factor)
                    .with_diameter_out(*diameter_out),
            )
        }
        C::Orifice { area, cd } => Box::new(Orifice::new(area.resolved(), cd.resolved())),
        C::CavitatingVenturi {
            throat_area,
            cd,
            recovery_factor,
        } => Box::new(CavitatingVenturi::new(
            throat_area.resolved(),
            cd.resolved(),
            recovery_factor.resolved().unwrap_or(0.0),
        )),
        C::Resistance { k, area } => Box::new(FlowResistance::new(k.resolved(), area.resolved())),
        C::Valve {
            area,
            cd,
            position,
            position_schedule,
            leakage,
        } => Box::new(
            Valve::new(
                area.resolved(),
                cd.resolved(),
                position.resolved(),
                position_schedule.clone(),
            )
            .with_leakage(leakage.resolved()),
        ),
        C::CheckValve { area, cd } => Box::new(CheckValve::new(area.resolved(), cd.resolved())),
        C::DynamicCheckValve {
            area,
            cd,
            mass,
            spring_rate,
            preload,
            damping,
            stroke,
            disc_area,
            initial_position,
            leakage,
        } => Box::new(
            DynamicCheckValve::new(
                area.resolved(),
                cd.resolved(),
                mass.resolved(),
                spring_rate.resolved(),
                preload.resolved(),
                damping.resolved(),
                stroke.resolved(),
                disc_area.resolved(),
                initial_position.resolved().unwrap_or(0.0),
            )
            .with_leakage(leakage.resolved()),
        ),
        C::ReliefValve {
            crack_pressure,
            full_open_pressure,
            area,
            cd,
        } => Box::new(ReliefValve::new(
            crack_pressure.resolved(),
            full_open_pressure.resolved(),
            area.resolved(),
            cd.resolved(),
        )),
        C::Pump {
            curve,
            rated_speed,
            speed,
            efficiency,
            locked_rotor_k,
            locked_rotor_area,
        } => {
            let pump = Pump::new(curve.clone())
                .with_efficiency(efficiency.resolved())
                .with_locked_rotor(locked_rotor_k.resolved(), locked_rotor_area.resolved());
            Box::new(match rated_speed.resolved() {
                Some(rated) => pump.with_speed(rated, speed.resolved().unwrap_or(rated)),
                None => pump,
            })
        }
        C::Bend {
            diameter,
            angle,
            r_over_d,
            roughness,
        } => Box::new(
            Bend::new(
                diameter.resolved(),
                *angle,
                r_over_d.resolved(),
                roughness.resolved().unwrap_or(0.0),
            )
            .with_friction_params(sj),
        ),
        C::AreaChange { area_in, area_out } => {
            Box::new(AreaChange::new(area_in.resolved(), area_out.resolved()))
        }
        C::FlowSource {
            mass_flow,
            mass_flow_schedule,
        } => Box::new(FlowSource::new(
            mass_flow.resolved(),
            mass_flow_schedule.clone(),
        )),
        C::Regulator {
            set_pressure,
            max_cd_a,
        } => Box::new(Regulator::new(set_pressure.resolved(), max_cd_a.resolved())),
        C::HeatedPipe {
            length,
            diameter,
            roughness,
            elevation_change,
            ua,
            wall_temperature,
            boiling_model,
        } => Box::new(HeatedPipe::new(
            length.resolved(),
            diameter.resolved(),
            roughness.resolved(),
            elevation_change.resolved().unwrap_or(0.0),
            ua.resolved(),
            wall_temperature.resolved(),
            *boiling_model,
            Some(env.closure_params),
            env.miropolskii_pipe_h,
        )),
        C::DpTable {
            points,
            extrapolate,
        } => Box::new(DpTable::new(
            points,
            extrapolate.unwrap_or(Extrapolate::Clamp),
        )),
        C::CustomResistance { k, area, diameter } => Box::new(CustomResistance::new(
            k.clone(),
            area.resolved(),
            diameter.resolved(),
        )),
        C::RectChannel {
            width,
            height,
            length,
            roughness,
            elevation_change,
        } => Box::new(
            RectChannel::new(width.resolved(), height.resolved(), length.resolved())
                .with_roughness(roughness.resolved().unwrap_or(0.0))
                .with_elevation_change(elevation_change.resolved().unwrap_or(0.0))
                .with_friction_params(sj),
        ),
        C::CapillaryChannel {
            width,
            height,
            length,
            elevation_change,
            contact_angle,
            contact_angle_top,
            contact_angle_bottom,
            contact_angle_sides,
            surface_tension,
            capillary_pressure,
            gas_viscosity,
            initial_fill,
            initial_fill_from,
            stop_valve,
        } => Box::new(CapillaryChannel::new(&CapillaryChannelOptions {
            width: width.resolved(),
            height: height.resolved(),
            length: length.resolved(),
            elevation_change: elevation_change.resolved(),
            contact_angle: contact_angle.resolved(),
            contact_angle_top: contact_angle_top.resolved(),
            contact_angle_bottom: contact_angle_bottom.resolved(),
            contact_angle_sides: contact_angle_sides.resolved(),
            surface_tension: surface_tension.resolved(),
            capillary_pressure: capillary_pressure.resolved(),
            gas_viscosity: gas_viscosity.resolved(),
            initial_fill: initial_fill.resolved(),
            initial_fill_from: *initial_fill_from,
            stop_valve: stop_valve.clone(),
            friction_params: Some(sj),
        })),
        C::Injector { area, cd, model } => Box::new(Injector::new(
            area.resolved(),
            cd.resolved(),
            model.unwrap_or(InjectorModel::Dyer),
        )),
        C::Nozzle {
            throat_area,
            area_ratio,
            discharge_coefficient,
            thrust_efficiency,
        } => Box::new(Nozzle::new(
            throat_area.resolved(),
            area_ratio.resolved(),
            discharge_coefficient.resolved().unwrap_or(1.0),
            thrust_efficiency.resolved().unwrap_or(1.0),
        )),
        C::HeatExchanger {
            other_branch,
            arrangement,
            ua,
            k,
            area,
            segments,
        } => Box::new(HeatExchanger::new(
            k.resolved(),
            area.resolved(),
            HeatExchangerSpec {
                other_branch: other_branch.clone(),
                arrangement: *arrangement,
                ua: ua.resolved(),
                segments: *segments,
            },
        )),
        C::Turbine {
            speed,
            map,
            flow_model,
            design_mass_flow,
            design_inlet_pressure,
            design_inlet_temperature,
            design_pressure_ratio,
            nozzle_area,
            discharge_coefficient,
            efficiency,
            mean_diameter,
            design_velocity_ratio,
        } => {
            let flow = match (map, flow_model) {
                (Some(m), _) => {
                    TurbineFlow::Map(Box::new(m.clone()), MapScaling::of_turbine_map(m))
                }
                (None, Some(TurbineFlowModel::Nozzle)) => TurbineFlow::Nozzle(Nozzle::new(
                    nozzle_area.resolved().unwrap_or(f64::NAN),
                    1.0,
                    discharge_coefficient.resolved().unwrap_or(1.0),
                    1.0,
                )),
                (None, _) => TurbineFlow::Ellipse {
                    k: Turbine::ellipse_constant(
                        design_mass_flow.resolved().unwrap_or(f64::NAN),
                        design_inlet_pressure.resolved().unwrap_or(f64::NAN),
                        design_inlet_temperature.resolved().unwrap_or(f64::NAN),
                        design_pressure_ratio.resolved().unwrap_or(f64::NAN),
                    ),
                },
            };
            let velocity_ratio = match (mean_diameter.resolved(), design_velocity_ratio.resolved())
            {
                (Some(d), Some(v)) if map.is_none() => Some(VelocityRatioLaw {
                    mean_diameter: d,
                    optimum: v,
                }),
                _ => None,
            };
            Box::new(Turbine {
                flow,
                efficiency: efficiency.resolved().unwrap_or(1.0),
                velocity_ratio,
                speed: speed.resolved(),
            })
        }
        C::Compressor { speed, map } => Box::new(Compressor::new(map.clone(), speed.resolved())),
        C::UserComponent {
            component,
            params,
            area,
        } => Box::new(UserDefinedComponent::new(
            (env.user_definition)(component)?,
            params.as_ref(),
            area.resolved(),
            Some(format!("branch {} ({component})", env.branch_id)),
        )),
    };
    Ok(Constructed { component, inertia })
}
