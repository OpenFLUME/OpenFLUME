//! Port of the parts of CoolProp's `Polynomial2DFrac` (`src/PolyMath.cpp`)
//! and Eigen's `poly_eval` that the incompressible backend uses.
//!
//! Coefficient matrices are row-major: row `i` multiplies `(T − Tbase)^i`,
//! column `j` multiplies `(x − xbase)^j`.  The operation order of every
//! evaluation is CoolProp's (Horner over rows, each row evaluated in the
//! second variable first), so values agree with CoolProp to the last bit up
//! to libm (`exp`, `ln`, `pow`) and the compiler's floating-point
//! contraction.  Transcendentals go through `math.rs` (`libm`).
//!
//! Derived and integrated coefficient matrices are formed once, when a fluid
//! is loaded, instead of on every call as in CoolProp.  The arithmetic per
//! coefficient (`c · i`, `c / (i + 1)`) is the same, so this changes no bit.

use super::math;

/// `CPPOLY_EPSILON`: below this distance from the expansion point a term
/// with a negative exponent is linearised instead of divided by ~0.
const CPPOLY_EPSILON: f64 = f64::EPSILON * 100.0;
/// `CPPOLY_DELTA`: half-width of the linearisation interval.
const CPPOLY_DELTA: f64 = CPPOLY_EPSILON * 10.0;

/// Dense row-major coefficient matrix.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mat {
    pub rows: usize,
    pub cols: usize,
    pub v: Vec<f64>,
}

impl Mat {
    pub fn new(rows: usize, cols: usize, v: Vec<f64>) -> Mat {
        debug_assert_eq!(rows * cols, v.len());
        Mat { rows, cols, v }
    }

    pub fn at(&self, i: usize, j: usize) -> f64 {
        self.v[i * self.cols + j]
    }

    pub fn row(&self, i: usize) -> &[f64] {
        &self.v[i * self.cols..(i + 1) * self.cols]
    }

    /// `Polynomial2DFrac::deriveCoeffs(c, axis = 0, times = 1, firstExponent = 0)`:
    /// row `i` times `i + 0`.
    pub fn derive_t(&self) -> Mat {
        let mut m = self.clone();
        for i in 0..m.rows {
            for j in 0..m.cols {
                m.v[i * m.cols + j] *= i as f64 + 0.0;
            }
        }
        m
    }

    /// `Polynomial2D::integrateCoeffs(c, axis = 0, times = 1)`: a zero row
    /// is prepended and new row `i + 1` is old row `i` divided by `i + 1`.
    pub fn integrate_t(&self) -> Mat {
        let mut v = vec![0.0; (self.rows + 1) * self.cols];
        for i in 0..self.rows {
            for j in 0..self.cols {
                v[(i + 1) * self.cols + j] = self.at(i, j) / (i as f64 + 1.0);
            }
        }
        Mat::new(self.rows + 1, self.cols, v)
    }

    /// Rows `from..` (Eigen `block(from, 0, r − from, c)`).
    pub fn rows_from(&self, from: usize) -> Mat {
        let from = from.min(self.rows);
        Mat::new(
            self.rows - from,
            self.cols,
            self.v[from * self.cols..].to_vec(),
        )
    }

    /// Exact second derivative in the first variable,
    /// `Σ_{i≥2} i (i − 1) a_i (T − Tbase)^{i−2}`.  CoolProp has no
    /// counterpart; it feeds the analytic `∂h/∂T` of the port.
    pub fn second_derivative_t(&self) -> Mat {
        let rows = self.rows.saturating_sub(2);
        let mut v = Vec::with_capacity(rows * self.cols);
        for i in 2..self.rows {
            let f = (i * (i - 1)) as f64;
            v.extend(self.row(i).iter().map(|c| c * f));
        }
        Mat::new(rows, self.cols, v)
    }
}

