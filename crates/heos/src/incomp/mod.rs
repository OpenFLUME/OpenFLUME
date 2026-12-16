//! Incompressible liquids and aqueous solutions: a port of CoolProp's
//! `INCOMP` backend (`IncompressibleBackend`, `IncompressibleFluid`,
//! `Polynomial2DFrac`) at commit a3c74302, with CoolProp's full
//! incompressible library embedded (`data/incomp.bin`, 126 fluids: 74 pure
//! heat-transfer fluids, 52 binary solutions such as aqueous glycols, salts
//! and alcohols).
//!
//! # Model
//!
//! Every property is a fitted function of temperature `T` and, for
//! solutions, of the concentration `x` (a mass or volume fraction, see
//! [`FractionBasis`]); only enthalpy, internal energy and entropy depend on
//! pressure.  Density and specific heat are polynomials in
//! `(T − Tbase)` and `(x − xbase)`; viscosity, conductivity, saturation
//! pressure and freezing temperature are polynomials, exponentials of
//! polynomials, or CoolProp's `exponential`/`logexponential`/`polyoffset`
//! forms.  As in CoolProp,
//!
//! - `h(T, p) = ∫ c dT + p · (1/ρ)(1 + (T/ρ) ∂ρ/∂T)` and
//!   `s(T, p) = ∫ c/T dT + p · (1/ρ²) ∂ρ/∂T`, i.e. the integral of `c` plus
//!   `p` times the exact `(∂h/∂p)_T = v − T(∂v/∂T)_p` resp.
//!   `(∂s/∂p)_T = −(∂v/∂T)_p` of a density that does not depend on `p`;
//! - `u = h − p/ρ`, `cv = cp = c`;
//! - the reference state is `h = s = 0` at 293.15 K and 101325 Pa at the
//!   fluid's own concentration (CoolProp `set_reference_state` defaults,
//!   re-applied by `set_fractions`), so enthalpies of different
//!   concentrations are not on a common scale;
//! - `T(p, h)` and `T(p, s)` are found with CoolProp's Brent search over
//!   `[Tmin, Tmax]` (tolerance `1e3·ε`, at most 10 iterations).
//!
//! # Validity
//!
//! Every state is checked as CoolProp's `update` does (`checkTPX`): `p ≥ 0`,
//! `Tmin ≤ T ≤ Tmax`, `T` not below the freezing temperature of the
//! solution, `p` not below the saturation pressure where the fluid has one
//! (it is zero below `TminPsat`), and `x` within `[xmin, xmax]` (relative
//! slack `100 ε`).  Violations are [`IncompError`]s; nothing is
//! extrapolated.
//!
//! # Deviations from CoolProp
//!
//! - Concentrations are checked when the fluid is created, not on every
//!   update (every state of an out-of-range concentration fails in CoolProp
//!   anyway).
//! - A solution needs an explicit concentration (low-level CoolProp
//!   silently uses `x = 0`, i.e. pure solvent); a pure fluid rejects one
//!   (CoolProp silently replaces it by 1).
//! - Name strings are parsed strictly: `"MEG-30%"` and `"MEG[0.3]"` as in
//!   CoolProp, but trailing characters after the number are an error
//!   (CoolProp's `strtod` ignores them).
//! - The analytic partials ([`IncompFluid::enthalpy_partials`] & co.) are
//!   the exact derivatives of the functions evaluated here.  CoolProp's
//!   `first_partial_deriv(Hmass, T, P)` returns `c`, which omits the term
//!   `p · ∂/∂T[(∂h/∂p)_T]` of its own `h(T, p)`; a Newton solver needs the
//!   exact one.
//!
//! ```
//! use openflume_heos::IncompFluid;
//! let meg = IncompFluid::by_name("INCOMP::MEG-30%").unwrap();
//! let rho = meg.density(101325.0, 300.0).unwrap();
//! assert!((rho - 1035.1287).abs() < 1e-3);
//! let h = meg.enthalpy(101325.0, 300.0).unwrap();
//! let t = meg.temperature_from_ph(101325.0, h).unwrap();
//! assert!((t - 300.0).abs() < 1e-9);
//! assert!(meg.density(101325.0, 400.0).is_err()); // above Tmax = 373.15 K
//! ```

mod data;
mod error;
use crate::math;
mod poly;

pub use data::FractionBasis;
pub use error::{IncompError, IncompResult};

use crate::numerics::{Fn1, brent};
use data::{Func, IncompData, fluids};
use poly::{Mat, eval1, eval2, integral_frac};
use std::sync::OnceLock;

/// CoolProp `INCOMP_EPSILON`: guard band of the exponential forms and the
/// relative slack of the concentration check.
const INCOMP_EPSILON: f64 = f64::EPSILON * 100.0;
/// CoolProp `INCOMP_DELTA`.
const INCOMP_DELTA: f64 = INCOMP_EPSILON * 10.0;

