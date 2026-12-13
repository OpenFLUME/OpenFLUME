//! PID/register controller validation (`controller_runtime`): reference /
//! type / range checks and output-target collision detection. Transient
//! solves only in v1 — steady has no dt for the PID integral/derivative
//! terms.
//!
//! The sense kind/quantity, the output kind, and the `on` trigger are closed
//! enums in the typed schema (the TypeScript membership checks have no
//! counterpart); the reference and range checks are ported one-for-one.

use std::collections::{HashMap, HashSet};

use crate::schema::{
    Branch, BranchComponent, ControllerConfig, ControllerOutputTarget, ControllerSense, NodeKind,
    OutputLimits, ResolvedNetworkConfig, SolidKind, SolveMode,
};

/// Id sets built by the earlier validation sections.
pub struct ControllerValidationIds<'a> {
    pub node_ids: &'a HashSet<String>,
    pub boundary_ids: &'a HashSet<String>,
    pub branch_ids: &'a HashSet<String>,
    pub all_node_ids: &'a HashSet<&'a str>,
}

fn output_kind(out: &ControllerOutputTarget) -> &'static str {
    match out {
        ControllerOutputTarget::ValvePosition { .. } => "valvePosition",
        ControllerOutputTarget::FlowRate { .. } => "flowRate",
        ControllerOutputTarget::BoundaryPressure { .. } => "boundaryPressure",
        ControllerOutputTarget::BoundaryTemperature { .. } => "boundaryTemperature",
        ControllerOutputTarget::HeatInput { .. } => "heatInput",
    }
}

pub fn validate_controllers(
    config: &ResolvedNetworkConfig,
    ids: &ControllerValidationIds,
) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    let Some(controllers) = &config.controllers else {
        return errors;
    };
    let ControllerValidationIds {
        node_ids,
        boundary_ids,
        branch_ids,
        all_node_ids,
    } = ids;

    if !controllers.is_empty() && config.settings.mode != SolveMode::Transient {
        errors.push(
            "Controllers require settings.mode \"transient\" (steady solves do not support controllers)"
                .to_string(),
        );
    }

    let mut controller_ids: HashSet<&str> = HashSet::new();
    let mut controller_targets: HashMap<String, &str> = HashMap::new();
    // `new Map(branches.map(...))`: the LAST branch with an id wins.
    let branch_by_id: HashMap<&str, &Branch> =
        config.branches.iter().map(|b| (b.id.as_str(), b)).collect();

    for ctrl in controllers {
        let cid = ctrl.id();
        if !controller_ids.insert(cid) {
            errors.push(format!("Duplicate controller id: {cid}"));
        }

        match ctrl {
            ControllerConfig::Register(reg) => {
                if reg.register.is_empty() {
                    errors.push(format!(
                        "Controller {cid} register must be a non-empty string"
                    ));
                }
            }
            ControllerConfig::Pid(pid) => {
                // Sense reference + quantity.
                match &pid.sense {
                    ControllerSense::Node { id, .. } => {
                        if !node_ids.contains(id) {
                            errors.push(format!(
                                "Controller {cid} sense references missing node: {id}"
                            ));
                        }
                    }
                    ControllerSense::Branch { id, .. } => {
                        if !branch_ids.contains(id) {
                            errors.push(format!(
                                "Controller {cid} sense references missing branch: {id}"
                            ));
                        }
                    }
                }
                // Setpoint + gains.
                if !pid.setpoint.is_finite() {
                    errors.push(format!("Controller {cid} setpoint must be a finite number"));
                }
                for (name, g) in [
                    ("kp", pid.gains.kp),
                    ("ki", pid.gains.ki),
                    ("kd", pid.gains.kd),
                ] {
                    if !g.is_finite() {
                        errors.push(format!(
                            "Controller {cid} gains.{name} must be a finite number"
                        ));
                    }
                }
            }
        }

        // Output target.
        let out = ctrl.output();
        match out {
            ControllerOutputTarget::ValvePosition { id } => match branch_by_id.get(id.as_str()) {
                None => errors.push(format!(
                    "Controller {cid} output references missing branch: {id}"
                )),
                Some(branch) if !matches!(branch.component, BranchComponent::Valve { .. }) => {
                    errors.push(format!(
                        "Controller {cid} output \"{id}\" must be a valve branch (got {})",
                        branch.component.type_name()
                    ));
                }
                Some(_) => {}
            },
            ControllerOutputTarget::FlowRate { id } => match branch_by_id.get(id.as_str()) {
                None => errors.push(format!(
                    "Controller {cid} output references missing branch: {id}"
                )),
                Some(branch) if !matches!(branch.component, BranchComponent::FlowSource { .. }) => {
                    errors.push(format!(
                        "Controller {cid} output \"{id}\" must be a flowSource branch (got {})",
                        branch.component.type_name()
                    ));
                }
                Some(_) => {}
            },
            ControllerOutputTarget::BoundaryPressure { id }
            | ControllerOutputTarget::BoundaryTemperature { id } => {
                if !node_ids.contains(id) {
                    errors.push(format!(
                        "Controller {cid} output references missing node: {id}"
                    ));
                } else if !boundary_ids.contains(id) {
                    errors.push(format!(
                        "Controller {cid} output \"{id}\" must be a boundary node"
                    ));
                }
            }
            ControllerOutputTarget::HeatInput { id } => {
                if !all_node_ids.contains(id.as_str()) {
                    errors.push(format!(
                        "Controller {cid} output references missing node: {id}"
                    ));
                } else {
                    let fluid_node = config.nodes.iter().find(|n| n.id == *id);
                    let solid_node = config.solid_nodes.iter().flatten().find(|n| n.id == *id);
                    if fluid_node.is_some_and(|n| n.node_type != NodeKind::Internal)
                        || solid_node.is_some_and(|n| n.solid_type != SolidKind::Solid)
                    {
                        errors.push(format!(
                            "Controller {cid} heatInput output \"{id}\" must be an internal fluid node or finite-capacity solid node"
                        ));
                    }
                }
            }
        }
        let kind = output_kind(out);
        let target_key = format!("{kind}:{}", out.id());
        match controller_targets.get(&target_key) {
            Some(owner) => errors.push(format!(
                "Controllers \"{owner}\" and \"{cid}\" both write output target \"{target_key}\""
            )),
            None => {
                controller_targets.insert(target_key, cid);
            }
        }

        // Optional ranges.
        let limits: Option<&OutputLimits> = match ctrl {
            ControllerConfig::Pid(c) => c.limits.as_ref(),
            ControllerConfig::Register(c) => c.limits.as_ref(),
        };
        if let Some(limits) = limits {
            if !limits.min.is_finite() || !limits.max.is_finite() {
                errors.push(format!(
                    "Controller {cid} limits.min and limits.max must be finite numbers"
                ));
            } else if limits.min > limits.max {
                errors.push(format!("Controller {cid} limits.min must be <= limits.max"));
            } else if kind == "valvePosition" && (limits.min < 0.0 || limits.max > 1.0) {
                errors.push(format!(
                    "Controller {cid} valvePosition limits must stay within [0,1]"
                ));
            } else if (kind == "boundaryPressure" || kind == "boundaryTemperature")
                && limits.min <= 0.0
            {
                errors.push(format!(
                    "Controller {cid} {kind} limits must remain positive"
                ));
            }
        }
        if let ControllerConfig::Pid(pid) = ctrl
            && pid.initial_output.is_some_and(|v| !v.is_finite())
        {
            errors.push(format!(
                "Controller {cid} initialOutput must be a finite number"
            ));
        }
    }
    errors
}
