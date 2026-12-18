//! Moving-boundary interfaces and wall compliance: parameter ranges, the
//! fields each interface type accepts, stroke and chamber volumes, and the
//! features they do not combine with.

use std::collections::HashSet;

use super::issue::{ParamRule, ValidationIssue};
use crate::js_compat::js_number_to_string;
use crate::schema::{Interface, InterfaceKind, NetworkConfig, NodeKind, OptParamExt, SolveMode};

/// The optional fields of an interface, by persisted name.
fn optional_fields(itf: &Interface) -> [(&'static str, Option<f64>); 9] {
    [
        ("mass", itf.mass),
        ("springRate", itf.spring_rate),
        ("preload", itf.preload),
        ("pressureDifference", itf.pressure_difference),
        ("damping", itf.damping),
        ("frictionForce", itf.friction_force),
        ("frictionVelocity", itf.friction_velocity),
        ("initialPosition", itf.initial_position),
        ("initialVelocity", itf.initial_velocity),
    ]
}

/// Whether an interface of `kind` accepts the optional field `field`.
fn applies(kind: InterfaceKind, field: &str) -> bool {
    match kind {
        InterfaceKind::Piston => field != "pressureDifference",
        InterfaceKind::Bellows => !matches!(
            field,
            "pressureDifference" | "frictionForce" | "frictionVelocity"
        ),
        InterfaceKind::Diaphragm => matches!(field, "pressureDifference" | "initialPosition"),
    }
}

/// Check every interface and every node's wall compliance.
pub fn validate_interfaces(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let mut errors = super::references::interface_reference_issues(config);

    for node in &config.nodes {
        let Some(c) = node.compliance else { continue };
        if !(c >= 0.0) || !c.is_finite() {
            errors.push(ValidationIssue::NodeComplianceValue {
                node: node.id.clone(),
            });
        }
        if node.node_type != NodeKind::Internal {
            errors.push(ValidationIssue::NodeComplianceBoundary {
                node: node.id.clone(),
            });
        }
        if node.gas_cushion.is_some() {
            errors.push(ValidationIssue::NodeComplianceGasCushion {
                node: node.id.clone(),
            });
        }
    }

    let interfaces = config.interfaces.as_deref().unwrap_or(&[]);
    let any_compliance = config.nodes.iter().any(|n| n.compliance.is_some());
    if !interfaces.is_empty() || any_compliance {
        let species = config.species.as_ref().is_some_and(|s| !s.names.is_empty());
        let fluid_front = config.conductors.iter().flatten().any(|c| {
            matches!(
                &c.spec,
                crate::schema::ConductorType::Convection {
                    correlation: Some(corr),
                    ..
                } if corr.fluid_front == Some(true)
            )
        });
        if species || fluid_front {
            errors.push(ValidationIssue::VariableVolumeUnsupported);
        }
    }

    let branch_nodes: HashSet<&str> = config
        .branches
        .iter()
        .flat_map(|b| [b.from.as_str(), b.to.as_str()])
        .collect();
    let steady = config.settings.mode == SolveMode::Steady;

    for itf in interfaces {
        let id = &itf.id;
        let param = |field, rule| ValidationIssue::InterfaceParam {
            id: id.clone(),
            field,
            rule,
        };
        if itf.from == itf.to {
            errors.push(ValidationIssue::InterfaceSelfLoop { id: id.clone() });
        }
        if !(itf.area > 0.0) || !itf.area.is_finite() {
            errors.push(param("area", ParamRule::PositiveFinite));
        }
        for (field, value) in optional_fields(itf) {
            let Some(v) = value else { continue };
            if !applies(itf.kind, field) {
                errors.push(ValidationIssue::InterfaceFieldNotApplicable {
                    id: id.clone(),
                    field,
                    kind: itf.kind,
                });
                continue;
            }
            let rule = match field {
                "mass" | "springRate" | "damping" | "frictionForce" => ParamRule::NonNegativeFinite,
                "frictionVelocity" => ParamRule::PositiveFinite,
                _ => ParamRule::Finite,
            };
            let ok = v.is_finite()
                && match rule {
                    ParamRule::NonNegativeFinite => v >= 0.0,
                    ParamRule::PositiveFinite => v > 0.0,
                    _ => true,
                };
            if !ok {
                errors.push(param(field, rule));
            }
        }
        if itf.kind == InterfaceKind::Bellows && !itf.spring_rate.is_some_and(|k| k > 0.0) {
            errors.push(param("springRate", ParamRule::Positive));
        }
        if itf.initial_velocity.is_some_and(|v| v != 0.0) && !(itf.mass_or_zero() > 0.0) {
            errors.push(param("mass", ParamRule::Positive));
        }
        let x0 = itf.initial_position_or_zero();
        let stroke_ok = itf.min_position.is_finite()
            && itf.max_position.is_finite()
            && itf.min_position < itf.max_position
            && x0 >= itf.min_position
            && x0 <= itf.max_position;
        if !stroke_ok {
            errors.push(ValidationIssue::InterfaceStroke { id: id.clone() });
        }

        let from = config.nodes.iter().find(|n| n.id == itf.from);
        let to = config.nodes.iter().find(|n| n.id == itf.to);
        let (Some(from), Some(to)) = (from, to) else {
            continue; // reported by `references`
        };
        if from.node_type == NodeKind::Boundary && to.node_type == NodeKind::Boundary {
            errors.push(ValidationIssue::InterfaceBothBoundary { id: id.clone() });
        }
        let mut sealed = false;
        for (node, sign) in [(from, 1.0), (to, -1.0)] {
            if node.node_type != NodeKind::Internal {
                continue;
            }
            if node.gas_cushion.is_some() {
                errors.push(ValidationIssue::InterfaceGasCushion {
                    id: id.clone(),
                    node: node.id.clone(),
                });
            }
            let Some(v) = node.volume.resolved().filter(|v| *v > 0.0) else {
                errors.push(ValidationIssue::InterfaceNodeVolume {
                    id: id.clone(),
                    node: node.id.clone(),
                });
                continue;
            };
            if !branch_nodes.contains(node.id.as_str()) {
                sealed = true;
            }
            if !stroke_ok || !(itf.area > 0.0) {
                continue;
            }
            // This interface's own sweep at either stop (other interfaces on
            // the same node are checked on their own).
            for stop in [itf.min_position, itf.max_position] {
                let at_stop = v + sign * itf.area * (stop - x0);
                if !(at_stop > 0.0) {
                    errors.push(ValidationIssue::InterfaceChamberVolume {
                        id: id.clone(),
                        node: node.id.clone(),
                        got: js_number_to_string(at_stop),
                    });
                    break;
                }
            }
        }
        if steady && !sealed && !itf.spring_rate.is_some_and(|k| k > 0.0) {
            errors.push(ValidationIssue::InterfaceSteadyUndetermined { id: id.clone() });
        }
    }
    errors
}