/// Reference temperature of `h = s = 0` (CoolProp `set_reference_state`
/// default `T0 = 20 + 273.15`) \[K\].
pub const INCOMP_T_REF: f64 = 20.0 + 273.15;
/// Reference pressure of `h = s = 0` \[Pa\].
pub const INCOMP_P_REF: f64 = 101325.0;

/// Brent settings of CoolProp's `HmassP_flash` / `PSmass_flash`, except
/// the iteration cap: CoolProp stops after 10 iterations, but its stopping
/// width (`2ε|T| + 1e3 ε` ≈ 4e-13 K, a few ulp of T) is often not reached
/// by then, so ~0.5 % of its round trips fail with "maximum number of
/// steps" depending on the last bits of the residual (the native build and
/// this port fail on different states).  Brent's iterates do not depend on
/// the cap, so with 100 the port returns CoolProp's result wherever
/// CoolProp converges and a converged temperature where it gives up
/// (bisection bounds the count by ~log2(ΔT/4e-13) ≈ 50).
const FLASH_MACHEPS: f64 = f64::EPSILON;
const FLASH_TOL: f64 = f64::EPSILON * 1e3;
const FLASH_MAXITER: i32 = 100;
/// Relative slack of the end-point test of the inverse functions (port
/// deviation, see `IncompFluid::flash`).
const ENDPOINT_SLACK: f64 = 1e-13;

/// A property value with its exact partial derivatives at fixed
/// concentration, for building dual numbers in the solver's Jacobian.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IncompPartials {
    pub value: f64,
    /// `(∂/∂T)_p` \[unit/K\].
    pub d_dt: f64,
    /// `(∂/∂p)_T` \[unit/Pa\].
    pub d_dp: f64,
}

/// All properties at one `(p, T)` state, from one validity check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IncompProps {
    /// Pressure \[Pa\].
    pub p: f64,
    /// Temperature \[K\].
    pub t: f64,
    /// Density \[kg/m³\].
    pub density: f64,
    /// Specific heat (`cp = cv`) \[J/kg/K\].
    pub cp: f64,
    /// Specific enthalpy \[J/kg\] (see the module docs for the reference).
    pub enthalpy: f64,
    /// Specific internal energy \[J/kg\].
    pub internal_energy: f64,
    /// Specific entropy \[J/kg/K\].
    pub entropy: f64,
    /// Dynamic viscosity \[Pa·s\]; `None` if the fluid has no correlation.
    pub viscosity: Option<f64>,
    /// Thermal conductivity \[W/m/K\]; `None` if the fluid has no correlation.
    pub conductivity: Option<f64>,
}

/// One entry of [`incomp_catalogue`].
#[derive(Debug, Clone, PartialEq)]
pub struct IncompCatalogueEntry {
    /// CoolProp name (without the `INCOMP::` prefix).
    pub name: &'static str,
    pub description: &'static str,
    /// Data source as CoolProp cites it (e.g. `"Melinder2010"`).
    pub reference: &'static str,
    pub basis: FractionBasis,
    /// Temperature range of the fits \[K\].
    pub t_min: f64,
    pub t_max: f64,
    /// Concentration range (fraction in `basis`); meaningless for pure fluids.
    pub x_min: f64,
    pub x_max: f64,
    /// Below this temperature the saturation pressure is taken as zero \[K\].
    pub t_min_psat: f64,
    pub has_viscosity: bool,
    pub has_conductivity: bool,
    pub has_saturation_pressure: bool,
    /// Freezing temperature as a function of concentration (solutions).
    pub has_freezing_curve: bool,
    /// CoolProp's documentation examples (`Example*`), not real products.
    pub example: bool,
}

/// All incompressible fluids, sorted by name.
pub fn incomp_catalogue() -> &'static [IncompCatalogueEntry] {
    static CAT: OnceLock<Vec<IncompCatalogueEntry>> = OnceLock::new();
    CAT.get_or_init(|| fluids().iter().map(entry).collect())
}

fn entry(d: &'static IncompData) -> IncompCatalogueEntry {
    IncompCatalogueEntry {
        name: &d.name,
        description: &d.description,
        reference: &d.reference,
        basis: d.basis,
        t_min: d.t_min,
        t_max: d.t_max,
        x_min: d.x_min,
        x_max: d.x_max,
        t_min_psat: d.t_min_psat,
        has_viscosity: d.viscosity.is_set(),
        has_conductivity: d.conductivity.is_set(),
        has_saturation_pressure: d.saturation_pressure.is_set(),
        has_freezing_curve: d.t_freeze.is_set(),
        example: d.name.starts_with("Example"),
    }
}

