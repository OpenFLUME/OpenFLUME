//! Turbines, compressors and shafts: closed-form isentropic work, map
//! interpolation and the affinity extension, the Stodola ellipse, shaft
//! spin-up against its closed form, steady power balance closure, the
//! analytic Jacobian against finite differences, and validation.
//!
//! References:
//! * Saravanamuttoo, Rogers, Cohen, Straznicky & Nix, *Gas Turbine Theory*,
//!   7th ed., Pearson 2017, §2.1 (isentropic work), §4.6 and §8.1 (maps).
//! * Dixon & Hall, *Fluid Mechanics and Thermodynamics of Turbomachinery*,
//!   7th ed., 2014, §2.4 (similarity), §4.5 (velocity ratio).
//! * Cooke, J. Eng. Gas Turbines Power 107(3):596–606, 1985 (ellipse law).
//!
//! The compressor map below is parametric (shaped by the affinity laws,
//! describing no real machine); the published T-MATS maps are exercised by
//! the shipped single-spool gas turbine example.

mod support;

use openflume_core::components::turbomachinery::{
    Extend, MachineInlet, RPM_TO_RAD_S, grid_eval, ideal_isentropic_dh,
};
use openflume_core::components::{Compressor, Pump, Turbine};
use openflume_core::math::DetMath;
use openflume_core::schema::CompressorMap;
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady_json, transient_json};

const R_AIR: f64 = 287.05;
const CP_AIR: f64 = 1004.675;
const G_AIR: f64 = 1.4;
const K_AIR: f64 = (G_AIR - 1.0) / G_AIR;

fn air() -> Value {
    json!({ "model": "idealGas", "params": { "R": R_AIR, "gamma": G_AIR, "mu": 1.8e-5, "cp": CP_AIR } })
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

/// Parametric three-line map: corrected speed in rpm, corrected flow kg/s.
fn test_map_json() -> Value {
    let speeds = [30000.0, 40000.0, 50000.0];
    let flow: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| [0.20, 0.26, 0.30, 0.31].map(|w| w * n / 50000.0).to_vec())
        .collect();
    let pr: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| {
            let k = (n / 50000.0) * (n / 50000.0);
            [1.6, 1.4, 1.0, 0.5].map(|r| 1.0 + r * k).to_vec()
        })
        .collect();
    json!({
        "speeds": speeds, "betas": [0.0, 0.4, 0.8, 1.0], "flow": flow, "pressureRatio": pr,
        "efficiency": [[0.70, 0.78, 0.76, 0.68], [0.72, 0.80, 0.78, 0.70], [0.71, 0.79, 0.77, 0.69]],
        "source": "parametric test map"
    })
}

fn test_map() -> CompressorMap {
    serde_json::from_value(test_map_json()).unwrap()
}

fn ellipse_turbine(speed: f64, eff: f64) -> Value {
    json!({ "type": "turbine", "speed": speed, "flowModel": "ellipse",
        "designMassFlow": 0.05, "designInletPressure": 3.0e5, "designInletTemperature": 400.0,
        "designPressureRatio": 2.0, "efficiency": eff })
}

fn turbine_line() -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": air(),
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 3.0e5, "temperature": 400.0 },
            { "id": "mid", "type": "internal", "pressure": 1.5e5, "temperature": 350.0, "volume": 1e-3 },
            { "id": "out", "type": "boundary", "pressure": 1.0e5, "temperature": 300.0 }
        ],
        "branches": [
            { "id": "t", "from": "in", "to": "mid", "initialMdot": 0.05,
              "component": ellipse_turbine(30000.0, 0.7) },
            { "id": "o", "from": "mid", "to": "out", "initialMdot": 0.05,
              "component": { "type": "orifice", "area": 2.0e-4, "cd": 0.8 } }
        ]
    })
}

fn compressor_line(speed: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": air(),
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 101325.0, "temperature": 288.15 },
            { "id": "mid", "type": "internal", "pressure": 1.5e5, "temperature": 330.0, "volume": 1e-3 },
            { "id": "out", "type": "boundary", "pressure": 101325.0, "temperature": 288.15 }
        ],
        "branches": [
            { "id": "c", "from": "in", "to": "mid", "initialMdot": 0.25,
              "component": { "type": "compressor", "speed": speed, "map": test_map_json() } },
            { "id": "o", "from": "mid", "to": "out", "initialMdot": 0.25,
              "component": { "type": "orifice", "area": 6.0e-4, "cd": 0.8 } }
        ]
    })
}

