//! Port of `src/ui/tests/gfssp-benchmarks.test.ts`: GFSSP-grounded conjugate
//! thermal-fluid benchmarks, transient end-state validation.
//!
//! Sources: A — NASA/TM-2013-217492 §6.13 (Example 11) + Majumdar TFAWS-2004;
//! B — JANNAF-2024 Majumdar & LeClair conjugate HX; C — GFSSP v5 manual
//! Example 5 via Patel 2011.  A is gated against the ANALYTIC fin solution, B's
//! duty against ε-NTU and its outlets against published GFSSP values, C against
//! GFSSP's published output.  Models are the `tests/golden/builders/gfssp-*.fn`
//! exports of the TS example configs.  Tolerances are the TypeScript ones;
//! `toBeCloseTo(x, 0)` is |Δ| < 0.5.

use openflume_core::math::DetMath;

mod support;

use openflume_core::schema::{NetworkConfig, TransientResult};
use serde_json::{Value, json};
use support::models::{builder, json as to_json};
use support::solve::{cfg, steady, transient};

fn last(v: &[f64]) -> f64 {
    *v.last().unwrap()
}

fn with_mode(config: &NetworkConfig, mode: &str, drop_time: bool) -> NetworkConfig {
    let mut v = to_json(config);
    v["settings"]["mode"] = mode.into();
    if drop_time {
        let s = v["settings"].as_object_mut().unwrap();
        s.remove("dt");
        s.remove("endTime");
    }
    cfg(v)
}

fn steady_config(c: &NetworkConfig) -> NetworkConfig {
    with_mode(c, "steady", true)
}

/// A config that ships in steady mode, run through the transient integrator
/// (dt / endTime carried over from the shipped settings).
fn transient_config(c: &NetworkConfig) -> NetworkConfig {
    with_mode(c, "transient", false)
}

fn assert_no_nan(res: &TransientResult) {
    for n in res.nodes.values() {
        assert!(!n.pressure.iter().any(|x| x.is_nan()));
        assert!(!n.temperature.iter().any(|x| x.is_nan()));
        assert!(!n.density.iter().any(|x| x.is_nan()));
    }
    for sn in res.solid_nodes.iter().flat_map(|m| m.values()) {
        assert!(!sn.temperature.iter().any(|x| x.is_nan()));
    }
    for b in res.branches.values() {
        assert!(!b.mdot.iter().any(|x| x.is_nan()));
    }
    for c in res.conductors.iter().flat_map(|m| m.values()) {
        assert!(!c.heat_rate.iter().any(|x| x.is_nan()));
    }
}

fn assert_steadiness(trace: &[f64], label: &str) {
    let start = (trace.len() as f64 * 0.9).floor() as usize;
    let slice = &trace[start..];
    let min = slice.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = slice.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let avg = slice.iter().sum::<f64>() / slice.len() as f64;
    let variation = (max - min).abs() / avg;
    assert!(
        variation < 0.005,
        "{label} did not reach steady state ({variation})"
    ); // < 0.5 %
}

fn assert_monotone_increase(trace: &[f64]) {
    for i in 1..trace.len() {
        assert!(trace[i] >= trace[i - 1] - 1e-9, "step {i}");
    }
}

fn solid_t<'a>(r: &'a TransientResult, id: &str) -> &'a [f64] {
    &r.solid_nodes.as_ref().unwrap()[id].temperature
}

// ── Benchmark A — GFSSP Ex.13: conduction rod with convection ────────────────
mod benchmark_a {
    use super::*;
    use std::sync::OnceLock;

    fn analytical_t(x_ft: f64) -> f64 {
        let t_inf_f = 70.0;
        let t_f = t_inf_f + 4.653 * (1.714 * x_ft).dexp() - 42.65 * (-1.714 * x_ft).dexp();
        (t_f - 32.0) * 5.0 / 9.0 + 273.15
    }

