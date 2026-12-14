//! Port of `sweepVariants.test.ts`: the linspace, definition validation, option
//! sweeps, immutable variant materialisation, job creation and the interplay with
//! formula bindings.
//!
//! TypeScript's `Object.isFrozen` assertions have no Rust counterpart: a variant
//! config is an `Arc<NetworkConfig>` that nothing can mutate, and the tests below
//! assert the observable half of the same guarantee (the base is untouched, the
//! variants share nothing with it, hashes are stable).
mod common;

use std::sync::Arc;

use common::decode;
use common::sweep_fixtures::{base_config, thermal_config};
use openflume_app::state::provenance::config_hash;
use openflume_app::state::sweep::{
    SWEEP_MAX_VARIANTS, SolveJobStatus, SweepDefinition, SweepDefinitionError, SweepTarget,
    SweepValidation, SweepValue, create_sweep_job, linspace, materialize_sweep_variants,
    validate_sweep_definition,
};
use openflume_core::config::decode_network_config;
use openflume_core::param_bindings::resolve_network_parameters;
use openflume_core::schema::NetworkConfig;
use openflume_core::solver::steady::{SteadyOptions, solve_steady};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

fn sweep_on(target: SweepTarget, start: f64, end: f64, count: f64) -> SweepDefinition {
    SweepDefinition::range(target, start, end, count)
}

fn json_of(c: &NetworkConfig) -> Value {
    serde_json::to_value(c).unwrap()
}

fn num(v: f64) -> SweepValue {
    SweepValue::Number(v)
}

fn opt(s: &str) -> SweepValue {
    SweepValue::Option(s.into())
}

fn ok(
    r: SweepValidation,
) -> (
    Vec<SweepValue>,
    Vec<openflume_app::state::sweep::variants::InvalidSweepValue>,
    String,
) {
    match r {
        SweepValidation::Ok {
            values,
            invalid_values,
            descriptor,
        } => (values, invalid_values, descriptor.label().to_string()),
        SweepValidation::Err { errors } => panic!("expected ok, got {errors:?}"),
    }
}

// ── linspace ───────────────────────────────────────────────────────────────

#[test]
fn linspace_produces_inclusive_evenly_spaced_values_with_exact_endpoints() {
    let v = linspace(0.0, 10.0, 5.0).unwrap();
    assert_eq!(v, vec![0.0, 2.5, 5.0, 7.5, 10.0]);
    assert_eq!(v[0], 0.0);
    assert_eq!(v[v.len() - 1], 10.0); // pinned exactly, no fp drift
}

#[test]
fn linspace_defines_count_one_as_the_start_value() {
    assert_eq!(linspace(3.0, 9.0, 1.0).unwrap(), vec![3.0]);
    assert_eq!(linspace(4.0, 4.0, 1.0).unwrap(), vec![4.0]);
}

#[test]
fn linspace_supports_reversed_and_equal_ranges() {
    assert_eq!(linspace(10.0, 0.0, 3.0).unwrap(), vec![10.0, 5.0, 0.0]);
    assert_eq!(linspace(5.0, 5.0, 4.0).unwrap(), vec![5.0, 5.0, 5.0, 5.0]);
}

#[test]
fn linspace_is_deterministic_and_rejects_non_finite_or_non_integer_inputs() {
    assert_eq!(
        linspace(0.1, 0.3, 3.0).unwrap(),
        linspace(0.1, 0.3, 3.0).unwrap()
    );
    assert!(linspace(f64::NAN, 1.0, 3.0).is_err());
    assert!(linspace(0.0, f64::INFINITY, 3.0).is_err());
    assert!(linspace(0.0, 1.0, 2.5).is_err());
    assert!(linspace(0.0, 1.0, 0.0).is_err());
}

// ── validateSweepDefinition ────────────────────────────────────────────────

#[test]
fn rejects_non_finite_endpoints_bad_counts_and_unresolvable_targets_without_failing() {
    let cfg = base_config("SweepVariants");
    let target = SweepTarget::branch("b1", "position");
    let cases = vec![
        sweep_on(target.clone(), f64::NAN, 1.0, 5.0),
        sweep_on(target.clone(), 0.0, f64::INFINITY, 5.0),
        sweep_on(target.clone(), 0.0, 1.0, 0.0),
        sweep_on(target.clone(), 0.0, 1.0, (SWEEP_MAX_VARIANTS + 1) as f64),
        sweep_on(target.clone(), 0.0, 1.0, 2.5),
        sweep_on(SweepTarget::branch("ghost", "position"), 0.0, 1.0, 5.0),
        sweep_on(SweepTarget::branch("b1", "length"), 0.0, 1.0, 5.0),
        SweepDefinition::Unsupported {
            target: target.clone(),
            spacing: "log".into(),
        },
    ];
    for def in cases {
        match validate_sweep_definition(&cfg, &def) {
            SweepValidation::Err { errors } => assert!(!errors.is_empty(), "{def:?}"),
            SweepValidation::Ok { .. } => panic!("{def:?} should be rejected"),
        }
    }
    let SweepValidation::Err { errors } = validate_sweep_definition(
        &cfg,
        &SweepDefinition::Unsupported {
            target,
            spacing: "log".into(),
        },
    ) else {
        unreachable!()
    };
    assert!(errors.join(" ").contains("Unsupported spacing \"log\""));
}

