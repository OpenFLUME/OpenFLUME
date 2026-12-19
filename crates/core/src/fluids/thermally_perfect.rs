//! Thermally perfect gas: an ideal gas (`p = ρ R T`) whose specific heat
//! varies with temperature, for air and the lean combustion products of a
//! hydrocarbon fuel.
//!
//! # Species data
//!
//! Every species carries the NASA Glenn seven-term polynomial for cp(T)/R and
//! two integration constants on 200–1000 K and 1000–6000 K (McBride, Zehe &
//! Gordon, *NASA Glenn Coefficients for Calculating Thermodynamic Properties
//! of Individual Species*, NASA/TP-2002-211556, 2002; the coefficients are
//! those of the CEA library `thermo.inp`, [`super::nasa_species`]):
//!
//! ```text
//! cp/R  = a1 T⁻² + a2 T⁻¹ + a3 + a4 T + a5 T² + a6 T³ + a7 T⁴
//! H/RT  = −a1 T⁻² + a2 ln(T)/T + a3 + a4 T/2 + a5 T²/3 + a6 T³/4 + a7 T⁴/5 + b1/T
//! S°/R  = −a1 T⁻²/2 − a2 T⁻¹ + a3 ln T + a4 T + a5 T²/2 + a6 T³/3 + a7 T⁴/4 + b2
//! ```
//!
//! h and s° are the exact integrals of cp, so the isentrope of the gas is
//! exact: `s°(T₂) − s°(T₁) = R ln(p₂/p₁)`, with no constant-γ step.
//!
//! # Mixtures
//!
//! The mixture is ideal: its per-kilogram coefficients are the
//! mass-fraction-weighted species coefficients divided by the species molar
//! mass (every species shares the 1000 K interval break, so the mixture keeps
//! the polynomial form).  The entropy adds the ideal mixing term
//! `−R Σ xᵢ ln xᵢ`.
//!
//! * Dry air: mole fractions N₂ 0.78084, O₂ 0.209476, Ar 0.009365,
//!   CO₂ 0.000319, the composition of the CEA `Air` record (Gordon 1982, in
//!   NASA/TP-2002-211556).
//! * Lean products of a fuel CₘHₙ burnt completely with dry air at fuel–air
//!   mass ratio f: per mole of fuel, m CO₂ and n/2 H₂O form and m + n/4 O₂ is
//!   consumed.  Jet-A is C₁₂H₂₃, 167.31102 g/mol (the CEA `Jet-A(g)`
//!   record).  f is limited to the stoichiometric ratio (0.0682 for Jet-A).
//!
//! # Enthalpy datum
//!
//! h is the sensible enthalpy: zero at 298.15 K for every composition.  On
//! this datum the energy balance of a burner is
//! `ṁ_air h_air + ṁ_f (η LHV + h_f) = (ṁ_air + ṁ_f) h_products`, the form of
//! NASA T-MATS (Chapman et al., NASA/TM-2014-218410, eq. 3) and of
//! Walsh & Fletcher, *Gas Turbine Performance*, 2nd ed., Blackwell 2004,
//! §3.5, with the lower heating value at 298.15 K.
//!
//! # Validity
//!
//! The polynomials hold on 200–6000 K, the box the model declares
//! ([`FluidModel::limits`]).  Outside it cp is held at the end value and h, s°
//! continue as its exact integrals, so every evaluation stays finite and C¹.
//!
//! # Transport
//!
//! Viscosity and conductivity follow Sutherland's law with the air constants
//! of White, *Viscous Fluid Flow*, 3rd ed., McGraw-Hill 2006, Tables 1-2 and
//! 1-3 (μ₀ = 1.716e-5 Pa·s, S = 111 K; k₀ = 0.0241 W/(m·K), S = 194 K; both
//! at T₀ = 273 K; ±2 % for air on 170–1900 K).  The same constants serve the
//! products: lean products are over 70 % N₂ by mass, and the transport
//! properties enter only friction and convection, never the cycle.

use std::any::Any;

