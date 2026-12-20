//! `converged` on a transient step means the inner Newton met the certifying
//! bar, for every fluid model.

mod support;

use serde_json::{Value, json};
use support::solve::transient_json;

const TOL: f64 = 1e-6;
/// Certifying scaled-residual bar of `solver::step` (tol × 1e3).
const SCALED_BAR: f64 = TOL * 1e3;

fn closed_valve_column(initial_mdot: Option<f64>) -> Value {
    let mut line = json!({ "id": "line", "from": "mid", "to": "out",
        // L/A ≈ 1.9e4 m⁻¹: decelerating 0.1 kg/s to rest in 10 ms asks for a
        // 1.9e5 Pa drop, more than the 1e5 Pa the outlet can supply.
        "component": { "type": "pipe", "length": 10, "diameter": 0.026, "roughness": 1.5e-6, "inertia": true } });
    if let Some(m) = initial_mdot {
        line["initialMdot"] = json!(m);
    }
    json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.05, "timeStepping": "fixed",
            "tolerance": TOL, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "tank", "type": "boundary", "pressure": 7e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 1e-3 },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            // Leakage 1e-9 m² / (C_d A): the closed valve passes a trickle
            // that lets the column stop after the unbalanced first step.
            // Sealed, no step has a root: decelerating the incompressible
            // column to rest needs the outlet below 0 Pa at every step.
            { "id": "valve", "from": "tank", "to": "mid", "component": { "type": "valve", "area": 5e-4, "cd": 0.6, "position": 0, "leakage": 1e-9 / (0.6 * 5e-4) } },
            line
        ]
    })
}

#[test]
fn does_not_certify_a_step_whose_momentum_rows_cannot_be_balanced() {
    let res = transient_json(closed_valve_column(None));
    assert!(!res.converged);
    let scaled = res.step_residuals_scaled.unwrap();
    assert!(scaled[0] > SCALED_BAR);
    assert!(scaled[1..].iter().all(|v| *v < SCALED_BAR));
}

#[test]
fn certifies_the_same_network_once_its_initial_condition_is_consistent() {
    let res = transient_json(closed_valve_column(Some(0.0)));
    assert!(res.converged);
    assert!(
        res.step_residuals_scaled
            .as_ref()
            .unwrap()
            .iter()
            .all(|v| *v < SCALED_BAR)
    );
    for m in &res.branches["line"].mdot {
        assert!(m.abs() < 1e-3);
    }
}
