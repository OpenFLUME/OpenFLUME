//! JavaScript numeric semantics that differ from Rust's `f64` methods.
//!
//! The TypeScript solver is the specification, and it is written against
//! `Math.*` and the `%` operator. A few of those differ from the obvious Rust
//! counterpart in ways that change results (NaN handling above all), so a port
//! that reaches for the "natural" Rust method silently changes behaviour.
//! Every porter must know the table below.
//!
//! | JavaScript                | Rust trap                          | Use here             |
//! | ------------------------- | ---------------------------------- | -------------------- |
//! | `Math.max(a, b)`          | `f64::max` **ignores NaN**         | [`js_max`]           |
//! | `Math.min(a, b)`          | `f64::min` **ignores NaN**         | [`js_min`]           |
//! | `Math.max(a, b, c, …)`    | same, plus `Math.max()` = `-∞`     | [`js_max_all`]       |
//! | `Math.min(Math.max(x, lo), hi)` | `f64::clamp` **panics** if `lo > hi` or a bound is NaN | [`js_clamp`] |
//! | `Math.round(x)`           | `f64::round` rounds half **away from zero** (`-2.5 → -3`; JS gives `-2`) | [`js_round`] |
//! | `Math.pow(x, y)`          | `powf(1, NaN) = 1`, `powf(±1, ±∞) = 1`; JS gives `NaN` for both | [`js_pow`] |
//! | `Math.sign(x)`            | `f64::signum(±0) = ±1`; JS gives `±0` | [`js_sign`]       |
//! | `a % b`                   | Rust `%` on `f64` is the same C `fmod` (sign of the dividend, `NaN` for `b = 0`); safe to use directly | `%` |
//! | `String(x)` / template literals | Rust `{}` prints `1e21` as `1000000000000000000000` | [`js_number_to_string`] |
//!
//! `f64::max`/`min` are the worst offender: `Math.max(NaN, 1)` is `NaN` (it
//! poisons the result so a failed property evaluation stays visible), whereas
//! `f64::max(NAN, 1.0)` quietly returns `1.0` and hides it. Grep the TS you are
//! porting for `Math.max`/`Math.min` and use the helpers here (or the
//! [`Scalar::js_max`](crate::scalar::Scalar::js_max) methods in generic code).
//!
//! Transcendental functions (`exp`, `ln`, `pow`, `sin`, …) come from
//! [`crate::math`], ports of V8's own `Math.*` that give the same bits on
//! every platform.  The one exception is `Math.pow`, which V8 delegates to
//! the platform `pow`: the portable stand-in (musl) differs from the macOS
//! value behind the goldens on ~0.2 % of arguments, by one ulp, so golden
//! comparisons keep a tolerance for anything that passes through `pow`.

/// `Math.max(a, b)`: `NaN` if either argument is `NaN`; `+0` beats `-0`.
#[inline]
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        // Math.max(-0, +0) is +0 whichever order they come in.
        if a.is_sign_negative() { b } else { a }
    } else if a > b {
        a
    } else {
        b
    }
}

/// `Math.min(a, b)`: `NaN` if either argument is `NaN`; `-0` beats `+0`.
#[inline]
pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// `Math.max(...values)`; the empty maximum is `-∞`, as in JS.
pub fn js_max_all<I: IntoIterator<Item = f64>>(values: I) -> f64 {
    values.into_iter().fold(f64::NEG_INFINITY, js_max)
}

/// `Math.min(...values)`; the empty minimum is `+∞`, as in JS.
pub fn js_min_all<I: IntoIterator<Item = f64>>(values: I) -> f64 {
    values.into_iter().fold(f64::INFINITY, js_min)
}

/// `Math.min(Math.max(x, lo), hi)` — the TS clamp idiom. Unlike
/// `f64::clamp` it never panics: with `lo > hi` the result is `hi`, and a NaN
/// anywhere gives NaN.
#[inline]
pub fn js_clamp(x: f64, lo: f64, hi: f64) -> f64 {
    js_min(js_max(x, lo), hi)
}

/// `Math.round(x)`: round half toward `+∞` (`2.5 → 3`, `-2.5 → -2`), keeping
/// the sign of zero (`-0.3 → -0`). `f64::round` rounds half away from zero.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 && x < 0.0 { -0.0 } else { r }
}

/// `Math.pow(x, y)`, including the two places the ECMAScript definition
/// departs from C99 `pow` (any `y = NaN` gives `NaN`, and `|x| = 1` with
/// infinite `y` gives `NaN`; C returns `1`) and V8's inline `y = 2` (`x * x`)
/// and `y = 0.5` (`sqrt(x + 0)`) cases: [`crate::math::pow`].
#[inline]
pub fn js_pow(x: f64, y: f64) -> f64 {
    crate::math::pow(x, y)
}

/// `Math.log(x)` for the CEA ln(Pc) lookup.  It was introduced to replace
/// the platform `ln` there before every call site moved to [`crate::math`]:
/// macOS libm rounds `ln(1527941.3721883015)` one ulp above V8 (the exact
/// value sits within 2e-17 of the midpoint); in the reacting-junction CEA
/// lookup that ulp moved an FD Jacobian entry by 6e-10 relative and, through
/// the tolerance-limited inner Newton, the `lox-rp-1-thruster-transient-startup`
/// iteration counts.  [`crate::math::ln`] is V8's `Math.log` itself; the
/// name is kept as the call site of that finding.
#[inline]
pub fn js_log(x: f64) -> f64 {
    crate::math::ln(x)
}

