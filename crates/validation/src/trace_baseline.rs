//! Trace-baseline plumbing — the PRE-FIT, NO-TUNING comparison of
//! model-predicted wall-temperature traces against the trusted NBS-9264
//! digitized corpus (NBS_TRUSTED_TRACE_RUNS), per the binding
//! protocol (§6–§7) and
//! the data-side trace policy.
//!
//! ============================================================================
//! WHAT THIS IS / IS NOT
//! ============================================================================
//! This module contains ONLY the pure extraction/comparison plumbing used
//! by the test suite (and any external measurement driver):
//!   - spatial extraction of MODEL wall traces at the exact NBS station
//!     coordinates (stationInterp.interpolateTraceToStation — never
//!     nearest-node snapping, protocol §3.1.3);
//!   - per-station model-vs-data comparison (traceObjectives primitives);
//!   - the morphology feature extraction with corpus QC gating;
//!   - guarded front-arrival ordering (the final-sample-interval guard of
//!     extractTraceFeatures applied to the ordering problem);
//!   - the solve plan for the 7 trusted runs (discretization per protocol
//!     §3.1.6 — NOT tuned here).
//!
//! NOTHING is fitted.  No closure constants, no nuisance parameters, no
//! numerics knobs are adjusted anywhere in this study.
//!
//! ============================================================================
//! CONVENTIONS (binding)
//! ============================================================================
//! 1. KNEE THRESHOLD: ONE definition for the Table-6 chilldown time and for
//!    the trace comparison, applied to the model AND to the digitized trace:
//!    T_knee(station) = T_sat(P_local,late(station)) + 15 K, with P_local,late
//!    the late-time pressure at that station of the model solve of the run
//!    at its driving pressure (chilldownMetric.localSaturationThreshold).
//!    The digitized corpus has no pressure record, so the model solve
//!    supplies the pressure; the resulting temperature is the same number for
//!    model and data, so the two knees are compared like for like (a data
//!    trace that never reaches the threshold has no knee under this
//!    definition, and says so).  The earlier convention, T_inlet + 15 K,
//!    sits 15–19 K above this threshold for saturated nitrogen and gave the
//!    opposite sign of the error for the same run; it is kept only as a
//!    sensitivity (dataNativeKneeThresholdK) and as the fallback of
//!    compareRunTraces when a model history carries no pressure.
//! 2. ONSET: 'belowThreshold' 290 K when the trace's first sample is above
//!    290 K (all model traces start at 300 K), otherwise 'dropFromStart'
//!    5 K — exactly the documented intent of TraceFeatureOptions.onset
//!    ("suits digitized traces whose record starts already below 290 K").
//!    The convention used is echoed per trace.
//! 3. RATE WINDOW: one half-window per run = the MAX of the per-trace
//!    adaptive defaults over all 8 traces (4 model + 4 data), applied
//!    identically to both sides.  Rationale: the model's fixed dt (2.5 s
//!    LH2 / 10 s LN2) is the coarser grid; a smaller window on the data
//!    side would invent data-side peak rates the model cannot express at
//!    its own resolution.  The window is reported per run.
//! 4. QC GATING: cold-side features of the data traces honor
//!    CorpusWallTempTrace.qc.coldTailUsable (truncated/ambiguous tails ⇒
//!    categorically unavailable, never imputed).  Model features are always
//!    computed; a FEATURE COMPARISON is only tabulated where the data side
//!    is available.

use serde::Serialize;

use crate::chilldown_metric::local_saturation_threshold;
use crate::error::{Error, Result};
use crate::nbs_chilldown::{Station, station_x_m};
use crate::nbs_trace_corpus::{CorpusWallTempTrace, TraceQcFlag, TraceRun};
use crate::station_interp::interpolate_trace_to_station;
use crate::trace_objectives::{
    DataTraceLike, DataTraceQc, Feature, FrontArrival, FrontArrivalOrdering, OnsetOptions,
    RunTraceMetrics, StationTraceMetrics, StationTraceRef, TraceFeatureOptions, TraceFeatures,
    TraceSample, adaptive_half_window_s, discordant_arrival_pairs, extract_trace_features,
    observed_temperature_span_k, pool_run_metrics, station_trace_metrics,
};
use openflume_core::js_compat::js_max;

