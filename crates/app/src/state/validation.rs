//! Live validation, the health pill and per-element status.
//!
//! Validation is live: it re-runs [`DEBOUNCE_MS`] after each config change so the
//! issues pill is current without a Run.  It is synchronous and local.  A fresh,
//! untouched model (no nodes / branches / conductors yet) is NOT validated: "No
//! branches defined" on an empty Untitled canvas is noise, not feedback.

use std::collections::HashMap;

use openflume_core::model_advisor::assess_model_readiness;
use openflume_core::schema::NetworkConfig;
use openflume_core::validate::validate_network;

use super::selection::Selection;

/// Debounce between a config change and the validation pass.
pub const DEBOUNCE_MS: f64 = 300.0;

/// True once anything has been authored (the "quiet empty model" rule).
pub fn is_authored(config: &NetworkConfig) -> bool {
    config.nodes.len()
        + config.solid_nodes.as_ref().map_or(0, Vec::len)
        + config.branches.len()
        + config.conductors.as_ref().map_or(0, Vec::len)
        + config.interfaces.as_ref().map_or(0, Vec::len)
        > 0
}

/// Validation issues of `config` (empty for an unauthored model).
pub fn live_issues(config: &NetworkConfig) -> Vec<String> {
    if is_authored(config) {
        validate_network(config)
    } else {
        Vec::new()
    }
}

/// The debounced validation state machine.  Injected clock, so the policy is
/// testable without waiting.
#[derive(Debug, Clone, Default)]
pub struct LiveValidation {
    /// Shared so the shell can hand this frame's list to every panel without
    /// copying it.
    issues: std::sync::Arc<[String]>,
    /// Revision the current `issues` were computed for.
    validated: Option<u64>,
    /// Revision awaiting validation and when it becomes due.
    pending: Option<(u64, f64)>,
}

/// What the caller should do after a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Poll {
    /// Nothing scheduled.
    Idle,
    /// A pass is scheduled in this many milliseconds (request a repaint then).
    Pending(f64),
    /// A pass just ran; `issues()` is fresh.
    Updated,
}

impl LiveValidation {
    pub fn issues(&self) -> &[String] {
        &self.issues
    }

    /// The current issues as a shared snapshot (a reference count, not a copy).
    pub fn shared_issues(&self) -> std::sync::Arc<[String]> {
        std::sync::Arc::clone(&self.issues)
    }

    /// Advance the machine at `now_ms` for the document `revision`.  The first
    /// tick for a revision starts the debounce (the very first pass after boot
    /// is debounced too, so the pill never flashes during hydration).
    pub fn tick(&mut self, now_ms: f64, revision: u64, config: &NetworkConfig) -> Poll {
        if self.validated == Some(revision) {
            self.pending = None;
            return Poll::Idle;
        }
        let due = match self.pending {
            Some((rev, due)) if rev == revision => due,
            _ => {
                let due = now_ms + DEBOUNCE_MS;
                self.pending = Some((revision, due));
                due
            }
        };
        if now_ms >= due {
            self.issues = live_issues(config).into();
            self.validated = Some(revision);
            self.pending = None;
            Poll::Updated
        } else {
            Poll::Pending(due - now_ms)
        }
    }

    /// Validate immediately (before a solve, or after a load that should show
    /// its issues at once).
    pub fn validate_now(&mut self, revision: u64, config: &NetworkConfig) {
        self.issues = live_issues(config).into();
        self.validated = Some(revision);
        self.pending = None;
    }
}

/// Match validation-error text to a concrete element so clicking an issue
/// selects the offender.  `validate_network` emits plain strings like "Boundary
/// node N1 missing pressure": a best-effort word-boundary match, earliest
/// occurrence wins.
pub fn match_selection_from_error(message: &str, config: &NetworkConfig) -> Option<Selection> {
    type Make = fn(String) -> Selection;
    let candidates: Vec<(&str, Make)> = config
        .nodes
        .iter()
        .map(|n| {
            (
                n.id.as_str(),
                (|id: String| Selection::Node(id.into())) as fn(String) -> Selection,
            )
        })
        .chain(config.branches.iter().map(|b| {
            (
                b.id.as_str(),
                (|id: String| Selection::Branch(id.into())) as fn(String) -> Selection,
            )
        }))
        .chain(config.solid_nodes.iter().flatten().map(|n| {
            (
                n.id.as_str(),
                (|id: String| Selection::SolidNode(id.into())) as fn(String) -> Selection,
            )
        }))
        .chain(config.conductors.iter().flatten().map(|c| {
            (
                c.id.as_str(),
                (|id: String| Selection::Conductor(id.into())) as fn(String) -> Selection,
            )
        }))
        .chain(config.interfaces.iter().flatten().map(|i| {
            (
                i.id.as_str(),
                (|id: String| Selection::Interface(id.into())) as fn(String) -> Selection,
            )
        }))
        .chain(
            config
                .shafts
                .iter()
                .flatten()
                .map(|s| (s.id.as_str(), Selection::Shaft as fn(String) -> Selection)),
        )
        .chain(config.tanks.iter().flatten().map(|t| {
            (
                t.id.as_str(),
                (|id: String| Selection::Tank(id.into())) as fn(String) -> Selection,
            )
        }))
        .chain(
            config
                .groups
                .iter()
                .flatten()
                .map(|g| (g.id.as_str(), Selection::Group as fn(String) -> Selection)),
        )
        .collect();
    let mut best: Option<(usize, Selection)> = None;
    for (id, make) in candidates {
        if let Some(index) = find_word(message, id)
            && best.as_ref().is_none_or(|(i, _)| index < *i)
        {
            best = Some((index, make(id.to_string())));
        }
    }
    best.map(|(_, sel)| sel)
}

