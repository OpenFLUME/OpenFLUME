//! `validate_network` for the steady, transient, real-fluid, two-phase
//! quality-init and closure-fluid-state settings.  The solves are in the solver
//! and transient suites.
//!
//! Rows that the TypeScript tests feed with a value outside the declared
//! types (`closureFluidState: "explicit"`, `maxOuterIterations: -3 / 2.5 /
//! "10"`, a missing boundary `pressure` written through `as any` is fine —
//! it is optional) are decode errors in the typed schema and are asserted as
//! such.

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

fn validate(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

fn any(errs: &[String], needle: &str) -> bool {
    errs.iter().any(|e| e.contains(needle))
}

fn boundary(id: &str, x: f64) -> Value {
    json!({ "id": id, "type": "boundary", "x": x, "y": 0, "pressure": 1e5, "temperature": 300 })
}

fn make_config(settings: Value, nodes: Value, branches: Value) -> Value {
    json!({
        "meta": { "name": "test", "version": 2 },
        "settings": settings,
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches,
    })
}

fn steady() -> Value {
    json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 })
}

fn transient() -> Value {
    json!({ "mode": "transient", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 })
}

fn branch(id: &str, from: &str, to: &str, component: Value) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": component })
}

mod solver_test_validate_network {
    use super::*;

    #[test]
    fn catches_dangling_branch_refs() {
        let cfg = make_config(
            steady(),
            json!([boundary("A", 0.0)]),
            json!([branch(
                "b1",
                "A",
                "B",
                json!({ "type": "orifice", "area": 0.001, "cd": 0.6 })
            )]),
        );
        assert!(any(&validate(&cfg), "missing node"));
    }

    #[test]
    fn catches_missing_boundary_values() {
        let cfg = make_config(
            steady(),
            json!([{ "id": "A", "type": "boundary", "x": 0, "y": 0, "temperature": 300 }]),
            json!([]),
        );
        assert!(any(&validate(&cfg), "pressure"));
    }

    #[test]
    fn catches_no_boundary_nodes() {
        let cfg = make_config(
            steady(),
            json!([{ "id": "A", "type": "internal", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }]),
            json!([]),
        );
        assert!(any(&validate(&cfg), "No boundary"));
    }

    #[test]
    fn catches_duplicate_ids() {
        let cfg = make_config(
            steady(),
            json!([boundary("A", 0.0), boundary("A", 1.0)]),
            json!([]),
        );
        assert!(any(&validate(&cfg), "Duplicate node"));
    }

    #[test]
    fn catches_non_positive_geometry() {
        let cfg = make_config(
            steady(),
            json!([boundary("A", 0.0), boundary("B", 1.0)]),
            json!([
                branch(
                    "b1",
                    "A",
                    "B",
                    json!({ "type": "pipe", "length": -1, "diameter": 0.01, "roughness": 0 })
                ),
                branch(
                    "b2",
                    "A",
                    "B",
                    json!({ "type": "orifice", "area": 0, "cd": 0.6 })
                ),
                branch(
                    "b3",
                    "A",
                    "B",
                    json!({ "type": "resistance", "k": -1, "area": 0.01 })
                ),
            ]),
        );
        let errs = validate(&cfg);
        assert!(any(&errs, "length"));
        assert!(any(&errs, "area"));
        assert!(any(&errs, "k"));
    }

