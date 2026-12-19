//! `model_advisor` — deterministic settings suggestions and readiness checks.
//!
//! These are UX-facing heuristics, so the tests pin BEHAVIOR (what is suggested
//! and why) rather than exact numbers where the numbers are derived (dt from
//! endTime, etc.).

use openflume_core::config::decode_network_config;
use openflume_core::model_advisor::{
    ReadinessStatus, ReadinessTarget, ReadinessTargetKind, SettingsPatch, assess_model_readiness,
    suggest_solver_settings,
};
use openflume_core::schema::{NetworkConfig, SolveMode, TimeStepping};
use serde_json::{Value, json};

fn base_json() -> Value {
    json!({
        "meta": { "name": "advisor-test", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "b", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 },
        ],
        "branches": [
            { "id": "p1", "from": "a", "to": "b",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
        ],
    })
}

fn cfg(v: &Value) -> NetworkConfig {
    decode_network_config(v).unwrap()
}

fn push_branch(raw: &mut Value, id: &str, component: Value) {
    raw["branches"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": id, "from": "a", "to": "b", "component": component }));
}

mod suggest_solver_settings_tests {
    use super::*;

    #[test]
    fn suggests_nothing_for_a_plain_steady_liquid_network() {
        let s = suggest_solver_settings(&cfg(&base_json()));
        assert_eq!(s.patch, SettingsPatch::default());
        assert!(s.patch.is_empty());
        assert!(s.rationale.is_empty());
    }

    #[test]
    fn suggests_transient_mode_with_a_reason_when_schedules_exist() {
        let mut raw = base_json();
        raw["nodes"][0]["pressureSchedule"] = json!([[0, 2e5], [10, 1.5e5]]);
        let s = suggest_solver_settings(&cfg(&raw));
        assert_eq!(s.patch.mode, Some(SolveMode::Transient));
        // endTime matches the last scheduled point; dt derived from it.
        assert_eq!(s.patch.end_time, Some(10.0));
        let dt = s.patch.dt.unwrap();
        assert!(dt > 0.0 && dt <= 10.0);
        assert_eq!(dt, 10.0 / 200.0);
        let mode_reason = s.rationale.iter().find(|r| r.field == "mode").unwrap();
        assert!(mode_reason.reason.to_lowercase().contains("schedule"));
        // Exact wording of the other suggestions.
        let end = s.rationale.iter().find(|r| r.field == "endTime").unwrap();
        assert_eq!(end.suggestion, "10 s");
        let dt_r = s.rationale.iter().find(|r| r.field == "dt").unwrap();
        assert_eq!(dt_r.suggestion, "0.05 s");
    }

    #[test]
    fn does_not_fight_an_explicit_transient_setup() {
        let mut raw = base_json();
        raw["nodes"][0]["pressureSchedule"] = json!([[0, 2e5], [10, 1.5e5]]);
        raw["settings"]["mode"] = json!("transient");
        raw["settings"]["dt"] = json!(0.05);
        raw["settings"]["endTime"] = json!(20);
        let s = suggest_solver_settings(&cfg(&raw));
        assert_eq!(s.patch.mode, None);
        assert_eq!(s.patch.dt, None);
        assert_eq!(s.patch.end_time, None);
    }

    #[test]
    fn suggests_compressible_duct_physics_for_gas_through_an_area_change() {
        let mut raw = base_json();
        raw["fluid"] = json!({ "model": "idealGas", "preset": "air" });
        push_branch(
            &mut raw,
            "ac1",
            json!({ "type": "areaChange", "areaIn": 1e-3, "areaOut": 5e-4 }),
        );
        let s = suggest_solver_settings(&cfg(&raw));
        assert_eq!(s.patch.momentum_flux, Some(true));
        assert_eq!(s.patch.kinetic_energy, Some(true));
    }

    #[test]
    fn does_not_suggest_duct_physics_for_an_orifice_y_factor_closure_is_already_compressible() {
        let mut raw = base_json();
        raw["fluid"] = json!({ "model": "idealGas", "preset": "air" });
        push_branch(
            &mut raw,
            "o1",
            json!({ "type": "orifice", "area": 1e-4, "cd": 0.6 }),
        );
        let s = suggest_solver_settings(&cfg(&raw));
        assert_eq!(s.patch.momentum_flux, None);
        assert_eq!(s.patch.kinetic_energy, None);
    }

    #[test]
    fn suggests_extra_under_relaxation_for_two_phase_prone_setups() {
        let mut raw = base_json();
        raw["fluid"] = json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } });
        raw["nodes"][0]["quality"] = json!(0.5);
        raw["nodes"][0]
            .as_object_mut()
            .unwrap()
            .remove("temperature");
        let s = suggest_solver_settings(&cfg(&raw));
        assert_eq!(s.patch.relaxation, Some(0.7));
    }

    #[test]
    fn suggests_adaptive_stepping_for_stiff_transients() {
        let mut raw = base_json();
        raw["settings"]["mode"] = json!("transient");
        raw["settings"]["dt"] = json!(0.01);
        raw["settings"]["endTime"] = json!(5);
        push_branch(
            &mut raw,
            "rv1",
            json!({ "type": "reliefValve", "crackPressure": 1.5e5, "fullOpenPressure": 1.8e5,
                    "area": 1e-4, "cd": 0.8 }),
        );
        let s = suggest_solver_settings(&cfg(&raw));
        assert_eq!(s.patch.time_stepping, Some(TimeStepping::Adaptive));
        let adaptive = s.patch.adaptive.unwrap();
        assert_eq!(adaptive.dt_max, 5.0 / 50.0);
        assert_eq!(adaptive.dt_min, (5.0 / 50.0) / 1e6);
        assert_eq!(adaptive.rel_tol, 1e-4);
    }

    #[test]
    fn a_patch_applies_over_the_settings_and_quiets_the_advisor() {
        let mut raw = base_json();
        raw["nodes"][0]["pressureSchedule"] = json!([[0, 2e5], [10, 1.5e5]]);
        let mut config = cfg(&raw);
        let s = suggest_solver_settings(&config);
        s.patch.apply_to(&mut config.settings);
        assert_eq!(config.settings.mode, SolveMode::Transient);
        assert_eq!(config.settings.end_time, Some(10.0));
        assert!(suggest_solver_settings(&config).patch.is_empty());
    }

    #[test]
    fn large_networks_get_more_newton_iterations() {
        let mut raw = base_json();
        for i in 0..61 {
            push_branch(
                &mut raw,
                &format!("x{i}"),
                json!({ "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 }),
            );
        }
        let s = suggest_solver_settings(&cfg(&raw));
        assert_eq!(s.patch.max_iterations, Some(400));
        let r = s
            .rationale
            .iter()
            .find(|r| r.field == "maxIterations")
            .unwrap();
        assert_eq!(
            r.reason,
            "Larger network (64 elements) — allow more Newton iterations before declaring failure."
        );
    }
}

mod assess_model_readiness_tests {
    use super::*;

    fn find<'a>(
        checks: &'a [openflume_core::model_advisor::ReadinessCheck],
        id: &str,
    ) -> &'a openflume_core::model_advisor::ReadinessCheck {
        checks.iter().find(|c| c.id == id).unwrap()
    }

    #[test]
    fn walks_a_complete_steady_model_to_all_ok() {
        for c in assess_model_readiness(&cfg(&base_json())) {
            assert_eq!(c.status, ReadinessStatus::Ok, "{}: {}", c.id, c.detail);
        }
    }

    #[test]
    fn flags_an_empty_model_as_needing_topology() {
        let mut raw = base_json();
        raw["nodes"] = json!([]);
        raw["branches"] = json!([]);
        let checks = assess_model_readiness(&cfg(&raw));
        assert_eq!(find(&checks, "topology").status, ReadinessStatus::Todo);
    }

    #[test]
    fn flags_incomplete_boundary_conditions_with_click_to_fix_targets() {
        let mut raw = base_json();
        raw["nodes"][0].as_object_mut().unwrap().remove("pressure");
        let checks = assess_model_readiness(&cfg(&raw));
        let bnd = find(&checks, "boundaries");
        assert_eq!(bnd.status, ReadinessStatus::Todo);
        assert_eq!(
            bnd.targets,
            Some(vec![ReadinessTarget {
                kind: ReadinessTargetKind::Node,
                id: "a".into()
            }])
        );
        assert_eq!(
            bnd.detail,
            "1 boundary node missing pressure or temperature."
        );
    }

    #[test]
    fn warns_about_orphan_nodes() {
        let mut raw = base_json();
        raw["nodes"].as_array_mut().unwrap().push(json!(
            { "id": "orphan", "type": "internal", "x": 50, "y": 50, "pressure": 1e5, "temperature": 300 }));
        let checks = assess_model_readiness(&cfg(&raw));
        let conn = find(&checks, "connectivity");
        assert_eq!(conn.status, ReadinessStatus::Warning);
        assert!(conn.targets.as_ref().unwrap().contains(&ReadinessTarget {
            kind: ReadinessTargetKind::Node,
            id: "orphan".into()
        }));
        assert_eq!(
            conn.detail,
            "1 node not attached to any branch, conductor or interface."
        );
    }

    #[test]
    fn a_node_attached_only_through_an_interface_is_not_an_orphan() {
        let mut raw = base_json();
        raw["nodes"].as_array_mut().unwrap().push(json!(
            { "id": "gas", "type": "internal", "x": 50, "y": 50, "pressure": 1e5, "temperature": 300, "volume": 1e-3 }));
        raw["interfaces"] = json!([{ "id": "acc", "type": "diaphragm", "from": "b", "to": "gas", "area": 0.01, "minPosition": -0.03, "maxPosition": 0.06 }]);
        let conn = find(&assess_model_readiness(&cfg(&raw)), "connectivity").clone();
        assert_eq!(conn.status, ReadinessStatus::Ok, "{conn:?}");
        assert_eq!(conn.detail, "No orphan nodes.");
        assert_eq!(conn.targets, None);
    }

    #[test]
    fn lists_missing_transient_requirements() {
        let mut raw = base_json();
        raw["settings"]["mode"] = json!("transient"); // no dt / endTime, boundary-only nodes
        raw["nodes"].as_array_mut().unwrap().push(json!(
            { "id": "mid", "type": "internal", "x": 50, "y": 0, "pressure": 1.5e5, "temperature": 300 }));
        raw["branches"].as_array_mut().unwrap().push(json!(
            { "id": "p2", "from": "a", "to": "mid",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }));
        let checks = assess_model_readiness(&cfg(&raw));
        let solve = find(&checks, "solve-settings");
        assert_eq!(solve.status, ReadinessStatus::Todo);
        assert_eq!(
            solve.detail,
            "Missing time step dt, end time, volumes on 1 internal node."
        );
    }

    #[test]
    fn detail_strings_for_the_remaining_checks() {
        let checks = assess_model_readiness(&cfg(&base_json()));
        assert_eq!(find(&checks, "topology").detail, "2 nodes, 1 connections.");
        assert_eq!(
            find(&checks, "boundaries").detail,
            "2 boundary nodes fully specified."
        );
        assert_eq!(find(&checks, "connectivity").detail, "No orphan nodes.");
        assert_eq!(
            find(&checks, "fluid").detail,
            "Default fluid: water (incompressible)."
        );
        assert_eq!(
            find(&checks, "solve-settings").detail,
            "Steady solve, tolerance 0.000001."
        );
        assert_eq!(
            find(&checks, "solve-settings").label,
            "Set up the steady solve"
        );

        let mut raw = base_json();
        raw["fluid"] = json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } });
        raw["fluids"] = json!({ "coolant": { "model": "incompressible", "preset": "water" } });
        let checks = assess_model_readiness(&cfg(&raw));
        assert_eq!(
            find(&checks, "fluid").detail,
            "Default Nitrogen; 1 named fluid."
        );
    }
}

