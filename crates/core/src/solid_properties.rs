//! Temperature-dependent solid properties (specific heat cp, thermal
//! conductivity k).
//!
//! Port of `solidProperties.ts`.
//!
//! # Schema
//!
//! A solid property is a [`SolidPropertySpec`]:
//!
//! * `Constant` — constant (legacy behaviour; the constant code paths in the
//!   solver are untouched, so legacy configs are bit-identical);
//! * `Table { table: [[T, v], …] }` — piecewise-linear in T (K), clamped at
//!   the end knots outside the table range;
//! * `Material { material }` — named preset from the [`solid_materials`]
//!   registry (`ofhc-copper`, `grcop-84`, `aluminum-6061-t6`,
//!   `stainless-steel-304`, `stainless-steel-316`, `inconel-718`, `ptfe`,
//!   `g10-cr-normal`, `g10-cr-warp`);
//! * `Expression { expression, tRange }` — custom temperature equation in the
//!   safe expression language (`usercode::expression`) with `T` (K) in scope,
//!   sampled ONCE at context build over `tRange` into a
//!   [`PiecewiseLinearProperty`] (the canonical T-dependent form above —
//!   exact value/integral/slope thereafter);
//! * `TimeTable { timeTable: [[t, v], …] }` — piecewise-linear in TIME t (s),
//!   clamped outside the knot range; transient only. The solver freezes the
//!   value per candidate step at the step's endpoint time (backward Euler), so
//!   inside a step a time table uses the exact constant-property pathways.
//!
//! The piecewise-linear table is the canonical T-dependent form: the property
//! value is the linear interpolant, its integral (enthalpy for cp) is the
//! exact piecewise quadratic of that interpolant, and its slope is the exact
//! piecewise-constant derivative — so the solid-energy residual
//! m·(H(T_new) − H(T_old))/dt and its Jacobian m·cp(T_new)/dt are EXACT for
//! the represented curve (no per-step quadrature error, no frozen-cp lag
//! across a large ΔT step).
//!
//! # Named-material provenance — OFHC copper
//!
//! Source: NIST Cryogenic Technologies Group, Cryogenic Material Properties
//! Database, "Material Properties: OFHC Copper (UNS C10100/C10200)",
//! rev. 02/03/2010.
//! <https://trc.nist.gov/cryogenics/materials/OFHC%20Copper/OFHC_Copper_rev1.htm>
//! Program paper: Marquardt, Le & Radebaugh, "Cryogenic Material Properties
//! Database", Proc. 11th Int. Cryocooler Conf., 2000:
//! <https://trc.nist.gov/cryogenics/Papers/Material_Properties/2000-Cryogenic_Material_Properties_Database.pdf>
//! Companion compilation (same critically-evaluated data base): Simon, Drexler
//! & Reed, "Properties of Copper and Copper Alloys at Cryogenic Temperatures",
//! NIST Monograph 177 (1992),
//! <https://nvlpubs.nist.gov/nistpubs/Legacy/MONO/nistmonograph177.pdf>
//!
//! **Specific heat** (cp, J/(kg·K)): `log10(cp) = Σ_j c_j·(log10 T)^j`, T in K.
//! Coefficients c_0..c_8 (NIST labels a..i — all digits significant):
//! −1.91844, −0.15973, 8.61013, −18.996, 21.9661, −12.7328, 3.54322, −0.3797, 0.
//! Data/equation range: 4–300 K. Stated curve-fit error relative to data: 10 %
//! (T < 15 K); 5 % (T ≥ 15 K). cp is essentially RRR-independent (impurity
//! affects only the electron term below ~10 K); the database publishes a
//! single cp curve.
//!
//! **Thermal conductivity** (k, W/(m·K)):
//! `log10 k = (a + c·√T + e·T + g·T^1.5 + i·T²)/(1 + b·√T + d·T + f·T^1.5 + h·T²)`.
//! Range 4–300 K; stated fit error 1–2 %. STRONGLY RRR-dependent at low T; the
//! database publishes curves for RRR = 50/100/150/300/500. We adopt RRR = 100
//! (annealed OFHC tube, NIST's "average sample" curve); the RRR spread is
//! recorded as a material uncertainty in `docs/solid-properties-results.md`.
//!
//! The registry stores the NIST fit evaluators and samples them ONCE (on first
//! use; the TypeScript did it at module load) into piecewise-linear tables
//! (adaptive midpoint refinement to ≤ 0.1 % relative interpolation error —
//! ~50× tighter than the fits' own stated 5 % accuracy). Sampling is
//! deterministic pure arithmetic.
//!
//! # Port notes
//!
//! * `Math.pow`/`Math.log10`/`Math.log` come from the platform libm in Rust
//!   and from V8's fdlibm port in the TypeScript, so a sampled knot value can
//!   differ in the last ulp (see `js_compat`); the sampled tables are checked
//!   against TypeScript-generated tables knot-for-knot (relative 1e-9 on values).
//! * Typed specs cannot be malformed, so the "unrecognized specification" and
//!   "tRange is not a pair" error branches of the TypeScript have no Rust
//!   counterpart.

use crate::math::DetMath;
use std::sync::OnceLock;

use crate::js_compat::{js_max, js_min, js_number_to_string, js_pow};
use crate::schema::{Pair, SolidPropertySpec};
use crate::usercode::expression::{Scope, compile_expression};

/// A malformed property specification or a failed property sampling; the
/// message names the owner (`Solid node s1`, `Conductor c1`, …).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SolidPropertyError(pub String);

impl SolidPropertyError {
    fn new(message: impl Into<String>) -> Self {
        SolidPropertyError(message.into())
    }
}

/// Which solid property a spec describes (appears in messages).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SolidProperty {
    /// Specific heat [J/(kg·K)].
    Cp,
    /// Thermal conductivity [W/(m·K)].
    K,
}

impl SolidProperty {
    pub fn as_str(self) -> &'static str {
        match self {
            SolidProperty::Cp => "cp",
            SolidProperty::K => "k",
        }
    }
}

impl std::fmt::Display for SolidProperty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Piecewise-linear property curve with exact integral
// ---------------------------------------------------------------------------

/// Piecewise-linear-in-T property curve. Outside the knot range the value is
/// CLAMPED to the end-knot value (slope 0); the integral extends linearly with
/// the clamped value (exact for the clamped curve).
#[derive(Debug, Clone, PartialEq)]
pub struct PiecewiseLinearProperty {
    /// (T, value) knots, strictly increasing T.
    knots: Vec<Pair>,
    /// `cum_int[i] = ∫_{knots[0].T}^{knots[i].T} value dT` (exact trapezoids).
    cum_int: Vec<f64>,
}

impl PiecewiseLinearProperty {
    pub fn new(knots: &[Pair]) -> Result<Self, SolidPropertyError> {
        if knots.len() < 2 {
            return Err(SolidPropertyError::new(
                "Property table needs at least 2 points",
            ));
        }
        let knots: Vec<Pair> = knots.to_vec();
        let mut cum_int = vec![0.0; knots.len()];
        for i in 1..knots.len() {
            let [t0, v0] = knots[i - 1];
            let [t1, v1] = knots[i];
            cum_int[i] = cum_int[i - 1] + 0.5 * (v0 + v1) * (t1 - t0);
        }
        Ok(PiecewiseLinearProperty { knots, cum_int })
    }

    /// The `(T, value)` knots.
    pub fn knots(&self) -> &[Pair] {
        &self.knots
    }

    pub fn min_t(&self) -> f64 {
        self.knots[0][0]
    }

    pub fn max_t(&self) -> f64 {
        self.knots[self.knots.len() - 1][0]
    }

    /// Segment index i such that `knots[i].T <= T <= knots[i+1].T` (clamped).
    fn segment(&self, t: f64) -> usize {
        let k = &self.knots;
        if t <= k[0][0] {
            return 0;
        }
        if t >= k[k.len() - 1][0] {
            return k.len() - 2;
        }
        let mut lo = 0;
        let mut hi = k.len() - 1;
        while hi - lo > 1 {
            let m = (lo + hi) >> 1;
            if k[m][0] <= t {
                lo = m;
            } else {
                hi = m;
            }
        }
        lo
    }

