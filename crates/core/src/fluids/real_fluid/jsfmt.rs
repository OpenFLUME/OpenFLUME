//! JavaScript `Number.prototype.toExponential` / `toFixed` for the error
//! messages (the text is part of the contract: the TypeScript goldens and the
//! solver's fallback logic match on it).
//!
//! Both differ from Rust's `{:e}` / `{:.N}` only in the tie rule: JS picks the
//! LARGER candidate when two are equally close to `x` (after taking the sign
//! out), Rust rounds ties to even.  A tie needs a binary-exact midpoint (for
//! example `0.125.toFixed(2)`), which a double can only hit when it is
//! dyadic — rare, but cheap to get right.

/// Digits (without the point) of `ax` (finite, > 0) rounded to
/// `fraction_digits + 1` significant digits with the JS tie rule, and the
/// decimal exponent.
fn exponential_digits(ax: f64, fraction_digits: usize) -> (Vec<u8>, i32) {
    let wide = format!("{ax:.prec$e}", prec = fraction_digits + 40);
    let (mant, exp) = wide.split_once('e').expect("exponential format");
    let exp: i32 = exp.parse().expect("exponent");
    let digits: Vec<u8> = mant.bytes().filter(u8::is_ascii_digit).collect();
    let keep = fraction_digits + 1;
    let tail = &digits[keep..];
    // Rust prints the exact expansion; the digits past `keep` decide the
    // rounding (JS: ties go up, i.e. `>= 5` after exact expansion).
    let round_up = tail[0] >= b'5';
    let mut kept = digits[..keep].to_vec();
    let mut exp = exp;
    if round_up {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                kept.pop();
                exp += 1;
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    (kept, exp)
}

/// `x.toExponential(fraction_digits)` (`1.013e+5`, `0.000e+0`).
pub fn to_exponential(x: f64, fraction_digits: usize) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let (digits, exp) = if x == 0.0 {
        (vec![b'0'; fraction_digits + 1], 0)
    } else {
        exponential_digits(x.abs(), fraction_digits)
    };
    let frac = if digits.len() > 1 {
        format!(".{}", String::from_utf8_lossy(&digits[1..]))
    } else {
        String::new()
    };
    format!(
        "{sign}{}{frac}e{}{}",
        digits[0] as char,
        if exp < 0 { "-" } else { "+" },
        exp.abs()
    )
}

/// `x.toFixed(fraction_digits)`; values with `|x| >= 1e21` print as
/// `String(x)` in JS (not reachable from the message sites, which print
/// physical pressures/enthalpies, but kept total).
pub fn to_fixed(x: f64, fraction_digits: usize) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if x.abs() >= 1e21 {
        return crate::js_compat::js_number_to_string(x);
    }
    let ax = x.abs();
    let wide = format!("{ax:.prec$}", prec = fraction_digits + 40);
    let (int_part, frac_part) = wide.split_once('.').expect("fixed format");
    let mut digits: Vec<u8> = int_part.bytes().collect();
    digits.extend(frac_part.bytes().take(fraction_digits));
    let round_up = frac_part.as_bytes()[fraction_digits] >= b'5';
    if round_up {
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
    }
    let int_len = digits.len() - fraction_digits;
    let body = if fraction_digits == 0 {
        String::from_utf8_lossy(&digits).into_owned()
    } else {
        format!(
            "{}.{}",
            String::from_utf8_lossy(&digits[..int_len]),
            String::from_utf8_lossy(&digits[int_len..])
        )
    };
    // JS: a negative x that rounds to zero keeps the sign only if x < 0 and
    // the result is non-zero ("-0.00" is printed as "-0.00" by JS: toFixed
    // sets s="-" whenever x < 0).
    if x < 0.0 { format!("-{body}") } else { body }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_matches_js() {
        assert_eq!(to_exponential(101325.0, 3), "1.013e+5");
        assert_eq!(to_exponential(5.5158e6, 3), "5.516e+6");
        assert_eq!(to_exponential(0.0, 3), "0.000e+0");
        assert_eq!(to_exponential(-1e-5, 3), "-1.000e-5");
        assert_eq!(to_exponential(-100.0, 3), "-1.000e+2");
        assert_eq!(to_exponential(9.9996e4, 3), "1.000e+5");
        // 1.0625 is dyadic: JS rounds the tie up (Rust's {:e} says 1.062e0).
        assert_eq!(to_exponential(1.0625, 3), "1.063e+0");
        assert_eq!(to_exponential(f64::INFINITY, 3), "Infinity");
    }

    #[test]
    fn fixed_matches_js() {
        assert_eq!(to_fixed(373.1243, 2), "373.12");
        assert_eq!(to_fixed(0.0, 2), "0.00");
        assert_eq!(to_fixed(-5.0, 2), "-5.00");
        assert_eq!(to_fixed(0.125, 2), "0.13"); // JS tie → larger
        assert_eq!(to_fixed(99.999, 2), "100.00");
        assert_eq!(to_fixed(1e15, 2), "1000000000000000.00");
        assert_eq!(to_fixed(0.5, 0), "1");
        assert_eq!(to_fixed(0.9996, 3), "1.000");
        assert_eq!(to_fixed(0.1, 3), "0.100");
    }
}
