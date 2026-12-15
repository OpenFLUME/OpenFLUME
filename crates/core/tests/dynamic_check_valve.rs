//! Port of `dynamicCheckValve.test.ts` (component-level ODE tests; the
//! transient network cases need the transient solver).

use openflume_core::math::DetMath;

mod support;

use openflume_core::components::{BranchComponent, DynamicCheckValve};

/// Closed-form step response of an underdamped 2nd-order spring-mass-damper
/// driven by a constant net force F0 = dP*discArea - preload from rest
/// (x(0) = 0, v(0) = 0): x(t) = x_eq * (1 - e^{-zeta wn t}[cos(wd t) +
/// (zeta wn / wd) sin(wd t)]), x_eq = F0 / k.  Used as the reference solution
/// for `advance_state`'s semi-implicit Euler integration.
fn step_response(t: f64, x_eq: f64, wn: f64, zeta: f64) -> f64 {
    let wd = wn * (1.0 - zeta * zeta).sqrt();
    let decay = (-zeta * wn * t).dexp();
    x_eq * (1.0 - decay * ((wd * t).dcos() + ((zeta * wn) / wd) * (wd * t).dsin()))
}

fn valve(damping: f64) -> DynamicCheckValve {
    DynamicCheckValve::new(
        0.001,
        0.6,
        0.05,
        5000.0,
        50.0,
        damping,
        0.005,
        Some(0.001),
        0.0,
    )
}

#[test]
fn matches_the_underdamped_step_response_closed_form() {
    let (mass, spring_rate, preload, damping, disc_area, stroke) =
        (0.05_f64, 5000.0_f64, 50.0, 5.0_f64, 0.001, 0.005);
    let d_p = 62500.0; // (dP*discArea - preload)/k = 0.0025 m, well below stroke incl. overshoot

    let wn = (spring_rate / mass).sqrt();
    let zeta = damping / (2.0 * (spring_rate * mass).sqrt());
    let x_eq = (d_p * disc_area - preload) / spring_rate;
    assert!(zeta < 1.0); // underdamped, as intended by the fixture

    let mut v = DynamicCheckValve::new(
        0.001,
        0.6,
        mass,
        spring_rate,
        preload,
        damping,
        stroke,
        Some(disc_area),
        0.0,
    );
    let dt: f64 = 1e-5;
    let p_from = 200000.0;
    let p_to = p_from - d_p;
    let checkpoints = [0.005, 0.01, 0.015, 0.02, 0.03, 0.05];
    let mut ci = 0;
    let steps = (checkpoints[checkpoints.len() - 1] / dt).round() as usize;
    for i in 1..=steps {
        v.advance_state(dt, 0.0, p_from, p_to);
        let t = i as f64 * dt;
        if ci < checkpoints.len() && (t - checkpoints[ci]).abs() < dt / 2.0 {
            let expected = step_response(t, x_eq, wn, zeta);
            assert!((v.x - expected).abs() < 0.03 * x_eq + 2e-5, "t={t}");
            ci += 1;
        }
    }
    assert_eq!(ci, checkpoints.len());
    // Settled position (many periods later) equals the static equilibrium.
    for _ in 0..20000 {
        v.advance_state(dt, 0.0, p_from, p_to);
    }
    assert!((v.x - x_eq).abs() < 1e-6);
    assert!(v.v.abs() < 1e-4);
}

#[test]
fn stays_fully_seated_when_dp_never_exceeds_the_cracking_pressure() {
    let mut v = valve(5.0);
    // cracking pressure = preload/discArea = 50000 Pa; hold just below it.
    for _ in 0..5000 {
        v.advance_state(1e-4, 0.0, 200000.0, 200000.0 - 40000.0);
    }
    assert_eq!(v.x, 0.0);
    assert_eq!(v.v, 0.0);
    assert_eq!(v.position(), 0.0);
}

#[test]
fn re_seats_closes_once_the_forward_differential_collapses() {
    let mut v = valve(5.0);
    let dt = 1e-4;
    // Force it open first.
    for _ in 0..2000 {
        v.advance_state(dt, 0.0, 200000.0, 200000.0 - 65000.0);
    }
    assert!(v.x > 0.001);
    // Then collapse the differential to zero — the spring must close it.
    for _ in 0..5000 {
        v.advance_state(dt, 0.0, 150000.0, 150000.0);
    }
    assert!(v.x < 1e-6);
}

#[test]
fn clamps_at_the_stroke_limit_does_not_overshoot_past_fully_open() {
    let mut v = valve(0.5);
    let dt = 1e-4;
    // A huge ΔP drives the equilibrium far past the mechanical stop.
    for _ in 0..3000 {
        v.advance_state(dt, 0.0, 500000.0, 100000.0);
        assert!(v.x >= 0.0 && v.x <= 0.005);
    }
    assert!((v.x - 0.005).abs() < 5e-7);
}

#[test]
fn snapshot_restore_rolls_back_a_candidate_trajectory() {
    let mut v = valve(5.0);
    assert!(v.is_stateful());
    for _ in 0..100 {
        v.advance_state(1e-4, 0.0, 200000.0, 135000.0);
    }
    let snap = v.snapshot_state().unwrap();
    let (x0, v0) = (v.x, v.v);
    for _ in 0..100 {
        v.advance_state(1e-4, 0.0, 200000.0, 135000.0);
    }
    assert_ne!(v.x, x0);
    v.restore_state(snap.as_ref());
    assert_eq!((v.x, v.v), (x0, v0));
    assert_eq!(v.dynamic_state(), vec![v.position()]);
}

fn dcv_network(pa: f64, pb: f64) -> serde_json::Value {
    serde_json::json!({
        "settings": { "mode": "transient", "dt": 0.0005, "endTime": 0.05, "tolerance": 1e-9,
            "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": pa, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": pb, "temperature": 300 }
        ],
        "branches": [{ "id": "dcv", "from": "A", "to": "B", "component": { "type": "dynamicCheckValve",
            "area": 0.001, "cd": 0.6, "mass": 0.05, "springRate": 5000, "preload": 50, "damping": 5,
            "stroke": 0.005, "initialPosition": 0 } }]
    })
}

#[test]
fn opens_under_a_sustained_forward_dp_above_cracking_pressure_in_a_transient_solve() {
    let res = support::solve::transient_json(dcv_network(200000.0, 200000.0 - 65000.0));
    assert!(res.converged);
    // index 0 is the raw pre-solve initial guess; the first Newton-solved
    // step is index 1.
    let m = &res.branches["dcv"].mdot[1..];
    assert!(m[0].abs() < 1e-3);
    assert!(m[m.len() - 1] > m[0]);
    assert!(m[m.len() - 1] > 0.0);
}

#[test]
fn blocks_reverse_flow_stays_seated_under_a_reverse_pressure_differential() {
    let res = support::solve::transient_json(dcv_network(150000.0, 200000.0));
    assert!(res.converged);
    for m in &res.branches["dcv"].mdot[1..] {
        assert!(m.abs() < 1e-4);
    }
}