    /// Property value at T (interpolated; clamped outside the knot range).
    pub fn value(&self, t: f64) -> f64 {
        let k = &self.knots;
        if t <= k[0][0] {
            return k[0][1];
        }
        if t >= k[k.len() - 1][0] {
            return k[k.len() - 1][1];
        }
        let i = self.segment(t);
        let [t0, v0] = k[i];
        let [t1, v1] = k[i + 1];
        v0 + ((v1 - v0) * (t - t0)) / (t1 - t0)
    }

    /// Local slope d(value)/dT (piecewise-constant; 0 outside the knot range,
    /// consistent with clamping). Right-continuous at interior knots.
    pub fn slope(&self, t: f64) -> f64 {
        let k = &self.knots;
        if t <= k[0][0] || t >= k[k.len() - 1][0] {
            return 0.0;
        }
        let i = self.segment(t);
        let [t0, v0] = k[i];
        let [t1, v1] = k[i + 1];
        (v1 - v0) / (t1 - t0)
    }

    /// ∫_{minT}^{T} value dT — EXACT for the piecewise-linear (clamped) curve
    /// (piecewise quadratic inside the range, linear extension outside).
    pub fn integral(&self, t: f64) -> f64 {
        let k = &self.knots;
        if t <= k[0][0] {
            return k[0][1] * (t - k[0][0]);
        }
        let last = k.len() - 1;
        if t >= k[last][0] {
            return self.cum_int[last] + k[last][1] * (t - k[last][0]);
        }
        let i = self.segment(t);
        let [t0, v0] = k[i];
        let [t1, v1] = k[i + 1];
        let v_t = v0 + ((v1 - v0) * (t - t0)) / (t1 - t0);
        self.cum_int[i] + 0.5 * (v0 + v_t) * (t - t0)
    }
}

// ---------------------------------------------------------------------------
// NIST OFHC-copper fits (see provenance header)
// ---------------------------------------------------------------------------

/// NIST cp-fit coefficients c_0..c_8 (their labels a..i).
const NIST_OFHC_CP_COEF: [f64; 9] = [
    -1.91844, -0.15973, 8.61013, -18.996, 21.9661, -12.7328, 3.54322, -0.3797, 0.0,
];

/// NIST k-fit coefficients (a..i) per RRR.
const NIST_OFHC_K_COEF_BY_RRR: [(u32, [f64; 9]); 5] = [
    (
        50,
        [
            1.8743, -0.41538, -0.6018, 0.13294, 0.26426, -0.0219, -0.051276, 0.0014871, 0.003723,
        ],
    ),
    (
        100,
        [
            2.2154, -0.47461, -0.88068, 0.13871, 0.29505, -0.02043, -0.04831, 0.001281, 0.003207,
        ],
    ),
    (
        150,
        [
            2.3797, -0.4918, -0.98615, 0.13942, 0.30475, -0.019713, -0.046897, 0.0011969, 0.0029988,
        ],
    ),
    (
        300,
        [
            1.357, 0.3981, 2.669, -0.1346, -0.6683, 0.01342, 0.05773, 0.0002147, 0.0,
        ],
    ),
    (
        500,
        [
            2.8075, -0.54074, -1.2777, 0.15362, 0.36444, -0.02105, -0.051727, 0.0012226, 0.0030964,
        ],
    ),
];

/// RRR adopted for the `ofhc-copper` preset's k curve (cp is RRR-independent).
pub const OFHC_COPPER_ASSUMED_RRR: u32 = 100;

/// NIST OFHC-copper specific-heat fit, J/(kg·K). Valid 4–300 K.
pub fn nist_ofhc_copper_cp_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_OFHC_CP_COEF, t)
}

fn ofhc_k_fit_with(c: &[f64; 9], t: f64) -> f64 {
    let [a, b, cc, d, e, f, g, h, i] = *c;
    let s = t.sqrt();
    let num = a + cc * s + e * t + g * t * s + i * t * t;
    let den = 1.0 + b * s + d * t + f * t * s + h * t * t;
    js_pow(10.0, num / den)
}

/// NIST OFHC-copper thermal-conductivity fit, W/(m·K). Valid 4–300 K.
/// `rrr` must be one of the published {50, 100, 150, 300, 500}.
pub fn nist_ofhc_copper_k_fit(t: f64, rrr: u32) -> Result<f64, SolidPropertyError> {
    let c = NIST_OFHC_K_COEF_BY_RRR
        .iter()
        .find(|(r, _)| *r == rrr)
        .map(|(_, c)| c)
        .ok_or_else(|| {
            SolidPropertyError::new(format!(
                "No NIST OFHC k fit for RRR={rrr} (have 50/100/150/300/500)"
            ))
        })?;
    Ok(ofhc_k_fit_with(c, t))
}

/// The `ofhc-copper` preset's k fit (RRR = [`OFHC_COPPER_ASSUMED_RRR`]).
pub fn nist_ofhc_copper_k_fit_assumed(t: f64) -> f64 {
    ofhc_k_fit_with(&NIST_OFHC_K_COEF_BY_RRR[1].1, t)
}

/// Adaptive sampler: piecewise-linear knots for `f` on `[tmin, tmax]`,
/// bisecting any interval whose midpoint deviates from the chord by more than
/// `tol` (relative).
fn sample_adaptive(f: &dyn Fn(f64) -> f64, tmin: f64, tmax: f64, tol: f64) -> Vec<Pair> {
    let mut pts: Vec<Pair> = vec![[tmin, f(tmin)], [tmax, f(tmax)]];
    let mut stack: Vec<(f64, f64)> = vec![(tmin, tmax)];
    while let Some((a, b)) = stack.pop() {
        let m = 0.5 * (a + b);
        let fm = f(m);
        let lin = 0.5 * (f(a) + f(b));
        if (fm - lin).abs() / fm.abs() > tol {
            pts.push([m, fm]);
            stack.push((a, m));
            stack.push((m, b));
        }
    }
    pts.sort_by(|x, y| x[0].total_cmp(&y[0]));
    pts
}

/// One sampled sub-range of a composite curve: `f` on `[tmin, tmax]`.
struct CurveSegment<'a> {
    f: Box<dyn Fn(f64) -> f64 + 'a>,
    tmin: f64,
    tmax: f64,
}

fn seg<'a>(f: impl Fn(f64) -> f64 + 'a, tmin: f64, tmax: f64) -> CurveSegment<'a> {
    CurveSegment {
        f: Box::new(f),
        tmin,
        tmax,
    }
}

/// Sample a piecewise-defined curve segment-by-segment and concatenate the
/// knots. Shared boundary temperatures are emitted once, with the EARLIER
/// segment's value kept (relevant only for the NIST 316 two-fit cp join at
/// 50 K, where the two published fits differ by 0.15 % — far inside their 2 %
/// stated accuracy; every other join here is continuous by construction).
fn sample_composite(segments: &[CurveSegment<'_>], tol: f64) -> Vec<Pair> {
    let mut knots: Vec<Pair> = Vec::new();
    for s in segments {
        for p in sample_adaptive(&*s.f, s.tmin, s.tmax, tol) {
            if let Some(last) = knots.last()
                && (last[0] - p[0]).abs() < 1e-9 * p[0].abs()
            {
                continue;
            }
            knots.push(p);
        }
    }
    knots
}

// ---------------------------------------------------------------------------
// Shared NIST log-log fit form (all NIST cryogenic-database cp fits and most
// k fits):  log10(y) = Σ_j c_j·(log10 T)^j,  T in K.
// ---------------------------------------------------------------------------

fn nist_log_log_fit(coef: &[f64], t: f64) -> f64 {
    let x = t.dlog10();
    let mut s = 0.0;
    let mut xp = 1.0;
    for c in coef {
        s += c * xp;
        xp *= x;
    }
    js_pow(10.0, s)
}

// ---------------------------------------------------------------------------
// NIST Aluminum 6061-T6 (UNS A96061) fits — data/equation range 4–300 K.
// https://trc.nist.gov/cryogenics/materials/6061%20Aluminum/6061_T6Aluminum_rev.htm
// Stated fit error: cp 5 %, k 0.5 %.
// ---------------------------------------------------------------------------
const NIST_AL6061_CP_COEF: [f64; 9] = [
    46.6467, -314.292, 866.662, -1298.3, 1162.27, -637.795, 210.351, -38.3094, 2.96344,
];
const NIST_AL6061_K_COEF: [f64; 9] = [
    0.07918, 1.0957, -0.07277, 0.08084, 0.02803, -0.09464, 0.04179, -0.00571, 0.0,
];

pub fn nist_al6061_cp_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_AL6061_CP_COEF, t)
}
pub fn nist_al6061_k_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_AL6061_K_COEF, t)
}