/* ------------------------------------------------------------------ */
/* TypeScript cross-check                                              */
/* ------------------------------------------------------------------ */

/// The exact output of the TypeScript advisor for every shipped example and
/// four variants of it.
mod typescript_golden {
    use super::*;
    use openflume_core::text::parse_text;

    fn example(file: &str) -> NetworkConfig {
        let path = format!("{}/../../examples/{file}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let parsed = parse_text(&text);
        parsed
            .document
            .unwrap_or_else(|| panic!("{file} did not parse"))
    }

    fn variant(config: &NetworkConfig, name: &str) -> NetworkConfig {
        let mut c = config.clone();
        match name {
            "as-is" => {}
            "flipped-mode" => {
                c.settings.mode = if c.settings.mode == SolveMode::Steady {
                    SolveMode::Transient
                } else {
                    SolveMode::Steady
                };
            }
            "bare-transient" => {
                c.settings = serde_json::from_value(json!(
                    { "mode": "transient", "tolerance": 1e-6, "maxIterations": 100 }
                ))
                .unwrap();
            }
            "scheduled" => {
                if let Some(n) = c.nodes.first_mut() {
                    n.pressure_schedule = Some(vec![[0.0, 1e5], [12.5, 2e5]]);
                }
            }
            other => panic!("unknown variant {other}"),
        }
        c
    }

    /// JSON equality with numbers compared as `f64` (`2` == `2.0`).
    fn json_eq(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
            }
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len()
                    && x.iter()
                        .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
            }
            _ => a == b,
        }
    }

    #[test]
    fn suggestions_and_readiness_match_the_typescript_advisor_on_every_example() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/model_advisor_cases.json")).unwrap();
        let cases = golden["cases"].as_array().unwrap();
        assert!(cases.len() >= 40);
        let mut with_patch = 0;
        for case in cases {
            let file = case["file"].as_str().unwrap();
            let name = case["variant"].as_str().unwrap();
            let config = variant(&example(file), name);

            // Compare as JSON: the camelCase persisted form of both sides.
            let got = serde_json::to_value(suggest_solver_settings(&config)).unwrap();
            assert!(
                json_eq(&got, &case["suggestion"]),
                "{file} [{name}] suggestion: {got}"
            );
            if !got["rationale"].as_array().unwrap().is_empty() {
                with_patch += 1;
            }
            let got = serde_json::to_value(assess_model_readiness(&config)).unwrap();
            assert!(
                json_eq(&got, &case["readiness"]),
                "{file} [{name}] readiness: {got}"
            );
        }
        assert!(
            with_patch >= 10,
            "the corpus must exercise the suggestions ({with_patch})"
        );
    }
}

