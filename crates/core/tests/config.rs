//! The NetworkConfig boundary decoder.
//!
//! Differences from the TypeScript suite, all consequences of the typed
//! schema (see `openflume_core::config` docs):
//!  - decode returns a new typed value, so "passes through unchanged
//!    (non-destructive)" becomes "serialises back to the input JSON";
//!  - `undefined` cannot be a top-level input;
//!  - unknown conductor kinds are a decode error (the TypeScript test called
//!    `validateNetwork` directly, bypassing decode).

use openflume_core::config::{
    ConfigDecodeError, ConfigDecodeErrorCode, SUPPORTED_CONFIG_VERSION,
    decode_and_validate_network, decode_and_validate_network_with, decode_network_config,
};
use openflume_core::schema::{BranchComponent, Param, PhysicalPosition};
use serde_json::{Value, json};

/// A structurally complete, semantically valid config (as parsed JSON).
fn valid_config() -> Value {
    json!({
        "meta": { "name": "decode-me", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 50, "y": 100, "temperature": 300 },
        ],
        "conductors": [
            { "id": "cv", "from": "a", "to": "wall",
              "type": { "kind": "convection", "h": 50, "area": 0.01 } },
        ],
        "branches": [
            { "id": "p1", "from": "a", "to": "b",
              "component": { "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 } },
        ],
        "registers": { "gain": 2 },
        "logic": [{ "id": "r1", "when": "1 > 0", "set": { "gain": "gain" } }],
        "componentLibrary": { "softCheck": { "code": "defineComponent({})" } },
    })
}

/// `{...base, key: value}`
fn with(mut base: Value, key: &str, value: Value) -> Value {
    base[key] = value;
    base
}

fn without(mut base: Value, key: &str) -> Value {
    base.as_object_mut().unwrap().remove(key);
    base
}

fn expect_decode_error(input: &Value, code: ConfigDecodeErrorCode, path: &str) {
    let e: ConfigDecodeError = match decode_network_config(input) {
        Ok(_) => panic!("expected ConfigDecodeError ({code}) at {path:?}"),
        Err(e) => e,
    };
    assert_eq!(e.code, code, "{e}");
    assert_eq!(e.path, path, "{e}");
    assert!(
        e.message.contains(&e.path),
        "message {:?} lacks path",
        e.message
    );
}

use ConfigDecodeErrorCode::{InvalidType, MissingField, NotAnObject, UnsupportedVersion};

#[test]
fn passes_a_canonical_config_through_unchanged() {
    let input = valid_config();
    let config = decode_network_config(&input).unwrap();
    assert_eq!(config.meta.name, "decode-me");
    assert_eq!(SUPPORTED_CONFIG_VERSION, 2);
    // Nothing to migrate: no fields are added or dropped (position/gravity
    // stay absent when absent), so the config serialises back to the input.
    let back = serde_json::to_value(&config).unwrap();
    assert_eq!(normalise(&back), normalise(&input));
}

/// Integers and floats compare equal when numerically equal (JS has one
/// number type).
fn normalise(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(a) => Value::Array(a.iter().map(normalise).collect()),
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, v)| (k.clone(), normalise(v))).collect())
        }
        other => other.clone(),
    }
}

#[test]
fn renames_a_legacy_orifice_compressible_branch_to_orifice() {
    let mut input = valid_config();
    input["branches"][0] = json!({
        "id": "o1", "from": "a", "to": "b",
        "component": { "type": "orificeCompressible", "area": 1e-4, "cd": 0.6 },
    });
    let config = decode_network_config(&input).unwrap();
    match &config.branches[0].component {
        BranchComponent::Orifice { area, cd } => {
            assert_eq!(area, &Param::Value(1e-4));
            assert_eq!(cd, &Param::Value(0.6));
        }
        other => panic!("expected orifice, got {other:?}"),
    }
}

#[test]
fn folds_a_legacy_z_into_position_z_and_drops_z() {
    let mut input = valid_config();
    input["nodes"][0]["z"] = json!(4);
    input["solidNodes"][0]["z"] = json!(1);
    let config = decode_network_config(&input).unwrap();
    let z_only = |z: f64| {
        Some(PhysicalPosition {
            z: Some(Param::Value(z)),
            ..Default::default()
        })
    };
    assert_eq!(config.nodes[0].position, z_only(4.0));
    assert_eq!(
        config.solid_nodes.as_ref().unwrap()[0].position,
        z_only(1.0)
    );
    // The alias does not survive serialisation.
    let back = serde_json::to_value(&config).unwrap();
    assert!(back["nodes"][0].get("z").is_none());
    assert!(back["solidNodes"][0].get("z").is_none());
}

