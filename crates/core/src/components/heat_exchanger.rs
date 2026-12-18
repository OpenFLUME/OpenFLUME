//! Two-stream heat exchanger.
//!
//! The exchanger is a branch component on one stream ("this" stream) that
//! names the branch carrying the other stream (`otherBranch`).  Its own
//! hydraulics are the K-factor resistance of [`FlowResistance`]; the other
//! stream keeps whatever component its branch has.  The duty couples the two
//! energy balances: the solver adds `Q` to the energy row of this stream's
//! outlet node and `−Q` to the other stream's outlet node, inside the same
//! Newton system as P, ṁ and h (`solver::kernel`), so the coupling is exact
//! at every iterate rather than lagged.
//!
//! # Lumped ε-NTU
//!
//! `C = |ṁ|·c_p` at each stream's inlet state, `C_min`, `C_max`,
//! `C_r = C_min/C_max`, `NTU = UA/C_min` and
//!
//! ```text
//! Q_this = ε(NTU, C_r) · C_min · (T_other,in − T_this,in)
//! ```
//!
//! with the effectiveness relations of Incropera, DeWitt, Bergman & Lavine,
//! *Fundamentals of Heat and Mass Transfer*, 6th ed. (Wiley, 2007), Table
//! 11.3, and for single-pass crossflow
//! with both streams unmixed the exact series of Mason, "Heat transfer in
//! cross flow", Proc. 2nd U.S. National Congress of Applied Mechanics
//! (ASME, 1955), pp. 801–803.  Each relation is written in a
//! form that stays exact through its removable singularities (`C_r → 1` in
//! counterflow, `C_r → 0` and `NTU → 0` everywhere) so the closed forms hold
//! to rounding at every operating point the Newton iteration visits.
//!
//! # Segmented (zone) mode
//!
//! For counterflow and parallel flow, `segments = N` replaces the lumped
//! relation by an equal-duty zone analysis with local properties: for a trial
//! duty `Q` both streams' enthalpies change by `Q/N` per zone, the zone end
//! temperatures come from `T(P_in, h)` of each stream's fluid, and each zone
//! needs `UA_k = (Q/N) / LMTD_k`.  The duty is the root of
//! `Σ UA_k(Q) = UA`.  This is the sub-heat-exchanger discretization of
//! Nellis & Klein, *Heat Transfer* (Cambridge University Press, 2009),
//! §8.6.3 (and §8.5.2 for a phase-changing stream), with each zone solved by
//! its LMTD;
//! with constant `c_p` it reproduces the lumped counterflow/parallel result as
//! `N → ∞` and, for a single zone, exactly (the LMTD and ε-NTU methods agree
//! for constant properties).  It captures an internal pinch that the inlet
//! `c_p` misses (cryogens, near-critical fluids, boiling on one side).  The
//! Jacobian of the implicitly defined duty follows from the implicit function
//! theorem: `dQ = −(∂F/∂θ)·dθ / (∂F/∂Q)`, both partials by dual numbers.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext, FlowResistance};
use crate::dual::Dual;
use crate::fluids::{FluidError, FluidModel, FluidModelExt, FluidResult};
use crate::math::DetMath;
use crate::scalar::Scalar;
use crate::schema::{BranchId, HeatExchangerArrangement};

/// Largest `NTU` the crossflow (both unmixed) series is summed at.  The series
/// needs about `NTU + 12·√NTU + 40` terms; above the cap ε is held at its
/// value there, within 0.6 % of the NTU → ∞ limit at `C_r = 1` and within
/// 1e-9 for `C_r ≤ 0.5` (pinned by
/// `crossflow_unmixed_series_is_flat_above_the_ntu_cap`).  NTU beyond 10⁴
/// arises in practice only at near-zero flow inside a Newton iteration.
pub const CROSSFLOW_SERIES_NTU_MAX: f64 = 1.0e4;

/// Largest `segments` count the validator accepts.
pub const MAX_SEGMENTS: u32 = 500;

