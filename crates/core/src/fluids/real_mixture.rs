//! Real-fluid mixtures: Dalton's law at partial density over HEOS components.
//!
//! The mixture's Helmholtz energy per unit mass is
//!
//! ```text
//!   a(T, ρ, Y) = Σ_k Y_k · a_k(T, ρ_k),   ρ_k = Y_k ρ
//! ```
//!
//! with `a_k` the full Helmholtz function of component `k` from
//! `openflume-heos`: each component fills the whole volume at its own partial
//! density and the mixture temperature, and the components do not interact.
//! Every property follows from that one function, so the model is
//! thermodynamically consistent and exact in the ideal-gas limit and in each
//! pure-component limit:
//!
//! * `p = Σ p_k(ρ_k, T)`, `h = Σ Y_k h_k`, `u = Σ Y_k u_k`, `s = Σ Y_k s_k`.
//!   The ideal entropy of mixing `−R Σ x ln x` is inside `s_k` at partial
//!   density.
//! * `c_v = Σ Y_k c_v,k`, `(∂p/∂T)_ρ = Σ (∂p_k/∂T)_ρk`,
//!   `(∂p/∂ρ)_T = Σ Y_k (∂p_k/∂ρ_k)_T`; the h, u and s partials follow from
//!   the Maxwell relations of the one Helmholtz function.
//! * A condensable component whose `(ρ_k, T)` lies inside its saturation dome
//!   is a two-phase HEOS state with `p_k = p_sat,k(T)`: its vapor is capped at
//!   the saturation partial pressure, and the excess is condensate (fog,
//!   quality `q_k < 1`) in phase equilibrium with it.
//!
//! The cross interaction is absent: at low density the model implies
//! `B_12 = 0` in `Z = 1 + ρ Σ x_i x_j B_ij`.  The vapor-pressure enhancement
//! of a condensable in a compressed gas and the solubility of the gas in the
//! condensate are mixture-EOS effects and are not represented.
//!
//! Components are always evaluated on HEOS: the tabular backend is a `(P, h)`
//! table and cannot answer the `(ρ_k, T)` states this model needs.  A pure
//! node of the same fluid on the tabular backend therefore differs from the
//! component inside a mixture by the table's interpolation error, about 1e-7
//! relative (`docs/dev/tabular-backend.md`).
//!
//! # API
//!
//! * [`DaltonMixture`] evaluates states from `(ρ, T, Y)`
//!   ([`DaltonMixture::state_rho_t`]) and flashes `(P, h, Y)`, `(P, u, Y)`,
//!   `(P, s, Y)` and `(P, T, Y)` to it.  A [`MixtureState`] carries the
//!   `(ρ, T)` partials, the unconstrained mass-fraction partials and the
//!   implicit-function partials of the `(P, h, Y)` flash
//!   ([`MixturePhPartials`]); [`DaltonMixture::state_ph_scalar`] returns
//!   `ρ`, `T` and `u` in any [`Scalar`] with those exact derivatives.
//! * [`MixtureAtComposition`] is a [`FluidModel`] at a frozen composition,
//!   for the components that read their upstream state through a
//!   `&dyn FluidModel`.
//! * Transport: Wilke's rule for viscosity, Wassiljewa's form with the
//!   Mason–Saxena coefficients for thermal conductivity, both on the
//!   component values at `(ρ_k, T)` ([`DaltonMixture::transport`]).

use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use openflume_heos::{Fluid, HeosState, InputPair, Param, Phase};

use super::real_fluid::{LruMap, key_bits};
use super::{
    FluidCapabilities, FluidError, FluidLimits, FluidMetadata, FluidModel, FluidPhase, FluidResult,
    PHDerivatives, PHState, PSState, PTState, PropertyBackend, ReportingPropertiesPH,
    ReportingProperty, TransportProps, canonicalize_fluid_name, fluid_has_conductivity_model,
    fluid_has_viscosity_model,
};
use crate::js_compat::{js_clamp, js_max, js_min};
use crate::scalar::Scalar;

/// How the components of a `realMixture` combine.  A closed set: the
/// persisted and user-facing strings are [`MixingRule::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MixingRule {
    /// Dalton's law at partial density, `a = Σ Y_k a_k(T, Y_k ρ)`.
    Dalton,
}

impl MixingRule {
    pub const ALL: &'static [MixingRule] = &[MixingRule::Dalton];

    /// The persisted string.
    pub fn as_str(self) -> &'static str {
        match self {
            MixingRule::Dalton => "dalton",
        }
    }

    /// Parse a persisted value; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|r| r.as_str() == s)
    }
}

/// The thermodynamic variable a flash holds fixed besides the pressure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MixtureFlashInput {
    /// Specific enthalpy \[J/kg\].
    Enthalpy,
    /// Specific internal energy \[J/kg\].
    InternalEnergy,
    /// Specific entropy [J/(kg·K)].
    Entropy,
    /// Temperature \[K\].
    Temperature,
}

impl MixtureFlashInput {
    pub const ALL: &'static [MixtureFlashInput] = &[
        MixtureFlashInput::Enthalpy,
        MixtureFlashInput::InternalEnergy,
        MixtureFlashInput::Entropy,
        MixtureFlashInput::Temperature,
    ];

    /// The input pair as it appears in messages.
    pub fn as_str(self) -> &'static str {
        match self {
            MixtureFlashInput::Enthalpy => "(P, h)",
            MixtureFlashInput::InternalEnergy => "(P, u)",
            MixtureFlashInput::Entropy => "(P, s)",
            MixtureFlashInput::Temperature => "(P, T)",
        }
    }
}

/// Failure to build or evaluate a [`DaltonMixture`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum MixtureError {
    #[error("a mixture needs at least one component")]
    NoComponents,
    #[error("mixture component \"{0}\" is listed twice")]
    DuplicateComponent(String),
    #[error("mixture component \"{0}\" is not a CoolProp HEOS fluid")]
    UnknownComponent(String),
    #[error("expected {expected} mass fractions, one per component, got {got}")]
    CompositionLength { expected: usize, got: usize },
    #[error("mass fraction of \"{component}\" is {value}; it must be finite and not negative")]
    InvalidMassFraction { component: String, value: f64 },
    #[error("every mass fraction is zero")]
    EmptyComposition,
    #[error(
        "partial pressure of \"{component}\" is {value} Pa; it must be finite and not negative"
    )]
    InvalidPartialPressure { component: String, value: f64 },
    #[error("mixture state needs a finite positive {what}, got {value}")]
    InvalidInput { what: &'static str, value: f64 },
    #[error("\"{component}\" at partial density {rho} kg/m³ and {t} K: {message}")]
    Component {
        component: String,
        rho: f64,
        t: f64,
        message: String,
    },
    #[error(
        "mixture {} flash did not converge in {iterations} iterations (P = {p} Pa, target {target})",
        input.as_str()
    )]
    FlashNotConverged {
        input: MixtureFlashInput,
        iterations: usize,
        p: f64,
        target: f64,
    },
    #[error(
        "mixture {} flash has a singular Jacobian at ρ = {rho} kg/m³, T = {t} K",
        input.as_str()
    )]
    SingularJacobian {
        input: MixtureFlashInput,
        rho: f64,
        t: f64,
    },
    #[error("mixture has no {0} at this state")]
    Undefined(&'static str),
}

/// One component of a [`DaltonMixture`].
#[derive(Debug)]
struct Component {
    name: &'static str,
    fluid: Arc<Fluid>,
    /// Specific gas constant R/M [J/(kg·K)], with the molar gas constant of
    /// the component's own EOS.
    r: f64,
    molar_mass: f64,
    t_min: f64,
    t_max: f64,
    /// Density at which an absent component's ideal-gas limit is read
    /// [kg/m³]: 1e-12 of its critical density, where the residual Helmholtz
    /// terms are of that relative size (HEOS refuses ρ = 0 itself).
    probe_rho: f64,
    has_viscosity: bool,
    has_conductivity: bool,
    /// The component's lowest valid pressure \[Pa\], read on first use
    /// ([`Component::p_min`]).
    p_min: OnceLock<f64>,
    pool: Mutex<Vec<HeosState>>,
}

