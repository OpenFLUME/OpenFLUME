//! C¹ smooth minimum and maximum for the corners of piecewise-linear laws.
//!
//! A corner such as min(a, b) has a jump in slope.  A Newton iteration
//! whose residual contains one linearizes on one side of the corner and
//! can cycle across it.  The quadratic blend below joins the two lines
//! with a parabola over the band |a − b| < w.  Value and slope match both
//! lines at the band edges, so the result is C¹, and outside the band it
//! is exactly min(a, b).  The error is largest at a = b, where the blend
//! sits w/4 below the corner.  This is the Huber function of the
//! difference: min(a, b) = b + min(a − b, 0), with min(x, 0) replaced by
//! −(x − w)²/(4w) for |x| < w.
//!
//! The functions are generic over [`Scalar`], so a `Dual` argument carries
//! the exact derivative of the blend, band width included.

use crate::scalar::Scalar;

/// Smooth minimum of `a` and `b` with blend half-width `w`.
///
/// Exactly min(a, b) for |a − b| ≥ w; inside the band
/// b − (a − b − w)²/(4w), at most w/4 below min(a, b).  A width w ≤ 0
/// gives min(a, b) with no blend.
pub fn smooth_min<S: Scalar>(a: S, b: S, w: S) -> S {
    let x = a - b;
    let (xv, wv) = (x.value(), w.value());
    if xv <= -wv {
        a
    } else if xv >= wv {
        b
    } else {
        b - (x - w).sqr() / (w * 4.0)
    }
}

/// Smooth maximum of `a` and `b` with blend half-width `w`: the mirror
/// image of [`smooth_min`], at most w/4 above max(a, b).
pub fn smooth_max<S: Scalar>(a: S, b: S, w: S) -> S {
    -smooth_min(-a, -b, w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dual::{constant, variable};

    const W: f64 = 0.5;

    /// Value and slope agree across both band edges to rounding, so the
    /// blend is C¹.  The one-sided values at x = ±w differ by at most
    /// 1e-15 (both formulas are evaluated at the same point), and the
    /// one-sided slopes are 1 and 0 exactly.
    #[test]
    fn value_and_slope_are_continuous_at_the_band_edges() {
        let b = 3.0;
        for edge in [-W, W] {
            let inside = b + edge * (1.0 - 1e-12);
            let outside = b + edge * (1.0 + 1e-12);
            let fi = smooth_min(variable(inside), constant(b), constant(W));
            let fo = smooth_min(variable(outside), constant(b), constant(W));
            assert!((fi.v - fo.v).abs() < 1e-11, "edge {edge}: {fi:?} {fo:?}");
            assert!((fi.d - fo.d).abs() < 1e-11, "edge {edge}: {fi:?} {fo:?}");
        }
        let at = |a: f64| smooth_min(variable(a), constant(b), constant(W));
        assert_eq!(at(b - W).d, 1.0);
        assert_eq!(at(b + W).d, 0.0);
    }

    /// Outside the band the result is min(a, b) bit for bit; inside, the
    /// error is in [0, w/4] and reaches w/4 at a = b.
    #[test]
    fn error_is_bounded_by_a_quarter_of_the_band() {
        let b = 3.0;
        for k in -400..=400 {
            let a = b + f64::from(k) * 0.005;
            let s = smooth_min(a, b, W);
            let exact = if a <= b { a } else { b };
            let err = exact - s;
            if (a - b).abs() >= W {
                assert_eq!(s, exact, "a {a}");
            } else {
                assert!((0.0..=W / 4.0 + 1e-15).contains(&err), "a {a}: {err}");
            }
        }
        assert!((smooth_min(b, b, W) - (b - W / 4.0)).abs() < 1e-15);
        assert_eq!(smooth_max(b, b, W), b + W / 4.0);
    }

    /// The `Dual` derivative with respect to a, b and w against central
    /// differences (δ = 1e-6) at points inside the band.  The blend is a
    /// quadratic in a and b and rational in w, so the truncation error is
    /// O(δ²); tolerance 1e-8 absolute on slopes of order 1.
    #[test]
    fn dual_derivative_matches_central_differences() {
        let delta = 1e-6;
        for (a, b, w) in [
            (2.9, 3.0, W),
            (3.2, 3.0, W),
            (3.0, 3.0, W),
            (1.0, 1.004, 0.01),
        ] {
            let f = |a: f64, b: f64, w: f64| smooth_min(a, b, w);
            let da = smooth_min(variable(a), constant(b), constant(w)).d;
            let db = smooth_min(constant(a), variable(b), constant(w)).d;
            let dw = smooth_min(constant(a), constant(b), variable(w)).d;
            let fd_a = (f(a + delta, b, w) - f(a - delta, b, w)) / (2.0 * delta);
            let fd_b = (f(a, b + delta, w) - f(a, b - delta, w)) / (2.0 * delta);
            let fd_w = (f(a, b, w + delta) - f(a, b, w - delta)) / (2.0 * delta);
            assert!((da - fd_a).abs() < 1e-8, "{a} {b} {w}: {da} {fd_a}");
            assert!((db - fd_b).abs() < 1e-8, "{a} {b} {w}: {db} {fd_b}");
            assert!((dw - fd_w).abs() < 1e-8, "{a} {b} {w}: {dw} {fd_w}");
        }
    }

    /// A zero width is the exact minimum, ties going to `a`.
    #[test]
    fn zero_width_is_the_exact_minimum() {
        assert_eq!(smooth_min(0.0, 0.0, 0.0), 0.0);
        assert_eq!(smooth_min(1.0, 0.0, 0.0), 0.0);
        assert_eq!(smooth_min(-1.0, 0.0, 0.0), -1.0);
        let t = smooth_min(variable(2.0), constant(2.0), constant(0.0));
        assert_eq!((t.v, t.d), (2.0, 1.0));
    }
}
