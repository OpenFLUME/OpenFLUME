//! Port of src/core/__tests__/outerCycle.test.ts — exact limit-cycle
//! short-circuit of the transient outer loop (solver/outer_cycle.rs, wired in
//! solver/step.rs).
//!
//! The snapshot/detector unit case runs now; the end-to-end case needs the
//! transient solver, real fluids and perf wiring and is `#[ignore]`d until
//! those land (listed in PORTING.md).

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

#[test]
#[ignore = "pending: transient/solver port"]
fn fires_on_a_periodic_outer_orbit_and_leaves_the_result_bit_identical() {
    // TS (outerCycle.test.ts): `cyclingLine(3)` — horizontal LN2 transfer line,
    // N=3 segments, cold stainless-steel walls, custom h
    // "rho < 100 ? 3.66*k/D : (Tw - Tf > 30 ? 200 : 4000)" (L=7 m, D=0.0102 m,
    // flowSource 0.0045 kg/s, endTime 2 s, dt 0.25 s fixed, momentumFlux and
    // kineticEnergy on, Nitrogen real fluid). Solve twice with perf enabled
    // (trackUniqueKeys off): short-circuit OFF then ON. Assert
    //   perf.outer_cycle_short_circuits > 0, perf.outer_iters_skipped > 0,
    //   residual_calls(on) < residual_calls(off),
    //   the whole TransientResult and step_newton_iterations equal bit-for-bit.
    unimplemented!("re-enable when `transient` lands");
}
