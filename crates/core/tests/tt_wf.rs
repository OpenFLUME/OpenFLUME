//! TT-WF closure tests (port of `src/core/__tests__/ttWf.test.ts`).
//!
//! Fixture: LH2, 2 bar — identical construction to `tests/dar_hartwig.rs`.
//! The para-hydrogen properties come from `golden/lh2_properties.json`
//! (recorded from the TypeScript `RealFluid`, see `support::lh2` and
//! `golden/gen_lh2_properties.ts`). The `evaluate_convection_h` cases run
//! against the recorded LH2 property calls (`support::recorded`); the cases
//! that need `validate_network` are `#[ignore]`d until that port lands
//! (listed in PORTING.md).

mod support;

use openflume_core::correlations::{
    ConvectionCorrelation, CorrelationConductor, CorrelationCtx, CorrelationState,
    FALLBACK_H_FLOOR, TtWfSharedState, TtWfWall, evaluate_convection_h,
};
use openflume_core::dar_hartwig::{
    DH_DT_NODE_GUARD, DhEvaluateArgs, DhRegime, DhResult, DhSatState, DhVaporProps,
    evaluate_darr_hartwig,
};
use openflume_core::diagnostics::{
    TtWfDiagnostics, get_solver_diagnostics, record_tt_wf_evaluation, reset_solver_diagnostics,
};
use openflume_core::js_compat::{js_max, js_min, js_pow};
use openflume_core::schema::CorrelationModel;
use openflume_core::tt_wf::{
    TTWF_CHI_DRY, TTWF_DEFAULT_PARAMS, TTWF_FRONT_ENERGY_EPS, TTWF_SMOOTH_MIN_EPS,
    TtWfEvaluateArgs, TtWfLatchTransition, TtWfLimiter, TtWfOutcome, TtWfParams, TtWfParamsPartial,
    TtWfResult, TtWfState, TtWfWallContext, evaluate_tt_wf, init_tt_wf_state, resolve_tt_wf_params,
    tt_wf_evaluation_summary, tt_wf_front_energy_per_length, tt_wf_latch_update,
    tt_wf_liquid_availability, tt_wf_smooth_min, tt_wf_wetted_fraction_update,
    tt_wf_wetted_perimeter,
};
use support::lh2::{Lh2Case, lh2};

const D: f64 = 0.0102;
const G: f64 = 38.0;
const L_FRONT: f64 = 0.5;

fn fx() -> &'static Lh2Case {
    lh2("2bar")
}
fn sat() -> &'static DhSatState {
    &fx().sat
}
fn vap(t: f64) -> DhVaporProps {
    fx().vap(t)
}
fn re_lin() -> f64 {
    (G * D) / sat().muf
}

/// Hand (independent) Dittus–Boelter liquid h [P1 Eq. 14].
fn hand_h_db() -> f64 {
    let sat = sat();
    let re_l = (G * D) / sat.muf;
    let pr_l = (sat.cpf * sat.muf) / sat.kf;
    (0.023 * js_pow(re_l, 0.8) * js_pow(pr_l, 0.4) * sat.kf) / D
}

/// Hand (independent) nucleate-boiling flux, q-form [P1 Eqs. 13–16].
fn hand_q_nb(d_t_sat: f64) -> f64 {
    let sat = sat();
    let re_l = (G * D) / sat.muf;
    61.6 * js_pow(re_l, -0.332)
        * js_pow(sat.cpf / sat.hfg, -0.254)
        * js_pow(js_max(d_t_sat, 0.0), 0.746)
        * hand_h_db()
}

/// Constant-cp wall context (H_s(T) = cp·T — exact analytic enthalpy).
const WALL_CP: f64 = 385.0; // J/kgK (copper-order value; the law never fits it)
const WALL_M_PER_L: f64 = 0.5; // kg/m
fn wall_enthalpy(t: f64) -> f64 {
    WALL_CP * t
}
fn nan_enthalpy(_t: f64) -> f64 {
    f64::NAN
}
fn wall() -> TtWfWallContext<'static> {
    TtWfWallContext {
        mass_per_length: WALL_M_PER_L,
        enthalpy: &wall_enthalpy,
    }
}

fn tsat() -> f64 {
    sat().t_sat
}

/// T_wet from the same published formula the implementation calls, but
/// computed here independently from the SPEC transcription:
///   T_wet = 0.844·T_cr·(1 + 0.060·We_D^0.208),  We_D = G²D/(ρ_l·σ).
fn twet_val() -> f64 {
    let sat = sat();
    let we_d = (G * G * D) / (sat.rhof * sat.sigma);
    0.844 * sat.t_cr * (1.0 + 0.06 * js_pow(we_d, 0.208))
}

/// Base evaluation args: two-phase x_e = 0.5 node, accepted state partially
/// wetted + latched, wall a few K into the wet-side map. Override freely.
fn base_args() -> TtWfEvaluateArgs<'static> {
    let sat = sat();
    TtWfEvaluateArgs {
        sat,
        vapor_props: &vap,
        tw: tsat() + 1.0, // NB region on the wet side
        t_node: tsat(),
        h_node: sat.hf + 0.5 * sat.hfg, // x_e = 0.5 ⇒ χ_l = 0.5
        g: G,
        d: D,
        l: L_FRONT,
        re_lin: re_lin(),
        segment_length: 10.0,
        dt: 0.1,
        state: TtWfState {
            f_wet: 0.3,
            rewet_latched: true,
        },
        wall: wall(),
        params: None,
    }
}

