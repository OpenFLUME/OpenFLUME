//! Port of `src/ui/tests/cavitatingVenturi.test.ts`: the N₂O cavitating-venturi
//! examples — the emergent six-contraction/diffuser network
//! (`nitrous-oxide-cavitating-venturi`, dome-seeded throat) and the
//! choked-flow-closure steady model (`nitrous-oxide-cavitating-venturi-steady`).
//! The component-level suite of the same TS name is `cavitating_venturi.rs`.
//!
//! The two `describeSlow` blocks (RUN_SLOW=1 in TypeScript) are `#[ignore]`d
//! with the same `slow:` marker.  Tolerances are the TypeScript ones.

use openflume_core::math::DetMath;

mod support;

use std::f64::consts::PI;
use std::sync::OnceLock;

use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use openflume_core::schema::NetworkConfig;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::models::{builder, json as to_json};
use support::solve::{cfg, steady, transient};

const D_LINE: f64 = 0.0127;
const D_THROAT: f64 = 0.0025;
const P_IN: f64 = 5.5158e6;
const P_OUT: f64 = 3.4474e6;
const T_IN: f64 = 244.26;
const N_CONTRACTION: usize = 3;
const N_DIFFUSER: usize = 6;

fn a_line() -> f64 {
    PI * (D_LINE / 2.0).dpowi(2)
}
fn a_throat() -> f64 {
    PI * (D_THROAT / 2.0).dpowi(2)
}

/// (P_V, RHO_F): vapour pressure at the inlet temperature and liquid density
/// at the inlet state (the TS `getCoolProp().PropsSI` calls).
fn props() -> (f64, f64) {
    static P: OnceLock<(f64, f64)> = OnceLock::new();
    *P.get_or_init(|| {
        let f = RealFluid::new("NitrousOxide").unwrap();
        (
            f.saturation_pressure(T_IN).unwrap(),
            f.density(P_IN, T_IN).unwrap(),
        )
    })
}

fn build_venturi_config(outlet_mpa: f64, seed_dome: bool) -> NetworkConfig {
    let r_c = (a_line() / a_throat()).dpowf(1.0 / N_CONTRACTION as f64);
    let r_d = (a_line() / a_throat()).dpowf(1.0 / N_DIFFUSER as f64);
    let (p_v, _) = props();
    let mut nodes = vec![
        json!({ "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": T_IN }),
    ];
    let mut branches: Vec<Value> = vec![];
    let ac = |id: String, from: &str, to: &str, a_in: f64, a_out: f64| json!({ "id": id, "from": from, "to": to, "component": { "type": "areaChange", "areaIn": a_in, "areaOut": a_out } });
    let (mut prev, mut area) = ("inlet".to_string(), a_line());
    for i in 1..=N_CONTRACTION {
        let next = area / r_c;
        nodes.push(json!({ "id": format!("c{i}"), "type": "internal", "x": i * 100, "y": 0, "pressure": 4.0e6, "temperature": T_IN, "volume": 1e-6 }));
        branches.push(ac(format!("ac_c{i}"), &prev, &format!("c{i}"), area, next));
        prev = format!("c{i}");
        area = next;
    }
    let mut throat = json!({ "id": "throat", "type": "internal", "x": (N_CONTRACTION + 1) * 100, "y": 0, "volume": 1e-5 });
    if seed_dome {
        throat["pressure"] = p_v.into();
        throat["quality"] = 0.001.into();
    } else {
        throat["pressure"] = 4.0e6.into();
        throat["temperature"] = T_IN.into();
    }
    nodes.push(throat);
    branches.push(ac(
        format!("ac_c{}", N_CONTRACTION + 1),
        &prev,
        "throat",
        area,
        a_throat(),
    ));
    prev = "throat".into();
    area = a_throat();
    for i in 1..=N_DIFFUSER {
        let next = area * r_d;
        nodes.push(json!({ "id": format!("d{i}"), "type": "internal", "x": (N_CONTRACTION + 1 + i) * 100, "y": 0,
            "pressure": if seed_dome { 2.5e6 } else { 4.0e6 }, "temperature": T_IN, "volume": 1e-6 }));
        branches.push(ac(format!("ac_d{i}"), &prev, &format!("d{i}"), area, next));
        prev = format!("d{i}");
        area = next;
    }
    nodes.push(json!({ "id": "outlet", "type": "boundary", "x": (N_CONTRACTION + N_DIFFUSER + 2) * 100, "y": 0,
        "pressure": outlet_mpa * 1e6, "temperature": T_IN }));
    branches.push(ac(
        format!("ac_d{}", N_DIFFUSER + 1),
        &prev,
        "outlet",
        area,
        a_line(),
    ));
    cfg(json!({
        "meta": { "name": "N2O-venturi-test", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.5 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "NitrousOxide" } },
        "nodes": nodes, "branches": branches,
    }))
}

