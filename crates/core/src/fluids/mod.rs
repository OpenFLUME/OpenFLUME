//! The [`FluidModel`] abstraction and the built-in analytic (non-EOS) fluids.
//!
//! The API is state-based (see `docs/dev/fluid-model-api.md` for the design
//! record).
//!
//! * [`FluidModel`]        what every fluid — analytic or EOS-backed —
//!   implements: `(P, T)` and `(P, h)` states with optional analytic partials
//!   and dual numbers, inversions, saturation, validity limits and clamps,
//!   reporting properties, metadata and [`FluidCapabilities`].  The solver
//!   dispatches on capabilities; there is no downcast to an "EOS-only" API.
//! * [`FluidModelExt`]     scalar views (`density(P, T)`, `hSatLiquid(P)`, …)
//!   of the state API, blanket-implemented for every model.
//! * [`IncompressibleLiquid`], [`IdealGas`], [`ExpandableLiquid`]
//!   ([`analytic`]), the species-mixture models ([`mixture`]), the
//!   real-fluid Dalton mixture ([`real_mixture`]) and the thermally perfect
//!   gas ([`thermally_perfect`]).
//! * [`create_fluid_model`] factory dispatching on the schema's `fluid.model`
//!   and, for real fluids, on the [`PropertyBackend`] (`params.backend`).
//! * [`catalogue`]         the CoolProp HEOS fluid catalogue.
//! * [`clamp`]             the P–h/P–T validity-box clamps shared by every
//!   EOS-backed model.
//!
//! # How `RealFluid` (the `openflume-heos` adapter) plugs in
//!
//! [`RealFluid`] ([`real_fluid`]) implements the trait on top of
//! `openflume-heos`:
//!
//! * `(P, T)` properties come from one [`FluidModel::state_pt`] bundle
//!   ([`PTState`]); a state on or inside the dome is
//!   `Err(FluidError::Property)`.
//! * `(P, h)` states, their partials and [`FluidModel::state_ph_dual`] (built
//!   from `state_ph` + `derivatives_ph`) go through a cache in the adapter.
//! * Saturation, transport and reporting properties have their own methods
//!   ([`FluidModel::saturation`], [`FluidModel::transport_pt`],
//!   [`FluidModel::reporting_ph`], …); analytic models return `Unsupported`
//!   where they have no answer.
//! * The validity-box clamps are implemented once for every EOS by
//!   [`clamp::PhClamper`] over an [`clamp::EosProbe`]; the free function
//!   [`clamp_to_valid_ph`] passes analytic models through.
//! * Callers check the [`FluidCapabilities`] flag a site needs (see
//!   [`REAL_FLUID_CAPABILITIES`]), never the concrete type.
//!
//! The crash-proof `safe_state_ph` cascade (fresh state, direct flash,
//! saturation dome, last resort) lives in `solver::safe_props`; its first two
//! rungs reach the EOS through [`FluidModel::fresh_state_ph`] and
//! [`FluidModel::direct_state_ph`].

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::dual::Dual;
use crate::schema::{FluidModelKind, FluidParamValue, FluidPreset, FluidSpec};

pub mod analytic;
pub mod catalogue;
mod catalogue_data;
pub mod clamp;
pub mod config;
pub mod incompressible;
pub mod mixture;
#[rustfmt::skip]
pub mod nasa_species;
pub mod real_fluid;
pub mod real_mixture;
pub mod thermally_perfect;

pub use analytic::{ExpandableLiquid, IdealGas, IncompressibleLiquid};
pub use catalogue::{
    CURATED_REAL_FLUIDS, CatalogueEntry, FLUID_CATALOGUE, FLUID_CATALOGUE_COUNT,
    SUPPORTED_REAL_FLUIDS, Transport, canonicalize_fluid_name, fluid_has_conductivity_model,
    fluid_has_viscosity_model, get_fluid_catalogue_entry, is_catalogue_fluid,
    is_curated_real_fluid,
};
pub use clamp::{EosProbe, FluidLimits, PhClamper, compute_fluid_limits};
pub use config::{
    COMPONENTS_PARAM, EXTERNAL_TRANSPORT, ExpandableLiquidConfig, FUEL_AIR_RATIO_PARAM, FUEL_PARAM,
    FluidConfig, FluidParams, IdealGasConfig, IncompConcentration, IncompParams,
    IncompressibleConfig, MIXING_RULE_PARAM, RealFluidParams, RealMixtureParams, TpgParams,
    build_real_mixture,
};
pub use incompressible::{INCOMP_FLUID_CAPABILITIES, IncompCoolant};
pub use mixture::{IdealGasMixture, MassFractions, MixtureFluidModel};
pub use real_fluid::{
    EosError, EosFluid, EosSource, EosState, FluidCacheSizes, GenCacheMap, LruMap,
    PROPERTY_CACHE_CAPACITY, RealFluid, TabularRealFluid,
};
pub use real_mixture::{
    ComponentState, DaltonMixture, MIXTURE_FLUID_CAPABILITIES, MixingRule, MixtureAtComposition,
    MixtureEdge, MixtureEdges, MixtureError, MixtureFlashInput, MixturePhPartials, MixturePhScalar,
    MixtureState, MixtureTransport,
};
pub use thermally_perfect::{TPG_FLUID_CAPABILITIES, ThermallyPerfectGas, TpgFuel};

