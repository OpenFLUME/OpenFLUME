//! Ports of `runHistory.test.ts`, the pure half of `runsFile.test.ts`,
//! `runDiarySession.test.ts`, `selectionInspect.test.ts` and
//! `analysisShell.test.tsx`.
mod common;

use std::sync::Arc;

use common::results::*;
use openflume_app::state::analysis_shell::*;
use openflume_app::state::convergence_diary::*;
use openflume_app::state::persistence::{KEY_RUNS, MemoryStorage, Storage};
use openflume_app::state::provenance::config_hash;
use openflume_app::state::run_diary_session::*;
use openflume_app::state::run_history::*;
use openflume_app::state::runs_file::*;
use openflume_app::state::selection::{MultiItem, Selection};
use openflume_app::state::selection_inspect::*;
use openflume_app::state::solve::{ProgressPayload, SolveOutput};
use openflume_core::schema::NetworkConfig;
use serde_json::json;

fn steady(p: f64) -> Arc<SolveOutput> {
    Arc::new(SolveOutput::Steady(Box::new(steady_result(json!({
        "nodes": {
            "in": { "pressure": p, "temperature": 300, "density": 1000 },
            "out": { "pressure": 1e5, "temperature": 300, "density": 1000 }
        }
    })))))
}
fn transient() -> Arc<SolveOutput> {
    Arc::new(SolveOutput::Transient(Box::new(transient_result(
        json!({ "times": [0, 5, 10] }),
    ))))
}
fn cfg(mode: &str) -> Arc<NetworkConfig> {
    Arc::new(diary_config(mode))
}

// ── runHistory ──────────────────────────────────────────────────────────

