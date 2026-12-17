//! Cubic Hermite interpolation in one and two dimensions, and the stretched
//! enthalpy coordinate.
//!
//! Hermite (rather than spline-fitted) interpolation is used throughout
//! because every node value and slope is a pure function of the node's own
//! coordinates (values and first partials come from HEOS, cross partials
//! from neighbouring nodes): no global solve couples distant nodes, so a
//! tile can be built in isolation, in any order, on any thread, and produce
//! the same bits.  The interpolant is C1 across cell edges, and the
//! derivatives returned by [`eval_2d`] / [`eval_1d`] are the exact
//! derivatives of the interpolant (not estimates), which is what the
//! solver's dual-number Jacobian needs.

use crate::math;

/// Hermite basis functions on `s ∈ [0, 1]` and their derivatives:
/// `[h00, h10, h01, h11]` (value at 0, slope at 0, value at 1, slope at 1).
#[inline]
pub(crate) fn basis(s: f64) -> ([f64; 4], [f64; 4]) {
    let s2 = s * s;
    let s3 = s2 * s;
    (
        [
            2.0 * s3 - 3.0 * s2 + 1.0,
            s3 - 2.0 * s2 + s,
            -2.0 * s3 + 3.0 * s2,
            s3 - s2,
        ],
        [
            6.0 * s2 - 6.0 * s,
            3.0 * s2 - 4.0 * s + 1.0,
            -6.0 * s2 + 6.0 * s,
            3.0 * s2 - 2.0 * s,
        ],
    )
}

/// Cubic Hermite value and derivative on one cell of width `d`.
/// `f0, f1` are end values, `g0, g1` end slopes (per unit of the
/// coordinate, not per unit of `s`).
#[inline]
pub(crate) fn eval_1d(s: f64, d: f64, f0: f64, g0: f64, f1: f64, g1: f64) -> (f64, f64) {
    let (b, db) = basis(s);
    let v = f0 * b[0] + d * g0 * b[1] + f1 * b[2] + d * g1 * b[3];
    let dv = (f0 * db[0] + d * g0 * db[1] + f1 * db[2] + d * g1 * db[3]) / d;
    (v, dv)
}

/// Basis weights of one 2-D cell, shared by every property evaluated in it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CellWeights {
    bx: [f64; 4],
    dbx: [f64; 4],
    by: [f64; 4],
    dby: [f64; 4],
    dx: f64,
    dy: f64,
}

impl CellWeights {
    #[inline]
    pub(crate) fn new(s: f64, t: f64, dx: f64, dy: f64) -> CellWeights {
        let (bx, dbx) = basis(s);
        let (by, dby) = basis(t);
        CellWeights {
            bx,
            dbx,
            by,
            dby,
            dx,
            dy,
        }
    }
}

/// One node's data for one property: value, ∂/∂x, ∂/∂y, ∂²/∂x∂y in table
/// coordinates.
pub(crate) type NodeProp = [f64; 4];

/// Bicubic Hermite value and its exact x / y derivatives on a cell with
/// corners `c00 (x0,y0)`, `c10 (x1,y0)`, `c01 (x0,y1)`, `c11 (x1,y1)`.
#[inline]
pub(crate) fn eval_2d(
    w: &CellWeights,
    c00: &NodeProp,
    c10: &NodeProp,
    c01: &NodeProp,
    c11: &NodeProp,
) -> (f64, f64, f64) {
    // Along x the four 1-D Hermite weights are (value@0, slope@0, value@1,
    // slope@1); slopes are scaled by the cell width.
    let (dx, dy) = (w.dx, w.dy);
    // Combine along x for the "value" and "y-slope" rows at y0 and y1.
    let row = |b: &[f64; 4], a: &NodeProp, c: &NodeProp, k: usize, kx: usize| -> f64 {
        a[k] * b[0] + dx * a[kx] * b[1] + c[k] * b[2] + dx * c[kx] * b[3]
    };
    // f along x at y0/y1 (k=0 value, kx=1 x-slope) and fy along x (k=2, kx=3).
    let f_y0 = row(&w.bx, c00, c10, 0, 1);
    let f_y1 = row(&w.bx, c01, c11, 0, 1);
    let g_y0 = row(&w.bx, c00, c10, 2, 3);
    let g_y1 = row(&w.bx, c01, c11, 2, 3);
    let df_y0 = row(&w.dbx, c00, c10, 0, 1) / dx;
    let df_y1 = row(&w.dbx, c01, c11, 0, 1) / dx;
    let dg_y0 = row(&w.dbx, c00, c10, 2, 3) / dx;
    let dg_y1 = row(&w.dbx, c01, c11, 2, 3) / dx;
    let by = &w.by;
    let dby = &w.dby;
    let v = f_y0 * by[0] + dy * g_y0 * by[1] + f_y1 * by[2] + dy * g_y1 * by[3];
    let vx = df_y0 * by[0] + dy * dg_y0 * by[1] + df_y1 * by[2] + dy * dg_y1 * by[3];
    let vy = (f_y0 * dby[0] + dy * g_y0 * dby[1] + f_y1 * dby[2] + dy * g_y1 * dby[3]) / dy;
    (v, vx, vy)
}

