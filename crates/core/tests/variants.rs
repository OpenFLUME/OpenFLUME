//! Port of `src/core/__tests__/variants.test.ts` — apply/diff over sparse
//! variant patches.
//!
//! The contract worth defending is the round trip: whatever the editor
//! produces while a variant is active must survive being recorded as a patch
//! and re-resolved. Everything else here guards the ways a patch can go stale
//! as the base network changes underneath it.
//!
//! The TypeScript deletion marker had two spellings (`null` and in-memory
//! `undefined`); JSON has only `null`, so the "explicit undefined" tests
//! exercise the `null` marker.

use indexmap::IndexMap;
use openflume_core::config::decode_network_config;
use openflume_core::schema::{
    BranchComponent, ClosureParams, FluidModelKind, FluidPreset, FluidSpec, Group, LogicRule,
    NetworkConfig, Note, Param, SolidKind, SolveMode, SpeciesConfig, VariantSpec,
};
use openflume_core::variants::{
    VariantError, apply_variant, count_variant_changes, describe_variant_changes, diff_variant,
    diff_variant_checked, resolve_variant,
};
use serde_json::json;

fn base() -> NetworkConfig {
    decode_network_config(&json!({
        "meta": { "name": "variants", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "x": 50, "y": 0, "pressure": 1.5e5,
              "temperature": 300, "volume": 0.01 },
            { "id": "out", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "branches": [
            { "id": "p1", "from": "in", "to": "mid",
              "component": { "type": "pipe", "length": 2, "diameter": 0.03, "roughness": 1e-5 } },
            { "id": "p2", "from": "mid", "to": "out",
              "component": { "type": "pipe", "length": 3, "diameter": 0.03, "roughness": 1e-5 } },
        ],
        "solidNodes": [
            { "id": "w1", "type": "solid", "x": 0, "y": 60, "temperature": 350, "mass": 1, "cp": 500 },
        ],
        "conductors": [
            { "id": "c1", "from": "w1", "to": "mid",
              "type": { "kind": "convection", "h": 1000, "area": 0.1 } },
        ],
    }))
    .expect("base decodes")
}

fn spec(patch: serde_json::Value) -> VariantSpec {
    serde_json::from_value(json!({ "id": "v", "name": "V", "patch": patch })).unwrap()
}

/// Round-trip helper: record `next` as a patch, then resolve it back.
fn round_trip(from: &NetworkConfig, next: &NetworkConfig) -> NetworkConfig {
    let patch = diff_variant(from, next);
    apply_variant(
        from,
        Some(&VariantSpec {
            id: "v".into(),
            name: "V".into(),
            patch,
        }),
    )
    .expect("patch resolves")
}

fn pipe(length: f64, diameter: f64) -> BranchComponent {
    BranchComponent::Pipe {
        length: Param::Value(length),
        diameter: Param::Value(diameter),
        roughness: Param::Value(1e-5),
        elevation_change: None,
        inertia: None,
        friction_factor: None,
        diameter_out: None,
    }
}

fn temperature(config: &NetworkConfig, node: usize) -> Option<f64> {
    config.nodes[node].temperature.as_ref().map(Param::resolved)
}

mod resolve_variant_tests {
    use super::*;

    #[test]
    fn returns_the_base_network_minus_variants_with_no_patch() {
        let mut b = base();
        b.variants = Some(vec![VariantSpec {
            id: "v".into(),
            name: "V".into(),
            patch: None,
        }]);
        let resolution = resolve_variant(&b, None).unwrap();
        assert!(resolution.config.variants.is_none());
        assert!(resolution.dangling_ids.is_empty());
        assert_eq!(resolution.config.nodes, b.nodes);
    }

    #[test]
    fn merges_settings_field_wise_and_replaces_the_fluid_whole() {
        let s = spec(json!({
            "settings": { "tolerance": 1e-9 },
            "fluid": { "model": "idealGas", "preset": "air" },
        }));
        let out = apply_variant(&base(), Some(&s)).unwrap();
        assert_eq!(out.settings.tolerance, 1e-9);
        // Untouched settings survive the merge.
        assert_eq!(out.settings.max_iterations, 200);
        assert_eq!(
            out.fluid,
            FluidSpec {
                model: FluidModelKind::IdealGas,
                preset: Some(FluidPreset::Air),
                params: None,
            }
        );
    }

    #[test]
    fn overrides_entity_fields_without_disturbing_the_others() {
        let s = spec(json!({ "nodes": { "in": { "temperature": 250 } } }));
        let out = apply_variant(&base(), Some(&s)).unwrap();
        assert_eq!(temperature(&out, 0), Some(250.0));
        assert_eq!(out.nodes[0].pressure, Some(Param::Value(2e5)));
        assert_eq!(out.nodes[1], base().nodes[1]);
    }

    #[test]
    fn deletes_a_field_when_the_patch_records_a_null_marker() {
        let s = spec(json!({ "nodes": { "mid": { "volume": null } } }));
        let out = apply_variant(&base(), Some(&s)).unwrap();
        assert!(out.nodes[1].volume.is_none());
    }

    #[test]
    fn adds_and_removes_elements() {
        let s = spec(json!({
            "removed": ["p2"],
            "added": { "branches": [{
                "id": "bypass", "from": "mid", "to": "out",
                "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 },
            }] },
        }));
        let out = apply_variant(&base(), Some(&s)).unwrap();
        let ids: Vec<_> = out.branches.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids, ["p1", "bypass"]);
    }

    #[test]
    fn removing_a_node_takes_its_incident_branches_and_conductors_with_it() {
        let s = spec(json!({ "removed": ["mid"] }));
        let out = apply_variant(&base(), Some(&s)).unwrap();
        let ids: Vec<_> = out.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["in", "out"]);
        // p1 and p2 both touched `mid`; c1 tied a wall to it.
        assert!(out.branches.is_empty());
        assert_eq!(out.conductors, Some(vec![]));
    }

    #[test]
    fn skips_dangling_patch_targets_and_reports_them_instead_of_failing() {
        let s = spec(json!({
            "nodes": { "ghost": { "temperature": 250 }, "in": { "temperature": 260 } },
            "removed": ["alsoGone"],
        }));
        let resolution = resolve_variant(&base(), Some(&s)).unwrap();
        assert!(resolution.dangling_ids.contains(&"ghost".to_string()));
        assert!(resolution.dangling_ids.contains(&"alsoGone".to_string()));
        // The reachable half of the patch still applies.
        assert_eq!(temperature(&resolution.config, 0), Some(260.0));
    }

    #[test]
    fn never_mutates_the_base_config() {
        let b = base();
        let snapshot = b.clone();
        let s = spec(json!({ "nodes": { "in": { "temperature": 1 } }, "removed": ["p2"] }));
        apply_variant(&b, Some(&s)).unwrap();
        assert_eq!(b, snapshot);
    }

    #[test]
    fn the_checked_diff_agrees_with_the_plain_one() {
        let mut next = base();
        next.nodes[0].temperature = Some(Param::Value(350.0));
        assert_eq!(
            diff_variant_checked(&base(), &next).unwrap(),
            diff_variant(&base(), &next)
        );
        assert_eq!(diff_variant_checked(&base(), &base()).unwrap(), None);
    }

    #[test]
    fn reports_a_patch_that_resolves_to_an_invalid_network() {
        // A typed config cannot hold a string temperature; the TypeScript
        // version could not detect this at all.
        let s = spec(json!({ "nodes": { "in": { "temperature": "hot" } } }));
        let err = apply_variant(&base(), Some(&s)).unwrap_err();
        let VariantError::InvalidNetwork(decode) = err else {
            panic!("expected InvalidNetwork, got {err:?}");
        };
        assert_eq!(decode.path, "nodes[0].temperature");
    }
}

