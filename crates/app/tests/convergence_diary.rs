//! Ports of `convergenceDiary.test.ts`, `diaryPresentation.test.ts` and the
//! diary half of `runDiarySession.test.ts`.
mod common;

use common::results::*;
use openflume_app::state::convergence_diary::*;
use openflume_app::state::diary_presentation::*;
use openflume_app::state::provenance::{config_hash, settings_summary};
use openflume_app::state::solve::{ProgressPayload, SolveOutput};
use serde_json::json;

fn steady(over: serde_json::Value) -> SolveOutput {
    SolveOutput::Steady(Box::new(steady_result(over)))
}
fn transient(over: serde_json::Value) -> SolveOutput {
    SolveOutput::Transient(Box::new(transient_result(over)))
}
fn sp(iteration: usize, residual: f64) -> ProgressPayload {
    ProgressPayload::Steady {
        iteration,
        residual,
    }
}
fn tp(step: usize, time: f64, end: f64, dt: Option<f64>, total: Option<usize>) -> ProgressPayload {
    ProgressPayload::Transient {
        step,
        total_steps: total,
        time,
        end_time: end,
        dt,
        partial: None,
    }
}
fn kinds(d: &RunDiary) -> Vec<DiaryEventKind> {
    d.events.iter().map(|e| e.kind).collect()
}
fn find(d: &RunDiary, k: DiaryEventKind) -> Option<&DiaryEvent> {
    d.events.iter().find(|e| e.kind == k)
}
fn find_all(d: &RunDiary, k: DiaryEventKind) -> Vec<&DiaryEvent> {
    d.events.iter().filter(|e| e.kind == k).collect()
}
fn feed(c: &mut DiaryCollector, residuals: &[f64]) {
    for (i, r) in residuals.iter().enumerate() {
        c.on_progress(&sp(i + 1, *r));
    }
}
fn data_f64(e: &DiaryEvent, key: &str) -> f64 {
    e.data.as_ref().unwrap()[key].as_f64().unwrap()
}
fn json_text(d: &RunDiary) -> String {
    serde_json::to_string(&diary_to_json(d)).unwrap()
}

#[track_caller]
fn expect_accounting(d: &RunDiary) {
    let a = d.accounting;
    assert_eq!(a.emitted, d.events.len() + a.dropped + a.coalesced);
    assert!(d.events.len() <= a.cap);
    for (i, e) in d.events.iter().enumerate() {
        assert_eq!(e.seq, i);
    }
}

fn new(mode: &str) -> DiaryCollector {
    DiaryCollector::new(&diary_config(mode), DiaryExtras::default())
}

// ── steady progress milestones ──────────────────────────────────────────

#[test]
fn emits_one_residual_decade_per_newly_entered_decade() {
    let mut c = new("steady");
    feed(&mut c, &[5e-2, 4e-2, 3e-2, 2e-2, 8e-4, 7e-4, 6e-4, 2e-9]);
    let d = c.finalize_from_result(&steady(json!({})));
    let decades = find_all(&d, DiaryEventKind::ResidualDecade);
    assert_eq!(decades.len(), 2);
    assert_eq!(data_f64(decades[0], "decade"), -4.0);
    assert_eq!(data_f64(decades[0], "residual"), 8e-4);
    assert_eq!(data_f64(decades[1], "decade"), -9.0);
    assert_eq!(data_f64(decades[1], "residual"), 2e-9);
    assert_eq!(decades[0].category, DiaryCategory::Convergence);
    assert_eq!(decades[0].severity, DiarySeverity::Info);
    expect_accounting(&d);
}

#[test]
fn identical_progress_streams_yield_identical_diaries() {
    let residuals = [1e-1, 3e-2, 8e-3, 2e-4, 9e-6, 1e-9];
    let run = || {
        let mut c = new("steady");
        feed(&mut c, &residuals);
        c.finalize_from_result(&steady(
            json!({ "iterations": residuals.len(), "residual": 1e-9 }),
        ))
    };
    assert_eq!(json_text(&run()), json_text(&run()));
}

#[test]
fn no_convergence_events_when_residual_stays_in_one_decade() {
    let mut c = new("steady");
    feed(&mut c, &[5e-3, 4e-3, 3e-3]);
    let d = c.finalize_from_result(&steady(json!({})));
    assert!(find_all(&d, DiaryEventKind::ResidualDecade).is_empty());
    assert!(find_all(&d, DiaryEventKind::ResidualStall).is_empty());
    assert_eq!(
        kinds(&d),
        [DiaryEventKind::RunStart, DiaryEventKind::RunFinish]
    );
}