/// Failure of a fluid-property evaluation.  The callers implement their
/// fallback chains on `Err`.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum FluidError {
    /// The model does not define this quantity (an analytic model asked for a
    /// saturation curve, a model without a sound-speed asked for `a(P,T)`…).
    /// Not a numerical failure: it is the same for every state.
    #[error("{0}")]
    Unsupported(String),
    /// The EOS could not evaluate the state (out of range, failed inversion,
    /// two-phase guard on the PT path…).
    #[error("{0}")]
    Property(String),
    /// `fluidName` is not a catalogue fluid.
    #[error(
        "Unsupported real fluid \"{name}\". Expected one of the {count} CoolProp HEOS fluids (curated set: {curated}); registered aliases such as \"N2\" or \"R718\" are accepted."
    )]
    UnknownFluid {
        name: String,
        count: usize,
        curated: String,
    },
    /// A `realFluid` model was requested but no EOS backend is linked into
    /// this build.  No longer produced (the `openflume-heos` adapter is
    /// always linked); kept so exhaustive matches downstream stay valid.
    #[error("real-fluid backend not available: cannot construct \"{0}\"")]
    BackendUnavailable(String),
    /// `params.backend` names no real-fluid property backend.
    #[error("Unknown real-fluid property backend {got}; expected one of {expected}")]
    UnknownBackend { got: String, expected: String },
    /// An `incompCoolant` spec names no `INCOMP` library fluid, or its
    /// concentration is missing, unexpected or out of range.
    #[error("{0}")]
    Incomp(#[from] openflume_heos::IncompError),
    /// A `realMixture` could not be built or evaluated.
    #[error("{0}")]
    Mixture(#[from] real_mixture::MixtureError),
}

impl FluidError {
    pub fn unsupported(msg: impl Into<String>) -> Self {
        FluidError::Unsupported(msg.into())
    }

    pub fn property(msg: impl Into<String>) -> Self {
        FluidError::Property(msg.into())
    }
}

pub type FluidResult<T> = Result<T, FluidError>;

/// What the solver may assume about a fluid model, declared by the model
/// rather than inferred from its type.
///
/// Every solver DECISION that depends on the fluid dispatches on these flags
/// — which energy unknown to carry, whether a node can sit in the dome,
/// whether to clamp into a validity box, which Jacobian path is available —
/// never on the concrete type.  The methods a flag guards are always on
/// [`FluidModel`]; a model that declares `false` answers them with
/// [`FluidError::Unsupported`] (or passes through, for the clamps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidCapabilities {
    /// The EOS has a saturation dome: `state_ph` can return a two-phase state
    /// and saturation properties are meaningful.  Analytic single-phase models
    /// declare `false` and their saturation methods fail.
    pub two_phase: bool,
    /// The solver should carry specific enthalpy (P–h) rather than temperature
    /// (P–T) as this fluid's energy unknown.  `h` is single-valued through the
    /// dome where `T` is not, so any model that can flash needs it; a
    /// supercritical-only tabulated model could set it without `two_phase`.
    pub enthalpy_state: bool,
    /// [`FluidModel::saturation`], [`FluidModel::saturation_pressure`] and
    /// [`FluidModel::surface_tension`] are defined (a vapour–liquid curve
    /// exists, below the critical point).  Boiling correlations, cavitation
    /// and the dome-exit logic require it.
    pub saturation: bool,
    /// The model has a finite validity box: [`FluidModel::limits`] is `Some`,
    /// the `clamp_to_valid_*` methods are active, and `state_ph` /
    /// `internal_energy_ph` are evaluated through the `solver::safe_props`
    /// recovery cascade (an EOS can fail on states the Newton search visits).
    pub bounded: bool,
    /// [`FluidModel::derivatives_ph`] is implemented.  A model without it
    /// degrades the coupled-h Newton system to its finite-difference Jacobian.
    pub derivatives_ph: bool,
    /// [`FluidModel::state_pt_dual`] is implemented (the frozen-T dual path).
    /// EOS-backed models carry their derivatives through
    /// [`FluidModel::state_ph_dual`] instead.
    pub dual_pt: bool,
}

/// Constant-property / analytic closures: never two-phase, T is the state,
/// defined everywhere, exact closed-form duals.
pub const ANALYTIC_FLUID_CAPABILITIES: FluidCapabilities = FluidCapabilities {
    two_phase: false,
    enthalpy_state: false,
    saturation: false,
    bounded: false,
    derivatives_ph: true,
    dual_pt: true,
};

/// Capabilities of an EOS-backed model: enthalpy state with a dome, a
/// saturation curve and a validity box.
pub const REAL_FLUID_CAPABILITIES: FluidCapabilities = FluidCapabilities {
    two_phase: true,
    enthalpy_state: true,
    saturation: true,
    bounded: true,
    derivatives_ph: true,
    dual_pt: false,
};

