//! Generic sequential solve queue (port of `sweep/runner.ts`).
//!
//! [`SolveQueue`] executes an ordered list of immutable solve units through the
//! shared [`SolverRunner`], strictly one at a time: the next unit is submitted
//! only after the previous unit's terminal event has been consumed.  Where the
//! TypeScript awaited each run's promise, this is an explicit state machine the
//! frame loop advances (`start_next` / `on_event`), so the same rules hold on
//! every backend: the synchronous test backend completes inside the call, a
//! thread or web worker completes some frames later.
//!
//! The queue is deliberately job-kind agnostic: a parameter sweep supplies its
//! units through [`sweep_solve_units`]; a future optimisation job can reuse the
//! same queue.  All job-state ownership stays with the caller.  A unit failure
//! is reported as [`QueueOutcome::Failed`] and the queue CONTINUES.

use std::collections::VecDeque;
use std::sync::Arc;

use openflume_core::schema::{NetworkConfig, SolveMode};

use super::types::SolveJob;
use super::variants::materialize_sweep_variants;
use crate::state::solve::{ProgressPayload, SolveOutput};
use crate::state::solver_runner::{JobEvent, RunEvent, SolverRunner};

/// One unit of sequential solve work: an immutable config and its identity.
#[derive(Debug, Clone)]
pub struct SolveUnit {
    /// 0-based variant index within the owning job.
    pub index: usize,
    pub config: Arc<NetworkConfig>,
    /// FNV-1a/64 hash of `config`, matching the job's variant record.
    pub config_hash: String,
}

/// What a unit's events resolved to.
#[derive(Debug, Clone, PartialEq)]
pub enum QueueOutcome {
    Progress {
        index: usize,
        payload: ProgressPayload,
    },
    Done {
        index: usize,
        result: SolveOutput,
    },
    Failed {
        index: usize,
        message: String,
    },
}

/// Result of trying to start the next unit.
#[derive(Debug, Clone)]
pub enum QueueStart {
    /// The unit is now in flight.
    Started(SolveUnit),
    /// The runner refused the unit (could not spawn): it counts as a failure.
    Failed(SolveUnit, String),
    /// Nothing to start: the queue is empty, a unit is in flight, or the runner
    /// is busy.
    Idle,
}

struct InFlight {
    unit: SolveUnit,
    job: u64,
}

pub struct SolveQueue {
    pending: VecDeque<SolveUnit>,
    current: Option<InFlight>,
}

impl SolveQueue {
    pub fn new(units: Vec<SolveUnit>) -> Self {
        SolveQueue {
            pending: units.into(),
            current: None,
        }
    }

    /// Every unit has settled (none pending, none in flight).
    pub fn is_finished(&self) -> bool {
        self.pending.is_empty() && self.current.is_none()
    }

    pub fn in_flight(&self) -> Option<&SolveUnit> {
        self.current.as_ref().map(|c| &c.unit)
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Submit the next unit unless one is already in flight.
    pub fn start_next(&mut self, runner: &mut SolverRunner) -> QueueStart {
        if self.current.is_some() {
            return QueueStart::Idle;
        }
        let Some(unit) = self.pending.pop_front() else {
            return QueueStart::Idle;
        };
        let mode = unit_mode(&unit.config);
        match runner.submit((*unit.config).clone(), mode) {
            Ok(job) => {
                self.current = Some(InFlight {
                    unit: unit.clone(),
                    job,
                });
                QueueStart::Started(unit)
            }
            Err(e) => QueueStart::Failed(unit, e.to_string()),
        }
    }

    /// Fold one runner event into the queue.  An event of a job that is not the
    /// in-flight unit's is ignored; a terminal event settles the unit.
    pub fn on_event(&mut self, ev: JobEvent) -> Option<QueueOutcome> {
        let current = self.current.as_ref()?;
        if current.job != ev.job {
            return None;
        }
        let index = current.unit.index;
        match ev.event {
            RunEvent::Progress(payload) => Some(QueueOutcome::Progress { index, payload }),
            RunEvent::Done(result) => {
                self.current = None;
                Some(QueueOutcome::Done { index, result })
            }
            RunEvent::Error(message) => {
                self.current = None;
                Some(QueueOutcome::Failed { index, message })
            }
            // Nothing cancels an individual unit except the whole job (which
            // drops this queue), so an unexpected stop is a failure.
            RunEvent::Cancelled => {
                self.current = None;
                Some(QueueOutcome::Failed {
                    index,
                    message: "Cancelled".into(),
                })
            }
        }
    }
}

/// Solve mode declared by a unit's config.
fn unit_mode(config: &NetworkConfig) -> SolveMode {
    config.settings.mode
}

/// Deterministically re-materialise a sweep job's variant configs from its
/// frozen base snapshot and definition, and verify each config hash against the
/// creation-time variant record.  Fails when the hashes drift (they cannot unless
/// the materialisation pipeline changed under a live job: an integrity failure
/// worth refusing to solve over).
pub fn sweep_solve_units(job: &SolveJob) -> Result<Vec<SolveUnit>, String> {
    let variants =
        materialize_sweep_variants(&job.base_config, &job.sweep).map_err(|e| e.to_string())?;
    variants
        .into_iter()
        .map(|v| {
            match job.variants.get(v.index) {
                Some(record) if record.config_hash == v.config_hash && record.index == v.index => {}
                other => {
                    return Err(format!(
                        "Sweep job {}: variant {} hash drifted since creation ({} → {})",
                        job.id,
                        v.index,
                        other.map_or("missing", |r| r.config_hash.as_str()),
                        v.config_hash
                    ));
                }
            }
            Ok(SolveUnit {
                index: v.index,
                config: v.config,
                config_hash: v.config_hash,
            })
        })
        .collect()
}
