//! Referential integrity — the invariants the EDITOR maintains, checked on
//! their own so a document boundary can accept work in progress without
//! accepting a network the editor could never have produced.
//!
//! `validate_network` answers "can the solver run this?" and is the wrong
//! question for opening a file: a model with no boundary node yet, or a
//! transient without volumes, is an ordinary half-finished state that Save
//! wrote without complaint and must reopen. A branch whose endpoint does not
//! exist is different in kind — every editor operation preserves endpoint
//! existence (removing a node removes its incident branches), so the canvas
//! assumes it and a violation is not "unfinished", it is malformed.
//!
//! Kept deliberately small: element ids unique within their namespace, and
//! every reference to another element resolvable.

use std::collections::HashSet;

use super::issue::{EntityKind, ValidationIssue, issue_messages};
use crate::schema::NetworkConfig;
use crate::schema::{BranchId, ConductorId, InterfaceId, NodeId, TankId};

/// The reference and id problems as message strings.
#[must_use]
pub fn validate_references(config: &NetworkConfig) -> Vec<String> {
    issue_messages(validate_references_issues(config))
}

/// [`validate_references`] with typed issues.
#[must_use]
pub fn validate_references_issues(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();

    let mut fluid_ids: HashSet<&NodeId> = HashSet::new();
    for node in &config.nodes {
        if !fluid_ids.insert(&node.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Node,
                id: node.id.to_string(),
            });
        }
    }
    let mut thermal_ids = fluid_ids.clone();
    for solid in config.solid_nodes.iter().flatten() {
        if !thermal_ids.insert(&solid.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Node,
                id: solid.id.to_string(),
            });
        }
    }

    let mut branch_ids: HashSet<&BranchId> = HashSet::new();
    for branch in &config.branches {
        if !branch_ids.insert(&branch.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Branch,
                id: branch.id.to_string(),
            });
        }
        for end in [&branch.from, &branch.to] {
            if !fluid_ids.contains(end) {
                errors.push(ValidationIssue::BranchMissingNode {
                    branch: branch.id.clone(),
                    node: end.clone(),
                });
            }
        }
    }

    let mut conductor_ids: HashSet<&ConductorId> = HashSet::new();
    for cond in config.conductors.iter().flatten() {
        if !conductor_ids.insert(&cond.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Conductor,
                id: cond.id.to_string(),
            });
        }
        for end in [&cond.from, &cond.to] {
            if !thermal_ids.contains(end) {
                errors.push(ValidationIssue::ConductorMissingNode {
                    conductor: cond.id.clone(),
                    node: end.clone(),
                });
            }
        }
    }

    errors.extend(interface_reference_issues(config));
    errors.extend(tank_reference_issues(config));

    let mut group_ids: HashSet<&str> = HashSet::new();
    for group in config.groups.iter().flatten() {
        if !group_ids.insert(&group.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Group,
                id: group.id.clone(),
            });
        }
    }
    let mut check_group = |kind: &str, id: &str, group: Option<&String>| {
        if let Some(group) = group
            && !group_ids.contains(group.as_str())
        {
            errors.push(ValidationIssue::other(format!(
                "{kind} {id} references missing group: {group}"
            )));
        }
    };
    for node in &config.nodes {
        check_group("Node", node.id.as_str(), node.group.as_ref());
    }
    for solid in config.solid_nodes.iter().flatten() {
        check_group("Node", solid.id.as_str(), solid.group.as_ref());
    }
    for note in config.notes.iter().flatten() {
        check_group("Note", &note.id, note.group.as_ref());
    }

    errors
}

/// Interface ids unique among interfaces, and both endpoints fluid nodes.
/// Shared with `validate::interfaces`, which runs it for the solver-facing
/// validation.
pub(crate) fn interface_reference_issues(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();
    let fluid_ids: HashSet<&NodeId> = config.nodes.iter().map(|n| &n.id).collect();
    let mut interface_ids: HashSet<&InterfaceId> = HashSet::new();
    for itf in config.interfaces.iter().flatten() {
        if !interface_ids.insert(&itf.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Interface,
                id: itf.id.to_string(),
            });
        }
        for end in [&itf.from, &itf.to] {
            if !fluid_ids.contains(end) {
                errors.push(ValidationIssue::InterfaceMissingNode {
                    interface: itf.id.clone(),
                    node: end.clone(),
                });
            }
        }
    }
    errors
}

/// Tank ids unique among tanks, and both zones fluid nodes.  Shared with
/// `validate::tanks`, which runs it for the solver-facing validation.
pub(crate) fn tank_reference_issues(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();
    let fluid_ids: HashSet<&NodeId> = config.nodes.iter().map(|n| &n.id).collect();
    let mut tank_ids: HashSet<&TankId> = HashSet::new();
    for tank in config.tanks.iter().flatten() {
        if !tank_ids.insert(&tank.id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Tank,
                id: tank.id.to_string(),
            });
        }
        for zone in [&tank.liquid, &tank.ullage] {
            if !fluid_ids.contains(zone) {
                errors.push(ValidationIssue::TankMissingNode {
                    tank: tank.id.clone(),
                    node: zone.clone(),
                });
            }
        }
    }
    errors
}