#[test]
fn coalesced_stall_warning_after_threshold_samples() {
    let mut c = new("steady");
    let residuals = vec![5e-3; STALL_SAMPLE_THRESHOLD * 3 + 1];
    feed(&mut c, &residuals);
    let d = c.finalize_from_result(&steady(
        json!({ "converged": false, "iterations": residuals.len(), "residual": 5e-3 }),
    ));
    let stalls = find_all(&d, DiaryEventKind::ResidualStall);
    assert_eq!(stalls.len(), 1);
    assert_eq!(stalls[0].severity, DiarySeverity::Warning);
    assert_eq!(stalls[0].count, Some(3));
    assert!(stalls[0].message.contains("progress samples"));
    assert_eq!(
        stalls[0].at,
        DiaryCoordinate::Steady {
            iteration: residuals.len() as f64
        }
    );
    assert_eq!(d.summary.warning_count, 2);
    expect_accounting(&d);
}

#[test]
fn rebound_notice_when_residual_jumps_10x_above_best() {
    let mut c = new("steady");
    feed(&mut c, &[1e-2, 1e-4, 5e-3]);
    let d = c.finalize_from_result(&steady(json!({ "converged": false })));
    let r = find(&d, DiaryEventKind::ResidualRebound).expect("rebound");
    assert_eq!(r.severity, DiarySeverity::Notice);
    assert_eq!(data_f64(r, "residual"), 5e-3);
    assert_eq!(data_f64(r, "bestResidual"), 1e-4);
}

#[test]
fn non_finite_residuals_are_a_warning_and_never_leak_into_json() {
    let mut c = new("steady");
    c.on_progress(&sp(1, f64::NAN));
    c.on_progress(&sp(2, f64::NAN));
    c.on_progress(&sp(3, 1e-3));
    let d = c.finalize_from_result(&steady(json!({})));
    let nf = find(&d, DiaryEventKind::ResidualNonFinite).unwrap();
    assert_eq!(nf.severity, DiarySeverity::Warning);
    assert_eq!(nf.count, Some(2));
    let text = json_text(&d);
    assert!(!text.contains("NaN") && !text.contains("Infinity"));
    expect_accounting(&d);
}

// ── steady final synthesis ──────────────────────────────────────────────

#[test]
fn converged_outcome_with_iterations_and_residual() {
    let d = new("steady")
        .finalize_from_result(&steady(json!({ "iterations": 42, "residual": 3.2e-9 })));
    assert_eq!(d.summary.outcome, DiaryOutcome::Converged);
    assert_eq!(d.summary.iterations, Some(42.0));
    assert_eq!(d.summary.residual, Some(3.2e-9));
    assert!(d.summary.digest.contains("converged"));
    assert!(d.summary.digest.contains("42 iter"));
    assert!(d.summary.digest.contains("3.20e-9"));
    let f = find(&d, DiaryEventKind::RunFinish).unwrap();
    assert_eq!(f.severity, DiarySeverity::Info);
    assert_eq!(f.at, DiaryCoordinate::Steady { iteration: 42.0 });
}

#[test]
fn not_converged_outcome_is_a_warning() {
    let d = new("steady").finalize_from_result(&steady(
        json!({ "converged": false, "iterations": 100, "residual": 4e-3 }),
    ));
    assert_eq!(d.summary.outcome, DiaryOutcome::NotConverged);
    assert_eq!(
        find(&d, DiaryEventKind::RunFinish).unwrap().severity,
        DiarySeverity::Warning
    );
    assert_eq!(d.summary.warning_count, 1);
    assert!(d.summary.digest.contains("NOT converged"));
}

#[test]
fn reports_ptc_activity() {
    let d = new("steady").finalize_from_result(&steady(
        json!({ "ptcDeltaTau": [0.05, 0.025, 0.0125], "ptcShrinks": 2 }),
    ));
    assert_eq!(d.summary.ptc_active, Some(true));
    assert_eq!(d.summary.ptc_final_delta_tau, Some(0.0125));
    assert_eq!(d.summary.ptc_shrinks, Some(2.0));
    assert!(d.summary.digest.contains("PTC"));
    assert!(d.summary.digest.contains("2 shrinks"));
    let d2 = new("steady")
        .finalize_from_result(&steady(json!({ "ptcDeltaTau": 0.05, "ptcShrinks": 0 })));
    assert_eq!(d2.summary.ptc_final_delta_tau, Some(0.05));
}

