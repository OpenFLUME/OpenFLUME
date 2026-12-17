//! TT-WF + fluid-front trace evaluation — pure plumbing for the Phase-3B
//! FIXED-PARAMETER falsification test of the transported cryogenic-front model
//! (`openflume_core` fluid front, docs/fluid-front-transport.md) gating the
//! TT-WF dry side, against the trusted NBS-9264 digitized wall-temperature
//! corpus, compared with the FROZEN Miropolskii / Darr–Hartwig trace baseline
//! and the FROZEN ungated TT-WF evaluation — both read-only.
//!
//! ============================================================================
//! WHAT THIS IS / IS NOT
//! ============================================================================
//! - The SAME measurement pipeline as the TT-WF trace evaluation
//!   (src/validation/`ttwf_trace_evaluation`) with the closure switched to ttWf
//!   + correlation.fluidFront: true at the pre-registered defaults (C_q = 1,
//!   ΔT_h = 2 K; the front model has NO parameter at all — no transport-speed,
//!   no threshold).  NOTHING is fitted, swept, or tuned.
//! - Additional front-specific accounting: per-node accepted-step a
//!   histories, a-arrival at the exact NBS stations (spatial interpolation
//!   of the front-fraction field), the fluidFront diagnostic counters
//!   (bounds clamps / invalid inputs / commit count vs accepted steps), and
//!   a recorded-series global tracer-conservation audit.
//! - NO solver physics lives here; this module is pure extraction /
//!   summarization / comparison over solved TransientResults.
//!
//! Conventions inherited unchanged from `trace_baseline` /
//! `ttwf_trace_evaluation`: station interpolation, alignment, knee/onset/
//! rate-window conventions, QC gating, run-level pooling.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::nbs_chilldown::{Station, station_x_m};
use crate::station_interp::{
    CrossingDirection, interpolate_trace_to_station, threshold_crossing_time,
};
use crate::ttwf_trace_evaluation::{
    CaseScalarEcho, DEFAULT_FRONT_LEVELS, Front150Echo, ModelStationTrace, PooledEcho,
    TtWfArtifactBlock, TtWfCaseConfigEcho, TtWfCaseSolveRecord, TtWfEnergyAudit,
    TtWfStationCaseRecord, TtwfParamsEcho,
};
use openflume_core::js_compat::js_max;

// ---------------------------------------------------------------------------
// Fixed configuration echo (pre-registered — NEVER tuned in this study)
// ---------------------------------------------------------------------------

/// The pre-registered fluid-front configuration under test: every ttWf
/// conductor carries `correlation.fluidFront: true` and the inlet boundary
/// carries `fluidFrontInlet: 1` (cryogenic source).  The TT-WF parameters stay
/// at the pre-registered defaults (`TTWF_PREREGISTERED_PARAMS`: C_q = 1,
/// ΔT_h = 2 K) and the front model exposes NO parameter — the front moves at
/// the mass-conservation speed of the accepted flow, the gate is the fixed
/// smoothstep on \[0,1\].  Echoed into every artifact so the evaluated
/// configuration is self-describing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TtwfFluidFrontPreregistered {
    pub fluid_front: bool,
    pub fluid_front_inlet: f64,
    pub front_energy_factor: f64,
    pub rewet_hysteresis_offset_k: f64,
}

pub const TTWF_FLUID_FRONT_PREREGISTERED: TtwfFluidFrontPreregistered =
    TtwfFluidFrontPreregistered {
        fluid_front: true,
        fluid_front_inlet: 1.0,
        front_energy_factor: 1.0,
        rewet_hysteresis_offset_k: 2.0,
    };

// ---------------------------------------------------------------------------
// Front-fraction history summarization (per node / per station)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontNodeSummary {
    pub node_id: String,
    pub axial_position_m: f64,
    /// Smooth upward crossings of the recorded a series (front passage).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "a50S")]
    pub a50_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "a99S")]
    pub a99_s: Option<f64>,
    pub final_a: f64,
    pub min_a: f64,
    pub max_a: f64,
}