/// Split a CoolProp incompressible fluid string into name and
/// concentration: `"INCOMP::MEG-30%"`, `"MEG[0.3]"`, `"T66"`.  The
/// `INCOMP::` prefix is optional.
pub fn parse_incomp_name(s: &str) -> IncompResult<(&str, Option<f64>)> {
    let body = s.strip_prefix("INCOMP::").unwrap_or(s);
    let bad = |reason: &str| IncompError::InvalidName {
        name: s.to_owned(),
        reason: reason.to_owned(),
    };
    // CoolProp `has_fractions_in_string`, then `has_solution_concentration`.
    if body.contains('[') && body.contains(']') {
        let inner = body
            .strip_suffix(']')
            .ok_or_else(|| bad("must end with ']'"))?;
        let mut parts = inner.split('[');
        let (Some(name), Some(frac), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(bad("expected NAME[fraction]"));
        };
        let x: f64 = frac
            .trim()
            .parse()
            .map_err(|_| bad("fraction is not a number"))?;
        if !(0.0..=1.0).contains(&x) {
            return Err(bad("fraction must be between 0 and 1 inclusive"));
        }
        return Ok((name, Some(x)));
    }
    if body.contains('-') && body.contains('%') {
        let mut parts = body.split('-');
        let (Some(name), Some(conc), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(bad("expected NAME-<percent>%"));
        };
        let num = conc
            .strip_suffix('%')
            .ok_or_else(|| bad("expected NAME-<percent>%"))?;
        let pct: f64 = num
            .trim()
            .parse()
            .map_err(|_| bad("concentration is not a number"))?;
        return Ok((name, Some(pct * 0.01)));
    }
    Ok((body, None))
}

/// An incompressible fluid at a fixed concentration: the property model a
/// network node or the UI works with.  Cheap to clone, `Send + Sync`;
/// every method is a pure function of its inputs.
#[derive(Debug, Clone)]
pub struct IncompFluid {
    data: &'static IncompData,
    x: f64,
    /// Raw (unreferenced) enthalpy and entropy at the reference state
    /// (CoolProp `hmass_ref()`, `smass_ref()`).
    h_ref_raw: f64,
    s_ref_raw: f64,
}

impl IncompFluid {
    /// From a CoolProp fluid string (see [`parse_incomp_name`]).
    pub fn by_name(s: &str) -> IncompResult<IncompFluid> {
        let (name, x) = parse_incomp_name(s)?;
        IncompFluid::new(name, x)
    }

    /// From a library name and, for solutions, the concentration as a
    /// fraction in the fluid's [`FractionBasis`] (`0.3` for 30 %).
    pub fn new(name: &str, fraction: Option<f64>) -> IncompResult<IncompFluid> {
        let all = fluids();
        let data = all
            .binary_search_by(|d| d.name.as_str().cmp(name))
            .map(|i| &all[i])
            .map_err(|_| IncompError::UnknownFluid(name.to_owned()))?;
        let x = match (data.is_pure(), fraction) {
            (true, None) => 1.0,
            (true, Some(_)) => {
                return Err(IncompError::UnexpectedConcentration {
                    fluid: data.name.clone(),
                });
            }
            (false, None) => {
                return Err(IncompError::MissingConcentration {
                    fluid: data.name.clone(),
                    basis: data.basis.as_str(),
                    x_min: data.x_min,
                    x_max: data.x_max,
                });
            }
            (false, Some(x)) => {
                check_x(data, x)?;
                x
            }
        };
        let mut f = IncompFluid {
            data,
            x,
            h_ref_raw: 0.0,
            s_ref_raw: 0.0,
        };
        f.h_ref_raw = f.raw_h(INCOMP_T_REF, INCOMP_P_REF);
        f.s_ref_raw = f.raw_s(INCOMP_T_REF, INCOMP_P_REF);
        Ok(f)
    }

    // ----- identity and limits ---------------------------------------------

