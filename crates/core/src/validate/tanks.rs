//! Two-zone tanks: their nodes and fluids, geometry, fill limits and
//! interfacial laws, and the features they do not combine with.

use std::collections::HashMap;

use super::issue::{ParamRule, ValidationIssue};
use crate::fluid_assignment::{mixture_components, resolve_fluid_spec, resolved_fluid_name};
use crate::fluids::{RealFluidParams, canonicalize_fluid_name};
use crate::js_compat::js_number_to_string;
use crate::schema::{
    ConductorId, ConductorType, CylinderHeads, FluidModelKind, FluidNode, NetworkConfig, NodeId,
    NodeKind, OptParamExt, SolidKind, SolveMode, SurfaceHeatTransfer, Tank, TankGeometry, TankId,
};

/// The catalogue name of the named `realFluid` `key`.
fn catalogue_name(config: &NetworkConfig, key: &str) -> Option<&'static str> {
    let spec = config.fluids.as_ref()?.get(key)?;
    if spec.model != FluidModelKind::RealFluid {
        return None;
    }
    RealFluidParams::read(spec.params.as_ref())
        .name_text()
        .and_then(canonicalize_fluid_name)
}

/// The problems of a tank whose ullage holds the `realMixture` `mixture`
/// over a liquid of the named fluid `liquid` (`None` for the default
/// fluid).  The mixture must be the liquid's fluid and one gas that cannot
/// condense at any temperature the liquid has: a critical temperature
/// below the liquid's triple point is sufficient, since the surface is
/// never colder than the triple point.
fn mixture_issues(
    config: &NetworkConfig,
    tank: &Tank,
    mixture: &str,
    liquid: Option<&str>,
) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();
    let issue = |what: String| ValidationIssue::TankUllageMixture {
        id: tank.id.clone(),
        mixture: mixture.to_string(),
        what,
    };
    let components = mixture_components(config, mixture).unwrap_or(&[]);
    let liquid = liquid.filter(|l| !l.is_empty());
    let Some(liquid) = liquid.filter(|l| components.iter().any(|c| c == l)) else {
        errors.push(issue(format!(
            "must list the liquid's fluid{} as a component",
            liquid.map_or(String::new(), |l| format!(" \"{l}\""))
        )));
        return errors;
    };
    if components.len() != 2 {
        errors.push(issue(format!(
            "must have two components, the liquid's fluid and one non-condensable gas (it has {})",
            components.len()
        )));
        return errors;
    }
    let gas = components.iter().find(|c| *c != liquid).map(String::as_str);
    let heos = |key: Option<&str>| {
        key.and_then(|k| catalogue_name(config, k))
            .and_then(|n| openflume_heos::Fluid::by_name(n).ok())
    };
    if let (Some(g), Some(l), Some(gas)) = (heos(gas), heos(Some(liquid)), gas)
        && !(g.t_critical() < l.t_triple())
    {
        errors.push(issue(format!(
            "component \"{gas}\" condenses above the liquid's triple point (critical temperature {} K, triple point {} K); the non-condensable needs a critical temperature below it",
            js_number_to_string(g.t_critical()),
            js_number_to_string(l.t_triple())
        )));
    }
    errors
}

/// The initial pressure of a zone node \[Pa\]: its `pressure`, or the sum
/// of its `partialPressures` in the order of its mixture's components, as
/// the solver forms it.
fn initial_pressure(config: &NetworkConfig, node: &FluidNode) -> Option<f64> {
    if let Some(pk) = &node.partial_pressures {
        let components = mixture_components(config, resolved_fluid_name(node)?)?;
        return Some(
            components
                .iter()
                .map(|c| pk.get(c).copied().unwrap_or(0.0))
                .sum(),
        );
    }
    node.pressure.resolved()
}

/// The problems of `tank`'s wall bands.  `seen` maps every band conductor
/// met so far to its tank.
fn band_issues<'a>(
    config: &'a NetworkConfig,
    tank: &'a Tank,
    seen: &mut HashMap<&'a ConductorId, &'a TankId>,
) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();
    for (band, b) in tank.wall_bands.iter().enumerate() {
        let mut issue = |what: String| {
            errors.push(ValidationIssue::TankBand {
                id: tank.id.clone(),
                band,
                what,
            });
        };
        let solid = config
            .solid_nodes
            .iter()
            .flatten()
            .find(|s| s.id == b.solid);
        match solid {
            None => issue(format!("references missing solid node: {}", b.solid)),
            Some(s) if s.solid_type != SolidKind::Solid => {
                issue(format!("{} must be a solid node, not an ambient", b.solid));
            }
            Some(_) => {}
        }
        let [z0, z1] = b.z;
        if !(z0.is_finite() && z1.is_finite() && 0.0 <= z0 && z0 < z1) {
            issue("z must be [bottom, top] with 0 <= bottom < top".into());
        }
        if let Some(c) = &b.condensation
            && !(c.h >= 0.0 && c.h.is_finite())
        {
            issue("condensation.h must be a non-negative finite number".into());
        }
        for (field, conductor, zone) in [
            ("liquidConductor", &b.liquid_conductor, &tank.liquid),
            ("ullageConductor", &b.ullage_conductor, &tank.ullage),
        ] {
            if let Some(other) = seen.insert(conductor, &tank.id) {
                issue(format!(
                    "{field} {conductor} already belongs to a wall band of tank {other}"
                ));
            }
            let Some(c) = config
                .conductors
                .iter()
                .flatten()
                .find(|c| &c.id == conductor)
            else {
                issue(format!("{field} references missing conductor: {conductor}"));
                continue;
            };
            let ties = (c.from == b.solid && &c.to == zone) || (&c.from == zone && c.to == b.solid);
            if !ties {
                issue(format!(
                    "{field} {conductor} must connect {} and {zone}",
                    b.solid
                ));
            }
            match &c.spec {
                ConductorType::Convection {
                    h: Some(h),
                    correlation: None,
                    ..
                } if h.resolved().is_finite() => {}
                _ => issue(format!(
                    "{field} {conductor} must be a convection conductor with a constant h"
                )),
            }
        }
    }
    errors
}