/// The ε(NTU, C_r) relation of one evaluation, after the arrangement has been
/// resolved against flow direction and which stream has `C_min`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpsNtuRelation {
    Counterflow,
    ParallelFlow,
    /// Single-pass crossflow, both streams unmixed.
    CrossflowUnmixed,
    /// Single-pass crossflow, `C_max` mixed, `C_min` unmixed.
    CrossflowCmaxMixed,
    /// Single-pass crossflow, `C_min` mixed, `C_max` unmixed.
    CrossflowCminMixed,
}

impl EpsNtuRelation {
    pub const ALL: [EpsNtuRelation; 5] = [
        EpsNtuRelation::Counterflow,
        EpsNtuRelation::ParallelFlow,
        EpsNtuRelation::CrossflowUnmixed,
        EpsNtuRelation::CrossflowCmaxMixed,
        EpsNtuRelation::CrossflowCminMixed,
    ];

    /// The relation for `arrangement` when `flipped` (exactly one stream runs
    /// against its design direction) and `this_is_min` (this stream has
    /// `C_min`).
    #[must_use]
    pub fn resolve(
        arrangement: HeatExchangerArrangement,
        flipped: bool,
        this_is_min: bool,
    ) -> Self {
        use HeatExchangerArrangement as A;
        match arrangement {
            A::Counterflow if flipped => EpsNtuRelation::ParallelFlow,
            A::Counterflow => EpsNtuRelation::Counterflow,
            A::ParallelFlow if flipped => EpsNtuRelation::Counterflow,
            A::ParallelFlow => EpsNtuRelation::ParallelFlow,
            A::CrossflowUnmixed => EpsNtuRelation::CrossflowUnmixed,
            A::CrossflowThisMixed if this_is_min => EpsNtuRelation::CrossflowCminMixed,
            A::CrossflowThisMixed => EpsNtuRelation::CrossflowCmaxMixed,
            A::CrossflowOtherMixed if this_is_min => EpsNtuRelation::CrossflowCmaxMixed,
            A::CrossflowOtherMixed => EpsNtuRelation::CrossflowCminMixed,
        }
    }
}

/// `(1 − e^{−y})/y`, exact through `y = 0` (value 1).
///
/// Below `|y| = 0.5` the Maclaurin series `Σ (−y)ⁿ/(n+1)!` to n = 20
/// (truncation below `0.5²¹/22! ≈ 4e-28`); above it the direct form, whose
/// cancellation error is then at most a few ulp.
pub fn exprel_neg<S: Scalar>(y: S) -> S {
    if y.value().abs() < 0.5 {
        // Horner on Σ_{n=0}^{20} (−y)ⁿ/(n+1)!.
        let mut acc = S::constant(1.0 / factorial(21));
        for n in (0..20).rev() {
            acc = acc * (-y) + 1.0 / factorial(n + 1);
        }
        acc
    } else {
        (-y).exp().rsub(1.0) / y
    }
}

fn factorial(n: u32) -> f64 {
    (1..=n).fold(1.0, |a, k| a * f64::from(k))
}

/// Heat-exchanger effectiveness ε(NTU, C_r) of `relation`, `0 ≤ C_r ≤ 1`.
///
/// Incropera et al. (2007) Table 11.3, rewritten through
/// [`exprel_neg`] (`g(y) = (1 − e^{−y})/y`):
///
/// * counterflow: `ε = (1 − e^{−a})/(1 − C_r e^{−a})`,
///   `a = NTU(1 − C_r)`, equal to `NTU·g(a)/(NTU·g(a) + e^{−a})`, which is
///   `NTU/(1 + NTU)` at `C_r = 1` without a separate branch;
/// * parallel flow: `ε = (1 − e^{−NTU(1+C_r)})/(1 + C_r)
///   = NTU·g(NTU(1 + C_r))`;
/// * crossflow, `C_max` mixed: `ε = (1/C_r)(1 − e^{−C_r(1 − e^{−NTU})})
///   = w·g(C_r w)`, `w = 1 − e^{−NTU}`;
/// * crossflow, `C_min` mixed: `ε = 1 − e^{−(1/C_r)(1 − e^{−C_r NTU})}
///   = z·g(z)`, `z = NTU·g(C_r NTU)`;
/// * crossflow, both unmixed: Mason's (1955) exact series, see
///   [`crossflow_unmixed_effectiveness`].
pub fn effectiveness<S: Scalar>(relation: EpsNtuRelation, ntu: S, cr: S) -> S {
    match relation {
        EpsNtuRelation::Counterflow => {
            let a = ntu * cr.rsub(1.0);
            let ng = ntu * exprel_neg(a);
            ng / (ng + (-a).exp())
        }
        EpsNtuRelation::ParallelFlow => ntu * exprel_neg(ntu * (cr + 1.0)),
        EpsNtuRelation::CrossflowCmaxMixed => {
            let w = ntu * exprel_neg(ntu);
            w * exprel_neg(cr * w)
        }
        EpsNtuRelation::CrossflowCminMixed => {
            let z = ntu * exprel_neg(cr * ntu);
            z * exprel_neg(z)
        }
        EpsNtuRelation::CrossflowUnmixed => crossflow_unmixed_effectiveness(ntu, cr),
    }
}