/// States kept per component for reuse; see `real_fluid/pool.rs`.
const POOL_CAPACITY: usize = 32;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Pooled<'a> {
    owner: &'a Component,
    state: Option<HeosState>,
}

impl Pooled<'_> {
    fn get(&mut self) -> &mut HeosState {
        self.state.as_mut().expect("state present until drop")
    }
}

impl Drop for Pooled<'_> {
    fn drop(&mut self) {
        if let Some(s) = self.state.take() {
            let mut free = lock(&self.owner.pool);
            if free.len() < POOL_CAPACITY {
                free.push(s);
            }
        }
    }
}

/// One single-phase HEOS read at `(ρ, T)`.
#[derive(Debug, Clone, Copy)]
struct PhaseRead {
    rho: f64,
    p: f64,
    h: f64,
    cv: f64,
    p_t: f64,
    p_rho: f64,
    mu: Option<f64>,
    k: Option<f64>,
}

impl PhaseRead {
    /// (∂h/∂T)_ρ = c_v + (∂p/∂T)_ρ/ρ (from dh = T ds + dp/ρ).
    fn h_t(&self) -> f64 {
        self.cv + self.p_t / self.rho
    }
    /// (∂h/∂ρ)_T = ((∂p/∂ρ)_T − T (∂p/∂T)_ρ/ρ)/ρ, with the Maxwell relation
    /// (∂s/∂ρ)_T = −(∂p/∂T)_ρ/ρ².
    fn h_rho(&self, t: f64) -> f64 {
        (self.p_rho - t * self.p_t / self.rho) / self.rho
    }
}

impl Component {
    fn new(input: &str) -> Result<Self, MixtureError> {
        let name = canonicalize_fluid_name(input)
            .ok_or_else(|| MixtureError::UnknownComponent(input.to_string()))?;
        let fluid = Fluid::by_name(name).map_err(|e| MixtureError::Component {
            component: name.to_string(),
            rho: f64::NAN,
            t: f64::NAN,
            message: e.to_string(),
        })?;
        let molar_mass = fluid.molar_mass();
        Ok(Component {
            name,
            r: fluid.gas_constant() / molar_mass,
            molar_mass,
            t_min: fluid.t_min(),
            t_max: fluid.t_max(),
            probe_rho: 1e-12 * fluid.rhomass_critical(),
            has_viscosity: fluid_has_viscosity_model(name),
            has_conductivity: fluid_has_conductivity_model(name),
            fluid,
            p_min: OnceLock::new(),
            pool: Mutex::new(Vec::new()),
        })
    }

    fn take(&self) -> Pooled<'_> {
        let state = lock(&self.pool)
            .pop()
            .unwrap_or_else(|| HeosState::new(self.fluid.clone()));
        Pooled {
            owner: self,
            state: Some(state),
        }
    }

    fn err(&self, rho: f64, t: f64, e: impl std::fmt::Display) -> MixtureError {
        MixtureError::Component {
            component: self.name.to_string(),
            rho,
            t,
            message: e.to_string(),
        }
    }

    /// Flash `pair` on a pooled state.  A failed update replaces the state,
    /// so it cannot leak into a later call (see `real_fluid/eos_state.rs`).
    fn update(
        &self,
        st: &mut Pooled<'_>,
        pair: InputPair,
        v1: f64,
        t: f64,
        rho_for_msg: f64,
    ) -> Result<(), MixtureError> {
        if let Err(e) = st.get().update(pair, v1, t) {
            st.state = Some(HeosState::new(self.fluid.clone()));
            return Err(self.err(rho_for_msg, t, e));
        }
        Ok(())
    }

    fn read_single(
        &self,
        s: &mut HeosState,
        transport: bool,
        t: f64,
    ) -> Result<PhaseRead, MixtureError> {
        let rho = s.rhomass();
        let e = |e: openflume_heos::HeosError| self.err(rho, t, e);
        let mu = if transport && self.has_viscosity {
            Some(s.viscosity().map_err(e)?)
        } else {
            None
        };
        // A conductivity read can fail where its correlation is undefined
        // (Helium near 5–6 K answers NaN); the mixture then has no k, as a
        // pure real fluid does.
        let k = if transport && self.has_conductivity {
            s.conductivity().ok().filter(|v| v.is_finite())
        } else {
            None
        };
        Ok(PhaseRead {
            rho,
            p: s.p(),
            h: s.hmass().map_err(e)?,
            cv: s.cvmass().map_err(e)?,
            p_t: s
                .first_partial_deriv(Param::P, Param::T, Param::Dmass)
                .map_err(e)?,
            p_rho: s
                .first_partial_deriv(Param::P, Param::Dmass, Param::T)
                .map_err(e)?,
            mu,
            k,
        })
    }

    /// The component alone at `(ρ_k, T)`.
    fn state(&self, rho: f64, t: f64, transport: bool) -> Result<ComponentState, MixtureError> {
        let mut st = self.take();
        self.update(&mut st, InputPair::DmassT, rho, t, rho)?;
        let s = st.get();
        let e = |e: openflume_heos::HeosError| self.err(rho, t, e);
        if s.phase() != Phase::TwoPhase {
            let ph = pc_phase(s.phase());
            let r = self.read_single(s, transport, t)?;
            let u = s.umass().map_err(e)?;
            let entropy = s.smass().map_err(e)?;
            return Ok(ComponentState {
                rho,
                p: r.p,
                h: r.h,
                u,
                s: entropy,
                cv: r.cv,
                dp_dt: r.p_t,
                dp_drho: r.p_rho,
                dh_dt: r.h_t(),
                dh_drho: r.h_rho(t),
                quality: None,
                phase: ph,
                mu: r.mu,
                k: r.k,
            });
        }
        // Inside the dome: p, h, u and s are HEOS's own two-phase values;
        // the (ρ, T) partials come from the saturated phases.
        let q = s.q();
        let p = s.p();
        let h = s.hmass().map_err(e)?;
        let u = s.umass().map_err(e)?;
        let entropy = s.smass().map_err(e)?;
        let (rl, rv) = (s.saturated_liquid_rhomolar(), s.saturated_vapor_rhomolar());
        self.update(&mut st, InputPair::DmolarT, rl, t, rho)?;
        let f = self.read_single(st.get(), transport, t)?;
        self.update(&mut st, InputPair::DmolarT, rv, t, rho)?;
        let g = self.read_single(st.get(), transport, t)?;
        let d = dome_partials(rho, t, &f, &g);
        // Viscosity and conductivity of the fog: the McAdams mixture the pure
        // real fluid uses in its dome (`real_fluid::dome_ph`), on the
        // component's own quality.
        let mcadams = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(lf), Some(lg)) if lf > 0.0 && lg > 0.0 => Some(1.0 / (q / lg + (1.0 - q) / lf)),
            _ => None,
        };
        Ok(ComponentState {
            rho,
            p,
            h,
            u,
            s: entropy,
            cv: d.dh_dt - d.dp_dt / rho,
            dp_dt: d.dp_dt,
            dp_drho: 0.0,
            dh_dt: d.dh_dt,
            dh_drho: d.dh_drho,
            quality: Some(q),
            phase: FluidPhase::TwoPhase,
            mu: mcadams(f.mu, g.mu),
            k: mcadams(f.k, g.k),
        })
    }

    /// The lowest valid pressure of the component alone \[Pa\]: its
    /// saturated-liquid pressure at the triple-point temperature, at least
    /// 1 Pa, as the pure real fluid's box (`clamp::compute_fluid_limits`);
    /// 1 Pa when HEOS cannot evaluate it.
    fn p_min(&self) -> f64 {
        *self.p_min.get_or_init(|| {
            let mut st = self.take();
            let t = self.fluid.t_triple();
            let p = if t.is_finite() && t > 0.0 && st.get().update(InputPair::QT, 0.0, t).is_ok() {
                st.get().p()
            } else {
                f64::INFINITY
            };
            if p.is_finite() && p > 0.0 {
                js_max(1.0, p)
            } else {
                1.0
            }
        })
    }

    /// The ideal-gas limit `ρ_k → 0` of an absent component: `h_k(0, T)`,
    /// `u_k(0, T)` and `(∂p_k/∂ρ_k)_T = R_k T`, read at [`Self::probe_rho`].
    fn ideal_limit(&self, t: f64) -> Result<(f64, f64, f64), MixtureError> {
        let mut st = self.take();
        self.update(
            &mut st,
            InputPair::DmassT,
            self.probe_rho,
            t,
            self.probe_rho,
        )?;
        let s = st.get();
        let e = |e: openflume_heos::HeosError| self.err(self.probe_rho, t, e);
        let h = s.hmass().map_err(e)?;
        let u = s.umass().map_err(e)?;
        let p_rho = s
            .first_partial_deriv(Param::P, Param::Dmass, Param::T)
            .map_err(e)?;
        Ok((h, u, p_rho))
    }
}