use super::{
    FluidCapabilities, FluidError, FluidLimits, FluidMetadata, FluidModel, FluidPhase, FluidResult,
    PHDerivatives, PHState, PSState, PTState, PTStateDual, PropertyBackend, ReportingPropertiesPH,
    ReportingProperty, TransportProps,
};
use crate::dual::Dual;
use crate::js_compat::{js_max, js_min};
use crate::math::DetMath;
use crate::scalar::Scalar;

/// Universal gas constant \[J/(mol·K)\] the NASA Glenn coefficients were fit
/// with (NASA/TP-2002-211556, Cohen & Taylor 1987; the value of CEA's
/// `gas_constant`).
pub const R_NASA: f64 = 8.314_51;

/// Standard-state pressure of the NASA Glenn entropies \[Pa\] (1 bar).
pub const P_STANDARD: f64 = 1.0e5;

/// Datum of the sensible enthalpy \[K\].
pub const T_DATUM: f64 = 298.15;

/// Interval break of every shipped species \[K\].
const T_BREAK: f64 = 1000.0;
/// Validity box of the polynomials \[K\].
pub const T_MIN: f64 = 200.0;
pub const T_MAX: f64 = 6000.0;

/// Pressure box the model declares \[Pa\]: wide, because the gas law holds
/// at any pressure; the bounds only keep a Newton iterate finite.
const P_MIN: f64 = 1.0;
const P_MAX: f64 = 1.0e9;

/// Iterations of the T(h), T(u) and T(s) inversions.  cp varies by a few
/// percent per 100 K, so Newton converges quadratically from the first step
/// (under 8 steps from the datum to 6000 K); bisection steps, taken only
/// when a Newton step leaves the bracket, halve it.  100 is a cap that is
/// never reached for a target inside the bracket.
const INVERT_MAX_ITER: usize = 100;
/// Bracket of the inversions \[K\]: wide enough for any state a Newton
/// iterate of the network solver visits.
const BRACKET_T_MIN: f64 = 1.0;
const BRACKET_T_MAX: f64 = 1.0e8;
/// Relative temperature step at which an inversion stops.
const INVERT_REL_TOL: f64 = 1e-14;

/// Sutherland's law for air (White 2006, Tables 1-2 and 1-3).
const MU_0: f64 = 1.716e-5;
const MU_S: f64 = 111.0;
const K_0: f64 = 0.0241;
const K_S: f64 = 194.0;
const SUTHERLAND_T0: f64 = 273.0;

/// One temperature interval of a NASA Glenn polynomial: cp/R coefficients
/// `a1..a7` and the integration constants `b1` (H/R) and `b2` (S/R).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NasaInterval {
    pub t_min: f64,
    pub t_max: f64,
    pub a: [f64; 7],
    pub b: [f64; 2],
}

/// A gas species: name, molar mass \[kg/mol\] and its two intervals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NasaSpecies {
    pub name: &'static str,
    pub molar_mass: f64,
    pub intervals: [NasaInterval; 2],
}

/// Molar composition of dry air (the CEA `Air` record, Gordon 1982).
pub const DRY_AIR: [(NasaSpecies, f64); 4] = [
    (super::nasa_species::N2, 0.78084),
    (super::nasa_species::O2, 0.209476),
    (super::nasa_species::AR, 0.009365),
    (super::nasa_species::CO2, 0.000319),
];

/// A hydrocarbon fuel whose lean combustion products the model represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TpgFuel {
    /// Jet-A, C₁₂H₂₃ (CEA `Jet-A(g)`).
    JetA,
}

impl TpgFuel {
    pub const ALL: [TpgFuel; 1] = [TpgFuel::JetA];

    /// The persisted (`params.fuel`) name.
    pub fn as_str(self) -> &'static str {
        match self {
            TpgFuel::JetA => "jetA",
        }
    }

    pub fn from_name(name: &str) -> Option<TpgFuel> {
        TpgFuel::ALL.into_iter().find(|f| f.as_str() == name)
    }

    /// Carbon and hydrogen atoms per molecule.
    pub fn formula(self) -> (f64, f64) {
        match self {
            TpgFuel::JetA => (12.0, 23.0),
        }
    }

    /// Molar mass \[kg/mol\].
    pub fn molar_mass(self) -> f64 {
        match self {
            TpgFuel::JetA => 167.311_02e-3,
        }
    }

    /// Stoichiometric fuel–air mass ratio with dry air.
    pub fn stoichiometric_far(self) -> f64 {
        let (c, h) = self.formula();
        let o2_per_fuel = c + h / 4.0;
        let x_o2 = DRY_AIR[1].1;
        x_o2 * self.molar_mass() / (o2_per_fuel * dry_air_molar_mass())
    }
}

