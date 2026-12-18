//! Locked-rotor resistance of a stopped or slow pump: the closed form at
//! N = 0 in forward and reverse flow, C¹ continuity of the blend into the
//! affinity-scaled curve, a shaft coast-down that ends on the locked-rotor
//! resistance, the analytic Jacobian against finite differences, and
//! validation.
//!
//! At N = 0 a pump is a square-law resistance through the origin
//! (the complete characteristics of Stepanoff, *Centrifugal and Axial Flow
//! Pumps*, 2nd ed., Wiley 1957, and Brennen, *Hydrodynamics of Pumps*,
//! Oxford 1994):
//! ΔP = K_lr ṁ|ṁ|/(2ρA²).  The pump below is parametric.

mod support;

use openflume_core::components::{BranchComponent, DropContext, LOCKED_ROTOR_BLEND, Pump};
use openflume_core::dual::{Dual, variable};
use openflume_core::scalar::Scalar;
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady_json, transient_json};

const RATED: f64 = 30000.0;
const K_LR: f64 = 8.0;
const A_LR: f64 = 1.2e-4;
const RHO: f64 = 998.0;
const CURVE: [[f64; 2]; 4] = [[0.0, 4.0e6], [5e-4, 3.6e6], [1e-3, 2.6e6], [1.5e-3, 0.0]];

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

fn pump(n: f64) -> Pump {
    Pump::new(CURVE.to_vec())
        .with_speed(RATED, n)
        .with_locked_rotor(Some(K_LR), Some(A_LR))
}

fn drop(p: &Pump, mdot: f64) -> f64 {
    p.pressure_drop(mdot, RHO, 1e-3, &DropContext::default())
        .unwrap()
}

fn drop_dual(p: &Pump, mdot: f64) -> Dual {
    p.pressure_drop_dual(
        variable(mdot),
        Dual::from(RHO),
        Dual::from(1e-3),
        &DropContext::default(),
    )
    .unwrap()
}

fn locked(mdot: f64) -> f64 {
    K_LR * mdot * mdot.abs() / (2.0 * RHO * A_LR * A_LR)
}

fn water() -> Value {
    json!({ "model": "incompressible", "params": { "rho": RHO, "mu": 1e-3, "cp": 4180.0 } })
}

fn pump_json(speed: f64) -> Value {
    json!({ "type": "pump", "curve": CURVE, "ratedSpeed": RATED, "speed": speed,
            "lockedRotorK": K_LR, "lockedRotorArea": A_LR })
}

fn line(mode: &str, p_from: f64, p_to: f64, speed: f64) -> Value {
    json!({
        "settings": { "mode": mode, "tolerance": 1e-10, "maxIterations": 200,
                      "dt": 0.01, "endTime": 0.05 },
        "fluid": water(),
        "nodes": [
            { "id": "a", "type": "boundary", "pressure": p_from, "temperature": 293.0 },
            { "id": "b", "type": "boundary", "pressure": p_to, "temperature": 293.0 }
        ],
        "branches": [{ "id": "p", "from": "a", "to": "b", "initialMdot": 0.5,
                       "component": pump_json(speed) }]
    })
}

#[test]
fn a_stopped_pump_is_the_locked_rotor_resistance_both_ways() {
    // ṁ = A √(2ρΔP/K) with the sign of ΔP.
    let dp = 2.0e5;
    let expected = A_LR * (2.0 * RHO * dp / K_LR).sqrt();
    let fwd = steady_json(line("steady", 3.0e5, 1.0e5, 0.0));
    assert!(fwd.converged, "{:?}", fwd.warnings);
    assert!(rel(fwd.branches["p"].mdot, expected) < 1e-9);
    let rev = steady_json(line("steady", 1.0e5, 3.0e5, 0.0));
    assert!(rev.converged, "{:?}", rev.warnings);
    assert!(rel(rev.branches["p"].mdot, -expected) < 1e-9);
    // The component itself, exactly, with its exact slope 2K|ṁ|/(2ρA²).
    for m in [0.3, -0.3] {
        let p = pump(0.0);
        assert_eq!(drop(&p, m), locked(m));
        let d = drop_dual(&p, m);
        assert!(rel(d.derivative(), K_LR * m.abs() / (RHO * A_LR * A_LR)) < 1e-14);
    }
}

