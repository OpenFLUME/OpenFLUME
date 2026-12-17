//! A small dense row-major matrix for the solver's Jacobians.
//!
//! One flat `Vec<f64>` instead of a vector of row vectors: a Jacobian is
//! rebuilt every Newton iteration, and a flat buffer is reused without
//! reallocating, copied with one `memcpy`, and keeps every row contiguous.
//! `m[i][k]` and `m[(i, k)]` both address the entry in row `i`, column `k`.

use std::ops::{Index, IndexMut};

use serde::{Serialize, Serializer};

use super::linalg::{mat_vec, mat_vec_trans};

/// Dense row-major matrix of `f64`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Matrix {
    n_rows: usize,
    n_cols: usize,
    data: Vec<f64>,
}

impl Matrix {
    /// An `n_rows × n_cols` matrix of zeros.
    pub fn zeros(n_rows: usize, n_cols: usize) -> Self {
        Matrix {
            n_rows,
            n_cols,
            data: vec![0.0; n_rows * n_cols],
        }
    }

    /// An `n × n` matrix of zeros.
    pub fn square(n: usize) -> Self {
        Self::zeros(n, n)
    }

    /// Build from row vectors, which must all have the same length.
    pub fn from_rows(rows: &[Vec<f64>]) -> Self {
        let n_cols = rows.first().map_or(0, Vec::len);
        let mut data = Vec::with_capacity(rows.len() * n_cols);
        for row in rows {
            assert_eq!(row.len(), n_cols, "ragged matrix rows");
            data.extend_from_slice(row);
        }
        Matrix {
            n_rows: rows.len(),
            n_cols,
            data,
        }
    }

    /// The rows as vectors (for reporting and tests).
    pub fn to_rows(&self) -> Vec<Vec<f64>> {
        (0..self.n_rows).map(|i| self.row(i).to_vec()).collect()
    }

    pub fn n_rows(&self) -> usize {
        self.n_rows
    }

    pub fn n_cols(&self) -> usize {
        self.n_cols
    }

    /// Number of rows (the length of `m[i]` is `n_cols`).
    pub fn len(&self) -> usize {
        self.n_rows
    }

    pub fn is_empty(&self) -> bool {
        self.n_rows == 0
    }

    /// Resize to `n_rows × n_cols` and set every entry to zero, keeping the
    /// allocation when it is large enough.
    pub fn reset(&mut self, n_rows: usize, n_cols: usize) {
        self.n_rows = n_rows;
        self.n_cols = n_cols;
        self.data.clear();
        self.data.resize(n_rows * n_cols, 0.0);
    }

    /// Set every entry to `value`.
    pub fn fill(&mut self, value: f64) {
        self.data.fill(value);
    }

    /// Make `self` an exact copy of `other`, reusing the allocation.
    pub fn copy_from(&mut self, other: &Matrix) {
        self.n_rows = other.n_rows;
        self.n_cols = other.n_cols;
        self.data.clear();
        self.data.extend_from_slice(&other.data);
    }

    /// Row `i` as a slice.
    pub fn row(&self, i: usize) -> &[f64] {
        &self.data[i * self.n_cols..(i + 1) * self.n_cols]
    }

    /// Row `i` as a mutable slice.
    pub fn row_mut(&mut self, i: usize) -> &mut [f64] {
        &mut self.data[i * self.n_cols..(i + 1) * self.n_cols]
    }

    /// The rows in order.
    pub fn rows(&self) -> impl Iterator<Item = &[f64]> {
        (0..self.n_rows).map(|i| self.row(i))
    }

    /// J·v (see [`mat_vec`]).
    pub fn mat_vec(&self, v: &[f64]) -> Vec<f64> {
        mat_vec(self, v)
    }

    /// Jᵀ·v (see [`mat_vec_trans`]).
    pub fn mat_vec_trans(&self, v: &[f64]) -> Vec<f64> {
        mat_vec_trans(self, v)
    }
}

impl Index<usize> for Matrix {
    type Output = [f64];

    fn index(&self, i: usize) -> &[f64] {
        self.row(i)
    }
}

impl IndexMut<usize> for Matrix {
    fn index_mut(&mut self, i: usize) -> &mut [f64] {
        self.row_mut(i)
    }
}

impl Index<(usize, usize)> for Matrix {
    type Output = f64;

    fn index(&self, (i, k): (usize, usize)) -> &f64 {
        &self.row(i)[k]
    }
}

impl IndexMut<(usize, usize)> for Matrix {
    fn index_mut(&mut self, (i, k): (usize, usize)) -> &mut f64 {
        &mut self.row_mut(i)[k]
    }
}

/// Serialised as an array of row arrays.
impl Serialize for Matrix {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_rows().serialize(serializer)
    }
}
