//! NBS-9264 digitized wall-temperature TRACE CORPUS — versioned, validated,
//! QC-annotated loader for the pre-registered study
//! "Physics-constrained data-driven closure calibration for cryogenic
//! chilldown network models" (the pre-registered calibration protocol,
//! §4.2/§4.3/§6).
//!
//! ============================================================================
//! WHAT THIS IS / IS NOT
//! ============================================================================
//! This module is the trace-data INGESTION substrate only.  It performs no
//! calibration, fits nothing, and changes no solver physics.  It turns the
//! 11 digitized NBS-9264 oscillograph figures (Figs 2–7 LH2, 10–14 LN2;
//! generated data module ./generated/nbsTraceCorpusData.ts, built by
//! scripts/build-nbs-trace-corpus.ts from the tracked CSVs) into typed,
//! validated, QC-flagged `TraceRun`s.
//!
//! `CorpusWallTempTrace` EXTENDS the pre-registered drop-in schema
//! `DigitizedWallTempTrace` (nbsChilldown.ts §"Future digitized transient
//! traces") with exact-station normalization, per-trace QC flags and a
//! provisional quality weight — so every corpus trace remains assignable to
//! the drop-in contract.  `NBS_CHILLDOWN_TRACES` in nbsChilldown.ts is left
//! untouched (backward compatibility); the run-level structure needed for
//! the §4.3 correlation policy lives here.
//!
//! ============================================================================
//! INDEPENDENCE STRUCTURE (protocol §4.3 — binding)
//! ============================================================================
//! The independent experimental unit is the physical RUN (one figure), not
//! the station trace.  The 4 station traces within a run share the dewar,
//! the inlet condition, the initial wall/line state, the fill dynamics, the
//! instrumentation and the digitization pipeline — they are CORRELATED
//! samples.  Consequently:
//!   - subsets below are run-level (`TraceRun` with 4 correlated traces);
//!   - objective aggregation (traceObjectives.ts) pools stations WITHIN a
//!     run first, then weights runs equally — one 4-station run never counts
//!     as four runs;
//!   - hold-out partitioning (future) must be by run, never by station or
//!     time window.
//!
//! ============================================================================
//! TRUSTED vs DIAGNOSTIC — assigned from the EXPERIMENTAL RECORD ALONE
//! ============================================================================
//! A run's trust level depends only on the QC of its digitized record,
//! never on how well any model reproduces it (classifying data by model
//! error would be selection on the outcome).  A run is diagnosticOnly when
//! any of its traces carries a RUN-COMPROMISING flag
//! (RUN_COMPROMISING_QC_FLAGS):
//!   - ambiguousTailAssignment: the cold tails of several stations overlap
//!     in the figure, so which tail belongs to which station cannot be
//!     recovered — the run's station-resolved cold-side features (knee,
//!     plateau, chilldown time) cannot be attributed;
//!   - preTZeroValveOpening: the valve opened before the chart's t = 0, so
//!     every timing feature of the run is shifted by an unknown 1–2 s.
//! Every other run is trusted.  Result: trusted = figs 02, 05, 10, 11, 12,
//! 13, 14 (7 runs / 28 traces, saturated AND subcooled); diagnosticOnly =
//! figs 03, 04, 06, 07 (subcooled LH2).
//! Per-trace QC flags further restrict WHICH FEATURES of a trusted trace
//! are usable (see TraceQcFlag); e.g. fig11 stns 1–3 stop before the cold
//! plateau and support front morphology but NOT endpoint / chilldown-time
//! objectives.
//!
//! (History: the subcooled runs were previously all diagnosticOnly because
//! the solver over-predicts them, with the error GROWING under axial
//! refinement; see docs/validation/chilldown-report.md for the current
//! values.  That is a
//! model result and is now reported as one, not used to exclude data.)
//!
//! ============================================================================
//! QUALITY-WEIGHT POLICY (PROVISIONAL — not a formal uncertainty model)
//! ============================================================================
//! `quality_weight` is a transparent, documented heuristic derived from the
//! QC flags and original-marker counts (see TRACE_QUALITY_WEIGHT_POLICY):
//!   base 1.0;
//!   ×0.5  if the trace is dominated by drawn-line reconstruction
//!         (fewer than SPARSE_MARKER_THRESHOLD = 8 original markers);
//!   ×0.5  if the trace crosses a flagged ambiguous/curve-crossing region;
//!   ×0.75 if it contains a flagged oscillatory / low-confidence segment;
//!   floor 0.25.
//! Truncated cold tails do NOT reduce the in-window weight — instead the
//! cold-side FEATURES (50 K crossing, knee, plateau, drop duration) are
//! categorically unavailable for that trace (`coldTailUsable: false`).
//! This is a provisional quality policy for weighting, explicitly NOT a
//! formal uncertainty model; the formal likelihood is a protocol §6.4
//! downstream task.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::data::{
    LiquidState, NBS9264_TRACE_DATASET_VERSION, RawTraceRunData, RunFluid, nbs9264_source_files,
    nbs9264_source_hash_sha256, nbs9264_total_samples, nbs9264_trace_run_data,
};
use crate::error::{Error, Result};
use crate::nbs_chilldown::{
    ChilldownFluid, DigitizedWallTempTrace, EstimatedUncertainty, InletCondition,
    NBS_CHILLDOWN_RIG, Station, TraceProvenance, nbs_chilldown_data,
};
use openflume_core::fluids::real_fluid::js_to_fixed;
use openflume_core::js_compat::{js_max, js_number_to_string};