// ---------------------------------------------------------------------------
// NIST Stainless Steel 304 (UNS S30400) fits — data range 4–300 K.
// https://trc.nist.gov/cryogenics/materials/304Stainless/304Stainless_rev.htm
// Stated fit error: cp 5 %, k 2 %.
// ---------------------------------------------------------------------------
const NIST_SS304_CP_COEF: [f64; 9] = [
    22.0061, -127.5528, 303.647, -381.0098, 274.0328, -112.9212, 24.7593, -2.239153, 0.0,
];
const NIST_SS304_K_COEF: [f64; 9] = [
    -1.4087, 1.3982, 0.2543, -0.626, 0.2334, 0.4256, -0.4658, 0.165, -0.0199,
];

pub fn nist_ss304_cp_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_SS304_CP_COEF, t)
}
pub fn nist_ss304_k_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_SS304_K_COEF, t)
}

// ---------------------------------------------------------------------------
// NIST Stainless Steel 316 (UNS S31600) fits — data range 4–300 K.
// https://trc.nist.gov/cryogenics/materials/316Stainless/316Stainless_rev.htm
// cp is published as TWO fits: 4–50 K and 50–300 K (2 % each); the join at
// 50 K carries a 0.15 % value step (the table keeps the low-range value at
// the shared knot). The NIST 316 k page publishes the same coefficients as
// 304 (2 %).
// ---------------------------------------------------------------------------
const NIST_SS316_CP_LOW_COEF: [f64; 9] = [
    12.2486, -80.6422, 218.743, -308.854, 239.5296, -89.9982, 3.15315, 8.44996, -1.91368,
];
const NIST_SS316_CP_HIGH_COEF: [f64; 9] = [
    -1879.464, 3643.198, 76.70125, -6176.028, 7437.6247, -4305.7217, 1382.4627, -237.22704,
    17.05262,
];
const NIST_SS316_K_COEF: [f64; 9] = [
    -1.4087, 1.3982, 0.2543, -0.626, 0.2334, 0.4256, -0.4658, 0.165, -0.0199,
];

/// NIST 316 cp fit: the 4–50 K branch below 50 K, the 50–300 K branch above.
pub fn nist_ss316_cp_fit(t: f64) -> f64 {
    nist_log_log_fit(
        if t <= 50.0 {
            &NIST_SS316_CP_LOW_COEF
        } else {
            &NIST_SS316_CP_HIGH_COEF
        },
        t,
    )
}
pub fn nist_ss316_k_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_SS316_K_COEF, t)
}

// ---------------------------------------------------------------------------
// ANL-75-55 (C. S. Kim, "Thermophysical Properties of Stainless Steels",
// Argonne National Laboratory, Sep 1975; DOE OSTI 4152287) — recommended
// solid-region correlations for Types 304L/316L (the report states the
// property difference from the regular-carbon 304/316 grades is negligible):
//   cp [cal/(g·K)]:  304L: 0.1122 + 3.222e-5·T      316L: 0.1097 + 3.174e-5·T
//   k  [W/(cm·K)]:   304L: 0.08116 + 1.618e-4·T     316L: 0.09248 + 1.571e-4·T
// Converted to SI: ×4184 J/(kg·K) per cal/(g·K); ×100 W/(m·K) per W/(cm·K).
// Underlying experimental data extend to 1620 K (304L cp), 1170 K (316L cp),
// 1600 K (304L k), 1200 K (316L k); the report's smoothed correlations are
// recommended through the solid region to the melting range (1670–1730 K).
// We cap the composite at 1600 K.
// ---------------------------------------------------------------------------
const CAL_G_K_TO_J_KG_K: f64 = 4184.0;
const W_CM_K_TO_W_M_K: f64 = 100.0;

pub fn anl_304l_cp_fit(t: f64) -> f64 {
    (0.1122 + 3.222e-5 * t) * CAL_G_K_TO_J_KG_K
}
pub fn anl_304l_k_fit(t: f64) -> f64 {
    (8.116e-2 + 1.618e-4 * t) * W_CM_K_TO_W_M_K
}
pub fn anl_316l_cp_fit(t: f64) -> f64 {
    (0.1097 + 3.174e-5 * t) * CAL_G_K_TO_J_KG_K
}
pub fn anl_316l_k_fit(t: f64) -> f64 {
    (9.248e-2 + 1.571e-4 * t) * W_CM_K_TO_W_M_K
}

/// Splice temperature where the cryogenic NIST curves hand off to the
/// ANL-75-55 high-temperature correlations (K).
const SS_SPLICE_T0: f64 = 300.0;
/// End of the documented blend window (K): for T ≥ `SS_SPLICE_T1` the curve is
/// the pure ANL-75-55 correlation.
const SS_SPLICE_T1: f64 = 500.0;
/// Cap of the stainless composite range (K) — the ANL-75-55 solid-region
/// correlations are used up to here (melting range begins 1670–1730 K).
const SS_MAX_T: f64 = 1600.0;

/// Documented 300 K splice: continuous at T0 (exactly the NIST value), then a
/// linear-decay blend of the NIST-vs-ANL level offset over [T0, T1], and the
/// pure ANL correlation at/above T1. No jump: f(T0) = fNist(T0) exactly; the
/// offset (up to ~9 % for 304 cp) is removed smoothly across the window.
fn anl_spliced_high_t(f_nist: fn(f64) -> f64, f_anl: fn(f64) -> f64) -> impl Fn(f64) -> f64 {
    let offset = f_nist(SS_SPLICE_T0) - f_anl(SS_SPLICE_T0);
    move |t: f64| {
        let w = js_min(
            1.0,
            js_max(0.0, (t - SS_SPLICE_T0) / (SS_SPLICE_T1 - SS_SPLICE_T0)),
        );
        f_anl(t) + (1.0 - w) * offset
    }
}

// ---------------------------------------------------------------------------
// Inconel 718 (UNS N07718) — Agazhanov, Samoshkin & Kozlovskii,
// "Thermophysical properties of Inconel 718 alloy", J. Phys.: Conf. Ser.
// 1382 (2019) 012175 (open access, CC-BY 3.0), eqs. (1)–(3) for cp and
// eqs. (9)–(10) for k, plus the paper's Table 2 recommended values.
//   cp [J/(g·K)]: 0.362 + 2.118e-4·T                  (298–800 K)
//                 −0.946 + 2.95e-3·T − 1.379e-6·T²    (800–900 K)
//                 0.639 − 3.355e-6·T                  (1070–1361 K; the paper's
//                 own Table 2 evaluates this branch through 1400 K, so it is
//                 applied through 1375 K to meet the k range)
//   k [W/(m·K)]:  5.291 + 0.0152·T + 1.382e-6·T²      (298–800 K)
//                 11.75 + 0.011·T − 9.327e-7·T²       (1173–1375 K)
// The 900–1070 K (cp) and 800–1173 K (k) intervals are the γ″/δ phase-
// transformation region, where the paper reports no single-phase correlation
// (cp "has no physical meaning" there); the catalogue bridges those intervals
// with a straight line between the two branch endpoints and says so in the
// provenance notes.
// ---------------------------------------------------------------------------
fn in718_cp_low(t: f64) -> f64 {
    (0.362 + 2.118e-4 * t) * 1000.0
}
fn in718_cp_mid(t: f64) -> f64 {
    (-0.946 + 0.295e-2 * t - 1.379e-6 * t * t) * 1000.0
}
fn in718_cp_high(t: f64) -> f64 {
    (0.639 - 3.355e-6 * t) * 1000.0
}
fn in718_k_low(t: f64) -> f64 {
    5.291 + 0.0152 * t + 1.382e-6 * t * t
}
fn in718_k_high(t: f64) -> f64 {
    11.75 + 0.011 * t - 9.327e-7 * t * t
}

