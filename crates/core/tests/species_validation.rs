//! Port of `src/core/__tests__/speciesValidation.test.ts`: `validate_network`
//! on small species configs.

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

fn node(id: &str, x: f64, fractions: Option<Value>) -> Value {
    let mut n = json!({
        "id": id, "type": "boundary", "x": x, "y": 0,
        "pressure": 1e5, "temperature": 300,
    });
    if let Some(f) = fractions {
        n["massFractions"] = f;
    }
    n
}

fn make_config(overrides: &[(&str, Value)]) -> Value {
    let mut c = json!({
        "meta": { "name": "test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [node("A", 0.0, None), node("B", 1.0, None)],
        "branches": [{
            "id": "b1", "from": "A", "to": "B",
            "component": { "type": "orifice", "area": 0.001, "cd": 0.6 },
        }],
    });
    for (k, v) in overrides {
        c[*k] = v.clone();
    }
    c
}

fn validate(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

fn any_contains(errors: &[String], needle: &str) -> bool {
    errors.iter().any(|e| e.contains(needle))
}

#[test]
fn passes_with_valid_species_config_and_mass_fractions() {
    let fractions = json!({ "N2": 0.767, "O2": 0.233 });
    let config = make_config(&[
        (
            "species",
            json!({ "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032], "cp": [1040, 920] }),
        ),
        (
            "nodes",
            json!([
                node("A", 0.0, Some(fractions.clone())),
                node("B", 1.0, Some(fractions))
            ]),
        ),
    ]);
    assert_eq!(validate(&config), Vec::<String>::new());
}

#[test]
fn rejects_species_with_real_fluid() {
    let config = make_config(&[
        (
            "fluid",
            json!({ "model": "realFluid", "params": { "fluidName": "Water" } }),
        ),
        (
            "species",
            json!({ "names": ["N2"], "molecularWeights": [0.028] }),
        ),
    ]);
    assert!(any_contains(
        &validate(&config),
        "Species transport is only supported for idealGas"
    ));
}

#[test]
fn rejects_species_with_incompressible() {
    let config = make_config(&[
        (
            "fluid",
            json!({ "model": "incompressible", "preset": "water" }),
        ),
        (
            "species",
            json!({ "names": ["N2"], "molecularWeights": [0.028] }),
        ),
    ]);
    assert!(any_contains(
        &validate(&config),
        "Species transport is only supported for idealGas"
    ));
}

#[test]
fn rejects_mismatched_array_lengths() {
    let config = make_config(&[(
        "species",
        json!({ "names": ["N2", "O2"], "molecularWeights": [0.028] }),
    )]);
    assert!(any_contains(&validate(&config), "same length"));
}

#[test]
fn rejects_unknown_species_in_node_mass_fractions() {
    let config = make_config(&[
        (
            "species",
            json!({ "names": ["N2"], "molecularWeights": [0.028] }),
        ),
        (
            "nodes",
            json!([
                node("A", 0.0, Some(json!({ "N2": 0.5, "O2": 0.5 }))),
                node("B", 1.0, Some(json!({ "N2": 1.0 }))),
            ]),
        ),
    ]);
    assert!(any_contains(&validate(&config), "unknown species"));
}

#[test]
fn rejects_mass_fractions_that_do_not_sum_to_1() {
    let config = make_config(&[
        (
            "species",
            json!({ "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032] }),
        ),
        (
            "nodes",
            json!([
                node("A", 0.0, Some(json!({ "N2": 0.5, "O2": 0.4 }))),
                node("B", 1.0, Some(json!({ "N2": 0.5, "O2": 0.5 }))),
            ]),
        ),
    ]);
    assert!(any_contains(&validate(&config), "sum to 1"));
}

#[test]
fn rejects_negative_mass_fraction() {
    let config = make_config(&[
        (
            "species",
            json!({ "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032] }),
        ),
        (
            "nodes",
            json!([
                node("A", 0.0, Some(json!({ "N2": -0.1, "O2": 1.1 }))),
                node("B", 1.0, Some(json!({ "N2": 0.5, "O2": 0.5 }))),
            ]),
        ),
    ]);
    assert!(any_contains(&validate(&config), "must be in [0,1]"));
}

#[test]
fn rejects_non_positive_molecular_weight() {
    let config = make_config(&[(
        "species",
        json!({ "names": ["N2"], "molecularWeights": [0] }),
    )]);
    assert!(any_contains(
        &validate(&config),
        "molecularWeights must be positive"
    ));
}
