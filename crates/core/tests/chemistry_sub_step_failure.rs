//! Port of `src/core/__tests__/chemistrySubStepFailure.test.ts`.
//!
//! The reaction sub-step is operator-split AFTER the transport Newton and
//! mutates node species and temperature. If its stiff integration fails, the
//! node is left at the transport solution, which is not a solution of the
//! split equations — so the step must not be certified.  The TS suite mocks
//! `integrateBDF1` to throw; here the thread-local
//! `solver::step::set_force_chemistry_failure` hook does the same.

mod support;

use openflume_core::solver::step::set_force_chemistry_failure;
use openflume_core::solver::{
    SolveStepOptions, build_solver_context, create_initial_state, solve_state_step,
};
use openflume_core::transient::{TransientOptions, solve_transient};
use serde_json::json;
use support::solve::cfg;

fn reacting_tank() -> openflume_core::schema::NetworkConfig {
    let node = |id: &str, kind: &str| {
        let mut n = json!({ "id": id, "type": kind, "pressure": 1e5, "temperature": 300, "massFractions": { "A": 1, "B": 0 } });
        if kind == "internal" {
            n["volume"] = json!(1e-3);
        }
        n
    };
    cfg(json!({
        "settings": { "mode": "transient", "dt": 0.002, "endTime": 0.006, "timeStepping": "fixed",
            "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": { "names": ["A", "B"], "molecularWeights": [0.028, 0.028], "cp": [1000, 1000],
            "reactions": [{ "reactants": { "A": 1 }, "products": { "B": 1 }, "A": 10, "b": 0, "Ea": 0 }] },
        "nodes": [node("in", "boundary"), node("tank", "internal"), node("out", "boundary")],
        "branches": [
            { "id": "s1", "from": "in", "to": "tank", "component": { "type": "flowSource", "massFlow": 0 } },
            { "id": "s2", "from": "tank", "to": "out", "component": { "type": "flowSource", "massFlow": 0 } }
        ]
    }))
}

#[test]
fn reaction_sub_step_failure_withdraws_the_steps_certification_and_names_the_node() {
    set_force_chemistry_failure(true);
    let c = reacting_tank();
    let mut ctx = build_solver_context(&c).unwrap();
    let mut state = create_initial_state(&ctx, &c).unwrap();
    let mut opts = SolveStepOptions::new(1e-6, 200, 0.9);
    opts.dt = Some(0.002);
    opts.t = Some(0.0);
    let res = solve_state_step(&mut ctx, &mut state, &mut opts).unwrap();
    set_force_chemistry_failure(false);
    assert!(!res.converged());
    assert_eq!(res.chemistry_failed, vec!["tank".to_string()]);
    // The transport solution stands: species were not touched.
    let tank = ctx.node_idx("tank").unwrap();
    assert_eq!(state.node_y[tank].as_ref().unwrap()["A"], 1.0);
}

#[test]
fn reaction_sub_step_failure_propagates_to_the_transient_result() {
    set_force_chemistry_failure(true);
    let res = solve_transient(&reacting_tank(), TransientOptions::default()).unwrap();
    set_force_chemistry_failure(false);
    assert!(!res.converged);
}

/// A genuine (not forced) integrator failure takes the same path: with an
/// absurd temperature exponent the Arrhenius rate overflows (300^1000 = ∞,
/// so the FD Jacobian holds ∞ − ∞ = NaN), `integrate_bdf1` returns
/// `StiffOdeError::NonFinite` where the TypeScript looped forever, and the
/// sub-step reports the node instead of writing NaN into the state.
#[test]
fn a_non_finite_kinetics_integration_withdraws_certification_without_corrupting_the_state() {
    let mut raw = serde_json::to_value(reacting_tank()).unwrap();
    raw["species"]["reactions"][0]["b"] = json!(1000);
    let c = cfg(raw);
    let mut ctx = build_solver_context(&c).unwrap();
    let mut state = create_initial_state(&ctx, &c).unwrap();
    let mut opts = SolveStepOptions::new(1e-6, 200, 0.9);
    opts.dt = Some(0.002);
    opts.t = Some(0.0);
    let res = solve_state_step(&mut ctx, &mut state, &mut opts).unwrap();
    assert!(!res.converged());
    assert_eq!(res.chemistry_failed, vec!["tank".to_string()]);
    let tank = ctx.node_idx("tank").unwrap();
    assert_eq!(state.node_y[tank].as_ref().unwrap()["A"], 1.0);
    assert!(state.node_t[tank].is_finite());
}
