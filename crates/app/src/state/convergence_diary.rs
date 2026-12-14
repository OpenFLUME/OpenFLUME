//! The convergence diary (port of `convergenceDiary.ts`): a bounded,
//! deterministic, wall-clock-free log of what one solve did.
//!
//! It is derived only from evidence that crosses the solver boundary: the
//! throttled [`ProgressPayload`] stream plus the final result.  Nothing here
//! needs solver instrumentation; steady events are gated on residual-decade
//! crossings and transient events on end-time quartiles, so a ~10 Hz progress
//! stream yields a handful of events, never one per callback.
//!
//! Constraints kept from the TypeScript: hard retention cap with an eviction
//! policy that protects lifecycle anchors and warnings; identical progress +
//! result ⇒ identical diary (no clock, no randomness); no NaN/∞ ever appears in
//! event data (non-finite numbers become `null`); never panics on degenerate
//! input.

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::{
    NetworkConfig, SolveMode, SteadyResult, TimeStepping, TransientResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::format::{DEFAULT_SIG_FIGS, format_sig};
use super::js_fmt::to_exponential;
use super::provenance::{config_hash, settings_summary};
use super::solve::{ProgressPayload, SolveOutput};

pub const DIARY_VERSION: u32 = 1;
/// Hard retention cap on retained events (default).
pub const DIARY_EVENT_CAP: usize = 200;
/// Max characters in any event message / digest line.
pub const DIARY_MESSAGE_CAP: usize = 240;
/// Max characters carried from an external (worker/user) message.
pub const EXTERNAL_MESSAGE_CAP: usize = 120;
/// Steady stall rule: no ≥ 2× improvement of the best residual over this many
/// consecutive progress samples.  Progress samples are the throttled ~10 Hz
/// callbacks, not solver iterations, so messages say "progress samples".
pub const STALL_SAMPLE_THRESHOLD: usize = 10;
pub const STALL_IMPROVEMENT_FACTOR: f64 = 0.5;
/// Residual ≥ this × the running best ⇒ rebound notice.
pub const REBOUND_FACTOR: f64 = 10.0;
/// Consecutive dt samples differing by ≥ this factor count as a large change.
pub const DT_LARGE_CHANGE_FACTOR: f64 = 4.0;
/// Fixed-stepping per-step scaled-residual warning bar: steps that met
/// tolerance sit at ~1e-6…1e-4, stalled ones at ≥ 1e-2 (see
/// `TransientResult::step_residuals_scaled`).
pub const STEP_RESIDUAL_SCALED_WARN: f64 = 1e-2;
/// Sparse transient progress milestones: quartiles of endTime / totalSteps.
pub const TRANSIENT_MILESTONE_FRACTIONS: [f64; 3] = [0.25, 0.5, 0.75];
const END_TIME_REL_TOL: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiaryMode {
    Steady,
    Transient,
}

impl DiaryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            DiaryMode::Steady => "steady",
            DiaryMode::Transient => "transient",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiarySeverity {
    Info,
    Notice,
    Warning,
}

impl DiarySeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            DiarySeverity::Info => "info",
            DiarySeverity::Notice => "notice",
            DiarySeverity::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiaryCategory {
    Lifecycle,
    Convergence,
    TimeStepping,
    StepControl,
}

impl DiaryCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            DiaryCategory::Lifecycle => "lifecycle",
            DiaryCategory::Convergence => "convergence",
            DiaryCategory::TimeStepping => "timeStepping",
            DiaryCategory::StepControl => "stepControl",
        }
    }
}

/// Solver coordinate of an event.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DiaryCoordinate {
    Steady {
        #[serde(serialize_with = "ser_count")]
        iteration: f64,
    },
    Transient {
        time: f64,
        #[serde(serialize_with = "ser_count")]
        step: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiaryEventKind {
    RunStart,
    RunFinish,
    ProgressMilestone,
    FinalEvidenceOnly,
    ResidualDecade,
    ResidualStall,
    ResidualRebound,
    ResidualNonFinite,
    DtObservation,
    RejectedSteps,
    DtMinHits,
    AccuracyLimited,
    StepResidualHigh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiaryOutcome {
    Running,
    Converged,
    NotConverged,
    Aborted,
    UserTerminated,
    StoppedShort,
    Cancelled,
    Error,
}

impl DiaryOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            DiaryOutcome::Running => "running",
            DiaryOutcome::Converged => "converged",
            DiaryOutcome::NotConverged => "notConverged",
            DiaryOutcome::Aborted => "aborted",
            DiaryOutcome::UserTerminated => "userTerminated",
            DiaryOutcome::StoppedShort => "stoppedShort",
            DiaryOutcome::Cancelled => "cancelled",
            DiaryOutcome::Error => "error",
        }
    }
}

/// Small structured payload attached to an event.  Numbers are finite or null
/// (never NaN/∞); strings are pre-sanitised.
pub type DiaryEventData = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiaryEvent {
    /// 0-based, gap-free over the retained events of a built diary.
    pub seq: usize,
    pub kind: DiaryEventKind,
    pub category: DiaryCategory,
    pub severity: DiarySeverity,
    pub at: DiaryCoordinate,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<DiaryEventData>,
    /// > 1 when repeated same-kind occurrences were coalesced into this event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiarySummary {
    pub outcome: DiaryOutcome,
    pub digest: String,
    pub warning_count: usize,
    pub progress_updates: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_count"
    )]
    pub iterations: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residual: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ptc_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ptc_final_delta_tau: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_count"
    )]
    pub ptc_shrinks: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_count"
    )]
    pub steps: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_count"
    )]
    pub rejected_steps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_dt: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_dt: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_count"
    )]
    pub dt_at_min_count: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy_limited: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached_end: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_time: Option<f64>,
}

