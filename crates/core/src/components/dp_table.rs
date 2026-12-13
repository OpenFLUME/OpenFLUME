use std::any::Any;
use std::cmp::Ordering;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::schema::{Extrapolate, Pair};

/// Tabulated ΔP(ṁ) characteristic.
///
/// `points` are `[mdot, dP]` pairs (kg/s, Pa) with mdot STRICTLY increasing
/// (enforced by validation).  Inside the tabulated range the curve is
/// piecewise linear.
///
/// Extrapolation beyond the tabulated range:
///   * `clamp` (default): hold the endpoint dP value;
///   * `linear`: extend the end segment's slope.
///
/// Reverse flow: if ALL tabulated mdot points are ≥ 0 the curve is mirrored
/// oddly — `dp(−m) = −dp(m)` — with an implicit linear segment from the origin
/// to the first breakpoint when the first breakpoint is at `mdot > 0` (so the
/// extended curve passes through (0,0) and is C0 at the origin).  Tables that
/// already contain negative-mdot points are used as-is over their range (no
/// mirroring) and clamped/extended per `extrapolate`.
///
/// Scalar-only: no dual pressure drop (piecewise-linear corners are handled by
/// the solver's FD Jacobian fallback).
#[derive(Debug, Clone, PartialEq)]
pub struct DpTable {
    pub points: Vec<Pair>,
    pub extrapolate: Extrapolate,
    /// True when the table is forward-only (all mdot ≥ 0) and reverse flow
    /// uses the odd mirror `dp(−m) = −dp(m)`.
    mirrored: bool,
}

impl DpTable {
    pub fn new(points: &[Pair], extrapolate: Extrapolate) -> Self {
        let mut points = points.to_vec();
        // Stable sort by mdot, as `Array.prototype.sort` with `a[0] - b[0]`.
        points.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(Ordering::Equal));
        let mirrored = !points.is_empty() && points.iter().all(|p| p[0] >= 0.0);
        Self {
            points,
            extrapolate,
            mirrored,
        }
    }

    /// Forward-branch evaluation for mdot ≥ 0 (mirrored tables).
    fn eval_forward(&self, mdot: f64) -> f64 {
        let c = &self.points;
        let n = c.len();
        if n == 0 {
            return 0.0;
        }
        if n == 1 {
            // Degenerate single point: linear through origin, or clamped constant.
            if c[0][0] > 0.0 {
                return (c[0][1] / c[0][0]) * mdot;
            }
            return c[0][1];
        }
        if mdot <= c[0][0] {
            if c[0][0] > 0.0 {
                // Implicit anchor at the origin for the odd extension.
                return (c[0][1] / c[0][0]) * mdot;
            }
            return c[0][1];
        }
        if mdot >= c[n - 1][0] {
            let [m1, d1] = c[n - 1];
            if self.extrapolate == Extrapolate::Clamp {
                return d1;
            }
            let [m0, d0] = c[n - 2];
            let slope = if m1 == m0 { 0.0 } else { (d1 - d0) / (m1 - m0) };
            return d1 + slope * (mdot - m1);
        }
        Self::interior(c, mdot)
    }

    fn interior(c: &[Pair], mdot: f64) -> f64 {
        for w in c.windows(2) {
            let (a, b) = (w[0], w[1]);
            if mdot >= a[0] && mdot <= b[0] {
                let dm = b[0] - a[0];
                if dm == 0.0 {
                    return a[1];
                }
                let frac = (mdot - a[0]) / dm;
                return a[1] + frac * (b[1] - a[1]);
            }
        }
        c[c.len() - 1][1]
    }

    /// As-tabulated evaluation (tables that include negative mdot points).
    fn eval_ranged(&self, mdot: f64) -> f64 {
        let c = &self.points;
        let n = c.len();
        if n == 0 {
            return 0.0;
        }
        if n == 1 {
            return c[0][1];
        }
        if mdot <= c[0][0] {
            if self.extrapolate == Extrapolate::Clamp {
                return c[0][1];
            }
            let slope = if c[1][0] == c[0][0] {
                0.0
            } else {
                (c[1][1] - c[0][1]) / (c[1][0] - c[0][0])
            };
            return c[0][1] + slope * (mdot - c[0][0]);
        }
        if mdot >= c[n - 1][0] {
            if self.extrapolate == Extrapolate::Clamp {
                return c[n - 1][1];
            }
            let slope = if c[n - 1][0] == c[n - 2][0] {
                0.0
            } else {
                (c[n - 1][1] - c[n - 2][1]) / (c[n - 1][0] - c[n - 2][0])
            };
            return c[n - 1][1] + slope * (mdot - c[n - 1][0]);
        }
        Self::interior(c, mdot)
    }
}

impl BranchComponent for DpTable {
    fn type_name(&self) -> &'static str {
        "dpTable"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn pressure_drop(
        &self,
        mdot: f64,
        _rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(if self.mirrored {
            if mdot >= 0.0 {
                self.eval_forward(mdot)
            } else {
                -self.eval_forward(-mdot)
            }
        } else {
            self.eval_ranged(mdot)
        })
    }

    fn area(&self) -> Option<f64> {
        Some(1.0)
    }
}
