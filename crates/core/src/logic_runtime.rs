//! Runtime for the declarative user-logic layer (`NetworkConfig::registers`
//! and `logic`): named numeric registers plus `LogicRule` expressions fired
//! at the solve lifecycle events (`HookEvent`).
//!
//! Port of `src/core/logicRuntime.ts`.
//!
//! Expression scope (built on the `usercode::expression` evaluator and its
//! builtins — min/max/abs/sqrt/exp/log/sin/cos/tanh/clamp/smoothstep/pi):
//!
//! - `t` — event time \[s\] (candidate end time at stepStart/stepRejected,
//!   accepted end time at stepAccepted, 0 at init / for steady solves, endTime
//!   at converged/solveEnd of a completed transient)
//! - `dt` — step size \[s\] (transient step events only)
//! - `iter` — solver iteration count (steady: outer iteration via the
//!   progress callback; transient stepAccepted: inner-Newton iteration count
//!   of the accepted step)
//! - `residual` — solver residual at the event (same availability as `iter`)
//! - `node(id)` — `{ P, T, rho }` of a FLUID node (plus `h`, `quality` for
//!   realFluid); fails on an unknown id
//! - `branch(id)` — `{ mdot }` of a branch; fails on an unknown id
//! - `solid(id)` — `{ T }` of a solid/ambient node; fails on an unknown id
//! - `reg(name)` — current value of a register; fails on an unknown name
//!
//! Registers are ALSO readable as bare identifiers (`reg('x') ≡ x`), but the
//! fixed scope names above take precedence — a register named e.g. `t` is
//! only reachable via `reg('t')`.
//!
//! Semantics:
//!
//! - Rules are tied to `on` (default `stepAccepted`).  At an event, each
//!   matching rule's `when` is evaluated; if truthy, every `set` expression
//!   is evaluated against the PRE-assignment scope of that rule and the
//!   writes are then committed together (so `set: {a:'b', b:'a'}` swaps).
//! - Writes by earlier rules at the same event ARE visible to later rules.
//! - Assignment may create a register that was not declared in `registers`
//!   (declared registers are just initial values).
//! - `stop: true` on a fired rule requests user termination: the runtime
//!   records `user_terminated` (+ `termination_reason` from `reason`) and the
//!   solver returns the current partial result at the next safe point.
//! - ADAPTIVE TRANSIENT discipline: stepStart fires before each candidate
//!   solve; its register writes are SPECULATIVE.  If the candidate is
//!   rejected the registers are rolled back to the pre-candidate snapshot
//!   BEFORE stepRejected fires, so a rejected candidate leaves no persistent
//!   register trace.  stepAccepted fires only on the accepted persistent
//!   state.

use std::sync::Arc;

use indexmap::IndexMap;

use crate::schema::{HookEvent, LogicRule, NetworkConfig};
use crate::usercode::expression::{
    CompiledExpression, ExpressionError, ExpressionPhase, Scope, Value, compile_expression,
};

/// Numeric properties of one state object handed to an expression
/// (`node(id)` → `{ P, T, … }`).
pub type StateRecord = IndexMap<String, f64>;

/// State accessors handed to the runtime by the solver at each event.  Each
/// fails (with an `evaluate` error naming the unknown id) like the throwing
/// TypeScript accessors.
pub trait LogicStateScope: Send + Sync {
    fn node(&self, id: &str) -> Result<StateRecord, ExpressionError>;
    fn branch(&self, id: &str) -> Result<StateRecord, ExpressionError>;
    fn solid(&self, id: &str) -> Result<StateRecord, ExpressionError>;
}

/// Per-event numeric context (only defined members enter the scope).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LogicEventInfo {
    pub t: f64,
    pub dt: Option<f64>,
    pub iter: Option<f64>,
    pub residual: Option<f64>,
}

struct CompiledRule {
    id: String,
    on: HookEvent,
    when: CompiledExpression,
    set: Vec<(String, CompiledExpression)>,
    stop: bool,
    reason: Option<String>,
}

fn parse_error(message: String) -> ExpressionError {
    ExpressionError::new(ExpressionPhase::Parse, message, None)
}

