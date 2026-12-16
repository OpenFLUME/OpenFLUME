//! Port of `runController.test.ts` (ownership of a manual run's result) plus the
//! cancel / error / progress paths and a real end-to-end run of the shipped
//! examples through the runner.
mod common;

use common::{cfg, store_with};
use openflume_app::state::convergence_diary::DiaryOutcome;
use openflume_app::state::run_controller::*;
use openflume_app::state::solve::{ProgressPayload, SolveOutput};
use openflume_app::state::solver_runner::*;
use openflume_app::state::store::{RunStatus, Store};
use openflume_core::schema::NetworkConfig;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

type Script = Rc<RefCell<ScriptedBackend>>;

fn scripted() -> (RunController, Script) {
    let script: Script = Rc::default();
    let runner = SolverRunner::new(Box::new(SharedScripted(script.clone())));
    (RunController::new(runner), script)
}

fn steady() -> SolveOutput {
    SolveOutput::Steady(Box::new(
        serde_json::from_value(json!({
            "converged": true, "iterations": 3, "residual": 1e-9,
            "nodes": {
                "A": { "pressure": 2e5, "temperature": 300, "density": 1000 },
                "B": { "pressure": 1e5, "temperature": 300, "density": 1000 }
            },
            "branches": { "b1": { "mdot": 0.5, "velocity": 1, "dP": 1e5, "reynolds": 9000 } }
        }))
        .unwrap(),
    ))
}

fn push(script: &Script, event: RunEvent) {
    let mut s = script.borrow_mut();
    let job = s.spawned.last().expect("a job was submitted").id;
    s.queue.push(JobEvent { job, event });
}

fn start_and_park(c: &mut RunController, store: &mut Store, script: &Script) -> NetworkConfig {
    assert_eq!(c.start(store), StartOutcome::Started);
    assert!(c.is_running());
    assert_eq!(store.results().run_status, RunStatus::Running);

    script.borrow().spawned.last().unwrap().config.clone()
}

fn finish(c: &mut RunController, store: &mut Store, script: &Script, result: SolveOutput) {
    push(script, RunEvent::Done(result));
    assert!(c.poll(store));
}

// ── ownership ───────────────────────────────────────────────────────────

#[test]
fn files_the_run_under_the_variant_active_at_start_after_a_mid_solve_switch() {
    let mut s = store_with(cfg("Owner"));
    let v = s.create_variant("Cold day");
    s.edit(|c| c.nodes[0].temperature = Some(openflume_core::schema::Param::Value(250.0)));
    let (mut c, script) = scripted();
    let run_cfg = start_and_park(&mut c, &mut s, &script);
    assert_eq!(
        run_cfg.nodes[0].temperature,
        Some(openflume_core::schema::Param::Value(250.0))
    );
    // The user switches back to Base while the solver is busy.
    s.set_active_variant(None);
    finish(&mut c, &mut s, &script, steady());
    let hist = &s.results().run_history;
    assert_eq!(hist.len(), 1);
    assert_eq!(hist[0].variant_id.as_deref(), Some(v.as_str()));
    assert_eq!(
        hist[0].config.nodes[0].temperature,
        Some(openflume_core::schema::Param::Value(250.0))
    );
    // Base is active, so V's result is not displayed against Base's network.
    assert!(s.results().result.is_none());
    assert!(s.results().selected_run_id.is_none());
    assert!(!c.is_running());
}

#[test]
fn displays_and_selects_the_run_when_its_variant_is_still_active() {
    let mut s = store_with(cfg("Owner"));
    let v = s.create_variant("V");
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    finish(&mut c, &mut s, &script, steady());
    let hist = &s.results().run_history;
    assert_eq!(hist[0].variant_id.as_deref(), Some(v.as_str()));
    assert_eq!(s.results().result.as_deref(), Some(&steady()));
    assert_eq!(
        s.results().selected_run_id.as_deref(),
        Some(hist[0].id.as_str())
    );
    assert_eq!(s.results().run_status, RunStatus::Done);
    // the run's diary is current
    assert_eq!(
        s.results().result_diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Converged
    );
    assert!(!s.result_stale());
}

#[test]
fn drops_a_completion_that_belongs_to_a_replaced_document() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    s.new_network();
    finish(&mut c, &mut s, &script, steady());
    assert!(s.results().run_history.is_empty());
    assert!(s.results().result.is_none());
}

#[test]
fn a_run_whose_variant_was_deleted_mid_solve_has_no_home() {
    let mut s = store_with(cfg("Owner"));
    let v = s.create_variant("Doomed");
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    s.delete_variant(&v);
    finish(&mut c, &mut s, &script, steady());
    assert!(s.results().run_history.is_empty());
}

#[test]
fn a_second_start_while_running_is_refused() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    assert_eq!(c.start(&mut s), StartOutcome::Refused);
    assert_eq!(script.borrow().spawned.len(), 1);
}

