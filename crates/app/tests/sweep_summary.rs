//! Port of `sweepSummary.test.ts`: the per-variant result summary.
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::sweep::{SummaryMode, ValueEnvelope, summarize_variant};
use serde_json::{Value, json};

fn steady_json() -> Value {
    json!({
        "converged": true,
        "iterations": 9,
        "residual": 3.2e-9,
        "nodes": {
            "in": { "pressure": 2e5, "temperature": 300, "density": 1000 },
            "mid": { "pressure": 1.4e5, "temperature": 320, "density": 990 },
            "out": { "pressure": 1e5, "temperature": 280, "density": 995 }
        },
        "branches": {
            "b1": { "mdot": 0.5, "velocity": 1, "dP": 6e4, "reynolds": 1e4 },
            "b2": { "mdot": -1.25, "velocity": -2.4, "dP": -1e3, "reynolds": 2e4 }
        }
    })
}

fn steady(over: Value) -> SolveOutput {
    let mut v = steady_json();
    for (k, val) in over.as_object().unwrap() {
        v[k] = val.clone();
    }
    SolveOutput::Steady(Box::new(serde_json::from_value(v).unwrap()))
}

fn transient_json() -> Value {
    json!({
        "converged": true,
        "times": [0, 0.5, 1],
        "nodes": {
            "in": { "pressure": [2e5, 1.9e5, 1.8e5], "temperature": [300, 295, 290],
                    "density": [1000, 1000, 1000] },
            "out": { "pressure": [1e5, 1e5, 1e5], "temperature": [280, 282, 284],
                     "density": [995, 995, 995] }
        },
        "branches": { "b1": { "mdot": [0.5, -0.75, 0.25] } }
    })
}

fn transient(over: Value) -> SolveOutput {
    let mut v = transient_json();
    for (k, val) in over.as_object().unwrap() {
        v[k] = val.clone();
    }
    SolveOutput::Transient(Box::new(serde_json::from_value(v).unwrap()))
}

fn env(min: f64, max: f64) -> Option<ValueEnvelope> {
    Some(ValueEnvelope { min, max })
}

// ── steady ─────────────────────────────────────────────────────────────────

#[test]
fn steady_captures_convergence_iterations_residual_envelopes_and_peak_mdot() {
    let s = summarize_variant(&steady(json!({})), None);
    assert_eq!(s.mode, SummaryMode::Steady);
    assert!(s.converged);
    assert!(!s.aborted);
    assert!(!s.user_terminated);
    assert_eq!(s.iterations, Some(9));
    assert_eq!(s.residual, Some(3.2e-9));
    assert_eq!(s.pressure, env(1e5, 2e5));
    assert_eq!(s.temperature, env(280.0, 320.0));
    // Negative mdot counted by magnitude.
    assert_eq!(s.peak_abs_mass_flow, Some(1.25));
}

#[test]
fn steady_surfaces_aborted_and_user_terminated_flags() {
    let s = summarize_variant(
        &steady(json!({ "converged": false, "aborted": true })),
        None,
    );
    assert!(!s.converged);
    assert!(s.aborted);
    let u = summarize_variant(
        &steady(json!({ "converged": false, "aborted": true, "userTerminated": true })),
        None,
    );
    assert!(u.user_terminated);
}

#[test]
fn steady_returns_no_envelopes_never_nan_or_infinity_for_empty_results() {
    let s = summarize_variant(&steady(json!({ "nodes": {}, "branches": {} })), None);
    assert_eq!(s.pressure, None);
    assert_eq!(s.temperature, None);
    assert_eq!(s.peak_abs_mass_flow, None);
    let dump = format!("{s:?}");
    assert!(!dump.contains("inf") && !dump.contains("NaN"), "{dump}");
}

// ── transient ──────────────────────────────────────────────────────────────