#[test]
fn the_blend_is_c1_in_flow_and_speed() {
    let rb = LOCKED_ROTOR_BLEND * RATED;
    for m in [0.4, 0.05, -0.2] {
        // Above the blend the drop is the plain affinity-scaled curve, with
        // the same arithmetic as a pump without the locked-rotor fields.
        for n in [rb, 1.5 * rb, RATED] {
            let plain = Pump::new(CURVE.to_vec()).with_speed(RATED, n);
            assert_eq!(drop(&pump(n), m), drop(&plain, m), "n {n} m {m}");
        }
        // Value and ∂/∂ṁ continuous at N = r_b N₀ and at N → 0.
        for (n0, h) in [(rb, 1e-6 * rb), (0.0, 1e-9 * rb)] {
            let lo = if n0 > 0.0 { n0 - h } else { 0.0 };
            let (a, b) = (pump(lo), pump(n0 + h));
            let scale = drop(&a, m).abs().max(drop(&b, m).abs());
            assert!(
                (drop(&a, m) - drop(&b, m)).abs() < 1e-5 * scale,
                "n {n0} m {m}"
            );
            let (da, db) = (drop_dual(&a, m).derivative(), drop_dual(&b, m).derivative());
            assert!(
                (da - db).abs() < 1e-5 * da.abs().max(db.abs()),
                "n {n0} m {m}"
            );
            assert!(drop_dual(&a, m).value() == drop(&a, m) || n0 > 0.0);
        }
        // ∂/∂N continuous at r_b: one-sided slopes agree (w'(r_b) = 0).
        let h = 1e-4 * rb;
        let left = (drop(&pump(rb), m) - drop(&pump(rb - h), m)) / h;
        let right = (drop(&pump(rb + h), m) - drop(&pump(rb), m)) / h;
        assert!(
            (left - right).abs() < 1e-3 * left.abs().max(right.abs()),
            "m {m}: {left} vs {right}"
        );
        // ∂/∂N at 0⁺ is 0: w ∝ N² there, so the drop leaves the locked value
        // quadratically.
        let h0 = 1e-6 * rb;
        let d1 = drop(&pump(h0), m) - locked(m);
        let d2 = drop(&pump(2.0 * h0), m) - locked(m);
        assert!((d2 / d1 - 4.0).abs() < 1e-2, "m {m}: {d1} vs {d2}");
    }
    // Reverse flow through a slow pump is resisted (drop of the flow's sign).
    for n in [0.0, 0.3 * rb, 0.8 * rb] {
        assert!(drop(&pump(n), -0.2) < 0.0, "n {n}");
    }
}