#[test]
fn does_not_overwrite_an_existing_position_z_when_migrating_legacy_z() {
    let mut input = valid_config();
    input["nodes"][0]["z"] = json!(4);
    input["nodes"][0]["position"] = json!({ "x": 1, "z": 9 });
    let config = decode_network_config(&input).unwrap();
    assert_eq!(
        config.nodes[0].position,
        Some(PhysicalPosition {
            x: Some(Param::Value(1.0)),
            y: None,
            z: Some(Param::Value(9.0)),
        })
    );
}

#[test]
fn accepts_formula_bound_physical_coordinates() {
    let mut input = valid_config();
    input["nodes"][0]["position"] = json!({ "x": { "expr": "0" }, "z": { "expr": "reg('gain')" } });
    input["solidNodes"][0]["position"] = json!({ "y": { "expr": "node('a').position.x + 1" } });
    let config = decode_network_config(&input).unwrap();
    assert_eq!(
        config.nodes[0].position,
        Some(PhysicalPosition {
            x: Some(Param::expr("0")),
            y: None,
            z: Some(Param::expr("reg('gain')")),
        })
    );
    assert_eq!(
        config.solid_nodes.as_ref().unwrap()[0].position,
        Some(PhysicalPosition {
            x: None,
            y: Some(Param::expr("node('a').position.x + 1")),
            z: None,
        })
    );
}

#[test]
fn rejects_non_object_top_level_input() {
    for bad in [
        json!(null),
        json!(42),
        json!("config"),
        json!(true),
        json!([]),
    ] {
        expect_decode_error(&bad, NotAnObject, "");
    }
}

#[test]
fn rejects_missing_required_fields_with_precise_paths() {
    expect_decode_error(&json!({}), MissingField, "meta");
    expect_decode_error(
        &json!({ "meta": { "version": 2 } }),
        MissingField,
        "meta.name",
    );
    expect_decode_error(
        &json!({ "meta": { "name": "x" } }),
        MissingField,
        "meta.version",
    );
    let base = valid_config();
    for key in ["settings", "fluid", "nodes", "branches"] {
        expect_decode_error(&without(base.clone(), key), MissingField, key);
    }
}

#[test]
fn rejects_wrong_typed_required_fields() {
    let base = valid_config();
    expect_decode_error(
        &with(base.clone(), "meta", json!({ "name": 7, "version": 2 })),
        InvalidType,
        "meta.name",
    );
    expect_decode_error(
        &with(base.clone(), "settings", json!([])),
        InvalidType,
        "settings",
    );
    expect_decode_error(
        &with(base.clone(), "fluid", json!("water")),
        InvalidType,
        "fluid",
    );
    expect_decode_error(
        &with(base.clone(), "nodes", json!({})),
        InvalidType,
        "nodes",
    );
    expect_decode_error(
        &with(base, "branches", json!("b1")),
        InvalidType,
        "branches",
    );
}

#[test]
fn explicitly_rejects_unsupported_versions() {
    let base = valid_config();
    for version in [json!(3), json!(1), json!(0), json!("2")] {
        expect_decode_error(
            &with(
                base.clone(),
                "meta",
                json!({ "name": "x", "version": version }),
            ),
            UnsupportedVersion,
            "meta.version",
        );
    }
    let err = decode_network_config(&with(base, "meta", json!({ "name": "x", "version": 3 })))
        .unwrap_err();
    assert!(
        err.message.contains("unsupported config version 3"),
        "{}",
        err.message
    );
    assert!(
        err.message.contains("supports version 2"),
        "{}",
        err.message
    );
}

#[test]
fn rejects_malformed_arrays_and_null_elements() {
    let base = valid_config();
    let cases: Vec<(&str, Value, &str)> = vec![
        ("nodes", json!([null]), "nodes[0]"),
        ("nodes", json!(["a"]), "nodes[0]"),
        ("solidNodes", json!({}), "solidNodes"),
        ("conductors", json!([null]), "conductors[0]"),
        ("groups", json!([42]), "groups[0]"),
        ("logic", json!({}), "logic"),
        ("logic", json!([null]), "logic[0]"),
        ("controllers", json!(null), "controllers"),
        ("species", json!("air"), "species"),
        ("registers", json!(null), "registers"),
        ("closureParams", json!(null), "closureParams"),
        (
            "componentLibrary",
            json!({ "x": null }),
            "componentLibrary.x",
        ),
    ];
    for (key, value, path) in cases {
        expect_decode_error(&with(base.clone(), key, value), InvalidType, path);
    }
}

