//! Fluid specifications, species transport and reactions.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Equation-of-state class for a fluid specification.
pub const FLUID_MODELS: [FluidModelKind; 7] = [
    FluidModelKind::Incompressible,
    FluidModelKind::IdealGas,
    FluidModelKind::ExpandableLiquid,
    FluidModelKind::RealFluid,
    FluidModelKind::IncompCoolant,
    FluidModelKind::ThermallyPerfectGas,
    FluidModelKind::RealMixture,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FluidModelKind {
    Incompressible,
    IdealGas,
    ExpandableLiquid,
    RealFluid,
    /// A CoolProp `INCOMP` library liquid: a heat-transfer fluid or an
    /// aqueous solution (glycols, brines) with fitted ρ, cp, μ, k as
    /// functions of `T` and concentration (`fluids::IncompCoolant`).
    /// Params: `fluidName` (library name, `INCOMP::` prefix optional) and,
    /// for solutions, `concentration` (fraction in the fluid's mass or
    /// volume basis).
    IncompCoolant,
    /// An ideal gas with temperature-dependent cp from the NASA Glenn
    /// polynomials (`fluids::ThermallyPerfectGas`): dry air or the lean
    /// combustion products of a fuel.  Params: `fuelAirRatio` (fuel–air
    /// mass ratio, default 0 = air) and `fuel` (`"jetA"`, the default).
    ThermallyPerfectGas,
    /// A mixture of named `realFluid` entries by Dalton's law at partial
    /// density (`fluids::DaltonMixture`), evaluated on HEOS.  Params:
    /// `components` (the names of the `realFluid` entries of `fluids`, in
    /// order) and `mixingRule` (`"dalton"`, the only rule and the default).
    /// Named fluids only; a node of the mixture carries its composition.
    RealMixture,
}

impl FluidModelKind {
    /// The persisted (camelCase) name.
    pub fn as_str(self) -> &'static str {
        match self {
            FluidModelKind::Incompressible => "incompressible",
            FluidModelKind::IdealGas => "idealGas",
            FluidModelKind::ExpandableLiquid => "expandableLiquid",
            FluidModelKind::RealFluid => "realFluid",
            FluidModelKind::IncompCoolant => "incompCoolant",
            FluidModelKind::ThermallyPerfectGas => "thermallyPerfectGas",
            FluidModelKind::RealMixture => "realMixture",
        }
    }

    /// The model kind with persisted name `name`.
    pub fn from_name(name: &str) -> Option<FluidModelKind> {
        FLUID_MODELS.into_iter().find(|k| k.as_str() == name)
    }

    /// Whether the kind is a gas with an isentrope: the compressible
    /// components (nozzle, turbine, compressor) require one.
    pub fn is_compressible_gas(self) -> bool {
        match self {
            FluidModelKind::IdealGas
            | FluidModelKind::RealFluid
            | FluidModelKind::ThermallyPerfectGas
            | FluidModelKind::RealMixture => true,
            FluidModelKind::Incompressible
            | FluidModelKind::ExpandableLiquid
            | FluidModelKind::IncompCoolant => false,
        }
    }

    /// Whether the model this kind builds carries specific enthalpy as its
    /// energy unknown (`FluidCapabilities::enthalpy_state`).  The solver's
    /// global "real-fluid" numerics strategy (P–h unknowns, trust region,
    /// convergence floors) is decided from the spec kinds before any model
    /// is built, so it keys on this; a test pins it to the capability of the
    /// constructed model for every kind.
    pub fn enthalpy_state(self) -> bool {
        match self {
            FluidModelKind::RealFluid
            | FluidModelKind::IncompCoolant
            | FluidModelKind::ThermallyPerfectGas
            | FluidModelKind::RealMixture => true,
            FluidModelKind::Incompressible
            | FluidModelKind::IdealGas
            | FluidModelKind::ExpandableLiquid => false,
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

/// A `FluidSpec.params` value: number, string or list of names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FluidParamValue {
    Number(f64),
    Text(String),
    /// A list of names (`realMixture.components`).
    Names(Vec<String>),
}

impl FluidParamValue {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            FluidParamValue::Number(v) => Some(*v),
            FluidParamValue::Text(_) | FluidParamValue::Names(_) => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            FluidParamValue::Text(s) => Some(s),
            FluidParamValue::Number(_) | FluidParamValue::Names(_) => None,
        }
    }

    /// The value as a message shows it: a string as is, a number printed
    /// like JavaScript, a list as its JSON array.
    pub fn label(&self) -> String {
        match self {
            FluidParamValue::Text(s) => s.clone(),
            FluidParamValue::Number(n) => crate::js_compat::js_number_to_string(*n),
            FluidParamValue::Names(v) => serde_json::to_string(v).unwrap_or_default(),
        }
    }

    pub fn as_names(&self) -> Option<&[String]> {
        match self {
            FluidParamValue::Names(v) => Some(v),
            FluidParamValue::Number(_) | FluidParamValue::Text(_) => None,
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
    /// `incompCoolant` takes `fluidName` and `concentration` (see
    /// [`FluidModelKind::IncompCoolant`]).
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
