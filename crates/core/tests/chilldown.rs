//! Port of `src/ui/tests/chilldown.test.ts`: cryogenic line chilldown validation
//! (GFSSP Fig. 14 / AIAA 2015-3850 §IV.C / NBS Report 9264), SINGLE-PHASE
//! surrogate (cold ideal-gas N₂ in a copper line): only structure and trends are
//! validated, not absolute chilldown times.  The `buildChilldown` option sets the
//! TS test used are the `tests/golden/builders/chilldown-*.fn` exports.
//!
//! TRUE FIG-15 STRUCTURE asserted: (1) sequential completion, (2) contracting
//! gaps, (3) plateau-then-plunge (the strongest defensible single-phase bound,
//! ≈0.45), (4) common asymptote.  Downstream steepening is impossible for a
//! single-phase surrogate (the inlet station sees the coldest fluid first) and
//! is deliberately not asserted — see the TS header.

mod support;

use std::sync::OnceLock;

use openflume_core::schema::{NetworkConfig, TransientResult};
use serde_json::json;
use support::models::{builder, json as to_json};
use support::solve::{cfg, steady, transient};

const N: usize = 15;
const T_INIT: f64 = 300.0;
const T_INLET: f64 = 90.0;
const TOTAL_DROP: f64 = T_INIT - T_INLET; // 210 K

fn station_solid_ids(n: usize) -> Vec<String> {
    let seg_l = 60.96 / n as f64;
    [6.096, 24.384, 42.98, 60.35]
        .iter()
        .enumerate()
        .map(|(idx, x)| {
            let mut i = js_round(x / seg_l) as i64;
            if idx == 3 {
                i = i.min(n as i64 - 1); // last station → nearest internal node
            }
            i = i.max(1).min(n as i64 - 1);
            format!("s{i}")
        })
        .collect()
}

/// `Math.round` (ties toward +∞).
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn chilldown_time(temps: &[f64], times: &[f64], threshold: f64) -> Option<f64> {
    temps.iter().position(|&t| t < threshold).map(|i| times[i])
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
}

fn assert_monotone_non_increasing(temps: &[f64], tol: f64) {
    for i in 1..temps.len() {
        assert!(temps[i] <= temps[i - 1] + tol, "step {i}");
    }
}

fn solid<'a>(r: &'a TransientResult, id: &str) -> &'a [f64] {
    &r.solid_nodes.as_ref().unwrap()[id].temperature
}

fn base_res() -> &'static TransientResult {
    static R: OnceLock<TransientResult> = OnceLock::new();
    R.get_or_init(|| transient(&builder("chilldown-n15-dt1-end300")))
}

#[test]
fn chilldown_1_fig_15_structure_sequential_contracting_gaps_plateau_common_asymptote() {
    let res = base_res();
    let stations = station_solid_ids(N);
    assert!(res.converged);
    assert_no_nan(res);

    // (a) Sequential order — completion defined as T < T_init − 0.9·totalDrop (111 K).
    let t_comp: Vec<f64> = stations
        .iter()
        .map(|s| {
            chilldown_time(solid(res, s), &res.times, T_INIT - 0.9 * TOTAL_DROP)
                .unwrap_or_else(|| panic!("{s} never completes"))
        })
        .collect();
    println!("Station completion times (90% drop): {t_comp:?}");
    for i in 0..t_comp.len() - 1 {
        assert!(t_comp[i] < t_comp[i + 1], "station {i}");
    }

    // (b) Contracting gaps — successive differences shrink monotonically.
    let gaps: Vec<f64> = (1..t_comp.len())
        .map(|i| t_comp[i] - t_comp[i - 1])
        .collect();
    println!("Gaps: {gaps:?}");
    for i in 0..gaps.len() - 1 {
        assert!(gaps[i] > gaps[i + 1], "gap {i}");
    }

    // (c) Plateau-then-plunge: time to lose 25 % of the drop vs 75 %.
    let ratios: Vec<f64> = stations
        .iter()
        .map(|s| {
            let temps = solid(res, s);
            let at = |frac: f64| {
                let i = temps
                    .iter()
                    .position(|&t| t < T_INIT - frac * TOTAL_DROP)
                    .unwrap();
                res.times[i]
            };
            at(0.25) / at(0.75)
        })
        .collect();
    println!("Plateau ratios (25% vs 75% drop): {ratios:?}");
    // Station 1 (inlet) cools immediately; stations 2–4 must show a plateau.
    for r in &ratios[1..] {
        assert!(*r >= 0.45, "{r}");
    }

    // (d) Common asymptote — final wall temperatures near the inlet fluid temperature and each other.
    let finals: Vec<f64> = stations
        .iter()
        .map(|s| *solid(res, s).last().unwrap())
        .collect();
    println!("Final wall temperatures: {finals:?}");
    for f in &finals {
        assert!((f - T_INLET).abs() < 5.0, "{f}");
    }
    let spread = finals.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
        - finals.iter().cloned().fold(f64::INFINITY, f64::min);
    assert!(spread < 5.0, "{spread}");

    // Monotonically non-increasing (small tolerance for numeric noise)
    for s in &stations {
        assert_monotone_non_increasing(solid(res, s), 1.0);
    }
}

