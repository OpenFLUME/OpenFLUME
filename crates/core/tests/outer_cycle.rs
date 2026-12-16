//! Port of src/core/__tests__/outerCycle.test.ts — exact limit-cycle
//! short-circuit of the transient outer loop (solver/outer_cycle.rs, wired in
//! solver/step/limit_cycle.rs).
//!
//! The snapshot/detector unit case and the end-to-end periodic-orbit case
//! (transient solver, real fluid, perf counters) both run.

mod support;

use openflume_core::solver::outer_cycle::{
    OuterCycleDetector, OuterSnapshot, OuterSnapshotBuilder, OuterValue,
    outer_cycle_short_circuit_enabled, set_outer_cycle_short_circuit_enabled, snapshots_equal,
};

fn snap(vals: &[f64], keys: &[&str]) -> OuterSnapshot {
    let mut b = OuterSnapshotBuilder::new();
    b.array(vals);
    let entries: Vec<(&str, OuterValue)> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| (*k, OuterValue::Num(i as f64)))
        .collect();
    b.map("m", Some(&entries));
    b.build()
}

#[test]
fn snapshots_compare_bit_exactly_sign_of_zero_key_order_shape() {
    assert!(snapshots_equal(
        &snap(&[1.0, 2.0], &["a"]),
        &snap(&[1.0, 2.0], &["a"])
    ));
    assert!(!snapshots_equal(
        &snap(&[0.0], &["a"]),
        &snap(&[-0.0], &["a"])
    ));
    assert!(!snapshots_equal(
        &snap(&[1.0, 2.0], &["a", "b"]),
        &snap(&[1.0, 2.0], &["b", "a"])
    ));
    assert!(!snapshots_equal(
        &snap(&[1.0, 2.0], &[]),
        &snap(&[1.0, 2.0, 3.0], &[])
    ));
    assert!(snapshots_equal(
        &snap(&[f64::NAN], &[]),
        &snap(&[f64::NAN], &[])
    ));

    let mut det = OuterCycleDetector::new();
    assert_eq!(det.record(0, snap(&[1.0], &[])), None);
    assert_eq!(det.record(1, snap(&[2.0], &[])), None);
    assert_eq!(det.record(2, snap(&[1.0 + f64::EPSILON], &[])), None);
    assert_eq!(det.record(3, snap(&[2.0], &[])), Some(1));
}

#[test]
fn builder_distinguishes_value_kinds_absent_maps_and_records() {
    let build = |f: &dyn Fn(&mut OuterSnapshotBuilder)| {
        let mut b = OuterSnapshotBuilder::new();
        f(&mut b);
        b.build()
    };
    let absent = build(&|b| {
        b.map("t", None);
    });
    let empty = build(&|b| {
        b.map("t", Some(&[]));
    });
    assert!(!snapshots_equal(&absent, &empty));
    let rec = [("p", 1.0), ("q", 2.0)];
    let n = build(&|b| {
        b.map("t", Some(&[("k", OuterValue::Num(1.0))]));
    });
    let s = build(&|b| {
        b.map("t", Some(&[("k", OuterValue::Str("1"))]));
    });
    let u = build(&|b| {
        b.map("t", Some(&[("k", OuterValue::Undefined)]));
    });
    let r = build(&|b| {
        b.map("t", Some(&[("k", OuterValue::Record(&rec))]));
    });
    let all = [&n, &s, &u, &r];
    for (i, a) in all.iter().enumerate() {
        for (j, b) in all.iter().enumerate() {
            assert_eq!(snapshots_equal(a, b), i == j, "{i} vs {j}");
        }
    }
}

#[test]
fn hash_is_the_ts_fnv1a_over_ieee_words_and_utf16_codes() {
    // Values computed with the TS OuterSnapshotBuilder (solver/outerCycle.ts):
    //   new OuterSnapshotBuilder().num(1).build().hash                       -> 4198930381
    //   new OuterSnapshotBuilder().map("m", new Map([["a", 2]])).build().hash -> 363319965
    let mut b = OuterSnapshotBuilder::new();
    b.num(1.0);
    assert_eq!(b.build().hash, 4198930381);
    let mut b = OuterSnapshotBuilder::new();
    b.map("m", Some(&[("a", OuterValue::Num(2.0))]));
    assert_eq!(b.build().hash, 363319965);
}

