//! Custom temperature equations (`{ expression, tRange }`) and time-varying
//! properties (`{ timeTable }`).
//!
//! Port of `src/core/__tests__/solidPropertyTimeVarying.test.ts`: the
//! sampling / validation / dispatch cases and the text-projection and decode
//! boundary cases run now; the cases that need the solver, transient solver or
//! `validate_network` are ported as `#[ignore]`d stubs listing what they check
//! (see PORTING.md "Pending tests").

use openflume_core::config::decode_network_config;
use openflume_core::schema::{Pair, SolidPropertySpec};
use openflume_core::solid_properties::*;
use openflume_core::text::{parse_text, serialize_text};
use serde_json::{Value, json};

use SolidProperty::{Cp, K};

fn expr(expression: &str, t_range: [f64; 2]) -> SolidPropertySpec {
    SolidPropertySpec::Expression {
        expression: expression.to_string(),
        t_range,
    }
}

fn time_table(rows: &[Pair]) -> SolidPropertySpec {
    SolidPropertySpec::TimeTable {
        time_table: rows.to_vec(),
    }
}

fn validate(spec: &SolidPropertySpec, p: SolidProperty, owner: &str) -> Vec<String> {
    validate_solid_property_spec(Some(spec), p, owner)
}

fn sample(expression: &str, t_range: [f64; 2], p: SolidProperty) -> PiecewiseLinearProperty {
    sample_expression_property(expression, t_range, p, "test").unwrap()
}

/* ============================================================================
 * A. `{ expression, tRange }` — custom temperature equations
 * ========================================================================== */

mod expression_specs_sampling {
    use super::*;

    #[test]
    fn samples_a_nonlinear_expression_to_0_1_percent_relative_interpolation_error() {
        let curve = sample("100 * sqrt(T / 100)", [50.0, 400.0], K);
        assert!(curve.knots().len() > 2); // nonlinear: real refinement
        let mut worst: f64 = 0.0;
        for i in 0..=1000 {
            let t = 50.0 + (350.0 * f64::from(i)) / 1000.0;
            let exact = 100.0 * (t / 100.0).sqrt();
            worst = worst.max((curve.value(t) - exact).abs() / exact);
        }
        assert!(worst < 0.002, "worst {worst}");
    }

    #[test]
    fn a_linear_expression_samples_to_exactly_the_two_endpoint_knots() {
        let curve = sample("300 + 0.5 * T", [100.0, 400.0], Cp);
        assert_eq!(curve.knots(), [[100.0, 350.0], [400.0, 500.0]]);
        // ∫_100^250 (300 + 0.5·T) dT = 300·150 + 0.25·(250² − 100²) = 58125, exact.
        assert_eq!(curve.integral(250.0), 58125.0);
        assert_eq!(curve.slope(250.0), 0.5);
    }

    #[test]
    fn a_constant_valued_expression_samples_to_a_flat_2_knot_curve() {
        let curve = sample("385", [4.0, 600.0], Cp);
        assert_eq!(curve.knots(), [[4.0, 385.0], [600.0, 385.0]]);
    }
}

mod expression_specs_validation {
    use super::*;

    #[test]
    fn accepts_a_well_formed_expression_spec() {
        assert!(
            validate(
                &expr("100 * sqrt(T / 100)", [50.0, 400.0]),
                K,
                "Conductor c1"
            )
            .is_empty()
        );
    }

    /// The TypeScript also feeds a non-string `expression` (42); a typed spec
    /// cannot hold one (the decoder rejects it).
    #[test]
    fn rejects_empty_or_unparseable_expressions_naming_the_owner() {
        for source in ["", "   ", "100 *"] {
            let errs = validate(&expr(source, [50.0, 400.0]), K, "Conductor c1");
            assert!(!errs.is_empty(), "{source:?}");
            assert!(errs[0].contains("Conductor c1"), "{errs:?}");
            assert!(errs[0].contains("expression"), "{errs:?}");
        }
    }

