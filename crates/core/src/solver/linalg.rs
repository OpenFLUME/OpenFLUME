//! Dense linear-algebra helpers for the solver's small Newton systems
//! (network sizes are tens of unknowns, so O(n³) Gaussian elimination is
//! the right tool — no sparse machinery needed).
//!
//! That premise is the thing to check before optimising here. A network's
//! Jacobian is structurally sparse (a row couples only its own node's
//! neighbours), so the dense factorisation is what would set the cost ceiling
//! on a large model — but only after the Jacobian BUILD stops dominating: the
//! build costs O(n) residual evaluations, each of which is O(edges) plus its
//! property calls. Measured on the shipped models the solve is a low
//! single-digit percentage of step time (`perf` reports
//! `dense_solve_ms`/`dense_solve_calls` next to `jacobian_builds`, which is how
//! to re-check). Replacing this with a banded/sparse factorisation is worth it
//! only once that ratio inverts.
//!
//! Matrices are the row-major [`Matrix`], the shape the Jacobian builders
//! produce.

use super::matrix::Matrix;
use crate::perf::DenseSolveGuard;

/// Solve A·x = b by Gaussian elimination with partial pivoting. A pivot
/// smaller than 1e-14 in magnitude is replaced by ±1e-14 (regularisation,
/// keeping the original sign so the step direction is not flipped) instead
/// of failing, so a structurally singular row yields a huge-but-finite step
/// that the caller's line search / trust region then rejects.
///
/// `a` must be `b.len() × b.len()`; neither input is modified (the
/// elimination works on one flat augmented copy `[A | b]`).
pub fn solve_dense(a: &Matrix, b: &[f64]) -> Vec<f64> {
    let _perf = DenseSolveGuard::new();
    solve_dense_body(a, b)
}

fn solve_dense_body(a: &Matrix, b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let w = n + 1;
    // The augmented matrix [A | b], row-major with row stride `w`.
    let mut m = vec![0.0; n * w];
    for (i, bi) in b.iter().enumerate() {
        m[i * w..i * w + n].copy_from_slice(a.row(i));
        m[i * w + n] = *bi;
    }

    for i in 0..n {
        let mut max_row = i;
        let mut max_val = m[i * w + i].abs();
        for k in (i + 1)..n {
            let v = m[k * w + i].abs();
            if v > max_val {
                max_val = v;
                max_row = k;
            }
        }
        // `<` (not `!(>=)`): a NaN pivot column is neither small nor swapped,
        // exactly as in the TS, so NaN propagates into the solution.
        if max_val < 1e-14 {
            m[i * w + i] = if m[i * w + i] < 0.0 { -1e-14 } else { 1e-14 };
        } else if max_row != i {
            for j in 0..w {
                m.swap(i * w + j, max_row * w + j);
            }
        }

        for k in (i + 1)..n {
            let factor = m[k * w + i] / m[i * w + i];
            for j in i..=n {
                let t = factor * m[i * w + j];
                m[k * w + j] -= t;
            }
        }
    }

    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = m[i * w + n];
        for j in (i + 1)..n {
            sum -= m[i * w + j] * x[j];
        }
        x[i] = sum / m[i * w + i];
    }
    x
}

/// Euclidean norm ‖v‖₂.
pub fn norm2(arr: &[f64]) -> f64 {
    let mut s = 0.0;
    for v in arr {
        s += v * v;
    }
    s.sqrt()
}

/// Dot product aᵀ·b (over `a.len()` terms).
pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut s = 0.0;
    for i in 0..a.len() {
        s += a[i] * b[i];
    }
    s
}

/// Matrix-vector product J·v.
pub fn mat_vec(j: &Matrix, v: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; j.n_rows()];
    for (i, row) in j.rows().enumerate() {
        let mut s = 0.0;
        for k in 0..v.len() {
            s += row[k] * v[k];
        }
        out[i] = s;
    }
    out
}

/// Transposed matrix-vector product Jᵀ·v. A matrix without rows gives an empty
/// vector (the TS threw a TypeError on `J[0].length`).
pub fn mat_vec_trans(j: &Matrix, v: &[f64]) -> Vec<f64> {
    let n = if j.is_empty() { 0 } else { j.n_cols() };
    let mut out = vec![0.0; n];
    for (i, row) in j.rows().enumerate() {
        let vi = v[i];
        for k in 0..n {
            out[k] += row[k] * vi;
        }
    }
    out
}