// ── closed forms ──────────────────────────────────────────────────────────

#[test]
fn ideal_gas_isentropic_work_closed_form() {
    // Saravanamuttoo §2.1: Δh_s = cp T₁ (PR^((γ−1)/γ) − 1).  PR = 2, 300 K:
    // 2^(2/7) = 1.2190137, Δh_s = 1004.675·300·0.2190137 = 66011.3 J/kg.
    let dh = ideal_isentropic_dh(CP_AIR, G_AIR, 300.0, 1.0e5, 2.0e5);
    assert!(rel(dh, CP_AIR * 300.0 * (2.0_f64.dpowf(K_AIR) - 1.0)) < 1e-14);
    assert!((dh - 66011.3).abs() < 0.1, "{dh}");
    // An expansion is the negative of the compression at the inverse ratio
    // from the outlet state.
    let back = ideal_isentropic_dh(CP_AIR, G_AIR, 300.0 + dh / CP_AIR, 2.0e5, 1.0e5);
    assert!(rel(-back, dh) < 1e-12);
}

#[test]
fn turbine_exhaust_temperature_and_power_close_in_a_network() {
    // T₂ = T₁ [1 − η (1 − PR^(−(γ−1)/γ))], W = ṁ cp (T₁ − T₂).
    let r = steady_json(turbine_line());
    assert!(r.converged);
    let b = &r.branches["t"];
    let perf = b.turbomachine.expect("performance");
    let pr = 3.0e5 / r.nodes["mid"].pressure;
    assert!(rel(perf.pressure_ratio, pr) < 1e-12);
    let t2 = 400.0 * (1.0 - 0.7 * (1.0 - pr.dpowf(-K_AIR)));
    assert!(
        rel(r.nodes["mid"].temperature, t2) < 1e-9,
        "T₂ {}",
        r.nodes["mid"].temperature
    );
    assert!(rel(perf.outlet_temperature, t2) < 1e-9);
    assert!(rel(perf.power, b.mdot * CP_AIR * (400.0 - t2)) < 1e-9);
    assert!(rel(perf.torque, perf.power / (30000.0 * RPM_TO_RAD_S)) < 1e-12);
    // Ellipse: ṁ = K p₁/√T₁ √(1 − PR⁻²), K from the design point.
    let k = Turbine::ellipse_constant(0.05, 3.0e5, 400.0, 2.0);
    let mdot = k * 3.0e5 / 400.0_f64.sqrt() * (1.0 - 1.0 / (pr * pr)).sqrt();
    assert!(rel(b.mdot, mdot) < 1e-9, "ṁ {} vs {mdot}", b.mdot);
    let c = r.energy_closure.as_ref().expect("closure");
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

#[test]
fn compressor_delivery_temperature_closed_form() {
    // T₂ = T₁ [1 + (PR^((γ−1)/γ) − 1)/η] with η the map efficiency at the
    // operating point.
    let r = steady_json(compressor_line(45000.0));
    assert!(r.converged, "{:?}", r.warnings);
    let perf = r.branches["c"].turbomachine.expect("performance");
    let pr = r.nodes["mid"].pressure / 101325.0;
    let t2 = 288.15 * (1.0 + (pr.dpowf(K_AIR) - 1.0) / perf.efficiency);
    assert!(rel(r.nodes["mid"].temperature, t2) < 1e-9);
    assert!(rel(perf.power, r.branches["c"].mdot * CP_AIR * (t2 - 288.15)) < 1e-9);
    assert!(perf.surge_margin.unwrap() > 0.0);
    assert!(!perf.surge && !perf.choke && !perf.outside_map);
    // At ISA inlet the corrected quantities are the physical ones.
    assert!(rel(perf.corrected_flow, r.branches["c"].mdot) < 1e-12);
    assert!(rel(perf.corrected_speed, 45000.0) < 1e-12);
}

#[test]
fn map_interpolation_reproduces_every_map_point() {
    let m = test_map();
    for (i, &n) in m.speeds.iter().enumerate() {
        for (k, &b) in m.betas.iter().enumerate() {
            for table in [&m.flow, &m.pressure_ratio, &m.efficiency] {
                let v = grid_eval(&m.speeds, &m.betas, table, n, b, Extend::Linear);
                assert!((v - table[i][k]).abs() < 1e-14, "({n}, {b})");
            }
        }
    }
    // The compressor at a map point delivers exactly that point's flow.
    let c = Compressor::new(m.clone(), 40000.0);
    let inlet = MachineInlet {
        p: 101325.0,
        t: 288.15,
    };
    let pt = c.operating_point(&inlet, 101325.0 * m.pressure_ratio[1][1]);
    assert!(rel(pt.mdot, m.flow[1][1]) < 1e-12, "{}", pt.mdot);
    assert!(rel(pt.efficiency, m.efficiency[1][1]) < 1e-12);
}

#[test]
fn compressor_corrected_flow_scaling() {
    // Same corrected state, hot and pressurised inlet: ṁ√θ/δ unchanged.
    let c = Compressor::new(test_map(), 40000.0 * 2.0_f64.sqrt());
    let cold = Compressor::new(test_map(), 40000.0);
    let a = cold.operating_point(
        &MachineInlet {
            p: 101325.0,
            t: 288.15,
        },
        1.5 * 101325.0,
    );
    let b = c.operating_point(
        &MachineInlet {
            p: 3.0 * 101325.0,
            t: 2.0 * 288.15,
        },
        4.5 * 101325.0,
    );
    assert!(rel(b.mdot, a.mdot * 3.0 / 2.0_f64.sqrt()) < 1e-12);
    assert!(rel(b.map.corrected_flow, a.map.corrected_flow) < 1e-12);
}

#[test]
fn below_the_map_the_compressor_follows_the_affinity_laws() {
    // Dixon & Hall §2.4: at similar points W ∝ N and PR − 1 ∝ N².
    let m = test_map();
    let inlet = MachineInlet {
        p: 101325.0,
        t: 288.15,
    };
    let base = Compressor::new(m.clone(), 30000.0);
    let half = Compressor::new(m.clone(), 15000.0);
    let pr = m.pressure_ratio[0][2];
    let a = base.operating_point(&inlet, 101325.0 * pr);
    let b = half.operating_point(&inlet, 101325.0 * (1.0 + (pr - 1.0) / 4.0));
    assert!(rel(b.mdot, 0.5 * a.mdot) < 1e-12);
    assert!(rel(b.efficiency, a.efficiency) < 1e-12);
    assert!(b.map.flags.below_speed && !a.map.flags.below_speed);
}

#[test]
fn surge_and_choke_flags() {
    let m = test_map();
    let c = Compressor::new(m.clone(), 50000.0);
    let inlet = MachineInlet {
        p: 101325.0,
        t: 288.15,
    };
    let surge = c.operating_point(&inlet, 101325.0 * (m.pressure_ratio[2][0] + 0.05));
    assert!(surge.map.flags.surge && surge.map.surge_margin.unwrap() < 0.0);
    let choke = c.operating_point(&inlet, 101325.0 * (m.pressure_ratio[2][3] - 0.05));
    assert!(choke.map.flags.choke && !choke.map.flags.surge);
    let r = steady_json(compressor_line(52000.0));
    let w = r.warnings.unwrap_or_default();
    assert!(w.iter().any(|w| w.contains("outside the map")), "{w:?}");
}

#[test]
fn pump_shaft_torque_follows_the_affinity_laws() {
    // P = Q ΔP/η: at similar points Q ∝ N, ΔP ∝ N², so τ = P/ω ∝ N².
    let curve = vec![[0.0, 4.0e6], [5e-4, 3.6e6], [1e-3, 2.6e6], [1.5e-3, 0.0]];
    let at = |n: f64, q: f64| {
        Pump::new(curve.clone())
            .with_speed(30000.0, n)
            .with_efficiency(Some(0.6))
            .shaft_torque(q)
    };
    let t1 = at(30000.0, 1e-3);
    let t2 = at(15000.0, 5e-4);
    assert!(rel(t1, 1e-3 * 2.6e6 / 0.6 / (30000.0 * RPM_TO_RAD_S)) < 1e-12);
    assert!(rel(t2, 0.25 * t1) < 1e-12);
}

// ── shafts ────────────────────────────────────────────────────────────────

/// A velocity-ratio turbine between fixed boundaries on a free shaft.  The
/// ellipse flow does not depend on speed, so the torque is linear in ω:
/// τ = A − B ω with A = ṁ η_p Δh_s D/(c₀ ν_opt) and B = ṁ η_p Δh_s D²/(4 c₀² ν_opt²)
/// (Dixon & Hall §4.5), runaway ω* = A/B = 4 c₀ ν_opt/D and spin-up time
/// constant I/B.
const D_MEAN: f64 = 0.1;
const NU_OPT: f64 = 0.4;
const ETA_PEAK: f64 = 0.6;
const INERTIA: f64 = 1e-4;

fn free_turbine(mode: &str, damping: f64) -> Value {
    json!({
        "settings": { "mode": mode, "dt": 1e-3, "endTime": 1.0, "tolerance": 1e-10,
                      "maxIterations": 200, "timeStepping": "fixed" },
        "fluid": air(),
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 5.0e5, "temperature": 500.0 },
            { "id": "out", "type": "boundary", "pressure": 1.0e5, "temperature": 300.0 }
        ],
        "branches": [
            { "id": "t", "from": "in", "to": "out", "initialMdot": 0.1,
              "component": { "type": "turbine", "speed": 0, "flowModel": "ellipse",
                 "designMassFlow": 0.1, "designInletPressure": 5.0e5, "designInletTemperature": 500.0,
                 "designPressureRatio": 5.0, "efficiency": ETA_PEAK,
                 "meanDiameter": D_MEAN, "designVelocityRatio": NU_OPT } }
        ],
        "shafts": [{ "id": "s", "members": [{ "branch": "t" }], "speed": if mode == "steady" { 60000.0 } else { 0.0 },
                     "inertia": INERTIA, "damping": damping }]
    })
}

