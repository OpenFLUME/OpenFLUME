//! Traversal of every formula-bindable site of a `NetworkConfig`.
//!
//! The set of sites is the `formula_fields` allowlist: node and solid fields,
//! physical-position axes, gas-cushion fields, component fields per type,
//! conductor fields, the conduction `k` formula and the convection-correlation
//! fields.  Paths use the readable form (`node 'a'.pressure`, `branch
//! 'p1'.diameter`, …).

use super::NetworkConfig;
use super::branches::BranchComponent;
use super::junctions::JunctionModelConfig;
use super::nodes::PhysicalPosition;
use super::param::{Param, ParamSlot};
use super::solids::{ConductionK, ConductorType};

type Visitor<'a> = &'a mut dyn FnMut(&str, ParamSlot<'_>);

fn opt(f: Visitor<'_>, path: &str, p: &mut Option<Param>) {
    if let Some(p) = p {
        f(path, ParamSlot::Param(p));
    }
}

fn position(f: Visitor<'_>, prefix: &str, pos: &mut Option<PhysicalPosition>) {
    if let Some(pos) = pos {
        opt(f, &format!("{prefix}.position.x"), &mut pos.x);
        opt(f, &format!("{prefix}.position.y"), &mut pos.y);
        opt(f, &format!("{prefix}.position.z"), &mut pos.z);
    }
}

impl NetworkConfig {
    /// Visit every bindable site in a stable order (fluid nodes, solid nodes,
    /// branches, conductors), passing its readable path and a mutable slot.
    /// Only sites that are present are visited.
    ///
    /// The parameter-resolution module uses this to substitute formulas;
    /// [`ResolvedNetworkConfig::new`](super::ResolvedNetworkConfig::new) uses
    /// it to prove none remain.
    pub fn visit_params_mut(&mut self, f: &mut dyn FnMut(&str, ParamSlot<'_>)) {
        for n in &mut self.nodes {
            let p = format!("node '{}'", n.id);
            opt(f, &format!("{p}.pressure"), &mut n.pressure);
            opt(f, &format!("{p}.temperature"), &mut n.temperature);
            opt(f, &format!("{p}.volume"), &mut n.volume);
            opt(f, &format!("{p}.heatInput"), &mut n.heat_input);
            position(f, &p, &mut n.position);
            if let Some(g) = &mut n.gas_cushion {
                f(
                    &format!("{p}.gasCushion.initialGasVolume"),
                    ParamSlot::Param(&mut g.initial_gas_volume),
                );
                f(
                    &format!("{p}.gasCushion.polytropicIndex"),
                    ParamSlot::Param(&mut g.polytropic_index),
                );
            }
        }
        for s in self.solid_nodes.iter_mut().flatten() {
            let p = format!("solid '{}'", s.id);
            f(
                &format!("{p}.temperature"),
                ParamSlot::Param(&mut s.temperature),
            );
            opt(f, &format!("{p}.mass"), &mut s.mass);
            opt(f, &format!("{p}.heatInput"), &mut s.heat_input);
            position(f, &p, &mut s.position);
            if let Some(pc) = &mut s.phase_change {
                let q = format!("{p}.phaseChange");
                f(
                    &format!("{q}.meltingTemperature"),
                    ParamSlot::Param(&mut pc.melting_temperature),
                );
                f(
                    &format!("{q}.latentHeat"),
                    ParamSlot::Param(&mut pc.latent_heat),
                );
                f(
                    &format!("{q}.meltingRange"),
                    ParamSlot::Param(&mut pc.melting_range),
                );
            }
        }
        for b in &mut self.branches {
            let p = format!("branch '{}'", b.id);
            visit_component(f, &p, &mut b.component);
        }
        for s in self.shafts.iter_mut().flatten() {
            let p = format!("shaft '{}'", s.id);
            f(&format!("{p}.speed"), ParamSlot::Param(&mut s.speed));
            opt(f, &format!("{p}.inertia"), &mut s.inertia);
            opt(f, &format!("{p}.frictionTorque"), &mut s.friction_torque);
            opt(f, &format!("{p}.damping"), &mut s.damping);
            opt(f, &format!("{p}.motorTorque"), &mut s.motor_torque);
        }
        for j in self.junctions.iter_mut().flatten() {
            if let JunctionModelConfig::FuelAir { fuel_flow, .. } = &mut j.model {
                f(
                    &format!("junction '{}'.model.fuelFlow", j.id),
                    ParamSlot::Param(fuel_flow),
                );
            }
        }
        for c in self.conductors.iter_mut().flatten() {
            let p = format!("conductor '{}'", c.id);
            match &mut c.spec {
                ConductorType::Conduction { k, area, length } => {
                    f(&format!("{p}.area"), ParamSlot::Param(area));
                    f(&format!("{p}.length"), ParamSlot::Param(length));
                    if matches!(k, ConductionK::Formula { .. }) {
                        f(&format!("{p}.k"), ParamSlot::ConductionK(k));
                    }
                }
                ConductorType::Convection {
                    h,
                    area,
                    correlation,
                } => {
                    opt(f, &format!("{p}.h"), h);
                    f(&format!("{p}.area"), ParamSlot::Param(area));
                    if let Some(c) = correlation {
                        let q = format!("{p}.correlation");
                        opt(f, &format!("{q}.diameter"), &mut c.diameter);
                        opt(f, &format!("{q}.flowArea"), &mut c.flow_area);
                        opt(f, &format!("{q}.axialPosition"), &mut c.axial_position);
                        opt(
                            f,
                            &format!("{q}.inletLiquidReynolds"),
                            &mut c.inlet_liquid_reynolds,
                        );
                        opt(f, &format!("{q}.segmentLength"), &mut c.segment_length);
                        opt(
                            f,
                            &format!("{q}.frontEnergyFactor"),
                            &mut c.front_energy_factor,
                        );
                        opt(
                            f,
                            &format!("{q}.rewetHysteresisOffsetK"),
                            &mut c.rewet_hysteresis_offset_k,
                        );
                    }
                }
                ConductorType::Radiation {
                    emissivity,
                    area,
                    view_factor,
                } => {
                    f(&format!("{p}.emissivity"), ParamSlot::Param(emissivity));
                    f(&format!("{p}.area"), ParamSlot::Param(area));
                    f(&format!("{p}.viewFactor"), ParamSlot::Param(view_factor));
                }
                ConductorType::HeatPipe(hp) => {
                    hp.for_each_param_mut(&mut |name, param| {
                        f(&format!("{p}.{name}"), ParamSlot::Param(param));
                    });
                }
                ConductorType::Thermoelectric(te) => {
                    te.for_each_param_mut(&mut |name, param| {
                        f(&format!("{p}.{name}"), ParamSlot::Param(param));
                    });
                }
            }
        }
    }
}

fn visit_component(f: Visitor<'_>, p: &str, c: &mut BranchComponent) {
    macro_rules! req {
        ($name:literal, $field:expr) => {
            f(&format!("{p}.{}", $name), ParamSlot::Param($field))
        };
    }
    macro_rules! optional {
        ($name:literal, $field:expr) => {
            opt(f, &format!("{p}.{}", $name), $field)
        };
    }
    match c {
        BranchComponent::Pipe {
            length,
            diameter,
            roughness,
            elevation_change,
            ..
        } => {
            req!("length", length);
            req!("diameter", diameter);
            req!("roughness", roughness);
            optional!("elevationChange", elevation_change);
        }
        BranchComponent::Orifice { area, cd } | BranchComponent::CheckValve { area, cd } => {
            req!("area", area);
            req!("cd", cd);
        }
        BranchComponent::CavitatingVenturi {
            throat_area,
            cd,
            recovery_factor,
        } => {
            req!("throatArea", throat_area);
            req!("cd", cd);
            optional!("recoveryFactor", recovery_factor);
        }
        BranchComponent::Resistance { k, area } => {
            req!("k", k);
            req!("area", area);
        }
        BranchComponent::Valve {
            area,
            cd,
            position,
            leakage,
            ..
        } => {
            req!("area", area);
            req!("cd", cd);
            req!("position", position);
            optional!("leakage", leakage);
        }
        BranchComponent::DynamicCheckValve {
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
        } => {
            req!("area", area);
            req!("cd", cd);
            optional!("discArea", disc_area);
            req!("mass", mass);
            req!("springRate", spring_rate);
            req!("preload", preload);
            req!("damping", damping);
            req!("stroke", stroke);
            optional!("initialPosition", initial_position);
            optional!("leakage", leakage);
        }
        BranchComponent::ReliefValve {
            crack_pressure,
            full_open_pressure,
            area,
            cd,
        } => {
            req!("crackPressure", crack_pressure);
            req!("fullOpenPressure", full_open_pressure);
            req!("area", area);
            req!("cd", cd);
        }
        BranchComponent::Pump {
            rated_speed,
            speed,
            efficiency,
            locked_rotor_k,
            locked_rotor_area,
            ..
        } => {
            optional!("ratedSpeed", rated_speed);
            optional!("speed", speed);
            optional!("efficiency", efficiency);
            optional!("lockedRotorK", locked_rotor_k);
            optional!("lockedRotorArea", locked_rotor_area);
        }
        BranchComponent::Turbine {
            speed,
            design_mass_flow,
            design_inlet_pressure,
            design_inlet_temperature,
            design_pressure_ratio,
            nozzle_area,
            discharge_coefficient,
            efficiency,
            mean_diameter,
            design_velocity_ratio,
            ..
        } => {
            req!("speed", speed);
            optional!("designMassFlow", design_mass_flow);
            optional!("designInletPressure", design_inlet_pressure);
            optional!("designInletTemperature", design_inlet_temperature);
            optional!("designPressureRatio", design_pressure_ratio);
            optional!("nozzleArea", nozzle_area);
            optional!("dischargeCoefficient", discharge_coefficient);
            optional!("efficiency", efficiency);
            optional!("meanDiameter", mean_diameter);
            optional!("designVelocityRatio", design_velocity_ratio);
        }
        BranchComponent::Compressor { speed, .. } => req!("speed", speed),
        BranchComponent::DpTable { .. } => {}
        BranchComponent::Bend {
            diameter,
            r_over_d,
            roughness,
            ..
        } => {
            req!("diameter", diameter);
            req!("rOverD", r_over_d);
            optional!("roughness", roughness);
        }
        BranchComponent::AreaChange { area_in, area_out } => {
            req!("areaIn", area_in);
            req!("areaOut", area_out);
        }
        BranchComponent::FlowSource { mass_flow, .. } => req!("massFlow", mass_flow),
        BranchComponent::Regulator {
            set_pressure,
            max_cd_a,
        } => {
            req!("setPressure", set_pressure);
            req!("maxCdA", max_cd_a);
        }
        BranchComponent::HeatedPipe {
            length,
            diameter,
            roughness,
            elevation_change,
            ua,
            wall_temperature,
            ..
        } => {
            req!("length", length);
            req!("diameter", diameter);
            req!("roughness", roughness);
            optional!("elevationChange", elevation_change);
            req!("ua", ua);
            req!("wallTemperature", wall_temperature);
        }
        BranchComponent::CustomResistance { area, diameter, .. } => {
            req!("area", area);
            optional!("diameter", diameter);
        }
        BranchComponent::RectChannel {
            width,
            height,
            length,
            roughness,
            elevation_change,
        } => {
            req!("width", width);
            req!("height", height);
            req!("length", length);
            optional!("roughness", roughness);
            optional!("elevationChange", elevation_change);
        }
        BranchComponent::CapillaryChannel {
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
            ..
        } => {
            req!("width", width);
            req!("height", height);
            req!("length", length);
            optional!("elevationChange", elevation_change);
            req!("contactAngle", contact_angle);
            optional!("contactAngleTop", contact_angle_top);
            optional!("contactAngleBottom", contact_angle_bottom);
            optional!("contactAngleSides", contact_angle_sides);
            optional!("surfaceTension", surface_tension);
            optional!("capillaryPressure", capillary_pressure);
            optional!("gasViscosity", gas_viscosity);
            optional!("initialFill", initial_fill);
        }
        BranchComponent::Injector { area, cd, .. } => {
            req!("area", area);
            req!("cd", cd);
        }
        BranchComponent::Nozzle {
            throat_area,
            area_ratio,
            discharge_coefficient,
            thrust_efficiency,
        } => {
            req!("throatArea", throat_area);
            req!("areaRatio", area_ratio);
            optional!("dischargeCoefficient", discharge_coefficient);
            optional!("thrustEfficiency", thrust_efficiency);
        }
        BranchComponent::HeatExchanger { ua, k, area, .. } => {
            req!("ua", ua);
            req!("k", k);
            req!("area", area);
        }
        BranchComponent::UserComponent { area, .. } => optional!("area", area),
    }
}