#[test]
fn rejects_nested_shapes_validate_would_crash_on() {
    let base = valid_config();
    let one_branch = |component: Value| {
        with(
            base.clone(),
            "branches",
            json!([{ "id": "b", "from": "a", "to": "b", "component": component }]),
        )
    };
    // branch.component is read unconditionally by validate.
    expect_decode_error(
        &with(
            base.clone(),
            "branches",
            json!([{ "id": "b", "from": "a", "to": "b" }]),
        ),
        MissingField,
        "branches[0].component",
    );
    expect_decode_error(
        &one_branch(json!(null)),
        InvalidType,
        "branches[0].component",
    );
    // conductor.type is read unconditionally by validate.
    expect_decode_error(
        &with(
            base.clone(),
            "conductors",
            json!([{ "id": "c", "from": "a", "to": "wall" }]),
        ),
        MissingField,
        "conductors[0].type",
    );
    // Schedule pairs are indexed ([i][0]); null entries would crash.
    expect_decode_error(
        &with(
            base.clone(),
            "nodes",
            json!([{ "id": "a", "type": "boundary", "x": 0, "y": 0, "pressureSchedule": [null, null] }]),
        ),
        InvalidType,
        "nodes[0].pressureSchedule[0]",
    );
    // Pump curve rows are indexed.
    expect_decode_error(
        &one_branch(json!({ "type": "pump", "curve": [[0, 1], 5] })),
        InvalidType,
        "branches[0].component.curve[1]",
    );
    // dpTable rows are destructured.
    expect_decode_error(
        &one_branch(json!({ "type": "dpTable", "points": [null, null] })),
        InvalidType,
        "branches[0].component.points[0]",
    );
    // Solid-property tables are destructured row-wise.
    expect_decode_error(
        &with(
            base.clone(),
            "solidNodes",
            json!([{ "id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 300,
                     "cp": { "table": [null, null] } }]),
        ),
        InvalidType,
        "solidNodes[0].cp.table[0]",
    );
    // userComponent params are Object.entries'd without a null guard.
    expect_decode_error(
        &one_branch(json!({ "type": "userComponent", "component": "softCheck", "params": null })),
        InvalidType,
        "branches[0].component.params",
    );
    // Controller limits are dereferenced without a null guard.
    expect_decode_error(
        &with(
            base.clone(),
            "controllers",
            json!([{
                "id": "c1", "type": "pid",
                "sense": { "kind": "node", "id": "a", "quantity": "pressure" },
                "setpoint": 1,
                "gains": { "kp": 1, "ki": 0, "kd": 0 },
                "output": { "kind": "boundaryPressure", "id": "a" },
                "limits": null,
            }]),
        ),
        InvalidType,
        "controllers[0].limits",
    );
    // species.reactions elements are dereferenced.
    expect_decode_error(
        &with(
            base,
            "species",
            json!({ "names": ["a"], "molecularWeights": [0.001], "reactions": [null] }),
        ),
        InvalidType,
        "species.reactions[0]",
    );
}

#[test]
fn never_lets_validation_crash_on_decoded_input() {
    // Anything the decoder accepts is a typed config; the validator must be
    // able to walk it.
    let accepted = [
        valid_config(),
        with(
            with(valid_config(), "nodes", json!([])),
            "branches",
            json!([]),
        ),
        with(
            valid_config(),
            "conductors",
            json!([{ "id": "c", "from": "ghost", "to": "wall",
                     "type": { "kind": "conduction", "k": 1, "area": 1, "length": 1 } }]),
        ),
    ];
    let expected_first_errors = [
        vec![],
        vec!["No nodes defined".to_string()],
        vec!["Conductor c references missing node: ghost".to_string()],
    ];
    for (input, expected) in accepted.iter().zip(&expected_first_errors) {
        let decoded = decode_and_validate_network(input).unwrap();
        assert_eq!(&decoded.errors, expected);
    }
    let err = decode_network_config(&with(valid_config(), "nodes", json!([{}]))).unwrap_err();
    assert!(err.message.contains("nodes[0].type"), "{}", err.message);
    let err = decode_network_config(&with(
        valid_config(),
        "branches",
        json!([{ "component": { "type": "mystery" } }]),
    ))
    .unwrap_err();
    assert!(err.message.contains("component.type"), "{}", err.message);
}

