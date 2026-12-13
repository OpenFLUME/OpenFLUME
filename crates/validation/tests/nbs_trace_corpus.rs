//! Tests for the NBS-9264 trace corpus loader (port of `nbsTraceCorpus.test.ts`).
//!
//! Coverage:
//!   - all 11 runs / 44 traces / 10,195 samples load with EXACT station
//!     geometry (6.096 / 24.384 / 42.9768 / 60.3504 m) and source-rounded
//!     positions preserved as provenance;
//!   - trusted vs diagnostic subset membership;
//!   - per-trace QC flags / cold-tail usability on the audit-flagged traces;
//!   - integrity: strictly ascending finite times, finite temperatures,
//!     sample/marker-count consistency (NO assertion that the physically
//!     suspect digitized low-T points are valid — instead that they are
//!     QC-marked);
//!   - dataset versioning: the embedded SHA-256 is recomputed from the tracked
//!     CSVs on disk;
//!   - the provenance guard against the known-bad "~20/60/100/140 ft" station
//!     annotation;
//!   - Table-6 cross-references and the fig02 station-4 knee cross-check.
//!
//! Plus the cross-check against the TypeScript generator output
//! (`golden/nbs_data.json`): raw runs and the curated corpus.

mod support;

use std::fs;

use openflume_validation::data::{
    LiquidState, nbs9264_source_files, nbs9264_source_hash_sha256, nbs9264_source_text,
    nbs9264_total_samples, nbs9264_trace_run_data,
};
use openflume_validation::nbs_chilldown::{Station, ft_to_m, station_x_m};
use openflume_validation::nbs_trace_corpus::*;
use openflume_validation::station_interp::{CrossingDirection, threshold_crossing_time};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::{assert_json_close, digitized_dir, golden, to_json};

fn runs() -> &'static [TraceRun] {
    nbs_trace_runs()
}

fn run(id: &str) -> &'static TraceRun {
    get_trace_run(id).unwrap()
}

fn ids(rs: &[&TraceRun]) -> Vec<String> {
    let mut v: Vec<String> = rs.iter().map(|r| r.run_id.clone()).collect();
    v.sort();
    v
}

#[test]
fn loads_exactly_11_runs_44_traces_10195_samples() {
    assert_eq!(runs().len(), 11);
    let mut traces = 0;
    let mut samples = 0;
    for r in runs() {
        assert_eq!(r.traces.len(), 4);
        traces += r.traces.len();
        for tr in &r.traces {
            samples += tr.times_s.len();
        }
    }
    assert_eq!(traces, 44);
    // Clicker-gold corpus (2026-08-13): 10,195 samples (auto pipeline: 11,330).
    assert_eq!(samples, 10_195);
    assert_eq!(nbs9264_total_samples(), 10_195);
}

#[test]
fn covers_exactly_the_crtech_priority_figure_set() {
    let mut got: Vec<&str> = runs().iter().map(|r| r.run_id.as_str()).collect();
    got.sort_unstable();
    assert_eq!(
        got,
        [
            "nbs9264-fig02",
            "nbs9264-fig03",
            "nbs9264-fig04",
            "nbs9264-fig05",
            "nbs9264-fig06",
            "nbs9264-fig07",
            "nbs9264-fig10",
            "nbs9264-fig11",
            "nbs9264-fig12",
            "nbs9264-fig13",
            "nbs9264-fig14",
        ]
    );
}

#[test]
fn every_trace_normalizes_to_the_exact_station_geometry_and_preserves_source_positions() {
    let exact = [ft_to_m(20.0), ft_to_m(80.0), ft_to_m(141.0), ft_to_m(198.0)];
    for r in runs() {
        for (i, tr) in r.traces.iter().enumerate() {
            assert_eq!(tr.station.id() as usize, i + 1);
            assert_eq!(tr.station_exact_m, exact[i]);
            assert_eq!(tr.station_exact_m, station_x_m(tr.station));
            // Source-rounded provenance preserved.
            assert_eq!(tr.station_source_m, CANONICAL_STATION_SOURCE_M[i]);
            // Rounded source is within 0.15 m of the exact position.
            assert!((tr.station_source_m - tr.station_exact_m).abs() < 0.15);
        }
    }
    // And the exact positions are the primary-source-verified ones.
    for (x, want) in exact.iter().zip([6.096, 24.384, 42.9768, 60.3504]) {
        assert!((x - want).abs() < 1e-12 * want);
    }
}