/// Molar mass of dry air \[kg/mol\].
pub fn dry_air_molar_mass() -> f64 {
    let (mut num, mut den) = (0.0, 0.0);
    for (s, x) in DRY_AIR {
        num += x * s.molar_mass;
        den += x;
    }
    num / den
}

/// Per-kilogram polynomial of one interval of a mixture: `cp = Σ aₖ T^(k−3)`
/// in J/(kg·K) (k = 1..7), `h` and `s°` with the integration constants.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MixInterval {
    a: [f64; 7],
    /// Constant of h \[J/kg\] (sensible datum applied).
    b1: f64,
    /// Constant of s° \[J/(kg·K)\] (mixing entropy included).
    b2: f64,
}

/// Which polynomial piece serves a temperature.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Piece {
    Low,
    High,
    /// Below [`T_MIN`] or above [`T_MAX`]: constant cp from this end.
    Below,
    Above,
}

/// The thermally perfect gas model (`thermallyPerfectGas`).
#[derive(Debug, Clone, PartialEq)]
pub struct ThermallyPerfectGas {
    /// Specific gas constant \[J/(kg·K)\].
    r: f64,
    /// Mixture molar mass \[kg/mol\].
    molar_mass: f64,
    intervals: [MixInterval; 2],
    /// Fuel–air mass ratio of the composition (0 for air).
    far: f64,
    fuel: TpgFuel,
    /// Species and mole fractions, for reporting and tests.
    species: Vec<(&'static str, f64)>,
}

impl ThermallyPerfectGas {
    /// A mixture of `species` at the given mole fractions (normalized).
    pub fn from_mole_fractions(species: &[(NasaSpecies, f64)]) -> Self {
        Self::build(species, 0.0, TpgFuel::JetA)
    }

    /// Dry air.
    pub fn air() -> Self {
        Self::build(&DRY_AIR, 0.0, TpgFuel::JetA)
    }

    /// Products of the complete combustion of `fuel` with dry air at
    /// fuel–air mass ratio `far` (0 gives dry air).  `far` is clamped to
    /// `[0, f_stoich]`; validation rejects a value outside.
    pub fn combustion_products(fuel: TpgFuel, far: f64) -> Self {
        let f = js_min(js_max(far, 0.0), fuel.stoichiometric_far());
        let (c, h) = fuel.formula();
        // Moles per mole of air.
        let n_fuel = f * dry_air_molar_mass() / fuel.molar_mass();
        let mut mix: Vec<(NasaSpecies, f64)> = DRY_AIR.to_vec();
        let add = |mix: &mut Vec<(NasaSpecies, f64)>, sp: NasaSpecies, dn: f64| {
            if let Some(e) = mix.iter_mut().find(|(s, _)| s.name == sp.name) {
                e.1 += dn;
            } else {
                mix.push((sp, dn));
            }
        };
        add(&mut mix, super::nasa_species::CO2, c * n_fuel);
        add(&mut mix, super::nasa_species::H2O, 0.5 * h * n_fuel);
        add(&mut mix, super::nasa_species::O2, -(c + 0.25 * h) * n_fuel);
        mix.retain(|(_, n)| *n > 0.0);
        Self::build(&mix, f, fuel)
    }

