//! Reacting-junction validation (`schema::JunctionConfig`): reference /
//! type / fluid checks for the junction energy closure the Newton kernel
//! installs (`solver::kernel`).  The ceaTable closure replaces a coupled-h
//! energy row, which requires settings.kineticEnergy — steady always solves that
//! coupled system, and transient does too for the junction's product fluid
//! (idealGas is required below), so both modes are supported (see
//! docs/combustion.md).  A transient junction's energy closure stays
//! algebraic/quasi-steady even though the row is now reached every implicit
//! step — see the comment at the junction block in `solver::kernel`.
//!
//! The model type and propellant pair are closed enums, and `inlets`' role
//! strings are checked against the roles the model consumes.  A `fuelAir`
//! burner keeps the node's ordinary rows (fuel is a mass and enthalpy
//! source) on a thermallyPerfectGas product fluid, and its inlets must carry
//! thermally perfect air or lean products.

use std::collections::{HashMap, HashSet};

use indexmap::IndexSet;

use super::issue::{IssueField, IssueList, ValidationIssue};
use crate::fluid_assignment::{resolve_fluid_spec, resolved_fluid_name};
use crate::schema::{
    Branch, FluidModelKind, FluidNode, JunctionModelConfig, JunctionModelKind,
    ResolvedNetworkConfig,
};
use crate::schema::{BranchId, NodeId};

/// Id sets built by the earlier validation sections.
pub struct JunctionValidationIds<'a> {
    pub node_ids: &'a HashSet<NodeId>,
    pub boundary_ids: &'a HashSet<NodeId>,
    pub branch_ids: &'a HashSet<BranchId>,
}

