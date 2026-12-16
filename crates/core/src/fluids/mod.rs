//! The [`FluidModel`] abstraction and the built-in analytic (non-EOS) fluids.
//!
//! Port of `src/core/fluids/index.ts`, reshaped into a state-based API (see
//! `docs/dev/fluid-model-api.md` for the design record).
//!
//! * [`FluidModel`]        what every fluid — analytic or EOS-backed —
//!   implements: `(P, T)` and `(P, h)` states with optional analytic partials
//!   and dual numbers, inversions, saturation, validity limits and clamps,
//!   reporting properties, metadata and [`FluidCapabilities`].  The solver
//!   dispatches on capabilities; there is no downcast to an "EOS-only" API.
//! * [`FluidModelExt`]     scalar views (`density(P, T)`, `hSatLiquid(P)`, …)
//!   of the state API, blanket-implemented for every model.
//! * [`IncompressibleLiquid`], [`IdealGas`], [`ExpandableLiquid`]
//!   ([`analytic`]) and the species-mixture models ([`mixture`]).
//! * [`create_fluid_model`] factory dispatching on the schema's `fluid.model`
//!   and, for real fluids, on the [`PropertyBackend`] (`params.backend`).
//! * [`catalogue`]         the CoolProp HEOS fluid catalogue.
//! * [`clamp`]             the P–h/P–T validity-box clamps shared by every
//!   EOS-backed model.
//!
//! # How `RealFluid` (the `openflume-heos` adapter) plugs in
//!
//! [`RealFluid`] ([`real_fluid`]) implements the trait on top of
//! `openflume-heos`.  The mapping of `realFluid.ts` onto this module is:
//!
//! | TypeScript `RealFluid`                    | Rust                                                        |
//! | ----------------------------------------- | ----------------------------------------------------------- |
//! | `capabilities = {twoPhase, enthalpyState}` | `FluidModel::capabilities` → [`REAL_FLUID_CAPABILITIES`]    |
//! | `density/viscosity/cp/cv/enthalpy/internalEnergy(P,T)` (dome-guarded PT path, one `getProps` bundle) | [`FluidModel::state_pt`] → [`PTState`]; the dome guard becomes `Err(FluidError::Property)` |
//! | `temperatureFromEnthalpy/…InternalEnergy` | same methods, `Err` on failed inversion                     |
//! | `saturationTemperature/hSat*/rhoSat*`     | [`FluidModel::saturation_property`] (one `getSatProps` bundle) |
//! | `criticalPressure/Temperature`, `fluidName` | [`FluidModel::metadata`] (criticals checked at construction) |
//! | `statePH`, `internalEnergyPH`, `enthalpyPQ`, `enthalpyFromInternalEnergy`, `derivativesPH` | same `FluidModel` methods; the `(P,h)` cache lives in the adapter |
//! | `statePHDual`                             | default method [`FluidModel::state_ph_dual`] (built from `state_ph` + `derivatives_ph`, exactly as TS) |
//! | `entropy/speedOfSound/thermalConductivity` | [`FluidModel::reporting_pt`] (analytic models return `Unsupported`) |
//! | `instanceof RealFluid`                    | the [`FluidCapabilities`] flag the site actually needs       |
//! | `saturationPressure(T)`, `saturationProperties(P)` (= `getSatProps`), `surfaceTension(P)`, `transportPropsPT`, `reportingPropertiesPH` | [`FluidModel::saturation_pressure`], [`FluidModel::saturation`], [`FluidModel::surface_tension`], [`FluidModel::transport_pt`], [`FluidModel::reporting_ph`] |
//! | `getFluidLimits(name)`                    | [`FluidModel::limits`]                                       |
//! | `clampToValidPH/PT(name, …)`              | `FluidModel::clamp_to_valid_ph`/`clamp_to_valid_pt`, implemented once for every EOS by [`clamp::PhClamper`] over an [`clamp::EosProbe`] |
//! | `clampToValidPHFor(fluid, …)` (solver)    | the free function [`clamp_to_valid_ph`] (analytic models pass through) |
//! | `new RealFluid(name)` in `createFluidModel` | [`RealFluid::new`] (`create_fluid_model` calls it)            |
//!
//! The TypeScript `safeStatePH` cascade (`freshFactory`, `propsSI`,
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
pub mod incompressible;
pub mod mixture;
pub mod real_fluid;