/// Straight-line bridge across a transformation gap: f(a)=fa, f(b)=fb.
fn linear_bridge(a: f64, fa: f64, b: f64, fb: f64) -> impl Fn(f64) -> f64 {
    move |t: f64| fa + ((fb - fa) * (t - a)) / (b - a)
}

pub const INCONEL718_GAP_CP_K: [f64; 2] = [900.0, 1070.0];
pub const INCONEL718_GAP_K_K: [f64; 2] = [800.0, 1173.0];

/// Inconel 718 cp(T) [J/(kg·K)], 298–1375 K (bridge across 900–1070 K).
pub fn inconel718_cp_fit(t: f64) -> f64 {
    if t <= 800.0 {
        return in718_cp_low(t);
    }
    if t <= 900.0 {
        return in718_cp_mid(t);
    }
    if t <= 1070.0 {
        return linear_bridge(900.0, in718_cp_mid(900.0), 1070.0, in718_cp_high(1070.0))(t);
    }
    in718_cp_high(t)
}
/// Inconel 718 k(T) [W/(m·K)], 298–1375 K (bridge across 800–1173 K).
pub fn inconel718_k_fit(t: f64) -> f64 {
    if t <= 800.0 {
        return in718_k_low(t);
    }
    if t <= 1173.0 {
        return linear_bridge(800.0, in718_k_low(800.0), 1173.0, in718_k_high(1173.0))(t);
    }
    in718_k_high(t)
}

// ---------------------------------------------------------------------------
// GRCop-84 (Cu-8 at.% Cr-4 at.% Nb) — D. L. Ellis, "Thermophysical Properties
// of GRCop-84", NASA/CR-2000-210055 (2000), NTRS 20000064095.
//   https://ntrs.nasa.gov/citations/20000064095
// Companion liner context: Ellis, NASA/TM-2005-213566 (MCC k ≈ 305–320 W/m·K).
//
// SPECIFIC HEAT (cp, J/(kg·K)): DSC lots, cubic in T, 296–1173 K (eq. 12).
//   cp [J/(g·K)] = 0.2539 + 6.563e-4·T − 8.903e-7·T² + 4.292e-10·T³
//   Converted ×1000.  Do not extrapolate the cubic below 296 K.
//
// THERMAL CONDUCTIVITY (k, W/(m·K)): all-data unweighted regression of laser
// flash + Kohlrausch data (eq. 17).  T in K; ln is natural log.
//   k = 6893 − 3466·ln(T) + 599.5·[ln(T)]² − 34.18·[ln(T)]³
// Published k span ~80–1173 K; catalogue range is the intersection with cp:
// 296–1173 K.  The source also prints a lower 95 % CI (mean − 1.860×Sy.x with
// Sy.x = 6.633 W/m·K) for conservative design; this catalogue stores the
// regression MEAN, not that lower bound.
// ---------------------------------------------------------------------------
pub const GRCOP84_TMIN: f64 = 296.0;
pub const GRCOP84_TMAX: f64 = 1173.0;

/// GRCop-84 cp(T) [J/(kg·K)], Ellis NASA/CR-2000-210055 eq. 12, 296–1173 K.
pub fn grcop84_cp_fit(t: f64) -> f64 {
    1000.0 * (0.2539 + 6.563e-4 * t - 8.903e-7 * t * t + 4.292e-10 * t * t * t)
}

/// GRCop-84 k(T) [W/(m·K)], Ellis NASA/CR-2000-210055 eq. 17 (regression mean).
pub fn grcop84_k_fit(t: f64) -> f64 {
    let ln_t = t.dln();
    6893.0 - 3466.0 * ln_t + 599.5 * ln_t * ln_t - 34.18 * ln_t * ln_t * ln_t
}

// ---------------------------------------------------------------------------
// NIST PTFE (Teflon) fits — data/equation range 4–300 K.
// https://trc.nist.gov/cryogenics/materials/Teflon/Teflon_rev.htm
// Stated fit error: cp 1.5 %, k 5 %.
// ---------------------------------------------------------------------------
const NIST_PTFE_CP_COEF: [f64; 9] = [
    31.88256, -166.51949, 352.01879, -393.44232, 259.98072, -104.61429, 24.99276, -3.20792, 0.16503,
];
const NIST_PTFE_K_COEF: [f64; 9] = [
    2.738, -30.677, 89.43, -136.99, 124.69, -69.556, 23.32, -4.3135, 0.33829,
];

pub fn nist_ptfe_cp_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_PTFE_CP_COEF, t)
}
pub fn nist_ptfe_k_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_PTFE_K_COEF, t)
}

// ---------------------------------------------------------------------------
// NIST G-10 CR (fiberglass epoxy) fits.
// https://trc.nist.gov/cryogenics/materials/G-10%20CR%20Fiberglass%20Epoxy/G10CRFiberglassEpoxy_rev.htm
// cp: 4–300 K (2 %).  k is ANISOTROPIC: normal-direction equation range
// 10–300 K, warp-direction 12–300 K (5 % each).
// ---------------------------------------------------------------------------
const NIST_G10_CP_COEF: [f64; 9] = [
    -2.4083, 7.6006, -8.2982, 7.3301, -4.2386, 1.4294, -0.24396, 0.015236, 0.0,
];
const NIST_G10_K_NORMAL_COEF: [f64; 9] = [
    -4.1236, 13.788, -26.068, 26.272, -14.663, 4.4954, -0.6905, 0.0397, 0.0,
];
const NIST_G10_K_WARP_COEF: [f64; 9] = [
    -2.64827, 8.80228, -24.8998, 41.1625, -39.8754, 23.1778, -7.95635, 1.48806, -0.11701,
];

pub fn nist_g10_cp_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_G10_CP_COEF, t)
}
pub fn nist_g10_k_normal_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_G10_K_NORMAL_COEF, t)
}
pub fn nist_g10_k_warp_fit(t: f64) -> f64 {
    nist_log_log_fit(&NIST_G10_K_WARP_COEF, t)
}

// ---------------------------------------------------------------------------
// Named-material registry
// ---------------------------------------------------------------------------

/// Where a catalogue material's numbers come from and how far to trust them.
#[derive(Debug, Clone, PartialEq)]
pub struct SolidMaterialProvenance {
    pub source: &'static str,
    pub url: &'static str,
    pub fit_form: &'static str,
    pub validity_range_k: [f64; 2],
    pub stated_fit_accuracy: &'static str,
    pub rrr_assumed: Option<u32>,
    pub notes: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SolidMaterial {
    /// cp(T) knots [K, J/(kg·K)] sampled from the source fit(s) (≤ 0.1 %
    /// interpolation error).
    pub cp_table: Vec<Pair>,
    /// k(T) knots [K, W/(m·K)] sampled from the source fit(s).
    pub k_table: Option<Vec<Pair>>,
    pub provenance: SolidMaterialProvenance,
}

/// Sampling tolerance for the registry tables (relative interpolation error of
/// the piecewise-linear chord vs the source curve).
const MATERIAL_SAMPLE_TOL: f64 = 1e-3;

/// Catalogue names, in registry order (the order of the "Known: …" list in
/// error messages).
pub const SOLID_MATERIAL_NAMES: [&str; 9] = [
    "ofhc-copper",
    "grcop-84",
    "aluminum-6061-t6",
    "stainless-steel-304",
    "stainless-steel-316",
    "inconel-718",
    "ptfe",
    "g10-cr-normal",
    "g10-cr-warp",
];

/// The named-material registry, in [`SOLID_MATERIAL_NAMES`] order. Built (the
/// fits sampled) on first use.
pub fn solid_materials() -> &'static [(&'static str, SolidMaterial)] {
    static REGISTRY: OnceLock<Vec<(&'static str, SolidMaterial)>> = OnceLock::new();
    REGISTRY.get_or_init(build_registry)
}

/// One catalogue material by name.
pub fn solid_material(name: &str) -> Option<&'static SolidMaterial> {
    solid_materials()
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, m)| m)
}