/// Single-pass crossflow, both streams unmixed (Mason 1955):
///
/// ```text
/// ε = 1/(C_r·NTU) · Σ_{n≥0} [1 − e^{−NTU} Σ_{m≤n} NTUᵐ/m!]
///                         · [1 − e^{−C_r NTU} Σ_{m≤n} (C_r NTU)ᵐ/m!]
/// ```
///
/// Each bracket is a Poisson upper tail `P[Poisson(λ) > n]`.  The tails are
/// summed downward from far beyond the mode as positive terms
/// `e^{−λ} λᵐ/m!` (formed in logarithms, so `λ` up to the cap does not
/// underflow), and the `1/(C_r NTU)` is folded into the second tail as
/// `e^{−y} y^{m−1}/m!`, so neither `C_r → 0` nor `NTU → 0` cancels.
pub fn crossflow_unmixed_effectiveness<S: Scalar>(ntu: S, cr: S) -> S {
    if !(ntu.value() > 0.0) {
        return S::constant(0.0);
    }
    let ntu = if ntu.value() > CROSSFLOW_SERIES_NTU_MAX {
        S::constant(CROSSFLOW_SERIES_NTU_MAX)
    } else {
        ntu
    };
    let y = cr * ntu;
    let lam = ntu.value();
    let n_max = Scalar::ceil(lam + 12.0 * Scalar::sqrt(lam) + 40.0) as u32;
    let ln_ntu = ntu.ln();
    let ln_y = y.ln();
    // ln m! for m = 0..=n_max+1.
    let mut ln_fact = Vec::with_capacity(n_max as usize + 2);
    ln_fact.push(0.0);
    for m in 1..=n_max + 1 {
        let prev: f64 = ln_fact[m as usize - 1];
        ln_fact.push(prev + f64::from(m).dln());
    }
    // Downward recursion: tail_a(n) = Σ_{m>n} e^{−NTU} NTUᵐ/m!,
    // tail_b(n) = Σ_{m>n} e^{−y} y^{m−1}/m!  (= P[Poisson(y) > n]/y).
    let mut tail_a = S::constant(0.0);
    let mut tail_b = S::constant(0.0);
    let mut sum = S::constant(0.0);
    for n in (0..=n_max).rev() {
        let m = n + 1;
        let fm = f64::from(m);
        let pa = (ln_ntu * fm - ntu - ln_fact[m as usize]).exp();
        let pb = if m == 1 {
            (-y).exp()
        } else {
            (ln_y * (fm - 1.0) - y - ln_fact[m as usize]).exp()
        };
        tail_a += pa;
        tail_b += pb;
        sum += tail_a * tail_b;
    }
    sum
}

/// The inlet state of one stream as the duty needs it.
#[derive(Debug, Clone, Copy)]
pub struct StreamInlet<S> {
    /// Inlet pressure \[Pa\].
    pub p: S,
    /// Inlet specific enthalpy \[J/kg\].
    pub h: S,
    /// Inlet temperature \[K\].
    pub t: S,
    /// Inlet isobaric specific heat \[J/(kg·K)\].
    pub cp: S,
    /// Mass flow magnitude \[kg/s\].
    pub mdot: S,
}

