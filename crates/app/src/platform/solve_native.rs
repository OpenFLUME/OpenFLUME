//! Native solver backend: one `std::thread` per job.
//!
//! The job's config moves into the thread, the solve builds its own solver
//! context there, and events come back through an `mpsc` channel.  Cancellation
//! is cooperative (the shared `CancelToken` is polled by the solver once per
//! Newton iteration), so a cancelled transient returns its partial trajectory
//! instead of vanishing.  Every event wakes the UI (`wake`) so progress shows
//! without waiting for user input.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use openflume_core::solver::step::CancelToken;

use crate::state::solve::{PROGRESS_INTERVAL_MS, RunJob, execute_solve};
use crate::state::solver_runner::{JobEvent, RunEvent, SolveBackend};

use super::Waker;

/// The solver recurses deeply (Newton, nested closures); the default 2 MiB
/// thread stack is not enough for large networks.
const SOLVER_STACK_BYTES: usize = 64 * 1024 * 1024;

pub struct ThreadBackend {
    tx: Sender<JobEvent>,
    rx: Receiver<JobEvent>,
    tokens: HashMap<u64, CancelToken>,
    wake: Waker,
}

impl ThreadBackend {
    pub fn new(wake: Waker) -> Self {
        let (tx, rx) = channel();
        ThreadBackend {
            tx,
            rx,
            tokens: HashMap::new(),
            wake,
        }
    }
}

impl SolveBackend for ThreadBackend {
    fn spawn(&mut self, job: RunJob) -> Result<(), String> {
        let token = CancelToken::new();
        self.tokens.insert(job.id, token.clone());
        let tx = self.tx.clone();
        let wake = self.wake.clone();
        std::thread::Builder::new()
            .name(format!("openflume-solve-{}", job.id))
            .stack_size(SOLVER_STACK_BYTES)
            .spawn(move || {
                let id = job.id;
                let send = |event: RunEvent| {
                    let _ = tx.send(JobEvent { job: id, event });
                    wake();
                };
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    execute_solve(
                        &job.config,
                        job.mode,
                        Some(token),
                        PROGRESS_INTERVAL_MS,
                        &mut |p| send(RunEvent::Progress(p)),
                    )
                }));
                send(match outcome {
                    Ok(Ok(out)) => RunEvent::Done(out),
                    Ok(Err(e)) => RunEvent::Error(e),
                    Err(_) => RunEvent::Error("the solver stopped unexpectedly".into()),
                });
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn poll(&mut self) -> Vec<JobEvent> {
        let events: Vec<JobEvent> = self.rx.try_iter().collect();
        for e in &events {
            if e.event.is_terminal() {
                self.tokens.remove(&e.job);
            }
        }
        events
    }

    fn cancel(&mut self, job: u64) {
        if let Some(t) = self.tokens.get(&job) {
            t.cancel();
        }
    }
}