struct DomePartials {
    dp_dt: f64,
    dh_dt: f64,
    dh_drho: f64,
}

/// `(ρ, T)` partials of a two-phase state at mass density `rho`, from its
/// saturated liquid `f` and vapor `g` at `t`.
///
/// With `v = 1/ρ` and the lever rule `x = (v − v_f)/(v_g − v_f)`:
/// `p = p_sat(T)`, so `(∂p/∂ρ)_T = 0` and `(∂p/∂T)_ρ = dp_sat/dT`, from
/// Clapeyron, `(h_g − h_f)/(T (v_g − v_f))`.  `h = h_f + x (h_g − h_f)` gives
/// `(∂h/∂ρ)_T = −(h_g − h_f)/(ρ² (v_g − v_f)) = −T p_sat'/ρ²` and
/// `(∂h/∂T)_ρ = (1 − x) h_f' + x h_g' − (h_g − h_f)((1 − x) v_f' + x v_g')/(v_g − v_f)`,
/// where a prime is the slope along the saturation curve:
/// `ρ_j' = (p_sat' − (∂p/∂T)_ρ,j)/(∂p/∂ρ)_T,j` and
/// `h_j' = (∂h/∂T)_ρ,j + (∂h/∂ρ)_T,j ρ_j'`.
fn dome_partials(rho: f64, t: f64, f: &PhaseRead, g: &PhaseRead) -> DomePartials {
    let (vf, vg) = (1.0 / f.rho, 1.0 / g.rho);
    let dv = vg - vf;
    let dh = g.h - f.h;
    let psat_t = dh / (t * dv);
    let x = (1.0 / rho - vf) / dv;
    let slope = |j: &PhaseRead| {
        let drho = (psat_t - j.p_t) / j.p_rho;
        let dhj = j.h_t() + j.h_rho(t) * drho;
        let dvj = -drho / (j.rho * j.rho);
        (dhj, dvj)
    };
    let (dhf, dvf) = slope(f);
    let (dhg, dvg) = slope(g);
    DomePartials {
        dp_dt: psat_t,
        dh_dt: (1.0 - x) * dhf + x * dhg - dh * ((1.0 - x) * dvf + x * dvg) / dv,
        dh_drho: -t * psat_t / (rho * rho),
    }
}

fn pc_phase(p: Phase) -> FluidPhase {
    match p {
        Phase::Liquid => FluidPhase::Liquid,
        Phase::TwoPhase => FluidPhase::TwoPhase,
        Phase::Gas => FluidPhase::Vapor,
        Phase::Supercritical
        | Phase::SupercriticalGas
        | Phase::SupercriticalLiquid
        | Phase::CriticalPoint
        | Phase::Unknown => FluidPhase::Supercritical,
    }
}

/// One component of a [`MixtureState`], alone at its partial density and the
/// mixture temperature.  Units SI, per unit mass of the component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComponentState {
    /// Partial density `ρ_k = Y_k ρ` [kg/m³].
    pub rho: f64,
    /// Partial pressure \[Pa\]; `p_sat,k(T)` while the component is two-phase.
    pub p: f64,
    pub h: f64,
    pub u: f64,
    pub s: f64,
    pub cv: f64,
    /// (∂p_k/∂T)_ρk \[Pa/K\].
    pub dp_dt: f64,
    /// (∂p_k/∂ρ_k)_T [Pa/(kg/m³)]; 0 inside the dome.
    pub dp_drho: f64,
    /// (∂h_k/∂T)_ρk [J/(kg·K)].
    pub dh_dt: f64,
    /// (∂h_k/∂ρ_k)_T [(J/kg)/(kg/m³)].
    pub dh_drho: f64,
    /// Vapor mass fraction of the component inside its dome (1 − the
    /// condensate fraction); `None` outside it.
    pub quality: Option<f64>,
    pub phase: FluidPhase,
    /// Viscosity [Pa·s] and conductivity [W/(m·K)] at `(ρ_k, T)`, when read
    /// and available.
    pub mu: Option<f64>,
    pub k: Option<f64>,
}

/// Implicit-function partials of the `(P, h, Y)` flash, from the converged
/// Jacobian `J = ∂(p, h)/∂(ρ, T)`:
/// `∂(ρ, T)/∂(P, h) = J⁻¹` and `∂(ρ, T)/∂Y_k = −J⁻¹ ∂(p, h)/∂Y_k`.
///
/// The mass-fraction partials treat every `Y_k` as independent (the Dalton
/// function is defined for any composition vector).  For a solver that
/// carries `Y_1 … Y_{N−1}` with `Y_N = 1 − Σ Y_k`, the column of `Y_k` is
/// `∂/∂Y_k − ∂/∂Y_N`.
#[derive(Debug, Clone, PartialEq)]
pub struct MixturePhPartials {
    /// (∂ρ/∂P)_h,Y [kg/m³/Pa].
    pub drho_dp_h: f64,
    /// (∂ρ/∂h)_P,Y [kg/m³ per J/kg].
    pub drho_dh_p: f64,
    /// (∂T/∂P)_h,Y \[K/Pa\].
    pub dt_dp_h: f64,
    /// (∂T/∂h)_P,Y [K per J/kg].
    pub dt_dh_p: f64,
    /// (∂ρ/∂Y_k)_P,h [kg/m³].
    pub drho_dy: Vec<f64>,
    /// (∂T/∂Y_k)_P,h \[K\].
    pub dt_dy: Vec<f64>,
}

/// A mixture state at `(ρ, T, Y)`.  Units SI, per unit mass of mixture.
#[derive(Debug, Clone, PartialEq)]
pub struct MixtureState {
    pub rho: f64,
    pub t: f64,
    pub p: f64,
    pub h: f64,
    pub u: f64,
    pub s: f64,
    pub cv: f64,
    /// Isobaric specific heat [J/(kg·K)], `c_v + T (∂p/∂T)²/(ρ² (∂p/∂ρ)_T)`;
    /// `None` where `(∂p/∂ρ)_T = 0` (a single present component inside its
    /// dome).
    pub cp: Option<f64>,
    /// Sound speed at frozen composition \[m/s\],
    /// `a² = (∂p/∂ρ)_T + T (∂p/∂T)²/(ρ² c_v)` = `(∂p/∂ρ)_s,Y`; a two-phase
    /// component stays in phase equilibrium along the isentrope.
    pub sound_speed: Option<f64>,
    /// (∂p/∂ρ)_T,Y, (∂p/∂T)_ρ,Y, (∂h/∂ρ)_T,Y, (∂h/∂T)_ρ,Y.
    pub dp_drho: f64,
    pub dp_dt: f64,
    pub dh_drho: f64,
    pub dh_dt: f64,
    /// Unconstrained (∂p/∂Y_k)_ρ,T \[Pa\], (∂h/∂Y_k)_ρ,T and (∂u/∂Y_k)_ρ,T
    /// \[J/kg\].
    pub dp_dy: Vec<f64>,
    pub dh_dy: Vec<f64>,
    pub du_dy: Vec<f64>,
    pub mass_fractions: Vec<f64>,
    pub mole_fractions: Vec<f64>,
    /// One entry per component; `None` for an absent one (`Y_k = 0`).
    pub components: Vec<Option<ComponentState>>,
    /// Filled by the `(P, h)` flash.
    pub ph: Option<MixturePhPartials>,
}

