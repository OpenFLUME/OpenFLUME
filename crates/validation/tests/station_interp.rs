//! Analytical unit tests for the station-interpolation and smooth
//! threshold-crossing utilities (port of `stationInterp.test.ts`).
//!
//! The smoothness test is the point of the exercise: the naive "first index
//! below threshold" is piecewise-constant in any parameter (gradient
//! identically zero a.e. — the measured calibration trap), while the
//! interpolated crossing is exact on linear traces and varies smoothly under
//! perturbation.

use openflume_validation::station_interp::*;

fn at(x: &[f64], y: &[f64], q: f64) -> f64 {
    interpolate_at_position(x, y, q).unwrap()
}

fn cross(times: &[f64], values: &[f64], threshold: f64) -> Option<f64> {
    threshold_crossing_time(times, values, threshold, CrossingDirection::Below).unwrap()
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs {b}");
}

#[test]
fn interpolation_is_exact_on_a_linear_field_at_interior_points() {
    let x = [0.0, 3.0, 7.0, 12.0, 20.0];
    let f = |xx: f64| 2.0 * xx + 1.0;
    let y: Vec<f64> = x.iter().map(|v| f(*v)).collect();
    for q in [0.5, 2.9, 3.0, 5.0, 11.9, 19.999] {
        close(at(&x, &y, q), f(q), 5e-11);
    }
}

#[test]
fn returns_the_chord_value_on_a_quadratic_field() {
    // T = x^2 sampled at integers; linear interp on [1,2] at x=1.5 = (1+4)/2 = 2.5
    let x = [0.0, 1.0, 2.0, 3.0];
    let y: Vec<f64> = x.iter().map(|v| v * v).collect();
    close(at(&x, &y, 1.5), 2.5, 5e-13);
    // chord on [2,3] at 2.25: 4 + 0.25*(9-4) = 5.25
    close(at(&x, &y, 2.25), 5.25, 5e-13);
}

#[test]
fn clamps_at_the_ends_no_extrapolation() {
    let x = [1.0, 2.0, 3.0];
    let y = [10.0, 20.0, 30.0];
    assert_eq!(at(&x, &y, -5.0), 10.0);
    assert_eq!(at(&x, &y, 1.0), 10.0);
    assert_eq!(at(&x, &y, 3.0), 30.0);
    assert_eq!(at(&x, &y, 99.0), 30.0);
}

#[test]
fn interpolation_errors_on_bad_input() {
    assert!(interpolate_at_position(&[1.0, 2.0], &[1.0], 1.5).is_err());
    assert!(interpolate_at_position(&[], &[], 1.5).is_err());
    assert!(interpolate_at_position(&[2.0, 1.0], &[1.0, 2.0], 1.5).is_err()); // not ascending
}

#[test]
fn interpolates_every_time_slice_to_the_station() {
    // Three nodes at 0/10/20 m; field T(x,k) = x + 100*k (linear in x ⇒ exact).
    let x_pos = [0.0, 10.0, 20.0];
    let traces = vec![
        vec![0.0, 100.0, 200.0],
        vec![10.0, 110.0, 210.0],
        vec![20.0, 120.0, 220.0],
    ];
    let s = interpolate_trace_to_station(&x_pos, &traces, 15.0).unwrap();
    assert_eq!(s, [15.0, 115.0, 215.0]);
}

#[test]
fn trace_interpolation_clamps_beyond_the_last_node() {
    let x_pos = [0.0, 10.0, 20.0];
    let traces = vec![vec![0.0, 5.0], vec![10.0, 15.0], vec![20.0, 25.0]];
    assert_eq!(
        interpolate_trace_to_station(&x_pos, &traces, 25.0).unwrap(),
        [20.0, 25.0]
    );
}

#[test]
fn trace_interpolation_rejects_a_trace_count_mismatch() {
    assert!(interpolate_trace_to_station(&[0.0, 1.0], &[vec![1.0]], 0.5).is_err());
}

fn ramp_times() -> Vec<f64> {
    (0..31).map(|k| f64::from(k) * 10.0).collect()
}

#[test]
fn crossing_is_exact_on_an_analytically_known_monotone_crossing() {
    // T(t) = 300 − 1.7 t  ⇒ crosses 100 K at t = 200/1.7 = 117.6470588…
    let times = ramp_times();
    let values: Vec<f64> = times.iter().map(|t| 300.0 - 1.7 * t).collect();
    close(cross(&times, &values, 100.0).unwrap(), 200.0 / 1.7, 5e-10);
}

#[test]
fn crossing_brackets_the_naive_step_answer() {
    let times = ramp_times();
    let values: Vec<f64> = times.iter().map(|t| 300.0 - 1.7 * t).collect();
    let naive_idx = values.iter().position(|v| *v < 100.0).unwrap();
    let tc = cross(&times, &values, 100.0).unwrap();
    assert!(tc >= times[naive_idx - 1]);
    assert!(tc <= times[naive_idx]);
}

#[test]
fn handles_direction_above() {
    let times = [0.0, 1.0, 2.0, 3.0];
    let values = [10.0, 30.0, 50.0, 70.0]; // crosses 40 between k=1 and k=2
    let t = threshold_crossing_time(&times, &values, 40.0, CrossingDirection::Above)
        .unwrap()
        .unwrap();
    close(t, 1.5, 5e-13);
}

