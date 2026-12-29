//! Fluid-node validation: groups, notes, id uniqueness, boundary-condition
//! completeness, and internal-node transient/gasCushion requirements.
//! Returns the id sets later sections need (solid-node id-collision checks,
//! branch/conductor/controller reference checks).

use std::collections::HashSet;

use super::issue::{EntityKind, IssueList, ValidationIssue};
use super::times_non_decreasing;
use crate::fluid_assignment::resolve_fluid_spec;
use crate::js_compat::js_number_to_string;
use crate::schema::NodeId;
use crate::schema::{FluidModelKind, NodeKind, ResolvedNetworkConfig, SolveMode};

pub struct NodeValidation {
    pub errors: Vec<ValidationIssue>,
    pub node_ids: HashSet<NodeId>,
    pub boundary_ids: HashSet<NodeId>,
    pub group_ids: HashSet<String>,
}

pub fn validate_nodes(config: &ResolvedNetworkConfig) -> NodeValidation {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let mut node_ids: HashSet<NodeId> = HashSet::new();
    let mut boundary_ids: HashSet<NodeId> = HashSet::new();
    let mut group_ids: HashSet<String> = HashSet::new();
    for g in config.groups.iter().flatten() {
        if group_ids.contains(&g.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Group,
                id: g.id.clone(),
            });
        }
        group_ids.insert(g.id.clone());
    }
    // Notes are annotations, not model elements: the only thing that can be
    // wrong with one is an id collision (which would break the canvas and the
    // text projection's line map) or a dangling subnetwork reference.
    let mut note_ids: HashSet<&str> = HashSet::new();
    for note in config.notes.iter().flatten() {
        if !note_ids.insert(&note.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Note,
                id: note.id.clone(),
            });
        }
        if let Some(group) = &note.group
            && !group_ids.contains(group)
        {
            errors.push(ValidationIssue::NoteUnknownGroup {
                note: note.id.clone(),
                group: group.clone(),
            });
        }
    }
    let mode = config.settings.mode;
    for node in &config.nodes {
        if node_ids.contains(&node.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Node,
                id: node.id.to_string(),
            });
        }
        node_ids.insert(node.id.clone());
        if let Some(group) = &node.group
            && !group_ids.contains(group)
        {
            errors.push(ValidationIssue::NodeUnknownGroup {
                node: node.id.clone(),
                group: group.clone(),
            });
        }
        if let Some(fluid) = &node.fluid {
            if fluid.is_empty() {
                errors.push_other(format!(
                    "Node {}: fluid must be a non-empty name from the fluids map",
                    node.id
                ));
            } else if !config
                .fluids
                .as_ref()
                .is_some_and(|f| f.contains_key(fluid))
            {
                errors.push_other(format!(
                    "Node {} references unknown fluid \"{fluid}\"",
                    node.id
                ));
            }
        }
        let node_fluid_model = resolve_fluid_spec(config, node).model;
        let pressure_set = node.pressure.is_some();
        let temperature_set = node.temperature.is_some();
        let quality_set = node.quality.is_some();
        match node.node_type {
            NodeKind::Boundary => {
                boundary_ids.insert(node.id.clone());
                if !pressure_set {
                    errors.push_other(format!("Boundary node {} missing pressure", node.id));
                }
                if !temperature_set && !quality_set {
                    errors.push_other(format!(
                        "Boundary node {} missing temperature or quality",
                        node.id
                    ));
                }
                if temperature_set && quality_set {
                    errors.push_other(format!(
                        "Boundary node {}: temperature and quality are mutually exclusive",
                        node.id
                    ));
                }
                if quality_set && node_fluid_model != FluidModelKind::RealFluid {
                    errors.push_other(format!(
                        "Boundary node {}: quality is only supported for realFluid",
                        node.id
                    ));
                }
                if let Some(s) = &node.pressure_schedule
                    && s.len() > 1
                    && !times_non_decreasing(s)
                {
                    errors.push_other(format!(
                        "Boundary node {} pressureSchedule times must be non-decreasing",
                        node.id
                    ));
                }
                if let Some(s) = &node.temperature_schedule
                    && s.len() > 1
                    && !times_non_decreasing(s)
                {
                    errors.push_other(format!(
                        "Boundary node {} temperatureSchedule times must be non-decreasing",
                        node.id
                    ));
                }
                if let Some(v) = node.fluid_front_inlet
                    && !(v.is_finite() && (0.0..=1.0).contains(&v))
                {
                    errors.push_other(format!(
                        "Boundary node {} fluidFrontInlet must be in [0,1] (got {})",
                        node.id,
                        js_number_to_string(v)
                    ));
                }
            }
            NodeKind::Internal => {
                if quality_set && node_fluid_model != FluidModelKind::RealFluid {
                    errors.push_other(format!(
                        "Internal node {}: quality is only supported for realFluid",
                        node.id
                    ));
                }
                if temperature_set && quality_set {
                    errors.push_other(format!(
                        "Internal node {}: temperature and quality are mutually exclusive",
                        node.id
                    ));
                }
                if node.fluid_front_inlet.is_some() {
                    errors.push_other(format!(
                        "Internal node {}: fluidFrontInlet is only meaningful on boundary nodes (internal nodes carry the transported state)",
                        node.id
                    ));
                }
                if mode == SolveMode::Transient {
                    if node.volume.as_ref().is_none_or(|v| v.resolved() <= 0.0) {
                        errors.push_other(format!(
                            "Internal node {} must have positive volume in transient mode",
                            node.id
                        ));
                    }
                    // A mixture node's partialPressures set its pressure
                    // (their sum).
                    if !pressure_set && node.partial_pressures.is_none() {
                        errors.push_other(format!(
                            "Internal node {} must have initial pressure in transient mode",
                            node.id
                        ));
                    }
                    if !temperature_set && !quality_set {
                        errors.push_other(format!(
                            "Internal node {} must have initial temperature or quality in transient mode",
                            node.id
                        ));
                    }
                }
                if let Some(cushion) = &node.gas_cushion {
                    if mode == SolveMode::Steady {
                        errors.push_other(format!(
                            "Node {}: gasCushion is only supported in transient mode",
                            node.id
                        ));
                    }
                    if node_fluid_model != FluidModelKind::Incompressible
                        && node_fluid_model != FluidModelKind::ExpandableLiquid
                    {
                        errors.push_other(format!(
                            "Node {}: gasCushion requires incompressible or expandableLiquid fluid model",
                            node.id
                        ));
                    }
                    let gas_volume = cushion.initial_gas_volume.resolved();
                    if gas_volume <= 0.0 {
                        errors.push_other(format!(
                            "Node {}: gasCushion initialGasVolume must be positive",
                            node.id
                        ));
                    }
                    if let Some(volume) = &node.volume
                        && gas_volume >= volume.resolved()
                    {
                        errors.push_other(format!(
                            "Node {}: gasCushion initialGasVolume must be less than node volume",
                            node.id
                        ));
                    }
                }
            }
        }
    }

    NodeValidation {
        errors,
        node_ids,
        boundary_ids,
        group_ids,
    }
}
