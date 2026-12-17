//! Port of `sweepStore.test.ts`: the lifecycle of the session-only sweep job store
//! and its sequential runner, through a scripted solver backend.
//!
//! The TypeScript tests injected a fake `SolverWorkerClient` whose runs settled
//! on a microtask, by hand, or late.  The Rust store is advanced by `poll`
//! instead of promises, and the same four behaviours are scripted on a
//! [`SolveBackend`]: `Resolve` / `Reject` settle at once (the frame loop sees
//! them on its next `poll`; `start_job` already polls once, so these run the
//! whole sweep inside it), `Manual` settles when the test says so, `LateResolve`
//! additionally ignores `cancel` so a late completion can be delivered AFTER it.
mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use common::sweep_fixtures::base_config;
use common::{ok, store_with};
use openflume_app::state::component_trust::PreflightResult;
use openflume_app::state::convergence_diary::{
    DIARY_VERSION, DiaryCoordinate, DiaryEventKind, DiaryOutcome, DiarySeverity,
};
use openflume_app::state::provenance::config_hash;
use openflume_app::state::run_controller::{RunController, StartOutcome};
use openflume_app::state::solve::{ProgressPayload, RunJob, SolveOutput};
use openflume_app::state::solver_runner::{JobEvent, RunEvent, SolveBackend, SolverRunner};
use openflume_app::state::store::{RunStatus, Store};
use openflume_app::state::sweep::{
    CreateOptions, RerunScope, SolveJob, SolveJobStatus, SweepDefinition, SweepJobResult,
    SweepProgress, SweepStore, SweepTarget, SweepValue,
};
use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

// ── scripted backend ───────────────────────────────────────────────────────

#[derive(Clone)]
enum Behavior {
    Resolve(SolveOutput),
    Reject(String),
    /// The test settles the run by hand.
    Manual,
    /// `cancel` does NOT settle: the test delivers a completion AFTER cancelling,
    /// to prove a late settle can never flip cancelled back to done.
    LateResolve,
}

#[derive(Default)]
struct FakeState {
    behaviors: Vec<Behavior>,
    spawned: Vec<RunJob>,
    cancelled: Vec<u64>,
    queue: Vec<JobEvent>,
    /// `spawn k` / `settled k` / `cancel k`, in the order they happened.
    log: Vec<String>,
    unsettled: usize,
    max_concurrent: usize,
}

type Fake = Rc<RefCell<FakeState>>;

struct FakeBackend(Fake);

impl SolveBackend for FakeBackend {
    fn spawn(&mut self, job: RunJob) -> Result<(), String> {
        let mut s = self.0.borrow_mut();
        let i = s.spawned.len();
        let behavior = s.behaviors[i.min(s.behaviors.len() - 1)].clone();
        s.log.push(format!("spawn {i}"));
        s.unsettled += 1;
        s.max_concurrent = s.max_concurrent.max(s.unsettled);
        let id = job.id;
        s.spawned.push(job);
        match behavior {
            Behavior::Resolve(out) => s.queue.push(JobEvent {
                job: id,
                event: RunEvent::Done(out),
            }),
            Behavior::Reject(m) => s.queue.push(JobEvent {
                job: id,
                event: RunEvent::Error(m),
            }),
            Behavior::Manual | Behavior::LateResolve => {}
        }
        Ok(())
    }

    fn poll(&mut self) -> Vec<JobEvent> {
        let mut s = self.0.borrow_mut();
        let events = std::mem::take(&mut s.queue);
        for e in &events {
            if e.event.is_terminal() {
                let i = s.spawned.iter().position(|j| j.id == e.job).unwrap();
                s.log.push(format!("settled {i}"));
                s.unsettled = s.unsettled.saturating_sub(1);
            }
        }
        events
    }

    fn cancel(&mut self, job: u64) {
        let mut s = self.0.borrow_mut();
        let i = s.spawned.iter().position(|j| j.id == job).unwrap();
        s.log.push(format!("cancel {i}"));
        s.cancelled.push(job);
        s.unsettled = s.unsettled.saturating_sub(1);
    }
}

/// Deliver an event for the `i`-th spawned solve.
fn push(fake: &Fake, i: usize, event: RunEvent) {
    let mut s = fake.borrow_mut();
    let job = s.spawned[i].id;
    s.queue.push(JobEvent { job, event });
}

fn feed_progress(fake: &Fake, i: usize, residuals: &[f64]) {
    for (k, r) in residuals.iter().enumerate() {
        push(
            fake,
            i,
            RunEvent::Progress(ProgressPayload::Steady {
                iteration: k + 1,
                residual: *r,
            }),
        );
    }
}

fn steady_at(p: f64) -> SolveOutput {
    SolveOutput::Steady(Box::new(
        serde_json::from_value(json!({
            "converged": true, "iterations": 5, "residual": 1e-9,
            "nodes": {
                "in": { "pressure": p, "temperature": 300, "density": 1000 },
                "out": { "pressure": 1e5, "temperature": 300, "density": 1000 }
            },
            "branches": { "b1": { "mdot": 0.5, "velocity": 1, "dP": 1000, "reynolds": 9000 } }
        }))
        .unwrap(),
    ))
}

fn resolve(p: f64) -> Behavior {
    Behavior::Resolve(steady_at(p))
}

fn sweep3() -> SweepDefinition {
    SweepDefinition::range(SweepTarget::branch("b1", "position"), 0.1, 0.9, 3.0)
}

fn sweep_n(count: f64) -> SweepDefinition {
    SweepDefinition::range(SweepTarget::branch("b1", "position"), 0.1, 0.9, count)
}

fn make_store() -> Store {
    store_with(base_config("SweepStore"))
}

struct Rig {
    sweep: SweepStore,
    fake: Fake,
    store: Store,
    runner: SolverRunner,
}

