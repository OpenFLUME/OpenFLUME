//! Fluid specifications, species transport and reactions.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Equation-of-state class for a fluid specification.
pub const FLUID_MODELS: [FluidModelKind; 4] = [
    FluidModelKind::Incompressible,
    FluidModelKind::IdealGas,
    FluidModelKind::ExpandableLiquid,
    FluidModelKind::RealFluid,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FluidModelKind {
    Incompressible,
    IdealGas,
    ExpandableLiquid,
    RealFluid,
}

impl FluidModelKind {
    /// The persisted (camelCase) name.
    pub fn as_str(self) -> &'static str {
        match self {
            FluidModelKind::Incompressible => "incompressible",
            FluidModelKind::IdealGas => "idealGas",
            FluidModelKind::ExpandableLiquid => "expandableLiquid",
            FluidModelKind::RealFluid => "realFluid",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FluidPreset {
    Water,
    Air,
    WaterExpandable,
}

/// A `FluidSpec.params` value: number or string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FluidParamValue {
    Number(f64),
    Text(String),
}

impl FluidParamValue {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            FluidParamValue::Number(v) => Some(*v),
            FluidParamValue::Text(_) => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            FluidParamValue::Text(s) => Some(s),
            FluidParamValue::Number(_) => None,
        }
    }
}

/// One fluid definition: the network default or an entry in `fluids`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FluidSpec {
    pub model: FluidModelKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<FluidPreset>,
    /// Model parameters.  `realFluid` takes `fluidName`, and optionally
    /// `transport: "external"` for a catalogue fluid that has no built-in
    /// viscosity or conductivity (for example R21).  The declaration says the
    /// network carries its own transport: validation then accepts the fluid and
    /// rejects any branch component or convection conductor that would need the
    /// missing viscosity or conductivity (`validate::external_transport`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<IndexMap<String, FluidParamValue>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArrheniusReaction {
    pub reactants: IndexMap<String, f64>,
    pub products: IndexMap<String, f64>,
    #[serde(rename = "A")]
    pub a: f64,
    pub b: f64,
    /// Activation energy [J/mol].
    #[serde(rename = "Ea")]
    pub ea: f64,
    /// Heat of reaction [J/kg of mixture].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_of_reaction: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpeciesConfig {
    pub names: Vec<String>,
    /// kg/mol
    pub molecular_weights: Vec<f64>,
    /// J/kg/K per species (optional, for energy coupling)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cp: Option<Vec<f64>>,
    /// J/kg per species (for heat of reaction)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formation_enthalpy: Option<Vec<f64>>,
    /// Pa·s per species (optional; defaults to 1.8e-5)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viscosity: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactions: Option<Vec<ArrheniusReaction>>,
}
