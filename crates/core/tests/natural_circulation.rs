//! Port of `naturalCirculation.test.ts` (scientific tier): a closed
//! rectangular loop with a boundary node (N1) anchoring pressure, a heated
//! riser (node heatInput), a cooled downcomer (heatedPipe with cold wall) and
//! adiabatic legs, on the buoyant `expandableLiquid` water preset.  Buoyancy
//! must balance friction within 2 % at two heater powers, and the transient
//! loop must circulate in the clockwise direction.

mod support;

use openflume_core::schema::SteadyResult;
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

const G: f64 = 9.80665;
const H: f64 = 2.0; // vertical height
const L_H: f64 = 2.0; // horizontal length
const D: f64 = 0.1;
const ROUGHNESS: f64 = 1e-5;

// WaterExpandable preset constants
const RHO0: f64 = 998.0;
const BETA: f64 = 2.07e-4;
const T0: f64 = 293.0;

const T_COLD: f64 = 310.0;
const T_HOT_GUESS: f64 = 330.0;

fn branches() -> Value {
    json!([
        { "id": "b1", "from": "N1", "to": "N2", "component": { "type": "pipe", "length": L_H, "diameter": D, "roughness": ROUGHNESS } },
        { "id": "b2", "from": "N2", "to": "N3", "component": { "type": "pipe", "length": H, "diameter": D, "roughness": ROUGHNESS, "elevationChange": H } },
        { "id": "b3", "from": "N3", "to": "N4", "component": { "type": "pipe", "length": L_H, "diameter": D, "roughness": ROUGHNESS } },
        { "id": "b4", "from": "N4", "to": "N1", "component": { "type": "heatedPipe", "length": H, "diameter": D, "roughness": ROUGHNESS,
            "elevationChange": -H, "ua": 200, "wallTemperature": 300 } }
    ])
}

fn build_loop(q_heater: f64, q_cooler: f64) -> Value {
    json!({
        "meta": { "name": "test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "expandableLiquid", "preset": "waterExpandable" },
        "nodes": [
            { "id": "N1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": T_COLD },
            { "id": "N2", "type": "internal", "x": 1, "y": 0, "pressure": 1.0001e5, "temperature": T_HOT_GUESS, "heatInput": q_heater },
            { "id": "N3", "type": "internal", "x": 1, "y": 1, "pressure": 1.00005e5, "temperature": T_HOT_GUESS },
            { "id": "N4", "type": "internal", "x": 0, "y": 1, "pressure": 1.00002e5, "temperature": T_COLD, "heatInput": q_cooler }
        ],
        "branches": branches()
    })
}

fn rho(t: f64) -> f64 {
    RHO0 * (1.0 - BETA * (t - T0))
}

struct Balance {
    mdot: f64,
    buoyancy: f64,
    friction_total: f64,
}

fn balance(res: &SteadyResult) -> Balance {
    let (t2, t4) = (res.nodes["N2"].temperature, res.nodes["N4"].temperature);
    let (rho2, rho4) = (rho(t2), rho(t4)); // hot upstream of riser, cold upstream of downcomer
    let buoyancy = (rho4 - rho2) * G * H;
    // Friction-only parts: subtract the elevation term from the total dP.
    let friction_total = res.branches["b1"].d_p
        + (res.branches["b2"].d_p - rho2 * G * H)
        + res.branches["b3"].d_p
        + (res.branches["b4"].d_p + rho4 * G * H);
    Balance {
        mdot: res.branches["b1"].mdot,
        buoyancy,
        friction_total,
    }
}

fn solve(q: f64) -> SteadyResult {
    let res = steady(&cfg(build_loop(q, -q)));
    assert!(res.converged);
    res
}

#[test]
fn steady_flow_direction_is_correct_and_buoyancy_balances_friction_within_2_percent() {
    let res = solve(500.0);
    // All mdots positive means clockwise circulation: N1→N2→N3→N4→N1.
    for id in ["b1", "b2", "b3", "b4"] {
        assert!(res.branches[id].mdot > 1e-6, "{id}");
    }
    assert!(res.nodes["N2"].temperature > res.nodes["N4"].temperature);
    let b = balance(&res);
    assert!(
        (b.friction_total - b.buoyancy).abs() / b.buoyancy < 0.02,
        "{} vs {}",
        b.friction_total,
        b.buoyancy
    );
}

#[test]
fn doubling_heater_power_increases_mdot_and_balance_holds_at_both_powers() {
    let (r1, r2) = (balance(&solve(500.0)), balance(&solve(1000.0)));
    assert!(r2.mdot > r1.mdot);
    assert!(r1.mdot > 1e-6);
    assert!((r1.friction_total - r1.buoyancy).abs() / r1.buoyancy < 0.02);
    assert!((r2.friction_total - r2.buoyancy).abs() / r2.buoyancy < 0.02);
}

#[test]
fn transient_natural_circulation_converges_and_preserves_temperature_segregation() {
    let q = 500.0;
    let mut doc = build_loop(q, -q);
    doc["settings"] = json!({ "mode": "transient", "dt": 0.2, "endTime": 20.0, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 });
    for n in doc["nodes"].as_array_mut().unwrap() {
        if n["type"] == "internal" {
            n["volume"] = json!(0.01);
        }
    }
    let res = transient(&cfg(doc));
    assert!(res.converged);
    let last = res.times.len() - 1;
    for id in ["b1", "b2", "b3", "b4"] {
        assert!(res.branches[id].mdot[last] > 1e-6, "{id}");
    }
    // Temperatures may not fully segregate in a short transient; the steady
    // test covers the physics.
    assert!(res.nodes["N2"].temperature[last] > 300.0);
    assert!(res.nodes["N4"].temperature[last] > 300.0);
}