// ---------------------------------------------------------------------------
// Solve plan for the trusted runs (protocol §3.1.6)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TraceBaselineClosure {
    Miropolskii,
    DarrHartwig,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedRunSolveSpec {
    pub run_id: &'static str,
    /// CoolProp HEOS fluid name (ParaHydrogen for LH2; calibration protocol §3.1.6).
    pub fluid_name: &'static str,
    /// Spatial segments (frozen: N=6 for all trusted runs).
    pub segments: u32,
    /// Fixed time step (s).  dt=2.5 for LH2, dt=10 for LN2 (protocol §3.1.6).
    pub dt_s: f64,
    /// Solve horizon (s) — the standard 300 s horizon of the baseline
    /// campaigns; must exceed the figure's data span so the alignment overlap
    /// covers the full experimental record (checked by tests).
    pub end_time_s: f64,
}

const fn spec(run_id: &'static str, fluid_name: &'static str, dt_s: f64) -> TrustedRunSolveSpec {
    TrustedRunSolveSpec {
        run_id,
        fluid_name,
        segments: 6,
        dt_s,
        end_time_s: 300.0,
    }
}

/// THE discretizations (protocol §3.1.6: LN2 at N=6, dt=10; LH2 at N=6,
/// dt=2.5 fixed, ParaHydrogen).  These are inputs, not fitted outputs.  The
/// four saturated entries were pre-registered; the three subcooled runs
/// (figs 05, 13, 14) joined the trusted set when trust levels were made a
/// function of the record's QC alone, and follow the same rule unchanged.
/// Subcooled runs are solved with `inletTemperature = run.inletLiquidTempK`.
pub const TRACE_BASELINE_SOLVE_PLAN: [TrustedRunSolveSpec; 7] = [
    spec("nbs9264-fig02", "ParaHydrogen", 2.5),
    spec("nbs9264-fig05", "ParaHydrogen", 2.5),
    spec("nbs9264-fig10", "Nitrogen", 10.0),
    spec("nbs9264-fig11", "Nitrogen", 10.0),
    spec("nbs9264-fig12", "Nitrogen", 10.0),
    spec("nbs9264-fig13", "Nitrogen", 10.0),
    spec("nbs9264-fig14", "Nitrogen", 10.0),
];

