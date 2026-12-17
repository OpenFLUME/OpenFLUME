//! Initial wall temperature of the NBS 9264 runs.
//!
//! What the experiment states: the line was at "ambient temperature" before
//! the inlet valve opened (NBS Report 9264 §1: "the initial inflow of the
//! cryogen to a line at ambient temperature") and no number is given.  The
//! measured value is the pre-arrival plateau of the digitized wall
//! thermocouple traces: their first samples start between about 269 and
//! 307 K, not at the 300 K the builder defaults to.
//!
//! Policy (an input from the record, never fitted):
//!   - a run's initial wall temperature is the MEDIAN of the first samples
//!     of its four station traces (the median because a station can already
//!     have started to cool — Fig. 6's valve opened before chart zero — and
//!     because the thermocouples scatter by a few kelvin);
//!   - a Table-6 row takes the value of the digitized run of the same test
//!     where one exists (nine rows);
//!   - the other nine rows (and any run without a digitized record) take the
//!     mean of the eleven run values, with the minimum and maximum run value
//!     as the bracket to quote the sensitivity over.
//!
//! Every temperature is interpreted as a uniform initial temperature of the
//! wall and of the fluid in the line (the builder's `initial_temperature`).

use crate::nbs_chilldown::ChilldownDataPoint;
use crate::nbs_trace_corpus::{TraceRun, nbs_trace_runs};
use openflume_core::js_compat::{js_max_all, js_min_all};

#[derive(Debug, Clone, PartialEq)]
pub struct RunInitialTemperature {
    /// Median of the four stations' first samples (K) — the value used.
    pub median_k: f64,
    pub min_k: f64,
    pub max_k: f64,
    /// First sample of each station trace, stations 1–4 (K).
    pub per_station_k: Vec<f64>,
}

pub fn run_initial_wall_temperature(run: &TraceRun) -> RunInitialTemperature {
    let first: Vec<f64> = run.traces.iter().map(|t| t.wall_temps_k[0]).collect();
    let mut sorted = first.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
    let median = if n % 2 == 1 {
        sorted[(n - 1) / 2]
    } else {
        0.5 * (sorted[n / 2 - 1] + sorted[n / 2])
    };
    RunInitialTemperature {
        median_k: median,
        min_k: sorted[0],
        max_k: sorted[n - 1],
        per_station_k: first,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorpusInitialTemperature {
    /// Mean of the per-run values (K): the value for rows with no trace.
    pub mean_k: f64,
    /// Lowest and highest per-run value (K): the sensitivity bracket.
    pub min_k: f64,
    pub max_k: f64,
    pub runs: usize,
}

pub fn corpus_initial_wall_temperature() -> CorpusInitialTemperature {
    let v: Vec<f64> = nbs_trace_runs()
        .iter()
        .map(|r| run_initial_wall_temperature(r).median_k)
        .collect();
    CorpusInitialTemperature {
        mean_k: v.iter().fold(0.0, |a, b| a + b) / v.len() as f64,
        min_k: js_min_all(v.iter().copied()),
        max_k: js_max_all(v.iter().copied()),
        runs: v.len(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum InitialTemperatureSource {
    /// Measured in the digitized run of the same test.
    Trace { run_id: String },
    /// No digitized run — the mean of all runs.
    CorpusMean,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InitialTemperatureChoice {
    pub k: f64,
    pub source: InitialTemperatureSource,
}

/// The initial wall temperature to use for a Table-6 row.
pub fn initial_wall_temperature_for_point(point: &ChilldownDataPoint) -> InitialTemperatureChoice {
    if let Some(run) = nbs_trace_runs()
        .iter()
        .find(|r| r.condition_id.as_deref() == Some(point.id.as_str()))
    {
        return InitialTemperatureChoice {
            k: run_initial_wall_temperature(run).median_k,
            source: InitialTemperatureSource::Trace {
                run_id: run.run_id.clone(),
            },
        };
    }
    InitialTemperatureChoice {
        k: corpus_initial_wall_temperature().mean_k,
        source: InitialTemperatureSource::CorpusMean,
    }
}

/// The initial wall temperature of a digitized run (K).
pub fn initial_wall_temperature_for_run(run: &TraceRun) -> f64 {
    run_initial_wall_temperature(run).median_k
}
