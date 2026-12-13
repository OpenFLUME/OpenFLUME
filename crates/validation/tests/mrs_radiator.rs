//! MRS radiator case (port of `mrsRadiator.test.ts`; protocol in
//! `docs/validation/mrs-protocol.md`): data and registry integrity, builder
//! size and bookkeeping, the convection expression against an independent
//! implementation, the energy and mass closure of a panel, and the agreement of
//! one tube with the independent hand calculation
//! (`scripts/reference/mrs_hand_calc.py`).
//!
//! The panel solves are `#[ignore]`d until the steady solver is ported
//! (PORTING.md); everything else, plus the cross-check of the builder, the
//! readers and the metrics against the TypeScript implementation, runs now.

mod support;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use openflume_core::schema::BranchComponent;
use openflume_core::usercode::expression::{Scope, compile_expression};
use openflume_validation::mrs_data::*;
use openflume_validation::mrs_radiator::*;
use serde_json::{Value, json};
use support::{assert_json_close, config_json, digitized_dir, golden, solve_steady};

fn read(f: &str) -> String {
    std::fs::read_to_string(digitized_dir().join("mrs").join(f)).unwrap()
}

fn registry() -> &'static [MrsRegistryEntry] {
    static R: OnceLock<Vec<MrsRegistryEntry>> = OnceLock::new();
    R.get_or_init(|| read_registry(&read("mrs_test_point_registry.csv")).unwrap())
}

fn outlets() -> &'static indexmap::IndexMap<String, BTreeMap<u32, MrsPanelOutlet>> {
    static R: OnceLock<indexmap::IndexMap<String, BTreeMap<u32, MrsPanelOutlet>>> = OnceLock::new();
    R.get_or_init(|| read_panel_outlets(&read("mrs_panel_outlets_figs15_33.csv")))
}

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.powi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

#[test]
fn parses_quoted_csv_fields() {
    assert_eq!(
        parse_csv("a,\"b,c\",d\n1,2,3\n"),
        vec![vec!["a", "b,c", "d"], vec!["1", "2", "3"]]
    );
}

#[test]
fn holds_the_primary_set_fixed_by_the_protocol() {
    let mut primary: Vec<&str> = registry()
        .iter()
        .filter(|r| r.set == MrsSet::Primary)
        .map(|r| r.test_point.as_str())
        .collect();
    primary.sort_unstable();
    let mut want = [
        "1A", "4", "32", "51", "10", "49", "53", "54", "55", "59", "27",
    ];
    want.sort_unstable();
    assert_eq!(primary, want);
    // Panel outlets with a test value in the primary set: 10 points x 8 + TP10 x 4.
    let mut n = 0;
    for e in registry().iter().filter(|r| r.set == MrsSet::Primary) {
        for p in e.legs.iter().flatten() {
            if outlets()
                .get(&e.test_point)
                .and_then(|o| o.get(p))
                .and_then(|o| o.test_f)
                .is_some()
            {
                n += 1;
            }
        }
    }
    assert_eq!(n, 84);
}

#[test]
fn applies_the_exclusions_and_data_decisions_recorded_in_the_protocol() {
    let by = |tp: &str| registry().iter().find(|r| r.test_point == tp).unwrap();
    assert_eq!(by("56").set, MrsSet::Excluded);
    for tp in ["17", "17A", "36", "47"] {
        assert_eq!(by(tp).set, MrsSet::Excluded);
    }
    assert_eq!(by("14").set, MrsSet::Secondary);
    assert_eq!(by("45").set, MrsSet::Secondary);
    assert_eq!(by("51").sides, 2);
    // TP59 uses Volume II Appendix A (Table 2 repeats TP54).
    close(by("59").flux[&1], 129.3, 6);
    close(by("59").flux[&8], 11.1, 6);
    close(by("54").flux[&1], 130.2, 6);
    // Inlet and flow of TP54 to TP59 are the test values from the maps.
    close(by("54").tin_f, 163.7, 6);
    assert_eq!(by("59").total_flow_lbhr, 1975.0);
}

#[test]
fn has_leg_fractions_that_sum_to_one_and_cover_each_leg() {
    for e in registry().iter().filter(|r| !r.fractions.is_empty()) {
        assert_eq!(e.fractions.len(), e.legs.len());
        close(e.fractions.iter().sum::<f64>(), 1.0, 4);
        for p in e.legs.iter().flatten() {
            assert!(e.flux.contains_key(p), "{} panel {p}", e.test_point);
        }
    }
}

