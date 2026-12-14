//! What crosses the solver boundary: the run job, its progress payloads and
//! its outcome, plus [`execute_solve`], the one function every backend runs
//! (the native thread, the web worker and the synchronous test fake).
//!
//! This replaces `workerProtocol.ts` / `solverWorker.ts`.  The messages are
//! plain serde data so the web backend can post them as JSON between the page
//! and its worker; the native backend moves the same values through a channel.
//!
//! # Progress throttling
//!
//! The solver reports at its own cadence (every outer iteration; about 200
//! times per transient).  A transient report also carries the trajectory so
//! far (`partial`), which is expensive to ship, so [`execute_solve`] forwards at
//! most one report per `min_interval` (100 ms in the app, ~10 Hz like the
//! TypeScript client) and always forwards the first one.

use openflume_core::schema::{NetworkConfig, SolveMode, SteadyResult, TransientResult};
use openflume_core::solver::steady::{SteadyOptions, SteadyProgress, solve_steady};
use openflume_core::solver::step::CancelToken;
use openflume_core::transient::{TransientOptions, TransientProgress, solve_transient};
use serde::{Deserialize, Deserializer, Serialize};

/// `steady` or `transient`: the run mode of a job (the config's own mode).
pub type RunMode = SolveMode;

/// Progress forwarded to the UI at most this often (milliseconds).
pub const PROGRESS_INTERVAL_MS: u64 = 100;

/// `null` (a serialised NaN) reads back as NaN.
fn nan_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(d)?.unwrap_or(f64::NAN))
}

/// One progress report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProgressPayload {
    Steady {
        iteration: usize,
        #[serde(deserialize_with = "nan_f64")]
        residual: f64,
    },
    #[serde(rename_all = "camelCase")]
    Transient {
        step: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_steps: Option<usize>,
        #[serde(deserialize_with = "nan_f64")]
        time: f64,
        #[serde(deserialize_with = "nan_f64")]
        end_time: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dt: Option<f64>,
        /// The trajectory recorded so far (drives the live charts).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        partial: Option<Box<TransientResult>>,
    },
}

impl ProgressPayload {
    /// The payload without the (large) live trajectory.
    pub fn light(&self) -> ProgressPayload {
        match self {
            ProgressPayload::Transient {
                step,
                total_steps,
                time,
                end_time,
                dt,
                ..
            } => ProgressPayload::Transient {
                step: *step,
                total_steps: *total_steps,
                time: *time,
                end_time: *end_time,
                dt: *dt,
                partial: None,
            },
            other => other.clone(),
        }
    }
}

/// A finished solve (converged or not; aborted ones included).
///
/// Serialised as the bare result object, exactly as the TypeScript app stores
/// it (`.runs.json` interchange); the mode is recovered from the shape: only a
/// transient result carries a `times` array.
#[derive(Debug, Clone, PartialEq)]
pub enum SolveOutput {
    Steady(Box<SteadyResult>),
    Transient(Box<TransientResult>),
}

impl Serialize for SolveOutput {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            SolveOutput::Steady(r) => r.serialize(s),
            SolveOutput::Transient(r) => r.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for SolveOutput {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        let transient = value.get("times").is_some_and(serde_json::Value::is_array);
        if transient {
            serde_json::from_value(value)
                .map(|r| SolveOutput::Transient(Box::new(r)))
                .map_err(serde::de::Error::custom)
        } else {
            serde_json::from_value(value)
                .map(|r| SolveOutput::Steady(Box::new(r)))
                .map_err(serde::de::Error::custom)
        }
    }
}

impl SolveOutput {
    pub fn aborted(&self) -> bool {
        match self {
            SolveOutput::Steady(r) => r.aborted == Some(true),
            SolveOutput::Transient(r) => r.aborted == Some(true),
        }
    }
}

/// One solver job.  The config is the preflighted clone: the job owns it.
#[derive(Debug, Clone)]
pub struct RunJob {
    pub id: u64,
    pub config: NetworkConfig,
    pub mode: RunMode,
}

/// Page → worker message (web backend).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WorkerRequest {
    Run {
        config: Box<NetworkConfig>,
        mode: RunMode,
    },
}

/// Worker → page message (web backend).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WorkerMessage {
    Ready,
    Progress { payload: ProgressPayload },
    Done { result: SolveOutput },
    Error { message: String },
}

/// Run one solve to completion on the calling thread.  `min_interval_ms`
/// throttles `on_progress` (0 forwards every report).  The error is the
/// solver's message verbatim.
pub fn execute_solve(
    config: &NetworkConfig,
    mode: RunMode,
    cancel: Option<CancelToken>,
    min_interval_ms: u64,
    on_progress: &mut dyn FnMut(ProgressPayload),
) -> Result<SolveOutput, String> {
    let mut last: Option<web_time::Instant> = None;
    let mut due = move || {
        let now = web_time::Instant::now();
        let ok = last.is_none_or(|t| now.duration_since(t).as_millis() as u64 >= min_interval_ms);
        if ok {
            last = Some(now);
        }
        ok
    };
    match mode {
        SolveMode::Steady => {
            let opts = SteadyOptions {
                on_progress: Some(Box::new(|p: SteadyProgress| {
                    if due() {
                        on_progress(ProgressPayload::Steady {
                            iteration: p.iteration,
                            residual: p.residual,
                        });
                    }
                })),
                should_abort: None,
                cancel,
            };
            solve_steady(config, opts)
                .map(|r| SolveOutput::Steady(Box::new(r)))
                .map_err(|e| e.to_string())
        }
        SolveMode::Transient => {
            let opts = TransientOptions {
                on_progress: Some(Box::new(|p: &TransientProgress| {
                    if due() {
                        on_progress(ProgressPayload::Transient {
                            step: p.step,
                            total_steps: p.total_steps,
                            time: p.time,
                            end_time: p.end_time,
                            dt: p.dt,
                            partial: Some(Box::new(p.partial.clone())),
                        });
                    }
                })),
                progress_interval: None,
                should_abort: None,
                cancel,
            };
            solve_transient(config, opts)
                .map(|r| SolveOutput::Transient(Box::new(r)))
                .map_err(|e| e.to_string())
        }
    }
}
