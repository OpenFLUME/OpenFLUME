//! `validate_network` on small species configs.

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

/// A roster with ragged arrays (a hand-edited file) is reported as typed,
/// `species`-attributed issues naming the array, and never reaches the
/// mixture model as an out-of-bounds index: the steady solve returns an
/// error instead of panicking.
#[test]
fn ragged_species_arrays_are_typed_issues_and_never_panic() {
    use openflume_core::validate::IssueField;
    use openflume_core::validate::species::species_shape_issues;
    let config = make_config(&[(
        "species",
        json!({ "names": ["N2", "O2"], "molecularWeights": [0.028], "cp": [1040], "viscosity": [1.8e-5, 2e-5, 3e-5] }),
    )]);
    let decoded = decode_network_config(&config).unwrap();
    let issues = species_shape_issues(decoded.species.as_ref().unwrap());
    let text: Vec<String> = issues.iter().map(ToString::to_string).collect();
    assert_eq!(
        text,
        [
            "species.names and species.molecularWeights must have the same length",
            "species.cp must have the same length as species.names",
            "species.viscosity must have the same length as species.names",
        ]
    );
    assert!(
        issues
            .iter()
            .all(|i| i.field() == Some(IssueField::Species))
    );
    for t in &text {
        assert!(any_contains(&validate(&config), t), "{t}");
    }
    // only cp ragged (names and molecular weights agree): the steady solve
    // refuses the invalid model, and below it the mixture constructor
    // rejects it, so building the solver context errors instead of indexing
    let config = make_config(&[(
        "species",
        json!({ "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032], "cp": [1040] }),
    )]);
    let decoded = decode_network_config(&config).unwrap();
    let err = openflume_core::solver::solve_steady(&decoded, Default::default())
        .expect_err("a ragged cp column is an error");
    assert!(
        err.to_string()
            .contains("species.cp must have the same length as species.names"),
        "{err}"
    );
    let err = openflume_core::solver::build_solver_context(&decoded)
        .expect_err("a ragged cp column is an error");
    assert!(
        err.to_string()
            .contains("cp must have the same length as names"),
        "{err}"
    );
}