#[test]
fn chilldown_2_thermal_front_propagation_sanity_check() {
    let res = base_res();
    let stations = station_solid_ids(N);
    let t290: Vec<f64> = stations
        .iter()
        .map(|s| chilldown_time(solid(res, s), &res.times, 290.0).expect("reaches 290 K"))
        .collect();
    println!("Station <290 K times: {t290:?}");
    for i in 0..t290.len() - 1 {
        assert!(t290[i] < t290[i + 1]);
    }

    // Front speed from average inlet ṁ and per-length wall heat capacity
    let mdots = &res.branches["pipe0"].mdot;
    let avg_mdot = mdots.iter().sum::<f64>() / mdots.len() as f64;
    let cp_fluid = 1040.0;
    let (d, od) = (0.015875f64, 0.01905f64);
    let a_metal = std::f64::consts::PI / 4.0 * (od * od - d * d);
    let wall_cap_per_length = 8960.0 * 385.0 * a_metal;
    let v_est = avg_mdot * cp_fluid / wall_cap_per_length;
    println!("Estimated front speed: {v_est} m/s; avg mdot: {avg_mdot}");

    let seg_l = 60.96 / N as f64;
    for (i, s) in stations.iter().enumerate() {
        let idx: f64 = s[1..].parse().unwrap();
        let v_actual = idx * seg_l / t290[i];
        println!(
            "Station {} dist={:.1}m tArr={:.1}s vActual={v_actual:.4}m/s",
            i + 1,
            idx * seg_l,
            t290[i]
        );
        assert!(v_actual > v_est / 5.0, "{v_actual} vs {v_est}");
        assert!(v_actual < v_est * 5.0, "{v_actual} vs {v_est}");
    }
}

/// `buildChilldown` with a different inlet pressure: the initial pressure
/// profile is linear between the boundaries (f0 = inlet, f_N = outlet).
fn with_inlet_pressure(c: &NetworkConfig, p_in: f64, p_out: f64) -> NetworkConfig {
    let mut v = to_json(c);
    for n in v["nodes"].as_array_mut().unwrap() {
        let id = n["id"].as_str().unwrap().to_string();
        if id == "f0" {
            n["pressure"] = p_in.into();
        } else if let Some(i) = id.strip_prefix('f').and_then(|s| s.parse::<usize>().ok())
            && i < N
        {
            n["pressure"] = (p_in - (p_in - p_out) * i as f64 / N as f64).into();
        }
    }
    cfg(v)
}

// TS `describeSlow` (RUN_SLOW=1): "3. Table 6 trend (3 full solves, slow)".
#[test]
#[ignore = "slow: TS describeSlow (RUN_SLOW=1), 3 full N=15 chilldown solves"]
fn chilldown_3_table_6_trend_chilldown_time_decreases_with_driving_pressure() {
    let stations = station_solid_ids(N);
    let outlet = 0.5e6;
    let base = builder("chilldown-n15-p3e6-dt2-end200"); // dt 2, endTime 200, fixed
    let mut results = vec![];
    for dp in [1.0e6, 2.0e6, 4.0e6] {
        let res = transient(&with_inlet_pressure(&base, outlet + dp, outlet));
        assert!(res.converged);
        assert_no_nan(&res);
        let sid = stations.last().unwrap();
        let time150 = chilldown_time(solid(&res, sid), &res.times, 150.0).expect("reaches 150 K");
        let m = &res.branches["pipe0"].mdot;
        results.push((time150, m.iter().sum::<f64>() / m.len() as f64));
    }
    println!("Pressure trend: {results:?}");
    for i in 0..results.len() - 1 {
        assert!(
            results[i + 1].0 < results[i].0,
            "time150 not strictly decreasing"
        );
        assert!(results[i + 1].1 > results[i].1, "mdot not increasing");
    }
}

