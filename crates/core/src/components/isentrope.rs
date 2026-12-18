//! Isentropic expansion of a real fluid, shared by the two-phase injector
//! and the real-fluid nozzle.
//!
//! From a stagnation (or upstream) state (p₀, h₀) at entropy s₀, the
//! homogeneous-equilibrium mass flux at a lower pressure p is
//!
//! `G(p) = ρ(p, s₀) · √(2 (h₀ − h(p, s₀)))`,
//!
//! the energy equation for adiabatic, reversible flow with negligible inlet
//! velocity (Dyer et al., AIAA 2007-5702, eq. 29; for a gas, the same
//! relation gives the ideal-rocket mass flux of Sutton & Biblarz, *Rocket
//! Propulsion Elements*, 9th ed., Wiley 2017, ch. 3).  G has one maximum
//! below p₀: the critical (choked) mass flux.

use crate::fluids::{FluidError, FluidModel, FluidResult, PSState};
use crate::js_compat::js_max;

/// 1/φ for the golden-section search.
const INV_PHI: f64 = 0.618_033_988_749_894_9;

/// Relative width (of the upper bound) at which the golden-section search
/// stops.  Near the maximum G is flat, so the flux error is of the order of
/// the square of this width: far below every other error in the closure.
const SEARCH_REL_WIDTH: f64 = 1e-9;

/// Upper bound on golden-section iterations (0.618⁶⁰ ≈ 3e-13 of the
/// interval: never reached for a positive lower bound).
const SEARCH_MAX_ITER: usize = 60;

/// The maximum of `f` on `[a, b]` by golden-section search, as `(x, f(x))`.
/// `f` must be unimodal on the interval.  The end point `a` is compared too,
/// so a maximum there is returned exactly.
pub fn golden_max(
    mut f: impl FnMut(f64) -> FluidResult<f64>,
    a: f64,
    b: f64,
) -> FluidResult<(f64, f64)> {
    let f_a = f(a)?;
    if !(b > a) {
        return Ok((a, f_a));
    }
    let (mut lo, mut hi) = (a, b);
    let mut x1 = hi - INV_PHI * (hi - lo);
    let mut x2 = lo + INV_PHI * (hi - lo);
    let mut f1 = f(x1)?;
    let mut f2 = f(x2)?;
    for _ in 0..SEARCH_MAX_ITER {
        if hi - lo <= SEARCH_REL_WIDTH * hi.abs() {
            break;
        }
        if f1 < f2 {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + INV_PHI * (hi - lo);
            f2 = f(x2)?;
        } else {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - INV_PHI * (hi - lo);
            f1 = f(x1)?;
        }
    }
    let (x, fx) = if f1 >= f2 { (x1, f1) } else { (x2, f2) };
    Ok(if f_a >= fx { (a, f_a) } else { (x, fx) })
}

/// An isentrope through a stagnation state.
#[derive(Debug, Clone, Copy)]
pub struct Isentrope<'a> {
    pub fluid: &'a dyn FluidModel,
    /// Stagnation pressure \[Pa\].
    pub p0: f64,
    /// Stagnation enthalpy \[J/kg\].
    pub h0: f64,
    /// Entropy of the stagnation state [J/(kg·K)].
    pub s0: f64,
}

impl<'a> Isentrope<'a> {
    /// The isentrope through `(p0, h0)` of `fluid`.
    pub fn new(fluid: &'a dyn FluidModel, p0: f64, h0: f64) -> FluidResult<Self> {
        let s0 = fluid.reporting_ph(p0, h0).entropy.ok_or_else(|| {
            FluidError::property(format!(
                "no entropy at P={p0} Pa, h={h0} J/kg for the isentropic expansion"
            ))
        })?;
        Ok(Self { fluid, p0, h0, s0 })
    }

    /// Equilibrium state at `p` on the isentrope.
    pub fn state(&self, p: f64) -> FluidResult<PSState> {
        self.fluid.state_ps(p, self.s0)
    }

    /// Velocity \[m/s\] reached at `state`: √(2 (h₀ − h)), 0 when h ≥ h₀.
    pub fn velocity(&self, state: &PSState) -> f64 {
        (2.0 * js_max(self.h0 - state.h, 0.0)).sqrt()
    }

    /// Homogeneous-equilibrium mass flux \[kg/(m²·s)\] at `p`.
    pub fn mass_flux(&self, p: f64) -> FluidResult<f64> {
        if !(p < self.p0) {
            return Ok(0.0);
        }
        let st = self.state(p)?;
        Ok(st.rho * self.velocity(&st))
    }

    /// The critical (maximum) mass flux on `[p_low, p0]` as `(p*, G*)`.
    pub fn critical(&self, p_low: f64) -> FluidResult<(f64, f64)> {
        golden_max(|p| self.mass_flux(p), p_low, self.p0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_max_finds_an_interior_and_an_end_point_maximum() {
        // Hand check: f(x) = −(x − 2)² has its maximum at x = 2.
        let (x, fx) = golden_max(|x| Ok(-(x - 2.0) * (x - 2.0)), 0.0, 5.0).unwrap();
        assert!((x - 2.0).abs() < 1e-7, "{x}");
        assert!(fx.abs() < 1e-14);
        // Decreasing on [1, 3]: the maximum is the lower end, returned exactly.
        let (x, _) = golden_max(|x| Ok(-x), 1.0, 3.0).unwrap();
        assert_eq!(x, 1.0);
    }
}