#[test]
fn derives_step_stats_from_the_time_grid_when_stats_are_absent_fixed_stepping() {
    let s = summarize_variant(&transient(json!({})), None);
    assert_eq!(s.mode, SummaryMode::Transient);
    assert!(s.converged);
    // Times recorded at t=0 plus one entry per accepted step.
    assert_eq!(s.steps, Some(2));
    assert_eq!(s.end_time, Some(1.0));
    assert_eq!(s.reached_end, Some(true));
    assert_eq!(s.pressure, env(1e5, 2e5));
    assert_eq!(s.temperature, env(280.0, 300.0));
    assert_eq!(s.peak_abs_mass_flow, Some(0.75));
    assert_eq!(s.rejected_steps, None);
    assert_eq!(s.min_dt, None);
}

#[test]
fn prefers_transient_result_stats_for_step_stats_adaptive_stepping() {
    let s = summarize_variant(
        &transient(
            json!({ "stats": { "steps": 17, "rejectedSteps": 3, "minDt": 0.01, "maxDt": 0.5 } }),
        ),
        None,
    );
    assert_eq!(s.steps, Some(17));
    assert_eq!(s.rejected_steps, Some(3));
    assert_eq!(s.min_dt, Some(0.01));
    assert_eq!(s.max_dt, Some(0.5));
}

#[test]
fn checks_end_reached_against_the_expected_end_time_when_provided() {
    assert_eq!(
        summarize_variant(&transient(json!({})), Some(1.0)).reached_end,
        Some(true)
    );
    assert_eq!(
        summarize_variant(&transient(json!({})), Some(2.0)).reached_end,
        Some(false)
    );
    // Aborted partial trajectory: flagged even without the end-time hint.
    let partial = transient(json!({ "aborted": true, "converged": false, "times": [0, 0.5] }));
    // (the node histories are longer than the grid; the summary reads the grid)
    assert_eq!(summarize_variant(&partial, None).reached_end, Some(false));
    assert_eq!(
        summarize_variant(&partial, Some(1.0)).reached_end,
        Some(false)
    );
    // User-terminated at the end time: reached_end reflects the time check.
    let stopped = transient(json!({ "userTerminated": true }));
    assert_eq!(
        summarize_variant(&stopped, Some(1.0)).reached_end,
        Some(true)
    );
    assert_eq!(summarize_variant(&stopped, None).reached_end, Some(false));
}

#[test]
fn handles_empty_trajectories_and_empty_series_without_nan_or_infinity() {
    let empty = transient(json!({ "times": [], "nodes": {}, "branches": {} }));
    let s = summarize_variant(&empty, None);
    assert_eq!(s.steps, Some(0));
    assert_eq!(s.end_time, None);
    assert_eq!(s.reached_end, Some(false));
    assert_eq!(s.pressure, None);
    assert_eq!(s.temperature, None);
    assert_eq!(s.peak_abs_mass_flow, None);

    let sparse = transient(json!({
        "nodes": { "n": { "pressure": [], "temperature": [], "density": [] } },
        "branches": { "b": { "mdot": [] } }
    }));
    let s2 = summarize_variant(&sparse, None);
    assert_eq!(s2.pressure, None);
    assert_eq!(s2.peak_abs_mass_flow, None);
    let dump = format!("{s2:?}");
    assert!(!dump.contains("inf") && !dump.contains("NaN"), "{dump}");
}

#[test]
fn ignores_non_finite_samples_inside_envelopes() {
    // JSON cannot carry NaN / infinity: the wire form of a non-finite sample is
    // `null`, which the result types read back as NaN (see `nan::scalar`).
    let s = summarize_variant(
        &steady(json!({
            "nodes": {
                "a": { "pressure": 1e5, "temperature": 300, "density": 1 },
                "b": { "pressure": null, "temperature": null, "density": 1 }
            }
        })),
        None,
    );
    assert_eq!(s.pressure, env(1e5, 1e5));
    assert_eq!(s.temperature, env(300.0, 300.0));
}
