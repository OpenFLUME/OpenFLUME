//! CoolProp `INCOMP` library liquids as a [`FluidModel`]
//! (`model: "incompCoolant"`).
//!
//! [`IncompCoolant`] adapts `openflume_heos::IncompFluid` — heat-transfer
//! oils and aqueous solutions (glycols, brines, alcohols) whose density,
//! specific heat, viscosity and conductivity are fits in `T` and the
//! concentration `x` — to the solver's state API.
//!
//! # Why an enthalpy-state, bounded model
//!
//! Unlike the constant-property [`IncompressibleLiquid`](super::IncompressibleLiquid),
//! ρ, cp and μ vary with `T` and `h(T, p)` carries the exact `p`-term of a
//! `T`-dependent density, so the model declares `enthalpy_state` (the solver
//! carries `h` and inverts `T(p, h)`) and `bounded`: the fits are valid only
//! on `[min_temperature(p), Tmax]` and at `p ≥ p_sat(T)` where the fluid has
//! a vapour-pressure fit; nothing is extrapolated.  It has no saturation dome
//! (`two_phase = saturation = false`): reaching `p_sat` means the liquid
//! model ends, it does not flash.
//!
//! # Clamps
//!
//! `clamp_to_valid_ph` keeps solver iterates inside the fits: `p` into
//! `[PMIN, PMAX]`, `h` into `[h(p, T_low(p)), h(p, Tmax)]`, and — only for a
//! fluid whose vapour pressure at `Tmax` exceeds `p`, which needs a flash —
//! `p` up to `p_sat(T)`.  Raising `p` there is benign for the property
//! evaluation (ρ and μ do not depend on `p`; `h` moves by `Δp · (∂h/∂p)_T`),
//! and a *converged* state below `p_sat` is reported by
//! `validate::incomp` for the inputs and by the readiness warnings, not
//! hidden: validation rejects boundary and initial states that would boil.

use std::any::Any;

use openflume_heos::{
    FractionBasis, INCOMP_P_REF, IncompCatalogueEntry, IncompError, IncompFluid, IncompProps,
    incomp_catalogue, parse_incomp_name,
};

use super::{
    FluidCapabilities, FluidError, FluidLimits, FluidMetadata, FluidModel, FluidPhase, FluidResult,
    PHDerivatives, PHState, PTState, PTStateDual, PropertyBackend, ReportingPropertiesPH,
    ReportingProperty, TransportProps,
};
use crate::dual::Dual;
use crate::js_compat::{js_max, js_min};
use crate::schema::FluidParamValue;
use indexmap::IndexMap;

/// `fluid.params` key of the library name.
pub const INCOMP_NAME_PARAM: &str = "fluidName";
/// `fluid.params` key of the concentration (fraction in the fluid's basis).
pub const INCOMP_CONCENTRATION_PARAM: &str = "concentration";
/// Every `fluid.params` key an `incompCoolant` spec accepts.
pub const INCOMP_PARAMS: [&str; 2] = [INCOMP_NAME_PARAM, INCOMP_CONCENTRATION_PARAM];

/// Lower pressure of the clamp box \[Pa\]: the real-fluid default floor
/// (`compute_fluid_limits`).  The fits accept `p ≥ 0`; a strictly positive
/// floor keeps iterates away from the `p = 0` edge where the solver's own
/// relative steps degenerate.
const PMIN: f64 = 1.0;
/// Upper pressure of the clamp box \[Pa\] (the real-fluid default ceiling).
/// The fits carry no pressure limit; ρ does not depend on `p`.
const PMAX: f64 = 1e9;
/// Relative lift above `p_sat` applied by the clamp so the clamped state
/// passes the `p ≥ p_sat` check despite rounding in `p_sat` itself.
const PSAT_LIFT: f64 = 1e-9;
/// Attempts of the `p_sat` lift in `clamp_to_valid_ph`.  Raising `p` at fixed
/// `h` lowers `T` (`(∂h/∂p)_T > 0`) and with it `p_sat`, so one lift almost
/// always suffices; the cap only bounds a pathological fit.
const PSAT_LIFT_TRIES: usize = 4;
/// Fixed-point iterations of the `T(p, u)` inversion (`u = h − p/ρ(T)`).
/// The contraction factor is `p ρ'/(ρ² c)` ≈ 1e-8 at 1 bar for aqueous
/// glycols, so two or three iterations reach the 1e-12 K stopping width; the
/// cap is a guard, not a tuning.
const U_INVERSION_MAX_ITER: usize = 30;
const U_INVERSION_TOL_K: f64 = 1e-12;

