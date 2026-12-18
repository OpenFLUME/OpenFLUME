//! The pure half of the shaft editor (manual §3.15): which branches may sit
//! on a shaft, a new shaft's defaults, the membership cascade when branches
//! go away, and the torque-balance readout of a solved shaft.

use std::collections::HashSet;

use openflume_core::schema::{
    Branch, BranchComponent, BranchId, NetworkConfig, Param, ShaftConfig, ShaftMember,
};

use super::solve::SolveOutput;

/// Default rotor inertia of a new shaft \[kg·m²\]: a transient solve needs
/// one, and a small rotor follows its machines quickly.
pub const DEFAULT_SHAFT_INERTIA: f64 = 0.01;

/// The message for a branch that cannot sit on a shaft.
pub const NOT_A_MACHINE: &str = "A shaft links pump, turbine and compressor branches";

/// A pump, turbine or compressor: the machines a shaft can drive.
pub fn is_machine(component: &BranchComponent) -> bool {
    matches!(
        component,
        BranchComponent::Pump { .. }
            | BranchComponent::Turbine { .. }
            | BranchComponent::Compressor { .. }
    )
}

/// The shaft `branch` sits on.
pub fn shaft_of<'a>(config: &'a NetworkConfig, branch: &str) -> Option<&'a ShaftConfig> {
    config
        .shafts
        .iter()
        .flatten()
        .find(|s| s.members.iter().any(|m| m.branch == branch))
}

/// Why `branch` cannot join a shaft (`None` when it can): it must be a
/// machine and not already on a shaft.
pub fn member_error(config: &NetworkConfig, branch: &str) -> Option<String> {
    let Some(b) = config.branches.iter().find(|b| b.id == branch) else {
        return Some(format!("Branch {branch} does not exist"));
    };
    if !is_machine(&b.component) {
        return Some(NOT_A_MACHINE.into());
    }
    shaft_of(config, branch).map(|s| format!("Branch {branch} is already on shaft {}", s.id))
}

/// The branches that may still join a shaft, in model order.
pub fn eligible_members(config: &NetworkConfig) -> Vec<&Branch> {
    config
        .branches
        .iter()
        .filter(|b| member_error(config, b.id.as_str()).is_none())
        .collect()
}

/// The speed a machine runs at \[rpm\], if it states one.
fn machine_speed(component: &BranchComponent) -> Option<f64> {
    let num = |p: &Param| p.value().filter(|v| v.is_finite() && *v > 0.0);
    match component {
        BranchComponent::Pump {
            speed, rated_speed, ..
        } => speed
            .as_ref()
            .and_then(num)
            .or_else(|| rated_speed.as_ref().and_then(num)),
        BranchComponent::Turbine { speed, .. } | BranchComponent::Compressor { speed, .. } => {
            num(speed)
        }
        _ => None,
    }
}

/// A new shaft `id` carrying `members` (gear ratio 1): it starts at the first
/// stated machine speed (0 when none states one) with
/// [`DEFAULT_SHAFT_INERTIA`].
pub fn new_shaft(config: &NetworkConfig, id: &str, members: &[BranchId]) -> ShaftConfig {
    let speed = members
        .iter()
        .filter_map(|m| config.branches.iter().find(|b| &b.id == m))
        .find_map(|b| machine_speed(&b.component))
        .unwrap_or(0.0);
    ShaftConfig {
        id: id.to_string(),
        label: None,
        members: members
            .iter()
            .map(|b| ShaftMember {
                branch: b.clone(),
                gear_ratio: None,
            })
            .collect(),
        speed: Param::Value(speed),
        inertia: Some(Param::Value(DEFAULT_SHAFT_INERTIA)),
        friction_torque: None,
        damping: None,
        motor_torque: None,
        motor_torque_schedule: None,
    }
}

/// Drop the members whose branch is gone, and the shafts this empties (a
/// shaft that had no members before is left for validation to report).
pub fn prune_shafts(config: &mut NetworkConfig) {
    let branches: HashSet<&str> = config.branches.iter().map(|b| b.id.as_str()).collect();
    let Some(shafts) = config.shafts.as_mut() else {
        return;
    };
    shafts.retain_mut(|s| {
        if s.members.is_empty() {
            return true;
        }
        s.members.retain(|m| branches.contains(m.branch.as_str()));
        !s.members.is_empty()
    });
    if shafts.is_empty() {
        config.shafts = None;
    }
}

/// Does a validation message speak about shaft `id`?
pub fn message_is_about(message: &str, id: &str) -> bool {
    message.starts_with(&format!("Shaft {id} "))
        || message.starts_with(&format!("Duplicate shaft id: {id}"))
        || message.ends_with(&format!("which shaft {id} drives"))
        || message.contains(&format!(" {id};"))
        || message.contains(&format!("shafts {id} and"))
        || message.contains(&format!(" on shaft {id} "))
}

/// One member's share of a solved shaft.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberReading {
    pub branch: String,
    /// Torque on the shaft \[N·m\] (gear ratio included; positive drives).
    pub torque: f64,
    /// Power into the shaft \[W\]: torque × shaft speed.
    pub power: f64,
}

/// A solved shaft at one state.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaftReading {
    /// \[rpm\]
    pub speed: f64,
    pub members: Vec<MemberReading>,
    pub motor_torque: f64,
    pub loss_torque: f64,
    pub net_torque: f64,
    /// Steady speed iterations.
    pub iterations: Option<u32>,
    /// `" @ step i"` for a transient sample picked on the timeline.
    pub step_label: String,
}

fn omega(rpm: f64) -> f64 {
    rpm * std::f64::consts::TAU / 60.0
}

/// The shaft's reading in `result`: the steady balance, or the transient
/// sample at `time_index` (the last one when `None`).
pub fn shaft_reading(
    result: &SolveOutput,
    shaft_id: &str,
    time_index: Option<usize>,
) -> Option<ShaftReading> {
    match result {
        SolveOutput::Steady(r) => {
            let s = r.shafts.as_ref()?.get(shaft_id)?;
            Some(ShaftReading {
                speed: s.speed,
                members: s
                    .member_torques
                    .iter()
                    .map(|(b, t)| MemberReading {
                        branch: b.to_string(),
                        torque: *t,
                        power: t * omega(s.speed),
                    })
                    .collect(),
                motor_torque: s.motor_torque,
                loss_torque: s.loss_torque,
                net_torque: s.net_torque,
                iterations: s.iterations,
                step_label: String::new(),
            })
        }
        SolveOutput::Transient(r) => {
            let h = r.shafts.as_ref()?.get(shaft_id)?;
            let last = h.speed.len().checked_sub(1)?;
            let i = time_index.unwrap_or(last).min(last);
            let at = |v: &[f64]| v.get(i).copied().unwrap_or(f64::NAN);
            let speed = at(&h.speed);
            Some(ShaftReading {
                speed,
                members: h
                    .member_torques
                    .iter()
                    .map(|(b, v)| {
                        let torque = at(v);
                        MemberReading {
                            branch: b.clone(),
                            torque,
                            power: torque * omega(speed),
                        }
                    })
                    .collect(),
                motor_torque: at(&h.motor_torque),
                loss_torque: at(&h.loss_torque),
                net_torque: at(&h.net_torque),
                iterations: None,
                step_label: time_index.map_or(String::new(), |i| format!(" @ step {i}")),
            })
        }
    }
}