#[test]
fn user_terminated_takes_precedence_and_carries_the_sanitised_reason() {
    let d = new("steady").finalize_from_result(&steady(json!({
        "converged": false, "aborted": true, "userTerminated": true,
        "terminationReason": "tank\nempty\t"
    })));
    assert_eq!(d.summary.outcome, DiaryOutcome::UserTerminated);
    let f = find(&d, DiaryEventKind::RunFinish).unwrap();
    assert_eq!(f.severity, DiarySeverity::Notice);
    assert!(f.message.contains("tank empty"));
    assert!(!f.message.contains('\n') && !f.message.contains('\t'));
    assert_eq!(f.data.as_ref().unwrap()["terminationReason"], "tank empty");
}

#[test]
fn aborted_outcome() {
    let d =
        new("steady").finalize_from_result(&steady(json!({ "converged": false, "aborted": true })));
    assert_eq!(d.summary.outcome, DiaryOutcome::Aborted);
    assert_eq!(
        find(&d, DiaryEventKind::RunFinish).unwrap().severity,
        DiarySeverity::Warning
    );
}

// ── transient ───────────────────────────────────────────────────────────

#[test]
fn quartile_milestones_not_every_callback() {
    let mut c = new("transient");
    for step in 0..=10 {
        c.on_progress(&tp(step, step as f64 * 10.0, 100.0, Some(1.0), None));
    }
    let d = c.finalize_from_result(&transient(json!({})));
    let m = find_all(&d, DiaryEventKind::ProgressMilestone);
    assert_eq!(m.len(), 3);
    let fr: Vec<f64> = m.iter().map(|e| data_f64(e, "fraction")).collect();
    assert_eq!(fr, [0.25, 0.5, 0.75]);
    assert!(m[0].message.contains("25% of end time reached"));
    assert!(find_all(&d, DiaryEventKind::DtObservation).is_empty());
    assert_eq!(d.events.len(), 5);
    expect_accounting(&d);
}

#[test]
fn falls_back_to_step_quartiles_without_a_usable_end_time() {
    let mut cfg = diary_config("transient");
    cfg.settings.end_time = None;
    let mut c = DiaryCollector::new(&cfg, DiaryExtras::default());
    for step in 0..=8 {
        c.on_progress(&tp(step, step as f64, f64::NAN, Some(1.0), Some(8)));
    }
    let d = c.finalize_from_result(&transient(json!({})));
    let m = find_all(&d, DiaryEventKind::ProgressMilestone);
    let fr: Vec<f64> = m.iter().map(|e| data_f64(e, "fraction")).collect();
    assert_eq!(fr, [0.25, 0.5, 0.75]);
    assert!(m[0].message.contains("of steps reached"));
}

#[test]
fn dt_range_and_large_changes_only_after_dt_varies() {
    let mut c = new("transient");
    for (i, dt) in [0.1, 0.1, 0.1, 0.2, 0.2, 0.9, 0.9, 0.05].iter().enumerate() {
        c.on_progress(&tp(i, i as f64, 1000.0, Some(*dt), None));
    }
    let d = c.finalize_from_result(&transient(json!({})));
    let obs = find_all(&d, DiaryEventKind::DtObservation);
    assert_eq!(obs.len(), 1);
    assert_eq!(data_f64(obs[0], "minDt"), 0.05);
    assert_eq!(data_f64(obs[0], "maxDt"), 0.9);
    assert_eq!(data_f64(obs[0], "largeChanges"), 2.0);
    assert!(obs[0].message.contains("large changes"));
}

#[test]
fn transient_reached_end_and_converged() {
    let d = new("transient").finalize_from_result(&transient(json!({})));
    assert_eq!(d.summary.outcome, DiaryOutcome::Converged);
    assert_eq!(d.summary.reached_end, Some(true));
    assert_eq!(d.summary.steps, Some(2.0));
    assert_eq!(d.summary.last_time, Some(100.0));
    assert!(d.summary.digest.contains("reached t=100s"));
}

