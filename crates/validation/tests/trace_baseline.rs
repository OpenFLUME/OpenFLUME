//! Integration tests for the trace-baseline plumbing (port of
//! `traceBaseline.test.ts`) — the objective/data-extraction layer of the
//! pre-fit Miropolskii vs Darr–Hartwig comparison against the trusted
//! NBS-9264 corpus.
//!
//! SCOPE DISCIPLINE (per the tasking protocol): these tests pin the PLUMBING —
//! station extraction on synthetic data with hand-computed expectations,
//! QC-gated feature availability on real corpus metadata, and the
//! pre-registered solve-plan mapping.  They deliberately do NOT pin any
//! numerical model-error value (RMSE/knee errors of a real solve change
//! legitimately when the model improves).

use openflume_core::math::DetMath;
use openflume_validation::nbs_chilldown::{NBS_CHILLDOWN_RIG, Station};
use openflume_validation::nbs_trace_corpus::{get_trace_run, nbs_trusted_trace_runs};
use openflume_validation::trace_baseline::*;
use openflume_validation::trace_objectives::{StationTraceRef, TraceSample};

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

/// `T(x, t) = 300 − x − t` on a 3-node wall grid at 0 / 30.48 / 60.96 m —
/// linear in x and t, so spatial interpolation to any station is exact:
/// `T(station, t) = 300 − xStation − t`.
fn synthetic_model(times_s: &[f64]) -> ModelWallHistory {
    let wall_x_m = vec![0.0, 30.48, 60.96];
    ModelWallHistory {
        times_s: times_s.to_vec(),
        wall_traces_k: wall_x_m
            .iter()
            .map(|x| times_s.iter().map(|t| 300.0 - x - t).collect())
            .collect(),
        wall_x_m,
        ..Default::default()
    }
}

#[test]
fn interpolates_in_space_to_the_exact_station_coordinates_no_snapping() {
    let times = [0.0, 10.0, 20.0, 30.0];
    let model = synthetic_model(&times);
    for st in NBS_CHILLDOWN_RIG.stations {
        let tr = extract_model_station_trace(&model, st.id).unwrap();
        assert_eq!(tr.times_s, times);
        for (k, v) in tr.values_k.iter().enumerate() {
            close(*v, 300.0 - st.x_m - times[k], 12);
        }
    }
}

#[test]
fn station_1_differs_from_every_node_proves_no_nearest_node_collapse() {
    let model = synthetic_model(&[0.0, 10.0, 20.0, 30.0]);
    let tr = extract_model_station_trace(&model, Station::S1).unwrap();
    // x=6.096 is NOT a node (nodes at 0/30.48/60.96); value at t=0 is 293.904.
    close(tr.values_k[0], 300.0 - 6.096, 12);
    assert!((tr.values_k[0] - 300.0).abs() >= 5e-10);
    assert!((tr.values_k[0] - (300.0 - 30.48)).abs() >= 5e-10);
}

#[test]
fn station_4_is_bracketed_by_the_outlet_wall_node_at_60_96_m() {
    let model = synthetic_model(&[0.0, 10.0, 20.0, 30.0]);
    let tr = extract_model_station_trace(&model, Station::S4).unwrap();
    close(tr.values_k[0], 300.0 - 60.3504, 12);
}

#[test]
fn solve_plan_covers_exactly_the_7_trusted_corpus_runs() {
    let mut plan: Vec<&str> = TRACE_BASELINE_SOLVE_PLAN.iter().map(|s| s.run_id).collect();
    plan.sort_unstable();
    let mut trusted: Vec<&str> = nbs_trusted_trace_runs()
        .iter()
        .map(|r| r.run_id.as_str())
        .collect();
    trusted.sort_unstable();
    assert_eq!(plan, trusted);
}

#[test]
fn lh2_runs_use_parahydrogen_n6_dt_2_5_ln2_runs_nitrogen_n6_dt_10() {
    for id in ["nbs9264-fig02", "nbs9264-fig05"] {
        let spec = solve_spec_for_run(id).unwrap();
        assert_eq!(spec.fluid_name, "ParaHydrogen");
        assert_eq!(spec.dt_s, 2.5);
        assert_eq!(spec.segments, 6);
    }
    for id in [
        "nbs9264-fig10",
        "nbs9264-fig11",
        "nbs9264-fig12",
        "nbs9264-fig13",
        "nbs9264-fig14",
    ] {
        let spec = solve_spec_for_run(id).unwrap();
        assert_eq!(spec.fluid_name, "Nitrogen");
        assert_eq!(spec.dt_s, 10.0);
        assert_eq!(spec.segments, 6);
    }
}