fn args_with(f: impl FnOnce(&mut TtWfEvaluateArgs<'static>)) -> TtWfEvaluateArgs<'static> {
    let mut a = base_args();
    f(&mut a);
    a
}

fn ok(out: TtWfOutcome) -> TtWfResult {
    match out {
        Ok(r) => r,
        Err(e) => panic!("expected ok outcome, got reason: {}", e.reason),
    }
}

fn st(f_wet: f64, rewet_latched: bool) -> TtWfState {
    TtWfState {
        f_wet,
        rewet_latched,
    }
}

/// Reference D-H evaluation with the identical property bundle.
fn dh_ref(tw: f64, xe: f64) -> DhResult {
    evaluate_darr_hartwig(&DhEvaluateArgs {
        sat: sat(),
        vapor_props: &vap,
        tw,
        t_node: tsat(),
        g: G,
        xe,
        d: D,
        l: L_FRONT,
        re_lin: re_lin(),
        latched: false,
    })
}

/// vitest `toBeCloseTo(expected, digits)`.
fn assert_close_to(actual: f64, expected: f64, digits: i32) {
    let tol = 10f64.powi(-digits) / 2.0;
    assert!(
        (actual - expected).abs() < tol,
        "{actual} not close to {expected} (digits {digits})"
    );
}

/* =============================================================================
 * A. Bounds and statefulness
 * ============================================================================= */
mod a_bounds_and_statefulness {
    use super::*;

    #[test]
    fn f_wet_stays_in_0_1_and_all_outputs_finite_across_extreme_inputs() {
        let sat = sat();
        let tws = [
            4.0,
            15.0,
            tsat(),
            25.0,
            28.0,
            twet_val(),
            twet_val() + 20.0,
            100.0,
            500.0,
        ];
        let xes = [-0.5, 0.0, 0.05, 0.5, 0.99, 2.0, 8.0, 50.0];
        let dts = [0.0, 1e-4, 0.1, 10.0, 1e6];
        let fs = [0.0, 0.3, 1.0];
        for tw in tws {
            for xe in xes {
                for dt in dts {
                    for f_wet in fs {
                        let r = ok(evaluate_tt_wf(&args_with(|a| {
                            a.tw = tw;
                            a.h_node = sat.hf + xe * sat.hfg;
                            a.dt = dt;
                            a.state = st(f_wet, tw <= twet_val());
                        })));
                        assert!(r.proposed_state.f_wet >= 0.0);
                        assert!(r.proposed_state.f_wet <= 1.0);
                        assert!(r.q_bar.is_finite());
                        assert!(r.h_eff.is_finite());
                        assert!(r.r_front.is_finite());
                        assert!(r.r_front >= 0.0);
                        assert!(r.tv >= tsat()); // never below saturation here
                    }
                }
            }
        }
    }

    #[test]
    fn evaluator_is_pure_accepted_state_is_not_mutated_results_are_fresh_objects() {
        let state = st(0.3, true);
        let args = args_with(|a| a.state = state);
        let r1 = ok(evaluate_tt_wf(&args));
        let r2 = ok(evaluate_tt_wf(&args));
        assert_eq!(state.f_wet, 0.3);
        assert!(state.rewet_latched);
        assert_eq!(r1, r2); // deterministic
    }

    #[test]
    fn flux_evaluation_is_independent_of_dt_dt_only_scales_the_proposal() {
        let ra = ok(evaluate_tt_wf(&args_with(|a| a.dt = 0.0)));
        let rb = ok(evaluate_tt_wf(&args_with(|a| a.dt = 10.0)));
        assert_eq!(ra.q_bar, rb.q_bar);
        assert_eq!(ra.h_eff, rb.h_eff);
        assert_eq!(ra.r_front, rb.r_front);
        assert!(rb.proposed_state.f_wet >= ra.proposed_state.f_wet);
        // dt = 0 proposes no change at all
        assert_eq!(ra.proposed_state.f_wet, 0.3);
    }

    #[test]
    fn rejects_zero_negative_nan_inputs_cleanly_err_reason_no_panic() {
        type Over = Box<dyn Fn(&mut TtWfEvaluateArgs<'static>)>;
        let wall_with = |m: f64| TtWfWallContext {
            mass_per_length: m,
            enthalpy: &wall_enthalpy,
        };
        let params = |fef: Option<f64>, rho: Option<f64>| {
            Some(TtWfParamsPartial {
                front_energy_factor: fef,
                rewet_hysteresis_offset_k: rho,
            })
        };
        let bads: Vec<(&str, Over)> = vec![
            ("Tw 0", Box::new(|a| a.tw = 0.0)),
            ("Tw -5", Box::new(|a| a.tw = -5.0)),
            ("Tw NaN", Box::new(|a| a.tw = f64::NAN)),
            ("Tnode 0", Box::new(|a| a.t_node = 0.0)),
            ("hNode NaN", Box::new(|a| a.h_node = f64::NAN)),
            ("G -1", Box::new(|a| a.g = -1.0)),
            ("G Inf", Box::new(|a| a.g = f64::INFINITY)),
            ("D 0", Box::new(|a| a.d = 0.0)),
            ("L NaN", Box::new(|a| a.l = f64::NAN)),
            ("ReLin NaN", Box::new(|a| a.re_lin = f64::NAN)),
            ("segmentLength 0", Box::new(|a| a.segment_length = 0.0)),
            ("segmentLength -1", Box::new(|a| a.segment_length = -1.0)),
            ("dt -0.1", Box::new(|a| a.dt = -0.1)),
            (
                "massPerLength 0",
                Box::new(move |a| a.wall = wall_with(0.0)),
            ),
            (
                "massPerLength -1",
                Box::new(move |a| a.wall = wall_with(-1.0)),
            ),
            ("fWet 1.2", Box::new(|a| a.state = st(1.2, true))),
            ("fWet -0.1", Box::new(|a| a.state = st(-0.1, true))),
            ("fWet NaN", Box::new(|a| a.state = st(f64::NAN, true))),
            // above hard bound 4
            (
                "Cq 5",
                Box::new(move |a| a.params = params(Some(5.0), None)),
            ),
            // below hard bound 0.25
            (
                "Cq 0.1",
                Box::new(move |a| a.params = params(Some(0.1), None)),
            ),
            (
                "dTh -1",
                Box::new(move |a| a.params = params(None, Some(-1.0))),
            ),
            // above hard bound 5 K
            (
                "dTh 6",
                Box::new(move |a| a.params = params(None, Some(6.0))),
            ),
            (
                "enthalpy NaN",
                Box::new(|a| {
                    a.wall = TtWfWallContext {
                        mass_per_length: 0.5,
                        enthalpy: &nan_enthalpy,
                    }
                }),
            ),
        ];
        for (name, over) in &bads {
            let out = evaluate_tt_wf(&args_with(|a| over(a)));
            let err = out.expect_err(name);
            assert!(!err.reason.is_empty(), "{name}");
        }
    }

    #[test]
    fn rejection_reasons_use_the_typescript_texts() {
        let reason = |f: &dyn Fn(&mut TtWfEvaluateArgs<'static>)| {
            evaluate_tt_wf(&args_with(|a| f(a))).unwrap_err().reason
        };
        assert_eq!(
            reason(&|a| a.tw = -5.0),
            "Tw must be finite positive K (got -5)"
        );
        assert_eq!(
            reason(&|a| a.g = f64::INFINITY),
            "G must be finite >= 0 (got Infinity)"
        );
        assert_eq!(reason(&|a| a.l = f64::NAN), "L must be finite (got NaN)");
        assert_eq!(
            reason(&|a| a.params = Some(TtWfParamsPartial {
                front_energy_factor: Some(5.0),
                rewet_hysteresis_offset_k: None
            })),
            "ttWf params out of bounds: frontEnergyFactor in [0.25, 4], rewetHysteresisOffsetK in [0, 5] (got {\"frontEnergyFactor\":5,\"rewetHysteresisOffsetK\":2})"
        );
        assert_eq!(
            reason(&|a| a.wall = TtWfWallContext {
                mass_per_length: 0.5,
                enthalpy: &nan_enthalpy
            }),
            "wall enthalpy returned a non-finite value"
        );
    }

    #[test]
    fn pure_helper_laws_match_their_defining_equations() {
        let sat = sat();
        let twet = twet_val();
        // smoothMin is differentiable, ≤ min, and → min as separation grows
        assert!(tt_wf_smooth_min(3.0, 5.0) <= 3.0);
        assert_close_to(
            tt_wf_smooth_min(3.0, 5.0),
            3.0 - TTWF_SMOOTH_MIN_EPS.powi(2) / 8.0,
            12,
        );
        assert_close_to(
            tt_wf_smooth_min(2.0, 2.0),
            2.0 - TTWF_SMOOTH_MIN_EPS / 2.0,
            15,
        );
        // liquid availability gate
        assert_eq!(tt_wf_liquid_availability(sat.hf, sat), 1.0); // saturated liquid
        assert_eq!(tt_wf_liquid_availability(sat.hf + sat.hfg, sat), 0.0); // saturated vapor
        assert_eq!(
            tt_wf_liquid_availability(sat.hf + 0.25 * sat.hfg, sat),
            0.75
        );
        assert_eq!(tt_wf_liquid_availability(sat.hf - 0.5 * sat.hfg, sat), 1.0); // subcooled clamps
        assert_eq!(tt_wf_liquid_availability(sat.hf + 3.0 * sat.hfg, sat), 0.0); // superheated clamps
        // wetted perimeter
        assert_eq!(tt_wf_wetted_perimeter(D), std::f64::consts::PI * D);
        // front energy per length: m'·[H_s(Tw) − H_s(T_DNB)]⁺ + ε
        let t_dnb = tsat() + 2.0;
        assert_close_to(
            tt_wf_front_energy_per_length(&wall(), 28.0, t_dnb),
            WALL_M_PER_L * WALL_CP * (28.0 - t_dnb) + TTWF_FRONT_ENERGY_EPS,
            12,
        );
        // cold-wall guard: bracket floored at 0
        assert_eq!(
            tt_wf_front_energy_per_length(&wall(), t_dnb - 5.0, t_dnb),
            TTWF_FRONT_ENERGY_EPS
        );
        // latch truth table
        assert!(tt_wf_latch_update(twet - 0.1, twet, 0.5, false, 2.0)); // set
        assert!(!tt_wf_latch_update(twet + 2.1, twet, 0.0, true, 2.0)); // clear (dry)
        assert!(tt_wf_latch_update(twet + 2.1, twet, 0.5, true, 2.0)); // liquid present: retain
        assert!(tt_wf_latch_update(twet + 1.0, twet, 0.0, true, 2.0)); // inside ΔT_h: retain
        assert!(!tt_wf_latch_update(twet + 1.0, twet, 0.0, false, 2.0)); // never wetted
        // BE front update against the analytic formula f + dt(1−f)r
        let upd = tt_wf_wetted_fraction_update(0.2, true, 2.0, 50.0, 0.1);
        assert_close_to(
            upd.r_front,
            2.0 - TTWF_SMOOTH_MIN_EPS.powi(2) / (4.0 * 48.0),
            15,
        );
        assert_close_to(upd.f_next, 0.2 + 0.1 * 0.8 * upd.r_front, 15);
        assert_eq!(upd.limiter, TtWfLimiter::Energy);
        let upd_l = tt_wf_wetted_fraction_update(0.2, true, 50.0, 2.0, 0.1);
        assert_eq!(upd_l.limiter, TtWfLimiter::Supply);
        assert_close_to(upd_l.f_next, 0.2 + 0.1 * 0.8 * upd_l.r_front, 15);
        // clamped at 1
        let upd_c = tt_wf_wetted_fraction_update(0.9, true, 1e6, 1e6, 10.0);
        assert_eq!(upd_c.f_next, 1.0);
        assert!(upd_c.clamped);
        // latch false ⇒ held at 0
        assert_eq!(
            tt_wf_wetted_fraction_update(0.7, false, 1.0, 1.0, 0.1).f_next,
            0.0
        );
        // init
        assert_eq!(init_tt_wf_state(300.0, twet), st(0.0, false));
        assert_eq!(init_tt_wf_state(twet - 1.0, twet), st(1.0, true));
    }
}

/* =============================================================================
 * B. Local limits
 * ============================================================================= */
mod b_local_limits {
    use super::*;

    #[test]
    fn dry_hot_wall_at_low_wet_fraction_selects_film_fb_behavior_on_tw_minus_tv() {
        let tw = twet_val() + 20.0;
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = tw;
            a.state = st(0.0, false);
        })));
        assert_eq!(r.dry_regime, DhRegime::Fb);
        assert!(r.tv > tsat()); // two-temperature: vapor superheat
        assert_eq!(r.q_bar, r.q_dry); // f = 0 ⇒ all dry
        // Film flux is driven by (Tw − Tv), NOT (Tw − Tsat): the NB-form flux
        // with (Tw − Tsat) would be far larger; assert the Tv reference by
        // direct comparison to the D-H film evaluation (same algebra).
        let dh = dh_ref(tw, 0.5);
        assert_eq!(r.q_bar, dh.q_flux);
        // No front advance while unlatched
        assert_eq!(r.proposed_state.f_wet, 0.0);
        assert!(!r.proposed_state.rewet_latched);
    }

    #[test]
    fn fully_wetted_wall_in_nb_selects_the_hand_computed_nucleate_flux() {
        let tw = tsat() + 1.0; // pure NB (outside the ±0.25 K DB blend, below T_DNB − 0.5)
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = tw;
            a.state = st(1.0, true);
        })));
        assert_eq!(r.wet_regime, DhRegime::Nb);
        assert_eq!(r.q_bar, r.q_wet);
        // Independent hand value, 1e-12 relative
        assert!((r.q_wet / hand_q_nb(1.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn fully_wetted_sub_tsat_wall_is_single_phase_liquid_db_fluid_heats_wall() {
        let tw = tsat() - 1.0;
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = tw;
            a.state = st(1.0, true);
        })));
        assert_eq!(r.wet_regime, DhRegime::Db);
        assert!((r.q_wet / (hand_h_db() * (tw - tsat())) - 1.0).abs() < 1e-12);
        assert!(r.q_bar < 0.0); // wall colder than fluid
    }

    #[test]
    fn energy_limiter_binds_when_liquid_is_plentiful_and_wall_energy_is_large() {
        let sat = sat();
        // x_e = 0.05 ⇒ χ_l = 0.95 (plentiful liquid); tiny Δz ⇒ r_L huge.
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = 28.0; // TB region: q_W ≫ q_F, and T_DNB = 24.8 K ⇒ E'_q sizeable
            a.h_node = sat.hf + 0.05 * sat.hfg;
            a.segment_length = 0.01;
            a.dt = 0.5;
        })));
        assert_eq!(r.limiter, TtWfLimiter::Energy);
        assert!(r.r_energy > 0.0);
        assert!(r.r_energy < r.r_liquid);
        assert_close_to(r.r_front, r.r_energy, 9);
        // proposed advance follows the analytic BE law with r_E
        assert_close_to(r.proposed_state.f_wet, 0.3 + 0.5 * 0.7 * r.r_energy, 12);
    }

    #[test]
    fn supply_limiter_binds_when_energy_is_cheap_and_liquid_is_scarce() {
        let sat = sat();
        // χ_l = 0.1 (x_e = 0.9), Δz = 10 m ⇒ r_L = j_l/Δz small; wall close to
        // T_DNB would shrink E'_q — instead keep Tw = 28 (E'_q large) but make
        // the supply rate smaller still via χ_l.
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = 28.0;
            a.h_node = sat.hf + 0.9 * sat.hfg;
            a.segment_length = 10.0;
            a.dt = 0.5;
        })));
        assert_eq!(r.limiter, TtWfLimiter::Supply);
        assert!(r.r_liquid < r.r_energy);
        assert_close_to(r.r_front, r.r_liquid, 9);
        // liquid superficial velocity ceiling: the front cannot advance faster
        // than the liquid arrives (u = r·Δz = j_l)
        assert_close_to(r.front_speed, r.j_l, 9);
        assert_close_to(r.j_l, (G * 0.1) / sat.rhof, 12);
    }

    #[test]
    fn zero_liquid_availability_forbids_advance_even_with_a_strong_thermal_drive() {
        let sat = sat();
        // x_e = 2 ⇒ χ_l = 0 (superheated mixture): no latent-capable inflow.
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = 28.0;
            a.h_node = sat.hf + 2.0 * sat.hfg;
            a.dt = 100.0;
        })));
        assert_eq!(r.chi_l, 0.0);
        assert_eq!(r.r_liquid, 0.0);
        assert_close_to(r.r_front, 0.0, 15);
        assert_eq!(r.proposed_state.f_wet, 0.3); // unchanged despite dt = 100 s
    }

    #[test]
    fn q_w_le_q_f_wall_hotter_than_t_wet_forbids_advance_even_latched_with_liquid() {
        // Latch retained inside the hysteresis band, but the wet map has already
        // collapsed onto the film branch ⇒ max(q_W − q_F, 0) = 0.
        let tw = twet_val() + 1.0; // < T_wet + ΔT_h (2 K): latch retained
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = tw;
            a.dt = 100.0;
        })));
        assert!(r.proposed_state.rewet_latched);
        assert_eq!(r.limiter, TtWfLimiter::None);
        assert_eq!(r.r_energy, 0.0);
        assert_eq!(r.q_wet, r.q_dry); // wet map = film floor above T_wet
        assert_eq!(r.proposed_state.f_wet, 0.3); // no advance
    }

    #[test]
    fn h_eff_and_q_stay_finite_as_t_w_to_t_fluid_guarded_secant() {
        for f_wet in [0.0, 0.5, 1.0] {
            for d_t in [0.0, 1e-12, 1e-6, 0.09, -0.09, -1e-6] {
                let r = ok(evaluate_tt_wf(&args_with(|a| {
                    a.tw = tsat() + d_t;
                    a.state = st(f_wet, true);
                })));
                assert!(r.h_eff.is_finite());
                assert!(r.q_bar.is_finite());
                assert_eq!(r.h_eff_guarded, f64::abs(d_t) < DH_DT_NODE_GUARD);
            }
        }
        // At exactly T_w = T_node the mixture flux is ~0 and the guarded secant
        // reports the local slope (bounded)
        let r0 = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = tsat();
            a.state = st(1.0, true);
        })));
        assert!(r0.q_bar.abs() < 1e-6);
        assert!(r0.h_eff.abs() < 1e9);
    }
}