#[test]
fn adaptive_stats_rejected_dtmin_and_accuracy_limited() {
    let d = DiaryCollector::new(&adaptive_config(), DiaryExtras::default()).finalize_from_result(
        &transient(json!({ "stats": {
            "steps": 90, "rejectedSteps": 10, "minDt": 1e-4, "maxDt": 0.5,
            "dtAtMinCount": 3, "accuracyLimited": true } })),
    );
    assert_eq!(d.summary.outcome, DiaryOutcome::Converged);
    assert_eq!(d.summary.steps, Some(90.0));
    assert_eq!(d.summary.rejected_steps, Some(10.0));
    assert_eq!(d.summary.min_dt, Some(1e-4));
    assert_eq!(d.summary.max_dt, Some(0.5));
    assert_eq!(d.summary.dt_at_min_count, Some(3.0));
    assert_eq!(d.summary.accuracy_limited, Some(true));
    let rej = find(&d, DiaryEventKind::RejectedSteps).unwrap();
    assert_eq!(rej.severity, DiarySeverity::Notice);
    assert_eq!(rej.category, DiaryCategory::StepControl);
    assert!(rej.message.contains("rejected 10 of 100"));
    let hit = find(&d, DiaryEventKind::DtMinHits).unwrap();
    assert_eq!(hit.severity, DiarySeverity::Warning);
    assert!(hit.message.contains("3 steps"));
    assert_eq!(
        find(&d, DiaryEventKind::AccuracyLimited).unwrap().severity,
        DiarySeverity::Warning
    );
    assert_eq!(d.summary.warning_count, 2);
    assert!(d.summary.digest.contains("2 warnings"));
    expect_accounting(&d);
}

#[test]
fn fixed_stepping_warns_on_high_scaled_step_residuals_only() {
    let d = new("transient").finalize_from_result(&transient(
        json!({ "converged": false, "stepResidualsScaled": [1e-5, 0.5, 1e-6, 0.02] }),
    ));
    let w = find(&d, DiaryEventKind::StepResidualHigh).unwrap();
    assert_eq!(w.severity, DiarySeverity::Warning);
    assert_eq!(w.category, DiaryCategory::Convergence);
    assert_eq!(data_f64(w, "count"), 2.0);
    assert_eq!(data_f64(w, "total"), 4.0);
    assert_eq!(data_f64(w, "max"), 0.5);
    assert_eq!(data_f64(w, "threshold"), STEP_RESIDUAL_SCALED_WARN);
    let clean = new("transient")
        .finalize_from_result(&transient(json!({ "stepResidualsScaled": [1e-5, 1e-4] })));
    assert!(find(&clean, DiaryEventKind::StepResidualHigh).is_none());
}

#[test]
fn stopped_short_cases() {
    let d = new("transient").finalize_from_result(&transient(
        json!({ "converged": false, "aborted": true, "times": [0, 10] }),
    ));
    assert_eq!(d.summary.outcome, DiaryOutcome::StoppedShort);
    assert_eq!(d.summary.reached_end, Some(false));
    assert!(d.summary.digest.contains("stopped at t=10s of 100s"));
    let d = new("transient").finalize_from_result(&transient(json!({ "times": [0, 10] })));
    assert_eq!(d.summary.outcome, DiaryOutcome::StoppedShort);
}

#[test]
fn transient_user_terminated_precedes_stopped_short() {
    let d = new("transient").finalize_from_result(&transient(
        json!({ "userTerminated": true, "terminationReason": "level low", "times": [0, 10] }),
    ));
    assert_eq!(d.summary.outcome, DiaryOutcome::UserTerminated);
    assert!(
        find(&d, DiaryEventKind::RunFinish)
            .unwrap()
            .message
            .contains("level low")
    );
}

#[test]
fn not_converged_when_end_reached_but_steps_failed() {
    let d = new("transient").finalize_from_result(&transient(json!({ "converged": false })));
    assert_eq!(d.summary.outcome, DiaryOutcome::NotConverged);
    assert_eq!(d.summary.reached_end, Some(true));
}

// ── cancel / error ──────────────────────────────────────────────────────

#[test]
fn cancelled_partial_diary_from_latest_progress() {
    let mut c = new("steady");
    feed(&mut c, &[1e-2, 1e-3]);
    let d = c.finalize_cancelled();
    assert_eq!(d.summary.outcome, DiaryOutcome::Cancelled);
    assert_eq!(d.summary.partial, Some(true));
    assert_eq!(d.summary.progress_updates, 2);
    let f = find(&d, DiaryEventKind::RunFinish).unwrap();
    assert_eq!(f.severity, DiarySeverity::Notice);
    assert!(f.message.contains("partial diary"));
    assert!(f.message.contains("2 progress updates"));
    assert_eq!(f.at, DiaryCoordinate::Steady { iteration: 2.0 });
    expect_accounting(&d);
}

#[test]
fn cancelled_with_no_progress_uses_the_origin_coordinate() {
    let d = new("transient").finalize_cancelled();
    assert_eq!(d.summary.outcome, DiaryOutcome::Cancelled);
    assert_eq!(
        find(&d, DiaryEventKind::RunFinish).unwrap().at,
        DiaryCoordinate::Transient {
            time: 0.0,
            step: 0.0
        }
    );
}

