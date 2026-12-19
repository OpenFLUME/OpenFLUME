//! Sweep targets (catalog, resolution and apply for both the numeric and the
//! option axes), plus the registry check that keeps the field tables
//! exhaustive.
mod common;

use std::collections::HashMap;

use common::sweep_fixtures::rich_config;
use openflume_app::state::component_registry::{BRANCH_COMPONENTS, CONDUCTORS};
use openflume_app::state::sweep::{
    NumericSweepDescriptor, OptionSweepDescriptor, SweepBounds, SweepTarget, SweepTargetDescriptor,
    SweepValue, apply_sweep_value, list_sweep_targets, resolve_sweep_target,
    sweepable_component_fields, sweepable_conductor_fields,
};
use openflume_app::state::units::QuantityKind as Q;
use openflume_core::schema::{NetworkConfig, Param};
use serde_json::{Value, json};

fn by_label(config: &NetworkConfig) -> HashMap<String, SweepTargetDescriptor> {
    list_sweep_targets(config)
        .into_iter()
        .map(|d| (d.label().to_string(), d))
        .collect()
}

fn numeric<'a>(
    m: &'a HashMap<String, SweepTargetDescriptor>,
    label: &str,
) -> &'a NumericSweepDescriptor {
    m.get(label)
        .unwrap_or_else(|| panic!("missing target {label}"))
        .as_numeric()
        .unwrap_or_else(|| panic!("{label} is not numeric"))
}

fn options<'a>(
    m: &'a HashMap<String, SweepTargetDescriptor>,
    label: &str,
) -> &'a OptionSweepDescriptor {
    m.get(label)
        .unwrap_or_else(|| panic!("missing target {label}"))
        .as_options()
        .unwrap_or_else(|| panic!("{label} is not an option axis"))
}

fn json_of(c: &NetworkConfig) -> Value {
    serde_json::to_value(c).unwrap()
}

/// The rich config with one JSON edit applied (the fixtures are JSON-first; the
/// typed config is rebuilt through serde).
fn edited(f: impl FnOnce(&mut Value)) -> NetworkConfig {
    let mut v = json_of(&rich_config());
    f(&mut v);
    serde_json::from_value(v).expect("edited fixture decodes")
}

fn entity<'a>(v: &'a mut Value, list: &str, id: &str) -> &'a mut Value {
    v[list]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["id"] == id)
        .unwrap()
}

fn find(c: &NetworkConfig, list: &str, id: &str) -> Value {
    json_of(c)[list]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .unwrap()
        .clone()
}

fn node(c: &NetworkConfig, id: &str) -> Value {
    find(c, "nodes", id)
}

fn component(c: &NetworkConfig, id: &str) -> Value {
    find(c, "branches", id)["component"].clone()
}

fn conductor_type(c: &NetworkConfig, id: &str) -> Value {
    find(c, "conductors", id)["type"].clone()
}

fn solid_node(c: &NetworkConfig, id: &str) -> Value {
    find(c, "solidNodes", id)
}

fn num(v: f64) -> SweepValue {
    SweepValue::Number(v)
}

fn opt(s: &str) -> SweepValue {
    SweepValue::Option(s.into())
}

fn ids(d: &OptionSweepDescriptor) -> Vec<&str> {
    d.options.iter().map(|o| o.id.as_str()).collect()
}

