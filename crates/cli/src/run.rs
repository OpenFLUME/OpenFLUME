//! Validate-then-solve, the one entry point the CLI, sweeps and the Python
//! extension share (the old Node bridge's `solve` method).

use openflume_core::schema::{NetworkConfig, SolveMode, SteadyResult, TransientResult};
use openflume_core::solver::{CancelToken, SteadyOptions, solve_steady};
use openflume_core::transient::{TransientOptions, solve_transient};
use openflume_core::validate::validate_network;
use serde_json::Value;

use crate::error::SolveError;

/// A finished solve of either mode.
// One result is alive per solve, so the size gap between the variants costs
// nothing; boxing would only add indirection to every match.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Solution {
    Steady(SteadyResult),
    Transient(TransientResult),
}

impl Solution {
    #[must_use]
    pub fn mode(&self) -> SolveMode {
        match self {
            Solution::Steady(_) => SolveMode::Steady,
            Solution::Transient(_) => SolveMode::Transient,
        }
    }

    #[must_use]
    pub fn converged(&self) -> bool {
        match self {
            Solution::Steady(r) => r.converged,
            Solution::Transient(r) => r.converged,
        }
    }

    /// True when the solve stopped early: cancelled, or ended by a user-logic
    /// stop rule. A cancelled solve returns its best (steady) or partial
    /// (transient) state.
    #[must_use]
    pub fn aborted(&self) -> bool {
        match self {
            Solution::Steady(r) => r.aborted.unwrap_or(false),
            Solution::Transient(r) => r.aborted.unwrap_or(false),
        }
    }

    /// The core's JSON result object (camelCase, SI). Non-finite numbers
    /// become `null`: JSON cannot carry them.
    #[must_use]
    pub fn to_value(&self) -> Value {
        match self {
            Solution::Steady(r) => serde_json::to_value(r),
            Solution::Transient(r) => serde_json::to_value(r),
        }
        .expect("results serialize")
    }
}

#[must_use]
pub fn mode_name(mode: SolveMode) -> &'static str {
    match mode {
        SolveMode::Steady => "steady",
        SolveMode::Transient => "transient",
    }
}

#[must_use]
pub fn parse_mode(text: &str) -> Option<SolveMode> {
    match text {
        "steady" => Some(SolveMode::Steady),
        "transient" => Some(SolveMode::Transient),
        _ => None,
    }
}

/// A progress report: a steady outer iteration or an accepted transient step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Steady {
        iteration: usize,
        residual: f64,
    },
    Transient {
        step: usize,
        /// Known for fixed stepping only.
        total_steps: Option<usize>,
        time: f64,
        end_time: f64,
        dt: Option<f64>,
    },
}

/// Options of [`solve`].
#[derive(Default)]
pub struct SolveOptions<'a> {
    /// Overrides `settings.mode`.
    pub mode: Option<SolveMode>,
    pub on_progress: Option<Box<dyn FnMut(Progress) + 'a>>,
    /// Cooperative cancellation: a cancelled solve returns `aborted: true`.
    pub cancel: Option<CancelToken>,
}

/// Validate and solve `config`. `options.mode` overrides `settings.mode` as
/// the solver to run; the model is validated as written, in its own
/// `settings.mode`, by this function and again by the solver entry point.
///
/// The result is returned even when it did not converge: the solver reports
/// its best state either way, so check [`Solution::converged`].
pub fn solve(config: &NetworkConfig, options: SolveOptions<'_>) -> Result<Solution, SolveError> {
    let errors = validate_network(config);
    if !errors.is_empty() {
        return Err(SolveError::Validation(errors));
    }
    let SolveOptions {
        mode,
        on_progress,
        cancel,
    } = options;
    let mode = mode.unwrap_or(config.settings.mode);
    match mode {
        SolveMode::Steady => {
            let mut on_progress = on_progress;
            let opts = SteadyOptions {
                on_progress: on_progress.as_mut().map(|cb| {
                    Box::new(move |p: openflume_core::solver::steady::SteadyProgress| {
                        cb(Progress::Steady {
                            iteration: p.iteration,
                            residual: p.residual,
                        })
                    }) as Box<dyn FnMut(_)>
                }),
                should_abort: None,
                cancel,
            };
            Ok(Solution::Steady(solve_steady(config, opts)?))
        }
        SolveMode::Transient => {
            let mut on_progress = on_progress;
            let opts = TransientOptions {
                on_progress: on_progress.as_mut().map(|cb| {
                    Box::new(move |p: &openflume_core::transient::TransientProgress| {
                        cb(Progress::Transient {
                            step: p.step,
                            total_steps: p.total_steps,
                            time: p.time,
                            end_time: p.end_time,
                            dt: p.dt,
                        })
                    }) as Box<dyn FnMut(&_)>
                }),
                progress_interval: None,
                should_abort: None,
                cancel,
            };
            Ok(Solution::Transient(solve_transient(config, opts)?))
        }
    }
}
