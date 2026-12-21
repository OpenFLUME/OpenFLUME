//! A finite-difference Jacobian column whose base state lies outside the
//! fluid's range is skipped, like a column whose perturbed residual fails.
//!
//! The case is the liquid-hydrogen restriction line of issue #63 on the
//! tabular backend.  A Newton iterate drove a two-phase node to the 1 Pa
//! pressure floor, where the solver's guarded `safe_state_ph` still answers
//! through its fallbacks and the saturation flash that picks the one-sided
//! h step does not ("rhomolar is less than zero"); the error aborted the
//! whole transient.
//! The node state below is that iterate's: P = 1 Pa, h = 393 245.5 J/kg,
//! quality 0.985.

mod support;

use openflume_core::schema::JacobianKind;
use openflume_core::solver::{
    ProbeOptions, SolveStepOptions, SolverContext, StepState, build_solver_context,
    create_initial_state, probe_jacobians, solve_state_step,
};
use serde_json::json;
use support::solve::cfg;

const P_FLOOR: f64 = 1.0;
const H_ITERATE: f64 = 393_245.525_918_268_66;

/// Tank liquid (2.15 bar, 21.46 K) → valve → `mid` → orifice → line at
/// 1.0177 bar, hydrogen on the tabular backend, `mid` placed at the iterate.
fn line_at_the_floor() -> (SolverContext, StepState) {
    let config = cfg(json!({
        "settings": { "mode": "transient", "dt": 0.05, "endTime": 0.05, "tolerance": 1e-5, "maxIterations": 200, "relaxation": 0.7 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Hydrogen", "backend": "tabular" } },
        "nodes": [
            { "id": "tank", "type": "boundary", "pressure": 215360.0, "temperature": 21.46 },
            { "id": "mid", "type": "internal", "pressure": 1.5e5, "temperature": 30.0, "volume": 1e-5 },
            { "id": "out", "type": "boundary", "pressure": 101770.0, "temperature": 300.0 }
        ],
        "branches": [
            { "id": "iso", "from": "tank", "to": "mid", "initialMdot": 1e-3,
              "component": { "type": "valve", "area": 3e-6, "cd": 1.0, "position": 1.0 } },
            { "id": "ori", "from": "mid", "to": "out", "initialMdot": 1e-3,
              "component": { "type": "orifice", "area": 1e-6, "cd": 1.0 } }
        ]
    }));
    let ctx = build_solver_context(&config).unwrap();
    let mut state = create_initial_state(&ctx, &config).unwrap();
    let i = ctx.node_index["mid"];
    state.node_p[i] = P_FLOOR;
    state.node_h.as_mut().unwrap()[i] = H_ITERATE;
    (ctx, state)
}

#[test]
fn the_fd_jacobian_skips_a_column_whose_saturation_state_cannot_be_evaluated() {
    // The state the abort came from: the saturation flash at 1 Pa fails.
    let (ctx, state) = line_at_the_floor();
    let sat = ctx.fluid.saturation(P_FLOOR);
    assert!(sat.is_err(), "saturation at 1 Pa: {sat:?}");
    let prev = state.clone();
    let probe = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(0.05),
            t: Some(0.05),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap_or_else(|e| panic!("the Jacobian build aborted: {e}"));
    // The skipped column is left at zero; every entry is finite.
    let fd = probe.fd.to_rows();
    assert!(fd.iter().flatten().all(|v| v.is_finite()));
}

#[test]
fn a_step_from_the_floor_iterate_returns_a_result_instead_of_aborting() {
    // The step must return a result, converged or honestly not, instead of
    // aborting with the property error.  From this iterate it converges with
    // both Jacobian builders, and `mid` lands between the two boundary
    // pressures (1.0177 and 2.1536 bar).
    for jacobian in [JacobianKind::Hybrid, JacobianKind::Fd] {
        let (mut ctx, mut state) = line_at_the_floor();
        let prev = state.clone();
        let mut o = SolveStepOptions::new(1e-5, 200, 0.7);
        o.dt = Some(0.05);
        o.t = Some(0.05);
        o.prev_state = Some(&prev);
        o.jacobian = Some(jacobian);
        let res = solve_state_step(&mut ctx, &mut state, &mut o);
        let res = res.unwrap_or_else(|e| panic!("{jacobian:?}: the step aborted: {e}"));
        assert!(res.converged(), "{jacobian:?}");
        let p = state.node_p[ctx.node_index["mid"]];
        assert!(p > 101770.0 && p < 215360.0, "{jacobian:?}: mid at {p} Pa");
    }
}
