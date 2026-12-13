//! Port of src/core/__tests__/topology.test.ts — core topology endpoint
//! rules.
//!
//! The "topology consistency with validateNetwork" block compares these rules
//! with the structural errors of network validation, which is ported later;
//! its cases are present but `#[ignore]`d (listed in PORTING.md).

use ConductorKind::{Conduction, Convection, Radiation};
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
            [Conduction, Radiation]
        );
        assert_eq!(compatible_conductor_kinds(&model, "f1", "f2"), []);
        assert_eq!(CONDUCTOR_KINDS, [Conduction, Convection, Radiation]);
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
    #[test]
    #[ignore = "pending: validate port"]
    fn conductor_endpoint_matrix_matches_validate_network_structural_errors() {
        // TS (topology.test.ts): base network with fluid boundary nodes f1/f2,
        // solid s1 and ambient a1; for from, to in [f1, f2, s1, a1, ghost] and
        // every CONDUCTOR_KINDS kind, build conductor c1 (conduction {k:10,
        // area:0.01, length:0.1}, convection {h:100, area:0.01}, radiation
        // {emissivity:0.8, area:0.01, viewFactor:0.5}), run validate_network
        // and keep errors matching
        //   /Conductor c1 (references missing node|must connect two different
        //   nodes)|conduction endpoints must be|convection must have exactly
        //   one fluid endpoint|radiation endpoints must be/.
        // conductor_endpoint_error(..) is None  <=>  no such structural error.
        unimplemented!("re-enable when `validate` lands");
    }

    #[test]
    #[ignore = "pending: validate port"]
    fn fluid_branch_endpoint_rule_matches_validate_network_structural_errors() {
        // TS: same base network, branch b1 (orifice {area:1e-3, cd:0.6}) over all
        // from/to pairs; structural errors are
        //   /Branch b1 (references missing node|must connect two different fluid nodes)/.
        // fluid_branch_endpoint_error(..) is None  <=>  no such structural error.
        unimplemented!("re-enable when `validate` lands");
    }
}
