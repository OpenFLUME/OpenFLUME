//! `result_findings` — deterministic reading of a solved result.
//!
//! Port of `src/ui/tests/resultFindings.test.ts` (the rules over `assess_result`;
//! the file lives under `src/ui/tests` only because its last block solves the
//! shipped examples), plus a replay of the TypeScript implementation on 300
//! pseudo-random results (`golden/gen_result_findings_cases.ts`) that pins the
//! number formatting (3-significant-digit ties, exponent form) exactly.
//!
//! Every rule must be explainable and must not fire on a healthy answer: a
//! findings strip that cries wolf on the shipped examples is worse than no
//! strip. The last block therefore solves real models and asserts that nothing
//! alarming is reported — those need the steady solver and are pending.

use openflume_core::config::decode_network_config;
use openflume_core::result_findings::{
    FindingSeverity, FindingTarget, FindingTargetKind, ResultFinding, ResultRef, assess_result,
};
use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};
use serde_json::{Value, json};

/// A steady-style fixture config: the given branches/nodes with minimal pipes.
fn config(branches: &[(&str, &str, &str, Option<&str>)], nodes: &[(&str, &str)]) -> NetworkConfig {
    let nodes: Vec<Value> = nodes
        .iter()
        .map(|(id, ty)| json!({ "id": id, "type": ty, "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }))
        .collect();
    let branches: Vec<Value> = branches
        .iter()
        .map(|(id, from, to, label)| {
            let mut b = json!({ "id": id, "from": from, "to": to,
                "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } });
            if let Some(l) = label {
                b["label"] = json!(l);
            }
            b
        })
        .collect();
    decode_network_config(&json!({
        "meta": { "name": "fixture", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches,
    }))
    .unwrap()
}

/// A steady result with the given per-branch fields (defaults like the TS
/// fixture: mdot 0, velocity 1, dP 0, reynolds 9000).
fn result(branches: &[(&str, Value)], warnings: Option<&[&str]>) -> SteadyResult {
    let mut bs = serde_json::Map::new();
    for (id, fields) in branches {
        let mut rec = json!({ "mdot": 0, "velocity": 1, "dP": 0, "reynolds": 9000 });
        for (k, v) in fields.as_object().unwrap() {
            rec[k] = v.clone();
        }
        bs.insert((*id).to_string(), rec);
    }
    let mut r = json!({ "converged": true, "iterations": 3, "residual": 1e-10,
        "nodes": {}, "branches": bs });
    if let Some(w) = warnings {
        r["warnings"] = json!(w);
    }
    serde_json::from_value(r).unwrap()
}

fn assess(cfg: &NetworkConfig, res: &SteadyResult) -> Vec<ResultFinding> {
    assess_result(Some(cfg), Some(ResultRef::Steady(res)))
}

fn ids(findings: &[ResultFinding]) -> Vec<&str> {
    findings.iter().map(|f| f.id.as_str()).collect()
}

fn t(kind: FindingTargetKind, id: &str) -> FindingTarget {
    FindingTarget {
        kind,
        id: id.to_string(),
    }
}

const IN_OUT: [(&str, &str); 2] = [("in", "boundary"), ("out", "boundary")];
const IN_M_OUT: [(&str, &str); 3] = [("in", "boundary"), ("m", "internal"), ("out", "boundary")];

mod assess_result_rules {
    use super::*;

    #[test]
    fn says_nothing_about_a_clean_balanced_result() {
        let cfg = config(
            &[("b1", "in", "m", None), ("b2", "m", "out", None)],
            &IN_M_OUT,
        );
        let res = result(
            &[
                ("b1", json!({ "mdot": 1, "dP": 1000 })),
                ("b2", json!({ "mdot": 1, "dP": 1000 })),
            ],
            None,
        );
        assert!(assess(&cfg, &res).is_empty());
    }

    #[test]
    fn reports_reverse_flow_and_names_the_branches() {
        let cfg = config(&[("b1", "in", "out", Some("Return leg"))], &IN_OUT);
        let findings = assess(&cfg, &result(&[("b1", json!({ "mdot": -1 }))], None));
        assert!(ids(&findings).contains(&"reverse-flow"));
        let f = findings.iter().find(|x| x.id == "reverse-flow").unwrap();
        assert!(f.detail.contains("Return leg"));
        assert_eq!(f.targets, vec![t(FindingTargetKind::Branch, "b1")]);
        assert_eq!(
            f.detail,
            "1 branch flows against the drawn direction: Return leg. Legitimate in a loop; a surprise elsewhere."
        );
    }

    #[test]
    fn escalates_near_sonic_to_sonic_at_mach_1() {
        let cfg = config(&[("b1", "in", "out", Some("Nozzle"))], &IN_OUT);
        let near = assess(
            &cfg,
            &result(&[("b1", json!({ "mdot": 1, "mach": 0.85 }))], None),
        );
        assert_eq!(
            near.iter().find(|f| f.id == "near-sonic").unwrap().severity,
            FindingSeverity::Info
        );
        let sonic = assess(
            &cfg,
            &result(&[("b1", json!({ "mdot": 1, "mach": 1.4 }))], None),
        );
        let f = sonic.iter().find(|x| x.id == "near-sonic").unwrap();
        assert_eq!(f.severity, FindingSeverity::Warn);
        assert_eq!(f.label, "Sonic flow");
        assert!(f.detail.contains("Nozzle"));
        assert_eq!(
            f.detail,
            "Nozzle reaches Mach 1.4. Compressible effects dominate here."
        );
    }

    #[test]
    fn does_not_flag_comfortably_subsonic_flow() {
        let cfg = config(&[("b1", "in", "out", None)], &IN_OUT);
        let res = result(&[("b1", json!({ "mdot": 1, "mach": 0.2 }))], None);
        assert!(!ids(&assess(&cfg, &res)).contains(&"near-sonic"));
    }

    #[test]
    fn names_the_component_that_dominates_the_pressure_drop() {
        let cfg = config(
            &[
                ("b1", "in", "m", Some("Feed")),
                ("b2", "m", "out", Some("Control valve")),
            ],
            &IN_M_OUT,
        );
        let findings = assess(
            &cfg,
            &result(
                &[
                    ("b1", json!({ "mdot": 1, "dP": 500 })),
                    ("b2", json!({ "mdot": 1, "dP": 9500 })),
                ],
                None,
            ),
        );
        let f = findings.iter().find(|x| x.id == "dominant-loss").unwrap();
        assert!(f.detail.contains("Control valve"));
        assert!(f.detail.contains("95%"));
        assert_eq!(f.targets, vec![t(FindingTargetKind::Branch, "b2")]);
        assert_eq!(
            f.detail,
            "Control valve takes 95% of the network's total pressure drop (9500 Pa of 10000 Pa). Size this component first."
        );
    }

    #[test]
    fn stays_quiet_when_the_loss_is_spread_evenly() {
        let cfg = config(
            &[("b1", "in", "m", None), ("b2", "m", "out", None)],
            &IN_M_OUT,
        );
        let res = result(
            &[
                ("b1", json!({ "mdot": 1, "dP": 1000 })),
                ("b2", json!({ "mdot": 1, "dP": 1000 })),
            ],
            None,
        );
        assert!(!ids(&assess(&cfg, &res)).contains(&"dominant-loss"));
    }

    #[test]
    fn reports_a_steady_mass_imbalance_as_an_error() {
        let cfg = config(
            &[("b1", "in", "j", None), ("b2", "j", "out", None)],
            &[("in", "boundary"), ("j", "internal"), ("out", "boundary")],
        );
        // 1 kg/s in, 0.5 out: the junction is inventing or losing mass.
        let findings = assess(
            &cfg,
            &result(
                &[
                    ("b1", json!({ "mdot": 1, "dP": 100 })),
                    ("b2", json!({ "mdot": 0.5, "dP": 100 })),
                ],
                None,
            ),
        );
        let f = findings.iter().find(|x| x.id == "mass-imbalance").unwrap();
        assert_eq!(f.severity, FindingSeverity::Error);
        assert_eq!(f.targets, vec![t(FindingTargetKind::Node, "j")]);
        // Severity ordering puts it first.
        assert_eq!(findings[0].id, "mass-imbalance");
        assert_eq!(
            f.detail,
            "j carries a net 0.5 kg/s against 1.5 kg/s through it (33%). Tighten the tolerance or check the boundary conditions before trusting these numbers."
        );
    }

    #[test]
    fn does_not_apply_the_mass_balance_rule_to_a_transient_run() {
        let cfg = config(
            &[("b1", "in", "j", None), ("b2", "j", "out", None)],
            &[("in", "boundary"), ("j", "internal"), ("out", "boundary")],
        );
        // A transient node legitimately accumulates.
        let transient: TransientResult = serde_json::from_value(json!({
            "converged": true,
            "times": [0, 1],
            "nodes": {},
            "branches": {
                "b1": { "mdot": [1, 1], "dP": [100, 100] },
                "b2": { "mdot": [0.5, 0.5], "dP": [100, 100] },
            },
        }))
        .unwrap();
        let findings = assess_result(Some(&cfg), Some(ResultRef::Transient(&transient)));
        assert!(!ids(&findings).contains(&"mass-imbalance"));
    }

    #[test]
    fn transient_findings_read_the_last_finite_sample_and_say_so() {
        let cfg = config(&[("b1", "in", "out", Some("Nozzle"))], &IN_OUT);
        let transient: TransientResult = serde_json::from_value(json!({
            "converged": true,
            "times": [0, 1, 2],
            "nodes": {},
            "branches": { "b1": { "mdot": [1, -1, null], "dP": [1, 1, 1], "mach": [0.1, 0.9, null] } },
        }))
        .unwrap();
        let findings = assess_result(Some(&cfg), Some(ResultRef::Transient(&transient)));
        assert_eq!(
            findings
                .iter()
                .map(|f| f.detail.as_str())
                .collect::<Vec<_>>(),
            [
                "1 branch flows against the drawn direction at the final step: Nozzle. Legitimate in a loop; a surprise elsewhere.",
                "Nozzle reaches Mach 0.9 at the final step. Compressible effects dominate here.",
            ]
        );
    }

    #[test]
    fn passes_solver_advisories_through_verbatim() {
        let cfg = config(&[("b1", "in", "out", None)], &IN_OUT);
        let findings = assess(
            &cfg,
            &result(
                &[("b1", json!({ "mdot": 1 }))],
                Some(&["Second-law audit: branch b1 violates the entropy condition"]),
            ),
        );
        assert_eq!(findings[0].label, "Solver advisory");
        assert!(findings[0].detail.contains("entropy condition"));
        assert_eq!(findings[0].severity, FindingSeverity::Warn);
    }

    #[test]
    fn never_fails_on_absent_input() {
        assert!(assess_result(None, None).is_empty());
        let cfg = config(&[("b1", "in", "out", None)], &IN_OUT);
        assert!(assess_result(Some(&cfg), None).is_empty());
        let res = result(&[], None);
        assert!(assess_result(None, Some(ResultRef::Steady(&res))).is_empty());
    }
}

mod shipped_examples_stay_quiet {
    // A converged shipped model must not produce an error-level finding: those
    // mean "do not trust these numbers", and these numbers are trustworthy.
    // Examples: Sanity: orifice hand-calc, Three-pipe junction, Water
    // distribution network, Heated pipe with radiating wall (conjugate HT),
    // Water-water counterflow heat exchanger.
    use super::*;

    #[test]
    fn reports_no_error_for_each_steady_example() {
        for slug in [
            "sanity-orifice-hand-calc",
            "three-pipe-junction",
            "water-distribution-network",
            "heated-pipe-with-radiating-wall-conjugate-ht",
            "water-water-counterflow-heat-exchanger",
        ] {
            let path = format!("{}/../../examples/{slug}.fn", env!("CARGO_MANIFEST_DIR"));
            let cfg = openflume_core::text::parse_text(&std::fs::read_to_string(path).unwrap())
                .config
                .unwrap();
            let res = openflume_core::solver::solve_steady(&cfg, Default::default()).unwrap();
            assert!(res.converged, "{slug}");
            let errors: Vec<String> = assess_result(Some(&cfg), Some(ResultRef::Steady(&res)))
                .into_iter()
                .filter(|f| f.severity == FindingSeverity::Error)
                .map(|f| format!("{}: {}", f.id, f.detail))
                .collect();
            assert!(errors.is_empty(), "{slug}: {errors:?}");
        }
    }
}

/* ------------------------------------------------------------------ */
/* TypeScript cross-check                                              */
/* ------------------------------------------------------------------ */

mod typescript_golden {
    use super::*;

    #[test]
    fn findings_match_the_typescript_implementation_on_300_pseudo_random_results() {
        let golden: Value =
            serde_json::from_str(include_str!("golden/result_findings_cases.json")).unwrap();
        let cfg = decode_network_config(&golden["config"]).unwrap();
        let cases = golden["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 300);
        let mut seen = std::collections::BTreeSet::new();
        for (i, case) in cases.iter().enumerate() {
            let findings = if case["steady"] == true {
                let res: SteadyResult =
                    serde_json::from_value(fill_steady(&case["result"])).unwrap();
                assess_result(Some(&cfg), Some(ResultRef::Steady(&res)))
            } else {
                let res: TransientResult = serde_json::from_value(case["result"].clone()).unwrap();
                assess_result(Some(&cfg), Some(ResultRef::Transient(&res)))
            };
            let got = serde_json::to_value(&findings).unwrap();
            assert_eq!(got, case["findings"], "case {i}");
            for f in &findings {
                seen.insert(f.id.clone());
            }
        }
        for id in [
            "reverse-flow",
            "near-sonic",
            "dominant-loss",
            "mass-imbalance",
            "solver-warning-0",
        ] {
            assert!(seen.contains(id), "corpus never produced {id}");
        }
    }

    /// The TypeScript fixture omits fields the Rust steady branch result
    /// requires (velocity, reynolds); findings never read them.
    fn fill_steady(result: &Value) -> Value {
        let mut r = result.clone();
        for rec in r["branches"].as_object_mut().unwrap().values_mut() {
            rec["velocity"] = json!(1);
            rec["reynolds"] = json!(9000);
            if rec["mach"].is_null() {
                rec.as_object_mut().unwrap().remove("mach");
            }
        }
        r
    }
}