fn steady_settings(c: NetworkConfig) -> NetworkConfig {
    let mut v = json_of(&c);
    v["settings"] = json!({ "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 });
    serde_json::from_value(v).unwrap()
}

// ── the tables stay in step with the component registry ────────────────────

#[test]
fn every_registered_component_and_conductor_has_a_field_table() {
    // The tables are matched by name: this keeps them honest against the
    // registry (an entry may be empty — a pump curve and a dpTable table have
    // no scalar — but it must exist).
    for def in BRANCH_COMPONENTS {
        assert!(
            sweepable_component_fields(def.id).is_some(),
            "no sweep field table for component {}",
            def.id
        );
    }
    for def in CONDUCTORS {
        assert!(
            sweepable_conductor_fields(def.id).is_some(),
            "no sweep field table for conductor {}",
            def.id
        );
    }
    assert_eq!(
        sweepable_component_fields("pump"),
        Some(vec![
            "ratedSpeed",
            "speed",
            "efficiency",
            "lockedRotorK",
            "lockedRotorArea"
        ])
    );
    assert_eq!(sweepable_component_fields("banana"), None);
}

// ── listSweepTargets ───────────────────────────────────────────────────────

#[test]
fn enumerates_settings_fields_that_exist_with_finite_values() {
    let t = by_label(&rich_config());
    for f in ["dt", "endTime", "tolerance", "relaxation"] {
        assert!(t.contains_key(&format!("Settings · {f}")), "{f}");
    }
    let dt = numeric(&t, "Settings · dt");
    assert_eq!(
        (dt.quantity, dt.unit.as_str(), dt.current_value),
        (Q::Time, "s", 0.1)
    );
    let tol = numeric(&t, "Settings · tolerance");
    assert_eq!((tol.quantity, tol.current_value), (Q::Dimensionless, 1e-8));
}

#[test]
fn omits_absent_settings_fields_for_a_steady_config() {
    let t = by_label(&steady_settings(rich_config()));
    assert!(t.contains_key("Settings · tolerance"));
    assert!(!t.contains_key("Settings · dt"));
    assert!(!t.contains_key("Settings · endTime"));
    assert!(!t.contains_key("Settings · relaxation"));
}

#[test]
fn enumerates_fluid_node_fields_only_when_present_with_labels_and_quantities() {
    let t = by_label(&rich_config());
    let p = numeric(&t, "Node Inlet · pressure");
    assert_eq!(
        (p.quantity, p.unit.as_str(), p.current_value),
        (Q::Pressure, "Pa", 2e5)
    );
    let v = numeric(&t, "Node Inlet · volume");
    assert_eq!(
        (v.quantity, v.unit.as_str(), v.current_value),
        (Q::Volume, "m³", 1e-3)
    );
    let h = numeric(&t, "Node Inlet · heatInput");
    assert_eq!(
        (h.quantity, h.unit.as_str(), h.current_value),
        (Q::Power, "W", 5.0)
    );
    // Sparse node: only pressure exists.
    assert!(t.contains_key("Node out · pressure"));
    assert!(!t.contains_key("Node out · volume"));
    assert!(!t.contains_key("Node out · heatInput"));
    assert!(!t.contains_key("Node out · temperature"));
}

#[test]
fn enumerates_solid_node_fields_with_numeric_cp_and_ambient_rules() {
    let t = by_label(&rich_config());
    let temp = numeric(&t, "Solid node wall · temperature");
    assert_eq!((temp.quantity, temp.current_value), (Q::Temperature, 350.0));
    let mass = numeric(&t, "Solid node wall · mass");
    assert_eq!(
        (mass.quantity, mass.unit.as_str(), mass.current_value),
        (Q::Dimensionless, "kg", 2.0)
    );
    let cp = numeric(&t, "Solid node wall · cp");
    assert_eq!(
        (cp.quantity, cp.unit.as_str(), cp.current_value),
        (Q::SpecificHeat, "J/(kg·K)", 385.0)
    );
    let hi = numeric(&t, "Solid node wall · heatInput");
    assert_eq!((hi.quantity, hi.current_value), (Q::Power, 0.0));
    // Table cp: excluded, but the node's other scalars remain.
    assert!(!t.contains_key("Solid node wallTable · cp"));
    assert!(t.contains_key("Solid node wallTable · mass"));
    // Ambient: temperature only (no thermal mass).
    assert!(t.contains_key("Ambient node amb · temperature"));
    assert!(!t.contains_key("Ambient node amb · mass"));
    assert!(!t.contains_key("Ambient node amb · cp"));
}

#[test]
fn enumerates_component_scalar_fields_across_all_practical_variants() {
    let t = by_label(&rich_config());
    let expect_fields = |branch: &str, type_label: &str, fields: &[&str]| {
        for f in fields {
            assert!(
                t.contains_key(&format!("{type_label} {branch} · {f}")),
                "{branch}.{f}"
            );
        }
    };
    expect_fields(
        "bpipe",
        "Pipe",
        &["length", "diameter", "roughness", "elevationChange"],
    );
    expect_fields("borifice", "Orifice", &["area", "cd"]);
    expect_fields(
        "bventuri",
        "Cavitating venturi",
        &["throatArea", "cd", "recoveryFactor"],
    );
    expect_fields("bres", "Resistance", &["k", "area"]);
    expect_fields("bvalve", "Valve", &["area", "cd", "position"]);
    expect_fields("bcheck", "Check valve", &["area", "cd"]);
    expect_fields(
        "brelief",
        "Relief valve",
        &["crackPressure", "fullOpenPressure", "area", "cd"],
    );
    expect_fields(
        "bbend",
        "Bend",
        &["diameter", "angle", "rOverD", "roughness"],
    );
    expect_fields("barea", "Area change", &["areaIn", "areaOut"]);
    expect_fields("bflow", "Flow source", &["massFlow"]);
    expect_fields("breg", "Regulator", &["setPressure", "maxCdA"]);
    expect_fields(
        "bheat",
        "Heated pipe",
        &[
            "length",
            "diameter",
            "roughness",
            "elevationChange",
            "ua",
            "wallTemperature",
        ],
    );
    expect_fields("bcustom", "Custom resistance", &["k", "area", "diameter"]);
    // kTable k excluded; diameter absent.
    expect_fields("bcustomT", "Custom resistance", &["area"]);
    // Dynamic params excluded.
    expect_fields("buser", "Local component", &["area"]);
}

#[test]
fn keeps_tables_arrays_and_strings_off_both_axes_and_enums_off_the_numeric_one() {
    let descriptors = list_sweep_targets(&rich_config());
    let fields_on = |numeric_axis: bool| -> Vec<String> {
        descriptors
            .iter()
            .filter(|d| d.is_numeric() == numeric_axis)
            .filter_map(|d| match d.target() {
                SweepTarget::Branch { id, field } | SweepTarget::Conductor { id, field } => {
                    Some(format!("{id}.{field}"))
                }
                _ => None,
            })
            .collect()
    };
    let numeric_fields = fields_on(true);

    // A pump curve is tabular: nothing to sweep either way.
    assert!(
        !descriptors
            .iter()
            .any(|d| matches!(d.target(), SweepTarget::Branch { id, .. } if id == "bpump"))
    );
    // A dpTable has no sweepable scalar: only its extrapolation choice.
    let dp: Vec<&str> = descriptors
        .iter()
        .filter_map(|d| match d.target() {
            SweepTarget::Branch { id, field } if id == "bdp" => Some(field.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(dp, vec!["extrapolate"]);

    for excluded in [
        "bvalve.positionSchedule",
        "bflow.massFlowSchedule",
        "bpipe.inertia",
        "bheat.boilingModel",
        "bdp.extrapolate",
        "bdp.points",
        "buser.component",
        "buser.params",
        "bcustomT.k",
        "ccondMat.k",
    ] {
        assert!(
            !numeric_fields.contains(&excluded.to_string()),
            "{excluded}"
        );
    }

    // The categorical ones are offered as options rather than as ranges; tables,
    // schedules and library names remain out of reach entirely.
    let option_fields = fields_on(false);
    for offered in [
        "bpipe.inertia",
        "bheat.boilingModel",
        "bdp.extrapolate",
        "ccondMat.k.material",
    ] {
        assert!(option_fields.contains(&offered.to_string()), "{offered}");
    }
    for never in [
        "bdp.points",
        "bvalve.positionSchedule",
        "buser.component",
        "bcustomT.k",
    ] {
        assert!(!option_fields.contains(&never.to_string()), "{never}");
    }
}

#[test]
fn enumerates_conductor_fields_the_numeric_k_rule_and_correlation_sub_fields() {
    let t = by_label(&rich_config());
    let k = numeric(&t, "Conduction ccond · k");
    assert_eq!(
        (k.quantity, k.unit.as_str(), k.current_value),
        (Q::ThermalConductivity, "W/(m·K)", 400.0)
    );
    assert_eq!(numeric(&t, "Conduction ccond · area").quantity, Q::Area);
    assert_eq!(numeric(&t, "Conduction ccond · length").quantity, Q::Length);
    // Material-form k excluded, geometry kept.
    assert!(!t.contains_key("Conduction ccondMat · k"));
    assert!(t.contains_key("Conduction ccondMat · area"));
    let h = numeric(&t, "Convection cconv · h");
    assert_eq!(
        (h.quantity, h.unit.as_str(), h.current_value),
        (Q::HeatTransferCoeff, "W/(m²·K)", 500.0)
    );
    let d = numeric(&t, "Convection ccorr · correlation.diameter");
    assert_eq!((d.quantity, d.current_value), (Q::Length, 0.02));
    assert_eq!(
        numeric(&t, "Convection ccorr · correlation.flowArea").quantity,
        Q::Area
    );
    assert_eq!(
        numeric(&t, "Convection ccorr · correlation.axialPosition").quantity,
        Q::Length
    );
    assert_eq!(
        numeric(&t, "Convection ccorr · correlation.inletLiquidReynolds").quantity,
        Q::Dimensionless
    );
    // Absent optional h on ccorr / correlation on cconv are not offered.
    assert!(!t.contains_key("Convection ccorr · h"));
    assert!(!t.contains_key("Convection cconv · correlation.diameter"));
    let e = numeric(&t, "Radiation crad · emissivity");
    assert_eq!(e.quantity, Q::Dimensionless);
    assert_eq!(
        e.bounds,
        Some(SweepBounds {
            min: Some(0.0),
            max: Some(1.0)
        })
    );
    assert_eq!(
        numeric(&t, "Radiation crad · viewFactor").quantity,
        Q::Dimensionless
    );
    assert_eq!(numeric(&t, "Radiation crad · area").quantity, Q::Area);
}

#[test]
fn carries_advisory_bounds_from_validation_rules() {
    let t = by_label(&rich_config());
    assert_eq!(
        numeric(&t, "Valve bvalve · position").bounds,
        Some(SweepBounds {
            min: Some(0.0),
            max: Some(1.0)
        })
    );
    assert_eq!(
        numeric(&t, "Bend bbend · angle").bounds,
        Some(SweepBounds {
            min: Some(0.0),
            max: Some(180.0)
        })
    );
    assert_eq!(
        numeric(&t, "Pipe bpipe · diameter").bounds,
        Some(SweepBounds {
            min: Some(0.0),
            max: None
        })
    );
}

// ── resolveSweepTarget ─────────────────────────────────────────────────────

#[test]
fn resolves_representatives_of_every_target_family() {
    let cfg = rich_config();
    let cases = [
        (SweepTarget::settings("endTime"), "Settings · endTime", 10.0),
        (
            SweepTarget::node("n1", "temperature"),
            "Node n1 · temperature",
            310.0,
        ),
        (
            SweepTarget::solid_node("wall", "cp"),
            "Solid node wall · cp",
            385.0,
        ),
        (
            SweepTarget::branch("bpipe", "diameter"),
            "Pipe bpipe · diameter",
            0.02,
        ),
        (
            SweepTarget::conductor("ccorr", "correlation.diameter"),
            "Convection ccorr · correlation.diameter",
            0.02,
        ),
    ];
    for (target, label, value) in cases {
        let d = resolve_sweep_target(&cfg, &target).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(d.label(), label);
        assert_eq!(d.as_numeric().unwrap().current_value, value);
    }
}

#[test]
fn fails_with_useful_errors_for_unknown_ids_unknown_fields_and_non_scalars() {
    let cfg = rich_config();
    let bad = [
        (SweepTarget::node("nope", "pressure"), "Unknown fluid node"),
        (
            SweepTarget::node("out", "volume"),
            "not set to a finite number",
        ),
        (
            SweepTarget::solid_node("wallTable", "cp"),
            "not a plain number",
        ),
        (
            SweepTarget::solid_node("amb", "mass"),
            "no thermal-mass field",
        ),
        (SweepTarget::branch("bpipe", "area"), "no sweepable field"),
        (
            SweepTarget::branch("bpump", "curve"),
            "no sweepable field \"curve\"",
        ),
        (SweepTarget::branch("bcustomT", "k"), "not a plain number"),
        (
            SweepTarget::conductor("crad", "correlation.diameter"),
            "no correlation block",
        ),
        (SweepTarget::conductor("ccond", "h"), "no sweepable field"),
    ];
    for (target, needle) in bad {
        let e = resolve_sweep_target(&cfg, &target).expect_err(&format!("{target:?}"));
        assert!(e.contains(needle), "{target:?}: {e}");
    }

    // Settings field absent on this (steady) config.
    let steady = steady_settings(rich_config());
    let e = resolve_sweep_target(&steady, &SweepTarget::settings("dt")).unwrap_err();
    assert!(e.contains("not set"), "{e}");
}

#[test]
fn rejects_formula_bound_direct_targets_with_a_clear_message() {
    let cfg = edited(|v| {
        entity(v, "nodes", "n1")["volume"] = json!({ "expr": "pipe('bpipe').volume" });
        entity(v, "branches", "bpipe")["component"]["diameter"] = json!({ "expr": "0.02" });
        entity(v, "conductors", "ccond")["type"]["area"] =
            json!({ "expr": "conductor('ccond').length * 0.1" });
    });
    for target in [
        SweepTarget::node("n1", "volume"),
        SweepTarget::branch("bpipe", "diameter"),
        SweepTarget::conductor("ccond", "area"),
    ] {
        let e = resolve_sweep_target(&cfg, &target).expect_err(&format!("{target:?}"));
        assert!(e.contains("bound to a formula"), "{e}");
        assert!(e.contains("cannot be swept directly"), "{e}");
    }
    // Formula-bound fields are also not OFFERED as sweep targets.
    let labels: Vec<String> = by_label(&cfg).into_keys().collect();
    assert!(!labels.iter().any(|l| l == "Node n1 · volume"));
    assert!(!labels.iter().any(|l| l == "Pipe bpipe · diameter"));
    assert!(!labels.iter().any(|l| l == "Conduction ccond · area"));
}

// ── applySweepValue ────────────────────────────────────────────────────────

#[test]
fn changes_exactly_the_target_field() {
    let cfg = rich_config();
    let next =
        apply_sweep_value(&cfg, &SweepTarget::branch("bpipe", "diameter"), &num(0.05)).unwrap();

    let comp = component(&next, "bpipe");
    assert_eq!(comp["type"], "pipe");
    assert_eq!(comp["diameter"], 0.05);

    // Exactly one field changed: undo it and the configs are equal as JSON.
    let mut back = json_of(&next);
    entity(&mut back, "branches", "bpipe")["component"]["diameter"] = json!(0.02);
    assert_eq!(back, json_of(&cfg));
    // …and the typed values differ only there.
    assert_ne!(next, cfg);
    assert_eq!(next.nodes, cfg.nodes);
    assert_eq!(next.settings, cfg.settings);
    assert_eq!(next.conductors, cfg.conductors);
}

#[test]
fn never_mutates_the_input_across_all_target_families() {
    type Read = Box<dyn Fn(&NetworkConfig) -> Value>;
    let cases: Vec<(SweepTarget, f64, Read)> = vec![
        (
            SweepTarget::settings("endTime"),
            42.0,
            Box::new(|c| json_of(c)["settings"]["endTime"].clone()),
        ),
        (
            SweepTarget::node("n1", "volume"),
            9e-3,
            Box::new(|c| node(c, "n1")["volume"].clone()),
        ),
        (
            SweepTarget::solid_node("wall", "heatInput"),
            123.0,
            Box::new(|c| solid_node(c, "wall")["heatInput"].clone()),
        ),
        (
            SweepTarget::branch("bvalve", "position"),
            0.2,
            Box::new(|c| component(c, "bvalve")["position"].clone()),
        ),
        (
            SweepTarget::conductor("ccond", "k"),
            111.0,
            Box::new(|c| conductor_type(c, "ccond")["k"].clone()),
        ),
        (
            SweepTarget::conductor("ccorr", "correlation.axialPosition"),
            3.3,
            Box::new(|c| conductor_type(c, "ccorr")["correlation"]["axialPosition"].clone()),
        ),
    ];
    for (target, value, read) in cases {
        let cfg = rich_config();
        let before = cfg.clone();
        let next = apply_sweep_value(&cfg, &target, &num(value)).unwrap();
        assert_eq!(cfg, before, "input untouched: {target:?}");
        assert_eq!(read(&next), json!(value), "{target:?}");
        assert_ne!(read(&cfg), json!(value), "{target:?}");
    }
}

#[test]
fn isolates_subsequent_mutations_of_the_result_from_the_input() {
    let cfg = rich_config();
    let mut next =
        apply_sweep_value(&cfg, &SweepTarget::node("n1", "pressure"), &num(9e5)).unwrap();
    next.nodes[0].pressure = Some(Param::Value(-1.0));
    next.branches[0].component =
        serde_json::from_value(json!({ "type": "orifice", "area": 1, "cd": 1 })).unwrap();
    assert_eq!(cfg.nodes[0].pressure, Some(Param::Value(2e5)));
    assert_eq!(json_of(&cfg)["branches"][0]["component"]["type"], "pipe");
}

#[test]
fn errors_for_unresolvable_targets_and_non_finite_values() {
    let cfg = rich_config();
    let e = apply_sweep_value(&cfg, &SweepTarget::branch("nope", "x"), &num(1.0)).unwrap_err();
    assert!(e.contains("Unknown branch"), "{e}");
    let e =
        apply_sweep_value(&cfg, &SweepTarget::node("n1", "pressure"), &num(f64::NAN)).unwrap_err();
    assert!(e.contains("finite"), "{e}");
}

// ── categorical (option) axes ──────────────────────────────────────────────

#[test]
fn offers_the_model_choice_on_correlation_conductors_only_marking_the_current_one() {
    let t = by_label(&rich_config());
    let model = options(&t, "Convection ccorr · heat-transfer model");
    assert_eq!(
        ids(model),
        vec!["dittusBoelter", "miropolskii", "darrHartwig", "ttWf"]
    );
    assert_eq!(model.current_option_id.as_deref(), Some("dittusBoelter"));
    // 'custom' needs an expression the conductor does not have.
    assert!(!model.options.iter().any(|o| o.id == "custom"));
    // A plain-h convection conductor has no correlation to choose.
    assert!(!t.contains_key("Convection cconv · heat-transfer model"));
    // The front gate is a ttWf state, so it is not offered on a D-B model.
    assert!(!t.contains_key("Convection ccorr · fluid-front gate"));
}

#[test]
fn offers_custom_and_the_front_gate_once_the_model_carries_them() {
    let cfg = edited(|v| {
        let corr = &mut entity(v, "conductors", "ccorr")["type"]["correlation"];
        corr["model"] = json!("ttWf");
        corr["segmentLength"] = json!(0.25);
        corr["expression"] = json!("100 * Re^0.8");
    });
    let t = by_label(&cfg);
    assert!(ids(options(&t, "Convection ccorr · heat-transfer model")).contains(&"custom"));
    let gate = options(&t, "Convection ccorr · fluid-front gate");
    assert_eq!(ids(gate), vec!["off", "on"]);
    assert_eq!(gate.current_option_id.as_deref(), Some("off"));
}

#[test]
fn offers_every_registry_material_for_cp_and_k_leading_with_the_current_value() {
    let t = by_label(&rich_config());

    // Numeric cp: the constant leads as an explicit baseline.
    let wall_cp = options(&t, "Solid node wall · cp material");
    assert_eq!(wall_cp.options[0].id, "current");
    assert_eq!(wall_cp.options[0].label, "Current — 385 J/(kg·K)");
    assert!(ids(wall_cp).contains(&"stainless-steel-304"));
    assert_eq!(wall_cp.current_option_id, None);

    // A table cp is equally a baseline worth comparing against.
    assert_eq!(
        options(&t, "Solid node wallTable · cp material").options[0].label,
        "Current — 2-pt table"
    );

    // Material-form k: no baseline row, and the held material is marked.
    let k_mat = options(&t, "Conduction ccondMat · k material");
    assert!(!k_mat.options.iter().any(|o| o.id == "current"));
    assert_eq!(k_mat.current_option_id.as_deref(), Some("ofhc-copper"));
    // Every offered k material has a k curve (PTFE and friends without one are
    // not listed).
    assert!(k_mat.options.iter().all(|o| !o.label.is_empty()));

    // Ambient nodes have no thermal mass, so no cp axis.
    assert!(!t.contains_key("Ambient node amb · cp material"));
}

#[test]
fn offers_the_component_flags_pipe_inertia_boiling_model_and_dp_table_extrapolation() {
    let t = by_label(&rich_config());
    assert_eq!(
        options(&t, "Pipe bpipe · fluid inertia")
            .current_option_id
            .as_deref(),
        Some("off")
    );
    assert_eq!(
        options(&t, "Heated pipe bheat · boiling model")
            .current_option_id
            .as_deref(),
        Some("miropolskii")
    );
    assert_eq!(
        ids(options(&t, "Pressure drop table bdp · extrapolation")),
        vec!["clamp", "linear"]
    );
    // Flags belong to the components that define them.
    assert!(!t.contains_key("Orifice borifice · fluid inertia"));
}

#[test]
fn applies_an_option_by_writing_the_field_and_dropping_what_the_choice_invalidates() {
    let cfg = edited(|v| {
        let corr = &mut entity(v, "conductors", "ccorr")["type"]["correlation"];
        corr["model"] = json!("custom");
        corr["expression"] = json!("500");
        corr["params"] = json!({ "a": 1 });
    });
    let target = SweepTarget::conductor("ccorr", "correlation.model");
    let next = apply_sweep_value(&cfg, &target, &opt("miropolskii")).unwrap();
    let corr = conductor_type(&next, "ccorr")["correlation"].clone();
    assert_eq!(corr["model"], "miropolskii");
    // The custom-only fields would make the named model invalid.
    assert!(corr.get("expression").is_none());
    assert!(corr.get("params").is_none());
    // Everything else on the correlation survives untouched.
    assert_eq!(corr["diameter"], 0.02);
    assert_eq!(corr["axialPosition"], 1.2);
    // The input is never mutated.
    assert_eq!(
        conductor_type(&cfg, "ccorr")["correlation"]["model"],
        "custom"
    );
}

#[test]
fn applies_material_and_flag_options() {
    let cfg = rich_config();
    let with_material = apply_sweep_value(
        &cfg,
        &SweepTarget::solid_node("wall", "cp.material"),
        &opt("inconel-718"),
    )
    .unwrap();
    assert_eq!(
        solid_node(&with_material, "wall")["cp"],
        json!({ "material": "inconel-718" })
    );
    assert_eq!(solid_node(&cfg, "wall")["cp"], 385.0);

    let baseline = apply_sweep_value(
        &cfg,
        &SweepTarget::solid_node("wall", "cp.material"),
        &opt("current"),
    )
    .unwrap();
    assert_eq!(solid_node(&baseline, "wall")["cp"], 385.0);

    let inertial =
        apply_sweep_value(&cfg, &SweepTarget::branch("bpipe", "inertia"), &opt("on")).unwrap();
    assert_eq!(component(&inertial, "bpipe")["inertia"], true);

    let no_boiling = apply_sweep_value(
        &cfg,
        &SweepTarget::branch("bheat", "boilingModel"),
        &opt("off"),
    )
    .unwrap();
    assert!(
        component(&no_boiling, "bheat")
            .get("boilingModel")
            .is_none()
    );
}

#[test]
fn rejects_values_that_are_not_options_of_the_axis() {
    let cfg = rich_config();
    let e = apply_sweep_value(
        &cfg,
        &SweepTarget::solid_node("wall", "cp.material"),
        &opt("unobtanium"),
    )
    .unwrap_err();
    assert!(e.contains("not an option"), "{e}");
    let e =
        apply_sweep_value(&cfg, &SweepTarget::branch("bpipe", "inertia"), &num(1.0)).unwrap_err();
    assert!(e.contains("not an option"), "{e}");
    let bad =
        resolve_sweep_target(&cfg, &SweepTarget::branch("bpipe", "boilingModel")).unwrap_err();
    assert!(
        bad.contains("sweepable: ") && bad.contains("inertia"),
        "{bad}"
    );
}
