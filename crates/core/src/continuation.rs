//! Continuation (homotopy) solver (`continuation.ts`).
//!
//! Marches a scalar build parameter from an easy starting case toward a
//! harder target, re-seeding each config's initial conditions from the
//! previous converged result ([`seed_config_from_result`]) and adaptively
//! growing/shrinking the step on success/failure.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN,
// which is how the TypeScript guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::js_compat::{js_max, js_min, js_sign};
use crate::schema::{NetworkConfig, NodeKind, SteadyResult, TransientResult};
use crate::solver::{SteadyOptions, solve_steady};
use crate::transient::{TransientOptions, solve_transient};

/// A solve result of either mode.
#[derive(Debug, Clone, PartialEq)]
pub enum SolveResult {
    Steady(Box<SteadyResult>),
    Transient(Box<TransientResult>),
}

impl SolveResult {
    pub fn converged(&self) -> bool {
        match self {
            SolveResult::Steady(r) => r.converged,
            SolveResult::Transient(r) => r.converged,
        }
    }

    /// Steady solves carry scalar iteration/residual stats; transient results
    /// record per-step series instead.
    fn stats(&self) -> (Option<u32>, Option<f64>) {
        match self {
            SolveResult::Steady(r) => (Some(r.iterations), Some(r.residual)),
            SolveResult::Transient(_) => (None, None),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContinuationSolve {
    #[default]
    Steady,
    Transient,
}

/// One continuation progress report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContinuationProgress {
    pub step: usize,
    pub param_value: f64,
    pub converged: bool,
    pub residual: Option<f64>,
}

#[derive(Default)]
pub struct ContinuationOptions<'a> {
    pub param_start: f64,
    pub param_target: f64,
    pub initial_step: Option<f64>,
    pub min_step: Option<f64>,
    pub max_step: Option<f64>,
    pub grow_factor: Option<f64>,
    pub shrink_factor: Option<f64>,
    pub max_steps: Option<usize>,
    pub solve: ContinuationSolve,
    pub on_progress: Option<Box<dyn FnMut(ContinuationProgress) + 'a>>,
    pub should_abort: Option<Box<dyn Fn() -> bool + 'a>>,
    /// Custom solver (testing / advanced use); `Err` is a thrown solve.
    #[allow(clippy::type_complexity)]
    pub solver: Option<Box<dyn FnMut(&NetworkConfig) -> Result<SolveResult, String> + 'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuationHistoryEntry {
    pub param_value: f64,
    pub converged: bool,
    pub iterations: Option<u32>,
    pub residual: Option<f64>,
    pub result: Option<SolveResult>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuationResult {
    pub converged: bool,
    pub final_result: Option<SolveResult>,
    pub history: Vec<ContinuationHistoryEntry>,
}

/// A config whose internal-node initial conditions (pressure, temperature,
/// quality if two-phase) and solid-node temperatures are seeded from the final
/// state of a solved result.  The input config is not mutated.
pub fn seed_config_from_result(config: &NetworkConfig, result: &SolveResult) -> NetworkConfig {
    let mut seeded = config.clone();
    for node in &mut seeded.nodes {
        if node.node_type != NodeKind::Internal {
            continue;
        }
        match result {
            SolveResult::Transient(r) if !r.times.is_empty() => {
                let fi = r.times.len() - 1;
                let Some(rn) = r.nodes.get(&node.id) else {
                    continue;
                };
                node.pressure = Some(rn.pressure[fi].into());
                node.temperature = Some(rn.temperature[fi].into());
                // A quality array of a real-fluid run carries NaN (JSON null)
                // outside the dome.
                node.quality = rn
                    .quality
                    .as_ref()
                    .filter(|q| !q.is_empty())
                    .map(|q| q[fi])
                    .filter(|q| !q.is_nan());
            }
            SolveResult::Transient(_) => {}
            SolveResult::Steady(r) => {
                let Some(rn) = r.nodes.get(&node.id) else {
                    continue;
                };
                node.pressure = Some(rn.pressure.into());
                node.temperature = Some(rn.temperature.into());
                node.quality = rn.quality;
            }
        }
    }
    if let Some(solids) = seeded.solid_nodes.as_mut() {
        for s in solids {
            match result {
                SolveResult::Transient(r) if !r.times.is_empty() => {
                    if let Some(rs) = r.solid_nodes.as_ref().and_then(|m| m.get(&s.id)) {
                        s.temperature = rs.temperature[r.times.len() - 1].into();
                    }
                }
                SolveResult::Transient(_) => {}
                SolveResult::Steady(r) => {
                    if let Some(rs) = r.solid_nodes.as_ref().and_then(|m| m.get(&s.id)) {
                        s.temperature = rs.temperature.into();
                    }
                }
            }
        }
    }
    seeded
}

/// Solve an easy nearby case, seed the next case from its converged state,
/// and adaptively step a scalar parameter toward the target
/// (`solveWithContinuation`).
pub fn solve_with_continuation(
    mut build_config: impl FnMut(f64) -> NetworkConfig,
    options: ContinuationOptions<'_>,
) -> ContinuationResult {
    let ContinuationOptions {
        param_start,
        param_target,
        initial_step,
        min_step,
        max_step,
        grow_factor,
        shrink_factor,
        max_steps,
        solve,
        mut on_progress,
        should_abort,
        mut solver,
    } = options;
    let grow = grow_factor.unwrap_or(2.0);
    let shrink = shrink_factor.unwrap_or(0.5);
    let max_steps = max_steps.unwrap_or(100);
    let span = (param_target - param_start).abs();
    let step0 = initial_step.unwrap_or(if span > 0.0 { span / 10.0 } else { 1.0 });
    let min_s = min_step.unwrap_or(if span > 0.0 { span * 1e-6 } else { 1e-12 });
    let max_s = max_step.unwrap_or(span);
    let dir = js_sign(param_target - param_start);
    let mut current = param_start;
    let mut step = step0;
    let mut history = Vec::new();
    let tolerance = 1e-12 * js_max(1.0, param_target.abs());

    let mut attempt = |config: &NetworkConfig| -> (Option<SolveResult>, bool) {
        let r = match solver.as_mut() {
            Some(f) => f(config),
            None => match solve {
                ContinuationSolve::Steady => solve_steady(config, SteadyOptions::default())
                    .map(|r| SolveResult::Steady(Box::new(r)))
                    .map_err(|e| e.to_string()),
                ContinuationSolve::Transient => {
                    solve_transient(config, TransientOptions::default())
                        .map(|r| SolveResult::Transient(Box::new(r)))
                        .map_err(|e| e.to_string())
                }
            },
        };
        match r {
            Ok(res) => {
                let c = res.converged();
                (Some(res), c)
            }
            Err(_) => (None, false),
        }
    };

    let start_config = build_config(current);
    let (initial, start_converged) = attempt(&start_config);
    let mut current_result = initial;
    let (it, res) = current_result
        .as_ref()
        .map_or((None, None), SolveResult::stats);
    history.push(ContinuationHistoryEntry {
        param_value: current,
        converged: start_converged,
        iterations: it,
        residual: res,
        result: current_result.clone(),
    });
    if let Some(cb) = on_progress.as_mut() {
        cb(ContinuationProgress {
            step: 0,
            param_value: current,
            converged: start_converged,
            residual: res,
        });
    }
    if !start_converged || current_result.is_none() {
        return ContinuationResult {
            converged: false,
            final_result: current_result,
            history,
        };
    }

    for step_count in 0..max_steps {
        if should_abort.as_ref().is_some_and(|f| f()) {
            break;
        }
        let mut next = current + dir * step;
        next = if dir > 0.0 {
            js_min(next, param_target)
        } else {
            js_max(next, param_target)
        };
        if (next - current).abs() < tolerance {
            break;
        }
        let next_config =
            seed_config_from_result(&build_config(next), current_result.as_ref().unwrap());
        let (next_result, next_converged) = attempt(&next_config);
        let (it, res) = next_result
            .as_ref()
            .map_or((None, None), SolveResult::stats);
        history.push(ContinuationHistoryEntry {
            param_value: next,
            converged: next_converged,
            iterations: it,
            residual: res,
            result: next_result.clone(),
        });
        if let Some(cb) = on_progress.as_mut() {
            cb(ContinuationProgress {
                step: step_count + 1,
                param_value: next,
                converged: next_converged,
                residual: res,
            });
        }
        if next_converged && next_result.is_some() {
            current = next;
            current_result = next_result;
            if (current - param_target).abs() <= tolerance {
                break;
            }
            step = js_min(step * grow, max_s);
        } else {
            step *= shrink;
            if step < min_s {
                break;
            }
        }
    }
    ContinuationResult {
        converged: (current - param_target).abs() <= tolerance && start_converged,
        final_result: current_result,
        history,
    }
}
