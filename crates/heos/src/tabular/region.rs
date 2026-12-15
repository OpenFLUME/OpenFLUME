//! Lazily tiled 2-D bicubic Hermite tables over one single-phase region.
//!
//! # Coordinates
//!
//! A region is the set of states with `p` in a strip `[p_a, p_b]` and
//! `h_lo(p) ≤ h ≤ h_hi(p)`, where the bounds are curves ([`Line`]s: the
//! bubble or dew line, an isotherm) or constant enthalpies.  Table
//! coordinates are
//!
//! ```text
//! x = ln p = x0 + span·a(σ)      (knots uniform in σ, see `Axis`)
//! ξ = (h − h_lo(p)) / (h_hi(p) − h_lo(p)),   η = g⁻¹(ξ)   (uniform in η)
//! ```
//!
//! with `a` and `g` [`Stretch`] maps; the tables interpolate in (σ, η).  Because the bubble/dew line *is* the region
//! boundary (`ξ = 1` / `ξ = 0`), no cell ever straddles the saturation
//! dome: the nodes on that edge are the saturated states themselves, and
//! the region on the other side of the dome is a different table.
//!
//! # Node data
//!
//! Each node stores, for every tabulated property `f` (T, ρ, cp, μ, k), the
//! Hermite data of `F = ln f` in (σ, η): `F`, `F_σ`, `F_η`, `F_ση` (written
//! `x` below where the distinction does not matter).  `F`,
//! `F_x`, `F_η` are HEOS's analytic (P, h) partials chained through the
//! coordinate map (with the bound slopes of the [`Line`] knots); the cross
//! derivative `F_xη` is the average of the second-order differences of
//! `F_x` along η and of `F_η` along x over the neighbouring nodes, so a node
//! needs its neighbours' first partials (a one-node halo when a tile is
//! built) but nothing else.  The logarithm makes ρ ∝ p of the dilute gas and
//! the near-exponential T-dependence of liquid μ almost linear in the table
//! coordinates.
//!
//! # Derivatives
//!
//! The interpolant `F(x, η)` is evaluated with its exact partials; the
//! (P, h) partials returned by [`Region::eval_ph`] follow by the chain rule
//! through the same coordinate map (`η` depends on `p` through `h_lo`,
//! `h_hi`), so they are the exact derivatives of the returned values.

use super::FallbackReason;
use super::hermite::{Axis, AxisCell, CellWeights, NodeProp, Stretch, eval_2d};
use super::line::{Line, LineKind};
use super::sample::{self, NPROP, P_MU, Trp};
use crate::fluid::Fluid;
use crate::math;
use std::sync::{Arc, OnceLock};

/// Cells per tile edge.  16 × 16 cells = 289 nodes (≈ 46 kB) per tile: small
/// enough that a solve touching a narrow band of states builds little
/// table, large enough that the one-node halo costs ~25 % extra samples.
pub(crate) const TILE: usize = 16;

/// A region bound in enthalpy.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Bound {
    /// Component `comp` of line `idx`; region knot `i` is line knot `i·mul`.
    Line { idx: usize, comp: usize, mul: usize },
    /// A fixed enthalpy (the critical-band edges).
    Const(f64),
}

#[derive(Debug)]
struct Tile {
    i0: usize,
    j0: usize,
    nj: usize,
    nodes: Box<[[NodeProp; NPROP]]>,
    /// Per cell (row-major like `nodes`, without the last row/column):
    /// bit k set when property k failed the cell-centre check.
    rejected: Box<[u8]>,
    /// Cells per tile column (row stride of `rejected`).
    cj: usize,
}

/// Tolerances of the cell-centre check (relative).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Verify {
    pub thermo: f64,
    pub transport: f64,
}

/// Result of an interpolation: values and (P, h) partials of the tabulated
/// properties (mass units).  Transport entries are NaN where the table has
/// no data.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Interp {
    pub v: [f64; NPROP],
    pub dp: [f64; NPROP],
    pub dh: [f64; NPROP],
}

/// Raw interpolant in table coordinates.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawEval {
    pub f: [f64; NPROP],
    pub fx: [f64; NPROP],
    pub fy: [f64; NPROP],
}

#[derive(Debug)]
pub(crate) struct Region {
    pub lo: Bound,
    pub hi: Bound,
    axis: Axis,
    stride: usize,
    pub nx: usize,
    pub ny: usize,
    pub stretch: Stretch,
    tiles_x: usize,
    tiles_y: usize,
    tiles: Box<[OnceLock<Tile>]>,
    want_mu: bool,
    want_k: bool,
    verify: Verify,
}