#[test]
fn splits_the_flow_equally_or_by_tube_length_over_eleven_tubes() {
    let eq = tube_fractions(0.0, None);
    assert_eq!(eq.len(), 11);
    close(eq.iter().sum::<f64>(), 1.0, 12);
    close(eq[0], 1.0 / 11.0, 12);
    let len = tube_fractions(1.0, None);
    close(len.iter().sum::<f64>(), 1.0, 12);
    close(len[10] / len[0], 23.0 / 3.0, 10);
}

#[test]
fn builds_the_documented_sizes_for_one_panel() {
    let (config, index) = build_mrs_panel_network(
        &MrsPanelSpec {
            panel: 1,
            mdot: 0.1,
            tin_f: 150.0,
            flux: 100.0,
            sides: 1,
            tubes: None,
        },
        &MrsOptionsPartial::default(),
    )
    .unwrap();
    // 11 tubes x 8 segments x (2 wall + 5 fin) solid unknowns, plus the sink.
    assert_eq!(index.n_solid, 11 * 8 * 7);
    assert_eq!(index.n_solid, 616);
    assert_eq!(config.solid_nodes.as_ref().unwrap().len(), 617);
    // 11 x 8 fluid nodes and the mixing node.
    assert_eq!(index.n_fluid, 89);
    let total: f64 = MRS_GEOMETRY.tube_lengths_ft.iter().sum();
    assert_eq!(total, 143.0);
}

#[test]
fn imposes_the_flow_at_each_tube_inlet_and_anchors_the_pressure_elsewhere() {
    let (config, index) = build_mrs_panel_network(
        &MrsPanelSpec {
            panel: 3,
            mdot: 0.1,
            tin_f: 150.0,
            flux: 100.0,
            sides: 1,
            tubes: Some(vec![0, 5]),
        },
        &MrsOptionsPartial {
            segments: Some(3),
            fin_nodes: Some(2),
            ..Default::default()
        },
    )
    .unwrap();
    let sources: Vec<_> = config
        .branches
        .iter()
        .filter(|b| matches!(b.component, BranchComponent::FlowSource { .. }))
        .collect();
    // One flowSource per tube, drawing from the inlet boundary.
    assert_eq!(
        sources.iter().map(|b| b.from.as_str()).collect::<Vec<_>>(),
        ["in", "in"]
    );
    let total: f64 = sources
        .iter()
        .map(|b| match &b.component {
            BranchComponent::FlowSource { mass_flow, .. } => mass_flow.value().unwrap(),
            _ => unreachable!(),
        })
        .sum();
    close(total, 0.1, 12);
    // Everything else is a viscosity-free resistance.
    let others: std::collections::BTreeSet<&str> = config
        .branches
        .iter()
        .filter(|b| !matches!(b.component, BranchComponent::FlowSource { .. }))
        .map(|b| b.component.type_name())
        .collect();
    assert_eq!(others.into_iter().collect::<Vec<_>>(), ["resistance"]);
    // The tube outlets and the panel flow end at the pressure boundary.
    assert!(
        config
            .branches
            .iter()
            .any(|b| b.id == "b_out" && b.to == "out")
    );
    assert_eq!(index.mix, "mix");
}

// ---- the convection expression ----------------------------------------------------

fn mu_fit(t: f64) -> f64 {
    let x = (t - 280.0) / 100.0;
    MRS_R21_TRANSPORT
        .c
        .iter()
        .enumerate()
        .map(|(i, ci)| ci * x.powi(i as i32))
        .sum::<f64>()
        .exp()
}

fn k_fit(t: f64) -> f64 {
    let x = (t - 280.0) / 100.0;
    MRS_R21_TRANSPORT
        .d
        .iter()
        .enumerate()
        .map(|(i, di)| di * x.powi(i as i32))
        .sum()
}

