//! Port of the expression-language part of src/core/__tests__/usercode.test.ts
//! (`describe("expression evaluation")`). The `defineComponent` / inline
//! pressure-drop sandbox cases belong to the Rhai port of `usercode::sandbox`.

use openflume_core::usercode::expression::{
    ExprNode, ExprValue, ExpressionError, ExpressionPhase, Scope, Value, compile_expression,
    evaluate_expression, expression_builtin_names, parse_expression,
};

fn num(src: &str) -> f64 {
    match evaluate_expression(src, &()).unwrap() {
        ExprValue::Number(n) => n,
        other => panic!("{src}: expected number, got {other:?}"),
    }
}

fn boolean(src: &str) -> bool {
    match evaluate_expression(src, &()).unwrap() {
        ExprValue::Bool(b) => b,
        other => panic!("{src}: expected bool, got {other:?}"),
    }
}

fn err(src: &str, scope: &Scope) -> ExpressionError {
    evaluate_expression(src, scope).unwrap_err()
}

#[test]
fn evaluates_arithmetic_with_correct_precedence() {
    assert_eq!(num("1 + 2 * 3"), 7.0);
    assert_eq!(num("(1 + 2) * 3"), 9.0);
    assert_eq!(num("10 % 3"), 1.0);
    assert_eq!(num("2 ^ 3 ^ 2"), 512.0); // right-assoc
    assert_eq!(num("-2 ^ 2"), -4.0); // ^ binds tighter than unary
    assert_eq!(num("2 ^ -2"), 0.25);
    assert_eq!(num("1.5e-3 * 1000"), 1.5);
}

#[test]
fn evaluates_comparisons_and_logic_as_booleans() {
    assert!(boolean("1 < 2"));
    assert!(boolean("2 <= 2"));
    assert!(!boolean("3 > 4"));
    assert!(boolean("3 == 3"));
    assert!(boolean("3 != 'a'"));
    assert!(!boolean("1 && 0"));
    assert!(boolean("1 || 0"));
    assert!(!boolean("!5"));
    assert!(!boolean("!'x'"));
}

#[test]
fn evaluates_ternary() {
    assert_eq!(num("1 > 2 ? 10 : 20"), 20.0);
    assert_eq!(num("1 < 2 ? 10 : 20"), 10.0);
}

#[test]
fn supports_builtins() {
    assert_eq!(num("min(3, 1, 2)"), 1.0);
    assert_eq!(num("max(3, 1, 2)"), 3.0);
    assert_eq!(num("abs(-4)"), 4.0);
    assert_eq!(num("sqrt(16)"), 4.0);
    assert_eq!(num("exp(0)"), 1.0);
    assert!((num("log(exp(2))") - 2.0).abs() < 5e-6); // toBeCloseTo(2): 5 digits
    assert_eq!(num("sin(0)"), 0.0);
    assert_eq!(num("cos(0)"), 1.0);
    assert_eq!(num("tanh(0)"), 0.0);
    assert_eq!(num("clamp(5, 0, 3)"), 3.0);
    assert_eq!(num("clamp(-5, 0, 3)"), 0.0);
    assert_eq!(num("smoothstep(0, 1, 0.5)"), 0.5);
    assert_eq!(num("smoothstep(0, 1, 2)"), 1.0);
    assert!((num("pi") - std::f64::consts::PI).abs() < 5e-6);
}

#[test]
fn builtins_follow_js_math_nan_semantics() {
    // Math.max/min propagate NaN (f64::max would not); empty min/max are ±∞.
    assert!(num("max(1, 0/0)").is_nan());
    assert!(num("min(0/0, 1)").is_nan());
    assert!(num("clamp(0/0, 0, 1)").is_nan());
    assert_eq!(num("max()"), f64::NEG_INFINITY);
    assert_eq!(num("min()"), f64::INFINITY);
    // clamp with lo > hi is min(max(x, lo), hi), never a panic.
    assert_eq!(num("clamp(5, 3, 0)"), 0.0);
    // Math.pow special cases.
    assert!(num("1 ^ (1/0)").is_nan());
    // `%` is fmod: sign of the dividend, NaN for zero divisor.
    assert_eq!(num("-7 % 3"), -1.0);
    assert!(num("5 % 0").is_nan());
}

