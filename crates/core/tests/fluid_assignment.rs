//! `fluid_assignment` — which fluid serves node/branch X.
//!
//! Ports the standalone-factory cases of `coreCleanup.test.ts` ("standalone
//! factory rejects unknown ids too") and `multiFluid.test.ts` ("standalone
//! factory without maps is identity-backed"); the cases that go through the
//! solver context (`ctx.fluidAssignment…`, `buildSolverContext`) stay with the
//! solver port (see docs/dev/porting-record.md). The spec helpers (`resolve_fluid_spec`, …)
//! have no dedicated TypeScript test (they are exercised by the validators);
//! they are pinned here directly.

use openflume_core::config::decode_network_config;
use openflume_core::fluid_assignment::{
    FluidAssignmentError, FluidAssignmentMaps, create_fluid_assignment, each_fluid_spec,
    network_has_named_fluid_assignment, network_uses_real_fluid, resolve_fluid_spec,
    resolve_named_fluid_spec, resolved_fluid_name,
};
use openflume_core::schema::{FluidModelKind, NetworkConfig};
use serde_json::{Value, json};

/// Stand-in for a fluid model: identity is what the assignment promises.
#[derive(Debug, PartialEq)]
struct Model(&'static str);

mod identity_single_fluid {
    use super::*;

    #[test]
    fn standalone_factory_without_maps_is_identity_backed() {
        let assignment = create_fluid_assignment(Model("default"), ["n1"], ["b1"], None);
        let n = assignment.node("n1").unwrap();
        let b = assignment.branch("b1").unwrap();
        assert!(std::ptr::eq(n, assignment.default_fluid()));
        assert!(std::ptr::eq(b, assignment.default_fluid()));
    }

    #[test]
    fn an_empty_maps_value_keeps_the_identity_behaviour() {
        let assignment = create_fluid_assignment(
            Model("default"),
            ["n1"],
            ["b1"],
            Some(FluidAssignmentMaps::default()),
        );
        assert!(std::ptr::eq(
            assignment.node("n1").unwrap(),
            assignment.default_fluid()
        ));
    }

    #[test]
    fn standalone_factory_rejects_unknown_ids() {
        let assignment = create_fluid_assignment(Model("default"), ["n1"], ["b1"], None);
        let e = assignment.node("n2").unwrap_err();
        assert_eq!(e, FluidAssignmentError::UnknownNode("n2".into()));
        assert_eq!(e.to_string(), "FluidAssignment: unknown node \"n2\"");
        let e = assignment.branch("b2").unwrap_err();
        assert_eq!(e, FluidAssignmentError::UnknownBranch("b2".into()));
        assert_eq!(e.to_string(), "FluidAssignment: unknown branch \"b2\"");
    }
}

mod named_fluids {
    use super::*;

    fn two_fluid_assignment() -> openflume_core::fluid_assignment::FluidAssignment<Model> {
        let mut maps = FluidAssignmentMaps::default();
        maps.named.insert("oil".into(), Model("oil"));
        maps.node_fluid.insert("o_in".into(), "oil".into());
        maps.node_fluid.insert("o_j".into(), "oil".into());
        // A dangling named ref falls back to the default.
        maps.node_fluid.insert("ghost_ref".into(), "nope".into());
        maps.branch_from.insert("o1".into(), "o_in".into());
        maps.branch_from.insert("w1".into(), "w_in".into());
        create_fluid_assignment(
            Model("water"),
            ["w_in", "w_j", "o_in", "o_j", "ghost_ref"],
            ["o1", "w1", "g1"],
            Some(maps),
        )
    }

    #[test]
    fn nodes_resolve_to_their_named_fluid_or_the_default() {
        let a = two_fluid_assignment();
        assert_eq!(a.node("w_j").unwrap(), &Model("water"));
        assert!(std::ptr::eq(a.node("w_j").unwrap(), a.default_fluid()));
        assert_eq!(a.node("o_j").unwrap(), &Model("oil"));
        assert_eq!(a.node("ghost_ref").unwrap(), &Model("water"));
    }

    #[test]
    fn branches_inherit_the_fluid_of_their_from_node() {
        let a = two_fluid_assignment();
        assert!(std::ptr::eq(
            a.branch("o1").unwrap(),
            a.node("o_in").unwrap()
        ));
        assert_eq!(a.branch("o1").unwrap(), &Model("oil"));
        assert_eq!(a.branch("w1").unwrap(), &Model("water"));
        // No from-node entry: default.
        assert_eq!(a.branch("g1").unwrap(), &Model("water"));
    }
}

fn config_with(fluids: Option<Value>, node_fluid: Option<&str>) -> NetworkConfig {
    let mut node = json!({ "id": "n", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 });
    if let Some(f) = node_fluid {
        node["fluid"] = json!(f);
    }
    let mut raw = json!({
        "meta": { "name": "f", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [node],
        "branches": [],
    });
    if let Some(f) = fluids {
        raw["fluids"] = f;
    }
    decode_network_config(&raw).unwrap()
}

mod spec_helpers {
    use super::*;

    fn multi() -> NetworkConfig {
        config_with(
            Some(json!({
                "gas": { "model": "idealGas", "preset": "air" },
                "n2": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
            })),
            Some("gas"),
        )
    }

    #[test]
    fn resolved_fluid_name_treats_empty_as_default() {
        let c = config_with(None, Some("gas"));
        assert_eq!(resolved_fluid_name(&c.nodes[0]), Some("gas"));
        let c = config_with(None, Some(""));
        assert_eq!(resolved_fluid_name(&c.nodes[0]), None);
        let c = config_with(None, None);
        assert_eq!(resolved_fluid_name(&c.nodes[0]), None);
    }

    #[test]
    fn resolve_fluid_spec_picks_the_named_spec_and_falls_back_to_the_default() {
        let c = multi();
        assert_eq!(
            resolve_fluid_spec(&c, &c.nodes[0]).model,
            FluidModelKind::IdealGas
        );
        let dangling = config_with(Some(json!({})), Some("missing"));
        assert_eq!(
            resolve_fluid_spec(&dangling, &dangling.nodes[0]).model,
            FluidModelKind::Incompressible
        );
        let plain = config_with(None, None);
        assert_eq!(
            resolve_fluid_spec(&plain, &plain.nodes[0]).model,
            FluidModelKind::Incompressible
        );
        assert_eq!(
            resolve_named_fluid_spec(&c, Some("n2")).model,
            FluidModelKind::RealFluid
        );
        assert_eq!(
            resolve_named_fluid_spec(&c, None).model,
            FluidModelKind::Incompressible
        );
    }

    #[test]
    fn each_fluid_spec_lists_default_then_named_in_map_order() {
        let c = multi();
        let names: Vec<Option<&str>> = each_fluid_spec(&c).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, [None, Some("gas"), Some("n2")]);
    }

    #[test]
    fn network_has_named_fluid_assignment_checks_the_map_and_node_references() {
        assert!(network_has_named_fluid_assignment(&multi()));
        assert!(!network_has_named_fluid_assignment(&config_with(
            None, None
        )));
        assert!(!network_has_named_fluid_assignment(&config_with(
            Some(json!({})),
            None
        )));
        assert!(network_has_named_fluid_assignment(&config_with(
            Some(json!({})),
            Some("x")
        )));
    }

    #[test]
    fn network_uses_real_fluid_looks_at_the_default_and_every_named_spec() {
        assert!(network_uses_real_fluid(&multi()));
        assert!(!network_uses_real_fluid(&config_with(None, None)));
        let mut c = config_with(None, None);
        c.fluid.model = FluidModelKind::RealFluid;
        assert!(network_uses_real_fluid(&c));
    }
}

mod solver_context_cases {
    use openflume_core::config::decode_network_config;
    use openflume_core::solver::build_solver_context;
    use serde_json::json;
    use std::sync::Arc;

    /// coreCleanup.test.ts › FluidAssignment: a single-fluid network is
    /// single-fluid-backed (every lookup returns the context fluid itself)
    /// and unknown ids fail loudly.  (The two-loop heat exchanger's distinct
    /// continua are asserted in `multi_fluid.rs`.)
    #[test]
    fn context_fluid_assignment_returns_the_context_fluid_and_fails_loudly_on_unknown_ids() {
        let c = decode_network_config(&json!({
            "meta": { "name": "t", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 50 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                { "id": "M", "type": "internal", "x": 1, "y": 0, "pressure": 1.5e5, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [
                { "id": "r1", "from": "A", "to": "M", "component": { "type": "resistance", "k": 1, "area": 1e-3 } },
                { "id": "r2", "from": "M", "to": "B", "component": { "type": "resistance", "k": 1, "area": 1e-3 } }
            ]
        }))
        .unwrap();
        let ctx = build_solver_context(&c).unwrap();
        let fa = &ctx.fluid_assignment;
        for b in ["r1", "r2"] {
            assert!(Arc::ptr_eq(fa.branch(b).unwrap(), &ctx.fluid));
        }
        for n in ["A", "M"] {
            assert!(Arc::ptr_eq(fa.node(n).unwrap(), &ctx.fluid));
        }
        assert!(
            fa.branch("ghost")
                .unwrap_err()
                .to_string()
                .contains("unknown branch \"ghost\"")
        );
        assert!(
            fa.node("ghost")
                .unwrap_err()
                .to_string()
                .contains("unknown node \"ghost\"")
        );
    }
}