#[test]
fn error_is_sanitised_warning_and_partial() {
    let mut c = new("transient");
    c.on_progress(&tp(3, 3.0, 100.0, Some(1.0), None));
    let d = c.finalize_error("solver blew up\nat row 7\u{0}");
    assert_eq!(d.summary.outcome, DiaryOutcome::Error);
    assert_eq!(d.summary.partial, Some(true));
    let f = find(&d, DiaryEventKind::RunFinish).unwrap();
    assert_eq!(f.severity, DiarySeverity::Warning);
    assert!(f.message.contains("solver blew up at row 7"));
    assert!(!f.message.contains('\n') && !f.message.contains('\u{0}'));
    assert_eq!(
        f.at,
        DiaryCoordinate::Transient {
            time: 3.0,
            step: 3.0
        }
    );
}

#[test]
fn first_finalize_wins_and_later_progress_is_ignored() {
    let mut c = new("steady");
    let d1 = c.finalize_cancelled();
    c.on_progress(&sp(5, 1.0));
    let d2 = c.finalize_from_result(&steady(json!({})));
    assert_eq!(d2.summary.outcome, DiaryOutcome::Cancelled);
    assert_eq!(d2.accounting, d1.accounting);
}

// ── retention cap ───────────────────────────────────────────────────────

#[test]
fn cap_keeps_anchors_and_accounts_every_drop() {
    let mut c = DiaryCollector::new(
        &diary_config("steady"),
        DiaryExtras {
            cap: Some(10),
            ..Default::default()
        },
    );
    let mut residuals = vec![1e-1];
    for k in 0..15 {
        residuals.push(1.0);
        residuals.push(10f64.powi(-(k + 2)));
    }
    feed(&mut c, &residuals);
    let d = c.finalize_from_result(&steady(json!({ "converged": false })));
    assert_eq!(d.events.len(), 10);
    assert_eq!(d.events[0].kind, DiaryEventKind::RunStart);
    assert_eq!(d.events.last().unwrap().kind, DiaryEventKind::RunFinish);
    assert!(d.accounting.dropped > 0);
    expect_accounting(&d);
}

#[test]
fn warnings_survive_while_routine_info_is_evicted() {
    let mut c = DiaryCollector::new(
        &diary_config("steady"),
        DiaryExtras {
            cap: Some(6),
            ..Default::default()
        },
    );
    feed(&mut c, &vec![1e-2; STALL_SAMPLE_THRESHOLD + 1]);
    let mut flood = Vec::new();
    for k in 0..12 {
        flood.push(1.0);
        flood.push(10f64.powi(-(k + 2)));
    }
    feed(&mut c, &flood);
    let d = c.finalize_from_result(&steady(json!({ "converged": false })));
    assert_eq!(d.events.len(), 6);
    assert!(find(&d, DiaryEventKind::ResidualStall).is_some());
    assert_eq!(d.events[0].kind, DiaryEventKind::RunStart);
    expect_accounting(&d);
}

#[test]
fn routine_event_is_refused_when_the_buffer_holds_higher_tiers() {
    let mut c = DiaryCollector::new(
        &diary_config("steady"),
        DiaryExtras {
            cap: Some(4),
            ..Default::default()
        },
    );
    feed(&mut c, &vec![5e-3; STALL_SAMPLE_THRESHOLD + 1]);
    feed(&mut c, &[1.0, 1e-9]);
    let d = c.finalize_from_result(&steady(json!({ "converged": false })));
    assert!(d.events.len() <= 4);
    assert!(find(&d, DiaryEventKind::ResidualStall).is_some());
    assert_eq!(d.events[0].kind, DiaryEventKind::RunStart);
    assert_eq!(d.events.last().unwrap().kind, DiaryEventKind::RunFinish);
    expect_accounting(&d);
}

// ── coalescing, hygiene ─────────────────────────────────────────────────

#[test]
fn consecutive_dt_observations_coalesce_and_count() {
    let mut c = new("transient");
    for (i, dt) in [0.1, 0.2, 0.3, 0.4].iter().enumerate() {
        c.on_progress(&tp(i, i as f64, 1000.0, Some(*dt), None));
    }
    let d = c.finalize_from_result(&transient(json!({})));
    assert_eq!(
        find(&d, DiaryEventKind::DtObservation).unwrap().count,
        Some(3)
    );
    assert!(d.accounting.coalesced >= 2);
    expect_accounting(&d);
}