/* =============================================================================
 * C. Hysteresis
 * ============================================================================= */
mod c_hysteresis {
    use super::*;

    #[test]
    fn cooling_through_t_wet_sets_the_latch_small_reheating_inside_dt_h_retains_it() {
        let cold = st(0.0, false);
        let twet = twet_val();
        // Wall above T_wet: no set
        assert!(
            !ok(evaluate_tt_wf(&args_with(|a| {
                a.tw = twet + 0.1;
                a.state = cold;
            })))
            .proposed_state
            .rewet_latched
        );
        // Cooling through T_wet: set
        let after_cool = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = twet - 0.1;
            a.state = cold;
        })));
        assert_eq!(after_cool.latch_transition, TtWfLatchTransition::Set);
        assert!(after_cool.proposed_state.rewet_latched);
        // Reheat within ΔT_h (= 2 K default): retained, fWet NOT dried out
        let reheated = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = twet + 1.5;
            a.state = st(0.6, true);
        })));
        assert_eq!(reheated.latch_transition, TtWfLatchTransition::Unchanged);
        assert!(reheated.proposed_state.rewet_latched);
        assert_eq!(reheated.proposed_state.f_wet, 0.6); // no dewet inside ΔT_h
    }

    #[test]
    fn clearing_requires_both_superheat_beyond_dt_h_and_dry_availability() {
        let sat = sat();
        let hot = twet_val() + 2.5; // beyond ΔT_h = 2 K
        // Liquid available (χ_l = 0.5): retained even this hot
        let wet = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = hot;
            a.state = st(0.6, true);
        })));
        assert!(wet.proposed_state.rewet_latched);
        // Dry (x_e = 2 ⇒ χ_l = 0 < χ_dry): cleared and f dried to 0
        let dry = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = hot;
            a.h_node = sat.hf + 2.0 * sat.hfg;
            a.state = st(0.6, true);
        })));
        assert_eq!(dry.latch_transition, TtWfLatchTransition::Cleared);
        assert_eq!(dry.proposed_state, st(0.0, false));
        // χ_l just above the χ_dry guard still retains
        let marginal = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = hot;
            a.h_node = sat.hf + (1.0 - TTWF_CHI_DRY - 0.005) * sat.hfg; // χ_l = χ_dry + 0.005
            a.state = st(0.6, true);
        })));
        assert!(marginal.proposed_state.rewet_latched);
    }

    #[test]
    fn sawtooth_wall_t_inside_dt_h_produces_no_latch_chatter_and_monotone_f() {
        let sat = sat();
        let twet = twet_val();
        // x_e = 2 (dry availability) so the ONLY thing preventing a clear is ΔT_h.
        let h_hot = sat.hf + 2.0 * sat.hfg;
        let mut state = st(0.4, true);
        let mut sets = 0;
        let mut clears = 0;
        let mut prev_f = state.f_wet;
        let d_th = TTWF_DEFAULT_PARAMS.rewet_hysteresis_offset_k; // 2 K
        // 40 full sawtooth cycles between T_wet − 0.5 and T_wet + ΔT_h − 0.5
        for _cycle in 0..40 {
            let mut trace: Vec<f64> = Vec::new();
            let steps = 8;
            for i in 0..=steps {
                trace.push(twet - 0.5 + (d_th - 1.0) * (i as f64 / steps as f64));
            }
            for i in (1..steps).rev() {
                trace.push(twet - 0.5 + (d_th - 1.0) * (i as f64 / steps as f64));
            }
            for tw in trace {
                let frozen = state;
                let r = ok(evaluate_tt_wf(&args_with(|a| {
                    a.tw = tw;
                    a.h_node = h_hot;
                    a.state = frozen;
                    a.dt = 0.05;
                })));
                if r.latch_transition == TtWfLatchTransition::Set {
                    sets += 1;
                }
                if r.latch_transition == TtWfLatchTransition::Cleared {
                    clears += 1;
                }
                assert!(r.proposed_state.f_wet >= prev_f); // no dewet while latched
                assert!(r.proposed_state.f_wet <= 1.0);
                prev_f = r.proposed_state.f_wet;
                state = r.proposed_state; // simulated step acceptance
            }
        }
        // The whole oscillation stays inside the hysteresis band: the latch was
        // already set and must never clear — zero transitions over 40 cycles.
        assert_eq!(clears, 0);
        assert_eq!(sets, 0);
        assert!(state.rewet_latched);
    }

    #[test]
    fn one_shot_set_then_clear_across_a_full_quench_reheat_cycle_counts_one_transition_each() {
        reset_solver_diagnostics();
        let sat = sat();
        let twet = twet_val();
        let h_hot = sat.hf + 2.0 * sat.hfg; // χ_l = 0
        let mut state = st(0.0, false);
        let mut commit = |tw: f64| {
            let out = evaluate_tt_wf(&args_with(|a| {
                a.tw = tw;
                a.h_node = h_hot;
                a.state = state;
                a.dt = 0.05;
            }));
            assert!(out.is_ok());
            record_tt_wf_evaluation(&tt_wf_evaluation_summary(&out));
            state = out.unwrap().proposed_state;
            state
        };
        assert!(!commit(twet + 5.0).rewet_latched); // hot dry: nothing
        assert!(commit(twet - 1.0).rewet_latched); // cools through T_wet: set
        assert!(commit(twet + 1.0).rewet_latched); // within ΔT_h: retained
        assert_eq!(commit(twet + 3.0), st(0.0, false)); // beyond ΔT_h AND dry: cleared
        let diag = get_solver_diagnostics();
        assert_eq!(diag.tt_wf.latch_set_count, 1);
        assert_eq!(diag.tt_wf.latch_clear_count, 1);
        reset_solver_diagnostics();
    }
}

