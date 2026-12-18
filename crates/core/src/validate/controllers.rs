//! PID/register controller validation (`controller_runtime`): reference /
//! type / range checks and output-target collision detection. Transient
//! solves only in v1 — steady has no dt for the PID integral/derivative
//! terms.
//!
//! The sense kind/quantity, the output kind, and the `on` trigger are closed
//! enums in the typed schema; this module does the reference and range checks.

use std::collections::{HashMap, HashSet};

use super::issue::ValidationIssue;
use crate::schema::{
    Branch, BranchComponent, ComponentKind, ControllerConfig, ControllerOutputTarget,
    ControllerSense, NetworkConfig, NodeKind, OutputLimits, ResolvedNetworkConfig, SolidKind,
    SolveMode,
};
use crate::schema::{BranchId, NodeId};

/// Id sets built by the earlier validation sections.
pub struct ControllerValidationIds<'a> {
    pub node_ids: &'a HashSet<NodeId>,
    pub boundary_ids: &'a HashSet<NodeId>,
    pub branch_ids: &'a HashSet<BranchId>,
    pub all_node_ids: &'a HashSet<&'a NodeId>,
}

pub fn validate_controllers(
    config: &ResolvedNetworkConfig,
    ids: &ControllerValidationIds,
) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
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
        errors.push(ValidationIssue::ControllersNeedTransient);
    }

    let mut controller_ids: HashSet<&str> = HashSet::new();
    let mut controller_targets: HashMap<String, &str> = HashMap::new();
    // `new Map(branches.map(...))`: the LAST branch with an id wins.
    let branch_by_id: HashMap<&str, &Branch> =
        config.branches.iter().map(|b| (b.id.as_str(), b)).collect();

    for ctrl in controllers {
        let cid = ctrl.id();
        if !controller_ids.insert(cid) {
            errors.push(ValidationIssue::DuplicateControllerId {
                id: cid.to_string(),
            });
        }

        match ctrl {
            ControllerConfig::Register(reg) => {
                if reg.register.is_empty() {
                    errors.push(ValidationIssue::ControllerRegisterEmpty {
                        id: cid.to_string(),
                    });
                }
            }
            ControllerConfig::Pid(pid) => {
                // Sense reference + quantity.
                match &pid.sense {
                    ControllerSense::Node { id, .. } => {
                        if !node_ids.contains(id) {
                            errors.push(ValidationIssue::ControllerSenseMissingNode {
                                id: cid.to_string(),
                                target: id.clone(),
                            });
                        }
                    }
                    ControllerSense::Branch { id, .. } => {
                        if !branch_ids.contains(id) {
                            errors.push(ValidationIssue::ControllerSenseMissingBranch {
                                id: cid.to_string(),
                                target: id.clone(),
                            });
                        }
                    }
                }
                // Setpoint + gains.
                if !pid.setpoint.is_finite() {
                    errors.push(ValidationIssue::ControllerSetpointNotFinite {
                        id: cid.to_string(),
                    });
                }
                for (name, g) in [
                    ("kp", pid.gains.kp),
                    ("ki", pid.gains.ki),
                    ("kd", pid.gains.kd),
                ] {
                    if !g.is_finite() {
                        errors.push(ValidationIssue::ControllerGainNotFinite {
                            id: cid.to_string(),
                            gain: name,
                        });
                    }
                }
            }
        }

        // Output target.
        let out = ctrl.output();
        match out {
            ControllerOutputTarget::ValvePosition { id } => match branch_by_id.get(id.as_str()) {
                None => errors.push(ValidationIssue::ControllerOutputMissingBranch {
                    id: cid.to_string(),
                    target: id.clone(),
                }),
                Some(branch) if !matches!(branch.component, BranchComponent::Valve { .. }) => {
                    errors.push(ValidationIssue::ControllerOutputWrongBranch {
                        id: cid.to_string(),
                        target: id.clone(),
                        expected: ComponentKind::Valve,
                        got: branch.component.kind(),
                    });
                }
                Some(_) => {}
            },
            ControllerOutputTarget::FlowRate { id } => match branch_by_id.get(id.as_str()) {
                None => errors.push(ValidationIssue::ControllerOutputMissingBranch {
                    id: cid.to_string(),
                    target: id.clone(),
                }),
                Some(branch) if !matches!(branch.component, BranchComponent::FlowSource { .. }) => {
                    errors.push(ValidationIssue::ControllerOutputWrongBranch {
                        id: cid.to_string(),
                        target: id.clone(),
                        expected: ComponentKind::FlowSource,
                        got: branch.component.kind(),
                    });
                }
                Some(_) => {}
            },
            ControllerOutputTarget::PumpSpeed { id } => match branch_by_id.get(id.as_str()) {
                None => errors.push(ValidationIssue::ControllerOutputMissingBranch {
                    id: cid.to_string(),
                    target: id.clone(),
                }),
                Some(branch) => match &branch.component {
                    BranchComponent::Pump {
                        rated_speed: None, ..
                    } => errors.push(ValidationIssue::ControllerPumpWithoutRatedSpeed {
                        id: cid.to_string(),
                        target: id.clone(),
                    }),
                    BranchComponent::Pump { .. } => {}
                    other => errors.push(ValidationIssue::ControllerOutputWrongBranch {
                        id: cid.to_string(),
                        target: id.clone(),
                        expected: ComponentKind::Pump,
                        got: other.kind(),
                    }),
                },
            },
            ControllerOutputTarget::BoundaryPressure { id }
            | ControllerOutputTarget::BoundaryTemperature { id } => {
                if !node_ids.contains(id) {
                    errors.push(ValidationIssue::ControllerOutputMissingNode {
                        id: cid.to_string(),
                        target: id.clone(),
                    });
                } else if !boundary_ids.contains(id) {
                    errors.push(ValidationIssue::ControllerOutputNotBoundary {
                        id: cid.to_string(),
                        target: id.clone(),
                    });
                }
            }
            ControllerOutputTarget::HeatInput { id } => {
                if !all_node_ids.contains(id) {
                    errors.push(ValidationIssue::ControllerOutputMissingNode {
                        id: cid.to_string(),
                        target: id.clone(),
                    });
                } else {
                    let fluid_node = config.nodes.iter().find(|n| n.id == *id);
                    let solid_node = config.solid_nodes.iter().flatten().find(|n| n.id == *id);
                    if fluid_node.is_some_and(|n| n.node_type != NodeKind::Internal)
                        || solid_node.is_some_and(|n| n.solid_type != SolidKind::Solid)
                    {
                        errors.push(ValidationIssue::ControllerHeatInputTarget {
                            id: cid.to_string(),
                            target: id.clone(),
                        });
                    }
                }
            }
        }
        let kind = out.kind_name();
        let target_key = format!("{kind}:{}", out.id());
        match controller_targets.get(&target_key) {
            Some(owner) => errors.push(ValidationIssue::ControllerTargetCollision {
                first: owner.to_string(),
                second: cid.to_string(),
                target: target_key,
            }),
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
                errors.push(ValidationIssue::ControllerLimitsNotFinite {
                    id: cid.to_string(),
                });
            } else if limits.min > limits.max {
                errors.push(ValidationIssue::ControllerLimitsOrder {
                    id: cid.to_string(),
                });
            } else {
                match out {
                    ControllerOutputTarget::ValvePosition { .. }
                        if limits.min < 0.0 || limits.max > 1.0 =>
                    {
                        errors.push(ValidationIssue::ControllerValveLimits {
                            id: cid.to_string(),
                        });
                    }
                    ControllerOutputTarget::BoundaryPressure { .. }
                    | ControllerOutputTarget::BoundaryTemperature { .. }
                        if limits.min <= 0.0 =>
                    {
                        errors.push(ValidationIssue::ControllerBoundaryLimits {
                            id: cid.to_string(),
                            kind,
                        });
                    }
                    _ => {}
                }
            }
        }
        if let ControllerConfig::Pid(pid) = ctrl
            && pid.initial_output.is_some_and(|v| !v.is_finite())
        {
            errors.push(ValidationIssue::ControllerInitialOutputNotFinite {
                id: cid.to_string(),
            });
        }
    }
    errors
}