#[test]
fn long_messages_are_capped_and_control_characters_stripped() {
    let s = sanitize_diary_text(&format!("a\nb\t{}", "x".repeat(500)), DIARY_MESSAGE_CAP);
    assert!(s.encode_utf16().count() <= DIARY_MESSAGE_CAP);
    assert!(!s.contains('\n') && !s.contains('\t'));
    assert!(s.starts_with("a b"));
    let d = new("steady").finalize_error(&format!("boom\n{}", "y".repeat(500)));
    let f = find(&d, DiaryEventKind::RunFinish).unwrap();
    assert!(f.message.encode_utf16().count() <= DIARY_MESSAGE_CAP);
    assert!(d.summary.digest.encode_utf16().count() <= DIARY_MESSAGE_CAP);
}

// ── degenerate inputs ───────────────────────────────────────────────────

#[test]
fn nan_steady_result_never_emits_nan() {
    let mut r = steady_result(json!({}));
    r.residual = f64::NAN;
    let d = new("steady").finalize_from_result(&SolveOutput::Steady(Box::new(r)));
    assert_eq!(d.summary.residual, None);
    let text = json_text(&d);
    assert!(!text.contains("NaN") && !text.contains("Infinity"));
    assert!(
        !find(&d, DiaryEventKind::RunFinish)
            .unwrap()
            .message
            .contains("NaN")
    );
}

#[test]
fn empty_transient_result_is_stopped_short_with_zero_steps() {
    let d = new("transient").finalize_from_result(&transient(
        json!({ "converged": false, "times": [], "nodes": {}, "branches": {} }),
    ));
    assert_eq!(d.summary.outcome, DiaryOutcome::StoppedShort);
    assert_eq!(d.summary.steps, Some(0.0));
    let text = json_text(&d);
    assert!(!text.contains("NaN") && !text.contains("Infinity"));
}

#[test]
fn degenerate_stats_and_non_finite_step_residuals_are_sanitised() {
    let mut r = transient_result(json!({}));
    r.stats = Some(openflume_core::schema::TransientStats {
        steps: 0,
        rejected_steps: 0,
        min_dt: f64::INFINITY,
        max_dt: f64::NEG_INFINITY,
        dt_at_min_count: None,
        accuracy_limited: None,
    });
    r.step_residuals_scaled = Some(vec![f64::NAN, f64::INFINITY]);
    let d = new("transient").finalize_from_result(&SolveOutput::Transient(Box::new(r)));
    assert_eq!(d.summary.min_dt, None);
    assert!(find(&d, DiaryEventKind::StepResidualHigh).is_none());
    let text = json_text(&d);
    assert!(!text.contains("NaN") && !text.contains("Infinity"));
}

#[test]
fn empty_ptc_array_does_not_panic() {
    let d = new("steady").finalize_from_result(&steady(json!({ "ptcDeltaTau": [] })));
    assert_eq!(d.summary.ptc_active, Some(true));
    assert_eq!(d.summary.ptc_final_delta_tau, None);
}

// ── offline diary ───────────────────────────────────────────────────────

#[test]
fn offline_diary_acknowledges_missing_progress() {
    let d = build_diary_from_result(
        &diary_config("steady"),
        &steady(json!({ "iterations": 12, "residual": 1e-8 })),
        DiaryExtras::default(),
    );
    assert_eq!(
        kinds(&d),
        [
            DiaryEventKind::RunStart,
            DiaryEventKind::FinalEvidenceOnly,
            DiaryEventKind::RunFinish
        ]
    );
    let f = find(&d, DiaryEventKind::FinalEvidenceOnly).unwrap();
    assert_eq!(f.severity, DiarySeverity::Notice);
    assert!(f.message.contains("no live progress"));
    assert_eq!(d.summary.outcome, DiaryOutcome::Converged);
    assert_eq!(d.summary.iterations, Some(12.0));
    expect_accounting(&d);
}

#[test]
fn offline_diary_is_deterministic_and_carries_provenance() {
    let cfg = adaptive_config();
    let result = transient(json!({ "stats": {
        "steps": 5, "rejectedSteps": 1, "minDt": 1e-3, "maxDt": 0.2,
        "dtAtMinCount": 1, "accuracyLimited": true } }));
    let a = build_diary_from_result(&cfg, &result, DiaryExtras::default());
    let b = build_diary_from_result(&cfg, &result, DiaryExtras::default());
    assert_eq!(json_text(&a), json_text(&b));
    assert_eq!(a.provenance.config_hash, config_hash(&cfg));
    assert_eq!(a.provenance.settings_summary, settings_summary(&cfg));
    assert_eq!(a.provenance.model_name, "Diary");
    assert!(find(&a, DiaryEventKind::AccuracyLimited).is_some());
}