/// (Kc, Kd, K_total, q, throat P of the all-liquid solution), referred to the throat head.
fn loss_budget() -> (f64, f64, f64, f64, f64) {
    let r_c = (a_line() / a_throat()).dpowf(1.0 / N_CONTRACTION as f64);
    let r_d = (a_line() / a_throat()).dpowf(1.0 / N_DIFFUSER as f64);
    let (mut kc, mut area) = (0.0, a_line());
    for _ in 1..=N_CONTRACTION {
        let next = area / r_c;
        kc += 0.5 * (1.0 - next / area).dpowf(0.75) * (a_throat() / next).dpowi(2);
        area = next;
    }
    let (mut kd, mut area) = (0.0, a_throat());
    for _ in 1..=N_DIFFUSER {
        let next = area * r_d;
        kd += (1.0 - area / next).dpowi(2) * (a_throat() / area).dpowi(2);
        area = next;
    }
    let k_total = kc + kd;
    let q = (P_IN - P_OUT) / k_total;
    (kc, kd, k_total, q, P_IN - (1.0 + kc) * q)
}

fn with_outlet(c: &NetworkConfig, p: f64) -> NetworkConfig {
    let mut v = to_json(c);
    v["nodes"][1]["pressure"] = p.into();
    cfg(v)
}

mod n2o_cavitating_venturi {
    use super::*;