pub fn validate_junctions(
    config: &ResolvedNetworkConfig,
    ids: &JunctionValidationIds,
) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let Some(junctions) = config.junctions.as_ref().filter(|j| !j.is_empty()) else {
        return errors;
    };
    let JunctionValidationIds {
        node_ids,
        boundary_ids,
        branch_ids,
    } = ids;

    // A burner keeps the ordinary energy row and itself selects the coupled
    // system (`SolverContext::coupled_energy`); the CEA closure replaces a
    // row that exists only when kineticEnergy selects it.
    if config.settings.kinetic_energy != Some(true)
        && junctions
            .iter()
            .any(|j| j.model.kind() == JunctionModelKind::CeaTable)
    {
        errors.push_field(IssueField::Junctions,
            "Junctions require settings.kineticEnergy (the junction closure replaces a coupled-enthalpy energy row, which exists only in that system)"
                .to_string(),
        );
    }
    if config.species.as_ref().is_some_and(|s| !s.names.is_empty()) {
        errors.push_field(IssueField::Junctions,
            "Junctions cannot be combined with species transport (species networks use the segregated energy path, which carries no junction closure row)"
                .to_string(),
        );
    }

    // `new Map(list.map(...))`: the LAST entry with an id wins.
    let branch_by_id: HashMap<&str, &Branch> =
        config.branches.iter().map(|b| (b.id.as_str(), b)).collect();
    let node_by_id: HashMap<&str, &FluidNode> =
        config.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    let mut junction_ids: HashSet<&str> = HashSet::new();
    let mut junction_nodes: HashMap<&NodeId, &str> = HashMap::new();
    let mut claimed_inlet_branches: HashMap<&BranchId, &str> = HashMap::new();

    for junction in junctions {
        if !junction_ids.insert(&junction.id) {
            errors.push_field(
                IssueField::Junctions,
                format!("Duplicate junction id: {}", junction.id),
            );
        }
        let jid = junction.id.as_str();

        // -- Junction node: existence, kind, product fluid ------------------
        let node = node_by_id.get(junction.node.as_str()).copied();
        if !node_ids.contains(&junction.node) {
            errors.push_field(
                IssueField::Junctions,
                format!("Junction {jid} references missing node: {}", junction.node),
            );
        } else if boundary_ids.contains(&junction.node) {
            errors.push_field(
                IssueField::Junctions,
                format!("Junction {jid} node \"{}\" must be internal", junction.node),
            );
        } else if let Some(owner) = junction_nodes.get(&junction.node) {
            errors.push_field(IssueField::Junctions, format!(
                "Junctions \"{owner}\" and \"{jid}\" both claim node \"{}\" (one junction per node)",
                junction.node
            ));
        } else {
            junction_nodes.insert(&junction.node, jid);
        }

        let kind = junction.model.kind();
        let want_model = kind.product_fluid_model();
        let product = &junction.product_fluid;
        if product.is_empty() {
            errors.push_field(
                IssueField::Junctions,
                format!("Junction {jid} productFluid must be a non-empty string"),
            );
        } else {
            match config.fluids.as_ref().and_then(|f| f.get(product)) {
                None => errors.push_field(IssueField::Junctions, format!(
                    "Junction {jid} productFluid references unknown fluid \"{product}\" (must be a named entry in fluids — the solver swaps its params between outer iterations)"
                )),
                Some(spec) if spec.model != want_model => errors.push_field(IssueField::Junctions, format!(
                    "Junction {jid} productFluid \"{product}\" model must be \"{}\" (got \"{}\")",
                    want_model.as_str(),
                    spec.model.as_str()
                )),
                Some(_) => {}
            }
        }
        if let Some(node) = node {
            let node_fluid_name = resolved_fluid_name(node);
            if node_fluid_name != Some(product.as_str()) {
                errors.push_field(IssueField::Junctions, format!(
                    "Junction {jid} node \"{}\" fluid (\"{}\") must match productFluid (\"{product}\")",
                    node.id,
                    node_fluid_name.unwrap_or("<default>")
                ));
            }
            let model = resolve_fluid_spec(config, node).model;
            if model != want_model {
                errors.push_field(
                    IssueField::Junctions,
                    format!(
                        "Junction {jid} node \"{}\" fluid model must be \"{}\" (got \"{}\")",
                        node.id,
                        want_model.as_str(),
                        model.as_str()
                    ),
                );
            }
        }

        // -- Inlets: existence, orientation, uniqueness ----------------------
        if junction.inlets.is_empty() {
            errors.push_field(
                IssueField::Junctions,
                format!("Junction {jid} must declare at least one inlet"),
            );
        }
        let mut roles_seen: IndexSet<&str> = IndexSet::new();
        for inlet in &junction.inlets {
            if inlet.role.is_empty() {
                errors.push_field(
                    IssueField::Junctions,
                    format!("Junction {jid} inlet role must be a non-empty string"),
                );
            } else {
                roles_seen.insert(&inlet.role);
            }
            if !branch_ids.contains(&inlet.branch) {
                errors.push_field(
                    IssueField::Junctions,
                    format!(
                        "Junction {jid} inlet references missing branch: {}",
                        inlet.branch
                    ),
                );
                continue;
            }
            if let Some(owner) = claimed_inlet_branches.get(&inlet.branch) {
                errors.push_other(format!(
                    "Branch \"{}\" is claimed as an inlet by junctions \"{owner}\" and \"{jid}\" (or twice by the same junction)",
                    inlet.branch
                ));
            } else {
                claimed_inlet_branches.insert(&inlet.branch, jid);
            }
            if let Some(branch) = branch_by_id.get(inlet.branch.as_str())
                && branch.to != junction.node
            {
                errors.push_field(IssueField::Junctions, format!(
                    "Junction {jid} inlet branch \"{}\" must END at the junction node \"{}\" (its \"to\" endpoint is \"{}\")",
                    inlet.branch, junction.node, branch.to
                ));
            }
            // A burner reads each inlet's fuel–air ratio from its upstream
            // fluid: air or lean products, both thermally perfect gases.
            if kind == JunctionModelKind::FuelAir
                && let Some(branch) = branch_by_id.get(inlet.branch.as_str())
                && let Some(up) = node_by_id.get(branch.from.as_str())
            {
                let model = resolve_fluid_spec(config, up).model;
                if model != FluidModelKind::ThermallyPerfectGas {
                    errors.push_field(IssueField::Junctions, format!(
                        "Junction {jid} inlet branch \"{}\" upstream node \"{}\" fluid model must be \"thermallyPerfectGas\" (got \"{}\")",
                        inlet.branch, up.id, model.as_str()
                    ));
                }
            }
        }

        // -- Model: roles, efficiency ---------------------------------------
        let required = kind.roles();
        let mtype = kind.as_str();
        for role in required {
            if !roles_seen.contains(role) {
                errors.push_field(
                    IssueField::Junctions,
                    format!(
                        "Junction {jid} model \"{mtype}\" requires an inlet with role \"{role}\""
                    ),
                );
            }
        }
        for role in &roles_seen {
            if !required.contains(role) {
                errors.push_field(IssueField::Junctions, format!(
                    "Junction {jid} inlet role \"{role}\" is not consumed by model \"{mtype}\" (expected: {})",
                    required.join(", ")
                ));
            }
        }
        let efficiency = match &junction.model {
            JunctionModelConfig::CeaTable { efficiency, .. } => efficiency,
            JunctionModelConfig::FuelAir {
                fuel_flow,
                lower_heating_value,
                efficiency,
                fuel_enthalpy,
            } => {
                let wf = fuel_flow.resolved();
                if !wf.is_finite() || wf < 0.0 {
                    errors.push_field(IssueField::Junctions, format!(
                        "Junction {jid} model.fuelFlow must be a finite number ≥ 0 kg/s (got {wf})"
                    ));
                }
                if !lower_heating_value.is_finite() || *lower_heating_value <= 0.0 {
                    errors.push_field(IssueField::Junctions, format!(
                        "Junction {jid} model.lowerHeatingValue must be a finite number > 0 J/kg (got {lower_heating_value})"
                    ));
                }
                if let Some(h) = fuel_enthalpy
                    && !h.is_finite()
                {
                    errors.push_field(
                        IssueField::Junctions,
                        format!("Junction {jid} model.fuelEnthalpy must be a finite number"),
                    );
                }
                efficiency
            }
        };
        if let Some(eff) = efficiency
            && (!eff.is_finite() || *eff <= 0.0 || *eff > 1.0)
        {
            errors.push_field(
                IssueField::Junctions,
                format!("Junction {jid} model.efficiency must be a finite number in (0, 1]"),
            );
        }

        // -- Outflow path: the mass balance Σṁ = 0 needs a product stream ----
        if node_ids.contains(&junction.node) {
            let inlet_branch_ids: HashSet<&str> =
                junction.inlets.iter().map(|i| i.branch.as_str()).collect();
            let has_outflow_branch = config.branches.iter().any(|b| {
                !inlet_branch_ids.contains(b.id.as_str())
                    && (b.from == junction.node || b.to == junction.node)
            });
            if !has_outflow_branch {
                errors.push_field(IssueField::Junctions, format!(
                    "Junction {jid} node \"{}\" has no product-stream branch (every attached branch is a declared inlet — the mass balance cannot close)",
                    junction.node
                ));
            }
        }
    }

    errors
}

/// Map of inlet-branch id → junction node id, for the unlike-fluid exception
/// in [`super::branches`]: a branch may connect two unlike fluids iff it is
/// a declared junction inlet ending at that junction's node.
pub fn junction_inlet_branch_nodes(config: &ResolvedNetworkConfig) -> HashMap<&str, &str> {
    let mut out = HashMap::new();
    for junction in config.junctions.iter().flatten() {
        for inlet in &junction.inlets {
            out.insert(inlet.branch.as_str(), junction.node.as_str());
        }
    }
    out
}