    fn runs() -> &'static (TransientResult, openflume_core::schema::SteadyResult) {
        static R: OnceLock<(TransientResult, openflume_core::schema::SteadyResult)> =
            OnceLock::new();
        R.get_or_init(|| {
            let c = builder("gfssp-ex13-conduction-rod");
            (transient(&c), steady(&steady_config(&c)))
        })
    }

    #[test]
    fn converges_with_no_nan() {
        let res = &runs().0;
        assert!(res.converged);
        assert_no_nan(res);
    }

    #[test]
    fn interior_solid_node_end_state_temperatures_match_analytical_within_3_0_k_n_5() {
        let res = &runs().0;
        let (l, n) = (0.6096, 5usize);
        let devs: Vec<f64> = (0..n)
            .map(|i| {
                let x_m = (i as f64 + 0.5) * l / n as f64;
                last(solid_t(res, &format!("s{i}"))) - analytical_t(x_m / 0.3048)
            })
            .collect();
        println!(
            "Benchmark A: T_num − T_analytic = {:?} K (gate 3.0 K)",
            devs.iter().map(|d| format!("{d:.2}")).collect::<Vec<_>>()
        );
        for d in devs {
            assert!(d.abs() <= 3.0, "{d}");
        }
    }

    #[test]
    fn center_node_s2_end_state_about_304_4_k() {
        assert!((last(solid_t(&runs().0, "s2")) - 304.4).abs() < 0.5);
    }

    #[test]
    fn end_adjacent_conduction_heat_flows_at_end_state_within_7_percent_of_analytical() {
        let res = &runs().0;
        let (k, a) = (16.27, 2.028e-3);
        let conv = |f: f64| f * 5.0 / 9.0 / 0.3048;
        let q_cold_ana = -k * a * conv(81.08);
        let q_hot_ana = -k * a * conv(248.2);
        let cond = res.conductors.as_ref().unwrap();
        let q_cold = last(&cond["c_cold_s0"].heat_rate);
        let q_hot = last(&cond["c_s4_hot"].heat_rate);
        let err_cold = (-q_cold - q_cold_ana.abs()).abs() / q_cold_ana.abs();
        let err_hot = (-q_hot - q_hot_ana.abs()).abs() / q_hot_ana.abs();
        println!(
            "Benchmark A: end heat flows vs analytic: cold {:.2} %, hot {:.2} %",
            err_cold * 100.0,
            err_hot * 100.0
        );
        assert!(err_cold < 0.07);
        assert!(err_hot < 0.07);
    }

    #[test]
    fn global_energy_balance_at_end_state_within_0_5_percent() {
        let res = &runs().0;
        let cond = res.conductors.as_ref().unwrap();
        let q_cold = -last(&cond["c_cold_s0"].heat_rate);
        let q_hot = -last(&cond["c_s4_hot"].heat_rate);
        let q_conv: f64 = (0..5)
            .map(|i| last(&cond[format!("c_s{i}_air").as_str()].heat_rate))
            .sum();
        let imbalance = (q_hot - (q_cold + q_conv)).abs() / q_hot;
        println!(
            "Benchmark A: global energy imbalance {:.2e} %",
            imbalance * 100.0
        );
        assert!(imbalance < 0.005);
    }

    #[test]
    fn air_stream_end_state_temperature_rise_below_0_05_k() {
        let dt = last(&runs().0.nodes["air_mid"].temperature) - 294.26;
        assert!(dt.abs() < 0.05, "{dt}");
    }

    #[test]
    fn steadiness_last_10_percent_of_monitored_traces_vary_below_0_5_percent() {
        let res = &runs().0;
        for i in 0..5 {
            assert_steadiness(solid_t(res, &format!("s{i}")), &format!("s{i}"));
        }
        assert_steadiness(&res.nodes["air_mid"].temperature, "air_mid");
    }

    #[test]
    fn monotone_warm_up_of_representative_wall_temperature_s2() {
        assert_monotone_increase(solid_t(&runs().0, "s2"));
    }

    #[test]
    fn cross_check_transient_end_state_matches_steady_mode_solve_within_0_5_percent_on_solid_temperatures()
     {
        let (res, st) = runs();
        for i in 0..5 {
            let id = format!("s{i}");
            let tt = last(solid_t(res, &id));
            let ts = st.solid_nodes.as_ref().unwrap()[id.as_str()].temperature;
            assert!((tt - ts).abs() / ts < 0.005, "{id}: {tt} vs {ts}");
        }
    }
}

// ── Benchmark B — GFSSP-style N2–N2 counterflow HX (conjugate) ───────────────
mod benchmark_b {
    use super::*;
    use std::sync::OnceLock;