/// The property backend that evaluates a fluid.
///
/// For a `realFluid` spec it is chosen by `params.backend`
/// ([`PropertyBackend::from_params`]); when absent,
/// [`DEFAULT_REAL_FLUID_BACKEND`] applies.  See `docs/dev/fluid-model-api.md`
/// for how a backend plugs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum PropertyBackend {
    /// Closed-form analytic closures ([`analytic`]); not selectable by
    /// `params.backend`.
    Analytic,
    /// `openflume-heos` Helmholtz-energy EOS (CoolProp HEOS compatible).
    Heos,
    /// Bicubic `(P, h)` tables built lazily from the same HEOS equations
    /// (`openflume_heos::tabular`), with HEOS answering the states the tables
    /// do not serve (near-critical band, cells HEOS rejects, phase boundaries).
    Tabular,
    /// `openflume-heos` implementation of CoolProp's `INCOMP` library
    /// ([`IncompCoolant`], `model: "incompCoolant"`); not selectable by
    /// `params.backend`.
    Incomp,
}

/// Backend of a `realFluid` spec without `params.backend`.
///
/// Tabular since 0.5.0: it answers a `(P, h)` state with its partials 20–35×
/// faster than a Helmholtz flash, within ~1e-6 relative of HEOS (measured in
/// `docs/dev/tabular-backend.md`; solved networks in
/// `crates/core/tests/tabular_vs_heos.rs`).  The TypeScript-parity suites pin
/// `"heos"` explicitly, because the TypeScript goldens are HEOS/CoolProp
/// results.
pub const DEFAULT_REAL_FLUID_BACKEND: PropertyBackend = PropertyBackend::Tabular;

/// Backends a `realFluid` spec may name in `params.backend`.
pub const REAL_FLUID_BACKENDS: &[PropertyBackend] =
    &[PropertyBackend::Tabular, PropertyBackend::Heos];

impl PropertyBackend {
    /// The `fluid.params` key that selects the backend.
    pub const PARAM: &'static str = "backend";

    /// The persisted string (`params.backend`).
    pub fn as_str(self) -> &'static str {
        match self {
            PropertyBackend::Analytic => "analytic",
            PropertyBackend::Heos => "heos",
            PropertyBackend::Tabular => "tabular",
            PropertyBackend::Incomp => "incomp",
        }
    }

    /// Parse a `params.backend` value; `None` for anything that is not a
    /// real-fluid backend.
    pub fn parse(s: &str) -> Option<Self> {
        REAL_FLUID_BACKENDS
            .iter()
            .copied()
            .find(|b| b.as_str() == s)
    }

    /// The backend named by `params.backend`, or
    /// [`DEFAULT_REAL_FLUID_BACKEND`] when the key is absent.
    pub fn from_params(params: Option<&IndexMap<String, FluidParamValue>>) -> FluidResult<Self> {
        match params.and_then(|p| p.get(Self::PARAM)) {
            None => Ok(DEFAULT_REAL_FLUID_BACKEND),
            Some(FluidParamValue::Text(s)) => {
                Self::parse(s).ok_or_else(|| unknown_backend(json_quote(s)))
            }
            Some(v) => Err(unknown_backend(v.label())),
        }
    }
}

fn json_quote(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

fn unknown_backend(got: String) -> FluidError {
    FluidError::UnknownBackend {
        got,
        expected: REAL_FLUID_BACKENDS
            .iter()
            .map(|b| format!("\"{}\"", b.as_str()))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Specific gas constant and heat-capacity ratio of an ideal-gas model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IdealGasConstants {
    /// Specific gas constant [J/(kg·K)] (`R`).
    pub r: f64,
    /// Constant heat-capacity ratio (`gamma`).
    pub gamma: f64,
}

/// Identity of a fluid model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidMetadata<'a> {
    /// Canonical substance name of an EOS-backed model (CoolProp name, e.g.
    /// `"Nitrogen"`); `None` for the analytic closures.
    pub name: Option<&'a str>,
    pub backend: PropertyBackend,
    /// Critical pressure \[Pa\]; `+∞` for a model without a critical point.
    pub critical_pressure: f64,
    /// Critical temperature \[K\]; `+∞` for a model without a critical point.
    pub critical_temperature: f64,
    /// `Some` exactly for ideal-gas closures (the compressible-flow closures
    /// — choked orifices, gas cushions, Mach numbers — need `R` and `γ`).
    pub ideal_gas: Option<IdealGasConstants>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FluidPhase {
    Liquid,
    TwoPhase,
    Vapor,
    Supercritical,
}

impl FluidPhase {
    /// The persisted string (`"liquid" | "twoPhase" | …`).
    pub fn as_str(self) -> &'static str {
        match self {
            FluidPhase::Liquid => "liquid",
            FluidPhase::TwoPhase => "twoPhase",
            FluidPhase::Vapor => "vapor",
            FluidPhase::Supercritical => "supercritical",
        }
    }
}

/// Single-phase state at `(P, T)` (`getProps`): every member of the bundle
/// one PT evaluation produces.  On an EOS the evaluation refuses states on
/// or inside the saturation dome.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PTState {
    /// Density [kg/m³].
    pub rho: f64,
    /// Specific enthalpy \[J/kg\].
    pub h: f64,
    /// True specific internal energy \[J/kg\].
    pub u: f64,
    /// Isobaric specific heat [J/(kg·K)].
    pub cp: f64,
    /// Isochoric specific heat [J/(kg·K)].
    pub cv: f64,
    /// Dynamic viscosity [Pa·s] (0 for a fluid with no viscosity model).
    pub mu: f64,
}

/// Dual-number counterpart of the `(ρ, μ)` members of [`PTState`], with
/// respect to a seeded pressure at fixed temperature (the frozen-T Newton
/// path of the analytic models).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PTStateDual {
    pub rho: Dual,
    pub mu: Dual,
}

