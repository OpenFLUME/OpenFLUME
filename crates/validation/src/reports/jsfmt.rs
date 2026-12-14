//! JavaScript number formatting (`toFixed`, `toExponential`, `toPrecision`,
//! `String(number)`), so the generated Markdown is byte-comparable with the
//! TypeScript reports.
//!
//! Rust's `{:.N}` is correctly rounded like JS except at exact decimal ties
//! (JS rounds the tie up in magnitude, Rust to even); the ties are detected on
//! the exact binary expansion and rounded up here.

pub use openflume_core::js_compat::js_number_to_string as num;

fn non_finite(x: f64) -> Option<String> {
    if x.is_nan() {
        Some("NaN".into())
    } else if x.is_infinite() {
        Some(if x > 0.0 { "Infinity" } else { "-Infinity" }.into())
    } else {
        None
    }
}

/// Is `|x|·10^d` exactly `n + ½` for an integer `n` (a decimal tie at `d`
/// fractional digits)?
fn is_tie(ax: f64, d: usize) -> bool {
    let probe = format!("{:.*}", d + 1, ax);
    if !probe.ends_with('5') {
        return false;
    }
    // Tie ⇔ the exact expansion is the probe followed by zeros only.
    let exact = format!("{:.*}", d + 1 + 1100, ax);
    exact[probe.len()..].bytes().all(|b| b == b'0')
}

/// Increment the last decimal digit of a plain decimal string `s` ("12.34"),
/// propagating carries.
fn bump_last_digit(s: &str) -> String {
    let mut b: Vec<u8> = s.bytes().collect();
    let mut i = b.len();
    loop {
        if i == 0 {
            b.insert(0, b'1');
            break;
        }
        i -= 1;
        match b[i] {
            b'.' => {}
            b'9' => b[i] = b'0',
            _ => {
                b[i] += 1;
                break;
            }
        }
    }
    String::from_utf8(b).unwrap()
}

/// `x.toFixed(d)`.
pub fn fixed(x: f64, d: usize) -> String {
    if let Some(s) = non_finite(x) {
        return s;
    }
    if x.abs() >= 1e21 {
        return num(x);
    }
    let neg = x < 0.0;
    let ax = x.abs();
    let mut s = format!("{:.*}", d, ax);
    if is_tie(ax, d) {
        // Rust rounded the tie to even; JS picks the larger n.
        let probe = format!("{:.*}", d + 1, ax);
        let mut trunc = probe[..probe.len() - 1].to_string();
        if trunc.ends_with('.') {
            trunc.pop();
        }
        s = bump_last_digit(&trunc);
    }
    // JS prints "-0.00" as "0.00" only for -0 itself; any negative x whose
    // rounded magnitude is zero keeps the sign ("-0.00").
    if neg && x != 0.0 { format!("-{s}") } else { s }
}

fn exp_parts(ax: f64, d: usize) -> (String, i32) {
    let s = format!("{:.*e}", d, ax);
    let (m, e) = s.split_once('e').unwrap();
    let mut mant = m.to_string();
    let mut exp: i32 = e.parse().unwrap();
    // Tie: the exact value is a mantissa of d+2 digits ending in 5.
    let probe = format!("{:.*e}", d + 1, ax);
    let (pm, pe) = probe.split_once('e').unwrap();
    if pm.ends_with('5') {
        let exact = format!("{:.*e}", d + 1 + 1100, ax);
        let (em, _) = exact.split_once('e').unwrap();
        if em[pm.len()..].bytes().all(|b| b == b'0') {
            let mut trunc = pm[..pm.len() - 1].to_string();
            if trunc.ends_with('.') {
                trunc.pop();
            }
            mant = bump_last_digit(&trunc);
            exp = pe.parse().unwrap();
            if mant.starts_with("10") {
                mant = if d == 0 {
                    "1".into()
                } else {
                    format!("1.{}", "0".repeat(d))
                };
                exp += 1;
            }
        }
    }
    (mant, exp)
}

/// `x.toExponential(d)` (`1.23e+4`, `5e-7`).
pub fn exponential(x: f64, d: usize) -> String {
    if let Some(s) = non_finite(x) {
        return s;
    }
    let neg = x < 0.0;
    let (m, e) = exp_parts(x.abs(), d);
    let sign = if e < 0 { '-' } else { '+' };
    let body = format!("{m}e{sign}{}", e.abs());
    if neg { format!("-{body}") } else { body }
}

/// `x.toPrecision(p)`.
pub fn precision(x: f64, p: usize) -> String {
    if let Some(s) = non_finite(x) {
        return s;
    }
    if x == 0.0 {
        return if p > 1 {
            format!("0.{}", "0".repeat(p - 1))
        } else {
            "0".into()
        };
    }
    let neg = x < 0.0;
    let (m, e) = exp_parts(x.abs(), p - 1);
    let body = if e < -6 || e >= p as i32 {
        let sign = if e < 0 { '-' } else { '+' };
        format!("{m}e{sign}{}", e.abs())
    } else {
        let digits: String = m.chars().filter(|c| *c != '.').collect();
        if e >= 0 {
            let int_len = e as usize + 1;
            if digits.len() > int_len {
                format!("{}.{}", &digits[..int_len], &digits[int_len..])
            } else {
                digits
            }
        } else {
            format!("0.{}{}", "0".repeat((-e - 1) as usize), digits)
        }
    };
    if neg { format!("-{body}") } else { body }
}

/// `x.toLocaleString("en-US")`-free thousands helper is not needed; the
/// reports only use the three methods above.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_matches_js() {
        assert_eq!(fixed(2.5, 0), "3");
        assert_eq!(fixed(0.125, 2), "0.13");
        assert_eq!(fixed(1.005, 2), "1.00"); // binary value is below the tie
        assert_eq!(fixed(-2.5, 0), "-3");
        assert_eq!(fixed(9.995, 2), "9.99"); // 9.9949999…
        assert_eq!(fixed(0.5, 0), "1");
        assert_eq!(fixed(1.45, 1), "1.4"); // 1.4499999…
        assert_eq!(fixed(99.5, 0), "100");
        assert_eq!(fixed(f64::NAN, 2), "NaN");
        assert_eq!(fixed(-0.0004, 2), "-0.00");
        assert_eq!(fixed(0.0, 3), "0.000");
    }

    #[test]
    fn to_exponential_matches_js() {
        assert_eq!(exponential(123456.0, 2), "1.23e+5");
        assert_eq!(exponential(0.000123, 1), "1.2e-4");
        assert_eq!(exponential(0.0, 2), "0.00e+0");
        assert_eq!(exponential(1.25, 1), "1.3e+0");
        assert_eq!(exponential(9.5, 0), "1e+1");
        assert_eq!(exponential(-5e-7, 0), "-5e-7");
    }

    #[test]
    fn to_precision_matches_js() {
        assert_eq!(precision(123.456, 4), "123.5");
        assert_eq!(precision(0.00012345, 3), "0.000123");
        assert_eq!(precision(1234567.0, 3), "1.23e+6");
        assert_eq!(precision(0.0, 3), "0.00");
        assert_eq!(precision(1e-7, 2), "1.0e-7");
        assert_eq!(precision(5.0, 1), "5");
        assert_eq!(precision(99.99, 3), "100");
    }
}
