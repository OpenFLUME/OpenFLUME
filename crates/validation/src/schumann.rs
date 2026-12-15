//! Anzelius–Schumann closed form for transient conjugate heat transfer between
//! a fluid in plug flow and a wall (or packed bed) that stores heat.
//!
//! Physical problem (Anzelius 1926, Schumann 1929, restated for chilldown by
//! Cross, Majumdar, Bennett and Malla 2002): a fluid of constant properties
//! and constant mass flow enters a tube at temperature T_f0.  The wall starts
//! at T_w0 and exchanges heat with the fluid through a constant film
//! coefficient h.  There is no axial conduction in wall or fluid and no
//! fluid storage (the fluid transit time z/u is a pure delay).  With
//!
//!   ζ = h·P·z / (ṁ·c_f)                    (dimensionless distance)
//!   τ = h·P·(t − z/u) / (ρ_w·c_w·A_w)      (dimensionless time since the front)
//!
//! the coupled equations
//!
//!   ∂θ_f/∂ζ = −(θ_f − θ_w),    ∂θ_w/∂τ = θ_f − θ_w,
//!   θ = (T − T_f0)/(T_w0 − T_f0),   θ_f(ζ=0) = 0,   θ_w(τ=0) = 1
//!
//! have the solution
//!
//!   θ_w = J(τ, ζ),     θ_f = 1 − J(ζ, τ),
//!   J(a, b) = 1 − ∫₀ᵃ e^{−(b+ξ)} I₀(2√(bξ)) dξ.
//!
//! J is the standard function of the Anzelius–Schumann solution and equals
//! the Marcum Q-function Q₁(√(2b), √(2a)), i.e. the survival function of a
//! non-central chi-square variable with two degrees of freedom,
//! P(χ'²₂(λ = 2b) > 2a).
//!
//! Evaluation.  Q₁ is a Poisson mixture of regularised upper incomplete gamma
//! functions, and for integer shape those are Poisson distribution functions,
//! so with independent K ~ Poisson(b) and M ~ Poisson(a)
//!
//!   J(a, b) = P(M ≤ K) = Σ_k  p_k(b) · F_a(k),
//!   p_k(b) = e^{−b} b^k / k!,   F_a(k) = Σ_{m ≤ k} e^{−a} a^m / m!.
//!
//! Every term is positive, so the sum has no cancellation and keeps full
//! relative accuracy even where J is tiny (J ~ 1e−54 at a = 200, b = 10).
//! Each term is formed in log space (log-gamma by Stirling's series), so large
//! arguments do not overflow or underflow before the result itself does.  The
//! cost is O(max(b, √(ab)) + √b) per call, which is microseconds for the
//! arguments of a chilldown problem (ζ, τ ≲ 10) and still milliseconds at
//! 1e5.  Validated against a 80-digit decimal evaluation of the same series
//! and against scipy.stats.ncx2.sf (src/validation/__tests__/schumann.test.ts).

use crate::error::{Error, Result};
use openflume_core::js_compat::{js_max, js_min, js_number_to_string, js_pow};
use openflume_core::math::DetMath;

/// ln Γ(x) for x > 0 (Stirling series with upward shift, error < 1e-15 relative).
pub fn ln_gamma(x: f64) -> Result<f64> {
    if !(x > 0.0) {
        return Err(Error::Range(format!(
            "lnGamma: x must be > 0, got {}",
            js_number_to_string(x)
        )));
    }
    let mut shift = 0.0;
    let mut y = x;
    // Shift to y >= 15, where the truncated Stirling series is exact to double precision.
    if y < 15.0 {
        let mut prod = 1.0;
        while y < 15.0 {
            prod *= y;
            y += 1.0;
        }
        shift = prod.dln();
    }
    let y2 = y * y;
    let series = 1.0 / (12.0 * y) - 1.0 / (360.0 * y * y2) + 1.0 / (1260.0 * y * y2 * y2)
        - 1.0 / (1680.0 * y * y2 * y2 * y2)
        + 1.0 / (1188.0 * y * y2 * y2 * y2 * y2);
    Ok((y - 0.5) * y.dln() - y + 0.5 * (2.0 * std::f64::consts::PI).dln() + series - shift)
}

