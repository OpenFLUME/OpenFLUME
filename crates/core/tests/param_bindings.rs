//! Static model formula bindings (`param_bindings`): formula objects
//! `{ expr }` at the allowlisted geometry-like fields, resolved ONCE at
//! validation/solve entry against the static model scope.
//!
//! Port of `src/core/__tests__/paramBindings.test.ts`. Configs are built as
//! JSON and decoded, exactly as a file would be. Solver-dependent cases run
//! `solve_steady` / `solve_transient`.

use openflume_core::config::{ConfigDecodeError, decode_network_config};
use openflume_core::math::DetMath;
use openflume_core::param_bindings::{
    BindingError, evaluate_static_expression, is_parameter_expression, preview_network_parameters,
    resolve_network_parameters, resolve_network_parameters_or_err,
    resolve_network_parameters_typed,
};
use openflume_core::schema::{
    BranchComponent, ConductionK, ConductorType, NetworkConfig, OptParamExt, Param,
    SolidPropertySpec,
};
use serde_json::{Value, json};

/* ------------------------------------------------------------------ */
/* Fixtures                                                            */
/* ------------------------------------------------------------------ */

/// Minimal steady network: boundary a —pipe seg1— boundary b.
fn steady_base_json() -> Value {
    json!({
        "meta": { "name": "bindings", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "branches": [
            { "id": "seg1", "from": "a", "to": "b",
              "component": { "type": "pipe", "length": 2, "diameter": 0.05, "roughness": 1e-5 } },
        ],
    })
}

/// Steady network with an internal node, a heated pipe, and conductors.
fn thermal_base_json() -> Value {
    json!({
        "meta": { "name": "bindings-thermal", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "n1", "type": "internal", "x": 1, "y": 0, "volume": 1e-3 },
            { "id": "b", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 1, "y": 1, "temperature": 350, "mass": 2, "cp": 385 },
            { "id": "amb", "type": "ambient", "x": 0, "y": 1, "temperature": 290 },
        ],
        "conductors": [
            { "id": "c1", "from": "wall", "to": "amb",
              "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } },
        ],
        "branches": [
            { "id": "seg1", "from": "a", "to": "n1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 } },
            { "id": "seg2", "from": "n1", "to": "b",
              "component": { "type": "heatedPipe", "length": 1, "diameter": 0.05, "roughness": 1e-5,
                             "ua": 40, "wallTemperature": 350 } },
        ],
    })
}

const PIPE_D: f64 = 0.05;
fn pipe_area() -> f64 {
    (std::f64::consts::PI * PIPE_D * PIPE_D) / 4.0
}

fn cfg(v: &Value) -> NetworkConfig {
    decode_network_config(v).expect("fixture decodes")
}

fn branch_mut<'a>(config: &'a mut Value, id: &str) -> &'a mut Value {
    config["branches"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|b| b["id"] == id)
        .unwrap()
}