/// Capabilities of an `INCOMP` liquid: enthalpy state with a validity box,
/// no dome, analytic `(P, h)` partials, and exact frozen-T duals (ρ and μ do
/// not depend on `p` at fixed `T`).
pub const INCOMP_FLUID_CAPABILITIES: FluidCapabilities = FluidCapabilities {
    two_phase: false,
    enthalpy_state: true,
    saturation: false,
    bounded: true,
    derivatives_ph: true,
    dual_pt: true,
};

/// An `INCOMP` liquid at a fixed concentration.
#[derive(Debug, Clone)]
pub struct IncompCoolant {
    fluid: IncompFluid,
    /// `INCOMP::MEG[0.3]` — the metadata name and the message prefix.
    name: String,
    has_psat: bool,
    /// `p_sat(Tmax)` \[Pa\] (0 without a vapour-pressure fit): above it no
    /// state in the T range can boil, so the clamp skips its flash.
    psat_at_tmax: f64,
}

impl IncompCoolant {
    /// From a library name and, for solutions, the concentration.  `name`
    /// takes every CoolProp spelling (`"MEG"`, `"INCOMP::MEG"`, `"MEG-30%"`,
    /// `"MEG[0.3]"`); a concentration embedded in the name and one passed
    /// separately is an error rather than a silent precedence rule.
    pub fn new(name: &str, concentration: Option<f64>) -> FluidResult<Self> {
        let (base, embedded) = parse_incomp_name(name)?;
        let x = match (embedded, concentration) {
            (Some(_), Some(_)) => {
                return Err(FluidError::Incomp(IncompError::InvalidName {
                    name: name.to_owned(),
                    reason: "the name already carries a concentration; give it once".to_owned(),
                }));
            }
            (e, c) => e.or(c),
        };
        let fluid = IncompFluid::new(base, x)?;
        let entry = fluid.catalogue_entry();
        let psat_at_tmax = if entry.has_saturation_pressure {
            fluid.saturation_pressure(fluid.t_max()).unwrap_or(0.0)
        } else {
            0.0
        };
        Ok(Self {
            name: fluid.canonical_name(),
            has_psat: entry.has_saturation_pressure,
            psat_at_tmax,
            fluid,
        })
    }

    /// From an `incompCoolant` spec's `params` (`fluidName`, `concentration`).
    pub fn from_params(params: Option<&IndexMap<String, FluidParamValue>>) -> FluidResult<Self> {
        let get = |k: &str| params.and_then(|p| p.get(k));
        let name = match get(INCOMP_NAME_PARAM) {
            Some(FluidParamValue::Text(s)) => s.as_str(),
            _ => {
                return Err(FluidError::Incomp(IncompError::InvalidName {
                    name: String::new(),
                    reason: "incompCoolant requires params.fluidName".to_owned(),
                }));
            }
        };
        let x = match get(INCOMP_CONCENTRATION_PARAM) {
            None => None,
            Some(FluidParamValue::Number(x)) => Some(*x),
            Some(FluidParamValue::Text(_)) => {
                return Err(FluidError::Incomp(IncompError::InvalidName {
                    name: name.to_owned(),
                    reason: "params.concentration must be a number (a fraction, 0.4 for 40 %)"
                        .to_owned(),
                }));
            }
        };
        Self::new(name, x)
    }

    /// The wrapped library fluid (limits, freezing curve, catalogue entry).
    pub fn incomp(&self) -> &IncompFluid {
        &self.fluid
    }

    /// Round-trippable CoolProp string, `INCOMP::MEG[0.3]`.
    pub fn canonical_name(&self) -> &str {
        &self.name
    }

    fn err(&self, e: IncompError) -> FluidError {
        FluidError::Property(format!("{}: {e}", self.name))
    }