#[test]
fn the_solve_horizon_covers_every_figures_data_span() {
    for spec in TRACE_BASELINE_SOLVE_PLAN {
        let run = get_trace_run(spec.run_id).unwrap();
        assert!(spec.end_time_s >= run.time_span_s);
    }
}

#[test]
fn rejects_diagnostic_only_runs() {
    let e = solve_spec_for_run("nbs9264-fig03").unwrap_err().to_string();
    assert!(e.contains("not a trusted"), "{e}");
}

fn data_sample(tr: &openflume_validation::nbs_trace_corpus::CorpusWallTempTrace) -> TraceSample {
    TraceSample {
        times_s: tr.times_s.clone(),
        values_k: tr.wall_temps_k.clone(),
    }
}

#[test]
fn per_station_identity_a_model_equal_to_the_data_gives_exactly_zero_error() {
    for run in nbs_trusted_trace_runs() {
        for tr in &run.traces {
            let cmp = compare_station_trace(
                &data_sample(tr),
                tr,
                StationComparisonOptions {
                    knee_threshold_k: data_native_knee_threshold_k(run),
                    rate_half_window_s: 5.0,
                },
            )
            .unwrap();
            assert_eq!(cmp.metrics.rmse_k, Some(0.0));
            assert_eq!(cmp.metrics.mae_k, Some(0.0));
            assert_eq!(cmp.metrics.nrmse, Some(0.0));
        }
    }
}

