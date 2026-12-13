//! Trace objectives — pure functions comparing model-predicted wall-
//! temperature traces against the digitized NBS-9264 corpus, per the
//! pre-registered calibration protocol
//! (§6).  NO calibration lives here; these are the metric/feature primitives
//! a future fit will compose.
//!
//! ============================================================================
//! CONVENTIONS (all binding, all documented in the protocol)
//! ============================================================================
//! 1. ALIGNMENT (§6.1): model and data are compared on the MODEL's own time
//!    samples restricted to the support OVERLAP window; the data trace is
//!    linearly interpolated onto those times.  The experiment is NEVER
//!    extrapolated beyond its recorded support, and the model is compared
//!    at its native samples (no interpolation error added to the model).
//!    Robust to nonuniform timesteps on both sides.
//! 2. SMOOTH CROSSINGS ONLY (§6.2): every arrival/crossing time uses
//!    stationInterp.thresholdCrossingTime (linear interpolation between the
//!    bracketing samples).  The naive first-below crossing is a measured
//!    zero-gradient trap and is banned.
//! 3. RUN-LEVEL AGGREGATION (§4.3/§6.3): the physical RUN is the
//!    independent unit.  Stations are pooled WITHIN a run first (quality-
//!    weighted); runs are then aggregated with EQUAL weight — one 4-station
//!    run never outweighs a 1-usable-station run.
//! 4. QC-DRIVEN AVAILABILITY: features that need the cold tail (50 K
//!    crossing, knee, plateau, 150→50 K drop, chilldown time) are
//!    categorically UNAVAILABLE for traces flagged `coldTailUsable: false`
//!    (truncated / ambiguous tails).  Unavailable is reported with a reason
//!    — never extrapolated or invented.  A crossing landing in the FINAL
//!    sample interval of a record is always treated as unavailable (the
//!    record ends there; a true crossing cannot be distinguished from a
//!    truncation artifact).
//! 5. WEIGHTS: the per-trace `quality_weight` comes from the corpus'
//!    documented provisional policy (nbsTraceCorpus.ts
//!    TRACE_QUALITY_WEIGHT_POLICY).  This is NOT a formal uncertainty
//!    model.

use indexmap::IndexMap;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

use crate::error::{Error, Result};
use crate::nbs_chilldown::Station;
use crate::station_interp::{CrossingDirection, interpolate_at_position, threshold_crossing_time};
use openflume_core::fluids::real_fluid::js_to_fixed;
use openflume_core::js_compat::{js_max, js_min, js_number_to_string};

// ---------------------------------------------------------------------------
// Basic shapes
// ---------------------------------------------------------------------------

/// A sampled trace: SI seconds + kelvin, equal length, ascending times.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TraceSample {
    pub times_s: Vec<f64>,
    pub values_k: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DataTraceQc {
    pub cold_tail_usable: bool,
}

/// Minimal structural shape of a digitized DATA trace accepted by the
/// objectives.  `CorpusWallTempTrace` (`nbs_trace_corpus`) converts to this
/// ([`DataTraceLike::from_corpus`]) — the objectives stay pure/generic.
#[derive(Debug, Clone, PartialEq)]
pub struct DataTraceLike {
    pub times_s: Vec<f64>,
    pub values_k: Vec<f64>,
    pub station: Station,
    /// Provisional quality weight in \[0.25, 1\] (corpus QC policy).
    pub quality_weight: f64,
    pub qc: DataTraceQc,
}

impl DataTraceLike {
    pub fn from_corpus(tr: &crate::nbs_trace_corpus::CorpusWallTempTrace) -> Self {
        DataTraceLike {
            times_s: tr.times_s.clone(),
            values_k: tr.wall_temps_k.clone(),
            station: tr.station,
            quality_weight: tr.quality_weight,
            qc: DataTraceQc {
                cold_tail_usable: tr.qc.cold_tail_usable,
            },
        }
    }

