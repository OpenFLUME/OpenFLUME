//! TT-WF trace evaluation — pure plumbing for the Phase-3 pre-registered,
//! FIXED-PARAMETER evaluation of the proposed TT-WF closure
//! (the proposed-closure design notes)
//! against the trusted NBS-9264 digitized wall-temperature corpus, compared
//! fairly with the frozen Miropolskii / Darr–Hartwig trace baseline.
//!
//! ============================================================================
//! WHAT THIS IS / IS NOT
//! ============================================================================
//! - The same measurement pipeline as the trace baseline (same solve plan,
//!   same extraction, same objective suite, same QC gating) with the
//!   closure switched to 'ttWf' at its PRE-REGISTERED DEFAULTS
//!   (C_q = 1, ΔT_h = 2 K — TTWF_DEFAULT_PARAMS).  NOTHING is fitted,
//!   swept, or tuned anywhere.
//! - Additional TT-WF-specific accounting: accepted-step fWet/latch/regime
//!   histories per conductor, front (fWet) arrival times at the exact NBS
//!   stations, TT-WF diagnostic counters, and an independent global energy
//!   audit of each solve (research plan §3.5 physical-validity gates).
//! - NO solver physics lives here; this module is pure extraction /
//!   summarization / comparison over solved TransientResults.
//!
//! Conventions inherited unchanged from traceBaseline.ts: station
//! interpolation, alignment, knee/onset/rate-window conventions, QC gating,
//! run-level pooling (see traceBaseline.ts §Scope).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::nbs_chilldown::{Station, station_x_m};
use crate::station_interp::{
    CrossingDirection, interpolate_trace_to_station, threshold_crossing_time,
};
use crate::trace_objectives::{RunTraceMetrics, aggregate_run_level_metrics};
use openflume_core::schema::{TtWfConductorHistory, TtWfRegime};

// ---------------------------------------------------------------------------
// Fixed TT-WF parameter echo (pre-registered — NEVER tuned in this study)
// ---------------------------------------------------------------------------

/// The pre-registered global parameter vector under test.  These are the
/// `TTWF_DEFAULT_PARAMS` of `openflume_core::tt_wf`; they are echoed into every
/// artifact so the evaluated configuration is self-describing.  The driver
/// reads them from `TTWF_DEFAULT_PARAMS` at measurement time — this constant
/// documents the pre-registered expectation and the test suite pins that
/// the two agree (no silent parameter drift).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TtwfPreregisteredParams {
    /// C_q — ratio of actual to energy-limited rewet-front speed \[-\].
    pub front_energy_factor: f64,
    /// ΔT_h — rewet-to-dry hysteresis temperature separation \[K\].
    pub rewet_hysteresis_offset_k: f64,
}

pub const TTWF_PREREGISTERED_PARAMS: TtwfPreregisteredParams = TtwfPreregisteredParams {
    front_energy_factor: 1.0,
    rewet_hysteresis_offset_k: 2.0,
};

// ---------------------------------------------------------------------------
// TT-WF history summarization (per conductor / per station)
// ---------------------------------------------------------------------------