fn rig(behaviors: Vec<Behavior>) -> Rig {
    rig_with(behaviors, |s| s)
}

fn rig_with(behaviors: Vec<Behavior>, f: impl FnOnce(SweepStore) -> SweepStore) -> Rig {
    let fake: Fake = Rc::new(RefCell::new(FakeState {
        behaviors,
        ..Default::default()
    }));
    let runner = SolverRunner::new(Box::new(FakeBackend(fake.clone())));
    Rig {
        sweep: f(SweepStore::new()),
        fake,
        store: make_store(),
        runner,
    }
}

impl Rig {
    fn create(&mut self, id: &str, def: &SweepDefinition) -> SolveJob {
        self.sweep
            .create_job(
                &self.store,
                def,
                CreateOptions {
                    id: Some(id.into()),
                    now: Some(1000),
                },
            )
            .unwrap_or_else(|e| panic!("create {id}: {e}"))
    }

    fn start(&mut self, id: &str) -> Result<(), String> {
        self.sweep.start_job(&mut self.runner, id, &self.store)
    }

    fn job(&self, id: &str) -> &SolveJob {
        self.sweep
            .get_job(id)
            .unwrap_or_else(|| panic!("no job {id}"))
    }

    fn statuses(&self, id: &str) -> Vec<SolveJobStatus> {
        self.job(id).variants.iter().map(|v| v.status).collect()
    }
}

use SolveJobStatus::{Cancelled, Completed, Failed, Pending, Running};

fn json_of(c: &NetworkConfig) -> Value {
    serde_json::to_value(c).unwrap()
}

fn position_of(c: &NetworkConfig) -> Value {
    json_of(c)["branches"][0]["component"]["position"].clone()
}

// ── creation / immutable snapshots ─────────────────────────────────────────

#[test]
fn creates_a_pending_job_with_a_base_snapshot_and_materialized_variant_records() {
    let mut r = rig(vec![]);
    let job = r.create("j1", &sweep3());

    assert_eq!(job.status, Pending);
    assert_eq!(job.created_at, 1000);
    assert_eq!(
        job.progress,
        SweepProgress {
            completed: 0,
            total: 3
        }
    );
    assert_eq!(
        job.variants.iter().map(|v| v.status).collect::<Vec<_>>(),
        vec![Pending, Pending, Pending]
    );
    assert_eq!(
        job.variants
            .iter()
            .map(|v| v.value.clone())
            .collect::<Vec<_>>(),
        vec![
            SweepValue::Number(0.1),
            SweepValue::Number(0.5),
            SweepValue::Number(0.9)
        ]
    );

    // Immutable base snapshot and matching hash.
    assert_eq!(job.base_config_hash, config_hash(r.store.config()));
    // The document config itself is not mutated.
    assert_eq!(position_of(r.store.config()), json!(0.5));

    assert_eq!(r.sweep.jobs().len(), 1);
    assert_eq!(r.sweep.get_job("j1").unwrap().id, "j1");
}

#[test]
fn rejects_a_structurally_invalid_definition_and_stores_nothing() {
    let mut r = rig(vec![]);
    let e = r
        .sweep
        .create_job(
            &r.store,
            &sweep_n(0.0),
            CreateOptions {
                id: Some("bad".into()),
                now: None,
            },
        )
        .unwrap_err();
    assert!(e.to_string().contains("count"), "{e}");
    assert!(r.sweep.jobs().is_empty());
}

// ── sequential execution ───────────────────────────────────────────────────

#[test]
fn runs_variants_strictly_sequentially_with_one_solve_each() {
    let mut r = rig_with(vec![resolve(190e3), resolve(160e3), resolve(130e3)], |s| {
        s.with_clock(|| 1000)
    });
    r.create("j1", &sweep3());
    r.start("j1").unwrap();
    let job = r.job("j1").clone();

    assert_eq!(job.status, Completed);
    let fake = r.fake.borrow();
    assert_eq!(fake.spawned.len(), 3); // one solve per variant
    assert_eq!(fake.max_concurrent, 1);
    // Strictly ordered lifecycle: each variant starts only after the prior settled.
    assert_eq!(
        fake.log,
        vec![
            "spawn 0",
            "settled 0",
            "spawn 1",
            "settled 1",
            "spawn 2",
            "settled 2"
        ]
    );
    // Each solve received that variant's own config hash and mode.
    for (i, spawned) in fake.spawned.iter().enumerate() {
        assert_eq!(spawned.mode, openflume_core::schema::SolveMode::Steady);
        assert_eq!(config_hash(&spawned.config), job.variants[i].config_hash);
    }
    // Job-level rollup.
    assert_eq!(
        job.progress,
        SweepProgress {
            completed: 3,
            total: 3
        }
    );
    assert_eq!(
        job.result,
        Some(SweepJobResult {
            total: 3,
            completed: 3,
            failed: 0,
            converged: 3
        })
    );
    assert_eq!(job.summary.as_deref(), Some("3/3 completed · 3 converged"));
    // Deterministic injected clock.
    assert_eq!(job.started_at, Some(1000));
    assert_eq!(job.finished_at, Some(1000));
    assert_eq!(job.duration_ms, Some(0.0));
    for v in &job.variants {
        assert_eq!(v.status, Completed);
        assert!(v.summary.as_ref().unwrap().converged);
        assert!(v.result.is_some());
        assert_eq!(v.started_at, Some(1000));
        assert_eq!(v.duration_ms, Some(0.0));
    }
    // Store-level active pointers cleared.
    drop(fake);
    assert_eq!(r.sweep.active_job_id(), None);
    assert_eq!(r.sweep.active_variant_index(), None);
    assert!(!r.sweep.is_running());
}