impl DiarySummary {
    fn new(outcome: DiaryOutcome, digest: &str) -> Self {
        DiarySummary {
            outcome,
            digest: digest.to_string(),
            warning_count: 0,
            progress_updates: 0,
            partial: None,
            iterations: None,
            residual: None,
            ptc_active: None,
            ptc_final_delta_tau: None,
            ptc_shrinks: None,
            steps: None,
            rejected_steps: None,
            min_dt: None,
            max_dt: None,
            dt_at_min_count: None,
            accuracy_limited: None,
            reached_end: None,
            last_time: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiaryProvenance {
    pub model_name: String,
    /// FNV-1a/64 of the canonical config JSON (same label as run records).
    pub config_hash: String,
    pub settings_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiaryAccounting {
    /// Every event occurrence recorded (incl. later dropped or coalesced).
    pub emitted: usize,
    pub dropped: usize,
    pub coalesced: usize,
    /// Invariant: emitted = retained + dropped + coalesced.
    pub cap: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunDiary {
    pub version: u32,
    pub mode: DiaryMode,
    pub provenance: DiaryProvenance,
    pub events: Vec<DiaryEvent>,
    pub summary: DiarySummary,
    pub accounting: DiaryAccounting,
}

#[derive(Debug, Clone, Default)]
pub struct DiaryExtras {
    pub config_sha256: Option<String>,
    /// Retention cap override (tests); defaults to [`DIARY_EVENT_CAP`].
    pub cap: Option<usize>,
    /// `true` marks a diary synthesised without live progress: a
    /// `finalEvidenceOnly` notice follows `runStart`.
    pub final_result_origin: bool,
}

/// Counts are whole numbers in the export even though they are held as `f64`.
fn ser_count<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    match jnum(*v) {
        Value::Number(n) => n.serialize(s),
        _ => s.serialize_none(),
    }
}

fn ser_opt_count<S: serde::Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(v) => ser_count(v, s),
        None => s.serialize_none(),
    }
}

/* ---------------- text / number hygiene ---------------- */

/// Strip control characters, collapse whitespace, cap length (in UTF-16 code
/// units, like the TypeScript, so caps agree).
pub fn sanitize_diary_text(raw: &str, cap: usize) -> String {
    let replaced: String = raw
        .chars()
        .map(|c| {
            let u = c as u32;
            if u <= 0x1f || (0x7f..=0x9f).contains(&u) {
                ' '
            } else {
                c
            }
        })
        .collect();
    // JS `\s` also matches NBSP, BOM, the Unicode spaces and line separators.
    let cleaned = replaced.split(js_is_space).filter(|s| !s.is_empty());
    let cleaned: String = cleaned.collect::<Vec<_>>().join(" ");
    let units: Vec<u16> = cleaned.encode_utf16().collect();
    if units.len() <= cap {
        return cleaned;
    }
    let mut out = String::from_utf16_lossy(&units[..cap.saturating_sub(1)]);
    out.push('…');
    out
}

fn js_is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

pub fn sanitize_default(raw: &str) -> String {
    sanitize_diary_text(raw, DIARY_MESSAGE_CAP)
}

fn fmt_exp(v: f64) -> String {
    if v.is_finite() {
        to_exponential(v, 2)
    } else {
        "n/a".into()
    }
}

fn fmt(v: f64) -> String {
    if v.is_finite() {
        format_sig(v, DEFAULT_SIG_FIGS)
    } else {
        "n/a".into()
    }
}

fn n(v: f64) -> String {
    js_number_to_string(v)
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

/// A JSON number (integers stay integers); `null` for non-finite.
fn jnum(v: f64) -> Value {
    if !v.is_finite() {
        return Value::Null;
    }
    if v.fract() == 0.0 && v.abs() < 9.007_199_254_740_992e15 {
        return Value::from(v as i64);
    }
    Value::from(v)
}

fn jopt(v: Option<f64>) -> Value {
    v.filter(|x| x.is_finite()).map_or(Value::Null, jnum)
}

fn sanitize_data(data: DiaryEventData) -> DiaryEventData {
    data.into_iter()
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => Value::String(sanitize_diary_text(&s, EXTERNAL_MESSAGE_CAP)),
                other => other,
            };
            (k, v)
        })
        .collect()
}

fn tier_of(e: &DiaryEvent) -> u8 {
    if matches!(e.kind, DiaryEventKind::RunStart | DiaryEventKind::RunFinish) {
        3
    } else {
        match e.severity {
            DiarySeverity::Warning => 2,
            DiarySeverity::Notice => 1,
            DiarySeverity::Info => 0,
        }
    }
}

fn coalescible(kind: DiaryEventKind) -> bool {
    matches!(
        kind,
        DiaryEventKind::ResidualStall
            | DiaryEventKind::ResidualRebound
            | DiaryEventKind::ResidualNonFinite
            | DiaryEventKind::DtObservation
    )
}

fn outcome_severity(o: DiaryOutcome) -> DiarySeverity {
    match o {
        DiaryOutcome::NotConverged
        | DiaryOutcome::Aborted
        | DiaryOutcome::StoppedShort
        | DiaryOutcome::Error => DiarySeverity::Warning,
        DiaryOutcome::UserTerminated | DiaryOutcome::Cancelled => DiarySeverity::Notice,
        _ => DiarySeverity::Info,
    }
}

