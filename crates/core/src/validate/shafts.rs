//! Shaft validation: ids, members, rotor parameters and the controller
//! targets a shaft takes over.

use std::collections::{HashMap, HashSet};

use super::issue::{IssueField, ValidationIssue};
use super::times_non_decreasing;
use crate::schema::{
    BranchComponent, ControllerConfig, ControllerOutputTarget, ResolvedNetworkConfig, SolveMode,
};

fn issue(message: String) -> ValidationIssue {
    ValidationIssue::in_field(IssueField::Shafts, message)
}

pub fn validate_shafts(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut out = Vec::new();
    let Some(shafts) = &config.shafts else {
        return out;
    };
    let branch_by_id: HashMap<&str, &BranchComponent> = config
        .branches
        .iter()
        .map(|b| (b.id.as_str(), &b.component))
        .collect();
    let transient = config.settings.mode == SolveMode::Transient;
    let mut ids = HashSet::new();
    let mut owner: HashMap<&str, &str> = HashMap::new();
    for s in shafts {
        let id = s.id.as_str();
        if !ids.insert(id) {
            out.push(issue(format!("Duplicate shaft id: {id}")));
        }
        if s.members.is_empty() {
            out.push(issue(format!("Shaft {id} has no members")));
        }
        let speed = s.speed.resolved();
        if !(speed.is_finite() && speed >= 0.0) {
            out.push(issue(format!(
                "Shaft {id} speed must be a non-negative finite number"
            )));
        }
        match &s.inertia {
            Some(i) if !(i.resolved().is_finite() && i.resolved() > 0.0) => out.push(issue(
                format!("Shaft {id} inertia must be a positive finite number"),
            )),
            None if transient => out.push(issue(format!(
                "Shaft {id} needs an inertia in a transient solve"
            ))),
            _ => {}
        }
        for (name, p) in [
            ("frictionTorque", &s.friction_torque),
            ("damping", &s.damping),
        ] {
            if p.as_ref()
                .is_some_and(|v| !(v.resolved().is_finite() && v.resolved() >= 0.0))
            {
                out.push(issue(format!(
                    "Shaft {id} {name} must be a non-negative finite number"
                )));
            }
        }
        if s.motor_torque
            .as_ref()
            .is_some_and(|v| !v.resolved().is_finite())
        {
            out.push(issue(format!(
                "Shaft {id} motorTorque must be a finite number"
            )));
        }
        if let Some(sched) = &s.motor_torque_schedule
            && (!times_non_decreasing(sched) || sched.iter().flatten().any(|v| !v.is_finite()))
        {
            out.push(issue(format!(
                "Shaft {id} motorTorqueSchedule must hold finite [t, torque] points with non-decreasing times"
            )));
        }
        for m in &s.members {
            let b = m.branch.as_str();
            if m.gear_ratio.is_some_and(|g| !(g.is_finite() && g > 0.0)) {
                out.push(issue(format!(
                    "Shaft {id} member {b} gearRatio must be a positive finite number"
                )));
            }
            if let Some(other) = owner.insert(b, id) {
                out.push(issue(format!(
                    "Branch {b} is a member of shafts {other} and {id}; a machine sits on one shaft"
                )));
            }
            match branch_by_id.get(b) {
                None => out.push(issue(format!(
                    "Shaft {id} member {b} is not a branch of the network"
                ))),
                Some(BranchComponent::Pump {
                    rated_speed,
                    locked_rotor_k,
                    locked_rotor_area,
                    ..
                }) => {
                    if rated_speed.is_none() {
                        out.push(issue(format!(
                            "Shaft {id} member {b} is a pump without ratedSpeed; the shaft sets its speed through the affinity laws"
                        )));
                    }
                    if locked_rotor_k.is_none() || locked_rotor_area.is_none() {
                        out.push(issue(format!(
                            "Pump {b} on shaft {id} needs lockedRotorK and lockedRotorArea, because a shaft can stop: the loss coefficient of the stopped rotor and the flow area it is referenced to, from vendor data or a four-quadrant test"
                        )));
                    }
                }
                Some(BranchComponent::Turbine {
                    map, mean_diameter, ..
                }) => {
                    if map.is_none() && mean_diameter.is_none() && !(speed > 0.0) {
                        out.push(issue(format!(
                            "Shaft {id} starts at rest and member {b} is a fixed-efficiency turbine, which has no torque at rest; give the turbine a map or meanDiameter and designVelocityRatio, or the shaft a positive speed"
                        )));
                    }
                }
                Some(BranchComponent::Compressor { .. }) => {}
                Some(_) => out.push(issue(format!(
                    "Shaft {id} member {b} must be a pump, turbine or compressor"
                ))),
            }
        }
    }
    for c in config.controllers.iter().flatten() {
        let out_target = match c {
            ControllerConfig::Pid(p) => &p.output,
            ControllerConfig::Register(r) => &r.output,
        };
        if let ControllerOutputTarget::PumpSpeed { id } = out_target
            && let Some(shaft) = owner.get(id.as_str())
        {
            out.push(issue(format!(
                "Controller {} writes the speed of pump {id}, which shaft {shaft} drives",
                c.id()
            )));
        }
    }
    out
}