impl MixtureState {
    /// Partial pressures \[Pa\], 0 for an absent component.
    pub fn partial_pressures(&self) -> Vec<f64> {
        self.components
            .iter()
            .map(|c| c.as_ref().map_or(0.0, |c| c.p))
            .collect()
    }

    /// Condensate mass fraction `1 − q_k` of each component inside its dome;
    /// `None` outside it or when absent.
    pub fn condensate_fractions(&self) -> Vec<Option<f64>> {
        self.components
            .iter()
            .map(|c| c.and_then(|c| c.quality).map(|q| 1.0 - q))
            .collect()
    }

    /// Whether a present component lies inside its saturation dome
    /// (`0 < q_k < 1`): its condensate is in phase equilibrium with its
    /// vapor, so the mixture is two-phase although [`Self::phase`] reports
    /// a gas carrying fog as vapor.
    pub fn has_two_phase_component(&self) -> bool {
        self.components
            .iter()
            .flatten()
            .any(|c| matches!(c.quality, Some(q) if q > 0.0 && q < 1.0))
    }

    /// (∂u/∂ρ)_T,Y = (p − T (∂p/∂T)_ρ)/ρ².
    pub fn du_drho(&self) -> f64 {
        (self.p - self.t * self.dp_dt) / (self.rho * self.rho)
    }

    /// (∂s/∂ρ)_T,Y = −(∂p/∂T)_ρ/ρ² (Maxwell).
    pub fn ds_drho(&self) -> f64 {
        -self.dp_dt / (self.rho * self.rho)
    }

    /// The phase reported to a [`FluidModel`] caller: liquid or
    /// supercritical when every present component is, vapor otherwise (a
    /// gas mixture, possibly carrying fog).
    pub fn phase(&self) -> FluidPhase {
        let mut present = self.components.iter().flatten().map(|c| c.phase);
        let first = present.next().unwrap_or(FluidPhase::Vapor);
        let uniform = present.all(|p| p == first);
        match first {
            FluidPhase::Liquid | FluidPhase::Supercritical if uniform => first,
            _ => FluidPhase::Vapor,
        }
    }

    fn flash_value(&self, input: MixtureFlashInput) -> f64 {
        match input {
            MixtureFlashInput::Enthalpy => self.h,
            MixtureFlashInput::InternalEnergy => self.u,
            MixtureFlashInput::Entropy => self.s,
            MixtureFlashInput::Temperature => self.t,
        }
    }

    /// (∂e/∂ρ, ∂e/∂T) at constant Y for the flash variable `e`.
    fn flash_partials(&self, input: MixtureFlashInput) -> (f64, f64) {
        match input {
            MixtureFlashInput::Enthalpy => (self.dh_drho, self.dh_dt),
            MixtureFlashInput::InternalEnergy => (self.du_drho(), self.cv),
            MixtureFlashInput::Entropy => (self.ds_drho(), self.cv / self.t),
            MixtureFlashInput::Temperature => (0.0, 1.0),
        }
    }
}

/// Viscosity and thermal conductivity of a mixture state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixtureTransport {
    /// [Pa·s]; `None` when a present component has no viscosity model.
    pub mu: Option<f64>,
    /// [W/(m·K)]; `None` when a present component has no conductivity value.
    pub k: Option<f64>,
}

/// `ρ`, `T` and `u` of a `(P, h, Y)` flash in the evaluation scalar
/// ([`DaltonMixture::state_ph_scalar`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixturePhScalar<S> {
    pub rho: S,
    pub t: S,
    pub u: S,
}

/// A real-fluid mixture by Dalton's law at partial density (module docs).
#[derive(Debug)]
pub struct DaltonMixture {
    components: Vec<Component>,
}

/// Newton iterations allowed per flash.  On the states of
/// `tests/real_mixture.rs` a flash takes 2–12 from the default seed and 2
/// from a nearby guess; the cap only bounds a failing one.
const MAX_FLASH_ITERATIONS: usize = 100;
/// Converged when the second residual is below this fraction of its scale
/// and the pressure residual below this fraction of P times
/// `max(1, ρ (∂p/∂ρ)_T / P)`, so that it implies ρ to this fraction: about
/// 500 ulps, above the rounding floor of a sum of a few HEOS terms, far
/// below any solver tolerance.
const FLASH_TOLERANCE: f64 = 1e-13;
/// Step caps of the `(ln ρ, T)` Newton: ρ may change by at most e² and T by
/// a quarter of its value per iteration, so an iterate never jumps across a
/// dome or out of the EOS range in one step.
const MAX_LN_RHO_STEP: f64 = 2.0;
const MAX_REL_T_STEP: f64 = 0.25;
/// Upper temperature bound of a flash, as a multiple of the lowest component
/// `T_max`: CoolProp's HEOS `(P, h)` flash brackets gas states up to
/// 1.5 `T_max` (`HSU_P_flash`, mirrored in `openflume-heos`).
const T_MAX_FACTOR: f64 = 1.5;
/// Seed temperature of a flash without a caller guess \[K\], clamped into
/// the components' range, and the first temperature of the isobar fallback
/// (`DaltonMixture::isobar_flash`).  It is not a property of the result:
/// the flash converges from it on every state of `tests/real_mixture.rs`,
/// the 25 K He–p-H₂, the 95 K fogged He–O₂ and the subcooled N₂ and N₂O
/// ones included.
const SEED_T: f64 = 300.0;

impl DaltonMixture {
    /// A mixture of the named catalogue fluids (names or aliases), in order.
    pub fn new(components: &[&str]) -> FluidResult<Self> {
        if components.is_empty() {
            return Err(MixtureError::NoComponents.into());
        }
        let mut out: Vec<Component> = Vec::with_capacity(components.len());
        for name in components {
            let c = Component::new(name)?;
            if out.iter().any(|o| o.name == c.name) {
                return Err(MixtureError::DuplicateComponent(c.name.to_string()).into());
            }
            out.push(c);
        }
        Ok(DaltonMixture { components: out })
    }

