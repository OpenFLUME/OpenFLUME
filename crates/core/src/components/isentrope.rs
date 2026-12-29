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
use crate::math::DetMath;

/// 1/φ for the golden-section search.
const INV_PHI: f64 = 0.618_033_988_749_894_9;

/// Relative width (of the upper bound) at which the golden-section search
/// stops.  Near the maximum G is flat, so the flux error is of the order of
/// the square of this width: far below every other error in the closure.
const SEARCH_REL_WIDTH: f64 = 1e-9;

/// Upper bound on golden-section iterations (0.618⁶⁰ ≈ 3e-13 of the
/// interval: never reached for a positive lower bound).
const SEARCH_MAX_ITER: usize = 60;

/// Width in ln p at which the sonic-point root of
/// [`Isentrope::sonic_critical`] stops: p* to 1e-12 relative.  G is flat
/// there, so G* is exact to the square of this width.
const SONIC_LN_P_TOL: f64 = 1e-12;

/// Upper bound on Brent iterations of the sonic-point root (it converges
/// superlinearly in fewer than ten from a factor-of-two bracket).
const SONIC_MAX_ITER: usize = 60;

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

    /// The critical mass flux as [`critical`](Self::critical) finds it, at
    /// the sonic point of the isentrope.  Along it `∂G/∂p|s = (u² − a²) /
    /// (a² u)`, so the maximum of G is where the velocity reaches the speed
    /// of sound: the root of `F(ln p) = 2 (h₀ − h) − a²`, bracketed by
    /// halving p from p₀ and closed by Brent's method to
    /// 1e-12 in ln p.  About ten flashes instead of the search's
    /// fifty; G* agrees with the search's to the square of the bracket
    /// width.  An isentrope that reaches the dome (no speed of sound) or no
    /// sonic point above `p_low` takes the search.
    pub fn sonic_critical(&self, p_low: f64) -> FluidResult<(f64, f64)> {
        match self.sonic_pressure(p_low)? {
            Some(p) => Ok((p, self.mass_flux(p)?)),
            None => self.critical(p_low),
        }
    }

    /// `F(ln p)` of [`sonic_critical`](Self::sonic_critical); `None` without
    /// a speed of sound.
    fn sonic_residual(&self, x: f64) -> FluidResult<Option<f64>> {
        let st = self.state(x.dexp())?;
        Ok(st.speed_of_sound.map(|a| 2.0 * (self.h0 - st.h) - a * a))
    }

    fn sonic_pressure(&self, p_low: f64) -> FluidResult<Option<f64>> {
        if !(p_low > 0.0 && p_low < self.p0) {
            return Ok(None);
        }
        let x_low = p_low.dln();
        let mut b = self.p0.dln();
        let Some(mut fb) = self.sonic_residual(b)? else {
            return Ok(None);
        };
        if !(fb < 0.0) {
            return Ok(None);
        }
        // Bracket: F < 0 at p₀ (at rest), F > 0 once supersonic.
        let mut a = b;
        let mut fa = fb;
        while fa < 0.0 {
            b = a;
            fb = fa;
            if a <= x_low {
                return Ok(None);
            }
            a = js_max(a - core::f64::consts::LN_2, x_low);
            match self.sonic_residual(a)? {
                Some(f) => fa = f,
                None => return Ok(None),
            }
        }
        if !fa.is_finite() {
            return Ok(None);
        }
        // Brent's method (Brent, *Algorithms for Minimization without
        // Derivatives*, Prentice-Hall 1973, ch. 4, `zero`).
        let (mut c, mut fc) = (a, fa);
        let mut d = b - a;
        let mut e = d;
        for _ in 0..SONIC_MAX_ITER {
            if (fb > 0.0) == (fc > 0.0) {
                c = a;
                fc = fa;
                d = b - a;
                e = d;
            }
            if fc.abs() < fb.abs() {
                a = b;
                b = c;
                c = a;
                fa = fb;
                fb = fc;
                fc = fa;
            }
            let tol = 0.5 * SONIC_LN_P_TOL;
            let m = 0.5 * (c - b);
            if m.abs() <= tol || fb == 0.0 {
                break;
            }
            if e.abs() >= tol && fa.abs() > fb.abs() {
                let s = fb / fa;
                let (mut p, mut q);
                if a == c {
                    p = 2.0 * m * s;
                    q = 1.0 - s;
                } else {
                    let qa = fa / fc;
                    let r = fb / fc;
                    p = s * (2.0 * m * qa * (qa - r) - (b - a) * (r - 1.0));
                    q = (qa - 1.0) * (r - 1.0) * (s - 1.0);
                }
                if p > 0.0 {
                    q = -q;
                } else {
                    p = -p;
                }
                if 2.0 * p < (3.0 * m * q - (tol * q).abs()).min((e * q).abs()) {
                    e = d;
                    d = p / q;
                } else {
                    d = m;
                    e = m;
                }
            } else {
                d = m;
                e = m;
            }
            a = b;
            fa = fb;
            b += if d.abs() > tol { d } else { tol.copysign(m) };
            match self.sonic_residual(b)? {
                Some(f) => fb = f,
                None => return Ok(None),
            }
        }
        Ok(Some(b.dexp()))
    }

    /// `(∂s₀/∂p₀, ∂s₀/∂h₀)` of the stagnation entropy, from the Gibbs
    /// relation `T ds = dh − dp/ρ`: `(−1/(ρ₀T₀), 1/T₀)`.
    pub fn entropy_partials(&self) -> FluidResult<(f64, f64)> {
        let st = self.fluid.state_ph(self.p0, self.h0)?;
        Ok((-1.0 / (st.rho * st.t), 1.0 / st.t))
    }

    /// `(∂h/∂p₀, ∂h/∂h₀, ∂h/∂p)` of the enthalpy `h(p, s₀)` of `state`, the
    /// state at `p` on the isentrope.  Along an isobar `∂h/∂s = T`, along
    /// the isentrope `∂h/∂p = 1/ρ`.
    pub fn enthalpy_partials(&self, state: &PSState) -> FluidResult<[f64; 3]> {
        let (ds_dp0, ds_dh0) = self.entropy_partials()?;
        Ok([state.t * ds_dp0, state.t * ds_dh0, 1.0 / state.rho])
    }

    /// `(∂G/∂p₀, ∂G/∂h₀, ∂G/∂p)` of the mass flux [`mass_flux`](Self::mass_flux)
    /// at `p`, `state` the state there.  With `V = √(2 (h₀ − h))`, at fixed p
    /// `∂ρ/∂s = T ∂ρ/∂h|p` and `∂h/∂s = T`; along the isentrope
    /// `∂ρ/∂p|s = ∂ρ/∂p|h + ∂ρ/∂h|p / ρ` and `∂h/∂p|s = 1/ρ`.  Zero where the
    /// flux is identically zero (`p ≥ p₀`, no velocity).
    pub fn mass_flux_partials(&self, p: f64, state: &PSState) -> FluidResult<[f64; 3]> {
        let v = self.velocity(state);
        if !(p < self.p0) || !(v > 0.0) {
            return Ok([0.0; 3]);
        }
        let d = self.fluid.derivatives_ph(p, state.h)?;
        let (rho, t) = (state.rho, state.t);
        let dg_ds = t * d.drho_dh_p * v - rho * t / v;
        let dg_dh0 = rho / v;
        let dg_dp = (d.drho_dp_h + d.drho_dh_p / rho) * v - 1.0 / v;
        let (ds_dp0, ds_dh0) = self.entropy_partials()?;
        Ok([dg_ds * ds_dp0, dg_ds * ds_dh0 + dg_dh0, dg_dp])
    }
}