    fn build(species: &[(NasaSpecies, f64)], far: f64, fuel: TpgFuel) -> Self {
        let total: f64 = species.iter().map(|(_, x)| *x).sum();
        let molar_mass: f64 = species.iter().map(|(s, x)| x / total * s.molar_mass).sum();
        let r = R_NASA / molar_mass;
        let mut intervals = [MixInterval {
            a: [0.0; 7],
            b1: 0.0,
            b2: 0.0,
        }; 2];
        let mut mixing = 0.0;
        for (s, x) in species {
            let x = x / total;
            if x.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                continue;
            }
            // Mass fraction over molar mass = x / M_mix: the per-kilogram
            // weight of the species' per-mole coefficients.
            let w = x / molar_mass * R_NASA;
            for (k, iv) in s.intervals.iter().enumerate() {
                debug_assert!(iv.t_max == T_BREAK || iv.t_min == T_BREAK);
                for j in 0..7 {
                    intervals[k].a[j] += w * iv.a[j];
                }
                intervals[k].b1 += w * iv.b[0];
                intervals[k].b2 += w * iv.b[1];
            }
            mixing -= x * x.dln();
        }
        for iv in &mut intervals {
            iv.b2 += r * mixing;
        }
        let mut gas = Self {
            r,
            molar_mass,
            intervals,
            far,
            fuel,
            species: species.iter().map(|(s, x)| (s.name, x / total)).collect(),
        };
        // Sensible datum: h(298.15 K) = 0 on both pieces (the pieces agree
        // there to the fit's continuity; shifting both by the low piece's
        // value keeps their junction at 1000 K as published).
        let h_datum = gas.h_piece(T_DATUM, Piece::Low);
        for iv in &mut gas.intervals {
            iv.b1 -= h_datum;
        }
        // The published pieces meet at 1000 K to within ~1e-9 relative in
        // h and s.  Shifting the upper piece's constants by that residue
        // makes h and s continuous, so the inversions have a root for every
        // target; the shift is far below the accuracy of the fits.
        let (lo, hi) = (gas.intervals[0], gas.intervals[1]);
        gas.intervals[1].b1 += gas.h_poly(T_BREAK, &lo) - gas.h_poly(T_BREAK, &hi);
        gas.intervals[1].b2 += gas.s_poly(T_BREAK, &lo) - gas.s_poly(T_BREAK, &hi);
        gas
    }

    /// Specific gas constant \[J/(kg·K)\].
    pub fn gas_constant(&self) -> f64 {
        self.r
    }

    /// Molar mass \[kg/mol\].
    pub fn molar_mass(&self) -> f64 {
        self.molar_mass
    }

    /// Fuel–air mass ratio of the composition.
    pub fn fuel_air_ratio(&self) -> f64 {
        self.far
    }

    pub fn fuel(&self) -> TpgFuel {
        self.fuel
    }