#[test]
fn compare_run_traces_on_a_spatially_exact_interpolated_model_reproduces_the_data() {
    for run in nbs_trusted_trace_runs() {
        // Shared uniform 1 s model grid over the figure span; each wall
        // "node" sits exactly at a station and carries that station's data
        // linearly interpolated onto the grid.
        let mut times_s = Vec::new();
        let mut t = 0.0;
        while t <= run.time_span_s + 1e-9 {
            times_s.push(t);
            t += 1.0;
        }
        let model = ModelWallHistory {
            times_s: times_s.clone(),
            wall_x_m: run.traces.iter().map(|t| t.station_exact_m).collect(),
            wall_traces_k: run
                .traces
                .iter()
                .map(|t| {
                    times_s
                        .iter()
                        .map(|&tt| {
                            // linear interp within the record; clamp at the ends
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
                .collect(),
            ..Default::default()
        };
        let cmp = compare_run_traces(run, &model, &CompareRunOptions::default()).unwrap();
        assert_eq!(cmp.run_id, run.run_id);
        assert_eq!(cmp.pooled.n_stations, 4);
        // Not a pinned value — a plumbing soundness bound (linear
        // interpolation of a smooth-ish trace onto a 1 s grid).
        assert!(cmp.pooled.rmse_k.unwrap() >= 0.0);
        assert!(cmp.pooled.rmse_k.unwrap() < 20.0);
    }
}

#[test]
fn qc_truncated_tails_exclude_cold_side_features_on_the_data_side_never_imputed() {
    // fig11 stn1 (drawn trace stops at 130 s / ~95 K, before the cold
    // plateau) is the truncated-truncation anchor.
    let fig11 = get_trace_run("nbs9264-fig11").unwrap();
    let stn1 = &fig11.traces[0];
    let cmp = compare_station_trace(
        &data_sample(stn1),
        stn1,
        StationComparisonOptions {
            knee_threshold_k: data_native_knee_threshold_k(fig11),
            rate_half_window_s: 5.0,
        },
    )
    .unwrap();
    assert!(!cmp.cold_tail_usable);
    // Data side: cold-side features categorically unavailable.
    assert!(!cmp.data_features.knee_time_s.is_available());
    assert!(!cmp.data_features.crossing_50k_s.is_available());
    assert!(!cmp.data_features.plateau_fraction_pre_knee.is_available());
    // The 150 K mid-front crossing (t ≈ 59.7 s, well inside the record)
    // remains available.
    assert!(cmp.data_features.crossing_150k_s.is_available());

    // With mid-front crossings retained on all four stations, the guarded
    // ordering is complete (no station dropped, nothing extrapolated).
    let refs: Vec<StationTraceRef<'_>> = fig11
        .traces
        .iter()
        .map(|t| StationTraceRef {
            station: t.station,
            times_s: &t.times_s,
            values_k: &t.wall_temps_k,
        })
        .collect();
    let ordering = guarded_front_ordering_150k(&refs).unwrap();
    assert!(ordering.missing_stations.is_empty());
    let order: Vec<u8> = ordering.arrivals.iter().map(|a| a.station.id()).collect();
    assert_eq!(order, [1, 2, 3, 4]);
}

#[test]
fn fig11_stns_1_to_3_keep_mid_front_features_but_lose_cold_side_ones() {
    let fig11 = get_trace_run("nbs9264-fig11").unwrap();
    let opts = |run| StationComparisonOptions {
        knee_threshold_k: data_native_knee_threshold_k(run),
        rate_half_window_s: 5.0,
    };
    for st in 0..3 {
        let tr = &fig11.traces[st];
        let cmp = compare_station_trace(&data_sample(tr), tr, opts(fig11)).unwrap();
        assert!(!cmp.cold_tail_usable);
        assert!(!cmp.data_features.knee_time_s.is_available());
        assert!(!cmp.data_features.crossing_50k_s.is_available());
        // Mid-front 150 K crossing remains usable on these traces.
        assert!(cmp.data_features.crossing_150k_s.is_available());
    }
    // Station 4 runs late and is fully usable.
    let tr4 = &fig11.traces[3];
    let cmp4 = compare_station_trace(&data_sample(tr4), tr4, opts(fig11)).unwrap();
    assert!(cmp4.cold_tail_usable);
    assert!(cmp4.data_features.knee_time_s.is_available());
}

#[test]
fn knee_threshold_is_the_data_native_tsat_p_drive_plus_15k_convention() {
    let fig02 = get_trace_run("nbs9264-fig02").unwrap();
    close(data_native_knee_threshold_k(fig02), 27.4 + 15.0, 12);
}

#[test]
fn onset_below_threshold_290_when_the_record_starts_above_290k_else_drop_from_start_5() {
    let a = TraceSample {
        times_s: vec![0.0, 1.0],
        values_k: vec![300.0, 250.0],
    };
    assert_eq!(onset_options_for(&a).1, OnsetConvention::BelowThreshold290);
    let b = TraceSample {
        times_s: vec![0.0, 1.0],
        values_k: vec![285.0, 250.0],
    };
    assert_eq!(onset_options_for(&b).1, OnsetConvention::DropFromStart5);
}

#[test]
fn the_run_rate_half_window_is_the_max_over_model_and_data_adaptive_windows() {
    let coarse = TraceSample {
        times_s: vec![0.0, 10.0, 20.0, 30.0],
        values_k: vec![300.0, 250.0, 200.0, 150.0],
    }; // 3·dt = 30
    let fine = TraceSample {
        times_s: vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0],
        values_k: vec![300.0, 290.0, 280.0, 270.0, 260.0, 250.0, 240.0],
    };
    let hw = run_rate_half_window_s(&[coarse], &[fine]);
    close(hw, 30.0, 12); // limited by the coarse (model) grid
}

#[test]
fn guarded_front_ordering_150k_drops_final_interval_crossings_into_missing_stations() {
    let t1 = TraceSample {
        times_s: vec![0.0, 1.0, 2.0],
        values_k: vec![300.0, 200.0, 90.0],
    };
    let t2 = TraceSample {
        times_s: vec![0.0, 1.0, 2.0, 3.0],
        values_k: vec![300.0, 200.0, 90.0, 85.0],
    };
    let ordering = guarded_front_ordering_150k(&[
        // crosses 150 K between the last two samples only → guard fires.
        StationTraceRef {
            station: Station::S1,
            times_s: &t1.times_s,
            values_k: &t1.values_k,
        },
        StationTraceRef {
            station: Station::S2,
            times_s: &t2.times_s,
            values_k: &t2.values_k,
        },
    ])
    .unwrap();
    assert_eq!(ordering.missing_stations, [Station::S1]);
    let order: Vec<u8> = ordering.arrivals.iter().map(|a| a.station.id()).collect();
    assert_eq!(order, [2]);
    assert!(!ordering.complete);
}

#[test]
fn compare_station_trace_wires_qc_weight_and_both_feature_sets_through() {
    let run = get_trace_run("nbs9264-fig12").unwrap();
    let data = &run.traces[0];
    // A model 5 K hotter than the data everywhere on the data grid.
    let model = TraceSample {
        times_s: data.times_s.clone(),
        values_k: data.wall_temps_k.iter().map(|v| v + 5.0).collect(),
    };
    let cmp = compare_station_trace(
        &model,
        data,
        StationComparisonOptions {
            knee_threshold_k: data_native_knee_threshold_k(run),
            rate_half_window_s: 5.0,
        },
    )
    .unwrap();
    close(cmp.metrics.rmse_k.unwrap(), 5.0, 9);
    assert_eq!(cmp.quality_weight, data.quality_weight);
    close(cmp.metrics.nrmse.unwrap(), 5.0 / cmp.scale_k, 9);
    assert!(cmp.model_features.crossing_150k_s.is_available());
    assert!(cmp.data_features.crossing_150k_s.is_available());
}

// ---- the unified knee definition (local saturation + 15 K, model AND data) ------

struct Unified {
    run: &'static openflume_validation::nbs_trace_corpus::TraceRun,
    base: ModelWallHistory,
    fluid_x_m: Vec<f64>,
    pressure_traces_pa: Vec<Vec<f64>>,
}

fn unified() -> Unified {
    let run = nbs_trusted_trace_runs()
        .into_iter()
        .find(|r| r.run_id == "nbs9264-fig12")
        .unwrap();
    let times_s = [0.0, 10.0, 20.0, 30.0];
    let base = synthetic_model(&times_s);
    // Pressure falls linearly from 4 bar at the inlet to 1.1 bar at the exit.
    let fluid_x_m = vec![0.0, 30.48, 60.96];
    let pressure_traces_pa = fluid_x_m
        .iter()
        .map(|x| {
            times_s
                .iter()
                .map(|_| 4e5 - ((4e5 - 1.1e5) * x) / 60.96)
                .collect()
        })
        .collect();
    Unified {
        run,
        base,
        fluid_x_m,
        pressure_traces_pa,
    }
}

fn tsat(p: f64) -> f64 {
    60.0 + 2e-4 * p // monotone stand-in for Tsat(P)
}

#[test]
fn with_model_pressures_the_threshold_is_tsat_p_local_plus_15k_at_each_station() {
    let u = unified();
    let model = ModelWallHistory {
        fluid_x_m: Some(u.fluid_x_m.clone()),
        pressure_traces_pa: Some(u.pressure_traces_pa.clone()),
        ..u.base.clone()
    };
    let cmp = compare_run_traces(
        u.run,
        &model,
        &CompareRunOptions {
            saturation_temperature_k: Some(&tsat),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(cmp.knee_definition, KneeDefinition::LocalSaturation);
    for (i, s) in cmp.stations.iter().enumerate() {
        let x = NBS_CHILLDOWN_RIG.stations[i].x_m;
        let p = 4e5 - ((4e5 - 1.1e5) * x) / 60.96;
        close(s.knee_threshold_k, tsat(p) + 15.0, 9);
        assert_eq!(cmp.knee_thresholds_k[i], s.knee_threshold_k);
    }
    assert_eq!(cmp.knee_threshold_k, cmp.knee_thresholds_k[3]);
    // Upstream stations are at higher pressure, hence a higher threshold.
    assert!(cmp.knee_thresholds_k[0] > cmp.knee_thresholds_k[3]);
}

#[test]
fn the_data_knee_uses_the_identical_threshold() {
    let u = unified();
    let hi_p: Vec<Vec<f64>> = u.fluid_x_m.iter().map(|_| vec![8e5; 4]).collect();
    let model = ModelWallHistory {
        fluid_x_m: Some(u.fluid_x_m.clone()),
        pressure_traces_pa: Some(hi_p),
        ..u.base.clone()
    };
    let cmp = compare_run_traces(
        u.run,
        &model,
        &CompareRunOptions {
            saturation_temperature_k: Some(&tsat),
            ..Default::default()
        },
    )
    .unwrap();
    for s in &cmp.stations {
        if s.cold_tail_usable && s.data_features.knee_time_s.is_available() {
            let tr = &u.run.traces[s.station.index()];
            let min = tr
                .wall_temps_k
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            assert!(min < s.knee_threshold_k);
        }
    }
}

#[test]
fn without_model_pressures_it_falls_back_to_the_data_native_t_inlet_plus_15k() {
    let u = unified();
    let cmp = compare_run_traces(u.run, &u.base, &CompareRunOptions::default()).unwrap();
    assert_eq!(cmp.knee_definition, KneeDefinition::DataNative);
    for k in &cmp.knee_thresholds_k {
        close(*k, data_native_knee_threshold_k(u.run), 12);
    }
}

#[test]
fn the_margin_is_a_parameter() {
    let u = unified();
    let model = ModelWallHistory {
        fluid_x_m: Some(u.fluid_x_m.clone()),
        pressure_traces_pa: Some(u.pressure_traces_pa.clone()),
        ..u.base.clone()
    };
    let a = compare_run_traces(
        u.run,
        &model,
        &CompareRunOptions {
            saturation_temperature_k: Some(&tsat),
            knee_margin_k: Some(30.0),
        },
    )
    .unwrap();
    let b = compare_run_traces(
        u.run,
        &model,
        &CompareRunOptions {
            saturation_temperature_k: Some(&tsat),
            ..Default::default()
        },
    )
    .unwrap();
    for (i, k) in a.knee_thresholds_k.iter().enumerate() {
        close(k - b.knee_thresholds_k[i], 15.0, 9);
    }
}