/// Eigen `poly_eval`: Horner for `|x| ≤ 1`, otherwise Horner in `1/x`
/// scaled by `x^(n−1)` ("stabilised Horner").  `p[i]` multiplies `x^i`.
pub(crate) fn poly_eval(p: &[f64], x: f64) -> f64 {
    let n = p.len();
    debug_assert!(n > 0);
    if x * x <= 1.0 {
        let mut val = p[n - 1];
        for i in (0..n - 1).rev() {
            val = val * x + p[i];
        }
        val
    } else {
        let mut val = p[0];
        let inv_x = 1.0 / x;
        for c in &p[1..] {
            val = val * inv_x + c;
        }
        math::powf(x, (n - 1) as f64) * val
    }
}

/// 1-D `Polynomial2DFrac::evaluate(c, x_in, firstExponent = 0, x_base)`.
pub(crate) fn eval1(coeffs: &[f64], x_in: f64, x_base: f64) -> f64 {
    let neg_exp = 0.0;
    let mut pos_exp = 0.0;
    if !coeffs.is_empty() {
        pos_exp += poly_eval(coeffs, x_in - x_base);
    }
    neg_exp + pos_exp
}

/// 2-D `Polynomial2DFrac::evaluate(c, x_in, y_in, x_exp, y_exp = 0, x_base,
/// y_base)` for `x_exp ≤ 0` (the only exponents the incompressible backend
/// uses: 0 for values and integrals, −1 for the derivative).
pub(crate) fn eval2(m: &Mat, x_in: f64, y_in: f64, x_exp: i32, x_base: f64, y_base: f64) -> f64 {
    eval2_rows(m.rows, x_in, x_exp, x_base, &|i| {
        eval1(m.row(i), y_in, y_base)
    })
}

/// The row loop of the 2-D `evaluate`, with row `i` evaluated in the second
/// variable by `row(i)`.
fn eval2_rows(rows: usize, x_in: f64, x_exp: i32, x_base: f64, row: &dyn Fn(usize) -> f64) -> f64 {
    debug_assert!(x_exp <= 0);
    if x_exp < 0 && (x_in - x_base).abs() < CPPOLY_EPSILON {
        let x_lo = x_base - CPPOLY_DELTA;
        let x_hi = x_base + CPPOLY_DELTA;
        let z_lo = eval2_rows(rows, x_lo, x_exp, x_base, row);
        let z_hi = eval2_rows(rows, x_hi, x_exp, x_base, row);
        return (z_hi - z_lo) / (x_hi - x_lo) * (x_in - x_lo) + z_lo;
    }
    let mut first = 0;
    let mut neg_exp = 0.0;
    let mut i = 0;
    while i > x_exp {
        if first < rows {
            neg_exp += row(first);
            first += 1;
        }
        neg_exp /= x_in - x_base;
        i -= 1;
    }
    let mut pos_exp = 0.0;
    if rows > first {
        pos_exp += row(rows - 1);
        for k in (first..rows - 1).rev() {
            pos_exp *= x_in - x_base;
            pos_exp += row(k);
        }
    }
    neg_exp + pos_exp
}

/// `Polynomial2DFrac::integral(c, x_in, y_in, axis = 0, x_exp = −1, y_exp = 0,
/// x_base, y_base)`: the indefinite integral of `Σ c_ij (x − x_base)^i
/// (y − y_base)^j / x` over `x`, CoolProp's entropy integral `∫ c/T dT`.
///
/// `int_rest` must be `c.rows_from(1).integrate_t()` (precomputed).
pub(crate) fn integral_frac(
    c: &Mat,
    int_rest: &Mat,
    x_in: f64,
    y_in: f64,
    x_base: f64,
    y_base: f64,
) -> f64 {
    if x_base.abs() < f64::EPSILON {
        // Uncentred: c_0j ln(x) + Σ_{i≥1} c_ij x^i / i, with the logarithm
        // multiplied into each coefficient of row 0 before the row is
        // evaluated in y (as CoolProp's `row(0) * log(...)`).
        let ln = math::ln(x_in - x_base);
        let row0: Vec<f64> = c.row(0).iter().map(|v| v * ln).collect();
        debug_assert_eq!(int_rest.rows, c.rows);
        return eval2_rows(int_rest.rows, x_in, 0, x_base, &|i| {
            if i == 0 {
                eval1(&row0, y_in, y_base)
            } else {
                eval1(int_rest.row(i), y_in, y_base)
            }
        });
    }
    // Centred: reduce to a polynomial in x, then `fracIntCentral`.
    let a: Vec<f64> = (0..c.rows).map(|i| eval1(c.row(i), y_in, y_base)).collect();
    frac_int_central(&a, x_in, x_base)
}