/* =============================================================================
 * D. Conservation / units of the front law
 * ============================================================================= */
mod d_conservation_and_units {
    use super::*;

    #[test]
    fn energy_limited_advance_newly_wetted_wall_enthalpy_equals_excess_heat_times_dt() {
        let sat = sat();
        let tw = 28.0;
        let f = 0.3;
        let dt = 0.5;
        let dz = 0.01; // energy binds (verified by the limiter flag)
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = tw;
            a.h_node = sat.hf + 0.05 * sat.hfg;
            a.segment_length = dz;
            a.dt = dt;
            a.state = st(f, true);
        })));
        assert_eq!(r.limiter, TtWfLimiter::Energy);
        let df = r.proposed_state.f_wet - f;
        assert!(df > 0.0);

        // INDEPENDENT first-principles balance (do not import the law):
        // wall enthalpy that must leave the newly wetted length Δz·df to bring
        // it from T_w to T_DNB (constant-cp wall: H_s = cp·T):
        let t_dnb = tsat() + 2.0;
        let d_e_wall = df * dz * WALL_M_PER_L * WALL_CP * (tw - t_dnb);
        // excess wall→fluid heat over the segment during dt, weighted by the
        // smearing factor (1−f), with C_q = 1:
        let d_e_heat = (1.0 - f) * dt * std::f64::consts::PI * D * (r.q_wet - r.q_dry) * dz;
        // tolerance covers the fixed ε_E floor (ε_E/E'_q ≈ 1.6e-9) and smoothMin
        assert!((d_e_wall / d_e_heat - 1.0).abs() < 1e-6);
    }

    #[test]
    fn supply_limited_advance_moves_the_front_at_the_liquid_superficial_velocity() {
        let sat = sat();
        let tw = 28.0;
        let f = 0.3;
        let dt = 0.5;
        let dz = 10.0;
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = tw;
            a.h_node = sat.hf + 0.9 * sat.hfg;
            a.segment_length = dz;
            a.dt = dt;
            a.state = st(f, true);
        })));
        assert_eq!(r.limiter, TtWfLimiter::Supply);
        // INDEPENDENT: the front displacement is j_l·dt smeared by (1−f):
        // df·Δz = (1−f)·j_l·dt — the wetted length cannot grow faster than the
        // liquid inflow covers it.
        let df = r.proposed_state.f_wet - f;
        let j_l = (G * 0.1) / sat.rhof; // χ_l = 0.1
        assert!(((df * dz) / ((1.0 - f) * j_l * dt) - 1.0).abs() < 1e-9);
        // and the wall-energy demand per unit advance stays exactly payable:
        // energy needed for the advance ≤ excess heat extracted during dt
        let t_dnb = tsat() + 2.0;
        let d_e_wall = df * dz * WALL_M_PER_L * WALL_CP * (tw - t_dnb);
        let d_e_heat = dt * std::f64::consts::PI * D * js_max(r.q_wet - r.q_dry, 0.0) * dz;
        assert!(d_e_wall < d_e_heat);
    }

    #[test]
    fn q_bar_is_a_convex_combination_no_heat_appears_from_nowhere() {
        // For positive same-sign component fluxes, (1−f)q_F + f·q_W must lie
        // between them — f is an area fraction, not an energy source.
        for tw in [24.0, 26.0, 28.0, 30.0, 32.0] {
            for f_wet in [0.13, 0.5, 0.87] {
                let r = ok(evaluate_tt_wf(&args_with(|a| {
                    a.tw = tw;
                    a.state = st(f_wet, true);
                })));
                assert!(r.q_wet > 0.0);
                let lo = js_min(r.q_dry, r.q_wet);
                let hi = js_max(r.q_dry, r.q_wet);
                assert!(r.q_bar >= lo);
                assert!(r.q_bar <= hi);
                // and the weights are exactly the accepted state
                assert_eq!(r.wet_weight, f_wet);
                assert_eq!(r.dry_weight, 1.0 - f_wet);
            }
        }
    }

    #[test]
    fn the_bounded_update_can_never_overshoot_0_1_even_with_dt_to_infinity() {
        let r = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = 26.0;
            a.dt = 1e12;
            a.segment_length = 0.01;
        })));
        assert_eq!(r.proposed_state.f_wet, 1.0);
        assert!(r.f_wet_clamped);
    }
}

