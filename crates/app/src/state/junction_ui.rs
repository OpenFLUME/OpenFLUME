//! The pure half of the reacting-junction editor and its results readout (the
//! logic of `JunctionSection` and `JunctionResultsSection` in
//! `PropertyPanel.tsx`; docs/combustion.md).

use indexmap::IndexMap;
use openflume_core::combustion::list_combustion_propellants;
use openflume_core::schema::{
    CombustionGasState, CombustionPropellants, FluidModelKind, JunctionConfig, JunctionInletConfig,
    JunctionModelConfig, JunctionSummary, JunctionSummaryHistory, NetworkConfig,
};

use super::solve::SolveOutput;

/// Roles each thermochemistry model's junction inlets must be mapped to
/// (validation rejects a junction missing any of them).
pub const CEA_TABLE_ROLES: [&str; 2] = ["oxidizer", "fuel"];

pub fn model_roles(model: &JunctionModelConfig) -> &'static [&'static str] {
    match model {
        JunctionModelConfig::CeaTable { .. } => &CEA_TABLE_ROLES,
    }
}

pub fn propellant_choices() -> Vec<CombustionPropellants> {
    list_combustion_propellants()
}

/// The persisted name of a propellant pair (`lox-rp1`).
pub fn propellant_name(p: CombustionPropellants) -> &'static str {
    match p {
        CombustionPropellants::LoxRp1 => "lox-rp1",
        CombustionPropellants::LoxCh4 => "lox-ch4",
    }
}

/// The product fluid must be a NAMED idealGas entry: its parameters are
/// rewritten from the thermochemistry lookup between outer iterations.
pub fn product_fluid_choices(config: &NetworkConfig) -> Vec<String> {
    config
        .fluids
        .iter()
        .flatten()
        .filter(|(_, f)| f.model == FluidModelKind::IdealGas)
        .map(|(name, _)| name.clone())
        .collect()
}

/// Junction inlets must END at the junction node, so only inbound branches are
/// role candidates: `(id, display name)`.
pub fn inbound_branches(config: &NetworkConfig, node: &str) -> Vec<(String, String)> {
    config
        .branches
        .iter()
        .filter(|b| b.to == node)
        .map(|b| {
            (
                b.id.clone(),
                b.label
                    .clone()
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| b.id.clone()),
            )
        })
        .collect()
}

/// A junction can only be declared when a named idealGas fluid exists to point
/// `productFluid` at (it is required by the schema).
pub fn can_declare_junction(config: &NetworkConfig) -> bool {
    !product_fluid_choices(config).is_empty()
}

/// The junction the toggle creates on `node`: unique id `<node>Combustor`
/// (`…Combustor2`, …), the first propellant pair, no inlets yet (which feed
/// carries which role is the user's call) and the node's own fluid as the
/// product fluid when that is an idealGas entry.  `None` without a product fluid.
pub fn new_junction(config: &NetworkConfig, node_id: &str) -> Option<JunctionConfig> {
    let choices = product_fluid_choices(config);
    let first = choices.first()?.clone();
    let node = config.nodes.iter().find(|n| n.id == node_id)?;
    let taken: Vec<&str> = config
        .junctions
        .iter()
        .flatten()
        .map(|j| j.id.as_str())
        .collect();
    let mut id = format!("{node_id}Combustor");
    let mut n = 2;
    while taken.contains(&id.as_str()) {
        id = format!("{node_id}Combustor{n}");
        n += 1;
    }
    Some(JunctionConfig {
        id,
        label: None,
        node: node_id.to_string(),
        inlets: Vec::new(),
        model: JunctionModelConfig::CeaTable {
            propellants: propellant_choices()[0],
            efficiency: None,
        },
        product_fluid: node
            .fluid
            .clone()
            .filter(|f| choices.contains(f))
            .unwrap_or(first),
    })
}

/// The junction with `branch` mapped to `role` (`None` = "Not an inlet").
pub fn with_role(junction: &JunctionConfig, branch: &str, role: Option<&str>) -> JunctionConfig {
    let mut next = junction.clone();
    next.inlets.retain(|i| i.branch != branch);
    if let Some(role) = role.filter(|r| !r.is_empty()) {
        next.inlets.push(JunctionInletConfig {
            branch: branch.to_string(),
            role: role.to_string(),
        });
    }
    next
}

/// One junction summary read from a result: a steady summary as is, a transient
/// trajectory at the selected time index (the last step when none is selected).
#[derive(Debug, Clone, PartialEq)]
pub struct JunctionReading {
    pub summary: JunctionSummary,
    /// ` @ step N` when a transient time index is selected.
    pub step_label: String,
}

fn at(h: &JunctionSummaryHistory, idx: usize) -> JunctionSummary {
    JunctionSummary {
        pc: h.pc[idx],
        product_temperature: h.product_temperature[idx],
        mdot_by_role: h
            .mdot_by_role
            .iter()
            .map(|(role, arr)| (role.clone(), arr[idx]))
            .collect::<IndexMap<_, _>>(),
        mdot_total: h.mdot_total[idx],
        of: h.of.as_ref().map(|o| o[idx]),
        gas: CombustionGasState {
            t0: h.gas.t0[idx],
            mw: h.gas.mw[idx],
            r: h.gas.r[idx],
            gamma: h.gas.gamma[idx],
            cp: h.gas.cp[idx],
            mu: h.gas.mu[idx],
            cstar: h.gas.cstar[idx],
        },
        clamped_pc: h.clamped_pc[idx],
        clamped_of: h.clamped_of[idx],
    }
}

/// The reporting summary of `junction_id` in `result`, `None` when the result
/// carries no matching junction (nothing solved yet, or not a junction).
pub fn junction_reading(
    result: &SolveOutput,
    junction_id: &str,
    time_index: Option<usize>,
) -> Option<JunctionReading> {
    match result {
        SolveOutput::Steady(r) => Some(JunctionReading {
            summary: r.junctions.as_ref()?.get(junction_id)?.clone(),
            step_label: String::new(),
        }),
        SolveOutput::Transient(r) => {
            let h = r.junctions.as_ref()?.get(junction_id)?;
            if h.pc.is_empty() {
                return None;
            }
            let idx = time_index.unwrap_or(h.pc.len() - 1).min(h.pc.len() - 1);
            Some(JunctionReading {
                summary: at(h, idx),
                step_label: time_index.map_or(String::new(), |i| format!(" @ step {i}")),
            })
        }
    }
}