#[test]
fn caller_supplied_sha256_is_attached() {
    let sha = "ab".repeat(32);
    let d = build_diary_from_result(
        &diary_config("steady"),
        &steady(json!({})),
        DiaryExtras {
            config_sha256: Some(sha.clone()),
            ..Default::default()
        },
    );
    assert_eq!(d.provenance.config_sha256.as_deref(), Some(sha.as_str()));
    assert!(diary_to_text(&d).contains("sha256="));
}

// ── formatting helpers ──────────────────────────────────────────────────

#[test]
fn json_payload_has_a_stable_shape() {
    let mut c = new("steady");
    feed(&mut c, &[1e-1, 1e-3]);
    let json = diary_to_json(&c.finalize_from_result(&steady(json!({}))));
    assert_eq!(json.version, DIARY_VERSION);
    assert_eq!(json.mode, DiaryMode::Steady);
    assert_eq!(json.outcome, DiaryOutcome::Converged);
    assert_eq!(json.warning_count, 0);
    assert!(
        json.provenance.config_hash.len() == 16
            && json
                .provenance
                .config_hash
                .chars()
                .all(|c| c.is_ascii_hexdigit())
    );
    assert_eq!(
        json.events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            DiaryEventKind::RunStart,
            DiaryEventKind::ResidualDecade,
            DiaryEventKind::RunFinish
        ]
    );
    assert_eq!(json.accounting.cap, DIARY_EVENT_CAP);
    let v = serde_json::to_value(&json).unwrap();
    assert_eq!(v["events"][0]["kind"], "runStart");
    assert_eq!(
        v["events"][2]["at"],
        json!({ "kind": "steady", "iteration": 2 })
    );
}

#[test]
fn text_rendering_has_header_events_digest_and_accounting() {
    let mut c = new("transient");
    for step in 0..=4 {
        c.on_progress(&tp(step, step as f64 * 25.0, 100.0, Some(1.0), None));
    }
    let text = diary_to_text(&c.finalize_from_result(&transient(json!({}))));
    for needle in [
        "convergence diary v1",
        "mode=transient",
        "outcome=converged",
        "model=Diary",
        "hash=",
        "25% of end time reached",
        "t=25s step 1",
        "digest: converged",
        "dropped=0 coalesced=0 cap=200",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in\n{text}");
    }
    assert!(!text.contains("T0") || !text.contains("-12-")); // no ISO timestamps
    let raw = json_text(&build_diary_from_result(
        &diary_config("steady"),
        &steady(json!({})),
        DiaryExtras::default(),
    ));
    assert!(!raw.contains("timestamp"));
}

#[test]
fn progress_payload_with_a_live_trajectory_is_accepted() {
    let mut c = new("transient");
    c.on_progress(&ProgressPayload::Transient {
        step: 5,
        total_steps: Some(10),
        time: 50.0,
        end_time: 100.0,
        dt: Some(1.0),
        partial: Some(Box::new(transient_result(json!({ "times": [0, 50] })))),
    });
    c.on_progress(&sp(3, 1e-4)); // a steady payload into a transient collector is tolerated
    assert_eq!(c.snapshot().summary.progress_updates, 2);
}

// ── diaryPresentation ───────────────────────────────────────────────────

fn decade_diary(decades: usize) -> RunDiary {
    let mut c = new("steady");
    c.on_progress(&sp(0, 1.0));
    for k in 1..=decades {
        c.on_progress(&sp(k, 10f64.powi(-(k as i32))));
    }
    c.finalize_from_result(&steady(
        json!({ "iterations": decades, "residual": 10f64.powi(-(decades as i32)) }),
    ))
}

#[test]
fn coordinate_labels() {
    assert_eq!(
        diary_coordinate_label(&DiaryCoordinate::Steady { iteration: 7.0 }),
        "iter 7"
    );
    assert_eq!(
        diary_coordinate_label(&DiaryCoordinate::Transient {
            time: 12.5,
            step: 3.0
        }),
        "t = 12.5s · step 3"
    );
}

#[test]
fn timeline_collapses_to_the_first_events() {
    let d = decade_diary(8);
    assert_eq!(d.events.len(), 10);
    let s = diary_timeline_slice(&d.events, false, DIARY_COLLAPSED_COUNT);
    assert_eq!((s.visible.len(), s.hidden_count, s.total), (5, 5, 10));
    assert_eq!(s.visible[0].seq, 0);
    let s = diary_timeline_slice(&d.events, true, DIARY_COLLAPSED_COUNT);
    assert_eq!((s.visible.len(), s.hidden_count), (10, 0));
    let short = decade_diary(1);
    let s = diary_timeline_slice(&short.events, false, DIARY_COLLAPSED_COUNT);
    assert_eq!(s.hidden_count, 0);
    assert_eq!(diary_timeline_slice(&d.events, false, 0).collapsed_count, 1);
}