fn known_materials() -> String {
    SOLID_MATERIAL_NAMES.join(", ")
}

/// Knots of a named material's property table (COPY — safe for callers to
/// scale or mutate, e.g. a calibration cp-scale probe).
pub fn get_solid_material_table(
    material: &str,
    property: SolidProperty,
) -> Result<Vec<Pair>, SolidPropertyError> {
    let Some(m) = solid_material(material) else {
        return Err(SolidPropertyError::new(format!(
            "Unknown solid material \"{material}\". Known: {}",
            known_materials()
        )));
    };
    let table = match property {
        SolidProperty::Cp => Some(&m.cp_table),
        SolidProperty::K => m.k_table.as_ref(),
    };
    table.cloned().ok_or_else(|| {
        SolidPropertyError::new(format!(
            "Solid material \"{material}\" has no {property} curve"
        ))
    })
}

fn build_registry() -> Vec<(&'static str, SolidMaterial)> {
    vec![
        (
            "ofhc-copper",
            SolidMaterial {
                cp_table: sample_adaptive(&nist_ofhc_copper_cp_fit, 4.0, 300.0, 1e-3),
                k_table: Some(sample_adaptive(
                    &nist_ofhc_copper_k_fit_assumed,
                    4.0,
                    300.0,
                    1e-3,
                )),
                provenance: SolidMaterialProvenance {
                    source: "NIST Cryogenic Material Properties Database, \"OFHC Copper (UNS C10100/C10200)\", rev. 02/03/2010 (Marquardt, Le & Radebaugh 2000; cf. NIST Monograph 177, Simon-Drexler-Reed 1992)",
                    url: "https://trc.nist.gov/cryogenics/materials/OFHC%20Copper/OFHC_Copper_rev1.htm",
                    fit_form: "cp: log10(cp) = 8th-order polynomial in log10(T); k: log10(k) = rational polynomial (a+c√T+eT+gT^1.5+iT²)/(1+b√T+dT+fT^1.5+hT²)",
                    validity_range_k: [4.0, 300.0],
                    stated_fit_accuracy: "cp: 10 % (T<15 K), 5 % (T≥15 K); k: 1–2 % (per NIST database page)",
                    rrr_assumed: Some(100),
                    notes: "cp is RRR-independent (single NIST curve).  k is strongly RRR-dependent below ~100 K; published NIST curves span RRR 50–500.  Tables are adaptive samples of the fits (midpoint refinement to ≤1e-3 relative interpolation error).",
                },
            },
        ),
        (
            "grcop-84",
            SolidMaterial {
                cp_table: sample_adaptive(
                    &grcop84_cp_fit,
                    GRCOP84_TMIN,
                    GRCOP84_TMAX,
                    MATERIAL_SAMPLE_TOL,
                ),
                k_table: Some(sample_adaptive(
                    &grcop84_k_fit,
                    GRCOP84_TMIN,
                    GRCOP84_TMAX,
                    MATERIAL_SAMPLE_TOL,
                )),
                provenance: SolidMaterialProvenance {
                    source: "D. L. Ellis, \"Thermophysical Properties of GRCop-84\", NASA/CR-2000-210055 (2000); companion liner context Ellis, NASA/TM-2005-213566",
                    url: "https://ntrs.nasa.gov/citations/20000064095",
                    fit_form: "cp [J/(g·K)] = 0.2539 + 6.563e-4·T − 8.903e-7·T² + 4.292e-10·T³ (296–1173 K, converted ×1000).  k [W/(m·K)] = 6893 − 3466·ln(T) + 599.5·[ln(T)]² − 34.18·[ln(T)]³ (all-data unweighted regression).",
                    validity_range_k: [GRCOP84_TMIN, GRCOP84_TMAX],
                    stated_fit_accuracy: "k: Sy.x = 6.633 W/m·K on the all-data unweighted regression (eq. 17); cp: DSC cubic, 296–1173 K (eq. 12).  The source also publishes a lower 95 % CI (mean − 1.860×Sy.x) for conservative design; this catalogue stores the regression mean.",
                    rrr_assumed: None,
                    notes: "GRCop-84 is Cu-8 at.% Cr-4 at.% Nb (NASA GRC chamber-liner alloy), not C18150 CuCrZr and not OFHC.  The k fit is the all-data regression mean, not the lower 95 % CI.  Outside 296–1173 K the value is clamped to the nearest end of the range.  Tables are adaptive samples of the fits (≤1e-3 relative interpolation error).",
                },
            },
        ),
        (
            "aluminum-6061-t6",
            SolidMaterial {
                cp_table: sample_adaptive(&nist_al6061_cp_fit, 4.0, 300.0, MATERIAL_SAMPLE_TOL),
                k_table: Some(
                    // k is sampled at 3e-4: near its ~5 K rise the midpoint-only convergence
                    // check underestimates the worst chord deviation at 1e-3 (0.34 % > the
                    // 0.2 % table-accuracy target); 3e-4 brings the worst deviation to 0.03 %.
                    sample_adaptive(&nist_al6061_k_fit, 4.0, 300.0, 3e-4),
                ),
                provenance: SolidMaterialProvenance {
                    source: "NIST Cryogenic Material Properties Database, \"6061-T6 Aluminum (UNS A96061)\" (Marquardt, Le & Radebaugh 2000)",
                    url: "https://trc.nist.gov/cryogenics/materials/6061%20Aluminum/6061_T6Aluminum_rev.htm",
                    fit_form: "cp and k: log10(y) = 8th-order polynomial in log10(T)",
                    validity_range_k: [4.0, 300.0],
                    stated_fit_accuracy: "cp: 5 %; k: 0.5 % (per NIST database page)",
                    rrr_assumed: None,
                    notes: "Cryogenic range only: outside 4–300 K the value is clamped to the nearest end of the range. Tables are adaptive samples of the fits (≤1e-3 relative interpolation error).",
                },
            },
        ),
        (
            "stainless-steel-304",
            SolidMaterial {
                cp_table: sample_composite(
                    &[
                        seg(nist_ss304_cp_fit, 4.0, SS_SPLICE_T0),
                        seg(
                            anl_spliced_high_t(nist_ss304_cp_fit, anl_304l_cp_fit),
                            SS_SPLICE_T0,
                            SS_SPLICE_T1,
                        ),
                        seg(anl_304l_cp_fit, SS_SPLICE_T1, SS_MAX_T),
                    ],
                    MATERIAL_SAMPLE_TOL,
                ),
                k_table: Some(sample_composite(
                    &[
                        seg(nist_ss304_k_fit, 4.0, SS_SPLICE_T0),
                        seg(
                            anl_spliced_high_t(nist_ss304_k_fit, anl_304l_k_fit),
                            SS_SPLICE_T0,
                            SS_SPLICE_T1,
                        ),
                        seg(anl_304l_k_fit, SS_SPLICE_T1, SS_MAX_T),
                    ],
                    MATERIAL_SAMPLE_TOL,
                )),
                provenance: SolidMaterialProvenance {
                    source: "NIST Cryogenic Material Properties Database, \"304 Stainless (UNS S30400)\" (4–300 K); C. S. Kim, \"Thermophysical Properties of Stainless Steels\", ANL-75-55, Argonne National Lab. (1975), DOE OSTI 4152287 (304L solid-region correlations, ≥300 K)",
                    url: "https://trc.nist.gov/cryogenics/materials/304Stainless/304Stainless_rev.htm ; https://www.osti.gov/biblio/4152287",
                    fit_form: "≤300 K (NIST): log10(y) = 8th-order polynomial in log10(T).  >300 K (ANL-75-55): cp = 0.1122 + 3.222e-5·T cal/(g·K); k = 0.08116 + 1.618e-4·T W/(cm·K).",
                    validity_range_k: [4.0, 1600.0],
                    stated_fit_accuracy: "NIST (≤300 K): cp 5 %, k 2 %.  ANL-75-55 (>300 K): smoothed recommended values; underlying data to 1620 K (cp) / 1600 K (k)",
                    rrr_assumed: None,
                    notes: "Composite curve.  At 300 K the curve is exactly the NIST value; the level offset to the ANL-75-55 correlation (cp ≈ 8 %, k ≈ 15 % at 300 K) is removed by a documented linear blend over 300–500 K, so for T ≥ 500 K the curve is the pure ANL-75-55 304L correlation.  ANL-75-55 states the property difference between 304 and 304L is negligible.  Capped at 1600 K (below the 1670–1730 K melting range); outside 4–1600 K the value is clamped to the nearest end of the range.",
                },
            },
        ),
        (
            "stainless-steel-316",
            SolidMaterial {
                cp_table: sample_composite(
                    &[
                        seg(|t| nist_log_log_fit(&NIST_SS316_CP_LOW_COEF, t), 4.0, 50.0),
                        seg(
                            |t| nist_log_log_fit(&NIST_SS316_CP_HIGH_COEF, t),
                            50.0,
                            SS_SPLICE_T0,
                        ),
                        seg(
                            anl_spliced_high_t(nist_ss316_cp_fit, anl_316l_cp_fit),
                            SS_SPLICE_T0,
                            SS_SPLICE_T1,
                        ),
                        seg(anl_316l_cp_fit, SS_SPLICE_T1, SS_MAX_T),
                    ],
                    MATERIAL_SAMPLE_TOL,
                ),
                k_table: Some(sample_composite(
                    &[
                        seg(nist_ss316_k_fit, 4.0, SS_SPLICE_T0),
                        seg(
                            anl_spliced_high_t(nist_ss316_k_fit, anl_316l_k_fit),
                            SS_SPLICE_T0,
                            SS_SPLICE_T1,
                        ),
                        seg(anl_316l_k_fit, SS_SPLICE_T1, SS_MAX_T),
                    ],
                    MATERIAL_SAMPLE_TOL,
                )),
                provenance: SolidMaterialProvenance {
                    source: "NIST Cryogenic Material Properties Database, \"316 Stainless (UNS S31600)\" (4–300 K); C. S. Kim, \"Thermophysical Properties of Stainless Steels\", ANL-75-55, Argonne National Lab. (1975), DOE OSTI 4152287 (316L solid-region correlations, ≥300 K)",
                    url: "https://trc.nist.gov/cryogenics/materials/316Stainless/316Stainless_rev.htm ; https://www.osti.gov/biblio/4152287",
                    fit_form: "≤300 K (NIST): log10(y) = 8th-order polynomial in log10(T); cp is two fits (4–50 K, 50–300 K).  >300 K (ANL-75-55): cp = 0.1097 + 3.174e-5·T cal/(g·K); k = 0.09248 + 1.571e-4·T W/(cm·K).",
                    validity_range_k: [4.0, 1600.0],
                    stated_fit_accuracy: "NIST (≤300 K): cp 2 %, k 2 %.  ANL-75-55 (>300 K): smoothed recommended values; underlying data to 1170 K (cp) / 1200 K (k), extrapolated by ANL through the solid region",
                    rrr_assumed: None,
                    notes: "Composite curve with the same splice discipline as stainless-steel-304: exact NIST value at 300 K, documented linear blend of the level offset over 300–500 K, pure ANL-75-55 316L correlation for T ≥ 500 K.  The NIST 316 cp fits join at 50 K with a 0.15 % step (within their 2 % accuracy).  NIST publishes the same k coefficients for 316 as for 304.  ANL-75-55 states the property difference between 316 and 316L is negligible; above ~1200 K the ANL 316L correlations are the report’s own extrapolation toward the melting range.  Capped at 1600 K; outside 4–1600 K the value is clamped to the nearest end of the range.",
                },
            },
        ),
        (
            "inconel-718",
            SolidMaterial {
                cp_table: sample_composite(
                    &[
                        seg(in718_cp_low, 298.0, 800.0),
                        seg(in718_cp_mid, 800.0, 900.0),
                        seg(
                            linear_bridge(
                                900.0,
                                in718_cp_mid(900.0),
                                1070.0,
                                in718_cp_high(1070.0),
                            ),
                            900.0,
                            1070.0,
                        ),
                        seg(in718_cp_high, 1070.0, 1375.0),
                    ],
                    MATERIAL_SAMPLE_TOL,
                ),
                k_table: Some(sample_composite(
                    &[
                        seg(in718_k_low, 298.0, 800.0),
                        seg(
                            linear_bridge(800.0, in718_k_low(800.0), 1173.0, in718_k_high(1173.0)),
                            800.0,
                            1173.0,
                        ),
                        seg(in718_k_high, 1173.0, 1375.0),
                    ],
                    MATERIAL_SAMPLE_TOL,
                )),
                provenance: SolidMaterialProvenance {
                    source: "A. Sh. Agazhanov, D. A. Samoshkin & Yu. M. Kozlovskii, \"Thermophysical properties of Inconel 718 alloy\", J. Phys.: Conf. Ser. 1382 (2019) 012175 (open access, CC-BY 3.0)",
                    url: "https://doi.org/10.1088/1742-6596/1382/1/012175",
                    fit_form: "cp [J/(g·K)]: 0.362 + 2.118e-4·T (298–800 K); −0.946 + 2.95e-3·T − 1.379e-6·T² (800–900 K); 0.639 − 3.355e-6·T (1070–1361 K, applied through 1375 K as in the paper’s Table 2).  k [W/(m·K)]: 5.291 + 0.0152·T + 1.382e-6·T² (298–800 K); 11.75 + 0.011·T − 9.327e-7·T² (1173–1375 K).",
                    validity_range_k: [298.0, 1375.0],
                    stated_fit_accuracy: "cp: 2–3 %; k: 3–5 % (per the source paper); correlation RMS deviations ≤0.5 % from the measured points",
                    rrr_assumed: None,
                    notes: "High-temperature range only (no credible low-T cp correlation is published for this catalogue); below 298 K the value is clamped to the 298 K value.  The γ″/δ phase-transformation intervals 900–1070 K (cp) and 800–1173 K (k) have no single-phase correlation in the source; the catalogue bridges them with a straight line between the two branch endpoints (documented approximation).  Above 1375 K the value is clamped.",
                },
            },
        ),
        (
            "ptfe",
            SolidMaterial {
                cp_table: sample_adaptive(&nist_ptfe_cp_fit, 4.0, 300.0, MATERIAL_SAMPLE_TOL),
                k_table: Some(sample_adaptive(
                    &nist_ptfe_k_fit,
                    4.0,
                    300.0,
                    MATERIAL_SAMPLE_TOL,
                )),
                provenance: SolidMaterialProvenance {
                    source: "NIST Cryogenic Material Properties Database, \"Teflon\" (PTFE) (Marquardt, Le & Radebaugh 2000)",
                    url: "https://trc.nist.gov/cryogenics/materials/Teflon/Teflon_rev.htm",
                    fit_form: "cp and k: log10(y) = 8th-order polynomial in log10(T)",
                    validity_range_k: [4.0, 300.0],
                    stated_fit_accuracy: "cp: 1.5 %; k: 5 % (per NIST database page)",
                    rrr_assumed: None,
                    notes: "Cryogenic range only: outside 4–300 K the value is clamped to the nearest end of the range. Tables are adaptive samples of the fits (≤1e-3 relative interpolation error).",
                },
            },
        ),
        (
            "g10-cr-normal",
            SolidMaterial {
                cp_table: sample_adaptive(&nist_g10_cp_fit, 4.0, 300.0, MATERIAL_SAMPLE_TOL),
                k_table: Some(sample_adaptive(
                    &nist_g10_k_normal_fit,
                    10.0,
                    300.0,
                    MATERIAL_SAMPLE_TOL,
                )),
                provenance: SolidMaterialProvenance {
                    source: "NIST Cryogenic Material Properties Database, \"G-10 CR (Fiberglass Epoxy)\" — NORMAL (through-thickness) direction k (Marquardt, Le & Radebaugh 2000)",
                    url: "https://trc.nist.gov/cryogenics/materials/G-10%20CR%20Fiberglass%20Epoxy/G10CRFiberglassEpoxy_rev.htm",
                    fit_form: "cp and k: log10(y) = 8th-order polynomial in log10(T)",
                    validity_range_k: [10.0, 300.0],
                    stated_fit_accuracy: "cp: 2 %; k: 5 % (per NIST database page)",
                    rrr_assumed: None,
                    notes: "Anisotropic composite: this entry carries the NORMAL (through-thickness) thermal conductivity; use g10-cr-warp for the in-plane (warp) direction.  cp equation range 4–300 K; k equation range 10–300 K.  Outside those ranges each value is clamped to the nearest end of its range.  Tables are adaptive samples of the fits (≤1e-3 relative interpolation error).",
                },
            },
        ),
        (
            "g10-cr-warp",
            SolidMaterial {
                cp_table: sample_adaptive(&nist_g10_cp_fit, 4.0, 300.0, MATERIAL_SAMPLE_TOL),
                k_table: Some(sample_adaptive(
                    &nist_g10_k_warp_fit,
                    12.0,
                    300.0,
                    MATERIAL_SAMPLE_TOL,
                )),
                provenance: SolidMaterialProvenance {
                    source: "NIST Cryogenic Material Properties Database, \"G-10 CR (Fiberglass Epoxy)\" — WARP (in-plane) direction k (Marquardt, Le & Radebaugh 2000)",
                    url: "https://trc.nist.gov/cryogenics/materials/G-10%20CR%20Fiberglass%20Epoxy/G10CRFiberglassEpoxy_rev.htm",
                    fit_form: "cp and k: log10(y) = 8th-order polynomial in log10(T)",
                    validity_range_k: [12.0, 300.0],
                    stated_fit_accuracy: "cp: 2 %; k: 5 % (per NIST database page)",
                    rrr_assumed: None,
                    notes: "Anisotropic composite: this entry carries the WARP (in-plane) thermal conductivity; use g10-cr-normal for the through-thickness direction.  cp equation range 4–300 K; k equation range 12–300 K.  Outside those ranges each value is clamped to the nearest end of its range.  Tables are adaptive samples of the fits (≤1e-3 relative interpolation error).",
                },
            },
        ),
    ]
}