fn evaluate_error(message: String) -> ExpressionError {
    ExpressionError::new(ExpressionPhase::Evaluate, message, None)
}

fn compile_rule_expressions(rule: &LogicRule) -> Result<CompiledRule, ExpressionError> {
    let when = compile_expression(&rule.when)
        .map_err(|e| parse_error(format!("Logic rule \"{}\" when: {}", rule.id, e.message)))?;
    let mut set = Vec::new();
    for (name, src) in rule.set.iter().flatten() {
        let compiled = compile_expression(src).map_err(|e| {
            parse_error(format!(
                "Logic rule \"{}\" set \"{name}\": {}",
                rule.id, e.message
            ))
        })?;
        set.push((name.clone(), compiled));
    }
    Ok(CompiledRule {
        id: rule.id.clone(),
        on: rule.on.unwrap_or(HookEvent::StepAccepted),
        when,
        set,
        stop: rule.stop == Some(true),
        reason: rule.reason.clone(),
    })
}

/// The hook-event name as it appears in messages (the persisted camelCase
/// form).
fn event_name(event: HookEvent) -> &'static str {
    match event {
        HookEvent::Init => "init",
        HookEvent::StepStart => "stepStart",
        HookEvent::StepAccepted => "stepAccepted",
        HookEvent::StepRejected => "stepRejected",
        HookEvent::Converged => "converged",
        HookEvent::SolveEnd => "solveEnd",
    }
}

fn record_value(record: StateRecord) -> Value {
    let mut scope = Scope::new();
    for (k, v) in record {
        scope.set(k, v);
    }
    scope.into_value()
}

