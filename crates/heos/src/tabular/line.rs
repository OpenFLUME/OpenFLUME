//! Lazily tiled 1-D cubic Hermite curves in `x = ln p`: the saturation
//! line (all saturated-liquid / -vapour quantities) and the isotherms that
//! bound the 2-D regions in enthalpy (`h(p, T_lower(p))`, `h(p, T_max)`).
//!
//! Knot `k` is fine knot `k·stride` of the strip's [`Axis`], the same
//! expression the 2-D regions use for their columns, so a region column and
//! the curve knot at the same pressure agree bit for bit.  Curves are
//! Hermite in the axis coordinate σ.  Knot slopes are second-order
//! differences of HEOS values at `x ± δ` (one-sided three-point at the two
//! ends of the curve, which are often the end of HEOS's own range, e.g. the
//! triple point).  Every knot is a pure function of `k`.

use super::hermite::Axis;
use super::math;
use super::sample::{self, NSAT, SAT_LOG};
use crate::fluid::Fluid;
use std::sync::{Arc, OnceLock};

/// Step of the knot-slope differences in `ln p`.  Knot spacings are ≥ 1e-3,
/// so δ is two orders below them; truncation (δ²·f‴/6 ≲ 1e-10 relative)
/// and rounding (ε/δ ≈ 2e-11) errors are negligible against interpolation.
const SLOPE_DX: f64 = 1e-5;

/// Knots per lazily built tile.
const LINE_TILE: usize = 32;

/// What a curve samples at a pressure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LineKind {
    /// HEOS saturation quantities ([`sample::sample_sat`]).
    Sat { want_mu: bool, want_k: bool },
    /// Mass enthalpy along `T = t_lower(p)`.
    TLower,
    /// Mass enthalpy along `T = r·t_lower(p)` (splits the supercritical
    /// strip into a dense-fluid and a gas-like region).
    TLowerScaled(f64),
    /// Mass enthalpy along a fixed temperature.
    Isotherm(f64),
    /// Mass enthalpy along a fixed temperature, gas phase imposed (below
    /// the triple pressure, see [`sample::flash_pt_gas`]).
    GasIsotherm(f64),
}

impl LineKind {
    fn width(&self) -> usize {
        match self {
            LineKind::Sat { .. } => NSAT,
            _ => 1,
        }
    }
    fn is_log(&self, i: usize) -> bool {
        match self {
            LineKind::Sat { .. } => SAT_LOG[i],
            _ => false,
        }
    }
    /// Raw (untransformed) values at pressure `p`; NaN marks a missing
    /// component, `None` a failed sample.
    fn sample(&self, fluid: &Arc<Fluid>, p: f64) -> Option<Vec<f64>> {
        match *self {
            LineKind::Sat { want_mu, want_k } => sample::sample_sat(fluid, p, (want_mu, want_k))
                .ok()
                .map(|a| a.to_vec()),
            LineKind::TLower | LineKind::TLowerScaled(_) => {
                let t = self.temperature(fluid, p)?;
                sample::flash_pt(fluid, p, t).ok().map(|(_, h)| vec![h])
            }
            LineKind::Isotherm(t) => sample::flash_pt(fluid, p, t).ok().map(|(_, h)| vec![h]),
            LineKind::GasIsotherm(t) => {
                sample::flash_pt_gas(fluid, p, t).ok().map(|(_, h)| vec![h])
            }
        }
        .filter(|v| v.iter().all(|x| !x.is_infinite()))
    }
    /// Temperature of the curve at `p` (boundary curves only).
    pub(crate) fn temperature(&self, fluid: &Fluid, p: f64) -> Option<f64> {
        match *self {
            LineKind::TLower => sample::t_lower(fluid, p).ok(),
            LineKind::TLowerScaled(r) => sample::t_lower(fluid, p).ok().map(|t| r * t),
            LineKind::Isotherm(t) | LineKind::GasIsotherm(t) => Some(t),
            LineKind::Sat { .. } => None,
        }
    }
}

#[derive(Debug)]
struct LineTile {
    /// Per knot: `width` transformed values, then `width` slopes d/dx.
    /// NaN marks an invalid component.
    data: Box<[f64]>,
}

/// A lazily tiled Hermite curve.
#[derive(Debug)]
pub(crate) struct Line {
    pub kind: LineKind,
    axis: Axis,
    stride: usize,
    /// Number of knots.
    pub n: usize,
    width: usize,
    tiles: Box<[OnceLock<LineTile>]>,
}

impl Line {
    pub(crate) fn new(kind: LineKind, axis: Axis, stride: usize, n: usize) -> Line {
        let ntiles = (n - 1).div_ceil(LINE_TILE).max(1);
        Line {
            kind,
            axis,
            stride,
            n,
            width: kind.width(),
            tiles: (0..ntiles).map(|_| OnceLock::new()).collect(),
        }
    }

    /// `ln p` of knot `k`.
    #[inline]
    pub(crate) fn x(&self, k: usize) -> f64 {
        self.axis.x(k * self.stride)
    }

