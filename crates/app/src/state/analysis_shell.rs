//! View-model helpers for the Results header strip (port of `analysisShell.ts`):
//! all wording and tone decisions in one tested place.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStripOutcome {
    Converged,
    NotConverged,
    Running,
    Cancelled,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStripTone {
    Ok,
    Warn,
    Danger,
    Info,
    Muted,
}

#[derive(Debug, Clone, Default)]
pub struct RunStripState {
    /// Displayed run's record name; blank → "Latest run".
    pub run_name: Option<String>,
    pub mode: Option<&'static str>,
    pub outcome: Option<RunStripOutcome>,
    /// Extra evidence, e.g. "12 iter · res 3.20e-9".
    pub outcome_detail: Option<String>,
    pub stale: bool,
    /// Cancelled / errored run: evidence ends at the last progress update.
    pub partial: bool,
    pub baseline_name: Option<String>,
    pub run_count: usize,
    pub diary_event_count: Option<usize>,
    pub diary_warning_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStripView {
    pub title: String,
    pub mode_text: Option<String>,
    pub outcome_text: Option<&'static str>,
    pub outcome_tone: RunStripTone,
    pub detail_text: Option<String>,
    pub stale: bool,
    pub partial: bool,
    pub baseline_text: Option<String>,
    pub runs_badge: Option<String>,
    pub diary_badge: Option<String>,
    pub diary_badge_warn: bool,
    pub status_text: String,
}

pub fn run_strip_outcome_text(o: RunStripOutcome) -> &'static str {
    match o {
        RunStripOutcome::Converged => "converged",
        RunStripOutcome::NotConverged => "NOT converged",
        RunStripOutcome::Running => "running",
        RunStripOutcome::Cancelled => "cancelled",
        RunStripOutcome::Error => "error",
    }
}

pub fn run_strip_outcome_tone(o: RunStripOutcome) -> RunStripTone {
    match o {
        RunStripOutcome::Converged => RunStripTone::Ok,
        RunStripOutcome::NotConverged => RunStripTone::Warn,
        RunStripOutcome::Running => RunStripTone::Info,
        RunStripOutcome::Cancelled => RunStripTone::Muted,
        RunStripOutcome::Error => RunStripTone::Danger,
    }
}

/// The record name, or "Latest run" for a live / fresh result.
pub fn run_strip_title(run_name: Option<&str>) -> String {
    match run_name.map(str::trim) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => "Latest run".into(),
    }
}

pub fn run_strip_view(state: &RunStripState) -> RunStripView {
    let title = run_strip_title(state.run_name.as_deref());
    let mode_text = state.mode.map(str::to_string);
    let outcome_text = state.outcome.map(run_strip_outcome_text);
    let outcome_tone = state
        .outcome
        .map_or(RunStripTone::Muted, run_strip_outcome_tone);
    let detail_text = state
        .outcome_detail
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string);
    let baseline_name = state
        .baseline_name
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty());
    let baseline_text = baseline_name.map(|b| format!("Baseline: {b}"));
    let diary_badge = state.diary_event_count.map(|n| n.to_string());
    let diary_badge_warn = state.diary_event_count.is_some() && state.diary_warning_count > 0;

    let mut parts = vec![format!("Showing {title}")];
    if let Some(m) = &mode_text {
        parts.push(m.clone());
    }
    if let Some(o) = outcome_text {
        parts.push(match &detail_text {
            Some(d) => format!("{o} ({d})"),
            None => o.to_string(),
        });
    }
    if state.stale {
        parts.push("stale — rerun before design use".into());
    }
    if state.partial {
        parts.push("partial data".into());
    }
    if let Some(b) = baseline_name {
        parts.push(format!("compared against baseline {b}"));
    }
    RunStripView {
        title,
        mode_text,
        outcome_text,
        outcome_tone,
        detail_text,
        stale: state.stale,
        partial: state.partial,
        baseline_text,
        runs_badge: (state.run_count > 0).then(|| state.run_count.to_string()),
        diary_badge,
        diary_badge_warn,
        status_text: format!("{}.", parts.join(" · ")),
    }
}
