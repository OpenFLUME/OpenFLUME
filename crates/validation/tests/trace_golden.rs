//! Cross-check of the trace-objective, baseline, chilldown-metric and TT-WF
//! plumbing against the TypeScript implementation on the REAL corpus
//! (`golden/pure_cases.json`, `golden/gen_validation_cases.test.ts`):
//! morphology features of all 44 traces, the full run comparison of all 11 runs
//! against a synthetic model history, the chilldown-time sweep and the TT-WF
//! summaries.  Everything here is sums, differences, products, quotients and
//! square roots of the same doubles in the same order, so agreement is exact
//! except where noted.

mod support;

use indexmap::IndexMap;
use openflume_core::schema::{TtWfConductorHistory, TtWfRegime};
use openflume_validation::chilldown_metric::*;
use openflume_validation::nbs_chilldown::{
    ChilldownThreshold, ChilldownTimeDefinition, DEFAULT_CHILLDOWN_TIME_DEFINITION, Station,
    station_x_m,
};
use openflume_validation::nbs_trace_corpus::{TraceRun, nbs_trace_runs};
use openflume_validation::trace_baseline::*;
use openflume_validation::trace_objectives::*;
use openflume_validation::ttwf_fluid_front_trace_evaluation::*;
use openflume_validation::ttwf_trace_evaluation::*;
use serde_json::{Value, json};
use support::{assert_json_close, golden, to_json};

#[test]
fn morphology_features_of_every_corpus_trace_equal_the_typescript_ones() {
    let g = golden("pure_cases.json");
    let want = g["features"].as_array().unwrap();
    let mut it = want.iter();
    for run in nbs_trace_runs() {
        for tr in &run.traces {
            let w = it.next().expect("golden trace");
            assert_eq!(w["runId"].as_str().unwrap(), run.run_id);
            assert_eq!(w["station"].as_u64().unwrap(), u64::from(tr.station.id()));
            let sample = TraceSample {
                times_s: tr.times_s.clone(),
                values_k: tr.wall_temps_k.clone(),
            };
            let default = extract_trace_features(&sample, &TraceFeatureOptions::default()).unwrap();
            let with_knee = extract_trace_features(
                &sample,
                &TraceFeatureOptions {
                    knee_threshold_k: Some(run.inlet_liquid_temp_k + 15.0),
                    cold_tail_usable: Some(tr.qc.cold_tail_usable),
                    onset: Some(OnsetOptions::DropFromStart { drop_k: Some(7.0) }),
                    rate_half_window_s: Some(3.0),
                },
            )
            .unwrap();
            let label = format!("{}/stn{}", run.run_id, tr.station.id());
            assert_json_close(
                &to_json(&default),
                &w["default"],
                0.0,
                &format!("{label} default"),
            );
            assert_json_close(
                &to_json(&with_knee),
                &w["withKnee"],
                0.0,
                &format!("{label} withKnee"),
            );
            assert_eq!(
                adaptive_half_window_s(&tr.times_s),
                w["adaptiveHalfWindowS"].as_f64().unwrap(),
                "{label}"
            );
        }
    }
    assert!(it.next().is_none());
}

/// The synthetic model history of the generator (data resampled on a 1 s
/// grid, optionally with a linear pressure field).
fn model(run: &TraceRun, pressures: bool) -> ModelWallHistory {
    let mut times_s = Vec::new();
    let mut t = 0.0;
    while t <= run.time_span_s + 1e-9 {
        times_s.push(t);
        t += 1.0;
    }
    let wall_traces_k = run
        .traces
        .iter()
        .map(|t| {
            times_s
                .iter()
                .map(|&tt| {
                    if tt <= t.times_s[0] {
                        t.wall_temps_k[0]
                    } else if tt >= t.times_s[t.times_s.len() - 1] {
                        t.wall_temps_k[t.wall_temps_k.len() - 1]
                    } else {
                        let i = t.times_s.iter().position(|x| *x >= tt).unwrap();
                        t.wall_temps_k[i.saturating_sub(1)]
                    }
                })
                .collect()
        })
        .collect();
    let mut m = ModelWallHistory {
        wall_x_m: run.traces.iter().map(|t| t.station_exact_m).collect(),
        wall_traces_k,
        times_s: times_s.clone(),
        ..Default::default()
    };
    if pressures {
        let fluid_x = vec![0.0, 30.48, 60.96];
        m.pressure_traces_pa = Some(
            fluid_x
                .iter()
                .map(|x| {
                    times_s
                        .iter()
                        .enumerate()
                        .map(|(k, _)| 4e5 - ((4e5 - 1.1e5) * x) / 60.96 + 100.0 * k as f64)
                        .collect()
                })
                .collect(),
        );
        m.fluid_x_m = Some(fluid_x);
    }
    m
}