/* =============================================================================
 * E. Continuity (smoothness mandated by documented solver limit cycles)
 * ============================================================================= */
mod e_continuity {
    use super::*;

    #[test]
    fn q_bar_t_w_is_continuous_with_bounded_slope_through_all_blend_regions() {
        let d_t = 5e-3;
        let t_lo = tsat() - 2.0;
        let t_hi = twet_val() + 10.0;
        let n = ((t_hi - t_lo) / d_t).round() as usize;
        let mut max_slope: f64 = 0.0;
        for f_wet in [0.0, 0.37, 1.0] {
            let mut prev_q: Option<f64> = None;
            for i in 0..=n {
                let tw = t_lo + i as f64 * d_t;
                let r = ok(evaluate_tt_wf(&args_with(|a| {
                    a.tw = tw;
                    a.state = st(f_wet, false);
                })));
                assert!(r.q_bar.is_finite());
                if let Some(pq) = prev_q {
                    let slope = (r.q_bar - pq).abs() / d_t;
                    if slope > max_slope {
                        max_slope = slope;
                    }
                }
                prev_q = Some(r.q_bar);
            }
        }
        // Bounded numerical slope: the steepest physical feature is the blended
        // NB cusp near T_sat (≈ 5–6 kW/m²/K at this state; the reverse-slope TB
        // bridge ≈ 1 kW/m²/K). 5e4 W/m²/K is a generous regression tripwire —
        // a hard regime jump (a true discontinuity of size Δq over dT = 5 mK)
        // would read as slope ≥ Δq/0.005 ≈ 2e5·Δq[W/m²].
        assert!(max_slope < 5e4);
        assert!(max_slope > 0.0);
    }

    #[test]
    fn q_bar_x_e_is_continuous_through_the_iaf_ramp_and_x_a_to_1() {
        let sat = sat();
        let dxe = 2e-4;
        let tw = twet_val() + 5.0;
        let mut prev_q: Option<f64> = None;
        let mut max_jump: f64 = 0.0;
        let mut xe = 0.8;
        while xe <= 1.2 + 1e-12 {
            let r = ok(evaluate_tt_wf(&args_with(|a| {
                a.tw = tw;
                a.h_node = sat.hf + xe * sat.hfg;
                a.state = st(0.0, false);
            })));
            if let Some(pq) = prev_q {
                max_jump = js_max(max_jump, (r.q_bar - pq).abs());
            }
            prev_q = Some(r.q_bar);
            xe += dxe;
        }
        // relative to the flux scale (~kW/m²), per-step change stays tiny
        assert!(max_jump < 50.0); // W/m² over Δx_e = 2e-4
    }

