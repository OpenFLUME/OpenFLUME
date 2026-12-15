//! Darcy friction factor (Hagen–Poiseuille / Swamee–Jain, smoothly blended)
//! used by Pipe, Bend and RectChannel, plus the generic `smoothstep` blend
//! also used by ReliefValve.

use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, SwameeJainClosureParams};
use crate::js_compat::{js_max, js_min, js_pow};
use crate::math::DetMath;
use crate::scalar::Scalar;

pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = js_max(0.0, js_min(1.0, (x - edge0) / (edge1 - edge0)));
    t * t * (3.0 - 2.0 * t)
}

/// Laminar cutoff Reynolds number — also the lower edge of the transition blend.
pub const RE_LAMINAR: f64 = 2300.0;
/// Turbulent onset Reynolds number — the upper edge of the transition blend.
pub const RE_TURBULENT: f64 = 4000.0;
/// Laminar Poiseuille number `f·Re` of a circular pipe (Hagen–Poiseuille).
pub const PO_CIRCULAR: f64 = 64.0;

/// Swamee–Jain explicit approximation of the Colebrook equation (Darcy f) at a
/// plain `Re`.  The four published constants are calibratable closure
/// parameters (defaults = published values, bit-identical — see
/// `closure_params`).
fn swamee_jain_f64(re: f64, eps_over_d: f64, sj: &SwameeJainClosureParams) -> f64 {
    let rhs = eps_over_d / sj.roughness_divisor
        + sj.reynolds_coefficient / js_pow(re, sj.reynolds_exponent);
    sj.leading_coefficient / js_pow(rhs.dlog10(), 2.0)
}

/// Darcy friction factor, C0- and C1-continuous across the entire Re range.
///
/// ```text
///   Re < RE_LAMINAR:   f = Po/Re  (Po = 64: Hagen–Poiseuille, exact — do not
///                      alter the default; non-circular ducts pass their own
///                      Poiseuille number f·Re, e.g. RectChannel)
///   Re ≥ RE_TURBULENT: Swamee–Jain
///   between:           smoothstep blend of Po/Re and Swamee–Jain, BOTH
///                      evaluated at the actual Re.
/// ```
///
/// The smoothstep weight has zero slope at both endpoints, so the blend
/// matches the value AND the derivative of each branch at its edge.
/// (Historically the blend was anchored at the constant `flam = 64/2300`,
/// which produced a ~13 % jump in `f` at `Re = 2000`; the laminar cutoff and
/// the blend lower edge are now the same number, `RE_LAMINAR`.)
///
/// Written once for `f64` and [`Dual`](crate::dual::Dual) (the TypeScript has a
/// scalar and a dual twin with identical branching on the primal).
pub fn darcy_friction_factor<S: Scalar>(
    re: S,
    eps_over_d: f64,
    sj: &SwameeJainClosureParams,
    po: f64,
) -> S {
    // Re = NaN arises at mdot = 0 with a zero-viscosity fluid (0/0), and
    // Re = ±∞ when the viscosity model returns exactly 0 (NitrousOxide's HEOS
    // backend ships no viscosity model — mu ≡ 0): the dual div guard yields
    // Re.v = ±∞ with Re.d = 0.  The scalar path evaluates
    // swameeJain(∞) = 0.25/log10(ε/3.7D)² — the fully-rough limit, constant
    // in Re — so both paths return that constant (derivative 0).  Letting the
    // ∞ flow through pow/log10 turns 0·∞ into NaN downstream, which poisoned
    // every Pipe/Bend momentum row for NitrousOxide networks.
    if !re.value().is_finite() {
        return S::constant(swamee_jain_f64(f64::INFINITY, eps_over_d, sj));
    }
    if re.value() < RE_LAMINAR {
        return re.js_max(S::constant(1e-6)).rdiv(po);
    }
    let rhs = S::constant(eps_over_d / sj.roughness_divisor)
        + S::constant(sj.reynolds_coefficient) / re.powc(sj.reynolds_exponent);
    let fturb = S::constant(sj.leading_coefficient) / rhs.log10().sqr();
    if re.value() >= RE_TURBULENT {
        return fturb;
    }
    // smoothstep s = t²(3 − 2t) with t = (Re − RE_LAMINAR)/(RE_TURBULENT − RE_LAMINAR)
    let t = (re - RE_LAMINAR) / (RE_TURBULENT - RE_LAMINAR);
    let s = t.sqr() * (t * 2.0).rsub(3.0);
    let flam = re.rdiv(po);
    flam * s.rsub(1.0) + fturb * s
}

/// [`darcy_friction_factor`] with the published Swamee–Jain constants and the
/// circular-pipe Poiseuille number (the TypeScript default arguments).
pub fn darcy_friction_factor_default<S: Scalar>(re: S, eps_over_d: f64) -> S {
    darcy_friction_factor(
        re,
        eps_over_d,
        &DEFAULT_CLOSURE_PARAMS.swamee_jain,
        PO_CIRCULAR,
    )
}