fn torque_line() -> (f64, f64) {
    let dh = CP_AIR * 500.0 * (1.0 - 5.0_f64.dpowf(-K_AIR));
    let c0 = (2.0 * dh).sqrt();
    let mdot = 0.1;
    let a = mdot * ETA_PEAK * dh * D_MEAN / (c0 * NU_OPT);
    let b = mdot * ETA_PEAK * dh * D_MEAN * D_MEAN / (4.0 * c0 * c0 * NU_OPT * NU_OPT);
    (a, b)
}

#[test]
fn shaft_spin_up_matches_the_closed_form() {
    let (a, b) = torque_line();
    let r = transient_json(free_turbine("transient", 0.0));
    assert!(r.converged);
    let w: Vec<f64> = r.shafts.as_ref().unwrap()["s"]
        .speed
        .iter()
        .map(|n| n * RPM_TO_RAD_S)
        .collect();
    let dt = 1e-3;
    // The member torque is taken at the accepted state, so the discrete
    // speeds are ω_n = ω*(1 − (1 − dt B/I)ⁿ), exact to rounding.  The sample
    // at step n holds the speed that step was solved at, ω_(n−1), with the
    // torques of that state; ω_n enters at step n + 1.
    let w_star = a / b;
    let q = 1.0 - dt * b / INERTIA;
    for (n, &wn) in w.iter().enumerate() {
        let exact = w_star * (1.0 - q.dpowi(n.saturating_sub(1) as i32));
        assert!(
            (wn - exact).abs() <= 1e-9 * w_star,
            "step {n}: {wn} vs {exact}"
        );
    }
    // Against the continuous ω*(1 − e^(−tB/I)) at the start of the step the
    // sample was solved over (the speed of that step): first-order in dt.
    let tau = INERTIA / b;
    for (n, &t) in r.times.iter().enumerate() {
        let t_solved = if n == 0 { t } else { r.times[n - 1] };
        let cont = w_star * (1.0 - (-t_solved / tau).dexp());
        assert!((w[n] - cont).abs() <= 0.5 * dt / tau * w_star, "t {t}");
    }
    // The time constant itself: 1 − 1/e of ω* at t = τ.
    let k = r.times.iter().position(|&t| t >= tau).unwrap();
    assert!((w[k] / w_star - (1.0 - (-1.0_f64).dexp())).abs() < 0.01);
}