// ---------------------------------------------------------------------------
// Spec shape classification (single dispatch order, shared by every consumer)
// ---------------------------------------------------------------------------

/// Spec shape. In TypeScript this was a runtime classification with the
/// precedence number → table → material → expression → timeTable; a typed
/// [`SolidPropertySpec`] carries exactly one shape, so the classification is
/// the variant (and `Unknown` only for an absent spec).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SolidPropertyShape {
    Constant,
    Table,
    Material,
    Expression,
    TimeTable,
    Unknown,
}

pub fn solid_property_shape(spec: Option<&SolidPropertySpec>) -> SolidPropertyShape {
    match spec {
        None => SolidPropertyShape::Unknown,
        Some(SolidPropertySpec::Constant(_)) => SolidPropertyShape::Constant,
        Some(SolidPropertySpec::Table { .. }) => SolidPropertyShape::Table,
        Some(SolidPropertySpec::Material { .. }) => SolidPropertyShape::Material,
        Some(SolidPropertySpec::Expression { .. }) => SolidPropertyShape::Expression,
        Some(SolidPropertySpec::TimeTable { .. }) => SolidPropertyShape::TimeTable,
    }
}

/// True for the `{ expression, tRange }` (custom T equation) shape.
pub fn is_expression_spec(spec: Option<&SolidPropertySpec>) -> bool {
    solid_property_shape(spec) == SolidPropertyShape::Expression
}