/// The duty and the dimensionless groups of one evaluation.
#[derive(Debug, Clone, Copy)]
pub struct DutyEval<S> {
    /// Heat rate into this stream \[W\] (the other stream receives `−q`).
    pub q: S,
    /// Effectiveness `Q/Q_max`.
    pub effectiveness: f64,
    /// `UA/C_min` at the inlet `c_p`.
    pub ntu: f64,
    /// `C_min/C_max` at the inlet `c_p`.
    pub capacity_ratio: f64,
    /// Smallest hot-minus-cold temperature difference \[K\] along the
    /// exchanger: the terminal differences of the arrangement in lumped mode,
    /// the zone boundaries in segmented mode.  `None` without flow.
    pub pinch: Option<f64>,
}

/// A [`Scalar`] the segmented mode can evaluate fluid temperatures in.
pub trait FlashScalar: Scalar {
    /// `T(P, h)` of `fluid` \[K\].
    fn t_ph(fluid: &dyn FluidModel, p: Self, h: Self) -> FluidResult<Self>;
    /// A value carrying derivative `d` (`f64` drops it).
    fn with_derivative(v: f64, d: f64) -> Self;
}

impl FlashScalar for f64 {
    fn t_ph(fluid: &dyn FluidModel, p: f64, h: f64) -> FluidResult<f64> {
        Ok(fluid.state_ph(p, h)?.t)
    }
    fn with_derivative(v: f64, _d: f64) -> f64 {
        v
    }
}

impl FlashScalar for Dual {
    fn t_ph(fluid: &dyn FluidModel, p: Dual, h: Dual) -> FluidResult<Dual> {
        Ok(fluid.state_ph_dual(p, h)?.t)
    }
    fn with_derivative(v: f64, d: f64) -> Dual {
        Dual::new(v, d)
    }
}

/// The resolved parameters of one exchanger.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatExchangerSpec {
    pub other_branch: BranchId,
    pub arrangement: HeatExchangerArrangement,
    /// Overall conductance \[W/K\].
    pub ua: f64,
    /// Zone count of the segmented mode; `None` = lumped ε-NTU.
    pub segments: Option<u32>,
}

/// Lumped ε-NTU duty into this stream.  `flipped`: exactly one stream runs
/// against its design direction.
pub fn lumped_duty<S: Scalar>(
    arrangement: HeatExchangerArrangement,
    flipped: bool,
    ua: f64,
    this: &StreamInlet<S>,
    other: &StreamInlet<S>,
) -> DutyEval<S> {
    let c_this = this.mdot * this.cp;
    let c_other = other.mdot * other.cp;
    let this_is_min = c_this.value() <= c_other.value();
    let (c_min, c_max) = if this_is_min {
        (c_this, c_other)
    } else {
        (c_other, c_this)
    };
    // No flow on either side: no duty, for any UA (lim C_min·ε = 0).
    if !(c_min.value() > 0.0) || !(ua > 0.0) {
        return DutyEval {
            q: S::constant(0.0),
            effectiveness: 0.0,
            ntu: 0.0,
            capacity_ratio: 0.0,
            pinch: None,
        };
    }
    // A stream with no c_p (inside the two-phase dome) has an unbounded
    // capacity rate: C_r = 0, its temperature does not change.  Both
    // unbounded: two isothermal streams exchange UA·ΔT.
    if !c_min.value().is_finite() {
        return DutyEval {
            q: (other.t - this.t) * ua,
            effectiveness: 1.0,
            ntu: 0.0,
            capacity_ratio: 0.0,
            pinch: Some((this.t.value() - other.t.value()).abs()),
        };
    }
    let ntu = c_min.rdiv(ua);
    let cr = if c_max.value().is_finite() {
        c_min / c_max
    } else {
        S::constant(0.0)
    };
    let relation = EpsNtuRelation::resolve(arrangement, flipped, this_is_min);
    let eps = effectiveness(relation, ntu, cr);
    let q = eps * c_min * (other.t - this.t);
    // Terminal temperatures for the pinch report.
    let (t_this_out, t_other_out) = (
        this.t.value() + q.value() / c_this.value(),
        other.t.value() - q.value() / c_other.value(),
    );
    let (hot_in, hot_out, cold_in, cold_out) = if this.t.value() >= other.t.value() {
        (this.t.value(), t_this_out, other.t.value(), t_other_out)
    } else {
        (other.t.value(), t_other_out, this.t.value(), t_this_out)
    };
    let pinch = if relation == EpsNtuRelation::ParallelFlow {
        hot_out - cold_out
    } else {
        (hot_in - cold_out).min(hot_out - cold_in)
    };
    DutyEval {
        q,
        effectiveness: eps.value(),
        ntu: ntu.value(),
        capacity_ratio: cr.value(),
        pinch: Some(pinch),
    }
}

