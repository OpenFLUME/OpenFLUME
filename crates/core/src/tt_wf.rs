//! TT-WF — proposed two-temperature / wetted-fraction (TT-WF) cryogenic
//! chilldown closure.
//!
//! Design notes (transcribed from the TypeScript module header):
//!
//! ```text
//! Integrated at Phase 2: the correlations module wires it into
//! the conductor heat-transfer path with the accepted-step state lifecycle
//! (fWet/latch frozen mid-step, committed once per accepted transient step).
//!
//! This is a PROPOSED physics closure under evaluation — not a validated
//! model.
//!
//! ============================================================================
//! MODEL (DESIGN §§1–3), as implemented
//! ============================================================================
//! Conserved network state is unchanged (one P, h per fluid node).  Per axial
//! wall segment the closure carries ONE bounded accepted-step state
//!
//!     TtWfState = { fWet ∈ [0,1], rewetLatched ∈ {false,true} }
//!
//! fWet is the fraction of the segment behind the rewet front (subcell front
//! coordinate z_q = z_left + fWet·Δz), NOT a new phase fraction and NOT an
//! HTC multiplier.
//!
//! Two-temperature piece (DESIGN §1.A): the Darr–Hartwig algebraic
//! actual-quality / bulk-vapor-temperature reconstruction (P1 Eqs. 7, 9;
//! K = 5.26e−5·Re_l,in + 0.11), with the repository's corrected
//! single-phase-vapor convention T_v := max(T_v[Eq. 9], T_bulk)
//! (without the floor, Eq. 9 under-reads T_v by 40–80 K at NBS pressures
//! and over-injects wall heat ~9×).  All D-H sub-correlations are REUSED
//! from `dar_hartwig`, not reimplemented.
//!
//! Regime flux map (DESIGN §3): flux is the primary object.
//!   dry side  q_F(T_w) = D-H film boiling Nu_FB·k_g,sat·(T_w−T_v)/D
//!             (IAF/DFFB p-norm, x_a closure — P1 Eqs. 10–12),
//!   wet side  q_W(T_w) = the D-H C1-blended DB→NB→TB map anchored at the
//!             RAW T_wet (S1 Eq. 17 bridge q_NB(T_DNB)→q_FB(T_wet)); above
//!             T_wet the wet side is the film flux (the wall cannot stay
//!             wetted there), so q_W ≥ T_wet continuously equals q_F.
//!   mixture   q_bar = (1−fWet)·q_F + fWet·q_W     (axial area average)
//! At fWet = 0 / 1 this recovers the dry / wet maps exactly.
//!
//! Front evolution (DESIGN §2) — energy- AND liquid-supply-limited advance:
//!   χ_l = clamp((h_g(P) − h)/h_fg(P), 0, 1)   liquid availability gate
//!   j_l = G·χ_l/ρ_l,sat                        liquid superficial velocity [m/s]
//!   E'_q = m'_wall·[H_s(T_w) − H_s(T_DNB)]⁺ + ε_E   wall energy to remove [J/m]
//!   r_E = C_q·P_w·max(q_W − q_F, 0)/E'_q       energy-limited advance RATE [1/s]
//!   r_L = j_l/Δz                                supply-limited advance rate [1/s]
//!   r_q = smoothMin(r_E, r_L; ε_u)
//!   f_trial = fWet + dt·(1−fWet)·r_q ;  fWet' = clamp(f_trial, 0, 1)
//! The (1−f) factor gives a bounded, monotone smeared front.  H_s is the
//! solid enthalpy integral (∫cp dT — exact for tabulated cp, see
//! `solid_properties`).  q_bar is the SAME heat the wall loses and the
//! mixture gains; E'_q only limits the GEOMETRIC front advance, it is not an
//! additional energy sink (DESIGN §"Conservation and mesh integrity").
//!
//! Hysteresis (DESIGN §"Drying and hysteresis"): the accepted-step latch
//!   set    if T_w ≤ T_wet(G, P)
//!   clear  if T_w ≥ T_wet(G, P) + ΔT_h  AND  χ_l < χ_dry (= 0.02, fixed guard)
//!   retain otherwise.
//! While the latch is false the proposed fWet is held at 0 (a full reversed
//! dry-front speed is deliberately deferred by the DESIGN).  The latch and
//! fWet are READ-ONLY through all Newton/Picard iterations and rejected
//! trials; they advance once per accepted step.  This evaluator is PURE: it
//! reads the accepted state and returns a PROPOSED next state — the
//! integrator (Phase 2) commits it only after step acceptance.
//!
//! ============================================================================
//! DESIGN-DOC AMBIGUITIES RESOLVED HERE (hypotheses to test — the design
//! document is not shipped; no fitted constants)
//! ============================================================================
//! H1 (wet map above T_wet): the DESIGN specifies the wet side only as
//!    "DB-to-NB-to-TB".  We take the D-H blended map anchored at raw T_wet
//!    verbatim — which above T_wet IS the film branch — so q_W is C1 at
//!    T_wet, q_W(T_wet) = q_F(T_wet), and the energy limiter
//!    max(q_W − q_F, 0) shuts itself off exactly where rewet becomes
//!    impossible.  This is the most conservative reading (no extension of
//!    the reverse-slope transition bridge past its anchor).
//! H2 (front-speed units): as printed, DESIGN's u_E = C_q·P_w·(q_W−q_F)/E'_q
//!    has units 1/s while u_L = j_l has units m/s, and the printed update
//!    f + dt(1−f)u_q/Δz requires u_q in m/s.  The dimensionally consistent
//!    reading — adopted here — treats the printed u_E as the advance RATE
//!    r_E [1/s] and puts the 1/Δz with the liquid ceiling: r_L = j_l/Δz.
//!    The f-evolution is then exactly the printed arithmetic,
//!    f' = f + dt(1−f)·smoothMin(r_E, j_l/Δz), and is mesh-consistent:
//!    the energy limit is a local cooling rate (Δz-independent f-rate),
//!    the supply limit is a true speed (front cannot outrun the liquid).
//!    Equivalently one may report segment-traversal SPEEDS u = r·Δz.
//! H3 (E'_q cold-wall guard): DESIGN's E'_q bracket is negative when
//!    T_w < T_DNB (wall already colder than the rewet target).  We floor
//!    the bracket at 0 before adding ε_E, so a pre-cooled wall is purely
//!    liquid-supply-limited (r_E → huge, smoothMin picks r_L) instead of
//!    producing a nonsensical negative rate.
//!
//! ============================================================================
//! NUMERICS (solver devices, NOT physics — none are exposed as parameters)
//! ============================================================================
//!   C1 blend half-widths (0.5 K at T_wet/T_DNB, 0.25 K at T_sat), the IAF
//!   x_e ramp, the p-norm ε, the Re_l,in validity window, the L floor, and
//!   the |T_w − T_node| h_eff secant guard are inherited UNCHANGED from
//!   `dar_hartwig` (SPEC §7.2).  TT-WF adds exactly three fixed numerical
//!   tolerances: χ_dry (0.02 — DESIGN: "not fitted"), ε_E (1e−6 J/m), and
//!   ε_u (1e−12 1/s).  The only PHYSICAL parameters are C_q and ΔT_h.
//!
//! Everything in this module is PURE ALGEBRA over an explicit property
//! bundle (no solver state, no globals): every intermediate quantity is in
//! the result so tests can re-derive it independently.
//! ```
// NaN-aware guards: `!(x > 0.0)` is deliberately not `x <= 0.0` (NaN must take the guard branch).
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::manual_range_contains)]

