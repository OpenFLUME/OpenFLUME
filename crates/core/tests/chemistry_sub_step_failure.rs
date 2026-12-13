//! Port of `src/core/__tests__/chemistrySubStepFailure.test.ts`.
//!
//! The reaction sub-step is operator-split AFTER the transport Newton and
//! mutates node species and temperature. If its stiff integration fails, the
//! node is left at the transport solution, which is not a solution of the
//! split equations — so the step must not be certified. Both cases are
//! solver-level; the model-level contract (a failed BDF1 integration of the
//! chemistry RHS is an `Err`) is tested in `tests/reacting_flow.rs`.

#[test]
#[ignore = "pending: solver port"]
fn reaction_sub_step_failure_withdraws_the_steps_certification_and_names_the_node() {
    // TS: reactingTank() (idealGas air; A→B, k = 10; boundary in/out and an
    // internal tank, V = 1e-3, 1e5 Pa, 300 K, Y = {A: 1, B: 0}; zero-flow
    // sources; transient dt 0.002) with `integrateBDF1` mocked to throw
    // "BDF1 exceeded maxSteps (forced by test)". solve_state_step returns
    // converged == false, chemistryFailed == ["tank"], and the transport
    // solution stands (tank Y_A still exactly 1).
    unimplemented!("re-enable when `solver` lands");
}

#[test]
#[ignore = "pending: transient port"]
fn reaction_sub_step_failure_propagates_to_the_transient_result() {
    // TS: solve_transient(reactingTank()).converged == false with the same
    // forced failure.
    unimplemented!("re-enable when `transient` lands");
}