/// Bind `volume` of fluid node `id` to `expr`.
fn bind_node(config: &mut Value, id: &str, expr: &str) {
    let node = config["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["id"] == id)
        .unwrap();
    node["volume"] = json!({ "expr": expr });
}

fn bind_component(config: &mut Value, id: &str, field: &str, expr: &str) {
    branch_mut(config, id)["component"][field] = json!({ "expr": expr });
}

fn bind_conductor(config: &mut Value, id: &str, field: &str, expr: &str) {
    let c = config["conductors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap();
    c["type"][field] = json!({ "expr": expr });
}

fn first_error(config: &Value) -> String {
    let errors = resolve_network_parameters(&cfg(config)).expect_err("resolution should fail");
    errors[0].clone()
}

fn expect_close(actual: f64, expected: f64, digits: i32) {
    let tol = 0.5 * 10f64.dpowi(-digits);
    assert!(
        (actual - expected).abs() < tol,
        "{actual} vs {expected} (tol {tol})"
    );
}

/* ------------------------------------------------------------------ */
/* Fast path                                                           */
/* ------------------------------------------------------------------ */

mod fast_path {
    use super::*;

    #[test]
    fn returns_an_equal_config_and_an_empty_map_when_no_formulas_are_present() {
        // TypeScript asserts reference identity; Rust has no shared reference
        // to hand back, so the equivalent is an equal config + empty map.
        let config = cfg(&thermal_base_json());
        let r = resolve_network_parameters(&config).unwrap();
        assert_eq!(r.config.as_ref(), &config);
        assert!(r.resolved.is_empty());
    }

    #[test]
    fn preview_network_parameters_shares_the_fast_path() {
        let config = cfg(&steady_base_json());
        let r = preview_network_parameters(&config).unwrap();
        assert_eq!(r.config.as_ref(), &config);
    }

    #[test]
    fn evaluate_static_expression_reads_derived_pipe_geometry_from_literals() {
        let config = cfg(&steady_base_json());
        let v = evaluate_static_expression(&config, "pipe('seg1').volume").unwrap();
        expect_close(v, 2.0 * std::f64::consts::PI * 0.05 * 0.05 * 0.25, 12);
    }
}

/* ------------------------------------------------------------------ */
/* Resolution correctness                                              */
/* ------------------------------------------------------------------ */

mod resolution {
    use super::*;

    #[test]
    fn resolves_scalar_property_panel_values_and_their_dependencies() {
        let mut json = thermal_base_json();
        json["solidNodes"][0]["mass"] = json!({ "expr": "3" });
        json["nodes"][1]["heatInput"] = json!({ "expr": "solid('wall').mass * 10" });
        bind_component(&mut json, "seg1", "roughness", "2e-5");
        bind_component(
            &mut json,
            "seg2",
            "wallTemperature",
            "node('a').temperature + 25",
        );

        let r = resolve_network_parameters(&cfg(&json)).unwrap();
        assert_eq!(
            r.config.solid_nodes.as_ref().unwrap()[0].mass.resolved(),
            Some(3.0)
        );
        assert_eq!(r.config.nodes[1].heat_input.resolved(), Some(30.0));
        assert!(matches!(
            &r.config.branches[0].component,
            BranchComponent::Pipe { roughness, .. } if roughness.resolved() == 2e-5
        ));
        assert!(matches!(
            &r.config.branches[1].component,
            BranchComponent::HeatedPipe { wall_temperature, .. } if wall_temperature.resolved() == 325.0
        ));
    }

    #[test]
    fn resolves_pipe_derived_volume_and_surface_area_numerically() {
        let mut json = thermal_base_json();
        bind_node(&mut json, "n1", "pipe('seg1').volume");
        bind_conductor(&mut json, "c1", "area", "pipe('seg1').surfaceArea");
        let r = resolve_network_parameters(&cfg(&json)).unwrap();
        let l1 = 1.0; // seg1 length in thermal_base
        let expected_volume = pipe_area() * l1;
        let expected_surface = std::f64::consts::PI * PIPE_D * l1;
        assert_eq!(r.resolved["node 'n1'.volume"], expected_volume);
        assert_eq!(r.resolved["conductor 'c1'.area"], expected_surface);
        let n1 = r.config.nodes.iter().find(|n| n.id == "n1").unwrap();
        assert_eq!(n1.volume.resolved(), Some(expected_volume));
        let c1 = &r.config.conductors.as_ref().unwrap()[0];
        assert!(matches!(
            &c1.spec,
            ConductorType::Conduction { area, .. } if area.resolved() == expected_surface
        ));
    }

    #[test]
    fn resolves_a_conduction_k_formula_against_registers() {
        let mut json = thermal_base_json();
        json["registers"] = json!({ "hgThroat": 12000, "bartzExp": 0.9 });
        bind_conductor(
            &mut json,
            "c1",
            "k",
            "reg('hgThroat') / (2.5 ^ reg('bartzExp'))",
        );
        let config = cfg(&json);
        let r = resolve_network_parameters(&config).unwrap();
        let expected = 12000.0 / 2.5f64.dpowf(0.9);
        expect_close(r.resolved["conductor 'c1'.k"], expected, 12);
        let c1 = &r.config.conductors.as_ref().unwrap()[0];
        match &c1.spec {
            ConductorType::Conduction {
                k: ConductionK::Property(SolidPropertySpec::Constant(k)),
                ..
            } => expect_close(*k, expected, 12),
            other => panic!("k must resolve to a constant, got {other:?}"),
        }
        assert_eq!(
            openflume_core::validate::validate_network(&config),
            Vec::<String>::new()
        );
    }

    #[test]
    fn exposes_pipe_area_heated_pipe_extras_bend_branch_node_z_solid_reg() {
        let mut json = thermal_base_json();
        json["registers"] = json!({ "gain": 2.5 });
        json["nodes"][0]["position"] = json!({ "z": 3 });
        json["branches"].as_array_mut().unwrap().push(json!({
            "id": "elbow", "from": "a", "to": "b",
            "component": { "type": "bend", "diameter": 0.02, "angle": 90, "rOverD": 1.5 },
        }));
        bind_node(
            &mut json,
            "n1",
            &[
                "pipe('seg1').area",
                "heatedPipe('seg2').ua * 0.001",
                "bend('elbow').area",
                "branch('seg2').diameter",
                "node('a').z",
                "solid('wall').mass",
                "reg('gain')",
            ]
            .join(" + "),
        );
        let r = resolve_network_parameters(&cfg(&json)).unwrap();
        let expected = pipe_area()
            + 40.0 * 0.001
            + (std::f64::consts::PI * 0.02 * 0.02) / 4.0
            + 0.05
            + 3.0
            + 2.0
            + 2.5;
        expect_close(r.resolved["node 'n1'.volume"], expected, 12);
    }

    #[test]
    fn supports_convection_correlation_sub_fields() {
        let mut json = thermal_base_json();
        json["conductors"][0] = json!({
            "id": "cv", "from": "a", "to": "wall",
            "type": {
                "kind": "convection", "h": 50, "area": 0.02,
                "correlation": {
                    "model": "dittusBoelter", "diameter": 0.05,
                    "flowArea": { "expr": "circleArea(conductor('cv').correlation.diameter)" },
                },
            },
        });
        bind_conductor(
            &mut json,
            "cv",
            "area",
            "conductor('cv').correlation.flowArea * 2",
        );
        let r = resolve_network_parameters(&cfg(&json)).unwrap();
        expect_close(
            r.resolved["conductor 'cv'.correlation.flowArea"],
            pipe_area(),
            12,
        );
        expect_close(r.resolved["conductor 'cv'.area"], 2.0 * pipe_area(), 12);
    }

    #[test]
    fn resolves_chained_dependencies_pipe_diameter_node_volume_conductor_area() {
        let mut json = thermal_base_json();
        bind_component(&mut json, "seg1", "diameter", "0.04 + 0.01");
        bind_node(&mut json, "n1", "pipe('seg1').volume");
        bind_conductor(&mut json, "c1", "area", "node('n1').volume * 10");
        let r = resolve_network_parameters(&cfg(&json)).unwrap();
        let d = 0.05;
        let expected_volume = ((std::f64::consts::PI * d * d) / 4.0) * 1.0;
        assert_eq!(r.resolved["branch 'seg1'.diameter"], d);
        expect_close(r.resolved["node 'n1'.volume"], expected_volume, 12);
        expect_close(
            r.resolved["conductor 'c1'.area"],
            expected_volume * 10.0,
            12,
        );
        // Dependencies are evaluated first.
        let keys: Vec<&String> = r.resolved.keys().collect();
        assert_eq!(
            keys,
            [
                "branch 'seg1'.diameter",
                "node 'n1'.volume",
                "conductor 'c1'.area"
            ]
        );
        let seg1 = r.config.branches.iter().find(|b| b.id == "seg1").unwrap();
        assert!(matches!(
            &seg1.component,
            BranchComponent::Pipe { diameter, .. } if diameter.resolved() == d
        ));
    }

    #[test]
    fn resolves_physical_coordinate_formulas_before_deriving_geometry() {
        let mut json = steady_base_json();
        json["nodes"][0]["position"] = json!({ "x": { "expr": "0" }, "z": { "expr": "1" } });
        json["nodes"][1]["position"] = json!({
            "x": { "expr": "node('a').position.x + pipe('seg1').length" },
            "z": { "expr": "node('a').z + 3" },
        });
        json["solidNodes"] = json!([{
            "id": "wall", "type": "ambient", "x": 1, "y": 1,
            "position": { "x": { "expr": "node('b').position.x" }, "y": { "expr": "0" } },
            "temperature": 300,
        }]);
        let r = resolve_network_parameters(&cfg(&json)).unwrap();
        let pos = |v: Value| -> Value { v };
        assert_eq!(
            pos(serde_json::to_value(&r.config.nodes[0].position).unwrap()),
            json!({ "x": 0.0, "z": 1.0 })
        );
        assert_eq!(
            serde_json::to_value(&r.config.nodes[1].position).unwrap(),
            json!({ "x": 2.0, "z": 4.0 })
        );
        assert_eq!(
            serde_json::to_value(&r.config.solid_nodes.as_ref().unwrap()[0].position).unwrap(),
            json!({ "x": 2.0, "y": 0.0 })
        );
        assert_eq!(r.resolved["node 'b'.position.x"], 2.0);
        assert_eq!(r.resolved["node 'b'.position.z"], 4.0);
        assert!(matches!(
            &r.config.branches[0].component,
            BranchComponent::Pipe { elevation_change, .. } if elevation_change.resolved() == Some(3.0)
        ));
    }

    #[test]
    fn provides_circle_area_circle_diameter_cylinder_volume_cylinder_area_helpers_and_builtins() {
        let mut json = thermal_base_json();
        bind_node(
            &mut json,
            "n1",
            "circleArea(0.1) + circleDiameter(circleArea(0.1)) + cylinderVolume(2, 0.1) + cylinderArea(2, 0.1) + sqrt(4) + pi * 0",
        );
        let r = resolve_network_parameters(&cfg(&json)).unwrap();
        let expected = (std::f64::consts::PI * 0.01) / 4.0
            + 0.1
            + (2.0 * (std::f64::consts::PI * 0.01)) / 4.0
            + std::f64::consts::PI * 0.1 * 2.0
            + 2.0;
        expect_close(r.resolved["node 'n1'.volume"], expected, 12);
    }
}

/* ------------------------------------------------------------------ */
/* Errors                                                              */
/* ------------------------------------------------------------------ */

mod errors {
    use super::*;

    #[test]
    fn rejects_unknown_ids_with_the_field_path_in_the_message() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('nope').volume");
        let e = first_error(&json);
        assert!(e.contains("branch 'seg1'.length"), "{e}");
        assert!(e.contains("unknown branch 'nope'"), "{e}");
    }

    #[test]
    fn rejects_unknown_properties() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('seg1').pressure");
        let e = first_error(&json);
        assert!(
            e.contains("pipe('seg1') has no static property 'pressure'"),
            "{e}"
        );
    }

    #[test]
    fn rejects_entity_type_mismatches() {
        let mut json = steady_base_json();
        json["branches"].as_array_mut().unwrap().push(json!({
            "id": "orf", "from": "a", "to": "b",
            "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 },
        }));
        bind_component(&mut json, "seg1", "length", "pipe('orf').volume");
        let e = first_error(&json);
        assert!(
            e.contains("type mismatch: branch 'orf' is a orifice"),
            "{e}"
        );
    }

    #[test]
    fn reports_parse_errors_with_the_binding_path() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "1 +* 2");
        let e = first_error(&json);
        assert!(e.contains("branch 'seg1'.length"), "{e}");
    }

    #[test]
    fn rejects_non_finite_results_and_non_number_results() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "1/0");
        bind_component(&mut json, "seg1", "diameter", "pipe('seg1')"); // object, not a number
        let errors = resolve_network_parameters(&cfg(&json)).unwrap_err();
        assert!(
            errors.iter().any(|e| e.contains("not a finite number")),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|e| e.contains("branch 'seg1'.diameter")),
            "{errors:?}"
        );
    }

    #[test]
    fn detects_self_cycles_with_a_readable_field_path() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('seg1').length + 1");
        assert_eq!(
            first_error(&json),
            "Parameter binding cycle: branch 'seg1'.length → branch 'seg1'.length"
        );
    }

    #[test]
    fn typed_errors_carry_their_cause_and_render_the_same_text() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('seg1').length + 1");
        let typed = resolve_network_parameters_typed(&cfg(&json)).unwrap_err();
        assert_eq!(
            typed,
            vec![BindingError::Cycle {
                chain: vec!["branch 'seg1'.length".into(), "branch 'seg1'.length".into()]
            }]
        );
        let strings = resolve_network_parameters(&cfg(&json)).unwrap_err();
        assert_eq!(strings, vec![typed[0].to_string()]);

        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('ghost').volume");
        let typed = resolve_network_parameters_typed(&cfg(&json)).unwrap_err();
        assert_eq!(
            typed,
            vec![BindingError::UnknownReference {
                path: "branch 'seg1'.length".into(),
                accessor: "pipe",
                id: "ghost".into(),
                what: "branch",
            }]
        );

        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "1 / 0");
        let typed = resolve_network_parameters_typed(&cfg(&json)).unwrap_err();
        assert!(
            matches!(typed[0], BindingError::NonFinite { .. }),
            "{typed:?}"
        );
        assert!(
            typed[0]
                .to_string()
                .ends_with("which is not a finite number")
        );
    }

    #[test]
    fn detects_multi_field_cycles_as_a_readable_chain() {
        let mut json = thermal_base_json();
        bind_component(&mut json, "seg1", "diameter", "node('n1').volume");
        bind_node(&mut json, "n1", "pipe('seg1').volume");
        let e = first_error(&json);
        assert!(e.contains("Parameter binding cycle:"), "{e}");
        assert!(e.contains("node 'n1'.volume"), "{e}");
        assert!(e.contains("branch 'seg1'.diameter"), "{e}");
    }

    #[test]
    fn enforces_static_only_scope_t_dt_and_solver_state_are_unknown_identifiers() {
        for expr in ["t", "dt", "1 + t * 2"] {
            let mut json = steady_base_json();
            bind_component(&mut json, "seg1", "length", expr);
            let e = first_error(&json);
            assert!(e.contains("Unknown identifier"), "{expr}: {e}");
        }
    }

    #[test]
    fn rejects_node_state_access_only_volume_and_z_are_exposed() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "node('a').P");
        let e = first_error(&json);
        assert!(e.contains("node('a') has no static property 'P'"), "{e}");
    }

    #[test]
    fn requires_string_literal_reference_ids() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('seg' + '1').volume");
        let e = first_error(&json);
        assert!(e.contains("string-literal id"), "{e}");
    }

    #[test]
    fn reads_only_initial_registers_unknown_names_fail() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "reg('missing')");
        let e = first_error(&json);
        assert!(
            e.contains("reg('missing') references unknown register"),
            "{e}"
        );
    }

    /// TypeScript feeds `{ expr: 42 }` here. A typed `Param` cannot hold that
    /// (the decoder rejects it; see the decode-boundary tests below), so the
    /// resolver-level equivalent is a non-finite literal.
    #[test]
    fn rejects_malformed_values_at_bindable_positions() {
        let mut config = cfg(&steady_base_json());
        if let BranchComponent::Pipe { length, .. } = &mut config.branches[0].component {
            *length = Param::Value(f64::NAN);
        }
        let errors = resolve_network_parameters(&config).unwrap_err();
        assert!(errors[0].contains("branch 'seg1'.length"), "{errors:?}");
        assert!(
            errors[0].contains("expected a number or { expr: string }"),
            "{errors:?}"
        );
    }

    #[test]
    fn a_failing_dependency_does_not_add_a_secondary_error() {
        let mut json = thermal_base_json();
        bind_component(&mut json, "seg1", "diameter", "1/0");
        bind_node(&mut json, "n1", "pipe('seg1').volume");
        let errors = resolve_network_parameters(&cfg(&json)).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("branch 'seg1'.diameter"), "{errors:?}");
    }

    #[test]
    fn the_or_err_form_names_the_caller_and_lists_every_error() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('ghost').volume");
        let err = resolve_network_parameters_or_err(&cfg(&json), "solve_steady").unwrap_err();
        let text = err.to_string();
        assert!(
            text.starts_with("solve_steady: invalid parameter bindings:\n  - "),
            "{text}"
        );
        assert!(text.contains("unknown branch 'ghost'"), "{text}");
    }
}