#[test]
fn short_circuit_switch_is_thread_local_and_defaults_on() {
    assert!(outer_cycle_short_circuit_enabled());
    set_outer_cycle_short_circuit_enabled(false);
    assert!(!outer_cycle_short_circuit_enabled());
    std::thread::spawn(|| assert!(outer_cycle_short_circuit_enabled()))
        .join()
        .unwrap();
    set_outer_cycle_short_circuit_enabled(true);
}

/// Horizontal LN₂ transfer line, N segments, cold walls, discontinuous
/// custom h (vapour Nusselt below ρ = 100 kg/m³, a two-level boiling map
/// above it).
fn cycling_line(n: usize) -> serde_json::Value {
    use serde_json::json;
    let (l, d) = (7.0, 0.0102);
    let seg = l / n as f64;
    let flow_area = (std::f64::consts::PI / 4.0) * d * d;
    let mut nodes =
        vec![json!({ "id": "f0", "type": "boundary", "pressure": 373000, "temperature": 88.4 })];
    for i in 1..=n + 1 {
        let end = i == 1 || i == n + 1;
        nodes.push(json!({ "id": format!("f{i}"), "type": "internal", "pressure": 373000.0 - (i - 1) as f64 * 900.0,
            "temperature": 285, "volume": flow_area * seg * if end { 0.5 } else { 1.0 } }));
    }
    nodes.push(json!({ "id": format!("f{}", n + 2), "type": "boundary", "pressure": 373000.0 - n as f64 * 900.0, "temperature": 300 }));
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
    let mut solids = Vec::new();
    let mut conductors = Vec::new();
    for i in 0..=n {
        let end = i == 0 || i == n;
        let area = std::f64::consts::PI * d * seg * if end { 0.5 } else { 1.0 };
        solids.push(json!({ "id": format!("s{i}"), "type": "solid", "temperature": 100,
            "mass": 0.25 * if end { 0.5 } else { 1.0 }, "cp": { "material": "stainless-steel-304" } }));
        conductors.push(json!({ "id": format!("conv{i}"), "from": format!("f{}", i + 1), "to": format!("s{i}"),
            "type": { "kind": "convection", "area": area, "correlation": { "model": "custom",
                "expression": "rho < 100 ? 3.66*k/D : (Tw - Tf > 30 ? 200 : 4000)", "diameter": d, "flowArea": flow_area } } }));
    }
    json!({
        "settings": { "mode": "transient", "tolerance": 1e-5, "maxIterations": 200, "relaxation": 0.7,
            "endTime": 2, "dt": 0.25, "timeStepping": "fixed" },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": nodes, "branches": branches, "solidNodes": solids, "conductors": conductors
    })
}

#[test]
fn fires_on_a_periodic_outer_orbit_and_leaves_the_result_bit_identical() {
    use openflume_core::perf::{PerfOptions, get_perf_snapshot, set_perf_enabled_with};
    let c = support::solve::cfg(cycling_line(3));
    set_outer_cycle_short_circuit_enabled(false);
    set_perf_enabled_with(
        true,
        PerfOptions {
            track_unique_keys: false,
        },
    );
    let full = support::solve::transient(&c);
    let full_residuals = get_perf_snapshot().residual_calls;
    set_outer_cycle_short_circuit_enabled(true);
    set_perf_enabled_with(
        true,
        PerfOptions {
            track_unique_keys: false,
        },
    );
    let fast = support::solve::transient(&c);
    let perf = get_perf_snapshot();
    set_perf_enabled_with(false, PerfOptions::default());
    assert!(perf.outer_cycle_short_circuits > 0);
    assert!(perf.outer_iters_skipped > 0);
    assert!(perf.residual_calls < full_residuals);
    assert_eq!(
        serde_json::to_string(&fast).unwrap(),
        serde_json::to_string(&full).unwrap()
    );
    assert_eq!(fast.step_newton_iterations, full.step_newton_iterations);
}