/// `Math.sign(x)`: `±0` and `NaN` map to themselves.
#[inline]
pub fn js_sign(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        x
    } else if x > 0.0 {
        1.0
    } else {
        -1.0
    }
}

/// `String(x)` for a JS number (ECMAScript `Number::toString`, radix 10):
/// shortest round-trip digits, exponent form outside `1e-7 ≤ |x| < 1e21`,
/// `-0` prints as `0`, `NaN`/`Infinity`/`-Infinity` spelled as in JS.
pub fn js_number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x == 0.0 {
        return "0".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    // `{:e}` yields a shortest digit string that round-trips: "d.ddde±x".
    let ax = x.abs();
    let mut sci = format!("{:e}", ax);
    // ECMAScript additionally requires the k-digit candidate CLOSEST to x, and
    // the even one on an exact tie (e.g. 739520332877168.25 → "...168.2"),
    // where the shortest-digits generator may pick either. The exactly rounded
    // k-digit rendering (ties-to-even on the exact binary value) is that
    // candidate whenever it round-trips.
    let k_digits = sci
        .split_once('e')
        .map_or(0, |(m, _)| m.chars().filter(char::is_ascii_digit).count());
    if k_digits > 0 {
        let exact = format!("{:.*e}", k_digits - 1, ax);
        if exact.parse::<f64>() == Ok(ax) {
            sci = exact;
        }
    }
    let (mantissa, exp) = sci
        .split_once('e')
        .expect("LowerExp always has an exponent");
    let exp: i32 = exp.parse().expect("LowerExp exponent is an integer");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    // ECMAScript's `n`: the decimal point sits after the n-th digit.
    let n = exp + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let esign = if e < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{esign}{}", e.abs())
        } else {
            format!("{}.{}e{esign}{}", &digits[..1], &digits[1..], e.abs())
        }
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_min_propagate_nan_unlike_std() {
        assert!(js_max(f64::NAN, 1.0).is_nan());
        assert!(js_max(1.0, f64::NAN).is_nan());
        assert!(js_min(f64::NAN, 1.0).is_nan());
        assert!(js_min(1.0, f64::NAN).is_nan());
        assert_eq!(f64::NAN.max(1.0), 1.0); // the trap
        assert_eq!(js_max(2.0, 3.0), 3.0);
        assert_eq!(js_min(2.0, 3.0), 2.0);
        assert!(js_max(-0.0, 0.0).is_sign_positive());
        assert!(js_max(0.0, -0.0).is_sign_positive());
        assert!(js_min(0.0, -0.0).is_sign_negative());
        assert!(js_min(-0.0, 0.0).is_sign_negative());
        assert_eq!(js_max_all([]), f64::NEG_INFINITY);
        assert_eq!(js_min_all([]), f64::INFINITY);
        assert_eq!(js_max_all([1.0, 3.0, 2.0]), 3.0);
        assert!(js_min_all([1.0, f64::NAN, 2.0]).is_nan());
    }

    #[test]
    fn clamp_never_panics() {
        assert_eq!(js_clamp(5.0, 0.0, 3.0), 3.0);
        assert_eq!(js_clamp(-5.0, 0.0, 3.0), 0.0);
        assert_eq!(js_clamp(5.0, 3.0, 0.0), 0.0); // lo > hi: min(max(x,lo),hi)
        assert!(js_clamp(f64::NAN, 0.0, 1.0).is_nan());
    }

    #[test]
    fn round_is_half_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-2.6), -3.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
        assert!(js_round(-0.3).is_sign_negative());
        assert_eq!(js_round(-0.3), 0.0);
        assert_eq!(js_round(1e300), 1e300);
        assert!(js_round(f64::NAN).is_nan());
        assert_eq!(2.5_f64.round(), 3.0);
        assert_eq!((-2.5_f64).round(), -3.0); // the trap
    }

    #[test]
    fn pow_special_cases() {
        assert!(js_pow(1.0, f64::NAN).is_nan());
        assert!(js_pow(1.0, f64::INFINITY).is_nan());
        assert!(js_pow(-1.0, f64::NEG_INFINITY).is_nan());
        assert_eq!(js_pow(f64::NAN, 0.0), 1.0);
        assert_eq!(js_pow(2.0, 10.0), 1024.0);
        assert!(js_pow(-8.0, 1.0 / 3.0).is_nan());
        // V8's inline cases.
        assert_eq!(js_pow(f64::NEG_INFINITY, 0.5), f64::INFINITY);
        assert!(js_pow(-0.0, 0.5).is_sign_positive());
        assert!(js_pow(-4.0, 0.5).is_nan());
        let x = 1.0000000000000002_f64;
        assert_eq!(js_pow(x, 2.0), x * x);
    }

    #[test]
    fn sign_keeps_zero_and_nan() {
        assert_eq!(js_sign(3.0), 1.0);
        assert_eq!(js_sign(-3.0), -1.0);
        assert!(js_sign(-0.0).is_sign_negative());
        assert!(js_sign(f64::NAN).is_nan());
    }

    #[test]
    fn number_to_string_matches_ecmascript() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-1.5, "-1.5"),
            (0.1, "0.1"),
            (123456.789, "123456.789"),
            (1e21, "1e+21"),
            (1.5e21, "1.5e+21"),
            (1e20, "100000000000000000000"),
            (1e-6, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (0.000123, "0.000123"),
            (f64::NAN, "NaN"),
            (f64::INFINITY, "Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (0.30000000000000004, "0.30000000000000004"),
        ];
        for (x, s) in cases {
            assert_eq!(js_number_to_string(*x), *s, "{x:?}");
        }
    }
}