#[test]
fn exposes_per_variant_progress_and_status_while_running() {
    let mut r = rig(vec![Behavior::Manual, resolve(150e3)]);
    r.create("j1", &sweep_n(2.0));
    r.start("j1").unwrap();

    assert_eq!(r.sweep.active_job_id(), Some("j1"));
    assert_eq!(r.sweep.active_variant_index(), Some(0));
    assert_eq!(r.statuses("j1"), vec![Running, Pending]);
    assert!(r.sweep.is_running());

    let progress = ProgressPayload::Steady {
        iteration: 3,
        residual: 1e-7,
    };
    push(&r.fake, 0, RunEvent::Progress(progress.clone()));
    assert!(r.sweep.poll(&mut r.runner));
    assert_eq!(r.sweep.active_progress(), Some(&progress));

    push(&r.fake, 0, RunEvent::Done(steady_at(180e3)));
    r.sweep.poll(&mut r.runner);
    assert_eq!(r.job("j1").status, Completed);
    assert_eq!(r.sweep.active_progress(), None);
    assert_eq!(
        r.job("j1").progress,
        SweepProgress {
            completed: 2,
            total: 2
        }
    );
}

#[test]
fn records_a_variant_failure_and_continues_with_later_variants() {
    let mut r = rig(vec![
        resolve(190e3),
        Behavior::Reject("solver exploded".into()),
        resolve(130e3),
    ]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();
    let job = r.job("j1");

    assert_eq!(job.status, Failed);
    assert_eq!(job.error.as_deref(), Some("1 of 3 variants failed"));
    assert_eq!(
        job.variants.iter().map(|v| v.status).collect::<Vec<_>>(),
        vec![Completed, Failed, Completed]
    );
    assert_eq!(job.variants[1].error.as_deref(), Some("solver exploded"));
    assert!(job.variants[1].result.is_none());
    assert_eq!(
        job.result,
        Some(SweepJobResult {
            total: 3,
            completed: 2,
            failed: 1,
            converged: 2
        })
    );
    assert_eq!(
        job.summary.as_deref(),
        Some("2/3 completed · 1 failed · 2 converged")
    );
    assert_eq!(
        job.progress,
        SweepProgress {
            completed: 2,
            total: 3
        }
    );
    assert_eq!(r.fake.borrow().spawned.len(), 3);
}

// ── convergence diaries ────────────────────────────────────────────────────

#[test]
fn completed_variants_get_a_live_progress_diary_tied_to_the_variant_config() {
    let mut r = rig(vec![Behavior::Manual, resolve(160e3), resolve(130e3)]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();
    // Live progress for variant 0: a residual-decade crossing is observable.
    feed_progress(&r.fake, 0, &[1e-2, 1e-5]);
    push(&r.fake, 0, RunEvent::Done(steady_at(190e3)));
    r.sweep.poll(&mut r.runner);

    let job = r.job("j1");
    assert_eq!(job.status, Completed);
    for v in &job.variants {
        let d = v.diary.as_ref().expect("a diary");
        assert_eq!(d.version, DIARY_VERSION);
        assert_eq!(d.summary.outcome, DiaryOutcome::Converged);
        assert_eq!(d.summary.partial, None);
        // Provenance matches the variant record's config hash label.
        assert_eq!(d.provenance.config_hash, v.config_hash);
        assert_eq!(d.events[0].kind, DiaryEventKind::RunStart);
        assert_eq!(d.events.last().unwrap().kind, DiaryEventKind::RunFinish);
    }
    // Variant 0 saw live progress (milestone consumed); auto-settled variants
    // 1 and 2 saw none: exact accounting, no invented progress.
    let [v0, v1, v2] = &job.variants[..] else {
        panic!()
    };
    let d0 = v0.diary.as_ref().unwrap();
    assert_eq!(d0.summary.progress_updates, 2);
    assert!(
        d0.events
            .iter()
            .any(|e| e.kind == DiaryEventKind::ResidualDecade)
    );
    assert_eq!(v1.diary.as_ref().unwrap().summary.progress_updates, 0);
    assert_eq!(v2.diary.as_ref().unwrap().summary.progress_updates, 0);
    assert!(
        !v1.diary
            .as_ref()
            .unwrap()
            .events
            .iter()
            .any(|e| e.kind == DiaryEventKind::FinalEvidenceOnly)
    );
}

#[test]
fn a_failed_variant_gets_a_partial_error_diary_carrying_the_sanitized_message() {
    let mut r = rig(vec![Behavior::Manual, resolve(160e3)]);
    r.create("j1", &sweep_n(2.0));
    r.start("j1").unwrap();
    feed_progress(&r.fake, 0, &[1e-2, 1e-3]);
    push(
        &r.fake,
        0,
        RunEvent::Error("solver exploded\nat row 7".into()),
    );
    r.sweep.poll(&mut r.runner);

    let job = r.job("j1");
    let v0 = &job.variants[0];
    assert_eq!(v0.status, Failed);
    let d = v0.diary.as_ref().unwrap();
    assert_eq!(d.summary.outcome, DiaryOutcome::Error);
    assert_eq!(d.summary.partial, Some(true));
    assert_eq!(d.summary.progress_updates, 2);
    let finish = d.events.last().unwrap();
    assert_eq!(finish.kind, DiaryEventKind::RunFinish);
    assert_eq!(finish.severity, DiarySeverity::Warning);
    assert!(finish.message.contains("solver exploded at row 7"));
    assert!(!finish.message.contains('\n'));
    // Evidence ends at the last progress coordinate.
    assert_eq!(finish.at, DiaryCoordinate::Steady { iteration: 2.0 });
    // Variant 1's own diary is the normal completed one (failure is isolated).
    assert_eq!(
        job.variants[1].diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Converged
    );
}

#[test]
fn cancel_mid_flight_the_running_variant_gets_a_partial_cancelled_diary_and_pending_ones_none() {
    let mut r = rig(vec![resolve(190e3), Behavior::Manual]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap(); // variant 0 completed, variant 1 in flight
    feed_progress(&r.fake, 1, &[1e-2, 1e-3, 1e-4]);
    r.sweep.poll(&mut r.runner);

    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();
    let job = r.job("j1");
    assert_eq!(
        job.variants.iter().map(|v| v.status).collect::<Vec<_>>(),
        vec![Completed, Cancelled, Cancelled]
    );

    // Completed variant keeps its result diary.
    assert_eq!(
        job.variants[0].diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Converged
    );
    // The in-flight variant's diary is partial-cancelled at the last progress.
    let d1 = job.variants[1].diary.as_ref().unwrap();
    assert_eq!(d1.summary.outcome, DiaryOutcome::Cancelled);
    assert_eq!(d1.summary.partial, Some(true));
    assert_eq!(d1.summary.progress_updates, 3);
    assert_eq!(
        d1.events.last().unwrap().at,
        DiaryCoordinate::Steady { iteration: 3.0 }
    );
    // Pending variant never started: no evidence, no diary.
    assert!(job.variants[2].diary.is_none());
    assert_eq!(job.status, Cancelled);
}

#[test]
fn late_callbacks_after_cancel_are_ignored_the_cancelled_diary_never_flips() {
    let mut r = rig(vec![Behavior::LateResolve]);
    r.create("j1", &sweep_n(1.0));
    r.start("j1").unwrap();
    feed_progress(&r.fake, 0, &[1e-2]);
    r.sweep.poll(&mut r.runner);
    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();

    let cancelled = r.job("j1").variants[0].diary.clone().unwrap();
    assert_eq!(cancelled.summary.outcome, DiaryOutcome::Cancelled);

    // Late progress AND a late completion from the misbehaving solver.
    push(
        &r.fake,
        0,
        RunEvent::Progress(ProgressPayload::Steady {
            iteration: 99,
            residual: 1e-12,
        }),
    );
    push(&r.fake, 0, RunEvent::Done(steady_at(190e3)));
    r.sweep.poll(&mut r.runner);

    let v = &r.job("j1").variants[0];
    assert_eq!(v.status, Cancelled);
    assert_eq!(v.diary.as_ref().unwrap(), &cancelled); // never touched
    assert_eq!(v.diary.as_ref().unwrap().summary.progress_updates, 1); // late progress not consumed
    assert_eq!(
        v.diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Cancelled
    );
}

#[test]
fn rerun_resets_diaries_for_reset_variants_and_retains_completed_ones() {
    let mut r = rig(vec![
        resolve(190e3),
        Behavior::Reject("boom".into()),
        resolve(130e3),
        resolve(160e3),
    ]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();

    let before = r.job("j1").clone();
    let retained0 = before.variants[0].diary.clone();
    let retained2 = before.variants[2].diary.clone();
    assert!(retained0.is_some() && retained2.is_some());
    assert_eq!(
        before.variants[1].diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Error
    );

    r.sweep.rerun_job("j1", RerunScope::Incomplete).unwrap();
    let reset = r.job("j1");
    assert_eq!(reset.variants[0].diary, retained0); // retained, untouched
    assert_eq!(reset.variants[2].diary, retained2);
    assert!(reset.variants[1].diary.is_none()); // cleared with the reset

    // Rerunning re-solves only the reset variant and attaches a FRESH diary.
    r.start("j1").unwrap();
    let done = r.job("j1");
    assert_eq!(done.variants[1].status, Completed);
    assert_eq!(
        done.variants[1].diary.as_ref().unwrap().summary.outcome,
        DiaryOutcome::Converged
    );
    assert_eq!(done.variants[0].diary, retained0); // still the original
}

#[test]
fn rerun_scope_all_clears_every_diary() {
    let mut r = rig(vec![resolve(190e3), resolve(160e3)]);
    r.create("j1", &sweep_n(2.0));
    r.start("j1").unwrap();
    assert!(r.job("j1").variants.iter().all(|v| v.diary.is_some()));

    r.sweep.rerun_job("j1", RerunScope::All).unwrap();
    assert!(r.job("j1").variants.iter().all(|v| v.diary.is_none()));
}

#[test]
fn promote_variant_threads_the_exact_variant_diary_into_the_run_record_and_current_diary() {
    let mut r = rig(vec![Behavior::Manual, resolve(160e3)]);
    r.create("j1", &sweep_n(2.0));
    r.start("j1").unwrap();
    feed_progress(&r.fake, 0, &[1e-2, 1e-6]);
    push(&r.fake, 0, RunEvent::Done(steady_at(190e3)));
    r.sweep.poll(&mut r.runner);

    let variant_diary = r.job("j1").variants[0].diary.clone().unwrap();
    assert_eq!(variant_diary.summary.progress_updates, 2);

    let record = r.sweep.promote_variant(&mut r.store, "j1", 0).unwrap();
    // The record carries the variant diary's exact content.
    assert_eq!(record.diary.as_deref(), Some(&variant_diary));
    // And it is the current displayed diary.
    assert_eq!(
        r.store.results().result_diary.as_deref(),
        Some(&variant_diary)
    );
    assert_eq!(
        r.store
            .results()
            .result_diary
            .as_ref()
            .unwrap()
            .summary
            .outcome,
        DiaryOutcome::Converged
    );
}

// ── cancellation ───────────────────────────────────────────────────────────

#[test]
fn cancels_during_a_variant_stops_the_solve_marks_active_and_pending_cancelled_retains_completed() {
    let mut r = rig(vec![resolve(190e3), Behavior::Manual]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap(); // variant 0 settled, variant 1 in flight (manual)
    assert_eq!(r.job("j1").variants[0].status, Completed);
    assert_eq!(r.sweep.active_variant_index(), Some(1));

    assert_eq!(r.sweep.cancel_job(&mut r.runner, "j1"), Ok(()));
    let job = r.job("j1");
    assert_eq!(job.status, Cancelled);
    assert_eq!(
        job.variants.iter().map(|v| v.status).collect::<Vec<_>>(),
        vec![Completed, Cancelled, Cancelled]
    );
    assert!(job.variants[0].result.is_some()); // completed results retained
    assert!(job.finished_at.is_some());
    // The active solve was stopped, exactly once.
    let fake = r.fake.borrow();
    let id1 = fake.spawned[1].id;
    assert_eq!(fake.cancelled, vec![id1]);
    drop(fake);
    assert_eq!(r.sweep.active_job_id(), None);
    // Late events change nothing.
    r.sweep.poll(&mut r.runner);
    assert_eq!(r.job("j1").status, Cancelled);
}

#[test]
fn cancels_between_variants_completed_kept_remaining_cancelled_and_no_further_solves() {
    let mut r = rig(vec![Behavior::Manual, resolve(160e3), resolve(130e3)]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();
    // Variant 0 lands completed — before variant 1 starts (`drain_events` is
    // `poll` without the "start the next variant" step).
    push(&r.fake, 0, RunEvent::Done(steady_at(190e3)));
    assert!(r.sweep.drain_events(&mut r.runner));
    assert_eq!(r.job("j1").variants[0].status, Completed);
    assert_eq!(r.job("j1").status, Running);
    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();

    let job = r.job("j1");
    assert_eq!(job.status, Cancelled);
    assert_eq!(
        job.variants.iter().map(|v| v.status).collect::<Vec<_>>(),
        vec![Completed, Cancelled, Cancelled]
    );
    assert!(job.variants[0].summary.is_some());
    assert_eq!(r.fake.borrow().spawned.len(), 1); // variant 1 never started
    // Nothing was in flight, so nothing needed stopping.
    assert!(r.fake.borrow().cancelled.is_empty());
}

#[test]
fn race_a_late_completion_after_cancel_can_never_flip_the_job_back_to_done() {
    let mut r = rig(vec![Behavior::LateResolve]);
    r.create("j1", &sweep_n(1.0));
    r.start("j1").unwrap();
    assert_eq!(r.job("j1").variants[0].status, Running);

    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();
    assert_eq!(r.job("j1").status, Cancelled);

    // The misbehaving solver resolves AFTER the cancel settled.
    push(&r.fake, 0, RunEvent::Done(steady_at(190e3)));
    r.sweep.poll(&mut r.runner);

    let job = r.job("j1");
    assert_eq!(job.status, Cancelled);
    assert_eq!(job.variants[0].status, Cancelled);
    assert!(job.variants[0].result.is_none());
}

#[test]
fn a_new_solve_after_a_cancel_is_not_confused_by_the_old_ones_late_events() {
    // The runner forgets an abandoned job at once, so a second sweep may start
    // immediately and the first job's last words are dropped by id.
    let mut r = rig(vec![Behavior::LateResolve, resolve(150e3)]);
    r.create("j1", &sweep_n(1.0));
    r.create("j2", &sweep_n(1.0));
    r.start("j1").unwrap();
    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();
    r.start("j2").unwrap(); // spawn 1, resolves itself
    push(&r.fake, 0, RunEvent::Done(steady_at(1.0))); // stale
    r.sweep.poll(&mut r.runner);
    assert_eq!(r.job("j2").status, Completed);
    assert_eq!(r.job("j1").status, Cancelled);
}

#[test]
fn cancel_is_an_error_for_jobs_that_are_not_running() {
    let mut r = rig(vec![]);
    r.create("j1", &sweep3());
    assert!(r.sweep.cancel_job(&mut r.runner, "j1").is_err());
    assert!(r.sweep.cancel_job(&mut r.runner, "ghost").is_err());
}

// ── rerun policy ───────────────────────────────────────────────────────────

#[test]
fn rerun_incomplete_keeps_completed_variants_and_resets_failed_and_cancelled() {
    let mut r = rig(vec![
        resolve(190e3),
        Behavior::Reject("boom".into()),
        resolve(130e3),
        resolve(160e3),
    ]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();

    assert_eq!(r.sweep.rerun_job("j1", RerunScope::default()), Ok(()));
    let job = r.job("j1");
    assert_eq!(job.status, Pending);
    assert_eq!(
        job.variants.iter().map(|v| v.status).collect::<Vec<_>>(),
        vec![Completed, Pending, Completed]
    );
    assert!(job.variants[0].result.is_some()); // retained
    assert!(job.variants[1].result.is_none()); // cleared
    assert!(job.variants[1].error.is_none());
    assert_eq!(
        job.progress,
        SweepProgress {
            completed: 2,
            total: 3
        }
    );
    assert_eq!(job.started_at, None);
    assert_eq!(job.finished_at, None);
    assert_eq!(job.result, None);
    assert_eq!(job.summary, None);

    // Rerun solves ONLY the reset variant, reusing the frozen config.
    r.start("j1").unwrap();
    let done = r.job("j1");
    let fake = r.fake.borrow();
    assert_eq!(fake.spawned.len(), 4); // exactly one new solve
    assert_eq!(
        config_hash(&fake.spawned[3].config),
        done.variants[1].config_hash
    );
    assert_eq!(done.status, Completed);
    assert_eq!(
        done.result,
        Some(SweepJobResult {
            total: 3,
            completed: 3,
            failed: 0,
            converged: 3
        })
    );
}

#[test]
fn rerun_scope_all_resets_every_variant() {
    let mut r = rig(vec![resolve(190e3), resolve(160e3), resolve(130e3)]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();

    assert_eq!(r.sweep.rerun_job("j1", RerunScope::All), Ok(()));
    let job = r.job("j1");
    assert_eq!(
        job.variants.iter().map(|v| v.status).collect::<Vec<_>>(),
        vec![Pending, Pending, Pending]
    );
    assert!(job.variants.iter().all(|v| v.result.is_none()));
    assert_eq!(
        job.progress,
        SweepProgress {
            completed: 0,
            total: 3
        }
    );

    r.start("j1").unwrap();
    assert_eq!(r.fake.borrow().spawned.len(), 6); // all three re-solved
}

#[test]
fn rerun_is_refused_while_the_job_is_running() {
    let mut r = rig(vec![Behavior::Manual]);
    r.create("j1", &sweep_n(1.0));
    r.start("j1").unwrap();
    assert!(r.sweep.rerun_job("j1", RerunScope::Incomplete).is_err());
    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();
}

// ── discard ────────────────────────────────────────────────────────────────

#[test]
fn discard_removes_a_pending_job_which_can_then_no_longer_start() {
    let mut r = rig(vec![]);
    r.create("j1", &sweep3());
    assert_eq!(r.sweep.discard_job("j1"), Ok(()));
    assert!(r.sweep.jobs().is_empty());
    assert!(r.sweep.get_job("j1").is_none());
    assert!(r.start("j1").is_err());
}

#[test]
fn discard_refuses_unknown_ids_and_running_jobs_and_allows_terminal_ones() {
    let mut r = rig(vec![Behavior::Manual]);
    r.create("j1", &sweep_n(1.0));
    assert!(r.sweep.discard_job("ghost").is_err());

    r.start("j1").unwrap();
    assert!(r.sweep.discard_job("j1").is_err());
    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();

    assert_eq!(r.sweep.discard_job("j1"), Ok(()));
    assert!(r.sweep.jobs().is_empty());
}

#[test]
fn discard_never_touches_the_document_store() {
    let mut r = rig(vec![resolve(190e3)]);
    let before = (
        r.store.config().clone(),
        r.store.model_text().to_string(),
        r.store.results().run_history.len(),
        r.store.dirty(),
    );
    r.create("j1", &sweep_n(1.0));
    r.start("j1").unwrap();
    r.sweep.discard_job("j1").unwrap();
    assert_eq!(
        (
            r.store.config().clone(),
            r.store.model_text().to_string(),
            r.store.results().run_history.len(),
            r.store.dirty()
        ),
        before
    );
}

// ── gates ──────────────────────────────────────────────────────────────────

#[test]
fn fails_the_job_and_spends_no_solver_when_the_run_preflight_refuses_the_base() {
    // Regression: sweeps once reached the solver without the trust / validation
    // gate a manual Run enforces, so an untrusted embedded component could be
    // executed by sweeping instead of running.
    let mut r = rig_with(vec![resolve(1.0)], |s| {
        s.with_prepare(|_, _| {
            PreflightResult::Errors(vec![
                "Run blocked: embedded component code is not trusted (x).".into(),
            ])
        })
    });
    r.create("j1", &sweep3());
    r.start("j1").unwrap();
    let job = r.job("j1");

    assert_eq!(job.status, Failed);
    assert!(job.error.as_deref().unwrap().contains("not trusted"));
    assert!(r.fake.borrow().spawned.is_empty());
    assert!(job.variants.iter().all(|v| v.status == Pending));
    assert_eq!(r.sweep.active_job_id(), None);
}

#[test]
fn passes_the_frozen_base_and_not_the_live_document_config_to_the_preflight() {
    let seen: Rc<RefCell<Vec<usize>>> = Rc::default();
    let seen2 = seen.clone();
    let mut r = rig_with(vec![resolve(1.0)], move |s| {
        s.with_prepare(move |config, _| {
            seen2
                .borrow_mut()
                .push(config as *const NetworkConfig as usize);
            PreflightResult::Ok(Box::new(config.clone()))
        })
    });
    let job = r.create("j1", &sweep3());
    r.store
        .edit(|c| c.nodes[0].pressure = Some(openflume_core::schema::Param::Value(123456.0)));
    r.start("j1").unwrap();
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0], Arc::as_ptr(&job.base_config) as usize);
    // …and the frozen base is not the edited document.
    assert_ne!(config_hash(&job.base_config), config_hash(r.store.config()));
}

#[test]
fn a_sweep_of_a_model_with_an_unembedded_user_component_fails_with_the_embed_hint() {
    // The shared preflight (`PreflightOptions::sweep()`): the variant configs are
    // hash-pinned, so a referenced library component is reported, not embedded.
    let mut v = json_of(&base_config("SweepStore"));
    v["branches"].as_array_mut().unwrap().push(json!({
        "id": "bu", "from": "in", "to": "out",
        "component": { "type": "userComponent", "component": "mine", "area": 1e-4 }
    }));
    let cfg: NetworkConfig = serde_json::from_value(v).unwrap();
    let mut r = rig(vec![resolve(1.0)]);
    r.store = store_with(cfg);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();
    let job = r.job("j1");
    assert_eq!(job.status, Failed);
    assert!(
        job.error
            .as_deref()
            .unwrap()
            .contains("is not embedded in the model"),
        "{:?}",
        job.error
    );
    assert!(job.error.as_deref().unwrap().contains("before sweeping"));
    assert!(r.fake.borrow().spawned.is_empty());
}

#[test]
fn refuses_to_start_while_a_manual_run_is_active() {
    let mut r = rig(vec![resolve(1.0)]);
    r.create("j1", &sweep3());

    r.store.set_run_status(RunStatus::Running);
    let refused = r.start("j1").unwrap_err();
    assert!(refused.to_lowercase().contains("manual run"), "{refused}");
    r.store.set_run_status(RunStatus::Idle);

    assert!(r.start("j1").is_ok());
}

#[test]
fn refuses_to_start_while_the_solver_is_busy_with_a_manual_job() {
    let mut r = rig(vec![Behavior::Manual]);
    r.create("j1", &sweep3());
    // A manual run occupies the shared runner (the store's run status is the
    // controller's business; the runner is the ground truth).
    r.runner
        .submit(base_config("x"), openflume_core::schema::SolveMode::Steady)
        .unwrap();
    assert!(r.start("j1").is_err());
}

#[test]
fn allows_only_one_active_sweep_job_and_rejects_starting_the_same_job_twice() {
    let mut r = rig(vec![Behavior::Manual, resolve(1.0)]);
    r.create("j1", &sweep3());
    r.create("j2", &sweep3());

    assert!(r.start("j1").is_ok());

    let again = r.start("j1").unwrap_err();
    assert!(again.contains("already running"), "{again}");

    let second = r.start("j2").unwrap_err();
    assert!(
        second.to_lowercase().contains("another sweep job"),
        "{second}"
    );
    assert!(r.sweep.is_running());

    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();
    assert!(!r.sweep.is_running());
    assert!(r.start("j2").is_ok());
}

#[test]
fn refuses_to_start_a_terminal_job_without_a_rerun() {
    let mut r = rig(vec![resolve(1.0)]);
    r.create("j1", &sweep_n(1.0));
    r.start("j1").unwrap();

    let second = r.start("j1").unwrap_err();
    assert!(second.contains("Rerun it first"), "{second}");
}

#[test]
fn a_running_sweep_holds_the_solver_against_a_manual_run() {
    let mut r = rig(vec![Behavior::Manual]);
    // The run controller owns the session's solver and lends it to the sweep.
    let runner = std::mem::replace(&mut r.runner, SolverRunner::inline());
    let mut manual = RunController::new(runner);
    r.create("j1", &sweep_n(1.0));

    r.sweep
        .start_job(manual.runner_mut(), "j1", &r.store)
        .unwrap();
    // The sweep holds the solver: the shell refuses Run while it is running,
    // and the controller refuses too (the solver is busy), with no state change.
    assert!(r.sweep.is_running());
    assert_eq!(manual.start(&mut r.store), StartOutcome::Refused);
    assert_eq!(r.store.results().run_status, RunStatus::Idle);

    // Cancelling the sweep releases the solver.
    r.sweep.cancel_job(manual.runner_mut(), "j1").unwrap();
    assert!(!r.sweep.is_running());
    assert_eq!(manual.start(&mut r.store), StartOutcome::Started);
}

// ── document isolation ─────────────────────────────────────────────────────

struct Snapshot {
    config: NetworkConfig,
    model_text: String,
    dirty: bool,
    undo: usize,
    redo: usize,
    has_result: bool,
    has_diary: bool,
    history: usize,
    selected_run: Option<String>,
}

fn snapshot(s: &Store) -> Snapshot {
    Snapshot {
        config: s.config().clone(),
        model_text: s.model_text().to_string(),
        dirty: s.dirty(),
        undo: s.undo_depth(),
        redo: s.redo_depth(),
        has_result: s.results().result.is_some(),
        has_diary: s.results().result_diary.is_some(),
        history: s.results().run_history.len(),
        selected_run: s.results().selected_run_id.clone(),
    }
}

fn assert_same(a: &Snapshot, b: &Snapshot) {
    assert_eq!(a.config, b.config);
    assert_eq!(a.model_text, b.model_text);
    assert_eq!(a.dirty, b.dirty);
    assert_eq!(a.undo, b.undo);
    assert_eq!(a.redo, b.redo);
    assert_eq!(a.has_result, b.has_result);
    assert_eq!(a.has_diary, b.has_diary); // diaries live on variants, not here
    assert_eq!(a.history, b.history);
    assert_eq!(a.selected_run, b.selected_run);
}

#[test]
fn a_completed_sweep_never_touches_the_document_model_text_history_or_results() {
    let mut r = rig(vec![resolve(190e3), resolve(160e3), resolve(130e3)]);
    let before = snapshot(&r.store);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();

    assert_same(&before, &snapshot(&r.store));
    // Variant configs were only READ by the collectors: the document config hash
    // is unchanged, and every variant carries a diary.
    let job = r.job("j1");
    assert!(job.variants.iter().all(|v| v.diary.is_some()));
    assert_eq!(config_hash(r.store.config()), job.base_config_hash);
    ok(&r.store);
}

#[test]
fn a_cancelled_sweep_never_touches_the_document_either() {
    let mut r = rig(vec![Behavior::Manual]);
    let before = snapshot(&r.store);
    r.create("j1", &sweep_n(1.0));
    r.start("j1").unwrap();
    r.sweep.cancel_job(&mut r.runner, "j1").unwrap();
    r.sweep.poll(&mut r.runner);
    assert_same(&before, &snapshot(&r.store));
    ok(&r.store);
}

// ── staleness ──────────────────────────────────────────────────────────────

#[test]
fn staleness_flips_when_the_document_is_edited_after_job_creation() {
    let mut r = rig(vec![]);
    r.create("j1", &sweep3());
    assert_eq!(r.sweep.is_stale("j1", &r.store), Some(false));
    r.store
        .edit(|c| c.nodes[0].pressure = Some(openflume_core::schema::Param::Value(150000.0)));
    assert_eq!(r.sweep.is_stale("j1", &r.store), Some(true));
    assert_eq!(r.sweep.is_stale("ghost", &r.store), None);
}

// ── promotion ──────────────────────────────────────────────────────────────

#[test]
fn promote_appends_and_selects_exactly_one_run_record_with_the_variant_snapshot() {
    let mut r = rig(vec![resolve(190e3), resolve(160e3), resolve(130e3)]);
    r.create("j1", &sweep3());
    r.start("j1").unwrap();

    let before_history = r.store.results().run_history.len();
    let before_config = r.store.config().clone();
    let before_base = r.store.base().clone();

    // Promote variant 0 (position 0.1 ≠ the live config's 0.5).
    let record = r.sweep.promote_variant(&mut r.store, "j1", 0).unwrap();

    // Exactly one record appended and selected.
    let s = &r.store;
    assert_eq!(s.results().run_history.len(), before_history + 1);
    assert_eq!(s.results().run_history.last().unwrap().id, record.id);
    assert_eq!(
        s.results().selected_run_id.as_deref(),
        Some(record.id.as_str())
    );
    // The record carries the variant's immutable config and result.
    assert_eq!(record.config_hash, r.job("j1").variants[0].config_hash);
    assert_eq!(position_of(&record.config), json!(0.1));
    assert_ne!(*record.config, before_config);
    match record.result.as_ref() {
        SolveOutput::Steady(res) => assert_eq!(res.nodes["in"].pressure, 190e3),
        _ => panic!("steady"),
    }
    assert_eq!(record.name, "Valve b1 · position = 0.1");
    assert!(Arc::ptr_eq(
        s.results().result.as_ref().unwrap(),
        &record.result
    ));
    assert!(Arc::ptr_eq(
        s.results().result_config.as_ref().unwrap(),
        &record.config
    ));

    // Promote graduates the point into a SAVED simulation variant: the swept
    // field becomes that variant's patch, the variant is activated, and the run
    // is filed under it.
    let variants = s.variants();
    assert_eq!(variants.len(), 1);
    assert_eq!(variants[0].name, "Valve b1 · position = 0.1");
    assert_eq!(
        serde_json::to_value(&variants[0].patch).unwrap(),
        json!({
            "branches": {
                "b1": { "component": { "type": "valve", "area": 0.0001, "cd": 0.6, "position": 0.1 } }
            }
        })
    );
    assert_eq!(s.active_variant(), Some(variants[0].id.as_str()));
    assert_eq!(record.variant_id.as_deref(), Some(variants[0].id.as_str()));

    // The variant reproduces the promoted run exactly, so it is NOT stale.
    assert!(!s.result_stale());
    // The base network is untouched — only the variant list grew — and the whole
    // thing is one undoable edit.
    assert_eq!(position_of(s.base()), json!(0.5));
    assert_eq!(position_of(&before_base), json!(0.5));
    assert_eq!(position_of(&before_config), json!(0.5));
    assert!(s.dirty());
    assert_eq!(s.undo_depth(), 1);
    ok(s);
}

#[test]
fn promote_refuses_variants_without_a_completed_result_and_unknown_jobs_and_variants() {
    let mut r = rig(vec![Behavior::Reject("nope".into())]);
    r.create("j1", &sweep_n(1.0));
    r.start("j1").unwrap();

    assert!(r.sweep.promote_variant(&mut r.store, "j1", 0).is_err());
    assert!(r.sweep.promote_variant(&mut r.store, "j1", 7).is_err());
    assert!(r.sweep.promote_variant(&mut r.store, "ghost", 0).is_err());
    assert!(r.store.results().run_history.is_empty());
}

// ── end to end on the real solver ──────────────────────────────────────────

#[test]
fn a_real_steady_sweep_runs_to_completion_on_the_synchronous_backend() {
    let mut store = make_store();
    let mut sweep = SweepStore::new();
    let mut runner = SolverRunner::inline();
    let job = sweep
        .create_job(&store, &sweep3(), CreateOptions::default())
        .unwrap();
    sweep.start_job(&mut runner, &job.id, &store).unwrap();
    let job = sweep.get_job(&job.id).unwrap();
    assert_eq!(job.status, Completed, "{:?}", job.error);
    // More valve opening passes more flow: the sweep is monotone.
    let flows: Vec<f64> = job
        .variants
        .iter()
        .map(|v| v.summary.as_ref().unwrap().peak_abs_mass_flow.unwrap())
        .collect();
    assert!(flows[0] < flows[1] && flows[1] < flows[2], "{flows:?}");
    assert!(
        job.variants
            .iter()
            .all(|v| v.summary.as_ref().unwrap().converged)
    );
    // Promote the last point and show it.
    let id = job.id.clone();
    let rec = sweep.promote_variant(&mut store, &id, 2).unwrap();
    assert_eq!(rec.name, "Valve b1 · position = 0.9");
    assert!(!store.result_stale());
}

// ── the Sweep tab's cache key ──────────────────────────────────────────────

#[test]
fn every_change_of_what_is_sweepable_bumps_the_store_revision() {
    // The Sweep tab caches its target list (and the live hash used for the stale
    // banner) per `(revision, active variant)`: a document change that kept the
    // revision would leave the picker offering fields that no longer exist.
    let mut s = make_store();
    let mut last = s.revision();
    let mut bumped = |s: &Store, what: &str| {
        assert_ne!(s.revision(), last, "{what} must change the revision");
        last = s.revision();
    };
    s.edit(|c| c.nodes[0].pressure = Some(openflume_core::schema::Param::Value(3e5)));
    bumped(&s, "an edit");
    s.undo();
    bumped(&s, "undo");
    s.redo();
    bumped(&s, "redo");
    let v = s.create_variant("v");
    bumped(&s, "creating a variant");
    s.set_active_variant(None);
    bumped(&s, "switching variant");
    let _ = v;
    s.load_example(
        openflume_app::state::examples::example_by_slug("tank-blowdown")
            .unwrap()
            .load()
            .unwrap(),
    );
    bumped(&s, "loading an example");
    s.new_network();
    bumped(&s, "a new network");
}

#[test]
fn is_a_no_op_result_for_jobs_that_are_not_running() {
    let mut r = rig(vec![]);
    r.create("j1", &sweep3());
    assert!(r.sweep.cancel_job(&mut r.runner, "j1").is_err());
    assert!(r.sweep.cancel_job(&mut r.runner, "ghost").is_err());
}