/// The inspector field a validation message names on the element
/// `match_selection_from_error` picked, as its parameter path
/// (`branch 'p1'.lockedRotorK`): the earliest field key in the message.
pub fn match_field_from_error(
    message: &str,
    config: &NetworkConfig,
    sel: &Selection,
) -> Option<String> {
    let Selection::Branch(id) = sel else {
        return None;
    };
    let branch = config.branches.iter().find(|b| b.id == *id)?;
    super::fields::branch_fields(branch.component.type_name())
        .iter()
        .filter_map(|d| find_word(message, d.key).map(|i| (i, d.key)))
        .min_by_key(|(i, _)| *i)
        .map(|(_, key)| format!("branch '{id}'.{key}"))
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte index of the first occurrence of `needle` bounded like the regex
/// `\bneedle\b`: a word boundary (a word / non-word transition, the string edge
/// counting as non-word) on both sides.
fn find_word(haystack: &str, needle: &str) -> Option<usize> {
    let first = needle.chars().next()?;
    let last = needle.chars().next_back()?;
    let mut from = 0;
    while let Some(rel) = haystack[from..].find(needle) {
        let start = from + rel;
        let end = start + needle.len();
        let prev = haystack[..start]
            .chars()
            .next_back()
            .is_some_and(is_word_char);
        let next = haystack[end..].chars().next().is_some_and(is_word_char);
        if prev != is_word_char(first) && next != is_word_char(last) {
            return Some(start);
        }
        from = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// Element id → the messages that flag it.
pub type Flags = HashMap<String, Vec<String>>;

/// Elements flagged by a validation error (red) or a readiness target
/// (amber), each with the messages that flag it: the validation errors that
/// name it, or "Check label: detail" for each readiness check that targets it.
/// Errors win over warnings on the same element.
pub fn flagged_elements(config: &NetworkConfig, issues: &[String]) -> (Flags, Flags) {
    let mut errors = Flags::new();
    for issue in issues {
        if let Some(sel) = match_selection_from_error(issue, config)
            && let Some(id) = sel.id()
        {
            errors
                .entry(id.to_string())
                .or_default()
                .push(issue.clone());
        }
    }
    let mut warns = Flags::new();
    for check in assess_model_readiness(config) {
        if check.status == openflume_core::model_advisor::ReadinessStatus::Ok {
            continue;
        }
        let line = format!("{}: {}", check.label, check.detail);
        for t in check.targets.iter().flatten() {
            if errors.contains_key(&t.id) {
                continue;
            }
            let lines = warns.entry(t.id.clone()).or_default();
            if !lines.contains(&line) {
                lines.push(line.clone());
            }
        }
    }
    (errors, warns)
}

/// Status icon of an outline row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowStatus {
    None,
    /// Amber triangle, "Needs attention" (a readiness check flags it).
    Warn,
    /// Red circle, "Error" (a validation error names it).
    Error,
}

/// The row status of element `id` and its tooltip: the messages that flag it,
/// one per line.
pub fn element_status(id: &str, errors: &Flags, warns: &Flags) -> (RowStatus, Option<String>) {
    if let Some(lines) = errors.get(id) {
        (RowStatus::Error, Some(lines.join("\n")))
    } else if let Some(lines) = warns.get(id) {
        (RowStatus::Warn, Some(lines.join("\n")))
    } else {
        (RowStatus::None, None)
    }
}

/// Run state shown by the health pill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RunState {
    Idle,
    LoadingFluids,
    Running,
    Cancelled,
    /// Steady (`iterations`) or transient (`steps`) outcome.
    Done {
        converged: bool,
        count: usize,
        residual: Option<f64>,
        transient: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    Danger,
    Info,
    Warn,
    Ok,
    Muted,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HealthPill {
    pub text: String,
    pub tone: PillTone,
    /// `· stale` suffix (a displayed result no longer matches the model).
    pub stale: bool,
    /// Clickable: opens the issues popover.
    pub opens_issues: bool,
}

/// Priority order, first match wins: issues; loading fluid properties; solving;
/// cancelled; converged / not converged; ready to solve.
pub fn health_pill(issues: &[String], run: RunState, stale: bool) -> HealthPill {
    let plain = |text: &str, tone| HealthPill {
        text: text.into(),
        tone,
        stale: false,
        opens_issues: false,
    };
    if !issues.is_empty() {
        let n = issues.len();
        return HealthPill {
            text: format!("{n} issue{} to fix", if n == 1 { "" } else { "s" }),
            tone: PillTone::Danger,
            stale: false,
            opens_issues: true,
        };
    }
    match run {
        RunState::LoadingFluids => plain("Loading fluid properties…", PillTone::Info),
        RunState::Running => plain("Solving…", PillTone::Info),
        RunState::Cancelled => plain("Canceled", PillTone::Warn),
        RunState::Done {
            converged,
            count,
            residual,
            transient,
        } => {
            let head = if converged {
                "Converged"
            } else {
                "Not converged"
            };
            let tail = if transient {
                format!("{count} step{}", if count == 1 { "" } else { "s" })
            } else {
                let r = residual
                    .map(|r| format!(" · residual {}", super::js_fmt::to_exponential(r, 2)))
                    .unwrap_or_default();
                format!("{count} iter{r}")
            };
            HealthPill {
                text: format!("{head} · {tail}"),
                tone: if converged {
                    PillTone::Ok
                } else {
                    PillTone::Danger
                },
                stale,
                opens_issues: false,
            }
        }
        RunState::Idle => plain("Ready to solve", PillTone::Muted),
    }
}
