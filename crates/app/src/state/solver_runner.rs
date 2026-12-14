//! The job queue every solve goes through (`workerClient.ts` replaced).
//!
//! [`SolverRunner`] owns the rules that are independent of *where* a solve
//! executes: one job at a time, job ids so a late event of a finished job can
//! never be mistaken for the current one, and a uniform event vocabulary.  The
//! execution itself is a [`SolveBackend`]:
//!
//! | backend | where | cancel |
//! | ------- | ----- | ------ |
//! | `platform::solve_native::ThreadBackend` | a `std::thread` per job | cooperative: [`CancelToken`], checked by the solver once per Newton iteration; the aborted result comes back as `Done` |
//! | `platform::solve_web::WorkerBackend` | a dedicated Web Worker running this same crate's wasm | hard stop: the worker is terminated and respawned; the job ends with `Cancelled` |
//! | [`InlineBackend`] | the calling thread, to completion inside `spawn` | none (it has already finished); used by tests and the headless UI harness |
//!
//! The runner is deliberately generic over the job (a config and a mode): the
//! sweep phase queues its variant solves through the same type.
//!
//! [`CancelToken`]: openflume_core::solver::step::CancelToken

use openflume_core::schema::NetworkConfig;

use super::solve::{ProgressPayload, RunJob, RunMode, SolveOutput, execute_solve};

/// What a job reported.  Exactly one terminal event (`Done`, `Error` or
/// `Cancelled`) ends every job.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    Progress(ProgressPayload),
    /// The solver returned (possibly `aborted`: a cooperative cancel).
    Done(SolveOutput),
    /// The solver failed; the message is the solver's.
    Error(String),
    /// The job was stopped before it produced a result (hard cancel).
    Cancelled,
}

impl RunEvent {
    pub fn is_terminal(&self) -> bool {
        !matches!(self, RunEvent::Progress(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobEvent {
    pub job: u64,
    pub event: RunEvent,
}

/// Where a solve executes.
pub trait SolveBackend {
    /// Start `job`.  `Err` means it could not be started (no event follows).
    fn spawn(&mut self, job: RunJob) -> Result<(), String>;
    /// Events produced since the last call; never blocks.
    fn poll(&mut self) -> Vec<JobEvent>;
    /// Ask `job` to stop.  The job still ends with a terminal event.
    fn cancel(&mut self, job: u64);
    /// Get ready for a first job ahead of time (the web worker downloads and
    /// instantiates its own copy of the wasm).  Default: nothing to do.
    fn prewarm(&mut self) {}
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubmitError {
    #[error("a run is already in progress")]
    Busy,
    #[error("could not start the solver: {0}")]
    Spawn(String),
}

pub struct SolverRunner {
    backend: Box<dyn SolveBackend>,
    next_id: u64,
    active: Option<u64>,
}

impl SolverRunner {
    pub fn new(backend: Box<dyn SolveBackend>) -> Self {
        SolverRunner {
            backend,
            next_id: 1,
            active: None,
        }
    }

    /// A runner that solves synchronously inside `submit`.
    pub fn inline() -> Self {
        SolverRunner::new(Box::new(InlineBackend::default()))
    }

    /// See [`SolveBackend::prewarm`].
    pub fn prewarm(&mut self) {
        self.backend.prewarm();
    }

    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_job(&self) -> Option<u64> {
        self.active
    }

    /// Queue one solve.  At most one job runs at a time.
    pub fn submit(&mut self, config: NetworkConfig, mode: RunMode) -> Result<u64, SubmitError> {
        if self.active.is_some() {
            return Err(SubmitError::Busy);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.backend
            .spawn(RunJob { id, config, mode })
            .map_err(SubmitError::Spawn)?;
        self.active = Some(id);
        Ok(id)
    }

    /// Drain events.  Events of any job but the active one are dropped (a job
    /// the controller already gave up on), and the terminal event frees the
    /// runner.
    pub fn poll(&mut self) -> Vec<JobEvent> {
        let mut out = Vec::new();
        for ev in self.backend.poll() {
            if Some(ev.job) != self.active {
                continue;
            }
            if ev.event.is_terminal() {
                self.active = None;
            }
            out.push(ev);
        }
        out
    }

    /// Request the active job to stop (no-op when idle).  The job still ends
    /// with a terminal event, which frees the runner.
    pub fn cancel(&mut self) {
        if let Some(job) = self.active {
            self.backend.cancel(job);
        }
    }

    /// Stop the active job AND forget it at once: the runner is free
    /// immediately and any late event of the stopped job (a cooperative cancel
    /// returning a partial result, a worker's last words) is dropped by `poll`
    /// because its id is no longer the active one.  The sweep store cancels
    /// through this: a cancelled sweep must never be flipped back by a settle
    /// that lands afterwards.
    pub fn abandon(&mut self) {
        if let Some(job) = self.active.take() {
            self.backend.cancel(job);
        }
    }
}

/// Solves synchronously on the calling thread: every event is queued before
/// `spawn` returns.  Progress is not throttled so tests see every report.
#[derive(Default)]
pub struct InlineBackend {
    queue: Vec<JobEvent>,
}

impl SolveBackend for InlineBackend {
    fn spawn(&mut self, job: RunJob) -> Result<(), String> {
        let id = job.id;
        let mut events = Vec::new();
        let outcome = execute_solve(&job.config, job.mode, None, 0, &mut |p| {
            events.push(JobEvent {
                job: id,
                event: RunEvent::Progress(p),
            });
        });
        self.queue.append(&mut events);
        self.queue.push(JobEvent {
            job: id,
            event: match outcome {
                Ok(out) => RunEvent::Done(out),
                Err(e) => RunEvent::Error(e),
            },
        });
        Ok(())
    }

    fn poll(&mut self) -> Vec<JobEvent> {
        std::mem::take(&mut self.queue)
    }

    fn cancel(&mut self, _job: u64) {}
}

/// A backend whose events are scripted by the test: nothing runs, the test
/// pushes events and the runner sees them on `poll`.
#[derive(Default)]
pub struct ScriptedBackend {
    pub spawned: Vec<RunJob>,
    pub cancelled: Vec<u64>,
    pub queue: Vec<JobEvent>,
    pub fail_spawn: Option<String>,
}

impl SolveBackend for ScriptedBackend {
    fn spawn(&mut self, job: RunJob) -> Result<(), String> {
        if let Some(e) = &self.fail_spawn {
            return Err(e.clone());
        }
        self.spawned.push(job);
        Ok(())
    }

    fn poll(&mut self) -> Vec<JobEvent> {
        std::mem::take(&mut self.queue)
    }

    fn cancel(&mut self, job: u64) {
        self.cancelled.push(job);
    }
}

/// Shared handle so a test can drive a [`ScriptedBackend`] that the runner
/// owns.
pub struct SharedScripted(pub std::rc::Rc<std::cell::RefCell<ScriptedBackend>>);

impl SolveBackend for SharedScripted {
    fn spawn(&mut self, job: RunJob) -> Result<(), String> {
        self.0.borrow_mut().spawn(job)
    }
    fn poll(&mut self) -> Vec<JobEvent> {
        self.0.borrow_mut().poll()
    }
    fn cancel(&mut self, job: u64) {
        self.0.borrow_mut().cancel(job)
    }
}
