//! Darr–Hartwig 2020 LH2 flow-boiling correlation set — validation tests.
//!
//! Every constant and formula is traceable to the primary source: Darr &
//! Hartwig, NTRS 20190029114 (preprint of Cryogenics 105:102999, 2020) —
//! cited as "P1". The hand-calcs below RE-DERIVE the formulas from P1
//! independently of `dar_hartwig.rs` (algebraic formulas ⇒ exact agreement
//! expected, 1e-10 relative), and physical anchors from the paper are
//! asserted (q″_NB(ΔT=2 K) ∈ [5,10] kW/m² — P1's own sanity check;
//! T_wet ∈ [31,33] K — P1 p. 15).
//!
//! The TypeScript test takes its para-hydrogen properties from `RealFluid`
//! (CoolProp). The pure correlation is tested here against the same numbers,
//! recorded from the TypeScript run into `golden/lh2_properties.json`: the
//! saturation bundles, the temperatures of superheated nodes, and the
//! superheated-vapor lookup tabulated in T and interpolated linearly
//! (`support::lh2`). The hand-calcs call the same lookup as the implementation,
//! so the 1e-10 agreement tests are independent of the interpolation; the
//! physical-anchor bands are wide compared with the table's interpolation
//! error.
//!
//! The conductor-plumbing and latch cases run against the recorded LH2
//! property calls (`support::recorded`); the network cases run the solver
//! and transient integrator on the live real fluid.

use openflume_core::math::DetMath;

mod support;

use openflume_core::dar_hartwig::{
    DH_HYSTERESIS, DH_L_FRONT_MIN, DH_RE_LIN_MIN, DhClampKind, DhEvaluateArgs, DhRegime, DhResult,
    DhSatState, darr_hartwig_actual_quality, darr_hartwig_dnb_temperature, darr_hartwig_k,
    darr_hartwig_vapor_temperature, darr_hartwig_wet_temperature, evaluate_darr_hartwig,
};
use openflume_core::js_compat::{js_max, js_min, js_pow};
use support::lh2::{Lh2Case, lh2};

/* =============================================================================
 * Test fixture state: P = 2 bar LH2, G = 38 kg/m²s, D = 1.02 cm — the middle
 * of the GRC fit envelope (P1: G_avg = 21/38/81 kg/m²s, ID 1.02 cm).
 * ============================================================================= */
const D: f64 = 0.0102;
const G: f64 = 38.0;
const L_FRONT: f64 = 0.5;

fn fx() -> &'static Lh2Case {
    lh2("2bar")
}
fn sat() -> &'static DhSatState {
    &fx().sat
}
fn re_lin() -> f64 {
    (G * D) / sat().muf // local-G estimate = production fallback
}

/* =============================================================================
 * Correlation-layer plumbing helpers (conductor / ctx over the RECORDED LH2
 * fluid — property calls replayed from the TypeScript `RealFluid`, see
 * `support::recorded` / `golden/gen_correlation_cases.ts`).
 * ============================================================================= */
mod plumbing {
    use super::*;
    use openflume_core::correlations::{
        ConvectionCorrelation, CorrelationBranch, CorrelationConductor, CorrelationCtx,
        CorrelationNodeKind, CorrelationState, DarrHartwigSharedState,
    };
    use openflume_core::fluids::FluidModel;
    use openflume_core::schema::CorrelationModel;
    use support::corr::{flow_area, nodes, state, with_solid};
    use support::recorded::Golden;

    pub const P: f64 = 2e5;

    pub fn fluid() -> support::recorded::RecordedFluid {
        Golden::fluid("paraH2")
    }

    pub fn mdot() -> f64 {
        G * flow_area(D)
    }

    pub fn ctx(shared: DarrHartwigSharedState) -> CorrelationCtx {
        use CorrelationNodeKind::{Boundary, Internal};
        let mut ctx = CorrelationCtx::new(
            support::corr::recorded("paraH2"),
            true,
            vec![
                CorrelationBranch::new("b0", "in", "f1"),
                CorrelationBranch::new("b1", "f1", "out"),
            ],
            nodes(&[("in", Boundary), ("f1", Internal), ("out", Boundary)]),
        );
        ctx.dar_hartwig = Some(shared);
        ctx
    }

    pub fn shared() -> DarrHartwigSharedState {
        DarrHartwigSharedState {
            latch: Default::default(),
            axial_position: [("c1".to_string(), 0.5)].into(),
        }
    }

    pub fn cond() -> CorrelationConductor {
        CorrelationConductor::new("c1", "f1", "w1", std::f64::consts::PI * D * 0.5)
            .with_correlation(ConvectionCorrelation {
                flow_area: Some(flow_area(D)),
                axial_position: Some(0.5),
                ..ConvectionCorrelation::named(CorrelationModel::DarrHartwig, D)
            })
    }

    pub fn make_state(tw: f64, xe: f64) -> CorrelationState {
        let f = fluid();
        let sat = f.saturation(P).unwrap();
        with_solid(
            state(
                "f1",
                P,
                sat.tsat,
                Some(sat.hf + xe * (sat.hg - sat.hf)),
                &[mdot(), mdot()],
            ),
            "w1",
            tw,
        )
    }

    pub fn h_node(xe: f64) -> f64 {
        let sat = fluid().saturation(P).unwrap();
        sat.hf + xe * (sat.hg - sat.hf)
    }

    pub fn t_sat() -> f64 {
        fluid().saturation(P).unwrap().tsat
    }
}

#[derive(Default, Clone, Copy)]
struct Over {
    t_node: Option<f64>,
    g: Option<f64>,
    re_lin: Option<f64>,
    l: Option<f64>,
    latched: Option<bool>,
}

fn eval_dh(tw: f64, xe: f64) -> DhResult {
    eval_dh_with(tw, xe, Over::default())
}

fn eval_dh_with(tw: f64, xe: f64, over: Over) -> DhResult {
    let case = fx();
    let vap = |t: f64| case.vap(t);
    evaluate_darr_hartwig(&DhEvaluateArgs {
        sat: &case.sat,
        vapor_props: &vap,
        tw,
        t_node: over.t_node.unwrap_or(case.sat.t_sat), // two-phase node
        g: over.g.unwrap_or(G),
        xe,
        d: D,
        l: over.l.unwrap_or(L_FRONT),
        re_lin: over.re_lin.unwrap_or_else(re_lin),
        latched: over.latched.unwrap_or(false),
    })
}

/* =============================================================================
 * Independent in-test re-implementations (spec formulas re-typed; do NOT
 * import the implementation's algebra).
 * ============================================================================= */
const GRAV: f64 = 9.80665;
fn smoothstep(t: f64) -> f64 {
    let s = js_min(1.0, js_max(0.0, t));
    s * s * (3.0 - 2.0 * s)
}

/// P1 Eq. 7, Table 1 — naive (textbook) evaluation.
fn hand_xa(xe: f64, k: f64) -> f64 {
    if xe <= 0.0 {
        return 0.0;
    }
    js_pow(js_pow(xe, -k) + 1.0, -1.0 / k)
}

/// P1 Eq. 9.
fn hand_tv(xe: f64, xa: f64, s: &DhSatState) -> f64 {
    ((xe - xa) / xa) * (s.hfg / s.cpg) + s.t_sat
}

/// P1 Eq. 18.
fn hand_twet(gg: f64, dd: f64, s: &DhSatState) -> f64 {
    let we_d = (gg * gg * dd) / (s.rhof * s.sigma);
    0.844 * s.t_cr * (1.0 + 0.06 * js_pow(we_d, 0.208))
}

