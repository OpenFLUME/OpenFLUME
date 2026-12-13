//! `Param` serde and the `ResolvedNetworkConfig` guarantee.

use openflume_core::config::decode_network_config;
use openflume_core::schema::{
    BranchComponent, ConductionK, ConductorType, NetworkConfig, OptParamExt, Param, ParamSlot,
    ResolvedNetworkConfig, SolidPropertySpec,
};
use serde_json::json;

fn config_with_formulas() -> NetworkConfig {
    decode_network_config(&json!({
        "meta": { "name": "p", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 10 },
        "fluid": { "model": "incompressible" },
        "nodes": [
            { "id": "n1", "type": "internal", "x": 0, "y": 0, "volume": { "expr": "2 * 3" },
              "position": { "z": { "expr": "1" } } },
        ],
        "solidNodes": [{ "id": "s", "type": "solid", "x": 0, "y": 0, "temperature": 300 }],
        "conductors": [{
            "id": "c", "from": "s", "to": "n1",
            "type": { "kind": "conduction", "k": { "expr": "10" }, "area": 1, "length": { "expr": "0.5" } },
        }],
        "branches": [{
            "id": "p", "from": "n1", "to": "n1",
            "component": { "type": "pipe", "length": { "expr": "4" }, "diameter": 0.1, "roughness": 0 },
        }],
    }))
    .unwrap()
}

#[test]
fn param_serialises_as_number_or_formula_object() {
    assert_eq!(serde_json::to_string(&Param::Value(1.5)).unwrap(), "1.5");
    assert_eq!(
        serde_json::to_string(&Param::expr("a + 1")).unwrap(),
        r#"{"expr":"a + 1"}"#
    );
    assert_eq!(
        serde_json::from_str::<Param>("2").unwrap(),
        Param::Value(2.0)
    );
    assert_eq!(
        serde_json::from_str::<Param>(r#"{"expr":"x"}"#).unwrap(),
        Param::expr("x")
    );
    for bad in [
        r#""x""#,
        "null",
        r#"{"expr":1}"#,
        r#"{"expr":"x","y":1}"#,
        "{}",
        "[]",
        "true",
    ] {
        assert!(serde_json::from_str::<Param>(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_config_with_formulas_cannot_become_resolved() {
    let err = ResolvedNetworkConfig::new(config_with_formulas()).unwrap_err();
    assert_eq!(err.path, "node 'n1'.volume");
    assert_eq!(err.expr, "2 * 3");
}

#[test]
fn visits_every_formula_with_its_binding_path() {
    let mut config = config_with_formulas();
    let mut seen = Vec::new();
    config.visit_params_mut(&mut |path, slot| {
        if let Some(expr) = slot.formula() {
            seen.push((path.to_string(), expr.to_string()));
        }
    });
    assert_eq!(
        seen,
        [
            ("node 'n1'.volume", "2 * 3"),
            ("node 'n1'.position.z", "1"),
            ("branch 'p'.length", "4"),
            ("conductor 'c'.length", "0.5"),
            ("conductor 'c'.k", "10"),
        ]
        .map(|(p, e)| (p.to_string(), e.to_string()))
    );
}

#[test]
fn substituting_values_yields_a_resolved_config_with_infallible_accessors() {
    let mut config = config_with_formulas();
    config.visit_params_mut(&mut |_, mut slot: ParamSlot<'_>| {
        if slot.formula().is_some() {
            slot.set_value(7.0);
        }
    });
    let resolved = ResolvedNetworkConfig::new(config).expect("no formula left");
    // Derefs to the config.
    assert_eq!(resolved.nodes.len(), 1);
    assert_eq!(resolved.nodes[0].volume.resolved(), Some(7.0));
    match &resolved.branches[0].component {
        BranchComponent::Pipe {
            length, diameter, ..
        } => {
            assert_eq!(length.resolved(), 7.0);
            assert_eq!(diameter.resolved(), 0.1);
        }
        other => panic!("{other:?}"),
    }
    match &resolved.conductors.as_ref().unwrap()[0].spec {
        ConductorType::Conduction { k, .. } => {
            assert_eq!(k, &ConductionK::Property(SolidPropertySpec::Constant(7.0)));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
#[should_panic(expected = "unresolved formula parameter")]
fn reading_an_unresolved_param_is_an_invariant_violation() {
    let _ = Param::expr("x").resolved();
}