    /// Species names and mole fractions.
    pub fn mole_fractions(&self) -> &[(&'static str, f64)] {
        &self.species
    }

    fn piece(t: f64) -> Piece {
        if t < T_MIN {
            Piece::Below
        } else if t < T_BREAK {
            Piece::Low
        } else if t <= T_MAX {
            Piece::High
        } else {
            Piece::Above
        }
    }

    fn cp_poly<S: Scalar>(&self, t: S, iv: &MixInterval) -> S {
        let a = &iv.a;
        let inv = t.recip();
        inv * inv * a[0]
            + inv * a[1]
            + a[2]
            + t * (S::constant(a[3]) + t * (S::constant(a[4]) + t * (S::constant(a[5]) + t * a[6])))
    }

    fn h_poly<S: Scalar>(&self, t: S, iv: &MixInterval) -> S {
        let a = &iv.a;
        let inv = t.recip();
        -(inv * a[0])
            + t.ln() * a[1]
            + t * (S::constant(a[2])
                + t * (S::constant(a[3] / 2.0)
                    + t * (S::constant(a[4] / 3.0)
                        + t * (S::constant(a[5] / 4.0) + t * (a[6] / 5.0)))))
            + iv.b1
    }

    fn s_poly<S: Scalar>(&self, t: S, iv: &MixInterval) -> S {
        let a = &iv.a;
        let inv = t.recip();
        -(inv * inv * (a[0] / 2.0)) - inv * a[1]
            + t.ln() * a[2]
            + t * (S::constant(a[3])
                + t * (S::constant(a[4] / 2.0) + t * (S::constant(a[5] / 3.0) + t * (a[6] / 4.0))))
            + iv.b2
    }

    fn h_piece(&self, t: f64, piece: Piece) -> f64 {
        match piece {
            Piece::Low => self.h_poly(t, &self.intervals[0]),
            _ => self.h_poly(t, &self.intervals[1]),
        }
    }

    /// cp(T) \[J/(kg·K)\].
    pub fn cp<S: Scalar>(&self, t: S) -> S {
        match Self::piece(t.value()) {
            Piece::Low => self.cp_poly(t, &self.intervals[0]),
            Piece::High => self.cp_poly(t, &self.intervals[1]),
            Piece::Below => S::constant(self.cp_poly(T_MIN, &self.intervals[0])),
            Piece::Above => S::constant(self.cp_poly(T_MAX, &self.intervals[1])),
        }
    }

    /// dcp/dT \[J/(kg·K²)\].
    pub fn dcp_dt(&self, t: f64) -> f64 {
        match Self::piece(t) {
            Piece::Below | Piece::Above => 0.0,
            _ => self.cp(crate::dual::variable(t)).d,
        }
    }

    /// Sensible enthalpy h(T) \[J/kg\], zero at 298.15 K.
    pub fn enthalpy<S: Scalar>(&self, t: S) -> S {
        match Self::piece(t.value()) {
            Piece::Low => self.h_poly(t, &self.intervals[0]),
            Piece::High => self.h_poly(t, &self.intervals[1]),
            Piece::Below => {
                let iv = &self.intervals[0];
                (t - T_MIN) * self.cp_poly(T_MIN, iv) + self.h_poly(T_MIN, iv)
            }
            Piece::Above => {
                let iv = &self.intervals[1];
                (t - T_MAX) * self.cp_poly(T_MAX, iv) + self.h_poly(T_MAX, iv)
            }
        }
    }

    /// Standard-state entropy s°(T) at 1 bar \[J/(kg·K)\], mixing term
    /// included.
    pub fn standard_entropy<S: Scalar>(&self, t: S) -> S {
        match Self::piece(t.value()) {
            Piece::Low => self.s_poly(t, &self.intervals[0]),
            Piece::High => self.s_poly(t, &self.intervals[1]),
            Piece::Below => {
                let iv = &self.intervals[0];
                (t / T_MIN).ln() * self.cp_poly(T_MIN, iv) + self.s_poly(T_MIN, iv)
            }
            Piece::Above => {
                let iv = &self.intervals[1];
                (t / T_MAX).ln() * self.cp_poly(T_MAX, iv) + self.s_poly(T_MAX, iv)
            }
        }
    }

    /// Entropy s(T, p) \[J/(kg·K)\].
    pub fn entropy<S: Scalar>(&self, t: S, p: S) -> S {
        self.standard_entropy(t) - (p / P_STANDARD).ln() * self.r
    }

    /// Heat-capacity ratio γ(T) = cp/(cp − R).
    pub fn gamma<S: Scalar>(&self, t: S) -> S {
        let cp = self.cp(t);
        cp / (cp - self.r)
    }

    /// Speed of sound √(γ R T) \[m/s\] (exact for a thermally perfect gas:
    /// (∂p/∂ρ)_s = γ R T).
    pub fn speed_of_sound(&self, t: f64) -> f64 {
        (self.gamma(t) * self.r * t).sqrt()
    }

    /// Dynamic viscosity \[Pa·s\] (Sutherland).
    pub fn viscosity(&self, t: f64) -> f64 {
        sutherland(MU_0, MU_S, t)
    }

    /// Thermal conductivity \[W/(m·K)\] (Sutherland).
    pub fn conductivity(&self, t: f64) -> f64 {
        sutherland(K_0, K_S, t)
    }

    /// `f(T) = target` for a strictly increasing `f` with derivative
    /// `f'` (`f` returns both): Newton, safeguarded by bisection on a
    /// bracket, so it converges for every target the function reaches.
    fn invert(&self, what: &str, target: f64, f: impl Fn(f64) -> (f64, f64)) -> FluidResult<f64> {
        let fail = || {
            FluidError::property(format!(
                "thermally perfect gas: no temperature for {what} {target}"
            ))
        };
        if !target.is_finite() {
            return Err(fail());
        }
        let (mut lo, mut hi) = (BRACKET_T_MIN, 2.0 * T_MAX);
        if f(lo).0 > target {
            return Err(fail());
        }
        while f(hi).0 < target {
            lo = hi;
            hi *= 2.0;
            if hi > BRACKET_T_MAX {
                return Err(fail());
            }
        }
        // Start from the constant-cp estimate about the datum.
        let (f0, d0) = f(T_DATUM);
        let mut t = T_DATUM + (target - f0) / d0;
        if !(t > lo && t < hi) {
            t = 0.5 * (lo + hi);
        }
        for _ in 0..INVERT_MAX_ITER {
            let (v, d) = f(t);
            if v < target {
                lo = t;
            } else {
                hi = t;
            }
            let newton = t - (v - target) / d;
            let next = if newton > lo && newton < hi {
                newton
            } else {
                0.5 * (lo + hi)
            };
            if (next - t).abs() <= INVERT_REL_TOL * t || hi - lo <= INVERT_REL_TOL * t {
                return Ok(next);
            }
            t = next;
        }
        Err(fail())
    }

    /// T from the sensible enthalpy \[K\].
    pub fn temperature_from_h(&self, h: f64) -> FluidResult<f64> {
        self.invert("enthalpy", h, |t| (self.enthalpy(t), self.cp(t)))
    }

    /// T from u = h − R T \[K\].
    fn temperature_from_u(&self, u: f64) -> FluidResult<f64> {
        self.invert("internal energy", u, |t| {
            (self.enthalpy(t) - self.r * t, self.cp(t) - self.r)
        })
    }

    /// T at which s(T, p) = s \[K\].
    pub fn temperature_from_ps(&self, p: f64, s: f64) -> FluidResult<f64> {
        let target = s + self.r * (p / P_STANDARD).dln();
        self.invert("entropy", target, |t| {
            (self.standard_entropy(t), self.cp(t) / t)
        })
    }

    /// Temperature at `p_out` on the isentrope through `(t_in, p_in)`, in
    /// the evaluation scalar.  The value comes from Newton on
    /// `s°(T) = s°(T_in) + R ln(p_out/p_in)`; one more Newton correction in
    /// `S` carries the exact implicit derivative
    /// `dT = (ds°_in + R d ln(p_out/p_in)) / (cp(T)/T)`.
    pub fn isentropic_temperature<S: Scalar>(&self, t_in: S, p_in: S, p_out: S) -> FluidResult<S> {
        let target = self.standard_entropy(t_in) + (p_out / p_in).ln() * self.r;
        let t = self.invert("entropy", target.value(), |t| {
            (self.standard_entropy(t), self.cp(t) / t)
        })?;
        let slope = self.cp(t) / t;
        Ok((target - self.standard_entropy(t)) / slope + t)
    }

    /// Isentropic enthalpy change from `(t_in, p_in)` to `p_out` \[J/kg\]
    /// (negative for an expansion), in the evaluation scalar.
    pub fn isentropic_dh<S: Scalar>(&self, t_in: S, p_in: S, p_out: S) -> FluidResult<S> {
        let t_out = self.isentropic_temperature(t_in, p_in, p_out)?;
        Ok(self.enthalpy(t_out) - self.enthalpy(t_in))
    }

    fn density(&self, p: f64, t: f64) -> f64 {
        p / (self.r * t)
    }

    fn h_bounds(&self) -> (f64, f64) {
        (self.enthalpy(T_MIN), self.enthalpy(T_MAX))
    }
}

fn sutherland(c0: f64, s: f64, t: f64) -> f64 {
    let t = js_max(t, 1.0);
    c0 * (t / SUTHERLAND_T0).dpowf(1.5) * (SUTHERLAND_T0 + s) / (t + s)
}

/// Capabilities of [`ThermallyPerfectGas`]: no dome, enthalpy carried as the
/// energy unknown (cp varies, so h is not a fixed multiple of T), a validity
/// box (the polynomial range), exact closed-form partials.
pub const TPG_FLUID_CAPABILITIES: FluidCapabilities = FluidCapabilities {
    two_phase: false,
    enthalpy_state: true,
    saturation: false,
    bounded: true,
    derivatives_ph: true,
    dual_pt: true,
};

impl FluidModel for ThermallyPerfectGas {
    /// `ideal_gas` is `None`: the constant-γ closures (choked-orifice
    /// formula, ideal-rocket nozzle, cp·T·(PR^((γ−1)/γ) − 1) isentrope) do
    /// not apply.  The components take the general isentrope through
    /// [`FluidModel::state_ps`] or the exact
    /// [`ThermallyPerfectGas::isentropic_dh`] instead.
    fn metadata(&self) -> FluidMetadata<'_> {
        FluidMetadata {
            name: None,
            backend: PropertyBackend::Analytic,
            critical_pressure: f64::INFINITY,
            critical_temperature: f64::INFINITY,
            ideal_gas: None,
        }
    }