/// P1 Table 1 + text Eq. (6) prefactor, with the implementation's IAF ramp
/// and p-norm epsilon.
#[allow(clippy::too_many_arguments)]
fn hand_fb(
    case: &Lh2Case,
    tw: f64,
    gg: f64,
    dd: f64,
    l: f64,
    xe: f64,
    xa: f64,
    tv: f64,
    s: &DhSatState,
) -> f64 {
    let tf = 0.5 * (tw + tv); // film temperature (Rohsenow/Groeneveld usage)
    let vf = case.vap(tf);
    let pr_vf = (vf.cp * vf.mu) / vf.k;
    let mut nu_df = 0.0;
    if xe > 0.0 && xa > 0.0 {
        let rho_v = case.vap(tv).rho; // ρ_v at (T_v, P) [P1 Eq. 5]
        let alpha = 1.0 / (1.0 + (rho_v / s.rhof) * ((1.0 - xa) / xa));
        let re_tp = (gg * xa * dd) / (vf.mu * alpha);
        nu_df = 0.015 * js_pow(re_tp, 0.8774) * js_pow(pr_vf, 0.6112);
    }
    let sramp = if xe <= 0.9 {
        1.0
    } else if xe >= 1.0 {
        0.0
    } else {
        1.0 - smoothstep((xe - 0.9) / 0.1)
    };
    let mut nu_iaf = 0.0;
    if sramp > 0.0 {
        let d_tsat = js_max(tw - s.t_sat, 0.1);
        let bracket =
            (s.rhog * (s.rhof - s.rhog) * GRAV * s.hfg * js_pow(s.kg, 3.0)) / (l * s.mug * d_tsat);
        let h_buoy = 0.06 * js_pow(js_max(bracket, 0.0), 0.25);
        let nu_buoy = (h_buoy * dd) / s.kg; // (D/k_v) prefactor — P1 text Eq. (6)
        let re_v = (gg * dd) / s.mug;
        let pr_v_sat = (s.cpg * s.mug) / s.kg;
        let nu_slug = 0.015 * js_pow(1.0 - xa, 4.0) * js_pow(re_v, 0.8) * js_pow(pr_v_sat, 0.8);
        nu_iaf = sramp * (nu_buoy + nu_slug);
    }
    let nu_fb = js_pow(
        js_pow(nu_iaf + 1e-30, 0.75) + js_pow(nu_df + 1e-30, 0.75),
        4.0 / 3.0,
    );
    (nu_fb * s.kg * (tw - tv)) / dd
}

/// P1 Eqs. 13–16 — h-form with Ja (textbook); the implementation uses the
/// algebraically identical q-form.
fn hand_nb(d_t: f64, gg: f64, dd: f64, s: &DhSatState) -> f64 {
    let re_l = (gg * dd) / s.muf;
    let pr_l = (s.cpf * s.muf) / s.kf;
    let h_db = (0.023 * js_pow(re_l, 0.8) * js_pow(pr_l, 0.4) * s.kf) / dd;
    let ja = (s.cpf * d_t) / s.hfg;
    let h_nb = 61.6 * js_pow(re_l, -0.332) * js_pow(ja, -0.254) * h_db;
    h_nb * d_t
}

/// P1 Eq. 17 — linear bridge between hand anchors.
fn hand_tb(tw: f64, twet: f64, t_dnb: f64, q_nb_at_dnb: f64, q_fb_at_wet: f64) -> f64 {
    ((q_nb_at_dnb - q_fb_at_wet) * (tw - twet)) / (t_dnb - twet) + q_fb_at_wet
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / js_max(b.abs(), 1e-30)
}

/// vitest `toBeCloseTo(expected, digits)`.
fn assert_close_to(actual: f64, expected: f64, digits: i32) {
    let tol = 10f64.dpowi(-digits) / 2.0;
    assert!(
        (actual - expected).abs() < tol,
        "{actual} not close to {expected} (digits {digits})"
    );
}

/* =============================================================================
 * 1. Non-equilibrium closure: K, x_a, T_v (P1 Eqs. 7, 9)
 * ============================================================================= */
mod x_a_closure_and_bulk_vapor_temperature_hand_calc {
    use super::*;

    #[test]
    fn k_is_5_26e_5_re_l_in_plus_0_11_per_p1_table_1() {
        assert_eq!(darr_hartwig_k(0.0), 0.11);
        assert_close_to(darr_hartwig_k(1e5), 5.26 + 0.11, 12);
        assert_close_to(darr_hartwig_k(247000.0), 5.26e-5 * 247000.0 + 0.11, 12);
    }

    #[test]
    fn x_a_matches_the_naive_formula_and_stays_below_x_e() {
        let cases: [(f64, f64); 6] = [
            (0.05, 1.956),
            (0.5, 2.5),
            (1.0, 5.37),
            (2.0, 5.37),
            (1e-3, 5.0),
            (50.0, 13.1),
        ];
        for (xe, k) in cases {
            let xa = darr_hartwig_actual_quality(xe, k);
            assert!(rel(xa, hand_xa(xe, k)) < 1e-12, "xe={xe} K={k}");
            assert!(xa < xe, "xe={xe} K={k}");
            assert!(xa > 0.0, "xe={xe} K={k}");
        }
        // Limits: x_a → 0 as x_e → 0⁺; x_a → 1 as x_e → ∞
        assert!(darr_hartwig_actual_quality(1e-12, 5.0) < 1e-9);
        assert!(darr_hartwig_actual_quality(1e6, 5.0) > 0.999);
        // Subcooled: exactly 0 (DF term off, P1 p. 13)
        assert_eq!(darr_hartwig_actual_quality(0.0, 5.0), 0.0);
        assert_eq!(darr_hartwig_actual_quality(-0.3, 5.0), 0.0);
    }

    #[test]
    fn t_v_matches_eq_9_hand_calc_at_3_states() {
        let sat = sat();
        for xe in [0.3, 0.8, 3.0] {
            let k = darr_hartwig_k(re_lin());
            let xa = hand_xa(xe, k);
            let tv_expected = hand_tv(xe, xa, sat);
            let tv_actual = darr_hartwig_vapor_temperature(xe, xa, sat.hfg, sat.cpg, sat.t_sat);
            assert!(rel(tv_actual, tv_expected) < 1e-12);
            assert!(tv_actual >= sat.t_sat); // T_v ≥ T_sat always
        }
        // xa = 0 (subcooled): T_v = T_sat
        assert_eq!(
            darr_hartwig_vapor_temperature(-0.1, 0.0, sat.hfg, sat.cpg, sat.t_sat),
            sat.t_sat
        );
    }
}

/* =============================================================================
 * 2. Rewet / DNB temperatures (P1 Eqs. 18–19)
 * ============================================================================= */
mod t_wet_and_t_dnb {
    use super::*;

    #[test]
    fn t_wet_matches_eq_18_hand_calc_and_lands_in_the_spec_range_31_33_k() {
        // G = 21/38 kg/m²s (the low/mid fit-envelope mass fluxes per P1):
        // raw Eq. 18 lands in P1's 31–33 K band with no clamp. Hand values at
        // the test conditions (P = 2 bar, D = 1.02 cm, parahydrogen):
        //   G = 21 → We_D = 43.6  → T_wet = 31.457 K
        //   G = 38 → We_D = 142.8 → T_wet = 32.481 K
        let sat = sat();
        for gg in [21.0, 38.0] {
            let w = darr_hartwig_wet_temperature(gg, D, sat.rhof, sat.sigma, sat.t_cr);
            assert!(!w.clamped);
            assert!(rel(w.t_wet, hand_twet(gg, D, sat)) < 1e-12);
            assert!(w.t_wet > 31.0);
            assert!(w.t_wet < 33.0);
        }
    }