    pub fn sample(&self) -> TraceSample {
        TraceSample {
            times_s: self.times_s.clone(),
            values_k: self.values_k.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Alignment + pointwise trace metrics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct AlignedTraces {
    /// Common grid: the model's time samples inside the overlap window.
    pub times_s: Vec<f64>,
    /// Model values at its native samples.
    pub model_k: Vec<f64>,
    /// Data values linearly interpolated onto the common grid.
    pub data_k: Vec<f64>,
    /// Overlap window \[s\].  Empty grid ⇒ the window may be NaN.
    pub overlap_start_s: f64,
    pub overlap_end_s: f64,
}

fn check_sample(name: &str, times_s: &[f64], values_k: &[f64]) -> Result<()> {
    if times_s.len() != values_k.len() {
        return Err(Error::Invalid(format!(
            "{name}: times ({}) / values ({}) length mismatch",
            times_s.len(),
            values_k.len()
        )));
    }
    for i in 0..times_s.len() {
        if !times_s[i].is_finite() || !values_k[i].is_finite() {
            return Err(Error::Invalid(format!(
                "{name}: non-finite sample at index {i}"
            )));
        }
        if i > 0 && !(times_s[i] > times_s[i - 1]) {
            return Err(Error::Invalid(format!(
                "{name}: times not strictly ascending at index {i}"
            )));
        }
    }
    Ok(())
}

/// Time-align a model trace and a data trace on a common domain.
///
/// Common grid = the model's own time samples inside
/// `[max(model.t0, data.t0), min(model.tEnd, data.tEnd)]` — the support
/// overlap.  Data is linearly interpolated onto the grid
/// ([`interpolate_at_position`]; inside the overlap this is exact interpolation,
/// never clamping/extrapolation).  If fewer than `min_samples` (default 2)
/// model samples fall inside the overlap, an EMPTY alignment is returned
/// and every downstream metric is `None` — a truncated/missing
/// comparison is reported, never padded.
pub fn align_traces(
    model: &TraceSample,
    data: &TraceSample,
    min_samples: Option<usize>,
) -> Result<AlignedTraces> {
    check_sample("alignTraces(model)", &model.times_s, &model.values_k)?;
    check_sample("alignTraces(data)", &data.times_s, &data.values_k)?;
    let min_samples = min_samples.unwrap_or(2);
    let nan = f64::NAN;
    let start = js_max(
        model.times_s.first().copied().unwrap_or(nan),
        data.times_s.first().copied().unwrap_or(nan),
    );
    let end = js_min(
        model.times_s.last().copied().unwrap_or(nan),
        data.times_s.last().copied().unwrap_or(nan),
    );
    let mut times_s = Vec::new();
    let mut model_k = Vec::new();
    let mut data_k = Vec::new();
    if start.is_finite() && end.is_finite() && end >= start {
        for k in 0..model.times_s.len() {
            let t = model.times_s[k];
            if t < start || t > end {
                continue;
            }
            times_s.push(t);
            model_k.push(model.values_k[k]);
            data_k.push(interpolate_at_position(&data.times_s, &data.values_k, t)?);
        }
    }
    if times_s.len() < min_samples {
        return Ok(AlignedTraces {
            times_s: Vec::new(),
            model_k: Vec::new(),
            data_k: Vec::new(),
            overlap_start_s: start,
            overlap_end_s: end,
        });
    }
    Ok(AlignedTraces {
        times_s,
        model_k,
        data_k,
        overlap_start_s: start,
        overlap_end_s: end,
    })
}

/// Root-mean-square model-minus-data error (K); `None` if no samples.
pub fn trace_rmse_k(a: &AlignedTraces) -> Option<f64> {
    if a.times_s.is_empty() {
        return None;
    }
    let mut acc = 0.0;
    for k in 0..a.times_s.len() {
        let e = a.model_k[k] - a.data_k[k];
        acc += e * e;
    }
    Some((acc / a.times_s.len() as f64).sqrt())
}

/// Mean absolute model-minus-data error (K); `None` if no samples.
pub fn trace_mae_k(a: &AlignedTraces) -> Option<f64> {
    if a.times_s.is_empty() {
        return None;
    }
    let mut acc = 0.0;
    for k in 0..a.times_s.len() {
        acc += (a.model_k[k] - a.data_k[k]).abs();
    }
    Some(acc / a.times_s.len() as f64)
}

/// Normalized RMSE (dimensionless): `RMSE / scale_k`.
///
/// Documented scale (protocol §6.1: "a fixed reference so runs contribute
/// comparably"): use [`observed_temperature_span_k`] — the data trace's observed
/// initial-to-coldest span.  Returns `None` if RMSE is `None` or the
/// scale is not positive.
pub fn trace_nrmse_k(a: &AlignedTraces, scale_k: f64) -> Option<f64> {
    let rmse = trace_rmse_k(a)?;
    if !(scale_k > 0.0) {
        return None;
    }
    Some(rmse / scale_k)
}

/// Observed temperature span (K) of a trace: max − min over its full
/// record — the per-run initial-to-coldest reference scale for NRMSE.
pub fn observed_temperature_span_k(tr: &TraceSample) -> Result<f64> {
    check_sample("observedTemperatureSpanK", &tr.times_s, &tr.values_k)?;
    if tr.values_k.is_empty() {
        return Ok(0.0);
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &v in &tr.values_k {
        if v < lo {
            lo = v;
        }
        if v > hi {
            hi = v;
        }
    }
    Ok(hi - lo)
}

// ---------------------------------------------------------------------------
// 2. Station → run → campaign aggregation (run = independent unit)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StationTraceMetrics {
    pub station: Station,
    /// Quality weight carried from the corpus QC policy.
    pub quality_weight: f64,
    /// Aligned sample count (0 ⇒ metrics undefined).
    pub n_samples: usize,
    pub overlap_start_s: f64,
    pub overlap_end_s: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rmse_k: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mae_k: Option<f64>,
    /// NRMSE with the per-trace observed-span scale (documented above).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nrmse: Option<f64>,
}

/// Per-station objective: align + RMSE/MAE/NRMSE, honoring QC weight.
pub fn station_trace_metrics(
    model: &TraceSample,
    data: &DataTraceLike,
    scale_k: Option<f64>,
) -> Result<StationTraceMetrics> {
    let data_sample = data.sample();
    let a = align_traces(model, &data_sample, None)?;
    let scale_k = match scale_k {
        Some(s) => s,
        None => observed_temperature_span_k(&data_sample)?,
    };
    Ok(StationTraceMetrics {
        station: data.station,
        quality_weight: data.quality_weight,
        n_samples: a.times_s.len(),
        overlap_start_s: a.overlap_start_s,
        overlap_end_s: a.overlap_end_s,
        rmse_k: trace_rmse_k(&a),
        mae_k: trace_mae_k(&a),
        nrmse: trace_nrmse_k(&a, scale_k),
    })
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunTraceMetrics {
    /// Stations that contributed (defined RMSE).
    pub n_stations: usize,
    /// Total aligned samples across contributing stations.
    pub n_samples: usize,
    /// `Σ qualityWeight·nSamples` over contributing stations.
    pub weight_sum: f64,
    /// Within-run pooled mean-squared error (K²):
    /// `Σ_s w_s·n_s·rmse_s² / Σ_s w_s·n_s`
    /// (quality-weighted pooling WITHIN the run — protocol §6.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mse_k2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rmse_k: Option<f64>,
    /// Within-run quality-weighted MAE (K).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mae_k: Option<f64>,
}

/// Pool station metrics WITHIN one run (quality-weighted).  Stations
/// without a defined RMSE (no overlap) are skipped.
pub fn pool_run_metrics(stations: &[StationTraceMetrics]) -> RunTraceMetrics {
    let mut wn = 0.0;
    let mut mse = 0.0;
    let mut mae = 0.0;
    let mut n_samples = 0;
    let mut n_stations = 0;
    for s in stations {
        let (Some(rmse), Some(mae_s)) = (s.rmse_k, s.mae_k) else {
            continue;
        };
        let w = s.quality_weight * s.n_samples as f64;
        mse += w * rmse * rmse;
        mae += w * mae_s;
        wn += w;
        n_samples += s.n_samples;
        n_stations += 1;
    }
    RunTraceMetrics {
        n_stations,
        n_samples,
        weight_sum: wn,
        mse_k2: (wn > 0.0).then(|| mse / wn),
        rmse_k: (wn > 0.0).then(|| (mse / wn).sqrt()),
        mae_k: (wn > 0.0).then(|| mae / wn),
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CampaignTraceMetrics {
    /// Runs that contributed (defined run RMSE).
    pub n_runs: usize,
    /// Campaign mean-squared error (K²): the EQUAL-WEIGHT mean of per-run
    /// MSEs.  Each physical run counts once — a 4-station run never
    /// outweighs a run with a single usable station (protocol §4.3/§6.3).
    pub mse_k2: Option<f64>,
    pub rmse_k: Option<f64>,
    /// Equal-weight mean of per-run MAEs (K).
    pub mae_k: Option<f64>,
}

/// Aggregate runs into a campaign objective — EQUAL weight per run.
pub fn aggregate_run_level_metrics(runs: &[RunTraceMetrics]) -> CampaignTraceMetrics {
    let mut n_runs = 0usize;
    let mut mse = 0.0;
    let mut mae = 0.0;
    for r in runs {
        let (Some(m), Some(a)) = (r.mse_k2, r.mae_k) else {
            continue;
        };
        mse += m;
        mae += a;
        n_runs += 1;
    }
    let n = n_runs as f64;
    CampaignTraceMetrics {
        n_runs,
        mse_k2: (n_runs > 0).then(|| mse / n),
        rmse_k: (n_runs > 0).then(|| (mse / n).sqrt()),
        mae_k: (n_runs > 0).then(|| mae / n),
    }
}

// ---------------------------------------------------------------------------
// 3. Feature observables (morphology family of the protocol §6.2)
// ---------------------------------------------------------------------------

/// A feature is either available (with value) or unavailable (with reason).
#[derive(Debug, Clone, PartialEq)]
pub enum Feature<T> {
    Available(T),
    Unavailable(String),
}

impl<T> Feature<T> {
    pub fn is_available(&self) -> bool {
        matches!(self, Feature::Available(_))
    }

    pub fn value(&self) -> Option<&T> {
        match self {
            Feature::Available(v) => Some(v),
            Feature::Unavailable(_) => None,
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Feature::Available(_) => None,
            Feature::Unavailable(r) => Some(r),
        }
    }
}

/// JSON form of the TypeScript union: `{available: true, value}` /
/// `{available: false, reason}`.
impl<T: Serialize> Serialize for Feature<T> {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(2))?;
        match self {
            Feature::Available(v) => {
                m.serialize_entry("available", &true)?;
                m.serialize_entry("value", v)?;
            }
            Feature::Unavailable(r) => {
                m.serialize_entry("available", &false)?;
                m.serialize_entry("reason", r)?;
            }
        }
        m.end()
    }
}

fn unavailable<T>(reason: impl Into<String>) -> Feature<T> {
    Feature::Unavailable(reason.into())
}

/// Onset-of-cooling convention.  `BelowThreshold` (default 290 K) mirrors
/// the repo's pre-registered morphology tables ("onset<290 K") and suits model
/// traces starting near ambient (~293–300 K).  `DropFromStart` (default
/// 5 K) suits digitized traces whose record starts already below 290 K.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OnsetOptions {
    BelowThreshold { threshold_k: Option<f64> },
    DropFromStart { drop_k: Option<f64> },
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TraceFeatureOptions {
    pub onset: Option<OnsetOptions>,
    /// Knee threshold (K), e.g. Tsat_local + marginK per the chilldown-time
    /// definition.  If omitted, `knee_time_s` and `plateau_fraction_pre_knee`
    /// are unavailable (a knee threshold is a caller-supplied definition, not
    /// something this module invents).
    pub knee_threshold_k: Option<f64>,
    /// From the corpus QC (default true).  False ⇒ cold-side features
    /// (50 K crossing, knee, 150→50 K drop, plateau) are categorically
    /// unavailable: the record does not trustworthily reach them.
    pub cold_tail_usable: Option<bool>,
    /// Half-window (s) of the sliding least-squares derivative used for
    /// cooling rates.  Default: adaptive `max(3·median dt, span/50)`.  The
    /// window is part of the objective DEFINITION — apply the same window to
    /// model and data, and report window sensitivity.
    pub rate_half_window_s: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeakCoolingRate {
    #[serde(rename = "rateKperS")]
    pub rate_k_per_s: f64,
    pub time_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceFeatures {
    /// Onset-of-cooling time (s), smooth crossing; threshold used is echoed.
    pub onset_time_s: Feature<f64>,
    pub onset_threshold_k: f64,
    /// Smooth first crossing of 150 K (mid-front morphology marker).
    #[serde(rename = "crossing150KS")]
    pub crossing_150k_s: Feature<f64>,
    /// Smooth first crossing of 50 K (cold-side; gated by `cold_tail_usable`).
    #[serde(rename = "crossing50KS")]
    pub crossing_50k_s: Feature<f64>,
    /// Smooth first crossing of `knee_threshold_k` (cold-side).
    pub knee_time_s: Feature<f64>,
    /// `t(50 K) − t(150 K)` (s) — the steep-drop duration (cold-side).
    #[serde(rename = "drop150to50S")]
    pub drop_150_to_50_s: Feature<f64>,
    /// Peak cooling rate (K/s, positive = cooling) and the time it occurs.
    pub peak_cooling_rate: Feature<PeakCoolingRate>,
    /// Plateau fraction of the pre-knee interval: share of pre-knee samples
    /// whose |dT/dt| is below 10 % of the pre-knee peak rate (the repo's
    /// morphology convention, `tmp_dh_morph.ts`).  Cold-side (needs the knee).
    pub plateau_fraction_pre_knee: Feature<f64>,
    /// Half-window actually used for the derivative (s).
    pub rate_half_window_s: f64,
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
    if n % 2 == 1 {
        sorted[(n - 1) / 2]
    } else {
        0.5 * (sorted[n / 2 - 1] + sorted[n / 2])
    }
}

/// Robust cooling-rate estimate: the slope of a least-squares line fit over
/// a sliding time window `[t−h, t+h]` (K/s, positive = cooling).  Works on
/// nonuniform timesteps; substantially less noise-amplifying than raw
/// central differences on digitized data.  Samples whose window contains
/// < 2 points or a degenerate time spread are NaN.
pub fn cooling_rate_profile_k_per_s(
    times_s: &[f64],
    values_k: &[f64],
    half_window_s: f64,
) -> Result<Vec<f64>> {
    check_sample("coolingRateProfileKperS", times_s, values_k)?;
    let n = times_s.len();
    let mut rate = vec![f64::NAN; n];
    let mut lo = 0usize;
    let mut hi = 0usize;
    for k in 0..n {
        let t0 = times_s[k] - half_window_s;
        let t1 = times_s[k] + half_window_s;
        while lo > 0 && times_s[lo - 1] >= t0 {
            lo -= 1;
        }
        while lo < k && times_s[lo] < t0 {
            lo += 1;
        }
        while hi < n - 1 && times_s[hi + 1] <= t1 {
            hi += 1;
        }
        while hi > k && times_s[hi] > t1 {
            hi -= 1;
        }
        let mut st = 0.0;
        let mut sv = 0.0;
        let mut m = 0usize;
        for j in lo..=hi {
            st += times_s[j];
            sv += values_k[j];
            m += 1;
        }
        if m < 2 {
            continue;
        }
        let mt = st / m as f64;
        let mv = sv / m as f64;
        let mut num = 0.0;
        let mut den = 0.0;
        for j in lo..=hi {
            let dt = times_s[j] - mt;
            num += dt * (values_k[j] - mv);
            den += dt * dt;
        }
        if den > 0.0 {
            rate[k] = -num / den; // positive = cooling
        }
    }
    Ok(rate)
}

/// The default adaptive derivative half-window (s):
/// `max(3·median dt, span/50)`.  Exported because the rate window is part of
/// the objective DEFINITION (`TraceFeatureOptions::rate_half_window_s`): a caller
/// comparing model vs data traces must compute both adaptive values and
/// apply a single agreed window (e.g. the max) to both sides.
pub fn adaptive_half_window_s(times_s: &[f64]) -> f64 {
    let n = times_s.len();
    let dts: Vec<f64> = (1..n).map(|i| times_s[i] - times_s[i - 1]).collect();
    let med_dt = if dts.is_empty() { 1.0 } else { median(&dts) };
    let span = if n > 1 {
        times_s[n - 1] - times_s[0]
    } else {
        1.0
    };
    js_max(3.0 * med_dt, span / 50.0)
}

/// Smooth crossing with the boundary guard (convention 4 in the header).
fn guarded_crossing(
    times_s: &[f64],
    values_k: &[f64],
    threshold_k: f64,
    feature_name: &str,
) -> Result<Feature<f64>> {
    let Some(t) =
        threshold_crossing_time(times_s, values_k, threshold_k, CrossingDirection::Below)?
    else {
        return Ok(unavailable(format!(
            "{feature_name}: threshold {} K never crossed within the recorded support",
            js_number_to_string(threshold_k)
        )));
    };
    let n = times_s.len();
    if n >= 2 && t > times_s[n - 2] {
        return Ok(unavailable(format!(
            "{feature_name}: crossing falls in the final sample interval (record ends at {} s) \
— cannot distinguish a true crossing from a truncation artifact",
            js_number_to_string(times_s[n - 1])
        )));
    }
    Ok(Feature::Available(t))
}

const COLD_TAIL_REASON: &str = "cold tail flagged unusable by QC (truncated/ambiguous record) — \
feature not computed, never extrapolated";

/// Extract the pre-registered morphology feature set from one trace
/// (protocol §6.2).
pub fn extract_trace_features(
    trace: &TraceSample,
    opts: &TraceFeatureOptions,
) -> Result<TraceFeatures> {
    check_sample("extractTraceFeatures", &trace.times_s, &trace.values_k)?;
    let times_s = &trace.times_s[..];
    let values_k = &trace.values_k[..];
    let n = times_s.len();
    let cold_tail_usable = opts.cold_tail_usable.unwrap_or(true);

    // Onset of cooling.
    let onset_threshold_k = match opts.onset {
        None => 290.0,
        Some(OnsetOptions::BelowThreshold { threshold_k }) => threshold_k.unwrap_or(290.0),
        Some(OnsetOptions::DropFromStart { drop_k }) => {
            values_k.first().copied().unwrap_or(f64::NAN) - drop_k.unwrap_or(5.0)
        }
    };
    let onset_time_s = if n == 0 {
        unavailable("onset: empty trace")
    } else {
        guarded_crossing(times_s, values_k, onset_threshold_k, "onset")?
    };

    // Mid-front marker: 150 K crossing (available even on truncated traces —
    // early/mid-front morphology remains usable per the trace audit).
    let crossing_150k_s = if n == 0 {
        unavailable("crossing150K: empty trace")
    } else {
        guarded_crossing(times_s, values_k, 150.0, "crossing150K")?
    };

    // Cold-side features: categorically gated by the QC cold-tail flag.
    let crossing_50k_s: Feature<f64> = if !cold_tail_usable {
        unavailable(format!("crossing50K: {COLD_TAIL_REASON}"))
    } else if n == 0 {
        unavailable("crossing50K: empty trace")
    } else {
        guarded_crossing(times_s, values_k, 50.0, "crossing50K")?
    };

    let knee_time_s: Feature<f64> = if !cold_tail_usable {
        unavailable(format!("knee: {COLD_TAIL_REASON}"))
    } else if let Some(knee) = opts.knee_threshold_k {
        if n == 0 {
            unavailable("knee: empty trace")
        } else {
            guarded_crossing(times_s, values_k, knee, "knee")?
        }
    } else {
        unavailable("knee: no kneeThresholdK supplied (the knee threshold is a caller definition)")
    };

    let drop_150_to_50_s: Feature<f64> = match (&crossing_150k_s, &crossing_50k_s) {
        (Feature::Available(a), Feature::Available(b)) => Feature::Available(b - a),
        (c150, c50) => {
            let why = match (c150, c50) {
                (Feature::Unavailable(r), _) => r.as_str(),
                (_, Feature::Available(_)) => "",
                (_, Feature::Unavailable(r)) => r.as_str(),
            };
            unavailable(format!(
                "drop150to50: requires both 150 K and 50 K crossings ({why})"
            ))
        }
    };

    // Peak cooling rate (robust sliding-window least-squares derivative).
    let half_window_s = opts.rate_half_window_s.unwrap_or(if n > 1 {
        adaptive_half_window_s(times_s)
    } else {
        1.0
    });
    let peak_cooling_rate: Feature<PeakCoolingRate> = if n < 5 {
        unavailable(format!("peakCoolingRate: only {n} samples (need ≥ 5)"))
    } else if times_s[n - 1] - times_s[0] < 2.0 * half_window_s {
        unavailable(format!(
            "peakCoolingRate: record span {} s < 2×halfWindow ({} s)",
            js_to_fixed(times_s[n - 1] - times_s[0], 3),
            js_to_fixed(2.0 * half_window_s, 3)
        ))
    } else {
        let rate = cooling_rate_profile_k_per_s(times_s, values_k, half_window_s)?;
        let mut k_max: Option<usize> = None;
        for k in 0..n {
            if !rate[k].is_finite() {
                continue;
            }
            if k_max.is_none_or(|m| rate[k] > rate[m]) {
                k_max = Some(k);
            }
        }
        match k_max {
            None => unavailable("peakCoolingRate: no valid derivative window"),
            Some(k) => Feature::Available(PeakCoolingRate {
                rate_k_per_s: rate[k],
                time_s: times_s[k],
            }),
        }
    };

    // Plateau fraction of the pre-knee interval (repo morphology convention).
    let plateau_fraction_pre_knee: Feature<f64> = match &knee_time_s {
        Feature::Unavailable(reason) => unavailable(format!(
            "plateauFractionPreKnee: needs the knee crossing ({reason})"
        )),
        Feature::Available(knee_t) => {
            let rate = cooling_rate_profile_k_per_s(times_s, values_k, half_window_s)?;
            let mut peak = f64::NEG_INFINITY;
            for k in 0..n {
                if times_s[k] > *knee_t {
                    break;
                }
                if rate[k].is_finite() && rate[k] > peak {
                    peak = rate[k];
                }
            }
            if !(peak > 0.0) {
                unavailable("plateauFractionPreKnee: no positive pre-knee cooling rate")
            } else {
                let mut slow = 0usize;
                let mut total = 0usize;
                for k in 0..n {
                    if times_s[k] > *knee_t {
                        break;
                    }
                    if !rate[k].is_finite() {
                        continue;
                    }
                    total += 1;
                    if rate[k] < 0.1 * peak {
                        slow += 1;
                    }
                }
                if total == 0 {
                    unavailable("plateauFractionPreKnee: no pre-knee samples")
                } else {
                    Feature::Available(slow as f64 / total as f64)
                }
            }
        }
    };

    Ok(TraceFeatures {
        onset_time_s,
        onset_threshold_k,
        crossing_150k_s,
        crossing_50k_s,
        knee_time_s,
        drop_150_to_50_s,
        peak_cooling_rate,
        plateau_fraction_pre_knee,
        rate_half_window_s: half_window_s,
    })
}

// ---------------------------------------------------------------------------
// 4. Front-arrival ordering (per run, at a fixed threshold)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontArrival {
    pub station: Station,
    pub time_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontArrivalOrdering {
    pub threshold_k: f64,
    /// Arrivals sorted by crossing time.
    pub arrivals: Vec<FrontArrival>,
    /// True only if ALL supplied traces crossed within their support.
    pub complete: bool,
    /// Stations that never crossed within their record.
    pub missing_stations: Vec<Station>,
}

/// A station trace for [`front_arrival_ordering`].
#[derive(Debug, Clone, Copy)]
pub struct StationTraceRef<'a> {
    pub station: Station,
    pub times_s: &'a [f64],
    pub values_k: &'a [f64],
}

fn sort_arrivals(arrivals: &mut [FrontArrival]) {
    arrivals.sort_by(|a, b| {
        a.time_s
            .partial_cmp(&b.time_s)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// Front-arrival ordering across the stations of one run at a fixed
/// threshold — smooth crossings only ([`threshold_crossing_time`]).
/// Traces that never crossed are listed in `missing_stations`, not
/// extrapolated.
pub fn front_arrival_ordering(
    traces: &[StationTraceRef<'_>],
    threshold_k: f64,
) -> Result<FrontArrivalOrdering> {
    let mut arrivals = Vec::new();
    let mut missing_stations = Vec::new();
    for tr in traces {
        match threshold_crossing_time(
            tr.times_s,
            tr.values_k,
            threshold_k,
            CrossingDirection::Below,
        )? {
            None => missing_stations.push(tr.station),
            Some(t) => arrivals.push(FrontArrival {
                station: tr.station,
                time_s: t,
            }),
        }
    }
    sort_arrivals(&mut arrivals);
    Ok(FrontArrivalOrdering {
        threshold_k,
        arrivals,
        complete: missing_stations.is_empty(),
        missing_stations,
    })
}

/// Discordant-pair count between two orderings over the stations present in
/// BOTH (Kendall-style): 0 = identical order; higher = more disagreement.
pub fn discordant_arrival_pairs(a: &FrontArrivalOrdering, b: &FrontArrivalOrdering) -> usize {
    // JS `Map`: a repeated station overwrites the value but keeps its slot.
    let mut pos_a: IndexMap<u8, i64> = IndexMap::new();
    let mut pos_b: IndexMap<u8, i64> = IndexMap::new();
    for (i, ar) in a.arrivals.iter().enumerate() {
        pos_a.insert(ar.station.id(), i as i64);
    }
    for (i, ar) in b.arrivals.iter().enumerate() {
        pos_b.insert(ar.station.id(), i as i64);
    }
    let common: Vec<u8> = pos_a
        .keys()
        .copied()
        .filter(|s| pos_b.contains_key(s))
        .collect();
    let mut discordant = 0;
    for i in 0..common.len() {
        for j in (i + 1)..common.len() {
            let da = pos_a[&common[i]] - pos_a[&common[j]];
            let db = pos_b[&common[i]] - pos_b[&common[j]];
            if da * db < 0 {
                discordant += 1;
            }
        }
    }
    discordant
}
