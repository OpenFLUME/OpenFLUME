//! Result types: the serialisable output of steady and transient solves.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::ids::{BranchId, ConductorId, InterfaceId, NodeId, TankId};

/// NaN-tolerant numeric deserialisation.
///
/// `JSON.stringify` writes NaN and ±Infinity as `null`, and the solvers use NaN
/// as a real sentinel in result series (a quality that is undefined outside
/// the two-phase dome, for example).  Serialising an `f64` NaN already yields
/// `null` here; these helpers map `null` back to NaN so a result round-trips
/// through JSON.  (±Infinity cannot be recovered and also reads back as NaN.)
mod nan {
    use indexmap::IndexMap;
    use serde::{Deserialize, Deserializer};

    struct N(f64);

    impl<'de> Deserialize<'de> for N {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            Ok(N(Option::<f64>::deserialize(d)?.unwrap_or(f64::NAN)))
        }
    }

    pub fn scalar<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        N::deserialize(d).map(|n| n.0)
    }

    pub fn opt_scalar<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
        // A present `null` is a NaN value, not an absent field.
        N::deserialize(d).map(|n| Some(n.0))
    }

    pub fn vec<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f64>, D::Error> {
        Ok(Vec::<N>::deserialize(d)?.into_iter().map(|n| n.0).collect())
    }

    pub fn opt_vec<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<f64>>, D::Error> {
        vec(d).map(Some)
    }

    pub fn map<'de, D: Deserializer<'de>>(d: D) -> Result<IndexMap<String, f64>, D::Error> {
        Ok(IndexMap::<String, N>::deserialize(d)?
            .into_iter()
            .map(|(k, n)| (k, n.0))
            .collect())
    }

    pub fn opt_map<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<IndexMap<String, f64>>, D::Error> {
        map(d).map(Some)
    }

    pub fn map_vec<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<IndexMap<String, Vec<f64>>, D::Error> {
        Ok(IndexMap::<String, Vec<N>>::deserialize(d)?
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().map(|n| n.0).collect()))
            .collect())
    }

    pub fn opt_map_vec<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<IndexMap<String, Vec<f64>>>, D::Error> {
        map_vec(d).map(Some)
    }
}

/// Reporting-only fluid-node properties beyond (P, T, ρ), computed once per
/// published state by `solver::derived_properties`.  Every field is
/// optional and absent — never defaulted — when the node's fluid model cannot
/// supply it: the analytic models define no absolute entropy reference and no
/// conductivity, and cp / sound speed are not single-valued inside the
/// two-phase dome.  Downstream, an absent field is simply not a channel.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeStateProperties {
    /// Specific enthalpy h [J/kg].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub enthalpy: Option<f64>,
    /// Specific internal energy u [J/kg].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub internal_energy: Option<f64>,
    /// Absolute specific entropy s [J/(kg·K)] (real fluids only).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub entropy: Option<f64>,
    /// Dynamic viscosity μ [Pa·s].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub viscosity: Option<f64>,
    /// Isobaric specific heat cp [J/(kg·K)].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub specific_heat: Option<f64>,
    /// Isochoric specific heat cv [J/(kg·K)] — real fluids only (the
    /// reporting bundle carries it; steady results publish it).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub cv: Option<f64>,
    /// Thermal conductivity k [W/(m·K)].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub thermal_conductivity: Option<f64>,
    /// Isentropic speed of sound a [m/s].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub speed_of_sound: Option<f64>,
}

/// Per-accepted-step trajectories of the reporting-only node properties, each
/// aligned 1:1 with `TransientResult.times`.  Same optionality contract as
/// [`NodeStateProperties`]: a property the fluid model cannot supply has no
/// array at all rather than an array of zeros.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeStatePropertyHistories {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub enthalpy: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub internal_energy: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub entropy: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub viscosity: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub specific_heat: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub thermal_conductivity: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub speed_of_sound: Option<Vec<f64>>,
}

/// Product-gas state from the thermochemistry model (`combustion::combustion_gas`
/// owns the model; this is the reporting form carried in results).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CombustionGasState {
    /// Equilibrium chamber (stagnation) temperature \[K\].
    #[serde(rename = "T0", deserialize_with = "nan::scalar")]
    pub t0: f64,
    /// Equilibrium mixture molecular weight [kg/mol].
    #[serde(deserialize_with = "nan::scalar")]
    pub mw: f64,
    /// Specific gas constant R = R_universal / mw [J/(kg*K)].
    #[serde(rename = "R", deserialize_with = "nan::scalar")]
    pub r: f64,
    /// Frozen-flow ideal-gas exponent — CEA's isentropic gamma_s.
    #[serde(deserialize_with = "nan::scalar")]
    pub gamma: f64,
    /// Self-consistent ideal-gas cp = gamma/(gamma-1)*R [J/(kg*K)].
    #[serde(deserialize_with = "nan::scalar")]
    pub cp: f64,
    /// Equilibrium viscosity \[Pa*s\].
    #[serde(deserialize_with = "nan::scalar")]
    pub mu: f64,
    /// CEA's own characteristic velocity c* [m/s] — a validation reference
    /// only; the driver never uses this to set network state.
    #[serde(deserialize_with = "nan::scalar")]
    pub cstar: f64,
}

/// Per-junction reporting summary attached to `SteadyResult` when the network
/// declares reacting junctions.  Reporting only — every quantity is derived
/// from the converged state; nothing here feeds back into the solve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JunctionSummary {
    /// Solved junction (chamber) pressure \[Pa\].
    #[serde(deserialize_with = "nan::scalar")]
    pub pc: f64,
    /// Solved product-node temperature \[K\] (efficiency already applied).
    #[serde(deserialize_with = "nan::scalar")]
    pub product_temperature: f64,
    /// Per-role inlet mass flows [kg/s] (Σ|ṁ| over that role's inlets).
    #[serde(deserialize_with = "nan::map")]
    pub mdot_by_role: IndexMap<String, f64>,
    /// Total product mass flow Σ inlets [kg/s].
    #[serde(deserialize_with = "nan::scalar")]
    pub mdot_total: f64,
    /// Oxidizer/fuel mass ratio — present when the model uses those roles.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub of: Option<f64>,
    /// Fuel–air mass ratio of the products — present for a `fuelAir` burner.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub fuel_air_ratio: Option<f64>,
    /// Product gas state from the thermochemistry model at the solved
    /// (pc, inlet flows): adiabatic T0, mw, R, gamma, cp, mu, cstar.  For a
    /// `fuelAir` burner: the thermally perfect products at the solved
    /// product temperature (T0 is that temperature, cp and γ are local, c*
    /// is the constant-γ value at that γ).
    pub gas: CombustionGasState,
    /// True when the solved pc fell outside the model's tabulated pressure
    /// range and was clamped to the nearest edge.
    pub clamped_pc: bool,
    /// True when the solved mixture ratio fell outside the tabulated range and
    /// was clamped to the nearest edge (a `fuelAir` burner: the flows ask for
    /// a richer than stoichiometric mixture; the products are held there).
    pub clamped_of: bool,
}