    #[test]
    fn t_wet_at_g_81_raw_eq_18_overshoots_t_cr_so_the_twet_crit_cap_binds_in_envelope_edge() {
        // Hand-calc at the test conditions: We_D = 648.8 → raw T_wet = 34.213 K
        // > T_cr = 32.938 K. Raw Eq. 18 crosses T_cr at We_D ≈ 223 ⟺
        // G* ≈ 47.5 kg/m²s at 2 bar — INSIDE the fit envelope (G ≤ 81), and the
        // overshoot persists at every P1 test pressure (raw T_wet(81) =
        // 33.80–34.61 K over 0.9–3.2 bar): P1's "gives reasonable values of 31 K
        // to 33 K for hydrogen depending on the mass flux and the local pressure"
        // (p. 15) does not hold at the high-G end with real LH2 properties.
        // A rewet temperature above T_cr is physically meaningless for a boiling
        // regime map, so the documented T_cr cap (twetCrit) is the intended
        // behavior here — not a clamp malfunction.
        let sat = sat();
        let raw = hand_twet(81.0, D, sat);
        assert!(raw > sat.t_cr);
        let w = darr_hartwig_wet_temperature(81.0, D, sat.rhof, sat.sigma, sat.t_cr);
        assert!(w.clamped);
        assert_eq!(w.t_wet, sat.t_cr);
        // …and the capped value still lands in P1's stated band.
        assert!(w.t_wet > 31.0);
        assert!(w.t_wet < 33.0);
    }

    #[test]
    fn t_dnb_is_t_sat_plus_2_k_lh2_specific() {
        let sat = sat();
        assert_eq!(darr_hartwig_dnb_temperature(sat.t_sat), sat.t_sat + 2.0);
        let r = eval_dh(100.0, 0.3);
        assert_eq!(r.t_dnb, sat.t_sat + 2.0);
    }
}

/* =============================================================================
 * 3. Per-regime hand-calc validation (task test 1) — 1e-10 relative
 * ============================================================================= */
mod film_boiling_hand_calc_p1_eqs_10_11 {
    use super::*;
    const TW_FB: f64 = 100.0; // deep FB (T_wet ≈ 32.5 K)

    #[test]
    fn xe_0_05_iaf_dominant_low_quality() {
        fb_case(0.05);
    }
    #[test]
    fn xe_0_3_mixed() {
        fb_case(0.3);
    }
    #[test]
    fn xe_0_8_df_dominant_medium_high_quality() {
        fb_case(0.8);
    }

    fn fb_case(xe: f64) {
        let sat = sat();
        let r = eval_dh(TW_FB, xe);
        assert_eq!(r.regime, DhRegime::Fb);
        let k = 5.26e-5 * re_lin() + 0.11;
        let xa = hand_xa(xe, k);
        let tv = hand_tv(xe, xa, sat);
        let q_expected = hand_fb(fx(), TW_FB, G, D, L_FRONT, xe, xa, tv, sat);
        assert!(rel(r.q_flux, q_expected) < 1e-10);
        assert_close_to(r.xa, xa, 12);
        // h_eff is the exact secant through the node temperature (T_node = T_sat)
        assert!(rel(r.h_eff, q_expected / (TW_FB - sat.t_sat)) < 1e-10);
    }

    #[test]
    fn subcooled_node_xe_lt_0_nu_df_zero_iaf_only_fb() {
        let sat = sat();
        let r = eval_dh(TW_FB, -0.05);
        let q_expected = hand_fb(fx(), TW_FB, G, D, L_FRONT, -0.05, 0.0, sat.t_sat, sat);
        assert!(rel(r.q_flux, q_expected) < 1e-10);
        assert_eq!(r.xa, 0.0);
        assert_eq!(r.tv, sat.t_sat);
    }

    #[test]
    fn superheated_node_xe_1_5_iaf_ramp_fully_off_p1_hard_cut_state_s_0() {
        let sat = sat();
        let xe = 1.5;
        let t_node = fx().temperature_from_enthalpy(xe);
        let r = eval_dh_with(
            TW_FB,
            xe,
            Over {
                t_node: Some(t_node),
                ..Over::default()
            },
        );
        let k = 5.26e-5 * re_lin() + 0.11;
        let xa = hand_xa(xe, k);
        let tv = hand_tv(xe, xa, sat);
        let q_expected = hand_fb(fx(), TW_FB, G, D, L_FRONT, xe, xa, tv, sat);
        assert!(rel(r.q_flux, q_expected) < 1e-10);
        assert!(rel(r.h_eff, q_expected / (TW_FB - t_node)) < 1e-10);
    }

    #[test]
    fn fb_physical_sanity_q_grows_with_t_w_and_with_quality() {
        let r_low = eval_dh(60.0, 0.3);
        let r_high = eval_dh(295.0, 0.3);
        assert!(r_high.q_flux > r_low.q_flux);
        // DFFB-scale h for H2 at G = 38: hundreds of W/m²K (literature band)
        assert!(r_high.h_eff > 100.0);
        assert!(r_high.h_eff < 2000.0);
    }
}

mod nucleate_boiling_hand_calc_p1_eqs_13_16 {
    use super::*;

    #[test]
    fn d_t_1_k_pure_nb_outside_both_blend_bands() {
        nb_case(1.0);
    }
    #[test]
    fn d_t_1_4_k_pure_nb_outside_both_blend_bands() {
        nb_case(1.4);
    }

    fn nb_case(d_t: f64) {
        let sat = sat();
        let r = eval_dh(sat.t_sat + d_t, 0.3);
        assert_eq!(r.regime, DhRegime::Nb);
        let q_expected = hand_nb(d_t, G, D, sat);
        assert!(rel(r.q_flux, q_expected) < 1e-10);
        // h_eff = q″/ΔT exactly (T_node = T_sat)
        assert!(rel(r.h_eff, q_expected / d_t) < 1e-10);
    }

    #[test]
    fn p1_sanity_anchor_q_nb_d_t_2_k_in_5_10_kw_m2_shirai_et_al_cross_check() {
        let q = hand_nb(2.0, G, D, sat());
        assert!(q > 5e3);
        assert!(q < 10e3);
    }

    #[test]
    fn anchor_exactness_q_t_dnb_equals_q_nb_d_t_2_k_through_the_blend() {
        let sat = sat();
        let r = eval_dh(sat.t_sat + 2.0, 0.3); // blend center: qTB anchor == qNB anchor
        let q_expected = hand_nb(2.0, G, D, sat);
        assert!(rel(r.q_flux, q_expected) < 1e-10);
    }
}

mod transition_bridge_hand_calc_p1_eq_17 {
    use super::*;

    #[test]
    fn mid_bridge_flux_matches_the_linear_interpolation_of_hand_anchors() {
        let sat = sat();
        let r_probe = eval_dh(100.0, 0.3);
        let twet = r_probe.t_wet;
        let t_dnb = r_probe.t_dnb;
        let tw = 0.5 * (t_dnb + twet); // 28.64 K — clear of both blend bands
        let k = 5.26e-5 * re_lin() + 0.11;
        let xa = hand_xa(0.3, k);
        let tv = hand_tv(0.3, xa, sat);
        let q_fb_at_wet = hand_fb(fx(), twet, G, D, L_FRONT, 0.3, xa, tv, sat);
        let q_nb_at_dnb = hand_nb(2.0, G, D, sat);
        let q_expected = hand_tb(tw, twet, t_dnb, q_nb_at_dnb, q_fb_at_wet);

        let r = eval_dh(tw, 0.3);
        assert_eq!(r.regime, DhRegime::Tb);
        assert!(rel(r.q_flux, q_expected) < 1e-10);
    }

    #[test]
    fn anchor_exactness_q_t_wet_equals_the_fb_flux_evaluated_at_t_wet() {
        let sat = sat();
        let r_probe = eval_dh(100.0, 0.3);
        let k = 5.26e-5 * re_lin() + 0.11;
        let xa = hand_xa(0.3, k);
        let tv = hand_tv(0.3, xa, sat);
        let q_fb_at_wet = hand_fb(fx(), r_probe.t_wet, G, D, L_FRONT, 0.3, xa, tv, sat);
        let r = eval_dh(r_probe.t_wet, 0.3); // blend center: qTB(Twet) == qFB(Twet)
        assert!(rel(r.q_flux, q_fb_at_wet) < 1e-10);
    }
}

