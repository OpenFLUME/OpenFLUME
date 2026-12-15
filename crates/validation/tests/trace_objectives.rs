//! Synthetic-trace tests for `trace_objectives` (port of
//! `traceObjectives.test.ts`) — every expectation is hand-computed from a
//! known curve.  No experimental data is used in the synthetic cases; corpus
//! integrity is covered by `nbs_trace_corpus.rs`.

use openflume_core::math::DetMath;
use openflume_validation::nbs_chilldown::Station;
use openflume_validation::nbs_trace_corpus::{get_trace_run, nbs_trace_runs};
use openflume_validation::trace_objectives::*;

fn sample(times_s: &[f64], f: impl Fn(f64) -> f64) -> TraceSample {
    TraceSample {
        times_s: times_s.to_vec(),
        values_k: times_s.iter().map(|t| f(*t)).collect(),
    }
}

fn uniform(t0: f64, t1: f64, dt: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut t = t0;
    while t <= t1 + 1e-12 {
        // `Number(t.toFixed(9))`
        out.push(
            openflume_core::fluids::real_fluid::js_to_fixed(t, 9)
                .parse::<f64>()
                .unwrap(),
        );
        t += dt;
    }
    out
}

fn data_trace(station: Station, tr: &TraceSample, weight: f64, cold: bool) -> DataTraceLike {
    DataTraceLike {
        times_s: tr.times_s.clone(),
        values_k: tr.values_k.clone(),
        station,
        quality_weight: weight,
        qc: DataTraceQc {
            cold_tail_usable: cold,
        },
    }
}

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

fn align(m: &TraceSample, d: &TraceSample) -> AlignedTraces {
    align_traces(m, d, None).unwrap()
}

#[test]
fn identical_traces_on_the_same_grid_give_rmse_mae_exactly_0() {
    let t = uniform(0.0, 100.0, 2.5);
    let f = |x: f64| 300.0 - 2.0 * x;
    let a = align(&sample(&t, f), &sample(&t, f));
    assert_eq!(a.times_s.len(), t.len());
    assert_eq!(trace_rmse_k(&a), Some(0.0));
    assert_eq!(trace_mae_k(&a), Some(0.0));
}

#[test]
fn uniform_plus_2k_model_offset_gives_rmse_mae_2k_exactly() {
    let t = uniform(0.0, 50.0, 1.0);
    let a = align(
        &sample(&t, |x| 302.0 - 2.0 * x),
        &sample(&t, |x| 300.0 - 2.0 * x),
    );
    close(trace_rmse_k(&a).unwrap(), 2.0, 12);
    close(trace_mae_k(&a).unwrap(), 2.0, 12);
}

#[test]
fn interpolates_a_nonuniform_fine_data_grid_onto_a_coarse_model_grid_exactly() {
    // Nonuniform data grid (digitized traces need not be uniform).
    let t_data = [0.0, 0.4, 1.7, 3.3, 5.0, 8.9, 12.2, 20.0, 33.3, 50.0];
    let t_model = uniform(0.0, 50.0, 5.0);
    let f = |x: f64| 300.0 - 2.0 * x;
    let a = align(&sample(&t_model, f), &sample(&t_data, f));
    assert_eq!(a.times_s, t_model);
    close(trace_rmse_k(&a).unwrap(), 0.0, 10);
}

#[test]
fn restricts_to_the_support_overlap_never_extrapolates_the_experiment() {
    // Data record ends at 40 s; model runs to 100 s.
    let t_model = uniform(0.0, 100.0, 5.0);
    let t_data = uniform(0.0, 40.0, 1.0);
    let f = |x: f64| 300.0 - 2.0 * x;
    let a = align(&sample(&t_model, f), &sample(&t_data, f));
    assert_eq!(a.overlap_end_s, 40.0);
    assert_eq!(
        a.times_s.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        40.0
    );
    assert_eq!(a.times_s.len(), 9); // 0,5,...,40
    close(trace_rmse_k(&a).unwrap(), 0.0, 10);

    // Data starts late (fig02-style lost warm flat): overlap starts at data t0.
    let t_data2 = uniform(10.0, 90.0, 1.0);
    let t_model2 = uniform(0.0, 100.0, 5.0);
    let a2 = align(&sample(&t_model2, f), &sample(&t_data2, f));
    assert_eq!(a2.overlap_start_s, 10.0);
    assert_eq!(
        a2.times_s.iter().copied().fold(f64::INFINITY, f64::min),
        10.0
    );
}