/// Product-gas state trajectory of a [`JunctionSummaryHistory`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JunctionGasHistory {
    #[serde(rename = "T0", deserialize_with = "nan::vec")]
    pub t0: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub mw: Vec<f64>,
    #[serde(rename = "R", deserialize_with = "nan::vec")]
    pub r: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub gamma: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub cp: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub mu: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub cstar: Vec<f64>,
}

/// Per-accepted-step reacting-junction summary trajectory — the TRANSIENT
/// analogue of [`JunctionSummary`], aligned 1:1 with `TransientResult.times`.
/// Same reporting-only contract: nothing here feeds back into the solve, and
/// in transient the closure itself is still quasi-steady in energy (it is
/// re-evaluated fresh from each step's converged state, not integrated) —
/// see docs/combustion.md, "Transient reacting junctions".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JunctionSummaryHistory {
    /// Solved junction (chamber) pressure \[Pa\].
    #[serde(deserialize_with = "nan::vec")]
    pub pc: Vec<f64>,
    /// Solved product-node temperature \[K\] (efficiency already applied).
    #[serde(deserialize_with = "nan::vec")]
    pub product_temperature: Vec<f64>,
    /// Per-role inlet mass flows [kg/s] (Σ|ṁ| over that role's inlets).
    #[serde(deserialize_with = "nan::map_vec")]
    pub mdot_by_role: IndexMap<String, Vec<f64>>,
    /// Total product mass flow Σ inlets [kg/s].
    #[serde(deserialize_with = "nan::vec")]
    pub mdot_total: Vec<f64>,
    /// Oxidizer/fuel mass ratio — present when the model uses those roles.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub of: Option<Vec<f64>>,
    /// Fuel–air mass ratio of the products — present for a `fuelAir` burner.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub fuel_air_ratio: Option<Vec<f64>>,
    /// Product gas state trajectory from the thermochemistry model at each
    /// step's (pc, inlet flows): adiabatic T0, mw, R, gamma, cp, mu, cstar.
    pub gas: JunctionGasHistory,
    /// True at steps where the solved pc fell outside the model's tabulated
    /// pressure range and was clamped to the nearest edge.
    pub clamped_pc: Vec<bool>,
    /// True at steps where the solved mixture ratio fell outside the tabulated
    /// range and was clamped to the nearest edge.
    pub clamped_of: Vec<bool>,
}

/// Fill state of one capillaryChannel (see `CapillaryChannel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CapillaryChannelStatus {
    Dry,
    Filling,
    Full,
    PinnedInlet,
    PinnedOutlet,
    Trapped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CapillaryEventKind {
    /// Liquid reached a dry node (`branch` delivered it).
    NodeWetted,
    /// A meniscus stopped: at a stop valve (node = valve exit) or at a
    /// hydrophobic / drained entrance (node = entrance).
    Pinned,
    /// A pinned meniscus started moving again without bursting.
    Released,
    /// A stop valve burst (node = valve exit, now wetted).
    Burst,
    /// A stop valve opened because liquid reached its exit from elsewhere.
    Triggered,
    /// Gas was enclosed in `branch` when `node` wetted; the channel blocks.
    AirTrapped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapillaryEvent {
    #[serde(deserialize_with = "nan::scalar")]
    pub time: f64,
    pub kind: CapillaryEventKind,
    pub branch: BranchId,
    pub node: NodeId,
}

/// Which end a capillary liquid column entered from (serialised as
/// `"from"` / `"to"`; absent liquid is `null`).
pub use super::branches::ChannelEnd as CapillaryFillEnd;

/// Fill state of one capillary branch at one instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapillaryBranchState {
    /// Liquid volume fraction of the channel, [0, 1].
    #[serde(deserialize_with = "nan::scalar")]
    pub fill: f64,
    pub status: CapillaryChannelStatus,
    /// End the liquid entered from; `None` (JSON `null`) while dry.
    pub fill_end: Option<CapillaryFillEnd>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeWetness {
    pub wet: bool,
}

/// Capillary state at one instant (steady result / transient t = 0).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapillarySnapshot {
    pub branches: IndexMap<BranchId, CapillaryBranchState>,
    /// Wetness of every node touched by a capillary channel.
    pub nodes: IndexMap<NodeId, NodeWetness>,
    pub events: Vec<CapillaryEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapillaryBranchHistory {
    #[serde(deserialize_with = "nan::vec")]
    pub fill: Vec<f64>,
    pub status: Vec<CapillaryChannelStatus>,
    pub fill_end: Vec<Option<CapillaryFillEnd>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeWetnessHistory {
    pub wet: Vec<bool>,
}

/// Capillary trajectories, one entry per recorded time (aligned with
/// `TransientResult.times`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapillaryHistory {
    pub branches: IndexMap<BranchId, CapillaryBranchHistory>,
    pub nodes: IndexMap<NodeId, NodeWetnessHistory>,
    pub events: Vec<CapillaryEvent>,
}

/// Steady state of one fluid node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteadyNodeResult {
    #[serde(flatten)]
    pub properties: NodeStateProperties,
    #[serde(deserialize_with = "nan::scalar")]
    pub pressure: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub temperature: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub density: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub quality: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map"
    )]
    pub mass_fractions: Option<IndexMap<String, f64>>,
    /// Mole fractions of a realMixture node, by component.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map"
    )]
    pub mole_fractions: Option<IndexMap<String, f64>>,
    /// Partial pressures \[Pa\] of a realMixture node, by component (the
    /// vapor pressure of a component inside its dome, 0 for an absent one).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map"
    )]
    pub partial_pressures: Option<IndexMap<String, f64>>,
    /// Condensate mass fraction of each component of a realMixture node: the
    /// liquid share of the component's mass (1 − quality inside its dome, 1
    /// for a liquid component, 0 for a vapor, supercritical or absent one).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map"
    )]
    pub condensate_fractions: Option<IndexMap<String, f64>>,
}

