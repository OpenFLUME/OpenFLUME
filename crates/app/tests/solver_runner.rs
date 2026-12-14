//! The runner abstraction (one job at a time, event filtering) with the
//! scripted fake, and the native thread backend with real solves: progress,
//! completion, cooperative cancel and a failing job.
mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::cfg;
use openflume_app::platform::solve_native::ThreadBackend;
use openflume_app::state::run_controller::{RunController, StartOutcome};
use openflume_app::state::solve::{ProgressPayload, SolveOutput, WorkerMessage, WorkerRequest};
use openflume_app::state::solver_runner::*;
use openflume_app::state::store::{RunStatus, Store};
use openflume_core::schema::SolveMode;
use serde_json::json;

fn scripted() -> (SolverRunner, Rc<RefCell<ScriptedBackend>>) {
    let b: Rc<RefCell<ScriptedBackend>> = Rc::default();
    (SolverRunner::new(Box::new(SharedScripted(b.clone()))), b)
}

#[test]
fn one_job_at_a_time_with_ids_and_terminal_events_freeing_the_runner() {
    let (mut r, b) = scripted();
    let j1 = r.submit(cfg("a"), SolveMode::Steady).unwrap();
    assert!(r.is_busy());
    assert_eq!(
        r.submit(cfg("b"), SolveMode::Steady),
        Err(SubmitError::Busy)
    );
    assert_eq!(r.active_job(), Some(j1));
    // events of an unknown job are ignored; progress keeps the job active
    b.borrow_mut().queue.push(JobEvent {
        job: 99,
        event: RunEvent::Cancelled,
    });
    b.borrow_mut().queue.push(JobEvent {
        job: j1,
        event: RunEvent::Progress(ProgressPayload::Steady {
            iteration: 1,
            residual: 1.0,
        }),
    });
    assert_eq!(r.poll().len(), 1);
    assert!(r.is_busy());
    b.borrow_mut().queue.push(JobEvent {
        job: j1,
        event: RunEvent::Error("x".into()),
    });
    assert_eq!(r.poll().len(), 1);
    assert!(!r.is_busy());
    let j2 = r.submit(cfg("c"), SolveMode::Steady).unwrap();
    assert!(j2 > j1);
    // a late event from the finished first job is dropped
    b.borrow_mut().queue.push(JobEvent {
        job: j1,
        event: RunEvent::Cancelled,
    });
    assert!(r.poll().is_empty());
    r.cancel();
    assert_eq!(b.borrow().cancelled, [j2]);
}

#[test]
fn cancel_when_idle_is_a_no_op() {
    let (mut r, b) = scripted();
    r.cancel();
    assert!(b.borrow().cancelled.is_empty());
}

#[test]
fn worker_messages_round_trip_as_json_including_nan_residuals() {
    let msg = WorkerMessage::Progress {
        payload: ProgressPayload::Steady {
            iteration: 3,
            residual: f64::NAN,
        },
    };
    let text = serde_json::to_string(&msg).unwrap();
    assert!(text.contains("\"residual\":null"));
    let back: WorkerMessage = serde_json::from_str(&text).unwrap();
    match back {
        WorkerMessage::Progress {
            payload:
                ProgressPayload::Steady {
                    iteration,
                    residual,
                },
        } => {
            assert_eq!(iteration, 3);
            assert!(residual.is_nan());
        }
        other => panic!("{other:?}"),
    }
    let req = serde_json::to_string(&WorkerRequest::Run {
        config: Box::new(cfg("w")),
        mode: SolveMode::Steady,
    })
    .unwrap();
    assert!(req.contains("\"type\":\"run\""));
    let WorkerRequest::Run { config, mode } = serde_json::from_str(&req).unwrap();
    assert_eq!((config.meta.name.as_str(), mode), ("w", SolveMode::Steady));
    // a done message carries the bare result object and keeps its mode
    let done = WorkerMessage::Done {
        result: SolveOutput::Transient(Box::new(common::results::transient_result(json!({})))),
    };
    let text = serde_json::to_string(&done).unwrap();
    let WorkerMessage::Done { result } = serde_json::from_str(&text).unwrap() else {
        panic!()
    };
    assert!(matches!(result, SolveOutput::Transient(_)));
    assert!(serde_json::from_str::<WorkerMessage>("{\"type\":\"nonsense\"}").is_err());
}

