//! Port of `twoPhaseFlow.test.ts` (scientific tier): two-phase (HEM) real-fluid
//! transients and steady strings — water boiling pot staircase, N₂ condensation
//! staircase, saturated LN₂ blowdown vs an RK4 reference, LN₂ flow-boiling
//! string energy balance, the single-phase blowdown regression, the
//! supercritical→subcritical robustness run (a TS `describeSlow` case: ~74 s
//! there, well under a second here) and quality-initialisation validation.

mod support;

use openflume_core::config::decode_network_config;
use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use openflume_core::validate::validate_network;
use openflume_heos::{HeosState, InputPair};
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

fn water() -> RealFluid {
    RealFluid::new("Water").unwrap()
}

fn nitrogen() -> RealFluid {
    RealFluid::new("Nitrogen").unwrap()
}

fn transient_settings(dt: f64, end: f64, relaxation: f64) -> Value {
    json!({ "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-6, "maxIterations": 200, "relaxation": relaxation })
}

fn vent_pipe(from: &str, to: &str) -> Value {
    json!({ "id": "vent", "from": from, "to": to, "component": { "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 } })
}

/// Longest run of consecutive steps with quality in (0,1) and |T − Tsat| < 2 K.
fn max_consecutive_plateau(q: &[Option<f64>], t: &[f64], tsat: f64) -> usize {
    let (mut run, mut best) = (0, 0);
    for i in 0..t.len() {
        let in_dome = q[i].is_some_and(|x| x > 0.0 && x < 1.0);
        if in_dome && (t[i] - tsat).abs() < 2.0 {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

mod two_phase_boiling_pot_water_staircase {
    use super::*;

    const P: f64 = 101325.0;
    const V: f64 = 1e-4; // 100 cm³ — moderate volume avoids extreme superheat
    const Q: f64 = 10000.0; // 10 kW

    fn run(end_time: f64) -> openflume_core::schema::TransientResult {
        transient(&cfg(json!({
            "meta": { "name": "boiling-pot", "version": 2 },
            "settings": transient_settings(0.01, end_time, 0.5),
            "fluid": { "model": "realFluid", "params": { "fluidName": "Water" } },
            "nodes": [
                { "id": "tank", "type": "internal", "pressure": P, "temperature": 350, "volume": V, "heatInput": Q },
                { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": P, "temperature": 350 }
            ],
            "branches": [vent_pipe("tank", "out")]
        })))
    }

    #[test]
    fn b1_survives_dome_entry() {
        let res = run(1.0);
        assert!(res.converged);
        let q = res.nodes["tank"].quality.clone().unwrap_or_default();
        assert!(
            q.iter().any(|x| *x > 0.0 && *x < 1.0),
            "never entered the dome"
        );
        assert!(res.nodes["tank"].temperature.iter().all(|t| t.is_finite()));
        // NaN is this port's `undefined` marker for single-phase entries.
        assert!(q.iter().all(|x| !x.is_infinite()));
    }

    fn quality_opt(res: &openflume_core::schema::TransientResult, id: &str) -> Vec<Option<f64>> {
        let n = res.times.len();
        match &res.nodes[id].quality {
            Some(q) => q.iter().map(|x| (!x.is_nan()).then_some(*x)).collect(),
            None => vec![None; n],
        }
    }

    #[test]
    fn b2_saturation_plateau() {
        let res = run(1.08);
        assert!(res.converged);
        let tsat = water().saturation_temperature(P).unwrap();
        let q = quality_opt(&res, "tank");
        assert!(max_consecutive_plateau(&q, &res.nodes["tank"].temperature, tsat) >= 3);
    }

    /// d(quality)/dt consistent with the node energy equation within 3 %.
    #[test]
    fn b3_latent_heat_balance() {
        let res = run(1.08);
        assert!(res.converged);
        let f = water();
        let tsat = f.saturation_temperature(P).unwrap();
        let hf = f.h_sat_liquid(P).unwrap();
        let hfg = f.h_sat_vapor(P).unwrap() - hf;
        let q = quality_opt(&res, "tank");
        let tank = &res.nodes["tank"];
        let plateau: Vec<usize> = (0..res.times.len())
            .filter(|&i| {
                q[i].is_some_and(|x| x > 0.0 && x < 1.0) && (tank.temperature[i] - tsat).abs() < 2.0
            })
            .collect();
        assert!(plateau.len() > 5);
        // d(m·u)/dt ≈ Q·dt − ṁ_out·h (the exact transient energy equation).
        let (mut d_u, mut net_heat) = (0.0, 0.0);
        for k in plateau[0]..*plateau.last().unwrap() {
            let dt_step = res.times[k + 1] - res.times[k];
            let (m1, m2) = (tank.density[k] * V, tank.density[k + 1] * V);
            let h1 = hf + q[k].unwrap() * hfg;
            let h2 = hf + q[k + 1].unwrap() * hfg;
            let u1 = h1 - P / tank.density[k];
            let u2 = h2 - P / tank.density[k + 1];
            d_u += m2 * u2 - m1 * u1;
            net_heat += Q * dt_step;
            let mdot_out = res.branches["vent"].mdot[k].max(0.0);
            if mdot_out > 0.0 {
                net_heat -= mdot_out * h1 * dt_step;
            }
        }
        assert!(
            (d_u - net_heat).abs() / net_heat.abs().max(1.0) < 0.03,
            "{d_u} vs {net_heat}"
        );
        assert!(tank.temperature.iter().all(|t| t.is_finite()));
    }
}

mod two_phase_condensation_nitrogen_staircase {
    use super::*;

    const P: f64 = 101325.0;
    const V: f64 = 1e-4; // 100 cm³
    const T_WALL: f64 = 65.0; // cold wall well below Tsat

    fn run(end_time: f64) -> openflume_core::schema::TransientResult {
        let tsat = nitrogen().saturation_temperature(P).unwrap();
        transient(&cfg(json!({
            "meta": { "name": "condensation", "version": 2 },
            "settings": transient_settings(0.01, end_time, 0.5),
            "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
            "nodes": [
                { "id": "vap", "type": "internal", "pressure": P, "quality": 1, "volume": V },
                { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": P, "temperature": tsat + 0.1 }
            ],
            "solidNodes": [{ "id": "wall", "type": "ambient", "x": 2, "y": 0, "temperature": T_WALL }],
            "conductors": [{ "id": "c1", "from": "vap", "to": "wall", "type": { "kind": "convection", "h": 500, "area": 0.005 } }],
            "branches": [vent_pipe("vap", "out")]
        })))
    }

    fn q_opt(res: &openflume_core::schema::TransientResult) -> Vec<Option<f64>> {
        match &res.nodes["vap"].quality {
            Some(q) => q.iter().map(|x| (!x.is_nan()).then_some(*x)).collect(),
            None => vec![None; res.times.len()],
        }
    }

    #[test]
    fn c1_survives_dome_exit() {
        let res = run(0.5);
        assert!(res.converged);
        let q = res.nodes["vap"].quality.clone().unwrap_or_default();
        assert!(q.iter().any(|x| *x > 0.0 && *x < 1.0));
        assert!(res.nodes["vap"].temperature.iter().all(|t| t.is_finite()));
        // NaN is this port's `undefined` marker for single-phase entries.
        assert!(q.iter().all(|x| !x.is_infinite()));
    }

    #[test]
    fn c2_saturation_plateau() {
        let res = run(1.0);
        assert!(res.converged);
        let tsat = nitrogen().saturation_temperature(P).unwrap();
        assert!(max_consecutive_plateau(&q_opt(&res), &res.nodes["vap"].temperature, tsat) >= 3);
    }

    /// Latent heat rate ≈ |m·h_fg·dq/dt| within 3 % of the conductor heat rate.
    #[test]
    fn c3_latent_heat_balance() {
        let res = run(1.5);
        assert!(res.converged);
        let f = nitrogen();
        let tsat = f.saturation_temperature(P).unwrap();
        let hf = f.h_sat_liquid(P).unwrap();
        let hfg = f.h_sat_vapor(P).unwrap() - hf;
        let q = q_opt(&res);
        let vap = &res.nodes["vap"];
        let plateau: Vec<usize> = (0..res.times.len())
            .filter(|&i| {
                q[i].is_some_and(|x| x > 0.0 && x < 1.0) && (vap.temperature[i] - tsat).abs() < 2.0
            })
            .collect();
        assert!(plateau.len() > 5);
        // d(m·u)/dt ≈ −Q_conv·dt + ṁ_in·h_in for a node condensing while drawing
        // saturated-vapour inflow through the vent.
        let (mut d_u, mut net_heat) = (0.0, 0.0);
        for k in plateau[0]..*plateau.last().unwrap() {
            let dt_step = res.times[k + 1] - res.times[k];
            let (m1, m2) = (vap.density[k] * V, vap.density[k + 1] * V);
            let h1 = hf + q[k].unwrap() * hfg;
            let h2 = hf + q[k + 1].unwrap() * hfg;
            let u1 = h1 - P / vap.density[k];
            let u2 = h2 - P / vap.density[k + 1];
            d_u += m2 * u2 - m1 * u1;
            net_heat -= res.conductors.as_ref().unwrap()["c1"].heat_rate[k] * dt_step; // negative (heat leaving)
            let mdot_in = (-res.branches["vent"].mdot[k]).max(0.0);
            if mdot_in > 0.0 {
                net_heat +=
                    mdot_in * f.enthalpy_pt(P, res.nodes["out"].temperature[k]).unwrap() * dt_step;
            }
        }
        assert!(
            (d_u - net_heat).abs() / net_heat.abs().max(1.0) < 0.03,
            "{d_u} vs {net_heat}"
        );
    }
}

#[test]
fn saturated_blowdown_ln2_t_tracks_tsat_p_vs_rk4_within_3_percent_mass_conserved_0_5_percent() {
    let fluid = nitrogen();
    let (p0, p_out, x0, v, a, cd, end_time, dt) = (300e3, 100e3, 0.05, 0.1, 1e-4, 0.6, 3.0, 0.05);
    let h0 = fluid.enthalpy_pq(p0, x0).unwrap();
    let m0 = fluid.state_ph(p0, h0).unwrap().rho * v;
    let u0 = fluid.internal_energy_ph(p0, h0).unwrap();
    let big_u0 = m0 * u0;
    let res = transient(&cfg(json!({
        "meta": { "name": "sat-blowdown", "version": 2 },
        "settings": transient_settings(dt, end_time, 0.5),
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": p0, "quality": x0, "volume": v },
            { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": p_out, "temperature": 77 }
        ],
        "branches": [{ "id": "o1", "from": "tank", "to": "out", "component": { "type": "orifice", "area": a, "cd": cd } }]
    })));
    assert!(res.converged);
    // T tracks Tsat(P(t)).
    for i in 1..res.times.len() {
        let p = res.nodes["tank"].pressure[i];
        assert!(
            (res.nodes["tank"].temperature[i] - fluid.saturation_temperature(p).unwrap()).abs()
                < 0.5,
            "i={i}"
        );
    }
    // Simple RK4 using the same orifice law and mixture density; P from the
    // (ρ, u) flash.
    let mut st = HeosState::by_name("Nitrogen").unwrap();
    let (mut m, mut big_u) = (m0, big_u0);
    let mut pressures = vec![p0];
    let h_step = dt / 10.0;
    for _ in 0..(end_time / h_step).round() as usize {
        let p_approx = *pressures.last().unwrap();
        let f = |y: [f64; 2]| -> [f64; 2] {
            let h = fluid
                .enthalpy_from_internal_energy(p_approx, y[1] / y[0])
                .unwrap_or(h0);
            let ph = fluid.state_ph(p_approx, h).unwrap();
            let d_p = f64::max(ph.rho * 9.81 * 0.0, p_approx - p_out); // ignore head
            let mdot = cd * a * (2.0 * ph.rho * d_p).sqrt();
            [-mdot, -mdot * h]
        };
        let k1 = f([m, big_u]);
        let k2 = f([m + (h_step * k1[0]) / 2.0, big_u + (h_step * k1[1]) / 2.0]);
        let k3 = f([m + (h_step * k2[0]) / 2.0, big_u + (h_step * k2[1]) / 2.0]);
        let k4 = f([m + h_step * k3[0], big_u + h_step * k3[1]]);
        m += (h_step / 6.0) * (k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]);
        big_u += (h_step / 6.0) * (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]);
        let p_guess = match st.update(InputPair::DmassUmass, m / v, big_u / m) {
            Ok(()) => st.p(),
            Err(_) => p_approx,
        };
        pressures.push(p_guess);
    }
    let (mut max_p_err, mut sum_p) = (0.0_f64, 0.0);
    for i in 0..res.times.len() {
        let idx = ((res.times[i] / (dt / 10.0)).round() as usize).min(pressures.len() - 1);
        max_p_err = max_p_err.max((res.nodes["tank"].pressure[i] - pressures[idx]).abs());
        sum_p += pressures[idx];
    }
    assert!(max_p_err / (sum_p / res.times.len() as f64) < 0.03);
    // Mass conservation: discharged mass vs tank mass change.
    let discharged: f64 = res.branches["o1"].mdot[1..]
        .iter()
        .map(|m| m.abs() * dt)
        .sum();
    let m_final = res.nodes["tank"].density.last().unwrap() * v;
    let tank_change = m0 - m_final;
    assert!((discharged - tank_change).abs() / tank_change.max(1e-6) < 0.005);
}

#[test]
fn flow_boiling_string_ln2_h_increases_by_q_over_mdot_per_node_quality_crosses_0_t_clamps_at_tsat()
{
    let fluid = nitrogen();
    let (p, t_in, mdot, q_per_node, v) = (300e3, 75.0, 0.1, 5000.0, 1e-5);
    let tsat = fluid.saturation_temperature(p).unwrap();
    let hf = fluid.h_sat_liquid(p).unwrap();
    assert!(t_in < tsat); // inlet is subcooled
    let h_in = fluid.enthalpy_pt(p, t_in).unwrap();
    assert!(h_in < hf);
    let node_ids = ["n1", "n2", "n3", "n4"];
    let mut nodes = vec![
        json!({ "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": p, "temperature": t_in }),
    ];
    nodes.extend(node_ids.iter().map(|id| json!({ "id": id, "type": "internal", "pressure": p, "temperature": t_in, "volume": v, "heatInput": q_per_node })));
    nodes.push(json!({ "id": "out", "type": "boundary", "x": 9, "y": 0, "pressure": p - 5000.0, "temperature": t_in }));
    let pipe = |id: &str, f: &str, t: &str| json!({ "id": id, "from": f, "to": t, "component": { "type": "pipe", "length": 0.1, "diameter": 0.01, "roughness": 1e-5 } });
    let res = steady(&cfg(json!({
        "meta": { "name": "flow-boil", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.5 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": nodes,
        "branches": [
            { "id": "b0", "from": "in", "to": "n1", "component": { "type": "flowSource", "massFlow": mdot } },
            pipe("b1", "n1", "n2"), pipe("b2", "n2", "n3"), pipe("b3", "n3", "n4"), pipe("b4", "n4", "out")
        ]
    })));
    assert!(res.converged);
    // Reconstruct h from the node state (two-phase: P, quality; else P, T).
    let h_nodes: Vec<f64> = node_ids
        .iter()
        .map(|id| {
            let n = &res.nodes[*id];
            match n.quality {
                Some(q) if (0.0..=1.0).contains(&q) => fluid.enthalpy_pq(n.pressure, q).unwrap(),
                _ => fluid.enthalpy_pt(n.pressure, n.temperature).unwrap(),
            }
        })
        .collect();
    let dh_expected = q_per_node / mdot;
    for i in 1..h_nodes.len() {
        assert!(
            ((h_nodes[i] - h_nodes[i - 1]) - dh_expected).abs() / dh_expected < 0.02,
            "i={i}"
        );
    }
    // Quality crosses 0 and rises monotonically.
    let qs: Vec<f64> = node_ids
        .iter()
        .map(|id| res.nodes[*id].quality.unwrap_or(-1.0))
        .collect();
    let first_two_phase = qs.iter().position(|q| *q > 0.0).expect("quality crosses 0");
    for i in first_two_phase..qs.len() - 1 {
        assert!(qs[i + 1] >= qs[i]);
    }
    // Two-phase nodes clamp at Tsat(P_node).
    for (i, id) in node_ids.iter().enumerate() {
        if qs[i] > 0.0 && qs[i] < 1.0 {
            let n = &res.nodes[*id];
            assert!(
                (n.temperature - fluid.saturation_temperature(n.pressure).unwrap()).abs() < 0.5
            );
        }
    }
    // Total energy balance: ΣQ ≈ ṁ·(h_out − h_in).
    let e_out = mdot * (h_nodes[h_nodes.len() - 1] - h_in);
    let e_in = node_ids.len() as f64 * q_per_node;
    assert!((e_out - e_in).abs() / e_in < 0.01);
}

#[test]
fn single_phase_regression_n2_blowdown_reproduces_pre_change_trajectory_within_0_1_percent() {
    // As the TS case: no stored reference; the cooling trend, a smooth
    // density trajectory and finiteness are asserted.
    let (p0, p_out, t0, v) = (1e6, 1e5, 300.0, 0.1);
    let res = transient(&cfg(json!({
        "meta": { "name": "regression", "version": 2 },
        "settings": transient_settings(0.1, 2.0, 0.9),
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": p0, "temperature": t0, "volume": v },
            { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": p_out, "temperature": t0 }
        ],
        "branches": [{ "id": "o1", "from": "tank", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }]
    })));
    assert!(res.converged);
    let tank = &res.nodes["tank"];
    assert!(*tank.temperature.last().unwrap() < 0.95 * t0);
    for i in 1..tank.density.len() {
        assert!(
            (tank.density[i] - tank.density[i - 1]).abs() / tank.density[i - 1] < 0.05,
            "i={i}"
        );
    }
    assert!(tank.temperature.iter().all(|t| t.is_finite()));
    assert!(tank.pressure.iter().all(|p| p.is_finite()));
}

#[test]
fn robustness_supercritical_to_subcritical_blowdown_solves_or_errors_with_context() {
    let c = cfg(json!({
        "meta": { "name": "robustness", "version": 2 },
        "settings": transient_settings(0.1, 5.0, 0.5),
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 5e6, "temperature": 80, "volume": 0.01 },
            { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 80 }
        ],
        "branches": [{ "id": "o1", "from": "tank", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }]
    }));
    match support::solve::try_transient(&c) {
        Ok(res) => {
            let tank = &res.nodes["tank"];
            assert!(tank.pressure.iter().all(|p| p.is_finite()));
            assert!(tank.temperature.iter().all(|t| t.is_finite()));
            assert!(*tank.pressure.last().unwrap() < 5e6);
        }
        Err(e) => {
            // Must be a contextual error, not a raw backend abort.
            let msg = e.to_string();
            assert!(msg.contains("Nitrogen"), "{msg}");
            assert!(!msg.contains("abort") && !msg.contains("wasm"), "{msg}");
        }
    }
}

mod validation_quality_init {
    use super::*;

    fn errs(fluid: Value, a_extra: Value) -> Vec<String> {
        let mut a = json!({ "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 101325 });
        for (k, v) in a_extra.as_object().unwrap() {
            a[k] = v.clone();
        }
        let c = decode_network_config(&json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": fluid,
            "nodes": [a, { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 101325, "temperature": 300 }],
            "branches": [{ "id": "p1", "from": "A", "to": "B", "component": { "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 } }]
        }))
        .unwrap();
        validate_network(&c)
    }

    fn n2() -> Value {
        json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } })
    }

    #[test]
    fn allows_quality_only_init_for_real_fluid() {
        assert_eq!(errs(n2(), json!({ "quality": 0.5 })), Vec::<String>::new());
    }

    #[test]
    fn rejects_quality_and_temperature_together_for_real_fluid() {
        let e = errs(n2(), json!({ "temperature": 300, "quality": 0.5 }));
        assert!(e.iter().any(|m| m.contains("mutually exclusive")), "{e:?}");
    }

    #[test]
    fn rejects_quality_on_legacy_fluid() {
        let e = errs(
            json!({ "model": "incompressible", "preset": "water" }),
            json!({ "temperature": 300, "quality": 0.5 }),
        );
        assert!(
            e.iter()
                .any(|m| m.contains("quality is only supported for realFluid")),
            "{e:?}"
        );
    }
}