/// Advisory controller findings: the model runs, but part of the answer may
/// not be what the user meant.  Not errors; `validate_network` never returns
/// them.
///
/// A `pumpSpeed` controller can stop its pump unless its `limits.min` is
/// above 0: the runtime clamps the output at 0 from below and nothing else
/// bounds it (a register follows arbitrary logic, a PID integrates without
/// bound).  A stopped pump without `lockedRotorK` and `lockedRotorArea` has
/// zero rise and no resistance, so it passes flow like an open pipe.  The
/// rule is deliberately conservative: it does not try to bound the register
/// or the PID response from the model.
pub fn controller_warnings(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let mut out = Vec::new();
    for c in config.controllers.iter().flatten() {
        let ControllerOutputTarget::PumpSpeed { id } = c.output() else {
            continue;
        };
        if c.limits().is_some_and(|l| l.min > 0.0) {
            continue;
        }
        let unlocked = config.branches.iter().any(|b| {
            &b.id == id
                && matches!(
                    &b.component,
                    BranchComponent::Pump {
                        locked_rotor_k,
                        locked_rotor_area,
                        ..
                    } if locked_rotor_k.is_none() || locked_rotor_area.is_none()
                )
        });
        if unlocked {
            out.push(ValidationIssue::ControllerPumpCanStopWithoutLockedRotor {
                id: c.id().to_string(),
                target: id.clone(),
            });
        }
    }
    out
}
