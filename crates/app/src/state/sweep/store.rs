//! The session-only sweep job store and its lifecycle (port of `sweep/store.ts`).
//!
//! The [`SweepStore`] holds the parameter-sweep jobs of this session and is
//! fully separate from the document [`Store`]:
//!
//! * the ONLY reads from the document store are the config snapshot taken at
//!   [`create_job`](SweepStore::create_job) (shared immutably, never mutated),
//!   the preflight inputs at start and the manual-run gate;
//! * no execution path touches the document, its text, undo, dirty flag,
//!   displayed result or run history.  The single exception is
//!   [`promote_variant`](SweepStore::promote_variant), the explicit user action
//!   that graduates a completed point into a saved simulation variant and files
//!   its run under it.
//! * nothing here is persisted; jobs live for the session.
//!
//! **Status vocabulary.**  Job and variant: `pending` → `running` →
//! `completed` | `failed` | `cancelled`.  A job whose run finished with at least
//! one failed variant is `failed` (the counts in `result` keep the nuance);
//! `completed` means every variant completed.
//!
//! **Execution** (see [`runner`](super::runner)): strictly sequential through the
//! shared [`SolverRunner`], so a sweep and a manual run can never overlap; a
//! variant failure is recorded and later variants still run.  Where the web app
//! chained promises, the store is advanced by [`poll`](SweepStore::poll) from
//! the frame loop (a synchronous backend completes inside the call).
//!
//! **Cancellation** ([`cancel_job`](SweepStore::cancel_job)) is synchronous: the
//! in-flight variant and every pending one become `cancelled`
//! (completed / failed ones keep their results), the job becomes `cancelled`, the
//! solver job is abandoned, and the generation guard (the runner forgets the job,
//! the store drops its queue) makes any late settle a no-op: a cancelled job can
//! never flip back to done.
//!
//! **Diaries.**  Each variant solve gets one `DiaryCollector`, created from its
//! immutable config when it starts, fed by the live progress stream and finalised
//! on done (result diary), failure (partial error diary) or mid-flight cancel
//! (partial cancelled diary).  A variant cancelled while still pending never
//! started and carries no diary.
//!
//! **Rerun** ([`rerun_job`](SweepStore::rerun_job)) is refused while the job runs.
//! Scope `Incomplete` resets failed / cancelled / pending variants (error,
//! summary, result, timing and diary cleared) and keeps completed ones with their
//! results AND diaries; `All` resets every variant.  The job returns to `pending`
//! and the frozen base snapshot is kept; execution re-materialises the variant
//! configs from it and hash-verifies them.
//!
//! **Gates.**  [`start_job`](SweepStore::start_job) refuses while a manual run is
//! active, while another sweep job is active, and unless the job is `pending`.
//! The run preflight (trust, un-embedded components, validation) applies to the
//! job's frozen base before any variant reaches the solver.  The lock cell
//! ([`lock`](SweepStore::lock)) is what makes manual Run refuse in the other
//! direction.
//!
//! **Staleness.**  [`is_stale`](SweepStore::is_stale) compares the job's frozen
//! base hash with the current document config hash: informational only.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::NetworkConfig;

use super::runner::{QueueOutcome, QueueStart, SolveQueue, sweep_solve_units};
use super::summary::summarize_variant;
use super::types::{
    SolveJob, SolveJobStatus, SweepDefinition, SweepJobResult, SweepProgress, SweepValue,
    SweepVariantRecord,
};
use super::variants::{SweepDefinitionError, create_sweep_job};
use crate::state::component_trust::{PreflightOptions, PreflightResult, prepare_run_config};
use crate::state::convergence_diary::{
    DiaryCollector, DiaryExtras, RunDiary, build_diary_from_result,
};
use crate::state::provenance::config_hash;
use crate::state::run_history::RunRecord;
use crate::state::solve::ProgressPayload;
use crate::state::solver_runner::SolverRunner;
use crate::state::store::{RunToFile, Store};

/// Preflight applied to the job's frozen base before any variant reaches the
/// solver: the same trust / validation gate as a manual run.  Injectable so the
/// failure path is testable.
pub type PrepareFn = Box<dyn Fn(&NetworkConfig, &Store) -> PreflightResult>;