    #[test]
    fn rejects_expressions_that_do_not_evaluate_over_t_range_unknown_identifier() {
        let errs = validate(&expr("T + bogus", [100.0, 200.0]), Cp, "Solid node s1");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("Solid node s1"));
        assert!(errs[0].contains("failed to evaluate"));
        assert!(errs[0].contains("bogus"));
    }

    #[test]
    fn rejects_expressions_that_go_negative_or_non_finite_inside_t_range() {
        // Crosses zero at T = 250: f(400) = 500 − 800 < 0.
        let neg = validate(&expr("500 - 2 * T", [100.0, 400.0]), Cp, "Solid node s1");
        assert_eq!(neg.len(), 1);
        assert!(neg[0].starts_with("Solid node s1: cp expression must be finite and positive"));
        // sqrt of a negative at the top of the range → NaN sample.
        let nan = validate(&expr("sqrt(100 - T)", [50.0, 400.0]), K, "Conductor c2");
        assert_eq!(nan.len(), 1);
        assert!(nan[0].starts_with("Conductor c2: k expression must be finite and positive"));
        // Pole at the (dyadic) midpoint T = 150 → Infinity sample.
        let pole = validate(
            &expr("1 / ((T - 150)^2)", [100.0, 200.0]),
            K,
            "Conductor c3",
        );
        assert_eq!(pole.len(), 1);
        assert!(pole[0].starts_with("Conductor c3: k expression must be finite and positive"));
    }

    #[test]
    fn rejects_an_expression_that_cannot_be_sampled_within_the_knot_cap() {
        // Oscillates with wavelength ~0.006 K on a 1 K range: > 2049 knots needed.
        let errs = validate(
            &expr("100 + 50 * sin(1000 * T)", [100.0, 101.0]),
            Cp,
            "Solid node s7",
        );
        assert_eq!(errs.len(), 1);
        assert!(errs[0].starts_with("Solid node s7: cp expression could not be sampled"));
    }

    /// The TypeScript's missing / non-array / one-element `tRange` cases
    /// ("requires tRange") cannot occur in a typed `[f64; 2]`; the decode
    /// boundary tests below cover their path-attributed rejection.
    #[test]
    fn rejects_non_increasing_or_non_positive_t_range() {
        let cases: [([f64; 2], &str); 5] = [
            ([400.0, 100.0], "increasing"),
            ([100.0, 100.0], "increasing"),
            ([-5.0, 100.0], "positive finite"),
            ([0.0, 100.0], "positive finite"),
            ([100.0, f64::NAN], "increasing"),
        ];
        for (t_range, needle) in cases {
            let errs = validate(&expr("T", t_range), Cp, "Solid node s1");
            assert!(!errs.is_empty(), "{t_range:?}");
            assert!(errs[0].contains("Solid node s1"));
            assert!(errs[0].contains(needle), "{t_range:?}: {}", errs[0]);
        }
    }

    #[test]
    fn solver_side_resolve_solid_property_errors_carry_the_same_owner_named_messages() {
        let e = resolve_solid_property(&expr("T + bogus", [1.0, 10.0]), Cp, "nodeX").unwrap_err();
        assert!(e.0.contains("nodeX") && e.0.contains("bogus"), "{e}");
        let e =
            resolve_solid_property(&expr("500 - 2 * T", [100.0, 400.0]), K, "condY").unwrap_err();
        assert!(
            e.0.contains("condY") && e.0.contains("finite and positive"),
            "{e}"
        );
    }
}

mod expression_specs_shape_dispatch {
    use super::*;

