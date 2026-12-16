//! Port of src/core/__tests__/perf.test.ts — opt-in profiler API (no real
//! fluids, safe for the fast suite).
//!
//! The timers themselves are exercised by the performance study scripts on
//! real solves; this file only pins enable/disable, snapshot isolation, and
//! reentrancy. The profiler state is thread-local, so every test (each runs on
//! its own thread) starts disabled and cannot disturb another.

use openflume_core::perf::{
    DenseSolveGuard, JacobianGuard, JacobianKind, PerfOptions, PhCacheKind, PhKeyKind,
    PropertyCallKind, PropertyGuard, enter_dense_solve, enter_jacobian, enter_property,
    get_perf_snapshot, leave_dense_solve, leave_jacobian, leave_property, perf_enabled,
    record_cache_hit, record_custom_h, record_outer_cycle_short_circuit, record_ph_key,
    record_residual_eval, reset_perf, set_perf_enabled, set_perf_enabled_with,
};

/// Disable on drop, like the TS `afterEach(() => setPerfEnabled(false))`.
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        set_perf_enabled(false);
    }
}

#[test]
fn is_off_by_default_and_snapshots_are_empty() {
    let _r = Reset;
    assert!(!perf_enabled());
    let snap = get_perf_snapshot();
    assert_eq!(snap.property_ms, 0.0);
    assert_eq!(snap.property_calls.state_ph, 0);
    assert_eq!(snap.residual_calls, 0);
    assert_eq!(snap.unique_state_ph, 0);
}

#[test]
fn records_reentrant_property_time_without_double_counting_nested_calls() {
    let _r = Reset;
    set_perf_enabled(true);
    enter_property(PropertyCallKind::StatePh);
    enter_property(PropertyCallKind::GetSatProps);
    leave_property();
    leave_property();
    let snap = get_perf_snapshot();
    assert_eq!(snap.property_calls.state_ph, 1);
    assert_eq!(snap.property_calls.get_sat_props, 1);
    assert!(snap.property_ms >= 0.0);
}

#[test]
fn attributes_residual_evals_inside_an_open_jacobian_build() {
    let _r = Reset;
    set_perf_enabled(true);
    record_residual_eval();
    enter_jacobian(JacobianKind::Hybrid);
    record_residual_eval();
    record_residual_eval();
    leave_jacobian();
    record_residual_eval();
    let snap = get_perf_snapshot();
    assert_eq!(snap.residual_calls, 4);
    assert_eq!(snap.residual_calls_in_jacobian, 2);
    assert_eq!(snap.jacobian_builds.hybrid, 1);
}

#[test]
fn counts_would_be_exact_key_memoization_keys() {
    let _r = Reset;
    set_perf_enabled(true);
    record_ph_key(PhKeyKind::StatePh, "Nitrogen", 1e5, 1e5);
    record_ph_key(PhKeyKind::StatePh, "Nitrogen", 1e5, 1e5);
    record_ph_key(PhKeyKind::StatePh, "Nitrogen", 2e5, 1e5);
    for _ in 0..3 {
        enter_property(PropertyCallKind::StatePh);
    }
    for _ in 0..3 {
        leave_property();
    }
    let snap = get_perf_snapshot();
    assert_eq!(snap.unique_state_ph, 2);
    assert_eq!(snap.property_calls.state_ph, 3);
}

#[test]
fn unique_keys_follow_js_string_identity_and_can_be_switched_off() {
    let _r = Reset;
    set_perf_enabled(true);
    // String(-0) === "0" and String(NaN) === "NaN": signed zeros and all NaNs collapse.
    record_ph_key(PhKeyKind::InternalEnergyPh, "N2", 0.0, 1.0);
    record_ph_key(PhKeyKind::InternalEnergyPh, "N2", -0.0, 1.0);
    record_ph_key(PhKeyKind::InternalEnergyPh, "N2", f64::NAN, 1.0);
    record_ph_key(PhKeyKind::InternalEnergyPh, "N2", -f64::NAN, 1.0);
    record_ph_key(PhKeyKind::InternalEnergyPh, "O2", 0.0, 1.0);
    assert_eq!(get_perf_snapshot().unique_internal_energy_ph, 3);
    set_perf_enabled_with(
        true,
        PerfOptions {
            track_unique_keys: false,
        },
    );
    record_ph_key(PhKeyKind::StatePh, "N2", 1.0, 1.0);
    assert_eq!(get_perf_snapshot().unique_state_ph, 0);
}

