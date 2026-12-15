//! Unit tests for the NBS chilldown validation data module (port of
//! `nbsChilldown.test.ts`).
//!
//! Conversion checks are hand-verified:
//!   74.97 psia × 6894.757293 Pa/psi = 516,900 Pa   (≈ 517 kPa)
//!   (−411.06 °F − 32) × 5/9 + 273.15 = 27.006 K
//!   (−322.87 °F − 32) × 5/9 + 273.15 = 76.000 K    (subcooled LN2)
//!   141 ft × 0.3048 = 42.9768 m;  198 ft × 0.3048 = 60.3504 m

use openflume_core::math::DetMath;

mod support;

use openflume_validation::nbs_chilldown::*;
use serde_json::json;
use support::{assert_json_close, golden, to_json};

fn close(a: f64, b: f64, digits: i32) -> bool {
    (a - b).abs() < 10f64.dpowi(-digits) / 2.0
}

#[test]
fn psia_to_pa_exact_factor_and_hand_verified_cases() {
    assert!(close(PA_PER_PSI, 6894.757293168, 9));
    assert!(close(psia_to_pa(74.97), 516900.0, 0)); // 74.97 psi = 516.9 kPa
    assert!(close(psia_to_pa(1.0), 6894.757, 3));
}

#[test]
fn deg_f_to_k_hand_verified_cases() {
    assert!(close(deg_f_to_k(32.0), 273.15, 6));
    assert!(close(deg_f_to_k(-411.06), 27.006, 2)); // sat LH2 @ 74.97 psia → 27.0 K
    assert!(close(deg_f_to_k(-322.87), 76.0, 2)); // subcooled LN2 reference
    assert!(close(deg_f_to_k(-424.57), 19.5, 2)); // subcooled LH2 reference
    assert!(close(deg_f_to_k(-294.09), 91.989, 2)); // sat LN2 @ 61.74 psia
}

#[test]
fn ft_to_m_and_inch_to_m() {
    assert!(close(ft_to_m(200.0), 60.96, 9));
    assert!(close(ft_to_m(141.0), 42.9768, 4));
    assert!(close(ft_to_m(198.0), 60.3504, 4));
    assert!(close(inch_to_m(0.625), 0.015875, 9));
    assert!(close(inch_to_m(0.75), 0.01905, 9));
}

#[test]
fn rig_geometry_matches_the_published_geometry() {
    assert!(close(NBS_CHILLDOWN_RIG.length_m, 60.96, 9));
    assert!(close(NBS_CHILLDOWN_RIG.inner_diameter_m, 0.015875, 9));
    assert!(close(NBS_CHILLDOWN_RIG.outer_diameter_m, 0.01905, 9));
    const { assert!(NBS_CHILLDOWN_RIG.vacuum_jacketed) };
    assert_eq!(NBS_CHILLDOWN_RIG.material, "copper");
}

#[test]
fn stations_at_20_80_141_198_ft_primary_source_verified() {
    let xs: Vec<f64> = NBS_CHILLDOWN_RIG.stations.iter().map(|s| s.x_m).collect();
    assert_eq!(xs.len(), 4);
    assert!(close(xs[0], 6.096, 9));
    assert!(close(xs[1], 24.384, 9));
    assert!(close(xs[2], 42.98, 2));
    assert!(close(xs[3], 60.35, 2));
    // strictly ascending, all inside the line
    for i in 1..xs.len() {
        assert!(xs[i] > xs[i - 1]);
    }
    assert!(xs[3] < NBS_CHILLDOWN_RIG.length_m);
    assert!(close(station_x_m(Station::S4), 60.3504, 4));
    assert!(station_x_m_by_id(5).is_err());
}

#[test]
fn table6_contains_exactly_18_points_with_the_published_group_split() {
    use ChilldownFluid::{Lh2, Ln2};
    use InletCondition::{Saturated, Subcooled};
    assert_eq!(nbs_chilldown_data().len(), 18);
    assert_eq!(get_chilldown_points(Lh2, Saturated).len(), 4);
    assert_eq!(get_chilldown_points(Lh2, Subcooled).len(), 6);
    assert_eq!(get_chilldown_points(Ln2, Saturated).len(), 3);
    assert_eq!(get_chilldown_points(Ln2, Subcooled).len(), 5);
    let ids: std::collections::BTreeSet<&str> =
        nbs_chilldown_data().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), 18);
}