    /// CoolProp name without prefix or concentration (`"MEG"`).
    #[must_use]
    pub fn name(&self) -> &'static str {
        &self.data.name
    }
    /// Round-trippable fluid string, `"INCOMP::MEG[0.3]"` or `"INCOMP::T66"`.
    #[must_use]
    pub fn canonical_name(&self) -> String {
        if self.is_pure() {
            format!("INCOMP::{}", self.data.name)
        } else {
            format!("INCOMP::{}[{}]", self.data.name, self.x)
        }
    }
    #[must_use]
    pub fn description(&self) -> &'static str {
        &self.data.description
    }
    #[must_use]
    pub fn catalogue_entry(&self) -> IncompCatalogueEntry {
        entry(self.data)
    }
    #[must_use]
    pub fn is_pure(&self) -> bool {
        self.data.is_pure()
    }
    #[must_use]
    pub fn basis(&self) -> FractionBasis {
        self.data.basis
    }
    /// Concentration (fraction in [`Self::basis`]); 1 for pure fluids.
    #[must_use]
    pub fn fraction(&self) -> f64 {
        self.x
    }
    /// Lower temperature limit of the fits \[K\] (CoolProp `Tmin`).  For a
    /// solution the freezing temperature may be higher; see
    /// [`Self::min_temperature`].
    #[must_use]
    pub fn t_min(&self) -> f64 {
        self.data.t_min
    }
    /// Upper temperature limit \[K\] (CoolProp `Tmax`).
    #[must_use]
    pub fn t_max(&self) -> f64 {
        self.data.t_max
    }
    /// Concentration limits (CoolProp `fraction_min`/`fraction_max`).
    #[must_use]
    pub fn x_min(&self) -> f64 {
        self.data.x_min
    }
    #[must_use]
    pub fn x_max(&self) -> f64 {
        self.data.x_max
    }
    /// Lowest temperature accepted at pressure `p`: `max(Tmin, Tfreeze(p))`.
    #[must_use]
    pub fn min_temperature(&self, p: f64) -> f64 {
        match self.freezing_temperature(p) {
            Ok(tf) if tf > self.data.t_min => tf,
            _ => self.data.t_min,
        }
    }

    // ----- validity ---------------------------------------------------------

    /// CoolProp's `update(PT_INPUTS)` checks; `Ok` iff every property
    /// method accepts `(p, t)`.
    pub fn check_state(&self, p: f64, t: f64) -> IncompResult<()> {
        if p < 0.0 || !p.is_finite() {
            return Err(IncompError::InvalidPressure(p));
        }
        if t < 0.0 || !t.is_finite() {
            return Err(IncompError::InvalidTemperature(t));
        }
        self.check_tpx(t, p)
    }

    /// CoolProp `checkTPX` = `checkT && checkP && checkX`.
    fn check_tpx(&self, t: f64, p: f64) -> IncompResult<()> {
        let d = self.data;
        if d.t_min > t || t > d.t_max {
            return Err(IncompError::TemperatureOutOfRange {
                t,
                t_min: d.t_min,
                t_max: d.t_max,
            });
        }
        let t_freeze = if d.t_freeze.is_set() {
            self.raw_t_freeze(p)
        } else {
            0.0
        };
        if t < t_freeze {
            return Err(IncompError::BelowFreezingPoint { t, t_freeze });
        }
        let p_sat = if d.saturation_pressure.is_set() {
            self.raw_psat(t)?
        } else {
            0.0
        };
        if p < 0.0 {
            return Err(IncompError::InvalidPressure(p));
        }
        if p_sat > 0.0 && p < p_sat {
            return Err(IncompError::BelowSaturationPressure { p, p_sat });
        }
        check_x(d, self.x)
    }

    // ----- properties at (p, T) ---------------------------------------------

    /// Density \[kg/m³\].
    pub fn density(&self, p: f64, t: f64) -> IncompResult<f64> {
        self.check_state(p, t)?;
        Ok(self.rho(t))
    }
    /// Specific heat \[J/kg/K\] (`cp = cv`).
    pub fn cp(&self, p: f64, t: f64) -> IncompResult<f64> {
        self.check_state(p, t)?;
        Ok(self.c(t))
    }
    /// Specific enthalpy \[J/kg\].
    pub fn enthalpy(&self, p: f64, t: f64) -> IncompResult<f64> {
        self.check_state(p, t)?;
        Ok(self.h_unchecked(t, p))
    }
    /// Specific internal energy \[J/kg\].
    pub fn internal_energy(&self, p: f64, t: f64) -> IncompResult<f64> {
        self.check_state(p, t)?;
        Ok(self.h_unchecked(t, p) - p / self.rho(t))
    }
    /// Specific entropy \[J/kg/K\].
    pub fn entropy(&self, p: f64, t: f64) -> IncompResult<f64> {
        self.check_state(p, t)?;
        Ok(self.s_unchecked(t, p))
    }
    /// Dynamic viscosity \[Pa·s\].
    pub fn viscosity(&self, p: f64, t: f64) -> IncompResult<f64> {
        self.check_state(p, t)?;
        self.t_func(&self.data.viscosity, t, "viscosity")
    }
    /// Thermal conductivity \[W/m/K\].
    pub fn conductivity(&self, p: f64, t: f64) -> IncompResult<f64> {
        self.check_state(p, t)?;
        self.t_func(&self.data.conductivity, t, "conductivity")
    }
    /// Every property at `(p, t)`.
    pub fn props(&self, p: f64, t: f64) -> IncompResult<IncompProps> {
        self.check_state(p, t)?;
        let density = self.rho(t);
        let enthalpy = self.h_unchecked(t, p);
        Ok(IncompProps {
            p,
            t,
            density,
            cp: self.c(t),
            enthalpy,
            internal_energy: enthalpy - p / density,
            entropy: self.s_unchecked(t, p),
            viscosity: self.t_func(&self.data.viscosity, t, "viscosity").ok(),
            conductivity: self.t_func(&self.data.conductivity, t, "conductivity").ok(),
        })
    }

    // ----- analytic partials --------------------------------------------------

    /// `ρ`, `(∂ρ/∂T)_p` (CoolProp `drhodTatPx`) and `(∂ρ/∂p)_T = 0`.
    pub fn density_partials(&self, p: f64, t: f64) -> IncompResult<IncompPartials> {
        self.check_state(p, t)?;
        Ok(IncompPartials {
            value: self.rho(t),
            d_dt: self.drho(t),
            d_dp: 0.0,
        })
    }
    /// `h`, `(∂h/∂T)_p = c + p · T (ρ''/ρ² − 2ρ'²/ρ³)` and
    /// `(∂h/∂p)_T = (1/ρ)(1 + (T/ρ) ρ')` (CoolProp `dhdpatTx`).
    pub fn enthalpy_partials(&self, p: f64, t: f64) -> IncompResult<IncompPartials> {
        self.check_state(p, t)?;
        let (rho, d1, d2) = (self.rho(t), self.drho(t), self.d2rho(t));
        Ok(IncompPartials {
            value: self.h_unchecked(t, p),
            d_dt: self.c(t) + p * t * (d2 / (rho * rho) - 2.0 * d1 * d1 / (rho * rho * rho)),
            d_dp: dhdp(t, rho, d1),
        })
    }
    /// `u = h − p/ρ` with its partials.
    pub fn internal_energy_partials(&self, p: f64, t: f64) -> IncompResult<IncompPartials> {
        let h = self.enthalpy_partials(p, t)?;
        let (rho, d1) = (self.rho(t), self.drho(t));
        Ok(IncompPartials {
            value: h.value - p / rho,
            d_dt: h.d_dt + p * d1 / (rho * rho),
            d_dp: h.d_dp - 1.0 / rho,
        })
    }
    /// `s`, `(∂s/∂T)_p = c/T + p (ρ''/ρ² − 2ρ'²/ρ³)` and
    /// `(∂s/∂p)_T = ρ'/ρ²` (CoolProp `dsdpatTx`).
    pub fn entropy_partials(&self, p: f64, t: f64) -> IncompResult<IncompPartials> {
        self.check_state(p, t)?;
        let (rho, d1, d2) = (self.rho(t), self.drho(t), self.d2rho(t));
        Ok(IncompPartials {
            value: self.s_unchecked(t, p),
            d_dt: self.c(t) / t + p * (d2 / (rho * rho) - 2.0 * d1 * d1 / (rho * rho * rho)),
            d_dp: dsdp(rho, d1),
        })
    }

    // ----- inverse functions --------------------------------------------------

    /// Temperature from pressure and enthalpy (CoolProp `HmassP_INPUTS`),
    /// then the full validity check of the resulting state.
    pub fn temperature_from_ph(&self, p: f64, h: f64) -> IncompResult<f64> {
        if p < 0.0 || !p.is_finite() {
            return Err(IncompError::InvalidPressure(p));
        }
        // `hmass − h_ref() + hmass_ref()` with h_ref() = 0.
        let target = h - 0.0 + self.h_ref_raw;
        let t = self.flash(
            "enthalpy",
            h,
            p,
            |t| self.raw_h(t, p) - target,
            |t| self.raw_h(t, p),
            |t| self.h_unchecked(t, p),
        )?;
        self.check_state(p, t)?;
        Ok(t)
    }

    /// Temperature from pressure and entropy (CoolProp `PSmass_INPUTS`).
    pub fn temperature_from_ps(&self, p: f64, s: f64) -> IncompResult<f64> {
        if p < 0.0 || !p.is_finite() {
            return Err(IncompError::InvalidPressure(p));
        }
        let target = s - 0.0 + self.s_ref_raw;
        let t = self.flash(
            "entropy",
            s,
            p,
            |t| self.raw_s(t, p) - target,
            |t| self.raw_s(t, p),
            |t| self.s_unchecked(t, p),
        )?;
        self.check_state(p, t)?;
        Ok(t)
    }

    /// CoolProp's `Brent(res, Tmin, Tmax, ε, 1e3 ε, 10)`.  The end-point
    /// tests that precede Brent's bracket check are repeated here so that an
    /// input outside the range becomes [`IncompError::InversionOutOfRange`]
    /// instead of Brent's generic message; the search itself is unchanged.
    fn flash(
        &self,
        quantity: &'static str,
        value: f64,
        p: f64,
        resid: impl Fn(f64) -> f64,
        resid_raw: impl Fn(f64) -> f64,
        user: impl Fn(f64) -> f64,
    ) -> IncompResult<f64> {
        let (a, b) = (self.data.t_min, self.data.t_max);
        let fa = resid(a);
        let fb = resid(b);
        let nan = |x: f64| IncompError::Solver(format!("{quantity} residual is NaN at T = {x} K"));
        if fb.abs() < FLASH_TOL {
            return Ok(b);
        }
        if !fb.is_finite() {
            return Err(nan(b));
        }
        if fa.abs() < FLASH_TOL {
            return Ok(a);
        }
        if !fa.is_finite() {
            return Err(nan(a));
        }
        if fa * fb > 0.0 {
            // Port deviation: an input that equals the value at a
            // temperature limit to within rounding is that limit.  CoolProp
            // only accepts |f| < 1e3 ε (absolute), so whether h(Tmax) maps
            // back to Tmax depends on the last bits of (raw − ref) + ref
            // and of its own FMA contractions; ~half of such round trips
            // fail there with "do not bracket".  The slack (1e-13 relative
            // to the raw value, ΔT ≲ 1e-10 K) is far below any physical
            // resolution and above the observed rounding (≤ 4e-15).
            let slack = |f: f64, at: f64| f.abs() <= ENDPOINT_SLACK * (at - f).abs().max(at.abs());
            if slack(fb, resid_raw(b)) {
                return Ok(b);
            }
            if slack(fa, resid_raw(a)) {
                return Ok(a);
            }
            return Err(IncompError::InversionOutOfRange {
                quantity,
                value,
                p,
                t_min: a,
                t_max: b,
                at_t_min: user(a),
                at_t_max: user(b),
            });
        }
        let mut f = Fn1(|t: f64| Ok(resid(t)));
        brent(&mut f, a, b, FLASH_MACHEPS, FLASH_TOL, FLASH_MAXITER)
            .map_err(|e| IncompError::Solver(e.to_string()))
    }

    // ----- concentration-dependent curves -------------------------------------

    /// Freezing temperature at pressure `p` \[K\] (CoolProp `T_freeze`
    /// output).  [`IncompError::NoModel`] for fluids without a freezing curve
    /// (all pure fluids: their lower limit is [`Self::t_min`]).
    pub fn freezing_temperature(&self, p: f64) -> IncompResult<f64> {
        check_x(self.data, self.x)?;
        if !self.data.t_freeze.is_set() {
            return Err(self.no_model("freezing temperature"));
        }
        Ok(self.raw_t_freeze(p))
    }

    /// Saturation (bubble) pressure at `t` \[Pa\] (CoolProp `QT_INPUTS` with
    /// `Q = 0`): zero at or below `TminPsat`; [`IncompError::NoModel`] above
    /// it for fluids without a vapour-pressure fit.  `t` must be a valid
    /// liquid temperature.
    pub fn saturation_pressure(&self, t: f64) -> IncompResult<f64> {
        let p = self.raw_psat(t)?;
        if p < 0.0 || !p.is_finite() {
            return Err(IncompError::InvalidPressure(p));
        }
        if t < 0.0 || !t.is_finite() {
            return Err(IncompError::InvalidTemperature(t));
        }
        self.check_tpx(t, p)?;
        Ok(p)
    }

    // ----- raw functions (no checks) -----------------------------------------

    fn no_model(&self, property: &'static str) -> IncompError {
        IncompError::NoModel {
            fluid: self.data.name.clone(),
            property,
        }
    }

    fn rho(&self, t: f64) -> f64 {
        let d = self.data;
        eval2(&d.density, t, self.x, 0, d.t_base, d.x_base)
    }
    fn c(&self, t: f64) -> f64 {
        let d = self.data;
        eval2(&d.specific_heat, t, self.x, 0, d.t_base, d.x_base)
    }
    /// CoolProp `drhodTatPx`: `derivative(density, T, x, 0, 0, 0, Tbase, xbase)`.
    fn drho(&self, t: f64) -> f64 {
        let d = self.data;
        eval2(&d.d_density, t, self.x, -1, d.t_base, d.x_base)
    }
    fn d2rho(&self, t: f64) -> f64 {
        let d = self.data;
        if d.d2_density.rows == 0 {
            return 0.0;
        }
        eval2(&d.d2_density, t, self.x, 0, d.t_base, d.x_base)
    }
    /// CoolProp `raw_calc_hmass`.
    fn raw_h(&self, t: f64, p: f64) -> f64 {
        let d = self.data;
        let int = eval2(&d.int_cp, t, self.x, 0, d.t_base, d.x_base);
        int + p * dhdp(t, self.rho(t), self.drho(t))
    }
    /// CoolProp `raw_calc_smass`.
    fn raw_s(&self, t: f64, p: f64) -> f64 {
        let d = self.data;
        let int = integral_frac(
            &d.specific_heat,
            &d.int_cp_over_t_rest,
            t,
            self.x,
            d.t_base,
            d.x_base,
        );
        int + p * dsdp(self.rho(t), self.drho(t))
    }
    /// CoolProp `calc_hmass`: `h_ref() + raw − hmass_ref()`.
    fn h_unchecked(&self, t: f64, p: f64) -> f64 {
        0.0 + self.raw_h(t, p) - self.h_ref_raw
    }
    fn s_unchecked(&self, t: f64, p: f64) -> f64 {
        0.0 + self.raw_s(t, p) - self.s_ref_raw
    }

    /// Viscosity / conductivity / saturation pressure as functions of T.
    fn t_func(&self, f: &Func, t: f64, property: &'static str) -> IncompResult<f64> {
        let d = self.data;
        Ok(match f {
            Func::NotSet => return Err(self.no_model(property)),
            Func::Polynomial(m) => eval2(m, t, self.x, 0, d.t_base, d.x_base),
            Func::ExpPolynomial(m) => math::exp(eval2(m, t, self.x, 0, d.t_base, d.x_base)),
            Func::Exponential(c) => base_exponential(c, t, 0.0),
            Func::LogExponential(c) => base_logexponential(c, t, 0.0),
            Func::PolyOffset(m) => base_poly_offset(m, t, self.x),
        })
    }

    /// CoolProp `psat`.
    fn raw_psat(&self, t: f64) -> IncompResult<f64> {
        if t <= self.data.t_min_psat {
            return Ok(0.0);
        }
        self.t_func(&self.data.saturation_pressure, t, "saturation pressure")
    }

    /// CoolProp `Tfreeze(p, x)`; the polynomial forms are evaluated in
    /// `(p, x − xbase)` with base pressure 0, as in CoolProp (the fits have a
    /// single pressure row, so in practice they depend on `x` only).
    fn raw_t_freeze(&self, p: f64) -> f64 {
        let d = self.data;
        match &d.t_freeze {
            Func::NotSet => 0.0,
            Func::Polynomial(m) => eval2(m, p, self.x, 0, 0.0, d.x_base),
            Func::ExpPolynomial(m) => math::exp(eval2(m, p, self.x, 0, 0.0, d.x_base)),
            Func::Exponential(c) => base_exponential(c, self.x, 0.0),
            Func::LogExponential(c) => base_logexponential(c, self.x, 0.0),
            Func::PolyOffset(m) => base_poly_offset(m, p, self.x),
        }
    }
}