use crate::dar_hartwig::{
    DH_BLEND_HALF_WIDTH, DH_DT_NODE_GUARD, DH_L_FRONT_MIN, DH_RE_LIN_MAX, DH_RE_LIN_MIN,
    DhClampKind, DhFilmCtx, DhRegime, DhRegimeMap, DhSatState, DhVaporProps, add_clamp,
    darr_hartwig_actual_quality, darr_hartwig_dnb_temperature, darr_hartwig_k,
    darr_hartwig_vapor_temperature, darr_hartwig_wet_temperature,
};
use crate::diagnostics::{
    TtWfEvaluationSummary, TtWfLatchTransition as DiagLatchTransition, TtWfLimiter as DiagLimiter,
};
use crate::js_compat::{js_max, js_min, js_number_to_string};

// ---------------------------------------------------------------------------
// Physical closure parameters (the ONLY ones — DESIGN §"Candidate Parameters")
// ---------------------------------------------------------------------------

/// TT-WF physical parameters. Both are GLOBALLY-fixed quantities with
/// pre-registered hard bounds; neither is a solver control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TtWfParams {
    /// C_q — ratio of actual to energy-limited rewet-front speed,
    /// dimensionless. Prior median 1; hard bounds \[0.25, 4\] (DESIGN).
    /// Identifiable from inter-station delay / warm-plateau duration.
    pub front_energy_factor: f64,
    /// ΔT_h — rewet-to-dry hysteresis temperature separation \[K\]. Prior
    /// scale ~1 K; hard bounds \[0, 5\] K (DESIGN); default 2 K matches the
    /// existing D-H latch offset (`DH_HYSTERESIS`, SPEC §7.4).
    pub rewet_hysteresis_offset_k: f64,
}

/// `Partial<TtWfParams>`: unset fields take the defaults.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TtWfParamsPartial {
    pub front_energy_factor: Option<f64>,
    pub rewet_hysteresis_offset_k: Option<f64>,
}

/// Defaults per the DESIGN recommendation: C_q = 1, ΔT_h = 2 K ("start with
/// no fitted parameters").
pub const TTWF_DEFAULT_PARAMS: TtWfParams = TtWfParams {
    front_energy_factor: 1.0,
    rewet_hysteresis_offset_k: 2.0,
};