#[test]
fn run_comparisons_equal_the_typescript_ones_for_all_11_runs() {
    let g = golden("pure_cases.json");
    let want = g["compareRun"].as_array().unwrap();
    assert_eq!(want.len(), nbs_trace_runs().len());
    let tsat = |p: f64| 60.0 + 2e-4 * p;
    for (run, w) in nbs_trace_runs().iter().zip(want) {
        assert_eq!(w["runId"].as_str().unwrap(), run.run_id);
        let native =
            compare_run_traces(run, &model(run, false), &CompareRunOptions::default()).unwrap();
        assert_json_close(
            &to_json(&native),
            &w["dataNative"],
            0.0,
            &format!("{} dataNative", run.run_id),
        );
        let local = compare_run_traces(
            run,
            &model(run, true),
            &CompareRunOptions {
                knee_margin_k: Some(12.0),
                saturation_temperature_k: Some(&tsat),
            },
        )
        .unwrap();
        assert_json_close(
            &to_json(&local),
            &w["local"],
            0.0,
            &format!("{} local", run.run_id),
        );
    }
}

#[test]
fn solve_plan_equals_the_typescript_plan() {
    let g = golden("pure_cases.json");
    assert_json_close(
        &to_json(&TRACE_BASELINE_SOLVE_PLAN),
        &g["solvePlan"],
        0.0,
        "solvePlan",
    );
}

#[test]
fn chilldown_metric_sweep_equals_the_typescript_one() {
    let g = golden("pure_cases.json");
    let run = nbs_trace_runs()
        .iter()
        .find(|r| r.run_id == "nbs9264-fig12")
        .unwrap();
    let m = model(run, true);
    let tsat = |p: f64| 60.0 + 2e-4 * p;
    let fluid_x = m.fluid_x_m.clone().unwrap();
    let pressures = m.pressure_traces_pa.clone().unwrap();
    let input = ChilldownMetricInput {
        times_s: &m.times_s,
        wall_x_m: &m.wall_x_m,
        wall_traces_k: &m.wall_traces_k,
        fluid_x_m: &fluid_x,
        pressure_traces_pa: &pressures,
        inlet_liquid_temp_k: run.inlet_liquid_temp_k,
        saturation_temperature_k: &tsat,
    };
    let defs = [
        DEFAULT_CHILLDOWN_TIME_DEFINITION,
        ChilldownTimeDefinition {
            station: Station::S3,
            threshold: ChilldownThreshold::AboveInletLiquid { margin_k: 10.0 },
        },
        ChilldownTimeDefinition {
            station: Station::S2,
            threshold: ChilldownThreshold::Fixed { value_k: 100.0 },
        },
    ];
    let results = predicted_chilldown_time_sweep(&input, &defs).unwrap();
    let have: Vec<Value> = results
        .iter()
        .map(|r| {
            let mut o = json!({"stationXM": r.station_x_m, "thresholdK": r.threshold_k});
            for (k, v) in [
                ("timeS", r.time_s),
                ("pLocalLatePa", r.p_local_late_pa),
                ("tSatLocalK", r.t_sat_local_k),
            ] {
                if let Some(v) = v {
                    o[k] = json!(v);
                }
            }
            o
        })
        .collect();
    let want = &g["metric"];
    assert_json_close(&Value::Array(have), &want["results"], 0.0, "sweep");
    let loc = local_saturation_threshold(&fluid_x, &pressures, &tsat, Station::S4, 15.0).unwrap();
    assert_json_close(
        &json!({"thresholdK": loc.threshold_k, "pLocalLatePa": loc.p_local_late_pa, "tSatLocalK": loc.t_sat_local_k}),
        &want["local"],
        0.0,
        "local",
    );
    assert_eq!(station_x_m(Station::S4), 198.0 * 0.3048);
}