#[test]
fn returns_times_0_when_already_past_the_threshold_at_record_start() {
    assert_eq!(
        cross(&[5.0, 10.0, 15.0], &[50.0, 40.0, 30.0], 100.0),
        Some(5.0)
    );
}

#[test]
fn returns_none_for_a_non_crossing_trace() {
    assert_eq!(
        cross(
            &[0.0, 10.0, 20.0, 30.0],
            &[300.0, 250.0, 200.0, 150.0],
            100.0
        ),
        None
    );
}

#[test]
fn non_monotone_convention_first_crossing_is_returned() {
    // Dips below threshold at k=2, rises back above, falls again at k=4.
    let times = [0.0, 1.0, 2.0, 3.0, 4.0];
    let values = [300.0, 150.0, 90.0, 150.0, 80.0];
    // first crossing between k=1 (150) and k=2 (90): t = 1 + (150−100)/(150−90)
    close(
        cross(&times, &values, 100.0).unwrap(),
        1.0 + 50.0 / 60.0,
        5e-10,
    );
}

#[test]
fn errors_on_length_mismatch_none_on_empty() {
    assert!(threshold_crossing_time(&[0.0, 1.0], &[1.0], 0.5, CrossingDirection::Below).is_err());
    assert_eq!(cross(&[], &[], 0.5), None);
}

// ---- smoothness: the property that makes gradient calibration possible ------

/// Family of parametrised cooling traces `T(t; a) = 300 − a·t` sampled on a
/// fixed 10 s grid.  Analytic crossing of 100 K: `t*(a) = 200/a`.  Because
/// each trace is exactly linear in t, the interpolated crossing must equal
/// `t*(a)` EXACTLY; the naive step version must quantise.
fn t_star(a: f64) -> f64 {
    200.0 / a
}

fn grid() -> Vec<f64> {
    (0..61).map(|k| f64::from(k) * 10.0).collect() // 0…600 s
}

fn trace(a: f64) -> Vec<f64> {
    grid().iter().map(|t| 300.0 - a * t).collect()
}

#[test]
fn interpolated_crossing_is_exact_on_linear_traces() {
    for a in [0.4, 0.5, 0.75, 1.0, 1.3, 1.7, 2.0] {
        close(cross(&grid(), &trace(a), 100.0).unwrap(), t_star(a), 5e-10);
    }
}

#[test]
fn naive_crossing_is_piecewise_constant_the_trap() {
    let times = grid();
    let naive = |a: f64| trace(a).iter().position(|x| *x < 100.0).map(|i| times[i]);
    // Two different parameter values with DIFFERENT analytic crossings…
    // (both inside the same 10 s grid cell (390, 400))
    let a1 = 0.502; // t* = 398.41 s
    let a2 = 0.508; // t* = 393.70 s
    assert!((t_star(a1) - t_star(a2)).abs() > 5e-4);
    // …collapse to the SAME naive answer ⇒ local gradient exactly zero.
    assert_eq!(naive(a1), naive(a2));
    // The smooth crossing separates them.
    let s1 = cross(&times, &trace(a1), 100.0).unwrap();
    let s2 = cross(&times, &trace(a2), 100.0).unwrap();
    assert!(s1 > s2);
    assert!((s1 - s2).abs() > 1.0);
}

#[test]
fn crossing_time_varies_smoothly_under_a_small_parameter_perturbation() {
    // Central-difference quotient ≈ analytic derivative dt*/da = −200/a²,
    // and the perturbation response is proportional (Lipschitz), not a jump.
    let a = 1.0;
    let da = 1e-3;
    let times = grid();
    let s = |aa: f64| cross(&times, &trace(aa), 100.0).unwrap();
    let dq = (s(a + da) - s(a - da)) / (2.0 * da);
    // Central difference has O(da²) truncation = (da²/6)·|f‴| = 2e-4 here;
    // assert agreement within that deterministic bound.
    assert!((dq - (-200.0 / (a * a))).abs() < 3e-4);
    // Response stays bounded and continuous down to arbitrarily small da:
    for eps in [1e-4, 1e-6, 1e-8] {
        assert!((s(a + eps) - s(a)).abs() <= (200.0 / (a * a)) * eps + 1e-6);
    }
}

#[test]
fn crossing_is_smooth_under_small_perturbation_of_the_samples() {
    // Perturb one interior sample value by ε; crossing moves by O(ε), not by a grid step.
    let times = grid();
    let base = trace(1.0);
    let k_cross = base.iter().position(|v| *v < 100.0).unwrap();
    let s0 = cross(&times, &base, 100.0).unwrap();
    let eps = 1e-3;
    let mut perturbed = base.clone();
    perturbed[k_cross - 1] += eps; // move the bracketing sample
    let s1 = cross(&times, &perturbed, 100.0).unwrap();
    // slope of values at the bracket is −10 K/step ⇒ Δt ≈ ε/10 s, tiny vs the 10 s grid.
    assert!((s1 - s0).abs() < 0.001);
    assert!((s1 - s0).abs() > 0.0);
}
