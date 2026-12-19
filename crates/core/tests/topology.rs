//! Core topology endpoint rules.
//!
//! The "topology consistency with validateNetwork" block compares these rules
//! with the structural errors of network validation.

use ConductorKind::{Conduction, Convection, HeatPipe, Radiation, Thermoelectric};
use openflume_core::topology::{
    CONDUCTOR_KINDS, ConductorKind, EndpointClass, TopologyModel, can_start_conductor,
    can_start_fluid_branch, classify_endpoint, compatible_conductor_kinds,
    compatible_conductor_node_ids, conductor_endpoint_error, create_topology_model,
    fluid_branch_endpoint_error, is_fluid_node, is_thermal_node,
};

fn model() -> TopologyModel {
    create_topology_model(["f1", "f2"], ["s1", "a1"])
}

mod core_topology_endpoint_classification {
    use super::*;

    #[test]
    fn classifies_fluid_thermal_and_missing_endpoints() {
        let model = model();
        assert_eq!(classify_endpoint(&model, "f1"), EndpointClass::Fluid);
        assert_eq!(classify_endpoint(&model, "s1"), EndpointClass::Thermal);
        assert_eq!(classify_endpoint(&model, "a1"), EndpointClass::Thermal);
        assert_eq!(classify_endpoint(&model, "ghost"), EndpointClass::Missing);
        assert!(is_fluid_node(&model, "f2"));
        assert!(!is_fluid_node(&model, "s1"));
        assert!(is_thermal_node(&model, "a1"));
        assert!(!is_thermal_node(&model, "f1"));
    }

    #[test]
    fn accepts_arrays_sets_or_generators_as_id_sources() {
        let ids = std::iter::once("g1");
        let set: std::collections::HashSet<&str> = ["t1"].into_iter().collect();
        let m = create_topology_model(ids, set);
        assert!(is_fluid_node(&m, "g1"));
        assert!(is_thermal_node(&m, "t1"));
    }
}

mod core_topology_connection_rules {
    use super::*;

    #[test]
    fn allows_fluid_branches_only_between_two_different_fluid_nodes() {
        let model = model();
        assert_eq!(fluid_branch_endpoint_error(&model, "f1", "f2"), None);
        assert!(
            fluid_branch_endpoint_error(&model, "f1", "f1")
                .unwrap()
                .contains("different fluid nodes")
        );
        assert!(
            fluid_branch_endpoint_error(&model, "f1", "s1")
                .unwrap()
                .contains("only fluid nodes")
        );
        assert!(
            fluid_branch_endpoint_error(&model, "ghost", "f1")
                .unwrap()
                .contains("only fluid nodes")
        );
        assert!(can_start_fluid_branch(&model, "f1"));
        assert!(!can_start_fluid_branch(&model, "s1"));
    }

    #[test]
    fn applies_the_conductor_endpoint_matrix_conduction_convection_radiation() {
        let model = model();
        // conduction/radiation: thermal ↔ thermal
        for kind in [Conduction, Radiation] {
            assert_eq!(conductor_endpoint_error(&model, kind, "s1", "a1"), None);
            assert!(
                conductor_endpoint_error(&model, kind, "s1", "f1")
                    .unwrap()
                    .contains("two solid or ambient")
            );
            assert!(
                conductor_endpoint_error(&model, kind, "f1", "f2")
                    .unwrap()
                    .contains("two solid or ambient")
            );
            assert!(
                conductor_endpoint_error(&model, kind, "s1", "s1")
                    .unwrap()
                    .contains("two different nodes")
            );
            assert!(can_start_conductor(&model, kind, "s1"));
            assert!(!can_start_conductor(&model, kind, "f1"));
        }
        // convection: exactly one fluid + one thermal
        assert_eq!(
            conductor_endpoint_error(&model, Convection, "f1", "s1"),
            None
        );
        assert_eq!(
            conductor_endpoint_error(&model, Convection, "a1", "f2"),
            None
        );
        assert!(
            conductor_endpoint_error(&model, Convection, "f1", "f2")
                .unwrap()
                .contains("exactly one fluid")
        );
        assert!(
            conductor_endpoint_error(&model, Convection, "s1", "a1")
                .unwrap()
                .contains("exactly one fluid")
        );
        assert!(can_start_conductor(&model, Convection, "f1"));
        assert!(can_start_conductor(&model, Convection, "s1"));
    }

    #[test]
    fn error_strings_are_the_exact_ui_contract() {
        let model = model();
        assert_eq!(
            fluid_branch_endpoint_error(&model, "f1", "f1"),
            Some("A fluid branch requires two different fluid nodes")
        );
        assert_eq!(
            fluid_branch_endpoint_error(&model, "f1", "s1"),
            Some("Fluid branches can connect only fluid nodes")
        );
        assert_eq!(
            conductor_endpoint_error(&model, Conduction, "s1", "s1"),
            Some("A thermal conductor requires two different nodes")
        );
        assert_eq!(
            conductor_endpoint_error(&model, Convection, "f1", "f2"),
            Some("Convection requires exactly one fluid node and one solid or ambient node")
        );
        assert_eq!(
            conductor_endpoint_error(&model, Conduction, "f1", "s1"),
            Some("Conduction requires two solid or ambient nodes")
        );
        assert_eq!(
            conductor_endpoint_error(&model, Radiation, "f1", "s1"),
            Some("Radiation requires two solid or ambient nodes")
        );
    }