/// Monotone map `ξ = g(η)` of `[0, 1]` onto itself that concentrates grid
/// lines where properties vary fastest: `g = E_a ∘ S_b`.
///
/// - `E_a(u) = expm1(a·u) / expm1(a)`: for `a > 0` dense near `ξ = 0`, for
///   `a < 0` near `ξ = 1`.  With `h` roughly linear in T across a region
///   spanning `[T_lo, T_hi]`, `a = ln(T_hi/T_lo)` makes the nodes uniform in
///   `ln T`.
/// - `S_b(η) = ½ + ½·tanh(b(η − ½)) / tanh(b/2)`: for `b > 0` dense at both
///   ends (a liquid region needs nodes at its cold end and at the bubble
///   line, where cp steepens towards the critical point).
///
/// `a = b = 0` is the identity.  Both parts have closed-form inverses.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stretch {
    a: f64,
    em1: f64,
    b: f64,
    tb: f64,
}

impl Stretch {
    pub(crate) fn new(a: f64, b: f64) -> Stretch {
        Stretch {
            a,
            em1: math::exp_m1(a),
            b,
            tb: math::tanh(0.5 * b),
        }
    }
    #[inline]
    fn s(&self, eta: f64) -> (f64, f64) {
        if self.b == 0.0 {
            (eta, 1.0)
        } else {
            let th = math::tanh(self.b * (eta - 0.5));
            (
                0.5 + 0.5 * th / self.tb,
                0.5 * self.b * (1.0 - th * th) / self.tb,
            )
        }
    }
    #[inline]
    fn e(&self, u: f64) -> (f64, f64) {
        if self.a == 0.0 {
            (u, 1.0)
        } else {
            (
                math::exp_m1(self.a * u) / self.em1,
                self.a * math::exp(self.a * u) / self.em1,
            )
        }
    }
    /// ξ = g(η).
    #[inline]
    pub(crate) fn fwd(&self, eta: f64) -> f64 {
        self.e(self.s(eta).0).0
    }
    /// dg/dη.
    #[inline]
    pub(crate) fn deriv(&self, eta: f64) -> f64 {
        let (u, du) = self.s(eta);
        self.e(u).1 * du
    }
    /// η = g⁻¹(ξ).
    #[inline]
    pub(crate) fn inv(&self, xi: f64) -> f64 {
        let u = if self.a == 0.0 {
            xi
        } else {
            math::ln_1p(xi * self.em1) / self.a
        };
        if self.b == 0.0 {
            u
        } else {
            0.5 + math::atanh((2.0 * u - 1.0) * self.tb) / self.b
        }
    }
}

/// The pressure axis of a strip: `x = ln p = x0 + span·g(σ)` with knots
/// uniform in `σ ∈ [0, 1]` (`k / n` for fine knot `k` of `n` intervals) and
/// `g` a [`Stretch`], so knots can be concentrated towards the critical end
/// of a strip.  Tables interpolate in `σ`; d/dx = (d/dσ) / (dx/dσ).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Axis {
    x0: f64,
    span: f64,
    st: Stretch,
    n: usize,
}

/// A located axis cell: knot index (in units of the caller's stride),
/// local coordinate, cell width in σ, and dx/dσ at the query point.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AxisCell {
    pub i: usize,
    pub s: f64,
    pub d: f64,
    pub xs: f64,
}