#[test]
fn table6_spot_checks_against_the_verified_transcription() {
    let sat = nbs_chilldown_data()
        .iter()
        .find(|p| p.id == "satLN2-P74.97")
        .unwrap();
    assert_eq!(sat.driving_pressure.psia, 74.97);
    assert!(close(sat.driving_pressure.pa, 516900.0, 0));
    assert_eq!(sat.saturation_temperature.unwrap().deg_f, -289.71);
    assert!(close(sat.saturation_temperature.unwrap().k, 94.422, 2));
    assert_eq!(sat.experimental_chilldown_time_s, 150.0);
    assert_eq!(sat.gfssp_predicted_chilldown_time_s, 160.0);

    let sub = nbs_chilldown_data()
        .iter()
        .find(|p| p.id == "subLN2-P36.75")
        .unwrap();
    assert!(close(sub.subcooled_at_temperature.unwrap().k, 76.0, 2));
    assert_eq!(sub.experimental_chilldown_time_s, 222.0);
    assert_eq!(sub.gfssp_predicted_chilldown_time_s, 250.0);
}

#[test]
fn table6_carries_provenance_and_uncertainty_on_every_point() {
    for p in nbs_chilldown_data() {
        assert!(p.provenance.source_table.contains("Table 6"));
        assert!(p.provenance.underlying_experiment.contains("NBS-9264"));
        assert!(p.uncertainty.time_s > 0.0);
        assert!(!p.uncertainty.basis.is_empty());
        assert!(!p.uncertainty.notes.is_empty());
    }
    assert!(NBS_CHILLDOWN_UNCERTAINTY_NOTES.len() >= 5);
}

#[test]
fn physical_trend_chilldown_time_strictly_decreases_with_driving_pressure() {
    for fluid in [ChilldownFluid::Lh2, ChilldownFluid::Ln2] {
        for cond in [InletCondition::Saturated, InletCondition::Subcooled] {
            let mut pts = get_chilldown_points(fluid, cond);
            pts.sort_by(|a, b| {
                a.driving_pressure
                    .pa
                    .partial_cmp(&b.driving_pressure.pa)
                    .unwrap()
            });
            for i in 1..pts.len() {
                assert!(
                    pts[i].experimental_chilldown_time_s < pts[i - 1].experimental_chilldown_time_s
                );
            }
        }
    }
}

#[test]
fn gfssp_published_predictions_are_within_20_percent_of_experiment() {
    for p in nbs_chilldown_data() {
        let err = (p.gfssp_predicted_chilldown_time_s - p.experimental_chilldown_time_s)
            / p.experimental_chilldown_time_s;
        assert!(err.abs() <= 0.2);
    }
}

#[test]
fn subcooling_reduces_chilldown_time_at_matched_pressure() {
    let subs = get_chilldown_points(ChilldownFluid::Ln2, InletCondition::Subcooled);
    for p_sat in get_chilldown_points(ChilldownFluid::Ln2, InletCondition::Saturated) {
        let p_sub = subs
            .iter()
            .find(|q| (q.driving_pressure.psia - p_sat.driving_pressure.psia).abs() < 0.02)
            .expect("matched subcooled row");
        assert!(p_sub.experimental_chilldown_time_s < p_sat.experimental_chilldown_time_s);
    }
}

#[test]
fn default_definition_is_station_4_knee_local_tsat_plus_15k() {
    assert_eq!(DEFAULT_CHILLDOWN_TIME_DEFINITION.station, Station::S4);
    assert_eq!(
        DEFAULT_CHILLDOWN_TIME_DEFINITION.threshold,
        ChilldownThreshold::AboveLocalTsat { margin_k: 15.0 }
    );
}

#[test]
fn traces_array_is_empty_but_has_the_explicit_drop_in_shape() {
    assert!(nbs_chilldown_traces().is_empty());
    // A conforming object is assignable (and round-trips through JSON).
    let example = DigitizedWallTempTrace {
        run_id: "nbs9264-fig12".into(),
        condition_id: Some("satLN2-P61.74".into()),
        station: Station::S4,
        times_s: vec![0.0, 10.0, 20.0],
        wall_temps_k: vec![300.0, 200.0, 95.0],
        provenance: TraceProvenance {
            source_doc: "NBS-9264".into(),
            figure: "Fig. 12".into(),
            page: Some(25),
        },
        digitization_method: "WebPlotDigitizer".into(),
        estimated_uncertainty: EstimatedUncertainty {
            time_s: Some(1.0),
            temp_k: Some(3.0),
            notes: Some(vec!["demo".into()]),
        },
    };
    assert_eq!(example.station, Station::S4);
    let v = to_json(&example);
    assert_eq!(v["station"], 4);
    let back: DigitizedWallTempTrace = serde_json::from_value(v).unwrap();
    assert_eq!(back, example);
}