    /// Number of components.
    pub fn len(&self) -> usize {
        self.components.len()
    }

    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }

    /// Canonical component names, in order.
    pub fn component_names(&self) -> Vec<&'static str> {
        self.components.iter().map(|c| c.name).collect()
    }

    /// Molar masses [kg/mol], in order.
    pub fn molar_masses(&self) -> Vec<f64> {
        self.components.iter().map(|c| c.molar_mass).collect()
    }

    fn check_y(&self, y: &[f64]) -> Result<(), MixtureError> {
        if y.len() != self.components.len() {
            return Err(MixtureError::CompositionLength {
                expected: self.components.len(),
                got: y.len(),
            });
        }
        for (c, &v) in self.components.iter().zip(y) {
            if !v.is_finite() || v < 0.0 {
                return Err(MixtureError::InvalidMassFraction {
                    component: c.name.to_string(),
                    value: v,
                });
            }
        }
        if y.iter().all(|&v| v == 0.0) {
            return Err(MixtureError::EmptyComposition);
        }
        Ok(())
    }

    /// Mole fractions of a composition (normalized by Σ Y_k/M_k).
    pub fn mole_fractions(&self, y: &[f64]) -> FluidResult<Vec<f64>> {
        self.check_y(y)?;
        Ok(self.mole_fractions_unchecked(y))
    }

    fn mole_fractions_unchecked(&self, y: &[f64]) -> Vec<f64> {
        let n: Vec<f64> = self
            .components
            .iter()
            .zip(y)
            .map(|(c, &yk)| yk / c.molar_mass)
            .collect();
        let total: f64 = n.iter().sum();
        n.iter().map(|v| v / total).collect()
    }

    /// Specific gas constant of the composition, Σ Y_k R_k [J/(kg·K)].
    fn r_mix(&self, y: &[f64]) -> f64 {
        self.components.iter().zip(y).map(|(c, &v)| v * c.r).sum()
    }

    /// Temperature range \[K\] in which every present component is
    /// evaluated.
    fn t_range(&self, y: &[f64]) -> (f64, f64) {
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        for (c, &v) in self.components.iter().zip(y) {
            if v > 0.0 {
                lo = js_max(lo, c.t_min);
                hi = js_min(hi, T_MAX_FACTOR * c.t_max);
            }
        }
        (lo, hi)
    }

    /// The mixture at `(ρ, T, Y)`: density [kg/m³], temperature \[K\], mass
    /// fractions in component order.  Absent components (`Y_k = 0`)
    /// contribute nothing to the values; their mass-fraction partials are
    /// read in the ideal-gas limit.  `transport` also reads the component
    /// viscosities and conductivities.
    pub fn state_rho_t(
        &self,
        rho: f64,
        t: f64,
        y: &[f64],
        transport: bool,
    ) -> FluidResult<MixtureState> {
        self.check_y(y)?;
        Ok(self.state_rho_t_checked(rho, t, y, transport)?)
    }

    fn state_rho_t_checked(
        &self,
        rho: f64,
        t: f64,
        y: &[f64],
        transport: bool,
    ) -> Result<MixtureState, MixtureError> {
        for (what, v) in [("density", rho), ("temperature", t)] {
            if !v.is_finite() || v <= 0.0 {
                return Err(MixtureError::InvalidInput { what, value: v });
            }
        }
        let n = self.components.len();
        let mut st = MixtureState {
            rho,
            t,
            p: 0.0,
            h: 0.0,
            u: 0.0,
            s: 0.0,
            cv: 0.0,
            cp: None,
            sound_speed: None,
            dp_drho: 0.0,
            dp_dt: 0.0,
            dh_drho: 0.0,
            dh_dt: 0.0,
            dp_dy: Vec::with_capacity(n),
            dh_dy: Vec::with_capacity(n),
            du_dy: Vec::with_capacity(n),
            mass_fractions: y.to_vec(),
            mole_fractions: self.mole_fractions_unchecked(y),
            components: Vec::with_capacity(n),
            ph: None,
        };
        for (c, &yk) in self.components.iter().zip(y) {
            if yk == 0.0 {
                let (h0, u0, p_rho0) = c.ideal_limit(t)?;
                st.dp_dy.push(rho * p_rho0);
                st.dh_dy.push(h0);
                st.du_dy.push(u0);
                st.components.push(None);
                continue;
            }
            let rk = yk * rho;
            let cs = c.state(rk, t, transport)?;
            st.p += cs.p;
            st.h += yk * cs.h;
            st.u += yk * cs.u;
            st.s += yk * cs.s;
            st.cv += yk * cs.cv;
            st.dp_dt += cs.dp_dt;
            st.dp_drho += yk * cs.dp_drho;
            st.dh_dt += yk * cs.dh_dt;
            st.dh_drho += yk * yk * cs.dh_drho;
            // d(Y_k φ_k(Y_k ρ))/dY_k = φ_k + ρ_k φ_k' for φ = h, u;
            // (∂u_k/∂ρ_k)_T = (p_k − T (∂p_k/∂T))/ρ_k².
            let du_drho = (cs.p - t * cs.dp_dt) / (rk * rk);
            st.dp_dy.push(rho * cs.dp_drho);
            st.dh_dy.push(cs.h + rk * cs.dh_drho);
            st.du_dy.push(cs.u + rk * du_drho);
            st.components.push(Some(cs));
        }
        let tp2 = t * st.dp_dt * st.dp_dt / (rho * rho);
        if st.dp_drho > 0.0 {
            st.cp = Some(st.cv + tp2 / st.dp_drho);
        }
        let a2 = st.dp_drho + tp2 / st.cv;
        if a2.is_finite() && a2 > 0.0 {
            st.sound_speed = Some(a2.sqrt());
        }
        Ok(st)
    }

    /// Mixture viscosity and conductivity of a state evaluated with
    /// `transport = true`.
    ///
    /// Viscosity by Wilke's rule, `μ = Σ_i x_i μ_i / Σ_j x_j Φ_ij` with
    /// `Φ_ij = [1 + (μ_i/μ_j)^½ (M_j/M_i)^¼]² / [8 (1 + M_i/M_j)]^½`
    /// (Wilke, J. Chem. Phys. 18:517, 1950).  Conductivity in Wassiljewa's
    /// form, `k = Σ_i x_i k_i / Σ_j x_j A_ij`, with Mason and Saxena's
    /// coefficients `A_ij = 1.065 Φ_ij` for `i ≠ j` and `A_ii = 1`, the
    /// translational-conductivity ratio taken from the viscosities (Mason &
    /// Saxena, Phys. Fluids 1:361, 1958).  Both are dilute-gas kinetic-theory
    /// rules; here they combine the components' full (dense-fluid) values at
    /// `(ρ_k, T)`, so the pure-component limit is exact.
    pub fn transport(&self, st: &MixtureState) -> MixtureTransport {
        let present: Vec<(f64, f64, &ComponentState)> = self
            .components
            .iter()
            .zip(&st.mole_fractions)
            .zip(&st.components)
            .filter_map(|((c, &x), cs)| cs.as_ref().map(|cs| (x, c.molar_mass, cs)))
            .collect();
        let mus: Option<Vec<f64>> = present.iter().map(|(_, _, c)| c.mu).collect();
        let Some(mus) = mus else {
            return MixtureTransport { mu: None, k: None };
        };
        let phi = |i: usize, j: usize| {
            if i == j {
                return 1.0;
            }
            let (mi, mj) = (present[i].1, present[j].1);
            let a = 1.0 + (mus[i] / mus[j]).sqrt() * (mj / mi).sqrt().sqrt();
            a * a / (8.0 * (1.0 + mi / mj)).sqrt()
        };
        let combine = |vals: &[f64], cross: f64| {
            let mut total = 0.0;
            for i in 0..present.len() {
                let mut den = 0.0;
                for j in 0..present.len() {
                    let w = if i == j { 1.0 } else { cross * phi(i, j) };
                    den += present[j].0 * w;
                }
                total += present[i].0 * vals[i] / den;
            }
            total
        };
        let mu = combine(&mus, 1.0);
        let ks: Option<Vec<f64>> = present.iter().map(|(_, _, c)| c.k).collect();
        // Mason & Saxena's value of the cross factor for non-polar gases.
        const MASON_SAXENA_EPSILON: f64 = 1.065;
        let k = ks.map(|ks| combine(&ks, MASON_SAXENA_EPSILON));
        MixtureTransport { mu: Some(mu), k }
    }

    /// Flash `(P, e, Y)` to `(ρ, T)` for `e` = h, u or s, by Newton in
    /// `(ln ρ, T)` with a backtracking line search.  `guess = (ρ, T)` seeds
    /// it; without one the seed is the ideal-gas density at 300 K, clamped
    /// into the components' temperature range.  When the Newton from that
    /// seed does not converge, the flash is solved along the isobar
    /// as the root in T of `e(P, T, Y) = target`, whose bracket does not
    /// depend on a seed.
    /// The result depends on the seed only at the level of the convergence
    /// tolerance: pass a seed that is itself deterministic (the previous
    /// iterate of the same solve), never one taken from a shared cache.
    pub fn flash(
        &self,
        p: f64,
        input: MixtureFlashInput,
        target: f64,
        y: &[f64],
        guess: Option<(f64, f64)>,
        transport: bool,
    ) -> FluidResult<MixtureState> {
        self.check_y(y)?;
        if !p.is_finite() || p <= 0.0 {
            return Err(MixtureError::InvalidInput {
                what: "pressure",
                value: p,
            }
            .into());
        }
        if !target.is_finite() {
            return Err(MixtureError::InvalidInput {
                what: "flash target",
                value: target,
            }
            .into());
        }
        if input == MixtureFlashInput::Temperature {
            return self.state_pt_mix(p, target, y, transport);
        }
        let (t_lo, t_hi) = self.t_range(y);
        let seed = match guess {
            Some((r, tt)) if r.is_finite() && r > 0.0 && tt.is_finite() && tt > 0.0 => (r, tt),
            _ => {
                let t0 = js_clamp(SEED_T, t_lo, t_hi);
                (p / (self.r_mix(y) * t0), t0)
            }
        };
        match self.newton_flash(p, input, target, y, seed, transport) {
            Ok(st) => Ok(st),
            Err(_) => self.isobar_flash(p, input, target, y, transport),
        }
    }

    /// Scale of the second flash residual at temperature `t`: `R_mix T` for
    /// energies (at least |target|), `R_mix` for entropy, so both residuals
    /// are relative.
    fn flash_scale(&self, input: MixtureFlashInput, target: f64, y: &[f64], t: f64) -> f64 {
        let r_mix = self.r_mix(y);
        match input {
            MixtureFlashInput::Entropy => r_mix,
            _ => js_max(target.abs(), r_mix * t),
        }
    }

    /// The `(ln ρ, T)` Newton of [`Self::flash`] from `seed = (ρ, T)`.
    fn newton_flash(
        &self,
        p: f64,
        input: MixtureFlashInput,
        target: f64,
        y: &[f64],
        seed: (f64, f64),
        transport: bool,
    ) -> Result<MixtureState, MixtureError> {
        let (t_lo, t_hi) = self.t_range(y);
        let (mut rho, mut t) = seed;
        t = js_clamp(t, t_lo, t_hi);
        let e_scale = self.flash_scale(input, target, y, t);
        let resid = |s: &MixtureState| ((s.p - p) / p, (s.flash_value(input) - target) / e_scale);
        // The pressure residual is met when it implies ρ to FLASH_TOLERANCE
        // relative: |r1| ≤ FLASH_TOLERANCE · max(1, ρ (∂p/∂ρ)_T / P).  In a
        // gas the factor is about 1; in a liquid far below its bulk modulus
        // (nitrogen at 2 bar and 70 K: about 5e3) one ulp of ρ moves P by
        // more than FLASH_TOLERANCE, which would make the bar unreachable.
        let converged = |s: &MixtureState, r1: f64, r2: f64| {
            r1.abs() <= FLASH_TOLERANCE * js_max(1.0, s.rho * s.dp_drho / p)
                && r2.abs() <= FLASH_TOLERANCE
        };
        let mut st = self.state_rho_t_checked(rho, t, y, transport)?;
        let (mut r1, mut r2) = resid(&st);
        for _ in 0..MAX_FLASH_ITERATIONS {
            if converged(&st, r1, r2) {
                return Ok(self.with_ph_partials(st, input));
            }
            let (e_rho, e_t) = st.flash_partials(input);
            let j11 = rho * st.dp_drho / p;
            let j12 = st.dp_dt / p;
            let j21 = rho * e_rho / e_scale;
            let j22 = e_t / e_scale;
            let det = j11 * j22 - j12 * j21;
            if !det.is_finite() || det == 0.0 {
                return Err(MixtureError::SingularJacobian { input, rho, t });
            }
            let mut dl = -(j22 * r1 - j12 * r2) / det;
            let mut dt = -(-j21 * r1 + j11 * r2) / det;
            let cap = js_max(dl.abs() / MAX_LN_RHO_STEP, dt.abs() / (MAX_REL_T_STEP * t));
            if cap > 1.0 {
                dl /= cap;
                dt /= cap;
            }
            let merit = r1 * r1 + r2 * r2;
            let mut alpha = 1.0;
            let mut accepted = None;
            for _ in 0..40 {
                let tn = js_clamp(t + alpha * dt, t_lo, t_hi);
                let rn = rho * crate::math::exp(alpha * dl);
                if let Ok(sn) = self.state_rho_t_checked(rn, tn, y, transport) {
                    let (a, b) = resid(&sn);
                    // Armijo condition on the squared residual norm.
                    if a * a + b * b <= (1.0 - 1e-4 * alpha) * merit {
                        accepted = Some((rn, tn, sn, a, b));
                        break;
                    }
                }
                alpha *= 0.5;
            }
            let Some((rn, tn, sn, a, b)) = accepted else {
                break;
            };
            (rho, t, st, r1, r2) = (rn, tn, sn, a, b);
        }
        if converged(&st, r1, r2) {
            return Ok(self.with_ph_partials(st, input));
        }
        Err(MixtureError::FlashNotConverged {
            input,
            iterations: MAX_FLASH_ITERATIONS,
            p,
            target,
        })
    }

    /// The flash solved along the isobar: the root in T of
    /// `e(P, T, Y) = target`, each `(P, T)` state from [`Self::state_pt`],
    /// by safeguarded Newton in T inside the bracket of the components'
    /// temperature range, then the `(ln ρ, T)` Newton from the state with
    /// the smallest residual.
    ///
    /// At fixed P and Y, h and s increase with T (`(∂h/∂T)_P = c_p > 0`,
    /// `(∂s/∂T)_P = c_p/T`), and so does u wherever `c_p > P v β`, every
    /// fluid state of the catalogue.  Across the dome of a single present
    /// component e jumps up at T_sat.  The bracket therefore closes on the
    /// one root, wherever the `(ρ, T)` Newton's seed would lie: on the
    /// vapor side of a compressed liquid, its linearization inside the dome
    /// has `(∂p/∂ρ)_T = 0` and cannot see the liquid's pressure rise, so its
    /// steps stall at the bubble point.  At the dome jump the bracket
    /// closes on T_sat, and the final Newton solves the two-phase state.
    fn isobar_flash(
        &self,
        p: f64,
        input: MixtureFlashInput,
        target: f64,
        y: &[f64],
        transport: bool,
    ) -> FluidResult<MixtureState> {
        let (mut lo, mut hi) = self.t_range(y);
        let mut t = js_clamp(SEED_T, lo, hi);
        let mut best: Option<(f64, MixtureState)> = None;
        for _ in 0..MAX_FLASH_ITERATIONS {
            let st = self.state_pt_mix(p, t, y, transport)?;
            let e_scale = self.flash_scale(input, target, y, t);
            let g = (st.flash_value(input) - target) / e_scale;
            let (e_rho, e_t) = st.flash_partials(input);
            // (∂e/∂T)_P = (∂e/∂T)_ρ − (∂e/∂ρ)_T (∂p/∂T)_ρ/(∂p/∂ρ)_T.
            let slope = (st.dp_drho > 0.0)
                .then(|| (e_t - e_rho * st.dp_dt / st.dp_drho) / e_scale)
                .filter(|s| s.is_finite() && *s > 0.0);
            let done = g.abs() <= FLASH_TOLERANCE;
            if g < 0.0 {
                lo = t;
            } else {
                hi = t;
            }
            if best.as_ref().is_none_or(|(b, _)| g.abs() < *b) {
                best = Some((g.abs(), st));
            }
            if done || hi - lo <= 4.0 * f64::EPSILON * hi {
                break;
            }
            t = match slope.map(|s| t - g / s) {
                Some(n) if n > lo && n < hi => n,
                _ => (lo * hi).sqrt(),
            };
        }
        let (_, st) = best.expect("one isobar state was evaluated");
        Ok(self.newton_flash(p, input, target, y, (st.rho, st.t), transport)?)
    }

    fn with_ph_partials(&self, mut st: MixtureState, input: MixtureFlashInput) -> MixtureState {
        if input == MixtureFlashInput::Enthalpy {
            st.ph = ph_partials(&st);
        }
        st
    }

    /// `(P, h, Y)` flash with its implicit-function partials (`st.ph`).
    pub fn state_ph(
        &self,
        p: f64,
        h: f64,
        y: &[f64],
        guess: Option<(f64, f64)>,
        transport: bool,
    ) -> FluidResult<MixtureState> {
        self.flash(p, MixtureFlashInput::Enthalpy, h, y, guess, transport)
    }

    /// `ρ`, `T` and `u` of the `(P, h, Y)` flash in the evaluation scalar:
    /// the values of [`Self::state_ph`] with the derivatives of the
    /// implicit-function partials, `dρ = ρ_P dP + ρ_h dh + Σ ρ_Yk dY_k` and
    /// likewise for T, and `du = dh − dP/ρ + P dρ/ρ²` (u = h − P/ρ).
    pub fn state_ph_scalar<S: Scalar>(
        &self,
        p: S,
        h: S,
        y: &[S],
        guess: Option<(f64, f64)>,
    ) -> FluidResult<MixturePhScalar<S>> {
        let yv: Vec<f64> = y.iter().map(|v| v.value()).collect();
        let st = self.state_ph(p.value(), h.value(), &yv, guess, false)?;
        let d = st.ph.as_ref().expect("the (P, h) flash fills its partials");
        let dp = p - p.value();
        let dh = h - h.value();
        let mut rho = S::constant(st.rho) + dp * d.drho_dp_h + dh * d.drho_dh_p;
        let mut t = S::constant(st.t) + dp * d.dt_dp_h + dh * d.dt_dh_p;
        for (k, yk) in y.iter().enumerate() {
            let dy = *yk - yk.value();
            rho += dy * d.drho_dy[k];
            t += dy * d.dt_dy[k];
        }
        let drho = rho - st.rho;
        let u = S::constant(st.u) + dh - dp * (1.0 / st.rho) + drho * (st.p / (st.rho * st.rho));
        Ok(MixturePhScalar { rho, t, u })
    }

    /// The mixture at `(P, T, Y)`: the density root of Σ p_k(Y_k ρ, T) = P,
    /// by safeguarded Newton in ln ρ inside an expanding bracket.  The
    /// pressure is non-decreasing in ρ, and flat only across the dome of a
    /// single present component, where the root is not unique.
    pub fn state_pt(
        &self,
        p: f64,
        t: f64,
        y: &[f64],
        transport: bool,
    ) -> FluidResult<MixtureState> {
        self.check_y(y)?;
        self.state_pt_mix(p, t, y, transport)
    }

    fn state_pt_mix(
        &self,
        p: f64,
        t: f64,
        y: &[f64],
        transport: bool,
    ) -> FluidResult<MixtureState> {
        for (what, v) in [("pressure", p), ("temperature", t)] {
            if !v.is_finite() || v <= 0.0 {
                return Err(MixtureError::InvalidInput { what, value: v }.into());
            }
        }
        let not_converged = || MixtureError::FlashNotConverged {
            input: MixtureFlashInput::Temperature,
            iterations: MAX_FLASH_ITERATIONS,
            p,
            target: t,
        };
        let eval = |rho: f64| self.state_rho_t_checked(rho, t, y, transport);
        let mut rho = p / (self.r_mix(y) * t);
        let mut st = eval(rho)?;
        // Bracket [lo, hi] in density with p(lo) < P < p(hi).
        let mut lo: Option<(f64, f64)> = None;
        let mut hi: Option<(f64, f64)> = None;
        for _ in 0..MAX_FLASH_ITERATIONS {
            let g = (st.p - p) / p;
            if g.abs() <= FLASH_TOLERANCE {
                return Ok(st);
            }
            if g < 0.0 {
                lo = Some((rho, g));
            } else {
                hi = Some((rho, g));
            }
            let slope = rho * st.dp_drho / p;
            let newton = if slope > 0.0 {
                Some(
                    rho * crate::math::exp(js_clamp(-g / slope, -MAX_LN_RHO_STEP, MAX_LN_RHO_STEP)),
                )
            } else {
                None
            };
            let next = match (lo, hi) {
                (Some((a, _)), Some((b, _))) => {
                    if (b - a).abs() <= 4.0 * f64::EPSILON * b {
                        return Ok(st);
                    }
                    match newton {
                        Some(r) if r > js_min(a, b) && r < js_max(a, b) => r,
                        _ => (a * b).sqrt(),
                    }
                }
                (Some((a, _)), None) => js_max(newton.unwrap_or(a * 4.0), a * 1.0001),
                (None, Some((b, _))) => js_min(newton.unwrap_or(b / 4.0), b / 1.0001),
                (None, None) => unreachable!("one side was just recorded"),
            };
            match eval(next) {
                Ok(s) => {
                    rho = next;
                    st = s;
                }
                Err(e) => {
                    // Above the EOS's density range: the root is below.
                    if hi.is_none() {
                        hi = Some((next, f64::INFINITY));
                        if lo.is_none() {
                            return Err(e.into());
                        }
                        continue;
                    }
                    return Err(e.into());
                }
            }
        }
        Err(not_converged().into())
    }

    /// `(P, u, Y)` flash.
    pub fn state_pu(&self, p: f64, u: f64, y: &[f64]) -> FluidResult<MixtureState> {
        self.flash(p, MixtureFlashInput::InternalEnergy, u, y, None, false)
    }

    /// `(P, s, Y)` flash.
    pub fn state_ps(&self, p: f64, s: f64, y: &[f64]) -> FluidResult<MixtureState> {
        self.flash(p, MixtureFlashInput::Entropy, s, y, None, false)
    }

    /// Density and mass fractions of the mixture whose components have the
    /// partial pressures `pk` \[Pa\] at temperature `t` \[K\] (Dalton's law:
    /// each component alone at `(p_k, T)`, `ρ = Σ ρ_k`, `Y_k = ρ_k/ρ`).  A
    /// partial pressure at or above a component's vapor pressure at `t` is a
    /// compressed liquid or a saturated state and is refused.
    pub fn from_partial_pressures(&self, pk: &[f64], t: f64) -> FluidResult<(f64, Vec<f64>)> {
        if pk.len() != self.components.len() {
            return Err(MixtureError::CompositionLength {
                expected: self.components.len(),
                got: pk.len(),
            }
            .into());
        }
        let mut rhos = Vec::with_capacity(pk.len());
        for (k, (c, &v)) in self.components.iter().zip(pk).enumerate() {
            if !v.is_finite() || v < 0.0 {
                return Err(MixtureError::InvalidPartialPressure {
                    component: c.name.to_string(),
                    value: v,
                }
                .into());
            }
            if v == 0.0 {
                rhos.push(0.0);
                continue;
            }
            let mut unit = vec![0.0; pk.len()];
            unit[k] = 1.0;
            let st = self.state_pt_mix(v, t, &unit, false)?;
            let cs = st.components[k].expect("the unit component is present");
            if matches!(cs.phase, FluidPhase::Liquid | FluidPhase::TwoPhase) {
                return Err(c
                    .err(cs.rho, t, "partial pressure at or above the vapor pressure")
                    .into());
            }
            rhos.push(st.rho);
        }
        let rho: f64 = rhos.iter().sum();
        if rho == 0.0 {
            return Err(MixtureError::EmptyComposition.into());
        }
        Ok((rho, rhos.iter().map(|r| r / rho).collect()))
    }

    /// A [`FluidModel`] of this mixture at the frozen composition `y`.
    pub fn at_composition(self: &Arc<Self>, y: &[f64]) -> FluidResult<MixtureAtComposition> {
        self.check_y(y)?;
        Ok(MixtureAtComposition {
            mixture: self.clone(),
            y: y.to_vec(),
            ph: Mutex::new(LruMap::new(PH_CACHE_CAPACITY)),
        })
    }
}