/* ------------------------------------------------------------------ */
/* Immutability / determinism                                          */
/* ------------------------------------------------------------------ */

mod immutability_and_determinism {
    use super::*;

    #[test]
    fn never_mutates_the_input_and_returns_an_independent_resolved_clone() {
        // The TypeScript also asserts `Object.isFrozen`; a
        // `ResolvedNetworkConfig` is immutable by construction (it only
        // derefs to `&NetworkConfig`), so there is nothing to freeze.
        let mut json = thermal_base_json();
        bind_node(&mut json, "n1", "pipe('seg1').volume");
        let config = cfg(&json);
        let snapshot = config.clone();
        let r = resolve_network_parameters(&config).unwrap();
        assert_eq!(config, snapshot); // input untouched, formula preserved
        let n1_in = config.nodes.iter().find(|n| n.id == "n1").unwrap();
        assert!(n1_in.volume.as_ref().unwrap().is_expr());
        let n1_out = r.config.nodes.iter().find(|n| n.id == "n1").unwrap();
        assert!(!n1_out.volume.as_ref().unwrap().is_expr());
    }

    #[test]
    fn is_deterministic_across_repeated_resolutions() {
        let mut json = thermal_base_json();
        bind_component(&mut json, "seg1", "diameter", "0.04 + 0.01");
        bind_node(&mut json, "n1", "pipe('seg1').volume");
        let config = cfg(&json);
        let r1 = resolve_network_parameters(&config).unwrap();
        let r2 = resolve_network_parameters(&config).unwrap();
        assert_eq!(r1.resolved, r2.resolved);
        assert_eq!(
            serde_json::to_string(r1.config.as_ref()).unwrap(),
            serde_json::to_string(r2.config.as_ref()).unwrap()
        );
    }
}

