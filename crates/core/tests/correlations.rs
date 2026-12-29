//! Convection correlations (scientific tier).
//!
//! Convection correlations against real-fluid properties: the thermal
//! conductivity spot checks, the Dittus–Boelter and Miropolskii hand
//! calculations, the custom-expression ≡ Dittus–Boelter equivalence, the
//! single-phase fallback, the constant-h regression and the mini chilldown.
//!
//! How the real-fluid dependence is handled until the `openflume-heos`
//! adapter (`RealFluid`) is wired in:
//!
//!  * every evaluation-level case runs against a `FluidModel` that REPLAYS
//!    the property calls recorded from the TypeScript `RealFluid` (CoolProp)
//!    (`support::recorded`, `golden/gen_correlation_cases.ts`), so the
//!    correlation logic is verified now;
//!  * the same scenario function also runs against the LIVE model in a
//!    twin on the live model (`support::corr::live`);
//!  * cases that solve a network run `solve_steady` / `solve_transient` on the
//!    live real fluid.

use openflume_core::math::DetMath;

mod support;

use openflume_core::components::SharedFluid;
use openflume_core::correlations::{
    ConvectionCorrelation, CorrelationConductor, FALLBACK_H_FLOOR, H_RELAX,
    dittus_boelter_h_default, evaluate_convection_h,
};
use openflume_core::fluids::FluidModelExt;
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
    let nu_turb = 0.023 * re.dpowf(0.8) * pr.dpowf(0.4);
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

/// Water wall-heated pipe: flowSource 0.5 kg/s → mid → pipe (L 2, D 0.03) →
/// out, wall solid with 5 kW heat input, `conv1` mid → wall.
fn water_pipe_config(
    d: f64,
    correlation: serde_json::Value,
    fluid_name: &str,
    t: f64,
) -> serde_json::Value {
    use serde_json::json;
    json!({
        "meta": { "name": "db-test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "realFluid", "params": { "fluidName": fluid_name } },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": t },
            { "id": "mid", "type": "internal", "x": 1, "y": 0, "pressure": 2e5, "temperature": t },
            { "id": "out", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": t }
        ],
        "branches": [
            { "id": "b1", "from": "in", "to": "mid", "component": { "type": "flowSource", "massFlow": 0.5 } },
            { "id": "b2", "from": "mid", "to": "out", "component": { "type": "pipe", "length": 2, "diameter": d, "roughness": 1e-5 } }
        ],
        "solidNodes": [{ "id": "wall", "type": "solid", "x": 1, "y": 1, "temperature": 400, "heatInput": 5000 }],
        "conductors": [{ "id": "conv1", "from": "mid", "to": "wall",
            "type": { "kind": "convection", "area": 0.01, "correlation": correlation } }]
    })
}

fn solve_ok(doc: serde_json::Value) -> openflume_core::schema::SteadyResult {
    let c = support::solve::cfg(doc);
    assert_eq!(
        openflume_core::validate::validate_network(&c),
        Vec::<String>::new()
    );
    let r = support::solve::steady(&c);
    assert!(r.converged);
    r
}