/// J function of the Anzelius–Schumann solution, `J(a, b) = Q₁(√(2b), √(2a))`.
///
/// Domain a ≥ 0, b ≥ 0.  Limits: J(0, b) = 1, J(a, 0) = e^{−a}, J → 0 as
/// a → ∞, J → 1 as b → ∞.  Returns a value in \[0, 1\].
pub fn schumann_j(a: f64, b: f64) -> Result<f64> {
    if !(a >= 0.0) || !(b >= 0.0) || !a.is_finite() || !b.is_finite() {
        return Err(Error::Range(format!(
            "schumannJ: need finite a, b >= 0, got a={}, b={}",
            js_number_to_string(a),
            js_number_to_string(b)
        )));
    }
    if a == 0.0 {
        return Ok(1.0);
    }
    if b == 0.0 {
        return Ok((-a).dexp());
    }

    let ln_a = a.dln();
    let ln_b = b.dln();
    let ab = a * b;
    // Hard cap on the summation index: the Poisson(b) bulk ends near
    // b + 10√b, and where a ≫ b the dominant term sits near √(ab).
    let k_cap = (b + 40.0 * (b + 1.0).sqrt() + 100.0 + 6.0 * ab.sqrt() + 40.0 * js_pow(ab, 0.25))
        .ceil() as u64;

    let mut cdf_a = 0.0; // F_a(k), running Poisson(a) distribution function
    let mut sum = 0.0;
    let mut prev = 0.0;
    for k in 0..=k_cap {
        let kf = k as f64;
        let ln_fact = if k < 2 { 0.0 } else { ln_gamma(kf + 1.0)? };
        cdf_a += (-a + kf * ln_a - ln_fact).dexp();
        let term = (-b + kf * ln_b - ln_fact).dexp() * cdf_a;
        sum += term;
        // Past the Poisson(b) mode the terms fall off; stop once they are
        // negligible against the sum and decreasing (so we are past any
        // tilted peak near √(ab) as well).
        if kf > b && sum > 0.0 && term <= prev && term <= 1e-18 * sum {
            break;
        }
        prev = term;
    }
    Ok(js_min(1.0, js_max(0.0, sum)))
}

/// Dimensionless wall temperature `θ_w = (T_w − T_f0)/(T_w0 − T_f0)`.
/// `tau` is the time since the fluid front reached the station; for tau ≤ 0
/// the wall has not yet seen the cold fluid and θ_w = 1.
pub fn schumann_wall_theta(zeta: f64, tau: f64) -> Result<f64> {
    if !(tau > 0.0) {
        return Ok(1.0);
    }
    schumann_j(tau, zeta)
}

/// Dimensionless fluid temperature `θ_f = (T_f − T_f0)/(T_w0 − T_f0)`, with the
/// initial fluid temperature equal to the initial wall temperature
/// (θ_f = 1 ahead of the front, tau < 0).
pub fn schumann_fluid_theta(zeta: f64, tau: f64) -> Result<f64> {
    if tau < 0.0 {
        return Ok(1.0);
    }
    Ok(1.0 - schumann_j(zeta, tau)?)
}

/// Dimensional parameters of the Anzelius–Schumann problem.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SchumannParams {
    /// `a = hP/(ρ_w c_w A_w)` \[1/s\], inverse wall time constant.
    pub a: f64,
    /// `b = hP/(ṁ c_f)` \[1/m\], fluid NTU per unit length.
    pub b: f64,
    /// Fluid velocity u \[m/s\]; the fluid transit time to z is z/u.
    pub u: f64,
    /// Fluid inlet temperature T_f0 \[K\].
    pub tf0: f64,
    /// Initial wall temperature T_w0 \[K\].
    pub tw0: f64,
}

/// Wall temperature \[K\] at axial position `z` \[m\] and time `t` \[s\].
pub fn schumann_wall_temperature(p: &SchumannParams, z: f64, t: f64) -> Result<f64> {
    let tau = p.a * (t - z / p.u);
    Ok(p.tf0 + (p.tw0 - p.tf0) * schumann_wall_theta(p.b * z, tau)?)
}

/// Fluid temperature \[K\] at axial position `z` \[m\] and time `t` \[s\].
pub fn schumann_fluid_temperature(p: &SchumannParams, z: f64, t: f64) -> Result<f64> {
    let tau = p.a * (t - z / p.u);
    Ok(p.tf0 + (p.tw0 - p.tf0) * schumann_fluid_theta(p.b * z, tau)?)
}