/* ------------------------------------------------------------------ */
/* validate_network integration                    */
/* ------------------------------------------------------------------ */

mod validate_network_with_bindings {
    use super::*;
    use openflume_core::validate::validate_network;

    #[test]
    fn returns_formula_errors_instead_of_semantic_errors_when_resolution_fails() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "length", "pipe('ghost').volume");
        let errors = validate_network(&cfg(&json));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("Parameter binding"), "{}", errors[0]);
    }

    #[test]
    fn runs_range_checks_against_resolved_values() {
        let mut json = steady_base_json();
        bind_component(&mut json, "seg1", "diameter", "-0.5"); // resolves fine, invalid range
        assert_eq!(
            validate_network(&cfg(&json)),
            vec!["Pipe seg1 diameter must be positive".to_string()]
        );
    }

    #[test]
    fn passes_when_resolved_values_are_valid_keeping_the_input_formulas_intact() {
        let mut json = thermal_base_json();
        bind_node(&mut json, "n1", "pipe('seg1').volume");
        let config = cfg(&json);
        assert_eq!(validate_network(&config), Vec::<String>::new());
        let n1 = config.nodes.iter().find(|n| n.id == "n1").unwrap();
        assert!(n1.volume.as_ref().unwrap().is_expr());
    }
}

/* ------------------------------------------------------------------ */
/* Solver integration (steady and transient)                          */
/* ------------------------------------------------------------------ */