    /// `p_sat(T)` \[Pa\]; 0 for a fluid without a vapour-pressure fit or below
    /// its `TminPsat`.
    fn psat_or_zero(&self, t: f64) -> f64 {
        if !self.has_psat {
            return 0.0;
        }
        self.fluid.saturation_pressure(t).unwrap_or(0.0)
    }

    fn props(&self, p: f64, t: f64) -> FluidResult<IncompProps> {
        self.fluid.props(p, t).map_err(|e| self.err(e))
    }

    fn t_from_ph(&self, p: f64, h: f64) -> FluidResult<f64> {
        self.fluid
            .temperature_from_ph(p, h)
            .map_err(|e| self.err(e))
    }

    /// `h(p, T)` without the `p ≥ p_sat(T)` check, for the bounds of the
    /// clamp box.  Exact: the fits' `h` is linear in `p` at fixed `T`
    /// (`h = ∫c dT + p · (∂h/∂p)_T` with a `p`-independent slope), so it is
    /// evaluated at a valid pressure `pe ≥ p_sat(T)` and carried back along
    /// the slope.
    fn h_at(&self, p: f64, t: f64) -> Option<f64> {
        let ps = self.psat_or_zero(t);
        let pe = if ps > 0.0 && p < ps {
            ps * (1.0 + PSAT_LIFT)
        } else {
            p
        };
        let hp = self.fluid.enthalpy_partials(pe, t).ok()?;
        Some(if pe == p {
            hp.value
        } else {
            hp.value + (p - pe) * hp.d_dp
        })
    }

    fn t_from_u(&self, p: f64, u: f64) -> FluidResult<f64> {
        // u = h − p/ρ(T): fixed point on h with the density at the previous
        // iterate (see U_INVERSION_MAX_ITER for the contraction factor).
        let mid = 0.5 * (self.fluid.min_temperature(p) + self.fluid.t_max());
        let mut t = mid;
        for _ in 0..U_INVERSION_MAX_ITER {
            let rho = self
                .fluid
                .density_partials(p, t)
                .map_err(|e| self.err(e))?
                .value;
            let t_next = self.t_from_ph(p, u + p / rho)?;
            if (t_next - t).abs() <= U_INVERSION_TOL_K {
                return Ok(t_next);
            }
            t = t_next;
        }
        Err(FluidError::property(format!(
            "{}: T(p, u) did not converge at p = {p} Pa, u = {u} J/kg",
            self.name
        )))
    }
}

/// The [`IncompCatalogueEntry`] list without CoolProp's documentation
/// examples (`Example*`, not real products), for pickers and listings.
pub fn incomp_coolant_catalogue() -> impl Iterator<Item = &'static IncompCatalogueEntry> {
    incomp_catalogue().iter().filter(|e| !e.example)
}

/// Up to `n` library names closest to `name`, for "did you mean" messages:
/// names containing `name` (case-insensitive) first, then fluids whose
/// description mentions it ("Propylene" → the propylene glycols), then by
/// edit distance.  CoolProp names are case-sensitive, so a case-only
/// mismatch is reported, not accepted.
pub fn suggest_incomp_names(name: &str, n: usize) -> Vec<&'static str> {
    let q = name.strip_prefix("INCOMP::").unwrap_or(name).to_lowercase();
    let mut scored: Vec<(usize, &'static str)> = incomp_coolant_catalogue()
        .map(|e| {
            let cand = e.name.to_lowercase();
            let d = if !q.is_empty() && (cand.contains(&q) || q.contains(&cand)) {
                0
            } else if q.len() >= 3 && e.description.to_lowercase().contains(&q) {
                1
            } else {
                2 + levenshtein(&q, &cand)
            };
            (d, e.name)
        })
        .collect();
    scored.sort();
    scored.into_iter().take(n).map(|(_, s)| s).collect()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != *cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Short basis label for UI and messages: "mass fraction", "volume fraction".
pub fn basis_label(basis: FractionBasis) -> &'static str {
    match basis {
        FractionBasis::Pure => "pure fluid",
        FractionBasis::Mass => "mass fraction",
        FractionBasis::Volume => "volume fraction",
    }
}

