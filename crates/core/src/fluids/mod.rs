//! The [`FluidModel`] abstraction and the built-in analytic (non-EOS) fluids.
//!
//! Port of `src/core/fluids/index.ts` (+ the API-lifting that
//! `docs/architecture.md` "Known structural debt" asked for).
//!
//! * [`FluidModel`]        what every fluid — analytic or real — implements:
//!   density/viscosity/cp/cv/enthalpy plus the phase/saturation API and
//!   optional dual-number variants for exact Jacobian derivatives.
//! * [`RealFluidApi`]      the extra, EOS-only API (saturation bundles, P–h
//!   envelope clamps, transport bundles, reporting properties).  Obtained
//!   with [`FluidModel::as_real`]; **no downcasting** is needed anywhere in
//!   the solver.
//! * [`IncompressibleLiquid`], [`IdealGas`], [`ExpandableLiquid`]
//!   ([`analytic`]) and the species-mixture models ([`mixture`]).
//! * [`create_fluid_model`] factory dispatching on the schema's `fluid.model`.
//! * [`catalogue`]         the CoolProp HEOS fluid catalogue.
//! * [`clamp`]             the P–h/P–T validity-box clamps shared by every
//!   EOS-backed model.
//!
//! # How `RealFluid` (the `openflume-heos` adapter) plugs in
//!
//! [`RealFluid`] ([`real_fluid`]) implements both traits on top of
//! `openflume-heos`.  The mapping of `realFluid.ts` onto this module is:
//!
//! | TypeScript `RealFluid`                    | Rust                                                        |
//! | ----------------------------------------- | ----------------------------------------------------------- |
//! | `capabilities = {twoPhase, enthalpyState}` | `FluidModel::capabilities` → both `true`                    |
//! | `density/viscosity/cp/cv/enthalpy/internalEnergy(P,T)` (dome-guarded PT path) | the same `FluidModel` methods; the dome guard becomes `Err(FluidError::Property)` |
//! | `temperatureFromEnthalpy/…InternalEnergy` | same methods, `Err` on failed inversion                     |
//! | `saturationTemperature/hSat*/rhoSat*/criticalPressure/Temperature` | same `FluidModel` methods (criticals are infallible) |
//! | `statePH`, `internalEnergyPH`, `enthalpyPQ`, `enthalpyFromInternalEnergy`, `derivativesPH` | same `FluidModel` methods; the `(P,h)` cache lives in the adapter |
//! | `statePHDual`                             | default method [`FluidModel::state_ph_dual`] (built from `state_ph` + `derivatives_ph`, exactly as TS) |
//! | `entropy/speedOfSound/thermalConductivity` | same `FluidModel` methods (analytic models return `Unsupported`) |
//! | `instanceof RealFluid`                    | `fluid.as_real().is_some()`                                  |
//! | `fluid.fluidName`                         | [`RealFluidApi::fluid_name`]                                 |
//! | `saturationPressure(T)`, `saturationProperties(P)` (= `getSatProps`), `surfaceTension(P)`, `transportPropsPT`, `reportingPropertiesPH` | the same-named [`RealFluidApi`] methods |
//! | `getFluidLimits(name)`                    | [`RealFluidApi::limits`]                                     |
//! | `clampToValidPH/PT(name, …)`              | `RealFluidApi::clamp_to_valid_ph`/`clamp_to_valid_pt`, implemented once for every EOS by [`clamp::PhClamper`] over an [`clamp::EosProbe`] |
//! | `clampToValidPHFor(fluid, …)` (solver)    | the free function [`clamp_to_valid_ph`] (analytic models pass through) |
//! | `new RealFluid(name)` in `createFluidModel` | [`RealFluid::new`] (`create_fluid_model` calls it)            |
//!
//! The TypeScript `safeStatePH` cascade (`freshFactory`, `propsSI`,
//! saturation dome, last resort) lives in `solver::safe_props`; its first two
//! rungs reach the EOS through [`RealFluidApi::fresh_state_ph`] and
//! [`RealFluidApi::props_si_ph`] / [`RealFluidApi::props_si_pq`].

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
pub use mixture::{IdealGasMixture, MassFractions, MixtureFluidModel};
pub use real_fluid::{FluidCacheSizes, GenCacheMap, LruMap, PROPERTY_CACHE_CAPACITY, RealFluid};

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

