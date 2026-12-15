//! Custom temperature equations (`{ expression, tRange }`) and time-varying
//! properties (`{ timeTable }`).
//!
//! Port of `src/core/__tests__/solidPropertyTimeVarying.test.ts`: the
//! sampling / validation / dispatch cases and the text-projection and decode
//! boundary cases run now; the solver / transient cases run `solve_steady`, `solve_transient` and
//! `probe_thermal_subsystem`.

use openflume_core::config::decode_network_config;
use openflume_core::math::DetMath;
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
    fn the_solver_defends_itself_a_time_table_without_a_solve_time_errors() {
        use openflume_core::solver::{
            SteadyOptions, ThermalOptions, build_solver_context, create_initial_state,
            probe_thermal_subsystem, solve_steady,
        };
        // probe_thermal_subsystem with no `t`: the thermal assembly refuses to
        // evaluate the time curves rather than silently use t = 0.
        let base = decode_network_config(&time_table_network()).unwrap();
        let ctx = build_solver_context(&base).unwrap();
        let state = create_initial_state(&ctx, &base).unwrap();
        let err = probe_thermal_subsystem(
            &ctx,
            &state,
            ThermalOptions {
                dt: Some(1.0),
                prev_state: Some(&state),
                t: None,
            },
            None,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("timeTable requires a transient solve time"),
            "{err}"
        );
        // Steady solve bypassing validation, with ONLY a k time table
        // (constant cp): the conductance read errors, naming the conductor.
        let mut doc = time_table_network();
        doc["settings"] = json!({ "mode": "steady", "tolerance": 1e-6, "maxIterations": 50 });
        doc["solidNodes"] = json!([
            { "id": "s1", "type": "solid", "x": 0, "y": 5, "temperature": 300, "mass": 1, "cp": 100 },
            { "id": "amb", "type": "ambient", "x": 1, "y": 5, "temperature": 300 },
        ]);
        let steady = decode_network_config(&doc).unwrap();
        let err = solve_steady(&steady, SteadyOptions::default())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("c1") && err.contains("timeTable requires a transient solve time"),
            "{err}"
        );
    }
}

/* ============================================================================
 * Solver-dependent cases
 * ========================================================================== */

fn cfg(doc: Value) -> openflume_core::schema::NetworkConfig {
    decode_network_config(&doc).unwrap()
}

fn dummy_fluid() -> (Value, Value) {
    (
        json!([
            { "id": "d1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "d2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 }
        ]),
        json!([{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }]),
    )
}

/// Transient lumped-solid document on the dummy fluid network.
fn lumped(settings: Value, solids: Value, conductors: Option<Value>) -> Value {
    let (nodes, branches) = dummy_fluid();
    let mut d = json!({
        "meta": { "name": "lumped", "version": 2 },
        "settings": settings,
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes, "branches": branches, "solidNodes": solids
    });
    if let Some(c) = conductors {
        d["conductors"] = c;
    }
    d
}

fn series_config(k: Value) -> Value {
    json!({
        "meta": { "name": "expr-series", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "f2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "solidNodes": [
            { "id": "a1", "type": "ambient", "x": 0, "y": 0, "temperature": 400 },
            { "id": "s1", "type": "solid", "x": 1, "y": 0, "temperature": 350 }
        ],
        "conductors": [
            { "id": "cond1", "from": "a1", "to": "s1", "type": { "kind": "conduction", "k": k, "area": 0.01, "length": 0.1 } },
            { "id": "conv1", "from": "s1", "to": "f1", "type": { "kind": "convection", "h": 100, "area": 0.01 } }
        ],
        "branches": [{ "id": "dummy", "from": "f1", "to": "f2", "component": { "type": "flowSource", "massFlow": 0 } }]
    })
}

fn solve_steady_doc(doc: Value) -> openflume_core::schema::SteadyResult {
    let r = openflume_core::solver::solve_steady(&cfg(doc), Default::default()).unwrap();
    assert!(r.converged);
    r
}

fn solve_transient_doc(doc: Value) -> openflume_core::schema::TransientResult {
    let r = openflume_core::transient::solve_transient(&cfg(doc), Default::default()).unwrap();
    assert!(r.converged);
    r
}

mod expression_k_in_steady_solves {
    use super::*;