#[test]
fn accepts_the_count_bounds_one_and_the_maximum() {
    let cfg = base_config("SweepVariants");
    let target = SweepTarget::settings("tolerance");
    assert!(validate_sweep_definition(&cfg, &sweep_on(target.clone(), 1e-8, 1e-6, 1.0)).is_ok());
    assert!(
        validate_sweep_definition(
            &cfg,
            &sweep_on(target, 1e-8, 1e-6, SWEEP_MAX_VARIANTS as f64)
        )
        .is_ok()
    );
}

#[test]
fn reports_per_value_validation_errors_instead_of_failing_the_whole_sweep() {
    let cfg = base_config("SweepVariants");
    // Valve position must stay in [0,1]: sweeping to 2 makes the last variants
    // invalid while the others stay valid.
    let (values, invalid, label) = ok(validate_sweep_definition(
        &cfg,
        &sweep_on(SweepTarget::branch("b1", "position"), 0.0, 2.0, 5.0),
    ));
    assert_eq!(
        values,
        vec![num(0.0), num(0.5), num(1.0), num(1.5), num(2.0)]
    );
    assert_eq!(
        invalid.iter().map(|v| v.index).collect::<Vec<_>>(),
        vec![3, 4]
    );
    assert_eq!(invalid[0].value, num(1.5));
    assert!(
        invalid[0]
            .errors
            .join(" ")
            .contains("position must be in [0,1]"),
        "{:?}",
        invalid[0].errors
    );
    assert_eq!(label, "Valve b1 · position");
}

#[test]
fn returns_empty_invalid_values_when_every_variant_config_is_valid() {
    let cfg = base_config("SweepVariants");
    let (_, invalid, _) = ok(validate_sweep_definition(
        &cfg,
        &sweep_on(SweepTarget::node("in", "pressure"), 1.5e5, 3e5, 4.0),
    ));
    assert!(invalid.is_empty());
}

// ── option sweeps ──────────────────────────────────────────────────────────

fn material_target() -> SweepTarget {
    SweepTarget::solid_node("wall", "cp.material")
}

fn model_target() -> SweepTarget {
    SweepTarget::conductor("cwall", "correlation.model")
}

#[test]
fn the_fixture_itself_is_a_valid_model() {
    assert_eq!(
        validate_network(&thermal_config("SweepOptions")),
        Vec::<String>::new()
    );
}

#[test]
fn validates_the_selected_option_list_in_the_order_chosen() {
    let cfg = thermal_config("SweepOptions");
    let (values, invalid, label) = ok(validate_sweep_definition(
        &cfg,
        &SweepDefinition::options(
            material_target(),
            &["stainless-steel-304", "current", "ofhc-copper"],
        ),
    ));
    assert_eq!(
        values,
        vec![
            opt("stainless-steel-304"),
            opt("current"),
            opt("ofhc-copper")
        ]
    );
    assert!(invalid.is_empty());
    assert_eq!(label, "Solid node wall · cp material");
}

#[test]
fn rejects_an_empty_over_long_duplicated_or_unknown_selection() {
    let cfg = thermal_config("SweepOptions");
    let too_many: Vec<String> = (0..=SWEEP_MAX_VARIANTS).map(|i| format!("m{i}")).collect();
    let too_many: Vec<&str> = too_many.iter().map(String::as_str).collect();
    let cases = vec![
        (
            SweepDefinition::options(material_target(), &[]),
            "at least one",
        ),
        (
            SweepDefinition::options(material_target(), &too_many),
            "limited to",
        ),
        (
            SweepDefinition::options(material_target(), &["ofhc-copper", "ofhc-copper"]),
            "more than once",
        ),
        (
            SweepDefinition::options(material_target(), &["unobtanium"]),
            "is not an option",
        ),
    ];
    for (def, needle) in cases {
        match validate_sweep_definition(&cfg, &def) {
            SweepValidation::Err { errors } => {
                assert!(errors.join(" ").contains(needle), "{def:?}: {errors:?}")
            }
            SweepValidation::Ok { .. } => panic!("{def:?} should be rejected"),
        }
    }
}