    fn runs() -> &'static (TransientResult, openflume_core::schema::SteadyResult) {
        static R: OnceLock<(TransientResult, openflume_core::schema::SteadyResult)> =
            OnceLock::new();
        R.get_or_init(|| {
            let c = builder("gfssp-n2-n2-counterflow-hx");
            (transient(&c), steady(&steady_config(&c)))
        })
    }

    #[test]
    fn converges_with_no_nan() {
        assert!(runs().0.converged);
        assert_no_nan(&runs().0);
    }

    #[test]
    fn solver_end_state_duty_within_5_percent_of_eps_ntu_reference() {
        let res = &runs().0;
        let (cp, mdot_h, mdot_c, th_in, tc_in) = (1040.0, 1.175, 1.193, 394.26, 294.26);
        let th_out = last(&res.nodes["h5"].temperature);
        let q_solver = mdot_h * cp * (th_in - th_out);

        let n_seg = 5.0;
        let (h_h, h_c) = (970.0, 1250.0);
        let a_i = std::f64::consts::PI * 0.0508 * 0.6096 / n_seg;
        let a_o = std::f64::consts::PI * 0.05715 * 0.6096 / n_seg;
        let ua_seg = 1.0 / (1.0 / (h_h * a_i) + 1.0 / (h_c * a_o));
        let ua_total = n_seg * ua_seg;
        let (c_h, c_c) = (mdot_h * cp, mdot_c * cp);
        let c_min = f64::min(c_h, c_c);
        let c_r = c_min / f64::max(c_h, c_c);
        let ntu = ua_total / c_min;
        let eps = (1.0 - (-ntu * (1.0 - c_r)).dexp()) / (1.0 - c_r * (-ntu * (1.0 - c_r)).dexp());
        let q_ntu = eps * c_min * (th_in - tc_in);
        let gap = (q_solver - q_ntu).abs() / q_ntu;
        println!(
            "Benchmark B: Q_solver={q_solver:.1} W, Q_ntu={q_ntu:.1} W, gap={:.2}%",
            gap * 100.0
        );
        assert!(gap < 0.05);
    }

    #[test]
    fn hot_out_about_390_3_k_and_cold_out_about_298_2_k_within_2_5_k_at_end_state() {
        let res = &runs().0;
        let th = last(&res.nodes["h5"].temperature);
        let tc = last(&res.nodes["c1"].temperature);
        println!(
            "Benchmark B: Th_out={th:.2} K (GFSSP 390.3), Tc_out={tc:.2} K (GFSSP 298.2); gate 2.5 K"
        );
        assert!((th - 390.3).abs() < 2.5);
        assert!((tc - 298.2).abs() < 2.5);
    }

    #[test]
    fn energy_balance_hot_vs_cold_duty_at_end_state_within_1_percent() {
        let res = &runs().0;
        let cp = 1040.0;
        let q_h = 1.175 * cp * (394.26 - last(&res.nodes["h5"].temperature));
        let q_c = 1.193 * cp * (last(&res.nodes["c1"].temperature) - 294.26);
        let imbalance = (q_h - q_c).abs() / f64::max(q_h.abs(), q_c.abs());
        println!(
            "Benchmark B: hot/cold duty imbalance {:.3} %",
            imbalance * 100.0
        );
        assert!(imbalance < 0.01);
    }

    #[test]
    fn end_state_wall_temperatures_are_monotonic_between_hot_and_cold_fluid_temps() {
        let res = &runs().0;
        let wall = |i: usize| last(solid_t(res, &format!("w{i}")));
        for i in 1..5 {
            assert!(wall(i) >= wall(i + 1) - 0.01, "w{i}");
        }
        for i in 1..=5 {
            let th = last(&res.nodes[format!("h{i}").as_str()].temperature);
            let tc = last(&res.nodes[format!("c{i}").as_str()].temperature);
            let tw = wall(i);
            assert!(tw >= f64::min(th, tc) - 0.01, "w{i}");
            assert!(tw <= f64::max(th, tc) + 0.01, "w{i}");
        }
    }

    #[test]
    fn steadiness_last_10_percent_of_monitored_traces_vary_below_0_5_percent() {
        let res = &runs().0;
        assert_steadiness(&res.nodes["h5"].temperature, "h5");
        assert_steadiness(&res.nodes["c1"].temperature, "c1");
        for w in ["w1", "w2", "w3", "w4", "w5"] {
            assert_steadiness(solid_t(res, w), w);
        }
    }

    #[test]
    fn monotone_warm_up_of_representative_wall_temperature_w3() {
        assert_monotone_increase(solid_t(&runs().0, "w3"));
    }

    #[test]
    fn cross_check_transient_end_state_matches_steady_mode_solve_within_0_5_percent_on_key_temperatures()
     {
        let (res, st) = runs();
        for id in ["h5", "c1", "w1", "w2", "w3", "w4", "w5"] {
            let (tt, ts) = if id.starts_with('w') {
                (
                    last(solid_t(res, id)),
                    st.solid_nodes.as_ref().unwrap()[id].temperature,
                )
            } else {
                (last(&res.nodes[id].temperature), st.nodes[id].temperature)
            };
            assert!((tt - ts).abs() / ts < 0.005, "{id}: {tt} vs {ts}");
        }
    }
}