/// The lower end of a critical-flow search into back pressure `p2`: `p2`,
/// raised to the fluid's lowest valid pressure (the triple point for an EOS
/// fluid).
#[must_use]
pub fn search_floor(fluid: &dyn FluidModel, p2: f64) -> f64 {
    match fluid.limits() {
        Some(l) if p2 < l.pmin => l.pmin,
        _ => p2,
    }
}

/// Homogeneous-equilibrium mass flux \[kg/(m²·s)\] from the upstream state
/// `(p0, h0)` into back pressure `p2`: `G(p2)` on the isentrope while
/// `p2 ≥ p*`, the critical flux `G*` below it.  The maximum of G over
/// `[p2, p0]` is both: G falls monotonically from p* to p0, so for an
/// unchoked restriction the maximum is the end point `p2` itself, returned
/// exactly by [`golden_max`].  0 for `p2 ≥ p0`.
pub fn hem_mass_flux(fluid: &dyn FluidModel, p0: f64, h0: f64, p2: f64) -> FluidResult<f64> {
    if !(p0 > p2) {
        return Ok(0.0);
    }
    let ise = Isentrope::new(fluid, p0, h0)?;
    Ok(ise.critical(search_floor(fluid, p2))?.1)
}

/// [`hem_mass_flux`] and its partials `(∂G/∂p0, ∂G/∂h0, ∂G/∂p2)`.  Unchoked,
/// they are those of `G(p2)` on the isentrope.  Choked, G* does not depend
/// on `p2`, and by the envelope theorem its partials in `(p0, h0)` are those
/// of `G(p*)` at fixed p*, since `∂G/∂p = 0` at the maximum.  The same holds
/// when `p2` lies below the fluid's lowest pressure.
pub fn hem_mass_flux_with_partials(
    fluid: &dyn FluidModel,
    p0: f64,
    h0: f64,
    p2: f64,
) -> FluidResult<(f64, [f64; 3])> {
    if !(p0 > p2) {
        return Ok((0.0, [0.0; 3]));
    }
    let ise = Isentrope::new(fluid, p0, h0)?;
    let (p_at, g) = ise.critical(search_floor(fluid, p2))?;
    let st = ise.state(p_at)?;
    let [dp0, dh0, dp] = ise.mass_flux_partials(p_at, &st)?;
    Ok((g, [dp0, dh0, if p_at == p2 { dp } else { 0.0 }]))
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