/// A failure of the segmented duty solve.
fn zone_error(msg: &str) -> FluidError {
    FluidError::property(format!("heat exchanger zone analysis: {msg}"))
}

/// One stream of the zone analysis.
struct ZoneStream<'a, S> {
    fluid: &'a dyn FluidModel,
    p: S,
    h_in: S,
    mdot: S,
}

/// `UA` required to move duty `q` hot → cold through `n` equal-duty zones,
/// and the smallest zone-boundary ΔT; `None` when some boundary ΔT ≤ 0 (the
/// duty is infeasible).
fn required_ua<S: FlashScalar>(
    n: u32,
    counterflow: bool,
    q: S,
    hot: &ZoneStream<'_, S>,
    cold: &ZoneStream<'_, S>,
) -> FluidResult<Option<(S, f64)>> {
    let nf = f64::from(n);
    let dq = q / nf;
    let mut dts: Vec<S> = Vec::with_capacity(n as usize + 1);
    for k in 0..=n {
        let kf = f64::from(k);
        let h_hot = hot.h_in - dq * kf / hot.mdot;
        // Counterflow: the cold stream at hot-side position k has already
        // taken up the duty of zones k..n; parallel flow: of zones 0..k.
        let cold_zones = if counterflow { nf - kf } else { kf };
        let h_cold = cold.h_in + dq * cold_zones / cold.mdot;
        let dt = S::t_ph(hot.fluid, hot.p, h_hot)? - S::t_ph(cold.fluid, cold.p, h_cold)?;
        if !(dt.value() > 0.0) {
            return Ok(None);
        }
        dts.push(dt);
    }
    let mut inv_sum = S::constant(0.0);
    let mut pinch = f64::INFINITY;
    for w in dts.windows(2) {
        let (d1, d2) = (w[0], w[1]);
        // LMTD = (d1 − d2)/ln(d1/d2) = d1·g(u), u = ln(d1/d2), g = exprel_neg.
        let lmtd = d1 * exprel_neg((d1 / d2).ln());
        inv_sum += lmtd.recip();
        pinch = pinch.min(d1.value()).min(d2.value());
    }
    Ok(Some((dq * inv_sum, pinch)))
}