    #[test]
    fn h_eff_stays_finite_everywhere_across_the_t_w_sweep_including_t_w_eq_t_node() {
        let d_t = 2e-3;
        let mut tw = tsat() - 0.5;
        while tw <= tsat() + 0.5 + 1e-12 {
            for f_wet in [0.0, 1.0] {
                let r = ok(evaluate_tt_wf(&args_with(|a| {
                    a.tw = tw;
                    a.state = st(f_wet, true);
                })));
                assert!(r.h_eff.is_finite());
            }
            tw += d_t;
        }
    }
}

/* =============================================================================
 * F. Darr–Hartwig compatibility (reuse, not divergence)
 * ============================================================================= */
mod f_darr_hartwig_compatibility {
    use super::*;

    #[test]
    fn t_v_and_x_a_match_the_d_h_algebraic_closure_exactly_across_qualities() {
        let sat = sat();
        for xe in [-0.3, 0.0, 0.05, 0.5, 0.95, 2.0, 8.0] {
            let r = ok(evaluate_tt_wf(&args_with(|a| {
                a.h_node = sat.hf + xe * sat.hfg;
                a.state = st(0.0, false);
            })));
            let dh = dh_ref(tsat() + 1.0, xe);
            assert_eq!(r.xa, dh.xa, "xe={xe}");
            assert_eq!(r.tv, dh.tv, "xe={xe}");
            assert_eq!(r.t_wet, dh.t_wet, "xe={xe}");
            assert_eq!(r.t_dnb, dh.t_dnb, "xe={xe}");
        }
    }

    #[test]
    fn f_0_dry_side_equals_the_d_h_film_map_above_t_wet_flux_and_h_eff() {
        for tw in [twet_val() + 1.0, twet_val() + 5.0, twet_val() + 20.0] {
            let r = ok(evaluate_tt_wf(&args_with(|a| {
                a.tw = tw;
                a.state = st(0.0, false);
            })));
            let dh = dh_ref(tw, 0.5);
            assert_eq!(r.q_bar, dh.q_flux);
            assert_eq!(r.h_eff, dh.h_eff);
        }
    }

    #[test]
    fn f_1_wet_side_equals_the_d_h_db_nb_tb_map_below_t_wet_flux_and_h_eff() {
        let tws = [
            tsat() - 1.0,
            tsat() + 1.0,
            tsat() + 1.9,
            26.0,
            28.0,
            30.0,
            twet_val() - 0.6,
        ];
        for tw in tws {
            let r = ok(evaluate_tt_wf(&args_with(|a| {
                a.tw = tw;
                a.state = st(1.0, true);
            })));
            let dh = dh_ref(tw, 0.5);
            assert_eq!(r.q_bar, dh.q_flux, "Tw={tw}");
            assert_eq!(r.h_eff, dh.h_eff, "Tw={tw}");
        }
    }

    #[test]
    fn two_temperature_limits_xe_le_0_no_superheat_high_quality_tv_ge_tb() {
        let sat = sat();
        let sub = ok(evaluate_tt_wf(&args_with(|a| {
            a.h_node = sat.hf - 0.2 * sat.hfg; // subcooled liquid
            a.t_node = tsat() - 5.0;
            a.tw = tsat() + 30.0;
            a.state = st(0.0, false);
        })));
        assert_eq!(sub.xa, 0.0);
        assert_eq!(sub.tv, sat.t_sat); // x_a = 0 ⇒ Eq. 9 collapses to T_sat
        let hi = ok(evaluate_tt_wf(&args_with(|a| {
            a.h_node = sat.hf + 8.0 * sat.hfg;
            a.tw = tsat() + 30.0;
            a.state = st(0.0, false);
        })));
        assert!(hi.tv >= tsat()); // T_v ≥ T_b (two-phase node)
        assert!(hi.xa > 0.99);
    }
}

/* =============================================================================
 * G. Parameter sensitivity and structural exclusion of solver knobs
 * ============================================================================= */
mod g_parameter_sensitivity {
    use super::*;

    fn cq(c: f64) -> Option<TtWfParamsPartial> {
        Some(TtWfParamsPartial {
            front_energy_factor: Some(c),
            rewet_hysteresis_offset_k: None,
        })
    }

    #[test]
    fn c_q_scales_the_energy_limited_rate_and_nothing_else() {
        let sat = sat();
        let mk = |c: f64| {
            ok(evaluate_tt_wf(&args_with(|a| {
                a.tw = 28.0;
                a.h_node = sat.hf + 0.05 * sat.hfg;
                a.segment_length = 0.01;
                a.dt = 0.5;
                a.params = cq(c);
            })))
        };
        let r1 = mk(1.0);
        let r2 = mk(2.0);
        assert_eq!(r1.limiter, TtWfLimiter::Energy);
        assert_close_to(r2.r_energy, 2.0 * r1.r_energy, 12);
        assert_close_to(
            r2.proposed_state.f_wet - 0.3,
            2.0 * (r1.proposed_state.f_wet - 0.3),
            9,
        );
        // C_q does NOT touch the flux map, the latch, or the liquid ceiling
        assert_eq!(r2.q_bar, r1.q_bar);
        assert_eq!(r2.r_liquid, r1.r_liquid);
        assert_eq!(
            r2.proposed_state.rewet_latched,
            r1.proposed_state.rewet_latched
        );
    }

    #[test]
    fn c_q_is_irrelevant_when_the_supply_limiter_binds_distinct_physics_not_collinear() {
        let sat = sat();
        let mk = |c: f64| {
            ok(evaluate_tt_wf(&args_with(|a| {
                a.tw = 28.0;
                a.h_node = sat.hf + 0.9 * sat.hfg;
                a.dt = 0.5;
                a.params = cq(c);
            })))
        };
        let r1 = mk(1.0);
        let r2 = mk(4.0);
        assert_eq!(r1.limiter, TtWfLimiter::Supply);
        assert_eq!(r2.limiter, TtWfLimiter::Supply);
        // equal to ~12 digits (the smoothMin cross-term differs by ~1e-22 — the
        // supply rate simply does not contain C_q)
        assert_close_to(r2.proposed_state.f_wet, r1.proposed_state.f_wet, 12);
        assert_close_to(r2.r_front, r1.r_front, 12);
    }

    #[test]
    fn dt_h_changes_drying_hysteresis_only_not_the_flux_map_or_front_speed() {
        let sat = sat();
        let mk = |d_th: f64| {
            ok(evaluate_tt_wf(&args_with(|a| {
                a.tw = twet_val() + 2.5;
                a.h_node = sat.hf + 2.0 * sat.hfg; // dry availability
                a.state = st(0.6, true);
                a.params = Some(TtWfParamsPartial {
                    front_energy_factor: None,
                    rewet_hysteresis_offset_k: Some(d_th),
                });
            })))
        };
        let narrow = mk(0.0); // ΔT_h = 0: 2.5 K above T_wet ⇒ clear
        let wide = mk(5.0); // ΔT_h = 5: inside the band ⇒ retain
        assert_eq!(narrow.proposed_state, st(0.0, false));
        assert_eq!(wide.proposed_state, st(0.6, true));
        // ΔT_h does NOT touch fluxes or rates
        assert_eq!(wide.q_bar, narrow.q_bar);
        assert_eq!(wide.r_energy, narrow.r_energy);
        assert_eq!(wide.r_front, narrow.r_front);
    }

