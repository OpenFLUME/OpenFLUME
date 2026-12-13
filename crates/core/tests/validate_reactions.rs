//! Port of `src/core/__tests__/validateReactions.test.ts`: `validate_network`
//! on reacting configs.

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

fn make_config(species: Value, nodes: Value, branches: Value) -> Value {
    json!({
        "meta": { "name": "test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": species,
        "nodes": nodes,
        "branches": branches,
    })
}

fn validate(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

fn minimal_nodes() -> Value {
    json!([
        { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
        { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
    ])
}

fn minimal_branches() -> Value {
    json!([{
        "id": "b1", "from": "in", "to": "out",
        "component": { "type": "orifice", "area": 0.001, "cd": 0.6 },
    }])
}

/// A two-species config whose single reaction is `reaction`.
fn with_reaction(reaction: Value) -> Vec<String> {
    validate(&make_config(
        json!({ "names": ["A", "B"], "molecularWeights": [0.028, 0.056], "reactions": [reaction] }),
        minimal_nodes(),
        minimal_branches(),
    ))
}

#[test]
fn passes_for_a_valid_reacting_config() {
    let config = make_config(
        json!({
            "names": ["A", "B"],
            "molecularWeights": [0.028, 0.056],
            "cp": [1000, 800],
            "reactions": [{ "reactants": { "A": 1 }, "products": { "B": 1 }, "A": 1e3, "b": 0, "Ea": 50000 }],
        }),
        json!([
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300,
              "massFractions": { "A": 1.0, "B": 0.0 } },
            { "id": "mix", "type": "internal", "x": 1, "y": 0, "pressure": 1.9e5, "temperature": 300,
              "volume": 0.001, "massFractions": { "A": 0.5, "B": 0.5 } },
        ]),
        json!([{
            "id": "b1", "from": "in", "to": "mix",
            "component": { "type": "orifice", "area": 0.001, "cd": 0.6 },
        }]),
    );
    assert_eq!(validate(&config), Vec::<String>::new());
}

#[test]
fn errors_on_unknown_species_in_reactants() {
    let errors = with_reaction(
        json!({ "reactants": { "C": 1 }, "products": { "B": 1 }, "A": 1e3, "b": 0, "Ea": 50000 }),
    );
    assert!(errors.contains(&"Reaction 0 references unknown species \"C\"".to_string()));
}

#[test]
fn errors_on_unknown_species_in_products() {
    let errors = with_reaction(
        json!({ "reactants": { "A": 1 }, "products": { "D": 1 }, "A": 1e3, "b": 0, "Ea": 50000 }),
    );
    assert!(errors.contains(&"Reaction 0 references unknown species \"D\"".to_string()));
}

#[test]
fn errors_on_negative_stoichiometry_in_reactants() {
    let errors = with_reaction(
        json!({ "reactants": { "A": -1 }, "products": { "B": 1 }, "A": 1e3, "b": 0, "Ea": 50000 }),
    );
    assert!(errors.contains(
        &"Reaction 0: reactant \"A\" stoichiometry must be positive (got -1)".to_string()
    ));
}

#[test]
fn errors_on_zero_stoichiometry_in_products() {
    let errors = with_reaction(
        json!({ "reactants": { "A": 1 }, "products": { "B": 0 }, "A": 1e3, "b": 0, "Ea": 50000 }),
    );
    assert!(
        errors.contains(
            &"Reaction 0: product \"B\" stoichiometry must be positive (got 0)".to_string()
        )
    );
}

#[test]
fn errors_on_negative_pre_exponential_factor_a() {
    let errors = with_reaction(
        json!({ "reactants": { "A": 1 }, "products": { "B": 1 }, "A": -1, "b": 0, "Ea": 50000 }),
    );
    assert!(errors.contains(&"Reaction 0: A must be non-negative".to_string()));
}