#[test]
fn returns_an_empty_alignment_when_supports_do_not_overlap() {
    let a = align(
        &sample(&uniform(0.0, 10.0, 1.0), |x| x),
        &sample(&uniform(20.0, 30.0, 1.0), |x| x),
    );
    assert!(a.times_s.is_empty());
    assert_eq!(trace_rmse_k(&a), None);
    assert_eq!(trace_mae_k(&a), None);
}

#[test]
fn nrmse_uses_the_documented_observed_span_scale() {
    let t = uniform(0.0, 50.0, 1.0);
    let data = sample(&t, |x| 300.0 - 2.0 * x); // span 100 K
    close(observed_temperature_span_k(&data).unwrap(), 100.0, 12);
    let a = align(&sample(&t, |x| 302.0 - 2.0 * x), &data);
    close(trace_nrmse_k(&a, 100.0).unwrap(), 0.02, 12);
    assert_eq!(trace_nrmse_k(&a, 0.0), None); // degenerate scale → None
}

fn st(station: Station, rmse_k: f64, w: f64, n: usize) -> StationTraceMetrics {
    StationTraceMetrics {
        station,
        quality_weight: w,
        n_samples: n,
        overlap_start_s: 0.0,
        overlap_end_s: 100.0,
        rmse_k: Some(rmse_k),
        mae_k: Some(rmse_k),
        nrmse: None,
    }
}

#[test]
fn within_run_pooling_is_quality_weighted() {
    // rmse 10 (w=1) and rmse 20 (w=0.5), equal n:
    // mse = (1·100 + 0.5·400)/1.5 = 200 → rmse = 14.1421
    let run = pool_run_metrics(&[
        st(Station::S1, 10.0, 1.0, 10),
        st(Station::S2, 20.0, 0.5, 10),
    ]);
    close(run.mse_k2.unwrap(), 200.0, 9);
    close(run.rmse_k.unwrap(), 200f64.sqrt(), 9);
    assert_eq!(run.n_stations, 2);
}

#[test]
fn four_stations_in_one_run_do_not_outweigh_one_station_in_another() {
    // Run A: four stations at rmse 10 → run mse 100.
    let run_a = pool_run_metrics(&[
        st(Station::S1, 10.0, 1.0, 10),
        st(Station::S2, 10.0, 1.0, 10),
        st(Station::S3, 10.0, 1.0, 10),
        st(Station::S4, 10.0, 1.0, 10),
    ]);
    // Run B: one station at rmse 20 → run mse 400.
    let run_b = pool_run_metrics(&[st(Station::S1, 20.0, 1.0, 10)]);
    let campaign = aggregate_run_level_metrics(&[run_a, run_b]);
    // Equal weight per RUN: sqrt((100 + 400)/2) = sqrt(250) ≈ 15.811.
    close(campaign.rmse_k.unwrap(), 250f64.sqrt(), 9);
    // The naive per-station pooling would give sqrt((4·100+400)/5) ≈ 12.649 —
    // the run-level policy must differ from it.
    assert!((campaign.rmse_k.unwrap() - (800f64 / 5.0).sqrt()).abs() >= 5e-7);
    assert_eq!(campaign.n_runs, 2);
}

#[test]
fn runs_and_stations_with_undefined_metrics_are_skipped_not_zero_filled() {
    let bad = StationTraceMetrics {
        station: Station::S4,
        quality_weight: 1.0,
        n_samples: 0,
        overlap_start_s: f64::NAN,
        overlap_end_s: f64::NAN,
        rmse_k: None,
        mae_k: None,
        nrmse: None,
    };
    let run = pool_run_metrics(&[st(Station::S1, 10.0, 1.0, 10), bad]);
    assert_eq!(run.n_stations, 1);
    close(run.rmse_k.unwrap(), 10.0, 12);
    let empty = RunTraceMetrics {
        n_stations: 0,
        n_samples: 0,
        weight_sum: 0.0,
        ..Default::default()
    };
    assert_eq!(aggregate_run_level_metrics(&[run, empty]).n_runs, 1);
}

#[test]
fn station_trace_metrics_wires_corpus_weight_and_span_scaled_nrmse_through() {
    let t = uniform(0.0, 40.0, 2.0);
    let data = data_trace(Station::S2, &sample(&t, |x| 300.0 - 2.0 * x), 0.5, true);
    let model = sample(&t, |x| 301.0 - 2.0 * x);
    let m = station_trace_metrics(&model, &data, None).unwrap();
    assert_eq!(m.station, Station::S2);
    assert_eq!(m.quality_weight, 0.5);
    close(m.rmse_k.unwrap(), 1.0, 12);
    close(m.nrmse.unwrap(), 1.0 / 80.0, 12); // span 300→220 = 80 K
}