#[test]
fn rejects_malformed_nested_species_fields_before_validation() {
    let mut bad_names = valid_config();
    bad_names["species"] = json!({ "names": 7, "molecularWeights": [0.028] });
    let err = decode_network_config(&bad_names).unwrap_err();
    assert!(err.message.contains("species.names"), "{}", err.message);

    let mut bad_reaction = valid_config();
    bad_reaction["species"] = json!({
        "names": ["A"], "molecularWeights": [0.028],
        "reactions": [{ "reactants": null, "products": { "A": 1 }, "A": 1, "b": 0, "Ea": 0 }],
    });
    let err = decode_network_config(&bad_reaction).unwrap_err();
    assert!(
        err.message.contains("species.reactions[0].reactants"),
        "{}",
        err.message
    );
}

#[test]
fn accepts_an_optional_fluids_map_and_node_fluid_names() {
    let mut input = valid_config();
    input["fluids"] = json!({
        "oil": { "model": "incompressible", "params": { "rho": 850, "mu": 0.03, "cp": 2000 } },
    });
    input["nodes"][0]["fluid"] = json!("oil");
    input["nodes"][1]["fluid"] = json!("oil");
    let config = decode_network_config(&input).unwrap();
    let oil = serde_json::to_value(&config.fluids.as_ref().unwrap()["oil"]).unwrap();
    assert_eq!(
        normalise(&oil),
        normalise(&json!({
            "model": "incompressible",
            "params": { "rho": 850, "mu": 0.03, "cp": 2000 },
        }))
    );
    assert_eq!(config.nodes[0].fluid.as_deref(), Some("oil"));
}

#[test]
fn rejects_a_non_object_fluids_map_non_object_named_spec_and_non_string_node_fluid() {
    expect_decode_error(
        &with(valid_config(), "fluids", json!("oil")),
        InvalidType,
        "fluids",
    );
    expect_decode_error(
        &with(valid_config(), "fluids", json!({ "oil": "water" })),
        InvalidType,
        "fluids.oil",
    );
    let mut bad_node = valid_config();
    bad_node["nodes"][0]["fluid"] = json!(3);
    expect_decode_error(&bad_node, InvalidType, "nodes[0].fluid");
}

/* ---- decode errors beyond the TypeScript suite ---- */

#[test]
fn rejects_unknown_fields_with_the_path_of_the_unknown_key() {
    let mut input = valid_config();
    input["nodes"][0]["presure"] = json!(1);
    expect_decode_error(&input, InvalidType, "nodes[0].presure");

    let mut input = valid_config();
    input["branches"][0]["component"]["diamater"] = json!(1);
    expect_decode_error(&input, InvalidType, "branches[0].component.diamater");

    expect_decode_error(
        &with(valid_config(), "extra", json!(1)),
        InvalidType,
        "extra",
    );
}

#[test]
fn rejects_a_misspelt_junction_model_field() {
    let mut input = valid_config();
    input["fluids"] = json!({ "products": { "model": "thermallyPerfectGas" } });
    input["junctions"] = json!([{
        "id": "burner", "node": "b", "productFluid": "products",
        "inlets": [{ "branch": "p1", "role": "air" }],
        "model": { "type": "fuelAir", "fuelFlow": 1, "lowerHeatingValue": 4.28e7, "efficency": 0.98 },
    }]);
    expect_decode_error(&input, InvalidType, "junctions[0].model.efficency");
    let e = decode_network_config(&input).unwrap_err();
    assert!(e.message.contains("unknown field \"efficency\""), "{e}");

    input["junctions"][0]["model"] =
        json!({ "type": "ceaTable", "propellants": "lox-rp1", "efficency": 0.98 });
    expect_decode_error(&input, InvalidType, "junctions[0].model.efficency");
}

#[test]
fn rejects_json_null_in_optional_fields() {
    let mut input = valid_config();
    input["nodes"][0]["label"] = json!(null);
    expect_decode_error(&input, InvalidType, "nodes[0].label");
}

#[test]
fn reports_missing_required_leaf_fields_as_missing_field() {
    let mut input = valid_config();
    input["branches"][0]["component"] = json!({ "type": "pipe", "length": 1, "roughness": 0 });
    expect_decode_error(&input, MissingField, "branches[0].component.diameter");
}

#[test]
fn rejects_malformed_formula_objects_with_a_precise_path() {
    let mut input = valid_config();
    input["nodes"][0]["pressure"] = json!({ "expr": 5 });
    expect_decode_error(&input, InvalidType, "nodes[0].pressure.expr");
    let mut input = valid_config();
    input["nodes"][0]["pressure"] = json!({ "expr": "1", "extra": 2 });
    expect_decode_error(&input, InvalidType, "nodes[0].pressure");
    let mut input = valid_config();
    input["nodes"][0]["pressure"] = json!("1e5");
    expect_decode_error(&input, InvalidType, "nodes[0].pressure");
}