#[test]
fn carries_run_conditions_provenance_and_digitizer_uncertainty_on_every_trace() {
    for r in runs() {
        let f = &r.provenance.source_file;
        assert!(f.starts_with("nbs9264_fig") && f.ends_with(".csv"), "{f}");
        assert!(
            f["nbs9264_fig".len()..].starts_with(|c: char| c.is_ascii_digit()),
            "{f}"
        );
        assert!(r.provenance.citation.contains("NBS Report 9264"));
        assert!(r.pdf_page > 22);
        assert!((r.driving_pressure.pa - r.driving_pressure.atm * 101325.0).abs() <= 1.0);
        assert!(r.inlet_liquid_temp_k > 0.0);
        for tr in &r.traces {
            assert_eq!(tr.provenance.figure, r.figure);
            assert!(!tr.digitization_method.is_empty());
            assert!(tr.estimated_uncertainty.temp_k.unwrap() > 0.0);
            assert!(tr.estimated_uncertainty.time_s.unwrap() > 0.0);
            assert_eq!(tr.sample_count, tr.times_s.len());
            assert!(tr.original_marker_count > 0);
        }
    }
}

#[test]
fn trust_is_a_function_of_the_runs_qc_flags_never_of_the_inlet_condition() {
    for r in runs() {
        let compromised = r.traces.iter().any(|t| {
            t.qc.flags
                .iter()
                .any(|f| RUN_COMPROMISING_QC_FLAGS.contains(f))
        });
        assert_eq!(
            r.calibration_tier,
            if compromised {
                TraceCalibrationTier::DiagnosticOnly
            } else {
                TraceCalibrationTier::Trusted
            }
        );
        assert_eq!(
            run_tier_from_qc(r.traces.iter().map(|t| &t.qc)),
            r.calibration_tier
        );
    }
}

#[test]
fn trusted_is_figs_02_05_10_to_14() {
    assert_eq!(
        ids(&nbs_trusted_trace_runs()),
        [
            "nbs9264-fig02",
            "nbs9264-fig05",
            "nbs9264-fig10",
            "nbs9264-fig11",
            "nbs9264-fig12",
            "nbs9264-fig13",
            "nbs9264-fig14"
        ]
    );
    assert_eq!(
        ids(&nbs_trusted_saturated_trace_runs()),
        [
            "nbs9264-fig02",
            "nbs9264-fig10",
            "nbs9264-fig11",
            "nbs9264-fig12"
        ]
    );
    for r in nbs_trusted_saturated_trace_runs() {
        assert_eq!(r.inlet_condition, LiquidState::Saturated);
        assert_eq!(r.calibration_tier, TraceCalibrationTier::Trusted);
    }
}

#[test]
fn diagnostic_only_is_the_runs_with_overlapping_cold_tails_or_a_pre_t0_valve_opening() {
    assert_eq!(
        ids(&nbs_diagnostic_trace_runs()),
        [
            "nbs9264-fig03",
            "nbs9264-fig04",
            "nbs9264-fig06",
            "nbs9264-fig07"
        ]
    );
    for r in nbs_diagnostic_trace_runs() {
        assert_eq!(r.calibration_tier, TraceCalibrationTier::DiagnosticOnly);
    }
    // Trusted + diagnostic partition the corpus.
    assert_eq!(
        nbs_trusted_trace_runs().len() + nbs_diagnostic_trace_runs().len(),
        runs().len()
    );
}

fn min(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::INFINITY, f64::min)
}