/// Which variants a rerun resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RerunScope {
    /// Failed, cancelled and pending variants; completed ones are kept.
    #[default]
    Incomplete,
    /// Every variant.
    All,
}

#[derive(Debug, Clone, Default)]
pub struct CreateOptions {
    pub id: Option<String>,
    /// Epoch ms override (deterministic tests).
    pub now: Option<i64>,
}

/// The execution runtime of the running job (kept out of the render-visible
/// job data: not displayable state).
struct ActiveRun {
    job_id: String,
    queue: SolveQueue,
    /// The live diary collector of the in-flight variant.
    collector: Option<(usize, DiaryCollector)>,
    /// The in-flight variant's config (for the end-time hint of the summary).
    current_config: Option<Arc<NetworkConfig>>,
}

pub struct SweepStore {
    runner: Rc<RefCell<SolverRunner>>,
    jobs: Vec<SolveJob>,
    active: Option<ActiveRun>,
    active_variant_index: Option<usize>,
    active_progress: Option<ProgressPayload>,
    lock: Rc<Cell<bool>>,
    now: Box<dyn Fn() -> i64>,
    prepare: PrepareFn,
    job_counter: u64,
}

fn default_clock() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn default_prepare(config: &NetworkConfig, store: &Store) -> PreflightResult {
    prepare_run_config(
        config,
        store.library(),
        store.storage(),
        &PreflightOptions::sweep(),
    )
}

/// Compact base-36 rendering of the clock for job ids.
fn base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).expect("ascii")
}

struct Counts {
    completed: usize,
    failed: usize,
    converged: usize,
    total: usize,
}

fn counts(variants: &[SweepVariantRecord]) -> Counts {
    Counts {
        completed: variants
            .iter()
            .filter(|v| v.status == SolveJobStatus::Completed)
            .count(),
        failed: variants
            .iter()
            .filter(|v| v.status == SolveJobStatus::Failed)
            .count(),
        converged: variants
            .iter()
            .filter(|v| {
                v.status == SolveJobStatus::Completed
                    && v.summary.as_ref().is_some_and(|s| s.converged)
            })
            .count(),
        total: variants.len(),
    }
}

/// One-line job summary, e.g. "5/5 completed · 4 converged".
fn job_summary_line(variants: &[SweepVariantRecord]) -> String {
    let c = counts(variants);
    let mut parts = vec![format!("{}/{} completed", c.completed, c.total)];
    if c.failed > 0 {
        parts.push(format!("{} failed", c.failed));
    }
    parts.push(format!("{} converged", c.converged));
    parts.join(" · ")
}

fn duration_since(start: Option<i64>, end: i64) -> f64 {
    (end - start.unwrap_or(end)) as f64
}

impl SweepStore {
    pub fn new(runner: Rc<RefCell<SolverRunner>>) -> Self {
        SweepStore {
            runner,
            jobs: Vec::new(),
            active: None,
            active_variant_index: None,
            active_progress: None,
            lock: Rc::new(Cell::new(false)),
            now: Box::new(default_clock),
            prepare: Box::new(default_prepare),
            job_counter: 0,
        }
    }

    /// A store over its own synchronous runner (tests, headless UI).
    pub fn inline() -> Self {
        SweepStore::new(Rc::new(RefCell::new(SolverRunner::inline())))
    }

    /// Replace the clock (epoch ms) for deterministic tests.
    pub fn with_clock(mut self, now: impl Fn() -> i64 + 'static) -> Self {
        self.now = Box::new(now);
        self
    }

    /// Replace the preflight.
    pub fn with_prepare(
        mut self,
        prepare: impl Fn(&NetworkConfig, &Store) -> PreflightResult + 'static,
    ) -> Self {
        self.prepare = Box::new(prepare);
        self
    }

    /// Raised while a sweep owns the solver; hand it to the `RunController` so
    /// manual Run refuses in the other direction too.
    pub fn lock(&self) -> Rc<Cell<bool>> {
        self.lock.clone()
    }

    pub fn jobs(&self) -> &[SolveJob] {
        &self.jobs
    }

    pub fn get_job(&self, id: &str) -> Option<&SolveJob> {
        self.jobs.iter().find(|j| j.id == id)
    }

