//! Port of `flowScaledTolerance.test.ts`: flow-scaled mass rows in the Newton
//! stopping test (`MASS_ROW_REF_FLOW` in `solver::step`).  A syringe pump
//! charging a trapped bubble must follow its exact ODE at the default
//! tolerances, including the UI default 1e-6.

mod support;

use openflume_core::components::rect_laminar_resistance;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

const P0: f64 = 101325.0;
const RHO: f64 = 998.0;
const Q: f64 = 1e-9 / 60.0; // 1 µL/min
const V0: f64 = 5e-9; // 5 µL bubble
const W: f64 = 200e-6;
const H: f64 = 20e-6;
const L: f64 = 0.02;

fn r() -> f64 {
    rect_laminar_resistance(W, H, L, 1e-3)
}

fn t0() -> f64 {
    (V0 * r()) / P0
}

fn bubble_network(tolerance: f64, dt: f64) -> Value {
    json!({
        "settings": { "mode": "transient", "tolerance": tolerance, "maxIterations": 200, "dt": dt, "endTime": 6.0 * t0() },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "src", "type": "boundary", "pressure": P0, "temperature": 293 },
            { "id": "a", "type": "internal", "pressure": P0 + r() * Q, "temperature": 293, "volume": 50e-9,
              "gasCushion": { "initialGasVolume": V0, "polytropicIndex": 1 } },
            { "id": "out", "type": "boundary", "pressure": P0, "temperature": 293 }
        ],
        "branches": [
            { "id": "pump", "from": "src", "to": "a", "initialMdot": Q * RHO, "component": { "type": "flowSource",
                "massFlow": Q * RHO, "massFlowSchedule": [[0, Q * RHO], [dt, Q * RHO], [dt * (1.0 + 1e-6), 2.5 * Q * RHO]] } },
            { "id": "ch", "from": "a", "to": "out", "initialMdot": Q * RHO,
              "component": { "type": "rectChannel", "width": W, "height": H, "length": L } }
        ]
    })
}

/// Exact isothermal-bubble ODE, dp/dt = (P0+p)²/(P_s V0)·(Q_s − p/R),
/// integrated (RK4) onto the solver's own times.
fn reference(times: &[f64], dt: f64) -> Vec<f64> {
    let rr = r();
    let k = (P0 + rr * Q) * V0;
    let mut p = rr * Q;
    let mut t = 0.0;
    let mut out = vec![p / rr];
    for &ti in &times[1..] {
        let qs = if ti > dt * (1.0 + 1e-9) { 2.5 * Q } else { Q };
        let f = |x: f64| (((P0 + x) * (P0 + x)) / k) * (qs - x / rr);
        let n = 20;
        let h = (ti - t) / n as f64;
        for _ in 0..n {
            let k1 = f(p);
            let k2 = f(p + (h / 2.0) * k1);
            let k3 = f(p + (h / 2.0) * k2);
            let k4 = f(p + h * k3);
            p += (h / 6.0) * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
        }
        t = ti;
        out.push(p / rr);
    }
    out
}

fn max_rel_error(tolerance: f64, steps_per_t0: f64) -> f64 {
    let dt = t0() / steps_per_t0;
    let c = cfg(bubble_network(tolerance, dt));
    assert!(validate_network(&c).is_empty());
    let res = transient(&c);
    assert!(res.converged);
    let reference = reference(&res.times, dt);
    res.branches["ch"]
        .mdot
        .iter()
        .enumerate()
        .map(|(i, m)| (m / RHO - reference[i]).abs() / (2.5 * Q))
        .fold(0.0, f64::max)
}

#[test]
fn tracks_a_bubble_damped_syringe_step_at_tol_1e9_and_at_the_ui_default_1e6() {
    for tol in [1e-9, 1e-6] {
        assert!(max_rel_error(tol, 100.0) < 5e-3, "tol {tol}");
    }
}

#[test]
fn converges_first_order_in_dt() {
    let coarse = max_rel_error(1e-6, 50.0);
    let fine = max_rel_error(1e-6, 200.0);
    assert!(coarse / fine > 3.5, "{coarse} / {fine}");
}

#[test]
fn solves_a_microfluidic_flow_split_exactly_at_tol_1e6_in_steady_state() {
    let ch = |id: &str, len: f64| {
        json!({ "id": id, "from": "J", "to": if id == "c1" { "o1" } else { "o2" },
        "component": { "type": "rectChannel", "width": W, "height": H, "length": len } })
    };
    let res = steady(&cfg(json!({
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "src", "type": "boundary", "pressure": P0, "temperature": 293 },
            { "id": "J", "type": "internal", "pressure": P0, "temperature": 293 },
            { "id": "o1", "type": "boundary", "pressure": P0, "temperature": 293 },
            { "id": "o2", "type": "boundary", "pressure": P0, "temperature": 293 }
        ],
        "branches": [
            { "id": "pump", "from": "src", "to": "J", "component": { "type": "flowSource", "massFlow": 0.1 * Q * RHO } },
            ch("c1", L), ch("c2", 3.0 * L)
        ]
    })));
    assert!(res.converged);
    let q1 = res.branches["c1"].mdot / RHO;
    let q2 = res.branches["c2"].mdot / RHO;
    assert!((q1 / q2 - 3.0).abs() < 1e-7);
    assert!((q1 + q2 - 0.1 * Q).abs() / (0.1 * Q) < 1e-7);
}
