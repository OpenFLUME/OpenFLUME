//! Tests for the TT-WF trace-evaluation plumbing (port of
//! `ttwfTraceEvaluation.test.ts`) — the artifact/summary layer of the Phase-3
//! fixed-parameter campaign.
//!
//! SCOPE DISCIPLINE (same as `trace_baseline.rs`): these tests pin the
//! PLUMBING — pre-registered parameter echo, accepted-step history
//! summarization with hand-computed expectations, per-station subcell-front
//! arrival interpolation, and run-level campaign pooling.  They deliberately
//! do NOT pin any numerical model-error value from a real solve.

use openflume_core::math::DetMath;
use openflume_core::schema::{TtWfConductorHistory, TtWfRegime};
use openflume_core::tt_wf::TTWF_DEFAULT_PARAMS;
use openflume_validation::nbs_chilldown::{Station, station_x_m};
use openflume_validation::ttwf_trace_evaluation::*;

mod support;
use support::assert_json_close;

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

#[test]
fn preregistered_params_equal_the_core_tt_wf_defaults() {
    // The evaluation driver self-checks this at startup and refuses to run
    // on drift; this test is the suite-level pin of the same contract.
    assert_eq!(
        TTWF_DEFAULT_PARAMS.front_energy_factor,
        TTWF_PREREGISTERED_PARAMS.front_energy_factor
    );
    assert_eq!(
        TTWF_DEFAULT_PARAMS.rewet_hysteresis_offset_k,
        TTWF_PREREGISTERED_PARAMS.rewet_hysteresis_offset_k
    );
}

const TIMES: [f64; 5] = [0.0, 1.0, 2.0, 3.0, 4.0];

fn history() -> TtWfConductorHistory {
    use TtWfRegime::{Db, Fb, Nb};
    TtWfConductorHistory {
        f_wet: vec![0.0, 0.2, 0.6, 1.0, 1.0],
        rewet_latched: vec![false, false, true, true, false],
        regime: vec![Fb, Fb, Nb, Nb, Db],
    }
}

#[test]
fn extracts_latch_transitions_smooth_f_wet_crossings_and_compressed_regime_runs() {
    let s = summarize_ttwf_conductor_history("conv1", 10.16, &TIMES, &history()).unwrap();
    assert_eq!(s.conductor_id, "conv1");
    close(s.axial_position_m, 10.16, 12);
    // Latch: set at t=2, clear at t=4; one transition each (chatter check).
    assert_eq!(s.latch_set_s, Some(2.0));
    assert_eq!(s.latch_clear_s, Some(4.0));
    assert_eq!(s.latch_set_count, 1);
    assert_eq!(s.latch_clear_count, 1);
    // fWet 0.5 crossing: between k=1 (0.2) and k=2 (0.6) → 1.75.
    close(s.f_wet_50_s.unwrap(), 1.75, 12);
    // fWet 0.99 crossing: between k=2 (0.6) and k=3 (1) → 2.975.
    close(s.f_wet_99_s.unwrap(), 2.975, 12);
    assert_eq!(s.final_f_wet, 1.0);
    assert_eq!(s.min_f_wet, 0.0);
    assert_eq!(s.max_f_wet, 1.0);
    // Regime compression: FB(0–1) → NB(2–3) → DB(4–4).
    assert_eq!(
        s.regime_runs,
        [
            TtWfRegimeRun {
                regime: TtWfRegime::Fb,
                from_s: 0.0,
                to_s: 1.0
            },
            TtWfRegimeRun {
                regime: TtWfRegime::Nb,
                from_s: 2.0,
                to_s: 3.0
            },
            TtWfRegimeRun {
                regime: TtWfRegime::Db,
                from_s: 4.0,
                to_s: 4.0
            },
        ]
    );
}

#[test]
fn never_latched_never_arrived_histories_report_none_not_fabricated_times() {
    let dry = TtWfConductorHistory {
        f_wet: vec![0.0; 5],
        rewet_latched: vec![false; 5],
        regime: vec![TtWfRegime::Fb; 5],
    };
    let s = summarize_ttwf_conductor_history("conv0", 0.0, &TIMES, &dry).unwrap();
    assert_eq!(s.latch_set_s, None);
    assert_eq!(s.latch_clear_s, None);
    assert_eq!(s.f_wet_50_s, None);
    assert_eq!(s.f_wet_99_s, None);
    assert_eq!(s.latch_set_count, 0);
    assert_eq!(
        s.regime_runs,
        [TtWfRegimeRun {
            regime: TtWfRegime::Fb,
            from_s: 0.0,
            to_s: 4.0
        }]
    );
}