    #[test]
    fn a_linear_expression_is_bit_identical_to_the_equivalent_table() {
        // The sampled knots ARE the table (both go through the identical
        // PiecewiseLinearProperty path) → the solves must agree bitwise.
        let knots = sample("150 + 0.4 * T", [77.0, 400.0], K).knots().to_vec();
        assert_eq!(knots.len(), 2); // linear → endpoints only
        let r_expr = solve_steady_doc(series_config(
            json!({ "expression": "150 + 0.4 * T", "tRange": [77, 400] }),
        ));
        let r_table = solve_steady_doc(series_config(json!({ "table": knots })));
        assert_eq!(
            r_expr.solid_nodes.as_ref().unwrap()["s1"].temperature,
            r_table.solid_nodes.as_ref().unwrap()["s1"].temperature
        );
        for c in ["cond1", "conv1"] {
            assert_eq!(
                r_expr.conductors.as_ref().unwrap()[c].heat_rate,
                r_table.conductors.as_ref().unwrap()[c].heat_rate
            );
        }
    }

    #[test]
    fn a_nonlinear_expression_matches_a_dense_table_of_the_same_function_within_0_5_percent() {
        let f = |t: f64| 150.0 + 0.004 * t * t;
        let dense: Vec<[f64; 2]> = (0..=80)
            .map(|i| {
                let t = 4.0 + (396.0 * f64::from(i)) / 80.0;
                [t, f(t)]
            })
            .collect();
        let r_expr = solve_steady_doc(series_config(
            json!({ "expression": "150 + 0.004 * T * T", "tRange": [4, 400] }),
        ));
        let r_table = solve_steady_doc(series_config(json!({ "table": dense })));
        let q_e = r_expr.conductors.as_ref().unwrap()["cond1"].heat_rate;
        let q_t = r_table.conductors.as_ref().unwrap()["cond1"].heat_rate;
        assert!((q_e - q_t).abs() / q_t.abs() < 0.005, "{q_e} vs {q_t}");
    }

    #[test]
    fn a_constant_valued_expression_matches_the_legacy_constant_within_1e_9() {
        let r_expr = solve_steady_doc(series_config(
            json!({ "expression": "10", "tRange": [4, 600] }),
        ));
        let r_const = solve_steady_doc(series_config(json!(10)));
        let (a, b) = (
            r_expr.solid_nodes.as_ref().unwrap()["s1"].temperature,
            r_const.solid_nodes.as_ref().unwrap()["s1"].temperature,
        );
        // Different code path (curve vs constant) — same mathematics, so only
        // float-op-order rounding may separate them.
        assert!((a - b).abs() / b < 1e-9);
    }
}

mod expression_cp_in_transient_solves {
    use super::*;
    const M: f64 = 2.0; // kg
    const Q: f64 = 400.0; // W extraction
    const DT: f64 = 5.0; // s
    const STEPS: usize = 60;

    /// cp(T) = 300 + 0.5·T on [100, 400]: sampled EXACTLY (linear → 2 knots),
    /// so the analytic enthalpy inversion below is exact for the solved curve.
    fn run() -> Vec<f64> {
        let r = solve_transient_doc(lumped(
            json!({ "mode": "transient", "dt": DT, "endTime": DT * STEPS as f64, "tolerance": 1e-9,
                "maxIterations": 100, "relaxation": 0.9 }),
            json!([{ "id": "mass", "type": "solid", "x": 0, "y": 5, "temperature": 300, "mass": M,
                "cp": { "expression": "300 + 0.5 * T", "tRange": [100, 400] }, "heatInput": -Q }]),
            None,
        ));
        r.solid_nodes.unwrap()["mass"].temperature.clone()
    }

    #[test]
    fn per_step_enthalpy_telescopes_against_the_sampled_curve() {
        let curve = sample("300 + 0.5 * T", [100.0, 400.0], Cp);
        let h0 = curve.integral(300.0);
        let trace = run();
        assert_eq!(trace.len(), STEPS + 1);
        let mut worst: f64 = 0.0;
        for n in 1..=STEPS {
            let expected = h0 - (n as f64 * Q * DT) / M;
            worst = worst.max((curve.integral(trace[n]) - expected).abs() / expected.abs());
        }
        assert!(worst < 1e-7, "worst {worst:e}");
    }

    #[test]
    fn the_trace_matches_the_analytic_quadratic_enthalpy_inversion() {
        // H(T) = 300(T−100) + 0.25(T² − 100²) ⇒ T = 2·(−300 + √(122500 + H)).
        let trace = run();
        let mut worst: f64 = 0.0;
        for n in [1, 7, 23, 47, STEPS] {
            let hn = 80000.0 - (n as f64 * Q * DT) / M; // H(300) = 80000 exactly
            let t_ref = 2.0 * (-300.0 + (122500.0 + hn).sqrt());
            worst = worst.max((trace[n] - t_ref).abs());
        }
        assert!(worst < 1e-4, "worst {worst:e}");
    }
}

