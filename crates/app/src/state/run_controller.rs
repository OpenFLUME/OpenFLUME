//! Orchestration of manual solver runs (port of `runController.ts`), independent
//! of any surface: the toolbar button, the command palette and the shortcuts all
//! call [`RunController::start`] / [`cancel`](RunController::cancel), and the
//! frame loop calls [`poll`](RunController::poll).
//!
//! Behavioural contract (unchanged from the TypeScript):
//!
//! * One run at a time; a second start while one is in flight is refused.
//! * Preflight (`prepare_run_config`: trust, local-component embedding,
//!   validation) runs BEFORE a diary session exists, so preflight failures never
//!   produce a diary.
//! * **Ownership is captured at the same instant as the config snapshot.** The
//!   solve is asynchronous and nothing stops the user switching variants or
//!   loading another model meanwhile, so completion files the run under what it
//!   STARTED from: a result whose variant is no longer active is filed silently
//!   under its owner, and one whose document was replaced is dropped rather than
//!   written into the new document's history.
//! * Cancel finalises a partial CANCELLED diary and never fabricates a completed
//!   run record.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use openflume_core::schema::NetworkConfig;

use super::component_trust::{PreflightOptions, PreflightResult, prepare_run_config};
use super::convergence_diary::DiaryExtras;
use super::run_diary_session::{RunDiaryFinalOutcome, RunDiarySession};
use super::solve::{ProgressPayload, SolveOutput};
use super::solver_runner::{RunEvent, SolverRunner};
use super::store::{RunStatus, RunToFile, Store};

/// What a run was started from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOwner {
    pub variant_id: Option<String>,
    pub document_token: String,
}

struct ActiveRun {
    owner: RunOwner,
    cloned: Arc<NetworkConfig>,
    session: RunDiarySession,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartOutcome {
    Started,
    /// A run is already in flight (or another job owns the solver).
    Refused,
    /// Preflight failed; the errors are in the store.
    Blocked,
}

pub struct RunController {
    /// Shared with the sweep store: one solver, one job at a time.
    runner: Rc<RefCell<SolverRunner>>,
    active: Option<ActiveRun>,
    /// Raised by the sweep store while a sweep owns the solver (manual Run is
    /// refused even between two variants).
    lock: Option<Rc<Cell<bool>>>,
}

impl RunController {
    pub fn new(runner: SolverRunner) -> Self {
        RunController::with_shared(Rc::new(RefCell::new(runner)))
    }

    /// A controller over a runner another component (the sweep store) shares.
    pub fn with_shared(runner: Rc<RefCell<SolverRunner>>) -> Self {
        RunController {
            runner,
            active: None,
            lock: None,
        }
    }

    pub fn shared_runner(&self) -> Rc<RefCell<SolverRunner>> {
        self.runner.clone()
    }

    /// Refuse manual runs while `lock` is raised.
    pub fn set_lock(&mut self, lock: Rc<Cell<bool>>) {
        self.lock = Some(lock);
    }

    fn locked(&self) -> bool {
        self.lock.as_ref().is_some_and(|l| l.get())
    }

    /// A controller that solves synchronously inside `start` (tests, headless UI).
    pub fn inline() -> Self {
        RunController::new(SolverRunner::inline())
    }

    /// Warm the solver backend up before the first run (see
    /// [`super::solver_runner::SolveBackend::prewarm`]).
    pub fn prewarm(&self) {
        self.runner.borrow_mut().prewarm();
    }

    pub fn is_running(&self) -> bool {
        self.active.is_some()
    }