pub fn solve_spec_for_run(run_id: &str) -> Result<TrustedRunSolveSpec> {
    TRACE_BASELINE_SOLVE_PLAN
        .iter()
        .find(|s| s.run_id == run_id)
        .copied()
        .ok_or_else(|| {
            Error::Invalid(format!(
                "solveSpecForRun: {run_id} is not a trusted pre-fit run ({})",
                TRACE_BASELINE_SOLVE_PLAN
                    .iter()
                    .map(|s| s.run_id)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

// ---------------------------------------------------------------------------
// Model station extraction (spatial interpolation — never node snapping)
// ---------------------------------------------------------------------------

/// Model wall-temperature history on the solid-node grid.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelWallHistory {
    pub times_s: Vec<f64>,
    /// Solid-node axial positions (m), strictly ascending.
    pub wall_x_m: Vec<f64>,
    /// `wall_traces_k[j][k]`: wall T (K) of solid node j at time index k.
    pub wall_traces_k: Vec<Vec<f64>>,
    /// Fluid-node axial positions (m, ascending) and pressure histories
    /// (`pressure_traces_pa[j][k]`, Pa).  Optional: with them
    /// [`compare_run_traces`] applies the unified local-saturation knee
    /// threshold; without them it falls back to the data-native T_inlet + 15 K.
    pub fluid_x_m: Option<Vec<f64>>,
    pub pressure_traces_pa: Option<Vec<Vec<f64>>>,
}

/// Extract the model wall-temperature trace at one exact NBS station
/// (linear interpolation in space; stationInterp's documented clamping
/// applies only outside the wall grid — station 4 at 60.3504 m is bracketed
/// by the upwind-coupled outlet wall node at 60.96 m).
pub fn extract_model_station_trace(
    model: &ModelWallHistory,
    station: Station,
) -> Result<TraceSample> {
    Ok(TraceSample {
        times_s: model.times_s.clone(),
        values_k: interpolate_trace_to_station(
            &model.wall_x_m,
            &model.wall_traces_k,
            station_x_m(station),
        )?,
    })
}

// ---------------------------------------------------------------------------
// Per-station / per-run comparison
// ---------------------------------------------------------------------------

/// Data-native knee threshold (convention 1): `Tsat(P_drive) + 15 K`.
pub fn data_native_knee_threshold_k(run: &TraceRun) -> f64 {
    run.inlet_liquid_temp_k + 15.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OnsetConvention {
    #[serde(rename = "belowThreshold290")]
    BelowThreshold290,
    #[serde(rename = "dropFromStart5")]
    DropFromStart5,
}

impl OnsetConvention {
    pub fn as_str(self) -> &'static str {
        match self {
            OnsetConvention::BelowThreshold290 => "belowThreshold290",
            OnsetConvention::DropFromStart5 => "dropFromStart5",
        }
    }
}

/// Onset convention per trace (convention 2).
pub fn onset_options_for(trace: &TraceSample) -> (OnsetOptions, OnsetConvention) {
    if !trace.values_k.is_empty() && trace.values_k[0] > 290.0 {
        return (
            OnsetOptions::BelowThreshold {
                threshold_k: Some(290.0),
            },
            OnsetConvention::BelowThreshold290,
        );
    }
    (
        OnsetOptions::DropFromStart { drop_k: Some(5.0) },
        OnsetConvention::DropFromStart5,
    )
}

/// One agreed derivative half-window per run (convention 3): the max of the
/// per-trace adaptive defaults across model and data traces.
pub fn run_rate_half_window_s(model_traces: &[TraceSample], data_traces: &[TraceSample]) -> f64 {
    let mut hw = 0.0;
    for tr in model_traces.iter().chain(data_traces) {
        hw = js_max(hw, adaptive_half_window_s(&tr.times_s));
    }
    hw
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnsetConventions {
    pub model: OnsetConvention,
    pub data: OnsetConvention,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StationTraceComparison {
    pub station: Station,
    /// Knee threshold (K) applied to model and data at this station.
    pub knee_threshold_k: f64,
    /// QC carried from the corpus trace.
    pub quality_weight: f64,
    pub cold_tail_usable: bool,
    pub qc_flags: Vec<TraceQcFlag>,
    /// Pointwise alignment metrics (QC-weighted downstream).
    pub metrics: StationTraceMetrics,
    /// NRMSE scale actually used (data observed span, K).
    pub scale_k: f64,
    pub model_features: TraceFeatures,
    pub data_features: TraceFeatures,
    pub onset_convention: OnsetConventions,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationComparisonOptions {
    pub knee_threshold_k: f64,
    pub rate_half_window_s: f64,
}

/// Compare one model station trace against one corpus data trace.
pub fn compare_station_trace(
    model: &TraceSample,
    data: &CorpusWallTempTrace,
    opts: StationComparisonOptions,
) -> Result<StationTraceComparison> {
    // CorpusWallTempTrace carries wall_temps_k; the objectives take values_k.
    let data_sample = TraceSample {
        times_s: data.times_s.clone(),
        values_k: data.wall_temps_k.clone(),
    };
    let data_like = DataTraceLike {
        times_s: data_sample.times_s.clone(),
        values_k: data_sample.values_k.clone(),
        station: data.station,
        quality_weight: data.quality_weight,
        qc: DataTraceQc {
            cold_tail_usable: data.qc.cold_tail_usable,
        },
    };
    let metrics = station_trace_metrics(model, &data_like, None)?;
    let (onset_model, conv_model) = onset_options_for(model);
    let (onset_data, conv_data) = onset_options_for(&data_sample);
    let model_features = extract_trace_features(
        model,
        &TraceFeatureOptions {
            onset: Some(onset_model),
            knee_threshold_k: Some(opts.knee_threshold_k),
            cold_tail_usable: Some(true), // the model trace is complete by construction
            rate_half_window_s: Some(opts.rate_half_window_s),
        },
    )?;
    let data_features = extract_trace_features(
        &data_sample,
        &TraceFeatureOptions {
            onset: Some(onset_data),
            knee_threshold_k: Some(opts.knee_threshold_k),
            cold_tail_usable: Some(data.qc.cold_tail_usable),
            rate_half_window_s: Some(opts.rate_half_window_s),
        },
    )?;
    Ok(StationTraceComparison {
        station: data.station,
        knee_threshold_k: opts.knee_threshold_k,
        quality_weight: data.quality_weight,
        cold_tail_usable: data.qc.cold_tail_usable,
        qc_flags: data.qc.flags.clone(),
        metrics,
        scale_k: observed_temperature_span_k(&data_sample)?,
        model_features,
        data_features,
        onset_convention: OnsetConventions {
            model: conv_model,
            data: conv_data,
        },
    })
}

/// Front-arrival ordering from GUARDED 150 K crossings only: a crossing in
/// the final sample interval of a record is excluded (convention 4 of
/// `trace_objectives`) — a frame-edge crossing cannot be distinguished from a
/// truncation artifact, so such stations land in `missing_stations`.
pub fn guarded_front_ordering_150k(traces: &[StationTraceRef<'_>]) -> Result<FrontArrivalOrdering> {
    let mut arrivals: Vec<FrontArrival> = Vec::new();
    let mut missing_stations = Vec::new();
    for tr in traces {
        let sample = TraceSample {
            times_s: tr.times_s.to_vec(),
            values_k: tr.values_k.to_vec(),
        };
        let crossing =
            extract_trace_features(&sample, &TraceFeatureOptions::default())?.crossing_150k_s;
        match crossing {
            Feature::Available(t) => arrivals.push(FrontArrival {
                station: tr.station,
                time_s: t,
            }),
            Feature::Unavailable(_) => missing_stations.push(tr.station),
        }
    }
    arrivals.sort_by(|a, b| {
        a.time_s
            .partial_cmp(&b.time_s)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(FrontArrivalOrdering {
        threshold_k: 150.0,
        arrivals,
        complete: missing_stations.is_empty(),
        missing_stations,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontOrderingComparison {
    pub threshold_k: f64,
    pub model: FrontArrivalOrdering,
    pub data: FrontArrivalOrdering,
    /// Kendall-style discordant pairs over stations present in BOTH orderings.
    pub discordant_pairs: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum KneeDefinition {
    /// Unified definition (needs model pressures).
    #[serde(rename = "localSaturation")]
    LocalSaturation,
    /// `T_inlet + 15 K` fallback.
    #[serde(rename = "dataNative")]
    DataNative,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunTraceComparison {
    pub run_id: String,
    /// Station-4 knee threshold (K).
    pub knee_threshold_k: f64,
    /// Per-station knee thresholds (K), stations 1–4.
    pub knee_thresholds_k: Vec<f64>,
    pub knee_definition: KneeDefinition,
    pub rate_half_window_s: f64,
    pub stations: Vec<StationTraceComparison>,
    /// Within-run pooled metrics (quality-weighted) — protocol §6.3.
    pub pooled: RunTraceMetrics,
    pub front150: FrontOrderingComparison,
}

#[derive(Default)]
pub struct CompareRunOptions<'a> {
    /// Margin above the local saturation temperature (default 15 K).
    pub knee_margin_k: Option<f64>,
    /// Saturation temperature (K) at a pressure (Pa) — required for the
    /// unified definition.
    pub saturation_temperature_k: Option<&'a dyn Fn(f64) -> f64>,
}

/// Full run comparison: model wall history vs the run's 4 corpus traces.
/// Pure — the caller supplies the solved model history.
pub fn compare_run_traces(
    run: &TraceRun,
    model: &ModelWallHistory,
    opts: &CompareRunOptions<'_>,
) -> Result<RunTraceComparison> {
    let model_traces: Vec<TraceSample> = run
        .traces
        .iter()
        .map(|tr| extract_model_station_trace(model, tr.station))
        .collect::<Result<_>>()?;
    let data_samples: Vec<TraceSample> = run
        .traces
        .iter()
        .map(|tr| TraceSample {
            times_s: tr.times_s.clone(),
            values_k: tr.wall_temps_k.clone(),
        })
        .collect();
    let rate_half_window_s = run_rate_half_window_s(&model_traces, &data_samples);
    let unified = match (
        &model.fluid_x_m,
        &model.pressure_traces_pa,
        opts.saturation_temperature_k,
    ) {
        (Some(x), Some(p), Some(tsat)) => Some((x, p, tsat)),
        _ => None,
    };
    let margin_k = opts.knee_margin_k.unwrap_or(15.0);
    let knee_thresholds_k: Vec<f64> =
        run.traces
            .iter()
            .map(|tr| match unified {
                Some((x, p, tsat)) => local_saturation_threshold(x, p, tsat, tr.station, margin_k)
                    .map(|l| l.threshold_k),
                None => Ok(data_native_knee_threshold_k(run)),
            })
            .collect::<Result<_>>()?;
    let knee_threshold_k = knee_thresholds_k[knee_thresholds_k.len() - 1];
    let stations: Vec<StationTraceComparison> = run
        .traces
        .iter()
        .enumerate()
        .map(|(i, tr)| {
            compare_station_trace(
                &model_traces[i],
                tr,
                StationComparisonOptions {
                    knee_threshold_k: knee_thresholds_k[i],
                    rate_half_window_s,
                },
            )
        })
        .collect::<Result<_>>()?;
    let pooled = pool_run_metrics(
        &stations
            .iter()
            .map(|s| s.metrics.clone())
            .collect::<Vec<_>>(),
    );
    let model_refs: Vec<StationTraceRef<'_>> = model_traces
        .iter()
        .enumerate()
        .map(|(i, t)| StationTraceRef {
            station: run.traces[i].station,
            times_s: &t.times_s,
            values_k: &t.values_k,
        })
        .collect();
    let model_ordering = guarded_front_ordering_150k(&model_refs)?;
    let data_refs: Vec<StationTraceRef<'_>> = run
        .traces
        .iter()
        .map(|tr| StationTraceRef {
            station: tr.station,
            times_s: &tr.times_s,
            values_k: &tr.wall_temps_k,
        })
        .collect();
    let data_ordering = guarded_front_ordering_150k(&data_refs)?;
    let discordant_pairs = discordant_arrival_pairs(&model_ordering, &data_ordering);
    Ok(RunTraceComparison {
        run_id: run.run_id.clone(),
        knee_threshold_k,
        knee_thresholds_k,
        knee_definition: if unified.is_some() {
            KneeDefinition::LocalSaturation
        } else {
            KneeDefinition::DataNative
        },
        rate_half_window_s,
        stations,
        pooled,
        front150: FrontOrderingComparison {
            threshold_k: 150.0,
            model: model_ordering,
            data: data_ordering,
            discordant_pairs,
        },
    })
}