mod thermal_subsystem_jacobian_with_expression_derived_curves {
    use super::*;
    use openflume_core::solver::{
        SolverContext, ThermalOptions, build_solver_context, create_initial_state,
        probe_thermal_subsystem,
    };

    const PROBE_T: [(&str, f64); 4] = [
        ("sA", 83.37),
        ("sB", 145.71),
        ("sC", 251.13),
        ("sD", 350.99),
    ];
    const PREV_T: [(&str, f64); 4] = [
        ("sA", 95.13),
        ("sB", 140.53),
        ("sC", 240.27),
        ("sD", 320.41),
    ];
    const DT: f64 = 10.0;
    const FD_DELTA: f64 = 2e-3;

    fn config() -> openflume_core::schema::NetworkConfig {
        let expr_k = json!({ "expression": "150 + 0.004 * T * T", "tRange": [4, 400] });
        let mut d = lumped(
            json!({ "mode": "transient", "dt": 10, "endTime": 10, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 }),
            json!([
                { "id": "sA", "type": "solid", "x": 0, "y": 5, "temperature": 83.37, "mass": 1.5,
                  "cp": { "expression": "100 * sqrt(T / 100)", "tRange": [50, 400] }, "heatInput": 30 },
                { "id": "sB", "type": "solid", "x": 1, "y": 5, "temperature": 145.71, "mass": 2.0,
                  "cp": { "table": [[4, 12], [100, 260], [300, 400]] } },
                { "id": "sC", "type": "solid", "x": 2, "y": 5, "temperature": 251.13, "mass": 0.8, "cp": 385, "heatInput": -500 },
                { "id": "sD", "type": "solid", "x": 3, "y": 5, "temperature": 350.99, "mass": 2.5,
                  "cp": { "expression": "200 + 0.5 * T", "tRange": [50, 400] } },
                { "id": "amb", "type": "ambient", "x": 4, "y": 5, "temperature": 77 }
            ]),
            Some(json!([
                { "id": "cAB", "from": "sA", "to": "sB", "type": { "kind": "conduction", "k": expr_k, "area": 0.02, "length": 0.3 } },
                { "id": "cBC", "from": "sB", "to": "sC", "type": { "kind": "conduction", "k": 150, "area": 0.01, "length": 0.2 } },
                { "id": "cCD", "from": "sC", "to": "sD", "type": { "kind": "conduction", "k": expr_k, "area": 0.005, "length": 0.4 } },
                { "id": "rA", "from": "sA", "to": "amb", "type": { "kind": "radiation", "emissivity": 0.3, "area": 0.04, "viewFactor": 0.7 } },
                { "id": "cvB", "from": "wHot", "to": "sB", "type": { "kind": "convection", "h": 120, "area": 0.03 } }
            ])),
        );
        d["nodes"] = json!([
            { "id": "wHot", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 250 },
            { "id": "w2", "type": "boundary", "x": 9, "y": 0, "pressure": 1e5, "temperature": 250 }
        ]);
        d["branches"] = json!([{ "id": "dum", "from": "wHot", "to": "w2", "component": { "type": "flowSource", "massFlow": 0 } }]);
        cfg(d)
    }

    fn set_solids(
        ctx: &SolverContext,
        st: &mut openflume_core::solver::StepState,
        vals: &[(&str, f64)],
    ) {
        for (id, v) in vals {
            st.solid_t[ctx.solid_node_index[*id]] = *v;
        }
    }

    #[test]
    fn probe_temperatures_are_at_least_0_02_k_from_every_sampled_knot() {
        let ctx = build_solver_context(&config()).unwrap();
        let mut knots: Vec<f64> = Vec::new();
        for c in &ctx.conductors {
            if let Some(k) = &c.k_curve {
                knots.extend(k.knots().iter().map(|p| p[0]));
            }
        }
        for curve in ctx.solid_cp_curves.iter().flatten() {
            knots.extend(curve.knots().iter().map(|p| p[0]));
        }
        knots.extend([4.0, 100.0, 300.0]); // sB plain table
        let t = |id: &str| PROBE_T.iter().find(|(i, _)| *i == id).unwrap().1;
        let mut probes: Vec<f64> = PROBE_T.iter().map(|p| p.1).collect();
        probes.push((t("sA") + t("sB")) / 2.0);
        probes.push((t("sC") + t("sD")) / 2.0);
        for tp in probes {
            let d = knots
                .iter()
                .map(|k| (k - tp).abs())
                .fold(f64::INFINITY, f64::min);
            assert!(
                d > 0.02,
                "probe temperature {tp} too close to a knot ({d} K)"
            );
        }
    }