/// Segmented (zone) duty into this stream; counterflow or parallel flow.
#[allow(clippy::too_many_arguments)]
pub fn segmented_duty<S: FlashScalar>(
    arrangement: HeatExchangerArrangement,
    flipped: bool,
    ua: f64,
    segments: u32,
    this: &StreamInlet<S>,
    other: &StreamInlet<S>,
    fluid_this: &dyn FluidModel,
    fluid_other: &dyn FluidModel,
) -> FluidResult<DutyEval<S>> {
    let counterflow = matches!(
        EpsNtuRelation::resolve(arrangement, flipped, true),
        EpsNtuRelation::Counterflow
    );
    let c_this = this.mdot.value() * this.cp.value();
    let c_other = other.mdot.value() * other.cp.value();
    let (c_min, c_max) = (c_this.min(c_other), c_this.max(c_other));
    let zero = DutyEval {
        q: S::constant(0.0),
        effectiveness: 0.0,
        ntu: 0.0,
        capacity_ratio: 0.0,
        pinch: None,
    };
    if !(this.mdot.value() > 0.0) || !(other.mdot.value() > 0.0) || !(ua > 0.0) {
        return Ok(zero);
    }
    let dt_in = this.t.value() - other.t.value();
    if dt_in == 0.0 {
        return Ok(DutyEval {
            ntu: ua / c_min,
            capacity_ratio: c_min / c_max,
            pinch: Some(0.0),
            ..zero
        });
    }
    let this_hot = dt_in > 0.0;
    let (hot_in, cold_in, f_hot, f_cold) = if this_hot {
        (this, other, fluid_this, fluid_other)
    } else {
        (other, this, fluid_other, fluid_this)
    };
    let values = |s: &StreamInlet<S>| (s.p.value(), s.h.value(), s.t.value(), s.mdot.value());
    let (p_h, h_h, t_h, m_h) = values(hot_in);
    let (p_c, h_c, t_c, m_c) = values(cold_in);
    // Upper bound of the duty: either stream brought to the other's inlet
    // temperature; the terminal ΔT is zero there, so the bound is infeasible.
    let q_hi = (m_h * (h_h - f_hot.enthalpy_pt(p_h, t_c)?))
        .min(m_c * (f_cold.enthalpy_pt(p_c, t_h)? - h_c));
    if !(q_hi > 0.0) {
        return Err(zone_error("no positive duty bracket"));
    }
    let hot_v = ZoneStream {
        fluid: f_hot,
        p: Dual::constant(p_h),
        h_in: Dual::constant(h_h),
        mdot: Dual::constant(m_h),
    };
    let cold_v = ZoneStream {
        fluid: f_cold,
        p: Dual::constant(p_c),
        h_in: Dual::constant(h_c),
        mdot: Dual::constant(m_c),
    };
    // Safeguarded Newton on F(Q) = UA_req(Q) − UA in the bracket (lo, hi):
    // F < 0 at lo (→ −UA as Q → 0), F > 0 or infeasible at hi.
    let (mut lo, mut hi) = (0.0_f64, q_hi);
    let mut q = 0.5 * q_hi;
    let mut solved: Option<(f64, f64, f64)> = None; // (q, dF/dQ, pinch)
    for _ in 0..200 {
        match required_ua(segments, counterflow, Dual::new(q, 1.0), &hot_v, &cold_v)? {
            None => {
                hi = q;
                q = 0.5 * (lo + hi);
            }
            Some((ua_req, pinch)) => {
                let f = ua_req.v - ua;
                if f < 0.0 {
                    lo = q;
                } else {
                    hi = q;
                }
                let newton = q - f / ua_req.d;
                let next = if ua_req.d > 0.0 && newton > lo && newton < hi {
                    newton
                } else {
                    0.5 * (lo + hi)
                };
                if (next - q).abs() <= 4.0 * f64::EPSILON * q || hi - lo <= 4.0 * f64::EPSILON * hi
                {
                    solved = Some((q, ua_req.d, pinch));
                    break;
                }
                q = next;
                solved = Some((q, ua_req.d, pinch));
            }
        }
    }
    let Some((q, df_dq, pinch)) = solved else {
        return Err(zone_error("no feasible duty found"));
    };
    // Implicit function theorem along the caller's seed direction: F with Q
    // held fixed and the inlet states as given carries ∂F/∂θ·dθ.
    let q_s = if S::HAS_DERIVATIVE {
        let hot_s = ZoneStream {
            fluid: f_hot,
            p: hot_in.p,
            h_in: hot_in.h,
            mdot: hot_in.mdot,
        };
        let cold_s = ZoneStream {
            fluid: f_cold,
            p: cold_in.p,
            h_in: cold_in.h,
            mdot: cold_in.mdot,
        };
        let df_dtheta = match required_ua(segments, counterflow, S::constant(q), &hot_s, &cold_s)? {
            Some((ua_req, _)) => ua_req.derivative(),
            None => 0.0,
        };
        S::with_derivative(q, -df_dtheta / df_dq)
    } else {
        S::constant(q)
    };
    let q_max = q_hi;
    Ok(DutyEval {
        q: if this_hot { -q_s } else { q_s },
        effectiveness: q / q_max,
        ntu: ua / c_min,
        capacity_ratio: c_min / c_max,
        pinch: Some(pinch),
    })
}

