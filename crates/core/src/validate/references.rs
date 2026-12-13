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

use crate::schema::NetworkConfig;

pub fn validate_references(config: &NetworkConfig) -> Vec<String> {
    let mut errors = Vec::new();

    let mut fluid_ids: HashSet<&str> = HashSet::new();
    for node in &config.nodes {
        if !fluid_ids.insert(&node.id) {
            errors.push(format!("Duplicate node id: {}", node.id));
        }
    }
    let mut thermal_ids = fluid_ids.clone();
    for solid in config.solid_nodes.iter().flatten() {
        if !thermal_ids.insert(&solid.id) {
            errors.push(format!("Duplicate node id: {}", solid.id));
        }
    }

    let mut branch_ids: HashSet<&str> = HashSet::new();
    for branch in &config.branches {
        if !branch_ids.insert(&branch.id) {
            errors.push(format!("Duplicate branch id: {}", branch.id));
        }
        for end in [&branch.from, &branch.to] {
            if !fluid_ids.contains(end.as_str()) {
                errors.push(format!(
                    "Branch {} references missing node: {end}",
                    branch.id
                ));
            }
        }
    }

    let mut conductor_ids: HashSet<&str> = HashSet::new();
    for cond in config.conductors.iter().flatten() {
        if !conductor_ids.insert(&cond.id) {
            errors.push(format!("Duplicate conductor id: {}", cond.id));
        }
        for end in [&cond.from, &cond.to] {
            if !thermal_ids.contains(end.as_str()) {
                errors.push(format!(
                    "Conductor {} references missing node: {end}",
                    cond.id
                ));
            }
        }
    }

    let mut group_ids: HashSet<&str> = HashSet::new();
    for group in config.groups.iter().flatten() {
        if !group_ids.insert(&group.id) {
            errors.push(format!("Duplicate group id: {}", group.id));
        }
    }
    let mut check_group = |kind: &str, id: &str, group: Option<&String>| {
        if let Some(group) = group
            && !group_ids.contains(group.as_str())
        {
            errors.push(format!("{kind} {id} references missing group: {group}"));
        }
    };
    for node in &config.nodes {
        check_group("Node", &node.id, node.group.as_ref());
    }
    for solid in config.solid_nodes.iter().flatten() {
        check_group("Node", &solid.id, solid.group.as_ref());
    }
    for note in config.notes.iter().flatten() {
        check_group("Note", &note.id, note.group.as_ref());
    }

    errors
}