/// CoolProp `checkX`.
fn check_x(d: &IncompData, x: f64) -> IncompResult<()> {
    if !(x >= d.x_min * (1.0 - INCOMP_EPSILON) && x <= d.x_max * (1.0 + INCOMP_EPSILON)) {
        return Err(IncompError::ConcentrationOutOfRange {
            x,
            x_min: d.x_min,
            x_max: d.x_max,
        });
    }
    Ok(())
}

/// CoolProp `calc_dhdpatTx`: `(∂h/∂p)_T = (1/ρ)(1 + (T/ρ) ∂ρ/∂T)`.
fn dhdp(t: f64, rho: f64, drho: f64) -> f64 {
    1.0 / rho * (1.0 + t / rho * drho)
}

/// CoolProp `calc_dsdpatTx`: `(∂s/∂p)_T = ρ⁻² ∂ρ/∂T`.
fn dsdp(rho: f64, drho: f64) -> f64 {
    1.0 / rho / rho * drho
}

/// CoolProp `baseExponential`: `exp(c0 / ((y − ybase) + c1) − c2)`,
/// linearised across a pole of the denominator.
fn base_exponential(c: &[f64; 3], y: f64, ybase: f64) -> f64 {
    let fnc = |x: f64| math::exp(c[0] / x - c[2]);
    let x_den = (y - ybase) + c[1];
    linearise_at_pole(fnc, x_den)
}

