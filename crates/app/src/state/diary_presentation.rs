//! Presentation and export helpers for the convergence diary (port of
//! `diaryPresentation.ts`): coordinate / outcome labels, the collapsed
//! timeline window, retention accounting lines, JSON / text exports and
//! filesystem-safe filenames.  Pure and clock-free like the diary itself.

use super::convergence_diary::{
    DiaryCoordinate, DiaryEvent, DiaryJsonPayload, DiaryOutcome, DiaryRunContext, DiarySeverity,
    EXTERNAL_MESSAGE_CAP, RunDiary, diary_to_json, diary_to_text, outcome_label,
    sanitize_diary_text,
};
use super::format::{DEFAULT_SIG_FIGS, format_sig};
use super::ids::safe_filename;

/// Events shown when the timeline is collapsed.
pub const DIARY_COLLAPSED_COUNT: usize = 5;

/// `iter N` (steady) or `t = …s · step N`.
pub fn diary_coordinate_label(at: &DiaryCoordinate) -> String {
    match at {
        DiaryCoordinate::Steady { iteration } => {
            format!(
                "iter {}",
                openflume_core::js_compat::js_number_to_string(*iteration)
            )
        }
        DiaryCoordinate::Transient { time, step } => format!(
            "t = {}s · step {}",
            format_sig(*time, DEFAULT_SIG_FIGS),
            openflume_core::js_compat::js_number_to_string(*step)
        ),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiaryTimelineSlice<'a> {
    pub visible: Vec<&'a DiaryEvent>,
    pub total: usize,
    pub hidden_count: usize,
    pub collapsed_count: usize,
}

/// Collapsed = the FIRST `collapsed_count` events; expanded = all.
pub fn diary_timeline_slice(
    events: &[DiaryEvent],
    expanded: bool,
    collapsed_count: usize,
) -> DiaryTimelineSlice<'_> {
    let limit = collapsed_count.max(1);
    let total = events.len();
    let visible: Vec<&DiaryEvent> = if expanded || total <= limit {
        events.iter().collect()
    } else {
        events.iter().take(limit).collect()
    };
    DiaryTimelineSlice {
        hidden_count: total - visible.len(),
        visible,
        total,
        collapsed_count: limit,
    }
}

pub fn diary_outcome_text(outcome: DiaryOutcome) -> &'static str {
    outcome_label(outcome)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiaryOutcomeTone {
    Ok,
    Info,
    Muted,
    Warn,
    Danger,
}