/// A state accessor as an expression function: one string argument.
fn state_function<F>(name: &'static str, state: Arc<dyn LogicStateScope>, access: F) -> Value
where
    F: Fn(&dyn LogicStateScope, &str) -> Result<StateRecord, ExpressionError>
        + Send
        + Sync
        + 'static,
{
    Value::func(move |args| match args.first() {
        Some(Value::String(id)) => access(state.as_ref(), id).map(record_value),
        _ => Err(evaluate_error(format!("{name}(id) requires a string id"))),
    })
}

pub struct LogicRuntime {
    registers: IndexMap<String, f64>,
    rules: Vec<CompiledRule>,
    pub user_terminated: bool,
    pub termination_reason: Option<String>,
}

impl LogicRuntime {
    /// Compile every rule (parse errors surface here, with the rule id).
    pub fn new(
        registers: Option<&IndexMap<String, f64>>,
        logic: Option<&[LogicRule]>,
    ) -> Result<Self, ExpressionError> {
        Ok(LogicRuntime {
            registers: registers.cloned().unwrap_or_default(),
            rules: logic
                .unwrap_or_default()
                .iter()
                .map(compile_rule_expressions)
                .collect::<Result<_, _>>()?,
            user_terminated: false,
            termination_reason: None,
        })
    }

    /// Number of registers currently defined.
    pub fn size(&self) -> usize {
        self.registers.len()
    }

    /// Fire every rule bound to `event`, in declaration order.
    pub fn fire(
        &mut self,
        event: HookEvent,
        state: &Arc<dyn LogicStateScope>,
        info: LogicEventInfo,
    ) -> Result<(), ExpressionError> {
        for ri in 0..self.rules.len() {
            if self.rules[ri].on != event {
                continue;
            }
            let scope = self.build_scope(state, info);
            let rule = &self.rules[ri];
            let fired = rule.when.evaluate_boolean(&scope).map_err(|e| {
                evaluate_error(format!(
                    "Logic rule \"{}\" when ({}): {}",
                    rule.id,
                    event_name(event),
                    e.message
                ))
            })?;
            if !fired {
                continue;
            }
            // Evaluate all RHS against the pre-assignment scope, then commit.
            let mut writes: Vec<(String, f64)> = Vec::new();
            for (name, expr) in &rule.set {
                let value = expr.evaluate_number(&scope).map_err(|e| {
                    evaluate_error(format!(
                        "Logic rule \"{}\" set \"{name}\" ({}): {}",
                        rule.id,
                        event_name(event),
                        e.message
                    ))
                })?;
                if !value.is_finite() {
                    return Err(evaluate_error(format!(
                        "Logic rule \"{}\" set \"{name}\" ({}) produced a non-finite value",
                        rule.id,
                        event_name(event)
                    )));
                }
                writes.push((name.clone(), value));
            }
            let stop = rule.stop;
            let reason = rule.reason.clone();
            let rule_id = rule.id.clone();
            for (name, value) in writes {
                self.registers.insert(name, value);
            }
            if stop {
                self.user_terminated = true;
                if self.termination_reason.is_none() {
                    self.termination_reason =
                        Some(reason.unwrap_or_else(|| {
                            format!("stop requested by logic rule \"{rule_id}\"")
                        }));
                }
            }
        }
        Ok(())
    }

    /// Register snapshot for speculative-write rollback (adaptive rejects).
    pub fn snapshot(&self) -> IndexMap<String, f64> {
        self.registers.clone()
    }

    pub fn restore(&mut self, snapshot: &IndexMap<String, f64>) {
        self.registers = snapshot.clone();
    }

    pub fn final_registers(&self) -> IndexMap<String, f64> {
        self.registers.clone()
    }

    /// Current value of a named register (for register-following controllers).
    pub fn register_value(&self, name: &str) -> Option<f64> {
        self.registers.get(name).copied()
    }

    fn build_scope(&self, state: &Arc<dyn LogicStateScope>, info: LogicEventInfo) -> Scope {
        // Registers first: the fixed scope names (t, dt, node, …) win over a
        // colliding register name (still reachable via reg('name')).
        let mut scope = Scope::new();
        for (name, value) in &self.registers {
            scope.set(name.clone(), *value);
        }
        scope.set("t", info.t);
        if let Some(dt) = info.dt {
            scope.set("dt", dt);
        }
        if let Some(iter) = info.iter {
            scope.set("iter", iter);
        }
        if let Some(residual) = info.residual {
            scope.set("residual", residual);
        }
        scope.set(
            "node",
            state_function("node", state.clone(), |s, id| s.node(id)),
        );
        scope.set(
            "branch",
            state_function("branch", state.clone(), |s, id| s.branch(id)),
        );
        scope.set(
            "solid",
            state_function("solid", state.clone(), |s, id| s.solid(id)),
        );
        let registers = Arc::new(self.registers.clone());
        scope.set(
            "reg",
            Value::func(move |args| match args.first() {
                Some(Value::String(name)) => registers
                    .get(&**name)
                    .map(|v| Value::Number(*v))
                    .ok_or_else(|| evaluate_error(format!("Unknown register \"{name}\""))),
                _ => Err(evaluate_error(
                    "reg(name) requires a string register name".to_string(),
                )),
            }),
        );
        scope
    }
}

/// Create the runtime for a solve, or `None` when the network configures
/// neither logic rules nor registers — every code path is then bit-identical
/// to a solve without this feature.
pub fn create_logic_runtime(
    config: &NetworkConfig,
) -> Result<Option<LogicRuntime>, ExpressionError> {
    if config.logic.as_ref().is_none_or(Vec::is_empty) && config.registers.is_none() {
        return Ok(None);
    }
    LogicRuntime::new(config.registers.as_ref(), config.logic.as_deref()).map(Some)
}

/// Optional result fields contributed by the runtime (`schema::results`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogicResultFields {
    pub user_terminated: Option<bool>,
    pub termination_reason: Option<String>,
    pub final_registers: Option<IndexMap<String, f64>>,
}

pub fn logic_result_fields(rt: Option<&LogicRuntime>) -> LogicResultFields {
    let Some(rt) = rt else {
        return LogicResultFields::default();
    };
    LogicResultFields {
        user_terminated: rt.user_terminated.then_some(true),
        termination_reason: if rt.user_terminated {
            rt.termination_reason.clone()
        } else {
            None
        },
        final_registers: Some(rt.final_registers()),
    }
}