/// `Polynomial2DFrac::factorial`.
fn factorial(n: i32) -> f64 {
    let mut value = 1.0;
    for i in 2..=n {
        value *= i as f64;
    }
    value
}

/// `Polynomial2DFrac::binom`.
fn binom(n: i32, k: i32) -> f64 {
    if k == 1 {
        return n as f64 * 1.0;
    }
    factorial(n) / (factorial(k) * factorial(n - k))
}

/// `Polynomial2DFrac::fracIntCentral`: `∫ Σ a_j (x − x_b)^j / x dx` by the
/// binomial expansion of `(x − x_b)^j` (CoolProp's `fracIntCentralDvector`).
fn frac_int_central(a: &[f64], x_in: f64, x_base: f64) -> f64 {
    let mut result = 0.0;
    for (j, aj) in a.iter().enumerate() {
        let j = j as i32;
        let mut tmp = math::powf(-1.0, j as f64) * math::ln(x_in) * math::powf(x_base, j as f64);
        for k in 0..j {
            tmp += binom(j, k) * math::powf(-1.0, k as f64) / ((j - k) as f64)
                * math::powf(x_in, (j - k) as f64)
                * math::powf(x_base, k as f64);
        }
        result += aj * tmp;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poly_eval_branches_agree_with_direct_sum() {
        let p = [1.5, -2.0, 0.25, 3.0];
        for x in [-3.0f64, -1.0, -0.5, 0.0, 0.7, 1.0, 2.5, 40.0] {
            let direct: f64 = p
                .iter()
                .enumerate()
                .map(|(i, c)| c * math::powf(x, i as f64))
                .sum();
            let got = poly_eval(&p, x);
            assert!(
                (got - direct).abs() <= 1e-13 * direct.abs().max(1.0),
                "x={x}"
            );
        }
    }

    /// The derivative path (x_exp = −1 on the derived matrix) equals the
    /// analytic derivative, including at the expansion point where CoolProp
    /// linearises.
    #[test]
    fn derivative_and_integrals_match_analytic_forms() {
        // c(T, y) = 2 + 3 (T − 10) + 0.5 (T − 10)^2, independent of y
        let c = Mat::new(3, 1, vec![2.0, 3.0, 0.5]);
        let d = c.derive_t();
        for t in [10.0, 12.0, 7.5] {
            let got = eval2(&d, t, 0.0, -1, 10.0, 0.0);
            let want = 3.0 + (t - 10.0);
            assert!((got - want).abs() < 1e-11, "T={t}: {got} vs {want}");
        }
        let i = c.integrate_t();
        let t = 13.0;
        let want = 2.0 * 3.0 + 1.5 * 9.0 + 0.5 * 27.0 / 3.0;
        assert!((eval2(&i, t, 0.0, 0, 10.0, 0.0) - want).abs() < 1e-12);
        // ∫ c/T dT, centred (x_base = 10) and uncentred (x_base = 0) forms
        // differ by a constant only.
        let rest = c.rows_from(1).integrate_t();
        let f = |t: f64| integral_frac(&c, &rest, t, 0.0, 10.0, 0.0);
        let num = (f(13.0 + 1e-4) - f(13.0 - 1e-4)) / 2e-4;
        let want = (2.0 + 3.0 * 3.0 + 0.5 * 9.0) / 13.0;
        assert!((num - want).abs() < 1e-7, "{num} vs {want}");
        let c0 = Mat::new(3, 1, vec![2.0, 3.0, 0.5]);
        let rest0 = c0.rows_from(1).integrate_t();
        let g = integral_frac(&c0, &rest0, 13.0, 0.0, 0.0, 0.0);
        let want = 2.0 * math::ln(13.0) + 3.0 * 13.0 + 0.25 * 169.0;
        assert!((g - want).abs() < 1e-12);
    }
}
