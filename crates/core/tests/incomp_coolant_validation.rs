//! Validation of `incompCoolant` specs and node states
//! (`validate::incomp`), and its advisory warnings.

use openflume_core::config::decode_network_config;
use openflume_core::model_advisor::assess_model_readiness;
use openflume_core::schema::NetworkConfig;
use openflume_core::text::parse_text;
use openflume_core::validate::incomp::{FREEZE_WARNING_MARGIN_K, incomp_coolant_warnings};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

/// The orifice sanity example (boundaries `in` at 200 kPa and `out` at
/// 100 kPa, both 300 K) on an `incompCoolant` fluid.
fn net(params: Value) -> Value {
    let parsed = parse_text(include_str!(
        "../../../examples/sanity-orifice-hand-calc.fn"
    ));
    let mut v = serde_json::to_value(parsed.config.unwrap()).unwrap();
    v["fluid"] = json!({"model": "incompCoolant", "params": params});
    v
}

fn cfg(v: &Value) -> NetworkConfig {
    decode_network_config(v).unwrap()
}

fn errors(v: &Value) -> Vec<String> {
    validate_network(&cfg(v))
}

fn mpg40() -> Value {
    net(json!({"fluidName": "MPG", "concentration": 0.4}))
}

#[test]
fn a_valid_coolant_network_has_no_errors_or_warnings() {
    let v = mpg40();
    assert_eq!(errors(&v), Vec::<String>::new());
    assert!(incomp_coolant_warnings(&cfg(&v)).is_empty());
}

#[test]
fn unknown_names_suggest_the_closest_library_fluids() {
    let e = errors(&net(json!({"fluidName": "mpg", "concentration": 0.4})));
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].starts_with("Default fluid: params.fluidName \"mpg\" is not a CoolProp INCOMP fluid"),
        "{}",
        e[0]
    );
    assert!(e[0].contains("Closest: \"MPG\""), "{}", e[0]);
    let e = errors(&net(json!({"fluidName": "Glykosol"})));
    assert!(e[0].contains("Closest: \"GKN\""), "{}", e[0]);
    let e = errors(&net(json!({"fluidName": "Propylene"})));
    assert!(e[0].contains("\"APG\""), "{}", e[0]);
}

#[test]
fn concentration_rules_name_the_basis_and_range() {
    let e = errors(&net(json!({"fluidName": "MPG"})));
    assert_eq!(
        e,
        [
            "Default fluid: INCOMP::MPG is a solution and requires params.concentration, a mass fraction in [0, 0.6]"
        ]
    );
    let e = errors(&net(json!({"fluidName": "T66", "concentration": 0.5})));
    assert_eq!(
        e,
        ["Default fluid: INCOMP::T66 is a pure fluid; remove params.concentration"]
    );
    let e = errors(&net(json!({"fluidName": "MPG", "concentration": 0.9})));
    assert_eq!(
        e,
        [
            "Default fluid: params.concentration 0.9 is outside the INCOMP::MPG fit range [0, 0.6] (mass fraction)"
        ]
    );
    let e = errors(&net(json!({"fluidName": "AEG", "concentration": 0.05})));
    assert!(e[0].ends_with("(volume fraction)"), "{e:?}");
    let e = errors(&net(json!({"fluidName": "MPG-40%", "concentration": 0.4})));
    assert!(e[0].contains("already carries a concentration"), "{e:?}");
    let e = errors(&net(json!({"fluidName": "MPG", "concentration": "40%"})));
    assert!(e[0].contains("must be a number"), "{e:?}");
    let e = errors(&net(
        json!({"fluidName": "MPG", "concentration": 0.4, "rho": 1000}),
    ));
    assert_eq!(
        e,
        [
            "Default fluid: params.rho is not an incompCoolant parameter (expected fluidName, concentration)"
        ]
    );
    let e = errors(&net(json!({"concentration": 0.4})));
    assert!(e[0].contains("requires params.fluidName"), "{e:?}");
}

#[test]
fn named_fluids_are_labelled_by_name() {
    let mut v = mpg40();
    v["fluids"] = json!({"loop": {"model": "incompCoolant", "params": {"fluidName": "MEG"}}});
    let e = errors(&v);
    assert!(
        e.iter()
            .any(|m| m.starts_with("Named fluid \"loop\": INCOMP::MEG is a solution")),
        "{e:?}"
    );
}

