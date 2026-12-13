//! Initial wall temperature of the NBS 9264 runs (port of
//! `nbsInitialTemperature.test.ts`), plus the TypeScript cross-check.

mod support;

use openflume_validation::nbs_chilldown::nbs_chilldown_data;
use openflume_validation::nbs_initial_temperature::*;
use openflume_validation::nbs_trace_corpus::{get_trace_run, nbs_trace_runs};
use serde_json::{Value, json};
use support::{assert_json_close, golden};

#[test]
fn is_the_median_of_the_four_first_samples_and_lies_within_their_range() {
    for run in nbs_trace_runs() {
        let i = run_initial_wall_temperature(run);
        assert_eq!(i.per_station_k.len(), 4);
        assert!(i.median_k >= i.min_k);
        assert!(i.median_k <= i.max_k);
        let mut s = i.per_station_k.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!((i.median_k - 0.5 * (s[1] + s[2])).abs() < 1e-12);
        assert_eq!(initial_wall_temperature_for_run(run), i.median_k);
    }
}

#[test]
fn digitized_traces_start_between_about_269_and_307_k_not_at_300_k() {
    let all: Vec<f64> = nbs_trace_runs()
        .iter()
        .flat_map(|r| run_initial_wall_temperature(r).per_station_k)
        .collect();
    let lo = all.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = all.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(lo > 265.0);
    assert!(hi < 310.0);
    assert!(hi - lo > 30.0);
}

#[test]
fn fig12_starts_at_306_8_k_at_every_station() {
    let m = run_initial_wall_temperature(get_trace_run("nbs9264-fig12").unwrap()).median_k;
    assert!((m - 306.76).abs() < 0.005, "{m}");
}

#[test]
fn nine_table6_rows_take_their_runs_value_the_other_nine_the_corpus_mean() {
    let from_trace = nbs_chilldown_data()
        .iter()
        .filter(|p| {
            matches!(
                initial_wall_temperature_for_point(p).source,
                InitialTemperatureSource::Trace { .. }
            )
        })
        .count();
    assert_eq!(from_trace, 9);
    for p in nbs_chilldown_data() {
        let c = initial_wall_temperature_for_point(p);
        match c.source {
            InitialTemperatureSource::Trace { run_id } => {
                assert_eq!(
                    c.k,
                    initial_wall_temperature_for_run(get_trace_run(&run_id).unwrap())
                );
            }
            InitialTemperatureSource::CorpusMean => {
                assert_eq!(c.k, corpus_initial_wall_temperature().mean_k);
            }
        }
    }
}

#[test]
fn the_corpus_mean_sits_inside_its_own_bracket() {
    let c = corpus_initial_wall_temperature();
    assert_eq!(c.runs, 11);
    assert!(c.min_k < c.mean_k);
    assert!(c.mean_k < c.max_k);
    assert!(c.mean_k > 280.0);
    assert!(c.mean_k < 295.0);
}

#[test]
fn equals_the_typescript_module() {
    let g = golden("nbs_data.json");
    let t = &g["initialTemperatures"];
    let per_run: Vec<Value> = nbs_trace_runs()
        .iter()
        .map(|r| {
            let i = run_initial_wall_temperature(r);
            json!({"runId": r.run_id, "medianK": i.median_k, "minK": i.min_k, "maxK": i.max_k, "perStationK": i.per_station_k})
        })
        .collect();
    assert_json_close(&Value::Array(per_run), &t["perRun"], 0.0, "perRun");
    let c = corpus_initial_wall_temperature();
    assert_json_close(
        &json!({"meanK": c.mean_k, "minK": c.min_k, "maxK": c.max_k, "runs": c.runs}),
        &t["corpus"],
        0.0,
        "corpus",
    );
    let per_point: Vec<Value> = nbs_chilldown_data()
        .iter()
        .map(|p| {
            let c = initial_wall_temperature_for_point(p);
            match c.source {
                InitialTemperatureSource::Trace { run_id } => {
                    json!({"id": p.id, "K": c.k, "source": "trace", "runId": run_id})
                }
                InitialTemperatureSource::CorpusMean => {
                    json!({"id": p.id, "K": c.k, "source": "corpusMean"})
                }
            }
        })
        .collect();
    assert_json_close(&Value::Array(per_point), &t["perPoint"], 0.0, "perPoint");
}