// Flat 300 K until t=50, linear drop 300→80 K over 50–70 s (−11 K/s),
// flat 80 K afterwards to t=100.
fn q(x: f64) -> f64 {
    if x <= 50.0 {
        300.0
    } else if x >= 70.0 {
        80.0
    } else {
        300.0 - 11.0 * (x - 50.0)
    }
}

fn trace_q() -> TraceSample {
    sample(&uniform(0.0, 100.0, 1.0), q)
}

fn feats(tr: &TraceSample, o: TraceFeatureOptions) -> TraceFeatures {
    extract_trace_features(tr, &o).unwrap()
}

fn avail(f: &Feature<f64>) -> f64 {
    *f.value()
        .unwrap_or_else(|| panic!("unavailable: {:?}", f.reason()))
}

#[test]
fn smooth_crossings_land_exactly_on_the_piecewise_linear_curve() {
    let f = feats(
        &trace_q(),
        TraceFeatureOptions {
            knee_threshold_k: Some(95.0),
            ..Default::default()
        },
    );
    // 150 K crossing: 300 − 11(t−50) = 150 → t = 50 + 150/11 = 63.6364
    close(avail(&f.crossing_150k_s), 50.0 + 150.0 / 11.0, 9);
    // knee at 95 K: t = 50 + 205/11 = 68.6364
    close(avail(&f.knee_time_s), 50.0 + 205.0 / 11.0, 9);
    // 50 K is below the 80 K floor: never crossed → unavailable, not invented.
    assert!(!f.crossing_50k_s.is_available());
    assert!(f.crossing_50k_s.reason().unwrap().contains("never crossed"));
    assert!(!f.drop_150_to_50_s.is_available());
}

#[test]
fn onset_below_threshold_290k_and_drop_from_start_5k_conventions() {
    let f_fixed = feats(
        &trace_q(),
        TraceFeatureOptions {
            onset: Some(OnsetOptions::BelowThreshold {
                threshold_k: Some(290.0),
            }),
            ..Default::default()
        },
    );
    // 300 − 11(t−50) = 290 → t = 50 + 10/11
    close(avail(&f_fixed.onset_time_s), 50.0 + 10.0 / 11.0, 9);
    assert_eq!(f_fixed.onset_threshold_k, 290.0);
    let f_drop = feats(
        &trace_q(),
        TraceFeatureOptions {
            onset: Some(OnsetOptions::DropFromStart { drop_k: Some(5.0) }),
            ..Default::default()
        },
    );
    // 295 K → t = 50 + 5/11
    close(avail(&f_drop.onset_time_s), 50.0 + 5.0 / 11.0, 9);
    assert_eq!(f_drop.onset_threshold_k, 295.0);
}

#[test]
fn peak_cooling_rate_recovers_the_exact_11_k_per_s_slope_of_the_drop() {
    let f = feats(
        &trace_q(),
        TraceFeatureOptions {
            knee_threshold_k: Some(95.0),
            rate_half_window_s: Some(2.0),
            ..Default::default()
        },
    );
    let p = f.peak_cooling_rate.value().expect("peak available");
    close(p.rate_k_per_s, 11.0, 9);
    assert!(p.time_s >= 50.0);
    assert!(p.time_s <= 70.0);
}

#[test]
fn least_squares_derivative_is_exact_on_a_linear_ramp_and_robust_on_nonuniform_grids() {
    let t = [0.0, 0.3, 0.9, 2.0, 3.1, 4.4, 6.0, 7.8, 9.9, 12.0];
    let tr = sample(&t, |x| 250.0 - 10.0 * x);
    let rate = cooling_rate_profile_k_per_s(&tr.times_s, &tr.values_k, 2.5).unwrap();
    for r in rate {
        close(r, 10.0, 9);
    }
}

#[test]
fn plateau_fraction_of_the_pre_knee_interval() {
    let f = feats(
        &trace_q(),
        TraceFeatureOptions {
            knee_threshold_k: Some(95.0),
            rate_half_window_s: Some(2.0),
            ..Default::default()
        },
    );
    // Pre-knee interval ≈ [0, 68.64]: flat for t ≲ 48 (window ±2 s
    // smears the t=50 break), dropping after.  Expect ≈ 0.7.
    let v = avail(&f.plateau_fraction_pre_knee);
    assert!(v > 0.55 && v < 0.85, "{v}");
}