    fn capabilities(&self) -> FluidCapabilities {
        TPG_FLUID_CAPABILITIES
    }

    fn limits(&self) -> Option<FluidLimits> {
        let (hmin, hmax) = self.h_bounds();
        Some(FluidLimits {
            pmin: P_MIN,
            pmax: P_MAX,
            hmin,
            hmax,
            tmin: T_MIN,
            tmax: T_MAX,
        })
    }

    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        if !p.is_finite() || !h.is_finite() {
            return (p, h);
        }
        let (hmin, hmax) = self.h_bounds();
        (
            js_max(P_MIN, js_min(P_MAX, p)),
            js_max(hmin, js_min(hmax, h)),
        )
    }

    fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64) {
        if !p.is_finite() || !t.is_finite() {
            return (p, t);
        }
        (
            js_max(P_MIN, js_min(P_MAX, p)),
            js_max(T_MIN, js_min(T_MAX, t)),
        )
    }

    fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState> {
        let h = self.enthalpy(t);
        let cp = self.cp(t);
        Ok(PTState {
            rho: self.density(p, t),
            h,
            u: h - self.r * t,
            cp,
            cv: cp - self.r,
            mu: self.viscosity(t),
        })
    }

    fn state_pt_dual(&self, p: Dual, t: f64) -> FluidResult<PTStateDual> {
        Ok(PTStateDual {
            rho: crate::dual::div(p, crate::dual::constant(self.r * t)),
            mu: crate::dual::constant(self.viscosity(t)),
        })
    }

    fn transport_pt(&self, p: f64, t: f64) -> FluidResult<TransportProps> {
        Ok(TransportProps {
            rho: self.density(p, t),
            mu: self.viscosity(t),
            cp: self.cp(t),
            k: self.conductivity(t),
        })
    }

    fn reporting_pt(&self, p: f64, t: f64, prop: ReportingProperty) -> FluidResult<f64> {
        Ok(match prop {
            ReportingProperty::Entropy => self.entropy(t, p),
            ReportingProperty::SpeedOfSound => self.speed_of_sound(t),
            ReportingProperty::ThermalConductivity => self.conductivity(t),
        })
    }

    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let t = self.temperature_from_h(h)?;
        Ok(PHState {
            t,
            rho: self.density(p, t),
            quality: None,
            mu: self.viscosity(t),
            k: Some(self.conductivity(t)),
            cp: Some(self.cp(t)),
            phase: FluidPhase::Vapor,
        })
    }

    fn internal_energy_ph(&self, _p: f64, h: f64) -> FluidResult<f64> {
        let t = self.temperature_from_h(h)?;
        Ok(h - self.r * t)
    }

    /// T = T(h) and ρ = p/(R T):
    /// `(∂T/∂h)_p = 1/cp`, `(∂T/∂p)_h = 0`, `(∂ρ/∂p)_h = 1/(R T)`,
    /// `(∂ρ/∂h)_p = −ρ/(T cp)`, `(∂cp/∂h)_p = cp′(T)/cp`.
    fn derivatives_ph(&self, p: f64, h: f64) -> FluidResult<PHDerivatives> {
        let t = self.temperature_from_h(h)?;
        let cp = self.cp(t);
        let rho = self.density(p, t);
        Ok(PHDerivatives {
            drho_dp_h: 1.0 / (self.r * t),
            drho_dh_p: -rho / (t * cp),
            dt_dp_h: 0.0,
            dt_dh_p: 1.0 / cp,
            dcp_dp_h: Some(0.0),
            dcp_dh_p: Some(self.dcp_dt(t) / cp),
            phase: FluidPhase::Vapor,
        })
    }

    fn reporting_ph(&self, p: f64, h: f64) -> ReportingPropertiesPH {
        let Ok(t) = self.temperature_from_h(h) else {
            return ReportingPropertiesPH::default();
        };
        let cp = self.cp(t);
        ReportingPropertiesPH {
            internal_energy: Some(h - self.r * t),
            entropy: Some(self.entropy(t, p)),
            specific_heat: Some(cp),
            cv: Some(cp - self.r),
            thermal_conductivity: Some(self.conductivity(t)),
            speed_of_sound: Some(self.speed_of_sound(t)),
        }
    }

    fn temperature_from_enthalpy(&self, _p: f64, h: f64) -> FluidResult<f64> {
        self.temperature_from_h(h)
    }

    fn temperature_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        self.temperature_from_u(u)
    }

    fn enthalpy_from_internal_energy(&self, _p: f64, u: f64) -> FluidResult<f64> {
        let t = self.temperature_from_u(u)?;
        Ok(self.enthalpy(t))
    }

    fn state_ps(&self, p: f64, s: f64) -> FluidResult<PSState> {
        let t = self.temperature_from_ps(p, s)?;
        Ok(PSState {
            t,
            rho: self.density(p, t),
            h: self.enthalpy(t),
            quality: None,
            speed_of_sound: Some(self.speed_of_sound(t)),
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sensible_datum_is_zero_at_298_k_for_every_composition() {
        // Definition of the datum: h(298.15 K) = 0 exactly (to rounding).
        for far in [0.0, 0.01, 0.03, 0.06] {
            let g = ThermallyPerfectGas::combustion_products(TpgFuel::JetA, far);
            assert!(g.enthalpy(T_DATUM).abs() < 1e-9, "far {far}");
        }
    }

    #[test]
    fn jet_a_stoichiometric_ratio_matches_the_hand_calculation() {
        // C12H23 + 17.75 O2: f_st = x_O2 M_f / (17.75 M_air)
        // = 0.209476 · 167.31102 / (17.75 · 28.96512) = 0.068169.
        let f = TpgFuel::JetA.stoichiometric_far();
        assert!((f - 0.068169).abs() < 2e-6, "{f}");
    }

    #[test]
    fn products_conserve_mass_and_atoms() {
        // Per mole of air at f = 0.03: n_f = f M_air / M_f, CO2 + 12 n_f,
        // H2O 11.5 n_f, O2 − 17.75 n_f; the molar mass follows from the
        // element balance (mass of air + fuel over the product moles).
        let f = 0.03;
        let g = ThermallyPerfectGas::combustion_products(TpgFuel::JetA, f);
        let m_air = dry_air_molar_mass();
        let n_f = f * m_air / TpgFuel::JetA.molar_mass();
        let moles = 1.0 + (12.0 + 11.5 - 17.75) * n_f;
        let m_mix = m_air * (1.0 + f) / moles;
        assert!((g.molar_mass() / m_mix - 1.0).abs() < 1e-12);
    }

    #[test]
    fn inversions_round_trip() {
        let g = ThermallyPerfectGas::combustion_products(TpgFuel::JetA, 0.02);
        for t in [150.0, 250.0, 999.0, 1000.0, 1700.0, 5900.0, 6500.0] {
            let h = g.enthalpy(t);
            assert!((g.temperature_from_h(h).unwrap() / t - 1.0).abs() < 1e-13);
            let s = g.entropy(t, 3.0e5);
            assert!((g.temperature_from_ps(3.0e5, s).unwrap() / t - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn isentropic_temperature_carries_the_implicit_derivative() {
        // Central difference of the f64 path, step 1e-3 K (truncation
        // O(1e-9) relative for these smooth polynomials).
        let g = ThermallyPerfectGas::air();
        let (t_in, p_in, p_out) = (700.0, 2.0e6, 4.0e5);
        let d = g
            .isentropic_temperature(
                crate::dual::variable(t_in),
                crate::dual::constant(p_in),
                crate::dual::constant(p_out),
            )
            .unwrap();
        let fd = (g.isentropic_temperature(t_in + 1e-3, p_in, p_out).unwrap()
            - g.isentropic_temperature(t_in - 1e-3, p_in, p_out).unwrap())
            / 2e-3;
        assert!((d.d / fd - 1.0).abs() < 1e-7, "{} vs {fd}", d.d);
    }
}
