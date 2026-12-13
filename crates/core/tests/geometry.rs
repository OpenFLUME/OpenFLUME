//! Port of `src/core/__tests__/geometry.test.ts`.

use std::borrow::Cow;

use openflume_core::config::decode_network_config;
use openflume_core::geometry::{derived_axial_position, with_derived_geometry};
use openflume_core::schema::{
    BranchComponent, ConductorType, CorrelationModel, NetworkConfig, Param,
};
use serde_json::{Value, json};

fn line_config(tee: bool, axial: Option<f64>) -> NetworkConfig {
    let mut nodes = vec![
        json!({ "id": "in", "type": "boundary", "x": 0, "y": 0,
                "position": { "x": 0, "z": 1 }, "pressure": 2e5, "temperature": 300 }),
        json!({ "id": "mid", "type": "internal", "x": 50, "y": 0,
                "position": { "x": 1, "z": 1 }, "pressure": 1.5e5, "temperature": 300, "volume": 1e-3 }),
        json!({ "id": "out", "type": "boundary", "x": 100, "y": 0,
                "position": { "x": 2, "z": 4 }, "pressure": 1e5, "temperature": 300 }),
    ];
    let pipe = |id: &str, from: &str, to: &str| {
        json!({ "id": id, "from": from, "to": to,
                "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } })
    };
    let mut branches = vec![pipe("p1", "in", "mid"), pipe("p2", "mid", "out")];
    if tee {
        nodes.push(json!({ "id": "side", "type": "boundary", "x": 50, "y": 80,
                           "position": { "x": 1, "y": 1 }, "pressure": 1e5, "temperature": 300 }));
        branches.push(pipe("p3", "mid", "side"));
    }
    let mut correlation = json!({ "model": "darrHartwig", "diameter": 0.02 });
    if let Some(a) = axial {
        correlation["axialPosition"] = json!(a);
    }
    let raw: Value = json!({
        "meta": { "name": "geom", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.1, "endTime": 1, "tolerance": 1e-6, "maxIterations": 50 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": nodes,
        "solidNodes": [{ "id": "wall", "type": "solid", "x": 50, "y": 40,
                         "position": { "x": 1 }, "temperature": 300, "mass": 2, "cp": 385 }],
        "conductors": [{ "id": "conv", "from": "mid", "to": "wall",
                         "type": { "kind": "convection", "area": 0.05, "correlation": correlation } }],
        "branches": branches,
    });
    decode_network_config(&raw).unwrap()
}

fn elevation(config: &NetworkConfig, id: &str) -> Option<f64> {
    match &config
        .branches
        .iter()
        .find(|b| b.id == id)
        .unwrap()
        .component
    {
        BranchComponent::Pipe {
            elevation_change, ..
        } => elevation_change.as_ref().map(Param::resolved),
        other => panic!("{other:?}"),
    }
}

fn correlation(config: &NetworkConfig) -> &openflume_core::schema::Correlation {
    match &config.conductors.as_ref().unwrap()[0].spec {
        ConductorType::Convection {
            correlation: Some(c),
            ..
        } => c,
        other => panic!("{other:?}"),
    }
}

mod with_derived_geometry_tests {
    use super::*;

    #[test]
    fn fills_pipe_elevation_change_from_position_z_when_unset() {
        let cfg = line_config(false, None);
        let next = with_derived_geometry(&cfg);
        assert_eq!(elevation(&next, "p2"), Some(3.0));
        assert_eq!(elevation(&next, "p1"), Some(0.0));
    }

    #[test]
    fn fills_convection_axial_position_from_the_unique_pipe_path() {
        let cfg = line_config(false, None);
        assert_eq!(derived_axial_position(&cfg, "conv"), Some(1.0));
        let next = with_derived_geometry(&cfg);
        assert_eq!(correlation(&next).axial_position, Some(Param::Value(1.0)));
    }

    #[test]
    fn validate_network_resolves_geometry_first_so_a_model_only_sweep_can_run_darr_hartwig() {
        // The TS assertion of "fills convection axialPosition…": a sweep that
        // only writes correlation.model can still run Darr–Hartwig on a
        // positioned line.
        let cfg = line_config(false, None);
        let axial: Vec<String> = openflume_core::validate::validate_network(&cfg)
            .into_iter()
            .filter(|e| e.contains("axialPosition"))
            .collect();
        assert_eq!(axial, Vec::<String>::new());
    }

    #[test]
    fn fills_tt_wf_segment_length_from_the_unique_incident_pipe_hop() {
        let mut cfg = line_config(false, None);
        if let ConductorType::Convection {
            correlation: Some(c),
            ..
        } = &mut cfg.conductors.as_mut().unwrap()[0].spec
        {
            c.model = CorrelationModel::TtWf;
        }
        let next = with_derived_geometry(&cfg);
        assert_eq!(correlation(&next).segment_length, Some(Param::Value(1.0)));
    }

    #[test]
    fn does_not_invent_axial_position_on_a_tee() {
        let cfg = line_config(true, None);
        assert_eq!(derived_axial_position(&cfg, "conv"), None);
        let next = with_derived_geometry(&cfg);
        assert_eq!(
            next.conductors.as_ref().unwrap()[0],
            cfg.conductors.as_ref().unwrap()[0]
        );
    }

    #[test]
    fn validate_network_reports_the_missing_axial_position_on_a_tee() {
        let cfg = line_config(true, None);
        assert!(
            openflume_core::validate::validate_network(&cfg)
                .iter()
                .any(|e| e.contains("axialPosition"))
        );
    }

    #[test]
    fn keeps_an_explicit_axial_position() {
        let cfg = line_config(false, Some(0.25));
        let next = with_derived_geometry(&cfg);
        assert_eq!(correlation(&next).axial_position, Some(Param::Value(0.25)));
    }

    #[test]
    fn returns_the_same_reference_when_nothing_is_derived() {
        let mut cfg = line_config(false, Some(1.0));
        for (i, z) in [(0usize, 0.0), (1, 3.0)] {
            if let BranchComponent::Pipe {
                elevation_change, ..
            } = &mut cfg.branches[i].component
            {
                *elevation_change = Some(Param::Value(z));
            }
        }
        // Rust form of reference identity: the borrowed variant.
        assert!(matches!(with_derived_geometry(&cfg), Cow::Borrowed(c) if std::ptr::eq(c, &cfg)));
    }
}