impl Axis {
    pub(crate) fn new(x0: f64, x1: f64, n: usize, stretch: f64) -> Axis {
        Axis {
            x0,
            span: x1 - x0,
            st: Stretch::new(stretch, 0.0),
            n,
        }
    }
    #[inline]
    fn sigma(&self, k: usize) -> f64 {
        k as f64 / self.n as f64
    }
    /// `ln p` of fine knot `k`.
    #[inline]
    pub(crate) fn x(&self, k: usize) -> f64 {
        self.x0 + self.span * self.st.fwd(self.sigma(k))
    }
    /// `ln p` at axis coordinate `σ`.
    #[inline]
    pub(crate) fn x_at(&self, sig: f64) -> f64 {
        self.x0 + self.span * self.st.fwd(sig)
    }
    /// σ of fine knot `k`.
    #[inline]
    pub(crate) fn sigma_of(&self, k: usize) -> f64 {
        self.sigma(k)
    }
    /// dx/dσ at fine knot `k`.
    #[inline]
    pub(crate) fn dxds(&self, k: usize) -> f64 {
        self.span * self.st.deriv(self.sigma(k))
    }
    /// Cell of a grid using every `stride`-th fine knot (`nknots` knots).
    #[inline]
    pub(crate) fn locate(&self, x: f64, stride: usize, nknots: usize) -> AxisCell {
        let sig = self.st.inv(((x - self.x0) / self.span).clamp(0.0, 1.0));
        let d = stride as f64 / self.n as f64;
        let i = ((sig / d).floor().max(0.0) as usize).min(nknots - 2);
        let s0 = self.sigma(i * stride);
        AxisCell {
            i,
            s: (sig - s0) / d,
            d,
            xs: self.span * self.st.deriv(sig),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bicubic Hermite interpolant reproduces any bicubic polynomial
    /// exactly when fed its exact node data; its returned derivatives are
    /// the polynomial's derivatives (to rounding).
    #[test]
    fn bicubic_reproduces_a_bicubic_polynomial() {
        let f = |x: f64, y: f64| {
            1.0 + x - 2.0 * y + x * x * y + 0.5 * crate::math::powi(x, 3) * crate::math::powi(y, 3)
        };
        let fx = |x: f64, y: f64| 1.0 + 2.0 * x * y + 1.5 * x * x * crate::math::powi(y, 3);
        let fy = |x: f64, y: f64| -2.0 + x * x + 1.5 * crate::math::powi(x, 3) * y * y;
        let fxy = |x: f64, y: f64| 2.0 * x + 4.5 * x * x * y * y;
        let (x0, x1, y0, y1) = (0.3, 0.8, -0.2, 0.5);
        let node = |x, y| [f(x, y), fx(x, y), fy(x, y), fxy(x, y)];
        let (c00, c10, c01, c11) = (node(x0, y0), node(x1, y0), node(x0, y1), node(x1, y1));
        for &(x, y) in &[(0.31, -0.19), (0.55, 0.1), (0.79, 0.49)] {
            let w = CellWeights::new((x - x0) / (x1 - x0), (y - y0) / (y1 - y0), x1 - x0, y1 - y0);
            let (v, vx, vy) = eval_2d(&w, &c00, &c10, &c01, &c11);
            // Basis: exact for cubic data; 1e-13 absolute covers rounding of
            // O(1) values.
            assert!((v - f(x, y)).abs() < 1e-13);
            assert!((vx - fx(x, y)).abs() < 1e-12);
            assert!((vy - fy(x, y)).abs() < 1e-12);
        }
    }

    #[test]
    fn stretch_inverts() {
        for (a, b) in [(-3.0, 0.0), (0.0, 0.0), (2.5, 0.0), (0.0, 3.0), (1.5, 2.0)] {
            let s = Stretch::new(a, b);
            for eta in [0.0, 0.1, 0.5, 0.93, 1.0] {
                let xi = s.fwd(eta);
                assert!((s.inv(xi) - eta).abs() < 1e-14);
                let h = 1e-6;
                let fd = (s.fwd(eta + h) - s.fwd(eta - h)) / (2.0 * h);
                assert!((fd - s.deriv(eta)).abs() < 1e-8);
            }
        }
    }
}