#[test]
fn outcome_text_and_tone() {
    assert_eq!(
        diary_outcome_text(DiaryOutcome::NotConverged),
        "NOT converged"
    );
    assert_eq!(
        diary_outcome_text(DiaryOutcome::UserTerminated),
        "user-terminated"
    );
    assert_eq!(
        diary_outcome_tone(DiaryOutcome::Converged),
        DiaryOutcomeTone::Ok
    );
    assert_eq!(
        diary_outcome_tone(DiaryOutcome::Running),
        DiaryOutcomeTone::Info
    );
    assert_eq!(
        diary_outcome_tone(DiaryOutcome::Cancelled),
        DiaryOutcomeTone::Muted
    );
    assert_eq!(
        diary_outcome_tone(DiaryOutcome::Error),
        DiaryOutcomeTone::Danger
    );
    for o in [
        DiaryOutcome::NotConverged,
        DiaryOutcome::Aborted,
        DiaryOutcome::StoppedShort,
    ] {
        assert_eq!(diary_outcome_tone(o), DiaryOutcomeTone::Warn);
    }
}

#[test]
fn severity_counts_meta_and_indicator_text() {
    let mut c = new("steady");
    feed(&mut c, &vec![5e-3; STALL_SAMPLE_THRESHOLD + 1]);
    let d = c.finalize_from_result(&steady(json!({ "converged": false })));
    let counts = diary_severity_counts(&d);
    assert_eq!(counts.warning, 2);
    let meta = diary_meta_text(&d);
    assert!(meta.starts_with("3 events · 2 warnings"), "{meta}");
    assert!(meta.ends_with("11 progress updates"), "{meta}");
    assert_eq!(diary_indicator_text(&d), "3 events · 2 warnings");
    let offline = build_diary_from_result(
        &diary_config("steady"),
        &steady(json!({})),
        DiaryExtras::default(),
    );
    assert!(!diary_meta_text(&offline).contains("progress update"));
    assert_eq!(diary_indicator_text(&decade_diary(1)), "3 events");
    assert!(diary_indicator(&d).digest.contains("NOT converged"));
}

#[test]
fn accounting_text_names_drops_and_folds() {
    assert_eq!(diary_accounting_text(&decade_diary(2)), None);
    let mut c = DiaryCollector::new(
        &diary_config("steady"),
        DiaryExtras {
            cap: Some(4),
            ..Default::default()
        },
    );
    feed(&mut c, &vec![5e-3; STALL_SAMPLE_THRESHOLD * 3]);
    let mut flood = Vec::new();
    for k in 0..6 {
        flood.push(1.0);
        flood.push(10f64.powi(-(k + 2)));
    }
    feed(&mut c, &flood);
    let d = c.finalize_from_result(&steady(json!({})));
    let t = diary_accounting_text(&d).unwrap();
    assert!(t.contains("dropped by the retention cap (4)"), "{t}");
    assert!(t.contains("folded into ×counts"), "{t}");
}

#[test]
fn export_payload_and_text_carry_run_context() {
    let d = decade_diary(2);
    let ctx = DiaryExportContext {
        run_id: Some("run-1".into()),
        run_name: Some("Baseline\nrun".into()),
    };
    let j = build_diary_json_export(&d, &ctx);
    let run = j.run.as_ref().unwrap();
    assert_eq!(run.name.as_deref(), Some("Baseline run"));
    assert_eq!(run.id.as_deref(), Some("run-1"));
    assert!(
        build_diary_json_export(&d, &DiaryExportContext::default())
            .run
            .is_none()
    );
    let t = build_diary_text_export(&d, &ctx);
    assert!(t.starts_with("run=Baseline run (run-1)\nconvergence diary v1"));
    assert_eq!(
        build_diary_text_export(&d, &DiaryExportContext::default()),
        diary_to_text(&d)
    );
}

#[test]
fn export_filenames_use_run_name_then_model_name() {
    let d = decade_diary(1);
    let hash8 = &d.provenance.config_hash[..8];
    let ctx = DiaryExportContext {
        run_id: None,
        run_name: Some("My run / 2".into()),
    };
    assert_eq!(
        diary_export_filename(&d, DiaryExportFormat::Json, &ctx),
        format!("My_run_2-diary-{hash8}.json")
    );
    assert_eq!(
        diary_export_filename(&d, DiaryExportFormat::Txt, &DiaryExportContext::default()),
        format!("Diary-diary-{hash8}.txt")
    );
}