    /// Start a manual run of the active variant.  Refused while one is running.
    pub fn start(&mut self, store: &mut Store) -> StartOutcome {
        if self.active.is_some() || self.runner.borrow().is_busy() || self.locked() {
            return StartOutcome::Refused;
        }
        store.begin_run_state();
        // Ownership is captured together with the config snapshot.
        let owner = RunOwner {
            variant_id: store.active_variant().map(str::to_string),
            document_token: store.document_token().to_string(),
        };
        let snapshot = store.config().clone();
        let prepared = prepare_run_config(
            &snapshot,
            store.library(),
            store.storage(),
            &PreflightOptions::manual_run(),
        );
        let cloned = match prepared {
            PreflightResult::Ok(c) => Arc::new(*c),
            PreflightResult::Errors(errors) => {
                store.set_validation_errors(errors);
                store.set_run_status(RunStatus::Error);
                return StartOutcome::Blocked;
            }
        };
        store.set_run_status(RunStatus::Running);
        store.apply_default_color();
        // One diary collector per run, created only AFTER the validated config
        // snapshot exists.
        let session = RunDiarySession::new(&cloned, DiaryExtras::default());
        let mode = cloned.settings.mode;
        let submitted = self.runner.borrow_mut().submit((*cloned).clone(), mode);
        match submitted {
            Ok(_) => {
                self.active = Some(ActiveRun {
                    owner,
                    cloned,
                    session,
                });
                // A synchronous backend has already finished.
                self.poll(store);
                StartOutcome::Started
            }
            Err(e) => {
                store.set_validation_errors(vec![e.to_string()]);
                store.set_run_status(RunStatus::Error);
                StartOutcome::Blocked
            }
        }
    }

    /// Request the in-flight run to stop (no-op when idle).
    pub fn cancel(&mut self) {
        if let Some(a) = self.active.as_mut() {
            a.session.request_cancel();
        }
        self.runner.borrow_mut().cancel();
    }

    /// Drain solver events into the store.  Returns true when anything changed.
    pub fn poll(&mut self, store: &mut Store) -> bool {
        // Without a run of its own this controller must not drain the shared
        // runner: its events belong to the sweep.
        if self.active.is_none() {
            return false;
        }
        let events = self.runner.borrow_mut().poll();
        let changed = !events.is_empty();
        for ev in events {
            let Some(active) = self.active.as_mut() else {
                continue;
            };
            match ev.event {
                RunEvent::Progress(p) => {
                    active.session.on_progress(&p);
                    if let ProgressPayload::Transient {
                        partial: Some(part),
                        ..
                    } = &p
                    {
                        store.set_live_result(Some(Arc::new(SolveOutput::Transient(part.clone()))));
                    }
                    store.set_run_progress(Some(p.light()));
                }
                RunEvent::Done(result) => {
                    let active = self.active.take().expect("checked above");
                    finish_done(store, active, result);
                }
                RunEvent::Error(msg) => {
                    let mut active = self.active.take().expect("checked above");
                    let fin = active.session.finalize_error(&msg);
                    if fin.outcome == RunDiaryFinalOutcome::Cancelled {
                        store.set_run_status(RunStatus::Cancelled);
                        store.set_result_diary(Some(fin.diary));
                    } else {
                        // An error after execution began exposes the partial error
                        // diary alongside the error state (no run record).
                        store.set_result_diary(Some(fin.diary));
                        store.set_validation_errors(vec![msg]);
                        store.set_live_result(None);
                        store.set_run_status(RunStatus::Error);
                    }
                }
                RunEvent::Cancelled => {
                    let mut active = self.active.take().expect("checked above");
                    let fin = active.session.finalize_rejection("Cancelled");
                    store.set_run_status(RunStatus::Cancelled);
                    store.set_result_diary(Some(fin.diary));
                }
            }
        }
        changed
    }
}

fn finish_done(store: &mut Store, mut active: ActiveRun, result: SolveOutput) {
    let fin = active.session.finalize_done(&result);
    if fin.outcome == RunDiaryFinalOutcome::Cancelled {
        // The cancel guard was set: expose the partial cancelled diary with the
        // cancelled state, and the partial trajectory when the solver kept one;
        // never fabricate a completed record.
        if let SolveOutput::Transient(t) = &result
            && !t.times.is_empty()
        {
            store.set_live_result(Some(Arc::new(result.clone())));
        }
        store.set_run_status(RunStatus::Cancelled);
        store.set_result_diary(Some(fin.diary));
        return;
    }
    store.set_live_result(None);
    store.set_run_status(RunStatus::Done);
    if store.document_token() != active.owner.document_token {
        // The model this run belonged to was replaced mid-solve: its result has no
        // home in the new document.
        return;
    }
    let result = Arc::new(result);
    if store.active_variant() == active.owner.variant_id.as_deref() {
        store.set_result(Some(result.clone()));
        store.apply_default_color();
        store.apply_default_view();
    }
    // Ring-buffer the completed run under the variant it started from; this also
    // makes the run's diary the current one when that variant is still active.
    store.push_run_record(RunToFile {
        result,
        config: active.cloned,
        diary: Some(fin.diary),
        variant_id: active.owner.variant_id,
    });
}