#[test]
fn chilldown_horizon_is_three_times_the_measured_time_at_least_300_s() {
    assert_eq!(chilldown_horizon_s(30.0), 300.0);
    assert_eq!(chilldown_horizon_s(100.0), 300.0);
    assert_eq!(chilldown_horizon_s(101.0), 310.0);
    assert_eq!(chilldown_horizon_s(222.0), 670.0);
}

// ---- cross-check against the TypeScript module ------------------------------

#[test]
fn data_rig_and_constants_equal_the_typescript_module() {
    let g = golden("nbs_data.json");
    assert_json_close(&to_json(&nbs_chilldown_data()), &g["table6"], 0.0, "table6");
    let notes: Vec<&str> = g["uncertaintyNotes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert_eq!(notes, NBS_CHILLDOWN_UNCERTAINTY_NOTES);

    let r = &NBS_CHILLDOWN_RIG;
    let rig = json!({
        "lengthM": r.length_m, "lengthFt": r.length_ft,
        "innerDiameterM": r.inner_diameter_m, "innerDiameterIn": r.inner_diameter_in,
        "outerDiameterM": r.outer_diameter_m, "outerDiameterIn": r.outer_diameter_in,
        "material": r.material, "vacuumJacketed": r.vacuum_jacketed,
        "stations": r.stations.iter().map(|s| json!({"id": s.id.id(), "xM": s.x_m, "xFt": s.x_ft})).collect::<Vec<_>>(),
        "supplyDewarGal": r.supply_dewar_gal, "discharge": r.discharge,
        "provenance": {
            "sourceDoc": r.provenance.source_doc,
            "underlyingExperiment": r.provenance.underlying_experiment,
        },
    });
    assert_json_close(&rig, &g["rig"], 0.0, "rig");

    let c = &g["constants"];
    assert_eq!(c["paPerPsi"], PA_PER_PSI);
    let w = NBS_LINE_WALL_MODEL;
    assert_json_close(
        &json!({"endNodeLayout": w.end_node_layout, "endWallLumping": w.end_wall_lumping, "wallMaterial": w.wall_material}),
        &c["wallModel"],
        0.0,
        "wallModel",
    );
    let l = NBS_LINE_WALL_MODEL_LEGACY;
    assert_json_close(
        &json!({
            "endNodeLayout": l.end_node_layout, "inletWallCoupling": l.inlet_wall_coupling,
            "outletWallCoupling": l.outlet_wall_coupling, "endWallLumping": l.end_wall_lumping,
            "wallMaterial": l.wall_material,
        }),
        &c["wallModelLegacy"],
        0.0,
        "wallModelLegacy",
    );
    assert_json_close(
        &json!({
            "longitudinalInertia": NBS_LINE_FLOW_MODEL.longitudinal_inertia,
            "inletRestrictionK": NBS_LINE_FLOW_MODEL.inlet_restriction_k,
        }),
        &c["flowModel"],
        0.0,
        "flowModel",
    );
    assert_json_close(
        &json!({"LN2": NBS_TIME_STEP_S.ln2, "LH2": NBS_TIME_STEP_S.lh2}),
        &c["timeStep"],
        0.0,
        "dt",
    );
    assert_eq!(c["inletK"], NBS_INLET_RESTRICTION_K);
    assert_json_close(
        &json!(NBS_INLET_RESTRICTION_K_SENSITIVITY),
        &c["inletKSens"],
        0.0,
        "inletKSens",
    );
    assert_eq!(c["outletPa"], NBS_OUTLET_PRESSURE_PA);
    assert_eq!(c["documentedOutletPa"], NBS_DOCUMENTED_OUTLET_PRESSURE_PA);
    assert_json_close(
        &to_json(&DEFAULT_CHILLDOWN_TIME_DEFINITION),
        &c["defaultDefinition"],
        0.0,
        "definition",
    );
    for pair in c["horizons"].as_array().unwrap() {
        let (t, h) = (pair[0].as_f64().unwrap(), pair[1].as_f64().unwrap());
        assert_eq!(chilldown_horizon_s(t), h, "horizon of {t}");
    }
}