/// True for the `{ timeTable }` (time-varying) shape.
pub fn is_time_table_spec(spec: Option<&SolidPropertySpec>) -> bool {
    solid_property_shape(spec) == SolidPropertyShape::TimeTable
}

// ---------------------------------------------------------------------------
// Custom temperature equations — `{ expression, tRange }`
// ---------------------------------------------------------------------------

/// Sampling tolerance for expression curves (same convention as the NIST fit
/// sampling: ≤ 1e-3 relative deviation of the piecewise-linear chord).
const EXPRESSION_SAMPLE_TOL: f64 = 1e-3;
/// Hard cap on sampled knots — guards against non-convergent sampling (poles,
/// near-discontinuities) looping at float resolution.
const EXPRESSION_MAX_KNOTS: usize = 2049;

/// Adaptive expression sampler: like [`sample_adaptive`], but evaluates through
/// the safe expression engine with per-point finite/positive enforcement, an
/// owner-named error on any failure, a knot cap, and a float-exhaustion guard
/// (a midpoint that no longer strictly subdivides is treated as converged —
/// the chord is exact at representable resolution).
fn sample_expression_knots(
    f: &dyn Fn(f64) -> Result<f64, SolidPropertyError>,
    tmin: f64,
    tmax: f64,
    tol: f64,
    cap: usize,
    owner: &str,
    property: SolidProperty,
) -> Result<Vec<Pair>, SolidPropertyError> {
    let mut pts: Vec<Pair> = vec![[tmin, f(tmin)?], [tmax, f(tmax)?]];
    let mut stack: Vec<(f64, f64)> = vec![(tmin, tmax)];
    while let Some((a, b)) = stack.pop() {
        let m = 0.5 * (a + b);
        if !(m > a && m < b) {
            continue; // adjacent floats: chord is exact
        }
        let fm = f(m)?;
        let lin = 0.5 * (f(a)? + f(b)?);
        if (fm - lin).abs() > tol * fm.abs() {
            pts.push([m, fm]);
            if pts.len() > cap {
                return Err(SolidPropertyError::new(format!(
                    "{owner}: {property} expression could not be sampled to {} relative \
                     tolerance within {cap} knots (pole or discontinuity inside tRange?)",
                    js_number_to_string(tol)
                )));
            }
            stack.push((a, m));
            stack.push((m, b));
        }
    }
    pts.sort_by(|x, y| x[0].total_cmp(&y[0]));
    Ok(pts)
}

/// Sample an `{ expression, tRange }` spec into the canonical
/// [`PiecewiseLinearProperty`] (T-domain). The expression is compiled with the
/// SAFE expression engine (no eval) and evaluated with scope `{ T }` plus the
/// builtins. Fails with an owner-named error on: empty/unparseable source, an
/// invalid tRange (must be `[Tmin, Tmax]` finite, positive, increasing), or any
/// sampled value that is not finite and positive (the adaptive sampler probes
/// the whole range, so poles/negative regions inside tRange are caught here —
/// at context build / validation time, never mid-solve).
pub fn sample_expression_property(
    expression: &str,
    t_range: [f64; 2],
    property: SolidProperty,
    owner: &str,
) -> Result<PiecewiseLinearProperty, SolidPropertyError> {
    let errs = validate_expression_spec_shape(expression, t_range, property, owner);
    if !errs.is_empty() {
        return Err(SolidPropertyError::new(errs.join("; ")));
    }
    let compiled = compile_expression(expression).map_err(|e| {
        // Unreachable after validate_expression_spec_shape; kept as defense.
        SolidPropertyError::new(format!(
            "{owner}: {property} expression failed to parse: {}",
            e.message
        ))
    })?;
    let f = |t: f64| -> Result<f64, SolidPropertyError> {
        let v = compiled
            .evaluate_number(&Scope::new().with("T", t))
            .map_err(|e| {
                SolidPropertyError::new(format!(
                    "{owner}: {property} expression failed to evaluate at T={} K: {}",
                    js_number_to_string(t),
                    e.message
                ))
            })?;
        if !v.is_finite() || v <= 0.0 {
            return Err(SolidPropertyError::new(format!(
                "{owner}: {property} expression must be finite and positive over tRange \
                 (got {} at T={} K)",
                js_number_to_string(v),
                js_number_to_string(t)
            )));
        }
        Ok(v)
    };
    let [tmin, tmax] = t_range;
    let knots = sample_expression_knots(
        &f,
        tmin,
        tmax,
        EXPRESSION_SAMPLE_TOL,
        EXPRESSION_MAX_KNOTS,
        owner,
        property,
    )?;
    PiecewiseLinearProperty::new(&knots)
}

