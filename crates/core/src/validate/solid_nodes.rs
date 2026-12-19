//! Solid/ambient node validation — shares the id namespace with fluid nodes
//! (checked against `node_ids` from [`super::nodes`]).

use std::collections::HashSet;

use super::issue::{EntityKind, IssueList, ParamRule, ValidationIssue};
use super::times_non_decreasing;
use crate::schema::NodeId;
use crate::schema::{ResolvedNetworkConfig, SolidKind, SolidPropertySpec, SolveMode};
use crate::solid_properties::{SolidProperty, is_time_table_spec, validate_solid_property_spec};

pub struct SolidNodeValidation {
    pub errors: Vec<ValidationIssue>,
    pub solid_node_ids: HashSet<NodeId>,
    pub ambient_ids: HashSet<NodeId>,
}

pub fn validate_solid_nodes(
    config: &ResolvedNetworkConfig,
    node_ids: &HashSet<NodeId>,
    group_ids: &HashSet<String>,
) -> SolidNodeValidation {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let mut solid_node_ids: HashSet<NodeId> = HashSet::new();
    let mut ambient_ids: HashSet<NodeId> = HashSet::new();
    let transient = config.settings.mode == SolveMode::Transient;
    for s_node in config.solid_nodes.iter().flatten() {
        if node_ids.contains(&s_node.id) || solid_node_ids.contains(&s_node.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Node,
                id: s_node.id.to_string(),
            });
        }
        solid_node_ids.insert(s_node.id.clone());
        if let Some(group) = &s_node.group
            && !group_ids.contains(group)
        {
            errors.push(ValidationIssue::SolidNodeUnknownGroup {
                node: s_node.id.clone(),
                group: group.clone(),
            });
        }
        if let Some(pc) = &s_node.phase_change {
            if s_node.solid_type == SolidKind::Ambient {
                errors.push(ValidationIssue::PhaseChangeOnAmbient {
                    node: s_node.id.clone(),
                });
            }
            let checks = [
                ("meltingTemperature", &pc.melting_temperature),
                ("latentHeat", &pc.latent_heat),
                ("meltingRange", &pc.melting_range),
            ];
            for (field, p) in checks {
                let v = p.resolved();
                if !(v.is_finite() && v > 0.0) {
                    errors.push(ValidationIssue::PhaseChangeParam {
                        node: s_node.id.clone(),
                        field,
                        rule: ParamRule::PositiveFinite,
                    });
                }
            }
        }
        match s_node.solid_type {
            SolidKind::Ambient => {
                ambient_ids.insert(s_node.id.clone());
                // `temperature` is required by the typed schema.
                if let Some(s) = &s_node.temperature_schedule
                    && s.len() > 1
                    && !times_non_decreasing(s)
                {
                    errors.push_other(format!(
                        "Ambient node {} temperatureSchedule times must be non-decreasing",
                        s_node.id
                    ));
                }
            }
            SolidKind::Solid => {
                let owner = format!("Solid node {}", s_node.id);
                let cp = s_node.cp.as_ref();
                if transient {
                    if s_node.mass.as_ref().is_none_or(|m| m.resolved() <= 0.0) {
                        errors.push_other(format!(
                            "Solid node {} must have positive mass in transient mode",
                            s_node.id
                        ));
                    }
                    match cp {
                        None => errors.push_other(format!(
                            "Solid node {} must have positive cp in transient mode",
                            s_node.id
                        )),
                        Some(SolidPropertySpec::Constant(v)) if *v <= 0.0 => {
                            errors.push_other(format!(
                                "Solid node {} must have positive cp in transient mode",
                                s_node.id
                            ));
                        }
                        Some(SolidPropertySpec::Constant(_)) => {}
                        Some(spec) => errors.extend(ValidationIssue::others(
                            validate_solid_property_spec(Some(spec), SolidProperty::Cp, &owner),
                        )),
                    }
                } else if let Some(spec) = cp
                    && !matches!(spec, SolidPropertySpec::Constant(_))
                {
                    errors.extend(ValidationIssue::others(validate_solid_property_spec(
                        Some(spec),
                        SolidProperty::Cp,
                        &owner,
                    )));
                }
                // Time-varying cp has no steady meaning — reject it
                // explicitly (never silently evaluate at t = 0).
                if !transient && is_time_table_spec(cp) {
                    errors.push_other(format!(
                        "Solid node {}: cp timeTable is only supported in transient mode (a time-varying property has no steady-state meaning)",
                        s_node.id
                    ));
                }
            }
        }
    }

    SolidNodeValidation {
        errors,
        solid_node_ids,
        ambient_ids,
    }
}