#[test]
fn fits_the_committed_r21_transport_table_within_0_4_and_0_25_percent() {
    let table = parse_csv_records(&read("mrs_r21_transport_table.csv"));
    assert!(!table.is_empty());
    for r in table {
        let t: f64 = r["T_K"].parse().unwrap();
        let mu: f64 = r["mu_Pa_s"].parse().unwrap();
        let k: f64 = r["k_W_mK"].parse().unwrap();
        assert!((mu_fit(t) / mu - 1.0).abs() < 0.004, "mu at {t} K");
        assert!((k_fit(t) / k - 1.0).abs() < 0.0025, "k at {t} K");
    }
}

/// Independent implementation: Gnielinski with the laminar blend, written out.
fn nu_ref(re: f64, pr: f64, lam: f64) -> f64 {
    let gn = |r: f64| {
        let f = (0.79 * r.ln() - 1.64).powi(-2);
        ((f / 8.0) * (r - 1000.0) * pr)
            / (1.0 + 12.7 * (f / 8.0).sqrt() * (pr.powf(2.0 / 3.0) - 1.0))
    };
    if re <= 2300.0 {
        return lam;
    }
    if re >= 4000.0 {
        return gn(re);
    }
    let w = (re - 2300.0) / 1700.0;
    (1.0 - w) * lam + w * gn(4000.0)
}

fn convection_params() -> Scope {
    let mut params = Scope::new()
        .with("muScale", 1.0)
        .with("kScale", 1.0)
        .with("nuLam", 3.66)
        .with("hScale", 1.0);
    for (i, v) in MRS_R21_TRANSPORT.c.iter().enumerate() {
        params.set(format!("c{i}"), *v);
    }
    for (i, v) in MRS_R21_TRANSPORT.d.iter().enumerate() {
        params.set(format!("d{i}"), *v);
    }
    params
}

#[test]
fn matches_an_independent_nusselt_blend_across_laminar_transition_and_turbulent() {
    let expr = compile_expression(&mrs_convection_expression()).unwrap();
    let d = MRS_GEOMETRY.id;
    let cp = 1000.0;
    for tf in [230.0, 270.0, 310.0, 350.0] {
        for re in [1500.0, 2300.0, 3100.0, 4000.0, 9000.0] {
            let mu = mu_fit(tf);
            let g = (re * mu) / d;
            let scope = Scope::new()
                .with("Tf", tf)
                .with("G", g)
                .with("D", d)
                .with("cp", cp)
                .with("params", convection_params().into_value());
            let h = expr.evaluate_number(&scope).unwrap();
            let k = k_fit(tf);
            let href = (nu_ref(re, (cp * mu) / k, 3.66) * k) / d;
            assert!((h / href - 1.0).abs() < 1e-9, "Tf={tf} Re={re}");
        }
    }
}

// ---- panel solves (pending the steady solver) -------------------------------------

fn tp1a_leg_one_tube() -> MrsLegSpec {
    MrsLegSpec {
        panels: vec![1],
        mdot: 50.0 * LBHR_TO_KGS,
        tin_f: 178.3,
        flux: BTreeMap::from([(1, 135.0)]),
        sides: 1,
        tubes: Some(vec![5]),
    }
}

#[test]
#[ignore = "pending: solver port"]
fn closes_the_panel_heat_and_mass_balances_and_agrees_with_the_hand_calculation_for_one_tube() {
    // TP1A panel 1 conditions, tube 6 only (50 lb/hr), segment refinement.
    let leg = tp1a_leg_one_tube();
    let t4 = &solve_mrs_leg_chained(
        &solve_steady,
        &leg,
        &MrsOptionsPartial {
            segments: Some(4),
            ..Default::default()
        },
    )
    .unwrap()[0];
    let t8 = &solve_mrs_leg_chained(
        &solve_steady,
        &leg,
        &MrsOptionsPartial {
            segments: Some(8),
            ..Default::default()
        },
    )
    .unwrap()[0];
    for r in [t4, t8] {
        assert!(r.converged);
        assert!(r.energy_closure < MRS_CLOSURE_LIMIT);
        assert!(r.mass_closure < 1e-9);
        // Pressures are anchored: within a kilopascal of the loop pressure.
        assert!(r.max_pressure_offset < 1e3);
    }
    // The cell-outlet scheme converges from above and is first order.
    assert!(t4.tout_f > t8.tout_f);
    assert!(t8.tout_f > 142.34);
    let extrapolated = 2.0 * t8.tout_f - t4.tout_f;
    // Hand calculation (scripts/reference/mrs_hand_calc.py tube_march, 192
    // segments, same properties and fin conductivity 200.9 vs 201): 142.33 F.
    assert!((extrapolated - 142.33).abs() < 0.25);
}