#[test]
fn rejects_an_axis_used_the_wrong_way_round() {
    let cfg = thermal_config("SweepOptions");
    let SweepValidation::Err { errors } =
        validate_sweep_definition(&cfg, &sweep_on(material_target(), 0.0, 1.0, 3.0))
    else {
        panic!("a range over an option axis must fail");
    };
    assert!(
        errors
            .join(" ")
            .contains("choice between options, not a range")
    );

    let SweepValidation::Err { errors } = validate_sweep_definition(
        &cfg,
        &SweepDefinition::options(SweepTarget::node("in", "pressure"), &["x"]),
    ) else {
        panic!("an option list over a numeric axis must fail");
    };
    assert!(
        errors
            .join(" ")
            .contains("numeric range, not an option list")
    );
}

#[test]
fn reports_options_that_fail_model_validation_without_failing_the_sweep() {
    let cfg = thermal_config("SweepOptions");
    // The conductor has no axialPosition, which the chilldown closures need.
    let (_, invalid, _) = ok(validate_sweep_definition(
        &cfg,
        &SweepDefinition::options(
            model_target(),
            &["dittusBoelter", "miropolskii", "darrHartwig", "ttWf"],
        ),
    ));
    assert_eq!(
        invalid.iter().map(|v| v.value.clone()).collect::<Vec<_>>(),
        vec![opt("darrHartwig"), opt("ttWf")]
    );
    assert_eq!(invalid[0].value_label.as_deref(), Some("Darr–Hartwig"));
    assert!(invalid[0].errors.join(" ").contains("axialPosition"));
}

fn cp_of(cfg: &NetworkConfig) -> Value {
    json_of(cfg)["solidNodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "wall")
        .unwrap()["cp"]
        .clone()
}

#[test]
fn materializes_one_variant_per_option_labelled_and_hashed() {
    let cfg = thermal_config("SweepOptions");
    let def = SweepDefinition::options(
        material_target(),
        &["current", "ofhc-copper", "stainless-steel-304"],
    );
    let variants = materialize_sweep_variants(&cfg, &def).unwrap();

    assert_eq!(
        variants.iter().map(|v| v.value.clone()).collect::<Vec<_>>(),
        vec![
            opt("current"),
            opt("ofhc-copper"),
            opt("stainless-steel-304")
        ]
    );
    assert_eq!(
        variants
            .iter()
            .map(|v| v.value_label.clone().unwrap())
            .collect::<Vec<_>>(),
        vec![
            "Current — 385 J/(kg·K)",
            "OFHC copper",
            "Stainless steel 304"
        ]
    );
    assert_eq!(cp_of(&variants[0].config), json!(385.0));
    assert_eq!(
        cp_of(&variants[1].config),
        json!({ "material": "ofhc-copper" })
    );
    assert_eq!(
        cp_of(&variants[2].config),
        json!({ "material": "stainless-steel-304" })
    );

    for v in &variants {
        assert_eq!(v.config_hash, config_hash(&v.config));
    }
    let hashes: std::collections::HashSet<_> = variants.iter().map(|v| &v.config_hash).collect();
    assert_eq!(hashes.len(), 3);
    // Deterministic: the same selection re-materializes to the same hashes.
    let again = materialize_sweep_variants(&cfg, &def).unwrap();
    assert_eq!(
        again.iter().map(|v| &v.config_hash).collect::<Vec<_>>(),
        variants.iter().map(|v| &v.config_hash).collect::<Vec<_>>()
    );
    // The base config is untouched.
    assert_eq!(cp_of(&cfg), json!(385.0));
}

#[test]
fn carries_option_labels_into_the_job_records() {
    let job = create_sweep_job(
        "opt-job",
        &thermal_config("SweepOptions"),
        &SweepDefinition::options(model_target(), &["dittusBoelter", "miropolskii"]),
        1,
    )
    .unwrap();
    assert_eq!(job.target_label, "Convection cwall · heat-transfer model");
    assert_eq!(
        job.variants
            .iter()
            .map(|v| v.value_label.clone().unwrap())
            .collect::<Vec<_>>(),
        vec!["Dittus–Boelter", "Miropolskii"]
    );
    assert_eq!((job.progress.completed, job.progress.total), (0, 2));
}

// ── materializeSweepVariants ───────────────────────────────────────────────

#[test]
fn materializes_snapshots_with_deterministic_hashes() {
    let cfg = base_config("SweepVariants");
    let def = sweep_on(SweepTarget::branch("b1", "position"), 0.1, 0.9, 5.0);
    let variants = materialize_sweep_variants(&cfg, &def).unwrap();
    assert_eq!(
        variants.iter().map(|v| v.index).collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4]
    );
    // Midpoints follow start + step*i float arithmetic (deterministic);
    // endpoints are pinned exactly.
    for (i, expected) in [0.1, 0.3, 0.5, 0.7, 0.9].into_iter().enumerate() {
        let v = variants[i].value.as_number().unwrap();
        assert!((v - expected).abs() < 1e-12, "{i}: {v}");
    }
    assert_eq!(variants[0].value, num(0.1));
    assert_eq!(variants[4].value, num(0.9));
    for v in &variants {
        let comp = &json_of(&v.config)["branches"][0]["component"];
        assert_eq!(comp["type"], "valve");
        assert_eq!(comp["position"], json!(v.value.as_number().unwrap()));
        assert_eq!(v.config_hash, config_hash(&v.config));
        assert_eq!(v.config_hash.len(), 16);
        assert!(v.config_hash.chars().all(|c| c.is_ascii_hexdigit()));
    }
    // Distinct values → distinct hashes; deterministic across calls.
    let hashes: std::collections::HashSet<_> = variants.iter().map(|v| &v.config_hash).collect();
    assert_eq!(hashes.len(), 5);
    let again = materialize_sweep_variants(&cfg, &def).unwrap();
    assert_eq!(
        again.iter().map(|v| &v.config_hash).collect::<Vec<_>>(),
        variants.iter().map(|v| &v.config_hash).collect::<Vec<_>>()
    );
}

