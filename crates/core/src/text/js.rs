//! JavaScript-compatible JSON text: `Number::toString` and `JSON.stringify`.
//!
//! `serde_json` prints `1.0` for the float 1 and switches to exponent form at
//! different thresholds than JavaScript (`1e16` vs `10000000000000000`,
//! `1e-7` agrees but `1e21` prints `1e21` not `1e+21`).  The `.fn` text format
//! is defined as the output of `JSON.stringify`, so numbers are formatted here
//! from the shortest round-trip digits (Rust's `{:e}`), following the
//! ECMAScript `Number::toString` algorithm.

use serde_json::Value;

/// Format a finite or non-finite `f64` as JavaScript's `String(x)` would.
///
/// `-0` prints as `0` (as in JS).  The shortest decimal digit string that
/// round-trips is used, so `js_number(x).parse::<f64>() == x` for every finite
/// `x`.
pub fn js_number(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    // `{:e}` yields the shortest round-trip mantissa: "d.ddde<exp>" or "de<exp>".
    let sci = format!("{:e}", x.abs());
    let (mantissa, exp) = sci
        .split_once('e')
        .expect("LowerExp always has an exponent");
    let exp: i32 = exp.parse().expect("LowerExp exponent is an integer");
    let mut digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    if digits.len() >= 15 {
        resolve_tie_to_even(&mut digits, x.abs(), exp);
    }
    let k = digits.len() as i32;
    // Value = 0.<digits> × 10^n (ECMAScript's n).
    let n = exp + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        let (int, frac) = digits.split_at(n as usize);
        format!("{int}.{frac}")
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let e_str = format!("{}{}", if e < 0 { "-" } else { "+" }, e.abs());
        if k == 1 {
            format!("{digits}e{e_str}")
        } else {
            format!("{}.{}e{e_str}", &digits[..1], &digits[1..])
        }
    };
    format!("{sign}{body}")
}

/// ECMAScript picks, among the shortest digit strings that round-trip, the one
/// closest to `x`, and on an exact tie the one with an even last digit; Rust's
/// shortest-digit generator breaks such ties upward.  A tie needs the exact
/// binary value to sit precisely halfway between two `k`-digit decimals, which
/// only happens when its exact expansion is `k + 1` digits ending in 5 (e.g.
/// 664754940030335.25, where JS prints `…335.2`).
fn resolve_tie_to_even(digits: &mut String, x: f64, exp: i32) {
    let k = digits.len();
    let exact = format!("{x:.40e}");
    let Some((mantissa, exact_exp)) = exact.split_once('e') else {
        return;
    };
    if exact_exp.parse::<i32>().ok() != Some(exp) {
        return;
    }
    let exact_digits: Vec<u8> = mantissa.bytes().filter(|b| *b != b'.').collect();
    if exact_digits.len() <= k + 1
        || exact_digits[k] != b'5'
        || exact_digits[k + 1..].iter().any(|b| *b != b'0')
    {
        return;
    }
    let lo = exact_digits[..k].to_vec();
    let mut hi = lo.clone();
    let mut i = k;
    loop {
        if i == 0 {
            return; // carry out of the leading digit: leave as generated
        }
        i -= 1;
        if hi[i] == b'9' {
            hi[i] = b'0';
        } else {
            hi[i] += 1;
            break;
        }
    }
    let even = if (lo[k - 1] - b'0').is_multiple_of(2) {
        lo
    } else {
        hi
    };
    let candidate = String::from_utf8(even).expect("ASCII digits");
    let round_trips = format!("{}.{}e{exp}", &candidate[..1], &candidate[1..])
        .parse::<f64>()
        .is_ok_and(|back| back == x);
    if round_trips {
        *digits = candidate;
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_value(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            // JSON.stringify prints null for non-finite numbers; every number a
            // `Value` can hold is finite, but keep the rule explicit.
            match n.as_f64() {
                Some(x) if x.is_finite() => out.push_str(&js_number(x)),
                _ => out.push_str("null"),
            }
        }
        Value::String(s) => write_string(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(out, key);
                out.push(':');
                write_value(out, item);
            }
            out.push('}');
        }
    }
}

/// `JSON.stringify(value)`: compact, insertion-ordered, JS number formatting.
pub fn js_stringify(value: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, value);
    out
}

/// `JSON.stringify(s)` for a string.
pub fn js_string(s: &str) -> String {
    let mut out = String::new();
    write_string(&mut out, s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_javascript_number_to_string() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-1.0, "-1"),
            (100.0, "100"),
            (1e5, "100000"),
            (200_000.0, "200000"),
            (0.1, "0.1"),
            (1.5, "1.5"),
            (123.456, "123.456"),
            (1e-6, "0.000001"),
            (1.5e-6, "0.0000015"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (1e-9, "1e-9"),
            (1e-5, "0.00001"),
            (5e-324, "5e-324"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (1.5e21, "1.5e+21"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (9.80665, "9.80665"),
            (-9.80665, "-9.80665"),
            (0.072, "0.072"),
            (1.81e-5, "0.0000181"),
            (1.8e-5, "0.000018"),
            (123456789012345680000.0, "123456789012345680000"),
            (4503599627370496.0, "4503599627370496"),
            (0.30000000000000004, "0.30000000000000004"),
            // Exact ties between two shortest candidates go to the even digit.
            (664754940030335.25, "664754940030335.2"),
            (664754940030335.75, "664754940030335.8"),
        ];
        for (x, want) in cases {
            assert_eq!(js_number(*x), *want, "js_number({x:e})");
        }
    }

    #[test]
    fn round_trips_exactly() {
        // Deterministic pseudo-random bit patterns (seeded LCG).
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        for _ in 0..20_000 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let x = f64::from_bits(state);
            if !x.is_finite() {
                continue;
            }
            let s = js_number(x);
            let back: f64 = s.parse().unwrap();
            assert_eq!(
                back.to_bits(),
                if x == 0.0 {
                    0.0f64.to_bits()
                } else {
                    x.to_bits()
                },
                "{s}"
            );
        }
    }

    #[test]
    fn stringify_matches_json_stringify() {
        let v: Value = serde_json::from_str(
            r#"{"a":[1,2.5,1e-7,1e21,-0.0],"s":"q\"\\\n\u0001é","o":{},"e":[],"n":null,"t":true}"#,
        )
        .unwrap();
        assert_eq!(
            js_stringify(&v),
            r#"{"a":[1,2.5,1e-7,1e+21,0],"s":"q\"\\\n\u0001é","o":{},"e":[],"n":null,"t":true}"#
        );
    }
}