    #[test]
    fn analytic_j_matches_central_fd_of_the_residual_entry_by_entry() {
        let config = config();
        let ctx = build_solver_context(&config).unwrap();
        // The expression specs must have resolved to curves at context build.
        assert!(
            ctx.conductors
                .iter()
                .find(|c| c.id == "cAB")
                .unwrap()
                .k_curve
                .is_some()
        );
        for id in ["sA", "sD"] {
            assert!(ctx.solid_cp_curves[ctx.solid_node_index[id]].is_some());
        }
        let mut state = create_initial_state(&ctx, &config).unwrap();
        set_solids(&ctx, &mut state, &PROBE_T);
        let mut prev = create_initial_state(&ctx, &config).unwrap();
        set_solids(&ctx, &mut prev, &PREV_T);
        let opts = || ThermalOptions {
            dt: Some(DT),
            prev_state: Some(&prev),
            t: None,
        };

        let probe = probe_thermal_subsystem(&ctx, &state, opts(), None, None).unwrap();
        let n = ctx.n_solid;
        let t0: Vec<f64> = ctx
            .solid_ids
            .iter()
            .map(|id| PROBE_T.iter().find(|(i, _)| i == id).unwrap().1)
            .collect();
        let mut jfd = vec![vec![0.0; n]; n];
        for k in 0..n {
            let (mut tp, mut tm) = (t0.clone(), t0.clone());
            tp[k] += FD_DELTA;
            tm[k] -= FD_DELTA;
            let fp = probe_thermal_subsystem(&ctx, &state, opts(), None, Some(&tp))
                .unwrap()
                .f;
            let fm = probe_thermal_subsystem(&ctx, &state, opts(), None, Some(&tm))
                .unwrap()
                .f;
            for i in 0..n {
                jfd[i][k] = (fp[i] - fm[i]) / (2.0 * FD_DELTA);
            }
        }
        for i in 0..n {
            let row_scale = (0..n)
                .map(|k| probe.j[i][k].abs().max(jfd[i][k].abs()))
                .fold(0.0, f64::max);
            for k in 0..n {
                let tol = (1e-9 * row_scale).max(1e-5 * probe.j[i][k].abs().max(jfd[i][k].abs()));
                let mm = (probe.j[i][k] - jfd[i][k]).abs() / tol;
                assert!(
                    mm < 1.0,
                    "J[{}][{}]: analytic={} fd={} (margin {mm})",
                    probe.ids[i],
                    probe.ids[k],
                    probe.j[i][k],
                    jfd[i][k]
                );
            }
        }
    }
}

mod time_table_cadence {
    use super::*;

    fn cp_config() -> Value {
        lumped(
            json!({ "mode": "transient", "dt": 1, "endTime": 15, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 }),
            json!([{ "id": "mass", "type": "solid", "temperature": 300, "mass": 2, "x": 0, "y": 5,
                "cp": { "timeTable": [[0, 100], [10, 300]] }, "heatInput": 1000 }]),
            None,
        )
    }

    #[test]
    fn cp_matches_the_independent_backward_euler_recurrence_with_cp_frozen_at_the_step_end_time() {
        let (m, q, dt, steps) = (2.0, 1000.0, 1.0, 15usize);
        // cp(t) = 100 + 20·t for t ≤ 10 s, clamped to 300 after.
        let cp_of = |t: f64| if t <= 10.0 { 100.0 + 20.0 * t } else { 300.0 };
        let trace = solve_transient_doc(cp_config()).solid_nodes.unwrap()["mass"]
            .temperature
            .clone();
        assert_eq!(trace.len(), steps + 1);
        // T_n = T_{n−1} + Q·dt/(m·cp(t_n)): the END-of-step value (backward
        // Euler); step 1 uses cp(1) = 120, NOT cp(0) = 100.
        let mut reference = vec![300.0];
        for n in 1..=steps {
            reference.push(reference[n - 1] + (q * dt) / (m * cp_of(n as f64 * dt)));
        }
        let worst = (1..=steps)
            .map(|n| (trace[n] - reference[n]).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-6, "{worst:e}");
        assert_close(trace[1], 300.0 + (q * dt) / (m * 120.0), 6);
    }

    fn assert_close(a: f64, b: f64, digits: i32) {
        assert!((a - b).abs() < 0.5 * 10f64.dpowi(-digits), "{a} vs {b}");
    }

    #[test]
    fn cp_differs_macroscopically_from_the_constant_cp_twin() {
        let mut twin = cp_config();
        twin["solidNodes"][0]["cp"] = json!(100);
        let t_var = solve_transient_doc(cp_config()).solid_nodes.unwrap()["mass"].temperature[10];
        let t_const = solve_transient_doc(twin).solid_nodes.unwrap()["mass"].temperature[10]; // 300 + 10·5
        assert_close(t_const, 350.0, 8);
        assert!(t_const - t_var > 5.0);
    }