#[test]
fn make_run_record_snapshots_config_mode_hash_and_summary() {
    let r = make_run_record(3, cfg("steady"), steady(2e5), 1_700_000_000_000, None, None);
    assert_eq!(r.name, "Run 3");
    assert_eq!(r.mode, RunMode::Steady);
    assert!(r.converged);
    assert!(r.summary.contains("converged") && r.summary.contains("7 iter"));
    assert!(r.summary.contains("res 1.00e-9"));
    assert!(r.config_hash.len() == 16 && r.config_hash.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(r.id.starts_with("run-"));
    assert_eq!(r.id, "run-loyw3v28-3");
}

#[test]
fn summarize_result_distinguishes_modes() {
    assert!(summarize_result(&steady(1e5)).contains("iter"));
    assert!(summarize_result(&transient()).contains("3 steps"));
    let not = SolveOutput::Steady(Box::new(steady_result(json!({ "converged": false }))));
    assert!(summarize_result(&not).starts_with("NOT converged"));
}

#[test]
fn compatibility_rules() {
    let a = make_run_record(1, cfg("steady"), steady(2e5), 1, None, None);
    let b = make_run_record(2, cfg("steady"), steady(1.9e5), 2, None, None);
    assert!(check_run_compatibility(&a, &b).ok);
    let t = make_run_record(2, cfg("transient"), transient(), 3, None, None);
    let c = check_run_compatibility(&a, &t);
    assert!(!c.ok && c.reason.unwrap().contains("Mode"));
    assert!(!check_run_compatibility(&a, &a).ok);
    let other = Arc::new(SolveOutput::Steady(Box::new(steady_result(json!({
        "nodes": { "x": { "pressure": 1, "temperature": 1, "density": 1 } },
        "branches": { "z": { "mdot": 1, "velocity": 1, "dP": 1, "reynolds": 1 } }
    })))));
    let o = make_run_record(9, cfg("steady"), other, 4, None, None);
    assert!(!check_run_compatibility(&a, &o).ok);
}

#[test]
fn resample_series_interpolates_and_clamps() {
    let out = resample_series(&[0.0, 1.0, 2.0], &[0.0, 10.0, 20.0], &[0.5, 1.5, 3.0]);
    assert!((out[0] - 5.0).abs() < 1e-12 && (out[1] - 15.0).abs() < 1e-12);
    assert_eq!(out[2], 20.0);
    assert_eq!(
        resample_series(&[5.0], &[42.0], &[0.0, 5.0, 9.0]),
        [42.0, 42.0, 42.0]
    );
    assert_eq!(resample_series(&[], &[], &[1.0, 2.0]), [0.0, 0.0]);
    assert!(same_time_grid(&[0.0, 1.0], &[0.0, 1.0]));
    assert!(!same_time_grid(&[0.0, 1.0], &[0.0, 1.0000001]));
    assert!(!same_time_grid(&[0.0], &[0.0, 1.0]));
    assert_eq!(RUN_HISTORY_CAP, 10);
}

#[test]
fn records_carry_an_optional_diary_that_does_not_change_identity() {
    let c = cfg("steady");
    let diary = build_diary_from_result(&c, &steady(2e5), DiaryExtras::default());
    let with = make_run_record(
        1,
        c.clone(),
        steady(2e5),
        1_700_000_000_000,
        Some(diary.clone()),
        None,
    );
    assert_eq!(
        with.diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Converged
    );
    let legacy = make_run_record(2, c.clone(), steady(2e5), 1_700_000_000_000, None, None);
    assert!(legacy.diary.is_none());
    assert!(
        !serde_json::to_string(&legacy)
            .unwrap()
            .contains("\"diary\"")
    );
    let without = make_run_record(1, c.clone(), steady(2e5), 1_700_000_000_000, None, None);
    assert_eq!(
        (&with.id, &with.config_hash, &with.summary),
        (&without.id, &without.config_hash, &without.summary)
    );
    assert_eq!(with.diary.unwrap().provenance.config_hash, with.config_hash);
    assert!(
        check_run_compatibility(
            &legacy,
            &make_run_record(5, c, steady(1.9e5), 7, Some(diary), None)
        )
        .ok
    );
}

// ── runsFile ────────────────────────────────────────────────────────────

fn record(name: &str, seq: u64, p: f64) -> RunRecord {
    let mut c = diary_config("steady");
    c.meta.name = name.into();
    make_run_record(
        seq,
        Arc::new(c),
        steady(p),
        1_700_000_000_000 + seq as i64,
        None,
        None,
    )
}

#[test]
fn runs_file_is_named_after_the_model() {
    let mut c = diary_config("steady");
    c.meta.name = "My model".into();
    assert_eq!(runs_file_name(&c), "My_model.runs.json");
}

#[test]
fn runs_file_round_trips_and_is_recognisable() {
    let c = diary_config("steady");
    let runs = vec![record("A", 1, 2e5), record("B", 2, 1.9e5)];
    let text = serialize_runs_file(&c, &runs, None);
    assert!(is_runs_file_text(&text));
    let parsed = parse_runs_file(&text).unwrap();
    assert_eq!(parsed.format, "openflume.runs/1");
    assert_eq!(parsed.model_name, "Diary");
    assert_eq!(parsed.base_model_hash, config_hash(&c));
    assert_eq!(parsed.runs, runs);
    // the portable file carries no document token
    assert!(!text.contains("documentToken"));
    // the result is the bare TypeScript-shaped object
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["runs"][0]["result"]["iterations"], 7);
    assert_eq!(v["runs"][0]["variantId"], serde_json::Value::Null);
}

#[test]
fn transient_results_round_trip_through_a_runs_file() {
    let c = diary_config("transient");
    let r = make_run_record(1, Arc::new(c.clone()), transient(), 5, None, None);
    let text = serialize_runs_file(&c, std::slice::from_ref(&r), None);
    let back = parse_runs_file(&text).unwrap();
    assert_eq!(back.runs[0].mode, RunMode::Transient);
    assert_eq!(back.runs[0], r);
}

#[test]
fn other_files_are_rejected_with_messages() {
    assert!(!is_runs_file_text("{ \"nodes\": [] }"));
    assert!(!is_runs_file_text("not json"));
    assert_eq!(
        parse_runs_file("not json").unwrap_err().0,
        "Not valid JSON."
    );
    assert_eq!(
        parse_runs_file("[]").unwrap_err().0,
        "Expected a results object."
    );
    assert!(
        parse_runs_file("{\"format\":\"x\"}")
            .unwrap_err()
            .0
            .contains("Unrecognized results format")
    );
    assert_eq!(
        parse_runs_file("{\"format\":\"openflume.runs/1\"}")
            .unwrap_err()
            .0,
        "Missing the runs array."
    );
    assert_eq!(
        parse_runs_file("{\"format\":\"openflume.runs/1\",\"runs\":[{\"id\":1}]}")
            .unwrap_err()
            .0,
        "Run 1 is malformed."
    );
}