/// Flow regime of a `nozzle` at its back pressure (`components::nozzle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NozzleRegime {
    /// Back pressure above the first critical pressure: subsonic throughout.
    Subsonic,
    /// A normal shock stands inside the divergent section.  No performance
    /// is reported.
    ShockInNozzle,
    /// Supersonic exit, exit pressure below the back pressure.
    OverExpanded,
    /// Supersonic exit, exit pressure at or above the back pressure.
    UnderExpanded,
    /// The flow runs backwards, from the exit into the chamber (back
    /// pressure above the chamber pressure).  No performance is reported.
    Reverse,
}

impl NozzleRegime {
    pub const ALL: [NozzleRegime; 5] = [
        NozzleRegime::Subsonic,
        NozzleRegime::ShockInNozzle,
        NozzleRegime::OverExpanded,
        NozzleRegime::UnderExpanded,
        NozzleRegime::Reverse,
    ];

    /// The persisted name.
    pub fn as_str(self) -> &'static str {
        match self {
            NozzleRegime::Subsonic => "subsonic",
            NozzleRegime::ShockInNozzle => "shockInNozzle",
            NozzleRegime::OverExpanded => "overExpanded",
            NozzleRegime::UnderExpanded => "underExpanded",
            NozzleRegime::Reverse => "reverse",
        }
    }
}

/// Performance of a `nozzle` branch at one state.  Every number is absent
/// when a normal shock stands inside the nozzle (`regime: shockInNozzle`)
/// or the flow runs backwards.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NozzlePerformance {
    pub regime: NozzleRegime,
    /// Thrust \[N\].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub thrust: Option<f64>,
    /// Specific impulse F/(ṁ g₀) \[s\].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub specific_impulse: Option<f64>,
    /// Characteristic velocity c* = p₀ A_t/ṁ \[m/s\].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub characteristic_velocity: Option<f64>,
    /// Thrust coefficient C_F = F/(p₀ A_t).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub thrust_coefficient: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub exit_mach: Option<f64>,
    /// Exit-plane static pressure \[Pa\].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub exit_pressure: Option<f64>,
    /// Exit velocity \[m/s\].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub exit_velocity: Option<f64>,
}

/// Steady state of one branch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteadyBranchResult {
    #[serde(deserialize_with = "nan::scalar")]
    pub mdot: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub velocity: f64,
    #[serde(rename = "dP", deserialize_with = "nan::scalar")]
    pub d_p: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub reynolds: f64,
    /// Mach number |V|/a at the upstream endpoint state — present only when
    /// the branch fluid model supplies a speed of sound (√(γRT) for ideal
    /// gases; the CoolProp value for real fluids outside the dome).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub mach: Option<f64>,
    /// Volumetric flow Q = ṁ/ρ [m³/s] at the upstream endpoint state.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub volumetric_flow: Option<f64>,
    /// Mass flux G = ṁ/A [kg/(m²·s)] — components with a flow area only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub mass_flux: Option<f64>,
    /// Dynamic pressure ½ρV² \[Pa\] — components with a flow area only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub dynamic_pressure: Option<f64>,
    /// Thrust and exit state — `nozzle` branches only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nozzle: Option<NozzlePerformance>,
    /// Power, torque and map state — `turbine` and `compressor` branches only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turbomachine: Option<TurbomachinePerformance>,
}

/// Performance of a `turbine` or `compressor` branch at one state.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurbomachinePerformance {
    /// Shaft speed \[rpm\].
    pub speed: f64,
    /// N/√θ \[rpm\].
    pub corrected_speed: f64,
    /// ṁ√θ/δ \[kg/s\].
    pub corrected_flow: f64,
    /// Total-pressure ratio, inlet over exhaust (turbine) or delivery over
    /// inlet (compressor).
    pub pressure_ratio: f64,
    /// Isentropic efficiency (power over ṁ Δh_s).
    pub efficiency: f64,
    /// Power exchanged with the fluid \[W\]: extracted (turbine) or absorbed
    /// (compressor).
    pub power: f64,
    /// Shaft torque \[N·m\]: delivered (turbine) or drawn (compressor).
    pub torque: f64,
    /// Isentropic enthalpy change magnitude |Δh_s| \[J/kg\].
    pub isentropic_enthalpy_change: f64,
    /// Exhaust or delivery total temperature \[K\].
    pub outlet_temperature: f64,
    /// Constant-speed surge margin (PR_surge − PR)/PR — compressors only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surge_margin: Option<f64>,
    /// Left of the surge line.
    pub surge: bool,
    /// Choked: beyond the choke end of a compressor speed line, or a
    /// nozzle-flow turbine at or above the critical pressure ratio.
    pub choke: bool,
    /// Corrected speed or pressure ratio outside the map.
    pub outside_map: bool,
}

/// [`TurbomachinePerformance`] per recorded sample.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurbomachinePerformanceHistory {
    #[serde(deserialize_with = "nan::vec")]
    pub speed: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub corrected_speed: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub corrected_flow: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub pressure_ratio: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub efficiency: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub power: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub torque: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub outlet_temperature: Vec<f64>,
    pub surge: Vec<bool>,
    pub choke: Vec<bool>,
    pub outside_map: Vec<bool>,
}

impl TurbomachinePerformanceHistory {
    /// Append one sample.
    pub fn push(&mut self, p: &TurbomachinePerformance) {
        self.speed.push(p.speed);
        self.corrected_speed.push(p.corrected_speed);
        self.corrected_flow.push(p.corrected_flow);
        self.pressure_ratio.push(p.pressure_ratio);
        self.efficiency.push(p.efficiency);
        self.power.push(p.power);
        self.torque.push(p.torque);
        self.outlet_temperature.push(p.outlet_temperature);
        self.surge.push(p.surge);
        self.choke.push(p.choke);
        self.outside_map.push(p.outside_map);
    }