/// Mass flow \[kg/s\] at and below which a stream counts as stagnant and the
/// exchanger carries no duty.  The duty tends to zero with C_min, but the
/// outlet temperature `T_in + Q/(ṁ c_p)` does not: a stream at round-off
/// flow (1e-17 kg/s from a zero flow source) leaves its outlet node held
/// only by the energy row's 1 W floor, at ε = 1 and NTU ≈ 1e16, and the
/// iterate settles above the hot inlet.  1e-12 kg/s (1 nL/s of water) lies
/// below every flow the solver models; it is the reaction model's flow
/// floor as well.
pub const STAGNANT_MDOT: f64 = 1e-12;

/// Weight of the duty at stream flow `mdot` (≥ 0): `None` (full duty) from
/// 2·[`STAGNANT_MDOT`] up, 0 at and below [`STAGNANT_MDOT`], and the C¹
/// smoothstep `3τ² − 2τ³`, `τ = ṁ/ṁ₀ − 1`, between, so the Newton Jacobian
/// stays continuous through the cut-off.
pub fn stagnant_weight<S: Scalar>(mdot: S) -> Option<S> {
    let m = mdot.value();
    if !(m < 2.0 * STAGNANT_MDOT) {
        return None;
    }
    if !(m > STAGNANT_MDOT) {
        return Some(S::constant(0.0));
    }
    let tau = mdot / STAGNANT_MDOT - 1.0;
    Some(tau * tau * (tau * -2.0 + 3.0))
}

/// Two-stream heat exchanger branch: K-factor hydraulics on this side plus
/// the coupled duty (see the module documentation).
#[derive(Debug, Clone, PartialEq)]
pub struct HeatExchanger {
    pub resistance: FlowResistance,
    pub spec: HeatExchangerSpec,
}

impl HeatExchanger {
    pub fn new(k: f64, area: f64, spec: HeatExchangerSpec) -> Self {
        Self {
            resistance: FlowResistance::new(k, area),
            spec,
        }
    }

    /// Duty into this stream at the given inlet states.  A stream below
    /// [`STAGNANT_MDOT`] carries no duty (see [`stagnant_weight`]).
    pub fn duty<S: FlashScalar>(
        &self,
        flipped: bool,
        this: &StreamInlet<S>,
        other: &StreamInlet<S>,
        fluid_this: &dyn FluidModel,
        fluid_other: &dyn FluidModel,
    ) -> FluidResult<DutyEval<S>> {
        let w_this = stagnant_weight(this.mdot);
        let w_other = stagnant_weight(other.mdot);
        if w_this.is_some_and(|w| w.value() == 0.0) || w_other.is_some_and(|w| w.value() == 0.0) {
            return Ok(DutyEval {
                q: S::constant(0.0),
                effectiveness: 0.0,
                ntu: 0.0,
                capacity_ratio: 0.0,
                pinch: None,
            });
        }
        let mut eval = self.flowing_duty(flipped, this, other, fluid_this, fluid_other)?;
        for w in [w_this, w_other].into_iter().flatten() {
            eval.q *= w;
        }
        Ok(eval)
    }

    fn flowing_duty<S: FlashScalar>(
        &self,
        flipped: bool,
        this: &StreamInlet<S>,
        other: &StreamInlet<S>,
        fluid_this: &dyn FluidModel,
        fluid_other: &dyn FluidModel,
    ) -> FluidResult<DutyEval<S>> {
        let s = &self.spec;
        match s.segments {
            Some(n) if s.arrangement.supports_segments() => segmented_duty(
                s.arrangement,
                flipped,
                s.ua,
                n,
                this,
                other,
                fluid_this,
                fluid_other,
            ),
            _ => Ok(lumped_duty(s.arrangement, flipped, s.ua, this, other)),
        }
    }
}

impl BranchComponent for HeatExchanger {
    fn type_name(&self) -> &'static str {
        "heatExchanger"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn pressure_drop(
        &self,
        mdot: f64,
        rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(self.resistance.drop_generic(mdot, rho))
    }

    fn supports_dual(&self) -> bool {
        true
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        _mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Ok(self.resistance.drop_generic(mdot, rho))
    }

    fn area(&self) -> Option<f64> {
        Some(self.resistance.area)
    }
}
