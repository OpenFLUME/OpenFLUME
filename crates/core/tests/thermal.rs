//! Port of the solver cases of `thermal.test.ts` (sections 1–7: conduction rod,
//! series resistance, radiation equilibrium, lumped capacitance, conjugate
//! pipe wall, ε-NTU counterflow exchanger, transient solid + fluid coupling).
//! Section 8 (validation errors) is in `thermal_validation.rs`.

use openflume_core::math::DetMath;

mod support;

use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

const SIGMA: f64 = 5.670374419e-8;

fn make_config(nodes: Value, solids: Value, conductors: Value, branches: Value) -> Value {
    json!({
        "meta": { "name": "test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes, "solidNodes": solids, "conductors": conductors, "branches": branches
    })
}

/// Dummy fluid network to satisfy validation when only thermal physics is tested.
fn with_dummy_fluid(solids: Value, conductors: Value) -> Value {
    make_config(
        json!([
            { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
            { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ]),
        solids,
        conductors,
        json!([{ "id": "dummy", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }]),
    )
}

fn close(a: f64, b: f64, digits: i32) {
    assert!((a - b).abs() < 0.5 * 10f64.dpowi(-digits), "{a} vs {b}");
}

fn bnd(id: &str, t: f64) -> Value {
    json!({ "id": id, "type": "boundary", "pressure": 1e5, "temperature": t })
}

fn int(id: &str, t: f64) -> Value {
    json!({ "id": id, "type": "internal", "pressure": 1e5, "temperature": t })
}

fn source(id: &str, from: &str, to: &str, mdot: f64) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": { "type": "flowSource", "massFlow": mdot } })
}

/// 1D conduction rod (GFSSP conduction demo analog): 5 solid nodes in series
/// between two ambient nodes (400 K, 300 K).  Analytical: steady temperatures
/// are linear; heat rate = kA/L_total·ΔT.
#[test]
fn one_d_conduction_rod_steady_temperatures_linear_within_1e_9_heat_rate_exact() {
    let (k, a, l, n_solids) = (10.0, 0.01, 0.1, 5usize);
    let n_conductors = n_solids + 1; // including ambient-to-solid links
    let (t_hot, t_cold) = (400.0, 300.0);
    let mut solids = vec![
        json!({ "id": "a1", "type": "ambient", "x": 0, "y": 0, "temperature": t_hot }),
        json!({ "id": "a2", "type": "ambient", "x": 1, "y": 0, "temperature": t_cold }),
    ];
    solids.extend(
        (0..n_solids)
            .map(|i| json!({ "id": format!("s{}", i + 1), "type": "solid", "temperature": 320 })),
    );
    let conductors: Vec<Value> = (0..n_conductors)
        .map(|i| {
            let from = if i == 0 { "a1".to_string() } else { format!("s{i}") };
            let to = if i == n_conductors - 1 { "a2".to_string() } else { format!("s{}", i + 1) };
            json!({ "id": format!("c{}", i + 1), "from": from, "to": to, "type": { "kind": "conduction", "k": k, "area": a, "length": l } })
        })
        .collect();
    let res = steady(&cfg(with_dummy_fluid(json!(solids), json!(conductors))));
    assert!(res.converged);
    let total_r = (n_conductors as f64 * l) / (k * a);
    close(
        res.conductors.as_ref().unwrap()["c1"].heat_rate,
        (t_hot - t_cold) / total_r,
        9,
    );
    for i in 0..n_solids {
        let expected = t_hot - ((i + 1) as f64 / (n_solids + 1) as f64) * (t_hot - t_cold);
        close(
            res.solid_nodes.as_ref().unwrap()[format!("s{}", i + 1).as_str()].temperature,
            expected,
            9,
        );
    }
}

/// Series resistance network: Q = ΔT/(R_cond + R_conv).
#[test]
fn series_resistance_network_total_q_matches_hand_calc_within_0_1_percent() {
    let (k, a, l, h, t_amb, t_fluid) = (10.0, 0.01, 0.1, 100.0, 400.0, 300.0);
    let res = steady(&cfg(make_config(
        json!([bnd("f1", t_fluid)]),
        json!([
            { "id": "a1", "type": "ambient", "x": 0, "y": 0, "temperature": t_amb },
            { "id": "s1", "type": "solid", "x": 1, "y": 0, "temperature": 350 }
        ]),
        json!([
            { "id": "cond1", "from": "a1", "to": "s1", "type": { "kind": "conduction", "k": k, "area": a, "length": l } },
            { "id": "conv1", "from": "s1", "to": "f1", "type": { "kind": "convection", "h": h, "area": a } }
        ]),
        json!([{ "id": "dummy", "from": "f1", "to": "f1", "component": { "type": "flowSource", "massFlow": 0 } }]),
    )));
    assert!(res.converged);
    let (r_cond, r_conv) = (l / (k * a), 1.0 / (h * a));
    let expected_q = (t_amb - t_fluid) / (r_cond + r_conv);
    let actual_q = res.conductors.as_ref().unwrap()["cond1"].heat_rate;
    assert!((actual_q - expected_q).abs() / expected_q < 0.001);
    close(
        res.solid_nodes.as_ref().unwrap()["s1"].temperature,
        t_amb - expected_q * r_cond,
        6,
    );
}

/// Radiation equilibrium: T_eq = (Q/(σεAF) + T_amb⁴)^0.25.
#[test]
fn radiation_equilibrium_matches_analytical_t_eq_within_0_1_percent() {
    let (q, eps, a, f, t_amb): (f64, f64, f64, f64, f64) = (1000.0, 0.8, 0.01, 1.0, 300.0);
    let res = steady(&cfg(with_dummy_fluid(
        json!([
            { "id": "s1", "type": "solid", "temperature": 400, "heatInput": q },
            { "id": "a1", "type": "ambient", "x": 1, "y": 0, "temperature": t_amb }
        ]),
        json!([{ "id": "r1", "from": "s1", "to": "a1", "type": { "kind": "radiation", "emissivity": eps, "area": a, "viewFactor": f } }]),
    )));
    assert!(res.converged);
    let t_eq = (q / (SIGMA * eps * a * f) + t_amb.dpowi(4)).dpowf(0.25);
    assert!((res.solid_nodes.as_ref().unwrap()["s1"].temperature - t_eq).abs() / t_eq < 0.001);
}

#[test]
fn radiation_conduction_combined_balances_to_1e_6_q() {
    let (q, k, a, l, eps, f, t_amb) = (2000.0, 50.0, 0.02, 0.05, 0.6, 1.0, 300.0);
    let res = steady(&cfg(with_dummy_fluid(
        json!([
            { "id": "s1", "type": "solid", "temperature": 500, "heatInput": q },
            { "id": "s2", "type": "solid", "x": 1, "y": 0, "temperature": 400 },
            { "id": "a1", "type": "ambient", "x": 2, "y": 0, "temperature": t_amb }
        ]),
        json!([
            { "id": "cond1", "from": "s1", "to": "s2", "type": { "kind": "conduction", "k": k, "area": a, "length": l } },
            { "id": "rad1", "from": "s2", "to": "a1", "type": { "kind": "radiation", "emissivity": eps, "area": a, "viewFactor": f } }
        ]),
    )));
    assert!(res.converged);
    // Net heat into s1 from conductors + heatInput should be ~0.
    let c = res.conductors.as_ref().unwrap();
    let q_into_s1 = q - c["cond1"].heat_rate; // cond1 runs s1 → s2
    assert!(q_into_s1.abs() < 1e-6 * q, "{q_into_s1}");
}

/// Lumped capacitance transient (Biot ≪ 1): T(t) = T∞ + (T0 − T∞)·exp(−hA·t/(m·cp)).
#[test]
fn lumped_capacitance_matches_exponential_within_1_percent_at_tau_and_3_tau_first_order() {
    let (m, cp, h, a, t0, t_inf) = (1.0, 500.0, 10.0, 1.0, 400.0, 300.0);
    let tau = (m * cp) / (h * a);
    let end_time = 3.0 * tau;
    let analytical = |t: f64| t_inf + (t0 - t_inf) * (-t / tau).dexp();
    let run = |dt: f64| {
        transient(&cfg(json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "transient", "dt": dt, "endTime": end_time, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [bnd("f1", t_inf), bnd("f2", t_inf)],
            "solidNodes": [{ "id": "s1", "type": "solid", "x": 1, "y": 0, "temperature": t0, "mass": m, "cp": cp }],
            "conductors": [{ "id": "c1", "from": "s1", "to": "f1", "type": { "kind": "convection", "h": h, "area": a } }],
            "branches": [source("dummy", "f1", "f2", 0.0)]
        })))
    };
    let (dt1, dt2) = (tau / 50.0, tau / 100.0);
    let (res1, res2) = (run(dt1), run(dt2));
    let s1 = |r: &openflume_core::schema::TransientResult, i: usize| {
        r.solid_nodes.as_ref().unwrap()["s1"].temperature[i]
    };
    let idx_tau1 = (tau / dt1).round() as usize;
    let idx_3tau1 = ((3.0 * tau) / dt1).round() as usize;
    let (t_tau1, t_3tau1) = (s1(&res1, idx_tau1), s1(&res1, idx_3tau1));
    assert!((t_tau1 - analytical(tau)).abs() / t_inf < 0.01);
    assert!((t_3tau1 - analytical(3.0 * tau)).abs() / t_inf < 0.01);
    // Backward-Euler first-order convergence.
    let idx_3tau2 = ((3.0 * tau) / dt2).round() as usize;
    let err1 = (t_3tau1 - analytical(3.0 * tau)).abs();
    let err2 = (s1(&res2, idx_3tau2) - analytical(3.0 * tau)).abs();
    let ratio = err1 / err2;
    assert!((1.5..=3.0).contains(&ratio), "{ratio}");
}