#[test]
fn a_coasting_shaft_stops_on_the_locked_rotor_resistance() {
    // A pump on a free shaft, from rated speed, between a 3 bar supply and a
    // 1 bar sink through an orifice.  Its own load and the bearing friction
    // stop it; the stopped pump then passes the closed-form series flow.
    let (cd, a_or, dp) = (0.65, 1.0e-4, 2.0e5);
    let v = json!({
        "settings": { "mode": "transient", "dt": 1e-3, "endTime": 2.0, "tolerance": 1e-10,
                      "maxIterations": 200, "timeStepping": "fixed" },
        "fluid": water(),
        "nodes": [
            { "id": "a", "type": "boundary", "pressure": 3.0e5, "temperature": 293.0 },
            { "id": "m", "type": "internal", "pressure": 3.0e5, "temperature": 293.0, "volume": 1e-4 },
            { "id": "b", "type": "boundary", "pressure": 1.0e5, "temperature": 293.0 }
        ],
        "branches": [
            { "id": "p", "from": "a", "to": "m", "initialMdot": 0.5, "component": pump_json(RATED) },
            { "id": "o", "from": "m", "to": "b", "initialMdot": 0.5,
              "component": { "type": "orifice", "area": a_or, "cd": cd } }
        ],
        "shafts": [{ "id": "s", "members": [{ "branch": "p" }], "speed": RATED,
                     "inertia": 1e-4, "frictionTorque": 0.5 }]
    });
    let r = transient_json(v);
    assert!(r.converged);
    let n = &r.shafts.as_ref().unwrap()["s"].speed;
    for k in 1..n.len() {
        assert!(n[k] <= n[k - 1], "speed rises at sample {k}");
    }
    let stop = n.iter().position(|&x| x == 0.0).unwrap_or_else(|| {
        panic!(
            "no stop: {:?} mdot {:?}",
            n.iter().step_by(100).collect::<Vec<_>>(),
            r.branches["p"].mdot.iter().step_by(100).collect::<Vec<_>>()
        )
    });
    assert!(n[stop..].iter().all(|&x| x == 0.0));
    assert!(r.times[stop] < 1.5);
    // ΔP = ṁ²/(2ρ) (K/A² + 1/(Cd A_o)²).
    let expected = (2.0 * RHO * dp / (K_LR / (A_LR * A_LR) + 1.0 / (cd * a_or).powi(2))).sqrt();
    let m = *r.branches["p"].mdot.last().unwrap();
    assert!(rel(m, expected) < 1e-8, "{m} vs {expected}");
}

fn probe(v: Value) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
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
    (p.hybrid.to_rows(), p.fd.to_rows())
}

#[test]
fn the_locked_rotor_jacobian_matches_finite_differences() {
    let rb = LOCKED_ROTOR_BLEND * RATED;
    for speed in [0.0, 0.4 * rb, rb, RATED] {
        let mut v = line("transient", 3.0e5, 1.0e5, speed);
        v["nodes"] = json!([
            { "id": "a", "type": "boundary", "pressure": 3.0e5, "temperature": 293.0 },
            { "id": "m", "type": "internal", "pressure": 2.0e5, "temperature": 293.0, "volume": 1e-4 },
            { "id": "b", "type": "boundary", "pressure": 1.0e5, "temperature": 293.0 }
        ]);
        v["branches"] = json!([
            { "id": "p", "from": "a", "to": "m", "initialMdot": 0.3, "component": pump_json(speed) },
            { "id": "o", "from": "m", "to": "b", "initialMdot": 0.3,
              "component": { "type": "orifice", "area": 1e-4, "cd": 0.65 } }
        ]);
        let (hybrid, fd) = probe(v);
        for (i, (h, f)) in hybrid.iter().zip(&fd).enumerate() {
            let scale = h.iter().chain(f).fold(0.0_f64, |m, x| m.max(x.abs()));
            for k in 0..h.len() {
                assert!(
                    (h[k] - f[k]).abs() <= 1e-5 * scale.max(1e-12),
                    "speed {speed} row {i} col {k}: analytic {} vs fd {}",
                    h[k],
                    f[k]
                );
            }
        }
    }
}

#[test]
fn validation_requires_the_locked_rotor_where_the_speed_can_reach_zero() {
    let errors = |v: Value| -> Vec<String> { validate_network(&cfg(v)) };
    let mut v = line("steady", 3.0e5, 1.0e5, 0.0);
    v["branches"][0]["component"] =
        json!({ "type": "pump", "curve": CURVE, "ratedSpeed": RATED, "speed": 0.0 });
    assert!(
        errors(v.clone()).iter().any(|e| e.contains("lockedRotorK")),
        "{:?}",
        errors(v)
    );
    let mut v = line("steady", 3.0e5, 1.0e5, RATED);
    v["branches"][0]["component"] =
        json!({ "type": "pump", "curve": CURVE, "ratedSpeed": RATED, "lockedRotorK": 5.0 });
    assert!(errors(v).iter().any(|e| e.contains("together")));
    let mut v = line("steady", 3.0e5, 1.0e5, RATED);
    v["branches"][0]["component"] =
        json!({ "type": "pump", "curve": CURVE, "ratedSpeed": RATED, "speed": RATED });
    v["shafts"] =
        json!([{ "id": "s", "members": [{ "branch": "p" }], "speed": RATED, "motorTorque": 1.0 }]);
    assert!(errors(v).iter().any(|e| e.contains("a shaft can stop")));
    assert!(errors(line("steady", 3.0e5, 1.0e5, 0.0)).is_empty());
}