mod solver_equivalence {
    use super::*;
    use openflume_core::solver::{SteadyOptions, solve_steady};
    use openflume_core::transient::{TransientOptions, solve_transient};

    fn decode(v: &Value) -> NetworkConfig {
        decode_network_config(v).unwrap()
    }

    #[test]
    fn solve_steady_on_a_bound_config_matches_the_equivalent_literal_config() {
        let literal = steady_base_json();
        let mut bound = steady_base_json();
        bind_component(
            &mut bound,
            "seg1",
            "diameter",
            "circleDiameter(circleArea(0.05))",
        );
        bind_component(
            &mut bound,
            "seg1",
            "length",
            "cylinderVolume(2, 0.05) / circleArea(0.05)",
        );
        let r_lit = solve_steady(&decode(&literal), SteadyOptions::default()).unwrap();
        let r_bound = solve_steady(&decode(&bound), SteadyOptions::default()).unwrap();
        assert!(r_bound.converged);
        assert_eq!(r_bound.branches["seg1"].mdot, r_lit.branches["seg1"].mdot);
        assert_eq!(r_bound.nodes["a"].pressure, r_lit.nodes["a"].pressure);
    }

    #[test]
    fn solve_steady_errors_clearly_on_unresolvable_bindings() {
        let mut config = steady_base_json();
        bind_component(&mut config, "seg1", "length", "pipe('ghost').volume");
        let err = solve_steady(&decode(&config), SteadyOptions::default()).unwrap_err();
        assert!(
            err.to_string().contains("invalid parameter bindings"),
            "{err}"
        );
    }