/// Thermodynamic state at `(P, h)` (`PHState`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PHState {
    /// Temperature \[K\].
    pub t: f64,
    /// Density [kg/m³].
    pub rho: f64,
    /// Vapour quality in the dome; `None` outside it.
    pub quality: Option<f64>,
    /// Dynamic viscosity [Pa·s] (0 for a fluid with no viscosity model).
    pub mu: f64,
    /// Thermal conductivity [W/(m·K)] where available.
    pub k: Option<f64>,
    /// Isobaric specific heat [J/(kg·K)]; `None` in the dome.
    pub cp: Option<f64>,
    pub phase: FluidPhase,
}

/// Dual-number counterpart of [`PHState`]: every field that the Newton
/// residual consumes arithmetically carries a forward-mode derivative; the
/// rest are plain values, exactly as `state_ph` returns them.
///
/// * `t`, `rho`: full duals (analytic partials from `derivatives_ph`).
/// * `cp`: full dual where `state_ph` defines it (single-phase /
///   supercritical); `None` in the dome, exactly as `state_ph`.
/// * `mu`: dual with `d == 0` ALWAYS (locally frozen — see
///   [`FluidModel::state_ph_dual`]).
/// * `k`: value only.  Conductivity partials are unavailable (same class as
///   viscosity), and `k` is never consumed inside the Newton residual's
///   property calls — it only feeds precomputed convection-h maps.
/// * `quality`: value only — a branch field, never residual arithmetic.
/// * `phase`: same branch value `state_ph` returns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PHStateDual {
    pub t: Dual,
    pub rho: Dual,
    pub quality: Option<f64>,
    pub mu: Dual,
    pub k: Option<f64>,
    pub cp: Option<Dual>,
    pub phase: FluidPhase,
}

/// Analytic partial derivatives of the `state_ph` map `(P, h) → (ρ, T)`
/// (`PHDerivatives`).
///
/// Units: `drho_dp_h` [kg/m³/Pa], `drho_dh_p` [kg/m³ per (J/kg)],
/// `dt_dp_h` [K/Pa], `dt_dh_p` [K per (J/kg)].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PHDerivatives {
    /// ∂ρ/∂P at constant h [kg/m³/Pa].
    pub drho_dp_h: f64,
    /// ∂ρ/∂h at constant P [kg/m³ per (J/kg)].
    pub drho_dh_p: f64,
    /// ∂T/∂P at constant h [K/Pa].
    pub dt_dp_h: f64,
    /// ∂T/∂h at constant P [K per (J/kg)].
    pub dt_dh_p: f64,
    /// ∂cp/∂P at constant h [(J/kg/K)/Pa] — single-phase/supercritical only;
    /// `None` in the dome, where `state_ph` itself returns no cp.
    pub dcp_dp_h: Option<f64>,
    /// ∂cp/∂h at constant P [(J/kg/K) per (J/kg)] — same availability as
    /// `dcp_dp_h`.
    pub dcp_dh_p: Option<f64>,
    /// Region branch used — identical to `state_ph(P, h).phase` at the same
    /// point.
    pub phase: FluidPhase,
}

/// Equilibrium state at `(P, s)` ([`FluidModel::state_ps`]): the end state
/// of an isentropic expansion or compression.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PSState {
    /// Temperature \[K\].
    pub t: f64,
    /// Density [kg/m³].
    pub rho: f64,
    /// Specific enthalpy \[J/kg\].
    pub h: f64,
    /// Vapour quality in the dome; `None` outside it.
    pub quality: Option<f64>,
    /// Speed of sound \[m/s\]; `None` in the dome.
    pub speed_of_sound: Option<f64>,
}

/// Saturation properties at one pressure (`getSatProps`): saturated liquid
/// (`f`) and vapour (`g`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SatProps {
    pub tsat: f64,
    pub hf: f64,
    pub hg: f64,
    pub rhof: f64,
    pub rhog: f64,
    pub muf: f64,
    pub mug: f64,
    pub uf: f64,
    pub ug: f64,
    pub cpf: f64,
    pub cpg: f64,
    pub kf: f64,
    pub kg: f64,
}

/// Pressure slopes of the saturation curve at one pressure
/// ([`FluidModel::saturation_derivatives`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SatDerivatives {
    /// dTsat/dP along the saturation curve [K/Pa].
    pub dtsat: f64,
    /// dh_f/dP (saturated-liquid enthalpy slope) [(J/kg)/Pa].
    pub dhf: f64,
    /// dh_g/dP (saturated-vapor enthalpy slope; sign is fluid/pressure
    /// dependent: negative for N2/N2O/H2 here, positive for Water below
    /// ~3 MPa) [(J/kg)/Pa].
    pub dhg: f64,
    /// dρ_f/dP [kg/m³/Pa].
    pub drhof: f64,
    /// dρ_g/dP [kg/m³/Pa].
    pub drhog: f64,
}