mod diff_variant_round_trip {
    use super::*;

    #[test]
    fn returns_none_when_nothing_changed() {
        assert!(diff_variant(&base(), &base()).is_none());
    }

    #[test]
    fn round_trips_a_settings_edit() {
        let mut next = base();
        next.settings.mode = SolveMode::Transient;
        next.settings.dt = Some(0.01);
        next.settings.end_time = Some(5.0);
        assert_eq!(round_trip(&base(), &next), next);
    }

    #[test]
    fn round_trips_an_entity_field_edit() {
        let mut next = base();
        next.nodes[0].temperature = Some(Param::Value(250.0));
        next.branches[1].component = pipe(9.0, 0.05);
        assert_eq!(round_trip(&base(), &next), next);
    }

    #[test]
    fn round_trips_a_deleted_optional_field() {
        let mut next = base();
        next.nodes[1].volume = None;
        let out = round_trip(&base(), &next);
        assert!(out.nodes[1].volume.is_none());
        assert_eq!(out, next);
    }

    #[test]
    fn round_trips_added_and_removed_elements() {
        let mut next = base();
        next.branches = vec![
            next.branches[0].clone(),
            serde_json::from_value(json!({
                "id": "bypass", "from": "mid", "to": "out",
                "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 },
            }))
            .unwrap(),
        ];
        next.nodes.push(
            serde_json::from_value(json!({
                "id": "extra", "type": "internal", "x": 150, "y": 0,
                "pressure": 1.2e5, "temperature": 300, "volume": 0.02,
            }))
            .unwrap(),
        );
        assert_eq!(round_trip(&base(), &next), next);
    }

    #[test]
    fn round_trips_a_thermal_edit_across_solids_and_conductors() {
        let mut next = base();
        next.solid_nodes.as_mut().unwrap()[0].temperature = Param::Value(400.0);
        next.conductors.as_mut().unwrap()[0].spec = serde_json::from_value(json!({
            "kind": "conduction", "k": 50, "area": 0.05, "length": 0.1,
        }))
        .unwrap();
        assert_eq!(round_trip(&base(), &next), next);
        assert_eq!(
            next.solid_nodes.as_ref().unwrap()[0].solid_type,
            SolidKind::Solid
        );
    }