    #[test]
    fn solve_transient_resolves_node_volumes_from_pipe_geometry_bound_equals_literal() {
        let make = |bound: bool| -> Value {
            let volume = if bound {
                json!({ "expr": "pipe('p1').volume + pipe('p2').volume" })
            } else {
                json!(2.0 * pipe_area() * 1.0)
            };
            json!({
                "meta": { "name": "bindings-transient", "version": 2 },
                "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.2, "tolerance": 1e-8, "maxIterations": 100 },
                "fluid": { "model": "incompressible", "preset": "water" },
                "nodes": [
                    { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                    { "id": "n1", "type": "internal", "x": 1, "y": 0, "pressure": 1.5e5, "temperature": 300, "volume": volume },
                    { "id": "b", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 300 }
                ],
                "branches": [
                    { "id": "p1", "from": "a", "to": "n1", "component": { "type": "pipe", "length": 1, "diameter": PIPE_D, "roughness": 1e-5 } },
                    { "id": "p2", "from": "n1", "to": "b", "component": { "type": "pipe", "length": 1, "diameter": PIPE_D, "roughness": 1e-5 } }
                ]
            })
        };
        let r_lit = solve_transient(&decode(&make(false)), TransientOptions::default()).unwrap();
        let r_bound = solve_transient(&decode(&make(true)), TransientOptions::default()).unwrap();
        assert!(r_bound.converged);
        assert_eq!(r_bound.times, r_lit.times);
        let (pl, pb) = (&r_lit.nodes["n1"].pressure, &r_bound.nodes["n1"].pressure);
        for i in 0..pl.len() {
            assert!((pb[i] - pl[i]).abs() < 0.5e-10, "i={i}");
        }
    }

    #[test]
    fn solve_transient_errors_clearly_on_unresolvable_bindings() {
        let mut config = steady_base_json();
        config["settings"] = json!({ "mode": "transient", "dt": 0.1, "endTime": 1, "tolerance": 1e-6, "maxIterations": 100 });
        bind_component(&mut config, "seg1", "length", "node('missing').pressure");
        let err = solve_transient(&decode(&config), TransientOptions::default()).unwrap_err();
        assert!(
            err.to_string().contains("invalid parameter bindings"),
            "{err}"
        );
    }
}

/* ------------------------------------------------------------------ */
/* Decode boundary                                                     */
/* ------------------------------------------------------------------ */

mod decode_network_config_expression_objects {
    use super::*;