// ── preflight ───────────────────────────────────────────────────────────

#[test]
fn preflight_failures_set_errors_and_never_produce_a_diary_or_job() {
    // An unconnected boundary-less model fails validation.
    let mut s = Store::in_memory();
    let (mut c, script) = scripted();
    assert_eq!(c.start(&mut s), StartOutcome::Blocked);
    assert!(script.borrow().spawned.is_empty());
    assert_eq!(s.results().run_status, RunStatus::Error);
    assert!(!s.results().validation_errors.is_empty());
    assert!(s.results().result_diary.is_none());
    assert!(!c.is_running());
}

#[test]
fn a_failed_spawn_is_reported_as_an_error() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    script.borrow_mut().fail_spawn = Some("no threads".into());
    assert_eq!(c.start(&mut s), StartOutcome::Blocked);
    assert_eq!(
        s.results().validation_errors,
        ["could not start the solver: no threads"]
    );
    assert!(!c.is_running());
}

// ── progress, cancel, errors ────────────────────────────────────────────

#[test]
fn progress_updates_the_store_and_streams_the_live_trajectory() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    push(
        &script,
        RunEvent::Progress(ProgressPayload::Steady {
            iteration: 4,
            residual: 1e-3,
        }),
    );
    c.poll(&mut s);
    assert_eq!(
        s.results().run_progress,
        Some(ProgressPayload::Steady {
            iteration: 4,
            residual: 1e-3
        })
    );
    let partial = common::results::transient_result(json!({ "times": [0, 5] }));
    push(
        &script,
        RunEvent::Progress(ProgressPayload::Transient {
            step: 1,
            total_steps: Some(2),
            time: 5.0,
            end_time: 10.0,
            dt: Some(5.0),
            partial: Some(Box::new(partial)),
        }),
    );
    c.poll(&mut s);
    // the stored progress is the light form; the trajectory is the live result
    assert!(matches!(
        s.results().run_progress,
        Some(ProgressPayload::Transient { partial: None, .. })
    ));
    let Some(live) = s.results().live_result.as_deref() else {
        panic!("live result")
    };
    assert!(matches!(live, SolveOutput::Transient(t) if t.times == [0.0, 5.0]));
}

#[test]
fn cancel_keeps_the_partial_diary_and_never_files_a_record() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    push(
        &script,
        RunEvent::Progress(ProgressPayload::Steady {
            iteration: 1,
            residual: 1e-2,
        }),
    );
    c.poll(&mut s);
    c.cancel();
    assert_eq!(script.borrow().cancelled.len(), 1);
    push(&script, RunEvent::Cancelled);
    c.poll(&mut s);
    assert_eq!(s.results().run_status, RunStatus::Cancelled);
    assert!(s.results().run_history.is_empty() && s.results().result.is_none());
    let d = s.results().result_diary.as_ref().unwrap();
    assert_eq!(d.summary.outcome, DiaryOutcome::Cancelled);
    assert_eq!(d.summary.progress_updates, 1);
    assert!(!c.is_running());
    // a new run can start afterwards
    assert_eq!(c.start(&mut s), StartOutcome::Started);
}

#[test]
fn a_cooperative_cancel_that_returns_a_result_is_still_cancelled() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    c.cancel();
    finish(&mut c, &mut s, &script, steady());
    assert_eq!(s.results().run_status, RunStatus::Cancelled);
    assert!(s.results().run_history.is_empty());
    assert_eq!(
        s.results().result_diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Cancelled
    );
}

#[test]
fn a_cancelled_transient_keeps_its_partial_trajectory() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    c.cancel();
    let partial = SolveOutput::Transient(Box::new(common::results::transient_result(
        json!({ "times": [0, 3], "aborted": true, "converged": false }),
    )));
    finish(&mut c, &mut s, &script, partial);
    assert!(
        matches!(s.results().live_result.as_deref(), Some(SolveOutput::Transient(t)) if t.times == [0.0, 3.0])
    );
}

#[test]
fn a_solver_error_after_start_exposes_the_error_diary_and_message() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    push(&script, RunEvent::Error("singular matrix".into()));
    c.poll(&mut s);
    assert_eq!(s.results().run_status, RunStatus::Error);
    assert_eq!(s.results().validation_errors, ["singular matrix"]);
    let d = s.results().result_diary.as_ref().unwrap();
    assert_eq!(d.summary.outcome, DiaryOutcome::Error);
    assert!(s.results().run_history.is_empty());
}