/// What the solver may assume about an equation of state, declared by the
/// model rather than inferred from its type.
///
/// Solver DECISIONS — which energy unknown to carry, whether a node can sit in
/// the dome, which channel the adaptive error norm reads — dispatch on these
/// flags.  Sites that need the EOS-only property API itself (saturation
/// bundles, P–h envelope clamps, dual-number `state_ph`) use
/// [`FluidModel::as_real`]; that is a request for a richer API, not a
/// capability test, and the two must not be conflated.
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
}

/// Constant-property / analytic closures: never two-phase, T is the state.
pub const ANALYTIC_FLUID_CAPABILITIES: FluidCapabilities = FluidCapabilities {
    two_phase: false,
    enthalpy_state: false,
};

/// Capabilities of an EOS-backed model: enthalpy state with a dome.
pub const REAL_FLUID_CAPABILITIES: FluidCapabilities = FluidCapabilities {
    two_phase: true,
    enthalpy_state: true,
};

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

/// Single-update PT-path transport bundle for superheated-vapour lookups
/// ([`RealFluidApi::transport_props_pt`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransportProps {
    pub rho: f64,
    pub mu: f64,
    pub cp: f64,
    pub k: f64,
}

/// Bulk reporting-only properties at `(P, h)`
/// ([`RealFluidApi::reporting_properties_ph`]).  Every field is individually
/// optional: properties that are not single-valued in the dome (cp, cv, sound
/// speed) or that the fluid has no model for come back `None`, and the
/// corresponding channel is then absent from the result rather than carrying a
/// fabricated number.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ReportingPropertiesPH {
    pub internal_energy: Option<f64>,
    pub entropy: Option<f64>,
    pub specific_heat: Option<f64>,
    pub cv: Option<f64>,
    pub thermal_conductivity: Option<f64>,
    pub speed_of_sound: Option<f64>,
}

/// A fluid equation of state.  Implemented by the analytic models in
/// [`analytic`] and (later) by the EOS-backed `RealFluid`.
///
/// Every property method that can fail on an EOS returns [`FluidResult`];
/// analytic models never fail on the closed-form properties and return `Err`
/// only for quantities they do not define (saturation curve, quality-based
/// enthalpy…).  The trait is object-safe and `Send + Sync`; share a model as
/// `Arc<dyn FluidModel>`.
pub trait FluidModel: Send + Sync + fmt::Debug {
    fn capabilities(&self) -> FluidCapabilities;

    /// Specific gas constant [J/(kg·K)] for ideal-gas models (`R`).
    fn gas_constant(&self) -> Option<f64> {
        None
    }

    /// Constant heat-capacity ratio for ideal-gas models (`gamma`).
    fn gamma(&self) -> Option<f64> {
        None
    }

    fn density(&self, p: f64, t: f64) -> FluidResult<f64>;
    fn viscosity(&self, p: f64, t: f64) -> FluidResult<f64>;
    fn cp(&self, p: f64, t: f64) -> FluidResult<f64>;
    fn cv(&self, p: f64, t: f64) -> FluidResult<f64>;
    fn enthalpy(&self, p: f64, t: f64) -> FluidResult<f64>;
    /// True specific internal energy \[J/kg\].
    fn internal_energy(&self, p: f64, t: f64) -> FluidResult<f64>;
    /// Inverse: T from h(P,T).
    fn temperature_from_enthalpy(&self, p: f64, h: f64) -> FluidResult<f64>;
    /// Inverse: T from u(P,T).
    fn temperature_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64>;

    // ---- Dual-number variants (forward-mode AD) for exact Jacobians ----

    /// True when [`density_dual`](Self::density_dual) and
    /// [`viscosity_dual`](Self::viscosity_dual) are implemented (the analytic
    /// models).  EOS-backed models carry their derivatives through
    /// [`state_ph_dual`](Self::state_ph_dual) instead.
    fn supports_dual_pt(&self) -> bool {
        false
    }

    fn density_dual(&self, _p: Dual, _t: f64) -> FluidResult<Dual> {
        Err(FluidError::unsupported(
            "this fluid model has no dual-number density",
        ))
    }