    pub(crate) fn bytes(&self) -> usize {
        self.tiles
            .iter()
            .filter_map(|t| t.get())
            .map(|t| t.data.len() * 8)
            .sum()
    }

    fn tile(&self, fluid: &Arc<Fluid>, ti: usize) -> &LineTile {
        self.tiles[ti].get_or_init(|| self.build(fluid, ti))
    }

    fn build(&self, fluid: &Arc<Fluid>, ti: usize) -> LineTile {
        let k0 = ti * LINE_TILE;
        let k1 = ((ti + 1) * LINE_TILE).min(self.n - 1);
        let w = self.width;
        let mut data = vec![f64::NAN; (k1 - k0 + 1) * 2 * w];
        let tr = |v: Option<Vec<f64>>| -> Option<Vec<f64>> {
            v.map(|v| {
                v.iter()
                    .enumerate()
                    .map(|(i, &x)| if self.kind.is_log(i) { math::ln(x) } else { x })
                    .collect()
            })
        };
        for k in k0..=k1 {
            let x = self.x(k);
            let at = |dx: f64| tr(self.kind.sample(fluid, math::exp(x + dx)));
            let Some(f0) = at(0.0) else { continue };
            // Interior: central difference; ends: one-sided three-point
            // towards the interior (the end may be the edge of HEOS's range).
            let xs = self.axis.dxds(k * self.stride);
            let slope: Vec<f64> = if k > 0 && k < self.n - 1 {
                match (at(-SLOPE_DX), at(SLOPE_DX)) {
                    (Some(a), Some(b)) => (0..w)
                        .map(|i| xs * (b[i] - a[i]) / (2.0 * SLOPE_DX))
                        .collect(),
                    _ => continue,
                }
            } else {
                let sgn = if k == 0 { 1.0 } else { -1.0 };
                match (at(sgn * SLOPE_DX), at(2.0 * sgn * SLOPE_DX)) {
                    (Some(a), Some(b)) => (0..w)
                        .map(|i| xs * sgn * (-3.0 * f0[i] + 4.0 * a[i] - b[i]) / (2.0 * SLOPE_DX))
                        .collect(),
                    _ => continue,
                }
            };
            let o = (k - k0) * 2 * w;
            data[o..o + w].copy_from_slice(&f0);
            data[o + w..o + 2 * w].copy_from_slice(&slope);
        }
        LineTile {
            data: data.into_boxed_slice(),
        }
    }

    /// Transformed values and slopes at knot `k`.
    fn knot<'a>(&'a self, fluid: &Arc<Fluid>, k: usize) -> &'a [f64] {
        let ti = (k / LINE_TILE).min(self.tiles.len() - 1);
        let t = self.tile(fluid, ti);
        let o = (k - ti * LINE_TILE) * 2 * self.width;
        &t.data[o..o + 2 * self.width]
    }

    /// Physical value and d/dx of component `i` at knot `k` (exact HEOS
    /// sample and its difference slope).
    pub(crate) fn at_knot(&self, fluid: &Arc<Fluid>, k: usize, i: usize) -> Option<(f64, f64)> {
        let d = self.knot(fluid, k);
        let (f, g) = (d[i], d[self.width + i] / self.axis.dxds(k * self.stride));
        if !(f.is_finite() && g.is_finite()) {
            return None;
        }
        Some(if self.kind.is_log(i) {
            let e = math::exp(f);
            (e, e * g)
        } else {
            (f, g)
        })
    }

    /// Physical values and d/dx of all components at `x`; components whose
    /// knots are invalid are NaN.  Returns `false` when a required
    /// (non-transport) component is invalid.
    pub(crate) fn eval(&self, fluid: &Arc<Fluid>, x: f64, v: &mut [f64], dv: &mut [f64]) -> bool {
        let c = self.axis.locate(x, self.stride, self.n);
        let (k, s, d) = (c.i, c.s, c.d);
        let a = self.knot(fluid, k);
        let b = self.knot(fluid, k + 1);
        let w = self.width;
        for i in 0..w {
            let (val, dval) = super::hermite::eval_1d(s, d, a[i], a[w + i], b[i], b[w + i]);
            let dval = dval / c.xs;
            if self.kind.is_log(i) {
                let e = math::exp(val);
                v[i] = e;
                dv[i] = e * dval;
            } else {
                v[i] = val;
                dv[i] = dval;
            }
        }
        match self.kind {
            LineKind::Sat { .. } => v[..sample::S_ML].iter().all(|x| x.is_finite()),
            _ => v[0].is_finite() && dv[0].is_finite(),
        }
    }

    /// Value and d/dx of a single-component curve at `x`.
    pub(crate) fn eval1(&self, fluid: &Arc<Fluid>, x: f64) -> Option<(f64, f64)> {
        let (mut v, mut dv) = ([0.0], [0.0]);
        self.eval(fluid, x, &mut v, &mut dv)
            .then_some((v[0], dv[0]))
    }
}