/// Rust-side addition: real fluids that run on a zero-transport fallback are
/// flagged (review of PR #70: "missing transport models fall back silently").
mod transport_model_warnings_tests {
    use super::*;
    use openflume_core::model_advisor::transport_model_warnings;
    use openflume_core::validate::validate_network;

    fn real(fluid: &str) -> Value {
        let mut raw = base_json();
        raw["fluid"] = json!({ "model": "realFluid", "params": { "fluidName": fluid } });
        raw
    }

    fn with_correlation_conductor(mut raw: Value) -> Value {
        raw["solidNodes"] = json!([{ "id": "w", "type": "solid", "x": 0, "y": 1, "temperature": 300, "mass": 1, "cp": 500 }]);
        raw["conductors"] = json!([{ "id": "conv", "from": "a", "to": "w",
            "type": { "kind": "convection", "area": 0.01,
                "correlation": { "model": "miropolskii", "diameter": 0.02, "flowArea": 3e-4 } } }]);
        raw
    }

    #[test]
    fn a_curated_fluid_without_viscosity_validates_but_warns() {
        let config = cfg(&real("NitrousOxide"));
        assert!(validate_network(&config).is_empty());
        let w = transport_model_warnings(&config);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].message.contains("no viscosity model"),
            "{}",
            w[0].message
        );
        assert!(w[0].message.contains("μ = 0"));
        assert!(w[0].targets.contains(&ReadinessTarget {
            kind: ReadinessTargetKind::Branch,
            id: "p1".into()
        }));
        let check = assess_model_readiness(&config)
            .into_iter()
            .find(|c| c.id == "transport")
            .expect("a transport readiness check");
        assert_eq!(check.status, ReadinessStatus::Warning);
    }

    fn branch_targets(ids: &[&str]) -> Vec<ReadinessTarget> {
        ids.iter()
            .map(|id| ReadinessTarget {
                kind: ReadinessTargetKind::Branch,
                id: (*id).into(),
            })
            .collect()
    }

    #[test]
    fn the_viscosity_warning_targets_only_elements_that_read_mu() {
        let mut raw = real("NitrousOxide");
        push_branch(
            &mut raw,
            "inj",
            json!({ "type": "injector", "area": 1e-5, "cd": 0.66, "model": "dyer" }),
        );
        push_branch(
            &mut raw,
            "fixed",
            json!({ "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-6, "frictionFactor": 0.02 }),
        );
        let w = transport_model_warnings(&cfg(&raw));
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(w[0].targets, branch_targets(&["p1"]));
        assert!(
            w[0].message
                .contains("1 element that reads viscosity (p1) runs with μ = 0"),
            "{}",
            w[0].message
        );
    }

    #[test]
    fn no_viscosity_warning_when_no_element_reads_mu() {
        // The student N2O feed: a fixed-f pipe and a Dyer injector.
        let mut raw = real("NitrousOxide");
        raw["branches"] = json!([]);
        push_branch(
            &mut raw,
            "feed",
            json!({ "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-6, "frictionFactor": 0.02 }),
        );
        push_branch(
            &mut raw,
            "inj",
            json!({ "type": "injector", "area": 1e-5, "cd": 0.66, "model": "dyer" }),
        );
        push_branch(
            &mut raw,
            "ori",
            json!({ "type": "orifice", "area": 1e-5, "cd": 0.6 }),
        );
        let config = cfg(&raw);
        assert!(transport_model_warnings(&config).is_empty());
        assert!(
            assess_model_readiness(&config)
                .iter()
                .all(|c| c.id != "transport")
        );
    }

    #[test]
    fn branch_viscosity_use_follows_the_closure() {
        use openflume_core::model_advisor::branch_reads_viscosity;
        let reads = |component: Value| {
            let mut raw = base_json();
            raw["branches"][0]["component"] = component;
            branch_reads_viscosity(&cfg(&raw).branches[0].component)
        };
        assert!(reads(
            json!({ "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 })
        ));
        assert!(!reads(
            json!({ "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5, "frictionFactor": 0 })
        ));
        assert!(reads(
            json!({ "type": "bend", "diameter": 0.02, "angle": 90, "rOverD": 1.5 })
        ));
        assert!(reads(
            json!({ "type": "customResistance", "k": { "kTable": [[1e3, 2.0], [1e5, 1.0]] }, "area": 1e-4, "diameter": 0.01 })
        ));
        assert!(!reads(
            json!({ "type": "customResistance", "k": 1.5, "area": 1e-4 })
        ));
        assert!(!reads(
            json!({ "type": "orifice", "area": 1e-5, "cd": 0.6 })
        ));
        assert!(!reads(
            json!({ "type": "resistance", "k": 2.0, "area": 1e-4 })
        ));
    }

    #[test]
    fn convection_viscosity_use_follows_the_correlation() {
        use openflume_core::model_advisor::conductor_reads_viscosity;
        let reads = |convection: Value| {
            let mut raw = with_correlation_conductor(base_json());
            raw["conductors"][0]["type"] = convection;
            conductor_reads_viscosity(&cfg(&raw).conductors.unwrap()[0].spec)
        };
        let corr = |c: Value| json!({ "kind": "convection", "area": 0.01, "correlation": c });
        assert!(reads(corr(
            json!({ "model": "dittusBoelter", "diameter": 0.02, "flowArea": 3e-4 })
        )));
        assert!(reads(corr(
            json!({ "model": "custom", "expression": "0.023 * Re^0.8 * k / D" })
        )));
        assert!(reads(corr(
            json!({ "model": "custom", "expression": "10 * Pr" })
        )));
        assert!(!reads(corr(
            json!({ "model": "custom", "expression": "100 + 2 * k" })
        )));
        assert!(!reads(
            json!({ "kind": "convection", "area": 0.01, "h": 50 })
        ));

        // On a fluid without viscosity, a correlation conductor is a target.
        let w = transport_model_warnings(&cfg(&with_correlation_conductor(real("NitrousOxide"))));
        let mu = w
            .iter()
            .find(|w| w.message.contains("no viscosity model"))
            .expect("a viscosity warning");
        assert!(mu.targets.contains(&ReadinessTarget {
            kind: ReadinessTargetKind::Conductor,
            id: "conv".into()
        }));
    }

    /// Every shipped example is ready: no readiness check warns.  A genuine
    /// warning goes in `ALLOWED` with its reason.
    #[test]
    fn no_shipped_example_has_a_readiness_warning() {
        const ALLOWED: [(&str, &str, &str); 0] = [];
        let dir = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
        let index: Value =
            serde_json::from_str(&std::fs::read_to_string(format!("{dir}/index.json")).unwrap())
                .unwrap();
        let examples = index["examples"].as_array().unwrap();
        assert!(examples.len() >= 27, "{}", examples.len());
        for e in examples {
            let file = e["file"].as_str().unwrap();
            let slug = e["slug"].as_str().unwrap();
            let text = std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
            let config = openflume_core::text::parse_text(&text)
                .document
                .unwrap_or_else(|| panic!("{file} did not parse"));
            for check in assess_model_readiness(&config) {
                if check.status == ReadinessStatus::Ok
                    || ALLOWED
                        .iter()
                        .any(|(s, id, _reason)| *s == slug && *id == check.id)
                {
                    continue;
                }
                panic!(
                    "{slug}: readiness check {} is {:?}: {}",
                    check.id, check.status, check.detail
                );
            }
        }
    }

    #[test]
    fn fluids_with_transport_models_produce_no_warning_or_check() {
        let config = cfg(&with_correlation_conductor(real("Nitrogen")));
        assert!(transport_model_warnings(&config).is_empty());
        assert!(
            assess_model_readiness(&config)
                .iter()
                .all(|c| c.id != "transport")
        );
    }

    #[test]
    fn missing_conductivity_warns_only_where_a_correlation_reads_it() {
        // HydrogenSulfide: viscosity model, no thermal-conductivity model.
        let plain = cfg(&real("HydrogenSulfide"));
        assert!(transport_model_warnings(&plain).is_empty());
        let w =
            transport_model_warnings(&cfg(&with_correlation_conductor(real("HydrogenSulfide"))));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].message.contains("thermal-conductivity"),
            "{}",
            w[0].message
        );
        assert_eq!(
            w[0].targets,
            [ReadinessTarget {
                kind: ReadinessTargetKind::Conductor,
                id: "conv".into()
            }]
        );
    }

    #[test]
    fn external_transport_and_rejected_fluids_are_not_double_reported() {
        let mut raw = real("NitrousOxide");
        raw["fluid"]["params"]["transport"] = json!("external");
        assert!(transport_model_warnings(&cfg(&raw)).is_empty());
        // CarbonMonoxide (non-curated, no viscosity) is a validation error.
        let co = cfg(&real("CarbonMonoxide"));
        assert!(!validate_network(&co).is_empty());
        assert!(transport_model_warnings(&co).is_empty());
    }
}