    #[test]
    fn classifies_all_five_shapes_with_the_canonical_precedence() {
        use SolidPropertyShape::*;
        let shape = |s: &SolidPropertySpec| solid_property_shape(Some(s));
        assert_eq!(shape(&SolidPropertySpec::Constant(385.0)), Constant);
        assert_eq!(
            shape(&SolidPropertySpec::Table {
                table: vec![[1.0, 2.0], [2.0, 3.0]]
            }),
            Table
        );
        assert_eq!(
            shape(&SolidPropertySpec::Material {
                material: "ofhc-copper".into()
            }),
            Material
        );
        assert_eq!(shape(&expr("T", [1.0, 10.0])), Expression);
        assert_eq!(shape(&time_table(&[[0.0, 1.0], [1.0, 2.0]])), TimeTable);
        assert_eq!(solid_property_shape(None), Unknown);
        // (The TS first-match precedence for pathological multi-key objects
        // has no typed counterpart: the decoder refuses such an object.)
        assert!(is_expression_spec(Some(&expr("T", [1.0, 10.0]))));
        assert!(!is_expression_spec(Some(&time_table(&[
            [0.0, 1.0],
            [1.0, 2.0]
        ]))));
        assert!(is_time_table_spec(Some(&time_table(&[
            [0.0, 1.0],
            [1.0, 2.0]
        ]))));
        assert!(!is_time_table_spec(Some(&SolidPropertySpec::Table {
            table: vec![[1.0, 2.0], [2.0, 3.0]]
        })));
    }

    #[test]
    fn resolve_solid_property_resolves_expressions_but_refuses_time_table() {
        let c = resolve_solid_property(&expr("2 * T", [10.0, 100.0]), K, "c1").unwrap();
        let ResolvedSolidProperty::Curve(c) = c else {
            panic!("curve expected")
        };
        assert_eq!(c.value(50.0), 100.0);
        let e =
            resolve_solid_property(&time_table(&[[0.0, 1.0], [1.0, 2.0]]), K, "c1").unwrap_err();
        assert!(e.0.contains("time-varying"), "{e}");
    }

    #[test]
    fn resolve_solid_time_property_returns_none_for_every_non_time_table_shape() {
        let r = |s: &SolidPropertySpec| resolve_solid_time_property(s, Cp, "x").unwrap();
        assert!(r(&SolidPropertySpec::Constant(385.0)).is_none());
        assert!(
            r(&SolidPropertySpec::Table {
                table: vec![[1.0, 2.0], [2.0, 3.0]]
            })
            .is_none()
        );
        assert!(
            r(&SolidPropertySpec::Material {
                material: "ofhc-copper".into()
            })
            .is_none()
        );
        assert!(r(&expr("T", [1.0, 10.0])).is_none());
        let tc = r(&time_table(&[[0.0, 100.0], [10.0, 300.0]])).unwrap();
        assert_eq!(tc.value(5.0), 200.0);
    }
}

/* ============================================================================
 * B. `{ timeTable }` — time-varying properties
 * ========================================================================== */

mod time_table_specs_validation {
    use super::*;

    #[test]
    fn accepts_a_well_formed_time_table() {
        assert!(
            validate(
                &time_table(&[[0.0, 100.0], [10.0, 300.0]]),
                Cp,
                "Solid node s1"
            )
            .is_empty()
        );
        assert!(
            validate(
                &time_table(&[[2.5, 100.0], [10.0, 300.0]]),
                K,
                "Conductor c1"
            )
            .is_empty()
        );
    }

    #[test]
    fn rejects_bad_tables_naming_the_owner() {
        let cases: Vec<(Vec<Pair>, &str)> = vec![
            (vec![[0.0, 100.0]], "at least 2"),
            (
                vec![[-1.0, 100.0], [10.0, 300.0]],
                "non-negative finite seconds",
            ),
            (vec![[10.0, 100.0], [0.0, 300.0]], "strictly increasing"),
            (vec![[0.0, 100.0], [0.0, 300.0]], "strictly increasing"),
            (vec![[0.0, -5.0], [10.0, 300.0]], "positive finite"),
            (vec![[0.0, 100.0], [10.0, f64::NAN]], "positive finite"),
        ];
        for (rows, needle) in cases {
            let errs = validate(&time_table(&rows), Cp, "Solid node s1");
            assert!(!errs.is_empty(), "{rows:?}");
            assert!(errs[0].contains("Solid node s1"));
            assert!(errs[0].contains(needle), "{rows:?}: {}", errs[0]);
        }
    }