    /// True while any sweep job is running (blocks manual Run in the UI).
    pub fn is_running(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_job_id(&self) -> Option<&str> {
        self.active.as_ref().map(|a| a.job_id.as_str())
    }

    /// Variant index currently solving within the active job.
    pub fn active_variant_index(&self) -> Option<usize> {
        self.active_variant_index
    }

    /// Latest solver progress of the in-flight variant (the trajectory of a
    /// transient report is dropped: the live view of a sweep is the status line).
    pub fn active_progress(&self) -> Option<&ProgressPayload> {
        self.active_progress.as_ref()
    }

    /// Job-level baseline hash against the current document config; `None` for
    /// unknown jobs.
    pub fn is_stale(&self, id: &str, store: &Store) -> Option<bool> {
        self.get_job(id)
            .map(|j| j.base_config_hash != config_hash(store.config()))
    }

    fn patch_job(&mut self, id: &str, f: impl FnOnce(&mut SolveJob)) {
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
            f(j);
        }
    }

    fn patch_variant(&mut self, id: &str, index: usize, f: impl FnOnce(&mut SweepVariantRecord)) {
        self.patch_job(id, |j| {
            if let Some(v) = j.variants.iter_mut().find(|v| v.index == index) {
                f(v);
            }
        });
    }

    fn clear_active(&mut self) {
        self.active = None;
        self.active_variant_index = None;
        self.active_progress = None;
        self.lock.set(false);
    }

    /// Create a pending job from the CURRENT document config and a definition.
    /// Fails on structural problems (run `validate_sweep_definition` first for
    /// user-supplied input) and on a duplicate id.
    pub fn create_job(
        &mut self,
        store: &Store,
        definition: &SweepDefinition,
        opts: CreateOptions,
    ) -> Result<SolveJob, SweepDefinitionError> {
        let now = opts.now.unwrap_or_else(|| (self.now)());
        self.job_counter += 1;
        let id = opts
            .id
            .unwrap_or_else(|| format!("sweep-{}-{}", base36(now.max(0) as u64), self.job_counter));
        if self.get_job(&id).is_some() {
            return Err(SweepDefinitionError::new(vec![format!(
                "Duplicate sweep job id {id}"
            )]));
        }
        let job = create_sweep_job(&id, store.config(), definition, now)?;
        self.jobs.push(job.clone());
        Ok(job)
    }

    /// Begin sequential execution.  Returns promptly with the job `running` (a
    /// synchronous backend has already finished it); refusal is an `Err` with the
    /// reason.  A failed preflight is not a refusal: the job ends `failed` with
    /// the reasons and no solver is spent.
    pub fn start_job(&mut self, id: &str, store: &Store) -> Result<(), String> {
        let Some(job) = self.get_job(id) else {
            return Err(format!("Unknown sweep job {id}"));
        };
        match job.status {
            SolveJobStatus::Running => {
                return Err(format!("Sweep job {id} is already running"));
            }
            SolveJobStatus::Pending => {}
            other => {
                return Err(format!(
                    "Sweep job {id} is {} — call rerunJob first",
                    other.as_str()
                ));
            }
        }
        if self.active.is_some() {
            return Err("Another sweep job is already running".into());
        }
        if store.results().is_running() || self.runner.borrow().is_busy() {
            return Err("A manual run/preparation is active".into());
        }
        let base = job.base_config.clone();

        let started = (self.now)();
        self.patch_job(id, |j| {
            j.status = SolveJobStatus::Running;
            j.started_at = Some(started);
            j.finished_at = None;
            j.duration_ms = None;
            j.error = None;
        });
        self.lock.set(true);
        self.active_variant_index = None;
        self.active_progress = None;
        self.active = Some(ActiveRun {
            job_id: id.to_string(),
            queue: SolveQueue::new(Vec::new()),
            collector: None,
            current_config: None,
        });

        // Embedded user components run as trusted code in the solver, so a sweep
        // passes the same consent / validation preflight as a manual run.  The
        // variant configs are hash-pinned, so the gate is applied to the frozen
        // base without embedding anything into it.
        if let PreflightResult::Errors(errors) = (self.prepare)(&base, store) {
            self.fail_job(id, errors.join(" "));
            return Ok(());
        }
        let job = self.get_job(id).expect("exists").clone();
        let units = match sweep_solve_units(&job) {
            Ok(u) => u,
            Err(e) => {
                self.fail_job(id, e);
                return Ok(());
            }
        };
        // Only variants still pending run; completed results (kept by a rerun of
        // the incomplete ones) are reused, not re-solved.
        let pending = units
            .into_iter()
            .filter(|u| {
                job.variants
                    .iter()
                    .any(|v| v.index == u.index && v.status == SolveJobStatus::Pending)
            })
            .collect();
        if let Some(a) = self.active.as_mut() {
            a.queue = SolveQueue::new(pending);
        }
        self.advance();
        // A synchronous backend has already finished.
        self.poll();
        Ok(())
    }