#[test]
fn the_mirror_only_reattaches_to_the_document_that_produced_it() {
    let storage = MemoryStorage::default();
    let c = diary_config("steady");
    let runs = vec![record("A", 1, 2e5)];
    save_runs_to_storage(&storage, &c, &runs, "doc-1");
    assert_eq!(load_runs_from_storage(&storage, &c, "doc-1"), runs);
    assert!(load_runs_from_storage(&storage, &c, "doc-2").is_empty());
}

#[test]
fn the_mirror_survives_a_model_edit_but_old_mirrors_fall_back_to_the_hash() {
    let storage = MemoryStorage::default();
    let c = diary_config("steady");
    let runs = vec![record("A", 1, 2e5)];
    save_runs_to_storage(&storage, &c, &runs, "doc-1");
    let mut edited = c.clone();
    edited.settings.tolerance = 1e-3;
    assert_eq!(load_runs_from_storage(&storage, &edited, "doc-1").len(), 1);
    // a mirror written before tokens existed: compare the base model hash
    let legacy = serialize_runs_file(&c, &runs, None);
    storage.set(KEY_RUNS, &legacy).unwrap();
    assert_eq!(load_runs_from_storage(&storage, &c, "anything").len(), 1);
    assert!(load_runs_from_storage(&storage, &edited, "anything").is_empty());
    clear_runs_storage(&storage);
    assert!(load_runs_from_storage(&storage, &c, "doc-1").is_empty());
}

#[test]
fn a_full_storage_drops_the_oldest_runs_and_retries() {
    use openflume_app::state::persistence::StorageError;
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Tight {
        limit: usize,
        inner: Rc<RefCell<Option<String>>>,
        tries: Rc<RefCell<usize>>,
    }
    impl Storage for Tight {
        fn get(&self, _: &str) -> Option<String> {
            self.inner.borrow().clone()
        }
        fn set(&self, _: &str, v: &str) -> Result<(), StorageError> {
            *self.tries.borrow_mut() += 1;
            if v.len() > self.limit {
                return Err(StorageError("quota".into()));
            }
            *self.inner.borrow_mut() = Some(v.to_string());
            Ok(())
        }
        fn remove(&self, _: &str) {
            *self.inner.borrow_mut() = None;
        }
    }
    let c = diary_config("steady");
    let runs = vec![
        record("A", 1, 2e5),
        record("B", 2, 2e5),
        record("C", 3, 2e5),
    ];
    let one = serialize_runs_file(&c, &runs[..1], Some("doc")).len();
    let tries = Rc::new(RefCell::new(0));
    let t = Tight {
        limit: one + 200,
        inner: Rc::default(),
        tries: tries.clone(),
    };
    save_runs_to_storage(&t, &c, &runs, "doc");
    assert!(*tries.borrow() >= 2);
    let kept = load_runs_from_storage(&t, &c, "doc");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].name, "Run 3");
    // never fits: gives up quietly
    let none = Tight {
        limit: 10,
        inner: Rc::default(),
        tries: Rc::default(),
    };
    save_runs_to_storage(&none, &c, &runs, "doc");
    assert!(none.get(KEY_RUNS).is_none());
}

// ── runDiarySession ─────────────────────────────────────────────────────

fn session(mode: &str) -> RunDiarySession {
    RunDiarySession::new(&diary_config(mode), DiaryExtras::default())
}
fn sp(i: usize, r: f64) -> ProgressPayload {
    ProgressPayload::Steady {
        iteration: i,
        residual: r,
    }
}
fn done() -> SolveOutput {
    (*steady(2e5)).clone()
}

#[test]
fn finalizes_a_completed_diary_from_progress_and_result() {
    let mut s = session("steady");
    s.on_progress(&sp(1, 1e-2));
    s.on_progress(&sp(2, 1e-4));
    assert!(s.diary().is_none());
    let f = s.finalize_done(&done());
    assert_eq!(f.outcome, RunDiaryFinalOutcome::Completed);
    assert_eq!(f.diary.summary.outcome, DiaryOutcome::Converged);
    assert_eq!(f.diary.summary.progress_updates, 2);
    assert!(s.diary().is_some());
}

#[test]
fn transient_progress_with_a_live_trajectory_is_accepted() {
    let mut s = session("transient");
    s.on_progress(&ProgressPayload::Transient {
        step: 5,
        total_steps: Some(10),
        time: 50.0,
        end_time: 100.0,
        dt: Some(1.0),
        partial: Some(Box::new(transient_result(json!({ "times": [0, 50] })))),
    });
    let f = s.finalize_done(&SolveOutput::Transient(Box::new(transient_result(json!(
        {}
    )))));
    assert_eq!(f.diary.summary.progress_updates, 1);
}