mod single_phase_vapor_limit_p1_eq_12_continuous_x_a {
    use super::*;

    #[test]
    fn xe_20_regime_sp_xa_ge_0_99_and_q_approaches_the_printed_eq_12() {
        let sat = sat();
        let xe = 20.0;
        let t_node = fx().temperature_from_enthalpy(xe);
        let tw = 700.0; // above T_v ≈ 632 K at this quality
        let r = eval_dh_with(
            tw,
            xe,
            Over {
                t_node: Some(t_node),
                ..Over::default()
            },
        );
        assert_eq!(r.regime, DhRegime::Sp);
        assert!(r.xa >= 0.99);
        assert!(r.q_flux > 0.0);
        // Printed SP limit (α = 1 exactly, no IAF): Nu = 0.015·(G·D/μ_v,f)^0.8774·Pr_v,f^0.6112
        let vf = fx().vap(0.5 * (tw + r.tv));
        let nu_sp =
            0.015 * js_pow((G * D) / vf.mu, 0.8774) * js_pow((vf.cp * vf.mu) / vf.k, 0.6112);
        let q_sp = (nu_sp * sat.kg * (tw - r.tv)) / D;
        // Deviation budget (the 0.99→1 snap of P1 p. 13 is intentionally
        // removed): x_a rides at 0.998545 < 1 here, so Re_tp = G·x_a·D/(μ_v,f·α)
        // < G·D/μ_v,f and q″ sits BELOW the printed Eq. 12 by
        //   ≈ 1 − (x_a/α)^0.8774 ≈ 0.8774·(1 − x_a) = 1.277e-3   (α = 0.9999984;
        // the IAF ramp is irrelevant — S(x_e = 20) = 0 long since). This is the
        // documented continuous-riding deviation, not a ramp mis-implementation:
        // assert it is fully explained by the x_a-riding (50 % margin over the
        // leading-order estimate covers α and higher-order terms)…
        let xa_ride_bound = 1.0 - js_pow(r.xa, 0.8774);
        assert!(rel(r.q_flux, q_sp) < 1.5 * xa_ride_bound);
        // …and pin the implementation EXACTLY against the x_a/α-corrected SP
        // form (hand_fb at x_e = 20 has S = 0, i.e. it IS the corrected form).
        let q_corr = hand_fb(fx(), tw, G, D, L_FRONT, xe, r.xa, r.tv, sat);
        assert!(rel(r.q_flux, q_corr) < 1e-10);
    }
}

/* =============================================================================
 * 3b. SP-branch T_v semantics (P1 p. 13) — regression for the 2026-08-07
 * audit fix. Eq. 9 with frozen sat c_p,v UNDER-reads the bulk vapor
 * temperature by up to ~80 K at NBS pressures (c_p,v,sat 13.4→19.5→29.4
 * kJ/kgK over 2→5.2→11.2 bar); P1's SP branch sets x_a = 1 and drives on the
 * node bulk gas temperature instead. The implementation floors T_v at the
 * node bulk temperature (continuous form of P1's switch). Every test below
 * FAILS on the pre-fix code. Fixture: the NBS LH2 74.97 psia point
 * (P = 5.169 bar, D = 1.5875 cm).
 * ============================================================================= */
mod sp_branch_t_v_floor_at_node_bulk_temperature_p1_p_13 {
    use super::*;
    const D2: f64 = 0.015875;
    const G2: f64 = 75.0; // kg/m²s — the stall-phase mass flux of the recorded run
    const XE_WARM: f64 = 8.0; // deep-SP warm fill gas, the dominant downstream state

    fn eval_dh2(tw: f64, xe: f64, t_node: f64) -> DhResult {
        let case = lh2("5.169bar");
        let vap = |t: f64| case.vap(t);
        evaluate_darr_hartwig(&DhEvaluateArgs {
            sat: &case.sat,
            vapor_props: &vap,
            tw,
            t_node,
            g: G2,
            xe,
            d: D2,
            l: 0.5,
            re_lin: (G2 * D2) / case.sat.muf,
            latched: false,
        })
    }
    fn bulk_at(xe: f64) -> f64 {
        lh2("5.169bar").state_ph_t(xe)
    }

    #[test]
    fn t_v_never_under_reads_the_node_bulk_temperature_the_floor_invariant() {
        for xe in [2.0, 4.0, XE_WARM] {
            let t_bulk = bulk_at(xe);
            let r = eval_dh2(300.0, xe, t_bulk);
            // pre-fix: Eq. 9 gave 46.1 / 83.6 / 158.6 K against bulk 56.9 / 115.0 /
            // 206.2 K — under-reading by up to 47.6 K at this pressure.
            assert!(r.tv >= t_bulk - 1e-9);
        }
    }

    #[test]
    fn heat_flow_direction_is_physical_for_gas_warmer_cooler_than_the_wall() {
        let t_bulk = bulk_at(XE_WARM); // ≈ 206 K; pre-fix T_v(Eq. 9) ≈ 158.6 K
        let tw = 180.0; // between the two: pre-fix sign is wrong here
        let r = eval_dh2(tw, XE_WARM, t_bulk);
        // Gas at 206 K over a 180 K wall must HEAT the wall: q″(wall→fluid) < 0.
        assert!(r.q_flux < 0.0);
        // …and the secant seen by the conductor must stay POSITIVE
        // (Q = h_eff·A·(T_w − T_node), both factors negative ⇒ heat into wall).
        assert!(r.h_eff > 0.0);
    }

    #[test]
    fn wall_and_gas_at_the_same_temperature_exchange_zero_heat_with_a_physical_h() {
        // (Tnode = 300 K = wall: the warm-stagnant-fill state of the recorded run)
        let r = eval_dh2(300.0, XE_WARM, 300.0);
        assert!(r.q_flux.abs() < 1000.0); // pre-fix: ~108 kW/m²
        // secant must be the plain vapor h = Nu·k/D, not the 1e5–1e6 guard blow-up
        assert!(r.h_eff > 0.0);
        assert!(r.h_eff < 20000.0); // pre-fix: ~1.2e6 W/m²K via the 0.1 K guard
    }

    #[test]
    fn warm_300_k_wall_over_two_phase_lh2_at_74_97_psia_selects_film_boiling() {
        let r = eval_dh2(300.0, 0.3, lh2("5.169bar").sat.t_sat);
        assert_eq!(r.regime, DhRegime::Fb);
        assert!(r.q_flux > 0.0);
    }

    #[test]
    fn t_v_floor_is_inactive_inside_the_fitted_fb_region_2_bar_low_x_e() {
        // At the P1 fit conditions Eq. 9 exceeds the (two-phase) bulk temperature
        // and must remain authoritative — the floor must not flatten physical
        // non-equilibrium there. With Tnode = T_sat the floor can never bind
        // (T_v ≥ T_sat always), so T_v must equal the hand-computed Eq. 9 exactly.
        let sat = sat();
        let r = eval_dh(250.0, 0.5); // module fixture: 2 bar, Tnode = T_sat
        assert_eq!(r.tv, hand_tv(0.5, r.xa, sat));
        assert!(r.tv > sat.t_sat + 3.0); // real non-equilibrium, unfloored
    }
}

/* =============================================================================
 * 3c. P1 Figure-5 canonical anchor (primary-source sample curve).
 * Figure 5 (p. 12, page image read 2026-08-07): q-DF / q-IAF / q-combined vs
 * equilibrium quality at G = 20 kg/m²s, P = 200 kPa, T_w = 250 K (D = 1.02 cm
 * test section). Chart-read anchors with generous bands (chart tolerance),
 * tight enough to catch sign errors or order-of-magnitude drift:
 *   q-IAF > 100 kW/m² as x_e → 0, ≈ 33 at x_e ≈ 0.5, → 0 by x_e ≈ 1;
 *   q-DF peaks ≈ 33 kW/m² near x_e ≈ 1.5–2 and decays to ≈ 11 at x_e = 6,
 *   positive throughout (this is the published evidence that the film-boiling
 *   driving force (T_w − T_v) stays positive across the figure's x_e range).
 * ============================================================================= */