#[test]
fn errors_on_a_history_time_length_mismatch_the_accepted_step_alignment_contract() {
    let bad = TtWfConductorHistory {
        f_wet: vec![0.0, 1.0],
        rewet_latched: vec![false, true],
        regime: vec![TtWfRegime::Fb, TtWfRegime::Nb],
    };
    let e = summarize_ttwf_conductor_history("conv0", 0.0, &TIMES, &bad)
        .unwrap_err()
        .to_string();
    assert!(e.contains("alignment contract"), "{e}");
}

#[test]
fn interpolates_the_f_wet_field_in_space_to_the_exact_station_before_crossing() {
    // Two conductors bracketing station 1 (6.096 m): x = 0 and 12.192 m.
    // fWet_a = [0,0,1,1] at x=0; fWet_b = [0,0,0,1] at x=12.192.
    // Station midpoint field = [0,0,0.5,1] → 0.5 crossing at t=2 (the
    // 'above' convention crosses AT the bracket start when the level is
    // hit exactly), 0.99 crossing at 2 + 0.98 = 2.98.
    let times = [0.0, 1.0, 2.0, 3.0];
    let arrivals = ttwf_station_front_arrivals(
        &times,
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
    let st1 = arrivals.iter().find(|a| a.station == Station::S1).unwrap();
    close(st1.f_wet_50_s.unwrap(), 2.0, 12);
    close(st1.f_wet_99_s.unwrap(), 2.98, 12);
}

#[test]
fn a_front_that_never_arrives_yields_none_reported_never_extrapolated() {
    let times = [0.0, 1.0, 2.0, 3.0];
    let arrivals = ttwf_station_front_arrivals(
        &times,
        &[
            FWetConductor {
                axial_position_m: 0.0,
                f_wet: vec![0.0, 0.1, 0.2, 0.3],
            },
            FWetConductor {
                axial_position_m: 60.96,
                f_wet: vec![0.0, 0.1, 0.2, 0.3],
            },
        ],
        None,
    )
    .unwrap();
    for a in arrivals {
        assert_eq!(a.f_wet_50_s, None);
        assert_eq!(a.f_wet_99_s, None);
    }
}

fn runs() -> Vec<CampaignRunRow> {
    let row = |id: &str, status: &str, m: Option<(f64, f64)>| CampaignRunRow {
        run_id: id.into(),
        status: status.into(),
        rmse_k: m.map(|x| x.0),
        mae_k: m.map(|x| x.1),
    };
    vec![
        row("runA", "ok", Some((10.0, 5.0))),
        row("runB", "ok", Some((20.0, 8.0))),
        row("runC", "timeout", None), // not evaluable — excluded, counted out
        row("runD", "ok", Some((30.0, 12.0))),
    ]
}

#[test]
fn pools_equal_weight_per_run_over_completed_solves_only() {
    let p = pool_campaign("ttWf", &runs(), None);
    assert_eq!(p.runs_ok, 3);
    // sqrt(mean(rmse²)) = sqrt((100+400+900)/3) = sqrt(466.67) ≈ 21.6025.
    close(p.rmse_k.unwrap(), (1400.0f64 / 3.0).sqrt(), 9);
    close(p.mae_k.unwrap(), (5.0 + 8.0 + 12.0) / 3.0, 12);
}

#[test]
fn run_restriction_intersects_before_pooling() {
    let p = pool_campaign("ttWf", &runs(), Some(&["runA", "runB"]));
    assert_eq!(p.runs_ok, 2);
    close(p.rmse_k.unwrap(), 250f64.sqrt(), 9);
    close(p.mae_k.unwrap(), 6.5, 12);
}

#[test]
fn a_closure_with_no_completed_solves_reports_none_never_0() {
    let p = pool_campaign(
        "ttWf",
        &[CampaignRunRow {
            run_id: "runX".into(),
            status: "timeout".into(),
            rmse_k: None,
            mae_k: None,
        }],
        None,
    );
    assert_eq!(p.runs_ok, 0);
    assert_eq!(p.rmse_k, None);
    assert_eq!(p.mae_k, None);
}

// ---- artifact schema (ttwf-trace-case@1) ------------------------------------------------

/// A case artifact in the field names the TypeScript interface (and the JSON
/// artifacts of the campaign) use; it must survive a decode/encode round trip
/// unchanged, so reports written by either implementation read in the other.
fn sample_artifact_json() -> serde_json::Value {
    serde_json::json!({
        "schema": "ttwf-trace-case@1",
        "commitSha": "abc", "measuredAt": "2026-01-01T00:00:00Z", "datasetVersion": "nbs9264-trace-corpus@1.1.0",
        "runId": "nbs9264-fig12", "closure": "ttWf",
        "ttwfParams": {"frontEnergyFactor": 1, "rewetHysteresisOffsetK": 2},
        "crossFluidExtrapolation": true,
        "config": {
            "fluidName": "Nitrogen", "segments": 6, "lengthM": 60.96, "drivingPressurePa": 596000,
            "outletPressurePa": 101325, "outletTemperatureK": 300, "initialTemperatureK": 306.8,
            "dtS": 10, "endTimeS": 300, "timeStepping": "fixed", "outletWallCoupling": "upwind",
            "solidProperties": "ofhc-copper", "closureParams": "defaults (untouched)",
        },
        "solve": {
            "status": "ok", "converged": true, "aborted": false, "timedOut": false, "solveWallS": 1.5, "steps": 30,
            "finalTimeS": 300, "hFloorClampCount": 0,
            "statePHFallbackCount": {"freshFactory": 0, "propsSI": 1, "saturationDome": 2, "lastResort": 3},
            "darrHartwig": {
                "validityClamps": {"relin": 0, "twetCrit": 1, "tvapLimit": 2, "frontDistance": 3, "regimeCollapse": 4},
                "propertyFailureCount": 0, "missingWallTempCount": 0,
            },
            "ttWf": {
                "fWetClampCount": 0, "latchSetCount": 1, "latchClearCount": 0, "invalidInputCount": 0,
                "energyLimiterCount": 0, "supplyLimiterCount": 0, "notIntegratedCount": 0,
            },
        },
        "energy": {
            "relativeError": 1e-9, "dStoredFluidJ": 1, "dStoredSolidJ": -2, "integralBoundaryFluxJ": 3,
            "integralBoundaryReservoirJ": 4, "scaleJ": 5, "method": TTWF_ENERGY_AUDIT_METHOD,
        },
        "kneeThresholdK": 111.3, "rateHalfWindowS": 10,
        "stations": [{
            "station": 4, "qualityWeight": 1, "coldTailUsable": true, "qcFlags": ["curveCrossingRegion"],
            "nSamples": 30, "overlapStartS": 0, "overlapEndS": 130, "rmseK": 5, "maeK": 4, "nrmse": 0.02,
            "scaleK": 220, "onsetConvention": {"model": "belowThreshold290", "data": "dropFromStart5"},
            "features": {
                "onsetS": {"model": 1, "data": 2},
                "crossing150KS": {"model": 60, "data": 59, "dataReason": "x"},
                "crossing50KS": {}, "kneeS": {"model": 100}, "drop150to50S": {"data": 3},
                "peakRateKperS": {"model": 11, "data": 12, "atS": {"model": 55, "data": 56}},
                "plateauFraction": {"model": 0.7},
            },
        }],
        "pooled": {"nStations": 4, "nSamples": 100, "rmseK": 6, "maeK": 5},
        "front150": {
            "model": {"arrivals": [{"station": 1, "timeS": 10}], "missingStations": [4], "complete": false},
            "data": {"arrivals": [], "missingStations": [], "complete": true},
            "discordantPairs": 0,
        },
        "scalar": {
            "chilldownTimeS": 130, "thresholdK": 111.3, "tSatLocalK": 96.3, "dataKneeS": 128,
            "table6": {"conditionId": "satLN2-P86.73", "experimentalS": 130, "gfsspS": 140, "errorPct": 1.5},
        },
        "modelStationTraces": [{"station": 1, "timesS": [0, 10], "valuesK": [300, 200]}],
        "ttwf": {
            "timesS": [0, 10],
            "perConductor": [{
                "conductorId": "conv1", "axialPositionM": 10.16, "latchSetS": 10, "latchSetCount": 1,
                "latchClearCount": 0, "fWet50S": 5, "fWet99S": 9, "finalFWet": 1, "minFWet": 0, "maxFWet": 1,
                "regimeRuns": [{"regime": "FB", "fromS": 0, "toS": 10}],
            }],
            "perStation": [{"station": 1, "fWet50S": 5}],
            "histories": {"conv1": {
                "axialPositionM": 10.16, "fWet": [0, 1], "rewetLatched": [false, true], "regime": ["FB", "DB"],
            }},
        },
    })
}

#[test]
fn the_case_artifact_round_trips_in_the_typescript_field_names() {
    let json = sample_artifact_json();
    let a: TtWfTraceCaseArtifact = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(a.solve.state_ph_fallback_count.props_si, 1);
    assert_eq!(
        a.stations[0]
            .features
            .crossing_150k_s
            .data_reason
            .as_deref(),
        Some("x")
    );
    assert_eq!(
        a.ttwf.as_ref().unwrap().per_conductor[0].f_wet_99_s,
        Some(9.0)
    );
    let back = serde_json::to_value(&a).unwrap();
    assert_json_close(&back, &json, 0.0, "artifact");
}
