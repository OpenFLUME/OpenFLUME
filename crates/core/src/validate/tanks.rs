//! Two-zone tanks: their nodes and fluids, geometry, fill limits and
//! interfacial laws, and the features they do not combine with.

use std::collections::HashMap;

use super::issue::{ParamRule, ValidationIssue};
use crate::fluid_assignment::{resolve_fluid_spec, resolved_fluid_name};
use crate::js_compat::js_number_to_string;
use crate::schema::{
    FluidModelKind, NetworkConfig, NodeId, NodeKind, OptParamExt, SolveMode, SurfaceHeatTransfer,
    TankGeometry, TankId,
};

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

        match &tank.geometry {
            TankGeometry::Sphere {} => {}
            TankGeometry::VerticalCylinder { diameter, .. } => {
                if !(*diameter > 0.0) || !diameter.is_finite() {
                    errors.push(param("geometry.diameter", ParamRule::PositiveFinite));
                }
            }
            TankGeometry::Table { points } => {
                let ok = points.len() >= 2
                    && points
                        .iter()
                        .all(|[f, a]| f.is_finite() && a.is_finite() && *a >= 0.0)
                    && points.windows(2).all(|w| w[1][0] > w[0][0])
                    && points.first().is_some_and(|p| p[0] == 0.0)
                    && points.last().is_some_and(|p| p[0] == 1.0);
                if !ok {
                    errors.push(ValidationIssue::TankTable { id: id.clone() });
                }
            }
        }
        for (field, side) in [
            ("interface.liquidSide.h", &tank.interface.liquid_side),
            ("interface.vaporSide.h", &tank.interface.vapor_side),
        ] {
            match side {
                SurfaceHeatTransfer::Constant { h } => {
                    if !(*h >= 0.0) || !h.is_finite() {
                        errors.push(param(field, ParamRule::NonNegativeFinite));
                    }
                }
            }
        }

        let liquid = config.nodes.iter().find(|n| n.id == tank.liquid);
        let ullage = config.nodes.iter().find(|n| n.id == tank.ullage);
        let (Some(liquid), Some(ullage)) = (liquid, ullage) else {
            continue; // reported by `references`
        };
        for node in [liquid, ullage] {
            if node.node_type != NodeKind::Internal {
                errors.push(ValidationIssue::TankNodeNotInternal {
                    id: id.clone(),
                    node: node.id.clone(),
                });
            }
            let model = resolve_fluid_spec(config, node).model;
            if model != FluidModelKind::RealFluid {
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
        if resolved_fluid_name(liquid) != resolved_fluid_name(ullage) {
            errors.push(ValidationIssue::TankFluidMismatch { id: id.clone() });
        }
        if let (Some(pl), Some(pu)) = (liquid.pressure.resolved(), ullage.pressure.resolved())
            && pl != pu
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
