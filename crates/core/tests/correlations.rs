//! Port of `src/core/__tests__/correlations.test.ts` (scientific tier).
//!
//! Convection correlations against real-fluid properties: the thermal
//! conductivity spot checks, the Dittus–Boelter and Miropolskii hand
//! calculations, the custom-expression ≡ Dittus–Boelter equivalence, the
//! single-phase fallback, the constant-h regression and the mini chilldown.
//!
//! How the real-fluid dependence is handled until the `openflume-heos`
//! adapter (`RealFluid`) is wired in:
//!
//!  * every evaluation-level case runs against a `RealFluidApi` that REPLAYS
//!    the property calls recorded from the TypeScript `RealFluid` (CoolProp)
//!    (`support::recorded`, `golden/gen_correlation_cases.ts`), so the
//!    correlation logic is verified now;
//!  * the same scenario function also runs against the LIVE model in a
//!    `#[ignore = "pending: heos adapter"]` twin (`support::corr::live`);
//!  * cases that solve a network (`solve_steady` / `solve_transient`) are
//!    `#[ignore]`d stubs naming the TS case (`pending: solver` / `transient`).

mod support;

use openflume_core::components::SharedFluid;
use openflume_core::correlations::{
    ConvectionCorrelation, CorrelationConductor, FALLBACK_H_FLOOR, H_RELAX,
    dittus_boelter_h_default, evaluate_convection_h,
};
use openflume_core::schema::CorrelationModel as M;
use support::corr::{cond, ctx_ab, flow_area, live, named, recorded, rel, state};

const DB_EXPR: &str = "0.023 * (G * D / mu)^0.8 * (cp * mu / k)^0.4 * k / D";

fn eval(
    c: &CorrelationConductor,
    fluid: &SharedFluid,
    p: f64,
    t: f64,
    h: Option<f64>,
    mdots: &[f64],
) -> f64 {
    evaluate_convection_h(
        c,
        &ctx_ab(fluid.clone(), true),
        &state("A", p, t, h, mdots),
        None,
        None,
    )
    .unwrap()
}

/// Dittus–Boelter hand calculation from the fluid's own `(P, h)` state — the
/// test's independent re-derivation (Re/Pr/Nu blend written out).
fn db_hand_calc(fluid: &SharedFluid, p: f64, h_node: f64, gnode: f64, d: f64) -> f64 {
    let ph = fluid.state_ph(p, h_node).unwrap();
    let (mu, k, cp) = (ph.mu, ph.k.unwrap(), ph.cp.unwrap());
    let re = (gnode * d) / mu;
    let pr = (cp * mu) / k;
    let nu_turb = 0.023 * re.powf(0.8) * pr.powf(0.4);
    let nu = if re < 2000.0 {
        3.66
    } else if re >= 4000.0 {
        nu_turb
    } else {
        let t = (re - 2000.0) / 2000.0;
        3.66 * (1.0 - t) + nu_turb * t
    };
    (nu * k) / d
}

/* =============================================================================
 * 1. Thermal-conductivity spot check
 * ============================================================================= */
mod thermal_conductivity_spot_check {
    use super::*;

    fn k_at(fluid: &SharedFluid, p: f64, t: f64) -> f64 {
        let h = fluid.enthalpy_pt(p, t).unwrap();
        fluid.state_ph(p, h).unwrap().k.expect("k defined")
    }

    #[test]
    #[ignore = "pending: heos adapter"]
    fn n2_gas_k_about_0_0259_w_mk_at_300_k_1_atm_within_3_percent() {
        let k = k_at(&live("Nitrogen"), 101325.0, 300.0);
        assert!((k - 0.0259).abs() / 0.0259 < 0.03, "k = {k}");
    }

    #[test]
    #[ignore = "pending: heos adapter"]
    fn water_liquid_k_about_0_61_w_mk_at_300_k_1_atm_within_3_percent() {
        let k = k_at(&live("Water"), 101325.0, 300.0);
        assert!((k - 0.61).abs() / 0.61 < 0.03, "k = {k}");
    }

    /// The recorded CoolProp state (the TS run) sits inside the same bands —
    /// guards the recording itself.
    #[test]
    fn recorded_water_state_is_inside_the_published_band() {
        let k = k_at(&recorded("water"), 1e5, 300.0);
        assert!((k - 0.61).abs() / 0.61 < 0.03, "k = {k}");
    }
}