#[test]
fn chilldown_4_energy_conservation_within_8_percent() {
    let res = base_res();
    let (r, cp) = (296.8, 1040.0);
    let cv = cp - r;
    let (d, od) = (0.015875f64, 0.01905f64);
    let a_fluid = std::f64::consts::PI / 4.0 * d * d;
    let a_metal = std::f64::consts::PI / 4.0 * (od * od - d * d);
    let (rho_cu, cp_cu) = (8960.0, 385.0);
    let seg_l = 60.96 / N as f64;
    let vol = a_fluid * seg_l;
    let mass_solid = rho_cu * a_metal * seg_l;

    // Wall energy change
    let d_e_wall: f64 = res
        .solid_nodes
        .as_ref()
        .unwrap()
        .values()
        .map(|s| mass_solid * cp_cu * (s.temperature.last().unwrap() - s.temperature[0]))
        .sum();

    // Fluid energy change (internal nodes only)
    let mut d_e_fluid = 0.0;
    for i in 1..N {
        let nd = &res.nodes[format!("f{i}").as_str()];
        let (p0, t0) = (nd.pressure[0], nd.temperature[0]);
        let (pf, tf) = (
            *nd.pressure.last().unwrap(),
            *nd.temperature.last().unwrap(),
        );
        let (rho0, rhof) = (p0 / (r * t0), pf / (r * tf));
        d_e_fluid += vol * (rhof * cv * tf - rho0 * cv * t0);
    }
    let d_e_total = d_e_wall + d_e_fluid;

    // Net enthalpy flux integral using the actual upwind temperatures
    let mdot_in = &res.branches["pipe0"].mdot;
    let mdot_out = &res.branches[format!("pipe{}", N - 1).as_str()].mdot;
    let h_in = cp * T_INLET;
    let t_out = &res.nodes[format!("f{}", N - 1).as_str()].temperature;
    let mut q_fluid = 0.0;
    for k in 1..res.times.len() {
        let dt = res.times[k] - res.times[k - 1];
        let in_prev = mdot_in[k - 1] * h_in;
        let in_curr = mdot_in[k] * h_in;
        let out_prev = mdot_out[k - 1] * (cp * t_out[k - 1]);
        let out_curr = mdot_out[k] * (cp * t_out[k]);
        q_fluid += 0.5 * (in_prev - out_prev + (in_curr - out_curr)) * dt;
    }
    let margin = (d_e_total - q_fluid).abs() / f64::max(d_e_total.abs(), q_fluid.abs());
    println!(
        "Energy balance: dE_wall={:.1} kJ dE_fluid={:.1} kJ Q_fluid={:.1} kJ margin={:.2}%",
        d_e_wall / 1e3,
        d_e_fluid / 1e3,
        q_fluid / 1e3,
        margin * 100.0
    );
    assert!(margin < 0.08, "{margin}");
}

#[test]
fn chilldown_5_robustness_no_dome_error_no_nan_final_temps_near_steady_profile() {
    let res = base_res();
    assert!(res.converged);
    assert_no_nan(res);

    // With h = 3500 the thermal subsystem is very stiff; tolerance 1e-6 gives a
    // robust converged flag while temperatures stay within the 5 K margin.
    let mut v = to_json(&builder("chilldown-n15-dt1-end300"));
    v["settings"] =
        json!({ "mode": "steady", "tolerance": 1e-6, "maxIterations": 500, "relaxation": 0.9 });
    let st = steady(&cfg(v));
    assert!(st.converged);
    for sid in station_solid_ids(N) {
        let tt = *solid(res, &sid).last().unwrap();
        let ts = st.solid_nodes.as_ref().unwrap()[sid.as_str()].temperature;
        println!(
            "{sid} transient={tt:.2}K steady={ts:.2}K diff={:.2}K",
            (tt - ts).abs()
        );
        assert!((tt - ts).abs() < 5.0, "{sid}");
    }
}

#[test]
fn chilldown_6_adaptive_vs_fixed_cross_check() {
    // The 90 %-drop (111 K) threshold is used rather than 150 K: with the
    // sharply tuned front, adaptive stepping can overshoot the 150 K crossing by
    // one step (>10 % disagreement at some stations).
    let fixed = transient(&builder("chilldown-n10-fixed-dt1-end200"));
    let adaptive = transient(&builder("chilldown-n10-adaptive-end200"));
    assert!(fixed.converged);
    assert!(adaptive.converged);
    let threshold = T_INIT - 0.9 * TOTAL_DROP;
    for (i, s) in station_solid_ids(10).iter().enumerate() {
        let t_fixed = chilldown_time(solid(&fixed, s), &fixed.times, threshold).unwrap();
        let t_adapt = chilldown_time(solid(&adaptive, s), &adaptive.times, threshold).unwrap();
        let diff = (t_fixed - t_adapt).abs() / f64::max(t_fixed, 1.0);
        println!(
            "Station {} fixed={t_fixed:.1}s adaptive={t_adapt:.1}s relDiff={:.1}%",
            i + 1,
            diff * 100.0
        );
        assert!(diff < 0.1, "station {}", i + 1);
    }
}