/// First partials of one node in table coordinates (`None`: invalid node).
type NodeD = Option<([f64; NPROP], [f64; NPROP], [f64; NPROP])>;

impl Region {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        lo: Bound,
        hi: Bound,
        axis: Axis,
        stride: usize,
        nx: usize,
        ny: usize,
        stretch: (f64, f64),
        want_mu: bool,
        want_k: bool,
        verify: Verify,
    ) -> Region {
        let tiles_x = (nx - 1).div_ceil(TILE);
        let tiles_y = (ny - 1).div_ceil(TILE);
        Region {
            lo,
            hi,
            axis,
            stride,
            nx,
            ny,
            stretch: Stretch::new(stretch.0, stretch.1),
            tiles_x,
            tiles_y,
            tiles: (0..tiles_x * tiles_y).map(|_| OnceLock::new()).collect(),
            want_mu,
            want_k,
            verify,
        }
    }

    #[inline]
    pub(crate) fn x(&self, i: usize) -> f64 {
        self.axis.x(i * self.stride)
    }

    #[inline]
    fn eta(&self, j: usize) -> f64 {
        j as f64 / (self.ny - 1) as f64
    }

    /// (built tiles, bytes held by them).
    pub(crate) fn usage(&self) -> (usize, usize) {
        let mut n = 0;
        let mut b = 0;
        for t in self.tiles.iter().filter_map(|t| t.get()) {
            n += 1;
            b += t.nodes.len() * std::mem::size_of::<[NodeProp; NPROP]>();
        }
        (n, b)
    }

    pub(crate) fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// (cells checked, cells whose thermodynamic data was rejected, cells
    /// with rejected transport data) over the built tiles.
    pub(crate) fn rejections(&self) -> (usize, usize, usize) {
        let mut r = (0, 0, 0);
        for t in self.tiles.iter().filter_map(|t| t.get()) {
            for &c in t.rejected.iter() {
                r.0 += 1;
                if c & 0b111 != 0 {
                    r.1 += 1;
                } else if c != 0 {
                    r.2 += 1;
                }
            }
        }
        r
    }

    /// Bound value and slope d/dx at an arbitrary `x`.
    fn bound_at(&self, lines: &[Line], fluid: &Arc<Fluid>, b: Bound, x: f64) -> Option<(f64, f64)> {
        match b {
            Bound::Const(h) => Some((h, 0.0)),
            Bound::Line { idx, comp, .. } => {
                let l = &lines[idx];
                let mut v = [f64::NAN; sample::NSAT];
                let mut dv = [f64::NAN; sample::NSAT];
                l.eval(fluid, x, &mut v, &mut dv);
                (v[comp].is_finite() && dv[comp].is_finite()).then_some((v[comp], dv[comp]))
            }
        }
    }

    /// The cell-centre check: interpolant against HEOS at the centre of
    /// cell (i, j) — in (σ, η) where cubic Hermite error peaks.  A cell
    /// whose thermodynamic properties deviate by more than the tolerance is
    /// rejected (its states go to HEOS); deviating transport is dropped
    /// from the cell (evaluated directly instead).  This catches whatever
    /// the node data cannot represent: model discontinuities (HEOS's helium
    /// viscosity switches formula at 100 K), kinks, and HEOS solver noise.
    fn check_cell(
        &self,
        lines: &[Line],
        fluid: &Arc<Fluid>,
        c: [&[NodeProp; NPROP]; 4],
        i: usize,
        j: usize,
    ) -> u8 {
        let all = (1u8 << NPROP) - 1;
        let n = self.axis_n();
        let sig =
            0.5 * (self.axis.sigma_of(i * self.stride) + self.axis.sigma_of((i + 1) * self.stride));
        let x = self.axis.x_at(sig);
        let eta = (j as f64 + 0.5) / (self.ny - 1) as f64;
        let (Some((lo, _)), Some((hi, _))) = (
            self.bound_at(lines, fluid, self.lo, x),
            self.bound_at(lines, fluid, self.hi, x),
        ) else {
            return all;
        };
        let h = lo + self.stretch.fwd(eta) * (hi - lo);
        let p = math::exp(x);
        let Ok(st) = sample::flash_ph(fluid, p, h) else {
            return all;
        };
        let Ok(r) = sample::values(fluid, st, self.want_mu, self.want_k) else {
            return all;
        };
        let w = CellWeights::new(0.5, 0.5, self.stride as f64 / n, 1.0 / (self.ny - 1) as f64);
        let mut bad = 0u8;
        for k in 0..NPROP {
            let (f, _, _) = eval_2d(&w, &c[0][k], &c[1][k], &c[2][k], &c[3][k]);
            let tol = if k < P_MU {
                self.verify.thermo
            } else {
                self.verify.transport
            };
            let ok = if r[k].is_finite() {
                f.is_finite() && (math::exp(f) - r[k]).abs() <= tol * r[k].abs()
            } else {
                // No reference value: transport stays tabulated only if the
                // table has none either.
                !f.is_finite()
            };
            if !ok {
                bad |= 1 << k;
            }
        }
        bad
    }

    fn bound_knot(
        &self,
        lines: &[Line],
        fluid: &Arc<Fluid>,
        b: Bound,
        i: usize,
    ) -> Option<(f64, f64)> {
        match b {
            Bound::Const(h) => Some((h, 0.0)),
            Bound::Line { idx, comp, mul } => lines[idx].at_knot(fluid, i * mul, comp),
        }
    }

    /// The state at node (i, j): the saturated state on a bubble/dew edge,
    /// a PT flash on an isotherm edge, a single-phase HmassP flash
    /// elsewhere.
    fn node_state(
        &self,
        lines: &[Line],
        fluid: &Arc<Fluid>,
        edge: Bound,
        p: f64,
        h: f64,
    ) -> Option<Trp> {
        if let Bound::Line { idx, comp, .. } = edge {
            let kind = lines[idx].kind;
            return match kind {
                LineKind::Sat { .. } => {
                    let (l, v) = sample::flash_sat(fluid, p).ok()?;
                    Some(if comp == sample::S_HV { v } else { l })
                }
                LineKind::GasIsotherm(t) => sample::flash_pt_gas(fluid, p, t).ok().map(|(s, _)| s),
                _ => {
                    let t = kind.temperature(fluid, p)?;
                    sample::flash_pt(fluid, p, t).ok().map(|(s, _)| s)
                }
            };
        }
        sample::flash_ph(fluid, p, h).ok()
    }

    fn node(&self, lines: &[Line], fluid: &Arc<Fluid>, i: usize, j: usize) -> NodeD {
        let x = self.x(i);
        let p = math::exp(x);
        let (lo, dlo) = self.bound_knot(lines, fluid, self.lo, i)?;
        let (hi, dhi) = self.bound_knot(lines, fluid, self.hi, i)?;
        let w = hi - lo;
        // A degenerate column (e.g. the liquid region at the triple point,
        // where T_lower = T_sat) carries no data; its cells fall back.
        if w.is_nan() || w <= 1e-9 * lo.abs().max(hi.abs()).max(1.0) {
            return None;
        }
        let eta = self.eta(j);
        let (xi, st) = if j == 0 {
            (0.0, self.node_state(lines, fluid, self.lo, p, lo))
        } else if j == self.ny - 1 {
            (1.0, self.node_state(lines, fluid, self.hi, p, hi))
        } else {
            let xi = self.stretch.fwd(eta);
            (xi, sample::flash_ph(fluid, p, lo + xi * w).ok())
        };
        let s = sample::sample(fluid, st?, self.want_mu, self.want_k).ok()?;
        let gp = self.stretch.deriv(eta);
        let dh_dx = dlo + xi * (dhi - dlo);
        // Table x-coordinate is the axis σ: F_σ = F_x · dx/dσ.
        let xs = self.axis.dxds(i * self.stride);
        let mut f = [f64::NAN; NPROP];
        let mut fx = [f64::NAN; NPROP];
        let mut fy = [f64::NAN; NPROP];
        for k in 0..NPROP {
            let v = s.v[k];
            if !(v.is_finite() && v > 0.0) {
                continue;
            }
            let (fp, fh) = (s.dp[k] / v, s.dh[k] / v);
            f[k] = math::ln(v);
            fx[k] = (p * fp + fh * dh_dx) * xs;
            fy[k] = fh * gp * w;
        }
        Some((f, fx, fy))
    }

    fn tile(&self, lines: &[Line], fluid: &Arc<Fluid>, ti: usize, tj: usize) -> &Tile {
        self.tiles[ti * self.tiles_y + tj].get_or_init(|| self.build(lines, fluid, ti, tj))
    }

    fn build(&self, lines: &[Line], fluid: &Arc<Fluid>, ti: usize, tj: usize) -> Tile {
        let i0 = ti * TILE;
        let i1 = ((ti + 1) * TILE).min(self.nx - 1);
        let j0 = tj * TILE;
        let j1 = ((tj + 1) * TILE).min(self.ny - 1);
        // Halo: one node beyond the tile on each side that exists.
        let ia = i0.saturating_sub(1);
        let ib = (i1 + 1).min(self.nx - 1);
        let ja = j0.saturating_sub(1);
        let jb = (j1 + 1).min(self.ny - 1);
        let hn = jb - ja + 1;
        let mut halo: Vec<NodeD> = Vec::with_capacity((ib - ia + 1) * hn);
        for i in ia..=ib {
            for j in ja..=jb {
                halo.push(self.node(lines, fluid, i, j));
            }
        }
        let get = |i: isize, j: isize| -> Option<&([f64; NPROP], [f64; NPROP], [f64; NPROP])> {
            if i < ia as isize || i > ib as isize || j < ja as isize || j > jb as isize {
                return None;
            }
            halo[(i as usize - ia) * hn + (j as usize - ja)].as_ref()
        };
        let dx = self.stride as f64 / self.axis_n();
        let dy = 1.0 / (self.ny - 1) as f64;
        let nj = j1 - j0 + 1;
        let mut nodes = vec![[[f64::NAN; 4]; NPROP]; (i1 - i0 + 1) * nj];
        for i in i0..=i1 {
            for j in j0..=j1 {
                let Some(&(f, fx, fy)) = get(i as isize, j as isize) else {
                    continue;
                };
                let (ii, jj) = (i as isize, j as isize);
                let out = &mut nodes[(i - i0) * nj + (j - j0)];
                for k in 0..NPROP {
                    if !f[k].is_finite() {
                        continue;
                    }
                    // d(F_x)/dη along j, d(F_η)/dx along i.
                    let along_j =
                        |o: isize| get(ii, jj + o).map(|n| n.1[k]).filter(|v| v.is_finite());
                    let along_i =
                        |o: isize| get(ii + o, jj).map(|n| n.2[k]).filter(|v| v.is_finite());
                    let a = diff(fx[k], &along_j, j == 0, j == self.ny - 1, dy);
                    let b = diff(fy[k], &along_i, i == 0, i == self.nx - 1, dx);
                    let fxy = match (a, b) {
                        (Some(a), Some(b)) => 0.5 * (a + b),
                        (Some(a), None) => a,
                        (None, Some(b)) => b,
                        (None, None) => 0.0,
                    };
                    *out = {
                        let mut o = *out;
                        o[k] = [f[k], fx[k], fy[k], fxy];
                        o
                    };
                }
            }
        }
        let mut rejected = vec![0u8; (i1 - i0) * (j1 - j0)];
        for i in i0..i1 {
            for j in j0..j1 {
                let at = |a: usize, b: usize| &nodes[(a - i0) * nj + (b - j0)];
                let c = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
                rejected[(i - i0) * (j1 - j0) + (j - j0)] = self.check_cell(lines, fluid, c, i, j);
            }
        }
        Tile {
            i0,
            j0,
            nj,
            nodes: nodes.into_boxed_slice(),
            rejected: rejected.into_boxed_slice(),
            cj: j1 - j0,
        }
    }

    fn axis_n(&self) -> f64 {
        ((self.nx - 1) * self.stride) as f64
    }

    /// Column cell containing `x`.
    #[inline]
    pub(crate) fn locate_x(&self, x: f64) -> AxisCell {
        self.axis.locate(x, self.stride, self.nx)
    }

    /// The interpolant and its table-coordinate partials at column cell
    /// `(i, s)` and `η`.  `None` when a corner's thermodynamic data is
    /// invalid; transport entries are NaN when theirs is.
    pub(crate) fn eval_raw(
        &self,
        lines: &[Line],
        fluid: &Arc<Fluid>,
        cell: AxisCell,
        eta: f64,
    ) -> Option<RawEval> {
        let (i, s, dxc) = (cell.i, cell.s, cell.d);
        let eta = eta.clamp(0.0, 1.0);
        let ny1 = (self.ny - 1) as f64;
        let j = ((eta * ny1).floor() as usize).min(self.ny - 2);
        let t = eta * ny1 - j as f64;
        let tile = self.tile(
            lines,
            fluid,
            (i / TILE).min(self.tiles_x - 1),
            (j / TILE).min(self.tiles_y - 1),
        );
        let at = |a: usize, b: usize| -> &[NodeProp; NPROP] {
            &tile.nodes[(a - tile.i0) * tile.nj + (b - tile.j0)]
        };
        let (c00, c10, c01, c11) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
        let rej = tile.rejected[(i - tile.i0) * tile.cj + (j - tile.j0)];
        if rej & 0b111 != 0 {
            return None;
        }
        let w = CellWeights::new(s, t, dxc, 1.0 / ny1);
        let mut r = RawEval {
            f: [f64::NAN; NPROP],
            fx: [f64::NAN; NPROP],
            fy: [f64::NAN; NPROP],
        };
        for k in 0..NPROP {
            let (v, vx, vy) = eval_2d(&w, &c00[k], &c10[k], &c01[k], &c11[k]);
            if rej & (1 << k) == 0 && v.is_finite() && vx.is_finite() && vy.is_finite() {
                r.f[k] = v;
                r.fx[k] = vx / cell.xs;
                r.fy[k] = vy;
            } else if k < P_MU {
                return None;
            }
        }
        Some(r)
    }

    /// Interpolated properties and their exact (P, h) partials at `(p, h)`,
    /// given the region bounds at `x = ln p` and their slopes d/dx.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn eval_ph(
        &self,
        lines: &[Line],
        fluid: &Arc<Fluid>,
        x: f64,
        p: f64,
        h: f64,
        (lo, dlo): (f64, f64),
        (hi, dhi): (f64, f64),
    ) -> Result<Interp, FallbackReason> {
        let w = hi - lo;
        if w.is_nan() || w <= 0.0 {
            return Err(FallbackReason::InvalidCell);
        }
        let xi = (h - lo) / w;
        if !(0.0..=1.0).contains(&xi) {
            return Err(FallbackReason::OutOfRange);
        }
        let eta = self.stretch.inv(xi);
        let r = self
            .eval_raw(lines, fluid, self.locate_x(x), eta)
            .ok_or(FallbackReason::InvalidCell)?;
        Ok(self.to_ph(&r, p, xi, eta, w, dlo, dhi))
    }

    /// Chain rule from table to (P, h) coordinates (see the module docs).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn to_ph(
        &self,
        r: &RawEval,
        p: f64,
        xi: f64,
        eta: f64,
        w: f64,
        dlo: f64,
        dhi: f64,
    ) -> Interp {
        let gp = self.stretch.deriv(eta);
        // ∂η/∂h|p and ∂η/∂p|h; dlo, dhi are d/dx = p·d/dp.
        let deta_dh = 1.0 / (gp * w);
        let deta_dp = -(dlo + xi * (dhi - dlo)) / (p * w * gp);
        let mut o = Interp {
            v: [f64::NAN; NPROP],
            dp: [f64::NAN; NPROP],
            dh: [f64::NAN; NPROP],
        };
        for k in 0..NPROP {
            if !r.f[k].is_finite() {
                continue;
            }
            let v = math::exp(r.f[k]);
            o.v[k] = v;
            o.dp[k] = v * (r.fx[k] / p + r.fy[k] * deta_dp);
            o.dh[k] = v * (r.fy[k] * deta_dh);
        }
        o
    }
}