    #[test]
    fn the_public_parameter_type_carries_exactly_the_two_physical_knobs() {
        // Exhaustive destructuring: adding a field to either type breaks this.
        let TtWfParams {
            front_energy_factor,
            rewet_hysteresis_offset_k,
        } = TTWF_DEFAULT_PARAMS;
        assert_eq!((front_energy_factor, rewet_hysteresis_offset_k), (1.0, 2.0));
        let TtWfParamsPartial {
            front_energy_factor: _,
            rewet_hysteresis_offset_k: _,
        } = TtWfParamsPartial::default();
        // TS drops unknown keys (hRelax, blendWidth, maxIterations); in Rust
        // they cannot be expressed on `TtWfParamsPartial` at all.
        let resolved = resolve_tt_wf_params(Some(TtWfParamsPartial {
            front_energy_factor: Some(2.0),
            rewet_hysteresis_offset_k: None,
        }));
        assert_eq!(
            resolved,
            TtWfParams {
                front_energy_factor: 2.0,
                rewet_hysteresis_offset_k: 2.0
            }
        );
        assert_eq!(resolve_tt_wf_params(None), TTWF_DEFAULT_PARAMS);
        assert_eq!(
            resolve_tt_wf_params(Some(TtWfParamsPartial::default())),
            TTWF_DEFAULT_PARAMS
        );
    }
}

/* =============================================================================
 * Diagnostics mapping + Phase-2 h-map integration
 * ============================================================================= */
mod diagnostics_and_phase_2_h_map_integration {
    use super::*;

    fn record(out: TtWfOutcome) {
        record_tt_wf_evaluation(&tt_wf_evaluation_summary(&out));
    }

    #[test]
    fn record_tt_wf_evaluation_maps_result_flags_onto_the_counters() {
        let sat = sat();
        reset_solver_diagnostics();
        // invalid input
        record(evaluate_tt_wf(&args_with(|a| a.tw = -1.0)));
        // limiter activations (front actually advances)
        record(evaluate_tt_wf(&args_with(|a| {
            a.tw = 28.0;
            a.h_node = sat.hf + 0.05 * sat.hfg;
            a.segment_length = 0.01;
            a.dt = 0.5;
        }))); // energy
        record(evaluate_tt_wf(&args_with(|a| {
            a.tw = 28.0;
            a.h_node = sat.hf + 0.9 * sat.hfg;
            a.dt = 0.5;
        }))); // supply
        // fWet clamp (huge dt; this evaluation is ALSO supply-limited)
        record(evaluate_tt_wf(&args_with(|a| {
            a.tw = 26.0;
            a.h_node = sat.hf + 0.9 * sat.hfg;
            a.dt = 1e12;
        })));
        let d = get_solver_diagnostics().tt_wf;
        assert_eq!(d.invalid_input_count, 1);
        assert_eq!(d.energy_limiter_count, 1);
        assert_eq!(d.supply_limiter_count, 2);
        assert_eq!(d.f_wet_clamp_count, 1);
        // snapshot isolation + reset
        // (TS mutates a returned snapshot and checks it is detached; a Rust
        // snapshot is an owned copy by construction.)
        let mut snap = get_solver_diagnostics();
        snap.tt_wf.invalid_input_count = 999;
        assert_eq!(snap.tt_wf.invalid_input_count, 999);
        assert_eq!(get_solver_diagnostics().tt_wf.invalid_input_count, 1);
        reset_solver_diagnostics();
        assert_eq!(get_solver_diagnostics().tt_wf, TtWfDiagnostics::default());
    }

    /// Conductor `conv-ttwf` (A → WALL, ttWf, D, axialPosition 0.5,
    /// segmentLength 1) in a hand-built context over the RECORDED LH2
    /// properties (`support::recorded`), accepted state {fWet 0.3, latched},
    /// wall 385·T (0.5 kg/m), P = 2 bar, nodeT = Tsat, hNode = hf + 0.5·hfg,
    /// mdots = [0.01], solidT WALL = 40.
    fn conv_ttwf_fixture(
        with_shared_state: bool,
    ) -> (
        CorrelationConductor,
        CorrelationCtx,
        CorrelationState,
        TtWfState,
    ) {
        use support::corr::{ctx_ab, recorded, state, with_solid};
        let cond = CorrelationConductor::new("conv-ttwf", "A", "WALL", 0.1).with_correlation(
            ConvectionCorrelation {
                axial_position: Some(0.5),
                segment_length: Some(1.0),
                ..ConvectionCorrelation::named(CorrelationModel::TtWf, D)
            },
        );
        let accepted = st(0.3, true);
        let mut ctx = ctx_ab(recorded("paraH2"), true);
        if with_shared_state {
            ctx.tt_wf = Some(TtWfSharedState {
                state: [("conv-ttwf".to_string(), accepted)].into(),
                axial_position: [("conv-ttwf".to_string(), 0.5)].into(),
                wall: [(
                    "conv-ttwf".to_string(),
                    TtWfWall::constant_cp(WALL_M_PER_L, WALL_CP),
                )]
                .into(),
                last_snapshot: Default::default(),
            });
        }
        let s = sat();
        let state = with_solid(
            state("A", 2e5, tsat(), Some(s.hf + 0.5 * s.hfg), &[0.01]),
            "WALL",
            40.0,
        );
        (cond, ctx, state, accepted)
    }

    #[test]
    fn a_tt_wf_conductor_in_evaluate_convection_h_evaluates_the_integrated_closure_never_silent_d_h()
     {
        reset_solver_diagnostics();
        let (cond, ctx, state, accepted) = conv_ttwf_fixture(true);
        let h = evaluate_convection_h(&cond, &ctx, &state, None, None).unwrap();
        // Independent expectation: the pure evaluator at the same local state.
        // G from the documented convention ½·Σ|mdot|/flowArea; L = z − z_qf = 0
        // (the conductor's own accepted latch is set, so it IS the quench
        // front; the evaluator floors L at 0.05 m internally); dt = 0
        // (flux-only).
        let g_exp = (0.5 * 0.01) / (std::f64::consts::FRAC_PI_4 * D * D);
        let expected = ok(evaluate_tt_wf(&args_with(|a| {
            a.tw = 40.0;
            a.g = g_exp;
            a.l = 0.0;
            a.re_lin = (g_exp * D) / sat().muf;
            a.segment_length = 1.0;
            a.dt = 0.0;
            a.state = accepted;
        })));
        // The pure evaluator here uses the 10-digit TABULATED vapor lookup
        // (`support::lh2`, linear interpolation); the correlation path uses the
        // recorded exact CoolProp values, so the two agree to the table's
        // interpolation error rather than bit-for-bit (the TS test is `toBe`).
        // The bit-level agreement with the TypeScript h is asserted against the
        // recorded TS number below (and in tests/correlations_golden.rs).
        assert!(
            (h - expected.h_eff).abs() / expected.h_eff < 1e-5, // measured 4.5e-6
            "{h} vs {}",
            expected.h_eff
        );
        let ts = support::recorded::Golden::case("paraH2.ttWf.plumbing");
        assert!((h - support::recorded::num(&ts["h"])).abs() / h < 1e-12);
        assert_ne!(h, FALLBACK_H_FLOOR);
        // The Phase-1 guard counter stays at zero forever after integration.
        assert_eq!(get_solver_diagnostics().tt_wf.not_integrated_count, 0);
        // …and the frozen accepted state was not mutated by the h-map evaluation.
        assert_eq!(ctx.tt_wf.as_ref().unwrap().state["conv-ttwf"], accepted);
        reset_solver_diagnostics();
    }