#[test]
fn cold_tail_unusable_gates_cold_side_features_mid_front_retained() {
    // Same curve but truncated at t=65 (min T = 300−11·15 = 135 K): the
    // 150 K crossing (t = 63.64, inside the record) IS available; 50 K /
    // knee are categorically gated by the QC flag.
    let tr = sample(&uniform(0.0, 65.0, 1.0), q);
    let f = feats(
        &tr,
        TraceFeatureOptions {
            knee_threshold_k: Some(95.0),
            cold_tail_usable: Some(false),
            ..Default::default()
        },
    );
    assert!(f.crossing_150k_s.is_available());
    assert!(!f.crossing_50k_s.is_available());
    assert!(!f.knee_time_s.is_available());
    assert!(!f.drop_150_to_50_s.is_available());
    assert!(!f.plateau_fraction_pre_knee.is_available());
    assert!(
        f.knee_time_s
            .reason()
            .unwrap()
            .contains("cold tail flagged unusable")
    );
}

#[test]
fn a_crossing_in_the_final_sample_interval_is_unavailable() {
    // Threshold crossed between the last two samples only.
    let f = feats(
        &TraceSample {
            times_s: vec![0.0, 1.0, 2.0],
            values_k: vec![300.0, 200.0, 90.0],
        },
        TraceFeatureOptions::default(),
    );
    assert!(!f.crossing_150k_s.is_available());
    assert!(
        f.crossing_150k_s
            .reason()
            .unwrap()
            .contains("final sample interval")
    );
    // Same crossing one sample earlier is fine.
    let tr2 = TraceSample {
        times_s: vec![0.0, 1.0, 2.0, 3.0],
        values_k: vec![300.0, 200.0, 90.0, 85.0],
    };
    assert!(
        feats(&tr2, TraceFeatureOptions::default())
            .crossing_150k_s
            .is_available()
    );
}

#[test]
fn peak_rate_unavailable_on_too_short_records() {
    let f = feats(
        &TraceSample {
            times_s: vec![0.0, 1.0],
            values_k: vec![300.0, 250.0],
        },
        TraceFeatureOptions {
            rate_half_window_s: Some(1.0),
            ..Default::default()
        },
    );
    assert!(!f.peak_cooling_rate.is_available());
}

// ---- front-arrival ordering ---------------------------------------------------

// Station s crosses 150 K at t = 10·s (front propagates downstream).
fn mk_trace(delay_s: f64) -> TraceSample {
    sample(&uniform(0.0, 100.0, 1.0), |x| {
        300.0 - (x - delay_s).max(0.0) * 5.0
    })
}

fn refs(items: &[(Station, TraceSample)]) -> Vec<(Station, TraceSample)> {
    items.to_vec()
}

fn ordering(items: &[(Station, TraceSample)], threshold: f64) -> FrontArrivalOrdering {
    let r: Vec<StationTraceRef<'_>> = items
        .iter()
        .map(|(s, t)| StationTraceRef {
            station: *s,
            times_s: &t.times_s,
            values_k: &t.values_k,
        })
        .collect();
    front_arrival_ordering(&r, threshold).unwrap()
}

#[test]
fn recovers_the_physical_downstream_ordering_with_smooth_crossing_times() {
    let items = refs(&[
        (Station::S3, mk_trace(30.0)),
        (Station::S1, mk_trace(10.0)),
        (Station::S4, mk_trace(40.0)),
        (Station::S2, mk_trace(20.0)),
    ]);
    let o = ordering(&items, 150.0);
    assert!(o.complete);
    let order: Vec<u8> = o.arrivals.iter().map(|a| a.station.id()).collect();
    assert_eq!(order, [1, 2, 3, 4]);
    // 150 K: 300 − 5(t−d) = 150 → t = d + 30.
    close(o.arrivals[0].time_s, 40.0, 9);
    close(o.arrivals[3].time_s, 70.0, 9);
}

#[test]
fn missing_crossings_are_reported_discordance_counts_order_swaps() {
    let data = ordering(
        &[
            (Station::S1, mk_trace(10.0)),
            (Station::S2, mk_trace(20.0)),
            (Station::S3, mk_trace(30.0)),
            // station 4 never crosses 150 K (stays warm)
            (Station::S4, sample(&uniform(0.0, 100.0, 1.0), |_| 280.0)),
        ],
        150.0,
    );
    assert!(!data.complete);
    assert_eq!(data.missing_stations, [Station::S4]);

    let model = ordering(
        &[
            (Station::S1, mk_trace(10.0)),
            (Station::S2, mk_trace(30.0)), // swapped with stn3
            (Station::S3, mk_trace(20.0)),
            (Station::S4, mk_trace(40.0)),
        ],
        150.0,
    );
    // Common stations {1,2,3}: order data 1<2<3, model 1<3<2 → one discordant pair.
    assert_eq!(discordant_arrival_pairs(&data, &model), 1);
    assert_eq!(discordant_arrival_pairs(&data, &data), 0);
}