    fn viscosity_dual(&self, _p: Dual, _t: f64) -> FluidResult<Dual> {
        Err(FluidError::unsupported(
            "this fluid model has no dual-number viscosity",
        ))
    }

    // ---- Phase / saturation API (trivial or failing for analytic models) ----

    fn saturation_temperature(&self, p: f64) -> FluidResult<f64>;
    fn h_sat_liquid(&self, p: f64) -> FluidResult<f64>;
    fn h_sat_vapor(&self, p: f64) -> FluidResult<f64>;
    fn rho_sat_liquid(&self, p: f64) -> FluidResult<f64>;
    fn rho_sat_vapor(&self, p: f64) -> FluidResult<f64>;
    fn critical_pressure(&self) -> f64;
    fn critical_temperature(&self) -> f64;
    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState>;
    fn enthalpy_pt(&self, p: f64, t: f64) -> FluidResult<f64>;
    fn enthalpy_pq(&self, p: f64, quality: f64) -> FluidResult<f64>;
    fn internal_energy_ph(&self, p: f64, h: f64) -> FluidResult<f64>;
    fn enthalpy_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64>;

    /// True when [`derivatives_ph`](Self::derivatives_ph) is implemented.  A
    /// model without it degrades the coupled-h Newton system to its
    /// finite-difference Jacobian.
    fn supports_derivatives_ph(&self) -> bool {
        false
    }

    /// Analytic partials of `state_ph` at `(P, h)`, used by the coupled-h
    /// Newton system's dual-number Jacobian.  Closed-form for the analytic
    /// models; EOS first-partial-derivative / saturation algebra for a real
    /// fluid.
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

    // ---- Reporting-only properties (never on the solver hot path) ----
    //
    // Defined only for models that carry the underlying physics.  A model that
    // omits one simply does not publish that channel
    // (`core/results/derivedProperties`) rather than reporting a made-up
    // number: absolute entropy needs a reference state that the analytic
    // models do not define, and sound speed / conductivity are not part of the
    // incompressible or constant-property closures.

    /// Absolute specific entropy s(P,T) [J/(kg·K)].
    fn entropy(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported("this fluid model has no entropy"))
    }

    /// Isentropic speed of sound a(P,T) \[m/s\].
    fn speed_of_sound(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "this fluid model has no speed of sound",
        ))
    }

    /// Thermal conductivity k(P,T) [W/(m·K)].
    fn thermal_conductivity(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Err(FluidError::unsupported(
            "this fluid model has no thermal conductivity",
        ))
    }

    /// The EOS-only API, `Some` exactly for EOS-backed models (the
    /// `instanceof RealFluid` sites of the TypeScript solver).
    fn as_real(&self) -> Option<&dyn RealFluidApi> {
        None
    }

    /// Concrete-type access for the few sites that rebuild or inspect an
    /// analytic model (`downcast_ref::<IdealGas>()`).
    fn as_any(&self) -> &dyn Any;
}

/// The EOS-only fluid API (everything on `RealFluid` that is not part of
/// [`FluidModel`]).  See the module docs for the TypeScript mapping.
pub trait RealFluidApi: FluidModel {
    /// Canonical CoolProp/HEOS fluid name (`fluidName`).
    fn fluid_name(&self) -> &str;

    /// Saturation pressure at `T` \[Pa\] (`saturationPressure`).
    fn saturation_pressure(&self, t: f64) -> FluidResult<f64>;

    /// Saturation bundle at `P` (`saturationProperties` = `getSatProps`).
    /// Fails at and above the critical pressure.
    fn saturation_properties(&self, p: f64) -> FluidResult<SatProps>;

    /// Saturated-liquid surface tension σ(P) [N/m].  Needed by Weber-number
    /// based boiling correlations (e.g. the Darr–Hartwig rewet temperature).
    fn surface_tension(&self, p: f64) -> FluidResult<f64>;

    /// Single-update PT-path transport bundle for SUPERHEATED-VAPOUR lookups:
    /// `T` must be outside the two-phase dome (callers in the boiling
    /// correlations clamp `T ≥ T_sat + margin`).  `k` falls back to 0 where a
    /// conductivity model is missing.
    fn transport_props_pt(&self, p: f64, t: f64) -> FluidResult<TransportProps>;