// ── Benchmark C — GFSSP Ex.5: water-water counterflow HX ─────────────────────
mod benchmark_c {
    use super::*;
    use std::sync::OnceLock;

    fn build_hx(n_seg: usize) -> NetworkConfig {
        let (ua_total, mdot_h, mdot_c, th_in, tc_in) = (2094.0, 0.4014, 2.454, 310.93, 288.71);
        let g_side = 2.0 * ua_total / n_seg as f64;
        let span = (n_seg as f64 + 1.0) * 70.0;
        let node = |id: &str, ty: &str, x: f64, y: f64, t: f64| json!({ "id": id, "type": ty, "x": x, "y": y, "pressure": 2e5, "temperature": t });
        let fs = |id: &str, from: &str, to: &str, m: f64| json!({ "id": id, "from": from, "to": to, "component": { "type": "flowSource", "massFlow": m } });
        let conv = |id: &str, from: &str, to: &str| json!({ "id": id, "from": from, "to": to, "type": { "kind": "convection", "h": g_side, "area": 1 } });
        let mut nodes: Vec<Value> = vec![
            node("h_in", "boundary", 0.0, 0.0, th_in),
            node("h_out", "boundary", span, 0.0, th_in),
            node("c_in", "boundary", span, 200.0, tc_in),
            node("c_out", "boundary", 0.0, 200.0, tc_in),
        ];
        let (mut solids, mut conductors, mut branches) = (vec![], vec![], vec![]);
        for i in 1..=n_seg {
            let x = i as f64 * 70.0;
            nodes.push(node(&format!("h{i}"), "internal", x, 0.0, th_in));
            nodes.push(node(&format!("c{i}"), "internal", x, 200.0, tc_in));
            solids.push(json!({ "id": format!("w{i}"), "type": "solid", "x": x, "y": 100, "temperature": 300, "mass": 0.1, "cp": 500 }));
            conductors.push(conv(&format!("hw{i}"), &format!("h{i}"), &format!("w{i}")));
            conductors.push(conv(&format!("cw{i}"), &format!("w{i}"), &format!("c{i}")));
        }
        branches.push(fs("hb0", "h_in", "h1", mdot_h));
        for i in 1..n_seg {
            branches.push(fs(
                &format!("hb{i}"),
                &format!("h{i}"),
                &format!("h{}", i + 1),
                mdot_h,
            ));
        }
        branches.push(fs(
            &format!("hb{n_seg}"),
            &format!("h{n_seg}"),
            "h_out",
            mdot_h,
        ));
        branches.push(fs("cb0", "c_in", &format!("c{n_seg}"), mdot_c));
        for i in (2..=n_seg).rev() {
            branches.push(fs(
                &format!("cb{}", n_seg - i + 1),
                &format!("c{i}"),
                &format!("c{}", i - 1),
                mdot_c,
            ));
        }
        branches.push(fs(&format!("cb{n_seg}"), "c1", "c_out", mdot_c));
        cfg(json!({
            "meta": { "name": format!("GFSSP Ex.5 HX N={n_seg}"), "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes, "solidNodes": solids, "conductors": conductors, "branches": branches,
        }))
    }

    fn runs() -> &'static (TransientResult, openflume_core::schema::SteadyResult) {
        static R: OnceLock<(TransientResult, openflume_core::schema::SteadyResult)> =
            OnceLock::new();
        R.get_or_init(|| {
            // The shipped Ex.5 example runs in steady mode; the transient
            // variant provides the end state the transient assertions check.
            let c = builder("gfssp-ex5-water-water-hx");
            (transient(&transient_config(&c)), steady(&steady_config(&c)))
        })
    }