fn conv_h(r: &openflume_core::schema::SteadyResult) -> f64 {
    r.conductors.as_ref().unwrap()["conv1"]
        .heat_transfer_coeff
        .unwrap()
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
    fn n2_gas_k_about_0_0259_w_mk_at_300_k_1_atm_within_3_percent() {
        let k = k_at(&live("Nitrogen"), 101325.0, 300.0);
        assert!((k - 0.0259).abs() / 0.0259 < 0.03, "k = {k}");
    }

    #[test]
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
    fn steady_water_pipe_reported_h_matches_hand_calc_within_1_percent_q_consistent() {
        let d = 0.03;
        let a_flow = flow_area(d);
        let res = solve_ok(water_pipe_config(
            d,
            serde_json::json!({ "model": "dittusBoelter", "diameter": d, "flowArea": a_flow }),
            "Water",
            350.0,
        ));
        let fluid = live("Water");
        let (p_mid, t_mid) = (res.nodes["mid"].pressure, res.nodes["mid"].temperature);
        let h_node = fluid.enthalpy_pt(p_mid, t_mid).unwrap();
        let g = (0.5 * (0.5_f64.abs() + res.branches["b2"].mdot.abs())) / a_flow;
        let h_calc = db_hand_calc(&fluid, p_mid, h_node, g, d);
        let h_reported = conv_h(&res);
        assert!((h_reported - h_calc).abs() / h_calc < 0.01);
        let q = res.conductors.as_ref().unwrap()["conv1"].heat_rate;
        let d_t =
            res.nodes["mid"].temperature - res.solid_nodes.as_ref().unwrap()["wall"].temperature;
        assert!((q - h_reported * 0.01 * d_t).abs() < 0.5e-9);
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
    fn unit_level_custom_expression_matches_builtin_dittus_boelter_live() {
        unit_level(live("Water"));
    }

    #[test]
    fn solve_level_reported_h_matches_the_builtin_dittus_boelter_solve_closely() {
        use serde_json::json;
        let d = 0.03;
        let a_flow = flow_area(d);
        let builtin = solve_ok(water_pipe_config(
            d,
            json!({ "model": "dittusBoelter", "diameter": d, "flowArea": a_flow }),
            "Water",
            350.0,
        ));
        let custom = solve_ok(water_pipe_config(
            d,
            json!({ "model": "custom", "expression": DB_EXPR, "diameter": d, "flowArea": a_flow }),
            "Water",
            350.0,
        ));
        let (hb, hc) = (conv_h(&builtin), conv_h(&custom));
        assert!((hc - hb).abs() / hb < 1e-9);
        let qb = builtin.conductors.as_ref().unwrap()["conv1"].heat_rate;
        let qc = custom.conductors.as_ref().unwrap()["conv1"].heat_rate;
        assert!((qc - qb).abs() / qb.abs() < 1e-9);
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
        let sat = fluid.saturation(P).unwrap();
        let a = flow_area(D);
        let x = quality.clamp(0.01, 0.99);
        let g = (0.5 * (mdot.abs() + mdot.abs())) / a;
        let re_g = (g * D) / sat.mug;
        let pr_g = (sat.cpg * sat.mug) / sat.kg;
        let y = 1.0 - 0.1 * (sat.rhof / sat.rhog - 1.0).dpowf(0.4) * (1.0 - x).dpowf(0.4);
        let nu = 0.023
            * (re_g * (x + (sat.rhog / sat.rhof) * (1.0 - x))).dpowf(0.8)
            * pr_g.dpowf(0.4)
            * y;
        (nu * sat.kg) / D
    }

    fn miro_h(fluid: &SharedFluid, mdot: f64, quality: f64) -> f64 {
        let sat = fluid.saturation(P).unwrap();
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
    fn h_increases_with_mass_flux_live() {
        let f = live("Nitrogen");
        assert!(miro_h(&f, 0.4, 0.5) > miro_h(&f, 0.1, 0.5));
    }

    #[test]
    fn two_phase_solve_reported_h_matches_hand_calc_within_1_percent_and_h_increases_with_mass_flux()
     {
        use serde_json::json;
        let build = |mdot: f64| {
            json!({
                "meta": { "name": "miro-test", "version": 2 },
                "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 500, "relaxation": 0.5 },
                "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
                "nodes": [
                    { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": P, "quality": 0.5 },
                    { "id": "mid", "type": "internal", "x": 1, "y": 0, "pressure": P, "quality": 0.5 },
                    { "id": "out", "type": "boundary", "x": 2, "y": 0, "pressure": P, "quality": 0.5 }
                ],
                "branches": [
                    { "id": "b1", "from": "in", "to": "mid", "component": { "type": "flowSource", "massFlow": mdot } },
                    { "id": "b2", "from": "mid", "to": "out", "component": { "type": "flowSource", "massFlow": mdot } }
                ],
                "solidNodes": [{ "id": "wall", "type": "solid", "x": 1, "y": 1, "temperature": 100 }],
                "conductors": [{ "id": "conv1", "from": "mid", "to": "wall", "type": { "kind": "convection", "area": 0.01,
                    "correlation": { "model": "miropolskii", "diameter": D, "flowArea": flow_area(D) } } }]
            })
        };
        let f = live("Nitrogen");
        let res = solve_ok(build(0.2));
        let q = res.nodes["mid"].quality.unwrap_or(0.0);
        let h_calc = hand_calc_h(&f, 0.2, q);
        assert!((conv_h(&res) - h_calc).abs() / h_calc < 0.01);
        let low = solve_ok(build(0.1));
        let high = solve_ok(build(0.4));
        assert!(conv_h(&high) > conv_h(&low));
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
    fn falls_back_to_db_consistent_h_on_a_subcooled_liquid_node_live() {
        falls_back(live("Water"), 2e5, 350.0, 0.03, 0.5);
    }

    #[test]
    fn solve_level_liquid_phase_node_h_matches_hand_calc_within_1_percent() {
        use serde_json::json;
        let (p, t, d, mdot) = (2e5, 350.0, 0.03, 0.5);
        let a = flow_area(d);
        let mut doc = water_pipe_config(
            d,
            json!({ "model": "miropolskii", "diameter": d, "flowArea": a }),
            "Water",
            t,
        );
        doc["solidNodes"][0] =
            json!({ "id": "wall", "type": "solid", "x": 1, "y": 1, "temperature": 400 });
        let _ = p;
        let res = solve_ok(doc);
        assert_eq!(res.nodes["mid"].phase.as_deref(), Some("liquid"));
        let fluid = live("Water");
        let (pm, tm) = (res.nodes["mid"].pressure, res.nodes["mid"].temperature);
        let h_node = fluid.enthalpy_pt(pm, tm).unwrap();
        let g = (0.5 * (mdot + res.branches["b2"].mdot.abs())) / a;
        let h_calc = db_hand_calc(&fluid, pm, h_node, g, d);
        assert!((conv_h(&res) - h_calc).abs() / h_calc < 0.01);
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
    fn constant_h_steady_solve_reproduces_the_series_resistance_to_1e_12() {
        use serde_json::json;
        let (h, a, t_amb, t_fluid) = (100.0, 0.01, 400.0, 300.0);
        let res = support::solve::steady(&support::solve::cfg(json!({
            "meta": { "name": "regression", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": t_fluid },
                { "id": "f2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": t_fluid }
            ],
            "solidNodes": [
                { "id": "a1", "type": "ambient", "x": 0, "y": 0, "temperature": t_amb },
                { "id": "s1", "type": "solid", "x": 1, "y": 0, "temperature": 350 }
            ],
            "conductors": [
                { "id": "cond1", "from": "a1", "to": "s1", "type": { "kind": "conduction", "k": 10, "area": a, "length": 0.1 } },
                { "id": "conv1", "from": "s1", "to": "f1", "type": { "kind": "convection", "h": h, "area": a } }
            ],
            "branches": [{ "id": "dummy", "from": "f1", "to": "f2", "component": { "type": "flowSource", "massFlow": 0 } }]
        })));
        assert!(res.converged);
        let expected = (t_amb - t_fluid) / (0.1 / (10.0 * a) + 1.0 / (h * a));
        let actual = res.conductors.as_ref().unwrap()["conv1"].heat_rate;
        assert!((actual - expected).abs() / expected < 1e-12);
        assert_eq!(conv_h(&res), h);
    }
}

/* =============================================================================
 * 6. Mini-chilldown sanity
 * ============================================================================= */
mod mini_chilldown_sanity {
    use super::*;

    #[test]
    fn three_segment_cold_two_phase_flow_chills_warm_walls_h_varies_no_nan() {
        use serde_json::json;
        let (p, mdot) = (101325.0, 0.1);
        // Vary diameter per segment so G and h vary along the line.
        let segs = [
            ("n1", "w1", 0.025_f64),
            ("n2", "w2", 0.02),
            ("n3", "w3", 0.015),
        ];
        let mut nodes = vec![
            json!({ "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": p, "quality": 0.2 }),
        ];
        let mut branches = vec![
            json!({ "id": "b0", "from": "in", "to": "n1", "component": { "type": "flowSource", "massFlow": mdot } }),
        ];
        let (mut solids, mut conductors) = (Vec::new(), Vec::new());
        for (i, (id, wall, d)) in segs.iter().enumerate() {
            nodes.push(json!({ "id": id, "type": "internal", "pressure": p, "quality": 0.2, "volume": 1e-4 }));
            let to = if i == segs.len() - 1 {
                "out"
            } else {
                segs[i + 1].0
            };
            branches.push(json!({ "id": format!("b{}", i + 1), "from": id, "to": to,
                "component": { "type": "pipe", "length": 0.1, "diameter": d, "roughness": 1e-5 } }));
            solids.push(
                json!({ "id": wall, "type": "solid", "temperature": 300, "mass": 0.05, "cp": 800 }),
            );
            conductors.push(json!({ "id": format!("c{}", &id[1..]), "from": id, "to": wall, "type": { "kind": "convection",
                "area": 0.005, "correlation": { "model": "miropolskii", "diameter": d, "flowArea": flow_area(*d) } } }));
        }
        nodes.push(json!({ "id": "out", "type": "boundary", "x": 0, "y": 0, "pressure": p, "quality": 0.2 }));
        let c = support::solve::cfg(json!({
            "meta": { "name": "chilldown", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 2.0, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.5 },
            "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
            "nodes": nodes, "branches": branches, "solidNodes": solids, "conductors": conductors
        }));
        assert_eq!(
            openflume_core::validate::validate_network(&c),
            Vec::<String>::new()
        );
        let res = support::solve::transient(&c);
        assert!(res.converged);
        // No NaN in wall temperatures; walls cool monotonically.
        for (_, wall, _) in segs {
            let temps = &res.solid_nodes.as_ref().unwrap()[wall].temperature;
            assert!(temps.iter().all(|t| t.is_finite()));
            for i in 1..temps.len() {
                assert!(temps[i] <= temps[i - 1] + 1e-6);
            }
        }
        // Effective h varies along the line at the final step.
        let hs: Vec<f64> = segs
            .iter()
            .map(|(id, _, _)| {
                *res.conductors.as_ref().unwrap()[format!("c{}", &id[1..]).as_str()]
                    .heat_transfer_coeff
                    .as_ref()
                    .unwrap()
                    .last()
                    .unwrap()
            })
            .collect();
        let range = hs.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - hs.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(range > 0.0);
    }
}