pub use analytic::{ExpandableLiquid, IdealGas, IncompressibleLiquid};
pub use catalogue::{
    CURATED_REAL_FLUIDS, CatalogueEntry, FLUID_CATALOGUE, FLUID_CATALOGUE_COUNT,
    SUPPORTED_REAL_FLUIDS, Transport, canonicalize_fluid_name, fluid_has_conductivity_model,
    fluid_has_viscosity_model, get_fluid_catalogue_entry, is_catalogue_fluid,
    is_curated_real_fluid,
};
pub use clamp::{EosProbe, FluidLimits, PhClamper, compute_fluid_limits};
pub use incompressible::{INCOMP_FLUID_CAPABILITIES, IncompCoolant};
pub use mixture::{IdealGasMixture, MassFractions, MixtureFluidModel};
pub use real_fluid::{
    EosError, EosFluid, EosSource, EosState, FluidCacheSizes, GenCacheMap, LruMap,
    PROPERTY_CACHE_CAPACITY, RealFluid, TabularRealFluid,
};

/// Failure of a fluid-property evaluation.  The TypeScript code throws; the
/// callers implement their fallback chains on `Err`.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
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
    /// `openflume-heos` port of CoolProp's `INCOMP` library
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
            Some(FluidParamValue::Number(n)) => {
                Err(unknown_backend(crate::js_compat::js_number_to_string(*n)))
            }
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
    /// The persisted / TypeScript string (`"liquid" | "twoPhase" | …`).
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
    /// saturation dome is an `Err` (the TypeScript two-phase guard).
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

    /// Saturation pressure at `T` \[Pa\] (`saturationPressure`).
    fn saturation_pressure(&self, _t: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "this fluid model does not have a saturation curve",
        ))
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

/// Scalar views of the [`FluidModel`] state API, the camelCase method set of
/// the TypeScript fluid interface (`density(P, T)`, `hSatLiquid(P)`, …).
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

fn number_param(params: Option<&IndexMap<String, FluidParamValue>>, key: &str) -> Option<f64> {
    params?.get(key)?.as_number()
}

/// Construct the fluid model for a schema `fluid.model` (`createFluidModel`).
///
/// Missing numeric parameters take the TypeScript defaults.  `realFluid`
/// builds a [`TabularRealFluid`] or a [`RealFluid`] on `openflume-heos`, per
/// `params.backend` (the fluid name is validated against the catalogue, as
/// `new RealFluid` does).
pub fn create_fluid_model(
    model: FluidModelKind,
    preset: Option<FluidPreset>,
    params: Option<&IndexMap<String, FluidParamValue>>,
) -> FluidResult<Arc<dyn FluidModel>> {
    let num = |key: &str, default: f64| number_param(params, key).unwrap_or(default);
    match model {
        FluidModelKind::Incompressible => {
            if preset == Some(FluidPreset::Water) {
                return Ok(Arc::new(IncompressibleLiquid::water()));
            }
            Ok(Arc::new(IncompressibleLiquid::new(
                num("rho", 1000.0),
                num("mu", 1e-3),
                num("cp", 4182.0),
            )))
        }
        FluidModelKind::ExpandableLiquid => {
            if preset == Some(FluidPreset::WaterExpandable) {
                return Ok(Arc::new(ExpandableLiquid::water_expandable()));
            }
            Ok(Arc::new(ExpandableLiquid::new(
                num("rho0", 998.0),
                num("beta", 2.07e-4),
                num("T0", 293.0),
                num("mu", 1e-3),
                num("cp", 4182.0),
            )))
        }
        FluidModelKind::RealFluid => {
            let name = match params.and_then(|p| p.get("fluidName")) {
                Some(FluidParamValue::Text(s)) => s.clone(),
                Some(FluidParamValue::Number(n)) => crate::js_compat::js_number_to_string(*n),
                None => String::new(),
            };
            create_real_fluid(&name, PropertyBackend::from_params(params)?)
        }
        FluidModelKind::IncompCoolant => Ok(Arc::new(IncompCoolant::from_params(params)?)),
        FluidModelKind::IdealGas => {
            if preset == Some(FluidPreset::Air) {
                return Ok(Arc::new(IdealGas::air()));
            }
            Ok(Arc::new(IdealGas::new(
                num("R", 287.0),
                num("gamma", 1.4),
                num("mu", 1.8e-5),
                num("cp", 1005.0),
            )))
        }
    }
}

/// [`create_fluid_model`] from a persisted [`FluidSpec`].
pub fn create_fluid_model_from_spec(spec: &FluidSpec) -> FluidResult<Arc<dyn FluidModel>> {
    create_fluid_model(spec.model, spec.preset, spec.params.as_ref())
}

/// The single dispatch point from a real-fluid spec to its backend adapter.
/// A new backend adds its arm here (see `docs/dev/fluid-model-api.md` §4).
fn create_real_fluid(name: &str, backend: PropertyBackend) -> FluidResult<Arc<dyn FluidModel>> {
    match backend {
        PropertyBackend::Heos => Ok(Arc::new(RealFluid::new(name)?)),
        PropertyBackend::Tabular => Ok(Arc::new(TabularRealFluid::new(name)?)),
        PropertyBackend::Analytic | PropertyBackend::Incomp => {
            Err(unknown_backend(json_quote(backend.as_str())))
        }
    }
}