/// Second-order difference of a node quantity along one axis (`c` at the
/// node, `nb(o)` at offset `o`, `None` when invalid or outside the halo).
///
/// Central where both neighbours are valid; at the region's own edge
/// (`at_lo` / `at_hi`, where no neighbour exists) a one-sided three-point
/// formula; next to an invalid node a two-point difference.  Which formula
/// applies depends only on global indices and node validity — both pure
/// functions of the grid — so a node shared by two tiles gets the same
/// value from either.
fn diff(
    c: f64,
    nb: &dyn Fn(isize) -> Option<f64>,
    at_lo: bool,
    at_hi: bool,
    step: f64,
) -> Option<f64> {
    if !c.is_finite() {
        return None;
    }
    let (m1, p1) = (
        if at_lo { None } else { nb(-1) },
        if at_hi { None } else { nb(1) },
    );
    match (m1, p1) {
        (Some(a), Some(b)) => Some((b - a) / (2.0 * step)),
        (None, Some(b)) if at_lo => match nb(2) {
            Some(b2) => Some((-3.0 * c + 4.0 * b - b2) / (2.0 * step)),
            None => Some((b - c) / step),
        },
        (Some(a), None) if at_hi => match nb(-2) {
            Some(a2) => Some((3.0 * c - 4.0 * a + a2) / (2.0 * step)),
            None => Some((c - a) / step),
        },
        (None, Some(b)) => Some((b - c) / step),
        (Some(a), None) => Some((c - a) / step),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tile_size_is_at_least_two_cells() {
        // `diff`'s one-sided three-point formula at a region edge reads the
        // node two steps inside, which the edge tile must own.
        const { assert!(super::TILE >= 2) };
    }
}
