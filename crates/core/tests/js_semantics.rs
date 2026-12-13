//! Replays crates/core/tests/golden/numeric_cases.json, generated from the
//! TypeScript/V8 side (gen_numeric_cases.ts): `String(x)`, `Math.max/min/pow/
//! round/sign`, and every `dual.ts` operation on special and random operands.
//!
//! Exact bit equality is required for everything that is pure IEEE arithmetic
//! or a selection (add/sub/mul/div/min/max/abs/neg/sqrt/sqr, Math.max/min/
//! round/sign, String(x)). Functions that go through the platform libm
//! (exp, log, log10, tanh, pow) may differ from V8's fdlibm in the last ulps,
//! so values are compared to 1e-13 relative (and exactly on NaN/±∞/±0), and
//! derivatives to 1e-12 relative to their scale.

use openflume_core::dual::{self, Dual};
use openflume_core::js_compat::{js_max, js_min, js_number_to_string, js_pow, js_round, js_sign};
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    strings: Vec<Str>,
    binary: Vec<Bin>,
    unary: Vec<Un>,
    dual: Vec<DualCase>,
}
#[derive(Deserialize)]
struct Str {
    x: String,
    s: String,
}
#[derive(Deserialize)]
struct Bin {
    op: String,
    a: String,
    b: String,
    r: String,
}
#[derive(Deserialize)]
struct Un {
    op: String,
    a: String,
    r: String,
}
#[derive(Deserialize)]
struct DualCase {
    op: String,
    a: [String; 2],
    b: Option<[String; 2]>,
    r: [String; 2],
}

fn f(h: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(h, 16).unwrap())
}

fn d(h: &[String; 2]) -> Dual {
    Dual::new(f(&h[0]), f(&h[1]))
}

/// Same value: bit-equal, or (for libm-dependent ops) within `rel`.
fn same(got: f64, want: f64, rel: f64, scale: f64) -> bool {
    if got.to_bits() == want.to_bits() {
        return true;
    }
    if got.is_nan() && want.is_nan() {
        return true;
    }
    if !got.is_finite() || !want.is_finite() {
        return false;
    }
    (got - want).abs() <= rel * want.abs().max(scale)
}

fn golden() -> Golden {
    serde_json::from_str(include_str!("golden/numeric_cases.json")).unwrap()
}

#[test]
fn number_to_string_matches_v8() {
    for c in golden().strings {
        let x = f(&c.x);
        assert_eq!(js_number_to_string(x), c.s, "bits {}", c.x);
    }
}

#[test]
fn math_helpers_match_v8() {
    let g = golden();
    for c in &g.binary {
        let (a, b, want) = (f(&c.a), f(&c.b), f(&c.r));
        let got = match c.op.as_str() {
            "max" => js_max(a, b),
            "min" => js_min(a, b),
            "pow" => js_pow(a, b),
            op => panic!("{op}"),
        };
        let exact = c.op != "pow";
        let ok = if exact {
            got.to_bits() == want.to_bits() || (got.is_nan() && want.is_nan())
        } else {
            same(got, want, 1e-13, 0.0)
        };
        assert!(ok, "{}({a:?}, {b:?}): got {got:?}, want {want:?}", c.op);
    }
    for c in &g.unary {
        let (a, want) = (f(&c.a), f(&c.r));
        let got = match c.op.as_str() {
            "round" => js_round(a),
            "sign" => js_sign(a),
            op => panic!("{op}"),
        };
        assert!(
            got.to_bits() == want.to_bits() || (got.is_nan() && want.is_nan()),
            "{}({a:?}): got {got:?}, want {want:?}",
            c.op
        );
    }
}

#[test]
fn dual_operations_match_dual_ts() {
    let mut checked = 0;
    for c in golden().dual {
        let a = d(&c.a);
        let want = d(&c.r);
        let got = match (c.op.as_str(), c.b.as_ref().map(d)) {
            ("neg", None) => dual::neg(a),
            ("sqrt", None) => dual::sqrt(a),
            ("abs", None) => dual::abs(a),
            ("exp", None) => dual::exp(a),
            ("log", None) => dual::log(a),
            ("log10", None) => dual::log10(a),
            ("tanh", None) => dual::tanh(a),
            ("sqr", None) => dual::sqr(a),
            ("add", Some(b)) => dual::add(a, b),
            ("sub", Some(b)) => dual::sub(a, b),
            ("mul", Some(b)) => dual::mul(a, b),
            ("div", Some(b)) => dual::div(a, b),
            ("pow", Some(b)) => dual::pow(a, b),
            ("min", Some(b)) => dual::min(a, b),
            ("max", Some(b)) => dual::max(a, b),
            (op, b) => panic!("unknown {op} {b:?}"),
        };
        let libm = matches!(c.op.as_str(), "exp" | "log" | "log10" | "tanh" | "pow");
        let (rv, rd) = if libm { (1e-13, 1e-12) } else { (0.0, 0.0) };
        let b = c.b.as_ref().map(d);
        assert!(
            same(got.v, want.v, rv, 0.0) && same(got.d, want.d, rd, 1e-300),
            "{}({a:?}, {b:?}): got {got:?}, want {want:?}",
            c.op
        );
        checked += 1;
    }
    assert!(checked > 2000);
}
