//! Branch (fluid-network edge) validation: id uniqueness, endpoint
//! reference/type checks (via `topology`), same-fluid coupling, and
//! per-component-type parameter ranges (one match arm per component type).

use std::collections::{HashMap, HashSet};

use super::capillary::capillary_channel_param_errors;
use super::junctions::junction_inlet_branch_nodes;
use super::times_non_decreasing;
use crate::fluid_assignment::{resolve_fluid_spec, resolved_fluid_name};
use crate::schema::{
    BranchComponent, FluidModelKind, FluidNode, Param, ResistanceK, ResolvedNetworkConfig,
};
use crate::topology::{TopologyModel, is_fluid_node};

pub struct BranchValidation {
    pub errors: Vec<String>,
    pub branch_ids: HashSet<String>,
}

/// `key || "default"` of the same-fluid message.
fn shown(key: &str) -> &str {
    if key.is_empty() { "default" } else { key }
}

fn pos(p: &Param) -> f64 {
    p.resolved()
}

pub fn validate_branches(
    config: &ResolvedNetworkConfig,
    topology: &TopologyModel,
) -> BranchValidation {
    let mut errors: Vec<String> = Vec::new();
    if config.branches.is_empty() {
        errors.push("No branches defined".to_string());
    }

    // Reacting-junction inlet branches (branch id → junction node id) are the
    // ONE exception to the same-fluid rule below: a reactant stream may end at
    // an unlike-fluid junction node (`junctions` checks the rest).
    let junction_inlets = junction_inlet_branch_nodes(config);

    // `nodes.find(...)`: the FIRST node with the id.
    let mut first_node: HashMap<&str, &FluidNode> = HashMap::new();
    for n in &config.nodes {
        first_node.entry(n.id.as_str()).or_insert(n);
    }

    let mut branch_ids: HashSet<String> = HashSet::new();
    for branch in &config.branches {
        let id = &branch.id;
        if branch_ids.contains(id) {
            errors.push(format!("Duplicate branch id: {id}"));
        }
        branch_ids.insert(id.clone());

        if !is_fluid_node(topology, &branch.from) {
            errors.push(format!(
                "Branch {id} references missing node: {}",
                branch.from
            ));
        }
        if !is_fluid_node(topology, &branch.to) {
            errors.push(format!(
                "Branch {id} references missing node: {}",
                branch.to
            ));
        }
        if branch.from == branch.to {
            errors.push(format!(
                "Branch {id} must connect two different fluid nodes"
            ));
        }

        let from_node = first_node.get(branch.from.as_str()).copied();
        let to_node = first_node.get(branch.to.as_str()).copied();
        if let (Some(from_node), Some(to_node)) = (from_node, to_node) {
            let from_key = resolved_fluid_name(from_node).unwrap_or("");
            let to_key = resolved_fluid_name(to_node).unwrap_or("");
            let is_junction_inlet = junction_inlets.get(id.as_str()) == Some(&branch.to.as_str());
            if from_key != to_key && !is_junction_inlet {
                errors.push(format!(
                    "Branch {id} connects different fluids (\"{}\" and \"{}\"); unlike fluids may only couple through a solid wall or a reacting-junction inlet",
                    shown(from_key),
                    shown(to_key)
                ));
            }
        }
        let branch_fluid_model = match from_node {
            Some(n) => resolve_fluid_spec(config, n).model,
            None => config.fluid.model,
        };

        if let Some(m) = branch.initial_mdot
            && !m.is_finite()
        {
            errors.push(format!("Branch {id} initialMdot must be a finite number"));
        }

        let mut push = |msg: String| errors.push(msg);
        match &branch.component {
            BranchComponent::Pipe {
                length,
                diameter,
                roughness,
                friction_factor,
                diameter_out,
                ..
            } => {
                if pos(length) <= 0.0 {
                    push(format!("Pipe {id} length must be positive"));
                }
                if pos(diameter) <= 0.0 {
                    push(format!("Pipe {id} diameter must be positive"));
                }
                if pos(roughness) < 0.0 {
                    push(format!("Pipe {id} roughness must be non-negative"));
                }
                if let Some(f) = friction_factor
                    && (!f.is_finite() || *f < 0.0)
                {
                    push(format!(
                        "Pipe {id} frictionFactor must be a non-negative finite number"
                    ));
                }
                if let Some(d) = diameter_out
                    && (!d.is_finite() || *d <= 0.0)
                {
                    push(format!(
                        "Pipe {id} diameterOut must be a positive finite number"
                    ));
                }
            }
            BranchComponent::Orifice { area, cd } => {
                // The compressible/incompressible closure is picked
                // automatically from the branch's fluid model at solve time
                // (components::orifice, solver::kernel) — there is no
                // separate declared type to validate against a required
                // fluid model.
                if pos(area) <= 0.0 {
                    push(format!("Orifice {id} area must be positive"));
                }
                if pos(cd) <= 0.0 {
                    push(format!("Orifice {id} cd must be positive"));
                }
            }
            BranchComponent::CavitatingVenturi {
                throat_area, cd, ..
            } => {
                if pos(throat_area) <= 0.0 {
                    push(format!(
                        "Cavitating venturi {id} throatArea must be positive"
                    ));
                }
                if pos(cd) <= 0.0 {
                    push(format!("Cavitating venturi {id} cd must be positive"));
                }
                if branch_fluid_model != FluidModelKind::RealFluid {
                    push(format!(
                        "Cavitating venturi {id} requires realFluid fluid model with saturation support"
                    ));
                }
            }
            BranchComponent::Resistance { k, area } => {
                if pos(k) < 0.0 {
                    push(format!("Resistance {id} k must be non-negative"));
                }
                if pos(area) <= 0.0 {
                    push(format!("Resistance {id} area must be positive"));
                }
            }
            BranchComponent::Valve {
                area,
                cd,
                position,
                position_schedule,
            } => {
                if pos(area) <= 0.0 {
                    push(format!("Valve {id} area must be positive"));
                }
                if pos(cd) <= 0.0 {
                    push(format!("Valve {id} cd must be positive"));
                }
                let position = pos(position);
                if position < 0.0 || position > 1.0 {
                    push(format!("Valve {id} position must be in [0,1]"));
                }
                if let Some(schedule) = position_schedule
                    && schedule.len() > 1
                {
                    if !times_non_decreasing(schedule) {
                        push(format!(
                            "Valve {id} positionSchedule times must be non-decreasing"
                        ));
                    }
                    if schedule.iter().any(|[_, p]| *p < 0.0 || *p > 1.0) {
                        push(format!(
                            "Valve {id} positionSchedule values must be in [0,1]"
                        ));
                    }
                }
            }
            BranchComponent::CheckValve { area, cd } => {
                if pos(area) <= 0.0 {
                    push(format!("Check valve {id} area must be positive"));
                }
                if pos(cd) <= 0.0 {
                    push(format!("Check valve {id} cd must be positive"));
                }
            }
            BranchComponent::DynamicCheckValve {
                area,
                cd,
                mass,
                spring_rate,
                preload,
                damping,
                stroke,
                disc_area,
                initial_position,
            } => {
                if pos(area) <= 0.0 {
                    push(format!("Dynamic check valve {id} area must be positive"));
                }
                if pos(cd) <= 0.0 {
                    push(format!("Dynamic check valve {id} cd must be positive"));
                }
                if disc_area.as_ref().is_some_and(|d| pos(d) <= 0.0) {
                    push(format!(
                        "Dynamic check valve {id} discArea must be positive"
                    ));
                }
                if !(pos(mass) > 0.0) {
                    push(format!("Dynamic check valve {id} mass must be positive"));
                }
                if !(pos(spring_rate) > 0.0) {
                    push(format!(
                        "Dynamic check valve {id} springRate must be positive"
                    ));
                }
                if pos(preload) < 0.0 {
                    push(format!(
                        "Dynamic check valve {id} preload must be non-negative"
                    ));
                }
                if pos(damping) < 0.0 {
                    push(format!(
                        "Dynamic check valve {id} damping must be non-negative"
                    ));
                }
                if !(pos(stroke) > 0.0) {
                    push(format!("Dynamic check valve {id} stroke must be positive"));
                }
                if initial_position
                    .as_ref()
                    .is_some_and(|p| pos(p) < 0.0 || pos(p) > 1.0)
                {
                    push(format!(
                        "Dynamic check valve {id} initialPosition must be in [0,1]"
                    ));
                }
            }
            BranchComponent::ReliefValve {
                crack_pressure,
                full_open_pressure,
                area,
                cd,
            } => {
                if pos(area) <= 0.0 {
                    push(format!("Relief valve {id} area must be positive"));
                }
                if pos(cd) <= 0.0 {
                    push(format!("Relief valve {id} cd must be positive"));
                }
                if pos(crack_pressure) < 0.0 {
                    push(format!(
                        "Relief valve {id} crackPressure must be non-negative"
                    ));
                }
                if pos(full_open_pressure) <= pos(crack_pressure) {
                    push(format!(
                        "Relief valve {id} fullOpenPressure must exceed crackPressure"
                    ));
                }
            }
            BranchComponent::Pump { curve } => {
                if curve.is_empty() {
                    push(format!(
                        "Pump {id} curve must be a non-empty array of [flow, rise] points"
                    ));
                } else {
                    if curve.windows(2).any(|w| w[1][1] > w[0][1]) {
                        push(format!(
                            "Pump {id} curve must have monotonically decreasing rise"
                        ));
                    }
                    // Pump.interpolate assumes flow points sorted ascending
                    // (segment scan + end-slope extrapolation are both wrong
                    // on unsorted input).
                    if curve.windows(2).any(|w| w[1][0] <= w[0][0]) {
                        push(format!(
                            "Pump {id} curve flow points must be strictly increasing"
                        ));
                    }
                }
            }
            BranchComponent::Bend {
                diameter,
                angle,
                r_over_d,
                roughness,
            } => {
                if pos(diameter) <= 0.0 {
                    push(format!("Bend {id} diameter must be positive"));
                }
                if *angle <= 0.0 || *angle > 180.0 {
                    push(format!("Bend {id} angle must be in (0,180]"));
                }
                if pos(r_over_d) < 0.0 {
                    push(format!("Bend {id} rOverD must be non-negative"));
                }
                if roughness.as_ref().is_some_and(|r| pos(r) < 0.0) {
                    push(format!("Bend {id} roughness must be non-negative"));
                }
            }
            BranchComponent::AreaChange { area_in, area_out } => {
                if pos(area_in) <= 0.0 {
                    push(format!("Area change {id} areaIn must be positive"));
                }
                if pos(area_out) <= 0.0 {
                    push(format!("Area change {id} areaOut must be positive"));
                }
            }
            BranchComponent::FlowSource {
                mass_flow_schedule, ..
            } => {
                if let Some(schedule) = mass_flow_schedule
                    && schedule.len() > 1
                    && !times_non_decreasing(schedule)
                {
                    push(format!(
                        "Flow source {id} massFlowSchedule times must be non-decreasing"
                    ));
                }
            }
            BranchComponent::Regulator {
                set_pressure,
                max_cd_a,
            } => {
                if pos(max_cd_a) <= 0.0 {
                    push(format!("Regulator {id} maxCdA must be positive"));
                }
                if pos(set_pressure) <= 0.0 {
                    push(format!("Regulator {id} setPressure must be positive"));
                }
            }
            BranchComponent::HeatedPipe {
                length,
                diameter,
                roughness,
                ua,
                ..
            } => {
                if pos(length) <= 0.0 {
                    push(format!("Heated pipe {id} length must be positive"));
                }
                if pos(diameter) <= 0.0 {
                    push(format!("Heated pipe {id} diameter must be positive"));
                }
                if pos(roughness) < 0.0 {
                    push(format!("Heated pipe {id} roughness must be non-negative"));
                }
                if pos(ua) < 0.0 {
                    push(format!("Heated pipe {id} ua must be non-negative"));
                }
            }
            BranchComponent::DpTable { points, .. } => {
                if points.len() < 2 {
                    push(format!(
                        "DpTable {id} points must be an array of at least 2 [mdot, dP] points"
                    ));
                } else if points.iter().any(|[m, d]| !m.is_finite() || !d.is_finite()) {
                    push(format!("DpTable {id} points must be finite numbers"));
                } else if points.windows(2).any(|w| w[1][0] <= w[0][0]) {
                    push(format!(
                        "DpTable {id} point mdot values must be strictly increasing"
                    ));
                }
            }
            BranchComponent::CustomResistance { k, area, diameter } => {
                if pos(area) <= 0.0 {
                    push(format!("Custom resistance {id} area must be positive"));
                }
                match k {
                    ResistanceK::Constant(k) => {
                        if !k.is_finite() || *k < 0.0 {
                            push(format!(
                                "Custom resistance {id} k must be a finite non-negative number"
                            ));
                        }
                    }
                    ResistanceK::Table { k_table } => {
                        if k_table.len() < 2 {
                            push(format!(
                                "Custom resistance {id} kTable must have at least 2 [Re, K] points"
                            ));
                        } else {
                            if k_table.iter().any(|[re, kv]| {
                                !re.is_finite() || *re < 0.0 || !kv.is_finite() || *kv < 0.0
                            }) {
                                push(format!(
                                    "Custom resistance {id} kTable Re/K values must be finite and non-negative"
                                ));
                            }
                            if k_table.windows(2).any(|w| w[1][0] <= w[0][0]) {
                                push(format!(
                                    "Custom resistance {id} kTable Re values must be strictly increasing"
                                ));
                            }
                        }
                        if !diameter.as_ref().is_some_and(|d| pos(d) > 0.0) {
                            push(format!(
                                "Custom resistance {id} requires positive diameter when kTable is used (Re length scale)"
                            ));
                        }
                    }
                }
                if diameter.as_ref().is_some_and(|d| !(pos(d) > 0.0)) {
                    push(format!(
                        "Custom resistance {id} diameter must be positive if provided"
                    ));
                }
            }
            BranchComponent::RectChannel {
                width,
                height,
                length,
                roughness,
                elevation_change,
            } => {
                for (name, v) in [("width", width), ("height", height), ("length", length)] {
                    let v = pos(v);
                    if !(v.is_finite() && v > 0.0) {
                        push(format!("Rect channel {id} {name} must be positive"));
                    }
                }
                if roughness
                    .as_ref()
                    .is_some_and(|r| !(pos(r).is_finite() && pos(r) >= 0.0))
                {
                    push(format!(
                        "Rect channel {id} roughness must be a non-negative finite number"
                    ));
                }
                if elevation_change
                    .as_ref()
                    .is_some_and(|e| !pos(e).is_finite())
                {
                    push(format!(
                        "Rect channel {id} elevationChange must be a finite number"
                    ));
                }
            }
            BranchComponent::CapillaryChannel { .. } => {
                errors.extend(capillary_channel_param_errors(id, &branch.component));
                if branch_fluid_model != FluidModelKind::Incompressible {
                    errors.push(format!(
                        "Capillary channel {id} requires an incompressible network fluid (the liquid); got {}",
                        branch_fluid_model.as_str()
                    ));
                }
            }
            BranchComponent::UserComponent {
                component,
                params,
                area,
            } => {
                if component.is_empty() {
                    push(format!(
                        "User component {id} component (library name) must be a non-empty string"
                    ));
                } else if !config
                    .component_library
                    .as_ref()
                    .is_some_and(|lib| lib.contains_key(component))
                {
                    // Own keys only: prototype members such as "toString" or
                    // "constructor" must not resolve as library entries.
                    push(format!(
                        "User component {id} references unknown componentLibrary entry: {component}"
                    ));
                }
                if area.as_ref().is_some_and(|a| !(pos(a) > 0.0)) {
                    push(format!(
                        "User component {id} area must be positive if provided"
                    ));
                }
                for (key, value) in params.iter().flatten() {
                    if !value.is_finite() {
                        push(format!(
                            "User component {id} param \"{key}\" must be a finite number"
                        ));
                    }
                }
            }
        }
    }

    BranchValidation { errors, branch_ids }
}