    /// The first `n` samples.
    pub fn truncated(&self, n: usize) -> Self {
        let cut = |v: &Vec<f64>| v[..n.min(v.len())].to_vec();
        let cutb = |v: &Vec<bool>| v[..n.min(v.len())].to_vec();
        Self {
            speed: cut(&self.speed),
            corrected_speed: cut(&self.corrected_speed),
            corrected_flow: cut(&self.corrected_flow),
            pressure_ratio: cut(&self.pressure_ratio),
            efficiency: cut(&self.efficiency),
            power: cut(&self.power),
            torque: cut(&self.torque),
            outlet_temperature: cut(&self.outlet_temperature),
            surge: cutb(&self.surge),
            choke: cutb(&self.choke),
            outside_map: cutb(&self.outside_map),
        }
    }
}

/// The state of one shaft.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaftResult {
    /// Shaft speed \[rpm\].
    pub speed: f64,
    /// Torque each member applies to the shaft \[N·m\] (gear ratio
    /// included; positive drives the shaft).
    pub member_torques: IndexMap<BranchId, f64>,
    /// Motor torque \[N·m\].
    pub motor_torque: f64,
    /// Bearing friction plus viscous loss torque \[N·m\].
    pub loss_torque: f64,
    /// Σ member torques + motor − losses \[N·m\]; zero in a steady balance.
    pub net_torque: f64,
    /// Steady speed iterations (each a full network solve).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u32>,
}

/// Shaft trajectories.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaftHistory {
    #[serde(deserialize_with = "nan::vec")]
    pub speed: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub motor_torque: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub loss_torque: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub net_torque: Vec<f64>,
    /// Torque each member applies to the shaft \[N·m\] (gear ratio
    /// included), keyed by branch id.
    #[serde(
        default,
        skip_serializing_if = "IndexMap::is_empty",
        deserialize_with = "nan::map_vec"
    )]
    pub member_torques: IndexMap<String, Vec<f64>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolidSteadyResult {
    #[serde(deserialize_with = "nan::scalar")]
    pub temperature: f64,
    /// Melt fraction of a phase-change node, 0 solid to 1 liquid.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub melt_fraction: Option<f64>,
}

/// Steady heat transfer of one conductor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConductorSteadyResult {
    #[serde(deserialize_with = "nan::scalar")]
    pub heat_rate: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub heat_transfer_coeff: Option<f64>,
    /// Wall heat flux q″ = Q/A [W/m²] — present when the transfer area is
    /// positive (all three conductor kinds carry one).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_scalar"
    )]
    pub heat_flux: Option<f64>,
    /// Transport limits of a heat-pipe conductor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_pipe: Option<HeatPipeSteadyResult>,
    /// Electrical side of a thermoelectric conductor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermoelectric: Option<ThermoelectricSteadyResult>,
}

/// Heat-pipe state at the converged point.  Limits are for all pipes of
/// the conductor together \[W\].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatPipeSteadyResult {
    /// The smallest limit: `capillary`, `sonic`, `entrainment`, `boiling`
    /// or `viscous`.
    pub governing_limit: String,
    #[serde(deserialize_with = "nan::scalar")]
    pub limit_heat_rate: f64,
    /// 1 − |Q| / Q_max: the unused fraction of the governing limit, 0 when
    /// the limit caps the heat rate.
    #[serde(deserialize_with = "nan::scalar")]
    pub limit_margin: f64,
    pub at_limit: bool,
    #[serde(deserialize_with = "nan::scalar")]
    pub capillary_limit: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub sonic_limit: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub entrainment_limit: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub boiling_limit: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub viscous_limit: f64,
    /// Conductance of the resistance network \[W/K\].
    #[serde(deserialize_with = "nan::scalar")]
    pub conductance: f64,
    /// Vapor temperature the properties are evaluated at \[K\].
    #[serde(deserialize_with = "nan::scalar")]
    pub vapor_temperature: f64,
}

/// Thermoelectric state at the converged point (all modules together).
/// The conductor's `heatRate` is the heat absorbed at the cold side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermoelectricSteadyResult {
    /// Drive current \[A\].
    #[serde(deserialize_with = "nan::scalar")]
    pub current: f64,
    /// Heat rejected at the hot side \[W\].
    #[serde(deserialize_with = "nan::scalar")]
    pub heat_rejected: f64,
    /// Electrical power \[W\].
    #[serde(deserialize_with = "nan::scalar")]
    pub power: f64,
    /// Voltage across one module \[V\].
    #[serde(deserialize_with = "nan::scalar")]
    pub voltage: f64,
    /// Coefficient of performance Q_c / P; NaN at zero power.
    #[serde(deserialize_with = "nan::scalar")]
    pub cop: f64,
}

/// `SteadyResult.energyClosure`: how well the returned steady state closes
/// the nodal energy balances the solver solves (`solver::energy_closure`).
/// Each internal node's imbalance R = Σ ṁ h in − Σ ṁ h out + heat input +
/// convection + branch heat \[W\], with the solver's own upwinding, kinetic
/// energy and conductor h map.  Relative values are against `scaleW`, the
/// network's energy throughput (Σ ṁ |Δh| over node inflows plus every heat
/// rate's magnitude, floor 1 W) — never against an enthalpy, whose offset is
/// arbitrary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnergyClosureResult {
    /// Σ R over the checked internal nodes \[W\].
    #[serde(deserialize_with = "nan::scalar")]
    pub global_w: f64,
    /// |globalW| / scaleW.
    #[serde(deserialize_with = "nan::scalar")]
    pub global_relative: f64,
    /// Node with the largest |R| (absent when no node was checked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_node: Option<NodeId>,
    /// R of `worstNode` \[W\].
    #[serde(deserialize_with = "nan::scalar")]
    pub worst_node_w: f64,
    /// |worstNodeW| / scaleW.
    #[serde(deserialize_with = "nan::scalar")]
    pub worst_node_relative: f64,
    /// Throughput scale \[W\].
    #[serde(deserialize_with = "nan::scalar")]
    pub scale_w: f64,
    /// The relative bound both closures are judged against (a converged
    /// result above it carries a warning).
    pub bound: f64,
    /// Internal nodes not checked: reacting-junction nodes (their energy row
    /// is the thermochemical closure) and nodes with neither outflow nor a
    /// convection conductor (their balance does not determine their state).
    pub nodes_excluded: u32,
}