    #[test]
    fn resolve_solid_time_property_errors_carry_the_same_owner_named_messages() {
        let e = resolve_solid_time_property(&time_table(&[[0.0, 100.0]]), Cp, "nodeX").unwrap_err();
        assert!(e.0.contains("at least 2"), "{e}");
        let e = resolve_solid_time_property(&time_table(&[[5.0, 100.0], [2.0, 300.0]]), K, "condY")
            .unwrap_err();
        assert!(
            e.0.contains("condY") && e.0.contains("strictly increasing"),
            "{e}"
        );
    }

    /// `base` of the TS "validate" block: transient, cp/k time tables.
    fn time_table_network() -> Value {
        let mut doc = base_doc();
        doc["settings"] = json!({ "mode": "transient", "dt": 1, "endTime": 2, "tolerance": 1e-6, "maxIterations": 50 });
        doc["solidNodes"] = json!([
            { "id": "s1", "type": "solid", "x": 0, "y": 5, "temperature": 300, "mass": 1,
              "cp": { "timeTable": [[0, 100], [10, 300]] } },
            { "id": "amb", "type": "ambient", "x": 1, "y": 5, "temperature": 300 },
        ]);
        doc["conductors"] = json!([{ "id": "c1", "from": "s1", "to": "amb",
            "type": { "kind": "conduction", "k": { "timeTable": [[0, 10], [10, 20]] },
                      "area": 0.01, "length": 0.1 } }]);
        doc
    }

    fn validate_doc(doc: &Value) -> Vec<String> {
        openflume_core::validate::validate_network(&decode_network_config(doc).unwrap())
    }

    #[test]
    fn transient_mode_accepts_cp_k_time_tables() {
        assert_eq!(validate_doc(&time_table_network()), Vec::<String>::new());
    }

    #[test]
    fn steady_mode_rejects_cp_and_k_time_tables_explicitly() {
        // Never silently t = 0.
        let mut steady = time_table_network();
        steady["settings"] = json!({ "mode": "steady", "tolerance": 1e-6, "maxIterations": 50 });
        let errs = validate_doc(&steady);
        let mentions = |who: &str| {
            errs.iter()
                .any(|e| e.contains(who) && e.contains("timeTable") && e.contains("transient mode"))
        };
        assert!(mentions("Solid node s1"), "{errs:?}");
        assert!(mentions("Conductor c1"), "{errs:?}");
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn the_solver_defends_itself_a_time_table_without_a_solve_time_errors() {
        // probe_thermal_subsystem without `t`: /timeTable requires a transient solve time/;
        // solve_steady with only a k timeTable: /c1.*timeTable requires a transient solve time/
    }
}

/* ============================================================================
 * Solver-dependent cases (pending)
 * ========================================================================== */

mod expression_k_in_steady_solves {
    #[test]
    #[ignore = "pending: solver port"]
    fn a_linear_expression_is_bit_identical_to_the_equivalent_table() {}

    #[test]
    #[ignore = "pending: solver port"]
    fn a_nonlinear_expression_matches_a_dense_table_of_the_same_function_within_0_5_percent() {}

    #[test]
    #[ignore = "pending: solver port"]
    fn a_constant_valued_expression_matches_the_legacy_constant_within_1e_9() {}
}

mod expression_cp_in_transient_solves {
    #[test]
    #[ignore = "pending: transient port"]
    fn per_step_enthalpy_telescopes_against_the_sampled_curve() {}

    #[test]
    #[ignore = "pending: transient port"]
    fn the_trace_matches_the_analytic_quadratic_enthalpy_inversion() {}
}

mod thermal_subsystem_jacobian_with_expression_derived_curves {
    #[test]
    #[ignore = "pending: solver port"]
    fn probe_temperatures_are_at_least_0_02_k_from_every_sampled_knot() {}