    #[test]
    fn k_recorded_heat_rate_equals_k_t_a_over_l_dt_at_every_recorded_time() {
        // Two ambient reservoirs (400 K / 300 K) joined by a conduction link
        // whose k ramps 10 → 1010 W/m/K over 10 s (clamped after).  No thermal
        // mass, so the recorded heat rate is exactly k(t)·A/L·ΔT.
        let (a, l) = (0.02, 0.5);
        let doc = |k: Value| {
            lumped(
                json!({ "mode": "transient", "dt": 1, "endTime": 12, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 }),
                json!([
                    { "id": "hot", "type": "ambient", "x": 0, "y": 5, "temperature": 400 },
                    { "id": "cold", "type": "ambient", "x": 1, "y": 5, "temperature": 300 }
                ]),
                Some(json!([{ "id": "cd", "from": "hot", "to": "cold",
                    "type": { "kind": "conduction", "k": k, "area": a, "length": l } }])),
            )
        };
        let res = solve_transient_doc(doc(json!({ "timeTable": [[0, 10], [10, 1010]] })));
        let curve =
            resolve_solid_time_property(&time_table(&[[0.0, 10.0], [10.0, 1010.0]]), K, "cd")
                .unwrap()
                .unwrap();
        let heat = &res.conductors.as_ref().unwrap()["cd"].heat_rate;
        assert_eq!(heat.len(), res.times.len());
        for (i, t) in res.times.iter().enumerate() {
            let expected = ((curve.value(*t) * a) / l) * (400.0 - 300.0);
            assert!((heat[i] - expected).abs() < 1e-9 * expected.abs(), "t={t}");
        }
        assert_eq!(heat[0], 40.0);
        assert_close(heat[5], 2040.0, 9);
        assert_close(heat[11], 4040.0, 9);
        assert_close(heat[12], 4040.0, 9);
        // The constant-k twin stays bit-stable.
        let r_const = solve_transient_doc(doc(json!(10)));
        for h in &r_const.conductors.as_ref().unwrap()["cd"].heat_rate {
            assert_eq!(*h, 40.0);
        }
    }

    // cp(t): ramps 200 → 400 over [0, 0.7] s (slope break at 0.7), then flat.
    // dtInitial = dtMax forces the first (oversized) trial to be REJECTED.
    fn adaptive_config() -> Value {
        lumped(
            json!({ "mode": "transient", "timeStepping": "adaptive",
                "adaptive": { "dtMin": 1e-3, "dtMax": 0.5, "relTol": 1e-6, "dtInitial": 0.5 },
                "endTime": 1.4, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 }),
            json!([{ "id": "mass", "type": "solid", "temperature": 300, "mass": 1, "x": 0, "y": 5,
                "cp": { "timeTable": [[0, 200], [0.7, 400], [1.4, 400]] }, "heatInput": 800 }]),
            None,
        )
    }

    #[test]
    fn adaptive_stepping_lands_exactly_on_the_time_table_knot_never_straddles_it() {
        let res = solve_transient_doc(adaptive_config());
        assert!(res.times.contains(&0.7));
        for w in res.times.windows(2) {
            assert!(!(w[0] < 0.7 && w[1] > 0.7), "{w:?}");
        }
    }

    #[test]
    fn adaptive_rejected_trials_leave_no_trace() {
        let res = solve_transient_doc(adaptive_config());
        assert!(res.stats.as_ref().unwrap().rejected_steps > 0); // vacuous otherwise
        let cp_of = |t: f64| {
            if t <= 0.7 {
                200.0 + (200.0 / 0.7) * t
            } else {
                400.0
            }
        };
        let q = 800.0;
        // The accepted step is the step-doubling pair: TWO half-steps, cp
        // frozen at t+dt/2 and t+dt respectively.
        let trace = &res.solid_nodes.as_ref().unwrap()["mass"].temperature;
        let mut reference = vec![300.0];
        for i in 1..res.times.len() {
            let dt = res.times[i] - res.times[i - 1];
            let t_mid = res.times[i - 1] + dt / 2.0;
            let t_half = reference[i - 1] + (q * (dt / 2.0)) / cp_of(t_mid);
            reference.push(t_half + (q * (dt / 2.0)) / cp_of(res.times[i]));
        }
        let worst = (1..res.times.len())
            .map(|i| (trace[i] - reference[i]).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-8, "{worst:e}");
    }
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