/// One scalar of the saturation bundle ([`FluidModel::saturation_property`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SatProperty {
    /// Saturation temperature \[K\] (`saturationTemperature`).
    Tsat,
    /// Saturated-liquid enthalpy \[J/kg\] (`hSatLiquid`).
    Hf,
    /// Saturated-vapour enthalpy \[J/kg\] (`hSatVapor`).
    Hg,
    /// Saturated-liquid density [kg/m³] (`rhoSatLiquid`).
    Rhof,
    /// Saturated-vapour density [kg/m³] (`rhoSatVapor`).
    Rhog,
}

impl SatProps {
    pub fn get(&self, prop: SatProperty) -> f64 {
        match prop {
            SatProperty::Tsat => self.tsat,
            SatProperty::Hf => self.hf,
            SatProperty::Hg => self.hg,
            SatProperty::Rhof => self.rhof,
            SatProperty::Rhog => self.rhog,
        }
    }
}

/// Single-update PT-path transport bundle for superheated-vapour lookups
/// ([`FluidModel::transport_pt`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransportProps {
    pub rho: f64,
    pub mu: f64,
    pub cp: f64,
    pub k: f64,
}

/// Reporting-only `(P, T)` properties ([`FluidModel::reporting_pt`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportingProperty {
    /// Absolute specific entropy s(P,T) [J/(kg·K)].
    Entropy,
    /// Isentropic speed of sound a(P,T) \[m/s\].
    SpeedOfSound,
    /// Thermal conductivity k(P,T) [W/(m·K)].
    ThermalConductivity,
}

impl ReportingProperty {
    /// The [`FluidError::Unsupported`] a model without this property returns.
    pub fn unsupported(self) -> FluidError {
        FluidError::unsupported(match self {
            ReportingProperty::Entropy => "this fluid model has no entropy",
            ReportingProperty::SpeedOfSound => "this fluid model has no speed of sound",
            ReportingProperty::ThermalConductivity => {
                "this fluid model has no thermal conductivity"
            }
        })
    }
}

/// Bulk reporting-only properties at `(P, h)`
/// ([`FluidModel::reporting_ph`]).  Every field is individually optional:
/// properties that are not single-valued in the dome (cp, cv, sound speed) or
/// that the fluid has no model for come back `None`, and the corresponding
/// channel is then absent from the result rather than carrying a fabricated
/// number.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ReportingPropertiesPH {
    pub internal_energy: Option<f64>,
    pub entropy: Option<f64>,
    pub specific_heat: Option<f64>,
    pub cv: Option<f64>,
    pub thermal_conductivity: Option<f64>,
    pub speed_of_sound: Option<f64>,
}

/// A fluid property model: the analytic closures in [`analytic`] and the
/// EOS-backed [`RealFluid`].  See `docs/dev/fluid-model-api.md`.
///
/// The API is state-based: one call evaluates one state and returns every
/// quantity that evaluation produces ([`PTState`], [`PHState`],
/// [`SatProps`]).  Required methods are the ones every model answers; the
/// rest default to [`FluidError::Unsupported`] (or pass through) and are
/// guarded by a [`FluidCapabilities`] flag.  Scalar views (`density`,
/// `saturation_temperature`, `critical_pressure`, …) live on
/// [`FluidModelExt`], never on the trait.
///
/// Every evaluation that can fail on an EOS returns [`FluidResult`]; analytic
/// models never fail on the closed-form properties and return `Err` only for
/// quantities they do not define.  The trait is object-safe and
/// `Send + Sync`; share a model as `Arc<dyn FluidModel>`.
pub trait FluidModel: Send + Sync + fmt::Debug {
    // ---- identity --------------------------------------------------------

    fn metadata(&self) -> FluidMetadata<'_>;

    fn capabilities(&self) -> FluidCapabilities;

    /// Whether the model's specific enthalpy is the thermodynamic one,
    /// `h = u + P/ρ`, so that it carries the flow work.  The steady-flow
    /// energy equation of a machine then reads `ṁ Δh = W` with the full
    /// shaft power W, and an ideal pump raises h by `∫v dP` (Çengel & Boles,
    /// *Thermodynamics: An Engineering Approach*, 9th ed., McGraw-Hill 2019:
    /// ch. 5, energy analysis of control volumes, and ch. 7, reversible
    /// steady-flow work).
    ///
    /// A caloric model, `h = cp T` with no pressure dependence, has
    /// `h = u`: the flow work `ṁ ΔP/ρ` of a pump is no part of its energy,
    /// and only the dissipated share of the shaft power, `W (1 − η)`,
    /// heats it.  The real-fluid, `INCOMP`, ideal-gas and thermally perfect
    /// models are thermodynamic; the analytic liquids are caloric.
    fn enthalpy_includes_flow_work(&self) -> bool {
        true
    }

    // ---- validity envelope (`capabilities().bounded`) --------------------