#[test]
fn supports_scope_functions_and_property_access() {
    // node/branch/solid/reg/t pattern
    let node = Value::func(|args| {
        let id = args.first().and_then(|v| match v {
            Value::String(s) => Some(s.to_string()),
            _ => None,
        });
        let p = if id.as_deref() == Some("n1") {
            101325.0
        } else {
            0.0
        };
        Ok(Scope::new().with("P", p).with("T", 300.0).into_value())
    });
    let branch = Value::func(|args| {
        let is_b1 = matches!(args.first(), Some(Value::String(s)) if &**s == "b1");
        Ok(Scope::new()
            .with("mdot", if is_b1 { 0.5 } else { 0.0 })
            .into_value())
    });
    let solid = Value::func(|args| {
        let is_s1 = matches!(args.first(), Some(Value::String(s)) if &**s == "s1");
        Ok(Scope::new()
            .with("T", if is_s1 { 77.0 } else { 0.0 })
            .into_value())
    });
    let reg = Value::func(|args| {
        let is_gain = matches!(args.first(), Some(Value::String(s)) if &**s == "gain");
        Ok(Value::Number(if is_gain { 2.5 } else { 0.0 }))
    });
    let scope = Scope::new()
        .with("t", 12.0)
        .with("node", node)
        .with("branch", branch)
        .with("solid", solid)
        .with("reg", reg);
    let eval = |s: &str| evaluate_expression(s, &scope).unwrap();
    assert_eq!(eval("node('n1').P"), ExprValue::Number(101325.0));
    match eval("branch('b1').mdot * reg('gain')") {
        ExprValue::Number(n) => assert!((n - 1.25).abs() < 5e-6),
        other => panic!("{other:?}"),
    }
    assert_eq!(eval("solid('s1').T < 100 ? t : 0"), ExprValue::Number(12.0));
}

#[test]
fn typed_compile_api_coerces_results() {
    let c = compile_expression("t * 2").unwrap();
    assert_eq!(
        c.evaluate_number(&Scope::new().with("t", 3.0)).unwrap(),
        6.0
    );
    assert!(
        compile_expression("t > 1")
            .unwrap()
            .evaluate_boolean(&Scope::new().with("t", 2.0))
            .unwrap()
    );
    assert!(
        compile_expression("'abc'")
            .unwrap()
            .evaluate_number(&())
            .is_err()
    );
}

#[test]
fn throws_useful_parse_errors() {
    assert!(compile_expression("").is_err());
    assert!(compile_expression("1 +").is_err());
    assert!(compile_expression("1 2").is_err());
    assert!(compile_expression("'unterminated").is_err());
    let e = compile_expression("1 +").unwrap_err();
    assert_eq!(e.phase, ExpressionPhase::Parse);
    // Exact messages and positions (the TS error format).
    assert_eq!(e.message, "Expected a value (at 3)");
    assert_eq!(e.pos, Some(3));
    assert_eq!(
        compile_expression("1 2").unwrap_err().message,
        "Unexpected trailing input (at 2)"
    );
    assert_eq!(
        compile_expression("'abc").unwrap_err().message,
        "Unterminated string literal (at 0)"
    );
    assert_eq!(
        compile_expression("1 # 2").unwrap_err().message,
        "Unexpected character \"#\" (at 2)"
    );
    // `.5` lexes as a number, so this is trailing input, not a property error.
    assert_eq!(
        compile_expression("a.5").unwrap_err().message,
        "Unexpected trailing input (at 1)"
    );
    assert_eq!(
        compile_expression("a.(").unwrap_err().message,
        "Expected a property name after \".\" (at 2)"
    );
    assert_eq!(
        compile_expression("(1 + 2").unwrap_err().message,
        "Expected \")\" (at 6)"
    );
    assert_eq!(
        compile_expression("  ").unwrap_err().message,
        "Expression must be a non-empty string"
    );
    assert_eq!(
        compile_expression("1e999").unwrap_err().message,
        "Invalid number literal \"1e999\" (at 0)"
    );
}