#[test]
fn steady_shaft_finds_the_runaway_speed() {
    let (a, b) = torque_line();
    let r = steady_json(free_turbine("steady", 0.0));
    assert!(r.converged, "{:?}", r.warnings);
    let s = &r.shafts.as_ref().unwrap()["s"];
    assert!(rel(s.speed * RPM_TO_RAD_S, a / b) < 1e-7, "{}", s.speed);
    // With viscous loss c: A − Bω = cω.
    let c = 2e-4;
    let r = steady_json(free_turbine("steady", c));
    let s = &r.shafts.as_ref().unwrap()["s"];
    assert!(rel(s.speed * RPM_TO_RAD_S, a / (b + c)) < 1e-7);
    assert!(s.net_torque.abs() < 1e-8 * s.loss_torque);
}

#[test]
fn the_t0_sample_reports_no_performance_from_the_unsolved_flow() {
    // t = 0 records the initial conditions: the branch flow is the
    // `initialMdot` guess, so the flow-dependent performance is NaN and the
    // state-only quantities (speed, pressure ratio) are the initial ones.
    let r = transient_json(free_turbine("transient", 0.0));
    let perf = r.branches["t"].flow.turbomachine.as_ref().expect("history");
    assert_eq!(perf.speed.len(), r.times.len());
    assert_eq!(perf.speed[0], 0.0);
    assert!(perf.pressure_ratio[0] > 1.0);
    for v in [
        perf.power[0],
        perf.torque[0],
        perf.efficiency[0],
        perf.corrected_flow[0],
        perf.outlet_temperature[0],
    ] {
        assert!(v.is_nan(), "{v}");
    }
    assert!(perf.power[1..].iter().all(|p| p.is_finite()));
}

