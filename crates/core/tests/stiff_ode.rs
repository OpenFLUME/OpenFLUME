//! Port of src/core/__tests__/stiffOde.test.ts — BDF1 stiff ODE integrator.

use openflume_core::math::DetMath;
use openflume_core::stiff_ode::{Bdf1Options, StiffOdeError, integrate_bdf1};

#[test]
fn stays_stable_on_scalar_stiff_test_at_large_dt() {
    // y' = -1000(y - cos(t)). The point is stability, not accuracy at large
    // step. BDF1 is unconditionally stable; with loose tol it should finish
    // without blow-up even with dt far beyond the explicit limit (~0.002).
    let f = |t: f64, y: &[f64]| vec![-1000.0 * (y[0] - t.dcos())];
    let tf = 0.05; // 50× the time constant (0.001)
    let res = integrate_bdf1(
        f,
        &[2.0],
        0.0,
        tf,
        Bdf1Options {
            atol: Some(1e-6),
            rtol: Some(1e-4),
            dt_max: Some(0.02),
            ..Default::default()
        },
    )
    .unwrap();

    // Exact steady-state particular solution: A·cos(t)+B·sin(t) where
    // B + 1000·A = 1000,  -A + 1000·B = 0  →  A ≈ 1, B ≈ 0.001
    let expected = (1000000.0 * tf.dcos() + 1000.0 * tf.dsin()) / 1000001.0;
    assert!((res.y[0] - expected).abs() < 0.05);
    assert!(res.y[0].is_finite());
}

#[test]
fn linear_stiff_2x2_with_eigenvalue_ratio_1e6() {
    // System: y' = A·y where A = [[-1, 1], [0, -1e6]]
    // Exact: y1(t) = y1(0)·exp(-t) + y2(0)·(exp(-t) - exp(-1e6·t))/(1e6 - 1)
    //        y2(t) = y2(0)·exp(-1e6·t)
    let lambda_fast = 1e6;
    let f = move |_t: f64, y: &[f64]| vec![-y[0] + y[1], -lambda_fast * y[1]];
    let y0 = [1.0, 1.0];
    let tf = 0.01; // 10× the slow time constant, 10000× the fast one
    let res = integrate_bdf1(
        f,
        &y0,
        0.0,
        tf,
        Bdf1Options {
            atol: Some(1e-6),
            rtol: Some(1e-4),
            dt_max: Some(0.02),
            ..Default::default()
        },
    )
    .unwrap();

    let exact_y2 = (-lambda_fast * tf).dexp();
    let exact_y1 = (-tf).dexp() + ((-tf).dexp() - exact_y2) / (lambda_fast - 1.0);

    assert!((res.y[1] - exact_y2).abs() / exact_y2.abs().max(1e-12) < 0.05);
    assert!((res.y[0] - exact_y1).abs() / exact_y1.abs().max(1e-12) < 0.05);
    assert!(res.y[0].is_finite() && res.y[1].is_finite());
}

#[test]
fn reversible_reaction_relaxes_to_equilibrium_with_known_analytical_solution() {
    // A ⇌ B with kf = 10, kr = 2
    // d[A]/dt = -kf·[A] + kr·[B]
    // Exact: [A](t) = [A]_eq + ([A]_0 - [A]_eq)·exp(-(kf+kr)·t)
    // Equilibrium: [A]_eq = kr/(kf+kr) = 2/12 = 0.1667
    let (kf, kr) = (10.0, 2.0);
    let f = move |_t: f64, y: &[f64]| {
        let rate = kf * y[0] - kr * y[1];
        vec![-rate, rate]
    };
    let y0 = [1.0, 0.0];
    let tf = 1.0; // several time constants (1/(kf+kr) = 1/12)
    let res = integrate_bdf1(
        f,
        &y0,
        0.0,
        tf,
        Bdf1Options {
            atol: Some(1e-8),
            rtol: Some(1e-6),
            ..Default::default()
        },
    )
    .unwrap();

    let a_eq = kr / (kf + kr);
    let a_exact = a_eq + (y0[0] - a_eq) * (-(kf + kr) * tf).dexp();
    assert!((res.y[0] - a_exact).abs() < 1e-6);
    assert!((res.y[1] - (1.0 - a_exact)).abs() < 1e-6);
}

#[test]
fn empirical_first_order_convergence_halve_step_error_halves() {
    // Simple exponential decay: y' = -y, y(0)=1, y(t)=exp(-t)
    // Not stiff — just verifying the integrator order.
    // Use loose tolerance so adaptive controller accepts the fixed step quickly.
    let tf = 0.5;
    let run = |dt_max: f64| {
        integrate_bdf1(
            |_t, y: &[f64]| vec![-y[0]],
            &[1.0],
            0.0,
            tf,
            Bdf1Options {
                atol: Some(1e-6),
                rtol: Some(1.0),
                dt_max: Some(dt_max),
                dt_min: Some(dt_max),
                ..Default::default()
            },
        )
        .unwrap()
    };

    let (res1, res2, res3) = (run(0.1), run(0.05), run(0.025));
    let exact = (-tf).dexp();
    let err1 = (res1.y[0] - exact).abs();
    let err2 = (res2.y[0] - exact).abs();
    let err3 = (res3.y[0] - exact).abs();

    // BDF1 is first-order: halving dt should roughly halve error
    let ratio12 = err1 / err2;
    let ratio23 = err2 / err3;

    assert!((1.5..=2.5).contains(&ratio12), "{ratio12}");
    assert!((1.5..=2.5).contains(&ratio23), "{ratio23}");
}

#[test]
fn exceeding_max_steps_is_an_error_with_the_ts_message() {
    let e = integrate_bdf1(
        |_t, y: &[f64]| vec![-y[0]],
        &[1.0],
        0.0,
        1.0,
        Bdf1Options {
            max_steps: Some(4),
            dt_max: Some(0.001),
            ..Default::default()
        },
    )
    .unwrap_err();
    match &e {
        StiffOdeError::MaxSteps { max_steps, .. } => assert_eq!(*max_steps, 4),
        other => panic!("{other:?}"),
    }
    assert!(
        e.to_string()
            .starts_with("BDF1 exceeded maxSteps (4) at t=")
    );
}

#[test]
fn a_nan_derivative_is_an_error_not_an_endless_loop() {
    // The TS loops forever here; the port must terminate.
    let e = integrate_bdf1(
        |_t, _y: &[f64]| vec![f64::NAN],
        &[1.0],
        0.0,
        1.0,
        Bdf1Options::default(),
    )
    .unwrap_err();
    assert!(matches!(e, StiffOdeError::NonFinite { .. }));
}

#[test]
fn an_empty_interval_returns_the_initial_state() {
    let r = integrate_bdf1(
        |_t, y: &[f64]| vec![-y[0]],
        &[3.0],
        1.0,
        1.0,
        Bdf1Options::default(),
    )
    .unwrap();
    assert_eq!((r.y, r.n_steps, r.n_rejected), (vec![3.0], 0, 0));
}