/// CoolProp `baseLogexponential`:
/// `exp(ln(1/x + 1/x²) · c1 + c2)` with `x = (y − ybase) + c0`.
fn base_logexponential(c: &[f64; 3], y: f64, ybase: f64) -> f64 {
    let fnc = |x: f64| math::exp(math::ln(1.0 / x + 1.0 / x / x) * c[1] + c[2]);
    let x_den = (y - ybase) + c[0];
    linearise_at_pole(fnc, x_den)
}

/// The guard both exponential forms share: within `±INCOMP_EPSILON` of
/// zero the function is replaced by the secant through `±(ε + δ)`.
fn linearise_at_pole(fnc: impl Fn(f64) -> f64, x_den: f64) -> f64 {
    let mut x_lo = -INCOMP_EPSILON;
    let mut x_hi = INCOMP_EPSILON;
    if x_den < x_lo || x_den > x_hi {
        return fnc(x_den);
    }
    x_lo -= INCOMP_DELTA;
    x_hi += INCOMP_DELTA;
    let f_lo = fnc(x_lo);
    let f_hi = fnc(x_hi);
    (f_hi - f_lo) / (x_hi - x_lo) * (x_den - x_lo) + f_lo
}

/// CoolProp `basePolyOffset`: `[offset, a0, a1, …]`, a polynomial in
/// `(y − offset)` for a column vector or in `(z − offset)` for a row vector.
/// The decoder only admits vectors with at least two entries.
fn base_poly_offset(m: &Mat, y: f64, z: f64) -> f64 {
    let offset = m.v[0];
    let input = if m.rows == 1 { z } else { y };
    eval1(&m.v[1..], input, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_parsing_follows_coolprop_forms() {
        assert_eq!(
            parse_incomp_name("INCOMP::MEG-30%").unwrap(),
            ("MEG", Some(0.3))
        );
        assert_eq!(parse_incomp_name("MEG[0.25]").unwrap(), ("MEG", Some(0.25)));
        assert_eq!(parse_incomp_name("INCOMP::T66").unwrap(), ("T66", None));
        assert!(parse_incomp_name("MEG[1.5]").is_err());
        assert!(parse_incomp_name("MEG-30x%").is_err());
        assert!(parse_incomp_name("MEG[0.3]x").is_err());
        assert!(parse_incomp_name("A-B-30%").is_err());
    }

    #[test]
    fn concentration_requirements() {
        assert!(matches!(
            IncompFluid::by_name("MEG"),
            Err(IncompError::MissingConcentration { .. })
        ));
        assert!(matches!(
            IncompFluid::by_name("T66[0.5]"),
            Err(IncompError::UnexpectedConcentration { .. })
        ));
        assert!(matches!(
            IncompFluid::by_name("MEG-70%"),
            Err(IncompError::ConcentrationOutOfRange { .. })
        ));
        assert!(matches!(
            IncompFluid::by_name("NoSuchFluid"),
            Err(IncompError::UnknownFluid(_))
        ));
        let f = IncompFluid::by_name("INCOMP::MEG-30%").unwrap();
        assert_eq!(f.canonical_name(), "INCOMP::MEG[0.3]");
        assert_eq!(
            IncompFluid::by_name(&f.canonical_name())
                .unwrap()
                .fraction(),
            0.3
        );
    }

    /// The analytic partials are the derivatives of the evaluated functions
    /// (central differences, step 1e-3 K / 1e3 Pa; agreement to 1e-7
    /// relative is the truncation + rounding level of the difference).
    #[test]
    fn partials_match_finite_differences() {
        for name in [
            "INCOMP::MEG-30%",
            "INCOMP::T66",
            "INCOMP::DEB",
            "INCOMP::AEG-40%",
        ] {
            let f = IncompFluid::by_name(name).unwrap();
            let (p, t) = (2.0e6, 0.5 * (f.t_min() + f.t_max()) + 0.123);
            let (dt, dp) = (1e-3, 1e3);
            type Get = fn(&IncompFluid, f64, f64) -> IncompResult<IncompPartials>;
            let cases: [(&str, Get); 4] = [
                ("rho", IncompFluid::density_partials),
                ("h", IncompFluid::enthalpy_partials),
                ("u", IncompFluid::internal_energy_partials),
                ("s", IncompFluid::entropy_partials),
            ];
            for (what, get) in cases {
                let v = |p, t| get(&f, p, t).unwrap().value;
                let a = get(&f, p, t).unwrap();
                let num_t = (v(p, t + dt) - v(p, t - dt)) / (2.0 * dt);
                let num_p = (v(p + dp, t) - v(p - dp, t)) / (2.0 * dp);
                let ok = |a: f64, n: f64| (a - n).abs() <= 1e-7 * a.abs().max(n.abs()) + 1e-15;
                assert!(ok(a.d_dt, num_t), "{name} d{what}/dT {} vs {num_t}", a.d_dt);
                assert!(ok(a.d_dp, num_p), "{name} d{what}/dp {} vs {num_p}", a.d_dp);
            }
        }
    }

    #[test]
    fn catalogue_lists_every_fluid_with_limits() {
        let cat = incomp_catalogue();
        assert_eq!(cat.len(), 126);
        assert_eq!(
            cat.iter()
                .filter(|e| e.basis == FractionBasis::Pure)
                .count(),
            74
        );
        let meg = cat.iter().find(|e| e.name == "MEG").unwrap();
        assert_eq!(meg.basis, FractionBasis::Mass);
        assert_eq!(
            (meg.t_min, meg.t_max, meg.x_min, meg.x_max),
            (173.15, 373.15, 0.0, 0.6)
        );
        assert!(meg.has_freezing_curve && meg.has_viscosity);
        for e in cat {
            let f = if e.basis == FractionBasis::Pure {
                IncompFluid::new(e.name, None)
            } else {
                IncompFluid::new(e.name, Some(0.5 * (e.x_min + e.x_max)))
            };
            assert!(f.is_ok(), "{}", e.name);
        }
    }
}
