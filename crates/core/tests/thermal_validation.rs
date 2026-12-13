//! Port of the "Thermal validation errors" block of
//! `src/core/__tests__/thermal.test.ts`.  The other blocks of that file are
//! steady/transient solves (conduction rod, series resistance, radiation
//! equilibrium, lumped capacitance, conjugate pipe wall, ε-NTU counterflow
//! exchanger, solid+fluid coupling) and port with the solver.

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

/// `withDummyFluid(makeConfig({...}))`: a steady incompressible-water config
/// with the given overrides; a dummy zero-flow fluid pair is added when no
/// fluid node was given, to satisfy validation.
fn config(overrides: &[(&str, Value)]) -> Value {
    let mut c = json!({
        "meta": { "name": "test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [],
        "branches": [],
    });
    for (k, v) in overrides {
        c[*k] = v.clone();
    }
    if c["nodes"].as_array().unwrap().is_empty() {
        c["nodes"] = json!([
            { "id": "d1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "d2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
        ]);
        c["branches"].as_array_mut().unwrap().push(json!({
            "id": "dummy", "from": "d1", "to": "d2",
            "component": { "type": "flowSource", "massFlow": 0 },
        }));
    }
    c
}

fn errors(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

fn solid(id: &str, x: f64) -> Value {
    json!({ "id": id, "type": "solid", "x": x, "y": 0, "temperature": 300 })
}

#[test]
fn catches_dangling_conductor_endpoint() {
    let cfg = config(&[
        ("solidNodes", json!([solid("s1", 0.0)])),
        (
            "conductors",
            json!([{ "id": "c1", "from": "s1", "to": "s2",
                     "type": { "kind": "conduction", "k": 10, "area": 0.01, "length": 0.1 } }]),
        ),
    ]);
    assert!(
        errors(&cfg)
            .iter()
            .any(|e| e.contains("missing node") && e.contains("s2"))
    );
}

#[test]
fn catches_convection_without_fluid_endpoint() {
    let cfg = config(&[
        ("solidNodes", json!([solid("s1", 0.0), solid("s2", 1.0)])),
        (
            "conductors",
            json!([{ "id": "c1", "from": "s1", "to": "s2",
                     "type": { "kind": "convection", "h": 100, "area": 0.01 } }]),
        ),
    ]);
    assert!(
        errors(&cfg)
            .iter()
            .any(|e| e.contains("convection") && e.contains("fluid"))
    );
}

#[test]
fn catches_radiation_with_fluid_endpoint() {
    let cfg = config(&[
        (
            "nodes",
            json!([{ "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }]),
        ),
        ("solidNodes", json!([solid("s1", 1.0)])),
        (
            "conductors",
            json!([{ "id": "c1", "from": "f1", "to": "s1",
                     "type": { "kind": "radiation", "emissivity": 0.5, "area": 0.01, "viewFactor": 1 } }]),
        ),
    ]);
    assert!(
        errors(&cfg)
            .iter()
            .any(|e| e.contains("radiation") && e.contains("solid"))
    );
}

#[test]
fn catches_missing_mass_cp_in_transient_for_solid_nodes() {
    let cfg = json!({
        "meta": { "name": "test", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.1, "endTime": 1, "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "f2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "solidNodes": [solid("s1", 1.0)],
        "branches": [{ "id": "dummy", "from": "f1", "to": "f2",
                       "component": { "type": "flowSource", "massFlow": 0 } }],
    });
    let errs = errors(&cfg);
    assert!(errs.iter().any(|e| e.contains("mass")));
    assert!(errs.iter().any(|e| e.contains("cp")));
}

#[test]
fn catches_duplicate_id_across_fluid_and_solid_namespaces() {
    let cfg = config(&[
        (
            "nodes",
            json!([{ "id": "n1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }]),
        ),
        ("solidNodes", json!([solid("n1", 1.0)])),
    ]);
    assert!(errors(&cfg).iter().any(|e| e.contains("Duplicate node id")));
}