#[test]
fn never_mutates_the_base_config_and_variants_share_no_state_with_it() {
    let cfg = base_config("SweepVariants");
    let before = cfg.clone();
    let def = sweep_on(SweepTarget::node("out", "pressure"), 1e5, 2e5, 3.0);
    let variants = materialize_sweep_variants(&cfg, &def).unwrap();
    assert_eq!(cfg, before);
    for v in &variants {
        // A variant is its own allocation: mutating a clone cannot reach the base.
        let mut copy = (*v.config).clone();
        copy.nodes[0].pressure = Some(openflume_core::schema::Param::Value(-1.0));
        assert_eq!(cfg, before);
        let out = json_of(&v.config)["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "out")
            .unwrap()["pressure"]
            .clone();
        assert_eq!(out, json!(v.value.as_number().unwrap()));
        assert_eq!(Arc::strong_count(&v.config), 1);
    }
}

#[test]
fn fails_on_structural_problems() {
    let cfg = base_config("SweepVariants");
    assert!(matches!(
        materialize_sweep_variants(
            &cfg,
            &sweep_on(SweepTarget::branch("ghost", "x"), 0.0, 1.0, 3.0)
        ),
        Err(SweepDefinitionError { .. })
    ));
    assert!(
        materialize_sweep_variants(
            &cfg,
            &sweep_on(SweepTarget::settings("tolerance"), 0.0, 1.0, 99.0)
        )
        .is_err()
    );
}

#[test]
fn keeps_the_base_config_out_of_the_variant_snapshots_exactly_one_field_differs() {
    let cfg = base_config("SweepVariants");
    let def = sweep_on(SweepTarget::settings("tolerance"), 1e-8, 1e-6, 2.0);
    let variants = materialize_sweep_variants(&cfg, &def).unwrap();
    for (v, expected) in variants.iter().zip([1e-8, 1e-6]) {
        let mut j = json_of(&v.config);
        assert_eq!(j["settings"]["tolerance"], json!(expected));
        j["settings"]["tolerance"] = json!(0);
        let mut base = json_of(&cfg);
        base["settings"]["tolerance"] = json!(0);
        assert_eq!(j, base);
    }
}

// ── createSweepJob ─────────────────────────────────────────────────────────

#[test]
fn builds_a_pending_job_with_a_base_snapshot_and_variant_records() {
    let cfg = base_config("SweepVariants");
    let def = sweep_on(SweepTarget::branch("b1", "position"), 0.2, 0.8, 3.0);
    let job = create_sweep_job("job-1", &cfg, &def, 1_700_000_000_000).unwrap();
    assert_eq!(job.id, "job-1");
    assert_eq!(job.status, SolveJobStatus::Pending);
    assert_eq!(job.target_label, "Valve b1 · position");
    assert_eq!(job.created_at, 1_700_000_000_000);
    assert_eq!((job.progress.completed, job.progress.total), (0, 3));
    assert_eq!(job.base_config_hash, config_hash(&cfg));
    assert_eq!(*job.base_config, cfg);
    assert_eq!(job.variants.len(), 3);
    let rows: Vec<_> = job
        .variants
        .iter()
        .map(|v| (v.index, v.value.clone(), v.status))
        .collect();
    assert_eq!(
        rows,
        vec![
            (0, num(0.2), SolveJobStatus::Pending),
            (1, num(0.5), SolveJobStatus::Pending),
            (2, num(0.8), SolveJobStatus::Pending),
        ]
    );
    // Variant record hashes match the materialized snapshots.
    let variants = materialize_sweep_variants(&cfg, &def).unwrap();
    assert_eq!(
        job.variants
            .iter()
            .map(|v| &v.config_hash)
            .collect::<Vec<_>>(),
        variants.iter().map(|v| &v.config_hash).collect::<Vec<_>>()
    );
    // The job's sweep definition is a copy of the input.
    assert_eq!(job.sweep, def);
}

#[test]
fn creating_a_job_fails_for_invalid_definitions() {
    let r = create_sweep_job(
        "job-2",
        &base_config("SweepVariants"),
        &sweep_on(SweepTarget::branch("b1", "nope"), 0.0, 1.0, 3.0),
        0,
    );
    assert!(r.is_err());
}

// ── formula bindings (core/param_bindings) interacting with sweeps ─────────

/// in —pipe b1— mid —pipe b2— out; mid.volume is bound to pipe geometry.
fn bound_config() -> NetworkConfig {
    decode(json!({
        "meta": { "name": "SweepBound", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "x": 50, "y": 0,
              "volume": { "expr": "pipe('b1').volume + pipe('b2').volume" } },
            { "id": "out", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "b1", "from": "in", "to": "mid",
              "component": { "type": "pipe", "length": 1, "diameter": 0.04, "roughness": 1e-5 } },
            { "id": "b2", "from": "mid", "to": "out",
              "component": { "type": "pipe", "length": 1, "diameter": 0.04, "roughness": 1e-5 } }
        ]
    }))
}