/// `SteadyResult.ptcDeltaTau`: one scalar or one value per continuation level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PtcDeltaTau {
    Scalar(f64),
    Levels(Vec<f64>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteadyResult {
    pub converged: bool,
    /// Zero-based index of the last inner Newton iteration that stopped on
    /// tolerance: 0 when the final outer iteration started converged.
    pub iterations: u32,
    /// Newton iterations (Jacobian evaluations) of the whole solve: every
    /// outer iteration and, with shafts, every network solve of the speed
    /// search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newton_iterations: Option<u32>,
    #[serde(deserialize_with = "nan::scalar")]
    pub residual: f64,
    /// Per-junction coupling summary, keyed by `JunctionConfig.id` — present
    /// only when the network declares reacting junctions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub junctions: Option<IndexMap<String, JunctionSummary>>,
    pub nodes: IndexMap<NodeId, SteadyNodeResult>,
    pub branches: IndexMap<BranchId, SteadyBranchResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_nodes: Option<IndexMap<NodeId, SolidSteadyResult>>,
    /// Capillary-channel state (present only when the network has
    /// capillaryChannel branches).  Steady solves hold the initial state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capillary: Option<CapillarySnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductors: Option<IndexMap<ConductorId, ConductorSteadyResult>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aborted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ptc_delta_tau: Option<PtcDeltaTau>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ptc_shrinks: Option<u32>,
    /// User-logic termination flag (`logic_runtime`): present and true only
    /// when a logic rule with `stop: true` fired during the solve.  The result
    /// is then the partial state at the stop point (steady: the best/last
    /// iterate, also marked aborted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_terminated: Option<bool>,
    /// Human-readable reason from the stopping logic rule (`reason` field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination_reason: Option<String>,
    /// Final register values — present whenever the network configures
    /// registers and/or logic rules.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map"
    )]
    pub final_registers: Option<IndexMap<String, f64>>,
    /// Solver advisories that do not invalidate the result — currently only
    /// the transonic second-law audit (`settings.transonicAdmissibility`):
    /// present when the converged root violates the entropy condition on some
    /// branch and re-seeded re-solves could not reach an admissible root.  The
    /// result is then the original converged (but likely nonphysical near the
    /// named branches) solution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
    /// Energy closure of the returned state — present on every steady solve
    /// (absent only when a property evaluation failed while measuring it, and
    /// in results written by other tools).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_closure: Option<EnergyClosureResult>,
    /// Heat-exchanger duties and effectiveness, keyed by the exchanger
    /// branch — present only when the network has heat exchangers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_exchangers: Option<IndexMap<BranchId, HeatExchangerResult>>,
    /// Shaft speeds and torques, keyed by shaft id — present only when the
    /// network has shafts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shafts: Option<IndexMap<String, ShaftResult>>,
    /// Moving-boundary interface states — present only when the network
    /// has interfaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interfaces: Option<IndexMap<InterfaceId, InterfaceSteadyResult>>,
}

/// The state of one moving-boundary interface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceSteadyResult {
    /// Displacement x \[m\] (positive into the `to` node).
    pub position: f64,
    /// Velocity dx/dt \[m/s\]; 0 in a steady solve and on a stop.
    pub velocity: f64,
    /// Volume of the `from` node \[m³\]; absent for a boundary node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_from: Option<f64>,
    /// Volume of the `to` node \[m³\]; absent for a boundary node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_to: Option<f64>,
    /// Pressure force (P_from − P_to)·A on the boundary \[N\].
    pub force: f64,
    /// Force the hard stop exerts on the boundary in +x \[N\]; 0 when free.
    pub stop_force: f64,
    /// The boundary rests on a hard stop.
    pub bottomed_out: bool,
}

/// The state of one two-zone tank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TankSteadyResult {
    /// Liquid volume over tank volume \[-\].
    pub fill_fraction: f64,
    /// Liquid level above the tank bottom \[m\].
    pub level: f64,
    /// Area of the liquid surface \[m²\].
    pub interface_area: f64,
    /// Temperature of the liquid surface \[K\].
    pub surface_temperature: f64,
    /// Interfacial evaporation (positive) or condensation (negative) \[kg/s\].
    pub evaporation_rate: f64,
    /// Vapor formed in the liquid that moves to the ullage \[kg/s\].
    pub separation_rate: f64,
    /// Condensate formed in the ullage that moves to the liquid \[kg/s\].
    pub rain_out_rate: f64,
    /// Ullage gas drawn into the liquid outlets while the liquid rests on
    /// the lower fill limit \[kg/s\].
    pub gas_ingestion_rate: f64,
    /// Heat from the liquid to the surface \[W\].
    pub q_liquid_side: f64,
    /// Heat from the ullage to the surface \[W\].
    pub q_vapor_side: f64,
    /// Acceleration along the tank axis \[m/s²\].
    pub acceleration: f64,
    /// Liquid head at the tank bottom, ρ_L·a·z \[Pa\]: the pressure of the
    /// liquid zone's branch ends over the surface pressure.
    pub liquid_head: f64,
    /// Condensate from the wall films into the liquid \[kg/s\].
    pub wall_condensation_rate: f64,
    /// Heat from the wall films into the wall bands \[W\].
    pub wall_film_heat: f64,
    /// Partial pressure of the vapor at the liquid surface \[Pa\], with a
    /// non-condensable gas in the ullage; the surface is at its saturation
    /// temperature.  Absent for a tank of one fluid, whose surface is at the
    /// ullage pressure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_vapor_pressure: Option<f64>,
    /// The liquid surface rests on the lower fill limit.
    pub liquid_depleted: bool,
    /// The liquid surface rests on the upper fill limit.
    pub liquid_full: bool,
}

/// [`TankSteadyResult`] per accepted step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TankTransientResult {
    #[serde(deserialize_with = "nan::vec")]
    pub fill_fraction: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub level: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub interface_area: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub surface_temperature: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub evaporation_rate: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub separation_rate: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub rain_out_rate: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub gas_ingestion_rate: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub q_liquid_side: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub q_vapor_side: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub acceleration: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub liquid_head: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub wall_condensation_rate: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub wall_film_heat: Vec<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub surface_vapor_pressure: Option<Vec<f64>>,
    pub liquid_depleted: Vec<bool>,
    pub liquid_full: Vec<bool>,
}