fn wait_for(runner: &mut SolverRunner, limit: Duration) -> Vec<JobEvent> {
    let start = Instant::now();
    let mut all = Vec::new();
    while start.elapsed() < limit {
        let evs = runner.poll();
        let done = evs.iter().any(|e| e.event.is_terminal());
        all.extend(evs);
        if done {
            return all;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the job did not finish within {limit:?}: {all:?}");
}

fn thread_runner() -> SolverRunner {
    SolverRunner::new(Box::new(ThreadBackend::new(Arc::new(|| {}))))
}

fn example(slug: &str) -> openflume_core::schema::NetworkConfig {
    openflume_app::state::examples::example_by_slug(slug)
        .unwrap()
        .load()
        .unwrap()
}

#[test]
fn a_thread_solves_a_steady_example_and_reports_done() {
    let mut r = thread_runner();
    let c = example("three-pipe-junction");
    let job = r.submit(c.clone(), c.settings.mode).unwrap();
    let evs = wait_for(&mut r, Duration::from_secs(60));
    assert!(evs.iter().all(|e| e.job == job));
    let Some(RunEvent::Done(SolveOutput::Steady(res))) = evs.last().map(|e| e.event.clone()) else {
        panic!("{evs:?}")
    };
    assert!(res.converged);
    assert!(!r.is_busy());
}

#[test]
fn a_thread_reports_solver_errors_as_events() {
    let mut r = thread_runner();
    // a transient without an end time is rejected by the solver itself
    let mut c = example("tank-blowdown");
    c.settings.end_time = None;
    r.submit(c, SolveMode::Transient).unwrap();
    let evs = wait_for(&mut r, Duration::from_secs(30));
    let Some(RunEvent::Error(m)) = evs.last().map(|e| e.event.clone()) else {
        panic!("{evs:?}")
    };
    assert!(m.contains("endTime"), "{m}");
}

#[test]
fn a_cooperative_cancel_returns_the_partial_trajectory_marked_aborted() {
    let mut r = thread_runner();
    // Long enough that the cancel lands mid-run: a fine-stepped blowdown.
    let mut c = example("tank-blowdown");
    c.settings.dt = Some(1e-4);
    c.settings.end_time = Some(60.0);
    let mode = c.settings.mode;
    r.submit(c, mode).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    r.cancel();
    let evs = wait_for(&mut r, Duration::from_secs(60));
    let Some(RunEvent::Done(out)) = evs.last().map(|e| e.event.clone()) else {
        panic!("{evs:?}")
    };
    assert!(out.aborted(), "a cancelled solve returns an aborted result");
    let SolveOutput::Transient(t) = out else {
        panic!()
    };
    assert!(t.times.len() > 1 && *t.times.last().unwrap() < 60.0);
}

#[test]
fn the_controller_over_a_thread_runs_cancels_and_reruns() {
    let mut store = Store::in_memory();
    let mut c = example("tank-blowdown");
    c.settings.dt = Some(1e-4);
    c.settings.end_time = Some(60.0);
    store.load_example(c);
    let mut ctrl = RunController::new(thread_runner());
    assert_eq!(ctrl.start(&mut store), StartOutcome::Started);
    assert!(ctrl.is_running());
    assert_eq!(ctrl.start(&mut store), StartOutcome::Refused);
    std::thread::sleep(Duration::from_millis(200));
    ctrl.poll(&mut store);
    ctrl.cancel();
    let start = Instant::now();
    while ctrl.is_running() && start.elapsed() < Duration::from_secs(60) {
        ctrl.poll(&mut store);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!ctrl.is_running());
    let r = store.results();
    assert_eq!(r.run_status, RunStatus::Cancelled);
    assert!(r.run_history.is_empty() && r.result.is_none());
    assert!(
        r.result_diary
            .as_ref()
            .is_some_and(|d| d.summary.partial == Some(true))
    );
    // the partial trajectory is kept for the banner
    assert!(
        matches!(r.live_result.as_deref(), Some(SolveOutput::Transient(t)) if t.times.len() > 1)
    );
    // a fresh short run on the same controller completes and files a record
    store.edit(|c| c.settings.end_time = Some(0.5));
    assert_eq!(ctrl.start(&mut store), StartOutcome::Started);
    let start = Instant::now();
    while ctrl.is_running() && start.elapsed() < Duration::from_secs(120) {
        ctrl.poll(&mut store);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(store.results().run_status, RunStatus::Done);
    assert_eq!(store.results().run_history.len(), 1);
}
