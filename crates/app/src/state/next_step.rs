//! The canvas header's next-step pill: one short sentence saying what stands
//! between the model and a Run, or that it is ready.
//!
//! Nothing here validates.  The pill reads the live validation issues (the same
//! list as the toolbar's health pill, see [`super::validation`]) and only uses
//! the readiness checklist (`model_advisor::assess_model_readiness`) to phrase
//! the first blocking problem as an action: a model with no validation issue is
//! always "Ready", whatever the advisor would still suggest.
//!
//! The toolbar's status pill beside Run ([`status_pill`]) reads the same next
//! step, so the two pills never contradict each other; it only adds the run
//! outcome once a model is ready.

use openflume_core::model_advisor::{ReadinessStatus, ReadinessTargetKind, assess_model_readiness};
use openflume_core::schema::NetworkConfig;

use super::selection::Selection;
use super::validation::{PillTone, RunState, health_pill, is_authored, match_selection_from_error};

/// What clicking the pill does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextAction {
    /// Nothing to do (a solve is running).
    None,
    /// Start a run.
    Run,
    /// Show the Parts panel (nothing placed yet, or a part is missing).
    ShowParts,
    /// Select the element concerned.
    Select(Selection),
    /// Open the issues list.
    ShowIssues,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextTone {
    /// Something to add or set.
    Todo,
    /// A validation problem without a friendlier phrasing.
    Problem,
    Ready,
    Busy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextStep {
    pub text: String,
    pub tone: NextTone,
    pub action: NextAction,
}

/// The longest issue text the pill shows before cutting it.
const MAX_ISSUE_CHARS: usize = 48;

fn cut(text: &str) -> String {
    if text.chars().count() <= MAX_ISSUE_CHARS {
        text.to_string()
    } else {
        let mut s: String = text.chars().take(MAX_ISSUE_CHARS - 1).collect();
        s.push('…');
        s
    }
}

fn target_selection(kind: ReadinessTargetKind, id: &str) -> Selection {
    match kind {
        ReadinessTargetKind::Node => Selection::Node(id.to_string()),
        ReadinessTargetKind::SolidNode => Selection::SolidNode(id.to_string()),
        ReadinessTargetKind::Branch => Selection::Branch(id.to_string()),
        ReadinessTargetKind::Conductor => Selection::Conductor(id.to_string()),
    }
}

/// The next step for `config`, given the live validation `issues` and whether
/// a solve is running.
pub fn next_step(config: &NetworkConfig, issues: &[String], running: bool) -> NextStep {
    let step = |text: &str, tone, action| NextStep {
        text: text.to_string(),
        tone,
        action,
    };
    if running {
        return step("Solving…", NextTone::Busy, NextAction::None);
    }
    if !is_authored(config) {
        return step("Add a part to start", NextTone::Todo, NextAction::ShowParts);
    }
    if issues.is_empty() {
        return step("Ready — Run", NextTone::Ready, NextAction::Run);
    }
    // Phrase the first blocking problem as an action, in authoring order.
    for check in assess_model_readiness(config) {
        if check.status != ReadinessStatus::Todo {
            continue;
        }
        match check.id.as_str() {
            "topology" => {
                return step(
                    "Connect the nodes: drag from a port",
                    NextTone::Todo,
                    NextAction::ShowParts,
                );
            }
            "boundaries" => {
                let first = check.targets.as_ref().and_then(|t| t.first());
                return match first {
                    Some(t) => step(
                        &format!("Set the pressure and temperature of {}", t.id),
                        NextTone::Todo,
                        NextAction::Select(target_selection(t.kind, &t.id)),
                    ),
                    None => step(
                        "Add a boundary condition",
                        NextTone::Todo,
                        NextAction::ShowParts,
                    ),
                };
            }
            _ => {}
        }
    }
    let first = &issues[0];
    let more = if issues.len() > 1 {
        format!(" (+{})", issues.len() - 1)
    } else {
        String::new()
    };
    let action = match match_selection_from_error(first, config) {
        Some(sel) if issues.len() == 1 => NextAction::Select(sel),
        _ => NextAction::ShowIssues,
    };
    NextStep {
        text: format!("Fix: {}{more}", cut(first)),
        tone: NextTone::Problem,
        action,
    }
}

/// The status pill beside Run in the toolbar.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusPill {
    pub text: String,
    pub tone: PillTone,
    /// `· stale` suffix (a displayed result no longer matches the model).
    pub stale: bool,
    /// What clicking the pill does (the canvas pill's action when the pill
    /// carries a next step).
    pub action: NextAction,
}

/// The toolbar's status pill, read from the same next step as the canvas
/// header so the two never disagree.
///
/// First match wins: a solve in flight (solving, loading fluid properties);
/// a model that is not ready (the next step's own words: add a part, connect,
/// set a boundary, fix an issue), or "Nothing to solve yet" right after Run
/// was pressed on an empty model (`refused`); a run the preflight blocked
/// (`blocked`, its first error); the last run's outcome (converged / not
/// converged / cancelled); "Ready to solve".
pub fn status_pill(
    step: &NextStep,
    run: RunState,
    stale: bool,
    blocked: Option<&str>,
    refused: bool,
) -> StatusPill {
    let pill = |text: String, tone, action| StatusPill {
        text,
        tone,
        stale: false,
        action,
    };
    let from_health = |p: super::validation::HealthPill| StatusPill {
        text: p.text,
        tone: p.tone,
        stale: p.stale,
        action: NextAction::None,
    };
    match step.tone {
        NextTone::Busy => from_health(health_pill(&[], run, stale)),
        NextTone::Todo | NextTone::Problem => {
            let text = if refused && step.action == NextAction::ShowParts {
                "Nothing to solve yet — add a part to start".to_string()
            } else {
                step.text.clone()
            };
            let tone = if step.tone == NextTone::Todo {
                PillTone::Warn
            } else {
                PillTone::Danger
            };
            pill(text, tone, step.action.clone())
        }
        NextTone::Ready => match (blocked, run) {
            (Some(e), _) => pill(
                format!("Run blocked: {}", cut(e)),
                PillTone::Danger,
                NextAction::ShowIssues,
            ),
            (None, RunState::Idle) => {
                pill("Ready to solve".into(), PillTone::Muted, NextAction::Run)
            }
            (None, run) => from_health(health_pill(&[], run, stale)),
        },
    }
}