#[test]
fn fig10_stn4_clicker_gold_resolved_the_frame_edge_truncation() {
    // Auto pipeline (2026-08-05) truncated stn4 at ~147 K (t=240 frame
    // line); the hand-clicked gold data continues through the steep knee to
    // ~98 K at the 250 s figure edge, so no flags remain.
    let tr = &run("nbs9264-fig10").traces[3];
    assert!(tr.qc.flags.is_empty());
    assert!(tr.qc.cold_tail_usable);
    assert!(min(&tr.wall_temps_k) > 95.0);
    assert!(min(&tr.wall_temps_k) < 100.0);
}

#[test]
fn fig12_stn4_clicker_gold_fully_clicked_to_the_86k_plateau() {
    let tr = &run("nbs9264-fig12").traces[3];
    assert_eq!(tr.original_marker_count, 24);
    assert!(tr.qc.flags.is_empty());
    assert!(tr.qc.cold_tail_usable);
    // Reaches the cold plateau (below the ~96 K inlet saturation).
    assert!(min(&tr.wall_temps_k) < 90.0);
}

#[test]
fn fig11_stns_1_to_3_stop_before_the_cold_plateau_stn4_usable() {
    let r = run("nbs9264-fig11");
    for i in 0..3 {
        assert!(
            r.traces[i]
                .qc
                .flags
                .contains(&TraceQcFlag::TruncatedColdTail)
        );
        assert!(!r.traces[i].qc.cold_tail_usable);
    }
    assert!(r.traces[3].qc.cold_tail_usable);
    let usable: Vec<u8> = cold_tail_usable_traces(r)
        .iter()
        .map(|t| t.station.id())
        .collect();
    assert_eq!(usable, [4]);
}

#[test]
fn sparse_original_markers_flag_agrees_with_marker_counts_corpus_wide() {
    for r in runs() {
        for tr in &r.traces {
            let sparse = tr.original_marker_count < SPARSE_MARKER_THRESHOLD;
            assert_eq!(
                tr.qc.flags.contains(&TraceQcFlag::SparseOriginalMarkers),
                sparse
            );
        }
    }
    // Clicker gold (2026-08-13): every station has ≥ 9 hand-clicked
    // markers — NO trace is sparse anymore (auto pipeline had fig12 stn3/4
    // at 7/4 chained markers).
    let sparse: Vec<String> = runs()
        .iter()
        .flat_map(|r| {
            r.traces
                .iter()
                .filter(|t| t.qc.flags.contains(&TraceQcFlag::SparseOriginalMarkers))
                .map(move |t| format!("{}/stn{}", r.run_id, t.station.id()))
        })
        .collect();
    assert!(sparse.is_empty());
}

#[test]
fn quality_weights_follow_the_documented_provisional_policy() {
    // Clean trace: full weight.
    assert_eq!(run("nbs9264-fig10").traces[0].quality_weight, 1.0);
    // Curve-crossing region halves the weight.
    assert_eq!(run("nbs9264-fig02").traces[3].quality_weight, 0.5);
    // fig12 stn4: clicker gold — no longer sparse/truncated, full weight.
    assert_eq!(run("nbs9264-fig12").traces[3].quality_weight, 1.0);
    // Oscillatory segment: ×0.75 (fig14 stn1).
    assert_eq!(run("nbs9264-fig14").traces[0].quality_weight, 0.75);
    // Floor: never below 0.25 regardless of flag stack.
    let stacked = trace_quality_weight(&TraceQc {
        flags: vec![
            TraceQcFlag::SparseOriginalMarkers,
            TraceQcFlag::AmbiguousTailAssignment,
            TraceQcFlag::OscillatorySegment,
        ],
        cold_tail_usable: false,
        notes: vec![],
    });
    assert_eq!(stacked, 0.25);
    // All weights inside [floor, 1].
    for r in runs() {
        for tr in &r.traces {
            assert!(tr.quality_weight >= 0.25 && tr.quality_weight <= 1.0);
        }
    }
}