    #[test]
    fn validates_with_zero_errors() {
        assert_eq!(
            validate_network(&builder("nitrous-oxide-cavitating-venturi")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn liquid_only_design_check_hand_computed_throat_p_below_pv() {
        let (kc, kd, kt, _, p_throat) = loss_budget();
        println!(
            "Loss budget  Kc={kc:.4}  Kd={kd:.4}  Ktotal={kt:.4}; all-liquid throat P = {:.3} MPa (Pv = {:.3} MPa)",
            p_throat / 1e6,
            props().0 / 1e6
        );
        assert!(p_throat < props().0);
        // Hand-predicted P is ~1.20 MPa (margin below Pv = 1.365 MPa)
        assert!(p_throat < 1.3e6);
    }

    #[test]
    fn transient_march_dome_seeded_shipped_example_converges_with_throat_p_within_5_percent_of_pv()
    {
        let config = builder("nitrous-oxide-cavitating-venturi");
        let res = transient(&config);
        // The shipped example seeds the throat at the vapour dome, so the single
        // shipped step has an exact discrete root (scaled residual ~6e-11).
        assert!(res.converged);
        assert_eq!(res.step_residuals_scaled.as_ref().unwrap().len(), 1);

        let fin = res.times.len() - 1;
        let (p_v, rho_f) = props();
        assert!((res.nodes["throat"].pressure[fin] - p_v).abs() / p_v < 0.05);

        // Mass conservation: contraction and diffuser mdots agree within ~4 %
        let mdots: Vec<f64> = config
            .branches
            .iter()
            .map(|b| res.branches[&b.id].mdot[fin])
            .collect();
        let max_m = mdots.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_m = mdots.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!((max_m - min_m).abs() / max_m.abs() < 0.04);

        // Effective Cd
        let cd = max_m / (a_throat() * (2.0 * rho_f * (P_IN - p_v)).sqrt());
        println!("Cd = {cd:.3}");
        assert!((0.7..=1.05).contains(&cd), "{cd}");

        // Recovery: downstream single-phase, T rise within [0, 5] K
        for n in &config.nodes {
            if n.id.as_str().starts_with('d') {
                let nd = &res.nodes[&n.id];
                let q = nd.quality.as_ref().map(|q| q[fin]);
                // TS `quality` is `undefined` outside the dome; the Rust result carries that as NaN
                // (see the `nan` module of `schema::results`).
                assert!(
                    q.is_none_or(|q| q.is_nan() || q <= 0.0 || q >= 1.0),
                    "{} q = {q:?}",
                    n.id
                );
                assert!((nd.temperature[fin] - T_IN).abs() < 5.0, "{}", n.id);
            }
        }
    }

    // TS `describeSlow` (RUN_SLOW=1): all-liquid-init single giant step has no exact discrete root.
    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1) solver finding, all-liquid init"]
    fn reports_converged_false_with_a_physically_excellent_compromise_state() {
        // Same operating point but ALL-LIQUID start: the single giant step has no
        // exact discrete root (c3 energy residual floor ≈ 1.6 kW, structural);
        // the solver reports converged = false and returns its least-residual
        // compromise state (throat pinned within ~1 % of Pv).
        let res = transient(&build_venturi_config(P_OUT / 1e6, false));
        assert!(!res.converged);
        assert_eq!(res.step_residuals_scaled.as_ref().unwrap().len(), 1);
        let fin = res.times.len() - 1;
        let p_v = props().0;
        assert!((res.nodes["throat"].pressure[fin] - p_v).abs() / p_v < 0.05);
        assert!(res.branches["ac_c1"].mdot[fin] > 0.3);
    }

    #[test]
    fn dome_seeded_variant_throat_quality_in_0_1_and_p_within_5_percent_of_pv() {
        let res = transient(&build_venturi_config(P_OUT / 1e6, true));
        assert!(res.converged);
        let fin = res.times.len() - 1;
        let throat = &res.nodes["throat"];
        let q = throat.quality.as_ref().expect("throat quality")[fin];
        assert!(q > 0.0 && q < 1.0, "{q}");
        let p_v = props().0;
        assert!((throat.pressure[fin] - p_v).abs() / p_v < 0.05);
    }

    // TS `describeSlow` (RUN_SLOW=1): choking at outlet 500/400/300 psia.
    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1), 3 solves incl. 2 no-root retry cases"]
    fn choked_mdot_varies_below_3_percent_across_outlets() {
        let mut mdots = vec![];
        for (psia, mpa) in [(500, 3.4474), (400, 2.758), (300, 2.068)] {
            let res = transient(&build_venturi_config(mpa, true));
            // 500 psia meets residual tolerance; the 400/300 psia steps are the
            // proven-no-root single-giant-step discretisation (structural floor).
            assert_eq!(res.converged, psia == 500, "{psia} psia");
            let m = res.branches["ac_c1"].mdot[res.times.len() - 1];
            println!("  {psia} psia → mdot = {m:.4} kg/s");
            mdots.push(m);
        }
        let max_m = mdots.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_m = mdots.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!((max_m - min_m).abs() / max_m.abs() < 0.03);
    }

    #[test]
    fn un_choke_at_750_psia_mdot_drops_and_throat_p_much_greater_than_pv() {
        let res = transient(&build_venturi_config(5.171, false));
        assert!(res.converged);
        let fin = res.times.len() - 1;
        let (mdot, p_throat) = (
            res.branches["ac_c1"].mdot[fin],
            res.nodes["throat"].pressure[fin],
        );
        println!(
            "  750 psia → mdot = {mdot:.4} kg/s  throat P = {:.3} MPa",
            p_throat / 1e6
        );
        assert!(mdot < 0.3); // clearly lower than choked ~0.385
        assert!(p_throat > 3e6); // well above Pv
    }
}

mod n2o_cavitating_venturi_choked_flow_closure_steady {
    use super::*;

    fn expected_mdot_choked() -> f64 {
        let (p_v, rho_f) = props();
        0.84 * a_throat() * (2.0 * rho_f * (P_IN - p_v)).sqrt()
    }
    fn steady_cfg() -> NetworkConfig {
        builder("nitrous-oxide-cavitating-venturi-steady")
    }

    #[test]
    fn validates_with_zero_errors() {
        assert_eq!(validate_network(&steady_cfg()), Vec::<String>::new());
    }

    #[test]
    fn converges_from_cold_guess_and_mdot_matches_analytical_choked_formula_within_1_percent() {
        let res = steady(&steady_cfg());
        assert!(res.converged);
        let expected = expected_mdot_choked();
        println!(
            "  Steady closure: mdot = {:.4} kg/s  iterations = {}",
            res.branches["cv"].mdot, res.iterations
        );
        assert!((res.branches["cv"].mdot - expected).abs() / expected < 0.01);
    }

