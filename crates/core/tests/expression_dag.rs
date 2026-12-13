//! Port of src/core/__tests__/expressionDag.test.ts.
//!
//! Shared-subexpression (hash-consed DAG) evaluation behind
//! `compile_expression` (usercode/expression.rs).
//!
//! Pins, without timing:
//!   • bit-identical results to the reference tree walk (`evaluate_ast`) —
//!     values, booleans/strings, and errors — over generated expressions with
//!     heavy repetition;
//!   • the work bound that makes large generated correlations fast: each
//!     distinct identifier is read from the scope ONCE per evaluation, however
//!     often it occurs (the 1 MB chilldown h-expression has ~100× repetition);
//!   • memoization never crosses a scope-provided (possibly side-effecting)
//!     call, never crosses evaluations, and short-circuiting is preserved.

use openflume_core::usercode::expression::{
    ExprNode, ExprObject, ExprValue, ExpressionError, Scope, Value, compile_expression,
    evaluate_ast, parse_expression,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Scope whose identifier reads are counted (the JS test uses getters).
struct CountingScope {
    values: HashMap<String, f64>,
    reads: Mutex<HashMap<String, usize>>,
}

impl CountingScope {
    fn new(values: &[(&str, f64)]) -> Self {
        CountingScope {
            values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            reads: Mutex::new(HashMap::new()),
        }
    }

    fn clear(&self) {
        self.reads.lock().unwrap().clear();
    }

    fn reads(&self) -> HashMap<String, usize> {
        self.reads.lock().unwrap().clone()
    }
}

impl ExprObject for CountingScope {
    fn get(&self, name: &str) -> Option<Value> {
        let v = *self.values.get(name)?;
        *self
            .reads
            .lock()
            .unwrap()
            .entry(name.to_string())
            .or_insert(0) += 1;
        Some(Value::Number(v))
    }
}

/// Horner polynomial in the normalised log-pressure, like the fitted
/// saturation curves inside the generated chilldown correlations.
fn horner(coeffs: &[f64]) -> String {
    let xi = "((log(clamp(P, 80000.0, 1500000.0)) - 12.75) / 1.46)";
    let mut s = js_str(coeffs[0]);
    for c in &coeffs[1..] {
        s = format!("(({s} * {xi}) + {})", js_str(*c));
    }
    s
}

/// `String(x)` as the TS template literal would print it.
fn js_str(x: f64) -> String {
    openflume_core::js_compat::js_number_to_string(x)
}

fn generated() -> String {
    let rho_sat = format!(
        "exp({})",
        horner(&[0.0017, 0.0028, 0.0016, 0.004, 0.0119, 1.39, 2.67])
    );
    let t_sat = format!(
        "(1.0 / {})",
        horner(&[9.4e-7, 3.6e-6, 9.7e-6, -1.2e-5, 0.0119])
    );
    let liquid = format!(
        "((Tw - {t_sat}) > 24 ? (0.023 * (max((G * D) / mu, 1e-6) ^ 0.8) * k / D) * \
         exp({}) : \
         (3.66 + clamp(((G * D / mu) - 2000) / 2000, 0, 1) * (Tw - {t_sat})) * k / D)",
        horner(&[0.027, -0.013, -0.079, 0.038])
    );
    format!("((rho < ({rho_sat} * 0.9998)) ? (3.66 * k / D) : {liquid}) + 0 * {t_sat}")
}

/// Evaluation outcome with errors reduced to their messages.
fn outcome(r: Result<ExprValue, ExpressionError>) -> Result<ExprValue, String> {
    r.map_err(|e| format!("ERR:{}", e.message))
}

fn walk_outcome(ast: &ExprNode, scope: &dyn ExprObject) -> Result<ExprValue, String> {
    match evaluate_ast(ast, scope) {
        Ok(Value::Number(n)) => Ok(ExprValue::Number(n)),
        Ok(Value::String(s)) => Ok(ExprValue::String(s.to_string())),
        Ok(Value::Bool(b)) => Ok(ExprValue::Bool(b)),
        Ok(_) => Err("non-value".to_string()),
        Err(e) => Err(format!("ERR:{}", e.message)),
    }
}

#[test]
fn is_bit_identical_to_the_reference_tree_walk() {
    let src = generated();
    let ce = compile_expression(&src).unwrap();
    // The JS LCG runs in doubles (seed*1103515245 exceeds 2^53), so use f64.
    let mut seed = 12345.0_f64;
    let mut rnd = || {
        seed = (seed * 1103515245.0 + 12345.0) % 2147483648.0;
        seed / 2147483648.0
    };
    for _ in 0..500 {
        let p = 1e5 + rnd() * 5e5;
        let rho = if rnd() < 0.4 {
            2.0 + rnd() * 20.0
        } else {
            600.0 + rnd() * 200.0
        };
        let tw = 78.0 + rnd() * 220.0;
        let g = rnd() * 200.0;
        let mu = 1e-5 + rnd() * 2e-4;
        let k = 0.01 + rnd() * 0.12;
        let scope = Scope::new()
            .with("P", p)
            .with("rho", rho)
            .with("Tw", tw)
            .with("G", g)
            .with("D", 0.0102)
            .with("mu", mu)
            .with("k", k);
        let a = ce.evaluate_number(&scope).unwrap();
        let b = evaluate_ast(&ce.ast, &scope).unwrap().as_number().unwrap();
        assert_eq!(a.to_bits(), b.to_bits(), "{a} vs {b}");
    }
}

#[test]
fn matches_the_tree_walk_on_mixed_type_short_circuit_and_error_cases() {
    let cases: Vec<(&str, Scope)> = vec![
        (
            "(x > 1 && y) || (x > 1 && y)",
            Scope::new().with("x", 2.0).with("y", 0.0),
        ),
        ("x > 1 ? 'a' : 'b'", Scope::new().with("x", 0.0)),
        ("(x == 'n') + 0", Scope::new().with("x", "n")),
        ("x > 0 || missing", Scope::new().with("x", 1.0)), // short-circuit: never reads `missing`
        ("x > 0 ? 1 : missing", Scope::new().with("x", 1.0)),
        ("(missing + 1) * (missing + 1)", Scope::new().with("x", 1.0)),
        (
            "(o.a + o.a) * o.b",
            Scope::new().with("o", Scope::new().with("a", 2.0).with("b", 3.0).into_value()),
        ),
        (
            "o.constructor",
            Scope::new().with("o", Scope::new().into_value()),
        ),
        ("pi(1) + 1", Scope::new()),
        ("-(x ^ 2) + -x ^ 2 + !x", Scope::new().with("x", 3.0)),
        (
            "min(x, x, 2) + max(x, x) + smoothstep(0, 1, x)",
            Scope::new().with("x", 0.25),
        ),
        ("(1/0) - (1/0)", Scope::new()),
    ];
    for (src, scope) in &cases {
        let ce = compile_expression(src).unwrap();
        assert_eq!(
            outcome(ce.evaluate(scope)).map(|v| match v {
                // NaN != NaN: compare through a printable form.
                ExprValue::Number(n) => format!("{n:?}"),
                other => format!("{other:?}"),
            }),
            walk_outcome(&ce.ast, scope).map(|v| match v {
                ExprValue::Number(n) => format!("{n:?}"),
                other => format!("{other:?}"),
            }),
            "{src}"
        );
    }
}

#[test]
fn reads_each_distinct_identifier_once_per_evaluation() {
    let ce = compile_expression(&generated()).unwrap();
    let scope = CountingScope::new(&[
        ("P", 3.7e5),
        ("rho", 700.0),
        ("Tw", 250.0),
        ("G", 55.0),
        ("D", 0.0102),
        ("mu", 1.5e-4),
        ("k", 0.13),
    ]);
    let v = ce.evaluate_number(&scope).unwrap();
    // The tree walk reads P dozens of times (once per Horner term).
    scope.clear();
    let w = evaluate_ast(&ce.ast, &scope).unwrap().as_number().unwrap();
    assert_eq!(v.to_bits(), w.to_bits());
    assert!(scope.reads()["P"] > 10, "tree walk should re-read P");
    scope.clear();
    ce.evaluate_number(&scope).unwrap();
    for (name, n) in scope.reads() {
        assert_eq!((name.as_str(), n), (name.as_str(), 1));
    }
    assert_eq!(scope.reads()["P"], 1);
    // A second evaluation re-reads (memo is per evaluation, not global).
    scope.clear();
    ce.evaluate_number(&scope).unwrap();
    assert_eq!(scope.reads()["P"], 1);
}

/// Scope with a live `x` (JS getter) and a mutating `bump()`.
struct BumpScope {
    x: Arc<Mutex<f64>>,
    bump: Value,
}

impl ExprObject for BumpScope {
    fn get(&self, name: &str) -> Option<Value> {
        match name {
            "x" => Some(Value::Number(*self.x.lock().unwrap())),
            "bump" => Some(self.bump.clone()),
            _ => None,
        }
    }
}

#[test]
fn never_reuses_a_memoized_value_across_a_scope_provided_call() {
    let x = Arc::new(Mutex::new(1.0));
    let xb = x.clone();
    let scope = BumpScope {
        x: x.clone(),
        bump: Value::func(move |_| {
            *xb.lock().unwrap() += 10.0;
            Ok(Value::Number(0.0))
        }),
    };
    let src = "(x + 1) + bump() + (x + 1)";
    let ce = compile_expression(src).unwrap();
    assert_eq!(ce.evaluate_number(&scope).unwrap(), 2.0 + 0.0 + 12.0);
    *x.lock().unwrap() = 1.0;
    let w = evaluate_ast(&ce.ast, &scope).unwrap();
    assert_eq!(w.as_number().unwrap(), 2.0 + 0.0 + 12.0);
    // Impure calls themselves are re-invoked every time they occur.
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = calls.clone();
    let s2 = Scope::new().with(
        "f",
        Value::func(move |_| {
            Ok(Value::Number(
                (c2.fetch_add(1, Ordering::SeqCst) + 1) as f64,
            ))
        }),
    );
    compile_expression("f() + f() + f()")
        .unwrap()
        .evaluate_number(&s2)
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn is_reentrancy_safe() {
    let inner = Arc::new(compile_expression("(y + 1) * (y + 1)").unwrap());
    let outer = compile_expression("(y + 1) * g() + (y + 1)").unwrap();
    let inner2 = inner.clone();
    let scope = Scope::new().with("y", 2.0).with(
        "g",
        Value::func(move |_| {
            Ok(Value::Number(
                inner2.evaluate_number(&Scope::new().with("y", 5.0))?,
            ))
        }),
    );
    assert_eq!(outer.evaluate_number(&scope).unwrap(), 3.0 * 36.0 + 3.0);

    // Same compiled object re-entered from its own scope function.
    let depth = Arc::new(AtomicUsize::new(0));
    let this = Arc::new(compile_expression("(z + 1) + h() + (z + 1)").unwrap());
    let (this2, depth2) = (this.clone(), depth.clone());
    let s3 = Scope::new().with("z", 1.0).with(
        "h",
        Value::func(move |_| {
            if depth2.fetch_add(1, Ordering::SeqCst) == 0 {
                let inner_scope = Scope::new()
                    .with("z", 100.0)
                    .with("h", Value::func(|_| Ok(Value::Number(0.0))));
                Ok(Value::Number(this2.evaluate_number(&inner_scope)?))
            } else {
                Ok(Value::Number(0.0))
            }
        }),
    );
    assert_eq!(this.evaluate_number(&s3).unwrap(), 2.0 + 202.0 + 2.0);
}

#[test]
fn generated_expression_parses_to_a_deep_but_finite_tree() {
    // Guards the iterative DAG construction: parse succeeds and the DAG
    // builds for the repeated-subtree workload.
    let ast = parse_expression(&generated()).unwrap();
    assert!(matches!(ast, ExprNode::Binary { .. }));
}