/// Pre-registered hard bounds (DESIGN §"Candidate Parameters").
const TTWF_FRONT_ENERGY_FACTOR_MIN: f64 = 0.25;
const TTWF_FRONT_ENERGY_FACTOR_MAX: f64 = 4.0;
const TTWF_HYSTERESIS_MAX_K: f64 = 5.0;

/// Merge user partials over the defaults. Only the two known PHYSICAL keys
/// exist on [`TtWfParamsPartial`], so solver numerics (blend widths,
/// smooth-min ε, thresholds, iteration counts) cannot be smuggled in
/// (same structural-exclusion contract as `closure_params`). Range
/// enforcement is `validate`'s job; the evaluator re-checks bounds and
/// rejects out-of-range values as invalid input (never silently clamps a
/// physical parameter).
pub fn resolve_tt_wf_params(p: Option<TtWfParamsPartial>) -> TtWfParams {
    let p = p.unwrap_or_default();
    TtWfParams {
        front_energy_factor: p
            .front_energy_factor
            .unwrap_or(TTWF_DEFAULT_PARAMS.front_energy_factor),
        rewet_hysteresis_offset_k: p
            .rewet_hysteresis_offset_k
            .unwrap_or(TTWF_DEFAULT_PARAMS.rewet_hysteresis_offset_k),
    }
}

/// Bounds check used by the evaluator (defense in depth behind `validate`).
fn tt_wf_params_in_bounds(p: &TtWfParams) -> bool {
    p.front_energy_factor.is_finite()
        && p.front_energy_factor >= TTWF_FRONT_ENERGY_FACTOR_MIN
        && p.front_energy_factor <= TTWF_FRONT_ENERGY_FACTOR_MAX
        && p.rewet_hysteresis_offset_k.is_finite()
        && p.rewet_hysteresis_offset_k >= 0.0
        && p.rewet_hysteresis_offset_k <= TTWF_HYSTERESIS_MAX_K
}

// ---------------------------------------------------------------------------
// Fixed numerical tolerances (solver numerics — NOT fit parameters, DESIGN)
// ---------------------------------------------------------------------------

/// χ_dry: liquid-availability floor for the drying rule (DESIGN: "a fixed
/// numerical/physical guard to avoid drying on roundoff-quality vapor;
/// it is not fitted").
pub const TTWF_CHI_DRY: f64 = 0.02;

/// ε_E: floor on E'_q \[J/m\] — keeps r_E finite for a pre-cooled wall;
/// 9+ orders below physical values (m'·c_p·ΔT ≳ 10³ J/m).
pub const TTWF_FRONT_ENERGY_EPS: f64 = 1e-6;

/// ε_u: smoothMin tolerance on advance RATES \[1/s\] (DESIGN: "a fixed
/// numerical tolerance, not a fitted parameter").
pub const TTWF_SMOOTH_MIN_EPS: f64 = 1e-12;

// ---------------------------------------------------------------------------
// Accepted-step state
// ---------------------------------------------------------------------------

/// Bounded accepted-step TT-WF state of ONE axial wall segment. Read-only
/// inside all Newton/Picard iterations and rejected trials; advanced once
/// per accepted step by committing a proposed state from [`evaluate_tt_wf`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TtWfState {
    /// Wetted fraction f_w ∈ \[0,1\]: subcell front coordinate z_q = z_left + f_w·Δz.
    pub f_wet: f64,
    /// Rewet-hysteresis latch (DESIGN §"Drying and hysteresis").
    pub rewet_latched: bool,
}

/// Hot/dry initial state (un-rewetted wall).
pub const TTWF_INITIAL_STATE: TtWfState = TtWfState {
    f_wet: 0.0,
    rewet_latched: false,
};

/// Memoryless initialization from a wall temperature (mirrors the D-H
/// latch initialization at t = 0): a wall already at/below T_wet starts
/// wetted (f = 1, latched); a hotter wall starts dry (f = 0, unlatched).
pub fn init_tt_wf_state(tw: f64, t_wet: f64) -> TtWfState {
    if tw <= t_wet {
        TtWfState {
            f_wet: 1.0,
            rewet_latched: true,
        }
    } else {
        TtWfState {
            f_wet: 0.0,
            rewet_latched: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// Wall energy context of the segment (DESIGN §2): wall mass per axial
/// length m'_wall \[kg/m\] and the solid enthalpy integral H_s(T) \[J/kg\]
/// (∫cp dT — exact for tabulated cp via `PiecewiseLinearProperty::integral`;
/// for constant cp, H_s(T) = cp·T). Only DIFFERENCES of H_s are used.
#[derive(Clone, Copy)]
pub struct TtWfWallContext<'a> {
    /// kg/m
    pub mass_per_length: f64,
    /// J/kg
    pub enthalpy: &'a dyn Fn(f64) -> f64,
}

impl std::fmt::Debug for TtWfWallContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TtWfWallContext")
            .field("mass_per_length", &self.mass_per_length)
            .finish_non_exhaustive()
    }
}