/// The volume of `tank`, the sum of its two node volumes, when both are
/// positive literals.
fn tank_volume(config: &NetworkConfig, tank: &Tank) -> Option<f64> {
    let volume = |id: &NodeId| {
        config
            .nodes
            .iter()
            .find(|n| &n.id == id)
            .and_then(|n| n.volume.resolved())
            .filter(|v| *v > 0.0)
    };
    Some(volume(&tank.liquid)? + volume(&tank.ullage)?)
}

/// Check every tank.
pub fn validate_tanks(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let mut errors = super::references::tank_reference_issues(config);
    let tanks = config.tanks.as_deref().unwrap_or(&[]);
    if tanks.is_empty() {
        return errors;
    }
    let steady = config.settings.mode == SolveMode::Steady;
    let mut owner: HashMap<&NodeId, &TankId> = HashMap::new();
    let interface_nodes: Vec<&NodeId> = config
        .interfaces
        .iter()
        .flatten()
        .flat_map(|i| [&i.from, &i.to])
        .collect();

    let mut band_conductors: HashMap<&ConductorId, &TankId> = HashMap::new();
    for tank in tanks {
        let id = &tank.id;
        let param = |field, rule| ValidationIssue::TankParam {
            id: id.clone(),
            field,
            rule,
        };
        if steady {
            errors.push(ValidationIssue::TankNeedsTransient { id: id.clone() });
        }
        if tank.liquid == tank.ullage {
            errors.push(ValidationIssue::TankSameNode { id: id.clone() });
        }
        for zone in [&tank.liquid, &tank.ullage] {
            if let Some(other) = owner.insert(zone, id)
                && other != id
            {
                errors.push(ValidationIssue::TankNodeShared {
                    id: id.clone(),
                    node: zone.clone(),
                    other: other.clone(),
                });
            }
        }

        let positive = |v: f64| v > 0.0 && v.is_finite();
        match &tank.geometry {
            TankGeometry::Sphere {} => {}
            TankGeometry::Spheroid { diameter } => {
                if !positive(*diameter) {
                    errors.push(param("geometry.diameter", ParamRule::PositiveFinite));
                }
            }
            TankGeometry::VerticalCylinder {
                diameter,
                heads,
                head_height,
            } => {
                if !positive(*diameter) {
                    errors.push(param("geometry.diameter", ParamRule::PositiveFinite));
                }
                match heads {
                    CylinderHeads::Flat => {
                        if head_height.is_some() {
                            errors.push(ValidationIssue::TankHeadHeightUnused { id: id.clone() });
                        }
                    }
                    CylinderHeads::Ellipsoidal => {
                        // Two half-ellipsoids hold (4/3)·π r²·e; the
                        // straight section holds the rest.
                        let volume = tank_volume(config, tank);
                        let e = head_height.unwrap_or(f64::NAN);
                        if positive(*diameter) {
                            let section = std::f64::consts::PI * diameter * diameter / 4.0;
                            let length = volume.map(|v| (v - 4.0 / 3.0 * section * e) / section);
                            if !positive(e) || length.is_some_and(|l| !(l >= 0.0)) {
                                errors.push(ValidationIssue::TankHeads {
                                    id: id.clone(),
                                    length: length.map_or("?".into(), js_number_to_string),
                                });
                            }
                        }
                    }
                }
            }
            TankGeometry::Table { points } => {
                let ok = points.len() >= 2
                    && points.iter().all(|[f, a, z]| {
                        f.is_finite() && a.is_finite() && *a >= 0.0 && z.is_finite() && *z >= 0.0
                    })
                    && points
                        .windows(2)
                        .all(|w| w[1][0] > w[0][0] && w[1][2] >= w[0][2])
                    && points.first().is_some_and(|p| p[0] == 0.0)
                    && points.last().is_some_and(|p| p[0] == 1.0);
                if !ok {
                    errors.push(ValidationIssue::TankTable { id: id.clone() });
                }
            }
        }
        if let Some(a) = tank.acceleration
            && !(a >= 0.0 && a.is_finite())
        {
            errors.push(param("acceleration", ParamRule::NonNegativeFinite));
        }
        if tank.acceleration.is_none() && tank.acceleration_schedule.is_none() {
            errors.push(ValidationIssue::TankAccelerationMissing { id: id.clone() });
        }
        if let Some(s) = &tank.acceleration_schedule {
            let ok = !s.is_empty()
                && s.iter()
                    .all(|[t, a]| t.is_finite() && a.is_finite() && *a >= 0.0)
                && s.windows(2).all(|w| w[1][0] > w[0][0]);
            if !ok {
                errors.push(ValidationIssue::TankSchedule { id: id.clone() });
            }
        }
        errors.extend(band_issues(config, tank, &mut band_conductors));
        for (field, name, side) in [
            (
                "interface.liquidSide.h",
                "liquidSide",
                &tank.interface.liquid_side,
            ),
            (
                "interface.vaporSide.h",
                "vaporSide",
                &tank.interface.vapor_side,
            ),
        ] {
            match side {
                SurfaceHeatTransfer::Constant { h } => {
                    if !(*h >= 0.0) || !h.is_finite() {
                        errors.push(param(field, ParamRule::NonNegativeFinite));
                    }
                }
                SurfaceHeatTransfer::NaturalConvection {} => {
                    if matches!(tank.geometry, TankGeometry::Table { .. }) {
                        errors.push(ValidationIssue::TankNaturalConvectionTable {
                            id: id.clone(),
                            side: name,
                        });
                    }
                }
            }
        }
        if let Some(mt) = &tank.interface.mass_transfer {
            for (field, v) in [
                ("interface.massTransfer.rhoD12", mt.rho_d12),
                ("interface.massTransfer.filmThickness", mt.film_thickness),
            ] {
                if !positive(v) {
                    errors.push(param(field, ParamRule::PositiveFinite));
                }
            }
        }

        let liquid = config.nodes.iter().find(|n| n.id == tank.liquid);
        let ullage = config.nodes.iter().find(|n| n.id == tank.ullage);
        let (Some(liquid), Some(ullage)) = (liquid, ullage) else {
            continue; // reported by `references`
        };
        let ullage_mixture =
            resolve_fluid_spec(config, ullage).model == FluidModelKind::RealMixture;
        for node in [liquid, ullage] {
            if node.node_type != NodeKind::Internal {
                errors.push(ValidationIssue::TankNodeNotInternal {
                    id: id.clone(),
                    node: node.id.clone(),
                });
            }
            let model = resolve_fluid_spec(config, node).model;
            let allowed = model == FluidModelKind::RealFluid
                || (model == FluidModelKind::RealMixture && node.id == ullage.id);
            if !allowed {
                errors.push(ValidationIssue::TankNeedsRealFluid {
                    id: id.clone(),
                    node: node.id.clone(),
                    model,
                });
            }
            let law = if node.compliance.is_some() {
                Some("has a wall compliance")
            } else if node.gas_cushion.is_some() {
                Some("has a gasCushion")
            } else if interface_nodes.contains(&&node.id) {
                Some("is bounded by an interface")
            } else {
                None
            };
            if let Some(what) = law {
                errors.push(ValidationIssue::TankNodeVolumeLaw {
                    id: id.clone(),
                    node: node.id.clone(),
                    what,
                });
            }
        }
        if ullage_mixture {
            let mixture = resolved_fluid_name(ullage).unwrap_or_default();
            errors.extend(mixture_issues(
                config,
                tank,
                mixture,
                resolved_fluid_name(liquid),
            ));
            if tank.interface.mass_transfer.is_none() {
                errors.push(ValidationIssue::TankMassTransferMissing { id: id.clone() });
            }
            if tank.wall_bands.iter().any(|b| b.condensation.is_some()) {
                errors.push(ValidationIssue::TankWallFilmWithGas { id: id.clone() });
            }
        } else {
            if resolved_fluid_name(liquid) != resolved_fluid_name(ullage) {
                errors.push(ValidationIssue::TankFluidMismatch { id: id.clone() });
            }
            if tank.interface.mass_transfer.is_some() {
                errors.push(ValidationIssue::TankMassTransferUnused { id: id.clone() });
            }
        }
        if let (Some(pl), Some(pu)) = (
            initial_pressure(config, liquid),
            initial_pressure(config, ullage),
        ) && pl != pu
        {
            errors.push(ValidationIssue::TankPressureMismatch { id: id.clone() });
        }
        // The fill limits bracket the initial fill; node volumes that are
        // missing or not positive are reported by `nodes`.
        let [lo, hi] = tank.fill_limits;
        if let (Some(vl), Some(vu)) = (liquid.volume.resolved(), ullage.volume.resolved())
            && vl > 0.0
            && vu > 0.0
        {
            let fill = vl / (vl + vu);
            let ok =
                lo.is_finite() && hi.is_finite() && 0.0 < lo && lo < fill && fill < hi && hi < 1.0;
            if !ok {
                errors.push(ValidationIssue::TankFillLimits {
                    id: id.clone(),
                    fill: js_number_to_string(fill),
                });
            }
        }
    }
    errors
}