#[test]
fn starting_a_run_clears_what_the_last_one_displayed() {
    let mut s = store_with(cfg("Owner"));
    let (mut c, script) = scripted();
    start_and_park(&mut c, &mut s, &script);
    finish(&mut c, &mut s, &script, steady());
    assert!(s.results().result.is_some());
    s.set_time_index(Some(3));
    c.start(&mut s);
    assert!(s.results().result.is_none() && s.results().result_diary.is_none());
    assert_eq!(s.results().time_index, None);
    assert_eq!(s.results().run_history.len(), 1); // history is untouched
}

// ── real end-to-end runs through the runner ─────────────────────────────

fn example(slug: &str) -> Store {
    store_with(
        openflume_app::state::examples::example_by_slug(slug)
            .unwrap()
            .load()
            .unwrap(),
    )
}

#[test]
fn tank_blowdown_runs_end_to_end_and_files_a_transient_record() {
    let mut s = example("tank-blowdown");
    let mut c = RunController::inline();
    assert_eq!(c.start(&mut s), StartOutcome::Started);
    assert!(!c.is_running());
    let r = s.results();
    assert_eq!(r.run_status, RunStatus::Done);
    let Some(SolveOutput::Transient(t)) = r.result.as_deref() else {
        panic!("transient result")
    };
    assert!(t.times.len() > 10);
    assert_eq!(r.run_history.len(), 1);
    let rec = &r.run_history[0];
    assert_eq!(rec.name, "Run 1");
    assert!(rec.summary.contains("steps"));
    let d = rec.diary.as_ref().unwrap();
    assert!(
        d.summary.progress_updates > 0,
        "the inline backend forwards every report"
    );
    assert!(
        d.events.iter().any(|e| e.kind
            == openflume_app::state::convergence_diary::DiaryEventKind::ProgressMilestone)
    );
    // the tank pressure falls monotonically over the blowdown
    let tank = t
        .nodes
        .values()
        .find(|n| n.pressure.first().copied().unwrap_or(0.0) > 1e5)
        .expect("a pressurised node");
    assert!(tank.pressure.first().unwrap() > tank.pressure.last().unwrap());
}

#[test]
fn a_steady_example_runs_and_its_run_is_not_stale_until_edited() {
    let mut s = example("three-pipe-junction");
    let mut c = RunController::inline();
    c.start(&mut s);
    let r = s.results();
    let Some(SolveOutput::Steady(res)) = r.result.as_deref() else {
        panic!("steady result")
    };
    assert!(res.converged);
    assert!(!s.result_stale());
    s.edit(|c| c.settings.tolerance = 1e-5);
    assert!(s.result_stale());
    // selecting the record judges staleness against its own snapshot hash
    let id = s.results().run_history[0].id.clone();
    s.select_run(Some(&id));
    assert!(s.result_stale());
}

#[test]
fn the_ring_buffer_is_per_variant_and_drops_the_oldest_with_its_baseline() {
    let mut s = example("three-pipe-junction");
    let mut c = RunController::inline();
    c.start(&mut s);
    let first = s.results().run_history[0].id.clone();
    let second_start = |s: &mut Store, c: &mut RunController| c.start(s);
    second_start(&mut s, &mut c);
    let latest = s.results().selected_run_id.clone().unwrap();
    s.set_baseline_run_id(Some(&first));
    assert_eq!(s.results().baseline_run_id.as_deref(), Some(first.as_str()));
    let _ = latest;
    for _ in 0..10 {
        c.start(&mut s);
    }
    assert_eq!(s.results().run_history.len(), 10);
    assert!(s.results().run_history.iter().all(|r| r.id != first));
    assert_eq!(s.results().baseline_run_id, None);
    assert_eq!(s.results().run_history.last().unwrap().name, "Run 12");
    // another variant has its own budget
    let v = s.create_variant("Other");
    c.start(&mut s);
    assert_eq!(s.results().run_history.len(), 11);
    assert_eq!(
        s.results()
            .run_history
            .last()
            .unwrap()
            .variant_id
            .as_deref(),
        Some(v.as_str())
    );
}