fn turbocharger(friction: f64, damping: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": air(),
        "nodes": [
            { "id": "amb", "type": "boundary", "pressure": 101325.0, "temperature": 288.15 },
            { "id": "plenum", "type": "internal", "pressure": 1.5e5, "temperature": 330.0, "volume": 1e-3 },
            { "id": "hot", "type": "boundary", "pressure": 2.5e5, "temperature": 900.0 },
            { "id": "exh", "type": "internal", "pressure": 1.2e5, "temperature": 800.0, "volume": 1e-3 },
            { "id": "sink", "type": "boundary", "pressure": 101325.0, "temperature": 288.15 }
        ],
        "branches": [
            { "id": "c", "from": "amb", "to": "plenum", "initialMdot": 0.25,
              "component": { "type": "compressor", "speed": 40000, "map": test_map_json() } },
            { "id": "load", "from": "plenum", "to": "sink", "initialMdot": 0.25,
              "component": { "type": "orifice", "area": 6.0e-4, "cd": 0.8 } },
            { "id": "t", "from": "hot", "to": "exh", "initialMdot": 0.2,
              "component": { "type": "turbine", "speed": 40000, "flowModel": "ellipse",
                 "designMassFlow": 0.2, "designInletPressure": 2.5e5, "designInletTemperature": 900.0,
                 "designPressureRatio": 2.0, "efficiency": 0.75 } },
            { "id": "tail", "from": "exh", "to": "sink", "initialMdot": 0.2,
              "component": { "type": "orifice", "area": 1.2e-3, "cd": 0.8 } }
        ],
        "shafts": [{ "id": "tc", "members": [{ "branch": "c" }, { "branch": "t" }], "speed": 40000,
                     "frictionTorque": friction, "damping": damping }]
    })
}

#[test]
fn steady_turbocharger_power_balance_closes() {
    let r = steady_json(turbocharger(0.01, 1e-5));
    assert!(r.converged, "{:?}", r.warnings);
    let s = &r.shafts.as_ref().unwrap()["tc"];
    let w = s.speed * RPM_TO_RAD_S;
    let pc = r.branches["c"].turbomachine.unwrap().power;
    let pt = r.branches["t"].turbomachine.unwrap().power;
    let loss = (0.01 + 1e-5 * w) * w;
    assert!(
        rel(pt, pc + loss) < 1e-7,
        "turbine {pt} vs compressor {pc} + loss {loss}"
    );
    assert!(rel(s.member_torques["t"], pt / w) < 1e-12);
    assert!(rel(-s.member_torques["c"], pc / w) < 1e-12);
    assert!(s.iterations.unwrap() > 0);
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

// ── Jacobian ──────────────────────────────────────────────────────────────

fn probe(v: Value) -> (Vec<Vec<f64>>, Vec<Vec<f64>>, usize) {
    let config = cfg(v);
    let ctx = build_solver_context(&config).unwrap();
    let state = create_initial_state(&ctx, &config).unwrap();
    let p = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(0.01),
            t: Some(0.01),
            prev_state: Some(&state),
        },
        None,
    )
    .unwrap();
    (p.hybrid.to_rows(), p.fd.to_rows(), ctx.n_int)
}

fn assert_jacobian_matches(v: Value) {
    let (hybrid, fd, _) = probe(v);
    for (i, (h, f)) in hybrid.iter().zip(&fd).enumerate() {
        let scale = h.iter().chain(f).fold(0.0_f64, |m, x| m.max(x.abs()));
        for k in 0..h.len() {
            let tol = 1e-4 * scale.max(1e-12);
            assert!(
                (h[k] - f[k]).abs() <= tol,
                "row {i} col {k}: analytic {} vs fd {}",
                h[k],
                f[k]
            );
        }
    }
}