// ---------------------------------------------------------------------------
// Dataset version / provenance
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct TraceDataset {
    /// Corpus semver — bump on curated-structure change.
    pub version: &'static str,
    /// SHA-256 over the source CSVs, computed from the embedded copies (the
    /// TypeScript hash is pinned in `tests/nbs_trace_corpus.rs`).
    pub source_hash_sha256: String,
    pub source_files: Vec<&'static str>,
    pub total_samples: usize,
    pub generator: &'static str,
    pub runs_metadata_csv: &'static str,
    pub source_doc: &'static str,
    pub digitized_on: &'static str,
}

pub fn nbs_trace_dataset() -> TraceDataset {
    TraceDataset {
        version: NBS9264_TRACE_DATASET_VERSION,
        source_hash_sha256: nbs9264_source_hash_sha256(),
        source_files: nbs9264_source_files(),
        total_samples: nbs9264_total_samples(),
        // The TypeScript value was "scripts/build-nbs-trace-corpus.ts (npm
        // run gen:trace-corpus)"; the Rust port embeds and parses the CSVs.
        generator: "openflume_validation::data (embedded CSVs; port of scripts/build-nbs-trace-corpus.ts)",
        runs_metadata_csv: "validation/data/digitized/chilldown/nbs9264_runs_metadata.csv",
        source_doc: NBS_TRACE_SOURCE_DOC,
        digitized_on: "2026-08-13 hand-clicked gold markers (user-verified), promoted to the \
canonical CSVs — supersedes the 2026-08-04/05 auto digitization",
    }
}

const NBS_TRACE_SOURCE_DOC: &str =
    "NBS-9264 / NASA-CR-81338 (Brennan et al. 1966), NTRS 19670007291";

// ---------------------------------------------------------------------------
// Station normalization + provenance guard
// ---------------------------------------------------------------------------

/// Rounded station positions (m) as printed in the figure CSVs — the
/// report-rounded forms of the exact 20/80/141/198 ft geometry
/// (`NBS_CHILLDOWN_RIG.stations`).  Index order = station id 1..4.
pub const CANONICAL_STATION_SOURCE_M: [f64; 4] = [6.1, 24.4, 43.0, 60.4];

/// KNOWN-BAD station annotation found in the external raw-data catalog and
/// in `brennan1966_nbs9264_inlet_restriction_results.csv`:
/// "~20, 60, 100, 140 ft".  Both primary sources (AIAA 2015-3850 §4.3 and
/// NBS-9264 Fig. 1) agree on 20/80/141/198 ft.  The inlet-restriction CSV is
/// a scalar surge-pressure table (no transients) and must NEVER enter the
/// trace corpus; this guard makes that structural rather than accidental.
pub const NBS9264_KNOWN_BAD_STATION_FT: [f64; 4] = [20.0, 60.0, 100.0, 140.0];

/// Files that may not contribute traces to the corpus (provenance blocklist).
pub const NBS_TRACE_CORPUS_BLOCKED_SOURCES: [&str; 1] =
    ["brennan1966_nbs9264_inlet_restriction_results.csv"];

/// Map a CSV station position (m) to an NBS station id (1–4).
/// Accepts ONLY the canonical rounded set (6.1/24.4/43.0/60.4 m within
/// 0.05 m) — anything else (e.g. the known-bad 20/60/100/140 ft list, whose
/// 60/100/140 ft entries are 18.288/30.48/42.672 m) is an error.
pub fn station_id_from_source_m(source_m: f64) -> Result<Station> {
    for (i, c) in CANONICAL_STATION_SOURCE_M.iter().enumerate() {
        if (c - source_m).abs() < 0.05 {
            return Ok(Station::ALL[i]);
        }
    }
    Err(Error::Invalid(format!(
        "stationIdFromSourceM: {} m is not a canonical rounded NBS-9264 \
station position ({} m = 20/80/141/198 ft).  Refusing to import — check for the known-bad \
\"~20/60/100/140 ft\" station annotation (audit finding).",
        js_number_to_string(source_m),
        CANONICAL_STATION_SOURCE_M
            .map(js_number_to_string)
            .join(" / ")
    )))
}

// ---------------------------------------------------------------------------
// QC flags and quality weights
// ---------------------------------------------------------------------------

/// Per-trace QC flags.  Each flag is curated from the digitizer's own CSV
/// header / digitization log (citations in `TRACE_QC_SPEC` below) and
/// cross-checked against the data by [`validate_trace_corpus`] where possible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TraceQcFlag {
    /// Trace ends before the cold plateau: frame-edge truncation or the drawn
    /// curve simply stops.  Cold-side features (50 K crossing, knee, plateau,
    /// drop duration, chilldown time) are UNAVAILABLE for this trace; early /
    /// mid-front morphology remains usable.
    TruncatedColdTail,
    /// Cold tails of multiple stations overlap on the scan and marker
    /// assignment is ambiguous — per-station endpoint values untrustworthy.
    AmbiguousTailAssignment,
    /// Trace passes through a curve-crossing region that NBS itself flags as
    /// measurement error (low-T crossings) or the digitizer flags as
    /// ambiguous (close knees).
    CurveCrossingRegion,
    /// Fewer than [`SPARSE_MARKER_THRESHOLD`] original markers — the trace is
    /// mostly drawn-line (line-walker) reconstruction.
    SparseOriginalMarkers,
    /// Valve opened ~1–2 s BEFORE t=0 (fig06): absolute time origin shifted.
    PreTZeroValveOpening,
    /// Oscillatory segment noted by CRTech (fig14 stn1, ~30–60 s).
    OscillatorySegment,
    /// Warm initial flat was reconstructed: overlapping station flats erased
    /// by the digitizer and a physical flat prepended from 0 to drop start.
    WarmFlatReconstructed,
    /// Other digitizer-flagged low-confidence region (e.g. fig07 warm marker stack).
    LowConfidenceRegion,
}