    /// Valid P/h/T box (`getFluidLimits`); `None` for a model defined
    /// everywhere.
    fn limits(&self) -> Option<FluidLimits> {
        None
    }

    /// Clamp `(P, h)` into the valid box, including the compressed-liquid
    /// enthalpy floor (`clampToValidPH`).  Unbounded models pass through.
    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        (p, h)
    }

    /// Clamp `(P, T)` into the valid box (`clampToValidPT`).  Unbounded
    /// models pass through.
    fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64) {
        (p, t)
    }

    // ---- (P, T) ------------------------------------------------------------

    /// Single-phase state at `(P, T)`.  On an EOS a state on or inside the
    /// saturation dome is an `Err` (the two-phase guard).
    fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState>;

    /// Dual-number `(ρ, μ)` at `(P, T)` for a seeded pressure
    /// (`capabilities().dual_pt`).
    fn state_pt_dual(&self, _p: Dual, _t: f64) -> FluidResult<PTStateDual> {
        Err(FluidError::unsupported(
            "this fluid model has no dual-number (P,T) state",
        ))
    }

    /// Single-update PT-path transport bundle for SUPERHEATED-VAPOUR lookups:
    /// `T` must be outside the two-phase dome (callers in the boiling
    /// correlations clamp `T ≥ T_sat + margin`).  `k` falls back to 0 where a
    /// conductivity model is missing.
    fn transport_pt(&self, _p: f64, _t: f64) -> FluidResult<TransportProps> {
        Err(FluidError::unsupported(
            "this fluid model has no (P,T) transport bundle",
        ))
    }

    /// One reporting-only property at `(P, T)` (never on the solver hot
    /// path).
    ///
    /// Defined only for models that carry the underlying physics.  A model
    /// that omits one simply does not publish that channel
    /// (`core/results/derivedProperties`) rather than reporting a made-up
    /// number: absolute entropy needs a reference state that the analytic
    /// models do not define, and sound speed / conductivity are not part of
    /// the incompressible or constant-property closures.  Keyed rather than
    /// bundled because each property is its own guarded evaluation with its
    /// own failure.
    fn reporting_pt(&self, _p: f64, _t: f64, prop: ReportingProperty) -> FluidResult<f64> {
        Err(prop.unsupported())
    }

    // ---- (P, h): the solver hot path ---------------------------------------

    /// Thermodynamic state at `(P, h)`, valid everywhere the model is
    /// (including the two-phase dome of an EOS).
    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState>;

    /// True specific internal energy at `(P, h)` \[J/kg\].
    fn internal_energy_ph(&self, p: f64, h: f64) -> FluidResult<f64>;

    /// Analytic partials of `state_ph` at `(P, h)`, used by the coupled-h
    /// Newton system's dual-number Jacobian (`capabilities().derivatives_ph`).
    /// Closed-form for the analytic models; EOS first-partial-derivative /
    /// saturation algebra for a real fluid.
    fn derivatives_ph(&self, _p: f64, _h: f64) -> FluidResult<PHDerivatives> {
        Err(FluidError::unsupported(
            "this fluid model has no analytic (P,h) derivatives",
        ))
    }

    /// Dual-number [`state_ph`](Self::state_ph) for the coupled-h Newton
    /// residual (`RealFluid.statePHDual`), built from `state_ph` +
    /// `derivatives_ph` at the primal point.
    ///
    /// `μ` is carried with `d = 0` (locally frozen): measured
    /// `|∂μ/∂P|_h` and `|∂μ/∂h|_P` are 4–7 orders of magnitude below
    /// `|∂ρ/∂·|` at the same states (N₂ liquid: `|∂μ/∂h| = 8.5e-10` vs
    /// `|∂ρ/∂h| = 2.9e-3`), and μ enters the residual only through the Darcy
    /// friction factor, whose turbulent sensitivity to μ is itself weak
    /// (Blasius `f ∝ Re^-1/4`).  ASSUMPTION, stated plainly: the seeded
    /// directions are the solution variables (node P, branch ṁ, node h); μ
    /// varies negligibly along them compared with ρ, and the flows of interest
    /// are turbulent — for a laminar-dominated network the dropped term is
    /// `O(f/μ)` and this choice should be revisited.  Newton tolerates an
    /// inexact Jacobian (the convergence RATE degrades, the root does not
    /// move).  For a fluid with no viscosity model `state_ph.mu` is
    /// identically 0, so frozen μ is exact there.  The choice is pinned by an
    /// explicit `mu.d == 0` test so it is discoverable rather than an accident.
    fn state_ph_dual(&self, p: Dual, h: Dual) -> FluidResult<PHStateDual> {
        let st = self.state_ph(p.v, h.v)?;
        let d = self.derivatives_ph(p.v, h.v)?;
        // st.phase == d.phase at every point (branch-lock guarantee of
        // derivatives_ph), so st's values and d's partials are consistent.
        let chain = |d_p_h: f64, d_h_p: f64| d_p_h * p.d + d_h_p * h.d;

        // state_ph defines cp exactly in the single-phase/supercritical
        // branches, where derivatives_ph provides the cp partials; if a
        // backend ever left them undefined fall back to a frozen cp — same
        // convention as μ, and still bitwise-correct in value.
        let cp = st.cp.map(|v| {
            Dual::new(
                v,
                chain(d.dcp_dp_h.unwrap_or(0.0), d.dcp_dh_p.unwrap_or(0.0)),
            )
        });

        Ok(PHStateDual {
            t: Dual::new(st.t, chain(d.dt_dp_h, d.dt_dh_p)),
            rho: Dual::new(st.rho, chain(d.drho_dp_h, d.drho_dh_p)),
            quality: st.quality,
            mu: Dual::new(st.mu, 0.0),
            k: st.k,
            cp,
            phase: st.phase,
        })
    }

    /// Bulk reporting properties at `(P, h)`, valid everywhere including the
    /// dome (the flash is `(P, h)`).  Infallible: failure, or a model that
    /// reports on its `(P, T)` closures instead, yields the empty bundle.
    fn reporting_ph(&self, _p: f64, _h: f64) -> ReportingPropertiesPH {
        ReportingPropertiesPH::default()
    }

    // ---- inversions -----------------------------------------------------------

    /// Inverse: T from h(P,T).
    fn temperature_from_enthalpy(&self, p: f64, h: f64) -> FluidResult<f64>;

    /// Inverse: T from u(P,T).
    fn temperature_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64>;

    /// Inverse: h from u(P,h).  Works in the dome and single-phase.
    fn enthalpy_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64>;

    /// Enthalpy at pressure and vapour quality (needs a saturation curve).
    fn enthalpy_pq(&self, _p: f64, _quality: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "this fluid model does not support quality-based enthalpy",
        ))
    }

    /// Equilibrium state at pressure `p` \[Pa\] and specific entropy `s`
    /// [J/(kg·K)], valid in the dome.  Used by the isentropic closures
    /// (two-phase injector, real-fluid nozzle).  The analytic models do not
    /// define it.
    fn state_ps(&self, _p: f64, _s: f64) -> FluidResult<PSState> {
        Err(FluidError::unsupported(
            "this fluid model has no (P, s) state",
        ))
    }

    // ---- saturation (`capabilities().saturation`) ----------------------------

    /// Saturation bundle at `P` (`saturationProperties` = `getSatProps`).
    /// Fails at and above the critical pressure.
    fn saturation(&self, _p: f64) -> FluidResult<SatProps> {
        Err(FluidError::unsupported(
            "this fluid model does not have a saturation curve",
        ))
    }

    /// One scalar of the saturation bundle (`saturationTemperature`,
    /// `hSatLiquid`, …).  Overridable so a backend can label its errors per
    /// quantity and so the analytic models keep their single-phase answers
    /// (an incompressible liquid's "saturated-liquid density" is its density).
    fn saturation_property(&self, p: f64, prop: SatProperty) -> FluidResult<f64> {
        self.saturation(p).map(|s| s.get(prop))
    }

    /// Pressure slopes of the saturation curve at `P` (`getSatDerivs`), the
    /// exact derivatives of [`saturation`](Self::saturation)'s `tsat`, `hf`,
    /// `hg`, `rhof` and `rhog`.  Fails at and above the critical pressure.
    fn saturation_derivatives(&self, _p: f64) -> FluidResult<SatDerivatives> {
        Err(FluidError::unsupported(
            "this fluid model does not have a saturation curve",
        ))
    }

    /// Saturation pressure at `T` \[Pa\] (`saturationPressure`).
    fn saturation_pressure(&self, _t: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "this fluid model does not have a saturation curve",
        ))
    }

    // ---- condensable (cavitation and flashing closures) ----------------------

    /// Whether [`vapor_pressure`](Self::vapor_pressure) is defined: the
    /// model has a substance that boils at a vapor pressure.  A pure fluid
    /// with a saturation curve has; a `realMixture` has when one present
    /// component is its condensable.
    fn has_vapor_pressure(&self) -> bool {
        self.capabilities().saturation
    }

    /// Vapor pressure of the model's condensable substance at `T` \[Pa\]:
    /// the pressure at which its liquid boils (cavitating venturi, Dyer
    /// injector).  For a pure fluid its saturation pressure.
    fn vapor_pressure(&self, t: f64) -> FluidResult<f64> {
        self.saturation_pressure(t)
    }

    /// Critical temperature \[K\] of the substance whose vapor pressure
    /// [`vapor_pressure`](Self::vapor_pressure) gives; above it that
    /// substance cannot boil.  `+∞` without one.
    fn condensable_critical_temperature(&self) -> f64 {
        self.metadata().critical_temperature
    }

    /// Saturated-liquid surface tension σ(P) [N/m].  Needed by Weber-number
    /// based boiling correlations (e.g. the Darr–Hartwig rewet temperature).
    fn surface_tension(&self, _p: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "this fluid model has no surface tension",
        ))
    }

    // ---- recovery rungs of `solver::safe_props::safe_state_ph` ---------------

    /// `(P, h)` state read from a brand-new EOS state (the `freshFactory`
    /// rung, for a cached state an unrecoverable EOS abort may have
    /// corrupted).  The default (no EOS state to refresh) fails.
    fn fresh_state_ph(&self, _p: f64, _h: f64) -> FluidResult<PHState> {
        Err(FluidError::unsupported(
            "this fluid model has no fresh-state (P,h) flash",
        ))
    }

    /// `(P, h)` state from direct, uncached single-output queries (the
    /// `propsSI` rung).  `None` when they cannot produce a finite `(T, ρ)`;
    /// the default (no direct EOS access) always reports failure.
    fn direct_state_ph(&self, _p: f64, _h: f64) -> Option<PHState> {
        None
    }

    /// Concrete-type access for the few sites that rebuild or inspect an
    /// analytic model (`downcast_ref::<IdealGas>()`).  Not a property query.
    fn as_any(&self) -> &dyn Any;
}