/// Implicit-function partials of a converged `(P, h)` state; `None` when
/// the Jacobian is singular.
fn ph_partials(st: &MixtureState) -> Option<MixturePhPartials> {
    let det = st.dp_drho * st.dh_dt - st.dp_dt * st.dh_drho;
    if !det.is_finite() || det == 0.0 {
        return None;
    }
    let (drho_dp, dt_dp) = (st.dh_dt / det, -st.dh_drho / det);
    let (drho_dh, dt_dh) = (-st.dp_dt / det, st.dp_drho / det);
    let n = st.dp_dy.len();
    let mut drho_dy = Vec::with_capacity(n);
    let mut dt_dy = Vec::with_capacity(n);
    for k in 0..n {
        let (py, hy) = (st.dp_dy[k], st.dh_dy[k]);
        drho_dy.push(-(drho_dp * py + drho_dh * hy));
        dt_dy.push(-(dt_dp * py + dt_dh * hy));
    }
    Some(MixturePhPartials {
        drho_dp_h: drho_dp,
        drho_dh_p: drho_dh,
        dt_dp_h: dt_dp,
        dt_dh_p: dt_dh,
        drho_dy,
        dt_dy,
    })
}

/// A cached `(P, h)` state of a [`MixtureAtComposition`].
type CachedPh = Arc<(MixtureState, MixtureTransport)>;

