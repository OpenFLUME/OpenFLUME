//! Port of `adaptive.test.ts`: step-doubling adaptive time stepping.

mod support;

use std::cell::RefCell;

use openflume_core::transient::{TransientOptions, solve_transient};
use serde_json::{Value, json};
use support::solve::{blowdown_reference, cfg, last, transient_json};

fn blowdown(end: f64, overrides: Value) -> Value {
    let mut c = json!({
        "settings": { "mode": "transient", "dt": 0.1, "endTime": end, "tolerance": 1e-6,
            "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 1e6, "temperature": 300, "volume": 0.1 },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [{ "id": "o1", "from": "tank", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }]
    });
    for (k, v) in overrides.as_object().unwrap() {
        c["settings"][k] = v.clone();
    }
    c
}

#[test]
fn accuracy_tank_blowdown_adaptive_matches_rk4_within_2_percent() {
    let (p_ref, _) = blowdown_reference(2.0);
    let res = transient_json(blowdown(
        2.0,
        json!({ "timeStepping": "adaptive", "adaptive": { "dtMin": 0.001, "dtMax": 0.2, "relTol": 1e-4, "safety": 0.9 } }),
    ));
    assert!(res.converged);
    assert!(res.stats.is_some());
    assert_eq!(last(&res.times), 2.0);
    let err = (last(&res.nodes["tank"].pressure) - p_ref).abs();
    assert!(err / (1e6 - p_ref) < 0.02);
}

#[test]
fn efficiency_valve_schedule_shrinks_dt_in_ramp_and_grows_in_plateau() {
    let end = 5.0;
    let c = json!({
        "settings": { "mode": "transient", "timeStepping": "adaptive",
            "adaptive": { "dtMin": 0.001, "dtMax": 1.0, "relTol": 1e-3, "safety": 0.9 },
            "endTime": end, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 200000, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": 190000, "temperature": 300 }
        ],
        "branches": [{ "id": "v1", "from": "A", "to": "B", "component": { "type": "valve", "area": 0.001, "cd": 0.6,
            "position": 0, "positionSchedule": [[0, 0], [1, 1], [end, 1]] } }]
    });
    let res = transient_json(c.clone());
    assert!(res.converged);
    let stats = res.stats.clone().unwrap();
    let dts: Vec<f64> = res.times.windows(2).map(|w| w[1] - w[0]).collect();
    let ramp: Vec<f64> = dts
        .iter()
        .enumerate()
        .filter(|(i, _)| res.times[i + 1] <= 1.0)
        .map(|(_, d)| *d)
        .collect();
    let plateau: Vec<f64> = dts
        .iter()
        .enumerate()
        .filter(|(i, _)| res.times[*i] >= 1.0)
        .map(|(_, d)| *d)
        .collect();
    let ramp_min = ramp.iter().cloned().fold(f64::INFINITY, f64::min);
    let plateau_max = plateau.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let mut sorted = dts.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = sorted[sorted.len() / 2];
    assert!(ramp_min < 0.3 * median);
    assert!(plateau_max > 3.0 * ramp_min);
    let mut fixed = c;
    fixed["settings"]["timeStepping"] = json!("fixed");
    fixed["settings"]["dt"] = json!(stats.min_dt);
    let fixed_res = transient_json(fixed);
    assert!((stats.steps as usize) < fixed_res.times.len());
}

#[test]
fn tolerance_ordering_end_state_error_non_increasing_with_tighter_rel_tol() {
    let (p_ref, _) = blowdown_reference(2.0);
    let drop = 1e6 - p_ref;
    let errors: Vec<f64> = [1e-2, 1e-3, 1e-4]
        .iter()
        .map(|rel| {
            let res = transient_json(blowdown(
                2.0,
                json!({ "timeStepping": "adaptive", "adaptive": { "dtMin": 0.001, "dtMax": 0.2, "relTol": rel, "safety": 0.9 } }),
            ));
            (last(&res.nodes["tank"].pressure) - p_ref).abs() / drop
        })
        .collect();
    for w in errors.windows(2) {
        assert!(w[1] <= w[0] + 0.001);
    }
}

#[test]
fn event_alignment_times_contain_every_schedule_breakpoint_exactly() {
    let end = 5.0;
    let bps = [0.5, 1.2, 3.0, end];
    let res = transient_json(json!({
        "settings": { "mode": "transient", "timeStepping": "adaptive",
            "adaptive": { "dtMin": 0.001, "dtMax": 0.5, "relTol": 1e-3 },
            "endTime": end, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 200000, "temperature": 300,
              "pressureSchedule": [[0, 200000], [bps[0], 210000], [bps[1], 220000], [bps[2], 230000], [end, 240000]] },
            { "id": "B", "type": "boundary", "pressure": 190000, "temperature": 300 }
        ],
        "branches": [{ "id": "v1", "from": "A", "to": "B", "component": { "type": "valve", "area": 0.001, "cd": 0.6, "position": 0.5 } }]
    }));
    assert!(res.converged);
    for b in bps {
        assert!(res.times.contains(&b), "missing breakpoint {b}");
    }
    for w in res.times.windows(2) {
        for b in bps {
            assert!(!(b > w[0] && b < w[1]), "step straddles breakpoint {b}");
        }
    }
}

#[test]
fn robustness_absurdly_tight_tol_hits_dt_min_floor_and_completes_with_stats() {
    let res = transient_json(blowdown(
        1.0,
        json!({ "timeStepping": "adaptive", "adaptive": { "dtMin": 0.001, "dtMax": 0.05, "relTol": 1e-10,
            "absTolP": 1e-6, "absTolT": 1e-6, "safety": 0.9 } }),
    ));
    let s = res.stats.clone().unwrap();
    assert!(s.dt_at_min_count.unwrap() > 0);
    assert!(s.rejected_steps > 0);
    assert!(res.converged);
    assert_eq!(s.accuracy_limited, Some(true));
    assert_eq!(last(&res.times), 1.0);
}

#[test]
fn robustness_abort_mid_run_works_and_progress_times_are_monotone() {
    let calls: RefCell<Vec<f64>> = RefCell::new(Vec::new());
    let res = solve_transient(
        &cfg(blowdown(
            5.0,
            json!({ "timeStepping": "adaptive", "adaptive": { "dtMin": 0.001, "dtMax": 0.2, "relTol": 1e-3 } }),
        )),
        TransientOptions {
            on_progress: Some(Box::new(|p| calls.borrow_mut().push(p.time))),
            should_abort: Some(Box::new(|| calls.borrow().last().is_some_and(|t| *t > 0.3))),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(res.aborted, Some(true));
    assert!(last(&res.times) < 5.0);
    assert!(last(&res.times) > 0.0);
    for w in calls.borrow().windows(2) {
        assert!(w[1] >= w[0]);
    }
}

#[test]
fn backward_compat_fixed_mode_without_time_stepping_is_identical_to_explicit_fixed() {
    let r1 = transient_json(blowdown(1.0, json!({})));
    let r2 = transient_json(blowdown(1.0, json!({ "timeStepping": "fixed" })));
    assert_eq!(r1.times, r2.times);
    assert_eq!(r1.nodes["tank"].pressure, r2.nodes["tank"].pressure);
    assert_eq!(r1.nodes["tank"].temperature, r2.nodes["tank"].temperature);
    assert_eq!(r1.branches["o1"].mdot, r2.branches["o1"].mdot);
}
