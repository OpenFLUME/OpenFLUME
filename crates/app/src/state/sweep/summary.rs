//! Per-variant result summarisation (port of `sweep/summary.ts`): reduces a real
//! steady or transient result to the compact [`VariantSummary`] the sweep table
//! and job records display.  Empty results omit the envelope / peak fields
//! (never NaN or infinity).

use super::types::{SummaryMode, ValueEnvelope, VariantSummary};
use crate::state::solve::SolveOutput;

fn envelope_of(values: impl Iterator<Item = f64>) -> Option<ValueEnvelope> {
    let mut env: Option<ValueEnvelope> = None;
    for v in values.filter(|v| v.is_finite()) {
        match env.as_mut() {
            None => env = Some(ValueEnvelope { min: v, max: v }),
            Some(e) => {
                e.min = e.min.min(v);
                e.max = e.max.max(v);
            }
        }
    }
    env
}

fn peak_abs(values: impl Iterator<Item = f64>) -> Option<f64> {
    values
        .filter(|v| v.is_finite())
        .map(f64::abs)
        .fold(None, |acc, a| Some(acc.map_or(a, |p: f64| p.max(a))))
}

/// Relative tolerance of the end-reached time comparison (the final adaptive
/// step lands exactly on `endTime` by construction, but stay lenient against
/// hand-built results and float accumulation).
const END_TIME_REL_TOL: f64 = 1e-9;

/// Summarise one variant's solve result.  Pure; never mutates the result.
///
/// `end_time` (the config's `settings.endTime`) makes `reached_end` exact: the
/// last recorded time is compared against it.  Without it, `reached_end` is
/// inferred as "not aborted, not user-terminated, non-empty trajectory".
pub fn summarize_variant(result: &SolveOutput, end_time: Option<f64>) -> VariantSummary {
    match result {
        SolveOutput::Steady(r) => VariantSummary {
            mode: SummaryMode::Steady,
            converged: r.converged,
            aborted: r.aborted == Some(true),
            user_terminated: r.user_terminated == Some(true),
            iterations: Some(r.iterations),
            residual: Some(r.residual),
            steps: None,
            rejected_steps: None,
            min_dt: None,
            max_dt: None,
            end_time: None,
            reached_end: None,
            pressure: envelope_of(r.nodes.values().map(|n| n.pressure)),
            temperature: envelope_of(r.nodes.values().map(|n| n.temperature)),
            peak_abs_mass_flow: peak_abs(r.branches.values().map(|b| b.mdot)),
        },
        SolveOutput::Transient(r) => {
            let aborted = r.aborted == Some(true);
            let user_terminated = r.user_terminated == Some(true);
            let last_time = r.times.last().copied();
            let steps = r
                .stats
                .as_ref()
                .map(|s| s.steps)
                .unwrap_or_else(|| r.times.len().saturating_sub(1) as u32);
            let reached_end = match end_time {
                Some(end) => {
                    let tol = END_TIME_REL_TOL * end.abs().max(1.0);
                    last_time.is_some_and(|t| t >= end - tol)
                }
                None => !aborted && !user_terminated && !r.times.is_empty(),
            };
            VariantSummary {
                mode: SummaryMode::Transient,
                converged: r.converged,
                aborted,
                user_terminated,
                iterations: None,
                residual: None,
                steps: Some(steps),
                rejected_steps: r.stats.as_ref().map(|s| s.rejected_steps),
                min_dt: r.stats.as_ref().map(|s| s.min_dt),
                max_dt: r.stats.as_ref().map(|s| s.max_dt),
                end_time: last_time,
                reached_end: Some(reached_end),
                pressure: envelope_of(r.nodes.values().flat_map(|n| n.pressure.iter().copied())),
                temperature: envelope_of(
                    r.nodes.values().flat_map(|n| n.temperature.iter().copied()),
                ),
                peak_abs_mass_flow: peak_abs(
                    r.branches.values().flat_map(|b| b.mdot.iter().copied()),
                ),
            }
        }
    }
}