pub struct TtWfEvaluateArgs<'a> {
    /// Saturation-state properties at local P (same bundle as `dar_hartwig`).
    pub sat: &'a DhSatState,
    /// Vapor PT lookup at local P (implementation clamps T into validity).
    pub vapor_props: &'a dyn Fn(f64) -> DhVaporProps,
    /// K, local wall temperature (evaluation state)
    pub tw: f64,
    /// K, fluid-node bulk temperature statePH(P,h).T — the T_v floor
    /// (corrected SP convention, see header) and the h_eff secant reference.
    pub t_node: f64,
    /// J/kg, fluid-node mixture specific enthalpy (drives x_e AND χ_l — the
    /// two-temperature closure and the liquid-availability gate both read the
    /// same conserved enthalpy, DESIGN §§1–2).
    pub h_node: f64,
    /// kg/m²·s, local mass flux (≥ 0)
    pub g: f64,
    /// m, tube inner diameter
    pub d: f64,
    /// m, axial distance from the quench front (D-H IAF term)
    pub l: f64,
    /// inlet liquid Reynolds (one global value per pipe)
    pub re_lin: f64,
    /// m, axial length Δz of the segment
    pub segment_length: f64,
    /// s, ACCEPTED-step size for the fWet/latch proposal. The flux/h_eff
    /// part of the result is independent of dt (dt only scales the proposal);
    /// dt = 0 proposes the accepted state unchanged.
    pub dt: f64,
    /// ACCEPTED state — read-only, never mutated.
    pub state: TtWfState,
    pub wall: TtWfWallContext<'a>,
    pub params: Option<TtWfParamsPartial>,
}

// ---------------------------------------------------------------------------
// Result
// ---------------------------------------------------------------------------

/// Which ceiling bound the front advance this evaluation. `None` ⇔ no
/// advance possible (q_W ≤ q_F: the wall is too hot for the wet side to
/// out-extract the dry side, DESIGN §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtWfLimiter {
    Energy,
    Supply,
    None,
}

