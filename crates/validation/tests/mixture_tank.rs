//! Helium pressurization of a He–N₂ ullage expelling a liquid across a
//! massless diaphragm against the RK4 integration of the lumped ODE on the
//! same Dalton model (scientific tier).  Defined once in `mixture_tank` and
//! rendered by the mixture-tank report.

mod support;

use openflume_validation::mixture_tank::*;
use support::solve_transient;

/// The reference itself: RK4 at 1e-3 s against RK4 at 2e-3 s.  Fourth
/// order makes the difference ≈ 15 × the error of the finer one; measured
/// 1.6e-13 relative, bar 1e-11.
#[test]
fn the_rk4_reference_is_converged() {
    let c = DIAPHRAGM_CASE;
    let fine = diaphragm_reference(&c, 1e-3).unwrap();
    let coarse = diaphragm_reference(&c, 2e-3).unwrap();
    let err = trace_errors(&coarse, &fine).unwrap();
    assert!(err.iter().all(|e| *e < 1e-11), "{err:?}");
}

/// The solver at the working step (0.01 s) and at 0.02 s against RK4 at
/// 1e-3 s.  Bar: 1e-3 relative on P, T, V and ṁ_out at the working step
/// (design §1.8, the tank-transient report's class; measured 1.44e-4).
/// Backward Euler is first order: the error ratio between the two steps
/// is 2 within 5 % (measured 2.00).  Y_He is exact to the solve tolerance
/// (fixed inflow, no gas outflow): 1e-10 absolute (measured 9e-14).
#[test]
fn the_ullage_follows_the_lumped_ode_at_first_order() {
    let c = DIAPHRAGM_CASE;
    let reference = diaphragm_reference(&c, 1e-3).unwrap();
    let working = trace_errors(
        &solve_diaphragm(&solve_transient, &c, 0.01).unwrap(),
        &reference,
    )
    .unwrap();
    let coarse = trace_errors(
        &solve_diaphragm(&solve_transient, &c, 0.02).unwrap(),
        &reference,
    )
    .unwrap();
    for k in [0, 1, 2, 4] {
        assert!(working[k] < 1e-3, "channel {k}: {working:?}");
        let ratio = coarse[k] / working[k];
        assert!(
            (ratio - 2.0).abs() < 0.1,
            "channel {k}: order ratio {ratio}"
        );
    }
    assert!(working[3] < 1e-10 && coarse[3] < 1e-10, "Y_He {working:?}");
}