/// Conjugate pipe wall (GFSSP conjugate heat transfer analog).
fn wall_heated_pipe(q: f64, mdot: f64, h: f64, a_conv: f64, wall_t: f64) -> Value {
    make_config(
        json!([bnd("in", 300.0), int("mid", 300.0), bnd("out", 300.0)]),
        json!([{ "id": "wall", "type": "solid", "temperature": wall_t, "heatInput": q }]),
        json!([{ "id": "conv1", "from": "wall", "to": "mid", "type": { "kind": "convection", "h": h, "area": a_conv } }]),
        json!([
            source("b1", "in", "mid", mdot),
            source("b2", "mid", "out", mdot)
        ]),
    )
}

#[test]
fn conjugate_pipe_wall_steady_outlet_t_rise_and_wall_t_match_hand_calc_within_0_5_percent() {
    let (cp, q, mdot, h, a_conv, t_in) = (4182.0, 5000.0, 0.5, 200.0, 0.05, 300.0);
    let res = steady(&cfg(wall_heated_pipe(q, mdot, h, a_conv, 350.0)));
    assert!(res.converged);
    let t_mid = res.nodes["mid"].temperature;
    let expected_dt = q / (mdot * cp);
    assert!((t_mid - (t_in + expected_dt)).abs() / expected_dt < 0.005);
    let t_wall = res.solid_nodes.as_ref().unwrap()["wall"].temperature;
    let expected_wall = t_mid + q / (h * a_conv);
    assert!((t_wall - expected_wall).abs() / expected_wall < 0.005);
    // Global energy conservation: heatInput ≈ net enthalpy out.
    assert!(((mdot * cp * t_mid) - (mdot * cp * t_in) - q).abs() / q < 0.001);
}