#[test]
fn completion_or_error_after_cancel_is_cancelled() {
    let mut s = session("steady");
    s.on_progress(&sp(1, 1e-2));
    s.request_cancel();
    assert!(s.cancel_requested());
    let f = s.finalize_done(&done());
    assert_eq!(f.outcome, RunDiaryFinalOutcome::Cancelled);
    assert_eq!(f.diary.summary.outcome, DiaryOutcome::Cancelled);
    assert_eq!(f.diary.summary.partial, Some(true));
    let mut e = session("steady");
    e.request_cancel();
    assert_eq!(
        e.finalize_error("boom").outcome,
        RunDiaryFinalOutcome::Cancelled
    );
}

#[test]
fn rejections_are_cancelled_when_named_so_or_after_the_guard_otherwise_error() {
    let mut a = session("steady");
    assert_eq!(
        a.finalize_rejection("Cancelled").outcome,
        RunDiaryFinalOutcome::Cancelled
    );
    let mut b = session("steady");
    b.request_cancel();
    assert_eq!(
        b.finalize_rejection("anything").outcome,
        RunDiaryFinalOutcome::Cancelled
    );
    let mut c = session("steady");
    let f = c.finalize_rejection("it broke");
    assert_eq!(f.outcome, RunDiaryFinalOutcome::Error);
    assert!(f.diary.summary.digest.contains("it broke"));
}

#[test]
fn cancel_with_zero_progress_and_error_after_progress() {
    let mut s = session("transient");
    s.request_cancel();
    let f = s.finalize_done(&done());
    assert_eq!(f.diary.summary.progress_updates, 0);
    assert_eq!(f.diary.summary.partial, Some(true));
    let mut e = session("steady");
    e.on_progress(&sp(1, 1e-2));
    let f = e.finalize_error("solver blew up\nat row 7");
    assert_eq!(f.outcome, RunDiaryFinalOutcome::Error);
    assert!(f.diary.summary.digest.contains("solver blew up at row 7"));
}

#[test]
fn first_finalise_wins_for_every_later_settle() {
    let mut s = session("steady");
    let first = s.finalize_done(&done());
    assert_eq!(s.finalize_rejection("late").diary, first.diary);
    assert_eq!(
        s.finalize_error("late").outcome,
        RunDiaryFinalOutcome::Completed
    );
    s.request_cancel();
    assert_eq!(
        s.finalize_done(&done()).outcome,
        RunDiaryFinalOutcome::Completed
    );
    let mut c = session("steady");
    c.request_cancel();
    let first = c.finalize_cancelled_for_test();
    assert_eq!(first, RunDiaryFinalOutcome::Cancelled);
    assert_eq!(
        c.finalize_done(&done()).outcome,
        RunDiaryFinalOutcome::Cancelled
    );
    assert_eq!(
        c.finalize_error("x").outcome,
        RunDiaryFinalOutcome::Cancelled
    );
}

trait CancelledForTest {
    fn finalize_cancelled_for_test(&mut self) -> RunDiaryFinalOutcome;
}
impl CancelledForTest for RunDiarySession {
    fn finalize_cancelled_for_test(&mut self) -> RunDiaryFinalOutcome {
        self.finalize_rejection("Cancelled").outcome
    }
}

// ── selectionInspect ────────────────────────────────────────────────────

#[test]
fn inspect_needs_a_converged_result_and_a_plottable_transient() {
    assert!(!has_inspectable_result(None));
    assert!(has_inspectable_result(Some(&done())));
    let bad = SolveOutput::Steady(Box::new(steady_result(json!({ "converged": false }))));
    assert!(!has_inspectable_result(Some(&bad)));
    assert!(has_inspectable_result(Some(&transient())));
    let one = SolveOutput::Transient(Box::new(transient_result(json!({
        "times": [0], "nodes": { "in": { "pressure": [1], "temperature": [1], "density": [1] } }, "branches": {}
    }))));
    assert!(!has_inspectable_result(Some(&one)));
}