pub fn diary_outcome_tone(outcome: DiaryOutcome) -> DiaryOutcomeTone {
    match outcome {
        DiaryOutcome::Converged => DiaryOutcomeTone::Ok,
        DiaryOutcome::Running => DiaryOutcomeTone::Info,
        DiaryOutcome::Cancelled | DiaryOutcome::UserTerminated => DiaryOutcomeTone::Muted,
        DiaryOutcome::Error => DiaryOutcomeTone::Danger,
        _ => DiaryOutcomeTone::Warn,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiarySeverityCounts {
    pub info: usize,
    pub notice: usize,
    pub warning: usize,
}

pub fn diary_severity_counts(diary: &RunDiary) -> DiarySeverityCounts {
    let mut c = DiarySeverityCounts::default();
    for e in &diary.events {
        match e.severity {
            DiarySeverity::Info => c.info += 1,
            DiarySeverity::Notice => c.notice += 1,
            DiarySeverity::Warning => c.warning += 1,
        }
    }
    c
}

fn plural(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// "12 events · 2 warnings · 1 notice · 66 progress updates" (the progress
/// count is omitted for final-evidence diaries).
pub fn diary_meta_text(diary: &RunDiary) -> String {
    let c = diary_severity_counts(diary);
    let mut parts = vec![
        plural(diary.events.len(), "event"),
        plural(c.warning, "warning"),
        plural(c.notice, "notice"),
    ];
    if diary.summary.progress_updates > 0 {
        parts.push(plural(diary.summary.progress_updates, "progress update"));
    }
    parts.join(" · ")
}

/// `None` when nothing was dropped or coalesced.
pub fn diary_accounting_text(diary: &RunDiary) -> Option<String> {
    let a = &diary.accounting;
    let mut parts = Vec::new();
    if a.dropped > 0 {
        parts.push(format!(
            "{} dropped by the retention cap ({})",
            plural(a.dropped, "event occurrence"),
            a.cap
        ));
    }
    if a.coalesced > 0 {
        parts.push(format!(
            "{} folded into ×counts",
            plural(a.coalesced, "repeated occurrence")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiaryIndicatorInfo {
    pub events: usize,
    pub warnings: usize,
    pub outcome: DiaryOutcome,
    pub digest: String,
    pub partial: bool,
}

pub fn diary_indicator(diary: &RunDiary) -> DiaryIndicatorInfo {
    DiaryIndicatorInfo {
        events: diary.events.len(),
        warnings: diary.summary.warning_count,
        outcome: diary.summary.outcome,
        digest: diary.summary.digest.clone(),
        partial: diary.summary.partial == Some(true),
    }
}

/// "12 events" / "12 events · 2 warnings".
pub fn diary_indicator_text(diary: &RunDiary) -> String {
    let i = diary_indicator(diary);
    if i.warnings > 0 {
        format!(
            "{} · {}",
            plural(i.events, "event"),
            plural(i.warnings, "warning")
        )
    } else {
        plural(i.events, "event")
    }
}

/// Name / id of the run record that owns the diary (absent for cancelled and
/// errored diaries, which own no record).
#[derive(Debug, Clone, Default)]
pub struct DiaryExportContext {
    pub run_id: Option<String>,
    pub run_name: Option<String>,
}

fn sanitize_context(c: &DiaryExportContext) -> (String, String) {
    let clean = |v: &Option<String>| {
        v.as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| sanitize_diary_text(s, EXTERNAL_MESSAGE_CAP))
            .unwrap_or_default()
    };
    (clean(&c.run_id), clean(&c.run_name))
}

pub fn build_diary_json_export(diary: &RunDiary, context: &DiaryExportContext) -> DiaryJsonPayload {
    let mut payload = diary_to_json(diary);
    let (id, name) = sanitize_context(context);
    if !id.is_empty() || !name.is_empty() {
        payload.run = Some(DiaryRunContext {
            id: (!id.is_empty()).then_some(id),
            name: (!name.is_empty()).then_some(name),
        });
    }
    payload
}

/// An optional `run=…` line above the deterministic text body.
pub fn build_diary_text_export(diary: &RunDiary, context: &DiaryExportContext) -> String {
    let body = diary_to_text(diary);
    let (id, name) = sanitize_context(context);
    if id.is_empty() && name.is_empty() {
        return body;
    }
    format!(
        "run={}{}\n{body}",
        if name.is_empty() { "unnamed" } else { &name },
        if id.is_empty() {
            String::new()
        } else {
            format!(" ({id})")
        }
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiaryExportFormat {
    Json,
    Txt,
}

/// `<stem>-diary-<hash8>.<ext>`; the stem is the run name when known, else the
/// model name.
pub fn diary_export_filename(
    diary: &RunDiary,
    format: DiaryExportFormat,
    context: &DiaryExportContext,
) -> String {
    let stem = safe_filename(
        context
            .run_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(Some(diary.provenance.model_name.as_str()).filter(|s| !s.is_empty()))
            .unwrap_or("run"),
    );
    let hash8: String = diary.provenance.config_hash.chars().take(8).collect();
    let ext = match format {
        DiaryExportFormat::Json => "json",
        DiaryExportFormat::Txt => "txt",
    };
    format!("{stem}-diary-{hash8}.{ext}")
}