    fn decode_err(raw: &Value) -> ConfigDecodeError {
        decode_network_config(raw).expect_err("expected ConfigDecodeError")
    }

    #[test]
    fn accepts_well_formed_expr_at_allowlisted_positions() {
        let mut raw = steady_base_json();
        raw["branches"][0]["component"]["length"] = json!({ "expr": "1 + 1" });
        let decoded = decode_network_config(&raw).unwrap();
        assert!(matches!(
            &decoded.branches[0].component,
            BranchComponent::Pipe { length, .. } if length.formula() == Some("1 + 1")
        ));
        // The JSON-level guard agrees.
        assert!(is_parameter_expression(
            &raw["branches"][0]["component"]["length"]
        ));
        assert!(!is_parameter_expression(&json!(3)));
        assert!(!is_parameter_expression(&json!({ "expr": 42 })));
        assert!(!is_parameter_expression(&json!([{ "expr": "1" }])));
    }

    #[test]
    fn rejects_expr_non_string_with_a_config_decode_error_path() {
        let mut raw = steady_base_json();
        raw["branches"][0]["component"]["length"] = json!({ "expr": 42 });
        assert_eq!(decode_err(&raw).path, "branches[0].component.length.expr");
    }

    #[test]
    fn rejects_non_number_non_expression_values_at_allowlisted_positions() {
        let mut raw = steady_base_json();
        raw["nodes"][0]["volume"] = json!("big");
        assert_eq!(decode_err(&raw).path, "nodes[0].volume");
    }