fn transient_of(mut v: Value) -> Value {
    v["settings"] = json!({ "mode": "transient", "dt": 0.01, "endTime": 0.1, "tolerance": 1e-10, "maxIterations": 200 });
    v
}

#[test]
fn turbine_and_compressor_jacobians_match_finite_differences() {
    // Mass-flow-law rows and the shaft work in the outlet energy rows,
    // analytic through the map, the ellipse and the ideal-gas isentrope.
    assert_jacobian_matches(transient_of(turbine_line()));
    assert_jacobian_matches(transient_of(compressor_line(45000.0)));
    let mut tc = transient_of(turbocharger(0.0, 0.0));
    tc["shafts"][0]["inertia"] = json!(1e-4);
    assert_jacobian_matches(tc);
}

// ── validation ────────────────────────────────────────────────────────────

#[test]
fn validation_rejects_bad_machines_and_shafts() {
    let mut v = turbine_line();
    v["branches"][0]["component"] = json!({ "type": "turbine", "speed": 1000 });
    let errs = validate_network(&cfg(v)).join("\n");
    assert!(errs.contains("requires a map or a flowModel"), "{errs}");

    let mut v = compressor_line(40000.0);
    v["branches"][0]["component"]["map"]["pressureRatio"][0] = json!([1.0, 1.1, 1.2, 1.3]);
    let errs = validate_network(&cfg(v)).join("\n");
    assert!(errs.contains("pressureRatio must fall"), "{errs}");

    let mut v = turbocharger(0.0, 0.0);
    v["shafts"][0]["members"] = json!([{ "branch": "load" }, { "branch": "nope" }]);
    let errs = validate_network(&cfg(v)).join("\n");
    assert!(
        errs.contains("must be a pump, turbine or compressor"),
        "{errs}"
    );
    assert!(errs.contains("is not a branch"), "{errs}");

    let mut v = transient_of(turbocharger(0.0, 0.0));
    v["shafts"][0].as_object_mut().unwrap().remove("inertia");
    let errs = validate_network(&cfg(v)).join("\n");
    assert!(errs.contains("needs an inertia"), "{errs}");

    // A fixed-efficiency turbine has no torque at rest.
    let mut v = turbocharger(0.0, 0.0);
    v["branches"][2]["component"] = ellipse_turbine(40000.0, 0.7);
    v["shafts"][0]["speed"] = json!(0);
    let ok = validate_network(&cfg(v.clone()));
    assert!(ok.iter().any(|e| e.contains("no torque at rest")), "{ok:?}");

    let mut v = compressor_line(40000.0);
    v["fluid"] =
        json!({ "model": "incompressible", "params": { "rho": 1000, "mu": 1e-3, "cp": 4180 } });
    let errs = validate_network(&cfg(v)).join("\n");
    assert!(errs.contains("compress"), "{errs}");
}

// ── real fluid and the nozzle flow model ─────────────────────────────────

#[test]
fn real_fluid_turbine_matches_the_ideal_gas_at_low_pressure() {
    // N₂ at 3 bar, 400 K is nearly ideal (Z ≈ 1.000); the HEOS isentrope
    // and the constant-γ closed form agree to the real-gas departure.
    let mut v = turbine_line();
    v["fluid"] = json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } });
    let r = steady_json(v);
    assert!(r.converged, "{:?}", r.warnings);
    let pr = 3.0e5 / r.nodes["mid"].pressure;
    let (cp, k) = (1041.0, 0.4 / 1.4);
    let t2 = 400.0 * (1.0 - 0.7 * (1.0 - pr.dpowf(-k)));
    assert!(
        (r.nodes["mid"].temperature - t2).abs() < 0.5,
        "{} vs {t2}: {:?} {:?}",
        r.nodes["mid"].temperature,
        r.branches["t"],
        r.energy_closure
    );
    let perf = r.branches["t"].turbomachine.unwrap();
    assert!(rel(perf.power, r.branches["t"].mdot * cp * (400.0 - t2)) < 1e-2);
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.worst_node_relative < 1e-8, "{c:?}");
}