/// Below this original-marker count a trace is line-walker dominated.
pub const SPARSE_MARKER_THRESHOLD: u32 = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceQc {
    pub flags: Vec<TraceQcFlag>,
    /// Whether cold-side features (50 K crossing, knee, plateau fraction,
    /// 150→50 K drop duration, chilldown time) may be computed from this
    /// trace.  False ⇒ those features are reported UNAVAILABLE, never
    /// extrapolated or invented.
    pub cold_tail_usable: bool,
    /// Curated provenance notes (digitization-log citations).
    pub notes: Vec<String>,
}

/// Provisional quality-weight policy (see module header).  Deterministic
/// function of the QC flags — documented, not fitted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceQualityWeightPolicy {
    pub base: f64,
    pub sparse_markers_factor: f64,
    pub ambiguous_or_crossing_factor: f64,
    pub oscillatory_or_low_confidence_factor: f64,
    pub floor: f64,
}

pub const TRACE_QUALITY_WEIGHT_POLICY: TraceQualityWeightPolicy = TraceQualityWeightPolicy {
    base: 1.0,
    sparse_markers_factor: 0.5,
    ambiguous_or_crossing_factor: 0.5,
    oscillatory_or_low_confidence_factor: 0.75,
    floor: 0.25,
};

pub fn trace_quality_weight(qc: &TraceQc) -> f64 {
    use TraceQcFlag::*;
    let p = TRACE_QUALITY_WEIGHT_POLICY;
    let has = |f| qc.flags.contains(&f);
    let mut w = p.base;
    if has(SparseOriginalMarkers) {
        w *= p.sparse_markers_factor;
    }
    if has(AmbiguousTailAssignment) || has(CurveCrossingRegion) {
        w *= p.ambiguous_or_crossing_factor;
    }
    if has(OscillatorySegment) || has(LowConfidenceRegion) {
        w *= p.oscillatory_or_low_confidence_factor;
    }
    js_max(p.floor, w)
}

// ---------------------------------------------------------------------------
// Corpus trace / run types
// ---------------------------------------------------------------------------

/// One digitized station trace with full provenance.  Extends the
/// pre-registered drop-in schema [`DigitizedWallTempTrace`] (nbs_chilldown)
/// — [`CorpusWallTempTrace::as_drop_in`] gives the base record, so a corpus
/// trace can be used anywhere that schema is accepted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CorpusWallTempTrace {
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition_id: Option<String>,
    pub station: Station,
    pub times_s: Vec<f64>,
    pub wall_temps_k: Vec<f64>,
    pub provenance: TraceProvenance,
    pub digitization_method: String,
    pub estimated_uncertainty: EstimatedUncertainty,
    /// Rounded station position exactly as printed in the source CSV (provenance).
    pub station_source_m: f64,
    /// Exact NBS station coordinate (m), from `NBS_CHILLDOWN_RIG` (20/80/141/198 ft).
    pub station_exact_m: f64,
    pub sample_count: usize,
    /// Hand-clicked gold marker count as reported in the CSV header.  The CSV
    /// rows are a UNIFORM RESAMPLE of the marker chain (linear interpolation
    /// between markers): sample-level marker origin is not recoverable from
    /// the resampled CSVs, so the marker count is the preserved provenance
    /// for "original points vs interpolated resample".
    pub original_marker_count: u32,
    /// Uniform resample step of the digitizer (s).
    pub resample_dt_s: f64,
    pub qc: TraceQc,
    /// Provisional quality weight in \[0.25, 1\] — see [`TRACE_QUALITY_WEIGHT_POLICY`].
    pub quality_weight: f64,
}