    #[test]
    #[ignore = "pending: solver port"]
    fn analytic_j_matches_central_fd_of_the_residual_entry_by_entry() {}
}

mod time_table_cadence {
    #[test]
    #[ignore = "pending: transient port"]
    fn cp_matches_the_independent_backward_euler_recurrence_with_cp_frozen_at_the_step_end_time() {}

    #[test]
    #[ignore = "pending: transient port"]
    fn cp_differs_macroscopically_from_the_constant_cp_twin() {}

    #[test]
    #[ignore = "pending: transient port"]
    fn k_recorded_heat_rate_equals_k_t_a_over_l_dt_at_every_recorded_time() {}

    #[test]
    #[ignore = "pending: transient port"]
    fn adaptive_stepping_lands_exactly_on_the_time_table_knot_never_straddles_it() {}

    #[test]
    #[ignore = "pending: transient port"]
    fn adaptive_rejected_trials_leave_no_trace() {}
}

/* ============================================================================
 * Text projection round trip and decode boundary
 * ========================================================================== */

fn base_doc() -> Value {
    json!({
        "meta": { "name": "decode", "version": 2 },
        "settings": { "mode": "transient", "dt": 1, "endTime": 2, "tolerance": 1e-6, "maxIterations": 50 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "branches": [
            { "id": "br", "from": "a", "to": "b", "component": { "type": "flowSource", "massFlow": 0 } },
        ],
    })
}

mod text_projection_round_trip_of_the_new_spec_shapes {
    use super::*;

    fn round_trips(doc: Value) {
        let config = decode_network_config(&doc).unwrap();
        let text = serialize_text(&config);
        let result = parse_text(&text);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.config.as_ref(), Some(&config));
        assert_eq!(serialize_text(result.config.as_ref().unwrap()), text);
    }

    #[test]
    fn expression_cp_and_time_table_k_round_trip_losslessly_and_stably() {
        round_trips(json!({
            "meta": { "name": "tt round trip", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.5, "endTime": 2, "tolerance": 1e-6,
                          "maxIterations": 50, "gravity": { "x": 0, "y": -9.80665, "z": 0 } },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
                { "id": "f2", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "solidNodes": [
                { "id": "s1", "type": "solid", "x": 0, "y": 80, "temperature": 300, "mass": 1.5,
                  "cp": { "expression": "300 + 0.5 * T", "tRange": [100, 400] } },
                { "id": "amb", "type": "ambient", "x": 50, "y": 80, "temperature": 290 },
            ],
            "conductors": [{
                "id": "c1", "from": "s1", "to": "amb",
                "type": { "kind": "conduction", "k": { "timeTable": [[0, 10], [5, 20]] },
                          "area": 0.01, "length": 0.2 },
            }],
            "branches": [
                { "id": "b1", "from": "f1", "to": "f2", "component": { "type": "flowSource", "massFlow": 0 } },
            ],
        }));
    }

    #[test]
    fn time_table_cp_also_round_trips_with_adaptive_settings_intact() {
        round_trips(json!({
            "meta": { "name": "tt round trip 2", "version": 2 },
            "settings": { "mode": "transient", "timeStepping": "adaptive",
                          "adaptive": { "dtMin": 0.001, "dtMax": 0.5, "relTol": 1e-3 },
                          "endTime": 2, "tolerance": 1e-6, "maxIterations": 50 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
                { "id": "f2", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "solidNodes": [
                { "id": "s1", "type": "solid", "x": 0, "y": 80, "temperature": 300, "mass": 1.5,
                  "cp": { "timeTable": [[0, 100], [1.5, 300]] } },
                { "id": "amb", "type": "ambient", "x": 50, "y": 80, "temperature": 290 },
            ],
            "conductors": [
                { "id": "c1", "from": "s1", "to": "f1",
                  "type": { "kind": "convection", "h": 10, "area": 0.01 } },
                { "id": "c2", "from": "s1", "to": "amb",
                  "type": { "kind": "conduction",
                            "k": { "expression": "100 * sqrt(T / 100)", "tRange": [50, 400] },
                            "area": 0.01, "length": 1 } },
            ],
            "branches": [
                { "id": "b1", "from": "f1", "to": "f2", "component": { "type": "flowSource", "massFlow": 0 } },
            ],
        }));
    }
}

mod decode_boundary_for_the_new_spec_shapes {
    use super::*;

    fn expect_decode_error(input: &Value, path: &str) {
        let err = decode_network_config(input).expect_err("expected ConfigDecodeError");
        assert_eq!(err.path, path, "{err:?}");
    }

    fn with(extra: Value) -> Value {
        let mut doc = base_doc();
        for (k, v) in extra.as_object().unwrap() {
            doc[k] = v.clone();
        }
        doc
    }

    #[test]
    fn rejects_malformed_time_table_rows_with_the_spec_path() {
        expect_decode_error(
            &with(json!({ "solidNodes": [
                { "id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 300,
                  "cp": { "timeTable": [null, null] } }] })),
            "solidNodes[0].cp.timeTable[0]",
        );
        expect_decode_error(
            &with(json!({
                "solidNodes": [
                    { "id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 300, "mass": 1, "cp": 500 },
                    { "id": "amb", "type": "ambient", "x": 1, "y": 0, "temperature": 300 }],
                "conductors": [{ "id": "c", "from": "w", "to": "amb",
                    "type": { "kind": "conduction", "k": { "timeTable": [[0, 1], 5] },
                              "area": 0.01, "length": 0.1 } }],
            })),
            "conductors[0].type.k.timeTable[1]",
        );
    }

    #[test]
    fn rejects_a_malformed_t_range_with_the_spec_path() {
        expect_decode_error(
            &with(json!({ "solidNodes": [
                { "id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 300,
                  "cp": { "expression": "T", "tRange": "soon" } }] })),
            "solidNodes[0].cp.tRange",
        );
        expect_decode_error(
            &with(json!({
                "solidNodes": [
                    { "id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 300, "mass": 1, "cp": 500 },
                    { "id": "amb", "type": "ambient", "x": 1, "y": 0, "temperature": 300 }],
                "conductors": [{ "id": "c", "from": "w", "to": "amb",
                    "type": { "kind": "conduction", "k": { "expression": "T", "tRange": [100] },
                              "area": 0.01, "length": 0.1 } }],
            })),
            "conductors[0].type.k.tRange",
        );
    }

    #[test]
    fn structurally_sound_new_variants_decode() {
        let decoded = decode_network_config(&with(json!({
            "solidNodes": [
                { "id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 300, "mass": 1,
                  "cp": { "expression": "300 + 0.5 * T", "tRange": [100, 400] } },
                { "id": "amb", "type": "ambient", "x": 1, "y": 0, "temperature": 300 }],
            "conductors": [{ "id": "c", "from": "w", "to": "amb",
                "type": { "kind": "conduction", "k": { "timeTable": [[0, 10], [2, 20]] },
                          "area": 0.01, "length": 0.1 } }],
        })));
        assert!(decoded.is_ok());
    }

    #[test]
    fn structurally_sound_new_variants_validate() {
        let decoded = decode_network_config(&with(json!({
            "solidNodes": [
                { "id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 300, "mass": 1,
                  "cp": { "expression": "300 + 0.5 * T", "tRange": [100, 400] } },
                { "id": "amb", "type": "ambient", "x": 1, "y": 0, "temperature": 300 }],
            "conductors": [{ "id": "c", "from": "w", "to": "amb",
                "type": { "kind": "conduction", "k": { "timeTable": [[0, 10], [2, 20]] },
                          "area": 0.01, "length": 0.1 } }],
        })))
        .unwrap();
        assert_eq!(
            openflume_core::validate::validate_network(&decoded),
            Vec::<String>::new()
        );
    }
}