impl FluidModel for IncompCoolant {
    fn metadata(&self) -> FluidMetadata<'_> {
        FluidMetadata {
            name: Some(&self.name),
            backend: PropertyBackend::Incomp,
            critical_pressure: f64::INFINITY,
            critical_temperature: f64::INFINITY,
            ideal_gas: None,
        }
    }

    fn capabilities(&self) -> FluidCapabilities {
        INCOMP_FLUID_CAPABILITIES
    }

    /// The fit box, with the enthalpy bounds at the CoolProp reference
    /// pressure (101325 Pa).  `h` depends on `p`, so the clamps use the
    /// `p`-dependent bounds instead of `hmin`/`hmax`.
    fn limits(&self) -> Option<FluidLimits> {
        let tmin = self.fluid.min_temperature(INCOMP_P_REF);
        let tmax = self.fluid.t_max();
        Some(FluidLimits {
            pmin: PMIN,
            pmax: PMAX,
            hmin: self.h_at(INCOMP_P_REF, tmin).unwrap_or(f64::NAN),
            hmax: self.h_at(INCOMP_P_REF, tmax).unwrap_or(f64::NAN),
            tmin,
            tmax,
        })
    }

    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        if !p.is_finite() || !h.is_finite() {
            return (p, h);
        }
        let p1 = js_max(PMIN, js_min(PMAX, p));
        let t_lo = self.fluid.min_temperature(p1);
        let (Some(h_lo), Some(h_hi)) = (self.h_at(p1, t_lo), self.h_at(p1, self.fluid.t_max()))
        else {
            return (p1, h);
        };
        let h1 = js_max(h_lo, js_min(h_hi, h));
        if !self.has_psat || p1 >= self.psat_at_tmax {
            return (p1, h1);
        }
        // Low pressure on a fluid with a vapour-pressure fit: lift p to
        // p_sat(T(p, h)) so the state is a liquid the fits accept.
        let mut pe = p1;
        for _ in 0..PSAT_LIFT_TRIES {
            match self.fluid.temperature_from_ph(pe, h1) {
                Err(IncompError::BelowSaturationPressure { p_sat, .. }) => {
                    pe = js_min(PMAX, p_sat * (1.0 + PSAT_LIFT));
                }
                _ => break,
            }
        }
        (pe, h1)
    }

    fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64) {
        if !p.is_finite() || !t.is_finite() {
            return (p, t);
        }
        let p1 = js_max(PMIN, js_min(PMAX, p));
        let t1 = js_max(
            self.fluid.min_temperature(p1),
            js_min(self.fluid.t_max(), t),
        );
        let ps = self.psat_or_zero(t1);
        let p2 = if ps > 0.0 && p1 < ps {
            js_min(PMAX, ps * (1.0 + PSAT_LIFT))
        } else {
            p1
        };
        (p2, t1)
    }

    fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState> {
        let s = self.props(p, t)?;
        Ok(PTState {
            rho: s.density,
            h: s.enthalpy,
            u: s.internal_energy,
            cp: s.cp,
            // CoolProp INCOMP: cv = cp (a liquid whose density does not
            // depend on pressure has no compression work term).
            cv: s.cp,
            mu: s.viscosity.unwrap_or(0.0),
        })
    }

    /// Exact: at fixed `T` neither ρ nor μ depends on `p` (the fits are
    /// functions of `T` and `x` only), so both duals carry `d = 0`.
    fn state_pt_dual(&self, p: Dual, t: f64) -> FluidResult<PTStateDual> {
        let s = self.props(p.v, t)?;
        Ok(PTStateDual {
            rho: crate::dual::constant(s.density),
            mu: crate::dual::constant(s.viscosity.unwrap_or(0.0)),
        })
    }

    fn transport_pt(&self, p: f64, t: f64) -> FluidResult<TransportProps> {
        let s = self.props(p, t)?;
        Ok(TransportProps {
            rho: s.density,
            mu: s.viscosity.unwrap_or(0.0),
            cp: s.cp,
            k: s.conductivity.unwrap_or(0.0),
        })
    }

    /// Entropy and conductivity from the fits.  No speed of sound: CoolProp
    /// publishes none for `INCOMP` liquids (a `p`-independent density has
    /// an infinite one), so the channel stays absent.
    fn reporting_pt(&self, p: f64, t: f64, prop: ReportingProperty) -> FluidResult<f64> {
        match prop {
            ReportingProperty::Entropy => self.fluid.entropy(p, t).map_err(|e| self.err(e)),
            ReportingProperty::ThermalConductivity => match self.fluid.conductivity(p, t) {
                Ok(k) => Ok(k),
                Err(IncompError::NoModel { .. }) => Err(prop.unsupported()),
                Err(e) => Err(self.err(e)),
            },
            ReportingProperty::SpeedOfSound => Err(prop.unsupported()),
        }
    }

    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let t = self.t_from_ph(p, h)?;
        let s = self.props(p, t)?;
        Ok(PHState {
            t,
            rho: s.density,
            quality: None,
            mu: s.viscosity.unwrap_or(0.0),
            k: s.conductivity,
            cp: Some(s.cp),
            phase: FluidPhase::Liquid,
        })
    }

    fn internal_energy_ph(&self, p: f64, h: f64) -> FluidResult<f64> {
        let t = self.t_from_ph(p, h)?;
        Ok(self.props(p, t)?.internal_energy)
    }

    /// Chain rule on the exact `h(T, p)` and `ρ(T)` partials of the fits:
    /// `(∂T/∂h)_p = 1/h_T`, `(∂T/∂p)_h = −h_p/h_T`, `(∂ρ/∂h)_p = ρ_T/h_T`,
    /// `(∂ρ/∂p)_h = ρ_p − ρ_T h_p/h_T` (`ρ_p = 0`).
    ///
    /// The cp partials are `None`: `openflume-heos` does not publish
    /// `dc/dT`, so [`FluidModel::state_ph_dual`] carries cp frozen, the same
    /// convention and rationale as μ (cp of an aqueous glycol changes by
    /// ~0.1 %/K, it enters the residual only through convection
    /// correlations, and Newton tolerates the inexact Jacobian entry — the
    /// rate degrades, the root does not move).
    fn derivatives_ph(&self, p: f64, h: f64) -> FluidResult<PHDerivatives> {
        let t = self.t_from_ph(p, h)?;
        let hp = self
            .fluid
            .enthalpy_partials(p, t)
            .map_err(|e| self.err(e))?;
        let rp = self.fluid.density_partials(p, t).map_err(|e| self.err(e))?;
        let dt_dh_p = 1.0 / hp.d_dt;
        let dt_dp_h = -hp.d_dp / hp.d_dt;
        Ok(PHDerivatives {
            drho_dp_h: rp.d_dp + rp.d_dt * dt_dp_h,
            drho_dh_p: rp.d_dt * dt_dh_p,
            dt_dp_h,
            dt_dh_p,
            dcp_dp_h: None,
            dcp_dh_p: None,
            phase: FluidPhase::Liquid,
        })
    }

    fn reporting_ph(&self, p: f64, h: f64) -> ReportingPropertiesPH {
        let Ok(t) = self.t_from_ph(p, h) else {
            return ReportingPropertiesPH::default();
        };
        let Ok(s) = self.props(p, t) else {
            return ReportingPropertiesPH::default();
        };
        ReportingPropertiesPH {
            internal_energy: Some(s.internal_energy),
            entropy: Some(s.entropy),
            specific_heat: Some(s.cp),
            cv: Some(s.cp),
            thermal_conductivity: s.conductivity,
            speed_of_sound: None,
        }
    }

    fn temperature_from_enthalpy(&self, p: f64, h: f64) -> FluidResult<f64> {
        self.t_from_ph(p, h)
    }

    fn temperature_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        self.t_from_u(p, u)
    }

    fn enthalpy_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        let t = self.t_from_u(p, u)?;
        Ok(self.props(p, t)?.enthalpy)
    }

    /// Bubble pressure of the liquid where the fluid has a vapour-pressure
    /// fit.  Informational: the model has no dome (`saturation = false`), so
    /// no solver path calls it; validation uses it to reject states that
    /// would boil.
    fn saturation_pressure(&self, t: f64) -> FluidResult<f64> {
        if !self.has_psat {
            return Err(FluidError::unsupported(format!(
                "{} has no saturation-pressure correlation",
                self.name
            )));
        }
        self.fluid.saturation_pressure(t).map_err(|e| self.err(e))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