impl TtWfLimiter {
    /// The TypeScript `TtWfLimiter` string.
    pub fn as_str(self) -> &'static str {
        match self {
            TtWfLimiter::Energy => "energy",
            TtWfLimiter::Supply => "supply",
            TtWfLimiter::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtWfLatchTransition {
    Set,
    Cleared,
    Unchanged,
}

impl TtWfLatchTransition {
    /// The TypeScript `TtWfLatchTransition` string.
    pub fn as_str(self) -> &'static str {
        match self {
            TtWfLatchTransition::Set => "set",
            TtWfLatchTransition::Cleared => "cleared",
            TtWfLatchTransition::Unchanged => "unchanged",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TtWfResult {
    // --- two-temperature closure (D-H algebra, reused) ---
    /// equilibrium quality (h − h_f)/h_fg
    pub xe: f64,
    /// actual quality (P1 Eq. 7)
    pub xa: f64,
    /// K, bulk vapor temperature (Eq. 9 floored at T_bulk)
    pub tv: f64,
    /// K, rewet temperature (P1 Eq. 18, T_cr-capped)
    pub t_wet: f64,
    /// K, NB/TB boundary (P1 Eq. 19, collapse-shifted if needed)
    pub t_dnb: f64,
    // --- regime flux map (DESIGN §3) ---
    /// W/m², q_F(T_w) — D-H film boiling on (T_w − T_v)
    pub q_dry: f64,
    /// W/m², q_W(T_w) — D-H DB/NB/TB map anchored at T_wet
    pub q_wet: f64,
    /// Area-average wall→fluid flux (1−f)·q_F + f·q_W at the ACCEPTED f \[W/m²\].
    pub q_bar: f64,
    /// Guarded secant h_eff = q_bar/(T_w − T_node) \[W/m²K\].
    pub h_eff: f64,
    /// true if |T_w − T_node| < 0.1 K and the guarded secant was used.
    pub h_eff_guarded: bool,
    /// Blend weights of the area average (accepted state, read-only):
    /// `wet_weight` = fWet, `dry_weight` = 1 − fWet.
    pub wet_weight: f64,
    pub dry_weight: f64,
    /// Un-blended regime label of the dry side at T_w (`Fb` or `Sp`).
    pub dry_regime: DhRegime,
    /// Un-blended regime label of the wet side at T_w (`Db`, `Nb`, `Tb` or `Fb`).
    pub wet_regime: DhRegime,
    // --- front evolution (DESIGN §2) ---
    /// liquid availability ∈ \[0,1\]
    pub chi_l: f64,
    /// m/s, liquid superficial velocity G·χ_l/ρ_l
    pub j_l: f64,
    /// J/m, E'_q actually used (floored)
    pub front_energy_per_length: f64,
    /// 1/s, r_E = C_q·P_w·max(q_W−q_F,0)/E'_q
    pub r_energy: f64,
    /// 1/s, r_L = j_l/Δz
    pub r_liquid: f64,
    /// 1/s, r_q = smoothMin(r_E, r_L; ε_u)
    pub r_front: f64,
    /// Equivalent segment-traversal speed r_q·Δz \[m/s\] (interpretive; the
    /// f-evolution above is the conservative mesh-consistent form, H2).
    pub front_speed: f64,
    pub limiter: TtWfLimiter,
    // --- proposed next state (commit ONLY after step acceptance) ---
    pub proposed_state: TtWfState,
    pub latch_transition: TtWfLatchTransition,
    /// true if the bounded update pulled f_trial back into \[0,1\].
    pub f_wet_clamped: bool,
    /// D-H validity guards that fired (pass-through; count via diagnostics).
    pub clamps: Vec<DhClampKind>,
    /// Resolved physical parameters used.
    pub params: TtWfParams,
}

/// Rejected input of [`evaluate_tt_wf`] (fail loud, never silently repair —
/// the `invalidInput` counter of the caller). The text is the TypeScript
/// `{ ok: false, reason }` string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct TtWfInvalidInput {
    pub reason: String,
}

pub type TtWfOutcome = Result<TtWfResult, TtWfInvalidInput>;

/// The fields of an evaluation outcome that the diagnostics counters read
/// (`diagnostics::record_tt_wf_evaluation`, the TS `recordTtWfEvaluation`).
pub fn tt_wf_evaluation_summary(outcome: &TtWfOutcome) -> TtWfEvaluationSummary {
    match outcome {
        Err(_) => TtWfEvaluationSummary {
            ok: false,
            f_wet_clamped: false,
            latch_transition: DiagLatchTransition::None,
            rewet_latched: false,
            r_front: 0.0,
            limiter: DiagLimiter::None,
        },
        Ok(r) => TtWfEvaluationSummary {
            ok: true,
            f_wet_clamped: r.f_wet_clamped,
            latch_transition: match r.latch_transition {
                TtWfLatchTransition::Set => DiagLatchTransition::Set,
                TtWfLatchTransition::Cleared => DiagLatchTransition::Cleared,
                TtWfLatchTransition::Unchanged => DiagLatchTransition::None,
            },
            rewet_latched: r.proposed_state.rewet_latched,
            r_front: r.r_front,
            limiter: match r.limiter {
                TtWfLimiter::Energy => DiagLimiter::Energy,
                TtWfLimiter::Supply => DiagLimiter::Supply,
                TtWfLimiter::None => DiagLimiter::None,
            },
        },
    }
}

// ---------------------------------------------------------------------------
// Pure pieces (exported so tests can re-derive every intermediate)
// ---------------------------------------------------------------------------

/// smoothMin(a,b;ε) = ½(a+b − √((a−b)² + ε²)) — differentiable (DESIGN §2).
pub fn tt_wf_smooth_min_eps(a: f64, b: f64, eps: f64) -> f64 {
    0.5 * (a + b - ((a - b) * (a - b) + eps * eps).sqrt())
}

/// [`tt_wf_smooth_min_eps`] with the fixed ε_u = [`TTWF_SMOOTH_MIN_EPS`].
pub fn tt_wf_smooth_min(a: f64, b: f64) -> f64 {
    tt_wf_smooth_min_eps(a, b, TTWF_SMOOTH_MIN_EPS)
}

/// Liquid-availability gate χ_l = clamp((h_g − h)/h_fg, 0, 1) (DESIGN §2).
/// NOT a literal volume fraction: it goes to zero for a strongly superheated
/// mixture and prevents rewetting without latent-capable inflow.
pub fn tt_wf_liquid_availability(h_node: f64, sat: &DhSatState) -> f64 {
    let hg = sat.hf + sat.hfg;
    let chi = (hg - h_node) / sat.hfg;
    js_min(1.0, js_max(0.0, chi))
}

/// Wetted perimeter of a circular tube, P_w = π·D \[m\].
pub fn tt_wf_wetted_perimeter(d: f64) -> f64 {
    std::f64::consts::PI * d
}

/// Wall energy per axial length the front must remove [J/m]:
///   E'_q = m'_wall·\[H_s(T_w) − H_s(T_DNB)\]⁺ + ε_E
/// (DESIGN §2 with the H3 cold-wall floor, see header). E'_q only limits
/// the GEOMETRIC front advance; it is not an energy sink.
pub fn tt_wf_front_energy_per_length(wall: &TtWfWallContext<'_>, tw: f64, t_dnb: f64) -> f64 {
    let d_h = (wall.enthalpy)(tw) - (wall.enthalpy)(t_dnb);
    wall.mass_per_length * js_max(d_h, 0.0) + TTWF_FRONT_ENERGY_EPS
}

/// Rewet-hysteresis latch rule (DESIGN §"Drying and hysteresis"):
///   set    if T_w ≤ T_wet
///   clear  if T_w ≥ T_wet + ΔT_h AND χ_l < χ_dry
///   retain otherwise.
/// Pure: returns the PROPOSED latch; never mutates the accepted state.
pub fn tt_wf_latch_update(
    tw: f64,
    t_wet: f64,
    chi_l: f64,
    latched: bool,
    hysteresis_k: f64,
) -> bool {
    if tw <= t_wet {
        return true;
    }
    if tw >= t_wet + hysteresis_k && chi_l < TTWF_CHI_DRY {
        return false;
    }
    latched
}

/// Result of [`tt_wf_wetted_fraction_update`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TtWfFractionUpdate {
    pub f_next: f64,
    pub r_front: f64,
    pub clamped: bool,
    pub limiter: TtWfLimiter,
}

/// Accepted-step wetted-fraction update (DESIGN §2, units-repaired per H2):
///   f_trial = f + dt·(1−f)·smoothMin(r_E, r_L; ε_u),  f' = clamp(f_trial, 0, 1).
/// With the latch false the front is held at f = 0 (a reversed dry-front
/// speed is deliberately deferred by the DESIGN). The (1−f) factor gives a
/// bounded, monotone smeared front; f can never decrease while latched
/// (r_q ≥ −ε_u/2 by smoothMin construction, and the clamp is counted).
///
/// The TypeScript signature also carries an unused `segmentLength`; it is
/// dropped here.
pub fn tt_wf_wetted_fraction_update(
    f: f64,
    latched_next: bool,
    r_energy: f64,
    r_liquid: f64,
    dt: f64,
) -> TtWfFractionUpdate {
    // Both rates are non-negative BY CONSTRUCTION (r_E carries max(q_W−q_F, 0);
    // r_L = j_l/Δz with G, χ_l ≥ 0). smoothMin undershoots by up to ε_u/2 at
    // a = b (differentiable-by-design artifact); since a negative front rate
    // would be a reversed dry-front speed — which the DESIGN deliberately
    // defers — the rate is floored at 0. The floor only cancels the
    // ε-undershoot; it can never bind a physically positive rate.
    let r_front = js_max(tt_wf_smooth_min(r_energy, r_liquid), 0.0);
    let limiter = if r_energy <= 0.0 {
        TtWfLimiter::None
    } else if r_energy < r_liquid {
        TtWfLimiter::Energy
    } else {
        TtWfLimiter::Supply
    };
    if !latched_next {
        return TtWfFractionUpdate {
            f_next: 0.0,
            r_front,
            clamped: f != 0.0,
            limiter,
        };
    }
    let f_trial = f + dt * (1.0 - f) * r_front;
    let f_next = js_min(1.0, js_max(0.0, f_trial));
    // `f_next != f_trial` is true for NaN, as in JS.
    TtWfFractionUpdate {
        f_next,
        r_front,
        clamped: f_next != f_trial,
        limiter,
    }
}

// ---------------------------------------------------------------------------
// Input validation (fail loud, never silently repair — invalidInput counter)
// ---------------------------------------------------------------------------

fn invalid(reason: String) -> TtWfInvalidInput {
    TtWfInvalidInput { reason }
}

fn num(x: f64) -> String {
    js_number_to_string(x)
}

/// `JSON.stringify` of a number (non-finite values print as `null`).
fn json_num(x: f64) -> String {
    if x.is_finite() {
        js_number_to_string(x)
    } else {
        "null".to_string()
    }
}

fn validate_inputs(args: &TtWfEvaluateArgs<'_>, params: &TtWfParams) -> Option<String> {
    let fin = f64::is_finite;
    if !fin(args.tw) || args.tw <= 0.0 {
        return Some(format!(
            "Tw must be finite positive K (got {})",
            num(args.tw)
        ));
    }
    if !fin(args.t_node) || args.t_node <= 0.0 {
        return Some(format!(
            "Tnode must be finite positive K (got {})",
            num(args.t_node)
        ));
    }
    if !fin(args.h_node) {
        return Some(format!("hNode must be finite (got {})", num(args.h_node)));
    }
    if !fin(args.g) || args.g < 0.0 {
        return Some(format!("G must be finite >= 0 (got {})", num(args.g)));
    }
    if !fin(args.d) || args.d <= 0.0 {
        return Some(format!("D must be finite positive (got {})", num(args.d)));
    }
    if !fin(args.l) {
        return Some(format!("L must be finite (got {})", num(args.l)));
    }
    if !fin(args.re_lin) {
        return Some(format!("ReLin must be finite (got {})", num(args.re_lin)));
    }
    if !fin(args.segment_length) || args.segment_length <= 0.0 {
        return Some(format!(
            "segmentLength must be finite positive (got {})",
            num(args.segment_length)
        ));
    }
    if !fin(args.dt) || args.dt < 0.0 {
        return Some(format!("dt must be finite >= 0 (got {})", num(args.dt)));
    }
    if !fin(args.wall.mass_per_length) || args.wall.mass_per_length <= 0.0 {
        return Some(format!(
            "wall.massPerLength must be finite positive (got {})",
            num(args.wall.mass_per_length)
        ));
    }
    if !fin(args.state.f_wet) || args.state.f_wet < 0.0 || args.state.f_wet > 1.0 {
        return Some(format!(
            "state.fWet must be in [0,1] (got {})",
            num(args.state.f_wet)
        ));
    }
    if !tt_wf_params_in_bounds(params) {
        return Some(format!(
            "ttWf params out of bounds: frontEnergyFactor in [{}, {}], rewetHysteresisOffsetK in [0, {}] (got {{\"frontEnergyFactor\":{},\"rewetHysteresisOffsetK\":{}}})",
            num(TTWF_FRONT_ENERGY_FACTOR_MIN),
            num(TTWF_FRONT_ENERGY_FACTOR_MAX),
            num(TTWF_HYSTERESIS_MAX_K),
            json_num(params.front_energy_factor),
            json_num(params.rewet_hysteresis_offset_k),
        ));
    }
    let s = args.sat;
    if !fin(s.t_sat) || s.t_sat <= 0.0 {
        return Some(format!(
            "sat.Tsat must be finite positive (got {})",
            num(s.t_sat)
        ));
    }
    if !fin(s.hf) || !fin(s.hfg) || !(s.hfg > 0.0) {
        return Some(format!(
            "sat.hf/hfg invalid (hf={}, hfg={})",
            num(s.hf),
            num(s.hfg)
        ));
    }
    if !fin(s.rhof) || !(s.rhof > 0.0) {
        return Some(format!(
            "sat.rhof must be finite positive (got {})",
            num(s.rhof)
        ));
    }
    None
}

// ---------------------------------------------------------------------------
// Main evaluator
// ---------------------------------------------------------------------------

/// Evaluate the TT-WF closure at one segment/state. PURE: reads the
/// ACCEPTED state, returns fluxes/regimes/diagnostics AND a PROPOSED next
/// state; mutates nothing. The integrator commits `proposed_state` only after
/// the step is accepted (frozen through Newton/Picard and rejected trials —
/// docs/solver-convergence.md is the standing warning).
pub fn evaluate_tt_wf(args: &TtWfEvaluateArgs<'_>) -> TtWfOutcome {
    let params = resolve_tt_wf_params(args.params);
    if let Some(bad) = validate_inputs(args, &params) {
        return Err(invalid(bad));
    }

    let sat = args.sat;
    let (tw, t_node, g, d) = (args.tw, args.t_node, args.g, args.d);
    let mut clamps: Vec<DhClampKind> = Vec::new();

    // --- D-H validity guards (SPEC §2.10), identical to evaluate_darr_hartwig ---
    let mut re_lin = args.re_lin;
    if !(re_lin >= DH_RE_LIN_MIN && re_lin <= DH_RE_LIN_MAX) {
        re_lin = js_min(DH_RE_LIN_MAX, js_max(DH_RE_LIN_MIN, re_lin));
        add_clamp(&mut clamps, DhClampKind::Relin);
    }
    let mut l = args.l;
    if !(l >= DH_L_FRONT_MIN) {
        l = DH_L_FRONT_MIN;
        add_clamp(&mut clamps, DhClampKind::FrontDistance);
    }

    // --- Boundary temperatures. TT-WF anchors the wet map at the RAW T_wet:
    //     ΔT_h lives in the accepted-step LATCH, not in a shifted map anchor
    //     (H1; contrast the D-H latch which shifts T_wet,eff). ---
    let wet = darr_hartwig_wet_temperature(g, d, sat.rhof, sat.sigma, sat.t_cr);
    if wet.clamped {
        add_clamp(&mut clamps, DhClampKind::TwetCrit);
    }
    let t_wet = wet.t_wet;
    let mut t_dnb = darr_hartwig_dnb_temperature(sat.t_sat);
    if t_dnb > t_wet - 2.0 * DH_BLEND_HALF_WIDTH {
        // Near-critical regime-map collapse guard (same as dar_hartwig).
        t_dnb = t_wet - 2.0 * DH_BLEND_HALF_WIDTH;
        add_clamp(&mut clamps, DhClampKind::RegimeCollapse);
    }

    // --- Two-temperature closure (P1 Eqs. 7, 9 + corrected SP convention) ---
    let xe = (args.h_node - sat.hf) / sat.hfg;
    let k = darr_hartwig_k(re_lin);
    let xa = darr_hartwig_actual_quality(xe, k);
    let mut tv = darr_hartwig_vapor_temperature(xe, xa, sat.hfg, sat.cpg, sat.t_sat);
    if tv < t_node {
        tv = t_node; // T_v = max(T_v, T_bulk) — see dar_hartwig header
    }
    if tv > sat.t_vap_max {
        tv = sat.t_vap_max;
        add_clamp(&mut clamps, DhClampKind::TvapLimit);
    }
    let rho_v = if xa > 0.0 {
        (args.vapor_props)(tv).rho
    } else {
        sat.rhog
    };

    // --- Regime flux map (DESIGN §3). The shared `DhRegimeMap` is the
    //     blended q(T_w) of evaluate_darr_hartwig with latch=false
    //     (T_wet,eff = T_wet) term for term and in the same operation order,
    //     so TT-WF's wet side is the D-H map bit-for-bit below T_wet and its
    //     dry side is D-H's film branch (test F asserts the agreement). ---
    let map = DhRegimeMap::new(
        DhFilmCtx {
            g,
            d,
            l,
            xe,
            xa,
            tv,
            rho_v,
            sat,
            vapor_props: args.vapor_props,
        },
        t_node,
        t_wet,
        t_dnb,
    );

    let q_dry = map.q_fb(tw);
    let q_wet = map.q(tw);

    // --- Area average at the ACCEPTED fWet (DESIGN §"Conservation"): the
    //     same q_bar heats the mixture and cools the wall; fWet creates no
    //     latent heat. ---
    let f = args.state.f_wet;
    let q_bar_at = |t: f64| (1.0 - f) * map.q_fb(t) + f * map.q(t);
    let q_bar = (1.0 - f) * q_dry + f * q_wet;

    // --- Guarded secant h_eff (identical contract to dar_hartwig's header):
    //     h_eff = q_bar/(T_w − T_node), and within 0.1 K of the node
    //     temperature the secant through the guarded point is used, so h_eff
    //     stays finite as T_w → T_node. ---
    let d_tn = tw - t_node;
    let h_eff;
    let mut h_eff_guarded = false;
    if d_tn.abs() >= DH_DT_NODE_GUARD {
        h_eff = q_bar / d_tn;
    } else {
        let sgn = if d_tn >= 0.0 { 1.0 } else { -1.0 };
        h_eff = q_bar_at(t_node + sgn * DH_DT_NODE_GUARD) / (sgn * DH_DT_NODE_GUARD);
        h_eff_guarded = true;
    }

    // --- Front evolution (DESIGN §2, H2/H3) ---
    let chi_l = tt_wf_liquid_availability(args.h_node, sat);
    let j_l = (g * chi_l) / sat.rhof;
    let e_q = tt_wf_front_energy_per_length(&args.wall, tw, t_dnb);
    if !e_q.is_finite() {
        return Err(invalid(
            "wall enthalpy returned a non-finite value".to_string(),
        ));
    }
    let p_w = tt_wf_wetted_perimeter(d);
    let r_energy = (params.front_energy_factor * p_w * js_max(q_wet - q_dry, 0.0)) / e_q;
    let r_liquid = j_l / args.segment_length;

    let latched_next = tt_wf_latch_update(
        tw,
        t_wet,
        chi_l,
        args.state.rewet_latched,
        params.rewet_hysteresis_offset_k,
    );
    let upd = tt_wf_wetted_fraction_update(f, latched_next, r_energy, r_liquid, args.dt);

    let latch_transition = if latched_next == args.state.rewet_latched {
        TtWfLatchTransition::Unchanged
    } else if latched_next {
        TtWfLatchTransition::Set
    } else {
        TtWfLatchTransition::Cleared
    };

    // --- Un-blended regime labels ---
    let dry_regime = if xa >= 0.99 {
        DhRegime::Sp
    } else {
        DhRegime::Fb
    };
    let wet_regime = if tw > t_wet {
        DhRegime::Fb
    } else if tw > t_dnb {
        DhRegime::Tb
    } else if tw > sat.t_sat {
        DhRegime::Nb
    } else {
        DhRegime::Db
    };

    Ok(TtWfResult {
        xe,
        xa,
        tv,
        t_wet,
        t_dnb,
        q_dry,
        q_wet,
        q_bar,
        h_eff,
        h_eff_guarded,
        wet_weight: f,
        dry_weight: 1.0 - f,
        dry_regime,
        wet_regime,
        chi_l,
        j_l,
        front_energy_per_length: e_q,
        r_energy,
        r_liquid,
        r_front: upd.r_front,
        front_speed: upd.r_front * args.segment_length,
        limiter: upd.limiter,
        proposed_state: TtWfState {
            f_wet: upd.f_next,
            rewet_latched: latched_next,
        },
        latch_transition,
        f_wet_clamped: upd.clamped,
        clamps,
        params,
    })
}