#[test]
fn rejects_sweeping_a_formula_bound_field_directly() {
    let cfg = bound_config();
    let SweepValidation::Err { errors } = validate_sweep_definition(
        &cfg,
        &sweep_on(SweepTarget::node("mid", "volume"), 1e-3, 2e-3, 3.0),
    ) else {
        panic!("a bound field is not sweepable");
    };
    assert!(errors.join("; ").contains("bound to a formula"));
}

#[test]
fn re_resolves_formulas_referencing_a_swept_literal_dependency_per_variant() {
    let cfg = bound_config();
    let def = sweep_on(SweepTarget::branch("b1", "diameter"), 0.04, 0.06, 3.0);

    let (_, invalid, _) = ok(validate_sweep_definition(&cfg, &def));
    assert!(invalid.is_empty());

    let variants = materialize_sweep_variants(&cfg, &def).unwrap();
    assert_eq!(variants.len(), 3);
    for variant in &variants {
        // The variant snapshot preserves the formula object…
        let mid = json_of(&variant.config)["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "mid")
            .unwrap()
            .clone();
        assert_eq!(
            mid["volume"],
            json!({ "expr": "pipe('b1').volume + pipe('b2').volume" })
        );
        // …and validation / solving resolves it against the SWEPT diameter.
        assert_eq!(validate_network(&variant.config), Vec::<String>::new());
        let r = resolve_network_parameters(&variant.config).expect("resolves");
        let d = variant.value.as_number().unwrap();
        let pi = std::f64::consts::PI;
        let expected_volume = (pi * d * d / 4.0) * 1.0 + (pi * 0.04 * 0.04 / 4.0) * 1.0;
        let got = r.resolved["node 'mid'.volume"];
        assert!(
            (got - expected_volume).abs() < 1e-15 * expected_volume.max(1.0),
            "{got} vs {expected_volume}"
        );
        // Solving the bound variant equals solving the equivalent literal one.
        let mut literal = json_of(&variant.config);
        literal["nodes"][1]["volume"] = json!(expected_volume);
        let literal: NetworkConfig = decode_network_config(&literal).unwrap();
        let s_bound = solve_steady(&variant.config, SteadyOptions::default()).unwrap();
        let s_lit = solve_steady(&literal, SteadyOptions::default()).unwrap();
        assert!(s_bound.converged);
        assert!((s_bound.branches["b1"].mdot - s_lit.branches["b1"].mdot).abs() < 1e-12);
    }
    // The base config keeps its original formula.
    assert_eq!(
        json_of(&cfg)["nodes"][1]["volume"],
        json!({ "expr": "pipe('b1').volume + pipe('b2').volume" })
    );
}
