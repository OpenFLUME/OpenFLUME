//! Runtime-level tests of `logic_runtime` (declarative registers + logic
//! rules).
//!
//! The TypeScript suite exercises the runtime only through solves
//! (`usercodeIntegration.test.ts`, "logic runtime — steady / transient
//! lifecycle"); those solver-driven cases stay pending with the solver
//! (`tests/declarative_components.rs::pending`).  The cases here drive the
//! runtime directly with a mock state and check the same documented
//! semantics: default hook, the scope (`t`, `dt`, `iter`, `residual`,
//! `node()`, `branch()`, `solid()`, `reg()`), simultaneous commit of `set`,
//! visibility of earlier writes, register creation, `stop` / `reason`,
//! speculative-write rollback, loud failures, and `create_logic_runtime`.

use std::sync::Arc;

use indexmap::IndexMap;
use openflume_core::config::decode_network_config;
use openflume_core::logic_runtime::{
    LogicEventInfo, LogicRuntime, LogicStateScope, StateRecord, create_logic_runtime,
    logic_result_fields,
};
use openflume_core::schema::{HookEvent, LogicRule};
use openflume_core::usercode::expression::{ExpressionError, ExpressionPhase};
use serde_json::{Value, json};

struct Mock;

fn record(pairs: &[(&str, f64)]) -> StateRecord {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

impl LogicStateScope for Mock {
    fn node(&self, id: &str) -> Result<StateRecord, ExpressionError> {
        match id {
            "M" => Ok(record(&[("P", 150000.0), ("T", 300.0), ("rho", 998.0)])),
            _ => Err(ExpressionError::evaluate(format!("Unknown node \"{id}\""))),
        }
    }

    fn branch(&self, id: &str) -> Result<StateRecord, ExpressionError> {
        match id {
            "r1" => Ok(record(&[("mdot", 2.5)])),
            _ => Err(ExpressionError::evaluate(format!(
                "Unknown branch \"{id}\""
            ))),
        }
    }

    fn solid(&self, id: &str) -> Result<StateRecord, ExpressionError> {
        match id {
            "wall" => Ok(record(&[("T", 350.0)])),
            _ => Err(ExpressionError::evaluate(format!("Unknown solid \"{id}\""))),
        }
    }
}

fn state() -> Arc<dyn LogicStateScope> {
    Arc::new(Mock)
}

fn rules(v: Value) -> Vec<LogicRule> {
    serde_json::from_value(v).unwrap()
}

fn regs(v: Value) -> IndexMap<String, f64> {
    serde_json::from_value(v).unwrap()
}

fn runtime(registers: Value, logic: Value) -> LogicRuntime {
    LogicRuntime::new(Some(&regs(registers)), Some(&rules(logic))).unwrap()
}

fn at(t: f64) -> LogicEventInfo {
    LogicEventInfo {
        t,
        ..LogicEventInfo::default()
    }
}

#[test]
fn rules_default_to_the_step_accepted_hook_and_fire_only_on_their_event() {
    let mut rt = runtime(
        json!({ "hits": 0, "initialized": 0 }),
        json!([
            { "id": "init", "on": "init", "when": "1", "set": { "initialized": "1" } },
            { "id": "count", "when": "1", "set": { "hits": "hits + 1" } },
        ]),
    );
    rt.fire(HookEvent::Init, &state(), at(0.0)).unwrap();
    assert_eq!(rt.register_value("initialized"), Some(1.0));
    assert_eq!(rt.register_value("hits"), Some(0.0));
    for _ in 0..3 {
        rt.fire(HookEvent::StepAccepted, &state(), at(0.1)).unwrap();
    }
    assert_eq!(rt.register_value("hits"), Some(3.0));
    rt.fire(HookEvent::SolveEnd, &state(), at(0.3)).unwrap();
    assert_eq!(rt.register_value("hits"), Some(3.0));
}

#[test]
fn the_scope_carries_event_info_state_accessors_and_registers() {
    let mut rt = runtime(
        json!({ "acc": 0, "midP": 0, "lastMdot": 0, "wallT": 0, "iters": 0, "res": 0 }),
        json!([{ "id": "r", "when": "1", "set": {
            "acc": "acc + dt", "midP": "node('M').P", "lastMdot": "branch('r1').mdot",
            "wallT": "solid('wall').T", "iters": "iter", "res": "residual" } }]),
    );
    let info = LogicEventInfo {
        t: 0.5,
        dt: Some(0.01),
        iter: Some(7.0),
        residual: Some(1e-9),
    };
    rt.fire(HookEvent::StepAccepted, &state(), info).unwrap();
    rt.fire(HookEvent::StepAccepted, &state(), info).unwrap();
    assert!((rt.register_value("acc").unwrap() - 0.02).abs() < 1e-15);
    assert_eq!(rt.register_value("midP"), Some(150000.0));
    assert_eq!(rt.register_value("lastMdot"), Some(2.5));
    assert_eq!(rt.register_value("wallT"), Some(350.0));
    assert_eq!(rt.register_value("iters"), Some(7.0));
    assert_eq!(rt.register_value("res"), Some(1e-9));
}

#[test]
fn optional_scope_members_are_absent_when_not_provided() {
    let mut rt = runtime(
        json!({ "x": 0 }),
        json!([{ "id": "r", "when": "1", "set": { "x": "dt" } }]),
    );
    let err = rt
        .fire(HookEvent::StepAccepted, &state(), at(0.0))
        .unwrap_err();
    assert_eq!(err.phase, ExpressionPhase::Evaluate);
    assert!(
        err.message
            .starts_with("Logic rule \"r\" set \"x\" (stepAccepted):"),
        "{}",
        err.message
    );
}

#[test]
fn set_expressions_see_the_pre_assignment_scope_so_assignments_swap() {
    let mut rt = runtime(
        json!({ "a": 1, "b": 2 }),
        json!([{ "id": "swap", "when": "1", "set": { "a": "b", "b": "a" } }]),
    );
    rt.fire(HookEvent::StepAccepted, &state(), at(0.0)).unwrap();
    assert_eq!(rt.register_value("a"), Some(2.0));
    assert_eq!(rt.register_value("b"), Some(1.0));
}

#[test]
fn earlier_rules_writes_are_visible_to_later_rules_and_assignment_creates_registers() {
    let mut rt = runtime(
        json!({}),
        json!([
            { "id": "first", "when": "1", "set": { "fresh": "4" } },
            { "id": "second", "when": "fresh > 3", "set": { "derived": "fresh * 2" } },
        ]),
    );
    rt.fire(HookEvent::StepAccepted, &state(), at(0.0)).unwrap();
    assert_eq!(rt.register_value("fresh"), Some(4.0));
    assert_eq!(rt.register_value("derived"), Some(8.0));
    assert_eq!(rt.size(), 2);
}

#[test]
fn fixed_scope_names_win_over_a_colliding_register_which_stays_reachable_via_reg() {
    let mut rt = runtime(
        json!({ "t": 99, "out1": 0, "out2": 0 }),
        json!([{ "id": "r", "when": "1", "set": { "out1": "t", "out2": "reg('t')" } }]),
    );
    rt.fire(HookEvent::StepAccepted, &state(), at(0.25))
        .unwrap();
    assert_eq!(rt.register_value("out1"), Some(0.25));
    assert_eq!(rt.register_value("out2"), Some(99.0));
}

#[test]
fn a_rule_whose_when_is_falsy_writes_nothing() {
    let mut rt = runtime(
        json!({ "x": 5 }),
        json!([{ "id": "r", "when": "t > 1", "set": { "x": "0" } }]),
    );
    rt.fire(HookEvent::StepAccepted, &state(), at(0.5)).unwrap();
    assert_eq!(rt.register_value("x"), Some(5.0));
    rt.fire(HookEvent::StepAccepted, &state(), at(1.5)).unwrap();
    assert_eq!(rt.register_value("x"), Some(0.0));
}

#[test]
fn stop_rules_record_user_termination_with_the_first_reason() {
    let mut rt = runtime(
        json!({}),
        json!([
            { "id": "s1", "when": "t > 1", "stop": true, "reason": "limit reached" },
            { "id": "s2", "when": "t > 1", "stop": true },
        ]),
    );
    rt.fire(HookEvent::StepAccepted, &state(), at(0.5)).unwrap();
    assert!(!rt.user_terminated);
    rt.fire(HookEvent::StepAccepted, &state(), at(2.0)).unwrap();
    assert!(rt.user_terminated);
    assert_eq!(rt.termination_reason.as_deref(), Some("limit reached"));
    let fields = logic_result_fields(Some(&rt));
    assert_eq!(fields.user_terminated, Some(true));
    assert_eq!(fields.termination_reason.as_deref(), Some("limit reached"));

    let mut rt = runtime(
        json!({}),
        json!([{ "id": "only", "when": "1", "stop": true }]),
    );
    rt.fire(HookEvent::StepAccepted, &state(), at(0.0)).unwrap();
    assert_eq!(
        rt.termination_reason.as_deref(),
        Some("stop requested by logic rule \"only\"")
    );
}

#[test]
fn speculative_writes_roll_back_through_snapshot_and_restore() {
    let mut rt = runtime(
        json!({ "n": 0 }),
        json!([{ "id": "r", "on": "stepStart", "when": "1", "set": { "n": "n + 1" } }]),
    );
    let snap = rt.snapshot();
    rt.fire(HookEvent::StepStart, &state(), at(0.0)).unwrap();
    assert_eq!(rt.register_value("n"), Some(1.0));
    rt.restore(&snap);
    assert_eq!(rt.register_value("n"), Some(0.0));
    assert_eq!(rt.final_registers(), regs(json!({ "n": 0 })));
}

#[test]
fn rules_fail_loudly_on_unknown_registers_nodes_and_non_finite_results() {
    let mut rt = runtime(
        json!({}),
        json!([{ "id": "bad", "on": "init", "when": "reg('nope') > 0" }]),
    );
    let e = rt.fire(HookEvent::Init, &state(), at(0.0)).unwrap_err();
    assert!(
        e.message.contains("Unknown register \"nope\""),
        "{}",
        e.message
    );
    assert!(e.message.starts_with("Logic rule \"bad\" when (init):"));

    let mut rt = runtime(
        json!({}),
        json!([{ "id": "bad", "on": "init", "when": "node('ghost').P > 0" }]),
    );
    let e = rt.fire(HookEvent::Init, &state(), at(0.0)).unwrap_err();
    assert!(
        e.message.contains("Unknown node \"ghost\""),
        "{}",
        e.message
    );

    let mut rt = runtime(
        json!({ "x": 1 }),
        json!([{ "id": "inf", "when": "1", "set": { "x": "1 / 0" } }]),
    );
    let e = rt
        .fire(HookEvent::StepAccepted, &state(), at(0.0))
        .unwrap_err();
    assert!(
        e.message.contains("produced a non-finite value"),
        "{}",
        e.message
    );
    assert_eq!(
        rt.register_value("x"),
        Some(1.0),
        "no partial commit on failure"
    );
}

#[test]
fn parse_errors_surface_at_construction_with_the_rule_id() {
    let e = LogicRuntime::new(None, Some(&rules(json!([{ "id": "p", "when": "1 +" }]))))
        .err()
        .unwrap();
    assert_eq!(e.phase, ExpressionPhase::Parse);
    assert!(
        e.message.starts_with("Logic rule \"p\" when:"),
        "{}",
        e.message
    );
    let e = LogicRuntime::new(
        None,
        Some(&rules(
            json!([{ "id": "p", "when": "1", "set": { "a": "((" } }]),
        )),
    )
    .err()
    .unwrap();
    assert!(
        e.message.starts_with("Logic rule \"p\" set \"a\":"),
        "{}",
        e.message
    );
}

#[test]
fn create_logic_runtime_is_none_without_registers_or_rules() {
    let base = json!({
        "meta": { "name": "x", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 10 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [], "branches": [],
    });
    let cfg = decode_network_config(&base).unwrap();
    assert!(create_logic_runtime(&cfg).unwrap().is_none());
    assert_eq!(logic_result_fields(None), Default::default());

    let mut with_regs = base.clone();
    with_regs["registers"] = json!({ "a": 1 });
    let cfg = decode_network_config(&with_regs).unwrap();
    let rt = create_logic_runtime(&cfg).unwrap().unwrap();
    assert_eq!(rt.size(), 1);
    let fields = logic_result_fields(Some(&rt));
    assert_eq!(fields.user_terminated, None);
    assert_eq!(fields.final_registers, Some(regs(json!({ "a": 1 }))));

    let mut empty_logic = base;
    empty_logic["logic"] = json!([]);
    let cfg = decode_network_config(&empty_logic).unwrap();
    assert!(create_logic_runtime(&cfg).unwrap().is_none());
}