mod p1_figure_5_canonical_curve_g_20_p_200_kpa_t_w_250_k {
    use super::*;
    const G5: f64 = 20.0;

    fn eval_fig5(xe: f64) -> DhResult {
        let case = fx();
        let vap = |t: f64| case.vap(t);
        evaluate_darr_hartwig(&DhEvaluateArgs {
            sat: &case.sat, // module fixture is exactly P = 200 kPa para-H2
            vapor_props: &vap,
            tw: 250.0,
            t_node: case.sat.t_sat, // figure is a correlation breakdown, not a node state
            g: G5,
            xe,
            d: D,
            l: 0.5,
            re_lin: (G5 * D) / case.sat.muf,
            latched: false,
        })
    }

    #[test]
    fn low_quality_iaf_dominated_magnitude_and_decay() {
        let k = |xe: f64| eval_fig5(xe).q_flux / 1000.0;
        assert!(k(0.02) > 50.0); // figure: > 100 near 0
        assert!(k(0.02) < 160.0);
        assert!(k(0.1) > 45.0);
        assert!(k(0.1) < 120.0);
        assert!(k(0.5) > 25.0);
        assert!(k(0.5) < 70.0);
    }

    #[test]
    fn dispersed_flow_peak_and_positive_tail_the_t_v_driving_force_check() {
        let q2 = eval_fig5(2.0).q_flux / 1000.0; // peak region ≈ 33
        assert!(q2 > 20.0);
        assert!(q2 < 40.0);
        let q6 = eval_fig5(6.0).q_flux / 1000.0; // ≈ 11, positive
        assert!(q6 > 4.0);
        assert!(q6 < 20.0);
        // positivity of q″ out to x_e = 6 ⟺ T_v < T_w across the figure's range
        for xe in [0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0] {
            assert!(eval_fig5(xe).q_flux > 0.0, "xe={xe}");
        }
    }
}

/* =============================================================================
 * 4. Regime logic + rewet hysteresis latch (task test 2)
 * ============================================================================= */
mod regime_selection_across_a_t_w_sweep_p1_p_16_logic {
    use super::*;

    #[test]
    fn db_nb_tb_fb_as_t_w_rises_at_fixed_state() {
        let sat = sat();
        let r_probe = eval_dh(100.0, 0.3);
        assert_eq!(eval_dh(sat.t_sat - 1.0, 0.3).regime, DhRegime::Db);
        assert_eq!(eval_dh(sat.t_sat + 1.0, 0.3).regime, DhRegime::Nb);
        assert_eq!(eval_dh(sat.t_sat + 2.5, 0.3).regime, DhRegime::Tb); // above TDnb
        assert_eq!(
            eval_dh(0.5 * (r_probe.t_dnb + r_probe.t_wet), 0.3).regime,
            DhRegime::Tb
        );
        assert_eq!(eval_dh(r_probe.t_wet + 1.0, 0.3).regime, DhRegime::Fb);
        assert_eq!(eval_dh(295.0, 0.3).regime, DhRegime::Fb);
    }

    #[test]
    fn latched_the_fb_boundary_shifts_by_exactly_dh_hysteresis_2_k() {
        let r_probe = eval_dh(100.0, 0.3);
        let twet = r_probe.t_wet;
        let latched = |l: bool| Over {
            latched: Some(l),
            ..Over::default()
        };
        // Just above T_wet: unlatched → FB; latched → still TB (anti-flap)
        assert_eq!(
            eval_dh_with(twet + 1.0, 0.3, latched(false)).regime,
            DhRegime::Fb
        );
        let r_latched = eval_dh_with(twet + 1.0, 0.3, latched(true));
        assert_eq!(r_latched.regime, DhRegime::Tb);
        assert_eq!(r_latched.t_wet_eff, twet + DH_HYSTERESIS);
        // Above T_wet + 2 K: FB again
        assert_eq!(
            eval_dh_with(twet + DH_HYSTERESIS + 1.0, 0.3, latched(true)).regime,
            DhRegime::Fb
        );
    }

    #[test]
    fn latch_state_machine_via_update_darr_hartwig_latches_step_level() {
        use openflume_core::correlations::{
            DarrHartwigHeatFluxArgs, darr_hartwig_heat_flux, evaluate_convection_h,
            update_darr_hartwig_latches,
        };
        use openflume_core::dar_hartwig::DH_L_FRONT_MIN;
        use openflume_core::fluids::{FluidModel, FluidModelExt};
        use plumbing::*;

        let f = fluid();
        let mut cx = ctx(shared());
        let c = cond();
        let sat = f.saturation(P).unwrap();
        let twet = darr_hartwig_wet_temperature(
            G,
            D,
            sat.rhof,
            f.surface_tension(P).unwrap(),
            f.critical_temperature(),
        )
        .t_wet;
        let latched = |cx: &openflume_core::correlations::CorrelationCtx| {
            cx.dar_hartwig.as_ref().unwrap().latch["c1"].rewet_latched
        };

        // Hot wall: not latched (memoryless init)
        update_darr_hartwig_latches(&mut cx, std::slice::from_ref(&c), &make_state(100.0, 0.3));
        assert!(!latched(&cx));
        // Cooling path crosses T_wet: latched (rewet)
        update_darr_hartwig_latches(
            &mut cx,
            std::slice::from_ref(&c),
            &make_state(twet - 0.5, 0.3),
        );
        assert!(latched(&cx));
        // Small rebound within the 2 K band: STAYS latched (no FB re-entry)
        update_darr_hartwig_latches(
            &mut cx,
            std::slice::from_ref(&c),
            &make_state(twet + 1.5, 0.3),
        );
        assert!(latched(&cx));
        // Reheat beyond T_wet + 2 K: unlatches
        update_darr_hartwig_latches(
            &mut cx,
            std::slice::from_ref(&c),
            &make_state(twet + DH_HYSTERESIS + 0.5, 0.3),
        );
        assert!(!latched(&cx));
        // …and the evaluation honors the frozen latch: at Twet + 1.5 the unlatched
        // map would be FB; the latched map stays TB.
        update_darr_hartwig_latches(
            &mut cx,
            std::slice::from_ref(&c),
            &make_state(twet - 0.5, 0.3),
        );
        assert!(latched(&cx));
        let h_latched =
            evaluate_convection_h(&c, &cx, &make_state(twet + 1.5, 0.3), None, None).unwrap();
        // Quench-front L semantics: z_qf is the most-downstream LATCHED
        // position — here c1 itself (z = 0.5), so the plumbing computes
        // L = z − z_qf = 0 at the front node, floored to DH_L_FRONT_MIN
        // (counted as frontDistance).  The direct call must pass that same
        // effective L for an exact comparison; with L = 0.5 the two paths
        // differ by 1.35 % via the IAF buoyancy term (∝ L^(−1/4)).
        let direct = darr_hartwig_heat_flux(
            &f,
            &DarrHartwigHeatFluxArgs {
                p: P,
                h_node: h_node(0.3),
                t_node: t_sat(),
                tw: twet + 1.5,
                g: G,
                d: D,
                l: DH_L_FRONT_MIN,
                inlet_liquid_reynolds: None,
                latched: true,
            },
        )
        .unwrap();
        assert!((h_latched - direct.h_eff).abs() / direct.h_eff.abs() < 1e-12);
    }
}

/* =============================================================================
 * 5. Continuity sweeps (task test 3 — the anti-limit-cycle guarantee)
 * ============================================================================= */