    #[test]
    fn records_only_what_differs() {
        let mut next = base();
        next.nodes[0].temperature = Some(Param::Value(250.0));
        let patch = diff_variant(&base(), &next).unwrap();
        let nodes = patch.nodes.unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(
            serde_json::Value::Object(nodes["in"].clone()),
            json!({ "temperature": 250.0 })
        );
        assert!(patch.branches.is_none());
        assert!(patch.settings.is_none());
    }

    #[test]
    fn round_trips_a_deleted_optional_settings_field() {
        let mut from = base();
        from.settings.relaxation = Some(0.9);
        let mut next = base();
        next.settings.relaxation = None;
        let out = round_trip(&from, &next);
        assert!(out.settings.relaxation.is_none());
        assert_eq!(out, next);
    }

    #[test]
    fn round_trips_every_editable_top_level_document_field() {
        let mut next = base();
        next.closure_params = Some(ClosureParams {
            solid_cp_scale: Some(1.1),
            ..Default::default()
        });
        next.fluids = Some(IndexMap::from([(
            "coolant".to_string(),
            FluidSpec {
                model: FluidModelKind::IdealGas,
                preset: Some(FluidPreset::Air),
                params: None,
            },
        )]));
        next.species = Some(SpeciesConfig {
            names: vec!["N2".into(), "O2".into()],
            molecular_weights: vec![0.028, 0.032],
            cp: None,
            formation_enthalpy: None,
            viscosity: None,
            reactions: None,
        });
        next.registers = Some(IndexMap::from([("k".to_string(), 1.0)]));
        next.logic = Some(vec![LogicRule {
            id: "L1".into(),
            on: None,
            when: "t > 1".into(),
            set: Some(IndexMap::from([("k".to_string(), "2".to_string())])),
            stop: None,
            reason: None,
        }]);
        next.groups = Some(vec![Group {
            id: "g1".into(),
            label: "Group".into(),
            x: 0.0,
            y: 0.0,
        }]);
        next.notes = Some(vec![Note {
            id: "n1".into(),
            text: "hello".into(),
            x: 1.0,
            y: 2.0,
            width: None,
            height: None,
            group: None,
        }]);
        assert_eq!(round_trip(&base(), &next), next);
    }

    fn note_n1() -> Note {
        Note {
            id: "n1".into(),
            text: "hello".into(),
            x: 1.0,
            y: 2.0,
            width: None,
            height: None,
            group: None,
        }
    }

    #[test]
    fn round_trips_the_removal_of_a_top_level_document_field() {
        let mut from = base();
        from.notes = Some(vec![note_n1()]);
        from.registers = Some(IndexMap::from([("k".to_string(), 1.0)]));
        let next = base();
        let out = round_trip(&from, &next);
        assert!(out.notes.is_none());
        assert!(out.registers.is_none());
        assert_eq!(out, next);
    }

    #[test]
    fn routes_meta_to_the_base_rather_than_the_patch() {
        // The file's name and schema version identify the document; a variant
        // is an alternative network inside that document, not a new file.
        let mut next = base();
        next.meta.name = "renamed".into();
        assert!(diff_variant(&base(), &next).is_none());
    }

    #[test]
    fn survives_json_serialization_including_field_deletions() {
        // The .fn file and the runs sidecar both carry patches as JSON, so
        // deletions must use a JSON-safe marker.
        let mut from = base();
        from.notes = Some(vec![note_n1()]);
        let mut next = base();
        next.nodes[1].volume = None;
        next.settings.relaxation = None;
        let patch = diff_variant(&from, &next).unwrap();
        let text = serde_json::to_string(&patch).unwrap();
        let patch = serde_json::from_str(&text).unwrap();
        let out = apply_variant(
            &from,
            Some(&VariantSpec {
                id: "v".into(),
                name: "V".into(),
                patch: Some(patch),
            }),
        )
        .unwrap();
        assert!(out.nodes[1].volume.is_none());
        assert!(out.settings.relaxation.is_none());
        assert!(out.notes.is_none());
        assert_eq!(out, next);
    }

    #[test]
    fn still_honours_a_null_marker_recorded_in_memory() {
        let s = spec(json!({ "nodes": { "mid": { "volume": null } } }));
        let out = apply_variant(&base(), Some(&s)).unwrap();
        assert!(out.nodes[1].volume.is_none());
    }
}

mod variant_summaries {
    use super::*;

    #[test]
    fn counts_and_describes_each_change() {
        let s = spec(json!({
            "settings": { "tolerance": 1e-9 },
            "nodes": { "in": { "temperature": 250 } },
            "removed": ["p2"],
        }));
        assert_eq!(count_variant_changes(&s), 3);
        let lines = describe_variant_changes(&s);
        assert!(
            lines.contains(&"settings.tolerance = 1e-9".to_string()),
            "{lines:?}"
        );
        assert!(lines.contains(&"in: temperature".to_string()), "{lines:?}");
        assert!(lines.contains(&"removed p2".to_string()), "{lines:?}");
    }

    #[test]
    fn reports_an_unmodified_variant_as_zero_changes() {
        let empty = VariantSpec {
            id: "v".into(),
            name: "V".into(),
            patch: None,
        };
        assert_eq!(count_variant_changes(&empty), 0);
        assert!(describe_variant_changes(&empty).is_empty());
    }
}