    /// Bulk reporting properties at `(P, h)`, valid everywhere including the
    /// dome (the flash is `(P, h)`).  Infallible: failure yields the empty
    /// bundle.
    fn reporting_properties_ph(&self, p: f64, h: f64) -> ReportingPropertiesPH;

    /// Valid P/h/T box of this fluid (`getFluidLimits`).
    fn limits(&self) -> FluidLimits;

    /// Clamp `(P, h)` into the valid box, including the compressed-liquid
    /// enthalpy floor (`clampToValidPH`).
    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64);

    /// Clamp `(P, T)` into the valid box (`clampToValidPT`).
    fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64);

    /// Direct, uncached `PropsSI(output, "P", p, "HMASS", h, fluid)`.  Like
    /// `PropsSI` it never fails: a rejected state yields `+∞`.  Used by the
    /// `propsSI` rung of the `safe_state_ph` cascade.  The default (a backend
    /// with no direct EOS access) always reports failure.
    fn props_si_ph(&self, _output: PropsSiOutput, _p: f64, _h: f64) -> f64 {
        f64::INFINITY
    }

    /// Direct, uncached `PropsSI(output, "P", p, "Q", q, fluid)`; `+∞` on
    /// failure (see [`props_si_ph`](Self::props_si_ph)).
    fn props_si_pq(&self, _output: PropsSiOutput, _p: f64, _q: f64) -> f64 {
        f64::INFINITY
    }

    /// `(P, h)` state read from a brand-new EOS state (the `freshFactory`
    /// rung of the `safe_state_ph` cascade, for a cached state an
    /// unrecoverable EOS abort may have corrupted).  The default (no EOS
    /// state to refresh) fails.
    fn fresh_state_ph(&self, _p: f64, _h: f64) -> FluidResult<PHState> {
        Err(FluidError::unsupported(
            "this fluid model has no fresh-state (P,h) flash",
        ))
    }
}

/// Output keys of the direct `PropsSI`-style queries
/// ([`RealFluidApi::props_si_ph`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropsSiOutput {
    /// `"T"` — temperature \[K\].
    T,
    /// `"Dmass"` — mass density [kg/m³].
    Dmass,
    /// `"Q"` — vapour quality.
    Q,
    /// `"HMASS"` — mass enthalpy \[J/kg\].
    Hmass,
    /// `"V"` — dynamic viscosity [Pa·s].
    Viscosity,
    /// `"CONDUCTIVITY"` — thermal conductivity [W/(m·K)].
    Conductivity,
    /// `"Cpmass"` — isobaric specific heat [J/(kg·K)].
    Cpmass,
}

/// EOS-agnostic P–h clamp (`clampToValidPHFor`): real fluids get their
/// tabulated valid box, the analytic models are defined everywhere and pass
/// through unclamped.
pub fn clamp_to_valid_ph(fluid: &dyn FluidModel, p: f64, h: f64) -> (f64, f64) {
    match fluid.as_real() {
        Some(r) => r.clamp_to_valid_ph(p, h),
        None => (p, h),
    }
}

/// EOS-agnostic P–T clamp; analytic models pass through unclamped.
pub fn clamp_to_valid_pt(fluid: &dyn FluidModel, p: f64, t: f64) -> (f64, f64) {
    match fluid.as_real() {
        Some(r) => r.clamp_to_valid_pt(p, t),
        None => (p, t),
    }
}

fn number_param(params: Option<&IndexMap<String, FluidParamValue>>, key: &str) -> Option<f64> {
    params?.get(key)?.as_number()
}

/// Construct the fluid model for a schema `fluid.model` (`createFluidModel`).
///
/// Missing numeric parameters take the TypeScript defaults.  `realFluid`
/// builds a [`RealFluid`] on `openflume-heos` (the fluid name is validated
/// against the catalogue, as `new RealFluid` does).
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
            create_real_fluid(&name)
        }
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

fn create_real_fluid(name: &str) -> FluidResult<Arc<dyn FluidModel>> {
    Ok(Arc::new(RealFluid::new(name)?))
}