    fn fail_job(&mut self, id: &str, message: String) {
        let finished = (self.now)();
        self.patch_job(id, |j| {
            j.status = SolveJobStatus::Failed;
            j.finished_at = Some(finished);
            j.duration_ms = Some(duration_since(j.started_at, finished));
            j.error = Some(message);
        });
        self.clear_active();
    }

    /// Terminal finalise for a queue that ran to completion (not cancelled).
    fn finalize_finished(&mut self, id: &str) {
        let finished = (self.now)();
        self.patch_job(id, |j| {
            let c = counts(&j.variants);
            j.status = if c.failed > 0 {
                SolveJobStatus::Failed
            } else {
                SolveJobStatus::Completed
            };
            j.finished_at = Some(finished);
            j.duration_ms = Some(duration_since(j.started_at, finished));
            j.error =
                (c.failed > 0).then(|| format!("{} of {} variants failed", c.failed, c.total));
            j.result = Some(SweepJobResult {
                total: c.total,
                completed: c.completed,
                failed: c.failed,
                converged: c.converged,
            });
            j.summary = Some(job_summary_line(&j.variants));
        });
        self.clear_active();
    }

    /// Start the next pending variant, or finalise the job when none is left.
    /// Returns whether anything happened.
    pub fn advance(&mut self) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        if active.queue.in_flight().is_some() {
            return false;
        }
        let job_id = active.job_id.clone();
        if active.queue.pending_count() == 0 {
            self.finalize_finished(&job_id);
            return true;
        }
        let start = {
            let mut runner = self.runner.borrow_mut();
            active.queue.start_next(&mut runner)
        };
        match start {
            QueueStart::Idle => false,
            QueueStart::Started(unit) => {
                self.begin_variant(&job_id, unit.index, unit.config);
                true
            }
            QueueStart::Failed(unit, message) => {
                self.begin_variant(&job_id, unit.index, unit.config);
                self.apply_outcome(
                    &job_id,
                    QueueOutcome::Failed {
                        index: unit.index,
                        message,
                    },
                );
                true
            }
        }
    }

    /// One diary collector per variant run, from the immutable variant config;
    /// fed by live progress until done / error / cancel finalises it.
    fn begin_variant(&mut self, job_id: &str, index: usize, config: Arc<NetworkConfig>) {
        if let Some(a) = self.active.as_mut() {
            a.collector = Some((index, DiaryCollector::new(&config, DiaryExtras::default())));
            a.current_config = Some(config);
        }
        let now = (self.now)();
        self.patch_variant(job_id, index, |v| {
            v.status = SolveJobStatus::Running;
            v.started_at = Some(now);
            v.diary = None;
        });
        self.active_variant_index = Some(index);
        self.active_progress = None;
    }

    fn apply_outcome(&mut self, job_id: &str, outcome: QueueOutcome) {
        match outcome {
            QueueOutcome::Progress { payload, index } => {
                if let Some((i, c)) = self.active.as_mut().and_then(|a| a.collector.as_mut())
                    && *i == index
                {
                    c.on_progress(&payload);
                }
                self.active_progress = Some(payload.light());
            }
            QueueOutcome::Done { index, result } => {
                let done_at = (self.now)();
                let (collector, config) = match self.active.as_mut() {
                    Some(a) => (a.collector.take(), a.current_config.take()),
                    None => (None, None),
                };
                let config = config.expect("a unit in flight has its config");
                // Finalise the live diary; fall back to a final-evidence diary if
                // the collector is somehow missing (never fabricated progress).
                let diary = match collector {
                    Some((_, mut c)) => c.finalize_from_result(&result),
                    None => build_diary_from_result(&config, &result, DiaryExtras::default()),
                };
                let end_time = (config.settings.mode
                    == openflume_core::schema::SolveMode::Transient)
                    .then_some(config.settings.end_time)
                    .flatten();
                let summary = summarize_variant(&result, end_time);
                let result = Arc::new(result);
                self.patch_variant(job_id, index, |v| {
                    v.status = SolveJobStatus::Completed;
                    v.result = Some(result);
                    v.diary = Some(diary);
                    v.summary = Some(summary);
                    v.duration_ms = v.started_at.map(|s| (done_at - s) as f64);
                    v.error = None;
                });
                self.patch_job(job_id, |j| {
                    j.progress = SweepProgress {
                        completed: counts(&j.variants).completed,
                        total: j.variants.len(),
                    };
                });
                self.active_progress = None;
            }
            QueueOutcome::Failed { index, message } => {
                let done_at = (self.now)();
                let collector = self.active.as_mut().and_then(|a| {
                    a.current_config = None;
                    a.collector.take()
                });
                let diary = collector.map(|(_, mut c)| c.finalize_error(&message));
                self.patch_variant(job_id, index, |v| {
                    v.status = SolveJobStatus::Failed;
                    v.error = Some(message);
                    v.result = None;
                    v.summary = None;
                    if let Some(d) = diary {
                        v.diary = Some(d);
                    }
                    v.duration_ms = v.started_at.map(|s| (done_at - s) as f64);
                });
                self.active_progress = None;
            }
        }
    }

    /// Fold the solver events that arrived into the active job.  Returns whether
    /// anything changed.  (`poll` is this plus starting the next variant; tests
    /// use the split to observe the instant between two variants.)
    pub fn drain_events(&mut self) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        let job_id = active.job_id.clone();
        let events = self.runner.borrow_mut().poll();
        let outcomes: Vec<QueueOutcome> = events
            .into_iter()
            .filter_map(|ev| active.queue.on_event(ev))
            .collect();
        let changed = !outcomes.is_empty();
        for o in outcomes {
            self.apply_outcome(&job_id, o);
        }
        changed
    }

    /// Advance the sweep: fold solver events, start the next variant, finalise
    /// the job.  Call every frame; a synchronous backend runs the whole sweep
    /// inside one call.  Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            let events = self.drain_events();
            let advanced = self.advance();
            changed |= events | advanced;
            if !events && !advanced {
                return changed;
            }
        }
    }

    /// Cancel a running job, synchronously.  `Err` for anything that is not
    /// running.
    pub fn cancel_job(&mut self, id: &str) -> Result<(), String> {
        let running = self
            .get_job(id)
            .is_some_and(|j| j.status == SolveJobStatus::Running);
        if !running {
            return Err(format!("Sweep job {id} is not running"));
        }
        // Dropping the active run invalidates every in-flight continuation BEFORE
        // the solver is touched, so no late settle can flip cancelled back.
        let mut active = self.active.take();
        let running_index = self
            .get_job(id)
            .and_then(|j| {
                j.variants
                    .iter()
                    .find(|v| v.status == SolveJobStatus::Running)
            })
            .map(|v| v.index);
        // The in-flight variant's live diary becomes a partial cancelled diary; a
        // pending variant never started and gets none.
        let cancelled_diary = running_index.and_then(|i| {
            active
                .as_mut()
                .and_then(|a| a.collector.take())
                .filter(|(ci, _)| *ci == i)
                .map(|(_, mut c)| c.finalize_cancelled())
        });
        let finished = (self.now)();
        self.patch_job(id, |j| {
            finalize_cancelled(j, finished, running_index.zip(cancelled_diary));
        });
        self.clear_active();
        self.runner.borrow_mut().abandon();
        Ok(())
    }

    /// Reset a terminal (or pending) job for another run.  Refused while running.
    pub fn rerun_job(&mut self, id: &str, scope: RerunScope) -> Result<(), String> {
        let Some(job) = self.get_job(id) else {
            return Err(format!("Unknown sweep job {id}"));
        };
        if job.status == SolveJobStatus::Running {
            return Err("Cancel the running job before rerunning".into());
        }
        self.patch_job(id, |j| {
            for v in &mut j.variants {
                if scope == RerunScope::Incomplete && v.status == SolveJobStatus::Completed {
                    continue;
                }
                *v = SweepVariantRecord::pending(
                    v.index,
                    v.value.clone(),
                    v.value_label.clone(),
                    v.config_hash.clone(),
                );
            }
            let c = counts(&j.variants);
            j.status = SolveJobStatus::Pending;
            j.started_at = None;
            j.finished_at = None;
            j.duration_ms = None;
            j.error = None;
            j.result = None;
            j.summary = None;
            j.progress = SweepProgress {
                completed: c.completed,
                total: c.total,
            };
        });
        Ok(())
    }

    /// Remove a job from the session list.  Refused while it runs (cancel first).
    pub fn discard_job(&mut self, id: &str) -> Result<(), String> {
        let Some(job) = self.get_job(id) else {
            return Err(format!("Unknown sweep job {id}"));
        };
        if job.status == SolveJobStatus::Running || self.active_job_id() == Some(id) {
            return Err("Cancel the running job before discarding it".into());
        }
        self.jobs.retain(|j| j.id != id);
        Ok(())
    }

    /// Graduate a completed variant into a first-class, SAVED simulation variant:
    /// the swept field becomes the variant's patch, the variant is activated, the
    /// run is filed under it (with the variant's own diary) and shown.  That is
    /// what lets a sweep result survive the session and be compared like any
    /// other variant.  This is the only bridge from the sweep store into the
    /// document store.
    pub fn promote_variant(
        &self,
        store: &mut Store,
        job_id: &str,
        index: usize,
    ) -> Result<RunRecord, String> {
        let Some(job) = self.get_job(job_id) else {
            return Err(format!("Unknown sweep job {job_id}"));
        };
        let Some(record) = job.variants.iter().find(|v| v.index == index) else {
            return Err(format!("Job {job_id} has no variant {index}"));
        };
        let (SolveJobStatus::Completed, Some(result)) = (record.status, record.result.clone())
        else {
            return Err(format!(
                "Variant {index} has no completed result to promote"
            ));
        };
        // Re-materialise the variant's immutable config from the frozen base; the
        // hash check against the creation-time record is part of the call.
        let unit = sweep_solve_units(job)?
            .into_iter()
            .find(|u| u.index == index)
            .ok_or_else(|| format!("Job {job_id} has no variant {index}"))?;
        let value_text = record
            .value_label
            .clone()
            .unwrap_or_else(|| match &record.value {
                SweepValue::Number(n) => js_number_to_string(*n),
                SweepValue::Option(id) => id.clone(),
            });
        let label = format!("{} = {value_text}", job.target_label);
        let variant_id = store.create_variant_from(&label, &unit.config);
        store.push_run_record(RunToFile {
            result,
            config: unit.config.clone(),
            diary: record.diary.clone(),
            variant_id: Some(variant_id),
        });
        // Pushing selects the record; selecting also displays its result and
        // recomputes staleness.
        let pushed = store
            .results()
            .run_history
            .last()
            .cloned()
            .ok_or("the run record was not filed")?;
        store.select_run(Some(&pushed.id));
        store.rename_run(&pushed.id, &label);
        Ok(store
            .results()
            .run_history
            .last()
            .cloned()
            .unwrap_or(pushed))
    }
}

/// Terminal finalise for cancellation: running / pending variants become
/// `cancelled`; completed and failed variants keep their outcomes.  The
/// in-flight variant (if any) receives its partial cancelled diary.
fn finalize_cancelled(job: &mut SolveJob, finished: i64, diary: Option<(usize, RunDiary)>) {
    for v in &mut job.variants {
        if !matches!(v.status, SolveJobStatus::Running | SolveJobStatus::Pending) {
            continue;
        }
        v.status = SolveJobStatus::Cancelled;
        v.duration_ms = v.started_at.map(|s| (finished - s) as f64);
        if let Some((i, d)) = &diary
            && *i == v.index
        {
            v.diary = Some(d.clone());
        }
    }
    let c = counts(&job.variants);
    job.status = SolveJobStatus::Cancelled;
    job.finished_at = Some(finished);
    job.duration_ms = Some(duration_since(job.started_at, finished));
    job.progress = SweepProgress {
        completed: c.completed,
        total: c.total,
    };
    job.result = Some(SweepJobResult {
        total: c.total,
        completed: c.completed,
        failed: c.failed,
        converged: c.converged,
    });
    job.summary = Some(job_summary_line(&job.variants));
}