#[test]
#[ignore = "pending: solver port"]
fn does_not_fail_when_the_requested_tolerance_is_below_the_round_off_floor() {
    // Regression for the first failure of this case.  A tolerance of 1e-11 is
    // under the raw-residual floor set by the pressure rows (1.5e-10), the solve
    // returns converged = false and its mixing node sits on the dome boundary
    // (T = 379.098 K = Tsat(R21, 1.5 MPa), where a PT flash throws).  The
    // closure used to throw TwoPhaseError.  Now the ladder loosens the tolerance
    // and returns a converged result.
    let r = &solve_mrs_leg_chained(
        &solve_steady,
        &tp1a_leg_one_tube(),
        &MrsOptionsPartial {
            segments: Some(4),
            tolerance: Some(1e-11),
            ..Default::default()
        },
    )
    .unwrap()[0];
    assert!(r.converged);
    assert!(r.tolerance > 1e-11);
    assert!(r.tout_f > 140.0);
    assert!(r.tout_f < 150.0);
}

#[test]
#[ignore = "pending: solver port"]
fn runs_the_tp1a_chain_of_four_full_panels_at_4_segments_against_the_hand_calculation_and_the_test()
{
    // System-level check of the primary trace (the full N = 8 and N = 16 runs
    // are in scripts/mrs-validation-report.ts).  Measured at N = 4, panels
    // 1, 3, 4, 2 of the first TP1A chain (about 6 s):
    //   OpenFLUME 145.94, 124.91, 111.90, 103.70 F
    //   hand calc 144.00, 122.49, 109.66, 101.82 F  (OpenFLUME - hand 1.94, 2.42, 2.24, 1.88)
    //   test      139.2,  118.0,  105.0,   98.0 F   (OpenFLUME - test 6.74, 6.91, 6.90, 5.70)
    // The N = 4 scheme is first order and the segmented scheme overpredicts by
    // about 2 F, which the N = 8 and N = 16 runs of the report remove.  Gates
    // are 1.5 times the largest measured difference.
    let e = registry()
        .iter()
        .find(|r| r.test_point == "1A")
        .expect("TP1A missing");
    let hand: Vec<CsvRecord> = parse_csv_records(&read("mrs_hand_calc_results.csv"))
        .into_iter()
        .filter(|r| r["test_point"] == "1A")
        .collect();
    let hand_of = |p: u32| -> f64 {
        hand.iter()
            .find(|r| r["panel"].parse::<u32>().unwrap() == p)
            .unwrap()["Tout_calc_F"]
            .parse()
            .unwrap()
    };
    let leg = MrsLegSpec {
        panels: e.legs[0].clone(),
        mdot: e.total_flow_lbhr * e.fractions[0] * LBHR_TO_KGS,
        tin_f: e.tin_f,
        flux: e.flux.clone(),
        sides: e.sides,
        tubes: None,
    };
    let runs = solve_mrs_leg_chained(
        &solve_steady,
        &leg,
        &MrsOptionsPartial {
            segments: Some(4),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        runs.iter().map(|r| r.panel).collect::<Vec<_>>(),
        [1, 3, 4, 2]
    );
    let mut prev = e.tin_f;
    for r in &runs {
        assert!(r.converged);
        assert!(r.energy_closure < MRS_CLOSURE_LIMIT);
        assert!(r.mass_closure < 1e-9);
        assert!(r.tout_f < prev);
        prev = r.tout_f;
        let test = outlets()["1A"][&r.panel].test_f.unwrap();
        assert!((r.tout_f - hand_of(r.panel)).abs() < 3.7);
        assert!((r.tout_f - test).abs() < 10.4);
    }
}

#[test]
fn computes_simple_error_statistics() {
    let s = error_stats(&[3.0, -4.0]);
    assert_eq!(s.n, 2);
    close(s.rms, 12.5f64.sqrt(), 12);
    assert_eq!(s.max_abs, 4.0);
    close(s.bias, -0.5, 12);
}

// ---- cross-check against the TypeScript implementation ------------------------------

#[test]
fn the_convection_expression_text_is_the_typescript_one() {
    let g = golden("pure_cases.json");
    assert_eq!(
        g["mrsExpression"].as_str().unwrap(),
        mrs_convection_expression()
    );
    let expr = compile_expression(&mrs_convection_expression()).unwrap();
    for c in g["mrsH"].as_array().unwrap() {
        let (tf, re, want) = (
            c["Tf"].as_f64().unwrap(),
            c["re"].as_f64().unwrap(),
            c["h"].as_f64().unwrap(),
        );
        let d = MRS_GEOMETRY.id;
        let scope = Scope::new()
            .with("Tf", tf)
            .with("G", (re * 1e-4) / d)
            .with("D", d)
            .with("cp", 1000.0)
            .with("params", convection_params().into_value());
        let have = expr.evaluate_number(&scope).unwrap();
        assert!(
            (have - want).abs() <= 1e-12 * want.abs(),
            "h({tf}, {re}): {have} vs {want}"
        );
    }
}

fn registry_json(e: &MrsRegistryEntry) -> Value {
    let flux: serde_json::Map<String, Value> = e
        .flux
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
    let mut o = json!({
        "testPoint": e.test_point, "configuration": e.configuration, "legs": e.legs,
        "set": e.set.as_str(), "setReason": e.set_reason, "sides": e.sides, "tinF": e.tin_f,
        "totalFlowLbhr": e.total_flow_lbhr, "fractions": e.fractions, "flux": flux,
    });
    if let Some(v) = e.tmix_main_test_f {
        o["tmixMainTestF"] = json!(v);
    }
    if let Some(v) = e.tmix_main_1973_f {
        o["tmixMain1973F"] = json!(v);
    }
    o
}

#[test]
fn readers_equal_the_typescript_readers_on_the_committed_csvs() {
    let g = golden("pure_cases.json");
    let have: Vec<Value> = registry().iter().map(registry_json).collect();
    assert_json_close(&Value::Array(have), &g["mrsRegistry"], 0.0, "registry");

    let panel_outlets: serde_json::Map<String, Value> = outlets()
        .iter()
        .map(|(tp, panels)| {
            let m: serde_json::Map<String, Value> = panels
                .iter()
                .map(|(p, o)| {
                    let mut v = serde_json::Map::new();
                    if let Some(t) = o.test_f {
                        v.insert("testF".into(), json!(t));
                    }
                    if let Some(t) = o.model_1973_f {
                        v.insert("model1973F".into(), json!(t));
                    }
                    (p.to_string(), Value::Object(v))
                })
                .collect();
            (tp.clone(), Value::Object(m))
        })
        .collect();
    assert_json_close(
        &Value::Object(panel_outlets),
        &g["mrsOutlets"],
        0.0,
        "outlets",
    );

    let system = read_system_outlets(&read("mrs_system_outlets_figs15_33.csv"));
    let sys: serde_json::Map<String, Value> = system
        .iter()
        .map(|(tp, o)| {
            let mut v = serde_json::Map::new();
            if let Some(t) = o.tmix_main_test_f {
                v.insert("tmixMainTestF".into(), json!(t));
            }
            if let Some(t) = o.tmix_main_1973_f {
                v.insert("tmixMain1973F".into(), json!(t));
            }
            (tp.clone(), Value::Object(v))
        })
        .collect();
    assert_json_close(&Value::Object(sys), &g["mrsSystem"], 0.0, "system outlets");

    let csv = parse_csv("a,\"b,c\",d\n1,2,3\r\n\"x \"\"q\"\" y\",,\n\n5");
    assert_json_close(&json!(csv), &g["mrsCsv"], 0.0, "csv");
    let stats = [error_stats(&[3.0, -4.0]), error_stats(&[])];
    // NaN fields are `null` in JSON.
    let stats_json: Vec<Value> = stats
        .iter()
        .map(|s| json!({"n": s.n, "rms": s.rms, "maxAbs": s.max_abs, "bias": s.bias}))
        .collect();
    assert_json_close(
        &Value::Array(stats_json),
        &g["errorStats"],
        0.0,
        "errorStats",
    );
}

#[test]
fn point_metrics_and_summary_equal_the_typescript_values() {
    let g = golden("pure_cases.json");
    let system = read_system_outlets(&read("mrs_system_outlets_figs15_33.csv"));
    // The same enthalpy stand-in as the generator: h = 2000 T + 0.5 T².
    let h = |t_f: f64| 2000.0 * t_f + 0.5 * t_f * t_f;
    let h_inv = |j: f64| (-2000.0 + (2000.0 * 2000.0 + 2.0 * j).sqrt()) / 1.0;
    let empty = BTreeMap::new();
    let points: Vec<MrsPointMetrics> = registry()
        .iter()
        .filter(|e| e.set != MrsSet::Excluded && !e.legs.is_empty())
        .map(|e| {
            let o = outlets().get(&e.test_point).unwrap_or(&empty);
            let calc: MrsPointResult = e
                .legs
                .iter()
                .flatten()
                .map(|p| (*p, o.get(p).and_then(|x| x.test_f).unwrap_or(e.tin_f) + 1.5))
                .collect();
            point_metrics(e, &calc, o, system.get(&e.test_point), &h, &h_inv)
        })
        .collect();
    let points_json: Vec<Value> = points
        .iter()
        .map(|p| {
            let mut o = serde_json::Map::new();
            o.insert("testPoint".into(), json!(p.test_point));
            o.insert(
                "panelErrors".into(),
                Value::Array(
                    p.panel_errors
                        .iter()
                        .map(|e| {
                            let mut m = json!({"panel": e.panel, "calc": e.calc, "test": e.test});
                            if let Some(v) = e.model_1973 {
                                m["model1973"] = json!(v);
                            }
                            m
                        })
                        .collect(),
                ),
            );
            let triple = |t: &MrsTriple| {
                let mut m = serde_json::Map::new();
                for (k, v) in [
                    ("calc", t.calc),
                    ("test", t.test),
                    ("model1973", t.model_1973),
                ] {
                    if let Some(v) = v {
                        m.insert(k.into(), json!(v));
                    }
                }
                Value::Object(m)
            };
            o.insert("qBank".into(), triple(&p.q_bank));
            o.insert("tmix".into(), triple(&p.tmix));
            let mut pr = serde_json::Map::new();
            for (k, v) in [
                ("test", p.tmix_printed.test),
                ("model1973", p.tmix_printed.model_1973),
            ] {
                if let Some(v) = v {
                    pr.insert(k.into(), json!(v));
                }
            }
            o.insert("tmixPrinted".into(), Value::Object(pr));
            Value::Object(o)
        })
        .collect();
    // Pure arithmetic (no libm beyond sqrt): exact up to a few ulp.
    assert_json_close(&Value::Array(points_json), &g["mrsPoints"], 1e-13, "points");

    let s = summarize(&points);
    let stats =
        |e: &ErrorStats| json!({"n": e.n, "rms": e.rms, "maxAbs": e.max_abs, "bias": e.bias});
    let per_point: serde_json::Map<String, Value> = s
        .per_point_q_pct
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let summary = json!({
        "panelOpenflume": stats(&s.panel_openflume), "panel1973": stats(&s.panel_1973),
        "tmixPrintedOpenflume": stats(&s.tmix_printed_openflume), "tmixPrinted1973": stats(&s.tmix_printed_1973),
        "tmixRecomputedOpenflume": stats(&s.tmix_recomputed_openflume),
        "qBankOpenflumePct": stats(&s.q_bank_openflume_pct), "qBank1973Pct": stats(&s.q_bank_1973_pct),
        "perPointQPct": per_point,
    });
    assert_json_close(&summary, &g["mrsSummary"], 1e-13, "summary");
}

#[test]
fn helpers_variants_and_fractions_equal_the_typescript_values() {
    let g = golden("pure_cases.json");
    for c in g["mrsTubeFractions"].as_array().unwrap() {
        let p = c["p"].as_f64().unwrap();
        // powf vs V8 pow: ulp level.
        assert_json_close(
            &json!(tube_fractions(p, None)),
            &c["f"],
            1e-13,
            "tubeFractions",
        );
        assert_json_close(
            &json!(tube_fractions(p, Some(&[0, 5, 10]))),
            &c["sub"],
            1e-13,
            "tubeFractions(sub)",
        );
    }
    let misc = &g["mrsMisc"];
    let f2k_have: Vec<f64> = [-280.0, 0.0, 150.0, 178.3]
        .iter()
        .map(|f| f2k(*f))
        .collect();
    assert_json_close(&json!(f2k_have), &misc["f2k"], 0.0, "f2k");
    let k2f_have: Vec<f64> = [100.0, 273.15, 400.0].iter().map(|k| k2f(*k)).collect();
    assert_json_close(&json!(k2f_have), &misc["k2f"], 0.0, "k2f");

    let variants = g["mrsVariants"].as_object().unwrap();
    let have = mrs_variants();
    assert_eq!(
        have.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        variants.keys().map(String::as_str).collect::<Vec<_>>()
    );
    for (name, v) in &have {
        let want = &variants[*name];
        assert_eq!(
            want["description"].as_str().unwrap(),
            v.description,
            "{name}"
        );
        // The TypeScript options object holds only the overridden fields.
        let o = v.options;
        let mut have_opts = serde_json::Map::new();
        for (k, val) in [
            ("segments", o.segments.map(|x| x as f64)),
            ("finNodes", o.fin_nodes.map(|x| x as f64)),
            ("emissivity", o.emissivity),
            ("kAl", o.k_al),
            ("fluxScale", o.flux_scale),
            ("muScale", o.mu_scale),
            ("kScale", o.k_scale),
            ("hScale", o.h_scale),
            ("nuLaminar", o.nu_laminar),
            ("splitExponent", o.split_exponent),
            ("twoSidedExtra", o.two_sided_extra),
        ] {
            if let Some(val) = val {
                have_opts.insert(k.into(), json!(val));
            }
        }
        if let Some(w) = o.wall_conduction {
            have_opts.insert("wallConduction".into(), json!(w));
        }
        assert_json_close(&Value::Object(have_opts), &want["options"], 0.0, name);
        let sides = v.sides_override.as_ref().map(|s| {
            Value::Object(
                s.iter()
                    .map(|(k, x)| ((*k).to_string(), json!(x)))
                    .collect(),
            )
        });
        assert_eq!(sides.as_ref(), want.get("sidesOverride"), "{name}");
    }
}

#[test]
fn builder_produces_the_typescript_network_configs() {
    let g = golden("builder_configs.json");
    for case in g["mrs"].as_array().unwrap() {
        let s = &case["spec"];
        let spec = MrsPanelSpec {
            panel: s["panel"].as_u64().unwrap() as u32,
            mdot: s["mdot"].as_f64().unwrap(),
            tin_f: s["tinF"].as_f64().unwrap(),
            flux: s["flux"].as_f64().unwrap(),
            sides: s["sides"].as_u64().unwrap() as u8,
            tubes: s.get("tubes").map(|t| {
                t.as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_u64().unwrap() as usize)
                    .collect()
            }),
        };
        let o = &case["opts"];
        let f = |k: &str| o.get(k).and_then(Value::as_f64);
        let partial = MrsOptionsPartial {
            segments: f("segments").map(|x| x as usize),
            fin_nodes: f("finNodes").map(|x| x as usize),
            emissivity: f("emissivity"),
            k_al: f("kAl"),
            flux_scale: f("fluxScale"),
            mu_scale: f("muScale"),
            k_scale: f("kScale"),
            h_scale: f("hScale"),
            nu_laminar: f("nuLaminar"),
            split_exponent: f("splitExponent"),
            two_sided_extra: f("twoSidedExtra"),
            wall_conduction: o.get("wallConduction").and_then(Value::as_bool),
            tolerance: f("tolerance"),
            max_iterations: f("maxIterations").map(|x| x as u32),
        };
        let (config, index) = build_mrs_panel_network(&spec, &partial).unwrap();
        let label = format!("mrs panel {}", spec.panel);
        assert_json_close(&config_json(&config), &case["config"], 0.0, &label);
        let want = &case["index"];
        assert_eq!(want["mix"].as_str().unwrap(), index.mix);
        assert_eq!(want["nSolid"].as_u64().unwrap() as usize, index.n_solid);
        assert_eq!(want["nFluid"].as_u64().unwrap() as usize, index.n_fluid);
        let tube_flow: serde_json::Map<String, Value> = index
            .tube_flow
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        assert_json_close(&Value::Object(tube_flow), &want["tubeFlow"], 0.0, &label);
    }
}