#[test]
fn run_history_discard_rename_delete_and_the_storage_mirror() {
    use openflume_app::state::persistence::{KEY_RUNS, MemoryStorage, Prefs, Storage};
    let storage = MemoryStorage::default();
    let base = openflume_app::state::examples::example_by_slug("sanity-orifice-hand-calc")
        .unwrap()
        .load()
        .unwrap();
    let mut s = Store::with_document(
        Box::new(storage.clone()),
        Prefs::default(),
        base.clone(),
        "tok".into(),
    );
    let mut c = RunController::inline();
    c.start(&mut s);
    c.start(&mut s);
    assert!(storage.get(KEY_RUNS).is_some());
    let (a, b) = (
        s.results().run_history[0].id.clone(),
        s.results().run_history[1].id.clone(),
    );
    s.rename_run(&a, "  Baseline case ");
    s.rename_run(&b, "   ");
    assert_eq!(s.results().run_history[0].name, "Baseline case");
    assert_eq!(s.results().run_history[1].name, "Run 2");
    // a reload with the same document token restores the history and selection
    let reloaded = Store::with_document(
        Box::new(storage.clone()),
        Prefs::default(),
        base.clone(),
        "tok".into(),
    );
    assert_eq!(reloaded.results().run_history.len(), 2);
    assert_eq!(reloaded.results().run_history[0].name, "Baseline case");
    assert!(reloaded.results().result.is_some());
    assert_eq!(reloaded.results().run_seq, 2);
    let other = Store::with_document(
        Box::new(storage.clone()),
        Prefs::default(),
        base,
        "other".into(),
    );
    assert!(other.results().run_history.is_empty());
    // deleting the selected run lands on the newest remaining
    s.delete_run(&b);
    assert_eq!(s.results().selected_run_id.as_deref(), Some(a.as_str()));
    assert!(s.results().result.is_some());
    // deleting the last one clears the mirror instead of writing an empty file
    s.delete_run(&a);
    assert!(storage.get(KEY_RUNS).is_none());
    assert!(s.results().result.is_none());
    c.start(&mut s);
    s.discard_runs();
    assert!(s.results().run_history.is_empty() && s.results().result.is_none());
    assert!(storage.get(KEY_RUNS).is_none());
    assert!(
        s.config().nodes.len() > 1,
        "discarding leaves the model alone"
    );
}

#[test]
fn loading_another_model_forgets_runs_and_plots() {
    let mut s = example("three-pipe-junction");
    let mut c = RunController::inline();
    c.start(&mut s);
    // the run created its view (the profile); add a custom one
    s.add_result_plot(openflume_app::state::channels::ResultMode::Steady);
    assert_eq!(s.results().plots.len(), 2);
    let other = openflume_app::state::examples::example_by_slug("tank-blowdown")
        .unwrap()
        .load()
        .unwrap();
    s.load_example(other);
    assert!(
        s.results().run_history.is_empty()
            && s.results().plots.is_empty()
            && s.results().result.is_none()
    );
    assert_eq!(s.results().run_status, RunStatus::Idle);
}

#[test]
fn switching_variants_clears_the_displayed_result_but_keeps_history() {
    let mut s = example("three-pipe-junction");
    let mut c = RunController::inline();
    c.start(&mut s);
    s.create_variant("V");
    assert!(s.results().result.is_none());
    assert!(s.results().selected_run_id.is_none());
    assert_eq!(s.results().run_history.len(), 1);
    s.set_active_variant(None);
    assert!(s.results().result.is_none());
    // selecting the Base run again shows it, not stale
    let id = s.results().run_history[0].id.clone();
    s.select_run(Some(&id));
    assert!(s.results().result.is_some());
    assert!(!s.result_stale());
}

#[test]
fn plots_are_added_removed_and_the_active_tab_falls_to_a_neighbour() {
    let mut s = Store::in_memory();
    use openflume_app::state::channels::ResultMode;
    let a = s.add_result_plot(ResultMode::Steady);
    let b = s.add_result_plot(ResultMode::Steady);
    let d = s.add_result_plot(ResultMode::Transient);
    assert_eq!(s.results().active_plot_id.as_deref(), Some(d.as_str()));
    s.set_active_result_plot(&b);
    s.remove_result_plot(&b);
    assert_eq!(s.results().active_plot_id.as_deref(), Some(d.as_str()));
    s.remove_result_plot(&d);
    assert_eq!(s.results().active_plot_id.as_deref(), Some(a.as_str()));
    s.set_active_result_plot("nope");
    assert_eq!(s.results().active_plot_id.as_deref(), Some(a.as_str()));
}

#[test]
fn importing_a_sidecar_dedupes_by_id_orders_by_time_and_continues_the_numbering() {
    use openflume_app::state::runs_file::{parse_runs_file, serialize_runs_file};
    let mut a = example("three-pipe-junction");
    let mut c = RunController::inline();
    c.start(&mut a);
    c.start(&mut a);
    let text = serialize_runs_file(a.base(), &a.results().run_history.clone(), None);
    let runs = parse_runs_file(&text).unwrap().runs;
    // a different session of the same model receives them
    let mut b = example("three-pipe-junction");
    assert_eq!(b.import_runs(runs.clone()), 2);
    assert_eq!(b.import_runs(runs), 0, "ids are deduplicated");
    let names: Vec<_> = b
        .results()
        .run_history
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(names, ["Run 1", "Run 2"]);
    assert_eq!(b.results().run_seq, 2);
    // the next run continues the numbering and the imported runs stay selectable
    c.start(&mut b);
    assert_eq!(b.results().run_history.last().unwrap().name, "Run 3");
    let id = b.results().run_history[0].id.clone();
    b.select_run(Some(&id));
    assert!(b.results().result.is_some());
}