#[test]
fn throws_useful_evaluate_errors() {
    let s = Scope::new();
    assert!(err("nope", &s).message.contains("Unknown identifier"));
    assert_eq!(err("nope", &s).phase, ExpressionPhase::Evaluate);
    assert!(err("1 + 'a'", &s).message.contains("requires numbers"));
    assert_eq!(
        err("1 + 'a'", &s).message,
        "operator \"+\" requires numbers (got string \"a\")"
    );
    assert!(
        err("node('x').P", &s)
            .message
            .contains("Unknown identifier")
    );
    assert!(err("5(1)", &s).message.contains("Attempted to call"));
    assert_eq!(err("5(1)", &s).message, "Attempted to call 5");
    // `({}).__proto__`: `{` is not part of the grammar.
    assert!(evaluate_expression("({}).__proto__", &s).is_err());
    assert_eq!(
        err("-'a'", &s).message,
        "unary \"-\" requires numbers (got string \"a\")"
    );
    assert_eq!(
        err("abs()", &s).message,
        "builtin argument requires numbers (got undefined)"
    );
    assert_eq!(
        err("t.x", &Scope::new().with("t", 1.0)).message,
        "Cannot read property \"x\" of 1"
    );
    assert_eq!(
        err("t", &Scope::new().with("t", Value::Null)).message,
        "Expression returned null, expected a number, string, or boolean"
    );
}

#[test]
fn blocks_dangerous_property_access() {
    let scope = Scope::new().with("obj", Scope::new().with("a", 1.0).into_value());
    assert_eq!(
        evaluate_expression("obj.a", &scope).unwrap(),
        ExprValue::Number(1.0)
    );
    assert!(
        err("obj.constructor", &scope)
            .message
            .contains("not allowed")
    );
    assert!(err("obj.__proto__", &scope).message.contains("not allowed"));
    assert!(
        err("obj.missing", &scope)
            .message
            .contains("Unknown property")
    );
}

#[test]
fn short_circuits_and_or_without_evaluating_the_dead_side() {
    // The right side would fail (unknown identifier / bad call) if evaluated.
    assert!(!boolean("0 && unknownIdent"));
    assert!(!boolean("0 && node('n1').P"));
    assert!(boolean("1 || unknownIdent"));
    assert!(boolean("'x' || missingFn(1)"));
    // Live sides still evaluate and results stay booleans.
    assert!(boolean("1 && 2"));
    assert!(!boolean("2 && 0"));
    assert!(!boolean("0 || 0"));
    assert!(boolean("0 || 3"));
    // Chains: the first deciding operand wins.
    assert!(!boolean("1 && 0 && unknownIdent"));
    assert!(boolean("0 || 1 || unknownIdent"));
}

#[test]
fn reads_only_own_properties_not_inherited_members() {
    let scope = Scope::new()
        .with("obj", Scope::new().with("a", 1.0).into_value())
        .with("f", Value::func(|_| Ok(Value::Number(1.0))));
    assert_eq!(
        evaluate_expression("obj.a", &scope).unwrap(),
        ExprValue::Number(1.0)
    );
    for src in [
        "obj.toString",
        "obj.hasOwnProperty",
        "obj.valueOf",
        "f.call",
        "f.apply",
    ] {
        assert!(
            err(src, &scope).message.contains("Unknown property"),
            "{src}"
        );
    }
    // An own property named like a prototype member still works.
    let own = Scope::new().with("obj", Scope::new().with("toString", 7.0).into_value());
    assert_eq!(
        evaluate_expression("obj.toString", &own).unwrap(),
        ExprValue::Number(7.0)
    );
}

#[test]
fn builtins_resolve_before_scope_and_are_listed() {
    // A scope entry named like a builtin cannot shadow it.
    assert_eq!(
        evaluate_expression("max(1, 2)", &Scope::new().with("max", 99.0)).unwrap(),
        ExprValue::Number(2.0)
    );
    assert_eq!(
        expression_builtin_names(),
        [
            "min",
            "max",
            "abs",
            "sqrt",
            "exp",
            "log",
            "sin",
            "cos",
            "tanh",
            "clamp",
            "smoothstep",
            "pi"
        ]
    );
}