impl TankTransientResult {
    /// Append one sample.
    pub fn push(&mut self, r: &TankSteadyResult) {
        self.fill_fraction.push(r.fill_fraction);
        self.level.push(r.level);
        self.interface_area.push(r.interface_area);
        self.surface_temperature.push(r.surface_temperature);
        self.evaporation_rate.push(r.evaporation_rate);
        self.separation_rate.push(r.separation_rate);
        self.rain_out_rate.push(r.rain_out_rate);
        self.gas_ingestion_rate.push(r.gas_ingestion_rate);
        self.q_liquid_side.push(r.q_liquid_side);
        self.q_vapor_side.push(r.q_vapor_side);
        self.acceleration.push(r.acceleration);
        self.liquid_head.push(r.liquid_head);
        self.wall_condensation_rate.push(r.wall_condensation_rate);
        self.wall_film_heat.push(r.wall_film_heat);
        if let Some(p) = r.surface_vapor_pressure {
            self.surface_vapor_pressure
                .get_or_insert_with(Vec::new)
                .push(p);
        }
        self.liquid_depleted.push(r.liquid_depleted);
        self.liquid_full.push(r.liquid_full);
    }

    /// The first `n` samples.
    pub fn truncated(&self, n: usize) -> Self {
        let cut = |v: &Vec<f64>| v[..n.min(v.len())].to_vec();
        let cut_b = |v: &Vec<bool>| v[..n.min(v.len())].to_vec();
        Self {
            fill_fraction: cut(&self.fill_fraction),
            level: cut(&self.level),
            interface_area: cut(&self.interface_area),
            surface_temperature: cut(&self.surface_temperature),
            evaporation_rate: cut(&self.evaporation_rate),
            separation_rate: cut(&self.separation_rate),
            rain_out_rate: cut(&self.rain_out_rate),
            gas_ingestion_rate: cut(&self.gas_ingestion_rate),
            q_liquid_side: cut(&self.q_liquid_side),
            q_vapor_side: cut(&self.q_vapor_side),
            acceleration: cut(&self.acceleration),
            liquid_head: cut(&self.liquid_head),
            wall_condensation_rate: cut(&self.wall_condensation_rate),
            wall_film_heat: cut(&self.wall_film_heat),
            surface_vapor_pressure: self.surface_vapor_pressure.as_ref().map(cut),
            liquid_depleted: cut_b(&self.liquid_depleted),
            liquid_full: cut_b(&self.liquid_full),
        }
    }
}

/// [`InterfaceSteadyResult`] per accepted step; a volume of a boundary node
/// is NaN (`null` in JSON).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceTransientResult {
    #[serde(deserialize_with = "nan::vec")]
    pub position: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub velocity: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub volume_from: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub volume_to: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub force: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub stop_force: Vec<f64>,
    pub bottomed_out: Vec<bool>,
}

impl InterfaceTransientResult {
    /// Append one sample.
    pub fn push(&mut self, r: &InterfaceSteadyResult) {
        self.position.push(r.position);
        self.velocity.push(r.velocity);
        self.volume_from.push(r.volume_from.unwrap_or(f64::NAN));
        self.volume_to.push(r.volume_to.unwrap_or(f64::NAN));
        self.force.push(r.force);
        self.stop_force.push(r.stop_force);
        self.bottomed_out.push(r.bottomed_out);
    }

    /// The first `n` samples.
    pub fn truncated(&self, n: usize) -> Self {
        let cut = |v: &Vec<f64>| v[..n.min(v.len())].to_vec();
        Self {
            position: cut(&self.position),
            velocity: cut(&self.velocity),
            volume_from: cut(&self.volume_from),
            volume_to: cut(&self.volume_to),
            force: cut(&self.force),
            stop_force: cut(&self.stop_force),
            bottomed_out: self.bottomed_out[..n.min(self.bottomed_out.len())].to_vec(),
        }
    }
}

/// The thermal state of one heat exchanger (`heatExchanger` branch).  "This"
/// stream is the exchanger branch, "other" its `otherBranch`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatExchangerResult {
    /// Heat rate from the hot to the cold stream \[W\].
    pub duty: f64,
    /// Heat rate into this stream \[W\] (negative when it is the hot one).
    pub this_heat_rate: f64,
    /// `Q/Q_max`.
    pub effectiveness: f64,
    /// `UA/C_min` at the inlet specific heats.
    pub ntu: f64,
    /// `C_min/C_max` at the inlet specific heats.
    pub capacity_ratio: f64,
    pub this_inlet_temperature: f64,
    pub this_outlet_temperature: f64,
    pub other_inlet_temperature: f64,
    pub other_outlet_temperature: f64,
    /// Smallest hot-minus-cold temperature difference along the exchanger
    /// \[K\]: the terminal approach (lumped mode) or the zone pinch
    /// (segmented mode).  Absent without flow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approach_temperature: Option<f64>,
    /// The cold outlet is hotter than the hot outlet.
    pub temperature_cross: bool,
}

/// Area-dominant un-blended regime label of the two-side flux map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TtWfRegime {
    Db,
    Nb,
    Tb,
    Fb,
    Sp,
}

/// Accepted-step TT-WF state history of ONE ttWf conductor, aligned 1:1 with
/// `TransientResult.times` (recorded at t = 0 and after every accepted step —
/// never at rejected adaptive trials, so the series advances exactly once per
/// accepted step by construction).  A fixed step that did not converge
/// commits nothing and repeats the previous entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfConductorHistory {
    /// Wetted fraction f_w ∈ \[0,1\] (subcell front coordinate
    /// z = z_left + f_w·Δz).
    #[serde(deserialize_with = "nan::vec")]
    pub f_wet: Vec<f64>,
    /// Rewet-hysteresis latch (set: wall rewetted / rewetting allowed).
    pub rewet_latched: Vec<bool>,
    /// Area-dominant un-blended regime label of the two-side flux map at the
    /// committed fWet (≥ 0.5 ⇒ wet side: 'DB'|'NB'|'TB'|'FB'; else dry side:
    /// 'FB'|'SP').
    pub regime: Vec<TtWfRegime>,
}