/// Regime label of the accepted-step history (`"DB" | "NB" | "TB" | "FB" | "SP"`).
pub type TtWfRegimeLabel = TtWfRegime;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfRegimeRun {
    pub regime: TtWfRegimeLabel,
    pub from_s: f64,
    pub to_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfConductorSummary {
    pub conductor_id: String,
    pub axial_position_m: f64,
    /// First accepted time the latch is set (rewet allowed), if ever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latch_set_s: Option<f64>,
    /// First accepted time the latch clears AFTER a set, if ever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latch_clear_s: Option<f64>,
    /// Transition counts visible in the RECORDED history (chatter check).
    pub latch_set_count: u32,
    pub latch_clear_count: u32,
    /// Smooth upward crossings of the recorded fWet series (subcell front).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fWet50S")]
    pub f_wet_50_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fWet99S")]
    pub f_wet_99_s: Option<f64>,
    pub final_f_wet: f64,
    pub min_f_wet: f64,
    pub max_f_wet: f64,
    /// Compressed regime history (consecutive-equal runs).
    pub regime_runs: Vec<TtWfRegimeRun>,
}

/// Summarize one conductor's accepted-step TT-WF history (aligned 1:1 with
/// `times_s`).  Pure: no solver state is read here.
pub fn summarize_ttwf_conductor_history(
    conductor_id: &str,
    axial_position_m: f64,
    times_s: &[f64],
    h: &TtWfConductorHistory,
) -> Result<TtWfConductorSummary> {
    if h.f_wet.len() != times_s.len() || h.rewet_latched.len() != times_s.len() {
        return Err(Error::Invalid(format!(
            "summarizeTtWfConductorHistory({conductor_id}): history/time length mismatch \
(fWet {}, latch {}, times {}) — the accepted-step alignment contract is broken",
            h.f_wet.len(),
            h.rewet_latched.len(),
            times_s.len()
        )));
    }
    let mut sets = 0;
    let mut clears = 0;
    let mut latch_set_s: Option<f64> = None;
    let mut latch_clear_s: Option<f64> = None;
    for k in 1..times_s.len() {
        if !h.rewet_latched[k - 1] && h.rewet_latched[k] {
            sets += 1;
            if latch_set_s.is_none() {
                latch_set_s = Some(times_s[k]);
            }
        }
        if h.rewet_latched[k - 1] && !h.rewet_latched[k] {
            clears += 1;
            if latch_set_s.is_some() && latch_clear_s.is_none() {
                latch_clear_s = Some(times_s[k]);
            }
        }
    }
    let mut min_f = f64::INFINITY;
    let mut max_f = f64::NEG_INFINITY;
    for &f in &h.f_wet {
        if f < min_f {
            min_f = f;
        }
        if f > max_f {
            max_f = f;
        }
    }
    let mut regime_runs: Vec<TtWfRegimeRun> = Vec::new();
    for k in 0..times_s.len() {
        let r = h.regime[k];
        match regime_runs.last_mut() {
            Some(last) if last.regime == r => last.to_s = times_s[k],
            _ => regime_runs.push(TtWfRegimeRun {
                regime: r,
                from_s: times_s[k],
                to_s: times_s[k],
            }),
        }
    }
    Ok(TtWfConductorSummary {
        conductor_id: conductor_id.to_string(),
        axial_position_m,
        latch_set_s,
        latch_clear_s,
        latch_set_count: sets,
        latch_clear_count: clears,
        f_wet_50_s: threshold_crossing_time(times_s, &h.f_wet, 0.5, CrossingDirection::Above)?,
        f_wet_99_s: threshold_crossing_time(times_s, &h.f_wet, 0.99, CrossingDirection::Above)?,
        final_f_wet: h.f_wet.last().copied().unwrap_or(f64::NAN),
        min_f_wet: min_f,
        max_f_wet: max_f,
        regime_runs,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfStationFrontSummary {
    pub station: Station,
    /// Smooth time the spatially-interpolated fWet field crosses 0.5 / 0.99
    /// at the exact station coordinate (the subcell rewet-front passage
    /// diagnostic; interpolation convention identical to the wall-T
    /// extraction).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fWet50S")]
    pub f_wet_50_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fWet99S")]
    pub f_wet_99_s: Option<f64>,
}

/// One conductor's fWet series at its wall-node axial coordinate.
#[derive(Debug, Clone, PartialEq)]
pub struct FWetConductor {
    pub axial_position_m: f64,
    pub f_wet: Vec<f64>,
}

/// The default crossing levels of the front-arrival diagnostics.
pub const DEFAULT_FRONT_LEVELS: [f64; 2] = [0.5, 0.99];

/// fWet arrival at the exact NBS stations: the per-conductor fWet series are
/// attached to their wall-node axial coordinates and linearly interpolated
/// in space per time sample (same [`interpolate_trace_to_station`] convention
/// as the wall-temperature extraction), then crossed smoothly against the
/// level.  This is a MORPHOLOGY diagnostic (front passage), not a
/// temperature feature.  `levels` defaults to [`DEFAULT_FRONT_LEVELS`].
pub fn ttwf_station_front_arrivals(
    times_s: &[f64],
    conductors: &[FWetConductor],
    levels: Option<&[f64]>,
) -> Result<Vec<TtWfStationFrontSummary>> {
    let levels = levels.unwrap_or(&DEFAULT_FRONT_LEVELS);
    let xs: Vec<f64> = conductors.iter().map(|c| c.axial_position_m).collect();
    let traces: Vec<Vec<f64>> = conductors.iter().map(|c| c.f_wet.clone()).collect();
    Station::ALL
        .iter()
        .map(|&station| {
            let at_station = interpolate_trace_to_station(&xs, &traces, station_x_m(station))?;
            let mut out = TtWfStationFrontSummary {
                station,
                f_wet_50_s: None,
                f_wet_99_s: None,
            };
            for &lv in levels {
                let t =
                    threshold_crossing_time(times_s, &at_station, lv, CrossingDirection::Above)?;
                if lv == 0.5 {
                    out.f_wet_50_s = t;
                } else if lv == 0.99 {
                    out.f_wet_99_s = t;
                }
            }
            Ok(out)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Case artifact schema (ttwf-trace-case@1)
// ---------------------------------------------------------------------------

/// Mirrors the trace-baseline artifact's config echo, plus the TT-WF params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfCaseConfigEcho {
    pub fluid_name: String,
    pub segments: u32,
    pub length_m: f64,
    pub driving_pressure_pa: f64,
    pub outlet_pressure_pa: f64,
    pub outlet_temperature_k: f64,
    pub initial_temperature_k: f64,
    pub dt_s: f64,
    pub end_time_s: f64,
    /// Always `"fixed"`.
    pub time_stepping: String,
    /// Always `"upwind"`.
    pub outlet_wall_coupling: String,
    /// Always `"ofhc-copper"`.
    pub solid_properties: String,
    /// Always `"defaults (untouched)"`.
    pub closure_params: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaseSolveStatus {
    #[serde(rename = "ok")]
    Ok,
    #[serde(rename = "timeout")]
    Timeout,
    #[serde(rename = "not-converged")]
    NotConverged,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatePhFallbackCount {
    pub fresh_factory: u64,
    #[serde(rename = "propsSI")]
    pub props_si: u64,
    pub saturation_dome: u64,
    pub last_resort: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DarrHartwigValidityClamps {
    pub relin: u64,
    pub twet_crit: u64,
    pub tvap_limit: u64,
    pub front_distance: u64,
    pub regime_collapse: u64,
}

/// D-H validity guards firing INSIDE TT-WF evaluations (inherited
/// sub-correlations — counted per h-map evaluation, as for darrHartwig).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DarrHartwigCounters {
    pub validity_clamps: DarrHartwigValidityClamps,
    pub property_failure_count: u64,
    pub missing_wall_temp_count: u64,
}

/// TT-WF accepted-step counters (mapped only at commit — see
/// `openflume_core::diagnostics`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfCounters {
    pub f_wet_clamp_count: u64,
    pub latch_set_count: u64,
    pub latch_clear_count: u64,
    pub invalid_input_count: u64,
    pub energy_limiter_count: u64,
    pub supply_limiter_count: u64,
    pub not_integrated_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfCaseSolveRecord {
    pub status: CaseSolveStatus,
    pub converged: bool,
    pub aborted: bool,
    pub timed_out: bool,
    pub solve_wall_s: f64,
    pub steps: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_time_s: Option<f64>,
    pub h_floor_clamp_count: u64,
    #[serde(rename = "statePHFallbackCount")]
    pub state_ph_fallback_count: StatePhFallbackCount,
    pub darr_hartwig: DarrHartwigCounters,
    pub tt_wf: TtWfCounters,
}

/// The `method` string of every [`TtWfEnergyAudit`].
pub const TTWF_ENERGY_AUDIT_METHOD: &str = "right-rectangle (implicit-Euler-consistent), upwind boundary enthalpy fluxes; conv0→f0 wall heat treated as a boundary-reservoir sink";

/// Independent global energy audit of the solve (research plan §3.5):
/// right-rectangle (implicit-Euler-consistent) quadrature of the boundary
/// enthalpy fluxes plus the boundary-reservoir wall-heat sink vs the change
/// in stored fluid+solid energy, computed ONLY from the recorded series.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfEnergyAudit {
    /// `|ΔE_stored − ∫Φdt| / scale`, or `None` on a degenerate result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_error: Option<f64>,
    pub d_stored_fluid_j: f64,
    pub d_stored_solid_j: f64,
    pub integral_boundary_flux_j: f64,
    /// Heat absorbed by the fixed-state inlet boundary reservoir via the
    /// conv0 wall conductor (tracked-domain sink; documented bookkeeping).
    pub integral_boundary_reservoir_j: f64,
    pub scale_j: f64,
    /// Always [`TTWF_ENERGY_AUDIT_METHOD`].
    pub method: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDataPair {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDataPairWithReason {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeakRateFeature {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_s: Option<ModelDataPair>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StationCaseFeatures {
    pub onset_s: ModelDataPair,
    #[serde(rename = "crossing150KS")]
    pub crossing_150k_s: ModelDataPairWithReason,
    #[serde(rename = "crossing50KS")]
    pub crossing_50k_s: ModelDataPairWithReason,
    pub knee_s: ModelDataPairWithReason,
    #[serde(rename = "drop150to50S")]
    pub drop_150_to_50_s: ModelDataPairWithReason,
    #[serde(rename = "peakRateKperS")]
    pub peak_rate_k_per_s: PeakRateFeature,
    pub plateau_fraction: ModelDataPairWithReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnsetConventionEcho {
    pub model: String,
    pub data: String,
}

/// Per-station case record — identical shape to the trace-baseline
/// artifact's per-station record, re-declared here so this module stays
/// self-contained.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfStationCaseRecord {
    pub station: Station,
    pub quality_weight: f64,
    pub cold_tail_usable: bool,
    pub qc_flags: Vec<String>,
    pub n_samples: usize,
    pub overlap_start_s: f64,
    pub overlap_end_s: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rmse_k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mae_k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nrmse: Option<f64>,
    pub scale_k: f64,
    pub onset_convention: OnsetConventionEcho,
    pub features: StationCaseFeatures,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtwfParamsEcho {
    pub front_energy_factor: f64,
    pub rewet_hysteresis_offset_k: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PooledEcho {
    pub n_stations: usize,
    pub n_samples: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rmse_k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mae_k: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrivalEcho {
    pub station: u8,
    pub time_s: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderingEcho {
    pub arrivals: Vec<ArrivalEcho>,
    pub missing_stations: Vec<u8>,
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Front150Echo {
    pub model: OrderingEcho,
    pub data: OrderingEcho,
    pub discordant_pairs: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table6Echo {
    pub condition_id: String,
    pub experimental_s: f64,
    pub gfssp_s: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseScalarEcho {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chilldown_time_s: Option<f64>,
    pub threshold_k: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t_sat_local_k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_knee_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table6: Option<Table6Echo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStationTrace {
    pub station: Station,
    pub times_s: Vec<f64>,
    pub values_k: Vec<f64>,
}

/// Raw recorded TT-WF history of one conductor (aligned 1:1 with `times_s`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfRecordedHistory {
    pub axial_position_m: f64,
    pub f_wet: Vec<f64>,
    pub rewet_latched: Vec<bool>,
    pub regime: Vec<TtWfRegimeLabel>,
}

/// TT-WF accepted-step state histories + summaries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfArtifactBlock {
    pub times_s: Vec<f64>,
    pub per_conductor: Vec<TtWfConductorSummary>,
    pub per_station: Vec<TtWfStationFrontSummary>,
    /// Raw recorded histories for figure regeneration and audit replay.
    pub histories: IndexMap<String, TtWfRecordedHistory>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfTraceCaseArtifact {
    /// Always `"ttwf-trace-case@1"`.
    pub schema: String,
    pub commit_sha: String,
    pub measured_at: String,
    pub dataset_version: String,
    pub run_id: String,
    /// Always `"ttWf"`.
    pub closure: String,
    /// Pre-registered fixed parameters actually used (echoed; never tuned).
    pub ttwf_params: TtwfParamsEcho,
    /// TT-WF inherits the D-H LH2-fit sub-correlations; LN2 runs are a
    /// cross-fluid extrapolation (same flag convention as the baseline).
    pub cross_fluid_extrapolation: bool,
    pub config: TtWfCaseConfigEcho,
    pub solve: TtWfCaseSolveRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<TtWfEnergyAudit>,
    /// Same trace-objective block as the baseline artifact (NaN fields on a
    /// failed solve).
    pub knee_threshold_k: f64,
    pub rate_half_window_s: f64,
    pub stations: Vec<TtWfStationCaseRecord>,
    pub pooled: PooledEcho,
    pub front150: Front150Echo,
    pub scalar: CaseScalarEcho,
    pub model_station_traces: Vec<ModelStationTrace>,
    /// TT-WF accepted-step state histories + summaries (present whenever the
    /// result carries `TransientResult.tt_wf`, including partial/timeout
    /// results — histories are sliced consistently by the solver).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttwf: Option<TtWfArtifactBlock>,
}

// ---------------------------------------------------------------------------
// Campaign / comparison aggregation (run-level, protocol §6.3/§7)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignPooledRow {
    pub closure: String,
    pub runs_ok: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rmse_k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mae_k: Option<f64>,
}

/// One run of a campaign as [`pool_campaign`] sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignRunRow {
    pub run_id: String,
    pub status: String,
    pub rmse_k: Option<f64>,
    pub mae_k: Option<f64>,
}

/// Pooled-across-runs metrics for one closure — EQUAL weight per run
/// ([`aggregate_run_level_metrics`]; the same rule as the baseline report).  Only
/// runs with a defined run RMSE contribute.
pub fn pool_campaign(
    closure: &str,
    runs: &[CampaignRunRow],
    restrict_to_run_ids: Option<&[&str]>,
) -> CampaignPooledRow {
    let ok: Vec<(f64, f64)> = runs
        .iter()
        .filter(|r| {
            r.status == "ok"
                && r.rmse_k.is_some()
                && r.mae_k.is_some()
                && restrict_to_run_ids.is_none_or(|ids| ids.contains(&r.run_id.as_str()))
        })
        .map(|r| (r.rmse_k.unwrap_or(f64::NAN), r.mae_k.unwrap_or(f64::NAN)))
        .collect();
    let metrics: Vec<RunTraceMetrics> = ok
        .iter()
        .map(|&(rmse, mae)| RunTraceMetrics {
            n_stations: 0,
            n_samples: 0,
            weight_sum: 0.0,
            mse_k2: Some(rmse * rmse),
            rmse_k: Some(rmse),
            mae_k: Some(mae),
        })
        .collect();
    let agg = aggregate_run_level_metrics(&metrics);
    CampaignPooledRow {
        closure: closure.to_string(),
        runs_ok: ok.len(),
        rmse_k: agg.rmse_k,
        mae_k: agg.mae_k,
    }
}
