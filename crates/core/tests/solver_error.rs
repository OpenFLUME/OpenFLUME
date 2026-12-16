//! `SolverError` keeps the TypeScript solver's message text byte-for-byte and
//! keeps the typed cause of a wrapped failure reachable through `source()`.

use std::error::Error;

use openflume_core::components::ComponentError;
use openflume_core::controller_runtime::ControllerError;
use openflume_core::fluids::FluidError;
use openflume_core::solver::SolverError;
use openflume_core::usercode::expression::{ExpressionError, ExpressionPhase};

#[test]
fn wrapped_errors_display_as_their_cause_and_keep_it_as_the_source() {
    let cause = ComponentError::NoDualPath("valve");
    let e = SolverError::BranchPressureDrop {
        branch: "b1".into(),
        source: cause.clone(),
    };
    assert_eq!(
        e.to_string(),
        "branch b1: component `valve` has no dual-number pressure drop"
    );
    let source = e.source().expect("the component error is the source");
    assert_eq!(source.to_string(), cause.to_string());

    let logic = ExpressionError::new(ExpressionPhase::Parse, "bad token", Some(3));
    let e = SolverError::from(logic.clone());
    assert!(matches!(e, SolverError::Logic(_)));
    assert_eq!(e.to_string(), logic.to_string());

    let e = SolverError::BoundaryFluidUpdate {
        node: "n1".into(),
        t: 1.5,
        p: 1e21,
        temperature: 300.0,
        source: FluidError::Property("flash failed".into()),
    };
    assert_eq!(
        e.to_string(),
        "applyBoundaryConditions: real-fluid update failed for boundary node \"n1\" at t=1.5 (P=1e+21, T=300): flash failed"
    );
    assert!(e.source().is_some());
}

#[test]
fn structured_messages_are_unchanged() {
    let cases: Vec<(SolverError, &str)> = vec![
        (
            SolverError::UnknownBranchNode {
                branch: "b".into(),
                node: "n".into(),
            },
            "branch b: unknown node n",
        ),
        (
            SolverError::UnknownJunctionNode {
                junction: "j".into(),
                node: "n".into(),
            },
            "junction j: unknown node n",
        ),
        (
            SolverError::JunctionMissingBranch {
                junction: "j".into(),
                branch: "b".into(),
            },
            "buildSolverContext: junction j inlet references missing branch \"b\"",
        ),
        (
            SolverError::UnresolvedFormula { expr: "a+1".into() },
            "unresolved formula parameter { expr: \"a+1\" } reached the solver",
        ),
        (
            SolverError::NonPositiveEndTime,
            "Transient simulation requires settings.endTime > 0",
        ),
        (
            SolverError::MissingAdaptiveSettings,
            "adaptive time stepping requires settings.adaptive",
        ),
        (
            SolverError::ConductorTimeTableWithoutTime {
                conductor: "c".into(),
            },
            "conductor c: k timeTable requires a transient solve time (no steady-state meaning)",
        ),
        (
            SolverError::RadiationConductance {
                conductor: "c".into(),
            },
            "conductor c: getConductance is undefined for kind \"radiation\"",
        ),
        (
            SolverError::MissingPrevState,
            "transient storage without prevState",
        ),
        (
            SolverError::from(ControllerError::NonPositiveBoundaryPressure {
                controller: "pid".into(),
                value: -2.0,
            }),
            "Controller pid produced a non-positive boundary pressure (-2 Pa)",
        ),
        (
            SolverError::from(ControllerError::DuplicateOutputTarget {
                first: "a".into(),
                second: "b".into(),
                target: "valvePosition:v".into(),
            }),
            "Controllers \"a\" and \"b\" both write output target \"valvePosition:v\" (duplicate actuation targets are not supported)",
        ),
    ];
    for (e, text) in cases {
        assert_eq!(e.to_string(), text);
    }
}