pub fn outcome_label(o: DiaryOutcome) -> &'static str {
    match o {
        DiaryOutcome::Converged => "converged",
        DiaryOutcome::NotConverged => "NOT converged",
        DiaryOutcome::Aborted => "aborted",
        DiaryOutcome::UserTerminated => "user-terminated",
        DiaryOutcome::StoppedShort => "stopped short",
        DiaryOutcome::Cancelled => "cancelled",
        DiaryOutcome::Error => "error",
        DiaryOutcome::Running => "running",
    }
}

fn coordinate_text(at: &DiaryCoordinate) -> String {
    match at {
        DiaryCoordinate::Steady { iteration } => format!("iter {}", n(*iteration)),
        DiaryCoordinate::Transient { time, step } => {
            format!("t={}s step {}", fmt(*time), n(*step))
        }
    }
}

fn digest_of(head: &str, warnings: usize) -> String {
    let s = if warnings > 0 {
        format!(
            "{head} · {warnings} warning{}",
            if warnings == 1 { "" } else { "s" }
        )
    } else {
        head.to_string()
    };
    sanitize_default(&s)
}

struct EventSpec {
    kind: DiaryEventKind,
    category: DiaryCategory,
    severity: DiarySeverity,
    at: DiaryCoordinate,
    message: String,
    data: Option<DiaryEventData>,
}