/// `(P, h)` states kept per adapter; keyed by the exact doubles.
const PH_CACHE_CAPACITY: usize = 64;

/// A [`DaltonMixture`] at a frozen composition, as a [`FluidModel`].
///
/// Capabilities: an enthalpy state with exact `(P, h)` derivatives
/// (implicit-function partials of the flash); no saturation curve and no
/// two-phase dome of its own (a condensable component's fog is inside the
/// mixture state, reported as vapor); no validity box; no ideal-gas
/// constants, so the constant-γ closures stay out.  `c_p` carries no
/// derivative: [`PHDerivatives::dcp_dp_h`] is `None`, and the provided
/// [`FluidModel::state_ph_dual`] freezes it, as it freezes μ.
#[derive(Debug)]
pub struct MixtureAtComposition {
    mixture: Arc<DaltonMixture>,
    y: Vec<f64>,
    ph: Mutex<LruMap<(u64, u64), CachedPh>>,
}

/// Capabilities of [`MixtureAtComposition`].
pub const MIXTURE_FLUID_CAPABILITIES: FluidCapabilities = FluidCapabilities {
    two_phase: false,
    enthalpy_state: true,
    saturation: false,
    bounded: false,
    derivatives_ph: true,
    dual_pt: false,
};

impl MixtureAtComposition {
    /// The mixture this adapter evaluates.
    pub fn mixture(&self) -> &Arc<DaltonMixture> {
        &self.mixture
    }

