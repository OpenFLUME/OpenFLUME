//! JavaScript `Number.prototype.toPrecision / toExponential / toFixed`.
//!
//! The TypeScript UI formats every number through these, and the exact digits
//! are user-visible (and pinned by tests), so the ties-round-up rule is kept:
//! ECMAScript picks "the larger n" when two candidates are equally close, i.e.
//! it rounds a tie away from zero, whereas Rust's formatter rounds a tie to
//! even.  A tie can only occur when the decimal expansion of the (binary)
//! double terminates exactly at a `5`, which is detected by asking for 30 more
//! digits than needed (a double cannot carry a `5` followed by 30 zeros and
//! then more digits: that would need more than 53 mantissa bits).

/// `x.toExponential(fraction_digits)` as `(mantissa digits string, exponent)`
/// for a finite, non-negative `x`, with ties rounded up.
fn exp_digits(x: f64, fraction_digits: usize) -> (String, i32) {
    let r = format!("{:.*e}", fraction_digits, x);
    let (mant, exp) = r.split_once('e').expect("exponent form");
    let wide = format!("{:.*e}", fraction_digits + 30, x);
    let (wmant, _) = wide.split_once('e').expect("exponent form");
    let tail = &wmant.replace('.', "")[fraction_digits + 1..];
    let is_tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    if is_tie {
        // Rust rounded the tie to even; round the truncated digits up instead.
        let wide_digits: Vec<u8> = wmant
            .replace('.', "")
            .bytes()
            .take(fraction_digits + 1)
            .collect();
        let wide_exp: i32 = wide.split_once('e').unwrap().1.parse().unwrap();
        return round_up(wide_digits, wide_exp);
    }
    (mant.replace('.', ""), exp.parse().expect("exponent"))
}

fn round_up(mut digits: Vec<u8>, mut exp: i32) -> (String, i32) {
    let mut i = digits.len();
    loop {
        if i == 0 {
            digits.insert(0, b'1');
            digits.pop();
            exp += 1;
            break;
        }
        i -= 1;
        if digits[i] == b'9' {
            digits[i] = b'0';
        } else {
            digits[i] += 1;
            break;
        }
    }
    (String::from_utf8(digits).unwrap(), exp)
}

fn with_point(digits: &str) -> String {
    if digits.len() > 1 {
        format!("{}.{}", &digits[..1], &digits[1..])
    } else {
        digits.to_string()
    }
}

/// `x.toExponential(fraction_digits)`; non-finite values use `String(x)`.
pub fn to_exponential(x: f64, fraction_digits: usize) -> String {
    if !x.is_finite() {
        return non_finite(x);
    }
    let sign = if x.is_sign_negative() && x != 0.0 {
        "-"
    } else {
        ""
    };
    let (digits, exp) = exp_digits(x.abs(), fraction_digits);
    format!(
        "{sign}{}e{}{}",
        with_point(&digits),
        if exp < 0 { "-" } else { "+" },
        exp.abs()
    )
}

/// `x.toPrecision(precision)` (1..=100); non-finite values use `String(x)`.
pub fn to_precision(x: f64, precision: usize) -> String {
    if !x.is_finite() {
        return non_finite(x);
    }
    let p = precision.max(1);
    let sign = if x.is_sign_negative() && x != 0.0 {
        "-"
    } else {
        ""
    };
    if x == 0.0 {
        return if p == 1 {
            "0".into()
        } else {
            format!("0.{}", "0".repeat(p - 1))
        };
    }
    let (digits, e) = exp_digits(x.abs(), p - 1);
    let body = if e < -6 || e >= p as i32 {
        format!(
            "{}e{}{}",
            with_point(&digits),
            if e < 0 { "-" } else { "+" },
            e.abs()
        )
    } else if e >= 0 {
        let int_len = e as usize + 1;
        if int_len >= digits.len() {
            digits
        } else {
            format!("{}.{}", &digits[..int_len], &digits[int_len..])
        }
    } else {
        format!("0.{}{}", "0".repeat((-e - 1) as usize), digits)
    };
    format!("{sign}{body}")
}

/// `x.toFixed(fraction_digits)`; values at or above 1e21 use `String(x)`.
pub fn to_fixed(x: f64, fraction_digits: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return non_finite_or_big(x);
    }
    let neg = x < 0.0;
    let v = x.abs();
    let r = format!("{:.*}", fraction_digits, v);
    let wide = format!("{:.*}", fraction_digits + 30, v);
    let (int, frac) = wide.split_once('.').unwrap_or((&wide, ""));
    let tail = &frac[fraction_digits..];
    let is_tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    let out = if is_tie {
        let mut digits: Vec<u8> = int.bytes().chain(frac[..fraction_digits].bytes()).collect();
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
        let s = String::from_utf8(digits).unwrap();
        let split = s.len() - fraction_digits;
        if fraction_digits == 0 {
            s
        } else {
            format!("{}.{}", &s[..split], &s[split..])
        }
    } else {
        r
    };
    // JS never prints "-0.00": the sign is dropped when every digit is zero.
    let all_zero = out.bytes().all(|b| b == b'0' || b == b'.');
    if neg && !all_zero {
        format!("-{out}")
    } else {
        out
    }
}

fn non_finite(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else if x > 0.0 {
        "Infinity".into()
    } else {
        "-Infinity".into()
    }
}

fn non_finite_or_big(x: f64) -> String {
    if x.is_finite() {
        openflume_core::js_compat::js_number_to_string(x)
    } else {
        non_finite(x)
    }
}

/// JS `String(parseFloat(x.toPrecision(p)))`: the shortest round-trip text of
/// the value rounded to `p` significant digits (trailing zeros stripped,
/// exponent form collapsed to plain notation when JS would).
pub fn rounded_to_precision_string(x: f64, p: usize) -> String {
    let parsed: f64 = to_precision(x, p).parse().unwrap_or(x);
    openflume_core::js_compat::js_number_to_string(parsed)
}