#[test]
fn nozzle_flow_turbine_chokes() {
    // Choked stator throat: ṁ = A p₀ Γ/√(R T₀), Γ(1.4) = 0.684731, and the
    // flow no longer depends on the exhaust pressure.
    let mut v = turbine_line();
    v["branches"][0]["component"] = json!({ "type": "turbine", "speed": 30000, "flowModel": "nozzle",
        "nozzleArea": 6.0e-5, "efficiency": 0.6 });
    let r = steady_json(v);
    assert!(r.converged, "{:?}", r.warnings);
    let gamma_fn = 1.4_f64.sqrt() * (1.0_f64 / 1.2).dpowi(3);
    let choked = 6.0e-5 * 3.0e5 * gamma_fn / (R_AIR * 400.0).sqrt();
    assert!(r.nodes["mid"].pressure < 0.528 * 3.0e5);
    assert!(
        rel(r.branches["t"].mdot, choked) < 1e-9,
        "{}",
        r.branches["t"].mdot
    );
    assert!(r.branches["t"].turbomachine.unwrap().choke);
}

// ── operation outside the design direction ────────────────────────────────

fn fixture(name: &str) -> openflume_core::schema::NetworkConfig {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    openflume_core::text::parse_text(&std::fs::read_to_string(path).unwrap())
        .config
        .expect("fixture parses and validates")
}

#[test]
fn compressor_below_pressure_ratio_one_expands_irreversibly() {
    // The T-MATS HPC map at 30 % corrected speed, driven from 200 kPa into
    // 100 kPa: the operating point lies past choke at PR ≈ 0.54, η ≈ 0.246.
    // An adiabatic machine must keep Δh_s ≤ Δh ≤ 0 (outlet entropy at least
    // the inlet's); the work rule is Δh = η·Δh_s (Dixon & Hall 2014, §1.11).
    let r = support::solve::steady(&fixture("compressor-below-pressure-ratio-1.fn"));
    assert!(r.converged);
    let (cp, gas_r) = (1004.5, 287.0);
    let k = 0.4 / 1.4;
    let p = r.branches["mc"].turbomachine.unwrap();
    let (p_in, t_in) = (r.nodes["a"].pressure, r.nodes["a"].temperature);
    let (p_out, t_out) = (r.nodes["m"].pressure, r.nodes["m"].temperature);
    let mdot = r.branches["mc"].mdot;
    assert!(p.pressure_ratio < 1.0 && mdot > 0.0, "{p:?}");
    let t_s = t_in * p.pressure_ratio.dpowf(k);
    // Δh = η Δh_s, closed form for the constant-cp gas: 1e-9 relative.
    assert!(
        rel(t_out - t_in, p.efficiency * (t_s - t_in)) < 1e-9,
        "{t_out} K vs {t_s} K"
    );
    assert!(t_s < t_out && t_out < t_in);
    // Second law: s_out − s_in = cp ln(T_out/T_in) − R ln(p_out/p_in) ≥ 0.
    let ds = cp * (t_out / t_in).dln() - gas_r * (p_out / p_in).dln();
    assert!(ds > 0.0, "entropy change {ds} J/(kg K)");
    // Energy: the shaft receives exactly the enthalpy the flow gives up
    // (1e-9 relative), and the energy balance closes within its 1e-4 bound.
    assert!(rel(-p.power, mdot * cp * (t_in - t_out)) < 1e-9);
    let c = r.energy_closure.as_ref().unwrap();
    assert!(
        c.global_relative < 1e-9 && c.worst_node_relative < 1e-9,
        "{c:?}"
    );
    let w = r.warnings.unwrap_or_default();
    assert!(
        w.iter()
            .any(|w| w.contains("compressor below pressure ratio 1")),
        "{w:?}"
    );
}

#[test]
fn reversed_turbine_does_no_work_and_warns() {
    // T-MATS HPT map with the back pressure above the inlet: flow runs
    // from the 300 kPa side through the turbine, which only throttles.
    let r = support::solve::steady(&fixture("turbine-reverse-flow.fn"));
    assert!(r.converged);
    let mdot = r.branches["mc"].mdot;
    let p = r.branches["mc"].turbomachine.unwrap();
    assert!(mdot < 0.0);
    assert_eq!(p.power, 0.0);
    // Isenthalpic for the constant-cp gas: the throttled flow leaves at the
    // temperature it entered with (1e-12 relative), from the high to the
    // low pressure, so its entropy rises.
    assert!(rel(r.nodes["m"].temperature, 1500.0) < 1e-12);
    assert!(r.nodes["m"].pressure > r.nodes["a"].pressure);
    let w = r.warnings.unwrap_or_default();
    assert!(
        w.iter()
            .any(|w| w.contains("flow runs backwards through the turbine")),
        "{w:?}"
    );
}