    /// The frozen mass fractions, in component order.
    pub fn mass_fractions(&self) -> &[f64] {
        &self.y
    }

    /// The `(P, h)` state and its transport, cached by the exact doubles.
    /// The flash seed is the fixed default, so a cached and a recomputed
    /// state are bit-identical.
    pub fn state_ph_full(&self, p: f64, h: f64) -> FluidResult<CachedPh> {
        let key = (key_bits(p), key_bits(h));
        if let Some(v) = lock(&self.ph).get(&key) {
            return Ok(v);
        }
        let st = self.mixture.state_ph(p, h, &self.y, None, true)?;
        let tr = self.mixture.transport(&st);
        let v = Arc::new((st, tr));
        lock(&self.ph).set(key, v.clone());
        Ok(v)
    }

    fn pt(&self, p: f64, t: f64) -> FluidResult<(MixtureState, MixtureTransport)> {
        let st = self.mixture.state_pt(p, t, &self.y, true)?;
        let tr = self.mixture.transport(&st);
        Ok((st, tr))
    }
}

fn undefined(what: &'static str) -> FluidError {
    MixtureError::Undefined(what).into()
}

impl FluidModel for MixtureAtComposition {
    fn metadata(&self) -> FluidMetadata<'_> {
        FluidMetadata {
            name: None,
            backend: PropertyBackend::Heos,
            critical_pressure: f64::INFINITY,
            critical_temperature: f64::INFINITY,
            ideal_gas: None,
        }
    }

    fn capabilities(&self) -> FluidCapabilities {
        MIXTURE_FLUID_CAPABILITIES
    }

    /// The box the critical-flow searches start from (`isentrope::search_floor`,
    /// the nozzle's exit search): the highest lowest-valid pressure and the
    /// temperature range of the present components, so a single present
    /// component has the pure real fluid's floor.  The mixture is not
    /// [`bounded`](FluidCapabilities::bounded): no `(P, h)` clamp reads it,
    /// and its enthalpy and upper pressure bounds are open.
    fn limits(&self) -> Option<FluidLimits> {
        let mut pmin: f64 = 1.0;
        let (mut tmin, mut tmax) = (f64::NEG_INFINITY, f64::INFINITY);
        for (c, &y) in self.mixture.components.iter().zip(&self.y) {
            if y > 0.0 {
                pmin = js_max(pmin, c.p_min());
                tmin = js_max(tmin, c.t_min);
                tmax = js_min(tmax, c.t_max);
            }
        }
        Some(FluidLimits {
            pmin,
            pmax: f64::INFINITY,
            hmin: f64::NEG_INFINITY,
            hmax: f64::INFINITY,
            tmin,
            tmax,
        })
    }

    fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState> {
        let (st, tr) = self.pt(p, t)?;
        Ok(PTState {
            rho: st.rho,
            h: st.h,
            u: st.u,
            cp: st.cp.ok_or_else(|| undefined("isobaric specific heat"))?,
            cv: st.cv,
            mu: tr.mu.unwrap_or(0.0),
        })
    }

    fn transport_pt(&self, p: f64, t: f64) -> FluidResult<TransportProps> {
        let (st, tr) = self.pt(p, t)?;
        Ok(TransportProps {
            rho: st.rho,
            mu: tr.mu.unwrap_or(0.0),
            cp: st.cp.ok_or_else(|| undefined("isobaric specific heat"))?,
            k: tr.k.unwrap_or(0.0),
        })
    }

    fn reporting_pt(&self, p: f64, t: f64, prop: ReportingProperty) -> FluidResult<f64> {
        let (st, tr) = self.pt(p, t)?;
        match prop {
            ReportingProperty::Entropy => Ok(st.s),
            ReportingProperty::SpeedOfSound => st.sound_speed.ok_or_else(|| prop.unsupported()),
            ReportingProperty::ThermalConductivity => tr.k.ok_or_else(|| prop.unsupported()),
        }
    }

    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let v = self.state_ph_full(p, h)?;
        let (st, tr) = &*v;
        Ok(PHState {
            t: st.t,
            rho: st.rho,
            quality: None,
            mu: tr.mu.unwrap_or(0.0),
            k: tr.k,
            cp: st.cp,
            phase: st.phase(),
        })
    }

    fn internal_energy_ph(&self, p: f64, h: f64) -> FluidResult<f64> {
        Ok(self.state_ph_full(p, h)?.0.u)
    }

    fn derivatives_ph(&self, p: f64, h: f64) -> FluidResult<PHDerivatives> {
        let v = self.state_ph_full(p, h)?;
        let st = &v.0;
        let d = st.ph.as_ref().ok_or_else(|| {
            FluidError::from(MixtureError::SingularJacobian {
                input: MixtureFlashInput::Enthalpy,
                rho: st.rho,
                t: st.t,
            })
        })?;
        Ok(PHDerivatives {
            drho_dp_h: d.drho_dp_h,
            drho_dh_p: d.drho_dh_p,
            dt_dp_h: d.dt_dp_h,
            dt_dh_p: d.dt_dh_p,
            dcp_dp_h: None,
            dcp_dh_p: None,
            phase: st.phase(),
        })
    }

    fn reporting_ph(&self, p: f64, h: f64) -> ReportingPropertiesPH {
        let Ok(v) = self.state_ph_full(p, h) else {
            return ReportingPropertiesPH::default();
        };
        let (st, tr) = &*v;
        ReportingPropertiesPH {
            internal_energy: Some(st.u),
            entropy: Some(st.s),
            specific_heat: st.cp,
            cv: Some(st.cv),
            thermal_conductivity: tr.k,
            speed_of_sound: st.sound_speed,
        }
    }

    fn temperature_from_enthalpy(&self, p: f64, h: f64) -> FluidResult<f64> {
        Ok(self.state_ph_full(p, h)?.0.t)
    }

    fn temperature_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        Ok(self.mixture.state_pu(p, u, &self.y)?.t)
    }

    fn enthalpy_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        Ok(self.mixture.state_pu(p, u, &self.y)?.h)
    }

    fn state_ps(&self, p: f64, s: f64) -> FluidResult<PSState> {
        let st = self.mixture.state_ps(p, s, &self.y)?;
        Ok(PSState {
            t: st.t,
            rho: st.rho,
            h: st.h,
            quality: None,
            speed_of_sound: st.sound_speed,
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
