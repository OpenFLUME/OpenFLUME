//! Compute OUR predicted chilldown time from a transient solve, under the
//! (configurable) NBS chilldown-time definition — see `nbs_chilldown` header
//! for the definition, its primary-source justification, and the rejected
//! alternatives.
//!
//! Pipeline (all steps differentiable-by-construction except the explicit
//! late-time pressure average, which is a fixed smoother):
//!   1. wall temperature traces are linearly interpolated IN SPACE to the
//!      physical station coordinate (`station_interp` — no node snapping);
//!   2. the threshold temperature is formed per the configured mode
//!      (local-Tsat uses the mean of the spatially-interpolated pressure
//!      trace at the station over the final 10% of samples — the wall's
//!      asymptote is the LOCAL saturation temperature);
//!   3. the chilldown time is the smooth (linearly interpolated) first
//!      crossing of that threshold (`station_interp` — not the naive
//!      piecewise-constant first-below).

use crate::error::Result;
use crate::nbs_chilldown::{ChilldownThreshold, ChilldownTimeDefinition, Station, station_x_m};
use crate::station_interp::{
    CrossingDirection, interpolate_trace_to_station, threshold_crossing_time,
};

pub struct ChilldownMetricInput<'a> {
    /// Common time grid (s).
    pub times_s: &'a [f64],
    /// Axial positions (m) of the wall (solid) samples, ascending.
    pub wall_x_m: &'a [f64],
    /// `wall_traces_k[j][k]`: wall temperature (K) of node j at time index k.
    pub wall_traces_k: &'a [Vec<f64>],
    /// Axial positions (m) of the fluid nodes, ascending.
    pub fluid_x_m: &'a [f64],
    /// `pressure_traces_pa[j][k]`: pressure (Pa) of fluid node j at time k.
    pub pressure_traces_pa: &'a [Vec<f64>],
    /// Inlet liquid temperature (K): Tsat at the driving pressure for
    /// saturated cases; the subcooling reference temperature for subcooled
    /// cases.  Only used by the `AboveInletLiquid` threshold mode.
    pub inlet_liquid_temp_k: f64,
    /// Saturation-temperature provider (K) at a given pressure (Pa).
    pub saturation_temperature_k: &'a dyn Fn(f64) -> f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChilldownMetricResult {
    /// Smooth chilldown time (s); `None` if the trace never crosses.
    pub time_s: Option<f64>,
    /// Station coordinate (m) the wall trace was interpolated to.
    pub station_x_m: f64,
    /// Threshold temperature (K) that was crossed.
    pub threshold_k: f64,
    /// Late-time local pressure (Pa) at the station (local-Tsat mode).
    pub p_local_late_pa: Option<f64>,
    /// Local saturation temperature (K) at `p_local_late_pa`.
    pub t_sat_local_k: Option<f64>,
}

/// Fraction of trailing samples used for the late-time pressure mean.
const LATE_FRACTION: f64 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalSaturationThreshold {
    pub threshold_k: f64,
    pub p_local_late_pa: f64,
    pub t_sat_local_k: f64,
}

/// The knee threshold of the unified definition at one station:
/// `T_sat(P_local,late) + margin_k`, with `P_local,late` the mean of the
/// spatially-interpolated pressure trace at the station over the final 10 % of
/// the solve.  Model and digitized traces of the same run are both
/// compared against this one number (the digitized record carries no
/// pressure, so the model solve of the run at its driving pressure supplies
/// it).
pub fn local_saturation_threshold(
    fluid_x_m: &[f64],
    pressure_traces_pa: &[Vec<f64>],
    saturation_temperature_k: &dyn Fn(f64) -> f64,
    station: Station,
    margin_k: f64,
) -> Result<LocalSaturationThreshold> {
    let p_trace =
        interpolate_trace_to_station(fluid_x_m, pressure_traces_pa, station_x_m(station))?;
    let n_late = ((p_trace.len() as f64 * LATE_FRACTION).floor().max(1.0)) as usize;
    let tail = &p_trace[p_trace.len().saturating_sub(n_late)..];
    let p_local_late_pa = tail.iter().fold(0.0, |a, b| a + b) / n_late as f64;
    let t_sat_local_k = saturation_temperature_k(p_local_late_pa);
    Ok(LocalSaturationThreshold {
        threshold_k: t_sat_local_k + margin_k,
        p_local_late_pa,
        t_sat_local_k,
    })
}

pub fn predicted_chilldown_time(
    input: &ChilldownMetricInput<'_>,
    def: &ChilldownTimeDefinition,
) -> Result<ChilldownMetricResult> {
    let x_station = station_x_m(def.station);
    let wall_at_station =
        interpolate_trace_to_station(input.wall_x_m, input.wall_traces_k, x_station)?;

    let mut p_local_late_pa = None;
    let mut t_sat_local_k = None;
    let threshold_k = match def.threshold {
        ChilldownThreshold::Fixed { value_k } => value_k,
        ChilldownThreshold::AboveInletLiquid { margin_k } => input.inlet_liquid_temp_k + margin_k,
        ChilldownThreshold::AboveLocalTsat { margin_k } => {
            let loc = local_saturation_threshold(
                input.fluid_x_m,
                input.pressure_traces_pa,
                input.saturation_temperature_k,
                def.station,
                margin_k,
            )?;
            p_local_late_pa = Some(loc.p_local_late_pa);
            t_sat_local_k = Some(loc.t_sat_local_k);
            loc.threshold_k
        }
    };

    Ok(ChilldownMetricResult {
        time_s: threshold_crossing_time(
            input.times_s,
            &wall_at_station,
            threshold_k,
            CrossingDirection::Below,
        )?,
        station_x_m: x_station,
        threshold_k,
        p_local_late_pa,
        t_sat_local_k,
    })
}

/// Convenience: evaluate one case under several definitions at once
/// (sensitivity reporting — the definitional spread is a first-class
/// output of the baseline, not a hidden choice).
pub fn predicted_chilldown_time_sweep(
    input: &ChilldownMetricInput<'_>,
    defs: &[ChilldownTimeDefinition],
) -> Result<Vec<ChilldownMetricResult>> {
    defs.iter()
        .map(|d| predicted_chilldown_time(input, d))
        .collect()
}