    #[test]
    fn a_tt_wf_conductor_without_shared_state_takes_the_counted_loud_fallback() {
        reset_solver_diagnostics();
        let (cond, ctx, state, _) = conv_ttwf_fixture(false);
        let h = evaluate_convection_h(&cond, &ctx, &state, None, None).unwrap();
        assert_eq!(h, FALLBACK_H_FLOOR);
        let d = get_solver_diagnostics().tt_wf;
        assert_eq!(d.invalid_input_count, 1);
        assert_eq!(d.not_integrated_count, 0);
        reset_solver_diagnostics();
    }
}

/* =============================================================================
 * Schema validation (validate)
 * ============================================================================= */
mod tt_wf_schema_validation {
    use super::D;
    use openflume_core::config::decode_network_config;
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    /// ttwfConfig(corr, mode): realFluid ParaHydrogen, boundary IN + internal
    /// A (2 bar, 23 K, V = 1e-3), solid W (50 K, mass 0.5, cp 385), pipe p1
    /// IN → A, convection conductor c1 A → W with a ttWf correlation.
    fn ttwf_config(corr: Value, transient: bool) -> Value {
        let settings = if transient {
            json!({ "mode": "transient", "dt": 0.01, "endTime": 0.02, "tolerance": 1e-8, "maxIterations": 50 })
        } else {
            json!({ "mode": "steady", "tolerance": 1e-8, "maxIterations": 50 })
        };
        let mut correlation = json!({ "model": "ttWf", "diameter": D });
        for (k, v) in corr.as_object().unwrap() {
            correlation[k] = v.clone();
        }
        json!({
            "meta": { "name": "ttwf-validate", "version": 2 },
            "settings": settings,
            "fluid": { "model": "realFluid", "params": { "fluidName": "ParaHydrogen" } },
            "nodes": [
                { "id": "IN", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 23 },
                { "id": "A", "type": "internal", "x": 1, "y": 0, "pressure": 2e5, "temperature": 23, "volume": 1e-3 },
            ],
            "solidNodes": [
                { "id": "W", "type": "solid", "x": 1, "y": 1, "temperature": 50, "mass": 0.5, "cp": 385 },
            ],
            "branches": [
                { "id": "p1", "from": "IN", "to": "A",
                  "component": { "type": "pipe", "length": 1, "diameter": D, "roughness": 1e-5 } },
            ],
            "conductors": [
                { "id": "c1", "from": "A", "to": "W",
                  "type": { "kind": "convection", "area": 0.32, "correlation": correlation } },
            ],
        })
    }

    fn validate(config: &Value) -> Vec<String> {
        validate_network(&decode_network_config(config).unwrap())
    }

    fn joined(config: &Value) -> String {
        validate(config).join("\n")
    }

    /// withDerivedGeometry fills missing axialPosition / segmentLength from
    /// pipe lengths when the pipe graph is a unique simple path — as the
    /// IN→A graph is.  Branch the graph at A so the derivation cannot apply.
    fn non_derivable(corr: Value) -> Value {
        let mut cfg = ttwf_config(corr, true);
        let nodes = cfg["nodes"].as_array_mut().unwrap();
        nodes.push(json!({ "id": "B", "type": "internal", "x": 2, "y": 0, "pressure": 2e5, "temperature": 23, "volume": 1e-3 }));
        nodes.push(json!({ "id": "C", "type": "internal", "x": 1, "y": 1, "pressure": 2e5, "temperature": 23, "volume": 1e-3 }));
        let branches = cfg["branches"].as_array_mut().unwrap();
        for (id, to) in [("p2", "B"), ("p3", "C")] {
            branches.push(json!({ "id": id, "from": "A", "to": to,
                "component": { "type": "pipe", "length": 1, "diameter": D, "roughness": 1e-5 } }));
        }
        cfg
    }

    #[test]
    fn accepts_a_well_formed_tt_wf_conductor_params_optional() {
        assert_eq!(
            validate(&ttwf_config(
                json!({ "axialPosition": 0.5, "segmentLength": 1 }),
                true
            )),
            Vec::<String>::new()
        );
        assert_eq!(
            validate(&ttwf_config(
                json!({ "axialPosition": 0.5, "segmentLength": 1,
                        "frontEnergyFactor": 0.5, "rewetHysteresisOffsetK": 3 }),
                true
            )),
            Vec::<String>::new()
        );
    }

    #[test]
    fn requires_axial_position_segment_length_and_transient_mode() {
        assert!(joined(&non_derivable(json!({ "segmentLength": 1 }))).contains("axialPosition"));
        assert!(joined(&non_derivable(json!({ "axialPosition": 0.5 }))).contains("segmentLength"));
        assert!(
            joined(&ttwf_config(
                json!({ "axialPosition": 0.5, "segmentLength": -1 }),
                true
            ))
            .contains("segmentLength")
        );
        let steady = joined(&ttwf_config(
            json!({ "axialPosition": 0.5, "segmentLength": 1 }),
            false,
        ));
        assert!(steady.contains("transient"), "{steady}");
    }

    #[test]
    fn enforces_the_pre_registered_physical_bounds() {
        let with = |k: &str, v: f64| {
            ttwf_config(
                json!({ "axialPosition": 0.5, "segmentLength": 1, k: v }),
                true,
            )
        };
        assert!(joined(&with("frontEnergyFactor", 0.1)).contains("frontEnergyFactor"));
        assert!(joined(&with("frontEnergyFactor", 5.0)).contains("frontEnergyFactor"));
        assert!(joined(&with("rewetHysteresisOffsetK", -1.0)).contains("rewetHysteresisOffsetK"));
        assert!(joined(&with("rewetHysteresisOffsetK", 6.0)).contains("rewetHysteresisOffsetK"));
        // bounds are inclusive at the edges
        for (q, k) in [(0.25, 0.0), (4.0, 5.0)] {
            let cfg = ttwf_config(
                json!({ "axialPosition": 0.5, "segmentLength": 1,
                        "frontEnergyFactor": q, "rewetHysteresisOffsetK": k }),
                true,
            );
            assert_eq!(validate(&cfg), Vec::<String>::new());
        }
    }

    #[test]
    fn requires_a_solid_wall_endpoint_with_thermal_mass_ambient_rejected() {
        let mut cfg = ttwf_config(json!({ "axialPosition": 0.5, "segmentLength": 1 }), true);
        cfg["solidNodes"] = json!([
            { "id": "W", "type": "ambient", "x": 1, "y": 1, "temperature": 50 }
        ]);
        assert!(joined(&cfg).contains("wall endpoint"));
    }

    #[test]
    fn requires_real_fluid_species_models_are_structurally_excluded() {
        let mut cfg = ttwf_config(json!({ "axialPosition": 0.5, "segmentLength": 1 }), true);
        cfg["fluid"] = json!({ "model": "incompressible", "preset": "water" });
        assert!(joined(&cfg).contains("realFluid"));
    }
}