#[test]
fn lists_every_available_property_of_the_selected_elements() {
    let c = diary_config("steady");
    let r = done();
    let node = channels_for_selection(&c, Some(&r), &Selection::Node("in".into()), &[]);
    assert_eq!(
        node.iter()
            .map(|d| d.channel.field.as_str())
            .collect::<Vec<_>>(),
        ["pressure", "temperature", "density"]
    );
    let multi = channels_for_selection(
        &c,
        Some(&r),
        &Selection::Multi(vec![
            MultiItem::Node("in".into()),
            MultiItem::Branch("b1".into()),
        ]),
        &[],
    );
    assert_eq!(multi.len(), 3 + 4);
    // no element selection: infer from the canvas selection
    let inferred = channels_for_selection(&c, Some(&r), &Selection::None, &["out".into()]);
    assert_eq!(inferred.len(), 3);
    assert!(channels_for_selection(&c, None, &Selection::Node("in".into()), &[]).is_empty());
}

/// The canvas selection holds node ids: a node and a branch may share an
/// id (separate namespaces), and selecting the node lists only its values.
#[test]
fn an_inferred_canvas_node_does_not_pull_in_a_same_id_branch() {
    let c = common::decode(json!({
        "meta": { "name": "Shared", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "b1", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [ { "id": "b1", "from": "in", "to": "b1",
            "component": { "type": "valve", "area": 1e-4, "cd": 0.6, "position": 0.5 } } ]
    }));
    let r = SolveOutput::Steady(Box::new(steady_result(json!({
        "nodes": { "b1": { "pressure": 1e5, "temperature": 300, "density": 1000 } }
    }))));
    let inferred = channels_for_selection(&c, Some(&r), &Selection::None, &["b1".into()]);
    assert_eq!(inferred.len(), 3, "{inferred:?}");
    assert!(
        inferred
            .iter()
            .all(|d| d.channel.entity == openflume_app::state::channels::ChannelEntity::Node)
    );
}

// ── analysisShell ───────────────────────────────────────────────────────

#[test]
fn run_strip_titles_and_outcomes() {
    assert_eq!(run_strip_title(None), "Latest run");
    assert_eq!(run_strip_title(Some("  ")), "Latest run");
    assert_eq!(run_strip_title(Some(" Run 4 ")), "Run 4");
    use RunStripOutcome::*;
    let all = [Converged, NotConverged, Running, Cancelled, Error];
    let text: Vec<_> = all.iter().map(|o| run_strip_outcome_text(*o)).collect();
    assert_eq!(
        text,
        [
            "converged",
            "NOT converged",
            "running",
            "cancelled",
            "error"
        ]
    );
    let tone: Vec<_> = all.iter().map(|o| run_strip_outcome_tone(*o)).collect();
    assert_eq!(
        tone,
        [
            RunStripTone::Ok,
            RunStripTone::Warn,
            RunStripTone::Info,
            RunStripTone::Muted,
            RunStripTone::Danger
        ]
    );
}

#[test]
fn run_strip_composes_a_status_sentence() {
    let v = run_strip_view(&RunStripState {
        run_name: Some("Run 2".into()),
        mode: Some("transient"),
        outcome: Some(RunStripOutcome::NotConverged),
        outcome_detail: Some("t = 42 s".into()),
        stale: true,
        partial: true,
        baseline_name: Some("Run 1".into()),
        run_count: 3,
        diary_event_count: Some(7),
        diary_warning_count: 2,
    });
    assert_eq!(
        v.status_text,
        "Showing Run 2 · transient · NOT converged (t = 42 s) · stale — rerun before design use · partial data · compared against baseline Run 1."
    );
    assert_eq!(v.baseline_text.as_deref(), Some("Baseline: Run 1"));
    assert_eq!(
        (
            v.runs_badge.as_deref(),
            v.diary_badge.as_deref(),
            v.diary_badge_warn
        ),
        (Some("3"), Some("7"), true)
    );
}

#[test]
fn run_strip_idle_state_has_no_badges_and_a_zero_event_diary_still_badges() {
    let v = run_strip_view(&RunStripState::default());
    assert_eq!(v.status_text, "Showing Latest run.");
    assert!(v.runs_badge.is_none() && v.diary_badge.is_none() && v.outcome_text.is_none());
    assert_eq!(v.outcome_tone, RunStripTone::Muted);
    let z = run_strip_view(&RunStripState {
        diary_event_count: Some(0),
        diary_warning_count: 1,
        ..Default::default()
    });
    assert_eq!(z.diary_badge.as_deref(), Some("0"));
    assert!(z.diary_badge_warn);
}