/// Scalar views of the [`FluidModel`] state API (`density(P, T)`,
/// `hSatLiquid(P)`, …).
///
/// Blanket-implemented for every model; backends never implement it.  Each
/// method is exactly one state-API call, so it does the same work as the
/// call it views.  The name-based surfaces (CLI `fluids props`, the Python
/// `Fluid`, Rhai `args.fluid`) and tests use it; solver code that needs more
/// than one member of a state should take the state.
pub trait FluidModelExt: FluidModel {
    fn density(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.state_pt(p, t).map(|s| s.rho)
    }
    fn viscosity(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.state_pt(p, t).map(|s| s.mu)
    }
    fn cp(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.state_pt(p, t).map(|s| s.cp)
    }
    fn cv(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.state_pt(p, t).map(|s| s.cv)
    }
    fn enthalpy(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.state_pt(p, t).map(|s| s.h)
    }
    /// Same as [`enthalpy`](Self::enthalpy) (`enthalpyPT`).
    fn enthalpy_pt(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.state_pt(p, t).map(|s| s.h)
    }
    /// True specific internal energy \[J/kg\].
    fn internal_energy(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.state_pt(p, t).map(|s| s.u)
    }
    fn entropy(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.reporting_pt(p, t, ReportingProperty::Entropy)
    }
    fn speed_of_sound(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.reporting_pt(p, t, ReportingProperty::SpeedOfSound)
    }
    fn thermal_conductivity(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.reporting_pt(p, t, ReportingProperty::ThermalConductivity)
    }
    fn saturation_temperature(&self, p: f64) -> FluidResult<f64> {
        self.saturation_property(p, SatProperty::Tsat)
    }
    fn h_sat_liquid(&self, p: f64) -> FluidResult<f64> {
        self.saturation_property(p, SatProperty::Hf)
    }
    fn h_sat_vapor(&self, p: f64) -> FluidResult<f64> {
        self.saturation_property(p, SatProperty::Hg)
    }
    fn rho_sat_liquid(&self, p: f64) -> FluidResult<f64> {
        self.saturation_property(p, SatProperty::Rhof)
    }
    fn rho_sat_vapor(&self, p: f64) -> FluidResult<f64> {
        self.saturation_property(p, SatProperty::Rhog)
    }
    fn critical_pressure(&self) -> f64 {
        self.metadata().critical_pressure
    }
    fn critical_temperature(&self) -> f64 {
        self.metadata().critical_temperature
    }
    /// Specific gas constant [J/(kg·K)] for ideal-gas models (`R`).
    fn gas_constant(&self) -> Option<f64> {
        self.metadata().ideal_gas.map(|g| g.r)
    }
    /// Constant heat-capacity ratio for ideal-gas models (`gamma`).
    fn gamma(&self) -> Option<f64> {
        self.metadata().ideal_gas.map(|g| g.gamma)
    }
}