/* =============================================================================
 * 2. Dittus–Boelter hand-calc
 * ============================================================================= */
mod dittus_boelter_correlation {
    use super::*;

    /// Evaluation-level analogue of the steady-solve case: the dispatcher's h
    /// at a node state equals the hand calculation within 1 % (here exact to
    /// 1e-12 — same properties, same algebra).
    fn matches_hand_calc(fluid: SharedFluid, p: f64, t: f64, d: f64, mdot: f64) {
        let a = flow_area(d);
        let h_node = fluid.enthalpy_pt(p, t).unwrap();
        let c = cond(
            ConvectionCorrelation {
                flow_area: Some(a),
                ..named(M::DittusBoelter, d)
            },
            0.01,
        );
        // G = ½·Σ|ṁ| over the node's branches / flow area
        let h = eval(&c, &fluid, p, t, Some(h_node), &[mdot]);
        let g = 0.5 * mdot.abs() / a;
        let h_calc = db_hand_calc(&fluid, p, h_node, g, d);
        assert!(rel(h, h_calc) < 1e-12, "{h} vs {h_calc}");
    }

    #[test]
    fn water_pipe_h_matches_the_hand_calc_recorded_properties() {
        // recorded: P = 2e5, T = 350, D = 0.03, mdot ∈ {0.5, 5, 50}
        for m in [0.5, 5.0, 50.0] {
            matches_hand_calc(recorded("water"), 2e5, 350.0, 0.03, m);
        }
    }

    #[test]
    #[ignore = "pending: heos adapter"]
    fn water_pipe_h_matches_the_hand_calc_live() {
        for m in [0.5, 5.0, 50.0] {
            matches_hand_calc(live("Water"), 2e5, 350.0, 0.03, m);
        }
    }

    #[test]
    fn the_blend_below_re_4000_is_continuous_and_laminar_below_2000() {
        // pure algebra (no fluid): Nu = 3.66 for Re < 2000, blend to turbulent at 4000
        let (d, mu, k, cp) = (0.03, 1e-3, 0.6, 4180.0);
        let h_at = |re: f64| dittus_boelter_h_default(re * mu / d, d, mu, k, cp);
        assert_eq!(h_at(1000.0), 3.66 * k / d);
        let below = h_at(4000.0 - 1e-9);
        let at = h_at(4000.0);
        assert!(rel(below, at) < 1e-9);
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn steady_water_pipe_reported_h_matches_hand_calc_within_1_percent_q_consistent() {
        // TS: realFluid Water, flowSource 0.5 kg/s → mid → pipe (L 2, D 0.03) →
        // out, wall solid with 5 kW heat input, conv1 mid → wall DB (D, flowArea).
        // converged; |h_reported − h_calc|/h_calc < 1 %; |Q − h·A·ΔT| ≈ 0 (9 d.p.).
        unimplemented!("re-enable when `solver` lands");
    }
}

/* =============================================================================
 * 2b. Custom model: a user-written Dittus–Boelter expression must agree with
 *     the built-in correlation on the same real-fluid state.
 * ============================================================================= */
mod custom_correlation_model_dittus_boelter_equivalence {
    use super::*;

    fn unit_level(fluid: SharedFluid) {
        let (p, t, d) = (2e5, 350.0, 0.03);
        let a = flow_area(d);
        let h_node = fluid.enthalpy_pt(p, t).unwrap();
        let builtin = cond(
            ConvectionCorrelation {
                flow_area: Some(a),
                ..named(M::DittusBoelter, d)
            },
            0.01,
        );
        let custom = cond(
            ConvectionCorrelation {
                diameter: Some(d),
                flow_area: Some(a),
                ..ConvectionCorrelation::custom(DB_EXPR)
            },
            0.01,
        );
        // Fully turbulent flow only: the built-in dittusBoelter blends to
        // laminar Nu = 3.66 below Re = 4000; the custom expression under test
        // is the pure TURBULENT form, so agreement is asserted where that form
        // is the active branch.
        for mdot in [0.5, 5.0, 50.0] {
            let hb = eval(&builtin, &fluid, p, t, Some(h_node), &[mdot]);
            let hc = eval(&custom, &fluid, p, t, Some(h_node), &[mdot]);
            // Same property access + same arithmetic up to association order.
            assert!(rel(hc, hb) < 1e-9, "mdot {mdot}: {hc} vs {hb}");
        }
    }