#[test]
fn trusted_subset_13_of_16_traces_remain_cold_tail_usable() {
    // Clicker gold: fig02 all 4; fig10 all 4 (stn4 truncation resolved);
    // fig11 stn4 only; fig12 all 4 (stn4 sparse/truncated resolved) → 13.
    let usable: Vec<String> = nbs_trusted_saturated_trace_runs()
        .into_iter()
        .flat_map(|r| {
            cold_tail_usable_traces(r)
                .into_iter()
                .map(|t| format!("{}/stn{}", r.run_id, t.station.id()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(usable.len(), 13);
    assert!(usable.contains(&"nbs9264-fig10/stn4".to_string()));
    assert!(usable.contains(&"nbs9264-fig12/stn4".to_string()));
    for s in ["stn1", "stn2", "stn3"] {
        assert!(!usable.contains(&format!("nbs9264-fig11/{s}")));
    }
}

#[test]
fn data_integrity_times_ascending_values_finite_in_a_loose_band() {
    for r in runs() {
        for tr in &r.traces {
            assert!(tr.times_s.len() >= 4);
            for i in 0..tr.times_s.len() {
                assert!(tr.times_s[i].is_finite());
                assert!(tr.wall_temps_k[i].is_finite());
                // Loose digitization sanity band only — the NBS report itself
                // flags low-T TC inaccuracies; validity of low-T points is
                // carried by QC flags, not asserted here.
                assert!(tr.wall_temps_k[i] > 1.0);
                assert!(tr.wall_temps_k[i] < 400.0);
                if i > 0 {
                    assert!(tr.times_s[i] > tr.times_s[i - 1]);
                }
            }
        }
    }
}

#[test]
fn each_run_spans_its_metadata_time_span_and_starts_near_ambient() {
    for r in runs() {
        let t_max = r
            .traces
            .iter()
            .map(|t| t.times_s[t.times_s.len() - 1])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((t_max - r.time_span_s).abs() < 0.01);
        // Every run's warmest station sample is in the ambient band (the
        // report states the line starts ~ambient, ~270–300 K).
        let warmest = r
            .traces
            .iter()
            .map(|t| t.wall_temps_k[0])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(warmest > 240.0 && warmest < 310.0);
    }
}

#[test]
fn physically_suspect_low_t_regions_are_qc_marked_not_asserted_valid() {
    // fig02: stn3/4 knees cross at t~66 s in the hand-clicked gold data
    // (low-T crossing; NBS attributes such crossings to measurement error).
    let fig02 = run("nbs9264-fig02");
    assert!(
        fig02.traces[2]
            .qc
            .flags
            .contains(&TraceQcFlag::CurveCrossingRegion)
    );
    assert!(
        fig02.traces[3]
            .qc
            .flags
            .contains(&TraceQcFlag::CurveCrossingRegion)
    );
    // fig10: the auto-pipeline stn3/4 low-T crossing was a chaining
    // artifact — the clicker gold data has NO crossing, so no flag.
    let fig10 = run("nbs9264-fig10");
    assert!(
        !fig10.traces[2]
            .qc
            .flags
            .contains(&TraceQcFlag::CurveCrossingRegion)
    );
    assert!(
        !fig10.traces[3]
            .qc
            .flags
            .contains(&TraceQcFlag::CurveCrossingRegion)
    );
    // fig03: all four cold tails overlap → per-station tails unattributable.
    for tr in &run("nbs9264-fig03").traces {
        assert!(tr.qc.flags.contains(&TraceQcFlag::AmbiguousTailAssignment));
        assert!(!tr.qc.cold_tail_usable);
    }
    // fig06: pre-t=0 valve opening (time origin shifted) is flagged on all traces.
    for tr in &run("nbs9264-fig06").traces {
        assert!(tr.qc.flags.contains(&TraceQcFlag::PreTZeroValveOpening));
    }
}

#[test]
fn embedded_sha256_matches_the_source_csvs_on_disk() {
    let ds = nbs_trace_dataset();
    let mut hash = Sha256::new();
    let mut files = ds.source_files.clone();
    files.sort_unstable();
    for f in files {
        hash.update(f.as_bytes());
        hash.update([0u8]);
        hash.update(fs::read(digitized_dir().join("chilldown").join(f)).unwrap());
        hash.update([0u8]);
        assert_eq!(
            nbs9264_source_text(f).unwrap().as_bytes(),
            fs::read(digitized_dir().join("chilldown").join(f))
                .unwrap()
                .as_slice()
        );
    }
    let disk: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(disk, ds.source_hash_sha256);
    assert_eq!(disk, nbs9264_source_hash_sha256());
}

#[test]
fn parsed_run_data_row_counts_match_an_independent_csv_reparse() {
    let mut total = 0;
    for raw in nbs9264_trace_run_data() {
        let text =
            fs::read_to_string(digitized_dir().join("chilldown").join(&raw.source_file)).unwrap();
        let rows: Vec<&str> = text
            .split('\n')
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("time_s,"))
            .collect();
        let counts: Vec<usize> = CANONICAL_STATION_SOURCE_M
            .iter()
            .map(|m| {
                rows.iter()
                    .filter(|row| row.split(',').nth(1).unwrap().parse::<f64>().unwrap() == *m)
                    .count()
            })
            .collect();
        let want: Vec<usize> = raw.stations.iter().map(|s| s.times_s.len()).collect();
        assert_eq!(counts, want, "{}", raw.source_file);
        total += rows.len();
    }
    assert_eq!(total, 10_195);
}

#[test]
fn provenance_guard_rejects_the_positions_implied_by_the_bad_list() {
    // The bad list's first entry (20 ft) happens to coincide with the true
    // station 1; the other three are wrong and must be rejected.
    assert_eq!(station_id_from_source_m(6.1).unwrap(), Station::S1);
    for ft in [60.0, 100.0, 140.0] {
        let e = station_id_from_source_m(ft_to_m(ft))
            .unwrap_err()
            .to_string();
        assert!(e.contains("known-bad"), "{e}");
    }
    assert_eq!(NBS9264_KNOWN_BAD_STATION_FT, [20.0, 60.0, 100.0, 140.0]);
}

#[test]
fn inlet_restriction_csv_carries_the_bad_annotation_and_is_blocklisted() {
    let bad = "brennan1966_nbs9264_inlet_restriction_results.csv";
    assert!(NBS_TRACE_CORPUS_BLOCKED_SOURCES.contains(&bad));
    let text = fs::read_to_string(digitized_dir().join("chilldown").join(bad)).unwrap();
    // Confirm the audit finding is still visible in the file header...
    assert!(text.contains("~20, 60, 100, 140 ft"));
    // ...and that it is a scalar surge-pressure table, not a trace source.
    assert!(text.contains("peak_line_pressure_atm"));
    // No corpus run is sourced from it.
    for r in runs() {
        assert_ne!(r.provenance.source_file, bad);
    }
    assert!(nbs9264_source_files().iter().all(|f| *f != bad));
}

#[test]
fn validate_trace_corpus_errors_on_a_synthetic_run_using_the_bad_station_list() {
    let good = run("nbs9264-fig02");
    let mut bad = good.clone();
    bad.traces[1].station_source_m = ft_to_m(60.0); // 18.288 m — the known-bad second "station"
    let e = validate_trace_corpus(&[bad]).unwrap_err().to_string();
    assert!(e.contains("known-bad"), "{e}");
}

#[test]
fn validate_trace_corpus_errors_on_a_run_sourced_from_the_blocklisted_file() {
    let mut bad = run("nbs9264-fig02").clone();
    bad.run_id = "nbs9264-inlet-restriction".into();
    bad.provenance.source_file = "brennan1966_nbs9264_inlet_restriction_results.csv".into();
    let e = validate_trace_corpus(&[bad]).unwrap_err().to_string();
    assert!(e.contains("blocked"), "{e}");
}

#[test]
fn the_curated_corpus_validates() {
    validate_trace_corpus(runs()).unwrap();
    build_corpus().unwrap();
}

#[test]
fn condition_id_mapping_with_pressure_agreement() {
    assert_eq!(
        run("nbs9264-fig02").condition_id.as_deref(),
        Some("satLH2-P74.97")
    );
    assert_eq!(
        run("nbs9264-fig12").condition_id.as_deref(),
        Some("satLN2-P86.73")
    );
    assert_eq!(
        run("nbs9264-fig07").condition_id.as_deref(),
        Some("subLH2-P161.7")
    );
    // figs 10/11 (sat LN2 2.5/3.4 atm) have no Table-6 counterpart.
    assert_eq!(run("nbs9264-fig10").condition_id, None);
    assert_eq!(run("nbs9264-fig11").condition_id, None);
}

#[test]
fn fig02_stn4_smooth_knee_crossing_lands_near_the_table6_chilldown_time() {
    // Saturated run: local Tsat ≈ inlet liquid temperature; knee threshold
    // = Tsat + 15 K (primary chilldown definition, station 4).
    let r = run("nbs9264-fig02");
    let stn4 = &r.traces[3];
    assert!(stn4.qc.cold_tail_usable);
    let knee = threshold_crossing_time(
        &stn4.times_s,
        &stn4.wall_temps_k,
        r.inlet_liquid_temp_k + 15.0,
        CrossingDirection::Below,
    )
    .unwrap()
    .expect("knee crossing");
    // Cross-check only (±20 %): the digitized trace and the Table-6 knee
    // time are the SAME physical event read twice — never two constraints.
    assert!((knee - 68.0).abs() / 68.0 < 0.2, "{knee}");
}

// ---------------------------------------------------------------------------
// Cross-check against the TypeScript generator / loader (golden/nbs_data.json)
// ---------------------------------------------------------------------------

#[test]
fn raw_run_data_equals_the_typescript_generated_module() {
    let g = golden("nbs_data.json");
    assert_eq!(g["version"], nbs_trace_dataset().version);
    assert_eq!(
        g["sourceHash"].as_str().unwrap(),
        nbs9264_source_hash_sha256()
    );
    assert_eq!(g["totalSamples"], 10_195);
    let want_files: Vec<&str> = g["sourceFiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(want_files, nbs9264_source_files());

    let have: Vec<Value> = nbs9264_trace_run_data()
        .iter()
        .map(|r| {
            json!({
                "runId": r.run_id, "figure": r.figure, "pdfPage": r.pdf_page, "sourceFile": r.source_file,
                "fluid": r.fluid.as_str(), "liquidState": r.liquid_state.as_str(),
                "pDriveAtm": r.p_drive_atm, "pDrivePa": r.p_drive_pa, "tInletK": r.t_inlet_k,
                "timeSpanS": r.time_span_s, "resampleDtS": r.resample_dt_s,
                "uncTempK": r.unc_temp_k, "uncTimeS": r.unc_time_s,
                "figureFlagsText": r.figure_flags_text, "markersPerStation": r.markers_per_station,
                "stations": r.stations.iter().map(|s| json!({
                    "sourceM": s.source_m, "timesS": s.times_s, "wallTempsK": s.wall_temps_k,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    assert_json_close(&Value::Array(have), &g["rawRuns"], 0.0, "rawRuns");
}

#[test]
fn curated_corpus_equals_the_typescript_loader() {
    let g = golden("nbs_data.json");
    let have: Vec<Value> = runs()
        .iter()
        .map(|r| {
            let mut v = to_json(r);
            for t in v["traces"].as_array_mut().unwrap() {
                let o = t.as_object_mut().unwrap();
                o.remove("timesS");
                o.remove("wallTempsK");
            }
            v
        })
        .collect();
    assert_json_close(&Value::Array(have), &g["corpus"], 0.0, "corpus");
}
