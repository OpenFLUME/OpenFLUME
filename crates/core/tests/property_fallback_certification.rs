//! Port of `propertyFallbackCertification.test.ts`.
//!
//! `safe_state_ph`'s final fallback tier returns a physically wrong but finite
//! state so an EOS failure does not kill the solve (`diagnostics`
//! `last_resort`).  A step that consumed such a value anywhere — residual,
//! Jacobian, node update — is built on fiction and must not be certified,
//! whatever residual the iteration then reports.
//!
//! The TypeScript test wraps `safeStatePH`: the FIRST call records a
//! last-resort fallback and returns the fabricated state, every later call is
//! the real function.  Here the same tier is simulated by the
//! `solver::props::set_fabricate_next_last_resort` hook.  The Newton converges
//! normally from one bad evaluation, which is exactly the case the guard
//! exists for — without it the step reports `converged: true`.  The cascade
//! itself (every tier, the counters) is covered by `tests/safe_props.rs`.

mod support;

use openflume_core::solver::props::{
    fabricate_next_last_resort_pending, set_fabricate_next_last_resort,
};
use openflume_core::solver::{
    SolveStepOptions, SolveStepResult, build_solver_context, create_initial_state, solve_state_step,
};
use serde_json::json;

/// Warm nitrogen vapour, far from the dome: a benign transient step.
fn nitrogen_line() -> openflume_core::schema::NetworkConfig {
    support::solve::cfg(json!({
        "meta": { "name": "n2 line", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 5e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "x": 1, "y": 0, "pressure": 4.5e5, "temperature": 300, "volume": 1e-3 },
            { "id": "out", "type": "boundary", "x": 2, "y": 0, "pressure": 4e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "p1", "from": "in", "to": "mid", "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "p2", "from": "mid", "to": "out", "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    }))
}

fn step(transient: bool, fabricate_first_evaluation: bool) -> SolveStepResult {
    let cfg = nitrogen_line();
    let mut ctx = build_solver_context(&cfg).unwrap();
    let mut state = create_initial_state(&ctx, &cfg).unwrap();
    // Armed only now: the initial state above also evaluates properties, and
    // those calls precede the step whose certification is under test.
    set_fabricate_next_last_resort(fabricate_first_evaluation);
    let mut o = SolveStepOptions::new(
        cfg.settings.tolerance,
        cfg.settings.max_iterations as usize,
        cfg.settings.relaxation.unwrap_or(1.0),
    );
    if transient {
        o.dt = cfg.settings.dt;
        o.t = Some(0.0);
    }
    solve_state_step(&mut ctx, &mut state, &mut o).unwrap()
}

#[test]
fn control_the_step_certifies_when_every_property_evaluation_is_real() {
    let res = step(false, false);
    assert!(res.converged());
    assert_eq!(res.property_fallbacks, 0);
}

#[test]
fn withdraws_a_steady_solves_certification_after_one_fabricated_evaluation() {
    // Steady solves have no retry cascade, so the guarded attempt IS the
    // result: the Newton converges from the bad point, the flag says no.
    let res = step(false, true);
    assert!(!fabricate_next_last_resort_pending(), "the tier did fire");
    assert!(!res.converged());
    assert_eq!(res.property_fallbacks, 1);
}

#[test]
fn makes_a_transient_retry_cascade_discard_the_tainted_tier_and_re_solve() {
    // Transient real-fluid steps cascade over step-control tiers and take the
    // first one that certifies.  The tainted first tier is refused, the second
    // sees only real properties and certifies cleanly — the fabricated
    // evaluation never reaches the accepted state.
    let res = step(true, true);
    assert!(!fabricate_next_last_resort_pending());
    assert!(res.converged());
    assert_eq!(res.property_fallbacks, 0);
}