/// MPG-40 % freezes at 252.58 K (CoolProp freezing curve); fit range
/// 173.15–373.15 K.
#[test]
fn node_states_outside_the_fits_are_errors_with_the_limit() {
    let mut v = mpg40();
    v["nodes"][0]["temperature"] = json!(250.0);
    let e = errors(&v);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].starts_with("Node in: temperature 250 K is below the freezing point 252.58"),
        "{}",
        e[0]
    );
    assert!(e[0].ends_with("K of INCOMP::MPG[0.4]"), "{}", e[0]);

    let mut v = mpg40();
    v["nodes"][1]["temperature"] = json!(380.0);
    assert_eq!(
        errors(&v),
        [
            "Node out: temperature 380 K is outside the INCOMP::MPG[0.4] fit range [173.15, 373.15] K"
        ]
    );

    let mut v = mpg40();
    v["nodes"][0]["temperatureSchedule"] = json!([[0, 300], [10, 240]]);
    let e = errors(&v);
    assert!(
        e.iter().any(|m| m.starts_with(
            "Node in: temperatureSchedule value 240 K at t = 10 s is below the freezing point"
        )),
        "{e:?}"
    );
}

/// Pure INCOMP water has a vapour-pressure fit: 100 kPa at 400 K boils
/// (P_sat(400 K) ≈ 245 kPa).
#[test]
fn a_state_below_the_saturation_pressure_is_rejected() {
    let mut v = net(json!({"fluidName": "Water"}));
    v["nodes"][1]["temperature"] = json!(400.0);
    let e = errors(&v);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].starts_with(
            "Node out: pressure 100000 Pa is below the INCOMP::Water saturation pressure"
        ),
        "{}",
        e[0]
    );
    assert!(e[0].contains("the liquid would boil"), "{}", e[0]);
    v["nodes"][1]["pressure"] = json!(3e5);
    v["nodes"][0]["pressure"] = json!(4e5);
    assert_eq!(errors(&v), Vec::<String>::new());
}

#[test]
fn states_just_above_freezing_warn_with_the_margin() {
    assert_eq!(FREEZE_WARNING_MARGIN_K, 2.0);
    let mut v = mpg40();
    v["nodes"][0]["temperature"] = json!(253.5);
    assert_eq!(errors(&v), Vec::<String>::new());
    let w = incomp_coolant_warnings(&cfg(&v));
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].message
            .starts_with("Node in: temperature 253.5 K is within 2 K of the freezing point"),
        "{}",
        w[0].message
    );
    let checks = assess_model_readiness(&cfg(&v));
    assert!(checks.iter().any(|c| c.id == "coolant-limits"));
    v["nodes"][0]["temperature"] = json!(255.0);
    assert!(incomp_coolant_warnings(&cfg(&v)).is_empty());
}

#[test]
fn a_library_fluid_without_viscosity_draws_the_transport_warning() {
    let v = net(json!({"fluidName": "FoodWater"}));
    let w = incomp_coolant_warnings(&cfg(&v));
    assert!(
        w.iter().any(|w| w
            .message
            .contains("INCOMP::FoodWater has no viscosity correlation")),
        "{w:?}"
    );
}

#[test]
fn convection_correlations_need_a_single_phase_model() {
    let mut v = mpg40();
    v["solidNodes"] = json!([{"id": "w", "type": "solid", "x": 0, "y": 0, "temperature": 320, "mass": 1, "cp": 900,
        "position": {"x": 0, "y": 0, "z": 0}}]);
    v["conductors"] = json!([{"id": "c", "from": "w", "to": "out", "type": {"kind": "convection",
        "area": 0.1, "correlation": {"model": "dittusBoelter", "diameter": 0.01}}}]);
    let base = errors(&v);
    assert!(
        !base.iter().any(|m| m.contains("Conductor c correlation")),
        "{base:?}"
    );
    v["conductors"][0]["type"]["correlation"]["model"] = json!("miropolskii");
    let e = errors(&v);
    assert!(
        e.iter().any(|m| m
            == "Conductor c correlation miropolskii needs a saturation curve; an incompCoolant fluid supports dittusBoelter or custom"),
        "{e:?}"
    );
}