mod c0_c1_continuity_of_q_t_w_and_boundedness_of_h_eff {
    use super::*;

    struct Pt {
        q: f64,
        h: f64,
    }

    fn sweep(t_lo: f64, t_hi: f64, step: f64, xe: f64, latched: bool) -> Vec<Pt> {
        let mut out = Vec::new();
        let mut tw = t_lo;
        while tw <= t_hi + 1e-12 {
            let r = eval_dh_with(
                tw,
                xe,
                Over {
                    latched: Some(latched),
                    ..Over::default()
                },
            );
            out.push(Pt {
                q: r.q_flux,
                h: r.h_eff,
            });
            tw += step;
        }
        out
    }

    #[test]
    fn through_t_dnb_no_jumps_bounded_numerical_derivative() {
        let t_dnb = sat().t_sat + 2.0;
        let step = 5e-3;
        let pts = sweep(t_dnb - 1.5, t_dnb + 1.5, step, 0.3, false);
        let mut max_slope: f64 = 0.0;
        for i in 1..pts.len() {
            let dq = (pts[i].q - pts[i - 1].q).abs();
            max_slope = js_max(max_slope, dq / step);
            // A hard switch would jump O(1e3) W/m² in one step; the physical slope
            // here is ≲ 4·10³ W/m²K (NB branch at ΔT ≥ 0.5 K).
            assert!(dq < 3e4 * step);
        }
        assert!(max_slope < 3e4);
        assert!(max_slope > 100.0); // non-vacuous (real signal present)
    }

    #[test]
    fn through_t_wet_no_jumps_bounded_numerical_derivative_also_latched() {
        let twet = eval_dh(100.0, 0.3).t_wet;
        for latched in [false, true] {
            let tb = twet + if latched { DH_HYSTERESIS } else { 0.0 };
            let step = 5e-3;
            let pts = sweep(tb - 1.5, tb + 1.5, step, 0.3, latched);
            let mut max_slope: f64 = 0.0;
            for i in 1..pts.len() {
                let dq = (pts[i].q - pts[i - 1].q).abs();
                max_slope = js_max(max_slope, dq / step);
                assert!(dq < 3e4 * step);
            }
            assert!(max_slope < 3e4);
            assert!(max_slope > 10.0);
        }
    }

    #[test]
    fn through_t_sat_db_nb_implementer_extension_c0_with_the_physical_nb_cusp() {
        let sat = sat();
        let step = 2e-3;
        let pts = sweep(sat.t_sat - 0.5, sat.t_sat + 0.5, step, 0.3, false);
        for i in 1..pts.len() {
            // q″ ∝ ΔT^0.746 cusp at ΔT→0 is the PUBLISHED NB behavior —
            // assert Hölder-scale smallness (no value jump), not Lipschitz.
            assert!((pts[i].q - pts[i - 1].q).abs() < 4e4 * step);
        }
        // C0 at the seam itself: values approach q = 0 from both sides
        let below = eval_dh(sat.t_sat - 1e-3, 0.3).q_flux;
        let above = eval_dh(sat.t_sat + 1e-3, 0.3).q_flux;
        assert!(below.abs() < 50.0);
        assert!(above.abs() < 50.0);
    }

    #[test]
    fn h_eff_stays_finite_and_bounded_as_t_w_to_t_node_the_secant_guard() {
        let sat = sat();
        let step = 1e-3;
        let pts = sweep(sat.t_sat - 0.5, sat.t_sat + 0.5, step, 0.3, false);
        let mut max_h: f64 = 0.0;
        for p in &pts {
            assert!(p.h.is_finite());
            assert!(p.h > 0.0); // q″ and (T_w − T_node) share sign here
            max_h = js_max(max_h, p.h);
        }
        // Bound: the guard caps the denominator at 0.1 K (the h-cap guard);
        // max|q″| in this band is ~2000 W/m² ⇒ h_eff ≲ 2e4 W/m²K.
        assert!(max_h < 2e4);
        assert!(max_h > 1000.0); // non-vacuous (DB branch h ≈ 1079)
    }

    #[test]
    fn h_eff_finite_over_the_full_chilldown_range_t_w_in_t_node_300() {
        let sat = sat();
        for xe in [-0.05, 0.05, 0.3, 0.8, 1.5] {
            let t_node = if xe <= 1.0 {
                sat.t_sat
            } else {
                fx().temperature_from_enthalpy(xe)
            };
            let mut tw = t_node;
            while tw <= 300.0 {
                let r = eval_dh_with(
                    tw,
                    xe,
                    Over {
                        t_node: Some(t_node),
                        ..Over::default()
                    },
                );
                assert!(r.q_flux.is_finite(), "xe={xe} Tw={tw}");
                assert!(r.h_eff.is_finite(), "xe={xe} Tw={tw}");
                tw += 0.37;
            }
        }
    }
}

/* =============================================================================
 * 6. Validity-envelope guards (P1 fit envelope)
 * ============================================================================= */
mod validity_clamps_counted_never_silently_extrapolated {
    use super::*;

    #[test]
    fn re_l_in_outside_1e4_1e6_clamps_and_is_equivalent_to_the_boundary_value() {
        let with_re = |re: f64| Over {
            re_lin: Some(re),
            ..Over::default()
        };
        let r = eval_dh_with(100.0, 0.3, with_re(500.0));
        assert!(r.clamps.contains(&DhClampKind::Relin));
        let r_boundary = eval_dh_with(100.0, 0.3, with_re(DH_RE_LIN_MIN));
        assert_eq!(r.q_flux, r_boundary.q_flux);
        let r_hi = eval_dh_with(100.0, 0.3, with_re(1e9));
        assert!(r_hi.clamps.contains(&DhClampKind::Relin));
    }

    #[test]
    fn l_below_the_0_05_m_front_floor_clamps_quench_front_singularity_guard() {
        let with_l = |l: f64| Over {
            l: Some(l),
            ..Over::default()
        };
        let r = eval_dh_with(100.0, 0.3, with_l(0.005));
        assert!(r.clamps.contains(&DhClampKind::FrontDistance));
        let r_floor = eval_dh_with(100.0, 0.3, with_l(DH_L_FRONT_MIN));
        assert_eq!(r.q_flux, r_floor.q_flux);
    }

    #[test]
    fn t_wet_weber_blow_up_clamps_at_t_cr() {
        let g_blow = 500.0; // We_D ≈ 2.5e4 — far outside the fit (G ≤ 81)
        let r = eval_dh_with(
            100.0,
            0.3,
            Over {
                g: Some(g_blow),
                ..Over::default()
            },
        );
        assert!(r.clamps.contains(&DhClampKind::TwetCrit));
        assert_eq!(r.t_wet, sat().t_cr);
    }

    #[test]
    fn t_v_beyond_the_property_ceiling_clamps_xe_huge() {
        let r = eval_dh_with(
            300.0,
            1e6,
            Over {
                t_node: Some(900.0),
                ..Over::default()
            },
        );
        assert!(r.clamps.contains(&DhClampKind::TvapLimit));
        assert_eq!(r.tv, sat().t_vap_max);
        assert!(r.q_flux.is_finite());
    }

    #[test]
    fn near_critical_pressure_collapses_the_regime_map_with_a_counted_guard() {
        // 1.2 MPa = 0.93·Pc — far above the fit range (≤ ~3.2 bar)
        let case = lh2("12bar");
        let vap = |t: f64| case.vap(t);
        let r = evaluate_darr_hartwig(&DhEvaluateArgs {
            sat: &case.sat,
            vapor_props: &vap,
            tw: 100.0,
            t_node: case.sat.t_sat,
            g: G,
            xe: 0.3,
            d: D,
            l: L_FRONT,
            re_lin: re_lin(),
            latched: false,
        });
        assert!(r.clamps.contains(&DhClampKind::RegimeCollapse));
        assert!(r.q_flux.is_finite());
        assert!(r.t_dnb < case.sat.t_sat + 2.0);
    }
}

