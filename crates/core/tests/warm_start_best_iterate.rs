//! A transient step publishes the best iterate its Newton iterations
//! reached, never its warm start, unless the warm start already meets the
//! stopping rule (issue #95).
//!
//! The LOX/RP-1 thruster startup at Δt = 1.25 s and relaxation 1 starts
//! with its feed nodes near 0.99 MPa, which the first step raises to about
//! 3.40 MPa.  From that warm start the merit norm, which adds mass rows in kg/s to
//! momentum rows in Pa and energy rows in W, ranks no Newton point below the
//! warm start.  Kept as the best iterate,
//! the warm start is restored after every outer iteration and both steps
//! publish the initial state with a scaled residual of 791.  Taken from the
//! Newton points instead, both steps converge to a scaled residual of about
//! 3e-12.

mod support;

use openflume_core::schema::TransientResult;
use support::models::example;
use support::solve::transient;

/// The published fluid state at `times[i]`: every node's pressure and
/// density and every branch's mass flow.
fn fluid_state(r: &TransientResult, i: usize) -> Vec<f64> {
    let nodes = r.nodes.values().flat_map(|n| [n.pressure[i], n.density[i]]);
    let flows = r.branches.values().map(|b| b.mdot[i]);
    nodes.chain(flows).collect()
}

#[test]
fn a_step_from_a_far_warm_start_publishes_its_newton_iterate() {
    let mut cfg = example("lox-rp-1-thruster-transient-startup");
    cfg.settings.dt = Some(1.25);
    cfg.settings.end_time = Some(2.5);
    cfg.settings.relaxation = Some(1.0);
    let r = transient(&cfg);
    assert_eq!(r.times, [0.0, 1.25, 2.5]);

    // The nodes leave their initial pressures: a published warm start would
    // repeat every pressure, density and flow of the step before.  (The
    // t = 0 sample carries the `initialMdot` flows, not the solver's warm
    // start, so it is the second step that shows the repeat.)
    for k in 0..r.times.len() - 1 {
        assert!(
            fluid_state(&r, k + 1) != fluid_state(&r, k),
            "the step ending at {} s publishes the previous step's state",
            r.times[k + 1]
        );
    }

    let converged = r
        .step_converged
        .as_deref()
        .expect("stepConverged on a fixed-step run");
    assert_eq!(converged, [true, true]);
    assert!(r.converged);
    let scaled = r
        .step_residuals_scaled
        .as_deref()
        .expect("stepResidualsScaled");
    // Certification bar: tolerance 1e-7 · 1e3.
    assert!(
        scaled.iter().all(|&s| s < 1e-4),
        "scaled residuals {scaled:?}"
    );
}
