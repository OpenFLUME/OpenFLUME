//! `build_chilldown_two_phase` against the configurations of the TypeScript
//! `buildChilldownTwoPhase` (the option sets of the solver goldens,
//! `crates/core/tests/golden/builders/chilldown2p-*.fn`): every field equal.

mod support;

use openflume_core::text::parse_text;
use openflume_validation::chilldown_two_phase::{ChilldownOptions, build_chilldown_two_phase};
use openflume_validation::nbs_chilldown::*;
use openflume_validation::nbs_initial_temperature::initial_wall_temperature_for_point;
use support::{assert_json_close, to_json};

fn golden_cfg(id: &str) -> serde_json::Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../core/tests/golden/builders/{id}.fn"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let parsed = parse_text(&text);
    assert!(parsed.errors.is_empty(), "{id}: {:?}", parsed.errors);
    to_json(&parsed.config.unwrap())
}

fn check(id: &str, o: ChilldownOptions) {
    let cfg = build_chilldown_two_phase(&o).unwrap();
    assert_json_close(&to_json(&cfg), &golden_cfg(id), 0.0, id);
}

#[test]
fn default_and_plain_option_sets() {
    check("chilldown2p-default", ChilldownOptions::default());
    check(
        "chilldown2p-n3-l60.96-p0.4257e6-dt10-end300",
        ChilldownOptions {
            segments: Some(3),
            length: Some(60.96),
            driving_pressure: Some(425700.0),
            outlet_pressure: Some(101325.0),
            dt: Some(10.0),
            end_time: Some(300.0),
            time_stepping: Some("fixed"),
            ..Default::default()
        },
    );
    check(
        "chilldown2p-n4-l60.96-p0.5169e6-dt15-end300",
        ChilldownOptions {
            segments: Some(4),
            length: Some(60.96),
            driving_pressure: Some(516900.0),
            outlet_pressure: Some(101325.0),
            dt: Some(15.0),
            end_time: Some(300.0),
            time_stepping: Some("fixed"),
            ..Default::default()
        },
    );
}

#[test]
fn legacy_layout_subcooled_and_correlation_variants() {
    check(
        "chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200",
        ChilldownOptions {
            segments: Some(3),
            length: Some(60.96),
            driving_pressure: Some(597982.27461),
            outlet_pressure: Some(101325.0),
            outlet_temperature: Some(300.0),
            initial_temperature: Some(300.0),
            inlet_temperature: Some(76.0),
            outlet_wall_coupling: Some("upwind"),
            dt: Some(10.0),
            end_time: Some(200.0),
            time_stepping: Some("fixed"),
            ..Default::default()
        },
    );
    let base = |fluid: &str, corr: &'static str| ChilldownOptions {
        segments: Some(2),
        length: Some(6.0),
        driving_pressure: Some(516900.0),
        outlet_pressure: Some(101325.0),
        outlet_temperature: Some(300.0),
        initial_temperature: Some(300.0),
        fluid_name: Some(fluid.into()),
        outlet_wall_coupling: Some("upwind"),
        correlation_model: Some(corr),
        dt: Some(2.5),
        end_time: Some(5.0),
        time_stepping: Some("fixed"),
        ..Default::default()
    };
    check(
        "chilldown2p-n2-l6-ttwf-dt2.5-end5",
        base("Nitrogen", "ttWf"),
    );
    check(
        "chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5",
        ChilldownOptions {
            fluid_front: Some(true),
            ..base("Nitrogen", "ttWf")
        },
    );
    check(
        "chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150",
        ChilldownOptions {
            segments: Some(3),
            length: Some(60.96),
            driving_pressure: Some(516899.9542688049),
            dt: Some(5.0),
            end_time: Some(150.0),
            ..base("ParaHydrogen", "darrHartwig")
        },
    );
}

#[test]
fn nbs_validation_layout_with_inlet_restriction_and_inertia() {
    let nbs = |id: &str, inertia: bool, end: f64| -> ChilldownOptions {
        let p = nbs_chilldown_data().iter().find(|p| p.id == id).unwrap();
        ChilldownOptions {
            segments: Some(3),
            length: Some(NBS_CHILLDOWN_RIG.length_m),
            driving_pressure: Some(p.driving_pressure.pa),
            outlet_pressure: Some(NBS_OUTLET_PRESSURE_PA),
            longitudinal_inertia: Some(inertia),
            inlet_restriction_k: Some(NBS_LINE_FLOW_MODEL.inlet_restriction_k),
            fluid_name: Some("Nitrogen".into()),
            initial_temperature: Some(initial_wall_temperature_for_point(p).k),
            inlet_temperature: p.subcooled_at_temperature.as_ref().map(|t| t.k),
            end_node_layout: Some("internal"),
            end_wall_lumping: Some("halfSegment"),
            wall_material: Some("ofhc-copper"),
            dt: Some(NBS_TIME_STEP_S.ln2),
            end_time: Some(end),
            time_stepping: Some("fixed"),
            ..Default::default()
        }
    };
    check(
        "chilldown2p-nbs-satLN2-P86.73-flow-n3-end60",
        nbs("satLN2-P86.73", true, 60.0),
    );
    check(
        "chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60",
        nbs("satLN2-P86.73", false, 60.0),
    );
    check(
        "chilldown2p-nbs-subLN2-P61.74-flow-n3-end60",
        nbs("subLN2-P61.74", true, 60.0),
    );
    check(
        "chilldown2p-nbs-subLN2-P74.97-flow-n3-end100",
        nbs("subLN2-P74.97", true, 100.0),
    );
}

#[test]
fn invalid_options_are_errors() {
    assert!(
        build_chilldown_two_phase(&ChilldownOptions {
            fluid_front: Some(true),
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        build_chilldown_two_phase(&ChilldownOptions {
            inlet_restriction_k: Some(2.0),
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        build_chilldown_two_phase(&ChilldownOptions {
            inlet_wall_coupling: Some("downwind"),
            segments: Some(1),
            ..Default::default()
        })
        .is_err()
    );
}
