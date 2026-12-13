//! Station interpolation & smooth threshold-crossing utilities.
//!
//! Pure functions underpinning the chilldown objective.  Two measured
//! hazards motivate them (both observed on real solves):
//!
//!  1. STATION COLLAPSE — solid nodes sit at discretization-dependent
//!     axial positions (i·L/N), but the NBS instrument stations are fixed
//!     physical locations (6.096 / 24.384 / 42.98 / 60.35 m).  At N=3–4,
//!     nearest-node snapping maps three of the four stations onto the SAME
//!     node (measured completion-time gaps [30, 0, 0] s).  Snapping is
//!     therefore not acceptable for calibration: the "station" being
//!     compared would change with N.  `interpolate_at_position` interpolates
//!     linearly in space to the true station coordinate.
//!
//!  2. ZERO-GRADIENT TRAP — the naive "first time step where
//!     T < threshold" is piecewise-constant in any model parameter, so
//!     its gradient is EXACTLY ZERO almost everywhere.  Measured: a
//!     parameter sweep produced chilldown times
//!     120, 120, 110, 110, 110, 110, 110, 110, 110 s (naive), while
//!     linear interpolation of the crossing gave the smooth sequence
//!     116.07, 111.86, 109.92, 108.93, 108.68, 108.44, 107.51, 106.39,
//!     103.27 s.  `threshold_crossing_time` is the smooth version;
//!     gradient-based calibration is only possible because of it.

use openflume_core::js_compat::js_number_to_string;

use crate::error::{Error, Result};

/// Linear interpolation of a scalar field sampled at positions `x`
/// (strictly ascending) to an arbitrary query position `x_query`.
///
/// End behaviour: CLAMPING — queries outside `[x[0], x[n-1]]` return the
/// nearest endpoint value (no extrapolation).  Documented consequence for
/// the chilldown objective: if the requested station lies beyond the last
/// usable wall node (e.g. station 4 at 60.35 m when the last usable node
/// is upstream), the result is the last node's value — a spatial
/// approximation whose error shrinks with N and is reported, not hidden.
///
/// Errors: length mismatch, empty arrays, or non-ascending `x`.
pub fn interpolate_at_position(x: &[f64], y: &[f64], x_query: f64) -> Result<f64> {
    if x.len() != y.len() {
        return Err(Error::Invalid(format!(
            "interpolateAtPosition: x ({}) and y ({}) length mismatch",
            x.len(),
            y.len()
        )));
    }
    if x.is_empty() {
        return Err(Error::Invalid(
            "interpolateAtPosition: empty sample arrays".into(),
        ));
    }
    for i in 1..x.len() {
        if !(x[i] > x[i - 1]) {
            return Err(Error::Invalid(format!(
                "interpolateAtPosition: x must be strictly ascending (x[{}]={}, x[{}]={})",
                i - 1,
                js_number_to_string(x[i - 1]),
                i,
                js_number_to_string(x[i])
            )));
        }
    }
    Ok(interpolate_checked(x, y, x_query))
}

/// The interpolation of [`interpolate_at_position`] for inputs already known
/// to be a valid strictly ascending sample (the per-time-slice calls of
/// [`interpolate_trace_to_station`] re-validate `x` once, not per slice).
fn interpolate_checked(x: &[f64], y: &[f64], x_query: f64) -> f64 {
    if x_query <= x[0] {
        return y[0];
    }
    if x_query >= x[x.len() - 1] {
        return y[y.len() - 1];
    }
    // Binary search for the bracketing interval x[i] <= x_query < x[i+1].
    let mut lo = 0;
    let mut hi = x.len() - 1;
    while hi - lo > 1 {
        let mid = (lo + hi) >> 1;
        if x[mid] <= x_query {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let f = (x_query - x[lo]) / (x[hi] - x[lo]);
    y[lo] + f * (y[hi] - y[lo])
}

/// Spatially interpolate a multi-node time history to one station position.
///
/// `x_positions[j]` is the axial position of node j; `node_traces[j][k]` is
/// node j's value at time index k (all traces share a common time grid).
/// Returns the interpolated station trace (same length as each input).
pub fn interpolate_trace_to_station(
    x_positions: &[f64],
    node_traces: &[Vec<f64>],
    station_x: f64,
) -> Result<Vec<f64>> {
    if node_traces.len() != x_positions.len() {
        return Err(Error::Invalid(format!(
            "interpolateTraceToStation: {} traces for {} positions",
            node_traces.len(),
            x_positions.len()
        )));
    }
    let n_t = node_traces.first().map_or(0, Vec::len);
    let mut out = Vec::with_capacity(n_t);
    let mut column = vec![0.0; node_traces.len()];
    for k in 0..n_t {
        for (c, tr) in column.iter_mut().zip(node_traces) {
            // `tr[k]` of a short trace is `undefined` in JS; the length
            // mismatch is a caller bug, reported instead of propagated as NaN.
            *c = *tr.get(k).ok_or_else(|| {
                Error::Invalid(format!(
                    "interpolateTraceToStation: trace shorter than the first ({k} samples read of {n_t})"
                ))
            })?;
        }
        out.push(interpolate_at_position(x_positions, &column, station_x)?);
    }
    Ok(out)
}

/// Direction of a threshold crossing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossingDirection {
    /// First `k` with `values[k] < threshold`.
    #[default]
    Below,
    /// First `k` with `values[k] > threshold`.
    Above,
}

/// Smooth first-threshold-crossing time via linear interpolation between
/// the bracketing time samples.
///
/// Convention:
///   - direction `Below` (default): first k with `values[k] < threshold`;
///     `Above`: first k with `values[k] > threshold`.
///   - NON-MONOTONE traces: the FIRST such crossing is returned (later
///     re-crossings are ignored).  This is a deliberate, documented
///     convention — during chilldown the physically meaningful event is
///     the first passage of the quench front.
///   - If the very first sample is already past the threshold, the
///     crossing is at or before the record start: returns `times[0]`.
///   - If the trace never crosses, returns `None` (documented; the
///     caller decides how to treat a non-chilldown — e.g. report
///     "not chilled within endTime", never silently clamp).
///
/// Smoothness: away from exact sample hits the return value is affine in
/// the two bracketing values, hence differentiable in any parameter that
/// moves the trace smoothly — unlike the naive step-function version.
pub fn threshold_crossing_time(
    times: &[f64],
    values: &[f64],
    threshold: f64,
    direction: CrossingDirection,
) -> Result<Option<f64>> {
    if times.len() != values.len() {
        return Err(Error::Invalid(format!(
            "thresholdCrossingTime: times ({}) / values ({}) length mismatch",
            times.len(),
            values.len()
        )));
    }
    if times.is_empty() {
        return Ok(None);
    }
    let past = |v: f64| match direction {
        CrossingDirection::Below => v < threshold,
        CrossingDirection::Above => v > threshold,
    };
    if past(values[0]) {
        return Ok(Some(times[0]));
    }
    for k in 1..values.len() {
        if past(values[k]) {
            let v0 = values[k - 1];
            let v1 = values[k];
            let t0 = times[k - 1];
            let t1 = times[k];
            if v1 == v0 {
                return Ok(Some(t1)); // degenerate flat step; cannot interpolate
            }
            let f = (threshold - v0) / (v1 - v0);
            return Ok(Some(t0 + f * (t1 - t0)));
        }
    }
    Ok(None)
}