/* =============================================================================
 * 7. Plumbing through evaluateConvectionH (task reqs 2–4)
 * ============================================================================= */
mod conductor_plumbing {
    use super::plumbing::*;
    use super::*;
    use openflume_core::correlations::{
        DarrHartwigHeatFluxArgs, FALLBACK_H_FLOOR, darr_hartwig_heat_flux, evaluate_convection_h,
    };
    use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};

    fn direct(inlet_liquid_reynolds: Option<f64>) -> f64 {
        darr_hartwig_heat_flux(
            &fluid(),
            &DarrHartwigHeatFluxArgs {
                p: P,
                h_node: h_node(0.3),
                t_node: t_sat(),
                tw: 100.0,
                g: G,
                d: D,
                l: 0.5,
                inlet_liquid_reynolds,
                latched: false,
            },
        )
        .unwrap()
        .h_eff
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs()
    }

    #[test]
    fn evaluate_convection_h_returns_the_guarded_secant_h_eff_matches_direct_evaluation() {
        reset_solver_diagnostics();
        let h = evaluate_convection_h(&cond(), &ctx(shared()), &make_state(100.0, 0.3), None, None)
            .unwrap();
        assert!(rel(h, direct(None)) < 1e-12);
        let diag = get_solver_diagnostics();
        assert_eq!(diag.darr_hartwig.property_failure_count, 0);
        assert_eq!(diag.darr_hartwig.missing_wall_temp_count, 0);
    }

    #[test]
    fn missing_wall_temperature_fallback_floor_counted_documented() {
        reset_solver_diagnostics();
        let mut st = make_state(100.0, 0.3);
        st.solid_t = Some(Default::default()); // no w1 entry
        let h = evaluate_convection_h(&cond(), &ctx(shared()), &st, None, None).unwrap();
        assert_eq!(h, FALLBACK_H_FLOOR);
        assert_eq!(
            get_solver_diagnostics()
                .darr_hartwig
                .missing_wall_temp_count,
            1
        );
        reset_solver_diagnostics();
    }

    #[test]
    fn inlet_liquid_reynolds_override_is_honored_per_pipe_global_value() {
        reset_solver_diagnostics();
        let mut c = cond();
        c.correlation.as_mut().unwrap().inlet_liquid_reynolds = Some(1e5);
        let h =
            evaluate_convection_h(&c, &ctx(shared()), &make_state(100.0, 0.3), None, None).unwrap();
        assert!(rel(h, direct(Some(1e5))) < 1e-12);
        // and it differs from the local-G estimate (the override reaches the physics)
        assert!(rel(h, direct(None)) > 1e-4);
    }
}

/* =============================================================================
 * 8. Bit-identity: pre-change goldens (task test 5)
 * Captured on main @ 6ed2d6c BEFORE the darrHartwig plumbing existed.
 * ============================================================================= */
mod bit_identity_of_existing_models {
    use super::support::solve::{cfg, steady, transient};
    use serde_json::json;

    /// `expectGoldenTrace` of `src/testUtils/golden.ts`: 16 ulp relative.
    fn expect_golden_trace(actual: &[f64], golden: &[f64], rel: f64) {
        assert_eq!(actual.len(), golden.len());
        for (a, g) in actual.iter().zip(golden) {
            let tol = g.abs().max(f64::MIN_POSITIVE) * rel;
            assert!((a - g).abs() <= tol, "{actual:?} vs {golden:?}");
        }
    }

    /// Relative bar of the Miropolskii transient against its pre-change
    /// digits after the fluid–solid tie fix (#89); evidence at the case.
    const TIE_FIX_MOVE_REL: f64 = 1e-5;

    #[test]
    fn constant_h_steady_regression_reproduces_exact_pre_change_digits() {
        let res = steady(&cfg(json!({
            "meta": { "name": "regression", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
                { "id": "f2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 }
            ],
            "solidNodes": [
                { "id": "a1", "type": "ambient", "x": 0, "y": 0, "temperature": 400 },
                { "id": "s1", "type": "solid", "x": 1, "y": 0, "temperature": 350 }
            ],
            "conductors": [
                { "id": "cond1", "from": "a1", "to": "s1", "type": { "kind": "conduction", "k": 10, "area": 0.01, "length": 0.1 } },
                { "id": "conv1", "from": "s1", "to": "f1", "type": { "kind": "convection", "h": 100, "area": 0.01 } }
            ],
            "branches": [{ "id": "dummy", "from": "f1", "to": "f2", "component": { "type": "flowSource", "massFlow": 0 } }]
        })));
        assert!(res.converged);
        let c = &res.conductors.as_ref().unwrap()["conv1"];
        assert_eq!(c.heat_rate, 50.0);
        assert_eq!(c.heat_transfer_coeff, Some(100.0));
        assert_eq!(res.solid_nodes.as_ref().unwrap()["s1"].temperature, 350.0);
    }

    #[test]
    fn miropolskii_two_phase_transient_reproduces_the_pre_change_digits_within_the_tie_fix_move() {
        let dd = 0.015875_f64;
        let afl2 = (std::f64::consts::PI / 4.0) * dd * dd;
        let conv = |id: &str, from: &str, to: &str| {
            json!({ "id": id, "from": from, "to": to,
            "type": { "kind": "convection", "area": 0.005, "correlation": { "model": "miropolskii", "diameter": dd, "flowArea": afl2 } } })
        };
        let pipe = |id: &str, from: &str, to: &str| {
            json!({ "id": id, "from": from, "to": to,
            "component": { "type": "pipe", "length": 0.5, "diameter": dd, "roughness": 1.5e-6 } })
        };
        let rt = transient(&cfg(json!({
            "meta": { "name": "dh-bitid", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.5, "endTime": 2, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.5 },
            // TypeScript-parity digits (CoolProp HEOS): pinned to the HEOS
            // backend, not the default tabular one, so the 16-ulp / 1e-12
            // bars below keep comparing HEOS with CoolProp.
            "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen", "backend": "heos" } },
            "nodes": [
                { "id": "in", "type": "boundary", "pressure": 0.4e6, "quality": 0.1 },
                { "id": "m1", "type": "internal", "pressure": 0.35e6, "quality": 0.1, "volume": 1e-4 },
                { "id": "m2", "type": "internal", "pressure": 0.3e6, "quality": 0.1, "volume": 1e-4 },
                { "id": "out", "type": "boundary", "pressure": 0.25e6, "quality": 0.3 }
            ],
            "branches": [
                { "id": "b0", "from": "in", "to": "m1", "component": { "type": "flowSource", "massFlow": 0.08 } },
                pipe("b1", "m1", "m2"), pipe("b2", "m2", "out")
            ],
            "solidNodes": [
                { "id": "w1", "type": "solid", "temperature": 250, "mass": 0.05, "cp": 400 },
                { "id": "w2", "type": "solid", "temperature": 250, "mass": 0.05, "cp": 400 }
            ],
            "conductors": [
                conv("c1", "m1", "w1"), conv("c2", "m2", "w2"),
                { "id": "k1", "from": "w1", "to": "w2", "type": { "kind": "conduction", "k": 400, "area": 4e-5, "length": 0.5 } }
            ]
        })));
        assert!(rt.converged);
        // Golden move (#89): the fluid balances read the walls through their
        // linearized response, which changes the outer-iteration path, so at
        // this tolerance (1e-6) every trace moves within its own convergence
        // error.  At 1e-12 the 0.5.2 solver and this one agree to 1.6e-9 K on
        // the wall temperatures; at 1e-6 the pre-change digits sit 0.82 mK
        // from that solution and this result 0.79 mK.  The largest wall heat a
        // fluid balance missed at a step's final outer iteration is 0.37 mW
        // in both.  Measured move, relative: 1.3e-6 (w2), 3.3e-6 (c1 h),
        // 2.4e-6 (c1 heat rate), 4.8e-8 (m1 pressure), 5.9e-9 (m1 T), 3.7e-6
        // (m1 quality); each below the pre-change result's own distance from
        // the 1e-12 solution (7.4e-7 … 8.3e-6).  Held to twice the largest,
        // rounded up.
        let tol = TIE_FIX_MOVE_REL;
        let solids = rt.solid_nodes.as_ref().unwrap();
        let c1 = &rt.conductors.as_ref().unwrap()["c1"];
        let m1 = &rt.nodes["m1"];
        expect_golden_trace(
            &solids["w1"].temperature,
            &[
                250.0,
                248.1318359054469,
                246.33683079985227,
                244.5593191303614,
                242.8010865507715,
            ],
            tol,
        );
        expect_golden_trace(
            &solids["w2"].temperature,
            &[
                250.0,
                247.99023628332407,
                246.1577345960308,
                244.3407590130666,
                242.54303566789494,
            ],
            tol,
        );
        expect_golden_trace(
            c1.heat_transfer_coeff.as_ref().unwrap(),
            &[
                90.81838218567584,
                92.17931277821674,
                89.5339986169411,
                89.6813103226151,
                89.68273020710521,
            ],
            tol,
        );
        expect_golden_trace(
            &c1.heat_rate,
            &[
                -72.81023458383926,
                -74.72448511738017,
                -71.78493495728279,
                -71.10624165100933,
                -70.31899654982645,
            ],
            tol,
        );
        expect_golden_trace(
            &m1.pressure,
            &[
                350000.0,
                251814.08179956267,
                251368.52937083866,
                251355.5656651236,
                251353.21261500122,
            ],
            tol,
        );
        expect_golden_trace(
            &m1.temperature,
            &[
                89.65749481205114,
                86.00329997859065,
                85.98448182367225,
                85.98393392420137,
                85.98383447238784,
            ],
            tol,
        );
        let q = m1.quality.as_ref().unwrap();
        expect_golden_trace(
            q,
            &[
                0.09999999999999992,
                0.15408101982052433,
                0.159404205479823,
                0.1600913986723134,
                0.16014107939023123,
            ],
            tol,
        );
    }
}