fn controlled(limits: Value, component: Value) -> Value {
    json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.05, "tolerance": 1e-8,
                      "maxIterations": 100 },
        "fluid": water(),
        "nodes": [
            { "id": "a", "type": "boundary", "pressure": 3.0e5, "temperature": 293.0 },
            { "id": "b", "type": "boundary", "pressure": 1.0e5, "temperature": 293.0 }
        ],
        "branches": [{ "id": "p", "from": "a", "to": "b", "initialMdot": 0.5, "component": component }],
        "registers": { "n": RATED },
        "controllers": [{ "id": "drive", "type": "register", "register": "n",
                          "output": { "kind": "pumpSpeed", "id": "p" }, "limits": limits }]
    })
}

#[test]
fn a_controller_that_can_stop_an_unlocked_pump_is_a_warning_not_an_error() {
    use openflume_core::model_advisor::assess_model_readiness;
    use openflume_core::validate::ValidationIssue;
    use openflume_core::validate::controllers::controller_warnings;
    let bare = json!({ "type": "pump", "curve": CURVE, "ratedSpeed": RATED, "speed": RATED });
    // limits.min = 0 (or no limits): the output can reach 0.
    for limits in [json!({ "min": 0.0, "max": RATED }), Value::Null] {
        let mut v = controlled(limits, bare.clone());
        if v["controllers"][0]["limits"].is_null() {
            v["controllers"][0]
                .as_object_mut()
                .unwrap()
                .remove("limits");
        }
        let c = cfg(v);
        assert!(
            validate_network(&c).is_empty(),
            "{:?}",
            validate_network(&c)
        );
        let w = controller_warnings(&c);
        assert_eq!(
            w,
            [ValidationIssue::ControllerPumpCanStopWithoutLockedRotor {
                id: "drive".into(),
                target: "p".into()
            }]
        );
        let text = w[0].to_string();
        assert!(
            text.contains("pass flow freely") && text.contains("lockedRotorK"),
            "{text}"
        );
        let check = assess_model_readiness(&c)
            .into_iter()
            .find(|k| k.id == "pump-lock")
            .expect("readiness check");
        assert_eq!(check.targets.unwrap()[0].id, "p");
    }
    // Bounded away from 0, or locked: no warning.
    let c = cfg(controlled(json!({ "min": 3000.0, "max": RATED }), bare));
    assert!(controller_warnings(&c).is_empty());
    let c = cfg(controlled(
        json!({ "min": 0.0, "max": RATED }),
        pump_json(RATED),
    ));
    assert!(controller_warnings(&c).is_empty());
    assert!(
        assess_model_readiness(&c)
            .iter()
            .all(|k| k.id != "pump-lock")
    );
}

#[test]
fn among_the_shipped_examples_only_the_speed_ramp_can_stop_an_unlocked_pump() {
    // electric-pump-feed-speed-ramp clamps its register controller to
    // [0, 30000] rpm; its ramp never goes below 3000 rpm, but the rule does
    // not bound the register, so the warning is genuine.
    use openflume_core::validate::controllers::controller_warnings;
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut hits = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "fn") {
            continue;
        }
        let parsed = openflume_core::text::parse_text(&std::fs::read_to_string(&path).unwrap());
        if !controller_warnings(&parsed.config.unwrap()).is_empty() {
            hits.push(path.file_stem().unwrap().to_string_lossy().to_string());
        }
    }
    assert_eq!(hits, ["electric-pump-feed-speed-ramp"]);
}