#[test]
fn accepts_integral_floats_for_iteration_counts() {
    let mut input = valid_config();
    input["settings"]["maxIterations"] = json!(1e2);
    let config = decode_network_config(&input).unwrap();
    assert_eq!(config.settings.max_iterations, 100);
    input["settings"]["maxIterations"] = json!(1.5);
    expect_decode_error(&input, InvalidType, "settings.maxIterations");
}

/* ---- decode_and_validate_network ---- */

#[test]
fn decode_and_validate_returns_config_and_empty_errors_for_a_runnable_config() {
    let decoded = decode_and_validate_network(&valid_config()).unwrap();
    assert_eq!(decoded.config.meta.name, "decode-me");
    assert!(decoded.errors.is_empty());
}

#[test]
fn decode_and_validate_returns_the_validators_messages() {
    // Wired through the injectable seam.
    let decoded = decode_and_validate_network_with(&valid_config(), &|c| {
        vec![format!("{} nodes", c.nodes.len())]
    })
    .unwrap();
    assert_eq!(decoded.errors, vec!["2 nodes".to_string()]);
}

#[test]
fn decode_and_validate_returns_semantic_validation_errors_for_well_formed_but_invalid_configs() {
    let mut broken = valid_config();
    broken["nodes"][0] = json!({ "id": "a", "type": "boundary", "x": 0, "y": 0 });
    let decoded = decode_and_validate_network(&broken).unwrap();
    assert!(
        decoded
            .errors
            .iter()
            .any(|e| e.contains("missing pressure"))
    );
}

#[test]
fn decode_and_validate_throws_for_malformed_input_instead_of_returning_errors() {
    assert!(
        decode_and_validate_network(&json!({ "meta": { "name": "x", "version": 2 } })).is_err()
    );
    assert!(decode_and_validate_network(&json!(null)).is_err());
}

/* ---- component-library and component-type guards ---- */

fn config_with_user_component(component: Value, library: Value) -> Value {
    let mut c = valid_config();
    c["branches"] = json!([{
        "id": "u1", "from": "a", "to": "b",
        "component": { "type": "userComponent", "component": component },
    }]);
    c["componentLibrary"] = library;
    c
}

#[test]
fn rejects_prototype_keys_as_library_entries() {
    for key in ["toString", "constructor", "hasOwnProperty"] {
        let decoded =
            decode_and_validate_network(&config_with_user_component(json!(key), json!({})))
                .unwrap();
        assert!(
            decoded
                .errors
                .iter()
                .any(|e| e.contains(&format!("unknown componentLibrary entry: {key}"))),
            "{key}: {:?}",
            decoded.errors
        );
    }
}

#[test]
fn accepts_a_library_entry_that_genuinely_owns_the_key_to_string() {
    let library: Value =
        serde_json::from_str(r#"{"toString":{"code":"defineComponent({})"}}"#).unwrap();
    let decoded =
        decode_and_validate_network(&config_with_user_component(json!("toString"), library))
            .unwrap();
    assert!(
        !decoded
            .errors
            .iter()
            .any(|e| e.contains("unknown componentLibrary entry")),
        "{:?}",
        decoded.errors
    );
}

#[test]
fn rejects_an_unknown_component_type_at_the_decode_boundary() {
    let mut input = valid_config();
    input["branches"] = json!([{
        "id": "x1", "from": "a", "to": "b",
        "component": { "type": "fluxCapacitor", "area": -1 },
    }]);
    let err = decode_network_config(&input).unwrap_err();
    assert!(
        err.message.contains("unknown branch component type"),
        "{}",
        err.message
    );
}

#[test]
fn rejects_an_unknown_conductor_kind_at_the_decode_boundary() {
    // TypeScript reported this from validateNetwork ('Conductor c1 has unknown
    // kind: "banana"'); a typed config cannot hold it, so decode rejects it.
    let mut input = valid_config();
    input["solidNodes"] = json!([
        { "id": "s1", "type": "solid", "x": 0, "y": 0, "temperature": 300 },
        { "id": "s2", "type": "solid", "x": 1, "y": 0, "temperature": 300 },
    ]);
    input["conductors"] =
        json!([{ "id": "c1", "from": "s1", "to": "s2", "type": { "kind": "banana" } }]);
    expect_decode_error(&input, InvalidType, "conductors[0].type.kind");
}

#[test]
fn rejects_a_missing_component_type_at_the_decode_boundary() {
    let mut input = valid_config();
    input["branches"] = json!([{ "id": "x2", "from": "a", "to": "b", "component": {} }]);
    let err = decode_network_config(&input).unwrap_err();
    assert!(err.message.contains("component.type"), "{}", err.message);
}