/// Summarize one internal node's accepted-step front-fraction history
/// (aligned 1:1 with `times_s`).  Pure: no solver state is read here.
pub fn summarize_fluid_front_node_history(
    node_id: &str,
    axial_position_m: f64,
    times_s: &[f64],
    fraction: &[f64],
) -> Result<FluidFrontNodeSummary> {
    if fraction.len() != times_s.len() {
        return Err(Error::Invalid(format!(
            "summarizeFluidFrontNodeHistory({node_id}): history/time length mismatch \
(fraction {}, times {}) — the accepted-step alignment contract is broken",
            fraction.len(),
            times_s.len()
        )));
    }
    let mut min_a = f64::INFINITY;
    let mut max_a = f64::NEG_INFINITY;
    for &a in fraction {
        if a < min_a {
            min_a = a;
        }
        if a > max_a {
            max_a = a;
        }
    }
    Ok(FluidFrontNodeSummary {
        node_id: node_id.to_string(),
        axial_position_m,
        a50_s: threshold_crossing_time(times_s, fraction, 0.5, CrossingDirection::Above)?,
        a99_s: threshold_crossing_time(times_s, fraction, 0.99, CrossingDirection::Above)?,
        final_a: fraction.last().copied().unwrap_or(f64::NAN),
        min_a,
        max_a,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontStationSummary {
    pub station: Station,
    /// Smooth time the spatially-interpolated front-fraction field crosses
    /// 0.5 / 0.99 at the exact station coordinate (the cryogenic-front
    /// passage diagnostic; same `interpolate_trace_to_station` convention as the
    /// wall-T and fWet extractions).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "a50S")]
    pub a50_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "a99S")]
    pub a99_s: Option<f64>,
}

/// One internal node's front-fraction series at its axial coordinate.
#[derive(Debug, Clone, PartialEq)]
pub struct FrontNode {
    pub axial_position_m: f64,
    pub fraction: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrontBoundaryOptions {
    pub inlet_x_m: f64,
    pub inlet_a: f64,
    pub outlet_x_m: f64,
}

/// Front-fraction arrival at the exact NBS stations.  The per-internal-node
/// a series are attached to their fluid-node axial coordinates and augmented
/// with the two boundary anchors: the inlet boundary at x = 0 held at its
/// CONFIGURED value a_bnd (constant — boundary nodes carry no state; the
/// cryogenic inlet is a Dirichlet 1) and the outflow boundary at x = L
/// carrying the upwind (last internal) node's series (pure-upwind outflow
/// convention of the transport kernel).  The augmented field is linearly
/// interpolated in space per time sample ([`interpolate_trace_to_station`]) and
/// crossed smoothly against the level.  This is a MORPHOLOGY diagnostic
/// (front passage), not a temperature feature.
pub fn fluid_front_station_arrivals(
    times_s: &[f64],
    nodes: &[FrontNode],
    opts: FrontBoundaryOptions,
    levels: Option<&[f64]>,
) -> Result<Vec<FluidFrontStationSummary>> {
    let levels = levels.unwrap_or(&DEFAULT_FRONT_LEVELS);
    // Sort by position, then augment with the boundary anchors.
    let mut sorted: Vec<&FrontNode> = nodes.iter().collect();
    sorted.sort_by(|a, b| {
        a.axial_position_m
            .partial_cmp(&b.axial_position_m)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut xs: Vec<f64> = vec![opts.inlet_x_m];
    let mut traces: Vec<Vec<f64>> = vec![vec![opts.inlet_a; times_s.len()]];
    for n in &sorted {
        xs.push(n.axial_position_m);
        traces.push(n.fraction.clone());
    }
    if let Some(last) = sorted.last()
        && last.axial_position_m < opts.outlet_x_m
    {
        xs.push(opts.outlet_x_m);
        // Upwind outflow carries the last internal node's a.
        traces.push(last.fraction.clone());
    }
    Station::ALL
        .iter()
        .map(|&station| {
            let at_station = interpolate_trace_to_station(&xs, &traces, station_x_m(station))?;
            let mut out = FluidFrontStationSummary {
                station,
                a50_s: None,
                a99_s: None,
            };
            for &lv in levels {
                let t =
                    threshold_crossing_time(times_s, &at_station, lv, CrossingDirection::Above)?;
                if lv == 0.5 {
                    out.a50_s = t;
                } else if lv == 0.99 {
                    out.a99_s = t;
                }
            }
            Ok(out)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Recorded-series global tracer-conservation audit
// ---------------------------------------------------------------------------

/// The `method` string of every [`FluidFrontTracerAudit`].
pub const FLUID_FRONT_TRACER_AUDIT_METHOD: &str = "right-rectangle (backward-Euler-consistent), upwind boundary tracer fluxes (inlet a_bnd = 1, outlet carries the upwind internal a)";

/// Independent global TRACER conservation audit (the front analogue of the
/// energy audit; docs/fluid-front-transport.md §3.1): summing the nodal BE
/// equations telescopes internal fluxes exactly, so
///
/// ```text
/// Σ_i (m_i a_i)^{n+1} − Σ_i (m_i a_i)^n = dt · (Σ_bnd in mdot·a_bnd − Σ_bnd out mdot·a_i)
/// ```
///
/// with right-rectangle (BE-consistent) quadrature.  Computed ONLY from the
/// recorded series (node densities, branch mdots, recorded a histories);
/// inlet boundary value = the configured a_bnd, outlet outflow carries the
/// upwind internal node's recorded a.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontTracerAudit {
    /// `|ΔΣ(m·a) − ∫Φ_a dt| / max(|ΔΣ|, |∫Φ|, floor)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_error: Option<f64>,
    pub d_stored_tracer_kg: f64,
    pub integral_boundary_influx_kg: f64,
    pub scale_kg: f64,
    /// Always [`FLUID_FRONT_TRACER_AUDIT_METHOD`].
    pub method: String,
}

/// An internal node of the audit: id, volume (m³), recorded density series.
#[derive(Debug, Clone, PartialEq)]
pub struct TracerAuditNode {
    pub id: String,
    pub volume_m3: f64,
    pub density: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FluidFrontTracerAuditInput {
    pub times_s: Vec<f64>,
    pub nodes: Vec<TracerAuditNode>,
    /// Recorded per-node front fraction series (aligned 1:1 with `times_s`).
    pub fraction: IndexMap<String, Vec<f64>>,
    /// Inlet branch mdot series (sign: into the domain positive).
    pub inlet_mdot: Vec<f64>,
    /// Outlet branch mdot series (sign: out of the domain positive).
    pub outlet_mdot: Vec<f64>,
    /// Axial ordering helper: node id of the LAST internal node (upwind of
    /// the outlet boundary).
    pub outlet_upwind_node_id: String,
    pub inlet_boundary_a: f64,
}

pub fn fluid_front_tracer_audit(
    input: &FluidFrontTracerAuditInput,
) -> Option<FluidFrontTracerAudit> {
    let times_s = &input.times_s;
    if times_s.len() < 2 {
        return None;
    }
    // `input.fraction[n.id]?.[k] ?? 0`: a missing series or sample reads as 0.
    let frac = |id: &str, k: usize| -> f64 {
        input
            .fraction
            .get(id)
            .and_then(|s| s.get(k))
            .copied()
            .unwrap_or(0.0)
    };
    let stored = |k: usize| -> f64 {
        let mut s = 0.0;
        for n in &input.nodes {
            s += n.volume_m3 * n.density.get(k).copied().unwrap_or(f64::NAN) * frac(&n.id, k);
        }
        s
    };
    let mut influx = 0.0;
    for k in 0..times_s.len() - 1 {
        let dt = times_s[k + 1] - times_s[k];
        let a_out = frac(&input.outlet_upwind_node_id, k + 1);
        influx += (input.inlet_mdot[k + 1] * input.inlet_boundary_a
            - input.outlet_mdot[k + 1] * a_out)
            * dt;
    }
    let d_stored = stored(times_s.len() - 1) - stored(0);
    let scale = js_max(js_max(d_stored.abs(), influx.abs()), 1e-12);
    Some(FluidFrontTracerAudit {
        relative_error: Some((d_stored - influx).abs() / scale),
        d_stored_tracer_kg: d_stored,
        integral_boundary_influx_kg: influx,
        scale_kg: scale,
        method: FLUID_FRONT_TRACER_AUDIT_METHOD.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Case artifact schema (ttwf-fluid-front-trace-case@1)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontCounters {
    pub bounds_clamp_count: u64,
    pub invalid_input_count: u64,
    pub commit_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfFluidFrontCaseSolveRecord {
    #[serde(flatten)]
    pub base: TtWfCaseSolveRecord,
    /// Accepted-step count vs commit discipline (fixed stepping ⇒ zero
    /// rejected trials; the commit count must equal the accepted steps).
    pub accepted_steps: u64,
    pub rejected_steps: u64,
    /// Fluid-front transport counters (`openflume_core::diagnostics`).
    pub fluid_front: FluidFrontCounters,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontConfigEcho {
    pub fluid_front: bool,
    pub fluid_front_inlet: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontRecordedHistory {
    pub axial_position_m: f64,
    pub fraction: Vec<f64>,
}

/// Fluid-front accepted-step state: per-node a histories, per-node and
/// per-station summaries, and the configured boundary values.  Present
/// whenever the result carries `TransientResult.fluid_front` (including
/// partial/timeout results — histories are sliced consistently).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontArtifactBlock {
    pub times_s: Vec<f64>,
    pub boundary: IndexMap<String, f64>,
    pub per_node: Vec<FluidFrontNodeSummary>,
    pub per_station: Vec<FluidFrontStationSummary>,
    pub histories: IndexMap<String, FluidFrontRecordedHistory>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfFluidFrontTraceCaseArtifact {
    /// Always `"ttwf-fluid-front-trace-case@1"`.
    pub schema: String,
    pub commit_sha: String,
    pub measured_at: String,
    pub dataset_version: String,
    pub run_id: String,
    /// Always `"ttWf+fluidFront"`.
    pub closure: String,
    /// Pre-registered fixed configuration actually used (echoed).
    pub ttwf_params: TtwfParamsEcho,
    pub fluid_front_config: FluidFrontConfigEcho,
    /// TT-WF inherits the D-H LH2-fit sub-correlations; LN2 runs are a
    /// cross-fluid extrapolation (same flag convention as the baseline).
    pub cross_fluid_extrapolation: bool,
    pub config: TtWfCaseConfigEcho,
    pub solve: TtWfFluidFrontCaseSolveRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<TtWfEnergyAudit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracer: Option<FluidFrontTracerAudit>,
    pub knee_threshold_k: f64,
    pub rate_half_window_s: f64,
    pub stations: Vec<TtWfStationCaseRecord>,
    pub pooled: PooledEcho,
    pub front150: Front150Echo,
    pub scalar: CaseScalarEcho,
    pub model_station_traces: Vec<ModelStationTrace>,
    /// TT-WF accepted-step state histories + summaries (same shape as the
    /// ungated TT-WF artifact).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttwf: Option<TtWfArtifactBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid_front: Option<FluidFrontArtifactBlock>,
}