    #[test]
    fn rejects_malformed_correlation_sub_field_expressions_with_a_path() {
        let mut raw = thermal_base_json();
        raw["conductors"][0] = json!({
            "id": "cv", "from": "a", "to": "wall",
            "type": {
                "kind": "convection", "h": 50, "area": 0.02,
                "correlation": { "model": "dittusBoelter", "diameter": { "expr": [1] } },
            },
        });
        assert_eq!(
            decode_err(&raw).path,
            "conductors[0].type.correlation.diameter.expr"
        );
    }
}

/* ------------------------------------------------------------------ */
/* TypeScript cross-check                                              */
/* ------------------------------------------------------------------ */

/// Exact outcomes (resolved values in evaluation order, error strings) of the
/// TypeScript resolver on a battery of single- and multi-binding configs
/// (`golden/gen_param_binding_cases.ts`).
mod typescript_golden {
    use super::*;

    fn apply_binding(config: &mut Value, target: &Value, expr: &str) {
        let field = target["field"].as_str().unwrap();
        let slot: &mut Value = if let Some(id) = target.get("node") {
            let n = config["nodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|n| n["id"] == *id)
                .unwrap();
            &mut n[field]
        } else if let Some(id) = target.get("branch") {
            &mut branch_mut(config, id.as_str().unwrap())["component"][field]
        } else {
            let id = &target["conductor"];
            let c = config["conductors"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["id"] == *id)
                .unwrap();
            match field.strip_prefix("correlation.") {
                Some(sub) => &mut c["type"]["correlation"][sub],
                None => &mut c["type"][field],
            }
        };
        *slot = json!({ "expr": expr });
    }

    fn golden() -> Value {
        let text = include_str!("golden/param_binding_cases.json");
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn resolution_outcomes_match_the_typescript_resolver_exactly() {
        let golden = golden();
        let cases = golden["cases"].as_array().unwrap();
        assert!(cases.len() > 200);
        let (mut ok, mut failed) = (0, 0);
        for case in cases {
            let mut config = golden["base"].clone();
            for b in case["bindings"].as_array().unwrap() {
                apply_binding(&mut config, &b["target"], b["expr"].as_str().unwrap());
            }
            let label = case["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b["expr"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join(" | ");
            let decoded = decode_network_config(&config)
                .unwrap_or_else(|e| panic!("{label}: golden config must decode: {e:?}"));
            let got = resolve_network_parameters(&decoded);
            let want = &case["outcome"];
            if want["ok"] == true {
                ok += 1;
                let got = got.unwrap_or_else(|e| panic!("{label}: expected success, got {e:?}"));
                let want_pairs: Vec<(String, f64)> = want["resolved"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| (p[0].as_str().unwrap().to_string(), p[1].as_f64().unwrap()))
                    .collect();
                let got_pairs: Vec<(String, f64)> =
                    got.resolved.iter().map(|(k, v)| (k.clone(), *v)).collect();
                assert_eq!(got_pairs, want_pairs, "{label}");
            } else {
                failed += 1;
                let want_errors: Vec<String> = want["errors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| e.as_str().unwrap().to_string())
                    .collect();
                let got = got.expect_err(&label);
                assert_eq!(got, want_errors, "{label}");
            }
        }
        assert!(ok > 50 && failed > 100, "{ok} ok / {failed} failed");
    }

    #[test]
    fn evaluate_static_expression_matches_the_typescript_outcomes() {
        let golden = golden();
        let config = decode_network_config(&golden["base"]).unwrap();
        for case in golden["evals"].as_array().unwrap() {
            let expr = case["expr"].as_str().unwrap();
            let got = evaluate_static_expression(&config, expr);
            let want = &case["outcome"];
            if want["ok"] == true {
                assert_eq!(got.unwrap(), want["value"].as_f64().unwrap(), "{expr}");
            } else {
                let want_errors: Vec<String> = want["errors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| e.as_str().unwrap().to_string())
                    .collect();
                assert_eq!(got.unwrap_err(), want_errors, "{expr}");
            }
        }
    }
}