    #[test]
    fn unit_level_custom_expression_matches_builtin_dittus_boelter_across_flow_rates() {
        unit_level(recorded("water"));
    }

    #[test]
    #[ignore = "pending: heos adapter"]
    fn unit_level_custom_expression_matches_builtin_dittus_boelter_live() {
        unit_level(live("Water"));
    }

    #[test]
    #[ignore = "pending: validate + solver port"]
    fn solve_level_reported_h_matches_the_builtin_dittus_boelter_solve_closely() {
        // TS: the §2 network solved twice (builtin vs custom DB_EXPR):
        // validate_network(custom) == [], both converge, h and heat rate agree
        // to 1e-9 relative.
        unimplemented!("re-enable when `validate` and `solver` land");
    }
}

/* =============================================================================
 * 3. Miropolskii hand-calc
 * ============================================================================= */
mod miropolskii_correlation {
    use super::*;

    const P: f64 = 101325.0;
    const D: f64 = 0.05;

    fn hand_calc_h(fluid: &SharedFluid, mdot: f64, quality: f64) -> f64 {
        let sat = fluid.as_real().unwrap().saturation_properties(P).unwrap();
        let a = flow_area(D);
        let x = quality.clamp(0.01, 0.99);
        let g = (0.5 * (mdot.abs() + mdot.abs())) / a;
        let re_g = (g * D) / sat.mug;
        let pr_g = (sat.cpg * sat.mug) / sat.kg;
        let y = 1.0 - 0.1 * (sat.rhof / sat.rhog - 1.0).powf(0.4) * (1.0 - x).powf(0.4);
        let nu =
            0.023 * (re_g * (x + (sat.rhog / sat.rhof) * (1.0 - x))).powf(0.8) * pr_g.powf(0.4) * y;
        (nu * sat.kg) / D
    }

    fn miro_h(fluid: &SharedFluid, mdot: f64, quality: f64) -> f64 {
        let sat = fluid.as_real().unwrap().saturation_properties(P).unwrap();
        let h_node = sat.hf + quality * (sat.hg - sat.hf);
        let mut ctx = ctx_ab(fluid.clone(), true);
        ctx.branches = vec![
            openflume_core::correlations::CorrelationBranch::new("b1", "in", "A"),
            openflume_core::correlations::CorrelationBranch::new("b2", "A", "out"),
        ];
        let c = cond(
            ConvectionCorrelation {
                flow_area: Some(flow_area(D)),
                ..named(M::Miropolskii, D)
            },
            0.01,
        );
        evaluate_convection_h(
            &c,
            &ctx,
            &state("A", P, sat.tsat, Some(h_node), &[mdot, mdot]),
            None,
            None,
        )
        .unwrap()
    }

    #[test]
    fn two_phase_node_h_matches_hand_calc_recorded_properties() {
        let f = recorded("nitrogen");
        // mdot 0.2, x = 0.5 (floor does not bind: h ≈ 43 > 5)
        let h = miro_h(&f, 0.2, 0.5);
        assert!(rel(h, hand_calc_h(&f, 0.2, 0.5)) < 1e-12);
    }

    #[test]
    #[ignore = "pending: heos adapter"]
    fn two_phase_node_h_matches_hand_calc_live() {
        let f = live("Nitrogen");
        let h = miro_h(&f, 0.2, 0.5);
        assert!(rel(h, hand_calc_h(&f, 0.2, 0.5)) < 1e-12);
    }

    #[test]
    fn h_increases_with_mass_flux_recorded_properties() {
        let f = recorded("nitrogen");
        assert!(miro_h(&f, 0.4, 0.5) > miro_h(&f, 0.2, 0.5));
    }

    #[test]
    #[ignore = "pending: heos adapter"]
    fn h_increases_with_mass_flux_live() {
        let f = live("Nitrogen");
        assert!(miro_h(&f, 0.4, 0.5) > miro_h(&f, 0.1, 0.5));
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn two_phase_solve_reported_h_matches_hand_calc_within_1_percent_and_h_increases_with_mass_flux()
     {
        // TS: Nitrogen, 3-node quality-0.5 network with two flowSources
        // (mdot) and solid wall 100 K; conv1 mid → wall miropolskii; reported
        // h vs hand calc at the solved quality < 1 %; h(0.4) > h(0.1).
        unimplemented!("re-enable when `solver` lands");
    }
}

/* =============================================================================
 * 4. Single-phase fallback (miropolskii on single-phase node)
 * ============================================================================= */
mod miropolskii_single_phase_fallback {
    use super::*;