    #[test]
    fn lists_compatible_node_ids_fluid_ids_first_and_kinds() {
        let model = model();
        assert_eq!(
            compatible_conductor_node_ids(&model, Convection, "f1"),
            ["s1", "a1"]
        );
        assert_eq!(
            compatible_conductor_node_ids(&model, Conduction, "s1"),
            ["a1"]
        );
        assert_eq!(compatible_conductor_kinds(&model, "f1", "s1"), [Convection]);
        assert_eq!(
            compatible_conductor_kinds(&model, "s1", "a1"),
            [Conduction, Radiation, HeatPipe, Thermoelectric]
        );
        assert_eq!(compatible_conductor_kinds(&model, "f1", "f2"), []);
        assert_eq!(
            CONDUCTOR_KINDS,
            [Conduction, Convection, Radiation, HeatPipe, Thermoelectric]
        );
    }

    #[test]
    fn kinds_serialise_as_the_lowercase_schema_names() {
        assert_eq!(
            serde_json::to_string(&Convection).unwrap(),
            "\"convection\""
        );
        assert_eq!(
            serde_json::from_str::<ConductorKind>("\"radiation\"").unwrap(),
            Radiation
        );
        assert_eq!(Conduction.to_string(), "conduction");
    }
}

/// Topology ↔ validate consistency: for every endpoint combination and
/// conductor kind, the pure topology rule allows the connection iff core
/// validation reports no structural endpoint error for it.
mod topology_consistency_with_validate_network {
    use super::*;
    use openflume_core::config::decode_network_config;
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    fn base() -> Value {
        json!({
            "meta": { "name": "topo", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 20 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                { "id": "f2", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "solidNodes": [
                { "id": "s1", "type": "solid", "x": 0, "y": 100, "temperature": 300 },
                { "id": "a1", "type": "ambient", "x": 100, "y": 100, "temperature": 290 },
            ],
            "branches": [],
        })
    }

    fn conductor_type(kind: ConductorKind) -> Value {
        match kind {
            Conduction => json!({ "kind": "conduction", "k": 10, "area": 0.01, "length": 0.1 }),
            Convection => json!({ "kind": "convection", "h": 100, "area": 0.01 }),
            Radiation => {
                json!({ "kind": "radiation", "emissivity": 0.8, "area": 0.01, "viewFactor": 0.5 })
            }
            HeatPipe => json!({
                "kind": "heatPipe", "fluid": "water", "wickType": "custom",
                "evaporatorLength": 0.05, "adiabaticLength": 0.1, "condenserLength": 0.05,
                "outerDiameter": 0.006, "wallThickness": 0.0003, "wallConductivity": 390,
                "wickThickness": 0.0005, "permeability": 1e-10, "poreRadius": 5e-5,
                "wickEffectiveConductivity": 40
            }),
            Thermoelectric => json!({
                "kind": "thermoelectric", "seebeck": 0.05, "resistance": 2, "conductance": 0.5,
                "current": 2
            }),
        }
    }

    const ENDPOINT_IDS: [&str; 5] = ["f1", "f2", "s1", "a1", "ghost"];

    /// `/Conductor c1 (references missing node|must connect two different
    /// nodes)|conduction endpoints must be|convection must have exactly one
    /// fluid endpoint|radiation endpoints must be/`
    fn structural_conductor_error(e: &str) -> bool {
        e.contains("Conductor c1 references missing node")
            || e.contains("Conductor c1 must connect two different nodes")
            || e.contains("conduction endpoints must be")
            || e.contains("convection must have exactly one fluid endpoint")
            || e.contains("radiation endpoints must be")
            || e.contains("heatPipe endpoints must be")
            || e.contains("thermoelectric endpoints must be")
    }

    /// `/Branch b1 (references missing node|must connect two different fluid
    /// nodes)/`
    fn structural_branch_error(e: &str) -> bool {
        e.contains("Branch b1 references missing node")
            || e.contains("Branch b1 must connect two different fluid nodes")
    }

    fn structural(config: Value, test: fn(&str) -> bool) -> Vec<String> {
        validate_network(&decode_network_config(&config).unwrap())
            .into_iter()
            .filter(|e| test(e))
            .collect()
    }

    #[test]
    fn conductor_endpoint_matrix_matches_validate_network_structural_errors() {
        let model = model();
        for from in ENDPOINT_IDS {
            for to in ENDPOINT_IDS {
                for kind in CONDUCTOR_KINDS {
                    let topo_error = conductor_endpoint_error(&model, kind, from, to);
                    let mut config = base();
                    config["conductors"] = json!([
                        { "id": "c1", "from": from, "to": to, "type": conductor_type(kind) }
                    ]);
                    let structural = structural(config, structural_conductor_error);
                    if topo_error.is_none() {
                        assert!(
                            structural.is_empty(),
                            "{kind} {from}→{to} should be allowed: {structural:?}"
                        );
                    } else {
                        assert!(
                            !structural.is_empty(),
                            "{kind} {from}→{to} should be rejected"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fluid_branch_endpoint_rule_matches_validate_network_structural_errors() {
        let model = model();
        for from in ENDPOINT_IDS {
            for to in ENDPOINT_IDS {
                let topo_error = fluid_branch_endpoint_error(&model, from, to);
                let mut config = base();
                config["branches"] = json!([{
                    "id": "b1", "from": from, "to": to,
                    "component": { "type": "orifice", "area": 1e-3, "cd": 0.6 },
                }]);
                let structural = structural(config, structural_branch_error);
                if topo_error.is_none() {
                    assert!(
                        structural.is_empty(),
                        "branch {from}→{to} should be allowed: {structural:?}"
                    );
                } else {
                    assert!(
                        !structural.is_empty(),
                        "branch {from}→{to} should be rejected"
                    );
                }
            }
        }
    }
}