impl<F: FluidModel + ?Sized> FluidModelExt for F {}

/// EOS-agnostic P–h clamp (`clampToValidPHFor`): bounded models get their
/// valid box, the analytic models are defined everywhere and pass through.
pub fn clamp_to_valid_ph(fluid: &dyn FluidModel, p: f64, h: f64) -> (f64, f64) {
    fluid.clamp_to_valid_ph(p, h)
}

/// EOS-agnostic P–T clamp; analytic models pass through unclamped.
pub fn clamp_to_valid_pt(fluid: &dyn FluidModel, p: f64, t: f64) -> (f64, f64) {
    fluid.clamp_to_valid_pt(p, t)
}

/// Construct the fluid model for a schema `fluid.model` (`createFluidModel`).
///
/// Missing numeric parameters take their defaults.  `realFluid` builds a
/// [`TabularRealFluid`] or a [`RealFluid`] on `openflume-heos`, per
/// `params.backend` (the fluid name is validated against the catalogue, as `new
/// RealFluid` does).
pub fn create_fluid_model(
    model: FluidModelKind,
    preset: Option<FluidPreset>,
    params: Option<&IndexMap<String, FluidParamValue>>,
) -> FluidResult<Arc<dyn FluidModel>> {
    FluidConfig::from_parts(model, preset, params)?.build()
}

/// [`create_fluid_model`] from a persisted [`FluidSpec`].
pub fn create_fluid_model_from_spec(spec: &FluidSpec) -> FluidResult<Arc<dyn FluidModel>> {
    create_fluid_model(spec.model, spec.preset, spec.params.as_ref())
}