/// Accepted-step fluid-front history of ONE internal fluid node, aligned 1:1
/// with `TransientResult.times` (recorded at t = 0 and after every accepted
/// step — never at rejected adaptive trials; a fixed step that did not
/// converge commits nothing and repeats the previous entry; see
/// docs/fluid-front-transport.md).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FluidFrontNodeHistory {
    /// Cryogenic front fraction a ∈ \[0,1\]: the advected cryogenic-inlet-fluid
    /// inventory fraction of the node (NOT equilibrium quality, NOT vapor
    /// temperature, NOT wall wetted fraction).
    #[serde(deserialize_with = "nan::vec")]
    pub fraction: Vec<f64>,
}

/// Per-accepted-step branch flow trajectories beyond mass flow.  Recorded for
/// every branch (ΔP / velocity / Reynolds unconditionally, the rest subject to
/// the same availability rules as the steady fields), so a transient run can
/// plot the same flow quantities a steady run reports.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchFlowHistories {
    /// Bulk velocity V = ṁ/(ρA) at the upstream endpoint state [m/s].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub velocity: Option<Vec<f64>>,
    /// Branch pressure drop \[Pa\]: the component's own closure evaluated at
    /// each accepted step (elevation head included, plus the momentum-flux
    /// term when `settings.momentumFlux` is on).  With fluid inertia this
    /// deliberately differs from P_from − P_to, because the momentum balance
    /// also carries ∂ṁ/∂t.
    #[serde(
        default,
        rename = "dP",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub d_p: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub reynolds: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub mach: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub volumetric_flow: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub mass_flux: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub dynamic_pressure: Option<Vec<f64>>,
    /// Specific enthalpy of the stream that leaves its node through a
    /// drawing end \[J/kg\]: h_f or h_g at the node pressure, or the node's h
    /// when the requested phase is absent; NaN when the flow leaves through
    /// an end without a draw.  Out of a tank's liquid zone, the stream with
    /// the ullage gas its outlet ingests.  Branches with a `draw` and
    /// branches at a tank's liquid zone only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub drawn_enthalpy: Option<Vec<f64>>,
    /// Vapor quality of that stream: 0 saturated liquid, 1 saturated vapor,
    /// the node's quality when the end carries the node state (NaN outside
    /// the dome).  Branches with a `draw` only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub drawn_quality: Option<Vec<f64>>,
    /// Nozzle performance per sample — `nozzle` branches only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nozzle: Option<NozzlePerformanceHistory>,
    /// Turbomachine performance per sample — `turbine` and `compressor`
    /// branches only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turbomachine: Option<TurbomachinePerformanceHistory>,
}

/// [`NozzlePerformance`] per recorded sample; a number absent at a sample
/// is NaN (`null` in JSON).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NozzlePerformanceHistory {
    pub regime: Vec<NozzleRegime>,
    #[serde(deserialize_with = "nan::vec")]
    pub thrust: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub specific_impulse: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub characteristic_velocity: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub thrust_coefficient: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub exit_mach: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub exit_pressure: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub exit_velocity: Vec<f64>,
}

impl NozzlePerformanceHistory {
    /// Append one sample.
    pub fn push(&mut self, p: &NozzlePerformance) {
        let nan = |v: Option<f64>| v.unwrap_or(f64::NAN);
        self.regime.push(p.regime);
        self.thrust.push(nan(p.thrust));
        self.specific_impulse.push(nan(p.specific_impulse));
        self.characteristic_velocity
            .push(nan(p.characteristic_velocity));
        self.thrust_coefficient.push(nan(p.thrust_coefficient));
        self.exit_mach.push(nan(p.exit_mach));
        self.exit_pressure.push(nan(p.exit_pressure));
        self.exit_velocity.push(nan(p.exit_velocity));
    }

    /// The first `n` samples.
    pub fn truncated(&self, n: usize) -> Self {
        let cut = |v: &Vec<f64>| v[..n.min(v.len())].to_vec();
        Self {
            regime: self.regime[..n.min(self.regime.len())].to_vec(),
            thrust: cut(&self.thrust),
            specific_impulse: cut(&self.specific_impulse),
            characteristic_velocity: cut(&self.characteristic_velocity),
            thrust_coefficient: cut(&self.thrust_coefficient),
            exit_mach: cut(&self.exit_mach),
            exit_pressure: cut(&self.exit_pressure),
            exit_velocity: cut(&self.exit_velocity),
        }
    }
}

/// Trajectories of one fluid node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransientNodeResult {
    #[serde(flatten)]
    pub properties: NodeStatePropertyHistories,
    #[serde(deserialize_with = "nan::vec")]
    pub pressure: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub temperature: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub density: Vec<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub gas_volume: Option<Vec<f64>>,
    /// Fluid volume \[m³\] of a variable-volume node (wall compliance or an
    /// interface).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub volume: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub quality: Option<Vec<f64>>,
    /// Phase per sample (`null` where the node's fluid has none — an analytic
    /// node in a mixed-EOS network).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<Vec<Option<String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map_vec"
    )]
    pub mass_fractions: Option<IndexMap<String, Vec<f64>>>,
    /// Mole fractions of a realMixture node per sample, by component.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map_vec"
    )]
    pub mole_fractions: Option<IndexMap<String, Vec<f64>>>,
    /// Partial pressures \[Pa\] of a realMixture node per sample.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map_vec"
    )]
    pub partial_pressures: Option<IndexMap<String, Vec<f64>>>,
    /// Condensate mass fraction of each component of a realMixture node per
    /// sample.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map_vec"
    )]
    pub condensate_fractions: Option<IndexMap<String, Vec<f64>>>,
}