#[test]
fn equality_follows_typeof_then_strict_equals() {
    assert!(boolean("'a' == 'a'"));
    assert!(!boolean("'a' == 1"));
    assert!(boolean("'a' != 1"));
    assert!(!boolean("(0/0) == (0/0)"));
    assert!(boolean("(0/0) != (0/0)"));
    assert!(boolean("1 == 1 == (2 == 2)"));
}

#[test]
fn ast_shape_and_positions() {
    let ast = parse_expression("a?b:c").unwrap();
    assert!(matches!(ast, ExprNode::Cond { .. }));
    // Ternary is right-associative: a ? b : (c ? d : e)
    let ast = parse_expression("a ? b : c ? d : e").unwrap();
    match ast {
        ExprNode::Cond { else_, .. } => assert!(matches!(*else_, ExprNode::Cond { .. })),
        other => panic!("{other:?}"),
    }
    // Property/call chains bind tighter than any operator.
    let ast = parse_expression("a.b(1).c").unwrap();
    assert!(matches!(ast, ExprNode::Prop { .. }));
}

/// Replays crates/core/tests/golden/expression_cases.json, generated from the
/// TypeScript implementation (gen_expression_cases.ts): hand-written cases plus
/// a deterministic fuzz corpus of valid and garbage expressions. Error phase,
/// message and position must match exactly; numbers must match to 1e-13
/// relative (last-ulp libm differences in exp/log/sin/cos/tanh/pow) with exact
/// agreement on NaN/±∞/±0.
#[test]
fn matches_typescript_golden() {
    use serde_json::Value as J;

    // The scope gen_expression_cases.ts evaluates against.
    let scope = Scope::new()
        .with("x", 2.5)
        .with("y", -1.0)
        .with("z", 0.0)
        .with("s", "str")
        .with("e", "")
        .with("yes", true)
        .with(
            "o",
            Scope::new()
                .with("a", 1.0)
                .with("b", 2.0)
                .with("n", Scope::new().with("c", 3.0).into_value())
                .into_value(),
        )
        .with(
            "f",
            Value::func(|args| {
                Ok(Value::Number(match (args.first(), args.get(1)) {
                    (Some(Value::Number(a)), Some(Value::Number(b))) => a * 10.0 + b,
                    _ => 0.0,
                }))
            }),
        )
        .with("big", 1e21)
        .with("tiny", 1.5e-7);

    let cases: Vec<J> = serde_json::from_str(include_str!("golden/expression_cases.json")).unwrap();
    assert!(cases.len() > 1000);
    let js_num = |s: &str| -> f64 {
        match s {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            _ => s.parse().unwrap(),
        }
    };
    let mut failures: Vec<String> = Vec::new();
    for case in &cases {
        let src = case["src"].as_str().unwrap();
        let kind = case["kind"].as_str().unwrap();
        let got = compile_expression(src).and_then(|ce| ce.evaluate(&scope));
        let ok = match (kind, &got) {
            ("error", Err(e)) => {
                e.phase.as_str() == case["phase"].as_str().unwrap()
                    && e.message == case["message"].as_str().unwrap()
                    && e.pos == case["pos"].as_u64().map(|p| p as usize)
            }
            ("number", Ok(ExprValue::Number(n))) => {
                let want = js_num(case["value"].as_str().unwrap());
                if want.is_nan() || n.is_nan() {
                    want.is_nan() && n.is_nan()
                } else if want.is_infinite() || *n == 0.0 || want == 0.0 {
                    want.to_bits() == n.to_bits() || (want == 0.0 && n.abs() < 1e-300)
                } else {
                    ((n - want) / want).abs() <= 1e-13
                }
            }
            ("string", Ok(ExprValue::String(s))) => s == case["value"].as_str().unwrap(),
            ("boolean", Ok(ExprValue::Bool(b))) => *b == case["value"].as_bool().unwrap(),
            _ => false,
        };
        if !ok {
            failures.push(format!("{src:?}: want {case}, got {got:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} golden mismatches:\n{}",
        failures.len(),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