/// Structural checks for the `{ expression, tRange }` shape (no sampling).
fn validate_expression_spec_shape(
    expression: &str,
    t_range: [f64; 2],
    property: SolidProperty,
    owner: &str,
) -> Vec<String> {
    let mut errs = Vec::new();
    // JS `trim()` also strips U+FEFF.
    if expression
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
    {
        errs.push(format!(
            "{owner}: {property} expression must be a non-empty expression string"
        ));
        return errs;
    }
    if let Err(e) = compile_expression(expression) {
        errs.push(format!(
            "{owner}: {property} expression failed to parse: {}",
            e.message
        ));
        return errs;
    }
    let [lo, hi] = t_range;
    if !lo.is_finite() || lo <= 0.0 {
        errs.push(format!(
            "{owner}: {property} tRange lower bound must be a positive finite temperature in K (got {})",
            js_number_to_string(lo)
        ));
    } else if !hi.is_finite() || hi <= lo {
        errs.push(format!(
            "{owner}: {property} tRange must be increasing (got [{}, {}])",
            js_number_to_string(lo),
            js_number_to_string(hi)
        ));
    }
    errs
}

// ---------------------------------------------------------------------------
// Time-varying properties — `{ timeTable }`
// ---------------------------------------------------------------------------

/// Validate a `{ timeTable }` curve: x = time [s] — finite, ≥ 0, strictly
/// increasing; values finite and > 0. Mirrors `validate_table` with the time
/// domain. (Transient-mode-only enforcement lives in `validate`, which knows
/// the solve mode; this layer is mode-agnostic.)
fn validate_time_table(table: &[Pair], property: SolidProperty, owner: &str) -> Vec<String> {
    let mut errs = Vec::new();
    if table.len() < 2 {
        errs.push(format!(
            "{owner}: {property} timeTable needs at least 2 [t, value] points"
        ));
        return errs;
    }
    for (i, [t, v]) in table.iter().copied().enumerate() {
        if !t.is_finite() || t < 0.0 {
            errs.push(format!(
                "{owner}: {property} timeTable times must be non-negative finite seconds (point {i}: t={})",
                js_number_to_string(t)
            ));
            break;
        }
        if !v.is_finite() || v <= 0.0 {
            errs.push(format!(
                "{owner}: {property} timeTable values must be positive finite (point {i}: value={})",
                js_number_to_string(v)
            ));
            break;
        }
        if i > 0 && t <= table[i - 1][0] {
            errs.push(format!(
                "{owner}: {property} timeTable times must be strictly increasing (point {i})"
            ));
            break;
        }
    }
    errs
}

/// Resolve a `{ timeTable }` spec to a TIME-domain [`PiecewiseLinearProperty`]
/// (clamped at the end knots, like schedules). Returns `Ok(None)` for every
/// other shape so callers can dispatch
/// (`if let Some(tc) = resolve_solid_time_property(…)? { … } else { …existing… }`).
/// Fails with owner-named errors on malformed time tables (`validate` reports
/// these as config errors first).
pub fn resolve_solid_time_property(
    spec: &SolidPropertySpec,
    property: SolidProperty,
    owner: &str,
) -> Result<Option<PiecewiseLinearProperty>, SolidPropertyError> {
    let SolidPropertySpec::TimeTable { time_table } = spec else {
        return Ok(None);
    };
    let errs = validate_time_table(time_table, property, owner);
    if !errs.is_empty() {
        return Err(SolidPropertyError::new(errs.join("; ")));
    }
    PiecewiseLinearProperty::new(time_table).map(Some)
}

// ---------------------------------------------------------------------------
// Resolution & validation
// ---------------------------------------------------------------------------

/// A resolved T-domain property: a constant (legacy path — callers must keep
/// their existing constant handling) or a [`PiecewiseLinearProperty`].
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedSolidProperty {
    Constant(f64),
    Curve(PiecewiseLinearProperty),
}

/// Resolve a spec to either a constant number or a
/// [`PiecewiseLinearProperty`]. Fails on malformed specs (`validate` reports
/// these as config errors; the solver defends itself because the transient
/// solver does not run `validate_network`).
///
/// T-DOMAIN ONLY: `{ timeTable }` is time-varying and deliberately NOT
/// resolvable here — resolve it with [`resolve_solid_time_property`] so the
/// time curve can never be mistaken for a T curve.
pub fn resolve_solid_property(
    spec: &SolidPropertySpec,
    property: SolidProperty,
    owner: &str,
) -> Result<ResolvedSolidProperty, SolidPropertyError> {
    match spec {
        SolidPropertySpec::Constant(v) => Ok(ResolvedSolidProperty::Constant(*v)),
        SolidPropertySpec::Table { table } => {
            let errs = validate_table(table, property, owner);
            if !errs.is_empty() {
                return Err(SolidPropertyError::new(errs.join("; ")));
            }
            PiecewiseLinearProperty::new(table).map(ResolvedSolidProperty::Curve)
        }
        SolidPropertySpec::Material { material } => {
            PiecewiseLinearProperty::new(&get_solid_material_table(material, property)?)
                .map(ResolvedSolidProperty::Curve)
        }
        SolidPropertySpec::Expression {
            expression,
            t_range,
        } => sample_expression_property(expression, *t_range, property, owner)
            .map(ResolvedSolidProperty::Curve),
        SolidPropertySpec::TimeTable { .. } => Err(SolidPropertyError::new(format!(
            "{owner}: {property} timeTable is time-varying; resolve it with resolve_solid_time_property"
        ))),
    }
}

fn validate_table(table: &[Pair], property: SolidProperty, owner: &str) -> Vec<String> {
    let mut errs = Vec::new();
    if table.len() < 2 {
        errs.push(format!(
            "{owner}: {property} table needs at least 2 [T, value] points"
        ));
        return errs;
    }
    for (i, [t, v]) in table.iter().copied().enumerate() {
        if !t.is_finite() || t <= 0.0 {
            errs.push(format!(
                "{owner}: {property} table temperatures must be positive finite K (point {i}: T={})",
                js_number_to_string(t)
            ));
            break;
        }
        if !v.is_finite() || v <= 0.0 {
            errs.push(format!(
                "{owner}: {property} table values must be positive finite (point {i}: value={})",
                js_number_to_string(v)
            ));
            break;
        }
        if i > 0 && t <= table[i - 1][0] {
            errs.push(format!(
                "{owner}: {property} table temperatures must be strictly increasing (point {i})"
            ));
            break;
        }
    }
    errs
}

/// Config-validation entry point (used by `validate`). Returns error strings.
/// Mode-aware rules (timeTable needs transient mode) live in `validate`, which
/// knows `settings.mode`. A `None` spec is "required".
pub fn validate_solid_property_spec(
    spec: Option<&SolidPropertySpec>,
    property: SolidProperty,
    owner: &str,
) -> Vec<String> {
    let Some(spec) = spec else {
        return vec![format!("{owner}: {property} is required")];
    };
    match spec {
        SolidPropertySpec::Constant(v) => {
            if *v > 0.0 && v.is_finite() {
                Vec::new()
            } else {
                vec![format!("{owner}: {property} must be positive")]
            }
        }
        SolidPropertySpec::Table { table } => validate_table(table, property, owner),
        SolidPropertySpec::Material { material } => {
            let Some(m) = solid_material(material) else {
                return vec![format!(
                    "{owner}: unknown solid material \"{material}\". Known: {}",
                    known_materials()
                )];
            };
            if property == SolidProperty::K && m.k_table.is_none() {
                return vec![format!("{owner}: material \"{material}\" has no k curve")];
            }
            Vec::new()
        }
        SolidPropertySpec::Expression {
            expression,
            t_range,
        } => {
            let errs = validate_expression_spec_shape(expression, *t_range, property, owner);
            if !errs.is_empty() {
                return errs;
            }
            // Sampling check: the compiled expression must evaluate finite and
            // positive across the whole tRange (the adaptive sampler probes it).
            match sample_expression_property(expression, *t_range, property, owner) {
                Ok(_) => Vec::new(),
                Err(e) => vec![e.0],
            }
        }
        SolidPropertySpec::TimeTable { time_table } => {
            validate_time_table(time_table, property, owner)
        }
    }
}
