//! Orchestration of ONE manual run's convergence diary across the solver
//! callback lifecycle (port of `runDiarySession.ts`).
//!
//! Finalisation matrix (first-finalise-wins, enforced by the collector):
//!
//! | event | no cancel request | cancel requested |
//! | ----- | ----------------- | ---------------- |
//! | done | completed diary from the result | partial CANCELLED diary (a completion landing after cancel never fabricates a completed outcome) |
//! | error | partial ERROR diary | partial CANCELLED diary |
//! | rejection | `"Cancelled"` → cancelled, anything else → error | cancelled |
//!
//! Preflight validation / trust failures happen BEFORE a session exists, so they
//! never produce a diary.

use openflume_core::schema::NetworkConfig;

use super::convergence_diary::{DiaryCollector, DiaryExtras, RunDiary};
use super::solve::{ProgressPayload, SolveOutput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunDiaryFinalOutcome {
    Completed,
    Cancelled,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunDiaryFinalization {
    pub outcome: RunDiaryFinalOutcome,
    pub diary: RunDiary,
}

pub struct RunDiarySession {
    collector: DiaryCollector,
    cancel_requested: bool,
    finalized: Option<RunDiaryFinalization>,
}

impl RunDiarySession {
    pub fn new(config: &NetworkConfig, extras: DiaryExtras) -> Self {
        RunDiarySession {
            collector: DiaryCollector::new(config, extras),
            cancel_requested: false,
            finalized: None,
        }
    }

    pub fn cancel_requested(&self) -> bool {
        self.cancel_requested
    }

    /// Feed one progress payload (ignored after finalisation).
    pub fn on_progress(&mut self, p: &ProgressPayload) {
        self.collector.on_progress(p);
    }

    /// Set the cancel guard.
    pub fn request_cancel(&mut self) {
        self.cancel_requested = true;
    }

    /// First-finalise-wins: later calls return the original finalisation.
    fn finalize(
        &mut self,
        outcome: RunDiaryFinalOutcome,
        produce: impl FnOnce(&mut DiaryCollector) -> RunDiary,
    ) -> RunDiaryFinalization {
        if self.finalized.is_none() {
            let diary = produce(&mut self.collector);
            self.finalized = Some(RunDiaryFinalization { outcome, diary });
        }
        self.finalized.clone().expect("just set")
    }

    /// The solver returned.  The cancel guard wins over the delivered result.
    pub fn finalize_done(&mut self, result: &SolveOutput) -> RunDiaryFinalization {
        if self.cancel_requested {
            return self.finalize(RunDiaryFinalOutcome::Cancelled, |c| c.finalize_cancelled());
        }
        self.finalize(RunDiaryFinalOutcome::Completed, |c| {
            c.finalize_from_result(result)
        })
    }

    /// The solver reported an error.  The cancel guard wins over the error.
    pub fn finalize_error(&mut self, message: &str) -> RunDiaryFinalization {
        if self.cancel_requested {
            return self.finalize(RunDiaryFinalOutcome::Cancelled, |c| c.finalize_cancelled());
        }
        self.finalize(RunDiaryFinalOutcome::Error, |c| c.finalize_error(message))
    }

    /// The job ended without a result: `"Cancelled"` (or the cancel guard)
    /// finalises cancelled, anything else error.
    pub fn finalize_rejection(&mut self, message: &str) -> RunDiaryFinalization {
        if self.cancel_requested || message == "Cancelled" {
            return self.finalize(RunDiaryFinalOutcome::Cancelled, |c| c.finalize_cancelled());
        }
        self.finalize(RunDiaryFinalOutcome::Error, |c| c.finalize_error(message))
    }

    /// The finalised diary, or `None` when no finalise path has run yet.
    pub fn diary(&self) -> Option<&RunDiary> {
        self.finalized.as_ref().map(|f| &f.diary)
    }
}
