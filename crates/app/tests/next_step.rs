//! The canvas header's next-step pill (`state::next_step`): phrased from the
//! live validation issues and the readiness checklist, never validating itself.
mod common;

use common::*;
use openflume_app::state::next_step::{NextAction, NextTone, next_step};
use openflume_app::state::selection::Selection;
use openflume_app::state::validation::live_issues;
use serde_json::json;

fn net(
    nodes: serde_json::Value,
    branches: serde_json::Value,
) -> openflume_core::schema::NetworkConfig {
    decode(json!({
        "meta": { "name": "N", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches
    }))
}

#[test]
fn an_empty_model_asks_for_a_part() {
    let c = net(json!([]), json!([]));
    let s = next_step(&c, &live_issues(&c), false);
    assert_eq!(s.text, "Add a part to start");
    assert_eq!(s.action, NextAction::ShowParts);
}

#[test]
fn unconnected_nodes_ask_for_a_connection() {
    let c = net(
        json!([{ "id": "B1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }]),
        json!([]),
    );
    let issues = live_issues(&c);
    assert!(
        !issues.is_empty(),
        "validation flags a model with no branch"
    );
    let s = next_step(&c, &issues, false);
    assert_eq!(s.text, "Connect the nodes: drag from a port");
    assert_eq!(s.tone, NextTone::Todo);
}

#[test]
fn a_network_without_a_boundary_asks_for_one() {
    let c = net(
        json!([
            { "id": "N1", "type": "internal", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300, "volume": 0.1 },
            { "id": "N2", "type": "internal", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300, "volume": 0.1 }
        ]),
        json!([{ "id": "b1", "from": "N1", "to": "N2",
                 "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }]),
    );
    let issues = live_issues(&c);
    assert!(!issues.is_empty());
    assert_eq!(
        next_step(&c, &issues, false).text,
        "Add a boundary condition"
    );
}

#[test]
fn an_incomplete_boundary_is_named_and_selected_on_click() {
    let c = net(
        json!([
            { "id": "B1", "type": "boundary", "x": 0, "y": 0, "temperature": 300 },
            { "id": "B2", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
        ]),
        json!([{ "id": "b1", "from": "B1", "to": "B2",
                 "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }]),
    );
    let issues = live_issues(&c);
    assert!(!issues.is_empty());
    let s = next_step(&c, &issues, false);
    assert_eq!(s.text, "Set the pressure and temperature of B1");
    assert_eq!(s.action, NextAction::Select(Selection::Node("B1".into())));
}

#[test]
fn a_valid_model_is_ready_and_a_running_one_is_busy() {
    let c = cfg("Ready");
    assert!(live_issues(&c).is_empty());
    let s = next_step(&c, &[], false);
    assert_eq!(s.text, "Ready — Run");
    assert_eq!(s.action, NextAction::Run);
    assert_eq!(s.tone, NextTone::Ready);
    assert_eq!(next_step(&c, &[], true).action, NextAction::None);
}

#[test]
fn other_issues_are_shown_as_fix_with_a_count() {
    let c = cfg("Issues");
    let issues = vec![
        "Branch b1 has a negative length".to_string(),
        "Something else entirely".to_string(),
    ];
    let s = next_step(&c, &issues, false);
    assert_eq!(s.text, "Fix: Branch b1 has a negative length (+1)");
    assert_eq!(s.tone, NextTone::Problem);
    assert_eq!(s.action, NextAction::ShowIssues);
    let one = next_step(&c, &issues[..1], false);
    assert_eq!(
        one.action,
        NextAction::Select(Selection::Branch("b1".into()))
    );
    // a long message is cut
    let long = vec!["x".repeat(200)];
    assert!(next_step(&c, &long, false).text.chars().count() < 60);
}

// ── the toolbar's status pill reads the same next step ─────────────────

#[test]
fn the_status_pill_follows_the_next_step() {
    use openflume_app::state::next_step::status_pill;
    use openflume_app::state::validation::{PillTone, RunState};
    let empty = net(json!([]), json!([]));
    let step = next_step(&empty, &live_issues(&empty), false);
    let p = status_pill(&step, RunState::Idle, false, None, false);
    assert_eq!(
        p.text, step.text,
        "one rule: the empty model asks for a part"
    );
    assert_eq!(
        (p.tone, p.action.clone()),
        (PillTone::Warn, NextAction::ShowParts)
    );
    let p = status_pill(&step, RunState::Idle, false, None, true);
    assert_eq!(p.text, "Nothing to solve yet — add a part to start");
    // a ready model: ready to solve, then the run's outcome
    let ready = openflume_app::state::next_step::NextStep {
        text: "Ready — Run".into(),
        tone: NextTone::Ready,
        action: NextAction::Run,
    };
    assert_eq!(
        status_pill(&ready, RunState::Idle, false, None, false).text,
        "Ready to solve"
    );
    let done = RunState::Done {
        converged: true,
        count: 12,
        residual: Some(3.2e-9),
        transient: false,
    };
    let p = status_pill(&ready, done, true, None, false);
    assert_eq!(p.text, "Converged · 12 iter · residual 3.20e-9");
    assert!(p.stale);
    // a run the preflight refused explains itself
    let p = status_pill(
        &ready,
        RunState::Idle,
        false,
        Some("No nodes defined"),
        false,
    );
    assert_eq!(p.text, "Run blocked: No nodes defined");
    assert_eq!(p.action, NextAction::ShowIssues);
    // issues outrank the last outcome, in the next step's words
    let c = net(
        json!([{ "id": "B1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }]),
        json!([]),
    );
    let step = next_step(&c, &live_issues(&c), false);
    let p = status_pill(&step, done, false, None, false);
    assert_eq!(p.text, "Connect the nodes: drag from a port");
}