fn data(entries: Vec<(&str, Value)>) -> Option<DiaryEventData> {
    Some(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

/* ---------------- collector ---------------- */

pub struct DiaryCollector {
    mode: DiaryMode,
    cap: usize,
    config_end_time: Option<f64>,
    provenance: DiaryProvenance,
    events: Vec<DiaryEvent>,
    seq: usize,
    emitted: usize,
    dropped: usize,
    coalesced: usize,
    progress_updates: usize,
    finalized: bool,
    summary: DiarySummary,
    // steady progress state
    best_residual: Option<f64>,
    lowest_decade: Option<f64>,
    samples_since_improvement: usize,
    // transient progress state
    milestone_index: usize,
    last_dt: Option<f64>,
    dt_min_seen: Option<f64>,
    dt_max_seen: Option<f64>,
    dt_samples: usize,
    dt_changed: bool,
    large_dt_changes: usize,
    last_at: Option<DiaryCoordinate>,
    origin_at: DiaryCoordinate,
}

impl DiaryCollector {
    pub fn new(config: &NetworkConfig, extras: DiaryExtras) -> Self {
        let mode = match config.settings.mode {
            SolveMode::Steady => DiaryMode::Steady,
            SolveMode::Transient => DiaryMode::Transient,
        };
        let cap = extras.cap.unwrap_or(DIARY_EVENT_CAP).max(2);
        let config_end_time = finite(config.settings.end_time);
        let origin_at = match mode {
            DiaryMode::Steady => DiaryCoordinate::Steady { iteration: 0.0 },
            DiaryMode::Transient => DiaryCoordinate::Transient {
                time: 0.0,
                step: 0.0,
            },
        };
        let mut c = DiaryCollector {
            mode,
            cap,
            config_end_time,
            provenance: DiaryProvenance {
                model_name: config.meta.name.clone(),
                config_hash: config_hash(config),
                settings_summary: settings_summary(config),
                config_sha256: extras.config_sha256.clone(),
            },
            events: Vec::new(),
            seq: 0,
            emitted: 0,
            dropped: 0,
            coalesced: 0,
            progress_updates: 0,
            finalized: false,
            summary: DiarySummary::new(DiaryOutcome::Running, "running"),
            best_residual: None,
            lowest_decade: None,
            samples_since_improvement: 0,
            milestone_index: 0,
            last_dt: None,
            dt_min_seen: None,
            dt_max_seen: None,
            dt_samples: 0,
            dt_changed: false,
            large_dt_changes: 0,
            last_at: None,
            origin_at,
        };
        c.push_run_start(config);
        if extras.final_result_origin {
            c.push(EventSpec {
                kind: DiaryEventKind::FinalEvidenceOnly,
                category: DiaryCategory::Lifecycle,
                severity: DiarySeverity::Notice,
                at: c.origin_at,
                message: "diary synthesized from the final result — no live progress milestones were captured".into(),
                data: None,
            });
        }
        c
    }

    pub fn mode(&self) -> DiaryMode {
        self.mode
    }

    fn push_run_start(&mut self, config: &NetworkConfig) {
        let s = &config.settings;
        let (message, d) = match self.mode {
            DiaryMode::Steady => {
                let mut entries = vec![
                    ("tolerance", jopt(Some(s.tolerance))),
                    ("maxIterations", jnum(f64::from(s.max_iterations))),
                ];
                if let Some(k) = s.steady_solver
                    && let Ok(v) = serde_json::to_value(k)
                {
                    entries.push(("steadySolver", v));
                }
                (
                    format!(
                        "steady run started · tol={} · maxIter={}",
                        fmt_exp(s.tolerance),
                        s.max_iterations
                    ),
                    data(entries),
                )
            }
            DiaryMode::Transient => {
                let stepping = match s.time_stepping {
                    Some(TimeStepping::Adaptive) => "adaptive",
                    _ => "fixed",
                };
                let mut m = format!(
                    "transient run started · end={}s · stepping={stepping}",
                    self.config_end_time.map_or("?".to_string(), fmt)
                );
                if let Some(dt) = finite(s.dt) {
                    m.push_str(&format!(" · dt={}s", fmt(dt)));
                }
                (
                    m,
                    data(vec![
                        ("endTime", jopt(self.config_end_time)),
                        ("stepping", Value::from(stepping)),
                        ("dt", jopt(s.dt)),
                        ("tolerance", jopt(Some(s.tolerance))),
                    ]),
                )
            }
        };
        self.push(EventSpec {
            kind: DiaryEventKind::RunStart,
            category: DiaryCategory::Lifecycle,
            severity: DiarySeverity::Info,
            at: self.origin_at,
            message,
            data: d,
        });
    }

    fn warning_count(&self) -> usize {
        self.events
            .iter()
            .filter(|e| e.severity == DiarySeverity::Warning)
            .count()
    }

    fn enforce_cap(&mut self) {
        if self.events.len() <= self.cap {
            return;
        }
        let incoming_tier = tier_of(self.events.last().expect("non-empty"));
        let min_tier = self.events.iter().map(tier_of).filter(|t| *t < 3).min();
        // Only lifecycle anchors left, or the incoming event is the least
        // important one present: refuse it.
        let Some(min_tier) = min_tier.filter(|m| incoming_tier >= *m) else {
            self.events.pop();
            self.dropped += 1;
            return;
        };
        // Evict the OLDEST event of the lowest tier (recency wins in a tier).
        if let Some(idx) = self.events.iter().position(|e| tier_of(e) == min_tier) {
            self.events.remove(idx);
        }
        self.dropped += 1;
    }

    fn push(&mut self, spec: EventSpec) {
        self.emitted += 1;
        if let Some(last) = self.events.last_mut()
            && last.kind == spec.kind
            && coalescible(spec.kind)
        {
            self.coalesced += 1;
            last.at = spec.at;
            last.message = sanitize_default(&spec.message);
            last.data = spec.data.map(sanitize_data);
            last.count = Some(last.count.unwrap_or(1) + 1);
            return;
        }
        let ev = DiaryEvent {
            seq: self.seq,
            kind: spec.kind,
            category: spec.category,
            severity: spec.severity,
            at: spec.at,
            message: sanitize_default(&spec.message),
            data: spec.data.map(sanitize_data),
            count: None,
        };
        self.seq += 1;
        self.events.push(ev);
        self.enforce_cap();
    }

    fn build(&self) -> RunDiary {
        let mut summary = self.summary.clone();
        summary.warning_count = self.warning_count();
        summary.progress_updates = self.progress_updates;
        RunDiary {
            version: DIARY_VERSION,
            mode: self.mode,
            provenance: self.provenance.clone(),
            events: self
                .events
                .iter()
                .enumerate()
                .map(|(i, e)| DiaryEvent {
                    seq: i,
                    ..e.clone()
                })
                .collect(),
            summary,
            accounting: DiaryAccounting {
                emitted: self.emitted,
                dropped: self.dropped,
                coalesced: self.coalesced,
                cap: self.cap,
            },
        }
    }

    /// The diary so far, outcome `running`.
    pub fn snapshot(&self) -> RunDiary {
        self.build()
    }

    /// Consume one progress payload (ignored after finalisation).
    pub fn on_progress(&mut self, progress: &ProgressPayload) {
        if self.finalized {
            return;
        }
        match progress {
            ProgressPayload::Steady {
                iteration,
                residual,
            } => self.on_steady(*iteration as f64, *residual),
            ProgressPayload::Transient {
                step,
                total_steps,
                time,
                end_time,
                dt,
                ..
            } => self.on_transient(
                *step as f64,
                total_steps.map(|t| t as f64),
                *time,
                *end_time,
                *dt,
            ),
        }
    }

    fn on_steady(&mut self, iteration: f64, r: f64) {
        let iteration = if iteration.is_finite() {
            iteration
        } else {
            0.0
        };
        let at = DiaryCoordinate::Steady { iteration };
        self.last_at = Some(at);
        self.progress_updates += 1;

        if !r.is_finite() {
            self.push(EventSpec {
                kind: DiaryEventKind::ResidualNonFinite,
                category: DiaryCategory::Convergence,
                severity: DiarySeverity::Warning,
                at,
                message: format!("non-finite residual reported (iteration {})", n(iteration)),
                data: data(vec![("iteration", jnum(iteration))]),
            });
            return;
        }

        // Residual-decade milestone: once per newly entered lower decade; a
        // multi-decade jump emits ONE event for the decade reached.
        if r > 0.0 {
            let decade = r.log10().floor();
            match self.lowest_decade {
                None => self.lowest_decade = Some(decade),
                Some(low) if decade < low => {
                    self.lowest_decade = Some(decade);
                    self.push(EventSpec {
                        kind: DiaryEventKind::ResidualDecade,
                        category: DiaryCategory::Convergence,
                        severity: DiarySeverity::Info,
                        at,
                        message: format!("residual {} entered decade 1e{}", fmt_exp(r), n(decade)),
                        data: data(vec![("residual", jnum(r)), ("decade", jnum(decade))]),
                    });
                }
                _ => {}
            }
        }

        // Rebound: residual blew up to ≥ REBOUND_FACTOR × running best.
        if let Some(best) = self.best_residual
            && best > 0.0
            && r >= best * REBOUND_FACTOR
        {
            self.push(EventSpec {
                kind: DiaryEventKind::ResidualRebound,
                category: DiaryCategory::Convergence,
                severity: DiarySeverity::Notice,
                at,
                message: format!(
                    "residual rebounded to {} ({}× best {})",
                    fmt_exp(r),
                    fmt(r / best),
                    fmt_exp(best)
                ),
                data: data(vec![
                    ("residual", jnum(r)),
                    ("bestResidual", jnum(best)),
                    ("factor", jnum(r / best)),
                ]),
            });
        }

        // Stall tracking: reset the clock only on a ≥ 2× improvement.
        match self.best_residual {
            None => {
                self.best_residual = Some(r);
                self.samples_since_improvement = 0;
            }
            Some(best) if best > 0.0 && r > 0.0 && r <= best * STALL_IMPROVEMENT_FACTOR => {
                self.best_residual = Some(r);
                self.samples_since_improvement = 0;
            }
            Some(best) => {
                let best = best.min(r);
                self.best_residual = Some(best);
                self.samples_since_improvement += 1;
                let s = self.samples_since_improvement;
                if best > 0.0
                    && s >= STALL_SAMPLE_THRESHOLD
                    && s.is_multiple_of(STALL_SAMPLE_THRESHOLD)
                {
                    self.push(EventSpec {
                        kind: DiaryEventKind::ResidualStall,
                        category: DiaryCategory::Convergence,
                        severity: DiarySeverity::Warning,
                        at,
                        message: format!(
                            "residual stall: no ≥2× improvement over {s} progress samples (best {})",
                            fmt_exp(best)
                        ),
                        data: data(vec![
                            ("bestResidual", jnum(best)),
                            ("samplesSinceImprovement", jnum(s as f64)),
                        ]),
                    });
                }
            }
        }
    }

    fn on_transient(
        &mut self,
        step: f64,
        total_steps: Option<f64>,
        p_time: f64,
        p_end: f64,
        p_dt: Option<f64>,
    ) {
        let time = if p_time.is_finite() { p_time } else { 0.0 };
        let step = if step.is_finite() { step } else { 0.0 };
        let at = DiaryCoordinate::Transient { time, step };
        self.last_at = Some(at);
        self.progress_updates += 1;

        // Sparse milestones: quartiles of endTime (preferred) or of totalSteps.
        let end = finite(Some(p_end)).or(self.config_end_time);
        if let Some(end) = end.filter(|e| *e > 0.0)
            && p_time.is_finite()
        {
            while self.milestone_index < TRANSIENT_MILESTONE_FRACTIONS.len()
                && time >= TRANSIENT_MILESTONE_FRACTIONS[self.milestone_index] * end
            {
                let f = TRANSIENT_MILESTONE_FRACTIONS[self.milestone_index];
                self.push(EventSpec {
                    kind: DiaryEventKind::ProgressMilestone,
                    category: DiaryCategory::Lifecycle,
                    severity: DiarySeverity::Info,
                    at,
                    message: format!(
                        "{}% of end time reached (t={}s of {}s)",
                        n((f * 100.0).round()),
                        fmt(time),
                        fmt(end)
                    ),
                    data: data(vec![
                        ("fraction", jnum(f)),
                        ("time", jnum(time)),
                        ("endTime", jnum(end)),
                    ]),
                });
                self.milestone_index += 1;
            }
        } else if let Some(total) = total_steps.filter(|t| t.is_finite() && *t > 0.0) {
            while self.milestone_index < TRANSIENT_MILESTONE_FRACTIONS.len()
                && step >= TRANSIENT_MILESTONE_FRACTIONS[self.milestone_index] * total
            {
                let f = TRANSIENT_MILESTONE_FRACTIONS[self.milestone_index];
                self.push(EventSpec {
                    kind: DiaryEventKind::ProgressMilestone,
                    category: DiaryCategory::Lifecycle,
                    severity: DiarySeverity::Info,
                    at,
                    message: format!(
                        "{}% of steps reached (step {} of {})",
                        n((f * 100.0).round()),
                        n(step),
                        n(total)
                    ),
                    data: data(vec![
                        ("fraction", jnum(f)),
                        ("step", jnum(step)),
                        ("totalSteps", jnum(total)),
                    ]),
                });
                self.milestone_index += 1;
            }
        }

        // dt observation: starts on the FIRST observed dt change (constant-dt
        // fixed stepping produces none), then coalesces into one running event.
        if let Some(dt) = p_dt.filter(|d| d.is_finite() && *d > 0.0) {
            match self.last_dt {
                None => {
                    self.dt_min_seen = Some(dt);
                    self.dt_max_seen = Some(dt);
                }
                Some(last) if dt != last => {
                    self.dt_changed = true;
                    if self.dt_min_seen.is_none_or(|m| dt < m) {
                        self.dt_min_seen = Some(dt);
                    }
                    if self.dt_max_seen.is_none_or(|m| dt > m) {
                        self.dt_max_seen = Some(dt);
                    }
                    let ratio = if dt > last { dt / last } else { last / dt };
                    if ratio >= DT_LARGE_CHANGE_FACTOR {
                        self.large_dt_changes += 1;
                    }
                }
                _ => {}
            }
            self.last_dt = Some(dt);
            self.dt_samples += 1;
            if self.dt_changed {
                let (lo, hi) = (
                    self.dt_min_seen.unwrap_or(dt),
                    self.dt_max_seen.unwrap_or(dt),
                );
                let mut message = format!(
                    "dt range {}…{}s over {} samples",
                    fmt(lo),
                    fmt(hi),
                    self.dt_samples
                );
                if self.large_dt_changes > 0 {
                    message.push_str(&format!(
                        " · {} large changes (≥{}×)",
                        self.large_dt_changes,
                        n(DT_LARGE_CHANGE_FACTOR)
                    ));
                }
                self.push(EventSpec {
                    kind: DiaryEventKind::DtObservation,
                    category: DiaryCategory::TimeStepping,
                    severity: DiarySeverity::Info,
                    at,
                    message,
                    data: data(vec![
                        ("minDt", jnum(lo)),
                        ("maxDt", jnum(hi)),
                        ("samples", jnum(self.dt_samples as f64)),
                        ("largeChanges", jnum(self.large_dt_changes as f64)),
                    ]),
                });
            }
        }
    }

    /* ---------------- final synthesis ---------------- */

    fn finish_steady(&mut self, result: &SteadyResult) {
        let outcome = if result.user_terminated == Some(true) {
            DiaryOutcome::UserTerminated
        } else if result.aborted == Some(true) {
            DiaryOutcome::Aborted
        } else if result.converged {
            DiaryOutcome::Converged
        } else {
            DiaryOutcome::NotConverged
        };
        let iterations = Some(f64::from(result.iterations));
        let residual = finite(Some(result.residual));
        let at = match self.last_at {
            Some(a @ DiaryCoordinate::Steady { .. }) => a,
            _ => DiaryCoordinate::Steady {
                iteration: f64::from(result.iterations),
            },
        };

        let ptc_active = result.ptc_delta_tau.is_some();
        let ptc_final = result.ptc_delta_tau.as_ref().and_then(|d| match d {
            openflume_core::schema::PtcDeltaTau::Scalar(v) => finite(Some(*v)),
            openflume_core::schema::PtcDeltaTau::Levels(l) => finite(l.last().copied()),
        });
        let ptc_shrinks = if ptc_active {
            result.ptc_shrinks.map(f64::from)
        } else {
            None
        };

        let mut parts = vec![
            outcome_label(outcome).to_string(),
            format!("{} iter", iterations.map_or("?".into(), n)),
        ];
        if let Some(r) = residual {
            parts.push(format!("res {}", fmt_exp(r)));
        }
        if ptc_active {
            parts.push(format!("PTC Δτ={}", ptc_final.map_or("n/a".into(), fmt)));
            parts.push(format!("{} shrinks", n(ptc_shrinks.unwrap_or(0.0))));
        }
        if outcome == DiaryOutcome::UserTerminated
            && let Some(reason) = &result.termination_reason
        {
            parts.push(format!(
                "“{}”",
                sanitize_diary_text(reason, EXTERNAL_MESSAGE_CAP)
            ));
        }
        let head = parts.join(" · ");

        let mut entries = vec![
            ("outcome", Value::from(outcome.as_str())),
            ("converged", Value::from(result.converged)),
            ("iterations", jopt(iterations)),
            ("residual", jopt(residual)),
            ("ptcActive", Value::from(ptc_active)),
            ("ptcFinalDeltaTau", jopt(ptc_final)),
            ("ptcShrinks", jopt(ptc_shrinks)),
        ];
        if let Some(reason) = &result.termination_reason {
            entries.push(("terminationReason", Value::from(reason.clone())));
        }
        self.push(EventSpec {
            kind: DiaryEventKind::RunFinish,
            category: DiaryCategory::Lifecycle,
            severity: outcome_severity(outcome),
            at,
            message: format!("run finished — {head}"),
            data: data(entries),
        });

        let warnings = self.warning_count();
        let mut s = DiarySummary::new(outcome, &digest_of(&head, warnings));
        s.warning_count = warnings;
        s.progress_updates = self.progress_updates;
        s.iterations = iterations;
        s.residual = residual;
        if ptc_active {
            s.ptc_active = Some(true);
            s.ptc_final_delta_tau = ptc_final;
            s.ptc_shrinks = Some(ptc_shrinks.unwrap_or(0.0));
        }
        self.summary = s;
    }

    fn reached_end(&self, r: &TransientResult) -> bool {
        if r.user_terminated == Some(true) || r.aborted == Some(true) {
            return false;
        }
        let last = r.times.last().copied();
        if let Some(end) = self.config_end_time {
            return match last {
                Some(t) if t.is_finite() => t >= end - END_TIME_REL_TOL * end.abs().max(1.0),
                _ => false,
            };
        }
        // No expected end time: infer from trajectory presence.
        !r.times.is_empty()
    }

    fn finish_transient(&mut self, result: &TransientResult) {
        let last_time = finite(result.times.last().copied());
        let reached_end = self.reached_end(result);
        let outcome = if result.user_terminated == Some(true) {
            DiaryOutcome::UserTerminated
        } else if result.aborted == Some(true) || !reached_end {
            DiaryOutcome::StoppedShort
        } else if result.converged {
            DiaryOutcome::Converged
        } else {
            DiaryOutcome::NotConverged
        };
        let stats = result.stats.as_ref();

        let steps =
            finite(stats.map(|s| f64::from(s.steps))).unwrap_or(if result.times.is_empty() {
                0.0
            } else {
                (result.times.len() - 1) as f64
            });
        let rejected = finite(stats.map(|s| f64::from(s.rejected_steps)));
        let seen_min = if self.dt_changed {
            self.dt_min_seen
        } else {
            None
        };
        let seen_max = if self.dt_changed {
            self.dt_max_seen
        } else {
            None
        };
        let min_dt = finite(stats.map(|s| s.min_dt)).or(seen_min);
        let max_dt = finite(stats.map(|s| s.max_dt)).or(seen_max);
        let dt_at_min = finite(stats.and_then(|s| s.dt_at_min_count.map(f64::from)));
        let accuracy_limited = stats.is_some_and(|s| s.accuracy_limited == Some(true));

        let at = match self.last_at {
            Some(a @ DiaryCoordinate::Transient { .. }) => a,
            _ => DiaryCoordinate::Transient {
                time: last_time.unwrap_or(0.0),
                step: steps,
            },
        };

        if let Some(rej) = rejected.filter(|r| *r > 0.0) {
            let attempts = steps + rej;
            let mut message = format!(
                "adaptive step control rejected {} of {} attempted steps",
                n(rej),
                n(attempts)
            );
            if attempts > 0.0 {
                message.push_str(&format!(" ({}%)", fmt(rej / attempts * 100.0)));
            }
            self.push(EventSpec {
                kind: DiaryEventKind::RejectedSteps,
                category: DiaryCategory::StepControl,
                severity: DiarySeverity::Notice,
                at,
                message,
                data: data(vec![
                    ("rejectedSteps", jnum(rej)),
                    ("steps", jnum(steps)),
                    (
                        "ratio",
                        if attempts > 0.0 {
                            jnum(rej / attempts)
                        } else {
                            Value::Null
                        },
                    ),
                ]),
            });
        }
        if let Some(count) = dt_at_min.filter(|c| *c > 0.0) {
            self.push(EventSpec {
                kind: DiaryEventKind::DtMinHits,
                category: DiaryCategory::StepControl,
                severity: DiarySeverity::Warning,
                at,
                message: format!(
                    "step size hit dtMin={}s on {} step{}",
                    min_dt.map_or("?".into(), fmt),
                    n(count),
                    if count == 1.0 { "" } else { "s" }
                ),
                data: data(vec![("dtAtMinCount", jnum(count)), ("minDt", jopt(min_dt))]),
            });
        }
        if accuracy_limited {
            self.push(EventSpec {
                kind: DiaryEventKind::AccuracyLimited,
                category: DiaryCategory::StepControl,
                severity: DiarySeverity::Warning,
                at,
                message: "accuracy limited: step(s) accepted at dtMin despite error estimate above tolerance".into(),
                data: data(vec![("dtAtMinCount", jopt(dt_at_min))]),
            });
        }
        // Fixed-stepping residual check (present only for fixed stepping).
        if let Some(scaled) = result
            .step_residuals_scaled
            .as_ref()
            .filter(|s| !s.is_empty())
        {
            let mut high = 0usize;
            let mut total = 0usize;
            let mut worst: Option<f64> = None;
            for &v in scaled {
                if !v.is_finite() {
                    continue;
                }
                total += 1;
                if v > STEP_RESIDUAL_SCALED_WARN {
                    high += 1;
                    if worst.is_none_or(|w| v > w) {
                        worst = Some(v);
                    }
                }
            }
            if high > 0 {
                let worst = worst.unwrap_or(0.0);
                self.push(EventSpec {
                    kind: DiaryEventKind::StepResidualHigh,
                    category: DiaryCategory::Convergence,
                    severity: DiarySeverity::Warning,
                    at,
                    message: format!(
                        "{high} of {total} steps ended with scaled residual above {} (max {}) — step did not meet residual tolerance",
                        n(STEP_RESIDUAL_SCALED_WARN),
                        fmt_exp(worst)
                    ),
                    data: data(vec![
                        ("count", jnum(high as f64)),
                        ("total", jnum(total as f64)),
                        ("max", jnum(worst)),
                        ("threshold", jnum(STEP_RESIDUAL_SCALED_WARN)),
                    ]),
                });
            }
        }

        let mut parts = vec![
            outcome_label(outcome).to_string(),
            format!("{} steps", n(steps)),
        ];
        if let Some(r) = rejected.filter(|r| *r > 0.0) {
            parts.push(format!("{} rejected", n(r)));
        }
        if let (Some(lo), Some(hi)) = (min_dt, max_dt) {
            parts.push(format!("dt {}…{}s", fmt(lo), fmt(hi)));
        }
        if reached_end {
            parts.push(format!(
                "reached t={}s",
                fmt(self.config_end_time.or(last_time).unwrap_or(0.0))
            ));
        } else if let Some(t) = last_time {
            parts.push(format!(
                "stopped at t={}s{}",
                fmt(t),
                self.config_end_time
                    .map(|e| format!(" of {}s", fmt(e)))
                    .unwrap_or_default()
            ));
        }
        if outcome == DiaryOutcome::UserTerminated
            && let Some(reason) = &result.termination_reason
        {
            parts.push(format!(
                "“{}”",
                sanitize_diary_text(reason, EXTERNAL_MESSAGE_CAP)
            ));
        }
        let head = parts.join(" · ");

        let mut entries = vec![
            ("outcome", Value::from(outcome.as_str())),
            ("converged", Value::from(result.converged)),
            ("reachedEnd", Value::from(reached_end)),
            ("steps", jnum(steps)),
            ("rejectedSteps", jopt(rejected)),
            ("minDt", jopt(min_dt)),
            ("maxDt", jopt(max_dt)),
            ("dtAtMinCount", jopt(dt_at_min)),
            ("accuracyLimited", Value::from(accuracy_limited)),
            ("lastTime", jopt(last_time)),
            ("endTime", jopt(self.config_end_time)),
        ];
        if let Some(reason) = &result.termination_reason {
            entries.push(("terminationReason", Value::from(reason.clone())));
        }
        self.push(EventSpec {
            kind: DiaryEventKind::RunFinish,
            category: DiaryCategory::Lifecycle,
            severity: outcome_severity(outcome),
            at,
            message: format!("run finished — {head}"),
            data: data(entries),
        });

        let warnings = self.warning_count();
        let mut s = DiarySummary::new(outcome, &digest_of(&head, warnings));
        s.warning_count = warnings;
        s.progress_updates = self.progress_updates;
        s.steps = Some(steps);
        s.rejected_steps = rejected;
        s.min_dt = min_dt;
        s.max_dt = max_dt;
        s.dt_at_min_count = dt_at_min;
        if accuracy_limited {
            s.accuracy_limited = Some(true);
        }
        s.reached_end = Some(reached_end);
        s.last_time = last_time;
        self.summary = s;
    }

    fn finish_partial(&mut self, outcome: DiaryOutcome, detail: Option<&str>) -> RunDiary {
        if self.finalized {
            return self.build();
        }
        self.finalized = true;
        let at = self.last_at.unwrap_or(self.origin_at);
        let mut head = format!(
            "{} — partial diary · {} progress update{}",
            outcome_label(outcome),
            self.progress_updates,
            if self.progress_updates == 1 { "" } else { "s" }
        );
        if let Some(d) = detail {
            head.push_str(&format!(" · {d}"));
        }
        let mut entries = vec![
            ("outcome", Value::from(outcome.as_str())),
            ("partial", Value::from(true)),
            ("progressUpdates", jnum(self.progress_updates as f64)),
        ];
        if let Some(d) = detail {
            entries.push(("detail", Value::from(d.to_string())));
        }
        self.push(EventSpec {
            kind: DiaryEventKind::RunFinish,
            category: DiaryCategory::Lifecycle,
            severity: outcome_severity(outcome),
            at,
            message: format!("run {head}"),
            data: data(entries),
        });
        let warnings = self.warning_count();
        let mut s = DiarySummary::new(outcome, &digest_of(&head, warnings));
        s.warning_count = warnings;
        s.progress_updates = self.progress_updates;
        s.partial = Some(true);
        self.summary = s;
        self.build()
    }

    /// Synthesise the final outcome from a solve result.  First finalise wins.
    pub fn finalize_from_result(&mut self, result: &SolveOutput) -> RunDiary {
        if self.finalized {
            return self.build();
        }
        self.finalized = true;
        match result {
            SolveOutput::Steady(r) => self.finish_steady(r),
            SolveOutput::Transient(r) => self.finish_transient(r),
        }
        self.build()
    }

    /// Finalise from a user cancellation: latest progress only, labelled partial.
    pub fn finalize_cancelled(&mut self) -> RunDiary {
        self.finish_partial(DiaryOutcome::Cancelled, None)
    }

    /// Finalise from a solver / validation error: latest progress + message.
    pub fn finalize_error(&mut self, message: &str) -> RunDiary {
        let detail = if message.is_empty() {
            "unknown error".to_string()
        } else {
            sanitize_diary_text(message, EXTERNAL_MESSAGE_CAP)
        };
        self.finish_partial(DiaryOutcome::Error, Some(&detail))
    }
}

/// Diary for a result obtained WITHOUT a live collector (sweep variant,
/// promoted run): `runStart` + a `finalEvidenceOnly` notice + final synthesis.
pub fn build_diary_from_result(
    config: &NetworkConfig,
    result: &SolveOutput,
    mut extras: DiaryExtras,
) -> RunDiary {
    extras.final_result_origin = true;
    DiaryCollector::new(config, extras).finalize_from_result(result)
}

/* ---------------- formatting ---------------- */

/// Structured, JSON-safe export payload with explicit (stable) key order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiaryJsonPayload {
    pub version: u32,
    pub mode: DiaryMode,
    pub outcome: DiaryOutcome,
    pub digest: String,
    pub warning_count: usize,
    pub provenance: DiaryProvenance,
    pub summary: DiarySummary,
    pub accounting: DiaryAccounting,
    pub events: Vec<DiaryEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<DiaryRunContext>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiaryRunContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

pub fn diary_to_json(diary: &RunDiary) -> DiaryJsonPayload {
    DiaryJsonPayload {
        version: diary.version,
        mode: diary.mode,
        outcome: diary.summary.outcome,
        digest: diary.summary.digest.clone(),
        warning_count: diary.summary.warning_count,
        provenance: diary.provenance.clone(),
        summary: diary.summary.clone(),
        accounting: diary.accounting,
        events: diary.events.clone(),
        run: None,
    }
}

/// Human-readable plain-text rendering (one event per line).
pub fn diary_to_text(diary: &RunDiary) -> String {
    let s = &diary.summary;
    let mut lines = vec![format!(
        "convergence diary v{} · mode={} · outcome={} · warnings={}",
        diary.version,
        diary.mode.as_str(),
        s.outcome.as_str(),
        s.warning_count
    )];
    let p = &diary.provenance;
    lines.push(format!(
        "model={} · {} · hash={}{}",
        p.model_name,
        p.settings_summary,
        p.config_hash,
        p.config_sha256
            .as_ref()
            .map(|h| format!(" · sha256={h}"))
            .unwrap_or_default()
    ));
    for e in &diary.events {
        lines.push(format!(
            "#{} [{}/{}] {} — {}{}",
            e.seq,
            e.severity.as_str(),
            e.category.as_str(),
            coordinate_text(&e.at),
            e.message,
            match e.count {
                Some(c) if c > 1 => format!(" (×{c})"),
                _ => String::new(),
            }
        ));
    }
    let a = &diary.accounting;
    lines.push(format!("digest: {}", s.digest));
    lines.push(format!(
        "events={} emitted={} dropped={} coalesced={} cap={}",
        diary.events.len(),
        a.emitted,
        a.dropped,
        a.coalesced,
        a.cap
    ));
    lines.join("\n")
}