impl CorpusWallTempTrace {
    /// The pre-registered drop-in record this trace extends.
    pub fn as_drop_in(&self) -> DigitizedWallTempTrace {
        DigitizedWallTempTrace {
            run_id: self.run_id.clone(),
            condition_id: self.condition_id.clone(),
            station: self.station,
            times_s: self.times_s.clone(),
            wall_temps_k: self.wall_temps_k.clone(),
            provenance: self.provenance.clone(),
            digitization_method: self.digitization_method.clone(),
            estimated_uncertainty: self.estimated_uncertainty.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TraceCalibrationTier {
    Trusted,
    DiagnosticOnly,
}

/// QC flags that compromise a whole run (see the module header): any trace
/// carrying one makes the run diagnosticOnly.  The remaining flags restrict
/// features or weights of the individual trace only.
pub const RUN_COMPROMISING_QC_FLAGS: [TraceQcFlag; 2] = [
    TraceQcFlag::AmbiguousTailAssignment,
    TraceQcFlag::PreTZeroValveOpening,
];

/// Run trust level from the QC flags of its traces (record only).
pub fn run_tier_from_qc<'a>(traces: impl IntoIterator<Item = &'a TraceQc>) -> TraceCalibrationTier {
    if traces.into_iter().any(|qc| {
        qc.flags
            .iter()
            .any(|f| RUN_COMPROMISING_QC_FLAGS.contains(f))
    }) {
        TraceCalibrationTier::DiagnosticOnly
    } else {
        TraceCalibrationTier::Trusted
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrivingPressureAtm {
    pub atm: f64,
    pub pa: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceRunProvenance {
    pub source_doc: String,
    pub figure: String,
    pub page: u32,
    pub source_file: String,
    pub citation: String,
}

/// One physical NBS-9264 experimental run (one figure) — the INDEPENDENT
/// unit for weighting and hold-out (protocol §4.3).  Its 4 station traces
/// are correlated samples of the same event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceRun {
    /// `nbs9264-figNN`.
    pub run_id: String,
    /// `Fig. NN`.
    pub figure: String,
    pub pdf_page: u32,
    /// Table-6 condition cross-reference (`nbs_chilldown` point id) where the
    /// run corresponds to a Table-6 row.  figs 10/11 (sat LN2 at 2.5/3.4 atm)
    /// have NO Table-6 counterpart (Table 6 sat LN2 starts at 4.2 atm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition_id: Option<String>,
    pub fluid: RunFluid,
    pub inlet_condition: LiquidState,
    pub driving_pressure: DrivingPressureAtm,
    /// Inlet liquid temperature (K): Tsat(P_drive) for saturated runs.
    pub inlet_liquid_temp_k: f64,
    /// `Trusted` — no run-compromising QC flag ([`run_tier_from_qc`]).
    /// `DiagnosticOnly` — the record itself is compromised (ambiguous tail
    /// assignment or unknown time origin); these traces support morphology
    /// diagnosis only and are excluded from any fit by default.
    pub calibration_tier: TraceCalibrationTier,
    pub time_span_s: f64,
    pub resample_dt_s: f64,
    /// The 4 correlated station traces, ordered by station id 1..4.
    pub traces: [CorpusWallTempTrace; 4],
    pub provenance: TraceRunProvenance,
    /// Digitizer "Figure flags:" text, verbatim from the CSV header.
    pub figure_flags_text: String,
}

// ---------------------------------------------------------------------------
// Curated per-trace QC spec — THE audit trail.
// Every entry cites the digitizer's CSV header (quoted in figureFlagsText).
// Adding a run/trace REQUIRES a curated entry here (the loader errors on
// missing or superfluous keys).
// ---------------------------------------------------------------------------

fn qc(
    key: &'static str,
    flags: &[TraceQcFlag],
    cold_tail_usable: bool,
    notes: &[&str],
) -> (&'static str, TraceQc) {
    (
        key,
        TraceQc {
            flags: flags.to_vec(),
            cold_tail_usable,
            notes: notes.iter().map(|s| (*s).to_string()).collect(),
        },
    )
}

/// The curated QC of every corpus trace, keyed `runId/stnN`.
pub fn trace_qc_spec() -> &'static [(&'static str, TraceQc)] {
    static SPEC: OnceLock<Vec<(&'static str, TraceQc)>> = OnceLock::new();
    SPEC.get_or_init(|| {
        use TraceQcFlag as F;
        vec![
        // QC RE-AUDIT 2026-08-13 (clicker-gold promotion): the hand-clicked gold
        // markers (user-verified) resolved the auto-digitizer artifacts — the
        // warm-flat erasure/prepend (real warm markers clicked on every figure),
        // the fig07 warm marker-stack ambiguity, fig10 stn4's frame-line
        // truncation, fig11's over-dense chained counts, fig12 stn3/4 sparsity,
        // and fig13's spurious t~55–60 s crossing.  Flags below keep ONLY what
        // remains true of the clicked data: physical low-T crossings, pre-t=0
        // valve opening, the fig14 stn1 oscillation, genuinely early record
        // ends, and cold tails that still overlap in the figure itself.

        // ---- fig02 (sat LH2 5.1 atm) — TRUSTED ----
        // Clicker gold: warm flats clicked from t=0 (no frame-corner loss);
        // stn3/4 knees still cross at t~66 s (low-T crossing, report sec.3.1);
        // stn4 tail fully clicked to 80 s / 25.5 K.
          qc(
            "nbs9264-fig02/stn1",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig02/stn2",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig02/stn3",
            &[F::CurveCrossingRegion],
            true,
            &[
            "Knee crosses stn4 at t~66 s in the hand-clicked gold data (low-T crossing; report sec.3.1: measurement error).",
        ],
        ),
          qc(
            "nbs9264-fig02/stn4",
            &[F::CurveCrossingRegion],
            true,
            &[
            "Knee crosses stn3 at t~66 s (low-T crossing); full tail hand-clicked to 80 s / 25.5 K.",
        ],
        ),

        // ---- fig03 (sub LH2 2.5 atm) — diagnostic ----
        // Clicker gold: real warm markers clicked at t=0 (no flat reconstruction).
        // Cold tails (~10–30 K) of ALL stations still overlap with low-T
        // crossings t~100–143 s in the clicked data — endpoints untrustworthy.
          qc(
            "nbs9264-fig03/stn1",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Cold tails (~10–30 K) of all 4 stations overlap with low-T crossings t~100–143 s even in the hand-clicked gold data — per-station tail endpoints untrustworthy.",
        ],
        ),
          qc(
            "nbs9264-fig03/stn2",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Cold-tail overlap with low-T crossings t~100–143 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig03/stn3",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Cold-tail overlap with low-T crossings t~100–143 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig03/stn4",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Cold-tail overlap with low-T crossings t~100–143 s (clicker gold).",
        ],
        ),

        // ---- fig04 (sub LH2 4.2 atm) — diagnostic ----
        // Clicker gold: tails of stns 1–3 still overlap ~22–35 K t~24–60 s;
        // stn4 plunges across stn3 at t~73 s to ~17.8 K (below the 19.5 K inlet —
        // report low-T measurement-error region) but runs to the figure end.
          qc(
            "nbs9264-fig04/stn1",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Cold tails (~22–35 K) of stns 1–3 overlap t~24–60 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig04/stn2",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Cold-tail overlap t~24–60 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig04/stn3",
            &[F::AmbiguousTailAssignment, F::CurveCrossingRegion],
            false,
            &[
            "Cold-tail overlap t~24–60 s; stn4 crosses below stn3 at t~73 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig04/stn4",
            &[F::CurveCrossingRegion],
            true,
            &[
            "Crosses below stn3 at t~73 s down to ~17.8 K — low-T crossing (report sec.3.1 measurement-error region); runs to the figure end (75 s).",
        ],
        ),

        // ---- fig05 (sub LH2 5.9 atm) — diagnostic ----
        // Clicker gold: stn3/4 knees remain within ~1 K t~55–65 s and share the
        // clicked tail markers at t=59–60 s; both tails now fully clicked to the
        // figure end (65 s; stn4 reaches ~23 K).
          qc(
            "nbs9264-fig05/stn1",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig05/stn2",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig05/stn3",
            &[F::CurveCrossingRegion],
            true,
            &[
            "stn3/4 knees within ~1 K t~55–65 s and share clicked tail markers at t=59–60 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig05/stn4",
            &[F::CurveCrossingRegion],
            true,
            &[
            "Close knees with stn3 t~55–65 s; tail fully hand-clicked to 65 s / 23.4 K (no longer drawn-line only).",
        ],
        ),

        // ---- fig06 (sub LH2 7.6 atm) — diagnostic ----
        // Clicker gold CONFIRMS stn1 already dropping at t=0 (273 K vs ~296 K
        // siblings) — valve opened ~1–2 s before t=0 (CRTech note); all four
        // tails converge to the same ~35 K band at t~42–44 s.
          qc(
            "nbs9264-fig06/stn1",
            &[F::PreTZeroValveOpening, F::AmbiguousTailAssignment],
            false,
            &[
            "Already dropping at t=0 (273 K vs ~296 K siblings) — valve opened ~1–2 s before t=0 (CRTech note; clicker gold confirms).",
            "All four cold tails converge to the same ~35 K band at t~42–44 s — tail endpoints untrustworthy.",
        ],
        ),
          qc(
            "nbs9264-fig06/stn2",
            &[F::PreTZeroValveOpening, F::AmbiguousTailAssignment],
            false,
            &[
            "Cold tails converge ~35 K t~42–44 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig06/stn3",
            &[F::PreTZeroValveOpening, F::AmbiguousTailAssignment],
            false,
            &[
            "Cold tails converge ~35 K t~42–44 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig06/stn4",
            &[F::PreTZeroValveOpening, F::AmbiguousTailAssignment],
            false,
            &[
            "Cold tails converge ~35 K t~42–44 s (clicker gold).",
        ],
        ),

        // ---- fig07 (sub LH2 11 atm) — diagnostic ----
        // Clicker gold resolved the auto-pipeline warm marker-stack ambiguity
        // (clean warm flats clicked).  Tails still converge ~20–34 K at t~26–28 s
        // with stn4 crossing below stns 1–3 near t~26 s — endpoints untrustworthy.
          qc(
            "nbs9264-fig07/stn1",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Tails converge ~20–34 K at t~26–28 s; stn4 crosses below stns 1–3 near t~26 s (clicker gold) — tail endpoints untrustworthy.",
        ],
        ),
          qc(
            "nbs9264-fig07/stn2",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Tail convergence ~20–34 K t~26–28 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig07/stn3",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Tail convergence ~20–34 K t~26–28 s (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig07/stn4",
            &[F::AmbiguousTailAssignment],
            false,
            &[
            "Crosses below stns 1–3 near t~26 s into the shared ~20–34 K tail band (clicker gold).",
        ],
        ),

        // ---- fig10 (sat LN2 2.5 atm) — TRUSTED ----
        // Clicker gold: NO stn3/4 low-T crossing (auto-pipeline chaining
        // artifact — resolved); stn4 clicked THROUGH the former t=240 frame-line
        // truncation down to ~98 K at the 250 s figure edge.  All four traces
        // reach the cold-plateau region; no flags remain.
          qc(
            "nbs9264-fig10/stn1",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig10/stn2",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig10/stn3",
            &[],
            true,
            &[
            "No stn3/4 low-T crossing in the hand-clicked gold data — the auto-pipeline crossing t~150–170 s was a chaining artifact (clicker promotion 2026-08).",
        ],
        ),
          qc(
            "nbs9264-fig10/stn4",
            &[],
            true,
            &[
            "Hand-clicked through the former t=240 s frame-line truncation to ~98 K at the 250 s figure edge; knee (t~235–245 s) steep but fully resolved (clicker gold).",
        ],
        ),

        // ---- fig11 (sat LN2 3.4 atm) — TRUSTED ----
        // Clicker gold: stn1,2 drawn traces still stop ~130 s, stn3 ~175 s
        // (before the cold plateau); only stn4 runs to ~240 s / 85.6 K.
          qc(
            "nbs9264-fig11/stn1",
            &[F::TruncatedColdTail],
            false,
            &[
            "Drawn trace stops at 130 s / ~95 K, before the cold plateau (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig11/stn2",
            &[F::TruncatedColdTail],
            false,
            &[
            "Drawn trace stops at 130 s / ~97 K, before the cold plateau (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig11/stn3",
            &[F::TruncatedColdTail],
            false,
            &[
            "Trace stops ~175 s at ~105 K, before the cold plateau (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig11/stn4",
            &[],
            true,
            &[
            "Only station reaching ~240 s (85.6 K, at the cold plateau); CRTech extrapolated this tail in their own arrays.",
        ],
        ),

        // ---- fig12 (sat LN2 5.9 atm) — TRUSTED ----
        // Clicker gold: 14/21/27/24 markers (no longer sparse); stn4 fully
        // clicked through its late drop (t~105–130 s) to ~86 K — at/below the
        // ~96 K inlet saturation temperature.  No flags remain.
          qc(
            "nbs9264-fig12/stn1",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig12/stn2",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig12/stn3",
            &[],
            true,
            &[
            "Runs to the figure end (130 s) at ~104 K with the knee crossed — no longer sparse (27 hand-clicked markers).",
        ],
        ),
          qc(
            "nbs9264-fig12/stn4",
            &[],
            true,
            &[
            "Fully hand-clicked (24 markers): late drop t~105–130 s to ~86 K — no longer sparse/truncated (clicker promotion 2026-08).",
        ],
        ),

        // ---- fig13 (sub LN2 4.2 atm) — diagnostic ----
        // Clicker gold: the t~55–60 s "crossings" were an auto-pipeline chaining
        // artifact — stations are cleanly separated in the clicked data.  stn1
        // still stops short (~40 s / ~88 K), stn2 ~101 s / ~95 K.
          qc(
            "nbs9264-fig13/stn1",
            &[F::TruncatedColdTail],
            false,
            &[
            "Stops short: record ends 40 s / ~88 K vs the 132 s figure span (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig13/stn2",
            &[F::TruncatedColdTail],
            false,
            &[
            "Stops short: record ends 101 s / ~95 K (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig13/stn3",
            &[],
            true,
            &[
            "No t~55–60 s crossing in the hand-clicked gold data — auto-pipeline chaining artifact resolved (clicker promotion 2026-08).",
        ],
        ),
          qc(
            "nbs9264-fig13/stn4",
            &[],
            true,
            &[
            "Runs to the figure end (132 s) at ~79 K, near the ~76 K inlet temperature.",
        ],
        ),

        // ---- fig14 (sub LN2 5.9 atm) — diagnostic ----
        // Clicker gold CONFIRMS the stn1 oscillation ~25–60 s (CRTech note);
        // stn1,2 still stop short (~65 s, at ~82 / ~104 K).
          qc(
            "nbs9264-fig14/stn1",
            &[F::OscillatorySegment, F::TruncatedColdTail],
            false,
            &[
            "Oscillatory segment ~25–60 s confirmed in the hand-clicked gold data (CRTech note); record stops at 65 s / ~82 K.",
        ],
        ),
          qc(
            "nbs9264-fig14/stn2",
            &[F::TruncatedColdTail],
            false,
            &[
            "Stops short: record ends 65 s / ~104 K (clicker gold).",
        ],
        ),
          qc(
            "nbs9264-fig14/stn3",
            &[],
            true,
            &[],
        ),
          qc(
            "nbs9264-fig14/stn4",
            &[],
            true,
            &[],
        ),
        ]
    })
}

fn qc_for(key: &str) -> Option<&'static TraceQc> {
    trace_qc_spec()
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, q)| q)
}

// ---------------------------------------------------------------------------
// Table-6 condition cross-references (run-level; verified against
// the Table-6 data pressures at load — see `build_trace_runs`).
// ---------------------------------------------------------------------------

const CONDITION_ID_BY_RUN: [(&str, Option<&str>); 11] = [
    ("nbs9264-fig02", Some("satLH2-P74.97")), // 5.1 atm = 74.95 psia ≈ 74.97 psia
    ("nbs9264-fig03", Some("subLH2-P36.75")), // 2.5 atm = 36.74 psia
    ("nbs9264-fig04", Some("subLH2-P61.74")), // 4.2 atm
    ("nbs9264-fig05", Some("subLH2-P86.73")), // 5.9 atm
    ("nbs9264-fig06", Some("subLH2-P111.72")), // 7.6 atm
    ("nbs9264-fig07", Some("subLH2-P161.7")), // 11.0 atm
    ("nbs9264-fig10", None),                  // sat LN2 2.5 atm — no Table-6 sat row below 4.2 atm
    ("nbs9264-fig11", None),                  // sat LN2 3.4 atm — no Table-6 sat row below 4.2 atm
    ("nbs9264-fig12", Some("satLN2-P86.73")), // 5.9 atm
    ("nbs9264-fig13", Some("subLN2-P61.74")), // 4.2 atm
    ("nbs9264-fig14", Some("subLN2-P86.73")), // 5.9 atm
];

const CITATION: &str = "Brennan, J.A., Brentari, E.G., Smith, R.V., Steward, W.G., 'Cooldown of \
Cryogenic Transfer Lines - An Experimental Report', NBS Report 9264 \
(NASA-CR-81338), Nov 7, 1966; NTRS 19670007291";

const DIGITIZATION_METHOD: &str = "hand-clicked gold markers (2026-08, user-verified; integer-second click \
times, duplicate times averaged) + linear-interp uniform resample";

const UNCERTAINTY_NOTE: &str = "Marker-center localization band (digitizer estimate); between \
markers the drawn line is interpolated linearly — steep knees \
may deviate ~2–5 K (CSV header).  Distinct from the NBS \
instrument caveats (nbsChilldown.ts header).";

fn build_trace_runs(raw: &[RawTraceRunData]) -> Result<Vec<TraceRun>> {
    let mut runs = Vec::with_capacity(raw.len());
    for r in raw {
        let Some((_, condition_id)) = CONDITION_ID_BY_RUN.iter().find(|(id, _)| *id == r.run_id)
        else {
            return Err(Error::Data(format!(
                "nbsTraceCorpus: no curated conditionId entry for {}",
                r.run_id
            )));
        };
        let condition_id = condition_id.map(str::to_string);
        // Cross-check the Table-6 cross-reference (fluid, condition, pressure).
        if let Some(cid) = &condition_id {
            let Some(pt) = nbs_chilldown_data().iter().find(|p| &p.id == cid) else {
                return Err(Error::Data(format!(
                    "nbsTraceCorpus: conditionId {cid} not in NBS_CHILLDOWN_DATA"
                )));
            };
            let fluid_ok = matches!(
                (pt.fluid, r.fluid),
                (ChilldownFluid::Lh2, RunFluid::Lh2) | (ChilldownFluid::Ln2, RunFluid::Ln2)
            );
            let state_ok = matches!(
                (pt.inlet_condition, r.liquid_state),
                (InletCondition::Saturated, LiquidState::Saturated)
                    | (InletCondition::Subcooled, LiquidState::Subcooled)
            );
            if !fluid_ok || !state_ok {
                return Err(Error::Data(format!(
                    "nbsTraceCorpus: {} condition {cid} fluid/state mismatch",
                    r.run_id
                )));
            }
            let rel_err = (pt.driving_pressure.pa - r.p_drive_pa).abs() / r.p_drive_pa;
            if rel_err > 0.01 {
                return Err(Error::Data(format!(
                    "nbsTraceCorpus: {} ({} Pa) vs {cid} ({} Pa) pressure mismatch {} %",
                    r.run_id,
                    js_number_to_string(r.p_drive_pa),
                    js_number_to_string(pt.driving_pressure.pa),
                    js_to_fixed(rel_err * 100.0, 2)
                )));
            }
        }

        let mut traces = Vec::with_capacity(4);
        for (i, st) in r.stations.iter().enumerate() {
            let station = station_id_from_source_m(st.source_m)?;
            let spec_key = format!("{}/stn{}", r.run_id, station.id());
            let Some(qc_spec) = qc_for(&spec_key) else {
                return Err(Error::Data(format!(
                    "nbsTraceCorpus: no curated TRACE_QC_SPEC entry for {spec_key}"
                )));
            };
            // Derived-consistency check: the sparse-marker flag must agree with
            // the digitizer's marker count (so the flag can't silently drift).
            let is_sparse = r.markers_per_station[i] < SPARSE_MARKER_THRESHOLD;
            if is_sparse != qc_spec.flags.contains(&TraceQcFlag::SparseOriginalMarkers) {
                return Err(Error::Data(format!(
                    "nbsTraceCorpus: {spec_key} marker count {} inconsistent with curated \
sparseOriginalMarkers flag",
                    r.markers_per_station[i]
                )));
            }
            traces.push(CorpusWallTempTrace {
                run_id: r.run_id.clone(),
                condition_id: condition_id.clone(),
                station,
                times_s: st.times_s.clone(),
                wall_temps_k: st.wall_temps_k.clone(),
                provenance: TraceProvenance {
                    source_doc: NBS_TRACE_SOURCE_DOC.to_string(),
                    figure: r.figure.clone(),
                    page: Some(r.pdf_page),
                },
                digitization_method: DIGITIZATION_METHOD.to_string(),
                estimated_uncertainty: EstimatedUncertainty {
                    time_s: Some(r.unc_time_s),
                    temp_k: Some(r.unc_temp_k),
                    notes: Some(vec![UNCERTAINTY_NOTE.to_string()]),
                },
                station_source_m: st.source_m,
                station_exact_m: NBS_CHILLDOWN_RIG.stations[station.index()].x_m,
                sample_count: st.times_s.len(),
                original_marker_count: r.markers_per_station[i],
                resample_dt_s: r.resample_dt_s,
                qc: qc_spec.clone(),
                quality_weight: trace_quality_weight(qc_spec),
            });
        }

        let calibration_tier = run_tier_from_qc(traces.iter().map(|t| &t.qc));
        let traces: [CorpusWallTempTrace; 4] = traces
            .try_into()
            .map_err(|_| Error::Data("nbsTraceCorpus: a run does not have 4 stations".into()))?;
        runs.push(TraceRun {
            run_id: r.run_id.clone(),
            figure: r.figure.clone(),
            pdf_page: r.pdf_page,
            condition_id,
            fluid: r.fluid,
            inlet_condition: r.liquid_state,
            driving_pressure: DrivingPressureAtm {
                atm: r.p_drive_atm,
                pa: r.p_drive_pa,
            },
            inlet_liquid_temp_k: r.t_inlet_k,
            calibration_tier,
            time_span_s: r.time_span_s,
            resample_dt_s: r.resample_dt_s,
            traces,
            provenance: TraceRunProvenance {
                source_doc: NBS_TRACE_SOURCE_DOC.to_string(),
                figure: r.figure.clone(),
                page: r.pdf_page,
                source_file: r.source_file.clone(),
                citation: CITATION.to_string(),
            },
            figure_flags_text: r.figure_flags_text.clone(),
        });
    }
    Ok(runs)
}

// ---------------------------------------------------------------------------
// Corpus validation (runs when the corpus is first built — fail fast, never
// silently).
// ---------------------------------------------------------------------------

pub fn validate_trace_corpus(runs: &[TraceRun]) -> Result<()> {
    let v = |msg: String| Error::Data(format!("validateTraceCorpus: {msg}"));
    let mut run_ids = BTreeSet::new();
    for run in runs {
        if !run_ids.insert(run.run_id.as_str()) {
            return Err(v(format!("duplicate runId {}", run.run_id)));
        }
        if NBS_TRACE_CORPUS_BLOCKED_SOURCES.contains(&run.provenance.source_file.as_str()) {
            return Err(v(format!(
                "{} sourced from blocked file {} (known-bad \"~20/60/100/140 ft\" station annotation)",
                run.run_id, run.provenance.source_file
            )));
        }
        let mut seen_stations = BTreeSet::new();
        for tr in &run.traces {
            let label = format!("{} stn{}", run.run_id, tr.station.id());
            if !seen_stations.insert(tr.station) {
                return Err(v(format!(
                    "{} duplicate station {}",
                    run.run_id,
                    tr.station.id()
                )));
            }
            // Station positions: exact NBS geometry + canonical rounded source.
            let exact = NBS_CHILLDOWN_RIG.stations[tr.station.index()].x_m;
            if tr.station_exact_m != exact {
                return Err(v(format!(
                    "{label} exact position {} != NBS rig {}",
                    js_number_to_string(tr.station_exact_m),
                    js_number_to_string(exact)
                )));
            }
            // Re-runs the provenance guard (errors on the known-bad station list).
            station_id_from_source_m(tr.station_source_m)?;
            if tr.times_s.len() != tr.wall_temps_k.len() || tr.times_s.is_empty() {
                return Err(v(format!("{label} length mismatch/empty")));
            }
            if tr.sample_count != tr.times_s.len() {
                return Err(v(format!("{label} sampleCount mismatch")));
            }
            for i in 0..tr.times_s.len() {
                if !tr.times_s[i].is_finite() || !tr.wall_temps_k[i].is_finite() {
                    return Err(v(format!("{label} non-finite at index {i}")));
                }
                if i > 0 && !(tr.times_s[i] > tr.times_s[i - 1]) {
                    return Err(v(format!("{label} times not ascending at {i}")));
                }
            }
            // QC internal consistency: a truncated tail must not claim usable
            // cold-side features; the quality weight must match the policy.
            if tr.qc.flags.contains(&TraceQcFlag::TruncatedColdTail) && tr.qc.cold_tail_usable {
                return Err(v(format!(
                    "{label} truncatedColdTail but coldTailUsable=true"
                )));
            }
            if (tr.quality_weight - trace_quality_weight(&tr.qc)).abs() > 1e-12 {
                return Err(v(format!("{label} qualityWeight off policy")));
            }
        }
        // Tier policy: the trust level is a function of the record's QC flags
        // only (never of the inlet condition or of any model's error).
        let tier = run_tier_from_qc(run.traces.iter().map(|t| &t.qc));
        if run.calibration_tier != tier {
            return Err(v(format!(
                "{} tier {:?} disagrees with its QC flags ({tier:?})",
                run.run_id, run.calibration_tier
            )));
        }
    }
    // The QC spec must cover EXACTLY the loaded traces (no orphans, no gaps).
    let mut spec_keys: BTreeSet<&str> = trace_qc_spec().iter().map(|(k, _)| *k).collect();
    for run in runs {
        for tr in &run.traces {
            let key = format!("{}/stn{}", run.run_id, tr.station.id());
            if !spec_keys.remove(key.as_str()) {
                return Err(v(format!("{key} missing from TRACE_QC_SPEC")));
            }
        }
    }
    if !spec_keys.is_empty() {
        return Err(v(format!(
            "orphaned TRACE_QC_SPEC entries: {}",
            spec_keys.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The corpus (built + validated on first use).
// ---------------------------------------------------------------------------

/// Build and validate the corpus from the embedded CSVs.
pub fn build_corpus() -> Result<Vec<TraceRun>> {
    let runs = build_trace_runs(nbs9264_trace_run_data())?;
    validate_trace_corpus(&runs)?;
    Ok(runs)
}

/// All 11 digitized NBS-9264 runs (44 correlated station traces, 10,195 samples).
pub fn nbs_trace_runs() -> &'static [TraceRun] {
    static RUNS: OnceLock<Vec<TraceRun>> = OnceLock::new();
    RUNS.get_or_init(|| build_corpus().expect("embedded NBS-9264 corpus is valid"))
}

/// TRUSTED subset (record QC only — see the module header): figs 02, 05,
/// 10, 11, 12, 13, 14 = 7 runs / 28 correlated traces, saturated and
/// subcooled.  Per-trace QC flags still apply: e.g. fig11 stns1–3 and
/// fig13/14 stns 1–2 stop before the cold plateau and support
/// early/mid-front morphology only; fig02 stn3/4 and fig05 stn3/4 pass
/// through low-T knee-crossing regions.
pub fn nbs_trusted_trace_runs() -> Vec<&'static TraceRun> {
    nbs_trace_runs()
        .iter()
        .filter(|r| r.calibration_tier == TraceCalibrationTier::Trusted)
        .collect()
}

/// The saturated runs of the trusted subset (figs 02, 10, 11, 12).
pub fn nbs_trusted_saturated_trace_runs() -> Vec<&'static TraceRun> {
    nbs_trusted_trace_runs()
        .into_iter()
        .filter(|r| r.inlet_condition == LiquidState::Saturated)
        .collect()
}

/// DIAGNOSTIC subset: runs whose record is compromised (figs 03, 04, 06,
/// 07 — subcooled LH2 with overlapping cold tails or a pre-t=0 valve
/// opening) — imported for morphology diagnosis, excluded from fits.
pub fn nbs_diagnostic_trace_runs() -> Vec<&'static TraceRun> {
    nbs_trace_runs()
        .iter()
        .filter(|r| r.calibration_tier == TraceCalibrationTier::DiagnosticOnly)
        .collect()
}

/// Lookup helper.
pub fn get_trace_run(run_id: &str) -> Result<&'static TraceRun> {
    nbs_trace_runs()
        .iter()
        .find(|r| r.run_id == run_id)
        .ok_or_else(|| Error::Invalid(format!("getTraceRun: unknown runId {run_id}")))
}

/// Traces whose QC permits cold-side (endpoint / chilldown-time / plateau)
/// features — the only traces a future chilldown-time objective may touch.
pub fn cold_tail_usable_traces(run: &TraceRun) -> Vec<&CorpusWallTempTrace> {
    run.traces
        .iter()
        .filter(|t| t.qc.cold_tail_usable)
        .collect()
}