// ---- corpus integration smoke checks (real data through the objectives) -------

#[test]
fn a_trace_aligned_against_itself_gives_exactly_zero_error_on_every_corpus_run() {
    for run in nbs_trace_runs() {
        for tr in &run.traces {
            let s = TraceSample {
                times_s: tr.times_s.clone(),
                values_k: tr.wall_temps_k.clone(),
            };
            let a = align(&s, &s);
            assert_eq!(trace_rmse_k(&a), Some(0.0));
            assert_eq!(trace_mae_k(&a), Some(0.0));
        }
    }
}

#[test]
fn qc_gated_features_on_the_audit_flagged_trusted_traces() {
    // fig10 stn4 (clicker gold 2026-08: hand-clicked THROUGH the former
    // t=240 s frame-line truncation to ~98 K at the 250 s figure edge):
    // cold tail now usable — knee (t ≈ 244.6 s) and 150 K crossing
    // (t ≈ 238.7 s) available; the 50 K crossing is unavailable because
    // it is never crossed (LN2 plateau ~86 K), not because of QC.
    let t10 = &get_trace_run("nbs9264-fig10").unwrap().traces[3];
    let s10 = TraceSample {
        times_s: t10.times_s.clone(),
        values_k: t10.wall_temps_k.clone(),
    };
    let f = feats(
        &s10,
        TraceFeatureOptions {
            knee_threshold_k: Some(86.1 + 15.0),
            cold_tail_usable: Some(t10.qc.cold_tail_usable),
            ..Default::default()
        },
    );
    assert!(t10.qc.cold_tail_usable);
    close(avail(&f.knee_time_s), 244.57, 1);
    close(avail(&f.crossing_150k_s), 238.71, 1);
    assert!(!f.crossing_50k_s.is_available());
    assert!(f.crossing_50k_s.reason().unwrap().contains("never crossed"));

    // fig11 stn1 (stops at 130 s / ~95 K): cold tail gated, but the
    // 150 K mid-front crossing (t ≈ 59.7 s) IS retained.
    let t11 = &get_trace_run("nbs9264-fig11").unwrap().traces[0];
    assert!(!t11.qc.cold_tail_usable);
    let s11 = TraceSample {
        times_s: t11.times_s.clone(),
        values_k: t11.wall_temps_k.clone(),
    };
    let f11 = feats(
        &s11,
        TraceFeatureOptions {
            knee_threshold_k: Some(89.5 + 15.0),
            cold_tail_usable: Some(t11.qc.cold_tail_usable),
            ..Default::default()
        },
    );
    assert!(!f11.knee_time_s.is_available());
    close(avail(&f11.crossing_150k_s), 59.73, 1);

    // fig12 stn1 (clean, cold-tail usable): the knee IS available.
    let t12 = &get_trace_run("nbs9264-fig12").unwrap().traces[0];
    let s12 = TraceSample {
        times_s: t12.times_s.clone(),
        values_k: t12.wall_temps_k.clone(),
    };
    let f12 = feats(
        &s12,
        TraceFeatureOptions {
            knee_threshold_k: Some(96.3 + 15.0),
            cold_tail_usable: Some(t12.qc.cold_tail_usable),
            ..Default::default()
        },
    );
    close(avail(&f12.knee_time_s), 43.9, 1);
}

#[test]
fn front_arrival_at_150k_is_downstream_ordered_on_the_trusted_ln2_runs() {
    for run_id in ["nbs9264-fig10", "nbs9264-fig11", "nbs9264-fig12"] {
        let run = get_trace_run(run_id).unwrap();
        let r: Vec<StationTraceRef<'_>> = run
            .traces
            .iter()
            .map(|tr| StationTraceRef {
                station: tr.station,
                times_s: &tr.times_s,
                values_k: &tr.wall_temps_k,
            })
            .collect();
        let o = front_arrival_ordering(&r, 150.0).unwrap();
        assert!(o.complete);
        let order: Vec<u8> = o.arrivals.iter().map(|a| a.station.id()).collect();
        assert_eq!(order, [1, 2, 3, 4]);
    }
}

#[test]
fn rejects_malformed_samples() {
    assert!(
        align_traces(
            &TraceSample {
                times_s: vec![0.0, 1.0],
                values_k: vec![1.0]
            },
            &TraceSample::default(),
            None
        )
        .is_err()
    );
    assert!(
        observed_temperature_span_k(&TraceSample {
            times_s: vec![1.0, 0.5],
            values_k: vec![1.0, 2.0]
        })
        .is_err()
    );
}