/// A motor-driven pump on a shaft, pumping water from a tank through an
/// orifice; the pump flow follows the shaft speed.
fn motor_pump(stepping: Value) -> Value {
    let mut settings = json!({ "mode": "transient", "dt": 2e-3, "endTime": 0.1,
        "tolerance": 1e-10, "maxIterations": 200 });
    for (k, v) in stepping.as_object().unwrap() {
        settings[k] = v.clone();
    }
    json!({
        "settings": settings,
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "tank", "type": "boundary", "pressure": 2.0e5, "temperature": 293.15 },
            { "id": "out", "type": "internal", "pressure": 1.0e6, "temperature": 293.15, "volume": 1e-3 },
            { "id": "sink", "type": "boundary", "pressure": 2.0e5, "temperature": 293.15 }
        ],
        "branches": [
            { "id": "pump", "from": "tank", "to": "out", "initialMdot": 0.5,
              "component": { "type": "pump", "curve": [[0, 4.0e6], [5e-4, 3.6e6], [1e-3, 2.6e6], [1.5e-3, 0]],
                 "ratedSpeed": 30000, "speed": 15000, "efficiency": 0.5,
                 "lockedRotorK": 10, "lockedRotorArea": 1.13e-4 } },
            { "id": "o", "from": "out", "to": "sink", "initialMdot": 0.5,
              "component": { "type": "orifice", "area": 2.3e-5, "cd": 0.6 } }
        ],
        "shafts": [{ "id": "s", "members": [{ "branch": "pump" }], "speed": 15000,
                     "inertia": 3e-4, "motorTorque": 2.0 }]
    })
}

/// Every shaft sample belongs to its recorded state: the pump's rise at the
/// sampled speed and the sampled flow is the recorded pressure rise
/// (1e-9 of the rise), and the pump torque is the one of that speed and flow.
fn assert_shaft_samples_match_states(r: &openflume_core::schema::TransientResult) {
    let s = &r.shafts.as_ref().unwrap()["s"];
    let curve = vec![[0.0, 4.0e6], [5e-4, 3.6e6], [1e-3, 2.6e6], [1.5e-3, 0.0]];
    let rho = 998.0;
    let n_samples = s.speed.len();
    assert_eq!(n_samples, r.times.len());
    assert!(
        s.speed[n_samples - 1] > 1.2 * s.speed[0],
        "the shaft spins up"
    );
    for n in 1..n_samples {
        let pump = Pump::new(curve.clone())
            .with_speed(30000.0, s.speed[n])
            .with_efficiency(Some(0.5));
        let q = r.branches["pump"].mdot[n] / rho;
        let rise = r.nodes["out"].pressure[n] - r.nodes["tank"].pressure[n];
        assert!(
            (pump.rise(q) - rise).abs() < 1e-9 * rise,
            "sample {n}: rise {} at {} rpm vs recorded {rise}",
            pump.rise(q),
            s.speed[n]
        );
        assert!(
            rel(-s.member_torques["pump"][n], pump.shaft_torque(q)) < 1e-9,
            "sample {n}"
        );
    }
}

#[test]
fn transient_shaft_samples_hold_the_speed_their_state_was_solved_at() {
    let fixed = transient_json(motor_pump(json!({ "timeStepping": "fixed" })));
    assert!(fixed.converged);
    assert_shaft_samples_match_states(&fixed);
    // Fixed steps: the next sample's speed is this one advanced by this
    // sample's net torque, I Δω/dt = τ_net (no damping, no friction), to
    // rounding.
    let s = &fixed.shafts.as_ref().unwrap()["s"];
    for n in 1..s.speed.len() - 1 {
        let accel = 3e-4 * (s.speed[n + 1] - s.speed[n]) * RPM_TO_RAD_S / 2e-3;
        assert!(rel(accel, s.net_torque[n]) < 1e-9, "sample {n}");
    }
    let adaptive = transient_json(motor_pump(json!({ "timeStepping": "adaptive",
        "adaptive": { "dtMin": 1e-4, "dtMax": 1e-2, "relTol": 1e-4, "safety": 0.9 } })));
    assert!(adaptive.converged);
    assert_shaft_samples_match_states(&adaptive);
}