    #[test]
    fn downstream_independence_outlet_500_400_300_psia_mdot_variation_below_0_5_percent() {
        let mut mdots = vec![];
        for pa in [3.4474e6, 2.758e6, 2.068e6] {
            let res = steady(&with_outlet(&steady_cfg(), pa));
            assert!(res.converged);
            mdots.push(res.branches["cv"].mdot);
        }
        let max_m = mdots.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_m = mdots.iter().cloned().fold(f64::INFINITY, f64::min);
        let variation = (max_m - min_m).abs() / max_m.abs();
        println!("  Variation = {:.4} %", variation * 100.0);
        assert!(variation < 0.005);
    }

    #[test]
    fn non_cavitating_regime_high_outlet_pressure_mdot_depends_on_p_out_and_matches_orifice_formula_within_1_percent()
     {
        let p_out = 5.4e6;
        let (_, rho_f) = props();
        let res = steady(&with_outlet(&steady_cfg(), p_out));
        assert!(res.converged);
        let expected = 0.84 * a_throat() * (2.0 * rho_f * (P_IN - p_out)).sqrt();
        println!(
            "  P_out = 5.4 MPa: mdot = {:.6}  expected orifice = {expected:.6}",
            res.branches["cv"].mdot
        );
        assert!((res.branches["cv"].mdot - expected).abs() / expected < 0.01);

        // Higher outlet → lower mdot (depends on P_out)
        let res2 = steady(&with_outlet(&with_outlet(&steady_cfg(), p_out), 5.2e6));
        assert!(res2.converged);
        assert!(res2.branches["cv"].mdot > res.branches["cv"].mdot);
    }

    #[test]
    fn transition_smoothness_sweep_outlet_pressure_through_cavitation_onset_continuous_and_monotone()
     {
        let (n, p_min, p_max) = (50usize, 2.0e6, 5.5e6);
        let mut mdots = vec![];
        for i in 0..=n {
            let p_out = p_min + (p_max - p_min) * (i as f64 / n as f64);
            let res = steady(&with_outlet(&steady_cfg(), p_out));
            assert!(res.converged, "i = {i}");
            mdots.push(res.branches["cv"].mdot);
        }
        // No jump: maximum increase across the sweep stays below 0.5 % of the mdot range
        let range = mdots.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
            - mdots.iter().cloned().fold(f64::INFINITY, f64::min);
        let max_increase = mdots.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
        assert!(
            max_increase < 0.005 * range + 1e-6,
            "{max_increase} vs {range}"
        );
        // Numerical derivative bound (central differences): 1e-6 kg/s per Pa
        let dp = (p_max - p_min) / n as f64;
        let max_deriv = (1..mdots.len() - 1)
            .map(|i| ((mdots[i + 1] - mdots[i - 1]) / (2.0 * dp)).abs())
            .fold(0.0, f64::max);
        assert!(max_deriv < 1e-6, "{max_deriv}");
    }

    #[test]
    fn emergent_model_vs_analytical_closure_same_operating_point_mdot_agrees_within_2_percent() {
        // Emergent transient model (dome-seeded throat, single 0.01 s step) vs the
        // analytical steady closure at the same operating point.
        let (p_v, rho_f) = props();
        let emergent = transient(&builder("nitrous-oxide-cavitating-venturi"));
        assert!(emergent.converged);
        let emergent_mdot = emergent.branches["ac_c1"].mdot[emergent.times.len() - 1];
        let cd = emergent_mdot / (a_throat() * (2.0 * rho_f * (P_IN - p_v)).sqrt());
        println!("  Emergent:  mdot = {emergent_mdot:.4} kg/s  Cd_eff = {cd:.3}");

        let closure = steady(&steady_cfg());
        assert!(closure.converged);
        let closure_mdot = closure.branches["cv"].mdot;
        let rel = (closure_mdot - emergent_mdot).abs() / emergent_mdot;
        println!(
            "  Closure:   mdot = {closure_mdot:.4} kg/s; relative difference = {:.2} %",
            rel * 100.0
        );
        // The tuned recoveryFactor reproduces the effective recovery of the 6-step diffuser.
        assert!(rel < 0.02);
        // The closure mdot matches the hand-computed choked formula.
        let expected = expected_mdot_choked();
        assert!((closure_mdot - expected).abs() / expected < 0.01);
    }
}