    fn falls_back(fluid: SharedFluid, p: f64, t: f64, d: f64, mdot: f64) {
        let a = flow_area(d);
        let h_node = fluid.enthalpy_pt(p, t).unwrap();
        let c = cond(
            ConvectionCorrelation {
                flow_area: Some(a),
                ..named(M::Miropolskii, d)
            },
            0.01,
        );
        let h = eval(&c, &fluid, p, t, Some(h_node), &[mdot]);
        let g = 0.5 * mdot.abs() / a;
        let h_calc = db_hand_calc(&fluid, p, h_node, g, d);
        assert!(rel(h, h_calc) < 1e-12, "{h} vs {h_calc}");
    }

    #[test]
    fn falls_back_to_db_consistent_h_on_a_subcooled_liquid_node_recorded_properties() {
        falls_back(recorded("nitrogen"), 5e5, 80.0, 0.03, 0.5);
    }

    #[test]
    #[ignore = "pending: heos adapter"]
    fn falls_back_to_db_consistent_h_on_a_subcooled_liquid_node_live() {
        falls_back(live("Water"), 2e5, 350.0, 0.03, 0.5);
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn solve_level_liquid_phase_node_h_matches_hand_calc_within_1_percent() {
        // TS: Water at 2e5 Pa / 350 K, flowSource 0.5 → mid → pipe → out,
        // wall 400 K, conv1 miropolskii; mid phase is "liquid"; reported h
        // within 1 % of the Dittus–Boelter hand calc.
        unimplemented!("re-enable when `solver` lands");
    }
}

/* =============================================================================
 * 5. Regression: constant-h conductor must be bit-identical to pre-change
 * ============================================================================= */
mod constant_h_regression {
    use super::*;

    #[test]
    fn a_conductor_without_a_correlation_returns_the_literal_h_unrelaxed_and_unclamped() {
        let f: SharedFluid =
            std::sync::Arc::new(openflume_core::fluids::IncompressibleLiquid::water());
        let c = CorrelationConductor::new("conv1", "A", "WALL", 0.01).with_h(100.0);
        assert_eq!(
            evaluate_convection_h(
                &c,
                &ctx_ab(f.clone(), false),
                &state("A", 1e5, 300.0, None, &[0.0]),
                Some(50.0),
                None
            )
            .unwrap(),
            100.0
        );
        // no h, no correlation → FALLBACK_H_FLOOR
        let c = CorrelationConductor::new("conv1", "A", "WALL", 0.01);
        assert_eq!(
            evaluate_convection_h(
                &c,
                &ctx_ab(f, false),
                &state("A", 1e5, 300.0, None, &[0.0]),
                None,
                None
            )
            .unwrap(),
            FALLBACK_H_FLOOR
        );
    }

    #[test]
    fn numerics_constants_keep_their_published_values() {
        assert_eq!(H_RELAX, 0.5);
        assert_eq!(FALLBACK_H_FLOOR, 5.0);
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn constant_h_steady_solve_reproduces_the_series_resistance_to_1e_12() {
        // TS: ambient 400 K –k=10, A=0.01, L=0.1– solid, conv h=100 → fluid
        // boundary 300 K (incompressible water); |Q − expected|/expected < 1e-12,
        // conv1 heatTransferCoeff === 100.
        unimplemented!("re-enable when `solver` lands");
    }
}

/* =============================================================================
 * 6. Mini-chilldown sanity
 * ============================================================================= */
mod mini_chilldown_sanity {
    #[test]
    #[ignore = "pending: transient port + heos adapter"]
    fn three_segment_cold_two_phase_flow_chills_warm_walls_h_varies_no_nan() {
        // TS: Nitrogen, 3 segments (D 0.025/0.02/0.015, wall mass 0.05 kg cp 800,
        // conv miropolskii), mdot 0.1, dt 0.01 s to 2 s: converged; wall
        // temperatures finite and non-increasing; final-step h range > 0.
        unimplemented!("re-enable when `transient` lands");
    }
}
