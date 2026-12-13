//! Port of `src/core/__tests__/validateReferences.test.ts` — the editor's own
//! invariants, separable from solver validation so a document boundary can
//! accept unfinished models while rejecting malformed ones.

use openflume_core::config::decode_network_config;
use openflume_core::schema::NetworkConfig;
use openflume_core::validate::references::validate_references;
use serde_json::json;

fn wip() -> NetworkConfig {
    decode_network_config(&json!({
        "meta": { "name": "wip", "version": 2 },
        "settings": { "mode": "transient", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            // Internal-only and no volume: the solver rejects this, the editor
            // must not.
            { "id": "a", "type": "internal", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "b", "type": "internal", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "branches": [
            { "id": "p", "from": "a", "to": "b",
              "component": { "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 } },
        ],
        "solidNodes": [
            { "id": "w", "type": "solid", "x": 0, "y": 1, "temperature": 300, "mass": 1, "cp": 500 },
        ],
        "conductors": [
            { "id": "c", "from": "w", "to": "a", "type": { "kind": "convection", "h": 10, "area": 1 } },
        ],
        "groups": [{ "id": "g", "label": "G", "x": 0, "y": 0 }],
        "notes": [{ "id": "n", "text": "x", "x": 0, "y": 0, "group": "g" }],
    }))
    .expect("wip decodes")
}

#[test]
fn accepts_an_unfinished_but_well_formed_model() {
    assert_eq!(validate_references(&wip()), Vec::<String>::new());
}

#[test]
fn reports_dangling_endpoints_groups_and_duplicate_ids() {
    let mut c = wip();
    c.branches[0].to = "ghost".into();
    c.conductors.as_mut().unwrap()[0].from = "nowhere".into();
    c.notes.as_mut().unwrap()[0].group = Some("lost".into());
    c.nodes.push(c.nodes[0].clone());
    let errors = validate_references(&c);
    for expected in [
        "Branch p references missing node: ghost",
        "Conductor c references missing node: nowhere",
        "Note n references missing group: lost",
        "Duplicate node id: a",
    ] {
        assert!(
            errors.iter().any(|e| e == expected),
            "missing {expected:?} in {errors:?}"
        );
    }
}

#[test]
fn does_not_let_a_branch_end_on_a_solid_node() {
    let mut c = wip();
    c.branches[0].to = "w".into();
    assert_eq!(
        validate_references(&c),
        vec!["Branch p references missing node: w".to_string()]
    );
}