    #[test]
    fn converges_with_no_nan() {
        assert!(runs().0.converged);
        assert_no_nan(&runs().0);
    }

    #[test]
    fn t_hot_out_end_state_295_67_k_within_1_0_k() {
        let th = last(&runs().0.nodes["h12"].temperature);
        println!("Benchmark C N=12: Th_out={th:.2} K (GFSSP 295.67 K; gate 1.0 K)");
        assert!((th - 295.67).abs() < 1.0);
    }

    #[test]
    fn t_cold_out_end_state_290_94_k_within_0_5_k() {
        let tc = last(&runs().0.nodes["c1"].temperature);
        println!("Benchmark C N=12: Tc_out={tc:.2} K (GFSSP 290.94 K; gate 0.5 K)");
        assert!((tc - 290.94).abs() < 0.5);
    }

    #[test]
    fn duty_end_state_about_25_6_kw_within_3_percent() {
        let q = 0.4014 * 4182.0 * (310.93 - last(&runs().0.nodes["h12"].temperature));
        println!(
            "Benchmark C N=12: Q={:.2} kW (GFSSP 25.6 kW; gate 3 %)",
            q / 1000.0
        );
        assert!((q - 25600.0).abs() / 25600.0 < 0.03);
    }

    #[test]
    fn hot_cold_duty_balance_at_end_state_within_0_5_percent() {
        let res = &runs().0;
        let cp = 4182.0;
        let q_h = 0.4014 * cp * (310.93 - last(&res.nodes["h12"].temperature));
        let q_c = 2.454 * cp * (last(&res.nodes["c1"].temperature) - 288.71);
        assert!((q_h - q_c).abs() / f64::max(q_h.abs(), q_c.abs()) < 0.005);
    }

    #[test]
    fn steadiness_last_10_percent_of_monitored_traces_vary_below_0_5_percent() {
        let res = &runs().0;
        assert_steadiness(&res.nodes["h12"].temperature, "h12");
        assert_steadiness(&res.nodes["c1"].temperature, "c1");
        for i in 1..=12 {
            assert_steadiness(solid_t(res, &format!("w{i}")), &format!("w{i}"));
        }
    }

    #[test]
    fn monotone_warm_up_of_representative_wall_temperature_w6() {
        assert_monotone_increase(solid_t(&runs().0, "w6"));
    }

    #[test]
    fn cross_check_transient_end_state_matches_steady_mode_solve_within_0_5_percent_on_key_temperatures()
     {
        let (res, st) = runs();
        let mut ids: Vec<String> = vec!["h12".into(), "c1".into()];
        ids.extend((1..=12).map(|i| format!("w{i}")));
        for id in ids {
            let (tt, ts) = if id.starts_with('w') {
                (
                    last(solid_t(res, &id)),
                    st.solid_nodes.as_ref().unwrap()[id.as_str()].temperature,
                )
            } else {
                (
                    last(&res.nodes[id.as_str()].temperature),
                    st.nodes[id.as_str()].temperature,
                )
            };
            assert!((tt - ts).abs() / ts < 0.005, "{id}: {tt} vs {ts}");
        }
    }

    // Grid convergence stays in steady mode (three transient solves add no
    // transient-specific insight); only the spatial discretisation trend is checked.
    #[test]
    fn grid_convergence_increasing_segments_4_8_12_moves_outlets_toward_published_values() {
        let (r4, r8, r12) = (
            steady(&build_hx(4)),
            steady(&build_hx(8)),
            steady(&build_hx(12)),
        );
        assert!(r4.converged && r8.converged && r12.converged);
        let (th4, th8, th12) = (
            r4.nodes["h4"].temperature,
            r8.nodes["h8"].temperature,
            r12.nodes["h12"].temperature,
        );
        let (tc4, tc8, tc12) = (
            r4.nodes["c1"].temperature,
            r8.nodes["c1"].temperature,
            r12.nodes["c1"].temperature,
        );
        // Hot outlet should decrease toward 295.67 K
        assert!(th8 < th4);
        assert!(th12 < th8);
        // Cold outlet should increase toward 290.94 K
        assert!(tc8 > tc4);
        assert!(tc12 > tc8);
    }
}
