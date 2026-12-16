//! Port of `src/ui/tests/groups.test.ts`: subnetwork groups — schema validation,
//! solver equivalence (a grouping is presentation only and must not change a
//! single bit of the solution), and persistence (the TS test round-tripped JSON;
//! here the JSON form and the `.fn` text form).  `toBeCloseTo(x, 12)` is
//! |Δ| < 5e-13.

mod support;

use openflume_core::config::decode_network_config;
use openflume_core::schema::{BranchId, NodeId};
use openflume_core::text::{parse_text, serialize_text};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::models::json as to_json;
use support::solve::{cfg, steady};

fn bnd(id: &str, x: f64, p: f64) -> Value {
    json!({ "id": id, "type": "boundary", "x": x, "y": 0, "pressure": p, "temperature": 293 })
}

fn pipe(id: &str, from: &str, to: &str) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } })
}

fn base(nodes: Vec<Value>, branches: Vec<Value>, groups: Option<Value>) -> Value {
    let mut v = json!({
        "meta": { "name": "g", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches,
    });
    if let Some(g) = groups {
        v["groups"] = g;
    }
    v
}

fn with_group(mut n: Value, g: &str) -> Value {
    n["group"] = g.into();
    n
}

mod groups_schema_validation {
    use super::*;

    #[test]
    fn flags_duplicate_group_ids() {
        let c = cfg(base(
            vec![bnd("A", 0.0, 101325.0), bnd("B", 100.0, 100000.0)],
            vec![pipe("b1", "A", "B")],
            Some(
                json!([{ "id": "G1", "label": "Dup", "x": 0, "y": 0 }, { "id": "G1", "label": "Dup", "x": 0, "y": 0 }]),
            ),
        ));
        assert!(
            validate_network(&c)
                .iter()
                .any(|e| e.contains("Duplicate group id"))
        );
    }

    #[test]
    fn flags_node_referencing_unknown_group() {
        let c = cfg(base(
            vec![
                with_group(bnd("A", 0.0, 101325.0), "missing"),
                bnd("B", 100.0, 100000.0),
            ],
            vec![pipe("b1", "A", "B")],
            None,
        ));
        assert!(
            validate_network(&c)
                .iter()
                .any(|e| e.contains("unknown group"))
        );
    }

    #[test]
    fn valid_config_with_groups_passes() {
        let c = cfg(base(
            vec![
                with_group(bnd("A", 0.0, 101325.0), "G1"),
                with_group(bnd("B", 100.0, 100000.0), "G1"),
                bnd("C", 200.0, 100000.0),
            ],
            vec![pipe("b1", "A", "B"), pipe("b2", "B", "C")],
            Some(json!([{ "id": "G1", "label": "Sub", "x": 50, "y": 50 }])),
        ));
        assert_eq!(validate_network(&c), Vec::<String>::new());
    }
}

mod groups_solver_equivalence {
    use super::*;

    #[test]
    fn grouped_network_produces_identical_results_to_flat_network() {
        let internal = json!({ "id": "j", "type": "internal", "x": 100, "y": 0, "pressure": 150000, "temperature": 293, "volume": 0.1 });
        let mut flat = base(
            vec![
                bnd("in", 0.0, 200000.0),
                internal,
                bnd("out", 200.0, 100000.0),
            ],
            vec![pipe("b1", "in", "j"), pipe("b2", "j", "out")],
            None,
        );
        flat["settings"] =
            json!({ "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 });
        let mut grouped = flat.clone();
        grouped["groups"] = json!([{ "id": "G1", "label": "Subgroup", "x": 50, "y": 50 }]);
        grouped["nodes"][0]["group"] = "G1".into();
        grouped["nodes"][1]["group"] = "G1".into();

        let (f, g) = (steady(&cfg(flat)), steady(&cfg(grouped)));
        assert!(g.converged);
        assert!(f.converged);
        let close =
            |a: f64, b: f64, what: &str| assert!((a - b).abs() < 5e-13, "{what}: {a} vs {b}");

        let mut fn_ids: Vec<&NodeId> = f.nodes.keys().collect();
        let mut gn_ids: Vec<&NodeId> = g.nodes.keys().collect();
        fn_ids.sort();
        gn_ids.sort();
        assert_eq!(gn_ids, fn_ids);
        for id in fn_ids {
            close(g.nodes[id].pressure, f.nodes[id].pressure, id.as_str());
            close(
                g.nodes[id].temperature,
                f.nodes[id].temperature,
                id.as_str(),
            );
            close(g.nodes[id].density, f.nodes[id].density, id.as_str());
        }
        let mut fb: Vec<&BranchId> = f.branches.keys().collect();
        let mut gb: Vec<&BranchId> = g.branches.keys().collect();
        fb.sort();
        gb.sort();
        assert_eq!(gb, fb);
        for id in fb {
            close(g.branches[id].mdot, f.branches[id].mdot, id.as_str());
            close(
                g.branches[id].velocity,
                f.branches[id].velocity,
                id.as_str(),
            );
            close(g.branches[id].d_p, f.branches[id].d_p, id.as_str());
            close(
                g.branches[id].reynolds,
                f.branches[id].reynolds,
                id.as_str(),
            );
        }
    }
}

mod groups_persistence_round_trip {
    use super::*;

    #[test]
    fn save_load_preserves_groups_and_node_memberships() {
        let config = base(
            vec![
                with_group(bnd("A", 0.0, 101325.0), "G1"),
                bnd("B", 100.0, 100000.0),
            ],
            vec![pipe("b1", "A", "B")],
            Some(json!([{ "id": "G1", "label": "Sub", "x": 50, "y": 50 }])),
        );
        // JSON form (what the TS test round-tripped)
        let loaded = to_json(&decode_network_config(&config).unwrap());
        assert_eq!(loaded["groups"].as_array().unwrap().len(), 1);
        assert_eq!(loaded["groups"][0]["id"], "G1");
        assert_eq!(loaded["groups"][0]["label"], "Sub");
        assert_eq!(loaded["nodes"][0]["group"], "G1");
        assert!(loaded["nodes"][1].get("group").is_none());

        // `.fn` text form (the Rust save format)
        let text = serialize_text(&decode_network_config(&config).unwrap());
        let parsed = parse_text(&text);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let back = to_json(&parsed.config.unwrap());
        assert_eq!(back["groups"], loaded["groups"]);
        assert_eq!(back["nodes"][0]["group"], "G1");
        assert!(back["nodes"][1].get("group").is_none());
    }
}