#[test]
fn counts_lru_value_cache_hits_per_kind_gated_on_the_enabled_flag() {
    let _r = Reset;
    record_cache_hit(PhCacheKind::StatePh); // disabled: must not count
    set_perf_enabled(true);
    record_cache_hit(PhCacheKind::StatePh);
    record_cache_hit(PhCacheKind::StatePh);
    record_cache_hit(PhCacheKind::DerivativesPh);
    let snap = get_perf_snapshot();
    assert_eq!(snap.cache_hits.state_ph, 2);
    assert_eq!(snap.cache_hits.derivatives_ph, 1);
    assert_eq!(snap.cache_hits.internal_energy_ph, 0);
    assert_eq!(snap.cache_hits.get(PhCacheKind::StatePh), 2);
    reset_perf();
    assert_eq!(get_perf_snapshot().cache_hits.state_ph, 0);
}

#[test]
fn reset_clears_accumulators_while_leaving_the_enabled_flag() {
    let _r = Reset;
    set_perf_enabled(true);
    enter_dense_solve();
    leave_dense_solve();
    record_residual_eval();
    reset_perf();
    assert!(perf_enabled());
    let snap = get_perf_snapshot();
    assert_eq!(snap.dense_solve_calls, 0);
    assert_eq!(snap.residual_calls, 0);
}

#[test]
fn snapshot_is_a_copy() {
    let _r = Reset;
    set_perf_enabled(true);
    enter_property(PropertyCallKind::StatePh);
    leave_property();
    let mut snap = get_perf_snapshot();
    snap.property_calls.state_ph = 999;
    assert_eq!(snap.property_calls.state_ph, 999);
    assert_eq!(get_perf_snapshot().property_calls.state_ph, 1);
}

#[test]
fn guards_balance_depth_counters_on_early_exit_and_disabled_state() {
    let _r = Reset;
    // Disabled: guards are no-ops.
    {
        let _g = PropertyGuard::new(PropertyCallKind::PtFlash);
    }
    assert_eq!(get_perf_snapshot().property_calls.pt_flash, 0);
    set_perf_enabled(true);
    fn early(flag: bool) -> Option<u32> {
        let _g = DenseSolveGuard::new();
        let _p = PropertyGuard::new(PropertyCallKind::Other);
        if flag {
            return None;
        }
        Some(1)
    }
    assert_eq!(early(true), None);
    assert_eq!(early(false), Some(1));
    {
        let _j = JacobianGuard::new(JacobianKind::Fd);
        record_residual_eval();
    }
    record_residual_eval();
    let snap = get_perf_snapshot();
    assert_eq!(snap.dense_solve_calls, 2);
    assert_eq!(snap.property_calls.other, 2);
    assert_eq!(snap.jacobian_builds.fd, 1);
    assert_eq!(snap.residual_calls, 2);
    assert_eq!(snap.residual_calls_in_jacobian, 1);
    // A balanced pair closes the reentrancy window: a later call starts a fresh timer.
    enter_property(PropertyCallKind::Other);
    leave_property();
    assert!(get_perf_snapshot().property_ms >= 0.0);
}

#[test]
fn custom_h_and_outer_cycle_counters_accumulate_only_when_enabled() {
    let _r = Reset;
    record_custom_h(1.5);
    record_outer_cycle_short_circuit(10);
    assert_eq!(get_perf_snapshot().custom_h_evals, 0);
    set_perf_enabled(true);
    record_custom_h(1.5);
    record_custom_h(2.0);
    record_outer_cycle_short_circuit(10);
    record_outer_cycle_short_circuit(5);
    let snap = get_perf_snapshot();
    assert_eq!(snap.custom_h_evals, 2);
    assert_eq!(snap.custom_h_ms, 3.5);
    assert_eq!(snap.outer_cycle_short_circuits, 2);
    assert_eq!(snap.outer_iters_skipped, 15);
}

#[test]
fn dense_solve_is_attributed_by_linalg() {
    let _r = Reset;
    set_perf_enabled(true);
    let x = openflume_core::solver::linalg::solve_dense(
        &openflume_core::solver::matrix::Matrix::from_rows(&[vec![2.0]]),
        &[4.0],
    );
    assert_eq!(x, [2.0]);
    let snap = get_perf_snapshot();
    assert_eq!(snap.dense_solve_calls, 1);
    assert!(snap.dense_solve_ms >= 0.0);
}

#[test]
fn state_is_per_thread() {
    let _r = Reset;
    set_perf_enabled(true);
    record_residual_eval();
    std::thread::spawn(|| {
        assert!(!perf_enabled());
        record_residual_eval(); // disabled on that thread
        assert_eq!(get_perf_snapshot().residual_calls, 0);
    })
    .join()
    .unwrap();
    assert_eq!(get_perf_snapshot().residual_calls, 1);
}
