//! `settings.closureFluidState` ("lagged" closure fluid state) and
//! `settings.maxOuterIterations` (exposed outer-iteration cap).
//!
//! The reproducer is a 3-segment LN₂ transfer line whose custom h has a steep
//! but continuous dry-out taper in the node quality, smoothstep(0.95, 1,
//! quality).  Evaluated at the iterate's own quality (the default), h has no
//! fixed point while the first node dries out: the outer coupling loop of
//! those steps cycles with period 9 between a wet and a dry iterate (h of
//! node f1 alternating between 20 100 and 5 W/(m²·K)), its fluid balances
//! never receive the heat the walls carry at the h they would produce, and
//! each such step runs to the cap and reports non-converged.  Evaluated at
//! the start-of-step fluid state, h depends only on the wall temperature
//! within the step and every step settles in a few outers.
//!
//! Counts only (outer iterations, cap hits) — no timing, so not load-flaky.

mod support;

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, transient};

const TAPER_H: &str = "quality >= 0 && quality <= 1 ? 100 + 20000*(1 - smoothstep(0.95, 1, quality)) : (rho > 100 ? 2000 : 3.66*k/D)";

/// Horizontal LN₂ line, N segments, warm walls, custom h `expression`.
fn taper_line(n: usize, expression: &str, end_time: f64, extra: Value) -> Value {
    let (l, d) = (7.0, 0.0102);
    let seg = l / n as f64;
    let flow_area = (std::f64::consts::PI / 4.0) * d * d;
    let mut nodes = vec![
        json!({ "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": 373000, "temperature": 88.4 }),
    ];
    for i in 1..=n + 1 {
        let end = i == 1 || i == n + 1;
        nodes.push(
            json!({ "id": format!("f{i}"), "type": "internal", "x": (i - 1) as f64 * seg, "y": 0,
            "pressure": 373000.0 - (i - 1) as f64 * 900.0, "temperature": 285,
            "volume": flow_area * seg * if end { 0.5 } else { 1.0 } }),
        );
    }
    nodes.push(
        json!({ "id": format!("f{}", n + 2), "type": "boundary", "x": 0, "y": 0,
        "pressure": 373000.0 - n as f64 * 900.0, "temperature": 300 }),
    );
    let mut branches = vec![
        json!({ "id": "in", "from": "f0", "to": "f1", "component": { "type": "flowSource", "massFlow": 0.0045 } }),
    ];
    for i in 1..=n {
        branches.push(
            json!({ "id": format!("pipe{i}"), "from": format!("f{i}"), "to": format!("f{}", i + 1),
            "component": { "type": "pipe", "length": seg, "diameter": d, "roughness": 1.5e-6 } }),
        );
    }
    branches.push(
        json!({ "id": "out", "from": format!("f{}", n + 1), "to": format!("f{}", n + 2),
        "component": { "type": "pipe", "length": 0.05, "diameter": d, "roughness": 1.5e-6 } }),
    );
    let (mut solids, mut conductors) = (Vec::new(), Vec::new());
    for i in 0..=n {
        let end = i == 0 || i == n;
        let half = if end { 0.5 } else { 1.0 };
        solids.push(json!({ "id": format!("s{i}"), "type": "solid", "x": i, "y": 1, "temperature": 285, "mass": 0.25 * half,
            "cp": { "material": "stainless-steel-304" } }));
        conductors.push(json!({ "id": format!("conv{i}"), "from": format!("f{}", i + 1), "to": format!("s{i}"),
            "type": { "kind": "convection", "area": std::f64::consts::PI * d * seg * half,
                "correlation": { "model": "custom", "expression": expression, "diameter": d, "flowArea": flow_area } } }));
    }
    let mut settings = json!({ "mode": "transient", "tolerance": 1e-5, "maxIterations": 200, "relaxation": 0.7,
        "endTime": end_time, "dt": 0.25, "timeStepping": "fixed", "momentumFlux": true, "kineticEnergy": true });
    for (k, v) in extra.as_object().unwrap() {
        settings[k] = v.clone();
    }
    json!({
        "meta": { "name": "closure fluid state line", "version": 2 },
        "settings": settings,
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": nodes, "branches": branches, "solidNodes": solids, "conductors": conductors
    })
}

mod settings_closure_fluid_state {
    use super::*;