    #[test]
    fn allows_valid_config() {
        let cfg = make_config(
            steady(),
            json!([boundary("A", 0.0), boundary("B", 1.0)]),
            json!([branch(
                "b1",
                "A",
                "B",
                json!({ "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 0 })
            )]),
        );
        assert_eq!(validate(&cfg), Vec::<String>::new());
    }
}

mod transient_test_validation {
    use super::*;

    #[test]
    fn catches_missing_volume_in_transient() {
        let cfg = make_config(
            transient(),
            json!([{ "id": "A", "type": "internal", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }]),
            json!([]),
        );
        assert!(any(&validate(&cfg), "volume"));
    }

    fn with_volume_node(settings: Value) -> Value {
        make_config(
            settings,
            json!([
                { "id": "A", "type": "internal", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300, "volume": 0.1 },
                boundary("B", 1.0),
            ]),
            json!([]),
        )
    }

    #[test]
    fn catches_missing_dt_in_transient() {
        let cfg = with_volume_node(
            json!({ "mode": "transient", "endTime": 1, "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.9 }),
        );
        assert!(any(&validate(&cfg), "dt"));
    }

    #[test]
    fn catches_missing_end_time_in_transient() {
        let cfg = with_volume_node(
            json!({ "mode": "transient", "dt": 0.1, "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.9 }),
        );
        assert!(any(&validate(&cfg), "endTime"));
    }

    fn two_boundary_pump(component: Value) -> Value {
        make_config(
            transient(),
            json!([boundary("A", 0.0), boundary("B", 1.0)]),
            json!([branch("p1", "A", "B", component)]),
        )
    }

    #[test]
    fn catches_bad_pump_curve() {
        let cfg = two_boundary_pump(json!({ "type": "pump", "curve": [[0, 100], [1, 200]] }));
        assert!(any(&validate(&cfg), "monotonically decreasing"));
    }

    #[test]
    fn catches_pump_curve_with_non_ascending_flow_points() {
        let cfg = two_boundary_pump(json!({ "type": "pump", "curve": [[1, 200], [0, 100]] }));
        assert!(any(
            &validate(&cfg),
            "flow points must be strictly increasing"
        ));
    }

    #[test]
    fn catches_valve_position_out_of_range() {
        let cfg = make_config(
            transient(),
            json!([boundary("A", 0.0), boundary("B", 1.0)]),
            json!([branch(
                "v1",
                "A",
                "B",
                json!({ "type": "valve", "area": 0.001, "cd": 0.6, "position": 1.5 })
            )]),
        );
        assert!(any(&validate(&cfg), "position"));
    }
}

mod real_fluid_validation {
    use super::*;

    fn real(fluid: Value, node_a: Value) -> Value {
        let mut cfg = make_config(
            steady(),
            json!([node_a, { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 101325, "temperature": 300 }]),
            json!([branch(
                "p1",
                "A",
                "B",
                json!({ "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 })
            )]),
        );
        cfg["fluid"] = fluid;
        cfg
    }

    fn a(extra: Value) -> Value {
        let mut n = json!({ "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 101325 });
        for (k, v) in extra.as_object().unwrap() {
            n[k] = v.clone();
        }
        n
    }

    #[test]
    fn requires_fluid_name_for_real_fluid() {
        let cfg = real(
            json!({ "model": "realFluid" }),
            a(json!({ "temperature": 300 })),
        );
        assert!(any(&validate(&cfg), "fluid.params.fluidName"));
    }

    #[test]
    fn rejects_unsupported_fluid_name() {
        let cfg = real(
            json!({ "model": "realFluid", "params": { "fluidName": "Unobtanium" } }),
            a(json!({ "temperature": 300 })),
        );
        assert!(
            validate(&cfg)
                .iter()
                .any(|e| e.contains("Unobtanium") && e.contains("not a CoolProp HEOS fluid"))
        );
    }

    #[test]
    fn rejects_an_unknown_property_backend_and_accepts_heos_and_tabular() {
        let cfg = real(
            json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen", "backend": "bogus" } }),
            a(json!({ "temperature": 300 })),
        );
        assert!(validate(&cfg).iter().any(|e| e.contains("params.backend")
            && e.contains("\"bogus\"")
            && e.contains("\"heos\"")
            && e.contains("\"tabular\"")));
        for backend in ["heos", "tabular"] {
            let cfg = real(
                json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen", "backend": backend } }),
                a(json!({ "temperature": 300 })),
            );
            assert_eq!(validate(&cfg), Vec::<String>::new(), "{backend}");
        }
    }

    #[test]
    fn allows_quality_only_init_for_real_fluid() {
        let cfg = real(
            json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } }),
            a(json!({ "quality": 0.5 })),
        );
        assert_eq!(validate(&cfg), Vec::<String>::new());
    }

    #[test]
    fn rejects_quality_temperature_together_for_real_fluid() {
        let cfg = real(
            json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } }),
            a(json!({ "temperature": 300, "quality": 0.5 })),
        );
        assert!(any(&validate(&cfg), "mutually exclusive"));
    }

    #[test]
    fn rejects_quality_on_legacy_fluid() {
        let cfg = real(
            json!({ "model": "incompressible", "preset": "water" }),
            a(json!({ "temperature": 300, "quality": 0.5 })),
        );
        assert!(any(
            &validate(&cfg),
            "quality is only supported for realFluid"
        ));
    }
}

mod closure_fluid_state_settings_validation {
    use super::*;

    /// A small transient line with an optional settings patch.
    fn with_settings(patch: Value) -> Value {
        let mut settings = json!({
            "mode": "transient", "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.8,
            "endTime": 1, "dt": 0.25,
        });
        for (k, v) in patch.as_object().unwrap() {
            settings[k] = v.clone();
        }
        make_config(
            settings,
            json!([
                boundary("f0", 0.0),
                { "id": "f1", "type": "internal", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300, "volume": 1e-3 },
                boundary("f2", 2.0),
            ]),
            json!([
                branch(
                    "p0",
                    "f0",
                    "f1",
                    json!({ "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 })
                ),
                branch(
                    "p1",
                    "f1",
                    "f2",
                    json!({ "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 })
                ),
            ]),
        )
    }

    #[test]
    fn accepts_the_documented_values() {
        assert_eq!(validate(&with_settings(json!({}))), Vec::<String>::new());
        assert_eq!(
            validate(&with_settings(
                json!({ "closureFluidState": "lagged", "maxOuterIterations": 1 })
            )),
            Vec::<String>::new()
        );
        assert_eq!(
            validate(&with_settings(
                json!({ "closureFluidState": "current", "maxOuterIterations": 50 })
            )),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rejects_an_unknown_closure_fluid_state_at_the_decode_boundary() {
        let err = decode_network_config(&with_settings(json!({ "closureFluidState": "explicit" })))
            .unwrap_err();
        assert!(err.path.starts_with("settings"), "{}", err.path);
    }

    #[test]
    fn rejects_max_outer_iterations_zero_in_validation_and_the_rest_at_decode() {
        let errs = validate(&with_settings(json!({ "maxOuterIterations": 0 })));
        assert!(any(&errs, "settings.maxOuterIterations"));
        for bad in [json!(-3), json!(2.5), json!("10")] {
            assert!(
                decode_network_config(&with_settings(json!({ "maxOuterIterations": bad })))
                    .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn checks_the_values_in_steady_mode_too() {
        let errs = validate(&with_settings(
            json!({ "mode": "steady", "maxOuterIterations": 0 }),
        ));
        assert!(any(&errs, "settings.maxOuterIterations"));
    }
}

/// Rust-side guard (not in the TypeScript): a fixed step count
/// `round(endTime / dt)` that is non-finite or above `MAX_TRANSIENT_STEPS`
/// is a validation error, not a failed allocation (review of PR #70, B2).
mod transient_step_count_validation {
    use super::*;
    use openflume_core::solver::types::SolverError;
    use openflume_core::transient::{
        MAX_TRANSIENT_STEPS, TransientOptions, TransientStepCountError, fixed_step_count,
        solve_transient,
    };

    fn fixed(dt: f64, end: f64) -> Value {
        with_volume(
            json!({ "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.9 }),
        )
    }

    fn with_volume(settings: Value) -> Value {
        make_config(
            settings,
            json!([
                { "id": "A", "type": "internal", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300, "volume": 0.1 },
                boundary("B", 1.0),
            ]),
            json!([branch(
                "o",
                "A",
                "B",
                json!({ "type": "orifice", "area": 0.001, "cd": 0.6 })
            )]),
        )
    }

    #[test]
    fn rejects_a_step_count_above_the_limit() {
        // The review's reproduction: 1e12 s / 1e-6 s = 1e18 steps.
        let errs = validate(&fixed(1e-6, 1e12));
        assert!(any(&errs, "more than the limit of 10000000"), "{errs:?}");
    }

    #[test]
    fn accepts_exactly_the_limit_and_rejects_one_more() {
        assert!(validate(&fixed(1.0, MAX_TRANSIENT_STEPS as f64)).is_empty());
        assert!(any(
            &validate(&fixed(1.0, MAX_TRANSIENT_STEPS as f64 + 1.0)),
            "more than the limit"
        ));
    }

    #[test]
    fn non_finite_and_overflowing_ratios_are_rejected() {
        assert_eq!(fixed_step_count(5.0, 0.01), Ok(500));
        // endTime / dt overflows f64 → +inf.
        assert!(matches!(
            fixed_step_count(1e300, 1e-300),
            Err(TransientStepCountError::NonFinite { .. })
        ));
        assert!(matches!(
            fixed_step_count(f64::NAN, 0.1),
            Err(TransientStepCountError::NonFinite { .. })
        ));
        assert!(matches!(
            fixed_step_count(1.0, f64::INFINITY),
            Err(TransientStepCountError::NonFinite { .. })
        ));
        // Finite but far beyond usize::MAX on any platform.
        assert!(matches!(
            fixed_step_count(1e30, 1.0),
            Err(TransientStepCountError::TooMany { .. })
        ));
    }

    #[test]
    fn adaptive_stepping_has_no_step_count_limit() {
        let cfg = with_volume(json!({
            "mode": "transient", "timeStepping": "adaptive", "endTime": 1e12,
            "adaptive": { "dtMin": 1e-9, "dtMax": 1.0, "relTol": 1e-3 },
            "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.9
        }));
        assert!(validate(&cfg).is_empty(), "{:?}", validate(&cfg));
    }

    #[test]
    fn the_solver_returns_a_typed_error_when_validation_is_bypassed() {
        // A transient model: solve_transient validates it and refuses it.
        let cfg = decode_network_config(&fixed(1e-6, 1e12)).unwrap();
        let err = solve_transient(&cfg, TransientOptions::default()).unwrap_err();
        assert!(
            matches!(&err, SolverError::InvalidModel { issues }
                if issues.iter().any(|i| i.to_string().contains("fixed time steps"))),
            "{err}"
        );
        // A steady model passes validation without the transient checks; run
        // with the transient solver (`solve --mode transient`), the step
        // count guard itself returns the typed error.
        let mut steady = fixed(1e-6, 1e12);
        steady["settings"]["mode"] = json!("steady");
        assert!(validate(&steady).is_empty(), "{:?}", validate(&steady));
        let cfg = decode_network_config(&steady).unwrap();
        let err = solve_transient(&cfg, TransientOptions::default()).unwrap_err();
        assert!(
            matches!(
                err,
                SolverError::TransientSteps(TransientStepCountError::TooMany { .. })
            ),
            "{err}"
        );
    }
}