#[test]
fn ttwf_and_fluid_front_plumbing_equals_the_typescript_values() {
    let g = golden("pure_cases.json");
    let w = &g["ttwf"];
    let times = [0.0, 1.0, 2.0, 3.0, 4.0];
    let history = TtWfConductorHistory {
        f_wet: vec![0.0, 0.2, 0.6, 1.0, 1.0],
        rewet_latched: vec![false, false, true, true, false],
        regime: vec![
            TtWfRegime::Fb,
            TtWfRegime::Fb,
            TtWfRegime::Nb,
            TtWfRegime::Nb,
            TtWfRegime::Db,
        ],
    };
    assert_json_close(
        &to_json(&summarize_ttwf_conductor_history("conv1", 10.16, &times, &history).unwrap()),
        &w["summary"],
        0.0,
        "summary",
    );
    let stations = ttwf_station_front_arrivals(
        &[0.0, 1.0, 2.0, 3.0],
        &[
            FWetConductor {
                axial_position_m: 0.0,
                f_wet: vec![0.0, 0.0, 1.0, 1.0],
            },
            FWetConductor {
                axial_position_m: 2.0 * station_x_m(Station::S1),
                f_wet: vec![0.0, 0.0, 0.0, 1.0],
            },
        ],
        None,
    )
    .unwrap();
    assert_json_close(&to_json(&stations), &w["stations"], 0.0, "stations");
    let runs: Vec<CampaignRunRow> = [
        ("A", "ok", Some((10.0, 5.0))),
        ("B", "ok", Some((20.0, 8.0))),
        ("C", "timeout", None),
        ("D", "ok", Some((30.0, 12.0))),
    ]
    .into_iter()
    .map(|(id, st, m)| CampaignRunRow {
        run_id: id.into(),
        status: st.into(),
        rmse_k: m.map(|x| x.0),
        mae_k: m.map(|x| x.1),
    })
    .collect();
    assert_json_close(
        &to_json(&pool_campaign("ttWf", &runs, Some(&["A", "B", "D"]))),
        &w["pool"],
        0.0,
        "pool",
    );
    let p = TTWF_PREREGISTERED_PARAMS;
    assert_json_close(
        &json!({"frontEnergyFactor": p.front_energy_factor, "rewetHysteresisOffsetK": p.rewet_hysteresis_offset_k}),
        &w["params"],
        0.0,
        "params",
    );
    let f = TTWF_FLUID_FRONT_PREREGISTERED;
    assert_json_close(
        &json!({"fluidFront": f.fluid_front, "fluidFrontInlet": f.fluid_front_inlet,
                "frontEnergyFactor": f.front_energy_factor, "rewetHysteresisOffsetK": f.rewet_hysteresis_offset_k}),
        &w["frontParams"],
        0.0,
        "frontParams",
    );
    assert_json_close(
        &to_json(
            &summarize_fluid_front_node_history("f1", 10.16, &times, &[0.0, 0.2, 0.6, 1.0, 1.0])
                .unwrap(),
        ),
        &w["nodeSummary"],
        0.0,
        "nodeSummary",
    );
    let front_stations = fluid_front_station_arrivals(
        &[0.0, 1.0, 2.0, 3.0],
        &[
            FrontNode {
                axial_position_m: 10.16,
                fraction: vec![0.0, 1.0, 1.0, 1.0],
            },
            FrontNode {
                axial_position_m: 50.8,
                fraction: vec![0.0, 0.0, 0.6, 1.0],
            },
        ],
        FrontBoundaryOptions {
            inlet_x_m: 0.0,
            inlet_a: 1.0,
            outlet_x_m: 60.96,
        },
        None,
    )
    .unwrap();
    assert_json_close(
        &to_json(&front_stations),
        &w["frontStations"],
        0.0,
        "frontStations",
    );
    let mut fraction = IndexMap::new();
    fraction.insert(
        "f1".to_string(),
        vec![0.0, 1.0 / 3.0, 5.0 / 9.0, 19.0 / 27.0],
    );
    fraction.insert(
        "f2".to_string(),
        vec![0.0, 1.0 / 9.0, 7.0 / 27.0, 33.0 / 81.0],
    );
    let audit = fluid_front_tracer_audit(&FluidFrontTracerAuditInput {
        times_s: vec![0.0, 1.0, 2.0, 3.0],
        nodes: vec![
            TracerAuditNode {
                id: "f1".into(),
                volume_m3: 1.0,
                density: vec![2.0; 4],
            },
            TracerAuditNode {
                id: "f2".into(),
                volume_m3: 1.0,
                density: vec![2.0; 4],
            },
        ],
        fraction,
        inlet_mdot: vec![1.0; 4],
        outlet_mdot: vec![1.0; 4],
        outlet_upwind_node_id: "f2".into(),
        inlet_boundary_a: 1.0,
    })
    .unwrap();
    assert_json_close(&to_json(&audit), &w["audit"], 0.0, "audit");
}
