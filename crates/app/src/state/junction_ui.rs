//! The pure half of the reacting-junction editor and its results readout
//! (docs/combustion.md).

use indexmap::IndexMap;
use openflume_core::combustion::list_combustion_propellants;
use openflume_core::schema::{
    CombustionGasState, CombustionPropellants, FluidModelKind, JunctionConfig, JunctionInletConfig,
    JunctionModelConfig, JunctionModelKind, JunctionSummary, JunctionSummaryHistory, NetworkConfig,
    Param,
};

use super::solve::SolveOutput;

/// Roles each junction model's inlets must be mapped to (validation rejects
/// a junction missing any of them).
pub fn model_roles(model: &JunctionModelConfig) -> &'static [&'static str] {
    model.kind().roles()
}

/// Lower heating value a new burner starts from \[J/kg\]: Jet-A, 43.2 MJ/kg
/// (typical; ASTM D1655 sets a 42.8 MJ/kg minimum).
pub const DEFAULT_JET_A_LHV: f64 = 43.2e6;

/// The model a junction starts from when switched to `kind`.
pub fn default_model(kind: JunctionModelKind) -> JunctionModelConfig {
    match kind {
        JunctionModelKind::CeaTable => JunctionModelConfig::CeaTable {
            propellants: propellant_choices()[0],
            efficiency: None,
        },
        JunctionModelKind::FuelAir => JunctionModelConfig::FuelAir {
            fuel_flow: Param::Value(0.0),
            lower_heating_value: DEFAULT_JET_A_LHV,
            efficiency: None,
            fuel_enthalpy: None,
        },
    }
}

/// Editor label of each junction model.
pub fn model_label(kind: JunctionModelKind) -> &'static str {
    match kind {
        JunctionModelKind::CeaTable => "NASA CEA equilibrium table",
        JunctionModelKind::FuelAir => "Fuel–air burner (thermally perfect gas)",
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

/// The product fluid must be a NAMED entry of the model's product fluid
/// model (idealGas for the CEA table, thermallyPerfectGas for a burner): its
/// parameters are rewritten between outer iterations.
pub fn product_fluid_choices(config: &NetworkConfig, kind: JunctionModelKind) -> Vec<String> {
    let want = kind.product_fluid_model();
    config
        .fluids
        .iter()
        .flatten()
        .filter(|(_, f)| f.model == want)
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
                b.id.to_string(),
                b.label
                    .clone()
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| b.id.to_string()),
            )
        })
        .collect()
}

/// A junction can only be declared when a named idealGas or
/// thermallyPerfectGas fluid exists to point `productFluid` at (it is
/// required by the schema).
pub fn can_declare_junction(config: &NetworkConfig) -> bool {
    JunctionModelKind::ALL
        .iter()
        .any(|k| !product_fluid_choices(config, *k).is_empty())
}

/// The junction the toggle creates on `node`: unique id `<node>Combustor`
/// (`…Combustor2`, …), no inlets yet (which feed carries which role is the
/// user's call) and the node's own fluid as the product fluid when it is a
/// product-fluid entry.  A node on a thermallyPerfectGas fluid gets a
/// burner, else the CEA table with the first propellant pair.  `None`
/// without a product fluid.
pub fn new_junction(config: &NetworkConfig, node_id: &str) -> Option<JunctionConfig> {
    let node = config.nodes.iter().find(|n| n.id == node_id)?;
    let on_tpg = node
        .fluid
        .as_ref()
        .and_then(|f| config.fluids.as_ref()?.get(f))
        .is_some_and(|f| f.model == FluidModelKind::ThermallyPerfectGas);
    let kind = if on_tpg || product_fluid_choices(config, JunctionModelKind::CeaTable).is_empty() {
        JunctionModelKind::FuelAir
    } else {
        JunctionModelKind::CeaTable
    };
    let choices = product_fluid_choices(config, kind);
    let first = choices.first()?.clone();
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
        node: node_id.into(),
        inlets: Vec::new(),
        model: default_model(kind),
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
            branch: branch.into(),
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
        fuel_air_ratio: h.fuel_air_ratio.as_ref().map(|f| f[idx]),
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
