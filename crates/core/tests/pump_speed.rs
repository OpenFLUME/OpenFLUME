//! Pump speed and the affinity laws.
//!
//! Reference: the affinity laws for a fixed impeller, Q ∝ N and
//! ΔP ∝ N² at constant density (Karassik et al., *Pump Handbook*, 4th ed.,
//! McGraw-Hill 2008).  A rated-speed curve run at speed ratio r = N/N₀ is
//! ΔP(Q) = r²·ΔP₀(Q/r).  On a purely quadratic system curve ΔP = k·Q² the
//! operating point therefore scales exactly with r, which the network tests
//! check to round-off.

mod support;

use openflume_core::components::{BranchComponent, DropContext, Pump};
use serde_json::{Value, json};
use support::solve::{steady_json, transient_json};

const RHO: f64 = 998.0;
const CD: f64 = 0.62;
const AREA: f64 = 1.0e-4;
/// Rated curve: ΔP₀(Q) = 3e5 − 2e8·Q \[Pa, m³/s\].
const A: f64 = 3.0e5;
const B: f64 = 2.0e8;

fn curve() -> Value {
    json!([[0.0, A], [1.0e-3, A - B * 1.0e-3]])
}

fn pump_network(pump: Value, mode: &str) -> Value {
    json!({
        "settings": { "mode": mode, "dt": 0.1, "endTime": 1.0, "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "params": { "rho": RHO, "mu": 1.0e-3, "cp": 4180.0 } },
        "nodes": [
            { "id": "suction", "type": "boundary", "pressure": 1.0e5, "temperature": 293.15 },
            { "id": "mid", "type": "internal", "pressure": 2.0e5, "temperature": 293.15, "volume": 1.0e-3 },
            { "id": "out", "type": "boundary", "pressure": 1.0e5, "temperature": 293.15 }
        ],
        "branches": [
            { "id": "pump", "from": "suction", "to": "mid", "initialMdot": 0.5, "component": pump },
            { "id": "orifice", "from": "mid", "to": "out", "initialMdot": 0.5,
              "component": { "type": "orifice", "area": AREA, "cd": CD } }
        ]
    })
}

/// Closed-form operating point at speed ratio r: r²A − rBQ = kQ², with the
/// orifice law ΔP = ρQ²/(2(Cd·A)²) as the system curve.
fn operating_flow(r: f64) -> f64 {
    let k = RHO / (2.0 * (CD * AREA) * (CD * AREA));
    let b = r * B;
    (-b + (b * b + 4.0 * k * r * r * A).sqrt()) / (2.0 * k)
}

#[test]
fn affinity_scaling_matches_the_hand_calculation() {
    // ΔP(Q, N) = r²·ΔP₀(Q/r), r = 1800/3600 = 0.5.  At Q = 2e-4 m³/s:
    // ΔP₀(4e-4) = 3e5 − 8e4 = 2.2e5 Pa; r² · 2.2e5 = 5.5e4 Pa.  Exact in
    // binary for these inputs up to the curve interpolation round-off.
    let pump = Pump::new(vec![[0.0, A], [1.0e-3, A - B * 1.0e-3]]).with_speed(3600.0, 1800.0);
    let rise = pump.rise(2.0e-4);
    assert!(
        (rise - 5.5e4).abs() <= 1e-9 * 5.5e4,
        "rise {rise} Pa vs 5.5e4 Pa"
    );
    // Zero speed: no rise.
    let stopped = Pump::new(vec![[0.0, A], [1.0e-3, A - B * 1.0e-3]]).with_speed(3600.0, 0.0);
    assert_eq!(stopped.rise(1.0e-4), 0.0);
}

#[test]
fn rated_speed_alone_is_bit_identical_to_the_plain_curve() {
    let pts = vec![[0.0, 2.0e5], [4.0e-4, 1.6e5], [9.0e-4, 0.5e5]];
    let plain = Pump::new(pts.clone());
    let rated = Pump::new(pts).with_speed(2950.0, 2950.0);
    let ctx = DropContext::default();
    for i in -20..60 {
        let mdot = f64::from(i) * 0.0173;
        let a = plain.pressure_drop(mdot, RHO, 1e-3, &ctx).unwrap();
        let b = rated.pressure_drop(mdot, RHO, 1e-3, &ctx).unwrap();
        assert_eq!(a.to_bits(), b.to_bits(), "mdot {mdot}");
    }
}

#[test]
fn steady_operating_point_scales_with_speed() {
    let q1 = operating_flow(1.0);
    let base = steady_json(pump_network(
        json!({ "type": "pump", "curve": curve() }),
        "steady",
    ));
    assert!(base.converged);
    let m1 = base.branches["pump"].mdot;
    // Against the closed form (tolerance 1e-8 relative; solver tolerance 1e-10).
    assert!(
        (m1 / RHO - q1).abs() <= 1e-8 * q1,
        "Q {} vs {q1} m³/s",
        m1 / RHO
    );

    let slow = steady_json(pump_network(
        json!({ "type": "pump", "curve": curve(), "ratedSpeed": 3600.0, "speed": 2880.0 }),
        "steady",
    ));
    assert!(slow.converged);
    let m08 = slow.branches["pump"].mdot;
    // Affinity: Q(0.8 N₀) = 0.8 Q(N₀) on a quadratic system curve.
    assert!(
        (m08 - 0.8 * m1).abs() <= 1e-8 * m1,
        "mdot {m08} vs {} kg/s",
        0.8 * m1
    );
    assert!((m08 / RHO - operating_flow(0.8)).abs() <= 1e-8 * q1);
}

#[test]
fn a_formula_binds_the_speed() {
    let r = steady_json(pump_network(
        json!({ "type": "pump", "curve": curve(), "ratedSpeed": 3600.0, "speed": { "expr": "3600 * 0.5" } }),
        "steady",
    ));
    assert!(r.converged);
    let q = r.branches["pump"].mdot / RHO;
    assert!((q - operating_flow(0.5)).abs() <= 1e-8 * operating_flow(1.0));
}

#[test]
fn a_register_controller_ramps_the_speed() {
    // stepStart rule: N(t) = 3600·(0.5 + 0.5 t); the register controller
    // writes it before each candidate solve, so the flow at step end t is
    // Q(r(t)) = r(t)·Q(1).
    let mut net = pump_network(
        json!({ "type": "pump", "curve": curve(), "ratedSpeed": 3600.0, "speed": 1800.0 }),
        "transient",
    );
    net["settings"]["timeStepping"] = json!("fixed");
    net["registers"] = json!({ "n": 1800.0 });
    net["logic"] = json!([{ "id": "ramp", "on": "stepStart", "when": "1", "set": { "n": "3600 * (0.5 + 0.5 * t)" } }]);
    net["controllers"] = json!([{ "id": "drive", "type": "register", "register": "n",
        "output": { "kind": "pumpSpeed", "id": "pump" } }]);
    let r = transient_json(net);
    assert!(r.converged);
    let q1 = operating_flow(1.0);
    let mdot = &r.branches["pump"].mdot;
    for (k, t) in r.times.iter().enumerate().skip(1) {
        let ratio = 0.5 + 0.5 * t;
        let q = mdot[k] / RHO;
        assert!(
            (q - ratio * q1).abs() <= 1e-7 * q1,
            "t {t}: Q {q} vs {} m³/s",
            ratio * q1
        );
    }
    assert_eq!(
        r.final_controller_outputs.as_ref().unwrap()["drive"],
        3600.0
    );
}

#[test]
fn speed_needs_a_rated_speed_and_a_speed_target_needs_a_pump() {
    use openflume_core::validate::validate_network;
    let net = support::solve::cfg(pump_network(
        json!({ "type": "pump", "curve": curve(), "speed": 1000.0 }),
        "steady",
    ));
    let issues: Vec<String> = validate_network(&net)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(
        issues
            .iter()
            .any(|m| m.contains("speed requires ratedSpeed")),
        "{issues:?}"
    );

    let mut v = pump_network(json!({ "type": "pump", "curve": curve() }), "transient");
    v["registers"] = json!({ "n": 1.0 });
    v["controllers"] = json!([{ "id": "drive", "type": "register", "register": "n",
        "output": { "kind": "pumpSpeed", "id": "pump" } }]);
    let issues: Vec<String> = validate_network(&support::solve::cfg(v))
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(
        issues.iter().any(|m| m.contains("needs a ratedSpeed")),
        "{issues:?}"
    );
}