/// Counterflow heat exchanger vs ε-NTU with equal capacity rates: ε = NTU/(1+NTU).
fn build_hx(n: usize) -> Value {
    let (th_in, tc_in, mdot, h, a_seg) = (400.0, 300.0, 0.2, 500.0, 0.02);
    let mut nodes = vec![
        bnd("h_in", th_in),
        bnd("h_out", th_in),
        bnd("c_in", tc_in),
        bnd("c_out", tc_in),
    ];
    let (mut solids, mut conductors, mut branches) = (Vec::new(), Vec::new(), Vec::new());
    for i in 1..=n {
        nodes.push(int(&format!("h{i}"), th_in));
        nodes.push(int(&format!("c{i}"), tc_in));
        solids.push(
            json!({ "id": format!("w{i}"), "type": "solid", "temperature": (th_in + tc_in) / 2.0 }),
        );
        conductors.push(json!({ "id": format!("hw{i}"), "from": format!("h{i}"), "to": format!("w{i}"), "type": { "kind": "convection", "h": h, "area": a_seg } }));
        conductors.push(json!({ "id": format!("cw{i}"), "from": format!("w{i}"), "to": format!("c{i}"), "type": { "kind": "convection", "h": h, "area": a_seg } }));
    }
    // Hot stream left → right.
    for i in 0..=n {
        let from = if i == 0 {
            "h_in".to_string()
        } else {
            format!("h{i}")
        };
        let to = if i == n {
            "h_out".to_string()
        } else {
            format!("h{}", i + 1)
        };
        branches.push(source(&format!("hb{}", i + 1), &from, &to, mdot));
    }
    // Cold stream right → left (counterflow).
    branches.push(source("cb1", "c_in", &format!("c{n}"), mdot));
    for i in (2..=n).rev() {
        branches.push(source(
            &format!("cb{}", n - i + 2),
            &format!("c{i}"),
            &format!("c{}", i - 1),
            mdot,
        ));
    }
    branches.push(source(&format!("cb{}", n + 1), "c1", "c_out", mdot));
    make_config(
        json!(nodes),
        json!(solids),
        json!(conductors),
        json!(branches),
    )
}