/// Trajectories of one branch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransientBranchResult {
    #[serde(flatten)]
    pub flow: BranchFlowHistories,
    #[serde(deserialize_with = "nan::vec")]
    pub mdot: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolidTransientResult {
    #[serde(deserialize_with = "nan::vec")]
    pub temperature: Vec<f64>,
    /// Melt fraction of a phase-change node per accepted step.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub melt_fraction: Option<Vec<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConductorTransientResult {
    #[serde(deserialize_with = "nan::vec")]
    pub heat_rate: Vec<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub heat_transfer_coeff: Option<Vec<f64>>,
    /// Wall heat flux q″ = Q/A [W/m²] per accepted step.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub heat_flux: Option<Vec<f64>>,
    /// Heat-pipe limit histories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_pipe: Option<HeatPipeTransientResult>,
    /// Thermoelectric electrical histories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermoelectric: Option<ThermoelectricTransientResult>,
}

/// Per accepted step: the fields of [`HeatPipeSteadyResult`] that change
/// with the operating point.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatPipeTransientResult {
    pub governing_limit: Vec<String>,
    #[serde(deserialize_with = "nan::vec")]
    pub limit_heat_rate: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub limit_margin: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub vapor_temperature: Vec<f64>,
}

/// Per accepted step: the fields of [`ThermoelectricSteadyResult`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermoelectricTransientResult {
    #[serde(deserialize_with = "nan::vec")]
    pub current: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub heat_rejected: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub power: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub voltage: Vec<f64>,
    #[serde(deserialize_with = "nan::vec")]
    pub cop: Vec<f64>,
}

/// Adaptive-stepping statistics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransientStats {
    pub steps: u32,
    pub rejected_steps: u32,
    #[serde(deserialize_with = "nan::scalar")]
    pub min_dt: f64,
    #[serde(deserialize_with = "nan::scalar")]
    pub max_dt: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dt_at_min_count: Option<u32>,
    /// True when one or more adaptive steps were accepted at dtMin despite the
    /// step-doubling error estimate exceeding the requested tolerance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy_limited: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransientResult {
    pub converged: bool,
    #[serde(deserialize_with = "nan::vec")]
    pub times: Vec<f64>,
    pub nodes: IndexMap<NodeId, TransientNodeResult>,
    pub branches: IndexMap<BranchId, TransientBranchResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_nodes: Option<IndexMap<NodeId, SolidTransientResult>>,
    /// Per-junction reporting-summary trajectories, keyed by
    /// `JunctionConfig.id` — present only when the network declares reacting
    /// junctions.  Transient analogue of `SteadyResult.junctions`; see
    /// [`JunctionSummaryHistory`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub junctions: Option<IndexMap<String, JunctionSummaryHistory>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductors: Option<IndexMap<ConductorId, ConductorTransientResult>>,
    /// Per-step inner-Newton residual norms (raw mixed-unit and row-floor
    /// scaled).  Present for fixed-stepping solves.  The scaled series is the
    /// per-step convergence measure for stiff real-fluid steps: it is
    /// ~1e-6…1e-4 on steps that met tolerance and ≥ 0.01 on stalled ones
    /// (see the convergence-flag comment in `solver`).  `converged` is the AND
    /// of the per-step flags; these series localise WHICH step failed and by
    /// how much, which the aggregate flag cannot.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub step_residuals: Option<Vec<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_vec"
    )]
    pub step_residuals_scaled: Option<Vec<f64>>,
    /// Per-step inner Newton iterations (Jacobian evaluations) summed over the
    /// step's outer iterations — the cost of each step, which the residual
    /// series do not show (a step can certify after running every inner loop
    /// to maxIterations).  Present for fixed-stepping solves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_newton_iterations: Option<Vec<u32>>,
    /// Per-step outer (Picard) coupling iterations, summed over every attempt
    /// of the step's retry cascade (like stepNewtonIterations).  Present for
    /// fixed-stepping solves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_outer_iterations: Option<Vec<u32>>,
    /// Per-step convergence flags: `stepConverged[n]` is true when the step
    /// ending at `times[n + 1]` met the convergence bar.  `converged` is
    /// their AND.  A non-converged step is still appended to the trajectory
    /// with its best iterate.  Present for fixed-stepping solves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_converged: Option<Vec<bool>>,
    /// Number of solved steps (fixed stepping) or candidate solves (adaptive
    /// stepping) in which an attempt with the full configured budget ran to
    /// `settings.maxOuterIterations` without converging.  Such a step returns
    /// its lowest-residual outer iterate.  Present for transient solves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outer_cap_steps: Option<u32>,
    /// TT-WF accepted-step state histories, keyed by conductor id (present
    /// only when the network configures ttWf conductors; optional and
    /// backward-compatible).  See [`TtWfConductorHistory`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tt_wf: Option<IndexMap<ConductorId, TtWfConductorHistory>>,
    /// Fluid-front accepted-step state histories, keyed by INTERNAL fluid node
    /// id (present only when at least one ttWf conductor opts in via
    /// `correlation.fluidFront`; optional and backward-compatible).  See
    /// [`FluidFrontNodeHistory`] and docs/fluid-front-transport.md.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid_front: Option<IndexMap<NodeId, FluidFrontNodeHistory>>,
    /// Capillary fill / wetting trajectories and the event log — present only
    /// when the network has capillaryChannel branches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capillary: Option<CapillaryHistory>,
    /// Shaft trajectories, keyed by shaft id — present only when the network
    /// has shafts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shafts: Option<IndexMap<String, ShaftHistory>>,
    /// Moving-boundary interface trajectories — present only when the
    /// network has interfaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interfaces: Option<IndexMap<InterfaceId, InterfaceTransientResult>>,
    /// Two-zone tank trajectories — present only when the network has
    /// tanks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tanks: Option<IndexMap<TankId, TankTransientResult>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aborted: Option<bool>,
    /// User-logic termination flag (`logic_runtime`): present and true only
    /// when a logic rule with `stop: true` fired; the result is the partial
    /// trajectory recorded up to the stop point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_terminated: Option<bool>,
    /// Human-readable reason from the stopping logic rule (`reason` field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination_reason: Option<String>,
    /// Final register values — present whenever the network configures
    /// registers and/or logic rules.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map"
    )]
    pub final_registers: Option<IndexMap<String, f64>>,
    /// Final (clamped) PID controller outputs, keyed by controller id —
    /// present whenever the network configures controllers.  The value is the
    /// output computed after the LAST accepted step, i.e. the actuation that
    /// would apply to the next step.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "nan::opt_map"
    )]
    pub final_controller_outputs: Option<IndexMap<String, f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<TransientStats>,
}