/* =============================================================================
 * 9. Integration smoke test: one LH2 chilldown segment (task test 6)
 * ============================================================================= */
mod lh2_chilldown_smoke_darr_hartwig_selected {
    use super::support::corr::live;
    use super::support::solve::{cfg, transient};
    use openflume_core::correlations::{
        DarrHartwigHeatFluxArgs, FALLBACK_H_FLOOR, darr_hartwig_heat_flux,
    };
    use openflume_core::dar_hartwig::DhClampKind;
    use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};
    use serde_json::json;

    #[test]
    fn runs_converges_cools_the_wall_counters_clean() {
        reset_solver_diagnostics();
        let dd = 0.0102_f64; // GRC test-section ID (P1)
        let od = 0.0127_f64;
        let seg_l = 0.5;
        let afl3 = (std::f64::consts::PI / 4.0) * dd * dd;
        let mdot = 3.1e-3; // ≈ G 38 kg/m²s — mid-fit
        let res = transient(&cfg(json!({
            "meta": { "name": "dh-lh2-smoke", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.1, "endTime": 2, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.5 },
            "fluid": { "model": "realFluid", "params": { "fluidName": "ParaHydrogen" } },
            "nodes": [
                { "id": "in", "type": "boundary", "pressure": 3e5, "quality": 0 },
                { "id": "f1", "type": "internal", "pressure": 2.5e5, "temperature": 250, "volume": afl3 * seg_l },
                { "id": "out", "type": "boundary", "pressure": 2e5, "temperature": 250 }
            ],
            "branches": [
                { "id": "b0", "from": "in", "to": "f1", "component": { "type": "flowSource", "massFlow": mdot } },
                { "id": "b1", "from": "f1", "to": "out", "component": { "type": "pipe", "length": seg_l, "diameter": dd, "roughness": 1.5e-6 } }
            ],
            "solidNodes": [{ "id": "w1", "type": "solid", "temperature": 250,
                "mass": 7900.0 * (std::f64::consts::PI / 4.0) * (od * od - dd * dd) * seg_l, "cp": 450 }],
            "conductors": [{ "id": "c1", "from": "f1", "to": "w1", "type": { "kind": "convection",
                "area": std::f64::consts::PI * dd * seg_l,
                "correlation": { "model": "darrHartwig", "diameter": dd, "flowArea": afl3, "axialPosition": seg_l } } }]
        })));
        assert!(res.converged);
        let tw = &res.solid_nodes.as_ref().unwrap()["w1"].temperature;
        assert!(tw.iter().all(|t| t.is_finite()));
        // Wall cools monotonically (within solver noise).
        for i in 1..tw.len() {
            assert!(tw[i] <= tw[i - 1] + 1e-6);
        }
        let n = res.times.len();
        assert!(tw[n - 1] < 250.0);
        // Wall never below its local fluid temperature (physical asymptote).
        assert!(tw[n - 1] > res.nodes["f1"].temperature[n - 1] - 0.5);
        for h in res.conductors.as_ref().unwrap()["c1"]
            .heat_transfer_coeff
            .as_ref()
            .unwrap()
        {
            assert!(h.is_finite() && *h > 0.0 && *h < 5e4, "{h}");
        }
        let diag = get_solver_diagnostics();
        assert_eq!(diag.state_ph_fallback_count.last_resort, 0);
        assert_eq!(diag.darr_hartwig.property_failure_count, 0);
        assert_eq!(diag.darr_hartwig.missing_wall_temp_count, 0);
        assert_eq!(diag.darr_hartwig.validity_clamps.tvap_limit, 0);
        assert_eq!(diag.darr_hartwig.validity_clamps.regime_collapse, 0);
        // The relin/twetCrit/hFloor clamps fire only on the t = 0 state (the
        // ≈ 0.1 kg/s seeded initial guess, counted for the t = 0 h-map and
        // the identical step-1 entry h-map): rare and bounded, not zero.
        assert!(diag.darr_hartwig.validity_clamps.relin <= 2);
        assert!(diag.darr_hartwig.validity_clamps.twet_crit <= 2);
        assert!(diag.h_floor_clamp_count <= 2);
        // Re-evaluate the correlation at every recorded state: t = 0
        // reproduces the counted clamps; every accepted state is in-envelope.
        let fluid = live("ParaHydrogen");
        let real = &*fluid;
        let (b0m, b1m) = (&res.branches["b0"].mdot, &res.branches["b1"].mdot);
        let f1n = &res.nodes["f1"];
        let sweep_at = |i: usize| {
            darr_hartwig_heat_flux(
                real,
                &DarrHartwigHeatFluxArgs {
                    p: f1n.pressure[i],
                    h_node: f1n.properties.enthalpy.as_ref().unwrap()[i],
                    t_node: f1n.temperature[i],
                    tw: tw[i],
                    // massFluxAtNode: ½·Σ|ṁ| over attached branches / flowArea
                    g: (0.5 * (b0m[i].abs() + b1m[i].abs())) / afl3,
                    d: dd,
                    l: seg_l,
                    inlet_liquid_reynolds: None,
                    latched: false,
                },
            )
        };
        let r0 = sweep_at(0).unwrap();
        assert!(r0.clamps.contains(&DhClampKind::Relin));
        assert!(r0.clamps.contains(&DhClampKind::TwetCrit));
        assert!(r0.h_eff < FALLBACK_H_FLOOR); // the T_v > T_w sliver catch
        for i in 1..n {
            let ri = sweep_at(i).unwrap();
            assert!(ri.clamps.is_empty(), "{i}: {:?}", ri.clamps);
            assert!(ri.h_eff >= FALLBACK_H_FLOOR);
        }
        reset_solver_diagnostics();
    }
}