#[test]
fn counterflow_heat_exchanger_duty_within_5_percent_of_eps_ntu_and_increases_with_segments() {
    let (cp, mdot, h, a_seg) = (4182.0, 0.2, 500.0, 0.02);
    let c = mdot * cp;
    // Overall conductance per segment: 1/(1/(hA)+1/(hA)) = hA/2.
    let ua_seg = (h * a_seg) / 2.0;
    for n_seg in [1usize, 3] {
        let res = steady(&cfg(build_hx(n_seg)));
        assert!(res.converged);
        let th_out = res.nodes[format!("h{n_seg}").as_str()].temperature;
        let tc_out = res.nodes["c1"].temperature;
        let duty = (c * (400.0 - th_out) + c * (tc_out - 300.0)) / 2.0;
        let ntu = (n_seg as f64 * ua_seg) / c;
        let expected = (ntu / (1.0 + ntu)) * c * (400.0 - 300.0);
        assert!((duty - expected).abs() / expected < 0.05, "nSeg {n_seg}");
    }
    let duty = |n: usize| {
        c * (400.0 - steady(&cfg(build_hx(n))).nodes[format!("h{n}").as_str()].temperature)
    };
    assert!(duty(3) > duty(1));
}

/// Transient solid + fluid coupling: step heat into wall → fluid outlet
/// temperature responds with lag.
#[test]
fn transient_solid_fluid_coupling_final_values_match_steady_monotone_no_nan() {
    let (q, mdot, h, a_conv, dt, end_time) = (3000.0, 0.3, 200.0, 0.03, 0.5, 40.0);
    let steady_doc = wall_heated_pipe(q, mdot, h, a_conv, 340.0);
    let st = steady(&cfg(steady_doc.clone()));
    assert!(st.converged);
    let mut tr = steady_doc;
    tr["settings"] = json!({ "mode": "transient", "dt": dt, "endTime": end_time, "tolerance": 1e-8, "maxIterations": 300, "relaxation": 0.9 });
    tr["nodes"][1]["volume"] = json!(0.01);
    tr["solidNodes"][0]["mass"] = json!(0.05);
    tr["solidNodes"][0]["cp"] = json!(800);
    let res = transient(&cfg(tr));
    assert!(res.converged);
    let wall = &res.solid_nodes.as_ref().unwrap()["wall"].temperature;
    let fluid = &res.nodes["mid"].temperature;
    assert!(wall.iter().chain(fluid.iter()).all(|t| !t.is_nan()));
    let (final_wall, final_fluid) = (*wall.last().unwrap(), *fluid.last().unwrap());
    let st_wall = st.solid_nodes.as_ref().unwrap()["wall"].temperature;
    assert!((final_wall - st_wall).abs() / st_wall < 0.01);
    assert!((final_fluid - st.nodes["mid"].temperature).abs() / st.nodes["mid"].temperature < 0.01);
    // Monotone approach (non-oscillatory after the initial transient).
    for i in 2..wall.len() {
        let (d1, d2) = (wall[i - 1] - wall[i - 2], wall[i] - wall[i - 1]);
        if d1.abs() < 0.01 {
            break; // essentially settled
        }
        assert!(d1 * d2 >= -1e-6, "i={i}");
    }
}