    #[test]
    fn lagged_fluid_state_removes_the_dry_out_outer_oscillation() {
        // Cap well below the default so the grinding step stays cheap.
        let cap = 150u32;
        let current = transient(&cfg(taper_line(
            3,
            TAPER_H,
            16.0,
            json!({ "maxOuterIterations": cap }),
        )));
        let lagged = transient(&cfg(taper_line(
            3,
            TAPER_H,
            16.0,
            json!({ "maxOuterIterations": cap, "closureFluidState": "lagged" }),
        )));
        let (cur, lag) = (
            current.step_outer_iterations.as_ref().unwrap(),
            lagged.step_outer_iterations.as_ref().unwrap(),
        );
        assert_eq!(cur.len(), 64);
        assert_eq!(lag.len(), 64);
        // Default: the seven dry-out steps of t = 0.25…2.25 s (2 and 4…9)
        // have no h fixed point and run to the cap; the run reports
        // non-converged.  Once f1 is dry every step settles in ≤ 4 outers.
        assert_eq!(current.outer_cap_steps, Some(7));
        assert!(*cur.iter().max().unwrap() >= cap);
        assert!(cur[9..].iter().all(|n| *n <= 4));
        assert!(!current.converged);
        // Lagged: no step comes near it, and the run certifies.
        assert_eq!(lagged.outer_cap_steps, Some(0));
        assert!(*lag.iter().max().unwrap() < 20);
        assert!(lagged.converged);
    }

    #[test]
    fn current_and_the_default_cap_are_the_omitted_settings_bit_for_bit() {
        let base = transient(&cfg(taper_line(3, TAPER_H, 1.0, json!({}))));
        let explicit = transient(&cfg(taper_line(
            3,
            TAPER_H,
            1.0,
            json!({ "closureFluidState": "current", "maxOuterIterations": 1000 }),
        )));
        assert_eq!(
            serde_json::to_string(&explicit).unwrap(),
            serde_json::to_string(&base).unwrap()
        );
        // The default cap of 1000 outers is reached on the two dry-out steps
        // of this 1 s run (t = 0.25→0.5 s and 0.75→1 s), whose h has no fixed
        // point (module doc); the run reports non-converged.
        assert_eq!(base.outer_cap_steps, Some(2));
        assert!(!base.converged);
        assert!(
            base.step_outer_iterations
                .as_ref()
                .unwrap()
                .iter()
                .all(|n| *n >= 1)
        );
    }

    #[test]
    fn lagged_h_reads_the_start_of_step_fluid_t_and_the_current_wall_t() {
        // h = 1000 + Tf + 1e-3·Tw: the recorded coefficient of step k is built
        // from the fluid temperature of step k−1 and the wall temperature of
        // step k (the recorder evaluates h without the outer-loop relaxation).
        let r = transient(&cfg(taper_line(
            3,
            "1000 + Tf + 0.001*Tw",
            1.0,
            json!({ "closureFluidState": "lagged" }),
        )));
        let h = r.conductors.as_ref().unwrap()["conv1"]
            .heat_transfer_coeff
            .as_ref()
            .unwrap();
        let tf = &r.nodes["f2"].temperature;
        let tw = &r.solid_nodes.as_ref().unwrap()["s1"].temperature;
        assert!((h[0] - (1000.0 + tf[0] + 0.001 * tw[0])).abs() < 0.5e-9);
        for k in 1..h.len() {
            assert!(
                (h[k] - (1000.0 + tf[k - 1] + 0.001 * tw[k])).abs() < 0.5e-9,
                "k={k}"
            );
        }
        // The fluid did move, so this distinguishes lagged from current.
        assert!((tf[tf.len() - 1] - tf[0]).abs() > 1e-3);
    }
}

mod settings_validation {
    use super::*;

    /// Decode + validate; a decode failure (typed schema) counts as an error
    /// message too, as the TS validator's rejection does.
    fn errors_with(extra: Value) -> Vec<String> {
        match decode_network_config(&taper_line(3, TAPER_H, 1.0, extra)) {
            Ok(c) => validate_network(&c),
            Err(e) => vec![e.to_string()],
        }
    }

    #[test]
    fn accepts_the_documented_values() {
        assert_eq!(errors_with(json!({})), Vec::<String>::new());
        assert_eq!(
            errors_with(json!({ "closureFluidState": "lagged", "maxOuterIterations": 1 })),
            Vec::<String>::new()
        );
        assert_eq!(
            errors_with(json!({ "closureFluidState": "current", "maxOuterIterations": 50 })),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rejects_an_unknown_closure_fluid_state() {
        let errs = errors_with(json!({ "closureFluidState": "explicit" }));
        assert!(
            errs.iter().any(|e| e.contains("closureFluidState")),
            "{errs:?}"
        );
    }

    #[test]
    fn rejects_non_positive_integer_max_outer_iterations() {
        for v in [json!(0), json!(-3), json!(2.5), json!("10")] {
            let errs = errors_with(json!({ "maxOuterIterations": v }));
            assert!(
                errs.iter().any(|e| e.contains("maxOuterIterations")),
                "{v}: {errs:?}"
            );
        }
    }

    #[test]
    fn checks_the_values_in_steady_mode_too() {
        let errs = errors_with(json!({ "mode": "steady", "maxOuterIterations": 0 }));
        assert!(
            errs.iter()
                .any(|e| e.contains("settings.maxOuterIterations")),
            "{errs:?}"
        );
    }
}
